// @ref LLP 1078 D6 (amended 2026-11-30) — a fold moves a split's columns on UIKit's spring. The projection places each
// column's edge: the list's end, the detail's start, and the start of the pane that shows while nothing is selected.
// Where a fold moved one and the window kept its size, the edge springs from where it showed to its new place, as
// UIKit's columns do as an iPhone Duo folds and opens. A resize places it at once, as it places every layout (LLP 1063
// D6), and so does Reduce Motion.
import { fold } from "./environment.js";

/** Each edge's last place: where the projection put it, the fold's segments then, and the window's size. */
const placed = new WeakMap();
/** The moves that start at the next animation frame: each edge's distance from where it showed, held inline. */
const held = new Map();
let frame = 0, registered = false;
const MOVE = "exact-split-move";
/** UIKit's spring for a split's columns as the iPhone Duo folds and opens (iOS 27.1, filmed at 60 frames a second, which
 * it fits to a point RMS): critically damped at √439 a second, 62% of the way at 0.1 s, 92% at 0.2 s and 98.6% at 0.3 s,
 * the spring Duo Lab's panes take (`foldSpring`, `-exact-spring(439, 41.9, 1)`). Its `linear()` easing is sampled at
 * 60 Hz until a ten-thousandth of the move is left. */
const SPRING = (() => {
  const w = Math.sqrt(439), left = (t) => (1 + w * t) * Math.exp(-w * t);
  let frames = 1;
  while (left(frames / 60) > 1e-4) {
    frames++;
  }
  const stops = Array.from({ length: frames }, (_, i) => `${+(1 - left(i / 60)).toFixed(5)} ${+(i / frames * 100).toFixed(3)}%`);
  return { duration: frames / 60 * 1000, easing: `linear(${[...stops, "1 100%"].join(", ")})` };
})();

/** The projection placed `el`'s edge `at` pixels from the inline start of its containing block, or `el` is a column no
 * more (null). The shell shows the edge `--exact-split-move` from its place. A move springs that from the old place's
 * distance to 0, added to the moves under way, so a fold turned back mid-move keeps its speed. A page out of sight
 * places the edge at once, since it has no frame to start a move in until it is seen again. */
export function placeEdge(el, at) {
  if (at === null) {
    if (placed.delete(el)) {
      held.delete(el) && el.style.removeProperty("--exact-split-move");
      for (const move of el.getAnimations?.() ?? []) {
        if (move.id === MOVE) {
          move.cancel();
        }
      }
    }
    return;
  }
  const was = placed.get(el), now = { at, fold: JSON.stringify(fold().rects), width: innerWidth, height: innerHeight };
  placed.set(el, now);
  if (was && was.at !== at && was.fold !== now.fold && was.width === now.width && was.height === now.height && typeof el.animate === "function" && document.visibilityState === "visible" && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
    hold(el, (held.get(el) ?? 0) + was.at - at);
  }
}

/** Holds `el`'s edge `by` pixels from its place until its move starts, at the next animation frame. A fold reaches the
 * projection in a media query's `change` event, which WebKit dispatches in a frame's rendering steps, and a move WebKit
 * starts there is missing from that frame, which paints the edge at its new place (Playwright's WebKit; Safari on the
 * iPhone Duo simulator, iOS 27.1). One started in the frame's animation frame callbacks is in it. A hold made while
 * another waits for that frame adds to it, and the frame starts them all. */
function hold(el, by) {
  if (!registered) {
    register();
  }
  held.set(el, by);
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
  for (const [el, by] of held) {
    el.style.removeProperty("--exact-split-move");
    el.animate({ "--exact-split-move": [`${by}px`, "0px"] }, { ...SPRING, composite: "add", id: MOVE });
  }
  held.clear();
}
