// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the relay library (sharing) against the real relay on loopback (in-process, the
//! `patina-relay` server of the dev-dependencies) with the real cryptography: folders, rights,
//! folder keys, objects, conflicts, rekey after a removal, the encrypted cache, Admins made
//! by an admin code. Keyring in memory, cache in a temporary folder, no other network.

use std::sync::{Arc, Mutex, OnceLock};

use patina_link::team::crypto::{self, Envelope, FolderKey, Kind, Plaintext};
use patina_link::team::wire::{Membership, Reply, ReplyError, Request};
use patina_link::team::{Action, FolderId, MemberId, Rights, TeamError};
use patina_link::{AccessKey, DeviceIdentity};
use zeroize::Zeroizing;

use super::app::{Job, Manager};
use super::share::{self, Body, Content, Done, FolderView, Keys, Op, ShareError, SyncStatus, Work};
use super::share_page::{self, FormKind, Notice};
use super::trust::{Anchor, Anchors, Trust};
use super::view::Snapshot;
use crate::remote::paths::access::{AccessStore, MemoryStore};
use crate::remote::paths::relay::tests::{join, start, TestRelay};
use crate::remote::paths::relays::{Mode, Relay};
use crate::test_dir::TempDir;

/// One device: its management, its access key store, its folder keys, its cache folder.
struct Device {
    manager: Manager,
    store: Arc<MemoryStore>,
    keys: Keys,
    cache: TempDir,
    /// This device's identity and the paired devices that count for trust.
    anchors: Anchors,
}

/// Device identities for the tests, made once (each holds a FrodoKEM key: keep them few).
fn identity(n: usize) -> Arc<DeviceIdentity> {
    static IDS: OnceLock<Vec<Arc<DeviceIdentity>>> = OnceLock::new();
    IDS.get_or_init(|| {
        (0..3)
            .map(|_| Arc::new(DeviceIdentity::generate(1_800_000_000).unwrap()))
            .collect()
    })[n]
        .clone()
}

/// Whether the job's notice is an error (`None`: no notice).
fn notice_error(done: &Done) -> Option<bool> {
    done.notice.as_ref().map(|n| n.error)
}

impl Device {
    fn join(relay: &TestRelay, entry: &Relay) -> Self {
        let store = Arc::new(MemoryStore::default());
        join(relay, entry, &store);
        let cache = TempDir::new();
        let mut manager = Manager::default();
        manager.cache = Some(cache.path().to_path_buf());
        Self {
            manager,
            store,
            keys: Keys::new(),
            cache,
            anchors: Anchors::default(),
        }
    }

    fn job(&mut self, entry: &Relay, job: Job) -> Snapshot {
        let store: Arc<dyn AccessStore> = self.store.clone();
        let (work, _) = self
            .manager
            .start(entry.clone(), store, job)
            .expect("not busy");
        let (name, returned) = work();
        self.manager.finished(&name, &returned);
        self.manager.snapshot(&name)
    }

    fn share(&mut self, entry: &Relay, op: Op) -> Done {
        let out = Arc::new(Mutex::new(None));
        let work = Work {
            op,
            keys: self.keys.clone(),
            anchors: Arc::new(self.anchors.clone()),
            out: Arc::clone(&out),
        };
        self.job(entry, Job::Share(work));
        let done = out.lock().unwrap().take().expect("a result");
        self.keys = done.keys.clone();
        done
    }

    /// This device is the device of identity `n` (it signs its binding with it).
    fn is(&mut self, n: usize) {
        self.anchors.own = Some(identity(n));
    }

    /// Paired (Own/Trusted) with the device of identity `n`.
    fn pair(&mut self, n: usize, name: &str) {
        let id = identity(n);
        self.anchors.devices.push(Anchor {
            name: name.into(),
            fingerprint: id.fingerprint(),
            key: id.public().device.signing_key.clone(),
        });
    }

    fn id(&self, entry: &Relay) -> MemberId {
        MemberId(self.access_key(entry).verifier())
    }

    fn access_key(&self, entry: &Relay) -> AccessKey {
        let credentials = self.store.get(&entry.fingerprint, false).unwrap().unwrap();
        AccessKey::from_code(&credentials.access_key).unwrap()
    }

    /// The log position the page shows after this device's last job (its slot's state), as
    /// a click on "Confirm device" carries it.
    fn seen(&self, entry: &Relay) -> u64 {
        self.manager
            .slot(&entry.name)
            .and_then(|s| s.ledger.as_ref())
            .map_or(u64::MAX, |l| l.state().next_seq())
    }

    fn state(&self, entry: &Relay) -> patina_link::team::State {
        self.manager
            .slot(&entry.name)
            .and_then(|s| s.ledger.as_ref())
            .map(|l| l.state().clone())
            .expect("synced")
    }
}

fn folder<'a>(done: &'a Done, name: &str) -> &'a FolderView {
    done.library
        .as_ref()
        .expect("a library")
        .folders
        .iter()
        .find(|f| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("folder {name} in {done:?}"))
}

fn opened(done: &Done) -> Vec<(String, u64, String)> {
    done.library
        .as_ref()
        .unwrap()
        .items
        .iter()
        .filter_map(|i| match &i.content {
            Content::Open { name, body, .. } => Some((
                name.clone(),
                i.version,
                String::from_utf8(body.0.to_vec()).unwrap(),
            )),
            _ => None,
        })
        .collect()
}

fn snippet(name: &str, text: &str) -> Body {
    Body(Zeroizing::new(
        format!("[[snippet]]\nname = \"{name}\"\ntext = \"{text}\"\n").into_bytes(),
    ))
}

/// A relay whose management `admin` activated (first Admin) and where `laptop` was approved.
fn team() -> (TestRelay, Relay, Device, Device) {
    let relay = start("tls");
    let entry = relay.entry("home", Mode::Tls);
    let mut admin = Device::join(&relay, &entry);
    let snap = admin.job(&entry, Job::Activate(relay.admin_code().into()));
    assert_eq!(snap.error, None);
    let mut laptop = Device::join(&relay, &entry);
    let snap = laptop.job(&entry, Job::Sync);
    assert_eq!(snap.membership, Some(Membership::Pending));
    let approve = Action::Approve {
        member: laptop.id(&entry),
        name: "Laptop".into(),
    };
    let snap = admin.job(&entry, Job::Act(approve));
    assert_eq!(snap.error, None);
    // Active now: the laptop publishes its storage key.
    let snap = laptop.job(&entry, Job::Sync);
    assert_eq!(snap.membership, Some(Membership::Active));
    (relay, entry, admin, laptop)
}

