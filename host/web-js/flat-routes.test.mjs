// Flat unindented siblings in untabbed tables launch alone, indented children keep their
// ancestor chain, and `render=build` defers covered route subtrees through adoption (LLP 1038; #2261).
import { beforeAll, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { renderedPages, warmRustRenderer } from './rendered-pages.mjs';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';

beforeAll(warmRustRenderer, 1_800_000);

test('both renderers launch flat render=build siblings alone without home DOM or images', async () => {
  const source = `routes nav
  home "/" render=build activate=idle
  about "/about" render=build activate=idle
  notfound render=build activate=idle

component App
  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back" width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0
          if e.name == "home"
            text "Home Only Content" testId="home-only"
            image "https://example.com/home-only.png" width=120 alt="Home only"
          if e.name == "about"
            text "About Alone" testId="about-only"
          if e.name == "notfound"
            text "Missing" testId="nf"
`;
  for (const how of ['js', 'rust']) {
    await renderedPages(source, (_, html, dist) => {
      const aboutHtml = html('about');
      expect([how, aboutHtml.includes('About Alone')]).toEqual([how, true]);
      expect([how, aboutHtml.includes('Home Only Content')]).toEqual([how, false]);
      expect([how, aboutHtml.includes('home-only.png')]).toEqual([how, false]);
      expect([how, /\sdata-exact-unbuilt(?=[\s>=])/.test(aboutHtml)]).toEqual([how, false]);
      const nfHtml = readFileSync(resolve(dist, '404.html'), 'utf8');
      expect([how, nfHtml.includes('Missing'), nfHtml.includes('Home Only Content')]).toEqual([how, true, false]);
    }, {}, {}, how);
  }
}, 120000);

test('both renderers defer covered ancestors on indented render=build routes and mount them on Back', async () => {
  const source = `routes nav
  home "/" render=build activate=idle
    detail "/detail" render=build activate=idle

component App
  action goBack
    nav = back(nav)
  action follow(url: string)
    nav = go(nav, url)
  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back" navigate=follow width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0
          if e.name == "home"
            column testId="home-screen"
              text "Home Ancestor Body" testId="home-body"
              image "https://example.com/home-hero.png" width=120 alt="Home hero"
          if e.name == "detail"
            column testId="detail-screen"
              button "Back" press=goBack testId="go-back"
              text "Detail Body" testId="detail-body"
`;
  for (const how of ['js', 'rust']) {
    await renderedPages(source, async (_, html, dist) => {
      const detailHtml = html('detail');
      expect([how, detailHtml.includes('Detail Body')]).toEqual([how, true]);
      expect([how, detailHtml.includes('Home Ancestor Body')]).toEqual([how, false]);
      expect([how, detailHtml.includes('home-hero.png')]).toEqual([how, false]);
      expect([how, /\sdata-exact-unbuilt(?=[\s>=])/.test(detailHtml)]).toEqual([how, true]);

      const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: req => {
        const path = new URL(req.url).pathname;
        const file = path === '/' ? 'index.html' : path === '/detail' ? 'detail/index.html' : path.slice(1);
        return new Response(Bun.file(resolve(dist, file)));
      } });
      const browser = await suiteBrowser();
      try {
        const page = await browser.newPage({ viewport: { width: 390, height: 600 } });
        await page.goto(new URL('/detail', server.url).href);
        await page.waitForFunction(() => globalThis.exact?.journal?.some(l => l.endsWith('adopted the document')), null, { timeout: 10000 });
        expect(await page.evaluate(() => [
          !!document.querySelector('[data-testid="home-screen"]'),
          !!document.querySelector('[data-exact-unbuilt]'),
        ])).toEqual([false, true]);
        await page.click('[data-testid="go-back"]');
        await page.waitForFunction(() => document.querySelector('[data-testid="home-body"]')?.textContent === 'Home Ancestor Body', null, { timeout: 10000 });
        expect(await page.evaluate(() => [
          location.pathname,
          !!document.querySelector('[data-exact-unbuilt]'),
          document.querySelector('[data-testid="home-body"]')?.textContent,
        ])).toEqual(['/', false, 'Home Ancestor Body']);
      } finally { await browser.close(); server.stop(true); }
    }, {}, {}, how);
  }
}, 180000);

test('indented render=build routes skip covered-route resources at build and idle adoption until Back', async () => {
  const source = `routes nav
  home "/" render=build activate=idle
    detail "/detail/:id" render=build activate=idle pages=ids()

component App
  action goBack
    nav = back(nav)
  action follow(url: string)
    nav = go(nav, url)
  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back" navigate=follow width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0
          if e.name == "home"
            Home()
          if e.name == "detail"
            Detail(id=e.params.id, onBack=goBack)

component Home
  resource feed = homeFeed() as shape string
  view
    column testId="home-screen"
      text feed testId="home-feed"

component Detail
  props
    id: string
    onBack: action
  view
    column testId="detail-screen"
      button "Back" press=onBack testId="go-back"
      text \`Detail \${id}\` testId="detail-title"
`;
  const ts = `export const grants = '';
let feedCalls = 0;
export const answer = (name: string) => {
  if (name === 'ids') return ['42'];
  if (name === 'homeFeed') {
    feedCalls += 1;
    (globalThis as any).__homeFeedCalls = feedCalls;
    return 'Loaded Home Feed ' + feedCalls;
  }
  return '';
};`;
  await renderedPages(source, async (_, html, dist) => {
    const detailHtml = html('detail/42');
    expect(detailHtml.includes('Detail 42')).toBe(true);
    expect(detailHtml.includes('Loaded Home Feed')).toBe(false);
    expect(/\sdata-exact-unbuilt(?=[\s>=])/.test(detailHtml)).toBe(true);

    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: req => {
      const path = new URL(req.url).pathname;
      const file = path === '/' ? 'index.html' : path === '/detail/42' ? 'detail/42/index.html' : path.slice(1);
      return new Response(Bun.file(resolve(dist, file)));
    } });
    const browser = await suiteBrowser();
    try {
      const page = await browser.newPage({ viewport: { width: 390, height: 600 } });
      await page.goto(new URL('/detail/42', server.url).href);
      await page.waitForFunction(() => globalThis.exact?.journal?.some(l => l.endsWith('adopted the document')), null, { timeout: 10000 });
      expect(await page.evaluate(() => [
        !!document.querySelector('[data-testid="home-screen"]'),
        !!document.querySelector('[data-exact-unbuilt]'),
        globalThis.__homeFeedCalls ?? 0,
      ])).toEqual([false, true, 0]);
      await page.click('[data-testid="go-back"]');
      await page.waitForFunction(() => document.querySelector('[data-testid="home-feed"]')?.textContent === 'Loaded Home Feed 1', null, { timeout: 10000 });
      expect(await page.evaluate(() => [
        location.pathname,
        !!document.querySelector('[data-exact-unbuilt]'),
        document.querySelector('[data-testid="home-feed"]')?.textContent,
      ])).toEqual(['/', false, 'Loaded Home Feed 1']);
    } finally { await browser.close(); server.stop(true); }
  }, { 'app.ts': ts }, {}, 'js');
}, 120000);
