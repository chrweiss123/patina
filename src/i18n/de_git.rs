// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (Git info in the pane header, its setting, the plugin right `pane.git`).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The pill and its tooltip
    ("detached", "losgelöst"),
    ("1 changed", "1 geändert"),
    ("{count} changed", "{count} geändert"),
    ("Branch: {branch}", "Zweig: {branch}"),
    ("Detached HEAD at {commit}", "Losgelöster HEAD bei {commit}"),
    ("Detached HEAD", "Losgelöster HEAD"),
    (
        "{ahead} ahead, {behind} behind {upstream}",
        "{ahead} voraus, {behind} zurück gegenüber {upstream}",
    ),
    ("No upstream branch", "Kein Upstream-Zweig"),
    ("No changed files", "Keine geänderten Dateien"),
    ("1 changed file", "1 geänderte Datei"),
    ("{count} changed files", "{count} geänderte Dateien"),
    ("Last commit: {hash} {subject}", "Letzter Commit: {hash} {subject}"),
    ("No commits yet", "Noch keine Commits"),
    (
        "Read only: Patina never fetches, pulls or pushes.",
        "Nur lesend: Patina holt, zieht und pusht nie.",
    ),
    // The setting
    ("Git info in the pane header", "Git-Info in der Pane-Kopfzeile"),
    (
        "Shows branch, changed files, ahead/behind and the last commit of the folder a local pane is in. Patina only runs read-only git commands on this computer (never fetch, pull or push) and never looks at panes of hosts.",
        "Zeigt Zweig, geänderte Dateien, Vorsprung/Rückstand und den letzten Commit des Ordners, in dem ein lokales Pane steht. Patina führt nur lesende git-Befehle auf diesem Computer aus (nie fetch, pull oder push) und schaut nie in Panes von Hosts.",
    ),
    // The plugin right
];
