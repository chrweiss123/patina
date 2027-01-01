// SPDX-License-Identifier: GPL-3.0-or-later
//! The file browser panel of the sidebar (see `sidebar.rs`, `files.rs`): this computer and
//! the ssh hosts of the open panes, a folder at a time, a preview, download and upload, "cd
//! here" and rename and delete.
//!
//! Nothing changes on a host or here without an explicit action: rename and delete always ask
//! first (in the panel; Ctrl+Enter or the button confirms, Enter and Escape cancel), a copy
//! that would replace a file asks first too. "cd here" only puts `cd '<folder>'` into the
//! focused pane's input (or its input editor), the path of a snippet without Enter: it never
//! runs by itself.
//!
//! Uploads go to the host folder opened last, downloads to the local folder opened last (the
//! home folder at first); the panel names both. One host is connected at a time: opening
//! another one ends the connection to the first. The work runs on a thread each
//! ([`App::files_job`]); its answer comes back to the window as [`Msg::Done`].
//!
//! While it is open, the panel follows the folder of the focused pane (see `modules/files/follow.rs`).

use crate::present_view::{text, text_input};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, image, row, scrollable};
use iced::{Element, Length, Task};

use crate::connection::Launch;
use crate::hosts;
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::modules::case::evidence_list::size_text;
use crate::modules::files::browser::{
    self as files, Copied, Fs, Kind, Listing, Preview, Session, Shared,
};
use crate::overlay;
use crate::sidebar::{self, Content};
use crate::sshmux::Decision;
use crate::theme::{self, dim, ButtonKind};
use crate::{fonts, App, Message, Win};

/// Id of the scrollable of the panel.
const SCROLL: &str = "files-scroll";
/// Id of the field of a new name.
const RENAME_FIELD: &str = "files-rename";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Open the place with this index (0: this computer, then the hosts).
    Place(usize),
    /// Back to the list of places.
    Places,
    /// Read the folder again.
    Reload,
    /// The folder above.
    Up,
    /// Entry `index`: a folder (or link) is opened, a file previewed.
    Open(usize),
    ClosePreview,
    /// The file `index` in a preview pane beside the terminal (see `modules/preview/app.rs`).
    PreviewInPane(usize),
    Download(usize),
    Upload(usize),
    /// `cd` to the highlighted folder (else the open one) into the focused pane's input.
    CdHere,
    /// Ask for a new name of entry `index`.
    Rename(usize),
    RenameInput(String),
    RenameSubmit,
    /// Ask before entry `index` is deleted.
    Delete(usize),
    /// The answer to the open question.
    Confirm,
    Cancel,
    /// The work on a thread answered.
    Done(Reply),
    /// The timer of following the focused pane's folder (see `modules/files/follow.rs`).
    FollowTick,
}

/// An answer of the work on a thread, taken once by the panel (also by a drop's upload,
/// `dnd_app.rs`, with its own events).
pub struct Reply<E = Event>(Arc<Mutex<Option<E>>>);

impl<E> Clone for Reply<E> {
    fn clone(&self) -> Self {
        Reply(self.0.clone())
    }
}

impl<E> Reply<E> {
    pub(crate) fn new(event: E) -> Self {
        Reply(Arc::new(Mutex::new(Some(event))))
    }

    pub(crate) fn take(&self) -> Option<E> {
        self.0.lock().ok().and_then(|mut event| event.take())
    }
}

impl<E> PartialEq for Reply<E> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<E> Eq for Reply<E> {}

impl<E> std::fmt::Debug for Reply<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad("Reply")
    }
}

/// What the work on a thread answers.
pub enum Event {
    Connected {
        gen: u64,
        launch: Launch,
        result: Result<(Shared, String), String>,
    },
    Listed {
        gen: u64,
        dir: String,
        /// Who asked for the listing.
        origin: Origin,
        result: Result<Listing, String>,
    },
    Previewed {
        gen: u64,
        name: String,
        result: Result<Preview, String>,
    },
    /// Bytes copied so far.
    Progress(u64),
    Copied {
        copy: Copy,
        result: Result<Copied, String>,
    },
    /// A rename or delete ended.
    Changed(Result<(), String>),
}

/// Who asked for a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The user, moving around in the panel: a local folder becomes where downloads go.
    User,
    /// Following the focused pane (see `modules/files/follow.rs`), to the place `launch` (`None`: this
    /// computer). The place and folder shown change only once the folder could be listed (a
    /// failure leaves the panel as it was, without a message), and where downloads go never
    /// changes.
    Follow(Option<Launch>),
}

/// A copy between the host `host` and this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Copy {
    Down {
        host: Launch,
        remote: String,
        dir: PathBuf,
        name: String,
    },
    Up {
        host: Launch,
        local: PathBuf,
        dir: String,
        name: String,
    },
}

impl Copy {
    fn name(&self) -> &str {
        match self {
            Copy::Down { name, .. } | Copy::Up { name, .. } => name,
        }
    }

    fn host(&self) -> &Launch {
        match self {
            Copy::Down { host, .. } | Copy::Up { host, .. } => host,
        }
    }
}

/// The question that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Delete { name: String, kind: Kind },
    Rename { name: String, new: String },
    Replace(Copy),
}

/// A copy under way.
pub struct Transfer {
    label: String,
    total: Option<u64>,
    done: u64,
}

/// The place shown.
#[derive(Clone)]
pub struct At {
    /// `None`: this computer.
    pub launch: Option<Launch>,
    pub dir: String,
}

/// The connected host.
struct Remote {
    launch: Launch,
    session: Shared,
    /// Its folder opened last: where uploads go.
    dir: String,
}

/// A preview that is shown.
pub struct Shown {
    pub name: String,
    pub preview: Preview,
    handle: Option<image::Handle>,
}

impl Shown {
    pub fn new(name: String, preview: Preview) -> Shown {
        let handle = match &preview {
            Preview::Image(rgba) => Some(image::Handle::from_rgba(
                rgba.width,
                rgba.height,
                rgba.pixels.clone(),
            )),
            _ => None,
        };
        Shown {
            name,
            preview,
            handle,
        }
    }
}

type Job = Box<dyn FnOnce(&mut dyn FnMut(u64)) -> Event + Send>;

/// The panel's state in one window.
#[derive(Default)]
pub struct State {
    /// The hosts offered besides this computer.
    pub places: Vec<Launch>,
    /// `None`: the list of places.
    pub at: Option<At>,
    pub listing: Listing,
    pub selected: usize,
    /// A connection or listing is under way.
    pub busy: bool,
    pub error: Option<String>,
    pub preview: Option<Shown>,
    pub ask: Option<Ask>,
    /// The entry being renamed and the name typed.
    pub rename: Option<(String, String)>,
    pub transfer: Option<Transfer>,
    gen: u64,
    /// The local folder opened last: where downloads go.
    pub local_dir: Option<String>,
    remote: Option<Remote>,
    /// The folder followed last (see `modules/files/follow.rs`).
    pub(crate) follow: crate::modules::files::follow::Follow,
    /// Tests: the folder of the fake SFTP server reached instead of ssh (never set otherwise).
    pub(crate) fake_root: Option<PathBuf>,
    /// Tests: the work that would run on threads, run by the test.
    #[cfg(test)]
    pub(crate) jobs: Vec<Job>,
}

impl State {
    /// Whether the user is in the middle of something in the panel (a question, a new name, a
    /// copy, a preview, a connection or listing under way): following waits.
    pub(crate) fn follow_busy(&self) -> bool {
        self.ask.is_some()
            || self.rename.is_some()
            || self.transfer.is_some()
            || self.preview.is_some()
            || self.busy
    }

