//! Reveal-time ready delivery and bounded 4 ms decode waits (LLP 1145 D6).
use super::{
    crop, drawn_pixels, file_icon, is_symbol, order, picture_source, plain_box, plan_view,
    png_decode, source_limit, Bitmap, Images, Prepared, Report, View, Want, PARTS,
};
use crate::paint::reveal_walk::{RevealWalk, VisiblePicture};
use exact_kernel::{Kernel, NodeType, PropId, ViewId};
use exact_raster::{
    Demand, PixelSize, Priority, RasterKey, RasterLease, Refusal, RequestId, RequestStatus,
    ViewKey, DELIVERY_CELLS, REVEAL_MAX_ENCODED_BYTES, REVEAL_MAX_OUTPUT_PIXELS,
    REVEAL_MAX_PICTURES, REVEAL_MAX_SOURCE_PIXELS, REVEAL_WAIT_LIMIT_MS, SUBSCRIPTIONS,
};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Discrete person inputs eligible to start or take over a D6 reveal wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RevealCause {
    Press,
    Key,
    TextInput,
    Focus,
    Drop,
}

/// Per-`Images` reveal coordinator: carried reveal identity, shared per-frame
/// 4 ms allowance, staged delivery leases, and §4 metrics/miss journal.
#[derive(Default)]
pub(crate) struct RevealState {
    /// True once the first visible frame has painted; boot/first frames never wait.
    pub(crate) first_visible_frame_painted: bool,
    /// True during `Presenter::screenshot`; screenshots take ready pixels only.
    pub(crate) in_screenshot: bool,
    carried_reveal_id: u64,
    carried_cause: Option<RevealCause>,
    next_reveal_id: u64,
    frame_allowance_end: Option<Instant>,
    pub(crate) frame_deadline: Option<Instant>,
    frame_waited_pictures: usize,
    frame_output_pixels: u64,
    /// A part was let go while drawn: the painter's last frame holds its
    /// pixels, whose bytes return when the next frame is submitted.
    pub(crate) parts_returning: bool,
    staged_ready: BTreeMap<RequestId, RasterLease>,
    pub(crate) waits: usize,
    pub(crate) last_wait_ms: f64,
    pub(crate) last_walk_us: f64,
    pub(crate) last_waited: usize,
    pub(crate) last_landed: usize,
    pub(crate) misses: Vec<(ViewId, String)>,
    /// A test's allowance in place of [`REVEAL_WAIT_LIMIT_MS`]. One that waits for a
    /// picture to land sets a limit only a hang reaches: whether a decode lands within
    /// 4 ms depends on the machine's load.
    #[cfg(test)]
    pub(crate) wait_limit: Option<Duration>,
    /// A test's clock in place of the machine's, for reveals that no thread decodes for.
    /// It stands still, and a wait that would block moves it to that wait's deadline.
    #[cfg(test)]
    pub(crate) clock: Option<Instant>,
    /// Counts `let_go_parts` scans so tests verify reclamation runs at most once per poll.
    #[cfg(test)]
    pub(crate) part_reclaim_scans: usize,
    /// Optional test hook run right after handing an unread reveal to a worker.
    #[cfg(test)]
    pub(super) after_header_handoff: Option<Box<dyn FnMut(ViewId, &super::Backend)>>,
}

impl RevealState {
    pub(crate) fn begin_or_take_over(&mut self, cause: RevealCause) {
        self.next_reveal_id = self.next_reveal_id.wrapping_add(1).max(1);
        self.carried_reveal_id = self.next_reveal_id;
        self.carried_cause = Some(cause);
    }

    pub(crate) fn cancel(&mut self) {
        self.carried_reveal_id = 0;
        self.carried_cause = None;
    }

    pub(crate) fn has_carried_reveal(&self) -> bool {
        self.carried_reveal_id != 0
    }

    pub(crate) fn set_frame_deadline(&mut self, deadline: Option<Instant>) {
        self.frame_deadline = deadline;
        if let (Some(end), Some(dl)) = (self.frame_allowance_end.as_mut(), deadline) {
            *end = (*end).min(dl);
        }
    }

    pub(crate) fn frame_submitted(&mut self) {
        self.first_visible_frame_painted = true;
        self.frame_allowance_end = None;
        self.frame_deadline = None;
        self.frame_waited_pictures = 0;
        self.frame_output_pixels = 0;
        self.parts_returning = false;
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.clock {
            return now;
        }
        Instant::now()
    }

    pub(crate) fn arm_allowance(&mut self, now: Instant) -> Instant {
        if let Some(end) = self.frame_allowance_end {
            return end;
        }
        let limit = Duration::from_millis(REVEAL_WAIT_LIMIT_MS);
        #[cfg(test)]
        let limit = self.wait_limit.unwrap_or(limit);
        let max_wait = now + limit;
        let end = match self.frame_deadline {
            Some(deadline) => max_wait.min(deadline),
            None => max_wait,
        };
        self.frame_allowance_end = Some(end);
        end
    }

    pub(crate) fn take_staged(&mut self, id: RequestId) -> Option<RasterLease> {
        self.staged_ready.remove(&id)
    }

    pub(crate) fn forget_staged(&mut self, id: RequestId) {
        self.staged_ready.remove(&id);
    }

    fn record_miss(&mut self, view: ViewId, reason: &str, journal: &mut Vec<String>) {
        self.misses.push((view, reason.to_owned()));
        if self.misses.len() > 64 {
            let drain = self.misses.len() - 64;
            self.misses.drain(0..drain);
        }
        #[cfg(debug_assertions)]
        journal.push(format!("reveal sync miss view {view}: {reason}"));
        #[cfg(not(debug_assertions))]
        let _ = journal;
    }

    pub(crate) fn reset(&mut self) {
        self.carried_reveal_id = 0;
        self.carried_cause = None;
        self.frame_allowance_end = None;
        self.frame_deadline = None;
        self.frame_waited_pictures = 0;
        self.frame_output_pixels = 0;
        self.staged_ready.clear();
        self.misses.clear();
    }

