import { hostFixtureFile as readFileSync } from './glue-fixture.mjs';
// A popover opened at the press (LLP 1021 D2): its author reads the click's `clientX`/`clientY` and writes them as
// its `left`/`top`, as a page without Electron's `Menu.popup({x, y})` does. In the neutral look its invoker no longer
// places it (neutral.css's `position-area` gives way), and where the point leaves too little room it opens the
// other way from it, as a context menu at the pointer does (navigation.js `insetAt`), from where the insets are as
// they change. One with no inset still opens at its invoker, and one with an authored `position-area` is placed by it. Chrome is the oracle; the page's stylesheet is a default build's (look.mjs).
import { test, expect } from 'bun:test';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { withLook } from '../look.mjs';
import { engineTests } from '../../../scripts/coverage.mjs';

const engineTest = await engineTests(['chromium', 'webkit']);

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const page = `<style>${withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1]}</style>
<div id="exact-root"><button id="open" style="margin:40px">Members</button>
  <div popover="auto" role="menu" id="menu" style="margin:0"><button type="button">Ada</button><button type="button">Grace</button></div></div>
<script type="module">${read('../navigation.js')}
  {
    const open = document.getElementById('open'), menu = document.getElementById('menu');
    // A keyboard's click is at 0, 0: the menu opens at its invoker, as the oracle's does.
    open.addEventListener('click', (event) => {
      const at = event.clientX || event.clientY;
      menu.style.left = at ? event.clientX + 'px' : '';
      menu.style.top = at ? event.clientY + 'px' : '';
      menu.showPopover({ source: open });
    });
    window.ready = true;
  }
</script>`;

test('chromium: a popover whose author wrote left and top opens at that point, and the other way near an edge', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const tab = await browser.newPage({ viewport: { width: 600, height: 400 } });
    await tab.setContent(page);
    await tab.waitForFunction('window.ready === true');
    const box = async () => {
      await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
      const r = await tab.evaluate(() => { const b = document.getElementById('menu').getBoundingClientRect(); return [b.left, b.top, b.right, b.bottom]; });
      await tab.keyboard.press('Escape');
      await tab.waitForFunction(() => !document.getElementById('menu').matches(':popover-open'));
      return r;
    };
    const invoker = await tab.locator('#open').boundingBox();
    await tab.mouse.click(invoker.x + 30, invoker.y + 8);
    const marked = () => tab.evaluate(() => document.getElementById('menu').hasAttribute('data-exact-inset-point'));
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    expect(await marked()).toBe(true);
    const [left, top] = await box();
    expect([left, top]).toEqual([invoker.x + 30, invoker.y + 8]);
    // Closed (its toggle event a task later), the point it was placed by and its mark are gone; the author's insets stay.
    await tab.waitForFunction(() => document.getElementById('menu').style.getPropertyValue('--exact-inset-x') === '');
    expect([await marked(), await tab.evaluate(() => document.getElementById('menu').style.left)]).toEqual([false, `${invoker.x + 30}px`]);
    // Pressed from the keyboard: at the invoker, under it from its start, as one with no inset is.
    await tab.evaluate(() => { const m = document.getElementById('menu'); m.style.left = m.style.top = ''; });
    await tab.focus('#open');
    await tab.keyboard.press('Enter');
    const [kx, ky] = await box();
    expect([kx, ky]).toEqual([invoker.x, invoker.y + invoker.height]);
    // Near the corner the menu opens up and to the start of the point, inside the viewport.
    await tab.evaluate(() => { const o = document.getElementById('open'); o.style.position = 'fixed'; o.style.left = '540px'; o.style.top = '370px'; o.style.margin = '0'; });
    await tab.mouse.click(580, 380);
    const [, , right, bottom] = await box();
    expect([right, bottom]).toEqual([580, 380]);
    // Insets the author moves while it is open move the point it flips from too.
    await tab.mouse.click(560, 375);
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    await tab.evaluate(() => { const m = document.getElementById('menu'); m.style.left = '590px'; m.style.top = '395px'; });
    await tab.waitForFunction(() => document.getElementById('menu').style.getPropertyValue('--exact-inset-x') === '590px');
    const [, , movedRight, movedBottom] = await box();
    expect([movedRight, movedBottom]).toEqual([590, 395]);
    // Insets written away while it is open: the point goes, and its invoker places it again (the sheet's area).
    const opened = async () => { await tab.mouse.click(560, 375); await tab.waitForFunction(() => document.getElementById('menu').style.getPropertyValue('--exact-inset-x') === '560px'); };
    const area = () => tab.evaluate(() => getComputedStyle(document.getElementById('menu')).positionArea);
    await opened();
    await tab.evaluate(() => { const m = document.getElementById('menu'); m.style.left = m.style.top = ''; });
    await tab.waitForFunction(() => document.getElementById('menu').style.getPropertyValue('--exact-inset-x') === '');
    expect([await marked(), await area()]).toEqual([false, expect.not.stringMatching(/^none$/)]);
    await box();
    // An area its author adds while it is open overrules the point too.
    await opened();
    await tab.evaluate(() => document.getElementById('menu').style.setProperty('position-area', 'top'));
    await tab.waitForFunction(() => document.getElementById('menu').style.getPropertyValue('--exact-inset-x') === '');
    // The invoker's fallbacks again, not the point's. No area fits beside these insets, so the last one clamps it.
    expect(await tab.evaluate(() => getComputedStyle(document.getElementById('menu')).positionTryFallbacks)).toStartWith('flip-block');
    await box();
    await tab.evaluate(() => document.getElementById('menu').style.removeProperty('position-area'));
    // With an authored position-area, CSS's: the area places it, and no point is left to flip from.
    await tab.evaluate(() => { const m = document.getElementById('menu'); m.style.setProperty('position-area', 'top'); });
    await tab.mouse.click(560, 375);
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    expect(await tab.evaluate(() => document.getElementById('menu').style.getPropertyValue('--exact-inset-x'))).toBe('');
    await box();
    // Explicit right/bottom without position-area opts out of position-area and places at the viewport edges (LLP 1156.008.000 D5.3).
    await tab.evaluate(() => {
      const m = document.getElementById('menu');
      m.style.removeProperty('position-area');
      m.style.left = m.style.top = '';
      m.style.right = '24px';
      m.style.bottom = '18px';
      m.showPopover({ source: document.getElementById('open') });
    });
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    expect(await tab.evaluate(() => ({
      attr: document.getElementById('menu').hasAttribute('data-exact-inset-author'),
      insetX: document.getElementById('menu').style.getPropertyValue('--exact-inset-x'),
      area: getComputedStyle(document.getElementById('menu')).positionArea,
    }))).toEqual({ attr: true, insetX: '', area: 'none' });
    const [, , explicitRight, explicitBottom] = await box();
    expect([Math.round(explicitRight), Math.round(explicitBottom)]).toEqual([600 - 24, 400 - 18]);
    await tab.waitForFunction(() => !document.getElementById('menu').hasAttribute('data-exact-inset-author'));
  } finally { await browser.close(); }
}, 30000);

