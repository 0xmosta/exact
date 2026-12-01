// Source-shape compatibility for delivery classification and paired-module
// bundles (LLP 1030 D3). Reserved runner sources are filled by field name, so
// each required field is checked against the cohort's recorded shape; native
// package and embedded Rust sources are not replaced by a TypeScript bundle
// and remain checked as exact signatures.

/** Runner-owned and geometry reserved sources answered by the installed binary.
 * Mirrors `exact_plan::RUNNER_OWNED_SOURCES` and `exact_runner::native_geometry::SOURCES`
 * (`bake/src/receipt/sources_tests.rs` checks parity). */
export const RESERVED_SOURCES = Object.freeze([
  'exactDelivery',
  'exactViewport',
  'exactPage',
  'exactSurface',
  'exactCanvasPerformance',
  'exactTime',
  'exactTransport',
  'exactMIDI',
  'exactActivities',
  'startActivity',
  'updateActivity',
  'endActivity',
  'exactGeometry',
  'exactNativeChain',
  'exactSafeAreaUnsettled',
]);

const RESERVED_SOURCE_SET = new Set(RESERVED_SOURCES);
const ACTIVITY_SENDS = new Set(['startActivity', 'updateActivity', 'endActivity']);
const MAX_SHAPE_DEPTH = 128;

export const runnerOwnedSource = (name) => RESERVED_SOURCE_SET.has(name);

/** Retain every `requires.sources` entry that a paired module update cannot
 * replace: reserved runner sources, native package sources (absent from
 * `replaceableSources`), and `fixedSources` (such as a mixed app's embedded
 * `rustSources`). Fails closed when `replaceableSources` is missing. */
export function retainBinarySources(sources, replaceableSources, fixedSources = []) {
  if (!sources || typeof sources !== 'object' || Array.isArray(sources)) return undefined;
  const replaceable = new Set(Array.isArray(replaceableSources) ? replaceableSources : []);
  const fixed = new Set(Array.isArray(fixedSources) ? fixedSources : []);
  const kept = {};
  for (const [name, shape] of Object.entries(sources)) {
    if (RESERVED_SOURCE_SET.has(name) || fixed.has(name) || !replaceable.has(name)) kept[name] = shape;
  }
  return Object.keys(kept).length ? kept : undefined;
}

function reservedTypeMissing(need, have, path, depth, canonical) {
  if (depth > MAX_SHAPE_DEPTH) return { path, reason: 'source shape exceeds depth limit' };
  if (need && typeof need === 'object' && !Array.isArray(need)) {
    if (need.kind === 'Record' && Array.isArray(need.fields)) {
      if (!have || typeof have !== 'object' || have.kind !== 'Record' || !Array.isArray(have.fields)) {
        return { path, reason: 'different field type' };
      }
      for (const field of need.fields) {
        const fieldPath = path ? `${path}.${field.name}` : field.name;
        const candidates = have.fields.filter((f) => f.name === field.name);
        if (!candidates.length) return { path: fieldPath, reason: 'missing field' };
        let firstError = null;
        let matched = false;
        for (const candidate of candidates) {
          const problem = reservedTypeMissing(field.type, candidate.type, fieldPath, depth + 1, canonical);
          if (problem === null) { matched = true; break; }
          firstError ??= problem;
        }
        if (!matched) return firstError;
      }
      return null;
    }
    if ((need.kind === 'Option' || need.kind === 'List') && 'item' in need) {
      if (!have || typeof have !== 'object' || have.kind !== need.kind || !('item' in have)) {
        return { path, reason: 'different field type' };
      }
      const nextPath = need.kind === 'List' ? (path ? `${path}[]` : '[]') : path;
      return reservedTypeMissing(need.item, have.item, nextPath, depth + 1, canonical);
    }
  }
  return canonical(have ?? null) === canonical(need ?? null) ? null : { path, reason: 'different field type' };
}

/** Why `haveShape` from the installed cohort does not satisfy `needShape` for
 * source `name`, or `null` when compatible. Reserved sources check `result`
 * per field (so dropping or reordering fields is admitted while adding an
 * unseen field or changing a field's type is refused); Live Activity sends
 * accept any `Record` for `params[1]` (the app-defined state record, which
 * rides the bundle). All other sources require exact shape equality. */
export function sourceMissing(name, needShape, haveShape, canonical) {
  if (!RESERVED_SOURCE_SET.has(name)) {
    return canonical(haveShape ?? null) === canonical(needShape)
      ? null
      : `.${name} (missing source or different parameter/result shape)`;
  }
  if (!haveShape || typeof haveShape !== 'object' || !needShape || typeof needShape !== 'object') {
    return `.${name} (missing source or different parameter/result shape)`;
  }
  if (!Array.isArray(needShape.params) || !Array.isArray(haveShape.params) || needShape.params.length !== haveShape.params.length) {
    return `.${name} (missing source or different parameter/result shape)`;
  }
  for (let i = 0; i < needShape.params.length; i++) {
    const needParam = needShape.params[i], haveParam = haveShape.params[i];
    if (ACTIVITY_SENDS.has(name) && i === 1) {
      if (needParam?.kind !== 'Record' || haveParam?.kind !== 'Record') {
        return `.${name} (missing source or different parameter/result shape)`;
      }
      continue;
    }
    if (canonical(haveParam ?? null) !== canonical(needParam ?? null)) {
      return `.${name} (missing source or different parameter/result shape)`;
    }
  }
  const problem = reservedTypeMissing(needShape.result, haveShape.result, '', 0, canonical);
  if (problem === null) return null;
  return problem.path ? `.${name}.${problem.path} (${problem.reason})` : `.${name} (missing source or different parameter/result shape)`;
}
