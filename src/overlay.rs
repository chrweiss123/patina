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

use crate::anim;
use crate::fonts;
use crate::icons::{self, Glyph};
use crate::present_view::{text, text_input};
use crate::theme::{self, dim, ButtonKind, PillKind, Surface};
use iced::widget::text::IntoFragment;
use iced::widget::{
    button, column, container, mouse_area, opaque, row, space, text_editor, toggler, Container,
};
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
/// `anim` is the appearance progress (0..1, eased); at 1 the card is fully drawn.
pub fn card<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    kind: CardKind,
    anim: f32,
) -> Container<'a, M> {
    let style = theme::container_style(kind.surface(), kind.radius());
    container(content).style(move |theme| faded(style(theme), anim))
}

/// `style` with background, border and shadow made translucent by `anim`
/// (0 = invisible, 1 = unchanged). The content of the card is not touched.
pub fn faded(style: container::Style, anim: f32) -> container::Style {
    if anim >= 1.0 {
        return style;
    }
    container::Style {
        background: style.background.map(|background| match background {
            Background::Color(color) => Background::Color(anim::scale_alpha(color, anim)),
            other => other,
        }),
        border: Border {
            color: anim::scale_alpha(style.border.color, anim),
            ..style.border
        },
        shadow: iced::Shadow {
            color: anim::scale_alpha(style.shadow.color, anim),
            ..style.shadow
        },
        ..style
    }
}

/// The dimming scrim at appearance progress `anim`.
pub fn scrim(anim: f32) -> container::Style {
    let style = theme::scrim_style(&iced::Theme::Dark);
    faded(style, anim)
}

/// Where the card sits on the scrim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Center,
    /// Horizontally centred, this far (design pixels) below the top edge.
    Top(f32),
    /// The card's top left corner this far (logical pixels) from the window's (the settings
    /// dialog, which can be moved).
    At(f32, f32),
}

/// The modal layer: a dimming scrim over the whole window with the card on it.
/// Everything below stays inert (`opaque`). `on_dismiss` is sent for a click
/// beside the card; `None` keeps the dialog open (a pasted list must not be
/// lost by accident). While `anim` (0..1) is below 1 the scrim is fading in and
/// the card slides a few pixels down into place; at 1 the layer is the plain one.
pub fn modal<'a, M: Clone + 'a>(
    card: impl Into<Element<'a, M>>,
    place: Place,
    on_dismiss: Option<M>,
    anim: f32,
) -> Element<'a, M> {
    let layer = container(opaque(card))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_theme| scrim(anim));
    let layer = match place {
        Place::Center => layer
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center),
        Place::Top(_) => layer
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Top),
        Place::At(..) => layer
            .align_x(alignment::Horizontal::Left)
            .align_y(alignment::Vertical::Top),
    }
    .padding(layer_padding(place, anim));
    match on_dismiss {
        Some(message) => opaque(mouse_area(layer).on_press(message)),
        None => opaque(layer),
    }
}

/// The padding of the modal layer: the card's top offset plus the slide still to go.
/// A centred card moves by half the top padding, so it gets twice the slide.
pub fn layer_padding(place: Place, anim: f32) -> Padding {
    let slide = anim::slide_offset(anim);
    match place {
        Place::Center => Padding {
            top: 2.0 * slide,
            ..Padding::ZERO
        },
        Place::Top(offset) => Padding {
            top: dim::scaled(offset) + slide,
            ..Padding::ZERO
        },
        Place::At(left, top) => Padding {
            top: top + slide,
            left,
            ..Padding::ZERO
        },
    }
}

// ---- Text ----

/// Dialog title: Inter SemiBold.
pub fn title<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    text(label)
        .size(dim::font_heading())
        .font(fonts::UI_SEMIBOLD)
        .into()
}

/// Dialog title at a given size (the host list dialog's is a little larger).
pub fn title_sized<'a, M: 'a>(label: impl IntoFragment<'a>, size: f32) -> Element<'a, M> {
    text(label).size(size).font(fonts::UI_SEMIBOLD).into()
}

/// Small upper-case heading above a group of fields.
pub fn section_label<'a, M: 'a>(label: &str) -> Element<'a, M> {
    text(label.to_uppercase())
        .size(dim::font_small())
        .font(fonts::UI_SEMIBOLD)
        .color(theme::tokens().text_tertiary)
        .into()
}

