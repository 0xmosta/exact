// What a native button computes where its author wrote its height, cap, width or padding (neutral.css), in each
// context the sheet tells apart. The mark is a literal row's (`data-exact-said`), a bound row's (`data-exact-height`
// and the like) or a breakpoint's token (`--exact-said-height: ;`, which the JS build writes); all three compute
// the values written here, except the sheet word's width.
import { expect } from 'bun:test';
import { readFileSync } from 'node:fs';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests } from '../../../scripts/coverage.mjs';
import { withLook } from '../look.mjs';

const engineTest = await engineTests();
const shell = readFileSync(new URL('../index.html', import.meta.url), 'utf8');
const sheet = withLook(shell).match(/<style>([\s\S]*?)<\/style>/)[1];
const WORDS = ['', 'height', 'max-height', 'width', 'padding-block', 'padding-inline'];
const BOUND = {
  height: ['height'], 'max-height': ['max-height'], width: ['width'],
  'padding-block': ['padding-top', 'padding-bottom'], 'padding-inline': ['padding-left', 'padding-right'],
};

// Columns follow WORDS. Each cell holds the two minimums, then padding and border widths, starting at the top.
// The sheet cell ends with its computed width for the literal and bound marks. A width written only in a breakpoint
// stays on the word because the max-content override requires a width attribute.
const MOUSE = {
  default: '36 36 7 16 7 16 1 1 1 1 | auto 36 0 16 0 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto 36 7 16 7 16 1 1 1 1 | 36 0 7 16 7 16 1 1 1 1',
  gray: '36 36 7 16 7 16 1 1 1 1 | auto 36 0 16 0 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto 36 7 16 7 16 0 1 0 1 | 36 0 7 16 7 16 1 0 1 0',
  symbol: '36 36 7 8 7 8 1 1 1 1 | auto 36 0 8 0 8 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto 36 7 8 7 8 1 1 1 1 | 36 0 7 8 7 8 1 1 1 1',
  beside: '36 36 7 16 7 16 1 1 1 1 | auto 36 2 16 2 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto 36 7 16 7 16 1 1 1 1 | 36 0 7 16 7 16 1 1 1 1',
  stacked: '36 36 7 16 7 16 1 1 1 1 | auto 36 0 16 0 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto 36 7 16 7 16 1 1 1 1 | 36 0 7 16 7 16 1 1 1 1',
  bar: '36 36 7 16 7 16 1 1 1 1 | 0 36 0 16 0 16 1 1 1 1 | = | 36 0 7 0 7 0 1 1 1 1 | 0 36 7 16 7 16 1 1 1 1 | 36 0 7 16 7 16 1 1 1 1',
  'bar-symbol': '36 36 7 8 7 8 1 1 1 1 | 0 36 0 8 0 8 1 1 1 1 | = | 36 0 7 0 7 0 1 1 1 1 | 0 36 7 8 7 8 1 1 1 1 | 36 0 7 8 7 8 1 1 1 1',
  sheet: '36 36 7 16 7 16 1 1 1 1 auto | 0 36 0 16 0 16 1 1 1 1 auto | = | 36 36 7 16 7 16 1 1 1 1 max-content | 0 36 7 16 7 16 1 1 1 1 auto | 36 0 7 16 7 16 1 1 1 1 auto',
  'alert-direct': '36 min-content 7 16 7 16 1 1 1 1 | auto min-content 0 16 0 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto min-content 7 16 7 16 0 1 0 1 | 36 auto 7 16 7 16 1 0 1 0',
  alert: '36 min-content 7 16 7 16 1 1 1 1 | auto min-content 0 16 0 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | auto min-content 7 16 7 16 1 1 1 1 | =',
  menu: '32 36 4 10 4 10 0 0 0 0 | = | = | 32 0 4 0 4 0 0 0 0 0 | = | =',
  chooser: '32 36 4 10 4 10 0 0 0 0 | = | = | 32 0 4 0 4 0 0 0 0 0 | = | =',
  'segment-tab': '30 36 4 12 4 12 1 1 1 1 | = | = | 30 0 4 0 4 0 1 1 1 1 | = | =',
  'segment-radio': '30 36 4 12 4 12 1 1 1 1 | = | = | 30 0 4 0 4 0 1 1 1 1 | = | =',
  'orphan-tab': '36 36 7 16 7 16 1 1 1 1 | auto 36 0 16 0 16 1 1 1 1 | = | 36 auto 7 0 7 0 1 1 1 1 | = | =',
  tab: '56 27 6 8 6 8 0 0 0 0 | = | = | 56 0 6 0 6 0 0 0 0 0 | = | =',
  sidebar: '36 36 6 10 6 10 0 0 0 0 | = | = | 36 0 6 10 6 10 0 0 0 0 | = | =',
  'root-tab': '56 27 6 8 6 8 0 0 0 0 | = | = | 56 0 6 0 6 0 0 0 0 0 | = | =',
};

