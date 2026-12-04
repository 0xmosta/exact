// Machine-wide orchestration: workspace registry, disk-pressure reclaim ladder,
// worktree lifecycle (add/warm/remove), build prediction (--plan), and CLI verbs
// (status, gc, stop, worktree).
import { Database } from 'bun:sqlite';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, readlinkSync, realpathSync, renameSync, rmSync, statfsSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { slotSnapshot } from './build-slots.mjs';
import { devicePoolSnapshot, reapOwnedDevices, stopWorkspaceDevices } from './device-pool.mjs';
import { reportBuilt } from './help.mjs';
import { cloneTree, evictShellCache, predictShellBuild, shellCacheSnapshot, swiftCacheRoot } from './shell-cache.mjs';
import { clean } from './sweep.mjs';

const ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)));
const DEFAULT_MIN_FREE_GB = 40;
const DEFAULT_HARD_FLOOR_GB = 5;
const DEFAULT_IDLE_TARGET_HOURS = 24;

export function workspacesRoot(env = process.env) {
  return resolve(env.EXACT_WORKSPACES_DIR || resolve(env.HOME ?? homedir(), '.cache/exact'));
}

/** Fast volume free-space probe in GB via statfsSync (avoids slow recursive `du` on ~/.cache/exact). */
export function volumeFreeSpace(path) {
  try {
    const s = statfsSync(path);
    return { gb: Math.floor(Number(s.bavail) * Number(s.bsize) / 1e9) };
  } catch { return null; }
}

