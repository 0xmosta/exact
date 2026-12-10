// `perf render` (agent-render.mjs, LLP 1144 D10): the CLI's table, `expect render`'s counts over a reply of known rows,
// the step's words, the session's request, which each host's handler answers, and its refusal inside a gesture.
import { test, expect } from 'bun:test';
import { open } from './agent-session.mjs';
import { render } from './agent-inspect.mjs';
import { duringAllowed, duringOp, heldRead, parseDrag } from './agent-drag.mjs';
import { expectRender, isRenderStep, renderExpectation, renderStep } from './agent-render.mjs';

const columns = ['kind', 'place', 'node', 'top', 'height', 'count', 'shown', 'pixels'];
// A bar's filter fixed over a scroller whose content has two rounded clips shown and one below the port, a mask, and
// a mask no node holds below the port
const reply = {
  mounted: 40,
  layers: 30,
  bounds: 9_000_000,
  features: { mask: [1, 300_000], group: [0, 0], shadow: [0, 0], corner: [2, 500_000], filter: [1, 60_000], rasterize: [0, 0], material: [0, 0] },
  private: { backdrop: [0, 0], portal: [0, 0] },
  columns,
  rows: [
    ['filter', 'fixed', 'bar', 0, 60, 1, 1, 60_000],
    ['corner', 'content', 'card', 16, 148, 1, 1, 400_000],
    ['mask', 'content', 'faded', 180, 100, 1, 1, 300_000],
    ['corner', 'content', 'avatar', 200, 40, 1, 1, 100_000],
    ['corner', 'content', 'card-below', 2000, 148, 1, 0, 0],
    ['mask', 'content', '', 2400, 20.5, 2, 0, 0],
  ],
  scroller: 'feed',
  offset: 0,
  ms: 1.23,
};

test('the text names the counts, each kind, and the rows with the most pixels first', () => {
  expect(render('perf', reply)).toBe(
    [
      '40 layers mounted, 30 shown over 9,000,000 px · content of feed at 0 pt · read in 1.23 ms',
      'kind       layers   pixels',
      'mask            1  300,000',
      'group           0        0',
      'shadow          0        0',
      'corner          2  500,000',
      'filter          1   60,000',
      'rasterize       0        0',
      'material        0        0',
      'backdrop        0        0',
      'portal          0        0',
      '',
      'rows with the most pixels (6 of 6; --json lists them all):',
      'kind    place    node         shown   pixels  y (pt)',
      'corner  content  card        1 of 1  400,000  16 to 164',
      'mask    content  faded       1 of 1  300,000  180 to 280',
      'corner  content  avatar      1 of 1  100,000  200 to 240',
      'filter  fixed    bar         1 of 1   60,000  0 to 60',
      'mask    content  ""          0 of 2        0  2400 to 2420.5',
      'corner  content  card-below  0 of 1        0  2000 to 2148',
    ].join('\n'),
  );
  const unfollowed = render('perf', { ...reply, scroller: undefined, rows: [], private: { backdrop: 'unavailable', portal: 'unavailable' }, landing: true, loading: 2, drawing: true, moving: true, rastering: 3 });
  expect(unfollowed.split('\n')[0]).toBe(
    '40 layers mounted, 30 shown over 9,000,000 px · no scroller followed: every row is fixed · read in 1.23 ms · the app\'s work still landing · 2 pictures still loading · canvases or SVG pictures still drawing · still moving · 3 paragraphs still rastering',
  );
  expect(unfollowed).toContain('backdrop   unavailable');
  expect(unfollowed).not.toContain('rows with the most pixels');
});

