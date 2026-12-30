// SPDX-License-Identifier: GPL-3.0-or-later
//! The service: the table of the 2.x keys against the 3.0 rules (every row, as policy text in,
//! decisions out), the questions and their answers, the stored answers and a hostile file.

use patina_ids::PluginId;

use std::time::Duration;

use super::*;
use crate::policy::Policy;
use crate::remote::devices::policy::DeviceRules;
use crate::remote::paths::policy::RemoteRules;
use crate::remote::paths::relays::tests::{relay, FP};
use crate::remote::share::policy::SharePolicy;
use crate::test_dir::TempDir;
use crate::tunnels::{allowed as tunnels, Kind};
use patina_link::TrustLevel;

/// Makes `rules` (the lines under `[rights]`, then more tables) the policy in effect.
fn policy_of(text: &str) {
    policy::set_text_for_test(&format!("version = 3\n{text}"));
}

fn rights(lines: &str) {
    policy_of(&format!("[rights]\n{lines}\n"));
}

fn plugin(name: &str) -> Subject {
    Subject::Plugin(PluginId(name.to_owned()))
}

fn ask(subject: Subject, right: &str, resource: Option<&str>) -> Request {
    Request {
        subject,
        right: NewRight(right.to_owned()),
        resource: resource.map(str::to_owned),
        why: None,
    }
}

use crate::plugin::fixtures::{KEY_A, KEY_B};

// ---- the table: one test per group of rows of `patina-rights`'s mapping ----

#[test]
fn row_plugins_enabled_and_deny_rights_and_allowed_servers() {
    // `[plugins] enabled = false`
    rights("deny = [\"plugin.install\", \"plugin.run\"]");
    assert!(!allowed("plugin.install", None));
    assert!(!allowed("plugin.run", None));
    assert!(!policy::current().plugins_allowed());
    assert!(!policy::current().plugin_allowed("x", None));
    // `deny_rights = ["screen.read", "network"]`
    rights("deny = [\"pane.read\", \"net.fetch\"]");
    assert!(!allowed("pane.read", None));
    assert!(!allowed("net.fetch", None));
    assert!(allowed("dock.command", None));
    // `allowed_servers`
    rights("only = [\"net.fetch=api.example.com:443\", \"net.fetch=*.corp.example:8443\"]");
    let policy = policy::current();
    assert!(policy.network_target_allowed("api.example.com", 443));
    assert!(!policy.network_target_allowed("api.example.com", 8443));
    assert!(policy.network_target_allowed("a.corp.example", 8443));
    assert!(!policy.network_target_allowed("corp.example", 8443));
    // An empty list allows none.
    rights("only = [\"net.fetch=\"]");
    assert!(!policy::current().network_target_allowed("api.example.com", 443));
}

#[test]
fn row_trusted_sources_and_repos_and_keys() {
    rights("deny = [\"plugin.trust.*\"]");
    assert!(!policy::current().trust_allowed());
    rights(&format!(
        "only = [\"plugin.trust.repo=https://plugins.example.com/patina/\", \"plugin.trust.key={KEY_A}\"]"
    ));
    let policy = policy::current();
    assert!(policy.trust_allowed());
    assert!(policy.repo_trust_allowed("https://plugins.example.com/patina/"));
    assert!(!policy.repo_trust_allowed("https://other.example/"));
    assert!(policy.key_trust_allowed(KEY_A));
    assert!(!policy.key_trust_allowed(KEY_B));
}

#[test]
fn row_rules_and_agent_levels() {
    // `allow_automatic = false`
    rights("deny = [\"rules.auto\", \"ai.agent.allowlist\", \"ai.agent.autonomous\"]");
    assert!(!allowed("rules.auto", None));
    assert_eq!(
        agent_forbidden(),
        [
            crate::modules::ai::rights::Rights::AllowList,
            crate::modules::ai::rights::Rights::Autonomous
        ]
    );
    // `allow_plugin_rules = false`
    rights("deny = [\"rules.suggest\", \"rules.plugin\"]");
    assert!(!would_allow("rules.suggest", None) && !would_allow("rules.plugin", None));
    assert!(would_allow("rules.auto", None));
    // `rules.auto` alone also closes the two levels that run without the dialog.
    rights("deny = [\"rules.auto\"]");
    assert_eq!(agent_forbidden().len(), 2);
}

