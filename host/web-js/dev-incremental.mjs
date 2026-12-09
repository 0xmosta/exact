// Warm build-worker manager for `host/web-js/dev.mjs`: reuses one Bun process
// (with pre-imported Rolldown/TypeScript helpers, in-memory caches, and a
// resident `exact-web-js compile-serve` child) across edits while preserving
// process-group cancellation (`stopBuild`), `superseded`, and `EXACT_NO_CACHE=1`.

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { basename, dirname, relative, resolve } from 'node:path';
import { within } from '../../scripts/paths.mjs';
import { stopBuildTree } from '../web/dev-startup.mjs';
import { cacheDisabled } from './build-cache.mjs';

let worker = null;
let workerTag = null;
let buf = '';
let nextId = 1;
let active = null; // { id, log, finish }

function dropWorker(child) {
  if (worker !== child) return;
  worker = null;
  workerTag = null;
  buf = '';
}

function ensureWorker(root, env, hasMounts) {
  const tag = `${hasMounts ? 'mounts' : 'plain'}:${env.EXACT_WEB_CACHE_DIR ?? ''}:${env.CARGO_TARGET_DIR ?? ''}`;
  if (worker && worker.exitCode === null && worker.signalCode === null && workerTag === tag) {
    return worker;
  }
  if (worker) {
    const old = worker;
    dropWorker(old);
    void stopBuildTree(old);
  }
  const child = spawn(process.execPath, [resolve(root, 'host/web-js/build-worker.mjs')], {
    cwd: root,
    env: {
      ...env,
      ...(hasMounts ? { BUN_RUNTIME_TRANSPILER_CACHE_PATH: '0' } : {}),
    },
    stdio: ['pipe', 'pipe', 'pipe'],
    detached: process.platform !== 'win32',
    windowsHide: true,
  });
  worker = child;
  workerTag = tag;
  buf = '';
  child.stdin.on('error', () => {});
  child.stdout.on('data', chunk => {
    if (worker !== child) return;
    buf += chunk.toString('utf8');
    for (;;) {
      const nl = buf.indexOf('\n');
      if (nl < 0) break;
      const line = buf.slice(0, nl);
      buf = buf.slice(nl + 1);
      if (!line.trim()) continue;
      let msg;
      try { msg = JSON.parse(line); } catch { continue; }
      if (active && active.id === msg.id) {
        const cur = active;
        active = null;
        cur.finish(msg.status ?? 1, (msg.log ?? '') + cur.log, false);
      }
    }
  });
  child.stderr.on('data', chunk => {
    if (active && worker === child) active.log += chunk.toString('utf8');
  });
  child.on('exit', (code, signal) => {
    const wasCurrent = worker === child;
    dropWorker(child);
    if (wasCurrent && active) {
      const cur = active;
      active = null;
      cur.finish(code ?? (signal ? null : 1), cur.log, true);
    }
  });
  child.on('error', err => {
    const wasCurrent = worker === child;
    dropWorker(child);
    if (wasCurrent && active) {
      const cur = active;
      active = null;
      cur.finish(1, `${cur.log}${err.message}\n`, true);
    }
  });
  return child;
}

/** Run one JS dev build, using the warm worker unless `EXACT_NO_CACHE=1`.
 * Returns a handle compatible with `dev.mjs`'s `building` / `stopBuild`. */
