// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin layer end to end: a package is installed with the user's consent, loaded, draws
//! into the docks, gets an event and a command, and every dock point needs its own right.
//! Nothing here touches the network, a keyring, ssh or the real home folder: the data folder is
//! a temporary one, the rights engine allows what the consent allows.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use patina_docks::Bar;
use patina_events::Event as BusEvent;
use patina_ids::{PaneId, PluginId};
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_plugin_host::{Call, CallError, Gate, Reply};

use super::{Deps, Plugins, State, TreeKey, Why};
use crate::plugin::archive;
use crate::plugin::install::{self, InstallError};
use crate::rights_gate::Engine;
use crate::test_dir::TempDir;
use crate::{App, Message};

/// An engine that allows everything: what the consent does not grant never reaches it.
pub(super) struct AllowAll;

impl Engine for AllowAll {
    fn check(&self, _: &patina_rights::Subject, _: &str, _: Option<&str>) -> Gate {
        Gate::Allow
    }
    fn grant_session(&self, _: &patina_rights::Subject, _: &str, _: Option<&str>) {}
    fn revoke(&self, _: &patina_rights::Subject, _: &str, _: Option<&str>) {}
    fn permits(&self, _: &patina_rights::Subject, _: &str) -> bool {
        true
    }
}

pub(super) const WAIT: Duration = Duration::from_secs(60);

pub(super) fn manifest(id: &str, rights: &[&str], docks: &str) -> String {
    let mut m = format!(
        "id = \"{id}\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = 7\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A demo plugin.\"\nscript = \"main.lua\"\n"
    );
    for r in rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    m += &format!("\n[docks]\n{docks}\n\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n");
    m
}

pub(super) fn package(manifest: &str, script: &str) -> Vec<u8> {
    let files = [
        ("main.lua".to_owned(), script.as_bytes().to_vec()),
        ("l10n/en.ftl".to_owned(), b"t = Title\n".to_vec()),
    ]
    .into();
    archive::pack(manifest, files, None)
        .expect("a package")
        .to_bytes()
        .expect("bytes")
}

pub(super) fn app(data: &TempDir) -> App {
    let mut app = crate::test_env::app();
    let deps = Deps {
        engine: Arc::new(AllowAll),
        ..Deps::inert()
    };
    app.plugins = Plugins::new(Some(data.path().to_path_buf()), false, deps);
    app
}

/// The user installs `bytes` and grants `granted`, then the plugins are listed again.
pub(super) fn install(
    app: &mut App,
    data: &TempDir,
    bytes: &[u8],
    granted: &[&str],
) -> Result<String, InstallError> {
    install_targets(app, data, bytes, granted, false)
}

/// Like [`install`]; with `approve_targets` the user also ticks every network target (and every
/// schema of an address to type) of the manifest.
pub(super) fn install_targets(
    app: &mut App,
    data: &TempDir,
    bytes: &[u8],
    granted: &[&str],
    approve_targets: bool,
) -> Result<String, InstallError> {
    let review = install::inspect(bytes, data.path())?;
    let granted: BTreeSet<String> = granted.iter().map(|r| (*r).to_owned()).collect();
    let targets: BTreeSet<String> = if approve_targets {
        review
            .package
            .manifest
            .consent_targets()
            .into_iter()
            .collect()
    } else {
        BTreeSet::new()
    };
    let installed = install::commit(
        &review,
        Some(&granted),
        Some(&targets),
        true,
        data.path(),
        100,
    )?;
    let (list, problems) = install::list(data.path());
    assert!(problems.is_empty(), "{problems:?}");
    app.plugins.set_listed(list, problems);
    Ok(installed.id().to_owned())
}

/// Loads the plugin and runs its `init`, as the app does in the background.
pub(super) fn start(app: &mut App, id: &str) -> Result<(), String> {
    let job = app.plugins.prepare_load(id).ok_or("it does not load")?;
    let instance = job.instance();
    let result = job.run();
    app.plugins.finish_load(id, instance, result);
    match &app.plugins.find(id).expect("listed").state {
        State::Running => Ok(()),
        State::Failed(why) => Err(why.clone()),
        other => Err(format!("{other:?}")),
    }
}

pub(super) fn call(app: &App, id: &str, call: Call) -> Result<Reply, CallError> {
    app.plugins
        .runtime_handle()
        .expect("a worker")
        .call(&PluginId(id.to_owned()), call, WAIT)
}

fn texts(state: &crate::plugin_ui::UiState) -> Vec<String> {
    use wit::Kind;
    (0..state.node_count())
        .filter_map(|ix| match &state.node(ix)?.kind {
            Kind::Text(t) => Some(t.spans.iter().map(|s| s.text.as_str()).collect()),
            _ => None,
        })
        .collect()
}

const DEMO: &str = r#"
function init()
  patina.docks.register{
    views = {{id = "main", title = "t", dock = "left"}},
    commands = {{id = "go", title = "t", category = "demo"}},
    bar_items = {{id = "count", bar = "top-bar", title = "t", content = {text = "t"}}},
  }
  patina.events.subscribe{"block.finished"}
end
local function count() return tonumber(patina.store.get("n")) or 0 end
function view(id, size)
  return ui.column{ ui.text("blocks " .. count()), ui.button("Go", {id = "go"}) }
end
function on_event(e)
  if e.kind == "block.finished" then patina.store.set("n", tostring(count() + 1)) end
end
function on_ui(view, e)
  if e.kind == "click" and e.id == "go" then patina.toast.show("info", "clicked") end
end
function on_command(id, args) patina.toast.show("info", "ran " .. id) end
"#;

const DEMO_RIGHTS: &[&str] = &[
    "dock.sidebar",
    "dock.command",
    "dock.topbar",
    "events.block",
    "store",
    "ui.toast",
];
const DEMO_DOCKS: &str = "sidebar = [\"main\"]\ncommand = [\"go\"]\ntopbar = [\"count\"]";

fn tree(app: &mut App, key: &TreeKey, id: &str) {
    let Ok(Reply::Tree(change)) = call(
        app,
        id,
        Call::View {
            id: key.id.clone(),
            size: wit::ViewSize {
                width: 340,
                height: 600,
            },
        },
    ) else {
        panic!("no tree");
    };
    app.plugins
        .trees
        .entry(key.clone())
        .or_default()
        .apply(change)
        .expect("a tree");
}

