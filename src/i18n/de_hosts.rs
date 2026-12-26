// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host sources). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("SSH config", "SSH-Konfiguration"),
    (
        "{count} hosts were skipped because their names are not valid.",
        "{count} Hosts wurden übersprungen, weil ihre Namen ungültig sind.",
    ),
    (
        "1 host was skipped because its name is not valid.",
        "1 Host wurde übersprungen, weil sein Name ungültig ist.",
    ),
    ("History", "Verlauf"),
    ("Host lists", "Hostlisten"),
    (
        "The source failed unexpectedly.",
        "Die Quelle ist unerwartet fehlgeschlagen.",
    ),
    (
        "Could not read {file}: {error}",
        "{file} konnte nicht gelesen werden: {error}",
    ),
    (
        "Could not save {file}: {error}",
        "{file} konnte nicht gespeichert werden: {error}",
    ),
    ("the file is too large", "die Datei ist zu groß"),
    (
        "the file is not valid UTF-8",
        "die Datei ist kein gültiges UTF-8",
    ),
    ("not a regular file", "keine normale Datei"),
    (
        "The host lists file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Datei mit den Hostlisten enthielt Inhalte, die Patina nicht übernehmen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    (
        "The host lists were not saved: the file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Die Hostlisten wurden nicht gespeichert: Die Datei enthält Inhalte, die Patina nicht übernehmen kann, und {path} enthält bereits eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
    ("Invalid host name: {host}", "Ungültiger Hostname: {host}"),
    (
        "Invalid user name: {user}",
        "Ungültiger Benutzername: {user}",
    ),
    (
        "The list name must be 1 to 100 characters long.",
        "Der Listenname muss 1 bis 100 Zeichen lang sein.",
    ),
    (
        "A list can hold at most 10000 hosts.",
        "Eine Liste kann höchstens 10000 Hosts enthalten.",
    ),
    ("line {line}: {problem}", "Zeile {line}: {problem}"),
    (
        "unexpected text after the value",
        "unerwarteter Text nach dem Wert",
    ),
    (
        "expected \"=\" after the key",
        "„=“ nach dem Schlüssel erwartet",
    ),
    ("unexpected value type", "unerwarteter Werttyp"),
    ("invalid table header", "ungültige Tabellenüberschrift"),
    ("expected a key", "Schlüssel erwartet"),
    ("expected a value", "Wert erwartet"),
    (
        "expected a string in the list",
        "Zeichenkette in der Liste erwartet",
    ),
    ("expected \",\" or \"]\"", "„,“ oder „]“ erwartet"),
    ("unterminated string", "nicht abgeschlossene Zeichenkette"),
    ("invalid escape sequence", "ungültige Escape-Sequenz"),
    ("unknown version {version}", "unbekannte Version {version}"),
    (
        "Could not start tsh: {error}",
        "tsh konnte nicht gestartet werden: {error}",
    ),
    (
        "\"tsh ls\" did not answer in time.",
        "„tsh ls“ hat nicht rechtzeitig geantwortet.",
    ),
    ("\"tsh ls\" failed.", "„tsh ls“ ist fehlgeschlagen."),
    (
        "\"tsh ls\" returned invalid output.",
        "„tsh ls“ hat eine ungültige Ausgabe geliefert.",
    ),
];

#[cfg(test)]
mod tests {
    /// Literal keys of `tr("…")` calls (not `push_str("…")`), with `\"` and `\\` unescaped.
    fn keys(source: &str) -> Vec<String> {
        let mut keys = Vec::new();
        for (start, _) in source.match_indices("tr(\"") {
            if source[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
            {
                continue;
            }
            let mut key = String::new();
            let mut chars = source[start + 4..].chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => key.push(chars.next().expect("escape")),
                    c => key.push(c),
                }
            }
            keys.push(key);
        }
        keys
    }

    #[test]
    fn every_host_text_has_a_german_translation() {
        let sources = [
            include_str!("../hosts/mod.rs"),
            include_str!("../hosts/files.rs"),
            include_str!("../hosts/history.rs"),
            include_str!("../hosts/launch.rs"),
            include_str!("../hosts/lists.rs"),
            include_str!("../hosts/ssh_config.rs"),
            include_str!("../hosts/teleport.rs"),
        ];
        let found: Vec<String> = sources.iter().flat_map(|source| keys(source)).collect();
        assert!(found.len() > 20, "{found:?}");
        for key in found {
            assert!(
                super::ENTRIES.iter().any(|(english, _)| *english == key),
                "missing German text: {key}"
            );
        }
    }
}
