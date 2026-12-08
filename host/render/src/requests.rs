//! A settle's requests: handed to the executor, and an app's aborts answered.
use super::{Executor, Settled};
use super::{Ids, Projection, Rendered};
use exact_runner::{DataSource, Dispatch, FailureKind, Outcome, RequestOut, Runner, RunnerError};
use exact_web::document::Site;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// [`crate::render_with`], with a fixed render timestamp in milliseconds since the
/// Unix epoch, including every initializer, resource argument and checkpoint,
/// and the web build's delivery facts available before any initializer runs.
#[allow(clippy::too_many_arguments)]
pub fn render_with_at<D: DataSource + 'static, F: Fn() -> D>(
    plan: impl Into<exact_runner::Program>,
    data: &F,
    viewport: exact_runner::Viewport,
    location: &str,
    site: &Site,
    deadline: Duration,
    ids: Ids,
    projection: Projection,
    now_ms: f64,
    delivery: &exact_runner::delivery::Delivery,
) -> Result<Rendered, String> {
    super::render_with_faults_at(
        plan, data, viewport, location, site, deadline, ids, projection, now_ms, delivery, None,
        None,
    )
}

fn hand_out<D: DataSource>(runner: &mut Runner<D>, executor: &Executor, held: &mut Held) {
    executor.forget(|ticket| runner.holds(ticket));
    // Of the uploads it let go, which had begun to go out (LLP 1016.000 D10).
    let started = executor.let_go_started(|ticket| runner.holds(ticket));
    runner.uploads_started(&started);
    lift(runner, executor, held);
    for r in runner.take_requests() {
        runner.record_render_request(&r);
        // A deadline out of range, or a keepalive Fetch would not send, is refused alike on every host, device work
        // too: the executor refuses it at admission, before a fixture, and its refusal is the source's to shape.
        if r.request
            .timeout_refusal()
            .or(r.request.keepalive_refusal())
            .is_some()
        {
            held.ruled.insert(r.ticket, r.request.is_ordered());
            run(runner, executor, held, r, Dispatch::Missing);
            continue;
        }
        // Device capabilities: the environment has none; nor may a long poll run on other work (LLP 1016.000
        // D8). Each keeps its placeholder for the client to ask.
        if r.request.surface.is_some()
            || r.request.storage.is_some()
            || r.request.long_poll_refusal().is_some()
        {
            held.refused.insert(r.ticket);
            continue;
        }
        if r.request.is_share_ack() {
            let _ = exact_runner::share_ack::arm(runner, &r, false);
            continue;
        }
        let dispatch = if let Some(fault) = runner.fault_dispatch(&r) {
            fault
        } else {
            match r.request.continuation {
                Some(token) => runner.dispatch_work(token),
                None if r.request.is_native() => runner.native_work(&r.request),
                None => Dispatch::Missing,
            }
        };
        run(runner, executor, held, r, dispatch);
    }
    for (token, dispatch) in runner.release_work() {
        if let Some(r) = held.parked.remove(&token) {
            run(runner, executor, held, r, dispatch);
        }
    }
    // Again for what this batch put behind a refusal with nothing earlier
    // in flight: no completion would come to lift it.
    lift(runner, executor, held);
}

/// A render's requests that aren't simply in flight. What the last commit
/// asked for goes to the executor (LLP 1016 D2); a continuation is
/// dispatched on this thread, after that commit (LLP 1027.002 D3), and one
/// its source holds waits for a later release.
#[derive(Default)]
struct Held {
    /// Held by their source until a later commit releases them.
    parked: BTreeMap<u64, RequestOut>,
    /// Refused by the environment: the resource keeps its placeholder.
    refused: BTreeSet<u64>,
    /// Turned away at the executor's limits: the render is busy.
    busy: BTreeSet<u64>,
    /// Refused by a rule every host applies, until the executor's admission
    /// refuses them: whether each is ordered.
    ruled: BTreeMap<u64, bool>,
}

impl Held {
    /// An admission refusal: a rule's goes to the runner, which gives it to
    /// `parse` in its ordered place, as a host does; any other is the
    /// executor's limit, and the render is busy.
    fn refused_at_admission<D: DataSource>(
        &mut self,
        runner: &mut Runner<D>,
        ticket: u64,
        reason: String,
    ) {
        match self.ruled.remove(&ticket) {
            Some(ordered) => runner.refuse_request(ticket, reason, ordered),
            None => {
                self.busy.insert(ticket);
            }
        }
    }
}

/// The ordered fence lifts once the work admitted before it has drained and
/// the runner holds no ordered refusal, as on a host: what it held is
/// admitted, refused, or the render is busy. A limit's refusal with nothing
/// in flight lifts again, until something runs or none is held.
fn lift<D: DataSource>(runner: &mut Runner<D>, executor: &Executor, held: &mut Held) {
    while executor.ordered_idle() && !runner.has_ordered_request_refusals() {
        let refused = executor.resume_ordered();
        if refused.is_empty() {
            return;
        }
        for (ticket, reason) in refused {
            held.refused_at_admission(runner, ticket, reason);
        }
    }
}

