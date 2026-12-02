import { symbolSize, symbolPlaceholder, symbolMask, syncSymbolPlaceholder, symbolFit, tintFits } from "../web/symbol-geometry.js";
// Symbol images on the JS target (`image "symbol:<role>"`, LLP 1011): the
// web host's rendering (`glue.js` `refreshSymbols`) — the role's path as a
// mask in the node's `color` (LLP 1081 stage 2, as the Apple hosts draw a
// page symbol; a native face or a bar sets its own ink),
// sized by its font — after each commit and each change of a root's sidebar. A
// dynamic source names a role from `table`, the plan's own strings that are
// roles, or, for one its data names (ledger diary F10), from every role,
// loaded once (`symbol-roles.js`, the build's). Imported by an app's module
// only when its plan draws a symbol or a tinted raster or names an `app:/`
// file (below), or binds an image's source and can name a symbol or a file
// itself; a plan that only binds sources loads it when data first names one
// (image-source.js).
import { After, PropHooks, Hooks, inflight, journal, clock, data, onEnd, onMount } from "./rt.js";
import { loadOnce } from '../web/load-once.js';

const loads = {};
// The commit pass visits symbols, app:/ images and tinted rasters until their
// scope ends, in place of document-wide queries (LLP 1071.001 A7).
const Images = new Set(), Dirty = new Set(), PendingConnect = new Set(), ScaleDown = new Set(), AppURLs = new Map();
const image = e => {
  Dirty.add(e);
  if (!Images.has(e)) {
    Images.add(e);
    onEnd(() => {
      Images.delete(e);
      Dirty.delete(e);
      PendingConnect.delete(e);
      ScaleDown.delete(e);
      e.$app = null;
      e.$appPending = 0;
      e.$appSeq = (e.$appSeq ?? 0) + 1;
    });
  }
};
Hooks.image = e => {
  const s = e.getAttribute("data-symbol-source");
  if (s?.startsWith("symbol:icon|")) draw(e, s.slice(7));
  else if (s || e.hasAttribute("data-app-src")) image(e);
  else template(e, e.getAttribute("src"), true);
};

