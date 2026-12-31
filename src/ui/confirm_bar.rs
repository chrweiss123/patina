// SPDX-License-Identifier: GPL-3.0-or-later
//! The confirm bar of a page whose changes only count after "Apply": "2 changes · summary ·
//! Discard · Apply". "Apply" pulses gently (a ring that breathes); with reduced motion it
//! has a calm, steady accent border instead.
//!
//! The pulse phase is a parameter (0..1, `tokens().motion.pulse(elapsed)`): the page keeps the
//! time the bar appeared and ticks (`anim::TICK_INTERVAL`) only while the bar is shown and
//! motion is not reduced.

use iced::widget::{column, container, row, space};
use iced::{Alignment, Border, Element, Length, Padding};

use super::button::{button_of, Kind};
use super::style::{boxed, label};
use super::tokens::{mix, tokens};
use crate::fonts;
use crate::i18n::tr;

pub struct ConfirmBar<'a, M> {
    count: usize,
    summary: Option<String>,
    on_discard: M,
    on_apply: M,
    phase: f32,
    wrap: Option<Wrap<'a, M>>,
}

/// Wraps a button of the bar (`true`: Apply), e.g. in the keyboard focus.
type Wrap<'a, M> = Box<dyn Fn(Element<'a, M>, bool) -> Element<'a, M> + 'a>;

impl<'a, M: Clone + 'a> ConfirmBar<'a, M> {
    pub fn new(count: usize, on_discard: M, on_apply: M) -> Self {
        Self {
            count,
            summary: None,
            on_discard,
            on_apply,
            phase: 0.0,
            wrap: None,
        }
    }

    /// What changed, in one line ("Script level → Confirm · remove team.kdbx").
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// Passes each button (`true` for Apply) through `f` before it is placed: a page puts them
    /// into its keyboard focus there.
    pub fn wrap(mut self, f: impl Fn(Element<'a, M>, bool) -> Element<'a, M> + 'a) -> Self {
        self.wrap = Some(Box::new(f));
        self
    }

    /// The pulse phase, 0..1 (see the module notes).
    pub fn pulse(mut self, phase: f32) -> Self {
        self.phase = phase.clamp(0.0, 1.0);
        self
    }
}

/// "1 change" / "N changes".
pub fn count_text(count: usize) -> String {
    if count == 1 {
        tr("1 change").to_owned()
    } else {
        tr("{count} changes").replace("{count}", &count.to_string())
    }
}

impl<'a, M: Clone + 'a> From<ConfirmBar<'a, M>> for Element<'a, M> {
    fn from(b: ConfirmBar<'a, M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let mut text =
            row![label(count_text(b.count), look.font.body, c.text).font(fonts::UI_SEMIBOLD)]
                .spacing(look.space.m)
                .align_y(Alignment::Center);
        if let Some(summary) = b.summary {
            text = text.push(label(summary, look.font.body, c.muted));
        }
        // The ring around "Apply": a steady accent border when motion is reduced, else one
        // that fades between a faint and a strong accent.
        let strength = if look.motion.reduce {
            1.0
        } else {
            0.25 + 0.75 * b.phase
        };
        let ring = mix(c.card, c.accent.base, strength);
        let place = |button: Element<'a, M>, apply: bool| match &b.wrap {
            Some(wrap) => wrap(button, apply),
            None => button,
        };
        let apply_button = place(
            button_of(tr("Apply"), Kind::Primary)
                .on_press(b.on_apply.clone())
                .into(),
            true,
        );
        let discard_button = place(
            button_of(tr("Discard"), Kind::Secondary)
                .on_press(b.on_discard.clone())
                .into(),
            false,
        );
        let apply = container(apply_button)
            .padding(look.space.xxs + 1.0)
            .style(move |_| iced::widget::container::Style {
                border: Border {
                    color: ring,
                    width: 2.0,
                    radius: (look.radius.l + 3.0).into(),
                },
                ..Default::default()
            });
        let bar = row![text.width(Length::Fill), discard_button, apply,]
            .spacing(look.space.m)
            .align_y(Alignment::Center);
        column![
            container(space::horizontal())
                .width(Length::Fill)
                .height(1)
                .style(boxed(c.border_strong, c.border_strong, 0.0, 0.0)),
            container(bar)
                .padding(Padding::from([look.space.m, look.space.xl]))
                .width(Length::Fill)
                .style(boxed(c.card, c.card, 0.0, 0.0)),
        ]
        .into()
    }
}