test('expect render counts the layers a kind shows, in a scroller and outside named nodes, or their pixels', () => {
  const holds = st => renderExpectation(reply, { compare: '==', ...st });
  // The clip below the port is mounted, not shown
  expect(holds({ kind: 'corner', value: 2 })).toBeNull();
  expect(holds({ kind: 'corner', compare: '<=', value: 1 })).toBe('expected corner layers shown <= 1; found 2 layers over 500,000 px: card (1 shown, 400,000 px), avatar (1 shown, 100,000 px)');
  expect(holds({ kind: 'corner', scroller: 'feed', except: ['avatar'], value: 1 })).toBeNull();
  expect(holds({ kind: 'corner', scroller: 'feed', except: ['avatar', 'card'], value: 0 })).toBeNull();
  expect(holds({ kind: 'corner', scroller: 'feed', except: ['avatar'], value: 0 })).toBe('expected corner layers shown in "feed"\'s content except "avatar" == 0; found 1 layer over 400,000 px: card (1 shown, 400,000 px)');
  expect(holds({ kind: 'corner', compare: '<=', value: 3 })).toBeNull();
  expect(holds({ kind: 'corner', pixels: true, compare: '<=', value: 500_000 })).toBeNull();
  expect(holds({ kind: 'corner', pixels: true, compare: '<=', value: 499_999 })).toMatch(/^expected corner pixels <= 499,999; found 2 layers over 500,000 px/);
  // The bar is fixed: a scroller's content leaves it out
  expect(holds({ kind: 'filter', value: 1 })).toBeNull();
  expect(holds({ kind: 'filter', scroller: 'feed', value: 0 })).toBeNull();
  expect(holds({ kind: 'group', value: 0 })).toBeNull();
  // A budget read before the screen settled holds nothing, however it compares
  expect(renderExpectation({ ...reply, loading: 1, rastering: 2 }, { kind: 'group', compare: '==', value: 0 })).toBe(
    'the screen did not settle, so its inventory holds no budget: 1 picture still loading, 2 paragraphs still rastering',
  );
  expect(renderExpectation({ ...reply, moving: true }, { kind: 'group', compare: '==', value: 0 })).toMatch(/: still moving$/);
  expect(renderExpectation({ ...reply, drawing: true }, { kind: 'group', compare: '==', value: 0 })).toMatch(/: canvases or SVG pictures still drawing$/);
  expect(renderExpectation({ ...reply, private: { backdrop: 'unavailable' } }, { kind: 'backdrop', compare: '==', value: 0 })).toBe(
    'this build cannot tell backdrop layers, which only a development build names',
  );
  // Pixels are the rows' raw areas summed after the filter, then rounded: 100.4 + 100.4 is 201, where rounding each
  // row would make it 200
  const fractions = { ...reply, rows: [['mask', 'content', 'a', 0, 1, 1, 1, 100.4], ['mask', 'content', 'b', 0, 1, 1, 1, 100.4], ['mask', 'content', 'c', 0, 1, 1, 1, 0.7]] };
  expect(renderExpectation(fractions, { kind: 'mask', pixels: true, except: ['c'], compare: '==', value: 201 })).toBeNull();
  expect(renderExpectation(fractions, { kind: 'mask', pixels: true, compare: '==', value: 202 })).toBeNull();
  // and the same rows give the same sum in any order: 0.10 + 0.35 + 0.05 adds to under a half in floating point
  const third = ['mask', 'content', 'd', 0, 1, 1, 1];
  for (const order of [[0.1, 0.35, 0.05], [0.1, 0.05, 0.35]]) {
    expect(renderExpectation({ ...reply, rows: order.map((p, i) => [...third.slice(0, 2), `n${i}`, ...third.slice(3), p]) }, { kind: 'mask', pixels: true, compare: '==', value: 1 })).toBeNull();
  }
  const many = { ...reply, rows: Array.from({ length: 7 }, (_, i) => ['mask', 'content', `p${i}`, i * 20, 20, 1, 1, 100 * (i + 1)]) };
  expect(renderExpectation(many, { kind: 'mask', compare: '==', value: 0 })).toBe(
    'expected mask layers shown == 0; found 7 layers over 2,800 px: p6 (1 shown, 700 px), p5 (1 shown, 600 px), p4 (1 shown, 500 px), p3 (1 shown, 400 px), p2 (1 shown, 300 px), and 2 more nodes',
  );
});