/// Secondary text below a title or field.
pub fn hint<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    text(label)
        .size(dim::font_small())
        .color(theme::tokens().text_tertiary)
        .into()
}

/// Hint text in a given colour (warnings, errors).
pub fn hint_colored<'a, M: 'a>(label: impl IntoFragment<'a>, color: Color) -> Element<'a, M> {
    text(label).size(dim::font_small()).color(color).into()
}

/// A shortcut hint: the key emphasised, then what it does ("Enter open").
pub fn key_hint<'a, M: 'a>(key: &str, action: &str) -> Element<'a, M> {
    let t = theme::tokens();
    row![
        text(key.to_owned())
            .size(dim::font_small())
            .font(fonts::UI_MEDIUM)
            .color(t.text_icon),
        text(action.to_owned())
            .size(dim::font_small())
            .color(t.text_tertiary),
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
        .style(|_theme| container::Style {
            background: Some(Background::Color(theme::tokens().line_divider)),
            ..container::Style::default()
        })
        .into()
}

/// Style of the dark inset area inside a card (lists, code blocks).
pub fn inset_style(radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(theme::tokens().inset)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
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
        border: Border {
            radius: iced::border::Radius {
                top_left: 0.0,
                top_right: 0.0,
                bottom_right: card_radius,
                bottom_left: card_radius,
            },
            ..Border::default()
        },
        ..container::Style::default()
    }
}

// ---- Pills, chips and tags ----

/// A round status chip (12 px), e.g. "8 hosts", "1 invalid"; also the filter chips.
pub fn chip<'a, M: 'a>(label: impl IntoFragment<'a>, kind: PillKind) -> Element<'a, M> {
    // A badge never wraps: in a narrow place it is cut, not broken over two lines.
    let label = text(label)
        .size(dim::font_small())
        .font(fonts::UI_MEDIUM)
        .wrapping(text::Wrapping::None);
    container(label)
        .padding([dim::space_xs(), dim::space_m()])
        .style(theme::pill_style(kind))
        .into()
}

/// A small round label in the caption size ("Running", "Powerful plugin", "Check").
pub fn pill<'a, M: 'a>(label: &str, kind: PillKind) -> Element<'a, M> {
    container(
        text(label.to_owned())
            .size(dim::font_caption())
            .font(fonts::UI_SEMIBOLD),
    )
    .padding(theme::pill_padding())
    .style(theme::pill_style(kind))
    .into()
}

/// A square-ish source tag at the end of a list row ("List", "History").
pub fn tag<'a, M: 'a>(label: impl IntoFragment<'a>, kind: PillKind) -> Element<'a, M> {
    container(text(label).size(dim::font_caption()))
        .padding([dim::scaled(3.0), dim::space_m()])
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
            border: Border {
                radius: dim::scaled(10.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

// ---- Buttons ----

/// A dialog button (36 px high, radius 9). `None`: disabled.
pub fn action<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    kind: ButtonKind,
    on_press: Option<M>,
) -> Element<'a, M> {
    sized_action(
        label,
        kind,
        on_press,
        dim::control_height(),
        dim::radius_button_large(),
        dim::space_xl(),
    )
}

/// A compact button (30 px high, radius 8) for bars and footers.
pub fn compact_action<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    kind: ButtonKind,
    on_press: Option<M>,
) -> Element<'a, M> {
    sized_action(
        label,
        kind,
        on_press,
        dim::scaled(30.0),
        dim::radius_button(),
        dim::space_l(),
    )
}

fn sized_action<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    kind: ButtonKind,
    on_press: Option<M>,
    height: f32,
    radius: f32,
    padding_x: f32,
) -> Element<'a, M> {
    let font = if kind == ButtonKind::Secondary || kind == ButtonKind::Ghost {
        fonts::UI_MEDIUM
    } else {
        fonts::UI_SEMIBOLD
    };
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
        .style(theme::button_style_with_radius(
            ButtonKind::Ghost,
            dim::scaled(7.0),
        ))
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
            border: Border {
                color: line,
                width: dim::border_width(),
                radius: radius.into(),
            },
            icon: t.text_tertiary,
            placeholder: t.text_weak,
            value: t.text,
            selection: t.verdigris_border_soft,
        }
    }
}

