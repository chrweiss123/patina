// SPDX-License-Identifier: GPL-3.0-or-later
//! The comfort features in the application: the shortcut overview (`keyhelp.rs`), reopening
//! closed tabs and panes (`reopen.rs`) and saving or opening the scrollback
//! (`scrollback_io.rs`). The glue between those pure modules and the panes, the palette and
//! the keys.

use std::io::Write;
use std::path::PathBuf;

use crate::session::Shell;
use iced::keyboard::Modifiers;
use iced::widget::pane_grid::{self, Axis};
use iced::Task;

use crate::bookmarks::{self, Toggled};
use crate::i18n::{fill, tr};
use crate::keymap::Action;
use crate::palette_entries::{self, Command, Kind};
use crate::session::PaneId;
use crate::{clock, envpath, keyhelp, palette, panename, recorder, reopen, updater};
use crate::{printable, reason_text, scrollback_io, session_state};
use crate::{App, Message, Pane};

/// What a viewer pane of `open_text_in_pane` shows (for its notices).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Viewed {
    Scrollback,
    /// An evidence log (a copy of it, never the file itself).
    Log,
}

/// A full-screen program (vim, less, mc) has the pane's screen: it has no scrollback then.
fn in_full_screen(pane: &Pane) -> bool {
    pane.session
        .mode()
        .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
}

/// Writes the scrollback `text` into a new file `name` in `folder` (see
/// `recorder::write_new_file`); the error as the recorder's reason.
fn write_scrollback(folder: &std::path::Path, name: &str, text: &str) -> Result<PathBuf, String> {
    recorder::write_new_file(folder, name, text, false).map_err(|err| {
        log::warn!("could not save or open the scrollback: {}", err.kind());
        recorder::reason_of(&err)
    })
}

impl App {
    /// Whether the shortcut of a comfort action applies now (`shortcut_applies`); `None` for
    /// the other actions. One that does not apply leaves the key to the program as before.
    pub(crate) fn comfort_applies(&self, action: Action) -> Option<bool> {
        match action {
            Action::ShowShortcuts | Action::ReopenClosed => Some(true),
            Action::ToggleBookmark => Some(!self.focused_in_full_screen()),
            Action::PrevBookmark | Action::NextBookmark => {
                Some(!self.focused_in_full_screen() && self.focused_has_bookmarks())
            }
            _ => None,
        }
    }

    /// Whether a key that the keymap gives to `action` is taken by it (`key_action`): the
    /// overview's F1 stays with a full-screen program (mc, htop and vim have their help there).
    pub(crate) fn comfort_key_applies(&self, action: Action, modifiers: Modifiers) -> bool {
        action != Action::ShowShortcuts
            || !keyhelp::yields_to_programs(modifiers)
            || !self.focused_in_full_screen()
    }

    /// A full-screen program (vim, less, mc) has the focused pane's screen.
    fn focused_in_full_screen(&self) -> bool {
        in_full_screen(self.focused())
    }

    /// Whether the focused pane has a bookmark left in its scrollback (brought up to date
    /// first: when the last one has left the history, the key goes to the program).
    fn focused_has_bookmarks(&self) -> bool {
        let pane = self.focused();
        let term = pane.session.term.lock();
        let Ok(mut marks) = pane.bookmarks.try_borrow_mut() else {
            return false;
        };
        marks.any_left(&term)
    }

