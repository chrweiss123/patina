// SPDX-License-Identifier: GPL-3.0-or-later
//! The limits of a job (deadline, log bytes) against relays that stall or flood, `Throttled`
//! and `QuotaExceeded` on Append, the hint for an approved device without forwarding, and
//! "Remove member" on the page.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::super::ledger::MAX_THROTTLED;
use super::super::transport::{Bounded, Limit, JOB_DEADLINE, JOB_LOG_BYTES};
use super::super::view;
use super::*;

/// Runs `f` for `device` over a [`Bounded`] fake transport; returns its result and the limit
/// that was hit.
fn run<T>(
    device: &mut Device,
    relay: &Rc<RefCell<FakeRelay>>,
    hook: Hook,
    deadline: Instant,
    max_log: u64,
    f: impl FnOnce(&mut Slot, &mut dyn Transport, &Context) -> T,
) -> (T, Option<Limit>) {
    let fp = relay.borrow().fingerprint();
    let link = device.link(relay, hook);
    let mut bounded = Bounded::new(Box::new(link), deadline, max_log);
    let hit = bounded.hit_flag();
    let ctx = Context {
        relay: &fp,
        access_key: &device.key,
        keys: &device.keys,
        cache: None,
        now: now(),
        ask: true,
    };
    let out = f(&mut device.slot, &mut bounded, &ctx);
    (out, hit.get())
}

fn nothing_taken_over(device: &Device, relay: &Rc<RefCell<FakeRelay>>) {
    let fp = relay.borrow().fingerprint();
    assert_eq!(
        device.slot.ledger.as_ref().map_or(0, |l| l.entries().len()),
        0
    );
    let item = device.keys.get(&fp, false).unwrap();
    assert!(item.genesis.is_none() && item.head.is_none());
}

/// A transport whose every answer takes `delay` (each well within a per-request timeout).
struct Slow {
    key: VerifyingKey,
    delay: Duration,
}

impl Transport for Slow {
    fn relay_key(&self) -> &VerifyingKey {
        &self.key
    }

    fn request(&mut self, _: &Request) -> Result<Reply, LinkError> {
        std::thread::sleep(self.delay);
        let state = State::new(&self.key);
        Ok(Reply::Status(StatusReply::of(
            &state,
            &MemberId([0; 32]),
            false,
            0,
        )))
    }
}

#[test]
fn many_slow_answers_end_at_the_job_deadline() {
    let key = SigningKey::generate().unwrap().verifying_key();
    let slow = Slow {
        key,
        delay: Duration::from_millis(30),
    };
    let started = Instant::now();
    let mut link = Bounded::new(
        Box::new(slow),
        started + Duration::from_millis(200),
        JOB_LOG_BYTES,
    );
    let hit = link.hit_flag();
    let mut answered = 0;
    while link.request(&Request::Status).is_ok() {
        answered += 1;
        assert!(answered < 50, "no deadline");
    }
    assert_eq!(hit.get(), Some(Limit::Deadline));
    assert!(answered <= 7, "{answered}");
    // Once hit, every further request fails at once.
    let again = Instant::now();
    assert!(link.request(&Request::Status).is_err());
    assert!(again.elapsed() < Duration::from_millis(30));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(link.remaining(), Some(Duration::ZERO));
}

#[test]
fn a_relay_that_stalls_on_first_contact_is_stopped_and_nothing_is_taken_over() {
    let (relay, _admin) = activated();
    let mut fresh = Device::new();
    let hook: Hook = Box::new(|_, r| {
        if matches!(r, Request::GetLog { .. }) {
            std::thread::sleep(Duration::from_millis(300));
        }
        None
    });
    let started = Instant::now();
    let (result, hit) = run(
        &mut fresh,
        &relay,
        hook,
        started + Duration::from_millis(150),
        JOB_LOG_BYTES,
        |s, l, c| ledger::sync(s, l, c),
    );
    assert!(result.is_err());
    assert_eq!(hit, Some(Limit::Deadline));
    assert!(started.elapsed() < Duration::from_secs(3));
    nothing_taken_over(&fresh, &relay);
    // What the user reads (app::run turns the error into this problem).
    let text = Problem::Limit(Limit::Deadline).message();
    assert!(
        text.contains("did not finish in time") && text.contains("Nothing unverified"),
        "{text}"
    );
}

