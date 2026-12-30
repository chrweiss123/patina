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
use crate::keymap::{bind_error_message, chord_from_event, Keymap};
use crate::listwindow;
use crate::overlay;
use crate::theme::{self, dim, ButtonKind};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Background, Border, Color, Element, Length};

/// Page state: which command waits for a key press and what the last change said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    /// The command whose chord is being captured.
    capturing: Option<String>,
    /// What the last key press said about a command, shown under its row: a rejected chord (the
    /// capture goes on) or a chord taken from other commands (the capture ended; `warning`).
    note: Option<Note>,
    /// Where the list is scrolled to (only the rows near the visible part are built).
    view: listwindow::View,
}

#[derive(Debug, Clone, PartialEq)]
struct Note {
    command: String,
    message: String,
    /// The chord was taken although other commands have it (the user's wins).
    warning: bool,
}

/// Messages of the page. A command is the index of its row (`Keymap::ids`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Msg {
    StartCapture(u16),
    CancelCapture,
    Reset(u16),
    ResetAll,
    /// The list was scrolled.
    Scrolled(listwindow::View),
}

/// The row of a command in the list.
#[cfg(test)]
pub fn row_of(keymap: &Keymap, id: &str) -> Option<u16> {
    keymap
        .ids()
        .iter()
        .position(|command| command.as_str() == id)
        .and_then(|index| u16::try_from(index).ok())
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
    state.note = None;
    let id_of = |index: u16| {
        keymap
            .ids()
            .get(usize::from(index))
            .map(|id| id.to_string())
    };
    match msg {
        Msg::Scrolled(_) => None,
        Msg::StartCapture(index) => {
            state.capturing = id_of(index);
            None
        }
        Msg::CancelCapture => {
            state.capturing = None;
            None
        }
        Msg::Reset(index) => {
            state.capturing = None;
            let mut next = keymap.clone();
            next.reset_id(&id_of(index)?);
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
    let id = state.capturing.clone()?;
    let plain = !modifiers.control() && !modifiers.alt() && !modifiers.shift();
    if matches!(key, Key::Named(Named::Escape)) && plain {
        state.capturing = None;
        state.note = None;
        return None;
    }
    // Backspace or Delete alone: no shortcut for this command.
    if matches!(key, Key::Named(Named::Backspace | Named::Delete)) && plain && !modifiers.logo() {
        state.capturing = None;
        state.note = None;
        let mut next = keymap.clone();
        next.remove_id(&id);
        return (next != *keymap).then(|| next.overrides());
    }
    // Pure modifier keys (and keys that cannot be part of a chord): keep waiting.
    let chord = chord_from_event(key, modifiers)?;
    let mut next = keymap.clone();
    match next.set_id(&id, chord) {
        Err(error) => {
            state.note = Some(Note {
                command: id,
                message: bind_error_message(&error),
                warning: false,
            });
            None
        }
        Ok(others) => {
            state.capturing = None;
            // A chord another command has is taken all the same: the user's wins, and the page
            // says whose it was.
            state.note = (!others.is_empty()).then(|| Note {
                command: id,
                message: shared_with(keymap, &others, true),
                warning: true,
            });
            (next != *keymap).then(|| next.overrides())
        }
    }
}

/// "Also used by A, B; yours wins." / "Same shortcut as A, B."
fn shared_with(keymap: &Keymap, others: &[patina_ids::CommandId], taken: bool) -> String {
    let names: Vec<String> = others
        .iter()
        .take(4)
        .map(|other| keymap.title_of(other.as_str()))
        .collect();
    let mut list = names.join(", ");
    if others.len() > 4 {
        list.push_str(", …");
    }
    crate::i18n::fill(
        if taken {
            tr("Also used by {others}; your shortcut wins.")
        } else {
            tr("Same shortcut as {others}.")
        },
        &[("others", &list)],
    )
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
    .padding([dim::space_xxs(), dim::scaled(7.0)])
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

/// The page: a scrollable list of all commands and a "Reset all" button.
pub fn view<'a>(state: &'a State, keymap: &'a Keymap) -> Element<'a, Msg> {
    // Up and Down move between the chord fields.
    let group = focus::new_group();
    let ids = keymap.ids();
    let note_row = state.note.as_ref().map(|note| note.command.as_str());
    let pitch = |i: usize| {
        let id = ids[i].as_str();
        let extra = if note_row == Some(id) || !keymap.conflicts_of(id).is_empty() {
            ROW_ERROR_HEIGHT
        } else {
            0.0
        };
        dim::scaled(ROW_HEIGHT + extra)
    };
    let list = listwindow::list(
        LIST_ID,
        ids.len(),
        state.view,
        Length::Fill,
        pitch,
        |i| {
            let row = command_row(group, state, keymap, i);
            if i == 0 {
                row
            } else {
                column![overlay::divider(), row].into()
            }
        },
        |i| {
            let id = ids[i].as_str();
            let (chord, reset) = row_stops(state, id, i, !keymap.is_default_id(id));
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

/// Height of a row of the list with its divider (design pixels), and what the note line adds.
const ROW_HEIGHT: f32 = 52.0;
const ROW_ERROR_HEIGHT: f32 = 20.0;

/// What the keyboard stops of a command's row send: the chord field, and "Reset shortcut"
/// if the shortcut is `modified` (not the default one). The same for a built row and one out
/// of view.
fn row_stops(state: &State, id: &str, index: usize, modified: bool) -> (Msg, Option<Msg>) {
    let number = u16::try_from(index).unwrap_or(u16::MAX);
    let press = if state.capturing.as_deref() == Some(id) {
        Msg::CancelCapture
    } else {
        Msg::StartCapture(number)
    };
    (press, modified.then_some(Msg::Reset(number)))
}

/// A row of the list: the label, the chord field (`label` of the chord; waiting for keys)
/// and "Reset shortcut", with `hint` under it (red while two commands share the chord).
fn shortcut_row<'a>(
    group: u32,
    (title, modified, waiting): (String, bool, bool),
    label: &str,
    (press, reset): (Msg, Option<Msg>),
    hint: Option<(String, bool)>,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let caps: Element<'a, Msg> = if waiting {
        text(tr("Press the new shortcut (Backspace: none)…"))
            .size(dim::font_ui())
            .color(t.verdigris_text)
            .into()
    } else if label.is_empty() {
        text(tr("No shortcut"))
            .size(dim::font_ui())
            .color(t.text_weak)
            .into()
    } else {
        row(key_parts(label)
            .into_iter()
            .map(|part| key_cap(part, modified)))
        .spacing(dim::space_xs())
        .into()
    };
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
        text(title)
            .size(dim::font_ui())
            .color(if modified { t.verdigris_text } else { t.text })
            .width(Length::Fill),
        chord_field,
        reset,
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let mut content = column![main].spacing(dim::space_xxs());
    if let Some((message, strong)) = hint {
        content = content.push(overlay::hint_colored(
            message,
            if strong { t.live_text } else { t.text_weak },
        ));
    }
    container(content)
        .padding([dim::space_s(), 0.0])
        .width(Length::Fill)
        .height(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

fn command_row<'a>(
    group: u32,
    state: &'a State,
    keymap: &'a Keymap,
    index: usize,
) -> Element<'a, Msg> {
    let id = keymap.ids()[index].as_str();
    let waiting = state.capturing.as_deref() == Some(id);
    let modified = !keymap.is_default_id(id);
    let conflicts = keymap.conflicts_of(id);
    // A rejected chord or a chord taken from others (red), else the standing conflict.
    let hint = match state.note.as_ref().filter(|note| note.command == id) {
        Some(note) => Some((note.message.clone(), true)),
        None if !conflicts.is_empty() => Some((shared_with(keymap, &conflicts, false), true)),
        None => None,
    };
    let title = crate::present_view::shown(keymap.title_of(id)).into_owned();
    let title = if conflicts.is_empty() {
        title
    } else {
        format!("● {title}")
    };
    shortcut_row(
        group,
        (title, modified, waiting),
        &keymap.label_of(id),
        row_stops(state, id, index, modified),
        hint,
    )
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

    fn press(
        state: &mut State,
        keymap: &Keymap,
        key: &str,
        modifiers: Modifiers,
    ) -> Option<BTreeMap<String, String>> {
        handle_key(state, keymap, &Key::Character(key.into()), modifiers)
    }

    const CAS: Modifiers = Modifiers::CTRL
        .union(Modifiers::ALT)
        .union(Modifiers::SHIFT);

    fn capture(state: &mut State, keymap: &Keymap, id: &str) {
        let row = row_of(keymap, id).expect("a row");
        assert_eq!(update(state, Msg::StartCapture(row), keymap), None);
        assert!(capturing(state));
    }

    #[test]
    fn a_captured_chord_is_stored_under_the_command_id() {
        let keymap = Keymap::default();
        let mut state = State::default();
        capture(&mut state, &keymap, "edit.copy");
        // Pure modifiers keep waiting.
        assert_eq!(
            handle_key(
                &mut state,
                &keymap,
                &Key::Named(Named::Control),
                Modifiers::CTRL
            ),
            None
        );
        assert!(capturing(&state));
        let stored = press(&mut state, &keymap, "x", CAS).expect("stored");
        assert_eq!(
            stored.get("edit.copy").map(String::as_str),
            Some("ctrl+shift+alt+x")
        );
        assert!(!capturing(&state));
        assert_eq!(state.note, None);
    }

    #[test]
    fn a_reserved_chord_is_refused_and_the_capture_goes_on() {
        let keymap = Keymap::default();
        let mut state = State::default();
        capture(&mut state, &keymap, "edit.copy");
        assert_eq!(press(&mut state, &keymap, "c", Modifiers::CTRL), None);
        assert!(capturing(&state), "still waiting for a usable chord");
        let note = state.note.clone().expect("a note");
        assert!(!note.warning);
        assert_eq!(note.command, "edit.copy");
        assert!(!note.message.is_empty());
        // Escape gives up; nothing changed.
        let escape = handle_key(
            &mut state,
            &keymap,
            &Key::Named(Named::Escape),
            Modifiers::empty(),
        );
        assert_eq!(escape, None);
        assert!(!capturing(&state));
    }

    #[test]
    fn a_chord_of_another_command_is_taken_with_a_warning() {
        let keymap = Keymap::default();
        let mut state = State::default();
        capture(&mut state, &keymap, "edit.paste");
        let stored = press(&mut state, &keymap, "c", Modifiers::CTRL | Modifiers::SHIFT)
            .expect("taken all the same");
        assert_eq!(
            stored.get("edit.paste").map(String::as_str),
            Some("ctrl+shift+c")
        );
        let note = state.note.clone().expect("the warning");
        assert!(note.warning);
        assert!(note.message.contains("Copy"), "{}", note.message);
        // The page marks both rows afterwards.
        let (next, _) = Keymap::from_overrides(&stored);
        assert_eq!(
            next.conflicts_of("edit.copy"),
            [crate::keymap::Action::Paste.command()]
        );
        assert_eq!(
            next.conflicts_of("edit.paste"),
            [crate::keymap::Action::Copy.command()]
        );
        assert!(next.has_conflicts());
    }

    #[test]
    fn backspace_removes_the_shortcut_and_reset_brings_it_back() {
        let keymap = Keymap::default();
        let mut state = State::default();
        capture(&mut state, &keymap, "edit.copy");
        let removed = handle_key(
            &mut state,
            &keymap,
            &Key::Named(Named::Backspace),
            Modifiers::empty(),
        )
        .expect("removed");
        assert_eq!(removed.get("edit.copy").map(String::as_str), Some(""));
        let (without, notices) = Keymap::from_overrides(&removed);
        assert!(notices.is_empty(), "{notices:?}");
        let row = row_of(&without, "edit.copy").unwrap();
        let reset = update(&mut state, Msg::Reset(row), &without).expect("changed");
        assert!(reset.is_empty(), "back to the default leaves no line");
        // Nothing to reset: no change.
        assert_eq!(update(&mut state, Msg::Reset(row), &keymap), None);
        // Reset all.
        let (changed, _) = Keymap::from_overrides(&removed);
        assert_eq!(
            update(&mut state, Msg::ResetAll, &changed),
            Some(BTreeMap::new())
        );
        assert_eq!(update(&mut state, Msg::ResetAll, &keymap), None);
    }

    #[test]
    fn the_page_builds_with_conflicts_in_both_languages() {
        let (keymap, _) = Keymap::from_overrides(&BTreeMap::from([(
            "edit.paste".to_owned(),
            "ctrl+shift+c".to_owned(),
        )]));
        assert!(keymap.has_conflicts());
        for language in [Lang::En, Lang::De] {
            set_language(language);
            let state = State::default();
            let _ = view(&state, &keymap);
            let mut capturing = State::default();
            capture(&mut capturing, &keymap, "edit.paste");
            let _ = view(&capturing, &keymap);
        }
        set_language(Lang::En);
    }
}
