// LLP 1021 D3's checkmark on the web, through both runtimes in Chrome, Firefox and WebKit: in a menu whose rows can be
// checked, each checked row paints a mark before its face and an unchecked one paints none, whatever the face's
// layout: a title alone, a symbol before or after it, a written width, and a direction the author wrote, which the
// runtimes write as the face's grid template (button_css.rs, the JS target's style rows), changed while the page runs.
// A raster face, which its author lays out, takes the column after the padding its author wrote, bound or not, and
// not an ancestor's, and keeps its authored borders.
// The same drive holds the menu's highlight as it opens: no row's after a click, until the pointer or a key moves it,
// and the first row's after Space or Enter.
// host/web/tests/neutral-look.test.mjs holds the sheet's rules over hand-written rows (nesting, a List, forced colours).
import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { open } from '../../../scripts/agent.mjs';
import { drivable, need } from '../../../scripts/coverage.mjs';
import { decodePng } from '../../../scripts/png.mjs';
import { serveBuildTree } from '../serve.mjs';

const ROOT = resolve(import.meta.dir, '../../..');
const SOURCE = `routes nav
  home "/"

component App
  state stacked = false
  action flip
    stacked = not stacked
  view
    main navigationKey=\`\${top(nav).id}\` width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0
          header display="flex" align-items="center" padding="8px 16px"
            text "Filter" role="heading" aria-level=1 flex=1
            button press=flip testId="flip"
              text "Flip"
            button popovertarget="menu" aria-label="Filter" testId="open"
              image "symbol:more"
            button popovertarget="menu2" aria-label="More" testId="open2"
              image "symbol:more"
          // A menu's ancestor pads itself, bound here and statically below; neither padding is a row's own.
          column padding-left=(stacked ? 32 : 16)
            column id="menu" popover="auto" role="menu"
              button role="menuitemradio" aria-checked=true testId="title"
                text "All"
              button role="menuitemradio" aria-checked=false testId="off"
                text "Active"
              button role="menuitemcheckbox" aria-checked=true testId="box"
                text "Archived"
              button role="menuitemradio" aria-checked=true flex-direction="row" testId="leading"
                image "symbol:star"
                text "Starred"
              button role="menuitemradio" aria-checked=true testId="trailing"
                text "Shared"
                image "symbol:star"
              button role="menuitemradio" aria-checked=true flex-direction=(stacked ? "column" : "row") testId="turning"
                image "symbol:star"
                text "Turning"
              button role="menuitemradio" aria-checked=true width="100%" testId="wide"
                text "Wide"
              button role="menuitemradio" aria-checked=true white-space="nowrap" testId="long"
                text "A title far wider than the menu that holds it, which ends in an ellipsis"
              button role="menuitemradio" aria-checked=true display="flex" align-items="center" gap=8 height=44 testId="raster"
                image "assets/maps.png" width=24 height=24
                text "Maps"
              button role="menuitemradio" aria-checked=false display="flex" align-items="center" gap=8 height=44 padding=4 border-bottom-width=2 border-bottom-style="solid" border-bottom-color="#ff9999" testId="raster-off"
                image "assets/maps.png" width=24 height=24
                text "Waze"
              button role="menuitemradio" aria-checked=true display="flex" align-items="center" gap=8 height=44 padding-left=(stacked ? 12 : 4) border-bottom-width=2 border-bottom-style="solid" border-bottom-color="#ff9999" testId="raster-bound"
                image "assets/maps.png" width=24 height=24
                text "Google"
              button role="menuitemradio" aria-checked=true direction="rtl" display="flex" align-items="center" gap=8 height=44 padding-left=4 padding-right=12 testId="raster-rtl"
                image "assets/maps.png" width=24 height=24
                text "Apple"
              button popovertarget="sub" testId="more"
                text "More"
              column id="sub" popover="auto" role="menu"
                button testId="deep"
                  text "Deep"
          // A row in a button is no native one, so this menu is apart: its one raster row is all it checks.
          button appearance="none" padding-left=32 testId="holder"
            column id="menu2" popover="auto" role="menu"
              button role="menuitemradio" aria-checked=true display="flex" align-items="center" gap=8 height=44 testId="nested"
                image "assets/maps.png" width=24 height=24
                text "Maps"
`;
const ROWS = ['title', 'off', 'box', 'leading', 'trailing', 'turning', 'wide', 'long', 'raster', 'raster-off', 'raster-bound', 'raster-rtl'];
const RASTERS = ['raster', 'raster-off', 'raster-bound', 'raster-rtl'];

