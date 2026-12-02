// A tinted raster (LLP 1011 §3) under the page's rule for `data-exact-tinted` (neutral.css): what its style computes
// to beside a build's class, and that a picture which is no longer a template has its own paint again. The page's
// stylesheet is a default build's (look.mjs).
import { afterAll, beforeAll, describe, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync as readBuilt, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { chromium, suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests } from '../../../scripts/coverage.mjs';
import { encodePng } from '../../../scripts/png.mjs';
import { withLook } from '../look.mjs';
import { hostFixtureFile as readFileSync } from './glue-fixture.mjs';

const ROOT = resolve(import.meta.dir, '../../..');
const engineTest = await engineTests();
const sheet = withLook(readFileSync(new URL('../index.html', import.meta.url), 'utf8')).match(/<style>([\s\S]*?)<\/style>/)[1];
const mark = `data:image/png;base64,${Buffer.from(encodePng({ width: 4, height: 4, data: new Uint8Array(64).fill(255) })).toString('base64')}`;
// `.c1` is a build's class for the picture, nested under the root as the build nests it: its size, its tint, its file,
// and a fill and a position its author wrote. No build writes a `mask-repeat`: it shows the rule outranks the class.
const picture = id => `<img id="${id}" class="c1" data-exact-tinted alt="" src="${mark}">`;
const page = `<!doctype html><style>${sheet}
  #exact-root { .c1 { display: block; width: 16px; height: 16px; --exact-tint: rgb(255, 0, 0); background-color: rgb(0, 0, 255); object-position: 0% 0%; mask-image: url("${mark}"); mask-repeat: repeat-x; } }</style>
  <div id="exact-root">${picture('plain')}</div>`;
const computed = tab => tab.evaluate(() => {
  const style = getComputedStyle(document.getElementById('plain'));
  return [style.backgroundColor, style.maskSize, style.maskRepeat, style.maskPosition, style.maskOrigin, style.maskClip, style.objectPosition];
});
const template = ['100% 100%', 'no-repeat', '50% 50%', 'content-box', 'content-box', '-100000px 0px'];

for (const engine of ['chromium', 'webkit']) engineTest[engine](`${engine}: a tinted picture's fill, mask and offset are the page's rule's, and its own again once it is no template`, async () => {
  const browser = await suiteBrowser(engine);
  try {
    const tab = await browser.newPage();
    await tab.setContent(page);
    expect([engine, await computed(tab)]).toEqual([engine, ['rgb(255, 0, 0)', ...template]]);
    // A fit the glue writes on the picture (symbol-geometry.js `tintFit`) is its own style, which the rule yields to.
    await tab.evaluate(() => { const style = document.getElementById('plain').style; style.setProperty('mask-size', 'contain'); style.setProperty('mask-position', '0% 100%'); });
    expect((await computed(tab)).slice(1, 4)).toEqual(['contain', 'no-repeat', '0% 100%']);
    await tab.evaluate(() => { const plain = document.getElementById('plain'); plain.removeAttribute('data-exact-tinted'); plain.removeAttribute('style'); });
    expect([engine, await computed(tab)]).toEqual([engine, ['rgb(0, 0, 255)', 'auto', 'repeat-x', '0% 0%', 'border-box', 'border-box', '0% 0%']]);
  } finally { await browser.close(); }
}, 30000);

// An app built with Bun's renderer and served: a literal picture, whose class holds its mask, and a bound one, whose
// own style does.
describe('a build of tinted pictures', () => {
  const app = mkdtempSync(join(tmpdir(), 'exact-tinted-')), dist = join(app, 'dist');
  let server;
  beforeAll(() => {
    if (chromium().unavailable) return;
    mkdirSync(join(app, 'assets'));
    for (const name of ['a', 'b', 'c']) writeFileSync(join(app, `assets/${name}.svg`), '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2h12v12H2z"/></svg>');
    writeFileSync(join(app, 'app.json'), JSON.stringify({ name: 'tinted', app: { id: 'com.exact.tinted', name: 'Tinted' } }));
    writeFileSync(join(app, 'app.contract'), `routes nav
  home "/" render=build

component App
  state n = 0
  action flip
    n = 1 - n
  view
    column
      image "assets/a.svg" -exact-tint-color="currentcolor" width=16 height=16 alt="" testId="literal"
      image (n == 0 ? "assets/b.svg" : "assets/c.svg") -exact-tint-color="currentcolor" width=16 height=16 alt="" testId="bound"
      button "Swap" press=flip testId="swap"
`);
    const built = spawnSync(process.execPath, [resolve(ROOT, 'host/web-js/build.mjs'), 'tinted', '--out', dist, '--render', 'js'], { cwd: ROOT, env: { ...process.env, EXACT_APP_DIR: app }, encoding: 'utf8' });
    expect(built.status, built.stdout + built.stderr).toBe(0);
    server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: (request) => {
      const path = new URL(request.url).pathname, file = Bun.file(join(dist, path.endsWith('/') ? `${path}index.html` : path));
      return file.size ? new Response(file) : new Response('missing', { status: 404 });
    } });
  }, 600_000);
  afterAll(() => { server?.stop(true); rmSync(app, { recursive: true, force: true }); });
  // The agent's page (`?agent=1`) has `exact.ready`, which resolves once the page is adopted.
  const open = async (browser) => {
    const tab = await browser.newPage();
    await tab.goto(`http://127.0.0.1:${server.port}/?agent=1`);
    await tab.waitForFunction(() => globalThis.exact?.ready);
    await tab.evaluate(() => globalThis.exact.ready.then(() => null));
    return tab;
  };
  const pictures = tab => tab.evaluate(() => ['literal', 'bound'].map((id) => {
    const picture = document.querySelector(`[data-testid="${id}"]`), style = getComputedStyle(picture);
    return [id, style.backgroundColor === style.color, style.maskImage.replace(/^.*\/|-[^-.]*(?=\.svg)|"\)$/g, ''),
      style.maskSize, style.maskRepeat, style.maskPosition, style.maskOrigin, style.maskClip, style.objectPosition];
  }));

  engineTest.chromium('chromium: the served page holds a picture\'s file and the sheet the rest, which computes to the template', async () => {
    const served = readBuilt(join(dist, 'index.html'), 'utf8');
    expect(served.match(/mask-(?:size|repeat|position|origin|clip):/g)).toHaveLength(5);
    const browser = await suiteBrowser('chromium');
    try {
      const tab = await open(browser);
      expect(await pictures(tab)).toEqual([
        ['literal', true, 'a.svg', ...template],
        ['bound', true, 'b.svg', ...template],
      ]);
      await tab.click('[data-testid="swap"]');
      await tab.waitForFunction(() => getComputedStyle(document.querySelector('[data-testid="bound"]')).maskImage.includes('/c-'));
      expect((await pictures(tab))[1]).toEqual(['bound', true, 'c.svg', ...template]);
    } finally { await browser.close(); }
  }, 60_000);
});
