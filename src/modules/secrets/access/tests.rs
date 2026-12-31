// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of script access as a whole: the decisions for every level, the socket with a test
//! server in a temporary runtime folder (also attacked: foreign, oversized, slow and flooding
//! requesters, unsafe folders), the command line's exit codes and environment handling, and
//! the card in the app. Never the real runtime folder, vault or security key.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::app::{Msg, Unlocked};
use super::broker::*;
use super::cli::{exit, Client};
use super::log::{Decision, Record};
use super::peer::{Process, Requester};
use super::proto::{self, Answer, Denied, Received};
use super::sock::{self, ConnectError, Hooks};
use crate::instance::SocketGuard;
use crate::modules::secrets::sources::SecretRef;
use crate::modules::secrets::vault::{
    Approval, Credential, FidoError, NewEntry, SecretName, SecretValue,
};
use crate::test_dir::TempDir;

/// Secrets in memory: name → (level, value); `key`: a security key is set up.
pub(crate) struct FakeSource {
    secrets: HashMap<String, (Approval, Vec<u8>)>,
    key: bool,
}

impl FakeSource {
    pub(crate) fn new(list: &[(&str, Approval, &[u8])], key: bool) -> FakeSource {
        FakeSource {
            secrets: list
                .iter()
                .map(|(name, level, value)| ((*name).to_owned(), (*level, value.to_vec())))
                .collect(),
            key,
        }
    }
}

impl Source for FakeSource {
    fn level(&self, name: &SecretRef) -> Option<Approval> {
        self.secrets.get(name.as_str()).map(|(level, _)| *level)
    }

    fn value(&self, name: &SecretRef) -> Option<SecretValue> {
        self.secrets
            .get(name.as_str())
            .map(|(_, value)| SecretValue::new(value))
    }

    fn credential(&self) -> Option<Credential> {
        self.key.then(|| Credential {
            id: vec![7; 16],
            public: [4; 65],
        })
    }
}

fn name(text: &str) -> SecretRef {
    SecretRef::new(text).unwrap()
}

fn names(list: &[&str]) -> Vec<SecretRef> {
    list.iter().map(|n| name(n)).collect()
}

pub(crate) fn incoming(list: &[&str]) -> (Incoming, Receiver<Reply>) {
    let (reply, rx) = mpsc::sync_channel(1);
    (
        Incoming {
            names: names(list),
            requester: Requester::default(),
            reply,
            gone: Arc::default(),
        },
        rx,
    )
}

/// The values of an answer as text (panics on anything else).
pub(crate) fn values(reply: Reply) -> Vec<Vec<u8>> {
    match reply.answer {
        Answer::Values(values) => values.iter().map(|v| v.as_bytes().to_vec()).collect(),
        other => panic!("expected values, got {other:?}"),
    }
}

/// Puts a request for two secrets (named after the sample) on the card, as presentation mode
/// test data; `locked`: the card asks for the vault password.
pub(crate) fn show_card(app: &mut crate::App, sample: &str, locked: bool) {
    let source = FakeSource::new(
        &[
            ("db-prod-7.example.net", Approval::Confirm, b"x"),
            ("alice", Approval::Confirm, b"y"),
        ],
        false,
    );
    let (mut request, _rx) = incoming(&["db-prod-7.example.net", "alice"]);
    request.requester = Requester {
        process: Process {
            pid: 4242,
            exe: Some("/home/alice/bin/deploy".into()),
            cmdline: sample.into(),
        },
        cwd: Some("/srv/bastion/10.20.30.40".into()),
        parent: Some(Process {
            pid: 4000,
            exe: Some("/usr/bin/ssh".into()),
            cmdline: format!("ssh {sample}"),
        }),
    };
    let source: Option<&dyn Source> = if locked { None } else { Some(&source) };
    app.secret_access
        .broker_mut()
        .arrive(request, Instant::now(), Approval::Confirm, source);
}

// ---------------------------------------------------------------------------
// Decisions
// ---------------------------------------------------------------------------

#[test]
fn the_stricter_level_wins_for_every_combination() {
    for global in Approval::ALL {
        for own in Approval::ALL {
            let expected = global.stricter(own);
            let with_key = FakeSource::new(&[("s", own, b"v")], true);
            let verdict = evaluate(global, Some(&with_key), &names(&["s"]));
            match (expected, verdict) {
                (Approval::Free, Verdict::Answer(Answer::Values(v), Approval::Free)) => {
                    assert_eq!(v[0].as_bytes(), b"v");
                }
                (Approval::Blocked, Verdict::Answer(Answer::Denied(Denied::Blocked), _)) => {}
                (level, Verdict::Ask(asked)) if level == asked => {
                    assert!(matches!(level, Approval::Confirm | Approval::ConfirmTouch));
                }
                (level, verdict) => panic!("{global:?} × {own:?} → {level:?}: {verdict:?}"),
            }
            // Without a security key, "confirm + touch" cannot be given.
            let without_key = FakeSource::new(&[("s", own, b"v")], false);
            let verdict = evaluate(global, Some(&without_key), &names(&["s"]));
            if expected == Approval::ConfirmTouch {
                assert!(matches!(
                    verdict,
                    Verdict::Answer(Answer::Denied(Denied::NoSecurityKey), _)
                ));
            }
            // Locked: never answered from the level alone (only "blocked" is).
            match evaluate(global, None, &names(&["s"])) {
                Verdict::Answer(Answer::Denied(Denied::Blocked), _) => {
                    assert_eq!(global, Approval::Blocked)
                }
                Verdict::Unlock => assert_ne!(global, Approval::Blocked),
                other => panic!("locked {global:?}: {other:?}"),
            }
        }
    }
}

#[test]
fn several_names_take_the_strictest_and_a_missing_one_is_named() {
    let source = FakeSource::new(
        &[
            ("a", Approval::Free, b"1"),
            ("b", Approval::Confirm, b"2"),
            ("c", Approval::Blocked, b"3"),
        ],
        false,
    );
    let check = |list: &[&str]| evaluate(Approval::Free, Some(&source), &names(list));
    assert!(matches!(
        check(&["a", "b"]),
        Verdict::Ask(Approval::Confirm)
    ));
    assert!(matches!(
        check(&["a", "c"]),
        Verdict::Answer(Answer::Denied(Denied::Blocked), _)
    ));
    assert!(matches!(
        check(&["a", "zz"]),
        Verdict::Answer(Answer::NotFound(1), _)
    ));
    let Verdict::Answer(Answer::Values(values), _) = check(&["a"]) else {
        panic!("free");
    };
    assert_eq!(values[0].as_bytes(), b"1");
    assert!(matches!(
        evaluate(Approval::Confirm, Some(&NoVault), &names(&["a"])),
        Verdict::Answer(Answer::NotFound(0), _)
    ));
}

#[test]
fn a_request_that_waited_for_the_unlock_is_never_answered_without_the_card() {
    let source = FakeSource::new(&[("s", Approval::Free, b"v")], false);
    let mut broker = Broker::default();
    let now = Instant::now();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Free, None);
    assert!(rx.try_recv().is_err(), "nothing while locked");
    assert_eq!(broker.front().unwrap().phase, Phase::Unlock);
    assert!(!broker.armed(now + Duration::from_secs(10)));
    broker.tick(now + Duration::from_secs(1), Approval::Free, None);
    assert!(rx.try_recv().is_err());
    // The vault is unlocked: the level is free, but the request waited, so the card asks.
    let unlocked = now + Duration::from_secs(2);
    broker.tick(unlocked, Approval::Free, Some(&source));
    assert!(rx.try_recv().is_err(), "released without a confirmation");
    let front = broker.front().unwrap();
    assert_eq!((front.phase, front.level), (Phase::Ask, Approval::Confirm));
    let id = front.id;
    // Not before the arming delay; then one confirmation releases it.
    assert!(broker
        .allow(id, unlocked, Approval::Free, Some(&source))
        .is_none());
    assert!(rx.try_recv().is_err());
    let later = unlocked + ARM_DELAY;
    assert!(broker
        .allow(id, later, Approval::Free, Some(&source))
        .is_none());
    assert_eq!(values(rx.try_recv().unwrap()), vec![b"v".to_vec()]);
    assert!(broker.is_empty());
}

