// SPDX-License-Identifier: GPL-3.0-or-later
//! Test rig: an app with a Lua plugin installed (consent given) and running, in a temporary data
//! folder. No network, no keyring, no real home: the rights engine allows what the consent
//! allows. The same plugin layer as `plugin_app/tests.rs`, written out here because that
//! module's helpers are private to it.

use std::collections::BTreeSet;
use std::sync::Arc;

use patina_docks::ItemRef;
use patina_ids::{ModuleId, PluginId};
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_plugin_host::{Call, Gate, Reply};

use crate::bars_store::Place;
use crate::customize::Msg;
use crate::plugin::archive;
use crate::plugin::install;
use crate::plugin_app::{Deps, Plugins};
use crate::rights_gate::Engine;
use crate::test_dir::TempDir;
use crate::App;

/// An item of a bar: the module that owns it and its name.
pub(crate) fn r(owner: &str, item: &str) -> ItemRef {
    ItemRef {
        owner: ModuleId(owner.to_owned()),
        item: item.to_owned(),
    }
}

/// Puts the view on `place` as a drop in customise mode does.
pub(crate) fn place(app: &mut App, view: &str, place: Place) {
    let _ = app.update(crate::Message::Customize(Msg::Place(
        view.to_owned(),
        place,
    )));
}

pub(crate) struct AllowAll;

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

/// What a demo plugin asks for: its id, rights, the `[docks]` lines, the Lua script and the
/// English texts.
pub struct Demo<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub rights: &'a [&'a str],
    pub docks: &'a str,
    pub script: &'a str,
    pub ftl: &'a str,
    /// More manifest tables (`[[settings]]`), appended as they are.
    pub extra: &'a str,
}

fn manifest(d: &Demo<'_>) -> String {
    let mut m = format!(
        "id = \"{}\"\nname = \"{}\"\nversion = \"1.0.0\"\napi = 7\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A demo plugin.\"\nscript = \"main.lua\"\n",
        d.id, d.name
    );
    for r in d.rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    m += &format!(
        "\n[docks]\n{}\n\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n",
        d.docks
    );
    m += d.extra;
    m
}

/// `app` with `demo` installed and running (its `init` has run, its requests are taken up).
pub fn install_and_start(app: &mut App, data: &TempDir, demo: &Demo<'_>) {
    let files = [
        ("main.lua".to_owned(), demo.script.as_bytes().to_vec()),
        ("l10n/en.ftl".to_owned(), demo.ftl.as_bytes().to_vec()),
    ]
    .into();
    let bytes = archive::pack(&manifest(demo), files, None)
        .expect("a package")
        .to_bytes()
        .expect("bytes");
    let mut deps = Deps::production();
    deps.engine = Arc::new(AllowAll);
    app.plugins = Plugins::new(Some(data.path().to_path_buf()), false, deps);
    let review = install::inspect(&bytes, data.path()).expect("a package to review");
    let granted: BTreeSet<String> = demo.rights.iter().map(|r| (*r).to_owned()).collect();
    install::commit(
        &review,
        Some(&granted),
        Some(&BTreeSet::new()),
        true,
        data.path(),
        100,
    )
    .expect("installed");
    let (list, problems) = install::list(data.path());
    assert!(problems.is_empty(), "{problems:?}");
    app.plugins.set_listed(list, problems);
    let job = app.plugins.prepare_load(demo.id).expect("it loads");
    let instance = job.instance();
    let result = job.run();
    app.plugins.finish_load(demo.id, instance, result);
    assert!(
        app.plugins.find(demo.id).expect("listed").running(),
        "the plugin runs: {:?}",
        app.plugins.find(demo.id).map(|p| &p.state)
    );
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    app.plugin_sync_bars();
    app.bars_refresh();
}

/// Asks the plugins for the trees the windows want (the app does this in the background).
pub fn fetch_trees(app: &mut App) {
    for key in app.plugin_wanted_trees() {
        let id = key.id.split('#').next().unwrap_or_default().to_owned();
        let Ok(Reply::Tree(change)) = app.plugins.runtime_handle().expect("a worker").call(
            &PluginId(key.plugin.clone()),
            Call::View {
                id,
                size: wit::ViewSize {
                    width: 340,
                    height: 600,
                },
            },
            std::time::Duration::from_secs(60),
        ) else {
            panic!("no tree for {key:?}");
        };
        app.plugins
            .trees
            .entry(key)
            .or_default()
            .apply(change)
            .expect("a tree");
    }
}

