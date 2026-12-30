// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (case files: the card, the palette, the export, the check). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Case file…", "Fallakte …"),
    ("Case files", "Fallakten"),
    ("Case files…", "Fallakten …"),
    ("Case {id}", "Fall {id}"),
    ("New case", "Neuer Fall"),
    ("New case…", "Neuer Fall …"),
    ("Open case…", "Fall öffnen …"),
    ("Add pane to case", "Pane zum Fall hinzufügen"),
    ("Add note to case", "Notiz zum Fall hinzufügen"),
    ("Add bookmarks to case", "Lesezeichen zum Fall hinzufügen"),
    ("Check case file", "Fallakte prüfen"),
    ("Export case…", "Fall exportieren …"),
    ("Command block: add to case", "Befehlsblock: zum Fall hinzufügen"),
    ("Add to case", "Zum Fall hinzufügen"),
    ("Back to the case", "Zurück zum Fall"),
    ("Close case", "Fall schließen"),
    ("Case ID", "Fall-ID"),
    ("Title", "Titel"),
    ("Create", "Anlegen"),
    ("Note", "Notiz"),
    ("Add note", "Notiz hinzufügen"),
    ("Unchanged", "Unverändert"),
    ("Export Markdown", "Als Markdown exportieren"),
    ("Export JSON", "Als JSON exportieren"),
    ("Redact in the export:", "Im Export schwärzen:"),
    ("No case files yet.", "Noch keine Fallakten."),
    ("Opened {time}", "Angelegt {time}"),
    ("1 case", "1 Fall"),
    ("{count} cases", "{count} Fälle"),
    ("Head hash: {hash}", "Kopf-Hash: {hash}"),
    (
        "Commands, notes and bookmarks you add are kept with UTC times in a file that is only ever appended to; a hash chain shows any later change.",
        "Hinzugefügte Befehle, Notizen und Lesezeichen werden mit UTC-Zeit in einer Datei gespeichert, an die nur angehängt wird; eine Hash-Kette zeigt jede spätere Änderung.",
    ),
    ("Open or create a case first.", "Zuerst einen Fall öffnen oder anlegen."),
    ("The pane has no bookmarks.", "Das Pane hat keine Lesezeichen."),
    (
        "The case has these bookmarks already.",
        "Der Fall enthält diese Lesezeichen bereits.",
    ),
    ("1 entry added to case {id}.", "1 Eintrag zum Fall {id} hinzugefügt."),
    (
        "{count} entries added to case {id}.",
        "{count} Einträge zum Fall {id} hinzugefügt.",
    ),
    ("Not added to the case: {reason}", "Nicht zum Fall hinzugefügt: {reason}"),
    ("Case exported: {path}", "Fall exportiert: {path}"),
    (
        "Could not create the case: {reason}",
        "Der Fall konnte nicht angelegt werden: {reason}",
    ),
    (
        "Could not export the case: {reason}",
        "Der Fall konnte nicht exportiert werden: {reason}",
    ),
    (
        "Could not read the case file: {reason}",
        "Die Fallakte konnte nicht gelesen werden: {reason}",
    ),
    (
        "the case file was changed: entry {entry}, {reason}",
        "die Fallakte wurde verändert: Eintrag {entry}, {reason}",
    ),
    (
        "Case file unchanged: the chain of {entries} holds.",
        "Fallakte unverändert: Die Kette aus {entries} ist intakt.",
    ),
    (
        "Case file changed: the chain breaks at entry {entry} ({reason}).",
        "Fallakte verändert: Die Kette bricht bei Eintrag {entry} ({reason}).",
    ),
    ("The case file has no entries.", "Die Fallakte hat keine Einträge."),
    (
        "Hashes left out: redacted values could be found again from them. An export without redaction has them.",
        "Hashes weggelassen: aus ihnen ließen sich geschwärzte Werte wiederfinden. Ein Export ohne Schwärzung enthält sie.",
    ),
    ("Timeline (UTC)", "Zeitleiste (UTC)"),
    ("Exported", "Exportiert"),
    ("Head hash", "Kopf-Hash"),
    ("Time", "Zeit"),
    ("Patina", "Patina"),
    // Kinds of entries.
    ("Case opened", "Fall angelegt"),
    ("Command block", "Befehlsblock"),
    // Why the chain breaks.
    ("the file has no entries", "die Datei hat keine Einträge"),
    ("the entry cannot be read", "der Eintrag ist nicht lesbar"),
    (
        "the last line is incomplete (an interrupted write)",
        "die letzte Zeile ist unvollständig (ein abgebrochener Schreibvorgang)",
    ),
    (
        "an entry is missing, added or out of order",
        "ein Eintrag fehlt, ist hinzugekommen oder steht an falscher Stelle",
    ),
    (
        "the entry belongs to another case",
        "der Eintrag gehört zu einem anderen Fall",
    ),
    (
        "the link to the entry before does not match",
        "die Verknüpfung zum vorigen Eintrag stimmt nicht",
    ),
    ("the entry was changed", "der Eintrag wurde verändert"),
    ("the case file is too large", "die Fallakte ist zu groß"),
];

#[cfg(test)]
mod tests {
    /// Every kind label and chain problem shown through `tr()` has its German text.
    #[test]
    fn kinds_and_problems_are_translated() {
        use crate::modules::case::file::{Kind, Problem};
        for kind in Kind::ALL {
            assert!(crate::i18n::tests::has_german(kind.label()), "{kind:?}");
        }
        for problem in [
            Problem::Empty,
            Problem::Unreadable,
            Problem::Incomplete,
            Problem::Sequence,
            Problem::Case,
            Problem::Prev,
            Problem::Hash,
            Problem::TooLarge,
        ] {
            assert!(crate::i18n::tests::has_german(problem.reason()));
        }
    }
}
