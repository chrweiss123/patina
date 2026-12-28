// SPDX-License-Identifier: GPL-3.0-or-later
//! The save and open dialog of plugins (API 3, see `plugin/file.rs`): the answer to a command
//! asks to save a content or to open a file; Patina shows this dialog, a path field like the
//! other path fields of Patina (`~/` is the home folder) with the entries of the typed folder
//! below it. Only "Save" or "Open" writes or reads, on a background thread; the plugin then gets
//! the outcome in a `file` call that is handled like a command's answer (it may show hints, type,
//! make requests or ask for another file). Escape or "Cancel" tells the plugin that nothing
//! happened. An existing file is never replaced: the dialog says so and the user picks another
//! name.
//!
//! One dialog per window at a time: a second request while one is open is dropped (and logged).
//! While presentation mode is on, the path, the names and the errors are masked, and the field
//! cannot be edited (the buttons still work with what it holds).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, scrollable, space};
use iced::{Element, Length, Task};

use super::Kind;
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::plugin::actlog::Outcome as Logged;
use crate::plugin::api::{self, Call, OutputError};
use crate::plugin::file::{self, Ask, Outcome, Request};
use crate::plugin::Right;
use crate::present_view::{text, text_input};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{fonts, updater, App, Message, Win};

/// Id of the path field.
pub(crate) const PATH_FIELD: &str = "plugin-file-path";

/// The keys into the path field, the cursor at its end.
fn focus_path() -> Task<Message> {
    let id = iced::widget::Id::from(PATH_FIELD);
    Task::batch([
        iced::widget::operation::focus(id.clone()),
        iced::widget::operation::move_cursor_to_end(id),
    ])
}

/// Entries of the folder listed at most.
const LISTED: usize = 200;
/// Rows shown without scrolling.
const ROWS: usize = 8;

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Path(String),
    /// "Save" / "Open" (or Enter in the field).
    Confirm,
    Cancel,
    /// An entry of the listing was clicked (its name; `folder`: it is a folder).
    Pick {
        name: String,
        folder: bool,
    },
    /// The entries of `folder` (number `generation`): name and whether it is a folder.
    Listed {
        generation: u64,
        folder: PathBuf,
        entries: Arc<Vec<(String, bool)>>,
    },
    /// The file was written or read (`generation` of the dialog), or why not.
    #[cfg_attr(test, allow(dead_code, reason = "tests write and read at once"))]
    Done {
        generation: u64,
        result: Arc<Result<Outcome, String>>,
    },
}

fn message(msg: Msg) -> Message {
    Message::Plugin(super::Msg::File(msg))
}

/// Which installed version of a plugin asked: its version, install time and signing key.
pub(crate) type Version = (String, u64, Option<String>);

fn version_of(installed: &crate::plugin::install::Installed) -> Version {
    (
        installed.manifest.version.clone(),
        installed.grants.installed,
        installed.key.clone(),
    )
}

/// The open dialog.
pub(crate) struct Dialog {
    pub(crate) plugin: String,
    /// The installed version that asked: only it gets the outcome.
    version: Version,
    /// The plugin's title (shown as the dialog's origin).
    pub(crate) title: String,
    /// The pane that was active when the command started (for what the answer types).
    pub(crate) pane: Option<PaneId>,
    pub(crate) request: Arc<Request>,
    pub(crate) typed: String,
    pub(crate) error: Option<String>,
    /// The file is being written or read.
    pub(crate) working: bool,
    /// The folder the listing shows, and its entries (folders first).
    pub(crate) listed: Option<PathBuf>,
    pub(crate) entries: Vec<(String, bool)>,
    /// Counts the listings and the work: an older answer is dropped.
    generation: u64,
}

impl Dialog {
    pub(crate) fn new(
        plugin: &str,
        version: Version,
        title: &str,
        pane: Option<PaneId>,
        request: Request,
    ) -> Self {
        let typed = match &request.ask {
            Ask::Save { name, .. } => format!("~/{name}"),
            Ask::Open { .. } => "~/".to_owned(),
        };
        Self {
            plugin: plugin.to_owned(),
            version,
            title: title.to_owned(),
            pane,
            request: Arc::new(request),
            typed,
            error: None,
            working: false,
            listed: None,
            entries: Vec::new(),
            generation: 0,
        }
    }

