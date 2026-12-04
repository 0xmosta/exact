// Cross-worktree native shell cache, shared Swift host arms/ExactKit cache, and
// Android Gradle local build cache + plan-override staging.
//
// Trust boundary: every shared cache here is strictly development-trust only
// (EXACT_UPDATE_TRUST !== 'production'). Production and distribution builds
// never read from or write to these machine-shared caches.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, dirname, relative, resolve, sep } from 'node:path';
import { singleFlight } from './build-slots.mjs';

const DEFAULT_MAX_SHELL_GB = 15;
const MAX_ARMS_PER_NAME = 12;

export const shellCacheEnabled = (env = process.env) =>
  env.EXACT_UPDATE_TRUST !== 'production' && env.EXACT_SHELL_CACHE !== '0';

export const swiftCacheEnabled = (env = process.env) =>
  env.EXACT_UPDATE_TRUST !== 'production' && env.EXACT_APPLE_SWIFT_CACHE !== '0';

export const gradleCacheEnabled = (env = process.env) =>
  env.EXACT_UPDATE_TRUST !== 'production' && env.EXACT_GRADLE_CACHE !== '0';

export function shellCacheRoot(env = process.env) {
  return resolve(env.EXACT_SHELL_CACHE_DIR || resolve(env.HOME ?? homedir(), '.cache/exact/shells'));
}

export function swiftCacheRoot(env = process.env) {
  return resolve(env.EXACT_APPLE_SWIFT_CACHE_DIR || resolve(env.HOME ?? homedir(), '.cache/exact/apple-swift'));
}

export function gradleCacheRoot(env = process.env) {
  return resolve(env.EXACT_GRADLE_CACHE_DIR || resolve(env.HOME ?? homedir(), '.cache/exact/gradle-cache'));
}

/** Clone a file or directory tree using APFS CoW / Linux reflink when available. */
export function cloneTree(source, dest) {
  mkdirSync(dirname(dest), { recursive: true });
  rmSync(dest, { recursive: true, force: true });
  if (process.platform === 'darwin') {
    if (spawnSync('cp', ['-c', '-R', '-p', source, dest], { stdio: 'ignore' }).status === 0) return;
  } else if (process.platform === 'linux') {
    if (spawnSync('cp', ['--reflink=auto', '-R', '-p', source, dest], { stdio: 'ignore' }).status === 0) return;
  }
  cpSync(source, dest, { recursive: true, preserveTimestamps: true });
}

// ---------------------------------------------------------------- 3A: Shared Swift host arms & ExactKit

/** Fetch a path-normalized compiled host arm (`ExactWebArm`, `ExactVideoArm`, etc.) from the machine cache. */
export function takeSharedArm(key, fileName, dest, { env = process.env } = {}) {
  if (!swiftCacheEnabled(env)) return false;
  const cached = resolve(swiftCacheRoot(env), 'arms', `${key}-${fileName}`);
  if (!existsSync(cached)) return false;
  try {
    const now = new Date();
    utimesSync(cached, now, now);
    mkdirSync(dirname(dest), { recursive: true });
    copyFileSync(cached, dest);
    return true;
  } catch { return false; }
}

/** Publish a compiled host arm into the machine cache and evict oldest entries beyond MAX_ARMS_PER_NAME. */
export function keepSharedArm(key, fileName, src, { env = process.env } = {}) {
  if (!swiftCacheEnabled(env) || !existsSync(src)) return false;
  const dir = resolve(swiftCacheRoot(env), 'arms');
  const dest = resolve(dir, `${key}-${fileName}`);
  if (existsSync(dest)) return true;
  const tmp = resolve(dir, `.${key}-${fileName}.${process.pid}.tmp`);
  try {
    mkdirSync(dir, { recursive: true });
    copyFileSync(src, tmp);
    renameSync(tmp, dest);
    const at = (f) => { try { return statSync(resolve(dir, f)).mtimeMs; } catch { return 0; } };
    const same = readdirSync(dir)
      .filter((f) => /^[0-9a-f]{16}-/.test(f) && f.slice(17) === fileName)
      .sort((a, b) => at(b) - at(a));
    for (const old of same.slice(MAX_ARMS_PER_NAME)) rmSync(resolve(dir, old), { force: true });
    return true;
  } catch {
    rmSync(tmp, { force: true });
    return false;
  }
}

