// Driver plumbing for `fail source` / `pass source`: launch specs, CLI fault requests,
// and arranged vs unarranged resource and mutation failure accounting (#2294 Phase 1).
import { expect, test } from 'bun:test';
import { faultSpecOf } from '../host/web/faults.js';
import { failureMark, faultSpec, unarranged } from './agent-launch-facts.mjs';
import { faultRequest } from './agent-prefer.mjs';

test('faultRequest parses fail source and pass source CLI forms', () => {
  expect(faultRequest('fail', ['source', 'loadItems'])).toEqual({
    op: 'prefer',
    faults: { failSource: 'loadItems' },
  });
  expect(faultRequest('fail', ['source', 'loadItems', 'disk full'])).toEqual({
    op: 'prefer',
    faults: { failSource: 'loadItems', message: 'disk full' },
  });
  expect(faultRequest('fail', ['source', 'loadItems', 'times', '2'])).toEqual({
    op: 'prefer',
    faults: { failSource: 'loadItems', times: 2 },
  });
  expect(faultRequest('fail', ['source', 'loadItems', 'disk full', 'times', '3'])).toEqual({
    op: 'prefer',
    faults: { failSource: 'loadItems', message: 'disk full', times: 3 },
  });
  expect(faultRequest('pass', ['source', 'loadItems'])).toEqual({
    op: 'prefer',
    faults: { passSource: 'loadItems' },
  });
  expect(() => faultRequest('fail', ['source'])).toThrow(/fail source/);
  expect(() => faultRequest('fail', ['source', 'loadItems', 'times', '0'])).toThrow(/positive integer/);
  expect(() => faultRequest('pass', ['source'])).toThrow(/pass source/);
});

test('faultSpec validates and round-trips source fault payloads', () => {
  const line = faultSpecOf([{
    family: 'source',
    prefix: 'loadItems',
    message: 'disk full',
    times: 2,
    left: 1,
    hits: 1,
    failureHits: 1,
    armed: true,
  }]);
  expect(faultSpec(line)).toBe(line);
  const minimal = faultSpecOf([{
    family: 'source',
    prefix: 'saveItem',
    times: null,
    left: null,
    hits: 0,
    failureHits: 0,
    armed: true,
  }]);
  expect(faultSpec(minimal)).toBe(minimal);
  expect(() => faultSpec('loadItems\t-\t-\t0\t1\t{"source":true,"message":123}')).toThrow(/message must be a string/);
});

test('unarranged treats arranged resource and mutation source faults as arranged without masking unrelated failures', async () => {
  const markOf = state => failureMark({ state: async () => state, op: async () => ({ next: 0 }) });
  const before = await markOf({ faults: [], failed: {}, mutationFailures: {} });

  const afterArranged = await markOf({
    faults: [
      { family: 'source', prefix: 'loadItems', message: 'boom', hits: 1, failureHits: 1, armed: true },
      { family: 'source', prefix: 'saveItem', message: 'read only', hits: 1, failureHits: 1, armed: true },
    ],
    failed: { items: 'boom' },
    mutationFailures: { save: { code: 'error', message: 'read only' } },
  });
  expect(unarranged(before, afterArranged)).toEqual([]);

  // An unrelated mutation failure with a different message or code is NOT masked by an armed source fault.
  const afterUnrelated = await markOf({
    faults: [{ family: 'source', prefix: 'saveItem', message: 'read only', hits: 1, failureHits: 1, armed: true }],
    failed: {},
    mutationFailures: {
      save: { code: 'error', message: 'read only' },
      other: { code: 'storage', message: 'quota exceeded' },
    },
  });
  expect(unarranged(before, afterUnrelated)).toEqual(['send other failed (storage: quota exceeded)']);

  // A source fault that did NOT fire (`failureHits === 0`) does NOT excuse a failure.
  const afterUnfired = await markOf({
    faults: [{ family: 'source', prefix: 'saveItem', message: 'read only', hits: 0, failureHits: 0, armed: true }],
    failed: {},
    mutationFailures: { save: { code: 'error', message: 'read only' } },
  });
  expect(unarranged(before, afterUnfired)).toEqual(['send save failed (error: read only)']);
});
