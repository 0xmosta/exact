// A resource's answers on the JS target, over the runtime's own modules in Bun (js-runtime-harness.mjs).
import { expect, test } from 'bun:test';
import { runtimeHarness } from './js-runtime-harness.mjs';

const { freshRuntime } = runtimeHarness();

// A Rust source's answer at once outside its shape fails the resource with `shape`, as a TypeScript source's reply
// does: the commit stands and the last answer shows (runner `shaped_answer`). With nothing to show, neither an
// answer nor an `else`, the shape refusal refuses the commit, as the runner's does.
test('an answer at once outside its shape fails the resource and the commit stands', async () => {
  const { res, W, data, commit, sig, act, journal } = await freshRuntime('shape-now');
  data.answer = (source, [mode]) => (source === 'shapeProbe' ? { v: mode === 'good' ? 1 : 'extra' } : null);
  const mode = sig('good', 's');
  let probe;
  commit(() => { probe = res('shapeProbe', 'shapeProbe', () => [mode()], undefined, undefined, 'n', 0); probe(); });
  act(() => W(mode, 'extra'))();
  expect([mode(), probe(), probe.f(), probe.e()?.[0]]).toEqual(['extra', 1, true, 'shape']);
  const bare = res('bareProbe', 'shapeProbe', () => ['extra'], undefined, undefined, 'n');
  expect(commit(() => bare())).toBe(false);
  expect(journal.at(-1)).toContain('bareProbe: the answer does not conform to its shape');
});

// A refused commit lets its tickets go before any reply is heard (request-send.js `send` runs once the commit
// stands), so the rejection of an answer it asked reaches no one.
test('a rejected answer whose commit was refused is no unhandled rejection, and one still asked fails', async () => {
  const { res, mut, M, data, commit, sig, Refusal } = await freshRuntime('let-go');
  const pending = [];
  data.answer = source => source === 'unshaped' ? { v: 1 } : { promise: new Promise((_, reject) => pending.push(reject)) };
  const unhandled = [], listen = e => unhandled.push(e.message);
  process.on('unhandledRejection', listen);
  try {
    const items = res('items', 'items', () => [], undefined, undefined, 's', '');
    const saved = mut('saved', sig(null), [], 's'), other = mut('other', sig(null), [], 's');
    expect(commit(() => { items(); throw new Refusal('refused'); })).toBe(false);
    // The second send's answer is outside its shape, which refuses the commit after the first has asked.
    expect(commit(() => { M(saved, 'save', []); M(other, 'unshaped', []); })).toBe(false);
    expect(commit(() => items())).toBe(true);
    expect(pending).toHaveLength(3);
    for (const [i, reject] of pending.entries()) reject(new Error(`answer ${i} rejected`));
    // Bun reports an unhandled rejection after the microtasks of the task that made it.
    await new Promise(done => setTimeout(done, 0));
    expect(unhandled).toEqual([]);
    expect([items.f(), items.e()?.[1]]).toEqual([true, 'answer 2 rejected']);
  } finally { process.off('unhandledRejection', listen); }
});
