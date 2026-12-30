// SPDX-License-Identifier: GPL-3.0-or-later
//! Indicators of compromise (SOC tools): IPv4 and IPv6 addresses, domains, URLs, e-mail
//! addresses and hashes (MD5, SHA-1, SHA-256, SHA-512) found in a text, with their counts;
//! defanging and refanging; export as a plain list, CSV or JSON.
//!
//! Pure functions, nothing about the interface (the card is `iocs_card.rs`, the app's part
//! `iocs_app.rs`). Nothing here touches the network: enrichment is a plugin's job (`ioc.enrich`,
//! see `plugin/enrich.rs`), and only for the values the user picks.
//!
//! # Detection
//! The text is refanged first ([`refang`]), so `hxxp://evil[.]example[.]com` is found as the URL
//! it stands for. Then, line by line: URLs (the link detector, `links::find_url_ranges`), IPv6
//! and IPv4 addresses (the log highlighting's detectors, checked with the standard library's
//! parser), e-mail addresses, hashes (whole hex words of 32, 40, 64 or 128 digits with at least
//! one digit and one letter, so a long number or word is none) and domains. A URL's host is
//! listed as a domain or address too. A match never overlaps an earlier, stronger one.
//!
//! A domain needs two or more labels, each 1 to 63 letters, digits and hyphens (not at either
//! end), and a top-level domain from a built-in list ([`TLDS`]: the common generic ones and the
//! country codes). Two-label names whose ending is a common file extension that is also a
//! country code (`main.rs`, `setup.py`, `README.md`) are not taken for domains. It is a guess for
//! the eye, not a resolver: `a.b` is no domain, but a file name with a rare ending may be one.
//!
//! # Bounds
//! At most [`MAX_TEXT`] bytes are scanned (the newest part is kept by the caller), at most
//! [`MAX_IOCS`] different values kept, and values longer than [`MAX_VALUE`] characters skipped.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use crate::loghl::detect;

/// Most bytes of text scanned.
pub const MAX_TEXT: usize = 4 * 1024 * 1024;
/// Most different values kept.
pub const MAX_IOCS: usize = 10_000;
/// Longest value kept, in characters.
pub const MAX_VALUE: usize = 2048;
/// Longest line scanned, in characters (a longer one is scanned in pieces of this size).
const MAX_LINE: usize = 64 * 1024;

/// What an IOC is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Ipv4,
    Ipv6,
    Domain,
    Url,
    Email,
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Ipv4,
        Kind::Ipv6,
        Kind::Domain,
        Kind::Url,
        Kind::Email,
        Kind::Md5,
        Kind::Sha1,
        Kind::Sha256,
        Kind::Sha512,
    ];

    /// The id in exports and in the `enrich` call of plugins.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Ipv4 => "ipv4",
            Kind::Ipv6 => "ipv6",
            Kind::Domain => "domain",
            Kind::Url => "url",
            Kind::Email => "email",
            Kind::Md5 => "md5",
            Kind::Sha1 => "sha1",
            Kind::Sha256 => "sha256",
            Kind::Sha512 => "sha512",
        }
    }

    /// The English label (a `tr()` key).
    pub fn label(self) -> &'static str {
        match self {
            Kind::Ipv4 => "IPv4",
            Kind::Ipv6 => "IPv6",
            Kind::Domain => "Domain",
            Kind::Url => "URL",
            Kind::Email => "E-mail",
            Kind::Md5 => "MD5",
            Kind::Sha1 => "SHA-1",
            Kind::Sha256 => "SHA-256",
            Kind::Sha512 => "SHA-512",
        }
    }

    /// Whether it is a hash (defanging leaves it as it is).
    #[cfg(test)]
    pub fn is_hash(self) -> bool {
        matches!(self, Kind::Md5 | Kind::Sha1 | Kind::Sha256 | Kind::Sha512)
    }
}

/// One value found, how often, in the order of its first appearance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ioc {
    pub kind: Kind,
    /// Refanged; domains, e-mail addresses, hashes and IPv6 addresses in lower case.
    pub value: String,
    pub count: usize,
}

/// What a scan found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub iocs: Vec<Ioc>,
    /// More than [`MAX_IOCS`] values, or more than [`MAX_TEXT`] bytes: the rest is left out.
    pub cut: bool,
}

impl Found {
    /// How many values of `kind` there are.
    pub fn of(&self, kind: Kind) -> usize {
        self.iocs.iter().filter(|ioc| ioc.kind == kind).count()
    }
}

