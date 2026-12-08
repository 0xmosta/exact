//! Runtime resource rows; the compiled plan contains declarations only.
use super::*;
use crate::failure::Failure;
use crate::held::Held;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AskAgain {
    pub(super) context: bool,
    pub(super) refresh: bool,
    /// An announcement or a package's report asked for it: the ask has no
    /// lineage (LLP 1123 D6).
    pub(super) untraced: bool,
}

/// How a replacement ask treats an equal ticket in flight and the HTTP cache.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Enqueue {
    /// Ordinary ask: keeps an equal ticket when arguments move; uses the cache.
    Ordinary,
    /// Marked waiting member on a source change with no independent
    /// invalidation: keeps an equal ticket and its refresh mark; bypasses the
    /// cache if the request changed.
    Waiting,
    /// Forced ask: joins nothing (LLP 1162 D2) and bypasses the cache.
    Forced,
}

/// `ty`'s zero (LLP 1054.000.002 D1): `0`, `""`, `false`, `()`, `none`, `[]`,
/// and a record's fields' zeros in order — the compiler's
/// `contract_types::placeholder::zero`, over the plan's tables.
pub(crate) fn zero(plan: &exact_plan::Plan, ty: exact_plan::TypesId) -> Option<Value> {
    let row = plan.types.get(ty.0 as usize)?;
    Some(match row.kind {
        exact_plan::TypeKind::Number => Value::Number(0.0),
        exact_plan::TypeKind::String => Value::str(
            row.fields
                .iter()
                .next()
                .map_or("", |f| plan.str(plan.field(f).name)),
        ),
        exact_plan::TypeKind::Bool => Value::Bool(false),
        exact_plan::TypeKind::Unit => Value::Unit,
        exact_plan::TypeKind::Option => Value::NONE,
        exact_plan::TypeKind::List => Value::list(Vec::new()),
        exact_plan::TypeKind::Record => Value::record(
            plan.fields
                .get(row.fields.start as usize..(row.fields.start + row.fields.len) as usize)?
                .iter()
                .map(|f| zero(plan, f.ty))
                .collect::<Option<Vec<_>>>()?,
        ),
    })
}

#[derive(Clone, Default)]
pub(crate) struct ResourceRow {
    pub(super) state: Option<ResourceState>,
    pub(super) value: Option<crate::held::Held>,
    /// Failed arguments suppress another ask until they change or refresh.
    pub(super) failed_args: Option<Vec<Value>>,
    pub(super) failed_why: Option<crate::failure::Failure>,
    /// Hold this reply through settlement and the render that updates its owner's props.
    pub(super) landing_read: bool,
    pub(super) pending: bool,
    pub(super) current: bool,
    pub(super) overlay: Option<writes::OverlayCache>,
    /// Store dependence determines what the bake may keep.
    pub(super) store_reader: bool,
    /// Once randomness was drawn, even by a refused call, bake cannot keep an answer.
    pub(super) entropy_reader: bool,
    /// Once the ambient clock was read, bake/carry cannot freeze the answer and
    /// `set_time` re-asks it (LLP 1195.000 D2.2).
    pub(super) clock_reader: bool,
    /// Its ask called native code in this run (`native.call`, or a request
    /// to `exact-native:`), so an app whose grants keep no answers keeps
    /// none for it (LLP 1069.008.000 D7).
    pub(super) native_caller: bool,
    /// The host has been handed a stream for this resource in this runner.
    pub(super) streamed: bool,
    /// Granted secret names read by this resource's asks in this run.
    pub(super) secret_reads: crate::StoreReadSet,
    /// `secret_reads` is known: it was asked in this run, or a reload
    /// carried, or a rendered page says, what its last ask read.
    pub(super) reads_known: bool,
    /// Topics watched by this answer; an announcement asks this row again.
    pub(super) watching: Vec<String>,
    /// A stand-in waiting for its source to become ready.
    pub(super) stale: bool,
    /// No answer yet because the source is not ready: the resource reads pending.
    pub(super) awaiting: bool,
    /// Its kept entry, waiting for its identifying arguments (LLP 1027.005 D3).
    pub(super) waiting: Option<super::kept_wait::Waiting>,
    /// Its kept seed was admitted this launch: departing its identity
    /// consumes it (LLP 1027.005 D3).
    pub(super) kept_admitted: bool,
    pub(super) member: Option<each::Member>,
    /// An instance's request for a resource a child declares (`owned.rs`).
    pub(super) owned: Option<super::owned::OwnedRow>,
    /// While a boot from a rendered page settles, a list's answers for the
    /// elements it makes (LLP 1048.000 D6). Boxed: every commit copies each
    /// row, and only a list's row during a boot holds them.
    pub(super) page_answers: Option<Box<each::PageAnswers>>,
    pub(super) inspection: crate::perf::ResourceWork,
    /// HTTP inputs recorded only by a document renderer, for selective test revalidation.
    pub(super) render_urls: Vec<String>,
    /// Standing value or standing failure came from a `FaultFamily::Source` rule.
    pub(super) source_fault_value: bool,
    pub(super) source_fault_failure: bool,
    /// Its state was a rendered page's fault row (LLP 1103 §7): while it stands, it
    /// shows, pending, at other arguments until its source answers, failed or not.
    pub(super) fault_row: bool,
}

