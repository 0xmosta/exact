// @ref LLP 1051.000 D1 — `scrollMetrics(id)` answers in actions for any mounted, visible scrollport on the web.
import { expect } from 'bun:test';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { extname, resolve } from 'node:path';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { engineTests } from '../../scripts/coverage.mjs';
import { webCompiler } from './module.mjs';

const ROOT = resolve(import.meta.dir, '../..');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm' };
const engineTest = await engineTests(['chromium', 'firefox']);

const APP = `component App
  state feed: number[] = []
  state resizedFeed: number[] = []
  state list: number[] = []
  state fit: number[] = []
  state autoBox: number[] = []
  state hiddenOverflow: number[] = []
  state blockRow: number[] = []
  state svgHitWidth = 0
  state vlist: number[] = []
  state field: number[] = []
  state mdField: number[] = []
  state inputField: number[] = []
  state numberField: number[] = []
  state multiSel: number[] = []
  state multiSelEvent: number[] = []
  state multiSelInside: number[] = []
  state multiSelClip: number[] = []
  state multiSelClipEvent: number[] = []
  state multiSelClipInside: number[] = []
  state inputEvent: number[] = []
  state feedEvent: number[] = []
  state feedInside: number[] = []
  state vlistEvent: number[] = []
  state vlistInside: number[] = []
  state dialogFeed: number[] = []
  state nones: bool[] = []
  action onFeedResize(w: number, h: number)
    resizedFeed = match scrollMetrics("feed") { case some(m) => [m.scrollTop, m.scrollHeight, m.clientHeight], case none => [] }
  action openDialog
    showModal("dlg")
  action read
    feed = match scrollMetrics("feed") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    list = match scrollMetrics("plain-list") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    fit = match scrollMetrics("fit") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    autoBox = match scrollMetrics("auto-box") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    hiddenOverflow = match scrollMetrics("hidden-overflow") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    blockRow = match scrollMetrics("block-tr") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    svgHitWidth = match elementFromPoint(510, 20) { case some(id) => frame(id).width, case none => 0 }
    vlist = match scrollMetrics("vlist") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    field = match scrollMetrics("editor") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    mdField = match scrollMetrics("md-editor") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    inputField = match scrollMetrics("single-input") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    numberField = match scrollMetrics("num-input") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    multiSel = match scrollMetrics("multi-sel") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    multiSelClip = match scrollMetrics("multi-sel-clip") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    dialogFeed = match scrollMetrics("dlg-feed") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    nones = [
      match scrollMetrics("missing") { case some(m) => false, case none => true },
      match scrollMetrics("disp-none") { case some(m) => false, case none => true },
      match scrollMetrics("vis-hidden") { case some(m) => false, case none => true },
      match scrollMetrics("closed-pop-feed") { case some(m) => false, case none => true },
      match scrollMetrics("plain-col") { case some(m) => false, case none => true },
      match scrollMetrics("clipped") { case some(m) => false, case none => true },
      match scrollMetrics("checkbox") { case some(m) => false, case none => true },
      match scrollMetrics("date-input") { case some(m) => false, case none => true },
      match scrollMetrics("label") { case some(m) => false, case none => true },
      match scrollMetrics("inline-span") { case some(m) => false, case none => true },
      match scrollMetrics("icon") { case some(m) => false, case none => true },
      match scrollMetrics("rule") { case some(m) => false, case none => true },
      match scrollMetrics("picture-auto") { case some(m) => false, case none => true },
      match scrollMetrics("picture-hidden") { case some(m) => false, case none => true },
      match scrollMetrics("progress-det") { case some(m) => false, case none => true },
      match scrollMetrics("progress-indet") { case some(m) => false, case none => true },
      match scrollMetrics("sel") { case some(m) => false, case none => true },
      match scrollMetrics("canvas-auto") { case some(m) => false, case none => true },
      match scrollMetrics("canvas-hud") { case some(m) => false, case none => true },
      match scrollMetrics("native-btn") { case some(m) => false, case none => true },
      match scrollMetrics("table-auto") { case some(m) => false, case none => true },
      match scrollMetrics("hidden-table") { case some(m) => false, case none => true },
      match scrollMetrics("mixed-table") { case some(m) => false, case none => true },
      match scrollMetrics("inline-table") { case some(m) => false, case none => true },
      match scrollMetrics("inline-table-auto") { case some(m) => false, case none => true },
      match scrollMetrics("table-head") { case some(m) => false, case none => true },
      match scrollMetrics("table-body") { case some(m) => false, case none => true },
      match scrollMetrics("table-foot") { case some(m) => false, case none => true },
      match scrollMetrics("table-row") { case some(m) => false, case none => true },
      match scrollMetrics("table-cell-auto") { case some(m) => false, case none => true },
      match scrollMetrics("table-cell-hidden") { case some(m) => false, case none => true },
      match scrollMetrics("table-header-auto") { case some(m) => false, case none => true }
    ]
  action onFeedScroll(x: number, y: number, e: ScrollEvent)
    feedEvent = [e.scrollLeft, e.scrollTop, e.scrollWidth, e.scrollHeight, e.clientWidth, e.clientHeight]
    feedInside = match scrollMetrics("feed") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  action onVlistScroll(x: number, y: number, e: ScrollEvent)
    vlistEvent = [e.scrollLeft, e.scrollTop, e.scrollWidth, e.scrollHeight, e.clientWidth, e.clientHeight]
    vlistInside = match scrollMetrics("vlist") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  action onInputScroll(x: number, y: number, e: ScrollEvent)
    inputEvent = [e.scrollLeft, e.scrollTop, e.scrollWidth, e.scrollHeight, e.clientWidth, e.clientHeight]
  action onMultiSelScroll(x: number, y: number, e: ScrollEvent)
    multiSelEvent = [e.scrollLeft, e.scrollTop, e.scrollWidth, e.scrollHeight, e.clientWidth, e.clientHeight]
    multiSelInside = match scrollMetrics("multi-sel") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  action onMultiSelClipScroll(x: number, y: number, e: ScrollEvent)
    multiSelClipEvent = [e.scrollLeft, e.scrollTop, e.scrollWidth, e.scrollHeight, e.clientWidth, e.clientHeight]
    multiSelClipInside = match scrollMetrics("multi-sel-clip") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  view
    column
      button "Read" testId="read" press=read
      button "Open dialog" testId="open-dlg" press=openDialog
      svg position="fixed" left=500 top=10 width=150 height=40
        rect id="tile" testId="tile" x=0 y=0 width=150 height=40 fill="#336699"
      scroll id="feed" testId="feed" width=200 height=100 scroll=onFeedScroll resize=onFeedResize
        box width=200 height=600
      list id="plain-list" testId="plain-list" width=200 height=80
        box width=200 height=300
      scroll id="fit" testId="fit" width=200 height=100
        box width=200 height=40
      column id="auto-box" width=200 height=60 overflow-y="auto"
        box width=200 height=200 flex-shrink=0
      list id="vlist" testId="vlist" virtualized=true width=200 height=120 estimated-item-height=40 scroll=onVlistScroll
        for n in range(4000) key=\`r\${n}\`
          box height=40
            text \`Row \${n}\`
      textarea id="editor" value="${'M'.repeat(83)}" white-space="pre" width=200 height=60 appearance="none" font-size=14 font-family="monospace"
      textarea id="md-editor" markup="markdown" value="${'line\\n'.repeat(12)}" width=200 height=60
      scroll id="disp-none" display="none" width=200 height=100
        box height=300
      scroll id="vis-hidden" visibility="hidden" width=200 height=100
        box height=300
      column popover="auto"
        scroll id="closed-pop-feed" width=200 height=100
          box height=300
      dialog id="dlg"
        column
          button "Read modal" testId="read-dlg" press=read
          scroll id="dlg-feed" width=200 height=100
            box width=200 height=300
      column id="plain-col" width=200 height=100
        box height=300 flex-shrink=0
      column id="hidden-overflow" width=200 height=80 overflow="hidden"
        box height=300 flex-shrink=0
      column id="clipped" width=200 height=100 overflow="clip"
        box height=300
      input id="single-input" value="${'M'.repeat(83)}" width=200 height=30 scroll=onInputScroll
      input id="num-input" type="number" value="12345678901234567890" width=80 height=30
      input id="checkbox" type="checkbox" overflow="auto"
      input id="date-input" type="date" overflow="auto"
      text "Label" id="label"
      text
        text "Inline" id="inline-span" overflow="auto"
      svg id="icon" width=24 height=24 overflow="auto"
      hr id="rule" overflow="auto"
      image id="picture-auto" width=100 height=100 overflow="auto"
      image id="picture-hidden" width=100 height=100 overflow="hidden"
      progress id="progress-det" value=0.5 max=1 width=120 height=16 overflow="auto"
      progress id="progress-indet" aria-label="Loading" width=120 height=16 overflow="auto"
      select id="sel" value="a" width=120 height=36 overflow="auto"
        option "Alpha" value="a"
        option "Beta" value="b"
      select id="multi-sel" multiple=true width=120 height=60 scroll=onMultiSelScroll
        for n in range(30) key=\`mo\${n}\`
          option \`Option \${n}\` value=\`mo\${n}\`
      select id="multi-sel-clip" multiple=true width=120 height=60 overflow="clip" scroll=onMultiSelClipScroll
        for n in range(30) key=\`mc\${n}\`
          option \`Option \${n}\` value=\`mc\${n}\`
      canvas id="canvas-auto" width=100 height=50 overflow="auto"
      canvas id="canvas-hud" width=100 height=50 overflow="auto"
        box height=200
      button "Save" id="native-btn" buttonStyle="bordered"
      table id="table-auto" overflow="auto"
        thead id="table-head" overflow="auto"
          tr
            th id="table-header-auto" max-width=60 overflow="auto"
              box width=200 height=20
        tbody id="table-body" overflow="auto"
          tr id="table-row" overflow="auto"
            td id="table-cell-auto" max-width=60 overflow="auto"
              box width=200 height=20
          tr id="block-tr" display="block" width=120 height=50 overflow="auto"
            td display="block" height=120 padding=0
              text "Block row"
        tfoot id="table-foot" overflow="auto"
          tr
            td
              text "F"
      table id="hidden-table" position="relative" width=60 height=40 overflow="hidden"
        tbody
          tr
            td id="table-cell-hidden" max-width=60 overflow="hidden"
              box width=200 height=200
      table id="mixed-table" position="relative" width=60 height=40 overflow-x="hidden" overflow-y="auto"
        tbody
          tr
            td
              box width=200 height=200
      box
        table id="inline-table" position="relative" width=60 height=40 overflow="hidden"
          tbody
            tr
              td
                box width=200 height=200
        table id="inline-table-auto" position="relative" width=60 height=40 overflow="auto"
          tbody
            tr
              td
                box width=200 height=200
`;

