import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { createServer } from 'node:net';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join, resolve } from 'node:path';
import { main } from './agent.mjs';
import { runTests } from './agent-test.mjs';

function makeServerApp(dir, port, { built = true } = {}) {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'app.json'), JSON.stringify({
    name: 'Scoped Server',
    app: { id: 'com.example.scopedserver', name: 'Scoped Server' },
    host: { web: {}, ios: { minimumOS: '17.0', deviceFamily: ['iphone'] } },
    server: { database: false },
  }, null, 2));
  writeFileSync(join(dir, 'app.contract'), 'component App\n  view\n    text "hi"\n');
  writeFileSync(join(dir, 'app.ts'), `export const grants = 'net.fetch http://127.0.0.1:${port}';\nexport const answer = () => ({ ok: true });\n`);
  writeFileSync(join(dir, 'server.ts'), `Bun.serve({ hostname: '127.0.0.1', port: ${port}, fetch: () => new Response('ok') });\n`);
  if (built) {
    mkdirSync(join(dir, '.exact'), { recursive: true });
    writeFileSync(join(dir, '.exact/typescript-inputs.json'), JSON.stringify({ modules: [['app.ts', join(dir, 'app.ts')]], types: [] }));
  }
}

function holdPort() {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      resolvePort({ port: server.address().port, close: () => new Promise(r => server.close(r)) });
    });
  });
}

