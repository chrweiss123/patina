// SPDX-License-Identifier: GPL-3.0-or-later
//! The secret card ("Secret details…" in the palette): one secret of the unlocked vault in a
//! small card over the window: its name, user, where it is used, the level for scripts and its
//! value as dots. "Show" reveals the value for a few seconds (never while presentation mode is
//! on), "Copy" puts it on the clipboard once (never into the clipboard history), Escape or a
//! click beside the card closes it. When the vault locks the card closes.
//!
//! The keys: Tab moves through the buttons, Enter and Space press the focused one, Escape
//! closes. Nothing here reaches a shell. Every text goes through presentation mode's masking.

use std::time::Instant;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, row};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::{fill, tr};
use crate::modules::secrets::settings::{approval_label, Typed, REVEAL};
use crate::modules::secrets::vault::{Approval, Entry, SecretValue};
use crate::overlay::{self, CardKind, Place};
use crate::present_view::text;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{cleantext, fonts};

/// Most characters of the note shown.
const NOTE_CHARS: usize = 200;
/// What stands for the hidden value.
const DOTS: &str = "••••••••••••";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Show the value for a moment, or hide it again.
    Reveal,
    Copy,
    Close,
}

/// The open card: what it shows of the entry (its value only while revealed).
#[derive(Debug)]
pub struct State {
    pub name: String,
    pub user: Option<String>,
    pub used_in: Vec<String>,
    pub approval: Approval,
    pub note: String,
    /// The value while it is shown, and until when.
    pub revealed: Option<(Typed, Instant)>,
    pub focus: focus::Ring,
}

impl State {
    pub fn new(name: &str, entry: &Entry) -> State {
        State {
            name: name.to_owned(),
            user: entry.user().map(str::to_owned),
            used_in: entry.used_in().to_vec(),
            approval: entry.approval(),
            note: cleantext::one_line_max(entry.note(), NOTE_CHARS),
            revealed: None,
            focus: focus::Ring::default(),
        }
    }

    /// Shows `value` until a few seconds from `now`.
    pub fn reveal(&mut self, value: &SecretValue, now: Instant) {
        let shown = Typed::new(value.as_str().unwrap_or("…").to_owned());
        self.revealed = Some((shown, now + REVEAL));
    }

    /// Hides a value whose time is up; whether one is still shown.
    pub fn expire(&mut self, now: Instant) -> bool {
        if self
            .revealed
            .as_ref()
            .is_some_and(|(_, until)| now >= *until)
        {
            self.revealed = None;
        }
        self.revealed.is_some()
    }

    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Close), Task::none());
        }
        let slots = focus::slots(Scope::SecretCard);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::SecretCard, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

fn button<'a>(label: &str, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button_large(),
    )
}

fn line<'a>(label: &str, value: String) -> Element<'a, Msg> {
    row![
        text(label.to_owned())
            .size(dim::font_small())
            .color(theme::tokens().text_weak)
            .width(Length::Fixed(dim::scaled(110.0))),
        text(value).size(dim::font_ui()),
    ]
    .spacing(dim::space_m())
    .into()
}

fn panel(state: &State, anim: f32) -> Element<'_, Msg> {
    let presenting = crate::present_view::active();
    let content = focus::scoped(Scope::SecretCard, state.focus.shown(), || {
        let head = row![
            overlay::pill(tr("Secret details"), PillKind::Verdigris),
            text(state.name.clone()).size(dim::font_title()),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let mut body = column![head].spacing(dim::space_s());
        if let Some(user) = &state.user {
            body = body.push(line(tr("User"), user.clone()));
        }
        if !state.used_in.is_empty() {
            body = body.push(line(tr("Where used"), state.used_in.join(", ")));
        }
        body = body.push(line(
            tr("Scripts"),
            approval_label(state.approval).to_owned(),
        ));
        if !state.note.is_empty() {
            body = body.push(line(tr("Note"), state.note.clone()));
        }
        let shown = state
            .revealed
            .as_ref()
            .filter(|_| !presenting)
            .map_or(DOTS, |(value, _)| value.as_str());
        body = body.push(
            overlay::inset(
                text(shown.to_owned())
                    .size(dim::font_ui())
                    .font(fonts::TERMINAL_FONT),
            )
            .padding(dim::space_s())
            .width(Length::Fill),
        );
        if presenting {
            body = body.push(overlay::hint(
                tr("Presentation mode is on: values stay hidden.").to_owned(),
            ));
        }
        let reveal_label = if state.revealed.is_some() {
            tr("Hide")
        } else {
            tr("Show")
        };
        let buttons = row![
            overlay::key_hint("Esc", tr("close")),
            iced::widget::space::horizontal(),
            button(
                reveal_label,
                ButtonKind::Secondary,
                (!presenting).then_some(Msg::Reveal)
            ),
            button(tr("Copy"), ButtonKind::Secondary, Some(Msg::Copy)),
            button(tr("Close"), ButtonKind::Primary, Some(Msg::Close)),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        column![body, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(dim::scaled(460.0)))
        .into()
}

/// The modal card over the window.
pub fn view(state: &State, anim: f32) -> Element<'_, Msg> {
    overlay::modal(
        panel(state, anim),
        Place::Top(120.0),
        Some(Msg::Close),
        anim,
    )
}

/// The "where used" line of the card, for tests and the palette's hint.
pub fn used_text(used_in: &[String]) -> Option<String> {
    (!used_in.is_empty()).then(|| fill(tr("used in {places}"), &[("places", &used_in.join(", "))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_state() -> State {
        State {
            name: "db".into(),
            user: Some("admin".into()),
            used_in: vec!["admin@db.example.com".into()],
            approval: Approval::Confirm,
            note: "rotate yearly".into(),
            revealed: None,
            focus: focus::Ring::default(),
        }
    }

    #[test]
    fn the_value_shows_for_a_moment_and_escape_closes() {
        let mut state = entry_state();
        crate::present_view::start_recording();
        let _ = view(&state, 1.0);
        let shown = crate::present_view::take_shown();
        assert!(shown.iter().any(|text| text == DOTS));
        assert!(shown.iter().any(|text| text == "admin@db.example.com"));
        let now = Instant::now();
        state.reveal(&SecretValue::new(b"Pomelo-12"), now);
        crate::present_view::start_recording();
        let _ = view(&state, 1.0);
        assert!(crate::present_view::take_shown()
            .iter()
            .any(|text| text == "Pomelo-12"));
        assert!(state.expire(now));
        assert!(!state.expire(now + REVEAL));
        assert!(state.revealed.is_none());
        let (msg, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert_eq!(msg, Some(Msg::Close));
        assert_eq!(
            used_text(&state.used_in).as_deref(),
            Some("used in admin@db.example.com")
        );
    }

    #[test]
    fn the_card_is_translated() {
        crate::i18n::tests::assert_translated(include_str!("card.rs"));
    }
}
