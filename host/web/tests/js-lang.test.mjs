// LLP 1115.000 D4.6: a page without strings tables keeps the manifest's `lang`,
// which screen-reader voices, hyphenation and `:lang()` read: the shell the
// development build writes (host/web-js/build.mjs), and a page the JavaScript
// runtime renders over it (host/web-js/render.mjs). A real build of an app
// that declares a language, outside the repository (`EXACT_APP_DIR`), then a
// real render of its one page.
import { test, expect, afterAll } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { renderer } from '../../web-js/render.mjs';
import { fileURLToPath } from 'node:url';
import { stageRuntime } from './stand-ins.mjs';

const ROOT = resolve(fileURLToPath(new URL('../../..', import.meta.url)));
const dir = mkdtempSync(resolve(tmpdir(), 'exact-js-lang-'));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

test('the JS build\'s shell and a rendered page keep the manifest\'s lang', async () => {
  const contract = 'shape Time\n  resolvedLocale: string\nshape Page\n  lang: string\n  dir: string\ncomponent App\n  resource time = exactTime() as shape Time\n  resource page = exactPage() as shape Page\n  view\n    column\n      text "Olá, mundo" testId="hello"\n      text `${time.resolvedLocale}|${page.lang}|${page.dir}` testId="facts"\n';
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Olá', lang: 'pt-BR', app: { id: 'com.example.ola', name: 'Olá' }, host: { web: {} } }));
  writeFileSync(resolve(dir, 'app.contract'), contract);
  const dist = resolve(dir, 'dist');
  const build = spawnSync(process.execPath, ['host/web-js/build.mjs', 'ola', '--out', dist, '--render', 'js'], { cwd: ROOT, encoding: 'utf8', env: { ...process.env, EXACT_APP_DIR: dir } });
  expect(build.status, build.stderr).toBe(0);
  expect(readFileSync(resolve(dist, 'index.html'), 'utf8')).toStartWith('<!doctype html>\n<html lang="pt-BR">\n');
  expect(JSON.parse(readFileSync(resolve(dist, 'manifest.json'), 'utf8')).lang).toBe('pt-BR');
  const page = await renderer(dist)('/');
  expect(page.html).toStartWith('<!doctype html>\n<html lang="pt-BR" dir="ltr">\n');
  expect(page.html).toContain('Olá, mundo');
  expect(page.html).toContain('|pt-BR|ltr');

  // A nested --contract entry reads the owning app's manifest lang, never an app.json beside the entry.
  mkdirSync(resolve(dir, 'views'), { recursive: true });
  writeFileSync(resolve(dir, 'views/app.json'), JSON.stringify({ name: 'Wrong', lang: 'fr', app: { id: 'com.example.wrong', name: 'Wrong' }, host: { web: {} } }));
  const nested = resolve(dir, 'views/detail.contract');
  writeFileSync(nested, contract);
  const nestedDist = resolve(dir, 'dist-nested');
  const nestedBuild = spawnSync(process.execPath, ['host/web-js/build.mjs', 'ola', '--contract', nested, '--out', nestedDist, '--render', 'js'], { cwd: ROOT, encoding: 'utf8', env: { ...process.env, EXACT_APP_DIR: dir } });
  expect(nestedBuild.status, nestedBuild.stderr).toBe(0);
  const nestedPage = await renderer(nestedDist)('/');
  expect(nestedPage.html).toStartWith('<!doctype html>\n<html lang="pt-BR" dir="ltr">\n');
  expect(nestedPage.html).toContain('|pt-BR|ltr');
}, 120000);

