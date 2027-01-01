//! The team (management and shared storage) end to end: a real relay on 127.0.0.1 with a
//! throwaway state folder and several devices (access keys) that use `patina_link::team`
//! directly, as Patina does.

use patina_link::kem::KemSecretKey;
use patina_link::relay::{RelayError, RelayFrame};
use patina_link::sign::VerifyingKey;
use patina_link::team::crypto::{
    key_commitment, open_name, seal_name, unwrap_folder_key, wrap_folder_key, Envelope, FolderKey,
    Kind, Plaintext,
};
use patina_link::team::wire::{InviteCode, Membership, Reply, ReplyError, Request, StatusReply};
use patina_link::team::{
    relay_fingerprint, verify_chain, Action, AdminCode, Entry, Features, FolderId, Hash, MemberId,
    ObjectId, Proposal, Rights, Role, Settings, State, TeamError,
};
use patina_link::{AccessKey, AddressKey};
use patina_relay::client::{Client, Error, Mode, Options};
use patina_relay::codes;
use patina_relay::config::Config;
use patina_relay::identity::{Identity, IDENTITY_FILE};
use patina_relay::server::{self, Relay};
use patina_relay::store::Store;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct TestRelay {
    runtime: Option<tokio::runtime::Runtime>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    port: u16,
    dir: PathBuf,
    logs: Arc<Mutex<Vec<String>>>,
    fingerprint: String,
    public: VerifyingKey,
    fp: Hash,
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(2));
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(rest: &str) -> TestRelay {
    let dir = std::env::temp_dir().join(format!(
        "patina-relay-team-{}-{}",
        std::process::id(),
        codes::hex(codes::random::<6>().as_ref())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!(
        "state_dir = \"state\"\n[listen]\naddress = \"127.0.0.1:0\"\nmode = \"tls\"\n{rest}"
    );
    std::fs::write(dir.join("relay.toml"), &text).unwrap();
    let config = Config::load(&dir.join("relay.toml")).unwrap();
    let store = Store::open(&config.state_dir).unwrap();
    let identity = Identity::generate().unwrap();
    std::fs::write(config.state_dir.join(IDENTITY_FILE), &*identity.to_file()).unwrap();
    let fingerprint = identity.fingerprint();
    let public = identity.key().verifying_key();
    let logs = Arc::new(Mutex::new(Vec::new()));
    let (runtime, stop, port) = serve(config, identity, store, &logs);
    TestRelay {
        runtime: Some(runtime),
        stop: Some(stop),
        port,
        dir,
        logs,
        fingerprint,
        fp: relay_fingerprint(&public),
        public,
    }
}

/// Runs a relay on a free port of 127.0.0.1 until the sender fires.
fn serve(
    config: Config,
    identity: Identity,
    store: Store,
    logs: &Arc<Mutex<Vec<String>>>,
) -> (
    tokio::runtime::Runtime,
    tokio::sync::oneshot::Sender<()>,
    u16,
) {
    let sink = Arc::clone(logs);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let port = runtime.block_on(async {
        let listener = server::bind(&config.listen).unwrap();
        let port = listener.local_addr().unwrap().port();
        let relay = Arc::new(
            Relay::new(
                config,
                identity,
                store,
                Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_string())),
            )
            .unwrap(),
        );
        tokio::spawn(relay.serve(listener, async {
            let _ = stopped.await;
        }));
        port
    });
    (runtime, stop, port)
}

struct Dev {
    client: Client,
    key: AccessKey,
    storage: Option<KemSecretKey>,
}

impl Dev {
    fn id(&self) -> MemberId {
        MemberId(self.key.verifier())
    }
}

fn now() -> u64 {
    patina_relay::store::now()
}

impl TestRelay {
    fn options(&self) -> Options {
        Options {
            host: "localhost".into(),
            port: self.port,
            mode: Mode::Tls,
            fingerprint: self.fingerprint.clone(),
            timeout: Duration::from_secs(10),
        }
    }

    fn state_dir(&self) -> PathBuf {
        self.dir.join("state")
    }

    fn store(&self) -> Store {
        Store::open(&self.state_dir()).unwrap()
    }

    /// A device that redeemed a fresh invitation.
    fn join(&self) -> Dev {
        let code = self.store().invite("dev", 3600, 1).unwrap();
        let mut client = Client::connect(&self.options()).unwrap();
        let key = client.redeem(&code).unwrap();
        Dev {
            client,
            key,
            storage: None,
        }
    }

    /// The device connects again with its access key.
    fn reconnect(&self, dev: &mut Dev) -> Result<(), Error> {
        let mut client = Client::connect(&self.options())?;
        client.auth(&dev.key)?;
        dev.client = client;
        Ok(())
    }

