// SPDX-License-Identifier: GPL-3.0-or-later
//! More properties of the rights engine (a small deterministic generator, no extra crate):
//! nothing is allowed from nothing, a stricter policy never lets more through, the stored grants
//! come back as they were, the overlay of `decide_with` leaves no trace, and the pattern and
//! resource matchers hold against hostile text.

use patina_rights::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

const RESOURCES: [&str; 8] = [
    "a.example.com:443",
    "example.com:443",
    "evil.example",
    "evil.example:8443",
    "db",
    "/home/u/x",
    "ä.example.com:443",
    "",
];
const ROLES: [&str; 5] = ["admin", "member", "own", "viewer", "nobody"];

fn rights() -> Vec<Right> {
    Catalog::builtin()
        .entries()
        .map(|e| e.right.clone())
        .collect()
}

fn subject(r: &mut Rng) -> Subject {
    match r.below(7) {
        0 => Subject::User,
        1 => Subject::Plugin(PluginId("p".into())),
        2 => Subject::Lua(PluginId("p".into())),
        3 => Subject::Ai { agent: "x".into() },
        4 => Subject::Script { name: "s".into() },
        _ => Subject::Relay {
            role: (*r.pick(&ROLES)).to_owned(),
        },
    }
}

use patina_ids::PluginId;

fn request(r: &mut Rng, rights: &[Right]) -> Request {
    Request {
        subject: subject(r),
        right: r.pick(rights).clone(),
        resource: (r.below(4) != 0).then(|| (*r.pick(&RESOURCES)).to_owned()),
        why: None,
    }
}

fn strict(d: &Decision) -> u8 {
    match d {
        Decision::Allow => 0,
        Decision::Ask(p) if p.level == Level::Ask => 1,
        Decision::Ask(_) => 2,
        Decision::Deny(_) => 3,
    }
}

fn pattern(r: &mut Rng, rights: &[Right]) -> RightPattern {
    let id = r.pick(rights).as_str().to_owned();
    let text = match r.below(3) {
        0 => id,
        1 => {
            let head = id.split('.').next().unwrap().to_owned();
            format!("{head}.*")
        }
        _ => "*".to_owned(),
    };
    RightPattern::parse(&text).unwrap()
}

fn list(r: &mut Rng) -> Vec<String> {
    (0..r.below(3))
        .map(|_| (*r.pick(&RESOURCES)).to_owned())
        .filter(|s| valid_resource_pattern(s))
        .collect()
}

fn grants(e: &mut Engine, r: &mut Rng, rights: &[Right], n: usize) {
    for _ in 0..n {
        let who = if r.below(4) == 0 {
            Who::Kind(*r.pick(&SubjectKind::ALL))
        } else {
            Who::Subject(subject(r))
        };
        let scope = *r.pick(&[Scope::Once, Scope::Session, Scope::Always]);
        let _ = e.grant_with(
            who,
            r.pick(rights),
            (r.below(3) == 0).then(|| (*r.pick(&RESOURCES)).to_owned()),
            Grant {
                level: *r.pick(&Level::ALL),
                scope,
                until: (r.below(5) == 0).then(|| 50 + r.below(100) as u64),
            },
        );
    }
}

#[test]
fn nothing_is_allowed_from_nothing() {
    let rights = rights();
    let catalog = Catalog::builtin();
    let e = Engine::new();
    let mut r = Rng(1);
    for _ in 0..5000 {
        let req = request(&mut r, &rights);
        let entry = catalog.get(&req.right).unwrap();
        let level = entry.default_level(&req.subject);
        let d = e.decide(&req);
        // no grant, no policy: the answer is the default of the catalogue
        match level {
            Level::Allow => assert_eq!(d, Decision::Allow, "{req:?}"),
            Level::Deny => assert!(matches!(d, Decision::Deny(_)), "{req:?}"),
            _ => assert!(
                matches!(d, Decision::Ask(_) | Decision::Deny(Reason::NotAskable(_))),
                "{req:?}: {d:?}"
            ),
        }
    }
    // a right that is not in the catalogue is refused for everyone, whatever is granted
    let mut e = Engine::new();
    for kind in SubjectKind::ALL {
        assert_eq!(
            e.grant_with(
                Who::Kind(kind),
                &Right("no.such.right".into()),
                None,
                Grant {
                    level: Level::Allow,
                    scope: Scope::Always,
                    until: None
                }
            ),
            Err(GrantError::UnknownRight)
        );
    }
    for s in [subject(&mut r), Subject::User] {
        assert_eq!(
            e.decide(&Request::new(s, "no.such.right")),
            Decision::Deny(Reason::UnknownRight)
        );
    }
}