    /// The comfort actions, from a shortcut, the palette or the overview.
    pub(crate) fn run_comfort_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::ShowShortcuts => self.toggle_shortcuts(),
            Action::ReopenClosed => self.reopen(None),
            Action::ToggleBookmark => self.toggle_bookmark(),
            Action::PrevBookmark => self.jump_bookmark(false),
            Action::NextBookmark => self.jump_bookmark(true),
            _ => Task::none(),
        }
    }

    /// The palette commands of the comfort features.
    pub(crate) fn run_comfort_command(&mut self, command: Command) -> Task<Message> {
        match command {
            Command::Reopen(seq) => self.reopen(Some(seq)),
            Command::SaveScrollback => self.save_scrollback(self.focused().id),
            Command::ViewScrollback => self.view_scrollback(self.focused().id),
            Command::ResetTerminal => self.reset_terminal(self.focused().id),
            Command::JumpBookmark(id) => self.jump_to_bookmark(id),
            Command::ClearBookmarks => {
                let pane = self.focused();
                pane.bookmarks.borrow_mut().clear();
                pane.cache.clear();
                Task::none()
            }
            Command::ShowBookmarks => self.open_palette(Some(Kind::Bookmark)),
            _ => Task::none(),
        }
    }

    /// What the palette offers of the comfort features.
    pub(crate) fn comfort_info(&self) -> palette_entries::ComfortInfo {
        let scrollback = !self.focused_in_full_screen();
        let pane = self.focused();
        let bookmarks = {
            let term = pane.session.term.lock();
            pane.bookmarks.borrow_mut().infos(&term)
        };
        palette_entries::ComfortInfo {
            closed: self.closed.infos(),
            bookmarks,
            scrollback,
            viewer: scrollback.then(|| self.view_env.viewer_name()).flatten(),
        }
    }

    // ---------------------------------------------------------------------------------------
    // Shortcut overview
    // ---------------------------------------------------------------------------------------

    /// Opens the overview of the shortcuts, or closes it when it is open. An open palette
    /// gives way to it.
    fn toggle_shortcuts(&mut self) -> Task<Message> {
        if self
            .w
            .palette
            .as_ref()
            .is_some_and(|state| state.only() == Some(Kind::Shortcut))
        {
            self.w.palette = None;
            return Task::none();
        }
        // In the keymap's order: the list is a reference.
        self.open_palette_list(keyhelp::entries(&self.keymap), Kind::Shortcut)
    }

    /// Opens the palette with `entries` alone, all of kind `kind`, in their order (no
    /// "recently used" first).
    pub(crate) fn open_palette_list(
        &mut self,
        entries: Vec<palette_entries::PaletteEntry>,
        kind: Kind,
    ) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.all_search = None;
        self.w.input_line_focused = false;
        let visible =
            palette::visible_rows(iced::Size::new(self.w.window_width, self.w.window_height));
        let state =
            palette::State::open_with_kind(entries, &palette::Mru::default(), visible, kind);
        let focus = iced::widget::operation::focus(state.input_id.clone());
        self.w.palette = Some(state);
        focus
    }

    // ---------------------------------------------------------------------------------------
    // Reopen closed tabs and panes
    // ---------------------------------------------------------------------------------------

    /// Whether a pane about to be closed is worth remembering (see `reopen::worth_keeping`).
    fn pane_worth_keeping(&self, pane: &Pane) -> bool {
        // A tmux pane is tmux's to keep (Reconnect brings it back).
        !self.closed.muted
            && pane.tmux.is_none()
            && !self.share.is_view(pane.id)
            && !self.remote_shells_shows(pane.id)
            && reopen::worth_keeping(
                pane.launch.is_some(),
                pane.launched,
                pane.session.exit().is_some(),
            )
    }

    /// How a closed pane is listed: its name, host, title or folder.
    fn closed_pane_label(pane: &Pane) -> String {
        pane.name
            .clone()
            .or_else(|| pane.host.clone())
            .or_else(|| (!pane.title.is_empty()).then(|| pane.title.clone()))
            .or_else(|| {
                pane.session
                    .working_directory()
                    .and_then(|dir| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
            })
            .unwrap_or_else(|| tr("Pane").to_owned())
    }

    /// Remembers pane `handle` of tab `index` right before the user closes it (its folder is
    /// read while its shell still runs).
    pub(crate) fn remember_pane(&mut self, index: usize, handle: pane_grid::Pane) {
        let Some(pane) = self.w.tabs.get(index).and_then(|tab| tab.panes.get(handle)) else {
            return;
        };
        if !self.pane_worth_keeping(pane) {
            return;
        }
        let label = Self::closed_pane_label(pane);
        let snap = Self::pane_snap(pane);
        self.closed.push(reopen::What::Pane(snap), label);
    }

    /// Remembers tab `index` right before it is closed, if a pane of it is worth it. Like a
    /// copy of a tab it leaves its host group (and the group's "name (1/2)").
    pub(crate) fn remember_tab(&mut self, index: usize) {
        let Some(tab) = self.w.tabs.get(index) else {
            return;
        };
        if !tab
            .panes
            .iter()
            .any(|(_, pane)| self.pane_worth_keeping(pane))
        {
            return;
        }
        let mut snap = Self::tab_snap(tab);
        if snap.group.take().is_some() {
            snap.title = None;
        }
        let label = Self::tab_label(tab, self.settings.extras.tab_name_from_host);
        self.closed.push(reopen::What::Tab(snap), label);
    }

    /// Closes a pane whose process ended by itself: it is not offered to be reopened. A
    /// scrollback viewer's temporary file goes with it (see `TempFile::viewer_ended`).
    pub(crate) fn close_ended_pane(
        &mut self,
        index: usize,
        handle: pane_grid::Pane,
    ) -> Task<Message> {
        if let Some(file) = self
            .w
            .tabs
            .get_mut(index)
            .and_then(|tab| tab.panes.get_mut(handle))
            .and_then(|pane| pane.view_file.as_mut())
        {
            file.viewer_ended();
        }
        self.closed.muted = true;
        let task = self.close_pane_at(index, handle);
        self.closed.muted = false;
        task
    }

    /// Opens the closed tab or pane `seq` again (`None`: the most recent one). A tab comes back
    /// at the end (pinned ones among the pinned) and is shown; a pane is split beside the
    /// focused one. Host panes come back disconnected.
    fn reopen(&mut self, seq: Option<u64>) -> Task<Message> {
        let closed = match seq {
            Some(seq) => self.closed.take(seq),
            None => self.closed.take_newest(),
        };
        let Some(closed) = closed else {
            self.show_toast(tr("Nothing to reopen.").to_owned());
            return Task::none();
        };
        let opened = match closed.what {
            reopen::What::Tab(tab) => self.reopen_tab(tab),
            reopen::What::Pane(pane) => self.reopen_pane(pane),
        };
        if opened {
            log::info!("a closed tab or pane was opened again");
        } else {
            self.add_notice(tr("The closed tab or pane could not be opened again.").to_owned());
        }
        Task::none()
    }

    fn reopen_tab(&mut self, tab: session_state::TabSnap) -> bool {
        let Some((first, _)) = self.append_snapshot(&session_state::Snapshot::new(0, vec![tab]))
        else {
            return false;
        };
        let id = self.w.tabs[first].id;
        self.pinned_first();
        if let Some(index) = self.tab_index(id) {
            self.select_tab(index);
        }
        true
    }

    fn reopen_pane(&mut self, leaf: session_state::PaneSnap) -> bool {
        let size = crate::grid_size_of(&self.focused().session);
        let Some(pane) = self.spawn_from_snap(size, leaf, envpath::home()) else {
            return false;
        };
        self.split_in(Axis::Vertical, pane);
        true
    }

    // ---------------------------------------------------------------------------------------
    // Saving and opening the scrollback
    // ---------------------------------------------------------------------------------------

    /// The recording folder, created and made private, for everything that writes files there
    /// (recordings, saved scrollback and command output). The notices about the setting and
    /// the folder are given here. `Err(None)`: there is no folder (a notice said so);
    /// `Err(Some(err))`: it cannot be used, the caller says why in its own words.
    pub(crate) fn recording_folder_checked(&mut self) -> Result<PathBuf, Option<std::io::Error>> {
        let (folder, problem) =
            recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env);
        if let Some(recorder::FolderProblem::NotAbsolute(setting)) = problem {
            self.add_notice(fill(
                tr("The recording folder {folder} is not an absolute path; the default folder is used."),
                &[("folder", &printable(&setting))],
            ));
        }
        let Some(folder) = folder else {
            self.add_notice(
                tr("No folder for recordings could be found (no home folder).").to_owned(),
            );
            return Err(None);
        };
        match recorder::prepare_folder(&folder) {
            Ok(true) => self.add_notice(fill(
                tr("Other users had access to the recording folder {folder}; it is private now (mode 700)."),
                &[(
                    "folder",
                    &printable(&recorder::display_path(
                        &folder,
                        self.recording_env.home.as_deref(),
                    )),
                )],
            )),
            Ok(false) => {}
            Err(err) => return Err(Some(err)),
        }
        Ok(folder)
    }

    /// Says that saving (`save`) or opening the scrollback failed, and why (never a path).
    fn scrollback_failed(&mut self, err: &std::io::Error, save: bool) {
        log::warn!("could not save or open the scrollback: {}", err.kind());
        self.scrollback_failed_because(&recorder::reason_of(err), save);
    }

    /// The notice of `scrollback_failed` for the recorder's `reason`.
    fn scrollback_failed_because(&mut self, reason: &str, save: bool) {
        let reason = reason_text(reason);
        let template = if save {
            tr("Could not save the scrollback: {reason}")
        } else {
            tr("Could not open the scrollback: {reason}")
        };
        self.add_notice(fill(template, &[("reason", &reason)]));
    }

    /// The scrollback of pane `id` as text, or `None` (with a notice) while a full-screen
    /// program has its screen.
    pub(crate) fn scrollback_of(&mut self, id: PaneId) -> Option<(String, bool)> {
        let pane = self.pane_by_id(id)?;
        if in_full_screen(pane) {
            self.add_notice(
                tr("A full-screen program is open; leave it to save or open the scrollback.")
                    .to_owned(),
            );
            return None;
        }
        let term = pane.session.term.lock();
        Some(scrollback_io::scrollback_text(
            &term,
            scrollback_io::MAX_TEXT_BYTES,
        ))
    }

    /// Saves the scrollback of pane `id` as a new text file in the recording folder, written in
    /// the background (`Message::ScrollbackSaved`). The end of the process waits for it from
    /// now on, also before the background work has started (`recorder::Running`).
    fn save_scrollback(&mut self, id: PaneId) -> Task<Message> {
        let Some((folder, name, text, cut)) = self.scrollback_save(id) else {
            return Task::none();
        };
        let running = recorder::Running::new();
        Task::perform(
            updater::blocking(move || {
                let _running = running;
                write_scrollback(&folder, &name, &text)
            }),
            move |result| Message::ScrollbackSaved(result.and_then(|saved| saved), cut),
        )
    }

    /// Folder, file name, text and whether the text was cut, for saving the scrollback of pane
    /// `id` (notices say what is wrong); `None` when there is nothing to save or no usable folder.
    fn scrollback_save(&mut self, id: PaneId) -> Option<(PathBuf, String, String, bool)> {
        let label = self.pane_by_id(id)?.file_label();
        let (text, cut) = self.scrollback_of(id)?;
        let folder = match self.recording_folder_checked() {
            Ok(folder) => folder,
            Err(err) => {
                if let Some(err) = err {
                    self.scrollback_failed(&err, true);
                }
                return None;
            }
        };
        let name = recorder::stamped_name(&label, Some("scrollback"), "txt", clock::now_secs());
        Some((folder, name, text, cut))
    }

    /// The scrollback file was written (its path; `cut`: only the newest 64 MB), or why not.
    pub(crate) fn scrollback_saved(&mut self, result: Result<PathBuf, String>, cut: bool) {
        let path = match result {
            Ok(path) => path,
            Err(reason) => {
                self.scrollback_failed_because(&reason, true);
                return;
            }
        };
        let shown = printable(&recorder::display_path(
            &path,
            self.recording_env.home.as_deref(),
        ));
        let mut notice = fill(
            tr("Scrollback saved to {path} — it may contain sensitive data."),
            &[("path", &shown)],
        );
        if cut {
            notice.push(' ');
            notice.push_str(tr("Only the newest 64 MB of the scrollback were saved."));
        }
        self.add_notice(notice);
        // No file name: it contains the pane's label, which can be `user@host`.
        log::info!("scrollback saved");
    }

    /// "Reset terminal" for pane `id`: mouse and focus reports, the hidden cursor and the
    /// alternate screen a program left behind go, the keys and paste modes are the shell's
    /// again, and the header looks at the prompt anew (see `shell_modes.rs`).
    pub(crate) fn reset_terminal(&mut self, id: PaneId) -> Task<Message> {
        let Some((index, handle)) = self.locate(id) else {
            return Task::none();
        };
        let maximised = self.w.tabs[index].panes.maximized() == Some(handle);
        let metrics = self.metrics;
        if let Some(pane) = self.w.tabs[index].panes.get_mut(handle) {
            pane.reset_terminal(maximised, metrics);
        }
        Task::none()
    }

    /// Opens the scrollback of pane `id` in a new pane beside it: `$EDITOR` (else `less`) with a
    /// temporary copy (mode 0600 in a private folder), deleted when that pane goes.
    fn view_scrollback(&mut self, id: PaneId) -> Task<Message> {
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        let label = Self::closed_pane_label(pane);
        let Some((text, _)) = self.scrollback_of(id) else {
            return Task::none();
        };
        let name = fill(tr("Scrollback: {name}"), &[("name", &label)]);
        if self.open_text_in_pane(id, &name, &text, Viewed::Scrollback, None) {
            log::info!("scrollback opened in a new pane");
        }
        Task::none()
    }

    /// Opens `text` in a new pane named `name` beside pane `near`: `$EDITOR` (else `less`) with
    /// a temporary copy (mode 0600 in a private folder), deleted when that pane goes, at line
    /// `line` where the viewer takes `+<line>`. Problems become notices (`what` says what was
    /// opened); `false` then.
    pub(crate) fn open_text_in_pane(
        &mut self,
        near: PaneId,
        name: &str,
        text: &str,
        what: Viewed,
        line: Option<usize>,
    ) -> bool {
        let Some(pane) = self.pane_by_id(near) else {
            return false;
        };
        let cwd = pane.session.working_directory();
        let size = crate::grid_size_of(&pane.session);
        let Some(dir) = self.view_env.temp_dir() else {
            self.add_notice(
                tr("No private folder for the temporary file could be found.").to_owned(),
            );
            return false;
        };
        if !self.view_swept {
            self.view_swept = true;
            scrollback_io::sweep(&dir, scrollback_io::SWEEP_AGE);
        }
        let (mut file, path) =
            match recorder::create_file(&dir, &scrollback_io::view_name(clock::now_secs())) {
                Ok(created) => created,
                Err(err) => {
                    self.view_failed(&err, what);
                    return false;
                }
            };
        // From here on the file goes with `temp` (also on every way out below).
        let temp = scrollback_io::TempFile::new(path, &self.view_env.pending);
        if let Err(err) = file.write_all(text.as_bytes()) {
            self.view_failed(&err, what);
            return false;
        }
        drop(file);
        let Some((program, mut args)) = scrollback_io::viewer_argv(
            self.view_env.editor.as_deref(),
            self.view_env.path.as_deref(),
            temp.path(),
        ) else {
            self.add_notice(tr("Neither $EDITOR nor less could be found.").to_owned());
            return false;
        };
        if let Some(arg) = line.and_then(|line| scrollback_io::line_arg(&program, line)) {
            args.insert(args.len() - 1, arg);
        }
        // Started directly with the file as its last argument, never through a shell.
        let Some(mut viewer) = self.spawn_pane_with(size, cwd, Some(Shell::new(program, args)))
        else {
            self.add_notice(
                match what {
                    Viewed::Scrollback => tr("The scrollback viewer could not be started."),
                    Viewed::Log => tr("The log viewer could not be started."),
                }
                .to_owned(),
            );
            return false;
        };
        viewer.launched = true;
        viewer.name = panename::sanitize_name(name);
        viewer.view_file = Some(temp);
        self.split_in(Axis::Vertical, viewer);
        true
    }

    /// The notice when the temporary copy for a viewer could not be written.
    fn view_failed(&mut self, err: &std::io::Error, what: Viewed) {
        match what {
            Viewed::Scrollback => self.scrollback_failed(err, false),
            Viewed::Log => {
                log::warn!("could not open an evidence log: {}", err.kind());
                self.add_notice(fill(
                    tr("Could not read the log: {reason}"),
                    &[("reason", &reason_text(&recorder::reason_of(err)))],
                ));
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Bookmarks
    // ---------------------------------------------------------------------------------------

    /// Sets a bookmark on the line of the focused pane where the selection starts (else the
    /// first visible row when scrolled back, else the cursor's row), or removes the one there.
    fn toggle_bookmark(&mut self) -> Task<Message> {
        self.toggle_bookmark_at(self.focused().id, None)
    }

    /// Sets or removes a bookmark in pane `id`: on grid line `line` (the context menu's clicked
    /// row), else as `toggle_bookmark` does.
    pub(crate) fn toggle_bookmark_at(&mut self, id: PaneId, line: Option<i32>) -> Task<Message> {
        let cap = self.fx.options.scrollback_lines;
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        if in_full_screen(pane) {
            return Task::none();
        }
        let toggled = {
            let term = pane.session.term.lock();
            let mut marks = pane.bookmarks.borrow_mut();
            marks.set_scrollback(cap);
            marks.toggle(
                &term,
                line.unwrap_or_else(|| bookmarks::line_to_mark(&term)),
            )
        };
        pane.cache.clear();
        match toggled {
            Toggled::Added => self.show_toast(tr("Bookmark set.").to_owned()),
            Toggled::Removed => self.show_toast(tr("Bookmark removed.").to_owned()),
            Toggled::Full => {
                self.add_notice(tr("A pane keeps at most 100 bookmarks.").to_owned());
            }
            Toggled::Off => {
                self.add_notice(
                    tr("Bookmarks need a scrollback (Settings → Terminal).").to_owned(),
                );
            }
        }
        Task::none()
    }

    /// Scrolls the focused pane to its previous or next bookmark.
    fn jump_bookmark(&mut self, forward: bool) -> Task<Message> {
        let pane = self.focused();
        let moved = {
            let mut term = pane.session.term.lock();
            pane.bookmarks.borrow_mut().jump(&mut term, forward)
        };
        if moved {
            pane.cache.clear();
        }
        Task::none()
    }

    /// Scrolls the focused pane to bookmark `id` (picked in the palette).
    fn jump_to_bookmark(&mut self, id: u64) -> Task<Message> {
        let pane = self.focused();
        let found = {
            let mut term = pane.session.term.lock();
            pane.bookmarks.borrow_mut().jump_to(&mut term, id)
        };
        pane.cache.clear();
        if !found {
            self.show_toast(tr("The bookmark has left the scrollback.").to_owned());
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::pane_grid;

    use crate::keymap::Action;
    use crate::palette_entries::{Command, Kind};
    use crate::session_state::TabColor;
    use crate::{App, Message};

    fn app() -> App {
        crate::test_env::app()
    }

    fn press(app: &mut App, key: Key, modified: Key, modifiers: Modifiers) {
        let _ = app.update(Message::Key(iced::keyboard::Event::KeyPressed {
            key,
            modified_key: modified,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }));
    }

    fn overview_open(app: &App) -> bool {
        app.w
            .palette
            .as_ref()
            .is_some_and(|state| state.only() == Some(Kind::Shortcut))
    }

    #[test]
    fn f1_and_ctrl_shift_question_mark_open_the_overview() {
        let mut app = app();
        let f1 = || Key::Named(Named::F1);
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(overview_open(&app));
        let state = app.w.palette.as_ref().unwrap();
        assert!((0..20).all(|i| state
            .entry_at(i)
            .is_none_or(|entry| entry.kind == Kind::Shortcut)));
        // F1 again closes it.
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(app.w.palette.is_none());
        // Ctrl+Shift+? on a US ("/") and a German ("ß") keyboard.
        let cs = Modifiers::CTRL | Modifiers::SHIFT;
        for base in ["/", "ß"] {
            press(
                &mut app,
                Key::Character(base.into()),
                Key::Character("?".into()),
                cs,
            );
            assert!(overview_open(&app), "{base}");
            app.w.palette = None;
        }
        // The full palette gives way to the overview.
        let _ = app.run_action(Action::CommandPalette);
        assert!(app.w.palette.is_some() && !overview_open(&app));
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(overview_open(&app));
        app.w.palette = None;
        // A full-screen program keeps F1; Ctrl+Shift+? still opens the overview.
        crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1049h");
        assert_eq!(
            app.key_action(&f1(), Modifiers::empty(), None),
            None,
            "F1 goes to the program"
        );
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(app.w.palette.is_none());
        press(
            &mut app,
            Key::Character("/".into()),
            Key::Character("?".into()),
            cs,
        );
        assert!(overview_open(&app));
    }

    #[test]
    fn enter_on_a_fixed_key_keeps_the_overview_open_and_nothing_is_recent() {
        let mut app = app();
        let _ = app.run_action(Action::ShowShortcuts);
        let fixed = {
            let state = app.w.palette.as_ref().unwrap();
            (0..200)
                .find(|i| {
                    state
                        .entry_at(*i)
                        .is_some_and(|entry| entry.command == Command::Noop)
                })
                .expect("a row that does nothing")
        };
        let _ = app.palette_run(fixed);
        assert!(overview_open(&app), "still open");
        // A runnable row runs its action (zoom) and is not remembered as recent.
        let zoom = {
            let state = app.w.palette.as_ref().unwrap();
            (0..200)
                .find(|i| {
                    state
                        .entry_at(*i)
                        .is_some_and(|entry| entry.command == Command::Action(Action::ZoomIn))
                })
                .expect("zoom in")
        };
        let size = app.settings.appearance.font_size;
        let _ = app.palette_run(zoom);
        assert!(app.w.palette.is_none());
        assert!(app.settings.appearance.font_size > size);
        assert!(app
            .palette_mru
            .ids()
            .iter()
            .all(|id| !id.starts_with("shortcut:")));
    }

    fn tab_panes(app: &App) -> usize {
        app.tab().panes.len()
    }

    #[test]
    fn a_closed_tab_comes_back_with_its_name_colour_and_panes() {
        let mut app = app();
        app.new_tab();
        app.split_focused(pane_grid::Axis::Vertical);
        app.tab_mut().name = Some("logs".into());
        app.tab_mut().color = Some(TabColor::Copper);
        let tabs = app.w.tabs.len();
        let _ = app.run_action(Action::CloseTab);
        assert_eq!(app.w.tabs.len(), tabs - 1);
        assert!(!app.closed.is_empty());
        let infos = app.closed.infos();
        assert_eq!(infos[0].title, "logs");
        // The palette offers it, and the action shows up.
        let entries = crate::palette_entries::build(&app.palette_snapshot());
        assert!(entries
            .iter()
            .any(|entry| entry.command == Command::Reopen(infos[0].seq)));
        assert!(entries
            .iter()
            .any(|entry| entry.command == Command::Action(Action::ReopenClosed)));
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(app.w.tabs.len(), tabs);
        assert_eq!(app.tab().name.as_deref(), Some("logs"));
        assert_eq!(app.tab().color, Some(TabColor::Copper));
        assert_eq!(tab_panes(&app), 2);
        assert!(app.closed.is_empty());
        // Nothing left: a short hint, nothing opens.
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(app.w.tabs.len(), tabs);
        assert!(app.w.toast.is_some());
    }

    #[test]
    fn a_closed_host_pane_comes_back_disconnected() {
        let mut app = app();
        let launch = crate::connection::Launch {
            host: "web01".into(),
            user: Some("deploy".into()),
            connect: crate::hosts::Connect::Ssh,
        };
        let size = crate::grid_size_of(&app.focused().session);
        let pane = app.spawn_disconnected(size, launch, None).unwrap();
        app.split_in(pane_grid::Axis::Vertical, pane);
        assert_eq!(tab_panes(&app), 2);
        let _ = app.close_pane(app.tab().focus);
        assert_eq!(tab_panes(&app), 1);
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(tab_panes(&app), 2);
        let pane = app.focused();
        assert_eq!(pane.status, crate::connection::Status::Disconnected);
        let launch = pane.launch.as_ref().expect("a host pane");
        assert_eq!(
            (launch.host.as_str(), launch.user.as_deref()),
            ("web01", Some("deploy"))
        );
        assert!(!pane.session.has_process(), "nothing connects by itself");
    }

    #[test]
    fn only_what_the_user_closed_is_remembered() {
        let mut app = app();
        app.split_focused(pane_grid::Axis::Vertical);
        let ended = app.focused().id;
        // A shell that ended by itself (`exit`) closes, but is not offered again.
        let _ = app.update(Message::Term(ended, crate::TermEvent::Exit(Some(0))));
        assert_eq!(tab_panes(&app), 1);
        assert!(app.closed.is_empty());
        // One the user closes is; it comes back beside the focused pane.
        app.split_focused(pane_grid::Axis::Vertical);
        app.focused_mut().name = Some("build".into());
        let _ = app.run_action(Action::ClosePane);
        assert_eq!(app.closed.infos()[0].title, "build");
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(tab_panes(&app), 2);
        assert_eq!(app.focused().name.as_deref(), Some("build"));
    }

    #[test]
    fn the_last_ten_are_listed_newest_first_and_one_can_be_picked() {
        let mut app = app();
        for n in 0..11 {
            app.split_focused(pane_grid::Axis::Vertical);
            app.focused_mut().name = Some(format!("p{n}"));
            let _ = app.run_action(Action::ClosePane);
        }
        let infos = app.closed.infos();
        assert_eq!(infos.len(), crate::reopen::MAX_CLOSED);
        assert_eq!(infos[0].title, "p10");
        // Picking one from the palette reopens that one and leaves the "recent" list alone.
        let _ = app.run_action(Action::CommandPalette);
        let index = {
            let state = app.w.palette.as_ref().unwrap();
            (0..300)
                .find(|i| {
                    state
                        .entry_at(*i)
                        .is_some_and(|entry| entry.command == Command::Reopen(infos[3].seq))
                })
                .expect("listed")
        };
        let _ = app.palette_run(index);
        assert_eq!(app.focused().name.as_deref(), Some("p7"));
        assert_eq!(app.closed.infos().len(), crate::reopen::MAX_CLOSED - 1);
        assert!(app
            .palette_mru
            .ids()
            .iter()
            .all(|id| !id.starts_with("reopen:")));
    }

    #[test]
    fn a_reopened_group_tab_is_a_plain_tab() {
        let mut app = app();
        app.new_tab();
        app.tab_mut().group = Some(crate::group::GroupTag {
            id: 7,
            name: "DNS".into(),
        });
        app.tab_mut().title = Some("DNS (1/2)".into());
        let _ = app.run_action(Action::CloseTab);
        let _ = app.run_action(Action::ReopenClosed);
        assert!(app.tab().group.is_none());
        assert!(app.tab().title.is_none());
    }

    /// An app whose pane prints nothing (the test decides what is on the screen), with its
    /// recordings and temporary files below `dir`.
    fn quiet_app(dir: &std::path::Path) -> App {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.recording_env = crate::recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        app.view_env = crate::scrollback_io::ViewEnv {
            state: Some(dir.join("state")),
            ..Default::default()
        };
        app
    }

    /// The files below `dir` whose name contains `part`.
    fn files_named(dir: &std::path::Path, part: &str) -> Vec<std::path::PathBuf> {
        let mut found = Vec::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(next) = todo.pop() {
            for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    todo.push(path);
                } else if entry.file_name().to_string_lossy().contains(part) {
                    found.push(path);
                }
            }
        }
        found
    }

    fn mode_of(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_scrollback_is_saved_as_a_private_text_file_but_not_from_a_full_screen_program() {
        let dir = crate::test_dir::TempDir::sub("save-scrollback");
        let mut app = quiet_app(&dir);
        app.focused_mut().name = Some("build".into());
        crate::blocks::tests::feed_session(&app.focused().session, "first line\r\nsecond line\r\n");
        // The file is written in the background: the command only hands out that work. Until
        // that is done, the end of the process waits for it.
        let task = app.run_comfort_command(Command::SaveScrollback);
        assert_eq!(task.units(), 1);
        assert!(!crate::recorder::wait_for_writers(
            std::time::Duration::from_millis(20)
        ));
        drop(task);
        assert!(files_named(&dir, "-scrollback-").is_empty());
        // What the background task does.
        let (folder, name, text, cut) = app
            .scrollback_save(app.focused().id)
            .expect("something to save");
        assert!(!cut);
        app.scrollback_saved(super::write_scrollback(&folder, &name, &text), cut);
        let files = files_named(&dir, "-scrollback-");
        assert_eq!(files.len(), 1, "{:?}", app.notices);
        let file = &files[0];
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("build-scrollback-"), "{name}");
        assert!(name.ends_with(".txt"), "{name}");
        assert_eq!(mode_of(file), 0o600);
        let text = std::fs::read_to_string(file).unwrap();
        assert!(text.starts_with("first line\nsecond line"), "{text:?}");
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("Scrollback saved to ")));
        // A failed write says why (never a path).
        app.scrollback_saved(Err("the disk is full".to_owned()), false);
        assert_eq!(
            app.notices.last().map(String::as_str),
            Some("Could not save the scrollback: the disk is full")
        );
        // A full-screen program has the screen: a notice, no file.
        crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1049h");
        app.notices.clear();
        let _ = app.run_comfort_command(Command::SaveScrollback);
        assert_eq!(files_named(&dir, "-scrollback-").len(), 1);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("A full-screen program is open")));
        // The palette offers neither entry then.
        assert!(!app.comfort_info().scrollback);
    }

    /// What a program cut off in the middle leaves behind (an ssh connection ended with `~.`
    /// while a full-screen program ran on the far side).
    const LEFT_BEHIND: &str =
        "\x1b[?1049h\x1b[?1000h\x1b[?1003h\x1b[?1006h\x1b[?1004h\x1b[?25l\x1b[?1h\x1b=\x1b[>1u";

    fn assert_clean(mode: alacritty_terminal::term::TermMode) {
        use alacritty_terminal::term::TermMode;
        assert!(
            !mode.intersects(
                TermMode::ALT_SCREEN
                    | TermMode::MOUSE_MODE
                    | TermMode::SGR_MOUSE
                    | TermMode::FOCUS_IN_OUT
                    | TermMode::APP_CURSOR
                    | TermMode::APP_KEYPAD
                    | TermMode::KITTY_KEYBOARD_PROTOCOL
            ),
            "{mode:?}"
        );
        assert!(mode.contains(TermMode::SHOW_CURSOR), "{mode:?}");
    }

    #[test]
    fn reset_terminal_from_the_menu_and_the_palette_takes_back_a_programs_modes() {
        let dir = crate::test_dir::TempDir::sub("reset-terminal");
        let mut app = quiet_app(&dir);
        let mode = |app: &App| *app.focused().session.term.lock().mode();
        crate::blocks::tests::feed_session(&app.focused().session, LEFT_BEHIND);
        assert!(crate::blocks::program_has_mouse(
            &*app.focused().session.term.lock()
        ));
        let _ = app.run_comfort_command(Command::ResetTerminal);
        assert_clean(mode(&app));
        crate::blocks::tests::feed_session(&app.focused().session, LEFT_BEHIND);
        let id = app.focused().id;
        let _ = app.update(Message::Menu(crate::menu::Message::ResetTerminal(id)));
        assert_clean(mode(&app));
        // The palette offers it; the pane's context menu too.
        assert!(crate::palette_entries::build(&app.palette_snapshot())
            .iter()
            .any(|entry| entry.id == "terminal:reset" && entry.command == Command::ResetTerminal));
        let menu = App::pane_menu(app.focused(), iced::Point::ORIGIN, None, None, None);
        assert_eq!(menu.reset, Some(id));
        assert!(crate::menu::extras(&menu)
            .iter()
            .any(|extra| extra.label == "Reset terminal"));
    }

    #[test]
    fn an_ended_program_leaves_no_modes_and_an_ended_ssh_no_header() {
        // A fake `ssh`: bash renamed, so the command line reads `ssh -c … db01` and nothing
        // connects anywhere. (Not a link to `sleep`: a multi-call coreutils refuses that name.)
        let dir = crate::test_dir::TempDir::sub("ended-ssh");
        std::fs::create_dir_all(&dir.0).unwrap();
        let ssh = dir.join("fake-ssh");
        std::fs::write(
            &ssh,
            "#!/usr/bin/env bash\nexec -a ssh bash -c 'read -r -t \"$1\" _' db01 \"$1\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let mut app = crate::test_env::app();
        app.settings.terminal.highlight_user_host = true;
        let handle = app.tab().focus;
        let session_ready = |app: &App| app.focused().session.foreground_command().is_some();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < end && !session_ready(&app) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // A remote prompt, the modes, then the connection; back at the shell a line of its own.
        let line = format!(
            "printf '\\033[?1000h\\033[?1006h\\033[?1004h\\033[?25lroot@db01:~# '; {} 2; echo back-home\n",
            ssh.display()
        );
        app.focused().session.write(line.into_bytes());
        let (mut seen_ssh, mut seen_label) = (false, false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            assert!(
                std::time::Instant::now() < end,
                "timed out: {}",
                app.focused().session.visible_text()
            );
            let _ = app.pane_wakeup(app.w.active, handle);
            let pane = app.focused();
            seen_ssh |= pane.foreground == Some(true);
            seen_label |= pane
                .prompt
                .current()
                .is_some_and(|identity| identity.host == "db01");
            if seen_ssh && pane.foreground.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(seen_label, "the remote prompt was shown in the header");
        let pane = app.focused();
        assert!(
            pane.prompt.header("", false).is_none(),
            "the remote user@host left the header"
        );
        let mode = *pane.session.term.lock().mode();
        assert!(!crate::blocks::program_has_mouse(
            &*pane.session.term.lock()
        ));
        assert!(
            !mode.contains(alacritty_terminal::term::TermMode::FOCUS_IN_OUT),
            "{mode:?}"
        );
        assert!(
            mode.contains(alacritty_terminal::term::TermMode::SHOW_CURSOR),
            "{mode:?}"
        );
    }

    #[test]
    fn the_scrollback_opens_beside_and_its_temporary_file_goes_with_the_pane() {
        let dir = crate::test_dir::TempDir::sub("view-scrollback");
        let mut app = quiet_app(&dir);
        let tail = crate::envpath::find_in_path("tail", std::env::var_os("PATH").as_deref())
            .expect("tail in PATH");
        // `-f` keeps the viewer running until its pane is closed, like an editor would.
        app.view_env.editor = Some(format!("{} -f", tail.display()));
        crate::blocks::tests::feed_session(&app.focused().session, "visible text\r\n");
        let _ = app.run_comfort_command(Command::ViewScrollback);
        assert_eq!(app.tab().panes.len(), 2, "{:?}", app.notices);
        let viewer = app.focused();
        assert!(viewer.launched);
        assert!(viewer
            .name
            .as_deref()
            .is_some_and(|name| name.starts_with("Scrollback: ")));
        let file = viewer
            .view_file
            .as_ref()
            .expect("temporary file")
            .path()
            .to_path_buf();
        assert!(file.starts_with(dir.join("state").join("scrollback")));
        assert_eq!(mode_of(&file), 0o600);
        assert_eq!(mode_of(file.parent().unwrap()), 0o700);
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .starts_with("visible text"));
        // Closing the viewer deletes the file; the viewer is nothing to reopen.
        let handle = app.tab().focus;
        let _ = app.close_pane(handle);
        assert_eq!(app.tab().panes.len(), 1);
        assert!(!file.exists());
        assert!(app.closed.is_empty());
    }

    #[test]
    fn a_viewer_that_returned_at_once_leaves_its_file_until_quit() {
        let dir = crate::test_dir::TempDir::sub("view-scrollback-ended");
        let mut app = quiet_app(&dir);
        let tail = crate::envpath::find_in_path("tail", std::env::var_os("PATH").as_deref())
            .expect("tail in PATH");
        app.view_env.editor = Some(format!("{} -f", tail.display()));
        crate::blocks::tests::feed_session(&app.focused().session, "visible text\r\n");
        let _ = app.run_comfort_command(Command::ViewScrollback);
        assert_eq!(app.tab().panes.len(), 2, "{:?}", app.notices);
        let viewer = app.focused().id;
        let file = app
            .focused()
            .view_file
            .as_ref()
            .expect("temporary file")
            .path()
            .to_path_buf();
        // Its process ended by itself right away (a GUI editor with a window of its own):
        // the pane closes, the file stays for that window to read.
        let _ = app.update(Message::Term(viewer, crate::TermEvent::Exit(Some(0))));
        assert_eq!(app.tab().panes.len(), 1);
        assert!(file.exists());
        // Quitting (also on SIGTERM or SIGHUP) deletes it, and the file of an open viewer.
        let _ = app.run_comfort_command(Command::ViewScrollback);
        assert_eq!(app.tab().panes.len(), 2, "{:?}", app.notices);
        let open = app
            .focused()
            .view_file
            .as_ref()
            .expect("temporary file")
            .path()
            .to_path_buf();
        assert!(open.exists() && open != file);
        let _ = app.quit();
        assert!(!file.exists() && !open.exists());
    }

    #[test]
    fn without_a_viewer_the_scrollback_is_not_opened_and_no_file_stays() {
        let dir = crate::test_dir::TempDir::sub("view-scrollback-none");
        let mut app = quiet_app(&dir);
        // No `$EDITOR`, and no `less` in an empty PATH.
        app.view_env.path = Some(dir.join("empty").into_os_string());
        assert_eq!(app.comfort_info().viewer, None);
        let _ = app.run_comfort_command(Command::ViewScrollback);
        assert_eq!(app.tab().panes.len(), 1);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice == "Neither $EDITOR nor less could be found."));
        assert!(files_named(&dir, "scrollback-").is_empty());
    }

    /// The text of the pane's first visible row.
    fn top_row(app: &App) -> String {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};
        let term = app.focused().session.term.lock();
        let grid = term.grid();
        let line = Line(-(grid.display_offset() as i32));
        (0..grid.columns())
            .map(|col| grid[line][Column(col)].c)
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    fn display_offset(app: &App) -> usize {
        app.focused().session.term.lock().grid().display_offset()
    }

    #[test]
    fn bookmarks_are_set_by_key_and_jumped_to_by_key_and_from_the_palette() {
        let dir = crate::test_dir::TempDir::sub("bookmarks");
        let mut app = quiet_app(&dir);
        crate::blocks::tests::feed_session(&app.focused().session, "first\r\nmarked line");
        // Without bookmarks Alt+PageUp/PageDown stay with the program.
        assert!(!app.shortcut_applies(Action::PrevBookmark));
        assert!(!app.shortcut_applies(Action::NextBookmark));
        assert!(app.shortcut_applies(Action::ToggleBookmark));
        press(
            &mut app,
            Key::Character("k".into()),
            Key::Character("K".into()),
            Modifiers::CTRL | Modifiers::SHIFT,
        );
        assert_eq!(app.focused().bookmarks.borrow().len(), 1);
        let output: String = (0..200).map(|n| format!("\r\noutput {n}")).collect();
        crate::blocks::tests::feed_session(&app.focused().session, &output);
        assert!(app.shortcut_applies(Action::PrevBookmark));
        press(
            &mut app,
            Key::Named(Named::PageUp),
            Key::Named(Named::PageUp),
            Modifiers::ALT,
        );
        assert_eq!(top_row(&app), "marked line");
        press(
            &mut app,
            Key::Named(Named::PageDown),
            Key::Named(Named::PageDown),
            Modifiers::ALT,
        );
        assert_eq!(display_offset(&app), 0);
        // The palette lists it with its text and jumps to it.
        let infos = app.comfort_info().bookmarks;
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].label, "marked line");
        let _ = app.run_comfort_command(Command::JumpBookmark(infos[0].id));
        assert_eq!(top_row(&app), "marked line");
        // Toggled again on the same row (the first visible one now): gone.
        let _ = app.run_action(Action::ToggleBookmark);
        assert!(app.focused().bookmarks.borrow().is_empty());
        assert!(!app.shortcut_applies(Action::PrevBookmark));
        // Set again, then all removed from the palette.
        let _ = app.run_action(Action::ToggleBookmark);
        assert_eq!(app.comfort_info().bookmarks.len(), 1);
        let _ = app.run_comfort_command(Command::ClearBookmarks);
        assert!(app.comfort_info().bookmarks.is_empty());
    }

    #[test]
    fn bookmarks_need_a_scrollback_and_the_main_screen() {
        let dir = crate::test_dir::TempDir::sub("bookmarks-off");
        let mut app = quiet_app(&dir);
        crate::blocks::tests::feed_session(&app.focused().session, "text");
        app.fx.options.scrollback_lines = 0;
        let _ = app.run_action(Action::ToggleBookmark);
        assert!(app.focused().bookmarks.borrow().is_empty());
        assert!(app
            .notices
            .iter()
            .any(|notice| notice == "Bookmarks need a scrollback (Settings → Terminal)."));
        // A full-screen program: the keys are its own.
        app.fx.options.scrollback_lines = 1000;
        let _ = app.run_action(Action::ToggleBookmark);
        assert_eq!(app.focused().bookmarks.borrow().len(), 1);
        crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1049h");
        assert!(!app.shortcut_applies(Action::ToggleBookmark));
        assert!(!app.shortcut_applies(Action::PrevBookmark));
        assert!(app.comfort_info().bookmarks.is_empty());
    }

    #[test]
    fn the_bookmark_keys_go_to_the_program_once_the_last_bookmark_left_the_history() {
        let dir = crate::test_dir::TempDir::sub("bookmarks-left");
        let mut app = quiet_app(&dir);
        let lines = |word: &str| -> String { (0..50).map(|n| format!("{word} {n}\r\n")).collect() };
        crate::blocks::tests::feed_session(&app.focused().session, &lines("before"));
        let _ = app.run_action(Action::ToggleBookmark);
        crate::blocks::tests::feed_session(&app.focused().session, &lines("after"));
        assert!(app.shortcut_applies(Action::PrevBookmark));
        // The history is cleared (`clear`): no bookmark is left, the keys are the program's.
        crate::blocks::tests::feed_session(&app.focused().session, "\x1b[3J");
        assert!(!app.shortcut_applies(Action::PrevBookmark));
        assert!(!app.shortcut_applies(Action::NextBookmark));
        assert!(app.focused().bookmarks.borrow().is_empty());
    }
}
