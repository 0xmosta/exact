// The runtime's clock (LLP 1005 §6): timers fire on a clock the host moves (`advance`), each at its own time; on
// the wall clock `drive` and `paint` move it, under the agent the driver does.
import { rt as Link } from './rt-link.js';
import { beatAfter, timerOrder } from './beat.js';
import { commit, journal, say, Poisoned, Rev, Sched, Clocked, Writes, Listener, Now, read, Origin, deferForReplacement, FocusQueue } from './rt.js';
import { Mutations, Ticket } from './resources.js';
import { start } from './mount.js';
import { Sh } from './pieces.js';
export const clock = { now: 0, timers: [], agent: false, generation: 1, epoch: 0 };
// Installed by `mut()` so plans without mutations omit continuation scheduling (LLP 1047.002 D1).
export let Mut = null;
export const useMutations = m => { Mut = m; Link.mutationHeld = m.mutationHeld; };
let TimerWait = null;
export const useTimerWait = control => Link.timerWait = TimerWait = control;
let Timing = false,
  Instant = null;
// Work armed by a timer or a replayed input keeps that turn's deadline.
export const armedAt = () => Instant ?? Sh?.replayCutoff ?? clock.now;
// A commit takes its time first (`time`); its clock readers see it once the body has run (`tick`): the body reads the
// pre-state.
export function time() {
  if (!clock.agent && !Timing && start !== null) clock.now = Math.max(clock.now, performance.now() - start);
}
// A release build never enters agent mode (LLP 1069.007 D2): its build writes this false, as the wasm host's files
// are gated.
const AGENT_ADMITTED = true;
const AGENT_EPOCH = 1767225600000;
function agentLaunchURL() {
  // Asked first, so a release build's seed and epoch read no launch URL.
  if (!AGENT_ADMITTED) return null;
  try {
    const href = globalThis.performance?.getEntriesByType?.('navigation')[0]?.name ?? globalThis.location?.href;
    if (!href) return null;
    const url = new URL(href);
    return AGENT_ADMITTED && ['', '1'].includes(url.searchParams.get('agent')) ? url : null;
  } catch {
    return null;
  }
}
/** Whether the agent drives this page (or a render does): the clock is then the driver's. The admission is asked
 * here too, so a release build's is a constant and its entry keeps no `agentLaunchURL`. */
