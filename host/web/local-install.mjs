// The development server's install pages and its Mac-local iOS build (LLP
// 1030.003 D6a/D6b), for either dev loop: the JS target's (host/web-js/dev.mjs)
// and the resident wasm loop (host/web/dev.mjs). Only a page read over
// loopback, from a loopback peer, carries the per-process token that starts
// a build; every reader gets the server's addresses.
// @ref LLP 1030.003#d6b--local-ios-installation
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { resolve } from 'node:path';
import { developmentInstallPage, installNetworkPage, localInstallURL, INSTALL_FILES, LOCAL_IOS_INSTALL_ENDPOINT } from '../../scripts/install-page.mjs';
import { phones, simulators } from '../apple/devices.mjs';
import { developmentURLScheme } from '../../scripts/app.mjs';
import { fileURLToPath } from 'node:url';

const root = resolve(fileURLToPath(new URL('../..', import.meta.url)));
const publicTarget = target => ({ id: target.id, kind: target.kind, name: target.name, model: target.model, os: target.os, state: target.state });
const simulatorOS = runtime => (/(?:^|\.)iOS-(\d+)-(\d+)(?:-(\d+))?$/.exec(runtime)?.slice(1).filter(Boolean).join('.') ?? runtime);

/** Dev-only opening instructions. Never infers installation or publishes a
 * build. `links` are the token-bearing opening links this Mac's development
 * clients admit for the page's origin (`developmentLinks`, LLP 1030.000 §7). */
export function developmentOpenPage(app, links = [], page = '/') {
  const escape = value => String(value).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const name = escape(app.displayName), crate = escape(app.crate('apple')), url = escape(page);
  const scheme = developmentURLScheme(app.id);
  const labels = { macos: 'Open in the Mac client', 'ios-simulator': 'Open in the Simulator client', ios: 'Open in the iPhone or iPad client' };
  const native = links.map(link => `<a class="native" href="${escape(link.href)}">${escape(labels[link.destination] ?? 'Open in native client')}</a>`).join('');
  return `<!doctype html><html lang="${escape(app.manifest.lang ?? 'en')}"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="referrer" content="no-referrer"><title>Open ${name}</title>
<style>body{font:17px/1.5 system-ui;margin:0;background:#f4f5f8;color:#172033}main{max-width:620px;margin:6vh auto;padding:28px}h1{line-height:1.15}a{color:#164bc4}nav{display:flex;flex-wrap:wrap;gap:14px;margin:28px 0}nav a{padding:12px 18px;border:1px solid #164bc4;border-radius:10px;text-decoration:none}nav a.native{background:#164bc4;color:white}input{box-sizing:border-box;width:100%;padding:12px;font:14px ui-monospace,monospace}pre{overflow:auto;background:#e7eaf0;padding:12px;border-radius:8px}small{color:#4b566b}</style>
<main><small>Exact · development</small><h1>Open ${name}</h1>
<p>One app URL. Use the browser here, or hand it to this app’s installed native development client.</p>
<nav>${native}<a id="browser" href="${url}">Continue in browser</a></nav>
${native ? '' : '<p id="status" role="status">No development client built on this Mac admits this server yet; build one with <code>--url</code> as below.</p>'}
<label for="url">App URL — also works in the native menu’s Open Project</label><input id="url" readonly value="${url}">
<details${native ? '' : ' open'}><summary>Need a native client?</summary><p>Build this app’s client from its source workspace against this server. A client built with <code>--url</code> opens <code>${scheme}://open?url=…&amp;token=…</code> links for that server only, with a token made for that build.</p>
<h2>macOS</h2><pre>bun host/apple/build.mjs ${crate} --bundle --url ${url}</pre><p>Open the printed <code>.app</code> once, then return here. This is a local development bundle, not a notarized download.</p>
<h2>iPhone / iPad</h2><pre>bun host/apple/build.mjs --device ${crate} --url ${url}</pre><p>Connect an unlocked, paired device to the signing Mac. Developer Mode and a matching provisioning profile are required. Allow Local Network access and keep the app visible; the dev server needs <code>--lan</code>.</p>
<p>For an external app, use its existing <code>EXACT_APP_DIR</code> setup. A cloud workspace needs a device-reachable URL and a Mac builder; automatic cloud builds, downloads and Exact2 Go are not available in this flow yet.</p></details>
<p><small>Open only a development server you trust. This page cannot detect whether a client is installed; it lists the clients built on this Mac. The native loader still checks compatibility and may refuse the app. LAN addresses require the same network.</small></p></main></html>`;
}

/** `app()` is the app being served now; `origins` and `port` are the
 * addresses the server printed, `listener` the address it is bound to. */
