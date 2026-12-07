import { beforeAll, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createApp } from '../game/new.mjs';
import { faultGrants, faultRequest, fetchOrigins, nativeFetchOrigins, resolveFaultPrefix } from './agent-test.mjs';
import { EXE } from './paths.mjs';
import { builtContract, compilerCargo, ROOT } from './tools.mjs';

const AGENT_MODULE = JSON.stringify(fileURLToPath(new URL('./agent.mjs', import.meta.url)));
const AGENT_TEST_MODULE = JSON.stringify(fileURLToPath(new URL('./agent-test.mjs', import.meta.url)));
const stubAgentHeader = `
  import assert from 'node:assert/strict';
  import { mock } from 'bun:test';
  import * as agent from ${AGENT_MODULE};
  const stubOpen = (open) => mock.module(${AGENT_MODULE}, () => ({ ...agent, open }));
`;

beforeAll(() => {
  const targetDir = process.env.CARGO_TARGET_DIR;
  const debug = targetDir ? resolve(ROOT, targetDir, 'debug', `contract${EXE}`) : undefined;
  if (builtContract(process.env, debug ? { debug } : {})) return;
  const build = compilerCargo('build', process.env, targetDir);
  const r = spawnSync(build.cmd, build.pre, { cwd: ROOT, env: build.env, encoding: 'utf8', timeout: 300_000 });
  expect(r.status, r.stderr || r.error?.message).toBe(0);
}, 300_000);

const ISOLATED_ENV_KEYS = [
  'CARGO_TARGET_DIR', 'EXACT_APPLE_OUTPUT', 'EXACT_BAKE_OUTPUT', 'EXACT_UPDATE_TRUST', 'EXACT_WINDOWS_OUTPUT',
  'EXACT_BACKEND_ORIGIN', 'PORT', 'EXACT_IOS_SIM_ARCH', 'EXACT_LINUX_BIN', 'EXACT_ANDROID_BIN',
  'EXACT_MAC_BIN', 'EXACT_WINDOWS_BIN', 'EXACT_ANDROID_READER', 'EXACT_WEB_DIST', 'EXACT_APP_DIR',
];
function cleanChildEnv(overrides = {}) {
  const env = { ...process.env };
  for (const k of ISOLATED_ENV_KEYS) delete env[k];
  for (const [k, v] of Object.entries(overrides)) {
    if (v === undefined) delete env[k];
    else env[k] = v;
  }
  return env;
}