/// The top-level domains a domain may end in: common generic ones and every country code.
pub const TLDS: &[&str] = &[
    "com", "net", "org", "edu", "gov", "mil", "int", "info", "biz", "app", "dev", "xyz", "top",
    "online", "site", "club", "shop", "icu", "cyou", "buzz", "onion", "arpa", "cloud", "live",
    "tech", "store", "ac", "ad", "ae", "af", "ag", "ai", "al", "am", "ao", "aq", "ar", "as", "at",
    "au", "aw", "ax", "az", "ba", "bb", "bd", "be", "bf", "bg", "bh", "bi", "bj", "bm", "bn", "bo",
    "br", "bs", "bt", "bw", "by", "bz", "ca", "cc", "cd", "cf", "cg", "ch", "ci", "ck", "cl", "cm",
    "cn", "co", "cr", "cu", "cv", "cw", "cx", "cy", "cz", "de", "dj", "dk", "dm", "do", "dz", "ec",
    "ee", "eg", "er", "es", "et", "eu", "fi", "fj", "fk", "fm", "fo", "fr", "ga", "gd", "ge", "gf",
    "gg", "gh", "gi", "gl", "gm", "gn", "gp", "gq", "gr", "gs", "gt", "gu", "gw", "gy", "hk", "hm",
    "hn", "hr", "ht", "hu", "id", "ie", "il", "im", "in", "io", "iq", "ir", "is", "it", "je", "jm",
    "jo", "jp", "ke", "kg", "kh", "ki", "km", "kn", "kp", "kr", "kw", "ky", "kz", "la", "lb", "lc",
    "li", "lk", "lr", "ls", "lt", "lu", "lv", "ly", "ma", "mc", "md", "me", "mg", "mh", "mk", "ml",
    "mm", "mn", "mo", "mp", "mq", "mr", "ms", "mt", "mu", "mv", "mw", "mx", "my", "mz", "na", "nc",
    "ne", "nf", "ng", "ni", "nl", "no", "np", "nr", "nu", "nz", "om", "pa", "pe", "pf", "pg", "ph",
    "pk", "pl", "pm", "pn", "pr", "ps", "pt", "pw", "py", "qa", "re", "ro", "rs", "ru", "rw", "sa",
    "sb", "sc", "sd", "se", "sg", "sh", "si", "sk", "sl", "sm", "sn", "so", "sr", "ss", "st", "su",
    "sv", "sx", "sy", "sz", "tc", "td", "tf", "tg", "th", "tj", "tk", "tl", "tm", "tn", "to", "tr",
    "tt", "tv", "tw", "tz", "ua", "ug", "uk", "us", "uy", "uz", "va", "vc", "ve", "vg", "vi", "vn",
    "vu", "wf", "ws", "ye", "yt", "za", "zm", "zw",
];

/// Country codes that are also common file extensions: `<name>.<ext>` with two labels is a file
/// name, not a domain.
const FILE_ENDINGS: &[&str] = &[
    "rs", "py", "md", "sh", "pl", "pm", "so", "cc", "ps", "mk", "ml", "cs", "hs", "in", "am", "sy",
    "tf", "ts", "gz", "do", "ai", "ac", "im", "al", "st", "sc",
];

/// Whether `c` can be in a domain label.
fn label_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-'
}

/// Whether `name` (lower case) is a domain as the module documentation describes.
pub fn is_domain(name: &str) -> bool {
    if name.len() > 253 || !name.contains('.') {
        return false;
    }
    let labels: Vec<&str> = name.split('.').collect();
    let ok = labels.iter().all(|label| {
        (1..=63).contains(&label.len())
            && label.chars().all(label_char)
            && !label.starts_with('-')
            && !label.ends_with('-')
    });
    let tld = labels[labels.len() - 1];
    ok && TLDS.contains(&tld) && !(labels.len() == 2 && FILE_ENDINGS.contains(&tld))
}

/// The defanged forms that [`refang`] makes whole again (lower case; matched without case),
/// longest first.
const FANGS: &[(&str, &str)] = &[
    ("[://]", "://"),
    ("[dot]", "."),
    ("(dot)", "."),
    ("{dot}", "."),
    ("[.]", "."),
    ("(.)", "."),
    ("{.}", "."),
    ("[:]", ":"),
    ("[at]", "@"),
    ("(at)", "@"),
    ("[@]", "@"),
    ("hxxps", "https"),
    ("hxxp", "http"),
    ("fxp", "ftp"),
];

/// What follows a defanged scheme (`hxxps://`, `hxxp[://]`, `fxp[:]//`): a scheme word
/// followed by anything else stays (`fxp[.]example[.]com` is the domain `fxp.example.com`).
const SCHEME_ENDS: &[&str] = &["://", "[://]", "[:]//"];

