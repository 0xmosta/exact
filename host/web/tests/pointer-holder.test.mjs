// Held pointers across re-renders and arrival-time timers on both web targets (LLP 1005 §3, expo/exact#2778 B4):
//   1. Stable ancestor holding pointer handlers hears the real `pointerup` when a touch drag moves its pressed
//      child to another keyed list (no spurious `pointercancel` on `lostpointercapture`).
//   2. A row reordered in its own keyed `for` during a touch drag stays live and hears `pointerup`.
//   3. A timer due at `pointerup`'s arrival that unmounts the node keeps its `pointerup` handler from running.
//   4. The reporter's declined case: a card whose own handlers unmount with it hears nothing more (`down 1 up 0 cancel 0`).
//   5. `pan` and its holders as on 47bf44933: a pan's lost capture cancels the contact (`pointercancel` then a begun
//      pan's `panrelease(0, 0)`, no later `pointerup`), also after the pan made its node inert or was removed; a
//      removal inside a blur's or a window exit's `pointercancel` that stops propagation leaves one terminal event;
//      and a capture loss inside the slop keeps the mouse's click suppressed while another pointer's pan begins.
//   6. Removing a capturing child so `pointerup` misses the document, then clicking the mounted ancestor, cancels
//      the stale contact first and still delivers the fresh `pointerdown`, `pointerup`, and `press`.
//   7. Plain-HTML oracle: no Exact code, verifying the engine delivers `pointerup` after `lostpointercapture`.
import { afterAll, beforeAll, expect } from 'bun:test';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests, need } from '../../../scripts/coverage.mjs';
import { webCompiler } from '../../web-js/module.mjs';

const root = resolve(import.meta.dir, '../../..');
const wasmDist = process.env.EXACT_WEB_DIST;
const engines = await engineTests(['chromium', 'firefox', 'webkit']);

