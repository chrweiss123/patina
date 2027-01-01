// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin API 7.1 in the app: a plugin that starts a command of Patina (right `commands.patina`,
//! the manifest's list, the user's card), and the contributions that 7.1 added. Nothing here
//! touches the network, a keyring, ssh or the real home folder.

use std::sync::mpsc::sync_channel;
use std::time::Duration;

use patina_ids::PluginId;
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_rights::Scope;

use super::api::Request;
use super::tests::{app, install, package, start};
use crate::policy::{set_policy_for_test, Policy};
use crate::rights_app::{self, Answer};
use crate::rights_card;
use crate::test_dir::TempDir;
use crate::App;

/// A manifest of API 7.1 with the rights and the Patina commands given.
pub(super) fn manifest_71(id: &str, rights: &[&str], commands: &[&str], extra: &str) -> String {
    let mut m = format!(
        "id = \"{id}\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = \"7.1\"\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A demo plugin.\"\nscript = \"main.lua\"\n"
    );
    for r in rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    if !commands.is_empty() {
        let list: Vec<String> = commands.iter().map(|c| format!("{c:?}")).collect();
        m += &format!("\n[commands]\npatina = [{}]\n", list.join(", "));
    }
    m += extra;
    m += "\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n";
    m
}

/// Installs and starts a script plugin that does nothing by itself.
fn running(app: &mut App, data: &TempDir, id: &str, rights: &[&str], commands: &[&str]) {
    // A plugin has to register something in `init`: one command that does nothing.
    let rights: Vec<&str> = rights.iter().copied().chain(["dock.command"]).collect();
    let bytes = package_plain(&manifest_71(
        id,
        &rights,
        commands,
        "\n[docks]\ncommand = [\"noop\"]\n",
    ));
    install(app, data, &bytes, &rights).expect("installed");
    start(app, id).expect("runs");
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
}

fn package_plain(manifest: &str) -> Vec<u8> {
    package(
        manifest,
        "function init() patina.docks.register{commands = {{id = \"noop\", title = \"t\", category = \"demo\"}}} end\n",
    )
}

/// `commands.run` of the plugin, as the worker sends it to the UI thread.
fn run(app: &mut App, plugin: &str, id: &str, args: &[(&str, &str)]) -> Result<(), wit::Error> {
    let (reply, answer) = sync_channel(1);
    let _ = app.plugin_request_handle(Request::Run {
        plugin: PluginId(plugin.to_owned()),
        id: id.to_owned(),
        args: args
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect(),
        reply,
    });
    answer
        .recv_timeout(Duration::from_secs(5))
        .expect("an answer")
}

fn denied(r: &Result<(), wit::Error>) -> bool {
    matches!(r, Err(e) if e.code == wit::ErrorCode::Denied)
}

fn answer(app: &mut App, answer: Answer) {
    let (asked, _, _) = rights_app::front().expect("a question is up");
    let _ = app.rights_message(rights_card::Msg::Answer(asked.id, answer));
}

pub(super) fn setup() {
    set_policy_for_test(Policy::unrestricted());
    rights_app::set_store_for_test(None);
    rights_app::set_arm_delay_for_test(Duration::ZERO);
}

#[test]
fn a_plugin_without_the_right_or_the_list_cannot_run_a_patina_command() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    // No right at all: the manifest cannot even name the commands, so the plugin is a 7.0 one.
    running(&mut app, &data, "plain", &["ui.toast"], &[]);
    assert!(denied(&run(&mut app, "plain", "tab.new", &[])));
    // The right and a list: a command that is not on the list stays out of reach.
    running(
        &mut app,
        &data,
        "listed",
        &["commands.patina"],
        &["tab.new"],
    );
    assert!(denied(&run(&mut app, "listed", "window.new", &[])));
    assert!(denied(&run(&mut app, "listed", "plugin.other.x", &[])));
    assert!(
        !rights_app::asking(),
        "nothing was asked for what is not allowed"
    );
}

#[test]
fn a_longer_command_list_in_an_update_is_a_new_question() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(&mut app, &data, "grows", &["commands.patina"], &["tab.new"]);
    let consent = crate::plugin::install::read_consent(data.path(), "grows");
    let rights = ["commands.patina", "dock.command"];
    let open = |list: &[&str]| {
        crate::plugin::archive::open(&package_plain(&manifest_71(
            "grows",
            &rights,
            list,
            "\n[docks]\ncommand = [\"noop\"]\n",
        )))
        .expect("opens")
        .manifest
    };
    let added = |list: &[&str]| crate::plugin::install::added_by(&consent, &open(list));
    assert_eq!(added(&["tab.new"]), (vec![], vec![]));
    assert_eq!(
        added(&["tab.new", "hosts.connect"]).0,
        ["commands.patina".to_owned()]
    );
}

