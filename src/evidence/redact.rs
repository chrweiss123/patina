// SPDX-License-Identifier: GPL-3.0-or-later
//! Redaction of evidence: IP addresses, host names, user names, tokens and passwords, e-mail
//! addresses and the user's own patterns are replaced by placeholders (`[IP-1]`, `[HOST-2]`,
//! `[USER-1]`, `[EMAIL-1]`, `[SECRET]`, `[REDACTED]`), line by line. The same value gets the
//! same number within one [`Redactor`], so a reader can still follow "the same host".
//!
//! The patterns run on the linear engine of the rules (`rules::pattern`, no backtracking, with
//! a time limit per line). A line whose search takes too long is replaced whole by
//! `[REDACTED]` (fail closed). Overlapping finds are merged, so no byte of any find survives.
//! The log files themselves are never changed: redaction applies to exports and copies.

// Used by the export and "Copy block as evidence" (the next stage) and by the tests.
#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the export and the block copy use it from the next stage on"
    )
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::OnceLock;

use crate::rules::pattern::{self, Matcher, PatternError, TooSlow};

/// What can be redacted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Ip,
    Host,
    User,
    Secret,
    Email,
    Custom,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Ip,
        Category::Host,
        Category::User,
        Category::Secret,
        Category::Email,
        Category::Custom,
    ];

    /// The id in `config.toml` (`[recording] redact`).
    pub fn id(self) -> &'static str {
        match self {
            Category::Ip => "ip",
            Category::Host => "host",
            Category::User => "user",
            Category::Secret => "secret",
            Category::Email => "email",
            Category::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Category> {
        Category::ALL
            .into_iter()
            .find(|category| category.id() == id)
    }

    /// The English label (shown through `tr()`).
    pub fn label(self) -> &'static str {
        match self {
            Category::Ip => "IP addresses",
            Category::Host => "Host names",
            Category::User => "User names",
            Category::Secret => "Tokens and passwords",
            Category::Email => "E-mail addresses",
            Category::Custom => "Own patterns",
        }
    }

    /// Which category names a merged find (lower wins).
    fn priority(self) -> u8 {
        match self {
            Category::Custom => 0,
            Category::Secret => 1,
            Category::Email => 2,
            Category::Ip => 3,
            Category::Host => 4,
            Category::User => 5,
        }
    }

    /// The placeholder: numbered for values a reader may want to tell apart.
    fn replacement(self, number: usize) -> String {
        match self {
            Category::Ip => format!("[IP-{number}]"),
            Category::Host => format!("[HOST-{number}]"),
            Category::User => format!("[USER-{number}]"),
            Category::Email => format!("[EMAIL-{number}]"),
            Category::Secret => SECRET.to_owned(),
            Category::Custom => REDACTED.to_owned(),
        }
    }

    fn numbered(self) -> bool {
        matches!(
            self,
            Category::Ip | Category::Host | Category::User | Category::Email
        )
    }
}

/// Most own patterns (`[recording] redact_patterns`).
pub const MAX_REDACT_PATTERNS: usize = 16;
/// Most finds of one pattern in one line (the rest of the line is still searched by the
/// other patterns; a line has at most `recorder::MAX_LINE` bytes).
const MAX_SPANS: usize = 4096;
/// The placeholder of a secret.
const SECRET: &str = "[SECRET]";
/// The placeholder of an own pattern's find, and of a line that could not be searched.
const REDACTED: &str = "[REDACTED]";

/// One of the user's own patterns, compiled.
#[derive(Clone, Debug)]
pub struct Custom {
    pub source: String,
    matcher: Matcher,
}

/// The user's patterns compiled (regular expressions, case-sensitive); those that cannot be
/// used come back with their index and the reason.
pub fn compile_custom(sources: &[String]) -> (Vec<Custom>, Vec<(usize, PatternError)>) {
    let mut compiled = Vec::new();
    let mut errors = Vec::new();
    for (index, source) in sources.iter().enumerate().take(MAX_REDACT_PATTERNS) {
        match pattern::compile(source, true, false) {
            Ok(matcher) => compiled.push(Custom {
                source: source.clone(),
                matcher,
            }),
            Err(err) => errors.push((index, err)),
        }
    }
    (compiled, errors)
}

