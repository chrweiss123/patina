// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::plugin6::archive;
use crate::plugin6::component::tests::hello;
use patina_ids::{PluginId, Right};
use patina_plugin_host::api::HostApi;
use patina_plugin_host::wit::patina::plugin::net::{Request, Response};
use patina_plugin_host::wit::patina::plugin::types::{
    BarItem, Command, DockSide, Error, ErrorCode, HoverCard, ItemContent, Level, MenuGroup,
    MenuItem, SidebarView,
};
use patina_plugin_host::{Allowed, Budget, Gate, Gated, Guest, Permit, RightGate, WasmGuest};
use std::sync::{Arc, Mutex};

/// An API that only keeps what `init` registers.
#[derive(Default)]
struct Capture(Mutex<Vec<Contributions>>);

fn no<T>() -> Result<T, Error> {
    Err(Error {
        code: ErrorCode::Unavailable,
        message: "not in this test".into(),
    })
}

impl HostApi for Capture {
    fn log(&self, _: &Permit, _: Level, _: &str) {}
    fn fetch(&self, _: &Permit, _: Request) -> Result<Response, Error> {
        no()
    }
    fn store_get(&self, _: &Permit, _: &str) -> Result<Option<Vec<u8>>, Error> {
        no()
    }
    fn store_set(&self, _: &Permit, _: &str, _: &[u8]) -> Result<(), Error> {
        no()
    }
    fn store_delete(&self, _: &Permit, _: &str) -> Result<bool, Error> {
        no()
    }
    fn store_keys(&self, _: &Permit, _: &str) -> Result<Vec<String>, Error> {
        no()
    }
    fn store_clear(&self, _: &Permit) -> Result<(), Error> {
        no()
    }
    fn secret_has(&self, _: &Permit, _: &str) -> Result<bool, Error> {
        no()
    }
    fn secret_names(&self, _: &Permit) -> Result<Vec<String>, Error> {
        no()
    }
    fn pane_read_text(&self, _: &Permit, _: u64, _: u32) -> Result<String, Error> {
        no()
    }
    fn pane_selection(&self, _: &Permit, _: u64) -> Result<Option<String>, Error> {
        no()
    }
    fn pane_cwd(&self, _: &Permit, _: u64) -> Result<Option<String>, Error> {
        no()
    }
    fn pane_send_text(&self, _: &Permit, _: u64, _: &str) -> Result<(), Error> {
        no()
    }
    fn run_command(&self, _: &Permit, _: &str, _: &[(String, String)]) -> Result<(), Error> {
        no()
    }
    fn events_subscribe(&self, _: &[Permit], _: &[String]) -> Result<(), Error> {
        no()
    }
    fn events_publish(&self, _: &Permit, _: &str, _: &str) -> Result<(), Error> {
        no()
    }
    fn toast(&self, _: &Permit, _: Level, _: &str) -> Result<(), Error> {
        no()
    }
    fn clipboard_write(&self, _: &Permit, _: &str) -> Result<(), Error> {
        no()
    }
    fn setting_get(&self, _: &Permit, _: &str) -> Result<Option<Value>, Error> {
        no()
    }
    fn setting_set(&self, _: &Permit, _: &str, _: Value) -> Result<(), Error> {
        no()
    }
    fn timer_start(&self, _: &Permit, _: &str, _: u32, _: bool) -> Result<(), Error> {
        no()
    }
    fn timer_cancel(&self, _: &Permit, _: &str) -> Result<(), Error> {
        no()
    }
    fn register(&self, _: &Permit, c: Contributions) -> Result<(), Error> {
        self.0.lock().unwrap().push(c);
        Ok(())
    }
    fn refresh(&self, _: &Permit, _: &str) -> Result<(), Error> {
        no()
    }
}

struct AllowAll;

impl RightGate for AllowAll {
    fn check(&self, _: &PluginId, _: &Right, _: Option<&str>) -> Gate {
        Gate::Allow
    }
}

/// Runs `init` of the component and returns what it registered.
fn registered(wasm: &[u8], m: &Manifest) -> Contributions {
    let api = Arc::new(Capture::default());
    let engine = patina_plugin_host::engine().unwrap();
    let _clock = patina_plugin_host::wasm::Clock::start(&engine).unwrap();
    let gated = Arc::new(Gated::new(
        PluginId(m.id.clone()),
        api.clone(),
        Arc::new(AllowAll),
    ));
    let mut guest = WasmGuest::load(
        &engine,
        wasm,
        &super::super::component::allowed(m),
        gated,
        Budget::default(),
    )
    .unwrap();
    guest.init().unwrap();
    let all = api.0.lock().unwrap();
    assert_eq!(all.len(), 1, "init registers once");
    all[0].clone()
}

fn hello_package() -> archive::Package {
    let (text, files) = hello();
    archive::pack(&text, files, None).unwrap()
}

#[test]
fn the_example_plugin_registers_what_its_manifest_declares() {
    let p = hello_package();
    let c = registered(&p.files["plugin.wasm"], &p.manifest);
    assert_eq!(check_registration(&p.manifest, &c), Ok(()));
    let _ = Allowed::default();
}

fn base() -> (Manifest, Contributions) {
    let p = hello_package();
    let c = registered(&p.files["plugin.wasm"], &p.manifest);
    (p.manifest, c)
}