    /// The folder of the typed path: itself when it ends in a slash, else its parent.
    fn folder(&self) -> Option<PathBuf> {
        let typed = self.typed.trim();
        let home = crate::envpath::home();
        if typed == "~" || typed.ends_with('/') {
            return crate::profiles::expand_home(typed.trim_end_matches('/'), home.as_deref())
                .or_else(|| (typed == "/").then(|| PathBuf::from("/")));
        }
        crate::profiles::expand_home(typed, home.as_deref())?
            .parent()
            .map(Path::to_path_buf)
    }

    /// The entries of the listing that the dialog offers: folders, and for an open only the
    /// files it accepts.
    fn offered(&self) -> impl Iterator<Item = &(String, bool)> {
        let extensions = match &self.request.ask {
            Ask::Open { extensions, .. } => extensions.as_slice(),
            Ask::Save { .. } => &[],
        };
        self.entries
            .iter()
            .filter(move |(name, folder)| *folder || file::matches_extension(name, extensions))
    }
}

/// The file request of an answer of plugin `api` to a call of `kind`: only API 3 plugins ask
/// (older ones keep their answers as they were), and only the answer to a command (a `file` call
/// counts as one) or to a sidebar's event the user started (`user`), never a background call.
pub(crate) fn ask_of(
    api: u32,
    kind: Kind,
    user: bool,
    bytes: &[u8],
) -> Result<Option<Request>, OutputError> {
    if api < 3 {
        return Ok(None);
    }
    let ask = file::parse(bytes)?;
    if ask.is_some() && !(kind == Kind::Command || kind == Kind::Panel && user) {
        return Err(OutputError::Invalid(
            tr("only the answer to a command may ask for a file").to_owned(),
        ));
    }
    Ok(ask)
}

/// The entries of `folder`: names that are valid UTF-8, folders first, no hidden ones.
fn list(folder: &Path) -> Vec<(String, bool)> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, bool)> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let meta = entry.path().symlink_metadata().ok()?;
            (!name.starts_with('.') && (meta.is_dir() || meta.is_file()))
                .then_some((name, meta.is_dir()))
        })
        .take(LISTED * 4)
        .collect();
    entries.sort_by(|a, b| (!a.1, &a.0).cmp(&(!b.1, &b.0)));
    entries.truncate(LISTED);
    entries
}

impl App {
    /// The answer to a command of plugin `name` asks for a file: the dialog opens in this window
    /// (unless one is open already).
    pub(crate) fn plugin_file_ask(
        &mut self,
        name: &str,
        pane: Option<PaneId>,
        request: Request,
    ) -> Task<Message> {
        let Some((title, version)) = self
            .plugins
            .find(name)
            .map(|plugin| (plugin.title().to_owned(), version_of(&plugin.installed)))
        else {
            return Task::none();
        };
        if self.w.plugin_file.is_some() {
            self.plugins
                .record(name, Right::Files, pane, Logged::Refused);
            log::info!("plugins: {name} asked for a file while a file dialog was open");
            return Task::none();
        }
        self.w.plugin_file = Some(Dialog::new(name, version, &title, pane, request));
        Task::batch([focus_path(), self.plugin_file_list()])
    }

    /// Lists the folder of the typed path in the background when it changed.
    fn plugin_file_list(&mut self) -> Task<Message> {
        let Some(dialog) = &mut self.w.plugin_file else {
            return Task::none();
        };
        let Some(folder) = dialog.folder() else {
            return Task::none();
        };
        if dialog.listed.as_ref() == Some(&folder) {
            return Task::none();
        }
        dialog.listed = Some(folder.clone());
        dialog.entries.clear();
        dialog.generation += 1;
        let generation = dialog.generation;
        Task::perform(
            updater::blocking({
                let folder = folder.clone();
                move || list(&folder)
            }),
            move |entries| {
                message(Msg::Listed {
                    generation,
                    folder: folder.clone(),
                    entries: Arc::new(entries.unwrap_or_default()),
                })
            },
        )
    }

