// What a lock refresh starts Cargo from (scripts/app-shells.mjs `seedLock`, `lockShells`; LLP 1153.003 D1.4, D5.1).
import { test } from 'bun:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, resolve } from 'node:path';
import { CRATES_IO, GPU_LOCK, lockShells, outsideExact2, seedLock } from './app-shells.mjs';
import { directoryRegistry } from './test-workspace.mjs';

test.skipIf(process.platform === 'win32')('lock resolution keeps the checkout lease and releases the refresh lock (#3684)', () => {
  const dir = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-lock-scope-')));
  const write = (file, text, options) => writeFileSync(resolve(dir, file), text, options);
  const moduleUrl = new URL('./app-shells.mjs', import.meta.url).href;
  const lockUrl = new URL('../host/web/build-lock.mjs', import.meta.url).href;
  const quote = value => "'" + value.replaceAll("'", "'\\''") + "'";
  try {
    const derived = 'version = 4\n# the derived lock\n';
    const workspace = resolve(dir, '.exact/shells');
    write('app.contract', '');
    write('Cargo.lock', derived);
    write('cargo', `#!/bin/sh\nexec ${quote(process.execPath)} ${quote(resolve(dir, 'probe.mjs'))} "$@"\n`, { mode: 0o755 });
    write('probe.mjs', `
      import assert from 'node:assert/strict';
      import { readFileSync } from 'node:fs';
      import { lockHeld } from ${JSON.stringify(lockUrl)};
      const [verb, ...flags] = process.argv.slice(2);
      assert.equal(readFileSync('Cargo.lock', 'utf8'), ${JSON.stringify(derived)});
      assert.ok(flags.includes('--locked'));
      if (verb === 'metadata') {
        assert.ok(lockHeld('../shells.use.lock', { exclusive: true }));
        assert.ok(!lockHeld('../shells.refresh.lock', { exclusive: true }));
        process.stdout.write('{}');
      } else {
        assert.equal(verb, 'update');
        assert.ok(flags.includes('--workspace'));
        if (flags.includes('--offline')) {
          console.error('no matching package named example found in the offline mode');
          process.exit(1);
        }
      }
    `);
    const driver = `
      import assert from 'node:assert/strict';
      import { readFileSync, rmSync } from 'node:fs';
      import { settleLock } from ${JSON.stringify(moduleUrl)};
      import { resolveApp } from ${JSON.stringify(new URL('./app.mjs', import.meta.url).href)};
      import { lockHeld } from ${JSON.stringify(lockUrl)};
      const users = [resolveApp(process.cwd()), resolveApp(process.cwd())];
      for (const app of users) assert.equal(app.workspace, ${JSON.stringify(workspace)});
      const active = () => lockHeld('.exact/shells.use.lock', { exclusive: true });
      users[0].releaseRust();
      assert.ok(active());
      users[1].releaseRust();
      assert.ok(!active());
      rmSync('Cargo.lock');
      settleLock(process.cwd(), ${JSON.stringify(workspace)}, undefined, { metadata: false });
      assert.equal(readFileSync(${JSON.stringify(resolve(workspace, 'Cargo.lock'))}, 'utf8'), ${JSON.stringify(derived)});
    `;
    const result = spawnSync(process.execPath, ['-e', driver], {
      cwd: dir, env: { ...process.env, PATH: dir + delimiter + process.env.PATH, CARGO_NET_OFFLINE: 'false' }, encoding: 'utf8',
    });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.match(result.stderr, /check its existing lock .*cargo update --workspace --locked/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// The registry holds exact2's version of each package, at exact2's checksum, and a later one, which Cargo takes
// for a package no lock holds: only the seed decides between them.
test("a refresh of an app's lock or its GPU lock takes exact2's version of a package new to it, whatever source it holds that name from", () => {
  const sdk = Bun.TOML.parse(readFileSync(resolve(import.meta.dir, '../Cargo.lock'), 'utf8')).package;
  const byName = Map.groupBy(sdk, pkg => pkg.name);
  const [arrives, copied, featured] = sdk.filter(pkg => pkg.source === CRATES_IO && pkg.checksum
    && byName.get(pkg.name).length === 1 && !pkg.dependencies?.length
    && /^\d+\.\d+\.\d+$/.test(pkg.version) && !pkg.version.startsWith('0.0.'));
  const [gpu] = byName.get('exact-gpu');
  assert.ok(featured && !gpu.source, "exact2's lock has three registry packages of one version and no dependencies, and exact-gpu by path");
  const later = version => version.replace(/\d+$/, patch => Number(patch) + 1);

  const dir = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-app-lock-')));
  const envKeys = ['CARGO_HOME', 'CARGO_NET_OFFLINE', 'CARGO_RESOLVER_LOCKFILE_PATH'];
  const previous = envKeys.map(key => process.env[key]);
  try {
    const { env, manifest, publish } = directoryRegistry(dir);
    for (const key of envKeys.slice(0, 2)) process.env[key] = env[key];
    delete process.env.CARGO_RESOLVER_LOCKFILE_PATH;
    for (const { name, version, checksum } of [arrives, copied, featured]) publish(name, version, '', checksum);
    publish(arrives.name, later(arrives.version));
    publish(copied.name, later(copied.version));
    publish(featured.name, later(featured.version), '\n[features]\nextra = []\n');
    // exact-gpu from the registry, which exact2 holds by path: its lock does not hold this one, so the app captures a lock.
    publish('exact-gpu', gpu.version);

    for (const file of ['Cargo.lock', GPU_LOCK]) {
      const workspace = resolve(dir, `${file}.workspace`), member = resolve(workspace, 'member');
      const pathCrate = resolve(workspace, 'path-crate'), captured = resolve(dir, file);
      mkdirSync(member, { recursive: true });
      mkdirSync(pathCrate);
      writeFileSync(resolve(workspace, 'Cargo.toml'), '[workspace]\nmembers = ["member"]\nresolver = "2"\n');
      writeFileSync(resolve(member, 'lib.rs'), '');
      writeFileSync(resolve(pathCrate, 'lib.rs'), '');
      writeFileSync(resolve(pathCrate, 'Cargo.toml'), manifest(copied.name, copied.version));
      // The captured lock holds `copied` at exact2's version from a path, and exact-gpu from the registry.
      const held = manifest('exact-lock-fixture-app', '0.1.0')
        + `[dependencies]\nexact-gpu = "${gpu.version}"\nlocal-copy = { package = "${copied.name}", path = "../path-crate" }\n`;
      const depends = (dependencies = '') => writeFileSync(resolve(member, 'Cargo.toml'), held + dependencies);
      depends();
      assert.match(lockShells(dir, workspace, captured), /captured \(\d+ packages\); commit it$/, file);

      const registry = `${arrives.name} = "${arrives.version}"\n${copied.name} = "${copied.version}"\n`;
      depends(registry);
      assert.equal(lockShells(dir, workspace, captured), `${captured}: resolved\n${copied.name} ${copied.version} (path) → ${copied.version}, ${copied.version} (path)\nadded ${arrives.name} ${arrives.version}`);
      const text = readFileSync(captured, 'utf8'), packages = Bun.TOML.parse(text).package;
      assert.deepEqual(Object.fromEntries(packages.filter(pkg => pkg.source === CRATES_IO).map(pkg => [pkg.name, pkg.version])),
        { 'exact-gpu': gpu.version, [arrives.name]: arrives.version, [copied.name]: copied.version }, file);
      assert.deepEqual(packages.filter(pkg => !pkg.source).map(pkg => pkg.name).sort(), ['exact-lock-fixture-app', copied.name].sort(), file);
      assert.equal(lockShells(dir, workspace, captured), `${captured}: current; no changes`);
      assert.equal(readFileSync(captured, 'utf8'), text, file);
      // A checkout's CRLF is not a change.
      const crlf = text.replaceAll('\n', '\r\n');
      writeFileSync(captured, crlf);
      assert.equal(lockShells(dir, workspace, captured), `${captured}: current; no changes`);
      assert.equal(readFileSync(captured, 'utf8'), crlf, file);
      writeFileSync(captured, text);

      // exact2's version holds as a captured one does: Cargo refuses a feature it lacks, the refusal says whose
      // version that is, and requiring the version that has the feature takes it.
      depends(`${registry}${featured.name} = { version = "${featured.version}", features = ["extra"] }\n`);
      assert.throws(() => lockShells(dir, workspace, captured), error => error.message.startsWith(`could not resolve ${captured}: `)
        && error.message.includes(`(locked to ${featured.version})`)
        && error.message.endsWith(`is ${file}'s or, for a package new to it, exact2's. Where that version lacks what a manifest asks of it (a feature, say), require a version that has it.`));
      assert.equal(readFileSync(captured, 'utf8'), text, file);
      assert.equal(readFileSync(resolve(workspace, 'Cargo.lock'), 'utf8'), text, file);
      depends(`${registry}${featured.name} = { version = "${later(featured.version)}", features = ["extra"] }\n`);
      assert.equal(lockShells(dir, workspace, captured), `${captured}: resolved\nadded ${featured.name} ${later(featured.version)}`);

      // A lock Cargo's configuration keeps elsewhere is refused, not read from the workspace as if resolved.
      const resolved = readFileSync(captured, 'utf8');
      process.env.CARGO_RESOLVER_LOCKFILE_PATH = resolve(dir, 'elsewhere', 'Cargo.lock');
      assert.throws(() => lockShells(dir, workspace, captured), /^Error: could not resolve .* keeps the lock elsewhere \(`resolver\.lockfile-path`, CARGO_RESOLVER_LOCKFILE_PATH\)/);
      delete process.env.CARGO_RESOLVER_LOCKFILE_PATH;
      assert.equal(readFileSync(captured, 'utf8'), resolved, file);
      assert.equal(readFileSync(resolve(workspace, 'Cargo.lock'), 'utf8'), resolved, file);
    }
  } finally {
    for (const [index, key] of envKeys.entries()) {
      if (previous[index] === undefined) delete process.env[key];
      else process.env[key] = previous[index];
    }
    rmSync(dir, { recursive: true, force: true });
  }
}, 120_000);

const block = (name, version, source = CRATES_IO, dependencies = []) => [
  '[[package]]', `name = "${name}"`, `version = "${version}"`,
  ...(source ? [`source = "${source}"`] : []),
  ...(dependencies.length ? ['dependencies = [', ...dependencies.map(dep => ` "${dep}",`), ']'] : []),
].join('\n');
const unused = '[[patch.unused]]\nname = "unused"\nversion = "1.0.0"\n';
const lock = (...blocks) => `version = 4\n\n${blocks.join('\n\n')}\n\n${unused}`;
const git = 'git+https://example.test/fixture', revision = `#${'a'.repeat(40)}`;

test('a seeded lock names each dependency\'s package where a name has two versions, two sources, or both', () => {
  const own = lock(
    block('app', '1.0.0', '', ['width', 'font', 'gpu', 'glyph', 'missing']),
    block('width', '1.1.0'),
    block('font', '1.0.0', git + revision),
    block('gpu', '1.0.0'),
    block('glyph', '1.0.0', git + revision),
    block('paint', '1.1.0'),
    block('tool', '1.0.5', `${git}-tool#${'b'.repeat(40)}`),
    block('local', '1.1.0', ''),
    block('local', '1.2.0', ''),
  );
  const from = lock(
    block('sdk', '1.0.0', '', ['width 1.0.0', 'width 2.0.0', 'font', 'gpu', 'glyph', 'paint 1.0.0', `paint 1.0.0 (${CRATES_IO})`,
      `tool 1.0.0 (${git}-tool)`, `tool 1.0.0 (${CRATES_IO})`, 'local', 'pinned']),
    block('width', '1.0.0'),
    block('width', '2.0.0'),
    block('font', '2.0.0'),
    block('gpu', '1.0.0', ''),
    block('glyph', '1.0.0'),
    block('paint', '1.0.0', ''),
    block('paint', '1.0.0'),
    block('tool', '1.0.0', `${git}-tool${revision}`),
    block('tool', '1.0.0'),
    block('local', '1.1.0', ''),
    block('pinned', '1.0.0', `${git}-pinned${revision}`),
  );
  const crlf = text => text.replaceAll('\n', '\r\n');
  const seeded = seedLock(crlf(own), crlf(from));
  assert.doesNotMatch(seeded, /\r/);
  const packages = Bun.TOML.parse(seeded).package, dependencies = name => packages.find(pkg => pkg.name === name).dependencies;
  // A held version stays (width 1.1.0, paint 1.1.0), as does a held revision of a git source (tool 1.0.5), which an
  // entry names without the revision, and an entry keeps the very package it named where the lock holds it (local 1.1.0).
  assert.deepEqual(dependencies('app'), ['width 1.1.0', 'font 1.0.0', `gpu 1.0.0 (${CRATES_IO})`, `glyph 1.0.0 (${git})`, 'missing']);
  assert.deepEqual(dependencies('sdk'),
    ['width 1.1.0', 'width 2.0.0', 'font 2.0.0', 'gpu 1.0.0', `glyph 1.0.0 (${CRATES_IO})`, 'paint 1.0.0', 'paint 1.1.0',
      'tool 1.0.5', 'tool 1.0.0', 'local 1.1.0', 'pinned']);
  assert.deepEqual(packages.filter(pkg => pkg.name === 'tool').map(pkg => pkg.source), [`${git}-tool#${'b'.repeat(40)}`, CRATES_IO]);
  assert.equal(packages.find(pkg => pkg.name === 'pinned').source, `${git}-pinned${revision}`);
  // The packages stay ahead of the lock's other table, so the seeded lock seeds another with all of them.
  assert.ok(seeded.lastIndexOf('[[package]]') < seeded.indexOf('[[patch.unused]]'));
  assert.equal(seeded.split(unused).length, 2);
  assert.equal(Bun.TOML.parse(seedLock(lock(block('game', '1.0.0', '')), seeded)).package.length, packages.length + 1);
});

test('a lock that lacks nothing of the seed is returned as it was', () => {
  const own = lock(block('kept', '1.1.0'));
  assert.equal(seedLock(own, lock(block('kept', '1.0.0'))), own);
});

test('a registry package exact2\'s lock does not hold is outside it though a path package has its name', () => {
  const sdk = lock(block('shared', '1.0.0'));
  const own = lock(block('app', '1.0.0', ''), block('shared', '2.0.0', ''), block('shared', '1.0.1'), block('held', '1.0.0', ''));
  assert.deepEqual(outsideExact2(own, sdk), [`shared 1.0.1 ${CRATES_IO}`]);
});
