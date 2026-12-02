// image-source.js: a plan that binds an image's source and can name no symbol itself loads symbols.js when data first
// names one. First the module alone, beside stand-ins for the runtime and symbols.js; then a built app in a browser,
// under the agent, and as a served page.
import { afterAll, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { open } from '../../scripts/agent.mjs';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { engineTests } from '../../scripts/coverage.mjs';
import { builtFile } from './content-names.mjs';
import { webCompiler } from './module.mjs';

const ROOT = resolve(import.meta.dir, '../..');
const engineTest = await engineTests(['chromium', 'webkit']);
// Every directory a test made: a build is shared by the tests after the one that made it.
const made = [];
afterAll(() => { for (const dir of made) rmSync(dir, { recursive: true, force: true }); });

/** image-source.js beside a runtime that is `rt` and a symbols.js that is `symbolsModule`. */
function staged(rt, symbolsModule) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-image-source-'));
  made.push(dir);
  copyFileSync(resolve(import.meta.dir, 'image-source.js'), resolve(dir, 'image-source.js'));
  writeFileSync(resolve(dir, 'rt.js'), 'export const { PropHooks, inflight, journal, clock, owner, scope, onEnd } = globalThis.imageSourceRt;\n');
  writeFileSync(resolve(dir, 'symbols.js'), symbolsModule);
  globalThis.imageSourceRt = rt;
  return import(resolve(dir, 'image-source.js'));
}
// `effect`: the effect a source is written under; `scope` runs under a child of the one it is given.
const runtime = () => {
  const rt = { PropHooks: {}, inflight: { n: 0 }, journal: [], clock: { now: 7 }, ends: [], effect: null,
    owner: () => rt.effect, onEnd: f => rt.ends.push(f),
    scope: (f, parent) => { const was = rt.effect; rt.effect = `under ${parent}`; try { f(); } finally { rt.effect = was; } } };
  rt.write = (e, v, effect = e.name) => { rt.effect = effect; try { return rt.PropHooks.src(e, v); } finally { rt.effect = null; } };
  return rt;
};
const picture = (name, attrs = {}) => {
  const map = new Map(Object.entries(attrs));
  return { name, localName: 'img', map, getAttribute: k => map.get(k) ?? null, removeAttribute: k => map.delete(k) };
};
const settled = async rt => { while (rt.inflight.n) await Bun.sleep(1); };

test('a plain source is the picture\'s own, and a symbol or an app:/ file waits for symbols.js and ends at its last source', async () => {
  const rt = runtime();
  let arrive;
  Object.assign(rt, { arrived: new Promise(r => { arrive = r; }), tables: [], drawn: [], refreshes: 0 });
  // symbols.js as the module sees it: its hook goes over the one there, and it answers its refresh.
  const { sources } = await staged(rt, `import { PropHooks, owner } from './rt.js';
    const rt = globalThis.imageSourceRt;
    await rt.arrived;
    export function symbols(table) {
      const prior = PropHooks.src;
      rt.tables.push(table);
      PropHooks.src = (e, v) => prior?.(e, v) || (rt.drawn.push([e.name, v, owner()]), true);
      return () => rt.refreshes++;
    }`);
  rt.PropHooks.src = (e, v) => !!v?.startsWith('swatch:'); // a package's scheme, hooked first
  sources();

  const plain = picture('plain', { src: 'assets/old.png' });
  expect([rt.write(plain, 'assets/a.png'), rt.write(plain, 'swatch:red'), rt.write({ localName: 'iframe' }, 'app:/page.html')]).toEqual([false, true, false]);
  expect([rt.write(plain, `data:image/png;base64,${'A'.repeat(1024 * 1024)}`), plain.map.has('src'), rt.journal]).toEqual([true, false, ['t=7 image refused: a data: source is over 1048576 bytes']]);
  expect(rt.inflight.n).toBe(0);

  const first = picture('first', { src: 'assets/old.png' }), changed = picture('changed'), back = picture('back', { src: 'assets/old.png' });
  const served = picture('served', { src: 'data:placeholder', 'data-symbol-source': 'symbol:share' }), file = picture('file'), ended = picture('ended');
  expect([rt.write(first, 'symbol:share'), first.map.has('src')]).toEqual([true, false]);
  rt.write(changed, 'symbol:share'); rt.write(changed, 'symbol:heart');
  rt.write(back, 'symbol:share');
  expect(rt.write(back, 'assets/b.png')).toBe(false);
  rt.write(served, 'symbol:share'); rt.write(file, 'app:/data/a.png');
  const ends = rt.ends.length;
  rt.write(ended, 'symbol:share');
  rt.ends[ends]();
  // A served symbol keeps its placeholder; one load is out for all of them, and nothing is drawn before it lands.
  expect([served.map.get('src'), rt.inflight.n, rt.drawn]).toEqual(['data:placeholder', 1, []]);

  arrive();
  await settled(rt);
  expect([rt.tables, rt.refreshes]).toEqual([[{}], 1]);
  expect(rt.drawn).toEqual([['first', 'symbol:share', 'under first'], ['changed', 'symbol:heart', 'under changed'], ['served', 'symbol:share', 'under served'], ['file', 'app:/data/a.png', 'under file']]);
  // symbols.js's hook is over this one now, which only lets the package's go first.
  expect([rt.write(plain, 'symbol:heart'), rt.write(plain, 'swatch:red'), rt.drawn.length]).toEqual([true, true, 5]);
});

