// SPDX-License-Identifier: GPL-3.0-or-later
//! Host notes beside their hosts: in the header row of a host pane and in the rows of the host
//! picker. The notes live in `hosts.toml` (see `hosts::lists`) and are edited in Settings →
//! Hosts & Broadcast (`settings_hosts.rs`). The application reads them at the start, takes the
//! ones the settings page saves, and reads them again whenever the host picker opens (so a note
//! edited by hand shows there).

use std::sync::Arc;

use iced::Task;

use crate::hosts::lists::{self, Notes};
use crate::windows::all_tabs_mut;
use crate::{App, Message};

/// The notes of `hosts.toml`; none without the file or when it cannot be read (the host
/// picker and the settings page report such a file).
pub fn read() -> Notes {
    lists::default_path()
        .and_then(|path| lists::load_file(&path).ok())
        .map(|file| Notes::new(&file.notes))
        .unwrap_or_default()
}

/// Reads the notes on a background thread; the application then shows them
/// (`Message::HostNotes`).
pub fn read_later() -> Task<Message> {
    Task::perform(crate::updater::blocking(read), |result| {
        Message::HostNotes(Arc::new(result.unwrap_or_default()))
    })
}

impl App {
    /// The note of `host`, for a new pane.
    pub(crate) fn note_for(&self, host: Option<&str>) -> Option<String> {
        host.and_then(|host| self.host_notes.get(host))
            .map(str::to_owned)
    }

