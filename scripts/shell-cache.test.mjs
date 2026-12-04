// Cross-worktree native shell cache, shared Swift arms/ExactKit cache, Android plan staging, and Gradle cache tests.
import { expect, test } from 'bun:test';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import {
  computeShellFingerprint,
  evictShellCache,
  exactKitKey,
  explainShellMiss,
  gradleSharedCacheArgs,
  keepSharedArm,
  keepSharedExactKit,
  lookupShell,
  predictShellBuild,
  publishShell,
  restoreShell,
  shellCacheEligible,
  shellCacheSnapshot,
  stageAndroidPlan,
  takeSharedArm,
  takeSharedExactKit,
  withSingleFlightShell,
} from './shell-cache.mjs';

const makeDir = (prefix) => mkdtempSync(resolve(tmpdir(), prefix));

function fakeAppAndCheckout(base) {
  const root = resolve(base, 'exact2');
  const appDir = resolve(base, 'app');
  mkdirSync(resolve(root, 'kernel'), { recursive: true });
  mkdirSync(resolve(root, 'host/apple/Sources/ExactKit'), { recursive: true });
  mkdirSync(resolve(root, 'host/android'), { recursive: true });
  writeFileSync(resolve(root, 'Cargo.toml'), '[workspace]\n');
  writeFileSync(resolve(root, 'Cargo.lock'), 'version = 4\n');
  writeFileSync(resolve(root, 'kernel/lib.rs'), '// kernel\n');
  writeFileSync(resolve(root, 'host/apple/Package.swift'), '// pkg\n');
  writeFileSync(resolve(root, 'host/apple/Sources/ExactKit/Main.swift'), '// kit\n');
  writeFileSync(resolve(root, 'host/android/build.gradle.kts'), '// android\n');

  mkdirSync(resolve(appDir, 'assets'), { recursive: true });
  writeFileSync(resolve(appDir, 'assets/logo.png'), 'png-v1');
  writeFileSync(resolve(appDir, 'app.contract'), 'component App\n  view\n    text "v1"\n');
  writeFileSync(resolve(appDir, 'app.ts'), 'export const data = 1;\n');
  const manifest = { app: { id: 'com.example.demo', name: 'Demo' }, host: { ios: { minimumOS: '18.0' } } };
  writeFileSync(resolve(appDir, 'app.json'), JSON.stringify(manifest));
  return { root, app: { dir: appDir, id: 'com.example.demo', name: 'demo', manifest } };
}

const stubToolchain = (sdk = '27.2') => () => ({ rustc: 'rustc 1.90.0', sdk, swiftc: 'Swift 6.4' });

test('shellCacheEligible enforces trust, rust data crate, widgets, game, and link mode guards', () => {
  const base = makeDir('exact-shell-elig-');
  try {
    const { app } = fakeAppAndCheckout(base);
    expect(shellCacheEligible(app, { host: 'ios' })).toEqual({ eligible: true, reason: null });
    expect(shellCacheEligible(app, { host: 'ios', production: true }).eligible).toBe(false);
    expect(shellCacheEligible(app, { host: 'ios', env: { EXACT_UPDATE_TRUST: 'production' } }).eligible).toBe(false);
    expect(shellCacheEligible(app, { host: 'ios', env: { EXACT_SHELL_CACHE: '0' } }).eligible).toBe(false);
    expect(shellCacheEligible(app, { host: 'ios', linkMode: 'plan' }).eligible).toBe(false);
    expect(shellCacheEligible({ ...app, manifest: { ...app.manifest, widgets: [{ name: 'w' }] } }, { host: 'ios' }).eligible).toBe(false);
    expect(shellCacheEligible({ ...app, manifest: { ...app.manifest, game: {} } }, { host: 'ios' }).eligible).toBe(false);
    mkdirSync(resolve(app.dir, 'rust'), { recursive: true });
    writeFileSync(resolve(app.dir, 'rust/Cargo.toml'), '[package]\nname="x"\n');
    expect(shellCacheEligible(app, { host: 'ios' }).eligible).toBe(false);
  } finally { rmSync(base, { recursive: true, force: true }); }
});