#[test]
fn row_updates() {
    rights("deny = [\"updates.install\"]");
    assert!(policy::current().allows("updates.check", None));
    assert!(!policy::current().allows("updates.install", None));
    rights("deny = [\"updates.*\"]");
    assert!(!policy::current().allows("updates.check", None));
    assert!(!allowed("updates.install", None));
}

#[test]
fn row_tunnels() {
    let all = |policy: &Policy| {
        Kind::ALL
            .into_iter()
            .map(|kind| tunnels::kind_allowed(policy, kind))
            .collect::<Vec<_>>()
    };
    rights("deny = [\"tunnel.*\"]");
    assert!(!tunnels::any(policy::current()));
    // `allowed_kinds`
    rights("only = [\"tunnel.start=local\", \"tunnel.start=socks\"]");
    assert_eq!(all(policy::current()), [true, true, false]);
    // `loopback_only`
    rights("only = [\"tunnel.listen=127.0.0.1\", \"tunnel.listen=::1\"]");
    let policy = policy::current();
    assert!(tunnels::check(policy, Kind::Local, "127.0.0.1").is_ok());
    assert!(tunnels::check(policy, Kind::Local, "::1").is_ok());
    assert!(tunnels::check(policy, Kind::Local, "0.0.0.0").is_err());
    assert!(!allowed("tunnel.listen", Some("192.0.2.7")));
}

#[test]
fn row_input_history_recording_sessions_ssh_tmux_clipboard() {
    use crate::config::HistoryMode;
    rights("deny = [\"input.history.file\"]");
    assert_eq!(
        policy::current().editor_history(HistoryMode::File),
        HistoryMode::Memory
    );
    rights("deny = [\"input.history.*\"]");
    assert_eq!(
        policy::current().editor_history(HistoryMode::File),
        HistoryMode::Off
    );
    for (right, text) in [
        ("evidence.record", "recording"),
        ("session.persist", "sessions"),
        ("ssh.share", "ssh sharing"),
        ("tmux.connect", "tmux"),
        ("clipboard.history", "clipboard history"),
    ] {
        policy::set_policy_for_test(Policy::unrestricted());
        assert!(would_allow(right, None), "{text}");
        rights(&format!("deny = [\"{right}\"]"));
        assert!(!would_allow(right, None), "{text}");
        assert!(!allowed(right, None), "{text}");
    }
    rights("deny = [\"session.persist\"]");
    let loaded = policy::Loaded {
        policy: policy::current().clone(),
        status: policy::Status::Active {
            problems: Vec::new(),
        },
    };
    assert_eq!(
        policy::sessions_verdict(&loaded),
        policy::SessionsVerdict::Forbidden
    );
}

#[test]
fn row_plugin_repositories() {
    rights("deny = [\"plugin.repo.*\"]");
    assert!(!policy::current().repos_allowed());
    rights("never = [\"plugin.repo.use=https://plugins.example.com/patina/\"]");
    assert!(policy::current().repos_allowed());
    rights("deny = [\"plugin.repo.add\"]");
    assert!(!policy::current().user_repos_allowed());
    assert!(policy::current().repos_allowed());
    rights(&format!("only = [\"plugin.repo.add={KEY_A}\"]"));
    let policy = policy::current();
    assert!(policy.user_repo_key_allowed(KEY_A));
    assert!(!policy.user_repo_key_allowed(KEY_B));
}

#[test]
fn row_ai() {
    // `[ai] enabled = false`
    rights("deny = [\"ai.*\"]");
    assert!(!ai_allowed() && !ai_agent_allowed() && !ai_provider_allowed("ai.example.org", 443));
    // `agent = false`
    rights("deny = [\"ai.agent.*\"]");
    assert!(ai_allowed() && !ai_agent_allowed());
    // `agent_forbid = ["autonomous"]`
    rights("deny = [\"ai.agent.autonomous\"]");
    assert!(ai_agent_allowed());
    assert_eq!(
        agent_forbidden(),
        [crate::modules::ai::rights::Rights::Autonomous]
    );
    // `agent_forbid = ["read"]` forbids the agent.
    rights("deny = [\"ai.agent.read\"]");
    assert!(!ai_agent_allowed());
    // `providers`
    rights("only = [\"ai.chat=ai.example.org:443\", \"ai.chat=localhost:11434\"]");
    assert!(ai_provider_allowed("ai.example.org", 443));
    assert!(ai_provider_allowed("localhost", 11434));
    assert!(!ai_provider_allowed("ai.example.org", 8443));
    assert!(!ai_provider_allowed("other.example", 443));
}

