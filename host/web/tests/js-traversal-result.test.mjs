// A Back or Forward's result reaches the history before the commit's tree update, which a view transition may defer
// (LLP 1038 D7): a `go` to the fragment the top already shows changes no value, and its change is published from the
// settled commit, not after the tree. rt.js, router.js and document.js run beside stand-ins for the modules they import;
// the view transition's piece (shared.js) holds each commit's tree update until the test lets it run.
import { afterAll, test, expect } from 'bun:test';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { stageRuntime } from './stand-ins.mjs';

const dir = mkdtempSync(resolve(tmpdir(), 'exact-js-traversal-'));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const REAL = ['rt.js', 'clock.js', 'resources.js', 'tree.js', 'events.js', 'pieces.js', 'mount.js', 'strings.js', 'request-send.js', 'shape.js', 'held.js', 'font-family.js', 'observers.js', 'grid.js', 'overlay.js', 'roster.js', 'router.js', 'route-pattern.js', 'schedule.js', 'budget.js', 'elements.js'];
stageRuntime(dir, [...REAL, 'document.js', 'document-scroll.js'], { 'navigation.js': { pageSaid: '() => []' } });
writeFileSync(resolve(dir, 'fragment.js'), 'export const arm = () => {}, scroll = () => {}, cancel = () => {};');
writeFileSync(resolve(dir, 'shared.js'), 'export const commit = tail => { globalThis.heldTails.push(tail); };');
writeFileSync(resolve(dir, 'presence-glue.js'), 'globalThis.exact.presence = () => ({ before() {}, after() {}, snap() {}, exit() {} });');

const turn = () => new Promise(r => setTimeout(r, 0));
const until = async ok => { for (let i = 0; i < 500 && !ok(); i++) await turn(); };

test('a traversal to the fragment shown reaches the history before a view transition runs its tree update', async () => {
  const page = { document: globalThis.document, requestAnimationFrame: globalThis.requestAnimationFrame };
  globalThis.document = { addEventListener() {}, getElementById: () => null, querySelector: () => null };
  globalThis.requestAnimationFrame = f => setTimeout(f, 0);
  const held = globalThis.heldTails = [], applied = [];
  try {
    const rt = await import(resolve(dir, 'rt.js'));
    const pieces = await import(resolve(dir, 'pieces.js'));
    (await import(resolve(dir, 'document-scroll.js'))).installDocumentScroll();
    await import(resolve(dir, 'fragment.js')); // loaded, so router.js's own import of it answers in a turn
    rt.routes([['home', '/', null, true, false], ['item', '/item/:id', 0, false, false]]);
    const nav = rt.sig(rt.launch('/item/7#moves'), null, 'nav');
    const history = { traversing: null, apply: op => applied.push(op), connect() {}, activate() {}, project() {}, holdLink() { return null; }, personScrolls: 0 };
    rt.router(nav, history);
    // The view transition's piece, as a plan that calls `startViewTransition()` links it
    pieces.useShared();
    pieces.pr();
    await until(() => pieces.Sh);
    expect(!!pieces.Sh).toBe(true);
    const visit = rt.x_top(nav())[0], before = applied.length;
    const follow = rt.act(url => rt.W(nav, rt.x_go(nav(), url)));
    const t = { delivery: 7, from: visit, visit, tab: '', url: '/item/7#moves', beneath: [] };
    history.traversing = { record: t, ua: false };
    rt.withTraversal(t, () => follow('/item/7#moves'));
    history.traversing = null;
    expect(held.length).toBe(1);
    expect(applied.slice(before).map(({ top, url, delivery, scroll }) => ({ top, url, delivery, scroll })))
      .toEqual([{ top: visit, url: '/item/7#moves', delivery: 7, scroll: true }]);
    // The tree update, once it runs, publishes nothing more
    held[0]();
    await turn();
    expect(applied.length).toBe(before + 1);
  } finally {
    globalThis.document = page.document;
    globalThis.requestAnimationFrame = page.requestAnimationFrame;
  }
});
