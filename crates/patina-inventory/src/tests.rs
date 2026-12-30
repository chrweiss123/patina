// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use patina_ids::{HostKey, ModuleId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const CONFIG: &str = "\
# my servers
Host web1 web2
    HostName 10.0.0.%h.example
    User admin
    Port 2222
    ProxyJump jump@bastion.example:2200

Host db
    HostName db.internal
    User postgres
    User ignored

# patina: tags prod,Linux group datacenter
Host app-*  !app-test
    User deploy

# patina: tags DB group main
Host db2 db3
    HostName 192.168.1.5
Match host *.corp
    Include nothing.conf
    User nobody
Host *
    ServerAliveInterval 60
Include conf.d/*.conf
Include /etc/ssh/extra ~/more
";

fn names(hosts: &[Host]) -> Vec<&str> {
    hosts.iter().map(|h| h.name.as_str()).collect()
}

#[test]
fn reads_hosts_blocks_and_options() {
    let c = Inventory::parse_ssh_config(CONFIG, "config");
    assert_eq!(names(&c.hosts), ["web1", "web2", "db", "db2", "db3"]);
    let web1 = &c.hosts[0];
    assert_eq!(web1.hostname, "10.0.0.web1.example");
    assert_eq!(c.hosts[1].hostname, "10.0.0.web2.example");
    assert_eq!(web1.user.as_deref(), Some("admin"));
    assert_eq!(web1.port, Some(2222));
    assert_eq!(web1.meta["proxyjump"], "jump@bastion.example:2200");
    assert_eq!(web1.key, HostKey("ssh.web1".into()));
    assert_eq!(
        web1.source,
        Source::SshConfig {
            file: "config".into(),
            line: 2
        }
    );
    let db = &c.hosts[2];
    assert_eq!(
        db.user.as_deref(),
        Some("postgres"),
        "the first User of a block counts"
    );
    assert_eq!(db.hostname, "db.internal");
    assert!(c.issues.is_empty(), "{:?}", c.issues);
}

#[test]
fn patterns_are_not_hosts_but_kept() {
    let c = Inventory::parse_ssh_config(CONFIG, "config");
    assert!(c.hosts.iter().all(|h| !h.name.contains(['*', '?', '!'])));
    assert_eq!(c.patterns.len(), 2);
    assert_eq!(c.patterns[0].patterns, ["app-*", "!app-test"]);
    assert_eq!(c.patterns[0].user.as_deref(), Some("deploy"));
    assert_eq!(c.patterns[1].patterns, ["*"]);
    let applies: Vec<_> = c
        .matching_patterns("app-1")
        .iter()
        .map(|b| b.line)
        .collect();
    assert_eq!(applies.len(), 2);
    assert!(!c.patterns[0].applies_to("app-test"));
    assert!(c.patterns[0].applies_to("APP-9"));
    assert!(!c.patterns[0].applies_to("web"));
}

#[test]
fn tag_and_group_comments_apply_to_the_next_host_block_only() {
    let c = Inventory::parse_ssh_config(CONFIG, "config");
    // Above `Host app-*`: a pattern block takes no tags into hosts; above db2/db3: DB / main.
    let db2 = &c.hosts[3];
    assert_eq!(db2.tags.iter().collect::<Vec<_>>(), ["db"]);
    assert_eq!(db2.groups.iter().collect::<Vec<_>>(), ["main"]);
    assert_eq!(c.hosts[4].tags, db2.tags);
    assert!(c.hosts[0].tags.is_empty() && c.hosts[2].tags.is_empty());

    let c = Inventory::parse_ssh_config(
        "# patina: tags a\n\nHost one\n# patina: tags b\n# plain comment\nHost two\n# patina: group g\nUser x\nHost three\n# patina: tags=c,d groups=e,f\nHost four\n",
        "f",
    );
    assert!(c.hosts[0].tags.is_empty(), "a blank line drops the comment");
    assert_eq!(c.hosts[1].tags.iter().collect::<Vec<_>>(), ["b"]);
    assert!(
        c.hosts[2].groups.is_empty(),
        "another line in between drops it"
    );
    assert_eq!(c.hosts[3].tags.iter().collect::<Vec<_>>(), ["c", "d"]);
    assert_eq!(c.hosts[3].groups.iter().collect::<Vec<_>>(), ["e", "f"]);
}

#[test]
fn bad_patina_comments_are_issues() {
    let c = Inventory::parse_ssh_config("# patina: nonsense\n# patina: tags a,b c\nHost x\n", "f");
    assert_eq!(c.hosts[0].tags.len(), 3);
    assert_eq!(c.issues.len(), 1);
    assert_eq!(c.issues[0].line, 1);
    assert!(matches!(c.issues[0].kind, IssueKind::BadMeta(_)));
    let many: String = (0..40).map(|i| format!("t{i},")).collect();
    let c = Inventory::parse_ssh_config(&format!("# patina: tags {many}\nHost x\n"), "f");
    assert_eq!(c.hosts[0].tags.len(), MAX_LABELS);
    assert!(c.issues.iter().any(|i| i.kind == IssueKind::TooManyLabels));
}

#[test]
fn includes_come_back_as_requests() {
    let c = Inventory::parse_ssh_config(CONFIG, "config");
    let got: Vec<_> = c
        .includes
        .iter()
        .map(|i| (i.path.as_str(), i.relative))
        .collect();
    assert_eq!(
        got,
        [
            ("conf.d/*.conf", true),
            ("/etc/ssh/extra", false),
            ("~/more", false)
        ]
    );
    assert_eq!(c.includes[0].from_file, "config");
    // Match blocks are skipped with everything in them, including Include.
    assert!(c.includes.iter().all(|i| i.path != "nothing.conf"));
}

#[test]
fn extend_merges_an_included_file() {
    let mut main = Inventory::parse_ssh_config("Host a\n  User one\nHost b\n", "main");
    let inc = Inventory::parse_ssh_config(
        "Host a\n  User two\n  Port 2200\nHost c\n  HostName c.example\n",
        "inc",
    );
    main.extend(inc);
    assert_eq!(names(&main.hosts), ["a", "b", "c"]);
    assert_eq!(main.hosts[0].user.as_deref(), Some("one"));
    assert_eq!(main.hosts[0].port, Some(2200));
    let keys: std::collections::HashSet<_> = main.hosts.iter().map(|h| &h.key).collect();
    assert_eq!(keys.len(), 3);
}

#[test]
fn syntax_variants() {
    let c = Inventory::parse_ssh_config(
        "HOST=Alpha  \"beta\" 'gamma' # comment\nhostname = a.example\r\n  PORT 22\nUSER\n\tuser   spaced \n",
        "f",
    );
    assert_eq!(names(&c.hosts), ["Alpha", "beta", "gamma"]);
    assert_eq!(c.hosts[0].hostname, "a.example");
    assert_eq!(c.hosts[0].port, Some(22));
    assert_eq!(c.hosts[0].user.as_deref(), Some("spaced"));
    assert_eq!(c.hosts[0].key.0, "ssh.alpha");
}

#[test]
fn same_name_twice_merges_and_equal_slugs_get_distinct_keys() {
    let c = Inventory::parse_ssh_config(
        "Host Web\n  User a\nHost web\n  User b\nHost web\n  Port 1\n",
        "f",
    );
    assert_eq!(names(&c.hosts), ["Web", "web"]);
    assert_eq!(c.hosts[0].key.0, "ssh.web");
    assert_eq!(c.hosts[1].key.0, "ssh.web-2");
    assert_eq!(c.hosts[1].user.as_deref(), Some("b"));
    assert_eq!(c.hosts[1].port, Some(1));
}

#[test]
fn bad_names_and_values_are_reported_never_stored() {
    let bad = "Host -oProxyCommand=evil ok a/b ü ;rm \"x y\"\n  HostName \"bad host\"\n  User -x\n  Port 99999\n  Port 0\n  ProxyJump -oFoo\n  HostName \"-evil\"\n";
    let c = Inventory::parse_ssh_config(bad, "f");
    assert_eq!(names(&c.hosts), ["ok"]);
    assert_eq!(c.hosts[0].hostname, "ok");
    assert!(c.hosts[0].user.is_none() && c.hosts[0].port.is_none());
    assert!(c.hosts[0].meta.is_empty());
    let kinds: Vec<_> = c.issues.iter().map(|i| &i.kind).collect();
    assert!(
        kinds
            .iter()
            .filter(|k| matches!(k, IssueKind::BadName(_)))
            .count()
            >= 5,
        "{kinds:?}"
    );
    assert!(kinds.contains(&&IssueKind::BadValue("User")));
    assert!(kinds.contains(&&IssueKind::BadValue("Port")));
    assert!(kinds.contains(&&IssueKind::BadValue("ProxyJump")));
    assert!(kinds.contains(&&IssueKind::BadValue("HostName")));
    for h in &c.hosts {
        assert_eq!(h.validate(), Ok(()));
    }
}

#[test]
fn ipv6_and_proxyjump_forms() {
    let c = Inventory::parse_ssh_config(
        "Host v6\n  HostName fe80::1%eth0\n  ProxyJump a@h1,[::1]:22,h2:2200\nHost none\n  ProxyJump none\n",
        "f",
    );
    assert_eq!(c.hosts[0].hostname, "fe80::1%eth0");
    assert_eq!(c.hosts[0].meta["proxyjump"], "a@h1,[::1]:22,h2:2200");
    assert!(c.hosts[1].meta.is_empty());
    assert!(c.issues.is_empty(), "{:?}", c.issues);
}

#[test]
fn unterminated_quotes_and_long_lines() {
    let long = format!("Host {}\nHost ok\n", "a".repeat(MAX_LINE));
    let c = Inventory::parse_ssh_config(&format!("Host \"open\nUser x\n{long}"), "f");
    assert_eq!(names(&c.hosts), ["ok"]);
    assert_eq!(c.issues[0].kind, IssueKind::BadQuoting);
    assert_eq!(c.issues[1].kind, IssueKind::LineTooLong);
    // A name that is too long as a host name.
    let c = Inventory::parse_ssh_config(&format!("Host {}\n", "a".repeat(300)), "f");
    assert!(c.hosts.is_empty());
    let c = Inventory::parse_ssh_config(&format!("Host {}\n", "a.".repeat(100) + "a"), "f");
    assert_eq!(c.hosts.len(), 1, "long but valid");
    assert!(HostKey::parse(&c.hosts[0].key.0).is_ok());
}

#[test]
fn every_key_is_a_valid_id() {
    let c = Inventory::parse_ssh_config("Host A_B C-d e.F .x x. a..b Z\n", "f");
    for h in &c.hosts {
        assert!(HostKey::parse(&h.key.0).is_ok(), "{}", h.key);
    }
    assert_eq!(names(&c.hosts), ["A_B", "C-d", "e.F", "Z"]);
}

#[test]
fn a_hundred_thousand_blocks_in_time() {
    let mut text = String::new();
    for i in 0..100_000 {
        text.push_str(&format!(
            "Host srv{i}\n  HostName 10.{}.{}.{}\n  User u\n",
            i >> 16,
            (i >> 8) & 255,
            i & 255
        ));
    }
    let t = Instant::now();
    let c = Inventory::parse_ssh_config(&text, "big");
    assert_eq!(c.hosts.len(), 100_000);
    assert!(c.issues.is_empty());
    let mut inv = Inventory::new();
    let skipped = inv.replace_source(
        &Source::SshConfig {
            file: "big".into(),
            line: 0,
        },
        c.hosts,
    );
    assert!(skipped.is_empty());
    assert_eq!(
        inv.find("srv99999").first().map(|h| h.name.as_str()),
        Some("srv99999")
    );
    assert_eq!(inv.matching("srv1234?").len(), 10);
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

#[test]
fn too_many_hosts_stop_with_one_issue() {
    let text: String = (0..MAX_HOSTS + 50)
        .map(|i| format!("Host h{i}\n"))
        .collect();
    let c = Inventory::parse_ssh_config(&text, "f");
    assert_eq!(c.hosts.len(), MAX_HOSTS);
    assert_eq!(
        c.issues
            .iter()
            .filter(|i| i.kind == IssueKind::TooManyHosts)
            .count(),
        1
    );
}

#[test]
fn hostile_text_never_panics_and_is_bounded() {
    let t = Instant::now();
    let inputs = [
        "Host ".to_owned() + &"*".repeat(8000),
        "Host x\n".repeat(50_000) + &"Include y\n".repeat(1000),
        "\0\0\0\n\u{1b}[31mHost x\n".to_owned(),
        "Host \"a\\\"b\" c\\\n".to_owned(),
        "= = =\n==\n#\n# patina:\n# patina: tags\n# PATINA: GROUP\n".to_owned(),
        "x".repeat(MAX_LINE * 3),
        "Host a\n".to_owned() + &"User x\n".repeat(200_000),
        "Host ".to_owned() + &"ä ".repeat(5000),
        "# patina: tags ".to_owned() + &"a,".repeat(5000) + "\nHost z\n",
    ];
    for text in &inputs {
        let c = Inventory::parse_ssh_config(text, "f");
        assert!(c.issues.len() <= MAX_ISSUES + 1);
        assert!(c.includes.len() <= MAX_INCLUDES);
    }
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let c = Inventory::parse_ssh_config("", "f");
    assert!(c.hosts.is_empty() && c.issues.is_empty());
}

#[test]
fn issue_text_is_safe_to_show() {
    let c = Inventory::parse_ssh_config("Host \u{1b}[2J\u{7}evil\n", "f");
    let text = c.issues[0].to_string();
    assert!(!text.chars().any(char::is_control), "{text:?}");
}

// -- inventory -----------------------------------------------------------------------------------

fn inv_from(text: &str) -> Inventory {
    let c = Inventory::parse_ssh_config(text, "config");
    let mut inv = Inventory::new();
    inv.replace_source(
        &Source::SshConfig {
            file: "config".into(),
            line: 0,
        },
        c.hosts,
    );
    inv
}

fn found(inv: &Inventory, q: &str) -> Vec<String> {
    inv.find(q).into_iter().map(|h| h.name.clone()).collect()
}

#[test]
fn find_ranks_exact_prefix_word_inside_subsequence() {
    let inv = inv_from("Host web web-01 prod-web staging.webhook xweb wxeb-b\n");
    assert_eq!(
        found(&inv, "web"),
        [
            "web",
            "web-01",
            "prod-web",
            "staging.webhook",
            "xweb",
            "wxeb-b"
        ]
    );
    // letters in order only as the last resort
    assert_eq!(found(&inv, "wb1"), ["web-01"]);
    assert!(found(&inv, "zq").is_empty());
    assert!(found(&inv, "wxb").contains(&"wxeb-b".to_string()));
    assert_eq!(found(&inv, "WEB")[0], "web");
    assert!(found(&inv, "").is_empty());
}

#[test]
fn find_looks_in_hostname_tags_and_groups_and_needs_every_word() {
    let inv = inv_from(
        "# patina: tags prod group Berlin\nHost alpha\n  HostName a.example.org\n# patina: tags test\nHost beta\n  HostName b.example.org\n",
    );
    assert_eq!(
        found(&inv, "example"),
        ["beta", "alpha"],
        "equal scores: the shorter name first"
    );
    assert_eq!(found(&inv, "prod"), ["alpha"]);
    assert_eq!(found(&inv, "berlin"), ["alpha"]);
    assert_eq!(found(&inv, "alp prod"), ["alpha"]);
    assert!(found(&inv, "alp test").is_empty());
    // the name outranks a tag match of the same word
    let inv = inv_from("# patina: tags db\nHost x1\nHost db\n");
    assert_eq!(found(&inv, "db"), ["db", "x1"]);
}

#[test]
fn find_is_bounded() {
    let text: String = (0..500).map(|i| format!("Host node{i}\n")).collect();
    let inv = inv_from(&text);
    assert_eq!(inv.find("node").len(), MAX_FIND);
    let t = Instant::now();
    let _ = inv.find(&"é ".repeat(100_000));
    let _ = inv.find(&"n".repeat(1_000_000));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn matching_is_a_whole_name_glob() {
    let inv = inv_from(
        "Host web-1 web-2 db-1 Web-10\n  HostName x.example\nHost solo\n  HostName solo.corp\n",
    );
    let m = |p: &str| {
        inv.matching(p)
            .into_iter()
            .map(|h| h.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(m("web-?"), ["web-1", "web-2"]);
    assert_eq!(m("web-*"), ["web-1", "web-2", "Web-10"]);
    assert_eq!(m("*.corp"), ["solo"], "also the host name");
    assert_eq!(
        m("web"),
        Vec::<String>::new(),
        "no wildcard: the whole name"
    );
    assert_eq!(m("web-* !web-2"), ["web-1", "Web-10"]);
    assert_eq!(m("db-1,solo"), ["db-1", "solo"]);
    assert!(m("!web-1").is_empty());
    assert!(m("").is_empty());
    assert_eq!(m("*").len(), 5);
    assert!(inv.matching(&"*?".repeat(10_000)).is_empty());
    let t = Instant::now();
    let _ = inv.matching(&format!("{}x", "*a".repeat(120)));
    assert!(t.elapsed() < Duration::from_secs(1));
}

#[test]
fn by_tag_and_by_group() {
    let inv = inv_from("# patina: tags Prod group DC1\nHost a b\n# patina: tags dev group dc1,DC2\nHost c\nHost d\n");
    assert_eq!(inv.by_tag("PROD").len(), 2);
    assert_eq!(inv.by_tag("dev").len(), 1);
    assert_eq!(inv.by_group("dc1").len(), 3);
    assert_eq!(inv.by_group("DC2").len(), 1);
    assert!(inv.by_tag("none").is_empty());
    assert_eq!(inv.tags().into_iter().collect::<Vec<_>>(), ["dev", "prod"]);
    assert_eq!(inv.groups().len(), 3);
}

#[test]
fn re_import_keeps_manual_tags_and_groups_by_name() {
    let src = Source::SshConfig {
        file: "config".into(),
        line: 0,
    };
    let mut inv = inv_from("# patina: tags imported\nHost a\nHost b\n");
    let a = HostKey("ssh.a".into());
    assert!(inv.tag(&a, "Mine"));
    assert!(inv.group(&a, "Team"));
    assert!(!inv.tag(&a, "bad tag"));
    assert!(!inv.tag(&HostKey("ssh.zzz".into()), "x"));
    // The file changes: tag comment gone, b removed, c added; the order of lines changed.
    let c = Inventory::parse_ssh_config("Host c\nHost a\n  User new\n", "config");
    inv.replace_source(&src, c.hosts);
    let names: Vec<_> = inv.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["c", "a"]);
    let a = inv.by_name("a").unwrap();
    assert_eq!(
        a.tags.iter().collect::<Vec<_>>(),
        ["mine"],
        "imported tag gone, manual stays"
    );
    assert_eq!(a.groups.iter().collect::<Vec<_>>(), ["Team"]);
    assert_eq!(a.user.as_deref(), Some("new"));
    assert!(inv.by_name("c").unwrap().tags.is_empty());
    // Removing a manual tag removes it for good.
    assert!(inv.untag(&HostKey("ssh.a".into()), "MINE"));
    assert!(inv.ungroup(&HostKey("ssh.a".into()), "Team"));
    assert!(inv.overlay().is_empty());
    inv.replace_source(
        &src,
        Inventory::parse_ssh_config("Host a\n", "config").hosts,
    );
    assert!(inv.by_name("a").unwrap().tags.is_empty());
}

#[test]
fn the_overlay_can_be_saved_and_restored() {
    let mut inv = inv_from("Host a\n");
    inv.tag(&HostKey("ssh.a".into()), "x");
    let saved = inv.overlay().clone();
    let mut fresh = Inventory::new();
    let mut restored: BTreeMap<String, Labels> = saved;
    restored.insert(
        "ghost".into(),
        Labels {
            tags: ["bad tag".to_string()].into(),
            groups: Default::default(),
        },
    );
    fresh.set_overlay(restored);
    assert_eq!(fresh.overlay().len(), 1, "the bad label is dropped");
    fresh.replace_source(
        &Source::SshConfig {
            file: "config".into(),
            line: 0,
        },
        Inventory::parse_ssh_config("Host a\n", "config").hosts,
    );
    assert!(fresh.by_name("a").unwrap().tags.contains("x"));
}

#[test]
fn replace_source_only_touches_its_own_origin() {
    let mut inv = Inventory::new();
    inv.add(Host::manual("mine", "mine.example")).unwrap();
    let a = Source::SshConfig {
        file: "a".into(),
        line: 0,
    };
    let b = Source::SshConfig {
        file: "b".into(),
        line: 0,
    };
    inv.replace_source(&a, Inventory::parse_ssh_config("Host x\n", "a").hosts);
    let skipped = inv.replace_source(
        &b,
        Inventory::parse_ssh_config("Host x\nHost y\n", "b").hosts,
    );
    assert_eq!(
        skipped,
        [HostKey("ssh.x".into())],
        "same key as a host of file a"
    );
    assert_eq!(inv.len(), 3);
    inv.replace_source(&a, vec![]);
    assert_eq!(
        inv.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
        ["mine", "y"]
    );
    let module = Source::Module(ModuleId("teleport".into()));
    let mut h = Host::manual("tp", "tp.example");
    h.key = HostKey("teleport.tp".into());
    h.source = module.clone();
    inv.replace_source(&module, vec![h.clone(), h.clone()]);
    assert_eq!(inv.len(), 3, "the repeated key is left out");
    // A host of another origin in the list is refused.
    let skipped = inv.replace_source(&module, vec![Host::manual("m2", "m2.example")]);
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        inv.len(),
        2,
        "the module's own host went away, the foreign one was refused"
    );
}

#[test]
fn add_validates() {
    let mut inv = Inventory::new();
    assert!(inv.add(Host::manual("ok", "ok.example")).is_ok());
    assert_eq!(
        inv.add(Host::manual("ok", "other.example")),
        Err(HostError::Duplicate)
    );
    for (name, hostname) in [
        ("-x", "a"),
        ("a b", "a"),
        ("a", "-evil"),
        ("a", "x;y"),
        ("", "a"),
        ("a", ""),
    ] {
        assert!(
            inv.add(Host::manual(name, hostname)).is_err(),
            "{name:?} {hostname:?}"
        );
    }
    let mut h = Host::manual("p", "p.example");
    h.port = Some(0);
    assert_eq!(inv.add(h), Err(HostError::Port));
    let mut h = Host::manual("u", "u.example");
    h.user = Some("-o".into());
    assert_eq!(inv.add(h), Err(HostError::User));
    let mut h = Host::manual("t", "t.example");
    h.tags.insert("UPPER".into());
    assert_eq!(inv.add(h), Err(HostError::Label));
    let mut h = Host::manual("k", "k.example");
    h.key = HostKey("Bad Key".into());
    assert_eq!(inv.add(h), Err(HostError::Key));
    assert_eq!(inv.len(), 1);
    assert!(inv.remove(&HostKey("manual.ok".into())).is_some());
    assert!(inv.is_empty());
}

#[test]
fn select_keeps_the_order_of_the_keys() {
    let inv = inv_from("Host a b c\n");
    let keys = [
        HostKey("ssh.c".into()),
        HostKey("nope".into()),
        HostKey("ssh.a".into()),
    ];
    let got: Vec<_> = inv.select(&keys).iter().map(|h| h.name.as_str()).collect();
    assert_eq!(got, ["c", "a"]);
}

#[test]
fn the_plain_function_of_the_architecture_page() {
    let (hosts, issues) = Inventory::from_ssh_config("Host a\n", "f");
    assert_eq!(hosts.len(), 1);
    assert!(issues.is_empty());
}

#[test]
fn glob_cases() {
    for (p, t, want) in [
        ("*", "", true),
        ("a*b", "ab", true),
        ("a*b", "axxb", true),
        ("a*b", "axxbc", false),
        ("?", "", false),
        ("a?c", "abc", true),
        ("A*", "abc", true),
        ("*a*a*a*b", "aaaaaaaaaaaaaaaaaaaaaaaaac", false),
        ("ä*", "Äpfel", true),
    ] {
        assert_eq!(glob_match(p, t), want, "{p} {t}");
    }
}
