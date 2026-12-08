//! A held source's results (LLP 1103 D5a). While `hold source` holds a
//! source, each of its resources is asked, sent and answered as without the
//! hold; what the ask ends with, a value or a failure, is kept on an ask the
//! runner holds and never sends, and `release source` publishes it through
//! the path a reply lands on. The resource stays pending until then.

use super::super::*;
use crate::failure::Failure;
use crate::held::Held;

/// What a held resource's ask ended with: a shape-checked value or a failure.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub(in crate::runner) enum Kept {
    Value(Held),
    Failure(Failure),
}

impl<D: DataSource> Runner<D> {
    /// Whether ask `p`'s end is kept: a resource's one-shot ask whose source
    /// is held. A stream's messages and end, and a mutation's reply, are not.
    pub(in crate::runner) fn should_keep(&self, p: &PendingReq) -> bool {
        matches!(p.target, Target::Resource(_))
            && p.stream.is_none()
            && !p.upload
            && self.faults.source_held(&p.source)
    }

    /// Keeps `end`, the end of ask `p`, which has left `pending` with its
    /// target's other tickets, on a kept ask under a fresh ticket that takes
    /// `p`'s cause, owned by no invocation; returns that ticket. Tickets
    /// order the kept asks as their results became ready. `p` may be an
    /// overrun's re-ask wait, which a spent streak or its invocation's end
    /// fails. The hold counts the result once the commit that keeps it stands.
    pub(in crate::runner) fn keep_end(&mut self, p: PendingReq, end: Kept) -> u64 {
        debug_assert!(self.should_keep(&p) && p.kept.is_none());
        debug_assert!(p.reask_at.is_none() || matches!(end, Kept::Failure(_)));
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.restamp_kept(p.ticket, ticket);
        let what = match end {
            Kept::Value(_) => "answer",
            Kept::Failure(_) => "failure",
        };
        self.log(format!(
            "request {} ({}): its {what} is kept while {} is held (ticket {ticket})",
            p.ticket,
            self.target_name(p.target),
            p.source
        ));
        self.pending.push(PendingReq {
            ticket,
            kept: Some(end),
            // What its own turn wrote does not ask it again, as it does not
            // ask a landed answer again.
            module_again: Some(self.store.revision()),
            // Its streak of re-asks is over, as a landed answer's is.
            reask_at: None,
            reasks: 0,
            // Never sent: no transport, turn or effects of its own.
            completion: None,
            module: None,
            refusal: None,
            refused: false,
            continuation: None,
            fetch: None,
            call: None,
            keepable: None,
            sent: false,
            grant: None,
            effects: false,
            replay_unsafe: false,
            held: false,
            long_poll: false,
            replied: false,
            fixture_opened: false,
            stand_in: false,
            ..p
        });
        self.sync_pending_flags();
        ticket
    }

    /// Kept ask `kept` of `target` stands, past any rollback: the hold
    /// counts its result, and the handles its reply carried are kept with
    /// it, or disposed of if the commit that kept it let it go.
    pub(in crate::runner) fn kept_stands(
        &mut self,
        kept: u64,
        target: Target,
        handles: Option<(String, Vec<String>)>,
    ) {
        let Target::Resource(i) = target else {
            unreachable!("only a resource's result is kept")
        };
        let source = self.plan.str(self.resource_row(i).source);
        self.faults.count_hold_source_hit(source);
        if let Some(handles) = handles {
            self.kept_handles.push((kept, handles));
            self.dispose_let_go_handles();
            debug_assert!(self.kept_handles.len() <= self.resources.len());
        }
    }