function withWorkspaceStore(env, fn) {
  const root = workspacesRoot(env);
  mkdirSync(root, { recursive: true });
  const dbPath = resolve(root, 'workspaces.sqlite');
  const jsonPath = resolve(root, 'workspaces.json');
  const db = new Database(dbPath, { create: true });
  db.exec('PRAGMA busy_timeout = 30000; PRAGMA journal_mode = WAL;');
  db.exec('CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);');
  try {
    db.exec('BEGIN IMMEDIATE');
    let state;
    try {
      state = existsSync(jsonPath) ? JSON.parse(readFileSync(jsonPath, 'utf8')) : { version: 1, workspaces: {} };
    } catch {
      state = { version: 1, workspaces: {} };
    }
    if (!state.workspaces || typeof state.workspaces !== 'object') state.workspaces = {};
    const out = fn(state);
    const tmp = `${jsonPath}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify(state, null, 2) + '\n');
    renameSync(tmp, jsonPath);
    db.exec('COMMIT');
    return out;
  } catch (error) {
    try { db.exec('ROLLBACK'); } catch {}
    throw error;
  } finally {
    db.close();
  }
}

function canonicalDir(dir) {
  const abs = resolve(dir);
  try { return realpathSync(abs); } catch { return abs; }
}

/** Record or refresh a workspace/worktree in ~/.cache/exact/workspaces.json. */
export function recordWorkspace({ dir, appId = null, target = null, host = null, now = Date.now(), env = process.env }) {
  const key = canonicalDir(dir);
  return withWorkspaceStore(env, (state) => {
    const prev = state.workspaces[key] ?? {};
    const entry = {
      dir: key,
      appId: appId ?? prev.appId ?? null,
      target: target ? canonicalDir(target) : prev.target ?? resolve(key, 'target'),
      hosts: [...new Set([...(prev.hosts ?? []), ...(host ? [host] : [])])].sort(),
      lastUsedMs: now,
      updatedAt: new Date(now).toISOString(),
    };
    state.workspaces[key] = entry;
    return entry;
  });
}

/** Remove a workspace record from ~/.cache/exact/workspaces.json. */
export function removeWorkspaceRecord(dir, { env = process.env } = {}) {
  const key = canonicalDir(dir);
  return withWorkspaceStore(env, (state) => {
    const existed = Object.hasOwn(state.workspaces, key);
    delete state.workspaces[key];
    return existed;
  });
}

/** List all registered workspaces with live existence and staleness info. */
export function listWorkspaces({ now = Date.now(), env = process.env } = {}) {
  const root = workspacesRoot(env);
  const jsonPath = resolve(root, 'workspaces.json');
  if (!existsSync(jsonPath)) return [];
  let state;
  try { state = JSON.parse(readFileSync(jsonPath, 'utf8')); } catch { return []; }
  return Object.values(state.workspaces ?? {})
    .map((entry) => {
      const exists = existsSync(entry.dir);
      const targetExists = entry.target ? existsSync(entry.target) : false;
      const idleMs = Math.max(0, now - (entry.lastUsedMs ?? 0));
      return { ...entry, exists, targetExists, idleMs };
    })
    .sort((a, b) => (b.lastUsedMs ?? 0) - (a.lastUsedMs ?? 0));
}

function evictDirByAge(dir, { keepCount = 0, dryRun = false } = {}) {
  if (!existsSync(dir)) return [];
  const entries = readdirSync(dir)
    .filter((n) => !n.startsWith('.'))
    .map((name) => {
      const full = resolve(dir, name);
      let mtime = 0;
      try { mtime = statSync(full).mtimeMs; } catch {}
      return { name, full, mtime };
    })
    .sort((a, b) => b.mtime - a.mtime);
  const removed = [];
  for (const item of entries.slice(keepCount)) {
    removed.push(item.full);
    if (!dryRun) rmSync(item.full, { recursive: true, force: true });
  }
  return removed;
}

/**
 * Reclaim disk space on pressure in strict safety order:
 *   1. Orphaned-worktree and idle unleased owned devices
 *   2. Dormant workspace target/ directories (via sweep.mjs clean, which skips active locks)
 *   3. Shared native shell cache (LRU)
 *   4. Oldest shared Swift / kept-crates caches
 * Throws EXACT_LOW_DISK if free space remains below hardFloorGb after reclaiming.
 */
export async function enforceDiskPressure({
  targetPath = process.cwd(),
  excludeDir = null,
  minFreeGb,
  hardFloorGb,
  idleTargetHours = DEFAULT_IDLE_TARGET_HOURS,
  dryRun = false,
  all = false,
  now = Date.now(),
  env = process.env,
  measureFree = volumeFreeSpace,
  cleanTarget = clean,
  reapDevices = reapOwnedDevices,
  evictShells = evictShellCache,
} = {}) {
  const minGb = Number.isFinite(minFreeGb) ? minFreeGb : Number(env.EXACT_MIN_FREE_GB ?? DEFAULT_MIN_FREE_GB);
  const floorGb = Number.isFinite(hardFloorGb) ? hardFloorGb : Number(env.EXACT_HARD_FLOOR_GB ?? DEFAULT_HARD_FLOOR_GB);
  const readGb = () => measureFree(targetPath)?.gb ?? null;
  const freeGbBefore = readGb();
  const actions = [];

  if (!all && (freeGbBefore === null || freeGbBefore >= minGb)) {
    return { ok: true, skipped: true, dryRun, freeGbBefore, freeGbAfter: freeGbBefore, minFreeGb: minGb, hardFloorGb: floorGb, actions };
  }

  // Step 1: Reap orphaned and idle owned simulators / AVDs.
  const reaped = reapDevices({
    dryRun,
    all,
    now,
    env,
    idleMinutes: all ? 0 : 60,
  });
  if (reaped.deleted.length || reaped.shutdown.length) {
    actions.push({ step: 'devices', deleted: reaped.deleted, shutdown: reaped.shutdown });
  }

  const enough = () => !all && (readGb() ?? Infinity) >= minGb;

  // Step 2: Clean dormant workspace target/ directories via sweep.mjs clean (respects .exact-app-use.lock).
  if (!enough() && process.platform !== 'win32') {
    const exclude = excludeDir ? canonicalDir(excludeDir) : null;
    const idleMs = idleTargetHours * 3_600_000;
    const cleaned = [], busy = [], pruned = [];
    for (const ws of listWorkspaces({ now, env })) {
      if (exclude && ws.dir === exclude && !all) continue;
      if (!ws.exists) {
        if (!dryRun) removeWorkspaceRecord(ws.dir, { env });
        pruned.push(ws.dir);
      }
      if (!ws.target || !ws.targetExists) continue;
      if (!all && ws.exists && ws.idleMs < idleMs) continue;
      // Only clean dedicated app/worktree target directories.
      if (ws.target !== resolve(ws.dir, 'target')) continue;
      try {
        const res = await cleanTarget(ws.target, { dryRun });
        if (res.status === 'busy') busy.push(ws.target);
        else if (res.remove?.length) cleaned.push({ target: ws.target, count: res.remove.length });
      } catch {}
    }
    if (cleaned.length || busy.length || pruned.length) {
      actions.push({ step: 'targets', cleaned, busy, pruned });
    }
  }

  // Step 3: Evict LRU entries from the cross-worktree shell cache.
  if (!enough()) {
    const shellEvict = evictShells({ maxGb: all ? 0 : 8, dryRun, env });
    if (shellEvict.removed?.length) actions.push({ step: 'shells', removed: shellEvict.removed, freedBytes: shellEvict.freedBytes ?? 0 });
  }

  // Step 4: Trim shared Swift (ExactKit + host arms) and kept-crates caches.
  if (!enough()) {
    const swiftDir = swiftCacheRoot(env);
    const swiftRemoved = [
      ...evictDirByAge(resolve(swiftDir, 'exactkit'), { keepCount: all ? 0 : 2, dryRun }),
      ...evictDirByAge(resolve(swiftDir, 'arms'), { keepCount: all ? 0 : 4, dryRun }),
    ];
    const keptDir = resolve(env.EXACT_KEPT_CRATES_DIR || resolve(env.HOME ?? homedir(), '.cache/exact/kept-crates'));
    const keptRemoved = evictDirByAge(keptDir, { keepCount: all ? 0 : 2, dryRun });
    if (swiftRemoved.length || keptRemoved.length) {
      actions.push({ step: 'shared-caches', swiftRemoved: swiftRemoved.length, keptCratesRemoved: keptRemoved.length });
    }
  }

  const freeGbAfter = readGb();
  if (!dryRun && freeGbAfter !== null && freeGbAfter < floorGb) {
    const err = new Error(
      `disk free space is ${freeGbAfter} GB (below ${floorGb} GB floor) after reclaiming Exact caches; ` +
      `run \`bun scripts/exact.mjs gc --dry-run\` to inspect or free disk space before building`,
    );
    err.code = 'EXACT_LOW_DISK';
    throw err;
  }

  return { ok: true, skipped: false, dryRun, freeGbBefore, freeGbAfter, minFreeGb: minGb, hardFloorGb: floorGb, actions };
}

