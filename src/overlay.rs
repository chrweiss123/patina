// SPDX-License-Identifier: GPL-3.0-or-later
//! The shared building blocks of every floating surface: the card (colour,
//! radius, border, shadow), the modal layer (scrim, placement, dismissal) and the
//! small widgets the dialogs share (titles, hints, buttons, inputs, list rows,
//! pills, switches, dividers).
//!
//! All values come from `theme`. Every overlay is built from [`card`] and shown
//! through [`modal`] (or, for the context menu, floats on a transparent
//! click-catcher), so an appearance animation (fade, slide) only has to be added
//! to these two functions.

// Some helpers are used by only one overlay yet (settings follow in a later stage).
#![allow(dead_code)]

use crate::fonts;
use crate::icons::{self, Glyph};
use crate::theme::{self, dim, ButtonKind, PillKind, Surface};
use iced::widget::{button, column, container, mouse_area, opaque, row, space, text, text_editor, text_input, toggler, Container};
use iced::widget::text::IntoFragment;
use iced::{alignment, Background, Border, Color, Element, Length, Padding};

// ---- Card and modal layer ----

/// Which kind of card: radius and shadow follow the designs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// Large dialogs (host list, settings): radius 16, large shadow.
    Dialog,
    /// Picker and confirmations: radius 14, large shadow.
    Panel,
    /// Context menu: radius 12, menu shadow.
    Menu,
    /// Small floating cards (search bar): radius 12, card shadow.
    Floating,
}

impl CardKind {
    pub fn radius(self) -> f32 {
        match self {
            CardKind::Dialog => dim::radius_card_large(),
            CardKind::Panel => dim::radius_card_medium(),
            CardKind::Menu | CardKind::Floating => dim::radius_card(),
        }
    }

    fn surface(self) -> Surface {
        match self {
            CardKind::Dialog | CardKind::Panel => Surface::Overlay,
            CardKind::Menu => Surface::Menu,
            CardKind::Floating => Surface::Floating,
        }
    }
}

/// The card: card colour, 1 px line border, rounded, with the shadow of its kind.
pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>, kind: CardKind) -> Container<'a, M> {
    container(content).style(theme::container_style(kind.surface(), kind.radius()))
}

/// Where the card sits on the scrim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Center,
    /// Horizontally centred, this far (design pixels) below the top edge.
    Top(f32),
}

/// The modal layer: a dimming scrim over the whole window with the card on it.
/// Everything below stays inert (`opaque`). `on_dismiss` is sent for a click
/// beside the card; `None` keeps the dialog open (a pasted list must not be
/// lost by accident).
pub fn modal<'a, M: Clone + 'a>(card: impl Into<Element<'a, M>>, place: Place, on_dismiss: Option<M>) -> Element<'a, M> {
    let layer = container(opaque(card))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .style(theme::scrim_style);
    let layer = match place {
        Place::Center => layer.align_y(alignment::Vertical::Center),
        Place::Top(offset) => layer.align_y(alignment::Vertical::Top).padding(Padding { top: dim::scaled(offset), ..Padding::ZERO }),
    };
    match on_dismiss {
        Some(message) => opaque(mouse_area(layer).on_press(message)),
        None => opaque(layer),
    }
}

// ---- Text ----

/// Dialog title: Inter SemiBold.
pub fn title<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    text(label).size(dim::font_heading()).font(fonts::UI_SEMIBOLD).into()
}

/// Dialog title at a given size (the host list dialog's is a little larger).
pub fn title_sized<'a, M: 'a>(label: impl IntoFragment<'a>, size: f32) -> Element<'a, M> {
    text(label).size(size).font(fonts::UI_SEMIBOLD).into()
}

/// Small upper-case heading above a group of fields.
pub fn section_label<'a, M: 'a>(label: &str) -> Element<'a, M> {
    text(label.to_uppercase()).size(dim::font_small()).font(fonts::UI_SEMIBOLD).color(theme::tokens().text_tertiary).into()
}

/// Secondary text below a title or field.
pub fn hint<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    text(label).size(dim::font_small()).color(theme::tokens().text_tertiary).into()
}

