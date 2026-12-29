// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the relay library (sharing) against the real relay on loopback (in-process, the
//! `patina-relay` server of the dev-dependencies) with the real cryptography: folders, rights,
//! folder keys, objects, conflicts, rekey after a removal, the encrypted cache, Admins made
//! by an admin code. Keyring in memory, cache in a temporary folder, no other network.

use std::sync::{Arc, Mutex};

use patina_link::team::crypto::{Envelope, Kind, Plaintext};
use patina_link::team::wire::{Membership, Reply, ReplyError, Request};
use patina_link::team::{Action, FolderId, MemberId, Rights, TeamError};
use patina_link::AccessKey;
use zeroize::Zeroizing;

use super::app::{Job, Manager};
use super::share::{self, Body, Content, Done, FolderView, Keys, Op, SyncStatus, Work};
use super::share_page::{self, FormKind};
use super::trust::Anchors;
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
    anchors: Arc<Anchors>,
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
            anchors: Arc::new(Anchors::default()),
        }
    }

    fn job(&mut self, entry: &Relay, job: Job) -> Snapshot {
        let store: Arc<dyn AccessStore> = self.store.clone();
        let work = self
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
            anchors: Arc::clone(&self.anchors),
            out: Arc::clone(&out),
        };
        self.job(entry, Job::Share(work));
        let done = out.lock().unwrap().take().expect("a result");
        self.keys = done.keys.clone();
        done
    }

    fn id(&self, entry: &Relay) -> MemberId {
        MemberId(self.access_key(entry).verifier())
    }

    fn access_key(&self, entry: &Relay) -> AccessKey {
        let credentials = self.store.get(&entry.fingerprint, false).unwrap().unwrap();
        AccessKey::from_code(&credentials.access_key).unwrap()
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

    // Folders: TOOC with SOD, NOC and SOC; names sealed, keys wrapped.
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "TOOC".into(),
        },
    );
    assert_eq!(done.notice.as_ref().map(|n| n.1), Some(false), "{done:?}");
    let tooc = folder(&done, "TOOC").id;
    let mut sod: FolderId = [0; 16];
    for name in ["SOD", "NOC", "SOC"] {
        let done = admin.share(
            &entry,
            Op::CreateFolder {
                parent: Some(tooc),
                name: name.into(),
            },
        );
        let f = folder(&done, name);
        assert_eq!((f.parent, f.depth), (Some(tooc), 1));
        if name == "SOD" {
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

    // WRITE on TOOC: inherited by SOD, keys handed over for the whole subtree.
    let done = admin.share(
        &entry,
        Op::Rights {
            folder: tooc,
            member: laptop_id,
            rights: Some(Rights::WRITE),
        },
    );
    assert_eq!(done.notice.as_ref().map(|n| n.1), Some(false), "{done:?}");
    let state = admin.state(&entry);
    assert!(state.wrapped_key(&tooc, 0, &laptop_id).is_some());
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
    assert_eq!(done.notice.as_ref().map(|n| n.1), Some(false), "{done:?}");
    let done = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&done, "SOD").status, SyncStatus::Changes(1));
    let items = opened(&done);
    assert_eq!(items.len(), 1, "{done:?}");
    assert_eq!((items[0].0.as_str(), items[0].1), ("Disk check", 1));
    assert!(items[0].2.contains(secret));
    let object = done.library.as_ref().unwrap().items[0].object;
    let again = laptop.share(&entry, Op::Sync);
    assert_eq!(folder(&again, "SOD").status, SyncStatus::InSync);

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
        .0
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
            for plain in [secret, "df -hT", "Disk check", "TOOC", "SOD"] {
                assert!(!contains(bytes, plain), "{plain} in {path:?}");
            }
        }
    }

    // Removed: the laptop keeps nothing new; the next write rekeys without it.
    let snap = admin.job(&entry, Job::Act(Action::Remove { member: laptop_id }));
    assert_eq!(snap.error, None);
    assert!(admin.state(&entry).needs_rekey(&sod));
    let old_key = admin.keys.get(&(sod, 0)).cloned().unwrap();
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
    assert_eq!(done.notice.as_ref().map(|n| n.1), Some(false), "{done:?}");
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

