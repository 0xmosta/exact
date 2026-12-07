// A JS-target plan with no `navigationBack` skips `[navigationBack]` DOM queries across commits while keeping history,
// titles, site-header marking and conformance clean; a plan with `navigationBack` keeps full navigation projection
// (LLP 1047.002 D2.1, #2652).
import { afterAll, beforeAll, expect } from 'bun:test';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import { chromium, suiteBrowser } from '../../scripts/agent-launch.mjs';
import { need } from '../../scripts/coverage.mjs';
import { serveBuildTree } from '../web/serve.mjs';
import { pageCut, uncut } from './conform-cut.mjs';
import { webCompiler } from './module.mjs';

const chromeTest = need('chrome', chromium().unavailable);
const ROOT = resolve(import.meta.dir, '../..');

const ROOTLESS = `routes nav
  home "/"
  about "/about"
  notfound

component App
  state count = 0
  action bump
    count = count + 1
  action goAbout
    nav = go(nav, "/about")
  view
    column
      if top(nav).name == "about"
        head title="About"
      list
        text "Item"
      row role="tablist"
        text "Tab"
      text \`\${top(nav).name}:\${count}\` testId="status"
      button "Bump" press=bump testId="bump"
      button "About" press=goAbout testId="go-about"
`;

const ROOTED = `routes nav
  home "/"
    detail "/detail"
  notfound

component App
  action openDetail
    nav = push(nav, "/detail")
  action goBack
    nav = back(nav)
  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=\`\${e.id}\` testId="home-route"
            header
              text "Home Title" role="heading"
            button "Detail" press=openDetail testId="open-detail"
        if e.name == "detail"
          column navigationKey=\`\${e.id}\` testId="detail-route"
            header
              button "Back" id="back" press=goBack testId="back-btn"
              text "Detail Title" role="heading"
            text "Detail body" testId="detail-body"
`;

const ROOTLESS_LOCKS = `routes nav
  home "/"
  notfound

component App
  view
    column
      list
        text "Item"
      column wakelock="screen" orientationlock="portrait" testId="holder"
        @media (min-width: 800px)
          display="none"
        text "Awake"
`;

const ROOTED_SPLIT_LOCKS = `routes nav
  home "/"
    detail "/detail"
  notfound

component App
  state mode = "hidden"
  action openDetail
    nav = push(nav, "/detail")
  action useSwap
    mode = "swap"
  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back" position="relative" width="100%" height="100%"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=\`\${e.id}\` navigationSplit="320" position="absolute" inset=0 testId="list-route"
            if mode == "hidden"
              column wakelock="screen" orientationlock="portrait" testId="hidden-holder"
                @media (min-width: 840px)
                  display="none"
                text "Hidden"
            if mode == "swap"
              column wakelock="screen" orientationlock="portrait" testId="list-holder"
                text "List"
            button "Detail" press=openDetail testId="open-detail"
        if e.name == "detail"
          column navigationKey=\`\${e.id}\` position="absolute" inset=0 testId="detail-route"
            button "Swap" press=useSwap testId="use-swap"
            if mode == "swap"
              column wakelock="screen" orientationlock="landscape" testId="detail-holder"
                @media (min-width: 800px)
                  display="none"
                text "Detail"
`;

let workspace, rootlessDist, rootedDist, locksDist, splitLocksDist;

async function buildApp(name, source) {
  const dir = resolve(workspace, name);
  const dist = resolve(dir, 'dist');
  mkdirSync(dir, { recursive: true });
  writeFileSync(resolve(dir, 'app.contract'), source);
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({
    name, app: { id: `test.${name}`, name }, host: { web: {} },
  }));
  const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', name, '--out', dist, '--render', 'none', '--production'], {
    cwd: ROOT, env: { ...process.env, EXACT_APP_DIR: dir }, stdout: 'pipe', stderr: 'pipe',
  });
  const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
  expect({ name, status, error: status ? stdout + stderr : '' }).toEqual({ name, status: 0, error: '' });
  return dist;
}

async function serve(dist) {
  const server = createServer((req, res) => serveBuildTree(dist, req, res));
  await new Promise(ok => server.listen(0, '127.0.0.1', ok));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    stop: () => new Promise(ok => server.close(ok)),
  };
}

