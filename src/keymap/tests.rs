// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use iced::keyboard::key::Named;
use patina_when::{Context, Value, When};

fn chord(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|err| panic!("{text}: {err}"))
}

fn character(text: &str) -> Key {
    Key::Character(text.into())
}

fn pressed(keymap: &Keymap, key: Key, modifiers: Modifiers) -> Option<Action> {
    keymap.action_for_chord(&key, modifiers, None)
}

const CS: Modifiers = Modifiers::CTRL.union(Modifiers::SHIFT);

/// The shortcuts of Patina 2.x that core keeps: the 2.x action id, the 3.0 command id and the default chord
/// (the chords did not change with the ids).
const TABLE_2X: [(&str, &str, Option<&str>); 56] = [
    ("new_tab", "tab.new", Some("ctrl+shift+t")),
    ("new_window", "window.new", Some("ctrl+shift+m")),
    ("next_tab", "tab.next", Some("ctrl+pagedown")),
    ("prev_tab", "tab.prev", Some("ctrl+pageup")),
    ("move_tab_left", "tab.move.left", Some("ctrl+shift+pageup")),
    (
        "move_tab_right",
        "tab.move.right",
        Some("ctrl+shift+pagedown"),
    ),
    ("split_below", "pane.split.down", Some("ctrl+shift+o")),
    ("split_beside", "pane.split.right", Some("ctrl+shift+e")),
    ("close_pane", "pane.close", Some("ctrl+shift+w")),
    ("focus_left", "pane.focus.left", Some("alt+left")),
    ("focus_right", "pane.focus.right", Some("alt+right")),
    ("focus_up", "pane.focus.up", Some("alt+up")),
    ("focus_down", "pane.focus.down", Some("alt+down")),
    ("copy", "edit.copy", Some("ctrl+shift+c")),
    ("paste", "edit.paste", Some("ctrl+shift+v")),
    ("select_all", "edit.select-all", Some("ctrl+shift+a")),
    ("search", "search.pane", Some("ctrl+shift+f")),
    ("search_all_panes", "search.all", Some("ctrl+shift+g")),
    (
        "delete_word_left",
        "input.word.delete-left",
        Some("ctrl+backspace"),
    ),
    (
        "delete_word_right",
        "input.word.delete-right",
        Some("ctrl+delete"),
    ),
    ("word_left", "input.word.left", Some("ctrl+left")),
    ("word_right", "input.word.right", Some("ctrl+right")),
    ("zoom_in", "view.zoom.in", Some("ctrl+plus")),
    ("zoom_out", "view.zoom.out", Some("ctrl+minus")),
    ("zoom_reset", "view.zoom.reset", Some("ctrl+0")),
    ("rename_pane", "pane.rename", Some("ctrl+shift+r")),
    ("open_settings", "settings.open", Some("ctrl+comma")),
    ("open_host_list", "hosts.open", Some("ctrl+shift+l")),
    ("toggle_editor", "editor.toggle", Some("ctrl+shift+j")),
    ("connect_to_host", "hosts.connect", Some("ctrl+shift+h")),
    ("prev_prompt", "prompt.prev", Some("ctrl+shift+up")),
    ("next_prompt", "prompt.next", Some("ctrl+shift+down")),
    (
        "prev_failed_prompt",
        "prompt.failed.prev",
        Some("shift+alt+up"),
    ),
    (
        "next_failed_prompt",
        "prompt.failed.next",
        Some("shift+alt+down"),
    ),
    ("command_palette", "palette.open", Some("ctrl+shift+p")),
    ("maximize_pane", "pane.maximize", Some("ctrl+shift+x")),
    (
        "move_pane_left",
        "pane.move.left",
        Some("ctrl+shift+alt+left"),
    ),
    (
        "move_pane_right",
        "pane.move.right",
        Some("ctrl+shift+alt+right"),
    ),
    ("move_pane_up", "pane.move.up", Some("ctrl+shift+alt+up")),
    (
        "move_pane_down",
        "pane.move.down",
        Some("ctrl+shift+alt+down"),
    ),
    ("focus_bars", "bars.focus", Some("ctrl+shift+n")),
    ("open_snippets", "snippets.open", Some("ctrl+shift+s")),
    ("rename_tab", "tab.rename", Some("ctrl+f2")),
    ("close_tab", "tab.close", Some("ctrl+f4")),
    ("context_menu", "menu.context", Some("shift+f10")),
    ("show_shortcuts", "shortcuts.show", Some("f1")),
    ("reopen_closed", "reopen.closed", Some("ctrl+shift+alt+t")),
    ("toggle_bookmark", "bookmark.toggle", Some("ctrl+shift+k")),
    ("prev_bookmark", "bookmark.prev", Some("alt+pageup")),
    ("next_bookmark", "bookmark.next", Some("alt+pagedown")),
    ("pause_automatic", "rules.pause", Some("ctrl+shift+z")),
    (
        "toggle_runbooks",
        "runbooks.toggle",
        Some("ctrl+shift+alt+b"),
    ),
    ("job_overview", "jobs.overview", Some("ctrl+shift+alt+j")),
    (
        "switch_workspace",
        "workspace.switch",
        Some("ctrl+shift+alt+w"),
    ),
    (
        "toggle_host_cockpit",
        "cockpit.toggle",
        Some("ctrl+shift+alt+h"),
    ),
    (
        "toggle_plugin_panel",
        "panel.plugin.toggle",
        Some("ctrl+shift+alt+g"),
    ),
];