#[test]
fn row_vpn() {
    use crate::vpn::allowed as vpn;
    rights("deny = [\"vpn.*\"]");
    assert!(!vpn::enabled(policy::current(), "vpn.start"));
    assert!(!vpn::enabled(policy::current(), "vpn.import"));
    // `profiles`, `endpoints`
    rights(
        "only = [\"vpn.start=office\", \"vpn.import=office\", \"vpn.endpoint=vpn.corp.example\"]",
    );
    let policy = policy::current();
    assert!(policy.allows("vpn.start", Some("office")));
    assert!(!policy.allows("vpn.start", Some("home")));
    assert!(policy.allows("vpn.endpoint", Some("vpn.corp.example")));
    assert!(!policy.allows("vpn.endpoint", Some("vpn.other.example")));
}

#[test]
fn row_remote() {
    let some = relay("work");
    // `[remote] enabled = false`
    rights("deny = [\"remote.*\", \"share.*\", \"relay.*\"]");
    assert!(!RemoteRules::current().enabled());
    assert!(RemoteRules::current().check_relay(&some).is_err());
    assert!(!SharePolicy::current().sharing);
    // `relays`, `forbidden_relays`
    rights(&format!("only = [\"remote.relay.connect=relay.example.org\"]\nnever = [\"remote.relay.connect={FP}\"]"));
    assert!(RemoteRules::current().check_relay(&some).is_err());
    rights("only = [\"remote.relay.connect=relay.example.org\"]");
    assert!(RemoteRules::current().check_relay(&some).is_ok());
    rights("only = [\"remote.relay.connect=other.example\"]");
    assert!(RemoteRules::current().check_relay(&some).is_err());
    // `direct_path = false`
    rights("deny = [\"remote.direct\"]");
    assert!(RemoteRules::current().check_direct().is_err());
    assert!(RemoteRules::current().check_relay(&some).is_ok());
    // `max_trust_level`: the levels up to it; `none` is an empty list.
    rights("only = [\"remote.pair=trusted\", \"remote.pair=guest\"]");
    let devices = DeviceRules::current();
    assert!(!devices.allows(TrustLevel::Own) && devices.allows(TrustLevel::Trusted));
    rights("only = [\"remote.pair=\"]");
    let devices = DeviceRules::current();
    assert!(!devices.allows(TrustLevel::Own) && !devices.allows(TrustLevel::Trusted));
    // `max_guest_minutes = 0` also drops the guest.
    policy_of("[remote]\nmax_guest_minutes = 0\n");
    assert!(!DeviceRules::current().allows(TrustLevel::Guest));
    policy_of("[remote]\nmax_guest_minutes = 30\nrequire_security_key = true\n");
    assert_eq!(DeviceRules::current().max_guest_minutes, 30);
    assert!(DeviceRules::current().require_security_key);
}

#[test]
fn row_sharing_and_library() {
    // `sharing = false`, `guest_sharing = false`, `share_flagged = false`
    rights("deny = [\"share.*\"]");
    assert!(!SharePolicy::current().sharing);
    rights("deny = [\"share.guest\"]");
    let share = SharePolicy::current();
    assert!(share.sharing && !share.guest_sharing && share.share_flagged);
    rights("deny = [\"share.flagged\"]");
    let share = SharePolicy::current();
    assert!(share.sharing && share.guest_sharing && !share.share_flagged);
    // `[library] enabled = false`, `urls`
    rights("deny = [\"library.*\"]");
    assert!(!crate::library::allowed::enabled(policy::current()));
    rights("only = [\"library.use=https://git.corp.example/ops/library.git\"]");
    let policy = policy::current();
    assert_eq!(
        crate::library::allowed::urls(policy),
        Some(vec!["https://git.corp.example/ops/library.git".to_owned()])
    );
    assert!(crate::library::allowed::refusal(policy, "https://git.other.example/x.git").is_some());
    assert!(
        crate::library::allowed::refusal(policy, "https://git.corp.example/ops/library.git")
            .is_none()
    );
}