    /// Whether the panel is connected to `launch`'s host (and the connection still works).
    pub(crate) fn connected_to(&self, launch: &Launch) -> bool {
        self.remote
            .as_ref()
            .is_some_and(|remote| same_host(&remote.launch, launch) && !remote.session.broken())
    }
}

impl App {
    /// Whether the module is on: off, nothing of the panel runs and its answers are dropped.
    pub(crate) fn files_enabled(&self) -> bool {
        self.modules.is_enabled(super::ID)
    }

    /// The browser's SFTP connection when it is connected to `launch`'s host (a preview pane
    /// reads over it too).
    pub(crate) fn files_session(&self, launch: &Launch) -> Option<Shared> {
        let state = &self.w.files;
        state
            .connected_to(launch)
            .then(|| state.remote.as_ref().map(|r| r.session.clone()))
            .flatten()
    }
}

fn same_host(a: &Launch, b: &Launch) -> bool {
    hosts::host_key(&a.host) == hosts::host_key(&b.host) && a.user == b.user
}

/// Whether two places (`None`: this computer) are the same.
fn same_place(a: &Option<Launch>, b: &Option<Launch>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_host(a, b),
        _ => false,
    }
}

/// Starts the connection: `ssh … sftp`.
#[cfg(not(test))]
pub(crate) fn spawn(
    program: &str,
    args: &[String],
    _fake: Option<PathBuf>,
) -> Result<Session, String> {
    files::connect(program, args)
}

/// Tests: the fake server, never ssh.
#[cfg(test)]
pub(crate) fn spawn(
    _program: &str,
    _args: &[String],
    fake: Option<PathBuf>,
) -> Result<Session, String> {
    let root = fake.ok_or("tests start no ssh")?;
    let (reader, writer) = crate::sftp::fake::start(&root);
    Session::over(reader, writer)
}