#[test]
fn a_free_request_on_an_unlocked_vault_is_still_answered_at_once() {
    let source = FakeSource::new(&[("s", Approval::Free, b"v")], false);
    let mut broker = Broker::default();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, Instant::now(), Approval::Free, Some(&source));
    assert_eq!(values(rx.try_recv().unwrap()), vec![b"v".to_vec()]);
}

#[test]
fn a_lock_while_the_card_asks_makes_the_request_wait_again_and_ask_after_the_unlock() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let mut broker = Broker::default();
    let now = Instant::now();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Free, Some(&source));
    assert_eq!(broker.front().unwrap().phase, Phase::Ask);
    let locked = now + Duration::from_secs(5);
    broker.tick(locked, Approval::Free, None);
    assert_eq!(broker.front().unwrap().phase, Phase::Unlock);
    assert!(rx.try_recv().is_err());
    // The wait for the unlock starts again from the lock.
    broker.tick(
        locked + UNLOCK_TIMEOUT - Duration::from_secs(1),
        Approval::Free,
        None,
    );
    assert!(rx.try_recv().is_err());
    broker.tick(locked + UNLOCK_TIMEOUT, Approval::Free, None);
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Locked));
}

#[test]
fn the_rule_sets_how_long_a_request_waits_for_the_unlock() {
    for (minutes, wait) in [(1, 60), (5, 300), (30, 1800), (0, 60), (99, 1800)] {
        let mut broker = Broker::default();
        broker.set_unlock_wait(Duration::from_secs(minutes * 60));
        let now = Instant::now();
        let (request, rx) = incoming(&["s"]);
        broker.arrive(request, now, Approval::Confirm, None);
        let at = Duration::from_secs(wait);
        broker.tick(now + at - Duration::from_secs(1), Approval::Confirm, None);
        assert!(rx.try_recv().is_err(), "{minutes} min: ended early");
        assert_eq!(broker.pending(now)[0].expires_in_secs, wait);
        broker.tick(now + at, Approval::Confirm, None);
        assert!(matches!(rx.try_recv().unwrap().answer, Answer::Locked));
    }
}

#[test]
fn a_shorter_rule_applies_to_requests_that_already_wait() {
    let mut broker = Broker::default();
    let now = Instant::now();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, None);
    broker.set_unlock_wait(Duration::from_secs(2 * 60));
    broker.tick(now + Duration::from_secs(120), Approval::Confirm, None);
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Locked));
}

#[test]
fn the_list_of_pending_requests_says_who_what_and_when_and_holds_no_value() {
    let source = FakeSource::new(&[("db", Approval::Confirm, b"topsecret")], false);
    let mut broker = Broker::default();
    let now = Instant::now();
    let (mut request, _rx) = incoming(&["db"]);
    request.requester.parent = Some(super::peer::Process {
        pid: 7,
        exe: Some("/home/u/bin/backup.sh".to_owned()),
        cmdline: String::new(),
    });
    broker.arrive(request, now, Approval::Free, None);
    let list = broker.pending(now + Duration::from_secs(90));
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].who, "backup.sh");
    assert_eq!(list[0].names, ["db"]);
    assert_eq!((list[0].age_secs, list[0].phase), (90, Phase::Unlock));
    assert_eq!(list[0].expires_in_secs, 600 - 90);
    assert!(!list[0].can_release, "not while locked");
    assert!(!format!("{list:?}").contains("topsecret"));
    // After the unlock it can be released once the card is armed.
    broker.tick(
        now + Duration::from_secs(100),
        Approval::Free,
        Some(&source),
    );
    let later = now + Duration::from_secs(100) + ARM_DELAY;
    assert!(broker.pending(later)[0].can_release);
    // A deny works at any time.
    let id = list[0].id;
    broker.deny(id, later);
    assert!(broker.pending(later).is_empty());
}

#[test]
fn the_unlock_wait_never_outlives_the_life_limit_the_socket_waits_for() {
    let mut broker = Broker::default();
    for minutes in [1, 10, 30] {
        broker.set_unlock_wait(Duration::from_secs(minutes * 60));
        assert!(broker.life() <= MAX_LIFE);
        assert!(broker.life() > Duration::from_secs(minutes * 60));
    }
    assert!(super::sock::SERVER_WAIT > MAX_LIFE);
}

#[test]
fn a_vault_that_stays_locked_ends_the_wait() {
    let mut broker = Broker::default();
    let now = Instant::now();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, None);
    broker.tick(
        now + UNLOCK_TIMEOUT - Duration::from_secs(1),
        Approval::Confirm,
        None,
    );
    assert!(rx.try_recv().is_err());
    broker.tick(now + UNLOCK_TIMEOUT, Approval::Confirm, None);
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Locked));
    assert!(broker.is_empty());
}

#[test]
fn allow_works_only_after_the_arming_delay() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let mut broker = Broker::default();
    let now = Instant::now();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Free, Some(&source));
    let id = broker.front().unwrap().id;
    assert_eq!(broker.front().unwrap().level, Approval::Confirm);
    // A key press already on its way (or a fast click) cannot approve.
    for early in [Duration::ZERO, Duration::from_millis(10), ARM_DELAY / 2] {
        assert!(!broker.armed(now + early));
        assert!(broker
            .allow(id, now + early, Approval::Free, Some(&source))
            .is_none());
        assert!(rx.try_recv().is_err(), "approved early at {early:?}");
    }
    // Another id, or deny of another id, changes nothing.
    assert!(broker
        .allow(id + 1, now + ARM_DELAY, Approval::Free, Some(&source))
        .is_none());
    broker.deny(id + 1, now + ARM_DELAY);
    assert!(rx.try_recv().is_err());
    assert!(broker.armed(now + ARM_DELAY));
    assert!(broker
        .allow(id, now + ARM_DELAY, Approval::Free, Some(&source))
        .is_none());
    let reply = rx.try_recv().unwrap();
    assert_eq!(reply.level, Some(Approval::Confirm));
    assert_eq!(values(reply), vec![b"v".to_vec()]);
    assert!(broker.is_empty());
}

#[test]
fn focusing_the_window_disarms_allow_for_a_moment() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let now = Instant::now();
    let mut broker = Broker::default();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    let id = broker.front().unwrap().id;
    let later = now + ARM_DELAY * 3;
    assert!(broker.armed(later));
    // The click that brings the window forward is no approval.
    broker.rearm(later);
    assert!(!broker.armed(later));
    assert!(broker
        .allow(id, later, Approval::Confirm, Some(&source))
        .is_none());
    assert!(rx.try_recv().is_err());
    // Focused right after it came up: never earlier than its own delay.
    let mut other = Broker::default();
    let (request, _other_rx) = incoming(&["s"]);
    other.arrive(request, now, Approval::Confirm, Some(&source));
    other.rearm(now);
    assert!(!other.armed(now + ARM_DELAY - Duration::from_millis(1)));
    assert!(broker.armed(later + ARM_DELAY));
    assert!(broker
        .allow(id, later + ARM_DELAY, Approval::Confirm, Some(&source))
        .is_none());
    assert_eq!(values(rx.try_recv().unwrap()), vec![b"v".to_vec()]);
}

#[test]
fn deny_and_the_timeout_deny() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let now = Instant::now();
    let mut broker = Broker::default();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    broker.deny(broker.front().unwrap().id, now);
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::User)
    ));
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    assert_eq!(
        broker.front().unwrap().seconds_left(now),
        ASK_TIMEOUT.as_secs()
    );
    broker.tick(
        now + ASK_TIMEOUT - Duration::from_millis(1),
        Approval::Confirm,
        Some(&source),
    );
    assert!(rx.try_recv().is_err());
    broker.tick(now + ASK_TIMEOUT, Approval::Confirm, Some(&source));
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Timeout));
    assert!(broker.is_empty());
}

