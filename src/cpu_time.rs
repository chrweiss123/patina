// SPDX-License-Identifier: GPL-3.0-or-later
//! The CPU time of the calling thread, for limits on work: a search that may take 25 ms must
//! not be stopped because the system gave its thread no CPU for a while (a busy machine, a
//! build beside Patina, many tests at once). Wall-clock time (`Instant`) measures that wait
//! too; the thread's CPU time only grows while the thread runs.

use std::time::Duration;

/// A moment on the CPU clock of the thread that took it; compare it on that thread only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CpuInstant(Duration);

impl CpuInstant {
    /// The CPU time this thread has used so far.
    pub fn now() -> Self {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid, writable timespec for the call; the clock id is a constant
        // every Linux supports.
        let ok = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0;
        if !ok {
            return Self(Duration::ZERO);
        }
        Self(Duration::new(
            u64::try_from(ts.tv_sec).unwrap_or(0),
            u32::try_from(ts.tv_nsec).unwrap_or(0),
        ))
    }

    /// The CPU time this thread used since `self`.
    pub fn elapsed(self) -> Duration {
        Self::now().0.saturating_sub(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_grows_with_work_and_not_with_sleep() {
        let start = CpuInstant::now();
        std::thread::sleep(Duration::from_millis(200));
        let slept = start.elapsed();
        assert!(slept < Duration::from_millis(150), "{slept:?}");
        let start = CpuInstant::now();
        let mut x = 0u64;
        while start.elapsed() < Duration::from_millis(20) {
            x = std::hint::black_box(x.wrapping_add(1));
        }
        assert!(start.elapsed() >= Duration::from_millis(20));
    }
}