/// An input without fill and border, for use inside a container that draws them.
/// The style of an inline rename field (a tab's, a pane's name) with the given corner radius.
pub fn rename_input_style(
    radius: f32,
) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let t = theme::tokens();
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(t.fill_faint),
            border: Border {
                color: if focused { t.verdigris_border } else { t.line },
                width: dim::border_width(),
                radius: radius.into(),
            },
            icon: t.text_tertiary,
            placeholder: t.text_weak,
            value: t.text,
            selection: t.verdigris_soft_strong,
        }
    }
}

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
pub fn editor_style(
    radius: f32,
) -> impl Fn(&iced::Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let t = theme::tokens();
        let focused = matches!(status, text_editor::Status::Focused { .. });
        text_editor::Style {
            background: Background::Color(t.inset),
            border: Border {
                color: if focused {
                    t.verdigris_border_soft
                } else {
                    t.line
                },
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
            border: Border {
                color: line,
                width: dim::border_width(),
                radius: radius.into(),
            },
            ..container::Style::default()
        }
    }
}

// ---- List rows, marks, switches ----

/// Style of a selectable list row (menu entry, picker row): transparent, verdigris-soft
/// when highlighted or hovered.
pub fn row_style(
    highlighted: bool,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let t = theme::tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        button::Style {
            background: (highlighted || hovered).then_some(Background::Color(t.verdigris_soft)),
            text_color: if disabled { t.text_weak } else { t.text },
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

/// The selection mark of a list row: an 18 px rounded box, filled with a check when selected.
pub fn checkbox_mark<'a, M: 'a>(selected: bool) -> Element<'a, M> {
    let size = dim::scaled(18.0);
    let check: Element<'a, M> = if selected {
        icons::icon(
            Glyph::Check,
            theme::tokens().on_verdigris,
            dim::scaled(12.0),
        )
    } else {
        space::horizontal().into()
    };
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
                    width: if selected {
                        0.0
                    } else {
                        dim::scaled_hairline(1.5)
                    },
                    radius: dim::scaled(5.0).into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// The knob of a switch that is on: the light text colour, unless the accent is too light for that.
fn knob_on(t: &theme::Tokens) -> Color {
    if crate::schemes::contrast_ratio(theme::DARK.text, t.verdigris) >= 2.0 {
        theme::DARK.text
    } else {
        t.on_verdigris
    }
}

/// How much of a disabled switch shows (one the system policy holds).
const DISABLED_SWITCH_ALPHA: f32 = 0.45;

/// Style of a switch: verdigris when on, a neutral track when off; faded when disabled.
pub fn switch_style(_: &iced::Theme, status: toggler::Status) -> toggler::Style {
    let t = theme::tokens();
    let (on, disabled) = match status {
        toggler::Status::Active { is_toggled } | toggler::Status::Hovered { is_toggled } => {
            (is_toggled, false)
        }
        toggler::Status::Disabled { is_toggled } => (is_toggled, true),
    };
    let fade = |color: Color| {
        if disabled {
            theme::with_alpha(color, color.a * DISABLED_SWITCH_ALPHA)
        } else {
            color
        }
    };
    toggler::Style {
        background: Background::Color(fade(if on { t.verdigris } else { t.fill_button_hover })),
        background_border_width: 0.0,
        background_border_color: Color::TRANSPARENT,
        // The knob is the warm white of the dark scheme (a dark knob on the light track reads badly);
        // on a very light accent (high contrast) it takes the dark text colour of the accent fill.
        foreground: Background::Color(fade(if on { knob_on(t) } else { t.text_tertiary })),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: Some(t.text_secondary),
        border_radius: None,
        padding_ratio: 0.2,
    }
}

/// A switch without a label (settings rows put the label beside it).
pub fn switch_bare<'a, M: 'a>(on: bool, on_toggle: impl Fn(bool) -> M + 'a) -> Element<'a, M> {
    toggler(on)
        .on_toggle(on_toggle)
        .size(dim::scaled(20.0))
        .style(switch_style)
        .into()
}

/// A switch that cannot be changed (the system policy holds it): greyed out, shows `on`.
pub fn switch_locked<'a, M: 'a>(on: bool) -> Element<'a, M> {
    toggler(on)
        .size(dim::scaled(20.0))
        .style(switch_style)
        .into()
}

/// A labelled switch.
pub fn switch<'a, M: 'a>(
    on: bool,
    label: impl IntoFragment<'a>,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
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
                border: Border {
                    color: line,
                    width: dim::border_width(),
                    radius: dim::radius_card().into(),
                },
                ..container::Style::default()
            }
        })
}

