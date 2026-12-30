// SPDX-License-Identifier: GPL-3.0-or-later
//! Memory for keys and decrypted secrets: [`LockedBytes`].
//!
//! Each buffer has pages of its own (an anonymous `mmap`), so locking and unlocking one never
//! touches another's pages. The pages are locked into RAM (`mlock`: never written to swap),
//! left out of core dumps (`MADV_DONTDUMP`) and read as zeros in a forked child
//! (`MADV_WIPEONFORK`: the child of a shell start never holds a copy). On drop the bytes are
//! overwritten with zeros (`zeroize`, which the compiler cannot leave out), then unlocked and
//! unmapped.
//!
//! Locking can fail (the `RLIMIT_MEMLOCK` of the session, 8 MiB on most systems): that is
//! logged once and the buffer is used unlocked; it is still wiped. When `mmap` itself fails
//! (no memory) the buffer lives on the heap, wiped as well.
//!
//! Nothing here prints its bytes: `Debug` shows the length only.

use std::fmt;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use zeroize::Zeroize;

/// Whether the failure to lock memory was logged already (once per run).
static LOCK_FAILURE_LOGGED: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Tests: the buffers of this thread that are not dropped yet.
    static LIVE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: how many buffers made on this thread are still alive.
#[cfg(test)]
pub fn live_buffers() -> usize {
    LIVE.with(|live| live.get())
}

/// A fixed-size byte buffer for secrets (see the module documentation).
pub struct LockedBytes {
    storage: Storage,
    len: usize,
}

enum Storage {
    /// Nothing to hold (length 0).
    Empty,
    /// Pages of its own: `map_len` bytes at `ptr`, a multiple of the page size.
    Mapped {
        ptr: NonNull<u8>,
        map_len: usize,
        locked: bool,
    },
    /// `mmap` failed: on the heap.
    Heap(Box<[u8]>),
}

// SAFETY: the mapping is owned by this value alone (no other pointer to it exists) and is only
// reached through `&self` / `&mut self`, as with a `Box<[u8]>`.
unsafe impl Send for LockedBytes {}
// SAFETY: as above; shared references only read.
unsafe impl Sync for LockedBytes {}

fn page_size() -> usize {
    // SAFETY: sysconf has no memory effects.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(size)
        .ok()
        .filter(|s| *s > 0)
        .unwrap_or(4096)
}

impl LockedBytes {
    /// `len` zero bytes.
    pub fn zeroed(len: usize) -> LockedBytes {
        #[cfg(test)]
        LIVE.with(|live| live.set(live.get() + 1));
        Self::make(len)
    }

    fn make(len: usize) -> LockedBytes {
        if len == 0 {
            return LockedBytes {
                storage: Storage::Empty,
                len,
            };
        }
        let page = page_size();
        let Some(map_len) = len.checked_next_multiple_of(page) else {
            return Self::heap(len);
        };
        // SAFETY: a fresh private anonymous mapping; no existing memory is affected.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                map_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Self::heap(len);
        }
        let Some(ptr) = NonNull::new(ptr.cast::<u8>()) else {
            return Self::heap(len);
        };
        // SAFETY: the range is exactly the mapping made above. Failures only mean the pages
        // are swappable, dumped or copied into a child; they stay correct memory.
        let locked = unsafe {
            libc::madvise(ptr.as_ptr().cast(), map_len, libc::MADV_DONTDUMP);
            libc::madvise(ptr.as_ptr().cast(), map_len, libc::MADV_WIPEONFORK);
            libc::mlock(ptr.as_ptr().cast(), map_len) == 0
        };
        if !locked {
            log_lock_failure();
        }
        LockedBytes {
            storage: Storage::Mapped {
                ptr,
                map_len,
                locked,
            },
            len,
        }
    }

    fn heap(len: usize) -> LockedBytes {
        log_lock_failure();
        LockedBytes {
            storage: Storage::Heap(vec![0u8; len].into_boxed_slice()),
            len,
        }
    }

    /// A copy of `bytes`.
    pub fn from_slice(bytes: &[u8]) -> LockedBytes {
        let mut out = LockedBytes::zeroed(bytes.len());
        out.as_mut_slice().copy_from_slice(bytes);
        out
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[u8] {
        match &self.storage {
            Storage::Empty => &[],
            // SAFETY: `ptr` is valid for `map_len >= len` bytes while `self` lives.
            Storage::Mapped { ptr, .. } => unsafe {
                std::slice::from_raw_parts(ptr.as_ptr(), self.len)
            },
            Storage::Heap(bytes) => bytes,
        }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        match &mut self.storage {
            Storage::Empty => &mut [],
            // SAFETY: as in `as_slice`; `&mut self` makes the access exclusive.
            Storage::Mapped { ptr, .. } => unsafe {
                std::slice::from_raw_parts_mut(ptr.as_ptr(), self.len)
            },
            Storage::Heap(bytes) => bytes,
        }
    }

    /// Whether the pages are locked into RAM (tests and diagnostics).
    #[cfg_attr(not(test), allow(dead_code, reason = "tests and diagnostics"))]
    pub fn is_locked(&self) -> bool {
        matches!(self.storage, Storage::Mapped { locked: true, .. })
    }

    /// Overwrites every byte of the buffer (all its pages) with zeros.
    pub fn wipe(&mut self) {
        match &mut self.storage {
            Storage::Empty => {}
            Storage::Mapped { ptr, map_len, .. } => {
                // SAFETY: the whole mapping is ours and valid while `self` lives.
                unsafe { std::slice::from_raw_parts_mut(ptr.as_ptr(), *map_len) }.zeroize();
            }
            Storage::Heap(bytes) => bytes.zeroize(),
        }
    }

    /// Constant-time comparison (the length is not secret).
    pub fn ct_eq(&self, other: &[u8]) -> bool {
        ct_eq(self.as_slice(), other)
    }
}

