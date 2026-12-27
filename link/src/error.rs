//! The one error type of the crate.
//!
//! Errors never carry secret material, and none of them says *which* check failed inside an
//! authenticated decryption (a wrong key, a tampered byte and a replayed frame of an old key all
//! look alike), so an attacker learns nothing from them. [`Error::is_silent`] tells the caller
//! when it must not answer at all: a device that does not know the sender stays mute, so an
//! unpaired device cannot even tell whether anybody is listening.

use std::fmt;

/// Everything that can go wrong in `patina-link`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The bytes do not parse: wrong length, bad tag, trailing data. The text names the field.
    Malformed(&'static str),
    /// A length field or a whole message is above the protocol limits.
    TooLarge,
    /// The protocol version is not one this build speaks.
    UnsupportedVersion(u8),
    /// The peer offered or chose an algorithm suite below the required one (or none at all).
    Downgrade,
    /// An authenticated decryption failed: wrong key, tampered data, wrong code.
    Decrypt,
    /// A signature or a certificate chain does not verify.
    BadSignature,
    /// The sender is not a paired device. Never answer this (see [`Error::is_silent`]).
    UnknownPeer,
    /// A frame or a handshake was seen before (counter, timestamp or window check).
    Replay,
    /// A call in the wrong order of a state machine (e.g. reading the same message twice).
    State,
    /// The session used up its keys (time, data volume or message count): rekey or reconnect.
    Expired,
    /// The operating system's random number generator failed.
    Rng,
    /// A cryptographic primitive refused its input (e.g. an invalid public key).
    Crypto(&'static str),
}

impl Error {
    /// Whether the receiver must drop the message without any answer: an unknown sender, a
    /// message that does not decrypt, or a replay. Answering would let a stranger probe whether
    /// a device is present (the order: unknown devices get no answer).
    pub fn is_silent(&self) -> bool {
        matches!(self, Error::UnknownPeer | Error::Decrypt | Error::Replay)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Malformed(what) => write!(f, "malformed message ({what})"),
            Error::TooLarge => f.write_str("message above the protocol limits"),
            Error::UnsupportedVersion(v) => write!(f, "unsupported protocol version {v}"),
            Error::Downgrade => f.write_str("algorithm downgrade refused"),
            Error::Decrypt => f.write_str("authenticated decryption failed"),
            Error::BadSignature => f.write_str("signature or certificate does not verify"),
            Error::UnknownPeer => f.write_str("unknown peer"),
            Error::Replay => f.write_str("replayed message"),
            Error::State => f.write_str("message out of order"),
            Error::Expired => f.write_str("session keys used up; rekey needed"),
            Error::Rng => f.write_str("random number generator failed"),
            Error::Crypto(what) => write!(f, "cryptographic input refused ({what})"),
        }
    }
}

impl std::error::Error for Error {}

/// Result with the crate's error.
pub type Result<T> = std::result::Result<T, Error>;
