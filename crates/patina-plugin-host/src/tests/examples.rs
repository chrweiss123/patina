// SPDX-License-Identifier: GPL-3.0-or-later
//! The example plugins of `examples/plugins` through the real host: each is loaded with exactly
//! the rights of its plugin.toml, `init` must register what `[docks]` declares, and the calls
//! (`view`, `pane`, `on-ui`, `on-command`, `hover`) must answer trees and cards that pass the
//! validators. The Lua example runs in every test run; the WebAssembly ones need a build and are
//! `#[ignore]`d: CI builds them and runs them by name with `PATINA_EXAMPLES_WASM` set to a folder
//! that holds `alarm-list.wasm` and `status-counter.wasm` (components, see examples/plugins).
//!
//! The app side (`plugin::registration::check_registration` against the same manifests,
//! settings pages included) is the app's own test; here the docks and the rights are compared.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use patina_ids::{PluginId, Right};

use super::support::*;
use crate::lua::Files;
use crate::wit::patina::plugin::types::*;
use crate::{Allowed, Call, CallError, Gate, LuaPlugin, Reply, RightGate, Runtime, WasmPlugin};

const WAIT: Duration = Duration::from_secs(60);
/// Compiling a component with a JavaScript engine in it takes a few seconds to a minute,
/// depending on the machine (the host's own limit for the compile is `COMPILE_LIMIT`).
const LOAD_WAIT: Duration = Duration::from_secs(300);
const SIZE: ViewSize = ViewSize {
    width: 470,
    height: 700,
};

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins")
        .join(name)
}

/// What the host tests need of a plugin.toml: the rights, `[docks]` and the settings pages.
/// (The manifest parser is the app's; these files are simple enough to read line by line.)
struct Manifest {
    rights: Vec<String>,
    docks: BTreeMap<String, BTreeSet<String>>,
    pages: BTreeSet<String>,
}

fn quoted(list: &str) -> BTreeSet<String> {
    list.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn manifest(name: &str) -> Manifest {
    let text = std::fs::read_to_string(folder(name).join("plugin.toml")).expect("plugin.toml");
    let mut m = Manifest {
        rights: vec![],
        docks: BTreeMap::new(),
        pages: BTreeSet::new(),
    };
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_owned();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match section.as_str() {
            "[[rights]]" if key == "id" => m.rights.extend(quoted(value)),
            "[docks]" => {
                m.docks.insert(key.to_owned(), quoted(value));
            }
            "[[settings]]" if key == "id" => m.pages.extend(quoted(value)),
            _ => {}
        }
    }
    assert!(!m.rights.is_empty(), "{name}: no rights read");
    m
}

/// A gate that grants exactly what plugin.toml asks for: a call with another right is denied,
/// so a plugin that uses more than it declared fails its test.
struct Declared(BTreeSet<String>);

impl RightGate for Declared {
    fn check(&self, _: &PluginId, right: &Right, _: Option<&str>) -> Gate {
        // An event right is named by the family of the kind (`events.focus` for `focus.changed`),
        // as the app's gate does.
        let family = right
            .0
            .strip_prefix("events.")
            .and_then(|kind| kind.split('.').next())
            .map(|family| format!("events.{family}"));
        if self.0.contains(&right.0) || family.is_some_and(|f| self.0.contains(&f)) {
            Gate::Allow
        } else {
            Gate::Deny(format!("{} is not in plugin.toml", right.0))
        }
    }
}

struct Loaded {
    rt: Runtime,
    api: Arc<Recorder>,
    id: PluginId,
    manifest: Manifest,
}

fn rights(m: &Manifest) -> Vec<Right> {
    m.rights.iter().map(|r| Right(r.clone())).collect()
}

fn gate(m: &Manifest) -> Arc<Declared> {
    Arc::new(Declared(m.rights.iter().cloned().collect()))
}

fn wasm(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("PATINA_EXAMPLES_WASM")
        .expect("PATINA_EXAMPLES_WASM: the folder with the built components");
    std::fs::read(PathBuf::from(dir).join(format!("{name}.wasm")))
        .unwrap_or_else(|e| panic!("{name}.wasm: {e}"))
}