test('the step takes a scroller, quoted as tree takes a target, and refuses other words', async () => {
  const asked = [];
  const s = { host: 'ios', render: async options => (asked.push(options), reply) };
  await renderStep(s, 'perf render');
  await renderStep(s, 'perf render --scroller feed');
  await renderStep(s, 'perf render --scroller "Status --json cards"');
  await renderStep(s, 'perf render --scroller "the \\"best\\" cards"');
  expect(asked).toEqual([{}, { scroller: 'feed' }, { scroller: 'Status --json cards' }, { scroller: 'the "best" cards' }]);
  for (const line of ['perf render feed', 'perf render --scroller', 'perf render --scroller "Status cards', 'perf render --scroller "feed'])
    await expect(renderStep(s, line)).rejects.toThrow('perf render [--scroller <target>]');
  await expect(renderStep(s, 'perf render --json')).rejects.toThrow('--json is a flag of the drive');
  await expect(renderStep(s, 'perf render --scroller --json')).rejects.toThrow('--json is a flag of the drive');
  // The CLI's `perf` takes the step by its unquoted word: `perf "render"` is the work under a target named render
  expect(['perf render', ' perf  render --scroller feed', 'perf "render"', 'perf renderer'].map(isRenderStep)).toEqual([true, true, false, false]);
  // A test's step asks for its scroller's content
  expect(await expectRender(s, { kind: 'filter', scroller: 'feed', compare: '==', value: 0 })).toBeNull();
  expect(asked.at(-1)).toEqual({ scroller: 'feed' });
});

test('the session asks the host for the inventory, a scroller by its view id or page, and a host without one says why', async () => {
  const asked = [];
  const ask = async req => {
    asked.push(req);
    if (req.op === 'tree') return { nodes: [{ id: 7, props: { testId: 'feed' } }] };
    return req.op === 'perf' ? reply : {};
  };
  const phone = await open({ host: 'ios', device: true }, { openDevice: async () => ({ host: 'ios', ask, close: async () => {} }) });
  expect(await phone.render()).toBe(reply);
  await phone.render({ scroller: 'feed' });
  await phone.render({ scroller: 'page' });
  expect(asked.filter(r => r.op === 'perf')).toEqual([{ op: 'perf', render: true }, { op: 'perf', render: true, scroller: 7 }, { op: 'perf', render: true, scroller: 'page' }]);
  // The host's own handler refuses, and the driver passes its reason on
  const refusal = 'perf render: the render inventory counts UIKit\'s layers, on iOS';
  const web = await open({ host: 'ios', device: true }, { openDevice: async () => ({ host: 'web', ask: async req => (asked.push(req), { error: refusal }), close: async () => {} }) });
  await expect(web.render()).rejects.toThrow(`perf: ${refusal}`);
  expect(asked.at(-1)).toEqual({ op: 'perf', render: true });
});

test('a gesture runs no perf render, which reads the screen at rest, and runs perf of a target named render', async () => {
  expect([duringAllowed('perf render'), duringAllowed('perf render --scroller feed'), duringAllowed('perf "render"')]).toEqual([false, false, true]);
  const asked = [];
  await duringOp({ perf: async target => (asked.push(target), {}) }, 'perf "render"');
  expect(asked).toEqual(['render']);
  expect(() => parseDrag({}, '0 120 hold 500 during "perf render"')).toThrow('tap … drag … during: perf render reads the screen at rest; read it after the release');
  const s = { contact: { whole: { id: 7, hold: 0, queue: [] } } };
  expect(() => heldRead(s, 'perf render', () => {})).toThrow('not perf render, which reads the screen at rest): tap up or tap cancel before `perf render`');
});
