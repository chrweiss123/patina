// SPDX-License-Identifier: GPL-3.0-or-later
//! The core crates together: modules, docks, commands, keymap, settings and rights.

use patina_commands::{
    Args, Binding, Caller, Chord, Command, Keymap, Lookup, Registry as Commands, RunError, Source,
};
use patina_docks::{apply_commands, schema_of, Bar, BarItem, BarLayout, ItemContent, ItemRef};
use patina_docks::{Contributions, DockPoint, SidebarView};
use patina_ids::{CommandId, DockId, ModuleId, MsgRef, PluginId, Right, ViewId};
use patina_modules::{dock_rights, EngineRights, Kind, ModuleManifest, Registry};
use patina_rights::{Engine, Level, Scope, Subject};
use patina_settings::{Item, Kind as SettingKind, Section, Value};
use patina_when::{Context, Value as Ctx, When};
use std::sync::{Arc, Mutex};

fn mid(s: &str) -> ModuleId {
    ModuleId(s.into())
}
fn cid(s: &str) -> CommandId {
    CommandId(s.into())
}
fn chord() -> Chord {
    Chord::parse("ctrl+alt+a").unwrap()
}
fn ctx(focus: &str) -> Context {
    let mut c = Context::default();
    c.set("focus", Ctx::Text(focus.into()));
    c
}

/// A module `name` with one of everything the flow looks at. `right` guards its command.
fn module(name: &str, kind: Kind, right: Option<&str>) -> ModuleManifest {
    let mut open = Command::new(&format!("{name}.open"), name, "open", "alarm").unwrap();
    open.right = right.map(|r| Right(r.into()));
    ModuleManifest {
        id: mid(name),
        title: MsgRef::new("alarm-title"),
        summary: MsgRef::new("alarm-summary"),
        default_on: false,
        contributes: Contributions {
            views: vec![SidebarView {
                id: ViewId(format!("{name}.list")),
                title: MsgRef::new("list"),
                icon: None,
                default_dock: DockId::LEFT,
                min_width: 240.0,
            }],
            commands: vec![open],
            bindings: vec![
                Binding::new(chord(), cid(&format!("{name}.open")), Source::Default)
                    .with_when(When::parse("focus == \"terminal\"").unwrap()),
            ],
            settings: vec![
                Section::new(&format!("{name}.main"), name, "settings", 10).item(Item::new(
                    &format!("{name}.limit"),
                    "limit",
                    SettingKind::Int {
                        min: 1,
                        max: 99,
                        step: 1,
                    },
                    Value::Int(5),
                )),
            ],
            status_items: vec![BarItem {
                id: "count".into(),
                bar: Bar::StatusBar,
                title: MsgRef::new("count"),
                applies: When::always(),
                default_on: true,
                order: 0,
                content: ItemContent::Text(MsgRef::new("count-text")),
            }],
            ..Default::default()
        },
        needs: vec![],
        kind,
    }
}

/// What the app does after every switch.
struct World {
    modules: Registry,
    commands: Commands,
    keymap: Keymap,
}

impl World {
    fn new(modules: Registry) -> Self {
        Self {
            modules,
            commands: Commands::new(),
            keymap: Keymap::new(),
        }
    }
    /// Feeds the active contributions into commands and keymap; returns the settings schema.
    fn sync(&mut self) -> patina_settings::Schema {
        let a = self.modules.active();
        apply_commands(&a, &mut self.commands, &mut self.keymap).unwrap();
        schema_of(&a).unwrap()
    }
    fn offered(&self, focus: &str) -> Vec<String> {
        self.commands
            .visible(&ctx(focus))
            .iter()
            .map(|c| c.id.to_string())
            .collect()
    }
}

