//! A widget entry without a presenter (LLP 1126.003 D8): the entry's own
//! plan booted at one size, laid out by the kernel with this host's text,
//! and walked into the tree Android's `RemoteViews` draw (D2, `tree.rs`);
//! and the entry's refresh, run as Apple's extension runs it (LLP 1126 D3).
//!
//! The render endows no I/O, reads no store or secret, opens no delivery
//! and installs no presenter, painter, executor or hatch. Only the refresh
//! reads: the store as the app left it, and its requests through this
//! host's executor.

mod jni;
mod ota;
#[cfg(test)]
mod tests;
mod tree;

pub use ota::{
    load_delivered_cohort, load_delivered_cohort_with_deadline, load_delivered_plan,
    load_delivered_plan_with_deadline, read_confined, read_verified_ota_asset,
    read_verified_ota_asset_with_deadline, BakedUpdates, DeliveredCohort, DeliveredPlan,
    MAX_CONFINED_BYTES,
};

use crate::text::{Measurer, Shared, TextEngine};
use exact_kernel::{Kernel, Offer};
use exact_plan::Plan;
use exact_runner::{DataSource, Runner};
use std::path::Path;
use std::time::{Duration, Instant};

/// One widget entry's input: its plan (the bake's `plans/<kind>.plan`), its
/// kind, and the props and configuration a host supplies. Either left out
/// keeps what the bake compiled in: the row's preview, the defaults.
#[derive(Clone, Copy)]
pub struct Entry<'a> {
    /// The entry's plan.
    pub plan: &'a [u8],
    /// The row's `kind`.
    pub kind: &'a str,
    /// The props, JSON of the row's props shape.
    pub props: Option<&'a [u8]>,
    /// A placement's chosen configuration, JSON.
    pub configuration: Option<&'a [u8]>,
}

/// The longest a refresh may take, boot included: WidgetKit's, which
/// Android takes too (LLP 1126.003 D5).
pub const REFRESH_BUDGET: Duration = Duration::from_millis(900);

/// The root font size a font scale of 1 gives, as the reader's (`presenter::device`).
const ROOT_FONT_SIZE: f64 = 16.0;

/// An entry booted and laid out at one size.
pub struct Session<D: DataSource> {
    runner: Runner<D>,
    text: Shared,
}

impl<D: DataSource> Session<D> {
    /// Boot `entry` at `size` (points, Android's dp) at `now` (ms since
    /// the epoch) under `font_scale`, with `assets` the app's asset
    /// directory (its declared faces and pictures), and lay it out. The
    /// viewer's locale and zone are the process's (`zone::launch_place`).
    pub fn boot(
        entry: Entry<'_>,
        data: D,
        assets: &Path,
        size: (f32, f32),
        now: f64,
        font_scale: f32,
    ) -> Result<Self, String> {
        Self::boot_with_assets(
            entry,
            data,
            &crate::image::Assets::embedded(assets.to_path_buf()),
            size,
            now,
            font_scale,
            None,
            None,
        )
    }

    fn boot_with_assets(
        entry: Entry<'_>,
        data: D,
        assets: &crate::image::Assets,
        size: (f32, f32),
        now: f64,
        font_scale: f32,
        locale: Option<&str>,
        time_zone: Option<&str>,
    ) -> Result<Self, String> {
        let plan = Plan::decode_snapshot(entry.plan, entry.kind)
            .map_err(|e| format!("widget {}: plan: {e:?}", entry.kind))?;
        let carried = exact_runner::entry::slots(&plan, entry.props, entry.configuration)?;
        link_grammars();
        let text = TextEngine::shared_for_assets(&plan, assets);
        if let Some(reason) = assets.take_refusal() {
            return Err(if reason.ends_with(" timed out") {
                "widget render timed out".into()
            } else {
                "delivered cohort unavailable".into()
            });
        }
        let kernel = Kernel::new(Box::new(Measurer(text.clone())));
        let launch = exact_runner::time::Launch {
            time: Some(exact_runner::time::WallTime {
                epoch_at_zero: now,
                utc_offset: crate::zone::local_offset_minutes(),
            }),
            place: resolve_snapshot_place(locale, time_zone),
            ..exact_runner::time::Launch::NONE
        };
        let mut runner = exact_runner::time::launching_with(launch, || {
            Runner::boot_carrying(
                plan,
                data,
                kernel,
                &carried,
                exact_runner::Viewport::sized(size.0 as f64, size.1 as f64),
                "/",
            )
        })
        .map_err(|e| format!("widget {}: boot: {e:?}", entry.kind))?;
        if font_scale.is_finite() && font_scale > 0.0 && font_scale != 1.0 {
            runner
                .set_root_font_size(ROOT_FONT_SIZE * f64::from(font_scale))
                .map_err(|e| format!("widget {}: font scale: {e:?}", entry.kind))?;
        }
        for root in runner.roots() {
            runner
                .kernel_mut()
                .compute_layout(root, Offer::definite(size.0, size.1))
                .map_err(|e| format!("widget {}: layout: {e:?}", entry.kind))?;
        }
        Ok(Session { runner, text })
    }

