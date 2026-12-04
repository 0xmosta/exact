// Machine-wide OS-backed concurrency slots and single-flight build deduplication.
//
// Each slot is an OS file lock (flock on macOS/Linux, LockFileEx on Windows via
// host/web/build-lock.mjs), so a crashed or SIGKILLed process releases its slot
// immediately with no daemon and no stale lockfile. Diagnostic owner metadata sits
// beside the lock and is reported only while the OS lock is live.
//
// Re-entrancy: a process holding a slot exports its pool in EXACT_HELD_SLOTS so a
// nested build script it spawns never deadlocks on its parent's slot.
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { availableParallelism, cpus, homedir, totalmem } from 'node:os';
import { resolve } from 'node:path';
import { lockHeld, takeLock } from '../host/web/build-lock.mjs';

const HELD_ENV = 'EXACT_HELD_SLOTS';
const POLL_MS = 50;
const SLEEP_BUF = new Int32Array(new SharedArrayBuffer(4));

const sleepSync = (ms) => { Atomics.wait(SLEEP_BUF, 0, 0, Math.max(1, ms)); };
const sleepAsync = (ms, signal) => new Promise((done, reject) => {
  if (signal?.aborted) return reject(abortError(signal));
  const onAbort = () => { clearTimeout(timer); reject(abortError(signal)); };
  const timer = setTimeout(() => { signal?.removeEventListener('abort', onAbort); done(); }, Math.max(1, ms));
  timer.unref?.();
  signal?.addEventListener('abort', onAbort, { once: true });
});

function abortError(signal) {
  const reason = signal?.reason;
  if (reason instanceof Error) return reason;
  return Object.assign(new Error(typeof reason === 'string' && reason ? reason : 'slot wait aborted'), { name: 'AbortError', code: 'ABORT_ERR' });
}

const poolDefaults = {
  'native-build': {
    envVar: 'EXACT_MAX_NATIVE_BUILDS',
    cap: (mem = totalmem()) => Math.max(1, Math.min(3, Math.floor(mem / (16 * 1024 ** 3)))),
  },
  'sim-boot': {
    envVar: 'EXACT_MAX_SIM_BOOTS',
    cap: () => 2,
  },
};

/** Root directory for OS slot locks and single-flight markers. */
export function slotsRoot(env = process.env) {
  const raw = env.EXACT_SLOTS_DIR || resolve(env.HOME ?? homedir(), '.cache/exact/slots');
  mkdirSync(raw, { recursive: true });
  try { return realpathSync(raw); } catch { return resolve(raw); }
}

/** Configured capacity for `pool` (0 disables gating for that pool). */
export function slotCap(pool, { env = process.env, totalMem = totalmem(), cap } = {}) {
  if (cap !== undefined) return Math.max(0, Math.floor(Number(cap)));
  const spec = poolDefaults[pool];
  const raw = spec ? env[spec.envVar] : undefined;
  if (raw !== undefined && raw !== '') {
    const parsed = Number.parseInt(String(raw), 10);
    if (Number.isInteger(parsed) && parsed >= 0) return parsed;
  }
  return spec ? spec.cap(totalMem) : 1;
}

const heldToken = (root, pool) => `${root}::${pool}`;

function heldSet(env = process.env) {
  return new Set(String(env[HELD_ENV] ?? '').split(',').map((s) => s.trim()).filter(Boolean));
}

function addHeldEnv(token) {
  const tokens = heldSet(process.env);
  if (tokens.has(token)) return () => {};
  tokens.add(token);
  process.env[HELD_ENV] = [...tokens].join(',');
  return () => {
    const next = heldSet(process.env);
    next.delete(token);
    if (next.size) process.env[HELD_ENV] = [...next].join(',');
    else delete process.env[HELD_ENV];
  };
}

function writeOwner(path, owner) {
  const tmp = `${path}.${process.pid}.tmp`;
  try {
    writeFileSync(tmp, JSON.stringify(owner) + '\n');
    renameSync(tmp, path);
  } catch {
    try { rmSync(tmp, { force: true }); } catch {}
  }
}

function readOwner(path) {
  try { return JSON.parse(readFileSync(path, 'utf8')); } catch { return null; }
}

const slotPaths = (root, pool, index) => ({
  dir: resolve(root, pool),
  lock: resolve(root, pool, `slot-${index}.lock`),
  owner: resolve(root, pool, `slot-${index}.owner.json`),
});

/** Live owners currently holding slots in `pool`. */
export function liveSlotHolders(pool, { env = process.env, cap } = {}) {
  const root = slotsRoot(env);
  const limit = slotCap(pool, { env, cap });
  const dir = resolve(root, pool);
  if (!existsSync(dir)) return [];
  const indices = new Set();
  for (let i = 0; i < limit; i++) indices.add(i);
  try {
    for (const name of readdirSync(dir)) {
      const m = /^slot-(\d+)\.lock$/.exec(name);
      if (m) indices.add(Number(m[1]));
    }
  } catch {}
  const holders = [];
  for (const index of [...indices].sort((a, b) => a - b)) {
    const { lock, owner } = slotPaths(root, pool, index);
    if (!lockHeld(lock, { exclusive: true })) continue;
    const meta = readOwner(owner);
    holders.push({
      slot: index,
      pid: meta?.pid ?? null,
      label: meta?.label ?? 'another build',
      worktree: meta?.worktree ?? null,
      started: meta?.started ?? null,
    });
  }
  return holders;
}