#[test]
fn row_unreadable_file_is_the_strictest_policy() {
    for text in [
        "[plugins]\nenabled = false\n",
        "version = 3\n[rights]\ndeny = \"x\"\n",
        "what is this\n",
    ] {
        let parsed = policy::parse(text);
        assert!(parsed.broken.is_some(), "{text:?}");
        policy::set_policy_for_test(parsed.policy);
        assert!(!allowed("plugin.run", None));
        assert!(!allowed("tunnel.start", None));
        assert!(!ai_allowed());
        assert!(!RemoteRules::current().enabled());
    }
}

// ---- questions and answers ----

#[test]
fn a_question_is_answered_once_for_the_session_or_for_good() {
    policy::set_policy_for_test(Policy::unrestricted());
    let who = plugin("alarm-list");
    let net = ask(who.clone(), "net.fetch", Some("api.example.com:443"));
    // A plugin starts at "ask": the card, no answer yet.
    let Verdict::Asked(id) = request(&net) else {
        panic!("not asked")
    };
    let (front, more, _) = front().unwrap();
    assert_eq!((front.id, more), (id, 0));
    assert_eq!(front.prompt.subject, who);
    assert_eq!(
        front.prompt.scopes,
        [Scope::Once, Scope::Session, Scope::Always]
    );
    // Asking again waits on the same card.
    assert_eq!(request(&net), Verdict::Asked(id));
    assert_eq!(super::with_service(|s| s.queue.len()), 1);
    // Once: used by the next request, which asks again.
    answer(id, Answer::Allow(Scope::Once)).unwrap();
    assert!(!asking());
    assert_eq!(request(&net), Verdict::Allow);
    let Verdict::Asked(id) = request(&net) else {
        panic!("a single use was kept")
    };
    // Session: holds until the session ends.
    answer(id, Answer::Allow(Scope::Session)).unwrap();
    assert_eq!(request(&net), Verdict::Allow);
    assert_eq!(request(&net), Verdict::Allow);
    // Another resource still asks.
    assert!(matches!(
        request(&ask(who.clone(), "net.fetch", Some("other.example:443"))),
        Verdict::Asked(_)
    ));
    end_session();
    assert!(!asking(), "the session's questions end with it");
    assert!(matches!(request(&net), Verdict::Asked(_)));
}

#[test]
fn a_refusal_holds_for_the_session_except_where_every_use_is_asked() {
    policy::set_policy_for_test(Policy::unrestricted());
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    let Verdict::Asked(id) = request(&net) else {
        panic!()
    };
    answer(id, Answer::Deny).unwrap();
    assert_eq!(request(&net), Verdict::Deny(Reason::Denied));
    // `pane.send` of a plugin asks every time: a refusal remembers nothing.
    let send = ask(plugin("a"), "pane.send", None);
    let Verdict::Asked(id) = request(&send) else {
        panic!()
    };
    assert_eq!(front().unwrap().0.prompt.scopes, [Scope::Once]);
    answer(id, Answer::Deny).unwrap();
    assert!(matches!(request(&send), Verdict::Asked(_)));
}

#[test]
fn only_the_scopes_the_engine_offered_can_be_chosen() {
    policy::set_policy_for_test(Policy::unrestricted());
    let send = ask(plugin("a"), "pane.send", None);
    let Verdict::Asked(id) = request(&send) else {
        panic!()
    };
    // `pane.send` asks every time: "Always" is not on offer, and a forged answer is refused.
    assert_eq!(
        answer(id, Answer::Allow(Scope::Always)),
        Err(AnswerError::Refused(GrantError::BadScope))
    );
    assert!(grants().is_empty());
    assert!(!asking(), "the question is gone, nothing was granted");
    assert!(matches!(request(&send), Verdict::Asked(_)));
    // A ceiling of "ask" holds "Always" back as well.
    end_session();
    rights("ceiling = [\"net.fetch=ask\"]");
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    let Verdict::Asked(id) = request(&net) else {
        panic!()
    };
    assert_eq!(
        front().unwrap().0.prompt.scopes,
        [Scope::Once, Scope::Session]
    );
    assert_eq!(
        answer(id, Answer::Allow(Scope::Always)),
        Err(AnswerError::Refused(GrantError::BadScope))
    );
}