#[test]
fn a_log_bigger_than_one_job_is_fetched_over_several_jobs_and_progress_is_kept() {
    // Review finding 7: a first sync of a log over the per-job cap must not start from
    // scratch every time.
    let dir = crate::test_dir::TempDir::new();
    let (relay, admin) = activated();
    for i in 0..10 {
        let settings = Settings {
            approval_required: i % 2 == 0,
            ..Settings::default()
        };
        relay
            .borrow_mut()
            .act_as(&admin.key, Action::SetSettings { settings });
    }
    let total = relay.borrow().log.len() as u64;
    assert_eq!(total, 12);
    // The fake relay sends pages of two entries: room for two pages per job.
    let max_log: u64 = relay.borrow().log[..5]
        .iter()
        .map(|e| e.encode().len() as u64)
        .sum();
    let fp = relay.borrow().fingerprint();
    let mut fresh = Device::new();
    let mut jobs = 0;
    let mut kept = 0;
    loop {
        jobs += 1;
        assert!(jobs < 10, "no progress");
        // Every job in a new window: what it keeps comes from the cache.
        fresh.slot = Slot::default();
        let link = fresh.link(&relay, none());
        let mut bounded = Bounded::new(Box::new(link), Instant::now() + JOB_DEADLINE, max_log);
        let hit = bounded.hit_flag();
        let ctx = Context {
            relay: &fp,
            access_key: &fresh.key,
            keys: &fresh.keys,
            cache: Some(dir.path()),
            now: now(),
            ask: true,
        };
        let result = ledger::refresh(&mut fresh.slot, &mut bounded, &ctx);
        let have = fresh.slot.ledger.as_ref().unwrap().state().next_seq();
        let item = fresh.keys.get(&fp, false).unwrap();
        if result.is_ok() {
            assert_eq!(have, total);
            assert_eq!(item.head.map(|h| h.0), Some(total));
            break;
        }
        assert_eq!(hit.get(), Some(Limit::LogBytes));
        // Each stopped job kept what verified (at least a page more) and pinned it.
        assert!(have >= kept + 2, "{have} after {kept}");
        kept = have;
        assert_eq!(item.head.map(|h| h.0), Some(have));
        assert_eq!(item.genesis, Some(relay.borrow().log[0].hash()));
    }
    assert!(jobs >= 3, "{jobs}");
    // A new window loads the whole verified log from the cache and fetches no page.
    let (r, requests) = fresh.with(&relay, Some(dir.path()), none(), |s, l, c| {
        *s = Slot::default();
        ledger::refresh(s, l, c)
    });
    r.unwrap();
    assert!(!requests.contains(&"log"), "{requests:?}");
}

