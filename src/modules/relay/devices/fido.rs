// SPDX-License-Identifier: GPL-3.0-or-later
//! Security keys (YubiKey and other FIDO keys): a touch before every connection with a paired
//! device for which the user set one up.
//!
//! Setting up makes a credential on the key (`devices.toml` keeps its handle and public key,
//! neither is a secret). Before a connection to or from that device, the key must sign a fresh
//! random challenge with its user-presence flag set (the touch); the signature is checked here
//! against the stored public key. A missing key, no touch in time, another key or a signature
//! that does not verify refuses the connection.
//!
//! The protocol is FIDO U2F (CTAP1) over USB HID, which FIDO2 keys speak as well: ECDSA P-256,
//! no PIN even on keys with a FIDO2 PIN (CTAP2 `makeCredential` would ask for it), and no CBOR
//! from the device to parse. Everything here blocks for up to [`TOUCH_TIMEOUT`]: never on the
//! UI thread. The device access is behind [`Keys`] (tests use a software key).

use std::sync::Arc;
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{digest, SHA256};
use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
use patina_relay::codes::{hex, unhex};

use crate::i18n::tr;

/// How long the user has to touch the key.
pub const TOUCH_TIMEOUT: Duration = Duration::from_secs(30);
/// The application of the credentials (U2F hashes it; it is never a web origin).
const APP_ID: &[u8] = b"patina:remote-access";
/// How often a key is asked again while it waits for the touch.
const POLL: Duration = Duration::from_millis(100);
const INS_REGISTER: u8 = 0x01;
const INS_AUTHENTICATE: u8 = 0x02;
/// Authenticate: check user presence and sign.
const ENFORCE_PRESENCE: u8 = 0x03;
const SW_OK: u16 = 0x9000;
/// The key waits for the touch.
const SW_NO_TOUCH: u16 = 0x6985;
/// The handle is not one of this key's.
const SW_WRONG_DATA: u16 = 0x6a80;
/// Longest key handle U2F allows (its length is one byte).
const MAX_HANDLE: usize = 255;

/// A credential set up for a paired device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityKey {
    /// The key handle (the key needs it back to sign).
    pub handle: Vec<u8>,
    /// The uncompressed P-256 public key (`04 ‖ x ‖ y`).
    pub public: [u8; 65],
}

impl SecurityKey {
    /// `handle:public` in hex (`devices.toml`).
    pub fn to_text(&self) -> String {
        format!("{}:{}", hex(&self.handle), hex(&self.public))
    }

    /// [`SecurityKey::to_text`] read back; `None` when it does not fit.
    pub fn from_text(text: &str) -> Option<Self> {
        let (handle, public) = text.split_once(':')?;
        let handle = unhex(handle)?;
        let public: [u8; 65] = unhex(public)?.try_into().ok()?;
        ((1..=MAX_HANDLE).contains(&handle.len()) && public[0] == 0x04)
            .then_some(Self { handle, public })
    }
}

/// Why a security key did not confirm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// No security key is plugged in.
    NoKey,
    /// A key is plugged in but may not be opened (no udev rule).
    NoAccess,
    /// Not touched in time.
    Timeout,
    /// The plugged-in keys do not hold the credential (another key).
    WrongKey,
    /// The answer did not verify (no presence flag, a wrong signature, a malformed answer).
    Invalid,
    /// The system policy requires a key, and none is set up for the device.
    Required,
    /// The connection or the setup was cancelled meanwhile.
    Cancelled,
    /// The key reported an error.
    Failed,
}

impl KeyError {
    /// For the user.
    pub fn message(self) -> &'static str {
        match self {
            KeyError::NoKey => tr("No security key found: plug it in and try again."),
            KeyError::NoAccess => tr(
                "The security key cannot be opened: the system gives no access to it (install your distribution's udev rules for FIDO keys, e.g. the libfido2 package).",
            ),
            KeyError::Timeout => tr("The security key was not touched within 30 seconds."),
            KeyError::WrongKey => {
                tr("This security key is not the one set up for this device.")
            }
            KeyError::Invalid => tr("The answer of the security key did not verify."),
            KeyError::Required => tr(
                "The system policy requires a security key for this device: set one up under Change.",
            ),
            KeyError::Cancelled => tr("The security key confirmation was cancelled."),
            KeyError::Failed => tr("The security key reported an error."),
        }
    }

    /// For the evidence log (English, fixed).
    pub fn why(self) -> &'static str {
        match self {
            KeyError::NoKey => "security key: none plugged in",
            KeyError::NoAccess => "security key: no access",
            KeyError::Timeout => "security key: not touched in time",
            KeyError::WrongKey => "security key: another key",
            KeyError::Invalid => "security key: answer did not verify",
            KeyError::Required => "security key: required by the policy, none set up",
            KeyError::Cancelled => "security key: cancelled",
            KeyError::Failed => "security key: error",
        }
    }
}

