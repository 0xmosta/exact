import { expect, jest, test } from 'bun:test';
import { appendFileSync, existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { analyze, measures, measuresReport, report } from './analyze.mjs';
import { play } from './probe.mjs';

const cover = [466, 678], inner = [951, 669];
const closed = { screen: cover, fixed: [1, 0, 0, 1, 0, 0] };
const open = { screen: inner, fixed: [0, -1, 1, 0, 0, 951] };
const list = { id: 1, shown: true, reach: true, enabled: true, frame: [0, 0, ...cover],
  cs: [466, 2000], off: [0, 0], inset: [0, 0, 0, 0] };

// Play against a recorder that answers the blank check and can change screens during a step.
async function probe(scan, steps = '', navigate) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-feel-')), tracePath = resolve(dir, 'trace.jsonl');
  const emit = (row) => appendFileSync(tracePath, JSON.stringify(row) + '\n');
  const rescan = (next) => emit({ k: 'scan', views: [], ...next });
  const gestures = [];
  const touches = { ask(request) {
    if (request.op === 'screen') return { displays: [cover, [669, 951]] };
    if (request.op !== 'tree') gestures.push(request);
    return navigate?.(request.op, rescan) ?? { injected: { start: Date.now(), end: Date.now() } };
  } };
  jest.useFakeTimers();
  try {
    emit({ k: 'hello', screen: cover, media: 0, wall: Date.now() });
    if (scan) rescan(scan);
    const run = play({ touches, tracePath, steps, script: 'short' });
    if (!scan) await expect(run).rejects.toThrow('key window');
    else {
      let done = false;
      const played = run.finally(() => { done = true; });
      for (let i = 0; !done && i < 100; i++) {
        if (existsSync(`${tracePath}.check`)) {
          rmSync(`${tracePath}.check`);
          emit({ k: 'checked' });
        }
        jest.advanceTimersByTime(1000);
        await Promise.resolve();
      }
      expect(done).toBe(true);
      await played;
    }
    return gestures;
  } finally {
    jest.useRealTimers();
    rmSync(dir, { recursive: true, force: true });
  }
}

test('a Duo drag targets the key window’s screen even when the cover is listed first', async () => {
  const step = 'drag 238,569,238,100';
  expect(await probe(null, step)).toEqual([]);
  const [drag] = await probe(open, step);
  expect(drag).toMatchObject({ op: 'drag', display: inner, screen: [569, 713], screenTo: [100, 713] });
});

test('navigation aims after the label appears and again after the tap changes screens', async () => {
  const [tap, drag] = await probe(closed, 'tap "Read";drag 200,350,200,100', (op, rescan) => {
    if (op === 'tree') {
      rescan(open);
      return { frame: [0, 0, ...inner], elements: [{ label: 'Read', frame: [200, 80, 76, 40] }] };
    }
    if (op === 'tap') rescan(closed);
  });
  expect(tap).toMatchObject({ display: inner, screen: [100, 713] });
  expect(drag).toMatchObject({ display: cover, screen: [200, 350], screenTo: [200, 100] });
});

test('a floating key window does not shift the underlying list or its status bar', async () => {
  const window = { ...closed, statusBar: [0, 0, 466, 54] };
  const touches = await probe({ screen: cover, fixed: [1, 0, 0, 1, 135, 85], views: [{ ...list, window }] });
  expect(touches[0]).toMatchObject({ display: cover, screen: [233, 578], screenTo: [233, 100] });
  expect(touches.find((t) => t.op === 'tap')).toMatchObject({ screen: [373, 27] });
});

test('the open Duo taps the two-point bar over the list and skips a hidden bar', async () => {
  const pane = { ...list, frame: [0, 0, 475.67, 669] };
  const tap = async (statusBar) => (await probe({ ...open, statusBar, views: [pane] })).find((t) => t.op === 'tap');
  expect(await tap([0, 0, 951, 2])).toMatchObject({ point: [381, 1], screen: [1, 570] });
  expect(await tap(null)).toBeUndefined();
});

// A tap that opened a row while the list moved 4 pt a frame toward its start from offset `from`, 0.1 s in (content
// 1,456 pt in a 700 pt port: its end is at 756).
const tapTrace = (from) => {
  const list = { id: 2, cls: 'ScrollView', cs: [400, 1456], reach: true, shown: true, frame: [0, 100, 400, 700], inset: [0, 0, 0, 0], off: [0, 0] };
  const frames = Array.from({ length: 20 }, (_, i) => ({
    t: 100 + i / 60, dt: 1000 / 60, v: 2, oy: from - 4 * i, it: 0, ib: 0, ch: 1456, bh: 700, mv: 1, busy: 1, own: 0, c: 100 + i / 60 + 0.001,
  }));
  const t = { hello: { media: 100, wall: 0, maxFps: 60 }, frames, touches: [{ t: 100.1, ph: 'began' }, { t: 100.16, ph: 'ended' }],
    scans: [{ t: 99, views: [list] }, { t: 101, views: [{ ...list, shown: false }] }], blanks: [], bchecks: [], checked: [], wheres: [] };
  return analyze(t, { gestures: [{ name: 'tap-decelerating', kind: 'tap', start: 100, end: 300 }], listId: 2 });
};

// Past its end the list takes the touch as a tap, as UIKit does (a collection view selects the row): nothing to judge.
test('a tap while the list bounces back from its end is not judged', () => {
  expect(tapTrace(800).tapToStop).toMatchObject({ pastEnd: true, activated: true, verdict: { stop: 'n/a' } });
  expect(tapTrace(700).tapToStop).toMatchObject({ pastEnd: false, activated: true, verdict: { stop: 'bad' } });
});

test('without a status-bar tap the report leaves out scroll to top', () => {
  expect(report(tapTrace(700))).not.toContain('status-bar scroll to top');
});

// A measured step's window: the frames in it, its late frames and whose their sampled time was; frames and samples
// outside the window are not counted.
test('a measured step counts its window alone', () => {
  const t = {
    hello: { media: 100, wall: 0, maxFps: 60 },
    frames: [
      { t: 99.9, dt: 16.7, busy: 50 },
      { t: 100.1, dt: 16.7, busy: 4 }, { t: 100.2, dt: 100, busy: 80 }, { t: 100.3, dt: 16.7, busy: 3 },
      { t: 103, dt: 200, busy: 150 },
    ],
    wheres: [
      { t: 100.2, dt: 100, ms: { 'Exact host · UIKit': 60, 'app code · maps': 15 } },
      { t: 103, dt: 200, ms: { 'app JS': 150 } },
    ],
  };
  const [m] = measures(t, [{ name: 'measure tap "Info"', kind: 'measure', start: 0, end: 1000 }, { name: 'step tap', kind: 'tap', start: 0, end: 10 }]);
  expect(m.step).toBe('tap "Info"');
  expect(m.busyMs).toBe(87);
  expect(m.lateFrames).toBe(1);
  expect(m.lateMs).toBe(83);
  expect(m.by.map((b) => [b.who, b.ms])).toEqual([['Exact host', 60], ['app code', 15]]);
  expect(measuresReport([m])).toContain('Exact host 60 ms (in UIKit 60) · app code 15 ms (in maps 15)');
  expect(measures({ ...t, hello: null }, [])).toEqual([]);
});