const APP = `keyframes leave
  to opacity=0

component App
  state moved = false
  state bDowns = 0
  state bMoves = 0
  state bUps = 0
  state bCancels = 0
  state bTrace = ""

  state items = ["a", "b", "c"]
  state reordered = false
  state rDowns = 0
  state rMoves = 0
  state rUps = 0
  state rCancels = 0
  state rTrace = ""

  state armed = false
  state expired = false
  state eDowns = 0
  state eUps = 0
  state eCancels = 0

  state selfMoved = false
  state selfDowns = 0
  state selfUps = 0
  state selfCancels = 0

  state panTrace = ""

  state panGone = false
  state panUnmountTrace = ""
  state panRetired = ""

  state disOff = false
  state disTrace = ""
  state rmGone = false
  state rmTrace = ""
  state blGone = false
  state blTrace = ""

  state reuseTrace = ""
  state reuseHits = 0
  state otherMoves = 0

  action bDown(e: PointerEvent)
    bDowns = bDowns + 1
    bTrace = \`\${bTrace} down\`
  action bMove(e: PointerEvent)
    bMoves = bMoves + 1
    bTrace = \`\${bTrace} move\`
    if bDowns > bUps + bCancels && !moved
      moved = true
  action bUp(e: PointerEvent)
    bUps = bUps + 1
    bTrace = \`\${bTrace} up\`
  action bCancel(e: PointerEvent)
    bCancels = bCancels + 1
    bTrace = \`\${bTrace} cancel\`

  action rDown(k: string, e: PointerEvent)
    rDowns = rDowns + 1
    rTrace = \`\${rTrace} down:\${k}\`
  action rMove(k: string, e: PointerEvent)
    rMoves = rMoves + 1
    rTrace = \`\${rTrace} move:\${k}\`
    if rDowns > rUps + rCancels && !reordered
      reordered = true
      items = ["c", "a", "b"]
  action rUp(k: string, e: PointerEvent)
    rUps = rUps + 1
    rTrace = \`\${rTrace} up:\${k}\`
  action rCancel(k: string, e: PointerEvent)
    rCancels = rCancels + 1
    rTrace = \`\${rTrace} cancel:\${k}\`

  action eDown(e: PointerEvent)
    eDowns = eDowns + 1
    armed = true
  action doExpire
    expired = true
  action eUp(e: PointerEvent)
    eUps = eUps + 1
  action eCancel(e: PointerEvent)
    eCancels = eCancels + 1
  task expire when armed && !expired
    after(60000, doExpire)

  action selfDown(e: PointerEvent)
    selfDowns = selfDowns + 1
  action selfMove(e: PointerEvent)
    if selfDowns > selfUps + selfCancels
      selfMoved = true
  action selfUp(e: PointerEvent)
    selfUps = selfUps + 1
  action selfCancel(e: PointerEvent)
    selfCancels = selfCancels + 1

  action pNote(tag: string)
    panTrace = \`\${panTrace} \${tag}\`
  action onPan(dx: number, dy: number)
    panTrace = \`\${panTrace} pan\`
  action onPanRelease(vx: number, vy: number)
    panTrace = \`\${panTrace} release(\${vx},\${vy})\`
  action retirePan(kind: string, dx: number, dy: number)
    if kind != "lift"
      panRetired = kind
    panTrace = \`\${panTrace} pan\`
  action retireAtLift(kind: string)
    if kind == "lift"
      panRetired = kind

  action uPan(dx: number, dy: number)
    panUnmountTrace = \`\${panUnmountTrace} pan\`
  action uCancel(e: PointerEvent)
    panUnmountTrace = \`\${panUnmountTrace} cancel\`
    panGone = true
  action uRelease(vx: number, vy: number)
    panUnmountTrace = \`\${panUnmountTrace} release(\${vx},\${vy})\`

  action disNote(tag: string)
    disTrace = \`\${disTrace} \${tag}\`
  action disPan(dx: number, dy: number)
    disOff = true

  action rmNote(tag: string)
    rmTrace = \`\${rmTrace} \${tag}\`
  action rmCancel(e: PointerEvent)
    rmTrace = \`\${rmTrace} cancel(\${round(e.clientX)})\`
  action rmPan(dx: number, dy: number)
    rmTrace = \`\${rmTrace} pan\`
  action rmMove(e: PointerEvent)
    if e.buttons > 0 && e.offsetX > 120 && !rmGone
      rmGone = true
      rmTrace = \`\${rmTrace} remove(\${round(e.clientX)})\`

  action blNote(tag: string)
    blTrace = \`\${blTrace} \${tag}\`
  action blPan(dx: number, dy: number)
    blTrace = \`\${blTrace} pan\`
  action blCancel(e: PointerEvent)
    stopPropagation()
    blGone = true
    blTrace = \`\${blTrace} card-cancel\`

  action reuseNote(tag: string)
    reuseTrace = \`\${reuseTrace} \${tag}\`
  action reuseMove(e: PointerEvent)
    reuseTrace = \`\${reuseTrace} move(\${e.buttons},\${round(e.clientX)})\`
  action reuseCancel(e: PointerEvent)
    reuseTrace = \`\${reuseTrace} cancel(\${round(e.clientX)})\`
  action reuseHit
    reuseHits = reuseHits + 1
  action otherMove(e: PointerEvent)
    otherMoves = otherMoves + 1

  view
    column gap=8 padding=8
      row testId="board" gap=8 touch-action="none" pointerdown=bDown pointermove=bMove pointerup=bUp pointercancel=bCancel
        column width=150 height=70 testId="todo"
          for k in (moved ? [] : ["card"]) key=k
            box width=120 height=50 testId="card"
              text "Card"
        column width=150 height=70 testId="done"
          for k in (moved ? ["card"] : []) key=k
            box width=120 height=50 testId="card-done"
              text "Card"
      text \`\${bDowns} \${bMoves} \${bUps} \${bCancels}|\${bTrace}\` testId="b-out"

      column testId="reorder-list" width=200 touch-action="none"
        for k in items key=k
          box width=180 height=32 testId=\`row-\${k}\` pointerdown=rDown(k) pointermove=rMove(k) pointerup=rUp(k) pointercancel=rCancel(k)
            text k
      text \`\${rDowns} \${rMoves} \${rUps} \${rCancels}|\${rTrace}\` testId="r-out"

      if !expired
        box width=140 height=44 testId="ephemeral" touch-action="none" pointerdown=eDown pointerup=eUp pointercancel=eCancel
          text "Ephemeral"
      text \`\${eDowns} \${eUps} \${eCancels} \${expired}\` testId="e-out"

      row gap=8 testId="self-board" touch-action="none"
        column width=150 height=60 testId="self-todo"
          for k in (selfMoved ? [] : ["card"]) key=k
            box width=120 height=44 testId="self-card" touch-action="none" pointerdown=selfDown pointermove=selfMove pointerup=selfUp pointercancel=selfCancel
              text "Self"
        column width=150 height=60 testId="self-done"
          for k in (selfMoved ? ["card"] : []) key=k
            box width=120 height=44 testId="self-card-done" touch-action="none" pointerdown=selfDown pointermove=selfMove pointerup=selfUp pointercancel=selfCancel
              text "Self"
      text \`down \${selfDowns} up \${selfUps} cancel \${selfCancels}\` testId="self-out"

      box testId="pan-board" width=280 height=70 touch-action="none" pointerdown=pNote("board-down") pointerup=pNote("board-up") pointercancel=pNote("board-cancel")
        box testId="pan-card" width=200 height=50 touch-action="none" pan=onPan panrelease=onPanRelease pointerdown=pNote("card-down") pointerup=pNote("card-up") pointercancel=pNote("card-cancel")
          text "Pan"
      button "Steal" testId="pan-steal" press=pNote("steal-press")
      text panTrace testId="pan-out"

      box testId="pan-unmount-host" width=240 height=56 touch-action="none"
        if !panGone
          box testId="pan-unmount" width=200 height=48 touch-action="none" pan=uPan panrelease=uRelease pointercancel=uCancel
            text "Pan unmount"
      text panUnmountTrace testId="pan-unmount-out"

      for kind in ["plain", "exit", "lift"] key=kind
        button width=280 height=60 touch-action="none" press=pNote("press") pointerdown=pNote("down") pointerup=pNote("up") pointercancel=pNote("cancel")
          if panRetired != kind
            box width=200 height=48 testId=\`retire-\${kind}\` touch-action="none" pan=retirePan(kind) panrelease=onPanRelease pointerup=retireAtLift(kind) pointercancel=pNote("retired-cancel") -exact-exit-animation=(kind == "exit" ? "leave 10s linear both" : "none")
              text "Retire"

      box testId="dis-board" width=280 height=56 touch-action="none" pointerdown=disNote("down") pointerup=disNote("up") pointercancel=disNote("cancel")
        box testId="dis-pan" width=200 height=44 touch-action="none" pan=disPan inert=disOff
          text "Disable"
      text disTrace testId="dis-out"

      box testId="rm-parent" width=300 height=56 touch-action="none" pointerdown=rmNote("down") pointerup=rmNote("up") pointercancel=rmCancel
        if !rmGone
          box testId="rm-pan" width=280 height=44 touch-action="none" pan=rmPan
            box testId="rm-child" width=260 height=36 pointermove=rmMove
              text "Remove"
      text rmTrace testId="rm-out"

      box testId="bl-board" width=280 height=56 touch-action="none" pointerdown=blNote("board-down") pointerup=blNote("board-up") pointercancel=blNote("board-cancel")
        if !blGone
          box testId="bl-card" width=200 height=44 touch-action="none" pan=blPan pointercancel=blCancel
            text "Blur"
      text blTrace testId="bl-out"

      row gap=8
        row testId="reuse-board" width=240 height=56 gap=8 touch-action="none" pointerdown=reuseNote("down") pointermove=reuseMove pointerup=reuseNote("up") pointercancel=reuseCancel
          box testId="reuse-card" width=100 height=44
            text "Capture"
          button "Hit" testId="reuse-btn" press=reuseHit
        box testId="reuse-other" width=100 height=56 pointermove=otherMove
          text "Other"
      text \`\${reuseHits}|\${otherMoves}|\${reuseTrace}\` testId="reuse-out"
`;

