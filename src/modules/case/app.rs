// SPDX-License-Identifier: GPL-3.0-or-later
//! Case files in the application (see `case/` for the format and the chain, `case_card.rs` for
//! the card): one open case for all windows, to which panes, command blocks (block menu,
//! palette), notes (the card) and the bookmarks of a pane are added; the check "Case file
//! unchanged?"; the export. Files are read and written on background threads; nothing is ever
//! added to a case file whose chain is broken.

use std::path::PathBuf;
use std::sync::Arc;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::focus::{self, Scope};
use crate::i18n::{count_text, fill, tr};
use crate::modules::case::card::{self as case_card, Cmd, Listing, Mode, Msg, Open};
use crate::modules::case::evidence::format::Millis;
use crate::modules::case::evidence::redact::{self, Category};
use crate::modules::case::evidence_app;
use crate::modules::case::file::export::{self, Format};
use crate::modules::case::file::{self as case, store, Case, Draft, Kind};
use crate::{clock, menu, printable, reason_text, recorder, updater};
use crate::{App, Message};

/// The card and the answers of the work in the background.
#[derive(Clone, Debug)]
pub(crate) enum Event {
    Ui(Msg),
    Listed(Result<Arc<Vec<store::Summary>>, String>),
    /// A case file was read and checked (opened or checked again), or why not.
    Loaded(PathBuf, Result<Arc<Case>, String>),
    /// A new case was created.
    Created(Result<(PathBuf, Arc<Case>), String>),
    /// Entries were added (how many), with the case as it is now; or why not, with the case
    /// as read again (if it could be).
    Appended {
        path: PathBuf,
        added: usize,
        case: Option<Arc<Case>>,
        error: Option<String>,
    },
    Exported(Result<PathBuf, String>),
    Aborted(String),
}

fn io_reason(err: &std::io::Error) -> String {
    if store::in_use(err) {
        return tr("the case file is in use by another Patina; try again").to_owned();
    }
    match store::refused(err) {
        Some(broken) => fill(
            tr("the case file was changed: entry {entry}, {reason}"),
            &[
                ("entry", &broken.entry.to_string()),
                ("reason", tr(broken.problem.reason())),
            ],
        ),
        None => reason_text(&recorder::reason_of(err)),
    }
}

impl App {
    /// Runs `work` on a thread; its event comes back to this window.
    fn case_work(&self, work: impl FnOnce() -> Event + Send + 'static) -> Task<Message> {
        let key = self.w.key;
        Task::perform(updater::blocking(work), move |result| {
            let event = result.unwrap_or_else(Event::Aborted);
            Message::For(key, Box::new(Message::Case(event)))
        })
    }

    /// Whether the module is on (see `modules.toml`); off, nothing of it starts or answers.
    pub(crate) fn case_on(&self) -> bool {
        self.modules.is_enabled(super::ID)
    }

    /// The module was switched off: the recordings end (their logs are finished and kept), the
    /// cards close and the open case is let go. Case files and logs on disk stay as they are.
    pub(crate) fn case_stop_all(&mut self) {
        self.stop_all_recordings();
        self.for_each_window(|app| {
            let _ = app.close_case_card();
            let _ = app.close_evidence_logs();
        });
        self.case = None;
    }

