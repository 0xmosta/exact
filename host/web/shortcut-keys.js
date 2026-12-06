// Declared `aria-keyshortcuts` matching, layer selection, and WAI-ARIA radio-group keyboard handling for input-glue.js.
// Tree-shaken when `SHORTCUTS` or `RADIO_GROUPS` is rewritten false on the JS target (left-out.test.mjs).
import { clickFromInput, openLayers, shortcutKeyboard, viewChildren, viewParent } from "./navigation.js";

const shortcutKeys = /* @__PURE__ */ new Set([
  "Enter", "Tab", "Escape", "Backspace", "Delete", "Insert",
  "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown",
]);
const arrowKeys = /* @__PURE__ */ new Set([
  "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown",
]);
const usCodes = /* @__PURE__ */ "Backquote Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal BracketLeft BracketRight Backslash Semicolon Quote Comma Period Slash".split(" ");
// Read reflected popover state from HTMLElement.prototype so a <form> control named "popover" cannot shadow it.
const popoverGetter = /* @__PURE__ */ (() =>
  globalThis.HTMLElement?.prototype && Object.getOwnPropertyDescriptor(HTMLElement.prototype, "popover")?.get
)();
// Narrow `editing` to text inputs/editors, never checkbox/radio/range/button controls.
const EDITING = "textarea, input:not([type=checkbox i]):not([type=radio i]):not([type=range i]):not([type=button i]):not([type=submit i]):not([type=reset i]):not([type=file i]):not([type=image i]):not([type=color i]):not([type=hidden i]), [role=textbox], [role=searchbox], [role=combobox]";
// Non-text controls that consume Arrow/Home/End/PageUp/PageDown keys.
const ARROW_CONTROL = "input[type=range i], input[type=radio i], select, [role=slider], [role=spinbutton], [role=radio], [role=tab], [role=option], [role=treeitem]";
const ACTIVATES = "button, a[href], summary, input[type=checkbox], input[type=radio], [data-exact-on~=press]";

/**
 * Physical-key fallback for chords whose key differs from `event.key`:
 * 1. `Shift+Digit0..9` (`Shift+1` typing `!` matches `Shift+1` on every layout).
 * 2. Option/Alt chords outside text fields and `Meta+Alt+*` (when Option yields
 *    `"Dead"` or non-ASCII on macOS, never under Windows/Linux `AltGr`).
 * 3. Non-Latin, non-Alt keys (`ㅠ` on `KeyB`, Russian, Greek); Latin letters
 *    stay logical so `Control+Z` never double-fires on QWERTZ/AZERTY.
 */
function physicalKeys(e, editing, altGraph) {
  const out = [];
  const code = typeof e.code === "string" ? e.code : "";
  if (e.shiftKey && /^Digit[0-9]$/.test(code)) out.push(code.slice(5));
  const singleNonAscii = typeof e.key === "string" && [...e.key].length === 1 && /[^\x00-\x7f]/.test(e.key);
  const optionFallback = e.altKey && !altGraph && (!editing || e.metaKey) && (e.key === "Dead" || singleNonAscii);
  const nonLatin = !e.altKey && singleNonAscii && !/\p{Script=Latin}/u.test(e.key);
  if (optionFallback || nonLatin) {
    if (/^Key[A-Z]$/.test(code)) {
      out.push(code.slice(3).toLowerCase());
    } else if (optionFallback && /^Digit[0-9]$/.test(code)) {
      out.push(code.slice(5));
    } else {
      const at = usCodes.indexOf(code);
      if (at >= 0) out.push((e.shiftKey ? "~!@#$%^&*()_+{}|:\"<>?" : "`1234567890-=[]\\;',./")[at]);
    }
  }
  return out;
}