impl App {
    /// Runs `job` on a thread; its answers (progress, then the result) come back to this window.
    #[cfg(not(test))]
    fn files_job(&mut self, job: Job) -> Task<Message> {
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
            Message::For(key, Box::new(panel_message(Msg::Done(Reply::new(event)))))
        })
    }

    /// Tests: the job waits for the test to run it.
    #[cfg(test)]
    fn files_job(&mut self, job: Job) -> Task<Message> {
        self.w.files.jobs.push(job);
        Task::none()
    }

    /// The panel was opened: the hosts of the open ssh panes (each once) are offered.
    pub(crate) fn files_opened(&mut self) {
        let mut places: Vec<Launch> = Vec::new();
        let launches = self
            .windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .filter_map(|pane| pane.launch.clone())
            .chain(self.w.files.remote.as_ref().map(|r| r.launch.clone()));
        for launch in launches {
            if launch.connect.is_ssh() && !places.iter().any(|p| same_host(p, &launch)) {
                places.push(launch);
            }
        }
        let state = &mut self.w.files;
        state.places = places;
        if state.at.is_none() {
            state.selected = state.selected.min(state.places.len());
        }
    }

    /// The options of the host's shared connection, as its panes get them; none while that
    /// connection may be dead (the file browser then logs in on its own, without questions).
    pub(crate) fn files_sharing(&self, launch: &Launch) -> Vec<String> {
        match self.sharing_decision(launch) {
            Decision::Share(options) if !self.joins_suspect(launch) => {
                self.note_shared(launch);
                options
            }
            _ => Vec::new(),
        }
    }

    fn files_fs(&self) -> Option<Fs> {
        let at = self.w.files.at.as_ref()?;
        match &at.launch {
            None => Some(Fs::Local),
            Some(_) => self
                .w
                .files
                .remote
                .as_ref()
                .map(|remote| Fs::Remote(remote.session.clone())),
        }
    }

    /// Lists the folder `dir` of the place shown.
    fn files_list(&mut self, dir: String) -> Task<Message> {
        let Some(fs) = self.files_fs() else {
            return Task::none();
        };
        let state = &mut self.w.files;
        state.gen += 1;
        state.busy = true;
        let gen = state.gen;
        self.files_job(Box::new(move |_| Event::Listed {
            gen,
            result: fs.list(&dir),
            dir,
            origin: Origin::User,
        }))
    }

    fn files_place(&mut self, index: usize) -> Task<Message> {
        let state = &mut self.w.files;
        state.error = None;
        state.preview = None;
        state.ask = None;
        state.rename = None;
        let Some(launch) = index.checked_sub(1).map(|i| state.places.get(i).cloned()) else {
            let dir = state
                .local_dir
                .clone()
                .or_else(|| crate::envpath::home().map(|home| home.display().to_string()))
                .unwrap_or_else(|| "/".to_owned());
            state.at = Some(At {
                launch: None,
                dir: dir.clone(),
            });
            state.listing = Listing::default();
            return self.files_list(dir);
        };
        let Some(launch) = launch else {
            return Task::none();
        };
        let connected = state
            .remote
            .as_ref()
            .filter(|remote| same_host(&remote.launch, &launch))
            .filter(|remote| !remote.session.broken())
            .map(|remote| remote.dir.clone());
        state.at = Some(At {
            launch: Some(launch.clone()),
            dir: connected.clone().unwrap_or_default(),
        });
        state.listing = Listing::default();
        if let Some(dir) = connected {
            return self.files_list(dir);
        }
        // A new connection; the old one ends.
        state.remote = None;
        state.gen += 1;
        state.busy = true;
        let gen = state.gen;
        let fake = state.fake_root.clone();
        let argv = files::argv(&launch, &self.files_sharing(&launch));
        self.files_job(Box::new(move |_| {
            let result = argv
                .and_then(|(program, args)| spawn(&program, &args, fake))
                .and_then(|session| {
                    let shared = Shared::new(session);
                    let home = shared.home()?;
                    Ok((shared, home))
                });
            Event::Connected {
                gen,
                launch,
                result,
            }
        }))
    }

    /// Shows the folder `dir` of this computer (`launch` `None`) or of the connected host
    /// (following the focused pane, see `modules/files/follow.rs`). For a local folder the shell
    /// reported, `kernel` is the shell's folder as the kernel knows it: listed instead unless
    /// `dir` is the same folder (checked with the listing, off the UI thread). The panel moves
    /// there only once the listing is in (see [`Origin::Follow`]).
    pub(crate) fn files_show(
        &mut self,
        launch: Option<Launch>,
        dir: String,
        kernel: Option<String>,
    ) -> Task<Message> {
        let state = &mut self.w.files;
        let (launch, fs) = match launch {
            None => (None, Fs::Local),
            Some(launch) => match &state.remote {
                Some(remote) if same_host(&remote.launch, &launch) => (
                    Some(remote.launch.clone()),
                    Fs::Remote(remote.session.clone()),
                ),
                _ => return Task::none(),
            },
        };
        let kernel = kernel.filter(|_| launch.is_none());
        state.gen += 1;
        state.busy = true;
        let gen = state.gen;
        let list = self.files_job(Box::new(move |_| {
            let dir = crate::modules::files::follow::checked_dir(dir, kernel);
            Event::Listed {
                gen,
                result: fs.list(&dir),
                dir,
                origin: Origin::Follow(launch),
            }
        }));
        Task::batch([list, self.files_scroll()])
    }

    pub(crate) fn files_message(&mut self, message: Msg) -> Task<Message> {
        if !self.files_enabled() {
            return Task::none();
        }
        let task = match message {
            Msg::Place(index) => {
                self.w.files.selected = 0;
                self.files_place(index)
            }
            Msg::Places => {
                let state = &mut self.w.files;
                let back = state.at.take();
                state.preview = None;
                state.ask = None;
                state.rename = None;
                state.error = None;
                state.busy = false;
                state.gen += 1;
                self.files_opened();
                let state = &mut self.w.files;
                state.selected = match back.and_then(|at| at.launch) {
                    Some(launch) => state
                        .places
                        .iter()
                        .position(|p| same_host(p, &launch))
                        .map_or(0, |i| i + 1),
                    None => 0,
                };
                Task::none()
            }
            Msg::Reload => match &self.w.files.at {
                Some(at) if at.launch.is_some() && self.w.files.remote.is_none() => {
                    let index = self.files_place_index();
                    self.files_place(index)
                }
                Some(at) => {
                    let dir = at.dir.clone();
                    self.files_list(dir)
                }
                None => {
                    self.files_opened();
                    Task::none()
                }
            },
            Msg::Up => match &self.w.files.at {
                Some(at) if !at.dir.is_empty() => {
                    let dir = files::parent(&at.dir);
                    self.files_list(dir)
                }
                _ => Task::none(),
            },
            Msg::Open(index) => self.files_open(index),
            Msg::ClosePreview => {
                self.w.files.preview = None;
                Task::none()
            }
            Msg::PreviewInPane(index) => {
                let state = &self.w.files;
                let (Some(at), Some(entry)) = (&state.at, state.listing.entries.get(index)) else {
                    return Task::none();
                };
                if entry.kind != Kind::File {
                    return Task::none();
                }
                let path = files::join(&at.dir, &entry.name);
                let launch = at.launch.clone();
                return self.open_preview(&path, launch);
            }
            Msg::Download(index) => self.files_download(index),
            Msg::Upload(index) => self.files_upload(index),
            Msg::CdHere => return self.files_cd_here(),
            Msg::Rename(index) => {
                let state = &mut self.w.files;
                let Some(entry) = state.listing.entries.get(index) else {
                    return Task::none();
                };
                state.selected = index;
                state.ask = None;
                state.error = None;
                state.rename = Some((entry.name.clone(), entry.name.clone()));
                return iced::widget::operation::focus(iced::widget::Id::from(RENAME_FIELD));
            }
            Msg::RenameInput(value) => {
                if let Some((_, typed)) = &mut self.w.files.rename {
                    *typed = value;
                }
                return Task::none();
            }
            Msg::RenameSubmit => {
                let state = &mut self.w.files;
                let Some((name, new)) = state.rename.clone() else {
                    return Task::none();
                };
                if new == name {
                    state.rename = None;
                } else if let Some(problem) = files::new_name_problem(&new) {
                    state.error = Some(problem.to_owned());
                } else {
                    state.rename = None;
                    state.error = None;
                    state.ask = Some(Ask::Rename { name, new });
                }
                return Task::none();
            }
            Msg::Delete(index) => {
                let state = &mut self.w.files;
                if let Some(entry) = state.listing.entries.get(index) {
                    state.selected = index;
                    state.rename = None;
                    state.ask = Some(Ask::Delete {
                        name: entry.name.clone(),
                        kind: entry.kind,
                    });
                }
                return Task::none();
            }
            Msg::Confirm => return self.files_confirm(),
            Msg::Cancel => {
                self.w.files.ask = None;
                self.w.files.rename = None;
                return Task::none();
            }
            Msg::FollowTick => return self.files_follow_tick(),
            // Answers never move the list (a copy's progress would pull it back all the time).
            Msg::Done(reply) => {
                return match reply.take() {
                    Some(event) => self.files_event(event),
                    None => Task::none(),
                }
            }
        };
        Task::batch([task, self.files_scroll()])
    }

    /// The index of the place shown in the list of places.
    fn files_place_index(&self) -> usize {
        let state = &self.w.files;
        match state.at.as_ref().and_then(|at| at.launch.as_ref()) {
            Some(launch) => state
                .places
                .iter()
                .position(|p| same_host(p, launch))
                .map_or(0, |i| i + 1),
            None => 0,
        }
    }

    fn files_open(&mut self, index: usize) -> Task<Message> {
        let state = &mut self.w.files;
        let (Some(at), Some(entry)) = (&state.at, state.listing.entries.get(index)) else {
            return Task::none();
        };
        state.selected = index;
        let path = files::join(&at.dir, &entry.name);
        let (kind, name) = (entry.kind, entry.name.clone());
        if matches!(kind, Kind::Dir | Kind::Link) {
            state.preview = None;
            // A link that is no folder fails to list and says so.
            return self.files_list(path);
        }
        let Some(fs) = self.files_fs() else {
            return Task::none();
        };
        // The listing's generation: a folder opened meanwhile drops the preview.
        let gen = self.w.files.gen;
        self.files_job(Box::new(move |_| Event::Previewed {
            gen,
            name,
            result: fs.preview(&path),
        }))
    }

    /// Starts `copy` (`replace`: the user said yes to replacing the target).
    fn files_copy(&mut self, copy: Copy, replace: bool, total: Option<u64>) -> Task<Message> {
        let state = &mut self.w.files;
        if state.transfer.is_some() {
            self.show_toast(
                crate::modules::files::t("a-copy-is-under-way-wait-for-it-to-end").to_owned(),
            );
            return Task::none();
        }
        // The host of the copy may have been left for another one meanwhile.
        let Some(session) = state
            .remote
            .as_ref()
            .filter(|remote| same_host(&remote.launch, copy.host()))
            .map(|remote| remote.session.clone())
        else {
            state.error = Some(
                crate::modules::files::t("the-host-of-this-copy-is-no-longer-connected").to_owned(),
            );
            return Task::none();
        };
        let label = match &copy {
            Copy::Down { name, .. } => {
                crate::modules::files::ta("downloading-name", &[("name", &shown(name))])
            }
            Copy::Up { name, .. } => {
                crate::modules::files::ta("uploading-name", &[("name", &shown(name))])
            }
        };
        state.transfer = Some(Transfer {
            label,
            total,
            done: 0,
        });
        self.files_job(Box::new(move |progress| {
            let result = match &copy {
                Copy::Down {
                    remote, dir, name, ..
                } => files::download(&session, remote, dir, name, replace, progress),
                Copy::Up {
                    local, dir, name, ..
                } => files::upload(&session, local, dir, name, replace, progress),
            };
            Event::Copied { copy, result }
        }))
    }

    fn files_download(&mut self, index: usize) -> Task<Message> {
        let state = &self.w.files;
        let (Some(at), Some(entry)) = (&state.at, state.listing.entries.get(index)) else {
            return Task::none();
        };
        let Some(host) = at.launch.clone() else {
            return Task::none();
        };
        if !matches!(entry.kind, Kind::File | Kind::Link) {
            return Task::none();
        }
        let dir = self.files_download_dir();
        let copy = Copy::Down {
            host,
            remote: files::join(&at.dir, &entry.name),
            dir,
            name: entry.name.clone(),
        };
        let total = entry.size;
        self.w.files.selected = index;
        self.files_copy(copy, false, total)
    }

    /// Where downloads go: the local folder opened last, else the home folder.
    fn files_download_dir(&self) -> PathBuf {
        self.w
            .files
            .local_dir
            .as_ref()
            .map(PathBuf::from)
            .or_else(crate::envpath::home)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    fn files_upload(&mut self, index: usize) -> Task<Message> {
        let state = &self.w.files;
        let (Some(at), Some(entry)) = (&state.at, state.listing.entries.get(index)) else {
            return Task::none();
        };
        if at.launch.is_some() || entry.kind != Kind::File {
            return Task::none();
        }
        let Some(remote) = &state.remote else {
            self.show_toast(
                crate::modules::files::t("open-a-host-first-uploads-go-to-the-folder").to_owned(),
            );
            return Task::none();
        };
        let copy = Copy::Up {
            host: remote.launch.clone(),
            local: PathBuf::from(files::join(&at.dir, &entry.name)),
            dir: remote.dir.clone(),
            name: entry.name.clone(),
        };
        let total = entry.size;
        self.w.files.selected = index;
        self.files_copy(copy, false, total)
    }

    /// `cd '<folder>'` into the focused pane's input, never with Enter; the keyboard goes back
    /// to the terminal for the user to press it.
    fn files_cd_here(&mut self) -> Task<Message> {
        let state = &self.w.files;
        let Some(at) = &state.at else {
            return Task::none();
        };
        let path = match state.listing.entries.get(state.selected) {
            Some(entry) if entry.kind == Kind::Dir => files::join(&at.dir, &entry.name),
            _ => at.dir.clone(),
        };
        if path.is_empty() {
            return Task::none();
        }
        let Some(command) = files::cd_command(&path) else {
            self.show_toast(
                crate::modules::files::t("this-path-has-control-characters-it-is-not").to_owned(),
            );
            return Task::none();
        };
        self.w.sidebar.focused = false;
        self.snippet_send(command, false)
    }

    fn files_confirm(&mut self) -> Task<Message> {
        let Some(ask) = self.w.files.ask.take() else {
            return Task::none();
        };
        if let Ask::Replace(copy) = ask {
            return self.files_copy(copy, true, None);
        }
        let (Some(fs), Some(at)) = (self.files_fs(), self.w.files.at.clone()) else {
            return Task::none();
        };
        self.w.files.busy = true;
        self.files_job(Box::new(move |_| {
            Event::Changed(match ask {
                Ask::Delete { name, kind } => fs.delete(&files::join(&at.dir, &name), kind),
                Ask::Rename { name, new } => fs.rename(&at.dir, &name, &new),
                Ask::Replace(_) => Ok(()),
            })
        }))
    }

    /// An error of the work: shown; a broken connection is dropped (the next try connects anew).
    fn files_failed(&mut self, error: String) {
        self.files_drop_broken();
        self.w.files.error = Some(error);
    }

    /// Forgets the connection to the host if it broke.
    fn files_drop_broken(&mut self) {
        let state = &mut self.w.files;
        if state
            .remote
            .as_ref()
            .is_some_and(|remote| remote.session.broken())
        {
            state.remote = None;
        }
    }

    fn files_event(&mut self, event: Event) -> Task<Message> {
        let gen = self.w.files.gen;
        match event {
            Event::Connected {
                gen: answered,
                launch,
                result,
            } if answered == gen => {
                self.w.files.busy = false;
                match result {
                    Ok((session, home)) => {
                        self.w.files.remote = Some(Remote {
                            launch,
                            session,
                            dir: home.clone(),
                        });
                        return self.files_list(home);
                    }
                    Err(error) => self.files_failed(error),
                }
            }
            Event::Listed {
                gen: answered,
                dir,
                origin,
                result,
            } if answered == gen => {
                let state = &mut self.w.files;
                state.busy = false;
                match result {
                    Ok(listing) => {
                        if let Origin::Follow(launch) = &origin {
                            if !state
                                .at
                                .as_ref()
                                .is_some_and(|at| same_place(&at.launch, launch))
                            {
                                state.listing = Listing::default();
                                state.selected = 0;
                                state.at = Some(At {
                                    launch: launch.clone(),
                                    dir: String::new(),
                                });
                            }
                        }
                        let Some(at) = &mut state.at else {
                            return Task::none();
                        };
                        if at.dir != dir {
                            state.selected = 0;
                            state.preview = None;
                            // A rename or delete names an entry of the folder left; confirmed
                            // now, it would hit the entry of that name here.
                            state.rename = None;
                            if !matches!(state.ask, Some(Ask::Replace(_))) {
                                state.ask = None;
                            }
                        }
                        at.dir = dir.clone();
                        match &at.launch {
                            // Downloads go where the user went, never where following went.
                            None if origin == Origin::User => state.local_dir = Some(dir),
                            None => {}
                            Some(_) => {
                                if let Some(remote) = &mut state.remote {
                                    remote.dir = dir;
                                }
                            }
                        }
                        state.selected =
                            state.selected.min(listing.entries.len().saturating_sub(1));
                        state.listing = listing;
                        state.error = None;
                    }
                    Err(error) if origin == Origin::User => self.files_failed(error),
                    // Following a folder that cannot be listed: the panel stays where it was.
                    Err(_) => self.files_drop_broken(),
                }
            }
            Event::Previewed {
                gen: answered,
                name,
                result,
            } if answered == gen => match result {
                Ok(preview) => self.w.files.preview = Some(Shown::new(name, preview)),
                Err(error) => self.files_failed(error),
            },
            Event::Connected { .. } | Event::Listed { .. } | Event::Previewed { .. } => {}
            Event::Progress(done) => {
                if let Some(transfer) = &mut self.w.files.transfer {
                    transfer.done = done;
                }
            }
            Event::Copied { copy, result } => {
                self.w.files.transfer = None;
                match result {
                    Ok(Copied::Done(bytes)) => {
                        let message = match &copy {
                            Copy::Down { .. } => tr("Downloaded {name} ({size})."),
                            Copy::Up { .. } => tr("Uploaded {name} ({size})."),
                        };
                        self.show_toast(fill(
                            message,
                            &[("name", &shown(copy.name())), ("size", &size_text(bytes))],
                        ));
                        return self.files_message(Msg::Reload);
                    }
                    Ok(Copied::Exists) => self.w.files.ask = Some(Ask::Replace(copy)),
                    Err(error) => self.files_failed(error),
                }
            }
            Event::Changed(result) => {
                self.w.files.busy = false;
                match result {
                    Ok(()) => return self.files_message(Msg::Reload),
                    Err(error) => self.files_failed(error),
                }
            }
        }
        Task::none()
    }

    /// Keeps the highlighted row in view.
    fn files_scroll(&self) -> Task<Message> {
        crate::focus::scroll_into_view(SCROLL.into(), row_id(self.w.files.selected))
    }

    /// The panel's keys while the sidebar has the keyboard (see the hint of the panel). `None`:
    /// not one of them.
    pub(crate) fn files_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let state = &self.w.files;
        // A question takes every key: Ctrl+Enter confirms, Enter and Escape cancel.
        if state.ask.is_some() {
            let message = match key {
                Key::Named(Named::Enter) if modifiers.control() => Msg::Confirm,
                Key::Named(Named::Enter | Named::Escape) => Msg::Cancel,
                _ => return Some(Task::none()),
            };
            return Some(self.files_message(message));
        }
        if matches!(key, Key::Named(Named::Escape)) {
            if state.rename.is_some() {
                return Some(self.files_message(Msg::Cancel));
            }
            if state.preview.is_some() {
                return Some(self.files_message(Msg::ClosePreview));
            }
            return None;
        }
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        let rows = match state.at {
            Some(_) => state.listing.entries.len(),
            None => state.places.len() + 1,
        };
        let selected = state.selected;
        let last = rows.saturating_sub(1);
        let message = match key {
            Key::Named(Named::ArrowUp) => {
                self.w.files.selected = selected.saturating_sub(1);
                return Some(self.files_scroll());
            }
            Key::Named(Named::ArrowDown) => {
                self.w.files.selected = (selected + 1).min(last);
                return Some(self.files_scroll());
            }
            Key::Named(Named::Home) => {
                self.w.files.selected = 0;
                return Some(self.files_scroll());
            }
            Key::Named(Named::End) => {
                self.w.files.selected = last;
                return Some(self.files_scroll());
            }
            Key::Named(Named::Enter | Named::Space) if rows > 0 => match state.at {
                Some(_) => Msg::Open(selected),
                None => Msg::Place(selected),
            },
            Key::Named(Named::F5) => Msg::Reload,
            _ if state.at.is_none() => return None,
            Key::Named(Named::Backspace) => Msg::Up,
            Key::Named(Named::F2) if rows > 0 => Msg::Rename(selected),
            Key::Named(Named::Delete) if rows > 0 => Msg::Delete(selected),
            Key::Character(c) => match c.to_lowercase().as_str() {
                "d" => Msg::Download(selected),
                "u" => Msg::Upload(selected),
                "c" => Msg::CdHere,
                _ => return None,
            },
            _ => return None,
        };
        Some(self.files_message(message))
    }

    /// What the sidebar shows for the file browser.
    pub(crate) fn files_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let state = &win.files;
        let mut buttons = Vec::new();
        let Some(at) = &state.at else {
            buttons.push(sidebar::header_button(
                Glyph::Clock,
                tr("Read again"),
                panel_message(Msg::Reload),
            ));
            return Content {
                title: tr("Files").to_owned(),
                buttons,
                body: places_body(state),
                hint: crate::modules::files::t("choose-enter-open-esc-terminal").to_owned(),
            };
        };
        buttons.push(sidebar::header_button(
            Glyph::List,
            crate::modules::files::t("all-places"),
            panel_message(Msg::Places),
        ));
        buttons.push(sidebar::header_button(
            Glyph::ArrowUp,
            crate::modules::files::t("folder-above"),
            panel_message(Msg::Up),
        ));
        buttons.push(sidebar::header_button(
            Glyph::Clock,
            tr("Read again"),
            panel_message(Msg::Reload),
        ));
        let t = theme::tokens();
        let mut top: Vec<Element<'a, Message>> = vec![text(shown(&at.dir))
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(t.text_secondary)
            .into()];
        if let Some(error) = &state.error {
            top.push(overlay::hint_colored(error.clone(), t.copper_text));
        }
        if let Some(transfer) = &state.transfer {
            let done = match transfer.total {
                Some(total) if total > 0 => crate::modules::files::ta(
                    "done-of-total",
                    &[
                        ("done", &size_text(transfer.done)),
                        ("total", &size_text(total)),
                    ],
                ),
                _ => size_text(transfer.done),
            };
            top.push(overlay::hint(format!("{} {done}", transfer.label)));
        }
        if let Some(ask) = &state.ask {
            top.push(ask_box(ask, at));
        }
        if let Some((name, typed)) = &state.rename {
            top.push(rename_box(name, typed));
        }
        if let Some(shown) = &state.preview {
            top.push(preview_box(shown));
        }
        let mut rows: Vec<Element<'a, Message>> = Vec::new();
        if state.busy && state.listing.entries.is_empty() {
            rows.push(overlay::hint(tr("Reading…")));
        } else if state.listing.entries.is_empty() && state.error.is_none() {
            rows.push(overlay::hint(crate::modules::files::t(
                "this-folder-is-empty",
            )));
        }
        for (index, entry) in state.listing.entries.iter().enumerate() {
            rows.push(entry_row(index, entry, index == state.selected));
        }
        if state.listing.more {
            rows.push(overlay::hint(crate::modules::files::ta(
                "only-the-first-count-entries-are-listed",
                &[("count", &crate::sftp::MAX_LISTING.to_string())],
            )));
        }
        if state.listing.skipped > 0 {
            rows.push(overlay::hint(crate::modules::files::tn(
                "count-entries-with-unusable-names-are-not",
                state.listing.skipped,
            )));
        }
        let list = scrollable(column(rows).spacing(dim::space_xs()))
            .id(SCROLL)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill);
        let mut body = column(top).spacing(dim::space_s());
        body = body.push(list);
        body = body.push(self.files_actions(state, at));
        Content {
            title: match &at.launch {
                Some(launch) => hosts::printable(&launch.title()),
                None => tr("This computer").to_owned(),
            },
            buttons,
            body: body.into(),
            hint: crate::modules::files::t("enter-open-up-d-download-u-upload-c-cd-f2").to_owned(),
        }
    }

    /// The buttons for the highlighted entry and where copies go.
    fn files_actions<'a>(&'a self, state: &'a State, at: &'a At) -> Element<'a, Message> {
        let entry = state.listing.entries.get(state.selected);
        let index = state.selected;
        let mut buttons: Vec<Element<'a, Message>> = Vec::new();
        let action = |label: &'static str, message: Msg| {
            overlay::compact_action(label, ButtonKind::Secondary, Some(panel_message(message)))
        };
        buttons.push(action(crate::modules::files::t("cd-here"), Msg::CdHere));
        let remote = at.launch.is_some();
        let target = if remote {
            if entry.is_some_and(|entry| matches!(entry.kind, Kind::File | Kind::Link)) {
                buttons.push(action(
                    crate::modules::files::t("download"),
                    Msg::Download(index),
                ));
            }
            crate::modules::files::ta(
                "downloads-go-to-folder",
                &[(
                    "folder",
                    &shown(&self.files_download_dir().display().to_string()),
                )],
            )
        } else {
            match &state.remote {
                Some(remote) => {
                    if entry.is_some_and(|entry| entry.kind == Kind::File) {
                        buttons.push(action(tr("Upload"), Msg::Upload(index)));
                    }
                    crate::modules::files::ta(
                        "uploads-go-to-host-folder",
                        &[
                            ("host", &hosts::printable(&remote.launch.title())),
                            ("folder", &shown(&remote.dir)),
                        ],
                    )
                }
                None => crate::modules::files::t("open-a-host-to-upload-to-it").to_owned(),
            }
        };
        if entry.is_some_and(|entry| entry.kind == Kind::File) && self.preview_enabled() {
            buttons.push(action(
                crate::modules::files::t("preview-in-pane"),
                Msg::PreviewInPane(index),
            ));
        }
        if entry.is_some() {
            buttons.push(action(
                crate::modules::files::t("rename"),
                Msg::Rename(index),
            ));
            buttons.push(action(tr("Delete"), Msg::Delete(index)));
        }
        column![
            overlay::divider(),
            row(buttons).spacing(dim::space_xs()).wrap(),
            text(target)
                .size(dim::font_small())
                .color(theme::tokens().text_tertiary),
        ]
        .spacing(dim::space_xs())
        .into()
    }
}