#[test]
fn a_plugin_goes_from_install_through_consent_to_docks_events_and_commands() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("demo", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    let id = install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    assert_eq!(id, "demo");
    assert!(app
        .plugins
        .find("demo")
        .expect("listed")
        .installed
        .enabled());
    start(&mut app, "demo").expect("runs");
    // What `init` asked for on the way (the subscription) is taken up by the app.
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }

    // The docks got what the plugin registered.
    assert_eq!(app.plugins.active.views.len(), 1);
    assert_eq!(app.plugins.active.views[0].owner.as_str(), "plugin.demo");
    let entries = app.plugin_palette_commands();
    assert!(entries.iter().any(|e| e.panel && e.id == "main"));
    assert!(entries
        .iter()
        .any(|e| !e.panel && e.id == "go" && e.title == "Title"));
    app.plugin_sync_bars();
    let items = app.plugin_bar_items(Bar::TopBar);
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].plugin.as_str(), items[0].text.as_str()),
        ("demo", "Title")
    );

    // The sidebar view is drawn from the plugin's tree.
    let key = TreeKey::view("demo", "main");
    assert_eq!(app.plugin_wanted_trees(), [] as [TreeKey; 0]);
    app.w.plugin_side.open = Some(("demo".into(), "main".into()));
    assert_eq!(app.plugin_wanted_trees(), std::slice::from_ref(&key));
    tree(&mut app, &key, "demo");
    assert!(texts(&app.plugins.trees[&key]).contains(&"blocks 0".to_owned()));

    // An event the plugin has the right for reaches it; one it has not asked for does not.
    app.plugin_event(BusEvent::BlockFinished {
        pane: PaneId(1),
        block: 7,
        exit: Some(0),
        millis: 5,
    });
    app.plugin_event(BusEvent::PaneClosed { pane: PaneId(1) });
    let due = app.plugins.due_events();
    assert_eq!(due.len(), 1, "{due:?}");
    assert_eq!(due[0].1.kind, "block.finished");
    let (plugin, event) = due.into_iter().next().unwrap();
    call(&app, &plugin.0, Call::Event(event)).expect("handled");
    app.plugins.trees.remove(&key);
    tree(&mut app, &key, "demo");
    assert!(texts(&app.plugins.trees[&key]).contains(&"blocks 1".to_owned()));

    // A click in the tree and a command both reach the plugin; its notice comes back as a request.
    let click = wit::UiEvent::Click(wit::UiTarget {
        id: "go".into(),
        item: None,
    });
    call(
        &app,
        "demo",
        Call::Ui {
            view: "main".into(),
            event: click,
        },
    )
    .expect("clicked");
    call(
        &app,
        "demo",
        Call::Command {
            id: "go".into(),
            args: vec![],
        },
    )
    .expect("ran");
    let toasts: Vec<String> = app
        .plugins
        .take_requests()
        .into_iter()
        .filter_map(|r| match r {
            super::Request::Toast { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(toasts, ["clicked", "ran go"]);

    // Switched off, the plugin leaves the docks.
    app.plugins.stop("demo");
    assert!(app.plugins.active.views.is_empty());
    app.plugin_sync_bars();
    assert!(app.plugin_bar_items(Bar::TopBar).is_empty());
}

#[test]
fn packages_of_patina_2_are_refused() {
    let data = TempDir::sub("patina");
    for api in 1..=6 {
        let text = manifest("old", &[], "").replace("api = 7", &format!("api = {api}"));
        let err = crate::plugin::manifest::parse(&text).expect_err("refused");
        assert!(
            err.to_string().contains("built for Patina 2.x"),
            "{api}: {err}"
        );
        // Packed by hand, the file is refused as well.
        let files = [("main.lua".to_owned(), b"".to_vec())].into();
        assert!(archive::pack(&text, files, None).is_err(), "api {api}");
    }
    // Something that is no package at all is refused, and nothing is installed.
    assert!(install::inspect(b"not a package", data.path()).is_err());
    assert!(install::list(data.path()).0.is_empty());
}

/// Every dock point has a right of its own: without it the plugin does not start, with it the
/// point is filled.
#[test]
fn every_dock_point_needs_its_own_right() {
    // (right, key in [docks], what init registers, other rights the registration needs)
    let points: [(&str, &str, &str, &[&str]); 10] = [
        ("dock.sidebar", "sidebar", "views = {{id = \"x\", title = \"t\"}}", &[]),
        ("dock.pane", "pane", "pane_types = {{kind = \"x\", title = \"t\"}}", &[]),
        (
            "dock.pane.header",
            "pane_header",
            "bar_items = {{id = \"x\", bar = \"pane-header\", title = \"t\", content = {text = \"t\"}}}",
            &[],
        ),
        (
            "dock.pane.footer",
            "pane_footer",
            "bar_items = {{id = \"x\", bar = \"pane-footer\", title = \"t\", content = {text = \"t\"}}}",
            &[],
        ),
        ("dock.mark", "mark", "marks = {{id = \"x\", pattern = \"a+\", color = \"info\"}}", &[]),
        ("dock.hover", "hover", "hovers = {{id = \"x\", title = \"t\", body = {\"t\"}}}", &[]),
        (
            "dock.menu",
            "menu",
            "commands = {{id = \"c\", title = \"t\"}}, menu = {{id = \"x\", title = \"t\", command = \"c\"}}",
            &["dock.command"],
        ),
        ("dock.command", "command", "commands = {{id = \"x\", title = \"t\"}}", &[]),
        (
            "dock.topbar",
            "topbar",
            "bar_items = {{id = \"x\", bar = \"top-bar\", title = \"t\", content = {text = \"t\"}}}",
            &[],
        ),
        (
            "dock.statusbar",
            "statusbar",
            "bar_items = {{id = \"x\", bar = \"status-bar\", title = \"t\", content = {text = \"t\"}}}",
            &[],
        ),
    ];
    for (right, key, register, extra) in points {
        let mut rights = vec![right];
        rights.extend(extra);
        let mut docks = format!("{key} = [\"x\"]");
        if key == "menu" {
            docks += "\ncommand = [\"c\"]";
        }
        let script = format!("function init() patina.docks.register{{{register}}} end");
        let bytes = package(&manifest("point", &rights, &docks), &script);
        // The user granted everything but this point's right.
        let data = TempDir::sub("patina");
        let mut app = app(&data);
        let others: Vec<&str> = rights.iter().copied().filter(|r| *r != right).collect();
        install(&mut app, &data, &bytes, &others).expect("installed");
        let refused = start(&mut app, "point");
        assert!(refused.is_err(), "{right}: started without its right");
        assert!(app.plugins.active.views.is_empty() && app.plugins.active.commands.is_empty());
        // With the right, the point is filled.
        let data = TempDir::sub("patina");
        let mut app = app_again(&data);
        install(&mut app, &data, &bytes, &rights).expect("installed");
        start(&mut app, "point").unwrap_or_else(|e| panic!("{right}: {e}"));
        let a = &app.plugins.active;
        let filled = !a.views.is_empty()
            || !a.pane_types.is_empty()
            || !a.header_items.is_empty()
            || !a.footer_items.is_empty()
            || !a.marks.is_empty()
            || !a.hovers.is_empty()
            || !a.menu.is_empty()
            || !a.commands.is_empty()
            || !a.top_items.is_empty()
            || !a.status_items.is_empty();
        assert!(filled, "{right}: nothing registered");
    }
}

fn app_again(data: &TempDir) -> App {
    app(data)
}

#[test]
fn a_right_the_user_did_not_grant_is_refused_to_the_plugin_without_a_question() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let script = r#"
function init() patina.docks.register{commands = {{id = "go", title = "t"}}} end
function on_command(id, args)
  local ok, err = pcall(patina.toast.show, "info", "hello")
  if not ok then error("refused") end
end"#;
    let bytes = package(
        &manifest("quiet", &["ui.toast", "dock.command"], "command = [\"go\"]"),
        script,
    );
    install(&mut app, &data, &bytes, &["dock.command"]).expect("installed");
    start(&mut app, "quiet").expect("runs");
    let err = call(
        &app,
        "quiet",
        Call::Command {
            id: "go".into(),
            args: vec![],
        },
    )
    .expect_err("refused");
    assert!(matches!(err, CallError::Plugin(_)), "{err:?}");
    assert!(app.plugins.take_requests().is_empty());
}

#[test]
fn requests_a_stopped_run_left_behind_do_not_hold_up_those_of_the_running_one() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("demo", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    start(&mut app, "demo").expect("runs");
    let _ = app.plugins.take_requests();
    // More requests of an earlier run than the UI takes on one tick, then one of this run.
    let now = app.plugins.instance_of(&PluginId("demo".into()));
    for n in 0..super::TAKEN_PER_TICK + 44 {
        app.plugins
            .requests_tx
            .send(super::api::Queued {
                instance: now - 1,
                request: super::Request::Toast {
                    plugin: PluginId("demo".into()),
                    level: wit::Level::Info,
                    text: format!("old {n}"),
                },
            })
            .expect("queued");
    }
    call(
        &app,
        "demo",
        Call::Command {
            id: "go".into(),
            args: vec![],
        },
    )
    .expect("ran");
    let toasts: Vec<String> = app
        .plugins
        .take_requests()
        .into_iter()
        .filter_map(|r| match r {
            super::Request::Toast { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(toasts, ["ran go"]);
    assert!(app.plugins.take_requests().is_empty());
}

#[test]
fn a_plugin_that_is_switched_off_or_removed_leaves_nothing_behind() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("demo", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    start(&mut app, "demo").expect("runs");
    assert!(!app.plugins.active.commands.is_empty());
    install::set_enabled(data.path(), "demo", false).expect("off");
    let (list, problems) = install::list(data.path());
    app.plugins.set_listed(list, problems);
    // The listing found a changed consent: the plugin was stopped and is not started again.
    assert!(app.plugins.active.commands.is_empty());
    assert!(app.plugins.prepare_load("demo").is_none());
    install::remove(data.path(), "demo").expect("removed");
    let (list, problems) = install::list(data.path());
    app.plugins.set_listed(list, problems);
    assert!(app.plugins.find("demo").is_none());
}

#[test]
fn the_settings_page_of_a_plugin_has_its_texts_and_saves_what_the_user_changes() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let manifest = manifest("pref", &["dock.settings"], "")
        + r#"
[[settings]]
id = "general"
title = "t"

[[settings.items]]
key = "lang"
title = "t"
kind = "choice"
choices = [{ value = "en", label = "t" }, { value = "de", label = "t" }]
default = "en"
"#;
    let script = r#"function init()
  patina.docks.register{settings = {{ id = "general", title = "t", settings = {
    { key = "lang", title = "t",
      kind = { choice = { { value = "en", label = "t" }, { value = "de", label = "t" } } },
      default = "en" } } }}}
end"#;
    install(
        &mut app,
        &data,
        &package(&manifest, script),
        &["dock.settings"],
    )
    .expect("installed");
    start(&mut app, "pref").expect("runs");
    assert_eq!(app.plugins.active.settings.len(), 1);
    // The ids of the schema are the plugin's own, so two plugins never share a text.
    let section = &app.plugins.active.settings[0].value;
    assert_eq!(section.id.as_str(), "plugin.pref.general");
    assert_eq!(section.title.as_str(), "pref.t");
    let texts = app.plugin_settings_texts();
    assert!(
        texts.contains(&("pref.t".to_owned(), "Title".to_owned())),
        "{texts:?}"
    );
    // The saved value is the default until the user changes it.
    let api = app.plugins.find("pref").unwrap().api.clone().unwrap();
    assert_eq!(
        api.setting("lang"),
        Some(crate::plugin::manifest::SettingValue::Text("en".into()))
    );
    let _ = app.plugin_setting_changes(vec![(
        "plugin.pref.lang".to_owned(),
        patina_settings::Value::Text("de".into()),
    )]);
    assert_eq!(
        api.setting("lang"),
        Some(crate::plugin::manifest::SettingValue::Text("de".into()))
    );
    let file = std::fs::read_to_string(crate::plugin::values::path(data.path(), "pref")).unwrap();
    assert!(file.contains("lang") && file.contains("de"), "{file}");
    // A value the page does not offer is refused and nothing is saved.
    let _ = app.plugin_setting_changes(vec![(
        "plugin.pref.lang".to_owned(),
        patina_settings::Value::Text("xx".into()),
    )]);
    assert_eq!(
        api.setting("lang"),
        Some(crate::plugin::manifest::SettingValue::Text("de".into()))
    );
}

const MARKS: &str = r#"
function init()
  patina.docks.register{
    marks = {{id = "tkt", pattern = "TKT-[0-9]+", color = "danger", underline = "solid", hover = "card"}},
    hovers = {{id = "card", title = "t", body = {"t"}, buttons = {{label = "t", command = "open"}}}},
    commands = {{id = "open", title = "t"}},
  }
end
"#;

#[test]
fn marks_and_hover_cards_of_a_plugin_reach_the_terminal_text() {
    use crate::search::tests::{feed, term_with_history};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = &["dock.mark", "dock.hover", "dock.command"];
    let docks = "mark = [\"tkt\"]\nhover = [\"card\"]\ncommand = [\"open\"]";
    let bytes = package(&manifest("marks", rights, docks), MARKS);
    install(&mut app, &data, &bytes, rights).expect("installed");
    assert!(app.plugins.marks().is_none(), "nothing runs yet");
    start(&mut app, "marks").expect("runs");
    let marker = app.plugins.marks().expect("a rule");
    let mut term = term_with_history(3, 40, 50, "");
    feed(&mut term, "ok\r\nsee TKT-42 now");
    let hit = marker
        .hit_at(&term, 1, 5, crate::plugin_marks::Scope::ALL)
        .expect("a mark");
    assert_eq!(
        (hit.owner.as_str(), hit.hover.as_deref(), hit.text.as_str()),
        ("plugin.marks", Some("card"), "TKT-42")
    );
    assert_eq!(
        marker.rows(&term, crate::plugin_marks::Scope::ALL)[1].len(),
        1
    );

    // The card is shown only for the pointer's mark, in its pane, while the plugin runs.
    let mark = crate::view::PluginMark {
        owner: hit.owner,
        card: "card".into(),
        text: hit.text,
        data: None,
        at: iced::Point::new(10.0, 20.0),
    };
    let plain = || crate::present_view::text("x").into();
    app.w.plugin_card = Some((1, mark));
    let _ = app.with_plugin_card(1, plain());
    let _ = app.with_plugin_card(2, plain());
    // Switching the plugin off takes its marks away.
    app.plugins.stop("marks");
    assert!(app.plugins.marks().is_none());
}

#[test]
fn a_package_from_a_repository_opens_the_review_and_installs_nothing() {
    use super::page::Msg as Page;
    use crate::settings_plugins::{RepoRow, Request};

    let data = TempDir::new();
    let mut app = app(&data);
    app.settings_dialog = Some(crate::settings_ui::State::new());
    let rows = vec![RepoRow {
        id: "corp".into(),
        name: "Corp".into(),
        url: "https://corp.example/".into(),
        key: "a".repeat(64),
        policy: true,
        blocked: None,
        enabled: true,
        daily: false,
        trusted: false,
        trust_allowed: true,
    }];
    let _ = app.plugin_page_message(Page::Repos(Ok((rows.into(), None))));
    fn page(app: &App) -> &crate::settings_plugins::State {
        &app.settings_dialog.as_ref().expect("the dialog").plugins
    }
    assert!(page(&app).repos_loaded);

    // Without a config folder (tests have none) nothing is changed or fetched; the page says so.
    assert!(app.plugins.repos_file.is_none());
    let _ = app.plugin_request(Request::RepoFetch("corp".into()));
    let _ = app.plugin_request(Request::RepoRemove("mine".into()));
    assert!(page(&app)
        .repo_note
        .as_ref()
        .is_some_and(|(_, error)| *error));
    assert!(page(&app).review().is_none());

    // A package that was downloaded and checked goes to the review, with its repository.
    let bytes = package(&manifest("demo", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    let review = install::inspect(&bytes, data.path()).expect("a review");
    let _ = app.plugin_page_message(Page::Downloaded(Ok(super::repos::Got::Review(
        Box::new(review),
        "Corp".into(),
    ))));
    assert_eq!(
        page(&app).review().map(|r| r.package.manifest.id.as_str()),
        Some("demo")
    );
    // Nothing is installed until the user presses Install.
    assert!(!install::plugins_dir(data.path()).exists());
    assert!(!install::consent_path(data.path(), "demo").exists());
    // A failed download only says why.
    let _ = app.plugin_page_message(Page::Downloaded(Err("no".into())));
    assert_eq!(page(&app).repo_note, Some(("no".to_owned(), true)));
}

const TERM_PANE: &str = r#"
function init()
  patina.docks.register{pane_types = {{kind = "t", title = "t", embeds_terminal = true}}, commands = {{id = "peek", title = "t"}}}
end
function pane(kind, id, size) return ui.column{ ui.text("alarms of " .. id) } end
function on_command(id, args)
  local ok, err = pcall(patina.panes.read_text, tonumber(args.pane), 5)
  if not ok then error("refused") end
end
"#;

#[test]
fn a_pane_type_with_a_terminal_is_a_shell_pane_under_the_view() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let docks = "pane = [\"t\"]\ncommand = [\"peek\"]";
    let bytes = package(
        &manifest("term", &["dock.pane", "dock.command"], docks),
        TERM_PANE,
    );
    install(&mut app, &data, &bytes, &["dock.pane", "dock.command"]).expect("installed");
    start(&mut app, "term").expect("runs");
    let before = app.all_panes().count();
    let _ = app.open_plugin_pane("term", "t", false);
    assert_eq!(app.all_panes().count(), before + 1);
    let pane = app.focused();
    let open = pane.plugin_view.as_deref().expect("a plugin pane");
    assert!(open.terminal);
    // A terminal like any other: broadcasts, rules and plugins with a right reach it.
    assert!(!pane.is_content_only() && !pane.is_plugin_view());
    let id = pane.id;
    assert_eq!(app.plugin_pane_keys().len(), 1);
    // The saved leaf keeps the view with its terminal flag and comes back as the same kind.
    let snap = App::pane_snap(app.focused());
    let view = snap.plugin_view.clone().expect("kept");
    assert!(view.terminal && view.panel == "t");
    let size = crate::grid_size_of(&app.focused().session);
    let back = app.spawn_from_snap(size, snap, None).expect("a pane");
    let open = back.plugin_view.as_deref().expect("the view is back");
    assert_eq!(
        (open.plugin.as_str(), open.kind.as_str(), open.terminal),
        ("term", "t", true)
    );
    assert!(!back.is_content_only());
    // The divider stays between 10 % and 90 %, and ignores what is not a number.
    app.plugin_pane_split(id, 5.0);
    assert_eq!(
        app.any_pane(id)
            .unwrap()
            .plugin_view
            .as_deref()
            .unwrap()
            .tree_share,
        900
    );
    app.plugin_pane_split(id, -5.0);
    assert_eq!(
        app.any_pane(id)
            .unwrap()
            .plugin_view
            .as_deref()
            .unwrap()
            .tree_share,
        100
    );
    app.plugin_pane_split(id, f32::NAN);
    assert_eq!(
        app.any_pane(id)
            .unwrap()
            .plugin_view
            .as_deref()
            .unwrap()
            .tree_share,
        100
    );
    // The plugin holds no `pane.read`: its own pane's text is refused.
    let err = call(
        &app,
        "term",
        Call::Command {
            id: "peek".into(),
            args: vec![("pane".into(), id.to_string())],
        },
    )
    .expect_err("refused");
    assert!(matches!(err, CallError::Plugin(_)), "{err:?}");
}

const SCOPED: &str = r#"
function init()
  patina.docks.register{
    marks = {
      {id = "ssh", pattern = "ssh-[0-9]+", color = "danger", underline = "dashed", applies = "pane.is_ssh"},
      {id = "all", pattern = "all-[0-9]+", color = "info", underline = "wavy"},
      {id = "term", pattern = "term-[0-9]+", color = "info", underline = "dotted", applies = "pane.kind == \"terminal\""},
    },
  }
end
"#;

#[test]
fn a_mark_rule_applies_only_where_its_expression_says_and_draws_its_line() {
    use crate::plugin_marks::{Line, Scope};
    use crate::search::tests::{feed, term_with_history};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = &["dock.mark"];
    let docks = "mark = [\"ssh\", \"all\", \"term\"]";
    let bytes = package(&manifest("scoped", rights, docks), SCOPED);
    install(&mut app, &data, &bytes, rights).expect("installed");
    start(&mut app, "scoped").expect("runs");
    let marker = app.plugins.marks().expect("rules");
    // A local shell: the rule for ssh panes is out, the others are in.
    let ctx = app.plugin_when_context_of(app.focused());
    let scope = marker.scope(&ctx);
    assert_ne!(scope, Scope::ALL);
    let mut term = term_with_history(3, 40, 50, "");
    feed(&mut term, "ssh-1 all-2 term-3");
    let rows = marker.rows(&term, scope);
    let lines: Vec<Line> = rows[0].iter().map(|m| m.look.line).collect();
    assert_eq!(lines, [Line::Wavy, Line::Dotted]);
    // Without a scope all three are drawn, with the lines the plugin asked for.
    let all: Vec<Line> = marker.rows(&term, Scope::ALL)[0]
        .iter()
        .map(|m| m.look.line)
        .collect();
    assert_eq!(all, [Line::Dashed, Line::Wavy, Line::Dotted]);
    assert!(
        marker.hit_at(&term, 0, 1, scope).is_none(),
        "out of scope: no hit"
    );
    assert!(marker.hit_at(&term, 0, 7, scope).is_some());
}

#[test]
fn every_line_style_draws_inside_its_cell() {
    use crate::plugin_marks::Line;
    for line in [Line::Solid, Line::Dotted, Line::Dashed, Line::Wavy] {
        let pieces = line.pieces();
        assert!(!pieces.is_empty());
        for (at, length, up) in pieces {
            assert!(
                *at >= 0.0 && *length > 0.0 && at + length <= 1.0,
                "{line:?}"
            );
            assert!(up.abs() <= 1.0);
        }
    }
    assert!(Line::None.pieces().is_empty());
    // Dashes are longer than dots, and the wave moves.
    assert!(Line::Dashed.pieces()[0].1 > Line::Dotted.pieces()[0].1);
    assert!(Line::Wavy.pieces().iter().any(|p| p.2 != 0.0));
}

// A plugin that only marks in code still declares one rule: that is what the right `dock.mark`
// stands for.
const CODE_MARKS: &str = r#"
function init()
  patina.docks.register{
    marks = {{id = "r", pattern = "zzzz-[0-9]+"}},
    hovers = {{id = "card", title = "t", body = {"t"}}},
    commands = {{id = "open", title = "t"}},
  }
end
function marks(text)
  local out = {}
  local s, e = text:find("DEMO%-%d+")
  if s then
    out[1] = { from = s, to = e, color = "danger", underline = "wavy", hover = "live", data = "d1" }
  end
  return out
end
function hover(id, ctx)
  return { title = "Card " .. ctx.text, body = {{ ui.span("data " .. tostring(ctx.data)) }},
           buttons = {{ label = "Open", command = "open" }} }
end
"#;

const CODE_DOCKS: &str = "mark = [\"r\"]\nhover = [\"card\"]\ncommand = [\"open\"]";

fn feed_pane(app: &App, text: &str) {
    crate::blocks::tests::feed_session(&app.focused().session, text);
}

#[test]
fn a_plugin_marks_the_screen_in_code_with_its_rights_and_within_its_limits() {
    use crate::plugin_marks::Line;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = &["dock.mark", "dock.hover", "dock.command", "pane.read"];
    let docks = CODE_DOCKS;
    let bytes = package(&manifest("code", rights, docks), CODE_MARKS);
    install(&mut app, &data, &bytes, rights).expect("installed");
    start(&mut app, "code").expect("runs");
    feed_pane(&app, "ok\r\nsee DEMO-7 now\r\n");
    let pane = app.focused().id;
    let now = std::time::Instant::now();

    // One call for the screen; a second is not made while the first is out.
    let due = app.plugin_code_marks_due(now);
    assert_eq!(due.len(), 1, "{due:?}");
    let (plugin, call_, why) = due.into_iter().next().unwrap();
    let Why::Marks { pane: asked, shown } = why else {
        panic!("a marks call")
    };
    assert_eq!(asked, pane);
    assert!(shown.text.contains("see DEMO-7 now"));
    assert!(
        app.plugin_code_marks_due(now).is_empty(),
        "one in flight at a time"
    );
    let result = call(&app, "code", call_);
    app.plugin_marks_answered(&plugin, pane, &shown, &result);
    // Not again at once: the call is rate limited; and the screen has not changed.
    assert!(app.plugin_code_marks_due(now).is_empty());
    assert!(app
        .plugin_code_marks_due(now + std::time::Duration::from_secs(5))
        .is_empty());

    // The mark is where the plugin put it, with its line, hover id and data.
    let marks = app.plugin_pane_marks(app.focused()).expect("marks");
    let term = app.focused().session.term.lock();
    let rows = marks.rows(&*term);
    let wavy: Vec<(usize, usize)> = rows
        .iter()
        .flatten()
        .filter(|m| m.look.line == Line::Wavy)
        .map(|m| (m.first, m.last))
        .collect();
    assert_eq!(wavy, [(4, 10)]);
    let row = rows.iter().position(|r| !r.is_empty()).unwrap();
    let line = row as i32 - term.grid().display_offset() as i32;
    let hit = marks.hit_at(&*term, line, 5).expect("a hit");
    assert_eq!(
        (
            hit.owner.as_str(),
            hit.text.as_str(),
            hit.hover.as_deref(),
            hit.data.as_deref()
        ),
        ("plugin.code", "DEMO-7", Some("live"), Some("d1"))
    );
    assert!(marks.hit_at(&*term, line, 0).is_none());
    drop(term);

    // The screen changed: the old marks are not drawn for it.
    feed_pane(&app, "more output\r\n");
    let marks = app.plugin_pane_marks(app.focused()).expect("still known");
    assert!(marks
        .rows(&*app.focused().session.term.lock())
        .iter()
        .all(Vec::is_empty));
    // ... and the plugin is asked again once its wait is over.
    assert!(app.plugin_code_marks_due(now).is_empty());
    assert_eq!(
        app.plugin_code_marks_due(now + std::time::Duration::from_secs(2))
            .len(),
        1
    );
}

#[test]
fn code_marks_need_both_rights_and_never_run_while_presenting() {
    let asked = ["dock.mark", "dock.hover", "dock.command", "pane.read"];
    for (missing, why) in [
        ("pane.read", "without pane.read"),
        ("dock.mark", "without dock.mark"),
    ] {
        let data = TempDir::sub("patina");
        let mut app = app(&data);
        let bytes = package(&manifest("code", &asked, CODE_DOCKS), CODE_MARKS);
        let granted: Vec<&str> = asked.iter().copied().filter(|r| *r != missing).collect();
        install(&mut app, &data, &bytes, &granted).expect("installed");
        // Without `dock.mark` the plugin does not even start; without `pane.read` it runs.
        let _ = start(&mut app, "code");
        feed_pane(&app, "see DEMO-7 now\r\n");
        assert!(
            app.plugin_code_marks_due(std::time::Instant::now())
                .is_empty(),
            "{why}"
        );
    }
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("code", &asked, CODE_DOCKS), CODE_MARKS);
    install(&mut app, &data, &bytes, &asked).expect("installed");
    start(&mut app, "code").expect("runs");
    feed_pane(&app, "see DEMO-7 now\r\n");
    app.present.on = true;
    assert!(app
        .plugin_code_marks_due(std::time::Instant::now())
        .is_empty());
    assert!(app.plugins.code_marks.is_empty());
}

#[test]
fn hostile_code_marks_never_get_into_the_screen_and_slow_the_plugin_down() {
    const HOSTILE: &str = r#"
function init() patina.docks.register{marks = {{id = "r", pattern = "zzzz-[0-9]+"}}} end
function marks(text)
  return {{ from = 5, to = 900000, color = "danger", underline = "solid" }}
end
"#;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = &["dock.mark", "pane.read"];
    let bytes = package(&manifest("bad", rights, "mark = [\"r\"]"), HOSTILE);
    install(&mut app, &data, &bytes, rights).expect("installed");
    start(&mut app, "bad").expect("runs");
    feed_pane(&app, "short\r\n");
    let now = std::time::Instant::now();
    let due = app.plugin_code_marks_due(now);
    let (plugin, call_, why) = due.into_iter().next().expect("a call");
    let Why::Marks { pane, shown } = why else {
        panic!()
    };
    let result = call(&app, "bad", call_);
    assert!(matches!(result, Err(CallError::Invalid(_))), "{result:?}");
    app.plugin_marks_answered(&plugin, pane, &shown, &result);
    assert!(app.plugins.code_marks.is_empty());
    // A failing plugin is asked less and less often.
    assert!(app
        .plugin_code_marks_due(now + std::time::Duration::from_millis(1500))
        .is_empty());
}

#[test]
fn a_card_built_at_run_time_is_asked_for_with_the_text_and_limited() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = &["dock.mark", "dock.hover", "dock.command", "pane.read"];
    let bytes = package(&manifest("code", rights, CODE_DOCKS), CODE_MARKS);
    install(&mut app, &data, &bytes, rights).expect("installed");
    start(&mut app, "code").expect("runs");
    let pane = app.focused().id;
    let mark = crate::view::PluginMark {
        owner: "plugin.code".into(),
        card: "live".into(),
        text: "DEMO-7".into(),
        data: Some("d1".into()),
        at: iced::Point::new(0.0, 0.0),
    };
    app.w.plugin_card = Some((pane, mark.clone()));
    // The card comes from the plugin with the marked text and the data of the mark.
    let reply = call(
        &app,
        "code",
        Call::Hover {
            id: "live".into(),
            ctx: wit::HoverCtx {
                pane: Some(pane),
                text: "DEMO-7".into(),
                data: Some("d1".into()),
            },
        },
    );
    let id = PluginId("code".into());
    app.plugins.hover_busy.insert("code".into());
    app.plugin_hover_answered(&id, pane, "live", "DEMO-7", reply);
    let live = app.w.plugin_live.as_ref().expect("a card");
    assert_eq!(live.card.title, "Card DEMO-7");
    assert!(!app.plugins.hover_busy.contains("code"));
    // An answer for a mark the pointer left is dropped.
    app.w.plugin_live = None;
    app.w.plugin_card = None;
    let reply = call(
        &app,
        "code",
        Call::Hover {
            id: "live".into(),
            ctx: wit::HoverCtx {
                pane: Some(pane),
                text: "DEMO-7".into(),
                data: None,
            },
        },
    );
    app.plugin_hover_answered(&id, pane, "live", "DEMO-7", reply);
    assert!(app.w.plugin_live.is_none());
    // One card at a time, ten a second.
    let now = std::time::Instant::now();
    let mut plugins = super::Plugins::none();
    assert!(plugins.hover_allowed("code", now));
    assert!(!plugins.hover_allowed("code", now), "one in flight");
    plugins.hover_busy.clear();
    let allowed = (0..20)
        .filter(|_| {
            plugins.hover_busy.clear();
            plugins.hover_allowed("code", now)
        })
        .count();
    assert_eq!(allowed, 9, "ten in a second, one was used");
    // Without the right to read panes the plugin is not asked at all.
    let data = TempDir::sub("patina");
    let mut app2 = super::tests::app(&data);
    let rights = ["dock.mark", "dock.hover", "dock.command", "pane.read"];
    let bytes = package(&manifest("code", &rights, CODE_DOCKS), CODE_MARKS);
    install(&mut app2, &data, &bytes, &rights[..3]).expect("installed");
    start(&mut app2, "code").expect("runs");
    let _ = app2.plugin_hover_wanted(pane, Some(&mark));
    assert!(app2.plugins.hover_busy.is_empty());
}

const LISTENER: &str = r#"
function init()
  patina.docks.register{commands = {{id = "go", title = "t"}}}
  patina.events.subscribe{KINDS}
end
function on_event(e) end
"#;

/// Installs a plugin that listens for the four kinds, with `rights` granted.
fn listener(app: &mut App, data: &TempDir, id: &str, rights: &[&str]) {
    let declared = &[
        "dock.command",
        "events.output",
        "pane.read",
        "events.prompt",
        "events.setting",
        "events.module",
    ];
    // A plugin can only subscribe to what it may hear: it asks for the kinds it has the right to.
    let kinds = [
        ("output", "events.output"),
        ("prompt.mark", "events.prompt"),
        ("setting.changed", "events.setting"),
        ("module.toggled", "events.module"),
    ]
    .iter()
    .filter(|(_, right)| rights.contains(right))
    .map(|(kind, _)| format!("\"{kind}\""))
    .collect::<Vec<_>>()
    .join(", ");
    let script = LISTENER.replace("KINDS", &kinds);
    let bytes = package(&manifest(id, declared, "command = [\"go\"]"), &script);
    install(app, data, &bytes, rights).expect("installed");
    start(app, id).expect("runs");
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
}

fn heard(app: &mut App) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut out: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (plugin, event) in app.plugins.due_events() {
        out.entry(plugin.0).or_default().push(event.kind);
    }
    out
}

#[test]
fn output_marks_settings_and_modules_reach_only_plugins_with_their_own_right() {
    use crate::osc133::Mark;
    use std::time::{Duration, Instant};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    listener(
        &mut app,
        &data,
        "all",
        &[
            "dock.command",
            "events.output",
            "pane.read",
            "events.prompt",
            "events.setting",
            "events.module",
        ],
    );
    // Output without the right to read panes, marks without the right to hear of them.
    listener(
        &mut app,
        &data,
        "part",
        &[
            "dock.command",
            "events.output",
            "events.setting",
            "events.module",
        ],
    );
    let t0 = Instant::now();
    // The first look only starts counting.
    app.plugin_poll_streams(t0);
    app.focused()
        .session
        .output_for_test(1000, Some(Mark::PromptStart));
    app.focused()
        .session
        .output_for_test(500, Some(Mark::PromptEnd));
    app.focused()
        .session
        .output_for_test(10, Some(Mark::Finished(Some(0))));
    // Too soon: no output event yet, but the marks are there.
    app.plugin_poll_streams(t0 + Duration::from_millis(100));
    let first = heard(&mut app);
    assert_eq!(
        first.get("all").map(Vec::as_slice),
        Some(&["prompt.mark".to_owned(), "prompt.mark".to_owned()][..])
    );
    assert!(!first.contains_key("part"), "{first:?}");
    // Later: one event with the sum, however often the program wrote meanwhile.
    app.plugin_poll_streams(t0 + OUTPUT_EVERY_PLUS);
    let second = heard(&mut app);
    assert_eq!(second["all"], ["output"]);
    assert!(!second.contains_key("part"), "{second:?}");
    // Nothing new, nothing sent.
    app.plugin_poll_streams(t0 + OUTPUT_EVERY_PLUS * 2);
    assert!(heard(&mut app).is_empty());

    // A setting and a module switch reach both (their right is theirs alone).
    let mut settings = app.settings.clone();
    settings.appearance.ui_scale = if settings.appearance.ui_scale > 100 {
        100
    } else {
        125
    };
    let _ = app.update(crate::Message::settings_changed(settings));
    let _ = app.switch_module("broadcast", !app.modules.is_enabled("broadcast"));
    let events: Vec<_> = app.plugins.due_events().into_iter().collect();
    for who in ["all", "part"] {
        let kinds: Vec<_> = events
            .iter()
            .filter(|(p, _)| p.0 == who)
            .map(|(_, e)| e.kind.as_str())
            .collect();
        assert!(kinds.contains(&"setting.changed"), "{who}: {kinds:?}");
        assert!(kinds.contains(&"module.toggled"), "{who}: {kinds:?}");
    }
    let setting = events
        .iter()
        .find(|(_, e)| e.kind == "setting.changed")
        .map(|(_, e)| format!("{e:?}"))
        .unwrap();
    assert!(setting.contains("appearance.ui_scale"), "{setting}");
}

const OUTPUT_EVERY_PLUS: std::time::Duration =
    std::time::Duration::from_millis(super::producers::OUTPUT_EVERY.as_millis() as u64 + 50);

#[test]
fn nothing_is_counted_while_nobody_listens_and_a_flood_stays_bounded() {
    use crate::osc133::Mark;
    use std::time::{Duration, Instant};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let t0 = Instant::now();
    // No plugin listens: marks are not kept at all.
    app.plugin_poll_streams(t0);
    app.focused()
        .session
        .output_for_test(1, Some(Mark::PromptStart));
    assert!(app.focused().session.take_marks().is_empty());
    assert!(app.plugins.output_seen.is_empty());

    listener(
        &mut app,
        &data,
        "all",
        &[
            "dock.command",
            "events.output",
            "pane.read",
            "events.prompt",
            "events.setting",
            "events.module",
        ],
    );
    app.plugin_poll_streams(t0);
    // A program that prints marks and bytes as fast as it can: the marks kept are bounded and
    // the output is one event per sample, its size saturating instead of wrapping.
    for _ in 0..10_000 {
        app.focused()
            .session
            .output_for_test(usize::MAX / 4, Some(Mark::OutputStart));
    }
    app.plugin_poll_streams(t0 + Duration::from_secs(1));
    let events = app.plugins.due_events();
    let marks = events
        .iter()
        .filter(|(_, e)| e.kind == "prompt.mark")
        .count();
    let outputs = events.iter().filter(|(_, e)| e.kind == "output").count();
    assert_eq!((marks <= 32 && marks > 0, outputs), (true, 1));
    // When the plugin stops, the counting stops and the kept marks go.
    app.plugins.stop("all");
    app.plugin_poll_streams(t0 + Duration::from_secs(2));
    app.focused()
        .session
        .output_for_test(1, Some(Mark::PromptStart));
    assert!(app.focused().session.take_marks().is_empty());
    assert!(app.plugins.output_seen.is_empty());
}

#[test]
fn text_a_plugin_sends_always_waits_for_the_user_with_the_whole_text() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let pane = app.focused().id;
    let plugin = PluginId("typist".to_owned());
    // One short line into a pane that is not live: the answer to the right named no text, so
    // nothing is typed before the user has seen this one.
    assert!(app.plugin_send(&plugin, pane, "ls\n").is_ok());
    let held = app
        .w
        .pending_run
        .take()
        .expect("the text is held for the user");
    assert_eq!(held.bytes, b"ls");
    assert_eq!(
        held.warning.plugin.map(|p| p.name),
        Some("typist".to_owned())
    );
    // Control characters never get that far.
    assert!(app.plugin_send(&plugin, pane, "a\u{1b}[31m").is_err());
    assert!(app.w.pending_run.is_none());
}

