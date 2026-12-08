//! What the agent sees in flight: the requests out by target and ticket
//! (`state.pending`), what `settle` waits on, what the server holds
//! (`clock held`) and the open streams (`state.streams`).

use super::*;

impl PendingReq {
    /// A pending request with all transport, stream and retry fields cleared.
    pub(super) fn new(
        ticket: u64,
        target: Target,
        source: String,
        args: Vec<Value>,
        origin: u64,
        launch: bool,
    ) -> Self {
        PendingReq {
            completion: None,
            module: None,
            inspection_generation: 0,
            refusal: None,
            refused: false,
            ticket,
            target,
            source,
            args,
            asked_args: None,
            continuation: None,
            fetch: None,
            call: None,
            keepable: None,
            stream: None,
            stream_url: None,
            upload: false,
            sent: false,
            grant: None,
            ask_again: Default::default(),
            module_again: None,
            effects: false,
            replay_unsafe: false,
            origin,
            write: None,
            held: false,
            long_poll: false,
            replied: false,
            fixture_opened: false,
            stream_meta: None,
            reask_at: None,
            kept: None,
            launch,
            reasks: 0,
            stand_in: false,
        }
    }

    /// The arguments its source was last asked at, which it answers at.
    pub(super) fn source_args(&self) -> &[Value] {
        self.asked_args.as_deref().unwrap_or(&self.args)
    }

    /// The request as its source knows it.
    pub(super) fn source_flight(&self) -> InFlight<'_> {
        InFlight {
            target: self.target,
            source: &self.source,
            args: self.source_args(),
            fetch: self.fetch,
            continuation: self.continuation,
        }
    }

    /// An upload the host has not refused at admission, through its reply's
    /// turns. It holds the app open as a request with effects does, but one
    /// let go is aborted, never kept (LLP 1133.008.000 D8).
    fn admitted_upload(&self) -> bool {
        self.upload && self.refusal.is_none() && !self.refused
    }

    /// Stripped stand-in kept across early POST delivery while settlement
    /// still owes a scripted source refresh for `self.target`.
    pub(super) fn superseded_stand_in(&self, ticket: u64) -> Self {
        debug_assert!(self.stream.is_none() && !self.upload);
        Self {
            completion: None,
            module: None,
            inspection_generation: self.inspection_generation,
            refusal: None,
            refused: false,
            ticket,
            target: self.target,
            source: self.source.clone(),
            args: self.args.clone(),
            asked_args: None,
            continuation: None,
            fetch: None,
            call: None,
            keepable: None,
            stream: None,
            stream_url: None,
            upload: false,
            sent: false,
            grant: None,
            ask_again: Default::default(),
            module_again: None,
            effects: false,
            replay_unsafe: false,
            origin: self.origin,
            write: None,
            held: false,
            long_poll: false,
            replied: false,
            fixture_opened: false,
            stream_meta: None,
            reask_at: None,
            kept: None,
            launch: false,
            reasks: 0,
            stand_in: true,
        }
    }
}

impl<D: DataSource> Runner<D> {
    /// Whether resource `i` has a stream open that has committed a value: it is not
    /// pending, but a newer answer must still let its ticket go.
    pub(super) fn streaming(&self, i: usize) -> bool {
        self.pending
            .iter()
            .any(|p| p.target == Target::Resource(i) && !p.in_flight())
    }

    /// The flags `current(x)` reads (LLP 1161.001 D1), from the shown
    /// answers and the arguments of the last settlement.
    pub(super) fn sync_current_flags(&mut self) {
        let now = self.settled.as_ref().map(|s| &s.resource_args);
        for i in 0..self.resources.len() {
            let args = now.and_then(|a| a.get(i)).map_or(&[][..], Vec::as_slice);
            self.resources[i].current = self.is_current(i, self.resources[i].state.as_ref(), args);
        }
        // A family is current when every member it lists is.
        for i in 0..self.resources.len() {
            if self.is_family(i) {
                let members: Vec<usize> = (0..self.resources.len())
                    .filter(|&m| self.member(m).is_some_and(|x| x.family == i && !x.gone))
                    .collect();
                let all = members.iter().all(|&m| self.resources[m].current);
                self.resources[i].current = self.list_current(i, &members, all);
            }
        }
    }

