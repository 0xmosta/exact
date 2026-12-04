import { afterEach, test } from 'bun:test';
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { appManifestDigest, publicFileCards } from '../host/web/serve.mjs';
import { checkWarnings, typeDiagnostics } from './app-cli.mjs';
import { claimPort } from './port-lock.mjs';
import { loopWebDist } from './web-build.mjs';
import { modulesMissing, modulesRefusal } from './paths.mjs';
import { createApp } from '../game/new.mjs';
import { ROOT, hostTriple } from './tools.mjs';
import { spawnOwned, stopAll } from './test-children.mjs';

afterEach(() => stopAll());

test('native live reload finds the wasm loop and honors explicit plan and dist paths', async () => {
  const { devPlan } = await import('./exact.mjs');
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-live-plan-'));
  const app = { dir, target: resolve(dir, 'target'), id: 'test.live', displayName: 'Live', manifest: {} };
  const previous = { EXACT_WEB_DIST: process.env.EXACT_WEB_DIST, EXACT_DEV_PLAN: process.env.EXACT_DEV_PLAN };
  try {
    delete process.env.EXACT_WEB_DIST; delete process.env.EXACT_DEV_PLAN;
    const dist = loopWebDist(app, 'wasm'), plan = Buffer.alloc(36 + app.id.length);
    plan.write('EXPL'); plan.writeUInt32LE(app.id.length, 32); plan.write(app.id, 36);
    mkdirSync(dist, { recursive: true });
    for (const file of ['app.wasm', 'glue.js', 'navigation.js', 'index.html', 'manifest.json']) writeFileSync(resolve(dist, file), 'fixture');
    writeFileSync(resolve(dist, 'app.plan'), plan);
    writeFileSync(resolve(dist, 'exact.json'), JSON.stringify({ exact: 1, app: { id: app.id, name: app.displayName }, plan: { url: './app.plan', bytes: plan.length, sha256: createHash('sha256').update(plan).digest('hex') } }));
    writeFileSync(resolve(dist, '.exact-build.json'), JSON.stringify({ exactBuild: 1, app: { id: app.id, name: app.displayName }, manifestSha256: appManifestDigest(app), files: await publicFileCards(dist) }));
    assert.equal((await devPlan(app)).path, resolve(dist, 'app.plan'));
    process.env.EXACT_WEB_DIST = resolve(dir, 'explicit-dist');
    assert.equal((await devPlan(app)).path, null);
    assert.match((await devPlan(app)).why, /explicit-dist/);
    process.env.EXACT_WEB_DIST = dist;
    assert.equal((await devPlan(app)).path, resolve(dist, 'app.plan'));
    process.env.EXACT_DEV_PLAN = resolve(dir, 'explicit.plan');
    assert.equal((await devPlan(app)).path, process.env.EXACT_DEV_PLAN);
  } finally {
    for (const [name, value] of Object.entries(previous)) { if (value === undefined) delete process.env[name]; else process.env[name] = value; }
    rmSync(dir, { recursive: true, force: true });
  }
});

function inDir(body) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-types-'));
  try { return body(dir); } finally { rmSync(dir, { recursive: true, force: true }); }
}

test('refreshTypes keeps canvas types regardless of how app.ts exports drawing', async () => {
  const { refreshTypes } = await import('./exact.mjs');
  inDir(dir => {
    writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    text "Ready"\n');
    const types = resolve(dir, 'app.contract.d.ts');
    let expected;
    for (const declaration of ["export * from './optional';", 'export var draw;', 'export const { draw } = made;', '// export const draw', 'export {};']) {
      writeFileSync(resolve(dir, 'app.ts'), declaration);
      refreshTypes(dir, undefined, { quiet: true });
      const text = readFileSync(types, 'utf8');
      // Whole, wherever it sits: the language model's tool types follow it (9bbf8784c).
      assert.ok(text.includes(readFileSync(resolve(import.meta.dir, '../canvas/types.d.ts'), 'utf8')), declaration);
      expected ??= text;
      assert.equal(text, expected);
      const written = statSync(types).mtimeMs;
      assert.equal(refreshTypes(dir, undefined, { quiet: true }), false);
      assert.equal(statSync(types).mtimeMs, written);
    }
  });
});

