import { hostFixtureFile as readFileSync, glueDeclarations } from './glue-fixture.mjs';
import { expect } from 'bun:test';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests } from '../../../scripts/coverage.mjs';

// `hover` on both web targets, under real input: a mouse and a pen hover, a finger does not (LLP 1008:
// UIHoverGestureRecognizer, which a finger never drives).
const engineTest = await engineTests(['chromium']);

function serve() {
  return Bun.serve({ port: 0, hostname: '127.0.0.1', async fetch(req) {
    const path = new URL(req.url).pathname;
    if (path === '/') return new Response(`<!doctype html><style>body { margin: 0 } #exact-root > div { width: 100px; height: 100px }</style>
      <div id="exact-root"><div id="js"></div><div id="wasm"></div></div>`, { headers: { 'content-type': 'text/html' } });
    if (path === '/host/web-js/names.js') return new Response('export const sourceTypes = [];', { headers: { 'content-type': 'text/javascript' } });
    if (!path.startsWith('/host/')) return new Response(null, { status: 404 });
    const local = Bun.file(new URL(`../../..${path}`, import.meta.url));
    const file = await local.exists() ? local : Bun.file(new URL(`../../..${path.replace('/web-js/', '/web/')}`, import.meta.url));
    return await file.exists() ? new Response(readFileSync(file.name), { headers: { 'content-type': 'text/javascript' } }) : new Response(null, { status: 404 });
  } });
}

engineTest.chromium('a mouse and a pen hover and a finger does not, on the JS target and the wasm host', async () => {
  const browser = await suiteBrowser(), server = serve();
  try {
    const page = await browser.newPage({ hasTouch: true });
    await page.goto(server.url.href);
    await page.evaluate(async () => {
      const { on, onHover } = await import('/host/web-js/events.js');
      const { scope } = await import('/host/web-js/rt.js');
      window.heard = { js: [], wasm: [] };
      scope(() => on(document.querySelector('#js'), 'hover', over => heard.js.push(over), onHover));
    });
    const glue = readFileSync(new URL('../glue.js', import.meta.url), 'utf8');
    await page.addScriptTag({ content: `(() => {
      const el = document.querySelector('#wasm'), views = new Map([[1, el]]), retiredViews = new Set(), inputReady = true, page = null;
      // 2 is the runner's hover enter and 3 its leave.
      const now = () => 0, send = () => {}, wasm = { exact_dispatch: (id, kind) => heard.wasm.push(kind === 2) };
      const host = { inputReady, page, wasm };
      ${glueDeclarations(glue, ['attach'])}
      attach(el, 1, ['hover']);
    })();` });
    const heard = () => page.evaluate(() => ({ js: heard.js.splice(0), wasm: heard.wasm.splice(0) }));
    const hovered = { js: [true, false], wasm: [true, false] };

    await page.touchscreen.tap(50, 50);
    await page.touchscreen.tap(50, 150);
    expect(await heard()).toEqual({ js: [], wasm: [] });

    // The mouse after a tap: a hybrid device's pointer still hovers.
    await page.mouse.move(50, 50);
    await page.mouse.move(50, 150);
    await page.mouse.move(50, 250);
    expect(await heard()).toEqual(hovered);

    await page.evaluate(() => {
      for (const el of document.querySelectorAll('#js, #wasm'))
        for (const type of ['pointerenter', 'pointerleave']) el.dispatchEvent(new PointerEvent(type, { pointerType: 'pen' }));
    });
    expect(await heard()).toEqual(hovered);
  } finally { server.stop(true); await browser.close(); }
}, 60000);