test('symbols.js that does not load is said each time, and the next symbol asks for it again', async () => {
  const rt = runtime();
  const { sources } = await staged(rt, "throw new Error('offline');");
  sources();
  const first = picture('first', { src: 'assets/old.png' });
  expect(rt.write(first, 'symbol:share')).toBe(true);
  await settled(rt);
  expect([first.map.has('src'), rt.journal]).toEqual([false, ['t=7 symbols: unavailable: offline']]);
  rt.write(picture('second'), 'symbol:heart');
  expect(rt.inflight.n).toBe(1);
  await settled(rt);
  expect(rt.journal.length).toBe(2);
});

// The picture's source is a plain file until `n` is 2, then a symbol the plan's strings do not name: assembled, as a
// data module's answer would be. `named` writes the same source as one string, which links symbols.js from the start.
const app = ({ n = 0, named = false, routes = '' } = {}) => `${routes}component App
  state n = ${n}
  state scheme = "symbol"
  state loads = 0
  action next
    n = n + 1
  action loaded
    loads = loads + 1
  view
    column
      button "Next" press=next testId="next"
      image (n == 2 ? ${named ? '"symbol:share"' : '`${scheme}:share`'} : "assets/a.svg") width=16 height=16 alt="" load=loaded testId="pic"
      text \`\${loads}\` testId="loads"
`;
function build(name, contract, render) {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  mkdirSync(resolve(ROOT, 'target'), { recursive: true });
  const dir = mkdtempSync(resolve(ROOT, `target/image-source-${name}-`)), dist = resolve(dir, 'dist');
  made.push(dir);
  mkdirSync(resolve(dir, 'assets'));
  writeFileSync(resolve(dir, 'assets/a.svg'), '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16"/></svg>');
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Image Source', app: { id: `test.image-source.${name}`, name: 'Image Source' }, host: { web: {} } }));
  writeFileSync(resolve(dir, 'app.contract'), contract);
  const built = spawnSync(process.execPath, ['host/web-js/build.mjs', `image-source-${name}`, '--out', dist, '--render', render], { cwd: ROOT, env: { ...process.env, EXACT_APP_DIR: dir }, encoding: 'utf8' });
  expect({ status: built.status, error: built.status ? built.stdout + built.stderr : '' }).toEqual({ status: 0, error: '' });
  return dist;
}
/** `dist` served, each request's path in `requests`; a script whose name matches `late` answers after 300 ms. */
function serve(dist, requests = [], late = null) {
  return Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(request) {
    const path = decodeURIComponent(new URL(request.url).pathname);
    requests.push(path);
    if (late?.test(path)) await Bun.sleep(300);
    const file = path.startsWith('/shared/') ? resolve(ROOT, 'host/web', path.slice(8)) : resolve(dist, path === '/' ? 'index.html' : path.slice(1));
    return existsSync(file) ? new Response(Bun.file(file)) : new Response('Not found', { status: 404 });
  } });
}
const shown = page => page.evaluate(() => {
  const e = document.querySelector('[data-testid="pic"]');
  return { src: (e.getAttribute('src') ?? '').replace(/^(data:image\/svg\+xml|assets\/a)[^]*$/, '$1'), source: e.getAttribute('data-symbol-source'), drawn: !!e.getAttribute('data-symbol-path') && !!e.style.getPropertyValue('--exact-symbol-mask'),
    loads: document.querySelector('[data-testid="loads"]').textContent, symbols: typeof globalThis.exact?.refreshSymbols };
});
const file = { src: 'assets/a', source: null, drawn: false }, symbol = { src: 'data:image/svg+xml', source: 'symbol:share', drawn: true };

let onUse;
const onUseBuild = () => (onUse ??= build('on-use', app(), 'none'));

