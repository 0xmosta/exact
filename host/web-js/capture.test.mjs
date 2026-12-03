import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { drivable } from '../../scripts/coverage.mjs';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { decodePng } from '../../scripts/png.mjs';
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

// A served page draws its symbols with no script (LLP 1048.000 §1): the page's sheet holds their rule and each one's
// style its mask, at the weight, direction and fit the document's tree says. The runtime's pass draws them from computed
// style when the reader first acts, and finds nothing to change: in a button too, whose weight is its rule's (the
// shell's, and in a menu the look's), and under a bound text style, whose weight is the style's.
test('a page that waits for its reader draws its symbols before they act, as its runtime then draws them', async () => {
  const engines = await drivable(['chromium', 'firefox', 'webkit']);
  await renderedPages(`routes nav
  home "/" render=build activate=interaction

component App
  state count = 0
  state body = false
  action add
    count = count + 1
  view
    column
      column width=160 background-color="white" color="rgb(200, 0, 0)" font-size=40 font-weight=700 testId="symbols"
        image "symbol:star"
        row direction="rtl"
          image "symbol:forward-chevron"
        image "symbol:close" width=16 height=12 object-fit="cover" object-position="left top"
        image "symbol:play-fill"
        image "symbol:star" width=100 height=60 object-fit="none"
        image "symbol:star" width=100 height=60 object-fit="scale-down"
        button press=add aria-label="Add"
          image "symbol:star"
        column role="menu"
          button press=add aria-label="More"
            image "symbol:star"
        column font=(body ? "-exact-body" : "-exact-headline") font-weight=(body ? 700 : none)
          image "symbol:add"
        image "symbol:"
      button press=add
        text \`Count \${count}\`
`, async (_, html, dist) => {
    const entry = '/' + JSON.parse(readFileSync(resolve(dist, 'routes.json'), 'utf8')).files['app.js'];
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(req) {
      const { pathname } = new URL(req.url);
      if (pathname === '/') return new Response(html(''), { headers: { 'Content-Type': 'text/html' } });
      return new Response(Bun.file(resolve(dist, pathname.slice(1))));
    } });
    try {
      for (const engine of engines) {
        const browser = await suiteBrowser(engine);
        try {
          const page = await browser.newPage({ deviceScaleFactor: 1 });
          const requests = [];
          page.on('request', req => requests.push(new URL(req.url()).pathname));
          await page.goto(server.url.href);
          await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
          const symbols = page.getByTestId('symbols'), clip = await symbols.boundingBox();
          const read = () => symbols.locator('img').evaluateAll(images => images.map(el => {
            const { x, y, width, height } = el.getBoundingClientRect();
            const { backgroundColor, maskImage, maskSize, maskPosition } = getComputedStyle(el);
            return { x, y, width, height, backgroundColor, maskImage, maskSize, maskPosition,
              mask: el.style.getPropertyValue('--exact-symbol-mask') };
          }));
          // Each picture's pixels, a row of [r, g, b] each.
          const pixels = async images => {
            const shot = decodePng(await page.screenshot({ clip }));
            return images.map(({ x, y, width, height }) => {
              const out = [], [left, top, right, bottom] = [x - clip.x, y - clip.y, x - clip.x + width, y - clip.y + height].map(Math.round);
              for (let row = top; row < bottom; row++) for (let col = left; col < right; col++) {
                const at = (row * shot.width + col) * 4;
                out.push([...shot.data.subarray(at, at + 3)]);
              }
              return out;
            });
          };
          const served = await read(), drawn = await pixels(served);
          expect(served.slice(0, 6).map(({ width, height }) => [width, height]), engine)
            .toEqual([[48, 48], [48, 48], [16, 12], [48, 48], [100, 60], [100, 60]]);
          expect(served.at(-1).width, engine).toBe(40);
          expect([served[0].maskSize, served[0].maskPosition, served[2].maskSize, served[2].maskPosition, served[4].maskSize], engine)
            .toEqual(['100% 100%', '50% 50%', 'cover', '0% 0%', 'auto']);
          for (const [i, { mask, maskImage, backgroundColor }] of served.entries()) {
            const ink = drawn[i].filter(([r, g, b]) => r >= 200 && r <= 220 && g === b && g < 90).length;
            if (i === served.length - 1) {
              // No path, so no mask: the rule's own draws nothing, where none at all would fill the box with the ink.
              expect([mask, maskImage.startsWith('linear-gradient('), drawn[i].every(([r, g, b]) => r === 255 && g === 255 && b === 255)], engine).toEqual(['', true, true]);
              continue;
            }
            expect(maskImage, engine).toStartWith('url("data:image/svg+xml,');
            // A shape, not its box filled or left empty: in the page's colour, or in a button (6 and 7) in the button's
            // own, over the button's ground.
            const shape = [6, 7].includes(i) ? drawn[i].some(p => p.some((c, k) => c !== drawn[i][0][k])) : backgroundColor === 'rgb(200, 0, 0)' && ink > 0 && ink < drawn[i].length;
            expect(shape, `${engine}, symbol ${i}`).toBe(true);
          }
          expect([await page.evaluate(() => !!self.exact?.ready), requests.includes(entry)], engine).toEqual([false, false]);
          await page.getByRole('button', { name: 'Count 0' }).click();
          await page.getByRole('button', { name: 'Count 1' }).waitFor({ timeout: 5000 });
          await page.waitForFunction(() => self.exact?.ready && [...document.querySelectorAll('img')]
            .every(el => el.style.getPropertyValue('--exact-symbol-fit')), null, { timeout: 5000 });
          await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
          const adopted = await read(), redrawn = await pixels(adopted);
          const box = images => images.map(({ x, y, width, height }) => [x, y, width, height]);
          expect(box(adopted), engine).toEqual(box(served));
          // The pass leaves every pixel as it was, and each mask's text but in a button, whose symbol the look sizes
          // (the same drawing at another natural size), and for no path, where it writes an empty one.
          const changed = redrawn.map((after, i) => after.filter((p, at) => p.some((c, k) => c !== drawn[i][at][k])).length);
          expect(changed, engine).toEqual(served.map(() => 0));
          const texts = images => [0, 1, 2, 3, 4, 5, 8].map(i => images[i].mask);
          expect(texts(adopted), engine).toEqual(texts(served));
          expect(requests, engine).toContain(entry);
        } finally { await browser.close(); }
      }
    } finally { server.stop(true); }
  });
}, 120000);

