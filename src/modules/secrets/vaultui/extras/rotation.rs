// SPDX-License-Identifier: GPL-3.0-or-later
//! "Change after" in the editor of a secret: the global limit, a number of days of its own, or
//! never. The choice is one line of the note (`rotate: 90d`, `tools::rotation`); the field
//! sends the new note through the editor's own note message.

use iced::widget::{row, space};
use iced::{Alignment, Element};

use crate::i18n::{fill, tr};
use crate::modules::secrets::settings::{Field, Msg as PageMsg, Typed};
use crate::modules::secrets::tools::rotation::{limit_in, with_rotation, MAX_DAYS};
use crate::settings_ui::Message;
use crate::ui;

/// Days a click on "−" or "+" moves the limit.
const STEP: u32 = 30;
/// The limit a switch to "own limit" starts with when there is no global one.
const START: u32 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Global,
    Days,
    Never,
}

fn note_message(note: String) -> Message {
    Message::Secrets(PageMsg::Input(Field::Note, Typed::new(note)))
}

/// The note after `choice`; `days` is the limit "own limit" starts with.
pub(super) fn choose(note: &str, choice: Choice, days: u32) -> String {
    with_rotation(
        note,
        match choice {
            Choice::Global => None,
            Choice::Days => Some(Some(days)),
            Choice::Never => Some(None),
        },
    )
}

/// The field for a secret whose note is `note`; `global_days` is `[secrets] rotation_days`.
pub fn rotation_field<'a>(note: &str, global_days: u32) -> Element<'a, Message> {
    let look = ui::tokens();
    let own = limit_in(note);
    let choice = match own {
        None => Choice::Global,
        Some(Some(_)) => Choice::Days,
        Some(None) => Choice::Never,
    };
    let days = own.flatten();
    let global = if global_days == 0 {
        tr("Global (off)").to_owned()
    } else {
        fill(
            tr("Global ({days} d)"),
            &[("days", &global_days.to_string())],
        )
    };
    let start = if global_days == 0 { START } else { global_days };
    let note_owned = note.to_owned();
    let options = vec![
        (Choice::Global, global),
        (Choice::Days, tr("Own limit").to_owned()),
        (Choice::Never, tr("Never").to_owned()),
    ];
    let picker = crate::settings_pages::segmented_of(options, choice, move |choice| {
        note_message(choose(&note_owned, choice, days.unwrap_or(start)))
    });
    let mut line = row![picker]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
    if let Some(days) = days {
        let set = |value: u32| note_message(with_rotation(note, Some(Some(value))));
        let minus = (days > 1).then(|| set(days.saturating_sub(STEP).max(1)));
        let plus = (days < MAX_DAYS).then(|| set((days + STEP).min(MAX_DAYS)));
        line = line.push(space::horizontal().width(look.space.s)).push(
            crate::settings_pages::stepper(
                crate::settings_pages::stepper_value(days.to_string(), 52.0),
                Some(tr("days")),
                minus,
                plus,
                false,
            ),
        );
    }
    line.into()
}
