//! Tests of the team log, its rules, the storage crypto and the wire bodies.

use std::sync::OnceLock;

use super::crypto::{
    key_commitment, key_matches, open_name, seal_name, unwrap_folder_key, wrap_folder_key,
    Envelope, FolderKey, Kind, Plaintext, ENVELOPE_CONTEXT, MAX_PLAINTEXT_LEN, PAD,
};
use super::entry::{access_signing_key, sign_with_access};
use super::wire::{
    InviteCode, Membership, ObjectInfo, PendingDevice, Reply, ReplyError, Request, StatusReply,
    MAX_BODY_LEN,
};
use super::*;
use crate::error::Error;
use crate::kem::{KemPublicKey, KemSecretKey};
use crate::relay::AccessKey;
use crate::sign::SigningKey;

// ---- helpers ----------------------------------------------------------------------------

fn storage_secret() -> &'static KemSecretKey {
    static K: OnceLock<KemSecretKey> = OnceLock::new();
    K.get_or_init(|| KemSecretKey::from_seed(&[42; 32]))
}

fn storage_public() -> KemPublicKey {
    storage_secret().public_key()
}

/// A relay with a team log in memory.
struct Team {
    relay: SigningKey,
    state: State,
    log: Vec<Entry>,
    now: u64,
}

impl Team {
    fn new() -> Self {
        let relay = SigningKey::generate().unwrap();
        let state = State::new(&relay.verifying_key());
        Self {
            relay,
            state,
            log: Vec::new(),
            now: 1_800_000_000,
        }
    }

    fn propose(&self, who: &AccessKey, action: Action) -> Proposal {
        Proposal::sign_as_actor(
            who,
            self.state.relay_fp(),
            self.state.next_seq(),
            self.state.head(),
            self.now,
            action,
        )
        .unwrap()
    }

    fn run(&mut self, who: &AccessKey, action: Action, code: bool) -> TeamResult<()> {
        let p = self.propose(who, action);
        let e = self.state.accept(
            p,
            &self.relay,
            ApplyContext {
                relay_authorized: code,
            },
        )?;
        self.log.push(e);
        Ok(())
    }

    fn act(&mut self, who: &AccessKey, action: Action) -> TeamResult<()> {
        self.run(who, action, false)
    }

    fn relay_public(&self) -> crate::sign::VerifyingKey {
        self.relay.verifying_key()
    }
}

fn id(k: &AccessKey) -> MemberId {
    MemberId(k.verifier())
}

fn key() -> AccessKey {
    AccessKey::generate().unwrap()
}

/// A team with an Admin, and Active members `b` and `c`.
fn team3() -> (Team, AccessKey, AccessKey, AccessKey) {
    let mut t = Team::new();
    let (a, b, c) = (key(), key(), key());
    t.run(
        &a,
        Action::Genesis {
            settings: Settings::default(),
        },
        true,
    )
    .unwrap();
    for (k, n) in [(&b, "bob"), (&c, "carol")] {
        t.act(
            &a,
            Action::Approve {
                member: id(k),
                name: n.into(),
            },
        )
        .unwrap();
    }
    (t, a, b, c)
}

const ROOT: FolderId = [1; 16];
const SUB: FolderId = [2; 16];
const SUBSUB: FolderId = [3; 16];

fn folder(id: FolderId, parent: Option<FolderId>) -> Action {
    Action::Folder {
        id,
        parent,
        epoch: 0,
        name_rev: 0,
        name_sealed: vec![0; SEALED_NAME_LEN],
        commit: Some([0; 32]),
    }
}

fn rights(f: FolderId, m: &AccessKey, r: Option<Rights>) -> Action {
    Action::Rights {
        folder: f,
        member: id(m),
        rights: r,
    }
}

fn fkey(f: FolderId, epoch: u32, to: &AccessKey) -> Action {
    Action::FolderKey {
        folder: f,
        epoch,
        recipient: id(to),
        wrapped: vec![0; WRAPPED_KEY_LEN],
        commit: None,
    }
}

/// The `FolderKey` that starts `epoch` (it carries the key commitment).
fn fkey_new(f: FolderId, epoch: u32, to: &AccessKey) -> Action {
    Action::FolderKey {
        folder: f,
        epoch,
        recipient: id(to),
        wrapped: vec![0; WRAPPED_KEY_LEN],
        commit: Some([epoch as u8; 32]),
    }
}

fn skey() -> Action {
    Action::StorageKey {
        kem_public: storage_public(),
    }
}

fn every_action() -> Vec<Action> {
    let m = MemberId([9; 32]);
    vec![
        Action::Genesis {
            settings: Settings {
                approval_required: false,
                members_can_approve: true,
                default_features: Features::REMOTE | Features::SHARE_STORAGE,
            },
        },
        Action::AdminByCode,
        Action::Approve {
            member: m,
            name: "Laptop Ä".into(),
        },
        Action::SetRole {
            member: m,
            role: Role::Approver,
        },
        Action::Block { member: m },
        Action::Unblock { member: m },
        Action::Remove { member: m },
        Action::SetFeatures {
            member: Some(m),
            features: None,
        },
        Action::SetFeatures {
            member: None,
            features: Some(Features::ALL),
        },
        Action::SetSettings {
            settings: Settings::default(),
        },
        Action::Invite {
            id: [5; 8],
            name: "ops".into(),
            expires: 77,
            uses: 3,
        },
        Action::Withdraw { id: [5; 8] },
        skey(),
        folder(ROOT, None),
        folder(SUB, Some(ROOT)),
        Action::Rights {
            folder: ROOT,
            member: m,
            rights: Some(Rights::WRITE),
        },
        Action::Rights {
            folder: ROOT,
            member: m,
            rights: None,
        },
        Action::FolderKey {
            folder: ROOT,
            epoch: 4,
            recipient: m,
            wrapped: vec![7; WRAPPED_KEY_LEN],
            commit: None,
        },
        Action::FolderKey {
            folder: ROOT,
            epoch: 5,
            recipient: m,
            wrapped: vec![7; WRAPPED_KEY_LEN],
            commit: Some([8; 32]),
        },
        Action::Bind {
            sig: crate::sign::Signature::from_bytes(&[7; crate::sign::HYBRID_SIG_LEN]).unwrap(),
        },
    ]
}

// ---- encoding ---------------------------------------------------------------------------

#[test]
fn access_key_derivation_matches_the_relay() {
    let k = key();
    assert!(access_signing_key(&k).verifying_key() == k.public());
    assert_eq!(MemberId::of(&k.public()), id(&k));
}

#[test]
fn actions_round_trip_and_truncations_fail() {
    for a in every_action() {
        let bytes = a.encode();
        assert_eq!(Action::decode(&bytes).unwrap(), a, "{}", a.kind());
        for cut in 0..bytes.len().min(80) {
            assert!(
                Action::decode(&bytes[..cut]).is_err(),
                "{} cut {cut}",
                a.kind()
            );
        }
        let mut long = bytes.clone();
        long.push(0);
        assert!(Action::decode(&long).is_err(), "{} trailing", a.kind());
    }
}

#[test]
fn actions_refuse_non_canonical_values() {
    let m = [9u8; 32];
    let cases: Vec<Vec<u8>> = vec![
        vec![0],
        vec![99],
        // Genesis with a bool of 2 and with an unknown feature bit.
        vec![1, 2, 0, 0],
        vec![1, 1, 0, 8],
        // SetRole 3.
        [&[4][..], &m, &[3]].concat(),
        // SetFeatures with neither member nor features; option flag 2.
        vec![8, 0, 0],
        vec![8, 2, 0],
        // Rights WRITE without READ (2) is not canonical.
        [&[14][..], &[1; 16], &m, &[1, 2]].concat(),
        // Invite with 0 uses.
        [
            &[10][..],
            &[5; 8],
            &[0, 0, 0, 1],
            b"x",
            &[0; 8],
            &[0, 0, 0, 0],
        ]
        .concat(),
        // Approve with a control character, an empty and a too long name.
        [&[3][..], &m, &[0, 0, 0, 2], b"a\n"].concat(),
        [&[3][..], &m, &[0, 0, 0, 0]].concat(),
        [&[3][..], &m, &[0, 0, 0, 65], &[b'a'; 65]].concat(),
        [&[3][..], &m, &[0, 0, 0, 2], b" a"].concat(),
    ];
    for c in cases {
        assert!(Action::decode(&c).is_err(), "{c:?}");
    }
    assert_eq!(Rights::from_bits(4), Some(Rights::MANAGE));
    assert_eq!(Rights::from_bits(2), Some(Rights::WRITE));
    assert_eq!(Rights::from_bits(8), None);
    assert!(Rights::MANAGE.contains(Rights::READ));
    assert!(!Rights::READ.contains(Rights::WRITE));
}

#[test]
fn entries_round_trip_and_refuse_damage() {
    let mut t = Team::new();
    let a = key();
    t.run(
        &a,
        Action::Genesis {
            settings: Settings::default(),
        },
        true,
    )
    .unwrap();
    let e = &t.log[0];
    let bytes = e.encode();
    assert!(bytes.len() <= MAX_ENTRY_LEN);
    assert_eq!(&Entry::decode(&bytes).unwrap(), e);
    let p = e.proposal.encode();
    assert_eq!(Proposal::decode(&p).unwrap(), e.proposal);
    for cut in [0, 1, 8, 56, 64, bytes.len() / 2, bytes.len() - 1] {
        assert!(Entry::decode(&bytes[..cut]).is_err(), "cut {cut}");
    }
    let mut long = bytes.clone();
    long.push(0);
    assert!(Entry::decode(&long).is_err());
    assert!(
        Proposal::decode(&bytes).is_err(),
        "relay signature is trailing data"
    );
    assert_eq!(
        Entry::decode(&vec![0; MAX_ENTRY_LEN + 1]),
        Err(Error::TooLarge)
    );
    assert_eq!(e.hash(), crate::primitives::sha384(&bytes));
    assert_eq!(t.state.genesis_hash(), Some(e.hash()));
    assert_eq!(e.prev, genesis_prev(&t.relay_public()));
}

// ---- signatures -------------------------------------------------------------------------

#[test]
fn signatures_cover_every_field() {
    let mut t = Team::new();
    let a = key();
    t.run(
        &a,
        Action::Genesis {
            settings: Settings::default(),
        },
        true,
    )
    .unwrap();
    let relay = t.relay_public();
    let fp = relay_fingerprint(&relay);
    let e = t.log[0].clone();
    e.verify(&relay).unwrap();

    let mut x = e.clone();
    x.proposal.seq = 1;
    assert!(x.proposal.verify_actor(&fp).is_err());
    let mut x = e.clone();
    x.proposal.prev[0] ^= 1;
    assert!(x.proposal.verify_actor(&fp).is_err());
    let mut x = e.clone();
    x.proposal.time += 1;
    assert!(x.proposal.verify_actor(&fp).is_err());
    let mut x = e.clone();
    x.proposal.action = Action::Genesis {
        settings: Settings {
            members_can_approve: true,
            ..Settings::default()
        },
    };
    assert!(x.proposal.verify_actor(&fp).is_err());
    // Another actor key with the same signature.
    let mut x = e.clone();
    x.proposal.actor = key().public();
    assert!(x.proposal.verify_actor(&fp).is_err());
    // Another relay.
    let other = SigningKey::generate().unwrap().verifying_key();
    assert!(e.proposal.verify_actor(&relay_fingerprint(&other)).is_err());
    assert!(e.verify_relay(&other).is_err());
    // A tampered proposal breaks the relay signature too.
    let mut x = e.clone();
    x.proposal.time += 1;
    assert!(x.verify_relay(&relay).is_err());
}