let Table = {}, rolesReady = false;
let Pending = false, RefreshAll = true, Observer = null, Root = null;
const OBSERVED_ATTRS = [
  "class", "style", "dir", "role", "disabled", "popover", "navigationkey",
  "aria-selected", "aria-checked", "aria-controls", "navigationpresentation",
  "data-symbol-path", "data-symbol-fill", "data-symbol-mirror",
  "data-symbol-viewbox", "data-symbol-nonzero", "data-symbol-evenodd",
  "data-symbol-source", "data-symbol-sized", "data-button-style", "data-exact-text",
  "data-exact-bar", "data-exact-sidebar", "data-exact-sidebar-tabs",
  "data-exact-said", "data-exact-open", "data-exact-chooser", "data-exact-held",
  "data-exact-site", "data-exact-in-sheet", "data-exact-on",
  "data-exact-width", "data-exact-height", "data-x-modes", "data-x-accent",
  "data-x-lc", "data-x-pin", "data-x-b", "data-x-scrub", "data-destructive",
];
function markSubtree(node) {
  if (RefreshAll || !Images.size) return false;
  if (node === Root) { RefreshAll = true; return true; }
  if (node.localName === "img") {
    if (Images.has(node) && !Dirty.has(node)) { Dirty.add(node); return true; }
    return false;
  }
  if (!node.childElementCount) return false;
  let hit = false;
  for (const el of Images) if (!Dirty.has(el) && node.contains(el)) { Dirty.add(el); hit = true; }
  return hit;
}
function absorb(records) {
  let hit = false;
  const seen = new Set();
  for (const m of records) {
    if (RefreshAll) return true;
    const t = m.target;
    if (m.type === "attributes") {
      if (t === document.documentElement || m.attributeName === "data-exact-sidebar" || m.attributeName === "data-exact-sidebar-tabs" || m.attributeName === "data-x-scrub") {
        RefreshAll = true;
        return true;
      }
      if (seen.has(t)) continue;
      seen.add(t);
      if (t.localName === "img") {
        if (Images.has(t) && !Dirty.has(t)) { Dirty.add(t); hit = true; }
      } else if (t.hasAttribute?.("data-exact-text") && t.parentElement?.matches?.("button[data-button-style]")) {
        if (markSubtree(t.parentElement)) hit = true;
      } else if (t.childElementCount) {
        if (markSubtree(t)) hit = true;
      }
    } else if (m.type === "childList") {
      if (t === document.head) {
        if ([...m.addedNodes, ...m.removedNodes].some(n => n.localName === "style" || n.localName === "link")) {
          RefreshAll = true;
          return true;
        }
        continue;
      }
      if (t.parentNode === document.head && (t.localName === "style" || t.localName === "link")) {
        RefreshAll = true;
        return true;
      }
      if (m.addedNodes.length) {
        if (PendingConnect.size) hit = true;
        // Connected subtrees moved into a new context (e.g., portals) may inherit new font/scale/direction.
        for (const n of m.addedNodes) if (n.nodeType === 1 && markSubtree(n)) hit = true;
      }
      if (t.localName === "button" || t.localName === "header" || t.hasAttribute?.("data-exact-on")) {
        if (markSubtree(t)) hit = true;
      } else if (t.hasAttribute?.("data-exact-text") && t.parentElement?.matches?.("button, [data-exact-on~='press']")) {
        if (markSubtree(t.parentElement)) hit = true;
      }
    } else if (m.type === "characterData") {
      const p = t.parentElement;
      if (p?.parentNode === document.head && p.localName === "style") {
        RefreshAll = true;
        return true;
      }
      if (p?.hasAttribute?.("data-exact-text") && p.parentElement?.matches?.("button, [data-exact-on~='press']")) {
        if (markSubtree(p.parentElement)) hit = true;
      }
    }
  }
  return hit;
}
function runFullRefresh() {
  const liveObserver = !!Root && typeof Observer?.takeRecords === "function";
  RefreshAll = false; Dirty.clear(); PendingConnect.clear();
  if (liveObserver) for (const el of Images) if (!el.isConnected) PendingConnect.add(el);
  refresh();
}
function flush() {
  Pending = false;
  const liveObserver = !!Root && typeof Observer?.takeRecords === "function";
  if (liveObserver) absorb(Observer.takeRecords());
  if (!Images.size) { RefreshAll = false; Dirty.clear(); PendingConnect.clear(); return; }
  if (RefreshAll || !liveObserver) {
    runFullRefresh();
  } else {
    if (PendingConnect.size) for (const el of PendingConnect) if (el.isConnected) { PendingConnect.delete(el); Dirty.add(el); }
    if (ScaleDown.size) for (const el of ScaleDown) Dirty.add(el);
    if (!Dirty.size) return;
    const targets = [];
    for (const el of Dirty) if (el.isConnected) targets.push(el); else PendingConnect.add(el);
    Dirty.clear();
    if (!targets.length) return;
    refresh(targets);
  }
}
// Whether the pass waits for the next frame's callbacks, where its read of computed style is the frame's own style
// pass and the commits before it share one (GitHub #2647). Those callbacks must run before the paint that shows the
// commit, which is known in two cases: the pass already waits for a frame, or a reader's input is being dispatched,
// which a browser does in a task of its own or at a frame's start, ahead of its callbacks. Nothing tells a timer's
// or an answer's task from a frame callback or an observer, whose frame has called its callbacks, and script moves
// focus from those too: every other commit, a focus event's included, is read in its own task. So is one under the
// agent's clock, whose jump expects the pass within it, and one in a hidden document, which gets no frame. The pass
// writes a symbol's placeholder, which sizes the symbol in that frame only where an image has a `data:` source's
// size by the next microtask checkpoint, as Chromium's has; WebKit loads it in a later task, so there no pass waits.
let Framed = 0, Sized;
function framed() {
  if (!Images.size || clock.agent || document.visibilityState !== "visible") return false;
  if (Framed) return true;
  const e = globalThis.event;
  if (!e?.isTrusted || !(e instanceof UIEvent) || e instanceof FocusEvent) return false;
  if (Sized === undefined) {
    const probe = new Image();
    Sized = false; probe.src = symbolPlaceholder(1, 1);
    queueMicrotask(() => { Sized = probe.naturalWidth > 0; });
  }
  return Sized;
}
function schedule() {
  if (typeof window === "undefined" || globalThis.__exactRender) return refresh();
  if (framed()) { Framed ||= requestAnimationFrame(() => { Framed = 0; flush(); }); return; }
  if (Pending) return;
  Pending = true;
  // After runs before navigation projection and queued root-font commands.
  // A microtask reads their final styles without waiting on a visible frame.
  queueMicrotask(flush);
}
function scheduleAll() {
  RefreshAll = true;
  schedule();
}
// A role, or an icon token (LLP 1121 D10): by name, by `sf/<name>`, or the build's own form,
// `icon|sf|viewBox|path|svg`; an icon's SVG that is no template is shown as the file. An
// even-odd icon's path starts with the even-odd marker (stage 14 C2). `iconForm` is the page's
// only reader of an icon form (the module exports `symbols` alone; a source it is handed goes
// to `draw`, which hands an icon form here and looks a role's name up as written), the reading of a
// source form, exact_kernel::Icon::parse in JavaScript, held to the same cases
// (kernel/tests/fixtures/icon-forms.json): the first three bars part sf, viewBox and path, the
// rest is the svg; a path with no colon is nonzero; the even-odd marker and a path with no other
// colon is even-odd; any other colon (or too few parts) is no icon, null, which draws nothing.
const iconForm = name => {
  const f = []; let rest = name.slice(5);
  for (let i = 0; i < 3; i++) { const at = rest.indexOf("|"); if (at < 0) return null; f.push(rest.slice(0, at)); rest = rest.slice(at + 1); }
  const [, box, raw] = f, colon = raw.indexOf(":");
  let path = raw, evenOdd = 0;
  if (colon >= 0) {
    const rule = raw.slice(0, colon), d = raw.slice(colon + 1);
    if (rule !== "evenodd" || !d.trim() || d.includes(":")) return null;
    path = d; evenOdd = 1;
  }
  return [path, 1, box, path ? "" : rest, evenOdd];
};
const draw = (e, name) => {
  image(e);
  // A form that is no icon draws nothing: no path, viewBox or rule.
  const form = name.startsWith("icon|") ? iconForm(name) : undefined;
  const [path, flags = 0, box, file, evenOdd] = form === undefined ? (Object.hasOwn(Table, name) ? Table[name] : [""]) : form ?? ["", 0, "", "", 0];
  e.toggleAttribute("data-symbol-file", !!file);
  // A file shown as written: no path, viewBox, rule or mask of a path drawn before.
  if (file) {
    for (const a of ["data-symbol-path", "data-symbol-fill", "data-symbol-mirror", "data-symbol-viewbox", "data-symbol-nonzero", "data-symbol-evenodd"]) e.removeAttribute(a);
    e.style.removeProperty("--exact-symbol-mask"); e.symbolKey = e.symbolMask = null;
    e.src = `assets/${file}`; return;
  }
  e.setAttribute("data-symbol-path", path); e.toggleAttribute("data-symbol-fill", !!(flags & 1)); e.toggleAttribute("data-symbol-mirror", !!(flags & 2));
  // An icon's paths are each filled nonzero under its own viewBox (`d`s joined by `;`), or
  // even-odd where its SVG says so (the mask's `fill-rule`, `refresh`).
  e.toggleAttribute("data-symbol-nonzero", (!!form || !!box) && !evenOdd);
  e.toggleAttribute("data-symbol-evenodd", (!!form || !!box) && !!evenOdd);
  if (box) e.setAttribute("data-symbol-viewbox", box); else e.removeAttribute("data-symbol-viewbox");
};
function everyRole() {
  inflight.n++;
  loadOnce(loads, "All", () => import("./symbol-roles.js").then(m => {
    Table = { ...m.default, ...Table };
    for (const e of Images) if (e.hasAttribute("data-symbol-source")) draw(e, e.getAttribute("data-symbol-source").slice(7));
    rolesReady = true;
    runFullRefresh();
  }), error => journal.push(`t=${clock.now} symbol roles: unavailable: ${error.message}`)).finally(() => inflight.n--);
}
// In forced colours the mask takes the parent's used foreground. Explicit inheritance
// lets preserve-parent-color use that foreground while keeping the mask's background paint.
// https://www.w3.org/TR/css-color-adjust-1/#forced-color-adjust-prop
// The shell's sheet registers `--exact-tint` (host/web/index.html). A sheet added to a live document that holds an
// `@property` rule restyles every element, in Chromium and in WebKit, even for a property registered the same way.
const STYLE = ':where(img[data-symbol-path]){--exact-tint:currentcolor}:where(img[data-symbol-path]:not([data-symbol-source^="symbol:icon||"],[data-symbol-sized],[data-exact-width],[data-exact-height])){width:calc(1em * var(--exact-symbol-scale,1));height:calc(1em * var(--exact-symbol-scale,1))}:where(img[data-symbol-path]:not([data-symbol-source^="symbol:icon||"])){aspect-ratio:1}:where(img[data-symbol-file]){width:1em;height:1em;object-fit:contain}img[data-symbol-path]{background-color:var(--exact-tint)!important;mask-image:var(--exact-symbol-mask);mask-repeat:no-repeat;mask-position:var(--exact-symbol-position,center);mask-size:var(--exact-symbol-fit,contain);mask-origin:content-box;mask-clip:content-box}' +
  '@media (forced-colors:active){img[data-symbol-path]{color:inherit!important;forced-color-adjust:preserve-parent-color;background-color:currentColor!important}}';
