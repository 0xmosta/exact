// host.web.launchImage (#2314): pure-CSS launch splash while #exact-root is empty,
// matching light, dark, and persisted-scheme overrides, and stripped from pre-rendered pages.
import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { chromium as browserPath } from '../../scripts/agent-launch.mjs';

const ROOT = resolve(import.meta.dir, '../..');
const PNG = (r, g, b) => Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a8bAAAAAASUVORK5CYII=',
  'base64',
);
// Distinct valid 1x1 PNG bytes (different tEXt chunk so content hashes differ cleanly).
const namedPng = (tag) => Buffer.concat([PNG(0, 0, 0), Buffer.from(tag)]);

test('host.web.launchImage builds into shell, obeys schemes & disappears on mount, and is stripped from render=build pages', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-web-splash-'));
  let browser;
  try {
    writeFileSync(resolve(dir, 'splash-light.png'), namedPng('LIGHT'));
    writeFileSync(resolve(dir, 'splash-dark.png'), namedPng('DARK'));
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({
      name: 'SplashFixture',
      background_color: '#ffffff',
      color_scheme_dark: { background_color: '#111111' },
      app: { id: 'com.exact.splashfixture', name: 'SplashFixture' },
      host: {
        web: {
          launchImage: {
            src: 'splash-light.png',
            width: 120,
            color_scheme_dark: { src: 'splash-dark.png' },
          },
        },
      },
    }));
    writeFileSync(resolve(dir, 'app.contract'), `routes nav
  home "/" render=build
  live "/live" render=client

component App
  view
    main
      if top(nav).name == "home"
        text "Static Home"
      else
        text "Live Screen"
`);
    const out = resolve(dir, 'dist');
    execFileSync(process.execPath, [resolve(ROOT, 'host/web-js/build.mjs'), dir, '--out', out], {
      cwd: ROOT,
      stdio: 'pipe',
    });

    const shell = readFileSync(resolve(out, 'shell.html'), 'utf8');
    const lightHref = shell.match(/href="(\.\/launch-[0-9a-f]+\.png)" media="\(prefers-color-scheme: light\)" data-exact-launch/)?.[1];
    const darkHref = shell.match(/href="(\.\/launch-[0-9a-f]+\.png)" media="\(prefers-color-scheme: dark\)" data-exact-launch/)?.[1];
    expect(lightHref).toBeTruthy();
    expect(darkHref).toBeTruthy();
    expect(lightHref).not.toBe(darkHref);
    expect(existsSync(resolve(out, lightHref.slice(2)))).toBe(true);
    expect(existsSync(resolve(out, darkHref.slice(2)))).toBe(true);

    const routes = JSON.parse(readFileSync(resolve(out, 'routes.json'), 'utf8'));
    expect(routes.files[lightHref.slice(2)]).toBe(lightHref.slice(2));
    expect(routes.files[darkHref.slice(2)]).toBe(darkHref.slice(2));

    // Pre-rendered "/" page strips both launch preloads and launch splash CSS.
    const prerendered = readFileSync(resolve(out, 'index.html'), 'utf8');
    expect(prerendered).toContain('Static Home');
    expect(prerendered).not.toContain('data-exact-launch');
    expect(prerendered).not.toContain(lightHref.slice(2));
    expect(prerendered).not.toContain(darkHref.slice(2));

    // Verify computed ::before in real Chromium under light, dark, scheme.js override, and after mount.
    const { chromium } = await import('playwright-core');
    browser = await chromium.launch({ executablePath: browserPath().executable, headless: true });
    const page = await browser.newPage();
    // Load the shell HTML with scripts blocked so #exact-root stays empty while we inspect ::before.
    await page.route('**/*', (route) => {
      const url = new URL(route.request().url());
      if (url.pathname === '/shell.html') return route.fulfill({ contentType: 'text/html; charset=utf-8', body: shell });
      if (url.pathname.endsWith('.js')) return route.abort();
      const file = resolve(out, url.pathname.slice(1));
      if (existsSync(file)) return route.fulfill({ contentType: 'image/png', body: readFileSync(file) });
      return route.abort();
    });

    await page.emulateMedia({ colorScheme: 'light' });
    await page.goto('http://splash.test/shell.html', { waitUntil: 'domcontentloaded' });
    const bg = () => page.evaluate(() => {
      const s = getComputedStyle(document.documentElement, '::before');
      return { content: s.content, bg: s.backgroundImage, size: s.backgroundSize };
    });
    expect((await bg()).bg).toContain(lightHref.slice(2));
    expect((await bg()).size).toBe('120px auto');

    // System dark picks dark splash.
    await page.emulateMedia({ colorScheme: 'dark' });
    expect((await bg()).bg).toContain(darkHref.slice(2));

    // Persisted light override (what scheme.js writes) overrides system dark back to light splash.
    await page.evaluate(() => { document.documentElement.style.colorScheme = 'light'; });
    expect((await bg()).bg).toContain(lightHref.slice(2));

    // Persisted dark override overrides system light to dark splash.
    await page.emulateMedia({ colorScheme: 'light' });
    await page.evaluate(() => { document.documentElement.style.colorScheme = 'dark'; });
    expect((await bg()).bg).toContain(darkHref.slice(2));

    // Mounting into #exact-root removes ::before atomically.
    await page.evaluate(() => { document.getElementById('exact-root').appendChild(document.createElement('div')); });
    expect((await bg()).content).toBe('none');
  } finally {
    await browser?.close();
    rmSync(dir, { recursive: true, force: true });
  }
}, 60_000);

