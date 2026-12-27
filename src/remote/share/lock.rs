// SPDX-License-Identifier: GPL-3.0-or-later
//! Notices that the screen was locked, so guests stop watching at once (see `Hub::end_guests`).
//!
//! A thread listens on D-Bus, read only: on the system bus for logind's `Lock` signal of a
//! session (`org.freedesktop.login1.Session`), on the session bus for `ActiveChanged(true)` of
//! the screen saver (`org.freedesktop.ScreenSaver`: KDE, Xfce and others;
//! `org.gnome.ScreenSaver`: GNOME). Any of them counts: a lock of another session on the same
//! machine also ends the guests' access (the safe side). Without a bus nothing is noticed; the
//! idle limit and the end of each grant still apply.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The listening thread's news; it starts once and runs as long as Patina.
pub struct Watcher {
    locked: Arc<AtomicBool>,
}

impl Watcher {
    #[cfg_attr(test, allow(dead_code, reason = "tests inject the flag, never D-Bus"))]
    pub fn start() -> Watcher {
        let locked = Arc::new(AtomicBool::new(false));
        let flag = locked.clone();
        let started = std::thread::Builder::new()
            .name("patina-lock-watch".into())
            .spawn(move || zbus::block_on(listen(flag)));
        if let Err(error) = started {
            log::warn!("the screen lock cannot be watched: {}", error.kind());
        }
        Watcher { locked }
    }

    /// Whether the screen was locked since the last call.
    pub fn take(&self) -> bool {
        self.locked.swap(false, Ordering::AcqRel)
    }

    #[cfg(test)]
    pub fn for_tests() -> (Watcher, Arc<AtomicBool>) {
        let locked = Arc::new(AtomicBool::new(false));
        (
            Watcher {
                locked: locked.clone(),
            },
            locked,
        )
    }
}

/// Whether a signal means "the screen is locked now".
pub fn means_locked(interface: &str, member: &str, active: Option<bool>) -> bool {
    match (interface, member) {
        ("org.freedesktop.login1.Session", "Lock") => true,
        ("org.freedesktop.ScreenSaver" | "org.gnome.ScreenSaver", "ActiveChanged") => {
            active == Some(true)
        }
        _ => false,
    }
}

#[cfg_attr(test, allow(dead_code, reason = "tests inject the flag, never D-Bus"))]
async fn listen(locked: Arc<AtomicBool>) {
    use iced::futures::StreamExt;

    const RULES: [(bool, &str); 3] = [
        (
            true,
            "type='signal',interface='org.freedesktop.login1.Session',member='Lock'",
        ),
        (
            false,
            "type='signal',interface='org.freedesktop.ScreenSaver',member='ActiveChanged'",
        ),
        (
            false,
            "type='signal',interface='org.gnome.ScreenSaver',member='ActiveChanged'",
        ),
    ];
    let system = zbus::Connection::system().await.ok();
    let session = zbus::Connection::session().await.ok();
    let mut streams = Vec::new();
    for (on_system, rule) in RULES {
        let Some(conn) = (if on_system { &system } else { &session }) else {
            continue;
        };
        if let Ok(stream) = zbus::MessageStream::for_match_rule(rule, conn, None).await {
            streams.push(stream);
        }
    }
    if streams.is_empty() {
        log::info!("no D-Bus for the screen lock: guests end on idle and expiry only");
        return;
    }
    let mut all = iced::futures::stream::select_all(streams);
    while let Some(message) = all.next().await {
        let Ok(message) = message else {
            continue;
        };
        let header = message.header();
        let (Some(interface), Some(member)) = (header.interface(), header.member()) else {
            continue;
        };
        let active = message.body().deserialize::<bool>().ok();
        if means_locked(interface.as_str(), member.as_str(), active) {
            locked.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_signals_are_recognised() {
        assert!(means_locked("org.freedesktop.login1.Session", "Lock", None));
        assert!(means_locked(
            "org.gnome.ScreenSaver",
            "ActiveChanged",
            Some(true)
        ));
        assert!(means_locked(
            "org.freedesktop.ScreenSaver",
            "ActiveChanged",
            Some(true)
        ));
        assert!(!means_locked(
            "org.freedesktop.ScreenSaver",
            "ActiveChanged",
            Some(false)
        ));
        assert!(!means_locked(
            "org.freedesktop.login1.Session",
            "Unlock",
            None
        ));
        assert!(!means_locked("org.example.Other", "Lock", None));
        let (watcher, flag) = Watcher::for_tests();
        assert!(!watcher.take());
        flag.store(true, Ordering::Release);
        assert!(watcher.take() && !watcher.take());
    }
}