    pub(crate) fn plugin_file_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Path(value) => {
                let masked = self.present_masker().is_some();
                if let Some(dialog) = &mut self.w.plugin_file {
                    if !dialog.working && !masked {
                        dialog.typed = value;
                        dialog.error = None;
                    }
                }
                self.plugin_file_list()
            }
            Msg::Pick { name, folder } => {
                let Some(dialog) = &mut self.w.plugin_file else {
                    return Task::none();
                };
                if dialog.working {
                    return Task::none();
                }
                let base = dialog.typed.trim();
                let dir = if base == "~" || base.ends_with('/') {
                    base.trim_end_matches('/').to_owned()
                } else {
                    base.rsplit_once('/')
                        .map_or_else(String::new, |(dir, _)| dir.to_owned())
                };
                dialog.typed = match (folder, &dialog.request.ask) {
                    (true, Ask::Save { name: file, .. }) => format!("{dir}/{name}/{file}"),
                    (true, Ask::Open { .. }) => format!("{dir}/{name}/"),
                    (false, _) => format!("{dir}/{name}"),
                };
                dialog.error = None;
                Task::batch([self.plugin_file_list(), focus_path()])
            }
            Msg::Listed {
                generation,
                folder,
                entries,
            } => {
                if let Some(dialog) = &mut self.w.plugin_file {
                    if dialog.generation == generation && dialog.listed.as_ref() == Some(&folder) {
                        dialog.entries = entries.as_ref().clone();
                    }
                }
                Task::none()
            }
            Msg::Confirm => self.plugin_file_confirm(),
            Msg::Cancel => self.plugin_file_cancel(),
            Msg::Done { generation, result } => self.plugin_file_done(generation, &result),
        }
    }

    /// "Save" / "Open": the typed file is written or read in the background.
    fn plugin_file_confirm(&mut self) -> Task<Message> {
        let Some(dialog) = &mut self.w.plugin_file else {
            return Task::none();
        };
        if dialog.working {
            return Task::none();
        }
        let running = self.plugins.find_running(&dialog.plugin).is_some();
        if !running {
            // Switched off or removed meanwhile: nothing is written or read.
            self.w.plugin_file = None;
            return Task::none();
        }
        if !self.plugin_file_same_version() {
            return self.plugin_file_replaced();
        }
        let Some(dialog) = &mut self.w.plugin_file else {
            return Task::none();
        };
        let path = match file::chosen_path(&dialog.typed, crate::envpath::home().as_deref()) {
            Ok(path) => path,
            Err(error) => {
                dialog.error = Some(error);
                return Task::none();
            }
        };
        dialog.working = true;
        dialog.error = None;
        dialog.generation += 1;
        let generation = dialog.generation;
        let request = dialog.request.clone();
        let work = move || match &request.ask {
            Ask::Save { content, .. } => {
                file::save(&path, content).map(|name| Outcome::Saved { name })
            }
            Ask::Open {
                extensions,
                max_bytes,
                binary,
            } => file::open(&path, extensions, *max_bytes, *binary)
                .map(|(name, content)| Outcome::Opened { name, content }),
        };
        // Tests write and read at once.
        #[cfg(test)]
        {
            self.plugin_file_done(generation, &work())
        }
        #[cfg(not(test))]
        Task::perform(updater::blocking(work), move |result| {
            message(Msg::Done {
                generation,
                result: Arc::new(result.unwrap_or_else(Err)),
            })
        })
    }

    /// The file was written or read: the plugin gets the outcome and the dialog closes; an error
    /// stays in the dialog (another name, or Cancel).
    fn plugin_file_done(
        &mut self,
        generation: u64,
        result: &Result<Outcome, String>,
    ) -> Task<Message> {
        let Some(dialog) = &mut self.w.plugin_file else {
            return Task::none();
        };
        if dialog.generation != generation || !dialog.working {
            return Task::none();
        }
        dialog.working = false;
        if result.is_ok() && !self.plugin_file_same_version() {
            return self.plugin_file_replaced();
        }
        let Some(dialog) = &mut self.w.plugin_file else {
            return Task::none();
        };
        match result {
            Ok(outcome) => {
                let (name, pane, request) =
                    (dialog.plugin.clone(), dialog.pane, dialog.request.clone());
                match self.plugin_file_job(&name, pane, &request, outcome) {
                    Ok(task) => {
                        self.w.plugin_file = None;
                        self.plugins.record(&name, Right::Files, pane, Logged::Ok);
                        task
                    }
                    Err(error) => {
                        if let Some(dialog) = &mut self.w.plugin_file {
                            dialog.error = Some(error);
                        }
                        Task::none()
                    }
                }
            }
            Err(error) => {
                dialog.error = Some(error.clone());
                Task::none()
            }
        }
    }

    /// Whether the plugin of the open dialog is still the installed version that asked.
    fn plugin_file_same_version(&self) -> bool {
        self.w.plugin_file.as_ref().is_some_and(|dialog| {
            self.plugins
                .find(&dialog.plugin)
                .is_some_and(|plugin| version_of(&plugin.installed) == dialog.version)
        })
    }

    /// The plugin of the open dialog was replaced by another version: the dialog closes, nothing
    /// is handed over, and the user hears so.
    fn plugin_file_replaced(&mut self) -> Task<Message> {
        let Some(dialog) = self.w.plugin_file.take() else {
            return Task::none();
        };
        log::info!(
            "plugins: {} was replaced while its file dialog was open; nothing was handed over",
            dialog.plugin
        );
        self.add_notice(fill(
            tr("Plugin “{plugin}” was replaced while its file dialog was open: nothing was handed over to it."),
            &[("plugin", &dialog.title)],
        ));
        Task::none()
    }

    /// Escape or "Cancel": the dialog closes and the plugin hears that nothing happened.
    fn plugin_file_cancel(&mut self) -> Task<Message> {
        // A write or read under way finishes first (it is short).
        if self
            .w
            .plugin_file
            .as_ref()
            .is_none_or(|dialog| dialog.working)
        {
            return Task::none();
        }
        if !self.plugin_file_same_version() {
            // Nothing happened, and another version would not know what it is about.
            if let Some(dialog) = self.w.plugin_file.take() {
                log::info!(
                    "plugins: {} was replaced while its file dialog was open; the cancel is not handed over",
                    dialog.plugin
                );
            }
            return Task::none();
        }
        let Some(dialog) = self.w.plugin_file.take() else {
            return Task::none();
        };
        self.plugins
            .record(&dialog.plugin, Right::Files, dialog.pane, Logged::Declined);
        self.plugin_file_job(
            &dialog.plugin,
            dialog.pane,
            &dialog.request,
            &Outcome::Cancelled,
        )
        .unwrap_or_else(|_| Task::none())
    }

    /// The `file` call with `outcome` to plugin `name`: made like a command (its answer may do
    /// what a command's may). `Err`: the request would be too large for the plugin.
    fn plugin_file_job(
        &mut self,
        name: &str,
        pane: Option<PaneId>,
        request: &Request,
        outcome: &Outcome,
    ) -> Result<Task<Message>, String> {
        let Some(job) = self.plugin_file_request(name, request, outcome)? else {
            return Ok(Task::none());
        };
        if let Some(plugin) = self.plugins.find_mut(name) {
            plugin.busy = true;
            plugin.file_declined = *outcome == Outcome::Cancelled;
        }
        Ok(self.run_plugin_job(name, Kind::Command, job, pane))
    }

    /// The job of the `file` call (`None`: the plugin no longer runs). Only API 3 plugins ask for
    /// files, so the request may be as large as an API 3 request (an opened file of up to
    /// `file::MAX_FILE`, base64 or JSON-escaped text included).
    fn plugin_file_request(
        &self,
        name: &str,
        request: &Request,
        outcome: &Outcome,
    ) -> Result<Option<crate::plugin::exchange::Job>, String> {
        let running = self.plugins.find_running(name).is_some();
        let call = Call::Command {
            id: String::new(),
            context: None,
        };
        let Some(mut job) = self.plugin_job(name, &call).filter(|_| running) else {
            return Ok(None);
        };
        job.command = None;
        job.request = file::request_json(&job.request, request, outcome, api::MAX_INPUT_V3)
            .ok_or_else(|| tr("The file is too large for this plugin.").to_owned())?;
        Ok(Some(job))
    }

    /// Keys while the dialog is open: Escape cancels (also from the field), Ctrl+Enter saves or
    /// opens.
    pub(crate) fn plugin_file_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.plugin_file_cancel();
        }
        if matches!(key, Key::Named(Named::Enter)) && modifiers.control() && !modifiers.alt() {
            return self.plugin_file_confirm();
        }
        Task::none()
    }

    /// The dialog's layer for window `win`.
    pub(crate) fn plugin_file_layer<'a>(
        &'a self,
        win: &'a Win,
        anim: f32,
    ) -> Option<Element<'a, Message>> {
        let dialog = win.plugin_file.as_ref()?;
        let masked = self.present_masker().is_some();
        let shown = |text: String| self.present_text(text);
        Some(view(dialog, &shown, masked, anim).map(message))
    }
}