function hashFileOrDir(path, { skipNames = new Set(['.git', 'target', 'node_modules', '.build', '.exact']) } = {}) {
  const hash = createHash('sha256');
  const walk = (at, rel = '') => {
    let st;
    try { st = lstatSync(at); } catch { return; }
    if (st.isSymbolicLink()) {
      hash.update(`L:${rel}\0`);
      try { hash.update(realpathSync(at)); } catch {}
      hash.update('\n');
      return;
    }
    if (st.isDirectory()) {
      const entries = readdirSync(at).sort();
      for (const name of entries) {
        if (skipNames.has(name)) continue;
        walk(resolve(at, name), rel ? `${rel}/${name}` : name);
      }
      return;
    }
    if (st.isFile()) {
      hash.update(`F:${rel}\0`);
      hash.update(readFileSync(at));
      hash.update('\n');
    }
  };
  walk(path);
  return hash.digest('hex');
}

/** Content key for ExactKit Swift host sources + compiler + destination/deployment flags. */
export function exactKitKey({ root, sdk, swiftc, destination, deploymentTarget, flags = [] }) {
  const hash = createHash('sha256');
  hash.update(JSON.stringify([destination, deploymentTarget, sdk, swiftc, flags]) + '\n');
  const pkg = resolve(root, 'host/apple/Package.swift');
  if (existsSync(pkg)) hash.update(readFileSync(pkg));
  const sources = resolve(root, 'host/apple/Sources/ExactKit');
  if (existsSync(sources)) hash.update(hashFileOrDir(sources));
  return hash.digest('hex').slice(0, 24);
}

/** Seed a fresh worktree's `apple-swift` scratch from a machine-cached ExactKit build (development trust only). */
export function takeSharedExactKit(key, swiftBuildRoot, { env = process.env } = {}) {
  if (!swiftCacheEnabled(env) || existsSync(swiftBuildRoot)) return false;
  const entry = resolve(swiftCacheRoot(env), 'exactkit', key);
  if (!existsSync(resolve(entry, 'ready.json'))) return false;
  try {
    const now = new Date();
    utimesSync(entry, now, now);
    cloneTree(resolve(entry, 'scratch'), swiftBuildRoot);
    return true;
  } catch {
    rmSync(swiftBuildRoot, { recursive: true, force: true });
    return false;
  }
}

/** Publish a worktree's compiled `apple-swift` scratch into the machine cache, omitting volatile module caches. */
export function keepSharedExactKit(key, swiftBuildRoot, { env = process.env, maxEntries = 6 } = {}) {
  if (!swiftCacheEnabled(env) || !existsSync(swiftBuildRoot)) return false;
  const base = resolve(swiftCacheRoot(env), 'exactkit');
  const dest = resolve(base, key);
  if (existsSync(resolve(dest, 'ready.json'))) return true;
  const stage = resolve(base, `.${key}.${process.pid}.tmp`);
  try {
    mkdirSync(base, { recursive: true });
    rmSync(stage, { recursive: true, force: true });
    cloneTree(swiftBuildRoot, resolve(stage, 'scratch'));
    // Drop path-sensitive Clang/Swift module caches and lockfiles before sharing.
    for (const drop of ['ModuleCache.noindex', 'webarm-module-cache', '.lock']) {
      rmSync(resolve(stage, 'scratch', drop), { recursive: true, force: true });
    }
    writeFileSync(resolve(stage, 'ready.json'), JSON.stringify({ key, kept: new Date().toISOString() }) + '\n');
    renameSync(stage, dest);
    const entries = readdirSync(base)
      .filter((n) => !n.startsWith('.'))
      .map((n) => ({ n, at: statSync(resolve(base, n)).mtimeMs }))
      .sort((a, b) => b.at - a.at);
    for (const old of entries.slice(maxEntries)) rmSync(resolve(base, old.n), { recursive: true, force: true });
    return true;
  } catch {
    rmSync(stage, { recursive: true, force: true });
    return false;
  }
}