#[test]
fn a_locked_right_is_neither_asked_nor_granted() {
    rights("lock = [\"net.fetch\"]");
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    assert_eq!(request(&net), Verdict::Deny(Reason::Default));
    assert!(!asking(), "no card for what the user cannot decide");
    assert!(locked("net.fetch") && !locked("pane.read"));
    // Even a grant made behind the card's back does nothing.
    let result = with(|engine| {
        engine.grant(
            &plugin("a"),
            &NewRight("net.fetch".to_owned()),
            Level::Allow,
            Scope::Always,
        )
    });
    assert_eq!(result, Err(GrantError::Locked));
    assert_eq!(request(&net), Verdict::Deny(Reason::Default));
}

#[test]
fn what_the_policy_denies_is_not_asked() {
    rights("deny = [\"net.fetch\"]");
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    assert_eq!(request(&net), Verdict::Deny(Reason::PolicyDeny));
    rights("only = [\"net.fetch=ok.example:443\"]");
    assert_eq!(request(&net), Verdict::Deny(Reason::ResourceNotAllowed));
    assert!(!asking());
}

#[test]
fn questions_wait_in_order_and_end_with_their_subject() {
    policy::set_policy_for_test(Policy::unrestricted());
    let ids: Vec<u64> = ["a", "b", "c"]
        .into_iter()
        .map(
            |name| match request(&ask(plugin(name), "net.fetch", Some("h.example:443"))) {
                Verdict::Asked(id) => id,
                other => panic!("{other:?}"),
            },
        )
        .collect();
    assert_eq!(
        front().map(|(asked, more, _)| (asked.id, more)),
        Some((ids[0], 2))
    );
    subject_gone(&plugin("a"));
    assert_eq!(
        front().map(|(asked, more, _)| (asked.id, more)),
        Some((ids[1], 1))
    );
    cancel_questions_of(&plugin("c"));
    assert_eq!(front().map(|(_, more, _)| more), Some(0));
    // An answer to a question that is gone changes nothing.
    assert_eq!(
        answer(ids[0], Answer::Allow(Scope::Session)),
        Err(AnswerError::Gone)
    );
    assert!(grants().is_empty());
}

#[test]
fn a_subject_that_asks_too_often_is_refused_not_queued() {
    policy::set_policy_for_test(Policy::unrestricted());
    for n in 0..MAX_PER_SUBJECT {
        assert!(matches!(
            request(&ask(
                plugin("noisy"),
                "net.fetch",
                Some(&format!("h{n}.example:443"))
            )),
            Verdict::Asked(_)
        ));
    }
    assert_eq!(
        request(&ask(plugin("noisy"), "net.fetch", Some("more.example:443"))),
        Verdict::Deny(Reason::Default)
    );
    // Others are not blocked by it, up to the limit of the queue.
    for n in 0..(MAX_QUEUE - MAX_PER_SUBJECT) {
        assert!(matches!(
            request(&ask(
                plugin(&format!("p{n}")),
                "net.fetch",
                Some("h.example:443")
            )),
            Verdict::Asked(_)
        ));
    }
    assert_eq!(
        request(&ask(plugin("late"), "net.fetch", Some("h.example:443"))),
        Verdict::Deny(Reason::Default)
    );
    assert_eq!(with_service(|s| s.queue.len()), MAX_QUEUE);
}

#[test]
fn a_right_a_kind_can_never_have_is_not_asked() {
    policy::set_policy_for_test(Policy::unrestricted());
    // Plugins never get `exec.run`; scripts and relays cannot be asked.
    assert_eq!(
        request(&ask(plugin("a"), "exec.run", None)),
        Verdict::Deny(Reason::Default)
    );
    let script = Subject::Script {
        name: "deploy.sh".to_owned(),
    };
    assert_eq!(
        request(&ask(script, "secrets.read", Some("db"))),
        Verdict::Deny(Reason::NotAskable(Level::AskEach))
    );
    assert!(!asking());
    assert_eq!(
        request(&ask(plugin("a"), "no.such.right", None)),
        Verdict::Deny(Reason::UnknownRight)
    );
}

// ---- the stored answers ----

