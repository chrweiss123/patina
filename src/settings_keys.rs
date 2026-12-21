// SPDX-License-Identifier: GPL-3.0-or-later
//! "Keyboard shortcuts" page of the settings dialog.
//!
//! Self-contained: the page owns only the capture state ([`State`]); the
//! keymap itself stays with the application. Every change that must be
//! stored is returned as the new override map (`settings.keys`).
//!
//! Capture flow: a click on a chord field sends [`Msg::StartCapture`]. While
//! [`capturing`] is true the application forwards every key press to
//! [`handle_key`] (and must not run its normal shortcuts). Escape cancels,
//! pure modifier presses are ignored, reserved or already used chords set an
//! error text and keep waiting for another key.
#![allow(dead_code)] // until the settings dialog plugs the page in

use std::collections::BTreeMap;

use crate::colors::{self, to_iced};
use crate::i18n::tr;
use crate::keymap::{Action, Chord, Keymap};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Background, Border, Color, Element, Length};

const TEXT_SIZE: f32 = 14.0;
const CHORD_WIDTH: f32 = 190.0;
const RESET_WIDTH: f32 = 92.0;

/// Page state: which action waits for a key press and the last error.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The action whose chord is being captured.
    capturing: Option<Action>,
    /// Error of the last rejected chord, shown under the row of that action.
    error: Option<(Action, String)>,
}

/// Messages of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    StartCapture(Action),
    CancelCapture,
    Reset(Action),
    ResetAll,
}

/// True while a chord field waits for a key press.
pub fn capturing(state: &State) -> bool {
    state.capturing.is_some()
}

/// Handles a page message. `Some(map)` = the new override map to store in
/// `settings.keys` (the keymap must be rebuilt from it).
pub fn update(state: &mut State, msg: Msg, keymap: &Keymap) -> Option<BTreeMap<String, String>> {
    state.error = None;
    match msg {
        Msg::StartCapture(action) => {
            state.capturing = Some(action);
            None
        }
        Msg::CancelCapture => {
            state.capturing = None;
            None
        }
        Msg::Reset(action) => {
            state.capturing = None;
            let mut next = keymap.clone();
            next.reset(action);
            (next != *keymap).then(|| next.overrides())
        }
        Msg::ResetAll => {
            state.capturing = None;
            let mut next = keymap.clone();
            next.reset_all();
            (next != *keymap).then(|| next.overrides())
        }
    }
}

/// Handles a key press while capturing; does nothing otherwise.
/// `Some(map)` = the new override map (the capture ended with a valid chord).
pub fn handle_key(
    state: &mut State,
    keymap: &Keymap,
    key: &Key,
    modifiers: Modifiers,
) -> Option<BTreeMap<String, String>> {
    let action = state.capturing?;
    if matches!(key, Key::Named(Named::Escape)) && !modifiers.control() && !modifiers.alt() && !modifiers.shift() {
        state.capturing = None;
        state.error = None;
        return None;
    }
    // Pure modifier keys (and keys that cannot be part of a chord): keep waiting.
    let chord = Chord::from_event(key, modifiers)?;
    let mut next = keymap.clone();
    match next.set(action, chord) {
        Err(conflict) => {
            state.error = Some((action, conflict.message()));
            None
        }
        Ok(()) => {
            state.capturing = None;
            state.error = None;
            (next != *keymap).then(|| next.overrides())
        }
    }
}

fn text_color() -> Color {
    to_iced(colors::palette().foreground)
}
fn muted_color() -> Color {
    to_iced(colors::palette().text_muted)
}
fn disabled_color() -> Color {
    to_iced(colors::palette().text_disabled)
}
fn accent_color() -> Color {
    to_iced(colors::palette().accent)
}
fn with_alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

