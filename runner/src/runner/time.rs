//! Host-owned date answers; never baked or carried.
//! @ref LLP 1027.000.000
use super::{DataError, DataSource, ResourceChange, Runner, RunnerError};
use crate::time::{Place, WallTime, SOURCE};
use exact_kernel::CommitReceipt;
use exact_plan::{TypeKind, Value};
use std::collections::VecDeque;

/// The store's name for the language the app chose (`setLocale`), beside
/// its persisted state: no state is named `#locale`, which is the locale
/// slot's name. JSON text, as a persisted string is.
pub(crate) const CHOSEN: &str = "exact.state.#locale";

/// One entry waiting in a runner's announcement queue.
pub(crate) enum Announced {
    /// A topic to refresh as it is named, never read as a module's control
    /// word: one a Rust data source announced ([`Changed::topic`]), or one a
    /// [`Self::Native`] entry named.
    Topic(String),
    /// A device topic or module control signal announced through
    /// [`super::Native::changed`]. The turn that reaches it replaces it with
    /// what it names then: topics, or the control word it is.
    Native(String),
    /// A module's control word, which a [`Self::Native`] entry named.
    Word(String),
    /// A driver-queued mid-test `answer source` refresh (#2322).
    Source(String),
}

/// The prefixes under which a module says a control word through `changed`.
/// Whatever else it announces is a topic.
const SAID: [&str; 7] = [
    super::modules::EMITTED,
    super::wakes::EXPIRED,
    super::wakes::TOLD,
    super::modules::CHOSEN,
    super::modules::HYDRATED,
    super::modules::STATED,
    super::modules::CLAIMED,
];

/// Whether a module says `text` as a control word.
fn said(text: &str) -> bool {
    SAID.iter().any(|prefix| text.starts_with(prefix))
}

// A declaration's hold applies only after the runner takes the announcements.
const EMITTED_MAX: usize = 256;

#[derive(Default)]
struct AnnouncementBatch {
    items: Vec<Announced>,
    emitted: usize,
    dropped: usize,
    /// Whether a refused turn left what it delivers at its end (module
    /// events, wakes and calls) to the next call.
    owed: bool,
}

/// Whether `item` is a module's emitted event.
fn emitted(item: &Announced) -> bool {
    matches!(item, Announced::Native(t) | Announced::Word(t) if t.starts_with(super::modules::EMITTED))
}

impl AnnouncementBatch {
    /// Queue what a module announced, by the queue's rules (LLP 1016.002 D3).
    fn push_native(&mut self, text: &str) {
        if !said(text) {
            // A topic names what to ask again, and the ask reads what the
            // device holds then: a copy that waits answers for a later one.
            let waits = |item: &Announced| matches!(item, Announced::Native(t) if t == text);
            if !self.items.iter().any(waits) {
                self.items.push(Announced::Native(text.to_owned()));
            }
            return;
        }
        // A word is told in the order it was said, so only one that repeats
        // the entry just before it adds nothing. An older copy does not stand
        // for it: `claimed`, `released`, `claimed` must end claimed.
        let last = self.items.last();
        if !matches!(last, Some(Announced::Native(t) | Announced::Word(t)) if t == text) {
            self.push_word(text);
        }
    }

    /// Queue `text`, a control word that does not repeat the entry before it.
    fn push_word(&mut self, text: &str) {
        // A disclosure is a value, each field replacing the one of its name
        // said before. One that follows its extension's own joins it, which
        // tells the runner what telling both would: nothing was said between.
        if let Some(stated) = super::modules::Disclosure::read(text) {
            if let Some(Announced::Native(last) | Announced::Word(last)) = self.items.last_mut() {
                let earlier = super::modules::Disclosure::read(last);
                if let Some(mut kept) = earlier.filter(|kept| kept.extension == stated.extension) {
                    kept.fields.extend(stated.fields);
                    *last = kept.word();
                    return;
                }
            }
        }
        // Only an emitted event is displaced. Every other word is owed to its
        // module or its person, and waits for the pump as a topic does.
        if text.starts_with(super::modules::EMITTED) {
            if self.emitted == EMITTED_MAX {
                let oldest = (self.items.iter())
                    .position(emitted)
                    .expect("the batch counts each emitted event");
                self.items.remove(oldest);
                self.join_topics(oldest);
                self.dropped = self.dropped.saturating_add(1);
            } else {
                self.emitted += 1;
            }
            debug_assert!(self.emitted <= EMITTED_MAX);
        }
        self.items.push(Announced::Native(text.to_owned()));
    }