const ORACLE_HTML = `<!doctype html>
<div id="board" style="width:360px;height:140px;touch-action:none;display:flex;gap:12px">
  <div id="todo" style="width:160px;height:120px"><div id="card" style="width:120px;height:50px">Card</div></div>
  <div id="done" style="width:160px;height:120px"></div>
</div>
<div id="list" style="width:240px;height:140px;touch-action:none">
  <div id="row-a" style="width:180px;height:36px">A</div>
  <div id="row-b" style="width:180px;height:36px">B</div>
  <div id="row-c" style="width:180px;height:36px">C</div>
</div>
<script>
window.events = [];
const label = n => n === window ? 'window' : n === document ? 'document' : n?.id || n?.localName || String(n);
const log = (where, e) => window.events.push([where, e.type, label(e.target), e.pointerType]);
for (const t of ['pointerdown', 'gotpointercapture', 'pointermove', 'lostpointercapture', 'pointerup', 'pointercancel'])
  document.addEventListener(t, e => log('doc', e), true);
const card = document.getElementById('card');
let moved1 = false;
document.getElementById('board').addEventListener('pointermove', e => {
  if (!moved1 && (e.pointerType === 'touch' || e.buttons)) {
    moved1 = true;
    card.remove();
    const n = document.createElement('div');
    n.id = 'card-done'; n.style.cssText = 'width:120px;height:50px'; n.textContent = 'Card';
    document.getElementById('done').appendChild(n);
  }
});
const rowA = document.getElementById('row-a');
let moved2 = false;
document.getElementById('list').addEventListener('pointermove', e => {
  if (!moved2 && (e.pointerType === 'touch' || e.buttons)) {
    moved2 = true;
    document.getElementById('list').appendChild(rowA);
  }
});
window.ready = true;
</script>`;

let dir, jsServer, wasmServer, oracleServer;
beforeAll(async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  mkdirSync(resolve(root, 'target'), { recursive: true });
  dir = mkdtempSync(resolve(root, 'target/pointer-holder-'));
  const name = 'Pointer holder';
  const id = wasmDist ? JSON.parse(readFileSync(resolve(wasmDist, 'exact.json'), 'utf8')).app.id : 'test.pointer-holder';
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name, app: { id, name }, host: { web: {} } }));
  writeFileSync(resolve(dir, 'app.contract'), APP);
  const jsDist = resolve(dir, 'dist');
  const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', 'pointer-holder', '--out', jsDist, '--render', 'none'], {
    cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, stdout: 'pipe', stderr: 'pipe',
  });
  const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
  expect(status, stdout + stderr).toBe(0);
  const serve = dist => Bun.serve({ hostname: '127.0.0.1', port: 0, async fetch(req) {
    const path = new URL(req.url).pathname;
    const file = Bun.file(path === '/__plan' ? resolve(jsDist, 'app.plan') : resolve(dist, path === '/' ? 'index.html' : path.slice(1)));
    return await file.exists() ? new Response(file) : new Response('not found', { status: 404 });
  } });
  jsServer = serve(jsDist);
  if (wasmDist) wasmServer = serve(wasmDist);
  oracleServer = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: () => new Response(ORACLE_HTML, { headers: { 'content-type': 'text/html' } }) });
}, 120000);
afterAll(() => {
  jsServer?.stop(true);
  wasmServer?.stop(true);
  oracleServer?.stop(true);
  if (dir) rmSync(dir, { recursive: true, force: true });
});

