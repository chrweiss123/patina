// SPDX-License-Identifier: GPL-3.0-or-later
//! The modules: the built-in list, switching on and off in the app (commands, shortcuts, palette,
//! menu, settings, background work), dependants, the file `modules.toml` and the texts in both
//! languages. The clipboard module is the one that has moved into its folder.

use iced::keyboard::{Key, Modifiers};
use patina_commands::{Caller, Executor, RunError};
use patina_ids::{CommandId, ModuleId, MsgRef};
use patina_modules::{Kind, ModuleManifest};

use super::*;
use crate::commands_facts::MODULES;
use crate::i18n::{self, Lang};
use crate::keymap::Keymap;
use crate::settings_ui::{self, Category};
use crate::test_dir::TempDir;
use crate::view::ViewEvent;

fn app() -> App {
    crate::test_env::app()
}

fn id(text: &str) -> CommandId {
    CommandId(text.to_owned())
}

fn module_id(text: &str) -> ModuleId {
    ModuleId(text.to_owned())
}

/// Puts the language back at the end of a test that sets another.
struct ResetLanguage;
impl Drop for ResetLanguage {
    fn drop(&mut self) {
        i18n::set_language(Lang::En);
    }
}

fn palette_ids(app: &App) -> Vec<String> {
    crate::palette_entries::build(&app.palette_snapshot())
        .into_iter()
        .map(|entry| entry.id)
        .collect()
}

/// The menu a right click opens.
fn right_click(app: &mut App) -> crate::menu::State {
    let pane = app.focused().id;
    let _ = app.update(crate::Message::View(
        pane,
        ViewEvent::ContextMenu {
            position: iced::Point::new(10.0, 20.0),
            block: None,
        },
    ));
    app.w.menu.take().expect("the menu opens")
}

/// What the rows of the menu send.
fn menu_rows(app: &App, state: &crate::menu::State) -> Vec<crate::menu::Message> {
    crate::menu::choices(state, &app.keymap)
        .into_iter()
        .flatten()
        .collect()
}

fn shortcut() -> (Key, Modifiers) {
    (
        Key::Character("v".into()),
        Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
    )
}

fn settings_has_clipboard_row(app: &mut App) -> bool {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    let row = dialog
        .schema
        .item("terminal.clipboard_history_minutes")
        .is_some();
    let section = dialog.schema.sections.iter().any(|s| s.id == "clipboard");
    assert_eq!(row, section, "the section and its row come and go together");
    row
}

#[test]
fn the_builtin_modules_are_the_planned_ones_and_all_register_with_their_texts() {
    let modules = ModulesApp::open(None);
    let mut ids: Vec<&str> = BUILTINS.iter().map(|b| b.id).collect();
    ids.sort_unstable();
    let mut listed: Vec<&str> = MODULES.to_vec();
    listed.sort_unstable();
    assert_eq!(
        ids, listed,
        "commands_facts::MODULES lists the built-in modules"
    );
    for builtin in BUILTINS {
        let id = builtin.module_id();
        let manifest = modules
            .registry()
            .manifest(&id)
            .unwrap_or_else(|| panic!("{id} did not register"));
        assert_eq!(manifest.kind, Kind::Builtin);
        assert!(modules.is_enabled(builtin.id) == builtin.default_on, "{id}");
        for lang in [Lang::En, Lang::De] {
            for msg in [
                "module-title",
                "module-summary",
                "module-short",
                "module-adds",
            ] {
                let text = modules.text(lang, &id, &MsgRef::new(msg));
                assert_ne!(text, msg, "{id}: {msg} in {lang:?}");
                assert!(!text.is_empty());
            }
        }
        // The two languages have the same messages.
        let missing = modules
            .catalog
            .missing(&id, &patina_fluent::Locale::new("de"));
        assert!(missing.is_empty(), "{id}: {missing:?} missing in de");
        assert!(
            builtin.needs.iter().all(|n| ids.contains(n)),
            "{id} needs a module that does not exist"
        );
    }
    // Every command of the table belongs to the core or to one of them.
    for row in crate::commands_table::ROWS {
        assert!(
            row.owner == "core" || modules.registry().manifest(&module_id(row.owner)).is_some(),
            "{}: {}",
            row.id,
            row.owner
        );
    }
}

