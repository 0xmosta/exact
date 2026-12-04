// Authored drag checkpoint expectations (`tap … drag … during "expect …"`, LLP 1080.000 §11 AR6).
// One builder maps both plain reads and checkpoint expectations to `duringOp` thunks, so an
// authored drag with checkpoints sends the exact same agent operations as a plain `during` drag.
import assert from 'node:assert/strict';
import { duringOp } from './agent-drag.mjs';

/** Most legs one drag takes (first leg plus up to 7 `then` legs). */
export const MAX_DRAG_LEGS = 8;

/** Most checkpoint expectations one drag leg takes (matches `contract/syntax/src/parser/drag.rs`). */
export const MAX_DURING_EXPECTS = 32;

/** What a plain `state` read substitutes for a live password field's value (runner `MASKED`, LLP 1156.001 D6). */
const MASKED = '•••';

/** Exact's supported value-size bound (`MAX_VALUE_NODES` in `runner/src/vm.rs` and `host/web-js/budget.js`). */
export const MAX_MASK_WALK = 16_777_216;

const STATIONARY_LEG_MSG = 'checkpoint 1: `during "expect …"` requires a leg that moves (non-zero dx or dy); stationary leg refused';

const DURING_EXPECT_READ = {
  'expect-state': 'state',
  'expect-tree': 'tree',
  'expect-text': 'tree',
};

const isStationary = (dx, dy) => Number.isFinite(dx) && Number.isFinite(dy) && dx === 0 && dy === 0;
const refusedExpectName = (op) => (typeof op === 'string' && op.startsWith('expect-') ? op.replaceAll('-', ' ') : String(op));

/**
 * Walk `value` up to `limit` value nodes looking for `MASKED`.
 * Returns `{ masked: boolean, exceeded?: boolean }` so callers preserve the checkpoint leg number on errors.
 */
export function checkMasked(value, limit = MAX_MASK_WALK) {
  assert(Number.isInteger(limit) && limit >= 1, 'mask-check bound must be a positive integer');
  if (value === MASKED) return { masked: true };
  if (value === null || typeof value !== 'object') return { masked: false };
  const stack = [value];
  const seen = new Set([value]);
  let visited = 1;
  while (stack.length > 0) {
    const cur = stack.pop();
    const children = Array.isArray(cur) ? cur : Object.values(cur);
    for (let i = 0; i < children.length; i++) {
      if (++visited > limit) return { masked: false, exceeded: true };
      const child = children[i];
      if (child === MASKED) return { masked: true };
      if (child === null || typeof child !== 'object' || seen.has(child)) continue;
      seen.add(child);
      stack.push(child);
    }
  }
  return { masked: false };
}

/**
 * Translate an authored `drag` step into `{ drag, ops, checkpoints }` for `s.tap(st.target, { drag })`.
 * Plain reads and checkpoint expectations share the same `duringOp` path; `ops` lists the plain
 * `during` operation string for each leg in execution order.
 */
export function planDragStep(s, st) {
  assert(st && typeof st === 'object', 'drag step must be an object');
  const drag = {
    ...(st.to != null ? { to: st.to, ...(st.at ? { at: st.at } : {}) } : { dx: st.dx, dy: st.dy }),
    ...(st.from ? { from: st.from } : {}),
    ...(st.mouse ? { mouse: true } : {}),
    ...(st.press != null ? { press: st.press } : {}),
    ...(st.over != null ? { over: st.over } : {}),
    ...(st.hold != null ? { hold: st.hold } : {}),
    ...(st.into != null ? { into: st.into } : {}),
    ...(st.modifiers ? { modifiers: st.modifiers } : {}),
  };
  const legs = [st, ...(st.path ?? [])];
  if (legs.length > MAX_DRAG_LEGS) {
    throw new Error(`drag has ${legs.length} legs, past the ${MAX_DRAG_LEGS}-leg bound`);
  }
  const checkpoints = [];
  const legOps = [];
  let replyIndex = 0;
  for (let i = 0; i < legs.length; i++) {
    const leg = legs[i];
    const checkpoint = i + 1;
    const ops = [];
    let expects = 0;
    for (const entry of leg.during ?? []) {
      if (typeof entry === 'string') {
        ops.push(entry);
      } else {
        const readOp = entry && typeof entry === 'object' && Object.hasOwn(DURING_EXPECT_READ, entry.op)
          ? DURING_EXPECT_READ[entry.op]
          : undefined;
        if (!readOp) {
          throw new Error(`during does not admit ${refusedExpectName(entry?.op)}: only single-reply expect state, expect tree and expect text run at a drag waypoint`);
        }
        if (++expects > MAX_DURING_EXPECTS) {
          throw new Error(`during "expect …": leg ${checkpoint} has more than ${MAX_DURING_EXPECTS} checkpoint expectations`);
        }
        if ((i > 0 || st.to == null) && isStationary(leg.dx, leg.dy)) {
          throw new Error(`during "expect …" requires a leg that moves (non-zero dx or dy); stationary leg ${checkpoint} is refused`);
        }
        ops.push(readOp);
        checkpoints.push({ checkpoint, replyIndex, kind: readOp, step: entry });
      }
      replyIndex++;
    }
    legOps.push(ops);
  }
  assert(legOps.reduce((sum, ops) => sum + ops.length, 0) === replyIndex, 'reply index count must equal planned during ops');
  const reads = (ops) => ops.map((op) => () => duringOp(s, op));
  if (legOps[0].length) drag.during = reads(legOps[0]);
  if (st.path) {
    drag.path = st.path.map(({ during: _, ...leg }, i) => ({
      ...leg,
      ...(legOps[i + 1].length ? { during: reads(legOps[i + 1]) } : {}),
    }));
  }
  // `drag to` resolves its delta once inside `dragTap`; refuse a stationary resolved leg before pointer input.
  if (st.to != null && checkpoints.some((cp) => cp.checkpoint === 1)) {
    drag.beforeInput = (resolvedLegs) => {
      assert(Array.isArray(resolvedLegs) && resolvedLegs.length >= 1, 'resolved drag legs must be non-empty');
      if (isStationary(resolvedLegs[0].dx, resolvedLegs[0].dy)) throw new Error(STATIONARY_LEG_MSG);
    };
  }
  return { drag, ops: legOps, checkpoints };
}

