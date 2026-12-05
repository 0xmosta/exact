// Real-browser verification of safe `align-content="end"` underflow slack on
// virtualized lists (`host/web-js/list.js` + `host/web/collection-glue.js`).
import { beforeAll, afterAll, test as bunTest, expect } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { cdpBrowser, chromium, DESKTOP_INPUT } from '../../scripts/agent-launch.mjs';
import { need } from '../../scripts/coverage.mjs';

const { unavailable } = chromium();
const test = need('chrome', unavailable, { test: bunTest });
let server, cdp, evaluate, call;
const suite = unavailable ? null : await cdpBrowser({ args: [DESKTOP_INPUT] });

beforeAll(async () => {
  if (unavailable) return;
  server = Bun.serve({ port: 0, hostname: '127.0.0.1', fetch(req) {
    const path = new URL(req.url).pathname;
    if (path === '/names.js') return new Response('export default [[], [], []]; export const types = [[], [], []]; export const sourceTypes = {};', { headers: { 'content-type': 'text/javascript' } });
    const file = path.startsWith('/web/') ? `..${path}` : existsSync(new URL(`.${path}`, import.meta.url)) ? `.${path}` : `../web${path}`;
    return new Response(path.endsWith('.js') ? readFileSync(new URL(file, import.meta.url)) : '<!doctype html><body style="margin:0"><main id="exact-root"></main>', {
      headers: { 'content-type': path.endsWith('.js') ? 'text/javascript' : 'text/html' },
    });
  } });
  ({ cdp } = suite);
  const { sessionId } = await suite.page();
  call = (method, params) => cdp.send(method, params, sessionId);
  evaluate = async expression => {
    const result = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  };
  await call('Page.navigate', { url: `http://127.0.0.1:${server.port}` });
  await evaluate(`Promise.all([import('/rt.js'), import('/list.js'), import('/collection-glue.js')]).then(([rt, list, glue]) => { globalThis.rt = rt; globalThis.list = list; globalThis.glue = glue; rt.clock.agent = true; })`);
}, 60_000);

afterAll(async () => {
  await suite?.close();
  server?.stop(true);
}, 60_000);

test('align-content=end underflows at bottom, resizes with port, keeps fixed content loop-free, and overflows cleanly', async () => {
  const result = await evaluate(`(async () => {
    const root = document.querySelector('#exact-root');
    root.innerHTML = '';
    const port = document.createElement('div');
    port.style.cssText = 'position:relative;width:300px;height:300px;padding:10px 0;box-sizing:border-box;overflow-y:auto;overflow-x:hidden;display:block';
    root.append(port);
    const items = rt.sig([0, 1]);
    list.load();
    await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    const own = rt.scope(() => list.vl(port, () => items(), i => i(), (row, item) => {
      const box = document.createElement('div');
      box.setAttribute('data-testid', 'row-' + item());
      box.style.cssText = 'height:40px;width:100%';
      box.textContent = 'msg ' + item();
      row.append(box);
    }, {
      x: false, ph: [300], pw: [300], est: 40, atEnd: true, follow: () => true, alignEnd: true,
      fixed: [
        el => { const h = document.createElement('div'); h.setAttribute('data-testid', 'lead'); h.style.cssText = 'height:20px;width:100%'; el.append(h); },
        el => { const f = document.createElement('div'); f.setAttribute('data-testid', 'trail'); f.style.cssText = 'height:10px;width:100%'; el.append(f); },
      ],
    }));
    rt.settled();
    const settle = async () => {
      for (let i = 0; i < 6; i++) {
        await globalThis.exact.lists.settle();
        await new Promise(r => requestAnimationFrame(r));
      }
    };
    await settle();
    const pr = port.getBoundingClientRect();
    const rectOf = id => {
      const r = port.querySelector('[data-testid="' + id + '"]').getBoundingClientRect();
      return { top: Math.round(r.top - pr.top), bottom: Math.round(r.bottom - pr.top) };
    };
    const slackEl = port.querySelector('[data-exact-list-slack]');
    const revBefore = port.$list.revision;
    await settle();
    const revAfter = port.$list.revision;
    const underflow = {
      lead: rectOf('lead'),
      row0: rectOf('row-0'),
      row1: rectOf('row-1'),
      trail: rectOf('trail'),
      slackAriaHidden: slackEl?.getAttribute('aria-hidden'),
      scrollHeight: port.scrollHeight,
      clientHeight: port.clientHeight,
      scrollTop: port.scrollTop,
      totalExtent: port.$list.index.total,
      stable: revBefore === revAfter,
    };

    // Keyboard shrinks viewport from 300px to 200px (inner 180px): slack shrinks from 170 to 70.
    port.style.height = '200px';
    await settle();
    const resized = {
      lead: rectOf('lead'),
      trail: rectOf('trail'),
      scrollHeight: port.scrollHeight,
      clientHeight: port.clientHeight,
      scrollTop: port.scrollTop,
    };

    // Grow past overflow: 10 rows (400px) + fixed (30px) = 430px in 280px inner -> slack removed, follows end.
    port.style.height = '300px';
    rt.act(() => rt.W(items, Array.from({ length: 10 }, (_, i) => i)))();
    await settle();
    const overflow = {
      hasSlack: !!port.querySelector('[data-exact-list-slack]'),
      scrollHeight: port.scrollHeight,
      clientHeight: port.clientHeight,
      scrollTop: Math.round(port.scrollTop),
      maxScroll: Math.round(port.scrollHeight - port.clientHeight),
      row9Bottom: rectOf('row-9').bottom,
      trailBottom: rectOf('trail').bottom,
    };

    rt.end(own);
    return { underflow, resized, overflow };
  })()`);

  expect(result.underflow).toEqual({
    lead: { top: 180, bottom: 200 },
    row0: { top: 200, bottom: 240 },
    row1: { top: 240, bottom: 280 },
    trail: { top: 280, bottom: 290 },
    slackAriaHidden: 'true',
    scrollHeight: 300,
    clientHeight: 300,
    scrollTop: 0,
    totalExtent: 110,
    stable: true,
  });
  expect(result.resized).toEqual({
    lead: { top: 80, bottom: 100 },
    trail: { top: 180, bottom: 190 },
    scrollHeight: 200,
    clientHeight: 200,
    scrollTop: 0,
  });
  expect(result.overflow.hasSlack).toBe(false);
  expect(result.overflow.scrollTop).toBe(result.overflow.maxScroll);
  expect(result.overflow.scrollTop).toBe(150);
  expect(result.overflow.trailBottom).toBe(290);
});