#[test]
fn a_flood_queues_a_few_and_denies_the_rest() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let now = Instant::now();
    let mut broker = Broker::default();
    let mut waiting = Vec::new();
    for _ in 0..MAX_PENDING {
        let (request, rx) = incoming(&["s"]);
        broker.arrive(request, now, Approval::Confirm, Some(&source));
        waiting.push(rx);
    }
    assert_eq!(broker.waiting(), MAX_PENDING - 1);
    for _ in 0..100 {
        let (request, rx) = incoming(&["s"]);
        broker.arrive(request, now, Approval::Confirm, Some(&source));
        assert!(matches!(rx.try_recv().unwrap().answer, Answer::Busy));
    }
    assert_eq!(broker.waiting(), MAX_PENDING - 1);
    // Free requests are still answered while cards wait.
    let free = FakeSource::new(&[("s", Approval::Free, b"v")], false);
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Free, Some(&free));
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Values(_)));
    // The ones behind the card wait for their turn; their time starts when they are shown.
    let later = now + ASK_TIMEOUT - Duration::from_secs(1);
    broker.tick(later, Approval::Confirm, Some(&source));
    assert!(waiting.iter().all(|rx| rx.try_recv().is_err()));
    broker.deny(broker.front().unwrap().id, later);
    assert!(matches!(
        waiting[0].try_recv().unwrap().answer,
        Answer::Denied(Denied::User)
    ));
    // The next card is disarmed again and has its full time.
    let next = broker.front().unwrap().id;
    assert!(!broker.armed(later));
    assert!(broker
        .allow(next, later, Approval::Confirm, Some(&source))
        .is_none());
    assert!(waiting[1].try_recv().is_err());
    broker.tick(
        later + ASK_TIMEOUT - Duration::from_secs(1),
        Approval::Confirm,
        Some(&source),
    );
    assert!(waiting[1].try_recv().is_err());
    broker.tick(later + ASK_TIMEOUT, Approval::Confirm, Some(&source));
    assert!(matches!(
        waiting[1].try_recv().unwrap().answer,
        Answer::Timeout
    ));
    // Nobody waits longer than the life limit.
    broker.tick(now + broker.life(), Approval::Confirm, Some(&source));
    assert!(broker.is_empty());
    for rx in &waiting[2..] {
        assert!(matches!(rx.try_recv().unwrap().answer, Answer::Timeout));
    }
}

#[test]
fn confirm_and_touch_needs_the_key() {
    let source = FakeSource::new(&[("s", Approval::ConfirmTouch, b"v")], true);
    let now = Instant::now();
    let armed = now + ARM_DELAY;
    let start = |broker: &mut Broker| -> (Receiver<Reply>, u64) {
        let (request, rx) = incoming(&["s"]);
        broker.arrive(request, now, Approval::Confirm, Some(&source));
        let id = broker.front().unwrap().id;
        let job = broker
            .allow(id, armed, Approval::Confirm, Some(&source))
            .expect("a touch");
        assert_eq!(job.id, id);
        assert_eq!(job.credentials, source.credentials());
        assert_eq!(broker.front().unwrap().phase, Phase::Touch);
        assert!(rx.try_recv().is_err(), "nothing before the touch");
        (rx, id)
    };
    let mut broker = Broker::default();
    let (rx, id) = start(&mut broker);
    // "Allow" again while the key waits starts nothing new.
    assert!(broker
        .allow(id, armed, Approval::Confirm, Some(&source))
        .is_none());
    broker.touched(id, Ok(()), armed, Approval::Confirm, Some(&source));
    assert_eq!(values(rx.try_recv().unwrap()), vec![b"v".to_vec()]);
    let (rx, id) = start(&mut broker);
    broker.touched(
        id,
        Err(FidoError::NotConfirmed),
        armed,
        Approval::Confirm,
        Some(&source),
    );
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::Touch)
    ));
    let (rx, id) = start(&mut broker);
    broker.tick(armed + TOUCH_WAIT, Approval::Confirm, Some(&source));
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::Touch)
    ));
    // A late touch result for a request that is gone changes nothing.
    broker.touched(id, Ok(()), armed, Approval::Confirm, Some(&source));
    assert!(broker.is_empty());
    // Touched, but the vault was locked meanwhile: no values.
    let (rx, id) = start(&mut broker);
    broker.touched(id, Ok(()), armed, Approval::Confirm, None);
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Locked));
}

/// Attack (race): the card the user is about to approve is withdrawn and another request
/// takes its place. The click meant for the old card, and a click right after the swap, never
/// approve the new one.
#[test]
fn a_click_for_a_withdrawn_card_never_approves_the_next() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let now = Instant::now();
    let mut broker = Broker::default();
    let (first, first_rx) = incoming(&["s"]);
    let gone = first.gone.clone();
    broker.arrive(first, now, Approval::Confirm, Some(&source));
    let (second, second_rx) = incoming(&["s"]);
    broker.arrive(second, now, Approval::Confirm, Some(&source));
    let first_id = broker.front().unwrap().id;
    let armed = now + ARM_DELAY * 2;
    assert!(broker.armed(armed));
    // The first requester hangs up just before the click lands.
    gone.store(true, Ordering::Relaxed);
    broker.tick(armed, Approval::Confirm, Some(&source));
    let second_id = broker.front().unwrap().id;
    assert_ne!(first_id, second_id);
    assert!(broker
        .allow(first_id, armed, Approval::Confirm, Some(&source))
        .is_none());
    assert!(broker
        .allow(
            second_id,
            armed + ARM_DELAY / 2,
            Approval::Confirm,
            Some(&source)
        )
        .is_none());
    assert!(first_rx.try_recv().is_err());
    assert!(
        second_rx.try_recv().is_err(),
        "approved by a click meant for another card"
    );
    // Only a click after the new card's own delay counts.
    assert!(broker
        .allow(
            second_id,
            armed + ARM_DELAY,
            Approval::Confirm,
            Some(&source)
        )
        .is_none());
    assert_eq!(values(second_rx.try_recv().unwrap()), vec![b"v".to_vec()]);
}

/// Attack: a touch result arrives for a request that never started a touch (still asking,
/// or only "confirm"). It must not stand in for the approval.
#[test]
fn a_touch_that_was_not_asked_for_never_approves() {
    let source = FakeSource::new(
        &[
            ("t", Approval::ConfirmTouch, b"v"),
            ("c", Approval::Confirm, b"w"),
        ],
        true,
    );
    let now = Instant::now();
    let armed = now + ARM_DELAY;
    for secret in ["t", "c"] {
        let mut broker = Broker::default();
        let (request, rx) = incoming(&[secret]);
        broker.arrive(request, now, Approval::Confirm, Some(&source));
        let id = broker.front().unwrap().id;
        broker.touched(id, Ok(()), armed, Approval::Confirm, Some(&source));
        assert!(
            rx.try_recv().is_err(),
            "{secret}: approved by a stray touch"
        );
        assert_eq!(broker.front().unwrap().phase, Phase::Ask);
        // A touch for "confirm + touch" starts only from its own "Allow".
        if secret == "t" {
            let job = broker.allow(id, armed, Approval::Confirm, Some(&source));
            assert!(job.is_some());
            assert!(rx.try_recv().is_err());
        }
    }
}

