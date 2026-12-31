// SPDX-License-Identifier: GPL-3.0-or-later
//! The switch. On: accent track, knob in the on-accent colour. Off: raised track, muted knob
//! (both readable on the card). A switch the system policy holds is shown disabled.

use iced::widget::{mouse_area, row, toggler};
use iced::{mouse, Alignment, Background, Color, Element};

use super::style::ring;
use super::switch::Switch;
use super::tokens::tokens;

fn style(_: &iced::Theme, status: toggler::Status) -> toggler::Style {
    let look = tokens();
    let c = &look.c;
    let (on, off, hot) = match status {
        toggler::Status::Active { is_toggled } => (is_toggled, false, false),
        toggler::Status::Hovered { is_toggled } => (is_toggled, false, true),
        toggler::Status::Disabled { is_toggled } => (is_toggled, true, false),
    };
    let (track, knob, edge) = match (on, off) {
        (true, false) => (
            if hot { c.accent.hover } else { c.accent.base },
            c.accent.on,
            Color::TRANSPARENT,
        ),
        (false, false) => (c.raised, c.muted, c.border_strong),
        (true, true) => (c.accent.soft, c.disabled, Color::TRANSPARENT),
        (false, true) => (c.raised, c.disabled, c.border),
    };
    toggler::Style {
        background: Background::Color(track),
        background_border_width: if edge.a > 0.0 { 1.0 } else { 0.0 },
        background_border_color: edge,
        foreground: Background::Color(knob),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: Some(if off { c.disabled } else { c.text }),
        border_radius: None,
        padding_ratio: 0.2,
    }
}

/// The track and knob (the knob slides; see [`super::switch`]); without `on_toggle` disabled.
fn base<'a, M: 'a>(on: bool) -> Switch<'a, M> {
    Switch::new(on, tokens().font.body * 1.7, style)
}

/// A switch; `on_toggle` gets the new state. `focused`: draw the keyboard focus ring.
pub fn toggle<'a, M: 'a>(
    on: bool,
    focused: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    ring(base(on).on_toggle(on_toggle), focused, tokens().radius.pill)
}

/// A switch with its label beside it (the label is part of the click target).
pub fn toggle_labeled<'a, M: Clone + 'a>(
    label: impl Into<String>,
    on: bool,
    focused: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    let look = tokens();
    let flipped = on_toggle(!on);
    let text = mouse_area(super::style::label(label, look.font.body, look.c.text))
        .on_press(flipped)
        .interaction(mouse::Interaction::Pointer);
    ring(
        row![base(on).on_toggle(on_toggle), text]
            .spacing(look.space.m)
            .align_y(Alignment::Center),
        focused,
        look.radius.pill,
    )
}

/// A switch that cannot be changed (held by the system policy), shown disabled.
pub fn toggle_locked<'a, M: 'a>(on: bool) -> Element<'a, M> {
    base(on).into()
}