#[test]
fn clock_skew_window() {
    let t = Team::new();
    let p = t.propose(&key(), Action::AdminByCode);
    assert!(p.time_ok(t.now + MAX_CLOCK_SKEW));
    assert!(p.time_ok(t.now - MAX_CLOCK_SKEW));
    assert!(!p.time_ok(t.now + MAX_CLOCK_SKEW + 1));
}

// ---- chain ------------------------------------------------------------------------------

#[test]
fn chain_verifies_and_refuses_manipulation() {
    let (mut t, a, b, _c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&b, skey()).unwrap();
    let relay = t.relay_public();
    let s = verify_chain(&relay, &t.log).unwrap();
    assert_eq!(s.head(), t.state.head());
    assert_eq!(s.next_seq(), t.log.len() as u64);
    assert_eq!(s.genesis_hash(), t.state.genesis_hash());

    // Reordered.
    let mut r = t.log.clone();
    r.swap(1, 2);
    assert_eq!(verify_chain(&relay, &r).err(), Some(TeamError::BadLink));
    // Missing entry.
    let mut m = t.log.clone();
    m.remove(2);
    assert_eq!(verify_chain(&relay, &m).err(), Some(TeamError::BadLink));
    // Tampered entry (relay signature no longer matches).
    let mut x = t.log.clone();
    x[3].proposal.time += 1;
    assert_eq!(
        verify_chain(&relay, &x).err(),
        Some(TeamError::BadSignature)
    );
    // Wrong relay key.
    let other = SigningKey::generate().unwrap().verifying_key();
    assert!(verify_chain(&other, &t.log).is_err());
    // A fork: another entry with an existing seq, even countersigned, does not link.
    let mut fork = Team {
        relay: t.relay.clone(),
        state: verify_chain(&relay, &t.log[..2]).unwrap(),
        log: t.log[..2].to_vec(),
        now: t.now,
    };
    fork.act(
        &a,
        Action::Approve {
            member: MemberId([7; 32]),
            name: "mallory".into(),
        },
    )
    .unwrap();
    let mut forked = t.log.clone();
    forked.insert(2, fork.log[2].clone());
    assert_eq!(
        verify_chain(&relay, &forked).err(),
        Some(TeamError::BadLink)
    );
    // The relay re-signing a changed entry still breaks the actor's signature.
    let mut resigned = t.log.clone();
    let mut p = resigned[1].proposal.clone();
    p.action = Action::Approve {
        member: MemberId([7; 32]),
        name: "mallory".into(),
    };
    resigned[1] = p.countersign(&t.relay).unwrap();
    assert_eq!(
        verify_chain(&relay, &resigned).err(),
        Some(TeamError::BadSignature)
    );
}

#[test]
fn stale_proposals_are_refused() {
    let (mut t, a, b, _c) = team3();
    let stale = t.propose(&b, skey());
    t.act(&a, folder(ROOT, None)).unwrap();
    assert_eq!(
        t.state.check(&stale, ApplyContext::default()),
        Err(TeamError::BadLink)
    );
}

// ---- rules ------------------------------------------------------------------------------

#[test]
fn genesis_needs_the_code_and_happens_once() {
    let mut t = Team::new();
    let (a, b) = (key(), key());
    let g = || Action::Genesis {
        settings: Settings::default(),
    };
    assert!(!t.state.is_active());
    assert_eq!(t.act(&a, g()), Err(TeamError::NeedsCode));
    assert_eq!(
        t.run(&a, Action::AdminByCode, true),
        Err(TeamError::Genesis)
    );
    assert_eq!(t.run(&a, skey(), true), Err(TeamError::Genesis));
    t.run(&a, g(), true).unwrap();
    assert!(t.state.is_active());
    assert_eq!(t.state.role_of(&id(&a)), Some(Role::Admin));
    // A second genesis fails even with a valid code.
    assert_eq!(t.run(&b, g(), true), Err(TeamError::Genesis));
}

#[test]
fn admin_by_code_needs_the_relay() {
    let (mut t, a, b, _c) = team3();
    let n = key();
    assert_eq!(t.act(&n, Action::AdminByCode), Err(TeamError::NeedsCode));
    t.run(&n, Action::AdminByCode, true).unwrap();
    assert_eq!(t.state.role_of(&id(&n)), Some(Role::Admin));
    t.run(&b, Action::AdminByCode, true).unwrap();
    assert_eq!(t.state.role_of(&id(&b)), Some(Role::Admin));
    assert_eq!(
        t.run(&a, Action::AdminByCode, true),
        Err(TeamError::NoChange)
    );
    // A blocked member cannot use a code to come back.
    t.act(&a, Action::Block { member: id(&b) }).unwrap();
    assert_eq!(
        t.run(&b, Action::AdminByCode, true),
        Err(TeamError::NotActive)
    );
    // And a client accepts the countersigned AdminByCode entries.
    verify_chain(&t.relay_public(), &t.log).unwrap();
}

#[test]
fn strangers_blocked_and_removed_members_cannot_act() {
    let (mut t, a, b, c) = team3();
    let stranger = key();
    assert_eq!(t.act(&stranger, skey()), Err(TeamError::NotActive));
    t.act(&a, Action::Block { member: id(&b) }).unwrap();
    assert_eq!(t.state.status_of(&id(&b)), Some(Status::Blocked));
    assert_eq!(t.act(&b, skey()), Err(TeamError::NotActive));
    assert_eq!(t.state.features_of(&id(&b)), Features::NONE);
    t.act(&a, Action::Unblock { member: id(&b) }).unwrap();
    t.act(&b, skey()).unwrap();
    t.act(&a, Action::Remove { member: id(&c) }).unwrap();
    assert_eq!(t.act(&c, skey()), Err(TeamError::NotActive));
    assert_eq!(
        t.act(&a, Action::Unblock { member: id(&c) }),
        Err(TeamError::UnknownMember)
    );
    assert_eq!(
        t.act(
            &a,
            Action::Approve {
                member: id(&c),
                name: "again".into()
            }
        ),
        Err(TeamError::MemberExists),
        "removal is final"
    );
}

