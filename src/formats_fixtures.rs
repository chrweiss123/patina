// SPDX-License-Identifier: GPL-3.0-or-later
//! The files this version writes are pinned (testdata/formats/pinned/): a change of what Patina
//! writes for a stable file, or of an id such a file holds, fails here until it is made on
//! purpose. Earlier versions' files are not read (3.0 renames their folders, see
//! `first_start.rs`). See testdata/formats/README.md.

use std::fs;
use std::path::PathBuf;

use super::tests::save_side_file;
use super::*;
use crate::test_dir::TempDir;

fn dir() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/formats/pinned")
}

/// What this version writes for `old` (a file of `kind`).
fn written(kind: Kind, old: &str) -> String {
    match kind {
        Kind::BroadcastSelections => crate::modules::broadcast::saved::serialize(
            &crate::modules::broadcast::saved::parse(old).unwrap().0,
        ),
        Kind::Hosts => crate::hosts::lists::serialize(&crate::hosts::lists::kept(
            crate::hosts::lists::parse_file(old).unwrap(),
        )),
        _ => {
            let temp = TempDir::new();
            let path = temp.0.join(spec(kind).file);
            fs::write(&path, old).unwrap();
            save_side_file(kind, &path, old).1
        }
    }
}

/// The pinned files of the stable side files and their kinds. `config.toml` is left out: new
/// settings are added to it in minor versions (configuration.md lists every key, see
/// `config::tests::configuration_md_documents_every_key`).
const PINNED: [(Kind, &str); 6] = [
    (Kind::Hosts, "hosts.toml"),
    (Kind::Snippets, "snippets.toml"),
    (Kind::Layouts, "layouts.toml"),
    (Kind::Rules, "rules.toml"),
    (Kind::Tunnels, "tunnels.toml"),
    (Kind::BroadcastSelections, "broadcast-selections.json"),
];

/// A change of what Patina writes for a stable file shows up here. `PATINA_BLESS=1 cargo test
/// formats` rewrites the files after a deliberate change (see docs/formats.md, "How a format
/// changes"); the failure shows the new text.
#[test]
fn the_files_this_version_writes_are_pinned() {
    let bless = std::env::var_os("PATINA_BLESS").is_some_and(|value| value.to_str() == Some("1"));
    let mut changed = Vec::new();
    for (kind, name) in PINNED {
        let path = dir().join(name);
        let pinned = fs::read_to_string(&path).unwrap();
        let text = written(kind, &pinned);
        // What is written is read back to the same text.
        assert_eq!(written(kind, &text), text, "{name}");
        assert_eq!(version_of(kind, &text), Some(1), "{name}");
        assert_eq!(needs_migration(kind, &text), None, "{name}");
        if pinned != text {
            if bless {
                fs::write(&path, &text).unwrap();
            } else {
                changed.push(format!("----- testdata/formats/pinned/{name}\n{text}"));
            }
        }
    }
    assert!(
        changed.is_empty(),
        "what this version writes differs from testdata/formats/pinned/ (PATINA_BLESS=1 \
         rewrites it):\n{}",
        changed.join("\n")
    );
}