const DOC_APP = `component App
  state z = 1
  state got: number[] = []
  state fromEvent: number[] = []
  state insideEvent: number[] = []
  state zoomSeen = 0
  action read
    got = match scrollMetrics("doc") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  action zoomIn
    z = 2
  action onScroll(x: number, y: number, e: ScrollEvent)
    fromEvent = [e.scrollLeft, e.scrollTop, e.scrollWidth, e.scrollHeight, e.clientWidth, e.clientHeight]
    insideEvent = match scrollMetrics("doc") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
    zoomSeen = e.scrollZoom
  view
    column height="100%"
      button "Read" testId="read" press=read
      button "Zoom" testId="zoom" press=zoomIn
      scroll id="doc" testId="doc" document=true flex=1 min-height=0 -exact-max-zoom=3 scrollZoom=z scroll=onScroll
        box height=2000
`;

const ROUTE_TEXTAREA_APP = `routes nav
  home "/"

component App
  state got: number[] = []
  action follow(url: string)
    nav = go(nav, url)
  action read
    got = match scrollMetrics("editor") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  view
    main navigationKey=\`\${top(nav).id}\` navigate=follow width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0 display="flex" flex-direction="column"
          header
            text "Editor" role="heading" aria-level=1
            button "Read" testId="read" press=read
          textarea id="editor" testId="editor" value="${'line\\n'.repeat(120)}" flex=1 min-height=0 width="100%" box-sizing="border-box"
`;

