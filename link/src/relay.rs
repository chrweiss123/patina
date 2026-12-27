//! The relay protocol: between a device and a relay, inside TLS 1.3 (or a WebSocket over
//! TLS behind a reverse proxy). The relay only forwards [`crate::frame`] frames between
//! addresses; it never sees a device identity, a key of the end-to-end protocol or a
//! plaintext.
//!
//! - **Addresses** ([`RelayAddress`]) are 128-bit random values a device registers at *one*
//!   relay. A device uses a different address at every relay (and may change it any time), so
//!   relays cannot link a device across relays.
//! - **Access keys** ([`AccessKey`]) decide who may use a relay. They are separate from the
//!   device identity (one per relay, from `patina-relay invite` or the relay's configuration).
//!   A device proves possession with a MAC over a fresh relay challenge and the TLS channel
//!   binding (RFC 9266 `tls-exporter`), so a proof cannot be replayed on another connection.
//!
//! On a byte stream every relay frame is preceded by its length (`u32`, big-endian); in
//! WebSocket mode each binary message carries exactly one relay frame without the length.

use std::fmt;

use zeroize::Zeroizing;

use crate::codec::{base32_decode, base32_encode, group};
use crate::error::{Error, Result};
use crate::frame::MAX_FRAME_LEN;
use crate::primitives::{ct_eq, hkdf_expand, hkdf_extract, random_array, sha3_256};
use crate::wire::{Reader, Writer};

/// Version of the relay protocol, in [`RelayFrame::Hello`].
pub const RELAY_PROTOCOL_VERSION: u8 = 1;
/// Largest relay frame (a link frame plus the envelope).
pub const MAX_RELAY_FRAME_LEN: usize = MAX_FRAME_LEN + 64;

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

/// A 256-bit secret that grants the use of one relay.
#[derive(Clone)]
pub struct AccessKey(Zeroizing<[u8; 32]>);

impl fmt::Debug for AccessKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccessKey({})", self.id())
    }
}

const ACCESS_CODE_PREFIX: &str = "PRK1-";

impl AccessKey {
    /// A fresh random key (for `patina-relay invite`).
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

    /// The identifier: the first 8 bytes of SHA3-256 over a label and the key.
    pub fn id(&self) -> AccessKeyId {
        let mut input = Zeroizing::new(b"patina-relay access key id".to_vec());
        input.extend_from_slice(self.0.as_ref());
        let h = sha3_256(&input);
        let mut id = [0u8; 8];
        id.copy_from_slice(&h[..8]);
        AccessKeyId(id)
    }

    /// The text form to hand to a user: `PRK1-` and 52 base32 characters in groups of 4.
    pub fn to_code(&self) -> Zeroizing<String> {
        Zeroizing::new(format!(
            "{ACCESS_CODE_PREFIX}{}",
            group(&base32_encode(self.0.as_ref()), 4)
        ))
    }

    /// Parses [`AccessKey::to_code`] (case and hyphens do not matter).
    pub fn from_code(code: &str) -> Option<Self> {
        let code = code.trim();
        let rest = code
            .get(..ACCESS_CODE_PREFIX.len())
            .filter(|p| p.eq_ignore_ascii_case(ACCESS_CODE_PREFIX))
            .map(|_| &code[ACCESS_CODE_PREFIX.len()..])?;
        let v = Zeroizing::new(base32_decode(rest, 32)?);
        let mut k = Zeroizing::new([0u8; 32]);
        k.copy_from_slice(&v);
        Some(Self(k))
    }

    /// The proof for a relay challenge: HKDF-SHA-512 with the challenge as salt, the key as
    /// input and the TLS channel binding in the info (32 bytes).
    pub fn proof(&self, challenge: &[u8; 32], channel_binding: &[u8]) -> [u8; 32] {
        let prk = hkdf_extract(challenge, self.0.as_ref());
        let mut info = b"patina-relay access proof v1".to_vec();
        info.extend_from_slice(channel_binding);
        let mut out = [0u8; 32];
        hkdf_expand(prk.as_ref(), &info, &mut out);
        out
    }