/// A name or path from a host or a folder, safe to show (control and hidden characters `?`).
fn shown(name: &str) -> String {
    hosts::printable_max(name, 4096)
}

fn places_body(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if let Some(error) = &state.error {
        rows.push(overlay::hint_colored(
            error.clone(),
            theme::tokens().copper_text,
        ));
    }
    let labels = std::iter::once(tr("This computer").to_owned()).chain(
        state
            .places
            .iter()
            .map(|launch| hosts::printable(&launch.title())),
    );
    for (index, label) in labels.enumerate() {
        rows.push(place_row(index, label, index == state.selected));
    }
    if state.places.is_empty() {
        rows.push(overlay::hint(crate::modules::files::t(
            "the-hosts-of-open-ssh-panes-are-listed-here",
        )));
    }
    scrollable(column(rows).spacing(dim::space_xs()))
        .id(SCROLL)
        .direction(theme::scroll_vertical())
        .style(theme::scrollbar_style)
        .height(Length::Fill)
        .into()
}

fn place_row(index: usize, label: String, selected: bool) -> Element<'static, Message> {
    let row = button(
        text(label)
            .size(dim::font_ui())
            .wrapping(text::Wrapping::None),
    )
    .on_press(panel_message(Msg::Place(index)))
    .width(Length::Fill)
    .padding([dim::space_s(), dim::space_m()])
    .style(overlay::row_style(selected, dim::radius_button()));
    container(row).id(row_id(index)).into()
}

