// SPDX-License-Identifier: GPL-3.0-or-later
//! The update log: every search for a new version, every download, signature check and install
//! writes one line with its result to `patina.log` (category `update`), whatever the log level
//! (a few lines a day; the Updates card shows them with "Show update log").
//!
//! Nothing secret goes in: the details of an error lose the user information, the query and the
//! fragment of every address in them (a redirect to a download mirror carries a signed query),
//! and tokens and passwords are replaced (the secret patterns of the evidence redaction). The
//! logger itself shows the home folder as `~` and keeps each line to one line.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use log::Level;

/// The log target: lines read `… update: …` (see `logging::format_line`).
pub const TARGET: &str = "patina::update";
/// The word the log lines of this category carry after the level.
const CATEGORY: &str = "update:";
/// The most lines "Show update log" shows (the newest).
pub const SHOWN_LINES: usize = 30;
/// Longest detail of an error kept in a line or shown (characters).
const MAX_DETAIL_CHARS: usize = 400;

/// A step of an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Asking GitHub for the latest release.
    Search,
    /// Fetching the package and its signature.
    Download,
    /// Checking the signature (and the format) of the package.
    Signature,
    /// Handing the package to the package manager or replacing the AppImage.
    Install,
}

impl Step {
    fn word(self) -> &'static str {
        match self {
            Step::Search => "search",
            Step::Download => "download",
            Step::Signature => "signature check",
            Step::Install => "install",
        }
    }
}

/// When the last search ended (seconds since the Unix epoch; 0: not yet in this run).
static LAST_SEARCH: AtomicU64 = AtomicU64::new(0);

/// When the last search of this run ended, if there was one.
pub fn last_search() -> Option<u64> {
    match LAST_SEARCH.load(Ordering::Relaxed) {
        0 => None,
        secs => Some(secs),
    }
}

/// `text` without secrets, as one line of at most [`MAX_DETAIL_CHARS`] characters: addresses
/// keep only their scheme, host, port and path; tokens and passwords become `[SECRET]`.
pub fn clean_detail(text: &str) -> String {
    let addresses = strip_address_extras(text);
    let mut redactor = crate::modules::case::evidence::redact::Redactor::new(
        crate::modules::case::evidence::redact::Options {
            categories: std::collections::BTreeSet::from([
                crate::modules::case::evidence::redact::Category::Secret,
            ]),
            ..Default::default()
        },
    );
    let redacted = redactor.text(&addresses);
    crate::cleantext::one_line_max(&redacted, MAX_DETAIL_CHARS)
}

/// Every `scheme://…` address in `text` without user information (`user:password@`), query
/// (`?…`) and fragment (`#…`).
fn strip_address_extras(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at);
        out.push_str(before);
        out.push_str("://");
        let after = &after[3..];
        // The address ends at white space or a character that cannot be part of it.
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .unwrap_or(after.len());
        let address = &after[..end];
        // The authority ends at the first `/`, `?` or `#`; its user information at the last `@`.
        let authority_end = address.find(['/', '?', '#']).unwrap_or(address.len());
        let authority = &address[..authority_end];
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        out.push_str(host);
        let tail = &address[authority_end..];
        let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
        out.push_str(&tail[..path_end]);
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// The line for a step that worked.
pub fn done_line(step: Step, what: &str) -> String {
    format!("{}: {}", step.word(), clean_detail(what))
}

/// The line for a step that failed.
pub fn failed_line(step: Step, detail: &str) -> String {
    format!("{} failed: {}", step.word(), clean_detail(detail))
}

/// Logs that `step` worked (`what`: the result in a few words).
pub fn done(step: Step, what: &str) {
    crate::logging::record(Level::Info, TARGET, &done_line(step, what));
}

/// Logs that `step` failed with `detail`.
pub fn failed(step: Step, detail: &str) {
    crate::logging::record(Level::Warn, TARGET, &failed_line(step, detail));
}

/// Logs that the download was cancelled.
pub fn cancelled() {
    crate::logging::record(Level::Info, TARGET, "download: cancelled");
}