/// The files of the modules are parsed when first asked for (`Catalog::add_static`), which hides
/// a file that does not parse: here every one is added at once, and must be accepted.
#[test]
fn every_builtin_file_parses_and_is_the_same_as_its_lazy_texts() {
    let modules = ModulesApp::open(None);
    for builtin in BUILTINS {
        let id = builtin.module_id();
        let mut eager = patina_fluent::Catalog::new(patina_fluent::Locale::new("en"));
        for (tag, ftl) in [("en", builtin.en), ("de", builtin.de)] {
            if let Err(errors) = eager.add(&id, &patina_fluent::Locale::new(tag), ftl) {
                panic!("{id}: {tag}.ftl: {errors:?}");
            }
        }
        for msg in ["module-title", "module-summary"] {
            for tag in ["en", "de"] {
                let locale = patina_fluent::Locale::new(tag);
                let args = patina_fluent::Args::new();
                assert_eq!(
                    modules.catalog.tr(&locale, &id, msg, &args),
                    eager.tr(&locale, &id, msg, &args),
                    "{id} {tag} {msg}"
                );
            }
        }
    }
}

#[test]
fn the_keymap_of_the_modules_that_are_on_has_every_command_of_the_table_and_the_modules_own() {
    let modules = ModulesApp::open(None);
    let mut keymap = Keymap::default();
    let problems = modules.apply(&mut keymap);
    assert!(problems.is_empty(), "{problems:?}");
    let table = Keymap::default();
    for command in table.ids() {
        assert!(keymap.ids().contains(command), "{command} is gone");
        assert_eq!(
            keymap.chord_of(command.as_str()),
            table.chord_of(command.as_str())
        );
    }
    assert!(keymap.ids().contains(&id("clipboard.history")));
    assert_eq!(
        keymap.label_of("clipboard.history"),
        "Ctrl+Shift+Alt+V",
        "the chord of 2.x did not change"
    );
    assert_eq!(keymap.title_of("clipboard.history"), "Clipboard history…");
    assert!(!keymap.has_conflicts());
}