#[test]
fn an_admin_made_by_code_gets_no_folder_key_without_an_explicit_click() {
    let relay = start("tls");
    let entry = relay.entry("home", Mode::Tls);
    let mut admin = Device::join(&relay, &entry);
    admin.job(&entry, Job::Activate(relay.admin_code().into()));
    let done = admin.share(
        &entry,
        Op::CreateFolder {
            parent: None,
            name: "TOOC".into(),
        },
    );
    let tooc = folder(&done, "TOOC").id;
    // Whoever holds a new admin code (possibly the operator) becomes Admin.
    let mut ops = Device::join(&relay, &entry);
    let snap = ops.job(&entry, Job::Activate(relay.admin_code().into()));
    assert_eq!(snap.error, None);
    let ops_id = ops.id(&entry);
    // Syncs and folder changes of the key holder hand it no key.
    admin.share(&entry, Op::Sync);
    admin.share(
        &entry,
        Op::CreateFolder {
            parent: Some(tooc),
            name: "SOD".into(),
        },
    );
    let state = admin.state(&entry);
    assert!(state.member(&ops_id).unwrap().admin_by_code.is_some());
    assert!(state.storage_key_of(&ops_id).is_some());
    assert!(state.wrapped_key(&tooc, 0, &ops_id).is_none());
    let done = ops.share(&entry, Op::Sync);
    let f = &done.library.as_ref().unwrap().folders[0];
    assert_eq!(
        (f.name.clone(), f.status),
        (None, SyncStatus::WaitingForKey)
    );
    assert!(
        share_page::offered(f) == vec![FormKind::Rights],
        "no sharing without the key"
    );
    // The page offers the explicit click, with the warning.
    let rows = share::rights_rows(&state, &admin.id(&entry), &tooc);
    assert!(rows
        .iter()
        .any(|r| r.member == ops_id && r.by_code_without_key));
    // The click.
    let done = admin.share(
        &entry,
        Op::Confirm {
            folder: tooc,
            member: ops_id,
        },
    );
    assert_eq!(done.notice.as_ref().map(|n| n.1), Some(false), "{done:?}");
    let state = admin.state(&entry);
    assert!(state.wrapped_key(&tooc, 0, &ops_id).is_some());
    let done = ops.share(&entry, Op::Sync);
    assert!(folder(&done, "TOOC").status == SyncStatus::InSync);
    assert!(folder(&done, "SOD").name.is_some());

    // A rekey (a reader removed) does not hand the new key to the Admin by code either.
    let mut laptop = Device::join(&relay, &entry);
    laptop.job(&entry, Job::Sync);
    let laptop_id = laptop.id(&entry);
    admin.job(
        &entry,
        Job::Act(Action::Approve {
            member: laptop_id,
            name: "Laptop".into(),
        }),
    );
    laptop.job(&entry, Job::Sync);
    admin.share(
        &entry,
        Op::Rights {
            folder: tooc,
            member: laptop_id,
            rights: Some(Rights::READ),
        },
    );
    assert!(admin
        .state(&entry)
        .wrapped_key(&tooc, 0, &laptop_id)
        .is_some());
    admin.job(&entry, Job::Act(Action::Remove { member: laptop_id }));
    let done = admin.share(
        &entry,
        Op::Put {
            folder: tooc,
            base: None,
            kind: Kind::Snippet,
            name: "Uptime".into(),
            body: snippet("Uptime", "uptime"),
        },
    );
    assert_eq!(done.notice.as_ref().map(|n| n.1), Some(false), "{done:?}");
    let state = admin.state(&entry);
    assert_eq!(state.current_epoch(&tooc), Some(1));
    assert!(state.wrapped_key(&tooc, 1, &admin.id(&entry)).is_some());
    assert!(state.wrapped_key(&tooc, 1, &ops_id).is_none());
    assert!(state.wrapped_key(&tooc, 1, &laptop_id).is_none());
}

fn view(rights: Rights, status: SyncStatus) -> FolderView {
    FolderView {
        id: [1; 16],
        parent: None,
        depth: 0,
        name: Some("TOOC".into()),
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
        notice: Some(("Shared “Disk”.".into(), false)),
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
            notice: Some(("Shared “Secret-Snippet”.".into(), false)),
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
    for name in ["TOOC", "Secret-Snippet", "Laptop-of-Jo"] {
        assert!(plain.contains(name), "{name}: {plain}");
    }
    let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    let presenting = shown();
    let notice = share_page::hide_quoted("Shared “Secret-Snippet”.");
    crate::present_view::set(None);
    for name in ["TOOC", "Secret-Snippet", "Laptop-of-Jo"] {
        assert!(!presenting.contains(name), "{name}: {presenting}");
    }
    assert_eq!(notice, "Shared “…”.");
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
            name: "TOOC".into(),
        },
    );
    let tooc = folder(&done, "TOOC").id;
    // Nobody but this device reads TOOC: no banner, and the first steps for the admin.
    let lib = done.library.clone().unwrap();
    assert!(lib.new_devices.is_empty(), "{:?}", lib.new_devices);
    assert!(lib.pair_hint);
    // The laptop (approved, not paired with this device) gets READ.
    admin.share(
        &entry,
        Op::Rights {
            folder: tooc,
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
    assert_eq!(new, vec![(tooc, laptop_id)]);
    let device = &lib.new_devices[0];
    assert_eq!(device.trust, super::trust::Trust::Unconfirmed);
    assert!(!device.can_confirm, "never for a device nobody confirmed");
    assert!(
        admin
            .state(&entry)
            .wrapped_key(&tooc, 0, &laptop_id)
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
