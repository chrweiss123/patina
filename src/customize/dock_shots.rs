// SPDX-License-Identifier: GPL-3.0-or-later
//! One picture of the whole window per dock point of the plugin API (docs/architecture-3.md),
//! drawn offscreen with the alarm demo plugin and invented data. Ignored: it writes into
//! `PATINA_SCREENS_DIR`, to look at.

use iced::Point;

use super::rig;
use super::tests::render;
use crate::test_dir::TempDir;
use crate::view::{PluginMark, ViewEvent};
use crate::{App, Message};

const SIZE: (u32, u32) = (1440, 900);

/// An app with the demo plugin running and a terminal that shows invented output.
fn window(data: &TempDir) -> App {
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, data, &rig::ALARMS);
    app.w.window_width = SIZE.0 as f32;
    let session = &app.focused().session;
    crate::blocks::tests::feed_session(
        session,
        &crate::blocks::tests::command_output(
            "systemctl --failed",
            "  UNIT              LOAD   ACTIVE SUB    DESCRIPTION\r\n\
             \x20 backup.service    loaded failed failed Nightly backup\r\n\
             ALM-1042 disk almost full on db-nbg-03\r\n\
             ALM-1043 certificate expires in 6 days\r\n",
            0,
        ),
    );
    app.focused_mut().note = Some("Primary of the web cluster".to_owned());
    app
}

fn write(app: &App, dir: &std::path::Path, name: &str) {
    write_sized(app, dir, name, SIZE);
}

fn write_sized(app: &App, dir: &std::path::Path, name: &str, size: (u32, u32)) {
    let (w, h) = size;
    let pixels = render(app.view(), iced::Size::new(w as f32, h as f32), 1.0);
    assert_eq!(pixels.len(), (w * h * 4) as usize);
    let path = dir.join(format!("{name}.png"));
    let file = std::fs::File::create(&path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    eprintln!("wrote {}", path.display());
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn one_picture_per_dock_point() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = TempDir::sub("patina");

    // 1 sidebar view
    let mut app = window(&data);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    rig::fetch_trees(&mut app);
    write(&app, &dir, "01-sidebar-view");

    // 2 pane type
    let mut app = window(&data);
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    rig::fetch_trees(&mut app);
    write(&app, &dir, "02-pane-type");

    // 3 and 4 pane header and pane footer items: the note and the plugin's items in one row
    let app = window(&data);
    write(&app, &dir, "03-pane-header-item");
    write(&app, &dir, "04-pane-footer-item");

    // 5 mark, 6 hover card
    let mut app = window(&data);
    write(&app, &dir, "05-mark");
    let id = app.focused().id;
    app.w.plugin_card = Some((
        id,
        PluginMark {
            owner: "plugin.alarms".to_owned(),
            card: "alarm-card".to_owned(),
            text: "ALM-1042".to_owned(),
            data: None,
            at: Point::new(300.0, 200.0),
        },
    ));
    write(&app, &dir, "06-hover-card");

    // 7 context menu item
    let mut app = window(&data);
    let id = app.focused().id;
    let _ = app.update(Message::View(
        id,
        ViewEvent::ContextMenu {
            position: Point::new(300.0, 200.0),
            block: None,
        },
    ));
    write(&app, &dir, "07-context-menu-item");

    // 8 command and binding in the palette
    let mut app = window(&data);
    let _ = app.open_palette(None);
    let _ = app.update(Message::Palette(crate::palette::Msg::Query(
        "alarm".to_owned(),
    )));
    write(&app, &dir, "08-command-and-binding");

    // 9 head bar item, 10 status bar item
    let app = window(&data);
    write(&app, &dir, "09-top-bar-item");
    write(&app, &dir, "10-status-bar-item");

    // 11 settings section
    let mut app = window(&data);
    app.open_settings();
    if let Some(dialog) = &mut app.settings_dialog {
        dialog.category = crate::settings_ui::Category::Plugins;
    }
    app.plugin_page_refresh();
    // The page of the plugin is found by the search, as the user finds it.
    let _ = app.update(Message::Settings(crate::settings_ui::Message::SearchInput(
        "Poll interval".to_owned(),
    )));
    write(&app, &dir, "11-settings-section");
}