const TOUCH_MINIMUMS = {
  default: '44 44 | auto 44 | = | 44 auto | auto 44 | 44 0',
  gray: '44 44 | auto 44 | = | 44 auto | auto 44 | 44 0',
  symbol: '44 44 | auto 44 | = | 44 auto | auto 44 | 44 0',
  beside: '44 44 | auto 44 | = | 44 auto | auto 44 | 44 0',
  stacked: '44 44 | auto 44 | = | 44 auto | auto 44 | 44 0',
  bar: '44 44 | 0 44 | = | 44 0 | 0 44 | 44 0',
  'bar-symbol': '44 44 | 0 44 | = | 44 0 | 0 44 | 44 0',
  sheet: '44 44 | 0 44 | = | = | 0 44 | 44 0',
  'alert-direct': '44 min-content | auto min-content | = | 44 auto | auto min-content | 44 auto',
  alert: '44 min-content | auto min-content | = | 44 auto | auto min-content | =',
  menu: '44 44 | = | = | 44 0 | = | =',
  chooser: '44 44 | = | = | 44 0 | = | =',
  'segment-tab': '38 44 | = | = | 38 0 | = | =',
  'segment-radio': '38 44 | = | = | 38 0 | = | =',
  'orphan-tab': '44 44 | auto 44 | = | 44 auto | = | =',
  tab: '56 44 | = | = | 56 0 | = | =',
  sidebar: '36 44 | = | = | 36 0 | = | =',
};

const MOUSE_INSET = {
  'root-tab': '50 27 3 8 3 8 0 0 0 0 | = | = | 50 0 3 0 3 0 0 0 0 0 | 56 27 6 8 6 8 0 0 0 0 | =',
};

const ROOT_TAB_TOUCH = '56 44 12 8 0 8 0 0 0 0 | 56 44 6 8 6 8 0 0 0 0 | 56 44 6 8 6 8 0 0 0 0 | 56 0 12 0 0 0 0 0 0 0 | 56 44 6 8 6 8 0 0 0 0 | 56 44 12 8 0 8 0 0 0 0';
const ROOT_TAB_TOUCH_INSET = '50 44 6 8 0 8 0 0 0 0 | 50 44 3 8 3 8 0 0 0 0 | 50 44 3 8 3 8 0 0 0 0 | 50 0 6 0 0 0 0 0 0 0 | 56 44 6 8 6 8 0 0 0 0 | 50 44 6 8 0 8 0 0 0 0';
const ALERT_DIRECT_FORCED = '44 min-content 7 16 7 16 1 1 1 1 | auto min-content 0 16 0 16 1 1 1 1 | 44 min-content 7 16 7 16 1 1 1 1 | 44 auto 7 0 7 0 1 1 1 1 | auto min-content 7 16 7 16 1 1 1 1 | 44 auto 7 16 7 16 1 1 1 1';
const GRAY_FORCED = '44 44 7 16 7 16 1 1 1 1 | auto 44 0 16 0 16 1 1 1 1 | 44 44 7 16 7 16 1 1 1 1 | 44 auto 7 0 7 0 1 1 1 1 | auto 44 7 16 7 16 1 1 1 1 | 44 0 7 16 7 16 1 1 1 1';

const cells = (row) => {
  const values = row.split(' | ');
  return values.map(value => value === '=' ? values[0] : value);
};
const expected = (touch, inset, forced) => {
  const rows = { ...MOUSE };
  if (touch) {
    for (const [name, minimums] of Object.entries(TOUCH_MINIMUMS)) {
      const sizes = cells(minimums);
      rows[name] = cells(MOUSE[name]).map((value, i) => value.replace(/^\S+ \S+/, sizes[i])).join(' | ');
    }
    rows['root-tab'] = inset ? ROOT_TAB_TOUCH_INSET : ROOT_TAB_TOUCH;
  } else if (inset) {
    Object.assign(rows, MOUSE_INSET);
  }
  if (forced) {
    rows.gray = GRAY_FORCED;
    rows['alert-direct'] = ALERT_DIRECT_FORCED;
  }
  rows['list-row'] = rows.bar;
  rows['list-row-wrapped'] = rows.bar;
  rows['orphan-radio'] = rows['orphan-tab'];
  rows['root-tab-wrapped'] = rows['root-tab'];
  return Object.fromEntries(Object.entries(rows).map(([name, row]) => [name, cells(row)]));
};

