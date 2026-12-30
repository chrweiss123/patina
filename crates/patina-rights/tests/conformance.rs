// SPDX-License-Identifier: GPL-3.0-or-later
//! The decision table: (subject, right, policy, grants) -> decision, then the rules that hold
//! for every input.

use patina_ids::{PluginId, Right};
use patina_rights::*;

use Level::{Allow as A, Ask as K, AskEach as E, Deny as D};
use Scope::{Always, Once, Session};

fn r(s: &str) -> Right {
    Right(s.to_owned())
}
fn user() -> Subject {
    Subject::User
}
fn plugin(n: &str) -> Subject {
    Subject::Plugin(PluginId(n.to_owned()))
}
fn lua(n: &str) -> Subject {
    Subject::Lua(PluginId(n.to_owned()))
}
fn ai() -> Subject {
    Subject::Ai {
        agent: "agent".to_owned(),
    }
}
fn script() -> Subject {
    Subject::Script {
        name: "deploy.sh".to_owned(),
    }
}
fn relay(role: &str) -> Subject {
    Subject::Relay {
        role: role.to_owned(),
    }
}
fn pat(s: &str) -> RightPattern {
    RightPattern::parse(s).unwrap()
}
fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// A grant before the policy: who, right, resource, level, scope.
type G = (Who, &'static str, Option<&'static str>, Level, Scope);

fn gs(s: Subject, right: &'static str, level: Level, scope: Scope) -> G {
    (Who::Subject(s), right, None, level, scope)
}