#[test]
fn an_answer_for_good_is_kept_across_a_restart_and_a_revoke_removes_it() {
    policy::set_policy_for_test(Policy::unrestricted());
    let dir = TempDir::new();
    let file = dir.join("patina").join("rights.toml");
    set_store_for_test(Some(file.clone()));
    let net = ask(
        plugin("alarm-list"),
        "net.fetch",
        Some("api.example.com:443"),
    );
    let Verdict::Asked(id) = request(&net) else {
        panic!()
    };
    answer(id, Answer::Allow(Scope::Always)).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("who = \"plugin:alarm-list\"") && text.contains("api.example.com:443"));

    // A restart: a new service reads the file.
    set_store_for_test(Some(file.clone()));
    assert!(notices().is_empty());
    assert_eq!(request(&net), Verdict::Allow);
    assert_eq!(grants().len(), 1);

    // A session answer is not kept.
    let other = ask(plugin("alarm-list"), "net.fetch", Some("other.example:443"));
    let Verdict::Asked(id) = request(&other) else {
        panic!()
    };
    answer(id, Answer::Allow(Scope::Session)).unwrap();
    set_store_for_test(Some(file.clone()));
    assert!(matches!(request(&other), Verdict::Asked(_)));

    // Revoke: gone now and after the next restart.
    let row = grants().remove(0);
    revoke(&row.key.who, &row.key.right, row.key.resource.as_deref());
    assert!(matches!(request(&net), Verdict::Asked(_)));
    set_store_for_test(Some(file));
    assert!(grants().is_empty());
}

#[test]
fn a_stored_answer_the_policy_forbids_is_not_taken_over_and_the_user_is_told() {
    policy::set_policy_for_test(Policy::unrestricted());
    let dir = TempDir::new();
    let file = dir.join("rights.toml");
    set_store_for_test(Some(file.clone()));
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    let Verdict::Asked(id) = request(&net) else {
        panic!()
    };
    answer(id, Answer::Allow(Scope::Always)).unwrap();
    // The administrator locks the right: the stored grant stops counting.
    rights("lock = [\"net.fetch\"]");
    set_store_for_test(Some(file.clone()));
    assert_eq!(request(&net), Verdict::Deny(Reason::Default));
    assert_eq!(notices().len(), 1, "{:?}", notices());
    // And a deny wins over the stored grant.
    rights("deny = [\"net.fetch\"]");
    set_store_for_test(Some(file));
    assert_eq!(request(&net), Verdict::Deny(Reason::PolicyDeny));
}

#[test]
fn a_hostile_rights_file_gives_no_more_than_the_defaults() {
    policy::set_policy_for_test(Policy::unrestricted());
    let dir = TempDir::new();
    let file = dir.join("rights.toml");
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    let check = |text: &[u8]| {
        std::fs::write(&file, text).unwrap();
        set_store_for_test(Some(file.clone()));
        let verdict = request(&net);
        (verdict, notices())
    };
    // A grant for a right a plugin can never have, one for an unknown right, a scope trick, a
    // kind that cannot be asked: nothing is taken over that the engine would not grant itself.
    let (verdict, notices) = check(
        b"version = 1\n\
          [[grant]]\nwho = \"plugin:a\"\nright = \"exec.run\"\nlevel = \"allow\"\n\
          [[grant]]\nwho = \"plugin:a\"\nright = \"made.up\"\nlevel = \"allow\"\n\
          [[grant]]\nwho = \"kind:plugin\"\nright = \"plugin.install\"\nlevel = \"allow\"\n\
          [[grant]]\nwho = \"plugin:a\"\nright = \"net.fetch\"\nlevel = \"allow\"\nscope = \"once\"\n",
    );
    assert!(matches!(verdict, Verdict::Asked(_)), "{verdict:?}");
    assert!(!notices.is_empty());
    assert!(grants().is_empty());
    assert_eq!(
        request(&ask(plugin("a"), "exec.run", None)),
        Verdict::Deny(Reason::Default)
    );
    // Not TOML, not UTF-8, far too large: defaults, the file is set aside.
    for text in [
        &b"\x00\x01garbage"[..],
        &b"\xff\xfe"[..],
        &vec![b'#'; 300_000][..],
    ] {
        let (verdict, notices) = check(text);
        assert!(matches!(verdict, Verdict::Asked(_)));
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(!file.exists());
        assert!(file.with_file_name("rights.toml.broken").exists());
    }
    // A hostile name never reaches the notice unclean.
    let (_, notices) = check(
        "version = 1\n[[grant]]\nwho = \"user\"\nright = \"x\\u202Ey\\u0007\"\nlevel = \"allow\"\n"
            .as_bytes(),
    );
    assert!(notices
        .iter()
        .all(|n| !n.contains('\u{202e}') && !n.contains('\u{7}')));
}

