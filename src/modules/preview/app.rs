// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview pane in the app (see `preview/`): a file of this computer or of an ssh host,
//! shown read-only beside the terminals.
//!
//! A preview pane is a pane of kind `preview` of the layout tree. The tree keeps only what the
//! pane is saved as (`{"path": …, "launch": …}`, the same way a pane of an unknown kind is kept,
//! see `pane_kinds.rs`); the state of the view lives in `App::previews`, by pane id, and goes
//! with the pane (a lazy sweep drops what no pane holds). The pane has no terminal: nothing is
//! typed into it, no broadcast, rule or plugin reads it (`Pane::is_content_only`).
//!
//! A remote file is read over the SFTP connection of the file browser when it is connected to
//! the host, else over one of its own, started the same way (the same ssh options and sharing
//! rules, no shell, nothing run on the host). A restored remote pane does not connect by
//! itself: it says so and connects on "Reload".

use iced::widget::mouse_area;
use iced::{Element, Task};

#[cfg(test)]
use super::saved::MAX_PATH;
use super::saved::{usable, Saved};
use super::PANE_KIND;
use crate::connection::Launch;
use crate::i18n::tr;
use crate::modules::files::app::Reply;
use crate::modules::files::browser::{self as files, Fs, Shared};
use crate::modules::preview::view::{self, Event};
use crate::pane_kinds::Foreign;
use crate::session::PaneId;
use crate::session_state::LaunchSnap;
use crate::shell::style::outline_icon_button;
use crate::{grid_size_of, App, Message, Pane, PaneCtx};

#[derive(Clone, Debug)]
pub enum Msg {
    /// What the view says.
    Ui(view::Msg),
    /// The connection of a remote pane came up (or why not).
    Connected(Reply<Result<Shared, String>>),
    Close,
}

/// The live part of a preview pane.
pub struct PreviewPane {
    pub state: view::State,
    /// `None`: this computer.
    launch: Option<Launch>,
    fs: Option<Fs>,
    connecting: bool,
    /// Read the file at the next chance (a restored local pane).
    due: bool,
}

/// `~` and `~/…` of this computer.
fn expand_tilde(path: &str) -> String {
    let rest = match path {
        "~" => Some(""),
        _ => path.strip_prefix("~/"),
    };
    match (rest, crate::envpath::home()) {
        (Some(rest), Some(home)) => format!(
            "{}/{rest}",
            home.display().to_string().trim_end_matches('/')
        ),
        _ => path.to_owned(),
    }
}

/// The path a selected text reads as: one line, absolute or `~/…`, no control characters.
fn path_in(text: &str) -> Option<String> {
    let text = text.trim();
    let one_line = !text.contains(['\n', '\r']) && !text.chars().any(char::is_control);
    let rooted = text.starts_with('/') || text.starts_with("~/");
    (one_line && rooted && text.len() > 1 && usable(text)).then(|| text.to_owned())
}

fn file_name(path: &str) -> String {
    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path);
    crate::hosts::printable_max(name, 120)
}

#[cfg(test)]
impl PreviewPane {
    pub(crate) fn has_connection(&self) -> bool {
        self.fs.is_some() && !self.connecting
    }
}

impl App {
    /// The settings of the module (`preview.*`).
    fn preview_settings(&self) -> view::Settings {
        let p = &self.settings.preview;
        super::settings_of(i64::from(p.max_size_mib), p.follow, p.wrap)
    }

    /// Whether the module is on: off, a preview leaf stays a placeholder with its data.
    pub(crate) fn preview_enabled(&self) -> bool {
        self.modules.is_enabled(super::module::ID)
    }

    /// A pane that was saved (kind `preview`) gets its view; a hostile state gets an empty one.
    pub(crate) fn preview_attach(&mut self, pane: &mut Pane) {
        let Some(Foreign { kind, state }) = pane.foreign.as_ref() else {
            return;
        };
        if kind.as_str() != PANE_KIND {
            return;
        }
        let state = state.clone();
        if let Some(title) = self.preview_attach_state(pane.id, &state) {
            pane.title = title;
        }
    }

