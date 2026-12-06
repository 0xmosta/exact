import { afterAll, beforeAll, expect } from 'bun:test';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests, need } from '../../../scripts/coverage.mjs';
import { webCompiler } from '../../web-js/module.mjs';
import { renderedPages } from '../../web-js/rendered-pages.mjs';

const root = resolve(import.meta.dir, '../../..');
const wasmDist = process.env.EXACT_WEB_DIST;
const engines = await engineTests();
let dir, jsServer, wasmServer;
beforeAll(async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  dir = mkdtempSync(resolve(root, 'target/event-records-'));
  const id = wasmDist ? JSON.parse(readFileSync(resolve(wasmDist, 'exact.json'))).app.id : 'test.event-records';
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Events', app: { id, name: 'Events' } }));
  writeFileSync(resolve(dir, 'app.contract'), `component App
  state presses = ""
  state pointers = ""
  state menus = ""
  action pressed(e: MouseEvent)
    presses = \`\${presses}\${e.detail}:\${e.pointerType};\`
  action down(e: PointerEvent)
    pointers = \`\${pointers}\${e.pointerType}:\${e.isPrimary ? "yes" : "no"};\`
  action menu(e: PointerEvent)
    menus = \`\${menus}\${e.isPrimary ? "yes" : "no"};\`
  view
    column
      button "Press" testId="button" press=pressed contextmenu=menu touch-action="manipulation"
      box testId="box" tabindex=0 press=pressed width=100 height=60
        text "Press"
      scroll width=160 height=90 -exact-max-zoom=3
        box testId="zoom-press" width=140 height=80 press=pressed
          text "Zoom content"
      row
        box testId="a" pointerdown=down width=100 height=60 touch-action="none"
        box testId="b" pointerdown=down width=100 height=60 touch-action="none"
      text presses testId="presses"
      text pointers testId="pointers"
      text menus testId="menus"
`);
  const dist = resolve(dir, 'dist');
  const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', 'event-records', '--out', dist], {
    cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, stdout: 'pipe', stderr: 'pipe',
  });
  const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
  expect(status, stdout + stderr).toBe(0);
  const serve = (tree) => Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(request) {
    const path = new URL(request.url).pathname;
    const file = path === '/event-records.plan' ? resolve(dist, 'app.plan')
      : resolve(tree, path === '/' ? 'index.html' : path.slice(1));
    return existsSync(file) ? new Response(Bun.file(file)) : new Response('Not found', { status: 404 });
  } });
  jsServer = serve(dist);
  if (wasmDist) wasmServer = serve(wasmDist);
}, 180_000);

afterAll(() => {
  jsServer?.stop(true);
  wasmServer?.stop(true);
  if (dir) rmSync(dir, { recursive: true, force: true });
});

