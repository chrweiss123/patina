// SPDX-License-Identifier: GPL-3.0-or-later
//! The final pictures of the 3.0 window (EN and DE, dark and light), drawn offscreen by the real
//! window code with invented data: the scene of mockup 1 (file dock, two panes, alarm dock,
//! hover card), the dock points, the customise mode, the modules page, the settings pages, the
//! file preview, a plugin pane with an embedded terminal and a small window. Ignored: it writes
//! into `PATINA_SCREENS_DIR/{en,de}`, to look at.

use std::path::{Path, PathBuf};

use iced::{Point, Size};

use super::rig::{self, Demo};
use crate::bars_store::Place;
use crate::colors::{self, Scheme};
use crate::i18n::{self, Lang};
use crate::modules::files::app::tests as files;
use crate::settings_ui::Category;
use crate::shots::shot;
use crate::test_dir::TempDir;
use crate::view::PluginMark;
use crate::{App, Message};

const BIG: Size = Size::new(1440.0, 900.0);
const SMALL: Size = Size::new(900.0, 600.0);

/// The alarm demo of `rig`, with the look of mockup 1: severity tiles, a filter row and a list of
/// invented alarms, plus a second pane type that embeds a terminal (mockup 2).
fn rich_script() -> String {
    let init = rig::ALARMS_LUA
        .split("function view(")
        .next()
        .expect("the script")
        .replace(
            "pane_types = {{kind = \"board\"",
            "pane_types = {{kind = \"term-board\", title = \"view-term-board\", embeds_terminal = true}, {kind = \"board\"",
        )
        // Items like the pane header of the mockup: a check pill and a button.
        .replace(
            "bar_items = {",
            "bar_items = {\n      {id = \"sod\", bar = \"pane-header\", title = \"item-sod\", applies = \"\", default_on = true, order = 10, content = {badge = {text = \"sod-text\", color = \"warning\"}}},\n      {id = \"compare\", bar = \"pane-header\", title = \"item-compare\", applies = \"\", default_on = true, order = 30, content = {button = {label = \"btn-compare\", command = \"ack\"}}},",
        );
    init + RICH_VIEW
}

const RICH_VIEW: &str = r#"
local tiles = {
  {"Emergency", "1", "purple"}, {"Alarm", "3", "danger"}, {"Critical", "9", "orange"},
  {"Error", "21", "yellow"}, {"Warning", "112", "info"},
}
local rows = {
  {"db-ber-03", "mysql_replication", "Replication stopped: Slave_SQL_Running = No", "3 min", "purple"},
  {"lb-fra-01", "haproxy_backend", "Backend web_pool: 0 of 4 servers up", "6 min", "danger"},
  {"web-fra-12", "service_nginx", "nginx.service failed (exit-code), address in use", "9 min", "orange"},
  {"mx-ham-02", "disk_root", "/ is 97% full (1.2 GB free)", "14 min", "danger"},
  {"k8s-node-07", "kubelet_ready", "Node NotReady for 5m", "22 min", "orange"},
  {"backup-ber-01", "backup_job", "Job nightly-vm failed: snapshot timeout", "1 h", "yellow"},
  {"dns-int-02", "ntp_offset", "Clock offset 812 ms", "2 h", "yellow"},
}
local function tile_row()
  local r = { kind = "row", spacing = 6 }
  for i, t in ipairs(tiles) do
    r[i] = ui.tile { label = t[1], value = t[2], color = t[3], width = ui.fill() }
  end
  return ui.row(r)
end
local function filters()
  return ui.row { spacing = 6, wrap = true,
    ui.chip { label = "Severity >= 5", removable = true, active = true },
    ui.chip { label = "Team != storage", removable = true, color = "danger" },
    ui.chip { label = "+ Filter", dashed = true } }
end
local function search()
  return ui.row { spacing = 6,
    ui.input { id = "q", placeholder = "Host, message or check ...", width = ui.fill() },
    ui.select { id = "set", options = {{ value = "night", label = "Set: Night" }}, value = "night" } }
end

