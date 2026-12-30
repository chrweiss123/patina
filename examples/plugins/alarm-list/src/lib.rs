// SPDX-License-Identifier: MIT OR Apache-2.0
//! The alarm list, an example plugin of API 7 with invented data: the same alarms as a sidebar
//! view (narrow: tiles, search, filter chips, a list whose items open in place) and as a pane
//! type with a terminal below the table (the board), a status bar item, a pane header badge,
//! commands with shortcuts and a settings page. No network: a refresh shuffles the list in a
//! fixed way. See README.md of the folder above.

use patina_plugin_sdk::*;

mod data;
mod state;
mod text;
mod view;

use data::{Sev, ALARMS};
use state::State;
use text::{tr, Lang};
use view::Ctx;

struct AlarmList;

const STORE_KEY: &str = "state";

fn error(code: ErrorCode, message: &str) -> Error {
    Error {
        code,
        message: message.to_owned(),
    }
}

fn load() -> State {
    match store::get(STORE_KEY) {
        Ok(Some(bytes)) => State::parse(&String::from_utf8_lossy(&bytes)),
        _ => State::default(),
    }
}

fn save(state: &State) -> Result<(), Error> {
    store::set(STORE_KEY, state.to_text().as_bytes())
}

fn lang() -> Lang {
    match settings::get("lang") {
        Ok(Some(Value::Text(t))) => Lang::from_setting(&t),
        _ => Lang::En,
    }
}

fn hide_acked() -> bool {
    matches!(settings::get("hide-acked"), Ok(Some(Value::Flag(true))))
}

fn ctx() -> Ctx {
    Ctx::new(lang(), load(), hide_acked())
}

/// Asks Patina to draw everything again. A refused refresh must not undo what was saved, so the
/// answers are not looked at.
fn redraw() {
    for id in [
        "alarm-list.alarms",
        "alarm-list.board",
        "alarm-list.summary",
        "alarm-list.pane-badge",
    ] {
        let _ = docks::refresh(id);
    }
}

/// Only keys of the built-in list: what a command or an event hands in is not trusted.
fn known(key: &str) -> Result<(), Error> {
    if ALARMS.iter().any(|a| a.key == key) {
        Ok(())
    } else {
        Err(error(ErrorCode::NotFound, "no such alarm"))
    }
}

fn acknowledge(key: &str) -> Result<(), Error> {
    known(key)?;
    let mut state = load();
    state.ack(key);
    save(&state)?;
    toast::show(Level::Info, &format!("{} {key}", tr(lang(), "toast-ack")))?;
    redraw();
    Ok(())
}

fn refresh() -> Result<(), Error> {
    let mut state = load();
    state.tick = state.tick.saturating_add(1);
    save(&state)?;
    toast::show(Level::Info, tr(lang(), "toast-refresh"))?;
    redraw();
    Ok(())
}

/// A click on a button, tile or chip.
fn click(state: &mut State, t: &UiTarget) -> Result<bool, Error> {
    match (t.id.as_str(), &t.item) {
        ("ack", Some(item)) => {
            known(&item.key)?;
            state.ack(&item.key);
        }
        ("add-filter", _) => {
            if !state.min5 {
                state.min5 = true;
            } else {
                state.no_storage = true;
            }
        }
        ("reset", _) => {
            state.only = None;
            state.min5 = false;
            state.no_storage = false;
            state.query.clear();
        }
        (id, None) if id.starts_with("tile-") => {
            let sev = Sev::from_id(&id["tile-".len()..]);
            state.only = if state.only == sev { None } else { sev };
        }
        _ => return Ok(false),
    }
    Ok(true)
}

