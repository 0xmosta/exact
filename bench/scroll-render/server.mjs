// The simulator's render server, counted by thread (LLP 1144 D8, "The simulator's render server, counted"). It runs in
// the booted simulator's `backboardd`, a process of the bench's own user, whose threads' instruction counts
// `proc_pidinfo` reads without root.

/** More than this many instructions on the display threads, about a frame's worth, in the still second before a
 * fling means something drew while the screen should have been still */
export const STILL_LIMIT = 1_000_000;
/** How long the screen is watched before a fling */
export const STILL_MS = 1000;
/** The render server's threads that prepare and encode each display's frames, and the one that applies the apps'
 * commits, by name */
const DISPLAY = 'com.apple.coreanimation.display.', COMMIT = 'com.apple.coreanimation.render-server';

/** What the display threads and the commit thread counted between readings `a` and `b` of one process's threads,
 * each `[id, name, instructions since the thread began]`. A thread that began between them counts from zero. */
export function spent(a, b) {
  const before = new Map(a.map(([id, , n]) => [id, n]));
  const out = { display: 0, commit: 0 };
  for (const [id, name, n] of b) {
    const key = name.startsWith(DISPLAY) ? 'display' : name === COMMIT ? 'commit' : null;
    if (key) out[key] += n - (before.get(id) ?? 0);
  }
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
  return { display: Math.round(fling.display / updates), commit: Math.round(fling.commit / updates) };
}

/** `n` instructions in millions, as the run prints them */
export const millions = (n) => `${(n / 1e6).toFixed(2)}M`;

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
