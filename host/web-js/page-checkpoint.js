// A rendered page's checkpoint, what its reader did before the runtime ran, and their reaching a row that waits for
// its adoption slice (LLP 1048.000 D6, LLP 1048.001 D5): linked by a page whose plan renders a document (build.mjs), as
// only such a page carries any of them.
import { checkpointFaults } from '../web/faults.js';
import { clickFromInput } from './navigation.js';
import { documents } from './mount.js';
import { say } from './rt.js';
import { canonical } from './route-pattern.js';
import { clock, agentMode } from './clock.js';

documents({ read, early, hear, keep });

/** The checkpoint keeps the render time and each resource's source and answers. List elements look first at `next`.
 * Owned answers are indexed by instance path. A page rendered at another location keeps nothing. */
function read() {
  const el = typeof document !== 'undefined' && document.querySelector('script[type="application/vnd.exact.checkpoint"]');
  if (!el) return { kept: null };
  const cp = JSON.parse(el.textContent);
  // Render fresh, seeding nothing, where the browser's path is not the page's once both are canonical, the query aside
  // (D6): a page a static host serves at another path, its `404.html` or its fallback to `/`, is another location's
  // document, and its answers are another location's. Both paths keep a mounted build's base. Repeated and trailing
  // slashes make no other page (`canonical_location`, host/web/src/page.rs): put the page's own path in the address
  // bar, as the server redirects to it (D11), since no route matches a path with an empty segment.
  const at = canonical(cp.location).split('?')[0], one = path => path.split('/').filter(Boolean).join('/');
  if (one(canonical(location.pathname)) !== one(at)) {
    say(`document: rendered at ${cp.location}, not ${location.pathname}; rendering fresh`);
    return { kept: null, elsewhere: true };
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

/** What the reader did before the runtime ran (the capture script) and what each edited control showed then, taken
 * before the boot's commit writes the state's values over them; the returned replay runs once the boot stands. `rows`
 * is the mount's waiting rows (mount.js `Waiting`). */
function early(rows) {
  const taps = globalThis.exact?.taps?.() ?? [];
  const shown = taps.filter(t => t.type !== 'click').map(({ target: e }) =>
    [e, { type: e.type, value: e.value, checked: e.checked, selectionStart: e.selectionStart, selectionEnd: e.selectionEnd, selectionDirection: e.selectionDirection }]);
  // Replayed once, in order, on the same elements (LLP 1048.001 D5), each edited control first showing what the reader
  // left in it. Its row, if it waits for a slice, is adopted first, so adoption doesn't write over it; where that
  // builds the row afresh, the act is the same control's in the new row (`keep`). One whose element is gone, with
  // another location's document, an abandoned one or a row that no longer has the control, is dropped.
  return () => {
    const waiting = new Map(), afresh = new Map();
    for (const { target } of taps) {
      const x = rows.at(target);
      if (x) waiting.set(x, [...(waiting.get(x) ?? []), target]);
    }
    for (const [x, targets] of waiting) for (const [e, to] of rows.adopt(x, targets) ?? []) afresh.set(e, to);
    const now = e => (afresh.has(e) ? afresh.get(e) : e);
    for (const [e, left] of shown) {
      const to = now(e);
      if (!to?.isConnected) continue;
      carry(left, to);
      // Setting a value moves the caret to its end.
      if (document.activeElement === to) select(left, to);
    }
    for (const t of taps) {
      const to = now(t.target);
      if (!to?.isConnected) say(`document: an early ${t.type} was dropped (its element is gone)`);
      else if (t.type === 'click') clickFromInput(to, capturedPress(t));
      else to.dispatchEvent(new Event(t.type, { bubbles: true }));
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
}
function select(from, to) {
  try {
    if (typeof from.selectionStart === 'number') to.setSelectionRange(from.selectionStart, from.selectionEnd, from.selectionDirection);
  } catch {}
}
// What names an element of a rendered row (LLP 1048.001 D5): its tag and its identifying attributes.
const NAMES = ['data-exact-on', 'id', 'data-testid', 'href', 'type', 'name', 'role', 'aria-label'];
const named = e => JSON.stringify([e.localName, NAMES.map(k => e.getAttribute(k))]),
  text = e => (e.matches('input, textarea, select') ? '' : e.textContent);
/** Before the waiting row `old` adopts, where its `nodes` are: each element from the row's own down to the node by
 * its name and its place among its parent's children, and the node's text. Adoption writes the plan's attributes over
 * the rendered ones before it finds that the row is not the plan's, so the names are the rendered row's only now.
 * Answers what finds them in the row built afresh, `first` if it is one element: a node's element there is the one at
 * the same place under the same names with the same text, and null where any differs, so nothing reaches a control
 * that took another's place (issues/closed/20261112-review-boot-events-replay-on-unrelated-controls.md). The focus the
 * row held moves to its element. */
function keep(old, nodes) {
  const active = document.activeElement;
  const places = nodes.map(node => {
    const path = [];
    for (let e = node; e !== old; e = e.parentElement) path.unshift([[...e.parentNode.children].indexOf(e), named(e)]);
    return [node, path, text(node)];
  }), row = named(old);
  return first => {
    const now = new Map(places.map(([node, path, was]) => {
      let to = first && named(first) === row ? first : null;
      for (const [i, name] of path) to = to?.children[i] && named(to.children[i]) === name ? to.children[i] : null;
      return [node, to && text(to) === was ? to : null];
    }));
    const to = now.get(active);
    if (to) {
      to.focus({ preventScroll: true });
      select(active, to);
    }
    return now;
  };
}
// The reader's pointer or focus reaching a row that waits for its adoption slice adopts it (mount.js, "Adoption in
// slices"), so that the press, key or edit that follows is the browser's own on the plan's row. That matters where the
// row is no longer the plan's projection and adopting builds it afresh: Chromium and WebKit send a mouse press no click
// once its target has left the document, and a key or an edit goes only to the element that held the focus when it
// began. A finger's touch is its own first sign, and its click goes to the element under it as it lifts. The acts
// adopt too, for one that no sign came before (a script's, an assistive tool's, a press with no pointer move before
// it): on a row built afresh that act is lost, as its target has left the document, and the journal says so.
const SIGNS = ['pointerover', 'focusin', 'pointerdown', 'mousedown', 'touchstart', 'click', 'keydown', 'beforeinput', 'input', 'change'],
  LOST = new Set(['click', 'keydown', 'beforeinput', 'input', 'change']),
  // A waiting row must never make the page's touches wait for script.
  HEARD = { capture: true, passive: true };
let Rows = null;
/** Adopt the waiting `rows` under `root` as the reader reaches them; with no rows, stop. */
function hear(root, rows) {
  Rows = rows;
  for (const t of SIGNS) root?.[rows ? 'addEventListener' : 'removeEventListener'](t, reach, HEARD);
}
function reach(ev) {
  const x = Rows.at(ev.target);
  if (!x) return;
  const afresh = Rows.adopt(x);
  Rows.done();
  if (!afresh) return;
  // The focus moved with its row (`keep`), whose control heard its own arrive. No ancestor takes for its own an act
  // that a control of the row would have kept: the row has left the document, so `closest` looks no further than it.
  const focus = ev.type === 'focusin';
  if (!focus && !(LOST.has(ev.type) && ev.target.closest?.('[data-exact-on]'))) return;
  ev.stopImmediatePropagation();
  if (!(focus && afresh.get(ev.target))) say(`document: ${ev.type === 'input' ? 'an' : 'a'} ${ev.type} was dropped (its row was built afresh)`);
}