    /// Leave each topic once in the run that removing the word at `at`
    /// joined: one commit now refreshes the topics on both its sides, and
    /// [`Changed::topic`] keeps a run free of copies only as it grows.
    fn join_topics(&mut self, at: usize) {
        let topics = |item: &&Announced| matches!(item, Announced::Topic(_));
        let start = at - self.items[..at].iter().rev().take_while(topics).count();
        let mut next = at;
        while let Some(Announced::Topic(later)) = self.items.get(next) {
            let earlier = &self.items[start..at];
            if (earlier.iter()).any(|item| matches!(item, Announced::Topic(t) if t == later)) {
                self.items.remove(next);
            } else {
                next += 1;
            }
        }
    }
}

struct ListenerState {
    queue: std::sync::Arc<std::sync::Mutex<AnnouncementBatch>>,
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
}

/// Queue and active listener state for off-thread announcements.
#[derive(Default)]
pub(crate) struct AnnouncedQueue {
    queue: std::sync::Arc<std::sync::Mutex<AnnouncementBatch>>,
    listener: Option<std::sync::Arc<ListenerState>>,
}

impl AnnouncedQueue {
    pub(crate) fn push_native(&self, topic: &str) {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.push_native(topic);
    }

    pub(crate) fn push_source(&self, source: &str) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .push(Announced::Source(source.to_owned()));
    }

    /// Whether the next call has nothing to do: no entry waits, and no
    /// refused turn left it a delivery.
    pub(crate) fn is_empty(&self) -> bool {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.items.is_empty() && !queue.owed
    }

    fn take(&self) -> AnnouncementBatch {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Leave what a refused turn did not do for the next one, and wake the
    /// host to make it. `unreached` goes back first; what was announced
    /// meanwhile is announced again behind it, under the queue's rules. What
    /// the turn delivers at its end is owed.
    fn put_back(&self, unreached: Vec<Announced>) {
        {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let newer = std::mem::take(&mut *queue);
            *queue = AnnouncementBatch {
                emitted: unreached.iter().filter(|item| emitted(item)).count(),
                dropped: newer.dropped,
                items: unreached,
                owed: true,
            };
            for (nth, item) in newer.items.into_iter().enumerate() {
                match item {
                    // Only the first can repeat what the turn left: each of
                    // the others was queued behind what was said before it.
                    Announced::Native(text) if nth > 0 && said(&text) => queue.push_word(&text),
                    Announced::Native(text) => queue.push_native(&text),
                    other => queue.items.push(other),
                }
            }
        }
        if let Some(listener) = &self.listener {
            (listener.wake)();
        }
    }

    /// Take the first driver-queued source refresh, leaving every other entry
    /// where it waits.
    pub(crate) fn take_source(&self) -> Option<String> {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let at = (queue.items.iter()).position(|item| matches!(item, Announced::Source(_)))?;
        match queue.items.remove(at) {
            Announced::Source(source) => Some(source),
            _ => None,
        }
    }
}

/// Handle a Rust [`DataSource`] uses to announce that a topic changed from any
/// thread (LLP 1016.002). Received once a host installs a wake via
/// [`DataSource::changes`]. Announcements after the runner closes or replaces
/// its listener are silent no-ops and retain neither the runner's queue nor
/// the host's wake.
#[derive(Clone, Default)]
pub struct Changed(Option<std::sync::Weak<ListenerState>>);

impl std::fmt::Debug for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Changed")
            .field(
                "live",
                &self.0.as_ref().is_some_and(|w| w.strong_count() > 0),
            )
            .finish()
    }
}

impl Changed {
    /// A handle whose announcements do nothing.
    pub fn noop() -> Self {
        Self(None)
    }

    fn live(state: &std::sync::Arc<ListenerState>) -> Self {
        Self(Some(std::sync::Arc::downgrade(state)))
    }

    /// Announce that `topic` changed, from any thread (LLP 1016.002).
    /// Resources whose last answer called [`crate::Store::observe_topic`] with
    /// `topic` are asked again on the host's next [`Runner::apply_announced`].
    /// Empty strings and announcements after the runner closes or replaces its
    /// listener are ignored.
    pub fn topic(&self, topic: &str) {
        if topic.is_empty() {
            return;
        }
        let Some(state) = self.0.as_ref().and_then(std::sync::Weak::upgrade) else {
            return;
        };
        let mut queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
        let duplicate = queue
            .items
            .iter()
            .rev()
            .take_while(|item| matches!(item, Announced::Topic(_)))
            .any(|item| matches!(item, Announced::Topic(t) if t == topic));
        if !duplicate {
            queue.items.push(Announced::Topic(topic.to_owned()));
        }
        drop(queue);
        (state.wake)();
    }
}

