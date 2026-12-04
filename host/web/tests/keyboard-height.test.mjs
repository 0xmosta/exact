// LLP 1039 D9: the JS target answers exactViewport().keyboardHeight as the
// browser reports the keys: the VirtualKeyboard rect, else the visual viewport.
import { test, expect } from 'bun:test';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { drivable } from '../../../scripts/coverage.mjs';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(fileURLToPath(new URL('../../..', import.meta.url)));

async function served(contract, drive, { viewport, init, engines = ['chromium'] } = {}) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-keyboard-height-'));
  let server;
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
    const failures = [];
    for (const engine of await drivable(engines)) {
      let browser;
      try {
        browser = await suiteBrowser(engine);
        const page = await browser.newPage({ viewport });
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
        await drive({ page, resource, until });
      } catch (error) {
        failures.push(`${engine}: ${error.stack}`);
      } finally {
        await browser?.close();
      }
    }
    if (failures.length) throw new Error(failures.join('\n'));
  } finally {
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
  // Panned down 40 inside the layout viewport: its bottom is 40 nearer the keys. A pan fires only `scroll`.
  const pan = offsetTop => page.evaluate(offsetTop => {
    window.scrolled = offsetTop;
    visualViewport.dispatchEvent(new Event('scroll'));
  }, offsetTop);
  await pan(40);
  await until(v => v.keyboardHeight === 251, 'the visual viewport panned');
  await pan(0);
  await until(v => v.keyboardHeight === 291, 'the visual viewport panned back');
  await keys(0);
  await until(v => v.keyboardHeight === 0, 'the keys gone');
  // With no keys up, a page pinched to twice its size has room to pan and no overlap to move: no commit answers a pan
  const zoom = scale => page.evaluate(scale => {
    window.zoomed = scale;
    visualViewport.dispatchEvent(new Event('resize'));
  }, scale);
  await zoom(2);
  const state = () => page.evaluate(async () => {
    const { epoch, resources } = await exact.agentSettled({ op: 'state' });
    return [epoch, resources.viewport.keyboardHeight];
  });
  const [before] = await state();
  await pan(40);
  expect(await state()).toEqual([before, 0]);
  await pan(0);
  await zoom(1);
  await page.evaluate(() => { window.keysApi = 336; navigator.virtualKeyboard.dispatchEvent(new Event('geometrychange')); });
  await until(v => v.keyboardHeight === 336, 'the VirtualKeyboard API\'s rect');
}, { init: () => {
  const height = Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'height').get;
  Object.defineProperty(VisualViewport.prototype, 'height', { configurable: true, get() { return height.call(this) / (window.zoomed ?? 1) - (window.keys ?? 0); } });
  Object.defineProperty(VisualViewport.prototype, 'scale', { configurable: true, get() { return window.zoomed ?? 1; } });
  Object.defineProperty(VisualViewport.prototype, 'offsetTop', { configurable: true, get() { return window.scrolled ?? 0; } });
  if (navigator.virtualKeyboard) {
    Object.defineProperty(navigator.virtualKeyboard, 'boundingRect', { configurable: true, get: () => new DOMRect(0, innerHeight - (window.keysApi ?? 0), innerWidth, window.keysApi ?? 0) });
  }
} }), 180000);

// Under `interactive-widget=resizes-content`, without the VirtualKeyboard
// API, Chromium's keys shrink the page itself: both viewports and the root's
// client box lose them, nothing is over the page, and the honest overlap is 0,
// its height the shorter one. The test's viewport shrinks as that page does.
// A root whose height changes with nothing over it scrolls nothing: the focused
// field the reader scrolled away stays there.
test('under resizes-content keys that shrink both viewports read as no keyboardHeight, and a focused field scrolled away stays there', () => served([
  'shape Viewport',
  '  keyboardHeight: number',
  '  height: number',
  'component App',
  '  resource viewport = exactViewport() as shape Viewport',
  '  state name = ""',
  '  action edit(v: string)',
  '    name = v',
  '  view',
  '    column interactive-widget="resizes-content" height="100%"',
  '      scroll height="100%" testId="scroller"',
  '        column height=1000',
  '        input value=name input=edit aria-label="Name" testId="name"',
  '',
].join('\n'), async ({ page, resource, until }) => {
  const { width, height: full } = page.viewportSize();
  const scroller = page.getByTestId('scroller');
  expect(await scroller.evaluate(el => {
    const field = el.querySelector('input');
    el.scrollTop = el.scrollHeight;
    field.focus({ preventScroll: true });
    el.scrollTop = 0;
    return document.activeElement === field && field.getBoundingClientRect().top >= el.getBoundingClientRect().bottom;
  }), 'the focused field is out of view before resize').toBe(true);
  await page.setViewportSize({ width, height: full - 300 });
  await until(v => v.height === full - 300, 'the page the keys shrank');
  expect((await resource()).keyboardHeight).toBe(0);
  expect(await scroller.evaluate(async el => {
    await new Promise(requestAnimationFrame);
    return { focused: document.activeElement === el.querySelector('input'), scrollTop: el.scrollTop };
  }), 'a frame after the resize').toEqual({ focused: true, scrollTop: 0 });
}, { init: () => {
  if (navigator.virtualKeyboard) Object.defineProperty(navigator, 'virtualKeyboard', { configurable: true, value: undefined });
} }), 180000);

