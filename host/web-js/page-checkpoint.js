// A rendered page's checkpoint, what its reader did before the runtime ran, and what they do on a row that waits for
// its adoption slice (LLP 1048.000 D6, LLP 1048.001 D5): linked by a page whose plan renders a document (build.mjs), as
// only such a page carries any of them.
import { checkpointFaults } from '../web/faults.js';
import { clickFromInput, isInputClick } from './navigation.js';
import { documents } from './mount.js';
import { say } from './rt.js';
import { canonical } from './route-pattern.js';
import { clock, agentMode } from './clock.js';

documents({ read, early, hear, held: x => (x ? x === Held : !!Held), refocus });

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
  const shown = taps.filter(t => t.type !== 'click').map(t => [t.target, { type: t.target.type, value: t.target.value, checked: t.target.checked }]);
  // Replayed once, in order, on the same elements (LLP 1048.001 D5), each edited control first showing what the reader
  // left in it. Its row, if it waits for a slice, is adopted first, so adoption doesn't write over it; where that
  // builds the row afresh, the act is the same control's in the new row (`same`). One whose element is gone, with
  // another location's document, an abandoned one or a row that no longer has the control, is dropped.
  return () => {
    const afresh = taps.map(t => rows.at(t.target)).map(x => x && rows.adopt(x)).filter(Boolean),
      now = e => {
        const swap = afresh.find(([old]) => old.contains(e));
        return swap ? same(swap, e) : e;
      };
    for (const [e, left] of shown) if (now(e)?.isConnected) carry(left, now(e));
    for (const t of taps) {
      const to = now(t.target);
      if (!to?.isConnected) say(`document: an early ${t.type} was dropped (its element is gone)`);
      else if (t.type === 'click') clickFromInput(to, capturedPress(t));
      else to.dispatchEvent(new Event(t.type, { bubbles: true }));
    }
  };
}
/** What the reader left in the control `from`, shown by `to`. */
function carry(from, to) {
  if (from.type === 'checkbox' || from.type === 'radio') to.checked = from.checked;
  else if (from.type !== 'file') to.value = from.value;
}
// What makes a control the same one in a row built afresh (LLP 1048.001 D5): its tag, the events it hears, its
// identifying attributes and its text, a field's text being the reader's.
const NAMES = ['data-exact-on', 'id', 'data-testid', 'href', 'type', 'name', 'role', 'aria-label'];
const named = e => JSON.stringify([e.localName, NAMES.map(k => e.getAttribute(k)), e.matches('input, textarea, select') ? '' : e.textContent]);
/** `node`'s place in a row built afresh, or null: `old` is the element replaced, `first` and `last` the new row's
 * nodes (mount.js `adoptLazy`). The row's own element is the new row's where it has the tag and hears the events: a
 * waiting row is one element, the same node of the plan under the same key. A control inside is the one of the same
 * name (`named`) at the same place among those of that name, and only where both rows hold as many, so no act reaches
 * another control that took its position. An element inside a control is the one at the same place inside it, as in a
 * boot page's swap (host/render/src/direct.rs `boot_swap_js`). */