const withModule = `shape Reading
  n: number

routes nav
  wait "/" render=build activate=interaction
  idle "/idle" render=build activate=idle

component App
  state count = 0
  state words = ""
  resource reading = read(count) as shape Reading else empty()
  action add
    count = count + 1
  action write(value: string)
    words = value
  view
    column
      button press=add
        text \`Count \${count}\`
      row press=add testId="card"
        text "Add from a card"
      button "Again" press=add testId="again"
      input value=words input=write testId="words" aria-label="Words"
      text \`Read \${reading.n}\`
      text \`Wrote \${words}\`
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
export function connect({ changed, agent, now, replayed }) {
  if (globalThis.refuse) { globalThis.refuse = 0; globalThis.refused = (globalThis.refused ?? 0) + 1; throw new Error('refused'); }
  globalThis.connected = (globalThis.connected ?? 0) + 1;
  globalThis.agent = agent;
  globalThis.announce = changed;
  globalThis.now = now;
  if (globalThis.early) changed('reading');
  globalThis.replayed = replayed;
  // Each click and edit the module hears: whether it is the runtime's copy of one it heard, and whether such a copy
  // is being dispatched.
  for (const type of ['click', 'input']) addEventListener(type, event => (globalThis.heard ??= []).push(\`\${type} \${replayed(event)} \${replayed()}\`), true);
}
`,
};

