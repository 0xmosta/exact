import { expect, test } from 'bun:test';
import { resolve } from 'node:path';
import { drivable } from '../../scripts/coverage.mjs';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { renderedPages } from './rendered-pages.mjs';

const source = `routes nav
  home "/" render=build activate=interaction
  docs "/docs" render=build activate=interaction
  start "/docs/guide/start" render=build activate=interaction

component App
  state count = 0
  action add
    count = count + 1
  view
    button press=add
      text \`Count \${count}\`
`;

test('a direct visit loads its runtime from the asset base and replays the first press', async () => {
  const engines = await drivable(['chromium', 'firefox', 'webkit']);
  for (const base of ['/', '/site/']) await renderedPages(source, async (_, html, dist) => {
    // Serve both spellings directly, as a static host that does not redirect directory URLs.
    const routes = ['', 'docs', 'docs/guide/start'];
    const pages = new Map();
    for (const route of routes) {
      const page = html(route);
      pages.set(base + route, page);
      if (route) pages.set(base + route + '/', page);
    }
    if (base !== '/') pages.set(base.slice(0, -1), html(''));
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(req) {
      const path = new URL(req.url).pathname;
      if (pages.has(path)) return new Response(pages.get(path), { headers: { 'Content-Type': 'text/html' } });
      const file = path.startsWith(base) && Bun.file(resolve(dist, path.slice(base.length)));
      return file && await file.exists() ? new Response(file) : new Response(null, { status: 404 });
    } });
    try {
      for (const engine of engines) {
        const browser = await suiteBrowser(engine);
        try {
          const page = await browser.newPage();
          for (const path of pages.keys()) {
            await page.goto(new URL(path, server.url).href);
            await page.getByRole('button', { name: 'Count 0' }).click();
            await page.getByRole('button', { name: 'Count 1' }).waitFor({ timeout: 5000 });
            expect(await page.evaluate(() => !!self.exact.ready)).toBe(true);
          }
        } finally { await browser.close(); }
      }
    } finally { server.stop(true); }
  }, {}, { host: { web: { base } } });
}, 120000);

const withModule = `shape Reading
  n: number

routes nav
  wait "/" render=build activate=interaction
  idle "/idle" render=build activate=idle

component App
  state count = 0
  resource reading = read(count) as shape Reading else empty()
  action add
    count = count + 1
  view
    column
      button press=add
        text \`Count \${count}\`
      text \`Read \${reading.n}\`
`;
const files = {
  // Each answer watches the topic the page module announces.
  'app.ts': `import type { Answer } from './app.contract.d.ts';
export const grants = '';
let n = 0;
export const answer: Answer = (_source, _args, _store, _storage, native) => {
  if (native?.available) native.watch('reading');
  return { n: ++n };
};
`,
  'modules/web/index.js': `globalThis.loaded = performance.now();
export function connect({ changed, agent }) {
  globalThis.connected = (globalThis.connected ?? 0) + 1;
  globalThis.agent = agent;
  globalThis.announce = changed;
  addEventListener('click', event => (globalThis.clicks ??= []).push(event.isTrusted), true);
}
`,
};

