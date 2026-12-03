// Real-browser verification of safe `align-content="end"` underflow slack on
// virtualized lists (`host/web-js/list.js` + `host/web/collection-glue.js`).
import { beforeAll, afterAll, test as bunTest, expect } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { cdpBrowser, chromium, DESKTOP_INPUT } from '../../scripts/agent-launch.mjs';
import { need } from '../../scripts/coverage.mjs';

const { unavailable } = chromium();
const test = need('chrome', unavailable, { test: bunTest });
let server, cdp, evaluate, call;
const suite = unavailable ? null : await cdpBrowser({ args: [DESKTOP_INPUT] });

beforeAll(async () => {
  if (unavailable) return;
  server = Bun.serve({ port: 0, hostname: '127.0.0.1', fetch(req) {
    const path = new URL(req.url).pathname;
    if (path === '/names.js') return new Response('export default [[], [], []]; export const types = [[], [], []]; export const sourceTypes = {};', { headers: { 'content-type': 'text/javascript' } });
    const file = path.startsWith('/web/') ? `..${path}` : existsSync(new URL(`.${path}`, import.meta.url)) ? `.${path}` : `../web${path}`;
    return new Response(path.endsWith('.js') ? readFileSync(new URL(file, import.meta.url)) : '<!doctype html><body style="margin:0"><main id="exact-root"></main>', {
      headers: { 'content-type': path.endsWith('.js') ? 'text/javascript' : 'text/html' },
    });
  } });
  ({ cdp } = suite);
  const { sessionId } = await suite.page();
  call = (method, params) => cdp.send(method, params, sessionId);
  evaluate = async expression => {
    const result = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  };
  await call('Page.navigate', { url: `http://127.0.0.1:${server.port}` });
  await evaluate(`Promise.all([import('/rt.js'), import('/list.js'), import('/collection-glue.js')]).then(([rt, list, glue]) => { globalThis.rt = rt; globalThis.list = list; globalThis.glue = glue; rt.clock.agent = true; })`);
}, 60_000);

afterAll(async () => {
  await suite?.close();
  server?.stop(true);
}, 60_000);

test('align-content=end underflows at bottom, resizes with port, keeps fixed content loop-free, and overflows cleanly', async () => {
  const result = await evaluate(`(async () => {
    const root = document.querySelector('#exact-root');
    root.innerHTML = '';
    const port = document.createElement('div');
    port.style.cssText = 'position:relative;width:300px;height:300px;padding:10px 0;box-sizing:border-box;overflow-y:auto;overflow-x:hidden;display:block';
    root.append(port);
    const items = rt.sig([0, 1]);
    list.load();
    await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    const own = rt.scope(() => list.vl(port, () => items(), i => i(), (row, item) => {
      const box = document.createElement('div');
      box.setAttribute('data-testid', 'row-' + item());
      box.style.cssText = 'height:40px;width:100%';
      box.textContent = 'msg ' + item();
      row.append(box);
    }, {
      x: false, ph: [300], pw: [300], est: 40, atEnd: true, follow: () => true, alignEnd: true,
      fixed: [
        el => { const h = document.createElement('div'); h.setAttribute('data-testid', 'lead'); h.style.cssText = 'height:20px;width:100%'; el.append(h); },
        el => { const f = document.createElement('div'); f.setAttribute('data-testid', 'trail'); f.style.cssText = 'height:10px;width:100%'; el.append(f); },
      ],
    }));
    rt.settled();
    const settle = async () => {
      for (let i = 0; i < 6; i++) {
        await globalThis.exact.lists.settle();
        await new Promise(r => requestAnimationFrame(r));
      }
    };
    await settle();
    const pr = port.getBoundingClientRect();
    const rectOf = id => {
      const r = port.querySelector('[data-testid="' + id + '"]').getBoundingClientRect();
      return { top: Math.round(r.top - pr.top), bottom: Math.round(r.bottom - pr.top) };
    };
    const slackEl = port.querySelector('[data-exact-list-slack]');
    const revBefore = port.$list.revision;
    await settle();
    const revAfter = port.$list.revision;
    const underflow = {
      lead: rectOf('lead'),
      row0: rectOf('row-0'),
      row1: rectOf('row-1'),
      trail: rectOf('trail'),
      slackAriaHidden: slackEl?.getAttribute('aria-hidden'),
      scrollHeight: port.scrollHeight,
      clientHeight: port.clientHeight,
      scrollTop: port.scrollTop,
      totalExtent: port.$list.index.total,
      stable: revBefore === revAfter,
    };

    // Keyboard shrinks viewport from 300px to 200px (inner 180px): slack shrinks from 170 to 70.
    port.style.height = '200px';
    await settle();
    const resized = {
      lead: rectOf('lead'),
      trail: rectOf('trail'),
      scrollHeight: port.scrollHeight,
      clientHeight: port.clientHeight,
      scrollTop: port.scrollTop,
    };

    // Grow past overflow: 10 rows (400px) + fixed (30px) = 430px in 280px inner -> slack removed, follows end.
    port.style.height = '300px';
    rt.act(() => rt.W(items, Array.from({ length: 10 }, (_, i) => i)))();
    await settle();
    const overflow = {
      hasSlack: !!port.querySelector('[data-exact-list-slack]'),
      scrollHeight: port.scrollHeight,
      clientHeight: port.clientHeight,
      scrollTop: Math.round(port.scrollTop),
      maxScroll: Math.round(port.scrollHeight - port.clientHeight),
      row9Bottom: rectOf('row-9').bottom,
      trailBottom: rectOf('trail').bottom,
    };

    rt.end(own);
    return { underflow, resized, overflow };
  })()`);

  expect(result.underflow).toEqual({
    lead: { top: 180, bottom: 200 },
    row0: { top: 200, bottom: 240 },
    row1: { top: 240, bottom: 280 },
    trail: { top: 280, bottom: 290 },
    slackAriaHidden: 'true',
    scrollHeight: 300,
    clientHeight: 300,
    scrollTop: 0,
    totalExtent: 110,
    stable: true,
  });
  expect(result.resized).toEqual({
    lead: { top: 80, bottom: 100 },
    trail: { top: 180, bottom: 190 },
    scrollHeight: 200,
    clientHeight: 200,
    scrollTop: 0,
  });
  expect(result.overflow.hasSlack).toBe(false);
  expect(result.overflow.scrollTop).toBe(result.overflow.maxScroll);
  expect(result.overflow.scrollTop).toBe(150);
  expect(result.overflow.trailBottom).toBe(290);
});
