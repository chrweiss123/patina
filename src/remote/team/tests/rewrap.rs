// SPDX-License-Identifier: GPL-3.0-or-later
//! A wrap is made on the state it goes in on (P29 bug hunt A, L3): when the recipient
//! publishes a new storage key between the decision and the append, the relay answers `Stale`
//! and the folder key goes to the new storage key – never to the replaced one (which may have
//! been replaced because it leaked).

use std::cell::Cell;
use std::sync::{Arc, Mutex};

use patina_link::kem::KemSecretKey;
use patina_link::team::{crypto, FolderId, Rights, STORAGE_KEY_INTERVAL};
use patina_link::DeviceIdentity;

use super::super::share::{self, Done, Keys, Op, Work};
use super::super::trust::{Anchor, Anchors};
use super::*;

/// The relay keeps no objects here: `List` gets an empty answer.
fn no_objects(mut then: Hook) -> Hook {
    Box::new(move |relay, request| match request {
        Request::List { .. } => Some(Reply::Objects {
            items: Vec::new(),
            more: false,
        }),
        _ => then(relay, request),
    })
}

fn share_op(
    device: &mut Device,
    relay: &Rc<RefCell<FakeRelay>>,
    anchors: &Anchors,
    keys: &Keys,
    op: Op,
    hook: Hook,
) -> Done {
    let out = Arc::new(Mutex::new(None));
    let work = Work {
        op,
        keys: keys.clone(),
        anchors: Arc::new(anchors.clone()),
        out: Arc::clone(&out),
    };
    device
        .with(relay, None, no_objects(hook), |s, l, c| {
            share::run(s, l, c, work)
        })
        .0
        .unwrap();
    let done = out.lock().unwrap().take();
    done.expect("a result")
}

fn anchor(name: &str, id: &DeviceIdentity) -> Anchor {
    Anchor {
        name: name.into(),
        fingerprint: id.fingerprint(),
        key: id.public().device.signing_key.clone(),
    }
}

/// Appends `action` of `key` with an entry time of its own choosing (the in-memory relay
/// checks no clock): a storage key replacement a day later.
fn act_at(relay: &mut FakeRelay, key: &AccessKey, time: u64, action: Action) {
    let p = Proposal::sign_as_actor(
        key,
        relay.state.relay_fp(),
        relay.state.next_seq(),
        relay.state.head(),
        time,
        action,
    )
    .unwrap();
    let e = relay
        .state
        .accept(p, &relay.identity, ApplyContext::default())
        .unwrap();
    relay.log.push(e);
}

#[test]
fn a_wrap_goes_to_the_storage_key_of_the_state_it_is_appended_on() {
    let (relay, mut admin) = activated();
    admin
        .act(
            &relay,
            Action::SetSettings {
                settings: Settings {
                    default_features: Features::SHARE_STORAGE,
                    ..Settings::default()
                },
            },
        )
        .unwrap();
    // A colleague's device joins and publishes its storage key.
    let mut kim = Device::new();
    wait(&relay, &kim, "Kim");
    admin
        .act(
            &relay,
            Action::Approve {
                member: kim.id(),
                name: "Kim".into(),
            },
        )
        .unwrap();
    kim.sync(&relay).unwrap();
    let kim_id = kim.id();
    // Both devices paired with each other; each publishes its binding.
    let admin_dev = Arc::new(DeviceIdentity::generate(1_800_000_000).unwrap());
    let kim_dev = Arc::new(DeviceIdentity::generate(1_800_000_000).unwrap());
    let admin_anchors = Anchors {
        own: Some(Arc::clone(&admin_dev)),
        devices: vec![anchor("Kim", &kim_dev)],
    };
    let kim_anchors = Anchors {
        own: Some(Arc::clone(&kim_dev)),
        devices: vec![anchor("Admin", &admin_dev)],
    };
    share_op(
        &mut kim,
        &relay,
        &kim_anchors,
        &Keys::new(),
        Op::Sync,
        none(),
    );
    let done = share_op(
        &mut admin,
        &relay,
        &admin_anchors,
        &Keys::new(),
        Op::CreateFolder {
            parent: None,
            name: "Ops".into(),
        },
        none(),
    );
    let folder: FolderId = done.library.as_ref().unwrap().folders[0].id;
    let keys = done.keys;
    let done = share_op(
        &mut admin,
        &relay,
        &admin_anchors,
        &keys,
        Op::Rights {
            folder,
            member: kim_id,
            rights: Some(Rights::READ),
        },
        none(),
    );
    let keys = done.keys;
    let old_storage = relay
        .borrow()
        .state
        .storage_key_of(&kim_id)
        .unwrap()
        .clone();

    // "Confirm device": right before the wrap for Kim reaches the relay, Kim's device
    // publishes a new storage key (a day later) and its binding to it.
    let new_secret = KemSecretKey::from_seed(&[5; 32]);
    let new_public = new_secret.public_key();
    let kim_key = kim.key.clone();
    let replaced = Rc::new(Cell::new(0u32));
    let wraps = Rc::new(Cell::new(0u32));
    let hook: Hook = {
        let (replaced, wraps, new_public) = (Rc::clone(&replaced), Rc::clone(&wraps), new_public);
        Box::new(move |relay, request| {
            let Request::Append { proposal, .. } = request else {
                return None;
            };
            let Action::FolderKey { recipient, .. } = &proposal.action else {
                return None;
            };
            if *recipient != kim_id {
                return None;
            }
            wraps.set(wraps.get() + 1);
            if replaced.get() == 0 {
                replaced.set(1);
                let later = now() + STORAGE_KEY_INTERVAL + 1;
                act_at(
                    relay,
                    &kim_key,
                    later,
                    Action::StorageKey {
                        kem_public: new_public.clone(),
                    },
                );
                let fp = *relay.state.relay_fp();
                let sig =
                    patina_link::team::trust::sign_binding(&kim_dev, &fp, &kim_id, &new_public)
                        .unwrap();
                act_at(relay, &kim_key, later, Action::Bind { sig });
            }
            // The relay itself answers (`Stale` for the entry signed on the old head).
            None
        })
    };
    let seen = admin.slot.ledger.as_ref().unwrap().state().next_seq();
    let done = share_op(
        &mut admin,
        &relay,
        &admin_anchors,
        &keys,
        Op::Confirm {
            folder,
            member: kim_id,
            seen,
        },
        hook,
    );
    assert_eq!(replaced.get(), 1, "{:?}", done.notice);
    assert_eq!(
        wraps.get(),
        2,
        "signed again after Stale: {:?}",
        done.notice
    );

    // The key in the log is for Kim's new storage key, and it is the folder's real key.
    let r = relay.borrow();
    let state = &r.state;
    assert_ne!(state.storage_key_of(&kim_id), Some(&old_storage));
    let wrapped = state
        .wrapped_key(&folder, 0, &kim_id)
        .expect("a wrap for Kim");
    let key =
        crypto::unwrap_folder_key(wrapped, &new_secret, state.relay_fp(), &folder, 0, &kim_id)
            .expect("made for the new storage key");
    assert!(crypto::key_matches(
        &key,
        state.key_commit(&folder, 0).unwrap(),
        state.relay_fp(),
        &folder,
        0
    ));
    assert_eq!(
        state.counted_wrapper(&folder, 0, &kim_id),
        Some(&admin.id())
    );
}
