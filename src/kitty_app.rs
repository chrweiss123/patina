// SPDX-License-Identifier: GPL-3.0-or-later
//! The kitty keyboard protocol in the application (see `kitty_keys.rs`): typed keys for
//! panes whose program asked for it, and the releases of those keys.
//!
//! A key goes the usual way first: the modals, menus, the input editor and Patina's shortcuts
//! take theirs, then the classic encoding (`keys.rs`) gives its bytes. As long as no pane the
//! key goes to has a flag of the protocol, those bytes are written exactly as before
//! (`App::write_input`). Otherwise each pane gets the encoding its own program asked for, while
//! the live host guard and each pane's line buffer keep reading the classic bytes, so they
//! understand Ctrl+C, Ctrl+U and Enter whatever the program gets.
//!
//! A release only goes to the panes that got the press of that key; keys taken by a shortcut,
//! a menu or a modal never reach a program, so neither does their release.

use iced::keyboard::key::Physical;
use iced::{keyboard, Task};

use crate::broadcast::Origin;
use crate::kitty_keys::{self, Encoded, Kind, Stroke};
use crate::session::PaneId;
use crate::{App, Message};

/// Most keys followed between their press and release (more are not held at once).
const MAX_KEYS_DOWN: usize = 32;

/// A key whose press reached programs, until its release.
#[derive(Clone, Debug)]
pub(crate) struct KeyDown {
    physical: Physical,
    panes: Vec<PaneId>,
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
        let source = self.focused().id;
        let origin = Origin::Typed(source);
        let targets = self.input_targets(origin);
        if !self.kitty_targets(&targets) {
            // No program asked for the protocol: exactly the way of every other key.
            return match legacy {
                Some(bytes) => self.write_input(bytes),
                None => Task::none(),
            };
        }
        if self.w.pending_run.is_some() {
            return Task::none();
        }
        let legacy = legacy.unwrap_or_default();
        // The guard reads what the key means (the classic bytes), not what a program gets.
        if self.held_elsewhere(&targets)
            || (!legacy.is_empty() && self.guard_hold(&targets, &legacy, origin))
        {
            return Task::none();
        }
        let reached = self.deliver_with(&targets, &legacy, origin, Some(&stroke));
        if stroke.kind == Kind::Press && !reached.is_empty() {
            self.note_key_down(stroke.physical, reached);
        }
        Task::none()
    }

    /// Remembers that the press of `physical` reached `panes` (for its release).
    fn note_key_down(&mut self, physical: Physical, panes: Vec<PaneId>) {
        let keys = &mut self.w.keys_down;
        keys.retain(|down| down.physical != physical);
        if keys.len() >= MAX_KEYS_DOWN {
            keys.remove(0);
        }
        keys.push(KeyDown { physical, panes });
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
        for id in down.panes {
            let Some(pane) = self
                .any_pane_mut(id)
                .filter(|pane| pane.status.is_running())
            else {
                continue;
            };
            if let Encoded::Bytes(bytes) = kitty_keys::encode(&stroke, pane.session.mode()) {
                pane.session.write(bytes);
            }
        }
        Task::none()
    }

    /// The window lost the keyboard focus: its keys' releases go elsewhere.
    pub(crate) fn forget_keys_down(&mut self) {
        self.w.keys_down.clear();
    }
}

#[cfg(test)]
mod tests;