#[test]
fn the_shortcuts_of_2x_keep_their_chords_under_their_new_ids() {
    let keymap = Keymap::default();
    assert_eq!(Action::ALL.len(), TABLE_2X.len());
    let mut seen = std::collections::BTreeSet::new();
    for (action, (old, new, text)) in Action::ALL.iter().zip(TABLE_2X) {
        assert!(seen.insert(new), "{new} twice");
        assert_eq!(action.id(), new, "{old}");
        assert_eq!(Action::from_id(new), Some(*action));
        assert_eq!(Action::from_id(old), None, "2.x ids are not read: {old}");
        let expected = text.map(chord);
        assert_eq!(keymap.chord(*action), expected, "{old} -> {new}");
        assert_eq!(Some(action.default_chord()), expected, "{old} -> {new}");
    }
}

#[test]
fn shifted_symbols_with_a_control_code_go_to_the_terminal() {
    let keymap = Keymap::default();
    let at = |key: &Key, modifiers, text| keymap.action_for_chord(key, modifiers, text);
    let minus = character("-");
    // Ctrl+Shift+- produces Ctrl+_ (0x1f): readline undo, not zoom out.
    assert_eq!(at(&minus, CS, Some("\u{1f}")), None);
    assert_eq!(at(&minus, CS, Some("_")), Some(Action::ZoomOut));
    assert_eq!(
        at(&minus, Modifiers::CTRL, Some("-")),
        Some(Action::ZoomOut)
    );
    // Ctrl+Shift+= (US) gives "+", no control code: still zoom in.
    assert_eq!(at(&character("="), CS, Some("+")), Some(Action::ZoomIn));
    // Letters keep their shortcuts even though Ctrl+Shift+C produces ETX.
    assert_eq!(at(&character("c"), CS, Some("\u{3}")), Some(Action::Copy));
}

#[test]
fn ctrl_shift_letters_match_as_wayland_delivers_them() {
    // winit (xkb) with Ctrl+Shift+F held: `key` is the unshifted base key "f", `modified_key`
    // "F", and the text with all modifiers is the control character Ctrl+F (0x06). The
    // control-code rule for shifted symbols must never swallow letters.
    let keymap = Keymap::default();
    for action in Action::ALL {
        let chord = action.default_chord();
        let ChordKey::Char(letter) = chord.key else {
            continue;
        };
        if !(chord.ctrl && chord.shift && !chord.alt && letter.is_ascii_lowercase()) {
            continue;
        }
        let control = ((letter as u8 - b'a' + 1) as char).to_string();
        for key in [letter.to_string(), letter.to_ascii_uppercase().to_string()] {
            for text in [Some(control.as_str()), Some(key.as_str()), None] {
                assert_eq!(
                    keymap.action_for_chord(&character(&key), CS, text),
                    Some(action),
                    "{key:?} {text:?}"
                );
            }
        }
    }
}

