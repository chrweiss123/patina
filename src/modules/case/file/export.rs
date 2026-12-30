// SPDX-License-Identifier: GPL-3.0-or-later
//! A case as Markdown or JSON, with its chain (every entry's `prev` and `hash`, the head hash
//! and the result of the check), redacted like the evidence log: the same categories, own
//! patterns and redactor (`evidence::redact`), the same escaping of values in Markdown
//! (`evidence::export::shown_value`).
//!
//! The hashes are those of the case file as written. An export in which something was redacted
//! carries none: each hash covers a whole entry, so with the rest of the entry shown, a redacted
//! value with few candidates (an address, a host of a known inventory) could be found again by
//! hashing each candidate. An export without redaction carries them all and checks.

use std::collections::BTreeMap;

use crate::copyfmt;
use crate::i18n::{self, count_text, fill, tr};
use crate::modules::case::evidence::export::{
    redacted_line, shown_value, Format as EvidenceFormat,
};
use crate::modules::case::evidence::format::{self, Millis};
use crate::modules::case::evidence::redact::{self, Category, Redactor};

use super::{Case, Entry, Kind};

/// The format of an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Json,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Json => "json",
        }
    }
}

/// The value of `format` in a JSON export.
pub const JSON_FORMAT: &str = "patina-case-export-1";

/// An export: its text and how many places were redacted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub counts: BTreeMap<Category, usize>,
}

/// The redactor for `case`: `options` plus the hosts and users the case names.
fn redactor(case: &Case, mut options: redact::Options) -> Redactor {
    for entry in &case.entries {
        if !entry.host.is_empty() && !options.known_hosts.contains(&entry.host) {
            options.known_hosts.push(entry.host.clone());
        }
        if !entry.user.is_empty() && !options.known_users.contains(&entry.user) {
            options.known_users.push(entry.user.clone());
        }
    }
    Redactor::new(options)
}

