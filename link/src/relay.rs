//! The relay protocol: between a device and a relay, inside TLS 1.3 (or a WebSocket over
//! TLS behind a reverse proxy). The relay only forwards [`crate::frame`] frames between
//! addresses; it never sees a device identity, a key of the end-to-end protocol or a
//! plaintext.
//!
//! - **Addresses** ([`RelayAddress`]) are 128-bit values a device registers at *one* relay.
//!   Each address is the hash of the public half of an [`AddressKey`] (a hybrid signing key the
//!   device makes for that relay), and registering it needs a signature by that key over this
//!   connection's transcript: nobody can claim an address without its key. A device uses a
//!   different key, so a different address, at every relay (and may change it any time), so
//!   relays cannot link a device across relays.
//! - **The relay's identity** is a hybrid signing key (Ed25519 + ML-DSA-87) that devices pin
//!   when they register the relay. The relay signs the device's nonce, its own challenge and
//!   the TLS channel binding (RFC 9266 `tls-exporter`, when the relay terminates TLS itself), so
//!   a device knows it talks to the pinned relay before it proves anything, also behind a
//!   reverse proxy, and a man in the middle cannot pass the signature on.
//! - **Access keys** ([`AccessKey`]) decide who may use a relay. They are separate from the
//!   device identity (one per relay, from `patina-relay invite` or the relay's configuration).
//!   An access key is the seed of a hybrid signing key: the device signs the same transcript,
//!   the relay stores only a hash of the public key. The secret never leaves the device, and a
//!   leaked relay configuration grants nobody access.
//!
//! On a byte stream every relay frame is preceded by its length (`u32`, big-endian); in
//! WebSocket mode each binary message carries exactly one relay frame without the length.

use std::fmt;

use zeroize::Zeroizing;

use crate::codec::{base32_decode, base32_encode, group};
use crate::error::{Error, Result};
use crate::frame::MAX_FRAME_LEN;
use crate::primitives::{ct_eq, hkdf_expand, hkdf_extract, random_array, sha3_256};
use crate::sign::{
    Signature, SigningKey, VerifyingKey, HYBRID_PUBLIC_LEN, HYBRID_SEED_LEN, HYBRID_SIG_LEN,
};
use crate::wire::{Reader, Writer};

/// Version of the relay protocol, in [`RelayFrame::ClientHello`] and [`RelayFrame::Hello`].
/// Version 2 (Patina 2.3) added the team frames ([`RelayFrame::Team`],
/// [`RelayFrame::TeamReply`]); peers of version 1 are refused with
/// [`RelayError::UnsupportedVersion`] both ways (no compatibility layer).
pub const RELAY_PROTOCOL_VERSION: u8 = 2;
/// Largest relay frame (a link frame plus the envelope).
pub const MAX_RELAY_FRAME_LEN: usize = MAX_FRAME_LEN + 64;
/// Largest body of a [`RelayFrame::Team`] or [`RelayFrame::TeamReply`] (opaque bytes, encoded
/// by the team protocol).
pub const MAX_TEAM_BODY_LEN: usize = MAX_FRAME_LEN;

/// A device's address at one relay.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelayAddress(pub [u8; 16]);

impl RelayAddress {
    /// A fresh random address.
    pub fn random() -> Result<Self> {
        Ok(Self(*random_array::<16>()?))
    }

    /// Parses the text form ([`fmt::Display`]).
    pub fn parse(s: &str) -> Option<Self> {
        let v = base32_decode(s, 16)?;
        let mut a = [0u8; 16];
        a.copy_from_slice(&v);
        Some(Self(a))
    }
}

/// 26 Crockford base32 characters.
impl fmt::Display for RelayAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&base32_encode(&self.0))
    }
}

impl fmt::Debug for RelayAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RelayAddress({self})")
    }
}

/// The public identifier of an access key: what the relay logs and looks keys up by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccessKeyId(pub [u8; 8]);

impl fmt::Display for AccessKeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&base32_encode(&self.0))
    }
}

impl fmt::Debug for AccessKeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccessKeyId({self})")
    }
}

/// A 256-bit secret that grants the use of one relay: the seed of a hybrid signing key
/// (Ed25519 + ML-DSA-87). The device keeps the secret; the relay knows only a hash of the
/// public key ([`AccessKey::verifier`]), so neither a leaked relay configuration nor a fake
/// relay ever yields a usable access key.
#[derive(Clone)]
pub struct AccessKey(Zeroizing<[u8; 32]>);

impl fmt::Debug for AccessKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccessKey({})", self.id())
    }
}

const ACCESS_CODE_PREFIX: &str = "PRK1-";
/// Signature context of an access proof.
const ACCESS_CONTEXT: &[u8] = b"patina-relay access v1";
/// Signature context of the relay hello.
const HELLO_CONTEXT: &[u8] = b"patina-relay hello v1";

/// What a relay stores about an access key: SHA3-256 over a label and the public key.
pub type AccessVerifier = [u8; 32];

/// The verifier of a public access key (see [`AccessKey::verifier`]).
pub fn access_verifier(public: &VerifyingKey) -> AccessVerifier {
    let mut input = b"patina-relay access verifier v1".to_vec();
    input.extend_from_slice(public.as_bytes());
    sha3_256(&input)
}

/// The identifier the relay logs: the first 8 bytes of the verifier.
pub fn access_key_id(verifier: &AccessVerifier) -> AccessKeyId {
    let mut id = [0u8; 8];
    id.copy_from_slice(&verifier[..8]);
    AccessKeyId(id)
}