#[test]
fn a_module_shows_everywhere_when_on_and_nowhere_when_off() {
    let mut m = Registry::new(Box::new(|_, _| true));
    m.add(module("alarm", Kind::Builtin, None)).unwrap();
    let mut w = World::new(m);
    let item = ItemRef {
        owner: mid("alarm"),
        item: "count".into(),
    };

    // switched off: nothing anywhere
    assert!(w.sync().sections.is_empty());
    assert!(w.offered("terminal").is_empty());
    assert_eq!(w.keymap.lookup(&chord(), &ctx("terminal")), Lookup::None);

    let s = w.modules.set_enabled(&mid("alarm"), true).unwrap();
    assert_eq!(s.switched, vec![mid("alarm")]);
    assert!(!s.diff.is_empty());
    let schema = w.sync();
    let a = w.modules.active();

    // active contributions
    assert_eq!(a.views.len(), 1);
    assert_eq!(a.views[0].value.id, ViewId("alarm.list".into()));
    assert_eq!(a.commands.len(), 1);
    assert_eq!(a.bindings.len(), 1);
    // registry
    assert_eq!(w.offered("terminal"), ["alarm.open"]);
    // keymap: the binding's `when` decides
    assert_eq!(
        w.keymap.lookup(&chord(), &ctx("terminal")),
        Lookup::Run(cid("alarm.open"), Args::new())
    );
    assert_eq!(w.keymap.lookup(&chord(), &ctx("input")), Lookup::None);
    // settings
    assert_eq!(schema.sections.len(), 1);
    assert_eq!(schema.item("alarm.limit").unwrap().default, Value::Int(5));
    // bar layout
    let layout = BarLayout::default().resolve(&a).layout;
    assert_eq!(layout.bar(Bar::StatusBar), &vec![item.clone()]);
    assert_eq!(a.visible_items(Bar::StatusBar, &layout, &ctx("")).len(), 1);

    // switched off: all of it goes, in one step
    let s = w.modules.set_enabled(&mid("alarm"), false).unwrap();
    assert!(!s.diff.removed.is_empty() && s.diff.added.is_empty());
    let schema = w.sync();
    let a = w.modules.active();
    assert!(a.views.is_empty() && a.commands.is_empty() && a.bindings.is_empty());
    assert!(w.offered("terminal").is_empty());
    assert_eq!(w.keymap.lookup(&chord(), &ctx("terminal")), Lookup::None);
    assert!(schema.sections.is_empty() && schema.item("alarm.limit").is_none());
    let layout = BarLayout::default().resolve(&a).layout;
    assert!(layout.bar(Bar::StatusBar).is_empty());
    // the command is still known, but switched off: a caller hears that, not "unknown"
    let err = w
        .commands
        .authorize(
            &cid("alarm.open"),
            &Args::new(),
            &ctx("terminal"),
            &Caller::User,
            &patina_commands::NoRights,
        )
        .unwrap_err();
    assert_eq!(err, RunError::Disabled(cid("alarm.open")));

    // and on again: everything is back, the user's own shortcut survives the round trip
    w.keymap
        .add(Binding::new(
            Chord::parse("ctrl+alt+b").unwrap(),
            cid("alarm.open"),
            Source::User,
        ))
        .unwrap();
    w.modules.set_enabled(&mid("alarm"), true).unwrap();
    w.sync();
    assert_eq!(w.offered("terminal"), ["alarm.open"]);
    assert!(matches!(
        w.keymap
            .lookup(&Chord::parse("ctrl+alt+b").unwrap(), &ctx("input")),
        Lookup::Run(..)
    ));
}