beforeAll(async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  workspace = mkdtempSync(resolve(ROOT, 'target/nav-roots-skip-'));
  [rootlessDist, rootedDist, locksDist, splitLocksDist] = await Promise.all([
    buildApp('rootless', ROOTLESS),
    buildApp('rooted', ROOTED),
    buildApp('rootless-locks', ROOTLESS_LOCKS),
    buildApp('split-locks', ROOTED_SPLIT_LOCKS),
  ]);
}, 120_000);

afterAll(() => {
  if (workspace) rmSync(workspace, { recursive: true, force: true });
});

chromeTest('a JS build without navigationBack skips [navigationBack] DOM queries across commits', async () => {
  const cut = pageCut(rootlessDist);
  const server = await serve(rootlessDist);
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage({ viewport: { width: 400, height: 600 } });
    const errors = [];
    page.on('pageerror', err => errors.push(String(err)));
    await page.addInitScript(() => {
      globalThis.__navQueries = { all: 0, one: 0, docAll: 0, docOne: 0 };
      for (const [proto, allKey, oneKey] of [
        [Element.prototype, 'all', 'one'],
        [Document.prototype, 'docAll', 'docOne'],
      ]) {
        const origAll = proto.querySelectorAll, origOne = proto.querySelector;
        proto.querySelectorAll = function (sel) {
          if (/navigationback/i.test(sel)) globalThis.__navQueries[allKey]++;
          return origAll.call(this, sel);
        };
        proto.querySelector = function (sel) {
          if (/navigationback/i.test(sel)) globalThis.__navQueries[oneKey]++;
          return origOne.call(this, sel);
        };
      }
    });
    await page.goto(server.url);
    await page.waitForFunction(() => document.querySelector('[data-testid="status"]')?.textContent === 'home:0', null, { timeout: 10_000 });
    // Wait until after-paint input-glue.js has loaded so post-paint commits exercise Input.arrive() too.
    await page.waitForFunction(() => typeof globalThis.exact?.createInputHandlers === 'function', null, { timeout: 10_000 });
    expect(await page.evaluate(() => document.title)).toBe('rootless');

    await page.getByTestId('bump').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="status"]')?.textContent === 'home:1', null, { timeout: 10_000 });
    await page.getByTestId('bump').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="status"]')?.textContent === 'home:2', null, { timeout: 10_000 });
    await page.getByTestId('go-about').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="status"]')?.textContent === 'about:2' && location.pathname === '/about', null, { timeout: 10_000 });
    expect(await page.evaluate(() => document.title)).toBe('About');

    await page.evaluate(() => history.back());
    await page.waitForFunction(() => document.querySelector('[data-testid="status"]')?.textContent === 'home:2' && location.pathname === '/', null, { timeout: 10_000 });

    expect(await page.evaluate(() => globalThis.__navQueries)).toEqual({ all: 0, one: 0, docAll: 0, docOne: 0 });
    expect(cut.behaviours).toContain('NAV_ROOTS');
    expect(cut.behaviours).toContain('TABS');
    expect(cut.behaviours).toContain('SPLITS');
    expect(await uncut(expr => page.evaluate(expr), cut)).toEqual([]);
    expect(errors).toEqual([]);
    await page.close();
  } finally {
    await browser.close();
    await server.stop();
  }
}, 60_000);

function installLockStubs() {
  const locks = globalThis.__locks = { wakeRequested: 0, wakeReleased: 0, wakeHeld: false, orientLocked: [], orientUnlocked: 0 };
  Object.defineProperty(navigator, 'wakeLock', {
    configurable: true,
    get: () => ({
      request() {
        locks.wakeRequested++;
        locks.wakeHeld = true;
        const sentinel = new EventTarget();
        sentinel.released = false;
        sentinel.release = async () => {
          if (!sentinel.released) {
            sentinel.released = true;
            locks.wakeReleased++;
            locks.wakeHeld = false;
            sentinel.dispatchEvent(new Event('release'));
          }
        };
        return Promise.resolve(sentinel);
      },
    }),
  });
  const orient = {
    type: 'portrait-primary',
    angle: 0,
    lock(type) { locks.orientLocked.push(type); return Promise.resolve(); },
    unlock() { locks.orientUnlocked++; },
  };
  Object.defineProperty(screen, 'orientation', { configurable: true, get: () => orient });
}