    /// The laid-out entry as D2's snapshot tree, JSON.
    pub fn tree(&self) -> serde_json::Value {
        tree::walk(
            self.runner.kernel(),
            self.runner.plan(),
            &self.runner.roots(),
            &self.text,
        )
    }
}

/// Render `entry` at each of `sizes` at `now`: `{"appId"?, "sizes": [{"width",
/// "height", "root"}]}`.
pub fn render<D: DataSource>(
    entry: Entry<'_>,
    data: impl Fn() -> D,
    assets: &Path,
    sizes: &[(f32, f32)],
    now: f64,
    font_scale: f32,
) -> Result<String, String> {
    render_with_assets(
        entry,
        data,
        &crate::image::Assets::embedded(assets.to_path_buf()),
        sizes,
        now,
        font_scale,
    )
}

/// Render `entry` at each of `sizes` at `now` using an explicit asset resolver
/// (e.g. a cryptographically verified OTA cohort's [`DeliveredPlan::assets`]).
pub fn render_with_assets<D: DataSource>(
    entry: Entry<'_>,
    data: impl Fn() -> D,
    assets: &crate::image::Assets,
    sizes: &[(f32, f32)],
    now: f64,
    font_scale: f32,
) -> Result<String, String> {
    render_with_assets_deadline(
        entry, data, assets, sizes, now, font_scale, None, None, None,
    )
}

/// Resolve the snapshot runner's viewer place, honoring explicit host overrides (such as an Android
/// per-app locale or live `TimeZone` change in `:widgets`) while validating each field independently.
pub(crate) fn resolve_snapshot_place(
    locale: Option<&str>,
    time_zone: Option<&str>,
) -> Option<exact_runner::time::Place> {
    let mut place = crate::zone::launch_place(|key| std::env::var(key).ok()).ok()?;
    if let Some(loc) = locale.map(str::trim).filter(|s| !s.is_empty()) {
        let prev_locale = std::mem::replace(&mut place.locale, loc.to_string());
        let prev_format = std::mem::take(&mut place.format_locale);
        if place.validate().is_err() {
            place.locale = prev_locale;
            place.format_locale = prev_format;
        }
    }
    if let Some(tz) = time_zone.map(str::trim).filter(|s| !s.is_empty()) {
        let prev_tz = std::mem::replace(&mut place.time_zone, tz.to_string());
        if place.validate().is_err() {
            place.time_zone = prev_tz;
        }
    }
    Some(place)
}

