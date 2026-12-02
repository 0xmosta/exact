// The simulator's render server, counted by thread (LLP 1144 D8, "The simulator's render server, counted"). It runs in
// the booted simulator's `backboardd`, a process of the bench's own user, whose threads' instruction counts
// `proc_pidinfo` reads without root.
import { execFileSync, spawn } from 'node:child_process';

/** More than this many instructions on the display threads, about a frame's worth, in the still second before a
 * fling means something drew while the screen should have been still */
export const STILL_LIMIT = 1_000_000;
/** How long the screen is watched before a fling */
export const STILL_MS = 1000;
/** The render server's threads that prepare and encode each display's frames, and the one that applies the apps'
 * commits, by name */
const DISPLAY = 'com.apple.coreanimation.display.', COMMIT = 'com.apple.coreanimation.render-server';

/** What the display threads, the commit thread and the rest of the process's live threads (its dispatch workers,
 * which submit Metal's command buffers and take touches, and its main thread) counted between readings `a` and `b` of
 * one process's threads, each `[id, name, instructions since the thread began]`. A thread that began between them
 * counts from zero. */
export function spent(a, b) {
  const before = new Map(a.map(([id, , n]) => [id, n]));
  const out = { display: 0, commit: 0, rest: 0 };
  for (const [id, name, n] of b) out[name.startsWith(DISPLAY) ? 'display' : name === COMMIT ? 'commit' : 'rest'] += n - (before.get(id) ?? 0);
  return out;
}

/** A fling's counts an update, from three readings, each `{ threads }` or `{ error }`: one a still second before the
 * fling, one as it is marked and one as its mark ends. Unmeasured, with why, when a reading failed or the screen drew
 * in the still second. */
export function serverCount([still, before, after], updates) {
  const failed = [still, before, after].find((r) => r.error);
  if (failed) return { unmeasured: failed.error };
  const drawn = spent(still.threads, before.threads).display;
  if (drawn > STILL_LIMIT) {
    return { unmeasured: `its display threads counted ${millions(drawn)} instructions in the second before the fling, more than a frame's worth, so the screen was not still` };
  }
  const fling = spent(before.threads, after.threads);
  if (!fling.display || !updates) return { unmeasured: `its display threads counted ${fling.display} instructions over ${updates} updates` };
  return Object.fromEntries(Object.entries(fling).map(([key, n]) => [key, Math.round(n / updates)]));
}

/** The threads' counts an update over launches `flings` (`serverCount`'s): for each kind of thread its median and
 * range, over the launches that measured them, and why the others did not */
export function summary(flings) {
  const measured = flings.filter((f) => !f.unmeasured);
  const out = { launches: measured.length, unmeasured: flings.filter((f) => f.unmeasured).map((f) => f.unmeasured) };
  if (!measured.length) return out;
  for (const key of THREADS) {
    const sorted = measured.map((f) => f[key]).sort((x, y) => x - y), middle = sorted.length >> 1;
    out[key] = { median: sorted.length % 2 ? sorted[middle] : Math.round((sorted[middle - 1] + sorted[middle]) / 2), low: sorted[0], high: sorted.at(-1) };
  }
  return out;
}
/** The kinds of thread `spent` counts, as the run names them */
export const THREADS = ['display', 'commit', 'rest'];
export const THREAD_NAMES = { display: 'display threads', commit: 'commit thread', rest: 'the rest' };

/** How many frames the render server's display threads drew between `from` and `to` (milliseconds since the epoch),
 * in `xml`, the export of a System Trace's Core Animation events (class 0x31, subclass 0xca) begun at `start`: one
 * start of code 0x3 a frame, which pairs with the frame's code 0x97. An exported value is written once with an `id`
 * and referred to after by `ref`. */
export function traceFrames(xml, start, from, to) {
  const seen = new Map();
  const value = (row, tag) => {
    const m = new RegExp(`<${tag} (?:id="(\\d+)" fmt="([^"]*)"[^>]*?(?:/>|>([^<]*)<)|ref="(\\d+)")`).exec(row);
    if (!m) return null;
    if (m[4]) return seen.get(m[4]);
    const v = { fmt: m[2], text: m[3] };
    seen.set(m[1], v);
    return v;
  };
  let frames = 0;
  for (const row of xml.split('<row>').slice(1)) {
    // Every row's values are read, so that each written once is known when a later row refers to it
    const [time, thread, code, func] = ['event-time', 'thread', 'kdebug-code', 'kdebug-func'].map((tag) => value(row, tag));
    const at = start + Number(time?.text) / 1e6;
    if (thread?.fmt.startsWith(DISPLAY) && code?.fmt === '0x3' && func?.fmt === 'START' && at >= from && at <= to) frames++;
  }
  return frames;
}

/** `n` instructions in millions, as the run prints them */
export const millions = (n) => `${(n / 1e6).toFixed(2)}M`;