/// `text` with defanged forms made whole: `[.]`, `(.)`, `{.}`, `[dot]` to `.`, `[:]` to `:`,
/// `[://]` to `://`, `[@]`, `[at]`, `(at)` to `@`, `hxxp(s)` to `http(s)` and `fxp` to `ftp`
/// (the schemes only at a word start). Matched without case.
pub fn refang(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let bytes = text.as_bytes();
    'outer: while i < text.len() {
        for (fang, whole) in FANGS {
            let end = i + fang.len();
            let scheme = fang.chars().all(|c| c.is_ascii_alphabetic());
            if end <= text.len()
                && text.is_char_boundary(end)
                && text[i..end].eq_ignore_ascii_case(fang)
                && (!scheme
                    || ((i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
                        && SCHEME_ENDS.iter().any(|tail| text[end..].starts_with(tail))))
            {
                out.push_str(whole);
                i = end;
                continue 'outer;
            }
        }
        let c = text[i..].chars().next().expect("inside the text");
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `value` of `kind` defanged: dots to `[.]`, `@` to `[@]`, the colons of IPv6 to `[:]`, the
/// scheme of a URL to `hxxp(s)`/`fxp`. Hashes stay as they are.
pub fn defang(kind: Kind, value: &str) -> String {
    match kind {
        Kind::Ipv4 | Kind::Domain => value.replace('.', "[.]"),
        Kind::Ipv6 => value.replace(':', "[:]"),
        Kind::Email => value.replace('.', "[.]").replace('@', "[@]"),
        Kind::Url => {
            let (scheme, rest) = value.split_once("://").unwrap_or(("", value));
            let scheme = match scheme.to_ascii_lowercase().as_str() {
                "http" => "hxxp".to_owned(),
                "https" => "hxxps".to_owned(),
                "ftp" => "fxp".to_owned(),
                _ => scheme.to_owned(),
            };
            let rest = rest.replace('.', "[.]");
            if scheme.is_empty() {
                rest
            } else {
                format!("{scheme}://{rest}")
            }
        }
        Kind::Md5 | Kind::Sha1 | Kind::Sha256 | Kind::Sha512 => value.to_owned(),
    }
}

/// The hash kind of a hex word of `len` digits.
fn hash_kind(len: usize) -> Option<Kind> {
    match len {
        32 => Some(Kind::Md5),
        40 => Some(Kind::Sha1),
        64 => Some(Kind::Sha256),
        128 => Some(Kind::Sha512),
        _ => None,
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Hashes: whole hex words of 32, 40, 64 or 128 digits with a digit and a letter in them.
fn find_hashes(chars: &[char]) -> Vec<(Range<usize>, Kind)> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_word(chars[i]) {
            i += 1;
        }
        let word = &chars[start..i];
        let mixed = word.iter().any(char::is_ascii_digit)
            && word.iter().any(|c| matches!(c, 'a'..='f' | 'A'..='F'));
        if let Some(kind) = hash_kind(word.len()) {
            if mixed && word.iter().all(char::is_ascii_hexdigit) {
                found.push((start..i, kind));
            }
        }
    }
    found
}

/// The end of a run of domain characters (labels and dots) from `start`.
fn domain_run(chars: &[char], start: usize) -> usize {
    let mut end = start;
    while end < chars.len() && (label_char(chars[end]) || chars[end] == '.') {
        end += 1;
    }
    end
}

/// Domains: runs of labels and dots that [`is_domain`] takes, not inside a longer word, a path
/// (`/` or `\` before it) or an e-mail address.
fn find_domains(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = domain_run(chars, start);
        i = end.max(start + 1);
        let before = start.checked_sub(1).map(|at| chars[at]);
        if before.is_some_and(|c| is_word(c) || matches!(c, '/' | '\\' | '@' | '.' | '-')) {
            continue;
        }
        while end > start && matches!(chars[end - 1], '.' | '-') {
            end -= 1;
        }
        let after = chars.get(end).copied();
        if after.is_some_and(|c| is_word(c) || c == '@') {
            continue;
        }
        let name: String = chars[start..end]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        if is_domain(&name) {
            found.push(start..end);
        }
    }
    found
}

/// Whether `c` can be in the local part of an e-mail address.
fn local_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

/// E-mail addresses: a local part, `@` and a domain [`is_domain`] takes.
fn find_emails(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for at in 0..chars.len() {
        if chars[at] != '@' {
            continue;
        }
        let mut start = at;
        while start > 0 && local_char(chars[start - 1]) && at - start < 64 {
            start -= 1;
        }
        while start < at && chars[start] == '.' {
            start += 1;
        }
        if start == at || chars[at - 1] == '.' {
            continue;
        }
        let mut end = domain_run(chars, at + 1);
        while end > at + 1 && matches!(chars[end - 1], '.' | '-') {
            end -= 1;
        }
        let domain: String = chars[at + 1..end]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        if is_domain(&domain) {
            found.push(start..end);
        }
    }
    found
}

/// The host of `url` (without user, port and brackets), if it has one.
fn url_host(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if let Some(v6) = host.strip_prefix('[') {
        return v6.split_once(']').map(|(inside, _)| inside);
    }
    Some(host.split(':').next().unwrap_or(host))
}

/// What a host is: an address or a domain.
fn host_kind(host: &str) -> Option<(Kind, String)> {
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Some((Kind::Ipv4, host.to_owned()));
    }
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some((Kind::Ipv6, host.to_ascii_lowercase()));
    }
    let lower = host.to_ascii_lowercase();
    is_domain(&lower).then_some((Kind::Domain, lower))
}