fn entry_row(index: usize, entry: &files::Entry, selected: bool) -> Element<'_, Message> {
    let t = theme::tokens();
    let name = match entry.kind {
        Kind::Dir => format!("{}/", shown(&entry.name)),
        Kind::Link => format!("{} →", shown(&entry.name)),
        _ => shown(&entry.name),
    };
    let size = entry.size.map(size_text).unwrap_or_default();
    let label = row![
        text(name)
            .size(dim::font_ui())
            .wrapping(text::Wrapping::None)
            .width(Length::Fill),
        text(size).size(dim::font_small()).color(t.text_tertiary),
    ]
    .spacing(dim::space_s());
    let row = button(label)
        .on_press(panel_message(Msg::Open(index)))
        .width(Length::Fill)
        .padding([dim::space_xs(), dim::space_m()])
        .style(overlay::row_style(selected, dim::radius_button()));
    container(row).id(row_id(index)).into()
}

/// The open question with its two buttons.
fn ask_box<'a>(ask: &'a Ask, at: &'a At) -> Element<'a, Message> {
    let place = match &at.launch {
        Some(launch) => hosts::printable(&launch.title()),
        None => tr("this computer").to_owned(),
    };
    let (question, yes) = match ask {
        Ask::Delete { name, kind } => {
            let mut question = crate::modules::files::ta(
                "delete-name-on-place-this-cannot-be-undone",
                &[("name", &shown(name)), ("place", &place)],
            );
            if *kind == Kind::Dir {
                question = format!(
                    "{question} {}",
                    crate::modules::files::t("only-an-empty-folder-can-be-deleted")
                );
            }
            (question, tr("Delete"))
        }
        Ask::Rename { name, new } => (
            crate::modules::files::ta(
                "rename-name-to-new-on-place",
                &[
                    ("name", &shown(name)),
                    ("new", &shown(new)),
                    ("place", &place),
                ],
            ),
            crate::modules::files::t("rename"),
        ),
        Ask::Replace(copy) => (
            crate::modules::files::ta(
                "name-exists-already-there-replace-it",
                &[("name", &shown(copy.name()))],
            ),
            tr("Replace"),
        ),
    };
    overlay::inset(
        column![
            text(question).size(dim::font_ui()),
            row![
                overlay::compact_action(
                    tr("Cancel"),
                    ButtonKind::Secondary,
                    Some(panel_message(Msg::Cancel)),
                ),
                overlay::compact_action(
                    yes,
                    ButtonKind::Primary,
                    Some(panel_message(Msg::Confirm))
                ),
            ]
            .spacing(dim::space_s()),
            text(crate::modules::files::t(
                "ctrl-enter-confirms-enter-or-esc-cancels"
            ))
            .size(dim::font_small())
            .color(theme::tokens().text_tertiary),
        ]
        .spacing(dim::space_s()),
    )
    .padding(dim::space_m())
    .width(Length::Fill)
    .into()
}