/// The message both signatures of the relay protocol cover: version, the device's nonce, the
/// relay's challenge and the channel binding (the TLS exporter of RFC 9266 when the relay
/// terminates TLS itself; empty behind a reverse proxy).
fn transcript(version: u8, nonce: &[u8; 32], challenge: &[u8; 32], binding: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(1 + 64 + 1 + binding.len());
    m.push(version);
    m.extend_from_slice(nonce);
    m.extend_from_slice(challenge);
    m.push(u8::try_from(binding.len()).unwrap_or(u8::MAX));
    m.extend_from_slice(binding);
    m
}

/// A hybrid signing key from a 256-bit secret: its seed is
/// `Expand(Extract(label, secret), "signing seed", 64)` with HKDF-SHA-512.
fn derive_signing_key(label: &[u8], secret: &[u8; 32]) -> SigningKey {
    let prk = hkdf_extract(label, secret);
    let mut seed = Zeroizing::new([0u8; HYBRID_SEED_LEN]);
    hkdf_expand(prk.as_ref(), b"signing seed", seed.as_mut());
    SigningKey::from_seed(&seed)
}

/// The text form of a 256-bit secret: the prefix and 52 base32 characters in groups of 4.
fn seed_code(prefix: &str, secret: &[u8; 32]) -> Zeroizing<String> {
    // Every copy is wiped, and the result is built in one exactly sized buffer.
    let grouped = Zeroizing::new(group(&Zeroizing::new(base32_encode(secret)), 4));
    let mut out = Zeroizing::new(String::with_capacity(prefix.len() + grouped.len()));
    out.push_str(prefix);
    out.push_str(&grouped);
    out
}

/// Parses [`seed_code`] (case and hyphens do not matter).
fn parse_seed_code(prefix: &str, code: &str) -> Option<Zeroizing<[u8; 32]>> {
    let code = code.trim();
    let rest = code
        .get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| &code[prefix.len()..])?;
    let v = Zeroizing::new(base32_decode(rest, 32)?);
    let mut k = Zeroizing::new([0u8; 32]);
    k.copy_from_slice(&v);
    Some(k)
}

impl AccessKey {
    /// A fresh random key (made by the device when it redeems an invitation, or by
    /// `patina-relay key new`).
    pub fn generate() -> Result<Self> {
        Ok(Self(random_array::<32>()?))
    }

    /// The key of raw bytes.
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(Zeroizing::new(*bytes))
    }

    /// The raw bytes (for the keyring only).
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The hybrid signing key: its seed is HKDF-SHA-512 of the secret.
    fn signing_key(&self) -> SigningKey {
        derive_signing_key(b"patina-relay access key v1", &self.0)
    }

    /// The public half.
    pub fn public(&self) -> VerifyingKey {
        self.signing_key().verifying_key()
    }

    /// What the relay stores (in its configuration or after redeeming an invitation).
    pub fn verifier(&self) -> AccessVerifier {
        access_verifier(&self.public())
    }

    /// The identifier the relay logs.
    pub fn id(&self) -> AccessKeyId {
        access_key_id(&self.verifier())
    }

    /// The text form to hand to a user: `PRK1-` and 52 base32 characters in groups of 4.
    pub fn to_code(&self) -> Zeroizing<String> {
        seed_code(ACCESS_CODE_PREFIX, &self.0)
    }

    /// Parses [`AccessKey::to_code`] (case and hyphens do not matter).
    pub fn from_code(code: &str) -> Option<Self> {
        parse_seed_code(ACCESS_CODE_PREFIX, code).map(Self)
    }

    /// The device's proof for a relay hello: the public key and a signature over the
    /// transcript. With `invite` (a `patina-relay invite` code) it redeems the invitation and
    /// makes the relay store this key.
    pub fn auth(
        &self,
        nonce: &[u8; 32],
        challenge: &[u8; 32],
        binding: &[u8],
        invite: Option<&str>,
    ) -> Result<RelayFrame> {
        let key = self.signing_key();
        let mut message = transcript(RELAY_PROTOCOL_VERSION, nonce, challenge, binding);
        if let Some(code) = invite {
            message.extend_from_slice(code.as_bytes());
        }
        let signature = key.sign(ACCESS_CONTEXT, &message)?;
        let public = key.verifying_key();
        Ok(match invite {
            Some(code) => RelayFrame::Redeem {
                code: code.to_string(),
                public,
                signature,
            },
            None => RelayFrame::Auth { public, signature },
        })
    }
}

/// The relay's check of an [`RelayFrame::Auth`] or [`RelayFrame::Redeem`]: whether the
/// signature over this connection's transcript is valid. Returns the key's verifier, which the
/// relay then looks up (or stores, for a redeemed invitation).
pub fn verify_access(
    frame: &RelayFrame,
    nonce: &[u8; 32],
    challenge: &[u8; 32],
    binding: &[u8],
) -> Result<AccessVerifier> {
    let mut message = transcript(RELAY_PROTOCOL_VERSION, nonce, challenge, binding);
    let (public, signature) = match frame {
        RelayFrame::Auth { public, signature } => (public, signature),
        RelayFrame::Redeem {
            code,
            public,
            signature,
        } => {
            message.extend_from_slice(code.as_bytes());
            (public, signature)
        }
        _ => return Err(Error::State),
    };
    public.verify(ACCESS_CONTEXT, &message, signature)?;
    Ok(access_verifier(public))
}