fn run<D: DataSource>(
    runner: &mut Runner<D>,
    executor: &Executor,
    held: &mut Held,
    r: RequestOut,
    dispatch: Dispatch,
) {
    let ticket = r.ticket;
    let admitted = match dispatch {
        Dispatch::Run(work) => executor.run(r, Some(work)),
        Dispatch::Held => {
            if let Some(token) = r.request.continuation {
                held.parked.insert(token, r);
            }
            Ok(())
        }
        // A re-ask: settled in its ordered place, no work (LLP 1041 §8.4).
        Dispatch::Again => executor.again(&r),
        Dispatch::Host(_) | Dispatch::Missing => executor.run(r, None),
    };
    if let Err(reason) = admitted {
        held.refused_at_admission(runner, ticket, reason);
    }
}

/// A fetch the app aborted: its answer goes on now, and its request is
/// cancelled whatever its method, as on a host. Whether any answer went on.
pub(super) fn settle_aborts<D: DataSource>(
    runner: &mut Runner<D>,
    executor: &Executor,
) -> Result<bool, RunnerError> {
    runner.collect_aborts();
    let mut aborted = false;
    while let Some((ticket, outcome)) = runner.take_aborted_answer() {
        runner.fulfill_measured(ticket, outcome, None)?;
        aborted = true;
    }
    executor.cancel(&runner.take_explicit_aborts());
    Ok(aborted)
}

/// Run `runner`'s requests through `executor` until none is in flight but
/// the ones the environment refused, or until `deadline`. Each reply is a
/// commit, as on a host; a failed request is the source's data to shape
/// (LLP 1016 D4). An error returned by fulfillment ends the render.
pub fn settle<D: DataSource>(
    runner: &mut Runner<D>,
    executor: &Executor,
    deadline: Instant,
) -> Result<Settled, RunnerError> {
    settle_with_clock(runner, executor, deadline, Instant::now, || {
        executor.drain().pop()
    })
}

fn settle_with_clock<D: DataSource>(
    runner: &mut Runner<D>,
    executor: &Executor,
    deadline: Instant,
    clock: impl Fn() -> Instant,
    mut next: impl FnMut() -> Option<super::pump::Completion>,
) -> Result<Settled, RunnerError> {
    let mut held = Held::default();
    loop {
        hand_out(runner, executor, &mut held);
        // A share acknowledgement's answer, and a refusal by rule, as a host
        // settles them: an ordered refusal once the ordered work admitted
        // before it has settled.
        let mut settled_now = false;
        while clock() < deadline {
            let Some((ticket, outcome)) = runner.take_request_refusal(executor.ordered_idle())
            else {
                break;
            };
            runner.fulfill_measured(ticket, outcome, None)?;
            settled_now = true;
            if clock() >= deadline {
                return Ok(Settled::Deadline);
            }
        }
        if clock() >= deadline {
            if let Some(item) = exact_runner::share_ack::take_any_settled(runner) {
                exact_runner::share_ack::requeue_settled(runner, vec![item]);
                return Ok(Settled::Deadline);
            }
        }
        if settled_now || settle_aborts(runner, executor)? {
            if clock() >= deadline {
                return Ok(Settled::Deadline);
            }
            continue;
        }
        if let Some(settled) = completion(runner, &held) {
            return Ok(settled);
        }
        executor.begin_pump();
        let mut pump = super::pump::Pump::new(&clock);
        let mut taken = false;
        loop {
            // An open stream's first value can complete the render (LLP 1162 D3).
            if let Some(settled) = completion(runner, &held) {
                return Ok(settled);
            }
            let Some((ticket, outcome, timing)) = pump.take(&mut next) else {
                break;
            };
            taken = true;
            if matches!(
                outcome,
                Outcome::Failed {
                    kind: FailureKind::Refused,
                    ..
                }
            ) {
                held.refused.insert(ticket);
            } else {
                runner.fulfill_measured(ticket, outcome, timing)?;
            }
            if clock() >= deadline {
                return Ok(Settled::Deadline);
            }
        }
        if taken {
            continue;
        }
        if clock() >= deadline {
            return Ok(Settled::Deadline);
        }
        executor.wait(deadline);
    }
}

fn completion<D: DataSource>(runner: &Runner<D>, held: &Held) -> Option<Settled> {
    runner
        .pending()
        .iter()
        // A re-ask's wait is the runner's, never the executor's: no timer
        // fires here, and the checkpoint lists it for the client to ask.
        // A stream that has answered is open, not in flight: the page
        // shows its message, and the checkpoint lists it for the client
        // to subscribe again. A mutation's stream ends with the render.
        .all(|(_, t)| {
            held.refused.contains(t)
                || held.busy.contains(t)
                || runner.is_reask_wait(*t)
                || runner.is_open_stream(*t)
        })
        .then_some(if held.busy.is_empty() {
            Settled::Complete
        } else {
            Settled::Busy
        })
}

#[cfg(test)]
#[path = "pump_tests.rs"]
mod tests;