/** A System Trace (Instruments) of render server process `pid` in simulator `udid`, written to `out`, once it records.
 * `frames(from, to)` ends it and counts the frames the display threads drew between those times (milliseconds since
 * the epoch). The trace's own work inflates the threads' counts while it records. It ends itself after a minute, in
 * case the fling it records fails before `frames` ends it, and is ended if it has not begun recording by `startLimit`
 * milliseconds. */
export async function startTrace(udid, pid, out, startLimit = 60_000) {
  const child = spawn('xcrun', ['xctrace', 'record', '--template', 'System Trace', '--device', udid, '--attach', String(pid), '--output', out, '--time-limit', '60s', '--no-prompt'], { stdio: ['ignore', 'pipe', 'pipe'] });
  const exited = new Promise((resolve) => child.on('exit', resolve));
  let said = '';
  const last = () => said.trim().split('\n').filter((l) => !l.includes('[Warning]')).at(-1);
  // One that has not begun in time is ended: its time limit counts only once it records
  let waiting;
  try {
    await Promise.race([
      new Promise((resolve) => {
        child.stdout.on('data', (d) => { said += d; if (said.includes('Ctrl-C to stop')) resolve(); });
        child.stderr.on('data', (d) => { said += d; });
      }),
      exited.then((code) => { throw new Error(`xctrace record ended with ${code} before it recorded: ${last()}`); }),
      new Promise((_, reject) => { waiting = setTimeout(() => { child.kill('SIGKILL'); reject(new Error(`xctrace record had not begun recording after ${startLimit / 1000} s: ${last() || 'it said nothing'}`)); }, startLimit); }),
    ]);
  } finally {
    clearTimeout(waiting);
  }
  return {
    async frames(from, to) {
      child.kill('SIGINT');
      const code = await exited;
      if (code !== 0) throw new Error(`xctrace record ended with ${code}: ${last()}`);
      const exported = (args) => execFileSync('xcrun', ['xctrace', 'export', '--input', out, ...args], { encoding: 'utf8', maxBuffer: 1 << 30 });
      const start = Date.parse(/<start-date>([^<]+)</.exec(exported(['--toc']))?.[1]);
      if (Number.isNaN(start)) throw new Error(`the trace ${out} names no start date`);
      return traceFrames(exported(['--xpath', '/trace-toc/run[@number="1"]/data/table[@schema="kdebug" and @codes=\'"0x31,0xca"\']']), start, from, to);
    },
  };
}

const PROC_PIDTHREADID64INFO = 15, PROC_PIDLISTTHREADIDS = 28, PROC_PIDTHREADCOUNTS = 34;
let libc, levels;
/** Each live thread of process `pid` as `[id, name, instructions since the thread began]`, summed over the CPU's
 * performance levels (`PROC_PIDTHREADCOUNTS`, xnu's `bsd/sys/proc_info_private.h`) */
export function threadCounts(pid) {
  if (!libc) {
    const { dlopen } = import.meta.require('bun:ffi');
    libc = dlopen('/usr/lib/libSystem.B.dylib', {
      proc_pidinfo: { args: ['i32', 'i32', 'u64', 'ptr', 'i32'], returns: 'i32' },
      sysctlbyname: { args: ['ptr', 'ptr', 'ptr', 'ptr', 'u64'], returns: 'i32' },
    }).symbols;
    const value = new Uint32Array(1), size = new BigUint64Array([4n]);
    if (libc.sysctlbyname(Buffer.from('hw.nperflevels\0'), value, size, null, 0) !== 0) throw new Error('hw.nperflevels could not be read, so the threads\' counts cannot be sized');
    levels = value[0];
  }
  const ids = new BigUint64Array(4096);
  const bytes = libc.proc_pidinfo(pid, PROC_PIDLISTTHREADIDS, 0, ids, ids.byteLength);
  if (bytes <= 0) throw new Error(`process ${pid}'s threads could not be listed (proc_pidinfo), as when it has exited or another user owns it`);
  // `struct proc_threadinfo`: two uint64_t and eight int32_t, then the name, MAXTHREADNAMESIZE (64) bytes
  const info = new Uint8Array(112), counts = new DataView(new ArrayBuffer(8 + levels * 40)), out = [];
  for (const id of ids.subarray(0, bytes / 8)) {
    // A thread that ended since the list was read is left out
    if (libc.proc_pidinfo(pid, PROC_PIDTHREADID64INFO, id, info, info.length) <= 0) continue;
    if (libc.proc_pidinfo(pid, PROC_PIDTHREADCOUNTS, id, counts, counts.byteLength) <= 0) continue;
    // `struct proc_threadcounts`: its levels' count, then each level's `proc_threadcounts_data`, instructions first
    let instructions = 0n;
    for (let level = 0; level < Math.min(counts.getUint16(0, true), levels); level++) instructions += counts.getBigUint64(8 + level * 40, true);
    const name = info.subarray(48), end = name.indexOf(0);
    out.push([Number(id), new TextDecoder().decode(end < 0 ? name : name.subarray(0, end)), Number(instructions)]);
  }
  return out;
}