export const agentMode = () => !!globalThis.__exactRender || (AGENT_ADMITTED && !!agentLaunchURL());
/** The launch seed under a loopback agent drive, or -1 (LLP 1069.005 D2b). */
export function agentSeed() {
  if (globalThis.__exactRender) return -1;
  const url = agentLaunchURL();
  if (!url || !['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)) return -1;
  const seed = Number(url.searchParams.get('seed') ?? 1);
  return Number.isSafeInteger(seed) && seed >= 0 && seed < 2 ** 32 ? seed : 1;
}
/** Launch wall-clock Unix epoch at `clock.now == 0` (LLP 1195.000 D2). */
export function launchEpoch() {
  if (globalThis.__exactRender) return 0;
  if (globalThis.exact?.epochAtZero != null) return globalThis.exact.epochAtZero;
  const url = agentLaunchURL();
  if (url) {
    const raw = url.searchParams.get('epoch'),
      n = raw == null ? AGENT_EPOCH : Number(raw);
    return Number.isSafeInteger(n) && n >= 0 ? n : AGENT_EPOCH;
  }
  return Math.floor(Date.now() - clock.now);
}
let Order = 0;
export const order = () => Order++,
  // every task, for the agent's `state.tasks`
  Tasks = [];
/** A timer: `every(ms, action, once)`, due from mount; `i` its declaration order. */
export function every(ms, action, once, name, wait = 0, max = 0, tolerance = 0, index = order()) {
  clock.timers.push({ due: clock.now + ms, ms, action, once, name, wait, max, tolerance, i: index, cause: Origin.cause() });
  Tasks.push(clock.timers.at(-1));
  if (!clock.agent) drive();
}
// A frame task (LLP 1073): once per presented frame, never caught up; on the
// agent's seekable clock, a virtual frame every 1000/60 ms after it last fired.
// The kth virtual frame after `base`, the product first, as the runner's
// `virtual_frame`: sixty frames are exactly a second.
const vf = (base, k) => base + (k * 1000) / 60;
/** `every(frame, action)`. */
export function frames(action, name, index = order()) {
  clock.timers.push({ due: vf(clock.now, 1), base: clock.now, k: 1, frame: true, action, name, i: index, cause: Origin.cause() });
  Tasks.push(clock.timers.at(-1));
  if (!clock.agent) paint();
}
/** At one deadline, thens precede queued sends, each in declaration order (LLP 1092 D3). */
export function mutationDue() {
  let selected, due = Infinity, queued = false;
  for (const m of Mutations) {
    const thenAt = Mut?.heldDeadline(m) ?? m.due ?? Infinity,
      nextAt = m.next ?? Infinity,
      isThen = thenAt <= nextAt,
      at = isThen ? thenAt : nextAt;
    if (at < due || (at === due && isThen && queued)) {
      selected = m;
      due = at;
      queued = !isThen;
    }
  }
  return [selected, due, queued];
}
export const timerExecution = (t, wall) =>
  t.change || t.presentation ? Math.max(t.due, clock.now) : TimerWait?.execution(t, wall) ?? t.due;
export const FIRE_LIMIT = 4096;
let Firings = null, FireRefusal = null;
export const advancing = () => Firings !== null;
let drainAdvanceFocus = null, suspendCommands = null;
export const useAdvanceFocus = (drain, suspend) => { drainAdvanceFocus = drain; suspendCommands = suspend; };
/** Return null when the focus drain owns the rest of the batch and its completion. */
export function runCommands(commands, run, finish) {
  let next = 0;
  const resume = () => {
    try {
      while (next < commands.length && !Poisoned) {
        run(...commands[next++]);
        drainAdvanceFocus?.();
        if (suspendCommands?.(resume, finish)) return null;
      }
    } catch (error) {
      finish(false);
      throw error;
    }
    return finish(!Poisoned);
  };
  return resume();
}
/** Move the clock to `to`, firing each due timer and armed `then` at its own time, in order; a seek fires frame tasks'
 * virtual frames too, the wall clock's (`wall`) none. `stop()`, asked after each, ends it there (the agent's: one that
 * sent a request): true. A change receipt boundary also yields true; resume toward the same `to`. A refusal or 4096
 * commits stops there; a non-finite `to` (NonFiniteClock) leaves the clock where it was: its journal line, as the
 * runner's error. Under the agent the journal gets the runner's line for an advance that fired. `timers` false runs
 * only armed `then`s and change actions, at `to` = now, as an agent's input ends (Runner::land_then; trivia F3). */
export function advance(to, wall, stop, timers = true) {
  if (deferForReplacement(() => advance(to, wall, stop, timers))) return true;
  if (!Number.isFinite(to)) return (say(`refused advance: NonFiniteClock (${to})`), journal.at(-1));
  if (Poisoned) return (say('refused advance: Poisoned'), journal.at(-1));
  // A DOM event raised by an admitted firing cannot run its continuations ahead of its peers (LLP 1147 D4).
  if (TimerWait?.admitting()) return false;
  if (!Mut && !TimerWait && !drainAdvanceFocus) return advanceDue(to, wall, stop, timers);
  const nested = Firings !== null;
  Firings ??= 0;
  try {
    const result = advanceDue(to, wall, stop, timers);
    if (!nested) drainAdvanceFocus?.();
    return FireRefusal ?? result;
  } finally {
    if (!nested) {
      drainAdvanceFocus?.(true);
      Firings = FireRefusal = null;
    }
  }
}
function advanceDue(to, wall, stop, timers) {
  to = TimerWait?.cutoff(to, wall) ?? to;
  // A declared list's due entries fire at the cutoff, before authored timers (Runner::listed_due).
  if (to >= clock.now) clock.listedDue?.(to);
  let fired = 0,
    stopped = false,
    held = false;
  for (;;) {
    if (FireRefusal) return FireRefusal;
    let next = null;
    const execution = t => timerExecution(t, wall),
      priority = t => (t.presentation ? 3 : t.hatch || t.data || t.streamFixture || t.fetchHold ? 2 : t.wait === 4 ? 1 : 0);
    // Run authored tasks before hatch and data callbacks due at the same time
    for (const t of clock.timers)
      if (
        (!clock.stopped || t.presentation) &&
        (timers || t.change || t.presentation) &&
        (!t.change || t.ready) &&
        execution(t) <= to &&
        !(wall && t.frame) &&
        (!next ||
          execution(t) < execution(next) ||
          (execution(t) === execution(next) &&
            (priority(t) < priority(next) || (priority(t) === priority(next) &&
              (t.due < next.due || (t.due === next.due && timerOrder(t, next) < 0))))))
      )
        next = t;
    let head = null,
      then = null;
    const [mutation, mutationAt, queued] = mutationDue();
    if (mutationAt <= to && (!next || mutationAt <= execution(next))) {
      if (Mut && !queued && Mut.isHeld(mutation)) {
        held = true;
        break;
      }
      if (queued) head = mutation;
      else then = mutation;
    }
    if (!next && !then && !head) break;
    if (next?.change && !then && !head && fired) return true;
    if ((Firings ?? fired) === FIRE_LIMIT) {
      say(`refused advance: ${FIRE_LIMIT} commits in one advance (TIMER_FIRE_LIMIT)`);
      const refusal = journal.at(-1);
      if (Firings !== null) FireRefusal = refusal;
      return refusal;
    }
    // Reserve the firing before its commit can dispatch a nested DOM input.
    if (head || then || (!next.hatch && !next.data && !next.streamFixture && !next.fetchHold)) {
      if (Firings !== null) Firings++;
      fired++;
    }
    // On the wall clock (the timers RFC, D2, D3) a repeat that missed beats fires once, its firing consumed first; each
    // callback observes the clock as it runs and as it ends, and what it arms takes its place; a repeat's next beat is
    // the first of its phase after the end, unless its callback dropped it, or re-armed it (a gate's step) from there.
    const at = head ? head.next : then ? then.due : next.due,
      repeat = (wall || next?.wait) && !head && !then && !next.once && !next.frame && !next.hatch,
      gen = next?.gen;
    if (head) clock.now = Math.max(clock.now, head.next);
    else if (then) {
      clock.now = Math.max(clock.now, then.due);
      then.due = Infinity;
    } else {
      clock.now = wall ? Math.max(clock.now, execution(next)) : execution(next);
      if (next.once) clock.timers.splice(clock.timers.indexOf(next), 1);
      else if (!next.hatch)
        next.due = next.frame
          ? vf(next.base, ++next.k)
          : repeat
            ? beatAfter(at, next.ms, Math.max(clock.now, wall ? to : clock.now))
            : next.due + next.ms;
    }
    if (!head && !then && !next.hatch && !next.data && !next.streamFixture && !next.fetchHold && !next.presentation) {
      const counts = (clock.timerFirings ??= Array(7).fill(0));
      counts[next.frame ? 6 : wall && next.wait ? 5 : (next.wait ?? 0)]++;
    }
    const due = next?.due, instant = Instant,
      sample = () => {
        if (wall) clock.now = Math.max(clock.now, performance.now() - start);
      };
    sample();
    Instant = wall ? (next?.wait || next?.change ? clock.now : at) : null;
    let ok;
    try {
      ok = head
        ? fire(() => Sched.next(head))
        : then
          ? Mut
            ? Mut.fireThen(then, wall, at, fire)
            : fire(() => Origin.as(then.thenCause ?? Origin.none(), () => commit(then.then, `${then.name} then`)))
          : fire(next.cause ? () => Origin.as(next.cause, next.action) : next.action);
    } finally {
      Instant = instant;
    }
    sample();
    if (repeat && clock.timers.includes(next))
      next.due =
        next.gen === gen && next.due === due
          ? beatAfter(at, next.ms, Math.max(clock.now, wall ? to : clock.now))
          : clock.now + next.ms;
    drainAdvanceFocus?.();
    if (FireRefusal) return FireRefusal;
    if (ok !== true) return journal.at(-1);
    if (!head && !then && next.change) return true;
    if (stop?.()) {
      stopped = true;
      break;
    }
  }
  if (!stopped && !held) clock.now = Math.max(clock.now, to);
  for (const f of Clocked) f();
  if (FireRefusal) return FireRefusal;
  // Under the agent only: this journal is not a ring, and a page's own clock would add a line a tick.
  if (fired && clock.agent) say(`advance → ${fired} timer${fired === 1 ? '' : 's'} fired, epoch ${clock.epoch}`);
  // The driver waits for in-flight work after a firing. A retry that cannot move must end the jump.
  if (Mut && held && stop) return fired > 0 || Mut.refuseHeld();
  return stopped;
}
export function fire(f) {
  for (const c of Clocked) c();
  Timing = true;
  try {
    return f();
  } finally {
    Timing = false;
  }
}
let driving = 0,
  painting = 0;
export function drive() {
  const wait = TimerWait;
  if (wait?.admitting()) return;
  clearTimeout(driving);
  if (clock.agent || Poisoned) return;
  const [mutation, at, queued] = mutationDue();
  const canWake = Mut && !queued && Mut.isHeld(mutation)
    ? Mut.timerBeforeHeld(at, Math.max(clock.now, performance.now() - start)) : null;
  let next = canWake ? Infinity : at;
  const pending = wait?.pendingCutoff() ?? Infinity;
  if (!clock.stopped && (!canWake || pending < at)) next = Math.min(next, pending);
  // no timer while a wake runs unseen (wakes.js)
  for (const t of clock.stopped ? clock.timers.filter(t => t.presentation) : clock.timers)
    if (!t.frame && (!t.change || t.ready)) {
      const wake = wait?.wake(t) ?? t.due + (t.tolerance ?? 0);
      if (!canWake || canWake(t, wake)) next = Math.min(next, wake);
    }
  if (!isFinite(next)) return;
  const token = wait?.generation();
  driving = setTimeout(
    () => {
      if (clock.agent || token !== TimerWait?.generation()) return;
      const cutoff = Math.max(clock.now, performance.now() - start);
      if (wait && !clock.stopped) wait.check(false, cutoff, false);
      else { advance(cutoff, true); drive(); }
    },
    Math.min(2147483647, Math.max(0, next - (performance.now() - start))),
  );
}
// Presented frames: before each paint, timers due by the frame's time, then
// every frame task once at it (Runner::frame).
export function paint() {
  if (painting || typeof requestAnimationFrame !== 'function') return;
  const token = TimerWait?.generation();
  painting = requestAnimationFrame(function frame(ts) {
    if (Poisoned || token !== TimerWait?.generation()) return;
    painting = 0;
    if (clock.agent || !clock.timers.some(t => t.frame)) return;
    painting = requestAnimationFrame(frame);
    const cutoff = Math.max(clock.now, ts - start), wait = TimerWait,
      earlierTurn = !clock.stopped && wait?.pendingCutoff() < cutoff;
    if (wait && !clock.stopped) wait.check(true, cutoff, false);
    else advance(cutoff, true);
    if (earlierTurn || Mut?.mutationHeld(cutoff) || wait?.pendingCutoff() <= cutoff) return drive();
    if (wait?.admitting()) return;
    const at = clock.now,
      rev = Rev,
      ticket = Ticket;
    NowRead = false;
    // A frame task's commit may arm or drop one (a gate, LLP 1092 D10): each armed at the frame's start fires once.
    for (const t of clock.timers.filter(t => t.frame).sort((a, b) => !!a.hatch - !!b.hatch || timerOrder(a, b)))
      if (clock.timers.includes(t)) {
        t.base = at;
        t.k = 1;
        t.due = vf(at, 1);
        (clock.timerFirings ??= Array(7).fill(0))[6]++;
        fire(t.cause ? () => Origin.as(t.cause, t.action) : t.action);
      }
    // Frames whose tasks changed nothing and read no clock would change
    // nothing again until state does: the loop parks until a commit writes
    // (skipping a frame that would commit nothing is unobservable).
    if (Rev === rev && Ticket === ticket && !NowRead && !clock.timers.some(t => t.hatch && t.frame)) {
      cancelAnimationFrame(painting);
      painting = 0;
      Parked = Rev;
    }
    drive();
  });
}
let NowRead = false,
  Parked = -1;
/** After a commit that wrote: a parked frame loop runs again. */
export function unpark() {
  if (Parked >= 0 && Rev !== Parked) {
    Parked = -1;
    paint();
  }
}
/** The timers stop until the next `drive` or `paint` (rt-link.js `pauseTimers`). */
export function pauseTimers() {
  clearTimeout(driving);
  globalThis.cancelAnimationFrame?.(painting);
  driving = painting = 0;
}
/** Drain work due by `to` before an input arrives (Runner::run_held): continues past change receipt boundaries and
 * recoverable refusals, stopping on completion, poison, non-finite clock, or the 4096-step timer fire limit.
 * Returns whether the drain stopped at the fire limit. */
export function advanceBeforeInput(to, wall) {
  if (deferForReplacement(() => advanceBeforeInput(to, wall))) return false;
  if (!Number.isFinite(to) || Poisoned) return false;
  // Keep queued focus/change events out of `FocusQueue` while due continuations commit ahead of the next event.
  const saved = FocusQueue.length ? FocusQueue.splice(0) : null;
  try {
    const wait = TimerWait, pending = wait?.pendingCutoff();
    if (Firings === null && wall && pending <= to && !Mut?.mutationHeld(pending)) wait.check();
    for (let steps = 0; steps < FIRE_LIMIT; steps++) {
      const result = advance(to, wall);
      if (result === false || Poisoned) return false;
      if (result === true) continue;
      if (typeof result === 'string' && result.includes('(TIMER_FIRE_LIMIT)')) return true;
    }
    return true;
  } finally {
    if (saved && !Poisoned) FocusQueue.unshift(...saved);
  }
}
// Read untracked (an action's body, a handler's curried argument evaluated as the event arrives) it is the clock now:
// the commit's time, or outside one the time the runner would evaluate the arguments at. A derive, resource or the
// tree reads it tracked, as of the last commit: an advance that fired nothing committed no new time.
export const x_performanceNow = () => {
  NowRead = true;
  if (Listener) return read(Now);
  if (!Writes) time();
  return clock.now;
};