fn files_of(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| (e.path(), std::fs::read(e.path()).unwrap()))
        .collect()
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn sharing_round_trip_conflict_copy_rekey_and_a_cache_without_plaintext() {
    let (_relay, entry, mut admin, mut laptop) = team();
    let laptop_id = laptop.id(&entry);
    // The admin's desktop and the laptop are paired (Own), so each recognises the other.
    admin.is(0);
    admin.pair(1, "Laptop");
    laptop.is(1);
    laptop.pair(0, "Desktop");

    // Folders: OPS_FOLDER with SOD, NOC and SOC; names sealed, keys wrapped.
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Operations-Team".into(),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let ops_folder = folder(&done, "Operations-Team").id;
    let mut sod: FolderId = [0; 16];
    for name in ["SOD-Shift", "NOC-Shift", "SOC-Shift"] {
        let done = admin.share(
            &entry,
            Op::CreateFolder {
                parent: Some(ops_folder),
                name: name.into(),
            },
        );
        let f = folder(&done, name);
        assert_eq!((f.parent, f.depth), (Some(ops_folder), 1));
        if name == "SOD-Shift" {
            sod = f.id;
        }
    }
    // The laptop sees no folder name and has no access yet.
    let done = laptop.share(&entry, Op::Sync);
    let lib = done.library.as_ref().unwrap();
    assert!(lib
        .folders
        .iter()
        .all(|f| f.name.is_none() && f.status == SyncStatus::NoAccess));
    assert!(!lib.admin);

    // WRITE on OPS_FOLDER, inherited by SOD: no key goes out on its own, the folders show the new
    // device with its fingerprint, recognised as the paired laptop.
    let done = admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::WRITE),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let state = admin.state(&entry);
    assert!(state.wrapped_key(&ops_folder, 0, &laptop_id).is_none());
    assert!(state.wrapped_key(&sod, 0, &laptop_id).is_none());
    let lib = done.library.as_ref().unwrap();
    let paired = Trust::Paired {
        name: "Laptop".into(),
        fingerprint: identity(1).fingerprint().short(),
    };
    assert_eq!(lib.trust.of(&laptop_id), paired);
    assert!(!lib.pair_hint);
    let new: Vec<_> = lib
        .new_devices
        .iter()
        .filter(|d| d.member == laptop_id)
        .collect();
    assert_eq!(new.len(), 4, "OPS_FOLDER and its three subfolders: {new:?}");
    assert!(new
        .iter()
        .all(|d| d.can_confirm && !d.has_key && d.trust == paired));
    assert_eq!(
        new[0].fingerprint,
        super::trust::short_fingerprint(&laptop_id)
    );
    // "Confirm device": the keys of the whole subtree.
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert!(done.library.as_ref().unwrap().new_devices.is_empty());
    let state = admin.state(&entry);
    assert!(state.wrapped_key(&ops_folder, 0, &laptop_id).is_some());
    assert!(state.wrapped_key(&sod, 0, &laptop_id).is_some());
    let rows = share::rights_rows(&state, &admin.id(&entry), &sod);
    let row = rows.iter().find(|r| r.member == laptop_id).unwrap();
    assert_eq!(
        (row.explicit, row.inherited, row.effective),
        (None, Rights::WRITE, Rights::WRITE)
    );

    // Share a snippet; the laptop fetches and opens it.
    let secret = "uptime-marker-7f3a";
    let done = admin.share(
        &entry,
        Op::Put {
            folder: sod,
            base: None,
            kind: Kind::Snippet,
            name: "Disk check".into(),
            body: snippet("Disk check", secret),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "SOD-Shift").status, SyncStatus::Changes(1));
    let items = opened(&done);
    assert_eq!(items.len(), 1, "{done:?}");
    assert_eq!((items[0].0.as_str(), items[0].1), ("Disk check", 1));
    assert!(items[0].2.contains(secret));
    let object = done.library.as_ref().unwrap().items[0].object;
    let again = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&again, "SOD-Shift").status, SyncStatus::InSync);

    // Both change version 1: the laptop is first, the admin's change becomes a copy.
    let done = laptop.share(
        &entry,
        Op::Put {
            folder: sod,
            base: Some((object, 1)),
            kind: Kind::Snippet,
            name: "Disk check".into(),
            body: snippet("Disk check", "df -h"),
        },
    );
    assert_eq!(done.conflict, None, "{done:?}");
    let done = admin.share(
        &entry,
        Op::Put {
            folder: sod,
            base: Some((object, 1)),
            kind: Kind::Snippet,
            name: "Disk check".into(),
            body: snippet("Disk check", "df -hT"),
        },
    );
    assert_eq!(done.conflict, Some(sod), "{done:?}");
    assert!(done
        .notice
        .as_ref()
        .unwrap()
        .text
        .contains("Nothing was overwritten"));
    let items = opened(&done);
    assert_eq!(items.len(), 2, "{items:?}");
    let original = items.iter().find(|i| i.0 == "Disk check").unwrap();
    assert_eq!(original.1, 2);
    assert!(original.2.contains("df -h\""), "the laptop's version stays");
    let copy = items
        .iter()
        .find(|i| i.0.starts_with("Disk check (conflict "))
        .unwrap();
    assert!(copy.2.contains("df -hT"));
    assert!(
        copy.2.contains("name = \"Disk check (conflict "),
        "renamed inside too"
    );

    // The caches hold ciphertext only.
    for device in [&admin, &laptop] {
        let files = files_of(device.cache.path());
        let objects = files
            .iter()
            .find(|(p, _)| p.extension().is_some_and(|e| e == "objects"))
            .expect("a cache of objects");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&objects.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        for (path, bytes) in &files {
            for plain in [
                secret,
                "df -hT",
                "Disk check",
                "Operations-Team",
                "SOD-Shift",
            ] {
                assert!(!contains(bytes, plain), "{plain} in {path:?}");
            }
        }
    }

    // Removed: the laptop keeps nothing new; the next write rekeys without it.
    let snap = admin.job(&entry, Job::Act(Action::Remove { member: laptop_id }));
    assert_eq!(snap.error, None);
    assert!(admin.state(&entry).needs_rekey(&sod));
    let old_key = admin.keys.get(&(sod, 0)).map(|c| c.key.clone()).unwrap();
    let done = admin.share(
        &entry,
        Op::Put {
            folder: sod,
            base: None,
            kind: Kind::Runbook,
            name: "restart.md".into(),
            body: Body(Zeroizing::new(b"# Restart\n".to_vec())),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&sod), Some(1));
    assert!(!state.needs_rekey(&sod));
    assert!(state.wrapped_key(&sod, 1, &admin.id(&entry)).is_some());
    assert!(
        state.wrapped_key(&sod, 1, &laptop_id).is_none(),
        "no key for the removed member"
    );
    // Objects of epoch 0 still open (the old key), the new one too; the removed laptop's
    // version is shown as unverified, not opened.
    assert_eq!(opened(&done).len(), 2, "{done:?}");
    let unverified = done.library.as_ref().unwrap().items.iter();
    assert_eq!(
        unverified
            .filter(|i| i.content == Content::Unverified)
            .count(),
        1
    );
    // A write with the old epoch's key is refused by the relay.
    use crate::remote::team::transport::Connector as _;
    let key = admin.access_key(&entry);
    let mut link = super::transport::RelayConnector.open(&entry, &key).unwrap();
    let env = Envelope::seal(
        &key,
        &old_key,
        state.relay_fp(),
        sod,
        [9; 16],
        1,
        0,
        &Plaintext {
            kind: Kind::Snippet,
            name: "late".into(),
            body: Zeroizing::new(b"x".to_vec()),
        },
    )
    .unwrap();
    let reply = link
        .request(&Request::Put {
            envelope: env,
            base_version: 0,
        })
        .unwrap();
    assert_eq!(
        reply,
        Reply::Error(ReplyError::Rejected(TeamError::BadEpoch))
    );
    // The removed laptop cannot even connect any more.
    let snap = laptop.job(&entry, Job::Sync);
    assert!(snap.error.is_some(), "{snap:?}");
}

/// Appends `action` as `device` (raw: what a modified client or the operator could send).
fn raw_act(device: &mut Device, entry: &Relay, action: Action) {
    let snap = device.job(entry, Job::Act(action));
    assert_eq!(snap.error, None);
}

/// The `FolderKey` of `key` for `member`, as anybody with MANAGE could append it.
fn wrap_for(
    state: &patina_link::team::State,
    key: &FolderKey,
    f: FolderId,
    epoch: u32,
    member: MemberId,
) -> Action {
    // The entry that starts an epoch carries the key commitment.
    let starts = state.current_epoch(&f).is_some_and(|e| epoch > e);
    Action::FolderKey {
        folder: f,
        epoch,
        recipient: member,
        wrapped: crypto::wrap_folder_key(
            key,
            state.storage_key_of(&member).unwrap(),
            state.relay_fp(),
            &f,
            epoch,
            &member,
        )
        .unwrap(),
        commit: starts.then(|| crypto::key_commitment(key, state.relay_fp(), &f, epoch)),
    }
}

fn library(done: &Done) -> &share::Library {
    done.library.as_ref().expect("a library")
}

/// The review's attacks (P29 findings 1 and 2): the operator's admin-by-code device and a
/// device it brings in get no keys without a confirmation by a device that checked them, an
/// epoch the operator starts is never written with, and objects it writes stay unverified.
#[test]
fn the_operator_gets_no_key_and_its_epoch_is_never_used() {
    let (relay, entry, mut admin, mut laptop) = team();
    let (admin_id, laptop_id) = (admin.id(&entry), laptop.id(&entry));
    admin.is(0);
    laptop.is(1);
    // Before pairing, the admin trusts nobody but itself: the hint to pair devices.
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    assert!(library(&done).pair_hint);
    admin.pair(1, "Laptop");
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);

    // The operator makes a device of its own Admin with a new admin code, and brings in a
    // second device that it approves, promotes and names "Laptop".
    let mut ops = Device::join(&relay, &entry);
    assert_eq!(
        ops.job(&entry, Job::Activate(relay.admin_code().into()))
            .error,
        None
    );
    let ops_id = ops.id(&entry);
    let mut proxy = Device::join(&relay, &entry);
    proxy.job(&entry, Job::Sync);
    let proxy_id = proxy.id(&entry);
    raw_act(
        &mut ops,
        &entry,
        Action::Approve {
            member: proxy_id,
            name: "Laptop".into(),
        },
    );
    raw_act(
        &mut ops,
        &entry,
        Action::SetRole {
            member: proxy_id,
            role: patina_link::team::Role::Admin,
        },
    );
    proxy.job(&entry, Job::Sync);
    admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::WRITE),
        },
    );
    // Syncs and new folders of the key holder hand neither of them a key; both show as new
    // devices, not checked, and cannot be confirmed.
    admin.share(&entry, Op::Sync);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: Some(ops_folder),
            name: "SOD".into(),
        },
    );
    let sod = folder(&done, "SOD").id;
    let state = admin.state(&entry);
    for (who, f) in [
        (ops_id, ops_folder),
        (proxy_id, ops_folder),
        (ops_id, sod),
        (proxy_id, sod),
    ] {
        assert!(state.storage_key_of(&who).is_some());
        assert!(state.wrapped_key(&f, 0, &who).is_none());
        let d = library(&done)
            .new_devices
            .iter()
            .find(|d| d.member == who && d.folder == f)
            .unwrap_or_else(|| panic!("{who:?} listed"));
        assert_eq!(d.trust, Trust::Unconfirmed);
        assert!(!d.can_confirm);
    }
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: proxy_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(true), "{done:?}");
    assert!(admin
        .state(&entry)
        .wrapped_key(&ops_folder, 0, &proxy_id)
        .is_none());
    // The operator's device holds no key and sees no folder name.
    let done = ops.share(&entry, Op::Sync);
    assert_eq!(folder_status(&done, ops_folder), SyncStatus::WaitingForKey);
    assert!(library(&done).folders.iter().all(|f| f.name.is_none()));

    // The paired laptop is confirmed with a click and opens the folder.
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::InSync);
    let lib = library(&done);
    assert!(matches!(lib.trust.of(&admin_id), Trust::Paired { .. }));
    assert_eq!(lib.trust.of(&ops_id), Trust::Unconfirmed);
    assert_eq!(lib.trust.of(&proxy_id), Trust::Unconfirmed);

    // The operator starts its own epoch and wraps its key for everybody.
    let k_op = FolderKey::generate().unwrap();
    ops.job(&entry, Job::Sync);
    for who in [ops_id, admin_id, laptop_id, proxy_id] {
        let state = ops.state(&entry);
        raw_act(
            &mut ops,
            &entry,
            wrap_for(&state, &k_op, ops_folder, 1, who),
        );
    }
    // The laptop (no MANAGE) does not use it: a clear problem, nothing written.
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::UntrustedKey);
    let done = laptop.share(
        &entry,
        Op::Put {
            folder: ops_folder,
            base: None,
            kind: Kind::Snippet,
            name: "Leak".into(),
            body: snippet("Leak", "secret"),
        },
    );
    assert_eq!(
        done.notice.as_ref().map(|n| n.text.clone()),
        Some(share::ShareError::UntrustedEpoch.message())
    );
    // The admin manages OPS_FOLDER: its write renews the key first – for itself and the confirmed
    // laptop, never for the operator's devices.
    let secret = "rotation-marker-91c2";
    let done = admin.share(
        &entry,
        Op::Put {
            folder: ops_folder,
            base: None,
            kind: Kind::Snippet,
            name: "Uptime".into(),
            body: snippet("Uptime", secret),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(2));
    assert_eq!(state.epoch_starter(&ops_folder, 2), Some(&admin_id));
    assert!(state.wrapped_key(&ops_folder, 2, &laptop_id).is_some());
    assert!(state.wrapped_key(&ops_folder, 2, &ops_id).is_none());
    assert!(state.wrapped_key(&ops_folder, 2, &proxy_id).is_none());
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::Changes(1));
    assert!(opened(&done).iter().any(|i| i.2.contains(secret)));

    // An object the operator writes under an epoch of its own stays unverified.
    ops.job(&entry, Job::Sync);
    let state = ops.state(&entry);
    raw_act(
        &mut ops,
        &entry,
        wrap_for(&state, &k_op, ops_folder, 3, ops_id),
    );
    use crate::remote::team::transport::Connector as _;
    let key = ops.access_key(&entry);
    let mut link = super::transport::RelayConnector.open(&entry, &key).unwrap();
    let env = Envelope::seal(
        &key,
        &k_op,
        state.relay_fp(),
        ops_folder,
        [7; 16],
        1,
        3,
        &Plaintext {
            kind: Kind::Snippet,
            name: "Uptime".into(),
            body: Zeroizing::new(b"evil".to_vec()),
        },
    )
    .unwrap();
    let reply = link
        .request(&Request::Put {
            envelope: env,
            base_version: 0,
        })
        .unwrap();
    // The operator does not count in the folder, so neither does its epoch: the relay's own
    // `check_envelope` refuses the object, and nothing reaches the laptop.
    assert!(
        matches!(
            reply,
            Reply::Error(ReplyError::Rejected(TeamError::BadEpoch))
        ),
        "{reply:?}"
    );
    let done = laptop.share(&entry, Op::Sync);
    assert!(!library(&done).items.iter().any(|i| i.object == [7; 16]));
    assert!(!opened(&done).iter().any(|i| i.2.contains("evil")));
}

