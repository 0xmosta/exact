import { test, expect } from 'bun:test';
import { resolve } from 'node:path';
import { need } from '../../scripts/coverage.mjs';
import { chromium, suiteBrowser } from '../../scripts/agent-launch.mjs';
import { renderedPages } from './rendered-pages.mjs';

const chromeTest = need('chrome', chromium().unavailable);

function serveDist(dist, routes = {}) {
  return Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    fetch(req) {
      const path = new URL(req.url).pathname;
      const file = routes[path] ?? (path === '/' ? 'index.html' : path.slice(1));
      return new Response(Bun.file(resolve(dist, file)));
    },
  });
}

// #2258: on a `scroll document` page, the browser scrolls `document.scrollingElement`
// and dispatches `scroll` and `scrollend` at `document` (bubbling to `window`), not on
// the element itself. Both handlers must still fire with document metrics, only for the
// active page scroller (not a hidden retained route), and switch cleanly when `document=`
// toggles between document and inner scrolling or unmounts.
chromeTest('scroll= and scrollend= fire on a scroll document page, skip offpage routes, and follow dynamic document= toggles', async () => {
  const source = `routes nav
  home "/" render=build activate=idle
    detail "/detail" render=build activate=idle

component App
  state homeY = 0
  state homeCount = 0
  state homeEnds = 0
  state homeMetrics = ""
  state detailY = 0
  state detailCount = 0
  state detailEnds = 0
  state pageMode = true
  state shown = true

  action homeMoved(x: number, top: number, e: ScrollEvent)
    homeY = top
    homeCount = homeCount + 1
    homeMetrics = \`\${x},\${top},\${e.scrollHeight},\${e.clientHeight}\`

  action homeEnded
    homeEnds = homeEnds + 1

  action detailMoved(x: number, top: number)
    detailY = top
    detailCount = detailCount + 1

  action detailEnded
    detailEnds = detailEnds + 1

  action openDetail
    nav = push(nav, path("detail"))

  action back
    nav = back(nav)

  action toggleMode
    pageMode = not pageMode

  action unmountScroller
    shown = false

  action follow(url: string)
    nav = go(nav, url)

  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back" navigate=follow width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0 display="flex" flex-direction="column"
          if e.name == "home"
            row height=40
              button "Mode" press=toggleMode testId="mode"
              button "Unmount" press=unmountScroller testId="unmount"
              text \`\${homeY}|\${homeCount}|\${homeEnds}|\${homeMetrics}\` testId="home-out"
              text \`\${detailY}|\${detailCount}|\${detailEnds}\` testId="detail-out"
            if shown
              scroll document=pageMode scroll=homeMoved scrollend=homeEnded flex=1 min-height=0 testId="home-scroll"
                column height=500
                button "Open" press=openDetail testId="open"
                column height=3500
          if e.name == "detail"
            row height=40
              text \`\${homeY}|\${homeCount}|\${homeEnds}\` testId="detail-home-out"
              text \`\${detailY}|\${detailCount}|\${detailEnds}\` testId="detail-self-out"
            scroll document scroll=detailMoved scrollend=detailEnded flex=1 min-height=0 testId="detail-scroll"
              column height=2500
`;
  await renderedPages(source, async (_, _html, dist) => {
    const server = serveDist(dist, { '/': 'index.html', '/detail': 'detail/index.html' });
    const browser = await suiteBrowser();
    try {
      const page = await browser.newPage({ viewport: { width: 390, height: 600 } });
      const read = id => page.evaluate(sel => document.querySelector(`[data-testid="${sel}"]`)?.textContent ?? '', id);

      await page.goto(server.url.href);
      await page.waitForFunction(() => !!globalThis.exact?.ready, null, { timeout: 10000 });
      expect(await page.evaluate(() => globalThis.exact.journal.some(l => l.endsWith('adopted the document')))).toBe(true);

      // 1. Document scroll and scrollend fire with document.scrollingElement metrics.
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 450);
      }));
      const homeAfterScroll = await read('home-out');
      const [y1, count1, ends1, metrics1] = homeAfterScroll.split('|');
      const [mx, my, mh, mch] = metrics1.split(',').map(Number);
      expect([Number(y1), Number(count1) >= 1, Number(ends1)]).toEqual([450, true, 1]);
      expect([mx, my, mh >= 4000, mch]).toEqual([0, 450, true, 600]);

      // Synthetic element scroll must not double-fire while scrolling via document.
      await page.evaluate(() => {
        document.querySelector('[data-testid="home-scroll"]').dispatchEvent(new Event('scroll'));
      });
      expect(Number((await read('home-out')).split('|')[1])).toBe(Number(count1));

      // 2. Push detail route: home becomes data-exact-offpage; scrolling detail fires only detail's handlers.
      await page.click('[data-testid="open"]');
      await page.waitForFunction(() => location.pathname === '/detail', null, { timeout: 5000 });
      await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const homeBeforeDetailScroll = await read('detail-home-out');
      const detailBeforeScroll = await read('detail-self-out');
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 320);
      }));
      const homeAfterDetailScroll = await read('detail-home-out');
      const detailAfterScroll = await read('detail-self-out');
      expect(homeAfterDetailScroll).toBe(homeBeforeDetailScroll);
      expect(Number(detailAfterScroll.split('|')[0])).toBe(320);
      expect(Number(detailAfterScroll.split('|')[1])).toBeGreaterThan(Number(detailBeforeScroll.split('|')[1]));
      expect(Number(detailAfterScroll.split('|')[2])).toBe(Number(detailBeforeScroll.split('|')[2]) + 1);

      // Pop back to home: detail is unmounted, scrolling home fires only home's handlers.
      const detailCountBeforeBack = Number(detailAfterScroll.split('|')[1]);
      await page.evaluate(() => history.back());
      await page.waitForFunction(() => location.pathname === '/', null, { timeout: 5000 });
      await page.waitForFunction(() => Math.round(scrollY) === 450, null, { timeout: 5000 });
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 700);
      }));
      expect(Number((await read('home-out')).split('|')[0])).toBe(700);
      expect(Number((await read('detail-out')).split('|')[1])).toBe(detailCountBeforeBack);

      // 3. Toggle document=false: inner element scrolls and reports its own bounded viewport.
      await page.evaluate(() => window.scrollTo(0, 0));
      await page.click('[data-testid="mode"]');
      await page.waitForFunction(() => !document.documentElement.hasAttribute('data-scrolldocument'), null, { timeout: 5000 });
      const countBeforeInner = Number((await read('home-out')).split('|')[1]);
      await page.evaluate(() => {
        window.dispatchEvent(new Event('scroll'));
      });
      expect(Number((await read('home-out')).split('|')[1])).toBe(countBeforeInner);
      await page.evaluate(() => new Promise(done => {
        const el = document.querySelector('[data-testid="home-scroll"]');
        el.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        el.scrollTop = 240;
      }));
      const innerParts = (await read('home-out')).split('|');
      const [, iy, , ich] = innerParts[3].split(',').map(Number);
      expect([Number(innerParts[0]), iy, ich]).toEqual([240, 240, 560]);

      // Toggle back to document=true: document scrolling works again.
      await page.click('[data-testid="mode"]');
      await page.waitForFunction(() => document.documentElement.hasAttribute('data-scrolldocument'), null, { timeout: 5000 });
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 520);
      }));
      expect(Number((await read('home-out')).split('|')[0])).toBe(520);

      // 4. Unmount the scroller: settle at top so the Unmount button is already in view,
      // then verify neither scroll nor scrollend fires after unmount.
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 0);
      }));
      const [, countBeforeUnmount, endsBeforeUnmount] = (await read('home-out')).split('|').map(Number);
      await page.click('[data-testid="unmount"]');
      await page.waitForFunction(() => !document.querySelector('[data-testid="home-scroll"]'), null, { timeout: 5000 });
      await page.evaluate(() => {
        window.dispatchEvent(new Event('scroll'));
        window.dispatchEvent(new Event('scrollend'));
      });
      const [, countAfterUnmount, endsAfterUnmount] = (await read('home-out')).split('|').map(Number);
      expect([countAfterUnmount, endsAfterUnmount]).toEqual([countBeforeUnmount, endsBeforeUnmount]);
    } finally {
      await browser.close();
      server.stop(true);
    }
  }, {}, {}, 'js');
}, 120000);