// Safari ignores `interactive-widget` and has no VirtualKeyboard API: its keys shrink only the visual viewport. Under
// `resizes-content` the root then takes the visual viewport's height, so its panels end above the keys, and its tab bar
// along the bottom is hidden, as the keys cover UIKit's; `keyboardHeight` is the keys', which still cover the layout
// viewport. Each route's scroller fills it, so it would scroll the page if the route showed alone in the window
// (page-scroll.js): the covered bar still stands under it, so a route pushed while the keys are up leaves the root fitted.
// The root is fitted before the commit that answers the `resize` projects, so by the time the event's listeners return
// the bar has gone, or is back. Each engine runs its listeners in its own order (`onVisualViewport`), so each engine
// runs this. A frame later a focused field the keys would cover is in the middle of what is left of its scroller; one
// already whole above them has not moved, nor has a focused button out of view, and keys that hold their height or
// lose some leave the field where the reader has scrolled it.
test('under resizes-content keys that shrink only the visual viewport shorten the root before the commit that answers them, cover its tab bar, reveal the focused field and read as keyboardHeight', () => served([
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
  '  state name = ""',
  '  action edit(v: string)',
  '    name = v',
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
  '                scroll width="100%" height="100%" testId=`scroll-${e.name}`',
  '                  button press=open testId=`open-${e.name}`',
  '                    text `${viewport.keyboardHeight}`',
  '                  if e.name == "home"',
  '                    column height=620',
  '                    input value=name input=edit aria-label="Name" testId="name"',
  '                    column height=300',
  '      row role="tablist" testId="bar" position="sticky" bottom=0',
  '        for t in nav.tabs key=t.name',
  '          button role="tab" aria-controls=`panel-${t.name}` aria-selected=(nav.tab == t.name) press=pick(t.name)',
  '            text t.name',
  '',
].join('\n'), async ({ page, until }) => {
  const read = (height, focus = false) => page.evaluate(async ([height, focus]) => {
    await new Promise(requestAnimationFrame);
    const byId = id => document.querySelector(`[data-testid="${id}"]`);
    const root = document.getElementById('exact-root'), bar = byId('bar'), panels = byId('panels');
    const boxes = () => ({ barBoxes: bar.getClientRects().length, barBottom: bar.getBoundingClientRect().bottom,
      panelsBottom: panels.getBoundingClientRect().bottom, rootBottom: root.getBoundingClientRect().bottom,
      visualHeight: visualViewport.height, layoutHeight: innerHeight });
    const field = byId('name'), scroller = byId('scroll-home');
    let fieldBelowFit, fieldCentred;
    if (focus) {
      field.focus({ preventScroll: true });
      const { top, bottom } = field.getBoundingClientRect(), scroll = scroller.getBoundingClientRect();
      fieldBelowFit = document.activeElement === field && top >= scroll.top && bottom <= scroll.bottom &&
        top >= root.getBoundingClientRect().bottom - height;
    }
    // A smooth scroller would still be on its way a frame later
    scroller.style.scrollBehavior = focus ? 'smooth' : '';
    window.keys = height;
    visualViewport.dispatchEvent(new Event('resize'));
    const now = boxes();
    await new Promise(requestAnimationFrame);
    const frame = boxes();
    scroller.style.scrollBehavior = '';
    if (focus) {
      const { top, bottom } = field.getBoundingClientRect();
      fieldCentred = document.activeElement === field && Math.abs((top + bottom) / 2 - (scroller.getBoundingClientRect().top + frame.rootBottom) / 2) < 1;
    }
    return { now, frame, fieldBelowFit, fieldCentred };
  }, [height, focus]);
  const full = (await read(0)).frame, { layoutHeight } = full, fitted = layoutHeight - 300;
  expect(full.barBoxes).toBe(1);
  expect(full.barBottom).toBe(layoutHeight);
  expect(full.panelsBottom).toBeLessThan(full.barBottom);
  // What the keys must leave where it is, each scrolled to the scroller's end: a focused button, which is out of view
  // and no editor, and the focused field, which is then whole above the keys
  const unmoved = await page.evaluate(async () => {
    const scroller = document.querySelector('[data-testid="scroll-home"]');
    const through = async id => {
      const el = document.querySelector(`[data-testid="${id}"]`);
      el.focus({ preventScroll: true });
      scroller.scrollTop = scroller.scrollHeight;
      const { top, bottom } = el.getBoundingClientRect(), port = scroller.getBoundingClientRect();
      await keysTo(300);
      const moved = el.getBoundingClientRect().top - top;
      await keysTo(0);
      scroller.scrollTop = 0;
      return { focused: document.activeElement === el, inView: top >= port.top && bottom <= port.bottom - 300, moved };
    };
    return { button: await through('open-home'), field: await through('name') };
  });
  const arriving = await read(300, true);
  await until(v => v.keyboardHeight === 300 && v.height === layoutHeight, 'the keys over the layout viewport');
  const scrolledAway = await page.evaluate(async () => {
    const scroller = document.querySelector('[data-testid="scroll-home"]'), field = document.querySelector('[data-testid="name"]');
    scroller.scrollTop = 0;
    const away = document.activeElement === field && field.getBoundingClientRect().top >= scroller.getBoundingClientRect().bottom;
    const offsets = { away };
    for (const [keys, height] of [['the same keys', 300], ['shorter keys', 240]]) {
      await keysTo(height);
      offsets[keys] = scroller.scrollTop;
    }
    await keysTo(300);
    return offsets;
  });
  await page.click('[data-testid="open-home"]');
  await page.waitForSelector('[data-testid="open-detail"]');
  const pushed = await page.evaluate(() => ({ pageScrolls: document.documentElement.hasAttribute('data-scrolldocument'),
    panelsBottom: document.querySelector('[data-testid="panels"]').getBoundingClientRect().bottom }));
  const leaving = await read(0);
  const underKeys = { barBoxes: 0, barBottom: 0, panelsBottom: fitted, rootBottom: fitted, visualHeight: fitted, layoutHeight };
  expect({
    'keys arriving in the resize task': arriving.now,
    'keys leaving in the resize task': leaving.now,
    'what the keys leave where it is': unmoved,
    'field starts in view below the fit': arriving.fieldBelowFit,
    'focused field is in the middle of its scroller after a frame': arriving.fieldCentred,
    'keys arriving after a frame': arriving.frame,
    'scroll offsets a frame after each resize, the focused field scrolled away': scrolledAway,
    'push under the keys': pushed,
    'keys leaving after a frame': leaving.frame,
    'page scrolls after the keys leave': await page.evaluate(() => document.documentElement.hasAttribute('data-scrolldocument')),
  }).toEqual({
    'keys arriving in the resize task': underKeys,
    'keys leaving in the resize task': full,
    'what the keys leave where it is': { button: { focused: true, inView: false, moved: 0 }, field: { focused: true, inView: true, moved: 0 } },
    'field starts in view below the fit': true,
    'focused field is in the middle of its scroller after a frame': true,
    'keys arriving after a frame': underKeys,
    'scroll offsets a frame after each resize, the focused field scrolled away': { away: true, 'the same keys': 0, 'shorter keys': 0 },
    'push under the keys': { pageScrolls: false, panelsBottom: fitted },
    'keys leaving after a frame': full,
    'page scrolls after the keys leave': false,
  });
}, { engines: ['chromium', 'firefox', 'webkit'], viewport: { width: 390, height: 800 }, init: () => {
  if (navigator.virtualKeyboard) Object.defineProperty(navigator, 'virtualKeyboard', { configurable: true, value: undefined });
  const read = Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'height').get;
  Object.defineProperty(VisualViewport.prototype, 'height', { configurable: true, get() { return read.call(this) - (window.keys ?? 0); } });
  window.keysTo = async height => {
    window.keys = height;
    visualViewport.dispatchEvent(new Event('resize'));
    await new Promise(requestAnimationFrame);
  };
} }), 180000);