/// Logs the result of a search (automatic or asked for) and remembers when it ended.
pub fn searched(result: &Result<Option<crate::updater::Available>, String>) {
    LAST_SEARCH.store(crate::clock::now_secs(), Ordering::Relaxed);
    match result {
        Ok(None) => done(
            Step::Search,
            &format!("up to date ({})", env!("CARGO_PKG_VERSION")),
        ),
        Ok(Some(offer)) => done(
            Step::Search,
            &format!("{} available ({})", offer.version, offer.kind.label()),
        ),
        Err(error) => failed(Step::Search, error),
    }
}

/// Is `line` of `patina.log` a line of this category?
pub fn is_update_line(line: &str) -> bool {
    line.split_whitespace().nth(2) == Some(CATEGORY)
}

/// The newest `max` lines of this category in the log files of `dir` (the current file and the
/// newest rotated one, oldest first).
pub fn entries(dir: &Path, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for name in [
        format!("{}.1", crate::logging::FILE_NAME),
        crate::logging::FILE_NAME.to_owned(),
    ] {
        let Ok(bytes) =
            crate::config::read_capped_to(&dir.join(name), crate::logging::MAX_FILE_BYTES)
        else {
            continue;
        };
        lines.extend(
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|line| is_update_line(line))
                .map(str::to_owned),
        );
    }
    let skip = lines.len().saturating_sub(max);
    lines.split_off(skip)
}

/// The lines of the update log of this user (none without a state folder, and in tests).
pub fn read() -> Vec<String> {
    crate::logging::state_dir()
        .map(|dir| entries(&dir, SHOWN_LINES))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_lose_credentials_queries_and_fragments() {
        let text = "https://user:hunter2@proxy.example.org:8080/a/b?X-Amz-Signature=abc&token=t#frag: connection refused";
        let cleaned = clean_detail(text);
        assert_eq!(
            cleaned,
            "https://proxy.example.org:8080/a/b connection refused"
        );
        // Several addresses, and one at the end.
        let cleaned = clean_detail("a http://x@h/p?q b ftp://h2#f");
        assert_eq!(cleaned, "a http://h/p b ftp://h2");
    }

    #[test]
    fn secrets_in_details_are_replaced() {
        for secret in [
            "token=ghp_0123456789abcdefghijklmnopqrstuvwxyz",
            "Authorization: Bearer abcdefghijklmnop",
            "password=hunter2",
        ] {
            let line = failed_line(Step::Download, &format!("error: {secret}"));
            assert!(!line.contains("hunter2"), "{line}");
            assert!(!line.contains("ghp_0123"), "{line}");
            assert!(!line.contains("abcdefghijklmnop"), "{line}");
            assert!(line.starts_with("download failed: error:"), "{line}");
        }
    }

    #[test]
    fn lines_name_the_step_and_stay_on_one_line() {
        assert_eq!(
            done_line(Step::Signature, "valid (Patina v9.9.9)"),
            "signature check: valid (Patina v9.9.9)"
        );
        let line = failed_line(Step::Install, "first\nsecond");
        assert_eq!(line, "install failed: first second");
        let long = failed_line(Step::Search, &"x".repeat(5000));
        assert!(long.chars().count() < 500);
    }

    #[test]
    fn only_update_lines_are_shown_newest_last() {
        let dir = crate::test_dir::TempDir::new();
        let old = "2027-01-01T08:00:00Z INFO  update: search: up to date (3.2.0)\n\
                   2027-01-01T08:00:01Z INFO  config: loaded\n";
        let new = "2027-01-01T09:00:00Z WARN  update: download failed: timed out\n\
                   2027-01-01T09:00:01Z INFO  app: started\n\
                   2027-01-01T09:00:02Z INFO  update: signature check: valid\n";
        std::fs::write(dir.0.join("patina.log.1"), old).unwrap();
        std::fs::write(dir.0.join("patina.log"), new).unwrap();
        let all = entries(&dir.0, 10);
        assert_eq!(all.len(), 3);
        assert!(all[0].contains("up to date") && all[2].contains("signature check"));
        let newest = entries(&dir.0, 2);
        assert_eq!(newest.len(), 2);
        assert!(newest[0].contains("download failed"));
        // No files: nothing.
        assert!(entries(&dir.0.join("missing"), 10).is_empty());
    }
}