const ROUTE_TABLE_CELL_APP = `routes nav
  home "/"
    feed "/feed"

component App
  state cellGot: number[] = []
  state feedGot: number[] = []
  action follow(url: string)
    nav = go(nav, url)
  action openFeed
    nav = push(nav, path("feed"))
  action readCell
    cellGot = match scrollMetrics("cell") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  action readFeed
    feedGot = match scrollMetrics("route-feed") { case some(m) => [m.scrollLeft, m.scrollTop, m.scrollWidth, m.scrollHeight, m.clientWidth, m.clientHeight], case none => [] }
  view
    main navigationKey=\`\${top(nav).id}\` navigate=follow width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0 display="flex" flex-direction="column"
          header
            text e.name role="heading" aria-level=1
            if e.name == "home"
              button "Read" testId="read-cell" press=readCell
              button "Feed" testId="open-feed" press=openFeed
            else
              button "Read" testId="read-feed" press=readFeed
          if e.name == "home"
            table flex=1 min-height=0 width="100%" height="100%" border-spacing=0
              tbody
                tr
                  td id="cell" testId="cell" overflow="auto" padding=0
                    box height=100
          else
            scroll id="route-feed" testId="route-feed" flex=1 min-height=0
              box height=1500
`;

async function buildAndServe(source, prefix) {
  mkdirSync(resolve(ROOT, 'target'), { recursive: true });
  const dir = mkdtempSync(resolve(ROOT, `target/${prefix}-`));
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: prefix, app: { id: `test.${prefix}`, name: prefix }, host: { web: {} } }));
  writeFileSync(resolve(dir, 'app.contract'), source);
  const dist = resolve(dir, 'dist');
  const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', prefix, '--out', dist, '--render', 'none'], {
    cwd: ROOT, env: { ...process.env, EXACT_APP_DIR: dir }, stdout: 'pipe', stderr: 'pipe',
  });
  const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
  if (status !== 0) {
    rmSync(dir, { recursive: true, force: true });
    throw new Error(stdout + stderr);
  }
  const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(req) {
    let path = new URL(req.url).pathname;
    if (path.endsWith('/')) path += 'index.html';
    const file = resolve(dist, '.' + path);
    return existsSync(file)
      ? new Response(Bun.file(file), { headers: { 'content-type': TYPES[extname(path)] ?? 'application/octet-stream', 'cache-control': 'no-store' } })
      : new Response('Not found', { status: 404 });
  } });
  return { dir, server };
}

