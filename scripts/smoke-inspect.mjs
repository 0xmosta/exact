// The smoke's web builds and inspection steps (`smoke.mjs` imports them as it does
// `smoke-duo.mjs`): 2b, `layout <node>` (LLP 1035.002 D1); 2c, `state`'s
// host sections (D2, D3); 7a, `layout agree` (LLP 1080.001 D5) at the drive's
// settled points; and the pooling drive on Carousel's virtualized feed.
import { render } from './agent-inspect.mjs';
import { macAppGroup, macSandboxed } from './agent-build.mjs';
import { driveStore, pollUntil, removeDriveStore } from './agent-launch.mjs';
import { cleanRemoteStore } from './agent-secrets.mjs';
import { storeBase } from './agent-test.mjs';
import { spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { createServer } from 'node:http';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { HOST_DEV, resolveApp } from './app.mjs';

const byTestId = (t, id) => t.nodes.find((n) => n.props.testId === id);
const box = (l, id) => l.nodes.find((n) => n.testId === id);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** The app drive's scratch store: `open`'s `options` for it, and `remove`, which deletes it after the close, given
 * the session when one opened. Every app gets one, because a host refuses a drive's storage without it and the smoke
 * fails on the refusal's journal line. On the web, macOS and Linux each run names its own, so two smokes of one app
 * on a machine share nothing. An iOS device runs one drive at a time, and the driver cannot delete a phone's store:
 * there the name is fixed and the store emptied at launch, as `runTests` names its own, so runs cannot pile up. */
export function appDriveStore(app, host, env = process.env) {
  const name = `smoke-${randomUUID()}`;
  if (host === 'web') return { options: { storage: name, env: { EXACT_AGENT_EPHEMERAL_PORT: '1' } }, remove: async () => {
    const store = driveStore(app, name, env);
    if (!await removeDriveStore(store, name)) console.error(`kept ${store.profile}: its Chrome did not confirm its exit`);
  } };
  const base = storeBase(app.id, host, env, env.HOME || homedir(), host === 'macos' && macSandboxed(app), host === 'macos' ? macAppGroup(app) : null);
  if (base) return { options: { storage: name }, remove: async () => rmSync(resolve(base, name), { recursive: true, force: true }) };
  return { options: { storage: 'smoke', env: { EXACT_AGENT_STORAGE_FRESH: '1' } }, remove: async (s) => cleanRemoteStore({ host, appId: app.id, store: 'smoke', udid: s?.carrier?.udid }) };
}

export function webSmokeBuild(app, appOnly) {
  const root = resolve(import.meta.dir, '..'), dir = mkdtempSync(resolve(tmpdir(), 'exact-smoke-web-'));
  process.on('exit', () => rmSync(dir, { recursive: true, force: true }));
  const build = (selected, dist, flags = [], env = {}) => {
    const result = spawnSync(process.execPath, [resolve(root, 'host/web/build.mjs'), selected.crate('web'), ...flags], {
      cwd: root, stdio: 'inherit', env: { ...process.env, EXACT_APP_DIR: selected.dir, EXACT_WEB_DIST: dist, ...env },
    });
    if (result.status !== 0) process.exit(result.status ?? 1);
  };
  const selectedWebDist = resolve(dir, 'dist');
  build(app, selectedWebDist);
  if (appOnly) return { selectedWebDist, fixtureWebDist: null, fixtureOptions: null };
  // Generic plans need neither the selected app's module nor its source declarations.
  // Orientation Fixture has an empty data source and no replaceable module.
  const fixtureApp = resolveApp(resolve(root, 'apps/orientation-fixture'));
  const fixtureAppDist = resolve(dir, 'fixture-app');
  const fixtureWebDist = resolve(dir, 'fixtures');
  build(fixtureApp, fixtureAppDist);
  build(fixtureApp, fixtureWebDist, ['--wasm'], { EXACT_WEB_LINK: 'all' });
  return { selectedWebDist, fixtureWebDist, fixtureOptions: { app: fixtureApp.dir, webDist: fixtureAppDist } };
}

export function webSmokeSweep(fixtureWebDist) {
  // The JS fixtures choose Caltrain explicitly, even when the smoke's app came from the environment.
  return spawnSync('cargo', ['test', '-p', 'exact-web', '--test', 'it', 'navigation::', '--', '--ignored', '--nocapture'], {
    cwd: resolve(import.meta.dir, '..'), stdio: 'inherit', env: { ...process.env, EXACT_APP_DIR: '', EXACT_ROUTER_DIST: fixtureWebDist },
  });
}

export function isDeckURL(source, base) {
  // Native trees keep the authored path; web trees expose src under the page's base.
  if (base === null) return source === '/deck/index.html';
  if (typeof source !== 'string' || !source) return false;
  try {
    return new URL(source, base).href === new URL('deck/index.html', base).href;
  } catch {
    return false;
  }
}

export async function formControlsSmoke({ host, open, check }) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-form-controls-')), root = resolve(import.meta.dir, '..'), plan = resolve(dir, 'controls.plan');
  let s;
  try {
    // Built if it is missing or stale, as the HTTP iframe fixture's compile is (a fresh checkout has no binary).
    const compiled = spawnSync('cargo', ['run', '-q', '--profile', HOST_DEV, '-p', 'contract', '--', 'build', resolve(root, 'scripts/fixtures/form-controls.contract'), '-o', plan], { cwd: root, encoding: 'utf8' });
    if (!check(compiled.status === 0, `${host} form controls compile: ${compiled.stderr ?? compiled.error}`)) return;
    s = await open({ host, plan });
    if (host === 'ios') for (const target of ['fruit', 'level', 'day']) {
      const r = await s.tap(target);
      check(r.delivery === 'unsupported' && r.reason?.includes('--touch platform'), `ios ${target}: a programmatic tap names the real-touch alternative: ${JSON.stringify(r)}`);
    }
    for (const [target, value] of [['fruit', 'pear'], ['level', '75'], ['day', '2026-11-05'], ['time', '13:45'],
      ['moment', '2026-11-05T13:45']]) {
      await s.type(target, value);
      const actual = (await s.state()).slots[target];
      check(String(actual) === value, `${host} ${target}: type changes its bound value to ${value}, got ${JSON.stringify(actual)}`);
    }
    const refused = await s.type('fruit', 'unavailable').then(r => r.error ?? '', e => e.message);
    check(/disabled|no enabled option/.test(refused) && (await s.state()).slots.fruit === 'pear', `${host} select refuses its disabled option: ${refused}`);
    await s.close(); s = null;
    if (host === 'ios') for (const target of ['fruit', 'day']) {
      s = await open({ host, plan, touch: 'platform' });
      const before = await s.screenshot(resolve(dir, `${target}-closed.png`), true);
      const tap = await s.tap(target);
      const after = await pollUntil(() => s.screenshot(resolve(dir, `${target}-open.png`), true), r => !!r.presented, { bound: 5000 });
      check(tap.delivery === 'platform' && !before.presented && !!after.presented, `ios ${target}: a real tap presents its UIKit chooser: ${JSON.stringify({ delivery: tap.delivery, before: before.presented, after: after.presented })}`);
      await s.close(); s = null;
    }
  } catch (error) { check(false, `${host} form controls: ${error.message}`); }
  finally { await s?.close(); rmSync(dir, { recursive: true, force: true }); }
}