#[test]
fn approvers_are_limited() {
    let (mut t, a, b, c) = team3();
    t.act(
        &a,
        Action::SetRole {
            member: id(&b),
            role: Role::Approver,
        },
    )
    .unwrap();
    // An approver cannot promote, cannot block an admin, can block a member.
    assert_eq!(
        t.act(
            &b,
            Action::SetRole {
                member: id(&c),
                role: Role::Admin
            }
        ),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(
        t.act(&b, Action::Block { member: id(&a) }),
        Err(TeamError::NotAuthorized)
    );
    t.act(&b, Action::Block { member: id(&c) }).unwrap();
    t.act(&b, Action::Unblock { member: id(&c) }).unwrap();
    assert_eq!(
        t.act(&b, Action::Remove { member: id(&c) }),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(
        t.act(
            &b,
            Action::SetSettings {
                settings: Settings::default()
            }
        ),
        Err(TeamError::NotAuthorized)
    );
    // Approving: approver yes, member only with members_can_approve.
    t.act(
        &b,
        Action::Approve {
            member: MemberId([1; 32]),
            name: "d1".into(),
        },
    )
    .unwrap();
    let approve = |n: u8| Action::Approve {
        member: MemberId([n; 32]),
        name: format!("d{n}"),
    };
    assert_eq!(t.act(&c, approve(2)), Err(TeamError::NotAuthorized));
    assert!(!t.state.can_approve(&id(&c)));
    t.act(
        &a,
        Action::SetSettings {
            settings: Settings {
                members_can_approve: true,
                ..Settings::default()
            },
        },
    )
    .unwrap();
    assert!(t.state.can_approve(&id(&c)));
    t.act(&c, approve(2)).unwrap();
    // Approving an existing member again fails.
    assert_eq!(t.act(&c, approve(2)), Err(TeamError::MemberExists));
}

#[test]
fn the_last_admin_stays() {
    let (mut t, a, b, _c) = team3();
    let demote = |k: &AccessKey| Action::SetRole {
        member: id(k),
        role: Role::Member,
    };
    assert_eq!(t.act(&a, demote(&a)), Err(TeamError::LastAdmin));
    assert_eq!(
        t.act(&a, Action::Block { member: id(&a) }),
        Err(TeamError::LastAdmin)
    );
    assert_eq!(
        t.act(&a, Action::Remove { member: id(&a) }),
        Err(TeamError::LastAdmin)
    );
    t.act(
        &a,
        Action::SetRole {
            member: id(&b),
            role: Role::Admin,
        },
    )
    .unwrap();
    t.act(&b, Action::Block { member: id(&a) }).unwrap();
    // b is now the only *active* admin.
    assert_eq!(t.act(&b, demote(&b)), Err(TeamError::LastAdmin));
    t.act(&b, Action::Unblock { member: id(&a) }).unwrap();
    t.act(&b, demote(&a)).unwrap();
    assert_eq!(t.state.role_of(&id(&a)), Some(Role::Member));
}

#[test]
fn features_default_and_override() {
    let (mut t, a, b, c) = team3();
    assert_eq!(t.state.features_of(&id(&a)), Features::ALL);
    assert_eq!(t.state.features_of(&id(&b)), Features::NONE);
    t.act(
        &a,
        Action::SetFeatures {
            member: None,
            features: Some(Features::REMOTE),
        },
    )
    .unwrap();
    t.act(
        &a,
        Action::SetFeatures {
            member: Some(id(&c)),
            features: Some(Features::SHARE_STORAGE),
        },
    )
    .unwrap();
    assert_eq!(t.state.features_of(&id(&b)), Features::REMOTE);
    assert_eq!(t.state.features_of(&id(&c)), Features::SHARE_STORAGE);
    assert_eq!(
        t.act(
            &b,
            Action::SetFeatures {
                member: Some(id(&b)),
                features: Some(Features::ALL)
            }
        ),
        Err(TeamError::NotAuthorized)
    );
}

#[test]
fn invitations_are_recorded_once() {
    let (mut t, a, b, _c) = team3();
    let inv = Action::Invite {
        id: [3; 8],
        name: "laptop".into(),
        expires: 5,
        uses: 1,
    };
    assert_eq!(t.act(&b, inv.clone()), Err(TeamError::NotAuthorized));
    t.act(&a, inv.clone()).unwrap();
    assert_eq!(t.act(&a, inv), Err(TeamError::BadInvite));
    t.act(&a, Action::Withdraw { id: [3; 8] }).unwrap();
    assert!(t.state.invites()[&[3; 8]].withdrawn);
    assert_eq!(
        t.act(&a, Action::Withdraw { id: [3; 8] }),
        Err(TeamError::BadInvite)
    );
}

#[test]
fn folders_and_rights_inherit_and_override() {
    let (mut t, a, b, c) = team3();
    assert_eq!(t.act(&b, folder(ROOT, None)), Err(TeamError::NotAuthorized));
    t.act(&a, folder(ROOT, None)).unwrap();
    // The same id again is a rename (MANAGE on it), without a key commitment, for the next
    // revision of the name.
    let mut rename_root = folder(ROOT, None);
    if let Action::Folder {
        commit, name_rev, ..
    } = &mut rename_root
    {
        *commit = None;
        *name_rev = 1;
    }
    t.act(&a, rename_root).unwrap();
    assert_eq!(t.state.folder(&ROOT).unwrap().name_rev, 1);
    assert_eq!(
        t.act(&a, folder(SUB, Some([9; 16]))),
        Err(TeamError::UnknownFolder)
    );
    t.act(&a, folder(SUB, Some(ROOT))).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    // b manages ROOT, so SUB too; once a confirmed it in SUB (it counts there), it can make
    // subfolders below SUB.
    assert_eq!(t.state.effective_rights(&id(&b), &SUB), Rights::MANAGE);
    assert_eq!(
        t.act(&b, folder(SUBSUB, Some(SUB))),
        Err(TeamError::NotAuthorized)
    );
    for k in [&a, &b] {
        t.act(k, skey()).unwrap();
        t.act(&a, fkey(SUB, 0, k)).unwrap();
    }
    t.act(&b, folder(SUBSUB, Some(SUB))).unwrap();
    // An override on SUB limits b there and below.
    t.act(&a, rights(SUB, &b, Some(Rights::READ))).unwrap();
    assert_eq!(t.state.effective_rights(&id(&b), &SUB), Rights::READ);
    assert_eq!(t.state.effective_rights(&id(&b), &SUBSUB), Rights::READ);
    assert_eq!(t.state.effective_rights(&id(&b), &ROOT), Rights::MANAGE);
    assert_eq!(t.state.effective_rights(&id(&c), &ROOT), Rights::NONE);
    assert_eq!(t.state.children(None), vec![ROOT]);
    assert_eq!(t.state.subtree(&ROOT), vec![ROOT, SUB, SUBSUB]);
    // Clearing the override inherits again.
    t.act(&a, rights(SUB, &b, None)).unwrap();
    assert_eq!(t.state.effective_rights(&id(&b), &SUBSUB), Rights::MANAGE);
    assert_eq!(t.act(&a, rights(SUB, &b, None)), Err(TeamError::NoChange));
    // Renaming keeps the parent and uses the current epoch.
    let rename = |epoch, name_rev, commit| Action::Folder {
        id: SUB,
        parent: Some(ROOT),
        epoch,
        name_rev,
        name_sealed: vec![0; SEALED_NAME_LEN],
        commit,
    };
    // A rename carries no key commitment.
    assert_eq!(t.act(&b, folder(SUB, Some(ROOT))), Err(TeamError::Invalid));
    assert_eq!(
        t.act(&b, rename(0, 1, Some([0; 32]))),
        Err(TeamError::Invalid)
    );
    // ... and is for the next revision of the name, no other.
    assert_eq!(t.act(&b, rename(0, 0, None)), Err(TeamError::Invalid));
    assert_eq!(t.act(&b, rename(0, 2, None)), Err(TeamError::Invalid));
    t.act(&b, rename(0, 1, None)).unwrap();
    assert_eq!(t.act(&b, rename(0, 1, None)), Err(TeamError::Invalid));
    assert_eq!(t.act(&b, rename(1, 2, None)), Err(TeamError::BadEpoch));
    assert_eq!(t.act(&b, folder(SUB, None)), Err(TeamError::FolderExists));
    // New folders start at epoch 0.
    assert_eq!(
        t.act(
            &a,
            Action::Folder {
                id: [8; 16],
                parent: None,
                epoch: 1,
                name_rev: 0,
                name_sealed: vec![0; SEALED_NAME_LEN],
                commit: Some([0; 32]),
            }
        ),
        Err(TeamError::BadEpoch)
    );
    // ... and commit to their key.
    assert_eq!(
        t.act(
            &a,
            Action::Folder {
                id: [8; 16],
                parent: None,
                epoch: 0,
                name_rev: 0,
                name_sealed: vec![0; SEALED_NAME_LEN],
                commit: None,
            }
        ),
        Err(TeamError::Invalid)
    );
}

#[test]
fn no_privilege_escalation_through_rights() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, folder(SUB, Some(ROOT))).unwrap();
    // A member grants itself MANAGE.
    assert_eq!(
        t.act(&b, rights(ROOT, &b, Some(Rights::MANAGE))),
        Err(TeamError::NotAuthorized)
    );
    // A writer grants READ to others.
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    assert_eq!(
        t.act(&b, rights(ROOT, &c, Some(Rights::READ))),
        Err(TeamError::NotAuthorized)
    );
    // A manager of ROOT with only READ on SUB cannot give MANAGE on ROOT to somebody (it
    // would reach SUB, where it holds less).
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    t.act(&a, rights(SUB, &b, Some(Rights::READ))).unwrap();
    assert_eq!(
        t.act(&b, rights(ROOT, &c, Some(Rights::MANAGE))),
        Err(TeamError::NotAuthorized)
    );
    // ... but may give READ (held everywhere below).
    t.act(&b, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    // ... and may not lift its own override on SUB.
    assert_eq!(
        t.act(&b, rights(SUB, &b, None)),
        Err(TeamError::NotAuthorized)
    );
    // Rights set for a blocked member count once it is unblocked: the same limit applies.
    t.act(&a, Action::Block { member: id(&c) }).unwrap();
    assert_eq!(
        t.act(&b, rights(ROOT, &c, Some(Rights::MANAGE))),
        Err(TeamError::NotAuthorized)
    );
    // A blocked member cannot act at all.
    assert_eq!(
        t.act(&c, folder([4; 16], Some(ROOT))),
        Err(TeamError::NotActive)
    );
}

#[test]
fn managers_cannot_lock_out_peers_or_superiors() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, folder(SUB, Some(ROOT))).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::MANAGE))).unwrap();
    // Peers on ROOT: neither restricts the other, on ROOT or below.
    assert_eq!(
        t.act(&b, rights(ROOT, &c, Some(Rights::READ))),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(
        t.act(&b, rights(SUB, &c, Some(Rights::NONE))),
        Err(TeamError::NotAuthorized)
    );
    // Nobody but an Admin touches an Admin's entries.
    assert_eq!(
        t.act(&b, rights(SUB, &a, Some(Rights::NONE))),
        Err(TeamError::NotAuthorized)
    );
    // Co-managers of a subfolder are peers as well: a manager of ROOT may grant MANAGE on
    // SUB, but not take it away again (review finding 5), and neither co-manager of SUB
    // restricts the other. Only an Admin does.
    let d = key();
    t.act(
        &a,
        Action::Approve {
            member: id(&d),
            name: "dave".into(),
        },
    )
    .unwrap();
    t.act(&b, rights(SUB, &d, Some(Rights::MANAGE))).unwrap();
    assert_eq!(
        t.act(&b, rights(SUB, &d, Some(Rights::READ))),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(
        t.act(&b, rights(SUB, &d, Some(Rights::NONE))),
        Err(TeamError::NotAuthorized)
    );
    let e = key();
    t.act(
        &a,
        Action::Approve {
            member: id(&e),
            name: "erin".into(),
        },
    )
    .unwrap();
    t.act(&b, rights(SUB, &e, Some(Rights::MANAGE))).unwrap();
    assert_eq!(
        t.act(&d, rights(SUB, &e, Some(Rights::NONE))),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(
        t.act(&e, rights(SUB, &d, Some(Rights::WRITE))),
        Err(TeamError::NotAuthorized)
    );
    // A reader of SUB may still be restricted by a manager of SUB.
    let r = key();
    t.act(
        &a,
        Action::Approve {
            member: id(&r),
            name: "rita".into(),
        },
    )
    .unwrap();
    t.act(&d, rights(SUB, &r, Some(Rights::WRITE))).unwrap();
    t.act(&e, rights(SUB, &r, Some(Rights::NONE))).unwrap();
    t.act(&a, rights(SUB, &d, Some(Rights::READ))).unwrap();
    // Lowering one's own rights is fine; the Admin may restrict anyone.
    t.act(&c, rights(SUB, &c, Some(Rights::WRITE))).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::READ))).unwrap();
}

#[test]
fn folder_keys_go_only_to_active_readers() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&b, skey()).unwrap();
    // c has READ but no storage key; b has a storage key but no READ yet.
    t.act(&a, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    assert_eq!(t.act(&a, fkey(ROOT, 0, &c)), Err(TeamError::BadRecipient));
    assert_eq!(t.act(&a, fkey(ROOT, 0, &b)), Err(TeamError::BadRecipient));
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    t.act(&a, skey()).unwrap();
    t.act(&a, fkey(ROOT, 0, &a)).unwrap();
    t.act(&a, fkey(ROOT, 0, &b)).unwrap();
    assert!(t.state.wrapped_key(&ROOT, 0, &id(&b)).is_some());
    // A writer cannot hand out keys; epochs cannot jump.
    assert_eq!(t.act(&b, fkey(ROOT, 0, &b)), Err(TeamError::NotAuthorized));
    assert_eq!(t.act(&a, fkey(ROOT, 2, &b)), Err(TeamError::BadEpoch));
    t.act(&c, skey()).unwrap();
    assert_eq!(t.state.missing_keys(&ROOT), vec![id(&c)]);
    // A removed member gets no new key.
    t.act(&a, Action::Remove { member: id(&c) }).unwrap();
    assert_eq!(t.act(&a, fkey(ROOT, 0, &c)), Err(TeamError::BadRecipient));
    assert!(t.state.missing_keys(&ROOT).is_empty());
    let readers = t.state.readers_of(&ROOT);
    assert!(readers.contains(&id(&a)) && readers.contains(&id(&b)));
    assert!(!readers.contains(&id(&c)));
}

#[test]
fn losing_read_flags_a_rekey_and_a_new_epoch_clears_it() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, folder(SUB, Some(ROOT))).unwrap();
    for k in [&a, &b, &c] {
        t.act(k, skey()).unwrap();
    }
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    for f in [ROOT, SUB] {
        for k in [&a, &b, &c] {
            t.act(&a, fkey(f, 0, k)).unwrap();
        }
    }
    t.act(
        &a,
        Action::SetFeatures {
            member: Some(id(&b)),
            features: Some(Features::SHARE_STORAGE),
        },
    )
    .unwrap();
    t.state
        .may_write(&id(&b), &SUB, t.state.current_epoch(&SUB).unwrap())
        .unwrap();
    // c loses READ on SUB only: SUB needs a rekey, ROOT does not.
    t.act(&a, rights(SUB, &c, Some(Rights::NONE))).unwrap();
    assert!(t.state.needs_rekey(&SUB));
    assert!(!t.state.needs_rekey(&ROOT));
    assert_eq!(
        t.state
            .may_write(&id(&b), &SUB, t.state.current_epoch(&SUB).unwrap()),
        Err(TeamError::NeedsRekey)
    );
    // The rekey: epoch 1 for the remaining readers; c gets nothing.
    t.act(&a, fkey_new(SUB, 1, &a)).unwrap();
    assert!(!t.state.needs_rekey(&SUB));
    assert_eq!(t.state.current_epoch(&SUB), Some(1));
    assert_eq!(t.act(&a, fkey(SUB, 1, &c)), Err(TeamError::BadRecipient));
    t.act(&a, fkey(SUB, 1, &b)).unwrap();
    t.state
        .may_write(&id(&b), &SUB, t.state.current_epoch(&SUB).unwrap())
        .unwrap();
    // Removing c flags ROOT (it held ROOT's current key).
    t.act(&a, Action::Remove { member: id(&c) }).unwrap();
    assert!(t.state.needs_rekey(&ROOT));
    assert!(
        !t.state.needs_rekey(&SUB),
        "c holds no key of SUB's epoch 1"
    );
    // Demoting an admin who holds keys without explicit rights flags too.
    t.act(&a, fkey_new(ROOT, 1, &a)).unwrap();
    t.act(&a, fkey(ROOT, 1, &b)).unwrap();
    let d = key();
    t.run(&d, Action::AdminByCode, true).unwrap();
    t.act(&d, skey()).unwrap();
    t.act(&a, fkey(ROOT, 1, &d)).unwrap();
    t.act(
        &a,
        Action::SetRole {
            member: id(&d),
            role: Role::Member,
        },
    )
    .unwrap();
    assert!(t.state.needs_rekey(&ROOT));
    // History keys (an older epoch) may still be handed to a new reader; twice is no change.
    let e = key();
    t.act(
        &a,
        Action::Approve {
            member: id(&e),
            name: "erin".into(),
        },
    )
    .unwrap();
    t.act(&e, skey()).unwrap();
    t.act(&a, rights(ROOT, &e, Some(Rights::READ))).unwrap();
    t.act(&a, fkey(ROOT, 0, &e)).unwrap();
    assert_eq!(t.act(&a, fkey(ROOT, 0, &e)), Err(TeamError::NoChange));
    assert_eq!(t.state.epochs_of(&ROOT, &id(&e)).len(), 1);
    assert_eq!(t.state.epochs_of(&ROOT, &id(&b)).len(), 2);
    // The whole history verifies on a client.
    let s = verify_chain(&t.relay_public(), &t.log).unwrap();
    assert!(s.needs_rekey(&ROOT));
}