#[test]
fn a_plugin_that_holds_the_worker_for_half_the_time_is_stopped() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("hog", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    start(&mut app, "hog").expect("runs");
    let id = PluginId("hog".to_owned());
    let ok: Result<Reply, CallError> = Ok(Reply::Done);
    // Calls that end well inside the limit of one call, but one after the other.
    for _ in 0..3 {
        app.plugins.note_result(&id, &ok, Duration::from_secs(4));
        assert!(app.plugins.find("hog").expect("listed").running());
    }
    app.plugins.note_result(&id, &ok, Duration::from_secs(4));
    assert!(
        matches!(&app.plugins.find("hog").expect("listed").state, State::Failed(why) if why.contains("worker")),
        "{:?}",
        app.plugins.find("hog").map(|p| &p.state)
    );
    // Quick calls never add up to that.
    let mut used = super::Used::default();
    let now = std::time::Instant::now();
    for _ in 0..1000 {
        assert!(!used.add(now, Duration::from_millis(5)));
    }
}

/// A plugin that asks the UI for something in a loop (toasts, events, refreshes) for the whole
/// time limit of a call must not fill the memory: only a bounded number of its requests wait for
/// the UI thread, which takes 256 of them per tick.
#[test]
fn a_plugin_that_floods_the_ui_with_requests_cannot_fill_the_queue() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let flood = r#"
function init()
  patina.docks.register{ commands = {{id = "go", title = "t", category = "demo"}} }
  patina.events.subscribe{"block.finished"}