/// A text redacted line by line (one redactor for the whole export, so a private key over
/// several lines is found).
fn redact_text(redactor: &mut Redactor, text: &str) -> String {
    text.split('\n')
        .map(|line| redactor.line(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The redacted values of an entry.
struct Shown {
    case: String,
    pane: String,
    host: String,
    user: String,
    title: String,
    text: String,
}

fn shown(redactor: &mut Redactor, entry: &Entry) -> Shown {
    Shown {
        case: redactor.line(&entry.case),
        pane: redactor.line(&entry.pane),
        host: redactor.line(&entry.host),
        user: redactor.line(&entry.user),
        title: redactor.line(&entry.title),
        text: redact_text(redactor, &entry.text),
    }
}

/// `2026-12-25 10:00:01.123 UTC`.
fn utc(ms: Millis) -> String {
    let stamp = format::stamp(ms);
    format!("{} {} UTC", &stamp[..10], &stamp[11..23])
}

/// The label of a file name for the export: the case ID, unless the redaction changes it.
pub fn file_label(case: &Case, options: redact::Options) -> String {
    let id = case.id();
    if redactor(case, options).line(id) == id {
        id.to_owned()
    } else {
        "case".to_owned()
    }
}

/// The check's result in one line.
pub fn check_text(case: &Case) -> String {
    match case.broken {
        None if case.intact() => fill(
            tr("Case file unchanged: the chain of {entries} holds."),
            &[(
                "entries",
                &count_text(case.entries.len(), "1 entry", "{count} entries"),
            )],
        ),
        None => tr("The case file has no entries.").to_owned(),
        Some(broken) => fill(
            tr("Case file changed: the chain breaks at entry {entry} ({reason})."),
            &[
                ("entry", &broken.entry.to_string()),
                ("reason", tr(broken.problem.reason())),
            ],
        ),
    }
}

/// Renders `case` as `format` at `now`, redacted with `options`.
pub fn render(case: &Case, format: Format, options: redact::Options, now: Millis) -> Rendered {
    let mut redactor = redactor(case, options);
    let entries: Vec<(&Entry, Shown)> = case
        .entries
        .iter()
        .map(|entry| (entry, shown(&mut redactor, entry)))
        .collect();
    let counts = redactor.counts().clone();
    let text = match format {
        Format::Markdown => markdown(case, &entries, &counts, now),
        Format::Json => json(case, &entries, &counts, now),
    };
    Rendered { text, counts }
}

/// Whether the redaction changed anything: the export then carries no hashes.
fn redacted(counts: &BTreeMap<Category, usize>) -> bool {
    counts.values().any(|count| *count > 0)
}

fn md(text: &str) -> String {
    shown_value(EvidenceFormat::Markdown, text.to_owned())
}

fn markdown(
    case: &Case,
    entries: &[(&Entry, Shown)],
    counts: &BTreeMap<Category, usize>,
    now: Millis,
) -> String {
    let lang = i18n::language();
    let (id, title) = entries
        .first()
        .map(|(_, shown)| (shown.case.as_str(), shown.title.as_str()))
        .unwrap_or_default();
    let mut out = format!(
        "# {}: {}\n\n",
        fill(tr("Case {id}"), &[("id", &md(id))]),
        md(title)
    );
    let fact = |label: &'static str, value: &str| format!("- {}: {value}\n", tr(label));
    let hashes = !redacted(counts);
    out += &fact("Exported", &utc(now));
    out += &fact("Patina", env!("CARGO_PKG_VERSION"));
    out += &format!("- {}\n", check_text(case));
    if hashes {
        out += &fact("Head hash", &format!("`{}`", case.head()));
    }
    out += &format!("- {}\n", redacted_line(counts, lang));
    if !hashes {
        out += &format!(
            "- {}\n",
            tr("Hashes left out: redacted values could be found again from them. An export without redaction has them.")
        );
    }
    out += &format!("\n## {}\n", tr("Timeline (UTC)"));
    for (entry, shown) in entries {
        out += &format!(
            "\n### {} · {} · {}\n\n",
            entry.seq,
            utc(entry.at),
            tr(entry.kind.label())
        );
        let mut facts = Vec::new();
        for (label, value) in [
            ("Pane", &shown.pane),
            ("Host", &shown.host),
            ("User", &shown.user),
        ] {
            if !value.is_empty() {
                facts.push(format!("{}: {}", tr(label), md(value)));
            }
        }
        if let Some(when) = entry.when {
            facts.push(format!("{}: {}", tr("Time"), utc(when)));
        }
        if let Some(code) = entry.exit {
            facts.push(format!("{}: {code}", tr("Exit code")));
        }
        if !facts.is_empty() {
            out += &format!("{}\n\n", facts.join(" · "));
        }
        match entry.kind {
            Kind::Open => {}
            Kind::Block => {
                let mut block = format!("$ {}", shown.title);
                if !shown.text.is_empty() {
                    block += &format!("\n{}", shown.text);
                }
                out += &copyfmt::markdown_block(&block, "console");
                out += "\n\n";
            }
            _ => {
                if !shown.title.is_empty() && shown.title != shown.text {
                    out += &format!("{}\n\n", md(&shown.title));
                }
                if !shown.text.is_empty() {
                    out += &copyfmt::markdown_block(&shown.text, "text");
                    out += "\n\n";
                }
            }
        }
        if hashes {
            out += &format!("prev `{}`  \nhash `{}`\n", entry.prev, entry.hash);
        }
    }
    out
}

fn json(
    case: &Case,
    entries: &[(&Entry, Shown)],
    counts: &BTreeMap<Category, usize>,
    now: Millis,
) -> String {
    let hashes = !redacted(counts);
    let list: Vec<serde_json::Value> = entries
        .iter()
        .map(|(entry, shown)| {
            let mut value = serde_json::json!({
                "seq": entry.seq,
                "at": format::stamp(entry.at),
                "kind": entry.kind.id(),
                "when": entry.when.map(format::stamp).unwrap_or_default(),
                "case": shown.case,
                "pane": shown.pane,
                "host": shown.host,
                "user": shown.user,
                "title": shown.title,
                "text": shown.text,
                "exit": entry.exit.map(|code| code.to_string()).unwrap_or_default(),
            });
            if hashes {
                value["prev"] = entry.prev.clone().into();
                value["hash"] = entry.hash.clone().into();
            }
            value
        })
        .collect();
    let redacted: BTreeMap<&str, usize> = counts
        .iter()
        .map(|(category, count)| (category.id(), *count))
        .collect();
    let value = serde_json::json!({
        "format": JSON_FORMAT,
        "chain": super::VERSION,
        "exported": format::stamp(now),
        "patina": env!("CARGO_PKG_VERSION"),
        "case": entries.first().map(|(_, shown)| shown.case.clone()).unwrap_or_default(),
        "title": entries.first().map(|(_, shown)| shown.title.clone()).unwrap_or_default(),
        "intact": case.intact(),
        "broken": case.broken.map(|broken| serde_json::json!({
            "entry": broken.entry,
            "reason": broken.problem.reason(),
        })),
        "head": if hashes { case.head() } else { "" },
        "redacted": redacted,
        "entries": list,
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sample, T0};
    use super::super::{read, Entry};
    use super::*;

    fn options(categories: &[Category]) -> redact::Options {
        redact::Options {
            categories: categories.iter().copied().collect(),
            ..redact::Options::default()
        }
    }

    #[test]
    fn an_unredacted_json_export_carries_a_chain_that_checks() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let case = read(&sample());
        let rendered = render(&case, Format::Json, options(&[]), T0 + 60_000);
        assert_eq!(rendered.counts.values().sum::<usize>(), 0);
        let value: serde_json::Value = serde_json::from_str(&rendered.text).expect("JSON");
        assert_eq!(value["format"], JSON_FORMAT);
        assert_eq!(value["case"], "INC-42");
        assert_eq!(value["intact"], true);
        assert_eq!(value["head"], case.head());
        let entries = value["entries"].as_array().expect("entries");
        assert_eq!(entries.len(), 4);
        // Each exported entry, with `v` added back, is a line of the case file: it checks.
        let lines: String = entries
            .iter()
            .map(|entry| {
                let mut entry = entry.clone();
                entry["v"] = super::super::VERSION.into();
                entry.to_string() + "\n"
            })
            .collect();
        let again = read(&lines);
        assert!(again.intact(), "{:?}", again.broken);
        assert_eq!(again.entries, case.entries);
    }

    #[test]
    fn redaction_hides_hosts_users_and_addresses_everywhere() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let mut case = read(&sample());
        let mut extra: Entry = case.entries[3].clone();
        extra.text = "ping 10.1.2.3 from admin@web1.example.org".into();
        case.entries.push(extra);
        let all = options(&Category::ALL);
        for format in [Format::Markdown, Format::Json] {
            let rendered = render(&case, format, all.clone(), T0);
            for secret in ["web1.example.org", "10.1.2.3", "admin@"] {
                assert!(!rendered.text.contains(secret), "{format:?}: {secret}");
            }
            assert!(rendered.counts.values().sum::<usize>() > 0);
        }
        assert_eq!(file_label(&case, all), "INC-42");
        let mut named = options(&[Category::Host]);
        named.known_hosts.push("INC-42".into());
        assert_eq!(file_label(&case, named), "case");
    }

    /// Each hash covers the whole entry, so with one value redacted and the rest shown, a
    /// value with few candidates (an address, a host of a known inventory) could be found
    /// again by hashing each candidate: an export that redacted something has no hashes.
    #[test]
    fn a_redacted_value_cannot_be_found_again_from_the_export() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let mut case = read(&sample());
        let mut extra = case.entries[3].clone();
        extra.seq = 5;
        extra.prev = case.head().to_owned();
        extra.text = "ping 10.1.2.3".into();
        extra.hash = extra.computed_hash();
        case.entries.push(extra);
        assert!(case.intact());
        for format in [Format::Markdown, Format::Json] {
            let rendered = render(&case, format, options(&[Category::Ip]), T0);
            assert!(!rendered.text.contains("10.1.2.3"));
            assert!(rendered.counts.values().sum::<usize>() > 0);
            for entry in &case.entries {
                assert!(!rendered.text.contains(&entry.hash), "{format:?}");
            }
            if format == Format::Markdown {
                assert!(rendered.text.contains("5 entries"));
            }
        }
        // Redaction ticked but nothing found: the export is the file's, hashes and all.
        let plain = read(&sample());
        let rendered = render(&plain, Format::Json, options(&[Category::Ip]), T0);
        assert_eq!(rendered.counts.values().sum::<usize>(), 0);
        assert!(rendered.text.contains(plain.head()));
    }

    #[test]
    fn the_markdown_export_lists_the_timeline_with_the_chain() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let case = read(&sample());
        let text = render(&case, Format::Markdown, options(&[]), T0).text;
        assert!(
            text.starts_with("# Case INC-42: Disk full on web1\n"),
            "{text}"
        );
        assert!(text.contains("Case file unchanged: the chain of 4 entries holds."));
        assert!(text.contains("### 3 · 2026-12-25 10:00:02.000 UTC · Command block"));
        assert!(text.contains("```console\n$ df -h\n/dev/sda1 100%"));
        assert!(text.contains("Exit code: 1"));
        for entry in &case.entries {
            assert!(text.contains(&format!("hash `{}`", entry.hash)));
        }
        // A broken case says where.
        let mut broken = sample();
        broken = broken.replacen("df -h", "rm -rf", 1);
        let text = render(&read(&broken), Format::Markdown, options(&[]), T0).text;
        assert!(text.contains("the chain breaks at entry 3"), "{text}");
    }
}
