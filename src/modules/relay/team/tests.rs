// SPDX-License-Identifier: GPL-3.0-or-later
//! Relay management against an in-memory relay that applies the real `patina_link::team`
//! rules and signatures; the transport is a request → reply closure. No network, keyring in
//! memory, cache in a temporary folder.

use std::cell::RefCell;
use std::rc::Rc;

use patina_link::sign::{SigningKey, VerifyingKey};
use patina_link::team::wire::{Membership, PendingDevice, Reply, ReplyError, Request, StatusReply};
use patina_link::team::{
    Action, AdminCode, ApplyContext, Entry, Features, Hash, MemberId, Proposal, Role, Settings,
    State,
};
use patina_link::AccessKey;
use zeroize::Zeroizing;

use super::keys::{MemoryKeys, TeamKeys};
use super::ledger::{self, Context, Problem, Slot};
use super::page::{self, Msg, Request as PageRequest};
use super::transport::Transport;
use super::view::Snapshot;
use crate::remote::paths::client::LinkError;
use crate::remote::paths::relays::RelayFingerprint;

/// Job limits, throttling and the log quota, the forwarding hint, removing a member.
mod limits;
/// A wrap goes to the storage key of the state it is appended on.
mod rewrap;

/// A relay in memory: the real rules, the real countersignature.
struct FakeRelay {
    identity: SigningKey,
    state: State,
    log: Vec<Entry>,
    code: Option<Hash>,
    pending: Vec<PendingDevice>,
}

impl FakeRelay {
    fn new() -> (Self, AdminCode) {
        let identity = SigningKey::generate().unwrap();
        let code = AdminCode::generate().unwrap();
        let state = State::new(&identity.verifying_key());
        let relay = Self {
            identity,
            state,
            log: Vec::new(),
            code: Some(code.hash()),
            pending: Vec::new(),
        };
        (relay, code)
    }

    fn key(&self) -> VerifyingKey {
        self.identity.verifying_key()
    }

    fn fingerprint(&self) -> RelayFingerprint {
        RelayFingerprint::parse(&patina_relay::identity::fingerprint(&self.key())).unwrap()
    }

    fn handle(&mut self, member: MemberId, request: &Request) -> Reply {
        match request {
            Request::Status => {
                let waiting = self.pending.iter().any(|p| p.member == member);
                Reply::Status(StatusReply::of(
                    &self.state,
                    &member,
                    waiting,
                    self.pending.len() as u32,
                ))
            }
            Request::GetLog { from_seq, .. } => {
                // Pages of two entries, to exercise paging.
                let from = *from_seq as usize;
                let entries: Vec<Entry> = self.log.iter().skip(from).take(2).cloned().collect();
                let more = from + entries.len() < self.log.len();
                Reply::LogPage { entries, more }
            }
            Request::Append {
                proposal,
                admin_code,
            } => {
                let authorized = match (admin_code, &self.code) {
                    (Some(code), Some(hash)) => code.matches(hash),
                    _ => false,
                };
                if admin_code.is_some() && !authorized {
                    return Reply::Error(ReplyError::BadCode);
                }
                let ctx = ApplyContext {
                    relay_authorized: authorized,
                };
                match self.state.accept(proposal.clone(), &self.identity, ctx) {
                    Ok(entry) => {
                        if authorized {
                            self.code = None;
                        }
                        if let Action::Approve { member, .. } = &entry.action {
                            self.pending.retain(|p| p.member != *member);
                        }
                        let hash = entry.hash();
                        let seq = entry.seq;
                        self.log.push(entry);
                        Reply::Appended { seq, hash }
                    }
                    Err(e) => Reply::Error(ReplyError::for_append(e, &self.state)),
                }
            }
            Request::Pending => {
                if self.state.can_approve(&member) {
                    Reply::PendingList(self.pending.clone())
                } else {
                    Reply::Error(ReplyError::NotAuthorized)
                }
            }
            _ => Reply::Error(ReplyError::Malformed),
        }
    }