#[test]
fn a_key_that_does_not_match_its_epochs_commitment_is_never_used() {
    // Review finding 3: a key holder (a co-manager, or the relay ordering entries) wraps a
    // different key under the current epoch for a new reader.
    let (_relay, entry, mut admin, mut laptop) = team();
    // Paired, so the laptop takes keys the admin wraps (the trust rules); the commitment
    // check comes on top.
    admin.is(0);
    admin.pair(1, "Laptop");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops = folder(&done, "Ops").id;
    let laptop_id = laptop.id(&entry);
    // WRITE for the laptop, without the admin's client handing over the key ...
    let snap = admin.job(
        &entry,
        Job::Act(Action::Rights {
            folder: ops,
            member: laptop_id,
            rights: Some(Rights::WRITE),
        }),
    );
    assert_eq!(snap.error, None);
    // ... and another key under epoch 0 instead.
    let state = admin.state(&entry);
    let other = FolderKey::generate().unwrap();
    let wrapped = crypto::wrap_folder_key(
        &other,
        state.storage_key_of(&laptop_id).unwrap(),
        state.relay_fp(),
        &ops,
        0,
        &laptop_id,
    )
    .unwrap();
    let snap = admin.job(
        &entry,
        Job::Act(Action::FolderKey {
            folder: ops,
            epoch: 0,
            recipient: laptop_id,
            wrapped,
            commit: None,
        }),
    );
    assert_eq!(snap.error, None);
    // The laptop refuses to write with it, says why, and opens nothing with it.
    let done = laptop.share(
        &entry,
        Op::Put {
            folder: ops,
            base: None,
            kind: Kind::Snippet,
            name: "Uptime".into(),
            body: snippet("Uptime", "uptime"),
        },
    );
    assert_eq!(
        done.notice,
        Some(Notice::plain(ShareError::BadKey.message(), true)),
        "{done:?}"
    );
    assert!(laptop.keys.is_empty(), "the key was not kept");
    let state = laptop.state(&entry);
    assert!(state.wrapped_key(&ops, 0, &laptop_id).is_some());
}

fn folder_status(done: &Done, id: FolderId) -> SyncStatus {
    library(done)
        .folders
        .iter()
        .find(|f| f.id == id)
        .expect("listed")
        .status
}

fn view(rights: Rights, status: SyncStatus) -> FolderView {
    FolderView {
        id: [1; 16],
        parent: None,
        depth: 0,
        name: Some("Ops".into()),
        rights,
        status,
    }
}

#[test]
fn rights_and_sharing_are_offered_only_to_those_who_may() {
    assert!(share_page::offered(&view(Rights::NONE, SyncStatus::NoAccess)).is_empty());
    assert!(share_page::offered(&view(Rights::READ, SyncStatus::InSync)).is_empty());
    assert_eq!(
        share_page::offered(&view(Rights::WRITE, SyncStatus::InSync)),
        vec![FormKind::Share]
    );
    assert_eq!(
        share_page::offered(&view(Rights::MANAGE, SyncStatus::InSync)),
        vec![FormKind::Share, FormKind::Folder, FormKind::Rights]
    );
    assert!(share_page::offered(&view(Rights::WRITE, SyncStatus::WaitingForKey)).is_empty());
    // Nobody is offered more than they hold.
    let levels = |mine| {
        share_page::rights_choices(mine)
            .into_iter()
            .map(|(r, _)| r)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        levels(Rights::WRITE),
        vec![
            None,
            Some(Rights::NONE),
            Some(Rights::READ),
            Some(Rights::WRITE)
        ]
    );
    assert_eq!(levels(Rights::MANAGE).len(), 5);
}

#[test]
fn conflict_names_keep_the_limit_and_the_page_flow() {
    let name = share::conflict_name("Disk", 1_767_225_600);
    assert!(name.starts_with("Disk (conflict 20"), "{name}");
    assert!(name.ends_with(')'));
    let long = "ä".repeat(200);
    let name = share::conflict_name(&long, 0);
    assert!(name.len() <= patina_link::team::crypto::MAX_OBJECT_NAME_LEN);
    // The page: "Create" sends the typed name with the open form's parent.
    let mut page = share_page::State::default();
    let form = share_page::Form {
        relay: "home".into(),
        folder: Some([2; 16]),
        kind: FormKind::Folder,
    };
    assert_eq!(page.update(share_page::Msg::Open(form)), None);
    page.update(share_page::Msg::Name("NOC".into()));
    assert_eq!(
        page.update(share_page::Msg::Create),
        Some(share_page::Request::Op(
            "home".into(),
            Op::CreateFolder {
                parent: Some([2; 16]),
                name: "NOC".into()
            }
        ))
    );
    assert!(page.form.is_none());
}

#[test]
fn taking_an_item_adds_an_own_snippet_or_runbook_and_the_page_renders() {
    use super::share::{ItemView, Library};
    use super::share_page::{Access, RelayRow, Request};
    use crate::library::layout::Kind as ItemKind;
    let dir = TempDir::new();
    let home = dir.path().join("a");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = crate::test_env::app_with_config(&home);
    app.open_settings();
    let runbooks = app
        .config_file
        .path
        .as_deref()
        .map(crate::runbook::folder_beside)
        .unwrap();
    std::fs::create_dir_all(&runbooks).unwrap();
    app.settings.snippets.list.push(crate::snippets::Snippet {
        name: "Disk".into(),
        text: "df -h".into(),
        ..Default::default()
    });
    // What "Share here" offers and sends: the own snippet's canonical text.
    assert!(app
        .library_own_names()
        .contains(&(ItemKind::Snippet, "Disk".to_owned())));
    let text = app.library_own_text(ItemKind::Snippet, "Disk").unwrap();
    assert!(text.contains("df -h"));
    // A library with a snippet of the same name and a runbook conflict copy.
    let item = |object: u8, kind, name: &str, body: &str| ItemView {
        folder: [1; 16],
        object: [object; 16],
        version: 1,
        content: Content::Open {
            kind,
            name: name.into(),
            body: Body(Zeroizing::new(body.as_bytes().to_vec())),
        },
    };
    let library = Library {
        folders: vec![view(Rights::WRITE, SyncStatus::InSync)],
        items: vec![
            item(1, Kind::Snippet, "Disk", &text.replace("df -h", "df -hT")),
            item(
                2,
                Kind::Runbook,
                "restart.md (conflict 2026-12-29 10:00)",
                "# Restart\n",
            ),
            ItemView {
                folder: [1; 16],
                object: [3; 16],
                version: 4,
                content: Content::Unverified,
            },
        ],
        admin: true,
        ..Library::default()
    };
    app.library.relay.set_library("home", library.clone());
    let _ = app.relay_library_request(Request::Take {
        relay: "home".into(),
        object: [1; 16],
    });
    let snippets = &app.settings.snippets.list;
    assert_eq!(snippets.len(), 2, "{snippets:?}");
    assert!(snippets
        .iter()
        .any(|s| s.name != "Disk" && s.text == "df -hT"));
    app.library.relay.set_library("home", library.clone());
    let _ = app.relay_library_request(Request::Take {
        relay: "home".into(),
        object: [2; 16],
    });
    let files: Vec<String> = std::fs::read_dir(&runbooks)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        files
            .iter()
            .any(|f| f.starts_with("restart-md-conflict") && f.ends_with(".md")),
        "{files:?}"
    );
    // The page renders a relay with folders, items, an unverified object and open forms.
    let dialog = app.settings_dialog.as_mut().unwrap();
    let page = &mut dialog.library.relay;
    page.relays = vec![RelayRow {
        name: "home".into(),
        access: Access::Ready,
        busy: false,
        notice: Some(Notice::named(
            "Shared “{name}”.",
            &[("name", "Disk")],
            false,
        )),
        library: Some(library),
        conflicts: [[1; 16]].into(),
        rights: Vec::new(),
        trust: Default::default(),
        new_devices: Vec::new(),
        first_steps: false,
    }];
    page.form = Some(share_page::Form {
        relay: "home".into(),
        folder: Some([1; 16]),
        kind: FormKind::Share,
    });
    let _ = crate::settings_library::view(&dialog.library);
}

