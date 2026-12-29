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
    let work = manager.start(entry.clone(), store, job).expect("not busy");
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

#[test]
fn switching_a_feature_of_a_blocked_member_keeps_its_other_features() {
    use super::view::MemberRow;
    let id = MemberId([5; 32]);
    let row = MemberRow {
        id,
        short: id.short(),
        name: "Laptop".into(),
        role: Role::Member,
        status: patina_link::team::Status::Blocked,
        features: Some(Features::REMOTE | Features::SHARE_STORAGE),
        effective: Features::NONE,
        me: false,
        by_code: false,
        storage_key: false,
    };
    let snap = Snapshot {
        known: true,
        team: true,
        role: Some(Role::Admin),
        membership: Some(Membership::Active),
        members: vec![row],
        ..Snapshot::default()
    };
    let mut page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), snap)].into(),
        ..page::State::default()
    };
    assert_eq!(
        page.update(Msg::Feature(Some(id), Features::SHARE_SESSION, true)),
        Some(PageRequest::Act {
            relay: "home".into(),
            action: Action::SetFeatures {
                member: Some(id),
                features: Some(Features::ALL),
            },
        })
    );
}

#[test]
fn a_relay_removed_while_its_job_runs_does_not_come_back() {
    use crate::remote::paths::access::MemoryStore;
    use std::sync::Arc;
    let mut manager = super::app::Manager::default();
    let entry = crate::remote::paths::relays::tests::relay("home");
    let store: Arc<dyn crate::remote::paths::access::AccessStore> =
        Arc::new(MemoryStore::default());
    let work = manager
        .start(entry.clone(), Arc::clone(&store), super::app::Job::Sync)
        .unwrap();
    assert!(manager.snapshot("home").busy);
    // A second click while it runs does nothing.
    assert!(manager
        .start(entry.clone(), Arc::clone(&store), super::app::Job::Sync)
        .is_none());
    let _cleanup = manager.forget(&entry);
    // No access key: the job ends at once, without any connection.
    let (name, returned) = work();
    assert_eq!(
        manager.finished(&name, &returned),
        Some(entry.fingerprint.clone())
    );
    assert!(manager.slot("home").is_none());
    // A job that comes back normally keeps its slot (and its problem).
    let work = manager
        .start(entry.clone(), store, super::app::Job::Sync)
        .unwrap();
    let (name, returned) = work();
    assert_eq!(manager.finished(&name, &returned), None);
    let snap = manager.snapshot("home");
    assert!(!snap.busy);
    assert_eq!(snap.error, Some(LinkError::NoAccessKey.message()));
}