    /// Appends an action of `key` directly (another device acting meanwhile).
    fn act_as(&mut self, key: &AccessKey, action: Action) {
        let p = Proposal::sign_as_actor(
            key,
            self.state.relay_fp(),
            self.state.next_seq(),
            self.state.head(),
            now(),
            action,
        )
        .unwrap();
        let e = self
            .state
            .accept(p, &self.identity, ApplyContext::default())
            .unwrap();
        self.log.push(e);
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

type Hook = Box<dyn FnMut(&mut FakeRelay, &Request) -> Option<Reply>>;

/// The transport: every request goes through `hook` first (it may answer instead).
struct Fake {
    relay: Rc<RefCell<FakeRelay>>,
    key: VerifyingKey,
    member: MemberId,
    hook: Hook,
    requests: Vec<&'static str>,
}

impl Transport for Fake {
    fn relay_key(&self) -> &VerifyingKey {
        &self.key
    }

    fn request(&mut self, request: &Request) -> Result<Reply, LinkError> {
        self.requests.push(match request {
            Request::Status => "status",
            Request::GetLog { .. } => "log",
            Request::Append { .. } => "append",
            Request::Pending => "pending",
            _ => "other",
        });
        let mut relay = self.relay.borrow_mut();
        if let Some(reply) = (self.hook)(&mut relay, request) {
            return Ok(reply);
        }
        // Through the wire encoding, as on a real connection.
        let request = Request::decode(&request.encode()).unwrap();
        let reply = relay.handle(self.member, &request);
        Ok(Reply::decode(&reply.encode()).unwrap())
    }
}

struct Device {
    key: AccessKey,
    keys: MemoryKeys,
    slot: Slot,
}

impl Device {
    fn new() -> Self {
        Self {
            key: AccessKey::generate().unwrap(),
            keys: MemoryKeys::default(),
            slot: Slot::default(),
        }
    }

    fn id(&self) -> MemberId {
        MemberId(self.key.verifier())
    }

    fn link(&self, relay: &Rc<RefCell<FakeRelay>>, hook: Hook) -> Fake {
        Fake {
            key: relay.borrow().key(),
            relay: Rc::clone(relay),
            member: self.id(),
            hook,
            requests: Vec::new(),
        }
    }

    fn with<T>(
        &mut self,
        relay: &Rc<RefCell<FakeRelay>>,
        cache: Option<&std::path::Path>,
        hook: Hook,
        f: impl FnOnce(&mut Slot, &mut Fake, &Context) -> T,
    ) -> (T, Vec<&'static str>) {
        let fp = relay.borrow().fingerprint();
        let mut link = self.link(relay, hook);
        let ctx = Context {
            relay: &fp,
            access_key: &self.key,
            keys: &self.keys,
            cache,
            now: now(),
            ask: true,
        };
        let out = f(&mut self.slot, &mut link, &ctx);
        (out, link.requests)
    }

    fn sync(&mut self, relay: &Rc<RefCell<FakeRelay>>) -> Result<(), Problem> {
        self.with(relay, None, none(), |s, l, c| ledger::sync(s, l, c))
            .0
    }

    fn act(&mut self, relay: &Rc<RefCell<FakeRelay>>, action: Action) -> Result<(), Problem> {
        self.with(relay, None, none(), |s, l, c| {
            ledger::act(s, l, c, action, None)
        })
        .0
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::of(&self.slot)
    }
}

fn none() -> Hook {
    Box::new(|_, _| None)
}

fn wait(relay: &Rc<RefCell<FakeRelay>>, device: &Device, name: &str) {
    relay.borrow_mut().pending.push(PendingDevice {
        member: device.id(),
        name: name.into(),
        since: now(),
    });
}

/// A relay whose management device `admin` activated.
fn activated() -> (Rc<RefCell<FakeRelay>>, Device) {
    let (relay, code) = FakeRelay::new();
    let relay = Rc::new(RefCell::new(relay));
    let mut admin = Device::new();
    let typed = code.display().to_lowercase().replace('-', " ");
    admin
        .with(&relay, None, none(), |s, l, c| {
            ledger::activate(s, l, c, &typed)
        })
        .0
        .unwrap();
    (relay, admin)
}

#[test]
fn activation_makes_the_first_admin_pins_the_genesis_and_publishes_the_storage_key() {
    let (relay, admin) = activated();
    let snap = admin.snapshot();
    assert!(snap.team && snap.manages() && snap.admin(), "{snap:?}");
    assert_eq!(snap.role, Some(Role::Admin));
    assert_eq!(snap.members.len(), 1);
    assert!(snap.members[0].me && snap.members[0].storage_key);
    // Genesis, then the storage key; newest first.
    assert_eq!(snap.log.len(), 2);
    assert_eq!(snap.log[1].text, "activated management (first admin)");
    assert_eq!(snap.log[0].actor, "this device");
    // Approved devices get every feature by default.
    assert_eq!(snap.settings.default_features, Features::ALL);
    // The genesis and the head are pinned, the storage key's seed is kept.
    let fp = relay.borrow().fingerprint();
    let item = admin.keys.get(&fp, false).unwrap();
    let genesis = relay.borrow().log[0].hash();
    assert_eq!(item.genesis, Some(genesis));
    assert_eq!(item.head.map(|h| h.0), Some(2));
    let published = relay.borrow().state.storage_key_of(&admin.id()).cloned();
    assert_eq!(
        published.unwrap().as_bytes(),
        item.storage_key().unwrap().public_key().as_bytes()
    );
    assert!(snap.genesis.is_some());
    // The code is used up: a second activation is refused by the relay.
    let mut other = Device::new();
    let code = AdminCode::generate().unwrap();
    let r = other
        .with(&relay, None, none(), |s, l, c| {
            ledger::activate(s, l, c, code.as_str())
        })
        .0;
    assert_eq!(r, Err(Problem::Refused(ReplyError::BadCode)));
}

#[test]
fn an_admin_approves_a_waiting_device_which_then_sees_no_management() {
    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    laptop.sync(&relay).unwrap();
    let snap = laptop.snapshot();
    assert_eq!(snap.membership, Some(Membership::Pending));
    assert!(!snap.manages());
    admin.sync(&relay).unwrap();
    let snap = admin.snapshot();
    assert_eq!(snap.pending.len(), 1);
    assert_eq!(snap.pending[0].name, "Laptop");
    // Through the page, as a click does.
    let mut page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), snap)].into(),
        ..page::State::default()
    };
    let Some(PageRequest::Act { action, .. }) = page.update(Msg::Approve(laptop.id())) else {
        panic!("no request");
    };
    admin.act(&relay, action).unwrap();
    let snap = admin.snapshot();
    assert!(snap.pending.is_empty());
    assert!(snap
        .members
        .iter()
        .any(|m| m.name == "Laptop" && m.role == Role::Member));
    assert!(snap.log[0].text.contains("Laptop"), "{:?}", snap.log[0]);
    laptop.sync(&relay).unwrap();
    let snap = laptop.snapshot();
    assert_eq!(snap.membership, Some(Membership::Active));
    assert_eq!(snap.role, Some(Role::Member));
    assert!(!snap.manages(), "Management is hidden for members");
    // The member published its storage key on its sync.
    assert!(relay.borrow().state.storage_key_of(&laptop.id()).is_some());
    // A member's change is refused by our own check before it is sent.
    let admin_id = admin.id();
    assert_eq!(
        laptop.act(&relay, Action::Block { member: admin_id }),
        Err(Problem::Rule(patina_link::team::TeamError::NotAuthorized))
    );
    // An Approver sees management, an Admin can make one.
    admin
        .act(
            &relay,
            Action::SetRole {
                member: laptop.id(),
                role: Role::Approver,
            },
        )
        .unwrap();
    laptop.sync(&relay).unwrap();
    assert!(laptop.snapshot().manages() && !laptop.snapshot().admin());
}