const settle = page => page.evaluate(() => globalThis.exact.agentSettled({ op: 'clock', settle: true }));
const state = page => page.evaluate(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots);

engineTest.chromium('scrollMetrics answers for scrollports, virtualized lists and document scrollers on Chromium', async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const a = await buildAndServe(APP, 'scroll-metrics-js');
  let browser, b;
  try {
    browser = await suiteBrowser('chromium');
    const page = await browser.newPage({ viewport: { width: 800, height: 800 } });
    await page.goto(`${a.server.url.href}?agent=1`);
    await page.waitForFunction(() => typeof globalThis.exact?.agentSettled === 'function');
    await page.waitForFunction(() => document.getElementById('md-editor')?.exactMarkup != null);
    await settle(page);

    const mountedRows = () => page.evaluate(() => document.querySelectorAll('#vlist [data-listitemkey]').length);
    const beforeRows = await mountedRows();
    expect(beforeRows).toBeGreaterThan(0);
    expect(beforeRows).toBeLessThan(200);

    // `frame(elementFromPoint(x, y))` over an SVG shape with a literal `id` keeps the shape's width.
    const tileDomId = await page.evaluate(() => document.querySelector('[data-testid="tile"]').id);
    expect(tileDomId).not.toBe('tile');
    const inlineTableDisplays = await page.evaluate(() => {
      for (const id of ['inline-table', 'inline-table-auto']) document.getElementById(id).style.display = 'inline-table';
      return ['inline-table', 'inline-table-auto'].map(id => getComputedStyle(document.getElementById(id)).display);
    });
    expect(inlineTableDisplays).toEqual(['inline-table', 'inline-table']);

    // (1), (3), (4), (5), (7): read before the first scroll, with dialog still closed.
    await page.getByTestId('read').click();
    await settle(page);
    expect(await mountedRows()).toBe(beforeRows);
    const slots = await state(page);
    expect(slots.resizedFeed).toEqual([0, 600, 100]);
    expect(slots.feed).toEqual([0, 0, 200, 600, 200, 100]);
    expect(slots.list).toEqual([0, 0, 200, 300, 200, 80]);
    expect(slots.fit).toEqual([0, 0, 200, 100, 200, 100]);
    expect(slots.autoBox).toEqual([0, 0, 200, 200, 200, 60]);
    expect(slots.hiddenOverflow).toEqual([0, 0, 200, 300, 200, 80]);
    expect(slots.blockRow).toEqual([0, 0, 120, 120, 120, 50]);
    expect(slots.svgHitWidth).toBe(150);
    expect(slots.dialogFeed).toEqual([]);
    expect(slots.inputField[0]).toBe(0);
    expect(slots.inputField[2]).toBeGreaterThan(slots.inputField[4]);
    expect(slots.numberField[0]).toBe(0);
    expect(slots.numberField[2]).toBeGreaterThan(slots.numberField[4]);
    expect(slots.multiSel[0]).toBe(0);
    expect(slots.multiSel[1]).toBe(0);
    expect(slots.multiSel[5]).toBeGreaterThan(0);
    expect(slots.multiSel[3]).toBeGreaterThan(slots.multiSel[5]);
    expect(slots.multiSelClip).toEqual([]);
    expect(slots.vlist[0]).toBe(0);
    expect(slots.vlist[1]).toBe(0);
    expect(slots.vlist[5]).toBe(120);
    expect(Math.abs(slots.vlist[3] - 4000 * 40)).toBeLessThan(100);
    expect(slots.field[0]).toBe(0);
    expect(slots.field[2]).toBeGreaterThan(slots.field[4]);
    expect(slots.mdField[5]).toBeGreaterThan(0);
    expect(slots.mdField[3]).toBeGreaterThan(slots.mdField[5]);
    expect(slots.nones).toEqual(Array(32).fill(true));

    // (2): after scrolling `feed`, `hidden-overflow`, `block-tr`, `single-input`, `multi-sel`, and `multi-sel-clip`.
    const clipTopAfter = await page.evaluate(() => {
      document.getElementById('feed').scrollTop = 140;
      document.getElementById('hidden-overflow').scrollTop = 50;
      document.getElementById('block-tr').scrollTop = 45;
      document.getElementById('single-input').scrollLeft = 50;
      document.getElementById('multi-sel').scrollTop = 100;
      const clipSel = document.getElementById('multi-sel-clip');
      clipSel.scrollTop = 20;
      return clipSel.scrollTop;
    });
    expect(clipTopAfter).toBe(0);
    await page.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.feedEvent[1] === 140);
    await page.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.inputEvent[0] === 50);
    await page.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.multiSelEvent[1] === 100);
    await page.getByTestId('read').click();
    await settle(page);
    const scrolled = await state(page);
    expect(scrolled.feedEvent).toEqual([0, 140, 200, 600, 200, 100]);
    expect(scrolled.feedInside).toEqual(scrolled.feedEvent);
    expect(scrolled.feed).toEqual(scrolled.feedEvent);
    expect(scrolled.hiddenOverflow).toEqual([0, 50, 200, 300, 200, 80]);
    expect(scrolled.blockRow).toEqual([0, 45, 120, 120, 120, 50]);
    expect(scrolled.inputField).toEqual(scrolled.inputEvent);
    expect(scrolled.multiSelEvent[1]).toBe(100);
    expect(scrolled.multiSelEvent[3]).toBeGreaterThan(scrolled.multiSelEvent[5]);
    expect(scrolled.multiSelInside).toEqual(scrolled.multiSelEvent);
    expect(scrolled.multiSel).toEqual(scrolled.multiSelEvent);
    expect(scrolled.multiSelClipEvent).toEqual([]);
    expect(scrolled.multiSelClip).toEqual([]);

    // (2) + (4): after scrolling `vlist`, scrollMetrics matches the scroll= event and mounts no extra rows.
    await page.evaluate(() => { document.getElementById('vlist').scrollTop = 500; });
    await page.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.vlistEvent[1] === 500);
    await settle(page);
    const beforeSecondRead = await mountedRows();
    await page.getByTestId('read').click();
    await settle(page);
    expect(await mountedRows()).toBe(beforeSecondRead);
    const vScrolled = await state(page);
    expect(vScrolled.vlistEvent[1]).toBe(500);
    expect(vScrolled.vlistInside).toEqual(vScrolled.vlistEvent);
    expect(vScrolled.vlist).toEqual(vScrolled.vlistEvent);

    // A scroller inside an open modal dialog reports its metrics.
    await page.getByTestId('open-dlg').click();
    await settle(page);
    await page.getByTestId('read-dlg').click();
    await settle(page);
    expect((await state(page)).dialogFeed).toEqual([0, 0, 200, 300, 200, 100]);
    await page.close();

    // Document-scrolled container (`scroll document=true`) matches `scroll=` on `document.scrollingElement`.
    b = await buildAndServe(DOC_APP, 'scroll-metrics-doc-js');
    const docPage = await browser.newPage({ viewport: { width: 600, height: 400 } });
    await docPage.goto(`${b.server.url.href}?agent=1`);
    await docPage.waitForFunction(() => typeof globalThis.exact?.agentSettled === 'function');
    await settle(docPage);
    await docPage.getByTestId('read').click();
    await settle(docPage);
    const docBefore = (await state(docPage)).got;
    expect(docBefore[0]).toBe(0);
    expect(docBefore[1]).toBe(0);
    expect(docBefore[5]).toBe(400);
    expect(docBefore[3]).toBeGreaterThan(1900);
    await docPage.evaluate(() => window.scrollTo(0, 220));
    await docPage.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.fromEvent[1] === 220);
    await docPage.getByTestId('read').evaluate(button => button.click());
    await settle(docPage);
    const docAfter = await state(docPage);
    expect(docAfter.fromEvent[1]).toBe(220);
    expect(docAfter.insideEvent).toEqual(docAfter.fromEvent);
    expect(docAfter.got).toEqual(docAfter.fromEvent);
    // Zoom-generated scroll events on `scroll document=true` report the document port too.
    await docPage.getByTestId('zoom').evaluate(button => button.click());
    await docPage.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.zoomSeen === 2);
    await settle(docPage);
    await docPage.getByTestId('read').evaluate(button => button.click());
    await settle(docPage);
    const docZoomed = await state(docPage);
    expect(docZoomed.fromEvent[5]).toBe(400);
    expect(docZoomed.insideEvent).toEqual(docZoomed.fromEvent);
    expect(docZoomed.got).toEqual(docZoomed.fromEvent);
    await docPage.close();
  } finally {
    await browser?.close();
    a.server.stop(true);
    rmSync(a.dir, { recursive: true, force: true });
    if (b) {
      b.server.stop(true);
      rmSync(b.dir, { recursive: true, force: true });
    }
  }
}, 180_000);