    pub(crate) fn diagnostics(&self) -> serde_json::Value {
        let misses: Vec<_> = self
            .misses
            .iter()
            .map(|(v, r)| serde_json::json!({"view": v, "reason": r}))
            .collect();
        serde_json::json!({
            "waits": self.waits,
            "lastWaitMs": self.last_wait_ms,
            "lastWalkUs": self.last_walk_us,
            "lastWaited": self.last_waited,
            "lastLanded": self.last_landed,
            "misses": misses,
        })
    }
}

struct BarrierEntry {
    view_id: ViewId,
    source_id: u64,
    alive: Arc<AtomicBool>,
    request: Option<RequestId>,
    header_wait: bool,
    done: bool,
}

enum WantOutcome {
    Submitted {
        view_id: ViewId,
        request: RequestId,
        demand: Demand,
        full: PixelSize,
        part: bool,
        budget: u64,
        budget_limited: bool,
    },
    Missed {
        view_id: ViewId,
        reason: &'static str,
    },
}

impl Images {
    pub(crate) fn begin_reveal(&mut self, cause: RevealCause) {
        self.reveal.begin_or_take_over(cause);
    }

    pub(crate) fn cancel_reveal(&mut self) {
        self.reveal.cancel();
    }

    pub(crate) fn set_frame_deadline(&mut self, deadline: Option<Instant>) {
        self.reveal.set_frame_deadline(deadline);
    }

    /// Convert a positive `CLOCK_MONOTONIC` nanosecond deadline into an [`Instant`]
    /// relative to `(now_ns, now)`. Non-positive values carry no deadline.
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn deadline_from_monotonic_ns(
        deadline_ns: i64,
        now_ns: i64,
        now: Instant,
    ) -> Option<Instant> {
        if deadline_ns <= 0 {
            return None;
        }
        let delta = deadline_ns.saturating_sub(now_ns);
        if delta >= 0 {
            Some(now + Duration::from_nanos(delta as u64))
        } else {
            Some(
                now.checked_sub(Duration::from_nanos(delta.unsigned_abs()))
                    .unwrap_or(now),
            )
        }
    }

    pub(crate) fn frame_submitted(&mut self) {
        self.reveal.frame_submitted();
        self.parts_submitted();
        self.returning_bitmaps.clear();
    }

    pub(crate) fn reveal_eligible(&self) -> bool {
        self.reveal.first_visible_frame_painted
            && !self.boot_visible_only
            && !self.reveal.in_screenshot
            && self.decode_enabled
            && self.reveal.has_carried_reveal()
    }

    /// Fast pre-paint pixel acceptance when geometry and DOM did not change
    /// since the last sync and neither D6 reveal nor sharp parts are active.
    pub(crate) fn accept_ready_without_walk(&mut self, scale: f32) -> Vec<Report> {
        self.scale = scale;
        if self.reveal.staged_ready.is_empty() && !self.backend.session.has_ready_deliveries() {
            return Vec::new();
        }
        let accepting: HashSet<ViewId> = self
            .views
            .iter()
            .filter_map(|(&id, v)| v.on_screen.then_some(id))
            .collect();
        let mut reports = Vec::new();
        let mut landed = 0usize;
        let mut parts_released = false;
        self.drain_ready_deliveries(&accepting, &mut reports, &mut landed);
        for id in accepting {
            self.accept_ready_for_view(id, &mut parts_released, &mut reports, &mut landed);
        }
        if landed > 0 {
            self.sync_loaded();
        }
        self.natural(reports)
    }