/// Hint text in a given colour (warnings, errors).
pub fn hint_colored<'a, M: 'a>(label: impl IntoFragment<'a>, color: Color) -> Element<'a, M> {
    text(label).size(dim::font_small()).color(color).into()
}

/// A shortcut hint: the key emphasised, then what it does ("Enter open").
pub fn key_hint<'a, M: 'a>(key: &str, action: &str) -> Element<'a, M> {
    let t = theme::tokens();
    row![
        text(key.to_owned()).size(dim::font_small()).font(fonts::UI_MEDIUM).color(t.text_icon),
        text(action.to_owned()).size(dim::font_small()).color(t.text_tertiary),
    ]
    .spacing(dim::space_xs())
    .into()
}

// ---- Dividers and insets ----

/// A horizontal 1 px line.
pub fn divider<'a, M: 'a>() -> Element<'a, M> {
    container(space::horizontal())
        .width(Length::Fill)
        .height(Length::Fixed(dim::border_width()))
        .style(|_theme| container::Style { background: Some(Background::Color(theme::tokens().line_divider)), ..container::Style::default() })
        .into()
}

/// Style of the dark inset area inside a card (lists, code blocks).
pub fn inset_style(radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(theme::tokens().inset)),
        border: Border { radius: radius.into(), ..Border::default() },
        ..container::Style::default()
    }
}

/// An inset area (radius 8) around `content`.
pub fn inset<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Container<'a, M> {
    container(content).style(inset_style(dim::radius_button()))
}

/// Footer strip of a dialog: slightly darker, rounded at the bottom like the card.
pub fn footer_style(card_radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(theme::tokens().inset)),
        border: Border { radius: iced::border::Radius { top_left: 0.0, top_right: 0.0, bottom_right: card_radius, bottom_left: card_radius }, ..Border::default() },
        ..container::Style::default()
    }
}

