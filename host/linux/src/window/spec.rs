//! Wayland desktop window specification and lifecycle state (LLP 1133.025,
//! 2026-12-02). Pure Rust so the state machine, receipt parsing, token expiry,
//! and presenter page-visibility transitions are unit-tested on macOS too.

use exact_painted::Presenter;
use exact_runner::DataSource;
use std::time::{Duration, Instant};

/// Activation tokens received from a panel (`ProvideXdgActivationToken`) or
/// launcher (`org.freedesktop.Application.Activate`) expire after five seconds
/// if unused, matching typical Wayland compositor token lifetimes.
pub(crate) const ACTIVATION_TOKEN_TTL: Duration = Duration::from_secs(5);

/// Refusal logged when an app calls `hideWindow()` without `keepRunning`.
pub(crate) const HIDE_WINDOW_REFUSED: &str = "hideWindow refused: the app ends without its window; it keeps running with host.linux.window.keepRunning";

/// The `host.linux.window` specification embedded in `compat.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WindowSpec {
    /// Initial logical width, overridden by `EXACT_SIZE`.
    pub(crate) width: Option<f32>,
    /// Initial logical height, overridden by `EXACT_SIZE`.
    pub(crate) height: Option<f32>,
    /// Minimum logical width.
    pub(crate) min_width: Option<f32>,
    /// Minimum logical height.
    pub(crate) min_height: Option<f32>,
    /// Whether closing the window hides it while the session keeps running.
    pub(crate) keep_running: bool,
}

impl WindowSpec {
    /// Parse `compat.embedded.window` produced by `bake/src/receipt.rs`.
    pub(crate) fn from_receipt(receipt: &serde_json::Value) -> Self {
        let Some(window) = receipt
            .pointer("/embedded/window")
            .and_then(serde_json::Value::as_object)
        else {
            return Self::default();
        };
        let positive = |key: &str| {
            window
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v as f32)
        };
        Self {
            width: positive("width"),
            height: positive("height"),
            min_width: positive("minWidth"),
            min_height: positive("minHeight"),
            keep_running: window
                .get("keepRunning")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        }
    }

    /// Initial logical window size. `EXACT_SIZE` wins over manifest defaults;
    /// otherwise manifest bounds apply and are clamped up to any minimums.
    pub(crate) fn initial_size(&self, fallback: (f32, f32), exact_size_set: bool) -> (f32, f32) {
        if exact_size_set {
            return fallback;
        }
        let mut width = self.width.unwrap_or(fallback.0);
        let mut height = self.height.unwrap_or(fallback.1);
        if let Some(min_w) = self.min_width {
            width = width.max(min_w);
        }
        if let Some(min_h) = self.min_height {
            height = height.max(min_h);
        }
        (width, height)
    }

    /// Minimum logical inner size for winit when either minimum is declared.
    pub(crate) fn min_size(&self) -> Option<(f32, f32)> {
        (self.min_width.is_some() || self.min_height.is_some()).then_some((
            self.min_width.unwrap_or(0.0),
            self.min_height.unwrap_or(0.0),
        ))
    }
}

/// Normalize an activation token from environment or D-Bus `platform_data`.
pub(crate) fn normalize_token(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Extract the best startup activation token from `XDG_ACTIVATION_TOKEN` or
/// `DESKTOP_STARTUP_ID`.
pub(crate) fn extract_startup_token(
    xdg: Option<&str>,
    desktop_startup: Option<&str>,
) -> Option<String> {
    normalize_token(xdg).or_else(|| normalize_token(desktop_startup))
}

/// Read the launch activation token once and remove both startup notification
/// variables from the process environment so child processes (e.g. shells)
/// never inherit a stale token.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn take_startup_activation_token() -> Option<String> {
    let xdg = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    let desktop = std::env::var("DESKTOP_STARTUP_ID").ok();
    std::env::remove_var("XDG_ACTIVATION_TOKEN");
    std::env::remove_var("DESKTOP_STARTUP_ID");
    extract_startup_token(xdg.as_deref(), desktop.as_deref())
}

/// Single-use, short-lived Wayland activation token.
#[derive(Default)]
pub(crate) struct PendingToken {
    slot: Option<(String, Instant)>,
}