function checkStateCheckpoint(cp, sample, { resolveStatePath, formatStatePathError, stateExpectation }, maskWalkLimit) {
  if (sample.slots == null && sample.derives == null && sample.resources == null) {
    return `checkpoint ${cp.checkpoint}: missing state sample`;
  }
  // Resolve both operands' paths without formatting either, check every resolved state value for
  // masking, and only then format any diagnostic.
  const got = resolveStatePath(sample, cp.step.name);
  const fromStateRhs = cp.step.state !== undefined;
  const expected = fromStateRhs ? resolveStatePath(sample, cp.step.state) : null;
  const hasStateValue = (res) => res != null && (res.ok || res.kind === 'field');
  const gotMask = hasStateValue(got) ? checkMasked(got.value, maskWalkLimit) : { masked: false };
  // Redaction checks apply only to operands read from the recorded state reply, never to authored literals.
  const expMask = !hasStateValue(expected) || gotMask.masked || gotMask.exceeded
    ? { masked: false }
    : (hasStateValue(got) && expected.value === got.value ? gotMask : checkMasked(expected.value, maskWalkLimit));
  if (gotMask.exceeded || expMask.exceeded) {
    const rhs = fromStateRhs ? ` with state ${cp.step.state}` : '';
    return `checkpoint ${cp.checkpoint}: cannot compare state ${cp.step.name}${rhs}: operand exceeded ${maskWalkLimit}-node mask-check bound`;
  }
  if (gotMask.masked || expMask.masked) {
    const rhs = fromStateRhs ? ` with state ${cp.step.state}` : '';
    return `checkpoint ${cp.checkpoint}: cannot compare state ${cp.step.name}${rhs}: a plain state read masks password values`;
  }
  assert(!gotMask.masked && !gotMask.exceeded && !expMask.masked && !expMask.exceeded, 'mask check must pass before formatting a diagnostic');
  if (!got.ok) return `checkpoint ${cp.checkpoint}: ${formatStatePathError(got)}`;
  if (expected && !expected.ok) return `checkpoint ${cp.checkpoint}: ${formatStatePathError(expected)}`;
  const failure = stateExpectation(sample, cp.step);
  return failure ? `checkpoint ${cp.checkpoint}: ${failure.message}` : null;
}

/**
 * Check each planned checkpoint once in order against the drag reply's recorded `during`
 * replies after the gesture has lifted. Returns failure messages prefixed with `checkpoint N: `.
 */
export function evaluateDragCheckpoints(
  checkpoints,
  reply,
  { resolveStatePath, formatStatePathError, stateExpectation, treeExpectation, textExpectation },
  { to = false, maskWalkLimit = MAX_MASK_WALK } = {},
) {
  assert(Array.isArray(checkpoints), 'checkpoints must be an array');
  if (!checkpoints.length) return [];
  assert(typeof resolveStatePath === 'function', 'resolveStatePath comparator is required');
  assert(typeof formatStatePathError === 'function', 'formatStatePathError comparator is required');
  if (to && checkpoints.some((cp) => cp.checkpoint === 1) && isStationary(reply?.drag?.dx, reply?.drag?.dy)) {
    return [STATIONARY_LEG_MSG];
  }
  const replies = Array.isArray(reply?.during) ? reply.during : [];
  const messages = [];
  for (const cp of checkpoints) {
    assert(Object.hasOwn(DURING_EXPECT_READ, cp.step.op), `unadmitted checkpoint op: ${cp.step.op}`);
    const sample = replies[cp.replyIndex];
    if (!sample || typeof sample !== 'object' || Array.isArray(sample)) {
      messages.push(`checkpoint ${cp.checkpoint}: missing ${cp.kind} sample`);
      continue;
    }
    if (sample.error) {
      messages.push(`checkpoint ${cp.checkpoint}: ${cp.kind} read failed: ${sample.error}`);
      continue;
    }
    if (cp.step.op === 'expect-state') {
      const msg = checkStateCheckpoint(cp, sample, { resolveStatePath, formatStatePathError, stateExpectation }, maskWalkLimit);
      if (msg) messages.push(msg);
      continue;
    }
    if (!Array.isArray(sample.nodes)) {
      messages.push(`checkpoint ${cp.checkpoint}: missing tree sample`);
      continue;
    }
    const failure = cp.step.op === 'expect-tree'
      ? treeExpectation(sample.nodes, cp.step.target, cp.step.present)
      : textExpectation(sample.nodes, cp.step.target, cp.step.value);
    if (failure) messages.push(`checkpoint ${cp.checkpoint}: ${failure.message}`);
  }
  return messages;
}