#[test]
fn a_stale_head_is_signed_again() {
    let (relay, mut admin) = activated();
    let other_admin = admin.key.clone();
    let mut first = true;
    // Somebody appends right before our first Append arrives.
    let hook: Hook = Box::new(move |relay, request| {
        if matches!(request, Request::Append { .. }) && first {
            first = false;
            relay.act_as(
                &other_admin,
                Action::SetSettings {
                    settings: Settings {
                        members_can_approve: true,
                        ..Settings::default()
                    },
                },
            );
        }
        None
    });
    let (result, requests) = admin.with(&relay, None, hook, |s, l, c| {
        ledger::act(
            s,
            l,
            c,
            Action::SetFeatures {
                member: None,
                features: Some(Features::REMOTE),
            },
            None,
        )
    });
    result.unwrap();
    assert_eq!(requests.iter().filter(|r| **r == "append").count(), 2);
    let snap = admin.snapshot();
    assert!(snap.settings.members_can_approve);
    assert_eq!(snap.settings.default_features, Features::REMOTE);
    // Always stale: gives up after the bounded number of tries.
    let hook: Hook = Box::new(|relay, request| {
        matches!(request, Request::Append { .. }).then(|| {
            Reply::Error(ReplyError::Stale {
                next_seq: relay.state.next_seq(),
                head: relay.state.head(),
            })
        })
    });
    let (result, requests) = admin.with(&relay, None, hook, |s, l, c| {
        ledger::act(
            s,
            l,
            c,
            Action::Block {
                member: MemberId([7; 32]),
            },
            None,
        )
    });
    // (Blocking an unknown member is refused by our own check first.)
    assert!(matches!(result, Err(Problem::Rule(_))), "{result:?}");
    assert_eq!(requests.iter().filter(|r| **r == "append").count(), 0);
    let hook: Hook = Box::new(|relay, request| {
        matches!(request, Request::Append { .. }).then(|| {
            Reply::Error(ReplyError::Stale {
                next_seq: relay.state.next_seq(),
                head: relay.state.head(),
            })
        })
    });
    let (result, requests) = admin.with(&relay, None, hook, |s, l, c| {
        let settings = Settings::default();
        ledger::act(s, l, c, Action::SetSettings { settings }, None)
    });
    assert_eq!(result, Err(Problem::Stale));
    assert_eq!(
        requests.iter().filter(|r| **r == "append").count(),
        ledger::MAX_TRIES
    );
}

#[test]
fn another_genesis_than_the_pinned_one_is_a_hard_error_and_nothing_is_used() {
    let (relay, mut admin) = activated();
    // The operator wipes the relay's team and starts a new one with the same identity.
    {
        let mut r = relay.borrow_mut();
        let key = r.key();
        r.state = State::new(&key);
        r.log.clear();
        let code = AdminCode::generate().unwrap();
        r.code = Some(code.hash());
        let intruder = AccessKey::generate().unwrap();
        let p = Proposal::sign_as_actor(
            &intruder,
            r.state.relay_fp(),
            0,
            r.state.head(),
            now(),
            Action::Genesis {
                settings: Settings::default(),
            },
        )
        .unwrap();
        let identity = SigningKey::from_seed(r.identity.seed());
        let e = r
            .state
            .accept(
                p,
                &identity,
                ApplyContext {
                    relay_authorized: true,
                },
            )
            .unwrap();
        r.log.push(e);
    }
    // The window still holds the old log: the relay's is shorter.
    assert_eq!(admin.sync(&relay), Err(Problem::Rollback));
    assert_eq!(admin.slot.ledger.as_ref().unwrap().state().next_seq(), 2);
    // A Status with another head at the same length is a fork.
    let hook: Hook = Box::new(|relay, request| {
        matches!(request, Request::Status).then(|| {
            let mut s = StatusReply::of(&relay.state, &MemberId([0; 32]), false, 0);
            s.next_seq = 2;
            s.head = [9; 48];
            Reply::Status(s)
        })
    });
    let (r, _) = admin.with(&relay, None, hook, |s, l, c| ledger::refresh(s, l, c));
    assert_eq!(r, Err(Problem::Rollback));
    // A new window (no log in memory, no cache): the pinned genesis decides.
    admin.slot = Slot::default();
    assert_eq!(admin.sync(&relay), Err(Problem::GenesisChanged));
    assert_eq!(admin.slot.ledger.as_ref().unwrap().state().next_seq(), 0);
    assert!(Problem::GenesisChanged.message().contains("genesis"));
}

#[test]
fn a_log_that_does_not_verify_is_refused_and_nothing_of_it_is_applied() {
    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    admin.sync(&relay).unwrap();
    admin
        .act(
            &relay,
            Action::Approve {
                member: laptop.id(),
                name: "Laptop".into(),
            },
        )
        .unwrap();
    // The relay changes an entry after countersigning it.
    let hook: Hook = Box::new(|relay, request| {
        let Request::GetLog { from_seq, .. } = request else {
            return None;
        };
        let mut entries: Vec<Entry> = relay.log.iter().skip(*from_seq as usize).cloned().collect();
        if let Some(e) = entries.get_mut(1) {
            e.proposal.time += 1;
        }
        Some(Reply::LogPage {
            entries,
            more: false,
        })
    });
    let (result, _) = laptop.with(&relay, None, hook, |s, l, c| ledger::sync(s, l, c));
    assert!(matches!(result, Err(Problem::Verify(_))), "{result:?}");
    assert_eq!(laptop.slot.ledger.as_ref().unwrap().state().next_seq(), 0);
    assert!(laptop
        .keys
        .get(&relay.borrow().fingerprint(), false)
        .unwrap()
        .genesis
        .is_none());
    // The honest log afterwards verifies.
    laptop.sync(&relay).unwrap();
    assert_eq!(laptop.snapshot().role, Some(Role::Member));
}

#[test]
fn the_cache_spares_fetching_the_log_again_and_a_shortened_log_is_refused() {
    let dir = crate::test_dir::TempDir::new();
    let (relay, mut admin) = activated();
    let (r, _) = admin.with(&relay, Some(dir.path()), none(), |s, l, c| {
        ledger::refresh(s, l, c)
    });
    r.unwrap();
    // Nothing new: written once the head changes; force one entry.
    admin
        .with(&relay, Some(dir.path()), none(), |s, l, c| {
            let settings = Settings::default();
            ledger::act(s, l, c, Action::SetSettings { settings }, None)
        })
        .0
        .unwrap();
    let file = ledger::cache_path(dir.path(), &relay.borrow().fingerprint());
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // A new window loads the cache and fetches no log page.
    admin.slot = Slot::default();
    let (r, requests) = admin.with(&relay, Some(dir.path()), none(), |s, l, c| {
        ledger::refresh(s, l, c)
    });
    r.unwrap();
    assert!(!requests.contains(&"log"), "{requests:?}");
    assert_eq!(admin.slot.ledger.as_ref().unwrap().state().next_seq(), 3);
    // Without the cache, a relay that shows a shorter log is refused (the pinned head).
    std::fs::remove_file(&file).unwrap();
    admin.slot = Slot::default();
    relay.borrow_mut().log.pop();
    let r = {
        let mut r = relay.borrow_mut();
        let entries = r.log.clone();
        r.state = patina_link::team::verify_chain(&r.key(), &entries).unwrap();
        drop(r);
        admin.with(&relay, Some(dir.path()), none(), |s, l, c| {
            ledger::refresh(s, l, c)
        })
    };
    assert_eq!(r.0, Err(Problem::Rollback));
}

