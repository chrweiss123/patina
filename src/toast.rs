// SPDX-License-Identifier: GPL-3.0-or-later
//! A short hint that goes away by itself ("3 characters replaced while pasting"): a small
//! pill at the bottom of the window for a few seconds. One at a time; a new one replaces it.
//! A click on it dismisses it; it never takes the keyboard focus. A hint may point at a pane
//! (the notice that a long command ended, see `done_notice.rs`): it stays longer and a click
//! on it shows that pane instead.
//!
//! The text is always Patina's own (translated), never text from a program; a notice of a
//! plugin shows the plugin's text with its title.

use crate::present_view::text;
use std::time::{Duration, Instant};

use iced::mouse::Interaction;
use iced::widget::{container, mouse_area, row};
use iced::{Alignment, Element, Length};

use crate::anim;
use crate::i18n::tr;
use crate::overlay::{self, CardKind};
use crate::session::PaneId;
use crate::theme::{self, dim};

/// How long a hint is shown.
pub const SHOW_FOR: Duration = Duration::from_millis(2500);

/// How long a hint that points at a pane is shown.
pub const SHOW_ACTION_FOR: Duration = Duration::from_secs(8);

/// How often the app looks whether the hint is over (only while one is shown).
pub const TICK: Duration = Duration::from_millis(250);

/// Longest hint in characters (more is cut with an ellipsis).
const MAX_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub until: Instant,
    /// The pane a click shows (`None`: a click dismisses the hint).
    pub action: Option<PaneId>,
    /// A notice of a plugin: it waits when a notice of Patina is shown, and gives way to one.
    pub from_plugin: bool,
}

impl Toast {
    /// A hint that points at `pane`, shown from `now` on for `SHOW_ACTION_FOR`.
    pub fn with_action(text: String, now: Instant, pane: PaneId) -> Self {
        Self {
            until: now + SHOW_ACTION_FOR,
            action: Some(pane),
            ..Self::new(text, now)
        }
    }

    /// A hint shown from `now` on.
    pub fn new(text: String, now: Instant) -> Self {
        let text = crate::cleantext::ellipsize(&text, MAX_CHARS).0;
        Self {
            text,
            until: now + SHOW_FOR,
            action: None,
            from_plugin: false,
        }
    }

    /// A notice of a plugin, shown from `now` on.
    pub fn from_plugin(text: String, now: Instant) -> Self {
        Self {
            from_plugin: true,
            ..Self::new(text, now)
        }
    }

    /// Whether it is still shown at `now`.
    pub fn shown_at(&self, now: Instant) -> bool {
        now < self.until
    }
}

/// The pill at the bottom centre of the window; a click on it sends `jump` when the hint
/// points at a pane (it then ends in "Show pane"), else `dismiss`. `appear` is how far it has
/// come in (0..1, 1 when animations are off): it fades in and rises a few pixels.
pub fn view<'a, M: Clone + 'a>(
    toast: &'a Toast,
    dismiss: M,
    jump: Option<M>,
    appear: f32,
) -> Element<'a, M> {
    let t = theme::tokens();
    let message = text(toast.text.as_str())
        .size(dim::font_ui())
        .color(anim::scale_alpha(t.text_secondary, appear));
    let content: Element<'a, M> = if jump.is_some() {
        row![
            message,
            text(tr("Show pane"))
                .size(dim::font_ui())
                .color(anim::scale_alpha(t.verdigris_text, appear))
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into()
    } else {
        message.into()
    };
    let pill =
        overlay::card(content, CardKind::Panel, appear).padding([dim::space_s(), dim::space_l()]);
    let area = match jump {
        Some(jump) => mouse_area(pill)
            .on_press(jump)
            .interaction(Interaction::Pointer),
        None => mouse_area(pill).on_press(dismiss),
    };
    container(area)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::alignment::Horizontal::Center)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(iced::Padding {
            bottom: dim::scaled(28.0) - anim::slide_offset(appear),
            ..iced::Padding::from(dim::scaled(28.0))
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_is_shown_for_a_while_then_gone() {
        let now = Instant::now();
        let toast = Toast::new("hello".into(), now);
        assert!(toast.shown_at(now));
        assert!(toast.shown_at(now + SHOW_FOR - Duration::from_millis(1)));
        assert!(!toast.shown_at(now + SHOW_FOR));
    }

    #[test]
    fn long_hints_are_cut() {
        let toast = Toast::new("x".repeat(500), Instant::now());
        assert_eq!(toast.text.chars().count(), MAX_CHARS);
        assert!(toast.text.ends_with('…'));
    }

    #[test]
    fn the_pill_builds() {
        let toast = Toast::new("3 characters replaced while pasting".into(), Instant::now());
        // Half way in, fully in, and (a bad value) out of range: all draw.
        for appear in [0.0, 0.5, 1.0, 7.0] {
            let _: Element<'_, u8> = view(&toast, 0, None, appear);
        }
        let toast = Toast::with_action("Command finished".into(), Instant::now(), 7);
        let _: Element<'_, u8> = view(&toast, 0, Some(1), 0.3);
    }

    #[test]
    fn a_hint_with_a_pane_stays_longer() {
        let now = Instant::now();
        let toast = Toast::with_action("x".repeat(500), now, 7);
        assert_eq!(toast.action, Some(7));
        assert!(toast.shown_at(now + SHOW_FOR));
        assert!(toast.shown_at(now + SHOW_ACTION_FOR - Duration::from_millis(1)));
        assert!(!toast.shown_at(now + SHOW_ACTION_FOR));
        assert_eq!(toast.text.chars().count(), MAX_CHARS, "cut like any hint");
        assert_eq!(Toast::new("y".into(), now).action, None);
    }
}
