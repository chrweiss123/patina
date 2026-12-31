// SPDX-License-Identifier: GPL-3.0-or-later
//! The file dialog a plugin asks for (plugin API 7.1, right `files.dialog`): the user types the
//! path of the file to open or of the place to save to, nothing else chooses it. Patina reads or
//! writes the file itself; the plugin gets the bytes of an opened file once (`files.take`) and
//! the file name in an event, never the path, and it cannot list a folder.
//!
//! The card names the plugin first (its title comes below, as a line of the plugin's own) and
//! starts with the keyboard on Cancel, so a stray Enter while the user types somewhere else
//! cancels. Saving never overwrites without a second question, and never through a link or onto
//! something that is not a regular file. Everything shown goes through `present_view`.
//! The app's part is `plugin_app/files.rs`.

use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, responsive, row, Id};
use iced::{Element, Length, Task};
use patina_ids::PluginId;

use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::present_view::{text, text_input};
use crate::theme::{self, dim, ButtonKind, PillKind};

/// The most a file the plugin gets, or hands over, may hold.
pub const MAX_FILE: usize = patina_plugin_host::limits::MAX_FILE;

/// The id of the path field.
pub fn path_id() -> Id {
    Id::new("file-dialog-path")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The user types the path.
    Choose,
    /// The file exists: replace it?
    Replace,
    /// The file is being read or written.
    Working,
}

/// How a read or a write ended.
#[derive(Clone, Debug)]
pub enum Done {
    Opened {
        name: String,
        data: Arc<Vec<u8>>,
    },
    Saved {
        name: String,
        size: usize,
    },
    /// The file to save to exists (and is a regular file): ask first.
    Exists,
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum Msg {
    Path(String),
    /// Read or write the typed path.
    Submit,
    /// Yes, replace the existing file.
    Replace,
    /// Back to the path.
    Back,
    Cancel,
    Done(Done),
}

/// What a plugin asked for and where the dialog stands.
#[derive(Debug)]
pub struct State {
    pub plugin: PluginId,
    /// The run of the plugin that asked: a dialog of an earlier run is closed.
    pub instance: u64,
    /// The plugin's title with its id, for the question.
    pub who: String,
    pub id: String,
    pub kind: Kind,
    /// The plugin's own line (one line, cut).
    pub title: String,
    pub extensions: Vec<String>,
    pub suggested: String,
    pub data: Arc<Vec<u8>>,
    pub path: String,
    pub step: Step,
    pub note: Option<String>,
    pub focus: focus::Ring,
}

/// What `Submit` starts: a file to read or to write, on a background thread.
#[derive(Debug)]
pub struct Job {
    pub path: PathBuf,
    pub kind: Kind,
    pub extensions: Vec<String>,
    pub data: Arc<Vec<u8>>,
    pub replace: bool,
}

impl State {
    pub fn new(
        plugin: PluginId,
        instance: u64,
        who: String,
        id: String,
        kind: Kind,
        title: &str,
    ) -> Self {
        Self {
            plugin,
            instance,
            who,
            id,
            kind,
            title: crate::plugin::shown(title, 120),
            extensions: Vec::new(),
            suggested: String::new(),
            data: Arc::new(Vec::new()),
            path: String::new(),
            step: Step::Choose,
            note: None,
            // Cancel: Enter cancels until the user moves on.
            focus: focus::Ring::starting_at(1),
        }
    }

    /// The job for the typed path, or what is wrong with it. `replace`: the user said yes to
    /// replacing an existing file.
    pub fn job(&self, home: Option<&Path>, replace: bool) -> Result<Job, String> {
        let path = crate::export_file::chosen_path(&self.path, home)?;
        Ok(Job {
            path,
            kind: self.kind,
            extensions: self.extensions.clone(),
            data: self.data.clone(),
            replace,
        })
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.focus = focus::Ring::starting_at(0);
        focus::clear(Scope::FileDialog);
    }

    /// Handles the card's own messages (the rest needs the app: it starts the job).
    pub fn apply(&mut self, message: &Msg) {
        match message {
            Msg::Path(path) => {
                self.path = path.clone();
                self.note = None;
            }
            Msg::Back => {
                self.note = None;
                self.go(Step::Choose);
                self.focus = focus::Ring::starting_at(1);
            }
            Msg::Done(Done::Exists) => self.go(Step::Replace),
            Msg::Done(Done::Failed(error)) => {
                self.note = Some(error.clone());
                self.go(Step::Choose);
                self.focus = focus::Ring::starting_at(1);
            }
            _ => {}
        }
    }