for (const [engine, wasm] of [['chromium', false], ['firefox', false], ['webkit', false], ['chromium', true]]) {
  const check = wasm && !wasmDist ? need('fixture', 'build a wasm web dist and name it with EXACT_WEB_DIST') : engines[engine];
  check(`${engine} ${wasm ? 'wasm' : 'JS'} delivers click count, device and primary status`, async () => {
    const browser = await suiteBrowser(engine);
    try {
      const page = await browser.newPage({ hasTouch: true });
      await page.goto(new URL('?agent', (wasm ? wasmServer : jsServer).url).href);
      if (wasm) {
        await page.waitForFunction(() => globalThis.exact?.reload && document.getElementById('exact-root')?.dataset.bootMs != null);
        await page.evaluate(async () => {
          await exact.ready;
          await exact.reload(new Uint8Array(await (await fetch('/event-records.plan')).arrayBuffer()), true);
        });
      }
      const button = page.getByTestId('button');
      const box = page.getByTestId('box');
      const heard = (name, value) => page.waitForFunction(([id, expected]) =>
        document.querySelector(`[data-testid="${id}"]`)?.textContent === expected, [name, value], { timeout: 5000 });
      await page.waitForFunction(() => document.querySelector('[data-testid="a"]')?.$pointer || document.querySelector('[data-testid="a"]')?.exactPointerDown);
      await button.click();
      await heard('presses', '1:mouse;');
      await button.dblclick();
      await heard('presses', '1:mouse;1:mouse;2:mouse;');
      for (const target of [button, box]) {
        await target.focus();
        await page.keyboard.press('Enter');
        await page.keyboard.press('Space');
      }
      await button.evaluate(el => el.click());
      await heard('presses', '1:mouse;1:mouse;2:mouse;0:;0:;0:;0:;0:;');
      await button.tap();
      await heard('presses', '1:mouse;1:mouse;2:mouse;0:;0:;0:;0:;0:;1:touch;');
      await button.evaluate(el => el.dispatchEvent(new PointerEvent('click', { bubbles: true, detail: -1, pointerType: 'pen' })));
      await heard('presses', '1:mouse;1:mouse;2:mouse;0:;0:;0:;0:;0:;1:touch;-1:pen;');
      await button.click({ button: 'right' });
      await heard('menus', 'no;');
      if (engine === 'chromium') await button.press('Shift+F10');
      else await button.evaluate(el => el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })));
      await heard('menus', 'no;no;');
      await page.evaluate(() => {
        const emit = (node, type, id, isPrimary) => node.dispatchEvent(new PointerEvent(`pointer${type}`, {
          bubbles: true, pointerId: id, pointerType: 'touch', isPrimary,
          button: 0, buttons: type === 'down' ? 1 : 0,
        }));
        const [a, b] = ['a', 'b'].map(id => document.querySelector(`[data-testid="${id}"]`));
        emit(a, 'down', 20, true);
        emit(b, 'down', 21, false);
        emit(a, 'up', 20, true);
        emit(a, 'down', 22, false);
      });
      await page.getByTestId('a').click();
      await heard('pointers', 'touch:yes;touch:no;touch:no;mouse:yes;');
    } finally { await browser.close(); }
  }, 30_000);
}

engines.chromium('zoom holds a single tap and delivers its original click count and device', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage({ hasTouch: true });
    await page.goto(new URL('?agent', jsServer.url).href);
    await page.waitForFunction(() => document.querySelector('[data-exact-zoom-layer]') && typeof globalThis.exact?.agentSettled === 'function');
    await page.evaluate(() => {
      globalThis.clicks = [];
      addEventListener('click', event => clicks.push([event.detail, event.pointerType ?? '', event.isTrusted]), true);
    });
    await page.getByTestId('zoom-press').tap();
    expect(await page.evaluate(() => clicks)).toEqual([[1, 'touch', true]]);
    expect(await page.getByTestId('presses').textContent()).toBe('');
    await page.evaluate(() => exact.agentSettled({ op: 'clock', to: 299 }));
    expect(await page.evaluate(() => clicks)).toEqual([[1, 'touch', true]]);
    expect(await page.getByTestId('presses').textContent()).toBe('');
    await page.evaluate(() => exact.agentSettled({ op: 'clock', to: 300 }));
    expect(await page.evaluate(() => clicks)).toEqual([[1, 'touch', true], [1, '', false]]);
    expect(await page.getByTestId('presses').textContent()).toBe('1:touch;');
  } finally { await browser.close(); }
});