#[test]
fn a_changed_vault_or_level_while_the_card_asks() {
    let now = Instant::now();
    let confirm = FakeSource::new(&[("s", Approval::Confirm, b"v")], true);
    let touch = FakeSource::new(&[("s", Approval::ConfirmTouch, b"v")], true);
    let blocked = FakeSource::new(&[("s", Approval::Blocked, b"v")], true);
    let mut broker = Broker::default();
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&confirm));
    let id = broker.front().unwrap().id;
    let t = now + ARM_DELAY;
    assert!(broker.armed(t));
    // Stricter now: asked again, disarmed, and then it needs the touch.
    broker.tick(t, Approval::Confirm, Some(&touch));
    assert_eq!(broker.front().unwrap().level, Approval::ConfirmTouch);
    assert!(!broker.armed(t));
    assert!(broker
        .allow(id, t + ARM_DELAY, Approval::Confirm, Some(&touch))
        .is_some());
    broker.deny(id, t + ARM_DELAY);
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::User)
    ));
    // Locked while it asks: it waits for the vault again; unlocked: it asks again, disarmed.
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&confirm));
    broker.tick(t, Approval::Confirm, None);
    assert_eq!(broker.front().unwrap().phase, Phase::Unlock);
    let id = broker.front().unwrap().id;
    assert!(broker.allow(id, t, Approval::Confirm, None).is_none());
    assert!(rx.try_recv().is_err());
    let t2 = t + Duration::from_secs(5);
    broker.tick(t2, Approval::Confirm, Some(&confirm));
    assert_eq!(broker.front().unwrap().phase, Phase::Ask);
    assert!(!broker.armed(t2));
    // Blocked meanwhile (or the global level): denied.
    broker.tick(t2, Approval::Confirm, Some(&blocked));
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::Blocked)
    ));
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&confirm));
    broker.tick(t, Approval::Blocked, Some(&confirm));
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::Blocked)
    ));
    // Removed meanwhile: not found.
    let (request, rx) = incoming(&["s"]);
    broker.arrive(request, now, Approval::Confirm, Some(&confirm));
    let id = broker.front().unwrap().id;
    broker.allow(id, t, Approval::Confirm, Some(&NoVault));
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::NotFound(0)));
}

#[test]
fn a_requester_that_is_gone_takes_its_card_away() {
    let source = FakeSource::new(&[("s", Approval::Confirm, b"v")], false);
    let now = Instant::now();
    let mut broker = Broker::default();
    let (request, rx) = incoming(&["s"]);
    let gone = request.gone.clone();
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    gone.store(true, Ordering::Relaxed);
    broker.tick(now, Approval::Confirm, Some(&source));
    assert!(broker.is_empty());
    assert!(rx.try_recv().is_err());
}

#[test]
fn values_never_show_in_debug_output_or_log_decisions() {
    let reply = Reply {
        answer: Answer::Values(vec![SecretValue::new(b"hunter2")]),
        level: Some(Approval::Free),
    };
    assert!(!format!("{reply:?}").contains("hunter2"));
    let (request, _rx) = incoming(&["s"]);
    assert!(!format!("{request:?}").contains("hunter2"));
    assert_eq!(decision(&reply.answer, true), Decision::Allowed);
    assert_eq!(decision(&reply.answer, false), Decision::NotDelivered);
    for (answer, expected) in [
        (Answer::Denied(Denied::User), Decision::DeniedUser),
        (Answer::Denied(Denied::Blocked), Decision::DeniedBlocked),
        (Answer::Denied(Denied::NoSecurityKey), Decision::DeniedNoKey),
        (Answer::Denied(Denied::Touch), Decision::DeniedTouch),
        (Answer::NotFound(0), Decision::NotFound),
        (Answer::Locked, Decision::Locked),
        (Answer::Timeout, Decision::Timeout),
        (Answer::Busy, Decision::Busy),
        (Answer::Bad, Decision::Bad),
    ] {
        assert_eq!(decision(&answer, true), expected);
    }
}

// ---------------------------------------------------------------------------
// The socket
// ---------------------------------------------------------------------------

type Deliver = dyn Fn(Incoming) -> bool + Send + Sync;

struct TestServer {
    runtime: TempDir,
    dir: PathBuf,
    guard: Option<SocketGuard>,
    log: Arc<Mutex<Vec<Record>>>,
}

impl TestServer {
    fn new(deliver: Arc<Deliver>, wait: Duration) -> TestServer {
        let runtime = TempDir::new();
        let dir = crate::instance::socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
        let server = sock::claim(&dir).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = log.clone();
        let guard = server.serve(Hooks {
            deliver,
            log: Arc::new(move |record| sink.lock().unwrap().push(record)),
            proc_root: "/proc".into(),
            wait,
        });
        TestServer {
            runtime,
            dir,
            guard: Some(guard),
            log,
        }
    }

    fn client(&self) -> Client {
        Client {
            runtime: Some(self.runtime.as_os_str().to_owned()),
            uid: crate::shellint::effective_uid(),
            stdout_is_terminal: false,
        }
    }

    fn socket(&self) -> PathBuf {
        self.dir.join(sock::SOCKET_NAME)
    }

    fn raw(&self) -> UnixStream {
        let stream = UnixStream::connect(self.socket()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
    }

    /// The log once it has `count` records (the server writes after answering).
    fn records(&self, count: usize) -> Vec<Record> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let log = self.log.lock().unwrap().clone();
            if log.len() >= count || Instant::now() > until {
                return log;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Decides with a broker over `source` (requests that would wait are dropped: timeout).
fn decide_with(global: Approval, source: FakeSource) -> Arc<Deliver> {
    Arc::new(move |request| {
        Broker::default().arrive(request, Instant::now(), global, Some(&source));
        true
    })
}

/// Answers every request with `make()`.
fn answer_with(make: impl Fn() -> Answer + Send + Sync + 'static) -> Arc<Deliver> {
    Arc::new(move |request: Incoming| {
        let _ = request.reply.try_send(Reply {
            answer: make(),
            level: Some(Approval::Confirm),
        });
        true
    })
}

/// Keeps every request without answering.
fn hold(into: Arc<Mutex<Vec<Incoming>>>) -> Arc<Deliver> {
    Arc::new(move |request| {
        into.lock().unwrap().push(request);
        true
    })
}

const NASTY: &[u8] = b"s3cr$(touch MARKER) `id` \"q\" 'q'\n;exit 1\t\xc3\xa4 %s \\";

#[test]
fn a_script_gets_a_free_secret_over_the_socket_and_the_log_has_no_value() {
    let server = TestServer::new(
        decide_with(
            Approval::Free,
            FakeSource::new(&[("DB_PASS", Approval::Free, NASTY)], false),
        ),
        Duration::from_secs(5),
    );
    let meta = std::fs::symlink_metadata(server.socket()).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let meta = std::fs::symlink_metadata(&server.dir).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        server.client().get(&name("DB_PASS"), &mut out, &mut err),
        exit::OK
    );
    assert_eq!(out, NASTY, "exactly the value, no line break added");
    assert!(err.is_empty());
    let records = server.records(1);
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.decision, Decision::Allowed);
    assert_eq!(record.level, Some(Approval::Free));
    assert_eq!(record.names, "DB_PASS");
    assert_eq!(record.pid, std::process::id());
    assert_ne!(record.exe, "?");
    assert!(!record.line().contains("s3cr"));
    // Not found.
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        server.client().get(&name("NOPE"), &mut out, &mut err),
        exit::NOT_FOUND
    );
    assert!(out.is_empty());
    assert!(String::from_utf8_lossy(&err).contains("no secret named NOPE"));
}

#[test]
fn every_answer_has_its_exit_code() {
    type Make = fn() -> Answer;
    let cases: [(Make, i32, &str); 9] = [
        (|| Answer::Denied(Denied::User), exit::DENIED, "denied"),
        (
            || Answer::Denied(Denied::Blocked),
            exit::DENIED,
            "blocked for scripts",
        ),
        (
            || Answer::Denied(Denied::NoSecurityKey),
            exit::DENIED,
            "no security key set up",
        ),
        (
            || Answer::Denied(Denied::Touch),
            exit::DENIED,
            "did not confirm",
        ),
        (|| Answer::NotFound(0), exit::NOT_FOUND, "no secret named s"),
        (|| Answer::Locked, exit::LOCKED, "locked"),
        (|| Answer::Timeout, exit::LOCKED, "no answer in time"),
        (|| Answer::Busy, exit::DENIED, "too many requests"),
        (|| Answer::Bad, exit::FAILED, "did not understand"),
    ];
    for (make, code, message) in cases {
        let server = TestServer::new(answer_with(make), Duration::from_secs(5));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            server.client().get(&name("s"), &mut out, &mut err),
            code,
            "{message}"
        );
        assert!(out.is_empty());
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains(message), "{err}");
    }
    // Never to a terminal: refused before anything is asked.
    let server = TestServer::new(answer_with(|| Answer::Bad), Duration::from_secs(5));
    let client = Client {
        stdout_is_terminal: true,
        ..server.client()
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(client.get(&name("s"), &mut out, &mut err), exit::USAGE);
    assert!(server.records(0).is_empty());
}