// An HTTP guest must not become mixed content merely because the native
// host supplies a wrapper. Loopback IP needs no ATS exception, so
// the existing smoke app can exercise the WebKit path without changing
// its manifest. The named-host ATS opt-in is verified on a built bundle.
// A bundled page (`local.html`) loads a loopback `http:` stylesheet, as
// Chrome does from a secure page, and the host logs one that fails.
// A bundled PDF (`local.pdf`) is shown by its type, not as its bytes in an
// HTML document: on Apple in PDFKit's view (LLP 1020.002 D10).
export async function httpFrameSmoke({ host, open, check }) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-http-frames-'));
  const source = resolve(dir, 'app.contract'), plan = resolve(dir, 'app.plan');
  const server = createServer((req, res) => {
    if (req.url === '/style.css') { res.writeHead(200, { 'Content-Type': 'text/css' }); return res.end('body { background: rgb(26, 127, 55) }'); }
    if (req.url === '/missing.css') { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store' });
    // No viewport meta: a top-level iOS load would report 980, not 300.
    res.end('<!doctype html><p id="result">script blocked</p><script>document.getElementById("result").textContent = "script ran at " + innerWidth + " origin " + self.origin; parent.postMessage("http-ready", "*")</script>');
  });
  let s;
  try {
    await new Promise((done, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', done); });
    const url = `http://127.0.0.1:${server.address().port}/`;
    writeFileSync(resolve(dir, 'local.html'), `<!doctype html><link rel="stylesheet" href="${url}style.css"><link rel="stylesheet" href="${url}missing.css"><p id="result">unstyled</p><script>addEventListener("load", () => { document.getElementById("result").textContent = getComputedStyle(document.body).backgroundColor + " secure " + isSecureContext })</script>`);
    // One page, "Hello PDF": the smallest file WebKit's PDF view opens.
    writeFileSync(resolve(dir, 'local.pdf'), Buffer.from('JVBERi0xLjQKMSAwIG9iago8PCAvVHlwZSAvQ2F0YWxvZyAvUGFnZXMgMiAwIFIgPj4KZW5kb2JqCjIgMCBvYmoKPDwgL1R5cGUgL1BhZ2VzIC9LaWRzIFszIDAgUl0gL0NvdW50IDEgPj4KZW5kb2JqCjMgMCBvYmoKPDwgL1R5cGUgL1BhZ2UgL1BhcmVudCAyIDAgUiAvTWVkaWFCb3ggWzAgMCAzMDAgMjAwXSAvQ29udGVudHMgNCAwIFIgL1Jlc291cmNlcyA8PCAvRm9udCA8PCAvRjEgNSAwIFIgPj4gPj4gPj4KZW5kb2JqCjQgMCBvYmoKPDwgL0xlbmd0aCA0MCA+PgpzdHJlYW0KQlQgL0YxIDI0IFRmIDQwIDEwMCBUZCAoSGVsbG8gUERGKSBUaiBFVAplbmRzdHJlYW0KZW5kb2JqCjUgMCBvYmoKPDwgL1R5cGUgL0ZvbnQgL1N1YnR5cGUgL1R5cGUxIC9CYXNlRm9udCAvSGVsdmV0aWNhID4+CmVuZG9iagp4cmVmCjAgNgowMDAwMDAwMDAwIDY1NTM1IGYgCjAwMDAwMDAwMDkgMDAwMDAgbiAKMDAwMDAwMDA1OCAwMDAwMCBuIAowMDAwMDAwMTE1IDAwMDAwIG4gCjAwMDAwMDAyNDEgMDAwMDAgbiAKMDAwMDAwMDMzMSAwMDAwMCBuIAp0cmFpbGVyCjw8IC9TaXplIDYgL1Jvb3QgMSAwIFIgPj4Kc3RhcnR4cmVmCjQwMQolJUVPRgo=', 'base64'));
    writeFileSync(source, `component Frames
  state received = ""
  action message(payload)
    received = payload
  view
    column
      iframe src="${url}" width=300 height=70 testId="http-open"
      iframe src="${url}" sandbox="" width=300 height=70 testId="http-blocked"
      iframe src="${url}" sandbox="allow-scripts" message=message width=300 height=70 testId="http-scripts"
      iframe src="local.html" width=300 height=70 testId="local-http"
      iframe src="local.pdf" width=300 height=200 testId="local-pdf"
`);
    const built = spawnSync('cargo', ['run', '-q', '--profile', HOST_DEV, '-p', 'contract', '--', 'build', source, '-o', plan], { cwd: resolve(import.meta.dir, '..'), encoding: 'utf8' });
    if (!check(built.status === 0, `${host} HTTP iframe fixture compiles: ${built.stderr}`)) return;
    s = await open({ host, plan, env: { EXACT_ASSETS: dir } });
    const expected = { 'http-open': `script ran at 300 origin ${new URL(url).origin}`, 'http-blocked': 'script blocked', 'http-scripts': 'script ran at 300 origin null', 'local-http': 'rgb(26, 127, 55) secure true' };
    const failed = `${url}missing.css did not load`;
    const guest = (tree, id) => byTestId(tree, id)?.guest?.find(n => n.id === 'result')?.text;
    // Before #115 the PDF's bytes were the text of an HTML body, which has
    // no element to outline; WebKit's PDF document has its annotation layer
    // (a refused load's error page outlines too, so the layer is named), and
    // an Apple host's PDF view says so with its pages (LLP 1020.002 D10).
    const pdf = (tree) => byTestId(tree, 'local-pdf');
    const pdfShown = (tree) => pdf(tree)?.loading === false && (pdf(tree).pdf === true || !!pdf(tree).guest?.some(n => n.id === 'annotationContainer'));
    let tree, state;
    for (let i = 0; i < 100; i++) {
      tree = await s.tree(); state = await s.state();
      if (Object.entries(expected).every(([id, text]) => byTestId(tree, id)?.loading === false && guest(tree, id) === text) && pdfShown(tree) && state.slots.received === 'http-ready' && s.carrier.hostLines.some(l => l.includes(failed))) break;
      await sleep(50);
    }
    for (const [id, text] of Object.entries(expected)) {
      check(byTestId(tree, id)?.loading === false, `${host} ${id}: HTTP guest did not finish loading`);
      check(guest(tree, id) === text, `${host} ${id}: expected ${text}, got ${JSON.stringify(guest(tree, id))}`);
    }
    check(pdfShown(tree), `${host} local-pdf: a bundled PDF was not shown as a PDF: ${JSON.stringify(pdf(tree))?.slice(0, 200)}`);
    check(state.slots.received === 'http-ready', `${host} HTTP sandboxed guest did not deliver its message`);
    check(s.carrier.hostLines.some(l => l.includes(failed)), `${host} a bundled page's failed sub-resource was not logged: ${s.carrier.hostLines.slice(-5).join(' | ')}`);
  } catch (error) { check(false, `${host} HTTP iframe fixture: ${error.message}`); }
  finally { try { await s?.close(); } finally { await new Promise(done => server.close(done)); rmSync(dir, { recursive: true, force: true }); } }
}

// 2b. `layout <node>` (LLP 1035.002 D1): the runner's half names where
// each value came from, the host's half the spaces it has; the explained
// box is the listing's box; a stale id is refused by name.
export async function explainNode(s, { tree, layout, check }) {
  const explained = await s.layout('station-name');
  const n = explained.node;
  const listed = box(layout, 'station-name');
  check(n && n.id === byTestId(tree, 'station-name')?.id && n.style && n.space?.viewport, `layout station-name carries no node detail: ${JSON.stringify(explained.node)}`);
  check(n && ['authored', 'inherited', 'initial'].includes(n.style.text_color?.source), `text_color has no source: ${JSON.stringify(n?.style?.text_color)}`);
  check(n && listed && Math.abs(n.space.viewport.x - listed.x) < 0.01 && Math.abs(n.space.viewport.w - listed.w) < 0.01, `the explained box ${JSON.stringify(n?.space?.viewport)} disagrees with the listing ${JSON.stringify(listed)}`);
  check(await s.op({ op: 'layout', id: 999999 }).then(() => false, (e) => /stale node/.test(e.message)), 'a stale node id was not refused by name');
  // The wire refuses what it would answer by doing nothing (habits F8): a method's `target`, an unknown op.
  check(await s.op({ op: 'tap', target: 'station-name' }).then(() => false, (e) => /s\.tap\("station-name"/.test(e.message)), 'a raw tap with a target was not refused');
  check(await s.op({ op: 'tapp', id: n?.id }).then(() => false, () => true), 'an unknown op was not refused');
}

// 2c. `state`'s host sections (LLP 1035.002 D2) are present on every host
// (Linux says `unavailable`, never nothing); where the host has a focus,
// the field just typed into is the editor; on iOS the keyboard comes up
// (its notification lands asynchronously, so poll). Every reply is
// tagged with the runner's epoch and incarnation (D3). Answers the state
// and tree it read last.
export async function hostSections(s, { host, tree, state, check }) {
  check(state.focus && state.keyboard && state.navigation, `state lacks a host section: ${Object.keys(state).join(', ')}`);
  check(Number.isInteger(state.epoch) && Number.isInteger(state.incarnation), `state is untagged: epoch ${state.epoch}, incarnation ${state.incarnation}`);
  check(Number.isInteger((await s.layout()).epoch), 'the layout reply is untagged');
  if (host !== 'linux') {
    const field = byTestId(tree, 'station-search')?.id;
    check(state.focus.editor === field && state.focus.logical === field, `the typed field is not the focus: ${JSON.stringify(state.focus)}`);
    if (host === 'ios') {
      for (let i = 0; i < 40 && !state.keyboard.visible; i++) { await sleep(50); state = await s.state(); }
      check(state.keyboard.visible === true && state.keyboard.overlap > 0, `the keyboard is not up: ${JSON.stringify(state.keyboard)}`);
    }
    check(state.slots.searchFocused === true, `typing did not focus the field (searchFocused ${state.slots.searchFocused})`);
    await s.type('station-search', { key: 'Enter' });
    state = await s.state();
    tree = await s.tree();
    // The field hears the key; on iOS Return then puts the keyboard away from
    // a single-line field (LLP 1115.000 D9.2), so the hint goes with the focus.
    const hint = byTestId(tree, 'search-hint')?.props.text;
    check(state.slots.lastKey === 'Enter' && (host === 'ios' ? state.slots.searchFocused === false && hint === undefined : hint === 'searching · last key Enter'), `Enter at the field: lastKey ${JSON.stringify(state.slots.lastKey)}, searchFocused ${state.slots.searchFocused}, hint ${JSON.stringify(hint)}`);
    check(byTestId(tree, 'station-search')?.props.value === 'Palo', `Enter changed the field's text to ${JSON.stringify(byTestId(tree, 'station-search')?.props.value)}`);
  }
  return { state, tree };
}

// 7a. `layout agree` (LLP 1080.001 D5) after `clock settle`: a failure for a
// drive that does not settle, a missing reply, an incomplete walk (each
// reason named), a required kind that covered nothing, and each listed
// disagreement as the transcript renders it. The web and Linux answer
// `unavailable`, which is asserted instead. Answers the report.
export async function agree(s, label, { host, check }) {
  const settled = await s.clock('settle');
  if (settled?.settled === false) { check(false, `${label}: clock settle did not settle (${settled.reason ?? 'bound'}); agreement not asserted`); return null; }
  const reply = await s.layout(undefined, undefined, { agree: true });
  const a = reply?.agreement;
  if (!check(a, `${label}: layout agree answered no agreement`)) return null;
  if (host === 'web' || host === 'linux') { check(typeof a.unavailable === 'string', `${label}: ${host} must answer agreement unavailable, not ${JSON.stringify(a).slice(0, 200)}`); return a; }
  check(a.complete === true, `${label}: the agreement walk is incomplete (${(a.incomplete ?? []).join(', ')})`);
  const c = a.coverage ?? {};
  check(c.stray?.judged > 0 && c.hidden?.compared > 0 && c.frame?.compared > 0, `${label}: a required kind covered nothing: ${JSON.stringify({ stray: c.stray, hidden: c.hidden?.compared, frame: c.frame?.compared })}`);
  for (const line of render('layout', reply).split('\n').slice(2)) check(false, `${label}: ${line.trim()}`);
  console.log(`${host} agree, ${label}: ${a.complete ? 'complete' : 'INCOMPLETE'}, ${Object.values(a.counts ?? {}).reduce((x, y) => x + y, 0)} disagreements; ${c.stray?.judged} judged, ${c.frame?.compared} frames compared, ${c.hidden?.compared} hidden compared, ${c.kept?.parkedRoots} parked roots`);
  return a;
}

// The pooling drive (LLP 1080.001 D5), when the app is Carousel: on the
// feed page, `Down` moves the virtualized feed far, so rows retire and park and the rows built
// there take them. Both counters must grow — retirement and reuse happened —
// then the walk is clean and counts every parked root `state` reports.
export async function poolingDrive(s, { host, check }) {
  // Carousel opens on its strips; `feed-page` shows the virtualized feed.
  if (!byTestId(await s.tree(), 'feed')) { await s.tap('feed-page'); await s.clock('settle'); }
  const before = (await s.state()).pool;
  if (!check(before && Number.isInteger(before.parks), `carousel: state has no pool section (${JSON.stringify(before)})`)) return;
  await s.tap('feed-far');
  const a = await agree(s, 'carousel: after the feed moved far', { host, check });
  const after = (await s.state()).pool;
  check(after.parks > before.parks && after.takes > before.takes, `carousel: the feed's far move parked ${after.parks - before.parks} and took ${after.takes - before.takes} rows; both must grow`);
  if (a) check(a.coverage?.kept?.parkedRoots === after.parked, `carousel: layout agree counted ${a.coverage?.kept?.parkedRoots} parked roots, state.pool ${after.parked}`);
  console.log(`${host} carousel pool: parks ${before.parks}→${after.parks}, takes ${before.takes}→${after.takes}, parked ${after.parked}`);
}

/** Wait for the replacement document and its runtime. The time origin distinguishes it from the page reloaded. */
export async function rebooted(carrier, before) {
  const ready = `performance.timeOrigin !== ${JSON.stringify(before)} && document.readyState === 'complete' && document.getElementById('exact-root')?.dataset.bootMs != null && !!globalThis.exact?.ready && !!globalThis.exact?.agentSettled`;
  for (let i = 0; i < 600; i++) {
    if (await carrier.evaluate(ready).catch(() => false)) {
      await carrier.evaluate('globalThis.exact.ready');
      return;
    }
    await new Promise((done) => setTimeout(done, 50));
  }
  throw new Error('the reloaded page did not boot within 30 s');
}

/** Messages' authored menu must work with the Mac's default key loop and UIKit's keyboard focus. */
async function messageMenuKeys(s, { host, check }) {
  await s.tap('conversation-demo');
  await s.clock('settle');
  if (host === 'macos') check((await s.state()).focus.keyboardNavigation === false, 'Messages: Keyboard Navigation is off');
  await s.type('composer', '');
  const focused = async () => {
    const id = (await s.state()).focus.logical;
    return (await s.tree()).nodes.find(n => n.id === id);
  };
  let source;
  for (let i = 0; i < 40; i++) {
    const at = await focused();
    if (!check(at != null, 'Messages: Tab has a focused starting point')) return;
    await s.type(at.id, { key: 'Tab' });
    const next = await focused();
    if (next?.props.testId?.startsWith('message-actions-')) { source = next; break; }
  }
  if (!check(source != null, 'Messages: Tab reaches a message')) return;
  const actions = ['reply', 'copy-message', 'read-message', 'delete-message', 'dismiss-context',
    'react-heart', 'react-like', 'react-dislike', 'react-laugh', 'react-emphasis', 'react-question'];
  for (const chord of ['ContextMenu', 'Shift+F10']) {
    await s.type(source.id, { key: chord });
    await s.clock('settle');
    if (!check((await s.state()).slots.selected !== '', `Messages: ${chord} opens the menu`)) return;
    if (!check((await focused())?.props.testId === 'reply', `Messages: ${chord} focuses Reply`)) return;
    const reached = new Set();
    for (let i = 0; i <= actions.length; i++) {
      const at = await focused();
      if (!check(actions.includes(at?.props.testId), `Messages: Tab stays in the menu, reached ${at?.props.testId}`)) return;
      reached.add(at.props.testId);
      await s.type(at.id, { key: 'Tab' });
    }
    check(actions.every(id => reached.has(id)), `Messages: Tab reaches every action: ${[...reached]}`);
    await s.type((await focused()).id, { key: 'Escape' });
    await s.clock('settle');
    check((await s.state()).slots.selected === '', 'Messages: Escape dismisses the menu');
    if (!check((await focused())?.id === source.id, 'Messages: Escape returns focus to the message')) return;
  }
  await s.type(source.id, { key: 'Shift+F10' });
  await s.clock('settle');
  const body = (await s.state()).slots.selectedBody;
  await s.type((await focused()).id, { key: 'Space' });
  const state = await s.state();
  check(state.slots.selected === '' && state.slots.replyBody === body, 'Messages: Space on Reply selects this message');
  check((await focused())?.props.testId === 'composer', 'Messages: Reply focuses the composer');
  await s.reveal(source.id);
  const b = (await s.layout()).nodes.find(n => n.id === source.id);
  const tap = await s.tap(source.id, { at: [b.w / 2, b.h / 2] });
  if (host === 'ios') check(tap.delivery === 'platform', 'Messages: the bubble receives a real touch');
  check((await focused())?.props.testId === 'composer', 'Messages: a bubble tap keeps the composer focused');
  check((await s.state()).slots.selected === '', 'Messages: a single tap leaves the menu closed');
}


/** Exercise each message consumer's keyboard route to its actions. */
export async function messageKeys(s, { host, check, app }) {
  if (app === 'messages') return messageMenuKeys(s, { host, check });
  if (!['messages-stress', 'exact-live'].includes(app)) return;
  if (app === 'messages-stress') await s.tap('toggle-windowed');
  else if (!byTestId(await s.tree(), 'crew-input')) await s.tap('pane-crew');
  await s.clock('settle');
  if (host === 'macos') check((await s.state()).focus.keyboardNavigation === false, `${app}: Keyboard Navigation is off`);
  const field = app === 'messages-stress' ? 'stress-input' : 'crew-input';
  await s.type(field, '');
  await s.type(field, { key: 'Shift+Tab' });
  const tree = await s.tree(), id = (await s.state()).focus.logical;
  const button = tree.nodes.find(n => n.id === id);
  const reply = button?.props.testId?.startsWith('reply-') || button?.props.accessibilityLabel?.startsWith('Reply to ');
  if (!check(reply, `${app}: Shift+Tab from the composer reaches Reply, got ${button?.props.testId ?? button?.props.accessibilityLabel}`)) return;
  const source = app === 'messages-stress' ? button.props.testId.slice('reply-'.length)
    : tree.nodes.find(n => n.parent === button.parent && n.props.testId?.startsWith('crew-swipe-'))?.props.testId.slice('crew-swipe-'.length);
  if (!check(source != null, `${app}: Reply names a message`)) return;
  await s.type(button.id, { key: 'Space' });
  check((await s.state()).slots.replying === source, `${app}: Space replies to the focused message`);
}

/** A, B, A and the same plan again are distinct committed generations (LLP 1029.000.002 D10). */
export async function replacementGenerations(s, { root, source, plan, original, check }) {
  let before = await s.state();
  check(before.generation === 1, `initial generation: ${before.generation}`);
  async function passthroughReplies(state) {
    for (const request of [{ op: 'settle' }, { op: 'actions', drain: true }]) {
      const reply = await s.op(request);
      check(['generation', 'epoch', 'incarnation', 'clock'].every(key => reply[key] === state[key]),
        `${request.op} carries the session tags at generation ${state.generation}: ${JSON.stringify(reply)}`);
      check(request.op === 'settle' ? reply.settle === null : Array.isArray(reply.ended),
        `${request.op} keeps its reply payload: ${JSON.stringify(reply)}`);
    }
  }
  await passthroughReplies(before);
  const compiler = resolve(process.env.CARGO_TARGET_DIR ?? resolve(root, 'target'), HOST_DEV, 'contract');
  for (const [label, generation] of [['Other reloaded', 2], ['Other', 3], ['Other', 4]]) {
    writeFileSync(source, original.replace('text "Other"', `text "${label}"`));
    const built = spawnSync(compiler, ['build', source, '-o', plan], { cwd: root, encoding: 'utf8' });
    check(built.status === 0, 'replacement fixture compiles: ' + built.stderr);
    const after = await pollUntil(() => s.state(), state => state.generation >= generation, { bound: 30_000 });
    check(after.generation === generation, `replacement generation ${generation}: ${JSON.stringify(after.replacement)}`);
    check(after.epoch > before.epoch, `replacement epoch continues: ${before.epoch} → ${after.epoch}`);
    check(after.incarnation === before.incarnation, 'incarnation remains the new kernel count');
    check(after.replacement?.dropped.length === 0, 'the unchanged root declarations all carry');
    const tree = await s.tree();
    check(tree.nodes.some(n => n.props.text === label), 'the replacement label is visible');
    check((await s.layout()).generation === generation, 'host replies carry the generation');
    check((await s.logs()).generation === generation, 'journal replies carry the generation');
    await passthroughReplies(after);
    before = after;
  }
  const report = await s.op({ op: 'perf', frames: true, report: true });
  check(report.generation === before.generation, 'raw frame reports carry the generation');
}

export async function accessibilitySmoke({ host, root, open, runTests, check }) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-accessibility-'));
  const plan = resolve(dir, 'accessibility.plan');
  const source = resolve(root, 'contract/corpus/accessibility.contract');
  const options = { host, plan, ...(host === 'macos' ? { env: { EXACT_DEV_PLAN: plan } } : {}) };
  try {
    const built = spawnSync('cargo', ['run', '-q', '--profile', HOST_DEV, '-p', 'contract', '--', 'build', source, '-o', plan], { cwd: root, encoding: 'utf8' });
    if (!check(built.status === 0, `accessibility fixture compiles: ${built.error?.message ?? built.stderr}`)) return;
    if (open) await inspectAccessibility(await open({ ...options, browser: 'chrome' }), { host, root, dir, plan, source, check });
    if (!runTests) return;
    const file = resolve(root, 'scripts/fixtures/accessibility.test.contract');
    const verdicts = await runTests({ ...options, file, ...(host === 'android' ? { reader: true } : {}) });
    const failures = verdicts.results.flatMap(t => t.failures);
    const expected = host === 'linux'
      ? [[2, 'first'], [3, 'compose-picture'], [4, 'unnamed'], [5, 'decorative-picture'], [7, 'unnamed']].map(([line, id]) => `line ${line}: accessible name of "${id}" is unavailable (no AT-SPI tree`)
      : [
        'line 4: accessible name of "unnamed" is empty (the host exposes the element with no name), expected "Add"',
        'line 5: accessible name of "decorative-picture" is unavailable (the host\'s accessibility tree has no element for this view)',
      ];
    check(failures.length === expected.length && expected.every((message, i) => failures[i].includes(message)), `authored accessible names: ${JSON.stringify(failures)}`);
  } catch (error) {
    check(false, `the accessibility fixture stopped: ${error.message}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

async function inspectAccessibility(s, { host, root, dir, plan, source, check }) {
  try {
    let tree = await s.tree();
    check(byTestId(tree, 'first')?.focused === true, 'autofocus takes focus after mount');
    const { ax } = await s.tree(null, { ax: true }); // LLP 1080.002
    if (host === 'linux') check(ax.unavailable, 'Linux has no platform accessibility tree');
    else {
      check(ax.elements?.find(e => e.testId === 'first')?.name === 'Increment', 'the platform exposes the button text as its name');
      check(ax.elements?.find(e => e.testId === 'labelled')?.name === '20 sheckles', 'the platform exposes the label as the text name');
    }
    check(byTestId(tree, 'toggle')?.props.autofocus === false, 'autofocus=false remains false');
    check(byTestId(tree, 'live-count')?.props.accessibilityLive === 'polite' && byTestId(tree, 'live-container')?.props.accessibilityLive === 'assertive', 'both live region priorities are in tree');
    await s.tap('first');
    check(byTestId(await s.tree(), 'live-count')?.props.text === 'Count 1', 'live text changes through an action');
    // AppKit button activation keeps the old responder, so move focus before the retention check.
    if (host === 'macos') {
      await s.type('first', { key: 'Tab' });
      check(byTestId(await s.tree(), 'other')?.focused === true, 'Other owns focus before the update');
    }
    await s.tap('other');
    tree = await s.tree();
    check(byTestId(tree, 'live-count')?.props.text === 'Count 2', 'Other activates the text update');
    check(byTestId(tree, 'other')?.focused === true, 'a text update does not steal focus back');
    const pressed = byTestId(tree, 'pressed')?.props, mixed = byTestId(tree, 'mixed')?.props;
    check(pressed?.accessibilityPressed === 'true' && mixed?.accessibilityPressed === 'mixed', `aria-pressed is in the tree: ${JSON.stringify([pressed, mixed])}`);
    await s.clock('+1000');
    check(byTestId(await s.tree(), 'pressed')?.props.accessibilityPressed === 'false', 'aria-pressed follows its bool');
    await s.clock('+1000');
    tree = await s.tree();
    check(byTestId(tree, 'other')?.focused === true, 'remount does not steal focus from Other');
    check((await s.state()).focus.logical === byTestId(tree, 'other')?.id, 'state agrees with tree focus');
    if (host === 'macos') {
      await replacementGenerations(s, { root, source: resolve(dir, 'reload.contract'), plan, original: readFileSync(source, 'utf8'), check });
      const reloaded = await s.tree();
      check(byTestId(reloaded, 'first')?.focused !== true, 'reload does not steal focus for First');
      check(byTestId(reloaded, 'other')?.focused === true, 'reload keeps the focus on Other, at its place in the tree');
    }
  } catch (error) {
    check(false, `the accessibility fixture stopped: ${error.message}`);
  } finally {
    await s.close();
  }
}
