// `verify ios` on an iPhone Duo (LLP 1188 D4): the app's tests run once more on a Duo simulator, closed and upright, where the
// app is as wide as a phone's, and its first screen and each test's end are checked closed, open and half open, then closed
// with the keyboard up on the lowest field, where one rises.
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { formatRuntime, simulatorAsync, simulators, withSoftwareKeyboard } from '../host/apple/devices.mjs';
import { simulatorDisplay } from './agent-launch.mjs';
import { whenEnded } from './app-server.mjs';
import { hasSimulatorHinge, hingeHelper } from './duo/hinge.mjs';

/** The poses, by name and hinge angle (LLP 1127 §1: the posture and the segments are the same at every half-open angle). */
const POSES = [['closed', 0], ['open', 180], ['half open', 130]];
const firstLine = (e) => e.message.split('\n')[0];

const duoFile = (dir) => resolve(dir, '.exact', 'duo');
const readRememberedDuo = (dir) => {
  try { return readFileSync(duoFile(dir), 'utf8').trim() || null; } catch { return null; }
};
export function rememberDuo(dir, udid) {
  try {
    const file = duoFile(dir);
    mkdirSync(resolve(dir, '.exact'), { recursive: true });
    writeFileSync(file, `${udid}\n`);
  } catch { /* remembered next time, if it can be */ }
}

/** Whether `dev` is an iPhone Duo simulator on an iOS 27.1 or newer runtime. */
export function isDuoCandidate(dev) {
  if (!hasSimulatorHinge(dev) || typeof dev.runtime !== 'string') return false;
  const m = /SimRuntime\.iOS-(\d+)-(\d+)(?:-\d+)?(?:-|$)/.exec(dev.runtime);
  if (!m) return false;
  const major = Number(m[1]), minor = Number(m[2]);
  return major > 27 || (major === 27 && minor >= 1);
}

const describeDuo = (d) => (d.runtime ? `${d.name} (${formatRuntime(d.runtime)}, ${d.udid})` : `${d.name} ${d.udid}`);
const defaultHasApp = (udid, app) => spawnSync('xcrun', ['simctl', 'get_app_container', udid, app], { stdio: 'ignore' }).status === 0;
const defaultShutdown = (udid) => execFileSync('xcrun', ['simctl', 'shutdown', udid], { stdio: 'pipe', timeout: 15_000 });

/** The Duo to read (LLP 1188 D4): `pick` (`--duo` or `EXACT_DUO`, exact udid before name), else `.exact/duo`, else the
 *  phone leg's own simulator if it is a Duo, else the sole booted Duo (or sole booted with `app` installed), else the
 *  sole available Duo on iOS 27.1+. Never guesses among several shut-down Duos. Returns `{ dev, ... }` or `{ why, ... }`. */
export function chooseDuo(pick, all = simulators(), { app, dir, phoneUdid, hasApp = defaultHasApp, rememberedUdid } = {}) {
  const duos = all.filter(isDuoCandidate), booted = duos.filter((d) => d.state === 'Booted');
  const several = (some, why) => ({
    why: `${some.length} iPhone Duo simulators are ${why} (${some.map(describeDuo).join(', ')}): name one with --duo <udid> or EXACT_DUO, or skip with --duo none`,
  });
  if (pick) {
    const byUdid = duos.find((d) => d.udid === pick);
    if (byUdid) return { dev: byUdid, explicit: true };
    const named = duos.filter((d) => d.name === pick);
    if (named.length > 1) return several(named, `named ${pick}`);
    return named[0] ? { dev: named[0], explicit: true } : { why: `no iPhone Duo simulator ${pick}` };
  }
  let staleNote = null;
  const saved = rememberedUdid ?? (dir ? readRememberedDuo(dir) : null);
  if (saved) {
    const found = duos.find((d) => d.udid === saved);
    if (found) return { dev: found, reason: 'remembered' };
    staleNote = `remembered iPhone Duo ${saved} (.exact/duo) is no longer available`;
  }
  const withNote = (res) => (staleNote ? { ...res, note: staleNote } : res);
  if (phoneUdid) {
    const found = duos.find((d) => d.udid === phoneUdid);
    if (found) return withNote({ dev: found, reason: 'same as phone leg' });
  }
  if (!duos.length) return withNote({ why: 'no iPhone Duo simulator here (with the iOS 27.1 runtime: xcrun simctl create "iPhone Duo" "iPhone Duo")' });
  if (booted.length === 1) return withNote({ dev: booted[0] });
  if (booted.length > 1) {
    const installed = app ? booted.filter((d) => hasApp(d.udid, app)) : [];
    if (installed.length === 1) return withNote({ dev: installed[0], reason: `has ${app} installed` });
    return withNote(several(booted, 'booted'));
  }
  if (duos.length === 1) return withNote({ dev: duos[0] });
  return withNote(several(duos, 'available'));
}