/// The key behind one address at one relay: the seed of a hybrid signing key (Ed25519 +
/// ML-DSA-87). The address is the hash of the public half ([`address_of`]), and the relay
/// registers it only with a signature by this key over the connection's transcript
/// ([`AddressKey::register`], [`verify_register`]). The device keeps one key per relay.
#[derive(Clone)]
pub struct AddressKey(Zeroizing<[u8; 32]>);

impl fmt::Debug for AddressKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AddressKey({})", self.address())
    }
}

impl PartialEq for AddressKey {
    fn eq(&self, other: &Self) -> bool {
        ct_eq(self.0.as_ref(), other.0.as_ref())
    }
}

impl Eq for AddressKey {}

const ADDRESS_CODE_PREFIX: &str = "PRA1-";
/// Signature context of a registration.
const REGISTER_CONTEXT: &[u8] = b"patina-relay register v1";

/// Signature context of a registration's takeover guard.
const GUARD_CONTEXT: &[u8] = b"patina-relay takeover guard v1";

/// What a registration may carry besides the address key's proof: a second public key and its
/// signature over the same transcript and address. The relay keeps a hash of the key with the
/// address ([`verify_register`]) and lets another connection take the held address over only
/// with a valid signature by the same key. The key comes from the device's own address key at
/// that relay ([`AddressKey::register`]), which only the device knows: a peer that can derive
/// a contact or rendezvous address key cannot derive it, whatever access key it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guard {
    /// The guard key's public half.
    pub public: VerifyingKey,
    /// Its signature over the transcript and the address.
    pub signature: Signature,
}

/// What the relay keeps of a registration's guard: SHA3-256 of a label and its public key.
pub type GuardId = [u8; 32];

fn guard_id(public: &VerifyingKey) -> GuardId {
    let mut input = b"patina-relay guard v1".to_vec();
    input.extend_from_slice(public.as_bytes());
    sha3_256(&input)
}

/// The address of an address key's public half: the first 16 bytes of
/// SHA3-256(`"patina-relay address v1"` ‖ public key).
pub fn address_of(public: &VerifyingKey) -> RelayAddress {
    let mut input = b"patina-relay address v1".to_vec();
    input.extend_from_slice(public.as_bytes());
    let h = sha3_256(&input);
    let mut a = [0u8; 16];
    a.copy_from_slice(&h[..16]);
    RelayAddress(a)
}

impl AddressKey {
    /// A fresh random key (one per relay).
    pub fn generate() -> Result<Self> {
        Ok(Self(random_array::<32>()?))
    }

    /// The key of raw bytes.
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(Zeroizing::new(*bytes))
    }

    /// The raw bytes (for the keyring only).
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn signing_key(&self) -> SigningKey {
        derive_signing_key(b"patina-relay address key v1", &self.0)
    }

    /// The public half.
    pub fn public(&self) -> VerifyingKey {
        self.signing_key().verifying_key()
    }

    /// The address this key owns.
    pub fn address(&self) -> RelayAddress {
        address_of(&self.public())
    }

    /// The text form: `PRA1-` and 52 base32 characters in groups of 4.
    pub fn to_code(&self) -> Zeroizing<String> {
        seed_code(ADDRESS_CODE_PREFIX, &self.0)
    }

    /// Parses [`AddressKey::to_code`] (case and hyphens do not matter).
    pub fn from_code(code: &str) -> Option<Self> {
        parse_seed_code(ADDRESS_CODE_PREFIX, code).map(Self)
    }

    /// The guard key of `address` when this is the device's own address key at the relay:
    /// `Expand(Extract("patina-relay guard key v1", own key), "guard seed" ‖ address)`.
    fn guard_key(&self, address: &RelayAddress) -> SigningKey {
        let prk = hkdf_extract(b"patina-relay guard key v1", self.0.as_ref());
        let mut info = b"guard seed".to_vec();
        info.extend_from_slice(&address.0);
        let mut seed = Zeroizing::new([0u8; HYBRID_SEED_LEN]);
        hkdf_expand(prk.as_ref(), &info, seed.as_mut());
        SigningKey::from_seed(&seed)
    }

    /// The registration of this key's address on this connection: the address, the public
    /// key and a signature over the transcript and the address. With `owner` (the device's own
    /// address key at this relay, possibly this key) it carries the address's [`Guard`], so
    /// the device can take the address over from a stale connection of its own.
    pub fn register(
        &self,
        owner: Option<&AddressKey>,
        nonce: &[u8; 32],
        challenge: &[u8; 32],
        binding: &[u8],
    ) -> Result<RelayFrame> {
        let key = self.signing_key();
        let public = key.verifying_key();
        let address = address_of(&public);
        let mut message = transcript(RELAY_PROTOCOL_VERSION, nonce, challenge, binding);
        message.extend_from_slice(&address.0);
        let signature = key.sign(REGISTER_CONTEXT, &message)?;
        let guard = match owner {
            Some(owner) => {
                let key = owner.guard_key(&address);
                Some(Guard {
                    public: key.verifying_key(),
                    signature: key.sign(GUARD_CONTEXT, &message)?,
                })
            }
            None => None,
        };
        Ok(RelayFrame::Register {
            address,
            public,
            signature,
            guard,
        })
    }
}

