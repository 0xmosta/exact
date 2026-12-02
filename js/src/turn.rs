//! One data-module turn's clocks (LLP 1027 §budgets, as amended): the turn
//! is held to its budget in the calling thread's CPU time, the module's own
//! work, with a wall-clock backstop for a turn that waits rather than
//! works. Under CPU load the calling thread is taken off the core mid-turn;
//! a wall-clock budget refused a turn of 60 ms of work that read 247 ms, and
//! the resource kept its old value. Still post hoc, as before: the budget
//! never ends a turn, an interrupt does (LLP 1048.000 D10). A test times
//! turns on a ticking clock instead ([`Module::set_turn_step`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How many budgets of wall time a turn may take, whatever its CPU time, before it is refused:
/// a host-door call that blocks (an Apple hosted `native.call` waits on the main thread) costs no
/// CPU here, and stays bounded.
pub(crate) const WALL_BACKSTOP_BUDGETS: f64 = 10.0;

/// What a module's turns are timed on: this thread's clocks, or a test's
/// ticking clock, in nanoseconds, and its step.
#[derive(Default)]
pub(crate) struct TurnTime(Option<(Arc<AtomicU64>, u64)>);

/// A turn's start on both clocks, or on the ticking one.
pub(crate) struct TurnClock {
    wall: Instant,
    cpu: Option<Duration>,
    loading: Duration,
    background: Duration,
    native: exact_runner::Native,
    ticking: Option<(Arc<AtomicU64>, u64)>,
    drained: bool,
    drain_wall: Option<Instant>,
    drain_cpu: Option<Duration>,
}

/// What a turn took.
pub(crate) struct Took {
    /// The calling thread's CPU time, or the wall time where there is no thread CPU clock.
    pub(crate) own_ms: f64,
    pub(crate) wall_ms: f64,
    /// Whether `own_ms` is CPU time.
    pub(crate) cpu: bool,
    loading_ms: f64,
    /// Wall time spent while the page was backgrounded or frozen (excluded from
    /// the wall backstop and UI-hold warning, never from the CPU budget or a deadline).
    background_ms: f64,
    /// Own time spent in `engine.drain()`, when the turn entered a drain on real clocks.
    pub(crate) drain_own_ms: Option<f64>,
}

/// A turn that exceeded its budget or wall backstop, with numeric timings for
/// diagnostic formatting and LLP 1175 `OverrunError` reporting (#2390).
pub(crate) struct Overrun {
    pub(crate) why: String,
    pub(crate) own_ms: f64,
    pub(crate) wall_ms: f64,
    pub(crate) budget_ms: f64,
    pub(crate) drain_own_ms: Option<f64>,
}

impl Overrun {
    /// Enrich `why` with call-vs-drain CPU split and any foreign microtask steps
    /// observed during this turn's drain.
    pub(crate) fn with_drain(mut self, foreign_steps: u64) -> Self {
        if let Some(drain_ms) = self.drain_own_ms.filter(|&d| d >= 0.5 || foreign_steps > 0) {
            let call_ms = (self.own_ms - drain_ms).max(0.0);
            if foreign_steps > 0 {
                let s = if foreign_steps == 1 { "" } else { "s" };
                self.why.push_str(&format!(
                    " ({call_ms:.1} ms in call, {drain_ms:.1} ms in microtask drain, including {foreign_steps} step{s} outside this answer)"
                ));
            } else {
                self.why.push_str(&format!(
                    " ({call_ms:.1} ms in call, {drain_ms:.1} ms in microtask drain)"
                ));
            }
        } else if foreign_steps > 0 {
            let s = if foreign_steps == 1 { "" } else { "s" };
            self.why.push_str(&format!(
                " (including {foreign_steps} step{s} outside this answer in the microtask drain)"
            ));
        }
        self
    }
}

pub(crate) fn source_budgets(text: &str) -> Result<BTreeMap<String, f64>, String> {
    if text.is_empty() {
        return Ok(BTreeMap::new());
    }
    let budgets: BTreeMap<String, f64> = serde_json::from_str(text)
        .map_err(|error| format!("exact-js: invalid turnBudgets: {error}"))?;
    for (source, ms) in &budgets {
        if !(crate::DEFAULT_BUDGET_MS..=1000.).contains(ms) {
            return Err(format!(
                "exact-js: turnBudgets for `{source}` must be 100 to 1000 ms"
            ));
        }
    }
    Ok(budgets)
}