#[test]
fn a_stricter_policy_never_lets_more_through() {
    let rights = rights();
    let mut r = Rng(2);
    let mut stricter = 0;
    for _ in 0..600 {
        let mut e = Engine::new();
        let n = r.below(25);
        grants(&mut e, &mut r, &rights, n);
        e.tick(10);
        let base = Policy {
            deny: (0..r.below(2)).map(|_| pattern(&mut r, &rights)).collect(),
            only: (0..r.below(2))
                .map(|_| (pattern(&mut r, &rights), list(&mut r)))
                .collect(),
            ..Policy::default()
        };
        e.load_policy(base.clone());
        // one more rule of a kind that only takes away
        let mut more = base.clone();
        match r.below(3) {
            0 => more.deny.push(pattern(&mut r, &rights)),
            1 => more.never.push((pattern(&mut r, &rights), list(&mut r))),
            _ => more.only.push((pattern(&mut r, &rights), list(&mut r))),
        }
        let mut e2 = e.clone();
        e2.load_policy(more.clone());
        for _ in 0..40 {
            let req = request(&mut r, &rights);
            let (a, b) = (e.decide(&req), e2.decide(&req));
            assert!(
                strict(&b) >= strict(&a),
                "{req:?}: {a:?} became {b:?} under {more:?}"
            );
            stricter += usize::from(strict(&b) > strict(&a));
        }
        // a ceiling where none covers the right yet only takes away as well
        let right = r.pick(&rights).clone();
        if !base.ceiling.iter().any(|(p, _)| p.matches(&right)) {
            let mut c = base.clone();
            c.ceiling.push((
                RightPattern::parse(right.as_str()).unwrap(),
                *r.pick(&Level::ALL),
            ));
            let mut e3 = e.clone();
            e3.load_policy(c);
            for _ in 0..10 {
                let mut req = request(&mut r, &rights);
                req.right = right.clone();
                assert!(
                    strict(&e3.decide(&req)) >= strict(&e.decide(&req)),
                    "{req:?}"
                );
            }
        }
    }
    assert!(
        stricter > 100,
        "the generator reaches the cases: {stricter}"
    );
}

#[test]
fn stored_grants_come_back_the_same_and_the_overlay_leaves_no_trace() {
    let rights = rights();
    let mut r = Rng(3);
    for n in 0..300 {
        let mut e = Engine::new();
        let count = r.below(30);
        grants(&mut e, &mut r, &rights, count);
        let pol = Policy {
            deny: (0..r.below(2)).map(|_| pattern(&mut r, &rights)).collect(),
            ..Policy::default()
        };
        e.load_policy(pol.clone());

        // what the app stores comes back into a fresh engine with the same policy
        let stored = e.persistent_grants();
        let mut fresh = Engine::new();
        fresh.load_policy(pol);
        let skipped = fresh.restore_grants(stored.clone());
        assert_eq!(
            skipped, 0,
            "#{n}: the engine's own grants are all restorable"
        );
        assert_eq!(fresh.persistent_grants(), stored, "#{n}");
        for _ in 0..30 {
            let req = request(&mut r, &rights);
            // the `Always` grants are the same; session and once ones are not stored, so compare
            // against the engine with its session ended
            let mut ended = e.clone();
            ended.end_session();
            assert_eq!(fresh.decide(&req), ended.decide(&req), "#{n} {req:?}");
        }

        // the overlay of decide_with / check_with leaves the engine as it was
        let before: Vec<GrantRecord> = e.standing_grants();
        let overlay: Vec<GrantRecord> = (0..r.below(4))
            .map(|_| GrantRecord {
                key: GrantKey {
                    who: Who::Kind(*r.pick(&SubjectKind::ALL)),
                    right: r.pick(&rights).clone(),
                    resource: None,
                },
                grant: Grant {
                    level: *r.pick(&Level::ALL),
                    scope: Scope::Session,
                    until: None,
                },
            })
            .collect();
        for _ in 0..10 {
            let req = request(&mut r, &rights);
            assert_eq!(e.decide_with(&req, &[]), e.decide(&req));
            let d = e.decide_with(&req, &overlay);
            let mut c = e.clone();
            let used = c.check_with(&req, 10, &overlay);
            assert_eq!(used, d, "#{n} {req:?}");
            assert_eq!(c.standing_grants(), before, "#{n}: the overlay stayed");
        }
    }
}