engineTest.chromium('scrollMetrics reads a route-filling promoted textarea from its own box, not the document port', async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const app = await buildAndServe(ROUTE_TEXTAREA_APP, 'scroll-metrics-route-textarea');
  let browser;
  try {
    browser = await suiteBrowser('chromium');
    const page = await browser.newPage({ viewport: { width: 390, height: 600 } });
    await page.goto(`${app.server.url.href}?agent=1`);
    await page.waitForFunction(() => typeof globalThis.exact?.agentSettled === 'function');
    await page.waitForFunction(() =>
      document.documentElement.getAttribute('data-scrolldocument') === 'route'
      && document.getElementById('editor')?.hasAttribute('data-exact-page-scroller'));
    await settle(page);

    const expected = await page.evaluate(() => {
      const el = document.getElementById('editor');
      el.scrollTop = 95;
      return [el.scrollLeft, el.scrollTop, el.scrollWidth, el.scrollHeight, el.clientWidth, el.clientHeight];
    });
    expect(expected[1]).toBe(95);
    expect(expected[3]).toBeGreaterThan(expected[5]);

    await page.getByTestId('read').click();
    await settle(page);
    const got = (await state(page)).got;
    expect(got).toEqual(expected);
    expect(got).not.toEqual([0, 0, 390, 600, 390, 600]);
    await page.close();
  } finally {
    await browser?.close();
    app.server.stop(true);
    rmSync(app.dir, { recursive: true, force: true });
  }
}, 180_000);