fn problems(m: &Manifest, c: &Contributions) -> String {
    check_registration(m, c).unwrap_err().join("\n")
}

#[test]
fn more_less_or_other_than_declared_is_refused_with_every_difference() {
    let (m, c) = base();
    // Something not declared.
    let mut more = c.clone();
    more.views.push(SidebarView {
        id: "extra".into(),
        title: "t".into(),
        icon: None,
        default_dock: DockSide::Left,
        min_width: 240,
    });
    more.commands.push(Command {
        id: "wipe".into(),
        title: "t".into(),
        category: "x".into(),
        args: vec![],
        applies: String::new(),
        right: None,
    });
    more.menu.push(MenuItem {
        id: "m".into(),
        title: "t".into(),
        command: "greet".into(),
        applies: String::new(),
        group: MenuGroup::Pane,
    });
    more.hovers.push(HoverCard {
        id: "h".into(),
        title: "t".into(),
        body: vec![],
        buttons: vec![],
    });
    let e = problems(&m, &more);
    for part in [
        "sidebar view \"extra\"",
        "command \"wipe\"",
        "menu item \"m\"",
        "hover card \"h\"",
    ] {
        assert!(
            e.contains(part) && e.contains("does not declare"),
            "{part}: {e}"
        );
    }
    // Something declared and not registered.
    let mut less = c.clone();
    less.views.clear();
    less.bar_items.clear();
    let e = problems(&m, &less);
    assert!(
        e.contains("sidebar view \"main\", which init did not register"),
        "{e}"
    );
    assert!(
        e.contains("status bar item \"status\", which init did not register"),
        "{e}"
    );
    // The same id on another bar is another declaration.
    let mut moved = c.clone();
    moved.bar_items[0].bar = Bar::TopBar;
    let e = problems(&m, &moved);
    assert!(
        e.contains("top bar item \"status\"") && e.contains("status bar item \"status\""),
        "{e}"
    );
    // Twice.
    let mut twice = c.clone();
    twice.commands.push(twice.commands[0].clone());
    assert!(problems(&m, &twice).contains("\"greet\" twice"));
}

#[test]
fn names_inside_the_contributions_must_be_the_plugins_own() {
    let (m, c) = base();
    let mut bad = c.clone();
    bad.bindings
        .push(patina_plugin_host::wit::patina::plugin::types::Binding {
            chord: "ctrl+shift+h".into(),
            command: "pane.close".into(),
            args: vec![],
            applies: String::new(),
        });
    assert!(problems(&m, &bad).contains("not a command of this plugin"));
    let mut good = c.clone();
    good.bindings
        .push(patina_plugin_host::wit::patina::plugin::types::Binding {
            chord: "ctrl+shift+h".into(),
            command: "greet".into(),
            args: vec![],
            applies: String::new(),
        });
    assert_eq!(check_registration(&m, &good), Ok(()));
    let mut right = c.clone();
    right.commands[0].right = Some("root.everything".into());
    assert!(problems(&m, &right).contains("does not exist"));
    right.commands[0].right = Some("pane.send".into());
    assert_eq!(check_registration(&m, &right), Ok(()));
    let mut item = c.clone();
    item.bar_items[0].content = ItemContent::Text("x".into());
    assert_eq!(check_registration(&m, &item), Ok(()));
    let _: Option<BarItem> = None;
}

fn with_settings() -> (Manifest, Contributions) {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/plugin6/manifest/good/full.toml"),
    )
    .unwrap();
    let m = crate::plugin6::manifest::parse(&text).unwrap();
    let c = Contributions {
        views: vec![],
        pane_types: vec![],
        bar_items: vec![],
        marks: vec![],
        hovers: vec![],
        menu: vec![],
        commands: vec![],
        bindings: vec![],
        settings: declared_settings(&m),
    };
    (m, c)
}

#[test]
fn the_settings_pages_must_be_exactly_the_manifests() {
    let (mut m, mut c) = with_settings();
    // Everything but the settings is declared in the full example; keep this test to the pages.
    m.docks = Default::default();
    assert_eq!(check_registration(&m, &c), Ok(()));
    // The order of items does not matter, content does.
    c.settings[0].settings.reverse();
    assert_eq!(check_registration(&m, &c), Ok(()));
    for change in 0..6 {
        let mut x = c.clone();
        let item = &mut x.settings[0].settings[0];
        match change {
            0 => item.key.push('x'),
            1 => item.default = Value::Integer(7),
            2 => item.restart = !item.restart,
            3 => item.title = "other".into(),
            4 => item.applies = "false".into(),
            _ => x.settings[0].title = "other".into(),
        }
        assert!(check_registration(&m, &x).is_err(), "{change}");
    }
    let mut none = c.clone();
    none.settings.clear();
    assert!(problems(&m, &none).contains("defines [general]"));
    let mut extra = c.clone();
    extra.settings.push(extra.settings[0].clone());
    assert!(check_registration(&m, &extra).is_err());
    // Kinds survive the conversion: integer bounds, secret text, choices.
    let kinds: Vec<String> = declared_settings(&m)[0]
        .settings
        .iter()
        .map(|s| format!("{:?}", s.kind))
        .collect();
    assert!(kinds[0].contains("Integer((10, 3600, 10))"), "{kinds:?}");
    assert!(kinds.iter().any(|k| k.contains("secret: true")));
    assert!(kinds.iter().any(|k| k.contains("sort-age")));
}