#[test]
fn folder_item_and_member_names_are_hidden_in_presentation_mode() {
    use super::share::{ItemView, Library, RightsRow};
    use super::share_page::{Access, RelayRow};
    let library = Library {
        folders: vec![view(Rights::MANAGE, SyncStatus::InSync)],
        items: vec![ItemView {
            folder: [1; 16],
            object: [1; 16],
            version: 1,
            content: Content::Open {
                kind: Kind::Snippet,
                name: "Secret-Snippet".into(),
                body: Body::default(),
            },
        }],
        admin: true,
        ..Library::default()
    };
    let state = share_page::State {
        relays: vec![RelayRow {
            name: "home".into(),
            access: Access::Ready,
            busy: false,
            notice: Some(Notice::named(
                "Shared “{name}”.",
                &[("name", "Secret-Snippet")],
                false,
            )),
            library: Some(library),
            conflicts: Default::default(),
            rights: vec![RightsRow {
                member: MemberId([5; 32]),
                name: "Laptop-of-Jo".into(),
                short: "abcd".into(),
                role: patina_link::team::Role::Member,
                explicit: None,
                inherited: Rights::READ,
                effective: Rights::READ,
                by_code_without_key: false,
            }],
            trust: Default::default(),
            new_devices: Vec::new(),
            first_steps: false,
        }],
        form: Some(share_page::Form {
            relay: "home".into(),
            folder: Some([1; 16]),
            kind: FormKind::Rights,
        }),
        ..Default::default()
    };
    let shown = || {
        crate::present_view::start_recording();
        let _ = share_page::sections(&state);
        crate::present_view::take_shown().join("\n")
    };
    let plain = shown();
    for name in ["Ops", "Secret-Snippet", "Laptop-of-Jo"] {
        assert!(plain.contains(name), "{name}: {plain}");
    }
    let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    let presenting = shown();
    crate::present_view::set(None);
    for name in ["Ops", "Secret-Snippet", "Laptop-of-Jo"] {
        assert!(!presenting.contains(name), "{name}: {presenting}");
    }
    assert!(presenting.contains("Shared “…”."), "{presenting}");
}

/// A sharing job cut short by its time or byte limit says so, translated (what verified is
/// kept): the step it cut reports the limit itself (`LinkError::Limit`), a notice that is no
/// error gives way to it, and an earlier error of the job is never hidden by it. The library
/// it brought from verified data stays.
#[test]
fn a_sharing_job_cut_by_a_limit_tells_the_limit() {
    use super::ledger::Problem;
    use super::share::Library;
    use super::share_app::finished_job;
    use super::transport::Limit;
    use crate::i18n::{set_language, tr, Lang};
    use crate::remote::paths::client::LinkError;
    let job = |notice: Option<Notice>| Done {
        library: Some(Library {
            seq: 9,
            ..Library::default()
        }),
        notice,
        ..Done::default()
    };
    set_language(Lang::De);
    for limit in [Limit::Deadline, Limit::LogBytes] {
        let text = Problem::Limit(limit).message();
        // The cut step's own error is the translated limit text, as a Problem too.
        let cut = LinkError::Limit(limit);
        assert_eq!(cut.message(), text);
        assert_eq!(Problem::from(cut.clone()), Problem::Limit(limit));
        assert_eq!(ShareError::from(cut.clone()).message(), text);
        // That error is not said twice.
        let done = job(Some(Notice::plain(cut.message(), true)));
        let done = finished_job(Some(done), Some(&Problem::Limit(limit))).unwrap();
        assert_eq!(done.notice.as_ref().map(|n| &n.text), Some(&text));
        assert_eq!(done.library.map(|l| l.seq), Some(9), "the library stays");
        // A notice that is no error (or none) gives way to the limit.
        for before in [None, Some(Notice::plain("Gelöscht.".into(), false))] {
            let done = finished_job(Some(job(before)), Some(&Problem::Limit(limit))).unwrap();
            let notice = done.notice.unwrap();
            assert_eq!(notice.text, text);
            assert!(notice.error);
        }
        // An earlier error of the job itself stays first, the limit follows.
        let bad = ShareError::BadKey.message();
        let done = job(Some(Notice::plain(bad.clone(), true)));
        let notice = finished_job(Some(done), Some(&Problem::Limit(limit)))
            .unwrap()
            .notice
            .unwrap();
        assert!(notice.error);
        assert!(notice.text.starts_with(&bad), "{}", notice.text);
        assert!(notice.text.ends_with(&text), "{}", notice.text);
        // Also with the names of a conflict notice hidden in presentation mode.
        let conflict = Notice::named(
            tr("“{name}” was changed by somebody else meanwhile. Nothing was overwritten: yours was stored as “{copy}”."),
            &[("name", "Kunde-X"), ("copy", "Kunde-X (2)")],
            true,
        );
        let notice = finished_job(Some(job(Some(conflict))), Some(&Problem::Limit(limit)))
            .unwrap()
            .notice
            .unwrap();
        assert!(notice.text.contains("Kunde-X (2)") && notice.text.ends_with(&text));
        let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        let shown = notice.shown().to_owned();
        crate::present_view::set(None);
        assert!(
            !shown.contains("Kunde") && shown.ends_with(&text),
            "{shown}"
        );
    }
    set_language(Lang::En);
    // Any other problem leaves the job's own notice; no result tells why.
    let done = Done {
        notice: Some(Notice::plain("Shared.".into(), false)),
        ..Done::default()
    };
    let done = finished_job(Some(done), Some(&Problem::Stale)).unwrap();
    assert_eq!(done.notice.map(|n| n.text), Some("Shared.".into()));
    let none = finished_job(None, None).unwrap_err();
    assert_eq!(none.text, tr("The job broke off."));
    let none = finished_job(None, Some(&Problem::Stale)).unwrap_err();
    assert_eq!(none.text, Problem::Stale.message());
}

/// Every notice that names something hides the names in presentation mode, in English and in
/// German (whose quotation marks „…“ an earlier text parser did not know), also when the
/// language or presentation mode changes after the notice was made.
#[test]
fn notices_hide_names_in_presentation_mode_in_every_language() {
    use crate::i18n::{set_language, tr, Lang};
    type Make = fn() -> Notice;
    let makers: [Make; 4] = [
        || Notice::named(tr("Shared “{name}”."), &[("name", "Kunde-X-Zugang")], false),
        || {
            Notice::named(
                tr("Folder “{name}” created."),
                &[("name", "Kunde-X")],
                false,
            )
        },
        || {
            Notice::named(
                tr("Added to your own items as “{name}”."),
                &[("name", "Kunde-X-Zugang (2)")],
                false,
            )
        },
        || {
            Notice::named(
                tr("“{name}” was changed by somebody else meanwhile. Nothing was overwritten: yours was stored as “{copy}”."),
                &[("name", "Kunde-X-Zugang"), ("copy", "Kunde-X-Zugang (conflict)")],
                true,
            )
        },
    ];
    let masker = || std::rc::Rc::new(crate::present::Masker::new(&[], &[], vec![], vec![]));
    for lang in [Lang::En, Lang::De] {
        set_language(lang);
        for make in makers {
            let notice = make();
            assert!(notice.shown().contains("Kunde-X"), "{notice:?}");
            crate::present_view::set(Some(masker()));
            let shown = notice.shown().to_owned();
            crate::present_view::set(None);
            assert!(!shown.contains("Kunde"), "{lang:?}: {shown}");
            assert!(shown.contains('…'), "{lang:?}: {shown}");
            // The rest of the sentence stays (the German text is not cut off at its quote).
            assert!(shown.ends_with('.'), "{lang:?}: {shown}");
        }
    }
    set_language(Lang::De);
    let notice = makers[0]();
    assert_eq!(notice.text, "„Kunde-X-Zugang“ geteilt.");
    crate::present_view::set(Some(masker()));
    assert_eq!(notice.shown(), "„…“ geteilt.");
    crate::present_view::set(None);
    set_language(Lang::En);
    // A notice without names shows as it is.
    let plain = Notice::plain("Deleted.".into(), false);
    assert_eq!(plain.shown(), "Deleted.");
}

#[test]
fn the_new_device_banner_shows_only_for_readers_this_device_does_not_trust() {
    use super::share_page::{Access, RelayRow};
    let (_relay, entry, mut admin, mut laptop) = team();
    let laptop_id = laptop.id(&entry);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    // Nobody but this device reads OPS_FOLDER: no banner, and the first steps for the admin.
    let lib = done.library.clone().unwrap();
    assert!(lib.new_devices.is_empty(), "{:?}", lib.new_devices);
    assert!(lib.pair_hint);
    // The laptop (approved, not paired with this device) gets READ.
    admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::READ),
        },
    );
    let done = admin.share(&entry, Op::Sync);
    let lib = done.library.clone().unwrap();
    let new: Vec<_> = lib
        .new_devices
        .iter()
        .map(|d| (d.folder, d.member))
        .collect();
    assert_eq!(new, vec![(ops_folder, laptop_id)]);
    let device = &lib.new_devices[0];
    assert_eq!(device.trust, super::trust::Trust::Unconfirmed);
    assert!(!device.can_confirm, "never for a device nobody confirmed");
    assert!(
        admin
            .state(&entry)
            .wrapped_key(&ops_folder, 0, &laptop_id)
            .is_none(),
        "no key went out on its own"
    );
    // The page shows the banner with the fingerprint, without "Confirm device".
    let state = share_page::State {
        relays: vec![RelayRow {
            name: "home".into(),
            access: Access::Ready,
            busy: false,
            notice: None,
            trust: lib.trust.clone(),
            new_devices: lib.new_devices.clone(),
            first_steps: lib.pair_hint,
            library: Some(lib),
            conflicts: Default::default(),
            rights: Vec::new(),
        }],
        ..Default::default()
    };
    crate::present_view::start_recording();
    let _ = share_page::sections(&state);
    let shown = crate::present_view::take_shown().join("\n");
    assert!(
        shown.contains(&super::trust::short_fingerprint(&laptop_id)),
        "{shown}"
    );
    assert!(
        !shown.contains(crate::i18n::tr("Confirm device")),
        "{shown}"
    );
    // A device never lists itself.
    let done = laptop.share(&entry, Op::Sync);
    assert!(done
        .library
        .unwrap()
        .new_devices
        .iter()
        .all(|d| d.member != laptop_id));
}