    /// Before a non-geometry frame paints: take ready pixels for all visible
    /// pictures discovered by the read-only geometry walk, and — for a
    /// discrete-input reveal holding `decoding="sync"` pictures — run the
    /// bounded 4 ms barrier wait (LLP 1145 D6).
    ///
    /// Returns `(natural_size_reports, dev_journal_notes)`. Natural sizes are
    /// applied by the caller after the frame paints (or via `sync_images`) so
    /// this pass never mutates kernel layout mid-frame; `load` events are queued
    /// in `self.load_events` for delivery after the frame returns.
    pub(crate) fn prepare_reveal_before_paint(
        &mut self,
        kernel: &Kernel,
        walk: &RevealWalk,
        scale: f32,
        scrolling: bool,
        stage_moving: bool,
        keep_open_for_collection: bool,
    ) -> (Vec<Report>, Vec<String>) {
        let mut reports = Vec::new();
        let mut journal = Vec::new();
        self.reveal.last_walk_us = walk.walk_us;
        self.scale = scale;

        // 1. Synchronize live View entries for visible pictures from the read-only walk
        //    so newly revealed nodes (before post-paint sync_images) can accept ready
        //    pixels or register reveal interests.
        let mut accepting = HashSet::new();
        for pic in &walk.pictures {
            if pic.on_screen {
                accepting.insert(pic.id);
            }
            self.sync_walked_picture(kernel, pic, scale);
        }

        // 2. Always drain ready delivery cells first (freeing DELIVERY_CELLS) and
        //    put ready pixels on accepting on-screen views.
        let mut ready_landed = 0usize;
        let mut parts_released = false;
        self.drain_ready_deliveries(&accepting, &mut reports, &mut ready_landed);
        for pic in &walk.pictures {
            if pic.on_screen {
                self.accept_ready_for_view(
                    pic.id,
                    &mut parts_released,
                    &mut reports,
                    &mut ready_landed,
                );
            }
        }

        // 3. Check whether a bounded D6 reveal wait is eligible for this frame.
        if scrolling || stage_moving {
            self.reveal.cancel();
            return (self.natural(reports), journal);
        }
        let eligible = self.reveal.first_visible_frame_painted
            && !self.boot_visible_only
            && !self.reveal.in_screenshot
            && self.decode_enabled
            && self.reveal.has_carried_reveal();
        if !eligible {
            return (self.natural(reports), journal);
        }

        // Collect on-screen `decoding="sync"` pictures missing pixels for their current source.
        let sync_pics: Vec<VisiblePicture> = walk
            .pictures
            .iter()
            .copied()
            .filter(|pic| pic.on_screen && pic.decoding_sync && !self.has_current_pixels(pic.id))
            .collect();
        if sync_pics.is_empty() {
            if !keep_open_for_collection {
                self.reveal.cancel();
            }
            return (self.natural(reports), journal);
        }

        // 4. Arm the single 4 ms frame allowance (clamped to host frame deadline).
        let started = self.reveal.now();
        let deadline = self.reveal.arm_allowance(started);
        if started >= deadline {
            for pic in &sync_pics {
                self.reveal
                    .record_miss(pic.id, "allowance spent", &mut journal);
            }
            self.reveal.cancel();
            return (self.natural(reports), journal);
        }

        // 5. Filter, enforce 16-picture & 2-MP output caps, and register reveal interests.
        //    Classify pictures before requesting any unread header so a picture sized by its
        //    unread header neither steals one of the 16 reveal header places from waited pictures
        //    nor counts toward the 16-picture waited cap, while a new view of an already-read
        //    source keeps its walk place and lands its pixels (LLP 1145 D6).
        let mut waited_pics: Vec<(VisiblePicture, Option<Arc<super::workers::SourceOwner>>)> =
            Vec::with_capacity(sync_pics.len());
        let mut deferred_natural: Vec<(VisiblePicture, Option<Arc<super::workers::SourceOwner>>)> =
            Vec::new();
        for pic in &sync_pics {
            let Some(view) = self.views.get(&pic.id) else {
                continue;
            };
            let source_str = view.source.as_str();
            if source_str.is_empty() || is_symbol(source_str) || view.errored {
                continue;
            }
            if source_str.len() > source_limit(source_str) {
                self.reveal
                    .record_miss(pic.id, "ineligible source", &mut journal);
                continue;
            }
            if self.package.serves(source_str) {
                self.reveal
                    .record_miss(pic.id, "package picture", &mut journal);
                continue;
            }
            if file_icon(source_str).is_some() {
                self.reveal.record_miss(pic.id, "svg", &mut journal);
                continue;
            }
            if view.box_pixels.0 <= 0.0 || view.box_pixels.1 <= 0.0 {
                self.reveal
                    .record_miss(pic.id, "no destination", &mut journal);
                continue;
            }
            if !self.is_on_device(view, source_str) {
                self.reveal
                    .record_miss(pic.id, "download in flight", &mut journal);
                continue;
            }
            let existing = view
                .source_id
                .clone()
                .or_else(|| self.backend.existing_source(self.generation, source_str));
            let ready = existing
                .as_ref()
                .is_some_and(|s| matches!(self.backend.prepared(s.id), Some(Prepared::Ready(_))));
            if pic.depends_on_natural_size && !ready {
                deferred_natural.push((*pic, existing));
            } else {
                waited_pics.push((*pic, existing));
            }
        }

        self.backend.set_reveal_wait_active(true);
        let outcomes: Arc<Mutex<Vec<WantOutcome>>> = Arc::new(Mutex::new(Vec::new()));
        let frame_output_pixels = Arc::new(AtomicU64::new(self.reveal.frame_output_pixels));
        let mut barrier: Vec<BarrierEntry> = Vec::new();
        let mut waited_count = 0usize;
        let mut landed_count = 0usize;
        let header_slots = Arc::new(Mutex::new(0usize));

        for (pic, existing) in waited_pics {
            let Some((source_str, view_scale)) =
                self.views.get(&pic.id).map(|v| (v.source.clone(), v.scale))
            else {
                continue;
            };
            if self.reveal.frame_waited_pictures + waited_count >= REVEAL_MAX_PICTURES {
                self.reveal
                    .record_miss(pic.id, "over 16 pictures", &mut journal);
                continue;
            }

            let ord = order::pack(Priority::Visible, pic.rank);
            let source_owner = if let Some(existing) = existing {
                if let Some(v) = self.views.get_mut(&pic.id) {
                    if v.source_id.is_none() {
                        v.source_id = Some(existing.clone());
                        v.refusal = None;
                    }
                }
                let _ = self.backend.promote_reveal(&existing, None);
                existing
            } else {
                match self.backend.source_ranked_with_reveal(
                    self.generation,
                    &source_str,
                    &self.assets,
                    false,
                    ord,
                    true,
                ) {
                    Ok(owner) => {
                        if let Some(v) = self.views.get_mut(&pic.id) {
                            v.source_id = Some(owner.clone());
                            v.refusal = None;
                        }
                        owner
                    }
                    Err(Refusal::QueueFull) => {
                        self.reveal
                            .record_miss(pic.id, "header queue full", &mut journal);
                        continue;
                    }
                    Err(_) => {
                        self.reveal
                            .record_miss(pic.id, "header failed", &mut journal);
                        continue;
                    }
                }
            };

            let prepared = self.backend.prepared(source_owner.id);
            match prepared {
                Some(Prepared::Failed(_)) => {
                    self.reveal
                        .record_miss(pic.id, "header failed", &mut journal);
                }
                Some(Prepared::Ready(header)) => {
                    self.submit_reveal_decode(
                        pic.id,
                        source_owner.id,
                        header,
                        view_scale,
                        &header_slots,
                        &frame_output_pixels,
                        &mut barrier,
                        &mut waited_count,
                        &mut landed_count,
                        &mut parts_released,
                        &mut reports,
                        &mut journal,
                    );
                }
                Some(Prepared::Queued | Prepared::Reading) => {
                    if pic.depends_on_natural_size {
                        self.reveal
                            .record_miss(pic.id, "depends on natural size", &mut journal);
                        continue;
                    }
                    let alive = Arc::new(AtomicBool::new(true));
                    let want = self.make_reveal_want(
                        pic.id,
                        source_owner.id,
                        view_scale,
                        alive.clone(),
                        frame_output_pixels.clone(),
                        outcomes.clone(),
                    );
                    if let Some(mut want) = want {
                        // A decode worker asks for it once it reads the
                        // header, where no part can let go of the
                        // subscription it would be refused: count only
                        // outstanding reservations not yet subscribed.
                        let needs_slot = usize::from(
                            self.views
                                .get(&pic.id)
                                .is_none_or(|v| v.request.is_none() || v.lease.is_some()),
                        );
                        let over = self.has_parts() && {
                            let pending = header_slots.lock().unwrap();
                            self.backend
                                .session
                                .stats()
                                .subscriptions
                                .saturating_add(*pending)
                                .saturating_add(needs_slot)
                                > SUBSCRIPTIONS
                        };
                        if over {
                            parts_released |= self.let_go_parts(true);
                        }
                        want.slot =
                            super::workers::SlotReservation::reserve(&header_slots, needs_slot);
                        if self.backend.promote_reveal(&source_owner, Some(want)) {
                            waited_count += 1;
                            barrier.push(BarrierEntry {
                                view_id: pic.id,
                                source_id: source_owner.id,
                                alive,
                                request: None,
                                header_wait: true,
                                done: false,
                            });
                            #[cfg(test)]
                            if let Some(mut hook) = self.reveal.after_header_handoff.take() {
                                hook(pic.id, &self.backend);
                                self.reveal.after_header_handoff = Some(hook);
                            }
                        } else if let Some(Prepared::Ready(header)) =
                            self.backend.prepared(source_owner.id)
                        {
                            self.submit_reveal_decode(
                                pic.id,
                                source_owner.id,
                                header,
                                view_scale,
                                &header_slots,
                                &frame_output_pixels,
                                &mut barrier,
                                &mut waited_count,
                                &mut landed_count,
                                &mut parts_released,
                                &mut reports,
                                &mut journal,
                            );
                        } else {
                            self.reveal
                                .record_miss(pic.id, "header failed", &mut journal);
                        }
                    }
                }
                None => {
                    self.reveal
                        .record_miss(pic.id, "header failed", &mut journal);
                }
            }
        }

        // Ask for unread natural-size headers on the ordinary queue so they neither consume
        // reveal header places nor fall behind the 16-picture waited cap.
        for (pic, existing) in deferred_natural {
            let Some(source_str) = self.views.get(&pic.id).map(|v| v.source.clone()) else {
                continue;
            };
            let ord = order::pack(Priority::Visible, pic.rank);
            let owner = match existing {
                Some(owner) => {
                    if let Some(v) = self.views.get_mut(&pic.id) {
                        if v.source_id.is_none() {
                            v.source_id = Some(owner.clone());
                            v.refusal = None;
                        }
                    }
                    Some(owner)
                }
                None => match self.backend.source_ranked_with_reveal(
                    self.generation,
                    &source_str,
                    &self.assets,
                    false,
                    ord,
                    false,
                ) {
                    Ok(owner) => {
                        if let Some(v) = self.views.get_mut(&pic.id) {
                            v.source_id = Some(owner.clone());
                            v.refusal = None;
                        }
                        Some(owner)
                    }
                    Err(Refusal::QueueFull) => None,
                    Err(_) => {
                        self.reveal
                            .record_miss(pic.id, "header failed", &mut journal);
                        continue;
                    }
                },
            };
            let reason = if owner
                .as_ref()
                .is_some_and(|s| matches!(self.backend.prepared(s.id), Some(Prepared::Failed(_))))
            {
                "header failed"
            } else {
                "depends on natural size"
            };
            self.reveal.record_miss(pic.id, reason, &mut journal);
        }

        // 6. Sequence-checked monotonic wait until barrier empties or deadline expires.
        if !barrier.is_empty() {
            loop {
                let seq = self.backend.session.session_sequence();

                // Process header->decode handoff outcomes pushed by workers.
                let batch_outcomes = std::mem::take(&mut *outcomes.lock().unwrap());
                for outcome in batch_outcomes {
                    match outcome {
                        WantOutcome::Submitted {
                            view_id,
                            request,
                            demand,
                            full,
                            part,
                            budget,
                            budget_limited,
                        } => {
                            let device_scale = self.scale;
                            if let Some(view) = self.views.get_mut(&view_id) {
                                let scale = view.scale;
                                view.record_request(
                                    request,
                                    demand,
                                    full,
                                    scale,
                                    device_scale,
                                    part,
                                    budget,
                                    budget_limited,
                                );
                            }
                            if let Some(entry) =
                                barrier.iter_mut().find(|e| e.view_id == view_id && !e.done)
                            {
                                entry.request = Some(request);
                                entry.header_wait = false;
                            }
                        }
                        WantOutcome::Missed { view_id, reason } => {
                            if let Some(entry) =
                                barrier.iter_mut().find(|e| e.view_id == view_id && !e.done)
                            {
                                entry.done = true;
                                entry.header_wait = false;
                                self.reveal.record_miss(view_id, reason, &mut journal);
                            }
                        }
                    }
                }

                // Drain ready delivery cells and accept pixels for barrier/accepting views.
                self.drain_ready_deliveries(&accepting, &mut reports, &mut landed_count);

                let mut remaining_entries = 0usize;
                for entry in &mut barrier {
                    if entry.done {
                        continue;
                    }
                    if self.has_current_pixels(entry.view_id) {
                        entry.done = true;
                        continue;
                    }
                    if let Some(req) = entry.request {
                        if let Some(lease) = self.reveal.take_staged(req) {
                            if self.accept_lease(entry.view_id, req, lease, &mut reports) {
                                landed_count += 1;
                            }
                            entry.done = true;
                            continue;
                        }
                        match self.backend.session.status(req) {
                            Some(RequestStatus::Ready) => {
                                if let Some(lease) = self.backend.session.take_ready(req) {
                                    if self.accept_lease(entry.view_id, req, lease, &mut reports) {
                                        landed_count += 1;
                                    }
                                }
                                entry.done = true;
                            }
                            Some(RequestStatus::Failed(_)) => {
                                entry.done = true;
                                self.reveal.record_miss(
                                    entry.view_id,
                                    "decode failed",
                                    &mut journal,
                                );
                            }
                            Some(RequestStatus::WaitingBudget) => {
                                if self.has_parts() {
                                    parts_released |= self.let_go_parts(true);
                                }
                                let unheld = self.backend.session.unheld_bytes();
                                let fits = self
                                    .views
                                    .get(&entry.view_id)
                                    .and_then(|v| v.requested_demand)
                                    .and_then(|d| d.cost.peak().ok())
                                    .is_some_and(|peak| peak <= unheld);
                                if parts_released && !self.reveal.parts_returning && fits {
                                    remaining_entries += 1;
                                } else {
                                    entry.done = true;
                                    self.reveal
                                        .record_miss(entry.view_id, "budget", &mut journal);
                                }
                            }
                            None => {
                                entry.done = true;
                                self.reveal
                                    .record_miss(entry.view_id, "cancelled", &mut journal);
                            }
                            Some(RequestStatus::Queued | RequestStatus::Decoding) => {
                                remaining_entries += 1;
                            }
                        }
                    } else if entry.header_wait {
                        match self.backend.prepared(entry.source_id) {
                            Some(Prepared::Failed(_)) | None => {
                                entry.done = true;
                                entry.header_wait = false;
                                self.reveal.record_miss(
                                    entry.view_id,
                                    "header failed",
                                    &mut journal,
                                );
                            }
                            _ => {
                                remaining_entries += 1;
                            }
                        }
                    }
                }

                if remaining_entries == 0 {
                    break;
                }
                let now = self.reveal.now();
                if now >= deadline {
                    break;
                }
                #[cfg(test)]
                if self.reveal.clock.is_some() {
                    self.reveal.clock = Some(deadline);
                    continue;
                }
                self.backend
                    .session
                    .wait_session_since(seq, deadline.saturating_duration_since(now));
            }
        }

        // 7. Detach all reveal interests and release reveal queue reserve slots.
        for entry in &barrier {
            entry.alive.store(false, Ordering::Release);
            if !entry.done {
                self.reveal
                    .record_miss(entry.view_id, "deadline", &mut journal);
            }
        }
        let ejected_sources = self.backend.detach_all_reveals();
        if !ejected_sources.is_empty() {
            for view in self.views.values_mut() {
                if view
                    .source_id
                    .as_ref()
                    .is_some_and(|s| ejected_sources.contains(&s.id))
                {
                    // Return to ordinary admission without disturbing source assignment.
                    view.source_id = None;
                }
            }
        }
        let _ = self.backend.session.detach_all_reveals();

        self.reveal.frame_waited_pictures += waited_count;
        self.reveal.frame_output_pixels = frame_output_pixels.load(Ordering::Acquire);
        if waited_count > 0 {
            self.reveal.waits += 1;
            let waited = self.reveal.now().saturating_duration_since(started);
            self.reveal.last_wait_ms = waited.as_secs_f64() * 1000.0;
            self.reveal.last_waited = waited_count;
            self.reveal.last_landed = landed_count;
        }
        self.reveal.cancel();

        if ready_landed > 0 || landed_count > 0 {
            self.sync_loaded();
        }
        (self.natural(reports), journal)
    }