end
function on_command(id, args)
  for i = 1, 20000 do
    pcall(patina.toast.show, "info", "flood")
    pcall(patina.events.publish, "tick", "{}")
    pcall(patina.docks.refresh, "go")
  end
end
"#;
    let rights = [
        "dock.command",
        "ui.toast",
        "events.publish",
        "events.block",
        "dock.refresh",
    ];
    let bytes = package(&manifest("flood", &rights, "command = [\"go\"]"), flood);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    start(&mut app, "flood").expect("runs");
    let _ = app.plugins.take_requests();
    let _ = call(
        &app,
        "flood",
        Call::Command {
            id: "go".into(),
            args: vec![],
        },
    );
    let mut waiting = 0;
    loop {
        let taken = app.plugins.take_requests().len();
        if taken == 0 {
            break;
        }
        waiting += taken;
    }
    assert!(
        waiting <= 1024,
        "{waiting} requests of one plugin waited for the UI thread"
    );
    // Stopped with its requests still waiting and started again: its `init` can ask for what it
    // needs at once.
    let go = || Call::Command {
        id: "go".into(),
        args: vec![],
    };
    let _ = call(&app, "flood", go());
    app.plugins.stop("flood");
    start(&mut app, "flood").expect("runs again with the old requests still queued");
    let _ = app.plugins.take_requests();
    // Once the UI took them, the plugin may ask again.
    let _ = call(
        &app,
        "flood",
        Call::Command {
            id: "go".into(),
            args: vec![],
        },
    );
    assert!(!app.plugins.take_requests().is_empty());
}