// ---------------------------------------------------------------- 3B: Fingerprinted native shell cache

const APP_MANIFEST_NATIVE_KEYS = [
  'app', 'id', 'name', 'host', 'modules', 'packages', 'icons', 'alternate_icons',
  'variants', 'audio_session', 'protocol_handlers', 'associated_domains',
  'share_target', 'env', 'link', 'gpu', 'rust', 'permissions', 'widgets', 'activities',
];

const EXACT_COMMON_NATIVE_DIRS = [
  'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml',
  'kernel', 'runner', 'js', 'plan', 'route', 'motion', 'color', 'num',
  'canvas', 'gpu', 'svg-filter', 'textflow', 'update', 'grants', 'data',
  'markdown', 'editors', 'filesystem',
];

const EXACT_HOST_DIRS = {
  ios: ['host/apple'],
  macos: ['host/apple'],
  android: ['host/android', 'host/painted'],
};

const APP_NATIVE_ENTRIES = {
  ios: ['modules/apple', 'modules/ios', 'assets', 'deck', 'fonts', 'strings', 'shaders', 'PrivacyInfo.xcprivacy'],
  macos: ['modules/apple', 'modules/macos', 'assets', 'deck', 'fonts', 'strings', 'shaders', 'PrivacyInfo.xcprivacy', 'app.entitlements'],
  android: ['modules/android', 'assets', 'deck', 'fonts', 'strings', 'shaders', 'gradle.lockfile', 'gradle-verification.xml', 'google-services.json'],
};

/** Whether this app + host combination is eligible for the cross-worktree native shell cache. */
export function shellCacheEligible(app, { host, production = false, linkMode = 'all', env = process.env } = {}) {
  if (production || !shellCacheEnabled(env)) return { eligible: false, reason: 'production trust or EXACT_SHELL_CACHE=0' };
  if (!['ios', 'macos', 'android'].includes(host)) return { eligible: false, reason: `unsupported host ${host}` };
  const manifest = app.manifest ?? {};
  if (manifest.rust?.data || existsSync(resolve(app.dir, 'rust/Cargo.toml')) || existsSync(resolve(app.dir, 'data/Cargo.toml'))) {
    return { eligible: false, reason: 'app has a custom Rust data crate' };
  }
  if ((host === 'ios' || host === 'macos') && linkMode === 'plan') {
    return { eligible: false, reason: 'build links only plan capabilities (--link plan)' };
  }
  if (manifest.widgets?.length || manifest.activities?.length) {
    return { eligible: false, reason: 'app declares widgets or Live Activities' };
  }
  if (manifest.game !== undefined) {
    return { eligible: false, reason: 'game builds embed compiled GPU crates' };
  }
  return { eligible: true, reason: null };
}

function stableJson(value) {
  if (Array.isArray(value)) return `[${value.map(stableJson).join(',')}]`;
  if (value && typeof value === 'object') {
    return `{${Object.keys(value).sort().map((k) => `${JSON.stringify(k)}:${stableJson(value[k])}`).join(',')}}`;
  }
  return JSON.stringify(value);
}

function hashNativeManifest(manifest = {}) {
  const subset = {};
  for (const key of APP_MANIFEST_NATIVE_KEYS) {
    if (manifest[key] !== undefined) subset[key] = manifest[key];
  }
  if (manifest.deploy?.store !== undefined) subset.deployStore = manifest.deploy.store;
  return createHash('sha256').update(stableJson(subset)).digest('hex');
}

function hashExactNative(root, host, run = spawnSync) {
  const paths = [...EXACT_COMMON_NATIVE_DIRS, ...(EXACT_HOST_DIRS[host] ?? [])].filter((p) => existsSync(resolve(root, p)));
  // Fast path: if exact2 checkout is clean on native paths, hash git object IDs (~15 ms).
  const status = run('git', ['--no-optional-locks', '-C', root, 'status', '--porcelain', '--', ...paths], { encoding: 'utf8', timeout: 5000 });
  if (status.status === 0 && !status.stdout.trim()) {
    const rev = run('git', ['--no-optional-locks', '-C', root, 'ls-tree', 'HEAD', '--', ...paths], { encoding: 'utf8', timeout: 5000 });
    if (rev.status === 0 && rev.stdout.trim()) {
      return createHash('sha256').update(rev.stdout).digest('hex');
    }
  }
  const hash = createHash('sha256');
  for (const rel of paths.sort()) {
    hash.update(`${rel}:${hashFileOrDir(resolve(root, rel))}\n`);
  }
  return hash.digest('hex');
}