function same([old, first, last], node) {
  const heard = node.closest('[data-exact-on]'),
    control = heard && old.contains(heard) ? heard : node,
    on = e => `${e.localName} ${e.getAttribute('data-exact-on')}`;
  let to = null;
  if (control === old) to = first === last && on(first) === on(old) ? first : null;
  else {
    const name = named(control),
      like = (from, till) => {
        const out = [];
        for (let n = from; n; n = n === till ? null : n.nextSibling)
          if (n.nodeType === 1) out.push(...[n, ...n.querySelectorAll(control.localName)].filter(e => e.localName === control.localName && named(e) === name));
        return out;
      },
      was = like(old, old),
      now = like(first, last);
    if (was.length === now.length) to = now[was.indexOf(control)];
  }
  const path = [];
  for (let e = node; e !== control; e = e.parentElement) path.unshift([...e.parentNode.children].indexOf(e));
  for (const i of path) to = to?.children[i];
  return to ?? null;
}
/** The focus a row held, moved as the row is built afresh to the same control, with its selection. */
function refocus(swap, focused) {
  const to = same(swap, focused);
  if (!to) return;
  to.focus({ preventScroll: true });
  select(focused, to);
}
function select(from, to) {
  try {
    if (typeof from.selectionStart === 'number') to.setSelectionRange(from.selectionStart, from.selectionEnd, from.selectionDirection);
  } catch {}
}
// The reader's acts on a row that waits for its adoption slice (mount.js, "Adoption in slices"): the row adopts before
// the event reaches it. A row that is no longer the plan's projection is stale: adopting it builds it afresh, which
// replaces the elements the event is on its way to, so a click or an edit goes to the same control of the new row
// (`moved`). Chromium and WebKit send no click to a press whose target has left the document, and a key's click comes
// only from the element its keydown reached. So a press or a key leaves a stale row as rendered until the click or the
// edit that follows, or until it ends without one (`hold`).
const ACTS = ['pointerdown', 'mousedown', 'touchstart', 'click', 'keydown', 'beforeinput', 'input', 'change', 'focusin'],
  HOLDS = new Set(['pointerdown', 'mousedown', 'touchstart', 'keydown']),
  HOLD_ENDS = ['pointerup', 'pointercancel', 'keyup'];
let Rows = null,
  // The stale row a press or a key is on
  Held = null;
/** Hear the reader's acts on the waiting `rows` under `root`; with no rows, hear them no more. Passive where a press
 * begins: a waiting row must never make the page's touches wait for script. A click moved to a row built afresh is
 * cancelled where it was. */
function hear(root, rows) {
  Rows = rows;
  for (const t of ACTS) root?.[rows ? 'addEventListener' : 'removeEventListener'](t, act, { capture: true, passive: HOLDS.has(t) });
}
function act(ev) {
  const x = Rows.at(ev.target);
  if (!x) return;
  // `beforeinput` is followed by its `input`; a held press's own focus is no new act.
  const holds = HOLDS.has(ev.type),
    swap = Rows.adopt(x, holds || ev.type === 'beforeinput' || (ev.type === 'focusin' && Held === x));
  if (swap === false) return void (holds && hold(x));
  if (Held === x) unhold();
  // A focus moved with its row (`refocus`).
  if (swap && ev.type !== 'focusin') moved(ev, swap);
  Rows.done();
}
function hold(x) {
  if (Held === x) return;
  release();
  Held = x;
  for (const t of HOLD_ENDS) addEventListener(t, holdEnded, true);
}
function unhold() {
  Held = null;
  for (const t of HOLD_ENDS) removeEventListener(t, holdEnded, true);
}
// The press's click, where the browser sends one, comes before this task.
const holdEnded = () => {
  const x = Held;
  setTimeout(() => Held === x && release());
};
function release() {
  const x = Held;
  if (!x) return;
  unhold();
  Rows.adopt(x);
  Rows.done();
}
/** A click or an edit under way to a waiting row that adopting built afresh (`swap`, mount.js `adoptLazy`). What a
 * control of the row hears goes to the same control of the new row instead, as an early act does, and is dropped where
 * the row has none; any other event goes on to the row's ancestors. A click on a link inside a pressable is the
 * link's, which the router took before the row adopted (events.js `onPress`). */
function moved(ev, swap) {
  const at = ev.target,
    control = at.closest?.('[data-exact-on]'),
    link = at.closest?.('a[href]');
  if (!control || !swap[0].contains(control) || (link && link !== control && control.contains(link))) return;
  ev.stopImmediatePropagation();
  ev.preventDefault();
  const to = same(swap, at);
  if (!to) return say(`document: a ${ev.type} was dropped (its row was built afresh without its control)`);
  if (ev.type === 'click') return clickFromInput(to, ev.isTrusted || isInputClick(ev));
  carry(at, to);
  if (document.activeElement === to) select(at, to);
  to.dispatchEvent(new Event(ev.type, { bubbles: true }));
}
