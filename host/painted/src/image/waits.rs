//! What the pictures owe a wait: the work still pending, the pictures a
//! window being shown waits for, and the polls that wait on the workers.

use super::*;

impl Images {
    /// Pending work, including capacity waits; this is not an animation request.
    pub fn pending(&self) -> bool {
        self.pending_work(false)
    }
    /// Pending work a fragment's scroll waits for: none of a picture under
    /// `display: none`, which takes no space (LLP 1145 D5).
    pub(crate) fn pending_shown(&self) -> bool {
        self.pending_work(true)
    }
    fn pending_work(&self, shown_only: bool) -> bool {
        if !self.canvas_reads.is_empty() {
            return true;
        }
        // Worker waits (`shown_only == false`) skip package pictures because
        // their replies arrive on the host's turn, not from workers. Fragment
        // anchoring (`shown_only == true`) holds while a shown package picture
        // awaits its first drawable result (LLP 1145 D5).
        self.views.iter().any(|(id, v)| {
            if self.package.serves(&v.source) {
                return shown_only
                    && v.displayed
                    && v.visible
                    && !v.errored
                    && self.package.awaits_first_draw(*id, &v.source);
            }
            (!shown_only || v.displayed)
                && (!self.boot_visible_only || v.visible && v.displayed)
                && !v.errored
                && !v.no_destination
                && !v.source.is_empty()
                && !is_symbol(&v.source)
                && match v
                    .source_id
                    .as_ref()
                    .and_then(|source| self.backend.prepared(source.id))
                {
                    Some(Prepared::Ready(_)) => {
                        v.visible
                            && self.decode_enabled
                            && match v.request {
                                Some((id, _)) => match self.backend.session.status(id) {
                                    Some(
                                        RequestStatus::Queued
                                        | RequestStatus::WaitingBudget
                                        | RequestStatus::Decoding,
                                    ) => true,
                                    Some(RequestStatus::Ready) => v.accepted != Some(id),
                                    _ => false,
                                },
                                None => matches!(
                                    v.refusal,
                                    None | Some(Refusal::QueueFull | Refusal::Budget)
                                ),
                            }
                    }
                    Some(Prepared::Failed(_)) => false,
                    _ => v.visible || !exact_plan::has_http_scheme(&v.source),
                }
        })
    }
    /// How long until a picture on screen asks again for a download that
    /// failed: a turn is owed then (`turn_due_ms`, `wake_due_ms`).
    pub fn retry_due_in(&self) -> Option<Duration> {
        let now = Instant::now();
        (self.views.values())
            .filter(|v| {
                v.on_screen && v.source_id.is_some() && exact_plan::has_http_scheme(&v.source)
            })
            .filter_map(|v| v.retry_at)
            .min()
            .map(|at| at.saturating_duration_since(now))
    }

    /// Wait only for metadata/integrity; decode capacity never rejects activation.
    pub(crate) fn prepare_metadata(
        &mut self,
        kernel: &Kernel,
        live: &[ViewId],
        timeout: Duration,
    ) -> bool {
        self.decode_enabled = false;
        self.sync(kernel, live);
        let start = Instant::now();
        loop {
            let seen = self.revision();
            self.poll();
            // A URL is not an asset an update vouches for: its download
            // holds nothing back.
            if self.views.values().all(|v| {
                v.source.is_empty()
                    || is_symbol(&v.source)
                    || self.package.serves(&v.source)
                    || exact_plan::has_http_scheme(&v.source)
                    || matches!(
                        v.source_id
                            .as_ref()
                            .and_then(|source| self.backend.prepared(source.id)),
                        Some(Prepared::Ready(_) | Prepared::Failed(_))
                    )
            }) {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            self.pause_wait(
                seen,
                timeout
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(20)),
            );
        }
    }
    pub(crate) fn enable_decode(&mut self) {
        self.decode_enabled = true;
    }

    /// First-commit identities are known before layout supplies decode sizes.
    pub(crate) fn prepare_boot(&mut self, kernel: &Kernel, roots: &[ViewId], scale: f32) {
        self.decode_enabled = false;
        self.boot_visible_only = true;
        let live = kernel.preorder_where(roots, |ty, _| ty == NodeType::Image);
        let live: Vec<_> = live
            .into_iter()
            .filter(|id| {
                kernel
                    .node(*id)
                    .is_some_and(|n| !is_symbol(n.props.str(PropId::ImageSource).unwrap_or("")))
            })
            .collect();
        self.sync_visible(kernel, &live, scale, |_| false);
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn finish_boot(&mut self) {
        self.boot_visible_only = false;
    }
    /// A picture asked for and still loading, which a window being shown
    /// waits for: a canvas's, or a visible image's that shows nothing of its
    /// source yet. Not a picture out of view, nor one that failed.
    pub(crate) fn awaited(&self) -> bool {
        !self.canvas_reads.is_empty()
            || self.views.values().any(|v| {
                v.visible
                    && !v.errored
                    && v.displayed
                    && !v.source.is_empty()
                    && v.symbol_size.is_none()
                    && v.displayed_source != v.source
                    && !self.package.serves(&v.source)
                    && !matches!(v.refusal, Some(Refusal::DecodeFailed))
                    && !matches!(
                        v.source_id
                            .as_ref()
                            .and_then(|s| self.backend.prepared(s.id)),
                        Some(Prepared::Failed(_))
                    )
            })
    }
    /// Poll until `done` holds or `timeout` passes, waiting on the workers
    /// between polls.
    pub(crate) fn wait_until(
        &mut self,
        timeout: Duration,
        mut done: impl FnMut(&Self) -> bool,
    ) -> Vec<Report> {
        let start = Instant::now();
        let mut seen = self.revision();
        let mut reports = self.poll();
        while !done(self) && start.elapsed() < timeout {
            let left = timeout.saturating_sub(start.elapsed());
            self.pause_wait(seen, left.min(Duration::from_millis(20)));
            seen = self.revision();
            reports.extend(self.poll());
        }
        reports
    }
    /// Wait for available work until the deadline, without spinning on capacity.
    pub fn wait(&mut self, timeout: Duration) -> Vec<Report> {
        let start = Instant::now();
        let mut seen = self.revision();
        let mut reports = self.poll();
        while self.pending() && start.elapsed() < timeout {
            self.pause_wait(
                seen,
                timeout
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(20)),
            );
            seen = self.revision();
            reports.extend(self.poll());
        }
        reports
    }
    /// The workers' revision: it moves at every result they publish.
    pub(super) fn revision(&self) -> u64 {
        *self.backend.revision.lock().unwrap()
    }
    /// Wait until the workers publish past `seen` (read before the poll that found nothing
    /// to do), or `duration` passes. A result published between that read and this wait
    /// has already moved the revision, so it is not waited out.
    pub(super) fn pause_wait(&self, seen: u64, duration: Duration) {
        let lock = self.backend.revision.lock().unwrap();
        drop(
            self.backend
                .changed
                .wait_timeout_while(lock, duration, |revision| *revision == seen)
                .unwrap(),
        );
    }
}