let Styled = false;
const sheet = () => { if (!Styled) { Styled = true; document.head.append(Object.assign(document.createElement("style"), { textContent: STYLE })); } };
/** What this module does once for a page whatever its state, its sheet and the tint-rule scan: the entry runs it in a
 * task before the first render's (build.mjs). */
export const prepare = () => { sheet(); tints(); };
/** `table`: role → [path, filled], for sources a binding names. Answers the refresh of every image it keeps. */
export function symbols(table) {
  Table = table;
  AppURLs.clear();
  RefreshAll = true;
  if (typeof document === "undefined") return;
  sheet();
  // A hook before this one (pictures.js: a package's scheme) takes its sources first.
  const prior = PropHooks.src;
  PropHooks.src = (e, v) => {
    // Drop any previous symbol or app:/ rendering before delegating (including to
    // pictures.js) so a late app-file reply or old symbol mask cannot paint over it.
    if (!v?.startsWith("symbol:")) unsymbol(e);
    if (e.localName === "img" && e.$app && !v?.startsWith("app:/")) { e.$app = null; e.$appPending = 0; e.$appSeq = (e.$appSeq ?? 0) + 1; e.removeAttribute("data-app-src"); }
    if (prior?.(e, v)) { template(e, null); return true; }
    if (e.localName === "img" && v?.startsWith("app:/")) { appSource(e, v); return true; }
    // A `data:` source past its bound shows nothing, as on every host (LLP 1011 §2; exact_raster::MAX_DATA_URL_BYTES).
    if (e.localName === "img" && v?.startsWith("data:") && v.length > DATA_LIMIT) { journal.push(`t=${clock.now} image refused: a data: source is over ${DATA_LIMIT} bytes`); e.removeAttribute("src"); return true; }
    if (e.localName !== "img" || !v?.startsWith("symbol:")) { template(e, v); return false; }
    template(e, null);
    const known = Object.hasOwn(Table, v.slice(7)) || v.startsWith("symbol:icon|");
    if (!known && !loads.All) everyRole();
    e.$unsymbol = () => unsymbol(e);
    // Until every role is here, a role the table has not got keeps the marks it has for this source: a renderer's,
    // which drew it from every role.
    if (!known && !rolesReady && e.getAttribute("data-symbol-source") === v) image(e);
    else { e.setAttribute("data-symbol-source", v); draw(e, v.slice(7)); }
    // Decorative unless its author named it (`alt`, `aria-label`), as the template writes it.
    if (!e.getAttribute("alt")) e.alt = "";
    return true;
  };
  After.push(schedule);
  if (typeof window !== "undefined" && !globalThis.__exactRender) {
    (globalThis.exact ??= {}).refreshSymbols = scheduleAll;
    // A bare plan need not commit on resize, nor when the colour scheme or the
    // contrast recolours a title, whose colour the symbol on its face takes (as
    // glue.js `mediaChanged` refreshes too). Projection can follow the resize
    // listener, so observe its published marker rather than repeat its rule.
    addEventListener("resize", scheduleAll);
    for (const query of ["(prefers-color-scheme: dark)", "(prefers-contrast: more)"]) matchMedia(query).addEventListener("change", scheduleAll);
    matchMedia("(forced-colors: active)").addEventListener("change", event => { if (!event.matches) scheduleAll(); });
    Observer?.disconnect?.();
    Root = document.getElementById("exact-root");
    Observer = new MutationObserver(records => { if (absorb(records)) schedule(); });
    if (Root) Observer.observe(Root, {
      attributes: true, subtree: true, childList: true, characterData: true, attributeFilter: OBSERVED_ATTRS,
    });
    if (document.documentElement) Observer.observe(document.documentElement, {
      attributes: true, attributeFilter: ["dir", "style", "class", "data-x-scrub", "data-x-modes"],
    });
    if (document.head) Observer.observe(document.head, {
      childList: true, subtree: true, characterData: true,
    });
  }
  return schedule;
}
function unsymbol(e) {
  if (!e.hasAttribute?.("data-symbol-source") && !e.hasAttribute?.("data-symbol-path")) return;
  for (const a of ["data-symbol-path", "data-symbol-fill", "data-symbol-mirror", "data-symbol-source", "data-symbol-viewbox", "data-symbol-nonzero", "data-symbol-evenodd", "data-symbol-file"]) e.removeAttribute(a);
  e.style.removeProperty("--exact-symbol-mask"); e.style.removeProperty("--exact-symbol-fit"); e.style.removeProperty("--exact-symbol-position");
  if (e.getAttribute("src") === e.symbolPlaceholder) e.removeAttribute("src");
  e.symbolKey = e.symbolMask = e.symbolPlaceholder = e.symbolRefusal = null;
}
// An `app:/` source (LLP 1069.002 D7): the app's own file — a picked one, or
// one its data module kept in `app:/data` — shown as an object URL by the web
// host's picker glue (`appURL`), as on the wasm host; counted in flight, so
// `clock settle` waits for it. A literal source arrives as `data-app-src`.