impl PendingToken {
    /// Store a fresh token, replacing any older unused one. Empty tokens are ignored.
    pub(crate) fn store(&mut self, token: &str, now: Instant) {
        if let Some(clean) = normalize_token(Some(token)) {
            self.slot = Some((clean, now));
        }
    }

    /// Consume the token if it has not expired.
    pub(crate) fn take(&mut self, now: Instant) -> Option<String> {
        let (token, at) = self.slot.take()?;
        (now.saturating_duration_since(at) <= ACTIVATION_TOKEN_TTL).then_some(token)
    }

    /// Discard any unused token (for example, after hiding the window).
    pub(crate) fn clear(&mut self) {
        self.slot = None;
    }
}

/// What a `WindowEvent::CloseRequested` should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseAction {
    /// Destroy the Wayland surface and keep the session running (`keepRunning`).
    Hide,
    /// Ask `beforeunload`; exit if not vetoed.
    AskBeforeUnload,
    /// Exit immediately without asking `beforeunload` again (`close()` or already ending).
    Exit,
}

/// What a Contract `hideWindow()` command should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HideAction {
    /// Destroy the current Wayland surface and put the page away.
    Hide,
    /// The window is already hidden; no-op.
    AlreadyHidden,
    /// Refused because closing ends the app; log the message to the journal.
    Refused(&'static str),
}

/// Pure lifecycle state shared by the Wayland event loop and unit tests.
pub(crate) struct LifecycleState<W: Copy + Eq> {
    /// Whether user close and `hideWindow()` keep the session running.
    pub(crate) keep_running: bool,
    /// Whether the Wayland surface is intentionally hidden.
    pub(crate) hidden: bool,
    /// Whether the app called `close()` directly.
    pub(crate) closing: bool,
    /// Whether teardown has begun.
    pub(crate) ended: bool,
    /// Surface id intentionally dropped to hide; its `Destroyed` event must not exit.
    withdrawn: Option<W>,
    /// Last logical size remembered across hide/recreate.
    pub(crate) last_logical_size: Option<(f32, f32)>,
    /// Pending single-use activation token from tray or launcher handoff.
    pub(crate) pending_token: PendingToken,
}

impl<W: Copy + Eq> LifecycleState<W> {
    /// Create lifecycle state for a Wayland session.
    pub(crate) fn new(keep_running: bool, initial_size: (f32, f32)) -> Self {
        Self {
            keep_running,
            hidden: false,
            closing: false,
            ended: false,
            withdrawn: None,
            last_logical_size: Some(initial_size),
            pending_token: PendingToken::default(),
        }
    }

    /// Decide how to handle `WindowEvent::CloseRequested`.
    pub(crate) fn on_close_requested(&self) -> CloseAction {
        if self.ended || self.closing {
            return CloseAction::Exit;
        }
        if self.keep_running {
            CloseAction::Hide
        } else {
            CloseAction::AskBeforeUnload
        }
    }

    /// Decide how to handle `hideWindow()`.
    pub(crate) fn on_hide_window(&self) -> HideAction {
        if !self.keep_running {
            return HideAction::Refused(HIDE_WINDOW_REFUSED);
        }
        if self.hidden {
            HideAction::AlreadyHidden
        } else {
            HideAction::Hide
        }
    }

    /// Record that `window_id` was intentionally dropped to hide the window.
    pub(crate) fn mark_hidden(&mut self, window_id: W, logical_size: (f32, f32)) {
        self.hidden = true;
        self.withdrawn = Some(window_id);
        if logical_size.0 > 0.0 && logical_size.1 > 0.0 {
            self.last_logical_size = Some(logical_size);
        }
        self.pending_token.clear();
    }

    /// Record that a fresh window surface has been created.
    pub(crate) fn mark_shown(&mut self) {
        self.hidden = false;
        self.withdrawn = None;
    }

    /// Record an explicit app `close()`.
    pub(crate) fn mark_closing(&mut self) {
        self.closing = true;
    }