engineTest.chromium('scrollMetrics returns none for a route-filling promoted table-cell while answering for a promoted scroll', async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const app = await buildAndServe(ROUTE_TABLE_CELL_APP, 'scroll-metrics-route-cell');
  let browser;
  try {
    browser = await suiteBrowser('chromium');
    const page = await browser.newPage({ viewport: { width: 390, height: 600 } });
    await page.goto(`${app.server.url.href}?agent=1`);
    await page.waitForFunction(() => typeof globalThis.exact?.agentSettled === 'function');
    await page.waitForFunction(() =>
      document.documentElement.getAttribute('data-scrolldocument') === 'route'
      && document.getElementById('cell')?.hasAttribute('data-exact-page-scroller'), null, { timeout: 5000 });
    await settle(page);

    expect(await page.evaluate(() => getComputedStyle(document.getElementById('cell')).display)).toBe('table-cell');
    await page.getByTestId('read-cell').click();
    await settle(page);
    expect((await state(page)).cellGot).toEqual([]);

    // A promoted `scroll` on the next route still answers with the document port.
    await page.getByTestId('open-feed').click();
    await page.waitForFunction(() =>
      document.documentElement.getAttribute('data-scrolldocument') === 'route'
      && document.getElementById('route-feed')?.hasAttribute('data-exact-page-scroller'));
    await settle(page);
    await page.evaluate(() => window.scrollTo(0, 120));
    await page.getByTestId('read-feed').evaluate(button => button.click());
    await settle(page);
    const docMetrics = await page.evaluate(() => {
      const p = document.scrollingElement;
      return [p.scrollLeft, p.scrollTop, p.scrollWidth, p.scrollHeight, p.clientWidth, p.clientHeight];
    });
    expect(docMetrics[1]).toBe(120);
    expect(docMetrics[5]).toBe(600);
    expect((await state(page)).feedGot).toEqual(docMetrics);
    await page.close();
  } finally {
    await browser?.close();
    app.server.stop(true);
    rmSync(app.dir, { recursive: true, force: true });
  }
}, 180_000);

