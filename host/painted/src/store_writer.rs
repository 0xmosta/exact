//! The app's store writes, off the thread that commits. A kv or secret write
//! syncs its file and its directory, which took up to 154 ms a commit on an
//! Android emulator while Excord's gateway traffic came in, and a drag got no
//! frames meanwhile. Each commit hands its writes here and goes on; one writer
//! thread writes them as [`StoreWrites::flush`] did on the commit's thread.
//!
//! What a crash can leave is what it could leave before: the writer takes the
//! commits in order, one at a time, each to where the environment said when
//! it was committed and as `flush` wrote it (key by key in name order, each
//! key's file replaced whole), so a commit is never mixed with a later one. A
//! write that fails stays pending and is tried again with the app's next
//! commit, with writes or without, as before; its warning is logged by the
//! app's first commit after it was tried. What is newly at risk is a commit
//! handed over and not yet written when the process dies with no drain (a
//! crash, or a kill while in front): before, its writes were on disk when the
//! commit returned.
//!
//! Reads never wait: the runner's store already holds every value it wrote.
//! The only reads of the files, at a boot (the snapshot and the locked
//! secrets' backend), [`settle`] the writer first, and the activity going to
//! the background, and an orderly exit, [`drain`] it.

use super::system::{store_roots, StoreRoots, StoreWrites};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// One commit's writes for an app, and where they go.
struct Commit {
    app: String,
    roots: StoreRoots,
    writes: Vec<exact_runner::StoreWrite>,
    stamps: Vec<Option<exact_data::secrets::Stamp>>,
}

#[derive(Default)]
struct Queue {
    /// The commits handed over, in order.
    commits: VecDeque<Commit>,
    /// The app whose commit is being written now.
    busy: Option<String>,
    /// Async `storage.fs` end signals waiting to advance `app-revision` off the commit thread.
    storage_ends: usize,
    /// Whether the writer thread is currently finishing queued `storage_ends`.
    busy_storage_ends: bool,
    /// Monotonic failure generation so `drain_clean` retries fresh failures for
    /// an app that already retried an earlier failure.
    next_failure_gen: u64,
    /// The apps with a write that failed and waits to be tried again, mapped to
    /// their latest failed non-empty commit generation.
    pending: BTreeMap<String, u64>,
    /// Each app's warnings not yet logged by one of its commits.
    warnings: BTreeMap<String, Vec<String>>,
    /// Where each app's last commit went: a drain's retry goes there, not
    /// wherever the environment says by then.
    roots: BTreeMap<String, StoreRoots>,
}

impl Queue {
    fn idle(&self) -> bool {
        self.busy.is_none()
            && !self.busy_storage_ends
            && self.commits.is_empty()
            && self.storage_ends == 0
    }
}

struct Writer {
    queue: Mutex<Queue>,
    /// Work came in.
    work: Condvar,
    /// A commit was written.
    written: Condvar,
}

fn writer() -> &'static Writer {
    static WRITER: OnceLock<&'static Writer> = OnceLock::new();
    WRITER.get_or_init(|| {
        crate::snapshot::ensure_storage_observer();
        let writer: &'static Writer = Box::leak(Box::new(Writer {
            queue: Mutex::new(Queue::default()),
            work: Condvar::new(),
            written: Condvar::new(),
        }));
        std::thread::Builder::new()
            .name("exact store".into())
            .spawn(move || write_all(writer))
            .expect("the store writer thread starts");
        writer
    })
}

/// Queue an asynchronous completion of an already-armed `storage.fs` write guard
/// onto the background writer thread so commit-thread callers never block on fsync.
pub(crate) fn queue_widget_storage_end() {
    let writer = writer();
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    queue.storage_ends = queue.storage_ends.saturating_add(1);
    writer.work.notify_one();
}