test('a chosen language commits atomically, persists, and initializes the next launch', async () => {
  const original = globalThis.localStorage;
  const values = new Map(), key = 'exact.state.#locale';
  let blocked = false;
  globalThis.localStorage = {
    getItem: k => values.get(k) ?? null,
    setItem(k, v) { if (blocked) throw new Error('storage blocked'); values.set(k, v); },
    removeItem(k) { if (blocked) throw new Error('storage blocked'); values.delete(k); },
  };
  // The served page's root element, with each write the runtime makes to it.
  const htmlWrites = [], html = { attributes: { lang: 'en', dir: 'ltr' } };
  for (const name of ['lang', 'dir']) Object.defineProperty(html, name, { get() { return this.attributes[name]; }, set(v) { htmlWrites.push([name, v]); this.attributes[name] = v; } });
  const page = globalThis.document;
  globalThis.document = { documentElement: html };
  let boots = 0;
  async function launch(chooses = true) {
    const here = resolve(dir, `runtime-${boots++}`);
    mkdirSync(here);
    const real = ['rt.js', 'clock.js', 'resources.js', 'tree.js', 'events.js', 'pieces.js', 'mount.js', 'strings.js', 'chosen.js', 'facts.js', 'shape.js', 'overlay.js', 'roster.js', 'router.js', 'route-pattern.js', 'schedule.js', 'resource-inspection.js', 'held.js', 'uploads.js'];
    stageRuntime(here, real, { 'navigation.js': { reportPlace: '() => "en-US\\0UTC\\0seed\\0en-US"', launchPlatform: '() => null' } });
    const rt = await import(resolve(here, 'rt.js'));
    const choice = chooses ? await import(resolve(here, 'chosen.js')) : null;
    const facts = await import(resolve(here, 'facts.js'));
    rt.strings([['en', false, { greeting: 'Hello' }], ['de', false, { greeting: 'Hallo' }], ['ar', true, { greeting: 'مرحبا' }]]);
    const slot = rt.sig(rt.locale(), 's');
    choice?.localeSlot(slot);
    const initial = rt.text(slot(), 'greeting', []).join('');
    const pageAsks = [], timeAsks = [];
    facts.page({ pageBoth: [['lang', 'dir']], pageDir: [['dir']], pageOnline: [['onLine']] }, 'en');
    const rawPage = rt.data.reserved.exactPage;
    rt.data.reserved.exactPage = (...args) => { pageAsks.push(args[2]); return rawPage(...args); };
    const pageBoth = rt.res('pageBoth', 'exactPage', () => [], '', [], '{ss}', ['', '']);
    const pageDir = rt.res('pageDir', 'exactPage', () => [], '', [], '{s}', ['']);
    const pageOnline = rt.res('pageOnline', 'exactPage', () => [], '', [], '{b}', [true]);
    rt.language(slot);
    rt.data.answer = () => { timeAsks.push(rt.resolvedLocale()); return { v: rt.resolvedLocale() }; };
    const time = rt.res('time', 'exactTime', () => [], '', [], 's', '');
    return { ...rt, ...choice, slot, initial, time, pageBoth, pageDir, pageOnline, pageAsks, timeAsks };
  }
  try {
    const r = await launch();
    expect([r.initial, r.time(), r.resolvedLanguage(), r.pageBoth(), r.pageDir(), r.pageOnline()]).toEqual(['Hello', 'en', ['en', 'ltr'], ['en', 'ltr'], ['ltr'], [true]]);
    r.pageAsks.length = 0;
    r.timeAsks.length = 0;
    // The page already carries the resolved table's `lang` and `dir` (render.mjs `htmlTag`): the start writes neither.
    expect(htmlWrites).toEqual([]);
    // Intermediate choices that return to the initial table refresh nothing.
    expect(r.commit(() => { r.setLocale('ar'); r.setLocale('en'); })).toBe(true);
    expect([r.slot(), r.pageBoth(), r.pageDir(), r.pageAsks, r.timeAsks]).toEqual(['en', ['en', 'ltr'], ['ltr'], [], []]);
    // Intermediate RTL choice ending in another LTR table refreshes only `lang` and `exactTime`, never `dir`-only.
    expect(r.commit(() => { r.setLocale('ar'); r.setLocale('de-DE'); })).toBe(true);
    expect([r.slot(), r.time(), r.locale(), r.pageBoth(), r.pageDir(), values.get(key)]).toEqual(['de', 'de', 'de', ['de', 'ltr'], ['ltr'], '"de-DE"']);
    expect([r.pageAsks.splice(0), r.timeAsks.splice(0)]).toEqual([['pageBoth'], ['de']]);
    expect(htmlWrites.splice(0)).toEqual([['lang', 'de']]);
    expect((await launch()).initial).toBe('Hallo');
    expect((await launch(false)).initial).toBe('Hello');
    const rendering = globalThis.__exactRender;
    try {
      globalThis.__exactRender = true;
      expect((await launch()).initial).toBe('Hello');
    } finally {
      if (rendering === undefined) delete globalThis.__exactRender; else globalThis.__exactRender = rendering;
    }
    let refuseArabic = true;
    r.memo(() => { if (r.slot() === 'ar' && refuseArabic) throw new r.Refusal('stop'); return 0; })();
    expect(r.commit(() => r.setLocale('ar'))).toBe(false);
    expect([r.slot(), r.time(), r.locale(), r.pageBoth(), r.pageDir(), values.get(key)]).toEqual(['de', 'de', 'de', ['de', 'ltr'], ['ltr'], '"de-DE"']);
    refuseArabic = false;
    r.pageAsks.length = 0;
    expect(r.commit(() => { r.setLocale('en'); r.setLocale('ar'); })).toBe(true);
    expect([r.slot(), r.time(), r.resolvedLanguage(), r.pageBoth(), r.pageDir(), values.get(key)]).toEqual(['ar', 'ar', ['ar', 'rtl'], ['ar', 'rtl'], ['rtl'], '"ar"']);
    // Direction changed (ltr -> rtl): both `lang` and `dir` readers re-asked, never `onLine`-only.
    expect(r.pageAsks.splice(0)).toEqual(['pageBoth', 'pageDir']);
    // Every launch above shares the page, and each wrote its own `lang`; none before this changed `dir`.
    expect([html.attributes, htmlWrites.filter(([name]) => name === 'dir')]).toEqual([{ lang: 'ar', dir: 'rtl' }, [['dir', 'rtl']]]);
    r.commit(() => r.setLocale('bad tag'));
    expect([r.slot(), values.get(key)]).toEqual(['ar', '"ar"']);
    expect(r.journal.some(line => line.includes('setLocale("bad tag") refused'))).toBe(true);
    blocked = true;
    r.commit(() => r.setLocale('de'));
    expect([r.slot(), values.get(key)]).toEqual(['de', '"ar"']);
    blocked = false;
    r.commit(() => { throw new r.Refusal('still refused'); });
    expect(values.get(key)).toBe('"ar"');
    r.commit(() => {});
    expect(values.get(key)).toBe('"de"');
    r.pageAsks.length = 0;
    r.commit(() => r.setLocale(''));
    expect([r.slot(), r.time(), r.locale(), r.pageBoth(), r.pageDir(), values.has(key)]).toEqual(['en', 'en', 'en', ['en', 'ltr'], ['ltr'], false]);
    expect(r.pageAsks.splice(0)).toEqual(['pageBoth']);
    // A delayed launch table write (`language-assets.js` `place` commit) refreshes `exactPage` selectively too.
    r.commit(() => r.W(r.slot, 'de'), 'place');
    expect([r.pageBoth(), r.pageDir(), r.pageAsks.splice(0)]).toEqual([['de', 'ltr'], ['ltr'], ['pageBoth']]);
    r.commit(() => r.W(r.slot, 'ar'), 'place');
    expect([r.pageBoth(), r.pageDir(), r.pageAsks.splice(0)]).toEqual([['ar', 'rtl'], ['rtl'], ['pageBoth', 'pageDir']]);
    expect((await launch()).initial).toBe('Hello');
  } finally {
    if (original === undefined) delete globalThis.localStorage; else globalThis.localStorage = original;
    if (page === undefined) delete globalThis.document; else globalThis.document = page;
  }
});

