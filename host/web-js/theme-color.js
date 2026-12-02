// Strict LLP 1115 precedence for <meta name="theme-color"> (LLP 1048.003 D1, amended 2026-11-30):
//   1. Active `head themeColor=` (resolved through `:root`'s color-scheme & custom properties).
//   2. Explicit manifest `theme_color` (`app.json`, never overwritten by `--exact-root-background`).
//   3. Auto-synced resolved `--exact-root-background` only when neither (1) nor (2) is specified.

let Baseline = null;
let ActiveHeadColor = null;
let WatchingScheme = false;
let Ink = null;

function captureBaseline() {
  if (Baseline || typeof document !== 'object' || !document.head) return Baseline;
  Baseline = [];
  for (const el of [...document.head.querySelectorAll('meta[name="theme-color"]')]) {
    if (el.dataset?.exactTheme) continue;
    const saved = el.getAttribute('data-exact-media');
    const media = saved !== null ? (saved || null) : el.getAttribute('media');
    Baseline.push({ el, media });
  }
  return Baseline;
}

/** Normalize Exact semantic color roles (`-exact-background` -> `var(--exact-background)`),
 *  including inside `light-dark(...)`, before letting the browser resolve the colour. */
export function cssThemeColor(raw) {
  return String(raw).trim().replace(/(?<![\w-])(-exact-[a-z0-9-]+)/gi, 'var(-$1)');
}

function resolveColor(raw) {
  if (raw == null) return null;
  const css = cssThemeColor(raw);
  if (!css || typeof getComputedStyle !== 'function' || !document.head) return null;
  const probe = document.createElement('meta');
  probe.style.color = css;
  if (!probe.style.color) return null;
  document.head.append(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  return resolved || null;
}

function setManifestEnabled(on) {
  for (const { el, media } of Baseline ?? []) {
    if (on) {
      el.removeAttribute('data-exact-media');
      if (media == null) el.removeAttribute('media');
      else el.setAttribute('media', media);
    } else {
      el.setAttribute('data-exact-media', media ?? '');
      el.setAttribute('media', 'not all');
    }
  }
}

/** The light and dark halves of a `light-dark(light, dark)` declaration, or null for any other. */
export function lightDarkHalves(raw) {
  const m = /^\s*light-dark\((.*)\)\s*$/i.exec(raw);
  for (let i = 0, depth = 0; m && i < m[1].length; i++) {
    const c = m[1][i];
    if (c === '(') depth++; else if (c === ')') depth--;
    else if (c === ',' && !depth) return [m[1].slice(0, i).trim(), m[1].slice(i + 1).trim()];
  }
  return null;
}

/** Whether two colours are one, however each is written (`white`, `#fff`, `rgb(255, 255, 255)`): compared as a 2D
 *  context's fill style gives each back, which writes no document. What is no colour there (`var()`,
 *  `light-dark()`) equals only its own text. */
function sameColor(a, b) {
  if (a === b) return true;
  // `getContext` gives null where no context can be made: colours written differently are then taken as different.
  const ink = typeof OffscreenCanvas === 'function' ? (Ink ??= new OffscreenCanvas(1, 1).getContext('2d')) : null;
  if (!ink) return false;
  // A fill style keeps its value when given what it cannot read, so each colour is read over two others.
  const read = (color, over) => { ink.fillStyle = over; ink.fillStyle = color; return ink.fillStyle; };
  const fill = read(a, '#000');
  return fill === read(a, '#fff') && fill === read(b, '#000') && fill === read(b, '#fff');
}

function writeDynamic(kind, content, raw) {
  const existing = [...document.head.querySelectorAll('meta[name="theme-color"][data-exact-theme]')];
  if (!content) {
    for (const el of existing) el.remove();
    return;
  }
  // The tags stand while each gives the colour `raw` declares where the browser takes it. The one it takes now, the
  // first whose `media` matches, gives the colour resolved now, which `setScheme` can part from the system's scheme.
  // The other of a rendered page's pair (render.mjs `themeColorTags`), which the browser takes as soon as the system's
  // scheme changes, gives its half of the declaration: the dark half under its `media`, else the light.
  const taken = existing.find(el => { const media = el.getAttribute('media'); return !media || (typeof matchMedia === 'function' && matchMedia(media).matches); });
  const halves = existing.length === 2 && lightDarkHalves(raw);
  if (taken?.dataset.exactTheme === kind && sameColor(taken.content, content)
    && existing.every(el => el === taken || halves && el.dataset.exactTheme === kind && sameColor(el.content, halves[el.getAttribute('media') ? 1 : 0]))) return;
  const el = existing[0] ?? document.createElement('meta');
  for (let i = 1; i < existing.length; i++) existing[i].remove();
  el.setAttribute('name', 'theme-color');
  el.setAttribute('data-exact-theme', kind);
  el.removeAttribute('media');
  if (el.content !== content) el.content = content;
  if (!el.isConnected) document.head.prepend(el);
}

function watchScheme() {
  if (WatchingScheme || globalThis.__exactRender) return;
  WatchingScheme = true;
  (globalThis.exact ??= {}).syncThemeColor = () => syncThemeColor();
  if (typeof matchMedia === 'function') {
    matchMedia('(prefers-color-scheme: dark)').addEventListener?.('change', () => syncThemeColor());
  }
}

/** Sync `<meta name="theme-color">` following the 3-level precedence rule.
 *  Pass `headColor` (`string | null`) from `head` publishing; omit (`undefined`) to keep the
 *  current `head themeColor=` and re-resolve after root-canvas or scheme changes. */
export function syncThemeColor(headColor) {
  if (headColor !== undefined) ActiveHeadColor = headColor;
  if (globalThis.__exactRender || typeof document !== 'object' || !document.head) return;
  captureBaseline();
  watchScheme();

  if (ActiveHeadColor != null) {
    const resolved = resolveColor(ActiveHeadColor);
    if (resolved) {
      setManifestEnabled(false);
      writeDynamic('head', resolved, cssThemeColor(ActiveHeadColor));
      return;
    }
  }

  if (Baseline.length > 0) {
    writeDynamic();
    setManifestEnabled(true);
    return;
  }

  if (typeof getComputedStyle === 'function' && document.documentElement) {
    const cs = getComputedStyle(document.documentElement);
    const canvas = cs.getPropertyValue('--exact-root-background').trim();
    if (canvas && cs.backgroundColor) {
      writeDynamic('canvas', cs.backgroundColor, canvas);
      return;
    }
  }
  writeDynamic();
}

/** Reset module-local baseline/state between isolated unit tests. */
export function resetThemeColor() {
  Baseline = null;
  ActiveHeadColor = null;
  WatchingScheme = false;
  Ink = null;
}
