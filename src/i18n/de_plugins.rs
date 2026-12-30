// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins: rights, plugin files, signatures, the runtime). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Rights
    ("Files", "Dateien"),
    // Plugin files
    // Installed plugins and signatures
    ("not a folder", "kein Ordner"),
    ("{file} is missing", "{file} fehlt"),
    // The runtime
    // Answers of plugins
    // Action log
    ("done", "erledigt"),
    ("sent", "gesendet"),
    ("declined", "abgelehnt"),
    ("refused", "verweigert"),
    ("too often", "zu oft"),
    ("failed", "fehlgeschlagen"),
    // The app glue: palette, header hint, live host confirmation, notices.
    ("Plugin", "Plugin"),
    ("Plugin: {plugin}", "Plugin: {plugin}"),
    (
        "Plugin: {plugin} · reads the screen and sends text",
        "Plugin: {plugin} · liest den Bildschirm und sendet Text",
    ),
    (
        "Plugin “{plugin}” wants to type this text into {host}:",
        "Plugin „{plugin}“ will diesen Text in {host} eintippen:",
    ),
    (
        "Plugin “{plugin}” wants to type this text into {count} panes:",
        "Plugin „{plugin}“ will diesen Text in {count} Panes eintippen:",
    ),
    (
        "Then Enter is pressed: the text runs at once.",
        "Danach wird Enter gedrückt: Der Text läuft sofort.",
    ),
    (
        "Enter is not pressed: the text waits on the command line.",
        "Enter wird nicht gedrückt: Der Text wartet in der Befehlszeile.",
    ),
    (
        "Its line breaks can run each line as it arrives.",
        "Seine Zeilenumbrüche können jede Zeile gleich ausführen.",
    ),
    ("Send and run", "Senden und ausführen"),
    (
        "A plugin wants to type this. Send it only if you expect it.",
        "Ein Plugin will das eintippen. Sende es nur, wenn du damit rechnest.",
    ),
    ("Plugins: {problem}", "Plugins: {problem}"),
    (
        "Plugin “{plugin}” wanted to send text while a question was open.",
        "Plugin „{plugin}“ wollte Text senden, während eine Rückfrage offen war.",
    ),
    // The switch of one plugin could not be saved: nothing changed
    // The Plugins settings page
    ("Plugins", "Plugins"),
    (
        "Plugins run in a sandbox and can only do what you allow.",
        "Plugins laufen in einer Sandbox und dürfen nur, was du erlaubst.",
    ),
    ("Install from file", "Aus Datei installieren"),
    ("Checking…", "Wird geprüft …"),
    ("Load", "Laden"),
    ("Refused", "Abgelehnt"),
    ("I trust this plugin", "Ich vertraue diesem Plugin"),
    (
        "Replaces the installed version {version}.",
        "Ersetzt die installierte Version {version}.",
    ),
    ("Install", "Installieren"),
    ("Running", "Läuft"),
    ("Failed", "Fehlgeschlagen"),
    ("Installed plugins", "Installierte Plugins"),
    ("Not signed.", "Nicht signiert."),
    ("Folder: {path}", "Ordner: {path}"),
    ("Remove", "Entfernen"),
    ("Nothing yet.", "Noch nichts."),
];