export function performShortcut(event, root, inertAncestor, backButton, focus = document.activeElement) {
  const path = event.composedPath?.() ?? [];
  const editing = path.some(el => el?.isContentEditable || el?.matches?.(EDITING));
  // Windows/Linux AltGr arrives as AltGraph or Control+Alt without Meta.
  const altGraph = event.getModifierState?.("AltGraph") === true
    || (event.ctrlKey && event.altKey && !event.metaKey && shortcutKeyboard() !== 1);
  if (!event.metaKey && !event.ctrlKey && !event.altKey && arrowKeys.has(event.key)) {
    const onArrowControl = el => el?.matches?.(ARROW_CONTROL) || el?.closest?.("[role=menu],[role=menubar]") != null;
    if (onArrowControl(focus) || path.some(onArrowControl)) return false;
  }
  const physical = physicalKeys(event, editing, altGraph);
  const matches = (chord) => {
    const parts = chord.split("+");
    let key;
    if (chord === "+") { key = "Plus"; parts.length = 0; }
    else if (parts.length >= 3 && parts.slice(-2).every(p => p === "")) { key = "Plus"; parts.splice(-2); }
    else key = parts.pop();
    if (key === "Plus") key = "+";
    if (key === "Space") key = " ";
    const modifiers = new Set(parts);
    if (editing && key !== "Escape" && (altGraph || (!modifiers.has("Meta") && !modifiers.has("Control")))) return false;
    return (key?.length === 1 || shortcutKeys.has(key) || /^F([1-9]|[12][0-9]|3[0-5])$/.test(key))
      && [...modifiers].every(m => ["Meta", "Control", "Alt", "Shift"].includes(m))
      && event.metaKey === modifiers.has("Meta") && event.ctrlKey === modifiers.has("Control")
      && event.altKey === modifiers.has("Alt") && event.shiftKey === modifiers.has("Shift")
      && (event.key?.toLowerCase() === key.toLowerCase() || physical.includes(key.toLowerCase()));
  };
  const { layers, popovers } = openLayers();
  const ariaModal = [...root.querySelectorAll('[aria-modal="true"]')].findLast(m =>
    (!layers || layers.some(l => l.contains(m))) && m.getClientRects().length && !inertAncestor(m) && getComputedStyle(m).visibility === "visible");
  const activePopovers = ariaModal ? popovers.filter(p => ariaModal.contains(p)) : popovers;
  const orderOf = (p, i) => (p.exactOpened ?? 0) * 65536 + i + 1;
  const plainEscape = event.key === "Escape" && !(event.metaKey || event.ctrlKey || event.altKey || event.shiftKey);
  let autoFloor = 0;
  if (plainEscape) {
    for (let i = 0; i < activePopovers.length; i++) {
      const p = activePopovers[i];
      const mode = popoverGetter ? popoverGetter.call(p) : p.popover;
      if (mode === "auto" || mode === "hint") autoFloor = Math.max(autoFloor, orderOf(p, i));
    }
  }
  const activates = focus?.matches?.(ACTIVATES);
  let best = null, bestTarget = null, bestRank = -1;
  for (const el of root.querySelectorAll("button[aria-keyshortcuts]")) {
    if (ariaModal ? !ariaModal.contains(el) : layers && !layers.some(l => l.contains(el))) continue;
    if (activates && focus !== el && (event.key === "Enter" || event.key === " ") && !(event.metaKey || event.ctrlKey || event.altKey || event.shiftKey)) continue;
    const target = backButton(el) ?? el;
    if (!target.isConnected || !(target.getClientRects().length || target.getAttribute("data-exact-bar-back") === "") || inertAncestor(el) || getComputedStyle(target).visibility !== "visible") continue;
    if (!(el.getAttribute("aria-keyshortcuts") ?? "").split(/\s+/).some(matches)) continue;
    let rank = 0;
    for (let i = 0; i < activePopovers.length; i++) {
      if (activePopovers[i].contains(el)) rank = Math.max(rank, orderOf(activePopovers[i], i));
    }
    if (plainEscape && autoFloor > 0 && rank < autoFloor) continue;
    if (rank > bestRank) { best = el; bestTarget = target; bestRank = rank; }
  }
  if (!best) return false;
  event.preventDefault();
  event.stopImmediatePropagation();
  if (!event.repeat && !best.disabled) clickFromInput(bestTarget, event.isTrusted);
  return true;
}

const replayedKeys = /* @__PURE__ */ new WeakSet();
/** The keys the capture script kept before the runtime ran (web-js/capture.js `keys`: each event with its composed
 * path), given to the rule as the page stands now, by the focus and the path each was pressed with. Any script can
 * write that list, so a record counts only as far as its event bears it out: a keydown, once, whose path starts at
 * the event's own target or in a shadow tree under it. A dispatched event has no path left and nothing to cancel, so
 * the rule gets a copy of what it reads. */