async function withPage(engine, runtime, { agent = false, touch = false } = {}, run) {
  const browser = await suiteBrowser(engine);
  try {
    const page = await browser.newPage({ viewport: { width: 640, height: 1400 }, ...(touch ? { hasTouch: true } : {}) });
    const errors = [];
    page.on('pageerror', err => errors.push(err.message));
    if (runtime === 'wasm') {
      await page.goto(new URL(agent ? '?agent=1' : '/', wasmServer.url).href);
      await page.waitForFunction(() => globalThis.exact?.reload && document.getElementById('exact-root')?.dataset.bootMs != null, null, { timeout: 10000 });
      await page.evaluate(async () => {
        await exact.ready;
        await exact.reload(new Uint8Array(await (await fetch('/__plan')).arrayBuffer()), true);
      });
      await page.waitForFunction(
        () => !!document.querySelector('[data-testid="board"]')?.exactPointerDown
          && typeof globalThis.exact?.createInputHandlers === 'function'
          && typeof globalThis.exact?.pickerOpened === 'function',
        null,
        { timeout: 10000 },
      );
    } else {
      await page.goto(new URL(agent ? '?agent=1' : '/', jsServer.url).href);
      await page.waitForFunction(
        () => !!globalThis.exact?.ready
          && exact.inflight.n === 0
          && typeof globalThis.exact?.createInputHandlers === 'function'
          && typeof globalThis.exact?.pickerOpened === 'function'
          && !!document.querySelector('[data-testid="board"]')?.$pointer,
        null,
        { timeout: 10000 },
      );
      if (agent) await page.evaluate(() => Promise.resolve(globalThis.exact.ready));
    }
    const result = await run(page);
    expect(errors).toEqual([]);
    return result;
  } finally { await browser.close(); }
}

const centre = (page, testId) => page.evaluate(id => {
  const r = document.querySelector(`[data-testid="${id}"]`).getBoundingClientRect();
  return [r.x + r.width / 2, r.y + r.height / 2];
}, testId);

const frame = page => page.evaluate(() => new Promise(ok => requestAnimationFrame(() => requestAnimationFrame(ok))));

async function touchDrag(page, points, id = 1) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 2 });
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: points[0][0], y: points[0][1], id }] });
  for (const [x, y] of points.slice(1)) {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y, id }] });
    await frame(page);
  }
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  await frame(page);
}

