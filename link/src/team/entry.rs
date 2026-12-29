//! Entries of the team log: the actor-signed [`Proposal`] a member sends, and the [`Entry`] the
//! relay countersigns and appends.

use std::ops::Deref;

use zeroize::Zeroizing;

use super::types::{Action, Hash};
use crate::error::{Error, Result};
use crate::primitives::{hkdf_expand, hkdf_extract, sha384};
use crate::relay::AccessKey;
use crate::sign::{
    Signature, SigningKey, VerifyingKey, HYBRID_PUBLIC_LEN, HYBRID_SEED_LEN, HYBRID_SIG_LEN,
};
use crate::wire::{Reader, Writer};

/// Largest encoded entry (both signatures included).
pub const MAX_ENTRY_LEN: usize = 96 * 1024;
/// How far an entry's time may be from the relay's clock (seconds).
pub const MAX_CLOCK_SKEW: u64 = 600;

/// Signature context of the actor's signature.
const ENTRY_CONTEXT: &[u8] = b"patina-team-entry-v1";
/// Signature context of the relay's countersignature.
const RELAY_CONTEXT: &[u8] = b"patina-team-relay-v1";
/// Label of the genesis link.
const GENESIS_LABEL: &[u8] = b"patina-team-genesis-v1";

/// What identifies the relay inside signatures and key derivations: SHA-384 of its public
/// identity key (the full 48-byte hash; the fingerprint people compare is its first 32 bytes).
pub fn relay_fingerprint(relay: &VerifyingKey) -> Hash {
    sha384(relay.as_bytes())
}

/// The `prev` of entry 0: `SHA-384("patina-team-genesis-v1" || relay public key)`.
pub fn genesis_prev(relay: &VerifyingKey) -> Hash {
    let mut m = GENESIS_LABEL.to_vec();
    m.extend_from_slice(relay.as_bytes());
    sha384(&m)
}

/// The hybrid signing key of an access key, derived exactly as `relay::AccessKey` derives it
/// for the relay hello (the test `access_key_derivation_matches_the_relay` checks this), so
/// [`super::MemberId::of`] of its public half is the key's verifier.
pub(crate) fn access_signing_key(key: &AccessKey) -> SigningKey {
    let prk = hkdf_extract(b"patina-relay access key v1", key.as_bytes());
    let mut seed = Zeroizing::new([0u8; HYBRID_SEED_LEN]);
    hkdf_expand(prk.as_ref(), b"signing seed", seed.as_mut());
    SigningKey::from_seed(&seed)
}

/// Signs `message` with an access key under a team context (envelopes use this too).
pub(crate) fn sign_with_access(
    key: &AccessKey,
    context: &[u8],
    message: &[u8],
) -> Result<Signature> {
    access_signing_key(key).sign(context, message)
}

/// An entry as the actor signed it: what a member sends in `Append`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// Position in the log (0 = genesis).
    pub seq: u64,
    /// Hash of the previous entry (its full encoding), or [`genesis_prev`] for seq 0.
    pub prev: Hash,
    /// Unix seconds, set by the actor (the relay accepts ±[`MAX_CLOCK_SKEW`]).
    pub time: u64,
    /// The actor's public access key.
    pub actor: VerifyingKey,
    /// What changes.
    pub action: Action,
    /// The actor's signature (see [`Proposal::signed_message`]).
    pub actor_sig: Signature,
}

impl Proposal {
    /// Makes and signs an entry with the device's access key for this relay. Signing `seq`
    /// and `prev` commits the actor to the history it saw: on a newer head the relay answers
    /// `Stale` and the client signs again.
    pub fn sign_as_actor(
        access_key: &AccessKey,
        relay_fp: &Hash,
        seq: u64,
        prev: Hash,
        time: u64,
        action: Action,
    ) -> Result<Self> {
        let key = access_signing_key(access_key);
        let actor = key.verifying_key();
        let message = Self::signed_message(relay_fp, seq, &prev, time, &actor, &action);
        let actor_sig = key.sign(ENTRY_CONTEXT, &message)?;
        Ok(Self {
            seq,
            prev,
            time,
            actor,
            action,
            actor_sig,
        })
    }

