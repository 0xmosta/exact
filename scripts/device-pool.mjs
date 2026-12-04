// Owned iOS simulator and Android emulator pool for parallel worktrees.
//
// Strict ownership: Exact only boots, cleans, parks, shuts down, or deletes
// simulators and AVDs recorded in its own registry (~/.cache/exact/devices/).
// User-created simulators and physical phones are never modified or reaped.
//
// Concurrency & crash safety: registry mutations run under an exclusive SQLite
// lock (matching scripts/agent-android.mjs withReverseState) with atomic JSON
// writes; each active device lease holds an OS flock (host/web/build-lock.mjs)
// so SIGKILL or crash releases the device immediately without a daemon.
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir, totalmem } from 'node:os';
import { basename, resolve } from 'node:path';
import { lockHeld, takeLock } from '../host/web/build-lock.mjs';
import { withSlotSync } from './build-slots.mjs';

const LEASE_POLL_MS = 100;
const SLEEP_BUF = new Int32Array(new SharedArrayBuffer(4));
const sleepSync = (ms) => { Atomics.wait(SLEEP_BUF, 0, 0, Math.max(1, ms)); };

const canonical = (path) => {
  if (!path) return process.cwd();
  const abs = resolve(path);
  try { return realpathSync(abs); } catch { return abs; }
};

/** Root directory for the owned device registry and OS lease locks. */
export function devicesRoot(env = process.env) {
  const dir = env.EXACT_DEVICES_DIR || resolve(env.HOME ?? homedir(), '.cache/exact/devices');
  mkdirSync(resolve(dir, 'leases'), { recursive: true });
  try { return realpathSync(dir); } catch { return resolve(dir); }
}

/** Whether the owned device pool is enabled under `env`. */
export function devicePoolEnabled(env = process.env, { interactive = false } = {}) {
  if (env.EXACT_DEVICE_POOL === '0') return false;
  if (env.EXACT_DEVICE_POOL === '1') return true;
  return !interactive;
}

/** Capacity for owned simulators or emulators (RAM-scaled default, capped at 4). */
export function deviceCap(platform, { env = process.env, totalMem = totalmem(), cap } = {}) {
  if (cap !== undefined) return Math.max(1, Math.floor(Number(cap)));
  const key = platform === 'android' ? 'EXACT_ANDROID_CAP' : 'EXACT_SIM_CAP';
  const raw = env[key];
  if (raw !== undefined && raw !== '') {
    const parsed = Number.parseInt(String(raw), 10);
    if (Number.isInteger(parsed) && parsed >= 1) return parsed;
  }
  const ramGb = Math.floor(totalMem / (1024 ** 3));
  return Math.max(1, Math.min(4, Math.floor(Math.max(8, ramGb - 8) / 8)));
}

/** Maximum parked owned devices kept per platform during gc/reap. */
export function parkedMax(env = process.env) {
  const raw = env.EXACT_PARKED_MAX;
  if (raw !== undefined && raw !== '') {
    const parsed = Number.parseInt(String(raw), 10);
    if (Number.isInteger(parsed) && parsed >= 0) return parsed;
  }
  return 3;
}

const emptyRegistry = () => ({ version: 1, ios: {}, android: {} });

/** Transactional read-modify-write on ~/.cache/exact/devices/registry.json. */
export function withDeviceRegistry(body, { env = process.env } = {}) {
  const { Database } = import.meta.require('bun:sqlite');
  const root = devicesRoot(env);
  const lockDb = new Database(resolve(root, 'registry.sqlite'));
  const file = resolve(root, 'registry.json');
  try {
    lockDb.exec('PRAGMA busy_timeout = 30000; BEGIN EXCLUSIVE');
    let state = emptyRegistry();
    if (existsSync(file)) {
      try {
        const parsed = JSON.parse(readFileSync(file, 'utf8'));
        if (parsed && typeof parsed === 'object') {
          state = { version: 1, ios: parsed.ios ?? {}, android: parsed.android ?? {} };
        }
      } catch { state = emptyRegistry(); }
    }
    let dirty = false;
    const save = () => {
      dirty = true;
      const tmp = resolve(root, `registry.${process.pid}.tmp`);
      writeFileSync(tmp, JSON.stringify(state, null, 2) + '\n');
      renameSync(tmp, file);
    };
    const result = body(state, save, root);
    if (dirty) lockDb.exec('COMMIT');
    else lockDb.exec('ROLLBACK');
    return result;
  } catch (error) {
    try { lockDb.exec('ROLLBACK'); } catch {}
    throw error;
  } finally { lockDb.close(); }
}

const leaseLockPath = (root, platform, id) => resolve(root, 'leases', `${platform}-${String(id).replace(/[^\w.-]/g, '_')}.lock`);
const leaseOwnerPath = (root, platform, id) => resolve(root, 'leases', `${platform}-${String(id).replace(/[^\w.-]/g, '_')}.owner.json`);