#[test]
fn a_fork_below_the_pinned_head_drops_the_partial_cache() {
    let dir = crate::test_dir::TempDir::new();
    let (relay, admin) = activated();
    for _ in 0..4 {
        relay.borrow_mut().act_as(
            &admin.key,
            Action::SetSettings {
                settings: Settings::default(),
            },
        );
    }
    let mut fresh = Device::new();
    fresh
        .with(&relay, Some(dir.path()), none(), |s, l, c| {
            ledger::refresh(s, l, c)
        })
        .0
        .unwrap();
    let fp = relay.borrow().fingerprint();
    let file = ledger::cache_path(dir.path(), &fp);
    // The cache is lost; the relay now shows another history after the genesis (a fork):
    // the device fetches a part of it, then reaches the pinned head and refuses.
    std::fs::remove_file(&file).unwrap();
    let forked: Vec<Entry> = {
        let r = relay.borrow();
        let mut other = FakeRelay {
            identity: r.identity.clone(),
            state: State::new(&r.key()),
            log: Vec::new(),
            code: None,
            pending: Vec::new(),
        };
        for e in &r.log[..2] {
            other.state.apply(e, ApplyContext::CLIENT).unwrap();
            other.log.push(e.clone());
        }
        for _ in 0..4 {
            let settings = Settings {
                members_can_approve: true,
                ..Settings::default()
            };
            other.act_as(&admin.key, Action::SetSettings { settings });
        }
        other.log
    };
    let hook: Hook = Box::new(move |_, r| match r {
        Request::GetLog { from_seq, .. } => {
            let from = *from_seq as usize;
            let entries: Vec<Entry> = forked.iter().skip(from).take(2).cloned().collect();
            let more = from + entries.len() < forked.len();
            Some(Reply::LogPage { entries, more })
        }
        _ => None,
    });
    fresh.slot = Slot::default();
    let (r, _) = fresh.with(&relay, Some(dir.path()), hook, |s, l, c| {
        ledger::refresh(s, l, c)
    });
    assert_eq!(r, Err(Problem::Rollback));
    assert_eq!(
        fresh.slot.ledger.as_ref().map_or(0, |l| l.entries().len()),
        0
    );
    assert!(!file.exists());
    // The pins stay; the honest log still verifies afterwards.
    fresh
        .with(&relay, Some(dir.path()), none(), |s, l, c| {
            ledger::refresh(s, l, c)
        })
        .0
        .unwrap();
}

#[test]
fn a_relay_that_floods_the_log_is_stopped_at_the_cap_and_nothing_is_taken_over() {
    let (relay, _admin) = activated();
    let mut fresh = Device::new();
    let (result, hit) = run(
        &mut fresh,
        &relay,
        none(),
        Instant::now() + JOB_DEADLINE,
        1000,
        |s, l, c| ledger::sync(s, l, c),
    );
    assert!(result.is_err());
    assert_eq!(hit, Some(Limit::LogBytes));
    nothing_taken_over(&fresh, &relay);
    // A relay that sends the same page again and again: the cap counts every page.
    let page: Vec<Entry> = relay.borrow().log.clone();
    let bytes: u64 = page.iter().map(|e| e.encode().len() as u64).sum();
    let flood: Hook = Box::new(move |_, r| match r {
        Request::GetLog { .. } => Some(Reply::LogPage {
            entries: page.clone(),
            more: true,
        }),
        _ => None,
    });
    let device = Device::new();
    let mut link = Bounded::new(
        Box::new(device.link(&relay, flood)),
        Instant::now() + JOB_DEADLINE,
        3 * bytes,
    );
    let hit = link.hit_flag();
    let get = Request::GetLog {
        from_seq: 0,
        max_bytes: 100 * 1024,
    };
    let mut pages = 0;
    while link.request(&get).is_ok() {
        pages += 1;
        assert!(pages < 100, "no cap");
    }
    assert_eq!(pages, 3);
    assert_eq!(hit.get(), Some(Limit::LogBytes));
    let text = Problem::Limit(Limit::LogBytes).message();
    assert!(
        text.contains(&(JOB_LOG_BYTES / (1024 * 1024)).to_string()),
        "{text}"
    );
}

/// An action that changes something on a fresh team.
fn allow_approving() -> Action {
    Action::SetSettings {
        settings: Settings {
            members_can_approve: true,
            default_features: Features::ALL,
            ..Settings::default()
        },
    }
}

/// A hook answering the first `times` Appends with `error` (`usize::MAX`: always); counts
/// every Append.
fn refuse_appends(error: ReplyError, times: usize, count: &Rc<Cell<usize>>) -> Hook {
    let count = Rc::clone(count);
    Box::new(move |_, r| {
        if !matches!(r, Request::Append { .. }) {
            return None;
        }
        count.set(count.get() + 1);
        (count.get() <= times).then_some(Reply::Error(error))
    })
}