#[test]
fn a_patina_command_runs_only_after_the_user_confirmed_it() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(
        &mut app,
        &data,
        "opener",
        &["commands.patina"],
        &["tab.new"],
    );
    let tabs = app.w.tabs.len();
    // The call is handed to the user: it returns, and nothing has happened yet.
    assert!(run(&mut app, "opener", "tab.new", &[]).is_ok());
    assert_eq!(app.w.tabs.len(), tabs);
    let (asked, _, _) = rights_app::front().expect("the card is up");
    assert_eq!(asked.prompt.right.as_str(), "commands.patina");
    assert_eq!(asked.prompt.resource.as_deref(), Some("tab.new"));
    assert!(asked.prompt.scopes.contains(&Scope::Always));
    // A yes for this once runs it once; the next call asks again.
    answer(&mut app, Answer::Allow(Scope::Once));
    assert_eq!(app.w.tabs.len(), tabs + 1);
    assert!(run(&mut app, "opener", "tab.new", &[]).is_ok());
    assert!(rights_app::front().is_some(), "asked again");
    assert_eq!(app.w.tabs.len(), tabs + 1);
    // "This session" is a standing answer for this command: it runs at once from then on.
    answer(&mut app, Answer::Allow(Scope::Session));
    assert_eq!(app.w.tabs.len(), tabs + 2);
    assert!(run(&mut app, "opener", "tab.new", &[]).is_ok());
    assert_eq!(app.w.tabs.len(), tabs + 3);
    assert!(rights_app::front().is_none());
}

#[test]
fn a_refusal_runs_nothing_and_holds_for_the_session() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(
        &mut app,
        &data,
        "refused",
        &["commands.patina"],
        &["tab.new"],
    );
    let tabs = app.w.tabs.len();
    assert!(run(&mut app, "refused", "tab.new", &[]).is_ok());
    answer(&mut app, Answer::Deny);
    assert_eq!(app.w.tabs.len(), tabs);
    assert!(rights_app::front().is_none());
    // Like every right that asks once: the no stands, the plugin is not asked again.
    assert!(denied(&run(&mut app, "refused", "tab.new", &[])));
    assert_eq!(app.w.tabs.len(), tabs);
}

#[test]
fn a_command_with_text_or_a_host_is_confirmed_for_one_run_only() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(
        &mut app,
        &data,
        "dialer",
        &["commands.patina"],
        &["hosts.connect"],
    );
    // The arguments are the command's own: an unknown one is refused before anyone is asked.
    let bad = run(
        &mut app,
        "dialer",
        "hosts.connect",
        &[("command", "rm -rf /")],
    );
    assert!(
        matches!(bad, Err(ref e) if e.code == wit::ErrorCode::Invalid),
        "{bad:?}"
    );
    assert!(!rights_app::asking());
    assert!(run(&mut app, "dialer", "hosts.connect", &[("host", "web01")]).is_ok());
    let (asked, _, _) = rights_app::front().expect("the card is up");
    assert_eq!(asked.prompt.right.as_str(), "commands.patina.risky");
    assert_eq!(
        asked.prompt.resource.as_deref(),
        Some("hosts.connect?host=web01")
    );
    assert_eq!(
        asked.prompt.scopes,
        vec![Scope::Once],
        "no \"always\" for it"
    );
    answer(&mut app, Answer::Deny);
    // An answer for one host is none for another.
    assert!(run(&mut app, "dialer", "hosts.connect", &[("host", "web02")]).is_ok());
    let (asked, _, _) = rights_app::front().expect("asked again");
    assert_eq!(
        asked.prompt.resource.as_deref(),
        Some("hosts.connect?host=web02")
    );
    answer(&mut app, Answer::Deny);
}

#[test]
fn the_policy_closes_patina_commands_and_the_commands_only_the_user_runs_stay_closed() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(
        &mut app,
        &data,
        "closed",
        &["commands.patina"],
        &["tab.new", "hosts.connect", "presentation.toggle"],
    );
    assert!(denied(&run(&mut app, "closed", "presentation.toggle", &[])));
    set_policy_for_test(Policy::denying(&["commands.patina.risky"]));
    assert!(denied(&run(
        &mut app,
        "closed",
        "hosts.connect",
        &[("host", "web01")]
    )));
    assert!(!rights_app::asking());
    set_policy_for_test(Policy::denying(&["commands.patina"]));
    assert!(denied(&run(&mut app, "closed", "tab.new", &[])));
    assert!(!rights_app::asking());
    set_policy_for_test(Policy::unrestricted());
}