#[test]
fn word_editing_shortcuts() {
    let keymap = Keymap::default();
    let key = |named, modifiers| pressed(&keymap, Key::Named(named), modifiers);
    assert_eq!(
        key(Named::Backspace, Modifiers::CTRL),
        Some(Action::DeleteWordLeft)
    );
    assert_eq!(
        key(Named::Delete, Modifiers::CTRL),
        Some(Action::DeleteWordRight)
    );
    assert_eq!(
        key(Named::ArrowLeft, Modifiers::CTRL),
        Some(Action::WordLeft)
    );
    assert_eq!(
        key(Named::ArrowRight, Modifiers::CTRL),
        Some(Action::WordRight)
    );
    // Other modifiers keep their own meaning (Alt+Left moves the focus).
    for named in [
        Named::Backspace,
        Named::Delete,
        Named::ArrowLeft,
        Named::ArrowRight,
    ] {
        assert_eq!(key(named, Modifiers::empty()), None, "{named:?}");
        assert_eq!(key(named, CS), None, "{named:?}");
        assert_eq!(
            key(named, Modifiers::CTRL | Modifiers::ALT),
            None,
            "{named:?}"
        );
    }
    assert_eq!(
        key(Named::ArrowLeft, Modifiers::ALT),
        Some(Action::FocusLeft)
    );
    // The readline sequences.
    assert_eq!(Action::DeleteWordLeft.shell_bytes(), Some(&b"\x1b\x7f"[..]));
    assert_eq!(Action::DeleteWordRight.shell_bytes(), Some(&b"\x1bd"[..]));
    assert_eq!(Action::WordLeft.shell_bytes(), Some(&b"\x1bb"[..]));
    assert_eq!(Action::WordRight.shell_bytes(), Some(&b"\x1bf"[..]));
    assert_eq!(Action::Copy.shell_bytes(), None);
    // Changeable like every other shortcut; the old chord is free afterwards.
    let mut keymap = Keymap::default();
    keymap.set(Action::WordLeft, chord("alt+b")).unwrap();
    assert_eq!(
        pressed(&keymap, character("b"), Modifiers::ALT),
        Some(Action::WordLeft)
    );
    assert_eq!(
        pressed(&keymap, Key::Named(Named::ArrowLeft), Modifiers::CTRL),
        None
    );
    let (restored, notices) = Keymap::from_overrides(&keymap.overrides());
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(restored, keymap);
}

#[test]
fn old_shortcuts_still_match() {
    let keymap = Keymap::default();
    for (letter, action) in [
        ("c", Action::Copy),
        ("v", Action::Paste),
        ("a", Action::SelectAll),
        ("o", Action::SplitBelow),
        ("e", Action::SplitBeside),
        ("w", Action::ClosePane),
        ("f", Action::Search),
        ("t", Action::NewTab),
        ("r", Action::RenamePane),
        ("j", Action::ToggleEditor),
        ("l", Action::OpenHostList),
        ("h", Action::ConnectToHost),
    ] {
        // Upper and lower case both arrive depending on the layout.
        assert_eq!(
            pressed(&keymap, character(letter), CS),
            Some(action),
            "{letter}"
        );
        assert_eq!(
            pressed(&keymap, character(&letter.to_uppercase()), CS),
            Some(action),
            "{letter}"
        );
        // Without Shift it is plain terminal input.
        assert_eq!(
            pressed(&keymap, character(letter), Modifiers::CTRL),
            None,
            "{letter}"
        );
        let with_alt = match letter {
            "t" => Some(Action::ReopenClosed),
            "b" => Some(Action::ToggleRunbooks),
            "j" => Some(Action::JobOverview),
            "w" => Some(Action::SwitchWorkspace),
            "h" => Some(Action::ToggleHostCockpit),
            _ => None,
        };
        assert_eq!(
            pressed(&keymap, character(letter), CS | Modifiers::ALT),
            with_alt,
            "{letter}"
        );
        assert_eq!(
            pressed(&keymap, character(letter), Modifiers::empty()),
            None,
            "{letter}"
        );
    }
}