fn rename_box<'a>(name: &'a str, typed: &'a str) -> Element<'a, Message> {
    let input = text_input(name, typed)
        .id(iced::widget::Id::from(RENAME_FIELD))
        .on_input(|value| panel_message(Msg::RenameInput(value)))
        .on_submit(panel_message(Msg::RenameSubmit))
        .size(dim::font_ui())
        .padding(dim::scaled(8.0))
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button()));
    column![
        text(crate::modules::files::ta(
            "new-name-for-name",
            &[("name", &shown(name))]
        ))
        .size(dim::font_small()),
        input,
    ]
    .spacing(dim::space_xs())
    .into()
}

fn preview_box(shown_preview: &Shown) -> Element<'_, Message> {
    let content: Element<'_, Message> = match (&shown_preview.preview, &shown_preview.handle) {
        // Presentation mode: a picture can show as much as any text (the box stays).
        (Preview::Image(_), Some(_)) if crate::present_view::generation().is_some() => {
            overlay::hint(tr(crate::graphics::paint::HIDDEN_LABEL))
        }
        (Preview::Image(_), Some(handle)) => image(handle.clone()).width(Length::Fill).into(),
        (
            Preview::Text {
                text: body,
                truncated,
            },
            _,
        ) => {
            let mut column = column![text(body.as_str())
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT)];
            if *truncated {
                column = column.push(overlay::hint(fill(
                    tr("Only the first {size} are shown."),
                    &[("size", &size_text(files::PREVIEW_TEXT))],
                )));
            }
            column.into()
        }
        (Preview::TooLarge, _) => {
            overlay::hint(crate::modules::files::t("too-large-for-a-preview"))
        }
        _ => overlay::hint(tr("No preview for this kind of file.")),
    };
    let header = row![
        text(shown(&shown_preview.name))
            .size(dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill),
        overlay::compact_action(
            tr("Close"),
            ButtonKind::Ghost,
            Some(panel_message(Msg::ClosePreview)),
        ),
    ]
    .align_y(iced::Alignment::Center);
    column![
        header,
        overlay::inset(
            scrollable(content)
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style)
        )
        .padding(dim::space_s())
        .height(Length::Fixed(dim::scaled(200.0)))
        .width(Length::Fill)
        .style(overlay::inset_style(dim::radius_button())),
    ]
    .spacing(dim::space_xs())
    .into()
}

