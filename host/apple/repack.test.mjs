import { expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { bindingChanges, copyBakedEntryTrees, copyMatchingSymbols, designCompatibilityRefusal, missingLoadedFrameworks, packagedKinds, purposeOf, rebuiltAssetFiles, repack, repackedBuild, unrebuiltEntry, verifyBakedBytecode, versionsOf } from './repack.mjs';
import { frameworkInfo, plistFile } from './assets.mjs';
import { EXTENSION_KINDS } from './extensions.mjs';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { nativeExtras, repackBase, repackFrameworkInputs, reservedPlan } from './native-extras.mjs';
import { xcframeworkSliceDigest } from '../../scripts/package-libraries.mjs';
import { widgetsDigest } from './widgets.mjs';

test.skipIf(process.platform !== 'darwin')('production archives repack Live Activities and prebuilt frameworks across app IDs', async () => {
  const { spawnSync } = await import('node:child_process');
  const { copyFileSync } = await import('node:fs');
  const { createApp } = await import('../../game/new.mjs');
  const { ensureShells } = await import('../../scripts/app-shells.mjs');
  const { readLinkedSections } = await import('./sections.mjs');
  const root = resolve(import.meta.dir, '../..');
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-production-'));
  try {
    const app = resolve(dir, 'activity-repack');
    createApp(app, { with: ['ios'] });
    const manifestPath = resolve(app, 'app.json');
    const manifest = JSON.parse(readFileSync(manifestPath));
    const fixture = resolve(root, 'apps/activity-fixture');
    manifest.live_activities = JSON.parse(readFileSync(resolve(fixture, 'app.json'))).live_activities;
    const { privateKey, publicKey } = generateKeyPairSync('ed25519');
    const key = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32).toString('base64');
    manifest.deploy = { store: { ios: 'A' }, signing: { key: 'fixture', keys: { fixture: key } } };
    manifest.icons = [{ src: 'assets/icon.png', sizes: '1024x1024', type: 'image/png' }];
    const originalId = manifest.app.id, targetId = 'com.example.repacked-activity';
    manifest.host.ios.associatedDomains = ['applinks:before.example.invalid'];
    manifest.protocol_handlers = [{ protocol: originalId + '.callback', url: '/?callback=%s' }];
    writeFileSync(manifestPath, JSON.stringify(manifest));
    mkdirSync(resolve(app, 'assets'), { recursive: true });
    copyFileSync(resolve(root, 'apps/ui-gallery/assets/icon.png'), resolve(app, 'assets/icon.png'));
    const contract = resolve(app, 'app.contract'), activity = resolve(app, 'activities.contract');
    writeFileSync(contract, 'use FixtureActivity, FixtureState from "./activities.contract"\n\n' + readFileSync(contract, 'utf8'));
    copyFileSync(resolve(fixture, 'activities.contract'), activity);
    ensureShells(app);

    let updateEnv = { EXACT_UPDATE_GENESIS: '1', EXACT_UPDATE_RECEIPT: undefined };
    const command = (program, args, build = '1') =>
      spawnSync(program, args, { cwd: root, encoding: 'utf8', timeout: 1_800_000, maxBuffer: 8 * 1024 * 1024,
        env: { ...process.env, EXACT_EXPERIMENTAL: '1', EXACT_FEEDBACK: '0', EXACT_UPDATE_TRUST: 'production', ...updateEnv, EXACT_BUILD_NUMBER: build, EXACT_VERSION: '0.1.0' } });
    const run = (program, args, build) => {
      const result = command(program, args, build);
      expect(result.status, result.error?.message ?? result.stderr.slice(-5000)).toBe(0);
      return result.stdout.trim();
    };
    const vendor = resolve(dir, 'FixtureVendor.framework');
    const moduleDir = resolve(app, 'modules/apple');
    const vendorInput = resolve(moduleDir, 'FixtureVendor.xcframework');
    const vendorId = 'org.example.vendor.fixture';
    mkdirSync(vendor);
    mkdirSync(moduleDir, { recursive: true });
    writeFileSync(resolve(vendor, 'Info.plist'), plistFile({
      CFBundleIdentifier: vendorId, CFBundleName: 'FixtureVendor', CFBundleExecutable: 'FixtureVendor',
      CFBundlePackageType: 'FMWK', CFBundleVersion: '47', CFBundleShortVersionString: '4.7.0',
      CFBundleSupportedPlatforms: ['iPhoneOS'], MinimumOSVersion: '17.0',
    }));
    const vendorSource = resolve(dir, 'vendor.c');
    writeFileSync(vendorSource, 'int exact_repack_fixture_vendor(void) { return 47; }\n');
    writeFileSync(resolve(vendor, 'fixture.txt'), 'vendor resource\n');
    run('xcrun', ['--sdk', 'iphoneos', 'clang', '-target', 'arm64-apple-ios17.0', '-isysroot',
      run('xcrun', ['--sdk', 'iphoneos', '--show-sdk-path']), '-g', '-dynamiclib', vendorSource, '-install_name',
      '@rpath/FixtureVendor.framework/FixtureVendor', '-o', resolve(vendor, 'FixtureVendor')]);
    run('xcrun', ['xcodebuild', '-create-xcframework', '-framework', vendor, '-output', vendorInput]);
    writeFileSync(resolve(moduleDir, 'FixtureBridge.swift'), `final class FixtureModule: ExactModule {}
let exactModule: ExactModule.Type = FixtureModule.self
@_silgen_name("exact_repack_fixture_vendor") func fixtureVendor() -> Int32
@_cdecl("exact_repack_fixture_bridge") public func fixtureBridge() -> Int32 { fixtureVendor() }
`);

    const base = resolve(dir, 'base.ipa'), output = resolve(dir, 'repacked.ipa');
    run(process.execPath, ['host/apple/build.mjs', '--device', '--archive', base, '--unsigned', '--repack-base', app]);
    const previous = readFileSync(activity, 'utf8');
    writeFileSync(activity, previous.replace('text label', 'text "Updated departure"'));
    const previousTs = readFileSync(resolve(app, 'app.ts'), 'utf8');
    writeFileSync(resolve(app, 'app.ts'), previousTs.replace('Hello from ', 'Repacked from '));
    expect(run(process.execPath, ['host/apple/repack.mjs', '--production', '--base', base, '--archive', resolve(dir, 'same-app.ipa'), app], '2')).toContain('repacked from the base');
    manifest.id = manifest.app.id = targetId;
    manifest.name = manifest.app.name = 'Second Activity';
    manifest.host.ios.associatedDomains = ['applinks:after.example.invalid'];
    manifest.protocol_handlers[0].protocol = targetId + '.callback';
    writeFileSync(manifestPath, JSON.stringify(manifest));
    const repackArgs = ['host/apple/repack.mjs', '--production', '--base', base, '--archive', output, app];
    const denied = command(process.execPath, repackArgs, '3');
    expect(denied.status).toBe(3);
    expect(denied.stderr).toContain('needs --cross-app to change the app ID');
    repackArgs.push('--cross-app');
    expect(run(process.execPath, repackArgs, '3')).toContain('repacked from the base');
    const unpack = (ipa, dest) => {
      run('unzip', ['-q', ipa, '-d', dest]);
      const payload = resolve(dest, 'Payload');
      return resolve(payload, readdirSync(payload)[0]);
    };
    const before = unpack(base, resolve(dir, 'before')), after = unpack(output, resolve(dir, 'after'));
    const plist = bundle => JSON.parse(run('plutil', ['-convert', 'json', '-o', '-', resolve(bundle, 'Info.plist')]));
    const info = plist(after), widget = 'PlugIns/ExactWidgets.appex', extension = plist(resolve(after, widget));
    const group = 'group.' + targetId, keychain = 'SIMULATORX.' + targetId;
    expect(info).toMatchObject({ ExactBuildKind: 'archive', CFBundleVersion: '3', NSSupportsLiveActivities: true,
      CFBundleIdentifier: targetId, ExactAppIdentifier: targetId, ExactAppGroup: group, ExactKeychainAccessGroup: keychain });
    expect(info.CFBundleURLTypes.flatMap(type => type.CFBundleURLSchemes)).toContain(targetId + '.callback');
    expect(extension).toMatchObject({ CFBundleVersion: '3', CFBundleIdentifier: targetId + '.widgets',
      ExactAppIdentifier: targetId, ExactAppGroup: group, ExactKeychainAccessGroup: keychain, ExactWidgetGeneration: info.ExactWidgetGeneration });
    const entitlements = bundle => run('codesign', ['--display', '--entitlements', '-', '--xml', bundle]);
    const appEntitlements = entitlements(after), extensionEntitlements = entitlements(resolve(after, widget));
    expect(appEntitlements).toContain('applinks:after.example.invalid');
    for (const signed of [appEntitlements, extensionEntitlements]) {
      expect(signed).toContain(group);
      expect(signed).toContain(keychain);
      expect(signed).not.toContain(originalId);
    }
    const core = 'Frameworks/ExactCore.framework/ExactCore';
    expect(plist(resolve(after, 'Frameworks/ExactCore.framework')).CFBundleIdentifier).toBe(targetId + '.runtime');
    expect(info.CFBundleExecutable).not.toBe(plist(before).CFBundleExecutable);
    expect(readdirSync(resolve(dir, 'repacked.dSYM/Contents/Resources/DWARF'))).toEqual([info.CFBundleExecutable]);
    const sections = readLinkedSections(resolve(after, core)), compat = JSON.parse(sections.compat);
    expect(compat.embedded.trust).toBe('production');
    expect(compat.inputs.app).toBe(targetId);
    expect(JSON.parse(readFileSync(resolve(after, 'receipt.json')))).toMatchObject({
      compatibilityId: compat.id, build: { trust: 'production', productionRepack: true },
    });
    const departure = 'plans/departure.plan';
    const plan = readFileSync(resolve(after, departure));
    expect(plan.equals(readFileSync(resolve(before, departure)))).toBe(false);
    expect(plan.equals(readFileSync(resolve(after, widget, departure)))).toBe(true);
    expect(compat.embedded.plans.departure.sha256).toBe(createHash('sha256').update(plan).digest('hex'));
    const uuid = binary => /^UUID: ([^ ]+)/.exec(run('dwarfdump', ['--uuid', binary]))?.[1];
    expect(uuid(resolve(after, core))).not.toBe(uuid(resolve(before, core)));
    const vendorBundle = 'Frameworks/FixtureVendor.framework';
    const vendorBinary = vendorBundle + '/FixtureVendor';
    expect(plist(resolve(after, vendorBundle))).toEqual(plist(resolve(before, vendorBundle)));
    expect(plist(resolve(after, vendorBundle))).toMatchObject({ CFBundleIdentifier: vendorId, CFBundleVersion: '47' });
    expect(readFileSync(resolve(after, vendorBinary)).equals(readFileSync(resolve(before, vendorBinary)))).toBe(true);
    expect(readFileSync(resolve(after, vendorBundle, 'fixture.txt'), 'utf8')).toBe('vendor resource\n');
    for (const [binary, dSYM] of [
      [info.CFBundleExecutable, 'repacked.dSYM'],
      [core, 'repacked.dSYMs/ExactCore.framework.dSYM'],
      [widget + '/ExactWidgets', 'repacked.dSYMs/ExactWidgets.appex.dSYM'],
      [vendorBinary, 'repacked.dSYMs/FixtureVendor.framework.dSYM'],
    ]) {
      const imageUuid = uuid(resolve(after, binary));
      expect(imageUuid).toMatch(/^[\dA-F-]{36}$/i);
      expect(uuid(resolve(dir, dSYM))).toBe(imageUuid);
    }
    run('codesign', ['--verify', '--deep', '--strict', after]);

    // The second app advances its own signed stream, independently of the base's genesis.
    const { streamHead, streamIndex } = await import('../../scripts/publisher.mjs');
    const { canonicalBytes } = await import('../../scripts/deploy-signing.mjs');
    const bundle = { plan: { ...compat.inputs, sha256: compat.embedded.plan.sha256, bytes: sections.plan },
      assets: compat.embedded.assets.map(card => ({ ...card, bytes: readFileSync(resolve(after, card.name)) })) };
    const envelope = streamHead({ app: { id: targetId, displayName: manifest.name }, bundle,
      stream: { compatibilityId: compat.id, channel: 'prod' }, seq: 7, release: 'fixture' });
    envelope.signature = { keyId: 'fixture', ed25519: sign(null, canonicalBytes(envelope), privateKey).toString('base64') };
    const record = resolve(dir, 'publisher.json');
    writeFileSync(record, JSON.stringify({ envelope, assets: JSON.parse(streamIndex(bundle).bytes) }));
    updateEnv = { EXACT_UPDATE_RECEIPT: record, EXACT_UPDATE_GENESIS: undefined, EXACT_BAKE_ANALYSIS: '1' };
    const release = resolve(dir, 'release.ipa');
    const withOutput = path => repackArgs.map(arg => arg === output ? path : arg);
    run(process.execPath, withOutput(release), '4');
    const published = unpack(release, resolve(dir, 'release'));
    expect(JSON.parse(readLinkedSections(resolve(published, core)).compat).embedded).toMatchObject({
      genesis: false, seq: 7, entryDigest: createHash('sha256').update(canonicalBytes(envelope)).digest('hex'),
    });
    const privacy = resolve(app, 'PrivacyInfo.xcprivacy'), rejected = resolve(dir, 'refused.ipa');
    writeFileSync(privacy, plistFile({ NSPrivacyTracking: true }));
    const disclosure = command(process.execPath, withOutput(rejected), '4');
    expect(disclosure.status).toBe(3);
    expect(disclosure.stderr).toContain("the app's privacy manifest changed");
    rmSync(privacy);
    const slice = readdirSync(vendorInput).find(entry => entry.startsWith('ios-'));
    writeFileSync(resolve(vendorInput, slice, 'FixtureVendor.framework/fixture.txt'), 'changed vendor resource\n');
    const changed = command(process.execPath, withOutput(rejected), '4');
    expect(changed.status).toBe(3);
    expect(changed.stderr).toContain("the app's prebuilt framework inputs changed");
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 3_600_000);

// A template base's compat.json (`exact new`, the placeholder icon) and an app's bake from it.
const compat = (inputs, rest = {}) => ({ id: 'c', target: 'aarch64-apple-ios', inputs: { platform: 'ios', executors: ['hermes'], trust: 'development', minimumOS: '17.0', ...inputs }, embedded: { trust: 'development', plan: 'p1', assets: 'a1' }, ...rest });
const template = compat({ app: 'dev.exact.template', icons: ['icon.png'], rustGrants: 'g1' });

test('an app with its own icons repacks onto a base drawn with others', () => {
  expect(bindingChanges(template, compat({ app: 'com.example.photos', icons: ['assets/icon.png', 'assets/icon-dark.png'], rustGrants: 'g2' }))).toEqual([]);
  expect(bindingChanges(template, compat({ app: 'com.example.photos' }))).toEqual([]);
  // The plan's and assets' digests are the bundle's own.
  expect(bindingChanges(template, compat({ app: 'dev.exact.template', icons: ['icon.png'] }, { embedded: { trust: 'development', plan: 'p2', assets: 'a2' } }))).toEqual([]);
});

test('a published archive can advance its stream while preserving the embedded rollback floor', () => {
  const archived = (seq, entryDigest, id = 'same') => ({ ...template, id, embedded: { trust: 'production', seq, entryDigest, genesis: seq === 0 } });
  const base = archived(3, 'a');
  expect(bindingChanges(base, archived(4, 'b'))).toEqual([]);
  expect(bindingChanges(base, archived(0, null))).toContain('embedded update sequence');
  expect(bindingChanges(base, archived(3, 'b'))).toContain('embedded update sequence');
  expect(bindingChanges(base, archived(0, null, 'other'))).toEqual([]);
});

test('a new version or build number repacks, and frameworks take the one they are given', () => {
  const stamped = (version, buildNumber) => compat({ app: 'dev.exact.template', icons: ['icon.png'] }, { embedded: { trust: 'development', plan: 'p1', assets: 'a1', version, buildNumber } });
  expect(bindingChanges(stamped('0.1.0', '1'), stamped('2.3.4', '57'))).toEqual([]);
  expect(bindingChanges(stamped('0.1.0', '1'), { ...stamped('0.1.0', '2'), embedded: { ...stamped('0.1.0', '2').embedded, trust: 'production' } })).toEqual(['embedded']);
  const app = { id: 'com.example.photos', manifest: {} };
  const info = plistFile(frameworkInfo('ExactWidgetReload', app, 'iPhoneOS', { CFBundleVersion: '57', CFBundleShortVersionString: '2.3.4' }));
  expect(versionsOf(info)).toEqual({ CFBundleVersion: '57', CFBundleShortVersionString: '2.3.4' });
  expect(versionsOf('<dict></dict>')).toEqual({ CFBundleVersion: null, CFBundleShortVersionString: null });
  // A simulator build made to run is stamped for agent attach, and its repack keeps the stamp; a device archive has none.
  expect(purposeOf('<dict><key>ExactBuildKind</key><string>debug</string><key>ExactBuildPurpose</key><string>local-development</string></dict>')).toBe('local-development');
  expect(purposeOf('<dict><key>ExactBuildKind</key><string>debug</string></dict>')).toBeNull();
});

test('what the binary was built to provide still refuses a repack, by name', () => {
  expect(bindingChanges(template, compat({ app: 'com.example.photos', icons: ['other.png'], executors: ['hermes', 'wasmi'] }))).toEqual(['inputs.executors']);
  expect(bindingChanges(template, compat({ app: 'dev.exact.template', icons: ['icon.png'], minimumOS: '18.0', hatches: ['x'] }))).toEqual(['inputs.minimumOS', 'inputs.hatches']);
  expect(bindingChanges(template, compat({ app: 'dev.exact.template', icons: ['icon.png'] }, { embedded: { trust: 'production', plan: 'p1', assets: 'a1' } }))).toEqual(['embedded']);
  // At store level A, changing app.hbc changes inputs.typescriptModule while repack replaces __exact_hbc; switching
  // between having and lacking a TypeScript module still refuses.
  const storeA = (typescriptModule) => compat({ app: 'dev.exact.template', store: { L: 'A' }, ...(typescriptModule !== undefined ? { typescriptModule } : {}) });
  expect(bindingChanges(storeA('aaa'), storeA('bbb'))).toEqual([]);
  expect(bindingChanges(storeA('aaa'), storeA(undefined))).toEqual(['inputs.typescriptModule']);
  expect(bindingChanges(storeA(undefined), storeA('bbb'))).toEqual(['inputs.typescriptModule']);
});

test('verifyBakedBytecode verifies __exact_hbc against compat.json and embedded module receipts at store levels 0 and A', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-hbc-'));
  try {
    const hbc = Buffer.from('hermes-bytecode-v2');
    const hbcSha = createHash('sha256').update(hbc).digest('hex');
    const modJson = Buffer.from(JSON.stringify({ module: { file: 'app.hbc', bytes: hbc.length, sha256: hbcSha } }));
    const modSha = createHash('sha256').update(modJson).digest('hex');
    mkdirSync(resolve(dir, 'typescript'), { recursive: true });
    writeFileSync(resolve(dir, 'typescript/app.hbc'), hbc);
    writeFileSync(resolve(dir, 'typescript/app.module.json'), modJson);
    const level0 = {
      inputs: { store: { L: '0' } },
      embedded: {
        assets: [
          { name: 'typescript/app.hbc', bytes: hbc.length, sha256: hbcSha },
          { name: 'typescript/app.module.json', bytes: modJson.length, sha256: modSha },
        ],
      },
    };
    const levelA = { ...level0, inputs: { store: { L: 'A' }, typescriptModule: hbcSha } };
    expect(() => verifyBakedBytecode(dir, level0, hbc, { requireReceipt: true })).not.toThrow();
    expect(() => verifyBakedBytecode(dir, levelA, hbc, { requireReceipt: true })).not.toThrow();
    // Stale root app.hbc is rejected at store level 0 even though inputs.typescriptModule is absent.
    expect(() => verifyBakedBytecode(dir, level0, Buffer.from('stale-bytecode'), { requireReceipt: true }))
      .toThrow("differs from the bake's embedded asset receipt");
    expect(() => verifyBakedBytecode(dir, levelA, Buffer.from('stale-bytecode'), { requireReceipt: true }))
      .toThrow('does not match its compatibility input');
    // Missing embedded module receipt is refused on production repacks.
    expect(() => verifyBakedBytecode(dir, { inputs: { store: { L: '0' } }, embedded: { assets: [] } }, hbc, { requireReceipt: true }))
      .toThrow('embedded no TypeScript module receipt');
    // Tampered typescript/app.module.json is refused.
    writeFileSync(resolve(dir, 'typescript/app.module.json'), Buffer.from(JSON.stringify({ module: { file: 'app.hbc', bytes: 1, sha256: '00' } })));
    expect(() => verifyBakedBytecode(dir, level0, hbc, { requireReceipt: true }))
      .toThrow('differs from compat.json');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('missingLoadedFrameworks refuses when a level-0 target needs frameworks absent from the base', () => {
  expect(missingLoadedFrameworks([], [], [], '0')).toEqual([]);
  expect(missingLoadedFrameworks(['svg'], [], [], '0')).toEqual(['ExactSvg.framework']);
  expect(missingLoadedFrameworks(['svg', 'video'], ['ExactSvg.framework'], ['svg'], '0')).toEqual(['ExactVideo.framework']);
  expect(missingLoadedFrameworks(['svg'], ['ExactSvg.framework'], ['svg'], '0')).toEqual([]);
  expect(missingLoadedFrameworks(['canvas'], [], [], '0')).toEqual(['ExactCanvasGpu.framework']);
  // A base built without Metal already had canvas eligible; keep allowing Core Graphics fallback.
  expect(missingLoadedFrameworks(['canvas'], [], ['canvas'], '0')).toEqual([]);
  expect(missingLoadedFrameworks(['canvas'], [], [], 'A')).toEqual([]);
  expect(missingLoadedFrameworks(['web', 'sound', 'midi'], [], [], '0')).toEqual(['ExactWeb.framework', 'ExactSound.framework', 'ExactMIDI.framework']);
});

test('designCompatibilityRefusal requires the base Mach-O LC_BUILD_VERSION SDK to agree with designRequiresCompatibility', () => {
  expect(designCompatibilityRefusal(false, ['27.1'])).toBeNull();
  expect(designCompatibilityRefusal(true, ['18.0'])).toBeNull();
  expect(designCompatibilityRefusal(true, ['18.0.1'])).toBeNull();
  expect(designCompatibilityRefusal(true, ['27.1'])).toContain('requires a base executable linked for SDK 18.0');
  expect(designCompatibilityRefusal(false, ['18.0'])).toContain('linked for SDK 18.0 (designRequiresCompatibility)');
  expect(designCompatibilityRefusal(false, [null])).toContain('records no LC_BUILD_VERSION SDK');
});

test('nativeExtras tracks launch/service Swift, launch order, release package config, SwiftPM packages, authored Rust entry, and design compatibility', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-native-extras-prod-'));
  try {
    const makeApp = (sub, manifest = {}) => {
      const appDir = resolve(dir, sub);
      mkdirSync(resolve(appDir, 'modules/apple'), { recursive: true });
      writeFileSync(resolve(appDir, 'modules/apple/Mod.swift'), 'final class M: ExactModule {}\n');
      return {
        dir: appDir,
        manifest,
        modulesFor: () => ({ apple: [resolve(appDir, 'modules/apple/Mod.swift')], frameworks: [], tags: [] }),
      };
    };

    // 1. Launch and service Swift contents and launch order.
    const writeLaunch = (appDir, name, launchCode, serviceCode) => {
      mkdirSync(resolve(appDir, 'modules', name, 'apple/launch'), { recursive: true });
      writeFileSync(resolve(appDir, 'modules', name, 'apple/launch/Init.swift'), launchCode);
      if (serviceCode !== undefined) {
        mkdirSync(resolve(appDir, 'modules', name, 'apple/service'), { recursive: true });
        writeFileSync(resolve(appDir, 'modules', name, 'apple/service/Svc.swift'), serviceCode);
      }
    };
    const a = makeApp('a', { launch: ['alpha', 'beta'] });
    const b = makeApp('b', { launch: ['alpha', 'beta'] });
    writeLaunch(a.dir, 'alpha', 'let tenant = "tenant-a"\n', 'let svc = "a"\n');
    writeLaunch(a.dir, 'beta', 'let beta = 1\n');
    writeLaunch(b.dir, 'alpha', 'let tenant = "tenant-a"\n', 'let svc = "a"\n');
    writeLaunch(b.dir, 'beta', 'let beta = 1\n');
    const launchBase = nativeExtras(a, 'ios', {}, [], { release: true });
    expect(nativeExtras(b, 'ios', {}, [], { release: true })).toBe(launchBase);
    writeLaunch(b.dir, 'alpha', 'let tenant = "tenant-b"\n', 'let svc = "a"\n');
    expect(nativeExtras(b, 'ios', {}, [], { release: true })).not.toBe(launchBase);
    writeLaunch(b.dir, 'alpha', 'let tenant = "tenant-a"\n', 'let svc = "b"\n');
    expect(nativeExtras(b, 'ios', {}, [], { release: true })).not.toBe(launchBase);
    writeLaunch(b.dir, 'alpha', 'let tenant = "tenant-a"\n', 'let svc = "a"\n');
    b.manifest.launch = ['beta', 'alpha'];
    expect(nativeExtras(b, 'ios', {}, [], { release: true })).not.toBe(launchBase);

    // 2. Release package configuration ignores development.packages overrides (independent of process.env).
    const cfgA = makeApp('cfg-a', {
      packages: { '@example/sdk': { ios: { endpoint: 'https://prod-a.example' } } },
      development: { packages: { '@example/sdk': { ios: { endpoint: 'https://staging.example' } } } },
    });
    const cfgB = makeApp('cfg-b', {
      packages: { '@example/sdk': { ios: { endpoint: 'https://prod-b.example' } } },
      development: { packages: { '@example/sdk': { ios: { endpoint: 'https://staging.example' } } } },
    });
    expect(nativeExtras(cfgA, 'ios', {}, [], { release: false, env: {} }))
      .toBe(nativeExtras(cfgB, 'ios', {}, [], { release: false, env: {} }));
    expect(nativeExtras(cfgA, 'ios', {}, [], { release: true, env: {} }))
      .not.toBe(nativeExtras(cfgB, 'ios', {}, [], { release: true, env: {} }));

    // 3. Remote SwiftPM declarations and Package.resolved (even without modules/apple/*.swift).
    const spmA = { dir: resolve(dir, 'spm-a'), manifest: { host: { ios: { swiftPackages: [{ url: 'https://example.invalid/sdk.git', exactVersion: '1.0.0', products: ['SDK'] }] } } }, modulesFor: () => ({}) };
    const spmB = { dir: resolve(dir, 'spm-b'), manifest: { host: { ios: { swiftPackages: [{ url: 'https://example.invalid/sdk.git', exactVersion: '1.0.0', products: ['SDK'] }] } } }, modulesFor: () => ({}) };
    mkdirSync(spmA.dir, { recursive: true });
    mkdirSync(spmB.dir, { recursive: true });
    const lockV1 = JSON.stringify({ version: 3, pins: [{ identity: 'sdk', location: 'https://example.invalid/sdk.git', state: { version: '1.0.0', revision: '1'.repeat(40) } }] });
    const lockV2 = JSON.stringify({ version: 3, pins: [{ identity: 'sdk', location: 'https://example.invalid/sdk.git', state: { version: '1.0.0', revision: '2'.repeat(40) } }] });
    writeFileSync(resolve(spmA.dir, 'Package.resolved'), lockV1);
    writeFileSync(resolve(spmB.dir, 'Package.resolved'), lockV1);
    const spmBase = nativeExtras(spmA, 'ios', {}, [], { release: true });
    expect(nativeExtras(spmB, 'ios', {}, [], { release: true })).toBe(spmBase);
    writeFileSync(resolve(spmB.dir, 'Package.resolved'), lockV2);
    expect(nativeExtras(spmB, 'ios', {}, [], { release: true })).not.toBe(spmBase);
    writeFileSync(resolve(spmB.dir, 'Package.resolved'), lockV1);
    spmB.manifest.host.ios.swiftPackages = [{ url: 'https://example.invalid/sdk.git', exactVersion: '1.1.0', products: ['SDK'] }];
    expect(nativeExtras(spmB, 'ios', {}, [], { release: true })).not.toBe(spmBase);

    // 4. Authored Apple Rust entry code vs generated shell, direct path deps, workspace-inherited local deps,
    // relocatability across directories, and stale lock refusal without mutating Cargo.lock.
    const lockManifest = (manifestPath) => {
      const r = spawnSync('cargo', ['generate-lockfile', '--offline', '--manifest-path', manifestPath], { encoding: 'utf8' });
      expect(r.status, r.stderr).toBe(0);
    };
    const rustGen = makeApp('rust-gen');
    const rustAuth = makeApp('rust-auth');
    mkdirSync(resolve(rustAuth.dir, 'apple/src'), { recursive: true });
    mkdirSync(resolve(rustAuth.dir, 'helper/src'), { recursive: true });
    writeFileSync(resolve(rustAuth.dir, 'helper/Cargo.toml'), '[package]\nname = "helper"\nversion = "0.1.0"\nedition = "2021"\n');
    writeFileSync(resolve(rustAuth.dir, 'helper/src/lib.rs'), 'pub const ENDPOINT: &str = "a";\n');
    writeFileSync(resolve(rustAuth.dir, 'apple/Cargo.toml'), '[package]\nname = "a-apple"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nhelper = { path = "../helper" }\n');
    writeFileSync(resolve(rustAuth.dir, 'apple/src/lib.rs'), 'pub fn init() { let _ = "tenant-a"; }\n');
    lockManifest(resolve(rustAuth.dir, 'apple/Cargo.toml'));
    const genDigest = nativeExtras(rustGen, 'ios', {}, [], { release: true });
    const authDigest = nativeExtras(rustAuth, 'ios', {}, [], { release: true });
    expect(authDigest).not.toBe(genDigest);
    writeFileSync(resolve(rustAuth.dir, 'apple/src/lib.rs'), 'pub fn init() { let _ = "tenant-b"; }\n');
    expect(nativeExtras(rustAuth, 'ios', {}, [], { release: true })).not.toBe(authDigest);
    writeFileSync(resolve(rustAuth.dir, 'apple/src/lib.rs'), 'pub fn init() { let _ = "tenant-a"; }\n');
    expect(nativeExtras(rustAuth, 'ios', {}, [], { release: true })).toBe(authDigest);
    writeFileSync(resolve(rustAuth.dir, 'helper/src/lib.rs'), 'pub const ENDPOINT: &str = "b";\n');
    expect(nativeExtras(rustAuth, 'ios', {}, [], { release: true })).not.toBe(authDigest);

    // Workspace-inherited local dependency (`helper.workspace = true`) and transitive local dep (`leaf`),
    // where editing `helper/src/lib.rs` or `leaf/src/lib.rs` leaves Cargo.toml and Cargo.lock byte-identical.
    const makeWorkspaceApp = (sub) => {
      const wsApp = makeApp(sub);
      mkdirSync(resolve(wsApp.dir, 'ios/src'), { recursive: true });
      mkdirSync(resolve(wsApp.dir, 'helper/src'), { recursive: true });
      mkdirSync(resolve(wsApp.dir, 'leaf/src'), { recursive: true });
      writeFileSync(resolve(wsApp.dir, 'Cargo.toml'), '[workspace]\nresolver = "2"\nmembers = ["ios", "helper", "leaf"]\n[workspace.dependencies]\nhelper = { path = "helper" }\nleaf = { path = "leaf" }\n');
      writeFileSync(resolve(wsApp.dir, 'leaf/Cargo.toml'), '[package]\nname = "leaf"\nversion = "0.1.0"\nedition = "2021"\n');
      writeFileSync(resolve(wsApp.dir, 'leaf/src/lib.rs'), 'pub const LEAF: u32 = 1;\n');
      writeFileSync(resolve(wsApp.dir, 'helper/Cargo.toml'), '[package]\nname = "helper"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nleaf.workspace = true\n');
      writeFileSync(resolve(wsApp.dir, 'helper/src/lib.rs'), 'pub fn helper() -> u32 { leaf::LEAF }\n');
      writeFileSync(resolve(wsApp.dir, 'ios/Cargo.toml'), '[package]\nname = "ws-ios"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nhelper.workspace = true\n');
      writeFileSync(resolve(wsApp.dir, 'ios/src/lib.rs'), 'pub fn entry() -> u32 { helper::helper() }\n');
      lockManifest(resolve(wsApp.dir, 'ios/Cargo.toml'));
      return wsApp;
    };
    const wsOne = makeWorkspaceApp('ws-one'), wsTwo = makeWorkspaceApp('ws-two');
    const wsBase = nativeExtras(wsOne, 'ios', {}, [], { release: true });
    expect(nativeExtras(wsTwo, 'ios', {}, [], { release: true })).toBe(wsBase);
    const lockBefore = readFileSync(resolve(wsOne.dir, 'Cargo.lock'), 'utf8');
    writeFileSync(resolve(wsOne.dir, 'helper/src/lib.rs'), 'pub fn helper() -> u32 { leaf::LEAF + 1 }\n');
    expect(nativeExtras(wsOne, 'ios', {}, [], { release: true })).not.toBe(wsBase);
    writeFileSync(resolve(wsOne.dir, 'helper/src/lib.rs'), 'pub fn helper() -> u32 { leaf::LEAF }\n');
    expect(nativeExtras(wsOne, 'ios', {}, [], { release: true })).toBe(wsBase);
    writeFileSync(resolve(wsOne.dir, 'leaf/src/lib.rs'), 'pub const LEAF: u32 = 2;\n');
    expect(nativeExtras(wsOne, 'ios', {}, [], { release: true })).not.toBe(wsBase);
    writeFileSync(resolve(wsOne.dir, 'leaf/src/lib.rs'), 'pub const LEAF: u32 = 1;\n');
    // Stale Cargo.lock fails with EXACT_NATIVE_CARGO_METADATA without modifying Cargo.lock.
    writeFileSync(resolve(wsOne.dir, 'ios/Cargo.toml'), '[package]\nname = "ws-ios"\nversion = "0.2.0"\nedition = "2021"\n[dependencies]\nhelper.workspace = true\n');
    let metaError = null;
    try { nativeExtras(wsOne, 'ios', {}, [], { release: true }); } catch (error) { metaError = error; }
    expect(metaError?.code).toBe('EXACT_NATIVE_CARGO_METADATA');
    expect(readFileSync(resolve(wsOne.dir, 'Cargo.lock'), 'utf8')).toBe(lockBefore);

    // 4b. Authored `apple/Cargo.toml` with no manifest platform keys still covers macOS extension SwiftPM packages,
    // matching compose.mjs `appleTargets` (`authored(['apple', 'macos'])`).
    const crossPkgDir = resolve(dir, 'cross-spm');
    const crossApp = { dir: crossPkgDir, manifest: {}, modulesFor: () => ({}) };
    mkdirSync(resolve(crossPkgDir, 'apple/src'), { recursive: true });
    writeFileSync(resolve(crossPkgDir, 'apple/Cargo.toml'), '[package]\nname = "cross-apple"\nversion = "0.1.0"\nedition = "2021"\n');
    writeFileSync(resolve(crossPkgDir, 'apple/src/lib.rs'), 'pub fn ok() {}\n');
    lockManifest(resolve(crossPkgDir, 'apple/Cargo.toml'));
    const pkgRoot = resolve(crossPkgDir, 'node_modules/dual');
    const writeDual = (rel, content) => { mkdirSync(resolve(pkgRoot, rel, '..'), { recursive: true }); writeFileSync(resolve(pkgRoot, rel), content); };
    writeDual('package.json', JSON.stringify({ name: 'dual', version: '1.0.0', exports: { '.': './exact.json', './ios': './ios/exact.json', './macos': './macos/exact.json' } }));
    writeDual('exact.json', JSON.stringify({ kind: 'interface', name: 'dual' }));
    writeDual('ios/Bridge.swift', 'final class IosBridge {}\n');
    writeDual('ios/Kit/Package.swift', '// swift-tools-version:5.9\n');
    writeDual('ios/Kit/Sources/Kit/K.swift', 'public let k = 1\n');
    writeDual('ios/exact.json', JSON.stringify({ kind: 'implementation', implements: 'dual', platform: 'apple', targets: ['ios'], class: 'IosBridge', sources: { swift: ['Bridge.swift'] }, swiftPackages: [{ path: 'Kit', products: ['Kit'] }] }));
    writeDual('macos/Bridge.swift', 'final class MacBridge {}\n');
    const macImpl = (swiftPackages) => JSON.stringify({ kind: 'implementation', implements: 'dual', platform: 'apple', targets: ['macos'], class: 'MacBridge', sources: { swift: ['Bridge.swift'] }, swiftPackages });
    writeDual('macos/exact.json', macImpl([{ url: 'https://example.invalid/mac-sdk.git', exactVersion: '1.0.0', products: ['MacSDK'] }]));
    const macLock1 = JSON.stringify({ version: 3, pins: [{ identity: 'mac-sdk', location: 'https://example.invalid/mac-sdk.git', state: { version: '1.0.0', revision: 'a'.repeat(40) } }] });
    const macLock2 = JSON.stringify({ version: 3, pins: [{ identity: 'mac-sdk', location: 'https://example.invalid/mac-sdk.git', state: { version: '1.0.0', revision: 'b'.repeat(40) } }] });
    writeFileSync(resolve(crossPkgDir, 'Package.resolved'), macLock1);
    const crossBase = nativeExtras(crossApp, 'ios', { dual: 'dual' }, [], { release: true });
    writeFileSync(resolve(crossPkgDir, 'Package.resolved'), macLock2);
    expect(nativeExtras(crossApp, 'ios', { dual: 'dual' }, [], { release: true })).not.toBe(crossBase);
    writeFileSync(resolve(crossPkgDir, 'Package.resolved'), macLock1);
    expect(nativeExtras(crossApp, 'ios', { dual: 'dual' }, [], { release: true })).toBe(crossBase);
    writeDual('macos/exact.json', macImpl([{ url: 'https://example.invalid/mac-sdk.git', exactVersion: '1.1.0', products: ['MacSDK'] }]));
    expect(nativeExtras(crossApp, 'ios', { dual: 'dual' }, [], { release: true })).not.toBe(crossBase);
    writeDual('macos/exact.json', macImpl([{ url: 'https://example.invalid/mac-sdk.git', exactVersion: '1.0.0', products: ['MacSDK', 'Extra'] }]));
    expect(nativeExtras(crossApp, 'ios', { dual: 'dual' }, [], { release: true })).not.toBe(crossBase);
    writeDual('macos/exact.json', macImpl([{ url: 'https://example.invalid/other-sdk.git', exactVersion: '1.0.0', products: ['MacSDK'] }]));
    expect(nativeExtras(crossApp, 'ios', { dual: 'dual' }, [], { release: true })).not.toBe(crossBase);

    // 5. designRequiresCompatibility moves nativeExtras, and linkedSdks reads LC_BUILD_VERSION directly.
    const compatOff = makeApp('compat-off', { host: { ios: { minimumOS: '17.0' } } });
    const compatOn = makeApp('compat-on', { host: { ios: { minimumOS: '17.0', designRequiresCompatibility: true } } });
    expect(nativeExtras(compatOff, 'ios', {}, [], { release: true }))
      .not.toBe(nativeExtras(compatOn, 'ios', {}, [], { release: true }));
    const { linkedSdks } = await import('./link.mjs');
    const writeBuildVersionMacho = (path, major, minor) => {
      const buf = Buffer.alloc(64);
      buf.writeUInt32LE(0xfeedfacf, 0);
      buf.writeUInt32LE(1, 16);
      buf.writeUInt32LE(24, 20);
      buf.writeUInt32LE(0x32, 32); // LC_BUILD_VERSION
      buf.writeUInt32LE(24, 36);
      buf.writeUInt32LE((17 << 16), 44); // minos 17.0
      buf.writeUInt32LE((major << 16) | (minor << 8), 48); // sdk
      writeFileSync(path, buf);
    };
    const sdk18 = resolve(dir, 'sdk18'), sdk27 = resolve(dir, 'sdk27');
    writeBuildVersionMacho(sdk18, 18, 0);
    writeBuildVersionMacho(sdk27, 27, 1);
    expect(linkedSdks(sdk18)).toEqual(['18.0']);
    expect(linkedSdks(sdk27)).toEqual(['27.1']);
    expect(designCompatibilityRefusal(true, linkedSdks(sdk18))).toBeNull();
    expect(designCompatibilityRefusal(true, linkedSdks(sdk27))).toContain('SDK 18.0');
    expect(designCompatibilityRefusal(false, linkedSdks(sdk27))).toBeNull();
    expect(designCompatibilityRefusal(false, linkedSdks(sdk18))).toContain('designRequiresCompatibility');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// A TypeScript app's full build embeds its module pair in typescript/ with or without widgets (bake widgets.rs), and a
// repack writes that tree again from its own bake: a base holding it repacks. Recorded launch images and alternate
// icon files from `receipt.build.assets.keys` are accepted for both validation and copying, while stray files refuse.
test("a base's entry trees and recorded asset files repack; an unrecorded entry refuses by name", () => {
  const native = new Set(['Frameworks', 'PrivacyInfo.xcprivacy']), withWidgets = new Set([...native, 'PlugIns']);
  const plain = ['Hello', 'Frameworks', 'Info.plist', 'PrivacyInfo.xcprivacy', 'receipt.json', '_CodeSignature', 'assets', 'AppIcon60x60@2x.png'];
  expect(unrebuiltEntry([...plain, 'typescript'], 'Hello', native)).toBeNull();
  expect(unrebuiltEntry([...plain, 'typescript', 'plans', 'activities', 'PlugIns'], 'Hello', withWidgets)).toBeNull();
  expect(unrebuiltEntry([...plain, 'PlugIns'], 'Hello', native)).toBe('PlugIns');
  expect(unrebuiltEntry([...plain, 'typescript', 'Watch'], 'Hello', native)).toBe('Watch');

  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-launch-assets-'));
  try {
    for (const file of ['Hello', 'Info.plist', 'PrivacyInfo.xcprivacy', 'receipt.json', 'Assets.car', 'AppIcon60x60@2x.png', 'BrandAlt60x60@2x.png', 'ExactLaunchImage-01234567@2x.png', 'ExactLaunchImage-01234567@3x.png']) {
      writeFileSync(resolve(dir, file), 'fixture');
    }
    const assetKeys = {
      CFBundleIcons: {
        CFBundlePrimaryIcon: { CFBundleIconFiles: ['AppIcon60x60'] },
        CFBundleAlternateIcons: { BrandAlt: { CFBundleIconFiles: ['BrandAlt60x60'] } },
      },
      UILaunchScreen: { UIImageName: 'ExactLaunchImage-01234567' },
    };
    const rebuilt = rebuiltAssetFiles(assetKeys, dir);
    expect([...rebuilt].sort()).toEqual([
      'AppIcon60x60@2x.png', 'Assets.car', 'BrandAlt60x60@2x.png',
      'ExactLaunchImage-01234567@2x.png', 'ExactLaunchImage-01234567@3x.png',
    ]);
    // Without the recorded asset keys, loose launch images and alternate icons would be rejected; with them, accepted.
    expect(unrebuiltEntry(readdirSync(dir).sort(), 'Hello', native)).toBe('BrandAlt60x60@2x.png');
    expect(unrebuiltEntry(readdirSync(dir).sort(), 'Hello', native, rebuilt)).toBeNull();
    // An unrecorded stray launch image file is still rejected.
    writeFileSync(resolve(dir, 'ExactLaunchImage-deadbeef@2x.png'), 'stray');
    expect(unrebuiltEntry(readdirSync(dir).sort(), 'Hello', native, rebuiltAssetFiles(assetKeys, dir))).toBe('ExactLaunchImage-deadbeef@2x.png');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('static XCFramework HeadersPath changes move xcframeworkSliceDigest and repackFrameworkInputs', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-xcfw-headers-'));
  try {
    const xcfw = resolve(dir, 'StaticKit.xcframework');
    const slice = resolve(xcfw, 'ios-arm64');
    mkdirSync(resolve(slice, 'HeadersA'), { recursive: true });
    mkdirSync(resolve(slice, 'HeadersB'), { recursive: true });
    writeFileSync(resolve(slice, 'libStaticKit.a'), '!<arch>\n');
    writeFileSync(resolve(slice, 'HeadersA/kit.h'), 'int kit_v1(void);\n');
    writeFileSync(resolve(slice, 'HeadersB/kit.h'), 'int kit_v2(void);\n');
    const writePlist = (headersPath) => writeFileSync(resolve(xcfw, 'Info.plist'), plistFile({
      CFBundlePackageType: 'XFWK', XCFrameworkFormatVersion: '1.0',
      AvailableLibraries: [{
        LibraryIdentifier: 'ios-arm64', LibraryPath: 'libStaticKit.a',
        ...(headersPath !== undefined ? { HeadersPath: headersPath } : {}),
        SupportedArchitectures: ['arm64'], SupportedPlatform: 'ios',
      }],
    }));
    const app = { modulesFor: () => ({ frameworks: [xcfw] }) };
    writePlist('HeadersA');
    const digestA = xcframeworkSliceDigest(xcfw, { platform: 'ios', arch: 'arm64' });
    const inputsA = repackFrameworkInputs(app);
    writePlist('HeadersB');
    const digestB = xcframeworkSliceDigest(xcfw, { platform: 'ios', arch: 'arm64' });
    const inputsB = repackFrameworkInputs(app);
    expect(digestA).not.toEqual(digestB);
    expect(inputsA).not.toEqual(inputsB);
    writePlist(undefined);
    expect(xcframeworkSliceDigest(xcfw, { platform: 'ios', arch: 'arm64' })).not.toEqual(digestA);
    writePlist('../escape');
    expect(() => xcframeworkSliceDigest(xcfw, { platform: 'ios', arch: 'arm64' })).toThrow('leaves the slice');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('copyMatchingSymbols preserves universal vendor frameworks and updates changed slices per architecture', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-fat-dsym-'));
  try {
    const thinMacho = (cputype, cpusubtype, uuidByte) => {
      const buf = Buffer.alloc(64);
      buf.writeUInt32LE(0xfeedfacf, 0);
      buf.writeUInt32LE(cputype, 4);
      buf.writeUInt32LE(cpusubtype >>> 0, 8);
      buf.writeUInt32LE(1, 16);
      buf.writeUInt32LE(24, 20);
      buf.writeUInt32LE(0x1b, 32); // LC_UUID
      buf.writeUInt32LE(24, 36);
      buf.fill(uuidByte, 40, 56);
      return buf;
    };
    const universalMacho = (slices, magic = 0xcafebabe) => {
      const width = magic === 0xcafebabf ? 32 : 20;
      const head = Buffer.alloc(8 + slices.length * width);
      head.writeUInt32BE(magic, 0);
      head.writeUInt32BE(slices.length, 4);
      let offset = head.length;
      slices.forEach(({ cputype, cpusubtype, bytes }, i) => {
        const at = 8 + i * width;
        head.writeUInt32BE(cputype, at);
        head.writeUInt32BE(cpusubtype >>> 0, at + 4);
        if (width === 32) { head.writeBigUInt64BE(BigInt(offset), at + 8); head.writeBigUInt64BE(BigInt(bytes.length), at + 16); }
        else { head.writeUInt32BE(offset, at + 8); head.writeUInt32BE(bytes.length, at + 12); }
        offset += bytes.length;
      });
      return Buffer.concat([head, ...slices.map(s => s.bytes)]);
    };
    const ARM64 = 0x0100000c, X86_64 = 0x01000007;
    const baseFw = resolve(dir, 'base-Vendor'), outFw = resolve(dir, 'out-Vendor');
    const baseDsym = resolve(dir, 'base.dSYM'), outDsym = resolve(dir, 'out.dSYM');
    mkdirSync(resolve(baseDsym, 'Contents/Resources/DWARF'), { recursive: true });
    const fwBytes = universalMacho([
      { cputype: ARM64, cpusubtype: 0, bytes: thinMacho(ARM64, 0, 0x11) },
      { cputype: X86_64, cpusubtype: 0x80000003, bytes: thinMacho(X86_64, 0x80000003, 0x22) },
    ]);
    // dsymutil clears CPU_SUBTYPE_LIB64 on x86_64 dSYMs; architecture matching strips capability bits.
    const dsymBytes = universalMacho([
      { cputype: ARM64, cpusubtype: 0, bytes: thinMacho(ARM64, 0, 0x11) },
      { cputype: X86_64, cpusubtype: 3, bytes: thinMacho(X86_64, 3, 0x22) },
    ]);
    writeFileSync(baseFw, fwBytes);
    writeFileSync(outFw, fwBytes);
    writeFileSync(resolve(baseDsym, 'Contents/Resources/DWARF/Vendor'), dsymBytes);
    copyMatchingSymbols(baseDsym, outDsym, baseFw, outFw);
    expect(readFileSync(resolve(outDsym, 'Contents/Resources/DWARF/out-Vendor')).equals(dsymBytes)).toBe(true);

    // Updating one architecture's UUID updates only that slice in the dSYM and leaves the other slice intact.
    const modifiedFw = resolve(dir, 'mod-Vendor'), modDsym = resolve(dir, 'mod.dSYM');
    writeFileSync(modifiedFw, universalMacho([
      { cputype: ARM64, cpusubtype: 0, bytes: thinMacho(ARM64, 0, 0x33) },
      { cputype: X86_64, cpusubtype: 0x80000003, bytes: thinMacho(X86_64, 0x80000003, 0x22) },
    ]));
    copyMatchingSymbols(baseDsym, modDsym, baseFw, modifiedFw);
    const updatedDsym = readFileSync(resolve(modDsym, 'Contents/Resources/DWARF/mod-Vendor'));
    expect(updatedDsym.subarray(48 + 40, 48 + 56).every(b => b === 0x33)).toBe(true);
    expect(updatedDsym.subarray(48 + 64).equals(dsymBytes.subarray(48 + 64))).toBe(true);

    // Mismatched dSYM slice UUID refuses.
    const badDsym = resolve(dir, 'bad.dSYM');
    mkdirSync(resolve(badDsym, 'Contents/Resources/DWARF'), { recursive: true });
    writeFileSync(resolve(badDsym, 'Contents/Resources/DWARF/Vendor'), universalMacho([
      { cputype: ARM64, cpusubtype: 0, bytes: thinMacho(ARM64, 0, 0x11) },
      { cputype: X86_64, cpusubtype: 3, bytes: thinMacho(X86_64, 3, 0x99) },
    ]));
    expect(() => copyMatchingSymbols(badDsym, resolve(dir, 'bad-out.dSYM'), baseFw, outFw))
      .toThrow('dSYM UUID does not match the base binary');

    // Thin dSYM for a universal framework refuses.
    const thinDsym = resolve(dir, 'thin.dSYM');
    mkdirSync(resolve(thinDsym, 'Contents/Resources/DWARF'), { recursive: true });
    writeFileSync(resolve(thinDsym, 'Contents/Resources/DWARF/Vendor'), thinMacho(ARM64, 0, 0x11));
    expect(() => copyMatchingSymbols(thinDsym, resolve(dir, 'thin-out.dSYM'), baseFw, outFw))
      .toThrow('dSYM architectures do not match');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("a widget's plan edit moves embedded.plans and repacks; the packaged kinds are the full build's", () => {
  const withPlans = (counter) => compat({ app: 'dev.exact.template', icons: ['icon.png'] }, { embedded: { trust: 'development', plan: 'p2', assets: 'a2', plans: { counter } } });
  expect(bindingChanges(withPlans('fbc65f8d'), withPlans('367c3460'))).toEqual([]);
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-kinds-'));
  try {
    const app = { id: 'dev.exact.widgety', dir, manifest: { live_activities: [{ kind: 'timer' }] } };
    expect([...packagedKinds([], app, { platform: 'darwin' })].sort()).toEqual(EXTENSION_KINDS.filter(k => k !== 'notifications').sort());
    expect([...packagedKinds([], app, { platform: 'linux' })].sort()).toEqual(EXTENSION_KINDS.filter(k => k !== 'notifications' && k !== 'controls').sort());
    expect([...packagedKinds(['--extensions', 'widgets,controls,intents'], app, { platform: 'linux' })].sort()).toEqual(['intents', 'widgets']);
    expect([...packagedKinds(['--extensions', 'widgets'], app)]).toEqual(['widgets']);
    // Default Linux invocation produces the exact same widget digest for full build and repack.
    const linuxDefault = [...packagedKinds([], app, { platform: 'linux' })];
    expect(widgetsDigest(app, linuxDefault)).not.toBe(widgetsDigest(app, [...packagedKinds([], app, { platform: 'darwin' })]));
    if (process.platform === 'linux') expect([...packagedKinds([], app)].sort()).toEqual(linuxDefault.sort());
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('copyBakedEntryTrees copies verified entry assets from baked, clears stale trees, and rejects tampering', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-entries-'));
  try {
    const baked = resolve(dir, 'baked'), dest = resolve(dir, 'bundle');
    const write = (root, rel, bytes) => {
      const full = resolve(root, rel);
      mkdirSync(resolve(full, '..'), { recursive: true });
      writeFileSync(full, bytes);
      return { name: rel, bytes: Buffer.byteLength(bytes), sha256: createHash('sha256').update(bytes).digest('hex') };
    };
    const hbc = write(baked, 'typescript/app.hbc', Buffer.from('hbc-v2'));
    const mod = write(baked, 'typescript/app.module.json', Buffer.from('{"module":"ok"}'));
    const plan = write(baked, 'plans/card.plan', Buffer.from('plan-v2'));
    const asset = write(baked, 'assets/logo.png', Buffer.from('png'));
    write(dest, 'typescript/stale.hbc', Buffer.from('stale'));
    write(dest, 'activities/old.d.ts', Buffer.from('stale'));
    const bakedCompat = { embedded: { assets: [hbc, mod, plan, asset] } };
    copyBakedEntryTrees(baked, bakedCompat, dest);
    expect(readFileSync(resolve(dest, 'typescript/app.hbc')).toString()).toBe('hbc-v2');
    expect(readFileSync(resolve(dest, 'typescript/app.module.json')).toString()).toBe('{"module":"ok"}');
    expect(readFileSync(resolve(dest, 'plans/card.plan')).toString()).toBe('plan-v2');
    expect(() => readFileSync(resolve(dest, 'typescript/stale.hbc'))).toThrow();
    expect(() => readFileSync(resolve(dest, 'activities/old.d.ts'))).toThrow();
    expect(() => readFileSync(resolve(dest, 'assets/logo.png'))).toThrow();
    writeFileSync(resolve(baked, 'typescript/app.hbc'), Buffer.from('tampered'));
    expect(() => copyBakedEntryTrees(baked, bakedCompat, dest)).toThrow('baked entry differs from compat.json: typescript/app.hbc');
    expect(() => copyBakedEntryTrees(baked, { embedded: { assets: [{ name: 'typescript/../escape', bytes: 1, sha256: '0' }] } }, dest)).toThrow('unsafe baked entry path');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('a development archive is a repack base, and repack runs, only with EXACT_EXPERIMENTAL=1', async () => {
  const was = process.env.EXACT_EXPERIMENTAL;
  const archive = { ios: true, tv: false, device: true, ipa: 'a.ipa', developmentArchive: true };
  try {
    delete process.env.EXACT_EXPERIMENTAL;
    expect(repackBase(archive)).toBe(false);
    expect(repackBase({ ...archive, device: false, ipa: null, developmentArchive: false })).toBe(false);
    expect(reservedPlan('/plan', repackBase(archive))).toBe('/plan');
    await expect(repack(['--base', 'b.ipa', '--archive', 'o.ipa', 'app'])).rejects.toThrow('repack refused: repack is experimental: set EXACT_EXPERIMENTAL=1');
    process.env.EXACT_EXPERIMENTAL = '1';
    expect(repackBase(archive)).toBe(true);
    for (const other of [{ tv: true }, { device: false }, { ipa: null }, { developmentArchive: false }, { ios: false }]) expect(repackBase({ ...archive, ...other })).toBe(false);
    // An iOS simulator development build is one too (repack --simulator), but not an Apple TV simulator's, nor a
    // simulator build packaged as a distributed archive.
    const simulator = { ios: true, tv: false, device: false, ipa: null, developmentArchive: false };
    expect(repackBase(simulator)).toBe(true);
    for (const other of [{ tv: true }, { distribution: true }]) expect(repackBase({ ...simulator, ...other })).toBe(false);
    expect(repackBase(simulator, { EXACT_EXPERIMENTAL: '1', EXACT_UPDATE_TRUST: 'production' })).toBe(false);
    // A caller reads that it may ask before running this checkout's code (repack-capabilities.json).
    expect(JSON.parse(readFileSync(new URL('./repack-capabilities.json', import.meta.url), 'utf8')).simulator).toBe(1);
    expect(JSON.parse(readFileSync(new URL('./repack-capabilities.json', import.meta.url), 'utf8')).simulatorTemplate).toBe(1);
    // Development archives cannot opt into production trust or distribution.
    expect(repackBase({ ...archive, distribution: true })).toBe(false);
    expect(repackBase(archive, { EXACT_EXPERIMENTAL: '1', EXACT_UPDATE_TRUST: 'production' })).toBe(false);
    expect(repackBase(archive, { EXACT_EXPERIMENTAL: '1', EXACT_UPDATE_TRUST: 'development' })).toBe(true);
  } finally {
    if (was === undefined) delete process.env.EXACT_EXPERIMENTAL; else process.env.EXACT_EXPERIMENTAL = was;
  }
});

test('only opted-in production iPhone archives reserve a repack base', () => {
  const archive = { ios: true, tv: false, device: true, ipa: 'a.ipa', developmentArchive: false, distribution: true };
  const env = { EXACT_EXPERIMENTAL: '1', EXACT_UPDATE_TRUST: 'production' };
  expect(repackBase(archive, env)).toBe(false);
  const optedIn = { ...archive, productionBase: true };
  expect(repackBase(optedIn, env)).toBe(true);
  for (const change of [{ tv: true }, { device: false }, { ipa: null }, { developmentArchive: true }, { distribution: false }])
    expect(repackBase({ ...optedIn, ...change }, env)).toBe(false);
  expect(JSON.parse(readFileSync(new URL('./repack-capabilities.json', import.meta.url), 'utf8')).production).toBe(1);
});

// An installed Apple implementation's record names its package root, a directory: the digest a repack base records
// names a Swift package shipped there by its files, wherever the checkout is.
test('a repack base names an installed implementation, and the Swift package it ships by its files', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-native-extras-'));
  const at = (where) => {
    const app = { dir: resolve(dir, where, 'app'), manifest: {}, modulesFor: () => ({}) }, root = resolve(app.dir, 'node_modules/probe');
    const write = (name, text) => { mkdirSync(resolve(root, name, '..'), { recursive: true }); writeFileSync(resolve(root, name), text); };
    write('package.json', JSON.stringify({ name: 'probe', version: '1.0.0', exports: { '.': './exact.json', './apple': './apple/exact.json' } }));
    write('exact.json', JSON.stringify({ kind: 'interface', name: 'probe' }));
    write('apple/Bridge.swift', 'final class Bridge {}\n');
    writeFileSync(resolve(app.dir, 'app.ts'), '');
    return { app, write, digest: () => nativeExtras(app, 'ios', { probe: 'probe' }) };
  };
  const implementation = (swiftPackages) => JSON.stringify({ kind: 'implementation', implements: 'probe', platform: 'apple', targets: ['ios'], class: 'Bridge', sources: { swift: ['Bridge.swift'] }, ...(swiftPackages ? { swiftPackages } : {}) });
  try {
    const one = at('one');
    one.write('apple/exact.json', implementation());
    expect(one.digest()).toMatch(/^[0-9a-f]{64}$/);
    one.write('apple/exact.json', implementation([{ path: 'Kit', products: ['Kit'] }]));
    one.write('apple/Kit/Package.swift', '// swift-tools-version:5.9\n');
    one.write('apple/Kit/Sources/Kit/Value.swift', 'public let value = 1\n');
    const shipped = one.digest(), two = at('two');
    for (const name of ['apple/exact.json', 'apple/Kit/Package.swift', 'apple/Kit/Sources/Kit/Value.swift']) two.write(name, readFileSync(resolve(one.app.dir, 'node_modules/probe', name), 'utf8'));
    expect(two.digest()).toBe(shipped);
    one.write('apple/Kit/Sources/Kit/Value.swift', 'public let value = 2\n');
    expect(one.digest()).not.toBe(shipped);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("a repack's receipt names what its own bake read and selected, not its base's", () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-receipt-'));
  try {
    const app = { dir: resolve(dir, 'app') }, baked = resolve(dir, 'baked');
    mkdirSync(app.dir); mkdirSync(baked);
    const sources = digest => ({ reads: [{ kind: 'file', path: resolve(app.dir, 'app.ts'), digest }] });
    const settings = value => ({ dir: app.dir, env: { API_URL: { value, source: 'default' } } });
    const native = { version: 1, trust: 'development', binary: { sha256: 'n' }, products: [{ path: 'libapp.a', sha256: 'p' }] };
    const base = { ...native, backendOrigin: 'https://a.example', settings: settings('a'), typescriptSources: sources('x'), compat: { id: 'base' } };
    writeFileSync(resolve(baked, 'app.module.json'), JSON.stringify({ backendOrigin: 'https://b.example', env: settings('b').env }));
    writeFileSync(resolve(baked, 'app.sources.json'), JSON.stringify(sources('y')));
    expect(repackedBuild(base, baked, app, { compat: { id: 'new' } })).toEqual({ ...native, backendOrigin: 'https://b.example',
      settings: { dir: app.dir, env: { API_URL: { source: 'default', length: 1, sha256: createHash('sha256').update('b').digest('hex') } } },
      typescriptSources: sources('y'), compat: { id: 'new' } });
    // A whole receipt's linked plan and what its bake read are this bake's.
    const inputs = paths => ({ paths, missing: [], watchedDirectories: [] });
    writeFileSync(resolve(baked, 'inputs.json'), JSON.stringify(inputs(['app.ts', 'lib.ts'])));
    expect(repackedBuild({ ...base, linkedPlan: '/base-bake', linkedInputs: inputs(['app.ts']) }, baked, app, { compat: { id: 'new' } }))
      .toMatchObject({ linkedPlan: baked, linkedInputs: inputs(['app.ts', 'lib.ts']) });
    // A bake with no TypeScript module keeps none of the base's.
    rmSync(resolve(baked, 'app.module.json')); rmSync(resolve(baked, 'app.sources.json'));
    expect(repackedBuild(base, baked, app, { compat: { id: 'new' } })).toEqual({ ...native, backendOrigin: null, compat: { id: 'new' } });
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// A full development archive, then a repack of it with another version and build number: the repacked IPA carries the
// new ones in the app's Info.plist, each framework's and the fitted compat.json, and it repacked rather than refused.
test.skipIf(process.platform !== 'darwin')('a repack stamps a new version and build number into the bundle', async () => {
  const { spawnSync } = await import('node:child_process');
  const { readdirSync, readFileSync, existsSync } = await import('node:fs');
  const { createApp } = await import('../../game/new.mjs');
  const { readLinkedSections } = await import('./sections.mjs');
  const root = resolve(import.meta.dir, '../..'), dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-versions-'));
  try {
    const app = resolve(dir, 'stamped');
    // An app that names iOS, with one widget (so its plan is in its own ExactCore, beside the widget frameworks), and
    // the native workspace its first iOS build generates.
    createApp(app, { with: ['ios'] });
    const manifest = JSON.parse(readFileSync(resolve(app, 'app.json'), 'utf8'));
    writeFileSync(resolve(app, 'app.json'), JSON.stringify({ ...manifest, widgets: [{ kind: 'note', title: 'Note', families: ['systemSmall'], component: 'NoteWidget', props: 'NoteWidgetProps', refresh: 'noteWidget', preview: { title: 'Note' } }] }, null, 2));
    writeFileSync(resolve(app, 'app.contract'), `${readFileSync(resolve(app, 'app.contract'), 'utf8')}\nshape NoteWidgetProps\n  title: string\n\ncomponent NoteWidget\n  props\n    title: string\n  view\n    text title\n`);
    writeFileSync(resolve(app, 'app.ts'), readFileSync(resolve(app, 'app.ts'), 'utf8').replace('const sources: Sources = {', 'const sources: Sources = {\n  noteWidget: ([date]) => [{ date, props: { title: "Note" } }],'));
    (await import('../../scripts/app-shells.mjs')).ensureShells(app);
    const env = (build, version) => ({ ...process.env, EXACT_EXPERIMENTAL: '1', EXACT_APP_DIR: app, EXACT_FEEDBACK: '0', EXACT_BUILD_NUMBER: build, EXACT_VERSION: version });
    const run = (script, args, build, version) => spawnSync(process.execPath, [resolve(root, script), ...args], { cwd: root, env: env(build, version), encoding: 'utf8', timeout: 1_800_000 });
    const base = resolve(dir, 'base.ipa'), out = resolve(dir, 'repacked.ipa');
    const built = run('host/apple/build.mjs', ['--device', '--archive', base, '--unsigned', '--development', '--no-install', app], '1', '0.1.0');
    expect(built.status, built.stderr.slice(-4000)).toBe(0);
    const repacked = run('host/apple/repack.mjs', ['--base', base, '--archive', out, app], '57', '2.3.4');
    expect(repacked.status, repacked.stderr.slice(-4000)).toBe(0);
    expect(repacked.stdout).toContain('repacked from the base');
    const unzipped = resolve(dir, 'out');
    expect(spawnSync('unzip', ['-q', out, '-d', unzipped]).status).toBe(0);
    const bundle = resolve(unzipped, 'Payload', readdirSync(resolve(unzipped, 'Payload'))[0]);
    const json = (plist) => JSON.parse(spawnSync('plutil', ['-convert', 'json', '-o', '-', plist], { encoding: 'utf8' }).stdout);
    const stamp = { CFBundleVersion: '57', CFBundleShortVersionString: '2.3.4' };
    expect(json(resolve(bundle, 'Info.plist'))).toMatchObject(stamp);
    const frameworks = readdirSync(resolve(bundle, 'Frameworks')).filter(entry => entry.endsWith('.framework'));
    expect(frameworks).toContain('ExactCore.framework');
    for (const framework of frameworks) expect([framework, json(resolve(bundle, 'Frameworks', framework, 'Info.plist'))]).toMatchObject([framework, stamp]);
    expect(json(resolve(bundle, 'PlugIns/ExactWidgets.appex/Info.plist'))).toMatchObject(stamp);
    const compat = JSON.parse(readLinkedSections(resolve(bundle, 'Frameworks/ExactCore.framework/ExactCore')).compat.toString('utf8'));
    expect(compat.embedded).toMatchObject({ version: '2.3.4', buildNumber: '57' });
    // Every signature still verifies over what was rewritten.
    for (const signed of [bundle, resolve(bundle, 'PlugIns/ExactWidgets.appex'), ...frameworks.map(framework => resolve(bundle, 'Frameworks', framework))]) expect(spawnSync('codesign', ['--verify', '--strict', signed]).status).toBe(0);
    expect(existsSync(resolve(bundle, 'receipt.json'))).toBe(true);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 3_600_000);

// Regression for cached-bake entry-tree resilience: repack reads entry trees from the validated
// baked directory rather than a separate .entries side directory, and preserves valid signatures.
test.skipIf(process.platform !== 'darwin')('a non-widget TypeScript app repacks its typescript entry tree even after deleting .entries', async () => {
  const { spawnSync } = await import('node:child_process');
  const { readdirSync, readFileSync, existsSync } = await import('node:fs');
  const { createApp } = await import('../../game/new.mjs');
  const { readLinkedSections } = await import('./sections.mjs');
  const { bakeOutput, resolveApp, verifyBakeFiles } = await import('../../scripts/app.mjs');
  const { listAssets } = await import('../web/serve.mjs');
  const root = resolve(import.meta.dir, '../..'), dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-ts-'));
  try {
    const app = resolve(dir, 'plain-ts');
    createApp(app, { with: ['ios'] });
    (await import('../../scripts/app-shells.mjs')).ensureShells(app);
    const env = (build, version) => ({ ...process.env, EXACT_EXPERIMENTAL: '1', EXACT_APP_DIR: app, EXACT_FEEDBACK: '0', EXACT_BUILD_NUMBER: build, EXACT_VERSION: version });
    const run = (script, args, build, version) => spawnSync(process.execPath, [resolve(root, script), ...args], { cwd: root, env: env(build, version), encoding: 'utf8', timeout: 1_800_000 });
    const base = resolve(dir, 'base.ipa'), out = resolve(dir, 'repacked.ipa');
    const built = run('host/apple/build.mjs', ['--device', '--archive', base, '--unsigned', '--development', '--no-install', app], '1', '0.1.0');
    expect(built.status, built.stderr.slice(-4000)).toBe(0);
    const baseDir = resolve(dir, 'base-out');
    expect(spawnSync('unzip', ['-q', base, '-d', baseDir]).status).toBe(0);
    const baseBundle = resolve(baseDir, 'Payload', readdirSync(resolve(baseDir, 'Payload'))[0]);
    const baseHbc = readFileSync(resolve(baseBundle, 'typescript/app.hbc'));
    expect(existsSync(resolve(baseBundle, 'typescript/app.module.json'))).toBe(true);
    const beforeTs = readFileSync(resolve(app, 'app.ts'), 'utf8');
    const afterTs = beforeTs.replace('Hello from ', 'Repacked from ');
    expect(afterTs).not.toBe(beforeTs);
    writeFileSync(resolve(app, 'app.ts'), afterTs);
    const repacked = run('host/apple/repack.mjs', ['--base', base, '--archive', out, app], '2', '0.1.1');
    expect(repacked.status, repacked.stderr.slice(-4000)).toBe(0);
    expect(repacked.stdout).toContain('repacked from the base');
    const outDir = resolve(dir, 'out');
    expect(spawnSync('unzip', ['-q', out, '-d', outDir]).status).toBe(0);
    const bundle = resolve(outDir, 'Payload', readdirSync(resolve(outDir, 'Payload'))[0]);
    const newHbc = readFileSync(resolve(bundle, 'typescript/app.hbc'));
    expect(existsSync(resolve(bundle, 'typescript/app.module.json'))).toBe(true);
    expect(newHbc.equals(baseHbc)).toBe(false);
    const execName = /<key>CFBundleExecutable<\/key>\s*<string>([^<]+)<\/string>/.exec(readFileSync(resolve(bundle, 'Info.plist'), 'utf8'))[1];
    const sections = readLinkedSections(resolve(bundle, execName));
    const compat = JSON.parse(sections.compat.toString('utf8'));
    verifyBakeFiles(compat, sections.plan, listAssets(bundle, true, ['typescript']));
    expect(spawnSync('codesign', ['--verify', '--strict', bundle]).status).toBe(0);
    rmSync(resolve(bakeOutput(resolveApp(app), 'ios'), 'ios-aarch64-apple-ios.entries'), { recursive: true, force: true });
    const out2 = resolve(dir, 'repacked-cached.ipa');
    const repacked2 = run('host/apple/repack.mjs', ['--base', base, '--archive', out2, app], '3', '0.1.2');
    expect(repacked2.status, repacked2.stderr.slice(-4000)).toBe(0);
    const outDir2 = resolve(dir, 'out2');
    expect(spawnSync('unzip', ['-q', out2, '-d', outDir2]).status).toBe(0);
    const bundle2 = resolve(outDir2, 'Payload', readdirSync(resolve(outDir2, 'Payload'))[0]);
    expect(readFileSync(resolve(bundle2, 'typescript/app.hbc')).equals(newHbc)).toBe(true);
    expect(spawnSync('codesign', ['--verify', '--strict', bundle2]).status).toBe(0);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 3_600_000);

// A simulator development build (`build.mjs --ios`, as Payload/<App>.app) repacks with --simulator: the new bake in the
// base's executable, ad hoc signed without entitlements, and a device repack of it refused. Its entitlements are linked
// with room and fitted to their size; a repack writes the app's own, so another app's base (a template) gives this id.
test.skipIf(process.platform !== 'darwin')('a simulator build repacks onto a simulator base with --simulator', async () => {
  const { spawnSync } = await import('node:child_process');
  const { cpSync, readdirSync, readFileSync } = await import('node:fs');
  const { basename } = await import('node:path');
  const { createApp } = await import('../../game/new.mjs');
  const { readLinkedSections } = await import('./sections.mjs');
  const root = resolve(import.meta.dir, '../..'), dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-sim-'));
  try {
    const app = resolve(dir, 'simmed');
    createApp(app, { with: ['ios'] });
    (await import('../../scripts/app-shells.mjs')).ensureShells(app);
    const env = { ...process.env, EXACT_EXPERIMENTAL: '1', EXACT_APP_DIR: app, EXACT_FEEDBACK: '0', EXACT_SHOW_SIMULATOR: '0' };
    const run = (script, args) => spawnSync(process.execPath, [resolve(root, script), ...args], { cwd: root, env, encoding: 'utf8', timeout: 1_800_000 });
    const built = run('host/apple/build.mjs', ['--ios', '--no-install', '--json', app]);
    expect(built.status, built.stderr.slice(-4000)).toBe(0);
    const baseBundle = JSON.parse(built.stdout.trim().split('\n').at(-1)).path, base = resolve(dir, 'base.ipa');
    const stage = resolve(dir, 'stage');
    mkdirSync(resolve(stage, 'Payload'), { recursive: true });
    expect(spawnSync('cp', ['-a', baseBundle, resolve(stage, 'Payload/')]).status).toBe(0);
    expect(spawnSync('zip', ['-1', '-qry', base, 'Payload'], { cwd: stage }).status).toBe(0);
    const executable = /<key>CFBundleExecutable<\/key>\s*<string>([^<]+)<\/string>/.exec(readFileSync(resolve(baseBundle, 'Info.plist'), 'utf8'))[1];
    const { textSections } = await import('./sections.mjs');
    const room = textSections(readFileSync(resolve(baseBundle, executable)).subarray(0, 65536)).find(s => s.name === '__entitlements');
    expect(room.room).toBeGreaterThanOrEqual(65536);
    const linked = (bundle) => readLinkedSections(resolve(bundle, executable), { entitlements: '__entitlements' }).entitlements.toString('utf8');
    const baseEntitlements = linked(baseBundle), baseHbc = readFileSync(resolve(baseBundle, 'typescript/app.hbc'));
    writeFileSync(resolve(app, 'app.ts'), readFileSync(resolve(app, 'app.ts'), 'utf8').replace('Hello from ', 'Repacked from '));
    const out = resolve(dir, 'repacked.ipa');
    expect(run('host/apple/repack.mjs', ['--base', base, '--archive', resolve(dir, 'device.ipa'), app]).stderr).toContain('repack refused: the Contract changed what the binary provides (compat.json target)');
    const repacked = run('host/apple/repack.mjs', ['--base', base, '--archive', out, '--simulator', app]);
    expect(repacked.status, repacked.stderr.slice(-4000)).toBe(0);
    expect(repacked.stdout).toContain('repacked from the base');
    const outDir = resolve(dir, 'out');
    expect(spawnSync('unzip', ['-q', out, '-d', outDir]).status).toBe(0);
    const bundle = resolve(outDir, 'Payload', readdirSync(resolve(outDir, 'Payload'))[0]);
    expect(readFileSync(resolve(bundle, 'typescript/app.hbc')).equals(baseHbc)).toBe(false);
    const plist = JSON.parse(spawnSync('plutil', ['-convert', 'json', '-o', '-', resolve(bundle, 'Info.plist')], { encoding: 'utf8' }).stdout);
    expect(plist).toMatchObject({ CFBundleSupportedPlatforms: ['iPhoneSimulator'], DTPlatformName: 'iphonesimulator' });
    expect(linked(bundle)).toBe(baseEntitlements); expect(room.size).toBe(Buffer.byteLength(baseEntitlements));
    expect(JSON.parse(readLinkedSections(resolve(bundle, executable)).compat.toString('utf8')).target).toBe(JSON.parse(readLinkedSections(resolve(baseBundle, executable)).compat.toString('utf8')).target);
    expect(spawnSync('codesign', ['--verify', '--strict', bundle]).status).toBe(0);
    // Another app id, as a template base gives: the executable takes this app's entitlements, and none of the base's id.
    const manifest = JSON.parse(readFileSync(resolve(app, 'app.json'), 'utf8')), id = manifest.app.id;
    writeFileSync(resolve(app, 'app.json'), JSON.stringify({ ...manifest, app: { ...manifest.app, id: `${id}.other` } }, null, 2));
    writeFileSync(resolve(app, 'app.ts'), readFileSync(resolve(app, 'app.ts'), 'utf8').replaceAll(`'${id}'`, `'${id}.other'`));
    const other = run('host/apple/repack.mjs', ['--base', base, '--archive', resolve(dir, 'other.ipa'), '--simulator', app]);
    expect(other.status, other.stderr.slice(-4000)).toBe(0);
    const otherDir = resolve(dir, 'other');
    expect(spawnSync('unzip', ['-q', resolve(dir, 'other.ipa'), '-d', otherDir]).status).toBe(0);
    const otherBundle = resolve(otherDir, 'Payload', readdirSync(resolve(otherDir, 'Payload'))[0]);
    // The whole identity is the other app's: its application identifier and every keychain group, the bare id's too.
    writeFileSync(resolve(dir, 'other-entitlements.plist'), linked(otherBundle));
    const granted = JSON.parse(spawnSync('plutil', ['-convert', 'json', '-o', '-', resolve(dir, 'other-entitlements.plist')], { encoding: 'utf8' }).stdout);
    expect(granted['application-identifier']).toBe(`SIMULATORX.${id}.other`);
    expect(granted['keychain-access-groups']).toEqual([`SIMULATORX.${id}.other`, `${id}.other`]);
    expect(linked(otherBundle)).not.toContain(`>${id}<`);
    // Nor its debug map: a base's names the objects under its own app's build directory, which a full build of this app
    // does not, so the base is built without one and the repack is the full build's executable but for what it fits.
    expect(readFileSync(resolve(otherBundle, executable)).includes(`/${id}/ios-simulator/`)).toBe(false);
    const symbols = spawnSync('nm', ['-ap', resolve(otherBundle, executable)], { encoding: 'utf8', maxBuffer: 1 << 30 });
    expect(symbols.status, symbols.stderr).toBe(0); expect(symbols.stdout).not.toMatch(/ OSO /);
    expect(spawnSync('codesign', ['--verify', '--strict', otherBundle]).status).toBe(0);
    // The sample host (build.mjs --host: ExactHostIOS.app, <id>.host) holds the app's plan, and is not the app.
    const hostStage = resolve(dir, 'host-stage'), host = resolve(dir, 'host.ipa');
    mkdirSync(resolve(hostStage, 'Payload'), { recursive: true });
    expect(spawnSync('cp', ['-a', otherBundle, resolve(hostStage, 'Payload/')]).status).toBe(0);
    expect(spawnSync('plutil', ['-replace', 'CFBundleIdentifier', '-string', `${id}.other.host`, resolve(hostStage, 'Payload', basename(otherBundle), 'Info.plist')]).status).toBe(0);
    expect(spawnSync('zip', ['-1', '-qry', host, 'Payload'], { cwd: hostStage }).status).toBe(0);
    const hosted = run('host/apple/repack.mjs', ['--base', host, '--archive', resolve(dir, 'hosted.ipa'), '--simulator', app]);
    expect([hosted.status, hosted.stderr]).toEqual([3, expect.stringContaining(`the base bundle is ${id}.other.host, not the app its plan names`)]);
    // Repacked in place (the base is the archive): the archive is the repack, and the base is not lost on the way.
    const inPlace = resolve(dir, 'in-place.ipa');
    cpSync(resolve(dir, 'other.ipa'), inPlace);
    const again = run('host/apple/repack.mjs', ['--base', inPlace, '--archive', inPlace, '--simulator', app]);
    expect(again.status, again.stderr.slice(-4000)).toBe(0);
    expect(spawnSync('unzip', ['-tq', inPlace]).status).toBe(0);
    expect(readdirSync(dir).filter(name => name.startsWith('in-place.ipa.'))).toEqual([]);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 3_600_000);

// A package that takes a host event its grant signs (@fixture/invites: cloudkit-share, under device.cloudkit): the full
// build writes CKSharingSupported and ExactHostEvents into Info.plist, and a repack writes them as it does.
test.skipIf(process.platform !== 'darwin')('a repack writes the host events a signed grant lets a package take, as the full build does', async () => {
  const { spawnSync } = await import('node:child_process');
  const { cpSync, readdirSync } = await import('node:fs');
  const root = resolve(import.meta.dir, '../..'), fixture = resolve(root, 'packages/fixtures/invites'), dir = mkdtempSync(resolve(tmpdir(), 'exact-repack-events-'));
  try {
    const app = resolve(dir, 'invitesfixture');
    const env = { ...process.env, EXACT_EXPERIMENTAL: '1', EXACT_APP_DIR: app, EXACT_FEEDBACK: '0', EXACT_SHOW_SIMULATOR: '0', HERMES_LEAN_SYS_OFFLINE: '1' };
    const run = (args, cwd = root) => spawnSync(process.execPath, args, { cwd, env, encoding: 'utf8', timeout: 1_800_000 });
    expect(run([resolve(root, 'scripts/exact.mjs'), 'new', app, '--with', 'ios']).status).toBe(0);
    for (const f of ['app.contract', 'app.ts']) cpSync(resolve(fixture, 'test/fixture', f), resolve(app, f));
    rmSync(resolve(app, 'app.test.contract'), { force: true });
    writeFileSync(resolve(app, 'app.ts'), readFileSync(resolve(app, 'app.ts'), 'utf8').replace('__GRANTS__', 'device.cloudkit'));
    const manifest = JSON.parse(readFileSync(resolve(app, 'package.json'), 'utf8'));
    writeFileSync(resolve(app, 'package.json'), JSON.stringify({ ...manifest, dependencies: { ...manifest.dependencies, '@fixture/invites': `file:${fixture}` } }, null, 2));
    expect(run(['install'], app).status).toBe(0);
    (await import('../../scripts/app-shells.mjs')).ensureShells(app);
    const built = run([resolve(root, 'host/apple/build.mjs'), '--ios', '--no-install', '--json', app]);
    expect(built.status, built.stderr.slice(-4000)).toBe(0);
    const baseBundle = JSON.parse(built.stdout.trim().split('\n').at(-1)).path, stage = resolve(dir, 'stage'), base = resolve(dir, 'base.ipa');
    mkdirSync(resolve(stage, 'Payload'), { recursive: true });
    expect(spawnSync('cp', ['-a', baseBundle, resolve(stage, 'Payload/')]).status).toBe(0);
    expect(spawnSync('zip', ['-1', '-qry', base, 'Payload'], { cwd: stage }).status).toBe(0);
    const repacked = run([resolve(root, 'host/apple/repack.mjs'), '--base', base, '--archive', resolve(dir, 'out.ipa'), '--simulator', app]);
    expect(repacked.status, repacked.stderr.slice(-4000)).toBe(0);
    expect(spawnSync('unzip', ['-q', resolve(dir, 'out.ipa'), '-d', resolve(dir, 'out')]).status).toBe(0);
    const plist = (bundle) => JSON.parse(spawnSync('plutil', ['-convert', 'json', '-o', '-', resolve(bundle, 'Info.plist')], { encoding: 'utf8' }).stdout);
    const events = ({ CKSharingSupported, ExactHostEvents }) => ({ CKSharingSupported, ExactHostEvents });
    expect(events(plist(baseBundle))).toEqual({ CKSharingSupported: true, ExactHostEvents: ['cloudkit-share'] });
    expect(events(plist(resolve(dir, 'out/Payload', readdirSync(resolve(dir, 'out/Payload'))[0])))).toEqual(events(plist(baseBundle)));
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 3_600_000);