// In the page: a feed of 600 posts of 40 px in a 320 px port, every tenth with a strip of 300 cards (`#strip`),
// mounted and settled. Reports measure its rows where they lay out.
async function cardFeed({ atEnd = false, flatFirst = false, cold = false } = {}) {
  const root = document.getElementById('exact-root');
  const feed = document.createElement('div');
  feed.style.cssText = 'height:320px;width:400px;overflow:auto';
  root.append(feed);
  const posts = rt.sig(Array.from({length:600}, (_, i) => i));
  const stripId = rt.sig('strip');
  const cards = rt.sig(Array.from({length:300}, (_, j) => j));
  const cardKey = j => j();
  let offscreenMounts = 0;
  const flat = root.appendChild(document.createElement('div'));
  flat.style.cssText = feed.style.cssText;
  const flatOwn = flatFirst && rt.scope(() => list.vl(flat, posts, i => i(), () => {}, {est: 100, pw: [], ph: [320]}));
  const own = rt.scope(() => list.vl(feed, posts, i => i(), (w, i) => {
    if (i() === 500) offscreenMounts++;
    const head = document.createElement('div'); head.textContent = String(i()); head.style.height = '40px'; w.append(head);
    // Every tenth post has a strip of 300 cards
    if (i() % 10 !== 0) return;
    const strip = document.createElement('div'); rt.effect(() => { strip.id = stripId(); });
    strip.style.cssText = 'display:flex;height:120px;width:400px;overflow-x:scroll;overflow-y:hidden'; w.append(strip);
    list.vl(strip, cards, cardKey, (cw, j) => {
      const card = document.createElement('div'); card.textContent = String(j()); card.style.cssText = 'width:60px;height:100px;flex:none'; cw.append(card);
    }, {x: true, est: 100, pw: [400], ph: []});
  }, {est: 100, pw: [], ph: [320], atEnd, follow: () => atEnd,
    reveal: (i, _index, id, inspect) => i() % 10 === 0 && stripId() === id ? inspect(cards, cardKey) : undefined}));
  if (!cold) { rt.settled(); await exact.lists.pending(); await exact.lists.settle(); }
  const c = [...exact.lists.internals.Lists.values()].find(c => c.el === feed);
  const report = (offset, fill = {}) => {
    const { grow = 0, ...flags } = fill;
    const f = { ...c.geometry, revision: c.revision, scroll_sequence: c.geometry.scroll_sequence + 1, offset,
      measurements: c.mounted.map(m => ({ view: m.view, epoch: m.epoch,
        size: m.wrapper.getBoundingClientRect().height + (m.position === 599 ? grow : 0) })) };
    const byView = c.prepare(f);
    if (byView) c.feedback(f, byView, { limit: null, ...flags });
  };
  return { feed, c, report, posts, stripId, mounts: () => offscreenMounts,
    remove() { if (flatOwn) rt.end(flatOwn); rt.end(own); flat.remove(); feed.remove(); rt.settled(); } };
}

test('a nested end reveal mounts its outer row before the first geometry report', async () => {
  const result = await evaluate(`(async () => {
    const { c, mounts, remove } = await (${cardFeed})({ cold: true });
    const cold = !c.geometry;
    rt.Hosts.scrollIntoView('strip', 150, 'end', 'center', 'instant', 500, null);
    const mounted = mounts() > 0;
    await exact.lists.pending(); await exact.lists.settle();
    const requests = exact.lists.intoView().map(s => s.status);
    remove();
    return { cold, mounted, requests };
  })()`);
  expect(result).toEqual({ cold: true, mounted: true, requests: ['done', 'done'] });
}, 60_000);