#[test]
fn throttled_appends_are_tried_again_a_bounded_number_of_times_with_a_growing_wait() {
    let (relay, mut admin) = activated();
    let appends = Rc::new(Cell::new(0));
    let hook = refuse_appends(ReplyError::Throttled, usize::MAX, &appends);
    let started = Instant::now();
    let (result, hit) = run(
        &mut admin,
        &relay,
        hook,
        started + JOB_DEADLINE,
        JOB_LOG_BYTES,
        |s, l, c| ledger::act(s, l, c, allow_approving(), None),
    );
    assert_eq!(result, Err(Problem::Refused(ReplyError::Throttled)));
    assert_eq!(hit, None);
    assert_eq!(appends.get(), 1 + MAX_THROTTLED as usize);
    // Waited 20 ms, then 40 ms (the test values of 2 s and 4 s).
    assert!(started.elapsed() >= Duration::from_millis(60));
    // Throttled once, then accepted: done, signed again on the head.
    let appends = Rc::new(Cell::new(0));
    let hook = refuse_appends(ReplyError::Throttled, 1, &appends);
    let (result, _) = run(
        &mut admin,
        &relay,
        hook,
        Instant::now() + JOB_DEADLINE,
        JOB_LOG_BYTES,
        |s, l, c| ledger::act(s, l, c, allow_approving(), None),
    );
    assert_eq!(result, Ok(()));
    assert_eq!(appends.get(), 2);
    assert!(admin.snapshot().settings.members_can_approve);
}

#[test]
fn a_throttled_append_is_not_tried_again_past_the_job_deadline() {
    let (relay, mut admin) = activated();
    let appends = Rc::new(Cell::new(0));
    let count = Rc::clone(&appends);
    let started = Instant::now();
    let deadline = started + Duration::from_millis(400);
    // The first answer comes so late that the wait would not fit before the deadline.
    let hook: Hook = Box::new(move |_, r| {
        if !matches!(r, Request::Append { .. }) {
            return None;
        }
        count.set(count.get() + 1);
        let late = deadline - Duration::from_millis(15);
        std::thread::sleep(late.saturating_duration_since(Instant::now()));
        Some(Reply::Error(ReplyError::Throttled))
    });
    let (result, _) = run(
        &mut admin,
        &relay,
        hook,
        deadline,
        JOB_LOG_BYTES,
        |s, l, c| ledger::act(s, l, c, allow_approving(), None),
    );
    assert!(result.is_err());
    assert_eq!(appends.get(), 1);
    assert!(started.elapsed() < Duration::from_millis(400 + 200));
}

#[test]
fn quota_exceeded_on_append_is_shown_plainly_and_never_tried_again() {
    let (relay, mut admin) = activated();
    let appends = Rc::new(Cell::new(0));
    let hook = refuse_appends(ReplyError::QuotaExceeded, usize::MAX, &appends);
    let (result, hit) = run(
        &mut admin,
        &relay,
        hook,
        Instant::now() + JOB_DEADLINE,
        JOB_LOG_BYTES,
        |s, l, c| ledger::act(s, l, c, allow_approving(), None),
    );
    assert_eq!(result, Err(Problem::LogQuota));
    assert_eq!(hit, None);
    assert_eq!(appends.get(), 1);
    let text = Problem::LogQuota.message();
    assert!(
        text.contains("daily budget") && text.contains("does not try again"),
        "{text}"
    );
    // Also when a sync publishes the storage key of a newly approved device.
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    admin
        .act(
            &relay,
            Action::Approve {
                member: laptop.id(),
                name: "Laptop".into(),
            },
        )
        .unwrap();
    let appends = Rc::new(Cell::new(0));
    let hook = refuse_appends(ReplyError::QuotaExceeded, usize::MAX, &appends);
    let (result, _) = laptop.with(&relay, None, hook, |s, l, c| ledger::sync(s, l, c));
    assert_eq!(result, Err(Problem::LogQuota));
    assert_eq!(appends.get(), 1);
}

