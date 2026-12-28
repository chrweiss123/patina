// SPDX-License-Identifier: GPL-3.0-or-later
//! The release notes: `CHANGELOG.md` is built into the program and parsed here.
//!
//! Pure functions only (no files, no widgets). The parser is tolerant: whatever the
//! text looks like, it returns the releases it can make sense of and never panics.
//!
//! Recognised (Keep a Changelog):
//! * `## [0.6.0] - 2026-12-22` starts a release (brackets and date are optional;
//!   a heading whose version is not `X.Y.Z`, such as `## [Unreleased]`, is skipped
//!   together with everything below it);
//! * `### Added` starts a section of that release;
//! * `- item` (or `* item`) is an entry; indented lines below it continue it;
//! * everything else (titles, paragraphs, link references) is ignored.

/// The file as it was when the program was built.
pub const EMBEDDED: &str = include_str!("../CHANGELOG.md");

/// Input beyond this many bytes is ignored.
const MAX_INPUT_BYTES: usize = 1 << 20;
const MAX_RELEASES: usize = 200;
const MAX_SECTIONS: usize = 12;
const MAX_ITEMS: usize = 200;
const MAX_ITEM_CHARS: usize = 1000;
const MAX_KIND_CHARS: usize = 40;
const MAX_VERSION_CHARS: usize = 32;

/// One block of entries below a `###` heading ("Added", "Fixed", ...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The heading as written; empty for entries without a heading.
    pub kind: String,
    pub items: Vec<String>,
}

/// One version of the changelog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// As written (`2026-12-22`), if the heading has one.
    pub date: Option<String>,
    pub sections: Vec<Section>,
}

impl Release {
    pub fn item_count(&self) -> usize {
        self.sections
            .iter()
            .map(|section| section.items.len())
            .sum()
    }
}

/// The numeric part of a version: `0.6.0`, `v0.6.0`, `0.6.0-rc1` and `0.6.0+build`
/// all give `(0, 6, 0)`. `None` if it is not `X.Y.Z`.
pub fn core_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim();
    let text = text.strip_prefix('v').unwrap_or(text);
    let end = text.find(['-', '+']).unwrap_or(text.len());
    crate::updater::parse_version(&text[..end])
}

/// A version's place in the order of releases, see [`version_order`].
type Order = ((u64, u64, u64), crate::updater::Stage);

/// Where a version sorts: its [`core_version`], then a pre-release `X.Y.Z-alpha.N`,
/// `X.Y.Z-beta.N` or `X.Y.Z-rc.N` below its release `X.Y.Z`, alpha < beta < rc, each by its
/// number (the changelog has a section per pre-release). Any other suffix (`0.6.0-rc1`,
/// `0.6.0-dev`, `0.6.0+git`) counts as its release.
fn version_order(text: &str) -> Option<Order> {
    let text = text.trim();
    let text = text.strip_prefix('v').unwrap_or(text);
    crate::updater::parse_installed(text)
        .or_else(|| core_version(text).map(|core| (core, crate::updater::Stage::Release)))
}