function readLeaseOwner(root, platform, id) {
  try { return JSON.parse(readFileSync(leaseOwnerPath(root, platform, id), 'utf8')); } catch { return null; }
}

function writeLeaseOwner(root, platform, id, owner) {
  const path = leaseOwnerPath(root, platform, id);
  const tmp = `${path}.${process.pid}.tmp`;
  try {
    writeFileSync(tmp, JSON.stringify(owner) + '\n');
    renameSync(tmp, path);
  } catch { try { rmSync(tmp, { force: true }); } catch {} }
}

/** Whether a live process currently holds the OS lease lock for `(platform, id)`. */
export function isDeviceLeased(platform, id, { env = process.env } = {}) {
  const root = devicesRoot(env);
  return lockHeld(leaseLockPath(root, platform, id), { exclusive: true });
}

function tryAcquireDeviceLease(root, platform, id, meta) {
  const lock = leaseLockPath(root, platform, id);
  let unlock;
  try { unlock = takeLock(lock, { waitMs: 0 }); }
  catch (error) {
    if (error?.code === 'ELOCKED') return null;
    throw error;
  }
  writeLeaseOwner(root, platform, id, { pid: process.pid, ...meta, started: new Date().toISOString() });
  let released = false;
  return () => {
    if (released) return;
    released = true;
    try {
      const cur = readLeaseOwner(root, platform, id);
      if (cur?.pid === process.pid) rmSync(leaseOwnerPath(root, platform, id), { force: true });
    } catch {}
    unlock();
  };
}

// Keep process-scoped leases so nested calls in the same process reuse the same lease without deadlocking.
const processLeases = new Map();
const processLeaseKey = (root, platform, id) => `${root}::${platform}::${id}`;

function holdProcessLease(root, platform, id, meta) {
  const key = processLeaseKey(root, platform, id);
  const existing = processLeases.get(key);
  if (existing) {
    existing.refs++;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      existing.refs--;
      if (existing.refs <= 0) {
        processLeases.delete(key);
        existing.unlock();
      }
    };
  }
  const unlock = tryAcquireDeviceLease(root, platform, id, meta);
  if (!unlock) return null;
  const entry = { refs: 1, unlock };
  processLeases.set(key, entry);
  let released = false;
  return () => {
    if (released) return;
    released = true;
    entry.refs--;
    if (entry.refs <= 0) {
      processLeases.delete(key);
      entry.unlock();
    }
  };
}

function parseVersion(id) {
  const m = /(?:iOS|tvOS)-(\d+)-(\d+)(?:-(\d+))?/.exec(String(id ?? ''));
  return m ? [Number(m[1]), Number(m[2]), Number(m[3] ?? 0)] : [0, 0, 0];
}

function compareDesc(a, b) {
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return b[i] - a[i];
  return 0;
}

const defaultRun = (cmd, args, opts = {}) => spawnSync(cmd, args, { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024, ...opts });

/** Choose the newest compatible `(runtime, deviceType)` pair from `simctl list runtimes available -j`. */
export function selectIOSRuntimeAndDevice({ tv = false, runtime: wantRuntime, deviceType: wantType, run = defaultRun } = {}) {
  const r = run('xcrun', ['simctl', 'list', 'runtimes', 'available', '-j']);
  if (r.status !== 0 || !r.stdout) return null;
  let parsed;
  try { parsed = JSON.parse(r.stdout); } catch { return null; }
  const runtimes = (parsed.runtimes ?? [])
    .filter((rt) => rt.isAvailable !== false && (tv ? /SimRuntime\.tvOS/.test(rt.identifier) : /SimRuntime\.iOS/.test(rt.identifier)))
    .filter((rt) => !wantRuntime || rt.identifier === wantRuntime || rt.name === wantRuntime)
    .sort((a, b) => compareDesc(parseVersion(a.identifier), parseVersion(b.identifier)) || a.identifier.localeCompare(b.identifier));
  for (const rt of runtimes) {
    const types = Array.isArray(rt.supportedDeviceTypes) ? rt.supportedDeviceTypes : [];
    if (!types.length) continue;
    const match = wantType
      ? types.find((t) => t.identifier === wantType || t.name === wantType || t.identifier?.endsWith(`.${wantType}`))
      : tv
        ? types.find((t) => /SimDeviceType\.Apple-TV/.test(t.identifier)) ?? types[0]
        : types.find((t) => /SimDeviceType\.iPhone-\d+-Pro$/.test(t.identifier))
          ?? types.find((t) => /SimDeviceType\.iPhone-\d+$/.test(t.identifier))
          ?? types.find((t) => t.productFamily === 'iPhone' && !/Duo/.test(t.identifier));
    if (match) return { runtime: rt.identifier, deviceType: match.identifier, typeName: match.name };
  }
  return null;
}