#[test]
fn switching_the_clipboard_module_off_removes_it_everywhere_and_on_brings_it_back() {
    let mut app = app();
    app.settings.terminal.clipboard_history_minutes = 30;
    let (key, mods) = shortcut();
    let _ = app.copy_to_clipboard("df -h".to_owned());
    assert_eq!(app.clips.borrow().entries().count(), 1);
    // On: the command, the shortcut, the palette entry, the menu entry and the setting.
    assert!(palette_ids(&app).contains(&"cmd:clipboard.history".to_owned()));
    assert_eq!(
        app.key_command(&key, mods, None).map(|(id, _)| id),
        Some(id("clipboard.history"))
    );
    let state = right_click(&mut app);
    // The clipboard's entry, then the core's "Customise the window".
    assert_eq!(state.module_entries, 2);
    assert_eq!(app.w.menu_modules[0].label, "Clipboard history…");
    assert_eq!(app.w.menu_modules[1].command.as_str(), "ui.customize");
    assert!(menu_rows(&app, &state).contains(&crate::menu::Message::Module(0)));
    assert!(settings_has_clipboard_row(&mut app));
    app.settings_dialog = None;

    let _ = app.switch_module("clipboard", false);
    // Nothing of it is left.
    assert!(!app.modules.is_enabled("clipboard"));
    let ctx = app.command_context(false);
    assert!(matches!(
        app.keymap
            .registry()
            .resolve(&id("clipboard.history"), &ctx),
        Err(RunError::Disabled(_))
    ));
    assert!(!palette_ids(&app).contains(&"cmd:clipboard.history".to_owned()));
    assert_eq!(
        app.key_command(&key, mods, None),
        None,
        "the key reaches the program"
    );
    let state = right_click(&mut app);
    assert_eq!(state.module_entries, 1, "only the core's entry is left");
    assert_eq!(app.w.menu_modules[0].command.as_str(), "ui.customize");
    assert!(!app
        .w
        .menu_modules
        .iter()
        .any(|entry| entry.command.as_str() == "clipboard.history"));
    assert!(!settings_has_clipboard_row(&mut app));
    app.settings_dialog = None;
    let result = app.run_command_with(
        &id("clipboard.history"),
        &patina_commands::Args::new(),
        &Caller::User,
        &crate::command_rights::CommandRights,
    );
    assert!(matches!(result, Err(RunError::Disabled(_))), "{result:?}");
    assert_eq!(
        app.w.toast.as_ref().map(|t| t.text.as_str()),
        Some("Clipboard history is off."),
        "the user is told"
    );
    // Its background work stopped: what was kept is gone and nothing new is kept.
    assert_eq!(app.clips.borrow().entries().count(), 0);
    let _ = app.copy_to_clipboard("uptime".to_owned());
    assert_eq!(app.clips.borrow().entries().count(), 0);
    // The setting stays where it was stored.
    assert_eq!(app.settings.terminal.clipboard_history_minutes, 30);
    assert_eq!(
        ctx.get("module.clipboard.enabled"),
        Some(&patina_when::Value::Bool(false))
    );
    assert_eq!(
        ctx.get("module.ai.enabled"),
        Some(&patina_when::Value::Bool(true)),
        "the others are untouched"
    );

    let _ = app.switch_module("clipboard", true);
    assert!(app.modules.is_enabled("clipboard"));
    assert!(palette_ids(&app).contains(&"cmd:clipboard.history".to_owned()));
    assert_eq!(
        app.key_command(&key, mods, None).map(|(id, _)| id),
        Some(id("clipboard.history"))
    );
    assert_eq!(right_click(&mut app).module_entries, 2);
    assert!(settings_has_clipboard_row(&mut app));
    assert_eq!(app.settings.terminal.clipboard_history_minutes, 30);
    let _ = app.copy_to_clipboard("uptime".to_owned());
    assert_eq!(app.clips.borrow().entries().count(), 1, "capturing again");
}

#[test]
fn an_open_settings_window_follows_the_switch() {
    let mut app = app();
    app.open_settings();
    let has = |app: &App| {
        app.settings_dialog
            .as_ref()
            .unwrap()
            .schema
            .item("terminal.clipboard_history_minutes")
            .is_some()
    };
    assert!(has(&app));
    let _ = app.switch_module("clipboard", false);
    assert!(!has(&app), "the row went while the window is open");
    assert!(
        !app.settings_dialog
            .as_ref()
            .unwrap()
            .modules
            .rows
            .iter()
            .find(|r| r.id == "clipboard")
            .unwrap()
            .on
    );
    let _ = app.switch_module("clipboard", true);
    assert!(has(&app));
}

#[test]
fn the_hits_of_a_search_that_is_shown_follow_the_switch() {
    let mut app = app();
    app.open_settings();
    let search = |app: &mut App| {
        let settings = app.settings.clone();
        let dialog = app.settings_dialog.as_mut().unwrap();
        let _ = dialog.update(
            settings_ui::Message::SearchInput("clipboard history".to_owned()),
            &settings,
            &Keymap::default(),
        );
    };
    let hit = |app: &App| {
        app.settings_dialog
            .as_ref()
            .unwrap()
            .hit_labels()
            .contains(&"Clipboard history")
    };
    search(&mut app);
    assert!(hit(&app), "the setting of the module is found");
    let _ = app.switch_module("clipboard", false);
    assert!(!hit(&app), "the hit of a module that went off goes with it");
    let _ = app.switch_module("clipboard", true);
    assert!(hit(&app), "and comes back with it");
}