/** Pre-build hook called by Apple/Android builds: record workspace and enforce disk floor. */
export async function prepareBuildHost({ app, host, targetPath, env = process.env }) {
  try {
    recordWorkspace({ dir: app.dir, appId: app.id ?? null, target: targetPath ?? app.target, host, env });
  } catch {}
  const target = existsSync(targetPath ?? app.target) ? (targetPath ?? app.target) : app.dir;
  const result = await enforceDiskPressure({ targetPath: target, excludeDir: app.dir, env });
  if (!result.skipped && result.actions.length) {
    console.error(`exact: reclaimed caches under disk pressure (${result.freeGbBefore} GB -> ${result.freeGbAfter} GB free)`);
  }
  return result;
}

/** Print build/shell-cache prediction for `ios --plan` or `android --plan`. */
export function printBuildPlan({ app, host, target, root = ROOT, json = false, production = false, linkMode = 'all', env = process.env }) {
  const prediction = predictShellBuild({ app, host, target, root, production, linkMode, env });
  const payload = {
    plan: true,
    app: app.name,
    appId: app.id ?? null,
    host,
    target,
    ...prediction,
  };
  if (json) {
    reportBuilt(payload);
    return payload;
  }
  if (!prediction.eligible) {
    console.log(`${host} --plan (${app.name}): full native build required (${prediction.reason})`);
    return payload;
  }
  if (prediction.hit) {
    console.log(`${host} --plan (${app.name}): shell cache HIT (${prediction.key.slice(0, 8)}) — skips native compile, bakes plan override only`);
    if (prediction.buildMs) console.log(`  cached build saved ~${(prediction.buildMs / 1000).toFixed(1)} s`);
    return payload;
  }
  console.log(`${host} --plan (${app.name}): shell cache MISS (${prediction.key.slice(0, 8)}) — full native build required`);
  if (prediction.reasons?.length) {
    for (const reason of prediction.reasons) console.log(`  invalidated: ${reason}`);
  } else {
    console.log('  no cached shell exists for this app and target yet');
  }
  return payload;
}