#[test]
fn an_approved_device_without_forwarding_features_is_told_so() {
    use crate::remote::paths::relay::{error, is_access_denied};
    use patina_link::relay::RelayError;
    use patina_relay::client::Error;

    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    admin
        .act(
            &relay,
            Action::Approve {
                member: laptop.id(),
                name: "Laptop".into(),
            },
        )
        .unwrap();
    laptop.sync(&relay).unwrap();
    let status = laptop.slot.status.clone().unwrap();
    // Approved devices get every feature by default.
    assert!(!view::forwarding_off(&status));
    for (features, off) in [
        (Features::NONE, true),
        (Features::SHARE_STORAGE, true),
        (Features::REMOTE, false),
        (Features::SHARE_SESSION, false),
    ] {
        admin
            .act(
                &relay,
                Action::SetFeatures {
                    member: Some(laptop.id()),
                    features: Some(features),
                },
            )
            .unwrap();
        laptop.sync(&relay).unwrap();
        let status = laptop.slot.status.clone().unwrap();
        assert_eq!(view::forwarding_off(&status), off, "{features:?}");
    }
    // Not Active (pending, blocked) or no team: the generic text stays.
    let mut other = status.clone();
    other.features = Features::NONE;
    other.membership = Membership::Pending;
    assert!(!view::forwarding_off(&other));
    other.membership = Membership::Active;
    other.team = false;
    assert!(!view::forwarding_off(&other));
    // The relay's AccessDenied: the generic text names both causes, the specific one replaces
    // it when the last sync said so.
    let denied = error(Error::Refused(RelayError::AccessDenied));
    assert!(is_access_denied(&denied));
    let generic = denied.message();
    assert!(
        !generic.contains("AccessDenied") && generic.contains("remote access or session sharing"),
        "{generic}"
    );
    assert!(!is_access_denied(&error(Error::Refused(
        RelayError::Blocked
    ))));
    assert_eq!(
        view::forwarding_off_text(),
        "Not connected: Your relay admin has not enabled remote access or session sharing for this device."
    );
}

fn row(id: u8, role: Role, status: patina_link::team::Status, me: bool) -> view::MemberRow {
    let id = MemberId([id; 32]);
    view::MemberRow {
        id,
        short: id.short(),
        name: format!("Device {}", id.short()),
        role,
        status,
        features: None,
        effective: Features::ALL,
        me,
        by_code: false,
        storage_key: true,
    }
}

fn viewer(role: Role, members: Vec<view::MemberRow>) -> Snapshot {
    Snapshot {
        known: true,
        team: true,
        role: Some(role),
        membership: Some(Membership::Active),
        members,
        ..Snapshot::default()
    }
}

#[test]
fn remove_is_offered_to_admins_only_and_never_for_the_last_admin_or_this_device() {
    use patina_link::team::Status::{Active, Blocked};
    let me = row(1, Role::Admin, Active, true);
    let other = row(2, Role::Admin, Active, false);
    let member = row(3, Role::Member, Active, false);
    let blocked = row(4, Role::Admin, Blocked, false);
    let snap = viewer(
        Role::Admin,
        vec![me.clone(), other.clone(), member.clone(), blocked.clone()],
    );
    assert!(!snap.may_remove(&me.id));
    assert!(snap.may_remove(&other.id) && snap.may_remove(&member.id));
    assert!(snap.may_remove(&blocked.id));
    // The last active Admin: nothing (also not when it is another device).
    let snap = viewer(
        Role::Admin,
        vec![other.clone(), member.clone(), blocked.clone()],
    );
    assert!(!snap.may_remove(&other.id));
    assert!(snap.may_remove(&member.id));
    let mut page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), snap)].into(),
        ..page::State::default()
    };
    assert_eq!(page.update(Msg::Remove(other.id)), None);
    assert_eq!(page.confirm_remove, None);
    // Approvers and members: never.
    let snap = viewer(Role::Approver, vec![me.clone(), member.clone()]);
    assert!(!snap.may_remove(&member.id));
    assert!(!snap.may_remove(&MemberId([9; 32])));
}