#[test]
fn write_and_read_checks() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    assert_eq!(
        t.state
            .may_write(&id(&b), &ROOT, t.state.current_epoch(&ROOT).unwrap()),
        Err(TeamError::NotAuthorized),
        "no SHARE_STORAGE"
    );
    t.act(
        &a,
        Action::SetFeatures {
            member: None,
            features: Some(Features::SHARE_STORAGE),
        },
    )
    .unwrap();
    t.state
        .may_write(&id(&b), &ROOT, t.state.current_epoch(&ROOT).unwrap())
        .unwrap();
    t.state.may_read(&id(&b), &ROOT).unwrap();
    assert_eq!(
        t.state.may_read(&id(&c), &ROOT),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(
        t.state.may_read(&id(&b), &[7; 16]),
        Err(TeamError::UnknownFolder)
    );
    t.act(&a, Action::Block { member: id(&b) }).unwrap();
    assert_eq!(t.state.may_read(&id(&b), &ROOT), Err(TeamError::NotActive));
}

// ---- crypto -----------------------------------------------------------------------------

#[test]
fn folder_keys_wrap_for_exactly_one_recipient() {
    let fp = [4u8; 48];
    let me = MemberId([1; 32]);
    let k = FolderKey::generate().unwrap();
    let w = wrap_folder_key(&k, &storage_public(), &fp, &ROOT, 3, &me).unwrap();
    assert_eq!(w.len(), WRAPPED_KEY_LEN);
    let back = unwrap_folder_key(&w, storage_secret(), &fp, &ROOT, 3, &me).unwrap();
    assert_eq!(back.as_bytes(), k.as_bytes());
    // Any other context fails.
    let other = MemberId([2; 32]);
    assert!(unwrap_folder_key(&w, storage_secret(), &fp, &ROOT, 3, &other).is_err());
    assert!(unwrap_folder_key(&w, storage_secret(), &fp, &ROOT, 4, &me).is_err());
    assert!(unwrap_folder_key(&w, storage_secret(), &fp, &SUB, 3, &me).is_err());
    assert!(unwrap_folder_key(&w, storage_secret(), &[5; 48], &ROOT, 3, &me).is_err());
    let wrong = KemSecretKey::from_seed(&[43; 32]);
    assert!(unwrap_folder_key(&w, &wrong, &fp, &ROOT, 3, &me).is_err());
    for i in [0, 20_000, WRAPPED_KEY_LEN - 40, w.len() - 1] {
        let mut bad = w.clone();
        bad[i] ^= 1;
        assert!(
            unwrap_folder_key(&bad, storage_secret(), &fp, &ROOT, 3, &me).is_err(),
            "byte {i}"
        );
    }
    assert!(unwrap_folder_key(&w[1..], storage_secret(), &fp, &ROOT, 3, &me).is_err());
}

#[test]
fn objects_seal_sign_and_open() {
    let fp = [4u8; 48];
    let writer = key();
    let k = FolderKey::generate().unwrap();
    let p = Plaintext {
        kind: Kind::Runbook,
        name: "Restart NOC".into(),
        body: b"systemctl restart x".to_vec().into(),
    };
    let env = Envelope::seal(&writer, &k, &fp, ROOT, [6; 16], 1, 0, &p).unwrap();
    assert_eq!(env.writer, id(&writer));
    assert_eq!(
        env.size() % PAD,
        40,
        "nonce + tag around a padded plaintext"
    );
    let wk = writer.public();
    assert_eq!(env.open(&k, &wk, &fp).unwrap(), p);
    assert_eq!(Envelope::decode(&env.encode()).unwrap(), env);

    // Wrong key, wrong writer key, wrong relay.
    let k2 = FolderKey::generate().unwrap();
    assert_eq!(env.open(&k2, &wk, &fp), Err(Error::Decrypt));
    assert_eq!(env.open(&k, &key().public(), &fp), Err(Error::BadSignature));
    assert_eq!(env.open(&k, &wk, &[5; 48]), Err(Error::BadSignature));
    // Tampered fields break the signature.
    for f in 0..4 {
        let mut x = env.clone();
        match f {
            0 => x.version = 2,
            1 => x.epoch = 1,
            2 => x.object[0] ^= 1,
            _ => x.sealed[30] ^= 1,
        }
        assert_eq!(x.open(&k, &wk, &fp), Err(Error::BadSignature), "field {f}");
    }
    // A writer re-signing a changed version (AAD) still fails to decrypt: the AAD binds it.
    let mut x = env.clone();
    x.version = 2;
    x.writer_sig = sign_with_access(&writer, ENVELOPE_CONTEXT, &x.signed(&fp)).unwrap();
    assert_eq!(x.open(&k, &wk, &fp), Err(Error::Decrypt));
    // Moved to another folder (re-signed): the key derivation and AAD differ.
    let mut x = env.clone();
    x.folder = SUB;
    x.writer_sig = sign_with_access(&writer, ENVELOPE_CONTEXT, &x.signed(&fp)).unwrap();
    assert_eq!(x.open(&k, &wk, &fp), Err(Error::Decrypt));
    // Encoding rejects.
    let bytes = env.encode();
    assert!(Envelope::decode(&bytes[..bytes.len() - 1]).is_err());
    let mut long = bytes.clone();
    long.push(0);
    assert!(Envelope::decode(&long).is_err());
}

#[test]
fn plaintexts_are_padded_and_strict() {
    let p = Plaintext {
        kind: Kind::Snippet,
        name: "ls".into(),
        body: vec![b'x'; 300].into(),
    };
    let enc = p.encode().unwrap();
    assert_eq!(enc.len(), 2 * PAD);
    assert_eq!(Plaintext::decode(&enc).unwrap(), p);
    let mut bad = enc.to_vec();
    *bad.last_mut().unwrap() = 1;
    assert!(Plaintext::decode(&bad).is_err(), "non-zero padding");
    assert!(
        Plaintext::decode(&enc[..enc.len() - 1]).is_err(),
        "short padding"
    );
    let mut extra = enc.to_vec();
    extra.extend_from_slice(&[0; PAD]);
    assert!(Plaintext::decode(&extra).is_err(), "extra padding");
    let big = Plaintext {
        kind: Kind::Other,
        name: "big".into(),
        body: vec![0; MAX_PLAINTEXT_LEN].into(),
    };
    assert_eq!(big.encode().err(), Some(Error::TooLarge));
    let unnamed = Plaintext {
        kind: Kind::Other,
        name: String::new(),
        body: Vec::new().into(),
    };
    assert!(unnamed.encode().is_err());
}

#[test]
fn folder_names_are_sealed_with_a_fixed_length() {
    let k = FolderKey::generate().unwrap();
    let short = seal_name(&k, &ROOT, 0, 0, "SOC").unwrap();
    let long = seal_name(&k, &ROOT, 0, 0, &"N".repeat(MAX_NAME_LEN)).unwrap();
    assert_eq!(short.len(), SEALED_NAME_LEN);
    assert_eq!(long.len(), SEALED_NAME_LEN);
    assert_eq!(open_name(&k, &ROOT, 0, 0, &short).unwrap(), "SOC");
    assert!(open_name(&k, &ROOT, 1, 0, &short).is_err());
    assert!(open_name(&k, &ROOT, 0, 1, &short).is_err());
    assert!(open_name(&k, &SUB, 0, 0, &short).is_err());
    assert!(open_name(&FolderKey::generate().unwrap(), &ROOT, 0, 0, &short).is_err());
    assert!(seal_name(&k, &ROOT, 0, 0, "").is_err());
    assert!(seal_name(&k, &ROOT, 0, 0, &"N".repeat(MAX_NAME_LEN + 1)).is_err());
}

/// P29 bug hunt A, L1: an older sealed folder name cannot come back. The operator's admin by
/// code (MANAGE everywhere, no key) and any manager nobody confirmed in the folder may not
/// rename at all; whoever may and puts an older sealed name back gets one that does not open
/// (the revision is part of the name's key and AAD), so it shows as invalid, never as the old
/// name.
#[test]
fn an_old_sealed_folder_name_cannot_be_replayed() {
    let (mut t, a, b, _c) = team3();
    let fp = *t.state.relay_fp();
    let k = FolderKey::generate().unwrap();
    let created = seal_name(&k, &ROOT, 0, 0, "Old name").unwrap();
    t.act(
        &a,
        Action::Folder {
            id: ROOT,
            parent: None,
            epoch: 0,
            name_rev: 0,
            name_sealed: created.clone(),
            commit: Some(key_commitment(&k, &fp, &ROOT, 0)),
        },
    )
    .unwrap();
    let rename = |name_rev, name_sealed| Action::Folder {
        id: ROOT,
        parent: None,
        epoch: 0,
        name_rev,
        name_sealed,
        commit: None,
    };
    let current = seal_name(&k, &ROOT, 0, 1, "Prod – current").unwrap();
    t.act(&a, rename(1, current.clone())).unwrap();
    let shown = |t: &Team| {
        let f = t.state.folder(&ROOT).unwrap();
        open_name(&k, &ROOT, f.name_epoch, f.name_rev, &f.name_sealed)
    };
    assert_eq!(shown(&t).unwrap(), "Prod – current");

    // The operator's admin by code manages every folder but counts in none: no rename.
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    assert!(t
        .state
        .effective_rights(&id(&op), &ROOT)
        .contains(Rights::MANAGE));
    for rev in [0, 1, 2] {
        assert_eq!(
            t.act(&op, rename(rev, created.clone())),
            Err(TeamError::NotAuthorized)
        );
    }
    // Neither a manager nobody confirmed here.
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    assert_eq!(
        t.act(&b, rename(2, created.clone())),
        Err(TeamError::NotAuthorized)
    );
    assert_eq!(shown(&t).unwrap(), "Prod – current");

    // Whoever may rename and puts an older sealed name back – at the only revision the log
    // takes – gets a name that does not open: shown as invalid, not as the old name.
    t.act(&a, rename(2, created.clone())).unwrap();
    assert!(shown(&t).is_err());
    t.act(&a, rename(3, current)).unwrap();
    assert!(shown(&t).is_err());

    // A manager confirmed here (a counting wrap) renames; once it lost READ it no longer
    // does, also with its rights given back.
    t.act(&b, skey()).unwrap();
    t.act(&a, fkey(ROOT, 0, &b)).unwrap();
    t.act(&b, rename(4, seal_name(&k, &ROOT, 0, 4, "Prod").unwrap()))
        .unwrap();
    assert_eq!(shown(&t).unwrap(), "Prod");
    t.act(&a, rights(ROOT, &b, Some(Rights::NONE))).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    assert_eq!(
        t.act(&b, rename(5, seal_name(&k, &ROOT, 0, 5, "Mine").unwrap())),
        Err(TeamError::NotAuthorized)
    );
    // The relay and every client fold the same.
    let client = verify_chain(&t.relay_public(), &t.log).unwrap();
    assert_eq!(client.folders(), t.state.folders());
}

