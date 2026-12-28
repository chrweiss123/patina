// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Input editor" section of the settings' Terminal page (see `editor/`): whether new
//! panes start with the editor, the suggestions, the input history's mode and size, and
//! deleting the history of a host or all of it.
//!
//! The history is the application's (`editor::history::History`, its own file): the page shows
//! its hosts as the application gives them ([`State::show`]) and hands deleting to the
//! application ([`Request`]), which gives the page the hosts back.

use iced::widget::row;
use iced::{Alignment, Element};

use crate::config::{HistoryMode, Settings, EDITOR_HISTORY_RANGE};
use crate::i18n::{fill, tr};
use crate::keymap::{Action, Keymap};
use crate::settings_pages::{
    button_of, choice_pick, confirm_row, muted, section as page_section, segmented, setting,
    stepper, stepper_value, switch,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};

/// The values of "Commands kept per host" the "−" and "+" buttons go through.
const MAX_STEPS: [u32; 9] = [10, 50, 100, 250, 500, 1000, 2000, 5000, 10_000];

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Forget the commands of this host (`""`: this computer).
    DeleteHost(String),
    /// Forget the whole input history.
    DeleteAll,
}

/// The delete waiting for its confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    Host(String),
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The host chosen in the list (an index into [`State::hosts`]).
    Pick(usize),
    AskDelete(Confirm),
    Cancel,
    Confirmed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The hosts of the history with their number of commands, most recent first (the
    /// application fills this in).
    pub hosts: Vec<(String, usize)>,
    /// The host chosen in the list.
    pub picked: Option<String>,
    pub confirm: Option<Confirm>,
    /// A history file from before is still on disk while the history is not kept there (the
    /// application fills this in): "Delete all" is offered for it.
    pub file_left: bool,
}

impl State {
    /// The application's hosts (when the dialog opens, after a delete). A choice or a question
    /// about a host that is gone is dropped.
    pub fn show(&mut self, hosts: Vec<(String, usize)>) {
        self.hosts = hosts;
        let known = |host: &String| self.hosts.iter().any(|(key, _)| key == host);
        if !self.picked.as_ref().is_some_and(known) {
            self.picked = self.hosts.first().map(|(host, _)| host.clone());
        }
        if let Some(Confirm::Host(host)) = &self.confirm {
            if !known(host) {
                self.confirm = None;
            }
        }
        if self.hosts.is_empty() && !self.file_left {
            self.confirm = None;
        }
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Pick(index) => {
                if let Some((host, _)) = self.hosts.get(index) {
                    self.picked = Some(host.clone());
                    self.confirm = None;
                }
                None
            }
            Msg::AskDelete(confirm) => {
                self.confirm = Some(confirm);
                None
            }
            Msg::Cancel => {
                self.confirm = None;
                None
            }
            Msg::Confirmed => match self.confirm.take()? {
                Confirm::Host(host) => Some(Request::DeleteHost(host)),
                Confirm::All => Some(Request::DeleteAll),
            },
        }
    }
}

/// How the list names a host of the history.
pub fn host_label(host: &str) -> String {
    if host.is_empty() {
        tr("This computer").to_owned()
    } else {
        host.to_owned()
    }
}

/// "web01 · 12 commands".
fn host_line(host: &str, count: usize) -> String {
    let host = host_label(host);
    if count == 1 {
        fill(tr("{host} · 1 command"), &[("host", &host)])
    } else {
        fill(
            tr("{host} · {count} commands"),
            &[("host", &host), ("count", &count.to_string())],
        )
    }
}

/// The values the "−" and "+" buttons of "Commands kept per host" lead to.
fn max_steps(value: u32) -> (Option<u32>, Option<u32>) {
    let down = MAX_STEPS.iter().rev().find(|step| **step < value).copied();
    let up = MAX_STEPS.iter().find(|step| **step > value).copied();
    (down, up)
}