impl Guest for AlarmList {
    fn init() -> Result<(), Error> {
        let mut c = contributions();
        c.views.push(SidebarView {
            id: "alarms".into(),
            title: "view-alarms".into(),
            icon: Some("bell".into()),
            default_dock: DockSide::Right,
            min_width: 380,
        });
        c.pane_types.push(PaneType {
            kind: "board".into(),
            title: "pane-board".into(),
            embeds_terminal: true,
            opens_with: Some("board".into()),
        });
        c.bar_items.push(BarItem {
            id: "summary".into(),
            bar: Bar::StatusBar,
            title: "bar-summary".into(),
            applies: String::new(),
            default_on: true,
            order: 0,
            content: ItemContent::View("summary".into()),
        });
        c.bar_items.push(BarItem {
            id: "pane-badge".into(),
            bar: Bar::PaneHeader,
            title: "bar-pane-badge".into(),
            applies: "pane.is_ssh".into(),
            default_on: true,
            order: 0,
            content: ItemContent::View("pane-badge".into()),
        });
        for (id, title, args) in [
            ("refresh", "cmd-refresh", vec![]),
            ("board", "cmd-board", vec![]),
            (
                "ack",
                "cmd-ack",
                vec![ArgSpec {
                    name: "key".into(),
                    kind: ArgKind::Text,
                    choices: vec![],
                }],
            ),
        ] {
            c.commands.push(Command {
                id: id.into(),
                title: title.into(),
                category: "alarms".into(),
                args,
                applies: String::new(),
                right: None,
            });
        }
        for (chord, command) in [("ctrl+alt+r", "refresh"), ("ctrl+alt+a", "board")] {
            c.bindings.push(Binding {
                chord: chord.into(),
                command: command.into(),
                args: vec![],
                applies: String::new(),
            });
        }
        c.settings.push(SettingsSection {
            id: "general".into(),
            title: "settings-general".into(),
            settings: vec![
                Setting {
                    key: "lang".into(),
                    title: "setting-lang".into(),
                    help: Some("setting-lang-help".into()),
                    kind: SettingKind::Choice(
                        [("en", "lang-en"), ("de", "lang-de")]
                            .into_iter()
                            .map(|(value, label)| Choice {
                                value: value.into(),
                                label: label.into(),
                                color: None,
                            })
                            .collect(),
                    ),
                    default: Value::Text("en".into()),
                    applies: String::new(),
                    restart: false,
                },
                Setting {
                    key: "hide-acked".into(),
                    title: "setting-hide-acked".into(),
                    help: Some("setting-hide-acked-help".into()),
                    kind: SettingKind::Flag,
                    default: Value::Flag(false),
                    applies: String::new(),
                    restart: false,
                },
            ],
        });
        docks::register(&c)
    }

    fn on_event(_: Event) -> Result<(), Error> {
        Ok(())
    }

    fn on_command(id: String, args: Vec<(String, String)>) -> Result<(), Error> {
        match id.as_str() {
            "refresh" => refresh(),
            // Patina opens the pane itself: the command is the pane type's `opens-with`.
            "board" => Ok(()),
            "ack" => match args.iter().find(|(name, _)| name == "key") {
                Some((_, key)) => acknowledge(key),
                None => Err(error(ErrorCode::Invalid, "ack needs the argument key")),
            },
            _ => Err(error(ErrorCode::NotFound, "unknown command")),
        }
    }

    fn on_ui(_: String, event: UiEvent) -> Result<(), Error> {
        let mut state = load();
        let changed = match event {
            UiEvent::Click(t) if t.id == "refresh" => return refresh(),
            UiEvent::Click(t) if t.id == "open-board" => {
                return commands::run("plugin.alarm-list.board", &[])
            }
            UiEvent::Click(t) => click(&mut state, &t)?,
            UiEvent::Remove(t) => {
                match t.id.as_str() {
                    "chip-only" => state.only = None,
                    "chip-min5" => state.min5 = false,
                    "chip-storage" => state.no_storage = false,
                    _ => return Ok(()),
                }
                true
            }
            UiEvent::Change(c) => match c.target.id.as_str() {
                "search" => {
                    state.query = c.value.chars().take(80).collect();
                    true
                }
                "set" => {
                    state.apply_set(&c.value);
                    true
                }
                _ => false,
            },
            UiEvent::Toggle(t) => match t.target.item {
                Some(item) => {
                    known(&item.key)?;
                    state.toggle(&item.key, t.open);
                    true
                }
                None => false,
            },
        };
        if changed {
            save(&state)?;
            redraw();
        }
        Ok(())
    }

    fn view(id: String, _: ViewSize) -> Result<TreeChange, Error> {
        let c = ctx();
        let tree = match id.as_str() {
            "alarms" => view::sidebar(&c),
            "summary" => view::summary(&c),
            "pane-badge" => view::pane_badge(&c),
            _ => return Err(error(ErrorCode::NotFound, "unknown view")),
        };
        Ok(TreeChange::Full(tree))
    }

    fn pane(kind: String, _: u64, _: ViewSize) -> Result<TreeChange, Error> {
        if kind != "board" {
            return Err(error(ErrorCode::NotFound, "unknown pane type"));
        }
        Ok(TreeChange::Full(view::board(&ctx())))
    }

    fn marks(_: String) -> Result<Vec<Mark>, Error> {
        Ok(vec![])
    }

    fn hover(_: String, _: HoverCtx) -> Result<Card, Error> {
        Err(error(ErrorCode::NotFound, "no hover cards"))
    }

    fn settings_changed(_: String, _: Value) -> Result<(), Error> {
        redraw();
        Ok(())
    }
}

export_plugin!(AlarmList);
