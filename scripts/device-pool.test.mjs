// Owned iOS simulator and Android emulator pool tests: isolation, user-device safety,
// multi-process lease contention, SIGKILL recovery, park/reset/reuse, cap eviction, and reaping.
import { expect, test } from 'bun:test';
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  acquirePooledAndroid,
  acquirePooledIOS,
  deviceCap,
  devicePoolEnabled,
  devicePoolSnapshot,
  isDeviceLeased,
  leaseAndroidEmulator,
  leaseIOSSimulator,
  reapOwnedDevices,
  selectAndroidSystemImage,
  selectIOSRuntimeAndDevice,
  stopWorkspaceDevices,
  withDeviceRegistry,
} from './device-pool.mjs';

const MODULE = fileURLToPath(new URL('./device-pool.mjs', import.meta.url));
const makeDir = (prefix) => mkdtempSync(resolve(tmpdir(), prefix));

/** Stateful in-memory simctl harness simulating user simulators + owned simulators. */
function fakeSimctl({
  runtimes = [
    {
      identifier: 'com.apple.CoreSimulator.SimRuntime.iOS-27-2',
      name: 'iOS 27.2',
      isAvailable: true,
      supportedDeviceTypes: [
        { identifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro', name: 'iPhone 18 Pro', productFamily: 'iPhone' },
        { identifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro', name: 'iPhone 17 Pro', productFamily: 'iPhone' },
      ],
    },
    {
      identifier: 'com.apple.CoreSimulator.SimRuntime.iOS-27-2-iPhone19-4',
      name: 'iOS 27.2',
      isAvailable: true,
      supportedDeviceTypes: [
        { identifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-Duo', name: 'iPhone Duo', productFamily: 'iPhone' },
      ],
    },
  ],
  initialDevices = [],
} = {}) {
  let seq = 1;
  const devices = new Map(initialDevices.map((d) => [d.udid, { ...d }]));
  const calls = [];
  const run = (cmd, args) => {
    calls.push([cmd, ...args]);
    if (cmd !== 'xcrun' || args[0] !== 'simctl') return { status: 1, stderr: `unexpected ${cmd}` };
    const sub = args[1];
    if (sub === 'list' && args[2] === 'runtimes') return { status: 0, stdout: JSON.stringify({ runtimes }) };
    if (sub === 'list' && args[2] === 'devices') {
      const grouped = {};
      for (const d of devices.values()) (grouped[d.runtime] ??= []).push({
        udid: d.udid, name: d.name, state: d.state, deviceTypeIdentifier: d.deviceTypeIdentifier,
      });
      return { status: 0, stdout: JSON.stringify({ devices: grouped }) };
    }
    if (sub === 'create') {
      const [, , name, deviceTypeIdentifier, runtime] = args;
      const udid = `OWNED-${seq++}`;
      devices.set(udid, { udid, name, state: 'Shutdown', runtime, deviceTypeIdentifier, apps: ['com.other.stale', 'com.apple.mobilesafari'] });
      return { status: 0, stdout: `${udid}\n` };
    }
    if (sub === 'shutdown') {
      const d = devices.get(args[2]);
      if (d) d.state = 'Shutdown';
      return { status: 0, stdout: '' };
    }
    if (sub === 'delete') {
      devices.delete(args[2]);
      return { status: 0, stdout: '' };
    }
    if (sub === 'erase') return { status: 0, stdout: '' };
    if (sub === 'listapps') {
      const d = devices.get(args[2]);
      const body = (d?.apps ?? []).map((id) => `"${id}" = { ApplicationType = ${id.startsWith('com.apple.') ? 'System' : 'User'}; };`).join('\n');
      return { status: 0, stdout: `{\n${body}\n}` };
    }
    if (sub === 'uninstall') {
      const d = devices.get(args[2]);
      if (d) d.apps = (d.apps ?? []).filter((a) => a !== args[3]);
      return { status: 0, stdout: '' };
    }
    if (sub === 'privacy' || sub === 'keychain') return { status: 0, stdout: '' };
    return { status: 0, stdout: '' };
  };
  return { run, devices, calls };
}

test('selectIOSRuntimeAndDevice picks newest compatible iPhone Pro runtime and skips Duo-only runtime', () => {
  const sim = fakeSimctl();
  const picked = selectIOSRuntimeAndDevice({ run: sim.run });
  expect(picked).toEqual({
    runtime: 'com.apple.CoreSimulator.SimRuntime.iOS-27-2',
    deviceType: 'com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro',
    typeName: 'iPhone 18 Pro',
  });
});

test('deviceCap scales with RAM and respects overrides; devicePoolEnabled handles interactive vs env', () => {
  expect(deviceCap('ios', { env: {}, totalMem: 16 * 1024 ** 3 })).toBe(1);
  expect(deviceCap('ios', { env: {}, totalMem: 32 * 1024 ** 3 })).toBe(3);
  expect(deviceCap('ios', { env: {}, totalMem: 64 * 1024 ** 3 })).toBe(4);
  expect(deviceCap('ios', { env: { EXACT_SIM_CAP: '2' } })).toBe(2);
  expect(deviceCap('android', { env: { EXACT_ANDROID_CAP: '3' } })).toBe(3);
  expect(devicePoolEnabled({ EXACT_DEVICE_POOL: '0' }, { interactive: false })).toBe(false);
  expect(devicePoolEnabled({ EXACT_DEVICE_POOL: '1' }, { interactive: true })).toBe(true);
  expect(devicePoolEnabled({}, { interactive: false })).toBe(true);
  expect(devicePoolEnabled({}, { interactive: true })).toBe(false);
});

test('parallel worktrees lease distinct owned iOS simulators without touching user-created simulators', () => {
  const root = makeDir('exact-devpool-ios-');
  const wt1 = resolve(root, 'wt1'), wt2 = resolve(root, 'wt2');
  mkdirSync(wt1, { recursive: true });
  mkdirSync(wt2, { recursive: true });
  const env = { EXACT_DEVICES_DIR: resolve(root, 'devices') };
  const sim = fakeSimctl({
    initialDevices: [
      { udid: 'USER-1', name: 'My Personal iPhone', state: 'Booted', runtime: 'com.apple.CoreSimulator.SimRuntime.iOS-27-2', deviceTypeIdentifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro' },
      { udid: 'USER-2', name: 'Work iPad', state: 'Booted', runtime: 'com.apple.CoreSimulator.SimRuntime.iOS-27-2', deviceTypeIdentifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro' },
    ],
  });
  try {
    const l1 = leaseIOSSimulator({ worktree: wt1, appId: 'com.example.app', cap: 3, env, run: sim.run });
    const l2 = leaseIOSSimulator({ worktree: wt2, appId: 'com.example.app', cap: 3, env, run: sim.run });
    expect(l1.owned && l2.owned).toBe(true);
    expect(l1.created && l2.created).toBe(true);
    expect(l1.dev.udid).not.toBe(l2.dev.udid);
    expect(['USER-1', 'USER-2']).not.toContain(l1.dev.udid);
    expect(['USER-1', 'USER-2']).not.toContain(l2.dev.udid);
    expect(isDeviceLeased('ios', l1.dev.udid, { env })).toBe(true);
    expect(isDeviceLeased('ios', l2.dev.udid, { env })).toBe(true);

    // Same worktree reuses its warm owned simulator after releasing.
    const udid1 = l1.dev.udid;
    l1.release();
    expect(isDeviceLeased('ios', udid1, { env })).toBe(false);
    const l1Again = leaseIOSSimulator({ worktree: wt1, appId: 'com.example.app', cap: 3, env, run: sim.run });
    expect(l1Again.dev.udid).toBe(udid1);
    expect(l1Again.created).toBe(false);
    expect(l1Again.reused).toBe(true);
    l1Again.release();
    l2.release();

    // Verify zero mutating simctl commands ever targeted USER-1 or USER-2.
    const mutated = sim.calls.filter(([, , sub, target]) => ['shutdown', 'delete', 'erase', 'uninstall', 'privacy', 'keychain'].includes(sub) && ['USER-1', 'USER-2'].includes(target));
    expect(mutated).toEqual([]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('parked booted owned simulator is cleaned (non-matching apps, privacy, keychain) before reuse by another worktree', () => {
  const root = makeDir('exact-devpool-park-');
  const wt1 = resolve(root, 'wt1'), wt2 = resolve(root, 'wt2');
  mkdirSync(wt1, { recursive: true });
  mkdirSync(wt2, { recursive: true });
  const env = { EXACT_DEVICES_DIR: resolve(root, 'devices') };
  const sim = fakeSimctl();
  try {
    const l1 = leaseIOSSimulator({ worktree: wt1, appId: 'com.example.one', cap: 2, env, run: sim.run });
    const udid = l1.dev.udid;
    // Simulate booted state + user stop -> park.
    sim.devices.get(udid).state = 'Booted';
    l1.release();
    const stopped = stopWorkspaceDevices(wt1, { env, run: sim.run });
    expect(stopped).toEqual([{ platform: 'ios', id: udid, name: l1.dev.name }]);
    // Simulate booted parked simulator to exercise uninstall/privacy/keychain reset path.
    sim.devices.get(udid).state = 'Booted';
    const l2 = leaseIOSSimulator({ worktree: wt2, appId: 'com.example.two', cap: 2, env, run: sim.run });
    expect(l2.dev.udid).toBe(udid);
    expect(l2.reused).toBe(true);
    expect(sim.calls.some((c) => c[2] === 'uninstall' && c[3] === udid && c[4] === 'com.other.stale')).toBe(true);
    expect(sim.calls.some((c) => c[2] === 'uninstall' && c[4] === 'com.apple.mobilesafari')).toBe(false);
    expect(sim.calls.some((c) => c[2] === 'privacy' && c[3] === udid)).toBe(true);
    expect(sim.calls.some((c) => c[2] === 'keychain' && c[3] === udid)).toBe(true);
    l2.release();
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('reapOwnedDevices deletes orphaned worktree simulators, shuts down idle ones, enforces parked cap, and spares leased ones', () => {
  const root = makeDir('exact-devpool-reap-');
  const wtLive = resolve(root, 'live'), wtOrphan = resolve(root, 'orphan'), wtIdle = resolve(root, 'idle');
  mkdirSync(wtLive, { recursive: true });
  mkdirSync(wtOrphan, { recursive: true });
  mkdirSync(wtIdle, { recursive: true });
  const env = { EXACT_DEVICES_DIR: resolve(root, 'devices'), EXACT_PARKED_MAX: '1' };
  const sim = fakeSimctl();
  try {
    const lLive = leaseIOSSimulator({ worktree: wtLive, appId: 'a', cap: 4, env, run: sim.run });
    const lOrphan = leaseIOSSimulator({ worktree: wtOrphan, appId: 'b', cap: 4, env, run: sim.run });
    const lIdle = leaseIOSSimulator({ worktree: wtIdle, appId: 'c', cap: 4, env, run: sim.run });
    for (const u of [lLive.dev.udid, lOrphan.dev.udid, lIdle.dev.udid]) sim.devices.get(u).state = 'Booted';
    lOrphan.release();
    lIdle.release();
    // Delete orphan worktree from disk; age idle simulator by 90 minutes.
    rmSync(wtOrphan, { recursive: true, force: true });
    const now = Date.now();
    withDeviceRegistry((reg, save) => {
      reg.ios[lIdle.dev.udid].lastUsed = now - 90 * 60_000;
      save();
    }, { env });

    // Dry run reports without mutating.
    const dry = reapOwnedDevices({ idleMinutes: 60, dormantHours: 24, dryRun: true, now, env, run: sim.run });
    expect(dry.deleted.map((d) => [d.id, d.why])).toEqual([[lOrphan.dev.udid, 'orphaned-worktree']]);
    expect(dry.shutdown.map((d) => [d.id, d.why])).toEqual([[lIdle.dev.udid, 'idle']]);
    expect(dry.kept.map((d) => [d.id, d.why])).toEqual([[lLive.dev.udid, 'leased']]);
    expect(sim.devices.has(lOrphan.dev.udid)).toBe(true);

    // Real reap deletes orphan, shuts down idle, leaves live leased untouched.
    const real = reapOwnedDevices({ idleMinutes: 60, dormantHours: 24, dryRun: false, now, env, run: sim.run });
    expect(real.deleted.length).toBe(1);
    expect(real.shutdown.length).toBe(1);
    expect(sim.devices.has(lOrphan.dev.udid)).toBe(false);
    expect(sim.devices.get(lIdle.dev.udid).state).toBe('Shutdown');
    expect(sim.devices.get(lLive.dev.udid).state).toBe('Booted');
    lLive.release();
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('SIGKILLing a child holding a simulator lease immediately releases the lease for another process', async () => {
  const root = makeDir('exact-devpool-sigkill-');
  const devDir = resolve(root, 'devices');
  const wt1 = resolve(root, 'wt1'), wt2 = resolve(root, 'wt2');
  const ready = resolve(root, 'ready');
  mkdirSync(wt1, { recursive: true });
  mkdirSync(wt2, { recursive: true });
  const env = { EXACT_DEVICES_DIR: devDir };
  const sim = fakeSimctl();
  try {
    // Seed 1 owned simulator via parent so child + parent share fakeSimctl's UDID.
    const init = leaseIOSSimulator({ worktree: wt1, appId: 'a', cap: 1, env, run: sim.run });
    const udid = init.dev.udid;
    init.release();

    // Child acquires OS lease lock directly via leaseIOSSimulator with a matching fake simctl and hangs.
    const child = spawn(process.execPath, ['-e', `
      import { writeFileSync } from 'node:fs';
      import { leaseIOSSimulator } from ${JSON.stringify(MODULE)};
      const devices = { 'com.apple.CoreSimulator.SimRuntime.iOS-27-2': [{ udid: ${JSON.stringify(udid)}, name: 'Exact wt1', state: 'Shutdown', deviceTypeIdentifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro' }] };
      const runtimes = [{ identifier: 'com.apple.CoreSimulator.SimRuntime.iOS-27-2', name: 'iOS 27.2', isAvailable: true, supportedDeviceTypes: [{ identifier: 'com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro', name: 'iPhone 18 Pro', productFamily: 'iPhone' }] }];
      const run = (_c, a) => ({ status: 0, stdout: JSON.stringify(a[2] === 'runtimes' ? { runtimes } : { devices }) });
      leaseIOSSimulator({ worktree: ${JSON.stringify(wt1)}, cap: 1, run });
      writeFileSync(${JSON.stringify(ready)}, '1');
      setInterval(() => {}, 10_000);
    `], { env: { ...process.env, EXACT_DEVICES_DIR: devDir }, stdio: ['ignore', 'pipe', 'pipe'] });
    for (let i = 0; i < 200 && !existsSync(ready); i++) await new Promise((r) => setTimeout(r, 20));
    expect(existsSync(ready)).toBe(true);
    expect(isDeviceLeased('ios', udid, { env })).toBe(true);

    // At cap=1 with only device leased, another worktree times out cleanly.
    expect(() => leaseIOSSimulator({ worktree: wt2, cap: 1, waitMs: 120, env, run: sim.run, say: () => {} }))
      .toThrow(/timed out waiting for an owned iOS simulator/);

    // SIGKILL child -> kernel frees flock -> wt2 claims the simulator immediately.
    const exited = new Promise((done) => child.once('close', done));
    child.kill('SIGKILL');
    await exited;
    expect(isDeviceLeased('ios', udid, { env })).toBe(false);
    const l2 = leaseIOSSimulator({ worktree: wt2, cap: 1, waitMs: 200, env, run: sim.run });
    expect(l2.dev.udid).toBe(udid);
    expect(l2.reused).toBe(true);
    l2.release();
  } finally { rmSync(root, { recursive: true, force: true }); }
}, 15_000);

test('Android pool discovers newest arch-matched system image, allocates even ports, respects single ready device unless forced', () => {
  const root = makeDir('exact-devpool-android-');
  const sdk = resolve(root, 'sdk');
  const abi = process.arch === 'arm64' ? 'arm64-v8a' : 'x86_64';
  mkdirSync(resolve(sdk, 'system-images/android-35/default', abi), { recursive: true });
  writeFileSync(resolve(sdk, 'system-images/android-35/default', abi, 'source.properties'), 'Pkg.Revision=1\n');
  mkdirSync(resolve(sdk, 'system-images/android-36/google_apis', abi), { recursive: true });
  writeFileSync(resolve(sdk, 'system-images/android-36/google_apis', abi, 'source.properties'), 'Pkg.Revision=2\n');

  const env = { ANDROID_HOME: sdk, EXACT_DEVICES_DIR: resolve(root, 'devices'), EXACT_SLOTS_DIR: resolve(root, 'slots') };
  const img = selectAndroidSystemImage({ env });
  expect(img).toMatchObject({ api: 36, tag: 'google_apis', abi, packageId: `system-images;android-36;google_apis;${abi}` });

  const booted = new Set();
  const createdAvds = [];
  const run = (cmd, args) => {
    if (cmd.endsWith('adb')) {
      if (args[0] === 'devices') return { status: 0, stdout: 'List of devices attached\n' + [...booted].map((s) => `${s}\tdevice`).join('\n') + '\n' };
      if (args[0] === '-s' && args[3] === 'getprop') return { status: 0, stdout: '1\n' };
      if (args[0] === '-s' && args[2] === 'emu' && args[3] === 'kill') { booted.delete(args[1]); return { status: 0, stdout: '' }; }
    }
    if (cmd.endsWith('avdmanager') && args[0] === 'create') { createdAvds.push(args); return { status: 0, stdout: '' }; }
    return { status: 0, stdout: '' };
  };
  const spawnEmulator = (_cmd, args) => {
    const port = args[args.indexOf('-port') + 1];
    booted.add(`emulator-${port}`);
    return { pid: 999999, unref() {} };
  };

  try {
    // Single physical device ready with default env -> pool stands aside.
    booted.add('PIXEL-USB-1');
    expect(leaseAndroidEmulator({ worktree: resolve(root, 'wt0'), env, run, spawnEmulator })).toBeNull();

    // Strict pool mode (EXACT_DEVICE_POOL=1) creates distinct owned emulators on 5554 and 5556.
    const strictEnv = { ...env, EXACT_DEVICE_POOL: '1' };
    const wt1 = resolve(root, 'wt1'), wt2 = resolve(root, 'wt2');
    mkdirSync(wt1, { recursive: true });
    mkdirSync(wt2, { recursive: true });
    const a1 = leaseAndroidEmulator({ worktree: wt1, appId: 'com.example.a', cap: 2, env: strictEnv, run, spawnEmulator });
    const a2 = leaseAndroidEmulator({ worktree: wt2, appId: 'com.example.a', cap: 2, env: strictEnv, run, spawnEmulator });
    expect(a1.serial).toBe('emulator-5554');
    expect(a2.serial).toBe('emulator-5556');
    expect(createdAvds.length).toBe(2);
    const snap = devicePoolSnapshot({ env: strictEnv, run });
    expect(snap.android.length).toBe(2);
    expect(snap.android.every((e) => e.leased)).toBe(true);
    a1.release();
    a2.release();
    const stopped = stopWorkspaceDevices(wt1, { env: strictEnv, run });
    expect(stopped).toEqual([{ platform: 'android', id: 'emulator-5554', name: a1.avd }]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('acquirePooledIOS pins EXACT_SIM and restores environment on release; explicit pick or EXACT_SIM bypasses pool', () => {
  const root = makeDir('exact-devpool-env-');
  const wt = resolve(root, 'wt');
  mkdirSync(wt, { recursive: true });
  const env = { EXACT_DEVICES_DIR: resolve(root, 'devices') };
  const sim = fakeSimctl();
  try {
    expect(acquirePooledIOS({ pick: 'USER-1', worktree: wt, env, run: sim.run })).toBeNull();
    expect(acquirePooledIOS({ worktree: wt, env: { ...env, EXACT_SIM: 'USER-1' }, run: sim.run })).toBeNull();
    const lease = acquirePooledIOS({ worktree: wt, appId: 'com.example.app', env, run: sim.run });
    expect(lease.owned).toBe(true);
    expect(env.EXACT_SIM).toBe(lease.dev.udid);
    expect(env.EXACT_SHOW_SIMULATOR).toBe('0');
    lease.release();
    expect(env.EXACT_SIM).toBeUndefined();
    expect(env.EXACT_SHOW_SIMULATOR).toBeUndefined();
    expect(acquirePooledAndroid({ worktree: wt, env: { ...env, ANDROID_SERIAL: 'SERIAL-1' } })).toBeNull();
  } finally { rmSync(root, { recursive: true, force: true }); }
});
