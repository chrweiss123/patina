// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: every block of the foundation on one page. The build test runs it in every
//! built-in scheme, at the smallest and largest scale, in both languages, with and without
//! reduced motion; the ignored test draws it into `PATINA_SCREENS_DIR` to look at.

use iced::widget::{column, row};

use crate::present_view::text;
use iced::{Element, Size};

use super::*;
use crate::colors;
use crate::schemes::BUILT_IN;
use crate::theme::dim;

#[derive(Clone, Debug)]
enum Msg {
    Nothing,
    Flag(bool),
    Pick(u8),
}

fn gallery<'a>() -> Element<'a, Msg> {
    let look = tokens();
    let c = look.c;
    let options = || {
        vec![
            (0u8, "Off".to_owned()),
            (1, "For patterns".to_owned()),
            (2, "For all systems".to_owned()),
        ]
    };
    let icons = row(Name::ALL
        .iter()
        .map(|n| icon(*n, 20.0, c.text))
        .collect::<Vec<Element<'a, Msg>>>())
    .spacing(look.space.m);
    let hues = row(Hue::ALL
        .iter()
        .map(|h| badge(format!("{h:?}"), *h))
        .collect::<Vec<Element<'a, Msg>>>())
    .spacing(look.space.s);
    let chips = row(Access::ALL
        .iter()
        .map(|a| access_chip(*a))
        .collect::<Vec<Element<'a, Msg>>>())
    .spacing(look.space.s);
    let notices = column(
        Severity::ALL
            .iter()
            .map(|s| {
                Element::from(
                    Notice::new(*s, "Something happened that you should know about.")
                        .title(format!("{s:?}"))
                        .action(button_of("Details", Kind::Secondary).on_press(Msg::Nothing)),
                )
            })
            .collect::<Vec<_>>(),
    )
    .spacing(look.space.s);
    let buttons = row![
        button_of("Primary", Kind::Primary).on_press(Msg::Nothing),
        button_of("Secondary", Kind::Secondary).on_press(Msg::Nothing),
        button_of("Danger", Kind::Danger).on_press(Msg::Nothing),
        button_of("Ghost", Kind::Ghost).on_press(Msg::Nothing),
        button_of("Disabled", Kind::Primary),
        button_icon(Name::Download, "With icon", Kind::Secondary).on_press(Msg::Nothing),
        icon_button(Name::More, "More", Kind::Ghost, Some(Msg::Nothing)),
    ]
    .spacing(look.space.m);
    let body = column![
        page_header(
            "Hosts & Broadcast",
            "Host lists and checks.",
            Some(status_pill("Vault unlocked · locks in 8 min", Hue::Success))
        ),
        Card::new(
            column![
                Field::new(
                    "Connection checks",
                    Segmented::new(options(), 1, Msg::Pick).focused(true)
                )
                .help("Shows how the host is doing.")
                .default_text("Off")
                .changed(Msg::Nothing),
                Field::new(
                    "Ask before sending to live hosts",
                    toggle(true, false, Msg::Flag)
                ),
                Field::new("Locked by policy", toggle_locked(false)),
                Field::new(
                    "Label",
                    toggle_labeled("Broadcast frame in colour", false, true, Msg::Flag)
                ),
            ]
            .spacing(look.space.l)
        )
        .title("Connection checks")
        .subtitle("Read only, over the shared ssh connection.")
        .action(button_of("Groups …", Kind::Secondary).on_press(Msg::Nothing)),
        row![
            Element::from(NavItem::new(Name::Sliders, "General", Msg::Nothing)),
            Element::from(
                NavItem::new(Name::Server, "Hosts", Msg::Nothing)
                    .selected(true)
                    .focused(true)
            ),
            Element::from(NavItem::new(Name::Sparkles, "AI", Msg::Nothing).locked(true)),
            Element::from(
                NavItem::new(Name::Key, "Secrets", Msg::Nothing)
                    .locked(true)
                    .sub(true)
            ),
        ]
        .spacing(look.space.m),
        icons,
        hues,
        chips,
        buttons,
        notices,
        EmptyState::new(Name::Key, "No secrets yet")
            .hint("Create a vault to keep secrets.")
            .action(button_of("New secret", Kind::Primary).on_press(Msg::Nothing)),
        toast(
            "Saved: host check \"For patterns\"",
            Some(("Undo".to_owned(), Msg::Nothing)),
            Msg::Nothing
        ),
        ConfirmBar::new(2, Msg::Nothing, Msg::Nothing)
            .summary("Script level → Confirm")
            .pulse(0.6),
        ConfirmBar::new(1, Msg::Nothing, Msg::Nothing),
        text("end"),
    ]
    .spacing(look.space.l);
    iced::widget::scrollable(body).into()
}

fn dialog<'a>() -> Element<'a, Msg> {
    Dialog::new("Unsaved changes")
        .mark(Name::Warning, Hue::Warning)
        .body(text(
            "2 changes are not applied yet. What should happen to them?",
        ))
        .buttons(vec![
            button_of("Cancel", Kind::Secondary)
                .on_press(Msg::Nothing)
                .into(),
            button_of("Discard", Kind::Danger)
                .on_press(Msg::Nothing)
                .into(),
            button_of("Apply", Kind::Primary)
                .on_press(Msg::Nothing)
                .into(),
        ])
        .footnote("Shown when closing the settings and when leaving a page.")
        .modal(Some(Msg::Nothing))
}

#[test]
fn every_block_builds_in_every_scheme_scale_language_and_motion() {
    let _ = crate::view::measure_cell(14.0);
    for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
        crate::i18n::set_language(language);
        for scheme in BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                dim::with_ui_scale(scale, || {
                    for reduce in [false, true] {
                        set_reduce_motion(reduce);
                        set_accent(reduce.then_some([0xd0, 0x30, 0x90]));
                        let _ = gallery();
                        let _ = dialog();
                    }
                });
            }
        }
    }
    set_reduce_motion(false);
    set_accent(None);
    colors::set_scheme(colors::Scheme::PatinaDark);
    crate::i18n::set_language(crate::i18n::Lang::En);
}

