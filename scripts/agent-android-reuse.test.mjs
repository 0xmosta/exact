import { expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { createHash, X509Certificate } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { androidJavaEnv, androidSdk, androidSdkPackages, zipEntry } from './agent-android.mjs';
import { ANDROID_TARGET, androidHermesDir, androidToolchainEnv } from './android-abi.mjs';
import { PINNED_RUST, hermesBundle } from './app.mjs';
import { takeLock } from '../host/web/build-lock.mjs';

const sdk = androidSdk(), java = androidJavaEnv(process.env), packages = androidSdkPackages();
const tools = dirname(resolve(sdk, packages.find(pkg => pkg.id.startsWith('build-tools;')).path));
const root = resolve(import.meta.dir, '..');
let toolchain;
try {
  const targets = spawnSync('rustup', ['target', 'list', '--installed', '--toolchain', PINNED_RUST], { encoding: 'utf8' });
  if (targets.stdout?.split('\n').includes(ANDROID_TARGET) && androidHermesDir() && hermesBundle().installed) toolchain = androidToolchainEnv();
} catch { /* No Android toolchain on this builder. */ }
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

test.skipIf(process.platform === 'win32' || !java || !toolchain || !packages.every(pkg => existsSync(resolve(sdk, pkg.path))))(
  'two signed Android releases reuse the Cargo host and package their own identity and plan', () => {
    // Keep the app path and Cargo target stable so repeated runs reuse the cross-compiled dependencies.
    const cache = resolve(process.env.CARGO_TARGET_DIR ?? resolve(root, 'target'), 'android-release-reuse-test');
    mkdirSync(cache, { recursive: true });
    const unlock = takeLock(resolve(cache, 'fixture.lock'), { waitMs: Infinity });
    const dir = mkdtempSync(resolve(tmpdir(), 'exact-android-reuse-'));
    try {
      const app = resolve(cache, 'app');
      mkdirSync(app, { recursive: true });
      writeFileSync(resolve(app, 'package.json'), JSON.stringify({name: 'release-reuse-fixture', private: true}));
      writeFileSync(resolve(app, 'app.ts'), "export const grants = '';\nexport const answer = () => { throw new Error('no sources'); };\n");
      const env = { ...java, ANDROID_HOME: sdk, CARGO_TARGET_DIR: resolve(cache, 'target'),
        EXACT_KEYSTORE: resolve(dir, 'upload.p12'), EXACT_KEY_ALIAS: 'upload', EXACT_KEYSTORE_PASSWORD: 'test-only',
        EXACT_KEY_PASSWORD: 'test-only', EXACT_UPDATE_TRUST: 'production' };
      const run = (exe, args, buildEnv = env) => {
        const r = spawnSync(exe, args, { cwd: root, env: buildEnv, encoding: 'utf8', maxBuffer: 32 << 20 });
        expect(r.status, r.error?.message ?? r.stderr + r.stdout).toBe(0);
        return r;
      };
      const keytool = env.JAVA_HOME ? resolve(env.JAVA_HOME, 'bin/keytool') : 'keytool';
      const key = ['-keystore', env.EXACT_KEYSTORE, '-storepass:env', 'EXACT_KEYSTORE_PASSWORD', '-alias', env.EXACT_KEY_ALIAS];
      run(keytool, ['-genkeypair', ...key, '-keyalg', 'RSA', '-dname', 'CN=Exact fixture']);
      const certificate = new X509Certificate(run(keytool, ['-exportcert', ...key, '-rfc']).stdout);
      const llvm = dirname(toolchain.AR_aarch64_linux_android);
      const build = (id, label) => {
        writeFileSync(resolve(app, 'app.json'), JSON.stringify({name: 'Reuse fixture', app: { name: 'Reuse fixture', id },
          host: { android: {} }, deploy: { store: { android: '0' } }}));
        writeFileSync(resolve(app, 'app.contract'), `component Home\n  view\n    text "${label}"\n`);
        const receipts = resolve(dir, id);
        const built = run(process.execPath, ['scripts/agent-android.mjs', 'build', app, '--apk', '--release', '--split-bake', '--json'],
          {...env, EXACT_BAKE_OUTPUT: receipts});
        const {path} = JSON.parse(built.stdout.trim().split('\n').at(-1));
        const verified = run(resolve(tools, 'apksigner'), ['verify', '--print-certs', path]);
        expect(verified.stdout).toContain(`certificate SHA-256 digest: ${sha256(certificate.raw)}`);
        expect(run(resolve(tools, 'aapt2'), ['dump', 'packagename', path]).stdout.trim()).toBe(id);
        const apk = readFileSync(path), entry = name => zipEntry(apk, 'lib/arm64-v8a/' + name);
        const host = entry('libexactcanvas.so'), image = entry('libexactbaked.so');
        expect(host).not.toBeNull();
        expect(image).not.toBeNull();
        const imagePath = resolve(dir, 'libexactbaked.so');
        writeFileSync(imagePath, image);
        const [elf] = JSON.parse(run(resolve(llvm, 'llvm-readelf'), ['--elf-output-style=JSON', '--program-headers', '--dyn-syms', imagePath]).stdout);
        const blob = name => {
          const symbol = elf.DynamicSymbols.find(({Symbol}) => Symbol.Name.Name === name).Symbol;
          const {ProgramHeader: segment} = elf.ProgramHeaders.find(({ProgramHeader: s}) => s.Type.Name === 'PT_LOAD'
            && s.VirtualAddress <= symbol.Value && symbol.Value < s.VirtualAddress + s.FileSize);
          const offset = segment.Offset + symbol.Value - segment.VirtualAddress;
          const length = Number(image.readBigUInt64LE(offset));
          return image.subarray(offset + 16, offset + 16 + length);
        };
        const plan = blob('exact_app_plan'), receipt = JSON.parse(blob('exact_compat_json'));
        expect(receipt).toMatchObject({inputs: {app: id}, embedded: {trust: 'production', plan: {bytes: plan.length, sha256: sha256(plan)}}});
        expect(plan.includes(label)).toBe(true);
        return {host: sha256(host), image: sha256(image), report: built.stderr};
      };
      const first = build('dev.exact.first', 'Release One');
      const second = build('dev.exact.second', 'Release Two');
      expect(second.report).toContain(`exact android ${ANDROID_TARGET}: production native host reused`);
      expect(second.report).not.toContain('production native host compiled');
      expect(second.host).toBe(first.host);
      expect(second.image).not.toBe(first.image);
    } finally {
      rmSync(dir, { recursive: true, force: true });
      unlock();
    }
  }, 900_000);