/** Number of slots in `pool` currently held by live processes. */
export function activeSlotCount(pool, options = {}) {
  return liveSlotHolders(pool, options).length;
}

function formatHolders(holders) {
  if (!holders.length) return 'another process';
  return holders.map((h) => `${h.label}${h.pid ? ` (pid ${h.pid})` : ''}`).join(', ');
}

function tryClaimPoolSlot(root, pool, limit, { label, worktree }) {
  const dir = resolve(root, pool);
  mkdirSync(dir, { recursive: true });
  for (let i = 0; i < limit; i++) {
    const { lock, owner } = slotPaths(root, pool, i);
    let unlock;
    try {
      unlock = takeLock(lock, { waitMs: 0 });
    } catch (error) {
      if (error?.code === 'ELOCKED') continue;
      throw error;
    }
    const meta = {
      pid: process.pid,
      label: label || pool,
      worktree: worktree || process.cwd(),
      pool,
      slot: i,
      started: new Date().toISOString(),
    };
    writeOwner(owner, meta);
    const restoreEnv = addHeldEnv(heldToken(root, pool));
    let released = false;
    return {
      pool,
      slot: i,
      inherited: false,
      disabled: false,
      release() {
        if (released) return;
        released = true;
        try {
          const current = readOwner(owner);
          if (current?.pid === process.pid) rmSync(owner, { force: true });
        } catch {}
        try { unlock(); } finally { restoreEnv(); }
      },
    };
  }
  return null;
}

function bypassLease(pool, { inherited = false, disabled = false }) {
  return { pool, slot: null, inherited, disabled, release() {} };
}

/** Synchronously acquire a slot in `pool`, waiting until one frees or `waitMs` elapses. */
export function acquireSlotSync(pool, {
  label = pool,
  worktree = process.cwd(),
  cap,
  env = process.env,
  waitMs = Infinity,
  say = (line) => console.error(line),
} = {}) {
  const limit = slotCap(pool, { env, cap });
  if (limit <= 0) return bypassLease(pool, { disabled: true });
  const root = slotsRoot(env);
  if (heldSet(env).has(heldToken(root, pool))) return bypassLease(pool, { inherited: true });
  const deadline = Number.isFinite(waitMs) ? Date.now() + waitMs : Infinity;
  let told = false;
  while (true) {
    const claimed = tryClaimPoolSlot(root, pool, limit, { label, worktree });
    if (claimed) return claimed;
    const holders = liveSlotHolders(pool, { env, cap: limit });
    if (Date.now() >= deadline) {
      throw Object.assign(
        new Error(`build-slot: timed out waiting for ${pool} (${holders.length}/${limit} held: ${formatHolders(holders)})`),
        { code: 'ESLOT_TIMEOUT', pool, holders },
      );
    }
    if (!told) {
      told = true;
      say(`build-slot: waiting for ${pool} (${Math.max(holders.length, limit)}/${limit} held: ${formatHolders(holders)})`);
    }
    sleepSync(Math.min(POLL_MS, Math.max(1, deadline - Date.now())));
  }
}

/** Asynchronously acquire a slot in `pool`, supporting AbortSignal cancellation. */
export async function acquireSlot(pool, {
  label = pool,
  worktree = process.cwd(),
  cap,
  env = process.env,
  waitMs = Infinity,
  signal,
  say = (line) => console.error(line),
} = {}) {
  if (signal?.aborted) throw abortError(signal);
  const limit = slotCap(pool, { env, cap });
  if (limit <= 0) return bypassLease(pool, { disabled: true });
  const root = slotsRoot(env);
  if (heldSet(env).has(heldToken(root, pool))) return bypassLease(pool, { inherited: true });
  const deadline = Number.isFinite(waitMs) ? Date.now() + waitMs : Infinity;
  let told = false;
  while (true) {
    if (signal?.aborted) throw abortError(signal);
    const claimed = tryClaimPoolSlot(root, pool, limit, { label, worktree });
    if (claimed) return claimed;
    const holders = liveSlotHolders(pool, { env, cap: limit });
    if (Date.now() >= deadline) {
      throw Object.assign(
        new Error(`build-slot: timed out waiting for ${pool} (${holders.length}/${limit} held: ${formatHolders(holders)})`),
        { code: 'ESLOT_TIMEOUT', pool, holders },
      );
    }
    if (!told) {
      told = true;
      say(`build-slot: waiting for ${pool} (${Math.max(holders.length, limit)}/${limit} held: ${formatHolders(holders)})`);
    }
    await sleepAsync(Math.min(POLL_MS, Math.max(1, deadline - Date.now())), signal);
  }
}

