// SPDX-License-Identifier: MIT OR Apache-2.0
//! The texts the plugin returns at run time. What `init` registers (titles of views, commands,
//! settings) is a message id of l10n/*.ftl that Patina translates; a tree carries ready display
//! text, and a plugin is not told the language, so a setting of its own chooses it.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

impl Lang {
    pub fn from_setting(value: &str) -> Lang {
        if value == "de" {
            Lang::De
        } else {
            Lang::En
        }
    }
}

/// `(key, English, German)`.
const TEXTS: &[(&str, &str, &str)] = &[
    ("emergency", "Emergency", "Notfall"),
    ("alarm", "Alarm", "Alarm"),
    ("critical", "Critical", "Kritisch"),
    ("error", "Error", "Fehler"),
    ("warning", "Warning", "Warnung"),
    ("title", "Alarms", "Alarme"),
    (
        "search",
        "Host, message or check …",
        "Host, Meldung oder Check …",
    ),
    ("set-day", "Set: day", "Set: Tag"),
    ("set-night", "Set: night", "Set: Nacht"),
    ("set-custom", "Set: own", "Set: eigene"),
    ("filter-severity", "Severity ≥ 5", "Schwere ≥ 5"),
    ("filter-team", "Team ≠ storage", "Team ≠ storage"),
    ("filter-only", "Only", "Nur"),
    ("add-filter", "+ Filter", "+ Filter"),
    ("reset", "Reset", "Zurücksetzen"),
    ("refresh", "Refresh", "Aktualisieren"),
    ("open-board", "Open as pane", "Als Pane öffnen"),
    ("none", "No alarms match", "Keine passenden Alarme"),
    ("of", "of", "von"),
    ("refreshed", "refresh", "Stand"),
    ("col-severity", "Severity", "Schwere"),
    ("col-host", "Host", "Host"),
    ("col-check", "Check", "Check"),
    ("col-message", "Message", "Meldung"),
    ("col-team", "Team", "Team"),
    ("col-status", "Status", "Status"),
    ("col-since", "Since", "Seit"),
    ("open", "open", "offen"),
    ("assigned", "assigned", "zugewiesen"),
    ("escalated", "escalated", "eskaliert"),
    ("acked", "acknowledged", "quittiert"),
    ("ack", "Acknowledge", "Quittieren"),
    ("acked-button", "Acknowledged", "Quittiert"),
    ("team", "Team", "Team"),
    ("min", "min", "min"),
    ("hour", "h", "h"),
    ("toast-ack", "Acknowledged:", "Quittiert:"),
    (
        "toast-refresh",
        "Alarms refreshed (demo data)",
        "Alarme aktualisiert (Demodaten)",
    ),
    ("terminal", "Terminal", "Terminal"),
    (
        "follows",
        "follows the selected alarm",
        "folgt dem gewählten Alarm",
    ),
];

pub fn tr(lang: Lang, key: &str) -> &'static str {
    TEXTS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map_or("?", |(_, en, de)| if lang == Lang::De { de } else { en })
}

/// An age in minutes as `3 min` or `2 h`.
pub fn age(lang: Lang, minutes: u32) -> String {
    if minutes < 60 {
        format!("{minutes} {}", tr(lang, "min"))
    } else {
        format!("{} {}", minutes / 60, tr(lang, "hour"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_both_languages_and_unique_keys() {
        let mut seen = std::collections::BTreeSet::new();
        for (k, en, de) in TEXTS {
            assert!(!en.is_empty() && !de.is_empty(), "{k}");
            assert!(seen.insert(*k), "{k} twice");
        }
        assert_eq!(tr(Lang::De, "critical"), "Kritisch");
        assert_eq!(tr(Lang::En, "critical"), "Critical");
        assert_eq!(tr(Lang::En, "nope"), "?");
    }

    #[test]
    fn ages() {
        assert_eq!(age(Lang::En, 3), "3 min");
        assert_eq!(age(Lang::En, 125), "2 h");
    }
}
