import { expect, test } from 'bun:test';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';

export function registerSidebarWidthTests({ visit }) {
  test('the sidebar list ends its items where the tabs end while its scrollbar takes space', async () => {
    const chrome = await suiteBrowser('chromium', { ignoreDefaultArgs: ['--hide-scrollbars'] });
    try {
      const page = await chrome.newPage({ viewport: { width: 1440, height: 900 } });
      for (const path of ['/modules', '/recipes/website']) {
        await visit(page, path);
        await page.waitForFunction(() => {
          const list = document.querySelector('[data-testid="sidebar-list"]');
          const middle = box => (box.top + box.bottom) / 2;
          const offset = middle(list.querySelector('[aria-current="page"]').getBoundingClientRect()) - middle(list.getBoundingClientRect());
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
}
