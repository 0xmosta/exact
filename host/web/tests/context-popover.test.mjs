import { hostFixtureFile as readFileSync } from './glue-fixture.mjs';
// A context menu's popover (LLP 1021 §5.1; LLP 1115.000 D4.7) in each engine: the navigation glue's
// `contextAt`, which both web runtimes open one through (rt.js `cp`, glue.js `contextpopover`).
//
// On a Mac the `contextmenu` event comes with the button still down. A popover shown then is closed by the
// release that follows in Firefox and WebKit: it is a pointer released outside a popover, their light
// dismiss. So a right click opened no menu there. The glue opens it once that press is over, and leaves
// where the press was on the popover for a look's sheet to place it by (the neutral one opens it there,
// which neutral-look.test.mjs holds; LLP 1116 D1's reads neither, and its menu stays where the user agent
// puts a popover). The page's stylesheet is a default build's (look.mjs).
import { expect } from 'bun:test';
import { createServer } from 'node:http';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { withLook } from '../look.mjs';
import { engineTests } from '../../../scripts/coverage.mjs';

const engineTest = await engineTests();

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');

engineTest.chromium('state identifies an alert only while the browser presents it modally', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const tab = await browser.newPage();
    await tab.setContent(`<div id="exact-root">
      <dialog data-view="1" id="alert" role="alertdialog"><button>Cancel</button></dialog>
      <dialog data-view="2" id="sheet"><input aria-label="Name"></dialog>
      <div data-view="3" id="menu" popover role="menu">Choices</div>
      <div data-view="4" id="chooser" popover role="alertdialog">Choose</div></div>
      <script type="module">${read('../navigation.js')}
        window.observed = () => navigation.observation(document.getElementById('exact-root')).popover;
      </script>`);
    await tab.waitForFunction('typeof observed === "function"');
    expect(await tab.evaluate('observed()')).toBeNull();
    await tab.evaluate('document.getElementById("alert").show()');
    expect(await tab.evaluate('observed()')).toBeNull();
    await tab.evaluate('document.getElementById("alert").close(); document.getElementById("alert").showModal()');
    expect(await tab.evaluate('observed()')).toMatchObject({ kind: 'confirmation', popover: 1, phase: 'open' });
    await tab.evaluate('document.getElementById("alert").close(); document.getElementById("sheet").showModal()');
    expect(await tab.evaluate('observed()')).toBeNull();
    await tab.evaluate('document.getElementById("sheet").close(); document.getElementById("menu").showPopover()');
    expect(await tab.evaluate('observed()')).toEqual({ popover: 3, phase: 'open', source: null });
    await tab.evaluate('document.getElementById("menu").hidePopover(); document.getElementById("chooser").showPopover()');
    expect(await tab.evaluate('observed()')).toEqual({ popover: 4, phase: 'open', source: null });
  } finally { await browser.close(); }
});

const page = `<style>${withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1]}</style>
<div id="exact-root"><div id="row" style="height:60px">A row</div><div id="gone" style="height:60px">A row whose menu is gone</div>
  <div popover="auto" role="menu" id="menu"><button type="button" id="item">Rename</button></div></div>
<script type="module">${read('../navigation.js')}
  const menu = document.getElementById('menu');
  window.toggles = [];
  menu.addEventListener('toggle', (event) => toggles.push(event.newState));
  document.getElementById('row').addEventListener('contextmenu', (event) => { event.preventDefault(); contextAt(event, () => [menu, event.target]); });
  // What the runtimes answer when the node left, was disabled or names no popover by then: nothing to open.
  document.getElementById('gone').addEventListener('contextmenu', (event) => { event.preventDefault(); contextAt(event, () => undefined); });
  // The wasm host's \`style\` op: the node's whole inline style, replaced.
  window.restyle = (text) => { menu.style.cssText = carry(menu, text); };
  window.ready = true;
</script>`;