const DATA_LIMIT = 1024 * 1024;
function appSource(e, v) {
  image(e);
  const changed = e.$app !== v;
  e.$app = v;
  const seq = (e.$appSeq = (e.$appSeq ?? 0) + 1);
  if (e.getAttribute("data-app-src") !== v) e.setAttribute("data-app-src", v);
  if (changed) {
    e.removeAttribute("src");
    template(e, null);
    e.$settled = null;
    e.$why = null;
  }
  onMount(() => {
    if (e.$appSeq !== seq || e.$app !== v) return;
    const appId = data.appId;
    const key = `${appId ?? ""}\0${v}`;
    const cached = globalThis.exact?.appURLCached ? globalThis.exact.appURLCached(v) : AppURLs.get(key);
    if (cached && e.getAttribute("src") !== cached) {
      e.$appPending = seq;
      e.setAttribute("src", cached);
      template(e, cached);
    }
    inflight.n++;
    (loadOnce(loads, "Files", () => import(new URL("./picker-glue.js", import.meta.url).href).then(() => globalThis.exact.appURL)))
      .then(appURL => appURL(v, appId))
      .then(url => {
        if (url) AppURLs.set(key, url);
        else AppURLs.delete(key);
        const next = url || null;
        if (e.$appSeq !== seq || e.$app !== v) return;
        const confirmed = e.$appPending === seq && next && e.getAttribute("src") === next;
        if (e.$appPending === seq) e.$appPending = 0;
        if (e.getAttribute("src") !== next) {
          if (next) e.setAttribute("src", next); else e.removeAttribute("src");
          template(e, next);
          Observer?.takeRecords?.();
        } else if (confirmed && e.$appReady) {
          for (const fn of e.$appReady) fn();
        }
      })
      .catch(() => { if (e.$appPending === seq) e.$appPending = 0; })
      .finally(() => inflight.n--);
  }, (e.$appMountKey ??= {}));
}
// A raster with a `-exact-tint-color` is a template (element_symbol.rs `tinted_raster`, LLP 1011 §3): its alpha masks
// the tint, by the page's rule for `data-exact-tinted` (index.html). A source that becomes a raster takes the mark and
// its file as the mask; one that becomes a symbol (or no tint) drops them, and what `tintFit` wrote.
const TEMPLATE = ["mask-image", "mask-size", "mask-position", "--exact-tint-fit"];
// The selectors whose rules declare `--exact-tint` (the class rules nest under the root's selector, as `& .c1`), read
// from the sheets once, and again when a sheet is added (this module's own, a loaded piece's): the scan per image
// built was 6% of a scrolling feed's task time (LLP 1071.001 A5).
let Tints = null, Sheets = 0;
const collect = (rules, into) => { for (const r of rules) { if (r.selectorText && r.style?.getPropertyValue("--exact-tint")) into.add(r.selectorText.replace(/^&\s*/, "")); if (r.cssRules) collect(r.cssRules, into); } };
const tints = () => { const n = document.styleSheets.length; if (!Tints || n !== Sheets) { Sheets = n; Tints = new Set(); for (const sh of document.styleSheets) { try { collect(sh.cssRules, Tints); } catch {} } } return Tints; };
const tinted = e => !!e.style.getPropertyValue("--exact-tint") || (e.classList.length > 0 && [...e.classList].some(c => tints().has("." + c)));
function template(e, v, literal) {
  if (e.localName !== "img" || !v || !tinted(e)) {
    if (e.$template) {
      for (const p of TEMPLATE) e.style.removeProperty(p);
      e.removeAttribute("data-exact-tinted");
      if (e.$cors) e.removeAttribute("crossorigin");
      e.$template = e.$cors = false;
    }
    return;
  }
  image(e);
  e.$template = true;
  e.$untemplate = () => template(e, null);
  // A literal source's mark is the build's or the server's and its class holds its mask: nothing is written here,
  // and the commit's refresh checks the mask and fits it with the rest.
  if (literal && e.hasAttribute("data-exact-tinted") && !e.style.getPropertyValue("mask-image")) return;
  const mask = `url(${JSON.stringify(v)})`;
  if (e.style.getPropertyValue("mask-image") !== mask) e.style.setProperty("mask-image", mask);
  if (!e.hasAttribute("data-exact-tinted")) e.setAttribute("data-exact-tinted", "");
  // The mask's fetch is a CORS one, and so is the picture's, for one response to answer both (element_symbol.rs
  // `image_marks`). The source is written after this, so its fetch starts in that mode.
  if (!e.hasAttribute("crossorigin")) { e.setAttribute("crossorigin", ""); e.$cors = true; }
  // Its fit is read with the rest's once the tree is whole (`refresh`): read here, between one picture's writes and
  // the next's, it would bring style up to date for each. A source that arrives outside a commit asks for that pass.
  schedule();
}
function refresh(targets) {
  if (typeof window === "undefined" || globalThis.__exactRender) return; // the render host's document answers no query and computes no style; the page's glue sizes its symbols
  const symbols = [], rasters = [];
  for (const el of targets ?? Images) {
    if (!el.isConnected) continue;
    if (el.$app === undefined && el.hasAttribute("data-app-src")) appSource(el, el.getAttribute("data-app-src"));
    if (el.hasAttribute("data-symbol-source") && !el.getAttribute("data-symbol-path") && !el.hasAttribute("data-symbol-file")) {
      const role = el.getAttribute("data-symbol-source").slice(7);
      if (Object.hasOwn(Table, role)) draw(el, role);
    }
    if (el.hasAttribute("data-symbol-path")) symbols.push(el);
    else if (el.$template) rasters.push(el);
  }
  // Batch reads before writes; computed styles are live, so keep only scalar values.
  const titles = symbols.flatMap(el => {
    const title = el.parentElement?.matches("button[data-button-style]") && el.parentElement.querySelector(":scope > [data-exact-text]"); if (!title) return [];
    const own = getComputedStyle(el), font = getComputedStyle(title), style = { color: font.color };
    for (const [axis, prop] of [["size", "fontSize"], ["weight", "fontWeight"]]) if (own.getPropertyValue(`--exact-symbol-${axis}-authored`).trim() !== "1") style[prop] = font[prop];
    return [[el, style]]; });
  for (const [el, style] of titles) Object.assign(el.style, style);
  const configs = symbols.map(el => { const cs = getComputedStyle(el);
    return { el, point: parseFloat(cs.fontSize) * (parseFloat(cs.getPropertyValue("--exact-symbol-scale")) || 1), weight: Number(cs.fontWeight), objectFit: cs.objectFit, rtl: cs.direction === "rtl" }; });
  for (const { el, point, weight, rtl } of configs) {
    const path = el.getAttribute("data-symbol-path"), filled = el.hasAttribute("data-symbol-fill"), nonzero = el.hasAttribute("data-symbol-nonzero"), mirror = rtl && el.hasAttribute("data-symbol-mirror"), box = el.getAttribute("data-symbol-viewbox") || "0 0 24 24", source = el.getAttribute("data-symbol-source"), key = `${path}:${filled}:${point}:${weight}:${box}:${nonzero}:${mirror}:${source}`;
    // As the web host says it (glue.js `refreshSymbols`), once every role is here.
    if (!path && rolesReady && !source?.startsWith("symbol:sf/") && source !== "symbol:" && el.symbolRefusal !== source) {
      journal.push(`t=${clock.now} image ${source} refused: unknown symbol role`); el.symbolRefusal = source;
    }
    if (el.symbolKey !== key) {
      el.symbolKey = key;
      const [width, height] = symbolSize(box, point, source);
      el.symbolMask = symbolMask(path, filled, nonzero, box, width, height, weight, mirror);
      el.symbolPlaceholder = symbolPlaceholder(width, height);
    }
    syncSymbolPlaceholder(el, refresh);
    el.style.setProperty("--exact-symbol-mask", el.symbolMask);
  }
  // Sources can set intrinsic size synchronously; percentage padding must resolve against the resulting layout.
  const fits = configs.map(({ el, point, objectFit }) => {
    if (typeof ScaleDown !== "undefined") { if (objectFit === "scale-down") ScaleDown.add(el); else ScaleDown.delete(el); }
    return [el, ...symbolFit(el,
      ...symbolSize(el.getAttribute("data-symbol-viewbox") || "0 0 24 24", point, el.getAttribute("data-symbol-source")), objectFit)];
  });
  for (const [el, fit, position] of fits) { el.style.setProperty("--exact-symbol-fit", fit); el.style.setProperty("--exact-symbol-position", position); }
  // A symbol's new intrinsic size can change the space its raster siblings have.
  const tints = rasters.map(el => {
    const [fit, writes] = tintFits(el);
    // A class's mask is the build's URL for the file, which is not the picture's where the page's release moves its
    // `src` (elements.js `releaseAsset`).
    if (!el.style.getPropertyValue("mask-image") && getComputedStyle(el).maskImage !== `url("${el.src}")`) writes.push(["mask-image", `url(${JSON.stringify(el.getAttribute("src"))})`]);
    return [el, fit, writes];
  });
  for (const [el, fit, writes] of tints) {
    for (const [name, value] of writes) el.style.setProperty(name, value);
    if (typeof ScaleDown !== "undefined") { if (fit === "scale-down") ScaleDown.add(el); else ScaleDown.delete(el); }
  }
  // Discard style writes made by refresh() itself so syncSymbolPlaceholder refits do not self-trigger.
  if (typeof Observer !== "undefined") Observer?.takeRecords?.();
}