/// The relay's check of a [`RelayFrame::Register`]: the address is the hash of the public key
/// and the signature over this connection's transcript and the address is valid, and so is the
/// guard's signature when there is one. Returns the address and the guard's id.
pub fn verify_register(
    frame: &RelayFrame,
    nonce: &[u8; 32],
    challenge: &[u8; 32],
    binding: &[u8],
) -> Result<(RelayAddress, Option<GuardId>)> {
    let RelayFrame::Register {
        address,
        public,
        signature,
        guard,
    } = frame
    else {
        return Err(Error::State);
    };
    if address_of(public) != *address {
        return Err(Error::BadSignature);
    }
    let mut message = transcript(RELAY_PROTOCOL_VERSION, nonce, challenge, binding);
    message.extend_from_slice(&address.0);
    public.verify(REGISTER_CONTEXT, &message, signature)?;
    let guard = match guard {
        Some(g) => {
            g.public.verify(GUARD_CONTEXT, &message, &g.signature)?;
            Some(guard_id(&g.public))
        }
        None => None,
    };
    Ok((*address, guard))
}

/// The relay's hello: its identity key (what devices pin) signs the transcript.
pub fn relay_hello(
    identity: &SigningKey,
    nonce: &[u8; 32],
    binding: &[u8],
) -> Result<(RelayFrame, [u8; 32])> {
    let challenge = *random_array::<32>()?;
    let message = transcript(RELAY_PROTOCOL_VERSION, nonce, &challenge, binding);
    let frame = RelayFrame::Hello {
        version: RELAY_PROTOCOL_VERSION,
        challenge,
        bound: !binding.is_empty(),
        identity: identity.verifying_key(),
        signature: identity.sign(HELLO_CONTEXT, &message)?,
    };
    Ok((frame, challenge))
}

/// The device's check of the relay hello: right version, the pinned relay key, a valid
/// signature over this connection's transcript, and a channel binding exactly when the device
/// expects one (`binding` non-empty: the relay terminates TLS itself). Returns the challenge.
pub fn verify_hello(
    frame: &RelayFrame,
    pinned: &VerifyingKey,
    nonce: &[u8; 32],
    binding: &[u8],
) -> Result<[u8; 32]> {
    let RelayFrame::Hello {
        version,
        challenge,
        bound,
        identity,
        signature,
    } = frame
    else {
        return Err(Error::State);
    };
    if *version != RELAY_PROTOCOL_VERSION {
        return Err(Error::UnsupportedVersion(*version));
    }
    if *bound == binding.is_empty() || !ct_eq(identity.as_bytes(), pinned.as_bytes()) {
        return Err(Error::BadSignature);
    }
    let message = transcript(*version, nonce, challenge, binding);
    identity.verify(HELLO_CONTEXT, &message, signature)?;
    Ok(*challenge)
}

/// Why a relay refused something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RelayError {
    /// Unknown access key, wrong proof (of access or of an address key), or an unknown or
    /// used-up invitation.
    AccessDenied = 1,
    /// Too many failed attempts; try again later.
    Throttled = 2,
    /// Connection, address or bandwidth limit reached.
    LimitReached = 3,
    /// The sender address is not registered on this connection.
    NotRegistered = 4,
    /// Another connection holds the address, and the registration has no valid signature by
    /// the address's guard key (with one, the address is taken over).
    AddressInUse = 5,
    /// A frame the relay does not understand, or one not allowed in this state.
    Malformed = 6,
    /// The relay protocol version is not supported.
    UnsupportedVersion = 7,
    /// The relay's admins blocked (or removed) this access key.
    Blocked = 8,
    /// This access key waits for approval by the relay's admins.
    Pending = 9,
}

impl RelayError {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::AccessDenied,
            2 => Self::Throttled,
            3 => Self::LimitReached,
            4 => Self::NotRegistered,
            5 => Self::AddressInUse,
            6 => Self::Malformed,
            7 => Self::UnsupportedVersion,
            8 => Self::Blocked,
            9 => Self::Pending,
            _ => return None,
        })
    }
}

/// Longest invitation code in [`RelayFrame::Redeem`].
pub const MAX_INVITE_LEN: usize = 64;