function defaultToolchainProbe(host, env, run = spawnSync, root = undefined) {
  let probeEnv = env;
  if (process.platform === 'darwin' && !probeEnv.DEVELOPER_DIR) {
    const selected = run('xcode-select', ['-p'], { encoding: 'utf8', env: probeEnv, timeout: 5000 }).stdout?.trim() ?? '';
    const xcode = '/Applications/Xcode.app/Contents/Developer';
    if (selected.includes('CommandLineTools') && existsSync(xcode)) probeEnv = { ...probeEnv, DEVELOPER_DIR: xcode };
  }
  const read = (cmd, args) => {
    const r = run(cmd, args, { ...(root ? { cwd: root } : {}), encoding: 'utf8', env: probeEnv, timeout: 5000 });
    return r.status === 0 ? (r.stdout || r.stderr || '').trim() : '';
  };
  const info = { rustc: read('rustc', ['-vV']) };
  if (host === 'ios' || host === 'macos') {
    const sdk = host === 'ios' ? 'iphonesimulator' : 'macosx';
    info.sdk = read('xcrun', ['--sdk', sdk, '--show-sdk-version']);
    info.swiftc = read('xcrun', ['--sdk', sdk, 'swiftc', '--version']);
  } else if (host === 'android') {
    info.ndk = basename(probeEnv.ANDROID_NDK_HOME ?? '');
    info.java = read('java', ['-version']).split('\n')[0] ?? '';
  }
  return info;
}

/**
 * Compute a deterministic native-shell fingerprint for `app` on `host`.
 * Excludes `.contract`, `app.ts`, and pure JS/TS files so plan-only edits hit the same shell!
 */
export function computeShellFingerprint({
  app,
  host,
  target,
  root,
  env = process.env,
  toolchainProbe = defaultToolchainProbe,
  run = spawnSync,
  extra = {},
} = {}) {
  const sections = {};
  sections.platform = createHash('sha256').update(stableJson({
    host,
    target,
    os: process.platform,
    arch: process.arch,
    variant: env.EXACT_VARIANT ?? app.manifest?.variant?.name ?? null,
    backendOrigin: env.EXACT_BACKEND_ORIGIN ?? null,
    extra,
  })).digest('hex');
  sections.toolchain = createHash('sha256').update(stableJson(toolchainProbe(host, env, run, root))).digest('hex');
  sections.exact_native = hashExactNative(root, host, run);
  sections.app_manifest = hashNativeManifest(app.manifest);

  const nativeHash = createHash('sha256');
  for (const rel of APP_NATIVE_ENTRIES[host] ?? []) {
    const full = resolve(app.dir, rel);
    if (existsSync(full)) nativeHash.update(`${rel}:${hashFileOrDir(full)}\n`);
  }
  // Package lockfile pins native package implementations (e.g. @exact/camera).
  for (const lock of ['bun.lock', 'package-lock.json', 'pnpm-lock.yaml']) {
    const full = resolve(app.dir, lock);
    if (existsSync(full)) nativeHash.update(`${lock}:${hashFileOrDir(full)}\n`);
  }
  sections.app_native_files = nativeHash.digest('hex');

  const key = createHash('sha256').update(stableJson(sections)).digest('hex').slice(0, 32);
  return { key, sections };
}

const SECTION_LABELS = {
  platform: 'target platform or variant',
  toolchain: 'compiler or SDK toolchain',
  exact_native: 'Exact native host/runtime sources',
  app_manifest: 'app.json native configuration',
  app_native_files: 'app native modules, assets, or locks',
};