// LLP 1067 D5: the page module is the app's own code beside the page, so a page that waits for its reader connects it
// without its runtime.
test('a rendered page connects its page module once after first paint, and its runtime takes that connection', async () => {
  const engines = await drivable(['chromium', 'webkit']);
  await renderedPages(withModule, async (_, html, dist) => {
    const asked = [];
    let fail = 0;
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(req) {
      const { pathname, search } = new URL(req.url);
      if (pathname === '/' || pathname === '/idle') return new Response(html(pathname.slice(1)), { headers: { 'Content-Type': 'text/html' } });
      if (pathname.endsWith('.js')) asked.push(pathname + search);
      if (pathname === '/modules/index.js' && fail-- > 0) return new Response(null, { status: 500 });
      const file = Bun.file(resolve(dist, pathname.slice(1)));
      return await file.exists() ? new Response(file, { headers: { 'Cache-Control': 'no-store' } }) : new Response(null, { status: 404 });
    } });
    const press = async page => {
      await page.getByRole('button', { name: 'Count 0' }).click();
      await page.getByRole('button', { name: 'Count 1' }).waitFor({ timeout: 5000 });
    };
    try {
      for (const engine of engines) {
        const browser = await suiteBrowser(engine);
        try {
          for (const path of ['/', '/idle']) {
            const page = await browser.newPage();
            asked.length = 0;
            await page.goto(new URL(path, server.url).href);
            await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
            const painted = await page.evaluate(() => Math.min(...performance.getEntriesByType('paint').map(e => e.startTime)) <= globalThis.loaded);
            // The page that waits has asked for no script but the module.
            if (path === '/') expect([engine, asked, await page.evaluate(() => !!self.exact.ready)]).toEqual([engine, ['/modules/index.js'], false]);
            await press(page);
            // The module heard the reader's press, then the runtime's replay of it, which is no browser event.
            if (path === '/') expect([engine, await page.evaluate(() => globalThis.clicks)]).toEqual([engine, [true, false]]);
            // The connection made before the runtime loaded reaches it: the answer that watched the topic is asked again.
            await page.evaluate(() => globalThis.announce('reading'));
            await page.getByText('Read 2').waitFor({ timeout: 5000 });
            expect([engine, path, painted, await page.evaluate(() => globalThis.connected), asked.filter(p => p.startsWith('/modules/'))])
              .toEqual([engine, path, true, 1, ['/modules/index.js']]);
            await page.close();
          }
          const page = await browser.newPage();
          // Under the agent the runtime connects it, with the driver's clock.
          await page.goto(new URL('/?agent', server.url).href);
          await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
          expect([engine, await page.evaluate(() => globalThis.agent)]).toEqual([engine, true]);
          // A module that did not load is the runtime's to load, from the URL its retry asks.
          asked.length = 0;
          fail = 1;
          await page.goto(server.url.href);
          await page.waitForFunction(() => self.exact.nativeAttempt === 1, null, { timeout: 5000 });
          await press(page);
          await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
          expect([engine, asked.filter(p => p.startsWith('/modules/'))]).toEqual([engine, ['/modules/index.js', '/modules/index.js?exact-native-retry=1']]);
        } finally { await browser.close(); }
      }
    } finally { server.stop(true); }
  }, files);
}, 120000);

test('an app with no app.ts connects its page module on a rendered page, a shell and under the agent', async () => {
  await renderedPages(`routes nav
  home "/" render=build activate=interaction
  shell "/shell"

component App
  state count = 0
  action add
    count = count + 1
  view
    button press=add
      text \`Count \${count}\`
`, async (_, html, dist) => {
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(req) {
      const { pathname } = new URL(req.url);
      if (pathname === '/') return new Response(html(''), { headers: { 'Content-Type': 'text/html' } });
      const file = Bun.file(resolve(dist, pathname === '/shell' ? 'shell.html' : pathname.slice(1)));
      return await file.exists() ? new Response(file) : new Response(null, { status: 404 });
    } });
    const browser = await suiteBrowser('chromium');
    try {
      for (const [path, agent] of [['/', false], ['/shell', false], ['/?agent', true]]) {
        const page = await browser.newPage();
        await page.goto(new URL(path, server.url).href);
        await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
        await page.getByRole('button', { name: 'Count 0' }).click();
        await page.getByRole('button', { name: 'Count 1' }).waitFor({ timeout: 5000 });
        expect([path, await page.evaluate(() => [globalThis.connected, globalThis.agent])]).toEqual([path, [1, agent]]);
        await page.close();
      }
    } finally { await browser.close(); server.stop(true); }
  }, { 'modules/web/index.js': files['modules/web/index.js'] });
}, 120000);