/// A frame between a device and a relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayFrame {
    /// Device → relay, first frame: protocol version and a fresh nonce.
    ClientHello {
        /// The relay protocol version.
        version: u8,
        /// 32 random bytes, so the relay's signature is fresh.
        nonce: [u8; 32],
    },
    /// Relay → device: version, a fresh challenge, and the relay's identity with its signature
    /// (see [`relay_hello`], [`verify_hello`]).
    Hello {
        /// The relay protocol version.
        version: u8,
        /// 32 random bytes for the access proof.
        challenge: [u8; 32],
        /// Whether the signature covers a TLS channel binding.
        bound: bool,
        /// The relay's identity key, which the device pins.
        identity: VerifyingKey,
        /// The relay's signature over the transcript.
        signature: Signature,
    },
    /// Device → relay: an access key's public half and its signature over the transcript.
    Auth {
        /// The public key; the relay looks up its verifier.
        public: VerifyingKey,
        /// The signature.
        signature: Signature,
    },
    /// Device → relay: redeem an invitation code for this (new) access key.
    Redeem {
        /// The invitation code as typed.
        code: String,
        /// The new access key's public half.
        public: VerifyingKey,
        /// Its signature over the transcript and the code.
        signature: Signature,
    },
    /// Relay → device: access granted.
    AuthOk,
    /// Device → relay: deliver frames for this address to this connection. The address must be
    /// the hash of `public`, and `signature` covers the transcript and the address (see
    /// [`AddressKey::register`], [`verify_register`]).
    Register {
        /// The address.
        address: RelayAddress,
        /// The address key's public half.
        public: VerifyingKey,
        /// Its signature over the transcript and the address.
        signature: Signature,
        /// The takeover guard (missing in registrations of older clients: such an address is
        /// never taken over).
        guard: Option<Guard>,
    },
    /// Device → relay: stop delivering frames for this address.
    Unregister(RelayAddress),
    /// Device → relay: forward `payload` (a link frame) from one of my addresses to `to`.
    Send {
        /// A registered address of the sending connection.
        from: RelayAddress,
        /// The receiver's address.
        to: RelayAddress,
        /// The link frame.
        payload: Vec<u8>,
    },
    /// Relay → device: a link frame for one of my addresses.
    Deliver {
        /// The sender's address.
        from: RelayAddress,
        /// My registered address.
        to: RelayAddress,
        /// The link frame.
        payload: Vec<u8>,
    },
    /// Either side: liveness check.
    Ping(u64),
    /// Answer to [`RelayFrame::Ping`].
    Pong(u64),
    /// Relay → device: a refusal.
    Error(RelayError),
    /// Relay → device: the address is registered on this connection.
    Registered(RelayAddress),
    /// Relay → device: nobody holds this address right now (the frame was dropped); a cue to
    /// try another relay.
    Unreachable(RelayAddress),
    /// Device → relay: a team request (management, storage); `body` is encoded by the team
    /// protocol and at most [`MAX_TEAM_BODY_LEN`] bytes. The relay answers with a
    /// [`RelayFrame::TeamReply`] carrying the same `id`.
    Team {
        /// Chosen by the device to match the reply.
        id: u32,
        /// The encoded request.
        body: Vec<u8>,
    },
    /// Relay → device: the answer to the [`RelayFrame::Team`] with the same `id`.
    TeamReply {
        /// The request's id.
        id: u32,
        /// The encoded reply.
        body: Vec<u8>,
    },
}

impl RelayFrame {
    /// Encodes the frame (without the stream length prefix).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            RelayFrame::Hello {
                version,
                challenge,
                bound,
                identity,
                signature,
            } => {
                w.u8(1)
                    .u8(*version)
                    .raw(challenge)
                    .u8(u8::from(*bound))
                    .raw(identity.as_bytes())
                    .raw(signature.as_bytes());
            }
            RelayFrame::Auth { public, signature } => {
                w.u8(2).raw(public.as_bytes()).raw(signature.as_bytes());
            }
            RelayFrame::AuthOk => {
                w.u8(3);
            }
            RelayFrame::Register {
                address,
                public,
                signature,
                guard,
            } => {
                w.u8(4)
                    .raw(&address.0)
                    .raw(public.as_bytes())
                    .raw(signature.as_bytes());
                if let Some(g) = guard {
                    w.raw(g.public.as_bytes()).raw(g.signature.as_bytes());
                }
            }
            RelayFrame::Unregister(a) => {
                w.u8(5).raw(&a.0);
            }
            RelayFrame::Send { from, to, payload } => {
                w.u8(6).raw(&from.0).raw(&to.0).bytes(payload);
            }
            RelayFrame::Deliver { from, to, payload } => {
                w.u8(7).raw(&from.0).raw(&to.0).bytes(payload);
            }
            RelayFrame::Ping(n) => {
                w.u8(8).u64(*n);
            }
            RelayFrame::Pong(n) => {
                w.u8(9).u64(*n);
            }
            RelayFrame::Error(e) => {
                w.u8(10).u8(*e as u8);
            }
            RelayFrame::ClientHello { version, nonce } => {
                w.u8(11).u8(*version).raw(nonce);
            }
            RelayFrame::Redeem {
                code,
                public,
                signature,
            } => {
                w.u8(12)
                    .str(code)
                    .raw(public.as_bytes())
                    .raw(signature.as_bytes());
            }
            RelayFrame::Registered(a) => {
                w.u8(13).raw(&a.0);
            }
            RelayFrame::Unreachable(a) => {
                w.u8(14).raw(&a.0);
            }
            RelayFrame::Team { id, body } => {
                w.u8(15).u32(*id).bytes(body);
            }
            RelayFrame::TeamReply { id, body } => {
                w.u8(16).u32(*id).bytes(body);
            }
        }
        w.finish()
    }

    /// Decodes a frame; strict: wrong lengths, unknown tags and trailing bytes are refused.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_RELAY_FRAME_LEN {
            return Err(Error::TooLarge);
        }
        let mut r = Reader::new(bytes);
        let addr =
            |r: &mut Reader<'_>| -> Result<RelayAddress> { Ok(RelayAddress(r.array("address")?)) };
        let public = |r: &mut Reader<'_>| -> Result<VerifyingKey> {
            VerifyingKey::from_bytes(r.raw(HYBRID_PUBLIC_LEN, "public key")?)
        };
        let signature = |r: &mut Reader<'_>| -> Result<Signature> {
            Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "signature")?)
        };
        let f = match r.u8("relay frame tag")? {
            1 => RelayFrame::Hello {
                version: r.u8("version")?,
                challenge: r.array("challenge")?,
                bound: match r.u8("bound")? {
                    0 => false,
                    1 => true,
                    _ => return Err(Error::Malformed("bound")),
                },
                identity: public(&mut r)?,
                signature: signature(&mut r)?,
            },
            2 => RelayFrame::Auth {
                public: public(&mut r)?,
                signature: signature(&mut r)?,
            },
            3 => RelayFrame::AuthOk,
            4 => RelayFrame::Register {
                address: addr(&mut r)?,
                public: public(&mut r)?,
                signature: signature(&mut r)?,
                // Optional at the end, so older clients' registrations still decode.
                guard: if r.is_empty() {
                    None
                } else {
                    Some(Guard {
                        public: public(&mut r)?,
                        signature: signature(&mut r)?,
                    })
                },
            },
            5 => RelayFrame::Unregister(addr(&mut r)?),
            6 => RelayFrame::Send {
                from: addr(&mut r)?,
                to: addr(&mut r)?,
                payload: r.bytes(MAX_FRAME_LEN, "payload")?.to_vec(),
            },
            7 => RelayFrame::Deliver {
                from: addr(&mut r)?,
                to: addr(&mut r)?,
                payload: r.bytes(MAX_FRAME_LEN, "payload")?.to_vec(),
            },
            8 => RelayFrame::Ping(r.u64("ping")?),
            9 => RelayFrame::Pong(r.u64("pong")?),
            10 => RelayFrame::Error(
                RelayError::from_u8(r.u8("error")?).ok_or(Error::Malformed("relay error"))?,
            ),
            11 => RelayFrame::ClientHello {
                version: r.u8("version")?,
                nonce: r.array("nonce")?,
            },
            12 => RelayFrame::Redeem {
                code: r.str(MAX_INVITE_LEN, "invitation")?.to_string(),
                public: public(&mut r)?,
                signature: signature(&mut r)?,
            },
            13 => RelayFrame::Registered(addr(&mut r)?),
            14 => RelayFrame::Unreachable(addr(&mut r)?),
            15 => RelayFrame::Team {
                id: r.u32("team id")?,
                body: r.bytes(MAX_TEAM_BODY_LEN, "team body")?.to_vec(),
            },
            16 => RelayFrame::TeamReply {
                id: r.u32("team id")?,
                body: r.bytes(MAX_TEAM_BODY_LEN, "team body")?.to_vec(),
            },
            _ => return Err(Error::Malformed("relay frame tag")),
        };
        r.finish("relay frame")?;
        Ok(f)
    }

    /// The frame with its stream length prefix.
    pub fn encode_stream(&self) -> Vec<u8> {
        let body = self.encode();
        let mut out = Vec::with_capacity(4 + body.len());
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out
    }
}

