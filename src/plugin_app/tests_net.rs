// SPDX-License-Identifier: GPL-3.0-or-later
//! A network target the user types as a plugin setting (API 7.1, kind `net_target`): the gate
//! and the policy see the address only while it fits the schema of plugin.toml, only the user
//! sets it, and a plugin without the right is not installed. Nothing here touches the network.

use std::sync::Arc;
use std::time::Duration;

use patina_ids::{PluginId, Right};
use patina_plugin_host::{Gate, RightGate};

use super::tests::{app, install_targets, package, start};
use super::tests_71::manifest_71;
use super::tests_files::{command, handle_requests};
use crate::policy::{set_policy_for_test, Policy};
use crate::rights_app;
use crate::rights_gate::{AppGate, RightsApp};
use crate::test_dir::TempDir;
use crate::App;

const SCRIPT: &str = r#"
function init()
  patina.docks.register{
    commands = {{id = "try", title = "t", category = "demo"}},
    settings = {{ id = "general", title = "t", settings = {
      { key = "server", title = "t", kind = "text", default = "" } } }},
  }
end
function on_command(id, args)
  local ok, err = pcall(patina.settings.set, "server", "a.example.org")
  patina.toast.show("info", "set:" .. tostring(ok) .. ":" .. (type(err) == "table" and tostring(err.code) or tostring(err)))
end
"#;

const SETTING: &str = r#"
[docks]
command = ["try"]

[[settings]]
id = "general"
title = "t"

[[settings.items]]
key = "server"
title = "t"
kind = "net_target"
host = "*.example.org"
ports = [443, 8443]
default = ""
"#;

fn setup() {
    set_policy_for_test(Policy::unrestricted());
    rights_app::set_store_for_test(None);
    rights_app::set_arm_delay_for_test(Duration::ZERO);
}

fn rights(with_fetch: bool) -> Vec<&'static str> {
    let mut r = vec!["dock.command", "dock.settings", "settings", "ui.toast"];
    if with_fetch {
        r.push("net.fetch");
    }
    r
}

fn set(app: &mut App, value: &str) {
    let _ = app.plugin_setting_changes(vec![(
        "plugin.net71.server".to_owned(),
        patina_settings::Value::Text(value.to_owned()),
    )]);
}

fn verdict(app: &App) -> Gate {
    app.plugins.gate.check(
        &PluginId("net71".to_owned()),
        &Right("net.fetch".to_owned()),
        Some("server"),
    )
}

#[test]
fn a_typed_address_is_a_target_only_while_it_fits_the_schema_and_only_the_user_sets_it() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = rights(true);
    let bytes = package(&manifest_71("net71", &rights, &[], SETTING), SCRIPT);
    install_targets(&mut app, &data, &bytes, &rights, true).expect("installed");
    start(&mut app, "net71").expect("runs");
    handle_requests(&mut app);
    let api = app.plugins.find("net71").unwrap().api.clone().unwrap();

    // The Plugins page is a confirm page: a typed address waits in the confirm bar (old and new
    // value) until the user applies it; `plugin_setting_changes` below is that "Apply".
    assert_eq!(
        crate::settings_ui::Category::Plugins.mode(),
        crate::settings_save::PageMode::Confirm
    );

    // Nothing typed yet: no target.
    assert!(api.net_targets().is_empty());
    assert!(matches!(verdict(&app), Gate::Deny(_)));

    // The user types an address: it is kept in its canonical form and becomes the target.
    set(&mut app, "https://A.Example.org:8443/");
    assert_eq!(
        api.net_targets().get("server").map(String::as_str),
        Some("a.example.org:8443")
    );
    assert_eq!(verdict(&app), Gate::Allow);

    // Whatever does not fit the schema is refused and the old address stays.
    for bad in [
        "evil.com",
        "a.example.org:22",
        "10.0.0.1",
        "user@a.example.org",
        "http://a.example.org",
        "a.example.org/path",
        "example.org",
    ] {
        set(&mut app, bad);
        assert_eq!(
            api.net_targets().get("server").map(String::as_str),
            Some("a.example.org:8443"),
            "{bad}"
        );
    }

    // The plugin cannot set it, not even to a value that would fit.
    let toasts = command(&mut app, "net71", "try");
    assert!(
        toasts.iter().any(|t| t.starts_with("set:false")),
        "{toasts:?}"
    );
    assert_eq!(
        api.net_targets().get("server").map(String::as_str),
        Some("a.example.org:8443")
    );
    assert!(
        api.setting("server")
            .is_some_and(|v| format!("{v:?}").contains("a.example.org:8443")),
        "{:?}",
        api.setting("server")
    );

    // The engine and the policy see the typed server, not the name of the setting.
    let id = PluginId("net71".to_owned());
    let real = AppGate::new(Arc::new(RightsApp));
    real.set(&id, app.plugins.gate.consent(&id).expect("consent"));
    let ask = || real.check(&id, &Right("net.fetch".to_owned()), Some("server"));
    crate::policy::set_text_for_test(
        "version = 3\n[rights]\nonly = [\"net.fetch=other.example.org:443\"]\n",
    );
    assert!(matches!(ask(), Gate::Deny(_)));
    crate::policy::set_text_for_test(
        "version = 3\n[rights]\nonly = [\"net.fetch=a.example.org:8443\"]\n",
    );
    assert_eq!(ask(), Gate::Allow);
    set_policy_for_test(Policy::unrestricted());

    // Clearing the setting takes the target away.
    set(&mut app, "");
    assert!(api.net_targets().is_empty());
    assert!(matches!(verdict(&app), Gate::Deny(_)));
}