/// What to redact, and the names known from the log (its header and context records).
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub categories: BTreeSet<Category>,
    pub custom: Vec<Custom>,
    pub known_hosts: Vec<String>,
    pub known_users: Vec<String>,
}

/// One redacted place: its bytes in the input line, why, and what replaced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub range: Range<usize>,
    pub category: Category,
    pub replacement: String,
}

/// The built-in patterns, compiled once.
struct Detectors {
    ipv4: Matcher,
    ipv6: Matcher,
    fqdn: Matcher,
    user: Vec<(Matcher, usize)>,
    secret: Vec<(Matcher, usize)>,
    email: Matcher,
    token: Matcher,
    key_begin: Matcher,
}

fn built_in(source: &str) -> Matcher {
    // The patterns are fixed and tested: a failure is a programming error found by the tests.
    pattern::compile(source, true, false).unwrap_or_else(|err| panic!("{source}: {err:?}"))
}

fn detectors() -> &'static Detectors {
    static DETECTORS: OnceLock<Detectors> = OnceLock::new();
    DETECTORS.get_or_init(|| Detectors {
        ipv4: built_in(
            r"\b(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])(?:\.(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])){3}\b",
        ),
        ipv6: built_in(r"[0-9A-Fa-f:.]*:[0-9A-Fa-f:.]*:[0-9A-Fa-f:.]*"),
        fqdn: built_in(
            r"\b(?:[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.){2,}[A-Za-z]{2,24}\b",
        ),
        user: [
            (r"\b([A-Za-z_][A-Za-z0-9_.-]{0,31})@[A-Za-z0-9]", 1),
            (r"/home/([A-Za-z_][A-Za-z0-9_.-]{0,31})", 1),
            (r"(?:^|[\s:=])~([A-Za-z_][A-Za-z0-9_.-]{0,31})", 1),
        ]
        .into_iter()
        .map(|(source, group)| (built_in(source), group))
        .collect(),
        secret: [
            (
                r#"(?i)\b(?:pass(?:word|wd|phrase)?|pwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|client[_-]?secret|auth(?:_token)?)\b\s*[=:]\s*("[^"]*"|'[^']*'|[^\s"']+)"#,
                1,
            ),
            (r"(?i)--password[= ](\S+)", 1),
            (r"\b(?:mysql|mysqldump|mariadb|mysqladmin)\b.*?\s-p(\S+)", 1),
            (
                r"(?i)\b(?:proxy-)?authorization\s*:\s*(?:(?:bearer|basic|token|digest)\s+)?(\S+)",
                1,
            ),
            (r"(?i)\bbearer\s+([A-Za-z0-9._~+/-]+=*)", 1),
            (r"[A-Za-z][A-Za-z0-9+.-]*://[^/\s:@]+:([^/\s@]+)@", 1),
            (r"\bgh[pousr]_[A-Za-z0-9]{36,255}\b", 0),
            (r"\bgithub_pat_[A-Za-z0-9_]{22,255}\b", 0),
            (r"\bglpat-[A-Za-z0-9_-]{20,}", 0),
            (r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", 0),
            (r"\bxox[abprs]-[A-Za-z0-9-]{10,}", 0),
            (r"\bAIza[0-9A-Za-z_-]{35}", 0),
            (r"\b[rs]k_(?:live|test)_[A-Za-z0-9]{16,}", 0),
            (r"\bsk-(?:ant-)?[A-Za-z0-9_-]{20,}", 0),
            (r"\bnpm_[A-Za-z0-9]{36}\b", 0),
            (
                r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
                0,
            ),
            (r"\$(?:1|2[aby]?|5|6|y)\$[^\s:$]+\$[^\s:]{8,}", 0),
        ]
        .into_iter()
        .map(|(source, group)| (built_in(source), group))
        .collect(),
        email: built_in(r"\b[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,253}\.[A-Za-z]{2,24}\b"),
        token: built_in(r"\[(?:IP|HOST|USER|EMAIL)-[0-9]+\]|\[SECRET\]|\[REDACTED\]"),
        key_begin: built_in(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----"),
    })
}

/// Whether `text` is a placeholder this module writes.
pub fn is_token(text: &str) -> bool {
    detectors()
        .token
        .find_spans(text, 0, 2)
        .is_ok_and(|spans| spans.len() == 1 && spans[0] == (0..text.len()))
}

/// Redacts the lines of one export or copy (numbers stay the same across its lines).
#[derive(Debug)]
pub struct Redactor {
    options: Options,
    /// The known names to look for (hosts also by their first label; never `root`).
    hosts: Vec<String>,
    users: Vec<String>,
    /// The number of each value seen (lowercase), per category.
    numbering: HashMap<(Category, String), usize>,
    /// Inside a private key block (its lines are replaced whole).
    in_private_key: bool,
    counts: BTreeMap<Category, usize>,
}

/// Names shorter than this are not looked for (too many false finds).
const MIN_NAME_LEN: usize = 2;

impl Redactor {
    pub fn new(options: Options) -> Redactor {
        let mut hosts: Vec<String> = Vec::new();
        for host in &options.known_hosts {
            let host = host.trim().to_ascii_lowercase();
            if let Some((first, _)) = host.split_once('.') {
                hosts.push(first.to_owned());
            }
            hosts.push(host);
        }
        let mut users: Vec<String> = options
            .known_users
            .iter()
            .map(|user| user.trim().to_owned())
            .filter(|user| user != "root")
            .collect();
        for names in [&mut hosts, &mut users] {
            names.retain(|name| name.chars().count() >= MIN_NAME_LEN && !is_token(name));
            names.sort();
            names.dedup();
        }
        Redactor {
            options,
            hosts,
            users,
            numbering: HashMap::new(),
            in_private_key: false,
            counts: BTreeMap::new(),
        }
    }

    fn wants(&self, category: Category) -> bool {
        self.options.categories.contains(&category)
    }

    /// How many places were redacted so far, per category.
    pub fn counts(&self) -> &BTreeMap<Category, usize> {
        &self.counts
    }

    /// The line redacted, and the hits in the input's byte coordinates (sorted, disjoint, on
    /// character boundaries).
    pub fn line(&mut self, text: &str) -> (String, Vec<Hit>) {
        if self.wants(Category::Secret) && self.in_private_key {
            if text.contains("-----END ") {
                self.in_private_key = false;
            } else if !text.trim().is_empty() {
                return self.whole(text, Category::Secret);
            }
        }
        let spans = match self.spans(text) {
            Ok(spans) => spans,
            Err(TooSlow) => return self.whole(text, Category::Custom),
        };
        if self.wants(Category::Secret)
            && detectors()
                .key_begin
                .find_spans(text, 0, 1)
                .is_ok_and(|found| !found.is_empty())
        {
            self.in_private_key = true;
        }
        let mut out = String::with_capacity(text.len());
        let mut hits = Vec::with_capacity(spans.len());
        let mut at = 0;
        for (range, category) in spans {
            out += &text[at..range.start];
            let replacement = self.replacement(category, &text[range.clone()]);
            out += &replacement;
            *self.counts.entry(category).or_default() += 1;
            at = range.end;
            hits.push(Hit {
                range,
                category,
                replacement,
            });
        }
        out += &text[at..];
        (out, hits)
    }

    /// The whole line replaced (a private key's line, or a line that took too long).
    fn whole(&mut self, text: &str, category: Category) -> (String, Vec<Hit>) {
        let replacement = category.replacement(0);
        *self.counts.entry(category).or_default() += 1;
        let hit = Hit {
            range: 0..text.len(),
            category,
            replacement: replacement.clone(),
        };
        (replacement, vec![hit])
    }

    fn replacement(&mut self, category: Category, value: &str) -> String {
        if !category.numbered() {
            return category.replacement(0);
        }
        let key = (category, value.to_lowercase());
        let next = self
            .numbering
            .keys()
            .filter(|(seen, _)| *seen == category)
            .count()
            + 1;
        let number = *self.numbering.entry(key).or_insert(next);
        category.replacement(number)
    }

    /// The finds of the ticked categories, merged (sorted, disjoint), without those inside a
    /// placeholder already there.
    fn spans(&self, text: &str) -> Result<Vec<(Range<usize>, Category)>, TooSlow> {
        let found = detectors();
        let mut spans: Vec<(Range<usize>, Category)> = Vec::new();
        let mut add = |ranges: Vec<Range<usize>>, category: Category| {
            spans.extend(
                ranges
                    .into_iter()
                    .filter(|range| !range.is_empty())
                    .map(|range| (range, category)),
            );
        };
        if self.wants(Category::Ip) {
            add(found.ipv4.find_spans(text, 0, MAX_SPANS)?, Category::Ip);
            let ipv6 = found
                .ipv6
                .find_spans(text, 0, MAX_SPANS)?
                .into_iter()
                .filter_map(|range| ipv6_address(text, range))
                .collect();
            add(ipv6, Category::Ip);
        }
        if self.wants(Category::Host) {
            add(known_names(text, &self.hosts, host_char), Category::Host);
            add(found.fqdn.find_spans(text, 0, MAX_SPANS)?, Category::Host);
        }
        if self.wants(Category::User) {
            add(known_names(text, &self.users, user_char), Category::User);
            for (matcher, group) in &found.user {
                let ranges = matcher
                    .find_spans(text, *group, MAX_SPANS)?
                    .into_iter()
                    .filter(|range| &text[range.clone()] != "root")
                    .collect();
                add(ranges, Category::User);
            }
        }
        if self.wants(Category::Secret) {
            for (matcher, group) in &found.secret {
                add(
                    matcher.find_spans(text, *group, MAX_SPANS)?,
                    Category::Secret,
                );
            }
        }
        if self.wants(Category::Email) {
            add(found.email.find_spans(text, 0, MAX_SPANS)?, Category::Email);
        }
        if self.wants(Category::Custom) {
            for custom in &self.options.custom {
                add(
                    custom.matcher.find_spans(text, 0, MAX_SPANS)?,
                    Category::Custom,
                );
            }
        }
        let tokens = found.token.find_spans(text, 0, MAX_SPANS)?;
        spans.retain(|(range, _)| {
            !tokens
                .iter()
                .any(|token| token.start <= range.start && range.end <= token.end)
        });
        Ok(merge(spans))
    }
}

/// Overlapping spans become one, named by the category of best priority.
fn merge(mut spans: Vec<(Range<usize>, Category)>) -> Vec<(Range<usize>, Category)> {
    spans.sort_by_key(|(range, category)| (range.start, category.priority()));
    let mut merged: Vec<(Range<usize>, Category)> = Vec::with_capacity(spans.len());
    for (range, category) in spans {
        match merged.last_mut() {
            Some((last, named)) if range.start < last.end => {
                last.end = last.end.max(range.end);
                if category.priority() < named.priority() {
                    *named = category;
                }
            }
            _ => merged.push((range, category)),
        }
    }
    merged
}

/// A candidate of the IPv6 pattern that is an address (a time like `10:30:00` or a MAC is
/// not), not part of a longer word (`std::fs`).
fn ipv6_address(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let candidate = &text[range.clone()];
    let trimmed = candidate.trim_end_matches('.');
    let range = range.start..range.start + trimmed.len();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    let usable = trimmed.len() <= 45
        && trimmed.bytes().any(|b| b.is_ascii_hexdigit())
        && !word(before)
        && !word(after)
        && trimmed.parse::<std::net::Ipv6Addr>().is_ok();
    usable.then_some(range)
}

fn host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '.' || c == '-'
}