chromeTest('a rootless JS page with a list still updates wake and orientation locks across @media resizes and posture folds', async () => {
  const cut = pageCut(locksDist);
  expect(cut.behaviours).toContain('NAV_ROOTS');
  expect(cut.behaviours).toContain('SPLITS');

  const server = await serve(locksDist);
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage({ viewport: { width: 400, height: 600 } });
    const errors = [];
    page.on('pageerror', err => errors.push(String(err)));
    await page.addInitScript(installLockStubs);
    await page.goto(server.url);
    await page.waitForFunction(() => globalThis.__locks.wakeHeld && globalThis.__locks.orientLocked.length === 1, null, { timeout: 10_000 });
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 1, wakeReleased: 0, wakeHeld: true, orientLocked: ['portrait'], orientUnlocked: 0,
    });

    // Resize past `@media (min-width: 800px)`: the sole holder becomes `display: none` with no commit.
    await page.setViewportSize({ width: 900, height: 600 });
    await page.waitForFunction(() => !globalThis.__locks.wakeHeld && globalThis.__locks.orientUnlocked === 1, null, { timeout: 10_000 });
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 1, wakeReleased: 1, wakeHeld: false, orientLocked: ['portrait'], orientUnlocked: 1,
    });

    // Resize back below 800 px: the holder is displayed again and both locks re-acquire without a commit.
    await page.setViewportSize({ width: 400, height: 600 });
    await page.waitForFunction(() => globalThis.__locks.wakeHeld && globalThis.__locks.orientLocked.length === 2, null, { timeout: 10_000 });
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 2, wakeReleased: 1, wakeHeld: true, orientLocked: ['portrait', 'portrait'], orientUnlocked: 1,
    });

    // Fold posture change at fixed viewport size (no `resize` event): `@media (device-posture: folded)` hides the holder.
    await page.addStyleTag({ content: '@media (device-posture: folded) { [data-testid="holder"] { display: none !important; } }' });
    await page.evaluate(() => { globalThis.__resizes = 0; addEventListener('resize', () => globalThis.__resizes++); });
    const cdp = await page.context().newCDPSession(page);
    try {
      await cdp.send('Emulation.setDevicePostureOverride', { posture: { type: 'folded' } });
      await page.waitForFunction(() => !globalThis.__locks.wakeHeld && globalThis.__locks.orientUnlocked === 2, null, { timeout: 3_000 });
      expect(await page.evaluate(() => [globalThis.__resizes, globalThis.__locks])).toEqual([0, {
        wakeRequested: 2, wakeReleased: 2, wakeHeld: false, orientLocked: ['portrait', 'portrait'], orientUnlocked: 2,
      }]);

      await cdp.send('Emulation.clearDevicePostureOverride');
      await page.waitForFunction(() => globalThis.__locks.wakeHeld && globalThis.__locks.orientLocked.length === 3, null, { timeout: 3_000 });
      expect(await page.evaluate(() => [globalThis.__resizes, globalThis.__locks])).toEqual([0, {
        wakeRequested: 3, wakeReleased: 2, wakeHeld: true, orientLocked: ['portrait', 'portrait', 'portrait'], orientUnlocked: 2,
      }]);
    } finally {
      await cdp.detach();
    }
    expect(errors).toEqual([]);
    await page.close();
  } finally {
    await browser.close();
    await server.stop();
  }
}, 60_000);

chromeTest('a JS build with navigationBack keeps full navigation projection and passes conform-cut', async () => {
  const cut = pageCut(rootedDist);
  expect(cut.behaviours).not.toContain('NAV_ROOTS');

  const server = await serve(rootedDist);
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage({ viewport: { width: 400, height: 600 } });
    const errors = [];
    page.on('pageerror', err => errors.push(String(err)));
    await page.goto(server.url);
    await page.waitForFunction(() => document.querySelector('[data-testid="open-detail"]') != null && document.title === 'Home Title', null, { timeout: 10_000 });
    expect(await uncut(expr => page.evaluate(expr), cut)).toEqual([]);

    await page.getByTestId('open-detail').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="detail-body"]') != null && document.title === 'Detail Title', null, { timeout: 10_000 });
    const pushed = await page.evaluate(() => {
      const home = document.querySelector('[data-testid="home-route"]');
      const detail = document.querySelector('[data-testid="detail-route"]');
      return {
        homeHidden: home.style.visibility === 'hidden',
        homeInert: home.inert,
        detailVisible: detail.style.visibility === '' && !detail.inert,
        path: location.pathname,
      };
    });
    expect(pushed).toEqual({ homeHidden: true, homeInert: true, detailVisible: true, path: '/detail' });
    expect(await uncut(expr => page.evaluate(expr), cut)).toEqual([]);

    await page.evaluate(() => history.back());
    await page.waitForFunction(() => document.title === 'Home Title' && location.pathname === '/', null, { timeout: 10_000 });
    const popped = await page.evaluate(() => {
      const home = document.querySelector('[data-testid="home-route"]');
      return { homeVisible: home.style.visibility === '' && !home.inert, detailCount: document.querySelectorAll('[data-testid="detail-route"]').length };
    });
    expect(popped).toEqual({ homeVisible: true, detailCount: 0 });
    expect(errors).toEqual([]);
    await page.close();
  } finally {
    await browser.close();
    await server.stop();
  }
}, 60_000);

