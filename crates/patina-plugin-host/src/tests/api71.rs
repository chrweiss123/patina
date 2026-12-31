// SPDX-License-Identifier: GPL-3.0-or-later
//! The calls API 7.1 added, at the gate: each one needs its right, and the ones that take plugin
//! data are bounded.

use std::sync::{Arc, Mutex};

use patina_ids::{PluginId, Right};

use super::support::*;
use crate::wit::patina::plugin::types::ErrorCode;
use crate::{Gate, Gated, RightGate};

/// A gate that allows the listed rights and records every question.
#[derive(Default)]
struct Listed {
    allowed: Vec<&'static str>,
    asked: Mutex<Vec<(String, Option<String>)>>,
}

impl RightGate for Listed {
    fn check(&self, _: &PluginId, right: &Right, resource: Option<&str>) -> Gate {
        self.asked
            .lock()
            .unwrap()
            .push((right.0.clone(), resource.map(str::to_owned)));
        if self.allowed.contains(&right.0.as_str()) {
            Gate::Allow
        } else {
            Gate::Deny(format!("no {}", right.0))
        }
    }
}

fn gated(allowed: &[&'static str]) -> (Gated, Arc<Recorder>, Arc<Listed>) {
    let gate = Arc::new(Listed {
        allowed: allowed.to_vec(),
        ..Listed::default()
    });
    let api = Arc::new(Recorder::default());
    (Gated::new(pid("p"), api.clone(), gate.clone()), api, gate)
}

fn denied<T: std::fmt::Debug>(r: Result<T, crate::wit::patina::plugin::types::Error>) -> bool {
    matches!(r, Err(e) if e.code == ErrorCode::Denied)
}

#[test]
fn a_patina_command_needs_commands_patina_and_a_plugin_command_commands_run() {
    let (g, api, gate) = gated(&["commands.run"]);
    assert!(g.run_command("plugin.p.go", &[]).is_ok());
    assert!(denied(g.run_command("tab.new", &[])));
    assert_eq!(
        *gate.asked.lock().unwrap(),
        vec![
            ("commands.run".to_owned(), Some("plugin.p.go".to_owned())),
            ("commands.patina".to_owned(), Some("tab.new".to_owned()))
        ]
    );
    assert_eq!(
        api.calls().len(),
        1,
        "the refused one never reached the host"
    );
    let (g, api, _) = gated(&["commands.patina"]);
    assert!(g.run_command("tab.new", &[]).is_ok());
    assert!(denied(g.run_command("plugin.p.go", &[])));
    assert_eq!(api.calls().len(), 1);
}

#[test]
fn the_host_of_a_pane_needs_its_right() {
    let (g, api, _) = gated(&["pane.cwd"]);
    assert!(denied(g.pane_host(1)));
    assert!(api.calls().is_empty());
    let (g, api, gate) = gated(&["pane.host"]);
    assert!(g.pane_host(1).is_ok());
    assert_eq!(api.calls().len(), 1);
    assert_eq!(gate.asked.lock().unwrap()[0].0, "pane.host");
}

#[test]
fn a_view_opens_only_after_a_click_or_with_the_right_to_open() {
    // The sidebar right alone, outside of a user's action: refused.
    let (g, api, _) = gated(&["dock.sidebar"]);
    assert!(denied(g.open_view("main")));
    assert!(api.calls().is_empty());
    // After a click or a command (the host sets it around those calls): allowed.
    g.set_interactive(true);
    assert!(g.open_view("main").is_ok());
    g.set_interactive(false);
    assert!(denied(g.open_view("main")));
    // With `dock.open`, at any time; without the sidebar right never.
    let (g, _, _) = gated(&["dock.sidebar", "dock.open"]);
    assert!(g.open_view("main").is_ok());
    let (g, _, _) = gated(&["dock.open"]);
    g.set_interactive(true);
    assert!(denied(g.open_view("main")));
    // The id is bounded.
    let (g, _, _) = gated(&["dock.sidebar", "dock.open"]);
    assert!(g
        .open_view(&"x".repeat(crate::limits::MAX_KEY + 1))
        .is_err());
}

#[test]
fn time_and_language_need_no_right_and_give_no_more_than_they_say() {
    let (g, api, gate) = gated(&[]);
    let _ = g.clock();
    assert!(g.language().len() <= 8);
    assert!(gate.asked.lock().unwrap().is_empty());
    assert!(api.calls().is_empty());
}

#[test]
fn a_file_dialog_needs_its_right_and_is_bounded() {
    let (g, api, _) = gated(&[]);
    assert!(denied(g.files_open("a", "t", &[])));
    assert!(denied(g.files_save("a", "t", "x.txt", b"x")));
    assert!(denied(g.files_take("a")));
    assert!(api.calls().is_empty());
    let (g, api, gate) = gated(&["files.dialog"]);
    assert!(g.files_open("a", "t", &["txt".to_owned()]).is_ok());
    assert!(g.files_save("a", "t", "x.txt", b"x").is_ok());
    assert!(g.files_take("a").is_ok());
    assert_eq!(api.calls().len(), 3);
    assert!(gate
        .asked
        .lock()
        .unwrap()
        .iter()
        .all(|(r, _)| r == "files.dialog"));
    // Bounds: the extensions, the id, the title, the name and the data.
    for bad in [
        g.files_open("a", "t", &["tar.gz".to_owned()]),
        g.files_open("a", "t", &["".to_owned()]),
        g.files_open("a", "t", &["a".repeat(17)]),
        g.files_open(
            "a",
            "t",
            &vec!["a".to_owned(); crate::limits::MAX_FILE_EXTENSIONS + 1],
        ),
        g.files_open(&"i".repeat(crate::limits::MAX_REQUEST_ID + 1), "t", &[]),
        g.files_open("a", &"t".repeat(crate::limits::MAX_TITLE + 1), &[]),
        g.files_save("a", "t", &"n".repeat(crate::limits::MAX_FILE_NAME + 1), b""),
        g.files_save("a", "t", "x", &vec![0; crate::limits::MAX_FILE + 1]),
        // A name is not a path, and the id is not empty or a control character.
        g.files_save("a", "t", "../x", b""),
        g.files_save("a", "t", "a/b.txt", b""),
        g.files_save("a", "t", "a\\b", b""),
        g.files_save("a", "t", "..", b""),
        g.files_save("a", "t", "", b""),
        g.files_save("a", "t", "x\n", b""),
        g.files_open("", "t", &[]),
        g.files_open("a\u{7}", "t", &[]),
    ] {
        assert!(bad.is_err(), "{bad:?}");
    }
    assert!(g.files_take("").is_err());
    assert_eq!(
        api.calls().len(),
        3,
        "nothing out of bounds reached the host"
    );
}

#[test]
fn hearing_that_the_language_changed_needs_no_right_but_any_other_kind_does() {
    let (g, api, gate) = gated(&[]);
    assert!(g
        .events_subscribe(&[crate::limits::LOCALE_EVENT.to_owned()])
        .is_ok());
    assert!(gate.asked.lock().unwrap().is_empty());
    assert!(
        api.calls()
            .iter()
            .any(|c| c.starts_with("events_subscribe"))
            || api.calls().is_empty()
    );
    // Together with a kind that needs a right: all or none.
    assert!(denied(g.events_subscribe(&[
        crate::limits::LOCALE_EVENT.to_owned(),
        "block.finished".to_owned()
    ])));
}