chromeTest('a scroll= action that synchronously switches routes does not deliver its scroll or scrollend to the incoming route', async () => {
  const source = `routes nav
  tab a "/" render=build activate=idle
  tab b "/b" render=build activate=idle

component App
  state aHits = 0
  state bHits = 0
  state bEnds = 0

  action aMoved(x: number, top: number)
    aHits = aHits + 1
    if top >= 200
      nav = select(nav, "b")

  action bMoved(x: number, top: number)
    bHits = bHits + 1

  action bEnded
    bEnds = bEnds + 1

  action pick(name: string)
    nav = select(nav, name)

  action follow(url: string)
    nav = go(nav, url)

  view
    main navigationKey=\`\${top(nav).id}\` navigationBack="back" navigate=follow width="100%" height="100%"
      row role="tablist" height=40
        button "A" role="tab" aria-controls="panel-a" aria-selected=(nav.tab == "a") press=pick("a") testId="open-a"
        button "B" role="tab" aria-controls="panel-b" aria-selected=(nav.tab == "b") press=pick("b") testId="open-b"
        text \`\${aHits}|\${bHits}|\${bEnds}\` testId="hits"
      for t in nav.tabs key=t.name
        column role="tabpanel" id=\`panel-\${t.name}\` position="absolute" inset=0
          for e in t.stack key=e.id
            column navigationKey=\`\${e.id}\` position="absolute" inset=0 display="flex" flex-direction="column"
              if e.name == "a"
                scroll document scroll=aMoved flex=1 min-height=0 testId="scroll-a"
                  column height=2000
              if e.name == "b"
                scroll document scroll=bMoved scrollend=bEnded flex=1 min-height=0 testId="scroll-b"
                  column height=2000
`;
  await renderedPages(source, async (_, _html, dist) => {
    const server = serveDist(dist, { '/': 'index.html', '/b': 'b/index.html' });
    const browser = await suiteBrowser();
    try {
      const page = await browser.newPage({ viewport: { width: 390, height: 600 } });
      const hits = () => page.evaluate(() => document.querySelector('[data-testid="hits"]')?.textContent ?? '');
      await page.goto(server.url.href);
      await page.waitForFunction(() => !!globalThis.exact?.ready, null, { timeout: 10000 });
      // Visit tab B and park its saved scroll position at 300 so switching back to B at scrollY=300 causes no restoration scroll.
      await page.click('[data-testid="open-b"]');
      await page.waitForFunction(() => location.pathname === '/b', null, { timeout: 5000 });
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 300);
      }));
      await page.evaluate(() => document.querySelector('[data-testid="open-a"]').click());
      await page.waitForFunction(() => location.pathname === '/' && Math.round(scrollY) === 0, null, { timeout: 5000 });
      await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const [aBefore, bBefore, bEndsBefore] = (await hits()).split('|').map(Number);

      // Real scroll on tab A to 300 switches synchronously to tab B; B must hear neither this scroll nor its scrollend.
      await page.evaluate(() => new Promise(done => {
        window.addEventListener('scrollend', () => setTimeout(done, 0), { once: true });
        window.scrollTo(0, 300);
      }));
      await page.waitForFunction(() => location.pathname === '/b', null, { timeout: 5000 });
      const [aAfter, bAfter, bEndsAfter] = (await hits()).split('|').map(Number);
      expect(aAfter).toBe(aBefore + 1);
      expect([bAfter, bEndsAfter]).toEqual([bBefore, bEndsBefore]);
    } finally {
      await browser.close();
      server.stop(true);
    }
  }, {}, {}, 'js');
}, 120000);
