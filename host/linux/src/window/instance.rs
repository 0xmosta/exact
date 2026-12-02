//! Single-instance handoff for `keepRunning` Linux desktop apps via standard
//! `org.freedesktop.Application` over the session D-Bus (LLP 1133.025, 2026-12-02).
//!
//! The first instance registers `/…` implementing `org.freedesktop.Application`
//! and claims its well-known bus name with `DoNotQueue`. Any later launch finds
//! the bus name already owned, calls `Activate` (or `Open` when launched with
//! URIs/paths) carrying its `XDG_ACTIVATION_TOKEN`, and exits cleanly so a
//! hidden `keepRunning` app is always reachable from the dock or app launcher
//! — including on stock GNOME where no StatusNotifierWatcher runs.

use super::spec::normalize_token;
use super::tray_wire::{dbus_app_id, dbus_app_object_path};
use super::Event;
use futures_lite::future;
use std::collections::HashMap;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{interface, Connection};

const HANDOFF_TIMEOUT: Duration = Duration::from_secs(5);

/// Result of attempting to claim the app's single-instance bus name.
pub(super) enum ClaimOutcome {
    /// This process owns the bus name and serves `org.freedesktop.Application`.
    Primary(SingleInstance),
    /// Another instance answered `Activate`/`Open`; this launch should exit 0.
    HandedOff,
    /// Another instance owns the bus name but failed to answer within the timeout.
    Busy,
    /// No session D-Bus is available; continue as a standalone window.
    NoBus,
}

/// Keeps the `org.freedesktop.Application` D-Bus registration alive until drop.
pub(super) struct SingleInstance {
    stop: Option<async_channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct ApplicationObject {
    proxy: EventLoopProxy<Event>,
}

#[interface(name = "org.freedesktop.Application")]
impl ApplicationObject {
    fn activate(&self, platform_data: HashMap<String, OwnedValue>) {
        let token = extract_platform_token(&platform_data);
        let _ = self.proxy.send_event(Event::InstanceActivate {
            token,
            uris: Vec::new(),
        });
    }

    fn open(&self, uris: Vec<String>, platform_data: HashMap<String, OwnedValue>) {
        let token = extract_platform_token(&platform_data);
        let _ = self
            .proxy
            .send_event(Event::InstanceActivate { token, uris });
    }

    fn activate_action(
        &self,
        action_name: String,
        _parameter: Vec<OwnedValue>,
        platform_data: HashMap<String, OwnedValue>,
    ) {
        let token = extract_platform_token(&platform_data);
        let uris = (!action_name.is_empty())
            .then_some(action_name)
            .into_iter()
            .collect();
        let _ = self
            .proxy
            .send_event(Event::InstanceActivate { token, uris });
    }
}

fn extract_platform_token(platform_data: &HashMap<String, OwnedValue>) -> Option<String> {
    for key in ["activation-token", "desktop-startup-id"] {
        if let Some(value) = platform_data.get(key) {
            if let Ok(text) = <&str>::try_from(value) {
                if let Some(clean) = normalize_token(Some(text)) {
                    return Some(clean);
                }
            }
        }
    }
    None
}

/// Collect positional launch arguments / `EXACT_LAUNCH_URL` to hand off to an
/// already-running instance.
pub(super) fn launch_uris() -> Vec<String> {
    let mut uris: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.is_empty() && !arg.starts_with('-'))
        .collect();
    if let Ok(url) = std::env::var("EXACT_LAUNCH_URL") {
        if !url.is_empty() && !uris.contains(&url) {
            uris.push(url);
        }
    }
    uris
}

/// Claim `org.freedesktop.Application` for `app_id`, or hand off to the running instance.
pub(super) fn claim(
    app_id: &str,
    uris: Vec<String>,
    startup_token: Option<String>,
    proxy: EventLoopProxy<Event>,
) -> ClaimOutcome {
    let bus_name = dbus_app_id(app_id);
    let path = dbus_app_object_path(&bus_name);
    let (ready_tx, ready_rx) =
        mpsc::sync_channel::<Result<Option<async_channel::Sender<()>>, bool>>(1);
    let bus_name_thread = bus_name.clone();
    let thread = match std::thread::Builder::new()
        .name("exact-linux-instance".into())
        .spawn(move || {
            async_io::block_on(run_instance(
                bus_name_thread,
                path,
                uris,
                startup_token,
                proxy,
                ready_tx,
            ));
        }) {
        Ok(handle) => handle,
        Err(_) => return ClaimOutcome::NoBus,
    };
    match ready_rx.recv() {
        Ok(Ok(Some(stop))) => ClaimOutcome::Primary(SingleInstance {
            stop: Some(stop),
            thread: Some(thread),
        }),
        Ok(Ok(None)) => {
            let _ = thread.join();
            ClaimOutcome::HandedOff
        }
        Ok(Err(true)) => {
            let _ = thread.join();
            ClaimOutcome::Busy
        }
        Ok(Err(false)) | Err(_) => {
            let _ = thread.join();
            ClaimOutcome::NoBus
        }
    }
}

async fn run_instance(
    bus_name: String,
    path: String,
    uris: Vec<String>,
    startup_token: Option<String>,
    proxy: EventLoopProxy<Event>,
    ready_tx: mpsc::SyncSender<Result<Option<async_channel::Sender<()>>, bool>>,
) {
    let Ok(conn) = Connection::session().await else {
        let _ = ready_tx.send(Err(false));
        return;
    };
    if conn
        .object_server()
        .at(path.as_str(), ApplicationObject { proxy })
        .await
        .is_err()
    {
        let _ = ready_tx.send(Err(false));
        return;
    }
    let reply = match conn
        .request_name_with_flags(bus_name.as_str(), RequestNameFlags::DoNotQueue.into())
        .await
    {
        Ok(reply) => reply,
        Err(_) => {
            let _ = ready_tx.send(Err(false));
            return;
        }
    };
    match reply {
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {
            let (stop_tx, stop_rx) = async_channel::bounded::<()>(1);
            let _ = ready_tx.send(Ok(Some(stop_tx)));
            let _ = stop_rx.recv().await;
        }
        RequestNameReply::Exists | RequestNameReply::InQueue => {
            let mut platform_data: HashMap<&str, Value<'_>> = HashMap::new();
            if let Some(ref token) = startup_token {
                platform_data.insert("activation-token", Value::from(token.as_str()));
                platform_data.insert("desktop-startup-id", Value::from(token.as_str()));
            }
            let call = async {
                if uris.is_empty() {
                    conn.call_method(
                        Some(bus_name.as_str()),
                        path.as_str(),
                        Some("org.freedesktop.Application"),
                        "Activate",
                        &(platform_data,),
                    )
                    .await
                } else {
                    conn.call_method(
                        Some(bus_name.as_str()),
                        path.as_str(),
                        Some("org.freedesktop.Application"),
                        "Open",
                        &(uris, platform_data),
                    )
                    .await
                }
            };
            let timeout = async {
                async_io::Timer::after(HANDOFF_TIMEOUT).await;
                Err(zbus::Error::Failure(
                    "timed out waiting for running instance".into(),
                ))
            };
            match future::or(call, timeout).await {
                Ok(_) => {
                    let _ = ready_tx.send(Ok(None));
                }
                Err(error) => {
                    eprintln!("exact: {bus_name} is running and did not answer: {error}");
                    let _ = ready_tx.send(Err(true));
                }
            }
        }
    }
}
