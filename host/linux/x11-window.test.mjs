// Linux X11 desktop window check under Xvfb (LLP 1015 §7, #3292).
// Exercises the built app against a virtual X server using only X server CLI
// tools (Xvfb, xdotool, xprop, xwininfo, xwd) so Exact's sources name no X
// protocol crate.
import { expect } from 'bun:test';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { createConnection, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { depInfoChanges, depInfoNewer } from '../../scripts/agent-launch.mjs';
import { jsonLines } from '../../scripts/agent-wire.mjs';
import { linuxBinary, resolveApp } from '../../scripts/app.mjs';
import { need, notApplicable } from '../../scripts/coverage.mjs';
import { decodePng } from '../../scripts/png.mjs';

const ROOT = resolve(import.meta.dir, '../..');
const TOOLS = ['Xvfb', 'xdotool', 'xprop', 'xwininfo', 'xwd'];
// 420x190 keeps `address` in view while overflowing Lights' 247 px page so wheel scrolling is observable.
const SIZE = [420, 190];
const WHEEL_LINE_PX = 48;
const PRESENTED_LINE = `exact: X11 window presented ${SIZE[0]}x${SIZE[1]}`;
const BUILD_TIMEOUT_MS = 600_000;
const TEST_TIMEOUT_MS = BUILD_TIMEOUT_MS + 60_000;
const WAIT_MS = 15_000;
const TOOL_TIMEOUT_MS = 10_000;
const POLL_MS = 50;

function missingTools() {
  const absent = TOOLS.filter(tool => !Bun.which(tool));
  return absent.length ? `install ${absent.join(', ')} on PATH` : null;
}

const x11Test = process.platform !== 'linux'
  ? notApplicable('X11 desktop window checks run on Linux only')
  : need('x11-tools', missingTools());

/** Ensure `lights-linux` exists and matches current sources, reusing a fresh build. */
function ensureLightsBinary() {
  if (process.env.EXACT_LINUX_BIN) return process.env.EXACT_LINUX_BIN;
  const app = resolveApp('lights');
  const bin = linuxBinary(app);
  if (existsSync(bin) && depInfoChanges(bin, app).length === 0) return bin;
  const built = spawnSync(process.execPath, [resolve(ROOT, 'scripts/build-linux.mjs'), 'lights'], {
    cwd: ROOT,
    env: process.env,
    encoding: 'utf8',
    timeout: BUILD_TIMEOUT_MS,
  });
  if (built.error) {
    throw new Error(`building lights-linux failed: ${built.error.message}`);
  }
  if (built.status !== 0) {
    throw new Error(`building lights-linux failed (exit ${built.status}):\n${built.stderr}\n${built.stdout}`);
  }
  return bin;
}

/** Ensure the `contract` compiler binary exists and matches current sources. */
function ensureContractBinary() {
  if (process.env.EXACT_CONTRACT) return process.env.EXACT_CONTRACT;
  const targetDir = process.env.CARGO_TARGET_DIR ?? resolve(ROOT, 'target');
  for (const profile of ['debug', 'host-dev']) {
    const bin = resolve(targetDir, profile, 'contract');
    if (
      existsSync(bin) &&
      existsSync(`${bin}.d`) &&
      depInfoNewer(statSync(bin).mtimeMs, bin, `${bin}.d`, ROOT).length === 0
    ) {
      return bin;
    }
  }
  const built = spawnSync('cargo', ['build', '-p', 'contract', '--bin', 'contract'], {
    cwd: ROOT,
    env: process.env,
    encoding: 'utf8',
    timeout: BUILD_TIMEOUT_MS,
  });
  if (built.error) {
    throw new Error(`building contract failed: ${built.error.message}`);
  }
  if (built.status !== 0) {
    throw new Error(`building contract failed (exit ${built.status}):\n${built.stderr}\n${built.stdout}`);
  }
  return resolve(targetDir, 'debug', 'contract');
}

/** Private XDG, runtime, bus, and scale env under `scratch` so children never touch host desktop state. */
function privateXdgEnv(scratch, dataDirName) {
  const runtimeDir = resolve(scratch, 'xdg-runtime');
  mkdirSync(runtimeDir, { recursive: true, mode: 0o700 });
  return {
    XDG_DATA_HOME: resolve(scratch, dataDirName),
    XDG_CACHE_HOME: resolve(scratch, 'xdg-cache'),
    XDG_CONFIG_HOME: resolve(scratch, 'xdg-config'),
    XDG_STATE_HOME: resolve(scratch, 'xdg-state'),
    XDG_RUNTIME_DIR: runtimeDir,
    DBUS_SESSION_BUS_ADDRESS: `unix:path=${resolve(runtimeDir, 'bus')}`,
    AT_SPI_BUS_ADDRESS: '',
    EXACT_CACHE: resolve(scratch, 'exact-cache'),
    WINIT_X11_SCALE_FACTOR: '1',
  };
}

/** Clean environment shared by the X11 window and headless captures for pixel parity. */
function baseEnv(scratch, dataDirName, extra = {}) {
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (key.startsWith('EXACT_') && !Object.hasOwn(extra, key)) delete env[key];
  }
  for (const key of [
    'DISPLAY',
    'WAYLAND_DISPLAY',
    'WAYLAND_SOCKET',
    'DBUS_SESSION_BUS_ADDRESS',
    'AT_SPI_BUS_ADDRESS',
    'XDG_ACTIVATION_TOKEN',
    'DESKTOP_STARTUP_ID',
    'WINIT_X11_SCALE_FACTOR',
    'WINIT_HIDPI_FACTOR',
    'RESOURCE_NAME',
    'XMODIFIERS',
  ]) {
    if (!Object.hasOwn(extra, key)) delete env[key];
  }
  return {
    ...env,
    ...privateXdgEnv(scratch, dataDirName),
    EXACT_SIZE: `${SIZE[0]}x${SIZE[1]}`,
    EXACT_PAINTER: 'cpu',
    EXACT_FONTS: resolve(ROOT, 'scripts/fixtures/fonts/assets'),
    EXACT_FONT: 'DejaVu Sans',
    EXACT_ASSETS: resolve(ROOT, 'apps/lights'),
    ...extra,
  };
}