/// Constant-time equality of two byte strings (their lengths are not secret).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && aws_lc_rs::constant_time::verify_slices_are_equal(a, b).is_ok()
}

impl Drop for LockedBytes {
    fn drop(&mut self) {
        self.wipe();
        #[cfg(test)]
        LIVE.with(|live| live.set(live.get().wrapping_sub(1)));
        match &mut self.storage {
            Storage::Empty | Storage::Heap(_) => {}
            Storage::Mapped {
                ptr,
                map_len,
                locked,
            } => {
                // SAFETY: the mapping made in `zeroed`, unmapped exactly once.
                unsafe {
                    if *locked {
                        libc::munlock(ptr.as_ptr().cast(), *map_len);
                    }
                    libc::munmap(ptr.as_ptr().cast(), *map_len);
                }
            }
        }
    }
}

impl Clone for LockedBytes {
    fn clone(&self) -> Self {
        LockedBytes::from_slice(self.as_slice())
    }
}

impl fmt::Debug for LockedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LockedBytes(<{} bytes hidden>)", self.len)
    }
}

fn log_lock_failure() {
    if !LOCK_FAILURE_LOGGED.swap(true, Ordering::Relaxed) {
        log::warn!(
            "secrets: memory could not be locked into RAM (limit of locked memory reached); \
             secrets may be swapped, they are still wiped after use"
        );
    }
}

/// A secret value (a password, a token): bytes in [`LockedBytes`]. Never printed.
#[derive(Clone)]
pub struct SecretValue(LockedBytes);

impl SecretValue {
    pub fn new(bytes: &[u8]) -> SecretValue {
        SecretValue(LockedBytes::from_slice(bytes))
    }

    /// Takes the text and wipes the `String` it came in.
    pub fn from_string(mut text: String) -> SecretValue {
        let value = SecretValue::new(text.as_bytes());
        text.zeroize();
        value
    }

    pub(crate) fn from_locked(bytes: LockedBytes) -> SecretValue {
        SecretValue(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// The value as text, if it is UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(self.as_bytes()).ok()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Constant-time comparison with another value.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    pub fn ct_eq(&self, other: &SecretValue) -> bool {
        self.0.ct_eq(other.as_bytes())
    }

    #[cfg(test)]
    pub fn is_locked(&self) -> bool {
        self.0.is_locked()
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<hidden>)")
    }
}

/// A password typed by the user (the vault password, a FIDO PIN). Never printed.
pub type Password = SecretValue;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_hold_their_bytes_and_never_print_them() {
        let value = SecretValue::new(b"hunter2-very-secret");
        assert_eq!(value.as_bytes(), b"hunter2-very-secret");
        assert_eq!(value.as_str(), Some("hunter2-very-secret"));
        let shown = format!("{value:?} {:?}", value.0);
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(SecretValue::new(&[0xff, 0xfe]).as_str().is_none());
        let from_text = SecretValue::from_string(String::from("swordfish"));
        assert_eq!(from_text.as_str(), Some("swordfish"));
        let empty = SecretValue::new(b"");
        assert!(empty.is_empty() && empty.as_bytes().is_empty());
        assert!(value.ct_eq(&value.clone()));
        assert!(!value.ct_eq(&SecretValue::new(b"hunter2-very-secreT")));
        assert!(!value.ct_eq(&empty));
    }

    #[test]
    fn buffers_have_pages_of_their_own_and_are_locked_where_the_limit_allows() {
        let page = page_size();
        let a = LockedBytes::zeroed(10);
        let b = LockedBytes::zeroed(10);
        // Different pages: unlocking one never unlocks the other.
        let (pa, pb) = (
            a.as_slice().as_ptr() as usize,
            b.as_slice().as_ptr() as usize,
        );
        assert_eq!(pa % page, 0);
        assert_eq!(pb % page, 0);
        assert_ne!(pa / page, pb / page);
        // A tiny buffer fits any limit of locked memory but 0.
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes into the struct.
        unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut limit) };
        if limit.rlim_cur >= 1 << 20 {
            assert!(a.is_locked());
        }
    }

    #[test]
    fn wiping_leaves_zeros_and_every_buffer_is_released() {
        let before = live_buffers();
        let mut a = LockedBytes::from_slice(b"top secret");
        let b = a.clone();
        assert_eq!(live_buffers(), before + 2);
        a.wipe();
        assert!(a.as_slice().iter().all(|byte| *byte == 0));
        assert_eq!(b.as_slice(), b"top secret");
        drop((a, b));
        assert_eq!(live_buffers(), before);
    }
}
