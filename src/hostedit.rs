// SPDX-License-Identifier: GPL-3.0-or-later
//! Find and replace over the host names of the "Open hosts" dialog.
//!
//! Plain text, no patterns (nothing to blow up on odd input): the search text is
//! compared without regard to ASCII case and only with the host part of the valid
//! entries; users, invalid entries and comments are left alone. "Only at the end"
//! replaces a matching end only; with an empty search it appends the replacement to
//! every host (short names to full names). Every result is checked with
//! `hosts::validate_host` before it can be applied, and building a result stops as
//! soon as it is too long to be valid, so the work stays bounded.

use crate::hosts::lists::ListHost;
use crate::hosts::{self, ParsedList};

/// Longest search or replacement text, in characters (longer input is cut).
pub const MAX_FIELD_CHARS: usize = 253;
/// Changes listed in the preview; the rest is summed up.
pub const MAX_PREVIEW_ROWS: usize = 200;
/// Longest host name (DNS limit): a longer result is invalid, so building stops after it.
const MAX_HOST_BYTES: usize = 253;

/// The find and replace fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replace {
    pub find: String,
    pub with: String,
    /// "Only at the end".
    pub at_end: bool,
}

impl Replace {
    /// A search text, or "only at the end" with a text to append.
    pub fn is_active(&self) -> bool {
        !self.find.is_empty() || (self.at_end && !self.with.is_empty())
    }

    /// The new name of `host`; `None` when it stays as it is. A result longer than a host
    /// name can be is cut after 254 bytes (it is invalid then anyway).
    pub fn apply_to(&self, host: &str) -> Option<String> {
        if !self.is_active() {
            return None;
        }
        let mut out = String::new();
        if self.find.is_empty() {
            out.push_str(host);
            out.push_str(&self.with);
        } else if self.at_end {
            let start = host.len().checked_sub(self.find.len())?;
            if !matches_at(host, &self.find, start) {
                return None;
            }
            out.push_str(&host[..start]);
            out.push_str(&self.with);
        } else {
            let (mut last, mut at, mut found) = (0, 0, false);
            // Stops once the result is too long to be a host name (the rest is not needed).
            while at + self.find.len() <= host.len() && out.len() <= MAX_HOST_BYTES {
                if matches_at(host, &self.find, at) {
                    out.push_str(&host[last..at]);
                    out.push_str(&self.with);
                    at += self.find.len();
                    last = at;
                    found = true;
                } else {
                    at += 1;
                }
            }
            if !found {
                return None;
            }
            if out.len() <= MAX_HOST_BYTES {
                out.push_str(&host[last..]);
            }
        }
        cut_after_limit(&mut out);
        (out != host).then_some(out)
    }
}

/// Whether `find` is in `host` at byte `at`, ASCII case ignored (only on character
/// boundaries, so slicing there is safe for any text).
fn matches_at(host: &str, find: &str, at: usize) -> bool {
    host.is_char_boundary(at)
        && host.is_char_boundary(at + find.len())
        && host.as_bytes()[at..at + find.len()].eq_ignore_ascii_case(find.as_bytes())
}

/// Cuts a result that is longer than a host name can be to 254 bytes (on a character
/// boundary): still too long, so still invalid, but bounded.
fn cut_after_limit(out: &mut String) {
    if out.len() > MAX_HOST_BYTES + 1 {
        let mut end = MAX_HOST_BYTES + 1;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
}

/// A field as typed, cut to `MAX_FIELD_CHARS` characters.
pub fn cut_field(text: String) -> String {
    if text.chars().count() <= MAX_FIELD_CHARS {
        return text;
    }
    text.chars().take(MAX_FIELD_CHARS).collect()
}

/// One host that changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Index into `ParsedList::valid`.
    pub index: usize,
    pub before: String,
    pub after: String,
    /// Whether `after` is a valid host name.
    pub valid: bool,
}

/// What a replacement would do to the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub changes: Vec<Change>,
    /// How many of the changes would not be valid host names.
    pub invalid: usize,
}

impl Preview {
    /// Something changes and every result is a valid host name.
    pub fn can_apply(&self) -> bool {
        !self.changes.is_empty() && self.invalid == 0
    }
}

/// The changes `replace` makes to the valid entries of `list`.
pub fn preview(list: &ParsedList, replace: &Replace) -> Preview {
    let mut preview = Preview::default();
    if !replace.is_active() {
        return preview;
    }
    for (index, entry) in list.valid.iter().enumerate() {
        if let Some(after) = replace.apply_to(&entry.host) {
            let valid = hosts::validate_host(&after);
            preview.invalid += usize::from(!valid);
            preview.changes.push(Change {
                index,
                before: entry.host.clone(),
                after,
                valid,
            });
        }
    }
    preview
}

