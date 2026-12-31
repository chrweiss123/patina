// SPDX-License-Identifier: GPL-3.0-or-later
//! Every built-in module, one by one and all together: switched off it is gone from every place
//! that lists what the app can do, switched on again everything is back, and a module that is off
//! from the start looks the same as one that was switched off while the window was open.

use std::collections::BTreeSet;

use patina_docks::Bar;

use super::probe::{key_command, palette_ids, right_click};
use super::*;
use crate::bars_store::Side;
use crate::settings_ui::Section;
use crate::test_dir::TempDir;

/// Everything the window offers that a module can add, as plain sorted text.
#[derive(Debug, PartialEq, Eq)]
struct Surface {
    palette: BTreeSet<String>,
    /// Registered commands with the chord they have.
    commands: BTreeSet<String>,
    sections: BTreeSet<String>,
    items: BTreeSet<String>,
    pages: BTreeSet<String>,
    docks: BTreeSet<String>,
    pane_types: BTreeSet<String>,
    menu_hidden: BTreeSet<String>,
    menu_rows: usize,
    module_entries: Vec<String>,
}

fn surface(app: &mut App) -> Surface {
    let ctx = app.command_context(false);
    let commands = app
        .keymap
        .ids()
        .iter()
        .filter(|id| app.keymap.registry().resolve(id, &ctx).is_ok())
        .map(|id| format!("{id} {}", app.keymap.label_of(id.as_str())))
        .collect();
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    let sections = dialog
        .schema
        .sections
        .iter()
        .flat_map(|s| {
            std::iter::once(s.id.clone())
                .chain(s.items.iter().map(move |i| format!("{}/{}", s.id, i.key)))
        })
        .collect();
    let pages = Section::ALL
        .into_iter()
        .flat_map(|s| dialog.pages_of(s))
        .map(|p| format!("{p:?}"))
        .collect();
    app.settings_dialog = None;
    let mut items = BTreeSet::new();
    for bar in Bar::ALL {
        for item in app.bars.active.bar_items(bar) {
            items.insert(format!("{bar:?} {}:{}", item.owner, item.value.id));
        }
    }
    let docks = [Side::Left, Side::Right]
        .into_iter()
        .flat_map(|side| app.dock_views(side))
        .map(|v| v.id)
        .collect();
    let pane_types = app
        .modules
        .active()
        .pane_types
        .iter()
        .map(|p| p.value.kind.as_str().to_owned())
        .collect();
    let state = right_click(app);
    let menu_hidden = crate::menu::ENTRIES
        .iter()
        .filter(|e| state.hidden.hides(e.id))
        .map(|e| e.id.to_owned())
        .collect();
    let menu_rows = super::probe::menu_rows(app, &state).len();
    let module_entries = app.w.menu_modules.iter().map(|e| e.label.clone()).collect();
    Surface {
        palette: palette_ids(app).into_iter().collect(),
        commands,
        sections,
        items,
        pages,
        docks,
        pane_types,
        menu_hidden,
        menu_rows,
        module_entries,
    }
}

impl Surface {
    /// What `self` offers and `other` does not, one line each: `field: text`.
    fn minus(&self, other: &Surface) -> Vec<String> {
        let mut out = Vec::new();
        let sets = [
            ("palette", &self.palette, &other.palette),
            ("command", &self.commands, &other.commands),
            ("section", &self.sections, &other.sections),
            ("item", &self.items, &other.items),
            ("page", &self.pages, &other.pages),
            ("dock", &self.docks, &other.docks),
            ("pane type", &self.pane_types, &other.pane_types),
            ("menu hidden", &self.menu_hidden, &other.menu_hidden),
        ];
        for (name, mine, theirs) in sets {
            out.extend(mine.difference(theirs).map(|x| format!("{name}: {x}")));
        }
        for entry in &self.module_entries {
            if !other.module_entries.contains(entry) {
                out.push(format!("menu entry: {entry}"));
            }
        }
        if self.menu_rows > other.menu_rows {
            out.push(format!(
                "menu rows: {} > {}",
                self.menu_rows, other.menu_rows
            ));
        }
        out
    }
}

fn ids() -> Vec<&'static str> {
    BUILTINS.iter().map(|b| b.id).collect()
}