// Each row's mark as painted: the page is shot with every face hidden and no row's wash (a menu the keyboard opened
// washes its first row), so the only ink in a row is its mark's (a
// pixel nearer the mark's colour than the menu's ground, the check's antialiased edges included). `painted`: some ink with ground among it, no larger than the em square (a check, not a block); `before`: the
// ink ends before the face's first box starts, in the row's direction; `centred`: its middle is within a pixel of the face's.
async function marks(s, png) {
  const rows = await s.carrier.evaluate(`(() => {
    const rgba = (c) => { const k = document.createElement('canvas').getContext('2d'); k.fillStyle = c; k.fillRect(0, 0, 1, 1); return [...k.getImageData(0, 0, 1, 1).data]; };
    return ${JSON.stringify(ROWS)}.map((id) => {
      const b = document.querySelector('[data-testid="' + id + '"]'), r = b.getBoundingClientRect(), boxes = [...b.children].map((c) => c.getBoundingClientRect()), rtl = getComputedStyle(b).direction === 'rtl', face = rtl ? Math.max(...boxes.map((c) => c.right)) : Math.min(...boxes.map((c) => c.x)), middle = (Math.min(...boxes.map((c) => c.top)) + Math.max(...boxes.map((c) => c.bottom))) / 2;
      const mark = getComputedStyle(b, '::after'), ink = rgba(mark.backgroundColor)[3] ? mark.backgroundColor : getComputedStyle(b).color;
      return { id, rtl, row: [r.x, r.y, r.width, r.height], face, middle, fs: parseFloat(getComputedStyle(b).fontSize), ink: rgba(ink), ground: rgba(getComputedStyle(b.closest('[popover]')).backgroundColor) };
    });
  })()`);
  await s.carrier.evaluate(`(() => { const h = document.createElement('style'); h.id = 'hide-faces'; h.textContent = '#menu button > * { visibility: hidden !important; } #menu button { background-image: none !important; }'; document.head.append(h); })()`);
  await s.screenshot(png);
  await s.carrier.evaluate(`document.getElementById('hide-faces').remove()`);
  const { width, data } = decodePng(readFileSync(png));
  const far = (c, i) => Math.abs(data[i] - c[0]) + Math.abs(data[i + 1] - c[1]) + Math.abs(data[i + 2] - c[2]);
  return Object.fromEntries(rows.map(({ id, rtl, row: [rx, ry, rw, rh], face, middle, fs, ink, ground }) => {
    let [x0, y0, x1, y1, inked, bare] = [Infinity, Infinity, -1, -1, 0, 0];
    for (let y = Math.ceil(ry); y < ry + rh - 1; y++) for (let x = Math.ceil(rx); x < rx + rw - 1; x++) if (far(ink, (y * width + x) * 4) < far(ground, (y * width + x) * 4)) { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); }
    for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) { const i = (y * width + x) * 4; if (far(ink, i) < far(ground, i)) inked++; else if (far(ground, i) < 30) bare++; }
    const painted = inked > 4 && bare > inked / 4 && x1 - x0 < fs && y1 - y0 < fs;
    return [id, { painted, before: x1 < 0 || (rtl ? x0 >= face : x1 + 1 <= face), centred: x1 < 0 || Math.abs((y0 + y1 + 1) / 2 - middle) <= 1 }];
  }));
}

const expected = Object.fromEntries(ROWS.map((id) => [id, { painted: !['off', 'raster-off'].includes(id), before: true, centred: true }]));

