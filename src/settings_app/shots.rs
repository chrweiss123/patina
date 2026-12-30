// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures of the generated pages (General, Appearance, Terminal) and of the search, drawn
//! with the software renderer into `PATINA_SCREENS_DIR`. To look at, not to compare.

use crate::plugin_layout_shots::shot;
use crate::settings_ui::{Category, Message as Settings, State};
use crate::Message;
use iced::Size;

const WINDOW: Size = Size::new(1180.0, 760.0);

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn generated_pages() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = crate::test_env::app();
    app.w.window_width = WINDOW.width;
    app.w.window_height = WINDOW.height;
    // The dialog is drawn in the window that opened it.
    let _ = app.update(Message::Title(crate::titlebar::Event::OpenSettings));
    let open = |app: &mut crate::App, category| {
        let mut dialog = State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
        dialog.category = category;
        app.settings_dialog = Some(dialog);
        app.w.anims.settle(|_| true);
    };
    for (category, name) in [
        (Category::General, "general"),
        (Category::Appearance, "appearance"),
        (Category::Terminal, "terminal"),
    ] {
        open(&mut app, category);
        shot(&app, WINDOW, &dir, &format!("settings-{name}"));
    }
    open(&mut app, Category::General);
    let _ = app.update(Message::Settings(Settings::SearchInput("scroll".into())));
    shot(&app, WINDOW, &dir, "settings-search");
}