/// P29 bug hunt A, L2: the cache file's header comes on top of the entries the relay caps
/// (Σ(4 + entry) ≤ its `MAX_LOG_BYTES`), so the read cap is the header plus a full log: a log
/// at the relay's cap still loads instead of being fetched again on every start.
#[test]
fn a_cache_of_a_log_at_the_relays_cap_still_loads() {
    let dir = crate::test_dir::TempDir::new();
    let (relay, mut admin) = activated();
    admin
        .with(&relay, Some(dir.path()), none(), |s, l, c| {
            let settings = Settings::default();
            ledger::act(s, l, c, Action::SetSettings { settings }, None)
        })
        .0
        .unwrap();
    let file = ledger::cache_path(dir.path(), &relay.borrow().fingerprint());
    let len = std::fs::metadata(&file).unwrap().len();
    // The entries take what the relay counts against its cap; the header comes on top.
    let body: u64 = relay
        .borrow()
        .log
        .iter()
        .map(|e| 4 + e.encode().len() as u64)
        .sum();
    assert_eq!(len, ledger::CACHE_HEADER_LEN + body);
    assert_eq!(
        ledger::MAX_CACHE_BYTES,
        ledger::CACHE_HEADER_LEN + patina_relay::teamstore::MAX_LOG_BYTES
    );
    let key = relay.borrow().key();
    // A cap of the entries' size alone cuts the last entry off, and the whole cache fails.
    assert!(ledger::read_cache(&file, &key, body).is_none());
    let loaded = ledger::read_cache(&file, &key, ledger::CACHE_HEADER_LEN + body).expect("loads");
    assert_eq!(loaded.state().head(), relay.borrow().state.head());
}

#[test]
fn the_admin_code_is_read_in_any_case_with_spaces_and_dashes() {
    let code = AdminCode::generate().unwrap();
    let mut page = page::State {
        open: Some("home".into()),
        ..page::State::default()
    };
    let typed = format!(" {} ", code.display().to_lowercase().replace('-', " - "));
    page.update(Msg::Code(Zeroizing::new(typed)));
    assert_eq!(
        page.update(Msg::Activate),
        Some(PageRequest::Activate {
            relay: "home".into(),
            code: Zeroizing::new(code.as_str().to_owned()),
        })
    );
    assert!(page.code.is_empty(), "the typed code is wiped");
    page.update(Msg::Code(Zeroizing::new("ABCDE-FGHJK".into())));
    assert_eq!(page.update(Msg::Activate), None);
    assert!(page.input_error.is_some());
    // Without an open relay nothing is sent.
    page.open = None;
    page.update(Msg::Code(Zeroizing::new(code.as_str().into())));
    assert_eq!(page.update(Msg::Activate), None);
}

#[test]
fn the_management_part_is_shown_to_admins_and_approvers_only() {
    use patina_link::team::wire::Membership as M;
    let shown = |role: Option<Role>, membership: M| {
        let snap = Snapshot {
            known: true,
            team: true,
            role,
            membership: Some(membership),
            ..Snapshot::default()
        };
        let page = page::State {
            open: Some("home".into()),
            snapshots: [("home".to_owned(), snap)].into(),
            ..page::State::default()
        };
        crate::present_view::start_recording();
        let _ = page::section_of(&page);
        crate::present_view::take_shown()
    };
    let has = |texts: &[String], t: &str| texts.iter().any(|s| s == t);
    let admin = shown(Some(Role::Admin), M::Active);
    assert!(
        has(&admin, "Devices") && has(&admin, "Waiting for approval"),
        "{admin:?}"
    );
    let approver = shown(Some(Role::Approver), M::Active);
    assert!(has(&approver, "Devices"));
    for (role, m) in [
        (Some(Role::Member), M::Active),
        (Some(Role::Admin), M::Blocked),
        (None, M::Pending),
        (None, M::None),
    ] {
        let texts = shown(role, m);
        assert!(!has(&texts, "Devices"), "{role:?} {m:?}: {texts:?}");
    }
    // No section without an open relay.
    assert!(page::section_of(&page::State::default()).is_none());
}

#[test]
fn names_and_ids_are_hidden_in_presentation_mode() {
    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop-of-Jo");
    admin.sync(&relay).unwrap();
    let snap = admin.snapshot();
    let me = snap.me.clone();
    let page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), snap)].into(),
        ..page::State::default()
    };
    let shown = |page: &page::State| {
        crate::present_view::start_recording();
        let _ = page::section_of(page);
        crate::present_view::take_shown().join("\n")
    };
    let plain = shown(&page);
    assert!(
        plain.contains("Laptop-of-Jo") && plain.contains(&me),
        "{plain}"
    );
    let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    let presenting = shown(&page);
    crate::present_view::set(None);
    assert!(!presenting.contains("Laptop-of-Jo"), "{presenting}");
    assert!(!presenting.contains(&me), "{presenting}");
    let _ = &mut laptop;
}

#[test]
fn team_items_round_trip_and_refuse_unknown_lines() {
    use super::keys::TeamItem;
    let item = TeamItem {
        genesis: Some([1; 48]),
        head: Some((7, [2; 48])),
        storage_seed: Some(Zeroizing::new([3; 32])),
    };
    let back = TeamItem::from_text(&item.to_text()).unwrap();
    assert!(back == item);
    assert!(TeamItem::from_text("genesis=00\n").is_none());
    assert!(TeamItem::from_text("other=1\n").is_none());
    assert!(!format!("{item:?}").contains("0303"));
    assert_eq!(page::time_text(0), "1970-01-01 00:00");
    assert_eq!(
        page::time_text(1_767_225_600 + 3600 + 120),
        "2026-01-01 01:02"
    );
}

/// Runs one job of `manager` to its end, as the window does off the UI thread.
fn run_job(
    manager: &mut super::app::Manager,
    entry: &crate::remote::paths::relays::Relay,
    store: &std::sync::Arc<crate::remote::paths::access::MemoryStore>,
    job: super::app::Job,
) -> Snapshot {
    let store: std::sync::Arc<dyn crate::remote::paths::access::AccessStore> = store.clone();
    let (work, _) = manager.start(entry.clone(), store, job).expect("not busy");
    let (name, returned) = work();
    manager.finished(&name, &returned);
    manager.snapshot(&name)
}