#[test]
fn grants_with_an_end_stop_counting() {
    policy::set_policy_for_test(Policy::unrestricted());
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    with(|engine| {
        engine
            .grant_with(
                Who::Subject(plugin("a")),
                &NewRight("net.fetch".to_owned()),
                Some("h.example:443".to_owned()),
                Grant {
                    level: Level::Allow,
                    scope: Scope::Session,
                    until: Some(now() + 3600),
                },
            )
            .unwrap();
    });
    assert_eq!(request(&net), Verdict::Allow);
    with(|engine| engine.tick(now() + 7200));
    assert!(matches!(request(&net), Verdict::Asked(_)));
}

#[test]
fn every_refusal_has_a_text() {
    for reason in [
        Reason::UnknownRight,
        Reason::PolicyDeny,
        Reason::ResourceNotAllowed,
        Reason::ResourceForbidden,
        Reason::Ceiling,
        Reason::Denied,
        Reason::Default,
        Reason::NotAskable(Level::Ask),
    ] {
        assert!(!reason_text(reason).is_empty());
    }
}

#[test]
fn an_answer_that_allows_waits_for_the_card_to_be_armed() {
    policy::set_policy_for_test(Policy::unrestricted());
    set_arm_delay_for_test(Duration::from_secs(3600));
    let net = ask(plugin("a"), "net.fetch", Some("h.example:443"));
    let Verdict::Asked(id) = request(&net) else {
        panic!()
    };
    // A key or click that was on its way when the card came up: nothing is granted, the question
    // stays, and a refusal always counts.
    assert_eq!(front().map(|(_, _, armed)| armed), Some(false));
    assert_eq!(
        answer(id, Answer::Allow(Scope::Once)),
        Err(AnswerError::NotArmed)
    );
    assert!(asking() && grants().is_empty());
    assert_eq!(request(&net), Verdict::Asked(id));
    // Focusing the window starts the delay again.
    set_arm_delay_for_test(Duration::ZERO);
    assert_eq!(front().map(|(_, _, armed)| armed), Some(true));
    set_arm_delay_for_test(Duration::from_secs(3600));
    window_focused();
    assert_eq!(
        answer(id, Answer::Allow(Scope::Once)),
        Err(AnswerError::NotArmed)
    );
    answer(id, Answer::Deny).unwrap();
    assert!(!asking());
}

// ---- the agent's levels ----

#[test]
fn the_agent_runs_commands_as_its_level_and_the_policy_say() {
    use crate::modules::ai::rights::Rights;
    let quarter = Duration::from_secs(15 * 60);
    policy::set_policy_for_test(Policy::unrestricted());
    // "Run after approval": every command goes through the dialog, never alone.
    assert_eq!(
        agent_run(Rights::Confirm, false, Duration::ZERO),
        AgentRun::Dialog
    );
    assert!(!agent_run_checked(
        Rights::Confirm,
        false,
        Duration::ZERO,
        false
    ));
    assert!(agent_run_checked(
        Rights::Confirm,
        false,
        Duration::ZERO,
        true
    ));
    // The approval was one use: the next command needs its own.
    assert!(!agent_run_checked(
        Rights::Confirm,
        false,
        Duration::ZERO,
        false
    ));
    // "Allow list": alone only for a command on the list, else the dialog.
    assert_eq!(
        agent_run(Rights::AllowList, true, Duration::ZERO),
        AgentRun::Alone
    );
    assert_eq!(
        agent_run(Rights::AllowList, false, Duration::ZERO),
        AgentRun::Dialog
    );
    assert!(agent_run_checked(
        Rights::AllowList,
        true,
        Duration::ZERO,
        false
    ));
    assert!(!agent_run_checked(
        Rights::AllowList,
        false,
        Duration::ZERO,
        false
    ));
    assert!(agent_run_checked(
        Rights::AllowList,
        false,
        Duration::ZERO,
        true
    ));
    // "Autonomous": alone while its time lasts, nothing once it is over.
    assert_eq!(
        agent_run(Rights::Autonomous, false, quarter),
        AgentRun::Alone
    );
    assert!(agent_run_checked(Rights::Autonomous, false, quarter, false));
    assert_eq!(
        agent_run(Rights::Autonomous, false, Duration::ZERO),
        AgentRun::Refused
    );
    assert!(!agent_run_checked(
        Rights::Autonomous,
        false,
        Duration::ZERO,
        true
    ));
    // "Read only" and "Suggest" run no command.
    for level in [Rights::Read, Rights::Suggest] {
        assert_eq!(agent_run(level, true, quarter), AgentRun::Refused);
        assert!(!agent_run_checked(level, true, quarter, true));
    }
    // Nothing the user chose held anything open afterwards.
    assert!(grants().is_empty());
}