// ---------------------------------------------------------------- Worktree lifecycle

function git(dir, args) {
  return spawnSync('git', ['--no-optional-locks', '-C', dir, ...args], { encoding: 'utf8' });
}

/** Return the primary worktree root for the git repository containing `dir`, or null. */
export function mainWorktreeOf(dir) {
  const res = git(dir, ['worktree', 'list', '--porcelain']);
  if (res.status !== 0) return null;
  for (const line of (res.stdout ?? '').split('\n')) {
    if (line.startsWith('worktree ')) return canonicalDir(line.slice('worktree '.length).trim());
  }
  return null;
}

function lockfileHash(dir) {
  for (const name of ['bun.lock', 'package-lock.json', 'pnpm-lock.yaml']) {
    const file = resolve(dir, name);
    if (existsSync(file)) {
      return `${name}:${createHash('sha256').update(readFileSync(file)).digest('hex')}`;
    }
  }
  return null;
}

/**
 * Warm any worktree (including externally created worktrees):
 * - APFS-clones node_modules from the main worktree when lockfiles match (never touches target/)
 * - Records the worktree in workspaces.json
 * - Reports shell cache hit/miss predictions for declared native hosts
 */
export async function worktreeWarm(dir = process.cwd(), { env = process.env, root = ROOT } = {}) {
  const targetDir = canonicalDir(dir);
  if (!existsSync(targetDir)) throw new Error(`worktree does not exist: ${targetDir}`);
  const main = mainWorktreeOf(targetDir);
  let clonedNodeModules = false;

  if (main && main !== targetDir) {
    const srcNm = resolve(main, 'node_modules');
    const dstNm = resolve(targetDir, 'node_modules');
    if (!existsSync(dstNm) && existsSync(srcNm)) {
      const mainLock = lockfileHash(main);
      const wtLock = lockfileHash(targetDir);
      if (mainLock && mainLock === wtLock) {
        cloneTree(srcNm, dstNm);
        clonedNodeModules = true;
      }
    }
    const srcCheckout = resolve(main, '.exact/checkout');
    const dstCheckout = resolve(targetDir, '.exact/checkout');
    const srcInfo = lstatSync(srcCheckout, { throwIfNoEntry: false });
    if (srcInfo && !lstatSync(dstCheckout, { throwIfNoEntry: false })) {
      mkdirSync(dirname(dstCheckout), { recursive: true });
      if (srcInfo.isSymbolicLink()) symlinkSync(readlinkSync(srcCheckout), dstCheckout);
      else if (srcInfo.isFile()) writeFileSync(dstCheckout, readFileSync(srcCheckout));
    }
  }

  let app = null;
  const predictions = {};
  if (existsSync(resolve(targetDir, 'app.contract'))) {
    try {
      const { resolveApp } = await import('./app.mjs');
      app = resolveApp(targetDir, { useOutput: false });
      const hosts = Object.keys(app.manifest?.host ?? {});
      if (process.platform === 'darwin' && (!hosts.length || hosts.includes('ios'))) {
        predictions.ios = predictShellBuild({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, env });
      }
      if (hosts.includes('android')) {
        predictions.android = predictShellBuild({ app, host: 'android', target: 'aarch64-linux-android', root, env });
      }
    } catch {}
  }

  recordWorkspace({ dir: targetDir, appId: app?.id ?? null, target: app?.target ?? resolve(targetDir, 'target'), env });
  return { dir: targetDir, mainWorktree: main, clonedNodeModules, appId: app?.id ?? null, predictions };
}