// ---- admin code -------------------------------------------------------------------------

#[test]
fn admin_codes_parse_leniently_and_strictly() {
    let c = AdminCode::generate().unwrap();
    let shown = c.display();
    assert_eq!(shown.len(), 29);
    assert_eq!(shown.split('-').count(), 5);
    assert!(shown.split('-').all(|g| g.len() == 5));
    let typed = shown.to_lowercase().replace('-', " ");
    let back = AdminCode::parse(&typed).unwrap();
    assert_eq!(back, c);
    assert!(back.matches(&c.hash()));
    assert!(!AdminCode::generate().unwrap().matches(&c.hash()));
    // Crockford reading of O, I, L.
    assert_eq!(
        AdminCode::parse("OOOOO-IIIII-LLLLL-00000-11111"),
        AdminCode::parse("00000-11111-11111-00000-11111")
    );
    assert!(AdminCode::parse(&shown[..28]).is_none(), "too short");
    assert!(
        AdminCode::parse(&format!("{}0", &*shown)).is_none(),
        "too long"
    );
    assert!(AdminCode::parse("UUUUU-00000-00000-00000-00000").is_none());
    assert!(AdminCode::parse("").is_none());
    assert_eq!(AdminCode::from_canonical(c.as_str()), Some(c.clone()));
    assert!(
        AdminCode::from_canonical(&shown).is_none(),
        "separators are not canonical"
    );
    assert!(AdminCode::from_canonical(&c.as_str().to_lowercase()).is_none());
    assert_ne!(c.hash(), AdminCode::generate().unwrap().hash());
}

// ---- wire -------------------------------------------------------------------------------

fn sample_envelope() -> Envelope {
    let k = FolderKey::from_bytes(&[1; 32]);
    let p = Plaintext {
        kind: Kind::Snippet,
        name: "x".into(),
        body: b"y".to_vec().into(),
    };
    Envelope::seal(&key(), &k, &[0; 48], ROOT, [2; 16], 1, 0, &p).unwrap()
}

#[test]
fn wire_bodies_round_trip_and_refuse_damage() {
    let (t, ..) = team3();
    let env = sample_envelope();
    let requests = vec![
        Request::Status,
        Request::GetLog {
            from_seq: 3,
            max_bytes: 100_000,
        },
        Request::Append {
            proposal: t.log[1].proposal.clone(),
            admin_code: AdminCode::parse("abcde-fghjk-mnpqr-stvwx-yz012"),
        },
        Request::Append {
            proposal: t.log[1].proposal.clone(),
            admin_code: None,
        },
        Request::Pending,
        Request::List {
            folder: ROOT,
            after: Some([3; 16]),
        },
        Request::List {
            folder: ROOT,
            after: None,
        },
        Request::Get {
            folder: ROOT,
            object: [3; 16],
        },
        Request::Put {
            envelope: env.clone(),
            base_version: 0,
        },
        Request::Delete {
            folder: ROOT,
            object: [3; 16],
            base_version: 4,
        },
        Request::AppendInvite {
            proposal: t.log[1].proposal.clone(),
            code: InviteCode::new("abcd-efgh-ijkm-npqr-stuv-wxyz-2345-6789").unwrap(),
        },
    ];
    // Invitation codes stay out of debug output; control characters and overlong codes are
    // refused.
    let code = InviteCode::new("abcd-efgh").unwrap();
    assert_eq!(format!("{code:?}"), "InviteCode(..)");
    assert!(InviteCode::new("ab\ncd").is_none());
    assert!(InviteCode::new(&"a".repeat(65)).is_none());
    for r in requests {
        let b = r.encode();
        assert_eq!(Request::decode(&b).unwrap(), r);
        for cut in [0, b.len() / 2, b.len() - 1] {
            if cut < b.len() {
                assert!(Request::decode(&b[..cut]).is_err(), "{r:?} cut {cut}");
            }
        }
        let mut long = b.clone();
        long.push(0);
        assert!(Request::decode(&long).is_err());
    }
    let mut replies = vec![
        Reply::Status(StatusReply {
            team: true,
            membership: Membership::Active,
            role: Some(Role::Approver),
            features: Features::REMOTE,
            next_seq: 9,
            head: [3; 48],
            pending: 2,
        }),
        Reply::LogPage {
            entries: t.log[..2].to_vec(),
            more: true,
        },
        Reply::Appended {
            seq: 4,
            hash: [8; 48],
        },
        Reply::PendingList(vec![PendingDevice {
            member: MemberId([4; 32]),
            name: "phone".into(),
            since: 12,
        }]),
        Reply::Objects {
            items: vec![ObjectInfo {
                object: [1; 16],
                version: 2,
                epoch: 0,
                size: 512,
            }],
            more: false,
        },
        Reply::Object(env),
        Reply::Stored { version: 2 },
        Reply::Deleted,
        Reply::Error(ReplyError::Stale {
            next_seq: 4,
            head: [1; 48],
        }),
        Reply::Error(ReplyError::Conflict { current_version: 7 }),
        Reply::Error(ReplyError::Rejected(TeamError::LastAdmin)),
    ];
    for e in [
        ReplyError::NotAuthorized,
        ReplyError::TooLarge,
        ReplyError::QuotaExceeded,
        ReplyError::NeedsRekey,
        ReplyError::Blocked,
        ReplyError::Pending,
        ReplyError::NotActive,
        ReplyError::Malformed,
        ReplyError::Internal,
        ReplyError::NotFound,
        ReplyError::BadCode,
        ReplyError::Throttled,
        ReplyError::NoTeam,
    ] {
        replies.push(Reply::Error(e));
    }
    for r in replies {
        let b = r.encode();
        assert!(b.len() <= MAX_BODY_LEN);
        assert_eq!(Reply::decode(&b).unwrap(), r);
        for cut in [0, b.len() / 2, b.len() - 1] {
            if cut < b.len() {
                assert!(Reply::decode(&b[..cut]).is_err(), "{r:?} cut {cut}");
            }
        }
        let mut long = b.clone();
        long.push(0);
        assert!(Reply::decode(&long).is_err());
    }
    assert!(Request::decode(&[0]).is_err());
    assert!(Reply::decode(&[10]).is_err());
    assert!(Reply::decode(&[9, 13, 0]).is_err(), "unknown rule code");
    assert!(Reply::decode(&[5, 0xff, 0xff]).is_err(), "too many objects");
    assert_eq!(
        Request::decode(&vec![1; MAX_BODY_LEN + 1]),
        Err(Error::TooLarge)
    );
    for code in 1..=19 {
        assert_eq!(TeamError::from_code(code).map(TeamError::code), Some(code));
    }
    assert_eq!(TeamError::from_code(0), None);
}

// ---- end to end -------------------------------------------------------------------------

/// Real keys through the log: the admin shares a folder with b and c, c is removed, the folder
/// is rekeyed, and c can neither unwrap the new key nor open what is written afterwards.
#[test]
fn a_removed_member_cannot_read_new_objects() {
    let (mut t, a, b, c) = team3();
    let secrets: Vec<KemSecretKey> = (0..3u8)
        .map(|i| KemSecretKey::from_seed(&[100 + i; 32]))
        .collect();
    let keys = [&a, &b, &c];
    for (k, s) in keys.iter().zip(&secrets) {
        t.act(
            k,
            Action::StorageKey {
                kem_public: s.public_key(),
            },
        )
        .unwrap();
    }
    let fp = *t.state.relay_fp();
    let k0 = FolderKey::generate().unwrap();
    t.act(
        &a,
        Action::Folder {
            id: ROOT,
            parent: None,
            epoch: 0,
            name_rev: 0,
            name_sealed: seal_name(&k0, &ROOT, 0, 0, "Ops").unwrap(),
            commit: Some(key_commitment(&k0, &fp, &ROOT, 0)),
        },
    )
    .unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    let share = |t: &mut Team, key: &FolderKey, epoch: u32| {
        for m in t.state.missing_keys(&ROOT) {
            let wrapped = wrap_folder_key(
                key,
                t.state.storage_key_of(&m).unwrap(),
                &fp,
                &ROOT,
                epoch,
                &m,
            )
            .unwrap();
            t.act(
                &a,
                Action::FolderKey {
                    folder: ROOT,
                    epoch,
                    recipient: m,
                    wrapped,
                    commit: None,
                },
            )
            .unwrap();
        }
    };
    share(&mut t, &k0, 0);
    // Everybody unwraps epoch 0 and reads the name.
    for (k, s) in keys.iter().zip(&secrets) {
        let w = t.state.wrapped_key(&ROOT, 0, &id(k)).unwrap();
        let got = unwrap_folder_key(w, s, &fp, &ROOT, 0, &id(k)).unwrap();
        assert_eq!(got.as_bytes(), k0.as_bytes());
        let f = t.state.folder(&ROOT).unwrap();
        assert_eq!(
            open_name(&got, &ROOT, f.name_epoch, f.name_rev, &f.name_sealed).unwrap(),
            "Ops"
        );
    }
    // c is removed: rekey with a new random key for the remaining readers.
    t.act(&a, Action::Remove { member: id(&c) }).unwrap();
    assert!(t.state.needs_rekey(&ROOT));
    let k1 = FolderKey::generate().unwrap();
    let first = wrap_folder_key(
        &k1,
        t.state.storage_key_of(&id(&a)).unwrap(),
        &fp,
        &ROOT,
        1,
        &id(&a),
    )
    .unwrap();
    t.act(
        &a,
        Action::FolderKey {
            folder: ROOT,
            epoch: 1,
            recipient: id(&a),
            wrapped: first,
            commit: Some(key_commitment(&k1, &fp, &ROOT, 1)),
        },
    )
    .unwrap();
    share(&mut t, &k1, 1);
    assert!(t.state.wrapped_key(&ROOT, 1, &id(&b)).is_some());
    assert!(t.state.wrapped_key(&ROOT, 1, &id(&c)).is_none());
    // b writes at epoch 1.
    t.act(
        &a,
        Action::SetFeatures {
            member: None,
            features: Some(Features::SHARE_STORAGE),
        },
    )
    .unwrap();
    t.state
        .may_write(&id(&b), &ROOT, t.state.current_epoch(&ROOT).unwrap())
        .unwrap();
    let kb = unwrap_folder_key(
        t.state.wrapped_key(&ROOT, 1, &id(&b)).unwrap(),
        &secrets[1],
        &fp,
        &ROOT,
        1,
        &id(&b),
    )
    .unwrap();
    let p = Plaintext {
        kind: Kind::Snippet,
        name: "new".into(),
        body: b"secret after removal".to_vec().into(),
    };
    let env = Envelope::seal(&b, &kb, &fp, ROOT, [5; 16], 1, 1, &p).unwrap();
    let bk = t.state.member_key(&id(&b)).unwrap().clone();
    assert_eq!(env.open(&k1, &bk, &fp).unwrap(), p);
    // c still has its old key and its storage key: neither opens the new object.
    assert_eq!(env.open(&k0, &bk, &fp), Err(Error::Decrypt));
    let w = t.state.wrapped_key(&ROOT, 1, &id(&a)).unwrap();
    assert!(unwrap_folder_key(w, &secrets[2], &fp, &ROOT, 1, &id(&c)).is_err());
    // And the client view of the same log agrees.
    let client = verify_chain(&t.relay_public(), &t.log).unwrap();
    assert_eq!(client.head(), t.state.head());
    assert_eq!(client.folders(), t.state.folders());
}