#[test]
fn without_a_running_patina_the_exit_code_is_4() {
    let uid = crate::shellint::effective_uid();
    let runtime = TempDir::new();
    let client = |runtime: Option<OsString>| Client {
        runtime,
        uid,
        stdout_is_terminal: false,
    };
    let get = |client: Client| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        client.get(&name("s"), &mut out, &mut err)
    };
    assert_eq!(get(client(None)), exit::NO_PATINA);
    assert_eq!(get(client(Some("relative".into()))), exit::NO_PATINA);
    assert_eq!(
        get(client(Some(runtime.as_os_str().to_owned()))),
        exit::NO_PATINA
    );
    // A socket left behind by a crash: nobody listens.
    let dir = crate::instance::socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
    drop(UnixListener::bind(dir.join(sock::SOCKET_NAME)).unwrap());
    std::fs::set_permissions(
        dir.join(sock::SOCKET_NAME),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(
        get(client(Some(runtime.as_os_str().to_owned()))),
        exit::NO_PATINA
    );
    // A Patina that ended removed its socket.
    let mut server = TestServer::new(answer_with(|| Answer::Bad), Duration::from_secs(5));
    drop(server.guard.take());
    assert!(!server.socket().exists());
    assert_eq!(get(server.client()), exit::NO_PATINA);
}

#[test]
fn a_patina_that_closes_without_an_answer_gives_4() {
    let runtime = TempDir::new();
    let dir = crate::instance::socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
    let path = dir.join(sock::SOCKET_NAME);
    let listener = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let ends = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 64];
        let _ = stream.read(&mut request);
    });
    let client = Client {
        runtime: Some(runtime.as_os_str().to_owned()),
        uid: crate::shellint::effective_uid(),
        stdout_is_terminal: false,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(client.get(&name("s"), &mut out, &mut err), exit::NO_PATINA);
    assert!(String::from_utf8_lossy(&err).contains("without an answer"));
    ends.join().unwrap();
}

#[test]
fn run_puts_the_values_into_the_environment_literally_without_a_shell() {
    let marker = TempDir::new();
    let touch = format!("$(touch {}/marker)", marker.display());
    let server = TestServer::new(
        decide_with(
            Approval::Free,
            FakeSource::new(
                &[
                    ("one", Approval::Free, NASTY),
                    ("two", Approval::Free, touch.as_bytes()),
                ],
                false,
            ),
        ),
        Duration::from_secs(5),
    );
    let env = vec![
        ("V_ONE".to_owned(), name("one")),
        ("V_TWO".to_owned(), name("two")),
        ("V_AGAIN".to_owned(), name("one")),
    ];
    let mut output = None;
    let mut err = Vec::new();
    let code = server.client().run(
        &env,
        "env".as_ref(),
        &["-0".into()],
        &mut err,
        |mut command| {
            output = Some(command.output().unwrap());
            std::io::Error::other("test")
        },
    );
    assert_eq!(
        code,
        exit::NOT_EXECUTABLE,
        "the test's start returns an error"
    );
    let output = output.expect("started");
    let vars: HashMap<&[u8], &[u8]> = output
        .stdout
        .split(|b| *b == 0)
        .filter_map(|entry| {
            let at = entry.iter().position(|b| *b == b'=')?;
            Some((&entry[..at], &entry[at + 1..]))
        })
        .collect();
    assert_eq!(vars[&b"V_ONE"[..]], NASTY);
    assert_eq!(vars[&b"V_AGAIN"[..]], NASTY);
    assert_eq!(vars[&b"V_TWO"[..]], touch.as_bytes());
    assert!(
        !marker.join("marker").exists(),
        "nothing was run by a shell"
    );
    // One request for the two different secrets.
    let records = server.records(1);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].names, "one,two");
}

#[test]
fn run_starts_nothing_without_every_value() {
    let never = |_: std::process::Command| -> std::io::Error { panic!("started") };
    let env = vec![("A".to_owned(), name("s"))];
    for (make, code) in [
        (
            (|| Answer::Denied(Denied::User)) as fn() -> Answer,
            exit::DENIED,
        ),
        (|| Answer::NotFound(0), exit::NOT_FOUND),
        (|| Answer::Locked, exit::LOCKED),
        (|| Answer::Busy, exit::DENIED),
    ] {
        let server = TestServer::new(answer_with(make), Duration::from_secs(5));
        let mut err = Vec::new();
        assert_eq!(
            server
                .client()
                .run(&env, "true".as_ref(), &[], &mut err, never),
            code
        );
        assert!(String::from_utf8_lossy(&err).contains("nothing was started"));
    }
    // A value with a NUL byte cannot be an environment variable.
    let server = TestServer::new(
        decide_with(
            Approval::Free,
            FakeSource::new(&[("s", Approval::Free, b"a\0b")], false),
        ),
        Duration::from_secs(5),
    );
    let mut err = Vec::new();
    assert_eq!(
        server
            .client()
            .run(&env, "true".as_ref(), &[], &mut err, never),
        exit::FAILED
    );
    assert!(!String::from_utf8_lossy(&err).contains("a\0b"));
    // A program that is not there.
    let server = TestServer::new(
        decide_with(
            Approval::Free,
            FakeSource::new(&[("s", Approval::Free, b"v")], false),
        ),
        Duration::from_secs(5),
    );
    let mut err = Vec::new();
    let code = server.client().run(
        &env,
        "/nonexistent/program".as_ref(),
        &[],
        &mut err,
        |mut command| command.spawn().unwrap_err(),
    );
    assert_eq!(code, exit::NOT_STARTED);
}

#[test]
fn foreign_oversized_and_malformed_frames_are_refused() {
    let server = TestServer::new(
        Arc::new(|_| panic!("nothing malformed reaches the app")),
        Duration::from_secs(5),
    );
    let mut ok = proto::encode_request(&names(&["s"]));
    ok[4] = 2;
    let frames: Vec<Vec<u8>> = vec![
        b"PSEC\x01\xff\xff".to_vec(),
        b"GET / HTTP/1.1\r\nHost: x\r\n\r\n".to_vec(),
        ok,
        b"PSEC\x01\x00\x04\x01\x01\x01/".to_vec(),
        b"PSEC\x01\x00\x04\x01\x02\x01a".to_vec(),
    ];
    for frame in &frames {
        let mut stream = server.raw();
        stream.write_all(frame).unwrap();
        assert_eq!(
            proto::read_answer(&mut stream, 1),
            Ok(Received::Bad),
            "{frame:?}"
        );
    }
    // A megabyte of garbage: refused after the header, the rest never read.
    let mut stream = server.raw();
    let mut writer = stream.try_clone().unwrap();
    let flood = std::thread::spawn(move || {
        let _ = writer.write_all(&vec![b'P'; 1 << 20]);
    });
    assert_eq!(proto::read_answer(&mut stream, 1), Ok(Received::Bad));
    drop(stream);
    flood.join().unwrap();
    let records = server.records(frames.len() + 1);
    assert_eq!(records.len(), frames.len() + 1);
    assert!(records.iter().all(|r| r.decision == Decision::Bad));
}

#[test]
fn a_slow_requester_is_cut_off() {
    let server = TestServer::new(
        Arc::new(|_| panic!("an incomplete request reaches nobody")),
        Duration::from_secs(5),
    );
    let started = Instant::now();
    let mut stream = server.raw();
    stream.write_all(b"PSEC\x01").unwrap();
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty(), "no answer, just the end");
    let took = started.elapsed();
    assert!(
        took >= sock::READ_WINDOW - Duration::from_millis(100),
        "{took:?}"
    );
    assert!(
        took < sock::READ_WINDOW + Duration::from_secs(2),
        "{took:?}"
    );
    assert_eq!(server.records(1)[0].decision, Decision::Bad);
}

