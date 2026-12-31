// SPDX-License-Identifier: GPL-3.0-or-later
//! The additions of API 7.1 to a plugin's settings page: coloured choices, a button that runs a
//! command of the plugin, and read-only rows the plugin writes. Nothing here touches the network
//! or the real home folder.

use patina_settings::Kind;

use super::tests::{app, install, package, start};
use super::tests_71::manifest_71;
use super::tests_files::{command, handle_requests};
use crate::plugin::manifest::SettingValue;
use crate::test_dir::TempDir;

const SCRIPT: &str = r##"
function init()
  patina.docks.register{
    commands = {{id = "refresh", title = "t", category = "demo"}},
    settings = {{ id = "general", title = "t", settings = {
      { key = "state", title = "t", default = "ok",
        kind = {choice = {{value = "ok", label = "t", color = "success"},
                          {value = "bad", label = "t", color = "danger"},
                          {value = "plain", label = "t"}}} },
      { key = "refresh-now", title = "t", kind = "text", default = "" },
      { key = "alarms", title = "t", kind = "text", default = "" } } }},
  }
end
local function code(ok, err)
  if ok then return "ok" end
  return type(err) == "table" and tostring(err.code) or tostring(err)
end
function on_command(id, args)
  local rows = '[{"label":"web-01","value":"3","color":"danger","children":[{"label":"disk full"}]}]'
  local a = code(pcall(patina.settings.set, "alarms", rows))
  local b = code(pcall(patina.settings.set, "alarms", '[{"label":"x","color":"#ff0000"}]'))
  local c = code(pcall(patina.settings.set, "refresh-now", "pressed"))
  patina.toast.show("info", "tree:" .. a .. " raw:" .. b .. " button:" .. c)
end
"##;

const EXTRA: &str = r#"
[docks]
command = ["refresh"]

[[settings]]
id = "general"
title = "t"

[[settings.items]]
key = "state"
title = "t"
kind = "choice"
choices = [
  { value = "ok", label = "t", color = "success" },
  { value = "bad", label = "t", color = "danger" },
  { value = "plain", label = "t" },
]
default = "ok"

[[settings.items]]
key = "refresh-now"
title = "t"
kind = "button"
command = "refresh"

[[settings.items]]
key = "alarms"
title = "t"
kind = "tree"
"#;

#[test]
fn a_plugin_page_has_coloured_choices_a_button_and_rows_only_the_plugin_writes() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = ["dock.command", "dock.settings", "settings", "ui.toast"];
    let bytes = package(&manifest_71("page71", &rights, &[], EXTRA), SCRIPT);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    start(&mut app, "page71").expect("runs");
    handle_requests(&mut app);

    // The schema of the page: the colour of a choice, the button and the tree.
    let section = &app.plugins.active.settings[0].value;
    let kind = |key: &str| {
        &section
            .items
            .iter()
            .find(|i| i.key.ends_with(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .kind
    };
    let Kind::Choice(choices) = kind(".state") else {
        panic!("a choice")
    };
    assert_eq!(
        choices
            .iter()
            .map(|c| c.color.as_deref())
            .collect::<Vec<_>>(),
        [Some("success"), Some("danger"), None]
    );
    assert!(matches!(kind(".refresh-now"), Kind::Button(None)));
    assert!(matches!(kind(".alarms"), Kind::Tree));

    // The button names the plugin's own command, and only a running plugin's button counts.
    assert_eq!(
        app.button_command("plugin.page71.refresh-now"),
        Some(("page71".to_owned(), "refresh".to_owned()))
    );
    assert_eq!(app.button_command("plugin.page71.state"), None);
    assert_eq!(app.button_command("plugin.page71.alarms"), None);
    assert_eq!(app.button_command("plugin.other.refresh-now"), None);
    assert_eq!(app.button_command("refresh-now"), None);

    // The plugin writes the rows; a colour that is no token, and a value for the button, are
    // refused.
    let toasts = command(&mut app, "page71", "refresh");
    assert!(
        toasts
            .iter()
            .any(|t| t == "tree:ok raw:invalid button:invalid"),
        "{toasts:?}"
    );
    let api = app.plugins.find("page71").unwrap().api.clone().unwrap();
    let Some(SettingValue::Text(rows)) = api.setting("alarms") else {
        panic!("rows");
    };
    assert!(
        rows.contains("web-01") && rows.contains("disk full"),
        "{rows}"
    );
    assert_eq!(
        api.setting("refresh-now"),
        Some(SettingValue::Text(String::new()))
    );

    // The user cannot write the rows or press a value into the button from a page.
    assert!(api
        .set_setting("refresh-now", SettingValue::Text("x".into()))
        .is_err());
    // A value of the page that is not a choice is refused as before.
    assert!(api
        .set_setting("state", SettingValue::Text("nope".into()))
        .is_err());
    assert_eq!(
        api.set_setting("state", SettingValue::Text("bad".into())),
        Ok(true)
    );
}

#[test]
fn a_plugin_that_registers_other_choices_than_declared_is_refused() {
    // The colour is part of what plugin.toml declares and the user saw.
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = ["dock.command", "dock.settings", "settings", "ui.toast"];
    let script = SCRIPT.replace(r#"color = "success""#, r#"color = "danger""#);
    let bytes = package(&manifest_71("page71", &rights, &[], EXTRA), &script);
    install(&mut app, &data, &bytes, &rights).expect("installed");
    assert!(start(&mut app, "page71").is_err());
}