/// The bar's row: message on the left (filling), the buttons right.
pub fn bar_row<'a, M: 'a>(message: Element<'a, M>, buttons: Vec<Element<'a, M>>) -> Element<'a, M> {
    row![message]
        .extend(buttons)
        .spacing(dim::space_m())
        .align_y(alignment::Vertical::Center)
        .into()
}

/// A labelled field: small secondary label above the field.
pub fn labeled<'a, M: 'a>(
    label: impl IntoFragment<'a>,
    field: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    column![
        text(label)
            .size(dim::font_small())
            .color(theme::tokens().text_tertiary),
        field.into()
    ]
    .spacing(dim::space_xs())
    .into()
}

/// A pill that is a button (the broadcast pill of a pane, a pane's chip or mark of the
/// comparison): hovering strengthens its fill a little, so it reads as a button.
pub fn pill_button<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    kind: PillKind,
    message: M,
) -> Element<'a, M> {
    button(
        text(label)
            .size(dim::font_caption())
            .font(fonts::UI_SEMIBOLD)
            .wrapping(text::Wrapping::None),
    )
    .padding(theme::pill_padding())
    .on_press(message)
    .style(move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, text_color) = theme::pill_colors(kind);
        let background = if hovered {
            Color {
                a: (background.a * 1.7).min(1.0),
                ..background
            }
        } else {
            background
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color,
            border: Border {
                radius: dim::radius_pill().into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_appearance_changes_nothing() {
        let style = theme::container_style(Surface::Overlay, 14.0)(&iced::Theme::Dark);
        assert_eq!(faded(style, 1.0), style);
        assert_eq!(scrim(1.0), theme::scrim_style(&iced::Theme::Dark));
        assert_eq!(layer_padding(Place::Center, 1.0), Padding::ZERO);
        assert_eq!(
            layer_padding(Place::Top(80.0), 1.0),
            Padding {
                top: dim::scaled(80.0),
                ..Padding::ZERO
            }
        );
    }

    #[test]
    fn appearing_card_and_scrim_are_translucent() {
        let style = theme::container_style(Surface::Overlay, 14.0)(&iced::Theme::Dark);
        let start = faded(style, 0.0);
        assert_eq!(start.border.color.a, 0.0);
        assert_eq!(start.shadow.color.a, 0.0);
        assert!(matches!(start.background, Some(Background::Color(color)) if color.a == 0.0));
        // The shape stays the same, so nothing jumps.
        assert_eq!(start.border.radius, style.border.radius);
        assert_eq!(start.shadow.offset, style.shadow.offset);
        let half = faded(style, 0.5);
        assert!(
            matches!(half.background, Some(Background::Color(color)) if color.a > 0.0 && color.a < 1.0)
        );
        let scrim_half = scrim(0.5);
        assert!(
            matches!(scrim_half.background, Some(Background::Color(color)) if color.a < theme::tokens().scrim.a)
        );
    }

    #[test]
    fn card_slides_in_from_above_its_place() {
        let start = layer_padding(Place::Center, 0.0);
        let middle = layer_padding(Place::Center, 0.5);
        assert!(start.top > middle.top && middle.top > 0.0);
        assert!(
            layer_padding(Place::Top(80.0), 0.0).top > layer_padding(Place::Top(80.0), 1.0).top
        );
    }

    #[test]
    fn the_switch_knob_stays_visible_on_the_accent_in_every_scheme() {
        use crate::schemes::{contrast_ratio, BUILT_IN};
        for scheme in BUILT_IN {
            let t = scheme.tokens();
            let knob = knob_on(t);
            assert!(
                contrast_ratio(knob, t.verdigris) >= 2.0,
                "{}: knob on the accent fill",
                scheme.id()
            );
        }
        // Patina Light keeps the light knob; the light blue of Patina Dark gets the dark one.
        assert_eq!(
            knob_on(crate::schemes::Scheme::PatinaLight.tokens()),
            theme::DARK.text
        );
        assert_eq!(
            knob_on(crate::schemes::Scheme::PatinaDark.tokens()),
            theme::DARK.on_verdigris
        );
    }
}