/// Text made harmless: control characters and those that reorder or hide text removed,
/// white space collapsed, at most `max` characters.
fn clean(raw: &str, max: usize) -> String {
    let joined = crate::cleantext::one_line(raw);
    if joined.chars().count() <= max {
        return joined;
    }
    let mut shortened: String = joined.chars().take(max.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

/// `2026-12-22`-like text (digits and dashes, at most ten characters).
fn looks_like_date(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 10
        && word.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        && word.bytes().any(|b| b.is_ascii_digit())
}

/// `[0.6.0] - 2026-12-22`, `0.6.0 - 2026-12-22`, `[0.6.0]`, ... → version and date.
fn parse_release_heading(rest: &str) -> Option<(String, Option<String>)> {
    let rest = rest.trim();
    let (version, after) = match rest.strip_prefix('[') {
        Some(inner) => {
            let end = inner.find(']')?;
            (&inner[..end], &inner[end + 1..])
        }
        None => match rest.find(char::is_whitespace) {
            Some(end) => (&rest[..end], &rest[end..]),
            None => (rest, ""),
        },
    };
    core_version(version)?;
    let date = after
        .split_whitespace()
        .map(|word| word.trim_matches(['-', '–', '—']))
        .find(|word| looks_like_date(word))
        .map(str::to_owned);
    Some((clean(version, MAX_VERSION_CHARS), date))
}

/// The text of a bullet line, if it is one.
fn bullet(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| (trimmed == "-" || trimmed == "*").then_some(""))
}

/// Parses the changelog text. Never panics; unreadable parts are left out.
pub fn parse(text: &str) -> Vec<Release> {
    let text = crate::cleantext::cut_bytes(text, MAX_INPUT_BYTES);

    let mut releases: Vec<Release> = Vec::new();
    // Whether lines belong to the last release (false below a skipped heading).
    let mut inside = false;
    // The entry being read (its text so far), and whether it may continue.
    let mut item: Option<String> = None;

    fn flush(item: &mut Option<String>, releases: &mut [Release]) {
        let Some(raw) = item.take() else { return };
        let Some(release) = releases.last_mut() else {
            return;
        };
        let text = clean(&raw, MAX_ITEM_CHARS);
        if text.is_empty() {
            return;
        }
        if release.sections.is_empty() {
            release.sections.push(Section {
                kind: String::new(),
                items: Vec::new(),
            });
        }
        if let Some(section) = release.sections.last_mut() {
            if section.items.len() < MAX_ITEMS {
                section.items.push(text);
            }
        }
    }

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("## ") {
            flush(&mut item, &mut releases);
            match parse_release_heading(rest) {
                Some((version, date)) if releases.len() < MAX_RELEASES => {
                    releases.push(Release {
                        version,
                        date,
                        sections: Vec::new(),
                    });
                    inside = true;
                }
                _ => inside = false,
            }
        } else if let Some(rest) = trimmed.strip_prefix("### ") {
            flush(&mut item, &mut releases);
            if inside {
                if let Some(release) = releases.last_mut() {
                    if release.sections.len() < MAX_SECTIONS {
                        release.sections.push(Section {
                            kind: clean(rest, MAX_KIND_CHARS),
                            items: Vec::new(),
                        });
                    } else {
                        // Too many sections: the rest of this release is dropped.
                        inside = false;
                    }
                }
            }
        } else if trimmed.starts_with('#') {
            // Another heading level (the title, "####"): ends the entry, otherwise unused.
            flush(&mut item, &mut releases);
        } else if !inside {
            continue;
        } else if let Some(first) = bullet(trimmed) {
            flush(&mut item, &mut releases);
            item = Some(first.to_owned());
        } else if trimmed.is_empty() {
            flush(&mut item, &mut releases);
        } else if line.starts_with([' ', '\t']) {
            // Indented text below an entry continues it.
            if let Some(current) = &mut item {
                current.push(' ');
                current.push_str(trimmed);
            }
        } else {
            flush(&mut item, &mut releases);
        }
    }
    flush(&mut item, &mut releases);
    releases
}

/// The releases of the built-in changelog (parsed on every call; it is small and
/// only needed when the card opens).
pub fn embedded() -> Vec<Release> {
    parse(EMBEDDED)
}

/// Releases whose version lies in (`last_seen`, `current`], newest first, without
/// releases that have no entries.
///
/// * `last_seen` is `None` (first run of the feature) or unreadable: only `current`;
/// * `last_seen` equal to or newer than `current`: nothing;
/// * unpublished versions in between simply do not appear; versions newer than
///   `current` (a changelog ahead of the binary) are never shown.
pub fn entries_since_in(
    releases: &[Release],
    last_seen: Option<&str>,
    current: &str,
) -> Vec<Release> {
    let Some(current) = version_order(current) else {
        return Vec::new();
    };
    let last_seen = last_seen.and_then(version_order);
    newest_first(releases, |version| match last_seen {
        Some(seen) => version > seen && version <= current,
        None => version == current,
    })
    .into_iter()
    .cloned()
    .collect()
}

