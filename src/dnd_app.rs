// SPDX-License-Identifier: GPL-3.0-or-later
//! Files dropped on a pane (see `dnd.rs`, `docs/drag-and-drop.md`).
//!
//! * On a local pane the paths go into its input as shell words (into its input editor while
//!   that takes the keys), with a space after each and never with Enter: the user reads them
//!   and presses Enter. A path with a control or invisible character is not typed.
//! * On a pane Patina connected to an ssh host a card asks for the folder on the host (its
//!   login folder at first) and lists the files; Upload copies them over SFTP, riding on the
//!   host's shared connection like the file browser does (`files.rs`). A file that exists
//!   there is never replaced without a second answer. Cancel stops the copy; a file the copy
//!   created is removed again then. A live host's card asks like the live host guard does:
//!   only Ctrl+Enter or the red button uploads, Enter in the field does not.
//! * tsh and tmux panes, and a local pane with an ssh or tsh running in it, take no drop: a
//!   notice says why.
//!
//! The drop goes to the pane under the pointer, only to that one (a broadcast never applies).
//! The window system reports no position with a drop (winit, X11: on Wayland winit reports no
//! file drops at all), so the pane is the one the pointer was last seen coming into; after a
//! drag from another window that is only known once the pointer comes back, which it does
//! right after the drop. So the files wait a moment ([`SETTLE`]) before they go anywhere; with
//! no pane known by then they go to the focused pane (the card names the host it goes to).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::present_view::{text, text_input};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, row, scrollable, space};
use iced::{Element, Length, Task};

use crate::connection::Launch;
use crate::dnd::{self, Refused, Upload};
use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::modules::broadcast::ring::Origin;
use crate::modules::case::evidence_list::size_text;
use crate::modules::files::app::Reply;
use crate::modules::files::browser::{self as files, Copied, Session, Shared};
use crate::overlay::{self, CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{fonts, App, Message, Win};

/// How long dropped files wait for the pointer to come back into the window.
#[cfg(not(test))]
const SETTLE: std::time::Duration = std::time::Duration::from_millis(250);
/// Id of the folder field.
const FOLDER_FIELD: &str = "dnd-folder";
/// Files listed without scrolling.
const LISTED: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// A file was dropped on the window (one message per file).
    Dropped(PathBuf),
    /// The pause after a drop is over: the files go to their pane.
    Settle,
    /// The folder field changed.
    Folder(String),
    /// Enter in the folder field: uploads, unless the host is live.
    Submit,
    /// The Upload button, Ctrl+Enter.
    Upload,
    /// Replace the files that exist (the question after an upload).
    Replace,
    /// Closes the card, or stops the copy under way.
    Cancel,
    /// The work on a thread answered.
    Done(Reply<Event>),
}

/// What the work on a thread answers.
pub enum Event {
    Connected {
        gen: u64,
        result: Result<(Shared, String), String>,
    },
    /// Bytes copied so far (of all files of the run).
    Progress(u64),
    Uploaded {
        gen: u64,
        /// The answer for each file tried (its index), or why the folder cannot be used.
        result: Result<Vec<Tried>, String>,
        stopped: bool,
    },
}

type Job = Box<dyn FnOnce(&mut dyn FnMut(u64)) -> Event + Send>;

/// A file tried in a run (its index in the card) and how its copy ended.
type Tried = (usize, Result<Copied, String>);

/// Where the card is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Connecting,
    /// Connected (or the connection failed: `Card::error`, no session).
    Ready,
    Uploading,
    /// Cancel was pressed; the copy ends after the current chunk.
    Stopping,
    /// Some files exist on the host: replace them?
    Asking,
}

/// How a file's copy ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Exists,
    Failed(String),
}

/// A file of the card.
pub struct Item {
    pub upload: Upload,
    /// `None`: not tried yet (or uploaded: then it is no longer listed).
    pub outcome: Option<Outcome>,
}

/// The open card of an upload.
pub struct Card {
    pub pane: PaneId,
    pub launch: Launch,
    pub live: bool,
    pub items: Vec<Item>,
    /// The folder as typed (the login folder once it is known, unless typed before).
    pub folder: String,
    typed: bool,
    home: String,
    /// The folder the last run went to (where Replace goes).
    target: String,
    session: Option<Shared>,
    pub stage: Stage,
    pub error: Option<String>,
    /// Files uploaded so far.
    pub uploaded: usize,
    /// Bytes copied in the run under way, and of how many.
    done: u64,
    total: u64,
    stop: Arc<AtomicBool>,
    gen: u64,
}

impl Card {
    /// A card that starts connecting.
    fn new(pane: PaneId, launch: Launch, live: bool, items: Vec<Item>, gen: u64) -> Card {
        Card {
            pane,
            launch,
            live,
            items,
            folder: String::new(),
            typed: false,
            home: String::new(),
            target: String::new(),
            session: None,
            stage: Stage::Connecting,
            error: None,
            uploaded: 0,
            done: 0,
            total: 0,
            stop: Arc::default(),
            gen,
        }
    }
}

#[cfg(test)]
impl Card {
    /// Tests (presentation mode coverage): a card in `stage`, not connected.
    pub(crate) fn sample(pane: PaneId, launch: Launch, items: Vec<Item>, stage: Stage) -> Card {
        Card {
            stage,
            uploaded: 1,
            done: 10,
            total: 40,
            ..Card::new(pane, launch, true, items, 0)
        }
    }
}

