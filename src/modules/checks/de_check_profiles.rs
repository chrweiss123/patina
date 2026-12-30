// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (check profiles of the connection checks). Key = English text exactly
//! as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Labels and details of the built-in profiles
    ("Interfaces", "Schnittstellen"),
    ("Interface errors", "Schnittstellenfehler"),
    ("Failed units", "Fehlgeschlagene Units"),
    ("Load per CPU", "Last pro CPU"),
    ("File systems", "Dateisysteme"),
    ("Last reboot", "Letzter Neustart"),
    ("Pending updates", "Ausstehende Updates"),
    ("{value} per CPU", "{value} pro CPU"),
    ("{value} days ago", "vor {value} Tagen"),
    ("{name}: {value} errors", "{name}: {value} Fehler"),
    // Results
    ("1 found: {list}", "1 gefunden: {list}"),
    ("{count} found: {list}", "{count} gefunden: {list}"),
    ("None found.", "Nichts gefunden."),
    ("1 checked: {worst}", "1 geprüft: {worst}"),
    ("{count} checked, the highest: {worst}", "{count} geprüft, der höchste Wert: {worst}"),
    ("+{count} more", "+{count} weitere"),
    ("The command did not finish in time.", "Der Befehl ist nicht rechtzeitig fertig geworden."),
    (
        "The command failed (exit code {code}).",
        "Der Befehl ist fehlgeschlagen (Exit-Code {code}).",
    ),
    ("The command gave no output.", "Der Befehl hat nichts ausgegeben."),
    ("The output was not understood.", "Die Ausgabe wurde nicht verstanden."),
    ("The output took too long to read.", "Das Lesen der Ausgabe hat zu lange gedauert."),
    ("The value was not found in the output.", "Der Wert steht nicht in der Ausgabe."),
    ("The values were not found in the output.", "Die Werte stehen nicht in der Ausgabe."),
    ("The check's pattern cannot be used.", "Das Muster der Prüfung ist nicht verwendbar."),
    (
        "(only the first part of the output was read)",
        "(nur der erste Teil der Ausgabe wurde gelesen)",
    ),
    (
        "Without an exit code this check needs an expected line (expect).",
        "Ohne Exit-Code braucht diese Prüfung eine erwartete Zeile (expect).",
    ),
    // Detection
    ("Not all probe commands were run.", "Es liefen noch nicht alle Erkennungsbefehle."),
    (
        "{vendor} {version} is not among the versions the profile “{id}” supports ({range}).",
        "{vendor} {version} gehört nicht zu den Versionen, die das Profil „{id}“ unterstützt ({range}).",
    ),
    (
        "The software version of this {vendor} device was not recognised.",
        "Die Softwareversion dieses {vendor}-Geräts wurde nicht erkannt.",
    ),
    (
        "The device did not answer the probe commands.",
        "Das Gerät hat auf die Erkennungsbefehle nicht geantwortet.",
    ),
    (
        "No check profile recognises this device.",
        "Kein Prüfprofil erkennt dieses Gerät.",
    ),
    (
        "This check profile does not exist (any more).",
        "Dieses Prüfprofil gibt es nicht (mehr).",
    ),
    // Loading profile files
    ("{file}: cannot be read: {error}", "{file}: kann nicht gelesen werden: {error}"),
    (
        "{file}: the profile is not used: {problem}",
        "{file}: das Profil wird nicht verwendet: {problem}",
    ),
    (
        "{file}: another file already has the id “{id}”; this one is not used.",
        "{file}: eine andere Datei hat schon die ID „{id}“; diese wird nicht verwendet.",
    ),
    (
        "check-profiles: the folder cannot be read: {error}",
        "check-profiles: der Ordner kann nicht gelesen werden: {error}",
    ),
    (
        "check-profiles: more than {count} files; the later ones are not read.",
        "check-profiles: mehr als {count} Dateien; die späteren werden nicht gelesen.",
    ),
    ("… and {count} more problems.", "… und {count} weitere Probleme."),
    ("This line is not understood.", "Diese Zeile wird nicht verstanden."),
    (
        "Unknown section; its keys are ignored.",
        "Unbekannter Abschnitt; seine Schlüssel werden ignoriert.",
    ),
    (
        "“{key}” appears more than once; the later one is ignored.",
        "„{key}“ kommt mehrmals vor; das spätere wird ignoriert.",
    ),
    (
        "More than {count} checks; the later ones are left out.",
        "Mehr als {count} Prüfungen; die späteren werden weggelassen.",
    ),
    ("“{key}” must be a text in quotes.", "„{key}“ muss ein Text in Anführungszeichen sein."),
    ("“{key}” is missing.", "„{key}“ fehlt."),
    (
        "line {line}: “{key}” must be a text in quotes.",
        "Zeile {line}: „{key}“ muss ein Text in Anführungszeichen sein.",
    ),
    ("line {line}: “{key}” is not a version.", "Zeile {line}: „{key}“ ist keine Version."),
    (
        "line {line}: the id must be 1 to 32 lower-case letters, digits, - or _.",
        "Zeile {line}: die ID muss aus 1 bis 32 Kleinbuchstaben, Ziffern, - oder _ bestehen.",
    ),
    (
        "line {line}: the vendor must be one line of at most 48 characters.",
        "Zeile {line}: der Hersteller muss eine Zeile mit höchstens 48 Zeichen sein.",
    ),
    (
        "line {line}: “{key}” must be a list of texts.",
        "Zeile {line}: „{key}“ muss eine Liste von Texten sein.",
    ),
    (
        "The check “{key}” appears more than once; the later one is left out.",
        "Die Prüfung „{key}“ kommt mehrmals vor; die spätere wird weggelassen.",
    ),
    ("This check cannot be used: {problem}", "Diese Prüfung ist nicht verwendbar: {problem}"),
    ("Unknown key “{key}”; it is ignored.", "Unbekannter Schlüssel „{key}“; er wird ignoriert."),
    (
        "the key must be 1 to 32 lower-case letters, digits, - or _.",
        "der Schlüssel muss aus 1 bis 32 Kleinbuchstaben, Ziffern, - oder _ bestehen.",
    ),
    (
        "the label must be one line of at most 48 characters.",
        "die Beschriftung muss eine Zeile mit höchstens 48 Zeichen sein.",
    ),
    (
        "the rule must be count, value, each or info.",
        "die Regel muss count, value, each oder info sein.",
    ),
    (
        "the pattern needs a group (?P<value>...) for this rule.",
        "das Muster braucht für diese Regel eine Gruppe (?P<value>...).",
    ),
    (
        "the rule each needs a group (?P<name>...) in the pattern or in block.",
        "die Regel each braucht eine Gruppe (?P<name>...) im Muster oder in block.",
    ),
    ("“{key}” must be a number.", "„{key}“ muss eine Zahl sein."),
    ("scale must be a number above 0.", "scale muss eine Zahl über 0 sein."),
    ("“{key}” must be true or false.", "„{key}“ muss true oder false sein."),
    (
        "detail must be one line of at most 80 characters.",
        "detail muss eine Zeile mit höchstens 80 Zeichen sein.",
    ),
    (
        "exit must be a number or a list of numbers such as \"0, 100\".",
        "exit muss eine Zahl oder eine Liste von Zahlen wie \"0, 100\" sein.",
    ),
    // Patterns
    ("The pattern is empty.", "Das Muster ist leer."),
    (
        "The pattern is longer than {count} characters.",
        "Das Muster ist länger als {count} Zeichen.",
    ),
    ("The pattern is too complex.", "Das Muster ist zu komplex."),
    ("The pattern is not valid: {error}", "Das Muster ist ungültig: {error}"),
    // Commands
    (
        "The command is longer than {count} characters.",
        "Der Befehl ist länger als {count} Zeichen.",
    ),
    ("The command must not contain “{char}”.", "Der Befehl darf kein „{char}“ enthalten."),
    (
        "The command must contain only letters, digits, spaces and - _ . / : , = +.",
        "Der Befehl darf nur Buchstaben, Ziffern, Leerzeichen und - _ . / : , = + enthalten.",
    ),
    (
        "The command has too many or too long words.",
        "Der Befehl hat zu viele oder zu lange Wörter.",
    ),
    (
        "The command must not contain the word “{word}”.",
        "Der Befehl darf das Wort „{word}“ nicht enthalten.",
    ),
    (
        "These arguments of “{verb}” are not allowed in a check.",
        "Diese Argumente von „{verb}“ sind in einer Prüfung nicht erlaubt.",
    ),
    (
        "Only read-only commands are allowed: show, display, cat of status files, systemctl --failed, df, uptime, uname, who -b, nproc, free, ip … show and the package lists that read the local cache.",
        "Nur lesende Befehle sind erlaubt: show, display, cat von Statusdateien, systemctl --failed, df, uptime, uname, who -b, nproc, free, ip … show und die Paketlisten, die nur den lokalen Cache lesen.",
    ),
];