/// A plugin like the `alarm-list` example, with invented alarms, at every dock point that has
/// a face: a sidebar view and a pane type that draw the same list, items in the pane header,
/// the pane footer, the head bar and the status bar, a mark with a hover card, a menu entry,
/// commands and a settings page.
pub const ALARMS: Demo<'static> = Demo {
    id: "alarms",
    name: "Alarm list",
    rights: &[
        "dock.sidebar",
        "dock.pane",
        "dock.pane.header",
        "dock.pane.footer",
        "dock.mark",
        "dock.hover",
        "dock.menu",
        "dock.command",
        "dock.topbar",
        "dock.statusbar",
        "dock.settings",
    ],
    docks: "sidebar = [\"alarms\"]\npane = [\"board\"]\npane_header = [\"badge\"]\npane_footer = [\"foot\"]\nmark = [\"alarm-id\"]\nhover = [\"alarm-card\"]\nmenu = [\"ack-selection\"]\ncommand = [\"refresh\", \"open-board\", \"ack\"]\ntopbar = [\"count\"]\nstatusbar = [\"summary\"]",
    script: ALARMS_LUA,
    ftl: ALARMS_FTL,
    extra: "\n[[settings]]\nid = \"general\"\ntitle = \"settings-general\"\n\n[[settings.items]]\nkey = \"interval\"\ntitle = \"setting-interval\"\nhelp = \"setting-interval-help\"\nkind = \"integer\"\nmin = 5\nmax = 3600\nstep = 5\ndefault = 60\n",
};

pub const ALARMS_FTL: &str = "\
view-alarms = Alarms
view-board = Alarm board
cmd-refresh = Refresh alarms
cmd-open-board = Open the alarm board
cmd-ack = Acknowledge an alarm
item-badge = Alarms
item-foot = Alarm summary
item-count = Open alarms
item-summary = Alarm summary
foot-text = 1 critical
summary-text = 3 alarms
card-alarm = Alarm
card-alarm-line = Raised 14 minutes ago on web-fra-12.
btn-ack = Acknowledge
menu-ack = Acknowledge alarm
settings-general = Alarms
setting-interval = Poll interval
setting-interval-help = Seconds between two polls.
";

pub const ALARMS_LUA: &str = r#"
local alarms = {
  { id = "ALM-1042", text = "Disk almost full on db-nbg-03", sev = "danger" },
  { id = "ALM-1043", text = "Certificate expires in 6 days", sev = "warning" },
  { id = "ALM-1044", text = "Backup finished", sev = "success" },
}

function init()
  patina.docks.register{
    views = {{id = "alarms", title = "view-alarms", icon = "bell", dock = "right"}},
    pane_types = {{kind = "board", title = "view-board", embeds_terminal = false,
                   opens_with = "open-board"}},
    commands = {
      {id = "refresh", title = "cmd-refresh", category = "alarms", applies = "", args = {}},
      {id = "open-board", title = "cmd-open-board", category = "alarms"},
      {id = "ack", title = "cmd-ack", category = "alarms"},
    },
    bindings = {{chord = "ctrl+alt+r", command = "refresh"}},
    bar_items = {
      {id = "badge", bar = "pane-header", title = "item-badge", applies = "", default_on = true,
       order = 20, content = {counter = {label = "Alarms", value = 2, color = "warning"}}},
      {id = "foot", bar = "pane-footer", title = "item-foot", applies = "", default_on = true,
       content = {badge = {text = "foot-text", color = "danger"}}},
      {id = "count", bar = "top-bar", title = "item-count", default_on = true,
       content = {counter = {label = "Alarms", value = 3, color = "danger"}}},
      {id = "summary", bar = "status-bar", title = "item-summary", default_on = true,
       content = {badge = {text = "summary-text", color = "warning"}}},
    },
    marks = {{id = "alarm-id", pattern = "ALM-\\d{4}", hover = "alarm-card",
              style = {color = "warning", underline = "dotted"}, applies = ""}},
    hovers = {{id = "alarm-card", title = "card-alarm", body = {"card-alarm-line"},
               buttons = {{label = "btn-ack", command = "ack"}}}},
    menu = {{id = "ack-selection", title = "menu-ack", command = "ack", applies = "",
             group = "selection"}},
    settings = {{id = "general", title = "settings-general",
                 settings = {{key = "interval", title = "setting-interval",
                              help = "setting-interval-help",
                              kind = {integer = {min = 5, max = 3600, step = 5}}, default = 60}}}},
  }
end

function view(id, size)
  local items = {}
  for _, a in ipairs(alarms) do
    items[#items + 1] = {
      key = a.id,
      node = ui.row { spacing = 8, ui.badge(a.sev, a.sev), ui.text(a.id .. "  " .. a.text) },
      expand = ui.text { "Raised on web-fra-12", dim = true },
      color = a.sev,
    }
  end
  return ui.column {
    spacing = 6, padding = 8, width = size.width,
    ui.text("Alarms", { bold = true, large = true }),
    ui.list { id = "alarm-list", items = items, empty = "No alarms", toggle_events = true },
  }
end

function on_command(id, args) end
function on_ui(view, ev) end
"#;