fn view<'a>(
    dialog: &'a Dialog,
    shown: &dyn Fn(String) -> String,
    masked: bool,
    anim: f32,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let save = dialog.request.is_save();
    let (title, glyph, label) = if save {
        (
            fill(
                tr("Plugin “{plugin}” wants to save a file"),
                &[("plugin", &dialog.title)],
            ),
            Glyph::Disk,
            tr("Save"),
        )
    } else {
        (
            fill(
                tr("Plugin “{plugin}” asks you to open a file"),
                &[("plugin", &dialog.title)],
            ),
            Glyph::ArrowUp,
            tr("Open"),
        )
    };
    let header = row![
        overlay::icon_tile(glyph, PillKind::Verdigris),
        text(title)
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut content = column![header].spacing(dim::scaled(14.0));

    let about = match &dialog.request.ask {
        Ask::Save { name, content } => fill(
            tr("{name} ({size}). Only the file you confirm here is written; an existing file is never replaced."),
            &[
                ("name", &shown(name.clone())),
                ("size", &file::size_text(content.len())),
            ],
        ),
        Ask::Open {
            extensions,
            max_bytes,
            ..
        } => fill(
            tr("{types}, at most {size}. The plugin gets only this file's name and content, never its folder."),
            &[
                ("types", &file::extensions_text(extensions)),
                ("size", &file::size_text(*max_bytes)),
            ],
        ),
    };
    content = content.push(text(about).size(dim::font_ui()).color(t.text_secondary));

    let field: Element<'a, Msg> = if masked {
        overlay::inset(
            text(shown(dialog.typed.clone()))
                .size(dim::font_ui())
                .font(fonts::TERMINAL_FONT),
        )
        .padding(dim::scaled(10.0))
        .width(Length::Fill)
        .into()
    } else {
        let mut input = text_input(tr("Path of the file"), &dialog.typed)
            .id(iced::widget::Id::from(PATH_FIELD))
            .size(dim::font_ui())
            .font(fonts::TERMINAL_FONT)
            .padding(dim::scaled(10.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        if !dialog.working {
            input = input.on_input(Msg::Path).on_submit(Msg::Confirm);
        }
        input.into()
    };
    content = content.push(overlay::labeled(tr("File"), field));

    let rows: Vec<Element<'a, Msg>> = dialog
        .offered()
        .map(|(name, folder)| {
            let label = if *folder {
                format!("{}/", shown(name.clone()))
            } else {
                shown(name.clone())
            };
            button(
                text(label)
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .color(if *folder { t.text } else { t.text_icon }),
            )
            .on_press_maybe((!dialog.working).then(|| Msg::Pick {
                name: name.clone(),
                folder: *folder,
            }))
            .padding([dim::space_xxs(), dim::space_m()])
            .width(Length::Fill)
            .style(overlay::row_style(false, dim::radius_button()))
            .into()
        })
        .collect();
    if !rows.is_empty() {
        let list = scrollable(column(rows).spacing(dim::space_xxs()))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fixed(dim::scaled(26.0) * ROWS as f32));
        content = content.push(
            overlay::inset(list)
                .padding([dim::space_s(), dim::space_s()])
                .width(Length::Fill),
        );
    }

    let mut notes: Vec<Element<'a, Msg>> = Vec::new();
    if masked {
        notes.push(overlay::hint(tr(
            "Presentation mode hides the path; switch it off to change it.",
        )));
    }
    if dialog.working {
        notes.push(overlay::hint(if save {
            tr("Saving…")
        } else {
            tr("Reading…")
        }));
    }
    if let Some(error) = &dialog.error {
        notes.push(overlay::hint_colored(shown(error.clone()), t.copper_text));
    }
    notes.push(overlay::hint(if save {
        tr("Enter saves, Esc cancels.")
    } else {
        tr("Enter opens, Esc cancels.")
    }));
    content = content.push(column(notes).spacing(dim::space_xxs()));

    let idle = !dialog.working;
    content = content.push(
        row![
            space::horizontal(),
            overlay::action(
                tr("Cancel"),
                ButtonKind::Secondary,
                idle.then_some(Msg::Cancel)
            ),
            overlay::action(label, ButtonKind::Primary, idle.then_some(Msg::Confirm)),
        ]
        .spacing(dim::space_m()),
    );

    let card = overlay::card(
        container(content).padding(dim::scaled(22.0)),
        CardKind::Panel,
        anim,
    )
    .width(Length::Fixed(dim::scaled(560.0)));
    // A click beside the card does not close it: the plugin waits for an answer.
    overlay::modal(card, Place::Center, None, anim)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::super::{Kind, Msg as PluginMsg, Plugins};
    use super::*;
    use crate::plugin::{fixtures, CallError, Caller};
    use crate::test_dir::TempDir;

    /// A plugin of API 3 with one command.
    const FILES: &str = "api = 3\nname = \"demo\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Files.\"\nrights = [\"palette\", \"status\"]\n\n[[command]]\nid = \"go\"\ntitle = \"Go\"\n";

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
    }

    impl Caller for Fake {
        fn call(&self, _: &str, input: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
            self.calls
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&input).into_owned());
            Ok(br#"{"actions":[]}"#.to_vec())
        }
    }

    fn demo_app(manifest: &str) -> App {
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(manifest)],
            Arc::new(Fake::default()),
        );
        app
    }

    fn reply(app: &mut App, kind: Kind, answer: &str) {
        let _ = app.update(Message::Plugin(PluginMsg::Reply {
            plugin: "demo".to_owned(),
            load: app.plugins.generation,
            kind,
            pane: None,
            result: Ok(answer.as_bytes().to_vec()),
        }));
    }

    fn send(app: &mut App, msg: Msg) {
        let _ = app.update(message(msg));
    }

    /// The request of the `file` call the dialog would make now.
    fn file_request(app: &mut App, outcome: &Outcome) -> serde_json::Value {
        let dialog = app.w.plugin_file.as_ref().expect("a dialog");
        let request = dialog.request.clone();
        let call = Call::Command {
            id: String::new(),
            context: None,
        };
        let job = app.plugin_job("demo", &call).expect("a job");
        let bytes = file::request_json(&job.request, &request, outcome, api::MAX_INPUT_V3).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn files_log(app: &App) -> Vec<Logged> {
        let mut list: Vec<Logged> = app
            .plugin_log()
            .into_iter()
            .filter(|entry| entry.right == Right::Files)
            .map(|entry| entry.outcome)
            .collect();
        list.reverse();
        list
    }

    #[test]
    fn save_writes_only_after_the_confirmation() {
        let dir = TempDir::new();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"actions":[],"file":{"save":{"name":"alarms.json","text":"[1,2]"},"state":"x"}}"#,
        );
        let dialog = app.w.plugin_file.as_ref().expect("the dialog opens");
        assert_eq!(dialog.typed, "~/alarms.json");
        // Nothing is written while the dialog asks.
        let target = dir.0.join("alarms.json");
        assert!(!target.exists());
        assert_eq!(
            file_request(
                &mut app,
                &Outcome::Saved {
                    name: "a.json".into()
                }
            )["file"],
            serde_json::json!({"op": "save", "result": "saved", "name": "a.json", "state": "x"})
        );
        send(&mut app, Msg::Path(target.display().to_string()));
        send(&mut app, Msg::Confirm);
        assert!(app.w.plugin_file.is_none(), "closed after saving");
        assert_eq!(std::fs::read(&target).unwrap(), b"[1,2]");
        assert_eq!(files_log(&app), [Logged::Ok]);
    }

    #[test]
    fn an_existing_file_is_kept_and_the_dialog_stays() {
        let dir = TempDir::new();
        let target = dir.0.join("a.json");
        std::fs::write(&target, b"mine").unwrap();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"save":{"name":"a.json","text":"theirs"}}}"#,
        );
        send(&mut app, Msg::Path(target.display().to_string()));
        send(&mut app, Msg::Confirm);
        let dialog = app.w.plugin_file.as_ref().expect("still open");
        assert!(dialog.error.is_some());
        assert!(!dialog.working);
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");
        // Another name works.
        send(
            &mut app,
            Msg::Path(dir.0.join("b.json").display().to_string()),
        );
        send(&mut app, Msg::Confirm);
        assert!(app.w.plugin_file.is_none());
        assert_eq!(std::fs::read(dir.0.join("b.json")).unwrap(), b"theirs");
    }

    #[test]
    fn cancel_writes_nothing_and_tells_the_plugin() {
        let dir = TempDir::new();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"save":{"name":"a.json","text":"x"}}}"#,
        );
        send(
            &mut app,
            Msg::Path(dir.0.join("a.json").display().to_string()),
        );
        assert_eq!(
            file_request(&mut app, &Outcome::Cancelled)["file"],
            serde_json::json!({"op": "save", "result": "cancelled"})
        );
        let _ = app.plugin_file_key(&Key::Named(Named::Escape), Modifiers::empty());
        assert!(app.w.plugin_file.is_none());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
        assert_eq!(files_log(&app), [Logged::Declined]);
    }

    #[test]
    fn open_hands_over_only_the_chosen_file_s_name_and_content() {
        let dir = TempDir::new();
        let chosen = dir.0.join("filters.json");
        std::fs::write(&chosen, r#"{"f":1}"#).unwrap();
        std::fs::write(dir.0.join("other.json"), "secret").unwrap();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"open":{"extensions":["json"],"max_bytes":100}}}"#,
        );
        assert_eq!(app.w.plugin_file.as_ref().unwrap().typed, "~/");
        let outcome = file::open(&chosen, &["json".into()], 100, false)
            .map(|(name, content)| Outcome::Opened { name, content })
            .unwrap();
        let request = file_request(&mut app, &outcome);
        assert_eq!(
            request["file"],
            serde_json::json!({"op": "open", "result": "opened", "name": "filters.json", "text": "{\"f\":1}"})
        );
        assert_eq!(request["call"], "file");
        let text = request.to_string();
        assert!(!text.contains(dir.0.to_str().unwrap()), "no folder: {text}");
        assert!(!text.contains("secret"));
        send(&mut app, Msg::Path(chosen.display().to_string()));
        send(&mut app, Msg::Confirm);
        assert!(app.w.plugin_file.is_none());
        assert_eq!(files_log(&app), [Logged::Ok]);
    }

    #[test]
    fn a_file_of_five_mib_reaches_the_plugin() {
        let dir = TempDir::new();
        let chosen = dir.0.join("alarms.json");
        let content = "a".repeat(5 << 20);
        std::fs::write(&chosen, &content).unwrap();
        let fake = Arc::new(Fake::default());
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(vec![fixtures::installed_from(FILES)], fake.clone());
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"open":{"extensions":["json"]},"state":"s"}}"#,
        );
        // What the dialog hands to the plugin, through the exchange to the caller.
        let request = app
            .w
            .plugin_file
            .as_ref()
            .expect("the dialog")
            .request
            .clone();
        let outcome = file::open(&chosen, &["json".into()], file::MAX_FILE, false)
            .map(|(name, content)| Outcome::Opened { name, content })
            .unwrap();
        let job = app
            .plugin_file_request("demo", &request, &outcome)
            .expect("fits the request limit")
            .expect("a job");
        let exchange = app.job_exchange("demo", job).expect("a caller");
        iced::futures::executor::block_on(exchange).unwrap();
        let calls = fake.calls.lock().unwrap().clone();
        let sent: serde_json::Value = serde_json::from_str(calls.last().unwrap()).unwrap();
        assert_eq!(sent["call"], "file");
        assert_eq!(sent["file"]["text"].as_str().map(str::len), Some(5 << 20));
        // The dialog itself gets there too.
        send(&mut app, Msg::Path(chosen.display().to_string()));
        send(&mut app, Msg::Confirm);
        assert!(app.w.plugin_file.is_none(), "no error in the dialog");
        assert_eq!(files_log(&app), [Logged::Ok]);
    }

    #[test]
    fn open_refuses_files_over_the_limit_or_of_another_kind() {
        let dir = TempDir::new();
        let big = dir.0.join("big.json");
        std::fs::write(&big, "x".repeat(101)).unwrap();
        let csv = dir.0.join("a.csv");
        std::fs::write(&csv, "x").unwrap();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"open":{"extensions":["json"],"max_bytes":100}}}"#,
        );
        for path in [&big, &csv] {
            send(&mut app, Msg::Path(path.display().to_string()));
            send(&mut app, Msg::Confirm);
            let dialog = app.w.plugin_file.as_ref().expect("still open");
            assert!(dialog.error.is_some(), "{path:?}");
        }
        assert!(files_log(&app).is_empty());
    }

    #[test]
    fn only_api_3_commands_may_ask_for_a_file() {
        let answer = r#"{"actions":[],"file":{"save":{"name":"a","text":"x"}}}"#;
        // API 2: the key is ignored as before.
        let api2 = FILES.replace("api = 3", "api = 2");
        let mut app = demo_app(&api2);
        reply(&mut app, Kind::Command, answer);
        assert!(app.w.plugin_file.is_none());
        // API 3, a background call: refused as an invalid answer.
        let mut app = demo_app(FILES);
        reply(&mut app, Kind::Status, answer);
        assert!(app.w.plugin_file.is_none());
        // A second request while the dialog is open is dropped.
        reply(&mut app, Kind::Command, answer);
        assert!(app.w.plugin_file.is_some());
        reply(&mut app, Kind::Command, r#"{"file":{"open":{}}}"#);
        assert!(app.w.plugin_file.as_ref().unwrap().request.is_save());
        assert_eq!(files_log(&app), [Logged::Refused]);
    }

    #[test]
    fn the_answer_to_a_cancelled_dialog_cannot_open_it_again() {
        let mut app = demo_app(FILES);
        let open = r#"{"file":{"open":{}}}"#;
        reply(&mut app, Kind::Command, open);
        send(&mut app, Msg::Cancel);
        assert!(app.w.plugin_file.is_none());
        // The answer to the `file` call with `cancelled` asks again: the user said no, so it is
        // refused (a plugin could otherwise keep the dialog open for ever).
        reply(&mut app, Kind::Command, open);
        assert!(app.w.plugin_file.is_none());
        // A command the user starts later may ask again.
        reply(&mut app, Kind::Command, open);
        assert!(app.w.plugin_file.is_some());
    }

    #[test]
    fn a_plugin_switched_off_meanwhile_gets_nothing_written() {
        let dir = TempDir::new();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"save":{"name":"a.json","text":"x"}}}"#,
        );
        app.plugins.list[0].state = crate::plugin_app::State::Disabled;
        send(
            &mut app,
            Msg::Path(dir.0.join("a.json").display().to_string()),
        );
        send(&mut app, Msg::Confirm);
        assert!(app.w.plugin_file.is_none());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn a_plugin_replaced_meanwhile_gets_nothing() {
        let dir = TempDir::new();
        let mut app = demo_app(FILES);
        reply(
            &mut app,
            Kind::Command,
            r#"{"file":{"save":{"name":"a.json","text":"x"}}}"#,
        );
        // Another version took its place before Save: nothing is written or handed over.
        app.plugins.list[0].installed.manifest.version = "2.0.0".into();
        send(
            &mut app,
            Msg::Path(dir.0.join("a.json").display().to_string()),
        );
        send(&mut app, Msg::Confirm);
        assert!(app.w.plugin_file.is_none());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
        assert!(files_log(&app).is_empty());
        assert!(
            app.notices.iter().any(|notice| notice.contains("demo")),
            "{:?}",
            app.notices
        );
        // Replaced while the file was read: the content goes nowhere.
        app.notices.clear();
        reply(&mut app, Kind::Command, r#"{"file":{"open":{}}}"#);
        let generation = {
            let dialog = app.w.plugin_file.as_mut().expect("a dialog");
            dialog.working = true;
            dialog.generation
        };
        app.plugins.list[0].installed.grants.installed += 1;
        let outcome = Outcome::Opened {
            name: "a.json".into(),
            content: b"secret".to_vec(),
        };
        let _ = app.plugin_file_done(generation, &Ok(outcome));
        assert!(app.w.plugin_file.is_none());
        assert!(files_log(&app).is_empty());
        assert!(!app.plugins.list[0].busy, "no file call");
        assert!(!app.notices.is_empty());
    }

    #[test]
    fn picking_an_entry_fills_the_path() {
        let mut dialog = Dialog::new(
            "demo",
            Version::default(),
            "Demo",
            None,
            Request {
                ask: Ask::Open {
                    extensions: vec!["json".into()],
                    max_bytes: 10,
                    binary: false,
                },
                state: None,
            },
        );
        dialog.entries = vec![
            ("dir".into(), true),
            ("a.json".into(), false),
            ("b.txt".into(), false),
        ];
        let offered: Vec<_> = dialog.offered().map(|(name, _)| name.as_str()).collect();
        assert_eq!(offered, ["dir", "a.json"]);
        let mut app = demo_app(FILES);
        app.w.plugin_file = Some(dialog);
        send(
            &mut app,
            Msg::Pick {
                name: "dir".into(),
                folder: true,
            },
        );
        assert_eq!(app.w.plugin_file.as_ref().unwrap().typed, "~/dir/");
        send(
            &mut app,
            Msg::Pick {
                name: "a.json".into(),
                folder: false,
            },
        );
        assert_eq!(app.w.plugin_file.as_ref().unwrap().typed, "~/dir/a.json");
    }

    #[test]
    fn the_listing_shows_folders_first_without_hidden_entries() {
        let dir = TempDir::new();
        std::fs::write(dir.0.join("b.json"), "").unwrap();
        std::fs::write(dir.0.join(".hidden"), "").unwrap();
        std::fs::create_dir(dir.0.join("z")).unwrap();
        assert_eq!(
            list(&dir.0),
            vec![("z".to_owned(), true), ("b.json".to_owned(), false)]
        );
    }
}