// LLP 1116.001 D4.5: `exact contract build` of an app's app.contract rewrites the types its app.ts imports
// when a source's signature changed, and only then, saying so in one line on stderr (under `--json`, nothing on
// stderr: the array is the whole reply); `contract types` agrees.
test('contract build regenerates app.contract.d.ts when a signature changed, and only then', () => inDir(dir => {
  const contract = (shape) => `shape Greeting\n  text: string\n${shape}\ncomponent App\n  resource greeting = greeting("x") as shape Greeting\n  view\n    text greeting.text\n`;
  writeFileSync(resolve(dir, 'app.contract'), contract(''));
  writeFileSync(resolve(dir, 'app.ts'), "export const appId = 'com.example.types';\n");
  const exact = (...args) => spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), ...args], { cwd: dir, encoding: 'utf8', timeout: 600_000 });
  const build = () => exact('contract', 'build', 'app.contract');
  const json = () => exact('contract', 'build', 'app.contract', '--json');
  const types = resolve(dir, 'app.contract.d.ts');
  let r = json();
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout, '[]\n', 'the build\'s reply is one JSON value');
  assert.equal(r.stderr, '', 'and the whole of it');
  assert.ok(existsSync(resolve(dir, 'app.contract.d.ts')), 'written all the same');
  rmSync(resolve(dir, 'app.contract.d.ts'));
  r = build();
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stderr, /^app\.contract\.d\.ts: written \(the types app\.ts imports\)$/m);
  assert.equal(readFileSync(types, 'utf8'), exact('contract', 'types', 'app.contract').stdout, 'what contract types prints');
  const written = statSync(types).mtimeMs;
  r = build();
  assert.doesNotMatch(r.stderr, /app\.contract\.d\.ts/, 'nothing changed, nothing said');
  assert.equal(statSync(types).mtimeMs, written, 'nor written');
  writeFileSync(resolve(dir, 'app.contract'), contract('  count: number\n'));
  r = build();
  assert.match(r.stderr, /^app\.contract\.d\.ts: regenerated, since a source's signature changed/m);
  assert.match(readFileSync(types, 'utf8'), /"count": T\d+;/);
  // A build that fails leaves the types as they were; another file than app.contract never writes them.
  writeFileSync(resolve(dir, 'app.contract'), 'not a contract');
  assert.notEqual(build().status, 0);
  assert.match(readFileSync(types, 'utf8'), /"count"/);
  writeFileSync(resolve(dir, 'other.contract'), contract(''));
  assert.doesNotMatch(exact('contract', 'build', 'other.contract').stderr, /app\.contract\.d\.ts/);
  // In an app's directory (an app.json beside it) the build type-checks app.ts as every host's build does,
  // its report on stderr, or under `--json` in the array; outside one (above) it does not.
  writeFileSync(resolve(dir, 'app.contract'), contract(''));
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Types', app: { id: 'com.example.types', name: 'Types' } }));
  writeFileSync(resolve(dir, 'app.ts'), "export const appId: number = 'com.example.types';\n");
  r = build();
  assert.equal(r.status, 1, r.stderr);
  assert.match(r.stderr, /app\.ts\(1,14\): error TS2322/);
  r = json();
  assert.equal(r.status, 1, r.stderr);
  assert.equal(r.stderr, '');
  // One diagnostic per TypeScript error (the fixture's app.ts also lacks the exports the entry reads).
  const error = JSON.parse(r.stdout).find((d) => d.file === 'app.ts');
  assert.deepEqual({ ...error, message: undefined }, { id: 'typescript-TS2322', severity: 'error', message: undefined, file: 'app.ts', line: 1, col: 14, end_col: 14, related: [] });
  assert.match(error.message, /not assignable to type 'number'/);
  // Unsaved text (`--stdin`, issue #21) is the compiler's reply alone: no types are written from it, and app.ts is
  // not checked against types no file holds.
  const saved = readFileSync(types, 'utf8');
  // `--stdin-as`, the unsaved text of a file the source uses, is the same, wherever the flag is put.
  for (const unsaved of [['app.contract', '--stdin'], ['app.contract', '--stdin-as', 'app.contract'], ['--stdin-as', 'app.contract', 'app.contract']]) {
    r = spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', '--json', ...unsaved], { cwd: dir, input: contract('  extra: number\n'), encoding: 'utf8', timeout: 600_000 });
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual([r.stdout, r.stderr], ['[]\n', ''], unsaved.join(' '));
    assert.equal(readFileSync(types, 'utf8'), saved);
  }
}), 600_000); // The first call may compile the compiler.

const refusedContract = `component App
  view
    column
      Notes()

component Notes
  state kind = "markdown"
  view
    textarea markup=kind aria-label="Notes"
`;

function buildContract(dir, args, input) {
  return spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', ...args], { cwd: dir, input, encoding: 'utf8', timeout: 600_000 });
}

function assertWebRefusal(result, file) {
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.equal(result.stderr, '');
  const diagnostics = JSON.parse(result.stdout);
  assert.deepEqual(diagnostics.map(({ id, severity, file, line, col }) => ({ id, severity, file, line, col })),
    [{ id: 'web-target', severity: 'error', file, line: 9, col: 5 }]);
  assert.match(diagnostics[0].message, /^a dynamic `markup` on a text field is not in the JS target/);
}

test('a row the JS target refuses fails contract build for an app with app.ts, one without, and a named entry', () => {
  const typed = { 'app.json': '{"name":"Notes","app":{"id":"test.notes","name":"Notes"}}', 'app.ts': "export const grants = '';\n" };
  // The named entry is beside an app whose own build passes: the refusal is the entry's, and the app is not checked for it.
  const beside = { ...typed, 'app.contract': 'component App\n  view\n    text "Ready"\n' };
  for (const [file, others] of [['app.contract', typed], ['app.contract', {}], ['notes.contract', beside]]) inDir(dir => {
    for (const [name, body] of Object.entries({ ...others, [file]: refusedContract })) writeFileSync(resolve(dir, name), body);
    const text = buildContract(dir, [file]);
    assert.equal(text.status, 1, text.stdout + text.stderr);
    assert.ok(text.stderr.includes(`${file}:9:5 [web-target]`), text.stderr);
    assertWebRefusal(buildContract(dir, [file, '--json']), file);
  });
}, 600_000);