#[test]
fn management_works_against_the_real_relay() {
    use super::app::{Job, Manager};
    use crate::remote::paths::access::MemoryStore;
    use crate::remote::paths::relay::tests::{join, start};
    use crate::remote::paths::relays::Mode;
    use std::sync::Arc;

    let relay = start("tls");
    let entry = relay.entry("home", Mode::Tls);
    let admin_store = Arc::new(MemoryStore::default());
    join(&relay, &entry, &admin_store);
    let mut admin = Manager::default();
    // Before activation: no team, nothing to manage.
    let snap = run_job(&mut admin, &entry, &admin_store, Job::Sync);
    assert!(snap.known && !snap.team, "{snap:?}");
    let code = relay.admin_code().to_lowercase();
    let snap = run_job(&mut admin, &entry, &admin_store, Job::Activate(code.into()));
    assert_eq!(snap.error, None);
    assert!(snap.admin(), "{snap:?}");
    assert_eq!(snap.log.len(), 2, "genesis and the storage key");

    // A device that joins now waits for an approval.
    let laptop_store = Arc::new(MemoryStore::default());
    join(&relay, &entry, &laptop_store);
    let mut laptop = Manager::default();
    let snap = run_job(&mut laptop, &entry, &laptop_store, Job::Sync);
    assert_eq!(snap.membership, Some(Membership::Pending), "{snap:?}");
    let snap = run_job(&mut admin, &entry, &admin_store, Job::Sync);
    assert_eq!(snap.pending.len(), 1, "{snap:?}");
    let member = snap.pending[0].id;
    let approve = Action::Approve {
        member,
        name: "Laptop".into(),
    };
    let snap = run_job(&mut admin, &entry, &admin_store, Job::Act(approve));
    assert_eq!(snap.error, None);
    assert!(snap.pending.is_empty());
    let snap = run_job(&mut laptop, &entry, &laptop_store, Job::Sync);
    assert_eq!(snap.error, None);
    assert_eq!(snap.membership, Some(Membership::Active));
    assert!(!snap.manages());

    // An invitation made here redeems at the relay.
    let job = Job::Invite {
        name: "Phone".into(),
        uses: 1,
        days: 1,
    };
    let snap = run_job(&mut admin, &entry, &admin_store, job);
    assert_eq!(snap.error, None);
    assert_eq!(snap.invites.len(), 1);
    let line = snap.invitation.expect("the line is shown once").0;
    let invite = crate::remote::paths::relays::parse_invite(&line).expect("a valid line");
    assert_eq!(invite.fingerprint, entry.fingerprint);
    use crate::remote::paths::client::Connector as _;
    crate::remote::paths::relay::RelayConnector
        .redeem(&entry, &invite.code)
        .unwrap();
    // The next job forgets the line.
    let snap = run_job(&mut admin, &entry, &admin_store, Job::Sync);
    assert!(snap.invitation.is_none());
}

#[test]
fn a_typed_admin_code_never_goes_to_another_relay() {
    let mut page = page::State::default();
    page.update(Msg::Open("a".into()));
    page.update(Msg::ShowActivate(true));
    page.update(Msg::Code(Zeroizing::new("x".repeat(25))));
    page.update(Msg::Open("b".into()));
    assert!(page.code.is_empty());
    page.update(Msg::Code(Zeroizing::new("x".repeat(25))));
    page.update(Msg::ShowActivate(false));
    assert!(page.code.is_empty());
}

/// Approves `device` (waiting as `name`) by `admin` through the page, as a click does.
fn approve_through_the_page(relay: &Rc<RefCell<FakeRelay>>, admin: &mut Device, device: &Device) {
    admin.sync(relay).unwrap();
    let mut page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), admin.snapshot())].into(),
        ..page::State::default()
    };
    let Some(PageRequest::Act { action, .. }) = page.update(Msg::Approve(device.id())) else {
        panic!("no request");
    };
    admin.act(relay, action).unwrap();
}

/// Runs a click on a switch of the page (`snap`: what the page showed) as the job does.
fn switch(
    device: &mut Device,
    relay: &Rc<RefCell<FakeRelay>>,
    snap: Snapshot,
    msg: Msg,
    hook: Hook,
) -> (Result<(), Problem>, Vec<&'static str>) {
    let mut page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), snap)].into(),
        ..page::State::default()
    };
    let Some(PageRequest::Toggle { toggle, on, .. }) = page.update(msg) else {
        panic!("no toggle request");
    };
    device.with(relay, None, hook, |s, l, c| {
        ledger::act_on_state(s, l, c, &|state| toggle.action(state, on))
    })
}

#[test]
fn switching_a_feature_of_a_blocked_member_keeps_its_other_features() {
    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    laptop.sync(&relay).unwrap();
    approve_through_the_page(&relay, &mut admin, &laptop);
    let id = laptop.id();
    for action in [
        Action::SetFeatures {
            member: Some(id),
            features: Some(Features::REMOTE | Features::SHARE_STORAGE),
        },
        Action::Block { member: id },
    ] {
        admin.act(&relay, action).unwrap();
    }
    let snap = admin.snapshot();
    let (result, _) = switch(
        &mut admin,
        &relay,
        snap,
        Msg::Feature(Some(id), Features::SHARE_SESSION, true),
        none(),
    );
    result.unwrap();
    let member = admin.snapshot().members.into_iter().find(|m| m.id == id);
    assert_eq!(member.unwrap().features, Some(Features::ALL));
}