test('computeShellFingerprint is invariant to .contract and app.ts edits, but invalidates on native changes with clear miss reasons', () => {
  const base = makeDir('exact-shell-fp-');
  try {
    const { root, app } = fakeAppAndCheckout(base);
    const noGit = () => ({ status: 1, stdout: '' });
    const fp1 = computeShellFingerprint({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, toolchainProbe: stubToolchain('27.2'), run: noGit });

    // Editing .contract, app.ts, and tests must NOT change the shell fingerprint.
    writeFileSync(resolve(app.dir, 'app.contract'), 'component App\n  view\n    text "v2 completely rewritten"\n');
    writeFileSync(resolve(app.dir, 'app.ts'), 'export const data = 999;\n');
    writeFileSync(resolve(app.dir, 'app.test.contract'), 'test "t"\n');
    const fpPlanEdit = computeShellFingerprint({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, toolchainProbe: stubToolchain('27.2'), run: noGit });
    expect(fpPlanEdit.key).toBe(fp1.key);

    // Editing an asset invalidates app_native_files.
    writeFileSync(resolve(app.dir, 'assets/logo.png'), 'png-v2');
    const fpAsset = computeShellFingerprint({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, toolchainProbe: stubToolchain('27.2'), run: noGit });
    expect(fpAsset.key).not.toBe(fp1.key);
    expect(explainShellMiss(fp1.sections, fpAsset.sections)).toEqual(['app native modules, assets, or locks changed']);

    // Editing app.json native config invalidates app_manifest.
    const appChangedManifest = { ...app, manifest: { ...app.manifest, host: { ios: { minimumOS: '26.0' } } } };
    const fpManifest = computeShellFingerprint({ app: appChangedManifest, host: 'ios', target: 'aarch64-apple-ios-sim', root, toolchainProbe: stubToolchain('27.2'), run: noGit });
    expect(explainShellMiss(fpAsset.sections, fpManifest.sections)).toEqual(['app.json native configuration changed']);

    // Editing exact2 host/apple invalidates exact_native.
    writeFileSync(resolve(root, 'host/apple/Sources/ExactKit/Main.swift'), '// kit v2\n');
    const fpHost = computeShellFingerprint({ app: appChangedManifest, host: 'ios', target: 'aarch64-apple-ios-sim', root, toolchainProbe: stubToolchain('27.2'), run: noGit });
    expect(explainShellMiss(fpManifest.sections, fpHost.sections)).toEqual(['Exact native host/runtime sources changed']);

    // Changing SDK invalidates toolchain.
    const fpSdk = computeShellFingerprint({ app: appChangedManifest, host: 'ios', target: 'aarch64-apple-ios-sim', root, toolchainProbe: stubToolchain('28.0'), run: noGit });
    expect(explainShellMiss(fpHost.sections, fpSdk.sections)).toEqual(['compiler or SDK toolchain changed']);
  } finally { rmSync(base, { recursive: true, force: true }); }
});