/// The rows of the section, under its heading.
pub fn section<'a>(
    state: &'a State,
    settings: &'a Settings,
    keymap: &'a Keymap,
) -> Element<'a, Message> {
    let key = keymap.shortcut_label(Action::ToggleEditor);
    let editor = &settings.editor;
    let mut rows = vec![
        setting(
            tr("Use the input editor in new panes").to_owned(),
            Some(fill(
                tr("A text field under the terminal for the command line: mouse, selection, several lines (Shift+Enter), suggestions. Active only while the shell waits at a recognised prompt, never in full-screen programs or at password prompts. {key} switches it per pane."),
                &[("key", &key)],
            )),
            switch(editor.enabled, Change::EditorEnabled),
        ),
        setting(
            tr("Show suggestions while typing").to_owned(),
            Some(tr("The newest matching command of this host, or a snippet, appears grey after the cursor; Tab or → takes it. Ctrl+R lists all suggestions.").to_owned()),
            switch(editor.suggestions, Change::EditorSuggestions),
        ),
    ];
    let policy = crate::policy::current();
    let floor = policy.editor_history(HistoryMode::File);
    match floor {
        HistoryMode::Off => rows.push(setting(
            tr("Input history").to_owned(),
            Some(tr("The system policy switched the input history off.").to_owned()),
            crate::settings_pages::locked_value(tr("Off").to_owned()),
        )),
        _ => {
            let options: Vec<(HistoryMode, String)> = [
                (HistoryMode::File, tr("Kept on disk")),
                (HistoryMode::Memory, tr("This session only")),
                (HistoryMode::Off, tr("Off")),
            ]
            .into_iter()
            .filter(|(mode, _)| *mode >= floor)
            .map(|(mode, label)| (mode, label.to_owned()))
            .collect();
            let hint = if !policy.locked(crate::policy::Locked::EditorHistory) {
                tr("Commands sent with the editor, per host, for ↑/↓ and suggestions. On disk in input-history.json in Patina's state folder, readable only by you. Never kept: input at password prompts and lines that start with a space.")
            } else {
                tr("The system policy keeps the input history off the disk.")
            };
            rows.push(setting(
                tr("Input history").to_owned(),
                Some(hint.to_owned()),
                segmented(
                    options,
                    policy.editor_history(editor.history),
                    Change::EditorHistory,
                ),
            ));
        }
    }
    if policy.editor_history(editor.history) != HistoryMode::Off {
        let (down, up) = max_steps(editor.history_max);
        let (low, high) = EDITOR_HISTORY_RANGE;
        let to_message = |value: u32| Message::Set(Change::EditorHistoryMax(value));
        rows.push(setting(
            tr("Commands kept per host").to_owned(),
            None,
            stepper(
                stepper_value(editor.history_max.to_string(), 72.0),
                None,
                down.filter(|value| *value >= low).map(to_message),
                up.filter(|value| *value <= high).map(to_message),
                false,
            ),
        ));
    }
    rows.push(history_rows(state));
    page_section(Some(tr("Input editor")), rows)
}

