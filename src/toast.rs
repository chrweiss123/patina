// SPDX-License-Identifier: GPL-3.0-or-later
//! A short hint that goes away by itself ("3 characters replaced while pasting"): a small
//! pill at the bottom of the window for a few seconds. One at a time; a new one replaces it.
//! A click on it dismisses it; it never takes the keyboard focus.
//!
//! The text is always Patina's own (translated), never text from a program.

use std::time::{Duration, Instant};

use iced::widget::{container, mouse_area, text};
use iced::{Element, Length};

use crate::overlay::{self, CardKind};
use crate::theme::{self, dim};

/// How long a hint is shown.
pub const SHOW_FOR: Duration = Duration::from_millis(2500);

/// How often the app looks whether the hint is over (only while one is shown).
pub const TICK: Duration = Duration::from_millis(250);

/// Longest hint in characters (more is cut with an ellipsis).
const MAX_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub until: Instant,
}

impl Toast {
    /// A hint shown from `now` on.
    pub fn new(text: String, now: Instant) -> Self {
        let text = if text.chars().count() > MAX_CHARS {
            let mut cut: String = text.chars().take(MAX_CHARS - 1).collect();
            cut.push('…');
            cut
        } else {
            text
        };
        Self {
            text,
            until: now + SHOW_FOR,
        }
    }

    /// Whether it is still shown at `now`.
    pub fn shown_at(&self, now: Instant) -> bool {
        now < self.until
    }
}

/// The pill at the bottom centre of the window; a click on it sends `dismiss`.
pub fn view<'a, M: Clone + 'a>(toast: &'a Toast, dismiss: M) -> Element<'a, M> {
    let pill = overlay::card(
        text(toast.text.as_str())
            .size(dim::font_ui())
            .color(theme::tokens().text_secondary),
        CardKind::Panel,
        1.0,
    )
    .padding([dim::space_s(), dim::space_l()]);
    container(mouse_area(pill).on_press(dismiss))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::alignment::Horizontal::Center)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(dim::scaled(28.0))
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
        let _: Element<'_, ()> = view(&toast, ());
    }
}
