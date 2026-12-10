import { expect, test } from 'bun:test';
import { pollUntil, suiteBrowser } from '../../../scripts/agent-launch.mjs';

const classicScrollbars = { args: ['--disable-features=OverlayScrollbar'], ignoreDefaultArgs: ['--hide-scrollbars'] };

export function registerScrollbarLayoutTests({ visit }) {
  test('the sidebar list ends its items where the tabs end while its scrollbar takes space', async () => {
    const chrome = await suiteBrowser('chromium', classicScrollbars);
    try {
      const page = await chrome.newPage({ viewport: { width: 1440, height: 900 } });
      for (const path of ['/docs/modules', '/docs/recipes/website']) {
        await visit(page, path);
        await page.waitForFunction(() => {
          const list = document.querySelector('[data-testid="sidebar-list"]');
          const current = list?.querySelector('[aria-current="page"]');
          if (!current) return false;
          const middle = box => (box.top + box.bottom) / 2;
          const offset = middle(current.getBoundingClientRect()) - middle(list.getBoundingClientRect());
          const revealed = Math.abs(offset) < 2;
          const clampedAtTop = offset < 0 && list.scrollTop === 0;
          const clampedAtBottom = offset > 0 && list.scrollTop >= list.scrollHeight - list.clientHeight - 1;
          return revealed || clampedAtTop || clampedAtBottom;
        });
        const edges = await page.evaluate(() => {
          const list = document.querySelector('[data-testid="sidebar-list"]');
          const right = element => Math.round(element.getBoundingClientRect().right * 10) / 10;
          return {
            scrollbar: list.offsetWidth - list.clientWidth,
            item: right(list.querySelector('[aria-current="page"]')),
            tabs: right(document.querySelector('[data-testid="tab-reference"]')),
            scrollLeft: list.scrollLeft,
          };
        });
        expect([path, edges.scrollbar > 0]).toEqual([path, true]);
        expect([path, edges.item, edges.scrollLeft]).toEqual([path, edges.tabs, 0]);
      }
    } finally {
      await chrome.close();
    }
  });

  test('a page keeps its frame and text in place whether it scrolls and while a dialog locks its scroll', async () => {
    const chrome = await suiteBrowser('chromium', classicScrollbars);
    try {
      const page = await chrome.newPage({ viewport: { width: 1440, height: 900 } });
      const edges = () => page.evaluate(() => ({
        scrolls: document.documentElement.scrollHeight > document.documentElement.clientHeight,
        gutter: innerWidth - document.documentElement.getBoundingClientRect().right,
        frame: document.querySelector('[data-testid="page-frame"]').getBoundingClientRect().right,
        title: document.querySelector('h1').getBoundingClientRect().left,
      }));
      await visit(page, '/docs/reference/contract-grammar');
      const short = await edges();
      await visit(page, '/docs/reference/contract-grammar/built-in-tags');
      const long = await edges();
      expect([short.scrolls, long.scrolls, short.gutter > 0]).toEqual([false, true, true]);
      expect([long.gutter, long.frame, long.title]).toEqual([short.gutter, short.frame, short.title]);
      await page.click('[data-testid="search-open"]');
      await page.waitForFunction(() => document.documentElement.hasAttribute('data-exact-scroll-locked'));
      expect(await edges()).toEqual(long);
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.documentElement.hasAttribute('data-exact-scroll-locked'));
      expect(await edges()).toEqual(long);
    } finally {
      await chrome.close();
    }
  });

  test('each breakpoint shows and enables the same chrome where a reserved gutter narrows 100vw', async () => {
    const chrome = await suiteBrowser('chromium', classicScrollbars);
    try {
      for (const width of [840, 1280]) {
        const context = await chrome.newContext({ viewport: { width, height: 900 } });
        await context.route('**/assets/scrollbar.css', async route => {
          const response = await route.fetch();
          await route.fulfill({ response, body: (await response.text()).replaceAll('::-webkit-scrollbar', '.unstyled::-webkit-scrollbar') });
        });
        const page = await context.newPage();
        await visit(page, '/docs/reference/contract-grammar/built-in-tags');
        const read = () => page.evaluate(() => {
          const units = document.createElement('div');
          units.style.width = '100vw';
          document.body.append(units);
          const narrowed = units.getBoundingClientRect().width < innerWidth;
          units.remove();
          const usable = (selector, drawn) => {
            const element = document.querySelector(selector);
            return drawn(element.getBoundingClientRect()) !== Boolean(element.closest('[inert]'));
          };
          return {
            narrowed,
            header: usable('header', box => box.height > 1),
            sidebar: usable('[data-testid="sidebar-shown"]', box => box.width > 0),
            toc: usable('[data-testid="toc"]', box => box.width > 0),
          };
        });
        const parts = await pollUntil(read, ({ header, sidebar, toc }) => header && sidebar && toc, { bound: 3000 });
        expect([width, parts]).toEqual([width, { narrowed: true, header: true, sidebar: true, toc: true }]);
        await context.close();
      }
    } finally {
      await chrome.close();
    }
  });
}
