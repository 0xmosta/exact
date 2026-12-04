import { describe, expect, test } from 'bun:test';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { createApp } from '../game/new.mjs';
import {
  enforceDiskPressure,
  listWorkspaces,
  mainWorktreeOf,
  orchestrationStatus,
  recordWorkspace,
  removeWorkspaceRecord,
  runOrchestrationCli,
  worktreeAdd,
  worktreeRemove,
  worktreeWarm,
} from './orchestration.mjs';
import { computeShellFingerprint, publishShell } from './shell-cache.mjs';
import { clean } from './sweep.mjs';

const ROOT = resolve(import.meta.dir, '..');

function makeIsolatedEnv(base) {
  return {
    ...process.env,
    EXACT_SLOTS_DIR: resolve(base, 'slots'),
    EXACT_DEVICES_DIR: resolve(base, 'devices'),
    EXACT_SHELL_CACHE_DIR: resolve(base, 'shells'),
    EXACT_APPLE_SWIFT_CACHE_DIR: resolve(base, 'apple-swift'),
    EXACT_KEPT_CRATES_DIR: resolve(base, 'kept-crates'),
    EXACT_WORKSPACES_DIR: resolve(base, 'workspaces'),
    EXACT_FEEDBACK: '0',
  };
}

function git(dir, args) {
  const r = spawnSync('git', ['-C', dir, ...args], { encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`git ${args.join(' ')} failed: ${r.stderr || r.stdout}`);
  return r.stdout.trim();
}

describe('orchestration', () => {
  test('workspace registry records, lists, and removes workspaces cleanly', () => {
    const tmp = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-orch-ws-')));
    try {
      const env = makeIsolatedEnv(tmp);
      const ws1 = resolve(tmp, 'wt-1'), ws2 = resolve(tmp, 'wt-2');
      mkdirSync(resolve(ws1, 'target'), { recursive: true });
      mkdirSync(ws2, { recursive: true });

      const t0 = 1_700_000_000_000;
      recordWorkspace({ dir: ws1, appId: 'com.test.one', target: resolve(ws1, 'target'), host: 'ios', now: t0, env });
      recordWorkspace({ dir: ws2, appId: 'com.test.two', host: 'android', now: t0 + 5000, env });
      recordWorkspace({ dir: ws1, host: 'macos', now: t0 + 10_000, env });

      const listed = listWorkspaces({ now: t0 + 70_000, env });
      expect(listed.length).toBe(2);
      expect(listed[0].dir).toBe(ws1);
      expect(listed[0].hosts).toEqual(['ios', 'macos']);
      expect(listed[0].targetExists).toBe(true);
      expect(listed[0].idleMs).toBe(60_000);
      expect(listed[1].dir).toBe(ws2);
      expect(listed[1].targetExists).toBe(false);

      expect(removeWorkspaceRecord(ws2, { env })).toBe(true);
      expect(listWorkspaces({ now: t0 + 70_000, env }).length).toBe(1);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('disk-pressure reclaim ladder skips healthy disks, reclaims in order under pressure, spares locked targets, and enforces hard floor', async () => {
    const tmp = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-orch-disk-')));
    try {
      const env = makeIsolatedEnv(tmp);
      const now = 1_800_000_000_000;

      // 1. Healthy disk -> skipped completely.
      const skipped = await enforceDiskPressure({
        targetPath: tmp,
        minFreeGb: 40,
        hardFloorGb: 5,
        env,
        measureFree: () => ({ gb: 80 }),
      });
      expect(skipped.skipped).toBe(true);
      expect(skipped.actions).toEqual([]);

      // 2. Prepare dormant workspace target (cleanable), busy workspace target (held by real child lock),
      //    cached shell entry, and shared Swift/kept-crates entries.
      const dormant = resolve(tmp, 'dormant-app');
      const busyApp = resolve(tmp, 'busy-app');
      for (const appDir of [dormant, busyApp]) {
        mkdirSync(resolve(appDir, 'target/apple-swift'), { recursive: true });
        writeFileSync(resolve(appDir, 'app.contract'), 'component App\n  view\n    text "hi"\n');
        writeFileSync(resolve(appDir, 'target/apple-swift/artifact.bin'), Buffer.alloc(1024, 1));
      }
      recordWorkspace({ dir: dormant, appId: 'com.test.dormant', target: resolve(dormant, 'target'), now: now - 48 * 3_600_000, env });
      recordWorkspace({ dir: busyApp, appId: 'com.test.busy', target: resolve(busyApp, 'target'), now: now - 48 * 3_600_000, env });

      // Publish a shell cache entry + shared Swift/kept-crates entries.
      const dummyApp = resolve(tmp, 'Dummy.app');
      mkdirSync(dummyApp, { recursive: true });
      writeFileSync(resolve(dummyApp, 'bin'), Buffer.alloc(4096, 2));
      publishShell({ host: 'ios', key: 'aaaa111122223333', appId: 'com.test.dormant', target: 'aarch64-apple-ios-sim', artifactPath: dummyApp, env });
      for (const rel of ['apple-swift/exactkit/k1', 'apple-swift/exactkit/k2', 'apple-swift/exactkit/k3', 'kept-crates/c1', 'kept-crates/c2', 'kept-crates/c3']) {
        mkdirSync(resolve(tmp, rel), { recursive: true });
        writeFileSync(resolve(tmp, rel, 'f'), 'x');
      }

      // Hold .exact-app-use.lock on busyApp/target in a live child process.
      const holderScript = `
        import { holdAppOutput } from ${JSON.stringify(resolve(ROOT, 'scripts/sweep.mjs'))};
        holdAppOutput(${JSON.stringify(resolve(busyApp, 'target'))});
        console.log('LOCKED');
        setInterval(() => {}, 10000);
      `;
      const holder = spawn(process.execPath, ['-e', holderScript], { stdio: ['ignore', 'pipe', 'pipe'] });
      try {
        await new Promise((res, rej) => {
          holder.stdout.on('data', (d) => { if (String(d).includes('LOCKED')) res(); });
          holder.on('exit', (code) => rej(new Error(`holder exited early: ${code}`)));
        });

        // Dry run under pressure: reports actions without deleting anything.
        const dry = await enforceDiskPressure({
          targetPath: tmp,
          minFreeGb: 40,
          hardFloorGb: 5,
          dryRun: true,
          now,
          env,
          measureFree: () => ({ gb: 10 }),
          reapDevices: () => ({ deleted: [{ platform: 'ios', id: 'fake-1' }], shutdown: [], kept: [] }),
        });
        expect(dry.skipped).toBe(false);
        expect(dry.actions.map((a) => a.step)).toEqual(['devices', 'targets', 'shared-caches']);
        expect(existsSync(resolve(dormant, 'target/apple-swift/artifact.bin'))).toBe(true);
        expect(existsSync(resolve(busyApp, 'target/apple-swift/artifact.bin'))).toBe(true);

        // Live reclaim with all=true: cleans dormant target, skips busy target, evicts shell + shared caches.
        let freeReads = 0;
        const reclaimed = await enforceDiskPressure({
          targetPath: tmp,
          minFreeGb: 40,
          hardFloorGb: 5,
          dryRun: false,
          all: true,
          now,
          env,
          measureFree: () => ({ gb: freeReads++ === 0 ? 10 : 50 }),
          reapDevices: () => ({ deleted: [], shutdown: [], kept: [] }),
        });
        expect(reclaimed.ok).toBe(true);
        const targetStep = reclaimed.actions.find((a) => a.step === 'targets');
        expect(targetStep.cleaned.map((c) => c.target)).toEqual([resolve(dormant, 'target')]);
        expect(targetStep.busy).toEqual([resolve(busyApp, 'target')]);
        expect(existsSync(resolve(dormant, 'target/apple-swift'))).toBe(false);
        expect(existsSync(resolve(busyApp, 'target/apple-swift/artifact.bin'))).toBe(true);
        expect(reclaimed.actions.some((a) => a.step === 'shells')).toBe(true);
        expect(reclaimed.actions.some((a) => a.step === 'shared-caches')).toBe(true);

        // Hard floor violation throws EXACT_LOW_DISK.
        let lowErr = null;
        try {
          await enforceDiskPressure({
            targetPath: tmp,
            minFreeGb: 40,
            hardFloorGb: 5,
            dryRun: false,
            now,
            env,
            measureFree: () => ({ gb: 2 }),
            reapDevices: () => ({ deleted: [], shutdown: [], kept: [] }),
          });
        } catch (err) { lowErr = err; }
        expect(lowErr?.code).toBe('EXACT_LOW_DISK');
        expect(lowErr?.message).toMatch(/gc --dry-run/);
      } finally {
        holder.kill('SIGKILL');
        await new Promise((r) => holder.once('exit', r));
      }
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('worktree add, warm (including external git worktree), and remove lifecycle with dirty/unpushed guards', async () => {
    const tmp = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-orch-wt-')));
    try {
      const env = makeIsolatedEnv(tmp);
      const bare = resolve(tmp, 'remote.git');
      const mainRepo = resolve(tmp, 'repo');
      mkdirSync(bare, { recursive: true });
      mkdirSync(mainRepo, { recursive: true });
      git(bare, ['init', '--bare']);
      git(mainRepo, ['init']);
      git(mainRepo, ['config', 'user.email', 'test@exact.dev']);
      git(mainRepo, ['config', 'user.name', 'Exact Test']);

      // Populate an app with lockfile, node_modules, .exact/checkout, and a target/ dir (which must NOT be copied).
      writeFileSync(resolve(mainRepo, 'app.contract'), 'component App\n  view\n    text "hello"\n');
      writeFileSync(resolve(mainRepo, 'app.json'), JSON.stringify({ name: 'wtapp', app: { id: 'com.test.wtapp', name: 'WT' }, host: { ios: {} } }));
      writeFileSync(resolve(mainRepo, 'bun.lock'), '{"lockfileVersion":1,"packages":{"a":["a@1.0.0"]}}\n');
      writeFileSync(resolve(mainRepo, '.gitignore'), 'node_modules/\ntarget/\n.exact/\n');
      mkdirSync(resolve(mainRepo, 'node_modules/a'), { recursive: true });
      writeFileSync(resolve(mainRepo, 'node_modules/a/index.js'), 'export const ok = 1;\n');
      mkdirSync(resolve(mainRepo, '.exact'), { recursive: true });
      symlinkSync(ROOT, resolve(mainRepo, '.exact/checkout'));
      mkdirSync(resolve(mainRepo, 'target/debug'), { recursive: true });
      writeFileSync(resolve(mainRepo, 'target/debug/huge'), 'never-copy');

      git(mainRepo, ['add', '-A']);
      git(mainRepo, ['commit', '-m', 'init']);
      git(mainRepo, ['remote', 'add', 'origin', bare]);
      const defaultBranch = git(mainRepo, ['rev-parse', '--abbrev-ref', 'HEAD']);
      git(mainRepo, ['push', '-u', 'origin', defaultBranch]);

      // 1. worktreeAdd creates worktree, clones node_modules + .exact/checkout, skips target/, registers workspace.
      const wt1 = resolve(tmp, 'wt-1');
      const added = await worktreeAdd(wt1, ['-b', 'feat-1'], { cwd: mainRepo, env, root: ROOT });
      expect(added.created).toBe(wt1);
      expect(added.clonedNodeModules).toBe(true);
      expect(existsSync(resolve(wt1, 'node_modules/a/index.js'))).toBe(true);
      expect(lstatSync(resolve(wt1, '.exact/checkout')).isSymbolicLink()).toBe(true);
      expect(readlinkSync(resolve(wt1, '.exact/checkout'))).toBe(ROOT);
      expect(existsSync(resolve(wt1, 'target'))).toBe(false);
      expect(mainWorktreeOf(wt1)).toBe(mainRepo);
      expect(listWorkspaces({ env }).some((w) => w.dir === wt1)).toBe(true);

      // 2. External `git worktree add` + `worktreeWarm` (T3 Code / Claude Code workflow).
      const wt2 = resolve(tmp, 'wt-external');
      git(mainRepo, ['worktree', 'add', wt2, '-b', 'feat-ext']);
      expect(existsSync(resolve(wt2, 'node_modules'))).toBe(false);
      const warmed = await worktreeWarm(wt2, { env, root: ROOT });
      expect(warmed.clonedNodeModules).toBe(true);
      expect(existsSync(resolve(wt2, 'node_modules/a/index.js'))).toBe(true);

      // 3. worktreeRemove refuses dirty tree without --force.
      writeFileSync(resolve(wt1, 'dirty.txt'), 'uncommitted');
      await expect(worktreeRemove(wt1, { cwd: mainRepo, env })).rejects.toThrow(/uncommitted changes/);

      // 4. Commit + set upstream -> unpushed commit refused without --force.
      git(wt1, ['push', '-u', 'origin', 'feat-1']);
      git(wt1, ['add', 'dirty.txt']);
      git(wt1, ['commit', '-m', 'unpushed']);
      await expect(worktreeRemove(wt1, { cwd: mainRepo, env })).rejects.toThrow(/unpushed commit/);

      // 5. Force remove stops devices, cleans target, removes git worktree, prunes workspace record, and reaps orphans.
      mkdirSync(resolve(wt1, 'target/apple-swift'), { recursive: true });
      writeFileSync(resolve(wt1, 'target/apple-swift/x'), '1');
      let stopArgs = null, reapCalled = false;
      const removed = await worktreeRemove(wt1, {
        force: true,
        cwd: mainRepo,
        env,
        stopDevices: (dir, opts) => { stopArgs = { dir, detach: opts.detach }; return [{ platform: 'ios', id: 'sim-1' }]; },
        reapDevices: () => { reapCalled = true; return { deleted: [{ platform: 'ios', id: 'sim-1' }], shutdown: [], kept: [] }; },
        cleanTarget: clean,
      });
      expect(stopArgs).toEqual({ dir: wt1, detach: false });
      expect(reapCalled).toBe(true);
      expect(removed.removed).toBe(wt1);
      expect(existsSync(wt1)).toBe(false);
      expect(listWorkspaces({ env }).some((w) => w.dir === wt1)).toBe(false);

      // Clean remove of wt2 without --force succeeds.
      await worktreeRemove(wt2, {
        cwd: mainRepo,
        env,
        stopDevices: () => [],
        reapDevices: () => ({ deleted: [], shutdown: [], kept: [] }),
      });
      expect(existsSync(wt2)).toBe(false);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('CLI status/gc/stop and app ios/android --plan report shell HIT/MISS and invalidation reasons', async () => {
    const tmp = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-orch-cli-')));
    try {
      const env = makeIsolatedEnv(tmp);
      const appDir = resolve(tmp, 'demo');
      createApp(appDir);
      // Configure ios & android in app.json for clean --plan testing.
      const manifestPath = resolve(appDir, 'app.json');
      const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
      manifest.host = { ios: {}, android: {} };
      writeFileSync(manifestPath, JSON.stringify(manifest, null, 2) + '\n');

      // 1. `bun exact.mjs ios --plan --json` reports MISS before cache publish, without touching app.json or compiling.
      const runExact = (...args) => spawnSync(process.execPath, [resolve(appDir, 'exact.mjs'), ...args], {
        cwd: appDir,
        env: { ...env, EXACT: ROOT },
        encoding: 'utf8',
        timeout: 20_000,
      });

      const missRes = runExact('ios', '--plan', '--json');
      expect(missRes.status).toBe(0);
      const missJson = JSON.parse(missRes.stdout.trim());
      expect(missJson.host).toBe('ios');
      expect(missJson.eligible).toBe(true);
      expect(missJson.hit).toBe(false);

      // 2. Publish a matching shell into isolated cache, then re-run `ios --plan --json` -> HIT!
      const dummyBundle = resolve(tmp, 'Demo.app');
      mkdirSync(dummyBundle, { recursive: true });
      writeFileSync(resolve(dummyBundle, 'Demo'), 'binary');
      const fp = computeShellFingerprint({
        app: { dir: appDir, id: manifest.app.id, manifest },
        host: 'ios',
        target: missJson.target,
        root: ROOT,
        env,
      });
      expect(fp.key).toBe(missJson.key);
      publishShell({
        host: 'ios',
        key: fp.key,
        sections: fp.sections,
        appId: manifest.app.id,
        target: missJson.target,
        artifactPath: dummyBundle,
        buildMs: 42_000,
        env,
      });

      const hitRes = runExact('ios', '--plan', '--json');
      expect(hitRes.status).toBe(0);
      const hitJson = JSON.parse(hitRes.stdout.trim());
      expect(hitJson.hit).toBe(true);
      expect(hitJson.key).toBe(fp.key);

      // 3. Edit app.contract -> still HIT!
      writeFileSync(resolve(appDir, 'app.contract'), readFileSync(resolve(appDir, 'app.contract'), 'utf8') + '\n');
      const stillHit = JSON.parse(runExact('ios', '--plan', '--json').stdout.trim());
      expect(stillHit.hit).toBe(true);

      // 4. Edit native config in app.json -> MISS with exact reason naming app.json!
      manifest.host.ios.minimumOS = '18.0';
      writeFileSync(manifestPath, JSON.stringify(manifest, null, 2) + '\n');
      const invalidRes = JSON.parse(runExact('ios', '--plan', '--json').stdout.trim());
      expect(invalidRes.hit).toBe(false);
      expect(invalidRes.reasons.some((r) => /app\.json|manifest/i.test(r))).toBe(true);

      // 5. `bun exact.mjs android --plan --json` works cleanly too.
      const androidRes = runExact('android', '--plan', '--json');
      expect(androidRes.status).toBe(0);
      const androidJson = JSON.parse(androidRes.stdout.trim());
      expect(androidJson.host).toBe('android');
      expect(androidJson.eligible).toBe(true);
      expect(androidJson.hit).toBe(false);

      // 6. `bun exact.mjs status --json`, `gc --dry-run --json`, `stop --json`, and `--help` work from app dir.
      const statusRes = runExact('status', '--json');
      expect(statusRes.status).toBe(0);
      const statusJson = JSON.parse(statusRes.stdout.trim());
      expect(statusJson.version).toBe(1);
      expect(statusJson.shells.entries).toBe(1);
      const statusText = runExact('status');
      expect(statusText.status).toBe(0);
      expect(statusText.stdout).toContain('Exact machine status');
      expect(statusText.stdout).toContain('Shell cache: 1 entries');

      const gcRes = runExact('gc', '--dry-run', '--json');
      expect(gcRes.status).toBe(0);
      expect(JSON.parse(gcRes.stdout.trim()).dryRun).toBe(true);

      const stopRes = runExact('stop', '--json');
      expect(stopRes.status).toBe(0);
      expect(JSON.parse(stopRes.stdout.trim()).stopped).toEqual([]);

      for (const verb of ['gc', 'stop', 'worktree', 'status']) {
        const help = runExact(verb, '--help');
        expect(help.status).toBe(0);
        expect(help.stdout).toContain(`bun exact.mjs ${verb}`);
      }

      // Direct in-process orchestrationStatus & CLI smoke.
      const snap = orchestrationStatus({ cwd: appDir, env });
      expect(snap.shells.entries).toBe(1);
      expect(await runOrchestrationCli('unknown-verb', ['--json'], { cwd: appDir, env })).toBe(2);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  }, 60_000);
});