    /// Whether `state` answers resource `i`'s arguments `now`: an answer, not
    /// its placeholder, asked with the call arguments it has now. `with`
    /// values are context, not identity (LLP 1027.005 D1), so they are not
    /// compared.
    pub(super) fn is_current(
        &self,
        i: usize,
        state: Option<&ResourceState>,
        now: &[Value],
    ) -> bool {
        if let Some(current) = self.geometry_current(i, state, now) {
            return current;
        }
        let Some(s) = state else { return false };
        if s.placeholder || s.slept {
            return false;
        }
        // The row's count, not each list's: a kept seed's list holds only
        // the identifying arguments (LLP 1027.005 D6).
        let n = self.identity_len(i);
        let asked = s.answered_args().get(..n);
        asked.is_some_and(|asked| now.get(..n) == Some(asked))
    }

    /// The pending flags `pending(x)` reads, from the tickets in flight and
    /// what waits for its source.
    pub(super) fn sync_pending_flags(&mut self) {
        for row in &mut self.resources {
            row.pending = false;
        }
        self.pending_mut = vec![false; self.mutation_rows()];
        // A stream is pending until its first value commits (LLP 1016.000 D1).
        for p in self.pending.iter().filter(|p| p.in_flight()) {
            match p.target {
                Target::Resource(i) => self.resources[i].pending = true,
                Target::Mutation(m) | Target::Sent(m, _) => self.pending_mut[m] = true,
            }
        }
        // A queue's waiting send is pending too (LLP 1092 D4).
        for m in 0..self.pending_mut.len() {
            self.pending_mut[m] |= self.queues.waits(m);
        }
        // A placeholder shown until the source can answer is pending too,
        // and so is a send waiting for it.
        for row in &mut self.resources {
            row.pending |= row.awaiting;
        }
        for m in self.unsent.iter().filter_map(|u| u.0.mutation()) {
            self.pending_mut[m] = true;
        }
        self.pending_families();
        self.sync_current_flags();
    }

    /// A target's resource or mutation name.
    pub(super) fn target_name(&self, t: Target) -> String {
        match t {
            // A child's resource by the name its component declares
            // (LLP 1035.005.004 D8).
            Target::Resource(i) if self.owned_row(i).is_some() => {
                crate::agent::declared_name(self.plan.str(self.resource_row(i).name)).to_string()
            }
            Target::Resource(i) => self.plan.str(self.resource_row(i).name).to_string(),
            Target::Mutation(m) | Target::Sent(m, _) => self.mutation_name(m).to_string(),
        }
    }

    /// Drop the requests in flight for `target`: their replies are dropped too
    /// (a `POST` already sent is not unsent — LLP 1016 D5).
    pub(super) fn forget(&mut self, target: Target) {
        self.forget_ticket(target);
        if let Target::Mutation(_) = target {
            self.unsent.retain(|u| u.0 != target);
        }
        self.sync_pending_flags();
    }

    /// Let go of `target`'s requests in flight, keeping a send that waits
    /// for the source; `false` keeps a child (LLP 1133.007 D13).
    pub(super) fn forget_ticket(&mut self, target: Target) -> bool {
        if self.holds_child(target) {
            return false;
        }
        while let Some(pos) = self.pending.iter().position(|p| p.target == target) {
            let p = self.pending.remove(pos);
            self.note_retired(&p);
            let t = p.ticket;
            self.cancel_stream_fixture(t);
            self.note_let_go(t, target);
            self.let_go_request(p);
            self.forgot = true;
            self.log(super::lines::forgot(t, &self.target_name(target)));
        }
        true
    }

    /// Monotonic counter of request tickets allocated by this runner.
    pub fn next_ticket(&self) -> u64 {
        self.next_ticket
    }

    /// Whether queued commands or a ready pending fragment can change element focus.
    pub fn has_focus_command(&self) -> bool {
        self.commands.iter().any(crate::Command::affects_focus) || self.fragment_ready()
    }

    /// Every request in flight: the resource's or mutation's name and its ticket.
    pub fn pending(&self) -> Vec<(String, u64)> {
        let mut out: Vec<(String, u64)> = self
            .pending
            .iter()
            .filter(|p| {
                !self.is_superseded(p.ticket)
                    && !self.device_holds.iter().any(|h| h.ticket == p.ticket)
            })
            .map(|p| (self.target_name(p.target), p.ticket))
            .collect();
        out.extend(
            self.background_ticket()
                .map(|t| (super::background::NAME.to_string(), t)),
        );
        out.extend(self.tool_tickets());
        out.extend(self.module_work_tickets());
        out.extend(self.mapper_turn_tickets());
        out
    }