/** Launch `bin` in headless agent mode (`EXACT_AGENT=1`) with the same scrubbed env as the X11 app. */
async function openHeadlessAgent(bin, env) {
  const child = spawn(bin, [], { env, stdio: ['pipe', 'pipe', 'pipe'] });
  const hostLines = [];
  child.stderr.on('data', chunk => {
    for (const line of String(chunk).split('\n')) {
      if (line) hostLines.push(line);
    }
  });
  const closed = new Promise(done => child.once('close', done));
  const lines = jsonLines(child.stdout, child.stdin, hostLines);
  child.once('error', error => lines.fail(`agent launch failed: ${error.message}`));
  child.once('exit', (code, signal) => lines.fail(`agent exited (${code}/${signal}): ${hostLines.join('\n')}`));
  const close = async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.stdin.on('error', () => {});
      try { child.stdin.end(); } catch {}
      await Promise.race([closed, new Promise(done => setTimeout(done, 2000))]);
      if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
    }
    await closed;
  };
  const ask = async req => {
    const reply = await Promise.race([
      lines.ask(req),
      new Promise((_, reject) => setTimeout(() => reject(new Error(`agent ${req.op} timed out: ${hostLines.join('\n')}`)), WAIT_MS)),
    ]);
    if (reply?.error) throw new Error(`agent ${req.op} failed: ${reply.error}`);
    return reply;
  };
  try {
    const ready = await Promise.race([
      lines.next(),
      new Promise((_, reject) => setTimeout(() => reject(new Error(`agent never became ready: ${hostLines.join('\n')}`)), WAIT_MS)),
    ]);
    if (!ready?.ready) throw new Error(`unexpected agent ready line: ${JSON.stringify(ready)}`);
  } catch (error) {
    await close();
    throw error;
  }
  return { ask, close };
}

/** Decode an XWD v7 32-bit ZPixmap dump (`xwd -id <wid> -silent`) to opaque RGBA. */
function decodeXwd(buf) {
  if (buf.byteLength < 100) throw new Error(`truncated XWD header (${buf.byteLength} bytes)`);
  const view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  const headerSize = view.getUint32(0, false);
  const version = view.getUint32(4, false);
  const format = view.getUint32(8, false);
  const width = view.getUint32(16, false);
  const height = view.getUint32(20, false);
  const byteOrder = view.getUint32(28, false);
  const bpp = view.getUint32(44, false);
  const stride = view.getUint32(48, false);
  const rMask = view.getUint32(56, false);
  const gMask = view.getUint32(60, false);
  const bMask = view.getUint32(64, false);
  const ncolors = view.getUint32(76, false);
  if (version !== 7 || format !== 2 || bpp !== 32) {
    throw new Error(`unsupported XWD format: version=${version} format=${format} bpp=${bpp}`);
  }
  const shift = mask => {
    let bits = 0;
    while (mask && bits < 32 && ((mask >>> bits) & 1) === 0) bits++;
    return bits;
  };
  const rs = shift(rMask), gs = shift(gMask), bs = shift(bMask);
  const offset = headerSize + ncolors * 12;
  const littleEndian = byteOrder === 0;
  if (offset + height * stride > buf.byteLength) {
    throw new Error(`truncated XWD image data (${buf.byteLength} bytes for ${width}x${height})`);
  }
  const data = new Uint8Array(width * height * 4);
  let alphaMin = 255;
  for (let y = 0; y < height; y++) {
    const row = offset + y * stride;
    for (let x = 0; x < width; x++) {
      const pixel = view.getUint32(row + x * 4, littleEndian);
      const out = (y * width + x) * 4;
      data[out] = (pixel & rMask) >>> rs;
      data[out + 1] = (pixel & gMask) >>> gs;
      data[out + 2] = (pixel & bMask) >>> bs;
      data[out + 3] = 255;
      const alpha = (pixel >>> 24) & 0xff;
      if (alpha < alphaMin) alphaMin = alpha;
    }
  }
  return { width, height, data, alphaMin };
}