#[test]
fn a_plugin_that_types_no_right_for_the_network_is_not_accepted() {
    let rights = rights(false);
    let text = manifest_71("net71", &rights, &[], SETTING);
    let err = crate::plugin::manifest::parse(&text).expect_err("refused");
    assert!(err.to_string().contains("net.fetch"), "{err}");
}

#[test]
fn an_address_is_no_target_when_the_user_did_not_approve_the_schema() {
    setup();
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = rights(true);
    let bytes = package(&manifest_71("net71", &rights, &[], SETTING), SCRIPT);
    // The right is granted, the schema (the tick "May contact a server you type") is not.
    install_targets(&mut app, &data, &bytes, &rights, false).expect("installed");
    start(&mut app, "net71").expect("runs");
    handle_requests(&mut app);
    set(&mut app, "a.example.org");
    assert!(matches!(verdict(&app), Gate::Deny(_)));
}

#[test]
fn a_wider_schema_in_an_update_is_a_new_question() {
    let data = TempDir::sub("patina");
    let rights = rights(true);
    let narrow = package(&manifest_71("net71", &rights, &[], SETTING), SCRIPT);
    let wide = SETTING.replace("*.example.org", "*.example.com");
    let wider = package(&manifest_71("net71", &rights, &[], &wide), SCRIPT);
    let mut app = app(&data);
    install_targets(&mut app, &data, &narrow, &rights, true).expect("installed");
    // (The test packages are unsigned, so `inspect` would call every one a new plugin.)
    let consent = crate::plugin::install::read_consent(data.path(), "net71");
    let manifest = crate::plugin::archive::open(&wider)
        .expect("opens")
        .manifest;
    let (new_rights, new_targets) = crate::plugin::install::added_by(&consent, &manifest);
    assert!(new_rights.is_empty(), "{new_rights:?}");
    assert_eq!(new_targets.len(), 1, "{new_targets:?}");
    // The same schema asks nothing.
    let same = crate::plugin::archive::open(&narrow)
        .expect("opens")
        .manifest;
    assert_eq!(
        crate::plugin::install::added_by(&consent, &same),
        (vec![], vec![])
    );
}

#[test]
fn a_typed_address_is_masked_while_presenting() {
    // The settings page shows the address in a text field, which masks what the presentation
    // mode recognises: names with dots and IP addresses.
    use crate::modules::case::evidence::redact::Category;
    let masker = crate::present::Masker::new(&Category::ALL, &[], vec![], vec![]);
    for typed in [
        "tracker.example.org",
        "tracker.example.org:8443",
        "203.0.113.7",
    ] {
        assert_ne!(masker.text(typed), typed, "{typed}");
    }
}