fn load_wasm(name: &str) -> Loaded {
    let m = manifest(name);
    let api = Arc::new(Recorder::default());
    let plugin = WasmPlugin {
        bytes: wasm(name),
        allowed: Allowed::from_rights(&rights(&m)),
        api: api.clone(),
        gate: gate(&m),
        budget: unhurried(),
    };
    let rt = Runtime::start().unwrap();
    let id = pid(name);
    // A component that imports more than its rights open does not load.
    if let Err(e) = rt.load_wasm(&id, plugin, LOAD_WAIT) {
        panic!("{name}: {e}");
    }
    Loaded {
        rt,
        api,
        id,
        manifest: m,
    }
}

fn load_lua(name: &str) -> Loaded {
    let m = manifest(name);
    let api = Arc::new(Recorder::default());
    let main = std::fs::read_to_string(folder(name).join("main.lua")).expect("main.lua");
    let plugin = LuaPlugin {
        files: Files::from([("main.lua".to_owned(), main)]),
        allowed: Allowed::from_rights(&rights(&m)),
        api: api.clone(),
        gate: gate(&m),
        budget: unhurried(),
    };
    let rt = Runtime::start().unwrap();
    let id = pid(name);
    if let Err(e) = rt.load_lua(&id, plugin, WAIT) {
        panic!("{name}: {e}");
    }
    Loaded {
        rt,
        api,
        id,
        manifest: m,
    }
}

impl Loaded {
    fn call(&self, call: Call) -> Result<Reply, CallError> {
        self.rt.call(&self.id, call, WAIT)
    }

    fn done(&self, call: Call) {
        assert_eq!(self.call(call), Ok(Reply::Done));
    }

    fn tree(&self, call: Call) -> Tree {
        match self.call(call) {
            Ok(Reply::Tree(TreeChange::Full(t))) => t,
            other => panic!("no tree: {other:?}"),
        }
    }

    fn view(&self, id: &str) -> Tree {
        self.tree(Call::View {
            id: id.into(),
            size: SIZE,
        })
    }

    fn command(&self, id: &str, args: &[(&str, &str)]) -> Result<Reply, CallError> {
        self.call(Call::Command {
            id: id.into(),
            args: args
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        })
    }

    fn ui(&self, view: &str, event: UiEvent) {
        self.done(Call::Ui {
            view: view.into(),
            event,
        });
    }

    /// `init`, then what it registered, compared with plugin.toml.
    fn init(&self) -> Contributions {
        self.done(Call::Init);
        let c = self.api.registered.lock().unwrap().remove(0);
        assert_registration_matches(&self.manifest, &c);
        c
    }

    /// Every right a call of the plugin went through is one plugin.toml asked for.
    fn assert_only_declared_rights(&self) {
        for call in self.api.calls() {
            let right = call.rsplit(' ').next().unwrap().split('[').next().unwrap();
            // `events.focus.changed` is asked for as `events.focus`.
            let right = match right.strip_prefix("events.") {
                Some(kind) => format!("events.{}", kind.split('.').next().unwrap_or(kind)),
                None => right.to_owned(),
            };
            assert!(
                right == "dock.register" || self.manifest.rights.contains(&right),
                "{call}: the right {right} is not in plugin.toml"
            );
        }
    }
}

