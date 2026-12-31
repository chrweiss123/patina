// SPDX-License-Identifier: GPL-3.0-or-later
//! The clocks of the lock rules. The idle time, the longest time unlocked and the expiry of
//! pending accesses run on `CLOCK_BOOTTIME` (monotonic, keeps counting while the machine
//! sleeps: a laptop that slept finds the vault locked on its next check). Notices show the
//! wall clock. Both come through [`Clock`], so tests move time by hand and never sleep.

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

    pub fn from_secs(secs: u64) -> BootTime {
        BootTime(Duration::from_secs(secs))
    }

    pub fn as_secs(self) -> u64 {
        self.0.as_secs()
    }

    pub fn plus(self, by: Duration) -> BootTime {
        BootTime(self.0.saturating_add(by))
    }
}

/// Where "now" comes from.
pub trait Clock: Send + Sync {
    fn boot(&self) -> BootTime;
    /// Unix seconds (for the time a notice shows).
    fn unix(&self) -> i64;
}

/// The real clocks.
pub struct SystemClock;

impl Clock for SystemClock {
    fn boot(&self) -> BootTime {
        BootTime::now()
    }

    fn unix(&self) -> i64 {
        i64::try_from(crate::clock::now_secs()).unwrap_or(i64::MAX)
    }
}

/// A clock the test moves.
#[cfg(test)]
#[derive(Clone)]
pub struct FakeClock(pub std::sync::Arc<std::sync::atomic::AtomicU64>);

#[cfg(test)]
impl FakeClock {
    /// Starts at one million seconds after boot and the same Unix time.
    pub fn new() -> FakeClock {
        FakeClock(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
            1_000_000,
        )))
    }

    pub fn advance(&self, by: Duration) {
        self.0
            .fetch_add(by.as_secs(), std::sync::atomic::Ordering::SeqCst);
    }

    pub fn minutes(&self, minutes: u64) {
        self.advance(Duration::from_secs(minutes * 60));
    }
}

#[cfg(test)]
impl Clock for FakeClock {
    fn boot(&self) -> BootTime {
        BootTime::from_secs(self.0.load(std::sync::atomic::Ordering::SeqCst))
    }

    fn unix(&self) -> i64 {
        i64::try_from(self.0.load(std::sync::atomic::Ordering::SeqCst)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