/// Drops of one window.
#[derive(Default)]
pub struct State {
    /// Files dropped, waiting for [`SETTLE`].
    pending: Vec<PathBuf>,
    /// The pane the pointer last came into (cleared when it leaves the window).
    pub(crate) pointer: Option<PaneId>,
    pub card: Option<Card>,
    gen: u64,
    /// Tests: the folder of the fake SFTP server reached instead of ssh (never set otherwise).
    pub(crate) fake_root: Option<PathBuf>,
    /// Tests: the work that would run on threads, run by the test.
    #[cfg(test)]
    pub(crate) jobs: Vec<Job>,
}

/// Starts the connection: `ssh … sftp`.
#[cfg(not(test))]
fn spawn(program: &str, args: &[String], _fake: Option<PathBuf>) -> Result<Session, String> {
    files::connect(program, args)
}

/// Tests: the fake server, never ssh.
#[cfg(test)]
fn spawn(_program: &str, _args: &[String], fake: Option<PathBuf>) -> Result<Session, String> {
    let root = fake.ok_or("tests start no ssh")?;
    let (reader, writer) = crate::sftp::fake::start(&root);
    Session::over(reader, writer)
}

fn message(msg: Msg) -> Message {
    Message::Dnd(msg)
}

/// The notice for paths a drop refused (`None`: none was).
fn refused_notice(unprintable: usize, not_files: usize, unreadable: usize) -> Option<String> {
    let parts: Vec<String> = [
        (unprintable > 0).then(|| {
            count_text(
                unprintable,
                "1 path has control or invisible characters; it was left out.",
                "{count} paths have control or invisible characters; they were left out.",
            )
        }),
        (not_files > 0).then(|| {
            count_text(
                not_files,
                "1 folder or special file was left out: only files are uploaded.",
                "{count} folders or special files were left out: only files are uploaded.",
            )
        }),
        (unreadable > 0).then(|| {
            count_text(
                unreadable,
                "1 file cannot be read; it was left out.",
                "{count} files cannot be read; they were left out.",
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

impl App {
    /// Runs `job` on a thread; its answers (progress, then the result) come back to this window.
    #[cfg(not(test))]
    fn dnd_job(&mut self, job: Job) -> Task<Message> {
        let key = self.w.key;
        let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            let progress_sender = sender.clone();
            let mut last = std::time::Instant::now();
            // A few updates a second are enough for the eye.
            let mut progress = move |done: u64| {
                if last.elapsed() >= std::time::Duration::from_millis(150) {
                    last = std::time::Instant::now();
                    let _ = progress_sender.unbounded_send(Event::Progress(done));
                }
            };
            let _ = sender.unbounded_send(job(&mut progress));
        });
        Task::run(receiver, move |event| {
            Message::For(key, Box::new(message(Msg::Done(Reply::new(event)))))
        })
    }

    /// Tests: the job waits for the test to run it.
    #[cfg(test)]
    fn dnd_job(&mut self, job: Job) -> Task<Message> {
        self.w.dnd.jobs.push(job);
        Task::none()
    }

    /// [`Msg::Settle`] for this window after [`SETTLE`].
    #[cfg(not(test))]
    fn dnd_settle_later(&self) -> Task<Message> {
        let key = self.w.key;
        let (sender, receiver) = iced::futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE);
            let _ = sender.send(());
        });
        Task::perform(receiver, move |_| {
            Message::For(key, Box::new(message(Msg::Settle)))
        })
    }

    /// Tests send [`Msg::Settle`] themselves.
    #[cfg(test)]
    fn dnd_settle_later(&self) -> Task<Message> {
        Task::none()
    }

    pub(crate) fn dnd_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Dropped(path) => {
                let first = self.w.dnd.pending.is_empty();
                self.w.dnd.pending.push(path);
                if first {
                    return self.dnd_settle_later();
                }
            }
            Msg::Settle => return self.dnd_settle(),
            Msg::Folder(value) => {
                if let Some(card) = &mut self.w.dnd.card {
                    if matches!(card.stage, Stage::Connecting | Stage::Ready) {
                        card.folder = value;
                        card.typed = true;
                        card.error = None;
                    }
                }
            }
            Msg::Submit => {
                if self.w.dnd.card.as_ref().is_some_and(|card| !card.live) {
                    return self.dnd_upload();
                }
            }
            Msg::Upload => return self.dnd_upload(),
            Msg::Replace => return self.dnd_replace(),
            Msg::Cancel => self.dnd_cancel(),
            Msg::Done(reply) => {
                if let Some(event) = reply.take() {
                    self.dnd_event(event);
                }
            }
        }
        Task::none()
    }

    /// Keys while the card is open: Escape cancels (also from the field), Ctrl+Enter uploads
    /// or replaces, Enter skips the question about files that exist.
    pub(crate) fn dnd_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        captured: bool,
    ) -> Task<Message> {
        let Some(stage) = self.w.dnd.card.as_ref().map(|card| card.stage) else {
            return Task::none();
        };
        let enter = matches!(key, Key::Named(Named::Enter));
        if matches!(key, Key::Named(Named::Escape)) {
            self.dnd_cancel();
        } else if enter && modifiers.control() && !modifiers.alt() {
            return self.dnd_message(if stage == Stage::Asking {
                Msg::Replace
            } else {
                Msg::Upload
            });
        } else if enter && !captured && stage == Stage::Asking {
            self.dnd_cancel();
        }
        Task::none()
    }

    /// The pane a drop goes to: the one the pointer came into last (in the shown tab), else
    /// the focused one.
    fn dnd_target(&self) -> PaneId {
        self.w
            .dnd
            .pointer
            .filter(|id| self.tab().panes.iter().any(|(_, pane)| pane.id == *id))
            .unwrap_or_else(|| self.focused().id)
    }

    fn dnd_settle(&mut self) -> Task<Message> {
        let paths = std::mem::take(&mut self.w.dnd.pending);
        if paths.is_empty() {
            return Task::none();
        }
        let id = self.dnd_target();
        // The open card of the same pane takes more files while nothing runs.
        if let Some(card) = &self.w.dnd.card {
            if card.pane == id && matches!(card.stage, Stage::Connecting | Stage::Ready) {
                self.dnd_add(paths);
            } else {
                self.show_toast(tr("Finish or cancel the open upload first.").to_owned());
            }
            return Task::none();
        }
        if self.top_modal(false).is_some() {
            self.show_toast(tr("Close the open dialog first; the drop was ignored.").to_owned());
            return Task::none();
        }
        // A preview pane shows the file instead (nothing is uploaded or typed).
        if self.previews.contains_key(&id) {
            return self.preview_drop(id, &paths);
        }
        let Some((_, pane)) = self.tab_and_pane(id) else {
            return Task::none();
        };
        if pane.tmux.is_some() {
            self.show_toast(tr("Files cannot be dropped on tmux panes.").to_owned());
            return Task::none();
        }
        match pane.launch.clone() {
            Some(launch) if launch.connect.is_ssh() => {
                let live = pane.live;
                self.dnd_open(id, launch, live, &paths)
            }
            Some(_) => {
                self.show_toast(tr("Files can be uploaded to ssh hosts only.").to_owned());
                Task::none()
            }
            None if pane.foreground == Some(true) => {
                self.show_toast(
                    tr("An ssh or tsh connection runs in this pane: a path of this computer would mean nothing there. Open the host from Patina to upload files.")
                    .to_owned(),
                );
                Task::none()
            }
            None => self.dnd_type(id, &paths),
        }
    }

    /// The paths into the input of the local pane `id`, without Enter.
    fn dnd_type(&mut self, id: PaneId, paths: &[PathBuf]) -> Task<Message> {
        let (text, refused) = dnd::typed_text(paths);
        if let Some(notice) = refused_notice(refused, 0, 0) {
            self.show_toast(notice);
        }
        if text.is_empty() {
            return Task::none();
        }
        // The pane gets the focus, so the user can press Enter there.
        if let Some((index, handle)) = self.locate(id) {
            if index == self.w.active {
                self.set_focus(handle);
            }
        }
        self.w.sidebar.focused = false;
        match self.editor_takes_snippet(text, false) {
            Ok(task) => task,
            Err(text) => {
                self.send_input_to(&[id], text.as_bytes(), Origin::Paste(id));
                Task::none()
            }
        }
    }

    /// The files of `paths` that can be uploaded; a notice names the others.
    fn dnd_items(&mut self, paths: &[PathBuf]) -> Vec<Item> {
        let (mut unprintable, mut not_files, mut unreadable) = (0, 0, 0);
        let mut items = Vec::new();
        for path in paths {
            match dnd::upload_item(path) {
                Ok(upload) => items.push(Item {
                    upload,
                    outcome: None,
                }),
                Err(Refused::Unprintable) => unprintable += 1,
                Err(Refused::NotAFile) => not_files += 1,
                Err(Refused::Unreadable) => unreadable += 1,
            }
        }
        if let Some(notice) = refused_notice(unprintable, not_files, unreadable) {
            self.show_toast(notice);
        }
        items
    }

    /// More files for the open card (each file once).
    fn dnd_add(&mut self, paths: Vec<PathBuf>) {
        let items = self.dnd_items(&paths);
        if let Some(card) = &mut self.w.dnd.card {
            for item in items {
                if !card
                    .items
                    .iter()
                    .any(|known| known.upload.path == item.upload.path)
                {
                    card.items.push(item);
                }
            }
        }
    }

    /// Opens the card for the host pane `pane` and connects.
    fn dnd_open(
        &mut self,
        pane: PaneId,
        launch: Launch,
        live: bool,
        paths: &[PathBuf],
    ) -> Task<Message> {
        let items = self.dnd_items(paths);
        if items.is_empty() {
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        let state = &mut self.w.dnd;
        state.gen += 1;
        let gen = state.gen;
        let fake = state.fake_root.clone();
        state.card = Some(Card::new(pane, launch.clone(), live, items, gen));
        let argv = files::argv(&launch, &self.files_sharing(&launch));
        let connect = self.dnd_job(Box::new(move |_| {
            let result = argv
                .and_then(|(program, args)| spawn(&program, &args, fake))
                .and_then(|session| {
                    let shared = Shared::new(session);
                    let home = shared.home()?;
                    Ok((shared, home))
                });
            Event::Connected { gen, result }
        }));
        Task::batch([
            connect,
            iced::widget::operation::focus(iced::widget::Id::from(FOLDER_FIELD)),
        ])
    }

    /// Copies the files of the card that were not tried or failed into the typed folder.
    fn dnd_upload(&mut self) -> Task<Message> {
        let Some(card) = &mut self.w.dnd.card else {
            return Task::none();
        };
        if card.stage != Stage::Ready {
            return Task::none();
        }
        let Some(session) = card.session.clone() else {
            return Task::none();
        };
        let folder = match dnd::folder(&card.folder, &card.home) {
            Ok(folder) => folder,
            Err(problem) => {
                card.error = Some(problem.to_owned());
                return Task::none();
            }
        };
        card.target = folder;
        self.dnd_run(session, false)
    }

    /// Copies the files that exist again, replacing them.
    fn dnd_replace(&mut self) -> Task<Message> {
        let Some(card) = &mut self.w.dnd.card else {
            return Task::none();
        };
        let Some(session) = card.session.clone().filter(|_| card.stage == Stage::Asking) else {
            return Task::none();
        };
        self.dnd_run(session, true)
    }

    /// Starts a run: without `replace` every file not uploaded yet, with it the ones that exist.
    fn dnd_run(&mut self, session: Shared, replace: bool) -> Task<Message> {
        let Some(card) = &mut self.w.dnd.card else {
            return Task::none();
        };
        let work: Vec<(usize, Upload)> = card
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| !replace || item.outcome == Some(Outcome::Exists))
            .map(|(index, item)| (index, item.upload.clone()))
            .collect();
        if work.is_empty() {
            return Task::none();
        }
        card.stage = Stage::Uploading;
        card.error = None;
        card.done = 0;
        card.total = work.iter().map(|(_, upload)| upload.size).sum();
        card.stop = Arc::default();
        let (stop, folder, gen) = (card.stop.clone(), card.target.clone(), card.gen);
        self.dnd_job(Box::new(move |progress| {
            let result = match session.is_folder(&folder) {
                Ok(true) => {
                    let mut results = Vec::new();
                    let mut base = 0;
                    for (index, upload) in work {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let result = files::upload_until(
                            &session,
                            &upload.path,
                            &folder,
                            &upload.name,
                            replace,
                            &mut |done| progress(base + done),
                            &stop,
                        );
                        base += upload.size;
                        let broken = session.broken();
                        results.push((index, result));
                        if broken {
                            break;
                        }
                    }
                    Ok(results)
                }
                Ok(false) => Err(tr("This is not a folder on the host.").to_owned()),
                Err(error) => Err(error),
            };
            Event::Uploaded {
                gen,
                result,
                stopped: stop.load(Ordering::Relaxed),
            }
        }))
    }

    /// Escape or the Cancel button: stops a copy under way, else closes the card (which ends
    /// its connection).
    fn dnd_cancel(&mut self) {
        let Some(card) = &mut self.w.dnd.card else {
            return;
        };
        match card.stage {
            Stage::Uploading => {
                card.stop.store(true, Ordering::Relaxed);
                card.stage = Stage::Stopping;
            }
            Stage::Stopping => {}
            _ => {
                self.dnd_close();
            }
        }
    }

    /// Closes the card; a notice says what was uploaded (also returned).
    fn dnd_close(&mut self) -> Option<String> {
        let card = self.w.dnd.card.take()?;
        if card.uploaded == 0 {
            return None;
        }
        let host = self.present_text(card.launch.title());
        let notice = fill(
            &count_text(
                card.uploaded,
                "1 file was uploaded to {host}.",
                "{count} files were uploaded to {host}.",
            ),
            &[("host", &host)],
        );
        self.show_toast(notice.clone());
        Some(notice)
    }

    fn dnd_event(&mut self, event: Event) {
        let Some(card) = &mut self.w.dnd.card else {
            return;
        };
        match event {
            Event::Connected { gen, result } if gen == card.gen => {
                card.stage = Stage::Ready;
                match result {
                    Ok((session, home)) => {
                        if !card.typed {
                            card.folder = home.clone();
                        }
                        card.home = home;
                        card.session = Some(session);
                    }
                    Err(error) => card.error = Some(error),
                }
            }
            Event::Progress(done) => {
                if matches!(card.stage, Stage::Uploading | Stage::Stopping) {
                    card.done = done;
                }
            }
            Event::Uploaded {
                gen,
                result,
                stopped,
            } if gen == card.gen => {
                card.stage = Stage::Ready;
                let results = match result {
                    Ok(results) => results,
                    Err(error) => {
                        card.error = Some(error);
                        return;
                    }
                };
                let mut stop_reason = None;
                let mut uploaded = Vec::new();
                for (index, result) in results {
                    let Some(item) = card.items.get_mut(index) else {
                        continue;
                    };
                    item.outcome = match result {
                        Ok(Copied::Done(_)) => {
                            uploaded.push(index);
                            None
                        }
                        Ok(Copied::Exists) => Some(Outcome::Exists),
                        Err(error) if stopped => {
                            stop_reason = Some(error);
                            None
                        }
                        Err(error) => Some(Outcome::Failed(error)),
                    };
                }
                card.uploaded += uploaded.len();
                // Uploaded files leave the list.
                let mut index = 0;
                card.items.retain(|_| {
                    index += 1;
                    !uploaded.contains(&(index - 1))
                });
                if stopped {
                    let mut notice =
                        stop_reason.unwrap_or_else(|| tr("The upload was cancelled.").to_owned());
                    if let Some(done) = self.dnd_close() {
                        notice = format!("{notice} {done}");
                    }
                    self.show_toast(self.present_text(notice));
                    return;
                }
                if card.session.as_ref().is_some_and(Shared::broken) {
                    card.session = None;
                    card.error = Some(tr("The connection to the host broke.").to_owned());
                } else if card.items.is_empty() {
                    self.dnd_close();
                } else if card
                    .items
                    .iter()
                    .any(|item| item.outcome == Some(Outcome::Exists))
                {
                    card.stage = Stage::Asking;
                }
            }
            _ => {}
        }
    }

    /// The card over the window, if it is open.
    pub(crate) fn dnd_card_layer<'a>(
        &'a self,
        win: &'a Win,
        anim: f32,
    ) -> Option<Element<'a, Message>> {
        let card = win.dnd.card.as_ref()?;
        let masked = self.present_masker().is_some();
        let shown = |text: String| self.present_text(text);
        Some(card_view(card, &shown, masked, anim).map(message))
    }
}

