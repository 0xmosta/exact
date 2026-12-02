// @ref LLP 1048.003 D4 — a route that fills the window scrolls the page. Where one route shows alone in the window, or a
// split's detail beside its list (r6), the scroller its bar follows (LLP 1115.000 D11.1) is the page's, as an authored
// `scroll document` is: the document scrolls, so the browser's own scroll bar runs at the window's edge (outside
// Safari's buttons beside a closed iPhone Duo or a split's detail on an open one), its toolbars collapse as the reader
// scrolls, and Safari shows HDR pictures, which it shows in standard range inside an inner scroller. The projection
// offers that scroller here; the runtime's marker makes it the page's unless the app writes or follows its own offsets
// (host/web-js/document-scroll.js `markDocument`).
import { barUnderKeys } from "./tab-bar.js";

/** Marks the scroller that is the page's in place of an authored `scroll document`. */
export const PAGE = "data-exact-page-scroller";
/** Marks a page route's bar and each box between it and the scroller, which the shell fixes to the window where they
 * were (`hold`). */
const HELD = "data-exact-page-held";
/** Marks the page route whose boxes are held, which keeps their room above the scroller (`--exact-page-room`). */
const HOLDS = "data-exact-page-holds";
/** Each top-level navigation root's offer from its last projection: `{ route, scroller, held, position }`, `held` the
 * boxes to hold (`measure`), null where the route does not lay out as the page's, `position` the route's own
 * (`ownPosition`). */
const offers = new Map();
/** The runtime's marker, which a projection that changed an offer runs again (`projected`), since a projection follows
 * a resize, a fold or a transition's end as well as a commit; and whether one changed since. */
let marker = null, changed = false;
/** The offer whose boxes are held, what places them and keeps their room, the room it keeps, and the observer that
 * places them again as they resize. */
let holding = null, place = null, room = 0, resized = null;
/** Each inner scroller's place as it last scrolled, kept once a navigation root is offered for. A resize that ends a
 * split lays the detail column out at the new width before the projection makes its scroller the page's, and the
 * browser moves the column's offset there (WebKit to its end), so the page takes the place the reader left instead. */
const places = new WeakMap();
let watching = false;

/** The place `el` last scrolled to, or where it is. */
export const placeOf = (el) => places.get(el) ?? [el.scrollLeft, el.scrollTop];
/** `el` was moved to `at` without its scroll yet heard. */
export const keepPlace = (el, at) => places.set(el, at);

/** Runs `mark` after each projection that changed an offer. */
export function onPageOffer(mark) {
  marker = mark;
}

/** The projection has ended. */
export function projected() {
  if (changed) {
    changed = false;
    marker?.();
  }
}

/** The scroller a route's bar follows: the one `navigationScroll` names, else the shallowest under the route that
 * scrolls up and down, eight levels at most, outside its popovers and dialogs, which show in the top layer. The page's
 * scroller is still the route's, though the document scrolls it. */
export function routeScroller(route) {
  const scrolls = (el) => el.hasAttribute(PAGE) || /^(auto|scroll)$/.test(getComputedStyle(el).overflowY), named = route.getAttribute("data-navigationscroll");
  if (named) {
    return [...route.querySelectorAll(`[id="${CSS.escape(named)}"]`)].find(scrolls) ?? null;
  }
  let level = [route];
  for (let depth = 0; depth < 8 && level.length && level.length <= 256; depth++) {
    const hit = level.find(scrolls);
    if (hit) {
      return hit;
    }
    level = level.flatMap((el) => getComputedStyle(el).display === "none" ? [] : [...el.children].filter((child) => !child.hasAttribute("popover") && child.localName !== "dialog"));
  }
  return null;
}

/** The scroller whose offset a route's bar reads (presenter/bars.rs `content_scroller`): the document's while the
 * route's own is the page's. */
export function contentScroller(route) {
  const scroller = routeScroller(route);
  return scroller?.hasAttribute(PAGE) ? document.scrollingElement : scroller;
}

/** `nav`'s selected stack shows `route` alone in the window from `start` pixels in from the window's inline start (a
 * split's detail beside its list, which the shell pins to the window while the detail scrolls the page), or no route so
 * (null: an empty split, or nothing framed). Only a navigation root that no route holds offers one: a stack inside a
 * route scrolls inside it. Nothing is offered where no runtime makes an offer the page's (the wasm runtime's), or
 * without layout (the server's renderer). */