/// The line between a dialog's header/body/footer sections, drawn as a card-wide strip.
pub fn section<'a, M: 'a>(content: impl Into<Element<'a, M>>, padding: impl Into<Padding>) -> Container<'a, M> {
    container(content).padding(padding).width(Length::Fill)
}

// ---- Pills, chips and tags ----

/// A fully round small label (11 px semibold), as in the pane header.
pub fn pill<'a, M: 'a>(label: impl IntoFragment<'a>, kind: PillKind) -> Element<'a, M> {
    container(text(label).size(dim::font_caption()).font(fonts::UI_SEMIBOLD))
        .padding(theme::pill_padding())
        .style(theme::pill_style(kind))
        .into()
}

/// A round status chip (12 px), e.g. "8 hosts", "1 invalid"; also the filter chips.
pub fn chip<'a, M: 'a>(label: impl IntoFragment<'a>, kind: PillKind) -> Element<'a, M> {
    container(text(label).size(dim::font_small()).font(fonts::UI_MEDIUM))
        .padding([dim::space_xs(), 10.0])
        .style(theme::pill_style(kind))
        .into()
}

/// A square-ish source tag at the end of a list row ("List", "History").
pub fn tag<'a, M: 'a>(label: impl IntoFragment<'a>, kind: PillKind) -> Element<'a, M> {
    container(text(label).size(dim::font_caption()))
        .padding([3.0, dim::space_m()])
        .style(theme::tag_style(kind))
        .into()
}

/// A rounded square with an icon in a soft colour (the warning mark of a confirmation).
pub fn icon_tile<'a, M: 'a>(glyph: Glyph, kind: PillKind) -> Element<'a, M> {
    let size = 36.0;
    let (background, color) = theme::pill_colors(kind);
    container(icons::icon(glyph, color, dim::scaled(size)))
        .width(Length::Fixed(dim::scaled(size)))
        .height(Length::Fixed(dim::scaled(size)))
        .center_x(Length::Fixed(dim::scaled(size)))
        .center_y(Length::Fixed(dim::scaled(size)))
        .style(move |_| container::Style {
            background: Some(Background::Color(background)),
            border: Border { radius: 10.0.into(), ..Border::default() },
            ..container::Style::default()
        })
        .into()
}

// ---- Buttons ----

/// A dialog button (36 px high, radius 9). `None`: disabled.
pub fn action<'a, M: Clone + 'a>(label: impl IntoFragment<'a>, kind: ButtonKind, on_press: Option<M>) -> Element<'a, M> {
    sized_action(label, kind, on_press, dim::control_height(), dim::radius_button_large(), dim::space_xl())
}

/// A compact button (30 px high, radius 8) for bars and footers.
pub fn compact_action<'a, M: Clone + 'a>(label: impl IntoFragment<'a>, kind: ButtonKind, on_press: Option<M>) -> Element<'a, M> {
    sized_action(label, kind, on_press, 30.0, dim::radius_button(), dim::space_l())
}

fn sized_action<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    kind: ButtonKind,
    on_press: Option<M>,
    height: f32,
    radius: f32,
    padding_x: f32,
) -> Element<'a, M> {
    let font = if kind == ButtonKind::Secondary || kind == ButtonKind::Ghost { fonts::UI_MEDIUM } else { fonts::UI_SEMIBOLD };
    button(container(text(label).size(dim::font_ui()).font(font)).center_y(Length::Fill))
        .padding([0.0, padding_x])
        .height(Length::Fixed(height))
        .on_press_maybe(on_press)
        .style(theme::button_style_with_radius(kind, radius))
        .into()
}

/// A square icon button (search bar: previous, next, close).
pub fn icon_action<'a, M: Clone + 'a>(glyph: Glyph, color: Color, on_press: M) -> Element<'a, M> {
    let size = 30.0;
    button(container(icons::icon(glyph, color, dim::scaled(size))).center(Length::Fill))
        .padding(0)
        .width(Length::Fixed(dim::scaled(size)))
        .height(Length::Fixed(dim::scaled(size)))
        .on_press(on_press)
        .style(theme::button_style_with_radius(ButtonKind::Ghost, 7.0))
        .into()
}

// ---- Inputs ----

fn input_colors(focused: bool, hovered: bool) -> (Color, Color) {
    let t = theme::tokens();
    let line = if focused {
        t.verdigris_border_soft
    } else if hovered {
        t.line_strong
    } else {
        t.line
    };
    (t.fill_subtle, line)
}

/// A boxed text input: inset fill, rounded, verdigris border while focused.
pub fn input_style(radius: f32) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let t = theme::tokens();
        let (background, line) = input_colors(
            matches!(status, text_input::Status::Focused { .. }),
            matches!(status, text_input::Status::Hovered),
        );
        text_input::Style {
            background: Background::Color(background),
            border: Border { color: line, width: dim::border_width(), radius: radius.into() },
            icon: t.text_tertiary,
            placeholder: t.text_weak,
            value: t.text,
            selection: t.verdigris_border_soft,
        }
    }
}

/// An input without fill and border, for use inside a container that draws them.
pub fn bare_input_style(_: &iced::Theme, _: text_input::Status) -> text_input::Style {
    let t = theme::tokens();
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: t.text_tertiary,
        placeholder: t.text_weak,
        value: t.text,
        selection: t.verdigris_border_soft,
    }
}

/// A multi-line editor in the look of [`input_style`], darker (the pasted list).
pub fn editor_style(radius: f32) -> impl Fn(&iced::Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let t = theme::tokens();
        let focused = matches!(status, text_editor::Status::Focused { .. });
        text_editor::Style {
            background: Background::Color(t.inset),
            border: Border {
                color: if focused { t.verdigris_border_soft } else { t.line },
                width: dim::border_width(),
                radius: radius.into(),
            },
            placeholder: t.text_weak,
            value: t.text_icon,
            selection: t.verdigris_border_soft,
        }
    }
}

/// A container that looks like a focused field, to wrap a bare input with an
/// icon or counter next to it.
pub fn field_frame_style(radius: f32, focused: bool) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| {
        let (background, line) = input_colors(focused, false);
        container::Style {
            background: Some(Background::Color(background)),
            border: Border { color: line, width: dim::border_width(), radius: radius.into() },
            ..container::Style::default()
        }
    }
}

// ---- List rows, marks, switches ----