    /// Handle `WindowEvent::Destroyed`. Returns `true` when the event loop
    /// should exit, or `false` when `window_id` was intentionally withdrawn.
    pub(crate) fn on_window_destroyed(&mut self, window_id: W) -> bool {
        if self.withdrawn == Some(window_id) {
            self.withdrawn = None;
            return false;
        }
        !self.hidden
    }

    /// Begin teardown once; returns `true` only on the first call.
    pub(crate) fn begin_end(&mut self) -> bool {
        !std::mem::replace(&mut self.ended, true)
    }

    /// Logical size to open the recreated window at.
    pub(crate) fn reopen_size(&self, fallback: (f32, f32)) -> (f32, f32) {
        self.last_logical_size.unwrap_or(fallback)
    }
}

/// Tell the presenter that this is a desktop session whose hidden window is
/// still running for the person, not a mobile background wake (LLP 1133.025
/// D11 item 7).
pub(crate) fn apply_initial_desktop_page<D: DataSource>(
    presenter: &mut Presenter<D>,
) -> Option<String> {
    let mut page = presenter.host().runner().page();
    page.background = Some(false);
    presenter.set_page(page)
}

/// Put the page away when the Wayland window is hidden under `keepRunning`,
/// matching `host/windows/src/window/lifecycle.rs`.
pub(crate) fn apply_hide_page<D: DataSource>(presenter: &mut Presenter<D>) -> Option<String> {
    let mut page = presenter.host().runner().page();
    page.hidden = true;
    page.persisted = true;
    page.background = Some(false);
    let error = presenter.set_page(page);
    presenter.surface_lifecycle(true, true);
    presenter.update_foreground(false);
    error
}

