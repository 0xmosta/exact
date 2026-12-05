//! Work that outlives its answer (LLP 1146 D2). A let-go call whose awaited
//! fetch has effects is set aside until the commit that let it go ends
//! (`set_aside`); the runner then names the requests it keeps
//! (`keep_sent_now`), the prelude adopts each one's fetch (`__exact_adopt`)
//! and forgets the call, and the fetch's reply reaches the let-go call's
//! continuation in a module turn: the store installed and no checkpoint
//! open, so what the turn writes stands on its own. A refused commit puts
//! such a call back instead, when an equal one had replaced it.
use super::{watch::Watched, wire, DataError, Key, Module, Parked};
use exact_runner::{InFlight, Outcome, Store};
use std::collections::HashMap;

/// Let-go calls set aside for the runner's `keep_sent`, and what it last said
/// is in flight.
#[derive(Default)]
pub(crate) struct Letting {
    /// Let-go calls whose awaited fetch has effects, set aside until the
    /// commit that let them go ends: the runner then names the ones it keeps,
    /// and the rest are forgotten.
    pub(super) calls: Vec<(Key, Parked)>,
    kept: std::collections::HashSet<u64>,
    /// What the runner said is in flight at its last `forgotten`, by key: a
    /// continuation's token, or `None` for a plain request.
    pub(crate) flight: HashMap<Key, Option<u64>>,
}

impl Letting {
    pub(super) fn keep_ticket(&mut self, ticket: u64) {
        self.kept.insert(ticket);
    }
}

/// Start call `call`'s turn: the steps module work left for it run first
/// (LLP 1146 §2.3).
pub(crate) fn begin_turn(engine: &mut Watched, call: u64, source: &str) -> Result<(), DataError> {
    (engine
        .call("__exact_turn", [&call.to_string(), "", ""])
        .map(|_| ()))
    .map_err(|e| DataError::Unavailable(format!("`{source}` threw: {e}")))
}

impl Module {
    /// The calls a new call on `key` replaces, to forget now: those parked on
    /// it that are not set aside (`set_aside`), and its streams.
    pub(crate) fn replace_on(&mut self, key: &Key) -> Vec<u64> {
        let (gone, kept): (Vec<_>, Vec<_>) =
            (std::mem::take(&mut self.parked).into_iter()).partition(|(k, _)| k == key);
        self.parked = kept;
        let mut replaced = self.set_aside(gone);
        replaced.extend(
            (self.streams.iter())
                .filter(|(k, _)| k == key)
                .map(|(_, p)| p.call),
        );
        self.streams.retain(|(k, _)| k != key);
        replaced
    }

    /// Calls let go now: one whose awaited fetch has effects is set aside for
    /// `keep_sent_now`, and the others' calls are returned, to forget now. A
    /// worker keeps a protected secret's sent effect too: its proxy delivers
    /// the retained reply on the owner before releasing the lease.
    pub(crate) fn set_aside(&mut self, gone: Vec<(Key, Parked)>) -> Vec<u64> {
        let protected: std::collections::HashSet<_> = gone
            .iter()
            .filter(|(key, p)| {
                key.0.is_some()
                    && (self.main_thread || self.host.secrets.holds(p.call))
                    && p.effects
            })
            .map(|(_, p)| p.call)
            .collect();
        let mut forget = Vec::new();
        for (key, parked) in gone {
            if protected.contains(&parked.call) {
                self.work.calls.push((key, parked));
            } else {
                self.host.bodies.discard(parked.ticket);
                if !forget.contains(&parked.call) {
                    forget.push(parked.call);
                }
            }
        }
        forget
    }

