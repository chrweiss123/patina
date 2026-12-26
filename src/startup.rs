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

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;

use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use iced::Task;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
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

/// What activating a window needs on the window's own Wayland connection: a private event
/// queue with the registry and the bound `xdg_activation_v1`.
struct Activator {
    connection: Connection,
    queue: EventQueue<Ignore>,
    activation: XdgActivationV1,
    /// Holds the registry, which has no destructor request.
    _globals: GlobalList,
}

thread_local! {
    /// The [`Activator`] of the display windows are activated on (the event loop's thread).
    static ACTIVATOR: RefCell<Option<(usize, &'static mut Activator)>> = const { RefCell::new(None) };
}

/// The value kept in `slot` for `key`, made by `make` the first time. It is kept for the life
/// of the process: every later call with the same key gets the same one, so a window opened by
/// a later start does not add a registry and an event queue each time. A value for another key
/// is replaced, never dropped (a registry cannot be destroyed, and dropping its queue would
/// leave it without one).
fn kept_for<'a, T, E>(
    slot: &'a mut Option<(usize, &'static mut T)>,
    key: usize,
    make: impl FnOnce() -> Result<T, E>,
) -> Result<&'a mut T, E> {
    if !matches!(slot, Some((kept, _)) if *kept == key) {
        *slot = Some((key, Box::leak(Box::new(make()?))));
    }
    match slot {
        Some((_, value)) => Ok(&mut **value),
        None => unreachable!("filled above"),
    }
}

/// Sends `xdg_activation_v1.activate(token, surface)` over the window's own
/// Wayland connection, on a separate event queue (made once per display, see [`kept_for`]).
///
/// # Safety
/// `display` must be the live `wl_display` and `surface` a live `wl_surface` of it.
unsafe fn activate_wayland(
    display: NonNull<c_void>,
    surface: NonNull<c_void>,
    token: String,
) -> Result<(), Box<dyn std::error::Error>> {
    ACTIVATOR.with_borrow_mut(|slot| {
        let make = || -> Result<Activator, Box<dyn std::error::Error>> {
            // SAFETY: see the function's contract; the display outlives the process's windows,
            // and the same display is kept with it.
            let connection = Connection::from_backend(unsafe {
                Backend::from_foreign_display(display.as_ptr().cast())
            });
            let (globals, queue) = registry_queue_init::<Ignore>(&connection)?;
            let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ())?;
            Ok(Activator {
                connection,
                queue,
                activation,
                _globals: globals,
            })
        };
        let activator = kept_for(slot, display.as_ptr().addr(), make)?;
        // SAFETY: the pointer is the window's `wl_surface`, alive while the window is.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) }?;
        let surface = WlSurface::from_id(&activator.connection, id)?;
        activator.activation.activate(token, &surface);
        // Also takes the registry's events that came in since the last activation.
        activator.queue.roundtrip(&mut Ignore)?;
        Ok(())
    })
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
    fn the_activation_state_is_made_once_per_display() {
        let mut slot = None;
        let mut made = 0;
        for _ in 0..5 {
            let value = kept_for(&mut slot, 1, || {
                made += 1;
                Ok::<_, ()>(made)
            })
            .unwrap();
            assert_eq!(*value, 1);
        }
        assert_eq!(made, 1, "one registry and queue for every activation");
        // A failure keeps nothing: the next call tries again.
        let mut empty: Option<(usize, &'static mut u32)> = None;
        assert_eq!(
            kept_for(&mut empty, 1, || Err("no compositor")),
            Err("no compositor")
        );
        assert!(empty.is_none());
        assert_eq!(
            kept_for(&mut empty, 1, || Ok::<_, ()>(7)).map(|v| *v),
            Ok(7)
        );
        // Another display gets its own.
        assert_eq!(*kept_for(&mut slot, 2, || Ok::<_, ()>(9)).unwrap(), 9);
        assert_eq!(*kept_for(&mut slot, 2, || Ok::<_, ()>(10)).unwrap(), 9);
    }

    #[test]
    fn the_token_is_used_once() {
        *TOKEN.lock().unwrap() = Some("token".to_owned());
        assert_eq!(take_token().as_deref(), Some("token"));
        assert_eq!(take_token(), None);
    }
}