/// A switch clicked on a page synced before another admin changed other settings keeps those
/// changes: the action is made from the state it is signed on, also after a `Stale` answer.
#[test]
fn a_switch_keeps_what_another_admin_changed_meanwhile() {
    let (relay, mut admin) = activated();
    let other_admin = admin.key.clone();
    let shown = admin.snapshot();
    assert_eq!(shown.settings.default_features, Features::ALL);
    assert!(!shown.settings.members_can_approve);
    // Another admin changes the default features after the page was synced …
    relay.borrow_mut().act_as(
        &other_admin,
        Action::SetSettings {
            settings: Settings {
                default_features: Features::REMOTE,
                ..Settings::default()
            },
        },
    );
    // … and once more right before this device's Append arrives (`Stale`).
    let mut first = true;
    let hook: Hook = Box::new(move |relay, request| {
        if matches!(request, Request::Append { .. }) && first {
            first = false;
            relay.act_as(
                &other_admin,
                Action::SetSettings {
                    settings: Settings {
                        default_features: Features::REMOTE | Features::SHARE_STORAGE,
                        ..Settings::default()
                    },
                },
            );
        }
        None
    });
    let msg = Msg::Setting(page::SettingKey::MembersCanApprove, true);
    let (result, requests) = switch(&mut admin, &relay, shown.clone(), msg, hook);
    result.unwrap();
    assert_eq!(requests.iter().filter(|r| **r == "append").count(), 2);
    let settings = admin.snapshot().settings;
    assert!(settings.members_can_approve);
    assert_eq!(
        settings.default_features,
        Features::REMOTE | Features::SHARE_STORAGE,
        "the other admin's change stays"
    );
    // A feature switch of the default set changes only its own bit.
    let msg = Msg::Feature(None, Features::SHARE_SESSION, true);
    let (result, _) = switch(&mut admin, &relay, shown, msg, none());
    result.unwrap();
    assert_eq!(admin.snapshot().settings.default_features, Features::ALL);
    assert!(admin.snapshot().settings.members_can_approve);
}

/// When the switched field itself changed meanwhile, nothing is signed over it: the job stops
/// and the page says so.
#[test]
fn a_switch_whose_field_changed_meanwhile_signs_nothing() {
    let (relay, mut admin) = activated();
    let other_admin = admin.key.clone();
    let shown = admin.snapshot();
    // Another admin already switched it before this device's click was signed.
    relay.borrow_mut().act_as(
        &other_admin,
        Action::SetSettings {
            settings: Settings {
                members_can_approve: true,
                default_features: Features::ALL,
                ..Settings::default()
            },
        },
    );
    let before = relay.borrow().log.len();
    let msg = Msg::Setting(page::SettingKey::MembersCanApprove, true);
    let (result, requests) = switch(&mut admin, &relay, shown.clone(), msg, none());
    assert_eq!(result, Err(Problem::Changed));
    assert!(!requests.contains(&"append"), "{requests:?}");
    assert_eq!(relay.borrow().log.len(), before);
    // The page shows the new state and why nothing happened.
    assert!(admin.snapshot().settings.members_can_approve);
    // Also when it changes between this device's sync and its Append (after `Stale`).
    let mut first = true;
    let hook: Hook = Box::new(move |relay, request| {
        if matches!(request, Request::Append { .. }) && first {
            first = false;
            relay.act_as(
                &other_admin,
                Action::SetFeatures {
                    member: None,
                    features: Some(Features::REMOTE),
                },
            );
        }
        None
    });
    let shown = admin.snapshot();
    let msg = Msg::Feature(None, Features::SHARE_STORAGE, false);
    let (result, requests) = switch(&mut admin, &relay, shown, msg, hook);
    assert_eq!(result, Err(Problem::Changed));
    assert_eq!(requests.iter().filter(|r| **r == "append").count(), 1);
    assert_eq!(admin.snapshot().settings.default_features, Features::REMOTE);
    assert!(!Problem::Changed.message().is_empty());
}

/// "Every member may approve devices" works in Patina: a Member then sees the waiting devices
/// and can approve them, and still nothing else of the management part.
#[test]
fn a_member_sees_the_queue_when_every_member_may_approve() {
    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    laptop.sync(&relay).unwrap();
    approve_through_the_page(&relay, &mut admin, &laptop);
    let mut phone = Device::new();
    wait(&relay, &phone, "Phone");
    phone.sync(&relay).unwrap();
    laptop.sync(&relay).unwrap();
    let rendered = |snap: &Snapshot| {
        let state = page::State {
            open: Some("home".into()),
            snapshots: [("home".to_owned(), snap.clone())].into(),
            ..page::State::default()
        };
        crate::present_view::start_recording();
        let _ = page::section_of(&state);
        crate::present_view::take_shown().join("\n")
    };
    let snap = laptop.snapshot();
    assert!(!snap.approves() && !snap.manages(), "{snap:?}");
    assert!(snap.pending.is_empty());
    assert!(!rendered(&snap).contains("Waiting for approval"));
    // The admin lets every member approve (through the page's switch).
    let shown = admin.snapshot();
    let msg = Msg::Setting(page::SettingKey::MembersCanApprove, true);
    switch(&mut admin, &relay, shown, msg, none()).0.unwrap();
    laptop.sync(&relay).unwrap();
    let snap = laptop.snapshot();
    assert!(snap.approves() && !snap.manages(), "{snap:?}");
    assert_eq!(snap.pending.len(), 1);
    let shown = rendered(&snap);
    assert!(shown.contains("Waiting for approval"), "{shown}");
    assert!(shown.contains("Phone"), "{shown}");
    for hidden in ["Devices", "Invitations", "Log (verified, newest first)"] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
    // The member approves through the page.
    approve_through_the_page(&relay, &mut laptop, &phone);
    phone.sync(&relay).unwrap();
    assert_eq!(phone.snapshot().membership, Some(Membership::Active));
    // Switched off again: the member sees no queue any more.
    let shown = admin.snapshot();
    let msg = Msg::Setting(page::SettingKey::MembersCanApprove, false);
    switch(&mut admin, &relay, shown, msg, none()).0.unwrap();
    laptop.sync(&relay).unwrap();
    assert!(!laptop.snapshot().approves());
}

/// A waiting device without a usable name is approved under its short fingerprint: the name is
/// signed into the log every member reads, so it must read the same in every language. (The
/// wire refuses such names, so the queue row is made by hand here.)
#[test]
fn an_unnamed_device_is_approved_under_its_short_fingerprint() {
    use super::view::PendingRow;
    let (relay, mut admin) = activated();
    for name in ["", " padded "] {
        let device = Device::new();
        admin.sync(&relay).unwrap();
        let mut snap = admin.snapshot();
        snap.pending = vec![PendingRow {
            id: device.id(),
            short: device.id().short(),
            name: name.into(),
            since: now(),
        }];
        let mut page = page::State {
            open: Some("home".into()),
            snapshots: [("home".to_owned(), snap)].into(),
            ..page::State::default()
        };
        crate::i18n::set_language(crate::i18n::Lang::De);
        let request = page.update(Msg::Approve(device.id()));
        crate::i18n::set_language(crate::i18n::Lang::En);
        let Some(PageRequest::Act { action, .. }) = request else {
            panic!("no request");
        };
        assert_eq!(
            action,
            Action::Approve {
                member: device.id(),
                name: device.id().short(),
            }
        );
        admin.act(&relay, action).unwrap();
        let state = relay.borrow().state.clone();
        assert_eq!(
            state.member(&device.id()).unwrap().name,
            device.id().short()
        );
        // Named by its fingerprint once, not twice.
        let who = super::view::who(&state, &device.id(), None);
        assert_eq!(who, device.id().short());
    }
}