    fn has_current_pixels(&self, id: ViewId) -> bool {
        self.bitmaps.contains_key(&id)
            && self
                .views
                .get(&id)
                .is_some_and(|v| !v.source.is_empty() && v.displayed_source == v.source)
    }

    fn is_on_device(&self, view: &View, source: &str) -> bool {
        if !exact_plan::has_http_scheme(source) {
            return true;
        }
        if view
            .source_id
            .as_ref()
            .is_some_and(|s| !s.in_flight_remote() && s.file().is_some())
        {
            return true;
        }
        self.backend
            .downloads
            .as_ref()
            .is_some_and(|d| d.holds(source))
    }

    fn sync_walked_picture(&mut self, kernel: &Kernel, pic: &VisiblePicture, scale: f32) {
        let Some(node) = kernel.node(pic.id) else {
            return;
        };
        let Some(source) = picture_source(&node) else {
            return;
        };
        if is_symbol(source) {
            return;
        }
        let packed = u64::from(node.key.index) | (u64::from(node.key.generation) << 32);
        let key = ViewKey {
            view: packed,
            generation: self.generation,
        };
        if node.node_type == NodeType::Video {
            self.posters.insert(pic.id);
        } else {
            self.posters.remove(&pic.id);
        }
        if self.views.get(&pic.id).is_some_and(|view| view.key != key) {
            self.remove(pic.id);
        }
        let fit = crate::paint::object_fit_of(&node);
        let view = self
            .views
            .entry(pic.id)
            .or_insert_with(|| View::new(key, fit, scale));
        let (left, top, right, bottom) = kernel.resolved_padding(node.key).unwrap_or_default();
        let border = node.style.border_widths();
        view.box_pixels = (
            (node.frame.width - left - right - border[1] - border[3]).max(0.) * scale,
            (node.frame.height - top - bottom - border[0] - border[2]).max(0.) * scale,
        );
        if file_icon(source).is_some() {
            if let Some(size) = crate::paint::button::image_size(kernel, &node) {
                view.box_pixels = (size * scale, size * scale);
            }
        }
        let shared = node
            .props
            .str(PropId::SharedElement)
            .is_some_and(|name| !name.is_empty());
        view.fit = (!shared && plain_box(node.style)).then_some(fit);
        view.object_fit = fit;
        view.rendering =
            node.computed_row(exact_kernel::StyleId::ImageRendering, |s| s.image_rendering);
        if let Some(side) = self.status_sizes.get(&pic.id) {
            view.box_pixels = (*side as f32, *side as f32);
            view.fit = Some(exact_kernel::ObjectFit::Contain);
            view.object_fit = exact_kernel::ObjectFit::Contain;
        }
        if let Some((side, bar_fit)) = self.bar_sizes.get(&pic.id) {
            view.box_pixels = (*side as f32, *side as f32);
            view.fit = (!shared
                && node.style.object_position == exact_kernel::object::Position::default())
            .then_some(*bar_fit);
            view.object_fit = *bar_fit;
        }
        view.displayed = true;
        if pic.on_screen {
            view.no_destination = false;
        }
        view.scale = scale * pic.zoom;
        view.desired = (view.box_pixels.0 * pic.zoom, view.box_pixels.1 * pic.zoom);
        view.visible = pic.on_screen;
        view.on_screen = pic.on_screen;
        view.rank = pic.rank;
        if source.len() <= source_limit(source) && view.source != source {
            if let Some((request, _)) = view.request.take() {
                self.backend.cancel(request);
            }
            view.requested_demand = None;
            view.source = source.to_owned();
            view.source_id = None;
            view.cached_header = None;
            view.refusal = None;
            (view.retries, view.retry_at) = (0, None);
            (view.settled, view.errored) = (false, false);
            (view.size_reported, view.no_destination, view.cleared) = (false, false, false);
            view.assignment += 1;
            self.load_events.retain(|e| e.id != pic.id);
            if source.is_empty() {
                view.lease = None;
                view.kernel_sized = false;
                self.loaded_dirty |= self.bitmaps.remove(&pic.id).is_some();
            }
        }
    }