export function localInstaller({ app, origins, port, gate, listener, launchGate = null }) {
  const token = randomBytes(32).toString('hex');
  let child = null;
  let targets = [], targetsAt = 0, targetError = null;
  let state = { state: 'idle', message: 'Looking for an iOS Simulator or paired device…', log: '' };
  function refreshTargets(force = false) {
    if (process.platform !== 'darwin') {
      targets = []; targetError = 'Local iOS builds require a Mac running this development server.';
      return;
    }
    if (!force && Date.now() - targetsAt < 3000) return;
    targetsAt = Date.now();
    const found = [], errors = [];
    try { found.push(...phones().filter(device => device.reachable && device.paired).map(device => ({
      id: `device:${device.id}`, value: device.id, kind: 'device', name: device.name, model: device.model, os: device.os,
    }))); } catch (error) { errors.push(error.message); }
    try { found.push(...simulators().filter(device => /SimRuntime\.iOS/.test(device.runtime) && /^(iPhone|iPad)/.test(device.name)).map(device => ({
      id: `simulator:${device.udid}`, value: device.udid, kind: 'simulator', name: device.name,
      model: 'Simulator', os: simulatorOS(device.runtime), state: device.state,
    }))); } catch (error) { errors.push(error.message); }
    targets = found.sort((a, b) => Number(b.state === 'Booted') - Number(a.state === 'Booted') || a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name));
    targetError = found.length ? null : errors.join(' ');
  }
  function status(forceTargets = false) {
    if (state.state !== 'building') refreshTargets(forceTargets);
    let message = state.message;
    if (state.state === 'idle') {
      if (targetError) message = targetError;
      else if (!targets.length) message = 'No available iOS Simulator or reachable paired device was found. Add a Simulator in Xcode, or unlock and pair a physical device.';
      else message = 'Ready to build locally. The first build can take a few minutes.';
    }
    return { ...state, message, available: process.platform === 'darwin' && !targetError, targets: targets.map(publicTarget) };
  }
  const appendLog = chunk => { state.log = (state.log + String(chunk)).replace(/\r/g, '').slice(-16000); };
  function start(targetId) {
    if (child || (launchGate && !launchGate.tryAcquire('ios-browser'))) { const error = new Error('A local iOS build is already running.'); error.status = 409; throw error; }
    try {
      refreshTargets(true);
      if (targetError) { const error = new Error(targetError); error.status = 503; throw error; }
      const target = targets.find(candidate => candidate.id === targetId);
      if (!target) { const error = new Error('That Simulator or device is no longer available. Refresh the target list.'); error.status = 400; throw error; }
      const served = app(), appURL = new URL(localInstallURL(target.kind, origins, port));
      state = { state: 'building', message: `Building ${served.displayName} for ${target.name}. This can take a few minutes…`, log: '', target: publicTarget(target), startedAt: new Date().toISOString() };
      const destination = target.kind === 'simulator' ? ['--ios', served.crate('apple'), '--sim', target.value] : ['--device', served.crate('apple'), '--phone', target.value];
      const build = child = spawn(process.execPath, [resolve(root, 'host/apple/build.mjs'), ...destination, '--run', '--url', appURL.href], {
        cwd: root, env: { ...process.env, EXACT_APP_DIR: served.dir, EXACT_UPDATE_TRUST: 'development' }, stdio: ['ignore', 'pipe', 'pipe'],
      });
      build.stdout.on('data', appendLog);
      build.stderr.on('data', appendLog);
      build.on('error', error => {
        if (child !== build) return;
        child = null;
        launchGate?.release('ios-browser');
        state = { ...state, state: 'failed', message: `The local build could not start: ${error.message}`, completedAt: new Date().toISOString() };
      });
      build.on('exit', (code, signal) => {
        if (child !== build) return;
        child = null;
        launchGate?.release('ios-browser');
        const failed = code !== 0;
        const detail = state.log.trim().split('\n').filter(Boolean).at(-1);
        state = { ...state, state: failed ? 'failed' : 'installed',
          message: failed ? `The local build failed${detail ? `: ${detail}` : ` (${signal ?? `exit ${code}`})`}` : `${served.displayName} was installed and opened on ${target.name}.`,
          completedAt: new Date().toISOString() };
      });
      return status();
    } catch (error) {
      if (!child) launchGate?.release('ios-browser');
      throw error;
    }
  }
  return {
    /** The running build, for a server's shutdown to stop and wait on. */
    get child() { return child; },
    /** A baked install page as this server serves it; any other body unchanged. */
    page(route, body, access) {
      if (!INSTALL_FILES.includes(route)) return body;
      const page = process.platform === 'darwin' && access.local
        ? developmentInstallPage(body.toString(), token)
        : body.toString().replace('<!-- exact-serving -->Static hosting<!-- /exact-serving -->', 'Development server');
      return installNetworkPage(page, listener);
    },
    /** Answers `LOCAL_IOS_INSTALL_ENDPOINT` (GET: status, POST: build); false for any other path. */
    async handle(req, res, url, access) {
      if (url.pathname !== LOCAL_IOS_INSTALL_ENDPOINT) return false;
      const json = (code, body) => { res.writeHead(code, { 'content-type': 'application/json', 'cache-control': 'no-store' }); res.end(JSON.stringify(body) + '\n'); };
      if (!access.local || req.headers['x-exact-install-token'] !== token) { json(404, { message: 'Not found.' }); return true; }
      if (req.method === 'GET' || req.method === 'HEAD') {
        const body = status(url.searchParams.get('refresh') === '1');
        res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
        res.end(req.method === 'HEAD' ? undefined : JSON.stringify(body) + '\n');
        return true;
      }
      if (req.method !== 'POST') { res.writeHead(405); res.end(); return true; }
      try {
        if (!gate.loopbackOrigins.includes(req.headers.origin)) { const error = new Error('The install request must come from this development server.'); error.status = 403; throw error; }
        if (!/^application\/json(?:\s*;|$)/i.test(req.headers['content-type'] ?? '')) { const error = new Error('The install request must be JSON.'); error.status = 415; throw error; }
        let size = 0, encoded = '';
        for await (const chunk of req) {
          size += chunk.length;
          if (size > 1024) { const error = new Error('The install request is too large.'); error.status = 413; throw error; }
          encoded += chunk;
        }
        const body = JSON.parse(encoded || '{}');
        if (typeof body.target !== 'string' || body.target.length > 128) { const error = new Error('Choose an available iOS Simulator or paired device.'); error.status = 400; throw error; }
        json(202, start(body.target));
      } catch (error) {
        json(error.status ?? 400, { message: error instanceof SyntaxError ? 'The install request must be JSON.' : error.message });
      }
      return true;
    },
  };
}
