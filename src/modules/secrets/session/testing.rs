// SPDX-License-Identifier: GPL-3.0-or-later
//! Helpers for tests that need a vault: small key derivation parameters, a counter in memory.

use std::path::Path;

use super::super::vault::Password;
use super::super::vault2::{test_env, Cipher, KdfParams, Vault};

pub const PASSWORD: &str = "correct horse battery";

pub const SMALL: KdfParams = KdfParams {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};

/// A new vault at `path` with `password` (and a recovery lock).
pub fn create(path: &Path, password: &str) -> Vault {
    Vault::create(
        test_env(),
        path,
        &Password::new(password.as_bytes()),
        Cipher::XChaCha20Poly1305,
        SMALL,
        None,
        "",
    )
    .expect("a vault")
    .0
}

/// Opens the vault at `path` with `password`.
pub fn open(path: &Path, password: &str) -> Vault {
    use super::super::vault2::{Credential, NoFactors, OpenOptions};
    Vault::open(
        test_env(),
        path,
        Credential::Password {
            password: &Password::new(password.as_bytes()),
            factors: &NoFactors,
        },
        OpenOptions::default(),
    )
    .expect("the vault opens")
}

/// A security key in memory: answers `hmac-secret` with a value only it can make, and a test
/// can unplug it, or let the touch time out.
pub mod fake_key {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::sync::Arc;

    use aws_lc_rs::digest::{digest, SHA256};

    use super::super::super::vault::{Credential, Fido2, FidoError, LockedBytes, Password};

    #[derive(Clone)]
    pub struct FakeKey {
        /// The key's own secret: two keys answer differently.
        pub device: u8,
        pub plugged: Arc<AtomicBool>,
        pub touched: Arc<AtomicBool>,
        /// Counts the touches asked for.
        pub touches: Arc<AtomicU8>,
    }

    impl FakeKey {
        pub fn new(device: u8) -> FakeKey {
            FakeKey {
                device,
                plugged: Arc::new(AtomicBool::new(true)),
                touched: Arc::new(AtomicBool::new(true)),
                touches: Arc::default(),
            }
        }

        fn touch_now(&self) -> Result<(), FidoError> {
            if !self.plugged.load(Ordering::SeqCst) {
                return Err(FidoError::NoKey);
            }
            self.touches.fetch_add(1, Ordering::SeqCst);
            if self.touched.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(FidoError::NotConfirmed)
            }
        }
    }

    impl Fido2 for FakeKey {
        fn make_credential(&self, _: Option<&Password>) -> Result<Credential, FidoError> {
            self.touch_now()?;
            let mut public = [0x11; 65];
            public[0] = 0x04;
            Ok(Credential {
                id: vec![self.device; 64],
                public,
            })
        }

        fn hmac_secret(
            &self,
            credential: &Credential,
            salt: &[u8; 32],
        ) -> Result<LockedBytes, FidoError> {
            self.touch_now()?;
            // Only the key that made the credential knows its answer.
            if credential.id.first() != Some(&self.device) {
                return Err(FidoError::NotConfirmed);
            }
            let mut input = vec![self.device];
            input.extend_from_slice(salt);
            Ok(LockedBytes::from_slice(digest(&SHA256, &input).as_ref()))
        }

        fn touch(&self, _: &Credential) -> Result<(), FidoError> {
            self.touch_now()
        }
    }
}