    /// Checks a proof in constant time.
    pub fn verify_proof(
        &self,
        challenge: &[u8; 32],
        channel_binding: &[u8],
        proof: &[u8; 32],
    ) -> bool {
        ct_eq(&self.proof(challenge, channel_binding), proof)
    }
}

/// Why a relay refused something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RelayError {
    /// Unknown access key or wrong proof.
    AccessDenied = 1,
    /// Too many failed attempts; try again later.
    Throttled = 2,
    /// Connection, address or bandwidth limit reached.
    LimitReached = 3,
    /// The sender address is not registered on this connection.
    NotRegistered = 4,
    /// The address is registered by another connection.
    AddressInUse = 5,
    /// A frame the relay does not understand.
    Malformed = 6,
    /// The relay protocol version is not supported.
    UnsupportedVersion = 7,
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
            _ => return None,
        })
    }
}

/// A frame between a device and a relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayFrame {
    /// Relay → device, first frame: protocol version and a fresh challenge.
    Hello {
        /// The relay protocol version.
        version: u8,
        /// 32 random bytes for the access proof.
        challenge: [u8; 32],
    },
    /// Device → relay: which access key, and the proof (see [`AccessKey::proof`]).
    Auth {
        /// The key's identifier.
        key: AccessKeyId,
        /// The proof.
        proof: [u8; 32],
    },
    /// Relay → device: access granted.
    AuthOk,
    /// Device → relay: deliver frames for this address to this connection.
    Register(RelayAddress),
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
}

impl RelayFrame {
    /// Encodes the frame (without the stream length prefix).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            RelayFrame::Hello { version, challenge } => {
                w.u8(1).u8(*version).raw(challenge);
            }
            RelayFrame::Auth { key, proof } => {
                w.u8(2).raw(&key.0).raw(proof);
            }
            RelayFrame::AuthOk => {
                w.u8(3);
            }
            RelayFrame::Register(a) => {
                w.u8(4).raw(&a.0);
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
        }
        w.finish()
    }

    /// Decodes one frame (without the stream length prefix); never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_RELAY_FRAME_LEN {
            return Err(Error::TooLarge);
        }
        let mut r = Reader::new(bytes);
        let addr =
            |r: &mut Reader<'_>| -> Result<RelayAddress> { Ok(RelayAddress(r.array("address")?)) };
        let f = match r.u8("relay frame tag")? {
            1 => RelayFrame::Hello {
                version: r.u8("version")?,
                challenge: r.array("challenge")?,
            },
            2 => RelayFrame::Auth {
                key: AccessKeyId(r.array("key id")?),
                proof: r.array("proof")?,
            },
            3 => RelayFrame::AuthOk,
            4 => RelayFrame::Register(addr(&mut r)?),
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
        let a = RelayAddress::random().unwrap();
        let b = RelayAddress::random().unwrap();
        let frames = vec![
            RelayFrame::Hello {
                version: 1,
                challenge: [3; 32],
            },
            RelayFrame::Auth {
                key: AccessKeyId([1; 8]),
                proof: [2; 32],
            },
            RelayFrame::AuthOk,
            RelayFrame::Register(a),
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
    fn access_key_codes_and_proofs() {
        let k = AccessKey::generate().unwrap();
        let code = k.to_code();
        let back = AccessKey::from_code(&code.to_lowercase()).unwrap();
        assert_eq!(back.id(), k.id());
        assert!(AccessKey::from_code("PRK2-AAAA").is_none());
        let p = k.proof(&[1; 32], b"binding");
        assert!(k.verify_proof(&[1; 32], b"binding", &p));
        assert!(!k.verify_proof(&[2; 32], b"binding", &p));
        assert!(!k.verify_proof(&[1; 32], b"other", &p));
        assert!(!AccessKey::generate()
            .unwrap()
            .verify_proof(&[1; 32], b"binding", &p));
        let addr = RelayAddress::random().unwrap();
        assert_eq!(RelayAddress::parse(&addr.to_string()), Some(addr));
        assert_ne!(RelayAddress::random().unwrap(), addr);
    }
}