export function runDevBuild({ root, args, env, compilerPath, hasMounts, isEdit, onDone }) {
  if (cacheDisabled(env)) {
    const child = spawn(process.execPath, [resolve(root, 'host/web-js/build.mjs'), ...args], {
      cwd: root,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: process.platform !== 'win32',
      windowsHide: true,
    });
    let log = '';
    child.stdout.on('data', d => { log += d; });
    child.stderr.on('data', d => { log += d; });
    child.on('exit', code => onDone(code, log, true));
    return child;
  }

  const child = ensureWorker(root, env, hasMounts);
  const id = nextId++;
  let doneCode = null;
  let doneSignal = null;

  const handle = {
    pid: child.pid,
    get exitCode() { return doneCode ?? child.exitCode; },
    get signalCode() { return doneSignal ?? child.signalCode; },
    escalate: null,
    once(event, listener) { return child.once(event, listener); },
    kill(signal) {
      doneSignal = signal;
      return child.kill(signal);
    },
  };

  active = {
    id,
    log: '',
    finish(code, log, exited) {
      doneCode = code;
      onDone(code, log, exited);
    },
  };

  const payload = {
    id,
    args,
    env: {
      EXACT_APP_DIR: env.EXACT_APP_DIR,
      EXACT_WEB_COMPILER: env.EXACT_WEB_COMPILER ?? null,
      EXACT_WEB_CACHE_DIR: env.EXACT_WEB_CACHE_DIR ?? null,
      EXACT_NO_CACHE: env.EXACT_NO_CACHE ?? null,
      EXACT_BACKEND_ORIGIN: env.EXACT_BACKEND_ORIGIN ?? null,
      EXACT_BACKEND_PROVENANCE: env.EXACT_BACKEND_PROVENANCE ?? null,
      EXACT_UPDATE_TRUST: env.EXACT_UPDATE_TRUST ?? null,
      EXACT_VERSION: env.EXACT_VERSION ?? null,
      EXACT_BUILD_NUMBER: env.EXACT_BUILD_NUMBER ?? null,
      SOURCE_DATE_EPOCH: env.SOURCE_DATE_EPOCH ?? null,
    },
    compilerPath: compilerPath ?? null,
    isEdit: Boolean(isEdit),
  };

  try {
    child.stdin.write(JSON.stringify(payload) + '\n');
  } catch (err) {
    if (active?.id === id) {
      active = null;
      dropWorker(child);
      queueMicrotask(() => onDone(1, `${err.message}\n`, true));
    }
  }
  return handle;
}

/** Stop the idle or active warm build worker (and its process group). */
export function stopBuildWorker() {
  const old = worker;
  if (!old) return Promise.resolve();
  dropWorker(old);
  return stopBuildTree(old);
}

/** Restart the warm worker before the next build (e.g. after a host source edit). */
export function resetBuildWorker() {
  void stopBuildWorker();
}

/** Watch Cargo source roots without opening redundant per-file watchers for
 * files already inside a watched directory root, grouping uncovered files by
 * parent directory so macOS FSEvents/kqueue stays bounded. */
export function createCargoWatcher({ packages, watchers, watch, changed, skipped, compilerInput, exists = existsSync }) {
  const dirs = [];
  const files = new Map();
  const watchDir = (dir, at) => {
    const key = `cargo-dir:${dir}:${at}`;
    if (packages.has(key) || !exists(at)) return;
    packages.add(key);
    dirs.push([dir, at]);
    const notify = changed(dir, skipped, true, null, at);
    watchers.push(watch(at, { recursive: true }, (event, name) => {
      const path = resolve(dir, name ?? '');
      if (/(?:^|[\\/])\.exact[\\/]shells(?:[\\/]|$)/.test(path)) return;
      if (name && !compilerInput(path) && !exists(path)) return;
      notify(event, name);
    }));
  };
  const watchFile = (dir, at, file) => {
    const base = basename(file);
    const full = resolve(at, base);
    const logical = resolve(dir, base);
    if (dirs.some(([wDir, wAt]) => within(wAt, full) && resolve(wDir, relative(wAt, full)) === logical)) return;
    const key = `cargo-files:${dir}:${at}`;
    let names = files.get(key);
    if (names) { names.add(base); return; }
    if (!exists(at)) return;
    names = new Set([base]);
    files.set(key, names);
    const notify = changed(dir, skipped, true, null, at);
    watchers.push(watch(at, { recursive: false }, (event, name) => {
      if (!name) { for (const n of names) notify(event, n); return; }
      if (!names.has(name)) return;
      const path = resolve(dir, name);
      if (/(?:^|[\\/])\.exact[\\/]shells(?:[\\/]|$)/.test(path)) return;
      if (!compilerInput(path) && !exists(path)) return;
      notify(event, name);
    }));
  };
  return (active, declared) => {
    const dirRoots = [], fileRoots = [];
    for (const input of active) (input.file ? fileRoots : dirRoots).push(input);
    for (const dir of dirRoots) {
      const source = declared(dir);
      watchDir(dir, dir);
      if (source && source !== dir) watchDir(dir, source);
    }
    for (const { file } of fileRoots) {
      const dir = dirname(file), source = declared(dir);
      watchFile(dir, dir, file);
      if (source && source !== dir) watchFile(dir, source, file);
    }
  };
}
