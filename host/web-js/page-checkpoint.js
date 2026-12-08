// A rendered page's checkpoint, what its reader did before the runtime ran, and their reaching a row that waits for
// its adoption slice (LLP 1048.000 D6, LLP 1048.001 D5): linked by a page whose plan renders a document (build.mjs), as
// only such a page carries any of them.
import { checkpointFaults } from '../web/faults.js';
import { authoredHref, clickFromInput } from './navigation.js';
import { documents, REPLAY_SITE } from './mount.js';
import { say } from './rt.js';
import { canonical, documentPath } from './route-pattern.js';
import { clock, agentMode } from './clock.js';

documents({ read, early, hear, keep });

/** The checkpoint keeps the render time and each resource's source and answers. List elements look first at `next`.
 * Owned answers are indexed by instance path. A page rendered at another location, or whose named answers did not
 * come, keeps nothing and is built afresh (`afresh`). */
function read() {
  const el = typeof document !== 'undefined' && document.querySelector('script[type="application/vnd.exact.checkpoint"]');
  if (!el) return { kept: null };
  // A named checkpoint (LLP 1048.007 D10) is empty when its answers did not come (build.mjs). The document shows what
  // those answers were, and a source asked again may answer later or otherwise, so none of it is adopted: a list with
  // no items yet would leave its rendered rows beside the ones its answer brings.
  if (el.dataset.src && !el.textContent) {
    say('document: named answers did not come; rendering fresh');
    return { kept: null, afresh: true };
  }
  const cp = JSON.parse(el.textContent);
  // Render fresh, seeding nothing, where the browser's path is not the page's once both are canonical, the query aside
  // (D6): a page a static host serves at another path, its `404.html` or its fallback to `/`, is another location's
  // document, and its answers are another location's. The capture script starts the runtime for such a page at once,
  // by this comparison with the path its checkpoint element names (`data-path`). Both paths keep a mounted build's
  // base. Repeated and trailing slashes make no other page (`canonical_location`, host/web/src/page.rs): put the
  // page's own path in the address bar, as the server redirects to it (D11), since no route matches a path with an
  // empty segment.
  const at = canonical(cp.location).split('?')[0];
  if (documentPath(canonical(location.pathname)) !== documentPath(at)) {
    say(`document: rendered at ${cp.location}, not ${location.pathname}; rendering fresh`);
    return { kept: null, afresh: true };
  }
  // Boot at the rendered path. The first router commit tries to put it in the address bar.
  const alias = location.pathname === at ? null : { from: location.pathname, to: at };
  const open = new Set(cp.open),
    readers = new Set(cp.readers),
    paths = new Map(cp.instances),
    kept = new Map();
  // A drive starts at zero even when its document was rendered on a wall clock.
  const driven = agentMode() && !globalThis.__exactRender;
  if (driven) for (const k of checkpointFaults(cp)) open.add(k);
  cp.answers.forEach(([name, source, args, value], k) => {
    if (!kept.has(name)) kept.set(name, { source, answers: [], next: 0 });
    const row = kept.get(name), path = paths.get(k);
    if (path !== undefined) {
      row.byPath ??= new Map();
      if (!row.byPath.has(path)) row.byPath.set(path, []);
      row.byPath.get(path).push(row.answers.length);
    }
    row.answers.push([value_(args), value_(value), open.has(k), readers.has(k), path]);
  });
  return { kept, alias, revalidate: !!cp.revalidate, time: (clock.now = driven ? 0 : cp.time || 0) };
}
/** A checkpoint value (`push_value`, host/web/src/page.rs) as a runtime value: lists and records are arrays, unit and
 * `none` null, `some(v)` v. */
const value_ = v =>
  v === null || typeof v !== 'object'
    ? v
    : Array.isArray(v)
      ? v.map(value_)
      : 'r' in v
        ? v.r.map(value_)
        : 's' in v
          ? value_(v.s)
          : 'n' in v
            ? Number(v.n)
            : null;
// The queue also carries edits across streamed documents. Only a browser event on this
// control conveys a press. A copied record, a retargeted click or a boolean carries none.
const eventTarget = Object.getOwnPropertyDescriptor(Event.prototype, 'target').get;
const consumedPresses = new WeakSet();
function capturedPress({ type, event, target }) {
  if (type !== 'click' || !event?.isTrusted || consumedPresses.has(event)) return false;
  try {
    if (eventTarget.call(event)?.closest('[data-exact-on~="press"]') !== target) return false;
    if (event.type !== 'click' && !(event.type === 'keydown' && (event.key === 'Enter' || event.key === ' '))) return false;
    consumedPresses.add(event);
    return true;
  } catch { return false; }
}
function replayClick(t, to) {
  const sample = t.sample ?? (t.type === 'click' && t.event?.type === 'click' ? t.event : undefined);
  clickFromInput(to, capturedPress(t), sample);
}

