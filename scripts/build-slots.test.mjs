// Multi-process OS slot contention, SIGKILL recovery, re-entrancy, dynamic job scaling, and single-flight dedup.
import { expect, test } from 'bun:test';
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  acquireSlot,
  acquireSlotSync,
  activeSlotCount,
  applyScaledBuildJobs,
  liveSlotHolders,
  scaledBuildJobs,
  singleFlight,
  slotCap,
  slotSnapshot,
  withSlot,
  withSlotSync,
} from './build-slots.mjs';

const MODULE = fileURLToPath(new URL('./build-slots.mjs', import.meta.url));
const makeDir = (prefix) => mkdtempSync(resolve(tmpdir(), prefix));

function runWorker(code, env) {
  return new Promise((done) => {
    const child = spawn(process.execPath, ['-e', code], { env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    let stdout = '', stderr = '';
    child.stdout.on('data', (d) => { stdout += d; });
    child.stderr.on('data', (d) => { stderr += d; });
    child.on('close', (status, signal) => done({ status, signal, stdout, stderr, pid: child.pid }));
  });
}

test('slotCap derives native-build capacity from RAM and honors env overrides including 0', () => {
  expect(slotCap('native-build', { env: {}, totalMem: 16 * 1024 ** 3 })).toBe(1);
  expect(slotCap('native-build', { env: {}, totalMem: 32 * 1024 ** 3 })).toBe(2);
  expect(slotCap('native-build', { env: {}, totalMem: 128 * 1024 ** 3 })).toBe(3);
  expect(slotCap('native-build', { env: { EXACT_MAX_NATIVE_BUILDS: '0' } })).toBe(0);
  expect(slotCap('native-build', { env: { EXACT_MAX_NATIVE_BUILDS: '5' } })).toBe(5);
  expect(slotCap('native-build', { env: { EXACT_MAX_NATIVE_BUILDS: 'bogus' }, totalMem: 32 * 1024 ** 3 })).toBe(2);
  expect(slotCap('sim-boot', { env: {} })).toBe(2);
  expect(slotCap('sim-boot', { env: { EXACT_MAX_SIM_BOOTS: '0' } })).toBe(0);
  expect(slotCap('sim-boot', { env: { EXACT_MAX_SIM_BOOTS: '4' } })).toBe(4);
});

test('cap 0 disables gating and returns a no-op disabled lease', async () => {
  const dir = makeDir('exact-slots-disabled-');
  try {
    const env = { ...process.env, EXACT_SLOTS_DIR: dir, EXACT_MAX_NATIVE_BUILDS: '0' };
    const syncLease = acquireSlotSync('native-build', { env });
    expect(syncLease.disabled).toBe(true);
    expect(syncLease.slot).toBeNull();
    syncLease.release();
    const asyncLease = await acquireSlot('native-build', { env });
    expect(asyncLease.disabled).toBe(true);
    asyncLease.release();
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('four real processes competing for two slots never exceed cap 2 and report live holders', async () => {
  const dir = makeDir('exact-slots-contention-');
  const events = resolve(dir, 'events.log');
  try {
    const workerCode = `
      import { appendFileSync } from 'node:fs';
      import { withSlot } from ${JSON.stringify(MODULE)};
      const id = process.env.WORKER_ID;
      await withSlot('native-build', { label: 'app-' + id, cap: 2 }, async (lease) => {
        appendFileSync(${JSON.stringify(events)}, JSON.stringify({ ev: 'enter', id, slot: lease.slot, pid: process.pid }) + '\\n');
        await new Promise((r) => setTimeout(r, 180));
        appendFileSync(${JSON.stringify(events)}, JSON.stringify({ ev: 'leave', id, slot: lease.slot, pid: process.pid }) + '\\n');
      });
    `;
    const results = await Promise.all([1, 2, 3, 4].map((id) => runWorker(workerCode, {
      EXACT_SLOTS_DIR: dir,
      EXACT_HELD_SLOTS: '',
      WORKER_ID: String(id),
    })));
    for (const r of results) expect(r.status, r.stderr).toBe(0);
    const log = readFileSync(events, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    let active = 0, peak = 0;
    const activeSlots = new Set();
    for (const entry of log) {
      if (entry.ev === 'enter') {
        expect(activeSlots.has(entry.slot)).toBe(false);
        activeSlots.add(entry.slot);
        active++;
        peak = Math.max(peak, active);
      } else {
        activeSlots.delete(entry.slot);
        active--;
      }
    }
    expect(peak).toBe(2);
    expect(active).toBe(0);
    const waiters = results.filter((r) => r.stderr.includes('build-slot: waiting for native-build'));
    expect(waiters.length).toBeGreaterThanOrEqual(2);
    for (const w of waiters) expect(w.stderr).toMatch(/app-[1-4] \(pid \d+\)/);
    expect(activeSlotCount('native-build', { env: { EXACT_SLOTS_DIR: dir }, cap: 2 })).toBe(0);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 15_000);

test('SIGKILLing a slot holder releases the OS lock immediately so waiters proceed', async () => {
  const dir = makeDir('exact-slots-sigkill-');
  const ready = resolve(dir, 'ready');
  try {
    const holder = spawn(process.execPath, ['-e', `
      import { writeFileSync } from 'node:fs';
      import { acquireSlotSync } from ${JSON.stringify(MODULE)};
      acquireSlotSync('native-build', { label: 'doomed-build', cap: 1 });
      writeFileSync(${JSON.stringify(ready)}, String(process.pid));
      setInterval(() => {}, 10_000);
    `], { env: { ...process.env, EXACT_SLOTS_DIR: dir, EXACT_HELD_SLOTS: '' }, stdio: ['ignore', 'pipe', 'pipe'] });
    // Wait until holder has taken slot 0.
    for (let i = 0; i < 200 && !existsSync(ready); i++) await new Promise((r) => setTimeout(r, 20));
    expect(existsSync(ready)).toBe(true);
    const holders = liveSlotHolders('native-build', { env: { EXACT_SLOTS_DIR: dir }, cap: 1 });
    expect(holders.length).toBe(1);
    expect(holders[0].label).toBe('doomed-build');
    expect(holders[0].pid).toBe(holder.pid);

    // Timeout while held.
    await expect(acquireSlot('native-build', { env: { EXACT_SLOTS_DIR: dir }, cap: 1, waitMs: 80, say: () => {} }))
      .rejects.toMatchObject({ code: 'ESLOT_TIMEOUT' });

    // SIGKILL leaves stale slot-0.owner.json behind, yet kernel releases flock immediately.
    const exited = new Promise((done) => holder.once('close', done));
    holder.kill('SIGKILL');
    await exited;
    expect(existsSync(resolve(dir, 'native-build/slot-0.owner.json'))).toBe(true);
    expect(liveSlotHolders('native-build', { env: { EXACT_SLOTS_DIR: dir }, cap: 1 })).toEqual([]);

    const lease = acquireSlotSync('native-build', { env: { EXACT_SLOTS_DIR: dir }, cap: 1, waitMs: 200, label: 'survivor' });
    expect(lease.slot).toBe(0);
    lease.release();
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 15_000);

test('EXACT_HELD_SLOTS allows nested child builds without self-deadlocking', async () => {
  const dir = makeDir('exact-slots-reentrant-');
  const savedHeld = process.env.EXACT_HELD_SLOTS;
  const savedDir = process.env.EXACT_SLOTS_DIR;
  try {
    process.env.EXACT_SLOTS_DIR = dir;
    delete process.env.EXACT_HELD_SLOTS;
    await withSlot('native-build', { label: 'parent', cap: 1 }, async (outer) => {
      expect(outer.inherited).toBe(false);
      // Same-process nested acquire also inherits.
      const inner = acquireSlotSync('native-build', { label: 'nested-in-process', cap: 1, waitMs: 100 });
      expect(inner.inherited).toBe(true);
      inner.release();
      // Child process inherits EXACT_HELD_SLOTS and does not deadlock on cap=1.
      const child = await runWorker(`
        import { acquireSlotSync } from ${JSON.stringify(MODULE)};
        const lease = acquireSlotSync('native-build', { label: 'child', cap: 1, waitMs: 200 });
        console.log(JSON.stringify({ inherited: lease.inherited, slot: lease.slot }));
        lease.release();
      `, { EXACT_SLOTS_DIR: dir });
      expect(child.status, child.stderr).toBe(0);
      expect(JSON.parse(child.stdout.trim())).toEqual({ inherited: true, slot: null });
    });
    expect(process.env.EXACT_HELD_SLOTS).toBeUndefined();
  } finally {
    if (savedHeld === undefined) delete process.env.EXACT_HELD_SLOTS; else process.env.EXACT_HELD_SLOTS = savedHeld;
    if (savedDir === undefined) delete process.env.EXACT_SLOTS_DIR; else process.env.EXACT_SLOTS_DIR = savedDir;
    rmSync(dir, { recursive: true, force: true });
  }
});

test('async acquireSlot honors AbortSignal while waiting', async () => {
  const dir = makeDir('exact-slots-abort-');
  const ready = resolve(dir, 'ready');
  try {
    const holder = spawn(process.execPath, ['-e', `
      import { writeFileSync } from 'node:fs';
      import { acquireSlotSync } from ${JSON.stringify(MODULE)};
      acquireSlotSync('sim-boot', { label: 'boot-1', cap: 1 });
      writeFileSync(${JSON.stringify(ready)}, '1');
      setInterval(() => {}, 10_000);
    `], { env: { ...process.env, EXACT_SLOTS_DIR: dir, EXACT_HELD_SLOTS: '' }, stdio: ['ignore', 'ignore', 'ignore'] });
    for (let i = 0; i < 200 && !existsSync(ready); i++) await new Promise((r) => setTimeout(r, 20));
    const ac = new AbortController();
    setTimeout(() => ac.abort('cancelled by user'), 80);
    try {
      await expect(acquireSlot('sim-boot', { env: { EXACT_SLOTS_DIR: dir }, cap: 1, signal: ac.signal, say: () => {} }))
        .rejects.toMatchObject({ name: 'AbortError' });
    } finally { holder.kill('SIGKILL'); }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('scaledBuildJobs divides CPUs across concurrent builds without overwriting explicit CARGO_BUILD_JOBS', () => {
  expect(scaledBuildJobs({ active: 0, cpuCount: 12 })).toBeNull();
  expect(scaledBuildJobs({ active: 1, cpuCount: 12 })).toBeNull();
  expect(scaledBuildJobs({ active: 2, cpuCount: 12 })).toBe(6);
  expect(scaledBuildJobs({ active: 3, cpuCount: 10 })).toBe(3);
  expect(scaledBuildJobs({ active: 8, cpuCount: 4 })).toBe(1);
  const scaled = applyScaledBuildJobs({ FOO: '1' }, { active: 2, cpuCount: 12 });
  expect(scaled).toEqual({ env: { FOO: '1', CARGO_BUILD_JOBS: '6' }, jobs: 6 });
  const pinned = applyScaledBuildJobs({ CARGO_BUILD_JOBS: '9' }, { active: 2, cpuCount: 12 });
  expect(pinned).toEqual({ env: { CARGO_BUILD_JOBS: '9' }, jobs: 6 });
});

test('singleFlight runs builder once across three racing processes and recovers if first builder fails', async () => {
  const dir = makeDir('exact-slots-singleflight-');
  const artifact = resolve(dir, 'artifact.txt');
  const countFile = resolve(dir, 'builds.txt');
  try {
    const workerCode = `
      import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
      import { singleFlight } from ${JSON.stringify(MODULE)};
      const res = await singleFlight('shell-key-1', {
        label: 'caltrain ios shell',
        check: () => existsSync(${JSON.stringify(artifact)}) ? readFileSync(${JSON.stringify(artifact)}, 'utf8') : null,
        build: async () => {
          appendFileSync(${JSON.stringify(countFile)}, '1\\n');
          await new Promise((r) => setTimeout(r, 200));
          writeFileSync(${JSON.stringify(artifact)}, 'built-by-' + process.pid);
          return readFileSync(${JSON.stringify(artifact)}, 'utf8');
        },
      });
      console.log(JSON.stringify(res));
    `;
    const results = await Promise.all([1, 2, 3].map(() => runWorker(workerCode, { EXACT_SLOTS_DIR: dir })));
    for (const r of results) expect(r.status, r.stderr).toBe(0);
    const parsed = results.map((r) => JSON.parse(r.stdout.trim()));
    expect(parsed.filter((p) => !p.hit).length).toBe(1);
    expect(parsed.filter((p) => p.hit && p.waited).length).toBe(2);
    expect(new Set(parsed.map((p) => p.value)).size).toBe(1);
    expect(readFileSync(countFile, 'utf8').trim().split('\n').length).toBe(1);

    // Subsequent call takes the lockless fast path.
    const fast = await singleFlight('shell-key-1', {
      env: { EXACT_SLOTS_DIR: dir },
      check: () => readFileSync(artifact, 'utf8'),
      build: () => { throw new Error('must not build on cache hit'); },
    });
    expect(fast).toEqual({ hit: true, waited: false, value: parsed[0].value });

    // Failure recovery: first fails -> second builds cleanly.
    const failArtifact = resolve(dir, 'recover.txt');
    const first = runWorker(`
      import { singleFlight } from ${JSON.stringify(MODULE)};
      try {
        await singleFlight('fail-key', {
          label: 'flaky',
          check: () => null,
          build: async () => { await new Promise((r) => setTimeout(r, 120)); throw new Error('boom'); },
        });
      } catch (e) { console.log(e.message); process.exit(7); }
    `, { EXACT_SLOTS_DIR: dir });
    await new Promise((r) => setTimeout(r, 30));
    const second = runWorker(`
      import { existsSync, readFileSync, writeFileSync } from 'node:fs';
      import { singleFlight } from ${JSON.stringify(MODULE)};
      const res = await singleFlight('fail-key', {
        label: 'retry',
        check: () => existsSync(${JSON.stringify(failArtifact)}) ? readFileSync(${JSON.stringify(failArtifact)}, 'utf8') : null,
        build: async () => { writeFileSync(${JSON.stringify(failArtifact)}, 'ok'); return 'ok'; },
      });
      console.log(JSON.stringify(res));
    `, { EXACT_SLOTS_DIR: dir });
    const [r1, r2] = await Promise.all([first, second]);
    expect(r1.status).toBe(7);
    expect(r2.status, r2.stderr).toBe(0);
    expect(JSON.parse(r2.stdout.trim())).toEqual({ hit: false, waited: true, value: 'ok' });
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 15_000);

test('slotSnapshot reports active pool slots and in-flight single-flight keys', async () => {
  const dir = makeDir('exact-slots-snapshot-');
  const ready = resolve(dir, 'ready');
  try {
    const holder = spawn(process.execPath, ['-e', `
      import { writeFileSync } from 'node:fs';
      import { acquireSlotSync, singleFlight } from ${JSON.stringify(MODULE)};
      acquireSlotSync('native-build', { label: 'shelf (ios)', worktree: '/tmp/wt-shelf', cap: 2 });
      singleFlight('my-shell', {
        label: 'shelf shell',
        worktree: '/tmp/wt-shelf',
        check: () => null,
        build: () => new Promise(() => { setInterval(() => {}, 10_000); writeFileSync(${JSON.stringify(ready)}, '1'); }),
      });
    `], { env: { ...process.env, EXACT_SLOTS_DIR: dir, EXACT_HELD_SLOTS: '' }, stdio: ['ignore', 'ignore', 'ignore'] });
    for (let i = 0; i < 200 && !existsSync(ready); i++) await new Promise((r) => setTimeout(r, 20));
    try {
      const snap = slotSnapshot({ env: { EXACT_SLOTS_DIR: dir, EXACT_MAX_NATIVE_BUILDS: '2' } });
      expect(snap.pools['native-build'].cap).toBe(2);
      expect(snap.pools['native-build'].active).toBe(1);
      expect(snap.pools['native-build'].holders[0]).toMatchObject({ label: 'shelf (ios)', worktree: '/tmp/wt-shelf', pid: holder.pid });
      expect(snap.inflight.length).toBe(1);
      expect(snap.inflight[0]).toMatchObject({ label: 'shelf shell', pid: holder.pid });
    } finally { holder.kill('SIGKILL'); }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('withSlotSync releases slot even when callback throws', () => {
  const dir = makeDir('exact-slots-throw-');
  const env = { EXACT_SLOTS_DIR: dir };
  try {
    expect(() => withSlotSync('sim-boot', { env, cap: 1 }, () => { throw new Error('boom'); })).toThrow('boom');
    expect(activeSlotCount('sim-boot', { env, cap: 1 })).toBe(0);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