// LLP 1067 D5: the page module is the app's own code beside the page, so a page that waits for its reader connects it
// without its runtime.
test('a rendered page connects its page module once after first paint, and its runtime takes that connection', async () => {
  const engines = await drivable(['chromium', 'webkit']);
  await renderedPages(withModule, async (_, html, dist) => {
    const asked = [];
    // `fail`: how many answers for the module are a 500. `held`: what a request waits for, the module's (`module`) or
    // the plan's sheet's (`sheet`), with `arrived` called as the request comes.
    let fail = 0, held = {};
    const hold = name => { let release, arrived; const came = new Promise(r => { arrived = r; }); held[name] = { arrived, until: new Promise(r => { release = r; }) }; return { came, release }; };
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(req) {
      const { pathname, search } = new URL(req.url);
      if (pathname === '/' || pathname === '/idle') return new Response(html(pathname.slice(1)), { headers: { 'Content-Type': 'text/html' } });
      if (pathname.endsWith('.js')) asked.push(pathname + search);
      const waits = held[pathname === '/modules/index.js' ? 'module' : /^\/style-.*\.css$/.test(pathname) ? 'sheet' : ''];
      if (waits) { waits.arrived(); await waits.until; }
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
            // Until the runtime has a clock the module's is the time since navigation, then it is the page's.
            if (path === '/') expect([engine, await page.evaluate(() => { const from = performance.now(), now = globalThis.now(); return from <= now && now <= performance.now(); })]).toEqual([engine, true]);
            await press(page);
            expect([engine, path, await page.evaluate(() => globalThis.now() === self.exact.clock.now)]).toEqual([engine, path, true]);
            // The module heard the reader's press, then the runtime's copy of it, which alone is `replayed()`.
            if (path === '/') expect([engine, await page.evaluate(() => [globalThis.heard, globalThis.replayed()])]).toEqual([engine, [['click false false', 'click true true'], false]]);
            // The connection made before the runtime loaded reaches it: the answer that watched the topic is asked again.
            await page.evaluate(() => globalThis.announce('reading'));
            await page.getByText('Read 2').waitFor({ timeout: 5000 });
            expect([engine, path, painted, await page.evaluate(() => globalThis.connected), asked.filter(p => p.startsWith('/modules/'))])
              .toEqual([engine, path, true, 1, ['/modules/index.js']]);
            await page.close();
          }
          {
            const page = await browser.newPage();
            const heard = async shown => { await page.getByText(shown).waitFor({ timeout: 5000 }); return [engine, shown, await page.evaluate(() => globalThis.heard)]; };
            // Enter on a pressable that is no button is kept as a press, and the module heard a key: the copy is the
            // first click it hears.
            await page.goto(server.url.href);
            await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
            await page.getByTestId('card').press('Enter');
            expect(await heard('Count 1')).toEqual([engine, 'Count 1', ['click false false']]);
            // A click that a listener makes as it hears a copy is no copy, though it comes while one is dispatched.
            await page.goto(server.url.href);
            await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
            await page.evaluate(() => addEventListener('click', event => event.isTrusted || event.target.dataset.testid === 'again' || document.querySelector('[data-testid=again]').click(), true));
            await page.getByRole('button', { name: 'Count 0' }).click();
            expect(await heard('Count 2')).toEqual([engine, 'Count 2', ['click false false', 'click true true', 'click false true']]);
            // An edit is copied as the event the module heard. The runtime waits for its sheet while the reader types.
            let sheet = hold('sheet');
            await page.goto(server.url.href);
            await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
            await page.getByTestId('words').pressSequentially('ab');
            await sheet.came;
            held = {};
            sheet.release();
            expect(await heard('Wrote ab')).toEqual([engine, 'Wrote ab', ['input false false', 'input false false', 'input true true']]);
            // A press made before the module connected reaches it only as the copy, which is then no replay.
            const module = hold('module');
            sheet = hold('sheet');
            await page.goto(server.url.href);
            await page.getByRole('button', { name: 'Count 0' }).click();
            await sheet.came;
            delete held.module;
            module.release();
            await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
            held = {};
            sheet.release();
            expect(await heard('Count 1')).toEqual([engine, 'Count 1', ['click false false']]);
            await page.close();
          }
          const page = await browser.newPage();
          // Under the agent the runtime connects it, with the driver's clock.
          await page.goto(new URL('/?agent', server.url).href);
          await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
          expect([engine, await page.evaluate(() => [globalThis.agent, globalThis.replayed()])]).toEqual([engine, [true, false]]);
          // A module that did not load is the runtime's to load, from the URL its retry asks.
          asked.length = 0;
          fail = 1;
          await page.goto(server.url.href);
          await page.waitForFunction(() => self.exact.nativeAttempt === 1, null, { timeout: 5000 });
          await press(page);
          await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
          expect([engine, asked.filter(p => p.startsWith('/modules/'))]).toEqual([engine, ['/modules/index.js', '/modules/index.js?exact-native-retry=1']]);
          // The reader presses while the page's own load of the module is out. The runtime waits for that load, and
          // when it has failed loads the module itself, from the URL its retry asks.
          asked.length = 0;
          fail = 1;
          const module = hold('module');
          await page.goto(server.url.href);
          await module.came;
          await page.evaluate(() => {
            const load = self.exact.nativeLoad, then = load.then.bind(load);
            load.then = (...handlers) => { self.waited = true; return then(...handlers); };
          });
          await press(page);
          await page.waitForFunction(() => self.waited, null, { timeout: 5000 });
          held = {};
          module.release();
          await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
          expect([engine, asked.filter(p => p.startsWith('/modules/'))]).toEqual([engine, ['/modules/index.js', '/modules/index.js?exact-native-retry=1']]);
          // A topic the module announced before the runtime loaded reaches the runtime before its first render, where
          // no answer watches it. The answer asked afterwards reads the module as it is then, and is not asked again
          // for that topic: the next announcement gives its second answer.
          const sheet = hold('sheet');
          await page.addInitScript(() => { globalThis.early = true; });
          await page.goto(server.url.href);
          await page.waitForFunction(() => self.exact.nativeTopics?.size === 1, null, { timeout: 5000 });
          await page.getByRole('button', { name: 'Count 0' }).click();
          await sheet.came;
          await page.waitForFunction(() => self.exact.nativeChanged && !self.exact.nativeTopics.size, null, { timeout: 5000 });
          // The runtime tells the topic in a task of its own, queued before this one.
          await page.evaluate(() => new Promise(done => setTimeout(done)));
          held = {};
          sheet.release();
          await page.getByRole('button', { name: 'Count 1' }).waitFor({ timeout: 5000 });
          await page.getByText('Read 1').waitFor({ timeout: 5000 });
          await page.evaluate(() => globalThis.announce('reading'));
          await page.getByText('Read 2').waitFor({ timeout: 5000 });
          // A module whose `connect` threw is the runtime's to load afresh, as one that did not load is: the instance
          // that refused is not connected a second time.
          asked.length = 0;
          await page.addInitScript(() => { globalThis.refuse = 1; });
          await page.goto(server.url.href);
          await page.waitForFunction(() => self.exact.nativeAttempt === 1, null, { timeout: 5000 });
          await press(page);
          await page.waitForFunction(() => globalThis.connected === 1, null, { timeout: 5000 });
          expect([engine, await page.evaluate(() => globalThis.refused), asked.filter(p => p.startsWith('/modules/'))])
            .toEqual([engine, 1, ['/modules/index.js', '/modules/index.js?exact-native-retry=1']]);
        } finally { await browser.close(); }
      }
    } finally { server.stop(true); }
  }, files);
}, 120000);