/// Style of a selectable list row (menu entry, picker row): transparent, verdigris-soft
/// when highlighted or hovered.
pub fn row_style(highlighted: bool, radius: f32) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let t = theme::tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        button::Style {
            background: (highlighted || hovered).then_some(Background::Color(t.verdigris_soft)),
            text_color: if disabled { t.text_weak } else { t.text },
            border: Border { radius: radius.into(), ..Border::default() },
            ..button::Style::default()
        }
    }
}

/// The selection mark of a list row: an 18 px rounded box, filled with a check when selected.
pub fn checkbox_mark<'a, M: 'a>(selected: bool) -> Element<'a, M> {
    let size = dim::scaled(18.0);
    let check: Element<'a, M> = if selected { icons::icon(Glyph::Check, theme::tokens().on_verdigris, dim::scaled(12.0)) } else { space::horizontal().into() };
    container(check)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(move |_| {
            let t = theme::tokens();
            container::Style {
                background: selected.then_some(Background::Color(t.verdigris)),
                border: Border {
                    color: if selected { t.verdigris } else { t.text_weak },
                    width: if selected { 0.0 } else { 1.5 },
                    radius: 5.0.into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// Style of a switch: verdigris when on, a neutral track when off.
pub fn switch_style(_: &iced::Theme, status: toggler::Status) -> toggler::Style {
    let t = theme::tokens();
    let on = match status {
        toggler::Status::Active { is_toggled } | toggler::Status::Hovered { is_toggled } | toggler::Status::Disabled { is_toggled } => is_toggled,
    };
    toggler::Style {
        background: Background::Color(if on { t.verdigris } else { t.fill_button_hover }),
        background_border_width: 0.0,
        background_border_color: Color::TRANSPARENT,
        foreground: Background::Color(if on { t.text } else { t.text_tertiary }),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: Some(t.text_secondary),
        border_radius: None,
        padding_ratio: 0.2,
    }
}

/// A labelled switch.
pub fn switch<'a, M: 'a>(on: bool, label: impl IntoFragment<'a>, on_toggle: impl Fn(bool) -> M + 'a) -> Element<'a, M> {
    toggler(on)
        .label(label)
        .on_toggle(on_toggle)
        .size(dim::scaled(20.0))
        .text_size(dim::font_ui())
        .spacing(dim::space_m())
        .style(switch_style)
        .into()
}

// ---- Bars ----

/// Look of a soft strip (connection bar, update banner).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarKind {
    /// Plain card strip with a line border.
    Neutral,
    /// Verdigris tinted: information that needs a decision (update, ended connection).
    Accent,
}

/// A rounded soft strip for status messages, with its content vertically centred.
pub fn bar<'a, M: 'a>(content: impl Into<Element<'a, M>>, kind: BarKind) -> Container<'a, M> {
    container(content)
        .padding([dim::space_xs(), dim::space_l()])
        .width(Length::Fill)
        .align_y(alignment::Vertical::Center)
        .style(move |_| {
            let t = theme::tokens();
            let (background, line) = match kind {
                BarKind::Neutral => (t.card, t.line),
                BarKind::Accent => (t.banner, t.verdigris_border_soft),
            };
            container::Style {
                background: Some(Background::Color(background)),
                text_color: Some(t.text),
                border: Border { color: line, width: dim::border_width(), radius: dim::radius_card().into() },
                ..container::Style::default()
            }
        })
}

/// The bar's row: message on the left (filling), the buttons right.
pub fn bar_row<'a, M: 'a>(message: Element<'a, M>, buttons: Vec<Element<'a, M>>) -> Element<'a, M> {
    row![message].extend(buttons).spacing(dim::space_m()).align_y(alignment::Vertical::Center).into()
}

/// Gives a stack of `column!` children the standard dialog spacing.
pub fn stack_spacing() -> f32 {
    dim::space_l()
}

/// A labelled field: small secondary label above the field.
pub fn labeled<'a, M: 'a>(label: impl IntoFragment<'a>, field: impl Into<Element<'a, M>>) -> Element<'a, M> {
    column![text(label).size(dim::font_small()).color(theme::tokens().text_tertiary), field.into()].spacing(dim::space_xs()).into()
}