test('contract build finds its source after a flag that takes a value', () => inDir(dir => {
  const file = resolve(dir, 'app.contract'), args = ['--surface', 'gui', '--json', 'app.contract'];
  writeFileSync(resolve(dir, 'app.json'), '{"name":"Notes","app":{"id":"test.notes","name":"Notes"}}');
  writeFileSync(file, 'component App\n  view\n    text "Ready"\n');
  // (Its stderr is not read: this build may be the one that compiles the JS target's compiler, and says so.)
  const ready = buildContract(dir, args);
  assert.deepEqual([ready.status, ready.stdout], [0, '[]\n'], ready.stderr);
  writeFileSync(file, refusedContract);
  assertWebRefusal(buildContract(dir, args), 'app.contract');
}), 600_000);

// POSIX follows a link before a later `..`, so `link/../notes.contract` is the file beside the link's target.
test.skipIf(process.platform === 'win32')('the JS target check reads the file the compiler read, through a link and then `..`', () => inDir(dir => {
  mkdirSync(resolve(dir, 'real/inner'), { recursive: true });
  symlinkSync(resolve(dir, 'real/inner'), resolve(dir, 'link'));
  writeFileSync(resolve(dir, 'real/notes.contract'), refusedContract);
  assertWebRefusal(buildContract(dir, ['link/../notes.contract', '--json']), 'notes.contract');
}), 600_000);

test('contract build does not compile unsaved text, a terminal plan, a widget or a game for the JS target', () => {
  const passes = (dir, args, input) => {
    const result = buildContract(dir, [...args, '--json'], input);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.deepEqual([result.stdout, result.stderr], ['[]\n', '']);
  };
  inDir(dir => {
    writeFileSync(resolve(dir, 'app.contract'), refusedContract);
    writeFileSync(resolve(dir, 'terminal.contract'), refusedContract);
    passes(dir, ['--stdin', 'app.contract'], refusedContract);
    passes(dir, ['--stdin-as', 'app.contract', 'app.contract'], refusedContract);
    passes(dir, ['--surface', 'terminal', '-o', 'terminal.plan', 'app.contract']);
    passes(dir, ['terminal.contract']);
  });
  inDir(dir => {
    mkdirSync(resolve(dir, 'logic/src'), { recursive: true });
    writeFileSync(resolve(dir, 'logic/src/lib.rs'), `impl Game for Fixture { const ID: &'static str = "fixture-game"; }`);
    writeFileSync(resolve(dir, 'app.contract'), refusedContract);
    passes(dir, ['app.contract']);
  });
  inDir(dir => {
    writeFileSync(resolve(dir, 'app.contract'), refusedContract + '\nshape Props\n  title: string\ncomponent Card\n  props\n    title: string\n  view\n    text title\n');
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({
      name: 'Notes', app: { id: 'test.notes', name: 'Notes' },
      widgets: [{ kind: 'card', families: ['systemSmall'], component: 'Card', props: 'Props', refresh: 'refreshCard', preview: { title: 'Notes' } }],
    }));
    passes(dir, ['--entry', 'card', '-o', 'card.plan', 'app.contract']);
    assert.ok(existsSync(resolve(dir, 'card.plan')));
  });
}, 600_000);

const backendApp = dir => {
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Backend', app: { id: 'test.backend', name: 'Backend' } }));
  writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    text "Ready"\n');
  writeFileSync(resolve(dir, 'app.ts'), "export const grants = ''; export const answer = () => 'Ready';\n");
};

test('backend refusals identify the selection before the TypeScript check', () => inDir(dir => {
  backendApp(dir);
  const root = resolve(import.meta.dir, '..'), origin = 'https://backend.example';
  writeFileSync(resolve(dir, 'exact.mjs'), `import {run} from ${JSON.stringify(resolve(root, 'scripts/app-cli.mjs'))};
process.exit(await run({dir: import.meta.dir, name: 'backend', exact2: ${JSON.stringify(root)}, args: process.argv.slice(2)}));`);
  const base = { ...process.env, EXACT_APP_DIR: dir, EXACT_FEEDBACK: '0' };
  delete base.EXACT_BACKEND_ORIGIN; delete base.EXACT_BACKEND_PROVENANCE;
  mkdirSync(resolve(dir, '.exact'));
  for (const selector of ['EXACT_BACKEND_ORIGIN', '.exact/backend-origin', '--backend', 'verify --backend']) {
    rmSync(resolve(dir, '.exact/backend-origin'), { force: true });
    const env = { ...base };
    if (selector === 'EXACT_BACKEND_ORIGIN') env.EXACT_BACKEND_ORIGIN = origin;
    if (selector === '.exact/backend-origin') writeFileSync(resolve(dir, '.exact/backend-origin'), origin);
    const args = selector === '--backend'
      ? [resolve(dir, 'exact.mjs'), 'agent', 'web', '--backend', origin, 'tree']
      : selector === 'verify --backend' ? ['scripts/verify.mjs', 'web', '--app', dir, '--backend', origin]
      : ['host/web-js/build.mjs', 'backend', '--check', '--out', resolve(dir, 'dist')];
    const r = spawnSync(process.execPath, args, { cwd: root, env, encoding: 'utf8', timeout: 300_000 });
    const report = r.stdout + r.stderr;
    assert.equal(r.status, 1, report);
    assert.ok(report.includes(`error [backend-selection]: ${selector === 'verify --backend' ? '--backend' : selector}:`), report);
    assert.match(report, /const origin/);
    assert.match(report, /import\.meta\.env\.NAME/);
    assert.doesNotMatch(report, /failed the type check/);
  }
}), 600_000); // A cold checkout may compile exact-web-js on the first call.