fn row_id(index: usize) -> iced::widget::Id {
    iced::widget::Id::from(format!("files-row-{index}"))
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Files(message))
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::hosts::Connect;
    use std::path::Path;

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;
    use crate::test_dir::TempDir;
    use crate::test_env::key_press as press;

    /// Runs the work the panel started, as its threads would, until none is left.
    pub(crate) fn run_jobs(app: &mut App) {
        for _ in 0..20 {
            let jobs = std::mem::take(&mut app.w.files.jobs);
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                let mut progress = Vec::new();
                let event = job(&mut |done| progress.push(done));
                for done in progress {
                    let _ = app.update(panel_message(Msg::Done(Reply::new(Event::Progress(done)))));
                }
                let _ = app.update(panel_message(Msg::Done(Reply::new(event))));
            }
        }
        panic!("the work never ends");
    }

    pub(crate) fn key(app: &mut App, named: Named, modifiers: Modifiers) {
        let _ = app.update(press(Key::Named(named), modifiers, None));
    }

    fn letter(app: &mut App, c: &str) {
        let _ = app.update(press(Key::Character(c.into()), Modifiers::empty(), Some(c)));
    }

    pub(crate) fn ui(app: &mut App, message: Msg) {
        let _ = app.update(panel_message(message));
    }

    /// Ctrl+Shift+Alt+F.
    pub(crate) fn shortcut(app: &mut App) {
        let _ = app.update(press(
            Key::Character("F".into()),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
            None,
        ));
    }

    /// An app whose focused pane is a host pane for `admin@web01`; the file browser reaches
    /// the fake SFTP server on `host` instead of ssh, and downloads go to `local`.
    pub(crate) fn app_with_host(host: &Path, local: &Path) -> App {
        let mut app = crate::test_env::app();
        app.focused_mut().launch = Some(Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: Some("admin".into()),
            connect: Connect::Ssh,
        });
        app.w.files.fake_root = Some(host.to_path_buf());
        app.w.files.local_dir = Some(local.display().to_string());
        app
    }

    /// Opens the panel and the host, and reads its login folder.
    pub(crate) fn open_host(app: &mut App) {
        shortcut(app);
        assert!(app.w.sidebar.shows(sidebar::Panel::Files) && app.w.sidebar.focused);
        assert_eq!(
            app.w.files.places.len(),
            1,
            "the host of the pane is offered"
        );
        key(app, Named::ArrowDown, Modifiers::empty());
        key(app, Named::Enter, Modifiers::empty());
        run_jobs(app);
        let at = app.w.files.at.as_ref().expect("a place is open");
        assert!(at.launch.is_some());
        assert_eq!(at.dir, "/");
    }

    pub(crate) fn names(app: &App) -> Vec<String> {
        app.w
            .files
            .listing
            .entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect()
    }

    pub(crate) fn select(app: &mut App, name: &str) {
        let index = names(app).iter().position(|n| n == name).expect(name);
        app.w.files.selected = index;
    }

    #[test]
    fn a_file_of_the_host_opens_in_a_preview_pane_over_the_browsers_connection() {
        let host = TempDir::sub("files-preview-host");
        let local = TempDir::sub("files-preview-local");
        std::fs::write(host.join("notes.md"), b"# Hi\n").unwrap();
        let mut app = app_with_host(host.path(), local.path());
        shortcut(&mut app);
        key(&mut app, Named::ArrowDown, Modifiers::empty());
        key(&mut app, Named::Enter, Modifiers::empty());
        run_jobs(&mut app);
        select(&mut app, "notes.md");
        let index = app.w.files.selected;
        let panes = app.tab().panes.len();
        ui(&mut app, Msg::PreviewInPane(index));
        assert_eq!(app.tab().panes.len(), panes + 1);
        let id = app.focused().id;
        let preview = &app.previews[&id];
        assert_eq!(preview.state.path, "/notes.md");
        // The browser is connected to the host: its connection is used, no second one.
        assert!(preview.has_connection());
        // A folder is no preview.
        let before = app.tab().panes.len();
        std::fs::create_dir(host.join("dir")).unwrap();
        ui(&mut app, Msg::Reload);
        run_jobs(&mut app);
        select(&mut app, "dir");
        let index = app.w.files.selected;
        ui(&mut app, Msg::PreviewInPane(index));
        assert_eq!(app.tab().panes.len(), before);
    }

    #[test]
    fn the_file_browser_follows_the_folder_a_host_pane_reports() {
        let host = TempDir::sub("files-follow-host");
        let local = TempDir::sub("files-follow-local");
        for dir in ["logs", "etc", "other"] {
            std::fs::create_dir(host.join(dir)).unwrap();
        }
        std::fs::write(host.join("logs/today.log"), b"x").unwrap();
        let mut app = app_with_host(host.path(), local.path());
        let report = |app: &mut App, host: &str, path: &str| {
            app.focused().session.report_cwd_for_test(
                crate::osc7::Cwd {
                    host: host.into(),
                    path: path.into(),
                },
                true,
            );
            ui(app, Msg::FollowTick);
            run_jobs(app);
        };
        let dir = |app: &App| app.w.files.at.as_ref().map(|at| at.dir.clone());
        // Before the panel is connected to the host, nothing is followed (and nothing connects).
        shortcut(&mut app);
        report(&mut app, "web01", "/logs");
        assert!(app.w.files.at.is_none());
        assert!(app.w.files.jobs.is_empty());
        key(&mut app, Named::ArrowDown, Modifiers::empty());
        key(&mut app, Named::Enter, Modifiers::empty());
        run_jobs(&mut app);
        assert_eq!(dir(&app).as_deref(), Some("/"));
        // Connected: the report is followed at the next look.
        ui(&mut app, Msg::FollowTick);
        run_jobs(&mut app);
        assert_eq!(dir(&app).as_deref(), Some("/logs"));
        assert_eq!(names(&app), ["today.log"]);
        // A folder moved to by hand stays until the pane's folder changes.
        ui(&mut app, Msg::Up);
        run_jobs(&mut app);
        ui(&mut app, Msg::FollowTick);
        run_jobs(&mut app);
        assert_eq!(dir(&app).as_deref(), Some("/"));
        // Another host in the report (a hop from the pane): ignored.
        report(&mut app, "db1", "/etc");
        assert_eq!(dir(&app).as_deref(), Some("/"));
        // While a question is open the change waits, then it is taken.
        select(&mut app, "other");
        let other = app.w.files.selected;
        ui(&mut app, Msg::Delete(other));
        report(&mut app, "web01.example.org", "/etc");
        assert_eq!(dir(&app).as_deref(), Some("/"));
        assert!(app.w.files.ask.is_some());
        ui(&mut app, Msg::Cancel);
        ui(&mut app, Msg::FollowTick);
        run_jobs(&mut app);
        assert_eq!(dir(&app).as_deref(), Some("/etc"));
        // Switched off: nothing follows.
        app.settings.terminal.files_follow = false;
        report(&mut app, "web01", "/other");
        assert_eq!(dir(&app).as_deref(), Some("/etc"));
        assert!(host.join("other").exists());
    }

    /// An app whose focused pane is a local shell that shows its folder (waited for), with the
    /// panel open; downloads go to `downloads`.
    fn app_with_local_shell(downloads: &Path) -> App {
        let mut app = crate::test_env::app();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.focused().shows_local_folder() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(app.focused().shows_local_folder());
        app.w.files.local_dir = Some(downloads.display().to_string());
        shortcut(&mut app);
        app
    }

    fn report_local(app: &mut App, path: &Path, from_shell: bool) {
        app.focused().session.report_cwd_for_test(
            crate::osc7::Cwd {
                host: String::new(),
                path: path.display().to_string(),
            },
            from_shell,
        );
        ui(app, Msg::FollowTick);
        run_jobs(app);
    }

    #[test]
    fn a_folder_an_ssh_session_reported_is_not_followed_as_local() {
        let downloads = TempDir::sub("files-follow-downloads");
        let spoofed = TempDir::sub("files-follow-spoofed");
        std::fs::write(spoofed.join("id_ed25519"), b"x").unwrap();
        let mut app = app_with_local_shell(downloads.path());
        let kernel = app
            .focused()
            .session
            .working_directory()
            .expect("the shell's folder")
            .display()
            .to_string();
        let dir = |app: &App| app.w.files.at.as_ref().map(|at| at.dir.clone());
        // Reported while ssh was in front (the session has ended since): the shell's own
        // folder is shown, not the report.
        report_local(&mut app, spoofed.path(), false);
        assert_eq!(dir(&app), Some(kernel.clone()));
        // Reported "by the shell" but not the shell's folder (output read late): the same.
        report_local(&mut app, spoofed.path(), true);
        assert_eq!(dir(&app), Some(kernel.clone()));
        assert!(!names(&app).contains(&"id_ed25519".to_owned()));
        // Following never moved where downloads go.
        assert_eq!(app.files_download_dir(), downloads.path().to_path_buf());
    }

    #[test]
    fn following_changes_the_folder_shown_but_not_where_downloads_go() {
        let downloads = TempDir::sub("files-follow-dl");
        let elsewhere = TempDir::sub("files-follow-elsewhere");
        std::fs::write(elsewhere.join("seen.txt"), b"x").unwrap();
        let mut app = app_with_local_shell(downloads.path());
        let shown = elsewhere.display().to_string();
        let _ = app.files_show(None, shown.clone(), None);
        run_jobs(&mut app);
        let at = app.w.files.at.as_ref().expect("a place is open");
        assert!(at.launch.is_none());
        assert_eq!(at.dir, shown);
        assert_eq!(names(&app), ["seen.txt"]);
        assert_eq!(app.w.files.local_dir, Some(downloads.display().to_string()));
        assert_eq!(app.files_download_dir(), downloads.path().to_path_buf());
        // A folder opened by hand is where downloads go from then on.
        ui(&mut app, Msg::Up);
        run_jobs(&mut app);
        let parent = elsewhere.path().parent().unwrap().display().to_string();
        assert_eq!(app.w.files.local_dir, Some(parent));
    }

    #[test]
    fn a_followed_folder_that_cannot_be_listed_keeps_the_panel_where_it_was() {
        let downloads = TempDir::sub("files-follow-keep-dl");
        let here = TempDir::sub("files-follow-keep");
        std::fs::write(here.join("kept.txt"), b"x").unwrap();
        let mut app = app_with_local_shell(downloads.path());
        let _ = app.files_show(None, here.display().to_string(), None);
        run_jobs(&mut app);
        assert_eq!(names(&app), ["kept.txt"]);
        let gone = here.join("gone").display().to_string();
        let _ = app.files_show(None, gone, None);
        run_jobs(&mut app);
        let at = app.w.files.at.as_ref().expect("a place is open");
        assert_eq!(at.dir, here.display().to_string());
        assert_eq!(names(&app), ["kept.txt"]);
        assert_eq!(app.w.files.error, None);
        assert!(!app.w.files.busy);
    }

    #[test]
    fn the_file_browser_asks_before_deleting() {
        let host = TempDir::sub("files-app-host");
        let local = TempDir::sub("files-app-local");
        std::fs::create_dir(host.join("keep")).unwrap();
        std::fs::write(host.join("victim.txt"), b"precious").unwrap();
        let mut app = app_with_host(host.path(), local.path());
        open_host(&mut app);
        assert_eq!(names(&app), ["keep", "victim.txt"]);
        let _ = app.view();
        // The Delete key only asks.
        select(&mut app, "victim.txt");
        key(&mut app, Named::Delete, Modifiers::empty());
        assert!(matches!(app.w.files.ask, Some(Ask::Delete { .. })));
        let _ = app.view();
        assert!(
            app.w.files.jobs.is_empty(),
            "nothing runs before the answer"
        );
        assert!(host.join("victim.txt").exists());
        // Typing while it asks changes nothing; Enter cancels.
        letter(&mut app, "y");
        key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.files.ask.is_none());
        run_jobs(&mut app);
        assert!(host.join("victim.txt").exists());
        // The button asks too; Escape and Cancel cancel.
        ui(&mut app, Msg::Delete(1));
        key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.files.ask.is_none());
        ui(&mut app, Msg::Delete(1));
        ui(&mut app, Msg::Cancel);
        run_jobs(&mut app);
        assert!(host.join("victim.txt").exists());
        // A confirmation without a question does nothing.
        ui(&mut app, Msg::Confirm);
        assert!(app.w.files.jobs.is_empty());
        // Ctrl+Enter confirms: now it is deleted, and the folder is read again.
        key(&mut app, Named::Delete, Modifiers::empty());
        key(&mut app, Named::Enter, Modifiers::CTRL);
        run_jobs(&mut app);
        assert!(!host.join("victim.txt").exists());
        assert_eq!(names(&app), ["keep"]);

        // On this computer it asks as well.
        std::fs::write(local.join("mine.txt"), b"mine").unwrap();
        ui(&mut app, Msg::Places);
        ui(&mut app, Msg::Place(0));
        run_jobs(&mut app);
        assert_eq!(names(&app), ["mine.txt"]);
        key(&mut app, Named::Delete, Modifiers::empty());
        assert!(app.w.files.ask.is_some());
        run_jobs(&mut app);
        assert!(local.join("mine.txt").exists());
        ui(&mut app, Msg::Confirm);
        run_jobs(&mut app);
        assert!(!local.join("mine.txt").exists());
    }

    #[test]
    fn a_question_about_an_entry_goes_when_another_folder_is_shown() {
        let host = TempDir::sub("files-app-host3");
        let local = TempDir::sub("files-app-local3");
        std::fs::create_dir(host.join("sub")).unwrap();
        std::fs::write(host.join("sub").join("notes.txt"), b"asked about").unwrap();
        std::fs::write(host.join("notes.txt"), b"never asked about").unwrap();
        let mut app = app_with_host(host.path(), local.path());
        open_host(&mut app);
        select(&mut app, "sub");
        key(&mut app, Named::Enter, Modifiers::empty());
        run_jobs(&mut app);
        assert_eq!(names(&app), ["notes.txt"]);
        // Asked about sub/notes.txt; the mouse goes up a folder before the answer.
        ui(&mut app, Msg::Delete(0));
        ui(&mut app, Msg::Up);
        run_jobs(&mut app);
        assert_eq!(app.w.files.at.as_ref().unwrap().dir, "/");
        assert!(
            app.w.files.ask.is_none(),
            "the question names an entry of sub"
        );
        ui(&mut app, Msg::Confirm);
        run_jobs(&mut app);
        assert!(host.join("notes.txt").exists());
        // A rename being typed goes as well.
        select(&mut app, "sub");
        key(&mut app, Named::Enter, Modifiers::empty());
        run_jobs(&mut app);
        ui(&mut app, Msg::Rename(0));
        ui(&mut app, Msg::Up);
        run_jobs(&mut app);
        assert!(app.w.files.rename.is_none());
        ui(&mut app, Msg::RenameInput("renamed.txt".into()));
        ui(&mut app, Msg::RenameSubmit);
        ui(&mut app, Msg::Confirm);
        run_jobs(&mut app);
        assert!(host.join("notes.txt").exists());
        assert!(!host.join("renamed.txt").exists());
        assert!(host.join("sub").join("notes.txt").exists());
    }

    #[test]
    fn rename_download_and_cd_here() {
        let host = TempDir::sub("files-app-host2");
        let local = TempDir::sub("files-app-local2");
        std::fs::create_dir(host.join("logs")).unwrap();
        std::fs::write(host.join("a.txt"), b"remote").unwrap();
        let mut app = app_with_host(host.path(), local.path());
        open_host(&mut app);
        // Rename asks for the name, then asks again before it renames.
        select(&mut app, "a.txt");
        key(&mut app, Named::F2, Modifiers::empty());
        assert!(app.w.files.rename.is_some());
        ui(&mut app, Msg::RenameInput("../evil".into()));
        ui(&mut app, Msg::RenameSubmit);
        assert!(app.w.files.ask.is_none() && app.w.files.error.is_some());
        ui(&mut app, Msg::RenameInput("b.txt".into()));
        ui(&mut app, Msg::RenameSubmit);
        assert!(matches!(app.w.files.ask, Some(Ask::Rename { .. })));
        run_jobs(&mut app);
        assert!(host.join("a.txt").exists());
        key(&mut app, Named::Enter, Modifiers::CTRL);
        run_jobs(&mut app);
        assert_eq!(names(&app), ["logs", "b.txt"]);
        // A preview of a text file.
        select(&mut app, "b.txt");
        key(&mut app, Named::Enter, Modifiers::empty());
        run_jobs(&mut app);
        let preview = &app.w.files.preview.as_ref().expect("a preview").preview;
        assert_eq!(
            preview,
            &Preview::Text {
                text: "remote".into(),
                truncated: false
            }
        );
        key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.files.preview.is_none());
        // A download lands in the local folder, private; a second one asks before replacing.
        letter(&mut app, "d");
        run_jobs(&mut app);
        let target = local.join("b.txt");
        assert_eq!(std::fs::read(&target).unwrap(), b"remote");
        std::fs::write(&target, b"changed here").unwrap();
        letter(&mut app, "d");
        run_jobs(&mut app);
        assert!(matches!(app.w.files.ask, Some(Ask::Replace(_))));
        assert_eq!(std::fs::read(&target).unwrap(), b"changed here");
        key(&mut app, Named::Escape, Modifiers::empty());
        run_jobs(&mut app);
        assert_eq!(std::fs::read(&target).unwrap(), b"changed here");
        // "cd here" on a folder only types the command; the keyboard goes to the terminal.
        select(&mut app, "logs");
        letter(&mut app, "c");
        assert!(!app.w.sidebar.focused);
        assert_eq!(app.focused().line.line(), "cd '/logs'");
        assert!(host.join("logs").is_dir(), "nothing changed on the host");
    }

    #[test]
    fn no_ssh_is_started_in_tests_without_the_fake_server() {
        let local = TempDir::sub("files-app-local3");
        let mut app = app_with_host(local.path(), local.path());
        app.w.files.fake_root = None;
        shortcut(&mut app);
        ui(&mut app, Msg::Place(1));
        run_jobs(&mut app);
        assert!(app.w.files.error.is_some());
        assert!(app.w.files.listing.entries.is_empty());
    }
}