#[test]
fn a_policy_line_that_names_the_command_holds_whatever_the_arguments_are() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(
        &mut app,
        &data,
        "lined",
        &["commands.patina"],
        &["tab.new", "hosts.connect"],
    );
    // `never` on the command: a call with an argument is refused as well, and nothing is asked.
    set_policy_for_test(Policy::rules(
        "never = [\"commands.patina.risky=hosts.connect\", \"commands.patina=tab.new\"]",
    ));
    assert!(denied(&run(
        &mut app,
        "lined",
        "hosts.connect",
        &[("host", "web01")]
    )));
    assert!(denied(&run(&mut app, "lined", "tab.new", &[])));
    assert!(!rights_app::asking());
    // `only` on the other command: this one is refused.
    set_policy_for_test(Policy::rules("only = [\"commands.patina=tab.new\"]"));
    assert!(denied(&run(
        &mut app,
        "lined",
        "hosts.connect",
        &[("host", "web01")]
    )));
    set_policy_for_test(Policy::unrestricted());
}

#[test]
fn hosts_connect_takes_a_host_of_the_inventory_or_a_checked_address_only() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(
        &mut app,
        &data,
        "dialer2",
        &["commands.patina"],
        &["hosts.connect"],
    );
    let panes = app.w.tabs.len();
    for bad in ["-oProxyCommand=sh", "a b", "$(id)", "a;b", ""] {
        assert!(
            run(&mut app, "dialer2", "hosts.connect", &[("host", bad)]).is_ok(),
            "{bad}"
        );
        if rights_app::front().is_some() {
            answer(&mut app, Answer::Allow(Scope::Once));
        }
        assert_eq!(app.w.tabs.len(), panes, "{bad:?} opened something");
    }
}

const TALLY: &str = r#"
function init()
  patina.docks.register{
    bar_items = {
      {id = "t", bar = "status-bar", title = "t", content = {counters = {
        {label = "t", value = 1, color = "success"},
        {label = "t", value = 2, color = "danger"},
      }}},
    },
  }
end
"#;