function listAvailableSimulators(run = defaultRun) {
  const r = run('xcrun', ['simctl', 'list', 'devices', 'available', '-j']);
  if (r.status !== 0 || !r.stdout) return null;
  try {
    const parsed = JSON.parse(r.stdout);
    const byUdid = new Map();
    for (const [runtime, list] of Object.entries(parsed.devices ?? {})) {
      for (const d of list) {
        byUdid.set(d.udid, {
          udid: d.udid,
          name: d.name,
          runtime,
          state: d.state,
          type: d.deviceTypeIdentifier?.split('.').pop() ?? '',
          deviceType: d.deviceTypeIdentifier ?? '',
        });
      }
    }
    return byUdid;
  } catch { return null; }
}

/** Reset an owned parked simulator before handing it to another worktree/app. */
function cleanOwnedSimulator(udid, { keepAppId = null, state = 'Shutdown', run = defaultRun } = {}) {
  // Uninstall user apps from previous worktrees if booted; if shut down, erase cleanly so privacy/keychain/apps reset.
  if (state !== 'Booted') {
    run('xcrun', ['simctl', 'erase', udid], { timeout: 60_000 });
    return;
  }
  const apps = run('xcrun', ['simctl', 'listapps', udid], { timeout: 15_000 });
  if (apps.status === 0 && apps.stdout) {
    // Only remove non-Apple user apps that aren't the kept app.
    const matches = [...apps.stdout.matchAll(/"([A-Za-z0-9_.-]+)"\s*=\s*\{[^}]*ApplicationType\s*=\s*User;/g)];
    for (const [, bundleId] of matches) {
      if (bundleId && bundleId !== keepAppId && !bundleId.startsWith('com.apple.')) {
        run('xcrun', ['simctl', 'uninstall', udid, bundleId], { timeout: 15_000 });
      }
    }
  }
  run('xcrun', ['simctl', 'privacy', udid, 'reset', 'all'], { timeout: 15_000 });
  run('xcrun', ['simctl', 'keychain', udid, 'reset'], { timeout: 15_000 });
}

const worktreeTag = (dir) => {
  const base = basename(dir).replace(/[^A-Za-z0-9._-]/g, '').slice(0, 14) || 'app';
  const hash = createHash('sha256').update(dir).digest('hex').slice(0, 6);
  return `${base}-${hash}`;
};

/**
 * Acquire an owned iOS/tvOS simulator for `worktree` (canonicalized).
 * Returns `{ dev, owned: true, created, reused, release }` or `null` if pooling
 * is unavailable (e.g. non-macOS or mocked simctl without runtimes).
 */