/// Render `entry` at each of `sizes` within an optional `deadline`, aborting
/// cleanly between size variants or before serialization so a slow layout never
/// holds the sole Android widget worker past its broadcast budget.
#[allow(clippy::too_many_arguments)]
pub fn render_with_assets_deadline<D: DataSource>(
    entry: Entry<'_>,
    data: impl Fn() -> D,
    assets: &crate::image::Assets,
    sizes: &[(f32, f32)],
    now: f64,
    font_scale: f32,
    deadline: Option<Instant>,
    locale: Option<&str>,
    time_zone: Option<&str>,
) -> Result<String, String> {
    let mut out = Vec::with_capacity(sizes.len());
    let mut app_id = String::new();
    for &(width, height) in sizes {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("widget render timed out".into());
        }
        let session = Session::boot_with_assets(
            entry,
            data(),
            assets,
            (width, height),
            now,
            font_scale,
            locale,
            time_zone,
        )?;
        if app_id.is_empty() && !session.runner.plan().app_id.is_empty() {
            app_id.clone_from(&session.runner.plan().app_id);
        }
        out.push(serde_json::json!({ "width": width, "height": height, "root": session.tree() }));
    }
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err("widget render timed out".into());
    }
    let mut envelope = serde_json::Map::new();
    if !app_id.is_empty() {
        envelope.insert("appId".into(), app_id.into());
    }
    envelope.insert("sizes".into(), serde_json::Value::Array(out));
    Ok(serde_json::Value::Object(envelope).to_string())
}

/// A failure as the JSON a widget call answers: `{"error": "…"}`.
pub fn error_json(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

/// Bytes aligned as Hermes bytecode must be (`widgets_jni!`'s `app.hbc`).
#[repr(C, align(16))]
pub struct Aligned<B: ?Sized>(pub B);

/// The entry's TypeScript module, as its bake paired it with the entry's
/// plan (`app.module.json`'s receipt and `app.hbc`).
#[derive(Clone, Copy)]
pub struct Module<'a> {
    /// `app.module.json`.
    pub receipt: &'a str,
    /// `app.hbc`.
    pub bytecode: &'a [u8],
}

/// Run the entry's refresh at `now` (ms since the epoch) within `deadline`:
/// the timeline its refresh function returns, JSON (`[{date, props}]`). A
/// configured widget's refresh receives `entry.configuration`, or its defaults.
pub fn timeline<D: DataSource>(
    entry: Entry<'_>,
    data: D,
    module: Option<Module<'_>>,
    now: f64,
    deadline: Instant,
) -> Result<String, String> {
    if Instant::now() >= deadline {
        return Err("widget refresh timed out".into());
    }
    let plan = Plan::decode_snapshot(entry.plan, entry.kind)
        .map_err(|e| format!("widget {}: plan: {e:?}", entry.kind))?;
    link_grammars();
    let kernel = Kernel::new(Box::new(exact_kernel::MonospaceMeasurer::default()));
    let mut runner = Runner::boot(
        plan,
        data,
        kernel,
        // The refresh lays nothing out; a viewport must still be valid.
        exact_runner::Viewport::sized(1.0, 1.0),
        "/",
    )
    .map_err(|e| format!("widget {}: boot: {e:?}", entry.kind))?;
    let encoded = runner.plan().encode();
    let kind = runner.plan().snapshot_entry.clone();
    let data = runner.data();
    data.prepare_snapshot(
        module.map(|m| exact_runner::SnapshotModule {
            receipt: m.receipt,
            bytecode: m.bytecode,
            plan: &encoded,
            kind: &kind,
        }),
        deadline,
    )
    .map_err(|e| format!("snapshot module: {e:?}"))?;
    let app = data.app_id().to_owned();
    let grants = data.grants().to_owned();
    let roots = crate::picker::app_dirs(&app)
        .map_err(|e| format!("snapshot storage: {e:?}"))?
        .map(|(roots, _)| roots);
    if let Some([data_root, cache, temporary]) = roots.clone() {
        data.configure_storage(data_root, cache, temporary)
            .map_err(|e| format!("snapshot storage: {e:?}"))?;
    }
    // The module may run past the deadline in one step: its interrupt ends it.
    let interrupt = data.interrupt();
    let (cancel, wait) = std::sync::mpsc::channel::<()>();
    let watchdog = interrupt.map(|interrupt| {
        std::thread::spawn(move || {
            if wait
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .is_err()
            {
                interrupt.trigger();
            }
        })
    });
    // The store as the app left it, read only: a refresh writes nothing
    // (LLP 1126 D3, stage 1).
    let (snapshot, _) = crate::host::system::store_read(&app, &grants, false).unwrap_or_default();
    let mut executor: Option<crate::executor::Executor> = None;
    let result = runner.snapshot_timeline(
        now,
        entry.configuration,
        snapshot,
        deadline,
        |mut request, work| {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("widget refresh timed out".into());
            }
            let executor = executor.get_or_insert_with(|| {
                let executor = crate::executor::Executor::start(&grants);
                if let Some(roots) = roots.clone() {
                    executor.set_app_roots(roots);
                }
                executor
            });
            if request.continuation.is_none() {
                let ms = remaining.as_millis().clamp(1, u32::MAX as u128) as u32;
                request.timeout_ms = Some(request.timeout_ms.map_or(ms, |own| own.min(ms)));
            }
            let class = if work.is_none() && request.is_plain_http() {
                exact_runner::RequestClass::Read
            } else {
                exact_runner::RequestClass::Ordered
            };
            executor.run(
                exact_runner::RequestOut {
                    completion: None,
                    class,
                    ticket: 1,
                    target: "widget refresh".into(),
                    request,
                    forced: false,
                },
                work,
            )?;
            loop {
                executor.begin_pump();
                if let Some((_, outcome, _)) = executor.drain().into_iter().next() {
                    return Ok(outcome);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    executor.forget(|_| false);
                    return Err("widget refresh timed out".into());
                }
                wait_readable(executor, remaining);
            }
        },
    );
    drop(executor);
    let _ = cancel.send(());
    if let Some(watchdog) = watchdog {
        let _ = watchdog.join();
    }
    result
}