#[test]
fn a_flood_of_connections_gets_busy_answers() {
    let held = Arc::new(Mutex::new(Vec::new()));
    let server = TestServer::new(hold(held.clone()), Duration::from_secs(20));
    let request = proto::encode_request(&names(&["s"]));
    let mut open = Vec::new();
    for _ in 0..sock::MAX_CONNECTIONS {
        let mut stream = server.raw();
        stream.write_all(&request).unwrap();
        open.push(stream);
    }
    let until = Instant::now() + Duration::from_secs(5);
    while held.lock().unwrap().len() < sock::MAX_CONNECTIONS && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(held.lock().unwrap().len(), sock::MAX_CONNECTIONS);
    // Everyone else is told at once, without being read.
    for _ in 0..30 {
        let mut stream = server.raw();
        let _ = stream.write_all(&request);
        let started = Instant::now();
        assert_eq!(proto::read_answer(&mut stream, 1), Ok(Received::Busy));
        assert!(started.elapsed() < Duration::from_secs(2));
    }
    assert_eq!(held.lock().unwrap().len(), sock::MAX_CONNECTIONS);
    // The held ones are answered; then there is room again.
    for request in held.lock().unwrap().drain(..) {
        let _ = request.reply.try_send(Reply {
            answer: Answer::Values(vec![SecretValue::new(b"v")]),
            level: Some(Approval::Confirm),
        });
    }
    for mut stream in open {
        let Ok(Received::Values(values)) = proto::read_answer(&mut stream, 1) else {
            panic!("values");
        };
        assert_eq!(values[0].as_slice(), b"v");
    }
    std::thread::sleep(Duration::from_millis(100));
    let mut stream = server.raw();
    stream.write_all(&request).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while held.lock().unwrap().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(held.lock().unwrap().len(), 1, "served again");
    // Busy is logged, but not once per connection.
    let busy = server
        .records(0)
        .iter()
        .filter(|r| r.decision == Decision::Busy)
        .count();
    assert!((1..=5).contains(&busy), "{busy}");
}

#[test]
fn a_requester_that_hangs_up_withdraws_its_request() {
    let held = Arc::new(Mutex::new(Vec::new()));
    let server = TestServer::new(hold(held.clone()), Duration::from_secs(20));
    let mut stream = server.raw();
    stream
        .write_all(&proto::encode_request(&names(&["s"])))
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while held.lock().unwrap().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    let gone = held.lock().unwrap()[0].gone.clone();
    assert!(!gone.load(Ordering::Relaxed));
    drop(stream);
    let until = Instant::now() + Duration::from_secs(3);
    while !gone.load(Ordering::Relaxed) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone.load(Ordering::Relaxed));
    assert_eq!(server.records(1)[0].decision, Decision::Cancelled);
}

#[test]
fn a_decision_that_never_comes_ends_in_a_timeout() {
    let held = Arc::new(Mutex::new(Vec::new()));
    let server = TestServer::new(hold(held.clone()), Duration::from_millis(500));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        server.client().get(&name("s"), &mut out, &mut err),
        exit::LOCKED
    );
    assert_eq!(server.records(1)[0].decision, Decision::Timeout);
    assert!(held.lock().unwrap()[0].gone.load(Ordering::Relaxed));
    // An app that does not take requests at all.
    let server = TestServer::new(Arc::new(|_| false), Duration::from_secs(5));
    assert_eq!(
        server.client().get(&name("s"), &mut out, &mut err),
        exit::LOCKED
    );
}

#[test]
fn the_client_refuses_unsafe_folders_and_sockets() {
    let uid = crate::shellint::effective_uid();
    let server = TestServer::new(answer_with(|| Answer::Bad), Duration::from_secs(5));
    let runtime = || Some(server.runtime.as_os_str().to_owned());
    assert_eq!(sock::client_path(runtime(), uid), Ok(server.socket()));
    // As seen by another user: nothing of it is theirs.
    assert!(matches!(
        sock::client_path(runtime(), uid + 1),
        Err(ConnectError::Unsafe(_))
    ));
    let meta = std::fs::symlink_metadata(&server.dir).unwrap();
    assert!(sock::private_dir(&meta, uid));
    assert!(!sock::private_dir(&meta, uid + 1));
    let meta = std::fs::symlink_metadata(server.socket()).unwrap();
    assert!(sock::private_socket(&meta, uid));
    assert!(!sock::private_socket(&meta, uid + 1));
    assert!(!sock::private_dir(&meta, uid), "a socket is no folder");
    let unsafe_now = || {
        matches!(
            sock::client_path(runtime(), uid),
            Err(ConnectError::Unsafe(_))
        )
    };
    let mode = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    // A socket others may open, a folder others may enter, a runtime folder others may enter.
    mode(&server.socket(), 0o666);
    assert!(unsafe_now());
    mode(&server.socket(), 0o600);
    mode(&server.dir, 0o755);
    assert!(unsafe_now());
    mode(&server.dir, 0o700);
    mode(&server.runtime, 0o711);
    assert!(unsafe_now());
    mode(&server.runtime, 0o700);
    assert_eq!(sock::client_path(runtime(), uid), Ok(server.socket()));
    // Something else in place of the socket or the folder.
    let other = TempDir::new();
    let socket = other.join("patina").join(sock::SOCKET_NAME);
    std::fs::create_dir(other.join("patina")).unwrap();
    mode(&other.join("patina"), 0o700);
    std::fs::write(&socket, "").unwrap();
    mode(&socket, 0o600);
    let other_runtime = Some(other.as_os_str().to_owned());
    assert!(matches!(
        sock::client_path(other_runtime.clone(), uid),
        Err(ConnectError::Unsafe(_))
    ));
    std::fs::remove_file(&socket).unwrap();
    std::os::unix::fs::symlink(server.socket(), &socket).unwrap();
    assert!(matches!(
        sock::client_path(other_runtime.clone(), uid),
        Err(ConnectError::Unsafe(_))
    ));
    std::fs::remove_dir_all(other.join("patina")).unwrap();
    std::os::unix::fs::symlink(&server.dir, other.join("patina")).unwrap();
    assert!(matches!(
        sock::client_path(other_runtime, uid),
        Err(ConnectError::Unsafe(_))
    ));
    // The server end must be ours too: a connection checks it.
    assert!(sock::connect(&server.socket(), uid).is_ok());
    assert!(matches!(
        sock::connect(&server.socket(), uid + 1),
        Err(ConnectError::Unsafe(_))
    ));
}

#[test]
fn only_one_patina_serves_and_only_from_a_private_folder() {
    let server = TestServer::new(answer_with(|| Answer::Bad), Duration::from_secs(5));
    assert!(sock::claim(&server.dir).is_err(), "another one serves");
    let socket = server.socket();
    let mut server = server;
    drop(server.guard.take());
    assert!(!socket.exists());
    let again = sock::claim(&server.dir).expect("free again");
    drop(again);
    std::fs::set_permissions(&server.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(sock::claim(&server.dir).is_err());
    std::fs::set_permissions(&server.dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Something that is not a socket at the path is left alone.
    std::fs::write(&socket, "keep").unwrap();
    assert!(sock::claim(&server.dir).is_err());
    assert_eq!(std::fs::read(&socket).unwrap(), b"keep");
}

// ---------------------------------------------------------------------------
// The app
// ---------------------------------------------------------------------------

/// An app with a vault (small parameters) holding `secrets`; `open`: unlocked.
pub(crate) fn app_with(
    secrets: &[(&str, Approval)],
    open: bool,
) -> (
    crate::App,
    TempDir,
    Option<crate::modules::secrets::vault2::Vault>,
) {
    let mut app = crate::test_env::app();
    let dir = TempDir::new();
    let path = dir.join("vault");
    let mut vault = crate::modules::secrets::session::testing::create(
        &path,
        crate::modules::secrets::session::testing::PASSWORD,
    );
    for (secret, approval) in secrets {
        vault
            .put(
                SecretName::new(secret).unwrap(),
                NewEntry {
                    value: SecretValue::new(format!("value of {secret}").as_bytes()),
                    user: None,
                    note: String::new(),
                    approval: *approval,
                    used_in: Vec::new(),
                },
            )
            .unwrap();
    }
    app.secrets = crate::modules::secrets::session::Secrets::new(Some(path));
    let kept = if open {
        app.secrets.opened(vault);
        None
    } else {
        Some(vault)
    };
    (app, dir, kept)
}

pub(crate) fn ask(app: &mut crate::App, list: &[&str]) -> Receiver<Reply> {
    let (request, rx) = incoming(list);
    let _ = app.secret_access_message(Msg::Incoming(request));
    rx
}

fn key(app: &mut crate::App, key: iced::keyboard::Key) {
    let _ = app.secret_access_key(&key, iced::keyboard::Modifiers::empty(), false);
}

fn named(named: iced::keyboard::key::Named) -> iced::keyboard::Key {
    iced::keyboard::Key::Named(named)
}

#[test]
fn the_card_asks_and_enter_or_escape_deny() {
    use iced::keyboard::key::Named;
    let (mut app, _dir, _) = app_with(&[("db", Approval::Confirm)], true);
    let rx = ask(&mut app, &["db"]);
    assert!(rx.try_recv().is_err());
    assert!(app.is_open(crate::modal::Modal::SecretAccess));
    assert!(app.secret_access_card(1.0, Some(0)).is_some());
    key(&mut app, named(Named::Enter));
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::User)
    ));
    assert!(!app.is_open(crate::modal::Modal::SecretAccess));
    let rx = ask(&mut app, &["db"]);
    // A key a text field took is not the card's, but Escape still denies.
    let _ = app.secret_access_key(
        &named(Named::Enter),
        iced::keyboard::Modifiers::empty(),
        true,
    );
    assert!(rx.try_recv().is_err());
    key(&mut app, named(Named::Escape));
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::User)
    ));
}