#[test]
fn errors_have_stable_codes_and_texts() {
    for code in 1..=19u8 {
        let e = TeamError::from_code(code).unwrap();
        assert!(!e.to_string().is_empty());
        assert!(matches!(
            ReplyError::from(e),
            ReplyError::Rejected(_)
                | ReplyError::NotAuthorized
                | ReplyError::NotActive
                | ReplyError::NeedsRekey
        ));
    }
}

#[test]
fn status_and_stale_replies_come_from_the_state() {
    let (mut t, a, b, c) = team3();
    let stranger = MemberId([3; 32]);
    let s = StatusReply::of(&t.state, &stranger, true, 4);
    assert_eq!(s.membership, Membership::Pending);
    assert_eq!((s.pending, s.role, s.team), (0, None, true));
    assert_eq!(
        StatusReply::of(&t.state, &stranger, false, 4).membership,
        Membership::None
    );
    let s = StatusReply::of(&t.state, &id(&a), false, 4);
    assert_eq!(
        (s.membership, s.role, s.features, s.pending),
        (Membership::Active, Some(Role::Admin), Features::ALL, 4)
    );
    assert_eq!((s.next_seq, s.head), (t.state.next_seq(), t.state.head()));
    t.act(&a, Action::Block { member: id(&c) }).unwrap();
    let s = StatusReply::of(&t.state, &id(&c), false, 4);
    assert_eq!((s.membership, s.pending), (Membership::Blocked, 0));
    let stale = t.propose(&b, skey());
    t.act(&a, Action::Unblock { member: id(&c) }).unwrap();
    let e = t.state.check(&stale, ApplyContext::default()).unwrap_err();
    assert_eq!(
        ReplyError::for_append(e, &t.state),
        ReplyError::Stale {
            next_seq: t.state.next_seq(),
            head: t.state.head()
        }
    );
    assert_eq!(
        ReplyError::for_append(TeamError::LastAdmin, &t.state),
        ReplyError::Rejected(TeamError::LastAdmin)
    );
    let empty = State::new(&t.relay_public());
    assert!(!StatusReply::of(&empty, &id(&a), false, 0).team);
}

#[test]
fn pinned_verification_refuses_rollback_and_forks() {
    let (mut t, a, b, _c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    let relay = t.relay_public();
    let genesis = (1, t.state.genesis_hash().unwrap());
    let s = verify_chain_pinned(&relay, &t.log, genesis).unwrap();
    let pin = (s.next_seq(), s.head());
    assert!(s.is_at(pin));
    t.act(&b, skey()).unwrap();
    // The log extends the pin: fine. A log cut before the pin: rollback.
    verify_chain_pinned(&relay, &t.log, pin).unwrap();
    assert_eq!(
        verify_chain_pinned(&relay, &t.log[..2], pin).err(),
        Some(TeamError::Rollback)
    );
    // A fork of the same length that differs from the pinned history.
    let mut fork = Team {
        relay: t.relay.clone(),
        state: verify_chain(&relay, &t.log[..3]).unwrap(),
        log: t.log[..3].to_vec(),
        now: t.now,
    };
    fork.act(&a, folder(SUB, None)).unwrap();
    assert_eq!(
        verify_chain_pinned(&relay, &fork.log, pin).err(),
        Some(TeamError::Rollback)
    );
    // Pin (0, genesis link) accepts any valid log, also the empty one.
    let empty: Vec<Entry> = Vec::new();
    verify_chain_pinned(&relay, &empty, (0, genesis_prev(&relay))).unwrap();
}

#[test]
fn admins_by_code_get_no_keys_automatically() {
    let (mut t, a, ..) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    t.act(&op, skey()).unwrap();
    assert!(t.state.member(&id(&op)).unwrap().admin_by_code.is_some());
    assert!(t.state.readers_of(&ROOT).contains(&id(&op)));
    assert!(!t.state.missing_keys(&ROOT).contains(&id(&op)));
    // A person may still decide to hand one over explicitly.
    t.act(&a, fkey(ROOT, 0, &op)).unwrap();
}

#[test]
fn storage_keys_and_lengths() {
    let (mut t, a, b, _c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::READ))).unwrap();
    t.act(&b, skey()).unwrap();
    assert_eq!(t.act(&b, skey()), Err(TeamError::NoChange));
    t.act(&a, fkey(ROOT, 0, &b)).unwrap();
    assert!(
        t.state.missing_keys(&ROOT).is_empty() || !t.state.missing_keys(&ROOT).contains(&id(&b))
    );
    // A new storage key: at most one replacement a day (review finding 4) ...
    let next = Action::StorageKey {
        kem_public: KemSecretKey::from_seed(&[44; 32]).public_key(),
    };
    t.now += STORAGE_KEY_INTERVAL - 1;
    assert_eq!(t.act(&b, next.clone()), Err(TeamError::Limit));
    t.now += 1;
    // ... then the old wrapping is gone, b waits for a key again, but it still counts as a
    // holder for the rekey rule.
    t.act(
        &b,
        Action::StorageKey {
            kem_public: KemSecretKey::from_seed(&[44; 32]).public_key(),
        },
    )
    .unwrap();
    assert!(t.state.wrapped_key(&ROOT, 0, &id(&b)).is_none());
    assert!(t.state.missing_keys(&ROOT).contains(&id(&b)));
    t.act(&a, Action::Remove { member: id(&b) }).unwrap();
    assert!(t.state.needs_rekey(&ROOT));
    // Wrong field lengths never get into the log (they would not decode).
    let short = Action::Folder {
        id: SUB,
        parent: None,
        epoch: 0,
        name_rev: 0,
        name_sealed: vec![0; SEALED_NAME_LEN - 1],
        commit: Some([0; 32]),
    };
    assert_eq!(t.act(&a, short), Err(TeamError::Invalid));
    let long = Action::FolderKey {
        folder: ROOT,
        epoch: 1,
        recipient: id(&a),
        wrapped: vec![0; WRAPPED_KEY_LEN + 1],
        commit: Some([0; 32]),
    };
    assert_eq!(t.act(&a, long), Err(TeamError::Invalid));
}

#[test]
fn writes_need_the_current_epoch_and_envelopes_a_current_writer() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    for k in [&a, &b, &c] {
        t.act(k, skey()).unwrap();
    }
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::WRITE))).unwrap();
    for k in [&a, &b, &c] {
        t.act(&a, fkey(ROOT, 0, k)).unwrap();
    }
    t.act(
        &a,
        Action::SetFeatures {
            member: None,
            features: Some(Features::SHARE_STORAGE),
        },
    )
    .unwrap();
    t.state.may_write(&id(&b), &ROOT, 0).unwrap();
    assert_eq!(
        t.state.may_write(&id(&b), &ROOT, 1),
        Err(TeamError::BadEpoch)
    );
    let fp = *t.state.relay_fp();
    let k0 = FolderKey::from_bytes(&[3; 32]);
    let p = Plaintext {
        kind: Kind::Snippet,
        name: "s".into(),
        body: b"b".to_vec().into(),
    };
    let by_c = Envelope::seal(&c, &k0, &fp, ROOT, [1; 16], 1, 0, &p).unwrap();
    let wk = t.state.check_envelope(&by_c).unwrap().clone();
    assert_eq!(by_c.open(&k0, &wk, &fp).unwrap(), p);
    // c is removed, the folder rekeyed: a stale writer at epoch 0 is refused, and c's
    // envelopes (even under the old epoch) no longer pass the client's check.
    t.act(&a, Action::Remove { member: id(&c) }).unwrap();
    t.act(&a, fkey_new(ROOT, 1, &a)).unwrap();
    t.act(&a, fkey(ROOT, 1, &b)).unwrap();
    assert_eq!(
        t.state.may_write(&id(&b), &ROOT, 0),
        Err(TeamError::BadEpoch)
    );
    t.state.may_write(&id(&b), &ROOT, 1).unwrap();
    assert_eq!(
        t.state.check_envelope(&by_c).err(),
        Some(TeamError::NotActive)
    );
    let mut future = Envelope::seal(&b, &k0, &fp, ROOT, [2; 16], 1, 2, &p).unwrap();
    assert_eq!(
        t.state.check_envelope(&future).err(),
        Some(TeamError::BadEpoch)
    );
    future.folder = [9; 16];
    assert_eq!(
        t.state.check_envelope(&future).err(),
        Some(TeamError::UnknownFolder)
    );
}

#[test]
fn admin_code_equality_is_by_value() {
    let c = AdminCode::parse("00000-11111-22222-33333-44444").unwrap();
    assert_eq!(
        Some(c.clone()),
        AdminCode::parse("0000011111222223333344444")
    );
    assert_ne!(Some(c), AdminCode::parse("00000-11111-22222-33333-44445"));
}

// ---- the end-to-end trust anchor (`trust`) ---------------------------------------------

/// A binding signed by a device key (what `trust::sign_binding` does with the identity's
/// device key).
fn binding(device: &SigningKey, t: &Team, member: &AccessKey) -> Action {
    let hash = trust::storage_key_hash(t.state.storage_key_of(&id(member)).unwrap());
    Action::Bind {
        sig: device
            .sign(
                trust::BIND_CONTEXT,
                &trust::binding_message(t.state.relay_fp(), &id(member), &hash),
            )
            .unwrap(),
    }
}