/** Human-readable reasons explaining why `nextSections` missed `prevSections`. */
export function explainShellMiss(prevSections, nextSections) {
  if (!prevSections) return ['no prior cached shell for this app and host'];
  const diffs = [];
  for (const key of Object.keys(nextSections)) {
    if (prevSections[key] !== nextSections[key]) diffs.push(`${SECTION_LABELS[key] ?? key} changed`);
  }
  return diffs.length ? diffs : ['cache entry evicted or missing'];
}

function statsPath(root) { return resolve(root, 'stats.json'); }

function readStats(root) {
  try { return JSON.parse(readFileSync(statsPath(root), 'utf8')); }
  catch { return { version: 1, hits: 0, misses: 0, savedMs: 0, lastByApp: {} }; }
}

function updateStats(root, fn) {
  mkdirSync(root, { recursive: true });
  const stats = readStats(root);
  fn(stats);
  const tmp = `${statsPath(root)}.${process.pid}.tmp`;
  try {
    writeFileSync(tmp, JSON.stringify(stats, null, 2) + '\n');
    renameSync(tmp, statsPath(root));
  } catch { rmSync(tmp, { force: true }); }
}

function dirBytes(path) {
  let total = 0;
  const walk = (at) => {
    let st;
    try { st = lstatSync(at); } catch { return; }
    if (st.isDirectory()) {
      for (const name of readdirSync(at)) walk(resolve(at, name));
    } else if (st.isFile()) total += st.size;
  };
  walk(path);
  return total;
}

/** Look up a cached shell entry for `(host, key)`, returning its metadata + paths or null. */
export function lookupShell(host, key, { env = process.env } = {}) {
  if (!shellCacheEnabled(env)) return null;
  const dir = resolve(shellCacheRoot(env), host, key);
  const metaPath = resolve(dir, 'meta.json');
  if (!existsSync(metaPath)) return null;
  try {
    const meta = JSON.parse(readFileSync(metaPath, 'utf8'));
    const artifact = resolve(dir, 'artifact', meta.artifactName);
    if (!existsSync(artifact)) return null;
    return {
      dir,
      meta,
      artifact,
      receipt: meta.hasReceipt ? resolve(dir, 'receipt.json') : null,
      moduleReceipt: meta.hasModuleReceipt ? resolve(dir, 'app.module.json') : null,
      androidRecord: meta.hasAndroidRecord ? resolve(dir, 'exact-build.json') : null,
    };
  } catch { return null; }
}

/** Publish a freshly built development shell (.app or .apk) into the machine cache. */
export function publishShell({
  host,
  key,
  sections,
  appId,
  target,
  artifactPath,
  receiptPath = null,
  moduleReceiptPath = null,
  androidRecordPath = null,
  buildMs = 0,
  env = process.env,
} = {}) {
  if (!shellCacheEnabled(env) || !existsSync(artifactPath)) return null;
  const root = shellCacheRoot(env);
  const hostDir = resolve(root, host);
  const dest = resolve(hostDir, key);
  const stage = resolve(hostDir, `.${key}.${process.pid}.tmp`);
  try {
    mkdirSync(hostDir, { recursive: true });
    rmSync(stage, { recursive: true, force: true });
    const artifactName = basename(artifactPath);
    cloneTree(artifactPath, resolve(stage, 'artifact', artifactName));
    const hasReceipt = Boolean(receiptPath && existsSync(receiptPath));
    if (hasReceipt) copyFileSync(receiptPath, resolve(stage, 'receipt.json'));
    const hasModuleReceipt = Boolean(moduleReceiptPath && existsSync(moduleReceiptPath));
    if (hasModuleReceipt) copyFileSync(moduleReceiptPath, resolve(stage, 'app.module.json'));
    const hasAndroidRecord = Boolean(androidRecordPath && existsSync(androidRecordPath));
    if (hasAndroidRecord) copyFileSync(androidRecordPath, resolve(stage, 'exact-build.json'));
    const bytes = dirBytes(stage);
    const meta = {
      version: 1,
      key,
      host,
      target,
      appId,
      artifactName,
      hasReceipt,
      hasModuleReceipt,
      hasAndroidRecord,
      sections,
      buildMs,
      bytes,
      created: new Date().toISOString(),
      lastUsed: Date.now(),
    };
    writeFileSync(resolve(stage, 'meta.json'), JSON.stringify(meta, null, 2) + '\n');
    rmSync(dest, { recursive: true, force: true });
    renameSync(stage, dest);
    updateStats(root, (s) => {
      s.misses = (s.misses ?? 0) + 1;
      s.lastByApp[`${host}:${appId}`] = { key, sections, buildMs, at: Date.now() };
    });
    evictShellCache({ env });
    return meta;
  } catch {
    rmSync(stage, { recursive: true, force: true });
    return null;
  }
}

