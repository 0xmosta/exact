// @ref LLP 1048.003 D4 — the page's scroller and the places it takes between routes.
import { viewParent, pageScroller, isDocumentScroll, syncDocumentScrollLock, isDocumentScrollLocked, PAGE, pageOffer, holdPage, onPageOffer, placeOf, keepPlace } from './navigation.js';
import { Fit } from './document.js';
import { Hooks } from './tree.js';
import { onMount, onEnd } from './rt.js';

/** The elements that may be the page's scroller: `<html data-scrolldocument>`
 * while one is (D4), which the shell's rule reads, as the web host's glue.
 * One in a route or panel the projection hid is `data-exact-offpage`, an inner
 * scroller again, so a covered route's content leaves the page's height. When
 * the page's one scroller changes, it is given the page's scroll it last had:
 * a route opened anew starts at its top, one shown again where the reader left
 * it. Each one's place is kept as the page scrolls, since by the time a commit
 * switches them, moving the focus into the route shown may have scrolled the
 * page. The page's scroller's ancestors in the root are `data-exact-frame`,
 * which the shell's rule lays out in flow and as tall as their content (a
 * `:has()` would cost a style recalculation at every change).
 *
 * With none marked, the scroller of a route the window shows alone is the
 * page's (navigation/page-scroll.js): `<html data-scrolldocument="route">`,
 * the scroller `data-exact-page-scroller` and its stack
 * `data-exact-page-stack`, whose other routes the shell pins to the window. A
 * scroller that becomes the page's, or stops being it, keeps its place: the
 * page takes the offset the inner scroller had, and the inner scroller the
 * page's, so a route the reader comes back to is where they left it and the
 * route beneath a push stays still while the push plays. */
