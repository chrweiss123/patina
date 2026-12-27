//! End-to-end frames: what one device sends to another, through a relay (inside a
//! [`crate::relay::RelayFrame::Send`]) or on the direct path. The relay sees only these
//! headers; everything after the header is a handshake message or AEAD ciphertext.
//!
//! ```text
//! version u8 | kind u8 | receiver u32 | body
//! ```
//!
//! `receiver` is the random session index the receiving side chose (0 in the first message
//! of a handshake or pairing, when there is none yet). It lets one pair of relay addresses
//! carry several sessions and routes frames to the right state machine without trying keys.

use crate::error::{Error, Result};
use crate::suite::PROTOCOL_VERSION;
use crate::wire::{Reader, Writer};

/// Length of the frame header.
pub const HEADER_LEN: usize = 6;
/// Largest frame accepted (header and body). The largest messages are the first two of the
/// handshake (106 785 and 106 952 bytes): an identity with an SLH-DSA signature and a hybrid
/// KEM key (about 59 KiB) and two hybrid KEM values of about 23 KiB each (FrodoKEM-1344 makes up
/// most of them). The test `every_message_fits_the_frame_limits` keeps this in step.
pub const MAX_FRAME_LEN: usize = 128 * 1024;
/// Largest plaintext of one transport frame; callers split larger data.
pub const MAX_PAYLOAD_LEN: usize = 64 * 1024;

/// What a frame contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    /// First handshake message (initiator → responder).
    HandshakeInit = 1,
    /// Second handshake message (responder → initiator).
    HandshakeResponse = 2,
    /// Third handshake message (initiator → responder), key confirmation.
    HandshakeFinish = 3,
    /// Encrypted data or control message of an established session.
    Transport = 4,
    /// First pairing message (the device that entered the code → the one that showed it).
    PairingInit = 5,
    /// Second pairing message.
    PairingResponse = 6,
    /// Third pairing message.
    PairingFinish = 7,
}

impl FrameKind {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::HandshakeInit,
            2 => Self::HandshakeResponse,
            3 => Self::HandshakeFinish,
            4 => Self::Transport,
            5 => Self::PairingInit,
            6 => Self::PairingResponse,
            7 => Self::PairingFinish,
            _ => return None,
        })
    }
}

/// The parsed header of a frame, for routing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameHeader {
    /// The kind.
    pub kind: FrameKind,
    /// The receiver's session index (0 for the first message of a handshake or pairing).
    pub receiver: u32,
}

impl FrameHeader {
    /// Reads the header of a frame without touching the body. Unknown versions and kinds and
    /// oversized frames are refused; a device drops such frames without an answer.
    pub fn peek(frame: &[u8]) -> Result<Self> {
        if frame.len() > MAX_FRAME_LEN {
            return Err(Error::TooLarge);
        }
        let mut r = Reader::new(frame);
        let version = r.u8("frame version")?;
        if version != PROTOCOL_VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        let kind = FrameKind::from_u8(r.u8("frame kind")?).ok_or(Error::Malformed("frame kind"))?;
        let receiver = r.u32("receiver")?;
        let first = matches!(kind, FrameKind::HandshakeInit | FrameKind::PairingInit);
        if first != (receiver == 0) {
            return Err(Error::Malformed("receiver"));
        }
        Ok(Self { kind, receiver })
    }

    pub(crate) fn encode(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[0] = PROTOCOL_VERSION;
        h[1] = self.kind as u8;
        h[2..].copy_from_slice(&self.receiver.to_be_bytes());
        h
    }
}

/// Splits a frame into header and body after checking the expected kind.
pub(crate) fn split(frame: &[u8], kind: FrameKind) -> Result<(FrameHeader, &[u8])> {
    let header = FrameHeader::peek(frame)?;
    if header.kind != kind {
        return Err(Error::State);
    }
    Ok((header, &frame[HEADER_LEN..]))
}

/// Header followed by the body.
pub(crate) fn build(kind: FrameKind, receiver: u32, body: &[u8]) -> Result<Vec<u8>> {
    if HEADER_LEN + body.len() > MAX_FRAME_LEN {
        return Err(Error::TooLarge);
    }
    let mut w = Writer::with_capacity(HEADER_LEN + body.len());
    w.raw(&FrameHeader { kind, receiver }.encode()).raw(body);
    Ok(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_checks() {
        let f = build(FrameKind::Transport, 7, b"x").unwrap();
        assert_eq!(
            FrameHeader::peek(&f),
            Ok(FrameHeader {
                kind: FrameKind::Transport,
                receiver: 7
            })
        );
        assert!(FrameHeader::peek(&build(FrameKind::Transport, 0, b"").unwrap()).is_err());
        assert!(FrameHeader::peek(&build(FrameKind::HandshakeInit, 3, b"").unwrap()).is_err());
        assert_eq!(
            FrameHeader::peek(&[2, 4, 0, 0, 0, 1]),
            Err(Error::UnsupportedVersion(2))
        );
        assert!(FrameHeader::peek(&[1, 99, 0, 0, 0, 1]).is_err());
        assert!(FrameHeader::peek(&[1, 4, 0]).is_err());
        assert_eq!(
            FrameHeader::peek(&vec![0; MAX_FRAME_LEN + 1]),
            Err(Error::TooLarge)
        );
    }
}