impl crate::Module {
    /// Per-source Hermes turn budgets frozen into this generation's bytecode.
    pub fn source_budgets(&self) -> &BTreeMap<String, f64> {
        &self.source_budgets
    }

    /// Times every turn on a clock that moves `step` as each turn starts, and
    /// at no other time: each turn takes one step, of its own time and of
    /// wall, and the steps add up across turns, spending the time a snapshot
    /// had to its deadline when it was prepared; real time spends none of it.
    /// What a budget or a deadline allows a turn then depends on the steps,
    /// not on how fast the machine runs the test (docs/testing.md); the
    /// runner's own checks of a deadline still read the wall clock, a bound
    /// only for a hanging test. A worker's instance gets a clock of its own.
    #[doc(hidden)]
    pub fn set_turn_step(&mut self, step: Duration) {
        self.turn_time = TurnTime(Some((Arc::default(), step.as_nanos() as u64)));
    }

    /// The budget of a turn that starts at `started`: the module's own, or the
    /// time left to a snapshot's deadline; on the ticking clock, what the
    /// snapshot had when it was prepared less the turns' steps.
    pub(crate) fn turn_budget_ms(&self, source: &str, started: Instant) -> f64 {
        let Some((deadline, given)) = self.snapshot_deadline else {
            return self
                .budget_ms
                .or_else(|| self.source_budgets.get(source).copied())
                .unwrap_or(crate::DEFAULT_BUDGET_MS);
        };
        match self.turn_time.elapsed_ms() {
            Some(ticked) => (given.as_secs_f64() * 1e3 - ticked).max(0.0),
            None => deadline.saturating_duration_since(started).as_secs_f64() * 1e3,
        }
    }
}

impl TurnTime {
    /// What the turns so far took on the ticking clock; none on this thread's clocks.
    fn elapsed_ms(&self) -> Option<f64> {
        (self.0.as_ref()).map(|(now, _)| now.load(Ordering::SeqCst) as f64 / 1e6)
    }

    /// A clock of the same kind, its own: what a worker's instance is timed on.
    pub(crate) fn fresh(&self) -> TurnTime {
        TurnTime(self.0.as_ref().map(|(_, step)| (Arc::default(), *step)))
    }
}

impl TurnClock {
    pub(crate) fn start(time: &TurnTime, native: &exact_runner::Native) -> TurnClock {
        let now = Instant::now();
        TurnClock {
            cpu: thread_cpu(),
            loading: exact_runner::Native::library_load_time(),
            background: native.background_time_at(now),
            native: native.clone(),
            wall: now,
            ticking: time
                .0
                .as_ref()
                .map(|(now, step)| (now.clone(), now.fetch_add(*step, Ordering::SeqCst))),
            drained: false,
            drain_wall: None,
            drain_cpu: None,
        }
    }

    /// Record the boundary before `engine.drain()` so an over-budget turn can
    /// report how much of its own time went to the call versus microtask drain.
    pub(crate) fn mark_drain(&mut self) {
        self.drained = true;
        if self.ticking.is_none() {
            self.drain_wall = Some(Instant::now());
            self.drain_cpu = thread_cpu();
        }
    }

    pub(crate) fn took(&self) -> Took {
        if let Some((now, started)) = &self.ticking {
            let ms = (now.load(Ordering::SeqCst) - started) as f64 / 1e6;
            return Took {
                own_ms: ms,
                wall_ms: ms,
                cpu: false,
                loading_ms: 0.0,
                background_ms: 0.0,
                drain_own_ms: None,
            };
        }
        let now = Instant::now();
        let wall_ms = now.saturating_duration_since(self.wall).as_secs_f64() * 1e3;
        let loading_ms = exact_runner::Native::library_load_time()
            .saturating_sub(self.loading)
            .as_secs_f64()
            * 1e3;
        let background_ms = self
            .native
            .background_time_at(now)
            .saturating_sub(self.background)
            .as_secs_f64()
            * 1e3;
        match (self.cpu, thread_cpu()) {
            (Some(a), Some(b)) => {
                let own_ms = b.saturating_sub(a).as_secs_f64() * 1e3;
                let drain_own_ms = self.drain_cpu.map(|dc| {
                    let wall_drain = self.drain_wall.map_or(wall_ms, |dw| {
                        now.saturating_duration_since(dw).as_secs_f64() * 1e3
                    });
                    (b.saturating_sub(dc).as_secs_f64() * 1e3)
                        .min(wall_drain)
                        .min(own_ms.min(wall_ms))
                });
                Took {
                    own_ms,
                    wall_ms,
                    cpu: true,
                    loading_ms,
                    background_ms,
                    drain_own_ms,
                }
            }
            _ => {
                let drain_own_ms = self
                    .drain_wall
                    .map(|dw| (now.saturating_duration_since(dw).as_secs_f64() * 1e3).min(wall_ms));
                Took {
                    own_ms: wall_ms,
                    wall_ms,
                    cpu: false,
                    loading_ms,
                    background_ms,
                    drain_own_ms,
                }
            }
        }
    }
}