fn write_all(writer: &'static Writer) {
    // Each app's pending writes, as each host kept them.
    let mut stores: BTreeMap<String, StoreWrites> = BTreeMap::new();
    let mut armed_pending: BTreeSet<String> = BTreeSet::new();
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if queue.storage_ends > 0 {
            let ends = std::mem::take(&mut queue.storage_ends);
            queue.busy_storage_ends = true;
            drop(queue);
            for _ in 0..ends {
                let _ = crate::snapshot::end_widget_store_write(true);
            }
            queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.busy_storage_ends = false;
            writer.written.notify_all();
            continue;
        }
        let Some(commit) = queue.commits.pop_front() else {
            queue = writer.work.wait(queue).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        queue.busy = Some(commit.app.clone());
        drop(queue);
        #[cfg(test)]
        tests::step();
        let store = stores.entry(commit.app.clone()).or_default();
        // Durable receipts (e.g. already-persisted exclusive secret writes) already armed and
        // completed their own WriteGuard; still flush them to clear pending entries without a second bump.
        let mutating = commit.writes.iter().any(|w| !w.durable) || store.pending();
        let mut armed_this = false;
        let mut arm_failed = false;
        let resumed_parked = if mutating && armed_pending.contains(&commit.app) {
            crate::snapshot::resume_parked_widget_store_write();
            true
        } else {
            false
        };
        if mutating && !resumed_parked {
            // Arm store-write-pending on the writer thread strictly BEFORE flushing to disk
            // (never on the commit thread, so frames never wait on widget marker I/O).
            if crate::snapshot::begin_widget_store_write() {
                armed_this = true;
            } else {
                arm_failed = true;
            }
        }
        let (warnings, any_written) = if arm_failed {
            store.enqueue_only(&commit.writes, &commit.stamps);
            (
                vec!["store write deferred: widget state marker could not be armed".into()],
                false,
            )
        } else {
            store.flush_to(&commit.roots, &commit.writes, &commit.stamps)
        };
        let mut pending = arm_failed || store.pending();
        if !arm_failed {
            if pending {
                if any_written {
                    let _ = crate::snapshot::bump_widget_revision_keep_pending();
                }
                if armed_this || resumed_parked {
                    armed_pending.insert(commit.app.clone());
                    crate::snapshot::park_widget_store_write();
                }
            } else {
                let was_armed = armed_this || resumed_parked;
                if resumed_parked {
                    armed_pending.remove(&commit.app);
                }
                if was_armed {
                    if !crate::snapshot::end_widget_store_write(true) {
                        pending = true;
                    }
                } else if commit.writes.is_empty()
                    && crate::snapshot::finish_widget_store_writes_state()
                        == crate::snapshot::WidgetFinish::Failed
                {
                    pending = true;
                }
            }
        }
        #[cfg(test)]
        tests::finished();
        queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
        if !warnings.is_empty() {
            queue
                .warnings
                .entry(commit.app.clone())
                .or_default()
                .extend(warnings);
        }
        if pending {
            if !commit.writes.is_empty() || !queue.pending.contains_key(&commit.app) {
                queue.next_failure_gen = queue.next_failure_gen.wrapping_add(1).max(1);
                let gen = queue.next_failure_gen;
                queue.pending.insert(commit.app, gen);
            }
        } else {
            queue.pending.remove(&commit.app);
        }
        queue.busy = None;
        writer.written.notify_all();
    }
}

/// Queues `app`'s writes (none: a retry of what failed) to `roots`. A retry
/// is queued only when one is owed: the app has a failed write, or a commit
/// of its own still being written (which may fail), and its last queued
/// commit is not already a retry to the same place.
fn queue_commit(
    queue: &mut Queue,
    app: &str,
    roots: StoreRoots,
    writes: Vec<exact_runner::StoreWrite>,
) -> bool {
    if writes.is_empty() {
        let owed = queue.pending.contains_key(app)
            || queue.busy.as_deref() == Some(app)
            || queue.commits.iter().any(|c| c.app == app);
        let waiting = queue
            .commits
            .iter()
            .rev()
            .find(|c| c.app == app)
            .is_some_and(|c| c.writes.is_empty() && c.roots == roots);
        if !owed || waiting {
            return false;
        }
    }
    queue.roots.insert(app.to_string(), roots.clone());
    let stamps = super::system::write_stamps(&roots, &writes);
    queue.commits.push_back(Commit {
        app: app.to_string(),
        roots,
        writes,
        stamps,
    });
    true
}

/// A commit's store writes for app `app_id`, written by the writer thread in
/// turn; the warnings of this app's writes tried since its last commit. A
/// commit with no writes still has a failed write tried again, as before.
pub(super) fn submit(app_id: &str, writes: Vec<exact_runner::StoreWrite>) -> Vec<String> {
    let writer = writer();
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    let warnings = queue.warnings.remove(app_id).unwrap_or_default();
    if queue_commit(&mut queue, app_id, store_roots(app_id), writes) {
        writer.work.notify_one();
    }
    warnings
}

/// The warnings of `app_id`'s writes that no commit of its has logged (an
/// orderly exit's, after its drain).
pub fn take_warnings(app_id: &str) -> Vec<String> {
    let writer = writer();
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    queue.warnings.remove(app_id).unwrap_or_default()
}

