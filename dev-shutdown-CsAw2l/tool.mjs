
import { spawn } from 'node:child_process';
import { appendFileSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { replaceBuild } from "/Users/ccheever/projects/exact-wt-2225/host/web/serve.mjs";
const dir = process.env.FIXTURE_DIR, dist = process.env.EXACT_WEB_DIST;
const kind = process.argv[2];
appendFileSync(resolve(dir, '.pids'), process.pid + '\n');
if (kind === 'module-build' && process.env.FIXTURE_PHASE === 'module') process.exit(0);
if (kind === 'reflect' && process.env.FIXTURE_PHASE !== 'reflect') process.exit(0);
if (kind === 'host' && !existsSync(resolve(dir, '.built'))) {
  mkdirSync(dist, { recursive: true });
  writeFileSync(resolve(dist, 'bake.json'), JSON.stringify({ version: 1, graph: { version: 1, sources: {} },
    compat: { id: 'fixture', inputs: {}, target: 'web' }, binary: { sha256: 'fixture' } }));
  writeFileSync(resolve(dist, 'index.html'), 'kept');
  writeFileSync(resolve(dist, 'app.wasm'), 'fixture');
  writeFileSync(resolve(dir, '.built'), '');
  if (process.env.FIXTURE_PHASE === 'gpu') {
    const profile = resolve(process.env.CARGO_TARGET_DIR, 'wasm32-unknown-unknown/web'); mkdirSync(profile, { recursive: true });
    for (const kind of ['gpu', 'gpu-extra', 'web']) writeFileSync(resolve(profile, (basename(dir) + '-' + kind).replaceAll('-', '_') + '.d'), 'artifact: ' + resolve(dir, kind === 'web' ? 'runtime.rs' : 'node_modules/fixture/shared.rs') + '\n');
  }
} else if (kind === 'js' && (process.env.FIXTURE_PHASE.startsWith('reader') || process.env.FIXTURE_PHASE === 'inspect'
  || (process.env.FIXTURE_PHASE === 'queued-edit' && !existsSync(resolve(dir, '.built'))))) {
  writeFileSync(resolve(dir, '.built'), '');
  process.exit(1);
} else if (kind === 'worker') {
  process.on('SIGTERM', () => {});
  writeFileSync(resolve(dir, '.ready-' + process.env.FIXTURE_KIND), '');
  const timer = setInterval(() => {
    if (!existsSync(resolve(dir, '.release'))) return;
    clearInterval(timer);
    if (!['producer', 'rust'].includes(process.env.FIXTURE_KIND)) {
      const stage = resolve(dir, 'late-stage'); mkdirSync(stage);
      writeFileSync(resolve(stage, 'index.html'), 'late replacement');
      replaceBuild(stage, dist);
    }
    process.exit(0);
  }, 50);
} else {
  process.on('SIGTERM', () => { if (process.env.FIXTURE_STUBBORN !== '1') process.exit(0); });
  const worker = spawn(process.execPath, [import.meta.filename, 'worker'], {
    env: { ...process.env, FIXTURE_KIND: kind }, stdio: ['ignore', 'inherit', 'inherit'],
  });
  worker.once('exit', code => process.exit(code));
}