export function replayShortcuts(keys, root, inertAncestor, backButton) {
  const eventKey = Object.getOwnPropertyDescriptor(KeyboardEvent.prototype, "key").get; // throws for anything else
  const eventType = Object.getOwnPropertyDescriptor(Event.prototype, "type").get;
  const eventTarget = Object.getOwnPropertyDescriptor(Event.prototype, "target").get;
  const getRootNode = Node.prototype.getRootNode;
  const shadowHost = Object.getOwnPropertyDescriptor(ShadowRoot.prototype, "host").get;
  for (const kept of keys) {
    let event, path, focus, key;
    try {
      [event, path] = kept;
      key = eventKey.call(event);
      if (eventType.call(event) !== "keydown" || replayedKeys.has(event)) continue;
      focus = path?.[0];
      if (!(focus instanceof Element)) continue;
      const target = eventTarget.call(event);
      let at = focus;
      while (at !== target) {
        const tree = getRootNode.call(at);
        if (!(tree instanceof ShadowRoot)) break;
        at = shadowHost.call(tree);
      }
      if (at !== target) continue;
      path = Array.prototype.filter.call(path, node => node instanceof Node);
    } catch { continue; }
    replayedKeys.add(event);
    // Enter or Space that nothing cancelled stays with the control it was on, which the browser has clicked: pressing
    // its chord's button too would act twice.
    if ((key === "Enter" || key === " ") && !event.defaultPrevented && focus.matches(ACTIVATES)) continue;
    const { code, metaKey, ctrlKey, altKey, shiftKey, repeat } = event;
    performShortcut({
      key, code, metaKey, ctrlKey, altKey, shiftKey, repeat, isTrusted: event.isTrusted,
      getModifierState: name => event.getModifierState(name),
      composedPath: () => path,
      preventDefault() {},
      stopImmediatePropagation() {},
    }, root, inertAncestor, backButton, focus);
  }
}

/** @ref LLP 1116.004 D5.2 — a `radiogroup` of `radio`s, a value chosen from a few (the segmented
 * control the shell draws), keyed as WAI-ARIA's radio group and a native one: one Tab stop, its
 * checked eligible radio or else its first eligible one on entry, set as Tab goes down, before the browser moves the
 * focus; and the arrows move the choice, to the next or previous radio, wrapping and past
 * disabled ones (Left and Right mirrored right to left), focused and pressed. */
const radiosOf = group => viewChildren(group).filter(el => el.getAttribute?.("role") === "radio");
// Eligible as LLP 1166.000 D1 has it; the box test stands where a browser has no `checkVisibility`.
export const radioUsable = el => !el.disabled && el.getAttribute("aria-disabled") !== "true" && !el.closest("[inert]")
  && el.checkVisibility?.({ visibilityProperty: true }) !== false && el.getClientRects().length > 0;
// Both renderers keep authored updates here, even when the DOM already has roving's -1.
export const roveAllowed = el => {
  if (el.exactAuthoredTabIndex === undefined) el.exactAuthoredTabIndex = el.getAttribute("tabindex");
  return !(Number(el.exactAuthoredTabIndex) < 0);
};
export const rove = (all, stop) => {
  for (const r of all) if (roveAllowed(r)) r.tabIndex = r === stop ? 0 : -1;
};
export function radioStops(root) {
  for (const group of root.querySelectorAll('[role="radiogroup"]')) {
    const all = radiosOf(group), live = all.filter(r => radioUsable(r) && roveAllowed(r)), at = document.activeElement;
    rove(all, all.includes(at) ? at : live.find(r => r.getAttribute("aria-checked") === "true") ?? live[0]);
  }
}
/** An arrow on a radio group's radio moves its choice; whether it did. */
export function radioArrow(root, event) {
  const el = event.target, group = viewParent(el);
  if (el?.getAttribute?.("role") !== "radio" || group?.getAttribute?.("role") !== "radiogroup" || !root.contains(group)) return false;
  const rtl = getComputedStyle(group).direction === "rtl";
  const step = { ArrowDown: 1, ArrowUp: -1, ArrowRight: rtl ? -1 : 1, ArrowLeft: rtl ? 1 : -1 }[event.key];
  if (!step) return false;
  event.preventDefault();
  const all = radiosOf(group), live = all.filter(r => r === el || radioUsable(r));
  const next = live[(live.indexOf(el) + step + live.length) % live.length];
  if (next !== el) { rove(all, next); next.focus(); clickFromInput(next, event.isTrusted); }
  return true;
}