/// A plugin module that needs `needs`.
fn plugin_module(name: &str, needs: &[&str]) -> ModuleManifest {
    ModuleManifest {
        id: module_id(&format!("plugin.{name}")),
        title: MsgRef::new("module-title"),
        summary: MsgRef::new("module-summary"),
        default_on: false,
        contributes: patina_docks::Contributions::default(),
        needs: needs.iter().map(|n| module_id(n)).collect(),
        kind: Kind::Plugin,
    }
}

#[test]
fn a_module_that_needs_another_goes_off_with_it_and_the_user_is_told() {
    let mut app = app();
    app.modules
        .registry_mut()
        .add(plugin_module("depends", &["clipboard"]))
        .unwrap();
    app.modules
        .catalog_mut()
        .add(
            &module_id("plugin.depends"),
            &patina_fluent::Locale::new("en"),
            "module-title = Depends\nmodule-summary = Needs the clipboard.\n",
        )
        .unwrap();
    let _ = app.switch_module("plugin.depends", true);
    assert!(app.modules.is_enabled("plugin.depends"));
    assert_eq!(
        app.modules.dependants("clipboard"),
        [module_id("plugin.depends")]
    );
    // The page knows who goes with it.
    app.open_settings();
    let row = |app: &App, id: &str| {
        app.settings_dialog
            .as_ref()
            .unwrap()
            .modules
            .rows
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(row(&app, "clipboard").dependants.len(), 1);
    assert!(row(&app, "plugin.depends").plugin);
    // Off with the module it needs: both go, the toast names both.
    let _ = app.switch_module("clipboard", false);
    assert!(!app.modules.is_enabled("clipboard"));
    assert!(!app.modules.is_enabled("plugin.depends"));
    let toast = app.w.toast.as_ref().unwrap().text.clone();
    assert_eq!(toast, "Clipboard history is off, and so are: Depends.");
    // Not on again before what it needs is.
    let _ = app.switch_module("plugin.depends", true);
    assert!(!app.modules.is_enabled("plugin.depends"));
    assert_eq!(
        app.w.toast.as_ref().unwrap().text,
        "Switch on first: Clipboard history."
    );
    let _ = app.switch_module("clipboard", true);
    assert!(
        !app.modules.is_enabled("plugin.depends"),
        "nothing is switched on by itself"
    );
    let _ = app.switch_module("plugin.depends", true);
    assert!(app.modules.is_enabled("plugin.depends"));
    // An unknown module is told, nothing happens.
    let _ = app.switch_module("no.such", true);
    assert_eq!(
        app.w.toast.as_ref().unwrap().text,
        "There is no such module."
    );
}

#[test]
fn the_modules_page_asks_before_it_switches_off_what_others_need() {
    use super::page::{Msg, Request, State};
    let mut modules = ModulesApp::open(None);
    modules
        .registry_mut()
        .add(plugin_module("depends", &["clipboard"]))
        .unwrap();
    let _ = modules.switch("plugin.depends", true).unwrap();
    let mut page = State::default();
    page.set_rows(modules.rows());
    // Nothing depends on a module that has no dependants: it goes without asking.
    assert_eq!(
        page.update(Msg::Switch("ai".into(), false)),
        Some(Request::Switch {
            id: "ai".into(),
            on: false
        })
    );
    // With dependants it asks first, and only the answer switches.
    assert_eq!(page.update(Msg::Switch("clipboard".into(), false)), None);
    assert_eq!(page.asking.as_deref(), Some("clipboard"));
    assert_eq!(page.update(Msg::Cancel), None);
    assert_eq!(page.asking, None);
    assert_eq!(page.update(Msg::Confirm), None, "no question, no switch");
    let _ = page.update(Msg::Switch("clipboard".into(), false));
    assert_eq!(
        page.update(Msg::Confirm),
        Some(Request::Switch {
            id: "clipboard".into(),
            on: false
        })
    );
    // Switching on never asks.
    assert!(page.update(Msg::Switch("ai".into(), true)).is_some());
    // The question ends when its module is gone from the list of the modules that are on.
    let _ = page.update(Msg::Switch("clipboard".into(), false));
    let _ = modules.switch("clipboard", false).unwrap();
    page.set_rows(modules.rows());
    assert_eq!(page.asking, None);
}

#[test]
fn the_modules_page_lists_every_module_and_builds_in_both_languages() {
    let _reset = ResetLanguage;
    let mut app = app();
    app.open_settings();
    let mut dialog = settings_ui::State::new();
    dialog.modules.set_rows(app.modules.rows());
    dialog.category = Category::Modules;
    assert_eq!(dialog.modules.rows.len(), BUILTINS.len());
    for lang in [Lang::En, Lang::De] {
        i18n::set_language(lang);
        let recorded = dialog.rebuild_recorded(&app.settings, &app.keymap);
        for builtin in BUILTINS {
            let title = app.modules.title_of(&builtin.module_id());
            assert!(
                recorded.iter().any(|r| r.label == title),
                "{lang:?}: the page lists {title}"
            );
        }
    }
    i18n::set_language(Lang::De);
    assert_eq!(
        dialog
            .modules
            .rows
            .iter()
            .find(|r| r.id == "clipboard")
            .map(|r| r.title.clone()),
        Some([
            "Clipboard history".to_owned(),
            "Zwischenablage-Verlauf".to_owned()
        ])
    );
}

#[test]
fn german_texts_of_a_module_come_from_its_own_catalogue() {
    let _reset = ResetLanguage;
    let mut app = app();
    i18n::set_language(Lang::De);
    assert_eq!(
        app.keymap.title_of("clipboard.history"),
        "Zwischenablage-Verlauf …"
    );
    let entries = crate::palette_entries::build(&app.palette_snapshot());
    let entry = entries
        .iter()
        .find(|e| e.id == "cmd:clipboard.history")
        .expect("the palette entry");
    assert_eq!(entry.title, "Zwischenablage-Verlauf …");
    assert_eq!(
        entry.alt_title.as_deref(),
        Some("Clipboard history…"),
        "found by either language"
    );
    let _ = right_click(&mut app);
    assert_eq!(app.w.menu_modules[0].label, "Zwischenablage-Verlauf …");
    assert_eq!(app.w.menu_modules[1].label, "Fenster anpassen");
    let _ = app.switch_module("clipboard", false);
    assert_eq!(
        app.w.toast.as_ref().unwrap().text,
        "Zwischenablage-Verlauf ist ausgeschaltet."
    );
}

#[test]
fn the_choice_is_kept_in_modules_toml_and_read_back_at_the_next_start() {
    let dir = TempDir::new();
    let file = dir.path().join("patina").join("modules.toml");
    let mut app = crate::test_env::app_with_config(dir.path());
    assert!(app.modules.notices().is_empty());
    let _ = app.switch_module("clipboard", false);
    let text = std::fs::read_to_string(&file).expect("the choice is written");
    assert!(text.contains("\"clipboard\" = false"), "{text}");
    assert!(
        !text.contains("\"ai\""),
        "only what differs from the default: {text}"
    );
    // The next start: off from the first moment, keymap and all.
    let again = crate::test_env::app_with_config(dir.path());
    assert!(!again.modules.is_enabled("clipboard"));
    assert!(again.modules.is_enabled("ai"));
    let ctx = again.command_context(false);
    assert!(matches!(
        again
            .keymap
            .registry()
            .resolve(&id("clipboard.history"), &ctx),
        Err(RunError::Disabled(_)) | Err(RunError::Unknown(_))
    ));
    assert!(!palette_ids(&again).contains(&"cmd:clipboard.history".to_owned()));
    // On again: back to the default, the entry leaves the file.
    let _ = app.switch_module("clipboard", true);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("clipboard"), "{text}");
}