for (const runtime of ['js', 'wasm']) {
  const check = runtime === 'wasm' && !wasmDist ? need('fixture', 'name a wasm web build with EXACT_WEB_DIST') : engines.chromium;

  check(`chromium ${runtime}: touch drag re-rendering a pressed card into another list reaches board pointerup`, async () => {
    const out = await withPage('chromium', runtime, { touch: true }, async page => {
      await page.evaluate(() => {
        window.__lost = [];
        document.addEventListener('lostpointercapture', e => {
          window.__lost.push(e.target === document ? 'document' : e.target?.dataset?.testid || e.target?.localName);
        }, true);
      });
      const [x, y] = await centre(page, 'card');
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 2 });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 1 }] });
      for (const [mx, my] of [[x + 20, y], [x + 170, y]]) {
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: mx, y: my, id: 1 }] });
        await frame(page);
      }
      const lostBeforeLift = await page.evaluate(() => [...window.__lost]);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await frame(page);
      const moved = await page.evaluate(() => [!!document.querySelector('[data-testid="card"]'), !!document.querySelector('[data-testid="card-done"]')]);
      return { text: await page.locator('[data-testid="b-out"]').textContent(), moved, lostBeforeLift };
    });
    expect(out.moved).toEqual([false, true]);
    expect(out.lostBeforeLift).toContain('document');
    const [counts, trace] = out.text.split('|');
    const [downs, moves, ups, cancels] = counts.split(' ').map(Number);
    expect([downs, ups, cancels]).toEqual([1, 1, 0]);
    expect(moves).toBeGreaterThanOrEqual(2);
    expect(trace.trim().split(' ').at(-1)).toBe('up');
    expect(trace).not.toContain('cancel');
  }, 30000);

  check(`chromium ${runtime}: touch drag reordering a row in its keyed for reaches row pointerup`, async () => {
    const out = await withPage('chromium', runtime, { touch: true }, async page => {
      await page.evaluate(() => {
        window.__lost = [];
        document.addEventListener('lostpointercapture', e => {
          window.__lost.push(e.target === document ? 'document' : e.target?.dataset?.testid || e.target?.localName);
        }, true);
      });
      // Drag row-c to front (`["c", "a", "b"]`) so both JS (LIS) and wasm (forward cursor) move row-c via insertBefore.
      const [x, y] = await centre(page, 'row-c');
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 2 });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 1 }] });
      for (const [mx, my] of [[x + 10, y - 10], [x + 15, y - 50]]) {
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: mx, y: my, id: 1 }] });
        await frame(page);
      }
      const lostBeforeLift = await page.evaluate(() => [...window.__lost]);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await frame(page);
      const order = await page.evaluate(() => [...document.querySelectorAll('[data-testid="reorder-list"] [data-testid^="row-"]')].map(n => n.dataset.testid));
      return { text: await page.locator('[data-testid="r-out"]').textContent(), order, lostBeforeLift };
    });
    expect(out.order).toEqual(['row-c', 'row-a', 'row-b']);
    expect(out.lostBeforeLift).toContain('row-c');
    const [counts, trace] = out.text.split('|');
    const [downs, moves, ups, cancels] = counts.split(' ').map(Number);
    expect([downs, ups, cancels]).toEqual([1, 1, 0]);
    expect(moves).toBeGreaterThanOrEqual(2);
    expect(trace.trim().split(' ').at(-1)).toBe('up:c');
    expect(trace).not.toContain('cancel');
  }, 30000);

  check(`chromium ${runtime}: a timer due at pointerup arrival unmounts the node before pointerup runs`, async () => {
    const out = await withPage('chromium', runtime, { agent: runtime === 'js', touch: true }, async page => {
      const [x, y] = await centre(page, 'ephemeral');
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 2 });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 1 }] });
      await page.waitForFunction(() => document.querySelector('[data-testid="e-out"]').textContent.startsWith('1 0 0 false'));
      // Advance the arrival clock deterministically with the timer still due and unfired (no sleep).
      const beforeLift = await page.evaluate(isJs => {
        if (isJs) {
          exact.clock.now = 60000;
        } else {
          const orig = performance.now.bind(performance);
          window.__origNow = orig;
          performance.now = () => orig() + 60000;
        }
        return !!document.querySelector('[data-testid="ephemeral"]')?.isConnected;
      }, runtime === 'js');
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await frame(page);
      const afterLift = await page.evaluate(() => {
        if (window.__origNow) performance.now = window.__origNow;
        return {
          connected: !!document.querySelector('[data-testid="ephemeral"]'),
          text: document.querySelector('[data-testid="e-out"]').textContent,
        };
      });
      return { beforeLift, afterLift };
    });
    expect(out.beforeLift).toBe(true);
    expect(out.afterLift).toEqual({ connected: false, text: '1 0 0 true' });
  }, 30000);

  check(`chromium ${runtime}: declined case — a removed card holding its own handlers hears down 1 up 0 cancel 0`, async () => {
    const text = await withPage('chromium', runtime, { touch: true }, async page => {
      const [x, y] = await centre(page, 'self-card');
      await touchDrag(page, [[x, y], [x + 20, y], [x + 170, y]]);
      return page.locator('[data-testid="self-out"]').textContent();
    });
    expect(text).toBe('down 1 up 0 cancel 0');
  }, 30000);

  check(`chromium ${runtime}: a begun pan losing capture emits pointercancel then panrelease(0, 0) with no later pointerup`, async () => {
    const out = await withPage('chromium', runtime, {}, async page => {
      const [x, y] = await centre(page, 'pan-card');
      // Capture loss inside the slop: the pan drops its contact and its holders hear pointercancel.
      await page.evaluate(() => {
        window.__panId = null;
        document.querySelector('[data-testid="pan-card"]').addEventListener('pointerdown', e => { window.__panId = e.pointerId; });
      });
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 2, y);
      await frame(page);
      await page.evaluate(() => document.querySelector('[data-testid="pan-card"]').releasePointerCapture(window.__panId));
      await page.mouse.up();
      await frame(page);
      const slopTrace = (await page.locator('[data-testid="pan-out"]').textContent()).trim();
      // Begun pan losing capture: pointercancel on card and ancestor board before panrelease(0, 0), no later pointerup.
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 60, y);
      await frame(page);
      await page.evaluate(() => document.querySelector('[data-testid="pan-card"]').releasePointerCapture(window.__panId));
      await frame(page);
      await page.mouse.move(x + 65, y);
      await page.mouse.up();
      await frame(page);
      const afterRelease = (await page.locator('[data-testid="pan-out"]').textContent()).trim();
      // Another element stealing capture from a begun pan gives the same order with no later pointerup.
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 60, y);
      await frame(page);
      await page.evaluate(() => document.querySelector('[data-testid="pan-board"]').setPointerCapture(window.__panId));
      await frame(page);
      await page.mouse.move(x + 65, y);
      await page.mouse.up();
      await frame(page);
      const afterSteal = (await page.locator('[data-testid="pan-out"]').textContent()).trim();
      return {
        slopTrace,
        begunTrace: afterRelease.slice(slopTrace.length).trim(),
        stealTrace: afterSteal.slice(afterRelease.length).trim(),
      };
    });
    expect(out.slopTrace).toBe('card-down board-down card-cancel board-cancel');
    expect(out.begunTrace).toBe('card-down board-down pan card-cancel board-cancel release(0,0)');
    expect(out.stealTrace).toBe('card-down board-down pan card-cancel board-cancel release(0,0)');
  }, 30000);

  check(`chromium ${runtime}: a begun pan that made its node inert still cancels its holders when it loses capture`, async () => {
    const trace = await withPage('chromium', runtime, {}, async page => {
      await page.getByTestId('dis-pan').evaluate(el => el.addEventListener('pointerdown', e => { window.__panId = e.pointerId; }));
      const [x, y] = await centre(page, 'dis-pan');
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 60, y);
      await frame(page);
      // The pan began and made its node inert; its next move drops its contact and keeps the capture.
      await page.mouse.move(x + 62, y);
      await frame(page);
      expect(await page.getByTestId('dis-pan').evaluate(el => el.inert)).toBe(true);
      expect((await page.getByTestId('dis-out').textContent()).trim()).toBe('down');
      await page.getByTestId('dis-out').evaluate(el => el.setPointerCapture(window.__panId));
      await page.mouse.move(x + 65, y);
      await page.mouse.up();
      await frame(page);
      return (await page.getByTestId('dis-out').textContent()).trim();
    });
    expect(trace).toBe('down cancel');
  }, 30000);

  check(`chromium ${runtime}: a child's pointermove that removes a begun pan cancels the parent at that move's point`, async () => {
    const out = await withPage('chromium', runtime, {}, async page => {
      const box = await page.getByTestId('rm-child').evaluate(el => { const r = el.getBoundingClientRect(); return [r.x, r.y + r.height / 2]; });
      const [left, y] = box;
      await page.mouse.move(left + 20, y);
      await page.mouse.down();
      await page.mouse.move(left + 60, y);
      await frame(page);
      await page.mouse.move(left + 140, y);
      await frame(page);
      await page.mouse.up();
      await frame(page);
      return { trace: (await page.getByTestId('rm-out').textContent()).trim(), at: Math.round(left + 140), before: Math.round(left + 60) };
    });
    expect(out.trace).toMatch(/^down( pan)+ remove\(\d+\) cancel\(\d+\)$/);
    expect(out.trace.endsWith(`remove(${out.at}) cancel(${out.at})`), `${out.trace}; previous move at ${out.before}`).toBe(true);
  }, 30000);

  check(`chromium ${runtime}: a pan removed inside a blur's or a window exit's stopped pointercancel ends its contact once`, async () => {
    for (const how of ['blur', 'pointerout']) {
      const out = await withPage('chromium', runtime, {}, async page => {
        await page.evaluate(() => new Promise(loaded => {
          window.__panId = null;
          document.querySelector('[data-testid="bl-card"]').addEventListener('pointerdown', e => { window.__panId = e.pointerId; });
          // Tab from this button into the frame blurs the window natively, so the browser checkpoints microtasks
          // between the window's blur listeners, as when a person switches windows.
          const from = document.body.appendChild(document.createElement('button'));
          from.id = 'tab-from';
          const frame = document.body.appendChild(document.createElement('iframe'));
          frame.onload = loaded;
          frame.srcdoc = '<button>in</button>';
        }));
        const [x, y] = await centre(page, 'bl-card');
        await page.mouse.move(x, y);
        await page.mouse.down();
        await page.mouse.move(x + 60, y);
        await frame(page);
        if (how === 'blur') {
          await page.evaluate(() => document.getElementById('tab-from').focus());
          await page.keyboard.press('Tab');
        } else {
          // A window exit under the pan's capture cannot be driven here; this dispatch is its record's shape.
          await page.evaluate(() => document.querySelector('[data-testid="bl-card"]').dispatchEvent(new PointerEvent('pointerout', { pointerId: window.__panId, pointerType: 'mouse', bubbles: true, relatedTarget: null })));
        }
        await frame(page);
        await page.mouse.move(x + 65, y);
        await page.mouse.up();
        await frame(page);
        return {
          connected: await page.evaluate(() => !!document.querySelector('[data-testid="bl-card"]')),
          trace: (await page.getByTestId('bl-out').textContent()).trim(),
        };
      });
      expect(out, `${runtime} ${how}`).toEqual({ connected: false, trace: 'board-down pan card-cancel' });
    }
  }, 60000);

  check(`chromium ${runtime}: a begun pan unmounted inside pointercancel on capture loss skips panrelease(0, 0)`, async () => {
    for (const how of ['release', 'steal']) {
      const out = await withPage('chromium', runtime, {}, async page => {
        const [x, y] = await centre(page, 'pan-unmount');
        await page.evaluate(() => {
          window.__panId = null;
          document.querySelector('[data-testid="pan-unmount"]').addEventListener('pointerdown', e => { window.__panId = e.pointerId; });
        });
        await page.mouse.move(x, y);
        await page.mouse.down();
        await page.mouse.move(x + 60, y);
        await frame(page);
        await page.evaluate(mode => {
          if (mode === 'release') document.querySelector('[data-testid="pan-unmount"]').releasePointerCapture(window.__panId);
          else document.querySelector('[data-testid="pan-unmount-host"]').setPointerCapture(window.__panId);
        }, how);
        await page.mouse.move(x + 65, y);
        await page.mouse.up();
        await frame(page);
        return {
          connected: await page.evaluate(() => !!document.querySelector('[data-testid="pan-unmount"]')),
          trace: (await page.locator('[data-testid="pan-unmount-out"]').textContent()).trim(),
        };
      });
      expect(out, `${runtime} ${how}`).toEqual({ connected: false, trace: 'pan cancel' });
    }
  }, 30000);

  check(`chromium ${runtime}: pan retirement before lift cancels the surviving holder and retirement at lift preserves the up`, async () => {
    const observed = await withPage('chromium', runtime, {}, async page => {
      if (runtime === 'js') await page.waitForFunction(() => globalThis.exact?.presenceLive);
      const log = page.getByTestId('pan-out');
      const observed = [];
      for (const kind of ['plain', 'exit', 'lift']) {
        const [x, y] = await centre(page, `retire-${kind}`);
        const card = await page.getByTestId(`retire-${kind}`).elementHandle();
        await page.mouse.move(x, y);
        await page.mouse.down();
        await page.mouse.move(x + 24, y);
        await frame(page);
        const status = await card.evaluate(el => [el.isConnected, el.hasAttribute('data-exiting')]);
        const beforeLift = (await log.textContent()).trim();
        await page.mouse.up();
        observed.push({ status, beforeLift, afterLift: (await log.textContent()).trim() });
      }
      return observed;
    });
    expect(observed).toEqual([
      { status: [false, false], beforeLift: 'down pan cancel', afterLift: 'down pan cancel' },
      { status: [true, true], beforeLift: 'down pan cancel down pan cancel', afterLift: 'down pan cancel down pan cancel' },
      { status: [true, false], beforeLift: 'down pan cancel down pan cancel down pan', afterLift: 'down pan cancel down pan cancel down pan up' },
    ]);
  }, 30000);

  check(`chromium ${runtime}: a mouse click suppressed by a capture steal inside pan slop stays suppressed while a touch pan begins`, async () => {
    const trace = await withPage('chromium', runtime, { touch: true }, async page => {
      await page.getByTestId('pan-card').evaluate(el => {
        el.addEventListener('pointerdown', e => { window.__panId = e.pointerId; }, { once: true });
      });
      const [x, y] = await centre(page, 'pan-card');
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 2, y);
      await frame(page);
      await page.getByTestId('pan-steal').evaluate(el => el.setPointerCapture(window.__panId));
      // The mouse's next event delivers the capture loss, which ends the pan's contact and suppresses the mouse's click.
      await page.mouse.move(x + 3, y);
      await frame(page);
      // A finger pans the same node past its slop while the button still holds the mouse's capture.
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 2 });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 7 }] });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x + 60, y, id: 7 }] });
      await frame(page);
      await page.mouse.up();
      await frame(page);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await frame(page);
      return (await page.getByTestId('pan-out').textContent()).trim();
    });
    expect(trace.startsWith('card-down board-down card-cancel board-cancel card-down board-down pan'), trace).toBe(true);
    expect(trace).not.toContain('steal-press');
  }, 30000);

  check(`chromium ${runtime}: removing a capturing child keeps zero-button mouse moves off the old board and cancels on next press inside or outside root`, async () => {
    const out = await withPage('chromium', runtime, {}, async page => {
      await page.evaluate(() => {
        const card = document.querySelector('[data-testid="reuse-card"]');
        card.addEventListener('pointerdown', e => card.setPointerCapture(e.pointerId));
        card.addEventListener('gotpointercapture', () => card.remove());
      });
      const [cx, cy] = (await centre(page, 'reuse-card')).map(Math.round);
      const [ox, oy] = (await centre(page, 'reuse-other')).map(Math.round);
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: cx, y: cy, button: 'none', buttons: 0 });
      await Promise.all([
        cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: cx, y: cy, button: 'left', buttons: 1, clickCount: 1 }),
        cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: cx, y: cy, button: 'left', buttons: 0, clickCount: 1 }),
      ]);
      await frame(page);
      // Zero-button mouse move over an unrelated element must hover that element, not drag reuse-board.
      await page.mouse.move(ox, oy);
      await frame(page);
      const afterOtherHover = (await page.locator('[data-testid="reuse-out"]').textContent()).trim();
      // Hovering back over reuse-board (where reuse-btn shifted after reuse-card left) sends normal hover move without overwriting the stale held point.
      const [bx, by] = (await centre(page, 'reuse-btn')).map(Math.round);
      await page.mouse.move(bx, by);
      await frame(page);
      await page.mouse.down();
      await page.mouse.up();
      await frame(page);
      const afterInsideClick = (await page.locator('[data-testid="reuse-out"]').textContent()).trim();
      return { cx, bx, afterOtherHover, afterInsideClick };
    });
    expect(out.afterOtherHover).toBe(`0|1| move(0,${out.cx}) down`);
    expect(out.afterInsideClick).toBe(`1|1| move(0,${out.cx}) down move(0,${out.bx}) cancel(${out.cx}) down up`);

    // Clicking a button outside #exact-root after the detached-child lift must also cancel (never commit pointerup).
    const outside = await withPage('chromium', runtime, {}, async page => {
      const outsidePos = await page.evaluate(() => {
        const card = document.querySelector('[data-testid="reuse-card"]');
        card.addEventListener('pointerdown', e => card.setPointerCapture(e.pointerId));
        card.addEventListener('gotpointercapture', () => card.remove());
        const btn = document.createElement('button');
        btn.id = 'outside-btn';
        btn.textContent = 'Outside';
        btn.style.cssText = 'position:fixed;right:16px;bottom:16px;width:80px;height:36px';
        document.body.appendChild(btn);
        const r = btn.getBoundingClientRect();
        return [Math.round(r.x + r.width / 2), Math.round(r.y + r.height / 2)];
      });
      const [cx, cy] = (await centre(page, 'reuse-card')).map(Math.round);
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: cx, y: cy, button: 'none', buttons: 0 });
      await Promise.all([
        cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: cx, y: cy, button: 'left', buttons: 1, clickCount: 1 }),
        cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: cx, y: cy, button: 'left', buttons: 0, clickCount: 1 }),
      ]);
      await frame(page);
      await page.mouse.move(outsidePos[0], outsidePos[1]);
      await frame(page);
      const beforeClick = (await page.locator('[data-testid="reuse-out"]').textContent()).trim();
      await page.mouse.down();
      await page.mouse.up();
      await frame(page);
      const afterClick = (await page.locator('[data-testid="reuse-out"]').textContent()).trim();
      return { cx, beforeClick, afterClick };
    });
    expect(outside.beforeClick).toBe(`0|0| move(0,${outside.cx}) down`);
    expect(outside.afterClick).toBe(`0|0| move(0,${outside.cx}) down cancel(${outside.cx})`);
  }, 30000);
}

