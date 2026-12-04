import { Refusal } from './shape.js';

function keyTag(value) {
  if (typeof value === 'string') {
    if (!value.isWellFormed()) throw new Refusal('a row key string contains an unpaired surrogate');
    return 's';
  }
  if (typeof value === 'number' && Number.isFinite(value)) return 'n';
  if (typeof value === 'boolean') return 'b';
  throw new Refusal('a row key is a string, a finite number or a bool');
}

/** The key in the virtualized list's size index and scroll state. */
export function listKeyText(value) {
  return keyTag(value) + ':' + value;
}

/** `document_keys.rs`: the typed key and its zero-based repeat as they go in
 * the document. The `s1:` tag keeps escaped strings disjoint from the raw
 * `s:` strings in older documents. */
export function servedKeyText(value, duplicate) {
  if (duplicate !== (duplicate >>> 0)) throw new Refusal('a row key repeat must be an unsigned 32-bit integer');
  const tag = keyTag(value), prefix = duplicate ? `d${duplicate}:` : '';
  if (tag !== 's') return prefix + tag + ':' + value;
  const text = encodeURIComponent(value).replace(/[-!'()*]/g, c => '%' + c.charCodeAt(0).toString(16).toUpperCase());
  return prefix + 's1:' + text;
}