#[test]
fn a_hostile_modules_file_starts_the_defaults_and_is_kept_aside() {
    for (bad, notice) in [
        ("version = 9\n", true),
        ("this is not toml at all\n", true),
        ("version = 1\n[modules]\n\"clipboard\" = [\n", true),
    ] {
        let dir = TempDir::new();
        let file = dir.path().join("patina").join("modules.toml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bad).unwrap();
        let app = crate::test_env::app_with_config(dir.path());
        assert!(BUILTINS
            .iter()
            .all(|b| app.modules.is_enabled(b.id) == b.default_on));
        assert_eq!(!app.modules.notices().is_empty(), notice, "{bad:?}");
        assert!(dir
            .path()
            .join("patina")
            .join("modules.toml.broken")
            .exists());
        assert!(!file.exists());
    }
    // Single entries that are wrong are dropped and counted; the rest holds.
    let dir = TempDir::new();
    let file = dir.path().join("patina").join("modules.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "version = 1\n[modules]\n\"clipboard\" = false\n\"No Such\" = true\n\"ai\" = \"yes\"\n",
    )
    .unwrap();
    let app = crate::test_env::app_with_config(dir.path());
    assert!(!app.modules.is_enabled("clipboard"));
    assert!(app.modules.is_enabled("ai"));
    assert_eq!(app.modules.notices().len(), 1);
    // A module that is wanted on but needs one that is off stays off, and says so.
    let mut modules = ModulesApp::open(None);
    modules
        .registry_mut()
        .add(plugin_module("late", &["clipboard"]))
        .unwrap();
    modules.choices.insert("plugin.late".to_owned(), true);
    modules.choices.insert("clipboard".to_owned(), false);
    modules.apply_choices();
    assert!(!modules.is_enabled("plugin.late"));
    assert_eq!(modules.notices().len(), 1);
}

#[test]
fn a_plugin_choice_survives_while_the_plugin_is_not_loaded() {
    let dir = TempDir::new();
    let file = dir.path().join("modules.toml");
    std::fs::write(
        &file,
        "version = 1\n[modules]\n\"plugin.alarm\" = true\n\"clipboard\" = false\n",
    )
    .unwrap();
    let mut modules = ModulesApp::open(Some(file.clone()));
    assert!(!modules.is_enabled("clipboard"));
    // Switching another module writes the file; the line of the plugin that is not here stays.
    let _ = modules.switch("ai", false).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"plugin.alarm\" = true"), "{text}");
    assert!(
        text.contains("\"ai\" = false") && text.contains("\"clipboard\" = false"),
        "{text}"
    );
    // The plugin comes later: its choice applies.
    modules
        .registry_mut()
        .add(plugin_module("alarm", &[]))
        .unwrap();
    modules.apply_choices();
    assert!(modules.is_enabled("plugin.alarm"));
}