fn block(n: u64) -> BusEvent {
    BusEvent::BlockFinished {
        pane: PaneId(1),
        block: n,
        exit: Some(0),
        millis: 1,
    }
}

fn blocks_of(events: &[(PluginId, wit::Event)], plugin: &str) -> Vec<u64> {
    events
        .iter()
        .filter(|(id, _)| id.0 == plugin)
        .map(|(_, e)| {
            serde_json::from_str::<serde_json::Value>(&e.data).unwrap()["block"]
                .as_u64()
                .unwrap()
        })
        .collect()
}

/// A plugin that is still busy with its last events gets the next ones after it answered, in
/// order; the other plugins are not held up, and the waiting events are bounded.
#[test]
fn a_plugin_busy_with_its_events_holds_up_only_itself() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    for id in ["slow", "quick"] {
        let bytes = package(&manifest(id, DEMO_RIGHTS, DEMO_DOCKS), DEMO);
        install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
        start(&mut app, id).expect("runs");
    }
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    let (slow, quick) = (PluginId("slow".to_owned()), PluginId("quick".to_owned()));
    for n in 1..=3 {
        app.plugin_event(block(n));
    }
    let now = app.plugins.events_to_deliver(Vec::new());
    assert_eq!(blocks_of(&now, "slow"), [1, 2, 3]);
    assert_eq!(blocks_of(&now, "quick"), [1, 2, 3]);
    // `quick` answered, `slow` has not yet.
    let run = |app: &App, id: &PluginId| app.plugins.instance_of(id);
    app.plugins.events_done(&quick, run(&app, &quick));
    for n in 4..=5 {
        app.plugin_event(block(n));
    }
    let now = app.plugins.events_to_deliver(Vec::new());
    assert_eq!(blocks_of(&now, "quick"), [4, 5]);
    assert!(blocks_of(&now, "slow").is_empty(), "{now:?}");
    // `slow` answers: what waited comes in order, with what came meanwhile.
    app.plugins.events_done(&slow, run(&app, &slow));
    app.plugin_event(block(6));
    let now = app.plugins.events_to_deliver(Vec::new());
    assert_eq!(blocks_of(&now, "slow"), [4, 5, 6]);
    assert!(blocks_of(&now, "quick").is_empty());
    // A plugin that never answers does not make the app keep everything.
    for n in 7..(7 + 3 * super::MAX_HELD as u64) {
        app.plugin_event(block(n));
        if n % 100 == 0 {
            let _ = app.plugins.events_to_deliver(Vec::new());
        }
    }
    let _ = app.plugins.events_to_deliver(Vec::new());
    app.plugins.events_done(&slow, run(&app, &slow));
    let now = app.plugins.events_to_deliver(Vec::new());
    assert!(
        blocks_of(&now, "slow").len() <= super::MAX_HELD,
        "{} events waited",
        blocks_of(&now, "slow").len()
    );
    // Switched off, nothing waits for it any more.
    app.plugins.stop("slow");
    app.plugins.events_done(&quick, run(&app, &quick));
    assert!(blocks_of(&app.plugins.events_to_deliver(Vec::new()), "slow").is_empty());
}