#[test]
fn allow_by_keyboard_or_click_needs_the_delay_then_gives_the_value() {
    use iced::keyboard::key::Named;
    let (mut app, _dir, _) = app_with(&[("db", Approval::Confirm)], true);
    let rx = ask(&mut app, &["db"]);
    let id = app.secret_access.broker().front().unwrap().id;
    // A click at once, then Tab and Enter at once (keys already on their way): "Allow once"
    // is not armed (not even a focus stop), so Enter lands on "Deny".
    let _ = app.secret_access_message(Msg::Allow(id));
    assert!(rx.try_recv().is_err());
    let _ = app.secret_access_card(1.0, app.w.confirm_focus.shown());
    key(&mut app, named(Named::Tab));
    let _ = app.secret_access_card(1.0, app.w.confirm_focus.shown());
    key(&mut app, named(Named::Enter));
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::User)
    ));
    // Armed: Tab to it, then (after the moment the focus move disarms it) Enter allows.
    let rx = ask(&mut app, &["db"]);
    std::thread::sleep(ARM_DELAY + Duration::from_millis(50));
    let _ = app.secret_access_message(Msg::Tick);
    let _ = app.secret_access_card(1.0, app.w.confirm_focus.shown());
    key(&mut app, named(Named::Tab));
    std::thread::sleep(ARM_DELAY + Duration::from_millis(50));
    let _ = app.secret_access_message(Msg::Tick);
    let _ = app.secret_access_card(1.0, app.w.confirm_focus.shown());
    key(&mut app, named(Named::Enter));
    let reply = rx.try_recv().expect("allowed");
    assert_eq!(values(reply), vec![b"value of db".to_vec()]);
    assert!(!app.is_open(crate::modal::Modal::SecretAccess));
    // A click (the message) after the delay works as well.
    let rx = ask(&mut app, &["db"]);
    let id = app.secret_access.broker().front().unwrap().id;
    std::thread::sleep(ARM_DELAY + Duration::from_millis(50));
    let _ = app.secret_access_message(Msg::Allow(id));
    assert_eq!(
        values(rx.try_recv().unwrap()),
        vec![b"value of db".to_vec()]
    );
}

/// Attack: the card comes up unnoticed while the user types in the terminal, and stays longer
/// than the arming delay. A Tab (shell completion) and the Space or Enter right after it
/// never approve: the focus move to "Allow once" disarms it for another moment.
#[test]
fn keys_typed_in_one_go_never_approve() {
    use iced::keyboard::key::Named;
    let (mut app, _dir, _) = app_with(&[("db", Approval::Confirm)], true);
    for second in [Named::Space, Named::Enter] {
        let rx = ask(&mut app, &["db"]);
        std::thread::sleep(ARM_DELAY + Duration::from_millis(50));
        let _ = app.secret_access_message(Msg::Tick);
        let _ = app.secret_access_card(1.0, app.w.confirm_focus.shown());
        assert!(app.secret_access.broker().armed(Instant::now()));
        key(&mut app, named(Named::Tab));
        key(&mut app, named(second));
        assert!(rx.try_recv().is_err(), "Tab and {second:?} approved");
        // A deliberate press after the moment does.
        std::thread::sleep(ARM_DELAY + Duration::from_millis(50));
        let _ = app.secret_access_message(Msg::Tick);
        let _ = app.secret_access_card(1.0, app.w.confirm_focus.shown());
        key(&mut app, named(second));
        assert_eq!(
            values(rx.try_recv().expect("allowed")),
            vec![b"value of db".to_vec()]
        );
    }
}

#[test]
fn free_needs_no_card_but_a_locked_vault_asks_for_its_password() {
    let (mut app, _dir, vault) = app_with(&[("api", Approval::Free)], false);
    app.settings.secrets.script_access = Approval::Free;
    let rx = ask(&mut app, &["api"]);
    assert!(rx.try_recv().is_err(), "not free while locked");
    assert!(app.is_open(crate::modal::Modal::SecretAccess));
    assert!(app.secret_access_card(1.0, Some(0)).is_some());
    // A wrong password: the card says so and keeps waiting.
    let _ = app.secret_access_message(Msg::Unlocked(Unlocked::for_tests(Err(
        crate::modules::secrets::vault2::Error::Unlock,
    ))));
    assert!(rx.try_recv().is_err());
    assert!(app.secret_access_card(1.0, Some(0)).is_some());
    // Unlocked: the request waited, so it is not answered at once even though the secret is
    // free: it is listed as pending and the card asks once.
    let _ = app.secret_access_message(Msg::Unlocked(Unlocked::for_tests(Ok(vault.unwrap()))));
    assert!(app.secrets.is_unlocked());
    assert!(rx.try_recv().is_err(), "released without a confirmation");
    assert!(app.is_open(crate::modal::Modal::SecretAccess));
    let list = app.secrets_pending();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].names, ["api"]);
    assert_eq!(list[0].phase, Phase::Ask);
    // The user releases it (the card is armed after its delay).
    std::thread::sleep(ARM_DELAY + Duration::from_millis(50));
    let _ = app.secret_access_message(Msg::Tick);
    let _ = app.secrets_pending_release(list[0].id);
    assert_eq!(
        values(rx.try_recv().unwrap()),
        vec![b"value of api".to_vec()]
    );
    assert!(!app.is_open(crate::modal::Modal::SecretAccess));
    // While unlocked: answered without a card, and reading does not count as use.
    let rx = ask(&mut app, &["api"]);
    assert_eq!(
        values(rx.try_recv().unwrap()),
        vec![b"value of api".to_vec()]
    );
    assert!(!app.is_open(crate::modal::Modal::SecretAccess));
}

#[test]
fn levels_in_the_app_blocked_no_vault_and_no_key() {
    // Blocked for scripts: denied even while locked, without a card.
    let (mut app, _dir, _) = app_with(&[("db", Approval::Free)], false);
    app.settings.secrets.script_access = Approval::Blocked;
    let rx = ask(&mut app, &["db"]);
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::Blocked)
    ));
    assert!(!app.is_open(crate::modal::Modal::SecretAccess));
    // "Confirm + touch" without a security key: denied at once, with that reason.
    let (mut app, _dir, _) = app_with(&[("db", Approval::ConfirmTouch)], true);
    let rx = ask(&mut app, &["db"]);
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::NoSecurityKey)
    ));
    // No vault at all: nothing to find.
    let mut app = crate::test_env::app();
    let rx = ask(&mut app, &["db"]);
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::NotFound(0)));
}