/// An app whose `modules.toml` switches `off` off, as at a start.
fn app_started_with(off: &[&str], dir: &TempDir) -> App {
    let folder = dir.join("patina");
    std::fs::create_dir_all(&folder).unwrap();
    let mut text = String::from("version = 1\n\n[modules]\n");
    for id in off {
        text.push_str(&format!("\"{id}\" = false\n"));
    }
    std::fs::write(folder.join("modules.toml"), text).unwrap();
    crate::test_env::app_with_config(dir.path())
}

#[test]
fn a_module_that_is_off_is_gone_everywhere_and_back_when_on() {
    let all = surface(&mut crate::test_env::app());
    for id in ids() {
        let mut app = crate::test_env::app();
        let _ = app.switch_module(id, false);
        // What went with it: the module and the modules that need it.
        let gone: Vec<&str> = ids()
            .into_iter()
            .filter(|m| !app.modules.is_enabled(m))
            .collect();
        assert!(gone.contains(&id), "{id}");
        let off = surface(&mut app);
        let lost = all.minus(&off);
        assert!(
            !lost.is_empty(),
            "{id}: switching it off changed nothing the window offers"
        );
        for module in &gone {
            let manifest = BUILTINS
                .iter()
                .find(|b| b.id == *module)
                .unwrap()
                .manifest();
            for command in &manifest.contributes.commands {
                let command = command.id.as_str();
                assert!(
                    !off.palette.contains(&format!("cmd:{command}")),
                    "{id}: {command} is still in the palette"
                );
                assert!(
                    !off.commands
                        .iter()
                        .any(|c| c.split(' ').next() == Some(command)),
                    "{id}: {command} is still registered"
                );
            }
            assert!(
                !off.sections
                    .iter()
                    .any(|s| s == module || s.starts_with(&format!("{module}/"))),
                "{id}: the settings still have a section of {module}"
            );
            assert!(
                !off.items.iter().any(|i| i.contains(&format!(" {module}:"))),
                "{id}: a bar still has an item of {module}"
            );
        }
        // The pages of the settings that belong to a module.
        for (module, page) in [
            ("ai", "Ai"),
            ("tunnels", "Tunnels"),
            ("tunnels", "Vpn"),
            ("relay", "Remote"),
            ("secrets", "Secrets"),
        ] {
            assert_eq!(
                off.pages.contains(page),
                !gone.contains(&module),
                "{id}: the page {page} of {module}"
            );
        }
        // The dock tabs of the panels of a module.
        for (module, view) in [
            ("ai", "ai.chat"),
            ("ai", "ai.agent"),
            ("ai", "search.panel"),
            ("files", "files.tree"),
            ("relay", "remote.panel"),
        ] {
            assert_eq!(
                off.docks.contains(view),
                !gone.contains(&module),
                "{id}: the dock tab {view} of {module}"
            );
        }
        // Back on: the module and what went with it.
        for module in gone.iter().rev() {
            let _ = app.switch_module(module, true);
        }
        let on = surface(&mut app);
        assert_eq!(
            (all.minus(&on), on.minus(&all)),
            (Vec::<String>::new(), Vec::<String>::new()),
            "{id}: switching it on again did not bring everything back"
        );
    }
}

#[test]
fn a_module_that_is_off_from_the_start_looks_like_one_switched_off_later() {
    for id in ids() {
        let mut later = crate::test_env::app();
        let _ = later.switch_module(id, false);
        let dir = TempDir::new();
        let mut start = app_started_with(&[id], &dir);
        assert!(!start.modules.is_enabled(id), "{id}");
        let (start, later) = (surface(&mut start), surface(&mut later));
        assert_eq!(
            (start.minus(&later), later.minus(&start)),
            (Vec::<String>::new(), Vec::<String>::new()),
            "{id}: off from the start differs from off at run time"
        );
    }
}

#[test]
fn all_modules_off_and_on_again_in_any_order_loses_nothing() {
    let all = surface(&mut crate::test_env::app());
    let mut app = crate::test_env::app();
    for id in ids() {
        let _ = app.switch_module(id, false);
    }
    assert!(ids().iter().all(|id| !app.modules.is_enabled(id)));
    let none = surface(&mut app);
    let dir = TempDir::new();
    let mut start = app_started_with(&ids(), &dir);
    let start = surface(&mut start);
    assert_eq!(
        (start.minus(&none), none.minus(&start)),
        (Vec::<String>::new(), Vec::<String>::new()),
        "all off at the start and at run time"
    );
    for id in ids().into_iter().rev() {
        let _ = app.switch_module(id, true);
    }
    let back = surface(&mut app);
    assert_eq!(
        (all.minus(&back), back.minus(&all)),
        (Vec::<String>::new(), Vec::<String>::new())
    );
    let _ = key_command;
}