// A root that holds no element after boot (a view that is only a `head`: a comment, which `:empty` passes over) shows
// no launch image and no launch colour: the first frame's mark ends both.
test('the launch image and colour end at the first frame of a view with no element', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-web-splash-'));
  let browser, server;
  try {
    writeFileSync(resolve(dir, 'splash.png'), namedPng('ONLY'));
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({
      name: 'SplashFixture',
      background_color: '#ff0000',
      app: { id: 'com.exact.splashfixture', name: 'SplashFixture' },
      host: { web: { launchImage: { src: 'splash.png', width: 120 } } },
    }));
    writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    head title="Only"\n');
    const out = resolve(dir, 'dist');
    execFileSync(process.execPath, [resolve(ROOT, 'host/web-js/build.mjs'), dir, '--out', out], { cwd: ROOT, stdio: 'pipe' });
    server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: req => {
      const path = new URL(req.url).pathname;
      return new Response(Bun.file(resolve(out, path === '/' ? 'index.html' : path.slice(1))));
    } });
    const { chromium } = await import('playwright-core');
    browser = await chromium.launch({ executablePath: browserPath().executable, headless: true });
    const page = await browser.newPage();
    const shown = () => page.evaluate(() => [getComputedStyle(document.documentElement, '::before').content, getComputedStyle(document.documentElement).backgroundColor]);
    // With the entry held back the root is empty and unmarked: the launch image and colour show.
    let release;
    await page.route(/\/app[^/]*\.js$/, async route => { await new Promise(done => { release = done; }); await route.continue(); });
    await page.goto(server.url.href, { waitUntil: 'commit' });
    await page.waitForFunction(() => document.getElementById('exact-root'));
    expect(await shown()).toEqual(['""', 'rgb(255, 0, 0)']);
    for (let i = 0; i < 100 && !release; i++) await new Promise(done => setTimeout(done, 50));
    release();
    await page.waitForFunction(() => document.getElementById('exact-root').dataset.bootMs != null, null, { timeout: 10000 });
    expect(await page.evaluate(() => [...document.getElementById('exact-root').childNodes].map(n => n.nodeType))).toEqual([8]);
    const [image, colour] = await shown();
    expect([image, colour === 'rgb(255, 0, 0)']).toEqual(['none', false]);
  } finally {
    await browser?.close();
    server?.stop(true);
    rmSync(dir, { recursive: true, force: true });
  }
}, 60_000);
