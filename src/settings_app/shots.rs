// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures of the generated pages (General, Appearance, Terminal) and of the search, drawn
//! with the software renderer into `PATINA_SCREENS_DIR`. To look at, not to compare.

use crate::settings_ui::{Category, Message as Settings, State};
use crate::shots::shot;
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

/// The pages of the 3.1 settings dialog in both languages, both schemes and two window widths
/// (below and above the two-column width), plus the save-rule states: the toast, the confirm
/// bar and the dialog "Unsaved changes". `PATINA_PAGES=General,Hosts` limits the pages.
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn dialog_matrix() {
    use crate::i18n::Lang;
    use crate::schemes::Scheme;
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pages = [
        Category::General,
        Category::Appearance,
        Category::Terminal,
        Category::Hosts,
        Category::Keys,
        Category::HostChecks,
        Category::SecretsEntries,
        Category::Secrets,
        Category::Privacy,
        Category::Remote,
        Category::Rights,
        Category::Policy,
        Category::Ai,
        Category::AiRights,
        Category::Plugins,
        Category::Modules,
        Category::System,
    ];
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            for (w, h) in [(1000.0, 700.0), (1400.0, 860.0)] {
                let tag = format!("{l}-{s}-{w}");
                if std::env::var("PATINA_VARIANTS")
                    .is_ok_and(|v| !v.split(',').any(|t| tag.starts_with(t)))
                {
                    continue;
                }
                let size = Size::new(w, h);
                let mut app = crate::test_env::app();
                crate::i18n::set_language(lang);
                crate::colors::set_scheme(scheme);
                app.w.window_width = w;
                app.w.window_height = h;
                let _ = app.update(Message::Title(crate::titlebar::Event::OpenSettings));
                for category in pages.into_iter().filter(|c| {
                    std::env::var("PATINA_PAGES")
                        .map_or(true, |p| p.split(',').any(|n| n == format!("{c:?}")))
                }) {
                    let mut dialog =
                        State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
                    dialog.category = category;
                    dialog.modules.set_rows(app.modules.rows());
                    app.settings_dialog = Some(dialog);
                    app.w.anims.settle(|_| true);
                    shot(&app, size, &dir, &format!("{l}-{s}-{w}-{category:?}"));
                }
                // The save rules: a change on an immediate page (toast), two staged changes on
                // a confirm page (bar), the dialog that asks when the page is left.
                let mut dialog =
                    State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
                dialog.category = Category::Hosts;
                app.settings_dialog = Some(dialog);
                let _ = app.update(Message::Settings(Settings::Set(
                    crate::settings_ui::Change::HostsTeleport(false),
                )));
                app.w.anims.settle(|_| true);
                shot(&app, size, &dir, &format!("{l}-{s}-{w}-toast"));
                let mut dialog =
                    State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
                dialog.category = Category::Secrets;
                app.settings_dialog = Some(dialog);
                for value in ["frei", "bestaetigen"] {
                    let _ = value;
                }
                let _ = app.update(Message::Settings(Settings::Item(
                    crate::settings_app::items::Msg::Set(
                        "secrets.lock_after_minutes",
                        patina_settings::Value::Int(45),
                    ),
                )));
                shot(&app, size, &dir, &format!("{l}-{s}-{w}-pending"));
                let _ = app.update(Message::Settings(Settings::Select(Category::General)));
                shot(&app, size, &dir, &format!("{l}-{s}-{w}-unsaved"));
            }
        }
    }
    crate::i18n::set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}
