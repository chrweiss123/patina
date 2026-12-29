// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin views as a pane or a tab, see `plugin_view_app.rs`). Key =
//! English text exactly as passed to `tr()`. "Read again" and "Close pane" are translated in
//! other catalogs already.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Open as pane", "Als Pane öffnen"),
    ("Open as tab", "Als Tab öffnen"),
    ("Open “{view}” as pane", "„{view}“ als Pane öffnen"),
    ("Open “{view}” as tab", "„{view}“ als Tab öffnen"),
    (
        "the answer refreshes a sidebar the manifest does not declare",
        "die Antwort liest eine Seitenleiste neu, die das Manifest nicht nennt",
    ),
];