for (const engine of ['chromium', 'webkit']) engineTest[engine](`${engine}: symbols.js is a chunk the entry prepares, and runs when the picture's source first is a symbol`, async () => {
  const dist = onUseBuild(), requests = [], server = serve(dist, requests), browser = await suiteBrowser(engine);
  try {
    const chunk = Object.values(JSON.parse(readFileSync(resolve(dist, 'routes.json'), 'utf8')).files).find(name => /^symbols-.*\.js$/.test(name));
    expect([existsSync(resolve(dist, chunk)), readFileSync(resolve(dist, builtFile(dist, 'app.js')), 'utf8').includes(chunk)]).toEqual([true, true]);

    const page = await browser.newPage(), errors = [];
    page.on('pageerror', error => errors.push(String(error)));
    page.on('requestfailed', request => errors.push(request.url()));
    await page.goto(server.url.href);
    const press = async (loads, drawn) => {
      await page.click('[data-testid="next"]');
      await page.waitForFunction(([loads, drawn]) => document.querySelector('[data-testid="loads"]').textContent === loads && !!document.querySelector('[data-testid="pic"]').style.getPropertyValue('--exact-symbol-mask') === drawn, [loads, drawn]);
      return shown(page);
    };
    await page.waitForFunction(() => document.querySelector('[data-testid="loads"]')?.textContent === '1');
    expect([engine, await shown(page)]).toEqual([engine, { ...file, loads: '1', symbols: 'undefined' }]);
    expect(await press('1', false)).toEqual({ ...file, loads: '1', symbols: 'undefined' });
    // symbols.js has run (`symbols`). A symbol fires no `load`; the file after it fires its own.
    expect(await press('1', true)).toEqual({ ...symbol, loads: '1', symbols: 'function' });
    expect(await press('2', false)).toEqual({ ...file, loads: '2', symbols: 'function' });
    // The chunk was fetched as the entry started, and no source that is no URL was.
    expect([requests.includes(`/${chunk}`), requests.filter(path => path.includes('symbol:')), errors]).toEqual([true, [], []]);
  } finally { await browser.close(); server.stop(true); }
}, 60000);

test('the agent\'s settle waits for symbols.js, so a drive reads the symbol and never the wait for it', async () => {
  const server = serve(onUseBuild(), [], /^\/symbols-/);
  let session;
  try {
    session = await open({ host: 'web', url: server.url.href });
    await session.tap('next');
    await session.tap('next');
    expect(await session.clock('settle')).toMatchObject({ settled: true });
    expect(await session.carrier.evaluate(`(() => { const e = document.querySelector('[data-testid="pic"]'); return [e.getAttribute('data-symbol-source'), !!e.style.getPropertyValue('--exact-symbol-mask')]; })()`)).toEqual(['symbol:share', true]);
  } finally { await session?.close(); server.stop(true); }
}, 60000);

engineTest.chromium('chromium: a served symbol is the markup a plan that names it serves, and its page writes no more to it than that plan\'s does', async () => {
  // The picture's attributes in name order: the two plans write the same ones in different orders.
  const routes = 'routes nav\n  home "/" render=build\n\n', picture = html => html.match(/<img[^>]*data-testid="pic"[^>]*>/)[0].match(/ [\w-]+(?:="[^"]*")?/g).sort().join('');
  const dists = [false, true].map(named => build(named ? 'served-named' : 'served', app({ n: 2, named, routes }), 'js'));
  const [served, named] = dists.map(dist => picture(readFileSync(resolve(dist, 'index.html'), 'utf8')));
  expect(served).toContain('data-symbol-path="M');
  expect(served).toBe(named);
  expect(served).toContain(' data-symbol-source="symbol:share"');

  // Every attribute of the picture that changes while the page starts, but its style, where the mask goes: the
  // placeholder's `src`, in both.
  const writes = async (dist) => {
    const server = serve(dist, [], /^\/symbols-/), browser = await suiteBrowser('chromium');
    try {
      const page = await browser.newPage();
      await page.addInitScript(() => {
        globalThis.writes = [];
        new MutationObserver(records => { for (const r of records) if (r.target.getAttribute?.('data-testid') === 'pic' && r.attributeName !== 'style' && r.oldValue !== r.target.getAttribute(r.attributeName)) writes.push(r.attributeName); })
          .observe(document, { attributes: true, attributeOldValue: true, subtree: true });
      });
      await page.goto(server.url.href);
      await page.waitForFunction(() => !!document.querySelector('[data-testid="pic"]').style.getPropertyValue('--exact-symbol-mask'));
      await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
      return await page.evaluate(() => writes);
    } finally { await browser.close(); server.stop(true); }
  };
  expect(await writes(dists[0])).toEqual(await writes(dists[1]));
}, 90000);
