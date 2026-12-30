// SPDX-License-Identifier: GPL-3.0-or-later
//! When the vault locks itself: after an idle time (`[secrets] lock_after_minutes`) and when
//! the screen locks.
//!
//! The idle time is measured on `CLOCK_BOOTTIME`, which keeps counting while the machine
//! sleeps: a laptop that slept longer than the idle time finds the vault locked on its next
//! check. The screen lock comes from D-Bus (logind's `Lock` of a session and the screen
//! savers' `ActiveChanged(true)`, see `remote/share/lock.rs`), behind [`ScreenLock`] so tests
//! need no bus.

use std::time::Duration;

/// A point on `CLOCK_BOOTTIME` (monotonic, counts suspend).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BootTime(Duration);

impl BootTime {
    pub fn now() -> BootTime {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes into the struct; CLOCK_BOOTTIME exists since Linux 2.6.39.
        let ok = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } == 0;
        if !ok {
            // Not expected; the monotonic clock of std then (it stops during suspend).
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            return BootTime(START.get_or_init(std::time::Instant::now).elapsed());
        }
        BootTime(Duration::new(
            u64::try_from(ts.tv_sec).unwrap_or(0),
            u32::try_from(ts.tv_nsec).unwrap_or(0),
        ))
    }

    /// How long after `earlier` this is (zero if it is not later).
    pub fn since(self, earlier: BootTime) -> Duration {
        self.0.saturating_sub(earlier.0)
    }

    #[cfg(test)]
    pub fn from_secs(secs: u64) -> BootTime {
        BootTime(Duration::from_secs(secs))
    }
}

/// News of the screen lock.
pub trait ScreenLock: Send {
    /// Whether the screen was locked since the last call.
    fn locked_since_last(&mut self) -> bool;
}

// The fuzz crate builds no D-Bus listener (see fuzz/src/lib.rs).
#[cfg(not(fuzzing))]
impl ScreenLock for crate::remote::share::lock::Watcher {
    fn locked_since_last(&mut self) -> bool {
        self.take()
    }
}

/// The real screen lock: the D-Bus listener of `remote/share/lock.rs` (a thread of its own,
/// started the first time the vault is unlocked; it runs as long as Patina).
#[cfg(not(any(test, fuzzing)))]
pub fn system_screen_lock() -> Box<dyn ScreenLock> {
    Box::new(crate::remote::share::lock::Watcher::start())
}

/// Why the vault was locked by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockReason {
    Idle,
    ScreenLocked,
}

impl LockReason {
    /// For the log (English, fixed).
    pub fn why(self) -> &'static str {
        match self {
            LockReason::Idle => "idle time reached",
            LockReason::ScreenLocked => "screen locked",
        }
    }
}

/// Whether to lock now: the screen was locked, or `idle` has passed since `last_use`.
pub fn due(
    screen: Option<&mut (dyn ScreenLock + '_)>,
    last_use: BootTime,
    now: BootTime,
    idle: Duration,
) -> Option<LockReason> {
    // The screen lock is taken first, so a lock seen now is never reported again later.
    if screen.is_some_and(|screen| screen.locked_since_last()) {
        return Some(LockReason::ScreenLocked);
    }
    (now.since(last_use) >= idle).then_some(LockReason::Idle)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// A screen lock the test flips.
    #[derive(Clone, Default)]
    pub struct FakeScreen(pub Arc<AtomicBool>);

    impl ScreenLock for FakeScreen {
        fn locked_since_last(&mut self) -> bool {
            self.0.swap(false, Ordering::AcqRel)
        }
    }

    #[test]
    fn the_boot_clock_moves_forward() {
        let a = BootTime::now();
        let b = BootTime::now();
        assert!(b >= a);
        assert_eq!(
            BootTime::from_secs(5).since(BootTime::from_secs(9)),
            Duration::ZERO
        );
        assert_eq!(
            BootTime::from_secs(9).since(BootTime::from_secs(5)),
            Duration::from_secs(4)
        );
    }

    #[test]
    fn idle_time_and_screen_lock_make_it_due() {
        let idle = Duration::from_secs(600);
        let start = BootTime::from_secs(1000);
        let mut screen = FakeScreen::default();
        assert_eq!(
            due(Some(&mut screen), start, BootTime::from_secs(1599), idle),
            None
        );
        assert_eq!(
            due(Some(&mut screen), start, BootTime::from_secs(1600), idle),
            Some(LockReason::Idle)
        );
        screen.0.store(true, Ordering::Release);
        assert_eq!(
            due(Some(&mut screen), start, BootTime::from_secs(1001), idle),
            Some(LockReason::ScreenLocked)
        );
        // Reported once.
        assert_eq!(
            due(Some(&mut screen), start, BootTime::from_secs(1002), idle),
            None
        );
        assert_eq!(
            due(None, start, BootTime::from_secs(5000), idle),
            Some(LockReason::Idle)
        );
    }

    #[test]
    fn the_share_watcher_is_a_screen_lock() {
        let (mut watcher, flag) = crate::remote::share::lock::Watcher::for_tests();
        assert!(!watcher.locked_since_last());
        flag.store(true, Ordering::Release);
        assert!(watcher.locked_since_last() && !watcher.locked_since_last());
    }
}