// Cases 1 and 2 on Firefox and WebKit where Playwright drives them (mouse with explicit child capture triggers
// `lostpointercapture` on removal/reorder identically to implicit touch capture).
for (const engine of ['firefox', 'webkit']) for (const runtime of ['js', 'wasm']) {
  const check = runtime === 'wasm' && !wasmDist ? need('fixture', 'name a wasm web build with EXACT_WEB_DIST') : engines[engine];
  check(`${engine} ${runtime}: cases 1 and 2 survive child removal and row reorder after lostpointercapture`, async () => {
    const out = await withPage(engine, runtime, {}, async page => {
      await page.evaluate(() => {
        window.__lost = [];
        document.addEventListener('lostpointercapture', e => {
          window.__lost.push(e.target === document ? 'document' : e.target?.dataset?.testid || e.target?.localName);
        }, true);
      });
      // Case 1: card captures pointer on down, board move removes card into done list.
      await page.evaluate(() => {
        document.querySelector('[data-testid="card"]').addEventListener('pointerdown', e => e.currentTarget.setPointerCapture(e.pointerId));
      });
      const [bx, by] = await centre(page, 'card');
      await page.mouse.move(bx, by);
      await page.mouse.down();
      await page.mouse.move(bx + 20, by);
      await frame(page);
      await page.mouse.move(bx + 170, by);
      await frame(page);
      const lost1BeforeLift = await page.evaluate(() => window.__lost.splice(0));
      const movedBeforeLift = await page.evaluate(() => [!!document.querySelector('[data-testid="card"]'), !!document.querySelector('[data-testid="card-done"]')]);
      await page.mouse.up();
      await frame(page);
      const boardText = await page.locator('[data-testid="b-out"]').textContent();

      // Case 2: row-c captures pointer on down, move reorders row-c to front (`["c", "a", "b"]`) on both JS and wasm.
      await page.evaluate(() => {
        window.__lost.length = 0;
        document.querySelector('[data-testid="row-c"]').addEventListener('pointerdown', e => e.currentTarget.setPointerCapture(e.pointerId));
      });
      const [rx, ry] = await centre(page, 'row-c');
      await page.mouse.move(rx, ry);
      await page.mouse.down();
      await page.mouse.move(rx + 10, ry - 10);
      await frame(page);
      await page.mouse.move(rx + 15, ry - 50);
      await frame(page);
      const lost2BeforeLift = await page.evaluate(() => window.__lost.splice(0));
      const orderBeforeLift = await page.evaluate(() => [...document.querySelectorAll('[data-testid="reorder-list"] [data-testid^="row-"]')].map(n => n.dataset.testid));
      await page.mouse.up();
      await frame(page);
      const rowText = await page.locator('[data-testid="r-out"]').textContent();
      return { lost1BeforeLift, movedBeforeLift, boardText, lost2BeforeLift, orderBeforeLift, rowText };
    });
    expect(out.movedBeforeLift).toEqual([false, true]);
    expect(out.lost1BeforeLift.length).toBeGreaterThan(0);
    const [bCounts, bTrace] = out.boardText.split('|');
    const [bDowns, bMoves, bUps, bCancels] = bCounts.split(' ').map(Number);
    expect([bDowns, bUps, bCancels]).toEqual([1, 1, 0]);
    expect(bMoves).toBeGreaterThanOrEqual(2);
    expect(bTrace.trim().split(' ').at(-1)).toBe('up');
    expect(bTrace).not.toContain('cancel');

    expect(out.orderBeforeLift).toEqual(['row-c', 'row-a', 'row-b']);
    expect(out.lost2BeforeLift).toContain('row-c');
    const [rCounts, rTrace] = out.rowText.split('|');
    const [rDowns, rMoves, rUps, rCancels] = rCounts.split(' ').map(Number);
    expect([rDowns, rUps, rCancels]).toEqual([1, 1, 0]);
    expect(rMoves).toBeGreaterThanOrEqual(2);
    expect(rTrace.trim().split(' ').at(-1)).toBe('up:c');
    expect(rTrace).not.toContain('cancel');
  }, 30000);
}