#[test]
fn an_admin_removes_a_member_after_a_confirmation_that_says_it_is_final() {
    let (relay, mut admin) = activated();
    let mut laptop = Device::new();
    wait(&relay, &laptop, "Laptop");
    admin
        .act(
            &relay,
            Action::Approve {
                member: laptop.id(),
                name: "Laptop".into(),
            },
        )
        .unwrap();
    let snap = admin.snapshot();
    assert!(snap.may_remove(&laptop.id()) && !snap.may_remove(&admin.id()));
    let mut page = page::State {
        open: Some("home".into()),
        snapshots: [("home".to_owned(), snap)].into(),
        ..page::State::default()
    };
    // The first click only asks.
    assert_eq!(page.update(Msg::Remove(laptop.id())), None);
    assert_eq!(page.confirm_remove, Some(laptop.id()));
    crate::present_view::start_recording();
    let _ = page::section_of(&page);
    let shown = crate::present_view::take_shown().join("\n");
    assert!(
        shown.contains("Remove Laptop for good? This is final and cannot be undone.")
            && shown.contains("keeps everything it has already downloaded"),
        "{shown}"
    );
    // Cancel forgets it; opening another relay too.
    assert_eq!(page.update(Msg::ConfirmRemove(false)), None);
    assert_eq!(page.confirm_remove, None);
    page.update(Msg::Remove(laptop.id()));
    page.update(Msg::Open("other".into()));
    assert_eq!(page.confirm_remove, None);
    page.update(Msg::Open("home".into()));
    page.update(Msg::Remove(laptop.id()));
    let Some(PageRequest::Act {
        relay: name,
        action,
    }) = page.update(Msg::ConfirmRemove(true))
    else {
        panic!("no request");
    };
    assert_eq!(name, "home");
    assert_eq!(
        action,
        Action::Remove {
            member: laptop.id()
        }
    );
    assert_eq!(page.confirm_remove, None);
    admin.act(&relay, action).unwrap();
    assert!(admin.snapshot().members.iter().all(|m| m.id != laptop.id()));
    laptop.sync(&relay).unwrap();
    assert_eq!(laptop.snapshot().membership, Some(Membership::Removed));
}

#[test]
fn the_watchdog_cuts_a_real_connection_at_the_deadline() {
    use super::super::transport::{Connector, RelayConnector};
    use crate::remote::paths::access::{AccessStore, MemoryStore};
    use crate::remote::paths::relay::tests::{join, start};
    use crate::remote::paths::relays::Mode;
    use std::sync::Arc;

    let relay = start("tls");
    let entry = relay.entry("home", Mode::Tls);
    let store = Arc::new(MemoryStore::default());
    join(&relay, &entry, &store);
    let code = store
        .get(&entry.fingerprint, false)
        .unwrap()
        .unwrap()
        .access_key
        .clone();
    let key = AccessKey::from_code(&code).unwrap();
    // Without a deadline the connection answers.
    let mut link = RelayConnector.open(&entry, &key).unwrap();
    assert!(matches!(
        link.request(&Request::Status),
        Ok(Reply::Status(_))
    ));
    // With one, the connection is cut when it passes, whatever the relay does.
    link.set_deadline(Instant::now() + Duration::from_millis(200));
    assert!(matches!(
        link.request(&Request::Status),
        Ok(Reply::Status(_))
    ));
    std::thread::sleep(Duration::from_millis(400));
    let started = Instant::now();
    assert!(link.request(&Request::Status).is_err());
    assert!(started.elapsed() < Duration::from_secs(5));
    // A transport dropped before its deadline ends its watchdog without harm.
    let mut link = RelayConnector.open(&entry, &key).unwrap();
    link.set_deadline(Instant::now() + Duration::from_secs(60));
    assert!(link.request(&Request::Status).is_ok());
    drop(link);
}