#[test]
fn a_binding_names_the_paired_device_and_nothing_else() {
    let (mut t, a, b, c) = team3();
    let (device_b, other) = (
        SigningKey::generate().unwrap(),
        SigningKey::generate().unwrap(),
    );
    for k in [&a, &b, &c] {
        t.act(k, skey()).unwrap();
    }
    // Only with a storage key, only for itself, and the same binding twice changes nothing.
    let bind_b = binding(&device_b, &t, &b);
    t.act(&b, bind_b.clone()).unwrap();
    assert_eq!(t.act(&b, bind_b.clone()), Err(TeamError::NoChange));
    let anchors = [other.verifying_key(), device_b.verifying_key()];
    let set = trust::trusted(&t.state, &id(&a), &anchors);
    assert_eq!(set.get(&id(&a)), Some(&trust::Why::Me));
    assert_eq!(set.get(&id(&b)), Some(&trust::Why::Paired(1)));
    assert!(!set.contains_key(&id(&c)));
    // Under another device's key (an unpaired device, a Guest the caller left out) it does
    // not verify.
    let set = trust::trusted(&t.state, &id(&a), &[other.verifying_key()]);
    assert!(!set.contains_key(&id(&b)));
    // Copied to another member (same storage key even), it does not verify.
    t.act(&c, bind_b).unwrap();
    let set = trust::trusted(&t.state, &id(&a), &[device_b.verifying_key()]);
    assert!(!set.contains_key(&id(&c)) && set.contains_key(&id(&b)));
    // The relay cannot forge one: its own key signs nothing a paired device key verifies, and
    // a binding made for another relay does not verify here.
    let hash = trust::storage_key_hash(&storage_public());
    let forged = t
        .relay
        .sign(
            trust::BIND_CONTEXT,
            &trust::binding_message(t.state.relay_fp(), &id(&c), &hash),
        )
        .unwrap();
    t.act(&c, Action::Bind { sig: forged }).unwrap();
    let elsewhere = device_b
        .sign(
            trust::BIND_CONTEXT,
            &trust::binding_message(&[0; 48], &id(&c), &hash),
        )
        .unwrap();
    let set = trust::trusted(&t.state, &id(&a), &[device_b.verifying_key()]);
    assert!(!set.contains_key(&id(&c)));
    t.act(&c, Action::Bind { sig: elsewhere }).unwrap();
    let set = trust::trusted(&t.state, &id(&a), &[device_b.verifying_key()]);
    assert!(!set.contains_key(&id(&c)));
    // A Bind without a storage key is refused.
    let n = key();
    t.act(
        &a,
        Action::Approve {
            member: id(&n),
            name: "new".into(),
        },
    )
    .unwrap();
    assert_eq!(
        t.act(
            &n,
            Action::Bind {
                sig: device_b.sign(b"x", b"y").unwrap()
            }
        ),
        Err(TeamError::Invalid)
    );
}

#[test]
fn a_binding_counts_only_for_an_active_member_and_its_current_storage_key() {
    let (mut t, a, b, c) = team3();
    let device_b = SigningKey::generate().unwrap();
    for k in [&a, &b, &c] {
        t.act(k, skey()).unwrap();
    }
    t.act(&b, binding(&device_b, &t, &b)).unwrap();
    let anchors = [device_b.verifying_key()];
    let set = trust::trusted(&t.state, &id(&a), &anchors);
    assert_eq!(set.get(&id(&b)), Some(&trust::Why::Paired(0)));
    // Trust is direct: c is in nobody's set but its own, whatever b or a role says.
    assert!(!set.contains_key(&id(&c)));
    assert_eq!(trust::trusted(&t.state, &id(&c), &[]).len(), 1);
    // Without the anchor (b's device unpaired, blocked or expired), b is out.
    assert!(!trust::trusted(&t.state, &id(&a), &[]).contains_key(&id(&b)));
    // Blocked at the relay: out; unblocked: its own paired device's binding counts again
    // (an end-to-end check), but a loss of access still voids its confirmations (below).
    t.act(&a, Action::Block { member: id(&b) }).unwrap();
    assert!(!trust::trusted(&t.state, &id(&a), &anchors).contains_key(&id(&b)));
    t.act(&a, Action::Unblock { member: id(&b) }).unwrap();
    assert!(trust::trusted(&t.state, &id(&a), &anchors).contains_key(&id(&b)));
    // A new storage key needs a new binding.
    let other = KemSecretKey::from_seed(&[43; 32]).public_key();
    t.now += STORAGE_KEY_INTERVAL;
    t.act(&b, Action::StorageKey { kem_public: other }).unwrap();
    assert!(!trust::trusted(&t.state, &id(&a), &anchors).contains_key(&id(&b)));
    t.act(&b, binding(&device_b, &t, &b)).unwrap();
    assert!(trust::trusted(&t.state, &id(&a), &anchors).contains_key(&id(&b)));
    // Removed: out for good.
    t.act(&a, Action::Remove { member: id(&b) }).unwrap();
    assert!(!trust::trusted(&t.state, &id(&a), &anchors).contains_key(&id(&b)));
}

#[test]
fn the_log_records_who_started_an_epoch_and_who_wrapped_a_key() {
    let (mut t, a, b, _) = team3();
    t.act(&a, skey()).unwrap();
    t.act(&b, skey()).unwrap();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, fkey(ROOT, 0, &a)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::READ))).unwrap();
    // The operator's admin-by-code device starts its own epoch: the rules allow it (MANAGE),
    // but every client sees who did, and clients that do not trust it never use the epoch.
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    t.act(&op, skey()).unwrap();
    t.act(&op, fkey_new(ROOT, 1, &op)).unwrap();
    t.act(&op, fkey(ROOT, 1, &b)).unwrap();
    assert_eq!(t.state.epoch_starter(&ROOT, 0), Some(&id(&a)));
    assert_eq!(t.state.epoch_starter(&ROOT, 1), Some(&id(&op)));
    assert_eq!(t.state.wrapper_of(&ROOT, 1, &id(&b)), Some(&id(&op)));
    assert_eq!(t.state.wrapper_of(&ROOT, 0, &id(&a)), Some(&id(&a)));
    assert_eq!(t.state.wrapper_of(&ROOT, 0, &id(&b)), None);
    assert!(t.state.held(&ROOT, 1, &id(&b)) && !t.state.held(&ROOT, 0, &id(&b)));
    let set = trust::trusted(&t.state, &id(&b), &[]);
    assert!(!set.contains_key(&id(&op)) && !set.contains_key(&id(&a)));
}

// ---- review P29 regressions -----------------------------------------------------------

#[test]
fn only_holders_wrap_an_epoch_and_new_epochs_commit_to_their_key() {
    let (mut t, a, b, c) = team3();
    t.act(&a, folder(ROOT, None)).unwrap();
    for k in [&a, &b, &c] {
        t.act(k, skey()).unwrap();
    }
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    // The creation's commitment is in the state; the creator holds epoch 0.
    assert_eq!(t.state.key_commit(&ROOT, 0), Some(&[0; 32]));
    assert!(t.state.folder(&ROOT).unwrap().held[&0].contains(&id(&a)));
    // b manages ROOT but never received epoch 0's key: it cannot hand one out (review
    // finding 1/3: no substitution of a key under an existing epoch).
    assert_eq!(t.act(&b, fkey(ROOT, 0, &c)), Err(TeamError::NotAuthorized));
    // A wrap for an existing epoch carries no commitment.
    let mut with_commit = fkey(ROOT, 0, &c);
    if let Action::FolderKey { commit, .. } = &mut with_commit {
        *commit = Some([1; 32]);
    }
    assert_eq!(t.act(&a, with_commit), Err(TeamError::Invalid));
    t.act(&a, fkey(ROOT, 0, &b)).unwrap();
    t.act(&b, fkey(ROOT, 0, &c)).unwrap();
    // A new epoch needs a commitment; its starter holds it, and only holders wrap it.
    assert_eq!(t.act(&b, fkey(ROOT, 1, &b)), Err(TeamError::Invalid));
    t.act(&b, fkey_new(ROOT, 1, &b)).unwrap();
    assert_eq!(t.state.key_commit(&ROOT, 1), Some(&[1; 32]));
    assert!(t.state.folder(&ROOT).unwrap().held[&1].contains(&id(&b)));
    assert_eq!(t.act(&a, fkey(ROOT, 1, &c)), Err(TeamError::NotAuthorized));
    t.act(&b, fkey(ROOT, 1, &c)).unwrap();
    // The operator's admin (no key) cannot slip a key of its own to a new reader either.
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    let d = key();
    t.act(
        &a,
        Action::Approve {
            member: id(&d),
            name: "dave".into(),
        },
    )
    .unwrap();
    t.act(&d, skey()).unwrap();
    t.act(&a, rights(ROOT, &d, Some(Rights::READ))).unwrap();
    assert_eq!(t.act(&op, fkey(ROOT, 1, &d)), Err(TeamError::NotAuthorized));
    assert_eq!(t.act(&op, fkey(ROOT, 0, &d)), Err(TeamError::NotAuthorized));
}

#[test]
fn key_commitments_bind_key_relay_folder_and_epoch() {
    let fp = [7; 48];
    let k = FolderKey::from_bytes(&[1; 32]);
    let c = key_commitment(&k, &fp, &ROOT, 3);
    assert!(key_matches(&k, &c, &fp, &ROOT, 3));
    assert!(!key_matches(
        &FolderKey::from_bytes(&[2; 32]),
        &c,
        &fp,
        &ROOT,
        3
    ));
    assert!(!key_matches(&k, &c, &[8; 48], &ROOT, 3));
    assert!(!key_matches(&k, &c, &fp, &SUB, 3));
    assert!(!key_matches(&k, &c, &fp, &ROOT, 4));
    // Known answer: the label and the field order are part of the protocol.
    let mut data = b"patina-team-key-commit-v1".to_vec();
    data.extend_from_slice(&fp);
    data.extend_from_slice(&ROOT);
    data.extend_from_slice(&3u32.to_be_bytes());
    data.extend_from_slice(&[1; 32]);
    assert_eq!(c, crate::primitives::sha3_256(&data));
}

#[test]
fn names_refuse_format_characters() {
    for bad in [
        "a\u{202E}gnp.exe",
        "a\u{2066}b",
        "a\u{200B}b",
        "a\u{200D}b",
        "a\u{200E}b",
        "a\u{2060}b",
        "a\u{FEFF}b",
        "a\u{00AD}b",
        "a\u{061C}b",
        "a\u{E0041}b",
    ] {
        assert!(!valid_name(bad), "{bad:?}");
        let p = Plaintext {
            kind: Kind::Snippet,
            name: bad.into(),
            body: b"b".to_vec().into(),
        };
        assert!(p.encode().is_err(), "{bad:?}");
    }
    assert!(valid_name("Laptop Ä – 日本"));
    assert!(!is_format_char('A') && !is_format_char('ä') && !is_format_char(' '));
    // Decoding refuses them too (a writer cannot bypass `encode`).
    let (mut t, a, ..) = team3();
    let bad = Action::Approve {
        member: MemberId([3; 32]),
        name: "x\u{202E}y".into(),
    };
    assert!(Action::decode(&bad.encode()).is_err());
    assert_eq!(t.act(&a, bad), Err(TeamError::Invalid));
}

// ---- review P29-3: losses of access --------------------------------------------------------

/// Whether `m` is confirmed in `f` for a client that trusts exactly `set`.
fn confirmed(t: &Team, f: FolderId, m: &AccessKey, set: &[&AccessKey]) -> bool {
    let set: Vec<MemberId> = set.iter().map(|k| id(k)).collect();
    trust::confirmed_in(&t.state, &f, &id(m), |x| set.contains(x))
}