export function leaseIOSSimulator({
  worktree = process.cwd(),
  appId = null,
  tv = false,
  runtime,
  deviceType,
  cap,
  waitMs = 120_000,
  env = process.env,
  run = defaultRun,
  say = (line) => console.error(line),
} = {}) {
  if (process.platform !== 'darwin' && run === defaultRun) return null;
  if (env.EXACT_DEVICE_POOL === '0') return null;
  const dir = canonical(worktree);
  const spec = selectIOSRuntimeAndDevice({ tv, runtime, deviceType, run });
  if (!spec) return null;
  const limit = deviceCap('ios', { env, cap });
  const deadline = Number.isFinite(waitMs) ? Date.now() + waitMs : Infinity;
  let told = false;

  while (true) {
    const attempt = withDeviceRegistry((reg, save, root) => {
      const available = listAvailableSimulators(run);
      if (!available) return { unavailable: true };

      // Reconcile registry against CoreSimulator: drop owned devices deleted externally.
      let changed = false;
      for (const udid of Object.keys(reg.ios)) {
        if (!available.has(udid)) { delete reg.ios[udid]; changed = true; }
      }
      const owned = Object.values(reg.ios);
      const matchesSpec = (entry) => Boolean(entry.tv) === Boolean(tv)
        && entry.runtime === spec.runtime
        && entry.deviceType === spec.deviceType;
      const leaseMeta = { worktree: dir, appId, tv };

      // 1. Reuse the owned simulator already bound to this worktree.
      const mine = owned.find((entry) => entry.worktree === dir && matchesSpec(entry));
      if (mine) {
        const release = holdProcessLease(root, 'ios', mine.udid, leaseMeta);
        if (release) {
          mine.lastUsed = Date.now();
          mine.state = 'assigned';
          if (appId) mine.appId = appId;
          save();
          return { dev: available.get(mine.udid), created: false, reused: true, release };
        }
      }

      // 2. Claim a parked or orphaned unleased owned simulator matching the spec.
      const reclaimable = owned
        .filter((entry) => matchesSpec(entry) && entry.worktree !== dir && !lockHeld(leaseLockPath(root, 'ios', entry.udid), { exclusive: true }))
        .sort((a, b) => {
          const aOrphan = a.worktree && !existsSync(a.worktree) ? 0 : 1;
          const bOrphan = b.worktree && !existsSync(b.worktree) ? 0 : 1;
          if (aOrphan !== bOrphan) return aOrphan - bOrphan;
          const aParked = a.state === 'parked' ? 0 : 1;
          const bParked = b.state === 'parked' ? 0 : 1;
          if (aParked !== bParked) return aParked - bParked;
          return (a.lastUsed ?? 0) - (b.lastUsed ?? 0);
        });
      for (const candidate of reclaimable) {
        const release = holdProcessLease(root, 'ios', candidate.udid, leaseMeta);
        if (!release) continue;
        const live = available.get(candidate.udid);
        cleanOwnedSimulator(candidate.udid, { keepAppId: candidate.appId === appId ? appId : null, state: live?.state, run });
        candidate.worktree = dir;
        candidate.appId = appId;
        candidate.state = 'assigned';
        candidate.lastUsed = Date.now();
        save();
        return { dev: available.get(candidate.udid), created: false, reused: true, release };
      }

      // 3. Create a fresh owned simulator if under cap (count active owned devices of this platform).
      const matchingOwned = owned.filter((entry) => Boolean(entry.tv) === Boolean(tv));
      if (matchingOwned.length < limit) {
        const name = `Exact ${worktreeTag(dir)}`;
        const created = run('xcrun', ['simctl', 'create', name, spec.deviceType, spec.runtime], { timeout: 60_000 });
        if (created.status !== 0) {
          throw new Error(`device-pool: xcrun simctl create failed: ${(created.stderr || created.stdout || created.error?.message || '').trim()}`);
        }
        const udid = created.stdout.trim().split('\n').at(-1)?.trim();
        if (!udid) throw new Error('device-pool: xcrun simctl create returned no UDID');
        const release = holdProcessLease(root, 'ios', udid, leaseMeta);
        if (!release) throw new Error(`device-pool: could not lock newly created simulator ${udid}`);
        reg.ios[udid] = {
          udid,
          name,
          runtime: spec.runtime,
          deviceType: spec.deviceType,
          tv: Boolean(tv),
          worktree: dir,
          appId,
          created: new Date().toISOString(),
          lastUsed: Date.now(),
          state: 'assigned',
        };
        save();
        const dev = { udid, name, runtime: spec.runtime, state: 'Shutdown', type: spec.deviceType.split('.').pop() ?? '', deviceType: spec.deviceType };
        return { dev, created: true, reused: false, release };
      }

      // 4. At cap: recycle any unleased owned simulator (different runtime/deviceType) by deleting it and recreating.
      const evictable = matchingOwned
        .filter((entry) => !lockHeld(leaseLockPath(root, 'ios', entry.udid), { exclusive: true }))
        .sort((a, b) => (a.lastUsed ?? 0) - (b.lastUsed ?? 0))[0];
      if (evictable) {
        const live = available.get(evictable.udid);
        if (live?.state === 'Booted') run('xcrun', ['simctl', 'shutdown', evictable.udid], { timeout: 15_000 });
        run('xcrun', ['simctl', 'delete', evictable.udid], { timeout: 30_000 });
        delete reg.ios[evictable.udid];
        save();
        return { retryImmediate: true };
      }

      if (changed) save();
      const holders = matchingOwned.map((e) => {
        const owner = readLeaseOwner(root, 'ios', e.udid);
        return `${basename(owner?.worktree ?? e.worktree ?? e.name)}${owner?.pid ? ` (pid ${owner.pid})` : ''}`;
      });
      return { busy: true, holders };
    }, { env });

    if (attempt.unavailable) return null;
    if (attempt.retryImmediate) continue;
    if (!attempt.busy) return { ...attempt, owned: true };
    if (Date.now() >= deadline) {
      throw Object.assign(
        new Error(`device-pool: timed out waiting for an owned iOS simulator (${limit}/${limit} leased: ${attempt.holders.join(', ')})`),
        { code: 'EDEVICE_POOL_TIMEOUT' },
      );
    }
    if (!told) {
      told = true;
      say(`device-pool: waiting for an owned iOS simulator (${limit}/${limit} leased: ${attempt.holders.join(', ')})`);
    }
    sleepSync(Math.min(LEASE_POLL_MS, Math.max(1, deadline - Date.now())));
  }
}

// ---------------------------------------------------------------- Android emulator pool