test('contract JSON preserves the backend-selection diagnostic id', () => inDir(dir => {
  backendApp(dir);
  const env = { ...process.env, EXACT_BACKEND_ORIGIN: 'https://backend.example', EXACT_APP_DIR: dir };
  delete env.EXACT_BACKEND_PROVENANCE;
  const r = spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', 'app.contract', '--json'], { cwd: dir, env, encoding: 'utf8', timeout: 60000 });
  assert.equal(r.status, 1, r.stderr);
  assert.equal(r.stderr, '');
  const errors = JSON.parse(r.stdout).filter(d => d.severity === 'error');
  assert.equal(errors.length, 1, r.stdout);
  assert.equal(errors[0].id, 'backend-selection');
  assert.equal(errors[0].file, 'app.ts');
  assert.match(errors[0].message, /^EXACT_BACKEND_ORIGIN:/);
}), 60000);

test("without cargo, a built web compiler or a tool set, app.ts's check says it needs Rust, and its diagnostic keeps that id (#460, LLP 1174 D5)", () => {
  inDir(dir => {
    backendApp(dir);
    // No cargo on PATH, and neither this checkout's compiler nor a tool set or one kept for the machine (HOME, the target) to run instead.
    const env = { ...process.env, EXACT_APP_DIR: dir, PATH: dirname(process.execPath), HOME: dir, CARGO_TARGET_DIR: resolve(dir, 'target') };
    delete env.EXACT_WEB_COMPILER; delete env.EXACT_BACKEND_ORIGIN;
    const r = spawnSync(process.execPath, ['host/web-js/build.mjs', 'backend', '--check', '--out', resolve(dir, 'dist')], { cwd: resolve(import.meta.dir, '..'), env, encoding: 'utf8', timeout: 60000 });
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.match(r.stderr, /^error \[rust-missing\]: exact-web-js builds with Rust, which this machine does not have .* no tool set on this machine has it .*Install Rust with rustup \(https:\/\/rustup\.rs\)/m);
    assert.deepEqual(typeDiagnostics(r.stderr, resolve(dir, 'app.contract')).map(d => d.id), ['rust-missing']);
  });
}, 60000);

async function runMissingRustDev(args, cwd, env, native) {
  const ports = { base: 22000, span: 200, label: '#3265 dev loop' };
  const outer = await claimPort(22000, ports);
  let inner, child, closed;
  let stdout = '', stderr = '', timer;
  try {
    inner = await claimPort(outer.port + 1, { ...ports, except: [outer.port] });
    child = spawnOwned(process.execPath, ['exact.mjs', ...args, '--port', String(outer.port)], {
      cwd, env: { ...env, PORT_LO: String(inner.port), PORT_HI: String(inner.port) }, stdio: ['ignore', 'pipe', 'pipe'],
    });
    closed = once(child, 'close');
    const ready = new Promise((ok, fail) => {
      timer = setTimeout(() => fail(new Error(`the dev loop did not become ready:\n${stdout}${stderr}`)), 15_000);
      child.stdout.setEncoding('utf8').on('data', chunk => {
        stdout += chunk;
        if (/^plan ready$/m.test(stdout)) ok();
      });
      child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk; });
    });
    await Promise.race([ready, closed.then(([code]) => { throw new Error(`the dev loop exited ${code}:\n${stdout}${stderr}`); })]);
    const url = stdout.match(/^http:\/\/127\.0\.0\.1:\d+\/$/m)?.[0];
    assert.ok(url, stdout);
    const page = await fetch(url, { signal: AbortSignal.timeout(5_000) });
    assert.equal(page.status, 200);
    assert.match(await page.text(), /\/__dev\/page/);
    if (native) {
      const response = await fetch(`${url}__dev/open`, { signal: AbortSignal.timeout(5_000) });
      assert.equal(response.status, 500);
      assert.match((await response.json()).message, /error \[rust-missing\]:/);
    }
    child.kill('SIGTERM');
    const [status] = await closed;
    return { status, stdout, stderr };
  } finally {
    clearTimeout(timer);
    try { await child?.stop(5_000); await closed; } finally { inner?.give(); outer.give(); }
  }
}