#[test]
fn tab_focus_and_zoom_shortcuts() {
    let keymap = Keymap::default();
    let named = |named, modifiers| pressed(&keymap, Key::Named(named), modifiers);
    assert_eq!(named(Named::PageUp, Modifiers::CTRL), Some(Action::PrevTab));
    assert_eq!(
        named(Named::PageDown, Modifiers::CTRL),
        Some(Action::NextTab)
    );
    assert_eq!(named(Named::PageUp, CS), Some(Action::MoveTabLeft));
    assert_eq!(named(Named::PageDown, CS), Some(Action::MoveTabRight));
    assert_eq!(named(Named::PageUp, Modifiers::empty()), None);
    assert_eq!(named(Named::PageUp, Modifiers::CTRL | Modifiers::ALT), None);
    assert_eq!(
        named(Named::ArrowLeft, Modifiers::ALT),
        Some(Action::FocusLeft)
    );
    assert_eq!(
        named(Named::ArrowDown, Modifiers::ALT),
        Some(Action::FocusDown)
    );
    assert_eq!(
        named(Named::ArrowLeft, Modifiers::ALT | Modifiers::CTRL),
        None
    );
    assert_eq!(
        named(Named::ArrowLeft, Modifiers::ALT | Modifiers::SHIFT),
        None
    );
    assert_eq!(pressed(&keymap, character("x"), Modifiers::ALT), None);
    // "+" own key (German layout, numpad), "=" and Shift+"=" (other layouts).
    for (text, shift) in [("+", false), ("+", true), ("=", false), ("=", true)] {
        let modifiers = if shift { CS } else { Modifiers::CTRL };
        assert_eq!(
            pressed(&keymap, character(text), modifiers),
            Some(Action::ZoomIn)
        );
    }
    for (text, shift) in [("-", false), ("-", true), ("_", false), ("_", true)] {
        let modifiers = if shift { CS } else { Modifiers::CTRL };
        assert_eq!(
            pressed(&keymap, character(text), modifiers),
            Some(Action::ZoomOut)
        );
    }
    assert_eq!(
        pressed(&keymap, character("0"), Modifiers::CTRL),
        Some(Action::ZoomReset)
    );
    assert_eq!(
        pressed(&keymap, character(","), Modifiers::CTRL),
        Some(Action::OpenSettings)
    );
    assert_eq!(pressed(&keymap, character("+"), Modifiers::empty()), None);
}

#[test]
fn unidentified_and_modifier_keys_match_nothing() {
    let keymap = Keymap::default();
    assert_eq!(pressed(&keymap, Key::Unidentified, Modifiers::CTRL), None);
    assert_eq!(pressed(&keymap, Key::Named(Named::Shift), CS), None);
    assert_eq!(
        pressed(&keymap, Key::Named(Named::Control), Modifiers::CTRL),
        None
    );
    assert_eq!(pressed(&keymap, character("ab"), CS), None);
}