#[derive(Default)]
struct Pol {
    deny: Vec<&'static str>,
    ceiling: Vec<(&'static str, Level)>,
    lock: Vec<&'static str>,
    only: Vec<(&'static str, Vec<&'static str>)>,
    never: Vec<(&'static str, Vec<&'static str>)>,
}

impl Pol {
    fn build(&self) -> Policy {
        Policy {
            deny: self.deny.iter().map(|s| pat(s)).collect(),
            ceiling: self.ceiling.iter().map(|(p, l)| (pat(p), *l)).collect(),
            lock: self.lock.iter().map(|s| pat(s)).collect(),
            only: self.only.iter().map(|(p, v)| (pat(p), list(v))).collect(),
            never: self.never.iter().map(|(p, v)| (pat(p), list(v))).collect(),
        }
    }
}

#[derive(Debug)]
enum Want {
    Allow,
    Deny(Reason),
    Ask(Level, &'static [Scope]),
}

struct Case {
    name: &'static str,
    subject: Subject,
    right: &'static str,
    resource: Option<&'static str>,
    policy: Pol,
    grants: Vec<G>,
    want: Want,
}

fn case(name: &'static str, subject: Subject, right: &'static str, want: Want) -> Case {
    Case {
        name,
        subject,
        right,
        resource: None,
        policy: Pol::default(),
        grants: vec![],
        want,
    }
}

impl Case {
    fn on(mut self, res: &'static str) -> Self {
        self.resource = Some(res);
        self
    }
    fn pol(mut self, p: Pol) -> Self {
        self.policy = p;
        self
    }
    fn grants(mut self, g: Vec<G>) -> Self {
        self.grants = g;
        self
    }
}

const ALL3: &[Scope] = &[Once, Session, Always];
const SESS: &[Scope] = &[Once, Session];
const ONCE: &[Scope] = &[Once];

fn engine_for(c: &Case) -> Engine {
    let mut e = Engine::new();
    for (who, right, res, level, scope) in &c.grants {
        let g = Grant {
            level: *level,
            scope: *scope,
            until: None,
        };
        e.grant_with(who.clone(), &r(right), res.map(str::to_owned), g)
            .unwrap_or_else(|err| panic!("{}: grant refused: {err:?}", c.name));
    }
    e.load_policy(c.policy.build());
    e
}

#[rustfmt::skip]
fn cases() -> Vec<Case> {
    let net = "net.fetch";
    let kscript = Who::Kind(SubjectKind::Script);
    vec![
        // ---- defaults ----
        case("user: net.fetch is allowed", user(), net, Want::Allow),
        case("plugin: net.fetch asks, answers may last", plugin("a"), net, Want::Ask(K, ALL3)),
        case("plugin: pane.send asks every time", plugin("a"), "pane.send", Want::Ask(E, ONCE)),
        case("lua has the defaults of a plugin", lua("a"), "pane.read", Want::Ask(K, ALL3)),
        case("plugin: events.setting is allowed", plugin("a"), "events.setting", Want::Allow),
        case("plugin: a dock point asks", plugin("a"), "dock.sidebar", Want::Ask(K, ALL3)),
        case("ai: no dock point", ai(), "dock.sidebar", Want::Deny(Reason::Default)),
        case("ai: agent read is allowed", ai(), "ai.agent.read", Want::Allow),
        case("ai: agent confirm asks every time", ai(), "ai.agent.confirm", Want::Ask(E, ONCE)),
        case("ai: allow list is off by default", ai(), "ai.agent.allowlist", Want::Deny(Reason::Default)),
        case("ai: allow list on by a grant", ai(), "ai.agent.allowlist", Want::Allow).grants(vec![gs(ai(), "ai.agent.allowlist", A, Always)]),
        case("ai: autonomous for the session", ai(), "ai.agent.autonomous", Want::Allow).grants(vec![gs(ai(), "ai.agent.autonomous", A, Session)]),
        case("ai: does not read panes", ai(), "pane.read", Want::Deny(Reason::Default)),
        // ---- scripts and secrets ----
        case("script: Confirm cannot be asked -> Deny", script(), "secrets.read", Want::Deny(Reason::NotAskable(E))).on("db"),
        case("script: Free = Allow for the kind", script(), "secrets.read", Want::Allow).on("db").grants(vec![(kscript.clone(), "secrets.read", None, A, Always)]),
        case("script: Blocked = Deny for the kind", script(), "secrets.read", Want::Deny(Reason::Denied)).on("db").grants(vec![(kscript.clone(), "secrets.read", None, D, Always)]),
        case("script: a once grant (own card approved) opens one use", script(), "secrets.read", Want::Allow).on("db").grants(vec![(Who::Subject(script()), "secrets.read", Some("db"), A, Once)]),
        case("script: entry level Blocked beats global Free", script(), "secrets.read", Want::Deny(Reason::Denied)).on("db")
            .grants(vec![(kscript.clone(), "secrets.read", None, A, Always), (kscript.clone(), "secrets.read", Some("db"), D, Always)]),
        case("script: other entries stay Free", script(), "secrets.read", Want::Allow).on("other")
            .grants(vec![(kscript.clone(), "secrets.read", None, A, Always), (kscript.clone(), "secrets.read", Some("db"), D, Always)]),
        case("script: no listing by default", script(), "secrets.list", Want::Deny(Reason::Default)),
        case("plugin: secrets.read asks every time", plugin("a"), "secrets.read", Want::Ask(E, ONCE)).on("db"),
        // ---- relay roles and devices ----
        case("relay admin: roles", relay("admin"), "relay.admin.roles", Want::Allow),
        case("relay member: no roles", relay("member"), "relay.admin.roles", Want::Deny(Reason::Default)),
        case("relay approver: approves", relay("approver"), "relay.approve", Want::Allow),
        case("relay member: approves when the admin says so", relay("member"), "relay.approve", Want::Allow).grants(vec![gs(relay("member"), "relay.approve", A, Always)]),
        case("relay member: no approval otherwise", relay("member"), "relay.approve", Want::Deny(Reason::Default)),
        case("relay admin: a role never brings folder keys", relay("admin"), "relay.folder.read", Want::Deny(Reason::Default)).on("f1"),
        case("relay admin: folder read by a grant on that folder", relay("admin"), "relay.folder.read", Want::Allow).on("f1")
            .grants(vec![(Who::Subject(relay("admin")), "relay.folder.read", Some("f1"), A, Always)]),
        case("relay admin: the grant is for that folder only", relay("admin"), "relay.folder.read", Want::Deny(Reason::Default)).on("f2")
            .grants(vec![(Who::Subject(relay("admin")), "relay.folder.read", Some("f1"), A, Always)]),
        case("device trusted: view needs the card, which the engine cannot show", relay("trusted"), "remote.view", Want::Deny(Reason::NotAskable(E))),
        case("device own: files", relay("own"), "remote.files", Want::Allow),
        case("device guest: no typing by default", relay("guest"), "remote.type", Want::Deny(Reason::Default)),
        case("an unknown role has nothing", relay("stranger"), "remote.view", Want::Deny(Reason::Default)),
        case("viewer sees a shared pane", relay("viewer"), "share.view", Want::Allow),
        // ---- unknown and not grantable ----
        case("unknown right: Deny, also for the user", user(), "no.such.right", Want::Deny(Reason::UnknownRight)),
        case("plugin: programs are never granted", plugin("a"), "exec.run", Want::Deny(Reason::Default)),
        // ---- policy deny ----
        case("policy deny beats an Allow grant", plugin("a"), net, Want::Deny(Reason::PolicyDeny)).grants(vec![gs(plugin("a"), net, A, Always)]).pol(Pol { deny: vec![net], ..Pol::default() }),
        case("policy deny prefix covers all below", plugin("a"), "dock.menu", Want::Deny(Reason::PolicyDeny)).grants(vec![gs(plugin("a"), "dock.menu", A, Always)]).pol(Pol { deny: vec!["dock.*"], ..Pol::default() }),
        case("policy deny beats a once grant", plugin("a"), "pane.send", Want::Deny(Reason::PolicyDeny)).grants(vec![gs(plugin("a"), "pane.send", A, Once)]).pol(Pol { deny: vec!["pane.send"], ..Pol::default() }),
        case("policy deny beats a grant on the resource", plugin("a"), net, Want::Deny(Reason::PolicyDeny)).on("api.example.com:443")
            .grants(vec![(Who::Subject(plugin("a")), net, Some("api.example.com:443"), A, Always)]).pol(Pol { deny: vec![net], ..Pol::default() }),
        case("policy deny `*` stops the user too", user(), "tunnel.start", Want::Deny(Reason::PolicyDeny)).pol(Pol { deny: vec!["*"], ..Pol::default() }),
        case("policy deny prefix does not touch other words", plugin("a"), "pane.send", Want::Ask(E, ONCE)).pol(Pol { deny: vec!["net.*"], ..Pol::default() }),
        case("policy deny of the agent levels", ai(), "ai.agent.read", Want::Deny(Reason::PolicyDeny)).pol(Pol { deny: vec!["ai.agent.*"], ..Pol::default() }),
        // ---- ceilings ----
        case("ceiling Ask caps an Allow grant (always does not hold)", plugin("a"), net, Want::Ask(K, SESS)).grants(vec![gs(plugin("a"), net, A, Always)]).pol(Pol { ceiling: vec![(net, K)], ..Pol::default() }),
        case("ceiling Ask: a session answer holds", plugin("a"), net, Want::Allow).grants(vec![gs(plugin("a"), net, A, Session)]).pol(Pol { ceiling: vec![(net, K)], ..Pol::default() }),
        case("ceiling AskEach caps a session grant", plugin("a"), net, Want::Ask(E, ONCE)).grants(vec![gs(plugin("a"), net, A, Session)]).pol(Pol { ceiling: vec![(net, E)], ..Pol::default() }),
        case("ceiling AskEach: a once answer holds", plugin("a"), net, Want::Allow).grants(vec![gs(plugin("a"), net, A, Once)]).pol(Pol { ceiling: vec![(net, E)], ..Pol::default() }),
        case("ceiling Deny", user(), net, Want::Deny(Reason::Ceiling)).pol(Pol { ceiling: vec![(net, D)], ..Pol::default() }),
        case("ceiling Allow loosens nothing", plugin("a"), net, Want::Ask(K, ALL3)).pol(Pol { ceiling: vec![(net, A)], ..Pol::default() }),
        case("ceiling caps the user as well", user(), "ai.chat", Want::Ask(E, ONCE)).pol(Pol { ceiling: vec![("ai.*", E)], ..Pol::default() }),
        case("ceiling: exact beats prefix (lifted right)", user(), "dock.command", Want::Ask(K, SESS)).pol(Pol { ceiling: vec![("dock.*", D), ("dock.command", K)], ..Pol::default() }),
        case("ceiling: exact beats prefix (other right)", user(), "dock.menu", Want::Deny(Reason::Ceiling)).pol(Pol { ceiling: vec![("dock.*", D), ("dock.command", K)], ..Pol::default() }),
        case("ceiling: longer prefix beats shorter", user(), "dock.pane.header", Want::Allow).pol(Pol { ceiling: vec![("dock.*", D), ("dock.pane.*", A)], ..Pol::default() }),
        case("ceiling: `*` is the weakest", user(), "dock.menu", Want::Ask(K, SESS)).pol(Pol { ceiling: vec![("*", D), ("dock.*", K)], ..Pol::default() }),
        case("ceiling: equal patterns, the stricter wins", user(), "dock.menu", Want::Deny(Reason::Ceiling)).pol(Pol { ceiling: vec![("dock.*", K), ("dock.*", D)], ..Pol::default() }),
        // ---- locks ----
        case("lock: an earlier Allow grant stops counting", plugin("a"), net, Want::Ask(K, ALL3)).grants(vec![gs(plugin("a"), net, A, Always)]).pol(Pol { lock: vec![net], ..Pol::default() }),
        case("lock: an earlier Deny grant stops counting too", user(), net, Want::Allow).grants(vec![gs(user(), net, D, Always)]).pol(Pol { lock: vec!["net.*"], ..Pol::default() }),
        case("lock with a ceiling is the administrator's level", plugin("a"), net, Want::Deny(Reason::Ceiling)).grants(vec![gs(plugin("a"), net, A, Always)]).pol(Pol { lock: vec![net], ceiling: vec![(net, D)], ..Pol::default() }),
        // ---- resource lists ----
        case("only: listed host with a grant", plugin("a"), net, Want::Allow).on("api.example.com:443").grants(vec![gs(plugin("a"), net, A, Always)]).pol(Pol { only: vec![(net, vec!["api.example.com:443"])], ..Pol::default() }),
        case("only: another host", plugin("a"), net, Want::Deny(Reason::ResourceNotAllowed)).on("evil.example.org:443").grants(vec![gs(plugin("a"), net, A, Always)]).pol(Pol { only: vec![(net, vec!["api.example.com:443"])], ..Pol::default() }),
        case("only: another port", plugin("a"), net, Want::Deny(Reason::ResourceNotAllowed)).on("api.example.com:8443").pol(Pol { only: vec![(net, vec!["api.example.com:443"])], ..Pol::default() }),
        case("only: *.suffix does not cover the suffix itself", plugin("a"), net, Want::Deny(Reason::ResourceNotAllowed)).on("example.com:443").pol(Pol { only: vec![(net, vec!["*.example.com:443"])], ..Pol::default() }),
        case("only: *.suffix covers a sub host", plugin("a"), net, Want::Ask(K, ALL3)).on("a.example.com:443").pol(Pol { only: vec![(net, vec!["*.example.com:443"])], ..Pol::default() }),
        case("only: an empty list allows nothing", user(), "ai.chat", Want::Deny(Reason::ResourceNotAllowed)).on("api.openai.example").pol(Pol { only: vec![("ai.chat", vec![])], ..Pol::default() }),
        case("only: a request without a resource is refused", user(), "ai.chat", Want::Deny(Reason::ResourceNotAllowed)).pol(Pol { only: vec![("ai.chat", vec!["ai.example.org"])], ..Pol::default() }),
        case("only: tunnel kinds", user(), "tunnel.start", Want::Deny(Reason::ResourceNotAllowed)).on("remote").pol(Pol { only: vec![("tunnel.start", vec!["local", "socks"])], ..Pol::default() }),
        case("only: all matching lists must agree", user(), "ai.chat", Want::Deny(Reason::ResourceNotAllowed)).on("ai.example.org").pol(Pol { only: vec![("ai.chat", vec!["ai.example.org"]), ("ai.*", vec!["other.example.org"])], ..Pol::default() }),
        case("never: forbidden relay, other case", user(), "remote.relay.connect", Want::Deny(Reason::ResourceForbidden)).on("Relay.Other.Example").pol(Pol { never: vec![("remote.relay.connect", vec!["relay.other.example"])], ..Pol::default() }),
        case("never beats only", user(), "remote.relay.connect", Want::Deny(Reason::ResourceForbidden)).on("relay.other.example")
            .pol(Pol { only: vec![("remote.relay.connect", vec!["*.other.example"])], never: vec![("remote.relay.connect", vec!["relay.other.example"])], ..Pol::default() }),
        case("never: other resources pass", user(), "remote.relay.connect", Want::Allow).on("relay.corp.example").pol(Pol { never: vec![("remote.relay.connect", vec!["relay.other.example"])], ..Pol::default() }),
        // ---- grants ----
        case("a Deny grant stops the user", user(), net, Want::Deny(Reason::Denied)).grants(vec![gs(user(), net, D, Always)]),
        case("the subject's grant beats the kind's", plugin("a"), net, Want::Allow).grants(vec![(Who::Kind(SubjectKind::Plugin), net, None, D, Always), gs(plugin("a"), net, A, Always)]),
        case("the kind's grant reaches other plugins", plugin("b"), net, Want::Deny(Reason::Denied)).grants(vec![(Who::Kind(SubjectKind::Plugin), net, None, D, Always), gs(plugin("a"), net, A, Always)]),
        case("a session grant beats an always grant", plugin("a"), net, Want::Deny(Reason::Denied)).grants(vec![gs(plugin("a"), net, A, Always), gs(plugin("a"), net, D, Session)]),
        case("Lua grants are separate from the plugin's", lua("a"), net, Want::Ask(K, ALL3)).grants(vec![gs(plugin("a"), net, A, Always)]),
        case("an Ask grant keeps asking", user(), net, Want::Ask(K, ALL3)).grants(vec![gs(user(), net, K, Always)]),
        case("an Ask grant for a script is a Deny", script(), "secrets.read", Want::Deny(Reason::NotAskable(K))).grants(vec![gs(script(), "secrets.read", K, Always)]),
        case("agent: a folder grant holds for that folder", ai(), "fs.read", Want::Allow).on("/home/u/logs").grants(vec![(Who::Subject(ai()), "fs.read", Some("/home/u/logs"), A, Always)]),
        case("agent: another folder asks", ai(), "fs.read", Want::Ask(K, ALL3)).on("/home/u/other").grants(vec![(Who::Subject(ai()), "fs.read", Some("/home/u/logs"), A, Always)]),
        case("a once grant answers an Ask", plugin("a"), "pane.read", Want::Allow).grants(vec![gs(plugin("a"), "pane.read", A, Once)]),
    ]
}

#[test]
fn the_decision_table() {
    let table = cases();
    assert!(table.len() >= 60, "{} cases", table.len());
    for c in &table {
        let e = engine_for(c);
        let req = Request {
            subject: c.subject.clone(),
            right: r(c.right),
            resource: c.resource.map(str::to_owned),
            why: None,
        };
        let got = e.decide(&req);
        let ok = match (&c.want, &got) {
            (Want::Allow, Decision::Allow) => true,
            (Want::Deny(a), Decision::Deny(b)) => a == b,
            (Want::Ask(l, s), Decision::Ask(p)) => p.level == *l && p.scopes == *s,
            _ => false,
        };
        assert!(ok, "{}: wanted {:?}, got {:?}", c.name, c.want, got);
        assert_eq!(
            e.decide(&req),
            got,
            "{}: decide is not deterministic",
            c.name
        );
    }
}

#[test]
fn grants_are_refused_where_they_cannot_work() {
    let mut e = Engine::new();
    let p = plugin("a");
    assert_eq!(
        e.grant(&p, &r("exec.run"), A, Always),
        Err(GrantError::NotGrantable)
    );
    assert_eq!(
        e.grant(&lua("a"), &r("fs.read"), A, Always),
        Err(GrantError::NotGrantable)
    );
    assert_eq!(
        e.grant(&p, &r("tunnel.start"), A, Always),
        Err(GrantError::NotGrantable)
    );
    assert_eq!(
        e.grant(&p, &r("nope"), A, Always),
        Err(GrantError::UnknownRight)
    );
    assert_eq!(
        e.grant(&p, &r("net.fetch"), D, Once),
        Err(GrantError::BadScope)
    );
    e.load_policy(Policy {
        lock: vec![pat("net.*")],
        ..Policy::default()
    });
    assert_eq!(
        e.grant(&p, &r("net.fetch"), A, Always),
        Err(GrantError::Locked)
    );
    assert!(e.is_locked(&r("net.token")) && !e.is_locked(&r("pane.send")));
    assert!(e.log().is_empty(), "a refused grant leaves no line");
}

#[test]
fn a_once_grant_is_used_up_by_check_but_not_by_decide() {
    let mut e = Engine::new();
    let req = Request::new(plugin("a"), "pane.send");
    e.grant(&plugin("a"), &r("pane.send"), A, Once).unwrap();
    assert_eq!(e.decide(&req), Decision::Allow);
    assert_eq!(e.decide(&req), Decision::Allow);
    assert_eq!(e.check(&req, 10), Decision::Allow);
    assert!(matches!(e.check(&req, 11), Decision::Ask(_)));
}

#[test]
fn the_session_ends_and_grants_with_an_end_expire() {
    let mut e = Engine::new();
    let req = Request::new(plugin("a"), "net.fetch");
    e.grant(&plugin("a"), &r("net.fetch"), A, Session).unwrap();
    e.grant(&plugin("a"), &r("pane.read"), A, Once).unwrap();
    e.grant_with(
        Who::Subject(ai()),
        &r("ai.agent.autonomous"),
        None,
        Grant {
            level: A,
            scope: Session,
            until: Some(100),
        },
    )
    .unwrap();
    let auto = Request::new(ai(), "ai.agent.autonomous");
    assert_eq!(e.check(&auto, 99), Decision::Allow);
    assert_eq!(e.check(&auto, 100), Decision::Deny(Reason::Default));
    assert_eq!(e.decide(&req), Decision::Allow);
    e.end_session();
    assert!(matches!(e.decide(&req), Decision::Ask(_)));
    assert!(matches!(
        e.decide(&Request::new(plugin("a"), "pane.read")),
        Decision::Ask(_)
    ));
}

#[test]
fn revoke_and_forget_remove_grants() {
    let mut e = Engine::new();
    let a = plugin("a");
    e.grant(&a, &r("net.fetch"), A, Always).unwrap();
    e.grant(&a, &r("pane.send"), A, Session).unwrap();
    e.revoke(&Who::Subject(a.clone()), &r("net.fetch"), None);
    assert!(matches!(
        e.decide(&Request::new(a.clone(), "net.fetch")),
        Decision::Ask(_)
    ));
    assert_eq!(
        e.decide(&Request::new(a.clone(), "pane.send")),
        Decision::Allow
    );
    e.forget_subject(&a);
    assert!(matches!(
        e.decide(&Request::new(a, "pane.send")),
        Decision::Ask(_)
    ));
}

#[test]
fn the_prompt_carries_what_the_gui_needs() {
    let e = Engine::new();
    let req = Request::new(plugin("a"), "net.fetch")
        .on("api.example.com:443")
        .because("weather");
    let Decision::Ask(p) = e.decide(&req) else {
        panic!("asked")
    };
    assert_eq!(p.subject, plugin("a"));
    assert_eq!(p.resource.as_deref(), Some("api.example.com:443"));
    assert_eq!(p.why.as_deref(), Some("weather"));
    assert!(p.powerful);
}

#[test]
fn the_audit_log_is_bounded_and_keeps_no_secrets() {
    let mut e = Engine::new();
    e.set_log_limit(20);
    // A secret's name is logged, a command line is not, the reason never.
    e.check(
        &Request::new(script(), "secrets.read")
            .on("db-password")
            .because("reason-one"),
        5,
    );
    e.check(
        &Request::new(ai(), "ai.agent.confirm")
            .on("curl -H 'Authorization: Bearer s3cret' x")
            .because("reason-two"),
        6,
    );
    let first = e.log()[0].clone();
    assert_eq!(first.resource.as_deref(), Some("db-password"));
    assert_eq!(first.time, 5);
    assert_eq!(first.outcome, Outcome::Deny(Reason::NotAskable(E)));
    assert_eq!(e.log()[1].resource, None);
    let dump = format!("{:?}", e.log());
    assert!(!dump.contains("s3cret") && !dump.contains("reason-"));
    for i in 0..500u64 {
        e.check(
            &Request::new(user(), "net.fetch").on(&format!("h{i}")),
            10 + i,
        );
        assert!(e.log().len() <= 20);
    }
    assert_eq!(
        e.log().last().unwrap().resource.as_deref(),
        Some("h499"),
        "the newest stay"
    );
    assert!(e.dropped() > 480);
    // A long resource is cut, control characters go.
    let long = format!("a\u{7}{}", "b".repeat(1000));
    e.check(&Request::new(user(), "net.fetch").on(&long), 1);
    let line = e.log().last().unwrap().resource.clone().unwrap();
    assert!(line.chars().count() <= 200 && !line.contains('\u{7}'));
}

#[test]
fn grants_and_policy_changes_are_logged() {
    let mut e = Engine::new();
    e.grant(&plugin("a"), &r("net.fetch"), A, Always).unwrap();
    e.revoke(&Who::Subject(plugin("a")), &r("net.fetch"), None);
    let o: Vec<_> = e.log().iter().map(|a| a.outcome).collect();
    assert_eq!(o, vec![Outcome::Granted(A, Always), Outcome::Revoked]);
}

#[test]
fn stored_grants_come_back_and_bad_ones_are_skipped() {
    let mut e = Engine::new();
    e.grant(&plugin("a"), &r("net.fetch"), A, Always).unwrap();
    e.grant(&plugin("a"), &r("pane.send"), A, Session).unwrap();
    e.grant(&plugin("a"), &r("pane.read"), A, Once).unwrap();
    let stored = e.persistent_grants();
    assert_eq!(stored.len(), 1, "only Always is stored");
    let key = |who: Who, right: &str| GrantKey {
        who,
        right: r(right),
        resource: None,
    };
    let always = Grant {
        level: A,
        scope: Always,
        until: None,
    };
    let mut fresh = Engine::new();
    fresh.load_policy(Policy {
        lock: vec![pat("pane.git")],
        ..Policy::default()
    });
    let mut records = stored;
    records.extend([
        GrantRecord {
            key: key(Who::Subject(plugin("a")), "no.such"),
            grant: always,
        },
        GrantRecord {
            key: key(Who::Subject(plugin("a")), "exec.run"),
            grant: always,
        },
        GrantRecord {
            key: key(Who::Subject(plugin("a")), "pane.git"),
            grant: always,
        },
        GrantRecord {
            key: key(Who::Subject(plugin("a")), "pane.read"),
            grant: Grant {
                scope: Session,
                ..always
            },
        },
    ]);
    assert_eq!(fresh.restore_grants(records), 4);
    assert_eq!(
        fresh.decide(&Request::new(plugin("a"), "net.fetch")),
        Decision::Allow
    );
}

#[test]
fn a_policy_loaded_later_still_wins_over_stored_grants() {
    let mut e = Engine::new();
    e.grant(&plugin("a"), &r("net.fetch"), A, Always).unwrap();
    assert_eq!(
        e.decide(&Request::new(plugin("a"), "net.fetch")),
        Decision::Allow
    );
    e.load_policy(Policy {
        deny: vec![pat("net.*")],
        ..Policy::default()
    });
    assert_eq!(
        e.decide(&Request::new(plugin("a"), "net.fetch")),
        Decision::Deny(Reason::PolicyDeny)
    );
    e.load_policy(Policy::default());
    assert_eq!(
        e.decide(&Request::new(plugin("a"), "net.fetch")),
        Decision::Allow,
        "the grant was never lost"
    );
}

#[test]
fn every_2x_plugin_right_maps_to_rights_that_exist() {
    let c = Catalog::builtin();
    for (old, new) in V2_PLUGIN_RIGHTS {
        assert!(!new.is_empty(), "{old}");
        for id in new {
            assert!(c.get(&r(id)).is_some(), "{old} -> {id}");
        }
    }
    let olds: std::collections::BTreeSet<_> = V2_PLUGIN_RIGHTS.iter().map(|(o, _)| *o).collect();
    assert_eq!(olds.len(), 25);
    // The dock points of the page each have a right.
    for id in [
        "dock.sidebar",
        "dock.pane",
        "dock.pane.header",
        "dock.pane.footer",
        "dock.mark",
        "dock.hover",
        "dock.menu",
        "dock.command",
        "dock.topbar",
        "dock.statusbar",
        "dock.settings",
    ] {
        assert!(c.get(&r(id)).is_some(), "{id}");
    }
}

// ---- a rule that holds for every input ----

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*: deterministic, good enough to cover the combinations
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

const ROLES: &[&str] = &[
    "admin", "approver", "member", "own", "trusted", "guest", "viewer", "x",
];
const RESOURCES: &[&str] = &[
    "a.example.com:443",
    "example.com:443",
    "b.example.org:443",
    "db",
    "/home/u/x",
    "local",
    "remote",
    "f1",
];
const PATTERNS: &[&str] = &[
    "*",
    "dock.*",
    "net.*",
    "net.fetch",
    "pane.*",
    "pane.send",
    "secrets.*",
    "ai.*",
    "ai.agent.*",
    "relay.*",
    "remote.*",
    "events.*",
    "dock.pane.*",
];

fn random_pattern(g: &mut Rng, rights: &[Right]) -> RightPattern {
    if g.below(2) == 0 {
        pat(PATTERNS[g.below(PATTERNS.len())])
    } else {
        RightPattern::parse(g.pick(rights).as_str()).unwrap()
    }
}

fn random_list(g: &mut Rng) -> Vec<String> {
    let mut v: Vec<String> = (0..g.below(3))
        .map(|_| (*g.pick(RESOURCES)).to_owned())
        .collect();
    if g.below(3) == 0 {
        v.push("*.example.com:443".to_owned());
    }
    v
}

fn random_subject(g: &mut Rng) -> Subject {
    match g.below(8) {
        0 => Subject::User,
        1 | 2 => plugin(["a", "b"][g.below(2)]),
        3 => lua("a"),
        4 => ai(),
        5 => script(),
        _ => relay(ROLES[g.below(ROLES.len())]),
    }
}

type Made = Vec<(Who, Right, Option<String>)>;

fn random_engine(g: &mut Rng, rights: &[Right]) -> (Engine, Policy, Made) {
    let mut e = Engine::new();
    let mut made = Vec::new();
    for _ in 0..g.below(30) {
        let who = if g.below(4) == 0 {
            Who::Kind(*g.pick(&SubjectKind::ALL))
        } else {
            Who::Subject(random_subject(g))
        };
        let level = *g.pick(&Level::ALL);
        let scope = *g.pick(&[Once, Session, Always]);
        let res = (g.below(3) == 0).then(|| (*g.pick(RESOURCES)).to_owned());
        let right = g.pick(rights).clone();
        // Invalid combinations are refused; that is part of the input space.
        if e.grant_with(
            who.clone(),
            &right,
            res.clone(),
            Grant {
                level,
                scope,
                until: None,
            },
        )
        .is_ok()
        {
            made.push((who, right, res));
        }
    }
    let policy = Policy {
        deny: (0..g.below(3)).map(|_| random_pattern(g, rights)).collect(),
        ceiling: (0..g.below(4))
            .map(|_| (random_pattern(g, rights), *g.pick(&Level::ALL)))
            .collect(),
        lock: (0..g.below(3)).map(|_| random_pattern(g, rights)).collect(),
        only: (0..g.below(2))
            .map(|_| (random_pattern(g, rights), random_list(g)))
            .collect(),
        never: (0..g.below(2))
            .map(|_| (random_pattern(g, rights), random_list(g)))
            .collect(),
    };
    e.load_policy(policy.clone());
    (e, policy, made)
}

#[test]
fn decide_never_allows_against_a_deny_rule_and_the_other_invariants_hold() {
    let rights: Vec<Right> = Catalog::builtin()
        .entries()
        .map(|e| e.right.clone())
        .collect();
    let mut g = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut allowed, mut asked, mut denied) = (0, 0, 0);
    for _ in 0..400 {
        let (engine, policy, made) = random_engine(&mut g, &rights);
        // Same policy, no grants: what a locked right must fall back to.
        let mut bare = Engine::new();
        bare.load_policy(policy.clone());
        for _ in 0..60 {
            // Half of the requests aim at something that was granted.
            let (subject, right, resource) = match made.get(g.below(made.len().max(1) * 2)) {
                Some((who, right, res)) => {
                    let subject = match who {
                        Who::Subject(s) => s.clone(),
                        Who::Kind(_) => random_subject(&mut g),
                    };
                    (
                        subject,
                        right.clone(),
                        res.clone()
                            .or_else(|| (g.below(2) == 0).then(|| (*g.pick(RESOURCES)).to_owned())),
                    )
                }
                None => (
                    random_subject(&mut g),
                    g.pick(&rights).clone(),
                    (g.below(4) != 0).then(|| (*g.pick(RESOURCES)).to_owned()),
                ),
            };
            let req = Request {
                subject: subject.clone(),
                right: right.clone(),
                resource: resource.clone(),
                why: None,
            };
            let d = engine.decide(&req);
            assert_eq!(engine.decide(&req), d, "deterministic");
            match &d {
                Decision::Allow => allowed += 1,
                Decision::Ask(_) => asked += 1,
                Decision::Deny(_) => denied += 1,
            }

            let hit = |l: &[String]| {
                resource
                    .as_deref()
                    .is_some_and(|x| l.iter().any(|e| resource_matches(e, x)))
            };
            let must_deny = policy.deny.iter().any(|p| p.matches(&right))
                || policy
                    .never
                    .iter()
                    .any(|(p, l)| p.matches(&right) && hit(l))
                || policy
                    .only
                    .iter()
                    .any(|(p, l)| p.matches(&right) && !hit(l));
            if must_deny {
                assert!(
                    matches!(d, Decision::Deny(_)),
                    "{req:?} allowed against a deny rule: {d:?}"
                );
            }

            // The strongest ceiling that matches is Deny: no Allow.
            let top = policy
                .ceiling
                .iter()
                .filter(|(p, _)| p.matches(&right))
                .map(|(p, l)| (p.specificity(), *l))
                .max();
            if let Some((_, D)) = top {
                assert!(
                    matches!(d, Decision::Deny(_)),
                    "{req:?} allowed under a Deny ceiling: {d:?}"
                );
            }
            // Under a ceiling of Ask or stricter nothing is free without an answer: Allow needs a
            // Once grant (or, for Ask, a Session grant), which a locked right or a kind that
            // cannot be granted never has.
            if let Some((_, c)) = top {
                if c >= K && d == Decision::Allow {
                    assert!(bare.decide(&req) != Decision::Allow, "{req:?}");
                }
            }

            if !subject.kind().can_ask() {
                assert!(
                    !matches!(d, Decision::Ask(_)),
                    "{req:?} asked a subject that cannot answer"
                );
            }
            if let Decision::Ask(p) = &d {
                assert!(p.level == K || p.level == E);
                assert!(!p.scopes.is_empty() && (p.level != E || p.scopes == [Once]));
            }
            if policy.lock.iter().any(|p| p.matches(&right)) {
                assert_eq!(
                    d,
                    bare.decide(&req),
                    "{req:?}: a locked right ignores grants"
                );
            }
            // The user's grants never make a right free that no grant can open.
            let entry = engine.catalog().get(&right).unwrap();
            if !entry.grantable_to(subject.kind()) {
                assert_eq!(
                    d,
                    bare.decide(&req),
                    "{req:?}: not grantable, so grants cannot count"
                );
            }
        }
    }
    assert!(
        allowed > 200 && asked > 200 && denied > 200,
        "the generator covers all outcomes: {allowed} {asked} {denied}"
    );
}

#[test]
fn the_strictest_policy_switches_everything_off_and_names_real_rights() {
    let p = Policy::strictest();
    let c = Catalog::builtin();
    for pat in &p.deny {
        assert!(
            c.entries().any(|e| pat.matches(&e.right)),
            "{pat} covers nothing"
        );
    }
    let e = {
        let mut e = Engine::new();
        e.load_policy(p);
        e
    };
    for right in [
        "plugin.run",
        "net.token",
        "tunnel.start",
        "ai.agent.read",
        "remote.pair",
        "share.view",
        "library.use",
        "rules.auto",
    ] {
        let d = e.decide(&Request::new(Subject::User, right));
        if right == "net.token" {
            assert_eq!(d, Decision::Allow, "{right}: not a feature of the policy");
        } else {
            assert_eq!(d, Decision::Deny(Reason::PolicyDeny), "{right}");
        }
    }
}