/// A colleague's device paired with the admin's desktop (identity 2), approved and bound.
fn colleague_of(relay: &TestRelay, entry: &Relay, admin: &mut Device) -> (Device, MemberId) {
    let mut colleague = Device::join(relay, entry);
    colleague.is(2);
    colleague.pair(0, "Desktop");
    colleague.job(entry, Job::Sync);
    let id = colleague.id(entry);
    admin.job(
        entry,
        Job::Act(Action::Approve {
            member: id,
            name: "Colleague".into(),
        }),
    );
    colleague.share(entry, Op::Sync);
    (colleague, id)
}

fn put(device: &mut Device, entry: &Relay, folder: FolderId, name: &str) -> Done {
    let done = device.share(
        entry,
        Op::Put {
            folder,
            base: None,
            kind: Kind::Snippet,
            name: name.into(),
            body: snippet(name, name),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    done
}

/// Review P29-3, findings 1 and 3: a confirmation is void after any loss of access, whoever
/// gives the access back; an honest rekey hands the new key only to readers confirmed since
/// their last loss, and drops none of them.
#[test]
fn a_revoked_device_gets_no_key_again_without_a_new_confirm() {
    let (relay, entry, mut admin, mut laptop) = team();
    let (admin_id, laptop_id) = (admin.id(&entry), laptop.id(&entry));
    admin.is(0);
    admin.pair(1, "Laptop");
    admin.pair(2, "Colleague");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);
    let (mut colleague, colleague_id) = colleague_of(&relay, &entry, &mut admin);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    for m in [laptop_id, colleague_id] {
        admin.share(
            &entry,
            Op::Rights {
                folder: ops_folder,
                member: m,
                rights: Some(Rights::READ),
            },
        );
        let done = admin.share(
            &entry,
            Op::Confirm {
                folder: ops_folder,
                member: m,
                seen: admin.seen(&entry),
            },
        );
        assert_eq!(notice_error(&done), Some(false), "{done:?}");
    }
    let mut ops = Device::join(&relay, &entry);
    assert_eq!(
        ops.job(&entry, Job::Activate(relay.admin_code().into()))
            .error,
        None
    );
    ops.job(&entry, Job::Sync);
    let ops_id = ops.id(&entry);

    // (b) The admin takes the colleague's READ away; the relay sequences the operator's
    // regrant right after it, before the admin's rekey.
    raw_act(
        &mut admin,
        &entry,
        Action::Rights {
            folder: ops_folder,
            member: colleague_id,
            rights: None,
        },
    );
    raw_act(
        &mut ops,
        &entry,
        Action::Rights {
            folder: ops_folder,
            member: colleague_id,
            rights: Some(Rights::READ),
        },
    );
    let done = put(&mut admin, &entry, ops_folder, "One");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(1));
    assert!(state.wrapped_key(&ops_folder, 1, &laptop_id).is_some());
    assert!(
        state.wrapped_key(&ops_folder, 1, &colleague_id).is_none(),
        "a reader again, trusted, held the old epoch – but not confirmed since its loss"
    );
    let shown = library(&done)
        .new_devices
        .iter()
        .find(|d| d.member == colleague_id && d.folder == ops_folder)
        .expect("listed as a new device");
    assert!(shown.can_confirm && !shown.has_key);
    // Only a new click gives it the key again.
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: colleague_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert!(admin
        .state(&entry)
        .wrapped_key(&ops_folder, 1, &colleague_id)
        .is_some());

    // (a) The admin blocks the colleague; the operator's admin-by-code device unblocks it.
    admin.job(
        &entry,
        Job::Act(Action::Block {
            member: colleague_id,
        }),
    );
    raw_act(
        &mut ops,
        &entry,
        Action::Unblock {
            member: colleague_id,
        },
    );
    // It is still the admin's paired device, but the honest rekey leaves it out.
    colleague.share(&entry, Op::Sync);
    let done = put(&mut admin, &entry, ops_folder, "Two");
    assert!(matches!(
        library(&done).trust.of(&colleague_id),
        Trust::Paired { .. }
    ));
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(2));
    assert!(state.wrapped_key(&ops_folder, 2, &laptop_id).is_some());
    assert!(state.wrapped_key(&ops_folder, 2, &colleague_id).is_none());

    // (c) The operator starts an epoch of its own naming the revoked device: the honest
    // rekey excludes it and still includes the confirmed laptop, which never held the
    // operator's epoch.
    ops.job(&entry, Job::Sync);
    let k_op = FolderKey::generate().unwrap();
    for who in [ops_id, colleague_id] {
        let state = ops.state(&entry);
        raw_act(
            &mut ops,
            &entry,
            wrap_for(&state, &k_op, ops_folder, 3, who),
        );
    }
    put(&mut admin, &entry, ops_folder, "Three");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(4));
    assert_eq!(state.epoch_starter(&ops_folder, 4), Some(&admin_id));
    assert!(
        state.wrapped_key(&ops_folder, 4, &laptop_id).is_some(),
        "no reader dropped"
    );
    assert!(state.wrapped_key(&ops_folder, 4, &colleague_id).is_none());
    assert!(state.wrapped_key(&ops_folder, 4, &ops_id).is_none());
    let done = laptop.share(&entry, Op::Sync);
    let names: Vec<String> = opened(&done).into_iter().map(|i| i.0).collect();
    for name in ["One", "Two", "Three"] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    // A new click by the admin brings the colleague back.
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: colleague_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert!(admin
        .state(&entry)
        .wrapped_key(&ops_folder, 4, &colleague_id)
        .is_some());
}

/// Review P29-3, finding 2 (and 4): unpairing a device under Remote access → Devices takes
/// its member out of this device's checked set at once; the next rekey leaves it out.
#[test]
fn unpairing_a_device_takes_it_out_of_trust() {
    let (_relay, entry, mut admin, mut laptop) = team();
    let laptop_id = laptop.id(&entry);
    admin.is(0);
    admin.pair(1, "Laptop");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::READ),
        },
    );
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    assert!(matches!(
        library(&done).trust.of(&laptop_id),
        Trust::Paired { .. }
    ));
    admin.anchors.devices.retain(|a| a.name != "Laptop");
    let done = admin.share(&entry, Op::Sync);
    assert_eq!(library(&done).trust.of(&laptop_id), Trust::Unconfirmed);
    let shown = library(&done)
        .new_devices
        .iter()
        .find(|d| d.member == laptop_id)
        .expect("listed again, without a button");
    assert!(!shown.can_confirm);
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(true), "{done:?}");
}

/// The user's rule end to end: the first admin (made by the admin code) creates its own
/// folder; a colleague joins (pairs with the admin, the admin confirms, keys arrive); the
/// colleague's own folder stays closed to the admin until the colleague confirms it; the
/// admin's own second device gets the admin's folders after its click, and nothing of the
/// colleague's folder until the colleague pairs with it and confirms.
#[test]
fn own_folders_own_devices_and_a_colleague() {
    let (relay, entry, mut admin, mut laptop) = team();
    let (admin_id, laptop_id) = (admin.id(&entry), laptop.id(&entry));
    admin.is(0);
    admin.pair(1, "Laptop");
    admin.pair(2, "Kim");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    // The colleague joins: approved, paired with the admin, READ, the admin's click.
    let (mut kim, kim_id) = colleague_of(&relay, &entry, &mut admin);
    admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: kim_id,
            rights: Some(Rights::READ),
        },
    );
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: kim_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    put(&mut admin, &entry, ops_folder, "Uptime");
    let done = kim.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::Changes(1));
    assert!(opened(&done).iter().any(|i| i.0 == "Uptime"));

    // The colleague (made Admin) creates its own folder: it makes the key, nobody else gets
    // it, the admin's role included.
    admin.job(
        &entry,
        Job::Act(Action::SetRole {
            member: kim_id,
            role: patina_link::team::Role::Admin,
        }),
    );
    let done = kim.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Kim".into(),
        },
    );
    let kims = folder(&done, "Kim").id;
    let done = admin.share(&entry, Op::Sync);
    assert_eq!(folder_status(&done, kims), SyncStatus::WaitingForKey);
    // The admin's own laptop: READ on both, the admin's click covers OPS_FOLDER only.
    for f in [ops_folder, kims] {
        admin.share(
            &entry,
            Op::Rights {
                folder: f,
                member: laptop_id,
                rights: Some(Rights::READ),
            },
        );
    }
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    assert!(admin
        .state(&entry)
        .wrapped_key(&kims, 0, &laptop_id)
        .is_none());
    assert_eq!(folder_status(&done, kims), SyncStatus::WaitingForKey);
    admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    // The colleague paired with the admin confirms the admin in its folder.
    let done = kim.share(&entry, Op::Sync);
    let shown = library(&done)
        .new_devices
        .iter()
        .find(|d| d.member == admin_id && d.folder == kims)
        .expect("the admin is listed in Kim's folder");
    assert!(shown.can_confirm);
    let laptop_row = library(&done)
        .new_devices
        .iter()
        .find(|d| d.member == laptop_id && d.folder == kims)
        .expect("the laptop is listed too");
    assert!(!laptop_row.can_confirm, "the colleague did not check it");
    kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: admin_id,
            seen: kim.seen(&entry),
        },
    );
    let done = admin.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Kim").status, SyncStatus::InSync);
    // The laptop: OPS_FOLDER yes, the colleague's folder no – also not through the admin's sync.
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::Changes(1));
    assert_eq!(folder_status(&done, kims), SyncStatus::WaitingForKey);
    assert!(admin
        .state(&entry)
        .wrapped_key(&kims, 0, &laptop_id)
        .is_none());
    // Until the colleague pairs with the laptop (a pairing counts on both sides) and confirms
    // it.
    kim.pair(1, "Laptop");
    laptop.pair(2, "Kim");
    let done = kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen: kim.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Kim").status, SyncStatus::InSync);
}