function androidSdkDir(env = process.env) {
  const explicit = env.ANDROID_HOME || env.ANDROID_SDK_ROOT;
  if (explicit && existsSync(explicit)) return explicit;
  const home = env.HOME ?? homedir();
  for (const candidate of [resolve(home, 'Library/Android/sdk'), resolve(home, 'Android/Sdk')]) {
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

function androidTool(sdk, rel, fallback) {
  const full = sdk ? resolve(sdk, rel) : null;
  return full && existsSync(full) ? full : fallback;
}

/** Discover the newest installed Android system image matching the host CPU architecture. */
export function selectAndroidSystemImage({ env = process.env, arch = process.arch } = {}) {
  const sdk = androidSdkDir(env);
  if (!sdk) return null;
  const root = resolve(sdk, 'system-images');
  if (!existsSync(root)) return null;
  const wantAbi = arch === 'arm64' ? 'arm64-v8a' : 'x86_64';
  const tagOrder = ['google_apis', 'google_apis_playstore', 'default', 'aosp_atd', 'google_atd'];
  const found = [];
  for (const apiDir of readdirSync(root)) {
    const m = /^android-(\d+(?:\.\d+)?)$/.exec(apiDir);
    if (!m) continue;
    const apiPath = resolve(root, apiDir);
    let tags = [];
    try { tags = readdirSync(apiPath); } catch { continue; }
    for (const tag of tags) {
      const abiPath = resolve(apiPath, tag, wantAbi);
      if (!existsSync(resolve(abiPath, 'source.properties'))) continue;
      const rank = tagOrder.indexOf(tag);
      found.push({
        api: Number(m[1]),
        tag,
        abi: wantAbi,
        rank: rank < 0 ? 99 : rank,
        packageId: `system-images;${apiDir};${tag};${wantAbi}`,
      });
    }
  }
  found.sort((a, b) => b.api - a.api || a.rank - b.rank);
  return found[0] ?? null;
}

function adbReadyDevices(adbBin, run = defaultRun) {
  const r = run(adbBin, ['devices'], { timeout: 5000 });
  if (r.status !== 0 || !r.stdout) return [];
  return r.stdout.split('\n')
    .map((line) => line.split('\t'))
    .filter(([, state]) => state?.trim() === 'device')
    .map(([serial]) => serial.trim());
}

function pidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try { process.kill(pid, 0); return true; } catch (error) { return error.code === 'EPERM'; }
}

function pickEmulatorPort(usedPorts) {
  for (let port = 5554; port <= 5584; port += 2) {
    if (!usedPorts.has(port)) return port;
  }
  return null;
}

function waitAndroidBoot(adbBin, serial, { timeoutMs = 120_000, run = defaultRun } = {}) {
  const end = Date.now() + timeoutMs;
  while (Date.now() < end) {
    const ready = adbReadyDevices(adbBin, run);
    if (ready.includes(serial)) {
      const prop = run(adbBin, ['-s', serial, 'shell', 'getprop', 'sys.boot_completed'], { timeout: 5000 });
      if (prop.status === 0 && prop.stdout?.trim() === '1') return true;
    }
    sleepSync(250);
  }
  return false;
}

/**
 * Acquire an owned Android emulator for `worktree`.
 * Returns `{ serial, avd, port, owned: true, created, reused, release }` or `null` when
 * a physical device should be used instead or no local Android emulator image is installed.
 */
export function leaseAndroidEmulator({
  worktree = process.cwd(),
  appId = null,
  profile = 'pixel_7',
  cap,
  waitMs = 120_000,
  bootTimeoutMs = 120_000,
  env = process.env,
  run = defaultRun,
  spawnEmulator = spawn,
  say = (line) => console.error(line),
} = {}) {
  if (env.EXACT_DEVICE_POOL === '0') return null;
  const sdk = androidSdkDir(env);
  const image = selectAndroidSystemImage({ env });
  if (!sdk || !image) return null;
  const adbBin = androidTool(sdk, 'platform-tools/adb', 'adb');
  const emuBin = androidTool(sdk, 'emulator/emulator', 'emulator');
  const avdBin = androidTool(sdk, 'cmdline-tools/latest/bin/avdmanager', 'avdmanager');
  if (run === defaultRun && (!existsSync(emuBin) || !existsSync(avdBin))) return null;

  // Respect an unambiguous single ready device (USB phone or user-started emulator) unless
  // strict pool mode is forced or this worktree already owns an AVD in the registry.
  const dir = canonical(worktree);
  const readyBefore = adbReadyDevices(adbBin, run);
  const hasOwnAvd = withDeviceRegistry((reg) => Object.values(reg.android).some((e) => e.worktree === dir), { env });
  if (env.EXACT_DEVICE_POOL !== '1' && !hasOwnAvd && readyBefore.length === 1) return null;
  const limit = deviceCap('android', { env, cap });
  const deadline = Number.isFinite(waitMs) ? Date.now() + waitMs : Infinity;
  let told = false;

  while (true) {
    const attempt = withDeviceRegistry((reg, save, root) => {
      const ready = new Set(adbReadyDevices(adbBin, run));
      const owned = Object.values(reg.android);
      const leaseMeta = { worktree: dir, appId, profile };

      const ensureBooted = (entry) => {
        if (ready.has(entry.serial)) return;
        withSlotSync('sim-boot', { label: `android ${entry.avd} (${entry.serial})`, env }, () => {
          const child = spawnEmulator(emuBin, [
            '-avd', entry.avd,
            '-port', String(entry.port),
            '-no-window', '-no-audio', '-no-boot-anim', '-no-snapshot-save',
          ], { detached: true, stdio: 'ignore', env: { ...env, ANDROID_HOME: sdk } });
          child.unref?.();
          entry.pid = child.pid ?? null;
          save();
          if (!waitAndroidBoot(adbBin, entry.serial, { timeoutMs: bootTimeoutMs, run })) {
            if (entry.pid && pidAlive(entry.pid)) try { process.kill(entry.pid, 'SIGTERM'); } catch {}
            throw new Error(`device-pool: owned Android emulator ${entry.avd} (${entry.serial}) did not finish booting within ${bootTimeoutMs / 1000} s`);
          }
        });
      };

      // 1. Reuse worktree's existing owned AVD.
      const mine = owned.find((entry) => entry.worktree === dir && entry.image === image.packageId);
      if (mine) {
        const release = holdProcessLease(root, 'android', mine.avd, leaseMeta);
        if (release) {
          ensureBooted(mine);
          mine.lastUsed = Date.now();
          mine.state = 'assigned';
          if (appId) mine.appId = appId;
          save();
          return { serial: mine.serial, avd: mine.avd, port: mine.port, created: false, reused: true, release };
        }
      }

      // 2. Claim a parked/orphaned unleased owned AVD.
      const reclaimable = owned
        .filter((entry) => entry.image === image.packageId && entry.worktree !== dir && !lockHeld(leaseLockPath(root, 'android', entry.avd), { exclusive: true }))
        .sort((a, b) => (a.state === 'parked' ? 0 : 1) - (b.state === 'parked' ? 0 : 1) || (a.lastUsed ?? 0) - (b.lastUsed ?? 0));
      for (const candidate of reclaimable) {
        const release = holdProcessLease(root, 'android', candidate.avd, leaseMeta);
        if (!release) continue;
        ensureBooted(candidate);
        candidate.worktree = dir;
        candidate.appId = appId;
        candidate.state = 'assigned';
        candidate.lastUsed = Date.now();
        save();
        return { serial: candidate.serial, avd: candidate.avd, port: candidate.port, created: false, reused: true, release };
      }

      // 3. Create a new owned AVD if under cap.
      if (owned.length < limit) {
        const usedPorts = new Set([
          ...owned.map((e) => e.port),
          ...[...ready].map((s) => Number(/^emulator-(\d+)$/.exec(s)?.[1] ?? 0)).filter(Boolean),
        ]);
        const port = pickEmulatorPort(usedPorts);
        if (!port) throw new Error('device-pool: no free Android emulator port in 5554..5584');
        const avd = `exact-${worktreeTag(dir)}-${port}`;
        const serial = `emulator-${port}`;
        const mk = run(avdBin, ['create', 'avd', '--force', '-n', avd, '-k', image.packageId, '-d', profile], {
          input: 'no\n',
          timeout: 60_000,
          env: { ...env, ANDROID_HOME: sdk },
        });
        if (mk.status !== 0) {
          throw new Error(`device-pool: avdmanager create avd failed: ${(mk.stderr || mk.stdout || mk.error?.message || '').trim()}`);
        }
        const release = holdProcessLease(root, 'android', avd, leaseMeta);
        if (!release) throw new Error(`device-pool: could not lock newly created AVD ${avd}`);
        const entry = {
          avd,
          serial,
          port,
          profile,
          image: image.packageId,
          worktree: dir,
          appId,
          pid: null,
          created: new Date().toISOString(),
          lastUsed: Date.now(),
          state: 'assigned',
        };
        reg.android[avd] = entry;
        save();
        try {
          ensureBooted(entry);
        } catch (error) {
          release();
          throw error;
        }
        return { serial, avd, port, created: true, reused: false, release };
      }

      const holders = owned.map((e) => {
        const owner = readLeaseOwner(root, 'android', e.avd);
        return `${basename(owner?.worktree ?? e.worktree ?? e.avd)}${owner?.pid ? ` (pid ${owner.pid})` : ''}`;
      });
      return { busy: true, holders };
    }, { env });

    if (!attempt.busy) return { ...attempt, owned: true };
    if (Date.now() >= deadline) {
      throw Object.assign(
        new Error(`device-pool: timed out waiting for an owned Android emulator (${limit}/${limit} leased: ${attempt.holders.join(', ')})`),
        { code: 'EDEVICE_POOL_TIMEOUT' },
      );
    }
    if (!told) {
      told = true;
      say(`device-pool: waiting for an owned Android emulator (${limit}/${limit} leased: ${attempt.holders.join(', ')})`);
    }
    sleepSync(Math.min(LEASE_POLL_MS, Math.max(1, deadline - Date.now())));
  }
}

// ---------------------------------------------------------------- Stop, Reap & Status

function stopAndroidEntry(entry, { env = process.env, run = defaultRun } = {}) {
  const sdk = androidSdkDir(env);
  const adbBin = androidTool(sdk, 'platform-tools/adb', 'adb');
  run(adbBin, ['-s', entry.serial, 'emu', 'kill'], { timeout: 10_000 });
  if (entry.pid && pidAlive(entry.pid)) {
    try { process.kill(entry.pid, 'SIGTERM'); } catch {}
  }
  entry.pid = null;
}

/** Shut down and park owned devices assigned to `worktree` (or all unleased owned devices when `worktree` is null). */
export function stopWorkspaceDevices(worktree = process.cwd(), { detach = true, env = process.env, run = defaultRun } = {}) {
  const dir = worktree === null ? null : canonical(worktree);
  return withDeviceRegistry((reg, save, root) => {
    const stopped = [];
    for (const entry of Object.values(reg.ios)) {
      if (dir && entry.worktree !== dir) continue;
      if (lockHeld(leaseLockPath(root, 'ios', entry.udid), { exclusive: true })) continue;
      run('xcrun', ['simctl', 'shutdown', entry.udid], { timeout: 15_000 });
      entry.state = 'parked';
      if (detach) entry.worktree = null;
      stopped.push({ platform: 'ios', id: entry.udid, name: entry.name });
    }
    for (const entry of Object.values(reg.android)) {
      if (dir && entry.worktree !== dir) continue;
      if (lockHeld(leaseLockPath(root, 'android', entry.avd), { exclusive: true })) continue;
      stopAndroidEntry(entry, { env, run });
      entry.state = 'parked';
      if (detach) entry.worktree = null;
      stopped.push({ platform: 'android', id: entry.serial, name: entry.avd });
    }
    if (stopped.length) save();
    return stopped;
  }, { env });
}

/**
 * Reclaim orphaned, idle, or over-parked owned devices. Never touches devices
 * outside the owned registry, and never touches actively leased devices.
 */
export function reapOwnedDevices({
  idleMinutes = 60,
  dormantHours = 24,
  dryRun = false,
  all = false,
  now = Date.now(),
  env = process.env,
  run = defaultRun,
} = {}) {
  const maxParked = all ? 0 : parkedMax(env);
  const idleMs = idleMinutes * 60_000;
  const dormantMs = dormantHours * 3_600_000;
  const sdk = androidSdkDir(env);
  const avdBin = androidTool(sdk, 'cmdline-tools/latest/bin/avdmanager', 'avdmanager');

  return withDeviceRegistry((reg, save, root) => {
    const available = Object.keys(reg.ios).length && (process.platform === 'darwin' || run !== defaultRun)
      ? listAvailableSimulators(run)
      : null;
    const actions = { shutdown: [], deleted: [], kept: [] };
    let changed = false;

    const handlePlatform = (platform, entries, { isBooted, doShutdown, doDelete }) => {
      const parked = [];
      for (const [key, entry] of Object.entries(entries)) {
        const id = platform === 'ios' ? entry.udid : entry.avd;
        if (lockHeld(leaseLockPath(root, platform, id), { exclusive: true })) {
          actions.kept.push({ platform, id, why: 'leased' });
          continue;
        }
        const age = Math.max(0, now - (entry.lastUsed ?? 0));
        const orphaned = Boolean(entry.worktree && !existsSync(entry.worktree));
        const expired = all || orphaned || age >= dormantMs;
        if (expired) {
          const why = all ? 'all' : orphaned ? 'orphaned-worktree' : 'dormant';
          actions.deleted.push({ platform, id, name: entry.name ?? entry.avd, why });
          if (!dryRun) {
            if (isBooted(entry)) doShutdown(entry);
            doDelete(entry);
            delete entries[key];
            changed = true;
          }
          continue;
        }
        if (isBooted(entry) && age >= idleMs) {
          actions.shutdown.push({ platform, id, name: entry.name ?? entry.avd, why: 'idle' });
          if (!dryRun) {
            doShutdown(entry);
            entry.state = 'parked';
            changed = true;
          }
        }
        if (entry.state === 'parked') parked.push([key, entry]);
      }
      // Enforce parked cap (LRU eviction).
      parked.sort(([, a], [, b]) => (b.lastUsed ?? 0) - (a.lastUsed ?? 0));
      for (const [key, entry] of parked.slice(maxParked)) {
        const id = platform === 'ios' ? entry.udid : entry.avd;
        actions.deleted.push({ platform, id, name: entry.name ?? entry.avd, why: 'parked-cap' });
        if (!dryRun) {
          if (isBooted(entry)) doShutdown(entry);
          doDelete(entry);
          delete entries[key];
          changed = true;
        }
      }
    };

    handlePlatform('ios', reg.ios, {
      isBooted: (e) => available?.get(e.udid)?.state === 'Booted',
      doShutdown: (e) => run('xcrun', ['simctl', 'shutdown', e.udid], { timeout: 15_000 }),
      doDelete: (e) => run('xcrun', ['simctl', 'delete', e.udid], { timeout: 30_000 }),
    });
    handlePlatform('android', reg.android, {
      isBooted: (e) => Boolean(e.pid && pidAlive(e.pid)),
      doShutdown: (e) => stopAndroidEntry(e, { env, run }),
      doDelete: (e) => run(avdBin, ['delete', 'avd', '-n', e.avd], { timeout: 30_000, env: { ...env, ...(sdk ? { ANDROID_HOME: sdk } : {}) } }),
    });

    if (changed) save();
    return actions;
  }, { env });
}

/**
 * Convenience wrapper for build/drive entrypoints: leases an owned iOS simulator when
 * no explicit `pick` / `EXACT_SIM` was given and pooling is enabled, pins `EXACT_SIM`
 * (and defaults `EXACT_SHOW_SIMULATOR=0` for headless agent runs), and returns a handle
 * with `release()` (or null when pooling does not apply).
 */
export function acquirePooledIOS({
  pick,
  worktree,
  appId,
  tv = false,
  interactive = false,
  hideWindow = true,
  pinEnv = true,
  env = process.env,
  run = defaultRun,
} = {}) {
  if (pick || env.EXACT_SIM || !devicePoolEnabled(env, { interactive })) return null;
  const leased = leaseIOSSimulator({ worktree, appId, tv, env, run });
  if (!leased) return null;
  const prevSim = env.EXACT_SIM, prevShow = env.EXACT_SHOW_SIMULATOR;
  if (pinEnv) {
    env.EXACT_SIM = leased.dev.udid;
    if (hideWindow && env.EXACT_SHOW_SIMULATOR === undefined) env.EXACT_SHOW_SIMULATOR = '0';
  }
  let released = false;
  const release = () => {
    if (released) return;
    released = true;
    if (pinEnv) {
      if (prevSim === undefined) delete env.EXACT_SIM; else env.EXACT_SIM = prevSim;
      if (hideWindow && prevShow === undefined) delete env.EXACT_SHOW_SIMULATOR;
    }
    leased.release();
  };
  process.once('exit', release);
  return { ...leased, release: () => { process.removeListener('exit', release); release(); } };
}

/**
 * Convenience wrapper for Android build/drive entrypoints: leases an owned emulator
 * when `ANDROID_SERIAL` is unset and pooling applies, pins `ANDROID_SERIAL`, and returns
 * a handle with `release()` (or null when a physical device or explicit serial applies).
 */
export function acquirePooledAndroid({
  worktree,
  appId,
  interactive = false,
  pinEnv = true,
  env = process.env,
  run = defaultRun,
  spawnEmulator = spawn,
} = {}) {
  if (env.ANDROID_SERIAL || !devicePoolEnabled(env, { interactive })) return null;
  const leased = leaseAndroidEmulator({ worktree, appId, env, run, spawnEmulator });
  if (!leased) return null;
  const prevSerial = env.ANDROID_SERIAL;
  if (pinEnv) env.ANDROID_SERIAL = leased.serial;
  let released = false;
  const release = () => {
    if (released) return;
    released = true;
    if (pinEnv) {
      if (prevSerial === undefined) delete env.ANDROID_SERIAL; else env.ANDROID_SERIAL = prevSerial;
    }
    leased.release();
  };
  process.once('exit', release);
  return { ...leased, release: () => { process.removeListener('exit', release); release(); } };
}

/** Snapshot owned iOS and Android devices and live lease status (`exact status`). */
export function devicePoolSnapshot({ env = process.env, run = defaultRun } = {}) {
  return withDeviceRegistry((reg, _save, root) => {
    const available = Object.keys(reg.ios).length && (process.platform === 'darwin' || run !== defaultRun)
      ? listAvailableSimulators(run)
      : null;
    const ios = Object.values(reg.ios).map((e) => {
      const leased = lockHeld(leaseLockPath(root, 'ios', e.udid), { exclusive: true });
      const owner = leased ? readLeaseOwner(root, 'ios', e.udid) : null;
      return {
        ...e,
        simState: available?.get(e.udid)?.state ?? 'Missing',
        leased,
        holderPid: owner?.pid ?? null,
      };
    });
    const android = Object.values(reg.android).map((e) => {
      const leased = lockHeld(leaseLockPath(root, 'android', e.avd), { exclusive: true });
      const owner = leased ? readLeaseOwner(root, 'android', e.avd) : null;
      return {
        ...e,
        running: Boolean(e.pid && pidAlive(e.pid)),
        leased,
        holderPid: owner?.pid ?? null,
      };
    });
    return {
      root,
      caps: { ios: deviceCap('ios', { env }), android: deviceCap('android', { env }), parkedMax: parkedMax(env) },
      ios,
      android,
    };
  }, { env });
}