    /// Stops the relay (`restart` starts it again).
    fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(2));
        }
    }

    /// Stops the relay and starts it again on the same state folder (on a new port).
    fn restart(&mut self) {
        self.stop();
        let config = Config::load(&self.dir.join("relay.toml")).unwrap();
        let bytes = std::fs::read(self.state_dir().join(IDENTITY_FILE)).unwrap();
        let identity = Identity::from_file(&bytes).unwrap();
        let (runtime, stop, port) = serve(config, identity, self.store(), &self.logs);
        self.runtime = Some(runtime);
        self.stop = Some(stop);
        self.port = port;
    }

    fn admin_code(&self) -> AdminCode {
        AdminCode::parse(&self.store().new_admin_code().unwrap()).unwrap()
    }

    /// Signs `action` on the current head and appends it.
    fn propose(&self, dev: &mut Dev, action: Action, code: Option<AdminCode>) -> Reply {
        let s = status(dev);
        let p =
            Proposal::sign_as_actor(&dev.key, &self.fp, s.next_seq, s.head, now(), action).unwrap();
        ask(
            dev,
            &Request::Append {
                proposal: p,
                admin_code: code,
            },
        )
    }

    fn ok(&self, dev: &mut Dev, action: Action) {
        let reply = self.propose(dev, action.clone(), None);
        assert!(
            matches!(reply, Reply::Appended { .. }),
            "{action:?}: {reply:?}"
        );
    }

    fn refused(&self, dev: &mut Dev, action: Action) -> ReplyError {
        match self.propose(dev, action.clone(), None) {
            Reply::Error(e) => e,
            other => panic!("{action:?} was accepted: {other:?}"),
        }
    }

    /// The team as a client sees it: the whole log, verified.
    fn state(&self, dev: &mut Dev) -> State {
        let mut entries: Vec<Entry> = Vec::new();
        loop {
            match ask(
                dev,
                &Request::GetLog {
                    from_seq: entries.len() as u64,
                    max_bytes: 64 * 1024,
                },
            ) {
                Reply::LogPage {
                    entries: page,
                    more,
                } => {
                    entries.extend(page);
                    if !more {
                        break;
                    }
                }
                other => panic!("{other:?}"),
            }
        }
        verify_chain(&self.public, &entries).unwrap()
    }

    /// A relay with a team: the first device made it with the admin code.
    fn activated(&self, default_features: Features) -> Dev {
        let mut admin = self.join();
        let code = self.admin_code();
        let settings = Settings {
            default_features,
            ..Settings::default()
        };
        let reply = self.propose(&mut admin, Action::Genesis { settings }, Some(code));
        assert!(matches!(reply, Reply::Appended { seq: 0, .. }), "{reply:?}");
        admin
    }

    /// A device that joins and is approved by `admin`.
    fn member(&self, admin: &mut Dev) -> Dev {
        let mut dev = self.join();
        let id = dev.id();
        self.ok(
            admin,
            Action::Approve {
                member: id,
                name: "phone".into(),
            },
        );
        assert_eq!(status(&mut dev).membership, Membership::Active);
        dev
    }

    /// Publishes a fresh storage key for the device.
    fn storage_key(&self, dev: &mut Dev) {
        let secret = KemSecretKey::generate().unwrap();
        self.ok(
            dev,
            Action::StorageKey {
                kem_public: secret.public_key(),
            },
        );
        dev.storage = Some(secret);
    }

    /// Hands the folder key of `epoch` to `to` (wrapped for its storage key).
    fn give_key(&self, by: &mut Dev, folder: FolderId, epoch: u32, key: &FolderKey, to: MemberId) {
        let state = self.state(by);
        let wrapped = wrap_folder_key(
            key,
            state.storage_key_of(&to).unwrap(),
            &self.fp,
            &folder,
            epoch,
            &to,
        )
        .unwrap();
        // The entry that starts an epoch commits to its key.
        let commit = (epoch > state.current_epoch(&folder).unwrap_or(0))
            .then(|| key_commitment(key, &self.fp, &folder, epoch));
        self.ok(
            by,
            Action::FolderKey {
                folder,
                epoch,
                recipient: to,
                wrapped,
                commit,
            },
        );
    }

    /// A new root folder (by an Admin) with its key handed to the admin itself.
    fn folder(&self, admin: &mut Dev, id: FolderId, name: &str) -> FolderKey {
        let key = FolderKey::generate().unwrap();
        self.ok(
            admin,
            Action::Folder {
                id,
                parent: None,
                epoch: 0,
                name_rev: 0,
                name_sealed: seal_name(&key, &id, 0, 0, name).unwrap(),
                commit: Some(key_commitment(&key, &self.fp, &id, 0)),
            },
        );
        let me = admin.id();
        self.give_key(admin, id, 0, &key, me);
        key
    }

    #[allow(clippy::too_many_arguments, reason = "every field of the envelope")]
    fn seal(
        &self,
        dev: &Dev,
        key: &FolderKey,
        folder: FolderId,
        object: ObjectId,
        version: u64,
        epoch: u32,
        body: &[u8],
    ) -> Envelope {
        let plain = Plaintext {
            kind: Kind::Snippet,
            name: "deploy".into(),
            body: body.to_vec().into(),
        };
        Envelope::seal(
            &dev.key, key, &self.fp, folder, object, version, epoch, &plain,
        )
        .unwrap()
    }

    fn logs(&self) -> String {
        self.logs.lock().unwrap().join("\n")
    }
}

fn ask(dev: &mut Dev, req: &Request) -> Reply {
    let body = dev.client.team_request(7, &req.encode()).unwrap();
    Reply::decode(&body).unwrap()
}

fn status(dev: &mut Dev) -> StatusReply {
    match ask(dev, &Request::Status) {
        Reply::Status(s) => s,
        other => panic!("{other:?}"),
    }
}

fn put(dev: &mut Dev, envelope: Envelope, base_version: u64) -> Reply {
    ask(
        dev,
        &Request::Put {
            envelope,
            base_version,
        },
    )
}

fn err(reply: Reply) -> ReplyError {
    match reply {
        Reply::Error(e) => e,
        other => panic!("expected an error: {other:?}"),
    }
}

fn register(dev: &mut Dev) -> Result<(), Error> {
    let key = AddressKey::generate().unwrap();
    dev.client.register(&key, &key).map(|_| ())
}