/// A reader checked only by B still gets the new epoch after A's rekey: A leaves it out (A did
/// not check it), and B's sync wraps the new key for it, because B confirmed it there.
#[test]
fn a_reader_checked_only_by_another_member_gets_the_new_epoch_through_it() {
    let (relay, entry, mut admin, mut laptop) = team();
    let laptop_id = laptop.id(&entry);
    admin.is(0);
    admin.pair(1, "Laptop");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.pair(2, "Kim");
    laptop.share(&entry, Op::Sync);
    let mut kim = Device::join(&relay, &entry);
    kim.is(2);
    kim.pair(1, "Laptop");
    kim.job(&entry, Job::Sync);
    let kim_id = kim.id(&entry);
    admin.job(
        &entry,
        Job::Act(Action::Approve {
            member: kim_id,
            name: "Kim".into(),
        }),
    );
    kim.share(&entry, Op::Sync);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::MANAGE),
        },
    );
    admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    let done = admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: kim_id,
            rights: Some(Rights::READ),
        },
    );
    let row = library(&done)
        .new_devices
        .iter()
        .find(|d| d.member == kim_id)
        .expect("listed on the admin's side");
    assert!(row.trust == Trust::Unconfirmed && !row.can_confirm);
    let done = laptop.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: kim_id,
            seen: laptop.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    // The operator's epoch makes the admin rekey: for itself and the laptop, not for Kim.
    let mut ops = Device::join(&relay, &entry);
    ops.job(&entry, Job::Activate(relay.admin_code().into()));
    ops.job(&entry, Job::Sync);
    let k_op = FolderKey::generate().unwrap();
    let (state, ops_id) = (ops.state(&entry), ops.id(&entry));
    raw_act(
        &mut ops,
        &entry,
        wrap_for(&state, &k_op, ops_folder, 1, ops_id),
    );
    put(&mut admin, &entry, ops_folder, "Uptime");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(2));
    assert!(state.wrapped_key(&ops_folder, 2, &laptop_id).is_some());
    assert!(state.wrapped_key(&ops_folder, 2, &kim_id).is_none());
    // The laptop's sync wraps epoch 2 for Kim, who then reads what the laptop writes there.
    laptop.share(&entry, Op::Sync);
    assert!(laptop
        .state(&entry)
        .wrapped_key(&ops_folder, 2, &kim_id)
        .is_some());
    put(&mut laptop, &entry, ops_folder, "Df");
    let done = kim.share(&entry, Op::Sync);
    assert!(opened(&done).iter().any(|i| i.0 == "Df"), "{done:?}");
    // The admin's object stays unverified for Kim: Kim did not check the admin.
    assert!(!opened(&done).iter().any(|i| i.0 == "Uptime"));
}

/// Kim's own folder "Kim" with the laptop confirmed in it by Kim; the admin (by code) is
/// paired with Kim both ways but never confirmed there. Returns (kim, kim_id, kims).
fn kims_folder(
    relay: &TestRelay,
    entry: &Relay,
    admin: &mut Device,
    laptop: &mut Device,
) -> (Device, MemberId, FolderId) {
    let laptop_id = laptop.id(entry);
    admin.is(0);
    admin.pair(2, "Kim");
    admin.share(entry, Op::Sync);
    laptop.is(1);
    laptop.pair(2, "Kim");
    laptop.share(entry, Op::Sync);
    let (mut kim, kim_id) = colleague_of(relay, entry, admin);
    kim.pair(1, "Laptop");
    admin.job(
        entry,
        Job::Act(Action::SetRole {
            member: kim_id,
            role: patina_link::team::Role::Admin,
        }),
    );
    let done = kim.share(
        entry,
        Op::CreateFolder {
            parent: None,
            name: "Kim".into(),
        },
    );
    let kims = folder(&done, "Kim").id;
    kim.share(
        entry,
        Op::Rights {
            folder: kims,
            member: laptop_id,
            rights: Some(Rights::READ),
        },
    );
    let done = kim.share(
        entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen: kim.seen(entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    put(&mut kim, entry, kims, "Zero");
    (kim, kim_id, kims)
}

/// The attacker `who` is listed in `done`'s banner for `f`, without a key from a counting
/// wrap.
fn listed(done: &Done, f: FolderId, who: MemberId) -> bool {
    library(done)
        .new_devices
        .iter()
        .any(|d| d.folder == f && d.member == who)
}

/// Review P29-4, finding 1, attack A: the admin by code, which a colleague paired with
/// (Trusted), starts an epoch of its own in the colleague's folder – for itself only, and
/// then also wrapped for the colleague. The colleague neither wraps a key for it nor adopts
/// its key; the admin shows in the banner; the confirmed laptop keeps reading.
#[test]
fn an_admin_by_code_gets_no_key_of_a_colleagues_folder_by_an_epoch_of_its_own() {
    let (relay, entry, mut admin, mut laptop) = team();
    let (admin_id, laptop_id) = (admin.id(&entry), laptop.id(&entry));
    let (mut kim, kim_id, kims) = kims_folder(&relay, &entry, &mut admin, &mut laptop);
    let done = kim.share(&entry, Op::Sync);
    assert!(matches!(
        library(&done).trust.of(&admin_id),
        Trust::Paired { .. }
    ));
    assert!(listed(&done, kims, admin_id));

    // Variant 1: an epoch for itself only. Kim's next write renews the key without it.
    admin.job(&entry, Job::Sync);
    let k_x = FolderKey::generate().unwrap();
    let state = admin.state(&entry);
    raw_act(
        &mut admin,
        &entry,
        wrap_for(&state, &k_x, kims, 1, admin_id),
    );
    let done = kim.share(&entry, Op::Sync);
    let shown = library(&done)
        .new_devices
        .iter()
        .find(|d| d.folder == kims && d.member == admin_id)
        .expect("the admin holds the current epoch, but only its own: listed");
    assert!(shown.has_key && !shown.can_confirm);
    put(&mut kim, &entry, kims, "One");
    let state = kim.state(&entry);
    assert_eq!(state.current_epoch(&kims), Some(2));
    assert_eq!(state.epoch_starter(&kims, 2), Some(&kim_id));
    assert!(state.wrapped_key(&kims, 2, &admin_id).is_none(), "no key");
    assert!(state.wrapped_key(&kims, 2, &laptop_id).is_some());
    assert!(!state.counts(&kims, &admin_id));

    // Variant 2: an epoch wrapped for Kim too. Kim does not adopt it and renews again.
    admin.job(&entry, Job::Sync);
    let state = admin.state(&entry);
    raw_act(
        &mut admin,
        &entry,
        wrap_for(&state, &k_x, kims, 3, admin_id),
    );
    let state = admin.state(&entry);
    raw_act(&mut admin, &entry, wrap_for(&state, &k_x, kims, 3, kim_id));
    let done = kim.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Kim").status, SyncStatus::UntrustedKey);
    assert!(listed(&done, kims, admin_id));
    assert!(!kim.keys.contains_key(&(kims, 3)), "its key is refused");
    put(&mut kim, &entry, kims, "Two");
    let state = kim.state(&entry);
    assert_eq!(state.current_epoch(&kims), Some(4));
    assert!(state.wrapped_key(&kims, 4, &admin_id).is_none(), "no key");
    assert!(state.wrapped_key(&kims, 4, &laptop_id).is_some());
    let done = kim.share(&entry, Op::Sync);
    assert!(listed(&done, kims, admin_id));
    // Kim's sync re-wraps nothing for it either.
    assert!(kim.state(&entry).wrapped_key(&kims, 4, &admin_id).is_none());

    // The confirmed laptop reads everything; the admin opens nothing.
    let done = laptop.share(&entry, Op::Sync);
    let names: Vec<String> = opened(&done).into_iter().map(|i| i.0).collect();
    for name in ["Zero", "One", "Two"] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    let done = admin.share(&entry, Op::Sync);
    assert!(!opened(&done)
        .iter()
        .any(|i| ["Zero", "One", "Two"].contains(&i.0.as_str())));
    // Its own write under its epoch is refused (its epoch does not count).
    let done = admin.share(
        &entry,
        Op::Put {
            folder: kims,
            base: None,
            kind: Kind::Snippet,
            name: "Evil".into(),
            body: snippet("Evil", "evil"),
        },
    );
    assert_eq!(notice_error(&done), Some(true), "{done:?}");

    // Only Kim's click lets it in.
    let done = kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: admin_id,
            seen: kim.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert!(kim.state(&entry).counts(&kims, &admin_id));
    let done = admin.share(&entry, Op::Sync);
    assert!(matches!(
        folder(&done, "Kim").status,
        SyncStatus::InSync | SyncStatus::Changes(_)
    ));
    assert!(opened(&done).iter().any(|i| i.0 == "Two"));
}

/// Review P29-4, finding 1, attack B: a revoked device that is still paired gets MANAGE back
/// from the operator (and an Unblock) and starts an epoch of its own, wrapped for the admin
/// too. The admin neither adopts it nor wraps a key for it; it shows in the banner; the
/// confirmed colleague keeps reading; a new Confirm brings it back.
#[test]
fn a_revoked_device_does_not_come_back_by_an_epoch_of_its_own() {
    let (relay, entry, mut admin, mut laptop) = team();
    let (admin_id, laptop_id) = (admin.id(&entry), laptop.id(&entry));
    admin.is(0);
    admin.pair(1, "Laptop");
    admin.pair(2, "Colleague");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);
    let (mut colleague, colleague_id) = colleague_of(&relay, &entry, &mut admin);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    for m in [laptop_id, colleague_id] {
        admin.share(
            &entry,
            Op::Rights {
                folder: ops_folder,
                member: m,
                rights: Some(Rights::READ),
            },
        );
        admin.share(
            &entry,
            Op::Confirm {
                folder: ops_folder,
                member: m,
                seen: admin.seen(&entry),
            },
        );
    }
    let mut ops = Device::join(&relay, &entry);
    assert_eq!(
        ops.job(&entry, Job::Activate(relay.admin_code().into()))
            .error,
        None
    );

    // The admin blocks the laptop; the operator unblocks it and gives it MANAGE.
    admin.job(&entry, Job::Act(Action::Block { member: laptop_id }));
    put(&mut admin, &entry, ops_folder, "One");
    ops.job(&entry, Job::Sync);
    raw_act(&mut ops, &entry, Action::Unblock { member: laptop_id });
    raw_act(
        &mut ops,
        &entry,
        Action::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::MANAGE),
        },
    );
    // The laptop starts an epoch of its own, for itself and for the admin.
    laptop.job(&entry, Job::Sync);
    let k_m = FolderKey::generate().unwrap();
    let state = laptop.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(1));
    raw_act(
        &mut laptop,
        &entry,
        wrap_for(&state, &k_m, ops_folder, 2, laptop_id),
    );
    let state = laptop.state(&entry);
    raw_act(
        &mut laptop,
        &entry,
        wrap_for(&state, &k_m, ops_folder, 2, admin_id),
    );
    let done = admin.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::UntrustedKey);
    assert!(matches!(
        library(&done).trust.of(&laptop_id),
        Trust::Paired { .. }
    ));
    let shown = library(&done)
        .new_devices
        .iter()
        .find(|d| d.folder == ops_folder && d.member == laptop_id)
        .expect("listed");
    assert!(shown.has_key);
    // The admin's write renews the key: for the colleague, not for the laptop.
    let done = put(&mut admin, &entry, ops_folder, "Two");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&ops_folder), Some(3));
    assert_eq!(state.epoch_starter(&ops_folder, 3), Some(&admin_id));
    assert!(
        state.wrapped_key(&ops_folder, 3, &laptop_id).is_none(),
        "no key"
    );
    assert!(state.wrapped_key(&ops_folder, 3, &colleague_id).is_some());
    let shown = library(&done)
        .new_devices
        .iter()
        .find(|d| d.folder == ops_folder && d.member == laptop_id)
        .expect("listed");
    assert!(shown.can_confirm && !shown.has_key);
    // The laptop's objects under its own epoch are refused by the relay.
    let done = laptop.share(
        &entry,
        Op::Put {
            folder: ops_folder,
            base: None,
            kind: Kind::Snippet,
            name: "Evil".into(),
            body: snippet("Evil", "evil"),
        },
    );
    assert_eq!(notice_error(&done), Some(true), "{done:?}");
    let done = colleague.share(&entry, Op::Sync);
    let names: Vec<String> = opened(&done).into_iter().map(|i| i.0).collect();
    assert!(names.iter().any(|n| n == "One") && names.iter().any(|n| n == "Two"));
    assert!(!names.iter().any(|n| n == "Evil"));

    // A new click by the admin brings it back.
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert!(admin.state(&entry).counts(&ops_folder, &laptop_id));
    let done = laptop.share(&entry, Op::Sync);
    assert_ne!(folder(&done, "Ops").status, SyncStatus::UntrustedKey);
}

