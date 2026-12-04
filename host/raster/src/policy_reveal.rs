//! Reveal-priority demotion, session delivery snapshots, and sequence-checked
//! presenter waits (LLP 1145 D6).
use super::*;

impl Gate {
    /// Whether any unpaused, open session with a free delivery cell has a
    /// queued decode with live reveal interest ready to run.
    pub fn has_reveal_work(&self) -> bool {
        let state = self.inner.state.lock().unwrap();
        let delivery_cells = state.delivery_cells;
        state.sessions.values().any(|s| {
            !s.closed
                && !s.paused
                && s.cells < delivery_cells
                && s.entries.values().any(|e| {
                    matches!(e.phase, Phase::Queued { budget: false }) && has_reveal_interest(s, e)
                })
        })
    }
}

impl RasterSession {
    /// Register or promote a reveal-priority request (LLP 1145 D6). Uses the
    /// session's [`REVEAL_PENDING_JOBS`] reserve apart from ordinary demand.
    pub fn request_reveal(&self, demand: Demand) -> Result<RequestId, Refusal> {
        self.subscribe(demand, false, true, true)
    }
    /// Register a request with explicit reveal flag (`true` uses the reveal
    /// reserve and priority; `false` is identical to [`Self::request`]).
    pub fn request_with_reveal(&self, demand: Demand, reveal: bool) -> Result<RequestId, Refusal> {
        self.subscribe(demand, false, true, reveal)
    }
    /// Detach reveal interest from one request without cancelling its view's
    /// subscription. Returns any requests ejected back to ordinary admission
    /// because ordinary pending capacity was full when a queued reveal entry
    /// lost its last reveal interest.
    pub fn detach_reveal(&self, request: RequestId) -> Vec<RequestId> {
        let mut ejected = Vec::new();
        let mut changed = false;
        let mut state = self.owner.gate.inner.state.lock().unwrap();
        if let Some(session) = state.sessions.get_mut(&self.id()) {
            if let Some(binding) = session.requests.get_mut(&request) {
                if binding.reveal {
                    binding.reveal = false;
                    let key = binding.demand.key;
                    changed = true;
                    demote_if_needed(session, key, &mut ejected);
                }
            }
        }
        drop(state);
        if changed {
            self.owner.session_wake.notify_all();
            self.owner.gate.inner.wake.notify();
        }
        ejected
    }
    /// Detach reveal interest from every request in this session (when a
    /// reveal finishes, times out, scrolls, or pauses). Queued reveal entries
    /// take an ordinary slot if free, or are ejected back to ordinary admission
    /// (with their request IDs returned and reporting `QueueFull` on `status`).
    pub fn detach_all_reveals(&self) -> Vec<RequestId> {
        let mut ejected = Vec::new();
        let mut changed = false;
        let mut state = self.owner.gate.inner.state.lock().unwrap();
        if let Some(session) = state.sessions.get_mut(&self.id()) {
            let mut keys = BTreeSet::new();
            for binding in session.requests.values_mut() {
                if binding.reveal {
                    binding.reveal = false;
                    changed = true;
                    keys.insert(binding.demand.key);
                }
            }
            for key in keys {
                demote_if_needed(session, key, &mut ejected);
            }
        }
        drop(state);
        if changed {
            self.owner.session_wake.notify_all();
            self.owner.gate.inner.wake.notify();
        }
        ejected
    }
    /// Take the next ready result whose delivery cell is still occupied,
    /// freeing its delivery cell immediately and pinning a lease for one of
    /// its subscribers. Returns `None` once no delivery cell is ready.
    pub fn take_next_delivery(&self) -> Option<(RequestId, ViewKey, RasterLease)> {
        let mut state = self.owner.gate.inner.state.lock().unwrap();
        let session = state.sessions.get_mut(&self.id())?;
        let key = session
            .entries
            .iter()
            .find(|(_, e)| {
                !e.requests.is_empty() && matches!(e.phase, Phase::Ready { delivery: true, .. })
            })
            .map(|(k, _)| *k)?;
        let entry = session.entries.get_mut(&key)?;
        let req = *entry.requests.iter().next()?;
        let view = session.requests.get(&req)?.demand.view;
        let Phase::Ready { image, delivery } = &mut entry.phase else {
            return None;
        };
        if *delivery {
            *delivery = false;
            session.cells -= 1;
        }
        let lease = RasterLease::new(image.clone());
        entry.touched = identity();
        if entry.retain == Retain::Lent {
            entry.retain = Retain::Held;
        }
        drop(state);
        self.owner.gate.inner.wake.notify();
        Some((req, view, lease))
    }
    /// Monotonic sequence bumped whenever a session's ready results, failures,
    /// budget waits, cancellations, or host-notified barrier changes occur.
    pub fn session_sequence(&self) -> u64 {
        self.owner.session_wake.sequence()
    }
    /// Wake a presenter blocked in [`Self::wait_session_since`] (for example,
    /// when a host header read finishes, fails, or rejects a reveal picture).
    pub fn notify_session(&self) {
        self.owner.session_wake.notify_all();
    }
    /// Sequence-checked monotonic timed wait for any session change since
    /// `observed`. Takes no decode permit and runs no run loop.
    pub fn wait_session_since(&self, observed: u64, timeout: Duration) -> u64 {
        self.owner
            .session_wake
            .wait_since_mod(observed, u64::MAX, timeout)
    }
    /// Same as [`Self::wait_session_since`], comparing the low 48 bits of the
    /// sequence counter (for compact C ABI packing).
    pub fn wait_session_since_mod48(&self, observed_low48: u64, timeout: Duration) -> u64 {
        self.owner
            .session_wake
            .wait_since_mod(observed_low48, 0xFFFF_FFFF_FFFF, timeout)
    }
}

pub(super) fn has_reveal_interest(s: &SessionState, e: &Entry) -> bool {
    e.requests
        .iter()
        .any(|r| s.requests.get(r).is_some_and(|b| b.reveal))
}

pub(super) fn demote_if_needed(s: &mut SessionState, key: RasterKey, ejected: &mut Vec<RequestId>) {
    let Some(entry) = s.entries.get(&key) else {
        return;
    };
    if entry.class != AdmissionClass::Reveal || !matches!(entry.phase, Phase::Queued { .. }) {
        return;
    }
    if has_reveal_interest(s, entry) {
        return;
    }
    if s.pending_in(AdmissionClass::Ordinary) < PENDING_JOBS {
        s.entries.get_mut(&key).unwrap().class = AdmissionClass::Ordinary;
        return;
    }
    let entry = s.entries.remove(&key).unwrap();
    for req in entry.requests {
        if let Some(binding) = s.requests.remove(&req) {
            s.views.remove(&binding.demand.view);
            s.requeued.insert(req, binding.demand.view);
            ejected.push(req);
        }
    }
}
