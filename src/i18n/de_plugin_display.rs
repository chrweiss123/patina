// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin API 3: notices, header elements, desktop notifications). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The right
    ("Desktop notifications", "Desktop-Benachrichtigungen"),
    ("Notify", "Benachrichtigen"),
    (
        "Shown by your desktop with the plugin's name; presentation mode masks their text.",
        "Vom Desktop mit dem Namen des Plugins angezeigt; der Präsentationsmodus maskiert ihren Text.",
    ),
    // Answers that break the rules
    (
        "a click names one command or one panel",
        "ein Klick nennt einen Befehl oder eine Seitenleiste",
    ),
    ("an empty notice", "ein leerer Hinweis"),
    (
        "the level of a notice is info, warning or error",
        "die Stufe eines Hinweises ist info, warning oder error",
    ),
    ("a button without a label", "ein Knopf ohne Beschriftung"),
    (
        "a header element needs a text or a known icon",
        "ein Kopfleisten-Element braucht einen Text oder ein bekanntes Symbol",
    ),
    (
        "the level of a header element is ok, info, warning, error or neutral",
        "die Stufe eines Kopfleisten-Elements ist ok, info, warning, error oder neutral",
    ),
    (
        "a desktop notification without a title",
        "eine Desktop-Benachrichtigung ohne Titel",
    ),
    // API 4: counters
    (
        "a header element has at most 4 counters",
        "ein Kopfleisten-Element hat höchstens 4 Zähler",
    ),
    (
        "a counter has a count and a colour",
        "ein Zähler hat eine Zahl und eine Farbe",
    ),
    // API 5: more counters, the line at the foot of the settings page
    (
        "a header element has at most 8 counters",
        "ein Kopfleisten-Element hat höchstens 8 Zähler",
    ),
    (
        "the settings footer is longer than 200 characters",
        "die Fußzeile der Einstellungen ist länger als 200 Zeichen",
    ),
    (
        "an empty settings footer (null takes it away)",
        "eine leere Fußzeile der Einstellungen (null entfernt sie)",
    ),
];

#[cfg(test)]
mod tests {
    /// The messages of `plugin/display.rs` go through `tr()` as variables: each has its entry.
    #[test]
    fn every_message_of_the_answers_is_translated() {
        let source = include_str!("../plugin/display.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        for part in code.split("Err(\"").skip(1) {
            let message = &part[..part.find('"').unwrap()];
            assert!(
                super::ENTRIES.iter().any(|(key, _)| *key == message),
                "missing German text: {message}"
            );
        }
    }
}