/// The ids `init` registered per dock point against `[docks]`, and the settings pages.
fn assert_registration_matches(m: &Manifest, c: &Contributions) {
    let ids = |it: Vec<&str>| it.into_iter().map(str::to_owned).collect::<BTreeSet<_>>();
    let bar = |b: Bar| {
        ids(c
            .bar_items
            .iter()
            .filter(|i| i.bar == b)
            .map(|i| i.id.as_str())
            .collect())
    };
    let registered: BTreeMap<&str, BTreeSet<String>> = BTreeMap::from([
        (
            "sidebar",
            ids(c.views.iter().map(|v| v.id.as_str()).collect()),
        ),
        (
            "pane",
            ids(c.pane_types.iter().map(|v| v.kind.as_str()).collect()),
        ),
        ("pane_header", bar(Bar::PaneHeader)),
        ("pane_footer", bar(Bar::PaneFooter)),
        ("topbar", bar(Bar::TopBar)),
        ("statusbar", bar(Bar::StatusBar)),
        ("mark", ids(c.marks.iter().map(|v| v.id.as_str()).collect())),
        (
            "hover",
            ids(c.hovers.iter().map(|v| v.id.as_str()).collect()),
        ),
        ("menu", ids(c.menu.iter().map(|v| v.id.as_str()).collect())),
        (
            "command",
            ids(c.commands.iter().map(|v| v.id.as_str()).collect()),
        ),
    ]);
    for (point, have) in &registered {
        let want = m.docks.get(*point).cloned().unwrap_or_default();
        assert_eq!(*have, want, "[docks] {point}");
    }
    for key in m.docks.keys() {
        assert!(
            registered.contains_key(key.as_str()),
            "[docks] {key}: unknown"
        );
    }
    // What the contributions name must be declared.
    let commands = &registered["command"];
    for b in &c.bindings {
        assert!(commands.contains(&b.command), "binding {}", b.chord);
    }
    for t in &c.pane_types {
        if let Some(open) = &t.opens_with {
            assert!(commands.contains(open), "opens-with {open}");
        }
    }
    for r in &c.marks {
        if let Some(h) = &r.hover {
            assert!(registered["hover"].contains(h), "mark {} hover {h}", r.id);
        }
    }
    let pages: BTreeSet<String> = c.settings.iter().map(|s| s.id.clone()).collect();
    assert_eq!(pages, m.pages, "settings pages");
    // The rights follow the docks: no dock right without a point, no point without its right.
    let wants = |right: &str, point: &str| {
        assert_eq!(
            m.rights.iter().any(|r| r == right),
            !registered[point].is_empty(),
            "{right} and [docks] {point}"
        );
    };
    for (right, point) in [
        ("dock.sidebar", "sidebar"),
        ("dock.pane", "pane"),
        ("dock.pane.header", "pane_header"),
        ("dock.pane.footer", "pane_footer"),
        ("dock.mark", "mark"),
        ("dock.hover", "hover"),
        ("dock.menu", "menu"),
        ("dock.command", "command"),
        ("dock.topbar", "topbar"),
        ("dock.statusbar", "statusbar"),
    ] {
        wants(right, point);
    }
    assert_eq!(
        m.rights.iter().any(|r| r == "dock.settings"),
        !c.settings.is_empty()
    );
}

fn texts(t: &Tree) -> Vec<String> {
    t.nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Text(t) => Some(t.spans.iter().map(|s| s.text.as_str()).collect::<String>()),
            Kind::Badge(b) => Some(b.text.clone()),
            Kind::Chip(c) => Some(c.label.clone()),
            Kind::Tile(t) => Some(format!("{}={}", t.label, t.value)),
            Kind::Button(b) => b.label.clone(),
            _ => None,
        })
        .collect()
}

fn has_text(t: &Tree, needle: &str) -> bool {
    texts(t).iter().any(|s| s.contains(needle))
}

fn list(t: &Tree) -> &ListNode {
    t.nodes
        .iter()
        .find_map(|n| match &n.kind {
            Kind::KeyedList(l) => Some(l),
            _ => None,
        })
        .expect("a list")
}