#[test]
fn a_plugin_gets_only_the_dock_points_the_engine_allows() {
    let engine = Arc::new(Mutex::new(Engine::new()));
    let mut m = Registry::new(dock_rights(engine.clone()));
    m.add(module("plugin.alarm", Kind::Plugin, None)).unwrap();
    m.set_enabled(&mid("plugin.alarm"), true).unwrap();
    let mut w = World::new(m);

    // no right yet: the engine would ask, so the module gets no view, command, binding or section
    let schema = w.sync();
    let a = w.modules.active();
    assert!(a.views.is_empty() && a.commands.is_empty() && a.bindings.is_empty());
    assert!(schema.sections.is_empty());
    assert!(w.offered("terminal").is_empty());
    assert!(a
        .denied
        .contains(&(mid("plugin.alarm"), DockPoint::Sidebar)));
    assert_eq!(a.status_items.len(), 0);

    // the user allows the sidebar only
    // the module `plugin.alarm` is the plugin `alarm`
    engine
        .lock()
        .unwrap()
        .grant(
            &Subject::Plugin(PluginId("alarm".into())),
            &Right("dock.sidebar".into()),
            Level::Allow,
            Scope::Session,
        )
        .unwrap();
    let d = w.modules.refresh();
    assert_eq!(d.added.len(), 1);
    assert_eq!(d.added[0].point, DockPoint::Sidebar);
    w.sync();
    let a = w.modules.active();
    assert_eq!(a.views.len(), 1);
    assert!(a.commands.is_empty() && a.bindings.is_empty() && a.status_items.is_empty());
    assert!(w.offered("terminal").is_empty());

    // the command point too: the binding then carries the plugin as its source
    engine
        .lock()
        .unwrap()
        .grant(
            &Subject::Plugin(PluginId("alarm".into())),
            &Right("dock.command".into()),
            Level::Allow,
            Scope::Session,
        )
        .unwrap();
    w.modules.refresh();
    w.sync();
    assert_eq!(w.offered("terminal"), ["plugin.alarm.open"]);
    let sources: Vec<_> = w.keymap.all().iter().map(|b| b.source.clone()).collect();
    assert_eq!(sources, vec![Source::Plugin(PluginId("alarm".into()))]);

    // the user takes it back: the command goes again
    engine.lock().unwrap().revoke(
        &Subject::Plugin(PluginId("alarm".into())).into(),
        &Right("dock.command".into()),
        None,
    );
    w.modules.refresh();
    w.sync();
    assert!(w.offered("terminal").is_empty());
    assert_eq!(w.keymap.lookup(&chord(), &ctx("terminal")), Lookup::None);
}

#[test]
fn a_plugin_runs_a_command_with_a_right_only_when_the_engine_allows_it() {
    let mut m = Registry::new(Box::new(|_, _| true));
    m.add(module("alarm", Kind::Builtin, Some("clipboard.write")))
        .unwrap();
    m.set_enabled(&mid("alarm"), true).unwrap();
    let mut w = World::new(m);
    w.sync();

    let plugin = Caller::Plugin(PluginId("alarm".into()));
    let id = cid("alarm.open");
    let c = ctx("terminal");
    let mut engine = Engine::new();
    let run = |engine: &Engine, caller: &Caller| {
        w.commands
            .authorize(&id, &Args::new(), &c, caller, &EngineRights(engine))
            .map(|c| c.id.clone())
    };

    // a plugin is asked about this right by default: not allowed to run it without the answer
    assert_eq!(
        run(&engine, &plugin),
        Err(RunError::Denied(
            id.clone(),
            Right("clipboard.write".into())
        ))
    );
    // the user needs no right, an AI and a script do
    assert_eq!(run(&engine, &Caller::User), Ok(id.clone()));
    assert!(matches!(
        run(&engine, &Caller::Ai),
        Err(RunError::Denied(..))
    ));
    assert!(matches!(
        run(&engine, &Caller::Script("x".into())),
        Err(RunError::Denied(..))
    ));
    assert!(matches!(
        run(&engine, &Caller::Remote),
        Err(RunError::Denied(..))
    ));

    // the grant is for this plugin only
    engine
        .grant(
            &Subject::Plugin(PluginId("alarm".into())),
            &Right("clipboard.write".into()),
            Level::Allow,
            Scope::Session,
        )
        .unwrap();
    assert_eq!(run(&engine, &plugin), Ok(id.clone()));
    assert!(matches!(
        run(&engine, &Caller::Plugin(PluginId("other".into()))),
        Err(RunError::Denied(..))
    ));
    // Lua of the plugin has grants of its own
    assert!(matches!(
        run(&engine, &Caller::Lua(PluginId("alarm".into()))),
        Err(RunError::Denied(..))
    ));

    // a policy that denies the right beats the grant
    let mut p = patina_rights::Policy::default();
    p.deny
        .push(patina_rights::RightPattern::parse("clipboard.write").unwrap());
    engine.load_policy(p);
    assert!(matches!(run(&engine, &plugin), Err(RunError::Denied(..))));
}