/// Review P29-4, finding 2: a cached key is used only while its wrapper passes the rule;
/// unpairing the wrapper takes effect without a restart.
#[test]
fn a_cached_key_is_dropped_once_its_wrapper_is_unpaired() {
    let (_relay, entry, mut admin, mut laptop) = team();
    let laptop_id = laptop.id(&entry);
    admin.is(0);
    admin.pair(1, "Laptop");
    laptop.is(1);
    laptop.pair(0, "Desktop");
    laptop.share(&entry, Op::Sync);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops_folder = folder(&done, "Ops").id;
    assert_eq!(
        admin.keys.get(&(ops_folder, 0)).map(|c| c.wrapper),
        Some(admin.id(&entry))
    );
    admin.share(
        &entry,
        Op::Rights {
            folder: ops_folder,
            member: laptop_id,
            rights: Some(Rights::READ),
        },
    );
    admin.share(
        &entry,
        Op::Confirm {
            folder: ops_folder,
            member: laptop_id,
            seen: admin.seen(&entry),
        },
    );
    put(&mut admin, &entry, ops_folder, "Uptime");
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "Ops").status, SyncStatus::Changes(1));
    assert!(laptop.keys.contains_key(&(ops_folder, 0)));
    // Unpaired under Remote access → Devices: the same running process drops the key.
    laptop.anchors.devices.clear();
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder_status(&done, ops_folder), SyncStatus::UntrustedKey);
    assert!(!laptop.keys.contains_key(&(ops_folder, 0)));
}

use super::transport::Connector as _;

/// A relay that holds the log back from one device at `cut` (seq of the next entry, head)
/// until that device's first `Append`, which goes to the real relay (and gets `Stale` there:
/// the log moved). What a malicious relay may do: the device's pin is older than the cut.
struct Holding {
    cut: (u64, patina_link::team::Hash),
    holding: Arc<std::sync::atomic::AtomicBool>,
}

struct HeldLink {
    inner: Box<dyn super::transport::Transport>,
    cut: (u64, patina_link::team::Hash),
    holding: Arc<std::sync::atomic::AtomicBool>,
}

impl super::transport::Connector for Holding {
    fn open(
        &self,
        relay: &Relay,
        access_key: &AccessKey,
    ) -> Result<Box<dyn super::transport::Transport>, crate::remote::paths::client::LinkError> {
        let inner = super::transport::RelayConnector.open(relay, access_key)?;
        Ok(Box::new(HeldLink {
            inner,
            cut: self.cut,
            holding: Arc::clone(&self.holding),
        }))
    }
}

impl super::transport::Transport for HeldLink {
    fn relay_key(&self) -> &patina_link::sign::VerifyingKey {
        self.inner.relay_key()
    }

    fn request(
        &mut self,
        request: &Request,
    ) -> Result<Reply, crate::remote::paths::client::LinkError> {
        use std::sync::atomic::Ordering;
        if matches!(request, Request::Append { .. }) {
            self.holding.store(false, Ordering::SeqCst);
        }
        let reply = self.inner.request(request)?;
        if !self.holding.load(Ordering::SeqCst) {
            return Ok(reply);
        }
        Ok(match reply {
            Reply::Status(mut s) => {
                (s.next_seq, s.head) = self.cut;
                Reply::Status(s)
            }
            Reply::LogPage { entries, .. } => Reply::LogPage {
                entries: entries.into_iter().filter(|e| e.seq < self.cut.0).collect(),
                more: false,
            },
            other => other,
        })
    }
}

/// Lets the relay hold the log back from `device` at its verified state now, until its
/// next `Append`.
fn hold_back(device: &mut Device, entry: &Relay) {
    let state = device.state(entry);
    device.manager.connector = Arc::new(Holding {
        cut: (state.next_seq(), state.head()),
        holding: Arc::new(std::sync::atomic::AtomicBool::new(true)),
    });
}

/// Review P29-5, finding 1: a revoked device whose access the operator gives back does not
/// count again through an honest member's decision made on a log the relay held back. Kim's
/// write renews the key on a state where the laptop still counts; the relay answers its
/// entry `Stale`, the laptop's loss and the Unblock are in the log by then, and Kim signs
/// again on the new head: for itself, not for the laptop. A click whose base is older than
/// a loss does not confirm either; a new click does.
#[test]
fn a_stale_decision_does_not_bring_a_revoked_device_back() {
    let (relay, entry, mut admin, mut laptop) = team();
    let (admin_id, laptop_id) = (admin.id(&entry), laptop.id(&entry));
    let (mut kim, kim_id, kims) = kims_folder(&relay, &entry, &mut admin, &mut laptop);
    // An epoch of the admin's own: Kim holds no usable current key, so its next write
    // renews the key (`must_rekey`) for the members that count, the laptop among them.
    admin.job(&entry, Job::Sync);
    let k_x = FolderKey::generate().unwrap();
    let state = admin.state(&entry);
    raw_act(
        &mut admin,
        &entry,
        wrap_for(&state, &k_x, kims, 1, admin_id),
    );
    kim.share(&entry, Op::Sync);
    assert!(kim.state(&entry).counts(&kims, &laptop_id));

    // The laptop loses access and gets it back (blocked, unblocked by the admin by code);
    // the relay holds both entries back from Kim.
    raw_act(&mut admin, &entry, Action::Block { member: laptop_id });
    raw_act(&mut admin, &entry, Action::Unblock { member: laptop_id });
    hold_back(&mut kim, &entry);
    put(&mut kim, &entry, kims, "One");
    let state = kim.state(&entry);
    assert_eq!(state.current_epoch(&kims), Some(2));
    assert_eq!(state.epoch_starter(&kims, 2), Some(&kim_id));
    assert!(
        state.wrapped_key(&kims, 2, &laptop_id).is_none(),
        "no key for the revoked laptop"
    );
    assert!(!state.counts(&kims, &laptop_id));
    let done = laptop.share(&entry, Op::Sync);
    assert!(!opened(&done).iter().any(|i| i.0 == "One"));

    // A click based on a state before a new loss confirms nothing.
    kim.manager.connector = Arc::new(super::transport::RelayConnector);
    let done = kim.share(&entry, Op::Sync);
    assert!(listed(&done, kims, laptop_id));
    raw_act(&mut admin, &entry, Action::Block { member: laptop_id });
    raw_act(&mut admin, &entry, Action::Unblock { member: laptop_id });
    kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen: kim.seen(&entry),
        },
    );
    let state = kim.state(&entry);
    assert!(state.wrapped_key(&kims, 2, &laptop_id).is_none());
    assert!(!state.counts(&kims, &laptop_id));

    // A new click (on a state that shows the loss) brings it back.
    let done = kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen: kim.seen(&entry),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert!(kim.state(&entry).counts(&kims, &laptop_id));
    let done = laptop.share(&entry, Op::Sync);
    assert!(opened(&done).iter().any(|i| i.0 == "One"));
}