#[test]
fn the_texts_of_the_blocks_are_translated() {
    crate::i18n::set_language(crate::i18n::Lang::De);
    for text in [
        "free",
        "confirm",
        "touch",
        "blocked",
        "changed",
        "reset",
        "Apply",
        "Discard",
        "Close",
        "1 change",
        "{count} changes",
        "Default: {value}",
        "Changes are confirmed first",
    ] {
        assert_ne!(
            crate::i18n::tr_in(crate::i18n::Lang::De, text),
            text,
            "{text}"
        );
    }
    assert_eq!(count_text(1), "1 Änderung");
    assert_eq!(count_text(3), "3 Änderungen");
    crate::i18n::set_language(crate::i18n::Lang::En);
    assert_eq!(count_text(3), "3 changes");
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn foundation_shots() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, scheme) in [
        ("dark", colors::Scheme::PatinaDark),
        ("light", colors::Scheme::PatinaLight),
    ] {
        colors::set_scheme(scheme);
        let size = Size::new(1100.0, 1500.0);
        let theme = iced::Theme::Dark;
        for (what, element) in [("gallery", gallery()), ("dialog", dialog())] {
            let ground = tokens().c.window;
            let element = iced::widget::container(element)
                .padding(16)
                .width(iced::Length::Fill)
                .height(iced::Length::Fill)
                .style(style::boxed(ground, ground, 0.0, 0.0));
            let pixels = crate::shots::raster_of(element.into(), size, &theme);
            let path = dir.join(format!("ui-{what}-{name}.png"));
            let file = std::fs::File::create(&path).unwrap();
            let mut enc = png::Encoder::new(
                std::io::BufWriter::new(file),
                size.width as u32,
                size.height as u32,
            );
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
            eprintln!("wrote {}", path.display());
        }
    }
    colors::set_scheme(colors::Scheme::PatinaDark);
}