/** Restore a cached shell into a worktree's output directory via APFS CoW / reflink clone. */
export function restoreShell(entry, {
  destArtifact,
  destReceipt = null,
  destModuleReceipt = null,
  destAndroidRecord = null,
  env = process.env,
} = {}) {
  const root = shellCacheRoot(env);
  cloneTree(entry.artifact, destArtifact);
  if (destReceipt && entry.receipt && existsSync(entry.receipt)) {
    mkdirSync(dirname(destReceipt), { recursive: true });
    const receipt = JSON.parse(readFileSync(entry.receipt, 'utf8'));
    receipt.build = { ...(receipt.build ?? {}), shellCache: { key: entry.meta.key, restoredAt: new Date().toISOString() } };
    writeFileSync(destReceipt, JSON.stringify(receipt, null, 2) + '\n');
  }
  if (destModuleReceipt && entry.moduleReceipt && existsSync(entry.moduleReceipt)) {
    mkdirSync(dirname(destModuleReceipt), { recursive: true });
    copyFileSync(entry.moduleReceipt, destModuleReceipt);
  }
  if (destAndroidRecord && entry.androidRecord && existsSync(entry.androidRecord)) {
    mkdirSync(dirname(destAndroidRecord), { recursive: true });
    copyFileSync(entry.androidRecord, destAndroidRecord);
  }
  try {
    const meta = { ...entry.meta, lastUsed: Date.now() };
    writeFileSync(resolve(entry.dir, 'meta.json'), JSON.stringify(meta, null, 2) + '\n');
  } catch {}
  updateStats(root, (s) => {
    s.hits = (s.hits ?? 0) + 1;
    s.savedMs = (s.savedMs ?? 0) + (entry.meta.buildMs || 0);
  });
  return true;
}

/** Run `build` single-flighted by `(host, key)` so concurrent worktrees share one shell build. */
export async function withSingleFlightShell({
  host,
  key,
  label,
  worktree,
  env = process.env,
  build,
  say,
}) {
  return singleFlight(`shell:${host}:${key}`, {
    label: label || `${host} shell ${key.slice(0, 8)}`,
    worktree,
    env,
    say,
    check: () => lookupShell(host, key, { env }),
    build,
  });
}

/** Predict whether the next native build will hit or miss the shell cache (`--plan`). */
export function predictShellBuild({ app, host, target, root, env = process.env, linkMode = 'all', toolchainProbe, run } = {}) {
  const elig = shellCacheEligible(app, { host, production: env.EXACT_UPDATE_TRUST === 'production', linkMode, env });
  if (!elig.eligible) return { hit: false, eligible: false, reason: elig.reason, key: null };
  const fp = computeShellFingerprint({ app, host, target, root, env, toolchainProbe, run });
  const found = lookupShell(host, fp.key, { env });
  if (found) {
    return {
      hit: true,
      eligible: true,
      key: fp.key,
      savedMs: found.meta.buildMs ?? 0,
      bytes: found.meta.bytes ?? 0,
      reason: 'local shell cache hit (plan-only bake ~1-2 s)',
    };
  }
  const stats = readStats(shellCacheRoot(env));
  const prior = stats.lastByApp?.[`${host}:${app.id}`];
  const reasons = explainShellMiss(prior?.sections, fp.sections);
  return {
    hit: false,
    eligible: true,
    key: fp.key,
    reasons,
    reason: `miss: ${reasons.join('; ')}`,
  };
}