export function offerPage(nav, route, start = 0) {
  if (!marker || typeof nav.getBoundingClientRect !== "function" || nav.parentElement?.closest("[navigationKey]")) {
    return;
  }
  if (!watching) {
    watching = true;
    addEventListener("scroll", (event) => event.target.nodeType === 1 && !event.target.hasAttribute(PAGE) && places.set(event.target, [event.target.scrollLeft, event.target.scrollTop]), { capture: true, passive: true });
  }
  // The keys cover the root's bar where it stands in the window, under the route (tab-bar.js), so no route shows alone;
  // one that does fill the window is offered by the first projection after the keys go
  const scroller = route && !barUnderKeys(nav) && routeScroller(route), was = offers.get(nav);
  // A scroller the author marked, `scroll document` or not, is the author's
  if (!scroller || scroller.hasAttribute("data-scrolldocument")) {
    changed ||= !!was;
    offers.delete(nav);
    return;
  }
  // Measures a scroller that is not the page's yet: as the page's, it is as tall as its content, and stays so
  if (!scroller.hasAttribute(PAGE) || was?.scroller !== scroller) {
    const offer = { route, scroller, held: measure(route, scroller, start), position: was?.route === route ? was.position : getComputedStyle(route).position };
    changed ||= was?.route !== route || was.scroller !== scroller || !was.held !== !offer.held;
    offers.set(nav, offer);
  }
}

/** The position `route`'s own styles give it. The route that scrolls the page is in flow while it does (the shell's
 * `data-exact-frame` rule), so it is the one it had when it was offered, which decides, as it would without the page,
 * whether the route's stack splits as the window widens (routes.js `splitOf`). */
export function ownPosition(route) {
  return holding?.route === route ? holding.position : getComputedStyle(route).position;
}

/** The offer to make the page's, `{ route, scroller }`, unless the app owns its scroller's offsets (`owns`). */
export function pageOffer(owns) {
  let found = null;
  for (const [nav, offer] of offers) {
    if (!nav.isConnected) {
      offers.delete(nav);
    } else if (!found && offer.held && offer.route.isConnected && offer.scroller.isConnected && !owns(offer.scroller)) {
      found = offer;
    }
  }
  return found;
}

/** Holds the boxes of the offer the page now scrolls (null for none), once the page lays it out as the page's, and lets
 * go of those of an offer before it. */
export function holdPage(offer) {
  if (offer !== holding) {
    hold(offer);
  }
}

/** The boxes the route holds, where it lays out as the page's (else null): `{ boxes, top, above }`, each box `{ el, top,
 * above, left, right }`. It does where it fills the window from `start` in, and its scroller spans the route and ends
 * at its bottom, scrolling up and down only (its computed `overflow-x` is `auto` whenever it scrolls up and down, so
 * its content says), so the document scrolling it lays out what the inner scroller did. Beside the scroller the route
 * holds its bar, which stays at the window's top, and boxes in flow above the scroller, which stay under the bar where
 * they were; it leaves boxes fixed to the window or showing nothing. The bar is the shell's sticky header, which a
 * clear bar lays over the scroller's top, or a header in flow above the scroller, as one with a material is (the
 * compiler makes it `position: relative`, LLP 1074 T1). Anything else would scroll away with the page, or end at its
 * end. Each box's `top` is its place from the route's top and `above` the boxes whose heights move it, as the
 * scroller's `top` and `above` are; `left` and `right` are the edges of the box it lies in, from the route's. The
 * window is the root, or the viewport while the page scrolls, since the root then grows with the page. */