impl<D: DataSource> Runner<D> {
    /// Whether declared resource `name` is currently asleep behind a closed `when` gate.
    pub fn resource_is_asleep(&self, name: &str) -> bool {
        self.resource_rows()
            .position(|r| self.plan.str(r.name) == name)
            .and_then(|i| self.resources[i].state.as_ref())
            .is_some_and(|r| r.asleep)
    }

    /// The plan row declaring a resource, shared by its runtime members and instances.
    pub(super) fn resource_site(&self, i: usize) -> usize {
        match self.owned_row(i) {
            Some(owned) => owned.site,
            None => self.member(i).map_or(i, |member| member.family),
        }
    }

    /// Runtime rows include list members; declaration walks use the plan.
    pub(super) fn resource_row(&self, i: usize) -> &exact_plan::ResourcesRow {
        if let Some(member) = &self.resources[i].member {
            &member.row
        } else if let Some(owned) = &self.resources[i].owned {
            &self.plan.resources[owned.site]
        } else {
            &self.plan.resources[i]
        }
    }

    pub(super) fn resource_rows(&self) -> impl Iterator<Item = &exact_plan::ResourcesRow> {
        (0..self.resources.len()).map(|i| self.resource_row(i))
    }

    /// The plan's `i`th resource answer, without writes laid over it.
    pub fn resource_at(&self, i: usize) -> Option<&Value> {
        if i >= self.plan.resources.len() {
            return None;
        }
        self.resources
            .get(i)?
            .state
            .as_ref()
            .map(|r| r.value.get(&self.plan))
    }

    /// How many of resource `i`'s arguments identify its answer: the call's
    /// own, before its `with` context (LLP 1027.005 D1, D6).
    pub(super) fn identity_len(&self, i: usize) -> usize {
        let row = self.resource_row(i);
        row.args.len as usize - usize::from(row.context)
    }

    /// Secret names whose changes ask resource `i` again (LLP 1146 / 1069.005).
    /// A plan-marked or page-checkpoint reader whose names this run has not
    /// recorded yet counts as reading every name (`StoreReadSet::All`).
    pub(super) fn effective_secret_reads(&self, i: usize) -> &crate::StoreReadSet {
        let row = &self.resources[i];
        if row.store_reader && !row.reads_known {
            &crate::StoreReadSet::All
        } else {
            &row.secret_reads
        }
    }

    /// Whether any secret resource `i` reads changed after `since_rev`.
    pub(super) fn store_stale(&self, i: usize, since_rev: u64) -> bool {
        self.store.stale(self.effective_secret_reads(i), since_rev)
    }

    /// Whether any secret change could ask resource `i` again.
    pub(super) fn asks_on_store_change(&self, i: usize) -> bool {
        !matches!(self.effective_secret_reads(i), crate::StoreReadSet::None)
    }

    /// Whether settlement detected an invalidation of waiting member `i`
    /// beyond its family's source change. On any such invalidation, its
    /// replacement ask is forced as on `origin/main` rather than keeping the
    /// pre-invalidation ticket.
    pub(super) fn waiting_invalidated(
        &self,
        i: usize,
        row: &exact_plan::ResourcesRow,
        secrets_unseen: bool,
    ) -> bool {
        exact_plan::runner_owned_source(self.plan.str(row.source))
            || self.resources[i].state.as_ref().is_none_or(|s| {
                (self.store_stale(i, s.store_revision) && !self.asks_again_after_reply(i))
                    || (s.value.is_compiled() && secrets_unseen)
            })
    }