test('publishShell, restoreShell, predictShellBuild, LRU eviction, and singleFlight work across worktrees', async () => {
  const base = makeDir('exact-shell-flow-');
  const cacheDir = resolve(base, 'shells');
  const slotsDir = resolve(base, 'slots');
  const env = { EXACT_SHELL_CACHE_DIR: cacheDir, EXACT_SLOTS_DIR: slotsDir };
  const noGit = () => ({ status: 1, stdout: '' });
  try {
    const { root, app } = fakeAppAndCheckout(base);
    // Initial prediction: miss (no prior shell).
    const p0 = predictShellBuild({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, env, toolchainProbe: stubToolchain(), run: noGit });
    expect(p0.hit).toBe(false);
    expect(p0.eligible).toBe(true);
    expect(p0.reason).toContain('no prior cached shell');

    // Simulate Worktree 1 building an .app + receipt + app.module.json and publishing.
    const builtApp = resolve(base, 'wt1/Demo.app');
    mkdirSync(builtApp, { recursive: true });
    writeFileSync(resolve(builtApp, 'Demo'), 'macho-binary-bytes');
    const receiptPath = resolve(base, 'wt1/receipt.json');
    writeFileSync(receiptPath, JSON.stringify({ target: 'aarch64-apple-ios-sim', build: { trust: 'development' } }));
    const modPath = resolve(base, 'wt1/app.module.json');
    writeFileSync(modPath, JSON.stringify({ appId: 'com.example.demo', grants: '', abi: 19, surfaces: {}, bytecodeVersion: 96 }));

    const fp = computeShellFingerprint({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, env, toolchainProbe: stubToolchain(), run: noGit });
    const meta = publishShell({
      host: 'ios',
      key: fp.key,
      sections: fp.sections,
      appId: app.id,
      target: 'aarch64-apple-ios-sim',
      artifactPath: builtApp,
      receiptPath,
      moduleReceiptPath: modPath,
      buildMs: 42_000,
      env,
    });
    expect(meta.key).toBe(fp.key);
    expect(meta.bytes).toBeGreaterThan(0);

    // Production trust never sees or writes the cache.
    expect(lookupShell('ios', fp.key, { env: { ...env, EXACT_UPDATE_TRUST: 'production' } })).toBeNull();

    // Prediction in Worktree 2 (same native inputs, edited .contract): HIT!
    writeFileSync(resolve(app.dir, 'app.contract'), 'component App\n  view\n    text "wt2"\n');
    const p1 = predictShellBuild({ app, host: 'ios', target: 'aarch64-apple-ios-sim', root, env, toolchainProbe: stubToolchain(), run: noGit });
    expect(p1.hit).toBe(true);
    expect(p1.savedMs).toBe(42_000);

    // Single-flight hit + restore into Worktree 2.
    const sf = await withSingleFlightShell({
      host: 'ios',
      key: fp.key,
      worktree: app.dir,
      env,
      build: () => { throw new Error('must not build on cache hit'); },
    });
    expect(sf.hit).toBe(true);
    const destApp = resolve(base, 'wt2/Demo.app');
    const destReceipt = resolve(base, 'wt2/receipt.json');
    const destMod = resolve(base, 'wt2/shell-module.json');
    restoreShell(sf.value, { destArtifact: destApp, destReceipt, destModuleReceipt: destMod, env });
    expect(readFileSync(resolve(destApp, 'Demo'), 'utf8')).toBe('macho-binary-bytes');
    expect(JSON.parse(readFileSync(destReceipt, 'utf8')).build.shellCache.key).toBe(fp.key);
    expect(JSON.parse(readFileSync(destMod, 'utf8')).appId).toBe('com.example.demo');

    // Stats & snapshot reflect 1 miss + 1 hit = 50% hit rate.
    const snap = shellCacheSnapshot({ env });
    expect(snap.entries).toBe(1);
    expect(snap.hits).toBe(1);
    expect(snap.misses).toBe(1);
    expect(snap.hitRate).toBe(0.5);
    expect(snap.savedMs).toBe(42_000);

    // Eviction with maxGb=0 removes all entries cleanly.
    const dryEvict = evictShellCache({ env, maxGb: 0, dryRun: true });
    expect(dryEvict.removed.length).toBe(1);
    expect(lookupShell('ios', fp.key, { env })).not.toBeNull();
    const realEvict = evictShellCache({ env, maxGb: 0, dryRun: false });
    expect(realEvict.removed.length).toBe(1);
    expect(lookupShell('ios', fp.key, { env })).toBeNull();
  } finally { rmSync(base, { recursive: true, force: true }); }
});