function diffRgb(a, b) {
  if (a.width !== b.width || a.height !== b.height) {
    return { count: -1, detail: `size ${a.width}x${a.height} != ${b.width}x${b.height}` };
  }
  let count = 0;
  let detail = '';
  for (let i = 0; i < a.data.length; i += 4) {
    if (a.data[i] !== b.data[i] || a.data[i + 1] !== b.data[i + 1] || a.data[i + 2] !== b.data[i + 2]) {
      count++;
      if (!detail) {
        const px = i / 4;
        detail = `first diff at (${px % a.width},${Math.floor(px / a.width)}): ` +
          `[${a.data[i]},${a.data[i + 1]},${a.data[i + 2]}] != [${b.data[i]},${b.data[i + 1]},${b.data[i + 2]}]`;
      }
    }
  }
  return { count, detail };
}

/** Start one Xvfb on a kernel-chosen free display via `-displayfd` (no sleeps). */
async function startXvfb(extraArgs = [], env = process.env, screen = '1280x960x24') {
  const child = spawn(
    'Xvfb',
    ['-displayfd', '3', '-screen', '0', screen, '-nolisten', 'tcp', ...extraArgs],
    { env, stdio: ['ignore', 'ignore', 'pipe', 'pipe'] },
  );
  let err = '';
  child.stderr.on('data', chunk => { err += chunk; });
  const closed = new Promise(done => child.once('close', done));
  const stop = async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill('SIGTERM');
      await Promise.race([closed, new Promise(done => setTimeout(done, 3000))]);
      if (child.exitCode === null && child.signalCode === null) {
        child.kill('SIGKILL');
      }
    }
    await closed;
  };
  let display;
  try {
    display = await new Promise((resolveDisplay, reject) => {
      let out = '';
      const timer = setTimeout(() => reject(new Error(`Xvfb did not announce a display within ${WAIT_MS} ms: ${err}`)), WAIT_MS);
      child.stdio[3].on('data', chunk => {
        out += chunk;
        const line = out.indexOf('\n');
        if (line >= 0) {
          clearTimeout(timer);
          resolveDisplay(`:${out.slice(0, line).trim()}`);
        }
      });
      child.once('error', error => { clearTimeout(timer); reject(error); });
      child.once('exit', (code, signal) => {
        clearTimeout(timer);
        reject(new Error(`Xvfb exited (${code}/${signal}) before announcing a display: ${err}`));
      });
    });
  } catch (error) {
    await stop();
    throw error;
  }
  return { display, stop };
}

/** Launch the X11 app and resolve once its presented line appears on stdout. */
async function launchX11App(bin, env, waitMs = WAIT_MS, { closeStderr = false } = {}) {
  const child = spawn(bin, [], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  let stdout = '';
  let stderr = '';
  if (closeStderr) {
    child.stderr.destroy();
  } else {
    child.stderr.on('data', chunk => { stderr += chunk; });
  }
  const closed = new Promise(done => child.once('close', done));
  const stop = async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill('SIGTERM');
      await Promise.race([closed, new Promise(done => setTimeout(done, 3000))]);
      if (child.exitCode === null && child.signalCode === null) {
        child.kill('SIGKILL');
      }
    }
    await closed;
  };
  let presented;
  try {
    presented = await new Promise((resolveLine, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`timed out waiting for "${PRESENTED_LINE}"\nstdout: ${stdout}\nstderr: ${stderr}`));
      }, waitMs);
      child.stdout.on('data', chunk => {
        stdout += chunk;
        if (stdout.includes(PRESENTED_LINE)) {
          clearTimeout(timer);
          resolveLine(PRESENTED_LINE);
        }
      });
      child.once('error', error => { clearTimeout(timer); reject(error); });
      child.once('exit', (code, signal) => {
        clearTimeout(timer);
        reject(new Error(`app exited (${code}/${signal}) before presenting\nstdout: ${stdout}\nstderr: ${stderr}`));
      });
    });
  } catch (error) {
    await stop();
    throw error;
  }
  return {
    presented,
    alive: () => child.exitCode === null && child.signalCode === null,
    stderr: () => stderr,
    stop,
  };
}

function runTool(cmd, args, env, { maxBuffer = 4 << 20, timeout = TOOL_TIMEOUT_MS } = {}) {
  const r = spawnSync(cmd, args, { env, maxBuffer, timeout });
  if (r.error) {
    throw new Error(`${cmd} ${args.join(' ')} failed: ${r.error.message}`);
  }
  if (r.status !== 0) {
    throw new Error(`${cmd} ${args.join(' ')} failed (exit ${r.status}, signal ${r.signal ?? 'none'}): ${r.stderr?.toString() ?? ''}`);
  }
  return r.stdout;
}

/** Poll `xwd` cheaply until the window's pixels match `expected` (bounded). */
async function waitForPixels(wid, env, expected, deadlineMs = 5000) {
  const deadline = Date.now() + deadlineMs;
  const maxTries = Math.ceil(deadlineMs / POLL_MS) + 1;
  let last = { count: -1, detail: 'never captured', alphaMin: 0 };
  for (let i = 0; i < maxTries; i++) {
    const shot = decodeXwd(runTool('xwd', ['-id', wid, '-silent'], env, { maxBuffer: 64 << 20 }));
    last = { ...diffRgb(expected, shot), alphaMin: shot.alphaMin };
    if (last.count === 0 || Date.now() >= deadline) return last;
    await new Promise(done => setTimeout(done, POLL_MS));
  }
  return last;
}