for (const engine of ['chromium', 'firefox', 'webkit']) engineTest[engine](`${engine}: a right click opens the context menu's popover, once the press is over, and says where it was`, async () => {
  const playwright = await import('playwright-core');
  const browser = await suiteBrowser(engine);
  try {
    const tab = await browser.newPage({ viewport: { width: 600, height: 400 } });
    await tab.setContent(page);
    await tab.waitForFunction('window.ready === true');
    const open = () => tab.evaluate(() => document.getElementById('menu').matches(':popover-open'));
    // The button goes down and the event comes: nothing shows while it is held.
    await tab.mouse.move(120, 30);
    await tab.mouse.down({ button: 'right' });
    if (await tab.evaluate(() => navigator.platform.startsWith('Mac'))) expect([engine, await open()]).toEqual([engine, false]);
    await tab.mouse.up({ button: 'right' });
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    // Open once, after the release, which therefore dismissed nothing. The press's point is on the popover, with its mark.
    expect([engine, await open(), await tab.evaluate(() => [toggles.splice(0), document.getElementById('menu').style.getPropertyValue('--exact-context-x'), document.getElementById('menu').style.getPropertyValue('--exact-context-y'), document.getElementById('menu').hasAttribute('data-exact-context-point')])])
      .toEqual([engine, true, [['open'], '120px', '30px', true]]);
    // A style commit on the open menu replaces its inline style and keeps the point.
    expect([engine, await tab.evaluate(() => { restyle('min-width: 90px'); const menu = document.getElementById('menu'); return [menu.style.minWidth, menu.style.getPropertyValue('--exact-context-x'), menu.style.getPropertyValue('--exact-context-y')]; })])
      .toEqual([engine, ['90px', '120px', '30px']]);
    // Closed, the point and its mark are gone, so a button that opens the same popover finds none.
    await tab.keyboard.press('Escape');
    await tab.waitForFunction(() => toggles.includes('closed'));
    expect([engine, await tab.evaluate(() => [document.getElementById('menu').style.cssText, document.getElementById('menu').hasAttribute('data-exact-context-point')])]).toEqual([engine, ['min-width: 90px;', false]]);
    // Nothing to open: nothing opens, and nothing is left listening for a release.
    await tab.mouse.click(120, 90, { button: 'right' });
    await tab.evaluate(() => new Promise((done) => setTimeout(done))); // a task after the one the release queued
    expect([engine, await open()]).toEqual([engine, false]);
  } finally { await browser.close(); }
}, 30000);

// A context menu asked for inside an open popover nests in it (HTML, "topmost popover ancestor": the
// source's nearest open popover), so the first stays open under it, and closing the menu leaves it open.
const nested = `<style>${withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1]}</style>
<div id="exact-root"><button id="open" popovertarget="list">Open</button>
  <div popover="auto" id="list"><div id="inner" style="height:60px;width:200px">A row in a popover</div></div>
  <div popover="auto" role="menu" id="menu"><button type="button" id="item">Rename</button></div></div>
<script type="module">${read('../navigation.js')}
  const menu = document.getElementById('menu');
  document.getElementById('inner').addEventListener('contextmenu', (event) => { event.preventDefault(); contextAt(event, () => [menu, event.currentTarget ?? document.getElementById('inner')]); });
  window.ready = true;
</script>`;

for (const engine of ['chromium', 'firefox', 'webkit']) engineTest[engine](`${engine}: a context menu inside an open popover leaves that popover open`, async () => {
  const browser = await suiteBrowser(engine);
  try {
    const tab = await browser.newPage({ viewport: { width: 600, height: 400 } });
    await tab.setContent(nested);
    await tab.waitForFunction('window.ready === true');
    const open = () => tab.evaluate(() => ['list', 'menu'].map((id) => document.getElementById(id).matches(':popover-open')));
    await tab.click('#open');
    expect([engine, await open()]).toEqual([engine, [true, false]]);
    const box = await tab.locator('#inner').boundingBox();
    await tab.mouse.click(box.x + 20, box.y + 20, { button: 'right' });
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    expect([engine, await open()]).toEqual([engine, [true, true]]);
    await tab.keyboard.press('Escape');
    await tab.waitForFunction(() => !document.getElementById('menu').matches(':popover-open'));
    expect([engine, await open()]).toEqual([engine, [true, false]]);
  } finally { await browser.close(); }
}, 30000);

