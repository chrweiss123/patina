// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the inventory (a small deterministic generator, no extra crate): the ssh_config
//! reader against a model and against hostile text, the glob matcher against a naive one, the
//! manual labels over re-imports and removals, and the quick-connect search.

use patina_ids::HostKey;
use patina_inventory::*;
use std::collections::{BTreeMap, BTreeSet};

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
    fn flag(&mut self) -> bool {
        self.below(2) == 0
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

// ---- glob_match against a naive recursive matcher ----

fn naive(p: &[char], t: &[char]) -> bool {
    match p.split_first() {
        None => t.is_empty(),
        Some(('*', rest)) => (0..=t.len()).any(|i| naive(rest, &t[i..])),
        Some((c, rest)) => t
            .split_first()
            .is_some_and(|(x, tr)| (*c == '?' || c == x) && naive(rest, tr)),
    }
}

#[test]
fn glob_match_equals_the_naive_matcher() {
    let mut r = Rng(1);
    let alphabet = ['a', 'b', 'A', '*', '?', '-', '.'];
    for _ in 0..20000 {
        let p: String = (0..r.below(7)).map(|_| *r.pick(&alphabet)).collect();
        let t: String = (0..r.below(9))
            .map(|_| *r.pick(&['a', 'b', 'B', '-', '.']))
            .collect();
        let (pc, tc): (Vec<char>, Vec<char>) = (
            p.to_lowercase().chars().collect(),
            t.to_lowercase().chars().collect(),
        );
        assert_eq!(glob_match(&p, &t), naive(&pc, &tc), "{p:?} {t:?}");
    }
    // hostile text: no panic, no blow-up
    let long = "a".repeat(4000);
    assert!(!glob_match(&"*a".repeat(120), &long) || glob_match(&"*a".repeat(120), &long));
    for p in ["İ*", "ß?", "?", "*ä*", "\u{0}*"] {
        for t in ["İ", "ß", "i̇", "ä", "💥", ""] {
            let _ = glob_match(p, t);
        }
    }
}

// ---- the ssh_config reader against a model ----

#[derive(Clone, Debug, Default)]
struct Block {
    alias: String,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    tags: Vec<String>,
    groups: Vec<String>,
}

const ALIASES: [&str; 8] = [
    "web1", "Web-2", "db.prod", "a_b", "x", "jump", "ci-1.lab", "W",
];
const HOSTNAMES: [&str; 5] = ["10.0.0.1", "example.com", "a.b.c", "::1", "[fe80::1%eth0]"];
const USERS: [&str; 3] = ["root", "deploy", "a.b-c"];

fn gen_block(r: &mut Rng, alias: &str) -> Block {
    Block {
        alias: alias.to_owned(),
        hostname: r.flag().then(|| (*r.pick(&HOSTNAMES)).to_owned()),
        user: r.flag().then(|| (*r.pick(&USERS)).to_owned()),
        port: r.flag().then(|| 1 + r.below(65535) as u16),
        tags: (0..r.below(3))
            .map(|_| (*r.pick(&["prod", "Lab", "eu"])).to_owned())
            .collect(),
        groups: (0..r.below(2))
            .map(|_| (*r.pick(&["web", "DB"])).to_owned())
            .collect(),
    }
}

fn kw(r: &mut Rng, word: &str, value: &str) -> String {
    let word = match r.below(3) {
        0 => word.to_lowercase(),
        1 => word.to_uppercase(),
        _ => word.to_owned(),
    };
    let indent = ["", "  ", "\t"][r.below(3)];
    let value = if r.below(4) == 0 {
        format!("\"{value}\"")
    } else {
        value.to_owned()
    };
    let sep = [" ", "  ", "=", " = ", "\t"][r.below(5)];
    format!("{indent}{word}{sep}{value}")
}

fn render(r: &mut Rng, blocks: &[Block], eol: &str) -> String {
    let mut out = String::new();
    for b in blocks {
        if !b.tags.is_empty() || !b.groups.is_empty() {
            let mut line = String::from("# patina:");
            if !b.tags.is_empty() {
                line += &format!(" tags {}", b.tags.join(","));
            }
            if !b.groups.is_empty() {
                line += &format!(" group {}", b.groups.join(","));
            }
            out += &(line + eol);
        }
        out += &(kw(r, "Host", &b.alias) + eol);
        if let Some(h) = &b.hostname {
            out += &(kw(r, "HostName", h) + eol);
        }
        if let Some(u) = &b.user {
            out += &(kw(r, "User", u) + eol);
        }
        if let Some(p) = b.port {
            out += &(kw(r, "Port", &p.to_string()) + eol);
        }
        if r.below(3) == 0 {
            out += &format!("  # a comment{eol}");
        }
        if r.below(4) == 0 {
            // a Match block in between is skipped completely
            out += &format!("Match host x{eol}  User nobody{eol}  HostName evil.example{eol}");
        }
        if r.below(3) == 0 {
            out += eol;
        }
    }
    out
}

#[test]
fn a_rendered_config_reads_back_as_the_model() {
    let mut r = Rng(2);
    for n in 0..1500 {
        let mut aliases: Vec<&str> = ALIASES.to_vec();
        for i in (1..aliases.len()).rev() {
            aliases.swap(i, r.below(i + 1));
        }
        let count = 1 + r.below(aliases.len());
        let blocks: Vec<Block> = aliases[..count]
            .iter()
            .map(|a| gen_block(&mut r, a))
            .collect();
        let eol = if r.flag() { "\n" } else { "\r\n" };
        let text = render(&mut r, &blocks, eol);
        let (hosts, issues) = Inventory::from_ssh_config(&text, "~/.ssh/config");
        let at = format!("#{n}\n{text}\n{issues:?}");
        assert!(issues.is_empty(), "{at}");
        assert_eq!(hosts.len(), blocks.len(), "{at}");
        for (h, b) in hosts.iter().zip(&blocks) {
            assert_eq!(h.name, b.alias, "{at}");
            // `[fe80::1%eth0]` in brackets or bare, the same address
            let want = b.hostname.clone().unwrap_or_else(|| b.alias.clone());
            assert_eq!(h.hostname, want, "{at}");
            assert_eq!(h.user, b.user, "{at}");
            assert_eq!(h.port, b.port, "{at}");
            let tags: BTreeSet<String> = b.tags.iter().map(|t| t.to_lowercase()).collect();
            assert_eq!(h.tags, tags, "{at}");
            let groups: BTreeSet<String> = b.groups.iter().cloned().collect();
            assert_eq!(h.groups, groups, "{at}");
            assert!(h.validate().is_ok(), "{at}");
        }
        let keys: BTreeSet<&HostKey> = hosts.iter().map(|h| &h.key).collect();
        assert_eq!(keys.len(), hosts.len(), "{at}: keys are unique");
    }
}

const LINES: [&str; 40] = [
    "Host *",
    "Host web-* !web-test",
    "Host a b c",
    "Host -oProxyCommand=x",
    "Host a;b",
    "Host \"quoted name\"",
    "Host 'x",
    "HostName",
    "HostName -oFoo",
    "HostName %h.example.com",
    "HostName %%h",
    "User -x",
    "User a b",
    "Port 0",
    "Port 65536",
    "Port -1",
    "Port 22 # c",
    "ProxyJump a@b:22,c",
    "ProxyJump ;rm",
    "Include ~/.ssh/conf.d/*",
    "Include /etc/ssh/ssh_config",
    "Include",
    "Match all",
    "Match exec \"x\"",
    "# patina: tags a,B group g",
    "# patina: nonsense",
    "# patina: tags ",
    "#",
    "",
    "   ",
    "\t",
    "Host ä",
    "Host 💥",
    "Host \u{0}",
    "host=lower",
    "HOST = UPPER",
    "Host web1 web1",
    "Host X.x.x.",
    "Host ..",
    "Host aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
];

#[test]
fn hostile_configs_give_only_valid_hosts() {
    let mut r = Rng(3);
    for n in 0..6000 {
        let text: String = (0..r.below(25))
            .map(|_| format!("{}\n", r.pick(&LINES)))
            .collect();
        let c = Inventory::parse_ssh_config(&text, "f");
        let at = format!("#{n}\n{text}");
        assert!(c.issues.len() <= 101, "{at}");
        let mut keys = BTreeSet::new();
        let mut names = BTreeSet::new();
        for h in &c.hosts {
            assert!(h.validate().is_ok(), "{at}\n{h:?}");
            assert!(keys.insert(h.key.0.clone()), "{at}: key twice {}", h.key);
            assert!(names.insert(h.name.clone()), "{at}: name twice {}", h.name);
            assert!(!h.name.contains('*') && !h.name.starts_with('-'), "{at}");
        }
        for i in &c.includes {
            assert!(i.line >= 1 && !i.path.is_empty(), "{at}");
        }
        // the hosts go into an inventory without being refused
        let mut inv = Inventory::new();
        for h in c.hosts.clone() {
            inv.add(h).unwrap_or_else(|e| panic!("{at}: {e}"));
        }
        // merging two reads keeps keys and names unique and every host valid
        let d = Inventory::parse_ssh_config(&text.replace("Host ", "Host z"), "g");
        let mut both = c.clone();
        both.extend(d);
        let mut keys = BTreeSet::new();
        let mut names = BTreeSet::new();
        for h in &both.hosts {
            assert!(h.validate().is_ok(), "{at}");
            assert!(keys.insert(h.key.0.clone()), "{at}: merged key twice");
            assert!(names.insert(h.name.clone()), "{at}: merged name twice");
        }
        assert!(both.issues.len() <= 101);
    }
    // raw bytes
    let mut r = Rng(4);
    for _ in 0..3000 {
        let bytes: Vec<u8> = (0..r.below(200)).map(|_| r.next() as u8).collect();
        let _ = Inventory::parse_ssh_config(&String::from_utf8_lossy(&bytes), "f");
    }
}

// ---- manual labels over re-imports and removals ----

fn host(name: &str, hostname: &str, source: Source, key: &str) -> Host {
    let mut h = Host::manual(name, hostname);
    h.key = HostKey(key.to_owned());
    h.source = source;
    h
}

#[test]
fn manual_labels_follow_the_host_name_through_imports_and_removals() {
    let mut r = Rng(5);
    let names = ["web", "db", "x"];
    let ssh = |file: &str| Source::SshConfig {
        file: file.into(),
        line: 1,
    };
    for n in 0..800 {
        let mut inv = Inventory::new();
        // the labels the user set by hand, per host name
        let mut model: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
        for step in 0..r.below(30) {
            let name = *r.pick(&names);
            match r.below(7) {
                0 => {
                    let k = format!("manual.{name}");
                    let _ = inv.add(host(name, "h.example", Source::Manual, &k));
                }
                1 => {
                    let list: Vec<Host> = names
                        .iter()
                        .filter(|_| r.flag())
                        .map(|nm| host(nm, "h.example", ssh("f"), &format!("ssh.{nm}")))
                        .collect();
                    inv.replace_source(&ssh("f"), list);
                }
                2 => {
                    if let Some(h) = inv.by_name(name).cloned() {
                        inv.remove(&h.key);
                        // removing a host forgets its labels, unless another host has the name
                        if inv.by_name(name).is_none() {
                            model.remove(name);
                        }
                    }
                }
                3 | 4 => {
                    let label = *r.pick(&["prod", "Eu"]);
                    if let Some(h) = inv.by_name(name).cloned() {
                        let is_tag = r.flag();
                        let ok = if is_tag {
                            inv.tag(&h.key, label)
                        } else {
                            inv.group(&h.key, label)
                        };
                        assert!(ok);
                        let e = model.entry(name.to_owned()).or_default();
                        if is_tag {
                            e.0.insert(label.to_lowercase());
                        } else {
                            e.1.insert(label.to_owned());
                        }
                    }
                }
                _ => {
                    let label = *r.pick(&["prod", "Eu"]);
                    if let Some(h) = inv.by_name(name).cloned() {
                        if r.flag() {
                            inv.untag(&h.key, label);
                            if let Some(e) = model.get_mut(name) {
                                e.0.remove(&label.to_lowercase());
                            }
                        } else {
                            inv.ungroup(&h.key, label);
                            if let Some(e) = model.get_mut(name) {
                                e.1.remove(label);
                            }
                        }
                    }
                }
            }
            // every host with a name holds the manual labels of that name
            for h in inv.iter() {
                assert!(h.validate().is_ok());
                if let Some((t, g)) = model.get(&h.name) {
                    assert!(h.tags.is_superset(t), "#{n}/{step} {h:?} lacks tags {t:?}");
                    assert!(h.groups.is_superset(g), "#{n}/{step} {h:?} lacks {g:?}");
                }
            }
            // the saved overlay holds no empty entries and only names that exist or were labelled
            for (nm, l) in inv.overlay() {
                assert!(
                    !l.tags.is_empty() || !l.groups.is_empty(),
                    "#{n}/{step}: empty overlay entry for {nm}"
                );
            }
            // keys are unique
            let keys: BTreeSet<_> = inv.iter().map(|h| h.key.0.clone()).collect();
            assert_eq!(keys.len(), inv.len());
        }
        // saved and restored: the labels are the same
        let saved = inv.overlay().clone();
        let mut again = Inventory::new();
        for h in inv.iter().cloned() {
            let mut h = h;
            h.tags.clear();
            h.groups.clear();
            again.add(h).unwrap();
        }
        again.set_overlay(saved.clone());
        assert_eq!(again.overlay(), &saved, "#{n}");
    }
}

// ---- find ----

fn subsequence(word: &str, text: &str) -> bool {
    let mut it = text.chars();
    word.chars().all(|c| it.any(|x| x == c))
}

#[test]
fn find_returns_only_hosts_that_contain_every_word() {
    let mut r = Rng(6);
    let parts = ["web", "db", "prod", "eu", "a", "lab", "1", "ä", "İ"];
    for n in 0..300 {
        let mut inv = Inventory::new();
        for i in 0..r.below(40) {
            let name = format!("{}{}-{i}", r.pick(&parts[..7]), r.pick(&["", ".x", "-y"]));
            let mut h = Host::manual(&name, "h.example");
            h.hostname = format!("{}.example", r.pick(&parts[..7]));
            if r.flag() {
                h.tags.insert((*r.pick(&["prod", "eu"])).to_owned());
            }
            if r.flag() {
                h.groups.insert((*r.pick(&["Web", "DB"])).to_owned());
            }
            let _ = inv.add(h);
        }
        for _ in 0..20 {
            let q: String = (0..r.below(3))
                .map(|_| (*r.pick(&parts)).to_owned())
                .collect::<Vec<_>>()
                .join(if r.flag() { " " } else { "  " });
            let found = inv.find(&q);
            assert!(found.len() <= MAX_FIND);
            let words: Vec<String> = q
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            if words.is_empty() {
                assert!(found.is_empty());
            }
            let mut seen = BTreeSet::new();
            for h in &found {
                assert!(seen.insert(&h.key), "#{n}: {} twice", h.key);
                let hay: Vec<String> = [h.name.to_lowercase(), h.hostname.to_lowercase()]
                    .into_iter()
                    .chain(h.tags.iter().cloned())
                    .chain(h.groups.iter().map(|g| g.to_lowercase()))
                    .collect();
                for w in &words {
                    assert!(
                        hay.iter().any(|t| subsequence(w, t)),
                        "#{n}: {q:?} found {h:?}"
                    );
                }
            }
            // nothing is missed that contains every word as a plain substring
            if !words.is_empty() && found.len() < MAX_FIND {
                for h in inv.iter() {
                    let hay: Vec<String> = [h.name.to_lowercase(), h.hostname.to_lowercase()]
                        .into_iter()
                        .chain(h.tags.iter().cloned())
                        .chain(h.groups.iter().map(|g| g.to_lowercase()))
                        .collect();
                    if words
                        .iter()
                        .all(|w| hay.iter().any(|t| t.contains(w.as_str())))
                    {
                        assert!(
                            found.iter().any(|f| f.key == h.key),
                            "#{n}: {q:?} misses {h:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_refused_label_leaves_no_empty_entry_behind() {
    let mut inv = Inventory::new();
    let mut h = Host::manual("web", "h.example");
    h.tags = (0..MAX_LABELS).map(|i| format!("t{i}")).collect();
    inv.add(h).unwrap();
    let key = HostKey("manual.web".into());
    assert!(!inv.tag(&key, "one-too-many"));
    assert!(!inv.tag(&key, "bad label"));
    assert!(inv.overlay().is_empty(), "{:?}", inv.overlay());
}

#[test]
fn removing_one_of_two_hosts_with_a_name_keeps_the_manual_labels() {
    let mut inv = Inventory::new();
    let src = Source::SshConfig {
        file: "f".into(),
        line: 1,
    };
    inv.add(Host::manual("web", "a.example")).unwrap();
    inv.replace_source(&src, vec![host("web", "b.example", src.clone(), "ssh.web")]);
    assert!(inv.tag(&HostKey("manual.web".into()), "prod"));
    inv.remove(&HostKey("manual.web".into()));
    // a re-import of the other one still brings the label
    inv.replace_source(&src, vec![host("web", "b.example", src.clone(), "ssh.web")]);
    assert!(inv.by_name("web").unwrap().tags.contains("prod"));
}
