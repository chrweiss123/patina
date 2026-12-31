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

/// The Appearance page (with the accent color) and the theme editor with a draft that has a
/// poor text color, so the warnings show.
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn theme_editor_shots() {
    use crate::settings_ui::{Category, Message as Settings, State};
    use crate::theme_editor::Msg;
    use crate::Message;
    let Some(dir) = dir() else { return };
    let mut app = crate::test_env::app();
    let _ = app.update(Message::Title(crate::titlebar::Event::OpenSettings));
    for (scheme, scheme_name) in [
        (colors::Scheme::PatinaDark, "dark"),
        (colors::Scheme::PatinaLight, "light"),
    ] {
        colors::set_scheme(scheme);
        for (language, lang_name) in [(i18n::Lang::En, "en"), (i18n::Lang::De, "de")] {
            i18n::set_language(language);
            for (category, page) in [
                (Category::Appearance, "appearance"),
                (Category::Theme, "theme"),
            ] {
                let size = Size::new(1180.0, 800.0);
                sized(&mut app, size);
                let mut dialog =
                    State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
                if category == Category::Theme {
                    dialog.theme.dir = Some(dir.join("themes-scratch"));
                }
                app.settings_dialog = Some(dialog);
                let _ = app.update(Message::Settings(Settings::Select(category)));
                if category == Category::Theme {
                    let dialog = app.settings_dialog.as_mut().unwrap();
                    dialog.theme.update(Msg::New(scheme.id()), "x");
                    dialog.theme.update(Msg::Name("Plum".into()), "x");
                    dialog
                        .theme
                        .update(Msg::Color("accent", "#b05fd0".into()), "x");
                    dialog
                        .theme
                        .update(Msg::Color("text", "#6a6a80".into()), "x");
                }
                app.w.anims.settle(|_| true);
                // `shot` draws `app.view()`, which also sets the preview of an open draft.
                shot(
                    &app,
                    size,
                    &dir,
                    &format!("settings-{page}-{scheme_name}-{lang_name}"),
                );
                if category == Category::Theme {
                    // The dialog scrolls; the page alone, tall, shows the editor and the preview.
                    let dialog = app.settings_dialog.as_ref().unwrap();
                    crate::ui::set_preview(dialog.theme.preview_look());
                    let page = iced::widget::container(
                        dialog.theme.view(&app.settings).map(Message::Settings),
                    )
                    .padding(24)
                    .width(iced::Length::Fill)
                    .height(iced::Length::Fill)
                    .style(|_| iced::widget::container::Style {
                        background: Some(crate::ui::tokens().c.window.into()),
                        ..Default::default()
                    });
                    crate::shots::shot_of(
                        page.into(),
                        Size::new(760.0, 2000.0),
                        &app.theme(),
                        &dir,
                        &format!("theme-editor-{scheme_name}-{lang_name}"),
                    );
                    crate::ui::set_preview(None);
                }
            }
        }
    }
    ui_reset();
    i18n::set_language(i18n::Lang::En);
    colors::set_scheme(colors::Scheme::PatinaDark);
}

fn ui_reset() {
    crate::ui::set_preview(None);
}