engines.chromium('a rendered page retains the press sample that wakes it, including with a connected page module', async () => {
  const fixture = `routes nav
  home "/" render=build activate=interaction

component App
  state sample = ""
  state opened = false
  state focused = false
  action picked(e: MouseEvent)
    sample = \`\${sample}\${e.detail}:\${e.pointerType}:\${e.clientX}:\${e.clientY}:\${e.shiftKey ? "shift" : ""};\`
  action open
    opened = true
  action focusField
    focused = true
  view
    column
      button "Press" press=picked
      button "Open" press=open
      if opened
        input autofocus=true focus=focusField
      text (focused ? "focused" : "") testId="focused"
      text sample testId="sample"
`;
  const module = 'modules/web/index.js';
  for (const files of [{}, { [module]: 'export function connect() { globalThis.connected = true; }' }]) {
    await renderedPages(fixture, async (_, html, dist) => {
      const server = Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(request) {
        const path = new URL(request.url).pathname;
        if (path === '/') return new Response(html(''), { headers: { 'Content-Type': 'text/html' } });
        const file = Bun.file(resolve(dist, path.slice(1)));
        return await file.exists() ? new Response(file) : new Response(null, { status: 404 });
      } });
      const browser = await suiteBrowser('chromium');
      try {
        const page = await browser.newPage();
        await page.goto(server.url.href);
        if (files[module]) await page.waitForFunction(() => globalThis.connected);
        expect(await page.evaluate(() => self.exact.ready)).toBeUndefined();
        await page.getByRole('button', { name: 'Press' }).click({ modifiers: ['Shift'] });
        await page.waitForFunction(() => document.querySelector('[data-testid="sample"]').textContent);
        expect(await page.getByTestId('sample').textContent()).toBe('1:mouse:0:0:;');
        await page.goto(server.url.href);
        if (files[module]) await page.waitForFunction(() => globalThis.connected);
        await page.evaluate(() => {
          const button = document.querySelector('button');
          const event = new PointerEvent('click', {
            bubbles: true, cancelable: true, detail: 2, pointerType: 'pen',
          });
          button.dispatchEvent(event);
          button.dispatchEvent(event);
        });
        await page.waitForFunction(() => document.querySelector('[data-testid="sample"]').textContent.split(';').length > 2);
        expect(await page.getByTestId('sample').textContent()).toBe('2:pen:0:0:;2:pen:0:0:;');
        await page.goto(server.url.href);
        await page.getByRole('button', { name: 'Open' }).click();
        await page.locator('input').waitFor();
        expect(await page.evaluate(() => document.activeElement.textContent)).toBe('Open');
        expect(await page.getByTestId('focused').textContent()).toBe('');
      } finally {
        await browser.close();
        server.stop(true);
      }
    }, files);
  }
}, 60_000);

engines.chromium('a web module emitting press delivers a neutral MouseEvent', async () => {
  const cases = [
    ['expanded', 'log = `${log}${e.detail}:${e.pointerType}:${e.clientX}:${e.clientY};`', '0::0:0;'],
    ['legacy', 'log = `${log}${e.clientX}:${e.clientY};`', '0:0;'],
  ];
  const browser = await suiteBrowser('chromium');
  try {
    for (const [name, body, expected] of cases) {
      const appDir = mkdtempSync(resolve(root, `target/event-records-module-${name}-`));
      let server;
      try {
        writeFileSync(resolve(appDir, 'app.json'), JSON.stringify({
          name: 'Module Press', app: { id: `test.module-press-${name}`, name: 'Module Press' }, modules: ['press-module'],
        }));
        writeFileSync(resolve(appDir, 'app.contract'), `component App
  state log = ""
  action pressed(e: MouseEvent)
    ${body}
  view
    column
      press-module press=pressed
      text log testId="log"
`);
        mkdirSync(resolve(appDir, 'modules/web'), { recursive: true });
        writeFileSync(resolve(appDir, 'modules/web/index.js'), `
          export const abi = 1;
          export const roster = { 'press-module': { snapshot: false } };
          export function create(_tag, _element, _props, event) {
            globalThis.emitNativePress = () => event(0);
            return {};
          }
          export function setProps() {}
          export function destroy() {}
        `);
        const dist = resolve(appDir, 'dist');
        const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', `module-press-${name}`, '--out', dist], {
          cwd: root, env: { ...process.env, EXACT_APP_DIR: appDir }, stdout: 'pipe', stderr: 'pipe',
        });
        const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
        expect(status, stdout + stderr).toBe(0);
        server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(request) {
          const path = new URL(request.url).pathname;
          const file = resolve(dist, path === '/' ? 'index.html' : path.slice(1));
          return existsSync(file) ? new Response(Bun.file(file)) : new Response('Not found', { status: 404 });
        } });
        const page = await browser.newPage();
        await page.goto(new URL('?agent', server.url).href);
        await page.waitForFunction(() => typeof globalThis.emitNativePress === 'function' && typeof globalThis.exact?.agentSettled === 'function');
        await page.evaluate(() => globalThis.emitNativePress());
        await page.waitForFunction(() => document.querySelector('[data-testid="log"]')?.textContent || exact.journal.some(line => line.includes('refused')), null, { timeout: 5000 });
        expect(await page.getByTestId('log').textContent(), name).toBe(expected);
        const logs = await page.evaluate(() => exact.agentSettled({ op: 'logs' }));
        expect(logs.lines.filter(line => line.includes('refused')), name).toEqual([]);
        await page.close();
      } finally {
        server?.stop(true);
        rmSync(appDir, { recursive: true, force: true });
      }
    }
  } finally { await browser.close(); }
}, 60_000);