/// The list text after the replacement: every valid entry on its own line (the host
/// replaced, its own user kept), then the invalid entries, one per line. Comments and
/// duplicates are not written again.
pub fn rewritten(list: &ParsedList, replace: &Replace) -> String {
    let mut lines: Vec<String> = list
        .valid
        .iter()
        .map(|entry| {
            let host = replace
                .apply_to(&entry.host)
                .unwrap_or_else(|| entry.host.clone());
            ListHost {
                host,
                user: entry.user.clone(),
            }
            .entry()
        })
        .collect();
    lines.extend(list.invalid.iter().cloned());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace(find: &str, with: &str, at_end: bool) -> Replace {
        Replace {
            find: find.to_owned(),
            with: with.to_owned(),
            at_end,
        }
    }

    #[test]
    fn plain_replaces_every_occurrence_without_regard_to_case() {
        let r = replace("web", "app", false);
        assert_eq!(
            r.apply_to("web01.web.lan").as_deref(),
            Some("app01.app.lan")
        );
        assert_eq!(r.apply_to("WEB01").as_deref(), Some("app01"));
        assert_eq!(r.apply_to("db01"), None);
        // Non-overlapping, left to right.
        assert_eq!(
            replace("aa", "b", false).apply_to("aaaaa").as_deref(),
            Some("bba")
        );
        // The same text again is no change; another case is.
        assert_eq!(replace("web", "web", false).apply_to("web01"), None);
        assert_eq!(
            replace("web", "WEB", false).apply_to("web01").as_deref(),
            Some("WEB01")
        );
        // Removing a part.
        assert_eq!(
            replace(".example.org", "", false)
                .apply_to("db1.example.org")
                .as_deref(),
            Some("db1")
        );
    }

    #[test]
    fn only_at_the_end_and_appending() {
        let r = replace(".lan", ".example.org", true);
        assert_eq!(
            r.apply_to("web01.LAN").as_deref(),
            Some("web01.example.org")
        );
        assert_eq!(r.apply_to("lan.web01"), None, "not at the end");
        assert_eq!(r.apply_to(".lan").as_deref(), Some(".example.org"));
        assert_eq!(r.apply_to("lan"), None, "shorter than the search");
        // Empty search: appended to every host.
        let append = replace("", ".example.org", true);
        assert!(append.is_active());
        assert_eq!(
            append.apply_to("web01").as_deref(),
            Some("web01.example.org")
        );
        // Without "only at the end" an empty search does nothing.
        let inactive = replace("", ".example.org", false);
        assert!(!inactive.is_active());
        assert_eq!(inactive.apply_to("web01"), None);
        assert!(!replace("", "", true).is_active());
    }

    #[test]
    fn odd_input_stays_bounded_and_never_panics() {
        // A 253-character replacement for many matches: the result is cut, invalid, bounded.
        let long = "x".repeat(MAX_FIELD_CHARS);
        let after = replace("a", &long, false)
            .apply_to(&"a.".repeat(100))
            .unwrap();
        assert!(after.len() <= MAX_HOST_BYTES + 1, "{}", after.len());
        assert!(!hosts::validate_host(&after));
        let after = replace("", &"ä".repeat(MAX_FIELD_CHARS), true)
            .apply_to("web")
            .unwrap();
        assert!(after.len() <= MAX_HOST_BYTES + 1);
        // A search text that is not ASCII matches nothing in a host name.
        assert_eq!(replace("ä", "a", false).apply_to("web01"), None);
        assert_eq!(replace("é", "e", true).apply_to("web01"), None);
        // Not even in odd text (only valid hosts reach it, but it must not panic).
        assert_eq!(
            replace("b", "c", false).apply_to("äbä").as_deref(),
            Some("äcä")
        );
        assert_eq!(cut_field("y".repeat(300)).chars().count(), MAX_FIELD_CHARS);
        assert_eq!(cut_field("short".into()), "short");
    }

    #[test]
    fn the_preview_marks_results_that_are_no_host_name() {
        let list = hosts::parse_list("web01 root@web02 db1 -bad # comment\nweb03");
        let p = preview(&list, &replace("web", "app", false));
        let shown: Vec<(&str, &str, bool)> = p
            .changes
            .iter()
            .map(|c| (c.before.as_str(), c.after.as_str(), c.valid))
            .collect();
        assert_eq!(
            shown,
            [
                ("web01", "app01", true),
                ("web02", "app02", true),
                ("web03", "app03", true)
            ]
        );
        assert_eq!(p.changes[2].index, 3);
        assert!(p.can_apply());
        // Users are not searched.
        assert!(preview(&list, &replace("root", "x", false))
            .changes
            .is_empty());
        assert!(!preview(&list, &replace("root", "x", false)).can_apply());
        // Invalid results block: a leading dash, a double dot, a space.
        for bad in [
            replace("web", "-web", false),
            replace("0", "..", false),
            replace("db", "d b", false),
        ] {
            let p = preview(&list, &bad);
            assert!(p.invalid > 0 && !p.can_apply(), "{bad:?}");
        }
        assert_eq!(preview(&list, &Replace::default()), Preview::default());
    }

    #[test]
    fn the_rewritten_list_has_one_entry_per_line_and_keeps_invalid_entries() {
        let list = hosts::parse_list("web01, root@WEB02 # main\n-bad web01 db1\nhost:22");
        let text = rewritten(&list, &replace("web", "app", false));
        assert_eq!(text, "app01\nroot@app02\ndb1\n-bad\nhost:22");
        // New duplicates show in the counts after the replacement.
        let list = hosts::parse_list("web01.a web01.b");
        let text = rewritten(&list, &replace(".a", "", true));
        assert_eq!(text, "web01\nweb01.b");
        let text = rewritten(&hosts::parse_list(&text), &replace(".b", "", true));
        let again = hosts::parse_list(&text);
        assert_eq!((again.valid.len(), again.duplicates), (1, 1));
    }
}
