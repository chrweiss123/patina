// SPDX-License-Identifier: GPL-3.0-or-later
//! News from the system that locks the vault at once: the screen was locked, the machine goes
//! to sleep. Behind [`Signals`], so tests need no bus.
//!
//! The real source listens on D-Bus, read only, on a thread of its own that starts with the
//! first unlock: logind's `Lock` of a session and the screen savers' `ActiveChanged(true)` (see
//! `relay/share/lock.rs`), and logind's `PrepareForSleep(true)`. For the sleep it holds a delay
//! inhibitor lock while a vault is open, so the machine waits (logind gives it five seconds by
//! default) until the app has wiped the key and called [`Signals::sleep_ready`]: the key is not
//! in memory while the machine sleeps. Without a bus nothing is noticed; the idle time, the
//! longest time unlocked and the check of the boot clock after a sleep still apply.

/// What happened since the last [`Signals::take`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalSet {
    pub screen_locked: bool,
    pub suspend: bool,
}

impl SignalSet {
    pub fn any(self) -> bool {
        self.screen_locked || self.suspend
    }
}

pub trait Signals: Send {
    /// What happened since the last call.
    fn take(&mut self) -> SignalSet;
    /// A vault is open (`true`) or not: only while one is open does a sleep wait for the app.
    fn arm(&mut self, open: bool);
    /// The key is wiped: a sleep that waited may go on.
    fn sleep_ready(&mut self);
}

#[cfg(not(any(test, fuzzing)))]
pub use system::System;

#[cfg(not(any(test, fuzzing)))]
mod system {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{SignalSet, Signals};

    /// How long the thread holds back a sleep at most (logind's own limit is 5 s by default).
    const SLEEP_WAIT: Duration = Duration::from_secs(4);

    #[derive(Default)]
    struct Shared {
        screen: AtomicBool,
        suspend: AtomicBool,
        open: AtomicBool,
        ready: AtomicBool,
    }

    /// The D-Bus listener (started once; it runs as long as Patina).
    pub struct System(Arc<Shared>);

    impl System {
        pub fn start() -> System {
            let shared = Arc::new(Shared::default());
            let thread = shared.clone();
            let started = std::thread::Builder::new()
                .name("patina-vault-signals".into())
                .spawn(move || zbus::block_on(listen(thread)));
            if let Err(error) = started {
                log::warn!("the screen lock cannot be watched: {}", error.kind());
            }
            System(shared)
        }
    }

    impl Signals for System {
        fn take(&mut self) -> SignalSet {
            SignalSet {
                screen_locked: self.0.screen.swap(false, Ordering::AcqRel),
                suspend: self.0.suspend.swap(false, Ordering::AcqRel),
            }
        }

        fn arm(&mut self, open: bool) {
            self.0.open.store(open, Ordering::Release);
        }

        fn sleep_ready(&mut self) {
            self.0.ready.store(true, Ordering::Release);
        }
    }

    const RULES: [(bool, &str); 4] = [
        (
            true,
            "type='signal',interface='org.freedesktop.login1.Session',member='Lock'",
        ),
        (
            true,
            "type='signal',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'",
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

    /// A delay lock on sleep; dropping it lets the machine sleep.
    async fn inhibit(system: &zbus::Connection) -> Option<zbus::OwnedFd> {
        let reply = system
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &(
                    "sleep",
                    "Patina",
                    "Wipes the vault key before the machine sleeps",
                    "delay",
                ),
            )
            .await
            .ok()?;
        reply.body().deserialize::<zbus::OwnedFd>().ok()
    }

    async fn listen(shared: Arc<Shared>) {
        use iced::futures::StreamExt;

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
            log::info!("no D-Bus for the screen lock: the vault locks on idle time and age only");
            return;
        }
        let mut inhibitor = match &system {
            Some(conn) => inhibit(conn).await,
            None => None,
        };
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
            let (interface, member) = (interface.as_str(), member.as_str());
            if crate::remote::share::lock::means_locked(interface, member, active) {
                shared.screen.store(true, Ordering::Release);
            }
            if (interface, member) != ("org.freedesktop.login1.Manager", "PrepareForSleep") {
                continue;
            }
            if active == Some(true) {
                // Always noted (quick unlock does not survive a sleep either); the machine
                // waits only while a key is in memory.
                shared.ready.store(false, Ordering::Release);
                shared.suspend.store(true, Ordering::Release);
                if shared.open.load(Ordering::Acquire) {
                    let until = Instant::now() + SLEEP_WAIT;
                    while !shared.ready.load(Ordering::Acquire) && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
                // Lets the machine go to sleep.
                inhibitor = None;
            } else if inhibitor.is_none() {
                // Back from sleep: ready for the next one.
                if let Some(conn) = &system {
                    inhibitor = inhibit(conn).await;
                }
            }
        }
        drop(inhibitor);
    }
}

#[cfg(test)]
pub mod fake {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use super::{SignalSet, Signals};

    /// Signals the test raises.
    #[derive(Clone, Default)]
    pub struct FakeSignals {
        pub screen: Arc<AtomicBool>,
        pub suspend: Arc<AtomicBool>,
        pub armed: Arc<AtomicBool>,
        pub ready: Arc<AtomicBool>,
    }

    impl FakeSignals {
        pub fn screen_lock(&self) {
            self.screen.store(true, Ordering::SeqCst);
        }

        pub fn sleep(&self) {
            self.suspend.store(true, Ordering::SeqCst);
        }
    }

    impl Signals for FakeSignals {
        fn take(&mut self) -> SignalSet {
            SignalSet {
                screen_locked: self.screen.swap(false, Ordering::SeqCst),
                suspend: self.suspend.swap(false, Ordering::SeqCst),
            }
        }

        fn arm(&mut self, open: bool) {
            self.armed.store(open, Ordering::SeqCst);
        }

        fn sleep_ready(&mut self) {
            self.ready.store(true, Ordering::SeqCst);
        }
    }
}