/** Create a git worktree and warm it immediately. */
export async function worktreeAdd(pathArg, gitArgs = [], { cwd = process.cwd(), env = process.env, root = ROOT } = {}) {
  if (!pathArg) throw new Error('usage: worktree add <path> [<commit-ish> | -b <branch> ...]');
  const dest = resolve(cwd, pathArg);
  const res = git(cwd, ['worktree', 'add', dest, ...gitArgs]);
  if (res.status !== 0) {
    throw new Error(`git worktree add failed: ${(res.stderr || res.stdout || '').trim()}`);
  }
  const warmed = await worktreeWarm(dest, { env, root });
  return { created: warmed.dir, ...warmed };
}

/** Safely remove a git worktree: refuse dirty/unpushed unless --force, stop devices, clean target, reap orphans. */
export async function worktreeRemove(
  pathArg,
  {
    force = false,
    cwd = process.cwd(),
    env = process.env,
    stopDevices = stopWorkspaceDevices,
    reapDevices = reapOwnedDevices,
    cleanTarget = clean,
  } = {},
) {
  if (!pathArg) throw new Error('usage: worktree remove <path> [--force]');
  const targetDir = canonicalDir(resolve(cwd, pathArg));
  if (!existsSync(targetDir)) throw new Error(`worktree does not exist: ${targetDir}`);
  const main = mainWorktreeOf(targetDir);
  if (!main) throw new Error(`not a git worktree: ${targetDir}`);
  if (main === targetDir) throw new Error(`refusing to remove the primary checkout: ${targetDir}`);

  if (!force) {
    const status = git(targetDir, ['status', '--porcelain']);
    if (status.status === 0 && status.stdout.trim()) {
      throw new Error(`worktree ${targetDir} has uncommitted changes (pass --force to remove anyway)`);
    }
    const ahead = git(targetDir, ['rev-list', '--count', '@{u}..HEAD']);
    if (ahead.status === 0 && Number.parseInt(ahead.stdout.trim(), 10) > 0) {
      throw new Error(`worktree ${targetDir} has ${ahead.stdout.trim()} unpushed commit(s) (pass --force to remove anyway)`);
    }
  }

  const stopped = stopDevices(targetDir, { detach: false, env });
  const target = resolve(targetDir, 'target');
  let targetCleaned = false;
  if (process.platform !== 'win32' && existsSync(target)) {
    try {
      const res = await cleanTarget(target, { dryRun: false });
      targetCleaned = res.status === 'ok';
    } catch {}
  }

  const removeArgs = ['worktree', 'remove', ...(force ? ['--force'] : []), targetDir];
  const rm = git(main, removeArgs);
  if (rm.status !== 0) {
    throw new Error(`git worktree remove failed: ${(rm.stderr || rm.stdout || '').trim()}`);
  }

  removeWorkspaceRecord(targetDir, { env });
  const reaped = reapDevices({ env });
  return { removed: targetDir, stoppedDevices: stopped, targetCleaned, reaped };
}

// ---------------------------------------------------------------- Status + CLI

/** Gather live machine-wide status across slots, devices, shell cache, workspaces, and disk. */
export function orchestrationStatus({ cwd = process.cwd(), env = process.env, now = Date.now() } = {}) {
  return {
    version: 1,
    slots: slotSnapshot({ env }),
    devices: devicePoolSnapshot({ env }),
    shells: shellCacheSnapshot({ env }),
    workspaces: listWorkspaces({ now, env }),
    disk: volumeFreeSpace(cwd),
  };
}

