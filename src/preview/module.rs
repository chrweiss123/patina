// SPDX-License-Identifier: GPL-3.0-or-later
//! The module `preview`: what the file preview adds at the dock points, as data. One function,
//! [`manifest`], is the whole registration; the app adds it to its module registry
//! (`Registry::add`) and the commands, bindings, settings and menu entries of an enabled
//! module follow from it (`apply_commands`, `schema_of`).
//!
//! Switched off, the module adds nothing: no command in the palette, no shortcut, no menu entry,
//! no settings page. A pane that is already open keeps its place and its path (it shows the
//! placeholder of an unknown pane type until the module is on again).

use patina_commands::{ArgKind, ArgSpec, Binding, Chord, Command, Source};
use patina_docks::{Contributions, MenuGroup, MenuItem, PaneType};
use patina_ids::{CommandId, ModuleId, MsgRef, PaneKind};
use patina_modules::{Kind, ModuleManifest};
use patina_settings::{Item, Kind as SettingKind, Section, Value};
use patina_when::When;

pub const ID: &str = "preview";
/// The `Leaf.kind` of a preview pane.
pub const PANE_KIND: &str = "preview";
/// The settings keys.
pub const SETTING_MAX_MIB: &str = "preview.max_size_mib";
pub const SETTING_FOLLOW: &str = "preview.follow";
pub const SETTING_WRAP: &str = "preview.wrap";
/// The context keys the entries below read (the app sets them).
const IN_PREVIEW: &str = "pane.kind == \"preview\"";
const PATH_SELECTED: &str = "selection.is_path";

pub const EN: &str = include_str!("locales/en.ftl");
pub const DE: &str = include_str!("locales/de.ftl");

fn when(s: &str) -> When {
    When::parse(s).expect("a fixed expression")
}

fn command(name: &str, msg: &str, scope: &str) -> Command {
    let mut c = Command::new(&format!("preview.{name}"), ID, msg, "preview").expect("fixed ids");
    c.when = when(scope);
    c
}

fn bind(chord: &str, name: &str, scope: &str) -> Binding {
    let mut b = Binding::new(
        Chord::parse(chord).expect("a fixed chord"),
        CommandId(format!("preview.{name}")),
        Source::Default,
    );
    b.when = when(scope);
    b
}

pub fn manifest() -> ModuleManifest {
    let mut open = command("open", "cmd-open", "");
    open.args = vec![ArgSpec::new(
        "path",
        MsgRef::new("cmd-open-path"),
        ArgKind::Text { max_len: 4096 },
    )
    .optional()];
    let commands = vec![
        open,
        command("reload", "cmd-reload", IN_PREVIEW),
        command("find", "cmd-find", IN_PREVIEW),
        command("copy", "cmd-copy", IN_PREVIEW),
        command("source", "cmd-source", IN_PREVIEW),
        command("wrap", "cmd-wrap", IN_PREVIEW),
        command("follow", "cmd-follow", IN_PREVIEW),
    ];
    // The same chords as the terminal's (copy, find) apply in the other kind of pane only; a
    // focused preview pane also takes Ctrl+F, Ctrl+C and Ctrl+R itself (`State::key`).
    let bindings = vec![
        bind("ctrl+shift+f", "find", IN_PREVIEW),
        bind("ctrl+shift+c", "copy", IN_PREVIEW),
        bind("ctrl+shift+r", "reload", IN_PREVIEW),
    ];
    let settings = Section::new("preview", ID, "settings-title", 60)
        .item(
            Item::new(
                SETTING_MAX_MIB,
                "setting-max-size",
                SettingKind::Int {
                    min: 1,
                    max: 8,
                    step: 1,
                },
                Value::Int(8),
            )
            .help("setting-max-size-help"),
        )
        .item(
            Item::new(
                SETTING_FOLLOW,
                "setting-follow",
                SettingKind::Bool,
                Value::Bool(false),
            )
            .help("setting-follow-help"),
        )
        .item(
            Item::new(
                SETTING_WRAP,
                "setting-wrap",
                SettingKind::Bool,
                Value::Bool(false),
            )
            .help("setting-wrap-help"),
        );
    ModuleManifest {
        id: ModuleId(ID.into()),
        title: MsgRef::new("module-title"),
        summary: MsgRef::new("module-summary"),
        default_on: true,
        contributes: Contributions {
            pane_types: vec![PaneType {
                kind: PaneKind(PANE_KIND.into()),
                title: MsgRef::new("pane-title"),
                embeds_terminal: false,
                opens_with: Some(CommandId("preview.open".into())),
            }],
            commands,
            bindings,
            menu: vec![MenuItem {
                id: "preview-path".into(),
                title: MsgRef::new("menu-preview"),
                command: CommandId("preview.open".into()),
                applies: when(PATH_SELECTED),
                group: MenuGroup::Selection,
            }],
            settings: vec![settings],
            ..Contributions::default()
        },
        needs: Vec::new(),
        kind: Kind::Builtin,
    }
}