/// One plugged-in key: takes a U2F request (an APDU) and gives its answer (status word last).
pub trait Token: Send {
    fn apdu(&mut self, request: &[u8]) -> Result<Vec<u8>, KeyError>;
}

/// Where the keys are (USB HID; tests: software keys).
pub trait Keys: Send + Sync {
    /// Every plugged-in key; never empty on success.
    fn open(&self) -> Result<Vec<Box<dyn Token>>, KeyError>;
}

/// No keys at all (the fuzz crate, tests that do not look at keys).
#[cfg(any(test, fuzzing))]
pub struct NoKeys;

#[cfg(any(test, fuzzing))]
impl Keys for NoKeys {
    fn open(&self) -> Result<Vec<Box<dyn Token>>, KeyError> {
        Err(KeyError::NoKey)
    }
}

/// The keys of this system.
pub fn system() -> Arc<dyn Keys> {
    #[cfg(not(any(test, fuzzing)))]
    return Arc::new(super::hid::Hid);
    #[cfg(any(test, fuzzing))]
    Arc::new(NoKeys)
}

fn app() -> [u8; 32] {
    digest(&SHA256, APP_ID)
        .as_ref()
        .try_into()
        .expect("SHA-256 is 32 bytes")
}

fn challenge() -> Result<[u8; 32], KeyError> {
    let mut challenge = [0u8; 32];
    aws_lc_rs::rand::fill(&mut challenge).map_err(|_| KeyError::Failed)?;
    Ok(challenge)
}

/// An extended-length APDU (`CLA INS P1 P2 00 Lc1 Lc2 data Le1 Le2`).
fn apdu(ins: u8, p1: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0, ins, p1, 0, 0];
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&[0, 0]);
    out
}

/// Sends `request` to every key until one answers with success; keys that do not hold the
/// credential, fail or go away drop out. `go_on`: false once nobody waits any longer.
fn until_touched(
    mut tokens: Vec<Box<dyn Token>>,
    request: &[u8],
    timeout: Duration,
    go_on: &dyn Fn() -> bool,
) -> Result<Vec<u8>, KeyError> {
    let deadline = Instant::now() + timeout;
    let mut last = KeyError::NoKey;
    loop {
        // Checked before the key is asked: a request nobody waits for (one that started late,
        // or was answered meanwhile) must not use up a touch meant for another one.
        if !go_on() {
            return Err(KeyError::Cancelled);
        }
        let mut index = 0;
        while index < tokens.len() {
            let answer = tokens[index].apdu(request);
            let status = match &answer {
                Ok(body) if body.len() >= 2 => {
                    u16::from_be_bytes([body[body.len() - 2], body[body.len() - 1]])
                }
                _ => 0,
            };
            match (answer, status) {
                (Ok(mut body), SW_OK) => {
                    body.truncate(body.len() - 2);
                    return Ok(body);
                }
                (Ok(_), SW_NO_TOUCH) => {
                    index += 1;
                    continue;
                }
                (Ok(_), SW_WRONG_DATA) => last = KeyError::WrongKey,
                (Ok(_), _) => last = KeyError::Failed,
                (Err(error), _) => last = error,
            }
            tokens.remove(index);
        }
        if tokens.is_empty() {
            return Err(last);
        }
        if Instant::now() >= deadline {
            return Err(KeyError::Timeout);
        }
        std::thread::sleep(POLL);
    }
}

/// Makes a new credential (the user touches the key).
pub fn enroll(
    keys: &dyn Keys,
    timeout: Duration,
    go_on: &dyn Fn() -> bool,
) -> Result<SecurityKey, KeyError> {
    let mut data = challenge()?.to_vec();
    data.extend_from_slice(&app());
    let body = until_touched(keys.open()?, &apdu(INS_REGISTER, 0, &data), timeout, go_on)?;
    // 05 ‖ public key (65) ‖ handle length ‖ handle ‖ attestation certificate ‖ signature.
    // The attestation is not checked: the key is the user's own, set up on this device.
    let length = *body.get(66).ok_or(KeyError::Invalid)? as usize;
    if body[0] != 0x05 || length == 0 || body.len() < 67 + length {
        return Err(KeyError::Invalid);
    }
    let public: [u8; 65] = body[1..66].try_into().map_err(|_| KeyError::Invalid)?;
    let key = SecurityKey {
        handle: body[67..67 + length].to_vec(),
        public,
    };
    // A public key that does not parse would refuse every later connection: refuse it now.
    if key.public[0] != 0x04 {
        return Err(KeyError::Invalid);
    }
    Ok(key)
}