fn target(id: &str, item: Option<&str>) -> UiTarget {
    UiTarget {
        id: id.into(),
        item: item.map(|key| ItemRef {
            list_id: "alarms".into(),
            key: key.into(),
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// alarm-list (Rust)
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "needs the built component: PATINA_EXAMPLES_WASM"]
fn example_alarm_list() {
    let p = load_wasm("alarm-list");
    let c = p.init();
    assert!(c.pane_types[0].embeds_terminal);
    assert_eq!(c.pane_types[0].opens_with.as_deref(), Some("board"));
    assert_eq!(c.bindings.len(), 2);

    // The sidebar: five tiles with the colours of the severities, a list of 14 items that open.
    let t = p.view("alarms");
    let tiles: Vec<(String, Color)> = t
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Tile(t) => Some((format!("{}={}", t.label, t.value), t.color)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tiles,
        [
            ("Emergency=1".to_owned(), Color::Purple),
            ("Alarm=2".to_owned(), Color::Danger),
            ("Critical=4".to_owned(), Color::Orange),
            ("Error=3".to_owned(), Color::Yellow),
            ("Warning=4".to_owned(), Color::Info),
        ]
    );
    assert_eq!(list(&t).items.len(), 14);
    assert!(list(&t).items.iter().all(|i| i.expand.is_some()));

    // The status bar item and the pane header badge.
    assert!(has_text(&p.view("summary"), "Alarms"));
    assert!(has_text(&p.view("pane-badge"), "Alarms 1"));

    // The pane: the table above the terminal (which belongs to Patina).
    let pane = p.tree(Call::Pane {
        kind: "board".into(),
        pane: 7,
        size: SIZE,
    });
    assert!(has_text(&pane, "14 of 14"));
    assert!(has_text(&pane, "8 · Emergency"));
    assert_eq!(list(&pane).items.len(), 14);
    assert!(matches!(
        p.call(Call::Pane {
            kind: "other".into(),
            pane: 7,
            size: SIZE
        }),
        Err(CallError::Plugin(_))
    ));

    // A tile filters, the chip shows it; the state lives in the store between calls.
    p.ui("alarms", UiEvent::Click(target("tile-critical", None)));
    let t = p.view("alarms");
    assert_eq!(list(&t).items.len(), 4);
    assert!(has_text(&t, "Only: Critical"));
    p.ui(
        "alarms",
        UiEvent::Change(UiChange {
            target: target("search", None),
            value: "NGINX".into(),
        }),
    );
    assert_eq!(list(&p.view("alarms")).items.len(), 1);
    p.ui("alarms", UiEvent::Remove(target("chip-only", None)));
    p.ui("alarms", UiEvent::Click(target("reset", None)));
    assert_eq!(list(&p.view("alarms")).items.len(), 14);

    // An item opens (and the plugin keeps it open), its button acknowledges.
    p.ui(
        "alarms",
        UiEvent::Toggle(UiToggle {
            target: target("alarms", Some("web-fra-12")),
            open: true,
        }),
    );
    let open = |t: &Tree| {
        list(t)
            .items
            .iter()
            .find(|i| i.key == "web-fra-12")
            .and_then(|i| i.open)
    };
    assert_eq!(open(&p.view("alarms")), Some(true));
    p.ui("alarms", UiEvent::Click(target("ack", Some("web-fra-12"))));
    let t = p.view("alarms");
    assert!(has_text(&t, "Acknowledged"));
    assert_eq!(
        t.nodes
            .iter()
            .filter(
                |n| matches!(&n.kind, Kind::Button(b) if b.label.as_deref() == Some("Acknowledge"))
            )
            .count(),
        13
    );

    // Commands: refresh changes the list in a fixed way, ack takes a key it knows.
    p.done(Call::Command {
        id: "refresh".into(),
        args: vec![],
    });
    assert!(has_text(&p.view("alarms"), "Emergency="));
    assert!(has_text(
        &p.tree(Call::Pane {
            kind: "board".into(),
            pane: 7,
            size: SIZE
        }),
        "refresh 1"
    ));
    let ack = |key: &str| p.command("ack", &[("key", key)]);
    assert_eq!(ack("db-ber-03"), Ok(Reply::Done));
    assert!(matches!(ack("../../etc"), Err(CallError::Plugin(e)) if e.code == ErrorCode::NotFound));
    assert!(
        matches!(p.command("ack", &[]), Err(CallError::Plugin(e)) if e.code == ErrorCode::Invalid)
    );
    assert!(matches!(p.command("nope", &[]), Err(CallError::Plugin(_))));

    // The button that opens the board runs the global command.
    p.ui("alarms", UiEvent::Click(target("open-board", None)));
    let calls = p.api.calls();
    assert!(
        calls.contains(&"run_command commands.run[plugin.alarm-list.board]".to_owned()),
        "{calls:?}"
    );
    assert!(calls.iter().any(|c| c.starts_with("toast ui.toast")));
    assert!(calls
        .iter()
        .any(|c| c.starts_with("refresh dock.refresh[alarm-list.alarms]")));
    assert_eq!(
        p.call(Call::Marks("203.0.113.45".into())),
        Ok(Reply::Marks(vec![]))
    );
    assert!(matches!(
        p.call(Call::Hover {
            id: "x".into(),
            ctx: HoverCtx {
                pane: None,
                text: "x".into(),
                data: None
            }
        }),
        Err(CallError::Plugin(_))
    ));
    p.assert_only_declared_rights();
}

// ---------------------------------------------------------------------------------------------
// status-counter (JavaScript, jco)
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "needs the built component: PATINA_EXAMPLES_WASM"]
fn example_status_counter() {
    let bytes = wasm("status-counter");
    // jco components carry their JavaScript engine: about 13 MiB. The host refuses more than
    // MAX_COMPONENT; this names the cause instead of a bare "too large".
    assert!(
        bytes.len() <= crate::limits::MAX_COMPONENT,
        "status-counter.wasm is {} MiB, the host takes {} MiB: a JavaScript plugin needs a higher \
         limits::MAX_COMPONENT (and plugin::archive::MAX_COMPONENT in the app)",
        bytes.len() >> 20,
        crate::limits::MAX_COMPONENT >> 20
    );
    let p = load_wasm("status-counter");
    let c = p.init();
    assert_eq!(c.commands.len(), 2);
    assert_eq!(c.bindings[0].chord, "ctrl+alt+k");

    assert!(has_text(&p.view("clicks"), "Count 0"));
    p.done(Call::Command {
        id: "count".into(),
        args: vec![],
    });
    p.done(Call::Command {
        id: "count".into(),
        args: vec![],
    });
    assert!(has_text(&p.view("clicks"), "Count 2"));
    p.done(Call::Command {
        id: "reset".into(),
        args: vec![],
    });
    assert!(has_text(&p.view("clicks"), "Count 0"));
    assert!(matches!(
        p.command("nope", &[]),
        Err(CallError::Plugin(e)) if e.code == ErrorCode::NotFound
    ));
    assert!(matches!(
        p.call(Call::View {
            id: "nope".into(),
            size: SIZE
        }),
        Err(CallError::Plugin(_))
    ));
    assert_eq!(p.call(Call::Marks("x".into())), Ok(Reply::Marks(vec![])));
    let calls = p.api.calls();
    assert!(
        calls.iter().any(|c| c.starts_with("toast ui.toast")),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"refresh dock.refresh[status-counter.clicks]".to_owned()),
        "{calls:?}"
    );
    p.assert_only_declared_rights();
}

// ---------------------------------------------------------------------------------------------
// ip-marks (Lua)
// ---------------------------------------------------------------------------------------------

fn hover(p: &Loaded, ip: &str) -> Card {
    let ctx = HoverCtx {
        pane: Some(1),
        text: ip.into(),
        data: None,
    };
    match p.call(Call::Hover {
        id: "ip".into(),
        ctx,
    }) {
        Ok(Reply::Card(c)) => c,
        other => panic!("no card: {other:?}"),
    }
}

fn card_text(c: &Card) -> String {
    c.body
        .iter()
        .map(|l| l.iter().map(|s| s.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn example_ip_marks() {
    let p = load_lua("ip-marks");
    let c = p.init();

    // The rule: one pattern that matches real addresses only (checked with the same engine as
    // the app's mark rules in the app's own test), a style from the design tokens, a card.
    let rule = &c.marks[0];
    assert_eq!(rule.id, "ipv4");
    assert_eq!(rule.hover.as_deref(), Some("ip"));
    assert_eq!(rule.style.color, Color::Info);
    assert_eq!(rule.style.underline, Underline::Dotted);
    assert!(rule.pattern.contains("25[0-5]"));
    assert_eq!(c.hovers[0].buttons[0].command, "copy-ip");

    // Nothing looked at yet: the command says so and copies nothing.
    assert!(has_text(&p.view("inspected"), "IPs 0"));
    p.done(Call::Command {
        id: "copy-ip".into(),
        args: vec![],
    });
    assert!(!p
        .api
        .calls()
        .iter()
        .any(|c| c.starts_with("clipboard_write")));

    // The cards say what kind of address it is.
    for (ip, kind) in [
        ("203.0.113.45", "Documentation range"),
        ("10.1.2.3", "Private network"),
        ("172.16.0.9", "Private network"),
        ("172.32.0.9", "Public address"),
        ("192.168.1.1", "Private network"),
        ("127.0.0.1", "Loopback"),
        ("169.254.10.1", "Link-local"),
        ("8.8.8.8", "Public address"),
        ("255.255.255.255", "Multicast or reserved"),
    ] {
        let card = hover(&p, ip);
        assert_eq!(card.title, ip);
        assert!(
            card_text(&card).contains(kind),
            "{ip}: {}",
            card_text(&card)
        );
        assert_eq!(card.buttons[0].command, "copy-ip");
    }
    assert!(card_text(&hover(&p, "1.2.3.4")).contains("session: 10"));
    // The status bar item counts them; the command copies the last one.
    assert!(has_text(&p.view("inspected"), "IPs 10"));
    p.done(Call::Command {
        id: "copy-ip".into(),
        args: vec![],
    });
    let calls = p.api.calls();
    assert!(
        calls.contains(&"clipboard_write clipboard.write".to_owned()),
        "{calls:?}"
    );
    assert_eq!(p.api.kv.lock().unwrap()["last"], b"1.2.3.4");
    assert!(calls
        .iter()
        .any(|c| c.starts_with("refresh dock.refresh[ip-marks.inspected]")));
    p.assert_only_declared_rights();
}

// ---------------------------------------------------------------------------------------------
// board-71 (Lua, API 7.1)
// ---------------------------------------------------------------------------------------------

fn checkboxes(t: &Tree) -> Vec<(String, bool)> {
    t.nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Checkbox(c) => Some((n.id.clone().unwrap_or_default(), c.checked)),
            _ => None,
        })
        .collect()
}

#[test]
fn example_board_71() {
    let p = load_lua("board-71");
    let c = p.init();
    // Two coloured counters in one status bar item.
    assert!(matches!(&c.bar_items[0].content, ItemContent::Counters(v) if v.len() == 2));

    // Three open tasks; a click on a box is a change event and the next tree is struck through.
    let t = p.view("board");
    assert_eq!(checkboxes(&t).len(), 3);
    assert!(t
        .nodes
        .iter()
        .all(|n| !matches!(&n.kind, Kind::Text(x) if x.spans.iter().any(|s| s.strike))));
    p.ui(
        "board",
        UiEvent::Change(UiChange {
            target: target("task-2", None),
            value: "true".into(),
        }),
    );
    let t = p.view("board");
    assert!(checkboxes(&t).contains(&("task-2".to_owned(), true)));
    assert!(t
        .nodes
        .iter()
        .any(|n| matches!(&n.kind, Kind::Text(x) if x.spans.iter().any(|s| s.strike))));
    let calls = p.api.calls();
    assert!(
        calls.iter().any(|c| c.starts_with("events_publish")),
        "{calls:?}"
    );

    // The commands: open the own view; reconnect with no known pane says so.
    p.command("open-board", &[]).unwrap();
    p.command("reconnect", &[]).unwrap();
    let calls = p.api.calls();
    assert!(
        calls.iter().any(|c| c.starts_with("open_view")),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| c.starts_with("run_command")));
    // Export: the file dialog is asked for, with the right `files.dialog`.
    p.command("export", &[]).unwrap();
    assert!(
        p.api.calls().iter().any(|c| c.starts_with("files_save")),
        "{:?}",
        p.api.calls()
    );
    // The page: the task summary is written as rows, once at start and after a change.
    assert!(
        p.api
            .calls()
            .iter()
            .any(|c| c.starts_with("setting_set settings[summary]")),
        "{:?}",
        p.api.calls()
    );
    // Check: the setting `tracker` is the target of net.fetch.
    p.command("check", &[]).unwrap();
    assert!(
        p.api
            .calls()
            .iter()
            .any(|c| c.starts_with("fetch net.fetch[tracker]")),
        "{:?}",
        p.api.calls()
    );
    p.assert_only_declared_rights();
}

#[test]
fn the_lua_example_cannot_use_a_right_it_did_not_ask_for() {
    // Without `clipboard.write` the interface does not exist for the script.
    let m = manifest("ip-marks");
    let fewer: Vec<Right> = rights(&m)
        .into_iter()
        .filter(|r| r.0 != "clipboard.write")
        .collect();
    let api = Arc::new(Recorder::default());
    let main = std::fs::read_to_string(folder("ip-marks").join("main.lua")).unwrap();
    let plugin = LuaPlugin {
        files: Files::from([("main.lua".to_owned(), main)]),
        allowed: Allowed::from_rights(&fewer),
        api: api.clone(),
        gate: gate(&m),
        budget: unhurried(),
    };
    let rt = Runtime::start().unwrap();
    let id = pid("ip-marks");
    rt.load_lua(&id, plugin, WAIT).unwrap();
    assert_eq!(rt.call(&id, Call::Init, WAIT), Ok(Reply::Done));
    // A card is shown, then the command tries to copy.
    let ctx = HoverCtx {
        pane: None,
        text: "10.0.0.1".into(),
        data: None,
    };
    rt.call(
        &id,
        Call::Hover {
            id: "ip".into(),
            ctx,
        },
        WAIT,
    )
    .unwrap();
    let cmd = Call::Command {
        id: "copy-ip".into(),
        args: vec![],
    };
    assert!(matches!(
        rt.call(&id, cmd, WAIT),
        Err(CallError::Plugin(e)) if e.code == ErrorCode::Denied
    ));
}