/// A tag `setLocale` takes: what [`crate::time::Place::validate`] takes for
/// the viewer's locale.
fn valid_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 64 && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl<D: DataSource> Runner<D> {
    /// What the host last said about the date.
    pub fn wall_time(&self) -> WallTime {
        self.time
    }

    /// The selected strings table's tag, or `""` when the plan has no tables
    /// (`exactTime().resolvedLocale`). For the document's language (which falls
    /// back to `app.json`'s `lang`, default `"en"`), use [`Self::page_lang`].
    pub fn resolved_locale(&self) -> &str {
        self.plan
            .locale
            .and_then(|slot| self.slots.get(slot.0 as usize))
            .and_then(Value::as_str)
            .filter(|name| {
                self.plan
                    .locales
                    .iter()
                    .any(|row| self.plan.str(row.name) == *name)
            })
            .or_else(|| self.plan.locales.first().map(|row| self.plan.str(row.name)))
            .unwrap_or("")
    }

    /// The page's language (LLP 1069.000 D2; LLP 1115.000 D4.6): the resolved
    /// strings table when the app has tables, else the manifest's `lang` (`"en"`
    /// when absent). Never empty.
    pub fn page_lang(&self) -> &str {
        let resolved = self.resolved_locale();
        let lang = if resolved.is_empty() {
            self.plan.manifest_lang()
        } else {
            resolved
        };
        debug_assert!(!lang.is_empty());
        lang
    }

    /// `exactPage` resources whose declared shape names a document language
    /// field that changed (`lang` or `dir`).
    fn language_page_readers(&self, lang_changed: bool, dir_changed: bool) -> Vec<usize> {
        if !lang_changed && !dir_changed {
            return Vec::new();
        }
        self.resource_rows()
            .enumerate()
            .filter_map(|(i, row)| {
                (self.plan.str(row.source) == crate::page::SOURCE
                    && ((lang_changed && self.page_shape_names(i, "lang"))
                        || (dir_changed && self.page_shape_names(i, "dir"))))
                .then_some(i)
            })
            .collect()
    }

    /// The document's CSS direction: the platform's where the host told one
    /// at launch (the Mac's process direction), else the resolved table's,
    /// compiled from CLDR likely subtags. What the author leaves unsaid lays
    /// out in it, and the host is told it beside `lang`.
    pub fn direction(&self) -> &'static str {
        if let Some(direction) = self.host_direction {
            return direction.name();
        }
        if self
            .plan
            .locales
            .iter()
            .any(|row| row.rtl && self.plan.str(row.name) == self.resolved_locale())
        {
            "rtl"
        } else {
            "ltr"
        }
    }

    /// Re-answer every `exactTime` resource in one commit. An invalid fact
    /// is journaled without changing anything.
    pub fn set_time(
        &mut self,
        epoch_at_zero: f64,
        utc_offset: f64,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let time = WallTime {
            epoch_at_zero,
            utc_offset,
        };
        if let Err(error) = time.validate() {
            self.log(format!("time refused: {error:?}"));
            return Err(error);
        }
        // A clock that drifts by less than a second is the same fact.
        if (time.epoch_at_zero - self.time.epoch_at_zero).abs() < 1000.0
            && time.utc_offset == self.time.utc_offset
        {
            return Ok(None);
        }
        self.replace_fact(
            |r| &mut r.time,
            time,
            SOURCE,
            |r, _, mut readers| {
                r.store.set_epoch_at_zero(r.time.epoch_at_zero);
                // Re-ask ambient clock readers alongside exactTime readers (LLP 1195.000 D2.2).
                for i in 0..r.resources.len() {
                    if r.resource_ambient_taint(i).0 && !readers.contains(&i) {
                        readers.push(i);
                    }
                }
                if readers.is_empty() && !r.live_times.is_empty() {
                    r.tick_live_times()
                } else {
                    r.recommit(readers, "time")
                }
            },
        )
    }

    /// What the host last said about the viewer and this launch.
    pub fn place(&self) -> &Place {
        &self.place
    }

    /// Re-answer every `exactTime` resource with the viewer's locale and
    /// zone, and write the table that locale resolves to into the plan's
    /// locale slot, in one commit; the same fact again commits nothing.
    /// The launch seed arrives with them; `None` keeps the current seed.
    pub fn set_place(
        &mut self,
        locale: &str,
        time_zone: &str,
        seed: Option<f64>,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        self.set_place_formatted(locale, time_zone, seed, None)
    }

    /// [`Runner::set_place`] with the regional format ([`Place`]'s
    /// `format_locale`, `""` for none apart from the locale); `None` keeps
    /// the one last told, as a `None` seed does.
    pub fn set_place_formatted(
        &mut self,
        locale: &str,
        time_zone: &str,
        seed: Option<f64>,
        format_locale: Option<&str>,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let place = Place {
            locale: locale.into(),
            time_zone: time_zone.into(),
            seed: seed.unwrap_or(self.place.seed),
            format_locale: format_locale
                .map_or_else(|| self.place.format_locale.clone(), str::to_owned),
        };
        if let Err(error) = place.validate() {
            self.log(format!("place refused: {error:?}"));
            return Err(error);
        }
        self.replace_fact(
            |r| &mut r.place,
            place,
            SOURCE,
            |r, _, mut readers| {
                // The locale slot is part of this fact's commit (LLP 1060 D4):
                // the table the app's choice resolves to, else the viewer's.
                let before = r
                    .plan
                    .locale
                    .map(|_| (r.page_lang().to_owned(), r.direction()));
                let written = r.write_locale();
                if !written.is_empty() {
                    if readers.is_empty() {
                        readers = r
                            .resource_rows()
                            .enumerate()
                            .filter_map(|(i, row)| (r.plan.str(row.source) == SOURCE).then_some(i))
                            .collect();
                    }
                    if let Some((before_lang, before_dir)) = before {
                        let lang_changed = r.page_lang() != before_lang;
                        let dir_changed = r.direction() != before_dir;
                        readers.extend(r.language_page_readers(lang_changed, dir_changed));
                    }
                }
                let result = if readers.is_empty() && written.is_empty() {
                    if r.live_times.is_empty() {
                        Ok(None)
                    } else {
                        r.tick_live_times()
                    }
                } else {
                    r.commit_again(readers, "place").map(Some)
                };
                if result.is_err() {
                    for (i, old) in written {
                        r.slots[i] = old;
                    }
                }
                result
            },
        )
    }

    /// The language the app chose with `setLocale`, kept across launches;
    /// `None` while it follows the host's, and for a plan that never runs
    /// `setLocale` (a choice an earlier version kept chooses nothing).
    pub fn chosen_locale(&self) -> Option<String> {
        let text = self.store.kept(CHOSEN)?;
        let tag = super::persist::decode_string(text).filter(|t| valid_tag(t))?;
        crate::uses::chooses_locale(&self.plan).then_some(tag)
    }

    /// The tag the strings table is resolved from: the app's choice, else
    /// the viewer's locale.
    pub(super) fn requested_locale(&self) -> String {
        self.chosen_locale()
            .unwrap_or_else(|| self.place.locale.clone())
    }

    /// Write the table [`Runner::requested_locale`] resolves to into the
    /// locale slot, and the format locale into the format slot: the index
    /// and old value of each slot that changed.
    fn write_locale(&mut self) -> Vec<(usize, Value)> {
        let mut changed = Vec::new();
        let Some(i) = self.plan.locale.map(|s| s.0 as usize) else {
            return changed;
        };
        let requested = self.requested_locale();
        let Some(table) = self.plan.resolve_locale(&requested) else {
            return changed;
        };
        let value = Value::str(table);
        if self.slots[i] != value {
            changed.push((i, std::mem::replace(&mut self.slots[i], value)));
        }
        if let Some(f) = self.plan.format.map(|s| s.0 as usize) {
            let value = Value::str(&self.format_locale_of(i));
            if self.slots[f] != value {
                changed.push((f, std::mem::replace(&mut self.slots[f], value)));
            }
        }
        changed
    }

    /// The format locale (LLP 1054.000.003 D6): the table in the locale slot
    /// `i`, with the hour cycle the viewer's regional format forces.
    pub(super) fn format_locale_of(&self, i: usize) -> String {
        let table = self.slots[i].as_str().unwrap_or_default();
        let place = &self.place;
        let format = if place.format_locale.is_empty() {
            &place.locale
        } else {
            &place.format_locale
        };
        exact_plan::strings::format_tag(table, format)
    }

    /// The commit's `setLocale`s from `from` on, each applied and taken
    /// out, before its settlement: the app's choice is kept in the store
    /// (so the next launch's first frame reads it), the locale slot takes
    /// the table it resolves to, every `exactTime` is asked again for
    /// `resolvedLocale`, and any `exactPage` reader whose shape names a
    /// changed `lang` or `dir` is asked again. `setLocale("")` forgets the
    /// choice. No host is told: each reads the resolved table after the
    /// commit, as after `set_place`.
    pub(super) fn take_set_locale(&mut self, from: usize) {
        // A call's work leaves it to D4a's filter, which refuses it (`calls.rs`).
        if self.cause().is_call() || !self.commands[from..].iter().any(|c| c.name == "setLocale") {
            return;
        }
        let before_lang = self.page_lang().to_owned();
        let before_dir = self.direction();
        let mut locale_written = false;
        let mut i = from;
        while i < self.commands.len() {
            if self.commands[i].name != "setLocale" {
                i += 1;
                continue;
            }
            let args = self.commands.remove(i).args;
            let Some(tag) = (match &args[..] {
                [tag] => tag.as_str().filter(|t| t.is_empty() || valid_tag(t)),
                _ => None,
            }) else {
                let mut said = String::new();
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        said.push_str(", ");
                    }
                    crate::json::untyped_json(a, &mut said);
                }
                self.log(format!(
                    "setLocale({said}) refused: a BCP 47 tag (\"de\", \"pt-BR\"), or \"\" for the host's locale"
                ));
                continue;
            };
            if tag.is_empty() {
                self.store.forget_kept(CHOSEN);
            } else {
                let mut text = String::new();
                crate::json::quote(tag, &mut text);
                self.store.keep(CHOSEN, text.into_bytes());
            }
            if !self.write_locale().is_empty() {
                locale_written = true;
            }
        }
        if locale_written {
            let lang_changed = self.page_lang() != before_lang;
            let dir_changed = self.direction() != before_dir;
            if lang_changed || dir_changed {
                let mut readers: Vec<usize> = self
                    .resource_rows()
                    .enumerate()
                    .filter_map(|(i, row)| (self.plan.str(row.source) == SOURCE).then_some(i))
                    .collect();
                readers.extend(self.language_page_readers(lang_changed, dir_changed));
                for r in readers {
                    self.force_refresh(r);
                }
            }
        }
    }

    /// Take the topics the source or its native module announces (LLP 1016.002),
    /// calling `wake` from the announcing thread; the host then calls
    /// [`Runner::apply_announced`] on its own.
    pub fn listen(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        // An abort heard off this thread wakes the host to collect it.
        self.data.abort_wake(wake.clone());
        let state = std::sync::Arc::new(ListenerState {
            queue: self.announced.queue.clone(),
            wake,
        });
        let changed = Changed::live(&state);
        let weak = std::sync::Arc::downgrade(&state);
        self.announced.listener = Some(state);
        self.data.changes(changed);
        let native = self.native_slot();
        native.on_changed(Some(std::sync::Arc::new(move |topic: &str| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let mut queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.push_native(topic);
            drop(queue);
            (state.wake)();
        })));
    }

    /// Every topic a current answer watches, once each, sorted: what a host
    /// that announces on its own behalf (a document watch, LLP 1069.010.000
    /// D1) must listen for after a commit.
    pub fn watched_topics(&self) -> Vec<String> {
        let mut topics: Vec<String> = crate::vm::Column::rows(&self.resources, |row| &row.watching)
            .iter()
            .flatten()
            .cloned()
            .collect();
        topics.sort();
        topics.dedup();
        topics
    }

    /// Whether an announcement waits for [`Runner::apply_announced`].
    pub fn has_announced(&self) -> bool {
        !self.announced.is_empty()
    }

    /// Queue a source-level refresh after a mid-test `answer source` (#2322).
    pub(crate) fn announce_source(&self, source: &str) {
        self.announced.push_source(source);
    }

    /// Drain only driver-queued source refreshes so `land_then` applies
    /// mid-test `answer source` updates without disturbing unrelated module topics.
    /// Each is taken as its turn comes, so a refusal leaves the later ones
    /// where they wait.
    pub(crate) fn apply_announced_sources(&mut self) -> (Vec<CommitReceipt>, Option<RunnerError>) {
        let mut receipts = Vec::new();
        while let Some(source) = self.announced.take_source() {
            match self.changed(ResourceChange::Source(&source)) {
                Ok(receipt) => receipts.extend(receipt),
                Err(error) => return (receipts, Some(error)),
            }
        }
        (receipts, None)
    }

    /// Ask again every resource watching a topic announced since the last
    /// call, in one commit for the topics between two of a module's events,
    /// wakes or choices. Announcements between two calls coalesce, so a fast
    /// producer costs one re-ask, and so does one change a module announces
    /// under several names its reader watches.
    ///
    /// A refused refresh ends the call. Its commit is not tried again: the
    /// topics it refreshed together wait for their next announcement. Unless
    /// the runner is poisoned, what the call had not reached and what it
    /// delivers at its end wait, in order, for the next call, and the host is
    /// woken to make it.
    pub fn apply_announced(&mut self) -> (Vec<CommitReceipt>, Option<RunnerError>) {
        // A module's reply that carried handles may have left its
        // implementation for a request no longer in flight (LLP 1133.009 D6).
        self.dispose_dropped();
        let AnnouncementBatch { items, dropped, .. } = self.announced.take();
        if dropped != 0 {
            self.log(format!(
                "module announcements: dropped {dropped} emitted events"
            ));
        }
        let mut items = VecDeque::from(items);
        let mut receipts = Vec::new();
        if let Err(error) = self.walk_announced(&mut items, &mut receipts) {
            // A poisoned runner refuses every commit: the rest is dropped, not
            // left to be refused entry by entry.
            if !self.poisoned {
                self.announced.put_back(items.into());
            }
            return (receipts, Some(error));
        }
        // Then the module events raised meanwhile (LLP 1133.004 D6).
        let (events, error) = self.deliver_module_events();
        receipts.extend(events);
        (receipts, error)
    }

    /// Handle `items` from the front. A refusal leaves in `items` what was
    /// not reached.
    fn walk_announced(
        &mut self,
        items: &mut VecDeque<Announced>,
        receipts: &mut Vec<CommitReceipt>,
    ) -> Result<(), RunnerError> {
        let mut changed = Vec::new();
        while let Some(item) = items.pop_front() {
            // A source's refresh and what a module said are handled in order,
            // after the topics announced before them.
            if matches!(item, Announced::Source(_) | Announced::Word(_)) {
                if let Err(error) = self.changed_together(&mut changed, receipts) {
                    items.push_front(item);
                    return Err(error);
                }
            }
            match item {
                Announced::Topic(topic) => {
                    if !changed.iter().any(|t| t == &topic) {
                        changed.push(topic);
                    }
                }
                Announced::Native(raw) => {
                    for topic in self.declaration_topics(vec![raw]).into_iter().rev() {
                        items.push_front(match said(&topic) {
                            true => Announced::Word(topic),
                            false => Announced::Topic(topic),
                        });
                    }
                }
                Announced::Source(source) => {
                    receipts.extend(self.changed(ResourceChange::Source(&source))?);
                }
                Announced::Word(word) => self.apply_announced_word(&word, receipts)?,
            }
        }
        self.changed_together(&mut changed, receipts)
    }

    /// Handle `topic`, which a module said under one of its control prefixes.
    fn apply_announced_word(
        &mut self,
        topic: &str,
        receipts: &mut Vec<CommitReceipt>,
    ) -> Result<(), RunnerError> {
        if let Some(event) = topic.strip_prefix(super::modules::EMITTED) {
            // An event a bound implementation emitted, said through its
            // module's `changed` (LLP 1133.004 D6): raised, not a topic.
            self.raise_emitted(event);
        } else if let Some(expired) = topic.strip_prefix(super::wakes::EXPIRED) {
            // The platform expired a wake an implementation raised.
            let (more, error) = self.expire_told_wake(expired);
            receipts.extend(more);
            if let Some(error) = error {
                return Err(error);
            }
        } else if let Some(wake) = topic.strip_prefix(super::wakes::TOLD) {
            // A wake a bound implementation raised (LLP 1133.017 D8).
            self.raise_told_wake(wake);
        } else if let Some(entry) = topic.strip_prefix(super::modules::HYDRATED) {
            // A host-reported entry hydrated into a runner-kept list before
            // follow-up wakes or choices arrive (LLP 1133.033 D12).
            self.listed_hydrate(entry);
        } else if let Some(choice) = topic.strip_prefix(super::modules::CHOSEN) {
            // A person's act on a bound implementation's own screen, on a
            // list the runner keeps (LLP 1133.033 §13).
            self.listed_choice(choice);
        } else if let Some(state) = topic.strip_prefix(super::modules::STATED) {
            // An implementation's own objects, for `state.extensions` (LLP 1133.008 D8 item 9).
            self.disclosed_told(state);
        } else if let Some(claim) = topic.strip_prefix(super::modules::CLAIMED) {
            // A foreground-service claim under the agent (LLP 1133.033 D21).
            self.foreground_service_told(claim);
        }
        Ok(())
    }

    /// Refresh the watchers of `topics`, announced together, in one commit,
    /// and empty them.
    fn changed_together(
        &mut self,
        topics: &mut Vec<String>,
        receipts: &mut Vec<CommitReceipt>,
    ) -> Result<(), RunnerError> {
        if topics.is_empty() {
            return Ok(());
        }
        let changed = self.changed(ResourceChange::Topics(topics));
        topics.clear();
        receipts.extend(changed?);
        Ok(())
    }

    /// Refresh a topic's watchers or a source's readers in one commit.
    /// A string announces a topic (LLP 1016.002 D4).
    ///
    /// @ref LLP 1016.002 D4 — a resource with a request in flight is not
    /// asked now: forgetting that request would drop its reply, and a topic
    /// that changes faster than the source answers would starve the
    /// resource. The request is marked instead; its reply lands as any
    /// reply does, and that commit asks the resource again, forced, once
    /// however many announcements came meanwhile.
    pub fn changed<'a>(
        &mut self,
        change: impl Into<ResourceChange<'a>>,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let change = change.into();
        let mut which = Vec::new();
        for i in 0..self.resources.len() {
            let watching = &self.resources[i].watching;
            let (name, reads) = match change {
                ResourceChange::Topic(topic) => (topic, watching.iter().any(|t| t == topic)),
                ResourceChange::Topics(topics) => {
                    match watching.iter().find(|t| topics.contains(t)) {
                        Some(topic) => (topic.as_str(), true),
                        None => ("", false),
                    }
                }
                ResourceChange::Source(source) => {
                    (source, self.plan.str(self.resource_row(i).source) == source)
                }
            };
            // An upload is asked once for its arguments (LLP 1016.000 D10).
            if !reads || self.upload_stands(i) {
                continue;
            }
            // A stream keeps no reply to wait for, and a refused request
            // never ran: those are asked now, as before.
            let mut in_flight = false;
            let mut log = None;
            for p in self.pending.iter_mut().filter(|p| {
                p.target == crate::Target::Resource(i)
                    && p.stream.is_none()
                    && !p.refused
                    && p.refusal.is_none()
            }) {
                in_flight = true;
                p.ask_again.untraced = true;
                if !p.ask_again.refresh {
                    p.ask_again.refresh = true;
                    log.get_or_insert(p.ticket);
                }
            }
            if let Some(ticket) = log {
                let name = name.to_owned();
                let resource = self.target_name(crate::Target::Resource(i));
                self.log(super::lines::waits_for(&name, ticket, &resource));
            }
            if !in_flight {
                which.push(i);
            }
        }
        // Each reader asks again under its own last ask's origin (LLP 1133.002 D12).
        self.reasking(|r| r.recommit(which, "changed"))
    }

    pub(super) fn time_answer(&self, i: usize) -> Result<Value, DataError> {
        let row = self.resource_row(i);
        if row.args.len > 0 {
            return Err(DataError::BadArguments(format!(
                "{SOURCE} takes no arguments"
            )));
        }
        let ty = self.plan.type_(row.ty);
        if ty.kind != TypeKind::Record {
            return Err(DataError::Unavailable(format!(
                "{SOURCE} answers a record; this one is declared `{}`",
                self.plan.str(ty.name)
            )));
        }
        let mut fields = Vec::with_capacity(ty.fields.len as usize);
        for f in ty.fields.iter() {
            let name = self.plan.str(self.plan.field(f).name);
            match self
                .time
                .field(name)
                .or_else(|| self.place.field(name))
                .or_else(|| (name == "resolvedLocale").then(|| Value::str(self.resolved_locale())))
            {
                Some(v) => fields.push(v),
                None => {
                    return Err(DataError::Unavailable(format!(
                        "{SOURCE} has no field `{name}`"
                    )))
                }
            }
        }
        Ok(Value::record(fields))
    }
}

