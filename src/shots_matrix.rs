// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: the main window, every settings page and the customise mode in both languages,
//! both colour schemes and small window sizes, drawn with the software renderer into
//! `PATINA_SCREENS_DIR` (to look for cut or overflowing texts; not to compare).

use crate::i18n::Lang;
use crate::schemes::Scheme;
use crate::settings_ui::{Category, State};
use crate::shots::{shot, terminal_lines};
use crate::Message;
use iced::Size;

const MAIN: [(f32, f32); 5] = [
    (1440.0, 900.0),
    (1100.0, 700.0),
    (900.0, 600.0),
    (760.0, 480.0),
    (640.0, 360.0),
];
const DIALOG: [(f32, f32); 3] = [(1180.0, 760.0), (960.0, 600.0), (700.0, 460.0)];

fn variants() -> Vec<(Lang, Scheme, String)> {
    let mut all = Vec::new();
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            all.push((lang, scheme, format!("{l}-{s}")));
        }
    }
    all
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn matrix() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (lang, scheme, tag) in variants() {
        crate::i18n::set_language(lang);
        crate::colors::set_scheme(scheme);
        let only = std::env::var("PATINA_ONLY").unwrap_or_default();
        for (w, h) in MAIN.into_iter().filter(|_| only != "settings") {
            let size = Size::new(w, h);
            let mut app = crate::test_env::app();
            // Building an app applies the language of its settings: set ours after it.
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            app.w.window_width = w;
            app.w.window_height = h;
            terminal_lines(&app);
            shot(&app, size, &dir, &format!("main-{tag}-{w}x{h}"));
            let _ = app.customize_open();
            shot(&app, size, &dir, &format!("custom-{tag}-{w}x{h}"));
            // The overlays that the window draws itself.
            let mut app = crate::test_env::app();
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            app.w.window_width = w;
            app.w.window_height = h;
            terminal_lines(&app);
            let _ = app.open_palette(None);
            shot(&app, size, &dir, &format!("palette-{tag}-{w}x{h}"));
            let _ = app.update(Message::Palette(crate::palette::Msg::Query("t".to_owned())));
            shot(&app, size, &dir, &format!("palette-t-{tag}-{w}x{h}"));
            let mut app = crate::test_env::app();
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            app.w.window_width = w;
            app.w.window_height = h;
            terminal_lines(&app);
            let id = app.focused().id;
            let _ = app.update(Message::View(
                id,
                crate::view::ViewEvent::ContextMenu {
                    position: iced::Point::new(120.0, 80.0),
                    block: None,
                },
            ));
            app.w.anims.settle(|_| true);
            shot(&app, size, &dir, &format!("ctx-{tag}-{w}x{h}"));
            let _ = app.update(Message::Title(crate::titlebar::Event::NewTabMenu));
            shot(&app, size, &dir, &format!("newtab-{tag}-{w}x{h}"));
            // The menu of a host pane with a selection, its pane group open beside it, and the
            // list "Customize menu…".
            let mut app = crate::test_env::app();
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            app.w.window_width = w;
            app.w.window_height = h;
            terminal_lines(&app);
            app.focused_mut().host = Some("web-api-07".to_owned());
            app.focused().session.select_all();
            let id = app.focused().id;
            let _ = app.update(Message::View(
                id,
                crate::view::ViewEvent::ContextMenu {
                    position: iced::Point::new(120.0, 80.0),
                    block: None,
                },
            ));
            let _ = app.update(Message::Menu(crate::menu::Message::OpenGroup(
                crate::menu::Group::Pane,
            )));
            app.w.anims.settle(|_| true);
            shot(&app, size, &dir, &format!("ctx-host-{tag}-{w}x{h}"));
            let _ = app.update(Message::Menu(crate::menu::Message::Customize));
            app.w.anims.settle(|_| true);
            shot(&app, size, &dir, &format!("ctx-custom-{tag}-{w}x{h}"));
        }
        // PATINA_ONLY=main skips the settings pages, PATINA_ONLY=settings the rest.
        if only == "main" {
            continue;
        }
        for (w, h) in DIALOG {
            let size = Size::new(w, h);
            let mut app = crate::test_env::app();
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            app.w.window_width = w;
            app.w.window_height = h;
            let _ = app.update(Message::Title(crate::titlebar::Event::OpenSettings));
            for category in Category::ALL.into_iter().filter(|c| {
                std::env::var("PATINA_PAGES")
                    .map_or(true, |p| p.split(',').any(|n| n == format!("{c:?}")))
            }) {
                let mut dialog =
                    State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
                dialog.category = category;
                dialog.modules.set_rows(app.modules.rows());
                app.settings_dialog = Some(dialog);
                app.w.anims.settle(|_| true);
                shot(
                    &app,
                    size,
                    &dir,
                    &format!("set-{tag}-{w}x{h}-{:?}", category),
                );
            }
        }
    }
    crate::i18n::set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}

fn write_png(dir: &std::path::Path, name: &str, pixels: &[u8], size: Size) {
    let (w, h) = (size.width as u32, size.height as u32);
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
    writer.finish().unwrap();
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn cards() {
    use crate::rights_card::{dialog, View};
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (lang, scheme, tag) in variants() {
        crate::i18n::set_language(lang);
        crate::colors::set_scheme(scheme);
        for (w, h) in [(640.0, 360.0), (1100.0, 700.0)] {
            let size = Size::new(w, h);
            let long = "x".repeat(70) + " " + &"very-long-resource-name ".repeat(7);
            let view = View {
                id: 1,
                subject: "Plugin Alarm list with a very long name indeed, longer than eighty chars"
                    .to_owned(),
                right_title: crate::rights_titles::title("net.fetch"),
                right_id: "net.fetch".to_owned(),
                resource: Some(long.clone()),
                why: Some(long),
                powerful: true,
                scopes: vec![
                    patina_rights::Scope::Once,
                    patina_rights::Scope::Session,
                    patina_rights::Scope::Always,
                ],
                level: patina_rights::Level::Ask,
                armed: true,
                waiting: 3,
            };
            let card =
                iced::widget::container(dialog(&view, 1.0, None, h)).center(iced::Length::Fill);
            let theme = if scheme.light() {
                iced::Theme::Light
            } else {
                iced::Theme::Dark
            };
            let pixels = crate::shots::raster_of(card.into(), size, &theme);
            write_png(&dir, &format!("rights-{tag}-{w}x{h}"), &pixels, size);
        }
    }
}