/// Asks for the touch of the key that holds `key` and checks its signature.
pub fn confirm(
    keys: &dyn Keys,
    key: &SecurityKey,
    timeout: Duration,
    go_on: &dyn Fn() -> bool,
) -> Result<(), KeyError> {
    let challenge = challenge()?;
    let app = app();
    let mut data = challenge.to_vec();
    data.extend_from_slice(&app);
    data.push(key.handle.len() as u8);
    data.extend_from_slice(&key.handle);
    let body = until_touched(
        keys.open()?,
        &apdu(INS_AUTHENTICATE, ENFORCE_PRESENCE, &data),
        timeout,
        go_on,
    )?;
    verify(key, &app, &challenge, &body)
}

/// A U2F authentication answer (`flags ‖ counter (4) ‖ signature`) over `challenge`.
fn verify(
    key: &SecurityKey,
    app: &[u8; 32],
    challenge: &[u8; 32],
    body: &[u8],
) -> Result<(), KeyError> {
    if body.len() < 6 || body[0] & 0x01 == 0 {
        return Err(KeyError::Invalid);
    }
    let mut signed = app.to_vec();
    signed.extend_from_slice(&body[..5]);
    signed.extend_from_slice(challenge);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &key.public)
        .verify(&signed, &body[5..])
        .map_err(|_| KeyError::Invalid)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aws_lc_rs::rand::SystemRandom;
    use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// How a software key behaves.
    #[derive(Default)]
    pub(crate) struct Soft {
        /// Plugged in.
        pub present: bool,
        /// Touches still to come (each answers one request that needs presence).
        pub touches: usize,
        /// Answers without the presence flag (a broken or lying key).
        pub no_presence: bool,
        /// Its credentials by handle.
        credentials: HashMap<Vec<u8>, EcdsaKeyPair>,
        pub requests: usize,
    }

    /// A software key behind [`Keys`]; clones share it.
    #[derive(Clone, Default)]
    pub(crate) struct SoftKey(pub Arc<Mutex<Soft>>);

    impl SoftKey {
        pub(crate) fn plugged(touches: usize) -> Self {
            let key = SoftKey::default();
            {
                let mut soft = key.0.lock().unwrap();
                soft.present = true;
                soft.touches = touches;
            }
            key
        }

        pub(crate) fn touch(&self, touches: usize) {
            self.0.lock().unwrap().touches = touches;
        }
    }

    struct SoftToken(Arc<Mutex<Soft>>);

    impl Keys for SoftKey {
        fn open(&self) -> Result<Vec<Box<dyn Token>>, KeyError> {
            if !self.0.lock().unwrap().present {
                return Err(KeyError::NoKey);
            }
            Ok(vec![Box::new(SoftToken(Arc::clone(&self.0)))])
        }
    }

    impl Token for SoftToken {
        fn apdu(&mut self, request: &[u8]) -> Result<Vec<u8>, KeyError> {
            let mut soft = self.0.lock().unwrap();
            soft.requests += 1;
            if !soft.present {
                return Err(KeyError::NoKey);
            }
            let length = u16::from_be_bytes([request[5], request[6]]) as usize;
            let data = &request[7..7 + length];
            assert_eq!(request.len(), 9 + length, "extended APDU with Le");
            let (challenge, app) = (&data[..32], &data[32..64]);
            let mut out = match (request[1], request[2]) {
                (INS_REGISTER, 0) => {
                    if soft.touches == 0 {
                        return Ok(vec![0x69, 0x85]);
                    }
                    soft.touches -= 1;
                    let pair = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap();
                    let handle = vec![soft.credentials.len() as u8 + 1; 40];
                    let mut out = vec![0x05];
                    out.extend_from_slice(pair.public_key().as_ref());
                    out.push(handle.len() as u8);
                    out.extend_from_slice(&handle);
                    out.extend_from_slice(&[0x30, 0x03, 1, 2, 3]); // certificate and signature
                    soft.credentials.insert(handle, pair);
                    out
                }
                (INS_AUTHENTICATE, ENFORCE_PRESENCE) => {
                    let handle = &data[65..65 + data[64] as usize];
                    if !soft.credentials.contains_key(handle) {
                        return Ok(vec![0x6a, 0x80]);
                    }
                    if soft.touches == 0 {
                        return Ok(vec![0x69, 0x85]);
                    }
                    soft.touches -= 1;
                    let flags = u8::from(!soft.no_presence);
                    let mut head = vec![flags, 0, 0, 0, 7];
                    let mut signed = app.to_vec();
                    signed.extend_from_slice(&head);
                    signed.extend_from_slice(challenge);
                    let signature = soft.credentials[handle]
                        .sign(&SystemRandom::new(), &signed)
                        .unwrap();
                    head.extend_from_slice(signature.as_ref());
                    head
                }
                _ => return Ok(vec![0x6d, 0x00]),
            };
            out.extend_from_slice(&[0x90, 0x00]);
            Ok(out)
        }
    }

    fn always() -> bool {
        true
    }

    const SHORT: Duration = Duration::from_millis(300);

    #[test]
    fn a_key_is_set_up_and_its_touch_confirms() {
        let soft = SoftKey::plugged(1);
        let key = enroll(&soft, SHORT, &always).unwrap();
        assert_eq!(SecurityKey::from_text(&key.to_text()), Some(key.clone()));
        soft.touch(1);
        assert_eq!(confirm(&soft, &key, SHORT, &always), Ok(()));
        // Each touch answers one request only.
        assert_eq!(confirm(&soft, &key, SHORT, &always), Err(KeyError::Timeout));
    }

    #[test]
    fn missing_wrong_untouched_and_lying_keys_refuse() {
        let soft = SoftKey::plugged(1);
        let key = enroll(&soft, SHORT, &always).unwrap();
        // No touch within the time.
        assert_eq!(confirm(&soft, &key, SHORT, &always), Err(KeyError::Timeout));
        // Nobody waits any longer.
        soft.touch(0);
        assert_eq!(
            confirm(&soft, &key, TOUCH_TIMEOUT, &|| false),
            Err(KeyError::Cancelled)
        );
        // Nor from the start: the key is not asked, so a touch meant for another request is
        // not used up.
        soft.touch(1);
        let asked = soft.0.lock().unwrap().requests;
        assert_eq!(
            confirm(&soft, &key, TOUCH_TIMEOUT, &|| false),
            Err(KeyError::Cancelled)
        );
        assert_eq!(soft.0.lock().unwrap().requests, asked);
        assert_eq!(confirm(&soft, &key, SHORT, &always), Ok(()));
        // No key plugged in.
        assert_eq!(confirm(&NoKeys, &key, SHORT, &always), Err(KeyError::NoKey));
        // Another key: it does not hold the credential (and is not even asked for a touch).
        let other = SoftKey::plugged(5);
        assert_eq!(
            confirm(&other, &key, SHORT, &always),
            Err(KeyError::WrongKey)
        );
        assert_eq!(other.0.lock().unwrap().touches, 5);
        // A key that signs without the presence flag.
        soft.touch(1);
        soft.0.lock().unwrap().no_presence = true;
        assert_eq!(confirm(&soft, &key, SHORT, &always), Err(KeyError::Invalid));
        // A credential whose stored public key is another one.
        soft.0.lock().unwrap().no_presence = false;
        soft.touch(2);
        let second = enroll(&soft, SHORT, &always).unwrap();
        let swapped = SecurityKey {
            public: second.public,
            ..key.clone()
        };
        assert_eq!(
            confirm(&soft, &swapped, SHORT, &always),
            Err(KeyError::Invalid)
        );
        // Unplugged.
        soft.0.lock().unwrap().present = false;
        assert_eq!(enroll(&soft, SHORT, &always), Err(KeyError::NoKey));
    }

    #[test]
    fn stored_keys_are_read_strictly() {
        let key = SecurityKey {
            handle: vec![1, 2, 3],
            public: [4; 65],
        };
        assert_eq!(SecurityKey::from_text(&key.to_text()), Some(key));
        for broken in [
            "",
            "010203",
            ":04",
            &format!("0102:{}", "04".repeat(64)),
            &format!("0102:{}", "05".repeat(65)),
            &format!("01g2:{}", "04".repeat(65)),
            &format!("{}:{}", "01".repeat(256), "04".repeat(65)),
            &format!("é1:{}", "04".repeat(65)),
        ] {
            assert_eq!(SecurityKey::from_text(broken), None, "{broken}");
        }
        assert!(!KeyError::NoAccess.message().is_empty());
    }
}