test('net.fetch loopback grants match loopback fault prefixes without warning and diagnose path aliases (#2298)', () => {
  const warnings = [], dir = mkdtempSync(join(tmpdir(), 'exact-loopback-origins-'));
  try {
    mkdirSync(join(dir, '.gen'), { recursive: true });
    mkdirSync(join(dir, '.exact'), { recursive: true });
    writeFileSync(join(dir, 'app.json'), '{}');
    writeFileSync(join(dir, '.exact/typescript-inputs.json'), JSON.stringify({ modules: [['app.ts', join(dir, 'app.ts')]], types: [] }));
    writeFileSync(join(dir, '.gen/admission-data.js'), 'export const tsGrantSet = { entries: [[1, "development net.fetch loopback", ["fetch-loopback"]]] };');
    writeFileSync(join(dir, 'app.ts'), "export const grants = 'net.fetch loopback';\n");
    expect(fetchOrigins(dir)).toEqual(['loopback']);
    expect(nativeFetchOrigins(dir, {})).toEqual(['loopback']);
    for (const prefix of ['http://127.0.0.1:56886/blank.html', 'http://127.2.3.4:8080/a', 'http://localhost:3000/api', 'https://[::1]:8443/x', 'http://127.0.0.1:']) {
      expect(faultRequest('fail', ['fetch', prefix], ['loopback'], s => warnings.push(s))).toEqual({ op: 'prefer', faults: { fail: prefix } });
    }
    expect(warnings).toEqual([]);
    for (const prefix of ['http://example.com/a', 'http://127.0.0.1.evil.com/a', 'ftp://localhost/a']) {
      faultRequest('fail', ['fetch', prefix], ['loopback'], s => warnings.push(s));
    }
    expect(warnings).toHaveLength(3);
    expect(() => faultRequest('fail', ['fetch', '/x'], ['loopback'])).toThrow(/loopback grant names no port/);
    expect(() => faultRequest('pass', ['fetch', 'backend'], ['loopback'])).toThrow(/loopback grant names no port/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('net.fetch self resolves relative path and self aliases on web and refuses native (#2317)', () => {
  const warnings = [], dir = mkdtempSync(join(tmpdir(), 'exact-self-origins-'));
  try {
    mkdirSync(join(dir, '.gen'), { recursive: true });
    mkdirSync(join(dir, '.exact'), { recursive: true });
    writeFileSync(join(dir, 'app.json'), '{}');
    writeFileSync(join(dir, '.exact/typescript-inputs.json'), JSON.stringify({ modules: [['app.ts', join(dir, 'app.ts')]], types: [] }));
    writeFileSync(join(dir, '.gen/admission-data.js'), 'export const tsGrantSet = { entries: [[1, "net.fetch self", ["fetch-self"]]] };');
    writeFileSync(join(dir, 'app.ts'), "export const grants = 'net.fetch self';\n");
    expect(fetchOrigins(dir)).toEqual(['self']);
    expect(nativeFetchOrigins(dir, {})).toEqual(['self']);

    expect(resolveFaultPrefix('self', ['self'], s => warnings.push(s), { host: 'web' })).toBe('/');
    expect(resolveFaultPrefix('self/api/items', ['self'], s => warnings.push(s), { host: 'web' })).toBe('/api/items');
    expect(resolveFaultPrefix('/api/items', ['self'], s => warnings.push(s), { host: 'web' })).toBe('/api/items');
    expect(resolveFaultPrefix('backend/api', ['http://127.0.0.1:4790'], s => warnings.push(s), { host: 'web' })).toBe('http://127.0.0.1:4790/api');
    expect(warnings).toEqual([]);

    expect(() => resolveFaultPrefix('/api/items', ['self'], () => {}, { host: 'ios' })).toThrow(/only available on web/);
    expect(() => resolveFaultPrefix('self', ['self'], () => {}, { host: 'macos' })).toThrow(/only available on web/);
    expect(() => resolveFaultPrefix('/api/items', ['self', 'https://api.example.com'], () => {}, { host: 'web' })).toThrow(/ambiguous between net\.fetch self/);
    expect(resolveFaultPrefix('self/api/items', ['self', 'https://api.example.com'], () => {}, { host: 'web' })).toBe('/api/items');
    expect(() => resolveFaultPrefix('self/api', ['https://api.example.com'], () => {}, { host: 'web' })).toThrow(/requires a net\.fetch self grant/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('faultGrants reads net.fetch grants under --url when webDist or EXACT_WEB_DIST names a build (#2569)', () => {
  const dir = mkdtempSync(join(tmpdir(), 'exact-url-grants-'));
  try {
    mkdirSync(join(dir, '.gen'), { recursive: true });
    writeFileSync(join(dir, '.gen/admission-data.js'), 'export const tsGrantSet = { entries: [[1, "net.fetch self", ["fetch-self"]]] };');
    expect(faultGrants({ host: 'web', url: undefined, webDist: dir, env: {} })).toEqual(['self']);
    expect(faultGrants({ host: 'web', url: 'http://127.0.0.1:4123/', webDist: dir, env: {} })).toEqual(['self']);
    expect(faultGrants({ host: 'web', url: 'http://127.0.0.1:4123/', webDist: undefined, env: { EXACT_WEB_DIST: dir } })).toEqual(['self']);
    expect(faultGrants({ host: 'web', url: 'http://127.0.0.1:4123/', webDist: undefined, env: {} })).toEqual([]);
    expect(faultGrants({ host: 'ios', url: undefined, webDist: dir, env: { EXACT_WEB_DIST: dir } })).toEqual([]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a fault prefix past a granted origin matches it only at a path boundary, as the host matches a URL', async () => {
  const { prefixMatchesGrants } = await import('./agent-origins.mjs');
  const granted = ['http://localhost:3000', 'https://api.example.com'];
  for (const prefix of ['http://localhost:3000', 'http://localhost:3000/api', 'http://localhost:30', 'https://api.example.com/v1'])
    expect(prefixMatchesGrants(prefix, granted)).toBe(true);
  // No URL under a granted origin starts with these, so the fault changes nothing (host/web/faults.js `url.startsWith(prefix)`).
  for (const prefix of ['http://localhost:30001/api', 'https://api.example.com.evil/v1', 'https://api.example.comx'])
    expect(prefixMatchesGrants(prefix, granted)).toBe(false);
});

test('runTests skips tests scoped to another host before resolving fetch faults, counting fresh, or launching (#3609)', () => {
  const parent = realpathSync(mkdtempSync(join(tmpdir(), 'exact-3609-scope-')));
  try {
    const dir = join(parent, 'rustapp');
    createApp(dir, { rust: true });
    const webFile = join(dir, 'web.test.contract');
    writeFileSync(webFile, [
      'test "offline shows the seed" on web',
      '  fail fetch "/api/"',
      '  expect state ready == true',
      'test "second web test" on web',
      '  fresh',
      '  expect state ready == true',
      '',
    ].join('\n'));
    const iosFile = join(dir, 'ios.test.contract');
    writeFileSync(iosFile, [
      'test "ios only" on ios',
      '  fresh',
      '  fail fetch "/api/"',
      '  expect state ready == true',
      '',
    ].join('\n'));
    const mixedFile = join(dir, 'mixed.test.contract');
    writeFileSync(mixedFile, [
      'test "web only" on web',
      '  fail fetch "self/api"',
      '  expect state ready == true',
      'test "native runs"',
      '  expect state ready == true',
      '',
    ].join('\n'));
    const badNativeFile = join(dir, 'bad-native.test.contract');
    writeFileSync(badNativeFile, 'test "self on native"\n  fail fetch "self/api"\n  expect state ready == true\n');
    const selfApp = join(parent, 'selfapp');
    createApp(selfApp);
    mkdirSync(join(selfApp, '.exact'), { recursive: true });
    mkdirSync(join(selfApp, 'dist/.gen'), { recursive: true });
    writeFileSync(join(selfApp, '.exact/typescript-inputs.json'), JSON.stringify({ modules: [['app.ts', join(selfApp, 'app.ts')]], types: [] }));
    writeFileSync(join(selfApp, 'dist/.gen/admission-data.js'), 'export const tsGrantSet = { entries: [[1, "net.fetch self", ["fetch-self"]]] };');
    writeFileSync(join(selfApp, 'app.ts'), "export const grants = 'net.fetch self';\nexport const greeting = () => ({ text: 'hi' });\n");
    const fixtureEnv = {
      XDG_CACHE_HOME: join(parent, 'cache'),
      EXACT_UPDATE_TRUST: 'development',
      EXACT_BUN_LOADED: '',
    };
    const script = join(parent, 'check.mjs');
    writeFileSync(script, stubAgentHeader + `
      let opens = 0;
      const fakeSession = (host = 'ios') => ({
        host, now: 0,
        op: async (req) => req?.op === 'boxes'
          ? { scale: 2, boxes: {}, origins: {}, sizes: {}, spaces: {}, spaceOwners: {}, spacers: {}, anchors: {}, stickies: {}, stickyRules: {} }
          : req?.op === 'tree' ? { nodes: [] } : { clock: 0, lines: [] },
        clock: async () => ({}),
        state: async () => ({ mutationRequests: 0, slots: { ready: true } }),
        logs: async () => ({ lines: [] }),
        close: async () => {},
      });
      stubOpen(async () => { opens++; throw new Error('host launch must not be reached'); });
      const { runTests } = await import(${AGENT_TEST_MODULE});
      const env = ${JSON.stringify(fixtureEnv)};

      const seen = [];
      const allSkipped = await runTests({ host: 'ios', app: ${JSON.stringify(dir)}, file: ${JSON.stringify(webFile)}, env, atResult: (r) => seen.push(r) });
      assert.equal(opens, 0);
      assert.deepEqual(
        { passed: allSkipped.passed, failed: allSkipped.failed, skipped: allSkipped.skipped, results: allSkipped.results },
        { passed: 0, failed: 0, skipped: 2, results: [
          { name: 'offline shows the seed', index: 0, failures: [], notes: [], skipped: 'on web' },
          { name: 'second web test', index: 1, failures: [], notes: [], skipped: 'on web' },
        ] },
      );
      assert.deepEqual(seen, allSkipped.results);

      // The rule holds on the web too: an \`on ios\` test's fetch fault is not resolved there.
      const webSeen = [];
      const webSkipped = await runTests({ host: 'web', app: ${JSON.stringify(dir)}, file: ${JSON.stringify(iosFile)}, env, atResult: (r) => webSeen.push(r) });
      assert.equal(opens, 0);
      assert.deepEqual(
        { passed: webSkipped.passed, failed: webSkipped.failed, skipped: webSkipped.skipped, results: webSkipped.results },
        { passed: 0, failed: 0, skipped: 1, results: [
          { name: 'ios only', index: 0, failures: [], notes: [], skipped: 'on ios' },
        ] },
      );
      assert.deepEqual(webSeen, webSkipped.results);

      stubOpen(async () => { opens++; return fakeSession(); });
      const mixed = await runTests({ host: 'ios', app: ${JSON.stringify(selfApp)}, file: ${JSON.stringify(mixedFile)}, env });
      assert.equal(opens, 1);
      assert.equal(mixed.passed, 1);
      assert.equal(mixed.failed, 0);
      assert.equal(mixed.skipped, 1);
      assert.deepEqual(mixed.results[0], { name: 'web only', index: 0, failures: [], notes: [], skipped: 'on web' });
      assert.equal(mixed.results[1].name, 'native runs');
      assert.equal(mixed.results[1].index, 1);
      assert.deepEqual(mixed.results[1].failures, []);

      // One-sidedness: an unscoped test with a web-only prefix still fails loudly on native before launching.
      let threw = null;
      try {
        await runTests({ host: 'ios', app: ${JSON.stringify(selfApp)}, file: ${JSON.stringify(badNativeFile)}, env });
      } catch (e) { threw = e.message; }
      assert.match(threw ?? '', /only available on web/);
      assert.equal(opens, 1);

      // In-scope fetch faults still rewrite in place on \`tests\` and reach \`open\`.
      const openedFailFetch = [];
      stubOpen(async (opts) => { opens++; openedFailFetch.push(opts.failFetch); return fakeSession(opts.host); });
      const webMixed = await runTests({ host: 'web', app: ${JSON.stringify(selfApp)}, webDist: ${JSON.stringify(join(selfApp, 'dist'))}, file: ${JSON.stringify(mixedFile)}, env });
      assert.equal(webMixed.passed, 2);
      assert.equal(webMixed.failed, 0);
      assert.equal(webMixed.skipped, 0);
      assert.deepEqual(openedFailFetch, ['/api', undefined]);
    `);
    const childEnv = cleanChildEnv({
      CARGO_TARGET_DIR: process.env.CARGO_TARGET_DIR,
      EXACT_UPDATE_TRUST: 'development',
    });
    const r = spawnSync(process.execPath, [script], { env: childEnv, encoding: 'utf8', timeout: 30_000 });
    expect(r.status, r.stdout + r.stderr).toBe(0);
    expect(r.stderr).not.toContain('fresh: reseeding');
  } finally {
    rmSync(parent, { recursive: true, force: true });
  }
}, 30_000);