    /// Shows `notes` instead of the ones shown so far: every host pane of every window gets
    /// its note (a header row that comes or goes resizes the terminal), an open host picker
    /// too.
    pub(crate) fn set_host_notes(&mut self, notes: &Notes) {
        if *self.host_notes == *notes {
            return;
        }
        let notes = Arc::new(notes.clone());
        self.host_notes = Arc::clone(&notes);
        let metrics = self.metrics;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            let (broadcast, maximised) = (tab.broadcast, tab.panes.maximized());
            for (handle, pane) in tab.panes.iter_mut() {
                let broadcasting = broadcast || maximised == Some(*handle);
                let note = pane
                    .host
                    .as_deref()
                    .and_then(|host| notes.get(host))
                    .map(str::to_owned);
                if note != pane.note {
                    let had_strip = pane.has_strip(broadcasting);
                    pane.note = note;
                    pane.strip_changed(had_strip, broadcasting, metrics);
                }
            }
        }
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            if let Some(picker) = &mut win.picker {
                picker.set_notes(Arc::clone(&notes));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::text_editor;
    use iced::Size;

    use super::*;
    use crate::hosts::{self, lists::HostNote};
    use crate::session::{GridSize, PaneId};
    use crate::{connection, grid_size, panename, settings_hosts, settings_ui, ViewEvent};

    fn app() -> App {
        App::with_shell(Some(crate::test_env::shell())).0
    }

    fn notes(entries: &[(&str, &str)]) -> Notes {
        let notes: Vec<HostNote> = entries
            .iter()
            .map(|(host, text)| HostNote {
                host: (*host).to_owned(),
                text: (*text).to_owned(),
            })
            .collect();
        Notes::new(&notes)
    }

    /// The focused pane, made a pane of `host` without a name (so only the note can bring its
    /// header row), drawn in `area`.
    fn host_pane(app: &mut App, host: &str, area: Size) -> PaneId {
        let id = app.focused().id;
        let pane = app.pane_mut(id).unwrap();
        pane.host = Some(host.to_owned());
        pane.name = None;
        let _ = app.update(Message::View(id, ViewEvent::Resized(area)));
        id
    }

    fn lines(app: &App, id: PaneId) -> usize {
        usize::from(app.any_pane(id).unwrap().session.window_size().num_lines)
    }

    #[test]
    fn a_note_brings_the_header_row_and_takes_it_away_again() {
        let mut app = app();
        let area = Size::new(800.0, 400.0);
        let id = host_pane(&mut app, "web01", area);
        let before = lines(&app, id);
        assert_eq!(before, grid_size(area, app.metrics).lines);
        assert!(!app.focused().has_strip(false));

        // The lookup ignores case; the row takes the terminal's room.
        app.set_host_notes(&notes(&[("WEB01", "Primary web server")]));
        assert_eq!(app.focused().note.as_deref(), Some("Primary web server"));
        assert!(app.focused().has_strip(false));
        let shrunk = Size::new(area.width, area.height - panename::strip_height());
        assert_eq!(lines(&app, id), grid_size(shrunk, app.metrics).lines);
        assert!(lines(&app, id) < before);
        let _ = app.view();
        // A long note is cut in the row (its tooltip has it all).
        let long = "x".repeat(100);
        app.set_host_notes(&notes(&[("web01", long.as_str())]));
        let _ = app.view();

        // Another note keeps the row; removing it gives the lines back.
        app.set_host_notes(&notes(&[("web01", "Backups at 3:00")]));
        assert_eq!(app.focused().note.as_deref(), Some("Backups at 3:00"));
        assert_eq!(lines(&app, id), grid_size(shrunk, app.metrics).lines);
        app.set_host_notes(&Notes::default());
        assert_eq!(app.focused().note, None);
        assert_eq!(lines(&app, id), before);
        assert_eq!(app.focused().area, area);
    }

    #[test]
    fn notes_reach_every_window_new_panes_and_the_picker() {
        let mut app = app();
        // The pane of a host in the first window, a shell in the second.
        let first = app.focused().id;
        app.pane_mut(first).unwrap().host = Some("db1".to_owned());
        let _ = app.open_window_for_test();
        assert!(app.w.locate(first).is_none());
        app.set_host_notes(&notes(&[("DB1", "the database")]));
        assert_eq!(
            app.any_pane(first).unwrap().note.as_deref(),
            Some("the database")
        );
        assert_eq!(app.focused().note, None);
        assert_eq!(app.note_for(Some("db1")).as_deref(), Some("the database"));
        assert_eq!(app.note_for(None), None);

        // A pane opened for the host (here waiting to connect) has the note from the start.
        let launch = connection::Launch {
            host: "db1".to_owned(),
            user: None,
            connect: hosts::Connect::Ssh,
        };
        let size = GridSize {
            columns: 40,
            lines: 10,
        };
        let pane = app.spawn_disconnected(size, launch, None).unwrap();
        assert_eq!(pane.note.as_deref(), Some("the database"));
        assert!(pane.has_strip(false));

        // The host picker shows the notes, also ones that change while it is open.
        let _ = app.open_picker(None);
        let shown = |app: &App| Arc::clone(app.w.picker.as_ref().unwrap().notes());
        assert!(Arc::ptr_eq(&shown(&app), &app.host_notes));
        app.set_host_notes(&notes(&[("db1", "again")]));
        assert!(Arc::ptr_eq(&shown(&app), &app.host_notes));
        assert_eq!(shown(&app).get("db1"), Some("again"));
        // The same notes again change nothing.
        let before = Arc::clone(&app.host_notes);
        app.set_host_notes(&notes(&[("db1", "again")]));
        assert!(Arc::ptr_eq(&before, &app.host_notes));
    }

    #[test]
    fn notes_saved_in_the_settings_show_at_once() {
        let mut app = app();
        let id = app.focused().id;
        app.pane_mut(id).unwrap().host = Some("web01".to_owned());
        app.open_settings();
        let dir = crate::test_dir::TempDir::new();
        let mut page = settings_hosts::State::with_paths(Some(dir.0.join("hosts.toml")), None);
        page.open(&app.settings);
        app.settings_dialog.as_mut().unwrap().hosts = page;
        let hosts_msg = |msg| Message::Settings(settings_ui::Message::Hosts(msg));
        let typed = text_editor::Edit::Paste(Arc::new("web01 the web server".to_owned()));
        let _ = app.update(hosts_msg(settings_hosts::Msg::NotesEdit(
            text_editor::Action::Edit(typed),
        )));
        assert_eq!(app.focused().note, None, "typed, not saved yet");
        let _ = app.update(hosts_msg(settings_hosts::Msg::NotesSave));
        assert_eq!(app.focused().note.as_deref(), Some("the web server"));
        assert_eq!(app.host_notes.get("WEB01"), Some("the web server"));
    }
}
