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

use super::{Deps, Plugins, State, TreeKey};
use crate::plugin::archive;
use crate::plugin::install::{self, InstallError};
use crate::rights_gate::Engine;
use crate::test_dir::TempDir;
use crate::App;

/// An engine that allows everything: what the consent does not grant never reaches it.
struct AllowAll;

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

const WAIT: Duration = Duration::from_secs(60);

fn manifest(id: &str, rights: &[&str], docks: &str) -> String {
    let mut m = format!(
        "id = \"{id}\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = 7\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A demo plugin.\"\nscript = \"main.lua\"\n"
    );
    for r in rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    m += &format!("\n[docks]\n{docks}\n\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n");
    m
}

fn package(manifest: &str, script: &str) -> Vec<u8> {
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

fn app(data: &TempDir) -> App {
    let mut app = crate::test_env::app();
    let deps = Deps {
        engine: Arc::new(AllowAll),
        ..Deps::inert()
    };
    app.plugins = Plugins::new(Some(data.path().to_path_buf()), false, deps);
    app
}

/// The user installs `bytes` and grants `granted`, then the plugins are listed again.
fn install(
    app: &mut App,
    data: &TempDir,
    bytes: &[u8],
    granted: &[&str],
) -> Result<String, InstallError> {
    let review = install::inspect(bytes, data.path())?;
    let granted: BTreeSet<String> = granted.iter().map(|r| (*r).to_owned()).collect();
    let installed = install::commit(
        &review,
        Some(&granted),
        Some(&BTreeSet::new()),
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
fn start(app: &mut App, id: &str) -> Result<(), String> {
    let job = app.plugins.prepare_load(id).ok_or("it does not load")?;
    let result = job.run();
    app.plugins.finish_load(id, result);
    match &app.plugins.find(id).expect("listed").state {
        State::Running => Ok(()),
        State::Failed(why) => Err(why.clone()),
        other => Err(format!("{other:?}")),
    }
}

fn call(app: &App, id: &str, call: Call) -> Result<Reply, CallError> {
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
    let hit = marker.hit_at(&term, 1, 5).expect("a mark");
    assert_eq!(
        (hit.owner.as_str(), hit.hover.as_deref(), hit.text.as_str()),
        ("plugin.marks", Some("card"), "TKT-42")
    );
    assert_eq!(marker.rows(&term)[1].len(), 1);

    // The card is shown only for the pointer's mark, in its pane, while the plugin runs.
    let mark = crate::view::PluginMark {
        owner: hit.owner,
        card: "card".into(),
        text: hit.text,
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
    }];
    let _ = app.plugin_page_message(Page::Repos(Ok((rows, None))));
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
    let _ = app.plugin_page_message(Page::Downloaded(Ok((Box::new(review), "Corp".into()))));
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
