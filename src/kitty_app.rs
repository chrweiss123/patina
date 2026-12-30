// SPDX-License-Identifier: GPL-3.0-or-later
//! The kitty keyboard protocol in the application (see `kitty_keys.rs`): typed keys for
//! panes whose program asked for it, and the releases of those keys.
//!
//! A key goes the usual way first: the modals, menus, the input editor and Patina's shortcuts
//! take theirs, then the classic encoding (`keys.rs`) gives its bytes. As long as no pane the
//! key goes to has a flag of the protocol, those bytes are written exactly as before
//! (`App::write_input`). Otherwise each pane gets the encoding its own program asked for, while
//! the live host guard and each pane's line buffer keep reading the classic bytes, so they
//! understand Ctrl+C, Ctrl+U and Enter whatever the program gets. One exception: a key the
//! classic way reads as another one (Ctrl+С on a Cyrillic layout as Ctrl+C, see
//! `keys::effective_key`) reaches the program as the layout's own key, which it may not take
//! as Ctrl+C. Its classic bytes do not edit the line buffer then, not even when they are CR or
//! LF (Ctrl+Ь read as Ctrl+M): the buffer only becomes uncertain and keeps its text, so the next
//! Enter on a live host is still checked, and the key itself is no Enter for the guard in such a
//! pane (`remapped`).
//!
//! A release only goes to the panes that got the press of that key. When the window loses the
//! keyboard focus, those panes get the release of every key still held (as kitty does), since
//! the real release goes elsewhere. The key of a shortcut, a menu or a modal never reaches a
//! program, neither as press nor as release; a program that asked for all keys as escape codes
//! (flag 8) can see the modifier keys of the chord (Ctrl, Shift) go down and up.

use iced::keyboard::key::{NativeCode, Physical};
use iced::keyboard::{Key, Location};
use iced::{keyboard, Task};

use crate::keys;
use crate::kitty_keys::{self, Encoded, Kind, Stroke};
use crate::modules::broadcast::ring::Origin;
use crate::session::PaneId;
use crate::{App, Message};

/// Most keys followed between their press and release (more are not held at once).
const MAX_KEYS_DOWN: usize = 32;

/// A key whose press reached programs, until its release.
#[derive(Clone, Debug)]
pub(crate) struct KeyDown {
    physical: Physical,
    /// The key as pressed, for a release made up when the window loses the focus.
    key: Key,
    modified_key: Key,
    location: Location,
    panes: Vec<PaneId>,
}

/// Whether the classic encoding reads `stroke` as another key than the one a program gets
/// from the protocol: Ctrl or Alt with a non-Latin letter stands for the Latin letter of the
/// same key (`keys::effective_key`), while the protocol reports the layout's own letter. The
/// keypad (where the key with Num Lock applied counts) is not such a case.
pub(crate) fn remapped(stroke: &Stroke) -> bool {
    stroke.location != Location::Numpad
        && keys::effective_key(
            stroke.key.clone(),
            stroke.modified_key.clone(),
            stroke.physical,
            stroke.location,
            stroke.modifiers,
        ) != stroke.key
}

/// The stroke of a pressed key, for the protocol.
pub(crate) fn pressed(event: &keyboard::Event) -> Option<Stroke> {
    let keyboard::Event::KeyPressed {
        key,
        modified_key,
        physical_key,
        location,
        modifiers,
        text,
        repeat,
        ..
    } = event
    else {
        return None;
    };
    Some(Stroke {
        key: key.clone(),
        modified_key: modified_key.clone(),
        physical: *physical_key,
        location: *location,
        modifiers: *modifiers,
        text: text.as_ref().map(ToString::to_string),
        kind: if *repeat { Kind::Repeat } else { Kind::Press },
    })
}

impl App {
    /// Whether the program of some pane in `targets` asked for the protocol.
    fn kitty_targets(&self, targets: &[PaneId]) -> bool {
        targets.iter().any(|id| {
            self.any_pane(*id)
                .is_some_and(|pane| kitty_keys::flags(pane.session.mode()) != 0)
        })
    }

    /// A typed key for the shells: `legacy` is its classic encoding (if it has one), `stroke`
    /// the key itself. See the module description.
    pub(crate) fn write_key(&mut self, legacy: Option<Vec<u8>>, stroke: Stroke) -> Task<Message> {
        let targets = self.input_targets(Origin::Typed(self.focused().id));
        self.write_key_to(&targets, legacy, stroke)
    }