/// The matches of one line, ordered, without overlaps (stronger kinds first: URL, e-mail,
/// IPv6, IPv4, hash, domain), and the hosts of its URLs.
fn line_matches(chars: &[char]) -> Vec<(Range<usize>, Kind)> {
    // By start; the ranges in it never overlap, so their ends are sorted too and the one that
    // starts last before a new range ends is the only one that can overlap it (a line with
    // thousands of matches stays fast).
    let mut taken: BTreeMap<usize, (usize, Kind)> = BTreeMap::new();
    let add = |range: Range<usize>, kind: Kind, taken: &mut BTreeMap<usize, (usize, Kind)>| {
        let overlaps = taken
            .range(..range.end)
            .next_back()
            .is_some_and(|(_, (end, _))| *end > range.start);
        if !overlaps && !range.is_empty() {
            taken.insert(range.start, (range.end, kind));
        }
    };
    for range in crate::links::find_url_ranges(chars) {
        add(range, Kind::Url, &mut taken);
    }
    for range in find_emails(chars) {
        add(range, Kind::Email, &mut taken);
    }
    for range in detect::find_ipv6(chars) {
        add(range, Kind::Ipv6, &mut taken);
    }
    for range in detect::find_ipv4(chars) {
        add(range, Kind::Ipv4, &mut taken);
    }
    for (range, kind) in find_hashes(chars) {
        add(range, kind, &mut taken);
    }
    for range in find_domains(chars) {
        add(range, Kind::Domain, &mut taken);
    }
    taken
        .into_iter()
        .map(|(start, (end, kind))| (start..end, kind))
        .collect()
}

/// The IOCs to mark in one terminal row as it is shown (not refanged): ordered, without
/// overlaps, values longer than [`MAX_VALUE`] left out.
pub fn row_marks(chars: &[char]) -> Vec<(Range<usize>, Kind)> {
    let mut marks = line_matches(chars);
    marks.retain(|(range, _)| range.len() <= MAX_VALUE);
    marks
}

/// The values of one line in order: each match, and after a URL its host.
fn line_values(chars: &[char]) -> Vec<(Kind, String)> {
    let mut values = Vec::new();
    for (range, kind) in line_matches(chars) {
        if range.len() > MAX_VALUE {
            continue;
        }
        let raw: String = chars[range].iter().collect();
        match kind {
            Kind::Url => {
                let host = url_host(&raw).and_then(host_kind);
                values.push((kind, raw));
                values.extend(host);
            }
            Kind::Ipv4 => values.push((kind, raw)),
            _ => values.push((kind, raw.to_ascii_lowercase())),
        }
    }
    values
}

/// `line` in pieces of at most [`MAX_LINE`] characters, each cut after a blank where there is
/// one in its last [`MAX_VALUE`] characters (so a value is not cut into a different one).
fn pieces(line: &[char]) -> Vec<&[char]> {
    let mut out = Vec::new();
    let mut rest = line;
    while rest.len() > MAX_LINE {
        let at = (MAX_LINE - MAX_VALUE..MAX_LINE)
            .rev()
            .find(|at| rest[*at].is_whitespace())
            .map_or(MAX_LINE, |at| at + 1);
        let (piece, tail) = rest.split_at(at);
        out.push(piece);
        rest = tail;
    }
    out.push(rest);
    out
}