/// Deleting the history of a host, or all of it.
fn history_rows(state: &State) -> Element<'_, Message> {
    let label = tr("Delete the history of a host").to_owned();
    if state.hosts.is_empty() && !state.file_left {
        return setting(label, None, muted(tr("No input history yet.").to_owned()));
    }
    let ask = |confirm: Confirm| Message::Editor(Msg::AskDelete(confirm));
    if let Some(confirm) = &state.confirm {
        let question = match confirm {
            Confirm::Host(host) => fill(
                tr("Delete the input history of {host}?"),
                &[("host", &host_label(host))],
            ),
            Confirm::All => tr("Delete the whole input history?").to_owned(),
        };
        return setting(
            label,
            None,
            confirm_row(
                &question,
                Message::Editor(Msg::Cancel),
                tr("Delete"),
                Message::Editor(Msg::Confirmed),
            ),
        );
    }
    let options: Vec<(usize, String)> = state
        .hosts
        .iter()
        .enumerate()
        .map(|(index, (host, count))| (index, host_line(host, *count)))
        .collect();
    let selected = state
        .picked
        .as_ref()
        .and_then(|picked| state.hosts.iter().position(|(host, _)| host == picked))
        .unwrap_or(0);
    let picked = state.hosts.get(selected).map(|(host, _)| host.clone());
    // Only a file from before: it can go as a whole.
    if state.hosts.is_empty() {
        let controls = row![
            muted(tr("A history file from before is still on disk.").to_owned()),
            button_of(
                tr("Delete all"),
                ButtonKind::Danger,
                Some(ask(Confirm::All))
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        return setting(label, None, controls.into());
    }
    let controls = row![
        choice_pick(
            options,
            selected,
            |index| Message::Editor(Msg::Pick(index)),
            260.0
        ),
        button_of(
            tr("Delete"),
            ButtonKind::Secondary,
            picked.map(|host| ask(Confirm::Host(host))),
        ),
        button_of(
            tr("Delete all"),
            ButtonKind::Danger,
            Some(ask(Confirm::All))
        ),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    setting(label, None, controls.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(list: &[(&str, usize)]) -> Vec<(String, usize)> {
        list.iter()
            .map(|(host, count)| ((*host).to_owned(), *count))
            .collect()
    }

    #[test]
    fn deleting_asks_first_and_names_the_host() {
        let mut state = State::default();
        state.show(hosts(&[("web01", 3), ("", 1)]));
        assert_eq!(state.picked.as_deref(), Some("web01"));
        assert_eq!(state.update(Msg::Pick(1)), None);
        assert_eq!(state.picked.as_deref(), Some(""));
        assert_eq!(state.update(Msg::Pick(9)), None);
        assert_eq!(state.picked.as_deref(), Some(""));
        assert_eq!(
            state.update(Msg::AskDelete(Confirm::Host(String::new()))),
            None
        );
        assert_eq!(state.update(Msg::Cancel), None);
        assert_eq!(state.update(Msg::Confirmed), None, "nothing asked");
        state.update(Msg::AskDelete(Confirm::Host("web01".to_owned())));
        assert_eq!(
            state.update(Msg::Confirmed),
            Some(Request::DeleteHost("web01".to_owned()))
        );
        state.update(Msg::AskDelete(Confirm::All));
        assert_eq!(state.update(Msg::Confirmed), Some(Request::DeleteAll));
        // A host that is gone: its choice and question go too.
        state.update(Msg::AskDelete(Confirm::Host("web01".to_owned())));
        state.show(hosts(&[("", 1)]));
        assert_eq!(state.confirm, None);
        assert_eq!(state.picked.as_deref(), Some(""));
        state.update(Msg::AskDelete(Confirm::All));
        state.show(Vec::new());
        assert_eq!(state.confirm, None);
        assert_eq!(state.picked, None);
    }

    #[test]
    fn a_file_left_from_before_can_be_deleted_as_a_whole() {
        let mut state = State {
            file_left: true,
            ..State::default()
        };
        state.show(Vec::new());
        state.update(Msg::AskDelete(Confirm::All));
        state.show(Vec::new());
        assert_eq!(
            state.confirm,
            Some(Confirm::All),
            "the question stays for the file"
        );
        assert_eq!(state.update(Msg::Confirmed), Some(Request::DeleteAll));
        let _ = history_rows(&state);
    }

    #[test]
    fn the_rows_name_hosts_and_counts() {
        assert_eq!(host_line("web01", 12), "web01 · 12 commands");
        assert_eq!(host_line("web01", 1), "web01 · 1 command");
        assert_eq!(host_line("", 2), "This computer · 2 commands");
        assert_eq!(max_steps(1000), (Some(500), Some(2000)));
        assert_eq!(max_steps(10), (None, Some(50)));
        assert_eq!(max_steps(10_000), (Some(5000), None));
        assert_eq!(max_steps(333), (Some(250), Some(500)));
        let (low, high) = EDITOR_HISTORY_RANGE;
        assert_eq!((MAX_STEPS[0], MAX_STEPS[MAX_STEPS.len() - 1]), (low, high));
    }
}