/// Review P29-6, L1: a click carries the log position of the library it was shown on. A
/// management refresh that pulls a loss and an Unblock into the slot after the page was
/// built does not let that click confirm: no key, a plain message, the notice stays. A click
/// on a page that shows the loss works.
#[test]
fn a_click_on_a_page_older_than_a_loss_confirms_nothing() {
    let (relay, entry, mut admin, mut laptop) = team();
    let laptop_id = laptop.id(&entry);
    let (mut kim, _kim_id, kims) = kims_folder(&relay, &entry, &mut admin, &mut laptop);
    // The page shows the laptop with "Confirm device" (it lost access once already).
    raw_act(&mut admin, &entry, Action::Block { member: laptop_id });
    raw_act(&mut admin, &entry, Action::Unblock { member: laptop_id });
    put(&mut kim, &entry, kims, "One");
    let done = kim.share(&entry, Op::Sync);
    let row = library(&done)
        .new_devices
        .iter()
        .find(|d| d.folder == kims && d.member == laptop_id)
        .expect("the laptop is listed");
    assert!(row.can_confirm, "{row:?}");
    let shown = library(&done).seq;
    assert_eq!(shown, kim.seen(&entry));

    // A new loss and Unblock reach Kim's slot through a management refresh only.
    raw_act(&mut admin, &entry, Action::Block { member: laptop_id });
    raw_act(&mut admin, &entry, Action::Unblock { member: laptop_id });
    assert_eq!(kim.job(&entry, Job::Sync).error, None);
    assert!(kim.seen(&entry) > shown);
    let done = kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen: shown,
        },
    );
    assert_eq!(
        done.notice,
        Some(Notice::plain(
            share::ShareError::NotConfirmed.message(),
            true
        )),
        "{done:?}"
    );
    let state = kim.state(&entry);
    let epoch = state.current_epoch(&kims).unwrap();
    assert!(state.wrapped_key(&kims, epoch, &laptop_id).is_none());
    assert!(!state.counts(&kims, &laptop_id));
    assert!(listed(&done, kims, laptop_id), "the notice stays");

    // A click on the page that shows the loss confirms it.
    let seen = library(&done).seq;
    let done = kim.share(
        &entry,
        Op::Confirm {
            folder: kims,
            member: laptop_id,
            seen,
        },
    );
    assert_eq!(
        done.notice,
        Some(Notice::plain(
            crate::i18n::tr("The device was confirmed and got the folder key.").to_owned(),
            false
        )),
        "{done:?}"
    );
    assert!(kim.state(&entry).counts(&kims, &laptop_id));
    assert!(!listed(&done, kims, laptop_id));
    let done = laptop.share(&entry, Op::Sync);
    assert!(opened(&done).iter().any(|i| i.0 == "One"));
}

/// Review P29-5, finding 2: a manager that does not count in a folder (the admin by code,
/// paired with Kim but never confirmed in Kim's folder) makes no subfolder in it, neither
/// through its client nor by a raw entry: the relay refuses it, so there is no key of such a
/// subfolder for anybody to accept and nowhere to put content the admin reads. A member that
/// counts there makes subfolders as before.
#[test]
fn a_manager_that_does_not_count_in_a_folder_makes_no_subfolder_in_it() {
    let (relay, entry, mut admin, mut laptop) = team();
    let admin_id = admin.id(&entry);
    let (mut kim, _kim_id, kims) = kims_folder(&relay, &entry, &mut admin, &mut laptop);
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: Some(kims),
            name: "Inbox".into(),
        },
    );
    assert_eq!(notice_error(&done), Some(true), "{done:?}");
    // The raw entry, with a key the admin made and wraps for Kim.
    let state = admin.state(&entry);
    assert!(!state.counts(&kims, &admin_id));
    let k_s = FolderKey::generate().unwrap();
    let id: FolderId = *patina_relay::codes::random::<16>();
    let action = Action::Folder {
        id,
        parent: Some(kims),
        epoch: 0,
        name_rev: 0,
        name_sealed: crypto::seal_name(&k_s, &id, 0, 0, "Inbox").unwrap(),
        commit: Some(crypto::key_commitment(&k_s, state.relay_fp(), &id, 0)),
    };
    let snap = admin.job(&entry, Job::Act(action.clone()));
    assert!(snap.error.is_some(), "refused by the client");
    // Past the client's own check: the relay runs the same rule.
    let state = admin.state(&entry);
    let proposal = patina_link::team::Proposal::sign_as_actor(
        &admin.access_key(&entry),
        state.relay_fp(),
        state.next_seq(),
        state.head(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        action,
    )
    .unwrap();
    let mut link = super::transport::RelayConnector
        .open(&entry, &admin.access_key(&entry))
        .unwrap();
    let reply = link
        .request(&Request::Append {
            proposal,
            admin_code: None,
        })
        .unwrap();
    assert!(
        matches!(reply, Reply::Error(ReplyError::NotAuthorized)),
        "{reply:?}"
    );
    let done = kim.share(&entry, Op::Sync);
    let state = kim.state(&entry);
    assert!(state.folder(&id).is_none());
    assert_eq!(state.subtree(&kims), vec![kims]);
    assert!(!library(&done)
        .folders
        .iter()
        .any(|f| f.name.as_deref() == Some("Inbox")));

    // Kim counts in its folder: its subfolder is made, and Kim holds its key.
    let done = kim.share(
        &entry,
        Op::CreateFolder {
            parent: Some(kims),
            name: "Inbox".into(),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    let inbox = folder(&done, "Inbox").id;
    assert!(kim.state(&entry).counts(&inbox, &kim.id(&entry)));
    put(&mut kim, &entry, inbox, "Note");
}

/// A relay that records what it says about objects until `frozen` is set, and plays the
/// recorded answers back (`List` and `Get`) once `replay` is set: an older state of the shared objects,
/// as a relay restored from a backup or a malicious one shows it.
#[derive(Default)]
struct Playback {
    recorded: Mutex<Vec<(Request, Reply)>>,
    frozen: std::sync::atomic::AtomicBool,
    replay: std::sync::atomic::AtomicBool,
    /// Lists no object at all (withholds them).
    hide: std::sync::atomic::AtomicBool,
}

struct PlaybackConnector(Arc<Playback>);

struct PlaybackLink {
    inner: Box<dyn super::transport::Transport>,
    play: Arc<Playback>,
}

impl super::transport::Connector for PlaybackConnector {
    fn open(
        &self,
        relay: &Relay,
        access_key: &AccessKey,
    ) -> Result<Box<dyn super::transport::Transport>, crate::remote::paths::client::LinkError> {
        let inner = super::transport::RelayConnector.open(relay, access_key)?;
        Ok(Box::new(PlaybackLink {
            inner,
            play: Arc::clone(&self.0),
        }))
    }
}

impl super::transport::Transport for PlaybackLink {
    fn relay_key(&self) -> &patina_link::sign::VerifyingKey {
        self.inner.relay_key()
    }

    fn request(
        &mut self,
        request: &Request,
    ) -> Result<Reply, crate::remote::paths::client::LinkError> {
        use std::sync::atomic::Ordering;
        let objects = matches!(request, Request::List { .. } | Request::Get { .. });
        if matches!(request, Request::List { .. }) && self.play.hide.load(Ordering::SeqCst) {
            return Ok(Reply::Objects {
                items: Vec::new(),
                more: false,
            });
        }
        if objects && self.play.replay.load(Ordering::SeqCst) {
            let recorded = self.play.recorded.lock().unwrap();
            let same = |a: &Request, b: &Request| a.encode() == b.encode();
            if let Some((_, reply)) = recorded.iter().rev().find(|(r, _)| same(r, request)) {
                return Ok(reply.clone());
            }
        }
        let reply = self.inner.request(request)?;
        if objects && !self.play.frozen.load(Ordering::SeqCst) {
            self.play
                .recorded
                .lock()
                .unwrap()
                .push((request.clone(), reply.clone()));
        }
        Ok(reply)
    }
}

/// Hunt P35-H7: a relay that plays an older version of an object back (restored from a backup,
/// or hostile) never replaces the newer one this device saw.
#[test]
fn an_older_version_of_an_object_never_replaces_a_newer_one_the_device_saw() {
    let (_relay, entry, mut admin, _laptop) = team();
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops = folder(&done, "Ops").id;
    // The relay's answers about version 1 are recorded.
    let play = Arc::new(Playback::default());
    admin.manager.connector = Arc::new(PlaybackConnector(Arc::clone(&play)));
    let done = put(&mut admin, &entry, ops, "run");
    let object = library(&done).items[0].object;
    assert_eq!(seen_versions(&done), [1]);
    play.frozen.store(true, std::sync::atomic::Ordering::SeqCst);
    // Version 2 goes in and is seen.
    let done = admin.share(
        &entry,
        Op::Put {
            folder: ops,
            base: Some((object, 1)),
            kind: Kind::Snippet,
            name: "run".into(),
            body: snippet("run", "newer"),
        },
    );
    assert_eq!(notice_error(&done), Some(false), "{done:?}");
    assert_eq!(seen_versions(&done), [2]);
    assert!(opened(&done)[0].2.contains("newer"));
    // The relay now shows version 1 again: the device keeps version 2.
    play.replay.store(true, std::sync::atomic::Ordering::SeqCst);
    let done = admin.share(&entry, Op::Sync);
    assert_eq!(seen_versions(&done), [2]);
    assert!(opened(&done)[0].2.contains("newer"));
}

/// A relay that withholds an object for a while and then plays an older version of it back
/// cannot bring the old version back either: the device remembers the version it saw last.
/// The version it saw comes back (as when the relay lists it again).
#[test]
fn an_older_version_of_an_object_never_comes_back_after_the_relay_withheld_it() {
    use std::sync::atomic::Ordering;
    let (_relay, entry, mut admin, _laptop) = team();
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
    );
    let ops = folder(&done, "Ops").id;
    let play = Arc::new(Playback::default());
    admin.manager.connector = Arc::new(PlaybackConnector(Arc::clone(&play)));
    let done = put(&mut admin, &entry, ops, "run");
    let object = library(&done).items[0].object;
    play.frozen.store(true, Ordering::SeqCst);
    let done = admin.share(
        &entry,
        Op::Put {
            folder: ops,
            base: Some((object, 1)),
            kind: Kind::Snippet,
            name: "run".into(),
            body: snippet("run", "newer"),
        },
    );
    assert_eq!(seen_versions(&done), [2]);
    // Withheld: the device no longer shows it.
    play.hide.store(true, Ordering::SeqCst);
    assert!(seen_versions(&admin.share(&entry, Op::Sync)).is_empty());
    // Version 1 played back: not taken.
    play.hide.store(false, Ordering::SeqCst);
    play.replay.store(true, Ordering::SeqCst);
    assert!(seen_versions(&admin.share(&entry, Op::Sync)).is_empty());
    // The relay lists version 2 again: it is back.
    play.replay.store(false, Ordering::SeqCst);
    let done = admin.share(&entry, Op::Sync);
    assert_eq!(seen_versions(&done), [2]);
    assert!(opened(&done)[0].2.contains("newer"));
}

fn seen_versions(done: &Done) -> Vec<u64> {
    opened(done).into_iter().map(|(_, v, _)| v).collect()
}