function view(id, size)
  if id == "alarms" then
    local items = {}
    for _, a in ipairs(rows) do
      items[#items + 1] = {
        key = a[1],
        node = ui.column { spacing = 2,
          ui.row { spacing = 6, ui.text(a[1], { bold = true }), ui.text(a[2], { dim = true }),
                   ui.spacer { width = ui.fill() }, ui.text(a[4], { dim = true }) },
          ui.text(a[3]) },
        color = a[5],
      }
    end
    return ui.column { spacing = 8, padding = 8, width = ui.fill(),
      tile_row(), search(), filters(), ui.list { id = "alarm-list", items = items, empty = "No alarms" } }
  end
  local cells = {}
  for _, h in ipairs { "Severity", "Host", "Check", "Message", "Since" } do
    cells[#cells + 1] = ui.text(h, { dim = true })
  end
  for _, a in ipairs(rows) do
    cells[#cells + 1] = ui.badge(a[5] == "purple" and "8 Emergency" or "6 Critical", a[5])
    cells[#cells + 1] = ui.text(a[1], { bold = true })
    cells[#cells + 1] = ui.text(a[2], { dim = true })
    cells[#cells + 1] = ui.text(a[3])
    cells[#cells + 1] = ui.text(a[4], { dim = true })
  end
  cells.kind = "grid"
  cells.columns = 5
  cells.spacing = 8
  return ui.column { spacing = 8, padding = 8, width = ui.fill(),
    ui.row { spacing = 12, ui.text("Alarms", { bold = true, large = true }),
             ui.text("34 of 1,840 - updated 12 s ago", { dim = true }) },
    tile_row(), search(), filters(), ui.scroll(ui.grid(cells)) }
end

function on_command(id, args) end
function on_ui(view, ev) end
"#;

fn demo<'a>(script: &'a str, docks: &'a str, ftl: &'a str) -> Demo<'a> {
    Demo {
        docks,
        script,
        ftl,
        ..rig::ALARMS
    }
}

/// Where the pictures of one language go.
pub(super) struct Out {
    pub(super) dir: PathBuf,
    pub(super) lang: Lang,
    pub(super) light: bool,
}

impl Out {
    /// The language of the window, as the setting names it (an update applies the setting again).
    pub(super) fn set_language(&self, app: &mut App) {
        app.settings.general.language = match self.lang {
            Lang::En => crate::config::LanguageSetting::English,
            Lang::De => crate::config::LanguageSetting::German,
        };
        crate::apply_language(app.settings.general.language);
    }

    /// The language and the scheme, for what the window builds from them when it opens.
    pub(super) fn prepare(&self) {
        setup(
            self.lang,
            if self.light {
                Scheme::PatinaLight
            } else {
                Scheme::PatinaDark
            },
        );
    }

    pub(super) fn put(&self, app: &mut App, size: Size, name: &str) {
        // PATINA_SCREENS_ONLY=<text>: only the pictures whose name has it (a quick look).
        if std::env::var("PATINA_SCREENS_ONLY").is_ok_and(|only| !name.contains(&only)) {
            return;
        }
        app.w.window_width = size.width;
        app.w.window_height = size.height;
        // An update re-applies the language and the scheme of the settings: set them last.
        self.prepare();
        app.w.anims.settle(|_| true);
        shot(app, size, &self.dir, name);
    }
}

fn setup(lang: Lang, scheme: Scheme) {
    i18n::set_language(lang);
    colors::set_scheme(scheme);
}

/// A window with a host pane on `web-fra-12` and the rich alarm plugin.
struct Scene {
    app: App,
    /// Kept alive: the folders of the fake host and of the plugin.
    _dirs: (TempDir, TempDir, TempDir),
}

fn scene(out: &Out, size: Size) -> Scene {
    let host = TempDir::sub("final-host");
    let local = TempDir::sub("final-local");
    let data = TempDir::sub("final-data");
    for dir in [
        "etc/nginx/conf.d",
        "etc/nginx/sites-enabled",
        "etc/nginx/snippets",
    ] {
        std::fs::create_dir_all(host.path().join(dir)).unwrap();
    }
    for file in [
        "etc/nginx/nginx.conf",
        "etc/nginx/mime.types",
        "etc/nginx/fastcgi_params",
        "etc/nginx/koi-utf",
    ] {
        std::fs::write(host.path().join(file), "worker_processes auto;\n").unwrap();
    }
    let mut app = files::app_with_host(host.path(), local.path());
    out.set_language(&mut app);
    app.w.window_width = size.width;
    app.w.window_height = size.height;
    let script = rich_script();
    let docks = "sidebar = [\"alarms\"]\npane = [\"board\", \"term-board\"]\npane_header = [\"badge\", \"sod\", \"compare\"]\npane_footer = [\"foot\"]\nmark = [\"alarm-id\"]\nhover = [\"alarm-card\"]\nmenu = [\"ack-selection\"]\ncommand = [\"refresh\", \"open-board\", \"ack\"]\ntopbar = [\"count\"]\nstatusbar = [\"summary\"]";
    let ftl = format!(
        "{}view-term-board = Alarm board with terminal\nitem-sod = Check result\nsod-text = SoD: 1 unit failed\nitem-compare = Compare\nbtn-compare = Compare\n",
        rig::ALARMS_FTL
    );
    rig::install_and_start(&mut app, &data, &demo(&script, docks, &ftl));
    Scene {
        app,
        _dirs: (host, local, data),
    }
}

/// Output into the focused pane; its prompt is read at once, as the window does on the next wake-up.
fn feed(app: &mut App, text: &str) {
    crate::blocks::tests::feed_session(&app.focused().session, text);
    app.focused_mut().look_at_prompt();
}

const NGINX: &str = "\r\x1b[2K\x1b]133;A\x07chrweiss@web-fra-12:/etc/nginx$ \x1b]133;B\x07grep -c \" 403 \" access.log\r\n\
\x1b]133;C\x071294\r\n\x1b]133;D;0\x07\
\x1b]133;A\x07chrweiss@web-fra-12:/etc/nginx$ \x1b]133;B\x07awk '{print $1}' access.log | sort | uniq -c | sort -rn | head -3\r\n\
\x1b]133;C\x07   1188 203.0.113.45 ALM-1042\r\n     74 198.51.100.7 ALM-1043\r\n     32 192.0.2.18\r\n\x1b]133;D;0\x07\
\x1b]133;A\x07chrweiss@web-fra-12:/etc/nginx$ \x1b]133;B\x07";

const SWITCH: &str = "\r\x1b[2K\x1b]133;A\x07netops@sw-core-02> \x1b]133;B\x07show interfaces terse | match \"ge-0/0/1[0-3]\"\r\n\
\x1b]133;C\x07ge-0/0/10    up    up\r\nge-0/0/11    up    down\r\nge-0/0/12    up    up\r\nge-0/0/13    up    up\r\n\x1b]133;D;0\x07\
\x1b]133;A\x07netops@sw-core-02> \x1b]133;B\x07";

/// Mockup 1: the file dock on the left, two panes, then the alarm dock on the right with the
/// hover card: the second picture has both docks open, as the mockup shows them.
fn mockup_one(out: &Out, size: Size, suffix: &str) {
    out.prepare();
    let mut s = scene(out, size);
    let app = &mut s.app;
    // The file dock stands at the left; open on the host of the pane, in /etc/nginx.
    let _ = app.run_user_command("ui.customize");
    let _ = app.update(Message::Customize(super::Msg::Place(
        "files.tree".to_owned(),
        Place::Left,
    )));
    let _ = app.update(Message::Customize(super::Msg::Done));
    assert!(app.w.customize.is_none());
    assert_eq!(app.bars.place_of("files.tree"), Some(Place::Left));
    feed(app, NGINX);
    let first = app.focused().id;
    app.focused_mut().note = Some("Primary of the web cluster".to_owned());
    let _ = app.update(Message::Menu(crate::menu::Message::Choose(
        crate::keymap::Action::SplitBelow,
    )));
    feed(app, SWITCH);
    app.focused_mut().launch = Some(crate::connection::Launch {
        extras: Default::default(),
        host: "sw-core-02".into(),
        user: Some("netops".into()),
        connect: crate::hosts::Connect::Ssh,
    });
    files::shortcut(app);
    files::key(
        app,
        iced::keyboard::key::Named::ArrowDown,
        iced::keyboard::Modifiers::empty(),
    );
    files::key(
        app,
        iced::keyboard::key::Named::Enter,
        iced::keyboard::Modifiers::empty(),
    );
    files::run_jobs(app);
    for dir in ["etc", "nginx"] {
        files::select(app, dir);
        files::key(
            app,
            iced::keyboard::key::Named::Enter,
            iced::keyboard::Modifiers::empty(),
        );
        files::run_jobs(app);
    }
    assert_eq!(app.sidebar_side(&app.w), crate::bars_store::Side::Left);
    out.put(app, size, &format!("m1-files-left{suffix}"));
    // The mockup's alarm dock is 470 px wide.
    app.dock_set_width(crate::bars_store::Side::Right, Some(470));

    // The alarm dock at the right, the card of a mark.
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    rig::fetch_trees(app);
    app.w.plugin_card = Some((
        first,
        PluginMark {
            owner: "plugin.alarms".to_owned(),
            card: "alarm-card".to_owned(),
            text: "ALM-1042".to_owned(),
            data: None,
            at: Point::new(176.0, 96.0),
        },
    ));
    out.put(app, size, &format!("m1-both-docks{suffix}"));
}

/// The pane menu and the palette in a small window.
fn overlays(out: &Out, size: Size, suffix: &str) {
    out.prepare();
    let mut s = scene(out, size);
    let app = &mut s.app;
    feed(app, NGINX);
    let id = app.focused().id;
    let _ = app.update(Message::View(
        id,
        crate::view::ViewEvent::ContextMenu {
            position: Point::new(300.0, 100.0),
            block: None,
        },
    ));
    out.put(app, size, &format!("context-menu{suffix}"));
    app.w.menu = None;
    let _ = app.open_palette(None);
    out.put(app, size, &format!("palette{suffix}"));
}

/// The customise mode: plain, with a module opened, while dragging an item.
fn customise(out: &Out, size: Size, suffix: &str) {
    out.prepare();
    let mut s = scene(out, size);
    let app = &mut s.app;
    let _ = app.run_user_command("ui.customize");
    out.put(app, size, &format!("customise{suffix}"));
    if let Some(state) = app.w.customize.as_mut() {
        state.expanded.insert("ai".to_owned());
    }
    out.put(app, size, &format!("customise-details{suffix}"));
    if let Some(state) = app.w.customize.as_mut() {
        state.expanded.clear();
        state.drag = Some((
            super::ItemRef {
                owner: patina_ids::ModuleId("core".to_owned()),
                item: "host-note".to_owned(),
            },
            Point::new(820.0, 300.0),
        ));
        state.hover = Some((super::Bar::PaneHeader, 1));
    }
    out.put(app, size, &format!("customise-drag{suffix}"));
}

/// The settings window, every page.
fn settings(out: &Out, size: Size, suffix: &str, only: &[Category]) {
    out.prepare();
    let mut s = scene(out, size);
    let app = &mut s.app;
    app.open_settings();
    for category in Category::ALL {
        if !only.is_empty() && !only.contains(&category) {
            continue;
        }
        if let Some(dialog) = &mut app.settings_dialog {
            dialog.category = category;
        }
        if category == Category::Plugins {
            app.plugin_page_refresh();
        }
        out.put(
            app,
            size,
            &format!("settings-{category:?}{suffix}").to_lowercase(),
        );
    }
}

/// A window with a file of each kind opened in its own pane (the answer is read at once).
fn preview(out: &Out, size: Size, suffix: &str, kinds: &[(&str, &str)]) {
    use crate::modules::preview::view as pv;
    let dir = TempDir::sub("final-preview");
    for (label, file) in kinds {
        out.prepare();
        let mut s = scene(out, size);
        let app = &mut s.app;
        let bytes = if *file == "gradient.png" {
            pv::shots::png()
        } else {
            pv::shots::sample(file)
        };
        let path = dir.path().join(file);
        std::fs::write(&path, bytes).unwrap();
        let _ = app.open_preview(&path.display().to_string(), None);
        let id = app.focused().id;
        let reply = pv::answer(
            &crate::modules::files::browser::Fs::Local,
            &path.display().to_string(),
            pv::Settings::default(),
            None,
        );
        let _ = app.update(Message::Preview(
            id,
            crate::modules::preview::app::Msg::Ui(pv::Msg::Loaded(reply)),
        ));
        out.put(app, size, &format!("preview-{label}{suffix}"));
    }
}

/// Mockup 2: a plugin pane (as a tab) with a free layout on top and a terminal below.
fn plugin_pane(out: &Out, size: Size, suffix: &str) {
    out.prepare();
    let mut s = scene(out, size);
    let app = &mut s.app;
    feed(app, NGINX);
    let _ = app.open_plugin_pane_as("alarms", "term-board", true, false);
    rig::fetch_trees(app);
    out.put(app, size, &format!("plugin-pane-terminal{suffix}"));
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    rig::fetch_trees(app);
    out.put(app, size, &format!("plugin-pane-split{suffix}"));
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn final_pictures() {
    let Some(root) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    for (lang, code) in [(Lang::En, "en"), (Lang::De, "de")] {
        let mut out = Out {
            dir: Path::new(&root).join(code),
            lang,
            light: false,
        };
        std::fs::create_dir_all(&out.dir).unwrap();
        dark_set(&out);
        out.light = true;
        dark_set(&out);
    }
}

/// Everything, in the scheme of `out`.
fn dark_set(out: &Out) {
    let light = out.light;
    let suffix = if light { "-light" } else { "" };
    mockup_one(out, BIG, suffix);
    customise(out, BIG, suffix);
    settings(
        out,
        BIG,
        suffix,
        if light {
            &[Category::General, Category::Modules]
        } else {
            &[]
        },
    );
    preview(
        out,
        BIG,
        suffix,
        if light {
            &[("markdown", "README.md")]
        } else {
            &[
                ("markdown", "README.md"),
                ("image", "gradient.png"),
                ("json", "config.json"),
                ("csv", "hosts.csv"),
                ("log", "access.log"),
            ]
        },
    );
    plugin_pane(out, BIG, suffix);
    // A small window.
    mockup_one(out, SMALL, &format!("-900x600{suffix}"));
    customise(out, SMALL, &format!("-900x600{suffix}"));
    overlays(out, SMALL, &format!("-900x600{suffix}"));
    settings(
        out,
        SMALL,
        &format!("-900x600{suffix}"),
        &[Category::General],
    );
    if !light {
        super::dock_shots::pictures(out);
    }
}