test('commands report a missing Rust toolchain once and exit non-zero (#3265)', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-types-'));
  try {
    const app = resolve(dir, 'missing-rust'), home = resolve(dir, 'home');
    createApp(app, { id: 'dev.exact.missing-rust' });
    writeFileSync(resolve(app, 'app.forma'), '');
    writeFileSync(resolve(app, 'second.test.contract'), readFileSync(resolve(app, 'app.test.contract')));
    writeFileSync(resolve(app, 'gradle.lockfile'), '');
    // The Contract CLI also looks in the checkout's fixed debug directory. Hide its compiler
    // from these processes without moving a build other tests may use.
    writeFileSync(resolve(app, 'bunfig.toml'), 'preload = ["./without-cached-tools.mjs"]\n');
    const script = path => JSON.stringify(resolve(ROOT, path));
    writeFileSync(resolve(app, 'without-cached-tools.mjs'), `
      import { mock } from 'bun:test';
      import { mkdirSync, writeFileSync } from 'node:fs';
      import { resolve } from 'node:path';
      const depInfo = { ...await import(${script('scripts/cargo-dep-info.mjs')}) };
      mock.module(${script('scripts/cargo-dep-info.mjs')}, () => ({ ...depInfo, freshCompiler: path =>
        path === process.env.EXACT_WEB_COMPILER && depInfo.freshCompiler(path) }));
      if (process.env.EXACT_RUSTLESS_VERIFY_FIXTURE) {
        const build = { ...await import(${script('scripts/web-build.mjs')}) };
        const { appManifestDigest, buildFileCards } = await import(${script('host/web/serve.mjs')});
        const { webInputDigests } = await import(${script('scripts/agent-launch.mjs')});
        mock.module(${script('scripts/web-build.mjs')}, () => ({ ...build, privateWebBuild(app, ...args) {
          const run = build.privateWebBuild(app, ...args);
          const dist = run.dist, plan = Buffer.alloc(36 + app.id.length);
          plan.write('EXPL'); plan.writeUInt32LE(app.id.length, 32); plan.write(app.id, 36);
          mkdirSync(dist, { recursive: true });
          for (const [file, bytes] of Object.entries({ 'app.plan': plan, 'routes.json': '{}', 'index.html': '', 'app.js': '' }))
            writeFileSync(resolve(dist, file), bytes);
          writeFileSync(resolve(dist, '.exact-build.json'), JSON.stringify({ exactBuild: 1, target: 'js',
            app: { id: app.id, name: app.displayName }, manifestSha256: appManifestDigest(app),
            files: buildFileCards(dist), inputRoots: [], inputs: webInputDigests(app, true, []) }));
          return run;
        } }));
      }
    `);
    const compiler = resolve(dir, 'cached-compiler');
    writeFileSync(compiler, `#!${process.execPath}\nconsole.error('error: fixture Contract syntax error');\nprocess.exit(1);\n`, { mode: 0o755 });
    writeFileSync(`${compiler}.d`, `${compiler}: ${compiler}\n`);
    const env = {
      ...process.env, PATH: resolve(home, 'bin'), HOME: home, USERPROFILE: home,
      XDG_CACHE_HOME: resolve(home, '.cache'),
      CARGO_HOME: resolve(home, '.cargo'), RUSTUP_HOME: resolve(home, '.rustup'), CARGO_TARGET_DIR: resolve(dir, 'target'),
      EXACT: ROOT, EXACT_TOOLS_ORIGIN: 'none', EXACT_FEEDBACK: '0',
    };
    delete env.EXACT_WEB_COMPILER;
    delete env.EXACT_FILESYSTEM_HELPER;
    delete env.EXACT_DEV_RESIDENT_SCRIPT;
    delete env.EXACT_PORT;
    delete env.EXACT_VARIANT;
    delete env.EXACT_VARIANT_APP;
    delete env.EXACT_WEB_BROWSER;
    const pin = Bun.TOML.parse(readFileSync(resolve(ROOT, 'rust-toolchain.toml'), 'utf8')).toolchain.channel;
    const cache = resolve(home, '.cache/exact/tools', hostTriple()).replace(home, '~');
    const missing = tool => `${tool} builds with Rust, which this machine does not have (cargo, with the pinned toolchain ${pin}), and no tool set on this machine has it (${cache}). Install Rust with rustup (https://rustup.rs), then run bun ${resolve(ROOT, 'scripts/exact.mjs')} setup`;
    const remote = ['web', '--url', 'http://127.0.0.1:1'];
    const cases = [
      { args: ['update'], omit: /The `use` lines above/ },
      { args: ['pattern', 'one-screen', '--force'], omit: /^Then:/m },
      { args: ['contract', 'vocab', 'padding'] },
      { args: ['contract', 'build', 'app.contract', '--json'], json: true },
      { args: ['forma', 'check', 'app.forma'] },
      { args: ['agent', ...remote, '--test', 'app.test.contract', '--json'] },
      { args: ['agent', ...remote, '--storage', 'review', '--json', 'tree'], tool: 'exact-filesystem' },
      { args: ['test', ...remote, 'app.test.contract'] },
      { args: ['test', ...remote, 'app.test.contract', 'second.test.contract'], count: 2 },
      { args: ['lock'] },
      { args: ['web-build', '--check'], tool: 'exact-web-js', checkout: true },
      { args: ['agent', 'web', 'tree'], tool: 'exact-web-js' },
      { args: ['test', 'web'], tool: 'exact-web-js' },
      { args: ['verify', 'web'], tool: 'exact-web-js', report: true },
      { args: ['verify', 'web', '--json', 'app.test.contract', 'second.test.contract'], verify: true },
      ...(process.platform === 'win32' ? [] : [
        { args: ['web'], tool: 'exact-web-js', resident: true },
        { args: ['dev'], tool: 'exact-web-js', resident: true, native: true },
        { args: ['dev'], tool: 'exact-web-js', resident: true, native: true, cached: true },
      ]),
    ];
    const failures = [];
    for (const { args, omit, json, tool = 'contract', checkout, report, verify, resident, native, cached, count = 1 } of cases) {
      let result;
      const diagnostic = `error [rust-missing]: ${missing(tool)}\n`;
      try {
        // A fresh Contract-only build lets verify reach the authored tests without Cargo.
        if (verify) rmSync(resolve(app, 'app.ts'), { force: true });
        const caseEnv = { ...env, ...(verify ? { EXACT_RUSTLESS_VERIFY_FIXTURE: '1' } : {}), ...(cached ? { EXACT_WEB_COMPILER: compiler } : {}) };
        result = resident ? await runMissingRustDev(args, app, caseEnv, native)
          : spawnSync(process.execPath, ['exact.mjs', ...args], { cwd: app, env: caseEnv, encoding: 'utf8', timeout: 15_000 });
        assert.ifError(result.error);
        assert.ok(result.status > 0, 'expected a non-zero exit status');
        if (json) {
          assert.equal(result.stderr, '');
          assert.equal(result.stdout, JSON.stringify([{ id: 'rust-missing', severity: 'error', message: missing(tool), file: 'app.contract', line: 0, col: 0, end_col: 0, related: [] }]) + '\n');
        } else if (cached) {
          assert.match(result.stdout, /fixture Contract syntax error/);
          assert.equal(result.stderr.match(/^error \[rust-missing\]: .*\n/gm)?.join(''), diagnostic);
        } else if (report || resident) {
          assert.ok((result.stdout + result.stderr).includes(diagnostic));
        } else if (verify) {
          const reply = JSON.parse(result.stdout);
          assert.ok(reply.exit > 0);
          assert.match(reply.tests?.error, /cannot compile the authored tests/);
          assert.ok(reply.checks.length > 1);
          for (const check of reply.checks) assert.equal(check.error, `error [rust-missing]: ${missing('exact-filesystem')}`);
        } else {
          const stderr = checkout ? result.stderr.replace(/^exact: Exact checkout: .*\n/, '') : result.stderr;
          assert.equal(stderr, diagnostic.repeat(count));
          assert.doesNotMatch(result.stdout, /error \[rust-missing\]:/);
        }
        if (omit) assert.doesNotMatch(result.stdout, omit);
      } catch (error) {
        failures.push(`${args.join(' ')} (exit ${result?.status}):\n${result?.stdout ?? ''}${result?.stderr ?? ''}${error.message}`);
      }
    }
    assert.deepEqual(failures, []);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 60_000);

test('a native bake preserves backend flag provenance through its Cargo environment', () => {
  const root = resolve(import.meta.dir, '..'), dir = mkdtempSync(resolve(root, 'target/backend-native-'));
  try {
    backendApp(dir);
    mkdirSync(resolve(dir, 'linux/src'), { recursive: true });
    writeFileSync(resolve(dir, 'Cargo.toml'), '[workspace]\nmembers=["linux"]\nresolver="2"\n');
    writeFileSync(resolve(dir, 'linux/Cargo.toml'), '[package]\nname="backend-linux"\nversion="0.1.0"\nedition="2021"\n');
    writeFileSync(resolve(dir, 'linux/src/main.rs'), 'fn main() {}\n');
    writeFileSync(resolve(dir, 'check.mjs'), `import {configure} from ${JSON.stringify(resolve(root, 'js/bake/src/typescript.mjs'))};
import {parseSync} from 'rolldown/utils';
try { await configure(import.meta.dir, false, parseSync); }
catch (error) { console.error('error [' + error.code + ']: ' + error.message); process.exit(1); }
`);
    writeFileSync(resolve(dir, 'linux/build.rs'), `fn main() {
  let status = std::process::Command::new(std::env::var("BUN").unwrap())
    .arg(${JSON.stringify(resolve(dir, 'check.mjs'))}).status().unwrap();
  std::process::exit(status.code().unwrap_or(1));
}\n`);
    writeFileSync(resolve(dir, 'bake.mjs'), `import {buildBake, bakeTarget} from ${JSON.stringify(resolve(root, 'scripts/app.mjs'))};
import {selectBackendOrigin} from ${JSON.stringify(resolve(root, 'js/bake/src/typescript.mjs'))};
const dir = import.meta.dir, env = { EXACT_UPDATE_TRUST: 'development' };
selectBackendOrigin('https://chosen.example', env);
const app = { dir, workspace: dir, target: dir + '/target', name: 'backend', id: 'test.backend',
  manifest: { app: { id: 'test.backend', name: 'Backend' }, rust: false }, crate: kind => 'backend-' + kind };
try { buildBake(app, 'linux', bakeTarget('linux'), { profile: 'dev', output: dir + '/bakes', env }); }
catch (error) { console.error(error.message); process.exit(1); }
`);
    mkdirSync(resolve(dir, '.exact'));
    for (const saved of [false, true]) {
      if (saved) writeFileSync(resolve(dir, '.exact/backend-origin'), 'https://saved.example');
      const r = spawnSync(process.execPath, [resolve(dir, 'bake.mjs')], { cwd: root, env: process.env, encoding: 'utf8', timeout: 60000 });
      assert.equal(r.status, 1, r.stdout + r.stderr);
      assert.match(r.stdout + r.stderr, /error \[backend-selection\]: --backend:.*const origin/);
      assert.doesNotMatch(r.stdout + r.stderr, /failed the type check/);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
}, 60000);

test('a checkout without node_modules refuses the type check before it starts, and says to install', async () => {
  const { checkTypes } = await import('./exact.mjs');
  assert.equal(modulesMissing(), false, 'this checkout is installed');
  inDir((dir) => {
    const root = resolve(dir, 'checkout'), app = resolve(dir, 'app'), ran = resolve(dir, 'ran');
    mkdirSync(root);
    mkdirSync(app);
    writeFileSync(resolve(app, 'app.ts'), 'export const grants = \'\';\n');
    writeFileSync(resolve(app, 'app.json'), '{}\n');
    writeFileSync(resolve(dir, 'builder.mjs'), `require('node:fs').writeFileSync(${JSON.stringify(ran)}, '');`);
    assert.equal(modulesMissing(root), true);
    const checked = checkTypes(app, { capture: true, builder: resolve(dir, 'builder.mjs'), root });
    assert.deepEqual(checked, { status: 1, report: `error: ${modulesRefusal(root)}\n` });
    assert.match(checked.report, /node_modules is missing: run `bun install --frozen-lockfile` in .*checkout/);
    assert.ok(!existsSync(ran), 'the check never started');
  });
});

test('a path printed as a command reads back whole in a shell, a space or quote in it too', async () => {
  const { shellPath } = await import('./exact.mjs');
  assert.equal(shellPath('/Users/a/exact/scripts/exact.mjs'), '/Users/a/exact/scripts/exact.mjs');
  for (const path of ['/tmp/exact checkout/scripts/exact.mjs', "/tmp/it's here/exact.mjs"]) {
    const read = spawnSync('/bin/sh', ['-c', `printf %s ${shellPath(path)}`], { encoding: 'utf8' });
    assert.equal(read.stdout, path);
  }
});

test('game contract builds resolve authored defaults before a bake and refresh them after edits', () => {
  for (const authored of [{ userInterfaceStyle: 'dark' }, null, { app: { id: 'com.example.chosen' } }]) inDir(dir => {
    mkdirSync(resolve(dir, 'logic/src'), { recursive: true });
    writeFileSync(resolve(dir, 'logic/src/lib.rs'), `impl Game for Fixture { const ID: &'static str = "fixture-game"; }`);
    const view = 'component App\n  view\n    text "Ready"\n';
    writeFileSync(resolve(dir, 'app.contract'), view);
    const original = authored && JSON.stringify(authored);
    if (original) writeFileSync(resolve(dir, 'app.json'), original);
    const build = (stdin = false) => spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', 'app.contract', '--json', ...(stdin ? ['--stdin'] : [])], { cwd: dir, input: stdin ? view : undefined, encoding: 'utf8', timeout: 600_000 });
    const passes = result => {
      assert.equal(result.status, 0, result.stdout + result.stderr);
      assert.equal(result.stdout, '[]\n');
    };
    assert.ok(!existsSync(resolve(dir, '.shells')));
    passes(build(true));
    const resolved = () => JSON.parse(readFileSync(resolve(dir, '.shells/app.json'), 'utf8'));
    assert.equal(resolved().app.id, authored?.app?.id ?? 'com.exact.fixture-game');
    assert.ok(resolved().app.name);
    if (original) assert.equal(readFileSync(resolve(dir, 'app.json'), 'utf8'), original);
    else assert.ok(!existsSync(resolve(dir, 'app.json')));
    if (authored?.userInterfaceStyle) assert.equal(resolved().userInterfaceStyle, 'dark');
    passes(build());
    const next = '{"app":{"id":"com.example.edited","name":"Edited"},"userInterfaceStyle":"light"}';
    writeFileSync(resolve(dir, 'app.json'), next);
    passes(build());
    assert.deepEqual(resolved().app, { id: 'com.example.edited', name: 'Edited' });
    assert.equal(resolved().userInterfaceStyle, 'light');
    assert.equal(readFileSync(resolve(dir, 'app.json'), 'utf8'), next);
    assert.equal(readFileSync(resolve(dir, '.shells/app-source.sha256'), 'utf8').trim(), createHash('sha256').update(next).digest('hex'));
    writeFileSync(resolve(dir, 'app.json'), '{');
    const invalid = build();
    assert.equal(invalid.status, 1);
    const diagnostics = JSON.parse(invalid.stdout);
    assert.equal(diagnostics.length, 1);
    assert.equal(diagnostics[0].id, 'app-manifest');
    assert.equal(diagnostics[0].severity, 'error');
  });
}, 600_000);

test('contract build does not supply game defaults to an ordinary Rust app', () => inDir(dir => {
  mkdirSync(resolve(dir, 'logic/src'), { recursive: true });
  writeFileSync(resolve(dir, 'logic/src/lib.rs'), 'pub struct App;');
  writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    text "Ready"\n');
  writeFileSync(resolve(dir, 'app.json'), '{"userInterfaceStyle":"dark"}');
  const result = spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', 'app.contract', '--json'], { cwd: dir, encoding: 'utf8', timeout: 600_000 });
  assert.equal(result.status, 1);
  assert.ok(JSON.parse(result.stdout).some(d => d.id === 'app-manifest' && d.message.includes('`app.id` is required')));
  assert.ok(!existsSync(resolve(dir, '.shells')));
}), 600_000);

test('fresh game Contract builds accept flags before the source', () => {
  for (const args of [
    ['--json', 'app.contract'],
    ['-o', 'app.plan', '--json', 'app.contract'],
    ['--surface', 'gui', '--json', 'app.contract'],
    ['--stdin', '--json', 'app.contract'],
  ]) inDir(dir => {
    mkdirSync(resolve(dir, 'logic/src'), { recursive: true });
    writeFileSync(resolve(dir, 'logic/src/lib.rs'), `impl Game for Fixture { const ID: &'static str = "fixture-game"; }`);
    const view = 'component App\n  view\n    text "Ready"\n';
    writeFileSync(resolve(dir, 'app.contract'), view);
    writeFileSync(resolve(dir, 'app.json'), '{"userInterfaceStyle":"dark"}');
    const result = spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', ...args], { cwd: dir, input: args.includes('--stdin') ? view : undefined, encoding: 'utf8', timeout: 600_000 });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.equal(result.stdout, '[]\n');
    assert.equal(JSON.parse(readFileSync(resolve(dir, '.shells/app.json'), 'utf8')).app.id, 'com.exact.fixture-game');
    assert.ok(!existsSync(resolve(dir, '.shells/Cargo.toml')));
    if (args.includes('-o')) assert.ok(existsSync(resolve(dir, 'app.plan')));
  });
}, 600_000);

test('Contract diagnostics do not generate or validate native game shells', () => inDir(dir => {
  mkdirSync(resolve(dir, 'logic/src'), { recursive: true });
  mkdirSync(resolve(dir, '.shells'));
  writeFileSync(resolve(dir, 'logic/src/lib.rs'), `impl Game for Fixture { const ID: &'static str = "fixture-game"; }`);
  writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    text "Ready"\n');
  const authored = '{"game":{"render":{"crate":"fixture-game-render","hooks":"Hooks"}}}';
  writeFileSync(resolve(dir, 'app.json'), authored);
  for (const file of ['Cargo.toml', 'Cargo.lock', 'logic/lib.rs']) {
    mkdirSync(dirname(resolve(dir, '.shells', file)), { recursive: true });
    writeFileSync(resolve(dir, '.shells', file), 'untouched');
  }
  const result = spawnSync(process.execPath, [resolve(import.meta.dir, 'exact.mjs'), 'contract', 'build', 'app.contract', '--json'], { cwd: dir, encoding: 'utf8', timeout: 600_000 });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(result.stdout, '[]\n');
  for (const file of ['Cargo.toml', 'Cargo.lock', 'logic/lib.rs']) assert.equal(readFileSync(resolve(dir, '.shells', file), 'utf8'), 'untouched');
  assert.equal(readFileSync(resolve(dir, 'app.json'), 'utf8'), authored);
  assert.equal(JSON.parse(readFileSync(resolve(dir, '.shells/app.json'), 'utf8')).app.id, 'com.exact.fixture-game');
}), 600_000);

test('a source diagnostic from the web check keeps its file, id and repair', () => {
  const report = 'app.contract:3:14 [lower-attr-value] write `width=30`\n 3 |   box width="30"\n   |       ^^^^^';
  assert.deepEqual(typeDiagnostics(report, resolve('app.contract')), [{id: 'lower-attr-value', severity: 'error', message: 'write `width=30`', file: 'app.contract', line: 3, col: 14, end_col: 14, related: []}]);
});

test('a refusal of the plan that names no source line is on the Contract file, never on app.ts', () => {
  const source = resolve('app.contract');
  const unplaced = '`viewport-fit` is bound on the first root: the JS target writes the viewport meta once';
  const bake = 'resource surface needs a record';
  const report = `${source}: ${unplaced}\n0:0 [bake-surface-record] ${bake}\n0:0 warning [build-advice] Consider a named surface\n`;
  const atSource = { file: 'app.contract', line: 0, col: 0, end_col: 0, related: [] };
  for (const target of [false, true]) assert.deepEqual(typeDiagnostics(report, source, { target }), [
    { ...atSource, id: 'web-target', severity: 'error', message: unplaced },
    { ...atSource, id: 'bake-surface-record', severity: 'error', message: bake },
  ]);
  assert.deepEqual(checkWarnings(report, source), [{ ...atSource, id: 'build-advice', severity: 'warning', message: 'Consider a named surface' }]);
});

test('what the JS target check says without a place is on the file it built, under its own id', () => {
  const source = resolve('notes.contract'), fields = ({ id, file, message }) => [id, file, message];
  const report = 'error [rust-missing]: the compiler needs Rust\n  Install Rust with rustup\nwarning: use a pinned toolchain';
  assert.deepEqual(typeDiagnostics(report, source, { target: true }).map(fields), [['rust-missing', 'notes.contract', 'the compiler needs Rust\n  Install Rust with rustup']]);
  assert.deepEqual(typeDiagnostics('thread main panicked', source, { target: true }).map(fields), [['web-target', 'notes.contract', 'thread main panicked']]);
  assert.deepEqual(typeDiagnostics(report, source).map(fields), [['rust-missing', 'app.ts', 'the compiler needs Rust\n  Install Rust with rustup']]);
});