#[cfg(test)]
mod refusal_tests;

#[cfg(test)]
mod tests {
    use super::super::modules::{CLAIMED, EMITTED, STATED};
    use super::*;
    use exact_kernel::Kernel;
    use serde_json::{json, Value as Json};
    use std::sync::Arc;

    /// A listening runner whose plan links no module.
    fn listening() -> Runner<()> {
        let plan = contract::compile("component App\n  view\n    text \"fixture\"\n").unwrap();
        let mut runner =
            Runner::boot(plan, (), Kernel::with_monospace(), Default::default(), "/").unwrap();
        runner.listen(Arc::new(|| {}));
        runner
    }

    /// The control word by which a module emits its event `button<seq>`.
    fn event(seq: usize) -> String {
        format!(r#"{EMITTED}{{"extension":"fixture","event":"button{seq}","args":[],"seq":{seq}}}"#)
    }

    /// The control word by which a module says it made or released a claim.
    fn claim(claimed: bool) -> String {
        format!(
            r#"{CLAIMED}{{"extension":"fixture","kind":"location","types":["location"],"claimed":{claimed}}}"#
        )
    }

    /// What follows `before` in each journal line that has it, in order.
    fn journaled<'a>(runner: &'a Runner<()>, before: &str) -> Vec<&'a str> {
        (runner.journal())
            .filter_map(|line| line.split_once(before))
            .map(|(_, after)| after)
            .collect()
    }

    #[test]
    fn the_announcement_bound_drops_only_the_oldest_emitted_events() {
        let mut runner = listening();
        let native = runner.native_slot();
        runner.announced.push_native("fixture.state");
        native.changed("fixture.state");
        let changed = Changed::live(runner.announced.listener.as_ref().unwrap());
        let event_like_topic = format!("{EMITTED}topic");
        changed.topic(&event_like_topic);
        runner.announce_source("fixture");
        // A claim after each event, made and released by turns: no claim
        // repeats the entry before it, and the order told shows any lost.
        let claimed = |seq: usize| seq.is_multiple_of(2);
        for seq in 0..258 {
            native.changed(&event(seq));
            native.changed(&claim(claimed(seq)));
        }

        {
            let queue = &runner.announced.queue.lock().unwrap().items;
            let waiting = "256 events, 258 claims and the other announcements";
            assert_eq!(queue.len(), 517, "{waiting}");
            assert!(matches!(&queue[0], Announced::Native(topic) if topic == "fixture.state"));
            assert!(matches!(&queue[1], Announced::Topic(topic) if topic == &event_like_topic));
        }
        assert_eq!(runner.announced.take_source().as_deref(), Some("fixture"));
        assert!(runner.apply_announced().1.is_none());
        let heard: Vec<_> = (journaled(&runner, "fixture.button").into_iter())
            .map(|event| event.strip_suffix(": no handler hears it").unwrap())
            .collect();
        let expected: Vec<_> = (2..258).map(|seq| seq.to_string()).collect();
        assert_eq!(heard, expected);
        let told: Vec<_> = (0..258)
            .map(|seq| if claimed(seq) { "claimed" } else { "released" })
            .collect();
        assert_eq!(journaled(&runner, "foreground service location: "), told);
        assert!(!runner.has_announced());
        assert!(runner.apply_announced().1.is_none());
        let dropped = journaled(&runner, "module announcements: dropped ");
        assert_eq!(dropped, ["2 emitted events"]);
    }

    #[test]
    fn a_displaced_event_leaves_the_topics_around_it_once() {
        let runner = listening();
        let native = runner.native_slot();
        let changed = Changed::live(runner.announced.listener.as_ref().unwrap());
        for seq in 0..258 {
            changed.topic("meter");
            native.changed(&event(seq));
        }
        let queue = &runner.announced.queue.lock().unwrap().items;
        let meters =
            |item: &&Announced| matches!(item, Announced::Topic(topic) if topic == "meter");
        assert_eq!(
            queue.iter().filter(meters).count(),
            256,
            "one before each event"
        );
        assert_eq!(queue.len(), 512);
    }

    #[test]
    fn a_word_said_again_is_told_after_what_was_said_between() {
        let mut runner = listening();
        let native = runner.native_slot();
        // The second `claimed` repeats the entry just before it; the last does not.
        for claimed in [true, true, false, true] {
            native.changed(&claim(claimed));
        }
        assert!(runner.apply_announced().1.is_none());
        let told = journaled(&runner, "foreground service location: ");
        assert_eq!(told, ["claimed", "released", "claimed"]);
    }

    #[test]
    fn a_disclosure_joins_its_extension_s_one_said_just_before() {
        let runner = listening();
        let native = runner.native_slot();
        let say = |extension: &str, state: Json| {
            let said = json!({ "extension": extension, "state": state });
            native.changed(&format!("{STATED}{said}"));
        };
        say("lamp", json!({ "on": true, "hue": 1 }));
        say("lamp", json!({ "on": false }));
        say("lamp", json!({ "on": true, "dim": 2 }));
        // Each of these was said after something else, and waits by itself.
        native.changed(&claim(true));
        say("lamp", json!({ "on": false }));
        say("fan", json!({ "on": true }));
        native.changed(&format!("{STATED}unreadable"));
        say("fan", json!({ "on": false }));

        let queue = &runner.announced.queue.lock().unwrap().items;
        let waiting: Vec<_> = (queue.iter())
            .map(|item| match item {
                Announced::Native(word) => match word.strip_prefix(STATED) {
                    Some(said) => serde_json::from_str(said).unwrap_or(Json::Null),
                    None => json!("claim"),
                },
                _ => unreachable!("only words were said"),
            })
            .collect();
        let state =
            |extension: &str, state: Json| json!({ "extension": extension, "state": state });
        let expected = [
            state("lamp", json!({ "on": true, "hue": 1, "dim": 2 })),
            json!("claim"),
            state("lamp", json!({ "on": false })),
            state("fan", json!({ "on": true })),
            Json::Null,
            state("fan", json!({ "on": false })),
        ];
        assert_eq!(waiting, expected);
    }
}