    fn drain_ready_deliveries(
        &mut self,
        accepting: &HashSet<ViewId>,
        reports: &mut Vec<Report>,
        landed: &mut usize,
    ) {
        let mut staged_first = false;
        for _ in 0..DELIVERY_CELLS {
            let Some((request, _, lease)) = self.backend.session.take_next_delivery() else {
                break;
            };
            let owner = self.views.iter().find_map(|(&id, v)| {
                (v.request.is_some_and(|(r, _)| r == request) && v.accepted != Some(request))
                    .then_some(id)
            });
            if let Some(view_id) = owner.filter(|id| accepting.contains(id)) {
                if self.accept_lease(view_id, request, lease, reports) {
                    *landed += 1;
                }
            } else {
                let was_empty = self.reveal.staged_ready.is_empty();
                self.reveal.staged_ready.insert(request, lease);
                if was_empty {
                    staged_first = true;
                }
            }
        }
        if staged_first {
            self.backend.notify();
        }
    }

    pub(super) fn accept_ready_for_view(
        &mut self,
        id: ViewId,
        parts_released: &mut bool,
        reports: &mut Vec<Report>,
        landed: &mut usize,
    ) {
        if self.has_current_pixels(id) {
            return;
        }
        let Some(view) = self.views.get(&id) else {
            return;
        };
        if view.source.is_empty() || view.symbol_size.is_some() || self.package.serves(&view.source)
        {
            return;
        }
        if let Some((req, _)) = view.request {
            if view.accepted == Some(req) {
                return;
            }
            if let Some(lease) = self.reveal.take_staged(req) {
                if self.accept_lease(id, req, lease, reports) {
                    *landed += 1;
                }
                return;
            }
            if matches!(self.backend.session.status(req), Some(RequestStatus::Ready)) {
                if let Some(lease) = self.backend.session.take_ready(req) {
                    if self.accept_lease(id, req, lease, reports) {
                        *landed += 1;
                    }
                }
            }
            return;
        }
        // Check published or cached ready pixels directly without starting a new decode.
        if !self.decode_enabled {
            return;
        }
        if let Some(published) = self
            .backend
            .published(self.generation, &view.source)
            .filter(|p| {
                let natural = p.key.pixels;
                let drawn = drawn_pixels(natural, view.desired, view.object_fit, view.scale);
                let area = u64::from(natural.width) * u64::from(natural.height);
                area as f64 <= f64::from(drawn.0 * drawn.1) * 2.5
            })
        {
            let demand = Demand {
                view: view.key,
                priority: Priority::Visible,
                rank: view.rank,
                ..published
            };
            let scale = view.scale;
            let (asked, let_go) = self.request_cached_before_parts(demand);
            *parts_released |= let_go;
            let device_scale = self.scale;
            if let Ok(req) = asked {
                if let Some(v) = self.views.get_mut(&id) {
                    v.record_request(
                        req,
                        demand,
                        published.key.pixels,
                        scale,
                        device_scale,
                        false,
                        0,
                        false,
                    );
                }
                if let Some(lease) = self.backend.session.take_ready(req) {
                    if self.accept_lease(id, req, lease, reports) {
                        *landed += 1;
                    }
                }
                return;
            }
        }
        // If header is already ready, check for an exact cached entry in the core.
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(source_id) = view.source_id.as_ref().map(|s| s.id) else {
            return;
        };
        let Some(Prepared::Ready(header)) = self.backend.prepared(source_id) else {
            return;
        };
        let budget = self.backend.session.budget();
        let Ok(decode) = plan_view(header, view, view.scale, budget) else {
            return;
        };
        let budget_limited =
            super::sizing::is_budget_limited(header, view, view.scale, decode.full());
        let demand = Demand {
            view: view.key,
            key: RasterKey {
                source: source_id,
                generation: self.generation,
                pixels: decode.pixels,
                variant: decode.storage(),
                crop: decode.crop,
            },
            metadata: header.metadata,
            cost: decode.cost,
            priority: Priority::Visible,
            rank: view.rank,
        };
        let scale = view.scale;
        let device_scale = self.scale;
        let (asked, let_go, demand, decode) = {
            let (asked, let_go) = self.request_cached_before_parts(demand);
            #[cfg(windows)]
            let (asked, let_go, demand, decode) = if asked == Err(Refusal::Stale) {
                if let Some(streamed) = decode.streamed() {
                    let mut streamed_demand = demand;
                    streamed_demand.key.variant = streamed.storage();
                    streamed_demand.cost = streamed.cost;
                    let (streamed_asked, let_go_streamed) =
                        self.request_cached_before_parts(streamed_demand);
                    if streamed_asked.is_ok() {
                        (
                            streamed_asked,
                            let_go || let_go_streamed,
                            streamed_demand,
                            streamed,
                        )
                    } else {
                        (asked, let_go || let_go_streamed, demand, decode)
                    }
                } else {
                    (asked, let_go, demand, decode)
                }
            } else {
                (asked, let_go, demand, decode)
            };
            (asked, let_go, demand, decode)
        };
        *parts_released |= let_go;
        if let Ok(req) = asked {
            if let Some(v) = self.views.get_mut(&id) {
                v.record_request(
                    req,
                    demand,
                    decode.full(),
                    scale,
                    device_scale,
                    !decode.crop.whole(),
                    budget,
                    budget_limited,
                );
            }
            if let Some(lease) = self.backend.session.take_ready(req) {
                if self.accept_lease(id, req, lease, reports) {
                    *landed += 1;
                }
            }
        }
    }

