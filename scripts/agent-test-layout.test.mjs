import { afterAll, test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { planDragStep } from './agent-drag-during.mjs';
import { open } from './agent.mjs';
import { layoutExpectation, runTests } from './agent-test.mjs';
import { serveBuildTree } from '../host/web/serve.mjs';
import { engineTests } from './coverage.mjs';
import { contractTool } from './tools.mjs';

const engineTest = await engineTests(['chromium']);
const scratches = [];
const scratch = (prefix) => { const dir = mkdtempSync(join(tmpdir(), prefix)); scratches.push(dir); return dir; };
afterAll(() => { for (const dir of scratches) rmSync(dir, { recursive: true, force: true }); });

test('expect layout compares right-hand box measures with offsets, within, and two-decimal boundaries', async () => {
  const tree = [
    { id: 1, type: 'View', props: { testId: 'row' } },
    { id: 2, type: 'View', props: { testId: 'row-at' } },
  ];
  const makeSession = (rowTop, restTop) => ({
    layout: async (id) => ({
      node: { space: { viewport: id === 1 ? { x: 0, y: rowTop, w: 120, h: 40 } : { x: 0, y: restTop, w: 120, h: 40 } } },
    }),
  });
  const check = (rowTop, restTop, comparison, offset, tolerance) =>
    layoutExpectation(makeSession(rowTop, restTop), tree, {
      target: 'row',
      dimension: 'top',
      comparison,
      value: { target: 'row-at', dimension: 'top', ...(offset === undefined ? {} : { offset }) },
      ...(tolerance === undefined ? {} : { tolerance }),
    });

  // An exact two-decimal boundary must hold even when binary addition rounds it.
  for (const base of [20, 1.14]) {
    const below = Number((base + 1.99).toFixed(2));
    const exact = Number((base + 2.00).toFixed(2));
    const above = Number((base + 2.01).toFixed(2));
    expect(await check(below, base, 'at-least', 2)).not.toBeNull();
    expect(await check(below, base, 'equal', 2)).not.toBeNull();
    expect(await check(below, base, 'at-most', 2)).toBeNull();

    expect(await check(exact, base, 'at-least', 2)).toBeNull();
    expect(await check(exact, base, 'equal', 2)).toBeNull();
    expect(await check(exact, base, 'at-most', 2)).toBeNull();

    expect(await check(above, base, 'at-least', 2)).toBeNull();
    expect(await check(above, base, 'equal', 2)).not.toBeNull();
    expect(await check(above, base, 'at-most', 2)).not.toBeNull();
  }

  // A subtraction offset on each operator and a fractional addition.
  expect(await check(17.99, 20, 'at-most', -2)).toBeNull();
  expect(await check(17.99, 20, 'equal', -2)).not.toBeNull();
  expect(await check(17.99, 20, 'at-least', -2)).not.toBeNull();
  expect(await check(18.00, 20, 'at-most', -2)).toBeNull();
  expect(await check(18.00, 20, 'equal', -2)).toBeNull();
  expect(await check(18.00, 20, 'at-least', -2)).toBeNull();
  expect(await check(18.01, 20, 'at-most', -2)).not.toBeNull();
  expect(await check(18.01, 20, 'equal', -2)).not.toBeNull();
  expect(await check(18.01, 20, 'at-least', -2)).toBeNull();
  expect(await check(0.3, 0.1, 'equal', 0.2)).toBeNull();
  expect(await check(0.3, 0.1, 'at-least', 0.2)).toBeNull();
  expect(await check(0.3, 0.1, 'at-most', 0.2)).toBeNull();

  // `within` applies to the right side after its offset on every operator.
  expect(await check(21.49, 20, 'at-least', 2, 0.5)).not.toBeNull();
  expect(await check(21.50, 20, 'at-least', 2, 0.5)).toBeNull();
  expect(await check(21.50, 20, 'equal', 2, 0.5)).toBeNull();
  expect(await check(22.50, 20, 'equal', 2, 0.5)).toBeNull();
  expect(await check(22.51, 20, 'equal', 2, 0.5)).not.toBeNull();
  expect(await check(22.50, 20, 'at-most', 2, 0.5)).toBeNull();
  expect(await check(22.51, 20, 'at-most', 2, 0.5)).not.toBeNull();

  // A zero offset preserves the unshifted comparison at a tolerance boundary.
  const narrowTolerance = 0.009999999999999;
  for (const [comparison, left, right] of [
    ['equal', 20.01, 20],
    ['at-most', 20.01, 20],
    ['at-least', 20, 20.01],
  ]) {
    expect(await check(left, right, comparison, undefined, narrowTolerance)).toBeNull();
    expect(await check(left, right, comparison, 0, narrowTolerance)).toBeNull();
  }

  // Failure messages name both measured values, the offset, the target, and the operator.
  expect((await check(20, 25, 'equal', 0)).message).toBe(
    'top of "row" is 20, expected == top of "row-at" + 0 (25 + 0 = 25) (its box is 120×40)',
  );
  expect((await check(20, 20, 'at-least', 2)).message).toBe(
    'top of "row" is 20, expected >= top of "row-at" + 2 (20 + 2 = 22) (its box is 120×40)',
  );
  expect((await check(20, 20, 'at-most', -2)).message).toBe(
    'top of "row" is 20, expected <= top of "row-at" - 2 (20 - 2 = 18) (its box is 120×40)',
  );
  expect((await check(20, 20, 'equal', 2)).message).toBe(
    'top of "row" is 20, expected == top of "row-at" + 2 (20 + 2 = 22) (its box is 120×40)',
  );
  expect((await check(20, 20, 'at-least', 2, 0.5)).message).toBe(
    'top of "row" is 20, expected >= top of "row-at" + 2 (20 + 2 = 22) within 0.5 pt (its box is 120×40)',
  );
  expect((await check(3.13, 1.14, 'at-least', 2)).message).toBe(
    'top of "row" is 3.13, expected >= top of "row-at" + 2 (1.14 + 2 = 3.14) (its box is 120×40)',
  );
  for (const pos of [0, 20, 1000]) {
    expect(await check(pos, pos, 'at-least', 1e-16)).not.toBeNull();
    expect(await check(pos, pos, 'equal', 1e-16)).not.toBeNull();
    expect(await check(pos, pos, 'at-most', 1e-16)).toBeNull();
    expect(await check(pos, pos, 'at-least', 1e-16, 0)).not.toBeNull();
    expect(await check(pos, pos, 'at-least', 2e-16, 1e-16)).not.toBeNull();
    expect(await check(pos, pos, 'at-least', 2e-16, 2e-16)).toBeNull();
    expect(await check(pos, pos, 'at-most', -1e-16)).not.toBeNull();
  }
  expect(await layoutExpectation(makeSession(0, 0), tree, {
    target: 'row', dimension: 'top', comparison: 'equal', value: 4e-16, tolerance: 1e-16,
  })).not.toBeNull();
  expect(await check(1000.30, 1000.10, 'equal', 0.2)).toBeNull();
  expect(await check(21.30, 20.00, 'equal', 1.1, 0.2)).toBeNull();
  expect(await check(21.31, 20.00, 'equal', 1.1, 0.2)).not.toBeNull();
  expect(await check(22, 20, 'at-least', 2.0000000000000004, 3e-16)).not.toBeNull();
  expect(await check(22, 20, 'at-least', 2.0000000000000004, 4e-16)).toBeNull();
  // Shifted target keeps full precision so the failure message shows the difference that missed.
  expect((await check(22, 20, 'at-least', 2.00000000001)).message).toBe(
    'top of "row" is 22, expected >= top of "row-at" + 2.00000000001 (20 + 2.00000000001 = 22.00000000001) (its box is 120×40)',
  );
  expect((await check(22, 20, 'at-least', 2.0000000000000004)).message).toBe(
    'top of "row" is 22, expected >= top of "row-at" + 2.0000000000000004 (20 + 2.0000000000000004 = 22.0000000000000004) (its box is 120×40)',
  );
  expect((await check(0, 0, 'at-least', 1e-16)).message).toBe(
    'top of "row" is 0, expected >= top of "row-at" + 1e-16 (0 + 1e-16 = 0.0000000000000001) (its box is 120×40)',
  );
  expect((await check(20, 20, 'at-least', 1e-16)).message).toBe(
    'top of "row" is 20, expected >= top of "row-at" + 1e-16 (20 + 1e-16 = 20.0000000000000001) (its box is 120×40)',
  );
  expect((await check(-20, -20, 'at-least', 1e-50)).message).toBe(
    `top of "row" is -20, expected >= top of "row-at" + 1e-50 (-20 + 1e-50 = -19.${'9'.repeat(50)}) (its box is 120×40)`,
  );
  // Without an offset, the failure message stays unchanged.
  expect((await check(20, 25, 'equal', undefined)).message).toBe(
    'top of "row" is 20, expected top of "row-at" (25) (its box is 120×40)',
  );
});

engineTest.chromium('expect layout offset proves a pressed face translates while held on the web JS target and fails at rest', async () => {
  const dir = scratch('exact-layout-offset-');
  const contractFile = join(dir, 'app.contract');
  const testFile = join(dir, 'app.test.contract');
  const plan = join(dir, 'app.plan');
  const dist = join(dir, 'dist');
  // No return transition: releasing the press snaps back immediately, so the offset
  // assertion can only pass while the contact is genuinely held down.
  writeFileSync(contractFile, `component App
  state pressed = false
  action onDown
    pressed = true
  action onUp
    pressed = false
  view
    column padding="20px"
      box testId="row-at" width=120 height=40
        button "Row" testId="row" width=120 height=40 pointerdown=onDown pointerup=onUp
          translate=(pressed ? "0 6px" : "0 0")
`);
  writeFileSync(testFile, `test "released face matches marker"
  tap "row" drag 0 0 press 300 hold 300 during "tree" "layout row" "layout row-at"
  expect layout "row" top == layout "row-at" top
  expect layout "row" bottom == layout "row-at" top + 40
test "offset fails after release"
  tap "row" drag 0 0 press 300
  expect layout "row" top >= layout "row-at" top + 2
`);
  const root = fileURLToPath(new URL('..', import.meta.url));
  const compiler = contractTool({ targetDir: process.env.CARGO_TARGET_DIR });
  expect(compiler).not.toBeNull();
  const compile = spawnSync(compiler.cmd, [...compiler.pre, 'build', contractFile, '-o', plan], { cwd: root, env: compiler.env, encoding: 'utf8' });
  expect(compile.status, compile.stderr).toBe(0);
  writeFileSync(join(dir, 'app.json'), JSON.stringify({
    name: 'LayoutOffset',
    app: { id: 'test.layout.offset', name: 'LayoutOffset' },
    host: { web: {} },
    rust: false,
  }));
  const compiledTests = spawnSync(compiler.cmd, [...compiler.pre, 'test', testFile, '--app', dir], { cwd: root, env: compiler.env, encoding: 'utf8' });
  expect(compiledTests.status, compiledTests.stderr).toBe(0);
  const { tests } = JSON.parse(compiledTests.stdout);
  const [pressStep, releasedEqualStep] = tests[0].steps;
  const pressedOffsetStep = tests[1].steps[1];
  expect(pressedOffsetStep).toMatchObject({
    op: 'expect-layout',
    target: 'row',
    dimension: 'top',
    comparison: 'at-least',
    value: { target: 'row-at', dimension: 'top', offset: 2 },
  });
  const build = spawnSync(process.execPath, ['host/web-js/build.mjs', 'layout-offset', '--plan', plan, '--out', dist, '--render', 'none'],
    { cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, encoding: 'utf8' });
  expect(build.status, build.stderr).toBe(0);
  const server = createServer((req, res) => serveBuildTree(dist, req, res));
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const url = `http://127.0.0.1:${server.address().port}/`;
  try {
    // Authored drags can collect layout replies during contact. Check those replies
    // with the compiled assertions after lift.
    const s = await open({ host: 'web', app: dir, webDist: dist, url });
    try {
      const { drag } = planDragStep(s, pressStep);
      const dragReply = await s.tap(pressStep.target, { drag });
      expect(dragReply.error).toBeUndefined();
      expect(dragReply.during).toHaveLength(3);
      const [{ nodes }, ...boxes] = dragReply.during;
      const sample = { layout: (id) => boxes.find(({ node }) => node?.id === id) };
      expect(await layoutExpectation(sample, nodes, pressedOffsetStep)).toBeNull();
      expect((await layoutExpectation(sample, nodes, releasedEqualStep))?.message).toBe(
        'top of "row" is 26, expected top of "row-at" (20) (its box is 120×40)',
      );
    } finally {
      await s.close();
    }

    // End-to-end authored test runner check on the same web JS build.
    const r = await runTests({ host: 'web', file: testFile, app: dir, webDist: dist, url });
    expect(r.results[0].failures).toEqual([]);
    expect([r.passed, r.failed]).toEqual([1, 1]);
    expect(r.results[1].failures).toHaveLength(1);
    expect(r.results[1].failures[0]).toContain(
      'top of "row" is 20, expected >= top of "row-at" + 2 (20 + 2 = 22) (its box is 120×40)',
    );
  } finally {
    server.close();
  }
}, 180_000);
