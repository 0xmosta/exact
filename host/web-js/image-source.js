// Bound image sources in a plan that can name no symbol and no `app:/` file itself (symbols.rs `Use::link`): a
// picture's source is its element's own attribute, and symbols.js, which draws a symbol and shows an app's file, loads
// when data first names one. That is as late as the role table of a role the plan does not name (symbols.js
// `everyRole`), and counted in flight, so `clock settle`, `exact.ready` and a render wait for it.
import { PropHooks, inflight, journal, clock, owner, scope, onEnd } from './rt.js';

// As symbols.js refuses one (LLP 1011 §2; exact_raster::MAX_DATA_URL_BYTES).
const DATA_LIMIT = 1024 * 1024;

export function sources() {
  // Each picture waiting for symbols.js: its last source, and the effect that wrote it.
  const waiting = new Map();
  let loading = null,
    here = false;
  const load = () => {
    inflight.n++;
    loading = import('./symbols.js')
      .then(
        m => {
          const refresh = m.symbols({});
          here = true;
          // Under the effect, so that what symbols.js keeps for the picture ends with it or with its next source.
          for (const [e, [v, effect]] of waiting) scope(() => PropHooks.src(e, v), effect);
          waiting.clear();
          refresh?.();
        },
        error => {
          loading = null;
          journal.push(`t=${clock.now} symbols: unavailable: ${error.message}`);
        },
      )
      .finally(() => inflight.n--);
  };
  // A hook before this one (pictures.js: a package's scheme) takes its sources first. symbols.js puts its own hook
  // over this one, which then only passes a source on.
  const before = PropHooks.src;
  PropHooks.src = (e, v) => {
    if (before?.(e, v)) return true;
    if (here || e.localName !== 'img') return false;
    if (!v?.startsWith('symbol:') && !v?.startsWith('app:/')) {
      waiting.delete(e);
      if (!v?.startsWith('data:') || v.length <= DATA_LIMIT) return false;
      journal.push(`t=${clock.now} image refused: a data: source is over ${DATA_LIMIT} bytes`);
      e.removeAttribute('src');
      return true;
    }
    // The picture shows nothing of its last source while it waits, and its `src` never holds this one, which is no
    // URL. A served symbol keeps the marks and the placeholder a renderer gave it for this source.
    if (e.getAttribute('data-symbol-source') !== v) e.removeAttribute('src');
    if (!waiting.has(e)) onEnd(() => waiting.delete(e));
    waiting.set(e, [v, owner()]);
    if (!loading) load();
    return true;
  };
}
