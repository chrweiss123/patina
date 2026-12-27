// SPDX-License-Identifier: GPL-3.0-or-later
//! What a source may tell about some of its hosts besides how to reach them (plugin API 3): a
//! one-line subtitle ("3 open alarms · last 10:42") and a severity badge with an optional short
//! label ("2 crit"). Quick connect and the host cockpit show them in the host's row.
//!
//! The extras travel beside the hosts (a map by host, [`Extras`]) instead of in [`Host`]
//! itself: a host stays what it was everywhere else (history, lists, layouts), and only the two
//! lists that show the extras look them up. The texts come from outside (a plugin), so they are
//! made one line without hidden characters and cut here, before anything shows them.

use std::collections::HashMap;

use super::Host;
use crate::i18n::tr;

/// The longest subtitle that is shown (characters; a longer one is cut with '…').
pub const MAX_SUBTITLE_CHARS: usize = 160;
/// How long a subtitle is kept: cut to [`MAX_SUBTITLE_CHARS`] only where it is shown, after the
/// masking of presentation mode (a name cut in two would no longer be found).
pub const KEPT_SUBTITLE_CHARS: usize = 4 * MAX_SUBTITLE_CHARS;
/// The longest badge label that is shown (characters; a longer one is cut with '…').
pub const MAX_BADGE_CHARS: usize = 24;

/// How urgent a host's state is, as its source sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// No badge.
    #[default]
    None,
    Info,
    Warning,
    Critical,
}

impl Severity {
    /// The severity of its id (`none`, `info`, `warning`, `critical`; exact).
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "none" => Some(Severity::None),
            "info" => Some(Severity::Info),
            "warning" => Some(Severity::Warning),
            "critical" => Some(Severity::Critical),
            _ => None,
        }
    }

    /// The word a badge without a label shows, in the current language.
    fn word(self) -> Option<&'static str> {
        match self {
            Severity::None => None,
            Severity::Info => Some(tr("info")),
            Severity::Warning => Some(tr("warning")),
            Severity::Critical => Some(tr("critical")),
        }
    }
}

/// The extras of one host. Never empty: [`Extra::new`] gives `None` for nothing to show.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Extra {
    /// One line, at most [`KEPT_SUBTITLE_CHARS`] characters, not empty.
    pub subtitle: Option<String>,
    pub severity: Severity,
    /// The badge's own text (one line, at most [`MAX_BADGE_CHARS`] characters, not empty);
    /// only kept with a severity.
    pub label: Option<String>,
}

/// The extras by host (the host with its source, so two sources never share one).
pub type Extras = HashMap<Host, Extra>;

impl Extra {
    /// The extras of raw texts from a source: each made one line without hidden characters and
    /// cut; an empty text counts as none, a label without a severity is dropped. `None` when
    /// nothing is left to show.
    pub fn new(subtitle: Option<&str>, severity: Severity, label: Option<&str>) -> Option<Self> {
        let clean = |text: &str, max: usize| {
            Some(crate::cleantext::one_line_max(text, max)).filter(|line| !line.is_empty())
        };
        let subtitle = subtitle.and_then(|text| clean(text, KEPT_SUBTITLE_CHARS));
        let label = label
            .filter(|_| severity != Severity::None)
            .and_then(|text| clean(text, MAX_BADGE_CHARS));
        (subtitle.is_some() || severity != Severity::None).then_some(Extra {
            subtitle,
            severity,
            label,
        })
    }

    /// The subtitle as a row shows it: masked while presenting, then cut to
    /// [`MAX_SUBTITLE_CHARS`] (a cut name is still found).
    pub fn subtitle_shown(&self) -> Option<String> {
        let subtitle = self.subtitle.as_deref()?;
        Some(crate::cleantext::ellipsize_after(
            &crate::present_view::shown(subtitle),
            MAX_SUBTITLE_CHARS,
        ))
    }

    /// The text of the badge: its label, else the severity's word; `None` without a severity.
    pub fn badge(&self) -> Option<String> {
        let word = self.severity.word()?;
        Some(self.label.clone().unwrap_or_else(|| word.to_owned()))
    }

    /// What the search of the host cockpit finds the host by besides its name: the subtitle,
    /// the badge's label and the severity's word (so "critical" finds every critical host,
    /// whatever its label says).
    pub fn search_text(&self) -> String {
        [
            self.subtitle.as_deref(),
            self.label.as_deref(),
            self.severity.word(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_one_line_without_hidden_characters_and_cut() {
        let extra = Extra::new(
            Some(" 3 open\nalarms\u{202e} · last\t10:42 "),
            Severity::Critical,
            Some("2\u{200b} crit"),
        )
        .unwrap();
        assert_eq!(
            extra.subtitle.as_deref(),
            Some("3 open alarms · last 10:42")
        );
        assert_eq!(extra.label.as_deref(), Some("2 crit"));
        assert_eq!(extra.badge().as_deref(), Some("2 crit"));
        assert_eq!(
            extra.search_text(),
            "3 open alarms · last 10:42 2 crit critical"
        );
        let long = Extra::new(Some(&"x".repeat(500)), Severity::None, None).unwrap();
        let subtitle = long.subtitle.unwrap();
        assert_eq!(subtitle.chars().count(), 500, "cut only when shown");
        let long = Extra::new(Some(&"x".repeat(900)), Severity::None, None).unwrap();
        let subtitle = long.subtitle.unwrap();
        assert_eq!(subtitle.chars().count(), KEPT_SUBTITLE_CHARS + 1);
        assert!(subtitle.ends_with('…'));
        let label = Extra::new(None, Severity::Info, Some(&"y".repeat(99))).unwrap();
        assert_eq!(label.label.unwrap().chars().count(), MAX_BADGE_CHARS + 1);
    }

    #[test]
    fn nothing_to_show_is_no_extra() {
        assert_eq!(Extra::new(None, Severity::None, None), None);
        assert_eq!(Extra::new(Some(" \u{200b}\n"), Severity::None, None), None);
        // A label needs a severity.
        assert_eq!(Extra::new(None, Severity::None, Some("2 crit")), None);
        let bare = Extra::new(None, Severity::Warning, Some("  ")).unwrap();
        assert_eq!(bare.label, None);
        assert_eq!(bare.badge().as_deref(), Some("warning"));
        assert_eq!(bare.search_text(), "warning");
        let quiet = Extra::new(Some("ok"), Severity::None, None).unwrap();
        assert_eq!(quiet.badge(), None);
        assert_eq!(quiet.search_text(), "ok");
    }

    #[test]
    fn severities_read_back_from_their_ids() {
        for (id, severity) in [
            ("none", Severity::None),
            ("info", Severity::Info),
            ("warning", Severity::Warning),
            ("critical", Severity::Critical),
        ] {
            assert_eq!(Severity::from_id(id), Some(severity));
        }
        assert_eq!(Severity::from_id("Critical"), None);
        assert_eq!(Severity::from_id("error"), None);
        assert!(Severity::Critical > Severity::Warning && Severity::Info > Severity::None);
    }
}