// A raster row's face offset from its inline-start border edge in ems, after the padding its author wrote and the mark's column,
// and its authored bottom border as computed and as painted (a pixel in it, off the menu's surface).
async function rasters(s, png, ids = RASTERS) {
  const rows = await s.carrier.evaluate(`${JSON.stringify(ids)}.map((id) => {
    const b = document.querySelector('[data-testid="' + id + '"]'), cs = getComputedStyle(b), r = b.getBoundingClientRect();
    const boxes = [...b.children].map((c) => c.getBoundingClientRect()), rtl = cs.direction === 'rtl';
    const lead = rtl ? r.right - Math.max(...boxes.map((c) => c.right)) : Math.min(...boxes.map((c) => c.x)) - r.x;
    return { offset: Math.round(lead / parseFloat(cs.fontSize) * 1000) / 1000, border: [cs.borderBottomWidth, cs.borderBottomStyle, cs.borderBottomColor], at: [Math.round(r.x + r.width / 2), Math.ceil(r.bottom) - 1] };
  })`);
  await s.screenshot(png);
  const { width, data } = decodePng(readFileSync(png));
  return rows.map(({ offset, border, at: [x, y] }) => [offset, ...border, [...data.subarray((y * width + x) * 4, (y * width + x) * 4 + 3)].join()]);
}
const line = ['2px', 'solid', 'rgb(255, 153, 153)', '255,153,153'];
for (const [runtime, webDist] of Object.entries({ wasm: process.env.EXACT_WEB_DIST, JS: true })) {
  const check = need('fixture', webDist ? null : 'no wasm web dist: name one with EXACT_WEB_DIST');
  check(`${runtime}: a checkable menu's rows lead with their marks in every face layout and direction`, async () => {
    const dir = mkdtempSync(resolve(tmpdir(), 'exact-menu-checks-'));
    let server;
    try {
      const plan = resolve(dir, 'app.plan');
      writeFileSync(resolve(dir, 'app.contract'), SOURCE);
      const built = spawnSync('cargo', ['run', '-q', '-p', 'contract', '--', 'build', resolve(dir, 'app.contract'), '-o', plan], { cwd: ROOT, encoding: 'utf8' });
      expect(built.status, built.stderr).toBe(0);
      let options = { plan, webDist: runtime === 'wasm' ? resolve(webDist) : undefined };
      if (runtime === 'JS') {
        const out = resolve(dir, 'dist'), build = spawnSync(process.execPath, ['host/web-js/build.mjs', 'caltrain', '--plan', plan, '--out', out, '--render', 'none'], { cwd: ROOT, encoding: 'utf8' });
        expect(build.status, build.stderr).toBe(0);
        server = createServer((req, res) => serveBuildTree(out, req, res));
        await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
        options = { url: `http://127.0.0.1:${server.address().port}/` };
      }
      for (const browser of await drivable(['chrome', 'firefox', 'webkit'])) {
        const s = await open({ host: 'web', browser, size: '420x700', ...options });
        try {
          // The focused row, and the rows on screen that show a wash.
          const highlight = async (step) => [browser, step, ...await s.carrier.evaluate(`[document.activeElement.dataset.testid,
            [...document.querySelectorAll('#menu button')].filter((row) => row.checkVisibility() && getComputedStyle(row).backgroundImage !== 'none').map((row) => row.dataset.testid)]`)];
          const click = async (step) => { await s.tap('open'); await s.clock('settle'); expect(await highlight(step)).toEqual([browser, step, 'title', []]); };
          // A click opens the menu with its first row focused and no highlight, nor a ring in its place, and the window
          // coming back, which focuses that row again, shows none; the pointer coming onto the row shows it.
          await click('click');
          expect([browser, 'ring', await s.carrier.evaluate('getComputedStyle(document.activeElement).outlineStyle')]).toEqual([browser, 'ring', 'none']);
          await s.carrier.evaluate(`document.activeElement.dispatchEvent(new FocusEvent('focusin', { bubbles: true }))`);
          expect(await highlight('window back')).toEqual([browser, 'window back', 'title', []]);
          await s.tap('title', { hover: true });
          expect(await highlight('pointer')).toEqual([browser, 'pointer', 'title', ['title']]);
          // A menu that opens under a pointer at rest may hear nothing of it (WebKit): its focused row, marked as it
          // would be then, takes no hover wash either.
          await s.carrier.evaluate(`document.getElementById('menu').setAttribute('data-exact-quiet', '')`);
          expect(await highlight('pointer at rest')).toEqual([browser, 'pointer at rest', 'title', []]);
          // The first Down highlights the focused row, and the next one moves on.
          await s.type('title', { key: 'Escape' });
          await click('click again');
          await s.type('title', { key: 'ArrowDown' });
          expect(await highlight('down')).toEqual([browser, 'down', 'title', ['title']]);
          await s.type('title', { key: 'ArrowDown' });
          expect(await highlight('down twice')).toEqual([browser, 'down twice', 'off', ['off']]);
          // A letter finds its first row from the top: "All", the focused one, not "Active" after it.
          await s.type('off', { key: 'Escape' });
          await click('click a third time');
          await s.type('title', { key: 'a' });
          expect(await highlight('letter')).toEqual([browser, 'letter', 'title', ['title']]);
          // A submenu written inside the menu, which a click on its row opens, has no highlight either.
          await s.tap('more');
          await s.clock('settle');
          expect(await highlight('submenu')).toEqual([browser, 'submenu', 'deep', []]);
          await s.type('deep', { key: 'Escape' });
          await s.type('more', { key: 'Escape' });
          // Space or Enter on the button, the pointer back on it and off the rows, opens the menu with its first row
          // highlighted.
          await s.tap('open', { hover: true });
          await s.type('open', { key: ' ' });
          await s.clock('settle');
          expect(await highlight('space')).toEqual([browser, 'space', 'title', ['title']]);
          await s.type('title', { key: 'Escape' });
          await s.type('open', { key: 'Enter' });
          await s.clock('settle');
          expect(await highlight('enter')).toEqual([browser, 'enter', 'title', ['title']]);
          expect([browser, 'row', await marks(s, resolve(dir, `${browser}-row.png`))]).toEqual([browser, 'row', expected]);
          expect([browser, 'rasters', (await rasters(s, resolve(dir, `${browser}-rasters.png`))).map((r, i) => [1, 2].includes(i) ? r : r.slice(0, 1))])
            .toEqual([browser, 'rasters', [[2.125], [1.75, ...line], [1.75, ...line], [2.25]]]);
          // A title kept to one line still ends in an ellipsis inside its row, after the mark's column.
          expect([browser, 'long', await s.carrier.evaluate(`(() => { const b = document.querySelector('[data-testid="long"]'), t = b.querySelector('[data-exact-text]'), r = b.getBoundingClientRect(), l = t.getBoundingClientRect();
            return [t.scrollWidth > t.clientWidth, getComputedStyle(t).textOverflow, l.right <= r.right - parseFloat(getComputedStyle(b).paddingRight)]; })()`)]).toEqual([browser, 'long', [true, 'ellipsis', true]]);
          // The direction changes while the page runs: the face stacks its symbol over its title, after the mark.
          await s.tap('flip');
          await s.clock('settle');
          await s.tap('open');
          await s.clock('settle');
          expect([browser, 'column', await s.carrier.evaluate(`(([image, title]) => title.y > image.bottom)([...document.querySelector('[data-testid="turning"]').children].map((c) => c.getBoundingClientRect()))`)]).toEqual([browser, 'column', true]);
          expect([browser, 'column', await marks(s, resolve(dir, `${browser}-column.png`))]).toEqual([browser, 'column', expected]);
          // A bound padding changes with it, and the column still follows it; an ancestor's change is not a row's.
          const after = await rasters(s, resolve(dir, `${browser}-bound.png`));
          expect([browser, 'bound', after[0][0], after[2]]).toEqual([browser, 'bound', 2.125, [2.25, ...line]]);
          await s.tap('open2');
          await s.clock('settle');
          expect([browser, 'nested', (await rasters(s, resolve(dir, `${browser}-nested.png`), ['nested']))[0][0]]).toEqual([browser, 'nested', 2.125]);
        } finally { await s.close(); }
      }
    } finally {
      server?.close();
      rmSync(dir, { recursive: true, force: true });
    }
  }, 600000);
}