impl TurnClock {
    /// What the turn took against `budget_ms` (`Took::over`); a turn within it that still held a
    /// thread the UI waits on (`main_thread`: `Main` placement) past the budget on the wall clock
    /// is said in `journal`, beside the slow-load line, never refused (theme2's 15:57 ruling: a
    /// refusal after the fact shortens no freeze).
    pub(crate) fn judge(
        &self,
        budget_ms: f64,
        deadline: bool,
        main_thread: bool,
        source: &str,
        journal: &mut crate::Logs,
    ) -> Option<Overrun> {
        let took = self.took();
        let over = took.over(budget_ms, deadline);
        if let Some(why) = over {
            let own_ms = took.own_ms.min(took.wall_ms);
            return Some(Overrun {
                why,
                own_ms,
                wall_ms: took.wall_ms,
                budget_ms,
                drain_own_ms: took.drain_own_ms,
            });
        }
        let held = took.held(main_thread, deadline, source, budget_ms);
        journal.extend(held.map(|line| (crate::Writer::Runtime, line)));
        None
    }
}

impl Took {
    /// The journal's line for a turn within its budget that held a thread the UI waits on past it.
    fn held(
        &self,
        main_thread: bool,
        deadline: bool,
        source: &str,
        budget_ms: f64,
    ) -> Option<String> {
        let wall_ms = (self.wall_ms - self.background_ms).max(0.0);
        (main_thread && !deadline && wall_ms > budget_ms).then(|| {
            format!(
                "a data turn held the UI thread {:.0} ms ({:.0} ms of its own): `{source}`",
                wall_ms, self.own_ms
            )
        })
    }

    /// Why the turn is over `budget_ms`, or `None` when it is within it: its own time past the
    /// budget, or its foreground wall time past the backstop. `deadline`: the budget is the time
    /// left to a snapshot's deadline, which is wall time, and is held as wall time.
    pub(crate) fn over(&self, budget_ms: f64, deadline: bool) -> Option<String> {
        if deadline {
            return (self.wall_ms > budget_ms).then(|| {
                format!(
                    "took {:.1} ms, over the {budget_ms} ms left to its deadline",
                    self.wall_ms
                )
            });
        }
        // One thread runs for no longer than the wall clock moved: a thread CPU clock that reads more (one that
        // counts other threads' time, as a translating simulator's can) is held to the wall.
        let own_ms = self.own_ms.min(self.wall_ms);
        // (a zero budget refuses any turn in its own words: a coarse CPU clock can read 0)
        if own_ms > budget_ms || (budget_ms <= 0.0 && self.wall_ms > 0.0) {
            let clock = if self.cpu {
                format!(
                    "{:.1} ms of its own (CPU) time ({:.1} ms of wall)",
                    own_ms, self.wall_ms
                )
            } else {
                format!("{:.1} ms", own_ms)
            };
            return Some(format!(
                "took {clock}, over the {budget_ms} ms budget for one turn"
            ));
        }
        let backstop = budget_ms * WALL_BACKSTOP_BUDGETS;
        let wall_ms = (self.wall_ms - self.loading_ms - self.background_ms).max(0.0);
        (wall_ms > backstop).then(|| {
            format!(
                "waited {:.1} ms of wall ({:.1} ms of CPU), over the {backstop} ms a turn may take with a {budget_ms} ms turn budget",
                wall_ms, self.own_ms
            )
        })
    }
}

/// This thread's CPU time, where the platform keeps one.
#[cfg(unix)]
fn thread_cpu() -> Option<Duration> {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid timespec for the call to fill.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    (read == 0).then(|| Duration::new(t.tv_sec as u64, t.tv_nsec as u32))
}

/// This thread's CPU time (kernel and user), in the scheduler's ticks of about 15.6 ms: a turn's
/// CPU time reads in those steps here.
#[cfg(windows)]
fn thread_cpu() -> Option<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the current thread's pseudo-handle and four valid FILETIMEs to fill.
    let ok = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let hundreds = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    (ok != 0).then(|| Duration::from_nanos((hundreds(kernel) + hundreds(user)) * 100))
}

