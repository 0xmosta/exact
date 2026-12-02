// LLP 1039 D9: the JS target answers exactViewport().keyboardHeight as the
// browser reports the keys: the VirtualKeyboard rect, else the visual viewport.
import { test, expect } from 'bun:test';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(fileURLToPath(new URL('../../..', import.meta.url)));

async function served(contract, drive, options = {}, init = null) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-keyboard-height-'));
  let server, browser;
  try {
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Keyboard height', app: { id: 'com.example.keyboardheight', name: 'Keyboard height' }, host: { web: {} } }));
    writeFileSync(resolve(dir, 'app.contract'), contract);
    const dist = resolve(dir, 'dist');
    const build = spawnSync(process.execPath, ['host/web-js/build.mjs', 'keyboard-height', '--out', dist, '--render', 'js'], {
      cwd: ROOT, encoding: 'utf8', env: { ...process.env, EXACT_APP_DIR: dir },
    });
    expect(build.status, build.stderr + build.stdout).toBe(0);
    server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: req => {
      const path = new URL(req.url).pathname;
      if (['/navigation.js', '/grant-admission.js'].includes(path)) return new Response(Bun.file(resolve(dist, '.gen', path.slice(1))));
      return new Response(Bun.file(resolve(dist, path === '/' ? 'index.html' : path.slice(1))));
    } });
    browser = await suiteBrowser();
    const page = await browser.newPage(options);
    if (init) await page.addInitScript(init);
    await page.goto(`http://127.0.0.1:${server.port}/?agent`);
    await page.waitForFunction(() => typeof globalThis.exact?.agentSettled === 'function');
    const resource = () => page.evaluate(async () => (await exact.agentSettled({ op: 'state' })).resources.viewport);
    // Polled from here: a page function's promise is truthy before it settles.
    const until = async (holds, what) => {
      let v;
      for (let i = 0; i < 200; i++) {
        v = await resource();
        if (holds(v)) return v;
        await Bun.sleep(50);
      }
      throw new Error(`${what}: the resource is ${JSON.stringify(v)}`);
    };
    await drive({ page, resource, until, cdp: await page.context().newCDPSession(page) });
  } finally {
    await browser?.close();
    server?.stop(true);
    rmSync(dir, { recursive: true, force: true });
  }
}

// Desktop Chrome draws no software keyboard: the visual viewport stands in
// for one, shrinking from the bottom as a phone's keys make it, and then the
// VirtualKeyboard API's rect, which wins where the page overlays the keys.
test('keyboardHeight is what the keyboard covers', () => served([
  'shape Viewport',
  '  keyboardHeight: number',
  'component App',
  '  resource viewport = exactViewport() as shape Viewport',
  '  view',
  '    text `${viewport.keyboardHeight}` testId="keyboard"',
  '',
].join('\n'), async ({ page, resource, until }) => {
  expect((await resource()).keyboardHeight).toBe(0);
  const keys = height => page.evaluate(height => {
    window.keys = height;
    visualViewport.dispatchEvent(new Event('resize'));
  }, height);
  await keys(291);
  await until(v => v.keyboardHeight === 291, 'the visual viewport\'s keyboard');
  await page.waitForFunction(() => document.querySelector('[data-testid="keyboard"]')?.textContent === '291');
  expect(await page.evaluate(async () => (await exact.agentSettled({ op: 'layout' })).env['keyboard-inset-height'])).toBe(291);
  // Scrolled down 40 inside the layout viewport: its bottom is 40 nearer the keys.
  await page.evaluate(() => { window.scrolled = 40; visualViewport.dispatchEvent(new Event('resize')); });
  await until(v => v.keyboardHeight === 251, 'the visual viewport scrolled');
  await page.evaluate(() => { window.scrolled = 0; });
  await keys(0);
  await until(v => v.keyboardHeight === 0, 'the keys gone');
  await page.evaluate(() => { window.keysApi = 336; navigator.virtualKeyboard.dispatchEvent(new Event('geometrychange')); });
  await until(v => v.keyboardHeight === 336, 'the VirtualKeyboard API\'s rect');
}, {}, () => {
  const height = Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'height').get;
  Object.defineProperty(VisualViewport.prototype, 'height', { configurable: true, get() { return height.call(this) - (window.keys ?? 0); } });
  Object.defineProperty(VisualViewport.prototype, 'offsetTop', { configurable: true, get() { return window.scrolled ?? 0; } });
  if (navigator.virtualKeyboard) {
    Object.defineProperty(navigator.virtualKeyboard, 'boundingRect', { configurable: true, get: () => new DOMRect(0, innerHeight - (window.keysApi ?? 0), innerWidth, window.keysApi ?? 0) });
  }
}), 180000);