// A page starts at the browser's first paint entry (Paint Timing, https://w3c.github.io/paint-timing/). A browser records
// none for a page that draws nothing, and WebKit none while a page's text and images are below the fold of a scroller
// inside it. Such a page starts after `load`.
test('a page the browser records no paint entry for starts after load', async () => {
  const engines = await drivable(['chromium', 'webkit']);
  await renderedPages(`routes nav
  idle "/" render=build activate=idle
  wait "/wait" render=build activate=interaction

component App
  view
    column height=100
`, async (_, html, dist) => {
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(req) {
      const { pathname } = new URL(req.url);
      if (pathname === '/' || pathname === '/wait') return new Response(html(pathname.slice(1)), { headers: { 'Content-Type': 'text/html' } });
      const file = Bun.file(resolve(dist, pathname.slice(1)));
      return await file.exists() ? new Response(file) : new Response(null, { status: 404 });
    } });
    try {
      for (const engine of engines) {
        const browser = await suiteBrowser(engine);
        try {
          // The idle page runs its runtime. The page that waits for its reader connects its page module without one.
          for (const [path, started] of [['/', () => self.exact.ready === true], ['/wait', () => globalThis.connected === 1]]) {
            const page = await browser.newPage();
            await page.addInitScript(() => addEventListener('load', () => { globalThis.atLoad = [!!self.exact.ready, !!self.exact.nativeLoad]; }));
            await page.goto(new URL(path, server.url).href);
            await page.waitForFunction(started, null, { timeout: 5000 });
            expect([engine, path, await page.evaluate(() => [performance.getEntriesByType('paint').length, globalThis.atLoad, self.exact.ready === true])])
              .toEqual([engine, path, [0, [false, false], path === '/']]);
            await page.close();
          }
        } finally { await browser.close(); }
      }
    } finally { server.stop(true); }
  }, { 'modules/web/index.js': files['modules/web/index.js'] });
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