#[test]
fn the_policy_closes_what_the_agent_may_run() {
    use crate::modules::ai::rights::Rights;
    let quarter = Duration::from_secs(900);
    // `allow_automatic = false`
    rights("deny = [\"rules.auto\", \"ai.agent.allowlist\", \"ai.agent.autonomous\"]");
    assert_eq!(
        agent_run(Rights::AllowList, true, quarter),
        AgentRun::Refused
    );
    assert_eq!(
        agent_run(Rights::Autonomous, true, quarter),
        AgentRun::Refused
    );
    assert!(!agent_run_checked(Rights::Autonomous, true, quarter, true));
    // The dialog still works at "Allow list" for a command that is not on the list.
    assert_eq!(agent_run(Rights::Confirm, false, quarter), AgentRun::Dialog);
    // `agent_forbid = ["confirm"]`: not even the approved command runs.
    rights("deny = [\"ai.agent.confirm\"]");
    assert_eq!(
        agent_run(Rights::Confirm, false, quarter),
        AgentRun::Refused
    );
    assert!(!agent_run_checked(Rights::Confirm, false, quarter, true));
    // A ceiling that asks also holds the allow list and the autonomous level back.
    rights("ceiling = [\"ai.agent.allowlist=ask\", \"ai.agent.autonomous=ask\"]");
    assert_eq!(
        agent_run(Rights::AllowList, true, quarter),
        AgentRun::Dialog
    );
    assert_eq!(
        agent_run(Rights::Autonomous, false, quarter),
        AgentRun::Dialog
    );
    // A lock keeps the user's choice of the level from counting: the default (the dialog) holds.
    rights("lock = [\"ai.agent.autonomous\"]");
    assert_eq!(
        agent_run(Rights::Autonomous, false, quarter),
        AgentRun::Refused
    );
}

#[test]
fn the_audit_log_names_what_the_agent_did_and_nothing_it_was_told() {
    use crate::modules::ai::rights::Rights;
    policy::set_policy_for_test(Policy::unrestricted());
    assert!(agent_run_checked(
        Rights::Confirm,
        false,
        Duration::ZERO,
        true
    ));
    let rows = audit();
    assert!(rows
        .iter()
        .all(|row| row.subject == agent_subject() && row.resource.is_none()));
    assert!(rows
        .iter()
        .any(|row| row.outcome == patina_rights::Outcome::Allow));
}

#[test]
fn the_grants_of_a_plugin_whose_folder_is_gone_do_not_wait_for_the_next_plugin_of_that_name() {
    rights("");
    let right = NewRight("pane.read".to_owned());
    for name in ["kept", "gone"] {
        with(|engine| engine.grant(&plugin(name), &right, Level::Allow, Scope::Always)).unwrap();
        with(|engine| {
            engine.grant(
                &Subject::Lua(PluginId(name.to_owned())),
                &right,
                Level::Allow,
                Scope::Always,
            )
        })
        .unwrap();
    }
    forget_plugins_not_installed(&["kept".to_owned()].into_iter().collect());
    let left: Vec<Subject> = with(|engine| {
        engine
            .persistent_grants()
            .into_iter()
            .filter_map(|r| match r.key.who {
                patina_rights::Who::Subject(s) => Some(s),
                _ => None,
            })
            .collect()
    });
    assert_eq!(
        left.len(),
        2,
        "only the plugin that is still there keeps its grants: {left:?}"
    );
    assert!(left.iter().all(|s| matches!(s,
        Subject::Plugin(id) | Subject::Lua(id) if id.0 == "kept")));
    assert!(
        matches!(
            request(&ask(plugin("gone"), "pane.read", None)),
            Verdict::Asked(_)
        ),
        "the next plugin of that name has to ask"
    );
}
