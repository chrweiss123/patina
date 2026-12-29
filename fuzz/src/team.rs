// SPDX-License-Identifier: GPL-3.0-or-later
//! Relay management and the shared storage (`patina_link::team`): the team log's entries and
//! actions, the storage envelopes and plaintexts, admin codes, the bodies of the `Team` relay
//! frames, and the rules themselves (a sequence of actions by fixed members against one
//! in-memory relay).
//!
//! Besides "never panics": every decoder is canonical (what decodes encodes to the same
//! bytes), random signatures never verify, and the rules keep their invariants: a refused
//! entry changes nothing, the team never loses its last Active Admin, folder keys only reach
//! Active readers, and a client verifying the produced log reaches the same state.

use std::sync::OnceLock;

use patina_link::kem::{KemPublicKey, KemSecretKey};
use patina_link::relay::AccessKey;
use patina_link::sign::{SigningKey, VerifyingKey};
use patina_link::team::crypto::{Envelope, Plaintext};
use patina_link::team::wire::{Reply, Request};
use patina_link::team::{
    verify_chain, Action, AdminCode, ApplyContext, Entry, Features, FolderId, MemberId, Proposal,
    Rights, Role, Settings, State, Status, SEALED_NAME_LEN, WRAPPED_KEY_LEN,
};

fn relay() -> &'static SigningKey {
    static R: OnceLock<SigningKey> = OnceLock::new();
    R.get_or_init(|| SigningKey::from_seed(&[7; 64]))
}

fn relay_public() -> &'static VerifyingKey {
    static R: OnceLock<VerifyingKey> = OnceLock::new();
    R.get_or_init(|| relay().verifying_key())
}

/// Five fixed devices (access keys) and their member ids.
fn members() -> &'static [(AccessKey, MemberId)] {
    static M: OnceLock<Vec<(AccessKey, MemberId)>> = OnceLock::new();
    M.get_or_init(|| {
        (1..=5u8)
            .map(|i| {
                let k = AccessKey::from_bytes(&[i; 32]);
                let id = MemberId(k.verifier());
                (k, id)
            })
            .collect()
    })
}

fn storage_key() -> &'static KemPublicKey {
    static K: OnceLock<KemPublicKey> = OnceLock::new();
    K.get_or_init(|| KemSecretKey::from_seed(&[9; 32]).public_key())
}

const FOLDERS: [FolderId; 4] = [[1; 16], [2; 16], [3; 16], [4; 16]];
/// Most steps of one rules run (each signs and verifies two hybrid signatures).
const MAX_STEPS: usize = 12;

fn features(bits: u8) -> Features {
    Features::from_bits(bits & 7).unwrap_or(Features::NONE)
}

fn settings(bits: u8) -> Settings {
    Settings {
        approval_required: bits & 8 != 0,
        members_can_approve: bits & 16 != 0,
        default_features: features(bits),
    }
}

/// One step of four bytes: operation, actor (high bit: relay-authorized), two arguments.
fn action(state: &State, op: u8, x: u8, y: u8) -> Action {
    let m = |i: u8| members()[usize::from(i) % 5].1;
    let f = |i: u8| FOLDERS[usize::from(i) % 4];
    match op % 18 {
        0 => Action::Genesis {
            settings: settings(x),
        },
        1 => Action::AdminByCode,
        2 => Action::Approve {
            member: m(x),
            name: format!("device {}", x % 5),
        },
        3 => Action::SetRole {
            member: m(x),
            role: [Role::Member, Role::Approver, Role::Admin][usize::from(y % 3)],
        },
        4 => Action::Block { member: m(x) },
        5 => Action::Unblock { member: m(x) },
        6 => Action::Remove { member: m(x) },
        7 => Action::SetFeatures {
            member: (x % 6 != 5).then(|| m(x)),
            features: (y & 8 == 0 || x % 6 == 5).then(|| features(y)),
        },
        8 => Action::SetSettings {
            settings: settings(x),
        },
        9 => Action::Invite {
            id: [x % 4; 8],
            name: "invite".into(),
            expires: 1,
            uses: 1,
        },
        10 => Action::Withdraw { id: [x % 4; 8] },
        11 => Action::StorageKey {
            kem_public: storage_key().clone(),
        },
        12 => Action::Folder {
            id: f(x),
            parent: (y % 5 != 4).then(|| f(y)),
            epoch: 0,
            name_sealed: vec![0; SEALED_NAME_LEN],
            // A creation commits to its key, a rename does not (mostly right, sometimes not).
            commit: (state.folder(&f(x)).is_none() != (y & 0x80 != 0)).then_some([y; 32]),
        },
        13 => Action::Rights {
            folder: f(x),
            member: m(y),
            rights: match (x >> 2) % 5 {
                0 => None,
                1 => Some(Rights::NONE),
                2 => Some(Rights::READ),
                3 => Some(Rights::WRITE),
                _ => Some(Rights::MANAGE),
            },
        },
        // Bindings and vouches: the rules only check their form; trust is the client's.
        15 => Action::Bind {
            sig: patina_link::sign::Signature::from_bytes(&[x; patina_link::sign::HYBRID_SIG_LEN])
                .expect("length"),
        },
        16 => Action::Vouch {
            member: m(x),
            storage_key: if y & 1 == 0 {
                patina_link::team::trust::storage_key_hash(storage_key())
            } else {
                [y; 48]
            },
        },
        17 => Action::Unvouch { member: m(x) },
        _ => {
            let folder = f(x);
            let current = state.current_epoch(&folder).unwrap_or(0);
            Action::FolderKey {
                folder,
                epoch: current.saturating_add(u32::from(y % 3)).saturating_sub(1),
                recipient: m(y >> 2),
                wrapped: vec![0; WRAPPED_KEY_LEN],
                // Only the entry that starts an epoch commits to its key.
                commit: ((y % 3 == 2) != (x & 0x80 != 0)).then_some([x; 32]),
            }
        }
    }
}

