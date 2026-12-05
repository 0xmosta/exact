// A button its author filled says so (`data-exact-said~="background-color"`,
// LLP 1129 D1: neutral.css's hover is then a wash of its own ink), as
// element.rs writes it for a fill known when the page is compiled. A fill the
// author bound (`background-color=theme.card`) is known only on the page: when
// the pointer comes over, presses or clicks a `button` that is not a platform
// control (`data-button-style`), and when the scheme changes under one hovered,
// its own inline fill is read as the page resolves it and the word follows it.
// Imported by an app's module only when its plan has such a button (exact-web-js `commands.rs`, LLP 1047.002 D1).
import { Hooks } from "./rt.js";
import { alpha, halves } from "./said.js";

// element.rs's rule for `light-dark()`: filled when either half is. A half written as a token is taken as filled.
const clearHalf = h => /^\s*transparent\s*$/i.test(h) || /^\s*#(?:[0-9a-f]{3}0|[0-9a-f]{6}00)\s*$/i.test(h) || alpha(h.trim()) === 0;
function sayFill(e) {
  const v = e.style.getPropertyValue('background-color');
  // Never bound: element.rs said what was written. A binding's write is kept in `$css` (tree.js `css`), adoption's too.
  if (!v && !e.$saidBound && !(e.$css && 'background-color' in e.$css)) return;
  const words = (e.getAttribute('data-exact-said') ?? '').split(' ').filter(w => w && w !== 'background-color');
  const pair = v && halves(v);
  if (v && (pair ? !pair.every(clearHalf) : alpha(getComputedStyle(e).backgroundColor) > 0)) words.unshift('background-color');
  e.$saidBound = !!v;
  const said = words.join(' ');
  if (said !== (e.getAttribute('data-exact-said') ?? '')) { if (said) e.setAttribute('data-exact-said', said); else e.removeAttribute('data-exact-said'); }
}
// A renderer that holds a bound fill's value says the fill in front of a button's other words, as `sayFill` does, and
// adoption keeps that list.
Hooks.said = (e, words) => e.localName === 'button' && e.getAttribute('data-exact-said') === 'background-color ' + words;
const near = t => t?.closest?.('button:not([data-button-style])');
const hovered = () => { for (const b of document.querySelectorAll('button:not([data-button-style]):hover')) sayFill(b); };
if (typeof document !== 'undefined' && document.addEventListener) {
  // A press can change the fill it hovers: read again once the press's own commit has landed.
  for (const kind of ['pointerover', 'pointerdown', 'click']) document.addEventListener(kind, ev => { const b = near(ev.target); if (b) { sayFill(b); requestAnimationFrame(() => sayFill(b)); } }, true);
  globalThis.matchMedia?.('(prefers-color-scheme: dark)').addEventListener?.('change', hovered);
  // A page adopted under a resting pointer.
  queueMicrotask(hovered);
}