engineTest.chromium('an authored laid-out dialog with runtime role="alertdialog" keeps its own box', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const tab = await browser.newPage({ viewport: { width: 500, height: 400 } });
    await tab.setContent(`<style>${withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1]}</style>
      <div id="exact-root">
        <dialog id="authored" role="alertdialog" aria-label="Upload failed" style="padding:12px">
          <div id="grabber" style="width:40px;height:5px;background:gray"></div>
          <div data-exact-text id="msg">Your video did not upload.</div>
          <button id="ok" type="button">OK</button>
        </dialog>
        <dialog id="real-alert" role="alertdialog" aria-label="Sure?">
          <div data-exact-text id="alert-msg">Cannot undo.</div>
          <button id="alert-ok" type="button">OK</button>
        </dialog>
      </div>
      <script type="module">${read('../navigation.js')}
        window.openModal = (id) => modalCommand(document.getElementById(id), id, 'showModal', () => {});
        window.ready = true;
      </script>`);
    await tab.waitForFunction('window.ready === true');
    const authored = await tab.evaluate(() => {
      openModal('authored');
      const d = document.getElementById('authored');
      const g = document.getElementById('grabber').getBoundingClientRect();
      const before = getComputedStyle(d, '::before').content;
      const marked = d.hasAttribute('data-exact-authored-dialog');
      d.close();
      return { marked, width: Math.round(g.width), before, closedMarked: d.hasAttribute('data-exact-authored-dialog') };
    });
    expect(authored).toEqual({ marked: true, width: 40, before: 'none', closedMarked: false });
    const real = await tab.evaluate(() => {
      openModal('real-alert');
      const d = document.getElementById('real-alert');
      const before = getComputedStyle(d, '::before').content;
      const marked = d.hasAttribute('data-exact-authored-dialog');
      d.close();
      return { marked, before };
    });
    expect(real.marked).toBe(false);
    expect(real.before).toContain('Sure?');
    // Mutating role or children while the dialog stays open updates the authored marker live.
    const live = await tab.evaluate(async () => {
      const d = document.getElementById('real-alert');
      d.setAttribute('role', 'dialog');
      openModal('real-alert');
      const startMarked = d.hasAttribute('data-exact-authored-dialog');
      const extra = document.createElement('div');
      extra.id = 'extra-box';
      d.prepend(extra);
      d.setAttribute('role', 'alertdialog');
      await Promise.resolve();
      const afterAdd = {
        marked: d.hasAttribute('data-exact-authored-dialog'),
        before: getComputedStyle(d, '::before').content,
      };
      extra.remove();
      await Promise.resolve();
      const afterRemove = {
        marked: d.hasAttribute('data-exact-authored-dialog'),
        before: getComputedStyle(d, '::before').content,
      };
      d.close();
      return { startMarked, afterAdd, afterRemove };
    });
    expect(live.startMarked).toBe(false);
    expect(live.afterAdd).toEqual({ marked: true, before: 'none' });
    expect(live.afterRemove.marked).toBe(false);
    expect(live.afterRemove.before).toContain('Sure?');
  } finally { await browser.close(); }
}, 30000);

engineTest.chromium('a role="menu" popover flips up in a narrow viewport and scrolls when taller than the viewport (#2573)', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const css = withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1];
    const nav = read('../navigation.js');
    const makeHtml = (count, widthPx, how, invTop = 620) => `<style>${css}</style>
      <div id="exact-root" style="height:852px">
        ${how === 'ctx' ? '<div id="target" style="position:fixed;inset:0"></div>' : `<button id="inv" popovertarget="menu" style="position:fixed;left:180px;top:${invTop}px;width:40px;height:36px">...</button>`}
        <div id="menu" popover="auto" role="menu" style="display:flex;flex-direction:column;${widthPx ? `width:${widthPx}px` : ''}">
          ${Array.from({ length: count }, (_, i) => `<button data-button-style="plain" type="button" id="item-${i}">Item ${i}</button>`).join('')}
        </div>
      </div>
      <script type="module">${nav}
        {
          const target = document.getElementById('target'), menu = document.getElementById('menu');
          target?.addEventListener('contextmenu', (event) => { event.preventDefault(); contextAt(event, () => [menu, target]); });
          window.ready = true;
        }
      </script>`;

    const measure = async (count, widthPx, how, x, y) => {
      const tab = await browser.newPage({ viewport: { width: 393, height: 852 } });
      try {
        await tab.setContent(makeHtml(count, widthPx, how, y));
        await tab.waitForFunction('window.ready === true');
        if (how === 'ctx') await tab.mouse.click(x, y, { button: 'right' });
        else await tab.click('#inv');
        await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
        return await tab.evaluate((n) => {
          const m = document.getElementById('menu');
          const r = m.getBoundingClientRect();
          const scrollable = m.scrollHeight > m.clientHeight;
          if (scrollable) m.scrollTop = m.scrollHeight;
          const last = document.getElementById(`item-${n - 1}`).getBoundingClientRect();
          return {
            left: Math.round(r.left), top: Math.round(r.top), right: Math.round(r.right), bottom: Math.round(r.bottom),
            inViewport: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
            scrollable,
            lastVisible: last.top >= r.top && last.bottom <= r.bottom + 1 && last.bottom <= innerHeight,
            insetX: m.style.getPropertyValue('--exact-inset-x'),
          };
        }, count);
      } finally { await tab.close(); }
    };

    const wideLower = await measure(8, 240, 'ctx', 196, 633);
    expect(wideLower).toMatchObject({ inViewport: true, bottom: 633, lastVisible: true, insetX: '' });

    const wideUpper = await measure(8, 240, 'ctx', 196, 100);
    expect(wideUpper).toMatchObject({ inViewport: true, top: 100, lastVisible: true, insetX: '' });

    const tallContext = await measure(30, 240, 'ctx', 196, 633);
    expect(tallContext).toMatchObject({ inViewport: true, scrollable: true, lastVisible: true });

    const wideInvokerLower = await measure(8, 240, 'inv', 0, 620);
    expect(wideInvokerLower.inViewport).toBe(true);
    expect(wideInvokerLower.bottom).toBeLessThanOrEqual(620);

    const tallInvoker = await measure(30, 240, 'inv', 0, 620);
    expect(tallInvoker).toMatchObject({ inViewport: true, scrollable: true, lastVisible: true });
  } finally { await browser.close(); }
}, 30000);