/// A connection waiting out the brake after a failed team request is still ended at once
/// when its access key is revoked (the brake may last minutes).
#[test]
fn a_revoked_key_ends_its_connection_also_while_it_is_braked() {
    let relay = start("[limits]\nbrake_base_secs = 120\nbrake_max_secs = 120\n");
    let mut dev = relay.join();
    let wrong = AdminCode::generate().unwrap();
    let genesis = Action::Genesis {
        settings: Settings::default(),
    };
    let s = status(&mut dev);
    let p =
        Proposal::sign_as_actor(&dev.key, &relay.fp, s.next_seq, s.head, now(), genesis).unwrap();
    let request = Request::Append {
        proposal: p,
        admin_code: Some(wrong),
    };
    // The client gives up after its own timeout; the relay's session sleeps in the brake.
    let asking = std::thread::spawn(move || {
        let _ = dev.client.team_request(7, &request.encode());
    });
    let end = Instant::now() + Duration::from_secs(20);
    while !relay.logs().contains("team request failed") {
        assert!(Instant::now() < end, "no failed team request");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(relay.store().revoke("dev").unwrap());
    let revoked = Instant::now();
    while !relay.logs().contains("session key=") {
        assert!(
            revoked.elapsed() < Duration::from_secs(30),
            "the braked connection outlived the revocation"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    asking.join().unwrap();
}

#[test]
fn activation_with_the_admin_code_and_the_approval_queue() {
    let relay = start("[limits]\nbrake_base_secs = 1\nbrake_max_secs = 1\n");
    let mut a = relay.join();
    let mut b = relay.join();
    // Before genesis everything works as before; the team is not there yet.
    register(&mut b).unwrap();
    let s = status(&mut a);
    assert!(!s.team && s.membership == Membership::None && s.next_seq == 0);
    assert_eq!(err(ask(&mut a, &Request::Pending)), ReplyError::NoTeam);

    // Genesis needs the admin code: without one, with a wrong one (braked), then the right one.
    let genesis = || Action::Genesis {
        settings: Settings::default(),
    };
    assert_eq!(
        err(relay.propose(&mut a, genesis(), None)),
        ReplyError::Rejected(TeamError::NeedsCode)
    );
    let wrong = AdminCode::generate().unwrap();
    let started = Instant::now();
    assert_eq!(
        err(relay.propose(&mut a, genesis(), Some(wrong))),
        ReplyError::BadCode
    );
    assert!(started.elapsed() >= Duration::from_millis(500), "braked");
    assert!(relay.logs().contains("team request failed"));
    // The address stays braked for new connections a little longer.
    std::thread::sleep(Duration::from_millis(2100));
    let code = relay.admin_code();
    let reply = relay.propose(&mut a, genesis(), Some(code.clone()));
    assert!(matches!(reply, Reply::Appended { seq: 0, .. }), "{reply:?}");
    assert!(!relay.store().admin_code_open().unwrap(), "used up");
    let s = status(&mut a);
    assert!(s.team && s.membership == Membership::Active && s.role == Some(Role::Admin));
    // A second genesis is refused.
    assert_eq!(
        err(relay.propose(&mut a, genesis(), Some(code))),
        ReplyError::Rejected(TeamError::Genesis)
    );

    // b existed before the team: it waits now. Its open connection cannot register any more,
    // and on its next connection it is in the queue.
    assert!(matches!(
        register(&mut b),
        Err(Error::Refused(RelayError::Pending))
    ));
    relay.reconnect(&mut b).unwrap();
    assert_eq!(status(&mut b).membership, Membership::Pending);
    assert!(matches!(
        register(&mut b),
        Err(Error::Refused(RelayError::Pending))
    ));
    // Status and the log are readable while waiting; nothing else.
    relay.state(&mut b);
    for req in [
        Request::Pending,
        Request::List {
            folder: [1; 16],
            after: None,
        },
        Request::Get {
            folder: [1; 16],
            object: [1; 16],
        },
    ] {
        assert_eq!(err(ask(&mut b, &req)), ReplyError::Pending, "{req:?}");
    }
    let bid = b.id();
    assert_eq!(
        err(relay.propose(
            &mut b,
            Action::Approve {
                member: bid,
                name: "me".into()
            },
            None
        )),
        ReplyError::Pending
    );
    // A send of a pending key is refused as well.
    let (from, to) = (
        AddressKey::generate().unwrap(),
        AddressKey::generate().unwrap(),
    );
    let (from, to) = (from.address(), to.address());
    b.client
        .send_frame(&RelayFrame::Send {
            from,
            to,
            payload: b"x".to_vec(),
        })
        .unwrap();
    assert!(matches!(
        b.client.recv(),
        Err(Error::Refused(RelayError::Pending))
    ));

    // A freshly invited device waits too; the admin sees both in the queue.
    let mut c = relay.join();
    assert_eq!(status(&mut c).membership, Membership::Pending);
    assert_eq!(status(&mut a).pending, 2);
    let Reply::PendingList(queue) = ask(&mut a, &Request::Pending) else {
        panic!()
    };
    let ids: Vec<MemberId> = queue.iter().map(|p| p.member).collect();
    assert_eq!(ids, vec![b.id(), c.id()]);
    // A key the relay does not know cannot be approved.
    assert_eq!(
        relay.refused(
            &mut a,
            Action::Approve {
                member: MemberId([9; 32]),
                name: "ghost".into()
            }
        ),
        ReplyError::Rejected(TeamError::UnknownMember)
    );

    // Approved: Active, but without REMOTE/SHARE_SESSION it still cannot register.
    relay.ok(
        &mut a,
        Action::Approve {
            member: bid,
            name: "laptop".into(),
        },
    );
    assert_eq!(status(&mut b).membership, Membership::Active);
    assert_eq!(status(&mut a).pending, 1);
    assert!(matches!(
        register(&mut b),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
    relay.ok(
        &mut a,
        Action::SetFeatures {
            member: None,
            features: Some(Features::REMOTE),
        },
    );
    register(&mut b).unwrap();

    // An approver approves (and a plain member cannot see the queue).
    assert_eq!(
        err(ask(&mut b, &Request::Pending)),
        ReplyError::NotAuthorized
    );
    relay.ok(
        &mut a,
        Action::SetRole {
            member: bid,
            role: Role::Approver,
        },
    );
    let cid = c.id();
    relay.ok(
        &mut b,
        Action::Approve {
            member: cid,
            name: "desk".into(),
        },
    );
    assert_eq!(status(&mut c).membership, Membership::Active);
    assert!(relay.store().read().unwrap().admin_code.is_none());
}

#[test]
fn a_new_admin_code_works_once() {
    let relay = start("");
    let mut a = relay.activated(Features::NONE);
    let mut c = relay.join();
    let mut d = relay.join();
    let code = relay.admin_code();
    // Approve with a code is not a code action.
    let cid = c.id();
    assert_eq!(
        err(relay.propose(
            &mut a,
            Action::Approve {
                member: cid,
                name: "x".into()
            },
            Some(code.clone())
        )),
        ReplyError::Malformed
    );
    let reply = relay.propose(&mut c, Action::AdminByCode, Some(code.clone()));
    assert!(matches!(reply, Reply::Appended { .. }), "{reply:?}");
    assert_eq!(status(&mut c).role, Some(Role::Admin));
    // The same code again: used up, counted in the brake.
    let before = relay.logs().matches("team request failed").count();
    assert_eq!(
        err(relay.propose(&mut d, Action::AdminByCode, Some(code))),
        ReplyError::BadCode
    );
    assert_eq!(
        relay.logs().matches("team request failed").count(),
        before + 1
    );
    assert_eq!(status(&mut d).membership, Membership::Pending);
    // The log shows how c became Admin.
    let state = relay.state(&mut a);
    assert!(state.member(&c.id()).unwrap().admin_by_code.is_some());
}

#[test]
fn blocked_and_removed_devices_stay_outside() {
    let relay = start("");
    let mut a = relay.activated(Features::REMOTE);
    let mut b = relay.member(&mut a);
    register(&mut b).unwrap();
    let bid = b.id();
    relay.ok(&mut a, Action::Block { member: bid });
    // The live connection ends within the sweep time.
    b.client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let started = Instant::now();
    assert!(b.client.recv().is_err());
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(matches!(
        relay.reconnect(&mut b),
        Err(Error::Refused(RelayError::Blocked))
    ));
    // Unblocked, it works again.
    relay.ok(&mut a, Action::Unblock { member: bid });
    relay.reconnect(&mut b).unwrap();
    register(&mut b).unwrap();
    // A member cannot block an admin; removing is final.
    let aid = a.id();
    assert_eq!(
        relay.refused(&mut b, Action::Block { member: aid }),
        ReplyError::NotAuthorized
    );
    relay.ok(&mut a, Action::Remove { member: bid });
    assert!(matches!(
        relay.reconnect(&mut b),
        Err(Error::Refused(RelayError::Blocked))
    ));
    assert_eq!(
        relay.refused(&mut a, Action::Unblock { member: bid }),
        ReplyError::Rejected(TeamError::UnknownMember)
    );
}

#[test]
fn shared_folders_with_rights_keys_conflicts_and_rekey() {
    let relay = start("");
    let all = Features::REMOTE | Features::SHARE_STORAGE;
    let mut a = relay.activated(all);
    let mut b = relay.member(&mut a);
    let mut c = relay.member(&mut a);
    relay.storage_key(&mut a);
    relay.storage_key(&mut b);
    let (f, g): (FolderId, FolderId) = ([1; 16], [2; 16]);
    let k0 = relay.folder(&mut a, f, "Runbooks");
    relay.folder(&mut a, g, "Admins only");
    let (bid, cid) = (b.id(), c.id());
    relay.ok(
        &mut a,
        Action::Rights {
            folder: f,
            member: bid,
            rights: Some(Rights::WRITE),
        },
    );
    relay.give_key(&mut a, f, 0, &k0, bid);

    // b unwraps the folder key from the verified log and stores an object.
    let state = relay.state(&mut b);
    let wrapped = state.wrapped_key(&f, 0, &bid).unwrap();
    let kb =
        unwrap_folder_key(wrapped, b.storage.as_ref().unwrap(), &relay.fp, &f, 0, &bid).unwrap();
    assert_eq!(kb.as_bytes(), k0.as_bytes());
    let name = &state.folder(&f).unwrap().name_sealed;
    assert_eq!(open_name(&kb, &f, 0, 0, name).unwrap(), "Runbooks");
    let o1: ObjectId = [5; 16];
    let env = relay.seal(&b, &kb, f, o1, 1, 0, b"kubectl rollout restart");
    assert_eq!(put(&mut b, env.clone(), 0), Reply::Stored { version: 1 });

    // a lists, fetches, checks and opens it.
    let Reply::Objects { items, more } = ask(
        &mut a,
        &Request::List {
            folder: f,
            after: None,
        },
    ) else {
        panic!()
    };
    assert!(!more && items.len() == 1 && items[0].version == 1 && items[0].epoch == 0);
    let Reply::Object(got) = ask(
        &mut a,
        &Request::Get {
            folder: f,
            object: o1,
        },
    ) else {
        panic!()
    };
    let state = relay.state(&mut a);
    let writer = state.check_envelope(&got).unwrap();
    let plain = got.open(&k0, writer, &relay.fp).unwrap();
    assert_eq!(&plain.body[..], b"kubectl rollout restart");

    // Versions: a new object id that exists, and a stale base, are conflicts.
    assert_eq!(
        err(put(&mut b, env, 0)),
        ReplyError::Conflict { current_version: 1 }
    );
    let v2 = relay.seal(&b, &kb, f, o1, 2, 0, b"v2");
    assert_eq!(put(&mut b, v2, 1), Reply::Stored { version: 2 });
    let stale = relay.seal(&a, &k0, f, o1, 2, 0, b"mine");
    assert_eq!(
        err(put(&mut a, stale, 1)),
        ReplyError::Conflict { current_version: 2 }
    );

    // c has no rights on f: it cannot list, read or write there.
    for req in [
        Request::List {
            folder: f,
            after: None,
        },
        Request::Get {
            folder: f,
            object: o1,
        },
    ] {
        assert_eq!(err(ask(&mut c, &req)), ReplyError::NotAuthorized);
    }
    let by_c = relay.seal(&c, &k0, f, [6; 16], 1, 0, b"c");
    assert_eq!(err(put(&mut c, by_c, 0)), ReplyError::NotAuthorized);
    // Nobody hands in an envelope another member wrote.
    let by_b = relay.seal(&b, &kb, f, [6; 16], 1, 0, b"b");
    assert_eq!(err(put(&mut c, by_b, 0)), ReplyError::NotAuthorized);
    // b has no WRITE on g.
    let into_g = relay.seal(&b, &kb, g, [7; 16], 1, 0, b"g");
    assert_eq!(err(put(&mut b, into_g, 0)), ReplyError::NotAuthorized);

    // Without SHARE_STORAGE b cannot store, even with WRITE.
    relay.ok(
        &mut a,
        Action::SetFeatures {
            member: Some(bid),
            features: Some(Features::REMOTE),
        },
    );
    let v3 = relay.seal(&b, &kb, f, o1, 3, 0, b"v3");
    assert_eq!(err(put(&mut b, v3.clone(), 2)), ReplyError::NotAuthorized);
    relay.ok(
        &mut a,
        Action::SetFeatures {
            member: Some(bid),
            features: None,
        },
    );

    // Privilege escalation is refused by the relay.
    assert_eq!(
        relay.refused(
            &mut b,
            Action::Rights {
                folder: f,
                member: bid,
                rights: Some(Rights::MANAGE)
            }
        ),
        ReplyError::NotAuthorized
    );
    assert_eq!(
        relay.refused(
            &mut b,
            Action::Rights {
                folder: f,
                member: cid,
                rights: Some(Rights::READ)
            }
        ),
        ReplyError::NotAuthorized
    );
    relay.ok(
        &mut a,
        Action::SetRole {
            member: cid,
            role: Role::Approver,
        },
    );
    assert_eq!(
        relay.refused(
            &mut c,
            Action::SetRole {
                member: cid,
                role: Role::Admin
            }
        ),
        ReplyError::NotAuthorized
    );
    // A member cannot create a root folder either.
    assert_eq!(
        relay.refused(
            &mut b,
            Action::Folder {
                id: [3; 16],
                parent: None,
                epoch: 0,
                name_rev: 0,
                name_sealed: seal_name(&kb, &[3; 16], 0, 0, "mine").unwrap(),
                commit: Some(key_commitment(&kb, &relay.fp, &[3; 16], 0)),
            }
        ),
        ReplyError::NotAuthorized
    );

    // b is removed: refused at the door, the folder waits for a new key.
    relay.ok(&mut a, Action::Remove { member: bid });
    assert!(matches!(
        relay.reconnect(&mut b),
        Err(Error::Refused(RelayError::Blocked))
    ));
    let old_epoch = relay.seal(&a, &k0, f, [8; 16], 1, 0, b"after removal");
    assert_eq!(err(put(&mut a, old_epoch, 0)), ReplyError::NeedsRekey);
    let k1 = FolderKey::generate().unwrap();
    let aid = a.id();
    relay.give_key(&mut a, f, 1, &k1, aid);
    // The old epoch is over; nothing is wrapped for b at the new one, and nothing can be.
    let old_epoch = relay.seal(&a, &k0, f, [8; 16], 1, 0, b"after removal");
    assert_eq!(
        err(put(&mut a, old_epoch, 0)),
        ReplyError::Rejected(TeamError::BadEpoch)
    );
    let new_epoch = relay.seal(&a, &k1, f, [8; 16], 1, 1, b"after removal");
    assert_eq!(put(&mut a, new_epoch, 0), Reply::Stored { version: 1 });
    let state = relay.state(&mut a);
    assert!(state.wrapped_key(&f, 1, &bid).is_none());
    assert!(!state.needs_rekey(&f));
    let wrapped = wrap_folder_key(
        &k1,
        &b.storage.as_ref().unwrap().public_key(),
        &relay.fp,
        &f,
        1,
        &bid,
    )
    .unwrap();
    assert_eq!(
        relay.refused(
            &mut a,
            Action::FolderKey {
                folder: f,
                epoch: 1,
                recipient: bid,
                wrapped,
                commit: None,
            }
        ),
        ReplyError::Rejected(TeamError::BadRecipient)
    );

    // Delete with the version it has.
    let del = |base_version| Request::Delete {
        folder: f,
        object: o1,
        base_version,
    };
    assert_eq!(
        err(ask(&mut a, &del(1))),
        ReplyError::Conflict { current_version: 2 }
    );
    assert_eq!(ask(&mut a, &del(2)), Reply::Deleted);
    assert_eq!(
        err(ask(
            &mut a,
            &Request::Get {
                folder: f,
                object: o1
            }
        )),
        ReplyError::NotFound
    );
}

#[test]
fn storage_limits_are_enforced() {
    // One envelope of a small snippet is about 5 KB on disk (most of it the signature); the
    // object limit counts it too.
    let relay = start(
        "[storage]\nmax_object_bytes = 8192\nmax_objects_per_folder = 2\nmax_total_bytes = 14000\n",
    );
    let mut a = relay.activated(Features::ALL);
    relay.storage_key(&mut a);
    let (f, g) = ([1; 16], [2; 16]);
    let kf = relay.folder(&mut a, f, "f");
    let kg = relay.folder(&mut a, g, "g");
    let big = relay.seal(&a, &kf, f, [1; 16], 1, 0, &[b'x'; 4000]);
    assert_eq!(err(put(&mut a, big, 0)), ReplyError::TooLarge);
    for o in [[1; 16], [2; 16]] {
        let env = relay.seal(&a, &kf, f, o, 1, 0, b"ok");
        assert_eq!(put(&mut a, env, 0), Reply::Stored { version: 1 });
    }
    // The folder is full; then the relay.
    let third = relay.seal(&a, &kf, f, [3; 16], 1, 0, b"ok");
    assert_eq!(err(put(&mut a, third, 0)), ReplyError::QuotaExceeded);
    let other = relay.seal(&a, &kg, g, [4; 16], 1, 0, b"ok");
    assert_eq!(err(put(&mut a, other, 0)), ReplyError::QuotaExceeded);
    // A new version replaces the old one within the limits.
    let v2 = relay.seal(&a, &kf, f, [1; 16], 2, 0, b"ok2");
    assert_eq!(put(&mut a, v2, 1), Reply::Stored { version: 2 });
}

fn get(dev: &mut Dev, folder: FolderId, object: ObjectId) -> Reply {
    ask(dev, &Request::Get { folder, object })
}

#[test]
fn an_object_exactly_at_the_limit_is_stored_served_reopened_backed_up_and_restored() {
    let mut relay = start("[storage]\nmax_object_bytes = 102400\n");
    let mut a = relay.activated(Features::ALL);
    relay.storage_key(&mut a);
    let f = [1; 16];
    let kf = relay.folder(&mut a, f, "f");
    // The size the relay counts is the stored envelope: the sealed content with ids and the
    // writer's signature. The limit is set to exactly that size of `env`.
    let env = relay.seal(&a, &kf, f, [1; 16], 1, 0, &vec![b'x'; 90_000]);
    let limit = env.encode().len();
    assert!(limit <= 102_400 && limit > env.size() + 4000, "{limit}");
    // One padding step more content: one byte over is refused already.
    let over = relay.seal(&a, &kf, f, [2; 16], 1, 0, &vec![b'x'; 90_000 + 256]);
    assert!(over.encode().len() > limit);
    let toml = relay.dir.join("relay.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        text.replace(
            "max_object_bytes = 102400",
            &format!("max_object_bytes = {limit}"),
        ),
    )
    .unwrap();
    relay.restart();
    relay.reconnect(&mut a).unwrap();
    assert_eq!(err(put(&mut a, over, 0)), ReplyError::TooLarge);
    assert_eq!(put(&mut a, env.clone(), 0), Reply::Stored { version: 1 });
    assert_eq!(get(&mut a, f, [1; 16]), Reply::Object(env.clone()));
    // A restart indexes it again.
    relay.restart();
    relay.reconnect(&mut a).unwrap();
    assert_eq!(get(&mut a, f, [1; 16]), Reply::Object(env.clone()));
    // Backed up while the relay runs, restored into the stopped relay with the same limit;
    // one byte less and the restore refuses it (the same size counted).
    let file = relay.dir.join("relay.backup");
    let summary = patina_relay::backup::backup(&relay.state_dir(), &file).unwrap();
    assert_eq!(summary.objects, 1);
    relay.stop();
    let storage = Config::load(&toml).unwrap().storage;
    assert_eq!(storage.max_object_bytes, limit);
    let smaller = patina_relay::config::Storage {
        max_object_bytes: limit - 1,
        ..storage.clone()
    };
    let e = patina_relay::backup::restore(&relay.state_dir(), &file, true, &smaller).unwrap_err();
    assert!(e.contains("max_object_bytes"), "{e}");
    let restored = patina_relay::backup::restore(&relay.state_dir(), &file, true, &storage);
    assert_eq!(restored.unwrap().objects, 1);
    relay.restart();
    relay.reconnect(&mut a).unwrap();
    assert_eq!(get(&mut a, f, [1; 16]), Reply::Object(env));
}

#[test]
fn a_damaged_object_file_does_not_keep_the_relay_down_nor_spoil_a_backup() {
    let mut relay = start("");
    let mut a = relay.activated(Features::ALL);
    relay.storage_key(&mut a);
    let f = [1; 16];
    let kf = relay.folder(&mut a, f, "f");
    let env = relay.seal(&a, &kf, f, [1; 16], 1, 0, b"fine");
    assert_eq!(put(&mut a, env.clone(), 0), Reply::Stored { version: 1 });
    let folder = relay
        .state_dir()
        .join("team")
        .join("objects")
        .join(patina_relay::teamstore::hex_id(&f));
    // Garbage, an envelope under another object's name, and a file beyond any object size.
    std::fs::write(
        folder.join(patina_relay::teamstore::hex_id(&[2; 16])),
        b"garbage",
    )
    .unwrap();
    std::fs::write(
        folder.join(patina_relay::teamstore::hex_id(&[3; 16])),
        env.encode(),
    )
    .unwrap();
    std::fs::write(
        folder.join(patina_relay::teamstore::hex_id(&[4; 16])),
        vec![0; 200_000],
    )
    .unwrap();
    relay.restart();
    relay.reconnect(&mut a).unwrap();
    let logs = relay.logs();
    for o in [[2; 16], [3; 16], [4; 16]] {
        let name = patina_relay::teamstore::hex_id(&o);
        assert!(
            logs.lines()
                .any(|l| l.contains(&name) && l.contains("skipped")),
            "{logs}"
        );
        assert_eq!(err(get(&mut a, f, o)), ReplyError::NotFound);
    }
    assert_eq!(get(&mut a, f, [1; 16]), Reply::Object(env.clone()));
    let list = |a: &mut Dev| {
        let Reply::Objects { items, .. } = ask(
            a,
            &Request::List {
                folder: f,
                after: None,
            },
        ) else {
            panic!()
        };
        items.len()
    };
    assert_eq!(list(&mut a), 1);
    // A backup leaves the three out by the same rule and names them, so it restores: an
    // oversized object would make the restore refuse the whole file.
    let file = relay.dir.join("relay.backup");
    let summary = patina_relay::backup::backup(&relay.state_dir(), &file).unwrap();
    assert_eq!(summary.objects, 1);
    let skipped: Vec<String> = [[2; 16], [3; 16], [4; 16]]
        .iter()
        .map(|o| {
            format!(
                "team/objects/{}/{}",
                patina_relay::teamstore::hex_id(&f),
                patina_relay::teamstore::hex_id(o)
            )
        })
        .collect();
    assert_eq!(summary.skipped, skipped);
    relay.stop();
    let storage = Config::load(&relay.dir.join("relay.toml")).unwrap().storage;
    let restored = patina_relay::backup::restore(&relay.state_dir(), &file, true, &storage);
    assert_eq!(restored.unwrap().objects, 1);
    for o in [[2; 16], [3; 16], [4; 16]] {
        assert!(!folder.join(patina_relay::teamstore::hex_id(&o)).exists());
    }
    relay.restart();
    relay.reconnect(&mut a).unwrap();
    assert_eq!(get(&mut a, f, [1; 16]), Reply::Object(env));
    assert_eq!(list(&mut a), 1);
}

#[test]
fn a_manipulated_team_log_stops_the_relay() {
    let relay = start("");
    let mut a = relay.activated(Features::NONE);
    let mut c = relay.join();
    let code = relay.admin_code();
    let reply = relay.propose(&mut c, Action::AdminByCode, Some(code));
    assert!(matches!(reply, Reply::Appended { .. }));
    relay.storage_key(&mut a);
    let config = Config::load(&relay.dir.join("relay.toml")).unwrap();
    let load = || {
        let bytes = std::fs::read(relay.state_dir().join(IDENTITY_FILE)).unwrap();
        let identity = Identity::from_file(&bytes).unwrap();
        Relay::new(
            config.clone(),
            identity,
            relay.store(),
            Arc::new(|_: &str| {}),
        )
    };
    // The intact log (with an admin by code) loads.
    assert!(load().is_ok());
    let path = relay.state_dir().join("team").join("log.bin");
    let log = std::fs::read(&path).unwrap();
    // A flipped bit in the second entry's time.
    let first = 4 + u32::from_be_bytes(log[..4].try_into().unwrap()) as usize;
    let mut bad = log.clone();
    bad[first + 4 + 8 + 48 + 7] ^= 1;
    std::fs::write(&path, &bad).unwrap();
    let e = load().err().unwrap();
    assert!(
        e.contains("entry 1") && e.contains("damaged or was changed"),
        "{e}"
    );
    // The last entry dropped is fine (an older state); a cut-off one is not.
    std::fs::write(&path, &log[..log.len() - 10]).unwrap();
    assert!(load().is_err());
    std::fs::write(&path, &log).unwrap();
    assert!(load().is_ok());
}

#[test]
fn invitations_made_in_patina_and_waiting_devices() {
    let relay = start("");
    // A device connected before the team: it lands in the queue while still connected.
    let early = relay.join();
    let mut a = relay.activated(Features::REMOTE);
    let early_id = early.id();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let Reply::PendingList(queue) = ask(&mut a, &Request::Pending) else {
            panic!()
        };
        if queue.iter().any(|p| p.member == early_id) {
            break;
        }
        assert!(Instant::now() < end, "never queued");
        std::thread::sleep(Duration::from_millis(100));
    }

    let (code, _) = codes::new_invite_code();
    let invite = |id: [u8; 8]| Action::Invite {
        id,
        name: "Laptop Anna".into(),
        expires: now() + 3600,
        uses: 1,
    };
    let append_invite = |dev: &mut Dev, action: Action, code: &str| {
        let s = status(dev);
        let p = Proposal::sign_as_actor(&dev.key, &relay.fp, s.next_seq, s.head, now(), action)
            .unwrap();
        ask(
            dev,
            &Request::AppendInvite {
                proposal: p,
                code: InviteCode::new(code).unwrap(),
            },
        )
    };
    // Without its code, with a malformed code, or by a non-admin: refused.
    assert_eq!(relay.refused(&mut a, invite([1; 8])), ReplyError::Malformed);
    assert_eq!(
        err(append_invite(&mut a, invite([1; 8]), "not-a-code")),
        ReplyError::Malformed
    );
    let mut b = relay.member(&mut a);
    assert_eq!(
        err(append_invite(&mut b, invite([1; 8]), &code)),
        ReplyError::NotAuthorized
    );
    let reply = append_invite(&mut a, invite([1; 8]), &code);
    assert!(matches!(reply, Reply::Appended { .. }), "{reply:?}");
    let store = std::fs::read_to_string(relay.state_dir().join("store.json")).unwrap();
    assert!(
        !store.contains(code.as_str()) && store.contains("\"team\""),
        "{store}"
    );
    let state = relay.state(&mut a);
    assert_eq!(state.invites()[&[1; 8]].name, "Laptop Anna");

    // The code works once; the device waits for approval under the invitation's name.
    let mut client = Client::connect(&relay.options()).unwrap();
    let key = client.redeem(&code).unwrap();
    let mut invited = Dev {
        client,
        key,
        storage: None,
    };
    assert_eq!(status(&mut invited).membership, Membership::Pending);
    let Reply::PendingList(queue) = ask(&mut a, &Request::Pending) else {
        panic!()
    };
    assert!(queue
        .iter()
        .any(|p| p.member == invited.id() && p.name == "Laptop-Anna"));
    let mut again = Client::connect(&relay.options()).unwrap();
    assert!(matches!(
        again.redeem(&code),
        Err(Error::Refused(RelayError::AccessDenied))
    ));

    // A withdrawn invitation no longer works.
    std::thread::sleep(Duration::from_millis(2100));
    let (code2, _) = codes::new_invite_code();
    let reply = append_invite(&mut a, invite([2; 8]), &code2);
    assert!(matches!(reply, Reply::Appended { .. }), "{reply:?}");
    relay.ok(&mut a, Action::Withdraw { id: [2; 8] });
    let mut late = Client::connect(&relay.options()).unwrap();
    assert!(matches!(
        late.redeem(&code2),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
}

/// Publishes `keys` in turn as the device's storage key until the relay refuses one; the
/// number accepted and the refusal.
fn storage_keys_until_refused(
    relay: &TestRelay,
    dev: &mut Dev,
    keys: &[KemSecretKey],
) -> (usize, ReplyError) {
    for n in 0..50 {
        let action = Action::StorageKey {
            kem_public: keys[n % keys.len()].public_key(),
        };
        match relay.propose(dev, action, None) {
            Reply::Appended { .. } => {}
            Reply::Error(e) => return (n, e),
            other => panic!("{other:?}"),
        }
    }
    panic!("never refused");
}

/// As a manager of `folder`, sets `target`'s rights there to WRITE, READ, WRITE, ... until the
/// relay refuses one; the number accepted and the refusal. (Each entry is about 12 KB.)
fn rights_until_refused(
    relay: &TestRelay,
    dev: &mut Dev,
    folder: FolderId,
    target: MemberId,
) -> (usize, ReplyError) {
    for n in 0..100 {
        let rights = if n % 2 == 0 {
            Rights::WRITE
        } else {
            Rights::READ
        };
        let action = Action::Rights {
            folder,
            member: target,
            rights: Some(rights),
        };
        match relay.propose(dev, action, None) {
            Reply::Appended { .. } => {}
            Reply::Error(e) => return (n, e),
            other => panic!("{other:?}"),
        }
    }
    panic!("never refused");
}

/// Makes `managers[i]` a manager of a new root folder `[0x40 + i; 16]` each.
fn managed_folders(relay: &TestRelay, admin: &mut Dev, managers: &[MemberId]) -> Vec<FolderId> {
    managers
        .iter()
        .zip(0x40u8..)
        .map(|(m, i)| {
            let f = [i; 16];
            let key = FolderKey::generate().unwrap();
            relay.ok(
                admin,
                Action::Folder {
                    id: f,
                    parent: None,
                    epoch: 0,
                    name_rev: 0,
                    name_sealed: seal_name(&key, &f, 0, 0, "fill").unwrap(),
                    commit: Some(key_commitment(&key, &relay.fp, &f, 0)),
                },
            );
            relay.ok(
                admin,
                Action::Rights {
                    folder: f,
                    member: *m,
                    rights: Some(Rights::MANAGE),
                },
            );
            f
        })
        .collect()
}

#[test]
fn a_member_replaces_its_storage_key_at_most_once_a_day() {
    let relay = start("");
    let mut a = relay.activated(Features::NONE);
    let mut b = relay.member(&mut a);
    let keys = [
        KemSecretKey::generate().unwrap(),
        KemSecretKey::generate().unwrap(),
    ];
    // The first publication is free, the replacement waits a day (review finding 4).
    let (n, e) = storage_keys_until_refused(&relay, &mut b, &keys);
    assert_eq!((n, e), (1, ReplyError::Rejected(TeamError::Limit)));
    // Admins too: every replacement makes the managers wrap keys again.
    let (n, e) = storage_keys_until_refused(&relay, &mut a, &keys);
    assert_eq!((n, e), (1, ReplyError::Rejected(TeamError::Limit)));
}

#[test]
fn a_member_cannot_fill_the_log_and_an_admin_can_still_block_it() {
    // A rights entry is about 12 KB in the log: a handful fit into the member's day.
    let mut relay = start("[storage]\nmember_log_bytes_per_day = 120000\n");
    let mut a = relay.activated(Features::NONE);
    let mut b = relay.member(&mut a);
    let mut c = relay.member(&mut a);
    let t = relay.member(&mut a).id();
    let f = managed_folders(&relay, &mut a, &[b.id(), c.id()]);
    let (n, e) = rights_until_refused(&relay, &mut b, f[0], t);
    assert!(n >= 5 && e == ReplyError::QuotaExceeded, "{n} {e:?}");
    assert!(relay.logs().contains("daily budget"), "{}", relay.logs());
    // Another member has its own budget; an Admin has none.
    let (m, _) = rights_until_refused(&relay, &mut c, f[1], t);
    assert_eq!(m, n);
    for i in 0..(n + 3) {
        let rights = if i % 2 == 0 {
            Rights::NONE
        } else {
            Rights::READ
        };
        relay.ok(
            &mut a,
            Action::Rights {
                folder: f[0],
                member: t,
                rights: Some(rights),
            },
        );
    }
    // The budget is counted from the log again after a restart. (t has READ on f[0] now.)
    relay.restart();
    relay.reconnect(&mut a).unwrap();
    relay.reconnect(&mut b).unwrap();
    let (n, e) = rights_until_refused(&relay, &mut b, f[0], t);
    assert_eq!((n, e), (0, ReplyError::QuotaExceeded));
    let bid = b.id();
    relay.ok(&mut a, Action::Block { member: bid });
    assert!(matches!(
        relay.reconnect(&mut b),
        Err(Error::Refused(RelayError::Blocked))
    ));
}

#[test]
fn the_end_of_the_log_is_kept_for_admins_taking_back_control() {
    // Members may use only the first 200 000 bytes of the log; the rest is the reserve.
    let relay = start("[storage]\nadmin_log_reserve_bytes = 268235456\n");
    let mut a = relay.activated(Features::NONE);
    let mut b = relay.member(&mut a);
    let mut c = relay.member(&mut a);
    let t = relay.member(&mut a).id();
    let f = managed_folders(&relay, &mut a, &[b.id(), c.id()]);
    let (n, e) = rights_until_refused(&relay, &mut b, f[0], t);
    assert!(n >= 1 && e == ReplyError::QuotaExceeded, "{n} {e:?}");
    assert!(relay.logs().contains("refused"), "{}", relay.logs());
    // Nobody adds ordinary entries now; an Admin only the few small ones that still fit ...
    let (n, e) = rights_until_refused(&relay, &mut c, f[1], t);
    assert_eq!((n, e), (0, ReplyError::QuotaExceeded));
    let approved = (0..10)
        .find(|_| {
            let late = Action::Approve {
                member: relay.join().id(),
                name: "late".into(),
            };
            match relay.propose(&mut a, late, None) {
                Reply::Appended { .. } => false,
                Reply::Error(e) => {
                    assert_eq!(e, ReplyError::QuotaExceeded);
                    true
                }
                other => panic!("{other:?}"),
            }
        })
        .unwrap();
    assert!(approved <= 3, "{approved}");
    // ... a member cannot use the reserve to block, but the Admin takes back control.
    let (bid, cid) = (b.id(), c.id());
    relay.ok(
        &mut a,
        Action::SetRole {
            member: cid,
            role: Role::Approver,
        },
    );
    assert_eq!(
        relay.refused(&mut c, Action::Block { member: bid }),
        ReplyError::QuotaExceeded
    );
    relay.ok(&mut a, Action::Block { member: bid });
    assert_eq!(
        relay.refused(&mut a, Action::Unblock { member: bid }),
        ReplyError::QuotaExceeded
    );
    relay.ok(&mut a, Action::Remove { member: bid });
    relay.ok(
        &mut a,
        Action::SetFeatures {
            member: Some(cid),
            features: Some(Features::REMOTE),
        },
    );
    // A new admin code (the operator's way back in) works in the reserve too.
    let mut d = relay.join();
    let code = relay.admin_code();
    let reply = relay.propose(&mut d, Action::AdminByCode, Some(code));
    assert!(matches!(reply, Reply::Appended { .. }), "{reply:?}");
}