#[test]
fn defaults_are_assignable_and_no_two_share_a_chord_where_both_may_apply() {
    let keymap = Keymap::default();
    assert!(keymap.overrides().is_empty());
    let mut chords: Vec<(Chord, &str, When)> = Vec::new();
    for id in keymap.ids() {
        let row = crate::commands_table::row_of(id.as_str()).expect("a row");
        let Some(text) = row.chord else { continue };
        let chord = chord(text);
        assert_eq!(chord.check_assignable(), Ok(()), "{}", row.id);
        assert!(keymap.is_default_id(row.id), "{}", row.id);
        chords.push((chord, row.id, When::parse(row.when).expect("a when")));
    }
    for (i, (a, a_id, a_when)) in chords.iter().enumerate() {
        for (b, b_id, b_when) in &chords[i + 1..] {
            assert!(
                a != b || !a_when.may_overlap(b_when),
                "{a_id} and {b_id} share a chord and may apply together"
            );
        }
    }
    assert!(!keymap.has_conflicts(), "the defaults have no conflicts");
}

#[test]
fn reserved_chords_are_refused() {
    let reserved = |text: &str| chord(text).check_assignable();
    assert_eq!(reserved("escape"), Err(Reserved::FixedKey));
    assert_eq!(reserved("alt+c"), Err(Reserved::FixedKey));
    assert_eq!(reserved("tab"), Err(Reserved::NeedsModifier));
    assert_eq!(reserved("x"), Err(Reserved::NeedsModifier));
    assert_eq!(reserved("ctrl+c"), Err(Reserved::ControlCode));
    assert_eq!(reserved("ctrl+shift+x"), Ok(()));
    assert_eq!(reserved("f5"), Ok(()));
    let mut keymap = Keymap::default();
    assert_eq!(
        keymap.set(Action::Copy, chord("escape")),
        Err(BindError::Reserved(Reserved::FixedKey))
    );
    assert_eq!(
        keymap.set(Action::Copy, chord("x")),
        Err(BindError::Reserved(Reserved::NeedsModifier))
    );
    assert!(keymap.is_default(Action::Copy));
    for error in [
        BindError::Reserved(Reserved::FixedKey),
        BindError::Reserved(Reserved::NeedsModifier),
        BindError::Reserved(Reserved::ControlCode),
        BindError::Reserved(Reserved::Unwritable),
        BindError::TooMany,
    ] {
        assert!(!bind_error_message(&error).is_empty());
    }
}

#[test]
fn a_user_binding_wins_and_the_clash_is_reported() {
    let mut keymap = Keymap::default();
    let others = keymap.set(Action::Paste, chord("ctrl+shift+c")).unwrap();
    assert_eq!(others, [Action::Copy.command()]);
    assert_eq!(pressed(&keymap, character("c"), CS), Some(Action::Paste));
    assert_eq!(keymap.conflicts_of("edit.paste"), [Action::Copy.command()]);
    assert!(keymap.has_conflicts());
    // Paste's old chord is free; reset brings everything back.
    assert_eq!(pressed(&keymap, character("v"), CS), None);
    keymap.reset(Action::Paste);
    assert!(!keymap.has_conflicts());
    assert_eq!(pressed(&keymap, character("v"), CS), Some(Action::Paste));
    keymap.set(Action::Paste, chord("ctrl+alt+v")).unwrap();
    keymap.set(Action::Copy, chord("ctrl+alt+c")).unwrap();
    assert_eq!(keymap.overrides().len(), 2);
    keymap.reset_all();
    assert!(!keymap.has_overrides());
}

#[test]
fn a_removed_shortcut_is_an_empty_value_and_frees_its_keys() {
    let mut keymap = Keymap::default();
    keymap.remove(Action::Copy);
    assert_eq!(keymap.chord(Action::Copy), None);
    assert_eq!(pressed(&keymap, character("c"), CS), None);
    let overrides = keymap.overrides();
    assert_eq!(overrides.get("edit.copy").map(String::as_str), Some(""));
    let (restored, notices) = Keymap::from_overrides(&overrides);
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(restored, keymap);
}