// LLP 1039 D11: `keyboardgeometrychange` on root `main` fires after D9 commits,
// agrees with `exactViewport().keyboardHeight`, handles `keyboard height <points|clear>`,
// ignores real keyboard changes while overridden, and refuses `await keyboard` naming `keyboard height`.
test('keyboardgeometrychange fires after D9 commit, honors keyboard height override, and refuses await keyboard', () => served([
  'shape Viewport',
  '  keyboardHeight: number',
  'component App',
  '  resource viewport = exactViewport() as shape Viewport',
  '  state log = ""',
  '  action onKeys(e: KeyboardGeometryEvent)',
  '    log = `${log}${e.height}/${viewport.keyboardHeight};`',
  '  view',
  '    main keyboardgeometrychange=onKeys',
  '      text log testId="log"',
  '',
].join('\n'), async ({ page }) => {
  const log = () => page.evaluate(async () => (await exact.agentSettled({ op: 'state' })).slots.log);
  const keys = height => page.evaluate(height => {
    window.keys = height;
    visualViewport.dispatchEvent(new Event('resize'));
  }, height);
  expect(await log()).toBe('');
  await keys(291);
  expect(await log()).toBe('291/291;');
  // Unchanged overlap announces nothing.
  await keys(291);
  expect(await log()).toBe('291/291;');
  // Synthetic keyboard height overrides real keyboard while tracking it underneath.
  const set = await page.evaluate(() => exact.agentSettled({ op: 'keyboard', height: 320 }));
  expect(set.keyboard).toEqual({ height: 320, synthetic: true });
  expect(await log()).toBe('291/291;320/320;');
  // Real keyboard changes while overridden do not publish.
  await keys(180);
  expect(await log()).toBe('291/291;320/320;');
  // Synthetic zero announces 0.
  expect((await page.evaluate(() => exact.agentSettled({ op: 'keyboard', height: 0 }))).keyboard).toEqual({ height: 0, synthetic: true });
  expect(await log()).toBe('291/291;320/320;0/0;');
  // Clear restores tracked real keyboard height (180) and announces it.
  expect((await page.evaluate(() => exact.agentSettled({ op: 'keyboard', clear: true }))).keyboard).toEqual({ height: 180, synthetic: false });
  expect(await log()).toBe('291/291;320/320;0/0;180/180;');
  // `await keyboard overlap` and `no overlap` fail immediately naming `keyboard height`.
  for (const which of ['overlap', 'no-overlap']) {
    const reply = await page.evaluate(w => exact.agentSettled({ op: 'keyboard', await: w }), which);
    expect(reply.error).toContain('keyboard height');
  }
}, { init: () => {
  const height = Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'height').get;
  Object.defineProperty(VisualViewport.prototype, 'height', { configurable: true, get() { return height.call(this) - (window.keys ?? 0); } });
} }), 180000);

