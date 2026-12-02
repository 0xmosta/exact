import { expect, test } from 'bun:test';
import process from 'node:process';
import { serverCount, spent, STILL_LIMIT, summary, threadCounts, traceFrames } from './server.mjs';

const DISPLAY = 'com.apple.coreanimation.display.primary', COMMIT = 'com.apple.coreanimation.render-server';
const reading = (display, commit, others = 0) => ({ threads: [[1, '', others], [2, COMMIT, commit], [3, DISPLAY, display], [4, 'com.apple.coreanimation.display.primary-1', 0]] });

test('the display threads, the commit thread and the rest count what they did between readings, a thread begun since from zero', () => {
  const a = reading(100, 10, 5).threads, b = [...reading(400, 30, 900).threads, [5, 'com.apple.coreanimation.display.external-0', 50]];
  expect(spent(a, b)).toEqual({ display: 350, commit: 20, rest: 895 });
});

test('a fling\'s counts are an update\'s, measured only with a still second before it and every reading read', () => {
  const still = reading(1_000, 0), before = reading(1_000 + STILL_LIMIT, 0), after = reading(1_000 + STILL_LIMIT + 300_000_000, 15_000_001);
  expect(serverCount([still, before, after], 100)).toEqual({ display: 3_000_000, commit: 150_000, rest: 0 });
  // More than a frame's worth drawn while the app was settled
  expect(serverCount([still, reading(1_001 + STILL_LIMIT, 0), after], 100).unmeasured).toBe('its display threads counted 1.00M instructions in the second before the fling, more than a frame\'s worth, so the screen was not still');
  expect(serverCount([still, before, before], 100).unmeasured).toBe('its display threads counted 0 instructions over 100 updates');
  const failed = { error: 'the simulator lists no running backboardd, the render server\'s process' };
  expect(serverCount([failed, before, after], 100)).toEqual({ unmeasured: failed.error });
});

test('launches\' counts are summarized by their median and range, the unmeasured kept apart with why', () => {
  const counted = (display) => ({ display, commit: 10, rest: display * 2 });
  expect(summary([counted(300), counted(100), { unmeasured: 'its fling did not qualify: did not decelerate' }, counted(200)])).toEqual({
    launches: 3, unmeasured: ['its fling did not qualify: did not decelerate'],
    display: { median: 200, low: 100, high: 300 }, commit: { median: 10, low: 10, high: 10 }, rest: { median: 400, low: 200, high: 600 },
  });
  // An even number of launches takes the middle two's mean
  expect(summary([counted(100), counted(201)]).display).toEqual({ median: 151, low: 100, high: 201 });
  expect(summary([{ unmeasured: 'x' }])).toEqual({ launches: 0, unmeasured: ['x'] });
});

test('a trace counts the frames its display threads began in a window, by values written once and referred to after', () => {
  // As `xctrace export` writes Core Animation's events: times in nanoseconds since the trace began
  const xml = '<trace-query-result><node><schema name="kdebug"/>'
    + '<row><event-time id="1" fmt="00:00.100">100000000</event-time><thread id="2" fmt="com.apple.coreanimation.render-server (0x1) (backboardd, pid: 9)"><tid id="3" fmt="0x1">1</tid></thread><kdebug-code id="4" fmt="0x3">3</kdebug-code><kdebug-func id="5" fmt="START">1</kdebug-func></row>'
    + '<row><event-time id="6" fmt="00:00.200">200000000</event-time><thread id="7" fmt="com.apple.coreanimation.display.primary (0x2) (backboardd, pid: 9)"><tid id="8" fmt="0x2">2</tid></thread><kdebug-code ref="4"/><kdebug-func ref="5"/></row>'
    + '<row><event-time id="9" fmt="00:00.201">201000000</event-time><thread ref="7"/><kdebug-code ref="4"/><kdebug-func id="10" fmt="END">2</kdebug-func></row>'
    + '<row><event-time id="11" fmt="00:00.210">210000000</event-time><thread ref="7"/><kdebug-code id="12" fmt="0x97">151</kdebug-code><kdebug-func ref="5"/></row>'
    + '<row><event-time id="15" fmt="00:00.220">220000000</event-time><thread ref="7"/><kdebug-code ref="4"/><kdebug-func id="16" fmt="POINT">0</kdebug-func></row>'
    + '<row><event-time id="13" fmt="00:00.300">300000000</event-time><thread ref="7"/><kdebug-code ref="4"/><kdebug-func ref="5"/></row>'
    + '<row><event-time id="14" fmt="00:00.400">400000000</event-time><thread ref="7"/><kdebug-code ref="4"/><kdebug-func ref="5"/></row>'
    + '</node></trace-query-result>';
  // The commit thread's start, an end, a point and code 0x97 are not frames; the frame at 400 ms is after the window
  expect(traceFrames(xml, 5_000, 5_150, 5_350)).toBe(2);
  expect(traceFrames(xml, 5_000, 0, 10_000)).toBe(3);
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