    /// Work an answer started that the app must finish before it is
    /// suspended or ends: a request with effects in flight, an answer's, a
    /// kept one or a handler's (LLP 1146 D2), an upload the host admitted
    /// (LLP 1133.008.000 D8), an unfinished `queue` mutation (LLP 1092 D2),
    /// or the module's storage still landing (LLP 1097 D10). A host keeps
    /// the app running while there is (an iOS background task, a quit held),
    /// so replies, queued turns and what they write are persisted.
    pub fn must_finish(&self) -> bool {
        !self.poisoned
            && (self.effects_in_flight()
                || self.pending.iter().any(PendingReq::admitted_upload)
                || self.has_unfinished_queues()
                || self.background_operations() > 0)
    }

    /// Whether a request with effects the host has not refused is in flight
    /// (`PendingReq::admitted_effects`).
    pub fn effects_in_flight(&self) -> bool {
        self.module_work_effects()
            || self.pending.iter().any(PendingReq::admitted_effects)
            || self.tool_effects()
    }

    /// Whether any request is in flight (the agent's `settle` waits on it).
    /// An open stream counts until its first value commits (LLP 1016.000
    /// D5): after that it is open, not in flight, or `settle` never ends.
    /// A request held for the agent (LLP 1069.007 D3) is not I/O either: no
    /// clock waits on it, nor on one the server holds (LLP 1016.000 D9,
    /// [`Runner::held_requests`]), nor an answer's wait for its own timer
    /// (`data_timers.rs`). The module's background round is (LLP 1097 D9).
    pub fn has_pending(&self) -> bool {
        self.background_ticket().is_some()
            || (self.tool_tickets().iter())
                .any(|(_, t)| !self.data_timer_held(*t) && !self.is_held_fetch(*t))
            || (self.module_work_tickets().iter())
                .any(|(_, t)| !self.data_timer_held(*t) && !self.is_held_fetch(*t))
            || !self.mapper_turn_tickets().is_empty()
            // A child's outcomes its work owes on the agent's clock (LLP 1133.007 §7).
            || self.work_owed()
            || self.pending.iter().any(|p| {
                p.waited()
                    && !self.is_superseded(p.ticket)
                    && !self.held_for_agent(p)
                    && !self.data_timer_held(p.ticket)
                    && !self.is_held_fetch(p.ticket)
            })
    }

    /// Whether a superseded request with effects still keeps transport
    /// ownership until settlement decides whether its source keeps it as
    /// module work (`Self::holds` stays true while `Self::has_pending` excludes it).
    fn has_superseded_effects(&self) -> bool {
        !self.poisoned
            && self
                .pending
                .iter()
                .any(|p| self.is_superseded(p.ticket) && p.admitted_effects())
    }

    /// Whether in-flight requests hold a module replacement back:
    /// [`Self::has_pending`], plus any superseded request with effects whose
    /// transport is still owned while settlement decides its disposition.
    pub fn has_replacement_pending(&self) -> bool {
        self.has_pending() || self.has_superseded_effects()
    }

    /// Whether a module replacement waits: for a request in flight
    /// ([`Self::has_replacement_pending`]), a send made before its source or
    /// its module could answer, a `queue` mutation's send waiting for its turn
    /// with no request of that queue in flight, or a statement waiting for its
    /// module ([`Self::hold_modules`]). They hold the replacement back and
    /// are not carried across it: a waiting send is the runner's that
    /// accepted it (its mutation row, its optimistic write, its cause), and
    /// the wait ends at activation, soon after first pixel. `let_go` drops
    /// them as it drops requests in flight, and the new runner says what was
    /// let go (`Carried::forgot_waiting`). A host whose activation failed
    /// asks [`Self::has_replacement_pending`] instead: its waiting sends would
    /// hold for the rest of the session.
    pub fn holds_replacement(&self) -> bool {
        self.has_replacement_pending()
            || !self.unsent.is_empty()
            || self.has_waiting_queue_heads()
            || !self.waiting_statements().is_empty()
    }

    /// Whether one-shot work is armed (LLP 1101.003 D2): an `after` timer
    /// not yet fired (a spent one is set to infinity), a mutation's `then`,
    /// or a queued mutation's next send. A repeating timer is not: an
    /// `every` spinner never ends, so it cannot hold a run open.
    pub fn one_shot_armed(&self) -> bool {
        self.timers
            .iter()
            .enumerate()
            .any(|(i, t)| self.timer_row(i).once && t.next_ms.is_finite())
            || self.then_due.iter().any(Option::is_some)
            || self.queues.next_due.iter().any(|due| due.is_finite())
    }