/// Waits until every commit handed over is written, at most `timeout`;
/// whether they all were. A write that failed is tried once more first, as a
/// commit would try it, so a failure just before the activity goes to the
/// background is not left for a commit that may never come. Commits handed
/// over while it waits are waited for too; a write that fails again stays
/// pending and does not count. The activity going to the background drains
/// it (`Native.storeDrain`), so a process killed after `onStop` keeps what it
/// committed before `onPause`.
pub fn drain(timeout: Duration) -> bool {
    drain_retrying(timeout, &mut false)
}

/// Like [`drain`], returning `true` only when every queued commit has finished
/// AND no failed store writes or widget revision updates remain pending after
/// each failing app's retry pass. Used by Android `Native.storeDrain` so a
/// failed write or failed revision-marker update stays fail-closed without
/// blocking on idle parked retries.
pub fn drain_clean(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut retried_gens: BTreeMap<String, u64> = BTreeMap::new();
    let all_pending_retried = |retried: &BTreeMap<String, u64>| -> bool {
        let writer = writer();
        let queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.idle()
            && !queue.pending.is_empty()
            && queue
                .pending
                .iter()
                .all(|(app, gen)| retried.get(app) == Some(gen))
    };
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if !drain_retrying_apps(left, &mut retried_gens) || all_pending_retried(&retried_gens) {
            return false;
        }
        if !crate::snapshot::wait_widget_inflight_zero(deadline) {
            return false;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if !drain_retrying_apps(left, &mut retried_gens) || all_pending_retried(&retried_gens) {
            return false;
        }
        match crate::snapshot::finish_widget_store_writes_state() {
            crate::snapshot::WidgetFinish::Clean => {}
            crate::snapshot::WidgetFinish::Failed => return false,
            crate::snapshot::WidgetFinish::RetryHeld => {
                if all_pending_retried(&retried_gens) || Instant::now() >= deadline {
                    return false;
                }
                continue;
            }
            crate::snapshot::WidgetFinish::InFlight => {
                if Instant::now() >= deadline {
                    return false;
                }
                continue;
            }
        }
        let writer = writer();
        let queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.idle() && queue.pending.is_empty() && crate::snapshot::is_widget_state_clean() {
            return true;
        }
        if queue.idle()
            && !queue.pending.is_empty()
            && queue
                .pending
                .iter()
                .all(|(app, gen)| retried_gens.get(app) == Some(gen))
        {
            return false;
        }
        if Instant::now() >= deadline {
            return false;
        }
    }
}

/// [`drain`], its one retry of what failed taken already when `retried`.
fn drain_retrying(timeout: Duration, retried: &mut bool) -> bool {
    let writer = writer();
    let deadline = Instant::now() + timeout;
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if queue.idle() {
            if *retried || queue.pending.is_empty() {
                return true;
            }
            *retried = true;
            let apps: Vec<String> = queue.pending.keys().cloned().collect();
            for app in apps {
                if let Some(roots) = queue.roots.get(&app).cloned() {
                    queue_commit(&mut queue, &app, roots, Vec::new());
                }
            }
            writer.work.notify_one();
            continue;
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        queue = writer
            .written
            .wait_timeout(queue, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// [`drain`], retrying each failed app generation at most once in `retried_gens`.
fn drain_retrying_apps(timeout: Duration, retried_gens: &mut BTreeMap<String, u64>) -> bool {
    let writer = writer();
    let deadline = Instant::now() + timeout;
    let mut queue = writer.queue.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if queue.idle() {
            let apps: Vec<(String, u64)> = queue
                .pending
                .iter()
                .filter(|(app, gen)| retried_gens.get(*app) != Some(*gen))
                .map(|(app, gen)| (app.clone(), *gen))
                .collect();
            if apps.is_empty() {
                return true;
            }
            for (app, gen) in apps {
                retried_gens.insert(app.clone(), gen);
                if let Some(roots) = queue.roots.get(&app).cloned() {
                    queue_commit(&mut queue, &app, roots, Vec::new());
                }
            }
            writer.work.notify_one();
            continue;
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        queue = writer
            .written
            .wait_timeout(queue, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// Waits for every commit handed over to be written, however long, before a
/// boot reads the files: a partly written store is never read. A failed write
/// is tried once more, once in all; said every 5 s it waits.
pub(super) fn settle() {
    let mut retried = false;
    while !drain_retrying(Duration::from_secs(5), &mut retried) {
        eprintln!("exact: waiting for the store's writes before reading it back");
    }
}

#[cfg(test)]
#[path = "store_writer_tests.rs"]
mod tests;