function unreachableDisplay() {
  for (let n = 59999; n > 59899; n--) {
    if (!existsSync(`/tmp/.X11-unix/X${n}`)) return `:${n}`;
  }
  throw new Error('could not find an unused display number for stale-DISPLAY check');
}

/** Listen on a loopback X11 TCP port that accepts connections without answering the handshake. */
async function startSilentX11Display() {
  const sockets = new Set();
  let accepted = 0;
  for (let disp = 95; disp < 195; disp++) {
    const server = createServer(socket => {
      accepted++;
      sockets.add(socket);
      socket.on('close', () => sockets.delete(socket));
    });
    const bound = await new Promise(resolveBound => {
      server.once('error', () => resolveBound(false));
      server.once('listening', () => resolveBound(true));
      server.listen(6000 + disp, '127.0.0.1');
    });
    if (bound) {
      return {
        display: `127.0.0.1:${disp}`,
        accepted: () => accepted,
        stop: async () => {
          for (const s of sockets) s.destroy();
          await new Promise(done => server.close(done));
        },
      };
    }
    server.close();
  }
  throw new Error('could not bind a free loopback port for silent-DISPLAY check');
}

/** Proxy a loopback X11 TCP display to `xvfbDisplay`, optionally delaying or stalling replies. */
async function startX11Proxy(
  xvfbDisplay,
  { delayMs = 0, delayedBatches = 0, stallAfterClientBytes = Infinity, onStall = null } = {},
) {
  const sockPath = `/tmp/.X11-unix/X${xvfbDisplay.slice(1)}`;
  const sockets = new Set();
  const timers = new Set();
  let batches = 0;
  let clientBytes = 0;
  let stalled = false;
  for (let disp = 95; disp < 195; disp++) {
    const server = createServer(client => {
      sockets.add(client);
      const upstream = createConnection(sockPath);
      sockets.add(upstream);
      client.on('data', chunk => {
        clientBytes += chunk.length;
        if (!upstream.destroyed) upstream.write(chunk);
      });
      let chain = Promise.resolve();
      upstream.on('data', chunk => {
        batches++;
        if (clientBytes >= stallAfterClientBytes) {
          if (!stalled) {
            stalled = true;
            onStall?.();
          }
          return;
        }
        const wait = batches <= delayedBatches ? delayMs : 0;
        chain = chain.then(() => new Promise(done => {
          if (wait === 0) {
            if (!client.destroyed) client.write(chunk);
            done();
            return;
          }
          const t = setTimeout(() => {
            timers.delete(t);
            if (!client.destroyed) client.write(chunk);
            done();
          }, wait);
          timers.add(t);
        }));
      });
      client.on('close', () => { sockets.delete(client); upstream.destroy(); });
      upstream.on('close', () => { sockets.delete(upstream); client.destroy(); });
      client.on('error', () => upstream.destroy());
      upstream.on('error', () => client.destroy());
    });
    const bound = await new Promise(resolveBound => {
      server.once('error', () => resolveBound(false));
      server.once('listening', () => resolveBound(true));
      server.listen(6000 + disp, '127.0.0.1');
    });
    if (bound) {
      return {
        display: `127.0.0.1:${disp}`,
        batches: () => batches,
        clientBytes: () => clientBytes,
        stalled: () => stalled,
        stop: async () => {
          for (const t of timers) clearTimeout(t);
          timers.clear();
          for (const s of sockets) s.destroy();
          sockets.clear();
          await Promise.race([
            new Promise(done => server.close(done)),
            new Promise(done => setTimeout(done, 2000)),
          ]);
        },
      };
    }
    server.close();
  }
  throw new Error('could not bind a free loopback port for X11 proxy check');
}