/** Whether `rot` (`layout simulatorRotation`) already confirms the Duo is closed, upright, and settled. */
export const alreadyClosedUpright = (rot) =>
  Number.isFinite(rot?.angle) && Math.abs(rot.angle) < 1 && rot.inner === false && rot.ready === true && (rot.device ?? 1) <= 1;

/** Folds to a pose, upright, and settles there; why the app did not take it, or null. */
async function unposed(s, degrees) {
  try {
    let r = {};
    if (degrees === 0) {
      const before = await s.op({ op: 'layout', simulatorRotation: true });
      if (!alreadyClosedUpright(before)) {
        r = await s.fold(0);
        // A test can end with the device turned
        if ((await s.op({ op: 'layout', simulatorRotation: true })).device > 1) await s.rotate('portrait');
      }
    } else {
      r = await s.fold(degrees);
    }
    const settled = await s.clock('settle');
    return r.landError ?? (r.reason === 'hinge' ? 'the app did not take the pose' : settled?.settled === false ? `the app did not settle (${settled.reason ?? settled.diagnostic})` : null);
  } catch (e) { return firstLine(e); }
}

/** The lowest field presented whole and reachable, by its id: the one a keyboard covers first. */
async function lowestField(s) {
  const fields = ((await s.op({ op: 'check' })).items ?? []).filter((it) => it.control === 'field' && !it.disabled && !it.cover && !it.vis && !it.tapAreaOnly);
  return fields.sort((a, b) => b.y + b.h - (a.y + a.h))[0]?.id ?? null;
}

/** The screen `s` shows, read in each pose, then closed with the keyboard up when the closed screen holds an eligible
 *  field: each read pushed on `runs` and what could not be on `notes`, as it happens. `check(pose)` is one check, as
 *  `verify`'s runs are. Returns `{ atClosed }` indicating whether the device already rests closed and upright. */
export async function readPoses(s, check, { runs, notes }) {
  const url = async () => (await s.state()).navigation?.url, at = await url();
  const here = async () => { const now = await url(); if (now !== at) throw new Error(`the app is at ${now}, not ${at}`); };
  const read = async (pose) => { try { await here(); runs.push(await check(pose)); } catch (e) { notes.push(`${pose}: not read: ${firstLine(e)}`); } };
  let needKeyboard = null, closedSlots = null;
  for (const [pose, degrees] of POSES) {
    const why = await unposed(s, degrees);
    if (!why) {
      await read(pose);
      // While already closed, determine whether any eligible field needs the keyboard pass, avoiding an extra fold back.
      if (degrees === 0) {
        try {
          const st = await s.state();
          closedSlots = JSON.stringify(st.slots ?? null);
          needKeyboard = st.keyboard?.visible ? false : (await lowestField(s)) != null;
        } catch { needKeyboard = null; }
      } else if (needKeyboard === false) {
        // Invalidate negative field evidence if folding altered screen state or exposed a field.
        try {
          const st = await s.state();
          if (JSON.stringify(st.slots ?? null) !== closedSlots || (await lowestField(s)) != null) needKeyboard = null;
        } catch { needKeyboard = null; }
      }
    } else notes.push(`${pose}: ${why}`);
    if (why && degrees === 0) return { atClosed: false }; // not upright, in no pose
  }
  if (needKeyboard === false) return { atClosed: false };
  const why = await unposed(s, 0);
  if (why) { notes.push(`the keyboard: ${why}`); return { atClosed: false }; }
  await here();
  // A field the test left in focus has had its keyboard in the closed check
  const field = (await s.state()).keyboard?.visible ? null : await lowestField(s);
  if (field == null) return { atClosed: true };
  await s.tap(field);
  await s.clock('settle');
  const node = (await s.tree()).nodes?.find((n) => n.id === field), name = node?.props?.testId ?? `field #${field}`;
  if (!(await s.state()).keyboard?.visible) notes.push(`the keyboard: none rose for ${name}`);
  else if (!node?.focused) notes.push(`the keyboard: ${name} did not keep the focus`);
  else await read('closed, keyboard up');
  return { atClosed: true };
}