    /// Push both elapsed `clock_ms` and launch `epoch_at_zero` onto the store
    /// before calling into a data source (LLP 1195.000 D2.1).
    pub(super) fn sync_store_clock(&mut self) {
        self.store.set_clock_ms(self.now_ms);
        self.store.set_epoch_at_zero(self.time.epoch_at_zero);
    }

    /// Run one call into the data source with the store's clock and `call` set,
    /// clearing `call` after it.
    pub(super) fn with_source_store<T>(
        &mut self,
        call: Option<u64>,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        debug_assert_eq!(self.store.call(), None);
        self.sync_store_clock();
        self.store.set_call(call);
        let out = run(self);
        self.store.set_call(None);
        out
    }

    /// Ask for `target` as a new call, whose id the request it answers with
    /// carries to its ticket.
    pub(super) fn answer_call(
        &mut self,
        target: Target,
        source: &str,
        args: &[Value],
    ) -> Result<Answer, DataError> {
        let call = self.next_call;
        self.next_call = call.checked_add(1).expect("call id counter exhausted");
        let site = match target {
            Target::Resource(i) => Some(self.resource_site(i)),
            Target::Mutation(_) | Target::Sent(_, _) => None,
        };
        let mut answer = self.with_source_store(Some(call), |r| {
            r.store.set_resource_site(site);
            let out = r
                .data
                .answer_for_site(target, site, &mut r.store, source, args);
            r.store.set_resource_site(None);
            out
        })?;
        if let Answer::Later(request) = &mut answer {
            request.call = crate::CallId(Some(call));
        }
        Ok(answer)
    }

    pub(super) fn keepable(target: Target, request: &Request) -> bool {
        matches!(target, Target::Resource(_))
            && request.continuation.is_none()
            && request.storage.is_none()
            && request.surface.is_none()
    }

    /// Effective `(clock, entropy)` taint for resource `i`, combining its own
    /// runtime flags with its owning module's sticky ambient taint (LLP 1195.000 D2.5).
    /// A source the runner answers never reaches a module, so no module's taint is its.
    pub(super) fn resource_ambient_taint(&self, i: usize) -> (bool, bool) {
        let row = &self.resources[i];
        let source = self.plan.str(self.resource_row(i).source);
        if exact_plan::runner_owned_source(source) || crate::native_geometry::is_geometry(source) {
            return (row.clock_reader, row.entropy_reader);
        }
        let (mod_clock, mod_entropy) = self.data.ambient_taint(source);
        (
            row.clock_reader || mod_clock,
            row.entropy_reader || mod_entropy,
        )
    }

    /// Per-declared-site `(clock, entropy)` taint, aggregating every runtime
    /// instance (`each` members and `owned` rows) onto its declared site.
    pub(super) fn site_ambient_taint(&self) -> Vec<(bool, bool)> {
        let mut sites = vec![(false, false); self.plan.resources.len()];
        for i in 0..self.resources.len() {
            let (clock, entropy) = self.resource_ambient_taint(i);
            if let Some(slot) = sites.get_mut(self.resource_site(i)) {
                slot.0 |= clock;
                slot.1 |= entropy;
            }
        }
        sites
    }

    /// Validate bake-time decisions against the final per-site taint mask.
    pub fn check_bake(&mut self, tainted: &[bool]) -> Result<(), RunnerError> {
        self.data
            .check_bake(tainted)
            .map_err(|(resource, error)| RunnerError::Data { resource, error })
    }