/// The IOCs in `text`, refanged first, with their counts (see the module documentation).
pub fn find(text: &str) -> Found {
    let cut_text = text.len() > MAX_TEXT;
    let text = crate::cleantext::cut_bytes(text, MAX_TEXT);
    let text = refang(text);
    let mut found = Found {
        cut: cut_text,
        ..Found::default()
    };
    let mut index: HashMap<(Kind, String), usize> = HashMap::new();
    for line in text.lines() {
        let chars: Vec<char> = line.chars().collect();
        for piece in pieces(&chars) {
            for (kind, value) in line_values(piece) {
                match index.get(&(kind, value.clone())) {
                    Some(&at) => found.iocs[at].count += 1,
                    None if found.iocs.len() >= MAX_IOCS => found.cut = true,
                    None => {
                        index.insert((kind, value.clone()), found.iocs.len());
                        found.iocs.push(Ioc {
                            kind,
                            value,
                            count: 1,
                        });
                    }
                }
            }
        }
    }
    found
}

/// The formats of an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// One value a line.
    Plain,
    /// `type,value,count` with a header line; cells guarded against spreadsheet formulas.
    Csv,
    /// An array of `{"type", "value", "count"}` objects.
    Json,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Plain, Format::Csv, Format::Json];

    /// The file name ending.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Plain => "txt",
            Format::Csv => "csv",
            Format::Json => "json",
        }
    }

    /// The English label (a `tr()` key).
    pub fn label(self) -> &'static str {
        match self {
            Format::Plain => "Plain list",
            Format::Csv => "CSV",
            Format::Json => "JSON",
        }
    }
}

/// A CSV cell: guarded against formulas, quoted when it holds a comma, quote or line break.
fn csv_cell(cell: &str) -> String {
    let cell = crate::table::formula_guard(cell);
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.into_owned()
    }
}

