import { test, expect } from 'bun:test';
import { transformDrags } from './transform.js';

test('passed-over transform targets are journaled once until no longer valid', () => {
  const views = new Map(), lines = [], bindings = new Map();
  const element = id => {
    const el = { id, valid: true, dataset: {}, $tgeom() {}, $trelease() {} };
    views.set(id, el);
    return el;
  };
  const [clip, first, second, a, b, c, d] = [1, 2, 3, 4, 5, 6, 7].map(element);
  first.parentElement = second.parentElement = clip;
  for (const [el, target] of [[a, first], [b, first], [c, second], [d, second]]) {
    el.parentElement = target; el.dataset.transformdragfor = target.id;
  }
  const oldFrame = globalThis.requestAnimationFrame;
  globalThis.requestAnimationFrame = fn => fn();
  try {
    const drag = transformDrags({
      w: {}, views, viewId: el => el.id, now: () => 0, inflight: { n: 0 },
      eligible: el => !!el?.valid, say: line => lines.push(line),
      api: { attachTransformDrag() {}, transformBinding: b => bindings.set(b.id, b.target) },
    });
    drag.attach(a);
    drag.attach(b);
    drag.attach(c);
    drag.attach(d);
    const report = 'transformDragFor: target view #3 passed over for owner view #2; one owner (first valid, never stolen; LLP 1071)';
    drag.reconcile();
    expect(lines).toEqual([report]);
    expect([...bindings.values()]).toEqual([2, 2, null, null]);
    drag.reconcile();
    expect(lines).toHaveLength(1);
    second.valid = false;
    drag.reconcile();
    expect(lines).toHaveLength(1);
    second.valid = true;
    drag.reconcile();
    expect(lines).toEqual([report, report]);
    drag.gone(c.id);
    drag.reconcile();
    expect(lines).toHaveLength(2);
    drag.gone(d.id);
    drag.reconcile();
    drag.attach(c);
    drag.reconcile();
    expect(lines).toEqual([report, report, report]);
    first.valid = false;
    drag.reconcile();
    expect(bindings.get(c.id)).toBe(3);
    expect(lines).toHaveLength(3);
    first.valid = true;
    drag.reconcile();
    expect(bindings.get(a.id)).toBeNull();
    expect(lines.at(-1)).toBe('transformDragFor: target view #2 passed over for owner view #3; one owner (first valid, never stolen; LLP 1071)');
  } finally {
    globalThis.requestAnimationFrame = oldFrame;
  }
});

test('confined axis permits omitting transformgeometry and rejects bounds without x or y', () => {
  const views = new Map(), bindings = new Map();
  const element = (id, extra = {}) => {
    const el = { id, valid: true, dataset: {}, ...extra };
    views.set(id, el);
    return el;
  };
  const clip = element(1), target = element(2), handle = element(3, { $trelease() {} });
  target.parentElement = clip;
  handle.parentElement = target;
  handle.dataset.transformdragfor = target.id;
  const oldFrame = globalThis.requestAnimationFrame;
  globalThis.requestAnimationFrame = fn => fn();
  try {
    const drag = transformDrags({
      w: {}, views, viewId: el => el.id, now: () => 0, inflight: { n: 0 },
      eligible: el => !!el?.valid, say() {},
      api: { attachTransformDrag() {}, transformBinding: b => bindings.set(b.id, b) },
    });
    drag.attach(handle);
    // 2-axis without transformgeometry does not bind.
    drag.reconcile();
    expect(bindings.get(handle.id)?.target ?? null).toBeNull();
    // 1-axis binds without transformgeometry and publishes axis.
    target.dataset.transformdragaxis = 'x';
    drag.reconcile();
    expect(bindings.get(handle.id)?.target).toBe(target.id);
    expect(bindings.get(handle.id)?.axis).toBe('x');
    // Bounds on 2-axis invalidates the binding.
    target.dataset.transformdragaxis = 'both';
    target.dataset.transformdragbounds = '0px 100px';
    drag.reconcile();
    expect(bindings.get(handle.id)?.target).toBeNull();
  } finally {
    globalThis.requestAnimationFrame = oldFrame;
  }
});