function measure(route, scroller, start) {
  const root = document.getElementById("exact-root"), html = document.documentElement;
  if (!root) {
    return null;
  }
  const w = html.hasAttribute("data-scrolldocument") ? { left: 0, top: 0, right: html.clientWidth, bottom: html.clientHeight } : root.getBoundingClientRect();
  const r = route.getBoundingClientRect(), s = scroller.getBoundingClientRect(), style = getComputedStyle(scroller);
  const header = [...route.children].find((child) => child.localName === "header");
  const near = (a, b) => Math.abs(a - b) < 1, rtl = getComputedStyle(route).direction === "rtl";
  if (!(near(r.left, w.left + (rtl ? 0 : start)) && near(r.top, w.top) && near(r.right, w.right - (rtl ? start : 0)) && near(r.bottom, w.bottom)
    && near(s.left, r.left) && near(s.right, r.right) && near(s.bottom, r.bottom)
    && style.overflowX !== "scroll" && scroller.scrollWidth <= scroller.clientWidth + 1 && style.scrollSnapType === "none")) {
    return null;
  }
  const bar = header && getComputedStyle(header).position;
  const boxes = [];
  const add = (el) => {
    const within = el.parentElement, edges = within.getBoundingClientRect(), own = getComputedStyle(within);
    boxes.push({
      el,
      top: el.getBoundingClientRect().top - r.top,
      left: edges.left + parseFloat(own.borderLeftWidth) + parseFloat(own.paddingLeft) - r.left,
      right: r.right - edges.right + parseFloat(own.borderRightWidth) + parseFloat(own.paddingRight),
    });
  };
  if (bar === "sticky") {
    add(header);
  }
  for (let a = scroller; a !== route; a = a.parentElement) {
    for (const beside of a.parentElement.children) {
      const box = beside.getBoundingClientRect(), position = getComputedStyle(beside).position;
      if (beside === a || (beside === header && bar === "sticky") || !box.width || !box.height || position === "fixed") {
        continue;
      }
      if (box.bottom > s.top + 1 || position === "absolute") {
        return null;
      }
      add(beside);
    }
  }
  const sizes = (top) => boxes.filter((box) => box.top < top).map(({ el }) => [el, el.offsetHeight]);
  for (const box of boxes) {
    box.above = sizes(box.top);
  }
  return { boxes, top: s.top - r.top, above: sizes(Infinity), rtl };
}

/** Holds the boxes of `offer` (null for none) fixed to the window, each at its place under the bar (`--exact-page-top`),
 * moved by as much as the boxes above it have grown since, and between the inline edges of the box it lies in, which
 * follow the route's start (`--exact-page-start`, a split's detail column's); the bar's start is the window's, where
 * the shell reaches it under a split's list so that Safari colors its toolbar from it. Fixed, not sticky: while Safari
 * pulls the page past its end, WebKit drops the backing store of each layer that is not fixed and falls outside the
 * rect it then draws, which blanked a sticky bar for several frames (iPhone Duo simulator, iOS 27.1; WebKit bug 298709,
 * whose fix was reverted for its memory cost, bug 301145). A transform on the route, which no shell motion writes,
 * would carry them with it. The route keeps their room in flow above the scroller (`--exact-page-room`): as much as
 * places the scroller where it was, moved by as much as the boxes have grown. */
function hold(offer) {
  for (const { el } of holding?.held.boxes ?? []) {
    el.removeAttribute(HELD);
    for (const name of ["--exact-page-top", "--exact-page-left", "--exact-page-right"]) {
      el.style.removeProperty(name);
    }
  }
  holding?.route.removeAttribute(HOLDS);
  holding?.route.style.removeProperty("--exact-page-room");
  resized?.disconnect();
  holding = offer;
  place = null;
  room = 0;
  if (!offer?.held.boxes.length) {
    return;
  }
  const { route, scroller, held } = offer;
  for (const { el, left, right } of held.boxes) {
    const start = el.parentElement === route && el.localName === "header" ? "0px" : "var(--exact-page-start, 0px)";
    el.setAttribute(HELD, "");
    el.style.setProperty("--exact-page-left", held.rtl ? `${left}px` : `calc(${start} + ${left}px)`);
    el.style.setProperty("--exact-page-right", held.rtl ? `calc(${start} + ${right}px)` : `${right}px`);
  }
  route.setAttribute(HOLDS, "");
  route.style.setProperty("--exact-page-room", "0px");
  place = () => {
    const grown = (above) => above.reduce((by, [el, height]) => by + el.offsetHeight - height, 0);
    const tops = held.boxes.map(({ top, above }) => top + grown(above));
    room = Math.max(0, room + held.top + grown(held.above) - (scroller.getBoundingClientRect().top - route.getBoundingClientRect().top));
    held.boxes.forEach(({ el }, i) => el.style.setProperty("--exact-page-top", `${tops[i]}px`));
    route.style.setProperty("--exact-page-room", `${room}px`);
  };
  place();
  resized ??= typeof ResizeObserver === "function" ? new ResizeObserver(() => place?.()) : null;
  for (const { el } of held.boxes) {
    resized?.observe(el);
  }
}