test('the wasm host\'s language op writes only the attribute that differs', async () => {
  const { glueDeclarations, wasmSource } = await import('./glue-fixture.mjs');
  const attributes = { lang: 'pt-BR', dir: 'ltr' }, writes = [];
  const html = {
    get lang() { return attributes.lang; }, set lang(value) { writes.push(['lang', value]); attributes.lang = value; },
    get dir() { return attributes.dir; }, set dir(value) { writes.push(['dir', value]); attributes.dir = value; },
  };
  const apply = new Function('document', `
    // What a batch reads around its ops (surface.mjs has the same stand-ins).
    const views = new Map(), retiredViews = new WeakSet(), followedScrolls = new Map(), pendingScrolls = new Map(), host = {}, root = {}, log = () => {};
    const navigation = { project() {} }, presence = { live: null }, collections = { commit() {}, restyled() {} }, motion = {}, arrange = {}, listSelection = null, inputHandlers = null;
    const prepareContexts = () => {}, runFocusCommands = () => {}, refreshSymbols = () => {}, focusAutofocus = () => {}, positionContexts = () => {}, markScrollDocument = () => {}, syncLists = () => {};
    const inertAncestor = () => false, noteFit = () => {}, noteSymbolEffect = () => {}, inputReady = false, agentKeepsStore = false;
    let headOp = null, headTitle, headAddress; const pageSaid = () => [];
    ${glueDeclarations(wasmSource, ['apply'])}
    return apply;
  `)({ documentElement: html });
  const language = (lang, dir) => { apply({ ops: [{ op: 'language', lang, dir }] }); return writes.splice(0); };
  // A rendered page already carries both (host/render/src/page.rs).
  expect(language('pt-BR', 'ltr')).toEqual([]);
  expect(language('ar', 'rtl')).toEqual([['lang', 'ar'], ['dir', 'rtl']]);
  // A no-table plan with manifest `lang="pt-BR"` emits both attributes; switching back updates both.
  expect(language('pt-BR', 'ltr')).toEqual([['lang', 'pt-BR'], ['dir', 'ltr']]);
  expect(attributes).toEqual({ lang: 'pt-BR', dir: 'ltr' });
  // Only the attribute that differs is written.
  expect(language('de', 'ltr')).toEqual([['lang', 'de']]);
  expect(attributes).toEqual({ lang: 'de', dir: 'ltr' });
});