/// Wait until the executor's wake is readable or `limit` passes.
#[cfg(unix)]
fn wait_readable(executor: &crate::executor::Executor, limit: Duration) {
    let mut fd = libc::pollfd {
        fd: executor.fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = limit.as_millis().clamp(1, i32::MAX as u128) as i32;
    // SAFETY: one valid pollfd, for the call's duration.
    #[allow(unsafe_code)]
    unsafe {
        libc::poll(&mut fd, 1, ms);
    }
}

#[cfg(not(unix))]
fn wait_readable(_: &crate::executor::Executor, limit: Duration) {
    std::thread::sleep(limit.min(Duration::from_millis(2)));
}

/// What every boot of this host links (`Host::boot_decoded`): the grammars
/// a style row may need, and the colours this host draws (sRGB).
fn link_grammars() {
    exact_kernel::style::wide::set_available(exact_color::Wide::in_srgb);
    exact_kernel::style::link_backdrop_filter();
    exact_kernel::style::link_segments();
    exact_kernel::style::link_wide_colors();
    exact_kernel::timeline::link();
}

struct WidgetMarkerState {
    inflight: usize,
    retry_held: usize,
    dirty: bool,
}

static WIDGET_STATE_LOCK: std::sync::Mutex<WidgetMarkerState> =
    std::sync::Mutex::new(WidgetMarkerState {
        inflight: 0,
        retry_held: 0,
        dirty: false,
    });
static WIDGET_STATE_CV: std::sync::Condvar = std::sync::Condvar::new();
static WIDGET_REV_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static WIDGET_STATE_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

const WIDGET_WRITE_PENDING_FILE: &str = "store-write-pending";
const WIDGET_REVISION_FILE: &str = "app-revision";

/// Record the process's widget state directory directly in Rust (safe under ARM
/// translation where `Os.setenv` and the native library may have separate libc
/// environments) and ensure the `exact_data::storage` write observer is active.
#[doc(hidden)]
pub fn set_widget_state_dir(dir: &str) {
    if !dir.is_empty() {
        *WIDGET_STATE_DIR.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(std::path::PathBuf::from(dir));
        ensure_storage_observer();
    }
}

/// Public macro support for `canvas_jni_extensions!`: arm pre-mutation widget
/// invalidation before opening a writable `app:/` descriptor in Kotlin.
/// Returns `1` when armed, `0` when widget state is unconfigured (widgetless APK),
/// or `-1` when arming failed and the write must be refused.
#[doc(hidden)]
pub fn widget_storage_write_begin() -> i32 {
    if widget_state_dir().is_none() {
        return 0;
    }
    ensure_storage_observer();
    if begin_widget_store_write() {
        1
    } else {
        -1
    }
}

/// Public macro support for `canvas_jni_extensions!`: release an armed
/// descriptor-write widget guard asynchronously via `store_writer`.
#[doc(hidden)]
pub fn widget_storage_write_end() {
    crate::host::store_writer::queue_widget_storage_end();
}

fn widget_state_dir() -> Option<std::path::PathBuf> {
    if let Some(dir) = WIDGET_STATE_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Some(dir);
    }
    let path = std::env::var_os("EXACT_WIDGET_STATE_DIR")?;
    if path.is_empty() {
        return None;
    }
    Some(std::path::PathBuf::from(path))
}