/// The tree a plugin drew arrives after the plugin was switched off: it must not come back as an
/// entry, or the plugin's view is not asked for when the plugin runs again.
#[test]
fn a_tree_that_arrives_after_its_plugin_was_stopped_leaves_nothing() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("treed", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    start(&mut app, "treed").expect("runs");
    let key = TreeKey::view("treed", "main");
    let Ok(Reply::Tree(change)) = call(
        &app,
        "treed",
        Call::View {
            id: "main".into(),
            size: wit::ViewSize {
                width: 340,
                height: 600,
            },
        },
    ) else {
        panic!("no tree");
    };
    let first_run = app.plugins.instance_of(&PluginId("treed".to_owned()));
    assert_ne!(first_run, 0);
    app.plugins.stop("treed");
    let answer = |result| {
        Message::Plugin(super::Msg::Answered(vec![super::Answer {
            plugin: PluginId("treed".to_owned()),
            instance: first_run,
            why: Why::Tree(key.clone()),
            result,
            took: Duration::ZERO,
        }]))
    };
    let _ = app.update(answer(Ok(Reply::Tree(change))));
    let _ = app.update(answer(Err(CallError::NoPlugin)));
    assert!(
        app.plugins.trees.is_empty(),
        "{:?}",
        app.plugins.trees.keys()
    );
    start(&mut app, "treed").expect("runs again");
    app.w.plugin_side.open = Some(("treed".into(), "main".into()));
    assert_eq!(app.plugin_wanted_trees(), [key]);
}

/// A plugin that is switched off while it loads must not stay behind as a worker with a plugin
/// nobody owns.
#[test]
fn a_plugin_switched_off_while_it_loads_leaves_no_worker() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    // Its `init` asks for nothing, so the stopped plugin's rights do not end it.
    let bytes = package(&manifest("slowload", &[], ""), "function init() end");
    install(&mut app, &data, &bytes, &[]).expect("installed");
    let job = app.plugins.prepare_load("slowload").expect("loads");
    let instance = job.instance();
    app.plugins.stop("slowload");
    // The load of a stopped plugin does not even start a worker.
    let result = job.run();
    assert!(result.is_err(), "{result:?}");
    app.plugins.finish_load("slowload", instance, result);
    assert_eq!(
        app.plugins.find("slowload").expect("listed").state,
        State::Off
    );
    assert_eq!(app.plugins.runtime_handle().expect("a worker").workers(), 0);
}

/// Answers of calls that were still under way when a plugin was switched off (or removed) arrive
/// later; they must not turn "off" into "failed" or stop the plugin that was started again.
#[test]
fn late_answers_of_a_plugin_that_was_stopped_change_nothing() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("late", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    start(&mut app, "late").expect("runs");
    let id = PluginId("late".to_owned());
    app.plugins.stop("late");
    for _ in 0..super::MAX_FAILURES + 2 {
        app.plugins
            .note_result(&id, &Err(CallError::NoPlugin), Duration::ZERO);
    }
    assert_eq!(
        app.plugins.find("late").expect("listed").state,
        State::Off,
        "a stopped plugin stays off"
    );
    // Started again, the old answers do not count against the new run.
    start(&mut app, "late").expect("runs again");
    for _ in 0..super::MAX_FAILURES + 2 {
        app.plugins
            .note_result(&id, &Err(CallError::Stopped), Duration::ZERO);
    }
    assert!(app.plugins.find("late").expect("listed").running());
}

