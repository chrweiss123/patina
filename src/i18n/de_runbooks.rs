// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (runbooks and the sidebar). Key = English text exactly as passed to
//! `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel", "Command",
//! "Pane", "Run" and "The command cannot be built from these values.".

pub const ENTRIES: &[(&str, &str)] = &[
    ("Show or hide runbooks", "Runbooks ein- oder ausblenden"),
    ("Runbooks", "Runbooks"),
    ("Close sidebar", "Seitenleiste schließen"),
    ("All runbooks", "Alle Runbooks"),
    ("Read again", "Neu einlesen"),
    (
        "↑↓ choose · Enter open · F5 read again · Esc terminal",
        "↑↓ wählen · Enter öffnen · F5 neu einlesen · Esc Terminal",
    ),
    (
        "↑↓ choose · Enter run… · Backspace list · Esc terminal",
        "↑↓ wählen · Enter ausführen … · Rücktaste Liste · Esc Terminal",
    ),
    (
        "No runbooks yet. Put Markdown files (.md) into this folder; each code block becomes a step:",
        "Noch keine Runbooks. Lege Markdown-Dateien (.md) in diesen Ordner; jeder Codeblock wird ein Schritt:",
    ),
    (
        "Only the first {count} runbooks are listed.",
        "Nur die ersten {count} Runbooks werden aufgelistet.",
    ),
    (
        "This runbook has no steps (code blocks).",
        "Dieses Runbook hat keine Schritte (Codeblöcke).",
    ),
    ("Step {number} of {total}", "Schritt {number} von {total}"),
    ("Run…", "Ausführen …"),
    ("1 variable", "1 Variable"),
    ("{count} variables", "{count} Variablen"),
    (
        "Run step {number} of {total}?",
        "Schritt {number} von {total} ausführen?",
    ),
    (
        "Each value is quoted for the shell as one word.",
        "Jeder Wert wird für die Shell als ein Wort maskiert.",
    ),
    (
        "With the broadcast it goes to 1 pane.",
        "Mit dem Broadcast geht er an 1 Pane.",
    ),
    (
        "With the broadcast it goes to {count} panes.",
        "Mit dem Broadcast geht er an {count} Panes.",
    ),
    (
        "Enter is sent after the command.",
        "Nach dem Befehl wird Enter gesendet.",
    ),
    (
        "Ctrl+Enter runs, Esc cancels.",
        "Strg+Enter führt aus, Esc bricht ab.",
    ),
    (
        "Line breaks and control characters were removed, or the value was cut.",
        "Zeilenumbrüche und Steuerzeichen wurden entfernt oder der Wert wurde gekürzt.",
    ),
    (
        "No pane in this tab can take the step.",
        "Kein Pane in diesem Tab kann den Schritt annehmen.",
    ),
    (
        "The step was not sent: its pane is gone.",
        "Der Schritt wurde nicht gesendet: Sein Pane ist nicht mehr da.",
    ),
    (
        "The runbooks folder could not be read: {error}",
        "Der Runbook-Ordner konnte nicht gelesen werden: {error}",
    ),
    (
        "The runbook could not be read: {error}",
        "Das Runbook konnte nicht gelesen werden: {error}",
    ),
    ("The runbook file is gone.", "Die Runbook-Datei ist nicht mehr da."),
    (
        "A value holds a backslash, a single quote, a backtick, $( or ${, or starts with a dash: it cannot be put in safely.",
        "Ein Wert enthält einen Backslash, ein einfaches Anführungszeichen, einen Backtick, $( oder ${ oder beginnt mit einem Bindestrich: Er kann nicht sicher eingesetzt werden.",
    ),
    (
        "A variable stands inside quotes, after a backslash, after a $ or in the text of a here-document: Patina quotes its value itself.",
        "Eine Variable steht in Anführungszeichen, nach einem Backslash, nach einem $ oder im Text eines Here-Dokuments: Patina maskiert ihren Wert selbst.",
    ),
    (
        "A line with a variable does not close its quotes; such a step cannot take values.",
        "Eine Zeile mit einer Variablen schließt ihre Anführungszeichen nicht; ein solcher Schritt kann keine Werte aufnehmen.",
    ),
    (
        "1 code block is not closed and was left out.",
        "1 Codeblock ist nicht geschlossen und wurde ausgelassen.",
    ),
    (
        "{count} code blocks are not closed and were left out.",
        "{count} Codeblöcke sind nicht geschlossen und wurden ausgelassen.",
    ),
    (
        "1 step is too long and was left out.",
        "1 Schritt ist zu lang und wurde ausgelassen.",
    ),
    (
        "{count} steps are too long and were left out.",
        "{count} Schritte sind zu lang und wurden ausgelassen.",
    ),
    (
        "1 step holds control or invisible characters and was left out.",
        "1 Schritt enthält Steuer- oder unsichtbare Zeichen und wurde ausgelassen.",
    ),
    (
        "{count} steps hold control or invisible characters and were left out.",
        "{count} Schritte enthalten Steuer- oder unsichtbare Zeichen und wurden ausgelassen.",
    ),
    (
        "1 step has too many variables and was left out.",
        "1 Schritt hat zu viele Variablen und wurde ausgelassen.",
    ),
    (
        "{count} steps have too many variables and were left out.",
        "{count} Schritte haben zu viele Variablen und wurden ausgelassen.",
    ),
    (
        "1 step past the limit was left out.",
        "1 Schritt über der Grenze wurde ausgelassen.",
    ),
    (
        "{count} steps past the limit were left out.",
        "{count} Schritte über der Grenze wurden ausgelassen.",
    ),
    (
        "1 paragraph past the limit was left out.",
        "1 Absatz über der Grenze wurde ausgelassen.",
    ),
    (
        "{count} paragraphs past the limit were left out.",
        "{count} Absätze über der Grenze wurden ausgelassen.",
    ),
];