/// The card. `shown` masks what presentation mode hides (`masked`: it is on; the folder field
/// is then shown as masked text, not as a field).
fn card_view<'a>(
    card: &'a Card,
    shown: &dyn Fn(String) -> String,
    masked: bool,
    anim: f32,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let host = shown(card.launch.title());
    let title = if card.live {
        fill(tr("Upload to the live host {host}?"), &[("host", &host)])
    } else {
        fill(tr("Upload to {host}?"), &[("host", &host)])
    };
    let (glyph, kind) = if card.live {
        (Glyph::Warning, PillKind::Live)
    } else {
        (Glyph::ArrowUp, PillKind::Verdigris)
    };
    let header = row![
        overlay::icon_tile(glyph, kind),
        text(title)
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut content = column![header].spacing(dim::scaled(14.0));

    let asking = card.stage == Stage::Asking;
    if asking {
        content = content.push(
            text(tr(
                "These files exist in the folder on the host. Replace them?",
            ))
            .size(dim::font_ui())
            .color(t.text_secondary),
        );
    }
    let rows: Vec<Element<'a, Msg>> = card
        .items
        .iter()
        .filter(|item| !asking || item.outcome == Some(Outcome::Exists))
        .map(|item| {
            let mut line = row![
                text(shown(item.upload.name.clone()))
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .color(t.text_icon)
                    .width(Length::Fill),
                text(size_text(item.upload.size))
                    .size(dim::font_small())
                    .color(t.text_tertiary),
            ]
            .spacing(dim::space_m());
            match &item.outcome {
                Some(Outcome::Exists) if !asking => {
                    line = line.push(overlay::tag(tr("exists"), PillKind::Copper));
                }
                _ => {}
            }
            let mut cell = column![line].spacing(dim::space_xxs());
            if let Some(Outcome::Failed(error)) = &item.outcome {
                cell = cell.push(overlay::hint_colored(shown(error.clone()), t.copper_text));
            }
            cell.into()
        })
        .collect();
    let many = rows.len() > LISTED;
    let list = column(rows).spacing(dim::space_xs());
    let list: Element<'a, Msg> = if many {
        scrollable(list)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fixed(dim::scaled(24.0) * LISTED as f32))
            .into()
    } else {
        list.into()
    };
    content = content.push(
        overlay::inset(list)
            .padding([dim::space_m(), dim::space_l()])
            .width(Length::Fill),
    );

    if !asking {
        let editable = matches!(card.stage, Stage::Connecting | Stage::Ready);
        let field: Element<'a, Msg> = if masked {
            overlay::inset(
                text(shown(card.folder.clone()))
                    .size(dim::font_ui())
                    .font(fonts::TERMINAL_FONT),
            )
            .padding(dim::space_m())
            .width(Length::Fill)
            .into()
        } else {
            let mut input = text_input(tr("Folder on the host"), &card.folder)
                .id(iced::widget::Id::from(FOLDER_FIELD))
                .size(dim::font_ui())
                .font(fonts::TERMINAL_FONT)
                .padding(dim::space_m())
                .width(Length::Fill)
                .style(overlay::input_style(dim::radius_button()));
            if editable {
                input = input.on_input(Msg::Folder).on_submit(Msg::Submit);
            }
            input.into()
        };
        content = content.push(overlay::labeled(tr("Folder on the host"), field));
        if masked {
            content = content.push(overlay::hint(tr(
                "Presentation mode hides the folder; switch it off to change it.",
            )));
        }
    }

    let mut notes: Vec<Element<'a, Msg>> = Vec::new();
    match card.stage {
        Stage::Connecting => notes.push(overlay::hint(tr("Connecting…"))),
        Stage::Uploading | Stage::Stopping => {
            let progress = fill(
                tr("Uploading… {done} of {total}"),
                &[
                    ("done", &size_text(card.done.min(card.total))),
                    ("total", &size_text(card.total)),
                ],
            );
            notes.push(overlay::hint(progress));
            if card.stage == Stage::Stopping {
                notes.push(overlay::hint(tr("Cancelling…")));
            }
        }
        Stage::Ready | Stage::Asking => {}
    }
    if card.uploaded > 0 {
        notes.push(overlay::hint(count_text(
            card.uploaded,
            "1 file was uploaded.",
            "{count} files were uploaded.",
        )));
    }
    if let Some(error) = &card.error {
        notes.push(overlay::hint_colored(shown(error.clone()), t.copper_text));
    }
    if card.live && !asking {
        notes.push(overlay::hint_colored(
            tr("This host is marked live. Enter does not upload here."),
            t.copper_text,
        ));
    }
    notes.push(overlay::hint(if asking {
        tr("Ctrl+Enter replaces; Enter and Esc keep the files on the host.")
    } else if card.live {
        tr("Ctrl+Enter uploads, Esc cancels.")
    } else {
        tr("A file that exists on the host is never replaced without asking. Enter uploads, Esc cancels.")
    }));
    content = content.push(column(notes).spacing(dim::space_xxs()));

    let buttons = if asking {
        row![
            space::horizontal(),
            overlay::action(tr("Keep them"), ButtonKind::Secondary, Some(Msg::Cancel)),
            overlay::action(tr("Replace"), ButtonKind::Danger, Some(Msg::Replace)),
        ]
    } else {
        let ready = card.stage == Stage::Ready && card.session.is_some();
        let (label, kind) = if card.live {
            (tr("Upload to live host"), ButtonKind::Danger)
        } else {
            (tr("Upload"), ButtonKind::Primary)
        };
        let cancel = (card.stage != Stage::Stopping).then_some(Msg::Cancel);
        row![
            space::horizontal(),
            overlay::action(tr("Cancel"), ButtonKind::Secondary, cancel),
            overlay::action(label, kind, ready.then_some(Msg::Upload)),
        ]
    };
    content = content.push(buttons.spacing(dim::space_m()));

    let card = overlay::card(
        container(content).padding(dim::scaled(22.0)),
        CardKind::Panel,
        anim,
    )
    .width(Length::Fixed(dim::scaled(520.0)));
    // A click beside the card does not close it: a copy may be under way.
    overlay::modal(card, Place::Center, None, anim)
}