/// The settings as the module's code reads them.
pub fn settings_of(max_mib: i64, follow: bool, wrap: bool) -> super::view::Settings {
    super::view::Settings {
        max_bytes: (max_mib.clamp(1, 8) as usize) << 20,
        follow,
        wrap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_commands::{Keymap, Registry as Commands};
    use patina_fluent::{Catalog, Locale};
    use patina_modules::Registry;

    fn registry() -> Registry {
        let mut r = Registry::new(Box::new(|_, _| true));
        r.add(manifest()).expect("the manifest is valid");
        r.enable_defaults();
        r
    }

    #[test]
    fn the_manifest_is_valid_and_its_texts_exist_in_both_languages() {
        let mut catalog = Catalog::new(Locale::new("en"));
        let id = ModuleId(ID.into());
        catalog.add(&id, &Locale::new("en"), EN).expect("en.ftl");
        catalog.add(&id, &Locale::new("de"), DE).expect("de.ftl");
        assert_eq!(
            catalog.missing(&id, &Locale::new("de")),
            Vec::<String>::new()
        );
        // every message id the manifest names is in the catalogue
        let m = manifest();
        let c = &m.contributes;
        let mut ids: Vec<String> = vec![m.title.0.clone(), m.summary.0.clone()];
        ids.extend(c.pane_types.iter().map(|p| p.title.0.clone()));
        for cmd in &c.commands {
            ids.push(cmd.title.0.clone());
            ids.extend(cmd.args.iter().map(|a| a.title.0.clone()));
        }
        ids.extend(c.menu.iter().map(|x| x.title.0.clone()));
        for s in &c.settings {
            ids.push(s.title.0.clone());
            for i in &s.items {
                ids.push(i.title.0.clone());
                ids.extend(i.help.iter().map(|h| h.0.clone()));
            }
        }
        for i in ids {
            assert!(catalog.has(&id, &i), "missing message {i}");
        }
    }

    #[test]
    fn enabled_the_module_adds_commands_keys_menu_and_settings() {
        let r = registry();
        assert!(r.is_enabled(&ModuleId(ID.into())));
        let active = r.active();
        let mut commands = Commands::new();
        let mut keymap = Keymap::default();
        patina_docks::apply_commands(&active, &mut commands, &mut keymap).expect("no clash");
        for name in ["open", "reload", "find", "copy", "source", "wrap", "follow"] {
            assert!(
                commands
                    .get(&CommandId(format!("preview.{name}")))
                    .is_some(),
                "{name}"
            );
        }
        let schema = patina_docks::schema_of(&active).expect("a sound schema");
        for key in [SETTING_MAX_MIB, SETTING_FOLLOW, SETTING_WRAP] {
            assert!(schema.item(key).is_some(), "{key}");
        }
    }

    #[test]
    fn switched_off_it_adds_nothing() {
        let mut r = registry();
        let mut commands = Commands::new();
        let mut keymap = Keymap::default();
        patina_docks::apply_commands(&r.active(), &mut commands, &mut keymap).unwrap();
        let mut ctx = patina_when::Context::default();
        ctx.set("pane.kind", patina_when::Value::Text("preview".into()));
        assert!(commands
            .visible(&ctx)
            .iter()
            .any(|c| c.id.0 == "preview.find"));
        r.set_enabled(&ModuleId(ID.into()), false).unwrap();
        let active = r.active();
        patina_docks::apply_commands(&active, &mut commands, &mut keymap).unwrap();
        assert!(
            commands.visible(&ctx).iter().all(|c| c.owner.0 != ID),
            "gone from the palette"
        );
        assert!(
            commands.get(&CommandId("preview.open".into())).is_some(),
            "known, but off"
        );
        assert!(
            active.commands.is_empty() && active.pane_types.is_empty() && active.menu.is_empty()
        );
        assert!(patina_docks::schema_of(&active)
            .unwrap()
            .item(SETTING_WRAP)
            .is_none());
    }

    #[test]
    fn the_settings_are_clamped() {
        assert_eq!(settings_of(100, true, false).max_bytes, 8 << 20);
        assert_eq!(settings_of(0, false, true).max_bytes, 1 << 20);
    }
}