#[test]
fn a_loss_of_access_voids_confirmations_until_a_trusted_wrap_after_it() {
    let (mut t, a, b, c) = team3();
    for k in [&a, &b, &c] {
        t.act(k, skey()).unwrap();
    }
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    t.act(&op, skey()).unwrap();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, folder(SUB, Some(ROOT))).unwrap();
    t.act(&a, fkey(ROOT, 0, &a)).unwrap();
    t.act(&a, fkey(SUB, 0, &a)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    for k in [&b, &c] {
        t.act(&a, fkey(ROOT, 0, k)).unwrap();
        t.act(&a, fkey(SUB, 0, k)).unwrap();
    }
    let trusted = [&a, &b, &c];
    assert!(confirmed(&t, ROOT, &b, &trusted) && confirmed(&t, SUB, &c, &trusted));
    // Only for members of the set (counting is the log's, the same for every client).
    assert!(!confirmed(&t, ROOT, &b, &[&a]) && !confirmed(&t, ROOT, &b, &[&a, &c]));

    // Rights taken (inherited away in SUB too) and given back by the operator at once: the
    // loss is on record in both folders and the regrant restores nothing.
    t.act(&a, rights(ROOT, &c, None)).unwrap();
    t.act(&op, rights(ROOT, &c, Some(Rights::READ))).unwrap();
    assert!(t.state.folder(&SUB).unwrap().lost.contains_key(&id(&c)));
    assert!(!confirmed(&t, ROOT, &c, &trusted) && !confirmed(&t, SUB, &c, &trusted));
    assert!(confirmed(&t, ROOT, &b, &trusted), "nobody else is touched");
    // The operator's own epoch and wraps after the loss do not confirm it either.
    t.act(&op, fkey_new(ROOT, 1, &op)).unwrap();
    t.act(&op, fkey(ROOT, 1, &c)).unwrap();
    let with_op = [&a, &b, &c];
    assert!(!confirmed(&t, ROOT, &c, &with_op));
    // A checked member's new epoch with a wrap for c (the "Confirm device" click) does.
    t.act(&a, fkey_new(ROOT, 2, &a)).unwrap();
    t.act(&a, fkey(ROOT, 2, &b)).unwrap();
    assert!(!confirmed(&t, ROOT, &c, &trusted));
    t.act(&a, fkey(ROOT, 2, &c)).unwrap();
    assert!(confirmed(&t, ROOT, &c, &trusted));

    // A block undone by the operator's Unblock is a loss as well.
    t.act(&a, Action::Block { member: id(&b) }).unwrap();
    t.act(&op, Action::Unblock { member: id(&b) }).unwrap();
    assert!(!confirmed(&t, ROOT, &b, &trusted) && !confirmed(&t, SUB, &b, &trusted));
}

#[test]
fn objects_count_only_from_keys_wrapped_after_the_writers_last_loss() {
    let (mut t, a, b, _) = team3();
    t.act(&a, skey()).unwrap();
    t.act(&b, skey()).unwrap();
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::WRITE))).unwrap();
    t.act(&a, fkey(ROOT, 0, &a)).unwrap();
    t.act(&a, fkey(ROOT, 0, &b)).unwrap();
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    let fp = *t.state.relay_fp();
    let k0 = FolderKey::from_bytes(&[3; 32]);
    let p = Plaintext {
        kind: Kind::Snippet,
        name: "s".into(),
        body: b"b".to_vec().into(),
    };
    let by_b = Envelope::seal(&b, &k0, &fp, ROOT, [1; 16], 1, 0, &p).unwrap();
    t.state.check_envelope(&by_b).unwrap();
    // Blocked by the admin, unblocked by the operator: b is Active with WRITE again and held
    // epoch 0, but its objects under that epoch (it could have written them while blocked,
    // with a colluding relay) no longer pass.
    t.act(&a, Action::Block { member: id(&b) }).unwrap();
    t.act(&op, Action::Unblock { member: id(&b) }).unwrap();
    assert_eq!(
        t.state.check_envelope(&by_b).err(),
        Some(TeamError::BadEpoch)
    );
    // A key of a new epoch wrapped for it after the loss: its objects there pass.
    t.act(&a, fkey_new(ROOT, 1, &a)).unwrap();
    t.act(&a, fkey(ROOT, 1, &b)).unwrap();
    let k1 = FolderKey::from_bytes(&[4; 32]);
    let new = Envelope::seal(&b, &k1, &fp, ROOT, [2; 16], 1, 1, &p).unwrap();
    t.state.check_envelope(&new).unwrap();
    assert!(t.state.check_envelope(&by_b).is_err());
}

// ---- review P29-4: who counts in a folder ---------------------------------------------------

/// The (epoch, member) pairs whose objects pass `check_envelope`'s key rule in `f`.
fn object_counts(t: &Team, f: FolderId, epoch: u32, m: &AccessKey) -> bool {
    let fp = *t.state.relay_fp();
    let k = FolderKey::from_bytes(&[epoch as u8; 32]);
    let p = Plaintext {
        kind: Kind::Snippet,
        name: "s".into(),
        body: b"b".to_vec().into(),
    };
    let env = Envelope::seal(m, &k, &fp, f, [7; 16], 1, epoch, &p).unwrap();
    t.state.check_envelope(&env).is_ok()
}

#[test]
fn only_wraps_by_counting_members_of_counting_epochs_make_a_member_count() {
    let (mut t, a, b, c) = team3();
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    for k in [&a, &b, &c, &op] {
        t.act(k, skey()).unwrap();
    }
    // b creates its folder (MANAGE on a subfolder of a's root): b counts, nobody else does.
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, fkey(ROOT, 0, &a)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    t.act(&a, rights(ROOT, &c, Some(Rights::WRITE))).unwrap();
    // A subfolder needs a creator that counts in the parent: a confirms b in ROOT first.
    t.act(&a, fkey(ROOT, 0, &b)).unwrap();
    t.act(&b, folder(SUB, Some(ROOT))).unwrap();
    t.act(&b, fkey(SUB, 0, &b)).unwrap();
    let counts = |t: &Team, m: &AccessKey| t.state.counts(&SUB, &id(m));
    assert!(counts(&t, &b) && !counts(&t, &a) && !counts(&t, &op) && !counts(&t, &c));
    assert!(t.state.counted_wrapper(&SUB, 0, &id(&b)) == Some(&id(&b)));
    assert!(object_counts(&t, SUB, 0, &b));

    // Attack A: the admin by code (MANAGE everywhere) starts an epoch of its own in b's
    // folder, for itself and then for b and c. Neither the epoch nor any of its wraps
    // counts, nobody joins, and objects under it do not pass.
    t.act(&op, fkey_new(SUB, 1, &op)).unwrap();
    t.act(&op, fkey(SUB, 1, &b)).unwrap();
    t.act(&op, fkey(SUB, 1, &c)).unwrap();
    assert!(!t.state.folder(&SUB).unwrap().counted_epochs.contains(&1));
    assert!(!counts(&t, &op) && !counts(&t, &c));
    assert_eq!(t.state.counted_wrapper(&SUB, 1, &id(&b)), None);
    assert!(!object_counts(&t, SUB, 1, &op) && !object_counts(&t, SUB, 1, &c));
    // a (an Admin too) holds the operator's epoch from it and still does not count.
    t.act(&op, fkey(SUB, 1, &a)).unwrap();
    assert!(!counts(&t, &a));

    // b, counting, starts epoch 2 and confirms c: c counts and its objects pass.
    t.act(&b, fkey_new(SUB, 2, &b)).unwrap();
    t.act(&b, fkey(SUB, 2, &c)).unwrap();
    assert!(counts(&t, &c) && object_counts(&t, SUB, 2, &c));
    assert_eq!(t.state.counted_wrapper(&SUB, 2, &id(&c)), Some(&id(&b)));
    // c, now counting, may confirm a member in turn (a wrap by a *different* counting member).
    t.act(&b, rights(SUB, &c, Some(Rights::MANAGE))).unwrap();
    t.act(&c, fkey(SUB, 2, &a)).unwrap();
    assert!(counts(&t, &a));

    // Attack B: c is revoked (rights taken by an Admin); the operator gives it MANAGE back. c
    // starts an epoch of its own and wraps it for a: c does not count again, and nothing it
    // starts does.
    t.act(&a, rights(SUB, &c, Some(Rights::NONE))).unwrap();
    assert!(!counts(&t, &c));
    t.act(&op, rights(SUB, &c, Some(Rights::MANAGE))).unwrap();
    t.act(&b, fkey_new(SUB, 3, &b)).unwrap();
    t.act(&c, fkey_new(SUB, 4, &c)).unwrap();
    t.act(&c, fkey(SUB, 4, &a)).unwrap();
    assert!(!counts(&t, &c) && !object_counts(&t, SUB, 4, &c));
    assert!(!t.state.folder(&SUB).unwrap().counted_epochs.contains(&4));
    assert_eq!(t.state.counted_wrapper(&SUB, 4, &id(&a)), None);
    assert!(
        !object_counts(&t, SUB, 2, &c),
        "its old objects stop counting too"
    );
    // Two non-counting members cannot make each other count either.
    t.act(&c, fkey(SUB, 4, &op)).unwrap();
    t.act(&op, fkey_new(SUB, 5, &op)).unwrap();
    t.act(&op, fkey(SUB, 5, &c)).unwrap();
    assert!(!counts(&t, &c) && !counts(&t, &op));
    // A counting member's wrap after the loss (the "Confirm device" click) counts again.
    t.act(&b, fkey_new(SUB, 6, &b)).unwrap();
    t.act(&b, fkey(SUB, 6, &c)).unwrap();
    assert!(counts(&t, &c) && object_counts(&t, SUB, 6, &c));
}

/// Review P29-5, finding 2: a subfolder is part of its parent for the parent's readers, so
/// only a creator that counts in the parent makes one (the relay runs the same rule). A
/// manager nobody confirmed in the parent – the admin by code, or a member with MANAGE only
/// – would otherwise hold the key of a folder inside someone else's. A top-level folder's
/// creator counts as before.
#[test]
fn only_a_creator_that_counts_in_the_parent_makes_a_subfolder() {
    let (mut t, a, b, _c) = team3();
    let op = key();
    t.run(&op, Action::AdminByCode, true).unwrap();
    for k in [&a, &b, &op] {
        t.act(k, skey()).unwrap();
    }
    t.act(&a, folder(ROOT, None)).unwrap();
    t.act(&a, fkey(ROOT, 0, &a)).unwrap();
    t.act(&a, rights(ROOT, &b, Some(Rights::MANAGE))).unwrap();
    // Both manage ROOT (the operator as an Admin) and neither counts there.
    for k in [&op, &b] {
        assert_eq!(
            t.act(k, folder(SUB, Some(ROOT))),
            Err(TeamError::NotAuthorized)
        );
    }
    assert!(t.state.folder(&SUB).is_none());
    // An epoch or a wrap of its own in ROOT does not make the operator count there either.
    t.act(&op, fkey_new(ROOT, 1, &op)).unwrap();
    assert_eq!(
        t.act(&op, folder(SUB, Some(ROOT))),
        Err(TeamError::NotAuthorized)
    );
    // Its own top-level folder: it counts there and makes subfolders in it.
    t.act(&op, folder(SUBSUB, None)).unwrap();
    assert!(t.state.counts(&SUBSUB, &id(&op)));
    // Once a (counting) confirms b in ROOT, b makes the subfolder and counts in it.
    t.act(&a, fkey_new(ROOT, 2, &a)).unwrap();
    t.act(&a, fkey(ROOT, 2, &b)).unwrap();
    t.act(&b, folder(SUB, Some(ROOT))).unwrap();
    assert!(t.state.counts(&SUB, &id(&b)));
    assert!(!t.state.counts(&SUB, &id(&a)) && !t.state.counts(&SUB, &id(&op)));
}