#[cfg(test)]
mod tests {
    use crate::hosts::Connect;
    use std::path::Path;

    use super::*;
    use crate::test_dir::TempDir;
    use crate::test_env::key_press as press;

    /// Runs the work the card started, as its threads would, until none is left.
    fn run_jobs(app: &mut App) {
        for _ in 0..20 {
            let jobs = std::mem::take(&mut app.w.dnd.jobs);
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                let mut progress = Vec::new();
                let event = job(&mut |done| progress.push(done));
                for done in progress {
                    let _ = app.update(message(Msg::Done(Reply::new(Event::Progress(done)))));
                }
                let _ = app.update(message(Msg::Done(Reply::new(event))));
            }
        }
        panic!("the work never ends");
    }

    fn drop_files(app: &mut App, paths: &[PathBuf]) {
        for path in paths {
            let _ = app.update(message(Msg::Dropped(path.clone())));
        }
        let _ = app.update(message(Msg::Settle));
    }

    fn key(app: &mut App, named: Named, modifiers: Modifiers) {
        let _ = app.update(press(Key::Named(named), modifiers, None));
    }

    /// An app whose focused pane is a host pane for `admin@web01`, reaching the fake SFTP
    /// server on `host`.
    fn app_with_host(host: &Path) -> App {
        let mut app = crate::test_env::app();
        app.focused_mut().launch = Some(Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: Some("admin".into()),
            connect: Connect::Ssh,
        });
        app.w.dnd.fake_root = Some(host.to_path_buf());
        app
    }

    fn card(app: &App) -> &Card {
        app.w.dnd.card.as_ref().expect("the card is open")
    }

    /// What the pane's line buffer holds: the bytes written to it.
    fn typed(app: &App) -> String {
        app.focused().line.line().to_owned()
    }

    #[test]
    fn a_drop_on_a_local_pane_types_the_quoted_paths_without_enter() {
        let mut app = crate::test_env::app();
        drop_files(
            &mut app,
            &[
                PathBuf::from("/tmp/with space/it's.txt"),
                PathBuf::from("/tmp/Grüße \"x\".txt"),
            ],
        );
        assert!(app.w.dnd.card.is_none(), "no card for a local pane");
        let line = typed(&app);
        assert_eq!(
            line,
            "'/tmp/with space/it'\\''s.txt' '/tmp/Grüße \"x\".txt' "
        );
        assert!(!line.contains('\r') && !line.contains('\n'));
    }

    #[test]
    fn a_bad_path_is_refused_with_a_notice() {
        let mut app = crate::test_env::app();
        drop_files(&mut app, &[PathBuf::from("/tmp/a\nrm -rf ~")]);
        assert_eq!(typed(&app), "", "nothing typed");
        let toast = app.w.toast.as_ref().expect("a notice");
        assert!(toast.text.contains("control"), "{}", toast.text);
        // The good ones of a drop still go in.
        drop_files(
            &mut app,
            &[PathBuf::from("/tmp/x\u{202e}y"), PathBuf::from("/tmp/ok")],
        );
        assert_eq!(typed(&app), "'/tmp/ok' ");
    }

    #[test]
    fn the_drop_goes_to_the_pane_under_the_pointer_only() {
        let mut app = crate::test_env::app();
        let first = app.focused().id;
        app.split_focused(crate::pages::Axis::Vertical);
        let second = app.focused().id;
        assert_ne!(first, second);
        // The pointer came into the first pane; the focus is on the second.
        let _ = app.update(Message::View(first, crate::view::ViewEvent::PointerEntered));
        drop_files(&mut app, &[PathBuf::from("/tmp/a.txt")]);
        assert_eq!(
            app.focused().id,
            first,
            "the pane under the pointer gets the focus"
        );
        assert_eq!(typed(&app), "'/tmp/a.txt' ");
        let other = app.any_pane(second).unwrap().line.line().to_owned();
        assert_eq!(other, "");
        // The pointer left the window: the focused pane takes it.
        let _ = app.update(Message::PointerLeft);
        assert_eq!(app.w.dnd.pointer, None);
    }

    #[test]
    fn tmux_tsh_and_foreground_ssh_panes_take_no_drop() {
        let mut app = crate::test_env::app();
        app.focused_mut().foreground = Some(true);
        drop_files(&mut app, &[PathBuf::from("/tmp/a.txt")]);
        assert_eq!(typed(&app), "");
        assert!(app.w.toast.as_ref().unwrap().text.contains("ssh or tsh"));
        app.focused_mut().foreground = None;
        app.focused_mut().launch = Some(Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: None,
            connect: Connect::Tsh,
        });
        app.w.toast = None;
        drop_files(&mut app, &[PathBuf::from("/tmp/a.txt")]);
        assert!(app.w.dnd.card.is_none());
        assert!(app
            .w
            .toast
            .as_ref()
            .unwrap()
            .text
            .contains("ssh hosts only"));
        app.focused_mut().launch = None;
        app.focused_mut().tmux = Some(crate::tmux_app::PaneRef { link: 1, pane: 1 });
        app.w.toast = None;
        drop_files(&mut app, &[PathBuf::from("/tmp/a.txt")]);
        assert_eq!(typed(&app), "");
        assert!(app.w.toast.as_ref().unwrap().text.contains("tmux"));
    }

    #[test]
    fn a_drop_on_a_host_pane_asks_for_the_folder_and_uploads() {
        let host = TempDir::sub("dnd-host");
        let here = TempDir::sub("dnd-here");
        std::fs::create_dir(host.join("srv")).unwrap();
        std::fs::write(here.join("a.txt"), b"alpha").unwrap();
        std::fs::write(here.join("b c.txt"), b"beta").unwrap();
        std::fs::create_dir(here.join("folder")).unwrap();
        let mut app = app_with_host(host.path());
        drop_files(
            &mut app,
            &[
                here.join("a.txt"),
                here.join("b c.txt"),
                here.join("folder"),
            ],
        );
        assert_eq!(card(&app).items.len(), 2, "one card lists both files");
        assert!(app.w.toast.as_ref().unwrap().text.contains("only files"));
        assert_eq!(card(&app).stage, Stage::Connecting);
        let _ = app.view();
        assert!(
            host.join("a.txt").metadata().is_err(),
            "nothing before the answer"
        );
        run_jobs(&mut app);
        assert_eq!(card(&app).stage, Stage::Ready);
        assert_eq!(card(&app).folder, "/", "the login folder at first");
        // A folder that is not one is refused, and nothing is copied.
        let _ = app.update(message(Msg::Folder("/missing".into())));
        let _ = app.update(message(Msg::Submit));
        run_jobs(&mut app);
        assert!(card(&app).error.is_some());
        let _ = app.update(message(Msg::Folder("/srv/\u{7}".into())));
        let _ = app.update(message(Msg::Submit));
        assert!(app.w.dnd.jobs.is_empty());
        assert!(card(&app).error.as_ref().unwrap().contains("control"));
        let _ = app.update(message(Msg::Folder("~/srv".into())));
        let _ = app.update(message(Msg::Submit));
        assert_eq!(card(&app).stage, Stage::Uploading);
        let _ = app.view();
        run_jobs(&mut app);
        assert!(app.w.dnd.card.is_none(), "all done: the card closes");
        assert_eq!(std::fs::read(host.join("srv/a.txt")).unwrap(), b"alpha");
        assert_eq!(std::fs::read(host.join("srv/b c.txt")).unwrap(), b"beta");
        assert!(app
            .w
            .toast
            .as_ref()
            .unwrap()
            .text
            .contains("2 files were uploaded"));
    }

    #[test]
    fn an_upload_never_replaces_without_asking() {
        let host = TempDir::sub("dnd-exists-host");
        let here = TempDir::sub("dnd-exists-here");
        std::fs::write(here.join("a.txt"), b"new").unwrap();
        std::fs::write(here.join("b.txt"), b"new b").unwrap();
        std::fs::write(host.join("a.txt"), b"theirs").unwrap();
        let mut app = app_with_host(host.path());
        drop_files(&mut app, &[here.join("a.txt"), here.join("b.txt")]);
        run_jobs(&mut app);
        key(&mut app, Named::Enter, Modifiers::CTRL);
        run_jobs(&mut app);
        assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"theirs");
        assert_eq!(std::fs::read(host.join("b.txt")).unwrap(), b"new b");
        assert_eq!(card(&app).stage, Stage::Asking);
        assert_eq!(card(&app).items.len(), 1);
        let _ = app.view();
        // Enter keeps the file on the host.
        key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.dnd.card.is_none());
        assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"theirs");
        // Again, and this time Ctrl+Enter replaces.
        drop_files(&mut app, &[here.join("a.txt")]);
        run_jobs(&mut app);
        let _ = app.update(message(Msg::Upload));
        run_jobs(&mut app);
        assert_eq!(card(&app).stage, Stage::Asking);
        key(&mut app, Named::Enter, Modifiers::CTRL);
        run_jobs(&mut app);
        assert!(app.w.dnd.card.is_none());
        assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"new");
    }

    #[test]
    fn replace_never_writes_through_a_link_on_the_host() {
        let host = TempDir::sub("dnd-link-host");
        let here = TempDir::sub("dnd-link-here");
        std::fs::write(here.join("a.txt"), b"dropped").unwrap();
        // Someone else's link in a shared folder, pointing at a file of the user.
        std::fs::write(host.join("victim"), b"precious").unwrap();
        std::os::unix::fs::symlink(host.join("victim"), host.join("a.txt")).unwrap();
        let mut app = app_with_host(host.path());
        drop_files(&mut app, &[here.join("a.txt")]);
        run_jobs(&mut app);
        let _ = app.update(message(Msg::Upload));
        run_jobs(&mut app);
        assert_eq!(card(&app).stage, Stage::Asking);
        key(&mut app, Named::Enter, Modifiers::CTRL);
        run_jobs(&mut app);
        assert_eq!(std::fs::read(host.join("victim")).unwrap(), b"precious");
        assert!(matches!(
            card(&app).items[0].outcome,
            Some(Outcome::Failed(_))
        ));
    }

    #[test]
    fn cancel_stops_the_upload_and_removes_the_partial_file() {
        let host = TempDir::sub("dnd-cancel-host");
        let here = TempDir::sub("dnd-cancel-here");
        std::fs::write(here.join("big.bin"), vec![1u8; 1 << 20]).unwrap();
        let mut app = app_with_host(host.path());
        drop_files(&mut app, &[here.join("big.bin")]);
        run_jobs(&mut app);
        let _ = app.update(message(Msg::Upload));
        assert_eq!(card(&app).stage, Stage::Uploading);
        // Escape in the middle of the copy (after its first chunk) stops it.
        let stop = card(&app).stop.clone();
        let job = app.w.dnd.jobs.pop().expect("the upload");
        let event = job(&mut |_| stop.store(true, Ordering::Relaxed));
        key(&mut app, Named::Escape, Modifiers::empty());
        assert_eq!(card(&app).stage, Stage::Stopping);
        let _ = app.view();
        key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.dnd.card.is_some(), "it waits for the copy to end");
        let _ = app.update(message(Msg::Done(Reply::new(event))));
        assert!(app.w.dnd.card.is_none());
        assert!(
            !host.join("big.bin").exists(),
            "the partial file is removed"
        );
        assert!(app.w.toast.as_ref().unwrap().text.contains("removed"));
        // Stopped before the copy began: nothing was created.
        drop_files(&mut app, &[here.join("big.bin")]);
        run_jobs(&mut app);
        let _ = app.update(message(Msg::Upload));
        key(&mut app, Named::Escape, Modifiers::empty());
        run_jobs(&mut app);
        assert!(app.w.dnd.card.is_none());
        assert!(!host.join("big.bin").exists());
        assert!(app.w.toast.as_ref().unwrap().text.contains("cancelled"));
        // Escape before an upload only closes the card.
        drop_files(&mut app, &[here.join("big.bin")]);
        key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.dnd.card.is_none());
        run_jobs(&mut app);
        assert!(app.w.dnd.card.is_none(), "a late answer opens nothing");
    }

    #[test]
    fn a_live_host_uploads_only_with_ctrl_enter_or_the_red_button() {
        let host = TempDir::sub("dnd-live-host");
        let here = TempDir::sub("dnd-live-here");
        std::fs::write(here.join("a.txt"), b"alpha").unwrap();
        let mut app = app_with_host(host.path());
        app.focused_mut().live = true;
        drop_files(&mut app, &[here.join("a.txt")]);
        run_jobs(&mut app);
        assert!(card(&app).live);
        let _ = app.view();
        // Enter in the field does nothing.
        let _ = app.update(message(Msg::Submit));
        assert_eq!(card(&app).stage, Stage::Ready);
        assert!(app.w.dnd.jobs.is_empty());
        key(&mut app, Named::Enter, Modifiers::CTRL);
        run_jobs(&mut app);
        assert!(app.w.dnd.card.is_none());
        assert_eq!(std::fs::read(host.join("a.txt")).unwrap(), b"alpha");
    }

    #[test]
    fn presentation_mode_masks_the_card() {
        let host = TempDir::sub("dnd-present-host");
        let here = TempDir::sub("dnd-present-here");
        std::fs::write(here.join("a.txt"), b"alpha").unwrap();
        let mut app = app_with_host(host.path());
        app.focused_mut().launch.as_mut().unwrap().host = "10.20.30.40".into();
        app.settings.presentation.mask =
            crate::modules::case::evidence::redact::Category::ALL.to_vec();
        let _ = app.present_toggle();
        drop_files(&mut app, &[here.join("a.txt")]);
        run_jobs(&mut app);
        let host = app.present_text(card(&app).launch.title());
        assert!(!host.contains("10.20.30.40"), "{host}");
        let _ = app.view();
        // A cancelled upload's notice is masked too (an error of the host may name it).
        let gen = card(&app).gen;
        app.w.dnd.card.as_mut().unwrap().stage = Stage::Stopping;
        app.dnd_event(Event::Uploaded {
            gen,
            result: Ok(vec![(
                0,
                Err("The host refused: /srv/10.20.30.40/a.txt".into()),
            )]),
            stopped: true,
        });
        let toast = &app.w.toast.as_ref().unwrap().text;
        assert!(!toast.contains("10.20.30.40"), "{toast}");
    }
}