const title = '<span data-exact-text>Go</span>';
const symbol = '<img alt="" data-symbol-source="symbol:sf/circle" data-symbol-path="circle">';
const button = (id, style = 'bordered', face = title, attrs = '') =>
  `<button type="button" data-native data-button-style="${style}" id="${id}" ${attrs}>${face}</button>`;
const wrap = (role, inner) => `<div role="${role}">${inner}</div>`;
const listItem = (inner) => `<div data-exact-list-item>${inner}</div>`;
const tab = (id) => button(id, 'bordered', symbol + title, 'role="tab" aria-controls="panel"');
const fixture = `
  ${button('default')}
  ${button('gray', 'gray')}
  ${button('symbol', 'bordered', symbol)}
  ${button('beside', 'bordered', symbol + title)}
  ${button('stacked', 'bordered', symbol + title, 'style="--exact-button-stacked:1"')}
  <div navigationKey="route"><header data-exact-bar>${button('bar')}${button('bar-symbol', 'bordered', symbol)}</header></div>
  <div navigationPresentation="modal"><header>${button('sheet', 'bordered', symbol, 'aria-label="Continue to checkout"')}</header></div>
  <dialog open role="alertdialog">
    ${button('alert-direct', 'gray')}
    <div data-alertpart="actions" style="display:flex">${button('alert', 'bordered')}</div>
  </dialog>
  ${wrap('menu', button('menu', 'gray', symbol + title))}
  <div data-exact-chooser>${button('chooser', 'gray')}</div>
  ${wrap('tablist', button('segment-tab', 'bordered', symbol + title, 'role="tab"'))}
  ${wrap('radiogroup', button('segment-radio', 'gray', symbol + title, 'role="radio"'))}
  ${button('orphan-tab', 'bordered', symbol + title, 'role="tab"')}
  ${button('orphan-radio', 'gray', symbol + title, 'role="radio"')}
  ${wrap('tablist', tab('tab'))}
  <div role="tablist" data-exact-sidebar-tabs>${tab('sidebar')}</div>
  <div role="tablist" data-exact-tab-bar>${tab('root-tab')}${listItem(tab('root-tab-wrapped'))}</div>
  <div role="list" data-listrows="true">${button('list-row')}${listItem(button('list-row-wrapped'))}</div>`;

