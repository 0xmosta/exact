//! Wayland window activation via `xdg_activation_v1` (LLP 1133.025, 2026-12-02).
//!
//! Winit 0.30's `Window::focus_window()` is a no-op on Wayland. Newly created
//! windows take an activation token through `WindowAttributesExtStartupNotify`;
//! already-mapped windows bind `xdg_activation_v1` over winit's foreign Wayland
//! display and issue `activate(token, wl_surface)`. Without a token, we fall
//! back to requesting user attention without claiming the compositor focused it.

use smithay_client_toolkit::reexports::{
    client::{
        backend::{Backend, ObjectId},
        globals::{registry_queue_init, GlobalListContents},
        protocol::{wl_registry::WlRegistry, wl_surface::WlSurface},
        Connection, Dispatch, Proxy, QueueHandle,
    },
    protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1},
};
use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
use winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use winit::window::{ActivationToken, UserAttentionType, Window, WindowAttributes};

/// Attach a Wayland activation token to a window being created or recreated.
pub(super) fn apply_creation_token(
    attrs: WindowAttributes,
    token: Option<String>,
) -> WindowAttributes {
    match token.filter(|t| !t.is_empty()) {
        Some(token) => attrs.with_activation_token(ActivationToken::from_raw(token)),
        None => attrs,
    }
}

/// Ask the Wayland compositor to raise an already-mapped window.
/// Uses `xdg_activation_v1.activate` when a valid token is present; otherwise
/// falls back to `request_user_attention`.
pub(super) fn activate_existing_window(window: &Window, token: Option<String>) {
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        if activate_wayland(window, &token) {
            return;
        }
    }
    window.request_user_attention(Some(UserAttentionType::Informational));
    window.focus_window();
}

struct ActivationDispatch;

impl Dispatch<WlRegistry, GlobalListContents> for ActivationDispatch {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationV1, ()> for ActivationDispatch {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[allow(unsafe_code)]
fn activate_wayland(window: &Window, token: &str) -> bool {
    let Ok(display_handle) = window.display_handle() else {
        return false;
    };
    let Ok(window_handle) = window.window_handle() else {
        return false;
    };
    let RawDisplayHandle::Wayland(display) = display_handle.as_raw() else {
        return false;
    };
    let RawWindowHandle::Wayland(surface) = window_handle.as_raw() else {
        return false;
    };
    // The borrowed Window outlives this call; no foreign handle escapes.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let Ok(surface_id) =
        (unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) })
    else {
        return false;
    };
    let connection = Connection::from_backend(backend);
    let Ok(wl_surface) = WlSurface::from_id(&connection, surface_id) else {
        return false;
    };
    let Ok((globals, queue)) = registry_queue_init::<ActivationDispatch>(&connection) else {
        return false;
    };
    let Ok(activation) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ()) else {
        return false;
    };
    activation.activate(token.to_owned(), &wl_surface);
    activation.destroy();
    let _ = connection.flush();
    true
}