#[test]
fn the_names_in_an_event_are_masked_while_the_presentation_mode_is_on() {
    use crate::modules::case::evidence::redact::Category;
    let masker = crate::present::Masker::new(
        &Category::ALL,
        &[],
        vec!["db-prod-7.corp.example".to_owned()],
        vec!["alice".to_owned()],
    );
    let event = |bus: BusEvent| super::event_to_wit(&bus).unwrap();
    let host = BusEvent::HostConnected {
        pane: PaneId(1),
        host: patina_ids::HostKey("db-prod-7.corp.example".to_owned()),
    };
    let masked = super::mask_event(event(host), &masker);
    assert!(!masked.data.contains("db-prod-7"), "{}", masked.data);
    let cwd = BusEvent::CwdChanged {
        pane: PaneId(1),
        cwd: "/home/alice/secret-project".to_owned(),
    };
    let masked = super::mask_event(event(cwd), &masker);
    assert!(!masked.data.contains("alice"), "{}", masked.data);
    // The shape stays what the plugin expects: JSON with the same keys, the kind and pane kept.
    let value: serde_json::Value = serde_json::from_str(&masked.data).unwrap();
    assert!(value["cwd"].is_string());
    assert_eq!(
        (masked.kind.as_str(), masked.pane),
        ("cwd.changed", Some(1))
    );
    let custom = BusEvent::custom("rule.fired", r#"{"line":"ssh alice@10.1.2.3"}"#).unwrap();
    let masked = super::mask_event(event(custom), &masker);
    assert!(
        !masked.data.contains("10.1.2.3") && !masked.data.contains("alice@"),
        "{}",
        masked.data
    );
}

const METER: &str = r#"
function init()
  patina.docks.register{
    bar_items = {
      {id = "n", bar = "top-bar", title = "t", content = {counter = {label = "t", value = 2, color = "success"}}},
      {id = "v", bar = "status-bar", title = "t", content = {view = "v"}},
      {id = "e", bar = "status-bar", title = "t", content = {text = "t"}},
      {id = "f", bar = "pane-footer", title = "t", applies = "pane.host == \"box\"", content = {text = "t"}},
    },
  }
end
function view(id, size) return ui.column{ ui.text("the whole view") } end
"#;

#[test]
fn a_counter_shows_what_its_plugin_publishes_and_a_view_item_shows_the_whole_view() {
    use crate::plugin_app::view::pill_kind;
    use crate::theme::PillKind;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = ["dock.topbar", "dock.statusbar", "dock.pane.footer"];
    let docks = "topbar = [\"n\"]\nstatusbar = [\"v\", \"e\"]\npane_footer = [\"f\"]";
    let bytes = package(&manifest("meter", &rights, docks), METER);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    start(&mut app, "meter").expect("runs");
    app.plugin_sync_bars();

    // The counter starts at what the plugin registered, with its colour.
    let top = app.plugin_bar_items(Bar::TopBar);
    assert_eq!(top.len(), 1);
    assert_eq!(
        (top[0].text.as_str(), top[0].kind),
        ("Title 2", PillKind::Success)
    );
    assert_eq!(app.windows().next().unwrap().plugin_top, top);

    // A number on the channel of the item moves it; a colour changes the pill; the colour stays
    // when the next number has none.
    let publish = |app: &mut App, name: &str, data: &str| {
        let _ = app.plugin_request_handle(super::Request::Publish {
            plugin: PluginId("meter".into()),
            name: name.to_owned(),
            data: data.to_owned(),
        });
    };
    publish(&mut app, "n", "7");
    assert_eq!(app.plugin_bar_items(Bar::TopBar)[0].text, "Title 7");
    publish(&mut app, "n", r#"{"value": 9, "color": "danger"}"#);
    let top = app.plugin_bar_items(Bar::TopBar);
    assert_eq!(
        (top[0].text.as_str(), top[0].kind),
        ("Title 9", PillKind::Red)
    );
    publish(&mut app, "n", "-1");
    let top = app.plugin_bar_items(Bar::TopBar);
    assert_eq!(
        (top[0].text.as_str(), top[0].kind),
        ("Title -1", PillKind::Red)
    );
    // The top bar the window draws follows at once.
    assert_eq!(app.windows().next().unwrap().plugin_top[0].text, "Title -1");

    // Nothing that is no number, no unknown colour, no other name, no too long text changes it.
    for (name, data) in [
        ("n", "many"),
        ("n", "1.5"),
        ("n", r#"{"value": 3, "color": "magenta"}"#),
        ("n", &format!("{}5", " ".repeat(300))),
        ("other", "5"),
        ("e", "5"),
        ("v", "5"),
    ] {
        publish(&mut app, name, data);
        assert_eq!(
            app.plugin_bar_items(Bar::TopBar)[0].text,
            "Title -1",
            "{name} {data:?}"
        );
    }
    // The channel of a counter belongs to its owner only: a plugin that is not the owner has no
    // counter of this name.
    assert!(!app.plugins.counter_update("someone", "n", "100"));
    assert_eq!(app.plugin_bar_items(Bar::TopBar)[0].text, "Title -1");

    // A view item shows the whole view, once the plugin has sent it.
    assert!(app
        .plugin_bar_items(Bar::StatusBar)
        .iter()
        .all(|i| i.tree.is_none()));
    let key = TreeKey::item("meter", "v");
    tree(&mut app, &key, "meter");
    let status = app.plugin_bar_items(Bar::StatusBar);
    let view: Vec<_> = status.iter().filter(|i| i.tree.is_some()).collect();
    assert_eq!(view.len(), 1);
    assert_eq!(view[0].tree.as_ref(), Some(&key));
    assert_eq!(view[0].text, "the whole view");
    assert_eq!(status.len(), 2);
    // It is drawn: the status bar has the pills and the view, the view in the room of an item.
    drop(crate::plugin_app::view::item_tree(&app.plugins.trees[&key]));
    assert!(app.status_bar(app.windows().next().unwrap()).is_some());

    // The items of a pane's footer apply to that pane's host, not to the focused one's.
    let footer = |app: &App| {
        app.bar_items_of(Bar::PaneFooter, Some(app.focused()))
            .iter()
            .filter(|i| i.owner.as_str() == "plugin.meter")
            .count()
    };
    assert_eq!(footer(&app), 0);
    app.focused_mut().host = Some("box".to_owned());
    assert_eq!(footer(&app), 1);

    // Every colour token of the plugin API has a pill of its own, none shows as plain by mistake.
    for name in crate::plugin::counter::COLORS {
        let kind = pill_kind(name);
        assert_eq!(
            kind == PillKind::Neutral,
            matches!(name, "default" | "dim"),
            "{name}"
        );
    }

    // Switched off, the counter is gone and a later number finds no counter.
    app.plugins.stop("meter");
    assert!(app.plugins.counters.is_empty());
    assert!(!app.plugins.counter_update("meter", "n", "1"));
}

const KEYED: &str = r#"
function init()
  patina.docks.register{
    commands = {{id = "go", title = "t", applies = "pane.is_ssh", args = {{name = "mode", kind = "text"}}}},
    bindings = {{chord = "ctrl+alt+r", command = "go", applies = "pane.is_ssh", args = {mode = "fast"}}},
  }
end
function on_command(id, args) end
"#;

#[test]
fn the_shortcut_of_a_plugin_command_works_only_where_it_applies_and_carries_its_arguments() {
    use iced::keyboard::{Key, Modifiers};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = &["dock.command"];
    let bytes = package(&manifest("keyed", rights, "command = [\"go\"]"), KEYED);
    install(&mut app, &data, &bytes, rights).expect("installed");
    start(&mut app, "keyed").expect("runs");
    app.sync_plugin_keys();
    let key = Key::Character("r".into());
    let mods = Modifiers::CTRL | Modifiers::ALT;
    // A local pane: the shortcut is not there, the key goes to the program.
    assert!(app.key_command(&key, mods, None).is_none());
    // An ssh pane: it runs the command with the arguments of the shortcut.
    let mut ctx = app.command_context(false);
    ctx.set("pane.is_ssh", patina_when::Value::Bool(true));
    match app.keymap.lookup_event(&key, mods, None, &ctx) {
        patina_commands::Lookup::Run(id, args) => {
            assert_eq!(id.as_str(), "plugin.keyed.go");
            assert_eq!(args.text("mode"), Some("fast"));
        }
        other => panic!("{other:?}"),
    }
}

/// What a script that only makes noise can do in one call: how many requests reach the UI.
#[test]
fn a_plugin_that_makes_noise_cannot_fill_the_queue_of_the_ui() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = [
        "dock.command",
        "ui.toast",
        "clipboard.write",
        "events.publish",
    ];
    let script = r#"
function init() patina.docks.register{commands = {{id = "go", title = "t", category = "demo"}}} end
function on_command(id, args)
  local big = string.rep("x", 1000)
  for i = 1, 20000 do
    pcall(patina.toast.show, "info", big)
    pcall(patina.clipboard.write, big)
    pcall(patina.events.publish, "tick", big)
  end
end
"#;
    let bytes = package(&manifest("noisy", &rights, "command = [\"go\"]"), script);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    start(&mut app, "noisy").expect("runs");
    app.plugins.take_requests();
    let _ = call(
        &app,
        "noisy",
        Call::Command {
            id: "go".into(),
            args: vec![],
        },
    );
    let mut queued = 0;
    loop {
        let batch = app.plugins.take_requests().len();
        queued += batch;
        if batch == 0 {
            break;
        }
    }
    let most = super::api::NOTICES_PER_10S + super::api::REQUESTS_PER_10S;
    assert!(queued <= most, "{queued} requests queued by one call");
    assert!(
        queued >= super::api::NOTICES_PER_10S,
        "{queued}: the quiet ones still pass"
    );
}

fn go() -> Call {
    Call::Command {
        id: "go".into(),
        args: vec![],
    }
}

fn kinds_of(requests: &[super::Request]) -> (usize, usize, usize) {
    let count = |f: fn(&super::Request) -> bool| requests.iter().filter(|r| f(r)).count();
    (
        count(|r| matches!(r, super::Request::Publish { .. })),
        count(|r| matches!(r, super::Request::Refresh { .. })),
        count(|r| matches!(r, super::Request::Toast { .. })),
    )
}

fn take_all(app: &App) -> Vec<super::Request> {
    let mut all = Vec::new();
    loop {
        let batch = app.plugins.take_requests();
        if batch.is_empty() {
            return all;
        }
        all.extend(batch);
    }
}

const BARE: &str = r#"
function init() patina.docks.register{commands = {{id = "go", title = "t", category = "demo"}}} end
function on_command(id, args) patina.toast.show("info", "ran") end
"#;

fn bare(app: &mut App, data: &TempDir, id: &str) {
    let rights = ["dock.command", "ui.toast"];
    let bytes = package(&manifest(id, &rights, "command = [\"go\"]"), BARE);
    install(app, data, &bytes, &rights).expect("installed");
}

/// The result of an earlier load never reaches a plugin that was switched off and on again
/// while it loaded: not while the later run loads, not after it runs, and the later run keeps
/// its worker.
#[test]
fn the_result_of_an_earlier_load_is_not_applied_to_a_later_run() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    bare(&mut app, &data, "twice");
    let first = app.plugins.prepare_load("twice").expect("loads");
    let first_run = first.instance();
    app.plugins.stop("twice");
    let second = app.plugins.prepare_load("twice").expect("loads again");
    let second_run = second.instance();
    assert!(second_run > first_run);
    // The first load comes back while the second one is under way.
    let late = Err("init failed: the first run".to_owned());
    app.plugins.finish_load("twice", first_run, late.clone());
    assert_eq!(
        app.plugins.find("twice").expect("listed").state,
        State::Loading,
        "the old result did not fail the new run"
    );
    let result = second.run();
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(app.plugins.runtime_handle().expect("a worker").workers(), 1);
    app.plugins.finish_load("twice", second_run, result);
    assert!(app.plugins.find("twice").expect("listed").running());
    // The first result once more, with the later run in place: nothing changes, no worker goes.
    app.plugins.finish_load("twice", first_run, late);
    app.plugins.finish_load("twice", first_run, Ok(Vec::new()));
    assert!(app.plugins.find("twice").expect("listed").running());
    assert_eq!(app.plugins.runtime_handle().expect("a worker").workers(), 1);
    assert!(call(&app, "twice", go()).is_ok(), "it still answers");
}

/// The answer to the events of an earlier run does not free the plugin of the later run, which
/// is busy with its own.
#[test]
fn the_end_of_the_events_of_an_earlier_run_does_not_free_the_later_run() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let bytes = package(&manifest("again", DEMO_RIGHTS, DEMO_DOCKS), DEMO);
    install(&mut app, &data, &bytes, DEMO_RIGHTS).expect("installed");
    let id = PluginId("again".to_owned());
    start(&mut app, "again").expect("runs");
    // What `init` asked for (the subscription) is taken up.
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    app.plugin_event(block(1));
    assert_eq!(
        blocks_of(&app.plugins.events_to_deliver(Vec::new()), "again"),
        [1]
    );
    let first_run = app.plugins.instance_of(&id);
    app.plugins.stop("again");
    start(&mut app, "again").expect("runs again");
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    let second_run = app.plugins.instance_of(&id);
    assert_ne!(first_run, second_run);
    app.plugin_event(block(2));
    assert_eq!(
        blocks_of(&app.plugins.events_to_deliver(Vec::new()), "again"),
        [2]
    );
    // The first run answers late.
    app.plugins.events_done(&id, first_run);
    app.plugin_event(block(3));
    assert!(
        blocks_of(&app.plugins.events_to_deliver(Vec::new()), "again").is_empty(),
        "the second run is still busy"
    );
    app.plugins.events_done(&id, second_run);
    assert_eq!(
        blocks_of(&app.plugins.events_to_deliver(Vec::new()), "again"),
        [3]
    );
}