    /// What the actor signs (context `"patina-team-entry-v1"`):
    /// `relay_fp || seq || prev || time || actor || enc(action)`.
    pub fn signed_message(
        relay_fp: &Hash,
        seq: u64,
        prev: &Hash,
        time: u64,
        actor: &VerifyingKey,
        action: &Action,
    ) -> Vec<u8> {
        let mut w = Writer::new();
        w.raw(relay_fp)
            .u64(seq)
            .raw(prev)
            .u64(time)
            .raw(actor.as_bytes());
        action.write(&mut w);
        w.finish()
    }

    /// Checks the actor's signature for the relay with fingerprint `relay_fp`.
    pub fn verify_actor(&self, relay_fp: &Hash) -> Result<()> {
        let m = Self::signed_message(
            relay_fp,
            self.seq,
            &self.prev,
            self.time,
            &self.actor,
            &self.action,
        );
        self.actor.verify(ENTRY_CONTEXT, &m, &self.actor_sig)
    }

    /// The actor's member id.
    pub fn actor_id(&self) -> super::MemberId {
        super::MemberId::of(&self.actor)
    }

    /// Whether `time` is within [`MAX_CLOCK_SKEW`] of `now` (the relay's check).
    pub fn time_ok(&self, now: u64) -> bool {
        self.time.abs_diff(now) <= MAX_CLOCK_SKEW
    }

    /// The canonical encoding.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        self.write(&mut w);
        w.finish()
    }

    fn write(&self, w: &mut Writer) {
        let action = self.action.encode();
        w.u64(self.seq)
            .raw(&self.prev)
            .u64(self.time)
            .raw(self.actor.as_bytes())
            .bytes(&action)
            .raw(self.actor_sig.as_bytes());
    }

    fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            seq: r.u64("seq")?,
            prev: r.array::<48>("prev")?,
            time: r.u64("time")?,
            actor: VerifyingKey::from_bytes(r.raw(HYBRID_PUBLIC_LEN, "actor")?)?,
            action: Action::decode(r.bytes(MAX_ENTRY_LEN, "action")?)?,
            actor_sig: Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "actor signature")?)?,
        })
    }

    /// Strict decoding (at most [`MAX_ENTRY_LEN`] bytes, nothing trailing).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_ENTRY_LEN {
            return Err(Error::TooLarge);
        }
        let mut r = Reader::new(bytes);
        let p = Self::read(&mut r)?;
        r.finish("entry")?;
        Ok(p)
    }

    /// SHA-384 of the encoding: what the relay countersigns.
    pub fn hash(&self) -> Hash {
        sha384(&self.encode())
    }

    /// The relay's countersignature (with its identity key) makes the entry part of the log.
    pub fn countersign(self, relay_identity: &SigningKey) -> Result<Entry> {
        let relay_sig = relay_identity.sign(RELAY_CONTEXT, &self.hash())?;
        Ok(Entry {
            proposal: self,
            relay_sig,
        })
    }
}

/// An entry of the log: a [`Proposal`] and the relay's countersignature. Dereferences to the
/// proposal for its fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The actor-signed part.
    pub proposal: Proposal,
    /// The relay's signature over [`Proposal::hash`] (context `"patina-team-relay-v1"`).
    pub relay_sig: Signature,
}

impl Deref for Entry {
    type Target = Proposal;
    fn deref(&self) -> &Proposal {
        &self.proposal
    }
}

impl Entry {
    /// The canonical encoding: the proposal's, then the relay signature.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        self.proposal.write(&mut w);
        w.raw(self.relay_sig.as_bytes());
        w.finish()
    }

    /// Strict decoding (at most [`MAX_ENTRY_LEN`] bytes, nothing trailing).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_ENTRY_LEN {
            return Err(Error::TooLarge);
        }
        let mut r = Reader::new(bytes);
        let proposal = Proposal::read(&mut r)?;
        let relay_sig = Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "relay signature")?)?;
        r.finish("entry")?;
        Ok(Self {
            proposal,
            relay_sig,
        })
    }

    /// The entry's hash: SHA-384 of the full encoding (both signatures). The next entry's
    /// `prev`.
    pub fn hash(&self) -> Hash {
        sha384(&self.encode())
    }

    /// Checks the relay's countersignature.
    pub fn verify_relay(&self, relay: &VerifyingKey) -> Result<()> {
        relay.verify(RELAY_CONTEXT, &self.proposal.hash(), &self.relay_sig)
    }

    /// Checks both signatures (actor and relay).
    pub fn verify(&self, relay: &VerifyingKey) -> Result<()> {
        self.verify_relay(relay)?;
        self.proposal.verify_actor(&relay_fingerprint(relay))
    }
}