#[test]
fn the_card_texts_are_translated() {
    crate::i18n::tests::assert_translated(include_str!("card.rs"));
    crate::i18n::tests::assert_translated(include_str!("app.rs"));
    for label in [
        "Program: {value}",
        "Command: {value}",
        "Started by: {value}",
        "Folder: {value}",
        "Deny",
        "Unlock",
    ] {
        assert!(crate::i18n::tests::has_german(label), "{label}");
    }
}

// ---------------------------------------------------------------------------
// The rights engine
// ---------------------------------------------------------------------------

fn script(exe: &str) -> Requester {
    Requester {
        process: Process {
            pid: 7,
            exe: Some(exe.into()),
            cmdline: String::new(),
        },
        cwd: None,
        parent: None,
    }
}

#[test]
fn the_policy_closes_secrets_whatever_their_level_says() {
    let source = FakeSource::new(
        &[
            ("dev-db", Approval::Free, b"1"),
            ("prod-db", Approval::Free, b"2"),
            ("ask-db", Approval::Confirm, b"3"),
        ],
        false,
    );
    let check = |text: &str, list: &[&str]| {
        crate::policy::set_policy_for_test(crate::policy::Policy::rules(text));
        evaluate_for(
            &script("/usr/bin/backup.sh"),
            Approval::Free,
            Some(&source),
            &names(list),
        )
    };
    // No rule: the levels decide, as in 2.x.
    assert!(matches!(
        check("", &["dev-db"]),
        Verdict::Answer(Answer::Values(_), _)
    ));
    assert!(matches!(
        check("", &["ask-db"]),
        Verdict::Ask(Approval::Confirm)
    ));
    // `deny`: no secret at all, not even one that asks.
    for list in [&["dev-db"][..], &["ask-db"][..]] {
        assert!(matches!(
            check("deny = [\"secrets.read\"]", list),
            Verdict::Answer(Answer::Denied(Denied::Blocked), Approval::Blocked)
        ));
    }
    // `never`: the names of the list are closed, the others as before; one closed name closes
    // a request that names several.
    let never = "never = [\"secrets.read=prod-db\"]";
    assert!(matches!(
        check(never, &["dev-db"]),
        Verdict::Answer(Answer::Values(_), _)
    ));
    for list in [&["prod-db"][..], &["dev-db", "prod-db"][..]] {
        assert!(matches!(
            check(never, list),
            Verdict::Answer(Answer::Denied(Denied::Blocked), _)
        ));
    }
    // `only`: just the names of the list may be read.
    let only = "only = [\"secrets.read=dev-db\"]";
    assert!(matches!(
        check(only, &["dev-db"]),
        Verdict::Answer(Answer::Values(_), _)
    ));
    assert!(matches!(
        check(only, &["prod-db"]),
        Verdict::Answer(Answer::Denied(Denied::Blocked), _)
    ));
    // A ceiling that asks never lets a free secret go out alone.
    for level in ["ask", "ask_each"] {
        assert!(
            matches!(
                check(
                    &format!("ceiling = [\"secrets.read={level}\"]"),
                    &["dev-db"]
                ),
                Verdict::Ask(Approval::Confirm)
            ),
            "{level}"
        );
    }
}

#[test]
fn the_engine_never_loosens_a_level_and_an_approval_is_used_once() {
    use crate::rights_app::{secret_run, SecretRun};
    use patina_rights::{Grant, Level, Right, Scope, Subject, Who};
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    let subject = Subject::Script {
        name: "backup.sh".into(),
    };
    // The 2.x levels: free goes, confirm asks, blocked does not.
    assert_eq!(
        secret_run(&subject, "db", Approval::Free, false, false),
        SecretRun::Free
    );
    assert_eq!(
        secret_run(&subject, "db", Approval::Confirm, false, false),
        SecretRun::Card
    );
    assert_eq!(
        secret_run(&subject, "db", Approval::ConfirmTouch, false, false),
        SecretRun::Card
    );
    assert_eq!(
        secret_run(&subject, "db", Approval::Blocked, true, true),
        SecretRun::Refused
    );
    // A stored grant for the script (a hand-made rights.toml) does not free a secret that asks.
    crate::rights_app::with(|engine| {
        engine
            .grant_with(
                Who::Subject(subject.clone()),
                &Right("secrets.read".into()),
                Some("db".into()),
                Grant {
                    level: Level::Allow,
                    scope: Scope::Always,
                    until: None,
                },
            )
            .unwrap();
    });
    assert_eq!(
        secret_run(&subject, "db", Approval::Confirm, false, false),
        SecretRun::Card
    );
    // The approval on the card frees one read. A second read asks again.
    crate::rights_app::with(|engine| {
        engine.revoke(
            &Who::Subject(subject.clone()),
            &Right("secrets.read".into()),
            Some("db"),
        );
    });
    assert_eq!(
        secret_run(&subject, "db", Approval::Confirm, true, true),
        SecretRun::Free
    );
    assert_eq!(
        secret_run(&subject, "db", Approval::Confirm, false, true),
        SecretRun::Card
    );
    // The policy that refuses leaves no approval behind.
    crate::policy::set_policy_for_test(crate::policy::Policy::rules("deny = [\"secrets.read\"]"));
    assert_eq!(
        secret_run(&subject, "db", Approval::Confirm, true, true),
        SecretRun::Refused
    );
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    assert_eq!(
        secret_run(&subject, "db", Approval::Confirm, false, false),
        SecretRun::Card
    );
}

#[test]
fn an_approved_request_is_delivered_only_if_the_engine_still_allows_it() {
    let source = FakeSource::new(&[("db", Approval::Confirm, b"v")], false);
    let mut broker = Broker::default();
    let now = Instant::now();
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    let (request, rx) = incoming(&["db"]);
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    // The policy closes the secret while the card asks: the approval delivers nothing.
    crate::policy::set_policy_for_test(crate::policy::Policy::rules("deny = [\"secrets.read\"]"));
    let id = broker.front().unwrap().id;
    broker.allow(
        id,
        now + Duration::from_secs(5),
        Approval::Confirm,
        Some(&source),
    );
    assert!(matches!(
        rx.try_recv().unwrap().answer,
        Answer::Denied(Denied::Blocked)
    ));
    // Without the rule it is delivered.
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    let (request, rx) = incoming(&["db"]);
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    let id = broker.front().unwrap().id;
    broker.allow(
        id,
        now + Duration::from_secs(5),
        Approval::Confirm,
        Some(&source),
    );
    assert_eq!(values(rx.try_recv().unwrap()), vec![b"v".to_vec()]);
}

#[test]
fn the_audit_log_names_the_secret_and_never_its_value() {
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    let value = b"hunter2-very-secret-value";
    let source = FakeSource::new(
        &[
            ("db-pass", Approval::Free, value),
            ("ask-pass", Approval::Confirm, value),
        ],
        false,
    );
    let requester = script("/home/u/bin/nightly.sh");
    // Free (answered at once), approved on the card, and refused by the policy.
    assert!(matches!(
        evaluate_for(
            &requester,
            Approval::Free,
            Some(&source),
            &names(&["db-pass"])
        ),
        Verdict::Answer(Answer::Values(_), _)
    ));
    let mut broker = Broker::default();
    let now = Instant::now();
    let (mut request, _rx) = incoming(&["ask-pass"]);
    request.requester = requester.clone();
    broker.arrive(request, now, Approval::Confirm, Some(&source));
    let id = broker.front().unwrap().id;
    broker.allow(
        id,
        now + Duration::from_secs(5),
        Approval::Confirm,
        Some(&source),
    );
    crate::policy::set_policy_for_test(crate::policy::Policy::rules("deny = [\"secrets.read\"]"));
    evaluate_for(
        &requester,
        Approval::Free,
        Some(&source),
        &names(&["db-pass"]),
    );
    let lines: Vec<String> = crate::rights_app::audit()
        .iter()
        .map(crate::settings_rights::audit_line)
        .collect();
    let log = lines.join("\n");
    assert!(
        log.contains("nightly.sh") && log.contains("db-pass"),
        "{log}"
    );
    assert!(lines.len() >= 3, "{log}");
    assert!(
        !log.contains("hunter2") && !log.contains("very-secret-value"),
        "{log}"
    );
    assert!(!format!("{:?}", crate::rights_app::audit()).contains("hunter2"));
}