    /// The module went on: every preview pane that stood as a placeholder while it was off gets
    /// its view and reads its file again.
    pub(crate) fn preview_reattach(&mut self) {
        let waiting: Vec<(PaneId, serde_json::Value)> = self
            .all_panes()
            .filter(|pane| !self.previews.contains_key(&pane.id))
            .filter_map(|pane| match &pane.foreign {
                Some(Foreign { kind, state }) if kind.as_str() == PANE_KIND => {
                    Some((pane.id, state.clone()))
                }
                _ => None,
            })
            .collect();
        for (id, state) in waiting {
            if let Some(title) = self.preview_attach_state(id, &state) {
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.title = title;
                }
            }
        }
    }

    /// The view of the preview pane `id` saved as `state`; its title. `None` while the module is
    /// off.
    fn preview_attach_state(&mut self, id: PaneId, state: &serde_json::Value) -> Option<String> {
        if !self.preview_enabled() {
            return None;
        }
        let saved: Saved = serde_json::from_value(state.clone()).unwrap_or_default();
        let had_host = saved.launch.is_some();
        let launch = saved.launch.filter(LaunchSnap::is_valid).map(|l| Launch {
            extras: Default::default(),
            host: l.host().to_owned(),
            user: l.user().map(str::to_owned),
            connect: l.connect(),
        });
        // A host that is not valid any more must not turn into a path of this computer.
        let path = if usable(&saved.path) && (launch.is_some() || !had_host) {
            saved.path
        } else {
            String::new()
        };
        let host = launch.as_ref().map(Launch::title);
        let mut state = view::State::new(id, &path, host.as_deref(), self.preview_settings());
        let mut due = false;
        if path.is_empty() {
            // nothing to read: the path field waits
        } else if launch.is_some() {
            state.fail(tr("Not connected. Reload to connect to the host.").to_owned());
        } else {
            due = true;
        }
        let title = if path.is_empty() {
            tr("Preview").to_owned()
        } else {
            file_name(&path)
        };
        self.previews.insert(
            id,
            PreviewPane {
                state,
                launch,
                fs: None,
                connecting: false,
                due,
            },
        );
        Some(title)
    }

    /// What the pane is saved as now.
    fn preview_saved(preview: &PreviewPane) -> serde_json::Value {
        let launch = preview
            .launch
            .as_ref()
            .and_then(|l| LaunchSnap::new(&l.host, l.user.as_deref(), l.connect));
        serde_json::to_value(Saved {
            path: preview.state.path.to_owned(),
            launch,
        })
        .unwrap_or_default()
    }

    /// A new pane beside the focused one that shows `path` (`""`: asks for one) of this
    /// computer or, with `launch`, of its host. The first read waits for the next sweep (local)
    /// or is started here (remote).
    pub(crate) fn open_preview(&mut self, path: &str, launch: Option<Launch>) -> Task<Message> {
        if !self.preview_enabled() {
            return Task::none();
        }
        if !path.is_empty() && !usable(path) {
            self.show_toast(tr("This path cannot be shown.").to_owned());
            return Task::none();
        }
        // A path of this computer may start with `~/` (the command `preview.open` takes one too).
        let path = &if launch.is_none() {
            expand_tilde(path)
        } else {
            path.to_owned()
        };
        let saved = Saved {
            path: path.to_owned(),
            launch: launch
                .as_ref()
                .and_then(|l| LaunchSnap::new(&l.host, l.user.as_deref(), l.connect)),
        };
        if launch.is_some() && saved.launch.is_none() {
            self.show_toast(tr("This path cannot be shown.").to_owned());
            return Task::none();
        }
        let size = grid_size_of(&self.focused().session);
        let state = serde_json::to_value(&saved).unwrap_or_default();
        let Some(mut pane) =
            self.foreign_pane(size, patina_ids::PaneKind(PANE_KIND.to_owned()), state)
        else {
            return Task::none();
        };
        let id = pane.id;
        self.preview_attach(&mut pane);
        self.split_in(crate::pages::Axis::Vertical, pane);
        if self.locate(id).is_none() {
            self.previews.remove(&id);
            return Task::none();
        }
        self.w.sidebar.focused = false;
        self.w.input_line_focused = false;
        let task = if path.is_empty() {
            let field = self.previews.get(&id).map(|p| p.state.path_id());
            field.map_or_else(Task::none, iced::widget::operation::focus)
        } else if launch.is_some() {
            self.preview_load(id, false)
        } else {
            Task::none()
        };
        Task::batch([crate::focus::release_text(), task])
    }

    /// After every message: reads what waits (restored panes), forgets the views of panes that
    /// are gone, hands the width of each pane to its view.
    pub(crate) fn previews_due(&mut self) -> Task<Message> {
        if self.previews.is_empty() {
            return Task::none();
        }
        let gone: Vec<PaneId> = self
            .previews
            .keys()
            .copied()
            .filter(|id| self.any_pane(*id).is_none())
            .collect();
        for id in gone {
            self.previews.remove(&id);
        }
        // Wrapping follows the width of the pane: its grid, which the layout sizes like any pane.
        let widths: Vec<(PaneId, f32)> = self
            .previews
            .keys()
            .filter_map(|id| {
                let size = self.any_pane(*id)?.session.window_size();
                Some((*id, f32::from(size.num_cols) * f32::from(size.cell_width)))
            })
            .collect();
        for (id, width) in widths {
            if let Some(p) = self.previews.get_mut(&id) {
                p.state.set_width(width);
            }
        }
        let due: Vec<PaneId> = self
            .previews
            .iter_mut()
            .filter_map(|(id, p)| std::mem::take(&mut p.due).then_some(*id))
            .collect();
        Task::batch(due.into_iter().map(|id| self.preview_load(id, false)))
    }

    /// Whether the timer for following a log should run.
    pub(crate) fn previews_tick_wanted(&self) -> bool {
        self.previews.values().any(|p| p.state.wants_ticks())
    }

    pub(crate) fn previews_tick(&mut self) -> Task<Message> {
        let ids: Vec<PaneId> = self.previews.keys().copied().collect();
        Task::batch(
            ids.into_iter()
                .map(|id| self.preview_message(id, Msg::Ui(view::Msg::Tick))),
        )
    }

    pub(crate) fn preview_message(&mut self, id: PaneId, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Close => {
                let Some((index, handle)) = self.locate(id) else {
                    return Task::none();
                };
                self.previews.remove(&id);
                self.close_pane_at(index, handle)
            }
            Msg::Connected(reply) => {
                let Some(result) = reply.take() else {
                    return Task::none();
                };
                let Some(p) = self.previews.get_mut(&id) else {
                    return Task::none();
                };
                p.connecting = false;
                match result {
                    Ok(shared) => {
                        p.fs = Some(Fs::Remote(shared));
                        self.preview_load(id, false)
                    }
                    Err(why) => {
                        p.state.fail(why);
                        Task::none()
                    }
                }
            }
            Msg::Ui(msg) => {
                if self.previews.contains_key(&id) && view::Msg::by_user(&msg) {
                    self.preview_focus(id);
                }
                let Some(p) = self.previews.get_mut(&id) else {
                    return Task::none();
                };
                let (task, event) = p.state.update(msg);
                let task = task.map(move |m| Message::Preview(id, Msg::Ui(m)));
                Task::batch([task, self.preview_event(id, event)])
            }
        }
    }

    fn preview_focus(&mut self, id: PaneId) {
        if let Some((index, handle)) = self.locate(id) {
            if index == self.w.active {
                self.set_focus(handle);
                self.w.sidebar.focused = false;
                self.w.input_line_focused = false;
            }
        }
    }

    fn preview_event(&mut self, id: PaneId, event: Event) -> Task<Message> {
        match event {
            Event::None => Task::none(),
            Event::Reload { quiet } => self.preview_load(id, quiet),
            Event::OpenLink { text, url } => {
                let local = self.previews.get(&id).is_some_and(|p| p.launch.is_none());
                self.open_hyperlink(&text, &text, &url, false, local);
                Task::none()
            }
            Event::Open(path) => {
                let Some(p) = self.previews.get_mut(&id) else {
                    return Task::none();
                };
                let path = if p.launch.is_none() {
                    expand_tilde(&path)
                } else {
                    path
                };
                if !usable(&path) {
                    p.state.fail(tr("This path cannot be shown.").to_owned());
                    return Task::none();
                }
                let host = p.launch.as_ref().map(Launch::title);
                p.state.open(&path, host.as_deref());
                self.preview_saved_to_pane(id);
                self.preview_load(id, false)
            }
            Event::LoadImages(paths) => {
                let Some(p) = self.previews.get(&id) else {
                    return Task::none();
                };
                let Some(fs) =
                    p.fs.clone()
                        .or_else(|| p.launch.is_none().then_some(Fs::Local))
                else {
                    return Task::none();
                };
                let dir = files::parent(&p.state.path);
                view::load_images(fs, dir, paths).map(move |m| Message::Preview(id, Msg::Ui(m)))
            }
        }
    }

    /// "Preview file" in the menu of a terminal: offered when the selection reads as the path of
    /// a file of the pane's computer (an ssh pane: of its host).
    pub(crate) fn preview_menu_entry(&self, id: PaneId) -> Option<PaneId> {
        if !self.preview_enabled() {
            return None;
        }
        let pane = self.pane_by_id(id)?;
        self.preview_target(pane)?;
        Some(id)
    }

    /// The file a terminal's selection names and the host it is on (`None`: this computer).
    fn preview_target(&self, pane: &Pane) -> Option<(String, Option<Launch>)> {
        if pane.is_content_only() || pane.tmux.is_some() {
            return None;
        }
        let path = path_in(&pane.session.copy_text(false)?)?;
        match &pane.launch {
            Some(launch) if launch.connect.is_ssh() => Some((path, Some(launch.clone()))),
            Some(_) => None,
            // A program like ssh in the foreground: the path may mean the other computer.
            None if pane.foreground == Some(true) => None,
            None => Some((expand_tilde(&path), None)),
        }
    }

    /// "Preview file": the selection of the pane in a preview pane.
    pub(crate) fn preview_selection(&mut self, id: PaneId) -> Task<Message> {
        let target = self
            .pane_by_id(id)
            .and_then(|pane| self.preview_target(pane));
        match target {
            Some((path, launch)) => self.open_preview(&path, launch),
            None => {
                self.show_toast(tr("The selection is not the path of a file.").to_owned());
                Task::none()
            }
        }
    }

    /// Files dropped on a preview pane: the first one is shown (of this computer).
    pub(crate) fn preview_drop(
        &mut self,
        id: PaneId,
        paths: &[std::path::PathBuf],
    ) -> Task<Message> {
        let Some(path) = paths.first().and_then(|p| p.to_str()).map(str::to_owned) else {
            self.show_toast(tr("This path cannot be shown.").to_owned());
            return Task::none();
        };
        if let Some(p) = self.previews.get_mut(&id) {
            p.launch = None;
            p.fs = None;
            p.connecting = false;
        }
        self.preview_focus(id);
        self.preview_event(id, Event::Open(path))
    }

    /// A command of the module (`preview.*`): the one entry the command registry calls.
    /// `arg` is the path of `preview.open`.
    pub(crate) fn preview_command(&mut self, name: &str, arg: Option<&str>) -> Task<Message> {
        if name == "open" {
            return self.open_preview(arg.unwrap_or("").trim(), None);
        }
        let id = self.focused().id;
        let msg = match name {
            "reload" => view::Msg::Reload,
            "find" => view::Msg::SearchOpen,
            "copy" => view::Msg::Copy,
            "source" => view::Msg::ToggleMode,
            "wrap" => view::Msg::ToggleWrap,
            "follow" => view::Msg::ToggleFollow,
            _ => return Task::none(),
        };
        if !self.previews.contains_key(&id) {
            return Task::none();
        }
        self.preview_message(id, Msg::Ui(msg))
    }

    /// The pane's title and saved state follow the path.
    fn preview_saved_to_pane(&mut self, id: PaneId) {
        let Some(p) = self.previews.get(&id) else {
            return;
        };
        let (value, title) = (Self::preview_saved(p), file_name(&p.state.path));
        if let Some(pane) = self.any_pane_mut(id) {
            if let Some(foreign) = pane.foreign.as_mut() {
                foreign.state = value;
            }
            pane.title = title;
        }
    }

    /// Reads the file again (`quiet`: the follow timer, only when the size, time or inode changed).
    fn preview_load(&mut self, id: PaneId, quiet: bool) -> Task<Message> {
        let settings = self.preview_settings();
        let Some(p) = self.previews.get_mut(&id) else {
            return Task::none();
        };
        if p.state.path.is_empty() {
            return Task::none();
        }
        let fs = match (&p.fs, &p.launch) {
            (Some(fs), _) => fs.clone(),
            (None, None) => Fs::Local,
            (None, Some(_)) if p.connecting => return Task::none(),
            (None, Some(launch)) => {
                let launch = launch.clone();
                return self.preview_connect(id, launch);
            }
        };
        if !quiet {
            p.state.start_loading();
        }
        let known = quiet.then(|| p.state.known_stamp()).flatten();
        let path = p.state.path.to_owned();
        view::load(fs, path, settings, known).map(move |m| Message::Preview(id, Msg::Ui(m)))
    }

    /// The connection of a remote pane: the file browser's when it is connected to the host,
    /// else a new one (the same call as the file browser makes).
    fn preview_connect(&mut self, id: PaneId, launch: Launch) -> Task<Message> {
        if let Some(shared) = self.files_session(&launch) {
            if let Some(p) = self.previews.get_mut(&id) {
                p.fs = Some(Fs::Remote(shared));
            }
            return self.preview_load(id, false);
        }
        let fake = self.w.files.fake_root.clone();
        let argv = files::argv(&launch, &self.files_sharing(&launch));
        let Some(p) = self.previews.get_mut(&id) else {
            return Task::none();
        };
        p.connecting = true;
        p.state.start_loading();
        let (tx, rx) = iced::futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let result = argv
                .and_then(|(program, args)| {
                    crate::modules::files::app::spawn(&program, &args, fake)
                })
                .map(Shared::new);
            let _ = tx.send(result);
        });
        Task::future(async move {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(tr("The connection could not be made.").to_owned()));
            Message::Preview(id, Msg::Connected(Reply::new(result)))
        })
    }

    /// Keys while the focused pane is a preview: the view's own and scrolling; shortcuts pass,
    /// nothing reaches a session. `None`: the focused pane is no preview.
    pub(crate) fn preview_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        text: Option<&str>,
    ) -> Option<Task<Message>> {
        let id = self.focused().id;
        self.previews.get(&id)?;
        if let Some(action) = self
            .key_action(key, modifiers, text)
            .filter(|action| self.shortcut_applies(*action))
        {
            // A key that types into a terminal has nothing to type into here.
            return action.shell_bytes().map(|_| Task::none());
        }
        let p = self.previews.get(&id)?;
        let msg = p.state.key(key, modifiers);
        let task = match msg {
            Some(msg) => self.preview_message(id, Msg::Ui(msg)),
            None if p.state.is_editing_path() => Task::none(),
            None => p
                .state
                .scroll_key(key)
                .map(move |m| Message::Preview(id, Msg::Ui(m))),
        };
        Some(task)
    }

    /// The pane's content: the framed view with a close button.
    pub(crate) fn preview_content<'a>(
        &'a self,
        ctx: &PaneCtx,
        id: PaneId,
        focused: bool,
    ) -> Option<Element<'a, Message>> {
        let p = self.previews.get(&id)?;
        let t = crate::tokens_iced::tokens();
        let close = outline_icon_button(
            t,
            crate::ui::Name::Close,
            tr("Close"),
            Message::Preview(id, Msg::Close),
        );
        let framed = p.state.framed(
            t,
            patina_ids::PaneId(id),
            focused && ctx.several,
            std::rc::Rc::new(Message::Shell),
            move |m| Message::Preview(id, Msg::Ui(m)),
            vec![close],
        );
        Some(mouse_area(framed).on_press(Message::FocusPane(id)).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::Connect;
    use crate::test_dir::TempDir;
    use crate::test_env::{app, key_press};
    use iced::keyboard::{key::Named, Key, Modifiers};

    fn write(dir: &TempDir, name: &str, body: &str) -> String {
        let path = dir.0.join(name);
        std::fs::write(&path, body).unwrap();
        path.display().to_string()
    }

    /// The pane the app opened last: its id.
    fn open(app: &mut App, path: &str) -> PaneId {
        let _ = app.open_preview(path, None);
        let id = app.focused().id;
        assert!(
            app.previews.contains_key(&id),
            "the focused pane is the preview"
        );
        id
    }

    /// Reads what the pane waits for, as the runtime would after the task ran.
    fn load_now(app: &mut App, id: PaneId) {
        let p = &app.previews[&id];
        let fs = p.fs.clone().unwrap_or(Fs::Local);
        let reply = view::answer(&fs, &p.state.path, view::Settings::default(), None);
        let _ = app.update(Message::Preview(id, Msg::Ui(view::Msg::Loaded(reply))));
    }

    #[test]
    fn only_a_rooted_single_line_selection_reads_as_a_path() {
        assert_eq!(
            path_in("  /var/log/syslog\n").as_deref(),
            Some("/var/log/syslog")
        );
        assert_eq!(path_in("~/notes.md").as_deref(), Some("~/notes.md"));
        for no in [
            "",
            "/",
            "notes.md",
            "a/b",
            "/a\n/b",
            "/a\u{1b}[31m",
            "-rf /",
            "https://x/y",
        ] {
            assert_eq!(path_in(no), None, "{no:?}");
        }
        assert_eq!(path_in(&format!("/{}", "x".repeat(MAX_PATH))), None);
    }

    #[test]
    fn the_menu_entry_needs_a_selection_that_is_a_path() {
        let mut app = app();
        let id = app.focused().id;
        assert_eq!(app.preview_menu_entry(id), None);
        let panes = app.tab().panes.len();
        let _ = app.preview_selection(id);
        assert_eq!(app.tab().panes.len(), panes);
        // A palette entry asks for the path in a new pane.
        let _ = app.run_user_command("preview.open");
        assert_eq!(app.tab().panes.len(), panes + 1);
        assert!(app.previews[&app.focused().id].state.is_editing_path());
    }

    #[test]
    fn the_shortcut_opens_a_preview_pane_with_the_path_field_ready() {
        let mut app = app();
        let panes = app.tab().panes.len();
        let _ = app.update(key_press(
            Key::Character("o".into()),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
            None,
        ));
        assert_eq!(app.tab().panes.len(), panes + 1);
        assert!(app.previews[&app.focused().id].state.is_editing_path());
    }

    #[test]
    fn a_file_opens_beside_the_terminal_and_is_saved_as_a_preview_leaf() {
        let dir = TempDir::sub("preview-open");
        let path = write(&dir, "notes.md", "# Title\n\nsome *text*\n");
        let mut app = app();
        let first = app.focused().id;
        let id = open(&mut app, &path);
        assert_ne!(first, id);
        assert_eq!(app.tab().panes.len(), 2);
        assert!(app.focused().is_content_only());
        assert_eq!(app.focused().title, "notes.md");
        load_now(&mut app, id);
        assert!(app.previews[&id].state.document().is_some());
        let _ = app.view();
        crate::i18n::set_language(crate::i18n::Lang::De);
        let _ = app.view();
        crate::i18n::set_language(crate::i18n::Lang::En);
        // Saved as a leaf of its own kind with the path.
        let json = serde_json::to_value(app.snapshot()).unwrap();
        let text = json.to_string();
        assert!(text.contains(r#""kind":"preview""#), "{text}");
        assert!(text.contains(&path.replace('\\', "\\\\")), "{text}");
    }

    #[test]
    fn a_saved_preview_comes_back_and_reads_its_file() {
        let dir = TempDir::sub("preview-restore");
        let path = write(&dir, "data.json", r#"{"a": [1, 2, 3]}"#);
        let file = dir.0.join("session.json");
        let mut first = app();
        let _ = first.open_preview(&path, None);
        std::fs::write(&file, serde_json::to_vec(&first.snapshot()).unwrap()).unwrap();
        let (mut app, _task) = App::with_state(Some(crate::test_env::shell()), Some(file), true);
        assert_eq!(app.tab().panes.len(), 2);
        let id = app
            .tab()
            .panes
            .iter()
            .map(|(_, p)| p.id)
            .find(|id| app.previews.contains_key(id))
            .expect("the preview came back");
        assert!(app.previews[&id].due);
        let _ = app.previews_due();
        assert!(!app.previews[&id].due);
        load_now(&mut app, id);
        assert!(app.previews[&id].state.document().is_some());
    }

    #[test]
    fn a_hostile_saved_state_gives_an_empty_pane_not_a_read() {
        let mut app = app();
        let size = grid_size_of(&app.focused().session);
        for state in [
            serde_json::json!({"path": "/etc/passwd\u{0}x"}),
            serde_json::json!({"path": "x".repeat(MAX_PATH + 1)}),
            serde_json::json!({"path": "/etc/hostname", "launch": {"host": "-oProxyCommand=x"}}),
            serde_json::json!("nonsense"),
            serde_json::json!({"path": 7}),
        ] {
            let pane = app
                .foreign_pane(size, patina_ids::PaneKind(PANE_KIND.to_owned()), state)
                .unwrap();
            let p = &app.previews[&pane.id];
            assert!(p.state.path.is_empty() && !p.due && p.launch.is_none());
        }
    }

    #[test]
    fn a_remote_pane_waits_for_the_user_and_reads_over_its_connection() {
        let host = TempDir::sub("preview-host");
        write(&host, "a.csv", "x,y\n1,2\n");
        let launch = Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: Some("admin".into()),
            connect: Connect::Ssh,
        };
        let snap = LaunchSnap::new("web01", Some("admin"), Connect::Ssh).unwrap();
        let mut app = app();
        app.w.files.fake_root = Some(host.0.clone());
        let size = grid_size_of(&app.focused().session);
        let state = serde_json::json!({"path": "/a.csv", "launch": snap});
        let pane = app
            .foreign_pane(size, patina_ids::PaneKind(PANE_KIND.to_owned()), state)
            .unwrap();
        let id = pane.id;
        app.split_in(crate::pages::Axis::Vertical, pane);
        // Restored: no connection, no read; the pane says so.
        assert!(!app.previews[&id].due);
        assert!(app.previews[&id].fs.is_none());
        assert_eq!(app.previews[&id].launch.as_ref(), Some(&launch));
        // The connection comes up (the fake server, never ssh): the file is read through it.
        let session =
            crate::modules::files::app::spawn("", &[], app.w.files.fake_root.clone()).unwrap();
        app.previews.get_mut(&id).unwrap().fs = Some(Fs::Remote(Shared::new(session)));
        load_now(&mut app, id);
        let doc = app.previews[&id].state.document().expect("read over sftp");
        assert!(matches!(doc.body, crate::modules::preview::Body::Table(_)));
    }

    #[test]
    fn a_drop_on_a_preview_shows_the_file_and_types_nothing() {
        let dir = TempDir::sub("preview-drop");
        let a = write(&dir, "a.txt", "first");
        let b = write(&dir, "b.txt", "second");
        let mut app = app();
        let id = open(&mut app, &a);
        let _ = app.dnd_message(crate::dnd_app::Msg::Dropped(std::path::PathBuf::from(&b)));
        let _ = app.dnd_message(crate::dnd_app::Msg::Settle);
        assert_eq!(app.previews[&id].state.path, b);
        assert_eq!(app.focused().title, "b.txt");
        assert!(app.w.dnd.card.is_none());
    }

    #[test]
    fn keys_scroll_the_view_and_never_reach_a_session() {
        let dir = TempDir::sub("preview-keys");
        let path = write(&dir, "a.txt", &"line\n".repeat(500));
        let mut app = app();
        let id = open(&mut app, &path);
        load_now(&mut app, id);
        for key in [
            Key::Named(Named::PageDown),
            Key::Named(Named::End),
            Key::Character("x".into()),
        ] {
            let _ = app.update(key_press(key, Modifiers::empty(), Some("x")));
        }
        // Ctrl+F opens the search bar of the view.
        let _ = app.update(key_press(Key::Character("f".into()), Modifiers::CTRL, None));
        assert!(app.previews[&id].state.is_searching());
        let _ = app.update(key_press(
            Key::Named(Named::Escape),
            Modifiers::empty(),
            None,
        ));
        assert!(!app.previews[&id].state.is_searching());
    }

    #[test]
    fn wrapping_follows_the_width_of_the_pane() {
        let dir = TempDir::sub("preview-wrap-width");
        let path = write(
            &dir,
            "long.txt",
            &format!("{}\nshort\n", "word ".repeat(40)),
        );
        let mut app = app();
        let id = open(&mut app, &path);
        load_now(&mut app, id);
        let _ = app.run_user_command("preview.wrap");
        assert!(app.previews[&id].state.wraps());
        let _ = app.previews_due();
        let rows = app.previews[&id].state.row_count();
        // Two lines of the file; 200 characters in a pane about as wide as the terminal's
        // 80 columns fit on a few rows, not on one row per few characters.
        assert!((3..=6).contains(&rows), "{rows}");
    }

    #[test]
    fn commands_open_reload_and_toggle() {
        let dir = TempDir::sub("preview-commands");
        let path = write(&dir, "a.log", "one\ntwo\n");
        let mut app = app();
        let _ = app.preview_command("open", Some(&path));
        let id = app.focused().id;
        assert!(app.previews.contains_key(&id));
        load_now(&mut app, id);
        let wrap = app.previews[&id].state.wraps();
        let _ = app.run_user_command("preview.wrap");
        assert_ne!(app.previews[&id].state.wraps(), wrap);
        let _ = app.run_user_command("preview.find");
        assert!(app.previews[&id].state.is_searching());
        let _ = app.preview_command("no-such-command", None);
        // `open` with no path asks for one: the path field is open.
        let _ = app.preview_command("open", None);
        let empty = app.focused().id;
        assert!(app.previews[&empty].state.is_editing_path());
        // A path that is not usable opens nothing.
        let panes = app.tab().panes.len();
        let _ = app.preview_command("open", Some("a\0b"));
        assert_eq!(app.tab().panes.len(), panes);
    }

    #[test]
    fn the_registry_runs_the_commands_where_they_apply_and_passes_the_path() {
        use patina_commands::{ArgValue, Args, Caller};
        let dir = TempDir::sub("preview-registry");
        let path = write(&dir, "a.txt", "x");
        let mut app = app();
        // In a terminal the pane commands do not apply: nothing happens.
        let _ = app.run_user_command("preview.wrap");
        assert!(app.previews.is_empty());
        // `preview.open` takes the path as its argument.
        let mut args = Args::new();
        args.push("path", ArgValue::Text(path.clone())).unwrap();
        let rights = app.command_rights();
        let id = patina_ids::CommandId("preview.open".to_owned());
        let _ = app
            .run_command_with(&id, &args, &Caller::User, &rights)
            .unwrap();
        assert_eq!(app.previews[&app.focused().id].state.path, path);
        // And the commands are listed for the focused preview pane only.
        let ctx = app.command_context(false);
        let shown = |app: &App, ctx: &patina_when::Context| {
            app.keymap
                .visible(ctx)
                .iter()
                .any(|c| c.id.as_str() == "preview.wrap")
        };
        assert!(shown(&app, &ctx));
    }

    #[test]
    fn closing_the_pane_drops_its_view_and_a_lazy_sweep_catches_the_rest() {
        let dir = TempDir::sub("preview-close");
        let path = write(&dir, "a.txt", "x");
        let mut app = app();
        let id = open(&mut app, &path);
        let _ = app.update(Message::Preview(id, Msg::Close));
        assert!(app.previews.is_empty());
        assert_eq!(app.tab().panes.len(), 1);
        // A view whose pane is gone is dropped by the next sweep.
        app.previews.insert(
            9999,
            PreviewPane {
                state: view::State::new(9999, "", None, view::Settings::default()),
                launch: None,
                fs: None,
                connecting: false,
                due: false,
            },
        );
        let _ = app.previews_due();
        assert!(app.previews.is_empty());
    }
    #[test]
    fn a_path_with_a_tilde_opens_from_the_home_folder_for_the_command_too() {
        let mut app = app();
        let _ = app.open_preview("~/notes.md", None);
        let id = app.focused().id;
        let shown = app.previews[&id].state.path.clone();
        assert_eq!(shown, expand_tilde("~/notes.md"));
        if crate::envpath::home().is_some() {
            assert!(!shown.starts_with('~'), "{shown}");
        }
    }
}