/// The releases with entries whose version passes `keep`, newest first, one per version.
fn newest_first(releases: &[Release], keep: impl Fn(Order) -> bool) -> Vec<&Release> {
    let mut found: Vec<(Order, &Release)> = releases
        .iter()
        .filter(|release| release.item_count() > 0)
        .filter_map(|release| version_order(&release.version).map(|version| (version, release)))
        .filter(|(version, _)| keep(*version))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.dedup_by(|a, b| a.0 == b.0);
    found.into_iter().map(|(_, release)| release).collect()
}

/// [`entries_since_in`] for the built-in changelog (the program itself passes the
/// parsed list around, see `whatsnew::on_start`).
#[cfg(test)]
pub fn entries_since(last_seen: Option<&str>, current: &str) -> Vec<Release> {
    entries_since_in(&embedded(), last_seen, current)
}

/// The newest `count` releases up to and including `current`, newest first (what
/// "What's new" shows when it is opened by hand).
pub fn latest_in(releases: &[Release], current: &str, count: usize) -> Vec<Release> {
    let Some(current) = version_order(current) else {
        return Vec::new();
    };
    newest_first(releases, |version| version <= current)
        .into_iter()
        .take(count)
        .cloned()
        .collect()
}

/// [`latest_in`] for the built-in changelog.
pub fn latest(current: &str, count: usize) -> Vec<Release> {
    latest_in(&embedded(), current, count)
}

// ---------------------------------------------------------------------------
// Inline marks
// ---------------------------------------------------------------------------

/// How a run of an entry's text is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Bold,
    Code,
}

