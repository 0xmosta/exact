import { expect, test } from 'bun:test';

export function registerHeaderSpacingTests({ visit, withPage }) {
  test('on a narrow screen the page actions sit as far below the title as above the summary', () => withPage({ viewport: { width: 390, height: 844 } }, async page => {
    for (const path of ['/recipes/persisted-setting', '/reference/contract-grammar', '/learn/contract-for-humans']) {
      await visit(page, path);
      const gaps = await page.evaluate(() => {
        const box = element => element.getBoundingClientRect();
        const title = document.querySelector('[data-testid="page"] h1');
        const actions = document.querySelector('[data-testid="page-actions"]');
        const summary = title.parentElement.nextElementSibling;
        return {
          wrapped: box(actions).top >= box(title).bottom,
          above: Math.round(box(actions).top - box(title).bottom),
          below: Math.round(box(summary).top - box(actions).bottom),
        };
      });
      expect([path, gaps]).toEqual([path, { wrapped: true, above: 10, below: 10 }]);
    }
  }));
}