function formatBytes(bytes) {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(2)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  if (bytes >= 1e3) return `${(bytes / 1e3).toFixed(0)} KB`;
  return `${bytes} B`;
}

export function formatOrchestrationStatus(snap) {
  const lines = [];
  const disk = snap.disk ? `${snap.disk.gb} GB free` : 'unknown';
  lines.push(`Exact machine status (disk: ${disk})`);

  const activeSlots = Object.entries(snap.slots.pools ?? {}).flatMap(([pool, info]) =>
    (info.holders ?? []).map((s) => `${pool}#${s.slot}/${info.cap} pid=${s.pid} ${s.label || s.worktree || ''}`.trim()));
  const sf = (snap.slots.inflight ?? []).map((s) => `single-flight ${s.digest.slice(0, 8)} pid=${s.pid} ${s.label || ''}`.trim());
  lines.push(`Slots: ${activeSlots.length + sf.length} active`);
  for (const item of [...activeSlots, ...sf]) lines.push(`  ${item}`);

  const iosDevs = snap.devices.ios ?? [];
  const androidDevs = snap.devices.android ?? [];
  lines.push(`Owned devices: ${iosDevs.length} iOS (cap ${snap.devices.caps.ios}), ${androidDevs.length} Android (cap ${snap.devices.caps.android})`);
  for (const d of iosDevs) {
    lines.push(`  ios ${d.name} [${d.udid.slice(0, 8)}] ${d.leased ? `leased pid=${d.holderPid}` : 'parked'} worktree=${d.worktree ? basename(d.worktree) : '-'}`);
  }
  for (const d of androidDevs) {
    lines.push(`  android ${d.avd} [${d.serial}] ${d.leased ? `leased pid=${d.holderPid}` : 'parked'} worktree=${d.worktree ? basename(d.worktree) : '-'}`);
  }

  const hitSummary = snap.shells.hitRate === null ? '' : `, hit rate ${(snap.shells.hitRate * 100).toFixed(0)}%`;
  lines.push(`Shell cache: ${snap.shells.entries} entries (${formatBytes(snap.shells.bytes)}${hitSummary}) at ${snap.shells.root}`);
  lines.push(`Shared caches: Swift ${formatBytes(snap.shells.swiftBytes)}, Gradle ${formatBytes(snap.shells.gradleBytes)}`);

  lines.push(`Workspaces: ${snap.workspaces.length} tracked`);
  for (const ws of snap.workspaces.slice(0, 12)) {
    const mins = Math.round(ws.idleMs / 60_000);
    lines.push(`  ${ws.dir}${ws.exists ? '' : ' (missing)'} idle=${mins}m${ws.appId ? ` app=${ws.appId}` : ''}`);
  }
  return lines.join('\n');
}

function formatGcResult(res) {
  const mode = res.dryRun ? 'dry-run' : 'reclaimed';
  if (res.skipped && !res.actions.length) {
    return `gc (${mode}): ${res.freeGbBefore ?? '?'} GB free (above ${res.minFreeGb} GB threshold); nothing to reclaim`;
  }
  const lines = [`gc (${mode}): ${res.freeGbBefore ?? '?'} GB -> ${res.freeGbAfter ?? '?'} GB free`];
  for (const a of res.actions) {
    if (a.step === 'devices') lines.push(`  devices: deleted ${a.deleted.length}, shut down ${a.shutdown.length}`);
    else if (a.step === 'targets') lines.push(`  targets: cleaned ${a.cleaned.length}, busy ${a.busy.length}, pruned ${a.pruned.length}`);
    else if (a.step === 'shells') lines.push(`  shells: evicted ${a.removed.length} (${formatBytes(a.freedBytes ?? 0)})`);
    else if (a.step === 'shared-caches') lines.push(`  shared caches: removed ${a.swiftRemoved} Swift, ${a.keptCratesRemoved} kept-crates`);
  }
  if (!res.actions.length) lines.push('  nothing eligible to reclaim');
  return lines.join('\n');
}