fn unique_revision_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::Ordering;
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = WIDGET_REV_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut rand_bytes = [0u8; 16];
    #[cfg(unix)]
    let got_urandom = {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut rand_bytes))
            .is_ok()
    };
    #[cfg(not(unix))]
    let got_urandom = false;
    if !got_urandom {
        let mut h1 = std::collections::hash_map::RandomState::new().build_hasher();
        h1.write_u128(nanos);
        h1.write_u64(seq);
        h1.write_u32(std::process::id());
        let a = h1.finish().to_le_bytes();
        let mut h2 = std::collections::hash_map::RandomState::new().build_hasher();
        h2.write_u64(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let b = h2.finish().to_le_bytes();
        rand_bytes[..8].copy_from_slice(&a);
        rand_bytes[8..].copy_from_slice(&b);
    }
    let mut hex = String::with_capacity(32);
    for b in rand_bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("{nanos}-{seq}-{hex}")
}

fn stage_widget_temp(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    sync: bool,
) -> Result<std::path::PathBuf, ()> {
    use std::io::Write;
    if std::fs::create_dir_all(dir).is_err() {
        return Err(());
    }
    let tmp = dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        WIDGET_REV_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let wrote = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        if sync {
            f.sync_all()?;
        }
        Ok(())
    });
    if wrote.is_ok() {
        Ok(tmp)
    } else {
        let _ = std::fs::remove_file(&tmp);
        Err(())
    }
}

fn commit_widget_staged(dir: &Path, name: &str, staged: Result<std::path::PathBuf, ()>) -> bool {
    let target = dir.join(name);
    let fail_closed = || {
        // Truncate/create a 0-byte marker rather than deleting it: `:widgets` parses a present
        // 0-byte file as `null` (fail-closed) instead of treating a missing file as uninitialized
        // and minting a fresh revision token.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&target);
    };
    if let Ok(tmp) = staged {
        if std::fs::rename(&tmp, &target).is_ok() {
            return true;
        }
        let _ = std::fs::remove_file(&tmp);
    }
    eprintln!("exact: failed to write widget state file {name}");
    fail_closed();
    false
}

/// Ensure at least one fail-closed on-disk guard is active (`store-write-pending`
/// exists OR `app-revision` is confirmed 0 bytes on disk). Returns `false` when
/// neither guard could be written, so callers can refuse to mutate store/storage.
fn ensure_pending_marker_fail_closed(dir: &Path) -> bool {
    let _ = std::fs::create_dir_all(dir);
    let pending_path = dir.join(WIDGET_WRITE_PENDING_FILE);
    let rev_path = dir.join(WIDGET_REVISION_FILE);
    let pending_ok = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&pending_path)
        .is_ok()
        && pending_path.exists();
    let rev_truncated = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&rev_path)
        .is_ok()
        && std::fs::metadata(&rev_path).is_ok_and(|m| m.len() == 0);
    pending_ok || rev_truncated
}

