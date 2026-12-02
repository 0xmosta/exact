import { expect, test } from 'bun:test';
import process from 'node:process';
import { serverCount, spent, STILL_LIMIT, threadCounts } from './server.mjs';

const DISPLAY = 'com.apple.coreanimation.display.primary', COMMIT = 'com.apple.coreanimation.render-server';
const reading = (display, commit, others = 0) => ({ threads: [[1, '', others], [2, COMMIT, commit], [3, DISPLAY, display], [4, 'com.apple.coreanimation.display.primary-1', 0]] });

test('the display threads and the commit thread count what they did between readings, a thread begun since from zero', () => {
  const a = reading(100, 10, 5).threads, b = [...reading(400, 30, 900).threads, [5, 'com.apple.coreanimation.display.external-0', 50]];
  // The unnamed thread's 895 instructions, a worker's or the touches', are left out
  expect(spent(a, b)).toEqual({ display: 350, commit: 20 });
});

test('a fling\'s counts are an update\'s, measured only with a still second before it and every reading read', () => {
  const still = reading(1_000, 0), before = reading(1_000 + STILL_LIMIT, 0), after = reading(1_000 + STILL_LIMIT + 300_000_000, 15_000_001);
  expect(serverCount([still, before, after], 100)).toEqual({ display: 3_000_000, commit: 150_000 });
  // More than a frame's worth drawn while the app was settled
  expect(serverCount([still, reading(1_001 + STILL_LIMIT, 0), after], 100).unmeasured).toBe('its display threads counted 1.00M instructions in the second before the fling, more than a frame\'s worth, so the screen was not still');
  expect(serverCount([still, before, before], 100).unmeasured).toBe('its display threads counted 0 instructions over 100 updates');
  const failed = { error: 'the simulator lists no running backboardd, the render server\'s process' };
  expect(serverCount([failed, before, after], 100)).toEqual({ unmeasured: failed.error });
});

test.skipIf(process.platform !== 'darwin')('a process\'s threads are read by name, each with a count that grows with its work', () => {
  const total = (threads) => threads.reduce((n, [, , instructions]) => n + instructions, 0);
  const first = threadCounts(process.pid);
  let sum = 0;
  for (let i = 0; i < 1_000_000; i++) sum += i;
  const later = threadCounts(process.pid);
  expect(sum).toBeGreaterThan(0);
  expect(total(later)).toBeGreaterThan(total(first) + 1_000_000);
  // Bun names its worker threads; the names decode to their text and no further
  expect(later.some(([, name]) => /^[\x20-\x7e]+$/.test(name))).toBe(true);
});
