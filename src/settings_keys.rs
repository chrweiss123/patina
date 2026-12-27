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
//! Backspace or Delete removes the shortcut, pure modifier presses are ignored, reserved or already used chords set an
//! error text and keep waiting for another key.

use crate::present_view::text;
use std::collections::BTreeMap;

use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::tr;
use crate::keymap::{Action, Chord, Keymap};
use crate::listwindow;
use crate::overlay;
use crate::theme::{self, dim, ButtonKind};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Background, Border, Color, Element, Length};

/// Page state: which action waits for a key press and the last error.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    /// The action whose chord is being captured.
    capturing: Option<Action>,
    /// Error of the last rejected chord, shown under the row of that action.
    error: Option<(Action, String)>,
    /// Where the list is scrolled to (only the rows near the visible part are built).
    view: listwindow::View,
}

/// Messages of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Msg {
    StartCapture(Action),
    CancelCapture,
    Reset(Action),
    ResetAll,
    /// The list was scrolled.
    Scrolled(listwindow::View),
}

/// True while a chord field waits for a key press.
pub fn capturing(state: &State) -> bool {
    state.capturing.is_some()
}

/// Handles a page message. `Some(map)` = the new override map to store in
/// `settings.keys` (the keymap must be rebuilt from it).
pub fn update(state: &mut State, msg: Msg, keymap: &Keymap) -> Option<BTreeMap<String, String>> {
    if let Msg::Scrolled(view) = msg {
        state.view = view;
        return None;
    }
    state.error = None;
    match msg {
        Msg::Scrolled(_) => None,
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
    if matches!(key, Key::Named(Named::Escape))
        && !modifiers.control()
        && !modifiers.alt()
        && !modifiers.shift()
    {
        state.capturing = None;
        state.error = None;
        return None;
    }
    // Backspace or Delete alone: no shortcut for this action.
    if matches!(key, Key::Named(Named::Backspace | Named::Delete))
        && !modifiers.control()
        && !modifiers.alt()
        && !modifiers.shift()
        && !modifiers.logo()
    {
        state.capturing = None;
        state.error = None;
        let mut next = keymap.clone();
        next.remove(action);
        return (next != *keymap).then(|| next.overrides());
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

/// The parts of a shortcut label, one per key cap ("Ctrl+Shift+T" → Ctrl, Shift, T).
pub fn key_parts(label: &str) -> Vec<&str> {
    label.split('+').filter(|part| !part.is_empty()).collect()
}

/// One key cap: a small rounded plate with the key name.
pub fn key_cap<'a, M: 'a>(label: &str, modified: bool) -> Element<'a, M> {
    container(
        text(label.to_owned())
            .size(dim::font_small())
            .font(fonts::UI_MEDIUM),
    )
    .padding([dim::scaled(2.0), dim::scaled(7.0)])
    .style(move |_| {
        let t = theme::tokens();
        container::Style {
            background: Some(Background::Color(if modified {
                t.verdigris_soft
            } else {
                t.fill_button
            })),
            text_color: Some(if modified {
                t.verdigris_text
            } else {
                t.text_icon
            }),
            border: Border {
                color: t.line,
                width: dim::border_width(),
                radius: dim::radius_small().into(),
            },
            ..container::Style::default()
        }
    })
    .into()
}

/// The id of the scrolled list (the keyboard focus scrolls it).
pub const LIST_ID: &str = "keys-list";

/// The page: a scrollable list of all actions and a "Reset all" button.
pub fn view<'a>(state: &'a State, keymap: &'a Keymap) -> Element<'a, Msg> {
    // Up and Down move between the chord fields.
    let group = focus::new_group();
    let error_row = state.error.as_ref().map(|(failed, _)| *failed);
    let pitch = move |i: usize| {
        let extra = if error_row == Some(Action::ALL[i]) {
            ROW_ERROR_HEIGHT
        } else {
            0.0
        };
        dim::scaled(ROW_HEIGHT + extra)
    };
    let list = listwindow::list(
        LIST_ID,
        Action::ALL.len(),
        state.view,
        Length::Fill,
        pitch,
        |i| {
            let row = action_row(group, state, keymap, Action::ALL[i]);
            if i == 0 {
                row
            } else {
                column![overlay::divider(), row].into()
            }
        },
        |i| {
            let action = Action::ALL[i];
            let (chord, reset) = row_stops(state, action, !keymap.is_default(action));
            let _ = focus::register_with_id(Spec::list_row(group, Some(chord)));
            if let Some(reset) = reset {
                let _ = focus::register_with_id(Spec::press(Some(reset)));
            }
        },
        Msg::Scrolled,
    );
    let any_override = keymap.has_overrides();
    let reset_all = focus::control(
        overlay::compact_action(
            tr("Reset all shortcuts"),
            ButtonKind::Secondary,
            any_override.then_some(Msg::ResetAll),
        ),
        Spec::press(any_override.then_some(Msg::ResetAll)),
        dim::radius_button(),
    );
    column![list, row![space::horizontal(), reset_all],]
        .spacing(dim::space_l())
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Height of a row of the list with its divider (design pixels), and what the error line adds.
const ROW_HEIGHT: f32 = 52.0;
const ROW_ERROR_HEIGHT: f32 = 20.0;

/// What the keyboard stops of an action's row send: the chord field, and "Reset shortcut"
/// if the shortcut is `modified` (not the default one). The same for a built row and one out
/// of view.
fn row_stops(state: &State, action: Action, modified: bool) -> (Msg, Option<Msg>) {
    let press = if state.capturing == Some(action) {
        Msg::CancelCapture
    } else {
        Msg::StartCapture(action)
    };
    (press, modified.then_some(Msg::Reset(action)))
}

fn action_row<'a>(
    group: u32,
    state: &'a State,
    keymap: &'a Keymap,
    action: Action,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let waiting = state.capturing == Some(action);
    let modified = !keymap.is_default(action);

    let caps: Element<'a, Msg> = if waiting {
        text(tr("Press the new shortcut (Backspace: none)…"))
            .size(dim::font_ui())
            .color(t.verdigris_text)
            .into()
    } else {
        // The label outlives the row's build, so the caps copy their parts.
        let label = keymap.shortcut_label(action);
        if label.is_empty() {
            text(tr("No shortcut"))
                .size(dim::font_ui())
                .color(t.text_weak)
                .into()
        } else {
            row(key_parts(&label)
                .into_iter()
                .map(|part| key_cap(part, modified)))
            .spacing(dim::space_xs())
            .into()
        }
    };
    let (press, reset) = row_stops(state, action, modified);
    let chord_field = button(caps)
        .on_press(press)
        .padding([dim::space_s(), dim::space_m()])
        .style(move |_theme, status| chord_field_style(status, waiting));
    let chord_field = focus::control(
        chord_field,
        Spec::list_row(group, Some(press)),
        dim::radius_button(),
    );

    let reset: Element<'a, Msg> = if let Some(reset) = reset {
        focus::control(
            overlay::compact_action(tr("Reset shortcut"), ButtonKind::Ghost, Some(reset)),
            Spec::press(Some(reset)),
            dim::radius_button(),
        )
    } else {
        space::horizontal().width(Length::Fixed(0.0)).into()
    };

    let main = row![
        text(action.label())
            .size(dim::font_ui())
            .color(if modified { t.verdigris_text } else { t.text })
            .width(Length::Fill),
        chord_field,
        reset,
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);

    let mut content = column![main].spacing(dim::space_xxs());
    if let Some((_, message)) = state.error.as_ref().filter(|(failed, _)| *failed == action) {
        content = content.push(overlay::hint_colored(message.clone(), t.live_text));
    }
    container(content)
        .padding([dim::space_s(), 0.0])
        .width(Length::Fill)
        .height(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

/// The button around the key caps: invisible at rest, a frame while waiting for the new keys.
fn chord_field_style(status: button::Status, waiting: bool) -> button::Style {
    let t = theme::tokens();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: if waiting {
            Some(Background::Color(t.verdigris_soft))
        } else {
            hovered.then_some(Background::Color(t.fill_subtle))
        },
        text_color: t.text,
        border: Border {
            color: if waiting {
                t.verdigris_border_soft
            } else {
                Color::TRANSPARENT
            },
            width: if waiting { dim::border_width() } else { 0.0 },
            radius: dim::radius_button().into(),
        },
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
        assert_eq!(
            update(&mut state, Msg::StartCapture(action), &Keymap::default()),
            None
        );
        state
    }

    #[test]
    fn backspace_or_delete_alone_removes_the_shortcut() {
        for named in [Named::Backspace, Named::Delete] {
            let keymap = Keymap::default();
            let mut state = capturing_state(Action::ContextMenu);
            let map = handle_key(&mut state, &keymap, &Key::Named(named), Modifiers::empty())
                .expect("override map");
            assert_eq!(map.get("context_menu").map(String::as_str), Some(""));
            assert!(!capturing(&state));
            // Removing it again changes nothing.
            let (removed, _) = Keymap::from_overrides(&map);
            let mut state = capturing_state(Action::ContextMenu);
            assert_eq!(
                handle_key(&mut state, &removed, &Key::Named(named), Modifiers::empty()),
                None
            );
            // The row offers "Reset shortcut" for a removed one.
            assert_eq!(
                row_stops(
                    &State::default(),
                    Action::ContextMenu,
                    !removed.is_default(Action::ContextMenu)
                )
                .1,
                Some(Msg::Reset(Action::ContextMenu))
            );
        }
        // With a modifier it is an ordinary chord (or an error), never a removal.
        let mut state = capturing_state(Action::Copy);
        let map = handle_key(
            &mut state,
            &Keymap::default(),
            &Key::Named(Named::Backspace),
            ctrl_alt(),
        );
        assert_ne!(
            map.as_ref()
                .and_then(|map| map.get("copy"))
                .map(String::as_str),
            Some("")
        );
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
        assert_eq!(
            handle_key(
                &mut state,
                &keymap,
                &Key::Named(Named::Escape),
                Modifiers::empty()
            ),
            None
        );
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
            assert_eq!(
                handle_key(&mut state, &keymap, &Key::Named(named), Modifiers::CTRL),
                None
            );
            assert!(capturing(&state));
            assert_eq!(state.error, None);
        }
    }

    #[test]
    fn conflict_keeps_waiting_and_names_the_other_action() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        // Ctrl+Shift+O belongs to "Split below".
        assert_eq!(
            handle_key(
                &mut state,
                &keymap,
                &key("o"),
                Modifiers::CTRL | Modifiers::SHIFT
            ),
            None
        );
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
        assert_eq!(
            handle_key(&mut state, &keymap, &key("x"), Modifiers::empty()),
            None
        );
        assert_eq!(
            state.error.as_ref().map(|(_, m)| m.as_str()),
            Some("Shortcuts need Ctrl or Alt.")
        );
        // Ctrl+letter is a terminal control code.
        assert_eq!(
            handle_key(&mut state, &keymap, &key("x"), Modifiers::CTRL),
            None
        );
        assert!(state
            .error
            .as_ref()
            .is_some_and(|(_, m)| m.contains("control code")));
        // Enter is a fixed key.
        assert_eq!(
            handle_key(
                &mut state,
                &keymap,
                &Key::Named(Named::Enter),
                Modifiers::CTRL
            ),
            None
        );
        assert!(state
            .error
            .as_ref()
            .is_some_and(|(_, m)| m.contains("reserved")));
        assert!(capturing(&state));
    }

    #[test]
    fn keys_are_ignored_when_not_capturing() {
        let mut state = State::default();
        assert_eq!(
            handle_key(&mut state, &Keymap::default(), &key("k"), ctrl_alt()),
            None
        );
        assert_eq!(state, State::default());
    }

    #[test]
    fn assigning_the_current_chord_changes_nothing() {
        let keymap = Keymap::default();
        let mut state = capturing_state(Action::Copy);
        assert_eq!(
            handle_key(
                &mut state,
                &keymap,
                &key("c"),
                Modifiers::CTRL | Modifiers::SHIFT
            ),
            None
        );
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
        assert_eq!(
            map.keys().map(String::as_str).collect::<Vec<_>>(),
            ["paste"]
        );
        // Resetting a default entry changes nothing.
        assert_eq!(
            update(&mut state, Msg::Reset(Action::Search), &keymap),
            None
        );
    }

    #[test]
    fn reset_all_returns_an_empty_map() {
        let mut state = State::default();
        assert_eq!(
            update(&mut state, Msg::ResetAll, &customized()),
            Some(BTreeMap::new())
        );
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
    fn labels_split_into_key_caps() {
        assert_eq!(key_parts("Ctrl+Shift+T"), ["Ctrl", "Shift", "T"]);
        assert_eq!(key_parts("Ctrl+Plus"), ["Ctrl", "Plus"]);
        assert_eq!(key_parts("F11"), ["F11"]);
        assert!(key_parts("").is_empty());
        // Every default shortcut has at least one cap, in both languages.
        for lang in [Lang::En, Lang::De] {
            set_language(lang);
            for action in Action::ALL {
                assert!(
                    !key_parts(&Keymap::default().shortcut_label(action)).is_empty(),
                    "{action:?}"
                );
            }
        }
        set_language(Lang::En);
    }

    #[test]
    fn view_builds_for_both_palettes_and_states() {
        use crate::colors;
        let keymap = customized();
        let mut waiting = capturing_state(Action::Copy);
        handle_key(&mut waiting, &keymap, &key("x"), Modifiers::empty());
        for scheme in crate::schemes::BUILT_IN {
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