test('shared Swift host arms and ExactKit scratch cache reuse across worktrees and skip production trust', () => {
  const base = makeDir('exact-swift-cache-');
  const env = { EXACT_APPLE_SWIFT_CACHE_DIR: resolve(base, 'apple-swift') };
  try {
    const { root } = fakeAppAndCheckout(base);
    const armSrc = resolve(base, 'libexact_web.dylib');
    const armDest = resolve(base, 'wt2/libexact_web.dylib');
    writeFileSync(armSrc, 'arm-dylib-bytes');
    expect(takeSharedArm('0123456789abcdef', 'libexact_web.dylib', armDest, { env })).toBe(false);
    expect(keepSharedArm('0123456789abcdef', 'libexact_web.dylib', armSrc, { env })).toBe(true);
    expect(takeSharedArm('0123456789abcdef', 'libexact_web.dylib', armDest, { env: { ...env, EXACT_UPDATE_TRUST: 'production' } })).toBe(false);
    expect(takeSharedArm('0123456789abcdef', 'libexact_web.dylib', armDest, { env })).toBe(true);
    expect(readFileSync(armDest, 'utf8')).toBe('arm-dylib-bytes');

    // ExactKit scratch cache omits volatile ModuleCache.noindex and .lock on keep.
    const k1 = exactKitKey({ root, sdk: '27.2', swiftc: '6.4', destination: 'ios-simulator', deploymentTarget: '18.0' });
    const scratch1 = resolve(base, 'wt1/apple-swift');
    mkdirSync(resolve(scratch1, 'arm64-apple-ios/debug'), { recursive: true });
    mkdirSync(resolve(scratch1, 'ModuleCache.noindex'), { recursive: true });
    writeFileSync(resolve(scratch1, 'arm64-apple-ios/debug/ExactKit.o'), 'obj-bytes');
    writeFileSync(resolve(scratch1, 'ModuleCache.noindex/stale.pcm'), 'drop-me');
    writeFileSync(resolve(scratch1, '.lock'), 'drop-lock');
    expect(keepSharedExactKit(k1, scratch1, { env })).toBe(true);

    const scratch2 = resolve(base, 'wt2/apple-swift');
    expect(takeSharedExactKit(k1, scratch2, { env })).toBe(true);
    expect(readFileSync(resolve(scratch2, 'arm64-apple-ios/debug/ExactKit.o'), 'utf8')).toBe('obj-bytes');
    expect(existsSync(resolve(scratch2, 'ModuleCache.noindex'))).toBe(false);
    expect(existsSync(resolve(scratch2, '.lock'))).toBe(false);
    // Changing ExactKit source changes the key.
    writeFileSync(resolve(root, 'host/apple/Sources/ExactKit/Main.swift'), '// modified\n');
    const k2 = exactKitKey({ root, sdk: '27.2', swiftc: '6.4', destination: 'ios-simulator', deploymentTarget: '18.0' });
    expect(k2).not.toBe(k1);
  } finally { rmSync(base, { recursive: true, force: true }); }
});

test('stageAndroidPlan pushes app.plan alongside app.module.json and app.hbc; gradleSharedCacheArgs configures dev cache only', () => {
  const base = makeDir('exact-android-plan-');
  const planDir = resolve(base, 'plan');
  mkdirSync(planDir, { recursive: true });
  writeFileSync(resolve(planDir, 'app.plan'), 'plan');
  writeFileSync(resolve(planDir, 'app.module.json'), '{"appId":"com.demo"}');
  writeFileSync(resolve(planDir, 'app.hbc'), 'hbc');
  const calls = [];
  const run = (args) => { calls.push(args); };
  try {
    const remote = stageAndroidPlan(resolve(planDir, 'app.plan'), '/data/local/tmp/exact/com.demo', run);
    expect(remote).toMatch(/^\/data\/local\/tmp\/exact\/com\.demo\/plan-\d+\/app\.plan$/);
    const pushed = calls.filter((a) => a[0] === 'push').map((a) => a[2]);
    expect(pushed.length).toBe(3);
    expect(pushed.some((p) => p.endsWith('/app.plan'))).toBe(true);
    expect(pushed.some((p) => p.endsWith('/app.module.json'))).toBe(true);
    expect(pushed.some((p) => p.endsWith('/app.hbc'))).toBe(true);

    const gradleEnv = { EXACT_GRADLE_CACHE_DIR: resolve(base, 'gradle-cache') };
    const devArgs = gradleSharedCacheArgs(true, { env: gradleEnv });
    expect(devArgs[0]).toBe('--build-cache');
    expect(devArgs[1]).toBe('-I');
    expect(readFileSync(devArgs[2], 'utf8')).toContain(resolve(base, 'gradle-cache'));
    expect(gradleSharedCacheArgs(false, { env: gradleEnv })).toEqual([]);
    expect(gradleSharedCacheArgs(true, { env: { ...gradleEnv, EXACT_UPDATE_TRUST: 'production' } })).toEqual([]);
    expect(gradleSharedCacheArgs(true, { env: { ...gradleEnv, EXACT_GRADLE_CACHE: '0' } })).toEqual([]);
  } finally { rmSync(base, { recursive: true, force: true }); }
});