    /// The folder of the case files (`None`: no home folder).
    fn case_folder(&self) -> Option<PathBuf> {
        recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env)
            .0
            .map(|folder| store::folder(&folder))
    }

    /// Opens the card (shortcut, palette): the open case, else the list of case files.
    pub(crate) fn open_case_card(&mut self, mode: Option<Mode>) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::Case);
        let mode = mode.unwrap_or(if self.case.is_some() {
            Mode::Case
        } else {
            Mode::List
        });
        let shown = self
            .case_folder()
            .map(|folder| {
                printable(&recorder::display_path(
                    &folder,
                    self.recording_env.home.as_deref(),
                ))
            })
            .unwrap_or_default();
        let card = case_card::State::new(mode, shown, &self.settings.recording.redact);
        self.w.case_card = Some(card);
        self.case_mode(mode)
    }

    /// Switches the open card to `mode`: the list is read again, the fields get the keys.
    fn case_mode(&mut self, mode: Mode) -> Task<Message> {
        let mode = if mode == Mode::Case && self.case.is_none() {
            Mode::List
        } else {
            mode
        };
        let folder = self.case_folder();
        let Some(card) = self.w.case_card.as_mut() else {
            return Task::none();
        };
        card.mode = mode;
        card.focus = focus::Ring::default();
        focus::clear(Scope::Case);
        match mode {
            Mode::List => {
                card.listing = Listing::Loading;
                match folder {
                    Some(folder) => self.case_work(move || {
                        Event::Listed(
                            store::list(&folder)
                                .map(Arc::new)
                                .map_err(|err| io_reason(&err)),
                        )
                    }),
                    None => {
                        card.listing = Listing::Failed(
                            tr("No folder for recordings could be found (no home folder).")
                                .to_owned(),
                        );
                        Task::none()
                    }
                }
            }
            Mode::New => {
                card.id.clear();
                card.title.clear();
                iced::widget::operation::focus(case_card::id_field())
            }
            Mode::Case => Task::batch([
                iced::widget::operation::focus(case_card::note_field()),
                self.case_scroll_to_entry(),
            ]),
        }
    }

    /// Scrolls the open case's timeline to the entry a search result opened it at.
    pub(crate) fn case_scroll_to_entry(&self) -> Task<Message> {
        let (Some(card), Some(open)) = (self.w.case_card.as_ref(), self.case.as_ref()) else {
            return Task::none();
        };
        let Some(y) = card
            .focus_entry
            .and_then(|seq| case_card::entry_offset(&open.case, seq))
        else {
            return Task::none();
        };
        iced::widget::operation::snap_to(
            card.scroll_id.clone(),
            iced::widget::operation::RelativeOffset { x: 0.0, y },
        )
    }

    pub(super) fn close_case_card(&mut self) -> Task<Message> {
        self.w.case_card = None;
        focus::clear(Scope::Case);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    /// Says `text` on the card if it is open, else as a notice.
    fn case_notice(&mut self, text: String) {
        match self.w.case_card.as_mut() {
            Some(card) => card.notice = Some(text),
            None => self.add_notice(text),
        }
    }

    /// Keys while the card is open.
    pub(crate) fn case_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        let Some(card) = self.w.case_card.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(|msg| Message::Case(Event::Ui(msg)));
        match message {
            Some(message) => Task::batch([task, self.case_ui(message)]),
            None => task,
        }
    }

    /// A palette entry.
    pub(crate) fn case_command(&mut self, cmd: Cmd) -> Task<Message> {
        match cmd {
            Cmd::New => self.open_case_card(Some(Mode::New)),
            Cmd::Open => self.open_case_card(Some(Mode::List)),
            Cmd::AddNote | Cmd::Export => self.open_case_card(None),
            Cmd::Check => match self.case.as_ref().map(|open| open.path.clone()) {
                Some(path) => self.case_check(path),
                None => self.case_missing(),
            },
            Cmd::AddPane => {
                let context = evidence_app::pane_context(self.focused());
                let draft = Draft {
                    kind: Some(Kind::Pane),
                    pane: context.pane.unwrap_or_default(),
                    host: context.host.unwrap_or_default(),
                    user: context.user.unwrap_or_default(),
                    ..Draft::default()
                };
                self.case_append(vec![draft])
            }
            Cmd::AddBookmarks => {
                let pane = self.focused();
                let context = evidence_app::pane_context(pane);
                let infos = {
                    let term = pane.session.term.lock();
                    pane.bookmarks.borrow_mut().infos(&term)
                };
                let pane_name = context.pane.unwrap_or_default();
                // Compared as the entries keep them (a long name is cut there).
                let stored_pane = case::stored_value(&pane_name);
                let known = |label: &str| {
                    let text = case::clean_text(label).0;
                    self.case.as_ref().is_some_and(|open| {
                        open.case.entries.iter().any(|entry| {
                            entry.kind == Kind::Marker
                                && entry.pane == stored_pane
                                && entry.text == text
                        })
                    })
                };
                // The oldest first; the ones the case has already are not added again.
                let drafts: Vec<Draft> = infos
                    .iter()
                    .rev()
                    .filter(|info| !known(&info.label))
                    .map(|info| Draft {
                        kind: Some(Kind::Marker),
                        pane: pane_name.clone(),
                        host: context.host.clone().unwrap_or_default(),
                        user: context.user.clone().unwrap_or_default(),
                        text: info.label.clone(),
                        ..Draft::default()
                    })
                    .collect();
                if infos.is_empty() {
                    self.add_notice(tr("The pane has no bookmarks.").to_owned());
                    return Task::none();
                }
                if drafts.is_empty() && self.case.is_some() {
                    self.add_notice(tr("The case has these bookmarks already.").to_owned());
                    return Task::none();
                }
                self.case_append(drafts)
            }
        }
    }

    /// "Add to case" of a command block.
    pub(crate) fn add_block_to_case(&mut self, target: menu::BlockRef) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        let Some(pane) = self.pane_by_id(target.pane) else {
            return Task::none();
        };
        let command = pane.session.block_command(target.block).unwrap_or_default();
        let (mut output, cut) = pane
            .session
            .block_output(target.block, case::MAX_TEXT - 16)
            .unwrap_or_default();
        if command.is_empty() && output.is_empty() {
            return Task::none();
        }
        if cut {
            output += "\n[…]";
        }
        let (started, _, exit) = pane.session.block_facts(target.block).unwrap_or_default();
        let prompt = pane.session.block_prompt(target.block);
        let context = evidence_app::block_context(pane, prompt.as_deref());
        let draft = Draft {
            kind: Some(Kind::Block),
            when: started
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_millis() as Millis),
            pane: context.pane.unwrap_or_default(),
            host: context.host.unwrap_or_default(),
            user: context.user.unwrap_or_default(),
            title: command,
            text: output,
            exit,
        };
        self.case_append(vec![draft])
    }

    /// No case is open: the card shows the list to open or create one.
    fn case_missing(&mut self) -> Task<Message> {
        let task = self.open_case_card(Some(Mode::List));
        self.case_notice(tr("Open or create a case first.").to_owned());
        task
    }

    /// Adds `drafts` to the open case, one after the other.
    pub(crate) fn case_append(&mut self, drafts: Vec<Draft>) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        let Some(open) = &self.case else {
            return self.case_missing();
        };
        let path = open.path.clone();
        self.case_work(move || {
            let mut added = 0;
            let mut case = None;
            let mut error = None;
            for draft in &drafts {
                match store::append(&path, draft, clock::now_millis()) {
                    Ok(now) => {
                        added += 1;
                        case = Some(Arc::new(now));
                    }
                    Err(err) => {
                        error = Some(io_reason(&err));
                        case = store::load(&path).ok().map(Arc::new);
                        break;
                    }
                }
            }
            Event::Appended {
                path,
                added,
                case,
                error,
            }
        })
    }

    /// Reads the case file again and checks its chain.
    fn case_check(&mut self, path: PathBuf) -> Task<Message> {
        self.case_work(move || {
            Event::Loaded(
                path.clone(),
                store::load(&path)
                    .map(Arc::new)
                    .map_err(|err| io_reason(&err)),
            )
        })
    }

    /// Takes a case read from `path` as the open one (if it is still that one or none).
    fn take_case(&mut self, path: &std::path::Path, case: Arc<Case>) {
        self.case = Some(Open {
            path: path.to_owned(),
            case,
        });
    }

    /// A message of the card or an answer of its work.
    pub(crate) fn case_event(&mut self, event: Event) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        match event {
            Event::Ui(msg) => return self.case_ui(msg),
            Event::Listed(result) => {
                if let Some(card) = self.w.case_card.as_mut() {
                    card.listing = match result {
                        Ok(cases) => Listing::Ready(cases),
                        Err(reason) => Listing::Failed(fill(
                            tr("Could not read the folder: {reason}"),
                            &[("reason", &reason)],
                        )),
                    };
                }
            }
            Event::Loaded(path, result) => {
                let opening = self
                    .w
                    .case_card
                    .as_mut()
                    .and_then(|card| card.opening.take_if(|opening| *opening == path))
                    .is_some();
                // A late answer for a case that was closed or left meanwhile changes nothing.
                if !opening && self.case.as_ref().is_none_or(|open| open.path != path) {
                    return Task::none();
                }
                return self.case_loaded(path, result, opening);
            }
            Event::Created(result) => match result {
                Ok((path, case)) => {
                    log::info!("case file created");
                    self.take_case(&path, case);
                    if let Some(card) = self.w.case_card.as_mut() {
                        card.notice = None;
                    }
                    return self.case_mode(Mode::Case);
                }
                Err(reason) => self.case_notice(fill(
                    tr("Could not create the case: {reason}"),
                    &[("reason", &reason)],
                )),
            },
            Event::Appended {
                path,
                added,
                case,
                error,
            } => {
                let current = self.case.as_ref().is_some_and(|open| open.path == path);
                if let (true, Some(case)) = (current, case) {
                    self.take_case(&path, case);
                }
                let id = self
                    .case
                    .as_ref()
                    .map(|open| open.case.id().to_owned())
                    .unwrap_or_default();
                if added > 0 {
                    let text = fill(
                        &count_text(
                            added,
                            "1 entry added to case {id}.",
                            "{count} entries added to case {id}.",
                        ),
                        &[("id", &crate::cleantext::one_line(&id))],
                    );
                    match self.w.case_card.as_mut() {
                        Some(card) => card.notice = None,
                        None => self.add_notice(text),
                    }
                }
                if let Some(reason) = error {
                    self.case_notice(fill(
                        tr("Not added to the case: {reason}"),
                        &[("reason", &reason)],
                    ));
                }
            }
            Event::Exported(result) => match result {
                Ok(path) => {
                    let shown = printable(&recorder::display_path(
                        &path,
                        self.recording_env.home.as_deref(),
                    ));
                    log::info!("case exported");
                    self.add_notice(fill(tr("Case exported: {path}"), &[("path", &shown)]));
                }
                Err(reason) => self.case_notice(fill(
                    tr("Could not export the case: {reason}"),
                    &[("reason", &reason)],
                )),
            },
            Event::Aborted(reason) => self.add_notice(reason),
        }
        Task::none()
    }

    /// A case file read for opening (`opening`) or for a check of the open case.
    fn case_loaded(
        &mut self,
        path: PathBuf,
        result: Result<Arc<Case>, String>,
        opening: bool,
    ) -> Task<Message> {
        match result {
            Ok(case) => {
                let check = export::check_text(&case);
                log::info!("case file read (intact: {})", case.intact());
                if let Some(card) = self.w.case_card.as_mut() {
                    card.notice = None;
                    card.compared = match card.comparing.take() {
                        Some(noted) if !opening => Some(case_card::compare_text(
                            &case,
                            case::compare_head(&case, &noted),
                        )),
                        _ => None,
                    };
                }
                self.take_case(&path, case);
                if opening && self.w.case_card.is_some() {
                    return self.case_mode(Mode::Case);
                }
                self.add_notice(check);
            }
            Err(reason) => {
                if let Some(card) = self.w.case_card.as_mut() {
                    card.comparing = None;
                }
                self.case_notice(fill(
                    tr("Could not read the case file: {reason}"),
                    &[("reason", &reason)],
                ))
            }
        }
        Task::none()
    }

    fn case_ui(&mut self, msg: Msg) -> Task<Message> {
        let Some(card) = self.w.case_card.as_mut() else {
            return Task::none();
        };
        match msg {
            Msg::Close => return self.close_case_card(),
            Msg::List => {
                card.notice = None;
                return self.case_mode(Mode::List);
            }
            Msg::New => {
                card.notice = None;
                return self.case_mode(Mode::New);
            }
            Msg::Show => return self.case_mode(Mode::Case),
            Msg::Id(id) => card.id = id,
            Msg::Title(title) => card.title = title,
            Msg::Note(note) => card.note = note,
            Msg::Redact(category, on) => {
                if on {
                    card.redact.insert(category);
                } else {
                    card.redact.remove(&category);
                }
            }
            Msg::Create => {
                let (Some(id), Some(title)) =
                    (case::clean_id(&card.id), case::clean_title(&card.title))
                else {
                    return Task::none();
                };
                let folder = match self.recording_folder_checked() {
                    Ok(folder) => store::folder(&folder),
                    Err(err) => {
                        if let Some(err) = err {
                            self.case_notice(fill(
                                tr("Could not create the case: {reason}"),
                                &[("reason", &io_reason(&err))],
                            ));
                        }
                        return Task::none();
                    }
                };
                return self.case_work(move || {
                    Event::Created(
                        store::create(&folder, &id, &title, clock::now_millis())
                            .map(|(path, case)| (path, Arc::new(case)))
                            .map_err(|err| io_reason(&err)),
                    )
                });
            }
            Msg::Open(path) => {
                // Shown as soon as it is read and checked.
                self.case = None;
                card.opening = Some(path.clone());
                return self.case_check(path);
            }
            Msg::AddNote => {
                let (text, _) = case::clean_text(card.note.trim());
                if text.is_empty() {
                    return Task::none();
                }
                card.note.clear();
                let draft = Draft {
                    kind: Some(Kind::Note),
                    text,
                    ..Draft::default()
                };
                return Task::batch([
                    self.case_append(vec![draft]),
                    iced::widget::operation::focus(case_card::note_field()),
                ]);
            }
            Msg::Check => {
                if let Some(path) = self.case.as_ref().map(|open| open.path.clone()) {
                    return self.case_check(path);
                }
            }
            Msg::Export(format) => return self.case_export(format),
            Msg::CloseCase => {
                self.case = None;
                card.notice = None;
                card.noted.clear();
                card.compared = None;
                return self.case_mode(Mode::List);
            }
            Msg::CopyHead => {
                if let Some(open) = &self.case {
                    let head = open.case.head().to_owned();
                    return self.copy_to_clipboard(head);
                }
            }
            Msg::Noted(text) => {
                card.noted = text;
                card.compared = None;
            }
            Msg::Compare => {
                let Some(path) = self.case.as_ref().map(|open| open.path.clone()) else {
                    return Task::none();
                };
                match case::parse_noted(&card.noted) {
                    Some(noted) => {
                        // Compared with the file as it is now (another Patina may have added).
                        card.comparing = Some(noted);
                        card.compared = None;
                        return self.case_check(path);
                    }
                    None => {
                        card.compared = Some(
                            tr("Paste a head hash (at least 16 hex digits), with the entry count if you noted it.")
                                .to_owned(),
                        );
                    }
                }
            }
        }
        Task::none()
    }

    /// Saves the open case as `format` into the folder of the case files, redacted as ticked.
    fn case_export(&mut self, format: Format) -> Task<Message> {
        let (Some(open), Some(card)) = (self.case.clone(), self.w.case_card.as_ref()) else {
            return Task::none();
        };
        let categories: Vec<Category> = card.redact.iter().copied().collect();
        let options = redact::Options {
            categories: categories.iter().copied().collect(),
            custom: redact::compile_custom(&self.settings.recording.redact_patterns).0,
            ..redact::Options::default()
        };
        let folder = match self.recording_folder_checked() {
            Ok(folder) => store::folder(&folder),
            Err(err) => {
                if let Some(err) = err {
                    self.case_notice(fill(
                        tr("Could not export the case: {reason}"),
                        &[("reason", &io_reason(&err))],
                    ));
                }
                return Task::none();
            }
        };
        self.case_work(move || {
            // The file as it is now, checked again: the export says what the file says.
            let case = match store::load(&open.path) {
                Ok(case) => case,
                Err(err) => return Event::Exported(Err(io_reason(&err))),
            };
            let at = clock::now_millis();
            let rendered = export::render(&case, format, options.clone(), at);
            let label = export::file_label(&case, options);
            let name =
                recorder::stamped_name(&label, Some("case-export"), format.extension(), at / 1000);
            Event::Exported(
                recorder::write_new_file(&folder, &name, &rendered.text, false)
                    .map_err(|err| io_reason(&err)),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::app;

    fn ui(app: &mut App, msg: Msg) {
        let _ = app.case_ui(msg);
    }

    /// Runs the work of the last step on this thread (the tests have no executor).
    fn settle(app: &mut App, event: Event) {
        let _ = app.case_event(event);
    }

    #[test]
    fn a_case_is_created_filled_checked_and_exported() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let dir = crate::test_dir::TempDir::new();
        let mut app = app();
        app.settings.recording.folder = dir.path().display().to_string();
        let _ = app.open_case_card(None);
        assert_eq!(app.w.case_card.as_ref().map(|c| c.mode), Some(Mode::List));
        // Without a case, adding opens the list and says why.
        let _ = app.case_command(Cmd::AddPane);
        assert_eq!(
            app.w.case_card.as_ref().and_then(|c| c.notice.clone()),
            Some(tr("Open or create a case first.").to_owned())
        );
        ui(&mut app, Msg::New);
        ui(&mut app, Msg::Id("INC-7".into()));
        ui(&mut app, Msg::Title("Login failures".into()));
        // The work runs here directly, as the background thread would.
        let folder = store::folder(dir.path());
        let created = store::create(&folder, "INC-7", "Login failures", 1_798_192_800_000)
            .map(|(path, case)| (path, Arc::new(case)))
            .map_err(|err| io_reason(&err));
        settle(&mut app, Event::Created(created));
        assert_eq!(app.w.case_card.as_ref().map(|c| c.mode), Some(Mode::Case));
        let path = app.case.as_ref().expect("open").path.clone();
        case_card::rebuild(app.w.case_card.as_ref().expect("card"), app.case.as_ref());
        let draft = Draft {
            kind: Some(Kind::Note),
            text: "first look".into(),
            ..Draft::default()
        };
        let case = store::append(&path, &draft, clock::now_millis()).expect("added");
        settle(
            &mut app,
            Event::Appended {
                path: path.clone(),
                added: 1,
                case: Some(Arc::new(case)),
                error: None,
            },
        );
        assert_eq!(app.case.as_ref().map(|o| o.case.entries.len()), Some(2));
        // A change on disk: the check says so, and nothing more is added.
        let text = std::fs::read_to_string(&path).expect("read");
        std::fs::write(&path, text.replace("first look", "first l00k")).expect("changed");
        let loaded = store::load(&path)
            .map(Arc::new)
            .map_err(|err| io_reason(&err));
        settle(&mut app, Event::Loaded(path.clone(), loaded));
        let case = &app.case.as_ref().expect("open").case;
        assert!(!case.intact());
        assert_eq!(case.broken.map(|b| b.entry), Some(2));
        let err = store::append(&path, &draft, clock::now_millis()).expect_err("refused");
        assert!(io_reason(&err).contains("entry 2"), "{}", io_reason(&err));
        // Closing the case keeps the file.
        ui(&mut app, Msg::CloseCase);
        assert!(app.case.is_none());
        assert!(path.exists());
    }

    /// A check or an opening that finishes after the case was closed or another one was
    /// opened does not bring the case back: entries would then go to a case the user left.
    #[test]
    fn a_late_answer_does_not_reopen_a_closed_case() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let dir = crate::test_dir::TempDir::new();
        let mut app = app();
        app.settings.recording.folder = dir.path().display().to_string();
        let _ = app.open_case_card(None);
        let folder = store::folder(dir.path());
        let (first, _) = store::create(&folder, "INC-1", "One", 1_798_192_800_000).expect("one");
        let (second, _) = store::create(&folder, "INC-2", "Two", 1_798_192_800_000).expect("two");
        let loaded = |path: &PathBuf| {
            Event::Loaded(
                path.clone(),
                store::load(path)
                    .map(Arc::new)
                    .map_err(|err| io_reason(&err)),
            )
        };
        ui(&mut app, Msg::Open(first.clone()));
        settle(&mut app, loaded(&first));
        assert_eq!(
            app.case.as_ref().map(|o| o.path.clone()),
            Some(first.clone())
        );
        // Checked, then closed before the check came back.
        ui(&mut app, Msg::Check);
        ui(&mut app, Msg::CloseCase);
        settle(&mut app, loaded(&first));
        assert!(app.case.is_none(), "the closed case stays closed");
        // Two openings: the first answer comes last.
        ui(&mut app, Msg::Open(first.clone()));
        ui(&mut app, Msg::Open(second.clone()));
        settle(&mut app, loaded(&second));
        settle(&mut app, loaded(&first));
        assert_eq!(app.case.as_ref().map(|o| o.path.clone()), Some(second));
    }

    #[test]
    fn bookmarks_the_case_has_are_not_added_again_with_a_long_pane_name() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let dir = crate::test_dir::TempDir::new();
        let mut app = app();
        // A name longer than an entry keeps (it is cut there).
        app.focused_mut().name = Some("名".repeat(150));
        {
            let pane = app.focused();
            let term = pane.session.term.lock();
            let mut marks = pane.bookmarks.borrow_mut();
            marks.set_scrollback(1000);
            assert_eq!(marks.toggle(&term, 0), crate::bookmarks::Toggled::Added);
        }
        let folder = store::folder(dir.path());
        let (path, _) = store::create(&folder, "INC-8", "x", 1_798_192_800_000).expect("created");
        let pane = app.focused();
        let label = {
            let term = pane.session.term.lock();
            pane.bookmarks.borrow_mut().infos(&term)[0].label.clone()
        };
        let draft = Draft {
            kind: Some(Kind::Marker),
            pane: pane.name.clone().unwrap_or_default(),
            text: label,
            ..Draft::default()
        };
        let case = store::append(&path, &draft, clock::now_millis()).expect("added");
        app.case = Some(Open {
            path,
            case: Arc::new(case),
        });
        let _ = app.case_command(Cmd::AddBookmarks);
        assert!(
            app.notices
                .iter()
                .any(|n| n == tr("The case has these bookmarks already.")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn the_head_hash_is_copied_and_compared_with_the_file_as_it_is_now() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let dir = crate::test_dir::TempDir::new();
        let mut app = app();
        app.settings.recording.folder = dir.path().display().to_string();
        let _ = app.open_case_card(None);
        let folder = store::folder(dir.path());
        let created = store::create(&folder, "INC-8", "Head", 1_798_192_800_000)
            .map(|(path, case)| (path, Arc::new(case)))
            .map_err(|err| io_reason(&err));
        settle(&mut app, Event::Created(created));
        let path = app.case.as_ref().expect("open").path.clone();
        let noted = app.case.as_ref().expect("open").case.head().to_owned();
        let task = app.case_ui(Msg::CopyHead);
        assert!(task.units() > 0, "the head goes to the clipboard");
        case_card::rebuild(app.w.case_card.as_ref().expect("card"), app.case.as_ref());
        // Unreadable input: says what is expected, reads nothing.
        ui(&mut app, Msg::Noted("not a hash".into()));
        ui(&mut app, Msg::Compare);
        let card = app.w.case_card.as_ref().expect("card");
        assert!(card.comparing.is_none());
        assert!(card
            .compared
            .as_deref()
            .is_some_and(|t| t.starts_with("Paste")));
        // Another Patina adds an entry; the comparison reads the file again first.
        let other = Draft {
            kind: Some(Kind::Note),
            text: "from the other window".into(),
            ..Draft::default()
        };
        store::append(&path, &other, clock::now_millis()).expect("added");
        ui(&mut app, Msg::Noted(format!("{noted} 1")));
        ui(&mut app, Msg::Compare);
        assert!(app.w.case_card.as_ref().expect("card").comparing.is_some());
        let loaded = store::load(&path)
            .map(Arc::new)
            .map_err(|err| io_reason(&err));
        settle(&mut app, Event::Loaded(path.clone(), loaded));
        assert_eq!(
            app.w.case_card.as_ref().expect("card").compared.as_deref(),
            Some("The noted entry is unchanged; the file has more entries since.")
        );
        // The new head matches; a foreign one does not, and says where.
        let head = app.case.as_ref().expect("open").case.head().to_owned();
        for (typed, said) in [
            (
                head.clone(),
                "Matches: the case file is unchanged since the noted head (2 entries).",
            ),
            (
                format!("{} 2", "ab".repeat(32)),
                "Does not match: entry 2 or one before it is not what was noted.",
            ),
            (
                format!("{} 9", "ab".repeat(32)),
                "Does not match: 9 entries were noted, the file has only 2.",
            ),
        ] {
            ui(&mut app, Msg::Noted(typed));
            ui(&mut app, Msg::Compare);
            let loaded = store::load(&path)
                .map(Arc::new)
                .map_err(|err| io_reason(&err));
            settle(&mut app, Event::Loaded(path.clone(), loaded));
            assert_eq!(
                app.w.case_card.as_ref().expect("card").compared.as_deref(),
                Some(said)
            );
        }
        case_card::rebuild(app.w.case_card.as_ref().expect("card"), app.case.as_ref());
        // Another Patina holding the file: said plainly.
        let lock = std::io::Error::other(store::InUse);
        assert!(io_reason(&lock).contains("in use"));
        ui(&mut app, Msg::CloseCase);
        assert!(app.case.is_none());
        assert!(path.exists());
    }
}
