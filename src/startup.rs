// SPDX-License-Identifier: GPL-3.0-or-later
//! Completes the launcher's startup notification once the window exists.
//!
//! A launcher that starts Patina with startup notification (GNOME with an older
//! cached `.desktop` entry, `gtk-launch`, other launchers that ignore
//! `StartupNotify=false`) passes an xdg-activation token in
//! `XDG_ACTIVATION_TOKEN`. The desktop shows a busy cursor until the window
//! hands that token back with `xdg_activation_v1.activate`. iced does not pass
//! the token on to winit, and the variable is removed early so shells do not
//! inherit it; so Patina keeps it here and activates its window itself.
//!
//! X11 needs nothing extra: the window manager ends the sequence when a window
//! with the matching `WM_CLASS` (= `StartupWMClass` = application ID) maps.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;

use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use iced::Task;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};

/// Variable through which the launcher hands over the token (Wayland).
pub(crate) const TOKEN_ENV: &str = "XDG_ACTIVATION_TOKEN";
/// Tokens are short opaque strings; anything longer is not passed on.
const MAX_TOKEN_LEN: usize = 512;

/// Whether the window system is Wayland (it decides where windows go, whether they stay on
/// top and which one gets the focus).
pub fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
}

/// The token for Patina's own window, until it has been used.
static TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// Keeps the launcher's activation token. Call before the startup variables are
/// removed from the environment (`session::clear_startup_env`).
pub fn remember_token() {
    let token = std::env::var(TOKEN_ENV)
        .ok()
        .filter(|token| valid_token(token));
    *TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = token;
}

pub(crate) fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN_LEN && !token.chars().any(char::is_control)
}

fn take_token() -> Option<String> {
    TOKEN.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Hands the token back for the window `id` (the first one), which ends the startup
/// notification. Does nothing without a token or outside Wayland.
pub fn finish_for<T: Send + 'static>(id: iced::window::Id) -> Task<T> {
    if TOKEN.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return Task::none();
    }
    iced::window::run(id, activate).discard()
}

fn activate(window: &dyn iced::window::Window) {
    let Some(token) = take_token() else { return };
    activate_token(window, token);
}

/// Hands `token` (the activation token of a later start of Patina, see `instance.rs`) to the
/// window `id`, which lets it take the focus on Wayland; on X11 the window asks for the focus.
pub fn activate_with<T: Send + 'static>(id: iced::window::Id, token: String) -> Task<T> {
    Task::batch([
        iced::window::run(id, move |window| activate_token(window, token)).discard(),
        iced::window::gain_focus(id),
    ])
}

fn activate_token(window: &dyn iced::window::Window, token: String) {
    let (Ok(display), Ok(handle)) = (window.display_handle(), window.window_handle()) else {
        return;
    };
    if let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) =
        (display.as_raw(), handle.as_raw())
    {
        // SAFETY: both pointers come from the live window, and this runs on the
        // event-loop thread while iced holds that window.
        let _ = unsafe { activate_wayland(display.display, surface.surface, token) };
    }
}

/// Dispatch target for the private event queue; no events are of interest.
struct Ignore;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Ignore {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationV1, ()> for Ignore {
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

/// Sends `xdg_activation_v1.activate(token, surface)` over the window's own
/// Wayland connection, on a separate event queue.
///
/// # Safety
/// `display` must be the live `wl_display` and `surface` a live `wl_surface` of it.
unsafe fn activate_wayland(
    display: NonNull<c_void>,
    surface: NonNull<c_void>,
    token: String,
) -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: see the function's contract; the display outlives this call.
    let connection =
        Connection::from_backend(unsafe { Backend::from_foreign_display(display.as_ptr().cast()) });
    let (globals, mut queue) = registry_queue_init::<Ignore>(&connection)?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ())?;
    // SAFETY: the pointer is the window's `wl_surface`, alive while the window is.
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) }?;
    let surface = WlSurface::from_id(&connection, id)?;
    activation.activate(token, &surface);
    activation.destroy();
    queue.roundtrip(&mut Ignore)?;
    // The registry has no destructor request; dropping the queue would leave it
    // without one. Keep this tiny connection state for the life of the process.
    std::mem::forget((globals, queue));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plausible_tokens_are_kept() {
        assert!(valid_token("866cb226-566b-494e-88e2-8e47f068af30_TIME0"));
        assert!(valid_token("gnome-shell/Patina/5649-0-host_TIME45804"));
        assert!(!valid_token(""));
        assert!(!valid_token("a\nb"));
        assert!(!valid_token(&"x".repeat(MAX_TOKEN_LEN + 1)));
    }

    #[test]
    fn the_token_is_used_once() {
        *TOKEN.lock().unwrap() = Some("token".to_owned());
        assert_eq!(take_token().as_deref(), Some("token"));
        assert_eq!(take_token(), None);
    }
}