/// The page: a scrollable list of all actions and a "Reset all" button.
pub fn view<'a>(state: &'a State, keymap: &'a Keymap) -> Element<'a, Msg> {
    let rows = column(Keymap::all_actions().iter().map(|action| action_row(state, keymap, *action)))
        .spacing(2)
        .width(Length::Fill);
    let any_override = !keymap.overrides().is_empty();
    let reset_all = button(text(tr("Reset all shortcuts")).size(TEXT_SIZE))
        .on_press_maybe(any_override.then_some(Msg::ResetAll))
        .padding([6, 12])
        .style(|_theme, status| flat_button_style(status, false));
    column![
        scrollable(container(rows).padding([0, 12]).width(Length::Fill)).height(Length::Fill),
        row![space::horizontal(), reset_all].padding([8, 12]),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn action_row<'a>(state: &'a State, keymap: &'a Keymap, action: Action) -> Element<'a, Msg> {
    let waiting = state.capturing == Some(action);
    let modified = !keymap.is_default(action);

    let field_label = if waiting {
        tr("Press the new shortcut…").to_owned()
    } else {
        keymap.shortcut_label(action)
    };
    let chord_field = button(text(field_label).size(TEXT_SIZE).align_x(Alignment::Center).width(Length::Fill))
        .on_press(if waiting { Msg::CancelCapture } else { Msg::StartCapture(action) })
        .width(Length::Fixed(CHORD_WIDTH))
        .padding([5, 10])
        .style(move |_theme, status| chord_field_style(status, waiting, modified));

    let reset: Element<'a, Msg> = if modified {
        button(text(tr("Reset shortcut")).size(TEXT_SIZE - 1.0).align_x(Alignment::Center).width(Length::Fill))
            .on_press(Msg::Reset(action))
            .width(Length::Fixed(RESET_WIDTH))
            .padding([5, 6])
            .style(|_theme, status| flat_button_style(status, true))
            .into()
    } else {
        space::horizontal().width(Length::Fixed(RESET_WIDTH)).into()
    };

    let label_color = if modified { accent_color() } else { text_color() };
    let main = row![
        text(action.label()).size(TEXT_SIZE).color(label_color).width(Length::Fill),
        chord_field,
        reset,
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut content = column![main].spacing(2);
    if let Some((_, message)) = state.error.as_ref().filter(|(failed, _)| *failed == action) {
        content = content.push(text(message.as_str()).size(TEXT_SIZE - 1.0).color(to_iced(colors::palette().danger)));
    }

    container(content)
        .padding([4, 8])
        .width(Length::Fill)
        .style(move |_theme| container::Style {
            background: modified.then(|| Background::Color(with_alpha(accent_color(), 0.12))),
            border: Border { radius: 4.0.into(), ..Border::default() },
            ..container::Style::default()
        })
        .into()
}

fn chord_field_style(status: button::Status, waiting: bool, modified: bool) -> button::Style {
    let palette = colors::palette();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = if waiting {
        to_iced(palette.background)
    } else if hovered {
        to_iced(palette.surface_hover)
    } else {
        to_iced(palette.surface)
    };
    let border_color = if waiting || modified { accent_color() } else { to_iced(palette.border_inactive) };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: if waiting { muted_color() } else { text_color() },
        border: Border { color: border_color, width: if waiting { 2.0 } else { 1.0 }, radius: 4.0.into() },
        ..button::Style::default()
    }
}

fn flat_button_style(status: button::Status, small: bool) -> button::Style {
    let palette = colors::palette();
    let (background, text_color) = match status {
        button::Status::Active => (Color::TRANSPARENT, if small { muted_color() } else { self::text_color() }),
        button::Status::Hovered | button::Status::Pressed => (to_iced(palette.surface_hover), self::text_color()),
        button::Status::Disabled => (Color::TRANSPARENT, disabled_color()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border { color: to_iced(palette.border_inactive), width: if small { 0.0 } else { 1.0 }, radius: 4.0.into() },
        ..button::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};

    fn chord(text: &str) -> Chord {
        Chord::parse(text).expect("valid chord")
    }
    fn key(text: &str) -> Key {
        Key::Character(text.into())
    }
    fn ctrl_alt() -> Modifiers {
        Modifiers::CTRL | Modifiers::ALT
    }
    fn capturing_state(action: Action) -> State {
        let mut state = State::default();
        assert_eq!(update(&mut state, Msg::StartCapture(action), &Keymap::default()), None);
        state
    }

    #[test]
    fn capture_flow_returns_the_new_override_map() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        assert!(capturing(&state));
        let map = handle_key(&mut state, &keymap, &key("k"), ctrl_alt()).expect("override map");
        assert_eq!(map.get("copy").map(String::as_str), Some("ctrl+alt+k"));
        assert_eq!(map.len(), 1);
        assert!(!capturing(&state));
        assert_eq!(state.error, None);
    }

    #[test]
    fn escape_cancels_the_capture() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        assert_eq!(handle_key(&mut state, &keymap, &Key::Named(Named::Escape), Modifiers::empty()), None);
        assert!(!capturing(&state));
        // The explicit cancel message does the same.
        let mut state = capturing_state(Action::Copy);
        update(&mut state, Msg::CancelCapture, &keymap);
        assert!(!capturing(&state));
    }

    #[test]
    fn modifier_only_presses_are_ignored() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        for named in [Named::Control, Named::Shift, Named::Alt, Named::Super] {
            assert_eq!(handle_key(&mut state, &keymap, &Key::Named(named), Modifiers::CTRL), None);
            assert!(capturing(&state));
            assert_eq!(state.error, None);
        }
    }

    #[test]
    fn conflict_keeps_waiting_and_names_the_other_action() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        // Ctrl+Shift+O belongs to "Split below".
        assert_eq!(handle_key(&mut state, &keymap, &key("o"), Modifiers::CTRL | Modifiers::SHIFT), None);
        assert!(capturing(&state));
        let (failed, message) = state.error.clone().expect("error text");
        assert_eq!(failed, Action::Copy);
        assert!(message.contains("Split below"), "{message}");
        // A valid chord afterwards ends the capture and clears the error.
        assert!(handle_key(&mut state, &keymap, &key("k"), ctrl_alt()).is_some());
        assert!(!capturing(&state));
        assert_eq!(state.error, None);
    }

    #[test]
    fn reserved_chords_set_an_error_and_keep_waiting() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        // No modifier.
        assert_eq!(handle_key(&mut state, &keymap, &key("x"), Modifiers::empty()), None);
        assert_eq!(state.error.as_ref().map(|(_, m)| m.as_str()), Some("Shortcuts need Ctrl or Alt."));
        // Ctrl+letter is a terminal control code.
        assert_eq!(handle_key(&mut state, &keymap, &key("x"), Modifiers::CTRL), None);
        assert!(state.error.as_ref().is_some_and(|(_, m)| m.contains("control code")));
        // Enter is a fixed key.
        assert_eq!(handle_key(&mut state, &keymap, &Key::Named(Named::Enter), Modifiers::CTRL), None);
        assert!(state.error.as_ref().is_some_and(|(_, m)| m.contains("reserved")));
        assert!(capturing(&state));
    }

    #[test]
    fn keys_are_ignored_when_not_capturing() {
        let mut state = State::default();
        assert_eq!(handle_key(&mut state, &Keymap::default(), &key("k"), ctrl_alt()), None);
        assert_eq!(state, State::default());
    }

    #[test]
    fn assigning_the_current_chord_changes_nothing() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        assert_eq!(handle_key(&mut state, &keymap, &key("c"), Modifiers::CTRL | Modifiers::SHIFT), None);
        assert!(!capturing(&state));
    }

    fn customized() -> Keymap {
        let mut keymap = Keymap::default();
        keymap.set(Action::Copy, chord("ctrl+alt+k")).unwrap();
        keymap.set(Action::Paste, chord("ctrl+alt+p")).unwrap();
        keymap
    }

    #[test]
    fn reset_one_returns_the_remaining_overrides() {
        let keymap = customized();
        let mut state = State::default();
        let map = update(&mut state, Msg::Reset(Action::Copy), &keymap).expect("override map");
        assert_eq!(map.keys().map(String::as_str).collect::<Vec<_>>(), ["paste"]);
        // Resetting a default entry changes nothing.
        assert_eq!(update(&mut state, Msg::Reset(Action::Search), &keymap), None);
    }

    #[test]
    fn reset_all_returns_an_empty_map() {
        let mut state = State::default();
        assert_eq!(update(&mut state, Msg::ResetAll, &customized()), Some(BTreeMap::new()));
        assert_eq!(update(&mut state, Msg::ResetAll, &Keymap::default()), None);
    }

    #[test]
    fn reset_ends_a_running_capture() {
        let keymap = customized();
        let mut state = capturing_state(Action::Paste);
        update(&mut state, Msg::Reset(Action::Copy), &keymap);
        assert!(!capturing(&state));
    }

    #[test]
    fn view_builds_for_both_palettes_and_states() {
        let keymap = customized();
        let mut waiting = capturing_state(Action::Copy);
        handle_key(&mut waiting, &keymap, &key("x"), Modifiers::empty());
        for scheme in [colors::Scheme::PatinaDark, colors::Scheme::PatinaLight] {
            colors::set_scheme(scheme);
            for lang in [Lang::En, Lang::De] {
                set_language(lang);
                let _ = view(&State::default(), &Keymap::default());
                let _ = view(&State::default(), &keymap);
                let _ = view(&waiting, &keymap);
            }
        }
        set_language(Lang::En);
        colors::set_scheme(colors::Scheme::PatinaDark);
    }
}