fn check_invariants(state: &State) {
    if state.is_active() {
        let admins = state
            .members()
            .values()
            .filter(|m| m.status == Status::Active && m.role == Role::Admin)
            .count();
        assert!(admins >= 1, "the last admin was lost");
    }
    for (id, f) in state.folders() {
        if let Some(p) = f.parent {
            assert!(state.folder(&p).is_some(), "orphan folder");
            assert_ne!(p, *id);
        }
        // Nobody who cannot read holds the current key unless a rekey is flagged.
        if let Some(holders) = f.held.get(&f.epoch) {
            let stale = holders
                .iter()
                .any(|m| !state.effective_rights(m, id).contains(Rights::READ));
            assert!(
                !stale || f.needs_rekey,
                "a lost reader holds the key, no rekey flagged"
            );
        }
    }
}

fn rules(data: &[u8]) {
    let mut state = State::new(relay_public());
    let mut log: Vec<Entry> = Vec::new();
    for step in data.chunks_exact(4).take(MAX_STEPS) {
        let (key, _) = &members()[usize::from(step[1] & 0x7f) % 5];
        let ctx = ApplyContext {
            relay_authorized: step[1] & 0x80 != 0,
        };
        let a = action(&state, step[0], step[2], step[3]);
        let Ok(p) = Proposal::sign_as_actor(
            key,
            state.relay_fp(),
            state.next_seq(),
            state.head(),
            1_800_000_000,
            a,
        ) else {
            return;
        };
        let (seq, head) = (state.next_seq(), state.head());
        match state.accept(p, relay(), ctx) {
            Ok(e) => {
                assert_eq!(state.head(), e.hash());
                log.push(e);
            }
            Err(_) => {
                assert_eq!(
                    (state.next_seq(), state.head()),
                    (seq, head),
                    "refused but changed"
                );
            }
        }
        check_invariants(&state);
    }
    let client = verify_chain(relay_public(), &log).expect("the relay's own log verifies");
    assert_eq!(client.head(), state.head());
    assert_eq!(client.members(), state.members());
    assert_eq!(client.folders(), state.folders());
}

/// First byte picks: an entry, a proposal, an action, an envelope, a plaintext, an admin
/// code, or a run of the rules.
pub fn team_entry(data: &[u8]) {
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    match select % 7 {
        0 => {
            if let Ok(e) = Entry::decode(rest) {
                assert_eq!(e.encode(), rest, "entries are canonical");
                assert!(e.verify(relay_public()).is_err(), "a random entry verified");
            }
        }
        1 => {
            if let Ok(p) = Proposal::decode(rest) {
                assert_eq!(p.encode(), rest, "proposals are canonical");
            }
        }
        2 => {
            if let Ok(a) = Action::decode(rest) {
                assert_eq!(a.encode(), rest, "actions are canonical");
            }
        }
        3 => {
            if let Ok(e) = Envelope::decode(rest) {
                assert_eq!(e.encode(), rest, "envelopes are canonical");
            }
        }
        4 => {
            if let Ok(p) = Plaintext::decode(rest) {
                assert_eq!(p.encode().expect("re-encodes").as_slice(), rest);
            }
        }
        5 => {
            let text = String::from_utf8_lossy(rest);
            if let Some(c) = AdminCode::parse(&text) {
                let shown = c.display();
                assert_eq!(shown.len(), 29);
                assert_eq!(AdminCode::parse(&shown), Some(c.clone()));
                assert!(c.matches(&c.hash()));
            }
        }
        _ => rules(rest),
    }
}

/// First byte picks: a request body or a reply body.
pub fn team_wire(data: &[u8]) {
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    if select % 2 == 0 {
        if let Ok(r) = Request::decode(rest) {
            assert_eq!(r.encode(), rest, "requests are canonical");
        }
    } else if let Ok(r) = Reply::decode(rest) {
        assert_eq!(r.encode(), rest, "replies are canonical");
    }
}
