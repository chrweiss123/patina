// SPDX-License-Identifier: GPL-3.0-or-later
//! The menu of the presentation mode button (a right click on it): the mode on or off, what
//! is masked (the same choices as Settings → Security & privacy → Privacy) and the way to
//! the settings. A tick changes the setting at once and keeps the menu open.

use crate::present_view::text;
use iced::widget::{button, column, container, row};
use iced::{Element, Length, Point, Size};

use crate::i18n::tr;
use crate::modules::case::evidence::redact::Category;
use crate::modules::mt;
use crate::overlay::{self, CardKind};
use crate::theme::{self, dim};

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The mode on or off.
    Toggle,
    /// Mask a category or not.
    Mask(Category),
    /// Open the settings page.
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A click outside the menu (or Escape).
    Close,
    Choose(Choice),
}

/// The rows: the mode, a heading, the categories, the settings.
fn rows(on: bool, mask: &[Category]) -> Vec<(String, Option<bool>, Option<Choice>)> {
    let mut rows = vec![
        (
            mt(super::ID, "menu-title").to_owned(),
            Some(on),
            Some(Choice::Toggle),
        ),
        (mt(super::ID, "menu-mask").to_owned(), None, None),
    ];
    for category in Category::ALL {
        rows.push((
            tr(category.label()).to_owned(),
            Some(mask.contains(&category)),
            Some(Choice::Mask(category)),
        ));
    }
    rows.push((
        mt(super::ID, "menu-settings").to_owned(),
        None,
        Some(Choice::Settings),
    ));
    rows
}

fn width() -> f32 {
    dim::menu_width().max(dim::scaled(280.0))
}

/// The menu at `position` (window coordinates) as a layer over the whole window.
pub fn overlay<'a>(
    position: Point,
    on: bool,
    mask: &[Category],
    anim: f32,
) -> Element<'a, Message> {
    let rows = rows(on, mask);
    let padding = dim::space_s();
    let height = rows.len() as f32 * dim::menu_row_height() + 2.0 * padding;
    let size = Size::new(width(), height);
    crate::menu::anchored(position, size, 0.0, Message::Close, move |_| {
        let list = column(rows.iter().map(row_of)).width(Length::Fill);
        overlay::card(list, CardKind::Menu, anim)
            .padding(padding)
            .width(Length::Fixed(width()))
            .height(Length::Fixed(height))
            .into()
    })
}

/// One row: a heading in the weak colour, or a button with a check box (or none) and the label.
fn row_of<'a>(
    (label, checked, choice): &(String, Option<bool>, Option<Choice>),
) -> Element<'a, Message> {
    let t = theme::tokens();
    let Some(choice) = *choice else {
        return container(
            text(label.clone())
                .size(dim::font_caption())
                .font(crate::fonts::UI_SEMIBOLD)
                .color(t.text_weak)
                .wrapping(text::Wrapping::None),
        )
        .padding([0.0, dim::space_m()])
        .center_y(Length::Fixed(dim::menu_row_height()))
        .width(Length::Fill)
        .into();
    };
    let mark: Element<'a, Message> = match checked {
        Some(checked) => crate::modules::broadcast::menu::check_box(*checked),
        None => iced::widget::Space::new().width(dim::scaled(15.0)).into(),
    };
    let content = row![
        mark,
        text(label.clone())
            .size(dim::font_ui())
            .color(t.text)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    button(container(content).center_y(Length::Fill))
        .on_press(Message::Choose(choice))
        .width(Length::Fill)
        .height(Length::Fixed(dim::menu_row_height()))
        .padding([0.0, dim::space_m()])
        .style(overlay::row_style(false, dim::radius_button()))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_offer_the_mode_every_category_and_the_settings() {
        let rows = rows(true, &[Category::Ip]);
        assert_eq!(rows.len(), Category::ALL.len() + 3);
        assert_eq!(rows[0].1, Some(true));
        assert_eq!(rows[0].2, Some(Choice::Toggle));
        // The heading does nothing.
        assert_eq!(rows[1].2, None);
        assert_eq!(rows[2].2, Some(Choice::Mask(Category::Ip)));
        assert_eq!(rows[2].1, Some(true));
        assert_eq!(rows[3].1, Some(false));
        assert_eq!(rows.last().and_then(|row| row.2), Some(Choice::Settings));
    }

    #[test]
    fn the_button_takes_room_only_where_the_header_has_it() {
        use crate::titlebar::{presentation_anchor, presentation_space};
        // The smallest window keeps its one tab: no room (the search button's place shows it).
        assert_eq!(presentation_space(640.0), 0.0);
        assert_eq!(
            presentation_space(1000.0),
            dim::header_button() + dim::bar_gap()
        );
        // The menu opens left of the broadcast button, inside the window.
        let anchor = presentation_anchor(1000.0, false);
        let broadcast = crate::titlebar::broadcast_anchor(1000.0, false);
        assert!(anchor.x < broadcast.x && anchor.x > 0.0);
    }
}