/// Splits an entry into runs: `**bold**` and `` `code` ``. A mark without its
/// partner stays as written. No nesting.
pub fn inline_runs(text: &str) -> Vec<(String, Style)> {
    let mut runs: Vec<(String, Style)> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    fn push(runs: &mut Vec<(String, Style)>, plain: &mut String) {
        if !plain.is_empty() {
            runs.push((std::mem::take(plain), Style::Plain));
        }
    }
    while let Some(first) = rest.chars().next() {
        let marked = if let Some(after) = rest.strip_prefix("**") {
            after
                .find("**")
                .filter(|end| *end > 0)
                .map(|end| (&after[..end], &after[end + 2..], Style::Bold))
        } else if let Some(after) = rest.strip_prefix('`') {
            after
                .find('`')
                .filter(|end| *end > 0)
                .map(|end| (&after[..end], &after[end + 1..], Style::Code))
        } else {
            None
        };
        match marked {
            Some((inner, after, style)) => {
                push(&mut runs, &mut plain);
                runs.push((inner.to_owned(), style));
                rest = after;
            }
            None => {
                plain.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    push(&mut runs, &mut plain);
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Changelog

Intro text.

## [Unreleased]

### Added

- not shown

## [0.6.0] - 2026-12-22

### Added

- First **bold** and `code`.
- Second entry that goes on
  over two lines.

### Fixed

* Star bullet

## [0.5.1] - 2026-12-21

This version also contains 0.5.0.

### Changed

- Old thing

## [0.4.0]

### Added

- No date here

[0.6.0]: https://example.invalid/0.6.0
";

    fn versions(releases: &[Release]) -> Vec<&str> {
        releases
            .iter()
            .map(|release| release.version.as_str())
            .collect()
    }

    #[test]
    fn a_well_formed_changelog_is_read_completely() {
        let releases = parse(SAMPLE);
        assert_eq!(
            versions(&releases),
            ["0.6.0", "0.5.1", "0.4.0"],
            "Unreleased is skipped with its entries"
        );
        let first = &releases[0];
        assert_eq!(first.date.as_deref(), Some("2026-12-22"));
        assert_eq!(
            first
                .sections
                .iter()
                .map(|section| section.kind.as_str())
                .collect::<Vec<_>>(),
            ["Added", "Fixed"]
        );
        assert_eq!(
            first.sections[0].items,
            [
                "First **bold** and `code`.",
                "Second entry that goes on over two lines."
            ]
        );
        assert_eq!(first.sections[1].items, ["Star bullet"]);
        assert_eq!(first.item_count(), 3);
        assert_eq!(
            releases[1].sections[0].items,
            ["Old thing"],
            "paragraphs are not entries"
        );
    }

    #[test]
    fn a_missing_date_is_none() {
        let releases = parse(SAMPLE);
        assert_eq!(releases[2].date, None);
        assert_eq!(parse("## 1.2.3\n### Added\n- x\n")[0].date, None);
        assert_eq!(
            parse("## 1.2.3 - 2020-01-02\n### Added\n- x\n")[0]
                .date
                .as_deref(),
            Some("2020-01-02")
        );
        assert_eq!(
            parse("## [1.2.3] – 2020-01-02\n### Added\n- x\n")[0]
                .date
                .as_deref(),
            Some("2020-01-02")
        );
        assert_eq!(parse("## [1.2.3] - soon\n### Added\n- x\n")[0].date, None);
    }

    #[test]
    fn odd_headings_are_tolerated() {
        // Entries without a section heading go into an unnamed section.
        let releases = parse("## [1.0.0]\n- loose\n");
        assert_eq!(
            releases[0].sections,
            [Section {
                kind: String::new(),
                items: vec!["loose".into()]
            }]
        );
        // Not a version: the release and what follows are skipped.
        assert!(parse("## Introduction\n### Added\n- x\n").is_empty());
        assert!(parse("## [1.0]\n### Added\n- x\n").is_empty());
        assert!(parse("## [1.0.0.0]\n### Added\n- x\n").is_empty());
        // A pre-release suffix is accepted and kept.
        assert_eq!(
            versions(&parse("## [1.0.0-rc1] - 2020-01-01\n### Added\n- x\n")),
            ["1.0.0-rc1"]
        );
        // A bracket that never closes, deep headings, empty sections.
        assert!(parse("## [1.0.0\n### Added\n- x\n").is_empty());
        let releases = parse("## 1.0.0\n#### Deep\n- x\n### Empty\n### Added\n- y\n");
        // The entry below a heading that is not a section lands in an unnamed section.
        assert_eq!(releases[0].item_count(), 2);
        assert_eq!(
            releases[0]
                .sections
                .last()
                .map(|section| section.kind.as_str()),
            Some("Added")
        );
        // `##` without text, tabs, CRLF.
        assert!(parse("##\n## \n").is_empty());
        assert_eq!(
            parse("## 1.0.0\r\n### Added\r\n- x\r\n")[0].sections[0].items,
            ["x"]
        );
    }

    #[test]
    fn empty_and_unrelated_input_gives_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n\n   \n").is_empty());
        assert!(parse("just some text\n- a bullet\n").is_empty());
        assert!(parse("# Title only").is_empty());
    }

    #[test]
    fn unicode_and_control_characters() {
        let releases = parse("## [1.0.0] - 2020-01-01\n### Hinzugefügt\n- Größe ändern – 日本語 😀\n- a\u{0007}b\u{202e}c\u{200b}d\u{061c}\n");
        let section = &releases[0].sections[0];
        assert_eq!(section.kind, "Hinzugefügt");
        assert_eq!(
            section.items,
            ["Größe ändern – 日本語 😀", "abcd"],
            "control and bidi characters are dropped"
        );
        // Multi-byte characters at the cut of an oversized input.
        let mut huge = String::from("## 1.0.0\n### Added\n- ");
        huge.push_str(&"ä".repeat(MAX_INPUT_BYTES));
        let releases = parse(&huge);
        assert_eq!(
            releases[0].sections[0].items[0].chars().count(),
            MAX_ITEM_CHARS
        );
    }

    #[test]
    fn huge_input_is_bounded() {
        let mut text = String::new();
        for release in 0..1000 {
            text.push_str(&format!("## [1.{release}.0] - 2020-01-01\n### Added\n"));
            for entry in 0..50 {
                text.push_str(&format!("- entry {entry}\n"));
            }
        }
        let releases = parse(&text);
        assert!(releases.len() <= MAX_RELEASES);
        let mut many = String::from("## 1.0.0\n### Added\n");
        many.push_str(&"- x\n".repeat(10_000));
        assert_eq!(parse(&many)[0].item_count(), MAX_ITEMS);
        let mut sections = String::from("## 1.0.0\n");
        for n in 0..100 {
            sections.push_str(&format!("### S{n}\n- x\n"));
        }
        assert_eq!(parse(&sections)[0].sections.len(), MAX_SECTIONS);
        assert!(parse(&"#".repeat(3_000_000)).is_empty());
        assert!(parse(&"\n".repeat(3_000_000)).is_empty());
    }

    #[test]
    fn random_text_never_panics() {
        // A small deterministic generator over the characters the parser looks at.
        let alphabet: Vec<&str> = vec![
            "#", "##", "### ", "## ", "[", "]", "0", "1", ".", "6", "-", "- ", "* ", " ", "  ",
            "\n", "\r\n", "\t", "Added", "Fixed", "ä", "😀", "\u{0}", "\u{202e}", "`", "**", "v",
            "+", "–",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..500 {
            let length = (next() % 120) as usize;
            let text: String = (0..length)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let releases = parse(&text);
            for release in &releases {
                assert!(core_version(&release.version).is_some(), "{text:?}");
            }
            let _ = entries_since_in(&releases, Some("0.5.0"), "1.6.0");
            let _ = latest_in(&releases, "1.6.0", 2);
            let _ = inline_runs(&text);
        }
        // Bytes that are not text at all, as the lossy conversion would hand them over.
        let bytes: Vec<u8> = (0..4000).map(|n| (n * 37 % 256) as u8).collect();
        let _ = parse(&String::from_utf8_lossy(&bytes));
    }

    #[test]
    fn versions_compare_by_number_not_by_text() {
        assert_eq!(core_version("0.6.0"), Some((0, 6, 0)));
        assert_eq!(core_version("v0.6.0"), Some((0, 6, 0)));
        assert_eq!(core_version("0.6.0-rc1"), Some((0, 6, 0)));
        assert_eq!(core_version("0.6.0+build5"), Some((0, 6, 0)));
        assert_eq!(core_version("0.10.0"), Some((0, 10, 0)));
        for bad in [
            "",
            "0.6",
            "a.b.c",
            "0.6.0.1",
            "-1.0.0",
            " ",
            "0..1",
            "Unreleased",
            "999999999999999999999.0.0",
        ] {
            assert_eq!(core_version(bad), None, "{bad}");
        }
    }

    fn sample_releases() -> Vec<Release> {
        // Written oldest first on purpose; the result must not depend on the order.
        parse("## [0.6.0] - d\n### Added\n- six\n## [0.5.1] - d\n### Added\n- five-one\n## [0.4.0] - d\n### Added\n- four\n## [0.2.1] - d\n### Added\n- two-one\n## [0.10.0] - d\n### Added\n- ten\n## [0.7.0] - d\n### Added\n")
    }

    #[test]
    fn nothing_is_new_when_the_last_seen_version_is_the_current_one() {
        let releases = sample_releases();
        assert!(entries_since_in(&releases, Some("0.6.0"), "0.6.0").is_empty());
        assert!(entries_since_in(&releases, Some("0.6.0-dev"), "0.6.0").is_empty());
        assert!(
            entries_since_in(&releases, Some("0.7.0"), "0.6.0").is_empty(),
            "a downgrade shows nothing"
        );
    }

    #[test]
    fn without_a_last_seen_version_only_the_current_notes_show() {
        let releases = sample_releases();
        assert_eq!(
            versions(&entries_since_in(&releases, None, "0.6.0")),
            ["0.6.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("garbage"), "0.6.0")),
            ["0.6.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some(""), "0.6.0")),
            ["0.6.0"]
        );
        // The current version has no notes: nothing (no stand-in from another version).
        assert!(entries_since_in(&releases, None, "0.5.5").is_empty());
    }

    #[test]
    fn everything_between_is_listed_newest_first_and_unpublished_versions_are_skipped() {
        let releases = sample_releases();
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.2.1"), "0.6.0")),
            ["0.6.0", "0.5.1", "0.4.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.5.0"), "0.6.0")),
            ["0.6.0", "0.5.1"],
            "0.5.0 was never published"
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.3.0"), "0.5.1")),
            ["0.5.1", "0.4.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.5.1"), "0.10.0")),
            ["0.10.0", "0.6.0"],
            "0.10 is newer than 0.6"
        );
        // A release without entries (0.7.0) and releases beyond the current version never show.
        assert!(entries_since_in(&releases, Some("0.6.0"), "0.9.0").is_empty());
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.1.0"), "0.4.5")),
            ["0.4.0", "0.2.1"]
        );
    }

    #[test]
    fn pre_release_strings_count_as_their_release() {
        let releases = sample_releases();
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.5.1-rc1"), "0.6.0-rc2")),
            ["0.6.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.5.0"), "0.6.0+git")),
            ["0.6.0", "0.5.1"]
        );
        assert!(entries_since_in(&releases, Some("0.5.0"), "nonsense").is_empty());
    }

    #[test]
    fn release_candidates_sort_below_their_release() {
        // Newest first, as CHANGELOG.md has them: a section per candidate until the release.
        let releases = parse("## [1.0.0] - d\n### Fixed\n- one\n## [1.0.0-rc.2] - d\n### Fixed\n- rc two\n## [1.0.0-rc.1] - d\n### Added\n- rc one\n## [0.13.0] - d\n### Added\n- thirteen\n");
        let candidates = &releases[1..];
        // From the last release to the second candidate: both candidates, newest first.
        assert_eq!(
            versions(&entries_since_in(candidates, Some("0.13.0"), "1.0.0-rc.2")),
            ["1.0.0-rc.2", "1.0.0-rc.1"]
        );
        // From one candidate to the next: only the new one.
        assert_eq!(
            versions(&entries_since_in(
                candidates,
                Some("1.0.0-rc.1"),
                "1.0.0-rc.2"
            )),
            ["1.0.0-rc.2"]
        );
        assert!(entries_since_in(candidates, Some("1.0.0-rc.2"), "1.0.0-rc.2").is_empty());
        assert!(entries_since_in(candidates, Some("1.0.0-rc.2"), "1.0.0-rc.1").is_empty());
        assert_eq!(
            versions(&entries_since_in(candidates, None, "1.0.0-rc.2")),
            ["1.0.0-rc.2"]
        );
        // From a candidate to the release: the release, never a candidate of it.
        assert_eq!(
            versions(&entries_since_in(&releases, Some("1.0.0-rc.2"), "1.0.0")),
            ["1.0.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("0.13.0"), "1.0.0")),
            ["1.0.0", "1.0.0-rc.2", "1.0.0-rc.1"]
        );
        // A candidate never shows the notes of its release (a changelog ahead of the binary).
        assert_eq!(
            versions(&latest_in(&releases, "1.0.0-rc.1", 5)),
            ["1.0.0-rc.1", "0.13.0"]
        );
        assert_eq!(
            versions(&latest_in(&releases, "1.0.0", 2)),
            ["1.0.0", "1.0.0-rc.2"]
        );
        // Other suffixes count as their release.
        assert!(entries_since_in(&releases, Some("1.0.0-rc2"), "1.0.0").is_empty());
        assert!(entries_since_in(&releases, Some("1.0.0-dev"), "1.0.0").is_empty());
    }

    #[test]
    fn alpha_and_beta_sort_below_the_candidates_and_the_release() {
        let releases = parse("## [2.0.0] - d\n### Fixed\n- two\n## [2.0.0-rc.1] - d\n### Fixed\n- rc one\n## [2.0.0-beta.1] - d\n### Fixed\n- beta one\n## [2.0.0-alpha.2] - d\n### Fixed\n- alpha two\n## [2.0.0-alpha.1] - d\n### Added\n- alpha one\n## [1.0.0] - d\n### Added\n- one\n");
        let numbers: Vec<_> = releases
            .iter()
            .map(|release| version_order(&release.version).expect("a version"))
            .collect();
        assert!(
            numbers.windows(2).all(|pair| pair[0] > pair[1]),
            "{numbers:?}"
        );
        // An alpha shows its own notes and those before it, never those of later stages.
        assert_eq!(
            versions(&latest_in(&releases, "2.0.0-alpha.1", 5)),
            ["2.0.0-alpha.1", "1.0.0"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("1.0.0"), "2.0.0-alpha.1")),
            ["2.0.0-alpha.1"]
        );
        assert_eq!(
            versions(&entries_since_in(
                &releases,
                Some("2.0.0-alpha.1"),
                "2.0.0-beta.1"
            )),
            ["2.0.0-beta.1", "2.0.0-alpha.2"]
        );
        assert_eq!(
            versions(&entries_since_in(&releases, Some("2.0.0-beta.1"), "2.0.0")),
            ["2.0.0", "2.0.0-rc.1"]
        );
    }

    #[test]
    fn the_latest_releases_for_a_manual_look() {
        let releases = sample_releases();
        assert_eq!(
            versions(&latest_in(&releases, "0.6.0", 2)),
            ["0.6.0", "0.5.1"]
        );
        assert_eq!(
            versions(&latest_in(&releases, "0.4.0", 5)),
            ["0.4.0", "0.2.1"]
        );
        assert!(latest_in(&releases, "0.1.0", 2).is_empty());
        assert!(latest_in(&releases, "x", 2).is_empty());
        assert!(latest_in(&releases, "0.6.0", 0).is_empty());
    }

    #[test]
    fn the_built_in_changelog_is_well_formed_and_covers_this_version() {
        let releases = embedded();
        assert!(!releases.is_empty());
        let current = env!("CARGO_PKG_VERSION");
        assert!(
            releases.iter().any(|release| release.version == current),
            "CHANGELOG.md has no section for version {current} (bump it together with Cargo.toml)"
        );
        // The newest section is the current version, newest first throughout.
        assert_eq!(
            releases[0].version, current,
            "the current version is the first section"
        );
        let numbers: Vec<_> = releases
            .iter()
            .map(|release| version_order(&release.version).expect("a version"))
            .collect();
        assert!(
            numbers.windows(2).all(|pair| pair[0] > pair[1]),
            "versions descend: {numbers:?}"
        );
        for release in &releases {
            assert!(
                release.item_count() > 0,
                "{} has no entries",
                release.version
            );
            assert!(release.date.is_some(), "{} has no date", release.version);
            for (index, section) in release.sections.iter().enumerate() {
                // "Highlights" (optional, first, at most 8 short entries) also opens the
                // GitHub release description (ci/release_notes.py, RELEASING.md).
                if section.kind == "Highlights" {
                    assert_eq!(index, 0, "{}: Highlights come first", release.version);
                    assert!(
                        section.items.len() <= 8,
                        "{}: at most 8 highlights",
                        release.version
                    );
                }
                assert!(
                    matches!(
                        section.kind.as_str(),
                        "Highlights"
                            | "Added"
                            | "Changed"
                            | "Deprecated"
                            | "Removed"
                            | "Fixed"
                            | "Security"
                            | "Known limitations"
                    ),
                    "{}: unknown section {:?}",
                    release.version,
                    section.kind
                );
                assert!(
                    !section.items.is_empty(),
                    "{} {}: empty section",
                    release.version,
                    section.kind
                );
            }
        }
        // All published versions are there.
        for version in ["0.2.0", "0.2.1", "0.4.0", "0.5.1", "0.6.0"] {
            assert!(
                releases.iter().any(|release| release.version == version),
                "{version}"
            );
        }
        assert_eq!(versions(&entries_since(None, current)), [current]);
        assert!(entries_since(Some(current), current).is_empty());
    }

    #[test]
    fn inline_marks_become_runs() {
        use Style::*;
        let runs = |text: &str| inline_runs(text);
        assert_eq!(runs("plain"), [("plain".to_owned(), Plain)]);
        assert_eq!(
            runs("A **bold** and `code` end"),
            [
                ("A ".into(), Plain),
                ("bold".into(), Bold),
                (" and ".into(), Plain),
                ("code".into(), Code),
                (" end".into(), Plain)
            ]
        );
        // Unpaired or empty marks stay as written.
        assert_eq!(runs("a ** b"), [("a ** b".to_owned(), Plain)]);
        assert_eq!(runs("a ` b"), [("a ` b".to_owned(), Plain)]);
        assert_eq!(runs("a **** b"), [("a **** b".to_owned(), Plain)]);
        assert_eq!(runs("``"), [("``".to_owned(), Plain)]);
        assert_eq!(runs(""), []);
        assert_eq!(
            runs("ä**ö**ü"),
            [("ä".into(), Plain), ("ö".into(), Bold), ("ü".into(), Plain)]
        );
    }
}