/// Splits a byte stream into relay frames (length-prefixed). Feed it whatever arrives; it
/// buffers at most one frame and refuses oversized lengths before reading them.
#[derive(Default)]
pub struct StreamDecoder {
    buf: Vec<u8>,
}

impl StreamDecoder {
    /// An empty decoder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds received bytes.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete frame, `Ok(None)` when more bytes are needed. After an error the
    /// connection must be closed (the stream is out of step).
    pub fn next_frame(&mut self) -> Result<Option<RelayFrame>> {
        if self.buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        if len > MAX_RELAY_FRAME_LEN {
            return Err(Error::TooLarge);
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let frame = RelayFrame::decode(&self.buf[4..4 + len]);
        self.buf.drain(..4 + len);
        frame.map(Some)
    }

    /// Bytes buffered but not yet returned as a frame.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_through_a_stream() {
        let key = AccessKey::generate().unwrap();
        let (hello, _) = relay_hello(&SigningKey::generate().unwrap(), &[1; 32], b"tls").unwrap();
        let a_key = AddressKey::generate().unwrap();
        let key_b = AddressKey::generate().unwrap();
        let a = a_key.address();
        let b = RelayAddress::random().unwrap();
        let frames = vec![
            RelayFrame::ClientHello {
                version: 1,
                nonce: [4; 32],
            },
            hello,
            key.auth(&[1; 32], &[2; 32], b"", None).unwrap(),
            key.auth(&[1; 32], &[2; 32], b"", Some("abcd-efgh"))
                .unwrap(),
            RelayFrame::AuthOk,
            a_key.register(None, &[1; 32], &[2; 32], b"tls").unwrap(),
            a_key
                .register(Some(&key_b), &[1; 32], &[2; 32], b"tls")
                .unwrap(),
            RelayFrame::Unregister(a),
            RelayFrame::Send {
                from: a,
                to: b,
                payload: vec![1, 2, 3],
            },
            RelayFrame::Deliver {
                from: b,
                to: a,
                payload: vec![],
            },
            RelayFrame::Ping(5),
            RelayFrame::Pong(5),
            RelayFrame::Error(RelayError::Throttled),
            RelayFrame::Registered(a),
            RelayFrame::Unreachable(b),
            RelayFrame::Error(RelayError::Blocked),
            RelayFrame::Error(RelayError::Pending),
            RelayFrame::Team {
                id: 7,
                body: vec![9; 300],
            },
            RelayFrame::TeamReply {
                id: u32::MAX,
                body: vec![],
            },
            RelayFrame::Team {
                id: 1,
                body: vec![1; MAX_TEAM_BODY_LEN],
            },
        ];
        let mut stream = Vec::new();
        for f in &frames {
            stream.extend_from_slice(&f.encode_stream());
        }
        let mut d = StreamDecoder::new();
        let mut got = Vec::new();
        for chunk in stream.chunks(7) {
            d.push(chunk);
            while let Some(f) = d.next_frame().unwrap() {
                got.push(f);
            }
        }
        assert_eq!(got, frames);
        assert_eq!(d.buffered(), 0);

        let mut d = StreamDecoder::new();
        d.push(&u32::MAX.to_be_bytes());
        assert_eq!(d.next_frame(), Err(Error::TooLarge));
        assert!(RelayFrame::decode(&[3, 0]).is_err(), "trailing byte");
        assert!(RelayFrame::decode(&[10, 99]).is_err());
    }