    /// Feeds a key: Escape cancels; Tab moves between the controls, Enter and Space press the
    /// focused one.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        // While the file is read or written nothing is cancelled: it is a moment, and the
        // plugin is told what happened.
        if self.step == Step::Working {
            return (None, Task::none());
        }
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Cancel), Task::none());
        }
        let slots = focus::slots(Scope::FileDialog);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::FileDialog, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

/// Whether `name` ends in one of `extensions` (letters and digits, no dot), ignoring case; any
/// name when there are none.
pub fn has_extension(name: &str, extensions: &[String]) -> bool {
    extensions.is_empty()
        || Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn shown_path(path: &Path) -> String {
    crate::transfer::files::shown(path)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// Reads the file the user chose: a regular file (no device, no pipe, no folder) of at most
/// [`MAX_FILE`] bytes, with a name that fits the extensions of the call. The error is for the
/// user's eyes.
pub fn read_file(path: &Path, extensions: &[String]) -> Done {
    let file = shown_path(path);
    let name = file_name(path);
    if !has_extension(&name, extensions) {
        let list = extensions
            .iter()
            .map(|e| format!(".{e}"))
            .collect::<Vec<_>>()
            .join(", ");
        return Done::Failed(fill(
            tr("Choose a file that ends in {extensions}."),
            &[("extensions", &list)],
        ));
    }
    let failed = |error: std::io::Error| {
        Done::Failed(fill(
            tr("Could not read {file}: {error}"),
            &[("file", &file), ("error", &error.to_string())],
        ))
    };
    // Opened first without waiting (a pipe would block here) and looked at through the open
    // file, so what is checked is what is read.
    let mut opened = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    {
        Ok(opened) => opened,
        Err(error) => return failed(error),
    };
    let meta = match opened.metadata() {
        Ok(meta) => meta,
        Err(error) => return failed(error),
    };
    if !meta.is_file() {
        return Done::Failed(fill(
            tr("{file} is not a regular file."),
            &[("file", &file)],
        ));
    }
    let too_large = || Done::Failed(fill(tr("{file} is larger than 4 MiB."), &[("file", &file)]));
    if meta.len() > MAX_FILE as u64 {
        return too_large();
    }
    let mut data = Vec::new();
    match (&mut opened)
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut data)
    {
        Err(error) => failed(error),
        Ok(_) if data.len() > MAX_FILE => too_large(),
        Ok(_) => Done::Opened {
            name,
            data: Arc::new(data),
        },
    }
}

static TEMP_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Writes `data` over the existing regular file `path`: to a temporary file in the same folder
/// first (mode 600), then renamed into place, so the old file stays whole until the new one is
/// complete.
fn replace_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let temp = folder.join(format!(
        ".{}.{}.{}.tmp",
        file_name(path),
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    crate::config::write_new(&temp, data)?;
    std::fs::rename(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

/// Saves `data` to the path the user chose. A file that is there is replaced only with
/// `replace` (the user said yes to the question `Done::Exists` leads to); a link, a folder or a
/// device is never written to. A new file is written with mode 600 and appears complete or not
/// at all.
pub fn write_file(path: &Path, data: &[u8], replace: bool) -> Done {
    let file = shown_path(path);
    let failed = |error: String| Done::Failed(error);
    let saved = || Done::Saved {
        name: file_name(path),
        size: data.len(),
    };
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => failed(fill(
            tr("{file} is not a regular file."),
            &[("file", &file)],
        )),
        Ok(_) if !replace => Done::Exists,
        Ok(_) => match replace_file(path, data) {
            Ok(()) => saved(),
            Err(error) => failed(fill(
                tr("Could not write {file}: {error}"),
                &[("file", &file), ("error", &error.to_string())],
            )),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match crate::transfer::files::write_export(path, data) {
                Ok(()) => saved(),
                Err(message) => failed(message),
            }
        }
        Err(error) => failed(fill(
            tr("Could not write {file}: {error}"),
            &[("file", &file), ("error", &error.to_string())],
        )),
    }
}

/// Runs a job (on a background thread).
pub fn run(job: Job) -> Done {
    match job.kind {
        Kind::Open => read_file(&job.path, &job.extensions),
        Kind::Save => write_file(&job.path, &job.data, job.replace),
    }
}

fn control<'a>(label: String, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label, kind, message.clone()),
        Spec::press(message),
        dim::radius_button_large(),
    )
}

fn question(state: &State) -> String {
    let template = match state.kind {
        Kind::Open => tr("Plugin “{plugin}” asks for a file to read."),
        Kind::Save => tr("Plugin “{plugin}” offers a file to save."),
    };
    fill(template, &[("plugin", &state.who)])
}

fn panel<'a>(state: &'a State, width: f32, anim: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let content = focus::scoped(Scope::FileDialog, state.focus.shown(), || {
        let header = row![
            overlay::icon_tile(Glyph::Disk, PillKind::Verdigris),
            text(question(state))
                .size(dim::font_heading())
                .font(crate::fonts::UI_SEMIBOLD)
                .width(Length::Fill),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let mut body = column![header].spacing(dim::scaled(14.0));
        if !state.title.is_empty() {
            body = body.push(
                text(state.title.clone())
                    .size(dim::font_ui())
                    .color(t.text_secondary),
            );
        }
        let buttons = match state.step {
            Step::Replace => {
                body = body.push(text(fill(
                    tr("{file} already exists. Replace it?"),
                    &[("file", &state.path)],
                )));
                row![
                    iced::widget::space::horizontal(),
                    control(
                        tr("Back").to_owned(),
                        ButtonKind::Secondary,
                        Some(Msg::Back)
                    ),
                    control(
                        tr("Replace").to_owned(),
                        ButtonKind::Danger,
                        Some(Msg::Replace)
                    ),
                ]
            }
            Step::Choose | Step::Working => {
                let working = state.step == Step::Working;
                if state.kind == Kind::Save {
                    body = body.push(text(fill(
                        tr("The plugin offers {name}, {size} bytes."),
                        &[
                            ("name", &state.suggested),
                            ("size", &state.data.len().to_string()),
                        ],
                    )));
                }
                body = body.push(
                    text(tr(
                        "Path of the file (a full path, or one starting with ~/):",
                    ))
                    .size(dim::font_ui())
                    .color(t.text_secondary),
                );
                let field = text_input("~/", &state.path)
                    .id(path_id())
                    .on_input_maybe((!working).then_some(Msg::Path))
                    .on_submit_maybe(
                        (!working && !state.path.trim().is_empty()).then_some(Msg::Submit),
                    )
                    .size(dim::font_small())
                    .padding(dim::scaled(6.0))
                    .width(Length::Fill)
                    .style(overlay::input_style(dim::radius_button()));
                body = body.push(focus::control(
                    field,
                    Spec::text(path_id()),
                    dim::radius_button(),
                ));
                if !state.extensions.is_empty() && state.kind == Kind::Open {
                    let list = state
                        .extensions
                        .iter()
                        .map(|e| format!(".{e}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    body = body.push(overlay::hint(fill(
                        tr("Only files that end in {extensions}."),
                        &[("extensions", &list)],
                    )));
                }
                body = body.push(overlay::hint(tr(
                    "The plugin gets the file name, never the path. Enter cancels.",
                )));
                if let Some(note) = &state.note {
                    body = body.push(
                        text(note.clone())
                            .size(dim::font_small())
                            .color(t.live_text),
                    );
                }
                if working {
                    body = body.push(overlay::hint(tr("Working…")));
                }
                let go = match state.kind {
                    Kind::Open => tr("Open"),
                    Kind::Save => tr("Save"),
                };
                row![
                    iced::widget::space::horizontal(),
                    control(
                        tr("Cancel").to_owned(),
                        ButtonKind::Secondary,
                        (!working).then_some(Msg::Cancel)
                    ),
                    control(
                        go.to_owned(),
                        ButtonKind::Primary,
                        (!working && !state.path.trim().is_empty()).then_some(Msg::Submit)
                    ),
                ]
            }
        };
        column![body, buttons.spacing(dim::space_m())].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window.
pub fn view<'a>(state: &'a State, anim: f32) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = dim::scaled(560.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        overlay::modal(
            panel(state, width, anim),
            Place::Center,
            Some(Msg::Cancel),
            anim,
        )
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::new()
    }

    #[test]
    fn extensions_are_matched_by_the_last_ending_without_case() {
        let ext = vec!["csv".to_owned(), "txt".to_owned()];
        assert!(has_extension("a.CSV", &ext));
        assert!(has_extension("a.b.txt", &ext));
        assert!(!has_extension("a.csv.exe", &ext));
        assert!(!has_extension("csv", &ext));
        assert!(!has_extension(".csv", &ext));
        assert!(has_extension("anything", &[]));
    }

    #[test]
    fn open_reads_a_regular_file_within_the_cap_only() {
        let d = dir();
        let ok = d.join("a.csv");
        std::fs::write(&ok, b"1,2").unwrap();
        let Done::Opened { name, data } = read_file(&ok, &["csv".to_owned()]) else {
            panic!("opened")
        };
        assert_eq!((name.as_str(), data.as_slice()), ("a.csv", &b"1,2"[..]));
        // The wrong ending, a folder, a missing file, a file over the cap.
        assert!(matches!(
            read_file(&ok, &["txt".to_owned()]),
            Done::Failed(_)
        ));
        assert!(matches!(read_file(d.path(), &[]), Done::Failed(_)));
        assert!(matches!(read_file(&d.join("none"), &[]), Done::Failed(_)));
        let big = d.join("big.bin");
        std::fs::write(&big, vec![0u8; MAX_FILE + 1]).unwrap();
        assert!(matches!(read_file(&big, &[]), Done::Failed(_)));
        let edge = d.join("edge.bin");
        std::fs::write(&edge, vec![0u8; MAX_FILE]).unwrap();
        assert!(matches!(read_file(&edge, &[]), Done::Opened { .. }));
        // A pipe is no regular file (it is opened without waiting, so nothing blocks).
        let fifo = d.join("pipe");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a valid, NUL-terminated path; mkfifo only creates the node.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(matches!(read_file(&fifo, &[]), Done::Failed(_)));
    }

    #[test]
    fn save_writes_mode_600_and_asks_before_it_replaces() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir();
        let file = d.join("out.txt");
        let Done::Saved { name, size } = write_file(&file, b"one", false) else {
            panic!("saved")
        };
        assert_eq!((name.as_str(), size), ("out.txt", 3));
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // It exists now: asked first, nothing changed.
        assert!(matches!(write_file(&file, b"two", false), Done::Exists));
        assert_eq!(std::fs::read(&file).unwrap(), b"one");
        // Yes: replaced, no temporary file left behind.
        assert!(matches!(
            write_file(&file, b"two", true),
            Done::Saved { .. }
        ));
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        // A link (even with a yes), a folder and a missing folder are refused; the target of
        // the link stays as it was.
        let link = d.join("link.txt");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(matches!(write_file(&link, b"x", true), Done::Failed(_)));
        assert!(matches!(write_file(d.path(), b"x", true), Done::Failed(_)));
        assert!(matches!(
            write_file(&d.join("no/such/out.txt"), b"x", false),
            Done::Failed(_)
        ));
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
    }

    fn card(kind: Kind) -> State {
        State::new(
            PluginId("p".into()),
            1,
            "P (p)".into(),
            "a".into(),
            kind,
            "t",
        )
    }

    #[test]
    fn a_stray_enter_cancels_and_only_the_buttons_decide() {
        use iced::keyboard::key::Named;
        let mut state = card(Kind::Save);
        state.path = "~/x.txt".into();
        let _ = panel(&state, 500.0, 1.0);
        let enter = Key::Named(Named::Enter);
        // The keyboard starts on Cancel: Enter cancels, it never saves.
        let (message, _) = state.key(&enter, Modifiers::empty());
        assert!(matches!(message, Some(Msg::Cancel)), "{message:?}");
        let (message, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert!(matches!(message, Some(Msg::Cancel)));
        // Tab to the next button, Enter presses it.
        let (message, _) = state.key(&Key::Named(Named::Tab), Modifiers::empty());
        assert!(message.is_none());
        let _ = panel(&state, 500.0, 1.0);
        let (message, _) = state.key(&enter, Modifiers::empty());
        assert!(matches!(message, Some(Msg::Submit)), "{message:?}");
        // While the file is written, no key counts (not even Escape).
        state.step = Step::Working;
        let (message, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert!(message.is_none());
    }

    #[test]
    fn a_relative_or_folder_path_makes_no_job() {
        let mut state = card(Kind::Open);
        for bad in ["", "relative.txt", "/tmp/", "~"] {
            state.path = bad.into();
            assert!(
                state.job(Some(Path::new("/home/a")), false).is_err(),
                "{bad:?}"
            );
        }
        state.path = "~/a.txt".into();
        let job = state.job(Some(Path::new("/home/a")), false).unwrap();
        assert_eq!(job.path, Path::new("/home/a/a.txt"));
    }

    #[test]
    fn the_card_builds_in_both_languages() {
        use crate::i18n::{set_language, Lang};
        for lang in [Lang::En, Lang::De] {
            set_language(lang);
            for kind in [Kind::Open, Kind::Save] {
                let mut state = State::new(
                    PluginId("p".into()),
                    1,
                    "P (p)".into(),
                    "a".into(),
                    kind,
                    "Pick it",
                );
                state.extensions = vec!["csv".into()];
                for step in [Step::Choose, Step::Replace, Step::Working] {
                    state.step = step;
                    state.note = Some("note".into());
                    let _ = view(&state, 1.0);
                }
            }
        }
        set_language(Lang::En);
    }
}