/// Every page of the settings and the window itself build while `off` modules are off, in both
/// languages, and a page of a module that is off is not the one shown.
fn builds_without(off: &[&str]) {
    let _reset = super::probe::ResetLanguage;
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
        crate::i18n::set_language(lang);
        let mut app = crate::test_env::app();
        for id in off {
            let _ = app.switch_module(id, false);
        }
        app.open_settings();
        let _ = app.view();
        for category in crate::settings_ui::Category::ALL {
            let _ = app.update(crate::Message::Settings(
                crate::settings_ui::Message::Select(category),
            ));
            let shown = app.settings_dialog.as_ref().unwrap().category;
            assert!(
                app.settings_dialog.as_ref().unwrap().page_on(shown),
                "{off:?}: {category:?} showed {shown:?}"
            );
            let _ = app.view();
        }
    }
}

#[test]
fn the_window_and_every_settings_page_build_with_a_module_off_and_with_all_off() {
    for id in ids() {
        builds_without(&[id]);
    }
    builds_without(&ids());
}

/// A `modules.toml` that is not a file of text starts the defaults, whatever it is, and a later
/// switch writes a good file.
#[test]
fn a_modules_toml_of_any_shape_starts_the_defaults_and_the_next_switch_writes_a_good_one() {
    use std::os::unix::fs::symlink;
    type Make = fn(&std::path::Path);
    let cases: [(&str, Make); 5] = [
        ("too large", |p| {
            let mut text = String::from("version = 1\n[modules]\n");
            text.push_str(&"# padding\n".repeat(8000));
            std::fs::write(p, text).unwrap();
        }),
        ("not UTF-8", |p| {
            std::fs::write(p, b"version = 1\n\xff\xfe\n").unwrap()
        }),
        ("a folder", |p| std::fs::create_dir(p).unwrap()),
        ("a link to nowhere", |p| {
            symlink("/nonexistent/modules", p).unwrap()
        }),
        ("a link to a device", |p| symlink("/dev/zero", p).unwrap()),
    ];
    for (name, make) in cases {
        let dir = TempDir::new();
        let folder = dir.join("patina");
        std::fs::create_dir_all(&folder).unwrap();
        make(&folder.join("modules.toml"));
        let mut app = crate::test_env::app_with_config(dir.path());
        assert!(
            BUILTINS
                .iter()
                .all(|b| app.modules.is_enabled(b.id) == b.default_on),
            "{name}: the defaults"
        );
        let _ = app.switch_module("clipboard", false);
        let text = std::fs::read_to_string(folder.join("modules.toml"));
        assert!(
            text.as_deref()
                .is_ok_and(|t| t.contains("\"clipboard\" = false")),
            "{name}: {text:?}"
        );
        let again = crate::test_env::app_with_config(dir.path());
        assert!(!again.modules.is_enabled("clipboard"), "{name}");
    }
}

/// The user's own shortcut of a command of a module: while the module is off the key reaches the
/// program, once it is on again the shortcut works as before.
#[test]
fn a_shortcut_of_the_user_follows_the_module_it_belongs_to() {
    use iced::keyboard::key::Named;
    use iced::keyboard::Key;
    let key = Key::Named(Named::F9);
    let mut live = 0;
    for builtin in BUILTINS {
        let Some(command) = builtin.manifest().contributes.commands.first().cloned() else {
            continue;
        };
        let mut app = crate::test_env::app();
        let chord = crate::keymap::Chord::parse("ctrl+shift+alt+f9").unwrap();
        app.keymap.set_id(command.id.as_str(), chord).unwrap();
        // Where the command applies is not what is asked here: its `when` may be false.
        let runs = |app: &App| {
            app.key_command(&key, super::probe::CSA, None)
                .map(|(id, _)| id)
        };
        let before = runs(&app);
        live += usize::from(before.is_some());
        let _ = app.switch_module(builtin.id, false);
        assert_eq!(runs(&app), None, "{}: {} while off", builtin.id, command.id);
        let _ = app.switch_module(builtin.id, true);
        assert_eq!(runs(&app), before, "{}: {} back on", builtin.id, command.id);
        assert!(
            app.keymap.chord_of(command.id.as_str()).is_some(),
            "{}: the chord was lost",
            builtin.id
        );
    }
    assert!(
        live >= 6,
        "only {live} of the shortcuts ran a command at all"
    );
}