    pub(super) fn accept_lease(
        &mut self,
        id: ViewId,
        request: RequestId,
        lease: RasterLease,
        reports: &mut Vec<Report>,
    ) -> bool {
        let Some(bitmap) = lease.payload::<Arc<Bitmap>>() else {
            return false;
        };
        let Some(view) = self.views.get_mut(&id) else {
            return false;
        };
        self.bitmaps.insert(id, bitmap.clone());
        self.loaded_dirty = true;
        let natural = bitmap.natural();
        if !std::mem::replace(&mut view.size_reported, true) {
            view.kernel_sized = true;
            reports.push((id, Some((natural.0 as f32, natural.1 as f32))));
        }
        view.lease = Some(lease);
        view.accepted = Some(request);
        view.accepted_epoch = self.backend.session.clear_epoch();
        view.displayed_source = view.source.clone();
        self.load_events.extend(view.settle(id, None));
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_reveal_decode(
        &mut self,
        id: ViewId,
        source_id: u64,
        header: png_decode::Header,
        scale: f32,
        header_slots: &Mutex<usize>,
        frame_output_pixels: &Arc<AtomicU64>,
        barrier: &mut Vec<BarrierEntry>,
        waited_count: &mut usize,
        landed_count: &mut usize,
        parts_released: &mut bool,
        reports: &mut Vec<Report>,
        journal: &mut Vec<String>,
    ) {
        if let Some(reason) = header_ineligible_reason(header) {
            self.reveal.record_miss(id, reason, journal);
            return;
        }
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let budget = self.backend.session.budget();
        let decode = match plan_view(header, view, scale, budget) {
            Ok(plan) => plan,
            Err(_) => {
                self.reveal.record_miss(id, "budget", journal);
                return;
            }
        };
        let (decode, covered) = super::sizing::share_covering(
            &self.backend.session,
            source_id,
            self.generation,
            header,
            decode,
            budget,
        );
        let cut = (!covered && !view.resized && *PARTS)
            .then_some(view.fit)
            .flatten()
            .and_then(|fit| crop::part(decode.natural(), decode.pixels, view.desired, fit))
            .and_then(|(x, y, pixels)| decode.part(x, y, pixels).ok());
        let decode = cut.unwrap_or(decode);
        let budget_limited = super::sizing::is_budget_limited(header, view, scale, decode.full());

        let out_px = u64::from(decode.pixels.width) * u64::from(decode.pixels.height);
        if !reserve_output_pixels(frame_output_pixels, out_px) {
            self.reveal.record_miss(id, "over 2 megapixels", journal);
            return;
        }

        let demand = Demand {
            view: view.key,
            key: RasterKey {
                source: source_id,
                generation: self.generation,
                pixels: decode.pixels,
                variant: decode.storage(),
                crop: decode.crop,
            },
            metadata: header.metadata,
            cost: decode.cost,
            priority: Priority::Visible,
            rank: view.rank,
        };
        // If this view had a different request in flight, cancel it first.
        let same_key =
            view.request.is_some() && view.requested_demand.map(|d| d.key) == Some(demand.key);
        if let Some((old_req, _)) = view.request {
            if !same_key {
                self.backend.cancel(old_req);
            }
        }
        // Keep room for unread reveals already handed to workers before this
        // request claims another subscription slot.
        let over = self.has_parts() && {
            let pending = header_slots.lock().unwrap();
            *pending > 0
                && self
                    .backend
                    .session
                    .stats()
                    .subscriptions
                    .saturating_add(*pending)
                    .saturating_add(usize::from(!same_key))
                    > SUBSCRIPTIONS
        };
        if over {
            *parts_released |= self.let_go_parts(true);
        }
        if self.has_parts()
            && self
                .backend
                .session
                .decode_needs_reclaim(demand.key, decode.peak_bytes())
        {
            *parts_released |= self.let_go_parts(true);
        }
        let (asked, let_go) = self.request_before_parts(demand, true);
        *parts_released |= let_go;
        match asked {
            Ok(request) => {
                let device_scale = self.scale;
                if let Some(v) = self.views.get_mut(&id) {
                    v.record_request(
                        request,
                        demand,
                        decode.full(),
                        scale,
                        device_scale,
                        !decode.crop.whole(),
                        budget,
                        budget_limited,
                    );
                }
                *waited_count += 1;
                match self.backend.session.status(request) {
                    Some(RequestStatus::Ready) => {
                        if let Some(lease) = self.backend.session.take_ready(request) {
                            if self.accept_lease(id, request, lease, reports) {
                                *landed_count += 1;
                            }
                        }
                    }
                    Some(RequestStatus::WaitingBudget) => {
                        if self.has_parts() {
                            *parts_released |= self.let_go_parts(true);
                        }
                        let unheld = self.backend.session.unheld_bytes();
                        if *parts_released
                            && !self.reveal.parts_returning
                            && decode.peak_bytes() <= unheld
                        {
                            barrier.push(BarrierEntry {
                                view_id: id,
                                source_id,
                                alive: Arc::new(AtomicBool::new(true)),
                                request: Some(request),
                                header_wait: false,
                                done: false,
                            });
                        } else {
                            self.reveal.record_miss(id, "budget", journal);
                        }
                    }
                    Some(RequestStatus::Failed(_)) => {
                        self.reveal.record_miss(id, "decode failed", journal);
                    }
                    _ => {
                        barrier.push(BarrierEntry {
                            view_id: id,
                            source_id,
                            alive: Arc::new(AtomicBool::new(true)),
                            request: Some(request),
                            header_wait: false,
                            done: false,
                        });
                    }
                }
            }
            Err(Refusal::Budget) => self.reveal.record_miss(id, "budget", journal),
            Err(_) => self.reveal.record_miss(id, "core refused", journal),
        }
    }

    fn make_reveal_want(
        &self,
        id: ViewId,
        source_id: u64,
        scale: f32,
        alive: Arc<AtomicBool>,
        frame_output_pixels: Arc<AtomicU64>,
        outcomes: Arc<Mutex<Vec<WantOutcome>>>,
    ) -> Option<Want> {
        let view = self.views.get(&id)?;
        let view_key = view.key;
        let desired = view.desired;
        let object_fit = view.object_fit;
        let fit = view.fit;
        let rendering = view.rendering;
        let resized = view.resized;
        let rank = view.rank;
        let generation = self.generation;
        let full_out = Arc::new(Mutex::new((
            PixelSize {
                width: 1,
                height: 1,
            },
            false,
            0u64,
            false,
        )));
        let full_for_demand = full_out.clone();
        let outcomes_for_cb = outcomes;
        Some(Want {
            alive,
            reveal: true,
            demand: Box::new(move |backend, header| {
                let budget = backend.session.budget();
                let mut tmp_desired = desired;
                if tmp_desired.0 <= 0.0 || tmp_desired.1 <= 0.0 {
                    tmp_desired = (
                        header.metadata.natural.width as f32,
                        header.metadata.natural.height as f32,
                    );
                }
                let drawn = super::sizing::drawn_size(header, tmp_desired, object_fit, scale);
                let plan_for = |avail| {
                    if rendering != exact_kernel::ImageRendering::Auto {
                        let nat = header.metadata.natural;
                        if let Ok(p) = png_decode::DecodePlan::new(header, (nat.width, nat.height))
                        {
                            if p.peak_bytes() <= avail {
                                return Ok(p);
                            }
                        }
                    }
                    super::sizing::plan(header, drawn, avail)
                };
                let decode = plan_for(budget)?;
                let (decode, covered) = super::sizing::share_covering(
                    &backend.session,
                    source_id,
                    generation,
                    header,
                    decode,
                    budget,
                );
                let cut = (!covered && !resized && *PARTS)
                    .then_some(fit)
                    .flatten()
                    .and_then(|f| crop::part(decode.natural(), decode.pixels, tmp_desired, f))
                    .and_then(|(x, y, pixels)| decode.part(x, y, pixels).ok());
                let decode = cut.unwrap_or(decode);
                let budget_limited = plan_for(u64::MAX).is_ok_and(|target| {
                    let full = decode.full();
                    full.width < target.pixels.width || full.height < target.pixels.height
                });
                let out_px = u64::from(decode.pixels.width) * u64::from(decode.pixels.height);
                if !reserve_output_pixels(&frame_output_pixels, out_px) {
                    return Err(Refusal::TooLarge);
                }
                *full_for_demand.lock().unwrap() =
                    (decode.full(), !decode.crop.whole(), budget, budget_limited);
                Ok((
                    Demand {
                        view: view_key,
                        key: RasterKey {
                            source: source_id,
                            generation,
                            pixels: decode.pixels,
                            variant: decode.storage(),
                            crop: decode.crop,
                        },
                        metadata: header.metadata,
                        cost: decode.cost,
                        priority: Priority::Visible,
                        rank,
                    },
                    false,
                ))
            }),
            on_outcome: Some(Box::new(move |res| {
                let mut out = outcomes_for_cb.lock().unwrap();
                match res {
                    Ok((request, demand)) => {
                        let (full, part, budget, budget_limited) = *full_out.lock().unwrap();
                        out.push(WantOutcome::Submitted {
                            view_id: id,
                            request,
                            demand,
                            full,
                            part,
                            budget,
                            budget_limited,
                        });
                    }
                    Err(reason) => out.push(WantOutcome::Missed {
                        view_id: id,
                        reason,
                    }),
                }
            })),
            slot: None,
        })
    }
}

fn header_ineligible_reason(header: png_decode::Header) -> Option<&'static str> {
    if header.is_svg() {
        return Some("svg");
    }
    if header.animated {
        return Some("animated");
    }
    if header.metadata.encoded_bytes > REVEAL_MAX_ENCODED_BYTES {
        return Some("over 512 KiB");
    }
    let nat = header.metadata.natural;
    if u64::from(nat.width) * u64::from(nat.height) > REVEAL_MAX_SOURCE_PIXELS {
        return Some("over 1 megapixel");
    }
    None
}

fn reserve_output_pixels(counter: &AtomicU64, pixels: u64) -> bool {
    let mut cur = counter.load(Ordering::Acquire);
    loop {
        let next = cur.saturating_add(pixels);
        if next > REVEAL_MAX_OUTPUT_PIXELS {
            return false;
        }
        match counter.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(observed) => cur = observed,
        }
    }
}
