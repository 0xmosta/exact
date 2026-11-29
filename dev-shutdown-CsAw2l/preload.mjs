
import { mock } from 'bun:test';
import { appendFileSync, writeFileSync } from 'node:fs';
import * as files from 'node:fs';
import * as children from 'node:child_process';
import * as rust from "/Users/ccheever/projects/exact-wt-2225/scripts/rust.mjs";
import * as serve from "/Users/ccheever/projects/exact-wt-2225/host/web/serve.mjs";
import * as startup from "/Users/ccheever/projects/exact-wt-2225/host/web/dev-startup.mjs";
import * as modules from "/Users/ccheever/projects/exact-wt-2225/host/web-js/module.mjs";
import * as webBuild from "/Users/ccheever/projects/exact-wt-2225/host/web/build.mjs";
import * as sweep from "/Users/ccheever/projects/exact-wt-2225/scripts/sweep.mjs";
const spawn = children.spawn, spawnSync = children.spawnSync;
const watch = files.watch;
mock.module("/Users/ccheever/projects/exact-wt-2225/host/web/build.mjs", () => ({ ...webBuild, webSourceRoots: () => [] }));
mock.module("/Users/ccheever/projects/exact-wt-2225/scripts/sweep.mjs", () => ({ ...sweep, startSweep() {} }));
mock.module('node:fs', () => ({ ...files, watch(...args) {
  if (process.env.FIXTURE_PHASE !== 'queued-edit' || args[0] !== process.env.FIXTURE_DIR) return watch(...args);
  const callback = args.at(-1); let signalled = false;
  args[args.length - 1] = (...event) => {
    callback(...event);
    if (!signalled && String(event[1]) === 'app.contract') {
      signalled = true;
      // Stop after the watcher arms its timer, before that timer can fire.
      process.emit(process.env.FIXTURE_SIGNAL);
      writeFileSync(process.env.FIXTURE_DIR + '/.queued-signal', '');
    }
  };
  return watch(...args);
} }));
mock.module("/Users/ccheever/projects/exact-wt-2225/host/web-js/module.mjs", () => ({ ...modules,
  webCompiler: () => ({ cmd: 'cargo', pre: ['run', '-p', 'exact-web-js', '--'], done() {} }),
}));
const startupBuilds = startup.startupBuilds;
mock.module("/Users/ccheever/projects/exact-wt-2225/host/web/dev-startup.mjs", () => ({ ...startup,
  startupBuilds() {
    const owner = startupBuilds(); let handoffs = 0;
    return { ...owner, handoff(stop) {
      // Dispatch at the last startup instruction, before the serving handler owns shutdown.
      if (++handoffs === 2 && process.env.FIXTURE_PHASE === 'reader-handoff') {
        process.emit(process.env.FIXTURE_SIGNAL);
        writeFileSync(process.env.FIXTURE_DIR + '/.handoff', '');
      }
      owner.handoff(stop);
    } };
  },
}));
mock.module("/Users/ccheever/projects/exact-wt-2225/scripts/rust.mjs", () => ({ ...rust, rustInputs: () => [] }));
mock.module("/Users/ccheever/projects/exact-wt-2225/host/web/serve.mjs", () => ({ ...serve,
  syncStaticTree: () => false,
  // The resident checks the served shaders at startup, reaching the reflect tool's build when it is missing.
  applyShaderTreeChange: (app, target, validate) => { if (process.env.FIXTURE_PHASE === 'reflect') validate(target); },
}));
mock.module('node:child_process', () => ({ ...children,
  spawn(command, args, options) {
    let kind;
    if (args[0]?.endsWith('/host/web-js/build.mjs')) kind = 'js';
    else if (args[0]?.endsWith('/host/web/build.mjs')) kind = 'host';
    else if (args[0]?.endsWith('/scripts/rust.mjs')) kind = 'rust';
    else if (args.includes('inspect-table')) kind = 'inspect';
    else if (command === 'cargo' && args.includes('exact-js-bake')) kind = 'module-build';
    else if (command.endsWith('/exact-js-bake')) kind = 'module';
    else if (command === 'cargo' && args.includes('exact-web-js')) kind = 'reader';
    else if (command === 'cargo' && args.includes('exact-gpu-reflect')) kind = 'reflect';
    else if (command === 'cargo' && args.some(a => /-gpu(?:-extra)?$/.test(a))) kind = 'gpu';
    else if (command === 'cargo' && args[0] === 'run') kind = 'producer';
    if (!kind) throw new Error('unexpected tool: ' + command + ' ' + args.join(' '));
    if (kind.startsWith('module')) writeFileSync(process.env.FIXTURE_DIR + '/.' + kind + '.json', JSON.stringify({ command, args }));
    const child = spawn(process.execPath, [process.env.FIXTURE_TOOL, kind, ...args], options);
    appendFileSync(process.env.FIXTURE_DIR + '/.pids', child.pid + '\n');
    return child;
  },
  spawnSync(command, args, options) {
    if (command === 'cargo' && args.includes('exact-js-bake')) return spawnSync(process.execPath, [process.env.FIXTURE_TOOL, 'module-build'], options);
    if (command === 'cargo' && args.includes('exact-gpu-reflect')) return spawnSync(process.execPath, [process.env.FIXTURE_TOOL, 'reflect'], options);
    if (command !== 'cargo' || (args[0] !== 'metadata' && !args.includes('sources'))) return spawnSync(command, args, options);
    const value = args[0] === 'metadata' ? { packages: [] } : { sources: [], consulted: [], packages: [] };
    return { status: 0, stdout: JSON.stringify(value), stderr: '' };
  },
}));
