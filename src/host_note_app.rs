// SPDX-License-Identifier: GPL-3.0-or-later
//! The note of a host, edited in its own card (`host_note_card.rs`): "Host note…" of the context
//! menu and the command `hosts.note`.
//!
//! The note is one entry of the host info (see `host_info.rs`) that Patina owns: named
//! `Note: <host>`, for exactly that host, level info. It is kept in `inventory.json` like every
//! entry, written the way the app writes the host info; the card of the host's panes shows it as
//! Markdown. Other entries of the file, also ones for the same host, are never touched, and a
//! file with entries Patina cannot use is not rewritten (the card does not open, as the AI
//! agent's note writer refuses it too).

use iced::Task;

use crate::cleantext;
use crate::host_info::{Entry, Level, MAX_ENTRIES, MAX_NAME_CHARS};
use crate::host_note_card::{self, Outcome, State};
use crate::i18n::{fill, tr};
use crate::snippet_scope::Scope;
use crate::{focus, App, Message};

/// The name of the entry that holds the note of `host`.
fn entry_name(host: &str) -> String {
    cleantext::name(&format!("Note: {host}"), MAX_NAME_CHARS).unwrap_or_default()
}

/// Whether `entry` is the note of `host`: its name, and exactly that host as its scope.
fn is_note_of(entry: &Entry, host: &str) -> bool {
    cleantext::same_name(&entry.name, &entry_name(host))
        && entry.scope.host_lists.is_empty()
        && matches!(entry.scope.hosts.as_slice(), [only] if only.eq_ignore_ascii_case(host))
}

/// The host of `name` (`host` or `user@host`), when a note can be kept for it: one name, no
/// pattern.
fn host_of(name: &str) -> Option<String> {
    let host = name.rsplit_once('@').map_or(name, |(_, host)| host).trim();
    crate::modules::ai::session_doc::host_ok(host).then(|| host.to_owned())
}

impl App {
    /// Reads the host info for a write: current (a hand edit is not lost), usable as a whole.
    fn host_info_for_write(&mut self) -> Result<Vec<Entry>, String> {
        let _ = self.inventory.refresh();
        if self.inventory.store_error().is_some() {
            return Err(
                tr("The host info could not be read: fix inventory.json first.").to_owned(),
            );
        }
        let (entries, dropped) = self.inventory.info();
        if dropped > 0 {
            return Err(tr(
                "inventory.json has host info entries Patina cannot use: fix them first, the file is not rewritten.",
            )
            .to_owned());
        }
        Ok(entries)
    }