/** Run `status`, `gc`, `stop`, or `worktree` CLI subcommands. Returns exit code. */
export async function runOrchestrationCli(verb, argv = [], { cwd = process.cwd(), root = ROOT, env = process.env } = {}) {
  const json = argv.includes('--json');
  const out = (payload, text) => {
    if (json) console.log(JSON.stringify(payload));
    else console.log(text);
  };

  try {
    if (verb === 'status') {
      const snap = orchestrationStatus({ cwd, env });
      out(snap, formatOrchestrationStatus(snap));
      return 0;
    }
    if (verb === 'gc') {
      const dryRun = argv.includes('--dry-run');
      const all = argv.includes('--all');
      // Manual `gc` always runs the reclaim steps (using all=true or minFreeGb=Infinity for idle cleanup).
      const res = await enforceDiskPressure({
        targetPath: cwd,
        minFreeGb: Infinity,
        hardFloorGb: 0,
        dryRun,
        all,
        env,
      });
      out(res, formatGcResult(res));
      return 0;
    }
    if (verb === 'stop') {
      const all = argv.includes('--all');
      const dirFlag = argv.indexOf('--dir');
      const targetDir = all ? null : (dirFlag >= 0 && argv[dirFlag + 1] ? resolve(cwd, argv[dirFlag + 1]) : cwd);
      const stopped = stopWorkspaceDevices(targetDir, { env });
      const payload = { targetDir: targetDir ?? 'all', stopped };
      out(payload, stopped.length ? `stopped ${stopped.length} owned device(s): ${stopped.map((d) => `${d.platform}:${d.id}`).join(', ')}` : 'no running owned devices to stop');
      return 0;
    }
    if (verb === 'worktree') {
      const [sub, ...rest] = argv;
      const force = rest.includes('--force');
      const positional = rest.filter((a) => a !== '--json' && a !== '--force');
      if (sub === 'add') {
        const [pathArg, ...gitArgs] = positional;
        const res = await worktreeAdd(pathArg, gitArgs, { cwd, env, root });
        out(res, `worktree ready: ${res.created}${res.clonedNodeModules ? ' (cloned node_modules)' : ''}`);
        return 0;
      }
      if (sub === 'warm') {
        const res = await worktreeWarm(positional[0] ? resolve(cwd, positional[0]) : cwd, { env, root });
        const summary = Object.entries(res.predictions).map(([h, p]) => `${h}=${p.hit ? 'HIT' : 'MISS'}`).join(', ');
        out(res, `worktree warmed: ${res.dir}${res.clonedNodeModules ? ' (cloned node_modules)' : ''}${summary ? ` [shell cache: ${summary}]` : ''}`);
        return 0;
      }
      if (sub === 'remove' || sub === 'rm') {
        const res = await worktreeRemove(positional[0], { force, cwd, env });
        out(res, `worktree removed: ${res.removed} (stopped ${res.stoppedDevices.length} device(s), reaped ${res.reaped.deleted.length} orphan(s))`);
        return 0;
      }
      throw new Error('usage: worktree <add <path> [git args...] | warm [<path>] | remove <path> [--force]> [--json]');
    }
    throw new Error(`unknown orchestration verb: ${verb}`);
  } catch (error) {
    if (json) console.log(JSON.stringify({ ok: false, code: error.code ?? 'error', error: error.message }));
    else console.error(`${verb}: ${error.message}`);
    return error.code === 'EXACT_LOW_DISK' ? 1 : 2;
  }
}

if (import.meta.main) {
  const [verb, ...rest] = process.argv.slice(2);
  process.exit(await runOrchestrationCli(verb, rest));
}