/** LRU-evict cached shell entries until total bytes stay under `maxGb` (default EXACT_SHELL_CACHE_MAX_GB or 15 GB). */
export function evictShellCache({ env = process.env, maxGb, dryRun = false } = {}) {
  const root = shellCacheRoot(env);
  if (!existsSync(root)) return { removed: [], freedBytes: 0, totalBytes: 0 };
  const capGb = maxGb ?? (Number(env.EXACT_SHELL_CACHE_MAX_GB) || DEFAULT_MAX_SHELL_GB);
  const limitBytes = Math.max(0, capGb) * 1e9;
  const entries = [];
  for (const host of ['ios', 'macos', 'android']) {
    const hdir = resolve(root, host);
    if (!existsSync(hdir)) continue;
    for (const name of readdirSync(hdir)) {
      if (name.startsWith('.')) continue;
      const dir = resolve(hdir, name);
      let meta = null;
      try { meta = JSON.parse(readFileSync(resolve(dir, 'meta.json'), 'utf8')); } catch {}
      const bytes = meta?.bytes ?? dirBytes(dir);
      const lastUsed = meta?.lastUsed ?? statSync(dir).mtimeMs;
      entries.push({ host, key: name, dir, bytes, lastUsed });
    }
  }
  entries.sort((a, b) => a.lastUsed - b.lastUsed); // oldest first
  let total = entries.reduce((sum, e) => sum + e.bytes, 0);
  const removed = [];
  let freedBytes = 0;
  for (const e of entries) {
    if (total <= limitBytes) break;
    removed.push({ host: e.host, key: e.key, bytes: e.bytes });
    freedBytes += e.bytes;
    total -= e.bytes;
    if (!dryRun) rmSync(e.dir, { recursive: true, force: true });
  }
  return { removed, freedBytes, totalBytes: total };
}

/** Snapshot cache footprint and hit stats (`exact status`). */
export function shellCacheSnapshot({ env = process.env } = {}) {
  const root = shellCacheRoot(env);
  const stats = readStats(root);
  let entries = 0, bytes = 0;
  for (const host of ['ios', 'macos', 'android']) {
    const hdir = resolve(root, host);
    if (!existsSync(hdir)) continue;
    for (const name of readdirSync(hdir)) {
      if (name.startsWith('.')) continue;
      entries++;
      try { bytes += JSON.parse(readFileSync(resolve(hdir, name, 'meta.json'), 'utf8')).bytes ?? 0; }
      catch { bytes += dirBytes(resolve(hdir, name)); }
    }
  }
  const totalRuns = (stats.hits ?? 0) + (stats.misses ?? 0);
  return {
    root,
    entries,
    bytes,
    hits: stats.hits ?? 0,
    misses: stats.misses ?? 0,
    hitRate: totalRuns ? Number(((stats.hits ?? 0) / totalRuns).toFixed(3)) : null,
    savedMs: stats.savedMs ?? 0,
    swiftRoot: swiftCacheRoot(env),
    swiftBytes: existsSync(swiftCacheRoot(env)) ? dirBytes(swiftCacheRoot(env)) : 0,
    gradleRoot: gradleCacheRoot(env),
    gradleBytes: existsSync(gradleCacheRoot(env)) ? dirBytes(gradleCacheRoot(env)) : 0,
  };
}

// ---------------------------------------------------------------- 3C: Android plan staging & Gradle shared cache

/**
 * Push a local EXACT_PLAN and its companion module files (`app.module.json`, `app.hbc`)
 * into a dedicated device directory so Android's painted reader boots TypeScript overrides
 * without rebuilding the APK (matching iOS simulatorPlanPath).
 */
export function stageAndroidPlan(localPlan, remoteBaseDir, run) {
  const planPath = resolve(localPlan);
  const srcDir = dirname(planPath);
  const remoteDir = `${remoteBaseDir}/plan-${process.pid}`;
  const remotePlan = `${remoteDir}/${basename(planPath)}`;
  run(['shell', `mkdir -p '${remoteDir}'`], 'prepare plan directory');
  run(['push', planPath, remotePlan], 'push the plan');
  run(['shell', `chmod 644 '${remotePlan}'`], 'chmod the plan');
  for (const companion of ['app.module.json', 'app.hbc']) {
    const src = resolve(srcDir, companion);
    if (!existsSync(src)) continue;
    const dst = `${remoteDir}/${companion}`;
    run(['push', src, dst], `push ${companion}`);
    run(['shell', `chmod 644 '${dst}'`], `chmod ${companion}`);
  }
  return remotePlan;
}