for (const engine of ['chromium', 'firefox', 'webkit']) {
  engineTest[engine](`${engine}: a button's written size and padding compute the same by attribute, bound mark and token`, async () => {
    const browser = await suiteBrowser(engine);
    try {
      const viewport = { width: 390, height: 700 };
      const content = `<!doctype html><meta name="viewport" content="width=device-width, initial-scale=1"><style>${sheet}</style><style id="marks"></style><div id="exact-root" style="display:flex;flex-wrap:wrap">${fixture}</div>`;
      const page = await browser.newPage({ viewport });
      await page.setContent(content);
      const measure = (page, mark, words = WORDS, selector = 'button') => page.evaluate(({ words, bound, mark, selector }) => {
        const buttons = [...document.querySelectorAll(selector)];
        const marks = document.querySelector('#marks');
        const read = (button) => {
          const css = getComputedStyle(button);
          const sizes = [css.minHeight, css.minWidth, css.paddingTop, css.paddingRight, css.paddingBottom, css.paddingLeft,
            css.borderTopWidth, css.borderRightWidth, css.borderBottomWidth, css.borderLeftWidth];
          if (button.id === 'sheet' && mark !== 'token') {
            // Without a box, CSSOM returns the width keyword rather than a font-dependent used width.
            button.style.display = 'none';
            sizes.push(getComputedStyle(button).width);
            button.style.removeProperty('display');
          }
          return sizes.map(value => value.replace(/px$/, '')).join(' ');
        };
        const values = buttons.map(button => [button.id]);
        for (const wordsInCell of words) {
          const said = wordsInCell ? wordsInCell.split(' ') : [];
          const attrs = said.length && mark === 'attribute' ? ['data-exact-said']
            : mark === 'bound' ? said.flatMap(word => bound[word].map(name => 'data-exact-' + name)) : [];
          const hasWidth = said.includes('width');
          if (mark === 'token') {
            marks.textContent = `#exact-root#exact-root button { ${said.map(word => `--exact-said-${word}: ;`).join(' ')} }`
              + (hasWidth ? '#exact-root#exact-root #sheet { width: 48px; }' : '');
          }
          for (const [i, button] of buttons.entries()) {
            for (const attr of attrs) button.setAttribute(attr, attr === 'data-exact-said' ? wordsInCell : '');
            const inlineWidth = button.id === 'sheet' && hasWidth && mark !== 'token';
            if (inlineWidth) button.style.width = '48px';
            values[i].push(read(button));
            if (inlineWidth) button.style.removeProperty('width');
            for (const attr of attrs) button.removeAttribute(attr);
          }
        }
        marks.textContent = '';
        return Object.fromEntries(values.map(([name, ...values]) => [name, values]));
      }, { words, bound: BOUND, mark, selector });

      const sample = async (page, touch = false, inset = 0, forced = false) => {
        const context = `${engine}, coarse pointer ${touch}, bottom inset ${inset}, forced colours ${forced}`;
        const values = await measure(page, 'attribute');
        expect(values, context).toEqual(expected(touch, inset, forced));
        expect(await measure(page, 'bound'), context).toEqual(values);
        expect(await measure(page, 'token'), context).toEqual({
          ...values,
          sheet: values.sheet.map(cell => cell.replace(/ \S+$/, '')),
        });
      };
      await sample(page);
      const combined = ['width padding-inline'];
      const combinedButtons = '#gray, #list-row, #list-row-wrapped';
      const listRowWidth = '36 0 7 0 7 0 1 1 1 1';
      for (const mark of ['attribute', 'bound', 'token']) {
        expect(await measure(page, mark, combined, combinedButtons), mark).toEqual({
          gray: ['36 auto 7 0 7 0 1 0 1 0'],
          'list-row': [listRowWidth],
          'list-row-wrapped': [listRowWidth],
        });
      }
      expect(await page.evaluate(() => {
        const parent = document.querySelector('#default');
        const child = document.createElement('button');
        child.dataset.buttonStyle = 'bordered';
        parent.append(child);
        const list = document.createElement('div');
        list.dataset.listrows = 'true';
        const row = list.appendChild(document.createElement('div'));
        parent.append(list);
        const marks = document.querySelector('#marks');
        marks.textContent = '#exact-root#exact-root #default { --exact-said-height: ; --exact-said-width: ; --exact-said-padding-block: ; }';
        const parents = getComputedStyle(parent), children = getComputedStyle(child);
        const geometry = [parents.paddingTop, parents.paddingLeft, children.paddingTop, children.paddingLeft, children.minHeight,
          getComputedStyle(row).paddingLeft];
        child.remove();
        list.remove();
        marks.textContent = '';
        return geometry;
      })).toEqual(['0px', '0px', '7px', '16px', '36px', '16px']);
      const authorSheet = await page.addStyleTag({ content: `
        #exact-root #sheet { width: 120px }
        #exact-root [data-exact-bar] button[data-button-style] { min-width: 64px }
      ` });
      expect(await page.evaluate(() => [
        getComputedStyle(document.querySelector('#sheet')).width,
        getComputedStyle(document.querySelector('#bar')).minWidth,
      ])).toEqual(['120px', '64px']);
      await authorSheet.evaluate(style => style.remove());

      const touchPage = await browser.newPage({ viewport, hasTouch: true, ...(engine === 'chromium' ? { isMobile: true } : {}) });
      await touchPage.setContent(content);
      expect(await touchPage.evaluate(() => matchMedia('(any-pointer: coarse)').matches)).toBe(true);
      await sample(touchPage, true);

      if (engine === 'chromium') {
        const cdp = await page.context().newCDPSession(page);
        const inset = bottom => cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { top: 0, right: 0, bottom, left: 0 } });
        await inset(34);
        await sample(page, false, 34);
        await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 1 });
        expect(await page.evaluate(() => matchMedia('(any-pointer: coarse)').matches)).toBe(true);
        await sample(page, true, 34);
        await inset(0);
        await page.emulateMedia({ forcedColors: 'active' });
        await sample(page, true, 0, true);
      }
    } finally {
      await browser.close();
    }
  });
}
