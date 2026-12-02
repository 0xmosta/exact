// Strict LLP 1115 precedence for <meta name="theme-color"> (LLP 1048.003 D1, amended 2026-11-30):
//   1. Active `head themeColor=` (resolved through `:root`'s color-scheme & custom properties).
//   2. Explicit manifest `theme_color` (`app.json`, never overwritten by `--exact-root-background`).
//   3. Auto-synced resolved `--exact-root-background` only when neither (1) nor (2) is specified.

let Baseline = null;
let ActiveHeadColor = null;
let WatchingScheme = false;
let Declared = null;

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

/** `content` as a computed style gives a colour (`#fff` as `rgb(255, 255, 255)`): CSSOM's form of a declared one,
 *  read back from an element that is in no document, so the head is not written. */
function declaredColor(content) {
  const style = (Declared ??= document.createElement('meta')).style;
  style.color = '';
  style.color = content;
  return style.color;
}

function writeDynamic(kind, content) {
  const existing = [...document.head.querySelectorAll('meta[name="theme-color"][data-exact-theme]')];
  if (!content) {
    for (const el of existing) el.remove();
    return;
  }
  // The tags stand while the one the browser takes, the first whose `media` matches, gives this colour: a rendered
  // page's light and dark pair (render.mjs `themeColorTags`) follows the system's scheme by its `media` alone, and
  // goes only when `setScheme` or a new colour makes it wrong.
  const taken = existing.find(el => { const media = el.getAttribute('media'); return !media || (typeof matchMedia === 'function' && matchMedia(media).matches); });
  if (taken?.dataset.exactTheme === kind && (taken.content === content || declaredColor(taken.content) === content)) return;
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
      writeDynamic('head', resolved);
      return;
    }
  }

  if (Baseline.length > 0) {
    writeDynamic(null, null);
    setManifestEnabled(true);
    return;
  }

  if (typeof getComputedStyle === 'function' && document.documentElement) {
    const cs = getComputedStyle(document.documentElement);
    if (cs.getPropertyValue('--exact-root-background').trim() && cs.backgroundColor) {
      writeDynamic('canvas', cs.backgroundColor);
      return;
    }
  }
  writeDynamic(null, null);
}

/** Reset module-local baseline/state between isolated unit tests. */
export function resetThemeColor() {
  Baseline = null;
  ActiveHeadColor = null;
  WatchingScheme = false;
  Declared = null;
}
