// SPDX-License-Identifier: GPL-3.0-or-later
//! The clipboard after a secret was copied: cleared again after a while, but only if it still
//! holds what Patina put there (the user may have copied something else since).
//!
//! [`Clip`] remembers a keyed digest of the copied text (HMAC-SHA-256 under a random key that
//! lives as long as the `Clip`), not the text: nothing of the value stays in Patina's state
//! because of this. After the time, the app reads the clipboard and asks [`Clip::decide`]; the
//! comparison of the digests is constant-time. The clipboard itself cannot be asked who wrote
//! it, so equal content is the test.

use std::time::{Duration, Instant};

use aws_lc_rs::hmac;
use zeroize::Zeroizing;

use super::super::vault::ct_eq;
use super::super::vault2::crypto::random;

/// What to do when the time is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The clipboard still holds our text: empty it.
    Clear,
    /// It holds something else (or nothing, or could not be read): leave it.
    Leave,
}

/// A copy that is to be cleared at `due`.
pub struct Clip {
    key: Zeroizing<[u8; 32]>,
    digest: [u8; 32],
    due: Instant,
    /// Distinguishes this copy from a later one (a late answer for an old copy is ignored).
    pub token: u64,
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clip(..)")
    }
}

fn tag(key: &[u8; 32], text: &[u8]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&key, text);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

impl Clip {
    /// `text` was copied at `now`; it is to go after `after`. `None` if the system gives no
    /// random numbers (then nothing is tracked, and nothing is cleared: never clear blindly).
    pub fn new(text: &str, now: Instant, after: Duration, token: u64) -> Option<Clip> {
        let key = Zeroizing::new(random::<32>().ok()?);
        let digest = tag(&key, text.as_bytes());
        Some(Clip {
            key,
            digest,
            due: now + after,
            token,
        })
    }

    pub fn is_due(&self, now: Instant) -> bool {
        now >= self.due
    }

    /// The clipboard holds `current` now (`None`: it could not be read or is not text).
    pub fn decide(&self, current: Option<&str>) -> Action {
        match current {
            Some(text) if ct_eq(&tag(&self.key, text.as_bytes()), &self.digest) => Action::Clear,
            _ => Action::Leave,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_clears_only_what_it_put_there_and_only_when_due() {
        let now = Instant::now();
        let clip = Clip::new("hunter2", now, Duration::from_secs(30), 1).unwrap();
        assert!(!clip.is_due(now + Duration::from_secs(29)));
        assert!(clip.is_due(now + Duration::from_secs(30)));
        assert_eq!(clip.decide(Some("hunter2")), Action::Clear);
        assert_eq!(clip.decide(Some("hunter2 ")), Action::Leave);
        assert_eq!(clip.decide(Some("something else")), Action::Leave);
        assert_eq!(clip.decide(Some("")), Action::Leave);
        assert_eq!(clip.decide(None), Action::Leave);
    }

    #[test]
    fn nothing_of_the_text_is_kept_and_every_copy_has_its_own_key() {
        let now = Instant::now();
        let a = Clip::new("pw", now, Duration::ZERO, 1).unwrap();
        let b = Clip::new("pw", now, Duration::ZERO, 2).unwrap();
        assert_ne!(
            a.digest, b.digest,
            "the digest of equal text differs by key"
        );
        assert!(!format!("{a:?}").contains("pw"));
        assert!(!a.digest.windows(2).any(|w| w == b"pw"));
    }
}