/** Run synchronous `fn(lease)` while holding a slot in `pool`. */
export function withSlotSync(pool, options, fn) {
  if (typeof options === 'function') { fn = options; options = {}; }
  const lease = acquireSlotSync(pool, options);
  try { return fn(lease); } finally { lease.release(); }
}

/** Run async `fn(lease)` while holding a slot in `pool`. */
export async function withSlot(pool, options, fn) {
  if (typeof options === 'function') { fn = options; options = {}; }
  const lease = await acquireSlot(pool, options);
  try { return await fn(lease); } finally { lease.release(); }
}

/** Compute per-build parallelism when multiple native builds share the machine, or null when solo. */
export function scaledBuildJobs({
  pool = 'native-build',
  env = process.env,
  cpuCount = typeof availableParallelism === 'function' ? availableParallelism() : cpus().length,
  active,
  cap,
} = {}) {
  const concurrent = active ?? activeSlotCount(pool, { env, cap });
  if (concurrent <= 1) return null;
  return Math.max(1, Math.floor(Math.max(1, cpuCount) / concurrent));
}

/** Apply scaled Cargo job cap to `env` unless the caller already pinned CARGO_BUILD_JOBS. */
export function applyScaledBuildJobs(env, options = {}) {
  const jobs = scaledBuildJobs({ ...options, env: options.slotEnv ?? process.env });
  if (jobs == null || env.CARGO_BUILD_JOBS) return { env, jobs };
  return { env: { ...env, CARGO_BUILD_JOBS: String(jobs) }, jobs };
}

function inflightPaths(root, key) {
  const digest = createHash('sha256').update(String(key)).digest('hex').slice(0, 32);
  const dir = resolve(root, 'inflight');
  return {
    dir,
    digest,
    lock: resolve(dir, `${digest}.lock`),
    owner: resolve(dir, `${digest}.owner.json`),
  };
}

/**
 * Single-flight execution for a cacheable artifact `key`:
 * 1. Check cache immediately without locking.
 * 2. Take the per-key OS lock (waiting if another worktree is already building it).
 * 3. Re-check cache after acquiring the lock; only run `build()` on a second miss.
 */
export async function singleFlight(key, {
  check,
  build,
  label = String(key),
  worktree = process.cwd(),
  env = process.env,
  waitMs = Infinity,
  signal,
  say = (line) => console.error(line),
} = {}) {
  if (signal?.aborted) throw abortError(signal);
  const fast = await check();
  if (fast != null && fast !== false) return { hit: true, waited: false, value: fast };
  const root = slotsRoot(env);
  const { dir, lock, owner } = inflightPaths(root, key);
  mkdirSync(dir, { recursive: true });
  const deadline = Number.isFinite(waitMs) ? Date.now() + waitMs : Infinity;
  let unlock = null, waited = false, told = false;
  while (!unlock) {
    if (signal?.aborted) throw abortError(signal);
    try {
      unlock = takeLock(lock, { waitMs: 0 });
    } catch (error) {
      if (error?.code !== 'ELOCKED') throw error;
      waited = true;
      const meta = readOwner(owner);
      const who = meta ? `${meta.label}${meta.pid ? ` (pid ${meta.pid})` : ''}` : 'another build';
      if (Date.now() >= deadline) {
        throw Object.assign(new Error(`single-flight: timed out waiting for ${label} (held by ${who})`), { code: 'ESLOT_TIMEOUT', key });
      }
      if (!told) {
        told = true;
        say(`single-flight: waiting for ${label} (building in ${who})`);
      }
      await sleepAsync(Math.min(POLL_MS, Math.max(1, deadline - Date.now())), signal);
    }
  }
  writeOwner(owner, { pid: process.pid, key: String(key), label, worktree, started: new Date().toISOString() });
  try {
    const again = await check();
    if (again != null && again !== false) return { hit: true, waited, value: again };
    const value = await build();
    return { hit: false, waited, value };
  } finally {
    try {
      const current = readOwner(owner);
      if (current?.pid === process.pid) rmSync(owner, { force: true });
    } catch {}
    unlock();
  }
}

/** Snapshot all active build slots and in-flight single-flight keys for inspection (`exact status`). */
export function slotSnapshot({ env = process.env } = {}) {
  const root = slotsRoot(env);
  const pools = {};
  for (const pool of Object.keys(poolDefaults)) {
    const cap = slotCap(pool, { env });
    const holders = liveSlotHolders(pool, { env, cap });
    pools[pool] = { cap, active: holders.length, holders };
  }
  const inflight = [];
  const inflightDir = resolve(root, 'inflight');
  if (existsSync(inflightDir)) {
    for (const name of readdirSync(inflightDir)) {
      if (!name.endsWith('.lock')) continue;
      const lock = resolve(inflightDir, name);
      if (!lockHeld(lock, { exclusive: true })) continue;
      const owner = readOwner(resolve(inflightDir, name.replace(/\.lock$/, '.owner.json')));
      inflight.push({
        digest: name.replace(/\.lock$/, ''),
        pid: owner?.pid ?? null,
        label: owner?.label ?? 'in-flight build',
        worktree: owner?.worktree ?? null,
        started: owner?.started ?? null,
      });
    }
  }
  return { root, pools, inflight };
}