    /// Replies landed for held requests, by target, whatever they said (LLP
    /// 1016.000 D9): what `clock held` waits on to rise. A request let go
    /// (superseded, forgotten) never counts: its late reply is dropped.
    pub fn held_replies(&self) -> &[(String, u64)] {
        &self.held_replies
    }

    /// The requests the server holds (LLP 1016.000 D9): in flight, but no
    /// clock waits on them; each reply that leaves them out names them, as
    /// `state.pending` does (`held: true`).
    pub fn held_requests(&self) -> Vec<(String, u64)> {
        self.pending
            .iter()
            .filter(|p| {
                (p.in_flight() && p.held || p.replied)
                    && !self.is_superseded(p.ticket)
                    && !self.held_for_agent(p)
            })
            .map(|p| (self.target_name(p.target), p.ticket))
            .collect()
    }

    /// The results kept while their source is held (LLP 1103 D5a): pending,
    /// but no clock waits on them, nor are they a server's held requests.
    pub(crate) fn kept_requests(&self) -> Vec<(String, u64)> {
        self.pending
            .iter()
            .filter(|p| p.kept.is_some() && !self.is_superseded(p.ticket))
            .map(|p| (self.target_name(p.target), p.ticket))
            .collect()
    }

    /// A request held for the agent: a device's, or a module's (LLP 1133.002 §6).
    fn held_for_agent(&self, p: &PendingReq) -> bool {
        self.device_holds.iter().any(|h| h.ticket == p.ticket)
            || self.holds_token(p.continuation)
            || self.holds_data_request(p.ticket)
            || self.presence_holds(p.ticket)
    }

    /// The requests in flight, as `has_pending` counts them: the agent's
    /// `state.pending` (a held request is listed there under `device`).
    /// The module's background round is listed last, as `background`.
    pub fn in_flight(&self) -> Vec<(String, u64)> {
        let mut out: Vec<(String, u64)> = self
            .pending
            .iter()
            .filter(|p| {
                p.waited()
                    && !self.is_superseded(p.ticket)
                    && !self.held_for_agent(p)
                    && !self.data_timer_held(p.ticket)
                    && !self.is_held_fetch(p.ticket)
            })
            .map(|p| (self.target_name(p.target), p.ticket))
            .collect();
        // Child processes' outcomes their work owes on the agent's clock
        // (LLP 1133.007 §7), listed as `processes`.
        if self.work_owed() {
            out.push(("processes".into(), 0));
        }
        out.extend(
            self.background_ticket()
                .map(|t| (super::background::NAME.to_string(), t)),
        );
        out.extend(
            (self.tool_tickets().into_iter())
                .filter(|(_, t)| !self.data_timer_held(*t) && !self.is_held_fetch(*t)),
        );
        out.extend(
            self.module_work_tickets()
                .into_iter()
                .filter(|(_, t)| !self.data_timer_held(*t) && !self.is_held_fetch(*t)),
        );
        out.extend(self.mapper_turn_tickets());
        out
    }

    /// Whether request `ticket` is a stream that has answered: open, no
    /// longer in flight (LLP 1016.000 D5). An upload is in flight until its
    /// reply (D10).
    pub fn is_open_stream(&self, ticket: u64) -> bool {
        (self.pending.iter())
            .any(|p| p.ticket == ticket && !p.in_flight() && !self.is_superseded(p.ticket))
    }

    /// Every open stream: its resource, ticket, and counts (the agent's
    /// `state.streams`, LLP 1016.000 D5).
    pub fn streams(&self) -> Vec<(String, u64, StreamCount)> {
        self.pending
            .iter()
            .filter(|p| !self.is_superseded(p.ticket))
            .filter_map(|p| Some((self.target_name(p.target), p.ticket, p.stream?)))
            .collect()
    }

    /// The grant line that admitted stream `ticket`, when one of the app's
    /// does (`state.streams`).
    pub fn stream_grant(&self, ticket: u64) -> Option<&str> {
        let p = self
            .pending
            .iter()
            .find(|p| p.ticket == ticket && !self.is_superseded(p.ticket))?;
        p.grant.as_deref()
    }
}