/** Resolve the Duo once per `verify ios` run: logs any stale `.exact/duo` note once and persists `.exact/duo`
 *  only when `remember` (`--duo` flag) was explicitly given. */
export function resolveDuoChoice({ pick, app, dir, phoneUdid, remember = false, all, hasApp } = {}) {
  let chosen;
  try { chosen = chooseDuo(pick, all, { app, dir, phoneUdid, hasApp }); } catch (e) { return { why: firstLine(e) }; }
  if (chosen.note) console.error(`verify ios: ${chosen.note}`);
  if (chosen.dev && remember && dir && chosen.explicit) rememberDuo(dir, chosen.dev.udid);
  return chosen;
}

/** The leg returns `{ device, runs, failed, notes }` with `error` if it ended early. `drive`
 *  opens the first screen, then runs the tests: it calls `atScreen(s, name, skip)` on each screen (`skip`: why it is not read, if
 *  it is not), and `atResult(file, test)` for each result. */
export async function duoLeg({
  chosen, check, drive, phoneResults = [], announce = true,
  boot = simulatorAsync, keyboardHelper = withSoftwareKeyboard, hingeFactory = hingeHelper, shutdown = defaultShutdown,
}) {
  const { udid, name: device } = chosen.dev, out = { device, runs: [], failed: [], notes: [] };
  // Count a shared failure once. A skip on the phone leaves the Duo responsible for the result.
  const phoneFailures = new Set(phoneResults.filter(t => t.failures.length).map(t => `${t.file} ${t.index}`));
  const said = process.env.EXACT_SIM, prevNoRemember = process.env.EXACT_SIM_NO_REMEMBER, prevShow = process.env.EXACT_SHOW_SIMULATOR;
  if (announce) {
    const action = chosen.dev.state === 'Booted' ? 'already booted' : 'booting and shutting down after';
    const why = chosen.reason ? `, ${chosen.reason}` : '';
    console.error(`verify ios: driving iPhone Duo ${device} (${udid}; ${action}${why}; --duo none skips)`);
  }
  const attempt = async (what, fn) => { try { await fn(); } catch (e) { out.notes.push(`${what}: ${firstLine(e)}`); } };
  let dirTmp, dev, keyboard, hinge;
  let bootAttempted = false, ownedBoot = false, unfolded = false, restoredKeyboard = false, shutDown = false, removedDir = false;
  const bootAbort = new AbortController();
  // Closed and upright, as each test starts
  const start = () => simulatorDisplay(udid, () => { hinge('orient', 'portrait'); hinge('fold', 0); });
  // Best-effort synchronous cleanup if the process receives SIGINT/SIGTERM before async teardown finishes.
  const forgetEnd = whenEnded(() => {
    try { bootAbort.abort('exit'); } catch {}
    try { if (!unfolded && hinge) { unfolded = true; hinge('fold', 180); } } catch {}
    // Restore the software-keyboard preference while the simulator is still booted.
    try { if (!restoredKeyboard && keyboard?.restoreSync) { restoredKeyboard = true; keyboard.restoreSync(); } } catch {}
    try { if (!shutDown && (dev?.bootedHere || ownedBoot || bootAttempted)) { shutDown = true; shutdown(udid); } } catch {}
    try { if (!removedDir && dirTmp) { removedDir = true; rmSync(dirTmp, { recursive: true, force: true }); } } catch {}
  });
  try {
    try {
      dirTmp = mkdtempSync(resolve(tmpdir(), 'exact-duo-'));
      dev = await boot(udid, {
        rememberChoice: false,
        exactUdid: true,
        signal: bootAbort.signal,
        onBootStart: () => { bootAttempted = true; },
        onBootCleared: () => { bootAttempted = false; },
        onBooted: () => { ownedBoot = true; bootAttempted = false; },
        onShutdown: () => { ownedBoot = false; bootAttempted = false; shutDown = true; },
      });
      if (dev?.bootedHere) ownedBoot = true;
      // Use the actual boot outcome (not the earlier discovery snapshot) so a Duo booted here stays headless by default,
      // while preserving any explicit `EXACT_SHOW_SIMULATOR` setting from the caller.
      if (ownedBoot && prevShow === undefined) process.env.EXACT_SHOW_SIMULATOR = '0';
      process.env.EXACT_SIM = udid;
      process.env.EXACT_SIM_NO_REMEMBER = '1';
      // Booted here, so its keyboard is the leg's to show, as a drive's that booted it is
      keyboard = await keyboardHelper(dev, async () => ({ close() {} }), { strictRestore: true });
      hinge = hingeFactory(udid, dirTmp);
      await start();
      await drive({
        atScreen: async (s, name, skip) => {
          const notes = skip ? [skip] : [], ended = (e) => { out.error ??= `at ${name}: ${firstLine(e)}`; };
          let atClosed = false;
          if (skip === undefined) {
            const posed = await readPoses(s, (pose) => check(s, name, pose), { runs: out.runs, notes }).catch((e) => { notes.push(`not read: ${firstLine(e)}`); return { atClosed: false }; });
            atClosed = !!posed?.atClosed;
            // An app that has gone is no note: it can have crashed as it folded
            await s.state().catch(ended);
          }
          out.notes.push(...notes.map((note) => `${name}: ${note}`));
          if (!atClosed) await start().catch(ended);
        },
        atResult: (file, { name, index, failures, skipped }) => {
          if (skipped) out.notes.push(`${file}: skipped ${JSON.stringify(name)} (${skipped})`);
          else if (failures.length && !phoneFailures.has(`${file} ${index}`)) out.failed.push({ name, file, index, failures });
        },
      });
    } catch (e) { out.error ??= firstLine(e); }
    if (said === undefined) delete process.env.EXACT_SIM; else process.env.EXACT_SIM = said;
    if (prevNoRemember === undefined) delete process.env.EXACT_SIM_NO_REMEMBER; else process.env.EXACT_SIM_NO_REMEMBER = prevNoRemember;
    if (prevShow === undefined) delete process.env.EXACT_SHOW_SIMULATOR; else process.env.EXACT_SHOW_SIMULATOR = prevShow;
    // As they were: flat, keyboard setting restored, and shut down if this run booted it.
    // `.exact/simulator` was never written (EXACT_SIM_NO_REMEMBER=1 + rememberChoice:false), so another drive's selection is untouched.
    await attempt(`${device} was left folded`, async () => { if (!unfolded && hinge) { await simulatorDisplay(udid, () => hinge('fold', 180)); unfolded = true; } });
    await attempt(`${device}'s keyboard setting was not put back`, async () => { if (!restoredKeyboard && keyboard) { await keyboard.close(); restoredKeyboard = true; } });
    await attempt(`${device} was left running`, () => { if (!shutDown && (dev?.bootedHere || ownedBoot)) { shutdown(udid); shutDown = true; } });
    await attempt('the Duo scratch directory could not be removed', () => {
      if (!removedDir && dirTmp) { rmSync(dirTmp, { recursive: true, force: true }); removedDir = true; }
    });
  } finally { forgetEnd(); }
  return out;
}