#[cfg(not(any(unix, windows)))]
fn thread_cpu() -> Option<Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn took(own_ms: f64, wall_ms: f64) -> Took {
        Took {
            own_ms,
            wall_ms,
            cpu: true,
            loading_ms: 0.0,
            background_ms: 0.0,
            drain_own_ms: None,
        }
    }

    #[test]
    fn overrun_formats_call_drain_split_and_foreign_steps() {
        let base = Overrun {
            why: "took 150.0 ms of its own (CPU) time (151.0 ms of wall), over the 100 ms budget for one turn".into(),
            own_ms: 150.0,
            wall_ms: 151.0,
            budget_ms: 100.0,
            drain_own_ms: Some(148.5),
        };
        let with_foreign = Overrun {
            why: base.why.clone(),
            ..base
        }
        .with_drain(87);
        assert!(with_foreign.why.ends_with(
            "(1.5 ms in call, 148.5 ms in microtask drain, including 87 steps outside this answer)"
        ));
        let drain_only = Overrun {
            why: base.why.clone(),
            ..base
        }
        .with_drain(0);
        assert!(drain_only
            .why
            .ends_with("(1.5 ms in call, 148.5 ms in microtask drain)"));
        let foreign_ticking = Overrun {
            why: base.why.clone(),
            drain_own_ms: None,
            ..base
        }
        .with_drain(1);
        assert!(foreign_ticking
            .why
            .ends_with("(including 1 step outside this answer in the microtask drain)"));
    }

    #[test]
    fn a_turn_is_held_to_its_own_time_with_a_wall_backstop() {
        // Descheduled: 60 ms of work over 247 ms of wall is within 100 ms.
        assert!(took(60.0, 247.0).over(100.0, false).is_none());
        // Its own time past the budget is refused, whatever the wall.
        assert!(took(130.0, 140.0)
            .over(100.0, false)
            .unwrap()
            .contains("130.0 ms of its own (CPU) time"));
        // Waiting past the backstop is refused, with no CPU to speak of.
        assert!(took(2.0, 1200.0)
            .over(100.0, false)
            .unwrap()
            .contains("over the 1000 ms a turn may take"));
        assert!(took(2.0, 4000.0).over(400.0, false).is_none());
        assert_eq!(
            took(2.0, 4001.0).over(400.0, false).as_deref(),
            Some("waited 4001.0 ms of wall (2.0 ms of CPU), over the 4000 ms a turn may take with a 400 ms turn budget")
        );
        // A snapshot's deadline is wall time.
        assert!(took(10.0, 300.0).over(250.0, true).is_some());
        assert!(took(10.0, 200.0).over(250.0, true).is_none());
        // A zero budget refuses in its own words even when a coarse clock reads no CPU.
        assert!(took(0.0, 3.0)
            .over(0.0, false)
            .unwrap()
            .contains("over the 0 ms budget for one turn"));
        // A thread CPU clock that reads past the wall is held to the wall: 3357 ms of "CPU" in 87 ms of wall is
        // 87 ms, within 100 ms; past the budget on the wall it is refused at the wall's time.
        assert!(took(3357.0, 87.0).over(100.0, false).is_none());
        assert!(took(3357.0, 140.0)
            .over(100.0, false)
            .unwrap()
            .contains("140.0 ms of its own (CPU) time (140.0 ms of wall)"));
        // An unlimited budget never refuses.
        assert!(took(1e6, 1e7).over(f64::INFINITY, false).is_none());
    }

    #[test]
    fn only_a_library_load_leaves_the_wall_backstop() {
        let mut turn = took(2.0, 1400.0);
        turn.loading_ms = 1300.0;
        assert!(turn.over(100.0, false).is_none());
        assert!(
            turn.over(100.0, true).is_some(),
            "deadlines stay on wall time"
        );
        turn.own_ms = 110.0;
        assert!(
            turn.over(100.0, false).is_some(),
            "own work is still bounded"
        );
        turn.own_ms = 2.0;
        turn.wall_ms = 2400.0;
        assert!(
            turn.over(100.0, false).is_some(),
            "other waits stay bounded"
        );
        let native = exact_runner::Native::default();
        let clock = TurnClock::start(&TurnTime::default(), &native);
        exact_runner::Native::record_library_load(Duration::from_millis(1300));
        assert_eq!(clock.took().loading_ms, 1300.0);
        assert_eq!(
            TurnClock::start(&TurnTime::default(), &native)
                .took()
                .loading_ms,
            0.0
        );
    }

    #[test]
    fn background_suspension_leaves_the_wall_backstop_and_keeps_the_cpu_budget() {
        // #2654: a turn suspended in the background reads long wall time with a few ms of CPU.
        let mut turn = took(6.9, 4593.2);
        turn.background_ms = 4586.0;
        assert!(turn.over(100.0, false).is_none());
        assert!(
            turn.held(true, false, "link", 100.0).is_none(),
            "background suspension does not report a UI thread hold"
        );
        assert!(
            turn.over(100.0, true).is_some(),
            "snapshot deadlines stay on wall time"
        );
        // Real CPU work past the budget is still refused even in the background.
        turn.own_ms = 110.0;
        assert!(
            turn.over(100.0, false).is_some(),
            "CPU budget still applies while backgrounded"
        );
        // Foreground waits past the backstop are still refused even when the turn also saw background.
        turn.own_ms = 6.9;
        turn.wall_ms = 5700.0;
        assert!(
            turn.over(100.0, false)
                .unwrap()
                .contains("over the 1000 ms a turn may take"),
            "foreground wall wait past the backstop is still refused"
        );
        // Live TurnClock excludes wall time spent while the runner's page is backgrounded,
        // both when the turn finishes before returning to foreground and after.
        let native = exact_runner::Native::default();
        native.set_background(true);
        let clock = TurnClock::start(&TurnTime::default(), &native);
        std::thread::sleep(Duration::from_millis(25));
        let in_bg = clock.took();
        assert!(in_bg.wall_ms >= 25.0);
        assert!(
            (in_bg.wall_ms - in_bg.background_ms).abs() < 1.0,
            "wall {} vs bg {}",
            in_bg.wall_ms,
            in_bg.background_ms
        );
        assert!(in_bg.over(1.0, false).is_none());
        native.set_background(false);
        let resumed = clock.took();
        assert!(resumed.background_ms >= 25.0);
        assert!(resumed.over(1.0, false).is_none());
    }

    #[test]
    fn a_ticking_clock_times_each_turn_one_step_and_adds_them_up() {
        let native = exact_runner::Native::default();
        let time = TurnTime(Some((Arc::default(), 60_000_000)));
        let first = TurnClock::start(&time, &native);
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(first.took().own_ms, 60.0);
        assert_eq!(first.took().wall_ms, 60.0);
        // A clock kept from an earlier turn reads the steps since.
        let second = TurnClock::start(&time, &native);
        assert_eq!(second.took().own_ms, 60.0);
        assert_eq!(first.took().own_ms, 120.0);
        let fresh = time.fresh();
        assert_eq!(TurnClock::start(&fresh, &native).took().own_ms, 60.0);
        assert!(TurnClock::start(&TurnTime::default(), &native)
            .ticking
            .is_none());
    }

    #[test]
    fn this_threads_cpu_clock_counts_work_and_not_sleep() {
        let native = exact_runner::Native::default();
        let clock = TurnClock::start(&TurnTime::default(), &native);
        std::thread::sleep(Duration::from_millis(60));
        let slept = clock.took();
        assert!(slept.wall_ms >= 60.0);
        if slept.cpu {
            assert!(slept.own_ms < 30.0, "{} ms of CPU asleep", slept.own_ms);
        }
        // Work until the clock reads 20 ms of its own, however long the machine takes to give it.
        let clock = TurnClock::start(&TurnTime::default(), &native);
        let mut x = 0u64;
        while clock.took().cpu && clock.took().own_ms < 20.0 && clock.took().wall_ms < 30_000.0 {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
        }
        let worked = clock.took();
        if worked.cpu {
            assert!(
                worked.own_ms >= 20.0,
                "{} ms of CPU in {} ms of wall",
                worked.own_ms,
                worked.wall_ms
            );
        }
    }

    #[test]
    fn a_turn_held_past_its_budget_is_said_only_where_the_ui_waits() {
        let held = took(20.0, 180.0);
        assert_eq!(
            held.held(true, false, "work", 100.0).unwrap(),
            "a data turn held the UI thread 180 ms (20 ms of its own): `work`"
        );
        assert!(
            held.held(false, false, "work", 100.0).is_none(),
            "a worker's turn holds no UI"
        );
        assert!(
            held.held(true, true, "work", 100.0).is_none(),
            "a snapshot has its deadline"
        );
        assert!(took(20.0, 60.0).held(true, false, "work", 100.0).is_none());
    }
}