    /// The let-go requests the runner keeps: each key and fetch identifies
    /// its parked request (LLP 1162 D2), whose adopted token is its ticket.
    /// Every call set aside is then forgotten, its other fetches rejected,
    /// unless the commit was `refused` and put its request back in flight:
    /// then it is parked again, and the call that replaced it forgotten.
    pub(crate) fn keep_sent_now(
        &mut self,
        let_go: &[InFlight<'_>],
        refused: bool,
    ) -> Vec<Option<u64>> {
        if let_go.is_empty() && self.work.calls.is_empty() {
            return Vec::new();
        }
        let mut kept = Vec::with_capacity(let_go.len());
        let mut forget = Vec::new();
        for f in let_go {
            let key = Module::key(Some(f.target), f.source, f.args);
            let Some(at) = (self.work.calls.iter())
                .position(|(k, p)| *k == key && Some(p.ticket) == f.fetch && p.effects)
            else {
                kept.push(None);
                continue;
            };
            let (_, parked) = self.work.calls.remove(at);
            let (call, ticket) = (parked.call.to_string(), parked.ticket.to_string());
            let adopted = self.engine.as_mut().is_some_and(|engine| {
                let adopted = engine
                    .call("__exact_adopt", [&call, &ticket, ""])
                    .is_ok_and(|r| r == "adopted");
                // Keep the submitted request until retirement settles it, even if adoption exhausted the VM.
                adopted || engine.out_of_memory()
            });
            if adopted {
                self.work.kept.insert(parked.ticket);
            }
            kept.push(adopted.then_some(parked.ticket));
            forget.push(parked.call);
        }
        // The oldest call set aside under a key is the one whose request a
        // refused commit put back: the first restored, any later forgotten.
        let mut restored = HashMap::new();
        for (key, parked) in std::mem::take(&mut self.work.calls) {
            // Back in flight: its plain request, or its own continuation.
            let back = match self.work.flight.get(&key) {
                Some(None) => true,
                Some(Some(call)) => *call == parked.call,
                None => false,
            };
            let oldest = *restored.entry(key.clone()).or_insert(parked.call);
            if refused && back && oldest == parked.call {
                let (replacing, others) = (std::mem::take(&mut self.parked).into_iter())
                    .partition::<Vec<_>, _>(|(k, p)| *k == key && p.call != parked.call);
                self.parked = others;
                forget.extend(replacing.into_iter().map(|(_, p)| p.call));
                self.parked.push((key, parked));
            } else {
                forget.push(parked.call);
            }
        }
        forget.sort_unstable();
        forget.dedup();
        self.forget_calls(forget);
        kept
    }

    /// The reports the module made since the last take (LLP 1175 D3): each
    /// fetch's ticket is the token its reply comes back under, delivered in a
    /// module turn as a kept request's is.
    pub fn take_reports(&mut self) -> Vec<exact_runner::Report> {
        let reports = std::mem::take(&mut self.host.reports);
        (reports.into_iter())
            .map(|(token, mut request, by)| {
                self.work.keep_ticket(token);
                request.fetch = Some(token);
                request.module = Some(self.identity.instance());
                exact_runner::Report { token, request, by }
            })
            .collect()
    }

    /// Deliver the kept request `token`'s reply in a module turn.
    pub(crate) fn module_landed_now(
        &mut self,
        store: &mut Store,
        token: u64,
        outcome: Outcome,
    ) -> Result<(), DataError> {
        self.host.bodies.landed(token);
        if !self.work.kept.remove(&token) {
            return Err(DataError::Unavailable(
                "module work belongs to a retired runtime".into(),
            ));
        }
        let Some(engine) = self.engine.as_mut() else {
            return Err(DataError::Unavailable(
                "exact-js: the engine is not loaded".into(),
            ));
        };
        let wire = wire::FetchWire::new(outcome);
        self.host.store = Some(store as *mut Store);
        self.host.between_answers = false;
        let ran = engine
            .call("__exact_turn", ["module", "", ""])
            .and_then(|_| wire.fulfill(engine, &mut self.host, token))
            .and_then(|_| engine.drain());
        // What let-go answers had waiting for their own turns runs now, with
        // no store, as a let-go chain does; the next turn is no module turn.
        self.host.store = None;
        self.host.between_answers = true;
        let _ = engine
            .call("__exact_module_discarded", ["", "", ""])
            .and_then(|_| engine.drain());
        self.host.between_answers = false;
        let _ = engine.call("__exact_turn", ["", "", ""]);
        self.refresh_background();
        let unfinished = self.host.secrets.retire_fetch(token);
        ran.map_err(|e| DataError::Unavailable(format!("module work threw: {e}")))?;
        if unfinished {
            return Err(DataError::Unavailable(
                "a protected kept reply cannot await further host work".into(),
            ));
        }
        Ok(())
    }
}