#[test]
fn hostile_key_lines_never_panic_and_are_reported() {
    let line = |id: &str, text: &str| (id.to_owned(), text.to_owned());
    let overrides: BTreeMap<String, String> = [
        line("no.such.command", "ctrl+alt+q"),
        line("tab.new", "escape"),
        line("tab.close", "ctrl+c"),
        line("pane.rename", "ctrl+alt+nonsense"),
        line("window.new", "ctrl+ctrl+m"),
        line("edit.copy", "ctrl+alt+x"),
        line("edit.paste", "ctrl+alt+x"),
        line("search.pane", &"x".repeat(10_000)),
        line("search.all", "ctrl+\u{1b}[31m"),
        line("plugin.gone.cmd", "ctrl+alt+9"),
        line("", "ctrl+alt+8"),
        line("A b", "ctrl+alt+7"),
        line("settings.open", "ctrl+shift+t"),
    ]
    .into_iter()
    .collect();
    let (keymap, notices) = Keymap::from_overrides(&overrides);
    assert!(notices.len() >= 8, "{notices:#?}");
    // Refused lines leave the default in place.
    for action in [
        Action::NewTab,
        Action::CloseTab,
        Action::RenamePane,
        Action::NewWindow,
        Action::Search,
        Action::SearchAllPanes,
    ] {
        assert!(keymap.is_default(action), "{action:?}");
    }
    // Of two lines with one chord the first in table order keeps it.
    assert_eq!(keymap.chord(Action::Copy), Some(chord("ctrl+alt+x")));
    assert!(keymap.is_default(Action::Paste));
    // A user line on the chord of another default: legal, said, and it wins.
    assert_eq!(
        keymap.chord(Action::OpenSettings),
        Some(chord("ctrl+shift+t"))
    );
    assert!(
        notices.iter().any(|n| n.contains("also used by")),
        "{notices:#?}"
    );
    // The notices read in German too.
    crate::i18n::set_language(crate::i18n::Lang::De);
    let (_, german) = Keymap::from_overrides(&overrides);
    crate::i18n::set_language(crate::i18n::Lang::En);
    assert_eq!(german.len(), notices.len());
    assert_ne!(german, notices);
}

fn plugin_commands() -> Vec<PluginCommand> {
    ["refresh", "show", "other"]
        .into_iter()
        .zip(["ctrl+alt+j", "ctrl+shift+t", "ctrl+alt+j"])
        .map(|(command, default)| PluginCommand {
            plugin: "alarms".into(),
            command: command.into(),
            title: format!("Alarms: {command}"),
            default: Some(chord(default)),
            ..PluginCommand::default()
        })
        .collect()
}

#[test]
fn plugin_commands_never_take_a_chord_that_is_in_use() {
    let mut keymap = Keymap::default();
    keymap.sync_plugin_commands(plugin_commands());
    // The first one gets its chord; Patina's own Ctrl+Shift+T and the first plugin command's
    // chord stay with their owners.
    assert_eq!(
        keymap.chord_of("plugin.alarms.refresh"),
        Some(chord("ctrl+alt+j"))
    );
    assert_eq!(keymap.chord_of("plugin.alarms.show"), None);
    assert_eq!(keymap.chord_of("plugin.alarms.other"), None);
    assert_eq!(pressed(&keymap, character("t"), CS), Some(Action::NewTab));
    // All three are commands of the registry, owned by the plugin.
    for command in ["refresh", "show", "other"] {
        let id = plugin_id("alarms", command);
        let known = keymap.registry().get(&CommandId(id.clone())).expect(&id);
        assert_eq!(known.owner.as_str(), "plugin.alarms");
    }
    // The user may give a plugin command any chord; theirs wins.
    keymap
        .set_id("plugin.alarms.show", chord("ctrl+alt+j"))
        .unwrap();
    assert!(keymap.has_conflicts());
    // Plugin gone: its commands and bindings go, the user's line stays.
    keymap.sync_plugin_commands(Vec::new());
    assert!(keymap
        .registry()
        .get(&CommandId("plugin.alarms.refresh".into()))
        .is_none());
    assert!(keymap.overrides().contains_key("plugin.alarms.show"));
}