/// Restore the page when the Wayland window is recreated and shown again.
pub(crate) fn apply_show_page<D: DataSource>(
    presenter: &mut Presenter<D>,
    focused: bool,
) -> Option<String> {
    let mut page = presenter.host().runner().page();
    page.hidden = false;
    if std::mem::take(&mut page.persisted) {
        page.restores = page.restores.wrapping_add(1);
    }
    page.background = Some(false);
    let error = presenter.set_page(page);
    presenter.surface_lifecycle(false, !focused);
    presenter.repaint();
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use exact_painted::app::{boot_presenter, Config};
    use serde_json::json;

    #[test]
    fn window_spec_parses_all_five_keys_and_respects_exact_size_override() {
        let receipt = json!({
            "embedded": {
                "window": {
                    "width": 960,
                    "height": 640,
                    "minWidth": 480,
                    "minHeight": 320,
                    "keepRunning": true
                }
            }
        });
        let spec = WindowSpec::from_receipt(&receipt);
        assert_eq!(spec.width, Some(960.0));
        assert_eq!(spec.height, Some(640.0));
        assert_eq!(spec.min_width, Some(480.0));
        assert_eq!(spec.min_height, Some(320.0));
        assert!(spec.keep_running);
        assert_eq!(spec.initial_size((420.0, 860.0), false), (960.0, 640.0));
        assert_eq!(spec.initial_size((1024.0, 768.0), true), (1024.0, 768.0));
        assert_eq!(spec.min_size(), Some((480.0, 320.0)));

        let clamped = WindowSpec {
            width: Some(300.0),
            height: Some(200.0),
            min_width: Some(500.0),
            min_height: Some(400.0),
            keep_running: false,
        };
        assert_eq!(clamped.initial_size((420.0, 860.0), false), (500.0, 400.0));

        let empty = WindowSpec::from_receipt(&json!({}));
        assert_eq!(empty, WindowSpec::default());
        assert_eq!(empty.initial_size((420.0, 860.0), false), (420.0, 860.0));
        assert_eq!(empty.min_size(), None);
    }

    #[test]
    fn lifecycle_state_enforces_keep_running_close_hide_and_withdrawn_destroyed_guard() {
        let mut standard = LifecycleState::<u32>::new(false, (800.0, 600.0));
        assert_eq!(standard.on_close_requested(), CloseAction::AskBeforeUnload);
        assert_eq!(
            standard.on_hide_window(),
            HideAction::Refused(HIDE_WINDOW_REFUSED)
        );
        assert!(standard.on_window_destroyed(1));

        let mut resident = LifecycleState::<u32>::new(true, (800.0, 600.0));
        assert_eq!(resident.on_close_requested(), CloseAction::Hide);
        assert_eq!(resident.on_hide_window(), HideAction::Hide);

        // Hide surface #1 at a resized size; its async Destroyed must not exit.
        resident.mark_hidden(1, (1100.0, 720.0));
        assert!(resident.hidden);
        assert_eq!(resident.on_hide_window(), HideAction::AlreadyHidden);
        assert!(!resident.on_window_destroyed(1));
        assert_eq!(resident.reopen_size((800.0, 600.0)), (1100.0, 720.0));

        // Recreated surface #2 is live; an unexpected Destroyed exits.
        resident.mark_shown();
        assert!(!resident.hidden);
        assert!(resident.on_window_destroyed(2));

        // Explicit close() bypasses keepRunning hide.
        resident.mark_closing();
        assert_eq!(resident.on_close_requested(), CloseAction::Exit);
        assert!(resident.begin_end());
        assert!(!resident.begin_end());
    }

    #[test]
    fn pending_token_is_single_use_and_expires_after_ttl() {
        let t0 = Instant::now();
        let mut pending = PendingToken::default();
        pending.store("   ", t0);
        assert_eq!(pending.take(t0), None);

        pending.store("tok-1", t0);
        assert_eq!(
            pending.take(t0 + Duration::from_secs(1)),
            Some("tok-1".to_owned())
        );
        assert_eq!(pending.take(t0 + Duration::from_secs(1)), None);

        pending.store("tok-expired", t0);
        assert_eq!(
            pending.take(t0 + ACTIVATION_TOKEN_TTL + Duration::from_millis(1)),
            None
        );

        assert_eq!(
            extract_startup_token(Some("xdg-tok"), Some("x11-tok")),
            Some("xdg-tok".to_owned())
        );
        assert_eq!(
            extract_startup_token(Some(""), Some("x11-tok")),
            Some("x11-tok".to_owned())
        );
        assert_eq!(extract_startup_token(None, Some("  ")), None);
    }

    #[test]
    fn presenter_page_lifecycle_tracks_hidden_persisted_restores_and_timers() {
        let source = r#"shape Page
  visibilityState: string
  persisted: bool
  restores: number
component App
  resource page = exactPage() as shape Page
  state ticks = 0
  action tick
    ticks = ticks + 1
  task beat mount
    every(50, tick)
  view
    text `${page.visibilityState}:${page.persisted}:${page.restores}:${ticks}` testId="status"
"#;
        let plan = contract::compile(source).expect("compile contract");
        let baked = plan.encode();
        let mut config = Config::from_env(&baked, "{}");
        let (mut presenter, warning) =
            boot_presenter::<()>(&mut config, (640.0, 480.0)).expect("boot presenter");
        assert!(warning.is_none(), "unexpected warning: {warning:?}");

        assert_eq!(apply_initial_desktop_page(&mut presenter), None);
        assert!(!presenter.host().runner().page().hidden);
        assert_eq!(presenter.host().runner().page().background, Some(false));
        assert_eq!(presenter.host().runner().page().restores, 0);

        // Hide under keepRunning: page becomes hidden + persisted, still foreground-desktop.
        assert_eq!(apply_hide_page(&mut presenter), None);
        let hidden_page = presenter.host().runner().page();
        assert!(hidden_page.hidden);
        assert!(hidden_page.persisted);
        assert_eq!(hidden_page.background, Some(false));

        // Timers continue firing while hidden.
        assert_eq!(presenter.advance(120.0), None);
        let due = presenter.turn_due_ms(120.0);
        assert!(due.is_some(), "hidden session must still schedule timers");

        // Reopen window: page becomes visible, persisted clears, restores increments.
        assert_eq!(apply_show_page(&mut presenter, true), None);
        let shown_page = presenter.host().runner().page();
        assert!(!shown_page.hidden);
        assert!(!shown_page.persisted);
        assert_eq!(shown_page.restores, 1);

        // Second hide/show cycle increments restores again.
        assert_eq!(apply_hide_page(&mut presenter), None);
        assert_eq!(apply_show_page(&mut presenter, true), None);
        assert_eq!(presenter.host().runner().page().restores, 2);
    }
}