// Under `interactive-widget=resizes-content`, without the VirtualKeyboard
// API, Chromium's keys shrink the page itself: both viewports and the root's
// client box lose them, nothing is over the page, and the honest overlap is 0,
// its height the shorter one. The test's viewport shrinks as that page does.
test('keyboardHeight under resizes-content without the VirtualKeyboard API is 0', () => served([
  'shape Viewport',
  '  keyboardHeight: number',
  '  height: number',
  'component App',
  '  resource viewport = exactViewport() as shape Viewport',
  '  state name = ""',
  '  action edit(v: string)',
  '    name = v',
  '  view',
  '    column interactive-widget="resizes-content"',
  '      input value=name input=edit aria-label="Name" testId="name"',
  '',
].join('\n'), async ({ page, resource, until }) => {
  const { width, height: full } = page.viewportSize();
  await page.focus('[data-testid="name"]');
  await page.setViewportSize({ width, height: full - 300 });
  await until(v => v.height === full - 300, 'the page the keys shrank');
  expect((await resource()).keyboardHeight).toBe(0);
}, {}, () => {
  if (navigator.virtualKeyboard) Object.defineProperty(navigator, 'virtualKeyboard', { configurable: true, value: undefined });
}), 180000);

// Safari ignores `interactive-widget` and has no VirtualKeyboard API: its keys shrink only the visual viewport. Under
// `resizes-content` the root then takes the visual viewport's height, so its panels end above the keys, and its tab bar
// along the bottom is hidden, as the keys cover UIKit's; `keyboardHeight` is the keys', which still cover the layout
// viewport. Each route's scroller fills it, so it would scroll the page if the route showed alone in the window
// (page-scroll.js): the covered bar still stands under it, so a route pushed while the keys are up leaves the root fitted.
test('under resizes-content keys that shrink only the visual viewport shorten the root, cover its tab bar and read as keyboardHeight', () => served([
  'routes nav',
  '  tab home "/"',
  '    detail "/detail"',
  '  tab saved "/saved"',
  '',
  'shape Viewport',
  '  keyboardHeight: number',
  '  height: number',
  'component App',
  '  resource viewport = exactViewport() as shape Viewport',
  '  action pick(name: string)',
  '    nav = select(nav, name)',
  '  action open',
  '    nav = push(nav, path("detail"))',
  '  view',
  '    main navigationKey=`${top(nav).id}` navigationBack="back" interactive-widget="resizes-content" width="100%" height="100%" display="flex" flex-direction="column"',
  '      column testId="panels" flex=1 min-height=0 position="relative"',
  '        for t in nav.tabs key=t.name',
  '          column role="tabpanel" id=`panel-${t.name}` position="absolute" inset=0',
  '            for e in t.stack key=e.id',
  '              column navigationKey=`${e.id}` position="absolute" inset=0',
  '                scroll width="100%" height="100%"',
  '                  button press=open testId=`open-${e.name}`',
  '                    text `${viewport.keyboardHeight}`',
  '      row role="tablist" testId="bar" position="sticky" bottom=0',
  '        for t in nav.tabs key=t.name',
  '          button role="tab" aria-controls=`panel-${t.name}` aria-selected=(nav.tab == t.name) press=pick(t.name)',
  '            text t.name',
  '',
].join('\n'), async ({ page, until }) => {
  const read = height => page.evaluate(height => new Promise(done => requestAnimationFrame(() => {
    window.keys = height;
    visualViewport.dispatchEvent(new Event('resize'));
    requestAnimationFrame(() => {
      const bar = document.querySelector('[data-testid="bar"]'), panels = document.querySelector('[data-testid="panels"]');
      done([bar.getClientRects().length, bar.getBoundingClientRect().bottom, panels.getBoundingClientRect().bottom,
        visualViewport.height, innerHeight]);
    });
  })), height);
  const full = await read(0);
  expect(full[0]).toBe(1);
  expect(full[1]).toBe(full[4]);
  expect(full[2]).toBeLessThan(full[1]);
  expect(await read(300)).toEqual([0, 0, full[4] - 300, full[4] - 300, full[4]]);
  const layoutHeight = full[4];
  await until(v => v.keyboardHeight === 300 && v.height === layoutHeight, 'the keys over the layout viewport');
  await page.click('[data-testid="open-home"]');
  await page.waitForSelector('[data-testid="open-detail"]');
  expect(await page.evaluate(() => [document.documentElement.hasAttribute('data-scrolldocument'),
    document.querySelector('[data-testid="panels"]').getBoundingClientRect().bottom])).toEqual([false, layoutHeight - 300]);
  expect(await read(0)).toEqual(full);
  expect(await page.evaluate(() => document.documentElement.hasAttribute('data-scrolldocument'))).toBe(false);
}, { viewport: { width: 390, height: 800 } }, () => {
  if (navigator.virtualKeyboard) Object.defineProperty(navigator, 'virtualKeyboard', { configurable: true, value: undefined });
  const read = Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'height').get;
  Object.defineProperty(VisualViewport.prototype, 'height', { configurable: true, get() { return read.call(this) - (window.keys ?? 0); } });
}), 180000);