/// A chord that a line of the user keeps for the command of a plugin that is not loaded runs
/// nothing, is no clash and does not keep another plugin from its default; the line stays and
/// wins again when its plugin is back.
#[test]
fn the_chord_of_an_unloaded_plugin_command_is_dormant_and_comes_back() {
    let mut overrides = BTreeMap::new();
    overrides.insert("plugin.alarms.show".to_owned(), "ctrl+alt+j".to_owned());
    let (mut keymap, notices) = Keymap::from_overrides(&overrides);
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(keymap.overrides(), overrides, "the line is kept");
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    assert_eq!(
        pressed(&keymap, character("j"), ctrl_alt),
        None,
        "it runs nothing"
    );
    assert!(keymap
        .clashes("pane.maximize", &chord("ctrl+alt+j"))
        .is_empty());
    assert!(!keymap
        .ids()
        .iter()
        .any(|id| id.as_str().starts_with("plugin.")));
    // Another plugin may have the chord as its default meanwhile.
    keymap.sync_plugin_commands(vec![PluginCommand {
        plugin: "other".into(),
        command: "go".into(),
        title: "Other: go".into(),
        default: Some(chord("ctrl+alt+j")),
        ..PluginCommand::default()
    }]);
    assert_eq!(
        keymap.chord_of("plugin.other.go"),
        Some(chord("ctrl+alt+j"))
    );
    // Its plugin is back: the user's line has the chord again (a plugin default never takes
    // a chord that is in use), and nothing was lost.
    let mut both = plugin_commands();
    both.retain(|c| c.command == "show");
    both[0].default = None;
    keymap.sync_plugin_commands(
        [
            both,
            vec![PluginCommand {
                plugin: "other".into(),
                command: "go".into(),
                title: "Other: go".into(),
                default: Some(chord("ctrl+alt+j")),
                ..PluginCommand::default()
            }],
        ]
        .concat(),
    );
    assert_eq!(
        keymap.chord_of("plugin.alarms.show"),
        Some(chord("ctrl+alt+j"))
    );
    assert_eq!(keymap.chord_of("plugin.other.go"), None);
    assert!(!keymap.has_conflicts());
    assert_eq!(keymap.overrides(), overrides);
}

#[test]
fn the_context_decides_which_command_a_chord_runs() {
    let mut keymap = Keymap::default();
    let _ = crate::modules::ModulesApp::open(None).apply(&mut keymap);
    // Ctrl+Shift+Alt+K only at a password prompt (the key goes to the program otherwise).
    let key = character("k");
    let all = CS | Modifiers::ALT;
    let lookup = |ctx: &Context| keymap.lookup_event(&key, all, None, ctx);
    assert_eq!(lookup(&Context::default()), Lookup::None);
    let mut at_prompt = Context::default();
    at_prompt.set("pane.password_prompt", Value::Bool(true));
    assert_eq!(
        lookup(&at_prompt),
        Lookup::Run(
            CommandId("filler.insert".to_owned()),
            patina_commands::Args::new()
        )
    );
    // ssh-only commands are not visible in a local pane, and are in an ssh pane.
    let visible = |ssh: bool| -> Vec<String> {
        let mut ctx = Context::default();
        ctx.set("pane.is_ssh", Value::Bool(ssh));
        ctx.set("pane.shared_connection", Value::Bool(ssh));
        ctx.set("tmux.can_connect", Value::Bool(ssh));
        keymap
            .visible(&ctx)
            .iter()
            .map(|command| command.id.as_str().to_owned())
            .collect()
    };
    for id in ["tmux.connect", "ssh.shared.disconnect"] {
        assert!(!visible(false).iter().any(|shown| shown == id), "{id}");
        assert!(visible(true).iter().any(|shown| shown == id), "{id}");
    }
}

#[test]
fn every_command_has_a_title_in_both_languages() {
    let keymap = Keymap::default();
    crate::i18n::set_language(crate::i18n::Lang::En);
    for id in keymap.ids() {
        let row = crate::commands_table::row_of(id.as_str()).expect("a row");
        assert_eq!(keymap.title_of(id.as_str()), row.english, "{id}");
        assert!(crate::i18n::tests::has_german(row.english), "{id}");
    }
}