    /// [`App::write_key`] to the given panes (those of the broadcast that get the key itself,
    /// see `App::type_word_key`).
    pub(crate) fn write_key_to(
        &mut self,
        targets: &[PaneId],
        legacy: Option<Vec<u8>>,
        stroke: Stroke,
    ) -> Task<Message> {
        let source = self.focused().id;
        let origin = Origin::Typed(source);
        if !self.kitty_targets(targets) {
            // No program asked for the protocol: exactly the way of every other key.
            if let Some(bytes) = legacy {
                self.send_input_to(targets, &bytes, origin);
            }
            return Task::none();
        }
        if self.w.pending_run.is_some() {
            return Task::none();
        }
        let legacy = legacy.unwrap_or_default();
        // The guard reads what the key means (the classic bytes), not what a program gets. A
        // remapped key (`remapped`: Ctrl+Ь read as Ctrl+M, which is Enter) means that only to
        // the panes that get its classic bytes; a program that gets the layout's own key did
        // not submit its line, so the key is no Enter for the guard there.
        let guarded = if remapped(&stroke) {
            self.legacy_targets(targets, &stroke)
        } else {
            targets.to_vec()
        };
        if self.held_elsewhere(targets)
            || (!legacy.is_empty()
                && !guarded.is_empty()
                && self.guard_hold(&guarded, &legacy, origin))
        {
            return Task::none();
        }
        let reached = self.deliver_with(targets, &legacy, origin, Some(&stroke));
        if stroke.kind == Kind::Press && !reached.is_empty() {
            self.note_key_down(&stroke, reached);
        }
        Task::none()
    }

    /// Those of `targets` whose program gets the classic bytes of `stroke` (no protocol
    /// encoding of it).
    fn legacy_targets(&self, targets: &[PaneId], stroke: &Stroke) -> Vec<PaneId> {
        targets
            .iter()
            .copied()
            .filter(|id| {
                self.any_pane(*id).is_some_and(|pane| {
                    matches!(
                        kitty_keys::encode(stroke, pane.session.mode()),
                        Encoded::Legacy
                    )
                })
            })
            .collect()
    }

    /// Remembers that the press of `stroke` reached `panes` (for its release). A key without
    /// a known physical code is not followed: such keys could not be told apart.
    fn note_key_down(&mut self, stroke: &Stroke, panes: Vec<PaneId>) {
        let physical = stroke.physical;
        if physical == Physical::Unidentified(NativeCode::Unidentified) {
            return;
        }
        let keys = &mut self.w.keys_down;
        keys.retain(|down| down.physical != physical);
        if keys.len() >= MAX_KEYS_DOWN {
            keys.remove(0);
        }
        keys.push(KeyDown {
            physical,
            key: stroke.key.clone(),
            modified_key: stroke.modified_key.clone(),
            location: stroke.location,
            panes,
        });
    }

    /// A key was released: the panes that got its press get the release, if their program
    /// asked for event types.
    pub(crate) fn key_released(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyReleased {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
            ..
        } = event
        else {
            return Task::none();
        };
        self.modifiers = modifiers;
        let Some(index) = self
            .w
            .keys_down
            .iter()
            .position(|down| down.physical == physical_key)
        else {
            return Task::none();
        };
        let down = self.w.keys_down.remove(index);
        let stroke = Stroke {
            key,
            modified_key,
            physical: physical_key,
            location,
            modifiers,
            text: None,
            kind: Kind::Release,
        };
        self.send_release(&stroke, &down.panes);
        Task::none()
    }

    /// Writes the release `stroke` to those of `panes` that still run, in the encoding each
    /// program asks for now (nothing where it dropped event types).
    fn send_release(&mut self, stroke: &Stroke, panes: &[PaneId]) {
        for id in panes {
            let Some(pane) = self
                .any_pane_mut(*id)
                .filter(|pane| pane.status.is_running())
            else {
                continue;
            };
            if let Encoded::Bytes(bytes) = kitty_keys::encode(stroke, pane.session.mode()) {
                pane.session.write(bytes);
            }
        }
    }

    /// The window lost the keyboard focus, so the releases of its held keys go elsewhere: the
    /// panes that got a press get its release now (no modifiers held any more), as kitty does.
    pub(crate) fn release_keys_down(&mut self) {
        for down in std::mem::take(&mut self.w.keys_down) {
            let stroke = Stroke {
                key: down.key,
                modified_key: down.modified_key,
                physical: down.physical,
                location: down.location,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                kind: Kind::Release,
            };
            self.send_release(&stroke, &down.panes);
        }
    }
}

#[cfg(test)]
mod tests;
