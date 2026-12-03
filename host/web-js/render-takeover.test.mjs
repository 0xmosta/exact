import { expect } from 'bun:test';
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium, suiteBrowser } from '../../scripts/agent-launch.mjs';
import { need } from '../../scripts/coverage.mjs';
import { webCompiler } from './module.mjs';

const root = resolve(import.meta.dir, '../..');
const chromeTest = need('chrome', chromium().unavailable);

async function buildSite(name, contract) {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const dir = mkdtempSync(resolve(root, `target/${name}-test-`)), dist = resolve(dir, 'dist');
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name, app: { id: `test.${name}`, name }, host: { web: {} } }));
  writeFileSync(resolve(dir, 'app.contract'), contract);
  const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', name, '--out', dist, '--render', 'js'], {
    cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, stdout: 'pipe', stderr: 'pipe',
  });
  const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
  expect({ status, error: status ? stdout + stderr : '' }).toEqual({ status: 0, error: '' });
  return { dir, dist };
}

async function withServedRender(name, contract, fn) {
  let dir, child;
  try {
    const built = await buildSite(name, contract);
    dir = built.dir;
    let log = '';
    child = spawn(process.execPath, ['host/web-js/render.mjs', built.dist, '--serve', '--port', '0'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'] });
    const url = await new Promise((ok, fail) => {
      const check = b => {
        log += b;
        const match = /http:\/\/127\.0\.0\.1:(\d+)\//.exec(log);
        if (match && log.includes('(serving')) {
          clearTimeout(limit);
          ok(`http://127.0.0.1:${match[1]}`);
        }
      };
      const limit = setTimeout(() => fail(new Error(`render.mjs --serve timed out:\n${log}`)), 15000);
      child.stdout.on('data', check);
      child.stderr.on('data', check);
      child.once('exit', code => { clearTimeout(limit); if (!log.includes('(serving')) fail(new Error(`render.mjs --serve exited (${code}):\n${log}`)); });
    });
    return await fn({ url });
  } finally {
    if (child && child.exitCode === null) {
      const ended = new Promise(r => child.once('exit', r));
      child.kill('SIGTERM');
      await ended;
    }
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
}

chromeTest('render.mjs --serve renders selectionchange= and iframe navigate= routes and keeps selectionchange live on takeover', async () => {
  await withServedRender('selectionchange-ssr', `routes nav
  home "/" render=request
  cached "/cached" render=cached

component App
  state caret = "0..0"
  action moved(e: InputEvent)
    caret = \`\${e.selectionStart}..\${e.selectionEnd}\`
  action textMoved(e: Selection)
    caret = e.text
  action navDone(e: FrameNavigation)
    caret = e.url
  view
    column
      input id="city" aria-label="City" value="Paris" selectionchange=moved
      text "Selectable" id="prose" selectionchange=textMoved
      iframe id="guest" src="about:blank" navigate=navDone
      text caret testId="caret"
`, async ({ url }) => {
    for (const path of ['/', '/cached']) {
      const res = await fetch(`${url}${path}`, { headers: { accept: 'text/html' } });
      const html = await res.text();
      expect([path, res.status, html.includes('id="city"')]).toEqual([path, 200, true]);
    }
    const browser = await suiteBrowser();
    try {
      const page = await browser.newPage();
      await page.addInitScript(() => {
        document.addEventListener('readystatechange', () => {
          if (document.readyState !== 'interactive') return;
          const el = document.getElementById('city');
          globalThis.__servedInput = el;
          el?.focus();
        });
      });
      await page.goto(`${url}/?agent=1`);
      await page.waitForFunction(() => document.getElementById('exact-root')?.dataset.bootMs != null, null, { timeout: 10000 });
      const adopted = await page.evaluate(() => ({
        sameNode: document.getElementById('city') === globalThis.__servedInput,
        focused: document.activeElement?.id ?? null,
      }));
      expect(adopted).toEqual({ sameNode: true, focused: 'city' });
      await page.evaluate(() => {
        const el = document.getElementById('city');
        el.setSelectionRange(1, 4);
        el.dispatchEvent(new Event('selectionchange'));
      });
      await page.waitForFunction(() => document.querySelector('[data-testid="caret"]')?.textContent === '1..4', null, { timeout: 5000 });
      await page.close();
    } finally { await browser.close(); }
  });
}, 60000);

chromeTest('render.mjs --serve serves bound tabindex without writing 0 first on takeover and updates on press', async () => {
  await withServedRender('bound-tabindex-ssr', `routes nav
  home "/" render=request

component App
  state stop = 0
  action pick(n: number)
    stop = n
  view
    column
      row role="grid" aria-label="Seats"
        row role="row"
          for n in [0, 1, 2, 3] key=n
            text \`\${n}\` id=\`seat-\${n}\` role="gridcell" tabindex=(n == stop ? 0 : -1) press=pick(n)
`, async ({ url }) => {
    const raw = await (await fetch(`${url}/`, { headers: { accept: 'text/html' } })).text();
    const attrOf = id => new RegExp(`id="${id}"[^>]*tabindex="([^"]*)"|tabindex="([^"]*)"[^>]*id="${id}"`).exec(raw)?.slice(1).find(Boolean);
    expect(['seat-0', 'seat-1', 'seat-2', 'seat-3'].map(attrOf)).toEqual(['0', '-1', '-1', '-1']);
    const browser = await suiteBrowser();
    let releaseEntry;
    try {
      const page = await browser.newPage();
      let markRequested;
      const entryRequested = new Promise(ok => { markRequested = ok; });
      const entryGate = new Promise(ok => { releaseEntry = ok; });
      await page.route('**/app-*.js', async route => {
        markRequested();
        await entryGate;
        await route.continue();
      });
      await page.addInitScript(() => {
        const seen = globalThis.__tabWrites = {};
        const record = recs => {
          for (const m of recs) {
            const id = m.target.id || m.target.localName;
            (seen[id] ??= []).push(`${m.oldValue}->${m.target.getAttribute('tabindex')}`);
          }
        };
        globalThis.__recordTabWrites = record;
        document.addEventListener('readystatechange', () => {
          if (document.readyState !== 'interactive') return;
          globalThis.__servedSeats = ['seat-0', 'seat-1', 'seat-2', 'seat-3'].map(id => document.getElementById(id));
          const observer = globalThis.__tabObserver = new MutationObserver(record);
          observer.observe(document.getElementById('exact-root'), { subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ['tabindex'] });
        });
      });
      await page.goto(`${url}/?agent=1`, { waitUntil: 'domcontentloaded' });
      await entryRequested;
      // While the entry download is held, `exact.ready` is already a pending promise,
      // so waiting for `#exact-root[data-boot-ms]` is what proves takeover completed.
      expect(await page.evaluate(() => ({
        ready: !!globalThis.exact?.ready,
        booted: document.getElementById('exact-root')?.dataset.bootMs != null,
      }))).toEqual({ ready: true, booted: false });
      releaseEntry();
      await page.waitForFunction(() => document.getElementById('exact-root')?.dataset.bootMs != null, null, { timeout: 10000 });
      const after = await page.evaluate(() => {
        globalThis.__recordTabWrites(globalThis.__tabObserver.takeRecords());
        const ids = ['seat-0', 'seat-1', 'seat-2', 'seat-3'];
        return {
          sameNodes: ids.map((id, i) => document.getElementById(id) === globalThis.__servedSeats[i]),
          tabs: ids.map(id => document.getElementById(id)?.getAttribute('tabindex')),
          writes: globalThis.__tabWrites,
        };
      });
      expect(after).toEqual({ sameNodes: [true, true, true, true], tabs: ['0', '-1', '-1', '-1'], writes: {} });
      await page.locator('#seat-2').click();
      await page.waitForFunction(() => document.getElementById('seat-2')?.getAttribute('tabindex') === '0', null, { timeout: 5000 });
      expect(await page.evaluate(() => ['seat-0', 'seat-1', 'seat-2', 'seat-3'].map(id => document.getElementById(id)?.getAttribute('tabindex')))).toEqual(['-1', '-1', '0', '-1']);
      await page.close();
    } finally {
      releaseEntry?.();
      await browser.close();
    }
  });
}, 60000);