/** Run `bin` asynchronously until exit (bounded) so in-process servers keep servicing sockets. */
async function runToExit(bin, env, { timeoutMs = WAIT_MS, closeStderr = false } = {}) {
  const child = spawn(bin, [], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  let stdout = '';
  let stderr = '';
  child.stdout.on('data', chunk => { stdout += chunk; });
  if (closeStderr) {
    child.stderr.destroy();
  } else {
    child.stderr.on('data', chunk => { stderr += chunk; });
  }
  return await new Promise((resolveExit, reject) => {
    const timer = setTimeout(() => {
      child.kill('SIGKILL');
      reject(new Error(`child timed out after ${timeoutMs} ms\nstdout: ${stdout}\nstderr: ${stderr}`));
    }, timeoutMs);
    child.once('error', error => { clearTimeout(timer); reject(error); });
    child.once('close', (status, signal) => {
      clearTimeout(timer);
      resolveExit({ status, signal, stdout, stderr });
    });
  });
}

x11Test('X11 window maps with title and WM_CLASS, refuses non-24-bit roots and oversized sizes, handles 4K SHM resize, non-SHM paint, NUL titles, non-UTF-8 task names on slow/silent/post-build-stall/stale DISPLAY, closed-stderr refusals, and matches headless pixels across wheel and key input', async () => {
  const bin = ensureLightsBinary();
  const contractBin = ensureContractBinary();
  const scratch = mkdtempSync(resolve(tmpdir(), 'exact-x11-'));
  let xvfb;
  let depthXvfb;
  let noRandrXvfb;
  let shm4kXvfb;
  let noShmXvfb;
  let silentDisplay;
  let slowProxy;
  let stallProxy;
  let app;
  let slowApp;
  let nulApp;
  let tokenApp;
  let tokenEpipeApp;
  let shm4kApp;
  let noShmApp;
  let agent;
  try {
    // 1. Stale DISPLAY exits 1 naming DISPLAY and both ways out, without falling back to DRM.
    const staleDisplay = unreachableDisplay();
    const stale = spawnSync(bin, [], {
      env: baseEnv(scratch, 'stale-data', { DISPLAY: staleDisplay }),
      encoding: 'utf8',
      timeout: WAIT_MS,
    });
    expect(stale.error).toBeUndefined();
    expect(stale.status).toBe(1);
    expect(stale.stdout).not.toContain('window presented');
    expect(stale.stderr).toContain(`DISPLAY=${staleDisplay}`);
    expect(stale.stderr).toContain('unset DISPLAY');
    expect(stale.stderr).toContain('EXACT_DRM=<card>');
    expect(stale.stderr).not.toContain('/dev/dri');

    // 1b. A DISPLAY that accepts connections but never answers the X11 handshake times out cleanly.
    silentDisplay = await startSilentX11Display();
    const silentDisp = silentDisplay.display;
    const silent = await runToExit(bin, baseEnv(scratch, 'silent-data', { DISPLAY: silentDisp }));
    const silentAccepted = silentDisplay.accepted();
    await silentDisplay.stop();
    silentDisplay = null;
    expect(silentAccepted).toBeGreaterThan(0);
    expect(silent.signal).toBeNull();
    expect(silent.status).toBe(1);
    expect(silent.stderr).toContain(`DISPLAY=${silentDisp}`);
    expect(silent.stderr).toContain('timed out');
    expect(silent.stderr).toContain('unset DISPLAY');
    expect(silent.stderr).toContain('EXACT_DRM=<card>');

    // 1c. An X server missing RANDR exits 1 naming RANDR instead of aborting, even with stderr closed (EPIPE).
    const xvfbEnv = baseEnv(scratch, 'xvfb-data');
    noRandrXvfb = await startXvfb(['-extension', 'RANDR'], xvfbEnv);
    const noRandr = spawnSync(bin, [], {
      env: baseEnv(scratch, 'norandr-data', { DISPLAY: noRandrXvfb.display }),
      encoding: 'utf8',
      timeout: WAIT_MS,
    });
    const noRandrClosedErr = await runToExit(
      bin,
      baseEnv(scratch, 'norandr-epipe-data', { DISPLAY: noRandrXvfb.display }),
      { closeStderr: true },
    );
    const noRandrDisp = noRandrXvfb.display;
    await noRandrXvfb.stop();
    noRandrXvfb = null;
    expect(noRandr.error).toBeUndefined();
    expect(noRandr.signal).toBeNull();
    expect(noRandr.status).toBe(1);
    expect(noRandr.stderr).toContain(`DISPLAY=${noRandrDisp}`);
    expect(noRandr.stderr).toContain('RANDR');
    expect(noRandr.stderr).toContain('unset DISPLAY');
    expect(noRandr.stderr).toContain('EXACT_DRM=<card>');
    expect(noRandrClosedErr.signal).toBeNull();
    expect(noRandrClosedErr.status).toBe(1);

    // 2. Capture headless references using the same scrubbed env (never inheriting caller storage settings).
    const headlessFirstPath = resolve(scratch, 'headless-first.png');
    const shot0 = spawnSync(bin, [], {
      env: baseEnv(scratch, 'shot-data', { EXACT_SHOT: headlessFirstPath }),
      encoding: 'utf8',
      timeout: WAIT_MS,
    });
    expect(shot0.error).toBeUndefined();
    expect(shot0.status, shot0.stderr).toBe(0);
    const headlessFirst = decodePng(readFileSync(headlessFirstPath));

    agent = await openHeadlessAgent(bin, baseEnv(scratch, 'agent-data', { EXACT_AGENT: '1' }));
    const tree = await agent.ask({ op: 'tree' });
    const nodeByTestId = name => {
      const found = tree.nodes.find(n => n.props?.testId === name);
      if (!found) throw new Error(`missing testId "${name}" in headless tree`);
      return found.id;
    };
    const addressId = nodeByTestId('address');
    const unavailableId = nodeByTestId('unavailable');
    const addrBox = (await agent.ask({ op: 'layout', id: addressId })).node.space.viewport;
    // Upstream winit 0.30.13 emits MouseWheel on both XI_ButtonPress and XI_ButtonRelease
    // for non-emulated X11 buttons 4..=7 (XTEST click 5/4), delivering two 48 px steps per click (QUEUE.md).
    await agent.ask({ op: 'tap', id: unavailableId, wheel: [0, WHEEL_LINE_PX] });
    await agent.ask({ op: 'tap', id: unavailableId, wheel: [0, WHEEL_LINE_PX] });
    const headlessWheeledPath = resolve(scratch, 'headless-wheeled.png');
    await agent.ask({ op: 'screenshot', path: headlessWheeledPath });
    const headlessWheeled = decodePng(readFileSync(headlessWheeledPath));
    expect(diffRgb(headlessFirst, headlessWheeled).count).toBeGreaterThan(0);

    await agent.ask({ op: 'tap', id: unavailableId, wheel: [0, -WHEEL_LINE_PX] });
    await agent.ask({ op: 'tap', id: unavailableId, wheel: [0, -WHEEL_LINE_PX] });
    await agent.ask({ op: 'tap', id: addressId });
    await agent.ask({ op: 'type', id: addressId, text: 'Abc-1' });
    const headlessTypedPath = resolve(scratch, 'headless-typed.png');
    await agent.ask({ op: 'screenshot', path: headlessTypedPath });
    await agent.close();
    agent = null;
    const headlessTyped = decodePng(readFileSync(headlessTypedPath));
    expect(diffRgb(headlessFirst, headlessTyped).count).toBeGreaterThan(0);

    // 3. Start Xvfb (depth 24), verify out-of-range X11 dimensions exit 1 cleanly, then launch on its DISPLAY.
    xvfb = await startXvfb([], xvfbEnv);
    const oversize = spawnSync(bin, [], {
      env: baseEnv(scratch, 'oversize-data', { DISPLAY: xvfb.display, EXACT_SIZE: '65536x100' }),
      encoding: 'utf8',
      timeout: WAIT_MS,
    });
    expect(oversize.error).toBeUndefined();
    expect(oversize.signal).toBeNull();
    expect(oversize.status).toBe(1);
    expect(oversize.stderr).toContain('65536');
    expect(oversize.stderr).toContain('65535');

    const xenv = baseEnv(scratch, 'x11-data', { DISPLAY: xvfb.display });
    app = await launchX11App(bin, xenv);
    expect(app.presented).toBe(PRESENTED_LINE);

    // 4. Verify mapped window, title, WM_CLASS (app id in both halves), and size.
    // Search once without `--sync` so a WM_CLASS regression fails immediately instead of hanging.
    const wid = runTool('xdotool', ['search', '--class', 'com.exact.lights'], xenv)
      .toString('utf8')
      .trim()
      .split(/\s+/)[0];
    expect(wid).toMatch(/^\d+$/);

    const props = runTool('xprop', ['-id', wid, 'WM_CLASS', 'WM_NAME', '_NET_WM_NAME'], xenv).toString('utf8');
    expect(props).toContain('WM_CLASS(STRING) = "com.exact.lights", "com.exact.lights"');
    expect(props).toContain('WM_NAME(STRING) = "Lights"');

    const info = runTool('xwininfo', ['-id', wid], xenv).toString('utf8');
    expect(info).toContain('Map State: IsViewable');
    expect(info).toContain(`Width: ${SIZE[0]}`);
    expect(info).toContain(`Height: ${SIZE[1]}`);

    // 5. First frame pixels equal the headless buffer pixel for pixel.
    const firstDiff = await waitForPixels(wid, xenv, headlessFirst);
    expect(firstDiff.count, firstDiff.detail).toBe(0);

    // 6. Synthetic XTEST wheel down and back up match headless wheel scrolling.
    const midX = String(Math.round(SIZE[0] / 2));
    const midY = String(Math.round(SIZE[1] / 2));
    runTool('xdotool', ['mousemove', '--window', wid, '--sync', midX, midY, 'click', '5'], xenv);
    const wheeledDiff = await waitForPixels(wid, xenv, headlessWheeled);
    expect(wheeledDiff.count, wheeledDiff.detail).toBe(0);

    runTool('xdotool', ['click', '4'], xenv);
    const unwheeledDiff = await waitForPixels(wid, xenv, headlessFirst);
    expect(unwheeledDiff.count, unwheeledDiff.detail).toBe(0);

    // 7. Synthetic XTEST click + mixed-case typing + BackSpace equals headless tap + type.
    const cx = String(Math.round(addrBox.x + addrBox.w / 2));
    const cy = String(Math.round(addrBox.y + addrBox.h / 2));
    runTool('xdotool', ['windowfocus', '--sync', wid, 'mousemove', '--window', wid, '--sync', cx, cy, 'click', '1'], xenv);
    runTool('xdotool', ['type', '--delay', '0', 'Abc-12'], xenv);
    runTool('xdotool', ['key', 'BackSpace'], xenv);

    const typedDiff = await waitForPixels(wid, xenv, headlessTyped);
    expect(typedDiff.count, typedDiff.detail).toBe(0);

    await app.stop();
    app = null;

    // 8. A slow X server that keeps answering past 5 s total still finishes startup and presents,
    //    even when launched via a filename whose 15-byte Linux task name splits a UTF-8 sequence.
    const utf8SplitLink = resolve(scratch, '12345678901234\u00e9-linux');
    symlinkSync(bin, utf8SplitLink);
    slowProxy = await startX11Proxy(xvfb.display, { delayMs: 225, delayedBatches: 28 });
    const slowStart = Date.now();
    slowApp = await launchX11App(
      utf8SplitLink,
      baseEnv(scratch, 'slow-data', { DISPLAY: slowProxy.display }),
      25_000,
    );
    const slowElapsed = Date.now() - slowStart;
    expect(slowApp.presented).toBe(PRESENTED_LINE);
    expect(slowElapsed).toBeGreaterThanOrEqual(5000);
    expect(slowApp.stderr()).not.toContain('exact: window:');
    await slowApp.stop();
    slowApp = null;
    await slowProxy.stop();
    slowProxy = null;

    // 8b. A server that answers EventLoop::build() then goes silent during window creation still times out cleanly.
    let rootChildrenAtStall = '';
    stallProxy = await startX11Proxy(xvfb.display, {
      stallAfterClientBytes: 3100,
      onStall: () => {
        rootChildrenAtStall = runTool('xwininfo', ['-root', '-children'], xenv).toString('utf8');
      },
    });
    const stallDisp = stallProxy.display;
    const stalledRun = await runToExit(
      bin,
      baseEnv(scratch, 'stall-create-data', { DISPLAY: stallDisp }),
    );
    const didStall = stallProxy.stalled();
    const stalledBytes = stallProxy.clientBytes();
    await stallProxy.stop();
    stallProxy = null;
    expect(didStall).toBe(true);
    expect(stalledBytes).toBeGreaterThanOrEqual(3100);
    // Confirm the client window was already created on Xvfb (i.e. EventLoop::build() had returned) before stalling.
    expect(rootChildrenAtStall).toMatch(/\b[1-9]\d* child(?:ren)?:/);
    expect(stalledRun.signal).toBeNull();
    expect(stalledRun.status).toBe(1);
    expect(stalledRun.stdout).not.toContain('window presented');
    expect(stalledRun.stderr).toContain(`DISPLAY=${stallDisp}`);
    expect(stalledRun.stderr).toContain('timed out');
    expect(stalledRun.stderr).toContain('unset DISPLAY');
    expect(stalledRun.stderr).toContain('EXACT_DRM=<card>');

    // 9. A valid Contract title containing an embedded NUL updates X11 _NET_WM_NAME without aborting
    //    (queried as raw hex bytes so the assertion is locale-independent under LC_ALL=C and UTF-8).
    const nulContract = resolve(scratch, 'nul-title.contract');
    const nulPlan = resolve(scratch, 'nul-title.plan');
    writeFileSync(nulContract, 'component App\n  view\n    column\n      head title="a\\u{0}b"\n      text "ok"\n');
    const builtNul = spawnSync(contractBin, ['build', nulContract, '-o', nulPlan], { encoding: 'utf8', timeout: WAIT_MS });
    expect(builtNul.error).toBeUndefined();
    expect(builtNul.status, builtNul.stderr).toBe(0);
    const nulEnv = baseEnv(scratch, 'nul-data', { DISPLAY: xvfb.display, EXACT_PLAN: nulPlan });
    nulApp = await launchX11App(bin, nulEnv);
    const nulWid = runTool('xdotool', ['search', '--class', 'com.exact.lights'], nulEnv)
      .toString('utf8')
      .trim()
      .split(/\s+/)[0];
    const expectedNulHex = '_NET_WM_NAME(UTF8_STRING) = 0x61, 0xef, 0xbf, 0xbd, 0x62';
    let nulProps = '';
    const titleDeadline = Date.now() + 5000;
    for (let i = 0; i < 100; i++) {
      nulProps = runTool('xprop', ['-id', nulWid, '-f', '_NET_WM_NAME', '8x', '_NET_WM_NAME'], nulEnv).toString('utf8');
      if (nulProps.includes(expectedNulHex) || Date.now() >= titleDeadline) break;
      await new Promise(done => setTimeout(done, POLL_MS));
    }
    expect(nulApp.alive()).toBe(true);
    expect(nulProps).toContain(expectedNulHex);
    expect(nulApp.stderr()).toBe('');
    await nulApp.stop();
    nulApp = null;

    // 10. Launching with a startup activation token refuses xdg_activation_v1 once by name,
    //     and still presents cleanly when stderr is closed (EPIPE-safe refusal write).
    tokenApp = await launchX11App(
      bin,
      baseEnv(scratch, 'token-data', { DISPLAY: xvfb.display, XDG_ACTIVATION_TOKEN: 'probe-token' }),
    );
    const tokenRefusals = tokenApp.stderr;
    await tokenApp.stop();
    tokenApp = null;
    const activationLines = tokenRefusals()
      .split('\n')
      .filter(line => line.includes('xdg_activation_v1'));
    expect(activationLines).toHaveLength(1);

    tokenEpipeApp = await launchX11App(
      bin,
      baseEnv(scratch, 'token-epipe-data', { DISPLAY: xvfb.display, XDG_ACTIVATION_TOKEN: 'probe-token' }),
      WAIT_MS,
      { closeStderr: true },
    );
    expect(tokenEpipeApp.presented).toBe(PRESENTED_LINE);
    expect(tokenEpipeApp.alive()).toBe(true);
    await tokenEpipeApp.stop();
    tokenEpipeApp = null;

    await xvfb.stop();
    xvfb = null;

    // 11. 16-bit and 30-bit X11 root visuals are refused cleanly by name (upstream softbuffer 0.4.8
    //     requires a 24-bit or 32-bit TrueColor root visual and has no opaque fallback visual API).
    for (const depth of [16, 30]) {
      depthXvfb = await startXvfb([], xvfbEnv, `1280x960x${depth}`);
      const disp = depthXvfb.display;
      const refusedDepth = await runToExit(
        bin,
        baseEnv(scratch, `depth${depth}-data`, { DISPLAY: disp }),
      );
      await depthXvfb.stop();
      depthXvfb = null;
      expect(refusedDepth.signal).toBeNull();
      expect(refusedDepth.status).toBe(1);
      expect(refusedDepth.stdout).not.toContain('window presented');
      expect(refusedDepth.stderr).toContain(`DISPLAY=${disp}`);
      expect(refusedDepth.stderr).toContain('24-bit or 32-bit TrueColor');
      expect(refusedDepth.stderr).toContain('unset DISPLAY');
      expect(refusedDepth.stderr).toContain('EXACT_DRM=<card>');
    }

    // 12. 3840x2160 resize over MIT-SHM matches headless pixels, and non-SHM wire presentation
    //     at normal size matches headless pixels within softbuffer 0.4.8's single-request limit.
    const headless4kPath = resolve(scratch, 'headless-4k.png');
    const shot4k = spawnSync(bin, [], {
      env: baseEnv(scratch, 'shot-4k-data', { EXACT_SIZE: '3840x2160', EXACT_SHOT: headless4kPath }),
      encoding: 'utf8',
      timeout: WAIT_MS,
    });
    expect(shot4k.error).toBeUndefined();
    expect(shot4k.status, shot4k.stderr).toBe(0);
    const headless4k = decodePng(readFileSync(headless4kPath));

    shm4kXvfb = await startXvfb([], xvfbEnv, '4096x2560x24');
    const shm4kEnv = baseEnv(scratch, 'shm-4k-data', { DISPLAY: shm4kXvfb.display });
    shm4kApp = await launchX11App(bin, shm4kEnv);
    const shm4kWid = runTool('xdotool', ['search', '--class', 'com.exact.lights'], shm4kEnv)
      .toString('utf8')
      .trim()
      .split(/\s+/)[0];
    runTool('xdotool', ['windowsize', '--sync', shm4kWid, '3840', '2160'], shm4kEnv);
    const resizeDiff = await waitForPixels(shm4kWid, shm4kEnv, headless4k, 10_000);
    expect(resizeDiff.count, `4k MIT-SHM resize: ${resizeDiff.detail}`).toBe(0);
    expect(shm4kApp.alive()).toBe(true);
    expect(shm4kApp.stderr()).not.toContain('exact: window:');
    await shm4kApp.stop();
    shm4kApp = null;
    await shm4kXvfb.stop();
    shm4kXvfb = null;

    noShmXvfb = await startXvfb(['-extension', 'MIT-SHM'], xvfbEnv);
    const noShmEnv = baseEnv(scratch, 'noshm-data', { DISPLAY: noShmXvfb.display });
    noShmApp = await launchX11App(bin, noShmEnv);
    const noShmWid = runTool('xdotool', ['search', '--class', 'com.exact.lights'], noShmEnv)
      .toString('utf8')
      .trim()
      .split(/\s+/)[0];
    const noShmDiff = await waitForPixels(noShmWid, noShmEnv, headlessFirst);
    expect(noShmDiff.count, `non-SHM wire paint: ${noShmDiff.detail}`).toBe(0);
    expect(noShmApp.alive()).toBe(true);
    expect(noShmApp.stderr()).not.toContain('exact: window:');
    await noShmApp.stop();
    noShmApp = null;
    await noShmXvfb.stop();
    noShmXvfb = null;
  } finally {
    await agent?.close?.().catch(() => {});
    await noShmApp?.stop?.().catch(() => {});
    await shm4kApp?.stop?.().catch(() => {});
    await tokenEpipeApp?.stop?.().catch(() => {});
    await tokenApp?.stop?.().catch(() => {});
    await nulApp?.stop?.().catch(() => {});
    await slowApp?.stop?.().catch(() => {});
    await app?.stop?.().catch(() => {});
    await stallProxy?.stop?.().catch(() => {});
    await slowProxy?.stop?.().catch(() => {});
    await noShmXvfb?.stop?.().catch(() => {});
    await shm4kXvfb?.stop?.().catch(() => {});
    await depthXvfb?.stop?.().catch(() => {});
    await noRandrXvfb?.stop?.().catch(() => {});
    await silentDisplay?.stop?.().catch(() => {});
    await xvfb?.stop?.().catch(() => {});
    rmSync(scratch, { recursive: true, force: true });
  }
}, TEST_TIMEOUT_MS);