chromeTest('a rooted split JS page samples @media lock holders only after navigation projects route visibility', async () => {
  const cut = pageCut(splitLocksDist);
  expect(cut.behaviours).not.toContain('NAV_ROOTS');
  expect(cut.behaviours).not.toContain('SPLITS');

  const server = await serve(splitLocksDist);
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage({ viewport: { width: 1000, height: 600 } });
    const errors = [];
    page.on('pageerror', err => errors.push(String(err)));
    await page.addInitScript(installLockStubs);
    await page.goto(server.url);
    await page.waitForFunction(() => document.querySelector('[data-testid="open-detail"]') != null && globalThis.exact?.ready === true, null, { timeout: 10_000 });
    await page.getByTestId('open-detail').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="use-swap"]') != null && document.querySelector('[data-testid="list-route"]')?.getAttribute('data-exact-split') === 'list', null, { timeout: 10_000 });

    // Mode "hidden": holder in list route is display:none at >= 840 px and hidden by split projection below 840 px.
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 0, wakeReleased: 0, wakeHeld: false, orientLocked: [], orientUnlocked: 0,
    });
    await page.setViewportSize({ width: 500, height: 600 });
    await page.waitForFunction(() => document.querySelector('[data-testid="list-route"]')?.style.visibility === 'hidden', null, { timeout: 10_000 });
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 0, wakeReleased: 0, wakeHeld: false, orientLocked: [], orientUnlocked: 0,
    });
    await page.setViewportSize({ width: 1000, height: 600 });
    await page.waitForFunction(() => document.querySelector('[data-testid="list-route"]')?.style.visibility === '', null, { timeout: 10_000 });
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 0, wakeReleased: 0, wakeHeld: false, orientLocked: [], orientUnlocked: 0,
    });

    // Mode "swap": list holds portrait while wide, detail holds landscape while compact; never displayed together, wake stays held.
    await page.getByTestId('use-swap').click();
    await page.waitForFunction(() => globalThis.__locks.wakeHeld && globalThis.__locks.orientLocked.length === 1, null, { timeout: 10_000 });
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 1, wakeReleased: 0, wakeHeld: true, orientLocked: ['portrait'], orientUnlocked: 0,
    });

    await page.setViewportSize({ width: 600, height: 600 });
    await page.waitForFunction(() => document.querySelector('[data-testid="list-route"]')?.style.visibility === 'hidden' && globalThis.__locks.orientLocked.at(-1) === 'landscape', null, { timeout: 10_000 });
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 1, wakeReleased: 0, wakeHeld: true, orientLocked: ['portrait', 'landscape'], orientUnlocked: 0,
    });

    await page.setViewportSize({ width: 1000, height: 600 });
    await page.waitForFunction(() => document.querySelector('[data-testid="list-route"]')?.style.visibility === '' && globalThis.__locks.orientLocked.at(-1) === 'portrait', null, { timeout: 10_000 });
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    expect(await page.evaluate(() => globalThis.__locks)).toEqual({
      wakeRequested: 1, wakeReleased: 0, wakeHeld: true, orientLocked: ['portrait', 'landscape', 'portrait'], orientUnlocked: 0,
    });
    expect(await page.evaluate(() => (globalThis.exact?.journal ?? []).filter(l => l.includes('conflict')))).toEqual([]);
    expect(await uncut(expr => page.evaluate(expr), cut)).toEqual([]);
    expect(errors).toEqual([]);
    await page.close();
  } finally {
    await browser.close();
    await server.stop();
  }
}, 60_000);
