// @ref LLP 1078 D6 (amended 2026-11-30) — a fold moves a split's columns on UIKit's spring. The projection places each
// column's edge: the list's end, the detail's start, and the start of the pane that shows while nothing is selected.
// Where a fold moved one and the window kept its size, the edge springs from where it showed to its new place, as
// UIKit's columns do as an iPhone Duo folds and opens. A resize places it at once, as it places every layout (LLP 1063
// D6), and so does Reduce Motion. The route that asks for the split says otherwise with its `-exact-layout-transition`,
// as it would of its own layout: `0s` places the columns at once, and a curve moves them on it.
import { fold } from "./environment.js";

/** Each edge's last place: where the projection put it, the fold's segments then, and the window's size. */
const placed = new WeakMap();
/** The moves that start at the next animation frame: each edge's distance from where it showed, held inline, and the
 * move's timing. */
const held = new Map();
let frame = 0, registered = false;
const MOVE = "exact-split-move";
let springTiming;
/** UIKit's spring for a split's columns as the iPhone Duo folds and opens (iOS 27.1, filmed at 60 frames a second, which
 * it fits to a point RMS): critically damped at √439 a second, 62% of the way at 0.1 s, 92% at 0.2 s and 98.6% at 0.3 s,
 * the spring Duo Lab's panes take (`foldSpring`, `-exact-spring(439, 41.9, 1)`). Its `linear()` easing is sampled at
 * 60 Hz until a ten-thousandth of the move is left. */
function makeSpring() {
  const w = Math.sqrt(439), left = (t) => (1 + w * t) * Math.exp(-w * t);
  let frames = 1;
  while (left(frames / 60) > 1e-4) {
    frames++;
  }
  const stops = Array.from({ length: frames }, (_, i) => `${+(1 - left(i / 60)).toFixed(5)} ${+(i / frames * 100).toFixed(3)}%`);
  return { duration: frames / 60 * 1000, easing: `linear(${[...stops, "1 100%"].join(", ")})` };
}

/** The projection placed `el`'s edge `at` pixels from the inline start of its containing block, or `el` is a column no
 * more (null); `route` asks for the split. The shell shows the edge `--exact-split-move` from its place. A move takes
 * that from the old place's distance to 0 on the move's curve (`curve`): a spring's adds to the moves under way, so a
 * fold turned back mid-move keeps its speed, and an easing's starts again from where the edge shows. A page out of
 * sight places the edge at once, since it has no frame to start a move in until it is seen again. */
export function placeEdge(el, at, route) {
  if (at === null) {
    if (placed.delete(el)) {
      cancel(el);
    }
    return;
  }
  const was = placed.get(el), now = { at, fold: JSON.stringify(fold().rects), width: innerWidth, height: innerHeight };
  placed.set(el, now);
  const move = was && was.at !== at && was.fold !== now.fold && was.width === now.width && was.height === now.height && typeof el.animate === "function" && document.visibilityState === "visible" && !matchMedia("(prefers-reduced-motion: reduce)").matches ? curve(route) : null;
  if (move?.adds) {
    hold(el, (held.get(el)?.by ?? 0) + was.at - at, move);
  } else if (move) {
    // From where the edge shows, its moves under way and any held ended
    const shown = parseFloat(getComputedStyle(el).getPropertyValue("--exact-split-move")) || 0;
    cancel(el);
    hold(el, shown + was.at - at, move);
  }
}

/** The move `route`'s `-exact-layout-transition` asks of its split's columns: `{ timing, adds }`, or null for none.
 * Unsaid (no row, as `none` is written), or a curve the browser refuses, which presence also takes as no row, UIKit's
 * spring; one of no time, none; else its timing, `<ms> <delay ms> [spring] <easing>`, as presence reads a box's
 * (presence-glue.js `row`). */
function curve(route) {
  const text = route?.style.getPropertyValue("--exact-layout-transition").trim();
  const [ms, delay, ...words] = text ? text.split(" ") : [], adds = words[0] === "spring";
  const timing = { duration: Number(ms), delay: Number(delay), easing: words.slice(adds ? 1 : 0).join(" "), fill: "backwards" };
  try {
    new KeyframeEffect(null, null, timing);
  } catch {
    return { timing: springTiming ??= makeSpring(), adds: true };
  }
  return timing.duration + timing.delay > 0 ? { timing, adds } : null;
}

/** Ends `el`'s moves under way and lets go of its held one. */
function cancel(el) {
  held.delete(el) && el.style.removeProperty("--exact-split-move");
  for (const move of el.getAnimations?.() ?? []) {
    if (move.id === MOVE) {
      move.cancel();
    }
  }
}

/** Holds `el`'s edge `by` pixels from its place until its move starts, at the next animation frame. A fold reaches the
 * projection in a media query's `change` event, which WebKit dispatches in a frame's rendering steps, and a move WebKit
 * starts there is missing from that frame, which paints the edge at its new place (Playwright's WebKit; Safari on the
 * iPhone Duo simulator, iOS 27.1). One started in the frame's animation frame callbacks is in it. A hold made while
 * another waits for that frame adds to it, and the frame starts them all. */
function hold(el, by, move) {
  if (!registered) {
    register();
  }
  held.set(el, { by, move });
  el.style.setProperty("--exact-split-move", `${by}px`);
  frame ||= requestAnimationFrame(start);
}

/** Registers the move as a length, which an animation interpolates and adds; the shell gives it 0 on each column and
 * pane. */
function register() {
  registered = true;
  try {
    globalThis.CSS?.registerProperty?.({ name: "--exact-split-move", syntax: "<length>", inherits: true, initialValue: "0px" });
  } catch {
    // registered already, by another copy of this module (the agent's)
  }
}

function start() {
  frame = 0;
  for (const [el, { by, move }] of held) {
    el.style.removeProperty("--exact-split-move");
    el.animate({ "--exact-split-move": [`${by}px`, "0px"] }, { ...move.timing, composite: "add", id: MOVE });
  }
  held.clear();
}