// LLP 1039 D11: JS target registers keyboard listeners when root `main` hears
// `keyboardgeometrychange` even if the app does not read `exactViewport()`.
test('keyboardgeometrychange works without exactViewport()', () => served([
  'component App',
  '  state heights = ""',
  '  action onKeys(e: KeyboardGeometryEvent)',
  '    heights = `${heights}${e.height};`',
  '  view',
  '    main keyboardgeometrychange=onKeys',
  '      text heights testId="heights"',
  '',
].join('\n'), async ({ page }) => {
  const heights = () => page.evaluate(async () => (await exact.agentSettled({ op: 'state' })).slots.heights);
  expect(await heights()).toBe('');
  await page.evaluate(() => { window.keys = 260; visualViewport.dispatchEvent(new Event('resize')); });
  expect(await heights()).toBe('260;');
  await page.evaluate(() => exact.agentSettled({ op: 'keyboard', height: 0 }));
  expect(await heights()).toBe('260;0;');
  await page.evaluate(() => exact.agentSettled({ op: 'keyboard', clear: true }));
  expect(await heights()).toBe('260;0;260;');
}, { init: () => {
  const height = Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'height').get;
  Object.defineProperty(VisualViewport.prototype, 'height', { configurable: true, get() { return height.call(this) - (window.keys ?? 0); } });
} }), 180000);