/** Return Gradle CLI arguments enabling the machine-shared local build cache for dev APK builds. */
export function gradleSharedCacheArgs(development, { env = process.env } = {}) {
  if (!development || !gradleCacheEnabled(env)) return [];
  const dir = gradleCacheRoot(env);
  mkdirSync(dir, { recursive: true });
  const init = resolve(dir, 'exact-build-cache.init.gradle');
  const script = `gradle.settingsEvaluated { settings ->
  settings.buildCache {
    local {
      directory = new File(${JSON.stringify(dir)})
    }
  }
}
`;
  if (!existsSync(init) || readFileSync(init, 'utf8') !== script) {
    const tmp = `${init}.${process.pid}.tmp`;
    writeFileSync(tmp, script);
    renameSync(tmp, init);
  }
  return ['--build-cache', '-I', init];
}

function normalizeSwiftFlags(swiftArgs, swiftBuildRoot) {
  const out = [];
  for (let i = 0; i < swiftArgs.length; i++) {
    const arg = swiftArgs[i];
    if (arg === '-j' || arg === '--jobs' || arg === '--scratch-path') { i++; continue; }
    if (arg === swiftBuildRoot) continue;
    out.push(arg);
  }
  return out;
}

/** Seed ExactKit scratch cache before SwiftPM runs and return a finisher that saves it + the dev shell. */
export function appleBuildCache({ app, host, target, root, swiftBuildRoot, sdk, swiftc, destination, deploymentTarget, swiftArgs, production, distribution, embedOnly, widgets, unsigned, device, tv, ipa, hostFixture, linkMode, startedAt, env = process.env }) {
  const kitKey = !production && !distribution && !embedOnly && !widgets
    ? exactKitKey({ root, sdk, swiftc, destination, deploymentTarget, flags: normalizeSwiftFlags(swiftArgs, swiftBuildRoot) })
    : null;
  if (kitKey) takeSharedExactKit(kitKey, swiftBuildRoot, { env });
  return {
    finish({ bundlePath, receiptPath, moduleReceiptPath }) {
      if (kitKey) keepSharedExactKit(kitKey, swiftBuildRoot, { env });
      if (!production && !distribution && !unsigned && !device && !tv && !ipa && !hostFixture) {
        publishAppleBuildShell({ app, host, target, root, bundlePath, receiptPath, moduleReceiptPath, buildMs: Date.now() - startedAt, production, linkMode, env });
      }
    },
  };
}

/** Publish a freshly built Apple dev .app into the shell cache when eligible (best-effort). */
export function publishAppleBuildShell({
  app,
  host,
  target,
  root,
  bundlePath,
  receiptPath,
  moduleReceiptPath,
  buildMs,
  production = false,
  linkMode = 'all',
  env = process.env,
} = {}) {
  const elig = shellCacheEligible(app, { host, production, linkMode, env });
  if (!elig.eligible) return null;
  try {
    const fp = computeShellFingerprint({ app, host, target, root, env });
    return publishShell({
      host,
      key: fp.key,
      sections: fp.sections,
      appId: app.id,
      target,
      artifactPath: bundlePath,
      receiptPath,
      moduleReceiptPath,
      buildMs,
      env,
    });
  } catch { return null; }
}

/** Publish a freshly built Android dev APK into the shell cache when eligible (best-effort). */
export function publishAndroidBuildShell({
  app,
  target,
  root,
  apkPath,
  moduleReceiptPath,
  androidRecordPath,
  buildMs,
  production = false,
  env = process.env,
} = {}) {
  const elig = shellCacheEligible(app, { host: 'android', production, env });
  if (!elig.eligible) return null;
  try {
    const fp = computeShellFingerprint({ app, host: 'android', target, root, env });
    return publishShell({
      host: 'android',
      key: fp.key,
      sections: fp.sections,
      appId: app.id,
      target,
      artifactPath: apkPath,
      moduleReceiptPath,
      androidRecordPath,
      buildMs,
      env,
    });
  } catch { return null; }
}