    /// Opens the editor with the note of `name`'s host (empty while it has none).
    pub(crate) fn open_host_note(&mut self, name: &str) -> Task<Message> {
        let Some(host) = host_of(name) else {
            self.show_toast(tr("A note needs a single host name.").to_owned());
            return Task::none();
        };
        let entries = match self.host_info_for_write() {
            Ok(entries) => entries,
            Err(error) => {
                self.add_notice(error);
                return Task::none();
            }
        };
        let note = entries
            .iter()
            .find(|entry| is_note_of(entry, &host))
            .map_or("", |entry| entry.text.as_str());
        self.w.menu = None;
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::HostNote);
        let card = State::new(&host, note);
        let task = card.focus_editor().map(Message::HostNote);
        self.w.host_note = Some(card);
        task
    }

    pub(crate) fn host_note_message(&mut self, message: host_note_card::Msg) -> Task<Message> {
        // Covered by the close question: the card takes nothing until it is answered.
        if self.w.pending_close.is_some() || self.w.pending_group.is_some() {
            return Task::none();
        }
        let Some(card) = &mut self.w.host_note else {
            return Task::none();
        };
        match card.update(message) {
            Outcome::Nothing => Task::none(),
            Outcome::Close => {
                self.w.host_note = None;
                Task::none()
            }
            Outcome::Save(text) => {
                let host = card.host.clone();
                match self.write_host_note(&host, &text) {
                    Ok(()) => {
                        self.w.host_note = None;
                        self.show_toast(tr("Host note saved.").to_owned());
                    }
                    // The card stays as it is: nothing typed is lost.
                    Err(error) => {
                        if let Some(card) = &mut self.w.host_note {
                            card.asking = false;
                            card.error = Some(fill(
                                tr("The note could not be saved: {error}"),
                                &[("error", &error)],
                            ));
                        }
                    }
                }
                Task::none()
            }
        }
    }

    /// Keys the card's editor left unhandled: nothing reaches the shell. Escape closes (or keeps
    /// editing under the question), Ctrl+S saves; Tab, Enter and Space operate the buttons.
    pub(crate) fn host_note_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
    ) -> Task<Message> {
        use iced::keyboard::key::Named;
        let Some(card) = self.w.host_note.as_mut() else {
            return Task::none();
        };
        if matches!(key, iced::keyboard::Key::Named(Named::Escape)) {
            let message = if card.asking {
                host_note_card::Msg::Keep
            } else {
                host_note_card::Msg::Close
            };
            return self.host_note_message(message);
        }
        if host_note_card::is_save_chord(key, modifiers) {
            return self.host_note_message(host_note_card::Msg::Save);
        }
        let (message, task) = card.key(key, modifiers);
        let task = task.map(Message::HostNote);
        match message {
            Some(message) => Task::batch([task, self.host_note_message(message)]),
            None => task,
        }
    }

    /// Writes the note (`text` is cleaned; empty removes the note) into the host info: the
    /// file is read again first, only the note's entry changes.
    fn write_host_note(&mut self, host: &str, text: &str) -> Result<(), String> {
        let mut entries = self.host_info_for_write()?;
        let at = entries.iter().position(|entry| is_note_of(entry, host));
        match (at, text.is_empty()) {
            (Some(at), true) => {
                entries.remove(at);
            }
            (None, true) => return Ok(()),
            (Some(at), false) => entries[at].text = text.to_owned(),
            (None, false) => {
                if entries.len() >= MAX_ENTRIES {
                    return Err(tr("The host info has the most entries it can hold.").to_owned());
                }
                entries.push(Entry {
                    name: entry_name(host),
                    scope: Scope {
                        hosts: vec![host.to_owned()],
                        ..Scope::default()
                    },
                    level: Level::Info,
                    text: text.to_owned(),
                    links: Vec::new(),
                });
            }
        }
        if !entries.iter().all(Entry::usable) {
            return Err(tr("The note is not a usable entry of the host info.").to_owned());
        }
        self.inventory.set_info(&entries)?;
        // The host's panes show the note on their card from the next one that opens.
        self.host_info_reload();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::text_editor::{Action, Edit};

    use super::*;
    use crate::host_note_card::Msg;

    fn app_with_file(dir: &std::path::Path) -> (App, std::path::PathBuf) {
        let mut app = App::with_shell(Some(crate::session::Shell::new(
            "/bin/sleep".to_owned(),
            vec!["600".to_owned()],
        )))
        .0;
        let path = dir.join("inventory.json");
        app.inventory = crate::inventory_app::InventoryApp::open(Some(path.clone()), None);
        (app, path)
    }

    fn type_into(app: &mut App, text: &str) {
        let paste = Edit::Paste(std::sync::Arc::new(text.to_owned()));
        let _ = app.update(Message::HostNote(Msg::Edit(Action::Edit(paste))));
    }

    fn note_of(app: &App, host: &str) -> Option<String> {
        app.inventory
            .info()
            .0
            .iter()
            .find(|entry| is_note_of(entry, host))
            .map(|entry| entry.text.clone())
    }

    #[test]
    fn the_note_is_written_read_changed_and_removed_and_other_entries_stay() {
        let dir = crate::test_dir::TempDir::sub("host-note-save");
        let (mut app, path) = app_with_file(dir.path());
        // An entry of the user for the same host stays as it is.
        let own = Entry {
            name: "Web servers".to_owned(),
            scope: Scope {
                hosts: vec!["web*".to_owned()],
                ..Scope::default()
            },
            level: Level::Warning,
            text: "Maintenance **Tuesdays**".to_owned(),
            links: Vec::new(),
        };
        app.inventory.set_info(std::slice::from_ref(&own)).unwrap();
        // "user@host" names the host; the card opens empty.
        let _ = app.open_host_note("root@web01");
        assert_eq!(
            app.w.host_note.as_ref().map(|c| c.host.as_str()),
            Some("web01")
        );
        type_into(&mut app, "  Restart **first**.\n- a\n- b\n\u{200b}");
        let _ = app.update(Message::HostNote(Msg::Save));
        assert!(app.w.host_note.is_none(), "saved: the card closes");
        assert_eq!(
            note_of(&app, "web01").as_deref(),
            Some("Restart **first**.\n- a\n- b")
        );
        let (entries, dropped) = app.inventory.info();
        assert_eq!((entries.len(), dropped), (2, 0));
        assert_eq!(entries[0], own, "the user's entry is not touched");
        assert_eq!(entries[1].name, "Note: web01");
        assert_eq!(entries[1].scope.hosts, ["web01"]);
        // The file holds it (mode 600) and a new start reads it back.
        let mode = std::os::unix::fs::MetadataExt::mode(&std::fs::metadata(&path).unwrap());
        assert_eq!(mode & 0o777, 0o600);
        let again = crate::inventory_app::InventoryApp::open(Some(path.clone()), None);
        assert_eq!(again.info().0.len(), 2);
        // The next time the card shows the note; changing it keeps the one entry.
        let _ = app.open_host_note("web01");
        type_into(&mut app, "\nMore");
        let _ = app.update(Message::HostNote(Msg::Save));
        assert_eq!(app.inventory.info().0.len(), 2);
        assert!(note_of(&app, "web01").unwrap().ends_with("- b\nMore"));
        // A note for another host is another entry; an empty text removes the note.
        let _ = app.open_host_note("db7");
        type_into(&mut app, "db");
        let _ = app.update(Message::HostNote(Msg::Save));
        assert_eq!(app.inventory.info().0.len(), 3);
        let _ = app.open_host_note("web01");
        app.w.host_note = Some(State::new("web01", ""));
        // (an emptied editor: the card sees a change and saves the removal)
        app.w.host_note = Some({
            let mut card = State::new("web01", "was here");
            card.update(Msg::Edit(Action::SelectAll));
            card.update(Msg::Edit(Action::Edit(Edit::Delete)));
            card
        });
        let _ = app.update(Message::HostNote(Msg::Save));
        assert_eq!(note_of(&app, "web01"), None);
        assert_eq!(app.inventory.info().0.len(), 2);
    }

    #[test]
    fn a_pattern_or_an_unreadable_file_opens_no_card() {
        let dir = crate::test_dir::TempDir::sub("host-note-refuse");
        let (mut app, path) = app_with_file(dir.path());
        for name in ["web*", "a b", "", "user@", "[x]"] {
            let _ = app.open_host_note(name);
            assert!(app.w.host_note.is_none(), "{name:?}");
        }
        // A file Patina cannot read is not overwritten, and no card promises a save.
        std::fs::write(&path, "{ not json").unwrap();
        app.inventory = crate::inventory_app::InventoryApp::open(Some(path.clone()), None);
        let _ = app.open_host_note("web01");
        assert!(app.w.host_note.is_none());
        assert!(
            app.notices.iter().any(|n| n.contains("host info")),
            "{:?}",
            app.notices
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn hostile_names_and_texts_are_refused_or_cleaned_and_a_link_is_not_written_through() {
        let dir = crate::test_dir::TempDir::sub("host-note-hostile");
        let (mut app, path) = app_with_file(dir.path());
        for name in [
            "web,db",
            "web\u{202E}01",
            "web\n01",
            "web\u{200B}01",
            "@",
            "a@",
        ] {
            let _ = app.open_host_note(name);
            assert!(app.w.host_note.is_none(), "{name:?}");
        }
        // A host name is only ever text in the file: no file is made from it.
        let _ = app.open_host_note("../../escape");
        type_into(&mut app, "x\u{1b}]52;c;aGk=\u{7}\u{202E}y\u{0}z");
        let _ = app.update(Message::HostNote(Msg::Save));
        let text = note_of(&app, "../../escape").expect("saved");
        assert!(
            !text.chars().any(|c| c.is_control() && c != '\n'),
            "{text:?}"
        );
        assert!(!text.contains('\u{202E}'), "{text:?}");
        assert!(!dir.path().join("../escape").exists());
        // The file is a link to another file: the link is replaced, its target is not touched.
        let target = dir.path().join("target.json");
        std::fs::write(&target, "precious").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        app.inventory = crate::inventory_app::InventoryApp::open(Some(path.clone()), None);
        let _ = app.open_host_note("web01");
        if app.w.host_note.is_some() {
            type_into(&mut app, "note");
            let _ = app.update(Message::HostNote(Msg::Save));
        }
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "precious");
    }

    #[test]
    fn a_failed_save_keeps_the_card_and_the_text() {
        let dir = crate::test_dir::TempDir::sub("host-note-fail");
        let (mut app, path) = app_with_file(dir.path());
        let _ = app.open_host_note("web01");
        type_into(&mut app, "Do not lose this");
        // Something else took the file's place: the write cannot go through.
        std::fs::create_dir(&path).unwrap();
        let _ = app.update(Message::HostNote(Msg::Save));
        let card = app.w.host_note.as_ref().expect("the card stays");
        assert!(card.changed(), "the text is still there");
        assert!(card
            .error
            .as_deref()
            .is_some_and(|e| e.contains("could not be saved")));
        assert!(path.is_dir(), "nothing was written over it");
    }

    #[test]
    fn keys_close_ask_and_save() {
        let dir = crate::test_dir::TempDir::sub("host-note-keys");
        let (mut app, _) = app_with_file(dir.path());
        let escape = Key::Named(iced::keyboard::key::Named::Escape);
        let _ = app.open_host_note("web01");
        assert!(app.is_open(crate::modal::Modal::HostNote));
        // Unchanged: Escape closes.
        let _ = app.host_note_key(&escape, Modifiers::empty());
        assert!(app.w.host_note.is_none());
        // Changed: Escape asks, Escape again keeps editing, Ctrl+S saves.
        let _ = app.open_host_note("web01");
        type_into(&mut app, "text");
        let _ = app.host_note_key(&escape, Modifiers::empty());
        assert!(app.w.host_note.as_ref().is_some_and(|card| card.asking));
        let _ = app.host_note_key(&escape, Modifiers::empty());
        assert!(app.w.host_note.as_ref().is_some_and(|card| !card.asking));
        let _ = app.view();
        let _ = app.host_note_key(&Key::Character("s".into()), Modifiers::CTRL);
        assert!(app.w.host_note.is_none());
        assert_eq!(note_of(&app, "web01").as_deref(), Some("text"));
        // Under the question: Discard closes without writing.
        let _ = app.open_host_note("web01");
        type_into(&mut app, " and more");
        let _ = app.update(Message::HostNote(Msg::Close));
        let _ = app.view();
        let _ = app.update(Message::HostNote(Msg::Discard));
        assert!(app.w.host_note.is_none());
        assert_eq!(note_of(&app, "web01").as_deref(), Some("text"));
    }

    /// Pictures of the note editor, to look at:
    /// `PATINA_SCREENS_DIR=<dir> cargo test host_note_shots -- --ignored`.
    #[test]
    #[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
    fn host_note_shots() {
        let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
        let note = "Primary web server of the shop.\n\n**Restart only after 22:00.**\n- runbook: [restart](https://wiki.example.org/web/restart)\n- ask `#ops` first";
        for (lang, name) in [(crate::i18n::Lang::En, "en"), (crate::i18n::Lang::De, "de")] {
            crate::i18n::set_language(lang);
            for (size, shape) in [
                (iced::Size::new(1000.0, 640.0), "wide"),
                (iced::Size::new(640.0, 360.0), "small"),
            ] {
                let dir_tmp = crate::test_dir::TempDir::sub("host-note-shot");
                let (mut app, _) = app_with_file(dir_tmp.path());
                crate::i18n::set_language(lang);
                app.w.window_width = size.width;
                app.w.window_height = size.height;
                app.w.host_note = Some(State::new("web-shop-01", note));
                crate::shots::shot(&app, size, &dir, &format!("note-{shape}-{name}"));
                type_into(&mut app, "\n- new line");
                let _ = app.update(Message::HostNote(Msg::Close));
                crate::shots::shot(&app, size, &dir, &format!("note-unsaved-{shape}-{name}"));
            }
        }
    }
}