fn remove_write_pending(dir: &Path) -> bool {
    match std::fs::remove_file(dir.join(WIDGET_WRITE_PENDING_FILE)) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

/// Register the process-wide `exact_data::storage` pre/post mutation observer so
/// `storage.fs` mutations in Rust (`exact-data-host`) and JS (`exact-js`) arm
/// `store-write-pending` BEFORE touching disk.
pub(crate) fn ensure_storage_observer() {
    exact_data::storage::register_write_observer(exact_data::storage::WriteObserver {
        begin: begin_widget_store_write,
        end: end_widget_store_write,
        end_async: crate::host::store_writer::queue_widget_storage_end,
    });
}

/// Invalidate widgets BEFORE mutating store, secret, or `storage.fs` state on
/// disk: records a `store-write-pending` marker while the write is in flight so
/// any crash, timeout, or background wake leaves widgets fail-closed until the
/// mutation finishes durably and advances `app-revision`.
///
/// Returns `false` when neither `store-write-pending` nor a 0-byte `app-revision`
/// could be established on disk; callers MUST refuse to mutate disk on `false`.
pub(crate) fn begin_widget_store_write() -> bool {
    let Some(dir) = widget_state_dir() else {
        return true;
    };
    let token = unique_revision_token();
    // Stage temp outside WIDGET_STATE_LOCK without fsync: pending-marker visibility
    // survives process crash via kernel VFS, and a 0-byte file on power loss is fail-closed.
    let staged = stage_widget_temp(&dir, WIDGET_WRITE_PENDING_FILE, token.as_bytes(), false);
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = dir.join(WIDGET_WRITE_PENDING_FILE);
    let ok = match staged {
        Ok(tmp) => {
            if std::fs::rename(&tmp, &target).is_ok() {
                true
            } else {
                let _ = std::fs::remove_file(&tmp);
                false
            }
        }
        Err(()) => false,
    };
    if ok {
        state.inflight = state.inflight.saturating_add(1);
        return true;
    }
    if ensure_pending_marker_fail_closed(&dir) {
        state.inflight = state.inflight.saturating_add(1);
        state.dirty = true;
        true
    } else {
        state.dirty = true;
        false
    }
}

/// Move an armed store write from active `inflight` into idle `retry_held`
/// when `store_writer` parks a failed write for later retry: keeps
/// `store-write-pending` on disk and marks `dirty`, without blocking
/// `wait_widget_inflight_zero` on an idle parked retry.
pub(crate) fn park_widget_store_write() {
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    state.inflight = state.inflight.saturating_sub(1);
    state.retry_held = state.retry_held.saturating_add(1);
    state.dirty = true;
    if state.inflight == 0 {
        WIDGET_STATE_CV.notify_all();
    }
}

/// Move a previously parked store write back from `retry_held` into active
/// `inflight` when `store_writer` begins retrying that app's pending writes.
pub(crate) fn resume_parked_widget_store_write() {
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    state.retry_held = state.retry_held.saturating_sub(1);
    state.inflight = state.inflight.saturating_add(1);
}

/// Complete one in-flight store, secret, or `storage.fs` mutation paired with
/// [`begin_widget_store_write`]. Only once all in-flight and parked retry writes
/// finish cleanly does this advance `app-revision` and remove `store-write-pending`;
/// failures keep `store-write-pending` on disk (fail-closed) and mark dirty.
pub(crate) fn end_widget_store_write(succeeded: bool) -> bool {
    let dir_opt = widget_state_dir();
    let token = unique_revision_token();
    // Stage and sync the replacement `app-revision` outside WIDGET_STATE_LOCK so
    // lock holders never block on flash fsync.
    let staged = if succeeded {
        dir_opt
            .as_ref()
            .map(|dir| stage_widget_temp(dir, WIDGET_REVISION_FILE, token.as_bytes(), true))
    } else {
        None
    };
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    state.inflight = state.inflight.saturating_sub(1);
    if state.inflight == 0 {
        WIDGET_STATE_CV.notify_all();
    }
    let Some(dir) = dir_opt else {
        if !succeeded {
            state.dirty = true;
            return false;
        }
        if state.inflight == 0 && state.retry_held == 0 {
            state.dirty = false;
        }
        return true;
    };
    if !succeeded {
        if let Some(Ok(tmp)) = staged {
            let _ = std::fs::remove_file(&tmp);
        }
        state.dirty = true;
        ensure_pending_marker_fail_closed(&dir);
        return false;
    }
    if state.inflight > 0 || state.retry_held > 0 {
        if let Some(Ok(tmp)) = staged {
            let _ = std::fs::remove_file(&tmp);
        }
        return true;
    }
    let staged = staged.unwrap_or(Err(()));
    if commit_widget_staged(&dir, WIDGET_REVISION_FILE, staged) && remove_write_pending(&dir) {
        state.dirty = false;
        true
    } else {
        state.dirty = true;
        ensure_pending_marker_fail_closed(&dir);
        false
    }
}

/// Advance `app-revision` while intentionally keeping `store-write-pending` on
/// disk (e.g. partial batch success where another key still waits to retry).
pub(crate) fn bump_widget_revision_keep_pending() -> bool {
    let Some(dir) = widget_state_dir() else {
        return true;
    };
    let token = unique_revision_token();
    let staged_rev = stage_widget_temp(&dir, WIDGET_REVISION_FILE, token.as_bytes(), true);
    let pending_path = dir.join(WIDGET_WRITE_PENDING_FILE);
    let staged_pending = (!pending_path.exists())
        .then(|| stage_widget_temp(&dir, WIDGET_WRITE_PENDING_FILE, token.as_bytes(), false));
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Never replace a 0-byte fallback `app-revision` with a non-empty token unless
    // `store-write-pending` is on disk keeping widgets fail-closed for remaining retries.
    if !pending_path.exists() {
        let pending_ok = match staged_pending {
            Some(Ok(tmp)) => {
                if std::fs::rename(&tmp, &pending_path).is_ok() {
                    true
                } else {
                    let _ = std::fs::remove_file(&tmp);
                    false
                }
            }
            _ => false,
        };
        if !pending_ok {
            if let Ok(tmp) = staged_rev {
                let _ = std::fs::remove_file(&tmp);
            }
            state.dirty = true;
            ensure_pending_marker_fail_closed(&dir);
            return false;
        }
    } else if let Some(Ok(tmp)) = staged_pending {
        let _ = std::fs::remove_file(&tmp);
    }
    let ok = commit_widget_staged(&dir, WIDGET_REVISION_FILE, staged_rev);
    if !ok {
        state.dirty = true;
    }
    ok
}

fn widget_dir_needs_repair(dir: &Path) -> bool {
    let pending_exists = dir.join(WIDGET_WRITE_PENDING_FILE).exists();
    let rev_empty = std::fs::metadata(dir.join(WIDGET_REVISION_FILE)).is_ok_and(|m| m.len() == 0);
    pending_exists || rev_empty
}

/// Wait until all active store, secret, or `storage.fs` write guards finish or `deadline` passes.
pub(crate) fn wait_widget_inflight_zero(deadline: Instant) -> bool {
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    while state.inflight > 0 {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        state = WIDGET_STATE_CV
            .wait_timeout(state, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    true
}

/// Non-mutating cleanliness check called under `writer.queue` in `store_writer::drain_clean`.
pub(crate) fn is_widget_state_clean() -> bool {
    let state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if state.inflight > 0 || state.retry_held > 0 || state.dirty {
        return false;
    }
    let Some(dir) = widget_state_dir() else {
        return true;
    };
    !widget_dir_needs_repair(&dir)
}

/// Outcome of attempting to finalize pending widget store/revision markers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WidgetFinish {
    /// No writes in flight and markers are clean on disk.
    Clean,
    /// Another store/secret/`storage.fs` write guard is currently active.
    InFlight,
    /// At least one app has a parked failed store write awaiting retry.
    RetryHeld,
    /// Advancing `app-revision` or removing `store-write-pending` failed on disk.
    Failed,
}

/// Called by `store_writer::drain_clean` and empty retry commits: returns
/// [`WidgetFinish::Clean`] only when no store or secret writes remain in flight
/// or parked for retry, no dirty marker retry is owed, no leftover
/// `store-write-pending` remains, and `app-revision` is not a stranded 0-byte
/// file (advancing `app-revision` before clearing pending).
pub(crate) fn finish_widget_store_writes_state() -> WidgetFinish {
    let dir = {
        let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if state.inflight > 0 {
            return WidgetFinish::InFlight;
        }
        if state.retry_held > 0 {
            return WidgetFinish::RetryHeld;
        }
        let Some(dir) = widget_state_dir() else {
            state.dirty = false;
            return WidgetFinish::Clean;
        };
        if !state.dirty && !widget_dir_needs_repair(&dir) {
            return WidgetFinish::Clean;
        }
        dir
    };
    let token = unique_revision_token();
    let staged = stage_widget_temp(&dir, WIDGET_REVISION_FILE, token.as_bytes(), true);
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if state.inflight > 0 {
        if let Ok(tmp) = staged {
            let _ = std::fs::remove_file(&tmp);
        }
        return WidgetFinish::InFlight;
    }
    if state.retry_held > 0 {
        if let Ok(tmp) = staged {
            let _ = std::fs::remove_file(&tmp);
        }
        return WidgetFinish::RetryHeld;
    }
    if commit_widget_staged(&dir, WIDGET_REVISION_FILE, staged) && remove_write_pending(&dir) {
        state.dirty = false;
        WidgetFinish::Clean
    } else {
        state.dirty = true;
        ensure_pending_marker_fail_closed(&dir);
        WidgetFinish::Failed
    }
}

/// Record a store/storage/secret persistence event in `dir`: writes a fresh,
/// globally unique non-repeating `app-revision` token so `:widgets` expires
/// older cached timelines and never collides after marker loss or corruption.
#[cfg(test)]
pub(crate) fn note_widget_store_write_in(dir: &Path) -> bool {
    let token = unique_revision_token();
    let staged = stage_widget_temp(dir, WIDGET_REVISION_FILE, token.as_bytes(), true);
    let _guard = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    commit_widget_staged(dir, WIDGET_REVISION_FILE, staged)
}

/// Record that the app persisted a store, secret, or `storage.fs` mutation
/// readable by widget refreshes. Returns `true` if updated or unconfigured.
#[cfg(test)]
pub(crate) fn note_widget_store_write() -> bool {
    let Some(dir) = widget_state_dir() else {
        let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        state.dirty = false;
        return true;
    };
    let token = unique_revision_token();
    let staged = stage_widget_temp(&dir, WIDGET_REVISION_FILE, token.as_bytes(), true);
    let mut state = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if state.inflight > 0 {
        if let Ok(tmp) = staged {
            let _ = std::fs::remove_file(&tmp);
        }
        state.dirty = true;
        return false;
    }
    let ok = commit_widget_staged(&dir, WIDGET_REVISION_FILE, staged) && remove_write_pending(&dir);
    state.dirty = !ok;
    ok
}

/// Publish the verified delivered generation directory to `dir/generation.json`
/// (skipping rewrites when unchanged), or remove it when reverting to embedded.
pub(crate) fn publish_widget_generation_in(dir: &Path, generation_dir: Option<&Path>, apk: &str) {
    let target = dir.join("generation.json");
    match generation_dir {
        Some(gen_dir) => {
            let payload = serde_json::json!({
                "dir": gen_dir.to_string_lossy(),
                "apk": apk,
            })
            .to_string();
            let staged = stage_widget_temp(dir, "generation.json", payload.as_bytes(), true);
            let _guard = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if std::fs::read_to_string(&target).ok().as_deref() == Some(payload.as_str()) {
                if let Ok(tmp) = staged {
                    let _ = std::fs::remove_file(&tmp);
                }
                return;
            }
            let _ = commit_widget_staged(dir, "generation.json", staged);
        }
        None => {
            let _guard = WIDGET_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if target.exists() {
                let _ = std::fs::remove_file(&target);
            }
        }
    }
}

/// Publish the blessed delivered generation directory to `:widgets`, or clear
/// it when rolling back to the embedded APK cohort.
pub(crate) fn publish_widget_generation(generation_dir: Option<&Path>) {
    let Some(dir) = widget_state_dir() else {
        return;
    };
    let apk = std::env::var("EXACT_WIDGET_APK_COHORT").unwrap_or_default();
    publish_widget_generation_in(&dir, generation_dir, &apk);
}
