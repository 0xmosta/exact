// Bound image sources in a plan where no image's written source is a symbol or an `app:/` file (symbols.rs
// `Use::link`): a picture's source is its element's own attribute, and symbols.js, which draws a symbol and shows an
// app's file, is a chunk that runs when a source first names one. Until it has, a picture keeps what it shows, so the
// change is one step. The wait is counted in flight, so `clock settle` and a render wait for it; `exact.ready` does
// only where the entry's first render does (`first`).
import { PropHooks, inflight, journal, clock, owner, scope, onEnd } from './rt.js';

// As symbols.js refuses one (LLP 1011 §2; exact_raster::MAX_DATA_URL_BYTES).
const DATA_LIMIT = 1024 * 1024;
/** Whether a source is symbols.js's to show. */
const theirs = v => /^(symbol:|app:\/)/.test(v);
// A served symbol's marks, as symbols.js clears them (its `unsymbol`).
const MARKS = ['path', 'fill', 'mirror', 'source', 'viewbox', 'nonzero', 'evenodd', 'file'];
// Each picture waiting for symbols.js: its last source, and the effect that wrote it.
const waiting = new Map();
// `symbols`: symbols.js's own, once it is here; `arrived`: what the plan's `sources` does then; `plain`: its argument.
let loading = null, symbols = null, arrived = null, plain = null;

const load = () => {
  inflight.n++;
  return (loading = import('./symbols.js')
    .then(
      m => {
        symbols = m.symbols;
        arrived?.();
      },
      error => {
        loading = null;
        journal.push(`t=${clock.now} symbols: unavailable: ${error.message}`);
        // Nothing can draw these, so none keeps the file it showed for the wait.
        for (const e of waiting.keys()) {
          e.removeAttribute('src');
          plain?.(e, null);
        }
      },
    )
    .finally(() => inflight.n--));
};

// A served page's symbol or app's file is drawn by symbols.js alone, so a document that shows one asks for it as the
// entry starts. Its first render does not wait: the picture keeps the marks a renderer gave it.
if (typeof window !== 'undefined' && !globalThis.__exactRender && document.querySelector('[data-symbol-source],[data-app-src]')) load();

/** What the entry waits for before its first render (build.mjs), where the plan names a symbol or an `app:/` file in a
 * bound source: symbols.js, for a document served nothing to adopt, whose first render may draw one. */
export const first = () => (document.getElementById('exact-root').firstElementChild ? null : load());

/** `template`: image-pass.js's, where a picture can be tinted, for a source that is a file; `table`: the plan's own
 * roles and icon tokens, as symbols.js takes them. */
export function sources(template, table = {}) {
  if (symbols) return void symbols(table);
  plain = template;
  arrived = () => {
    const refresh = symbols(table);
    // Under the effect, so that what symbols.js keeps for the picture ends with it or with its next source.
    for (const [e, [v, effect]] of waiting) scope(() => PropHooks.src(e, v), effect);
    waiting.clear();
    refresh?.();
  };
  // A hook before this one (pictures.js: a package's scheme) takes its sources first. symbols.js puts its own hook
  // over this one, which then only passes a source on.
  const before = PropHooks.src;
  PropHooks.src = (e, v) => {
    if (!symbols && e.localName === 'img') {
      // As symbols.js does before it hands a source on. A served symbol's marks would keep the `load` and `error` of
      // the file that follows it unsaid (elements.js), and a source that is no symbol's ends the wait for one.
      if (!v?.startsWith('symbol:')) for (const mark of MARKS) e.removeAttribute(`data-symbol-${mark}`);
      if (!v?.startsWith('app:/')) e.removeAttribute('data-app-src');
      if (!theirs(v)) waiting.delete(e);
    }
    if (before?.(e, v)) return true;
    if (symbols || e.localName !== 'img') return false;
    if (theirs(v)) {
      // The picture is not touched while it waits: its `src` never holds a source that is no URL.
      if (!waiting.has(e)) onEnd(() => waiting.delete(e));
      waiting.set(e, [v, owner()]);
      if (!loading) load();
      return true;
    }
    if (v?.startsWith('data:') && v.length > DATA_LIMIT) {
      journal.push(`t=${clock.now} image refused: a data: source is over ${DATA_LIMIT} bytes`);
      e.removeAttribute('src');
      return true;
    }
    plain?.(e, v);
    return false;
  };
}