    /// What an ask of resource `i` read, from the store's counts before it:
    /// any read makes it the device's, only secret reads enter `secret_reads`,
    /// and an ambient clock read sets `clock_reader` (LLP 1195.000 D2.2).
    /// Returns the secret names read during this ask.
    pub(super) fn note_reads(
        &mut self,
        i: usize,
        before: (usize, usize, usize, usize),
    ) -> crate::StoreReadSet {
        let (reads, draws, clocks, natives) = self.store.observations();
        let secrets = self.store.take_secret_reads();
        let reads = reads - before.0;
        let draws = draws - before.1;
        let clocks = clocks - before.2;
        let first_clock = clocks > 0 && !self.resources[i].clock_reader;
        let row = &mut self.resources[i];
        row.store_reader |= reads > 0;
        row.entropy_reader |= draws > 0;
        row.clock_reader |= clocks > 0;
        row.native_caller |= natives > before.3;
        row.secret_reads.merge(&secrets);
        row.reads_known = true;
        if let crate::StoreReadSet::Names(names) = &row.secret_reads {
            debug_assert!(names.len() <= self.store.granted().len());
        }
        if first_clock {
            let source = self.plan.str(self.resource_row(i).source);
            if !exact_plan::runner_owned_source(source) {
                let name = self.plan.str(self.resource_row(i).name).to_string();
                let warning = format!(
                    "warning [ambient-clock] resource `{name}` read the ambient clock; its answer is excluded from bake and will not auto-refresh on elapsed time (use exactTime or every(...) for reactive time)"
                );
                self.log(warning.clone());
                if !self.bake_warnings.contains(&warning) {
                    self.bake_warnings.push(warning);
                }
            }
        }
        secrets
    }

    /// What resource `i`'s answer from a rendered page read, which the render
    /// knew: secret names are not carried in `Checkpoint`, so a page reader
    /// stays conservative (`reads_known = false`) until this run asks it.
    pub(super) fn seed_reads(&mut self, i: usize, contents: bool) {
        let row = &mut self.resources[i];
        row.store_reader |= contents;
        row.secret_reads = crate::StoreReadSet::None;
        row.reads_known = !contents;
    }

    /// The names the store holds a value for — never the values (LLP 1018
    /// D5: a token is not the agent's to see).
    /// A presence name is listed with its occupancy, `token: locked,
    /// user-presence`, `pending`, `plain` or `absent` (LLP 1133.010 §7).
    pub fn store_names(&self) -> Vec<String> {
        let presence = self.presence_list();
        let mut names: Vec<String> = (self.store.names().into_iter())
            .filter(|n| {
                !n.starts_with(Store::PRESENCE)
                    && !n.starts_with(Store::UNAVAILABLE)
                    && !presence.iter().any(|(p, _)| p == n)
            })
            .map(str::to_string)
            .collect();
        names.extend(
            presence
                .into_iter()
                .map(|(name, said)| format!("{name}: {said}")),
        );
        names.sort();
        names
    }

    /// The store, for a test that reads what an action kept.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Whether resource `name` observed device state (secrets, filesystem,
    /// or SQLite). Bake marks its compiled value as a placeholder, refreshed
    /// when the data source becomes ready (LLP 1018 D4 / LLP 1027 D4).
    pub fn resource_reads_store(&self, name: &str) -> bool {
        self.resource_rows()
            .position(|r| self.plan.str(r.name) == name)
            .is_some_and(|i| self.resources[i].store_reader)
    }

    /// Whether resource `name` drew randomness directly or via module-sticky
    /// `Math.random()` taint (LLP 1069.005 D2, LLP 1195.000 D2.5).
    pub fn resource_draws_entropy(&self, name: &str) -> bool {
        self.resource_rows()
            .position(|r| self.plan.str(r.name) == name)
            .is_some_and(|i| self.resource_ambient_taint(i).1)
    }

    /// Whether resource `name` read the ambient clock directly or via
    /// module-sticky clock taint (LLP 1195.000 D2.2, D2.5).
    pub fn resource_reads_clock(&self, name: &str) -> bool {
        self.resource_rows()
            .position(|r| self.plan.str(r.name) == name)
            .is_some_and(|i| self.resource_ambient_taint(i).0)
    }
}

impl<D: DataSource> Runner<D> {
    /// Release each compiled resource value that nothing outside the
    /// runner holds any more (`crate::held`): a live answer replaced it on
    /// screen, or a source adopted it and answers its edits another way.
    /// The plan's bytes stay; a later read decodes them again. After an
    /// update, when what the tree shows is what it last saw.
    pub(super) fn release_compiled(&mut self) {
        for i in 0..self.resources.len() {
            let row = &mut self.resources[i];
            let (Some(state), Some(read)) = (row.state.as_mut(), row.value.as_mut()) else {
                continue;
            };
            let Some(released) = state.value.released() else {
                continue;
            };
            // Every copy must go, or the value stays: the settled state and
            // what expressions read share one cell (settle_pass).
            if !crate::held::Held::same(read, &state.value) {
                continue;
            }
            state.value = released.clone();
            *read = released.clone();
            if let Some(tree) = self.tree.as_mut() {
                tree.release_resource(i, &released);
            }
        }
    }