#[test]
fn a_status_bar_item_shows_several_coloured_counters_that_the_plugin_updates_together() {
    use super::tests::manifest;
    use crate::theme::PillKind;
    use patina_docks::Bar;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = ["dock.statusbar"];
    let bytes = package(&manifest("tally", &rights, "statusbar = [\"t\"]"), TALLY);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    start(&mut app, "tally").expect("runs");
    app.plugin_sync_bars();
    let shown = |app: &App| {
        app.plugin_bar_items(Bar::StatusBar)
            .iter()
            .map(|b| (b.text.clone(), b.kind))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown(&app),
        vec![
            ("Title 1".to_owned(), PillKind::Success),
            ("Title 2".to_owned(), PillKind::Red)
        ]
    );
    // One list moves them all; `null` leaves a counter as it is; a colour is per counter.
    assert!(app
        .plugins
        .counter_update("tally", "t", r#"[7, {"value": 9, "color": "warning"}]"#));
    assert_eq!(
        shown(&app),
        vec![
            ("Title 7".to_owned(), PillKind::Success),
            ("Title 9".to_owned(), PillKind::Orange)
        ]
    );
    assert!(app.plugins.counter_update("tally", "t", "[null, 3]"));
    assert_eq!(shown(&app)[0].0, "Title 7");
    assert_eq!(shown(&app)[1].0, "Title 3");
    // Anything that does not fit changes nothing: a single number, too many entries, a bad
    // entry (not even the good ones before it count), a colour that is none.
    for bad in [
        "5",
        "[1, 2, 3]",
        r#"[1, "x"]"#,
        r#"[1, {"value": 1, "color": "magenta"}]"#,
        "{}",
        "",
    ] {
        assert!(!app.plugins.counter_update("tally", "t", bad), "{bad:?}");
    }
    assert_eq!(shown(&app)[0].0, "Title 7");
}

#[test]
fn the_arguments_of_a_card_button_reach_the_command_and_cannot_forge_the_marked_text() {
    use super::app::card_command_args;
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let button = vec![pair("host", "web01"), pair("match", "forged")];
    assert_eq!(
        card_command_args(button.clone(), "real".into(), true),
        vec![pair("host", "web01"), pair("match", "real")]
    );
    // Without the right to read panes the marked text is not handed over, and the forged one
    // is gone as well.
    assert_eq!(
        card_command_args(button, "real".into(), false),
        vec![pair("host", "web01")]
    );
    assert!(card_command_args(Vec::new(), "x".into(), false).is_empty());
}

const BOARD: &str = r#"
function init()
  patina.docks.register{
    views = {{id = "main", title = "t", dock = "left"}, {id = "other", title = "t", dock = "left"}},
    commands = {{id = "go", title = "t", category = "demo"}},
    bar_items = {{id = "pill", bar = "status-bar", title = "t", content = {text = "t"}}},
    settings = {{ id = "general", title = "t", settings = {
      { key = "show", title = "t", kind = "flag", default = true } } }},
  }
end
function view(id, size) return ui.column{ ui.text("board") } end
"#;

/// A plugin of API 7.1 with a flag `show` that switches its view, command and pill.
fn board(app: &mut App, data: &TempDir, id: &str, extra_rights: &[&str]) {
    let mut rights = vec![
        "dock.sidebar",
        "dock.command",
        "dock.statusbar",
        "dock.settings",
        "settings",
    ];
    rights.extend(extra_rights);
    let manifest = manifest_71(
        id,
        &rights,
        &[],
        r#"
[docks]
sidebar = ["main", "other"]
command = ["go"]
statusbar = ["pill"]

[docks.enabled_by]
"sidebar.other" = "show"
"command.go" = "show"
"statusbar.pill" = "show"

[[settings]]
id = "general"
title = "t"

[[settings.items]]
key = "show"
title = "t"
kind = "flag"
default = true
"#,
    );
    install(app, data, &package(&manifest, BOARD), &rights).expect("installed");
    start(app, id).expect("runs");
    app.plugin_sync_bars();
}

#[test]
fn a_flag_setting_switches_the_contributions_the_manifest_ties_to_it() {
    use patina_docks::Bar;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    board(&mut app, &data, "switched", &[]);
    let views = |app: &App| app.plugins.active.views.len();
    let commands = |app: &App| app.plugins.active.commands.len();
    assert_eq!((views(&app), commands(&app)), (2, 1));
    assert_eq!(app.plugin_bar_items(Bar::StatusBar).len(), 1);
    // Off: the tied ones are gone, the view that is not tied stays.
    let api = app.plugins.find("switched").unwrap().api.clone().unwrap();
    api.set_setting("show", crate::plugin::manifest::SettingValue::Flag(false))
        .unwrap();
    app.plugins.rebuild();
    app.plugin_sync_bars();
    assert_eq!((views(&app), commands(&app)), (1, 0));
    assert_eq!(
        app.plugins.active.views[0].value.id.as_str(),
        "plugin.switched.main"
    );
    assert!(app.plugin_bar_items(Bar::StatusBar).is_empty());
    // On again: they come back.
    api.set_setting("show", crate::plugin::manifest::SettingValue::Flag(true))
        .unwrap();
    app.plugins.rebuild();
    assert_eq!((views(&app), commands(&app)), (2, 1));
}

#[test]
fn a_plugin_opens_only_its_own_views_and_not_too_often() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    board(&mut app, &data, "opener71", &["dock.open"]);
    let open = |app: &mut App, plugin: &str, view: &str| {
        let (reply, answer) = sync_channel(1);
        let _ = app.plugin_request_handle(Request::OpenView {
            plugin: PluginId(plugin.to_owned()),
            id: view.to_owned(),
            reply,
        });
        answer
            .recv_timeout(Duration::from_secs(5))
            .expect("an answer")
    };
    assert!(open(&mut app, "opener71", "main").is_ok());
    assert_eq!(
        app.w.plugin_side.open,
        Some(("opener71".to_owned(), "main".to_owned()))
    );
    // Open already: opening again does not close it.
    assert!(open(&mut app, "opener71", "main").is_ok());
    assert_eq!(
        app.w.plugin_side.open,
        Some(("opener71".to_owned(), "main".to_owned()))
    );
    // Another view of its own replaces it; ids that are not its views are refused.
    assert!(open(&mut app, "opener71", "other").is_ok());
    for bad in ["nope", "plugin.opener71.main", "../main", ""] {
        let r = open(&mut app, "opener71", bad);
        assert!(
            matches!(r, Err(ref e) if e.code == wit::ErrorCode::NotFound),
            "{bad}: {r:?}"
        );
    }
    // A plugin cannot open the view of another one by naming it.
    let r = open(&mut app, "someone-else", "main");
    assert!(
        matches!(r, Err(ref e) if e.code == wit::ErrorCode::NotFound),
        "{r:?}"
    );
    // Ten a minute.
    let mut refused = 0;
    for _ in 0..20 {
        if open(&mut app, "opener71", "main").is_err() {
            refused += 1;
        }
    }
    assert!(refused >= 8, "{refused}");
}

#[test]
fn the_host_of_a_pane_needs_its_right_and_is_masked_while_presenting() {
    use super::api::{PaneAnswer, PaneOp};
    use patina_plugin_host::wit::patina::plugin::types::PaneHost;
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(&mut app, &data, "hoster", &["pane.host"], &[]);
    let pane = app.focused().id;
    app.focused_mut().host = Some("db-prod-7.corp.example".to_owned());
    let ask = |app: &mut App, plugin: &str| {
        let (reply, answer) = sync_channel(1);
        let _ = app.plugin_request_handle(Request::Pane {
            plugin: PluginId(plugin.to_owned()),
            op: PaneOp::Host { pane },
            reply,
        });
        answer
            .recv_timeout(Duration::from_secs(5))
            .expect("an answer")
    };
    let Ok(PaneAnswer::Host(Some(PaneHost {
        name,
        user,
        protocol,
        port,
    }))) = ask(&mut app, "hoster")
    else {
        panic!("no host")
    };
    assert_eq!(
        (name.as_str(), user, protocol.as_str(), port),
        ("db-prod-7.corp.example", None, "ssh", None)
    );
    // Presenting: the screen hides the host and so does the answer.
    let _ = app.present_toggle();
    app.present_know(&["db-prod-7.corp.example"], &[]);
    assert!(app.present_masker().is_some(), "presenting");
    let Ok(PaneAnswer::Host(Some(masked))) = ask(&mut app, "hoster") else {
        panic!("no host")
    };
    assert!(!masked.name.contains("db-prod-7"), "{}", masked.name);
}

#[test]
fn a_plugin_that_listens_hears_the_language_change_and_the_others_do_not() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(&mut app, &data, "listener", &[], &[]);
    running(&mut app, &data, "deaf", &[], &[]);
    app.plugins.subscribe(
        &PluginId("listener".to_owned()),
        &[patina_plugin_host::limits::LOCALE_EVENT.to_owned()],
    );
    app.plugins.language_changed("de");
    let events = app.plugins.due_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, PluginId("listener".to_owned()));
    assert_eq!(events[0].1.kind, "locale.changed");
    assert_eq!(events[0].1.data, r#"{"language":"de"}"#);
}