/// `iocs` in `format`, each value defanged if `defanged`.
pub fn export(iocs: &[&Ioc], format: Format, defanged: bool) -> String {
    let value = |ioc: &Ioc| {
        if defanged {
            defang(ioc.kind, &ioc.value)
        } else {
            ioc.value.clone()
        }
    };
    match format {
        Format::Plain => iocs.iter().map(|ioc| value(ioc) + "\n").collect(),
        Format::Csv => {
            let mut out = String::from("type,value,count\n");
            for ioc in iocs {
                out.push_str(&format!(
                    "{},{},{}\n",
                    ioc.kind.id(),
                    csv_cell(&value(ioc)),
                    ioc.count
                ));
            }
            out
        }
        Format::Json => {
            let list: Vec<serde_json::Value> = iocs
                .iter()
                .map(|ioc| {
                    serde_json::json!({
                        "type": ioc.kind.id(),
                        "value": value(ioc),
                        "count": ioc.count,
                    })
                })
                .collect();
            let mut out = serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".into());
            out.push('\n');
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(text: &str) -> Vec<(Kind, String)> {
        find(text)
            .iocs
            .into_iter()
            .map(|ioc| (ioc.kind, ioc.value))
            .collect()
    }

    fn kinds_of(text: &str, kind: Kind) -> Vec<String> {
        find(text)
            .iocs
            .into_iter()
            .filter(|ioc| ioc.kind == kind)
            .map(|ioc| ioc.value)
            .collect()
    }

    #[test]
    fn addresses_v4_and_v6_in_their_forms() {
        let text = "from 192.0.2.10 port 22, to 198.51.100.7:443; [2001:db8::1]:8443 \
                    fe80::1%eth0 ::1 2001:DB8:0:0:8:800:200C:417A ::ffff:192.0.2.33 \
                    2001:db8:85a3::8a2e:370:7334.";
        assert_eq!(kinds_of(text, Kind::Ipv4), ["192.0.2.10", "198.51.100.7"]);
        assert_eq!(
            kinds_of(text, Kind::Ipv6),
            [
                "2001:db8::1",
                "fe80::1",
                "::1",
                "2001:db8:0:0:8:800:200c:417a",
                "::ffff:192.0.2.33",
                "2001:db8:85a3::8a2e:370:7334"
            ]
        );
        // No addresses: versions, times, MAC addresses, out-of-range parts, Rust paths.
        for none in [
            "v1.2.3.4",
            "1.2.3.4.5",
            "999.1.1.1",
            "10:20:30",
            "00:1a:2b:3c:4d:5e",
            "std::net::Ipv6Addr",
        ] {
            let found = values(none);
            assert!(
                !found
                    .iter()
                    .any(|(kind, _)| matches!(kind, Kind::Ipv4 | Kind::Ipv6)),
                "{none}: {found:?}"
            );
        }
    }

    #[test]
    fn domains_need_a_real_tld_and_are_no_file_names() {
        let text = "resolved evil.example.com and www.example.net, cdn.example.co.uk. \
                    Also mail.example.de; xn--bcher-kva.example.org";
        assert_eq!(
            kinds_of(text, Kind::Domain),
            [
                "evil.example.com",
                "www.example.net",
                "cdn.example.co.uk",
                "mail.example.de",
                "xn--bcher-kva.example.org"
            ]
        );
        for none in [
            "a.b",
            "file.txt",
            "config.json",
            "main.rs",
            "setup.py",
            "README.md",
            "install.sh",
            "e.g. this",
            "self.name",
            "/usr/lib/libfoo.so",
            "C:\\temp\\x.de",
            "-bad-.com",
            "1.2.3",
            "node.js",
            "obj.method()",
        ] {
            assert_eq!(kinds_of(none, Kind::Domain), Vec::<String>::new(), "{none}");
        }
        // Three labels with such an ending are a domain (`docs.example.rs`).
        assert_eq!(
            kinds_of("docs.example.rs", Kind::Domain),
            ["docs.example.rs"]
        );
        // Upper case is listed in lower case, and counted once.
        let found = find("EXAMPLE.COM example.com Example.Com");
        assert_eq!(found.iocs.len(), 1);
        assert_eq!(found.iocs[0].count, 3);
    }

    #[test]
    fn urls_emails_and_the_hosts_of_urls() {
        let text = "GET https://evil.example.com/a?b=1 from http://192.0.2.5:8080/x and \
                    http://[2001:db8::7]/y; mail to ops-day+soc@example.org.";
        assert_eq!(
            values(text),
            [
                (Kind::Url, "https://evil.example.com/a?b=1".to_owned()),
                (Kind::Domain, "evil.example.com".to_owned()),
                (Kind::Url, "http://192.0.2.5:8080/x".to_owned()),
                (Kind::Ipv4, "192.0.2.5".to_owned()),
                (Kind::Url, "http://[2001:db8::7]/y".to_owned()),
                (Kind::Ipv6, "2001:db8::7".to_owned()),
                (Kind::Email, "ops-day+soc@example.org".to_owned()),
            ]
        );
        for none in ["user@localhost", "@example.com", "a@b", "x@file.txt"] {
            assert_eq!(kinds_of(none, Kind::Email), Vec::<String>::new(), "{none}");
        }
    }

    #[test]
    fn hashes_by_length_and_only_whole_mixed_hex_words() {
        let md5 = "d41d8cd98f00b204e9800998ecf8427e";
        let sha1 = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
        let sha256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let sha512 = "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
                      47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e";
        let text = format!("{md5}  a\nsha1={sha1}\n{} {sha512}", sha256.to_uppercase());
        assert_eq!(
            values(&text),
            [
                (Kind::Md5, md5.to_owned()),
                (Kind::Sha1, sha1.to_owned()),
                (Kind::Sha256, sha256.to_owned()),
                (Kind::Sha512, sha512.to_owned()),
            ]
        );
        let digits = "1".repeat(32);
        let letters = "abcdefabcdefabcdefabcdefabcdefab";
        let longer = format!("{md5}0");
        let inside = format!("x{md5}");
        for none in [digits.as_str(), letters, longer.as_str(), inside.as_str()] {
            assert!(values(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn defanged_input_is_found_and_defang_refang_round_trips() {
        let text = "hxxps://evil[.]example[.]com/p and 192.0.2[.]1, ops[@]example(.)org \
                    2001[:]db8[:][:]1 bad[dot]example[dot]net HXXP[://]example[.]org";
        let found = values(text);
        assert!(found.contains(&(Kind::Url, "https://evil.example.com/p".into())));
        assert!(found.contains(&(Kind::Ipv4, "192.0.2.1".into())));
        assert!(found.contains(&(Kind::Email, "ops@example.org".into())));
        assert!(found.contains(&(Kind::Ipv6, "2001:db8::1".into())));
        assert!(found.contains(&(Kind::Domain, "bad.example.net".into())));
        assert!(found.contains(&(Kind::Url, "http://example.org".into())));
        // A scheme word inside another word stays (`fxp` in `fxpanel`).
        assert_eq!(refang("fxpanel hxxpd"), "fxpanel hxxpd");
        // A scheme word is refanged only before `://`, `[://]` or `[:]//`: the defanged forms
        // of a domain or e-mail address that start with one read back as themselves.
        assert_eq!(refang("hxxp[:]//a[.]example"), "http://a.example");
        assert_eq!(refang("fxp[.]example[.]com"), "fxp.example.com");
        assert_eq!(refang("hxxp[.]ops[@]example[.]com"), "hxxp.ops@example.com");
        for (kind, value) in [
            (Kind::Domain, "fxp.example.com"),
            (Kind::Email, "hxxp.ops@example.com"),
            (Kind::Url, "https://hxxp.example.net/fxp.txt"),
        ] {
            assert_eq!(refang(&defang(kind, value)), value);
        }
        let sample = "https://evil.example.com/a.b?c=d http://192.0.2.5/x ftp://files.example.org \
                      192.0.2.77 2001:db8::99 sub.example.net ops@example.com \
                      d41d8cd98f00b204e9800998ecf8427e";
        let found = find(sample);
        assert!(found.iocs.len() >= 9);
        for ioc in &found.iocs {
            let defanged = defang(ioc.kind, &ioc.value);
            if !ioc.kind.is_hash() {
                assert_ne!(defanged, ioc.value, "{ioc:?}");
                // Defanged, it is no link, address or domain any more.
                assert!(
                    !values(
                        &defanged
                            .replace("[.]", "_")
                            .replace("[:]", "_")
                            .replace("[@]", "_")
                    )
                    .iter()
                    .any(|(_, v)| v == &ioc.value),
                    "{defanged}"
                );
            }
            assert_eq!(refang(&defanged), ioc.value, "{ioc:?}");
            // Defanged values are found again as the same IOC.
            assert!(
                values(&defanged).contains(&(ioc.kind, ioc.value.clone())),
                "{defanged}"
            );
        }
        assert_eq!(
            defang(Kind::Url, "https://evil.example.com/x"),
            "hxxps://evil[.]example[.]com/x"
        );
        assert_eq!(
            defang(Kind::Email, "a.b@example.org"),
            "a[.]b[@]example[.]org"
        );
        assert_eq!(defang(Kind::Ipv6, "2001:db8::1"), "2001[:]db8[:][:]1");
    }

    #[test]
    fn exports_in_every_format() {
        let found =
            find("evil.example.com 192.0.2.1 evil.example.com =cmd|' /C calc'!A0.example.com");
        let all: Vec<&Ioc> = found.iocs.iter().collect();
        assert_eq!(
            export(&all[..2], Format::Plain, false),
            "evil.example.com\n192.0.2.1\n"
        );
        assert_eq!(
            export(&all[..2], Format::Plain, true),
            "evil[.]example[.]com\n192[.]0[.]2[.]1\n"
        );
        assert_eq!(
            export(&all[..2], Format::Csv, false),
            "type,value,count\ndomain,evil.example.com,2\nipv4,192.0.2.1,1\n"
        );
        let json: serde_json::Value =
            serde_json::from_str(&export(&all[..2], Format::Json, true)).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                {"type": "domain", "value": "evil[.]example[.]com", "count": 2},
                {"type": "ipv4", "value": "192[.]0[.]2[.]1", "count": 1}
            ])
        );
        // A CSV cell that a spreadsheet would run as a formula is guarded and quoted.
        let risky = Ioc {
            kind: Kind::Url,
            value: "=HYPERLINK(\"http://x\",\"a,b\")".into(),
            count: 1,
        };
        assert_eq!(
            export(&[&risky], Format::Csv, false),
            "type,value,count\nurl,\"'=HYPERLINK(\"\"http://x\"\",\"\"a,b\"\")\",1\n"
        );
        assert_eq!(export(&[], Format::Json, false), "[]\n");
    }

    #[test]
    fn scans_are_bounded() {
        let many: String = (0..(MAX_IOCS + 50))
            .map(|i| format!("10.{}.{}.{} ", i / 65536, i / 256 % 256, i % 256))
            .collect();
        let found = find(&many);
        assert_eq!(found.iocs.len(), MAX_IOCS);
        assert!(found.cut);
        // A huge line without breaks is scanned in pieces, without panics.
        let long = "a.".repeat(MAX_LINE);
        let found = find(&long);
        assert!(!found.cut);
        let url = format!("https://example.com/{}", "x".repeat(MAX_VALUE * 2));
        assert!(find(&url)
            .iocs
            .iter()
            .all(|ioc| ioc.value.chars().count() <= MAX_VALUE));
        let big = "x ".repeat(MAX_TEXT / 2 + 10);
        assert!(find(&big).cut);
        // Thousands of matches in one line (no line breaks at all) stay fast.
        let dense = "192.0.2.1 ".repeat(MAX_TEXT / 40);
        let found = find(&dense);
        assert_eq!(found.iocs.len(), 1);
        assert_eq!(found.iocs[0].count, MAX_TEXT / 40);
        // Odd input never panics.
        for odd in [
            "@",
            "@@",
            ".@.",
            "[.]",
            "hxxp",
            "::",
            "ü@ü.de",
            "a@b.c@d.de",
            "[2001:db8::1",
        ] {
            let _ = find(odd);
        }
    }

    // ---- Attack tests (security review C5) ----

    /// Runs `f` and fails when it used more than `limit` of this thread's CPU time: the work is
    /// measured, not the load of the machine the test runs on.
    fn within<R>(what: &str, limit: std::time::Duration, f: impl FnOnce() -> R) -> R {
        fn cpu() -> std::time::Duration {
            let mut now = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: `now` is a valid timespec for the call to fill in.
            let status = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
            assert_eq!(status, 0);
            std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
        }
        let start = cpu();
        let out = f();
        let took = cpu() - start;
        assert!(took < limit, "{what} took {took:?} of CPU time");
        out
    }

    #[test]
    fn hostile_terminal_output_is_searched_in_linear_time() {
        // One line of 64 K characters (the longest piece scanned) and 128 KiB of short
        // lines (a debug build needs about 2 s per MiB: 4 MiB took 7 s for every token, the
        // same for tokens that start no candidate, so the work is linear), of tokens that
        // start many candidates which fail late.
        let tokens = [
            ":",
            "::",
            "1:",
            "a:",
            "1.",
            "1.1.",
            "1.1.1.",
            "1.1.1.1.",
            "255.",
            "a.",
            "a-",
            "a.a.",
            "[.]",
            "[at]",
            "@",
            "a@",
            "a@a.",
            "a@a@",
            "http://",
            "https://a.",
            "hxxp[://]",
            "/",
            "//",
            "@a.",
            "a.com@",
            "0",
            "f",
            "ff:",
            "%",
            "_",
            "-",
            ".",
            "..",
            "[",
            "]",
            "[::",
            "::ffff:1.1.1.",
            "1.1.1.1/",
            "a.b.c.d.e.f.g.h.",
            "xn--",
            "\u{202e}",
            "ü",
            "a\u{0}",
        ];
        for token in tokens {
            let line = token.repeat(65_536 / token.chars().count());
            within(
                &format!("one long line of {token:?}"),
                std::time::Duration::from_secs(8),
                || find(&line),
            );
            // The same as many short lines, and as terminal rows.
            let many =
                format!("{}\n", token.repeat(40)).repeat((128 * 1024) / (40 * token.len() + 1));
            within(
                &format!("many lines of {token:?}"),
                std::time::Duration::from_secs(5),
                || find(&many),
            );
            let row: Vec<char> = token.repeat(4096 / token.chars().count()).chars().collect();
            within(
                &format!("one row of {token:?}"),
                std::time::Duration::from_secs(2),
                || row_marks(&row),
            );
        }
    }

    #[test]
    fn an_export_never_starts_a_cell_with_a_formula_character() {
        // E-mail addresses may start with `+`, `-` and `=` is no local-part character, but a
        // value of any kind must come out guarded in the CSV, defanged or not.
        let found = find("a=1 -1+1@example.com +cmd@example.com @x.com");
        let list: Vec<&Ioc> = found.iocs.iter().collect();
        for defanged in [false, true] {
            let csv = export(&list, Format::Csv, defanged);
            for line in csv.lines().skip(1) {
                let cell = line.split(',').nth(1).unwrap_or_default();
                let cell = cell.trim_start_matches('"');
                assert!(
                    !cell.starts_with(['=', '+', '-', '@', '\t', '\r']),
                    "{line}"
                );
            }
        }
        // Every kind with its first character as a formula would start one.
        for value in ["=1+1", "+1+1", "-1+1", "@SUM(1)", "\t=1", "\r=1"] {
            let ioc = Ioc {
                kind: Kind::Domain,
                value: value.to_owned(),
                count: 1,
            };
            let csv = export(&[&ioc], Format::Csv, false);
            assert!(csv.contains(",\"'") || csv.contains(",'"), "{csv:?}");
        }
    }

    #[test]
    fn refang_never_makes_text_longer_or_panics_on_odd_characters() {
        for text in [
            "hxxp",
            "hxxps://",
            "[at]",
            "(at)(at)",
            "[[.]]",
            "[.",
            "ü[.]ü",
            "hxxp[://]ü",
            "fxp[:]",
            "\u{202e}[.]",
            "[dot]\u{0}",
            "hXXp://x",
            "[ dot ]",
        ] {
            assert!(refang(text).len() <= text.len(), "{text:?}");
        }
        within("refang", std::time::Duration::from_secs(2), || {
            refang(&"[.]".repeat(MAX_TEXT / 3))
        });
    }
}