fn user_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Where the names occur in `text` as whole names (ASCII case ignored): the characters next
/// to a find are no name characters (`part`); a dot after it counts as the end of a sentence
/// when no name character follows the dot.
fn known_names(text: &str, names: &[String], part: fn(char) -> bool) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for name in names {
        let needle = name.as_bytes();
        if needle.is_empty() || needle.len() > bytes.len() {
            continue;
        }
        let mut start = 0;
        while start + needle.len() <= bytes.len() {
            let end = start + needle.len();
            if bytes[start..end].eq_ignore_ascii_case(needle)
                && text.is_char_boundary(start)
                && text.is_char_boundary(end)
            {
                let before = text[..start].chars().next_back();
                let mut rest = text[end..].chars();
                let after = rest.next();
                let ends = match after {
                    None => true,
                    Some('.') => !rest.next().is_some_and(part),
                    Some(c) => !part(c),
                };
                if !before.is_some_and(part) && ends {
                    found.push(start..end);
                    start = end;
                    continue;
                }
            }
            start += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor(categories: &[Category]) -> Redactor {
        Redactor::new(Options {
            categories: categories.iter().copied().collect(),
            ..Options::default()
        })
    }

    fn redacted(categories: &[Category], text: &str) -> String {
        redactor(categories).line(text).0
    }

    /// Asserts that every line of `found` is changed and every line of `kept` is not.
    fn check(category: Category, found: &[(&str, &str)], kept: &[&str]) {
        for (input, output) in found {
            assert_eq!(
                redacted(&[category], input),
                *output,
                "{category:?}: {input}"
            );
        }
        for input in kept {
            assert_eq!(
                redacted(&[category], input),
                *input,
                "{category:?}: {input}"
            );
        }
    }

    #[test]
    fn categories_have_ids_labels_and_an_order() {
        for category in Category::ALL {
            assert_eq!(Category::from_id(category.id()), Some(category));
            assert!(!category.label().is_empty());
        }
        assert_eq!(Category::from_id("phone"), None);
        assert!(Category::Ip < Category::Custom);
    }

    #[test]
    fn ip_addresses() {
        check(
            Category::Ip,
            &[
                ("ping 1.2.3.4", "ping [IP-1]"),
                ("from 10.0.0.1:22", "from [IP-1]:22"),
                ("net 192.168.10.0/24 up", "net [IP-1]/24 up"),
                ("255.255.255.255", "[IP-1]"),
                (
                    "a 10.0.0.1 b 10.0.0.2 c 10.0.0.1",
                    "a [IP-1] b [IP-2] c [IP-1]",
                ),
                ("inet6 fe80::1/64", "inet6 [IP-1]/64"),
                ("addr 2001:db8::8a2e:370:7334.", "addr [IP-1]."),
                ("lo ::1", "lo [IP-1]"),
                ("[::ffff:10.1.2.3]:80", "[[IP-1]]:80"),
            ],
            &[
                "10.0.0.256",
                "version 1.2.3",
                "at 10:30:00",
                "mac aa:bb:cc:dd:ee:ff",
                "use std::fs::File;",
                "a :: b",
            ],
        );
    }

    #[test]
    fn host_names() {
        let mut known = Redactor::new(Options {
            categories: [Category::Host].into(),
            known_hosts: vec!["db-live-1.example.com".into(), "Web01".into(), "x".into()],
            ..Options::default()
        });
        let line = |redactor: &mut Redactor, text: &str| redactor.line(text).0;
        assert_eq!(
            line(&mut known, "ssh db-live-1.example.com"),
            "ssh [HOST-1]"
        );
        assert_eq!(line(&mut known, "root@db-live-1:~#"), "root@[HOST-2]:~#");
        assert_eq!(line(&mut known, "on WEB01."), "on [HOST-3].");
        assert_eq!(line(&mut known, "again web01"), "again [HOST-3]");
        // Not inside longer names, and not names of one letter.
        for kept in [
            "db-live-10",
            "my-web01",
            "web01.local",
            "x marks",
            "web01-b",
        ] {
            assert_eq!(line(&mut known, kept), kept);
        }
        check(
            Category::Host,
            &[
                ("git clone git.example.com", "git clone [HOST-1]"),
                ("a.b.example.org:443", "[HOST-1]:443"),
                ("Host www.patina.dev", "Host [HOST-1]"),
            ],
            &[
                "config.toml",
                "example.com",
                "1.2.3.4",
                "v1.2.3",
                "README.md",
            ],
        );
    }

    #[test]
    fn user_names() {
        let mut known = Redactor::new(Options {
            categories: [Category::User].into(),
            known_users: vec!["alice".into(), "root".into()],
            ..Options::default()
        });
        assert_eq!(known.line("whoami: alice").0, "whoami: [USER-1]");
        assert_eq!(known.line("root alice").0, "root [USER-1]");
        assert_eq!(known.line("malice alice_x").0, "malice alice_x");
        check(
            Category::User,
            &[
                ("ls /home/bob/x", "ls /home/[USER-1]/x"),
                ("cd ~carol", "cd ~[USER-1]"),
                ("cd ~carol/src", "cd ~[USER-1]/src"),
                ("ssh dave@web", "ssh [USER-1]@web"),
                ("eve@db and eve@web", "[USER-1]@db and [USER-1]@web"),
            ],
            &["root@db:~#", "cd ~/src", "a@ b", "/home/", "user root"],
        );
    }

    #[test]
    fn tokens_and_passwords() {
        let ghp = format!("ghp_{}", "a1".repeat(18));
        let jwt = "eyJhbGciOiJI.eyJzdWIiOiIx.c2lnbmF0dXJl";
        check(
            Category::Secret,
            &[
                ("password=hunter2", "password=[SECRET]"),
                ("API_KEY: abc123 rest", "API_KEY: [SECRET] rest"),
                ("token = \"a b c\" x", "token = [SECRET] x"),
                ("login --password s3cret -v", "login --password [SECRET] -v"),
                ("mysql -u root -phunter2 db", "mysql -u root -p[SECRET] db"),
                (
                    "Authorization: Bearer abc.def",
                    "Authorization: Bearer [SECRET]",
                ),
                ("curl -H 'bearer xyz123=='", "curl -H 'bearer [SECRET]'"),
                ("https://u:p4ss@h.example/", "https://u:[SECRET]@h.example/"),
                (format!("gh {ghp} x").as_str(), "gh [SECRET] x"),
                ("AKIAABCDEFGHIJKLMNOP", "[SECRET]"),
                (format!("t={jwt}").as_str(), "t=[SECRET]"),
                ("root:$6$salt$abcdefghijkl:1", "root:[SECRET]:1"),
            ],
            &[
                "Password:",
                "password reset done",
                "the token is valid",
                "https://example.com/a:b",
                "mysql -u root db",
                "ghp_short",
            ],
        );
    }

    #[test]
    fn private_keys_are_replaced_line_by_line() {
        let mut redactor = redactor(&[Category::Secret]);
        let lines = [
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "b3BlbnNzaC1rZXktdjEAAAAA",
            "",
            "QyNTUxOQAAACD",
            "-----END OPENSSH PRIVATE KEY-----",
            "after",
        ];
        let out: Vec<String> = lines.iter().map(|line| redactor.line(line).0).collect();
        assert_eq!(
            out,
            [
                "-----BEGIN OPENSSH PRIVATE KEY-----",
                "[SECRET]",
                "",
                "[SECRET]",
                "-----END OPENSSH PRIVATE KEY-----",
                "after",
            ]
        );
        assert_eq!(redactor.counts().get(&Category::Secret), Some(&2));
        // Without the category the key stays (the user unticked it).
        let mut off = redactor_without_secret();
        assert_eq!(off.line(lines[0]).0, lines[0]);
        assert_eq!(off.line(lines[1]).0, lines[1]);
    }

    fn redactor_without_secret() -> Redactor {
        redactor(&[Category::Ip])
    }

    #[test]
    fn e_mail_addresses() {
        check(
            Category::Email,
            &[
                ("mail alice@example.com now", "mail [EMAIL-1] now"),
                ("<a.b+c@sub.example.org>", "<[EMAIL-1]>"),
                ("x@y.de, x@y.de", "[EMAIL-1], [EMAIL-1]"),
            ],
            &["root@db:~#", "a@b", "@example.com"],
        );
    }

    #[test]
    fn overlapping_finds_are_merged_under_the_best_category() {
        let all = [Category::User, Category::Host, Category::Email];
        let mut redactor = redactor(&all);
        let (out, hits) = redactor.line("to alice@db.example.com");
        assert_eq!(out, "to [EMAIL-1]");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].range, 3..23);
        // Without e-mail: user and host apart.
        let out = redacted(&[Category::User, Category::Host], "to alice@db.example.com");
        assert_eq!(out, "to [USER-1]@[HOST-1]");
        // A secret inside a URL with a host: no byte of either survives.
        let out = redacted(
            &[Category::Secret, Category::Host],
            "https://u:pw@git.example.com/x",
        );
        assert!(!out.contains("pw") && !out.contains("git.example"), "{out}");
    }

    #[test]
    fn hits_point_into_the_input_and_redacting_twice_changes_nothing() {
        let mut redactor = redactor(&Category::ALL);
        let input = "ä 10.0.0.1 password=x mail a@b.example.org /home/bob";
        let (out, hits) = redactor.line(input);
        let mut rebuilt = String::new();
        let mut at = 0;
        for hit in &hits {
            assert!(at <= hit.range.start);
            rebuilt += &input[at..hit.range.start];
            rebuilt += &hit.replacement;
            at = hit.range.end;
        }
        rebuilt += &input[at..];
        assert_eq!(rebuilt, out);
        let again = redactor.line(&out).0;
        assert_eq!(again, out);
        assert_eq!(redactor.counts().get(&Category::Ip), Some(&1));
    }

    #[test]
    fn placeholders_are_known() {
        for token in [
            "[IP-1]",
            "[HOST-12]",
            "[USER-3]",
            "[EMAIL-1]",
            "[SECRET]",
            "[REDACTED]",
        ] {
            assert!(is_token(token), "{token}");
        }
        for text in ["[IP-]", "[SECRET] x", "IP-1", "[PHONE-1]"] {
            assert!(!is_token(text), "{text}");
        }
    }

    #[test]
    fn own_patterns_are_compiled_with_their_errors() {
        let (custom, errors) =
            compile_custom(&["ticket-[0-9]+".to_owned(), "(".to_owned(), String::new()]);
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].source, "ticket-[0-9]+");
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].0, 1);
        assert!(matches!(errors[0].1, PatternError::Invalid(_)));
        assert_eq!(errors[1], (2, PatternError::Empty));
        let mut redactor = Redactor::new(Options {
            categories: [Category::Custom].into(),
            custom,
            ..Options::default()
        });
        assert_eq!(redactor.line("see ticket-42.").0, "see [REDACTED].");
        // Only ticked categories count.
        let (none, _) = compile_custom(&["x".to_owned()]);
        let mut off = Redactor::new(Options {
            categories: [Category::Ip].into(),
            custom: none,
            ..Options::default()
        });
        assert_eq!(off.line("x").0, "x");
        // At most MAX_REDACT_PATTERNS are used.
        let many: Vec<String> = (0..MAX_REDACT_PATTERNS + 3)
            .map(|i| format!("p{i}"))
            .collect();
        assert_eq!(compile_custom(&many).0.len(), MAX_REDACT_PATTERNS);
    }

    #[test]
    fn a_line_that_takes_too_long_is_replaced_whole() {
        let (custom, errors) = compile_custom(&[r"([a-z]*a[a-z]{2000}[^a-z])".to_owned()]);
        assert!(errors.is_empty());
        let mut redactor = Redactor::new(Options {
            categories: [Category::Custom].into(),
            custom,
            ..Options::default()
        });
        let text = "a".repeat(crate::rules::engine::MAX_SCAN_BYTES);
        let (out, hits) = redactor.line(&text);
        assert_eq!(out, "[REDACTED]");
        assert_eq!(hits[0].range, 0..text.len());
        assert_eq!(redactor.counts().get(&Category::Custom), Some(&1));
    }
}