// Plain-HTML oracle (no Exact): record where each engine sends lostpointercapture and pointerup for cases 1 and 2.
engines.chromium('oracle (plain HTML, chromium touch): lostpointercapture is followed by document pointerup for cases 1 and 2', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage({ viewport: { width: 640, height: 700 }, hasTouch: true });
    await page.goto(oracleServer.url.href);
    await page.waitForFunction(() => window.ready);
    const box = id => page.evaluate(s => { const r = document.getElementById(s).getBoundingClientRect(); return [r.x + 20, r.y + 20]; }, id);

    // Case 1: remove pressed card during touchmove.
    const c1 = await box('card');
    await touchDrag(page, [c1, [c1[0] + 20, c1[1]], [c1[0] + 100, c1[1]]], 1);
    const ev1 = await page.evaluate(() => window.events.splice(0));
    const lost1 = ev1.find(e => e[1] === 'lostpointercapture');
    const up1 = ev1.find(e => e[1] === 'pointerup');
    expect(lost1).toEqual(['doc', 'lostpointercapture', 'document', 'touch']);
    expect(up1?.[1]).toBe('pointerup');
    expect(ev1.indexOf(lost1)).toBeLessThan(ev1.indexOf(up1));

    // Case 2: reorder pressed row during touchmove.
    const c2 = await box('row-a');
    await touchDrag(page, [c2, [c2[0] + 20, c2[1] + 10], [c2[0] + 40, c2[1] + 50]], 2);
    const ev2 = await page.evaluate(() => window.events.splice(0));
    const lost2 = ev2.find(e => e[1] === 'lostpointercapture');
    const up2 = ev2.find(e => e[1] === 'pointerup');
    expect(lost2).toEqual(['doc', 'lostpointercapture', 'row-a', 'touch']);
    expect(up2?.[1]).toBe('pointerup');
    expect(ev2.indexOf(lost2)).toBeLessThan(ev2.indexOf(up2));
  } finally { await browser.close(); }
}, 30000);