// WebKit holds a document's first paint until `load` while an element it does not render has
// `position-try-fallbacks`, so the look gives a closed popover none (neutral.css). The page is served, since a paint
// entry needs a navigation, and its image is held until the paint has been looked for.
const PIXEL = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==', 'base64');
engineTest.webkit('webkit: a page with a closed popover paints before its last image arrives, and the popover flips once open', async () => {
  let release;
  const held = new Promise((done) => { release = done; });
  const html = `<!doctype html><style>${withLook(read('../index.html')).match(/<style>([\s\S]*?)<\/style>/)[1]}</style>
    <div id="exact-root"><button id="invoker" popovertarget="menu" style="position:fixed;left:20px;bottom:20px">Menu</button>
      <div popover="auto" role="menu" id="menu" style="position-try-fallbacks:flip-block"><button type="button">Rename</button></div>
      <div data-exact-text>Home</div><img src="/photo.png" width="200" height="100"></div>`;
  const server = createServer(async (request, response) => {
    if (request.url !== '/photo.png') return void response.writeHead(200, { 'content-type': 'text/html' }).end(html);
    await held;
    response.writeHead(200, { 'content-type': 'image/png' }).end(PIXEL);
  });
  const browser = await suiteBrowser('webkit');
  try {
    await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
    const tab = await browser.newPage({ viewport: { width: 600, height: 400 } });
    await tab.goto(`http://127.0.0.1:${server.address().port}/`, { waitUntil: 'commit' });
    // Polled on a timer, which needs no frame.
    const painted = await tab.waitForFunction(() => performance.getEntriesByName('first-contentful-paint').length > 0, null, { polling: 50, timeout: 20000 }).then(() => true, () => false);
    const loaded = await tab.evaluate(() => document.readyState === 'complete');
    release();
    expect([painted, loaded]).toEqual([true, false]);
    // Closed, the menu has no fallback, its author's included; open, it has them and opens above an invoker at the foot.
    const fallbacks = () => tab.evaluate(() => getComputedStyle(document.getElementById('menu')).positionTryFallbacks);
    expect(await fallbacks()).toBe('none');
    await tab.click('#invoker');
    await tab.waitForFunction(() => document.getElementById('menu').matches(':popover-open'));
    expect(await fallbacks()).toBe('flip-block');
    const [menu, invoker] = await tab.evaluate(() => ['menu', 'invoker'].map((id) => document.getElementById(id).getBoundingClientRect().toJSON()));
    expect(menu.bottom).toBeLessThanOrEqual(invoker.top);
    // A sheet that shows a closed popover keeps fallbacks on it with its own `!important`.
    await tab.addStyleTag({ content: '#menu:not(:popover-open) { position-try-fallbacks: flip-inline !important; }' });
    await tab.keyboard.press('Escape');
    await tab.waitForFunction(() => !document.getElementById('menu').matches(':popover-open'));
    expect(await fallbacks()).toBe('flip-inline');
  } finally {
    release();
    await browser.close();
    server.close();
  }
}, 30000);