// Whether the app has a page module, which may have heard an act before its copy: false where the build finds none
// (build.mjs), and such a plan links no `replay`.
const PAGE_MODULE = true;
/** The copy of the early act `t` on `to`, as `early` dispatches any, for an act the page module heard: its
 * `replayed()` (capture.js) is true while this one is dispatched. The capture script's listener, added as that script
 * starts and so ahead of any the module adds, as it loads or in `connect`, puts the copy's event in place of `true` as
 * the dispatch begins, for `replayed(event)`. */
function replay(t, to) {
  globalThis.exact.nativeReplay = true;
  try {
    if (t.type === 'click') replayClick(t, to);
    else to.dispatchEvent(new Event(t.type, { bubbles: true }));
  } finally { globalThis.exact.nativeReplay = false; }
}

let ServedControls, EarlyControls, UnprovenFocus;
function readControlSites(root) {
  const byElement = new WeakMap();
  const found = new Map();
  for (const el of root.querySelectorAll(`[${REPLAY_SITE}]`)) {
    const id = el.getAttribute(REPLAY_SITE);
    const previous = found.get(id);
    // Both elements lose their proof when a served identity was copied.
    const unique = previous === undefined;
    found.set(id, unique ? el : null);
    byElement.set(el, unique ? id : null);
    if (previous) byElement.set(previous, null);
  }
  return byElement;
}
/** Snapshot early edits before boot writes the state's values. Replay once the boot stands. */
function early(rows, root) {
  const served = ServedControls = readControlSites(root);
  const taps = globalThis.exact?.taps?.() ?? [];
  const shown = taps.filter(t => t.type !== 'click').map(t => {
    const e = t.target;
    return [t, { type: e.type, value: e.value, checked: e.checked, files: e.type === 'file' ? e.files : null,
      selectionStart: e.selectionStart, selectionEnd: e.selectionEnd, selectionDirection: e.selectionDirection }];
  });
  const targets = new Map(), byAncestor = new WeakMap(), unprovenFocus = UnprovenFocus = new WeakSet();
  for (const { target, site } of taps) {
    if ((site ?? null) !== (served.get(target) ?? null)) unprovenFocus.add(target);
    if (targets.has(target)) continue;
    targets.set(target, target);
    // A rebuild can replace nested waiting rows too.
    for (let e = target; e && e !== root; e = e.parentElement) {
      if (!byAncestor.has(e)) byAncestor.set(e, []);
      byAncestor.get(e).push(target);
    }
  }
  EarlyControls = { targets, byAncestor };
  // An unmatched control stays dropped even if a replay listener reconnects its old element.
  const targetFor = t => {
    const to = targets.get(t.target);
    return to === t.target || (typeof t.site === 'string' && t.site === served.get(t.target)) ? to : null;
  };
  return () => {
    const waiting = new Set();
    for (const { target } of taps) {
      const x = rows.at(target);
      if (x) waiting.add(x);
    }
    for (const x of waiting) rows.adopt(x);
    EarlyControls = null;
    const changedType = new Set();
    for (const [t, left] of shown) {
      const to = targetFor(t);
      if (!to?.isConnected) continue;
      if (left.type !== to.type) {
        changedType.add(t);
        continue;
      }
      carry(left, to);
      // Setting a value moves the caret to its end.
      if (document.activeElement === to) select(left, to);
    }
    for (const t of taps) {
      const target = targetFor(t);
      if (!target) say(`document: an early ${t.type} was dropped (its control could not be matched)`);
      else if (!target.isConnected) say(`document: an early ${t.type} was dropped (its element is gone)`);
      else if (changedType.has(t)) say(`document: an early ${t.type} was dropped (its control type changed)`);
      // The page module heard an act kept after it connected (`native`) whose event has the copy's type. A key kept
      // as a press was no click to it, so that copy is the first it hears.
      else if (PAGE_MODULE && t.native && (t.event ?? t).type === t.type) replay(t, target);
      else if (t.type === 'click') replayClick(t, target);
      else target.dispatchEvent(new Event(t.type, { bubbles: true }));
    }
    // The focus and the pointer may rest on a waiting row, with no sign of either to come.
    const over = document.querySelectorAll(':hover');
    for (const e of [document.activeElement, over[over.length - 1]]) {
      const x = e && rows.at(e);
      if (x) rows.adopt(x);
    }
    rows.done();
  };
}
/** What the reader left in the control `from`, shown by `to`. */
function carry(from, to) {
  if (from.type === 'checkbox' || from.type === 'radio') to.checked = from.checked;
  else if (from.type !== 'file') to.value = from.value;
  else if (to.type === 'file' && from.files && to.files !== from.files) to.files = from.files;
}
function select(from, to) {
  if (typeof from.selectionStart === 'number' && typeof to.selectionStart === 'number')
    to.setSelectionRange(from.selectionStart, from.selectionEnd, from.selectionDirection);
}
const FOCUS_ATTRS = ['id', 'data-testid', 'name', 'aria-label', 'aria-labelledby', 'data-exact-on', 'role'];
function focusName(e) {
  const label = e.isContentEditable || e.matches('input, textarea, select, a[href]:not([data-exact-on])') ? null : e.textContent;
  return JSON.stringify([e.namespaceURI, e.localName, e.type, authoredHref(e),
    FOCUS_ATTRS.map(k => e.getAttribute(k)), label]);
}
/** Snapshot the rendered identity and focus before adoption writes attributes or moves the caret. */
function keep(old) {
  const doc = old.ownerDocument, active = doc.activeElement;
  const focused = !UnprovenFocus?.has(active) && old.contains(active);
  const queued = EarlyControls, targets = queued?.byAncestor.get(old);
  if (!focused && !targets) return;
  const focusId = focused ? ServedControls?.get(active) : undefined;
  const fallback = focused && focusId === undefined ? focusAt(old, active) : null;
  const selection = focused ? { selectionStart: active.selectionStart, selectionEnd: active.selectionEnd,
    selectionDirection: active.selectionDirection } : null;
  return (frag, sites) => {
    const replacement = id => {
      const to = sites.get(id);
      return to && frag.contains(to) ? to : null;
    };
    if (targets) for (const target of targets) queued.targets.set(target, replacement(ServedControls.get(target)));
    const to = focusId !== undefined ? replacement(focusId) : fallback?.(frag);
    return () => {
      if (!to?.focus || doc.activeElement !== doc.body) return false;
      to.focus({ preventScroll: true });
      if (doc.activeElement !== to) return false;
      select(selection, to);
      return true;
    };
  };
}
// Browser navigation may continue at a matching tab stop when a checkpoint has no identity for it.
function focusAt(old, active) {
  const path = [], name = focusName(active);
  for (let e = active; e !== old; e = e.parentElement)
    path.push(Array.prototype.indexOf.call(e.parentElement.children, e));
  return frag => {
    let to = frag.childNodes.length === 1 ? frag.firstElementChild : null;
    for (let i = path.length - 1; i >= 0 && to; i--) to = to.children[path[i]];
    return to && focusName(to) === name ? to : null;
  };
}
// The reader's pointer or focus reaching a row that waits for its adoption slice adopts it (mount.js, "Adoption in
// slices"), so that the press, key or edit that follows is the browser's own on the plan's row. That matters where the
// row is no longer the plan's projection and adopting builds it afresh: Chromium and WebKit send a mouse press no click
// once its target has left the document, and a key or an edit goes only to the element that held the focus when it
// began. A finger's touch is its own first sign, and its click goes to the element under it as it lifts. The acts
// adopt too, for one that no sign came before (a script's, an assistive tool's, a press with no pointer move before
// it): on a row built afresh that act is lost, as its target has left the document. The journal says so, nothing
// above the row hears it, and the browser does nothing more with it: it would follow a link that has left the document.
const SIGNS = ['pointerover', 'focusin', 'pointerdown', 'mousedown', 'touchstart', 'click', 'keydown', 'beforeinput', 'input', 'change'],
  LOST = new Set(['click', 'keydown', 'beforeinput', 'input', 'change']);
let Rows = null;
/** Adopt the waiting `rows` under `root` as the reader reaches them; with no rows, stop. */
function hear(root, rows) {
  Rows = rows;
  // A waiting row must never make the page's touches wait for script: only an act that may be lost is cancelable here.
  for (const t of SIGNS) root?.[rows ? 'addEventListener' : 'removeEventListener'](t, reach, { capture: true, passive: !LOST.has(t) });
}
function reach(ev) {
  const rows = Rows, x = rows.at(ev.target);
  if (!x) return;
  const rebuilt = rows.adopt(x, true);
  rows.done();
  if (!rebuilt) return;
  // The focus moved with its row (`keep`), whose control heard its own arrive.
  const focus = ev.type === 'focusin';
  if (!focus && !LOST.has(ev.type)) return;
  ev.stopImmediatePropagation();
  if (!focus) ev.preventDefault();
  if (!focus || !rebuilt.focus) say(`document: ${ev.type === 'input' ? 'an' : 'a'} ${ev.type} was dropped (its row was built afresh)`);
}