    /// Hand each source the compiled value its resource just took, with the
    /// arguments the bake answered it for (LLP 1027 D11): the one decoded
    /// copy, shared.
    pub(super) fn adopt(&mut self, adopted: &[bool]) {
        for (i, _) in adopted.iter().enumerate().filter(|(_, a)| **a) {
            let row = self.resource_row(i);
            let (Ok(Value::List(args)), Some(state)) = (
                Value::from_bytes(self.plan.bytes(row.initial_args)),
                self.resources[i].state.as_ref(),
            ) else {
                continue;
            };
            self.data.adopt(
                self.plan.str(row.source),
                &args,
                state.value.get(&self.plan),
            );
        }
    }

    /// Resource `i`'s answer now. Outside its shape it fails the resource
    /// with `shape`, as a TypeScript source's answer does: the commit that
    /// asked stands, and the resource keeps what it showed, whose shape was
    /// checked when it was taken. A runner-owned source's answer outside its
    /// shape is the runner's own fault and refuses the commit.
    pub(super) fn shaped_answer(&self, i: usize, value: Value) -> Result<Answer, RunnerError> {
        let Err(refusal) = self.check_shape(i, &value) else {
            return Ok(Answer::Now(value));
        };
        if exact_plan::runner_owned_source(self.plan.str(self.resource_row(i).source)) {
            return Err(refusal);
        }
        Err(RunnerError::Data {
            resource: self.plan.str(self.resource_row(i).name).to_string(),
            error: crate::failure::Failure::of(&refusal).into(),
        })
    }

    pub(super) fn seed_fault(
        &mut self,
        i: usize,
        fail: Option<(Vec<Value>, Failure)>,
        value_fault: bool,
    ) {
        let r = &mut self.resources[i];
        (r.source_fault_value, r.fault_row) = (value_fault, true);
        if let Some((fa, why)) = fail {
            (r.failed_args, r.failed_why, r.source_fault_failure) = (Some(fa), Some(why), true);
        }
    }

    pub(super) fn clear_failed(&mut self, i: usize) {
        self.resources[i].failed_args = None;
        self.resources[i].source_fault_failure = false;
    }

    pub(super) fn record_failure(&mut self, i: usize, args: Vec<Value>, failure: Failure) {
        self.count_failure(i);
        self.source_alert(
            super::lines::failed_now(self.plan.str(self.resource_row(i).name), &failure.message),
            failure.is_overrun(),
        );
        self.resources[i].failed_args = Some(args);
        self.resources[i].failed_why = Some(failure);
    }

    pub(super) fn finish_settled_fault(&mut self, i: usize, clear: bool) {
        self.source_fault_ask = None;
        if clear {
            self.resources[i].source_fault_value = false;
        }
    }

    /// What resource `i` shows while pending, failed, unready or projecting.
    pub(super) fn stand_in(
        &self,
        i: usize,
        args: &[Value],
        states: &[Option<ResourceState>],
        resources: &[Option<Held>],
        keep_state: bool,
        compiled: bool,
    ) -> Option<StandIn> {
        if let Some(s) = states[i].as_ref().filter(|_| keep_state) {
            return Some((
                s.value.clone(),
                s.placeholder,
                s.args.clone(),
                s.answered_for.clone(),
            ));
        }
        let row = self.resource_row(i);
        let b = |r| Value::from_bytes(self.plan.bytes(r)).ok();
        let eq = compiled
            && !self.declines_compiled(self.plan.str(row.source))
            && row.initial.len > 0
            && b(row.initial_args) == Some(Value::list(args.to_vec()));
        let (value, placeholder) = match eq.then(|| b(row.initial)).flatten() {
            Some(v) => (Held::compiled(v, row.initial), false),
            None => (Held::new(self.placeholder(i, row, resources)?), true),
        };
        Some((value, placeholder, args.to_vec(), None))
    }
}

pub(super) type StandIn = (Held, bool, Vec<Value>, Option<Vec<Value>>);
