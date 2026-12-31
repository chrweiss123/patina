// SPDX-License-Identifier: GPL-3.0-or-later
//! The file dialog of a plugin in the app (API 7.1, right `files.dialog`; the card is
//! `file_dialog.rs`). The user alone chooses the path. The plugin gets, as the answer, the event
//! `file.chosen` with the id of its request, `open` or `save`, the file name without its folder,
//! the size and `ok`: never the path. A file the user opened waits in the plugin's API for
//! `files.take` (once, for a minute). One dialog is open at a time; a plugin that is stopped
//! while its dialog is open loses the dialog.

use iced::keyboard::{Key, Modifiers};
use iced::Task;
use patina_ids::PluginId;
use patina_plugin_host::wit::patina::plugin::types as wit;

use super::api::{error, FileAsk};
use crate::file_dialog::{self, Done, Kind, Msg, Step};
use crate::{App, Message};

impl App {
    /// A plugin asks for a dialog: opened when it has the right, runs, and no other dialog or
    /// question is open (it has to ask again later).
    pub(crate) fn plugin_file_dialog(
        &mut self,
        plugin: &PluginId,
        instance: u64,
        ask: FileAsk,
    ) -> Result<(), wit::Error> {
        let denied = |m: &str| Err(error(wit::ErrorCode::Denied, m));
        let allowed = self
            .plugins
            .gate()
            .consent(plugin)
            .is_some_and(|c| c.rights.contains("files.dialog"));
        if !allowed || !self.plugins.find(&plugin.0).is_some_and(|p| p.running()) {
            return denied("the plugin may not ask for a file");
        }
        // The name is shown to the user as it is typed in the field: nothing hidden or reordering
        // (a right-to-left override would turn `x.exe` into `exe.x` on the screen).
        if let FileAsk::Save { suggested, .. } = &ask {
            if crate::cleantext::strip_hidden(suggested).count() != suggested.chars().count() {
                return denied("the file name is not a plain name");
            }
        }
        let busy = self
            .window_keys()
            .into_iter()
            .any(|key| self.win(key).is_some_and(|w| w.file_dialog.is_some()))
            || self.top_modal(false).is_some();
        if busy {
            return Err(error(
                wit::ErrorCode::Unavailable,
                "another dialog is open; try again later",
            ));
        }
        let who = self.plugin_title(&plugin.0);
        let state = match ask {
            FileAsk::Open {
                id,
                title,
                extensions,
            } => {
                let mut state =
                    file_dialog::State::new(plugin.clone(), instance, who, id, Kind::Open, &title);
                state.extensions = extensions;
                state
            }
            FileAsk::Save {
                id,
                title,
                suggested,
                data,
            } => {
                let mut state =
                    file_dialog::State::new(plugin.clone(), instance, who, id, Kind::Save, &title);
                // Offered as the name in the field; the user may change all of it.
                state.path = format!("~/{suggested}");
                state.suggested = suggested;
                state.data = std::sync::Arc::new(data);
                state
            }
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        crate::focus::clear(crate::focus::Scope::FileDialog);
        self.w.file_dialog = Some(state);
        Ok(())
    }

    /// Closes the dialog and tells the plugin how it ended (`done`: what was chosen, `None`: the
    /// user cancelled). A dialog of an earlier run of the plugin tells nobody.
    fn file_dialog_end(&mut self, done: Option<Done>) {
        let Some(state) = self.w.file_dialog.take() else {
            return;
        };
        crate::focus::clear(crate::focus::Scope::FileDialog);
        if self.plugins.instance_of(&state.plugin) != state.instance {
            return;
        }
        let kind = match state.kind {
            Kind::Open => "open",
            Kind::Save => "save",
        };
        let (name, size, ok) = match done {
            Some(Done::Opened { name, data }) => {
                let size = data.len();
                let data = std::sync::Arc::try_unwrap(data).unwrap_or_else(|a| (*a).clone());
                if let Some(api) = self
                    .plugins
                    .find(&state.plugin.0)
                    .and_then(|p| p.api.clone())
                {
                    api.offer_file(&state.id, data);
                }
                (name, size, true)
            }
            Some(Done::Saved { name, size }) => (name, size, true),
            _ => (String::new(), 0, false),
        };
        let data = serde_json::json!({
            "id": state.id, "kind": kind, "name": name, "size": size, "ok": ok
        })
        .to_string();
        self.plugins.file_chosen(&state.plugin, data);
    }

    /// The window is hidden or the plugin was stopped: the dialog ends as if cancelled.
    pub(crate) fn file_dialog_cancel(&mut self) {
        self.file_dialog_end(None);
    }

    /// Closes the dialog of a plugin that no longer runs (or runs anew).
    pub(crate) fn plugin_drop_gone_file_dialog(&mut self) {
        let gone = self.w.file_dialog.as_ref().is_some_and(|d| {
            self.plugins.instance_of(&d.plugin) != d.instance
                || !self.plugins.find(&d.plugin.0).is_some_and(|p| p.running())
        });
        if gone {
            self.file_dialog_end(None);
        }
    }

    pub(crate) fn file_dialog_message(&mut self, message: Msg) -> Task<Message> {
        let key = self.w.key;
        let Some(step) = self.w.file_dialog.as_ref().map(|d| d.step) else {
            return Task::none();
        };
        let replace = match (&message, step) {
            (Msg::Cancel, Step::Choose | Step::Replace) => {
                self.file_dialog_end(None);
                return Task::none();
            }
            (Msg::Done(Done::Opened { .. } | Done::Saved { .. }), Step::Working) => {
                let Msg::Done(done) = message else {
                    return Task::none();
                };
                self.file_dialog_end(Some(done));
                return Task::none();
            }
            (Msg::Done(_), Step::Working)
            | (Msg::Path(_) | Msg::Back, Step::Choose | Step::Replace) => {
                if let Some(state) = self.w.file_dialog.as_mut() {
                    state.apply(&message);
                }
                return Task::none();
            }
            (Msg::Submit, Step::Choose) => false,
            (Msg::Replace, Step::Replace) => true,
            _ => return Task::none(),
        };
        let home = crate::envpath::home();
        let Some(state) = self.w.file_dialog.as_mut() else {
            return Task::none();
        };
        let job = match state.job(home.as_deref(), replace) {
            Ok(job) => job,
            Err(error) => {
                state.note = Some(error);
                return Task::none();
            }
        };
        state.note = None;
        state.step = Step::Working;
        Task::perform(
            crate::updater::blocking(move || file_dialog::run(job)),
            move |result| {
                let done = result.unwrap_or_else(Done::Failed);
                Message::For(key, Box::new(Message::FileDialog(Msg::Done(done))))
            },
        )
    }

    /// Keys while the dialog is open; none of them reaches a shell.
    pub(crate) fn file_dialog_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.file_dialog.as_mut() else {
            return Task::none();
        };
        let (message, task) = state.key(key, modifiers);
        let task = task.map(Message::FileDialog);
        match message {
            Some(message) => Task::batch([task, self.file_dialog_message(message)]),
            None => task,
        }
    }
}
