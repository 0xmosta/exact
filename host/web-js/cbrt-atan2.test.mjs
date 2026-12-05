// LLP 1017.003 §Refused (2026-12-05, expo/exact#2786): `cbrt(x)` and `atan2(y, x)` on the web JS target.
// ECMA-262 special cases match across `roster.js` and a compiled bundle rendered in Chromium.
import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import * as roster from './roster.js';
import { webCompilerFrom } from './module.mjs';
import { serveBuildTree } from '../web/serve.mjs';
import { chromium, suiteBrowser } from '../../scripts/agent-launch.mjs';
import { need } from '../../scripts/coverage.mjs';

const chromeTest = need('chrome', chromium().unavailable);
const browserBuildTest = need(
  'fixture',
  webCompilerFrom() ? null : 'build the compiler first: cargo build -p exact-web-js',
  { test: chromeTest },
);

// Ordinary finite results may differ in the last bits across JS engines; exact
// signed-zero, axis, infinity, and NaN cases are asserted with Object.is / exact text.
const expectClose = (got, want, label) => {
  expect(Number.isFinite(got), `${label}: expected finite number, got ${got}`).toBe(true);
  expect(Math.abs(got - want), `${label}: got ${got}, want ${want}`).toBeLessThanOrEqual(1e-12);
};
const expectCloseList = (raw, wants, label) => {
  const parts = raw.split(' ');
  expect(parts.length, `${label}: ${JSON.stringify(raw)}`).toBe(wants.length);
  wants.forEach((want, i) => {
    expect(parts[i].length, `${label}[${i}]: empty token`).toBeGreaterThan(0);
    expectClose(Number(parts[i]), want, `${label}[${i}]`);
  });
};

test('roster.js exports Math.cbrt and Math.atan2 with ECMA-262 special cases', () => {
  expect(roster.x_cbrt).toBe(Math.cbrt);
  expect(roster.x_atan2).toBe(Math.atan2);
  const { x_cbrt, x_atan2 } = roster;
  const PI = Math.PI, PI2 = Math.PI / 2, PI4 = Math.PI / 4, PI34 = 3 * Math.PI / 4;

  // ECMA-262 §21.3.2.9 Math.cbrt
  expect(Number.isNaN(x_cbrt(NaN))).toBe(true);
  expect(Object.is(x_cbrt(0), 0)).toBe(true);
  expect(Object.is(x_cbrt(-0), -0)).toBe(true);
  expect(x_cbrt(Infinity)).toBe(Infinity);
  expect(x_cbrt(-Infinity)).toBe(-Infinity);
  expectClose(x_cbrt(27), 3, 'cbrt(27)');
  expectClose(x_cbrt(-8), -2, 'cbrt(-8)');
  expectClose(x_cbrt(0.125), 0.5, 'cbrt(0.125)');

  // ECMA-262 §21.3.2.5 Math.atan2: NaN, axes with signed zeros, infinities, then finite quadrants
  for (const [y, x] of [[NaN, 1], [1, NaN], [NaN, NaN]]) expect(Number.isNaN(x_atan2(y, x))).toBe(true);
  const exactCases = [
    [1, Infinity, 0], [-1, Infinity, -0],
    [1, -Infinity, PI], [-1, -Infinity, -PI],
    [0, 1, 0], [0, 0, 0], [0, -0, PI], [0, -1, PI],
    [-0, 1, -0], [-0, 0, -0], [-0, -0, -PI], [-0, -1, -PI],
    [1, 0, PI2], [1, -0, PI2], [-1, 0, -PI2], [-1, -0, -PI2],
    [Infinity, 1, PI2], [-Infinity, 1, -PI2],
    [Infinity, Infinity, PI4], [Infinity, -Infinity, PI34],
    [-Infinity, Infinity, -PI4], [-Infinity, -Infinity, -PI34],
  ];
  for (const [y, x, want] of exactCases) expect(Object.is(x_atan2(y, x), want), `atan2(${y}, ${x})`).toBe(true);
  const quadrantCases = [
    [1, 1, PI4], [1, -1, PI34], [-1, -1, -PI34], [-1, 1, -PI4], [0.05, -0.05, PI34],
  ];
  for (const [y, x, want] of quadrantCases) expectClose(x_atan2(y, x), want, `atan2(${y}, ${x})`);
});