#[test]
fn a_trusted_source_does_not_widen_the_list_of_patina_commands_unseen() {
    use crate::plugin::sources::quiet_trust;
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(&mut app, &data, "grows", &["commands.patina"], &["tab.new"]);
    let update = |list: &[&str]| {
        let rights = ["commands.patina", "dock.command"];
        let bytes = package_plain(&manifest_71(
            "grows",
            &rights,
            list,
            "\n[docks]\ncommand = [\"noop\"]\n",
        ));
        crate::plugin::install::inspect(&bytes, data.path()).expect("inspected")
    };
    let rights: std::collections::BTreeSet<String> = ["commands.patina", "dock.command"]
        .map(str::to_owned)
        .into();
    let none = std::collections::BTreeSet::new();
    let quiet = |list: &[&str]| quiet_trust(&update(list), &rights, &none, |_| false);
    // Fewer commands, or the same: nothing new is asked.
    assert!(quiet(&["tab.new"]));
    // A command the user never saw on the list is a new question, also for a trusted source.
    assert!(!quiet(&["tab.new", "hosts.connect"]));
}

#[test]
fn the_review_names_the_patina_commands_and_the_new_ones_of_an_update() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    running(&mut app, &data, "shown", &["commands.patina"], &["tab.new"]);
    let bytes = package_plain(&manifest_71(
        "shown",
        &["commands.patina", "dock.command"],
        &["tab.new", "hosts.connect"],
        "\n[docks]\ncommand = [\"noop\"]\n",
    ));
    let review = crate::plugin::install::inspect(&bytes, data.path()).expect("inspected");
    let lines =
        crate::settings_plugins::command_lines(&review.package.manifest, review.previous.as_ref());
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("tab.new") && lines[0].contains("hosts.connect"));
    assert!(lines[1].contains("hosts.connect") && !lines[1].contains("tab.new"));
}