// A closed popover's computed insets are what its author wrote only while it has no box. CSSOM resolves a laid-out
// positioned box's to used values (https://drafts.csswg.org/cssom/#resolved-values), all four of them lengths. A
// sheet lays a closed popover out with `!important`, over the shell's `display: none !important`.
const shown = `<style>${withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1]}
  #bar { position: relative; height: 60px; }
  .shown:not(:popover-open) { display: flex !important; position: absolute; top: 100%; left: 0; width: 100%; visibility: hidden; }
  .corner { right: 24px; bottom: 18px; }
  .point { left: 120px; top: 90px; }
</style>
<div id="exact-root"><div id="bar"><button id="invoker" style="margin:8px">Menu</button>
  <div popover="auto" id="drawer" class="shown">Settings</div>
  <div popover="auto" id="corner" class="corner">Corner</div>
  <div popover="auto" id="point" class="point">Point</div></div></div>
<script type="module">${read('../navigation.js')}
  window.ready = true;
</script>`;

for (const engine of ['chromium', 'webkit']) engineTest[engine](`${engine}: a popover its sheet lays out before it opens is placed by its own style's insets, a hidden one by its computed ones`, async () => {
  const browser = await suiteBrowser(engine);
  try {
    const tab = await browser.newPage({ viewport: { width: 600, height: 400 } });
    await tab.setContent(shown);
    await tab.waitForFunction('window.ready === true');
    const opened = (id, style = '') => tab.evaluate(([id, style]) => {
      const p = document.getElementById(id);
      p.style.cssText = style;
      p.showPopover({ source: document.getElementById('invoker') });
      const r = p.getBoundingClientRect();
      const marks = { author: p.hasAttribute('data-exact-inset-author'), x: p.style.getPropertyValue('--exact-inset-x'), y: p.style.getPropertyValue('--exact-inset-y'), at: [r.left, r.top], end: [innerWidth - r.right, innerHeight - r.bottom] };
      p.hidePopover();
      return marks;
    }, [id, style]);
    const invoker = await tab.locator('#invoker').boundingBox();
    // Laid out while closed with no inset of its own: its invoker places it.
    expect([engine, await opened('drawer')]).toMatchObject([engine, { author: false, x: '', y: '', at: [invoker.x, invoker.y + invoker.height + 4] }]);
    // Its own `left` and `top` are a point, and its own `right` or `bottom` the author's edge.
    expect([engine, await opened('drawer', 'left: 200px; top: 150px; margin: 0')]).toMatchObject([engine, { author: false, x: '200px', y: '150px', at: [200, 150] }]);
    expect([engine, await opened('drawer', 'right: 30px; bottom: 20px')]).toMatchObject([engine, { author: true, x: '', end: [30, 20] }]);
    // Hidden until it opens, a class's insets are read.
    expect([engine, await opened('corner')]).toMatchObject([engine, { author: true, x: '', end: [24, 18] }]);
    expect([engine, await opened('point', 'margin: 0')]).toMatchObject([engine, { author: false, x: '120px', y: '90px', at: [120, 90] }]);
  } finally { await browser.close(); }
}, 30000);