browserBuildTest('compiled cbrt and atan2 run in Chromium across ECMA-262 special cases', async () => {
  const root = resolve(import.meta.dir, '../..'), dir = mkdtempSync(resolve(tmpdir(), 'exact-cbrt-atan2-'));
  const dist = resolve(dir, 'dist');
  let browser, server;
  try {
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'MathOps', app: { id: 'test.math', name: 'MathOps' }, host: { web: {} } }));
    writeFileSync(resolve(dir, 'app.contract'), [
      'component App',
      '  derive c = cbrt(27)',
      '  derive neg = cbrt(-8)',
      '  derive zeros = `${1 / cbrt(0)} ${1 / cbrt(-0)}`',
      '  derive cinf = `${cbrt(1 / 0)} ${cbrt(-1 / 0)} ${cbrt(0 / 0)}`',
      '  derive quads = `${atan2(1, 1)} ${atan2(1, -1)} ${atan2(-1, -1)} ${atan2(-1, 1)}`',
      '  derive axes = `${1 / atan2(0, 1)} ${1 / atan2(-0, 1)} ${1 / atan2(0, 0)} ${1 / atan2(-0, 0)} ${atan2(0, -0)} ${atan2(-0, -0)} ${atan2(0, -1)} ${atan2(-0, -1)} ${atan2(1, 0)} ${atan2(1, -0)} ${atan2(-1, 0)} ${atan2(-1, -0)}`',
      '  derive infs = `${1 / atan2(1, 1 / 0)} ${1 / atan2(-1, 1 / 0)} ${atan2(1, -1 / 0)} ${atan2(-1, -1 / 0)} ${atan2(1 / 0, 1)} ${atan2(-1 / 0, 1)} ${atan2(1 / 0, 1 / 0)} ${atan2(1 / 0, -1 / 0)} ${atan2(-1 / 0, 1 / 0)} ${atan2(-1 / 0, -1 / 0)}`',
      '  derive nans = `${atan2(0 / 0, 1)} ${atan2(1, 0 / 0)} ${atan2(0 / 0, 0 / 0)}`',
      '  derive oklch = `${cbrt(0.125)} ${atan2(0.05, -0.05)}`',
      '  view',
      '    column',
      '      text `${c} ${neg}` testId="cbrt"',
      '      text zeros testId="czeros"',
      '      text cinf testId="cinf"',
      '      text quads testId="quads"',
      '      text axes testId="axes"',
      '      text infs testId="infs"',
      '      text nans testId="nans"',
      '      text oklch testId="oklch"',
      '',
    ].join('\n'));
    const built = spawnSync(process.execPath, ['host/web-js/build.mjs', 'math', '--out', dist, '--render', 'none'], {
      cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, encoding: 'utf8',
    });
    expect(built.status, built.stdout + built.stderr).toBe(0);
    const emitted = readFileSync(resolve(dist, '.gen/app.js'), 'utf8');
    expect(emitted).toContain('x_cbrt');
    expect(emitted).toContain('x_atan2');

    server = createServer((request, response) => serveBuildTree(dist, request, response));
    await new Promise((ok, fail) => server.once('error', fail).listen(0, '127.0.0.1', ok));
    const url = `http://127.0.0.1:${server.address().port}/`;
    browser = await suiteBrowser();
    const page = await browser.newPage(), errors = [];
    page.on('pageerror', e => errors.push(e.message));
    await page.goto(url);
    await page.waitForSelector('[data-testid="cbrt"]');

    const PI = Math.PI, PI2 = Math.PI / 2, PI4 = Math.PI / 4, PI34 = 3 * Math.PI / 4;
    const text = id => page.locator(`[data-testid="${id}"]`).textContent();
    expectCloseList(await text('cbrt'), [3, -2], 'cbrt');
    expect(await text('czeros')).toBe('Infinity -Infinity');
    expect(await text('cinf')).toBe('Infinity -Infinity NaN');
    expectCloseList(await text('quads'), [PI4, PI34, -PI34, -PI4], 'quads');
    expect(await text('axes')).toBe(`Infinity -Infinity Infinity -Infinity ${PI} ${-PI} ${PI} ${-PI} ${PI2} ${PI2} ${-PI2} ${-PI2}`);
    expect(await text('infs')).toBe(`Infinity -Infinity ${PI} ${-PI} ${PI2} ${-PI2} ${PI4} ${PI34} ${-PI4} ${-PI34}`);
    expect(await text('nans')).toBe('NaN NaN NaN');
    expectCloseList(await text('oklch'), [0.5, PI34], 'oklch');
    expect(errors).toEqual([]);
  } finally {
    if (browser) await browser.close();
    if (server?.listening) {
      server.closeAllConnections();
      await new Promise(ok => server.close(ok));
    }
    rmSync(dir, { recursive: true, force: true });
  }
}, 60_000);