/// `<group> <id>` for every id a stable file holds: shortcut actions and context menu entries
/// (`[keys]`, `[menu] hidden`), colour schemes, the choices of the config file, meter items,
/// redaction categories, tunnel kinds, export areas, tab colours and the kinds of
/// rules.
fn ids() -> Vec<String> {
    fn add(ids: &mut Vec<String>, group: &str, list: Vec<String>) {
        ids.extend(list.into_iter().map(|id| format!("{group} {id}")));
    }
    fn names<T: Copy>(all: &[T], id: fn(T) -> &'static str) -> Vec<String> {
        all.iter().map(|value| id(*value).to_owned()).collect()
    }
    use crate::config::{
        CursorShapeSetting, GroupLayout, HistoryMode, LanguageSetting, LogLevelSetting, OnStart,
    };
    use crate::rules::{ActionKind, ConnEvent, MarkTarget, PaneKind, TriggerKind};
    let mut ids = Vec::new();
    let ids_ = &mut ids;
    add(
        ids_,
        "action",
        names(&crate::keymap::Action::ALL, crate::keymap::Action::id),
    );
    // The shortcuts of the features that moved into a module (`src/modules/`) are not typed
    // `Action`s any more; their ids are the commands the module brings.
    add(
        ids_,
        "action",
        crate::modules::BUILTINS
            .iter()
            .flat_map(|module| (module.contributes)().bindings)
            .map(|binding| binding.command.as_str().to_owned())
            .collect(),
    );
    add(
        ids_,
        "menu",
        crate::menu::ENTRIES
            .iter()
            .map(|entry| entry.id.to_owned())
            .collect(),
    );
    add(
        ids_,
        "scheme",
        crate::schemes::BUILT_IN
            .iter()
            .map(|scheme| scheme.id().to_owned())
            .collect(),
    );
    add(
        ids_,
        "language",
        names(LanguageSetting::ALL, LanguageSetting::id),
    );
    add(
        ids_,
        "log_level",
        names(LogLevelSetting::ALL, LogLevelSetting::id),
    );
    add(
        ids_,
        "cursor_shape",
        names(CursorShapeSetting::ALL, CursorShapeSetting::id),
    );
    add(
        ids_,
        "host_layout",
        names(GroupLayout::ALL, GroupLayout::id),
    );
    add(ids_, "on_start", names(OnStart::ALL, OnStart::id));
    add(
        ids_,
        "editor_history",
        names(&HistoryMode::ALL, HistoryMode::id),
    );
    add(
        ids_,
        "word_boundaries",
        names(
            &crate::extras::WordBoundaries::ALL,
            crate::extras::WordBoundaries::id,
        ),
    );
    add(
        ids_,
        "meter",
        crate::meter::Item::ALL
            .iter()
            .map(|item| item.id())
            .collect(),
    );
    add(
        ids_,
        "redact",
        names(
            &crate::modules::case::evidence::redact::Category::ALL,
            crate::modules::case::evidence::redact::Category::id,
        ),
    );
    add(
        ids_,
        "tunnel",
        names(&crate::tunnels::Kind::ALL, crate::tunnels::Kind::id),
    );
    add(
        ids_,
        "area",
        names(&crate::transfer::Area::ALL, crate::transfer::Area::id),
    );
    add(
        ids_,
        "tab_color",
        names(
            &crate::session_state::TabColor::ALL,
            crate::session_state::TabColor::id,
        ),
    );
    add(
        ids_,
        "rule_trigger",
        names(TriggerKind::ALL, TriggerKind::id),
    );
    add(ids_, "rule_action", names(ActionKind::ALL, ActionKind::id));
    add(ids_, "rule_panes", names(PaneKind::ALL, PaneKind::id));
    add(
        ids_,
        "rule_connection",
        names(ConnEvent::ALL, ConnEvent::id),
    );
    add(ids_, "rule_mark", names(MarkTarget::ALL, MarkTarget::id));
    ids.sort_unstable();
    ids
}

/// The ids of testdata/formats/pinned/ids.txt stay: a file that uses one still means the
/// same to every 3.x version. New ids may come; `PATINA_BLESS=1 cargo test formats` adds them.
#[test]
fn the_ids_of_the_stable_files_stay() {
    let current = ids();
    let mut seen = std::collections::HashSet::new();
    for id in &current {
        assert!(seen.insert(id), "{id} twice");
    }
    let path = dir().join("ids.txt");
    if std::env::var_os("PATINA_BLESS").is_some_and(|value| value.to_str() == Some("1")) {
        fs::write(&path, current.join("\n") + "\n").unwrap();
    }
    let pinned = fs::read_to_string(&path).unwrap_or_default();
    assert!(
        pinned.lines().count() > 100,
        "testdata/formats/pinned/ids.txt should hold:\n{}",
        current.join("\n")
    );
    let gone: Vec<&str> = pinned
        .lines()
        .filter(|id| !current.iter().any(|known| known == id))
        .collect();
    assert!(
        gone.is_empty(),
        "ids of the pinned files that this version no longer knows (see docs/formats.md, \
         \"How a format changes\"): {gone:?}"
    );
}