#[test]
fn grants_with_an_end_stop_counting_at_it() {
    let rights = rights();
    let mut r = Rng(4);
    for _ in 0..200 {
        let mut e = Engine::new();
        let right = r.pick(&rights).clone();
        let who = Subject::Plugin(PluginId("p".into()));
        let until = 100 + r.below(50) as u64;
        if e.grant_with(
            Who::Subject(who.clone()),
            &right,
            None,
            Grant {
                level: Level::Allow,
                scope: Scope::Session,
                until: Some(until),
            },
        )
        .is_err()
        {
            continue;
        }
        let req = Request {
            subject: who,
            right,
            resource: None,
            why: None,
        };
        assert_eq!(e.check(&req, until - 1), Decision::Allow);
        // at the end time the grant no longer counts: the answer is the default one
        assert_eq!(e.check(&req, until), Engine::new().decide(&req));
    }
}

#[test]
fn resource_matchers_hold_against_hostile_text() {
    let mut r = Rng(5);
    let alphabet = [
        "a", "b", ".", "*", ":", "443", "ä", "€", "💥", "-", " ", "\u{0}", "Example", "com",
    ];
    let text = |r: &mut Rng, max: usize| -> String {
        (0..r.below(max))
            .map(|_| *r.pick(&alphabet))
            .collect::<String>()
    };
    for _ in 0..30000 {
        let (p, s) = (text(&mut r, 6), text(&mut r, 8));
        let m = resource_matches(&p, &s);
        // the list that forbids covers at least what the list that allows covers
        if m {
            assert!(forbidden_matches(&p, &s), "{p:?} {s:?}");
        }
        // `*` covers all, an entry matches itself without regard to ASCII case
        assert!(resource_matches("*", &s));
        assert!(resource_matches(&p.to_ascii_uppercase(), &p) || p.contains('*'));
        // `*.suffix` is never the suffix itself and always a longer name ending in it
        if let Some(rest) = p.strip_prefix('*').filter(|x| x.starts_with('.')) {
            if m {
                assert!(
                    s.len() > rest.len()
                        && s.to_ascii_lowercase().ends_with(&rest.to_ascii_lowercase())
                );
            }
            assert!(!resource_matches(&p, rest));
        }
        // a port added to a forbidden name does not pass
        if !p.contains('*') && !p.is_empty() && !p.contains(':') {
            assert!(forbidden_matches(&p, &format!("{p}:8443")), "{p:?}");
        }
        let _ = valid_resource_pattern(&p);
        let _ = RightPattern::parse(&s);
    }
}

#[test]
fn right_patterns_match_like_the_naive_rule() {
    let rights = rights();
    let mut r = Rng(6);
    for _ in 0..3000 {
        let right = r.pick(&rights);
        let parts: Vec<&str> = right.as_str().split('.').collect();
        for cut in 0..=parts.len() {
            let text = if cut == 0 {
                "*".to_owned()
            } else if cut == parts.len() {
                right.as_str().to_owned()
            } else {
                format!("{}.*", parts[..cut].join("."))
            };
            let p = RightPattern::parse(&text).unwrap();
            assert!(p.matches(right), "{text} must match {right:?}");
            // never the bare prefix: `dock.*` is not `dock`
            if let Some(prefix) = text.strip_suffix(".*") {
                assert!(!p.matches(&Right(prefix.to_owned())));
            }
            // every other pattern of a deeper cut is more specific
            if cut > 0 && cut < parts.len() {
                let deeper = RightPattern::parse(right.as_str()).unwrap();
                assert!(deeper.specificity() > p.specificity());
            }
        }
    }
}