#[test]
fn the_menu_entries_of_a_module_that_is_off_leave_the_context_menu() {
    let mut app = app();
    let state = right_click(&mut app);
    let ask_ai = crate::menu::Message::AskAi(app.focused().id);
    // The AI entry only shows with a selection and an AI that is set up; the id-based hiding
    // is what counts: the entry `ai.ask` is hidden by the module being off.
    assert!(!state.hidden.hides("ai.ask"));
    let _ = app.switch_module("ai", false);
    let state = right_click(&mut app);
    assert!(state.hidden.hides("ai.ask"));
    assert!(state.hidden.hides("ai.level"));
    assert!(
        !state.hidden.hides("pane.split.down"),
        "the core's entries stay"
    );
    assert!(!menu_rows(&app, &state).contains(&ask_ai));
    let _ = app.switch_module("ai", true);
    assert!(!right_click(&mut app).hidden.hides("ai.ask"));
}

#[test]
fn a_module_command_is_one_command_for_the_executor_too() {
    let mut app = app();
    let _ = app.switch_module("clipboard", false);
    let result = app.execute(
        &id("clipboard.history"),
        &patina_commands::Args::new(),
        Caller::User,
    );
    assert!(matches!(result, Err(RunError::Disabled(_))), "{result:?}");
    let _ = app.switch_module("clipboard", true);
    let result = app.execute(
        &id("clipboard.history"),
        &patina_commands::Args::new(),
        Caller::User,
    );
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn the_preview_module_goes_off_with_its_commands_its_settings_and_its_views() {
    let mut app = app();
    assert!(app.preview_enabled());
    assert!(palette_ids(&app).contains(&"cmd:preview.open".to_owned()));
    assert!(settings_has_section(&mut app, "preview"));
    app.settings_dialog = None;
    let _ = app.switch_module("preview", false);
    assert!(!app.preview_enabled());
    assert!(palette_ids(&app)
        .iter()
        .all(|id| !id.starts_with("cmd:preview.")));
    assert!(!settings_has_section(&mut app, "preview"));
    app.settings_dialog = None;
    let result = app.run_command_with(
        &id("preview.open"),
        &patina_commands::Args::new(),
        &Caller::User,
        &crate::command_rights::CommandRights,
    );
    assert!(matches!(result, Err(RunError::Disabled(_))), "{result:?}");
    let _ = app.switch_module("preview", true);
    assert!(palette_ids(&app).contains(&"cmd:preview.open".to_owned()));
}

fn settings_has_section(app: &mut App, section: &str) -> bool {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    dialog.schema.sections.iter().any(|s| s.id == section)
}

#[test]
fn the_commands_page_lists_exactly_the_commands_of_the_registry() {
    let modules = ModulesApp::open(None);
    let mut keymap = crate::keymap::Keymap::default();
    assert!(modules.apply(&mut keymap).is_empty());
    let want: Vec<String> = keymap
        .ids()
        .iter()
        .map(|id| {
            let id = id.as_str();
            let owner = keymap.registry().get(&patina_ids::CommandId(id.to_owned()));
            let title = match crate::commands_table::row_of(id) {
                Some(row) => row.english.to_owned(),
                None => keymap.module_title(id, crate::i18n::Lang::En).unwrap(),
            };
            let chord = keymap
                .chord_of(id)
                .map(|chord| format!("`{chord}`"))
                .unwrap_or_default();
            let owner = owner.expect("registered").owner.as_str().to_owned();
            format!("| `{id}` | {title} | {chord} | `{owner}` |")
        })
        .collect();
    let page = include_str!("../../docs/commands.md");
    let section = page
        .split("\n## ")
        .find(|part| part.starts_with("All commands"))
        .expect("the section All commands");
    let have: Vec<&str> = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    assert_eq!(have, want, "docs/commands.md, section All commands");
}

#[test]
fn a_mistyped_when_hides_the_command() {
    use patina_when::Context;
    let ctx = Context::default();
    let good = command("clipboard", "clipboard.x", "commands.invoke", "", false);
    assert!(good.when.eval(&ctx), "no expression: everywhere");
    for typo in ["pane.is_ssh &&", "focus ==", "(a", "a b"] {
        let c = command("clipboard", "clipboard.x", "commands.invoke", typo, false);
        assert!(!c.when.eval(&ctx), "{typo}");
        let mut ctx = Context::default();
        ctx.set("pane.is_ssh", patina_when::Value::Bool(true));
        ctx.set("focus", patina_when::Value::Text("terminal".into()));
        assert!(!c.when.eval(&ctx), "{typo}: also with everything set");
    }
}