engineTest.firefox('scrollMetrics follows Firefox native listbox scroll behavior before and after scrolling', async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const a = await buildAndServe(APP, 'scroll-metrics-ff');
  let browser;
  try {
    browser = await suiteBrowser('firefox');
    const page = await browser.newPage({ viewport: { width: 800, height: 800 } });
    await page.goto(`${a.server.url.href}?agent=1`);
    await page.waitForFunction(() => typeof globalThis.exact?.agentSettled === 'function');
    await settle(page);

    // Before scrolling: Firefox's native listbox scrolls under `overflow="clip"`, while tables and table cells answer `none`.
    const inlineTableDisplays = await page.evaluate(() => {
      for (const id of ['inline-table', 'inline-table-auto']) document.getElementById(id).style.display = 'inline-table';
      return ['inline-table', 'inline-table-auto'].map(id => getComputedStyle(document.getElementById(id)).display);
    });
    expect(inlineTableDisplays).toEqual(['inline-table', 'inline-table']);
    await page.getByTestId('read').click();
    await settle(page);
    const before = await state(page);
    expect(before.svgHitWidth).toBe(150);
    expect(before.multiSelClip[0]).toBe(0);
    expect(before.multiSelClip[1]).toBe(0);
    expect(before.multiSelClip[5]).toBeGreaterThan(0);
    expect(before.multiSelClip[3]).toBeGreaterThan(before.multiSelClip[5]);
    expect(before.multiSel[0]).toBe(0);
    expect(before.multiSel[1]).toBe(0);
    expect(before.multiSel[3]).toBeGreaterThan(before.multiSel[5]);
    expect(before.nones).toEqual(Array(32).fill(true));

    // After scrolling: `scrollMetrics` matches the `scroll=` event both inside the event and in a later read.
    await page.evaluate(() => {
      document.getElementById('multi-sel').scrollTop = 100;
      document.getElementById('multi-sel-clip').scrollTop = 20;
    });
    await page.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.multiSelEvent[1] === 100);
    await page.waitForFunction(async () => (await globalThis.exact.agentSettled({ op: 'state' })).slots.multiSelClipEvent[1] === 20);
    await page.getByTestId('read').click();
    await settle(page);
    const after = await state(page);
    expect(after.multiSelEvent[1]).toBe(100);
    expect(after.multiSelInside).toEqual(after.multiSelEvent);
    expect(after.multiSel).toEqual(after.multiSelEvent);
    expect(after.multiSelClipEvent[1]).toBe(20);
    expect(after.multiSelClipEvent[3]).toBeGreaterThan(after.multiSelClipEvent[5]);
    expect(after.multiSelClipInside).toEqual(after.multiSelClipEvent);
    expect(after.multiSelClip).toEqual(after.multiSelClipEvent);
    await page.close();
  } finally {
    await browser?.close();
    a.server.stop(true);
    rmSync(a.dir, { recursive: true, force: true });
  }
}, 180_000);