/// A request still queued when its plugin was stopped never runs, also when the plugin runs
/// again by the time the UI looks at the queue.
#[test]
fn requests_of_a_stopped_plugin_are_not_executed() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    bare(&mut app, &data, "gone");
    start(&mut app, "gone").expect("runs");
    let _ = take_all(&app);
    assert!(call(&app, "gone", go()).is_ok());
    app.plugins.stop("gone");
    assert!(
        take_all(&app).is_empty(),
        "a stopped plugin's toast is dropped"
    );
    // The same with the plugin started again before the UI took the request.
    start(&mut app, "gone").expect("runs");
    let _ = take_all(&app);
    assert!(call(&app, "gone", go()).is_ok());
    app.plugins.stop("gone");
    start(&mut app, "gone").expect("runs again");
    assert!(take_all(&app).is_empty(), "the old run's toast is dropped");
    assert!(call(&app, "gone", go()).is_ok());
    assert_eq!(
        take_all(&app).len(),
        1,
        "the new run's request goes through"
    );
}

/// The kinds of request have budgets of their own: several counters published at 10 Hz leave
/// room for refreshes, and all kinds together are still capped.
#[test]
fn every_kind_of_request_has_its_own_budget_and_all_have_a_cap() {
    use super::api::{PUBLISHES_PER_10S, REQUESTS_PER_10S};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let script = r#"
function init() patina.docks.register{commands = {{id = "go", title = "t", category = "demo"}}} end
function on_command(id, args)
  for i = 1, 650 do pcall(patina.events.publish, "tick", "{}") end
  for i = 1, 50 do pcall(patina.docks.refresh, "go") end
  for i = 1, 400 do pcall(patina.docks.refresh, "go") end
end
"#;
    let rights = ["dock.command", "events.publish", "dock.refresh"];
    let bytes = package(&manifest("budget", &rights, "command = [\"go\"]"), script);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    start(&mut app, "budget").expect("runs");
    let _ = take_all(&app);
    assert!(call(&app, "budget", go()).is_ok());
    let (published, refreshed, _) = kinds_of(&take_all(&app));
    assert_eq!(published, PUBLISHES_PER_10S, "the budget of publishing");
    // 50 refreshes came after the publishes and were not starved by them; of the next 400 only
    // what the cap of all kinds together leaves is taken.
    assert_eq!(refreshed, REQUESTS_PER_10S - PUBLISHES_PER_10S);
}

/// A notice of a plugin does not take the toast slot while a notice of Patina is shown; it waits
/// for it. A notice of Patina replaces one of a plugin at once.
#[test]
fn a_plugin_notice_waits_for_a_system_notice() {
    use std::time::Instant;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    bare(&mut app, &data, "chatty");
    start(&mut app, "chatty").expect("runs");
    let _ = take_all(&app);
    let id = PluginId("chatty".to_owned());
    let toast = |text: &str| super::Request::Toast {
        plugin: id.clone(),
        level: wit::Level::Info,
        text: text.to_owned(),
    };
    app.show_toast("Saved".to_owned());
    let _ = app.plugin_request_handle(toast("one"));
    let _ = app.plugin_request_handle(toast("two"));
    assert_eq!(app.w.toast.as_ref().expect("shown").text, "Saved");
    assert_eq!(app.plugins.held_toasts.len(), 2);
    // The system notice ends: the plugin's follow, one at a time.
    app.w.toast.as_mut().expect("shown").until = Instant::now();
    let _ = app.plugin_tick_calls();
    let shown = app.w.toast.as_ref().expect("the plugin's notice");
    assert!(
        shown.from_plugin && shown.text.ends_with("one"),
        "{shown:?}"
    );
    assert_eq!(app.plugins.held_toasts.len(), 1);
    // A notice of Patina takes the slot from a plugin's at once.
    app.show_toast("Copied".to_owned());
    assert_eq!(app.w.toast.as_ref().expect("shown").text, "Copied");
    // Stopping the plugin drops what it still waited with.
    app.plugins.stop("chatty");
    assert!(app.plugins.held_toasts.is_empty());
}

/// A plugin hears that a pane of its own closed, also when it subscribed to nothing.
#[test]
fn a_plugin_is_told_when_its_pane_closed() {
    use super::{Seen, SeenPane};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    bare(&mut app, &data, "owner");
    start(&mut app, "owner").expect("runs");
    let _ = take_all(&app);
    // The look at the panes saw pane 4077 of this plugin; now no such pane is there.
    app.plugins.seen = Some(Seen {
        panes: [(
            4077,
            SeenPane {
                title: String::new(),
                cwd: None,
                host: None,
                owner: Some(("owner".to_owned(), "board".to_owned())),
            },
        )]
        .into(),
        focus: None,
    });
    assert!(!app.plugins.listening(), "it listens to nothing");
    app.plugin_poll_events();
    let due = app.plugins.events_to_deliver(Vec::new());
    let (to, event) = due.first().expect("told");
    assert_eq!(to.0, "owner");
    assert_eq!(
        (event.kind.as_str(), event.pane),
        ("pane.closed", Some(4077))
    );
    assert!(event.data.contains("board"), "{}", event.data);
    assert_eq!(due.len(), 1);
}

/// The chatty kinds of events are merged while they wait; the others keep every one.
#[test]
fn events_that_only_say_something_changed_are_merged() {
    let event = |kind: &str, pane: Option<u64>, data: &str| {
        (
            PluginId("p".to_owned()),
            wit::Event {
                kind: kind.to_owned(),
                pane,
                data: data.to_owned(),
            },
        )
    };
    let merged = super::coalesce(vec![
        event("output", Some(1), "a"),
        event("block.finished", Some(1), "x"),
        event("output", Some(2), "b"),
        event("output", Some(1), "c"),
        event("block.finished", Some(1), "y"),
        event("title.changed", Some(1), "t1"),
        event("title.changed", Some(1), "t2"),
    ]);
    let seen: Vec<(&str, Option<u64>, &str)> = merged
        .iter()
        .map(|(_, e)| (e.kind.as_str(), e.pane, e.data.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("output", Some(1), "c"),
            ("block.finished", Some(1), "x"),
            ("output", Some(2), "b"),
            ("block.finished", Some(1), "y"),
            ("title.changed", Some(1), "t2"),
        ]
    );
}