test('a refused nested reveal leaves every scroller where it was', async () => {
  const result = await evaluate(`(async () => {
    const { c, mounts, remove } = await (${cardFeed})({ flatFirst: true });
    const ordinary = document.createElement('div');
    ordinary.style.cssText = 'height:40px;overflow:auto';
    ordinary.innerHTML = '<div style="height:400px"></div><div id="missing-strip">Element</div>';
    document.getElementById('exact-root').append(ordinary);
    const out = [];
    const offsets = () => [document.scrollingElement, ...[...document.querySelectorAll('#exact-root *')]
      .filter(e => e.scrollHeight > e.clientHeight || e.scrollWidth > e.clientWidth)]
      .map(e => [e.id, e.scrollTop, e.scrollLeft]);
    for (const [id, post, card, reason] of [
      ['', null, 500, 'no virtualized list has id '],
      ['missing-strip', null, 150, 'no virtualized list has id missing-strip'],
      ['missing-strip', 500, 150, 'the row holds no list with id missing-strip'],
      ['strip', 500, 500, 'no row keyed n:500 in the list'],
    ]) {
      const before = offsets(), start = rt.journal.length;
      rt.Hosts.scrollIntoView(id, card, 'start', 'center', 'auto', post, null);
      rt.settled(); await exact.lists.settle();
      out.push({ before, after: offsets(), mounted: c.mounted.some(m => m.position === post),
        refused: exact.lists.intoView().some(s => s.list === id && s.status === 'refused: ' + reason),
        logged: rt.journal.slice(start).includes('scrollIntoView ' + id + ' refused: ' + reason) });
    }
    const children = c.own.kids.length;
    for (let i = 0; i < 10; i++) rt.Hosts.scrollIntoView('strip', 500, 'start', 'center', 'instant', 500, null);
    const inspection = { mounts: mounts(), children: c.own.kids.length - children };
    rt.Hosts.scrollIntoView('strip', 150, 'start', 'center', 'instant', 500, null);
    await exact.lists.settle();
    const strip = c.mounted.find(m => m.position === 500)?.inner[0];
    const revealed = c.el.scrollTop > 0 && strip?.el.scrollLeft > 0;
    ordinary.remove();
    remove();
    return { out, inspection, revealed };
  })()`);
  for (const outcome of result.out) {
    expect(outcome.after).toEqual(outcome.before);
    expect(outcome).toMatchObject({ mounted: false, refused: true, logged: true });
  }
  expect(result.inspection).toEqual({ mounts: 0, children: 0 });
  expect(result.revealed).toBe(true);
}, 60_000);

test('a card refused after its feed waited is kept with the command\'s refusals', async () => {
  const result = await evaluate(`(async () => {
    const { c, report, stripId, remove } = await (${cardFeed})({ atEnd: true });
    const refused = () => exact.lists.intoView().some(s => s.list === 'strip' && s.status === 'refused: the row holds no list with id strip');
    // The target exists when the request starts and goes while the feed waits for the reader's scroll.
    const end = c.index.maxOffset(c.geometry.port_main);
    report(end, { scrolling: true });
    rt.Hosts.scrollIntoView('strip', 150, 'start', 'center', 'auto', 500, null);
    const waited = c.requestWaits();
    rt.commit(() => rt.W(stripId, 'renamed'));
    report(end, { grow: 60 });
    const out = { waited, refused: refused(), offset: c.geometry.offset - end };
    c.intoView(c.resolve(3)[0], 'start');
    out.kept = refused();
    remove();
    return out;
  })()`);
  expect(result).toEqual({ waited: true, refused: true, offset: 60, kept: true });
}, 60_000);

test('a duplicate outer key appearing during a wait refuses both scrolls', async () => {
  const result = await evaluate(`(async () => {
    const { c, posts, report, remove } = await (${cardFeed})();
    const offsets = () => [...exact.lists.internals.Lists.values()].map(({el}) => [el.scrollTop, el.scrollLeft]);
    report(0, { scrolling: true });
    rt.Hosts.scrollIntoView('strip', 150, 'start', 'center', 'auto', 500, null);
    const waited = c.requestWaits();
    rt.commit(() => rt.W(posts, [...posts(), 500]));
    const before = offsets();
    report(0);
    rt.settled(); await exact.lists.settle();
    const status = 'refused: the list holds n:500 more than once';
    const out = { waited, before, after: offsets(),
      refused: exact.lists.intoView().some(s => s.list === 'strip' && s.status === status),
      logged: rt.journal.includes('scrollIntoView strip ' + status) };
    remove();
    return out;
  })()`);
  expect(result).toMatchObject({ waited: true, refused: true, logged: true });
  expect(result.after).toEqual(result.before);
}, 60_000);