test('test ios web.test.contract skips without starting the app server or failing on a held port (#3609)', async () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'exact-3609-server-')));
  const held = await holdPort();
  try {
    makeServerApp(dir, held.port);
    const webOnly = join(dir, 'web.test.contract');
    writeFileSync(webOnly, 'test "web only" on web\n  expect text "x" == "hi"\n');

    let serverStarts = 0, compiles = 0;
    const code = await main(
      ['ios', '--app', dir, '--test', webOnly],
      {
        withAppServer: async (_dir, fn) => { serverStarts++; return fn(null); },
        compileTestFile: () => {
          compiles++;
          return { properties: [], tests: [{ name: 'web only', hosts: ['web'], steps: [] }] };
        },
      },
    );
    expect(code).toBe(0);
    expect(serverStarts).toBe(0);
    expect(compiles).toBe(1);

    // Also prove real withAppServer + real Contract test compiler against the held port never trips when nothing launches.
    const realCode = await main(['ios', '--app', dir, '--test', webOnly]);
    expect(realCode).toBe(0);

    // Even when the app has no recorded module inputs (unbuilt app.ts), out-of-scope runs never call requestServer.
    const unbuiltDir = realpathSync(mkdtempSync(join(tmpdir(), 'exact-3609-unbuilt-')));
    try {
      makeServerApp(unbuiltDir, held.port, { built: false });
      const unbuiltTest = join(unbuiltDir, 'web.test.contract');
      writeFileSync(unbuiltTest, 'test "web only" on web\n  expect text "x" == "hi"\n');
      expect(await main(['ios', '--app', unbuiltDir, '--test', unbuiltTest])).toBe(0);
    } finally {
      rmSync(unbuiltDir, { recursive: true, force: true });
    }
  } finally {
    await held.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('test skips starting the app server when --only matches nothing or every test fails sourceHoldRefusal (#3609)', async () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'exact-3609-only-')));
  try {
    makeServerApp(dir, 18999);
    const file = join(dir, 'app.test.contract');
    writeFileSync(file, 'test "alpha"\n  expect text "x" == "hi"\n');

    let serverStarts = 0;
    const noMatch = await main(
      ['web', '--app', dir, '--test', file, '--only', 'does-not-exist'],
      {
        withAppServer: async (_dir, fn) => { serverStarts++; return fn(null); },
        compileTestFile: () => ({ properties: [], tests: [{ name: 'alpha', steps: [] }] }),
      },
    );
    expect(noMatch).toBe(0);
    expect(serverStarts).toBe(0);

    // Every matching test is refused before launch (`sourceHoldRefusal`: `hold source` on web).
    const refused = await main(
      ['web', '--app', dir, '--test', file],
      {
        withAppServer: async (_dir, fn) => { serverStarts++; return fn(null); },
        compileTestFile: () => ({
          properties: [],
          tests: [{ name: 'held source', steps: [{ op: 'hold-source', source: 'items', line: 2 }] }],
        }),
      },
    );
    expect(refused).toBe(1);
    expect(serverStarts).toBe(0);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('test starts the app server and compiles each file once when a test is in scope (#3609)', async () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'exact-3609-in-scope-')));
  try {
    makeServerApp(dir, 18998);
    const file = join(dir, 'app.test.contract');
    writeFileSync(file, 'test "in scope"\n  expect text "x" == "hi"\n');

    let serverStarts = 0, compiles = 0, receivedAuthored = null;
    const authored = { properties: [], tests: [{ name: 'in scope', hosts: ['web'], steps: [] }] };
    const code = await main(
      ['web', '--app', dir, '--test', file],
      {
        withAppServer: async (_dir, fn) => { serverStarts++; return fn({ url: 'http://127.0.0.1:18998' }, 'http://127.0.0.1:18998'); },
        compileTestFile: () => { compiles++; return authored; },
        runTests: async (opts) => {
          receivedAuthored = opts.authored;
          return { passed: 1, failed: 0, skipped: 0, results: [{ name: 'in scope', index: 0, failures: [], notes: [] }] };
        },
      },
    );
    expect(code).toBe(0);
    expect(serverStarts).toBe(1);
    expect(compiles).toBe(1);
    expect(receivedAuthored).toBe(authored);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('runTests skips backendPreflight and requestServer when no test launches on web (#3609)', async () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'exact-3609-preflight-')));
  try {
    makeServerApp(dir, 1); // Port 1 is unreachable — backendPreflight would fail if reached.
    const dist = join(dir, 'dist/.gen');
    mkdirSync(dist, { recursive: true });
    writeFileSync(join(dist, 'admission-data.js'), 'export const tsGrantSet = { entries: [[1, "net.fetch http://127.0.0.1:1", []]] };');
    const r = await runTests({
      host: 'web',
      app: dir,
      webDist: join(dir, 'dist'),
      file: join(dir, 'ios.test.contract'),
      authored: { properties: [], tests: [{ name: 'ios only', hosts: ['ios'], steps: [] }] },
    });
    expect(r.passed).toBe(0);
    expect(r.failed).toBe(0);
    expect(r.skipped).toBe(1);
    expect(r.results).toEqual([{ name: 'ios only', index: 0, failures: [], notes: [], skipped: 'on ios' }]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

/** Run `body` in its own process, where `xcrun` lists two booted simulators and two phones, an iPhone 17 and an iPhone
 * Duo of each. Only `installed` is on a simulator, the Duo. `body` has `dir`, `files`, `authored`, `runTests` and
 * `drive(...flags)`, which gives the server starts and the exit code or error. */
function withDevices(hosts, body, { env = {}, installed = 'none' } = {}) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'exact-ios-device-')));
  try {
    makeServerApp(dir, 18997);
    const manifest = JSON.parse(readFileSync(join(dir, 'app.json'), 'utf8'));
    writeFileSync(join(dir, 'app.json'), JSON.stringify({ ...manifest, variants: { beta: { idSuffix: '.beta', name: 'Scoped Beta' } } }));
    const files = ['one', 'two'].map(name => join(dir, `${name}.test.contract`));
    for (const file of files) writeFileSync(file, `test "tabs" on ${hosts}\n  expect text "x" == "hi"\n`);
    const devices = { 'com.apple.CoreSimulator.SimRuntime.iOS-27-2': ['iPhone-17', 'iPhone-Duo'].map(type => ({
      udid: `SIM-${type}`, name: type, state: 'Booted', isAvailable: true, deviceTypeIdentifier: `com.apple.CoreSimulator.SimDeviceType.${type}` })) };
    const phones = { result: { devices: ['iPhone 17', 'iPhone Duo'].map(model => ({
      identifier: model, hardwareProperties: { udid: `PHONE-${model}`, marketingName: model }, deviceProperties: { name: model }, connectionProperties: {} })) } };
    const bin = join(dir, 'bin');
    mkdirSync(bin);
    writeFileSync(join(bin, 'xcrun'), `#!${process.execPath}
      const args = process.argv.slice(2);
      if (args[0] === 'devicectl') require('node:fs').writeFileSync(args.at(-1), ${JSON.stringify(JSON.stringify(phones))});
      else if (args[1] === 'list') console.log(${JSON.stringify(JSON.stringify({ devices }))});
      else process.exit(args[1] === 'get_app_container' && args[2] === 'SIM-iPhone-Duo' && args[3] === ${JSON.stringify(installed)} ? 0 : 1);
    `);
    chmodSync(join(bin, 'xcrun'), 0o755);
    const clean = { ...process.env, ...env, DEVELOPER_DIR: '/stub/Xcode', PATH: `${bin}${delimiter}${process.env.PATH}` };
    for (const key of ['EXACT_SIM', 'EXACT_PHONE', 'EXACT_VARIANT', 'EXACT_VARIANT_APP']) if (!(key in env)) delete clean[key];
    const r = spawnSync(process.execPath, ['-e', `
      const dir = ${JSON.stringify(dir)}, files = ${JSON.stringify(files)};
      const authored = { properties: [], tests: [{ name: 'tabs', hosts: ${JSON.stringify(hosts.split(', '))}, steps: [] }] };
      const { main } = await import('./scripts/agent.mjs');
      const { runTests } = await import('./scripts/agent-test.mjs');
      const drive = async (...argv) => {
        const out = { starts: 0 };
        out.end = await main(['ios', '--app', dir, ...argv], {
          withAppServer: async (_dir, run) => { out.starts++; throw new Error('server started'); },
          compileTestFile: () => authored,
        }).catch(error => error.message);
        return out;
      };
      const answer = await (async () => { ${body} })();
      console.log('answer ' + JSON.stringify(answer));
      process.exit(0);
    `], { cwd: resolve(import.meta.dir, '..'), env: clean, encoding: 'utf8', timeout: 20_000 });
    const answer = /^answer (.*)$/m.exec(r.stdout)?.[1];
    if (!answer) throw new Error(r.stdout + r.stderr + (r.error ?? ''));
    return { answer: JSON.parse(answer), stderr: r.stderr };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('tests scoped to the other iOS device start no server', () => {
  const both = `return [await drive('--sim', 'SIM-iPhone-17', '--test', files[0]), await drive('--sim', 'SIM-iPhone-Duo', '--test', files[0])];`;
  const skipped = { starts: 0, end: 0 }, started = { starts: 1, end: 'server started' };
  expect(withDevices('duo', both).answer).toEqual([skipped, started]);
  expect(withDevices('iphone', both).answer).toEqual([started, skipped]);
});

test('a device scope finds the simulator that has the selected variant installed', () => {
  const pick = `return drive('--test', files[0]);`, installed = 'com.example.scopedserver.beta';
  expect(withDevices('iphone', pick, { installed, env: { EXACT_VARIANT: 'beta' } }).answer).toEqual({ starts: 0, end: 0 });
  expect(withDevices('iphone', `return drive('--variant', 'beta', '--test', files[0]);`, { installed }).answer).toEqual({ starts: 0, end: 0 });
  expect(withDevices('iphone', pick, { installed }).answer.end).toContain('none with com.example.scopedserver installed');
});

test('runTests reads the device its env names', () => {
  const { answer } = withDevices('iphone', `
    const skipped = async (options) => (await runTests({ host: 'ios', app: dir, file: files[0], authored, ...options })).skipped;
    return [await skipped({ env: { EXACT_SIM: 'SIM-iPhone-Duo' } }), await skipped({ device: true, env: { EXACT_PHONE: 'PHONE-iPhone Duo' } })];
  `, { env: { EXACT_SIM: 'SIM-iPhone-17', EXACT_PHONE: 'PHONE-iPhone 17' } });
  expect(answer).toEqual([1, 1]);
});

test('a device that cannot be found ends a run of several files with one message', () => {
  const missing = 'no iOS simulator matching "gone" (xcrun simctl list devices available)';
  const { answer, stderr } = withDevices('duo', `
    const { rmSync, writeFileSync } = await import('node:fs');
    const flags = ['--sim', 'gone', '--test', files[0], '--test', files[1]], withServer = await drive(...flags);
    const { tests } = await import('./scripts/verify.mjs');
    const verified = await tests('ios', { dir, selector: dir, id: 'com.example.scopedserver', manifest: {} }, dir, null);
    const manifest = JSON.parse(await Bun.file(dir + '/app.json').text());
    delete manifest.server;
    writeFileSync(dir + '/app.json', JSON.stringify(manifest));
    rmSync(dir + '/server.ts');
    return { withServer, without: await drive(...flags), verified: verified.error };
  `);
  expect(answer).toEqual({ withServer: { starts: 0, end: missing }, without: { starts: 0, end: missing }, verified: missing });
  expect(stderr).not.toContain(missing);
});
