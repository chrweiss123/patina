// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures of the chrome in dark and light: the main window, the settings window and a
//! menu, drawn with the software renderer into `PATINA_SCREENS_DIR` (see
//! `plugin_layout_shots`). To look at, not to compare.

use iced::{Point, Size};

use crate::colors::{self, Scheme};
use crate::plugin_layout_shots::{shot, terminal_lines};
use crate::{menu, titlebar, Message};

const WINDOW: Size = Size::new(1440.0, 900.0);

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn chrome_shots() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (mode, scheme) in [("dark", Scheme::PatinaDark), ("light", Scheme::PatinaLight)] {
        let mut app = crate::test_env::app();
        app.w.window_width = WINDOW.width;
        app.w.window_height = WINDOW.height;
        let _ = app.update(Message::Menu(menu::Message::Choose(
            crate::keymap::Action::SplitBeside,
        )));
        terminal_lines(&app);
        // An update re-applies the scheme of the settings: set it last, and let the fades end.
        let look = |app: &mut crate::App, name: &str| {
            colors::set_scheme(scheme);
            app.w.anims.settle(|_| true);
            shot(app, WINDOW, &dir, &format!("{name}-{mode}"));
        };
        look(&mut app, "main");
        app.w.menu = Some(menu::State::at(Point::new(420.0, 260.0)));
        look(&mut app, "menu");
        app.w.menu = None;
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        look(&mut app, "settings");
    }
}