    #[test]
    fn team_frames_decode_strictly() {
        let frame = RelayFrame::Team {
            id: 3,
            body: vec![5; 10],
        };
        let bytes = frame.encode();
        assert_eq!(RelayFrame::decode(&bytes).unwrap(), frame);
        // Trailing byte, cut body, a length beyond the cap: refused.
        let mut long = bytes.clone();
        long.push(0);
        assert!(RelayFrame::decode(&long).is_err());
        assert!(RelayFrame::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut over = vec![16];
        over.extend_from_slice(&1u32.to_be_bytes());
        over.extend_from_slice(&((MAX_TEAM_BODY_LEN + 1) as u32).to_be_bytes());
        over.resize(over.len() + MAX_TEAM_BODY_LEN + 1, 0);
        assert!(RelayFrame::decode(&over).is_err());
        // The error codes of version 1 keep their numbers; the new ones are appended.
        assert_eq!(RelayError::UnsupportedVersion as u8, 7);
        assert_eq!(RelayError::from_u8(8), Some(RelayError::Blocked));
        assert_eq!(RelayError::from_u8(9), Some(RelayError::Pending));
        assert_eq!(RelayError::from_u8(10), None);
    }

    #[test]
    fn a_hello_of_another_version_is_refused_as_such() {
        let relay = SigningKey::generate().unwrap();
        let (hello, _) = relay_hello(&relay, &[1; 32], b"").unwrap();
        let RelayFrame::Hello {
            challenge,
            bound,
            identity,
            signature,
            ..
        } = hello
        else {
            panic!()
        };
        let old = RelayFrame::Hello {
            version: 1,
            challenge,
            bound,
            identity: identity.clone(),
            signature,
        };
        assert_eq!(
            verify_hello(&old, &identity, &[1; 32], b""),
            Err(Error::UnsupportedVersion(1))
        );
    }

    /// The text form of a key is built in one exactly sized buffer, without unwiped copies.
    #[test]
    fn key_codes_allocate_once() {
        let c = AccessKey::generate().unwrap().to_code();
        assert_eq!(c.capacity(), c.len());
        let c = AddressKey::generate().unwrap().to_code();
        assert_eq!(c.capacity(), c.len());
    }

    #[test]
    fn access_key_codes_and_proofs() {
        let k = AccessKey::generate().unwrap();
        let code = k.to_code();
        let back = AccessKey::from_code(&code.to_lowercase()).unwrap();
        assert_eq!(back.id(), k.id());
        assert_eq!(back.verifier(), k.verifier());
        assert!(AccessKey::from_code("PRK2-AAAA").is_none());
        let (nonce, challenge) = ([1; 32], [2; 32]);
        let auth = k.auth(&nonce, &challenge, b"binding", None).unwrap();
        assert_eq!(
            verify_access(&auth, &nonce, &challenge, b"binding").unwrap(),
            k.verifier()
        );
        // Another connection (challenge, nonce or channel binding) does not accept the proof.
        assert!(verify_access(&auth, &nonce, &[3; 32], b"binding").is_err());
        assert!(verify_access(&auth, &[9; 32], &challenge, b"binding").is_err());
        assert!(verify_access(&auth, &nonce, &challenge, b"other").is_err());
        // The proof never contains the secret.
        let encoded = auth.encode();
        assert!(!encoded.windows(32).any(|w| w == k.as_bytes()));
        // A redeem signs the code too.
        let redeem = k.auth(&nonce, &challenge, b"", Some("code-a")).unwrap();
        let RelayFrame::Redeem {
            public, signature, ..
        } = redeem.clone()
        else {
            panic!()
        };
        let forged = RelayFrame::Redeem {
            code: "code-b".into(),
            public,
            signature,
        };
        assert!(verify_access(&redeem, &nonce, &challenge, b"").is_ok());
        assert!(verify_access(&forged, &nonce, &challenge, b"").is_err());
        let addr = RelayAddress::random().unwrap();
        assert_eq!(RelayAddress::parse(&addr.to_string()), Some(addr));
        assert_ne!(RelayAddress::random().unwrap(), addr);
    }

    #[test]
    fn the_relay_hello_proves_the_pinned_identity_on_this_connection() {
        let relay = SigningKey::generate().unwrap();
        let pinned = relay.verifying_key();
        let nonce = [7; 32];
        let (hello, challenge) = relay_hello(&relay, &nonce, b"exporter").unwrap();
        assert_eq!(
            verify_hello(&hello, &pinned, &nonce, b"exporter").unwrap(),
            challenge
        );
        // Another nonce (a replayed hello), another channel (a man in the middle), a missing
        // or unexpected binding, another relay: refused.
        assert!(verify_hello(&hello, &pinned, &[8; 32], b"exporter").is_err());
        assert!(verify_hello(&hello, &pinned, &nonce, b"other").is_err());
        assert!(verify_hello(&hello, &pinned, &nonce, b"").is_err());
        let other = SigningKey::generate().unwrap().verifying_key();
        assert!(verify_hello(&hello, &other, &nonce, b"exporter").is_err());
        let (unbound, _) = relay_hello(&relay, &nonce, b"").unwrap();
        assert!(verify_hello(&unbound, &pinned, &nonce, b"").is_ok());
        assert!(verify_hello(&unbound, &pinned, &nonce, b"exporter").is_err());
    }

    #[test]
    fn an_address_is_registered_only_with_its_key() {
        let k = AddressKey::generate().unwrap();
        let back = AddressKey::from_code(&k.to_code().to_lowercase()).unwrap();
        assert_eq!(back, k);
        assert_eq!(back.address(), k.address());
        assert_eq!(address_of(&k.public()), k.address());
        assert!(AddressKey::from_code(k.to_code().replace("PRA1", "PRK1").as_str()).is_none());
        assert_ne!(AddressKey::generate().unwrap().address(), k.address());

        let (nonce, challenge) = ([1; 32], [2; 32]);
        let reg = k.register(None, &nonce, &challenge, b"binding").unwrap();
        assert_eq!(
            verify_register(&reg, &nonce, &challenge, b"binding").unwrap(),
            (k.address(), None)
        );
        // Another connection does not accept the registration (no replay).
        assert!(verify_register(&reg, &nonce, &[3; 32], b"binding").is_err());
        assert!(verify_register(&reg, &[9; 32], &challenge, b"binding").is_err());
        assert!(verify_register(&reg, &nonce, &challenge, b"other").is_err());
        // The secret is not in the frame.
        assert!(!reg.encode().windows(32).any(|w| w == k.as_bytes()));

        // A hijack: another key's valid signature for someone else's address.
        let thief = AddressKey::generate().unwrap();
        let RelayFrame::Register {
            public, signature, ..
        } = thief
            .register(None, &nonce, &challenge, b"binding")
            .unwrap()
        else {
            panic!()
        };
        let claim = RelayFrame::Register {
            address: k.address(),
            public,
            signature,
            guard: None,
        };
        assert!(verify_register(&claim, &nonce, &challenge, b"binding").is_err());
        // The owner's public key with the thief's signature.
        let RelayFrame::Register {
            signature: thief_sig,
            ..
        } = thief
            .register(None, &nonce, &challenge, b"binding")
            .unwrap()
        else {
            panic!()
        };
        let forged = RelayFrame::Register {
            address: k.address(),
            public: k.public(),
            signature: thief_sig,
            guard: None,
        };
        assert!(verify_register(&forged, &nonce, &challenge, b"binding").is_err());
        // An access proof is no registration (other context and message).
        let access = AccessKey::from_bytes(k.as_bytes())
            .auth(&nonce, &challenge, b"binding", None)
            .unwrap();
        assert!(verify_register(&access, &nonce, &challenge, b"binding").is_err());
    }

    #[test]
    fn a_guard_comes_from_the_own_key_and_binds_to_the_connection() {
        let (own, contact) = (
            AddressKey::generate().unwrap(),
            AddressKey::generate().unwrap(),
        );
        let (nonce, challenge) = ([1; 32], [2; 32]);
        let guard_of = |frame: &RelayFrame| {
            verify_register(frame, &nonce, &challenge, b"binding")
                .unwrap()
                .1
                .unwrap()
        };
        let reg = contact
            .register(Some(&own), &nonce, &challenge, b"binding")
            .unwrap();
        let id = guard_of(&reg);
        // The same own key gives the same guard on every connection; another device (another
        // own key) with the same contact key gets another one; every address its own.
        let again = contact
            .register(Some(&own), &[5; 32], &[6; 32], b"")
            .unwrap();
        assert_eq!(
            verify_register(&again, &[5; 32], &[6; 32], b"").unwrap().1,
            Some(id)
        );
        let peer = AddressKey::generate().unwrap();
        let theirs = contact
            .register(Some(&peer), &nonce, &challenge, b"binding")
            .unwrap();
        assert_ne!(guard_of(&theirs), id);
        let mine = own
            .register(Some(&own), &nonce, &challenge, b"binding")
            .unwrap();
        assert_ne!(guard_of(&mine), id);
        // Neither secret is in the frame.
        let bytes = reg.encode();
        assert!(!bytes
            .windows(32)
            .any(|w| w == own.as_bytes() || w == contact.as_bytes()));

        // The guard signature does not move to another connection, nor to another address.
        assert!(verify_register(&reg, &nonce, &[3; 32], b"binding").is_err());
        let RelayFrame::Register {
            guard: Some(stolen),
            ..
        } = reg.clone()
        else {
            panic!()
        };
        let RelayFrame::Register {
            address,
            public,
            signature,
            ..
        } = contact
            .register(None, &[7; 32], &[8; 32], b"binding")
            .unwrap()
        else {
            panic!()
        };
        let replayed = RelayFrame::Register {
            address,
            public,
            signature,
            guard: Some(stolen.clone()),
        };
        assert!(verify_register(&replayed, &[7; 32], &[8; 32], b"binding").is_err());
        let RelayFrame::Register {
            address,
            public,
            signature,
            ..
        } = peer.register(None, &nonce, &challenge, b"binding").unwrap()
        else {
            panic!()
        };
        let moved = RelayFrame::Register {
            address,
            public,
            signature,
            guard: Some(stolen),
        };
        assert!(verify_register(&moved, &nonce, &challenge, b"binding").is_err());
        // A cut-off guard is malformed, not a registration without one.
        let mut cut = bytes.clone();
        cut.truncate(bytes.len() - 1);
        assert!(RelayFrame::decode(&cut).is_err());
        assert_eq!(RelayFrame::decode(&bytes).unwrap(), reg);
    }
}