const Docs = new Set();
let Marked = false, Page = null, Listening = false, Path = [], Offered = null, Stack = null;
const Scrolled = new WeakMap();
const Scrolling = new Set();
const hidden = e => {
  for (let a = e; a; a = a.parentElement) {
    if (a.style?.getPropertyValue?.("visibility") === "hidden" || a.style?.getPropertyValue?.("display") === "none") return true;
  }
  return false;
};
const dispatchDocScroll = (prop, ending) => ev => {
  if (!isDocumentScroll(ev)) return;
  const targets = [];
  for (const e of Offered ? [...Docs, Offered] : [...Docs]) {
    if (!e.isConnected) {
      Docs.delete(e);
      Scrolling.delete(e);
    } else if (pageScroller(e)) {
      if (ending) {
        if (Scrolling.has(e) && e[prop]?.size) targets.push([e, [...e[prop]]]);
      } else {
        Scrolling.add(e);
        if (e[prop]?.size) targets.push([e, [...e[prop]]]);
      }
    }
  }
  if (ending) Scrolling.clear();
  for (const [e, fns] of targets) {
    for (const fn of fns) {
      if (e[prop]?.has(fn) && pageScroller(e)) fn(ev);
    }
  }
};
// Leaves a scroller whose own offsets the app writes or follows an inner one: as the page's, they would be the
// window's (its scroll handlers hear the page's scrolls, `dispatchDocScroll`)
const ownsScroll = e => "$scrollTop" in e || "$scrollLeft" in e || "$followEnd" in e || !!e.$list || e.$zoom != null;
export function markDocument() {
  const offer = pageOffer(ownsScroll);
  if (!Docs.size && !Marked && !Page && !offer) return;
  const live = [];
  for (const e of Docs) {
    if (!e.isConnected) {
      Docs.delete(e);
      Scrolling.delete(e);
    } else if (e.getAttribute("data-scrolldocument") === "true") (hidden(e) ? e.setAttribute("data-exact-offpage", "") : live.push(e));
    else e.removeAttribute("data-exact-offpage");
  }
  const offered = live.length ? null : offer?.scroller ?? null, page = live.length === 1 ? live[0] : offered;
  // Whether the realm scrolls a window, asked without reading how far: that read brings layout up to date.
  const scrolls = typeof globalThis.scrollTo === "function" && "scrollY" in globalThis;
  if ((live.length > 0 || offered) && !Listening && typeof addEventListener === "function") {
    Listening = true;
    const onScroll = dispatchDocScroll("$docScroll", false);
    addEventListener("scroll", ev => {
      if (!isDocumentScrollLocked() && scrolls && isDocumentScroll(ev) && Page?.isConnected && pageScroller(Page)) Scrolled.set(Page, [scrollX, scrollY]);
      onScroll(ev);
    }, { passive: true });
    addEventListener("scrollend", dispatchDocScroll("$docScrollEnd", true), { passive: true });
  }
  // Read both places before either scroller changes how it scrolls: the page's as it is, an inner scroller's as it last
  // scrolled (`placeOf`)
  const carried = offered !== Offered && scrolls ? { left: Offered, from: [scrollX, scrollY], to: offered && placeOf(offered) } : null;
  if (offered !== Offered) { Offered?.removeAttribute(PAGE); offered?.setAttribute(PAGE, ""); }
  for (const e of live) {
    e.removeAttribute("data-exact-offpage");
    e.$bootScroll = e.$bootScrollEnd = false;
  }
  const was = Marked;
  Marked = live.length > 0 || !!offered;
  const mode = !Marked ? null : offered ? "route" : "";
  if (document.documentElement?.getAttribute?.("data-scrolldocument") !== mode) mode === null ? document.documentElement?.removeAttribute?.("data-scrolldocument") : document.documentElement?.setAttribute?.("data-scrolldocument", mode);
  if (Marked !== was) Fit?.();
  const path = [];
  for (let a = page?.parentElement; a && a.id !== "exact-root"; a = a.parentElement) path.push(a);
  for (const a of Path) if (!path.includes(a)) a.removeAttribute("data-exact-frame");
  for (const a of path) if (!a.hasAttribute("data-exact-frame")) a.setAttribute("data-exact-frame", "");
  Path = path;
  const stack = offered ? viewParent(offer.route) : null;
  if (stack !== Stack) { Stack?.removeAttribute("data-exact-page-stack"); stack?.setAttribute("data-exact-page-stack", ""); Stack = stack; }
  holdPage(offered ? offer : null);
  // A lock keeps the place of the page it locked, so it is let go before the page's scroller changes and taken again
  // once the new one has its place
  if (offered !== Offered || page && Page !== page) syncDocumentScrollLock([]);
  if (offered !== Offered) {
    if (carried?.left?.isConnected) { carried.left.scrollTo(...carried.from); keepPlace(carried.left, carried.from); }
    if (carried?.to) scrollTo(...carried.to);
    Offered = offered;
    // An authored scroller the page turns to instead takes its own place below
    Page = offered ? page : null;
  }
  // One that left the page (a popped route, or the rendered page's, adopted) hands nothing on.
  if (page && Page !== page) { if (scrolls && (Page?.isConnected || Scrolled.has(page))) scrollTo(...(Scrolled.get(page) ?? [0, 0])); Page = page; }
  else if (!page && Page && (!Page.isConnected || !Docs.has(Page))) Page = null;
  syncDocumentScrollLock(offered ? [offered] : live);
}

function track(e) {
  onMount(() => Docs.add(e));
  onEnd(() => {
    Docs.delete(e);
    if (e.getAttribute?.('data-scrolldocument') === 'true') e.setAttribute('data-exact-offpage', '');
  });
}

/** Page scrolling, which a plan installs where it can have a page scroller: a node that may say `scrollDocument`, or a
 * navigation root, whose projection offers a route's scroller (emit.rs; LLP 1047.002 D1). */
export function installDocumentScroll() {
  Hooks.documentScroll = { mark: markDocument, track };
  onPageOffer(markDocument);
}
