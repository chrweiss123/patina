// SPDX-License-Identifier: GPL-3.0-or-later
//! The process side of memory hygiene: no core dumps and no debugger attach while a vault is in
//! use. Done once, the first time a vault is created or opened.
//!
//! * `prctl(PR_SET_DUMPABLE, 0)`: the process is not dumped by the kernel and other processes of
//!   the same user cannot `ptrace` it or read its memory through `/proc/<pid>/mem`;
//! * `setrlimit(RLIMIT_CORE)` with a soft limit of 0: no core file, whatever the system's pattern says.
//!
//! Key buffers also are `mlock`ed and `MADV_DONTDUMP` (`LockedBytes`); this covers the rest of
//! the process (a password typed into a text field, for instance).

use std::sync::OnceLock;

/// What the hardening achieved (shown on the Protection page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hardening {
    pub dumpable_off: bool,
    pub core_limit_zero: bool,
}

static DONE: OnceLock<Hardening> = OnceLock::new();

/// Applies the hardening (once per process) and says how it went. Never fails loudly.
pub fn apply() -> Hardening {
    *DONE.get_or_init(|| {
        // SAFETY: prctl with PR_SET_DUMPABLE takes plain integers and touches no memory.
        let dumpable_off = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } == 0;
        // Only the soft limit (the one the kernel checks): programs started from a pane inherit it
        // and may raise it again up to the hard limit, as with any shell.
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes into the struct and setrlimit reads it; valid for both calls.
        let core_limit_zero = unsafe {
            libc::getrlimit(libc::RLIMIT_CORE, &mut limit) == 0 && {
                limit.rlim_cur = 0;
                libc::setrlimit(libc::RLIMIT_CORE, &limit) == 0
            }
        };
        if !dumpable_off || !core_limit_zero {
            log::warn!("secrets: core dumps could not be switched off completely");
        }
        Hardening {
            dumpable_off,
            core_limit_zero,
        }
    })
}
