import { expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { hostname, tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { driveStore, exclusiveWebStore, removeDriveStore } from './agent-launch.mjs';
import { sweepTestStores } from './agent-test.mjs';
import { resolveApp } from './app.mjs';

test('exclusiveWebStore removes browser-owner on failed launch once Chrome exit is confirmed, and keeps it when unconfirmed', async () => {
  const base = mkdtempSync(resolve(tmpdir(), 'exact-web-store-cleanup-'));
  const env = { XDG_CACHE_HOME: base, HOME: base };
  const app = resolveApp('caltrain');
  try {
    // Launch fails AFTER Chrome started, and Chrome's exit is confirmed -> browser-owner is removed so removeDriveStore cleans up.
    const confirmedOpts = { app: 'caltrain', browser: 'chrome', storage: 'failed-exited', env };
    const confirmedStore = driveStore(app, confirmedOpts.storage, env);
    mkdirSync(confirmedStore.profile, { recursive: true });
    await expect(exclusiveWebStore(confirmedOpts, async ({ beforeSpawn, onProcess, onExitConfirmed }) => {
      beforeSpawn();
      onProcess({ pid: 999999 });
      onExitConfirmed();
      throw new Error('page never booted');
    })).rejects.toThrow('page never booted');
    expect(existsSync(resolve(`${confirmedStore.base}-locks`, confirmedOpts.storage, 'browser-owner'))).toBe(false);
    expect(await removeDriveStore(confirmedStore, confirmedOpts.storage)).toBe(true);
    expect(existsSync(confirmedStore.profile)).toBe(false);
    expect(existsSync(resolve(`${confirmedStore.base}-locks`, confirmedOpts.storage))).toBe(false);

    // Launch fails AFTER Chrome started, and exit is NOT confirmed -> browser-owner stays so removeDriveStore retains the profile.
    const survivingOpts = { app: 'caltrain', browser: 'chrome', storage: 'failed-alive', env };
    const survivingStore = driveStore(app, survivingOpts.storage, env);
    mkdirSync(survivingStore.profile, { recursive: true });
    await expect(exclusiveWebStore(survivingOpts, async ({ beforeSpawn, onProcess }) => {
      beforeSpawn();
      onProcess({ pid: process.pid });
      throw new Error('Chrome did not exit');
    })).rejects.toThrow('Chrome did not exit');
    expect(existsSync(resolve(`${survivingStore.base}-locks`, survivingOpts.storage, 'browser-owner'))).toBe(true);
    expect(await removeDriveStore(survivingStore, survivingOpts.storage)).toBe(false);
    expect(existsSync(survivingStore.profile)).toBe(true);
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
});

/** What `script` prints, each line as JSON. It runs in an app with two files of two tests, and stands in for a module
 * of this folder with `instead(name, replace)`. */
function inApp(script) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-unclean-close-')), check = resolve(dir, 'check.mjs');
  const files = ['app.test.contract', 'more.test.contract'].map(name => resolve(dir, name));
  writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    button "Press" testId="p"\n');
  for (const file of files) writeFileSync(file, 'test "first"\n  tap "p"\n\ntest "second"\n  tap "p"\n');
  writeFileSync(check, `
    import { mock } from 'bun:test';
    const dir = ${JSON.stringify(dir)}, files = ${JSON.stringify(files)};
    const at = name => new URL(name, ${JSON.stringify(import.meta.url)}).href;
    const instead = async (name, replace) => { const own = { ...await import(at(name)) }; mock.module(at(name), () => ({ ...own, ...replace })); };
    const stuck = async () => { throw new Error('Chrome 7 did not exit'); };
    ${script}
    process.exit(0);
  `);
  try {
    const run = spawnSync(process.execPath, [check], { encoding: 'utf8', timeout: 180_000 });
    expect(run.status, run.stdout + run.stderr).toBe(0);
    return run.stdout.trim().split('\n').map(line => JSON.parse(line));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('a browser that does not exit after a test leaves the results of the file standing, and that test out of the cache', () => {
  expect(inApp(`
    let opened = 0;
    await instead('./agent.mjs', { open: async () => {
      const first = !opened++;
      return {
        host: 'web', session: 'main', now: 0,
        op: async () => ({ clock: 0, lines: [] }), tap: async () => ({ tapped: 1 }),
        clock: async () => ({ clock: 0, settled: true }), logs: async () => ({ lines: [] }),
        state: async () => ({ mutationRequests: 0, slots: {}, pending: [], failed: {} }),
        close: async () => { if (first) await stuck(); },
      };
    } });
    const { runTests } = await import(at('./agent-test.mjs')), kept = [];
    const testCache = { prepareRun: async () => ({ lookup: t => ({ cacheable: true, name: t.name }), record: slot => kept.push(slot.name) }) };
    const { passed, failed, results, unclean } = await runTests({ host: 'web', app: dir, file: files[0], jobs: 1, testCache });
    console.log(JSON.stringify({ passed, failed, names: results.map(r => r.name), unclean, kept }));
  `)).toEqual([{ passed: 2, failed: 0, names: ['first', 'second'], unclean: ['first: Chrome 7 did not exit'], kept: ['second'] }]);
}, 180_000);

test('the shared browser of several files says in JSON that it did not exit, and nothing when it did', () => {
  const lines = close => inApp(`
    const { main } = await import(at('./agent.mjs'));
    const code = await main(['web', '--app', dir, '--json', '--test', files[0], '--test', files[1]], {
      runTests: async () => ({ passed: 1, failed: 0, results: [] }), createWebTestPool: () => ({ close: ${close} }) });
    console.log(code);
  `).map(line => line.unclean ?? line.passed ?? line);
  expect(lines('stuck')).toEqual([1, 1, ['Chrome 7 did not exit'], 0]);
  expect(lines('async () => {}')).toEqual([1, 1, 0]);
}, 180_000);

test('verify lists what did not end after a test, and has no such list otherwise', () => {
  expect(inApp(`
    let ran = 0;
    await instead('./agent-test.mjs', { runTests: async () => ({ passed: 1, failed: 0, results: [], ...(ran++ ? {} : { unclean: ['first: Chrome 7 did not exit'] }) }) });
    const { tests } = await import(at('./verify.mjs')), app = { dir, selector: dir, id: 'com.exact.unclean', manifest: {} };
    for (let run = 0; run < 2; run++) console.log(JSON.stringify(await tests('web', app, dir, null, files)));
  `)).toEqual([{ passed: 2, failed: 0, results: [], unclean: ['first: Chrome 7 did not exit'] }, { passed: 2, failed: 0, results: [] }]);
}, 180_000);

test('sweepTestStores preserves dead-driver stores held by a live browser-owner or SingletonLock and sweeps unheld ones', () => {
  const root = mkdtempSync(resolve(tmpdir(), 'exact-sweep-stores-'));
  const base = resolve(root, 'agent-web-abc'), locks = `${base}-locks`;
  const deadDriver = 2147483000;
  const host = hostname();
  const liveOwner = `${host}-${process.pid}`;
  const deadOwner = `${host}-${deadDriver}`;
  try {
    const ownedByRecord = `app.test.r${deadDriver}-aaaaaa.t0`;
    const ownedBySingleton = `app.test.r${deadDriver}-bbbbbb.t0`;
    const staleStore = `app.test.r${deadDriver}-cccccc.t0`;
    const liveDriver = `app.test.r${process.pid}-dddddd.t0`;

    for (const name of [ownedByRecord, ownedBySingleton, staleStore, liveDriver]) {
      mkdirSync(resolve(base, name), { recursive: true });
      mkdirSync(resolve(locks, name), { recursive: true });
    }
    writeFileSync(resolve(locks, ownedByRecord, 'browser-owner'), liveOwner);
    // Empty browser-owner (driver died before recording PID), live SingletonLock.
    writeFileSync(resolve(locks, ownedBySingleton, 'browser-owner'), '');
    symlinkSync(liveOwner, resolve(base, ownedBySingleton, 'SingletonLock'));
    // Dead browser-owner and dead SingletonLock -> safe to sweep.
    writeFileSync(resolve(locks, staleStore, 'browser-owner'), deadOwner);
    symlinkSync(deadOwner, resolve(base, staleStore, 'SingletonLock'));

    sweepTestStores(base, 'app.test');

    expect(existsSync(resolve(base, ownedByRecord))).toBe(true);
    expect(existsSync(resolve(locks, ownedByRecord))).toBe(true);
    expect(existsSync(resolve(base, ownedBySingleton))).toBe(true);
    expect(existsSync(resolve(locks, ownedBySingleton))).toBe(true);
    expect(existsSync(resolve(base, liveDriver))).toBe(true);
    expect(existsSync(resolve(base, staleStore))).toBe(false);
    expect(existsSync(resolve(locks, staleStore))).toBe(false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
