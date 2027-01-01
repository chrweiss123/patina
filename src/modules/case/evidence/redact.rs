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
/// Most finds of one pattern in one line; a line with more is replaced whole (fail closed).
const MAX_SPANS: usize = 4096;
/// The placeholder of a secret.
const SECRET: &str = "[SECRET]";
/// The placeholder of an own pattern's find, and of a line that could not be searched.
const REDACTED: &str = "[REDACTED]";

/// One of the user's own patterns, compiled.
#[derive(Clone, Debug)]
pub struct Custom {
    matcher: Matcher,
}

/// The user's patterns compiled (regular expressions, case-sensitive); those that cannot be
/// used come back with their index and the reason.
pub fn compile_custom(sources: &[String]) -> (Vec<Custom>, Vec<(usize, PatternError)>) {
    let mut compiled = Vec::new();
    let mut errors = Vec::new();
    for (index, source) in sources.iter().enumerate().take(MAX_REDACT_PATTERNS) {
        match pattern::compile(source, true, false) {
            Ok(matcher) => compiled.push(Custom { matcher }),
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
    key_end: Matcher,
}

fn built_in(source: &str) -> Matcher {
    // The patterns are fixed and tested: a failure is a programming error found by the tests.
    pattern::compile(source, true, false).unwrap_or_else(|err| panic!("{source}: {err:?}"))
}

fn detectors() -> &'static Detectors {
    static DETECTORS: OnceLock<Detectors> = OnceLock::new();
    DETECTORS.get_or_init(|| Detectors {
        // Leading zeros too (`010.001.002.003`, which tools such as ping take).
        ipv4: built_in(
            r"\b0{0,2}(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])(?:\.0{0,2}(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])){3}\b",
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
            // `password=x`, `DB_PASSWORD=x`, `AWS_SECRET_ACCESS_KEY: x`, `PGPASSWORD=x`, JSON's
            // `"password": "x"`; not `bypass=1` or `compass: north`.
            (
                r#"(?i)(?:^|[^A-Za-z0-9])(?:[A-Za-z0-9]+[_-])*(?:[A-Za-z0-9]*passw(?:or)?d|pass(?:phrase)?|pwd|psk|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|client[_-]?secret|auth(?:_token)?)(?:[_-][A-Za-z0-9]+)*["']?\s*[=:]\s*("[^"]*"|'[^']*'|[^\s"']+)"#,
                1,
            ),
            // camelCase keys (`accessToken`, `clientSecret`): a lower-case start, then the word.
            (
                r#"(?:^|[^A-Za-z0-9])[a-z][A-Za-z0-9]*(?:Token|Secret|Passw(?:or)?d|Passphrase|Pwd|ApiKey|AccessKey|PrivateKey)(?:[A-Z][A-Za-z0-9]*)?["']?\s*[=:]\s*("[^"]*"|'[^']*'|[^\s"']+)"#,
                1,
            ),
            (
                r"(?i)--(?:password|passwd|token|secret|api[_-]?key|access[_-]?key)[= ](\S+)",
                1,
            ),
            // What an echoing host shows after sudo's question.
            (r"(?i)\bpassword for \S+:\s*(\S+)", 1),
            (r"\b(?:mysql|mysqldump|mariadb|mysqladmin)\b.*?\s-p(\S+)", 1),
            (r"\bsshpass\b.*?\s-p\s?(\S+)", 1),
            // `docker login -u me -p x` (not `docker run -p 80:80`).
            (
                r"\b(?:docker|podman|buildah|skopeo|helm|oras)\b[^\n]*?\blogin\b[^\n]*?\s-p\s?(\S+)",
                1,
            ),
            // Session cookies and the like: the rest of the header line.
            (r"(?i)\b(?:set-)?cookie\s*:\s*(\S[^\r\n]*)", 1),
            (r"\bcurl\b.*?\s(?:-u|--user)\s*[^\s:]+:(\S+)", 1),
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
        // Letters beyond ASCII too (`jörg@müller-bau.de`); without counted repetitions, which
        // would make the Unicode classes too large to compile.
        email: built_in(r"\b[\p{L}\p{N}._%+-]+@[\p{L}\p{N}.-]+\.\p{L}{2,}\b"),
        token: built_in(r"\[(?:IP|HOST|USER|EMAIL)-[0-9]+\]|\[SECRET\]|\[REDACTED\]"),
        key_begin: built_in(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----"),
        key_end: built_in(r"-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----"),
    })
}

/// Whether `text` is a placeholder this module writes.
pub fn is_token(text: &str) -> bool {
    detectors()
        .token
        .find_spans(text, 0, 2)
        .is_ok_and(|spans| spans.len() == 1 && spans[0] == (0..text.len()))
}

/// Where the placeholders this module writes stand in one line of text (byte ranges), so a
/// view can mark them. A line whose search takes too long marks nothing (the text itself is
/// redacted either way).
pub fn placeholders(line: &str) -> Vec<Range<usize>> {
    detectors()
        .token
        .find_spans(line, 0, MAX_SPANS)
        .unwrap_or_default()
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
    /// The numbers given so far, per category.
    numbered: BTreeMap<Category, usize>,
    /// Inside a private key block (its lines are replaced whole). Presentation mode sets it
    /// for the line it starts a search at (see `present.rs`).
    pub(crate) in_private_key: bool,
    counts: BTreeMap<Category, usize>,
}

/// Names shorter than this are not looked for (too many false finds).
const MIN_NAME_LEN: usize = 2;

impl Redactor {
    pub fn new(options: Options) -> Redactor {
        let mut hosts: Vec<String> = Vec::new();
        for host in &options.known_hosts {
            let host = host.trim().to_ascii_lowercase();
            // `db-live-1` of `db-live-1.example.com`; not `10` of `10.20.30.40`.
            if let Some((first, _)) = host.split_once('.') {
                let address = host.parse::<std::net::IpAddr>().is_ok();
                if !address && !first.bytes().all(|byte| byte.is_ascii_digit()) {
                    hosts.push(first.to_owned());
                }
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
            numbered: BTreeMap::new(),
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

    /// The line redacted (the finds are merged first, so no byte of any find is left).
    pub fn line(&mut self, text: &str) -> String {
        let spans = match self.plan(text) {
            Plan::Whole(category) => return self.whole(category),
            Plan::Spans(spans) => spans,
        };
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (range, category) in spans {
            out += &text[at..range.start];
            out += &self.replacement(category, &text[range.clone()]);
            *self.counts.entry(category).or_default() += 1;
            at = range.end;
        }
        out += &text[at..];
        out
    }

    /// A whole text (lines split at `\n`), each line as [`Redactor::line`] does it; besides,
    /// the body of a private key whose start is not in the text (a text cut off above it, such
    /// as the end of a file or the last lines of a pane) is replaced up to its end marker.
    pub fn text(&mut self, text: &str) -> String {
        let mut out: Vec<String> = Vec::new();
        // Where the lines that could be a key's body (left as they were) begin in `out`.
        let mut body_from: Option<usize> = None;
        for line in text.split('\n') {
            let in_key = self.in_private_key;
            let redacted = self.line(line);
            if self.wants(Category::Secret) && !in_key && key_end(line) {
                let from = body_from.unwrap_or(out.len());
                for earlier in &mut out[from..] {
                    if !earlier.trim().is_empty() {
                        *earlier = SECRET.to_owned();
                        *self.counts.entry(Category::Secret).or_default() += 1;
                    }
                }
            }
            body_from = (!in_key && redacted == line && pem_line(line))
                .then(|| body_from.unwrap_or(out.len()));
            out.push(redacted);
        }
        out.join("\n")
    }

    /// Where `line` would replace text (sorted, disjoint byte ranges), without replacing it:
    /// presentation mode masks these places in place (see `present.rs`). A line `line` would
    /// replace whole comes back as one range over all of it. Keeps the private key state as
    /// `line` does.
    pub(crate) fn ranges(&mut self, text: &str) -> Vec<Range<usize>> {
        match self.plan(text) {
            Plan::Whole(_) => std::iter::once(0..text.len()).collect(),
            Plan::Spans(spans) => spans.into_iter().map(|(range, _)| range).collect(),
        }
    }

    /// What `line` does with `text`: replace it whole, or replace these finds.
    fn plan(&mut self, text: &str) -> Plan {
        if self.wants(Category::Secret) && self.in_private_key {
            if text.contains("-----END ") || !(pem_body_line(text) || prefixed_pem_body(text)) {
                // The key ended (or what follows is no part of one).
                self.in_private_key = false;
            } else if !text.trim().is_empty() {
                return Plan::Whole(Category::Secret);
            }
        }
        let mut spans = match self.spans(text) {
            Ok(spans) => spans,
            Err(TooSlow) => return self.too_slow(text),
        };
        if self.wants(Category::Secret) {
            match private_key_on_line(text) {
                Ok(KeyOnLine::No) => {}
                Ok(KeyOnLine::Inside(range)) => spans = merge_one(spans, range),
                Ok(KeyOnLine::Starts(range)) => {
                    if let Some(range) = range {
                        spans = merge_one(spans, range);
                    }
                    self.in_private_key = true;
                }
                Err(TooSlow) => return self.too_slow(text),
            }
        }
        Plan::Spans(spans)
    }

    /// A line that could not be searched in time is replaced whole; if it may start a private
    /// key, the lines after it count as the key's body (the safe side), or they would show.
    fn too_slow(&mut self, text: &str) -> Plan {
        if self.wants(Category::Secret) && text.contains("BEGIN") {
            self.in_private_key = true;
        }
        Plan::Whole(Category::Custom)
    }

    /// The whole line replaced (a private key's line, or a line that took too long).
    fn whole(&mut self, category: Category) -> String {
        *self.counts.entry(category).or_default() += 1;
        category.replacement(0)
    }

    fn replacement(&mut self, category: Category, value: &str) -> String {
        if !category.numbered() {
            return category.replacement(0);
        }
        let key = (category, value.to_lowercase());
        if let Some(number) = self.numbering.get(&key) {
            return category.replacement(*number);
        }
        let numbered = self.numbered.entry(category).or_default();
        *numbered += 1;
        let number = *numbered;
        self.numbering.insert(key, number);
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
            add(finds(&found.ipv4, text, 0)?, Category::Ip);
            let ipv6 = finds(&found.ipv6, text, 0)?
                .into_iter()
                .filter_map(|range| ipv6_address(text, range))
                .collect();
            add(ipv6, Category::Ip);
        }
        if self.wants(Category::Host) {
            add(known_names(text, &self.hosts, host_char), Category::Host);
            add(finds(&found.fqdn, text, 0)?, Category::Host);
        }
        if self.wants(Category::User) {
            add(known_names(text, &self.users, user_char), Category::User);
            for (matcher, group) in &found.user {
                let ranges = finds(matcher, text, *group)?
                    .into_iter()
                    .filter(|range| &text[range.clone()] != "root")
                    .collect();
                add(ranges, Category::User);
            }
        }
        if self.wants(Category::Secret) {
            for (matcher, group) in &found.secret {
                add(finds(matcher, text, *group)?, Category::Secret);
            }
        }
        if self.wants(Category::Email) {
            add(finds(&found.email, text, 0)?, Category::Email);
        }
        if self.wants(Category::Custom) {
            for custom in &self.options.custom {
                add(finds(&custom.matcher, text, 0)?, Category::Custom);
            }
        }
        // The values of the unlocked vault: always, whatever is ticked (see `secrets::mask`).
        add(
            crate::modules::secrets::vault::mask::finds(text),
            Category::Secret,
        );
        let tokens = found.token.find_spans(text, 0, MAX_SPANS)?;
        spans.retain(|(range, _)| {
            !tokens
                .iter()
                .any(|token| token.start <= range.start && range.end <= token.end)
        });
        Ok(merge(spans))
    }
}

/// The finds of `matcher` (its group `group`). A pattern that stopped at its most finds may
/// have left more: the line is then replaced whole (fail closed).
fn finds(matcher: &Matcher, text: &str, group: usize) -> Result<Vec<Range<usize>>, TooSlow> {
    let ranges = matcher.find_spans(text, group, MAX_SPANS)?;
    if ranges.len() >= MAX_SPANS {
        Err(TooSlow)
    } else {
        Ok(ranges)
    }
}

/// A private key's marker on a line.
#[derive(Debug, PartialEq, Eq)]
enum KeyOnLine {
    No,
    /// Begin and end on the same line (a key inside JSON with `\n` in it): what is between.
    Inside(Range<usize>),
    /// A key begins and goes on in the next lines; what follows the marker on this line.
    Starts(Option<Range<usize>>),
}

/// Where a private key is on `text`.
fn private_key_on_line(text: &str) -> Result<KeyOnLine, TooSlow> {
    let found = detectors();
    let Some(begin) = found.key_begin.find_spans(text, 0, 1)?.pop() else {
        return Ok(KeyOnLine::No);
    };
    let rest = &text[begin.end..];
    if let Some(end) = found.key_end.find_spans(rest, 0, 1)?.pop() {
        let inside = begin.end..begin.end + end.start;
        return Ok(if inside.is_empty() {
            KeyOnLine::No
        } else {
            KeyOnLine::Inside(inside)
        });
    }
    let after = (!rest.trim().is_empty()).then_some(begin.end..text.len());
    Ok(KeyOnLine::Starts(after))
}

/// Whether `text` holds a private key's end marker (a line that cannot be searched in time
/// counts as one: its key body above is replaced, the safe side).
fn key_end(text: &str) -> bool {
    detectors()
        .key_end
        .find_spans(text, 0, 1)
        .map_or(true, |spans| !spans.is_empty())
}

/// What [`Redactor::line`] does with one line.
enum Plan {
    Whole(Category),
    Spans(Vec<(Range<usize>, Category)>),
}

/// Whether a line can stand inside a PEM key's body (presentation mode looks back over such
/// lines for the key's start above the rows it shows).
pub(crate) fn pem_line(text: &str) -> bool {
    pem_body_line(text) || prefixed_pem_body(text)
}

/// Whether a line can be part of a PEM key's body: base64 (also inside quotes, with a `\n`,
/// a comma or a backslash around it), a header (`Proc-Type: …`, `DEK-Info: …`), or blank.
fn pem_body_line(text: &str) -> bool {
    let line = text
        .trim()
        .trim_matches(['"', '\'', ',', ';', '+', '\\', ' '])
        .trim_end_matches("\\n")
        .trim_matches(['"', '\'', ',', ';', '\\', ' ']);
    line.is_empty()
        || line.starts_with("Proc-Type:")
        || line.starts_with("DEK-Info:")
        || line
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

/// Whether a line is a PEM key's body line behind a prefix that a tool put before it: a line
/// number (`cat -n`, `bat`), a file name (`grep -n`), a service name (`docker compose logs`) or
/// a diff sign. Its last token must be base64 and long enough (or padded) that words are not.
fn prefixed_pem_body(text: &str) -> bool {
    let token = text
        .trim_end()
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '|' | '\u{2502}' | ':'))
        .next()
        .unwrap_or("")
        .trim_start_matches(['-', '+']);
    (token.len() >= 16 || (token.len() >= 4 && token.ends_with('=')))
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

/// `spans` with `range` (a secret) added, merged again.
fn merge_one(
    mut spans: Vec<(Range<usize>, Category)>,
    range: Range<usize>,
) -> Vec<(Range<usize>, Category)> {
    spans.push((range, Category::Secret));
    merge(spans)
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
    let mut trimmed = candidate.trim_end_matches('.');
    let mut start = range.start;
    // A colon next to an address (`from 2001:db8::1: icmp_seq=1`, `x :2001:db8::5`) is no
    // part of it; `::` at either end is.
    if let Some(rest) = trimmed
        .strip_prefix(':')
        .filter(|rest| !rest.starts_with(':'))
    {
        trimmed = rest;
        start += 1;
    }
    if let Some(rest) = trimmed
        .strip_suffix(':')
        .filter(|rest| !rest.ends_with(':'))
    {
        trimmed = rest;
    }
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let usable = |range: &Range<usize>| {
        let address = &text[range.clone()];
        let before = text[..range.start].chars().next_back();
        let after = text[range.end..].chars().next();
        address.len() <= 45
            && address.bytes().any(|b| b.is_ascii_hexdigit())
            && !word(before)
            && !word(after)
            && address.parse::<std::net::Ipv6Addr>().is_ok()
    };
    let range = start..start + trimmed.len();
    // tcpdump's port after a dot (`2001:db8::1.443`) is no part of the address.
    let without_port = trimmed
        .rsplit_once('.')
        .filter(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        .map(|(address, _)| start..start + address.len());
    // A port after a full address without brackets (`2001:db8:0:0:0:0:0:1:22`): nine groups.
    let without_group_port = trimmed
        .rsplit_once(':')
        .filter(|(address, port)| {
            address.matches(':').count() == 7
                && !address.contains("::")
                && !port.is_empty()
                && port.len() <= 5
                && port.bytes().all(|b| b.is_ascii_digit())
        })
        .map(|(address, _)| start..start + address.len());
    // A name ending in hex letters before a colon (`src:2001:db8::5`): the address follows
    // the colon.
    let after_name = trimmed
        .split_once(':')
        .filter(|(name, rest)| {
            !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphabetic())
                && !rest.starts_with(':')
        })
        .map(|(name, _)| start + name.len() + 1..range.end);
    std::iter::once(range)
        .chain(without_port)
        .chain(without_group_port)
        .chain(after_name)
        .find(usable)
}

fn host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '.' || c == '-'
}

fn user_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The length in bytes of the start of `text` that equals `folded` when both are lower-cased
/// (by character, so `MÜLLER` is `müller`); `None` if it does not start with it.
fn fold_prefix(text: &str, folded: &[char]) -> Option<usize> {
    let mut wanted = folded.iter();
    for (at, c) in text.char_indices() {
        for lower in c.to_lowercase() {
            if wanted.next() != Some(&lower) {
                return None;
            }
        }
        if wanted.as_slice().is_empty() {
            return Some(at + c.len_utf8());
        }
    }
    None
}

/// Where `names` occur in `text` at all, inside longer words too (case ignored, also beyond
/// ASCII); sorted, disjoint. For names that are long enough not to be words of their own.
pub(crate) fn embedded_names(text: &str, names: &[String]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for name in names {
        let folded: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
        let Some(&first) = folded.first() else {
            continue;
        };
        for (start, c) in text.char_indices() {
            if c.to_lowercase().next() == Some(first) {
                if let Some(length) = fold_prefix(&text[start..], &folded) {
                    found.push(start..start + length);
                }
            }
        }
    }
    found.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start < last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Where the names occur in `text` as whole names (case ignored, also beyond ASCII): the
/// characters next to a find are no name characters (`part`); a dot after it counts as the end
/// of a sentence when no name character follows the dot.
fn known_names(text: &str, names: &[String], part: fn(char) -> bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for name in names {
        let folded: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
        let Some(&first) = folded.first() else {
            continue;
        };
        let mut start = 0;
        while start < text.len() {
            let c = text[start..].chars().next().unwrap_or_default();
            let next = start + c.len_utf8().max(1);
            if c.to_lowercase().next() != Some(first) {
                start = next;
                continue;
            }
            let Some(length) = fold_prefix(&text[start..], &folded) else {
                start = next;
                continue;
            };
            let end = start + length;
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
            start = next;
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
        redactor(categories).line(text)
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
    fn a_port_after_a_full_ipv6_address_without_brackets_is_no_part_of_it() {
        assert_eq!(
            redacted(&[Category::Ip], "connect 2001:db8:0:0:0:0:0:17:22 refused"),
            "connect [IP-1]:22 refused"
        );
        assert_eq!(
            redacted(&[Category::Ip], "from fe80:0:0:0:1c2b:3dff:fe4e:5f60:2222"),
            "from [IP-1]:2222"
        );
        // A full address is a full address, and a time is not.
        assert_eq!(
            redacted(&[Category::Ip], "up 2001:db8:0:0:0:0:0:17 at 10:30:00"),
            "up [IP-1] at 10:30:00"
        );
    }

    #[test]
    fn known_names_match_in_any_case_also_beyond_ascii() {
        let mut redactor = Redactor::new(Options {
            categories: [Category::User, Category::Host].into_iter().collect(),
            known_users: vec!["Jörg".into(), "ÅSA".into(), "İrem".into()],
            known_hosts: vec!["Büro-PC".into()],
            ..Options::default()
        });
        assert_eq!(
            redactor.line("JÖRG, jörg and åsa on büro-pc; Jörgen is another; İREM"),
            "[USER-1], [USER-1] and [USER-2] on [HOST-1]; Jörgen is another; [USER-3]"
        );
    }

    #[test]
    fn embedded_names_are_found_inside_words_and_merged() {
        let names = ["mira".to_owned(), "mirakov".to_owned(), "MÜLLER".to_owned()];
        let text = "x-mirakov-y, Mira, müllerbau and nothing";
        let found: Vec<&str> = embedded_names(text, &names)
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(found, ["mirakov", "Mira", "müller"]);
        assert!(embedded_names("plain", &[String::new()]).is_empty());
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
                (
                    "64 bytes from 2001:db8::1: icmp_seq=1",
                    "64 bytes from [IP-1]: icmp_seq=1",
                ),
                ("x :2001:db8::5", "x :[IP-1]"),
            ],
            &[
                "10.0.0.256",
                "version 1.2.3",
                "at 10:30:00",
                "mac aa:bb:cc:dd:ee:ff",
                "use std::fs::File;",
                "a :: b",
                "at 10:30:",
            ],
        );
    }

    #[test]
    fn ipv4_addresses_with_leading_zeros() {
        check(
            Category::Ip,
            &[
                ("ping 010.001.002.003", "ping [IP-1]"),
                ("from 192.168.001.010:22", "from [IP-1]:22"),
            ],
            &["10.0.0.256", "0001.2.3.4", "1.2.3"],
        );
    }

    #[test]
    fn ipv6_addresses_with_a_port_or_a_name_before_them() {
        check(
            Category::Ip,
            &[
                // tcpdump writes the port after a dot.
                (
                    "IP6 2001:db8::1.443 > 2001:db8::2.55012: Flags [S]",
                    "IP6 [IP-1].443 > [IP-2].55012: Flags [S]",
                ),
                ("IP ::ffff:10.1.2.3.80 > x", "IP [IP-1].80 > x"),
                // A name whose last letters are hex digits, with a colon.
                ("src:2001:db8::5 dst:2001:db8::6", "src:[IP-1] dst:[IP-2]"),
                ("peeraddr:fe80::1", "peeraddr:[IP-1]"),
            ],
            &["use self::abc::def;", "Vec::new()", "x.1:2:3"],
        );
    }

    #[test]
    fn host_names() {
        let mut known = Redactor::new(Options {
            categories: [Category::Host].into(),
            known_hosts: vec!["db-live-1.example.com".into(), "Web01".into(), "x".into()],
            ..Options::default()
        });
        let line = |redactor: &mut Redactor, text: &str| redactor.line(text);
        assert_eq!(
            line(&mut known, "ssh db-live-1.example.com"),
            "ssh [HOST-1]"
        );
        assert_eq!(line(&mut known, "root@db-live-1:~#"), "root@[HOST-2]:~#");
        assert_eq!(line(&mut known, "on WEB01."), "on [HOST-3].");
        assert_eq!(line(&mut known, "again web01"), "again [HOST-3]");
        // A host known by its address: its first number is no name.
        let mut address = Redactor::new(Options {
            categories: [Category::Host].into(),
            known_hosts: vec!["10.20.30.40".into()],
            ..Options::default()
        });
        assert_eq!(line(&mut address, "total 10"), "total 10");
        assert_eq!(line(&mut address, "ping 10.20.30.40"), "ping [HOST-1]");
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
        assert_eq!(known.line("whoami: alice"), "whoami: [USER-1]");
        assert_eq!(known.line("root alice"), "root [USER-1]");
        assert_eq!(known.line("malice alice_x"), "malice alice_x");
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
                // Prefixed names (env, docker inspect, .env files), JSON keys, flags.
                ("DB_PASSWORD=hunter2", "DB_PASSWORD=[SECRET]"),
                (
                    "MYSQL_ROOT_PASSWORD=hunter2 x",
                    "MYSQL_ROOT_PASSWORD=[SECRET] x",
                ),
                (
                    "AWS_SECRET_ACCESS_KEY=abc",
                    "AWS_SECRET_ACCESS_KEY=[SECRET]",
                ),
                ("GITLAB_TOKEN=glx1", "GITLAB_TOKEN=[SECRET]"),
                ("PGPASSWORD=x psql", "PGPASSWORD=[SECRET] psql"),
                ("{\"password\": \"hunter2\"}", "{\"password\": [SECRET]}"),
                ("\"api_key\":\"k\"", "\"api_key\":[SECRET]"),
                ("app --token abc123 -v", "app --token [SECRET] -v"),
                ("app --secret=abc", "app --secret=[SECRET]"),
                (
                    "[sudo] password for admin: hunter2",
                    "[sudo] password for admin: [SECRET]",
                ),
                ("sshpass -p hunter2 ssh h", "sshpass -p [SECRET] ssh h"),
                (
                    "curl -u bob:hunter2 https://x",
                    "curl -u bob:[SECRET] https://x",
                ),
            ],
            &[
                "Password:",
                "password reset done",
                "bypass=1",
                "compass: north",
                "author: John",
                "[sudo] password for admin:",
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
        let out: Vec<String> = lines.iter().map(|line| redactor.line(line)).collect();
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
        assert_eq!(off.line(lines[0]), lines[0]);
        assert_eq!(off.line(lines[1]), lines[1]);
    }

    #[test]
    fn a_private_key_on_one_line_is_redacted_and_the_lines_after_it_stay() {
        // A service account file: the key inside JSON, with `\n` in it.
        let mut json = redactor(&[Category::Secret]);
        let line = r#"  "private_key": "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----\n","#;
        let out = json.line(line);
        assert!(!out.contains("MIIEvQ"), "{out}");
        let next = r#"  "client_email": "a@b.example","#;
        assert_eq!(json.line(next), next);
        // Begin and end on one line without a key name before them.
        let mut plain = redactor(&[Category::Secret]);
        assert_eq!(
            plain.line(
                "x -----BEGIN RSA PRIVATE KEY-----\\nMIIEabc\\n-----END RSA PRIVATE KEY----- y"
            ),
            "x -----BEGIN RSA PRIVATE KEY-----[SECRET]-----END RSA PRIVATE KEY----- y"
        );
        assert_eq!(plain.line("after"), "after");
        // A marker that only names a key (grep) does not swallow what follows.
        let mut grep = redactor(&[Category::Secret]);
        let found = "x.pem:-----BEGIN RSA PRIVATE KEY-----";
        assert_eq!(grep.line(found), found);
        let other = "y.txt: plain words here";
        assert_eq!(grep.line(other), other);
        // The rest of a line after the marker is part of the key.
        let mut rest = redactor(&[Category::Secret]);
        assert_eq!(
            rest.line("-----BEGIN EC PRIVATE KEY-----MHcCAQEE"),
            "-----BEGIN EC PRIVATE KEY-----[SECRET]"
        );
        assert_eq!(rest.line("AwEHoUQDQgAE"), "[SECRET]");
        assert_eq!(
            rest.line("-----END EC PRIVATE KEY-----"),
            "-----END EC PRIVATE KEY-----"
        );
    }

    #[test]
    fn a_private_key_behind_a_line_prefix_is_redacted() {
        let bodies = [
            "b3BlbnNzaC1rZXktdjEAAAAABG5vbmU=",
            "MIIEowIBAAKCAQEAxq9Z3f0aB1cD2eF3gH4",
        ];
        // How `cat -n`, `bat`, `grep -n`, `docker compose logs` and a diff show the key.
        let renderings: [fn(usize, &str) -> String; 5] = [
            |n, text| format!("{n:>6}\t{text}"),
            |n, text| format!("{n:>4} \u{2502} {text}"),
            |n, text| format!("id_rsa:{n}:{text}"),
            |_, text| format!("web-1  | {text}"),
            |_, text| format!("-{text}"),
        ];
        for render in renderings {
            let mut redactor = redactor(&[Category::Secret]);
            let mut lines = vec![render(1, "-----BEGIN OPENSSH PRIVATE KEY-----")];
            lines.extend(
                bodies
                    .iter()
                    .enumerate()
                    .map(|(i, body)| render(i + 2, body)),
            );
            lines.push(render(4, "-----END OPENSSH PRIVATE KEY-----"));
            let after = "after: plain words";
            lines.push(after.to_string());
            let out: Vec<String> = lines.iter().map(|line| redactor.line(line)).collect();
            for body in bodies {
                assert!(
                    out.iter().all(|line| !line.contains(&body[..12])),
                    "{lines:?} -> {out:?}"
                );
            }
            assert_eq!(out.last().map(String::as_str), Some(after), "{out:?}");
        }
        // A marker that only names a key (grep) still does not swallow what follows.
        let mut grep = redactor(&[Category::Secret]);
        let found = "x.pem:-----BEGIN RSA PRIVATE KEY-----";
        assert_eq!(grep.line(found), found);
        let other = "y.txt: plain words here";
        assert_eq!(grep.line(other), other);
    }

    #[test]
    fn a_secret_across_a_search_window_is_redacted_whole() {
        let text = format!("{}password={}", "x ".repeat(2035), "v".repeat(100));
        let out = redacted(&[Category::Secret], &text);
        assert!(!out.contains("vvvv"), "{}", &out[out.len() - 40..]);
        assert!(out.ends_with("password=[SECRET]"));
    }

    #[test]
    fn a_pattern_with_more_finds_than_its_limit_replaces_the_line() {
        let (custom, _) = compile_custom(&["[0-9]".to_owned()]);
        let mut redactor = Redactor::new(Options {
            categories: [Category::Custom].into(),
            custom,
            ..Options::default()
        });
        assert_eq!(redactor.line(&"7".repeat(5000)), "[REDACTED]");
    }

    #[test]
    fn numbers_stay_the_same_across_many_values() {
        let mut redactor = redactor(&[Category::Ip]);
        let address = |index: u32| format!("10.{}.{}.1", index / 256, index % 256);
        for index in 0..3000 {
            assert_eq!(
                redactor.line(&address(index)),
                format!("[IP-{}]", index + 1)
            );
        }
        assert_eq!(redactor.line(&address(0)), "[IP-1]");
        assert_eq!(redactor.line(&address(2999)), "[IP-3000]");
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
    fn e_mail_addresses_with_letters_beyond_ascii() {
        check(
            Category::Email,
            &[
                ("mail jörg@example.com now", "mail [EMAIL-1] now"),
                ("an info@müller-bau.de.", "an [EMAIL-1]."),
                ("von müller.hans@firma.de", "von [EMAIL-1]"),
            ],
            &["größe: 3", "ä@ö"],
        );
    }

    #[test]
    fn camel_case_keys_of_tokens_and_secrets() {
        check(
            Category::Secret,
            &[
                (
                    "{\"accessToken\": \"abc123\", \"x\": 1}",
                    "{\"accessToken\": [SECRET], \"x\": 1}",
                ),
                ("clientSecret: abc", "clientSecret: [SECRET]"),
                ("sessionToken=abc rest", "sessionToken=[SECRET] rest"),
                ("awsSecretAccessKey = abc", "awsSecretAccessKey = [SECRET]"),
            ],
            &["tokenType: Bearer", "bypass=1", "secretary: Ann"],
        );
    }

    #[test]
    fn overlapping_finds_are_merged_under_the_best_category() {
        let all = [Category::User, Category::Host, Category::Email];
        let mut redactor = redactor(&all);
        let out = redactor.line("to alice@db.example.com");
        assert_eq!(out, "to [EMAIL-1]");
        assert_eq!(redactor.counts().values().sum::<usize>(), 1);
        assert_eq!(redactor.counts().get(&Category::Email), Some(&1));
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
    fn every_find_is_replaced_and_redacting_twice_changes_nothing() {
        let mut redactor = redactor(&Category::ALL);
        let input = "ä 10.0.0.1 password=x mail a@b.example.org /home/bob";
        let out = redactor.line(input);
        for original in ["10.0.0.1", "=x", "a@b", "example", "bob"] {
            assert!(!out.contains(original), "{original}: {out}");
        }
        assert!(
            out.starts_with("ä [IP-1] ") && out.contains("[SECRET]"),
            "{out}"
        );
        let again = redactor.line(&out);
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
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].0, 1);
        assert!(matches!(errors[0].1, PatternError::Invalid(_)));
        assert_eq!(errors[1], (2, PatternError::Empty));
        let mut redactor = Redactor::new(Options {
            categories: [Category::Custom].into(),
            custom,
            ..Options::default()
        });
        assert_eq!(redactor.line("see ticket-42."), "see [REDACTED].");
        // Only ticked categories count.
        let (none, _) = compile_custom(&["x".to_owned()]);
        let mut off = Redactor::new(Options {
            categories: [Category::Ip].into(),
            custom: none,
            ..Options::default()
        });
        assert_eq!(off.line("x"), "x");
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
        assert_eq!(redactor.line(&text), "[REDACTED]");
        assert_eq!(redactor.counts().get(&Category::Custom), Some(&1));
    }

    #[test]
    fn a_key_begin_line_that_takes_too_long_still_hides_the_key_after_it() {
        let (custom, _) = compile_custom(&[r"([a-z]*a[a-z]{2000}[^a-z])".to_owned()]);
        let mut redactor = Redactor::new(Options {
            categories: [Category::Custom, Category::Secret].into(),
            custom,
            ..Options::default()
        });
        let whole = |text: &str| {
            vec![Range {
                start: 0,
                end: text.len(),
            }]
        };
        let begin = format!(
            "-----BEGIN OPENSSH PRIVATE KEY----- {}",
            "a".repeat(crate::rules::engine::MAX_SCAN_BYTES)
        );
        assert_eq!(redactor.ranges(&begin), whole(&begin));
        // The search gave up on the begin line: the body after it is hidden all the same.
        let body = "b3BlbnNzaC1rZXktdjEAAAAA";
        assert_eq!(redactor.ranges(body), whole(body));
    }
}