    /// Disposes of the handles kept with each result whose ask is no longer
    /// pending: no reply names a kept ask's ticket, so one let go unpublished
    /// (by a standing commit, poison or the runner's end) is never delivered
    /// (LLP 1133.009 D6).
    pub(in crate::runner) fn dispose_let_go_handles(&mut self) {
        let pending = &self.pending;
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.kept_handles)
            .into_iter()
            .partition(|(t, _)| !pending.iter().any(|p| p.ticket == *t));
        self.kept_handles = kept;
        for (_, handles) in gone {
            self.dispose(handles, "its kept result was let go");
        }
    }

    /// Refuses the ask of resource `i` that its settlement answered, when
    /// its source is held: this runner keeps only a result that a reply
    /// brings.
    pub(in crate::runner) fn refuse_held_at_once(&self, i: usize) -> Result<(), RunnerError> {
        let source = self.plan.str(self.resource_row(i).source);
        if !self.faults.source_held(source) {
            return Ok(());
        }
        let resource = self.target_name(Target::Resource(i));
        let why = format!(
            "hold source {source}: {resource} was answered at once, which this runner does not keep yet"
        );
        Err(RunnerError::Data {
            resource,
            error: DataError::Unavailable(why),
        })
    }

    /// `release source <source>` (LLP 1103 D5a): removes the hold, then
    /// publishes each result kept under it that is still its resource's, in
    /// the order the results became ready, each as its own commit under its
    /// ask's cause. A refused publication fails its resource, as a refused
    /// reply does, and the rest are still published; one that poisons the
    /// runner ends the release, and the rest go with every pending ask.
    pub(crate) fn release_source(&mut self, source: &str) -> Result<Advanced, String> {
        self.take_fault_logs();
        if !self.faults.release_source_hold(source) {
            return Err(format!(
                "release source {source}: no hold is armed for {source}"
            ));
        }
        let mut cohort: Vec<u64> = (self.pending.iter())
            .filter(|p| p.kept.is_some() && p.source == source && !self.is_superseded(p.ticket))
            .map(|p| p.ticket)
            .collect();
        cohort.sort_unstable();
        let (mut receipts, mut error) = (Vec::new(), None);
        for ticket in cohort {
            if self.poisoned {
                break;
            }
            match self.publish_kept(ticket) {
                Ok(Some(receipt)) => receipts.push(Timed {
                    at_ms: self.now_ms,
                    receipt,
                }),
                Ok(None) => {}
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }
        Ok(Advanced {
            receipts,
            now_ms: self.now_ms,
            error,
            stopped_on_request: false,
            needs_apply: false,
        })
    }

    /// Publishes kept ask `ticket` as its reply would have landed: a value,
    /// with the handles its reply carried, through `land_answer`, a failure
    /// through `release_failed`.
    fn publish_kept(&mut self, ticket: u64) -> Result<Option<CommitReceipt>, RunnerError> {
        // An earlier publication retired it (new arguments, an unmount).
        let Some(pos) = self.pending.iter().position(|p| p.ticket == ticket) else {
            return Ok(None);
        };
        let target = self.pending[pos].target;
        let kept = self.pending[pos].kept.clone().expect("a kept ask");
        let handles = (self.kept_handles.iter().position(|(t, _)| *t == ticket))
            .map(|at| self.kept_handles.remove(at).1);
        debug_assert!(handles.is_none() || matches!(kept, Kept::Value(_)));
        let answering = std::mem::replace(&mut self.churn.answering, true);
        let out = self.arrived(|r| match kept {
            Kept::Failure(why) => r.release_failed_as_asked(ticket, target, why),
            Kept::Value(value) => r.land_reply(pos, "its kept answer", handles, |r, p| {
                let Target::Resource(i) = target else {
                    unreachable!("only a resource's result is kept")
                };
                let named = (r.target_name(target), r.resource_row(i).ty);
                r.land_answer(p, value.read(&r.plan), named, false, false, 1)
            }),
        });
        self.churn.answering = answering;
        out
    }
}

/// A runner that ends, replaced at a reload or with its session, lets every
/// ask go: the handles kept with its results are disposed of while its
/// native handler is still there. Not while the thread unwinds a panic, when
/// a handler that panicked too would abort the process.
impl<D: DataSource> Drop for Runner<D> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.pending.clear();
            self.dispose_let_go_handles();
        }
    }
}

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "kept_wire_tests.rs"]
mod wire_tests;
