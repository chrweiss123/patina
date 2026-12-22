// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (profiles). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Names
    ("Default", "Standard"),
    ("New profile", "Neues Profil"),
    ("copy", "Kopie"),
    ("The name must not be empty.", "Der Name darf nicht leer sein."),
    ("This name is used by the built-in profile.", "Dieser Name gehört zum eingebauten Profil."),
    ("Another profile already has this name.", "Ein anderes Profil hat schon diesen Namen."),
    // Arguments
    ("A quotation mark is not closed.", "Ein Anführungszeichen ist nicht geschlossen."),
    ("The text must not end with a backslash.", "Der Text darf nicht mit einem Backslash enden."),
    ("At most {count} arguments.", "Höchstens {count} Argumente."),
    (
        "An argument is too long or contains a control character.",
        "Ein Argument ist zu lang oder enthält ein Steuerzeichen.",
    ),
    // Environment
    ("must look like NAME=value", "muss die Form NAME=Wert haben"),
    (
        "the name may only use letters, digits and _ and must not start with a digit",
        "der Name darf nur Buchstaben, Ziffern und _ enthalten und nicht mit einer Ziffer beginnen",
    ),
    ("this variable is not allowed", "diese Variable ist nicht erlaubt"),
    ("the value is too long (at most 1024 characters)", "der Wert ist zu lang (höchstens 1024 Zeichen)"),
    ("the value contains a control character", "der Wert enthält ein Steuerzeichen"),
    // Notices when a pane starts
    (
        "Profile “{name}”: the shell was not found or cannot be run; your usual shell was started instead.",
        "Profil „{name}“: Die Shell wurde nicht gefunden oder lässt sich nicht starten; stattdessen wurde deine übliche Shell gestartet.",
    ),
    (
        "Profile “{name}”: the arguments were ignored because no shell is available.",
        "Profil „{name}“: Die Argumente wurden ignoriert, weil keine Shell verfügbar ist.",
    ),
    (
        "Profile “{name}”: the start directory does not exist; the usual directory was used instead.",
        "Profil „{name}“: Das Startverzeichnis gibt es nicht; stattdessen wurde das übliche Verzeichnis benutzt.",
    ),
    (
        "Profile “{name}”: the variable {key} was left out.",
        "Profil „{name}“: Die Variable {key} wurde weggelassen.",
    ),
    // Notices about the config file
    ("Unknown section [[{name}]] ignored.", "Unbekannter Abschnitt [[{name}]] ignoriert."),
    (
        "There are more than {count} profiles; the rest is ignored.",
        "Es gibt mehr als {count} Profile; der Rest wird ignoriert.",
    ),
    (
        "Profile “{name}”: setting '{key}' has an invalid value and was ignored.",
        "Profil „{name}“: Die Einstellung „{key}“ hat einen ungültigen Wert und wurde ignoriert.",
    ),
    (
        "Profile {number} has no valid name and was ignored.",
        "Profil {number} hat keinen gültigen Namen und wurde ignoriert.",
    ),
    (
        "Profile “{name}”: this name is used by the built-in profile; the entry was ignored.",
        "Profil „{name}“: Dieser Name gehört zum eingebauten Profil; der Eintrag wurde ignoriert.",
    ),
    (
        "Profile “{name}” appears more than once; the later one is ignored.",
        "Profil „{name}“ kommt mehrfach vor; das spätere wird ignoriert.",
    ),
    (
        "Profile “{name}”: more than {count} variables; the rest is ignored.",
        "Profil „{name}“: mehr als {count} Variablen; der Rest wird ignoriert.",
    ),
    (
        "Profile “{name}”: the variable {key} is not allowed and was left out.",
        "Profil „{name}“: Die Variable {key} ist nicht erlaubt und wurde weggelassen.",
    ),
    (
        "Profile “{name}”: the value of {key} is not usable and was left out.",
        "Profil „{name}“: Der Wert von {key} ist nicht brauchbar und wurde weggelassen.",
    ),
    (
        "Profile “{name}”: an environment entry is not valid (NAME=value) and was left out.",
        "Profil „{name}“: Ein Umgebungseintrag ist ungültig (NAME=Wert) und wurde weggelassen.",
    ),
    (
        "The default profile “{name}” does not exist; the built-in profile is used.",
        "Das Standardprofil „{name}“ gibt es nicht; es gilt das eingebaute Profil.",
    ),
    // Palette and menu
    ("New tab: {name}", "Neuer Tab: {name}"),
    ("default profile", "Standardprofil"),
    // Settings page
    ("Profiles", "Profile"),
    ("Your usual shell", "Deine übliche Shell"),
    ("Delete this profile?", "Dieses Profil löschen?"),
    ("Duplicate", "Duplizieren"),
    ("default", "Standard"),
    (
        "New tabs use the default profile; the arrow next to + opens a tab with another one. Profiles are stored in the config file.",
        "Neue Tabs nutzen das Standardprofil; der Pfeil neben + öffnet einen Tab mit einem anderen. Profile stehen in der Konfigdatei.",
    ),
    (
        "The built-in profile starts your usual shell as Patina always did. It cannot be changed or deleted.",
        "Das eingebaute Profil startet deine übliche Shell, wie Patina es immer getan hat. Es lässt sich nicht ändern oder löschen.",
    ),
    ("Use for new tabs", "Für neue Tabs verwenden"),
    ("e.g. Work", "z. B. Arbeit"),
    ("A program name or an absolute path. Empty: your usual shell.", "Ein Programmname oder ein absoluter Pfad. Leer: deine übliche Shell."),
    ("e.g. /usr/bin/zsh", "z. B. /usr/bin/zsh"),
    (
        "Not found or not executable: your usual shell is started instead.",
        "Nicht gefunden oder nicht ausführbar: stattdessen startet deine übliche Shell.",
    ),
    ("Arguments", "Argumente"),
    (
        "Separated by spaces; use quotes for spaces. Nothing is expanded. With arguments the shell starts exactly as given, without the shell integration.",
        "Durch Leerzeichen getrennt; Anführungszeichen für Leerzeichen. Nichts wird ersetzt. Mit Argumenten startet die Shell genau so, ohne Shell-Integration.",
    ),
    ("Start directory", "Startverzeichnis"),
    (
        "An absolute path or one starting with ~/. Empty: the directory of the current pane.",
        "Ein absoluter Pfad oder einer, der mit ~/ beginnt. Leer: das Verzeichnis des aktuellen Panes.",
    ),
    ("Use an absolute path or one starting with ~/.", "Nimm einen absoluten Pfad oder einen, der mit ~/ beginnt."),
    (
        "This directory does not exist: the usual directory is used instead.",
        "Dieses Verzeichnis gibt es nicht: stattdessen gilt das übliche Verzeichnis.",
    ),
    ("Global", "Global"),
    ("Dark", "Dunkel"),
    ("Light", "Hell"),
    ("System", "System"),
    (
        "Colors of the terminal text area of its panes. Global: the scheme from Appearance.",
        "Farben der Terminal-Textfläche seiner Panes. Global: das Schema aus „Darstellung“.",
    ),
    ("Environment variables", "Umgebungsvariablen"),
    (
        "One NAME=value per line. Do not put secrets here — they are stored in plain text in the config file.",
        "Eine Zeile NAME=Wert je Variable. Trage hier keine Geheimnisse ein — sie stehen im Klartext in der Konfigdatei.",
    ),
    ("Line {line}: {problem}.", "Zeile {line}: {problem}."),
    ("…and more.", "…und mehr."),
    ("The variables are applied once every line is valid.", "Die Variablen gelten, sobald jede Zeile gültig ist."),
    ("Profile “{name}”", "Profil „{name}“"),
    (
        "Name and color scheme apply to open panes at once; shell, arguments, start directory and variables to new panes.",
        "Name und Farbschema gelten sofort auch für offene Panes; Shell, Argumente, Startverzeichnis und Variablen erst für neue Panes.",
    ),
];
