// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures of "What's new" and the theme editor in dark and light, English and German, wide
//! and narrow, drawn with the software renderer into `PATINA_SCREENS_DIR`. To look at, not to
//! compare.

use crate::shots::shot;
use crate::{colors, i18n, whatsnew, App};
use iced::Size;

fn dir() -> Option<std::path::PathBuf> {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return None;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

fn sized(app: &mut App, size: Size) {
    app.w.window_width = size.width;
    app.w.window_height = size.height;
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn whats_new_shots() {
    let Some(dir) = dir() else { return };
    let mut app = crate::test_env::app();
    for (scheme, scheme_name) in [
        (colors::Scheme::PatinaDark, "dark"),
        (colors::Scheme::PatinaLight, "light"),
    ] {
        colors::set_scheme(scheme);
        for (language, lang_name) in [(i18n::Lang::En, "en"), (i18n::Lang::De, "de")] {
            i18n::set_language(language);
            for (size, size_name) in [
                (Size::new(1280.0, 800.0), "wide"),
                (Size::new(560.0, 760.0), "narrow"),
            ] {
                sized(&mut app, size);
                for (version, tag) in [("3.1.0", "3-1"), ("3.0.0", "3-0")] {
                    let mut state =
                        whatsnew::State::open(&crate::changelog::embedded(), version, true);
                    state.select(
                        state
                            .entries()
                            .iter()
                            .position(|e| e.version == version)
                            .unwrap_or(0),
                    );
                    app.w.whats_new = Some(state);
                    app.w.anims.settle(|_| true);
                    shot(
                        &app,
                        size,
                        &dir,
                        &format!("whatsnew-{tag}-{scheme_name}-{lang_name}-{size_name}"),
                    );
                }
            }
        }
    }
    i18n::set_language(i18n::Lang::En);
    colors::set_scheme(colors::Scheme::PatinaDark);
}