/// A relay removed while its job runs and added again at once (same name, or same relay under
/// another name) waits until the old job is back and its data is deleted; then it starts
/// clean. The old job's slot never lands in it, and the deletion never hits the new relay's
/// data, because no job of the new relay could write any before.
#[test]
fn a_relay_added_again_while_its_old_job_runs_waits_and_starts_clean() {
    use super::app::{Finished, Job, Manager};
    use crate::remote::paths::access::{AccessStore, MemoryStore};
    use std::sync::Arc;
    let keys = Arc::new(MemoryKeys::default());
    let mut manager = Manager::default();
    manager.keys = keys.clone();
    let entry = crate::remote::paths::relays::tests::relay("home");
    let store: Arc<dyn AccessStore> = Arc::new(MemoryStore::default());
    let (old, _) = manager
        .start(entry.clone(), Arc::clone(&store), Job::Sync)
        .unwrap();
    let (cleanup, removal) = manager.forget(&entry);
    cleanup();
    // The removal's own deletion is done (it holds the relay until then as well).
    manager.cleaned(removal);
    // The old job still writes the removed relay's pins meanwhile.
    let pins = super::keys::TeamItem {
        genesis: Some([7; 48]),
        ..Default::default()
    };
    keys.set(&entry.fingerprint, &pins).unwrap();
    // Added again: no job starts while the old one runs, and the page shows it as busy.
    let mut renamed = entry.clone();
    renamed.name = "home-2".into();
    for again in [&entry, &renamed] {
        assert!(manager
            .start(again.clone(), Arc::clone(&store), Job::Sync)
            .is_none());
    }
    assert!(manager.snapshot("home").busy);
    assert!(manager.busy(&entry) && manager.busy(&renamed));
    let (name, returned) = old();
    let Finished::Removed { token, fingerprint } = manager.finished(&name, &returned) else {
        panic!("not removed");
    };
    assert!(
        manager.slot("home").is_none(),
        "the old slot does not come back"
    );
    // Until the deletion is done, still nothing starts.
    assert!(manager
        .start(entry.clone(), Arc::clone(&store), Job::Sync)
        .is_none());
    manager.cleanup(fingerprint)();
    assert!(keys.get(&entry.fingerprint, false).unwrap() == Default::default());
    manager.cleaned(token);
    assert!(!manager.busy(&entry) && !manager.busy(&renamed));
    let (work, _) = manager
        .start(entry.clone(), Arc::clone(&store), Job::Sync)
        .expect("starts after the deletion");
    let (name, returned) = work();
    assert_eq!(manager.finished(&name, &returned), Finished::Done);
    let snap = manager.snapshot("home");
    assert!(!snap.busy);
    assert_eq!(snap.error, Some(LinkError::NoAccessKey.message()));

    // A job that died comes back as its `lost` message: the relay is usable again. That
    // message, or any other job's, never ends a later job of the relay.
    let (_dead, lost) = manager
        .start(entry.clone(), Arc::clone(&store), Job::Sync)
        .unwrap();
    assert_eq!(manager.finished(&lost.0, &lost.1), Finished::Done);
    assert!(!manager.busy(&entry));
    assert_eq!(
        manager.snapshot("home").error,
        None,
        "no older job's problem"
    );
    let (work, _) = manager
        .start(entry.clone(), Arc::clone(&store), Job::Sync)
        .unwrap();
    assert_eq!(manager.finished(&lost.0, &lost.1), Finished::Unknown);
    assert!(manager.busy(&entry), "a stale token ends nothing");
    let (name, returned) = work();
    assert_eq!(manager.finished(&name, &returned), Finished::Done);
    assert!(!manager.busy(&entry));
}

/// The window's wiring of the above: removing a relay while its job runs drops its library
/// state at once; the relay added again stays held until the old job is back and both
/// deletions (the removal's and the one after the old job) reported done; then it starts.
#[test]
fn removing_a_relay_in_the_window_holds_it_until_every_deletion_is_done() {
    use super::app::Job;
    use crate::remote::paths::app::Msg as PathsMsg;
    use crate::remote::paths::page::Request as PathsRequest;
    use std::sync::Arc;
    let dir = crate::test_dir::TempDir::new();
    let home = dir.path().join("a");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = crate::test_env::app_with_config(&home);
    app.open_settings();
    // Nothing of this test touches files of the team cache.
    app.remote_paths.team.cache = None;
    let entry = crate::remote::paths::relays::tests::relay("home");
    app.remote_paths.paths.relays.push(entry.clone());
    app.library
        .relay
        .set_library("home", super::share::Library::default());
    let store = Arc::clone(&app.remote_paths.store);
    let (old, _) = app
        .remote_paths
        .team
        .start(entry.clone(), Arc::clone(&store), Job::Sync)
        .unwrap();
    let _ = app.remote_paths_request(PathsRequest::Remove("home".into()));
    assert!(
        !app.library.relay.knows("home"),
        "its library state is gone"
    );
    let removal = app.remote_paths.team.cleaning_tokens();
    assert_eq!(removal.len(), 1);
    // Added again at once: held.
    app.remote_paths.paths.relays.push(entry.clone());
    let start = |app: &mut crate::App| {
        app.remote_paths
            .team
            .start(entry.clone(), Arc::clone(&store), Job::Sync)
            .is_some()
    };
    assert!(!start(&mut app));
    assert!(app.remote_paths.team.busy(&entry));
    // The old job comes back: nothing of it lands anywhere; its deletion starts.
    let _ = app.remote_paths_message(PathsMsg::Team(old()));
    assert!(app.remote_paths.team.slot("home").is_none());
    assert!(!app.library.relay.knows("home"));
    let tokens = app.remote_paths.team.cleaning_tokens();
    assert_eq!(tokens.len(), 2);
    let after_job = *tokens.iter().find(|t| !removal.contains(t)).unwrap();
    let _ = app.remote_paths_message(PathsMsg::TeamCleaned(after_job));
    assert!(!start(&mut app), "the removal's deletion is not done yet");
    let removed = PathsMsg::Removed(removal[0], Ok("removed".into()));
    let _ = app.remote_paths_message(removed);
    assert!(!app.remote_paths.team.busy(&entry));
    assert!(start(&mut app));
}