mod modules_and_overrides {
    use super::*;
    use crate::i18n::Lang;
    use crate::modules::ModulesApp;

    fn with_modules(off: &[&str]) -> Keymap {
        let mut modules = ModulesApp::open(None);
        for id in off {
            modules.switch(id, false).unwrap();
        }
        let mut keymap = Keymap::default();
        let problems = modules.apply(&mut keymap);
        assert!(problems.is_empty(), "{problems:?}");
        keymap
    }

    #[test]
    fn titles_of_every_command_in_both_languages() {
        let keymap = Keymap::with_builtin_modules();
        for lang in [Lang::En, Lang::De] {
            crate::i18n::set_language(lang);
            for id in keymap.ids() {
                let title = keymap.title_of(id.as_str());
                assert!(
                    !title.is_empty() && title != id.as_str() && !title.contains('{'),
                    "{lang:?} {id}: {title:?}"
                );
            }
        }
        crate::i18n::set_language(Lang::En);
    }

    #[test]
    fn a_user_chord_of_a_module_that_is_off_is_no_conflict() {
        let mut keymap = Keymap::with_builtin_modules();
        keymap.set_id("ai.toggle", chord("ctrl+shift+x")).unwrap();
        assert_eq!(keymap.conflicts_of("pane.maximize").len(), 1);
        let mut modules = ModulesApp::open(None);
        modules.switch("ai", false).unwrap();
        let problems = modules.apply(&mut keymap);
        assert!(problems.is_empty());
        assert!(keymap.overrides().contains_key("ai.toggle"));
        assert!(
            keymap.conflicts_of("pane.maximize").is_empty(),
            "{:?}",
            keymap.conflicts_of("pane.maximize")
        );
        assert!(!keymap.has_conflicts());
        assert!(keymap
            .clashes("pane.maximize", &chord("ctrl+shift+x"))
            .is_empty());
    }

    #[test]
    fn overrides_of_a_module_off_at_start_come_back_with_it() {
        let mut overrides = BTreeMap::new();
        overrides.insert("ai.toggle".to_owned(), "ctrl+shift+alt+q".to_owned());
        overrides.insert("filler.insert".to_owned(), "ctrl+alt+9".to_owned());
        overrides.insert("clipboard.history".to_owned(), String::new());
        let (mut keymap, notices) =
            Keymap::from_overrides_on(with_modules(&["ai", "filler", "clipboard"]), &overrides);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(keymap.overrides(), overrides);
        let modules = ModulesApp::open(None);
        assert!(modules.apply(&mut keymap).is_empty());
        assert_eq!(
            keymap.chord_of("ai.toggle"),
            Some(chord("ctrl+shift+alt+q"))
        );
        assert_eq!(keymap.chord_of("filler.insert"), Some(chord("ctrl+alt+9")));
        assert_eq!(keymap.chord_of("clipboard.history"), None);
        assert!(!keymap.has_conflicts());
        assert_eq!(keymap.overrides(), overrides);
    }
}

#[test]
fn a_chord_given_to_two_commands_goes_to_the_one_set_last_and_survives_a_restart() {
    let mut keymap = Keymap::default();
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    keymap.set(Action::Copy, chord("ctrl+alt+x")).unwrap();
    let others = keymap.set(Action::Paste, chord("ctrl+alt+x")).unwrap();
    assert_eq!(others, [Action::Copy.command()]);
    assert_eq!(
        pressed(&keymap, character("x"), ctrl_alt),
        Some(Action::Paste)
    );
    assert_eq!(keymap.chord(Action::Copy), None);
    assert!(!keymap.has_conflicts());
    let (again, notices) = Keymap::from_overrides(&keymap.overrides());
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(again, keymap);
    assert_eq!(
        pressed(&again, character("x"), ctrl_alt),
        Some(Action::Paste)
    );
}