/// A removal never deletes an access key stored after it started: while a relay is being
/// removed, adding it again (invitation line or by hand) is refused with a message, and while
/// its redeem runs, it is not removed.
#[test]
fn a_relay_is_not_added_while_it_is_removed_nor_removed_while_it_is_added() {
    use crate::remote::paths::app::Msg as PathsMsg;
    use crate::remote::paths::page::Request as PathsRequest;
    use crate::remote::paths::relays::tests::FP;
    use zeroize::Zeroizing;
    let dir = crate::test_dir::TempDir::new();
    let home = dir.path().join("a");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = crate::test_env::app_with_config(&home);
    app.open_settings();
    app.remote_paths.team.cache = None;
    let entry = crate::remote::paths::relays::tests::relay("home");
    app.remote_paths.paths.relays.push(entry.clone());
    let line = Zeroizing::new(format!(
        "patina-relay://relay.example.org:7443?mode=tls&fp={FP}&code=abcd-efgh-ijkm-npqr-stuv-wxyz-2345-6789"
    ));
    // The Remove task has not run yet (its deletion is pending).
    let _ = app.remote_paths_request(PathsRequest::Remove("home".into()));
    assert!(app.remote_paths.team.removing(&entry.fingerprint));
    let removal = app.remote_paths.team.cleaning_tokens();
    // Adding it again now starts no redeem (nothing could store a key the removal deletes).
    let _ = app.remote_paths_request(PathsRequest::AddInvite(line.clone()));
    assert!(app.remote_paths.adding.is_empty());
    // Once the removal is done, the add starts (its task is not run here).
    let _ = app.remote_paths_message(PathsMsg::Removed(removal[0], Ok("removed".into())));
    assert!(!app.remote_paths.team.removing(&entry.fingerprint));
    let _ = app.remote_paths_request(PathsRequest::AddInvite(line));
    assert_eq!(app.remote_paths.adding, vec![entry.fingerprint.clone()]);
    // While its redeem runs, the relay (listed from before, say) is not removed.
    app.remote_paths.paths.relays.push(entry.clone());
    let _ = app.remote_paths_request(PathsRequest::Remove("home".into()));
    assert!(app.remote_paths.paths.relay("home").is_some());
    assert!(!app.remote_paths.team.removing(&entry.fingerprint));
    // The redeem ended: removing works again.
    let ended = PathsMsg::Redeemed(entry.fingerprint.clone(), Err("refused".into()));
    let _ = app.remote_paths_message(ended);
    assert!(app.remote_paths.adding.is_empty());
    let _ = app.remote_paths_request(PathsRequest::Remove("home".into()));
    assert!(app.remote_paths.paths.relay("home").is_none());
    assert!(app.remote_paths.team.removing(&entry.fingerprint));
}

/// A job that a limit cut short never ends `Ok`, also when the job itself went on and ended
/// `Ok` (a sharing job tells a failed step as a notice), and it says which limit.
#[test]
fn a_job_cut_by_a_limit_is_never_ok() {
    use super::app::limited;
    use super::transport::Limit;
    assert_eq!(limited(Ok(()), None), Ok(()));
    assert_eq!(limited(Err(Problem::Stale), None), Err(Problem::Stale));
    for limit in [Limit::Deadline, Limit::LogBytes] {
        assert_eq!(limited(Ok(()), Some(limit)), Err(Problem::Limit(limit)));
        let cut = Err(Problem::Link(LinkError::Io("stopped".into())));
        assert_eq!(limited(cut, Some(limit)), Err(Problem::Limit(limit)));
    }
}

#[test]
fn a_relay_removed_while_its_job_runs_does_not_come_back() {
    use super::app::Finished;
    use crate::remote::paths::access::MemoryStore;
    use std::sync::Arc;
    let mut manager = super::app::Manager::default();
    let entry = crate::remote::paths::relays::tests::relay("home");
    let store: Arc<dyn crate::remote::paths::access::AccessStore> =
        Arc::new(MemoryStore::default());
    let (work, _) = manager
        .start(entry.clone(), Arc::clone(&store), super::app::Job::Sync)
        .unwrap();
    assert!(manager.snapshot("home").busy);
    // A second click while it runs does nothing.
    assert!(manager
        .start(entry.clone(), Arc::clone(&store), super::app::Job::Sync)
        .is_none());
    let (_cleanup, removal) = manager.forget(&entry);
    // No access key: the job ends at once, without any connection.
    let (name, returned) = work();
    let Finished::Removed { token, fingerprint } = manager.finished(&name, &returned) else {
        panic!("not removed");
    };
    assert_eq!(fingerprint, entry.fingerprint);
    assert!(manager.slot("home").is_none());
    manager.cleaned(token);
    // Held until the removal's own deletion is done too.
    assert!(manager
        .start(entry.clone(), Arc::clone(&store), super::app::Job::Sync)
        .is_none());
    manager.cleaned(removal);
    // A job that comes back normally keeps its slot (and its problem).
    let (work, _) = manager
        .start(entry.clone(), store, super::app::Job::Sync)
        .unwrap();
    let (name, returned) = work();
    assert_eq!(manager.finished(&name, &returned), Finished::Done);
    let snap = manager.snapshot("home");
    assert!(!snap.busy);
    assert_eq!(snap.error, Some(LinkError::NoAccessKey.message()));
}

#[test]
fn the_policy_takes_the_management_of_a_relay_away_from_every_role() {
    let (_relay, admin) = activated();
    let snap = admin.snapshot();
    // Roles: what the catalogue gives them, nothing the log does not give.
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    assert!(snap.manages() && snap.admin() && snap.approves());
    // The keys `[remote] enabled = false` makes: no relay right at all.
    crate::policy::set_policy_for_test(crate::policy::Policy::rules("deny = [\"relay.*\"]"));
    assert!(!snap.manages() && !snap.admin() && !snap.approves());
    // One right: the admin may manage, but not remove or change roles.
    crate::policy::set_policy_for_test(crate::policy::Policy::rules(
        "deny = [\"relay.admin.settings\"]",
    ));
    assert!(snap.manages() && !snap.admin());
    crate::policy::set_policy_for_test(crate::policy::Policy::rules("deny = [\"relay.approve\"]"));
    assert!(!snap.manages() && !snap.approves());
}
