// SPDX-License-Identifier: GPL-3.0-or-later
//! The windows of the app: how they open, which window a message is for, and what each one shows.

use std::time::Duration;

use iced::{Element, Point, Size, Task, Theme};

use crate::i18n::{self, tr};
use crate::modal::Modal;
use crate::session::PaneId;
use crate::titlebar::{self, TabId};
use crate::{
    focus, grid_size_of, scaled_size, session_state, tabdrag, tabmenu, window_icon, App, Message,
    Pane, Tab, Win, MIN_SIZE,
};

/// At most this many windows are open at the same time.
pub(crate) const MAX_WINDOWS: usize = crate::session_state::MAX_WINDOWS;

/// Longest title of a window's visible tab in the tab menu, in characters.
const TARGET_TITLE_CHARS: usize = 28;

/// Names a window for as long as it exists (unlike its `iced::window::Id`, which a window that
/// is closed and opened again would change). Windows are numbered in the order of their keys.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub(crate) struct WinKey(pub(crate) u64);

/// How long a tab released outside its window waits for the window it was dropped on to show
/// (the pointer moving over it); then it opens in a new window.
const TEAR_WAIT: Duration = Duration::from_millis(300);

/// A tab released outside its window (see `App::tear_landed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tear {
    pub(crate) tab: TabId,
    /// The window it was dragged out of.
    pub(crate) from: WinKey,
}

/// The tick after which a torn-off tab opens in a new window.
pub(crate) fn tear_ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TEAR_WAIT, || Message::TearTimeout)
}

/// `message` as a message of the window `id`.
pub(crate) fn in_window(id: iced::window::Id, message: Message) -> Message {
    Message::In(id, Box::new(message))
}

/// The answer `message` of work the window `key` started, tagged with that window if it is
/// one of its own (a paste, a dialog's or card's answer, a focus query): `route` would otherwise
/// give it to the current window, which on Wayland need not be the one the user works in (a
/// tab was moved, the focus did not follow). Messages of a pane, of the settings dialog and of
/// the whole app stay as they are; so does a plugin's answer, which `route` gives to the window
/// that has its pane now.
pub(crate) fn for_window(key: WinKey, message: Message) -> Message {
    let own = matches!(
        message,
        Message::Paste(_)
            | Message::TabRenameFocus(_)
            | Message::HostDialog(_)
            | Message::HostNote(_)
            | Message::Picker(_)
            | Message::Palette(_)
            | Message::AllSearch(_)
            | Message::SnippetCard(_)
            | Message::Sidebar(_)
            | Message::LinkCard(_)
            | Message::SnippetScope(_)
            | Message::WhatsNew(_)
            | Message::Failures(_)
            | Message::Tunnel(_)
            | Message::Menu(_)
            | Message::TabMenu(_)
            | Message::ProfileMenu(_)
            | Message::BroadcastMenu(_)
            | Message::BroadcastPick(_)
            | Message::BroadcastCard(_)
            | Message::CloseConfirm(_)
            | Message::GroupConfirm(_)
    );
    if own {
        Message::For(key, Box::new(message))
    } else {
        message
    }
}

/// The size and maximised state the session saved for the first window: that of the first
/// window that is not the dropdown window (its tabs open in the first window).
pub(crate) fn boot_window(snapshot: &session_state::Snapshot) -> Option<(Size, bool)> {
    let part = snapshot.windows.iter().find(|part| !part.dropdown)?;
    let size = Size::new(part.width?, part.height?);
    (size.width > 0.0 && size.height > 0.0).then_some((size, part.maximized))
}

/// Every window, mutable, the acting one first (`w` and `parked` of the app, so its other fields
/// stay usable meanwhile).
pub(crate) fn all_windows_mut<'a>(
    w: &'a mut Win,
    parked: &'a mut [Win],
) -> impl Iterator<Item = &'a mut Win> {
    std::iter::once(w).chain(parked.iter_mut())
}

/// The tabs of every window, mutable (`w` and `parked` of the app, so its other fields stay
/// usable meanwhile).
pub(crate) fn all_tabs_mut<'a>(
    w: &'a mut Win,
    parked: &'a mut [Win],
) -> impl Iterator<Item = &'a mut Tab> {
    all_windows_mut(w, parked).flat_map(|win| win.tabs.iter_mut())
}

/// A pane `App::reveal_pane` showed: its window acts until `App::finish_reveal`.
pub(crate) struct Revealed {
    from: WinKey,
    owner: WinKey,
    /// Window tasks (focus, attention, dropdown); add more before `finish_reveal`.
    pub(crate) tasks: Vec<Task<Message>>,
}

/// Which windows exist and which one a message is for. The app acts on one window at a time:
/// `App::w`. The others wait in `App::parked`; a message of one of them swaps it in first
/// (`make_acting`), and after the message the current window is swapped back in.
impl App {
    /// Every window, the acting one first.
    pub(crate) fn windows(&self) -> impl Iterator<Item = &Win> {
        std::iter::once(&self.w).chain(&self.parked)
    }

    /// Every window, mutable, the acting one first.
    pub(crate) fn windows_mut(&mut self) -> impl Iterator<Item = &mut Win> {
        all_windows_mut(&mut self.w, &mut self.parked)
    }

    /// Every pane of every window in display order (windows in the order they were opened,
    /// tabs in strip order, panes in layout order), with its window and tab.
    pub(crate) fn panes_in_display_order(&self) -> impl Iterator<Item = (WinKey, &Tab, &Pane)> {
        self.window_keys()
            .into_iter()
            .filter_map(move |key| self.win(key))
            .flat_map(|win| {
                win.tabs
                    .iter()
                    .flat_map(move |tab| tab.ordered_panes().map(move |pane| (win.key, tab, pane)))
            })
    }

    pub(crate) fn window_count(&self) -> usize {
        1 + self.parked.len()
    }

    /// The keys of all windows in the order they were opened.
    pub(crate) fn window_keys(&self) -> Vec<WinKey> {
        let mut keys: Vec<WinKey> = self.windows().map(|win| win.key).collect();
        keys.sort();
        keys
    }

    /// The window `key`, acting or parked.
    pub(crate) fn win(&self, key: WinKey) -> Option<&Win> {
        self.windows().find(|win| win.key == key)
    }

    pub(crate) fn win_mut(&mut self, key: WinKey) -> Option<&mut Win> {
        self.windows_mut().find(|win| win.key == key)
    }

    /// The window with the `iced` id `id`.
    pub(crate) fn key_of(&self, id: iced::window::Id) -> Option<WinKey> {
        self.windows()
            .find(|win| win.window == Some(id))
            .map(|win| win.key)
    }

    /// The window that has the pane `id`.
    pub(crate) fn owner_of(&self, id: PaneId) -> Option<WinKey> {
        self.windows()
            .find(|win| win.locate(id).is_some())
            .map(|win| win.key)
    }

    /// A pane of any window.
    pub(crate) fn any_pane(&self, id: PaneId) -> Option<&Pane> {
        self.windows().find_map(|win| win.pane_by_id(id))
    }

    /// A pane of any window, mutable.
    pub(crate) fn any_pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        self.windows_mut().find_map(|win| {
            let (index, handle) = win.locate(id)?;
            win.tabs[index].panes.get_mut(handle)
        })
    }

    /// The pane `id` and its tab, in any window.
    pub(crate) fn tab_and_pane(&self, id: PaneId) -> Option<(&Tab, &Pane)> {
        self.windows().find_map(|win| {
            let (index, handle) = win.locate(id)?;
            let tab = &win.tabs[index];
            Some((tab, tab.panes.get(handle)?))
        })
    }

    /// The tab `id` of any window (tab ids are unique across windows).
    pub(crate) fn any_tab(&self, id: TabId) -> Option<&Tab> {
        self.windows()
            .flat_map(|win| win.tabs.iter())
            .find(|tab| tab.id == id)
    }

    /// Shows the pane `id` wherever it is: its window comes forward (a hidden dropdown opens; on
    /// Wayland the window asks for attention, with a notice), its tab is selected and the pane
    /// gets the focus. The pane's window is the acting one until `finish_reveal`, so the caller
    /// can work on `focused_mut()`. None, with nothing changed, when the pane is gone.
    pub(crate) fn reveal_pane(&mut self, id: PaneId) -> Option<Revealed> {
        let from = self.w.key;
        let owner = self.owner_of(id)?;
        let mut tasks = Vec::new();
        if owner != from {
            if self.win(owner).is_some_and(Win::hidden) {
                tasks.push(self.show_dropdown(owner, None));
            } else {
                self.make_acting(owner);
                if let Some(window) = self.w.window {
                    if crate::startup::on_wayland() {
                        // Wayland gives the focus to another window only with a token of the
                        // desktop: the window asks for attention instead.
                        tasks.push(iced::window::request_user_attention(
                            window,
                            Some(iced::window::UserAttention::Informational),
                        ));
                        self.add_notice(tr("The pane is in another Patina window.").to_owned());
                    } else {
                        tasks.push(iced::window::gain_focus(window));
                        self.focus_new_window(owner);
                    }
                }
            }
        }
        let Some((tab, handle)) = self.locate(id) else {
            self.make_acting(from);
            return None;
        };
        if tab != self.w.active {
            self.select_tab(tab);
            self.tab_shown();
        }
        self.set_focus(handle);
        self.finish_tab_rename(true);
        self.w.input_line_focused = false;
        if self.focused().rename.is_some() {
            self.cancel_rename(id);
        }
        Some(Revealed { from, owner, tasks })
    }

    /// Ends a `reveal_pane`: the update ends in the window it began in, whose strip now shows
    /// the pane's tab when it is the same window.
    pub(crate) fn finish_reveal(&mut self, revealed: Revealed) -> Task<Message> {
        let Revealed {
            from,
            owner,
            mut tasks,
        } = revealed;
        if owner != from {
            tasks.push(self.scroll_active_tab_into_view());
            self.make_acting(from);
        }
        Task::batch(tasks)
    }

    /// Makes the window `key` the acting one (`self.w`); false if there is no such window.
    pub(crate) fn make_acting(&mut self, key: WinKey) -> bool {
        if self.w.key == key {
            return true;
        }
        let Some(index) = self.parked.iter().position(|win| win.key == key) else {
            return false;
        };
        std::mem::swap(&mut self.w, &mut self.parked[index]);
        focus::set_window(self.w.key.0);
        true
    }

    /// Runs `f` with every window acting in turn (in the order they were opened). `f` must not
    /// close a window.
    pub(crate) fn for_each_window(&mut self, mut f: impl FnMut(&mut Self)) {
        let back = self.w.key;
        for key in self.window_keys() {
            if self.make_acting(key) {
                f(self);
            }
        }
        self.make_acting(back);
    }

    /// The window `key` is the one the user works in now.
    pub(crate) fn make_current(&mut self, key: WinKey) {
        self.serial += 1;
        let serial = self.serial;
        if let Some(win) = self.win_mut(key) {
            win.serial = serial;
            self.current = key;
        }
    }

    /// The window a message is for, and the message itself. A message of a window carries its
    /// id (`Message::In`); the events of a pane go to the window that has the pane; the settings
    /// dialog's own messages go to its window; everything else (timers, answers of background
    /// work, tests) goes to the current window. `None`: the window or pane is gone.
    pub(crate) fn route(&self, message: Message) -> Option<(WinKey, Message)> {
        // A tmux connection's news go to the window with its tabs.
        if let Message::Tmux(msg) = &message {
            return Some((self.tmux_window(msg), message));
        }
        let pane = match &message {
            Message::In(id, _) => {
                let key = self.key_of(*id)?;
                let Message::In(_, message) = message else {
                    return None;
                };
                return Some((key, *message));
            }
            Message::For(key, _) => {
                let key = *key;
                self.win(key)?;
                let Message::For(_, message) = message else {
                    return None;
                };
                return Some((key, *message));
            }
            Message::Term(pane, _)
            | Message::CommandFinished { pane, .. }
            | Message::View(pane, _)
            | Message::Search(pane, _)
            | Message::Rename(pane, _)
            | Message::RecordingStop(pane) => Some(*pane),
            // A plugin view in a pane (the answers of plugin views go to the current window).
            Message::Plugin(crate::plugin_app::Msg::ClosePane(pane)) => Some(*pane),
            _ => None,
        };
        let key = match pane {
            // A hidden tunnel console is in no window: the current one handles its events.
            Some(pane) if self.tunnels.owns(pane) => self.current,
            Some(pane) => self.owner_of(pane)?,
            None if matches!(message, Message::Settings(_) | Message::SettingsClick) => self
                .settings_window
                .filter(|key| self.win(*key).is_some())
                .unwrap_or(self.current),
            None => self.current,
        };
        Some((key, message))
    }

    /// Opens a new window with one fresh tab (default profile) that starts in `cwd`.
    pub(crate) fn open_window(&mut self, cwd: Option<std::path::PathBuf>) -> Task<Message> {
        self.open_window_with(cwd, None)
    }

    /// Like `open_window`; `token` (a launcher's activation token) lets it take the focus on
    /// Wayland.
    pub(crate) fn open_window_with(
        &mut self,
        cwd: Option<std::path::PathBuf>,
        token: Option<String>,
    ) -> Task<Message> {
        if self.window_count() >= MAX_WINDOWS {
            return self.too_many_windows();
        }
        let Some(tab) = self.fresh_tab(cwd) else {
            return Task::none();
        };
        self.add_window_with(tab, token)
    }

    /// A new tab with a shell of the default profile in `cwd` (not part of any window yet).
    pub(crate) fn fresh_tab(&mut self, cwd: Option<std::path::PathBuf>) -> Option<Tab> {
        let size = grid_size_of(&self.focused().session);
        let pane = self.spawn_profile(size, cwd, None, true, false)?;
        let panes = crate::pages::Panes::new(pane.id, pane);
        Some(self.new_tab_of(panes))
    }

    pub(crate) fn too_many_windows(&mut self) -> Task<Message> {
        self.add_notice(i18n::fill(
            tr("There are already {count} windows."),
            &[("count", &MAX_WINDOWS.to_string())],
        ));
        Task::none()
    }

    /// Opens a window that shows `tab`, of the size of the acting window; it becomes the current
    /// window.
    pub(crate) fn add_window(&mut self, tab: Tab) -> Task<Message> {
        self.add_window_with(tab, None)
    }

    fn add_window_with(&mut self, tab: Tab, token: Option<String>) -> Task<Message> {
        let size = self.new_window_size();
        let (key, open) = self.park_window(vec![tab], 0, size, false, token);
        self.focus_new_window(key);
        log::info!("window opened ({} now)", self.window_count());
        open
    }

    /// The size of a new normal window: that of the acting one (a hidden dropdown has none
    /// to give).
    fn new_window_size(&self) -> Size {
        if self.w.dropdown {
            scaled_size(crate::INITIAL_SIZE)
        } else {
            self.w
                .normal_size
                .unwrap_or(Size::new(self.w.window_width, self.w.window_height))
        }
    }

    /// The window `key` was just opened: it is the current one and has the keyboard focus (the
    /// window system says so soon too).
    pub(crate) fn focus_new_window(&mut self, key: WinKey) {
        for win in self.windows_mut() {
            win.focused = win.key == key;
        }
        self.close_tab_menus();
        self.make_current(key);
    }

    /// A window of `size` with `tabs` (`active` shown) that is not on the screen yet. `tabs`
    /// must not be empty.
    pub(crate) fn new_win(&mut self, tabs: Vec<Tab>, active: usize, size: Size) -> Win {
        let key = WinKey(self.next_win);
        self.next_win += 1;
        let mut win = Win::new(key);
        (win.window_width, win.window_height) = (size.width, size.height);
        win.normal_size = Some(size);
        win.active = if active < tabs.len() { active } else { 0 };
        win.anim_seen.active = tabs
            .get(win.active)
            .map_or(win.anim_seen.active, |tab| tab.id);
        win.anims.set_enabled(self.animations_wanted());
        win.tabs = tabs;
        win.focused = false;
        win.meter_items = self.w.meter_items.clone();
        win
    }

    /// Opens a window of `size` with `tabs` (`active` shown) behind the others; maximised if
    /// `maximized`. `tabs` must not be empty.
    fn park_window(
        &mut self,
        tabs: Vec<Tab>,
        active: usize,
        size: Size,
        maximized: bool,
        token: Option<String>,
    ) -> (WinKey, Task<Message>) {
        let mut win = self.new_win(tabs, active, size);
        let key = win.key;
        let (id, open) = iced::window::open(Self::window_settings(size));
        win.window = Some(id);
        self.parked.push(win);
        (key, Self::after_open(open, maximized, token))
    }

    /// What follows when a window is open: maximised if `maximized`, activated with `token`
    /// (Wayland), and the size of its screen is asked for (the dropdown window's size).
    pub(crate) fn after_open(
        open: Task<iced::window::Id>,
        maximized: bool,
        token: Option<String>,
    ) -> Task<Message> {
        open.then(move |id| {
            Task::batch([
                if maximized {
                    iced::window::maximize(id, true)
                } else {
                    Task::none()
                },
                token
                    .clone()
                    .map_or_else(Task::none, |token| crate::startup::activate_with(id, token)),
                Self::ask_monitor(id),
            ])
        })
    }

    /// Asks for the size of the screen of the window `id` and the scale factor (answered as
    /// `Message::Monitor` and `Message::ScaleFactor`).
    pub(crate) fn ask_monitor(id: iced::window::Id) -> Task<Message> {
        Task::batch([
            iced::window::monitor_size(id).map(move |size| in_window(id, Message::Monitor(size))),
            iced::window::scale_factor(id)
                .map(move |scale| in_window(id, Message::ScaleFactor(scale))),
        ])
    }

    /// After a session with several windows was restored into the acting window: the tabs from
    /// `first` on (from the snapshot indices `restored`) go to the windows of `snapshot`, the
    /// first window's tabs stay. A window whose tabs all failed to start stays closed; if the
    /// acting window has none, the next window's tabs take its place.
    pub(crate) fn restore_windows(
        &mut self,
        first: usize,
        restored: &[usize],
        snapshot: &session_state::Snapshot,
    ) -> Task<Message> {
        let counts = snapshot.window_counts();
        let parts = &snapshot.windows;
        if parts.is_empty() || first > self.w.tabs.len() {
            return Task::none();
        }
        let mut starts = Vec::with_capacity(counts.len());
        let mut owner = Vec::new();
        for (window, &count) in counts.iter().enumerate() {
            starts.push(owner.len());
            owner.extend(std::iter::repeat_n(window, count));
        }
        let mut groups: Vec<Vec<(usize, Tab)>> =
            std::iter::repeat_with(Vec::new).take(parts.len()).collect();
        for (&saved, tab) in restored.iter().zip(self.w.tabs.split_off(first)) {
            let window = owner.get(saved).copied().unwrap_or(0);
            groups[window].push((saved, tab));
        }
        let shown_of = |window: usize, tabs: &[(usize, Tab)]| {
            let shown = starts[window] + parts[window].active;
            tabs.iter()
                .position(|(saved, _)| *saved == shown)
                .unwrap_or(0)
        };
        let mut tasks = Vec::new();
        for (window, tabs) in groups.into_iter().enumerate() {
            if tabs.is_empty() {
                continue;
            }
            let part = &parts[window];
            // The dropdown window stays hidden until it is shown (`patina --toggle`); without
            // the socket nothing could show it, so its tabs open like those of a normal window.
            if part.dropdown && self.serving && !self.windows().any(|win| win.dropdown) {
                let shown = shown_of(window, &tabs);
                let tabs = tabs.into_iter().map(|(_, tab)| tab).collect();
                self.add_hidden_dropdown(tabs, shown);
                continue;
            }
            // Without room for another window, the tabs join the first one.
            if window == 0 || self.w.tabs.is_empty() || self.window_count() >= MAX_WINDOWS {
                // Into the first window: `active` points at its shown tab already (or else
                // at that of the window whose tabs take its place).
                let shown = shown_of(window, &tabs);
                if window > 0 && self.w.tabs.len() == first {
                    self.w.active = first + shown;
                }
                self.w.tabs.extend(tabs.into_iter().map(|(_, tab)| tab));
                continue;
            }
            let shown = shown_of(window, &tabs);
            let size = Size::new(
                part.width.unwrap_or(self.w.window_width),
                part.height.unwrap_or(self.w.window_height),
            );
            let tabs = tabs.into_iter().map(|(_, tab)| tab).collect();
            tasks.push(self.park_window(tabs, shown, size, part.maximized, None).1);
        }
        if self.w.active >= self.w.tabs.len() {
            self.w.active = 0;
        }
        log::info!("windows restored: {} open", self.window_count());
        Task::batch(tasks)
    }

    /// The acting window is to close (its close button, the window system): with protected tabs
    /// in it, ask first. The last window ends Patina (`quit`).
    pub(crate) fn request_close_window(&mut self) -> Task<Message> {
        // Changes waiting on a settings page are asked about first (the dialog opens).
        if self.settings_here() && self.settings_ask_before(crate::settings_save::Then::Quit) {
            return Task::none();
        }
        // The dropdown window only hides: its tabs stay for the next `patina --toggle`. Without
        // the socket no `patina --toggle` reaches it: it closes like any window.
        if self.w.dropdown && self.serving {
            return self.hide_dropdown();
        }
        // Closing ends Patina while shells are held: keep them running, or end them all?
        if self.window_close_quits() && self.persist_asks() {
            return self.ask_close(tabmenu::PendingClose::new(
                Vec::new(),
                tabmenu::CloseWhy::KeepShells,
            ));
        }
        let protected = self.w.tabs.iter().filter(|tab| tab.protected).count();
        // With "Ask before closing running programs": the programs other than the shells.
        let all: Vec<usize> = (0..self.w.tabs.len()).collect();
        let names = crate::extras_app::program_names(&self.running_programs(&all));
        // Closing the last window ends Patina: running SSH tunnels stop too.
        let tunnels = if self.window_close_quits() && !self.tunnels.quit_confirmed {
            self.tunnels.running()
        } else {
            0
        };
        let why = match protected {
            0 if names.is_empty() && tunnels == 0 => return self.close_window(),
            0 if names.is_empty() => tabmenu::CloseWhy::Tunnels(tunnels),
            0 => tabmenu::CloseWhy::Running(tabmenu::RunScope::Window),
            _ => tabmenu::CloseWhy::Window { protected },
        };
        let named = !matches!(why, tabmenu::CloseWhy::Tunnels(_));
        let mut pending = tabmenu::PendingClose::new(Vec::new(), why).running(names);
        if named {
            pending.tunnels = tunnels;
        }
        self.ask_close(pending)
    }

    /// Whether closing the acting window ends Patina: it is the last one, or only hidden
    /// windows stay that no later start can show again.
    pub(crate) fn window_close_quits(&self) -> bool {
        let nothing_shown = self.parked.iter().all(|win| win.hidden());
        self.parked.is_empty() || (nothing_shown && !self.serving)
    }

    /// Closes the acting window with its tabs (their recordings are finished first) and writes
    /// the session without them. The last window ends Patina instead (`quit`).
    pub(crate) fn close_window(&mut self) -> Task<Message> {
        // Hidden windows alone keep Patina only if a later start can show them again.
        if self.window_close_quits() {
            // Running SSH tunnels stop with Patina: asked first (once).
            if let Some(task) = self.tunnel_quit_guard(Vec::new(), Vec::new()) {
                return task;
            }
            if let Some(task) = self.agent_quit_guard(Vec::new()) {
                return task;
            }
            return self.quit();
        }
        // "Quit" was answered for a quit that did not happen (another window came meanwhile):
        // a later quit asks again; so does "Keep your shells running?".
        self.tunnels.quit_confirmed = false;
        self.persist.answer = None;
        // Its tabs can be opened again, the first one first (the history keeps the ten newest:
        // with more tabs, the first ten).
        for index in (0..self.w.tabs.len()).rev() {
            self.remember_tab(index);
        }
        // All writers are told first, so the waiting for them overlaps.
        for tab in &self.w.tabs {
            tab.panes
                .iter()
                .for_each(|(_, pane)| pane.session.signal_stop_recording());
        }
        for index in 0..self.w.tabs.len() {
            self.stop_recordings_in_tab(index);
        }
        let task = self.drop_acting_window();
        self.save_session();
        task
    }

    /// Removes the acting window (it has no tab left, or they end with it) and closes it on the
    /// screen; the most recent other window acts from now on. The last window is never removed:
    /// Patina ends instead.
    pub(crate) fn drop_acting_window(&mut self) -> Task<Message> {
        // A window on the screen before the hidden dropdown window.
        let Some(next) = self
            .parked
            .iter()
            .enumerate()
            .max_by_key(|(_, win)| (!win.hidden(), win.serial))
            .map(|(index, _)| index)
        else {
            // Its last tab closed: its held shells end with it, as with any closed tab (the
            // panes are not dropped at the end, see `quit`).
            self.persist.answer = None;
            self.persist_release_all();
            self.stop_all_tunnels();
            self.tmux_kill_all();
            self.view_env.pending.delete_all();
            // What plugins stored and is not yet written (as `quit` does).
            crate::plugin::store::flush_all();
            self.agent_quit_sessions();
            return iced::exit();
        };
        // Tunnels belong to the application: the consoles of its tabs hide, the tunnels run on.
        for index in 0..self.w.tabs.len() {
            self.park_consoles(index);
        }
        // The AI session of the window ends with it (its history is the application's to keep).
        let session = self.agent_end_session(crate::modules::ai::agent::session::Why::Window);
        let next = self.parked.swap_remove(next);
        let closed = std::mem::replace(&mut self.w, next);
        if self.current == closed.key {
            self.make_current(self.w.key);
        }
        // The settings dialog closes with its window (what is typed in it is applied).
        let settings = if self.settings_window == Some(closed.key) {
            self.close_settings()
        } else {
            Task::none()
        };
        focus::forget_window(closed.key.0);
        self.close_tab_menus();
        focus::set_window(self.w.key.0);
        log::info!("window closed ({} left)", self.window_count());
        let close = closed.window.map_or_else(Task::none, iced::window::close);
        // Its tabs go with it: their shells end (and broadcasts only they took part in).
        drop(closed);
        self.prune_input_lines();
        // tmux connections without tabs now detach.
        self.tmux_prune_links();
        Task::batch([session, settings, close])
    }

    /// The other windows a tab of the acting window can move into, in the order they were
    /// opened (as many as the tab menu shows).
    pub(crate) fn move_targets(&self) -> Vec<WinKey> {
        self.shown_keys()
            .into_iter()
            .filter(|key| *key != self.w.key)
            .take(usize::from(tabmenu::MAX_TARGETS))
            .collect()
    }

    /// The keys of the windows on the screen (not the hidden dropdown window), in the order
    /// they were opened: "Window N" counts these.
    pub(crate) fn shown_keys(&self) -> Vec<WinKey> {
        self.window_keys()
            .into_iter()
            .filter(|key| self.win(*key).is_some_and(|win| !win.hidden()))
            .collect()
    }

    /// How labels name the window `key` beside a pane or tab: "Dropdown" for the dropdown
    /// window, "Window N" (counted among `shown_keys`) while more than one window is on the
    /// screen; `None` otherwise.
    pub(crate) fn window_name(&self, key: WinKey) -> Option<String> {
        if self.win(key)?.dropdown {
            return Some(tr("Dropdown").to_owned());
        }
        let shown = self.shown_keys();
        if shown.len() < 2 {
            return None;
        }
        shown.iter().position(|shown| *shown == key).map(|index| {
            i18n::fill(
                tr("Window {number}"),
                &[("number", &(index + 1).to_string())],
            )
        })
    }

    /// The other windows as the tab menu of `win` names them: number and visible tab.
    pub(crate) fn target_labels(&self, win: &Win) -> Vec<tabmenu::Target> {
        let keys = self.shown_keys();
        keys.iter()
            .enumerate()
            .filter(|(_, key)| **key != win.key)
            .take(usize::from(tabmenu::MAX_TARGETS))
            .filter_map(|(index, key)| {
                let shown = self.win(*key)?.tab();
                Some(tabmenu::Target {
                    number: index + 1,
                    title: crate::urlhost::truncate_middle(
                        &crate::cleantext::one_line(&Self::tab_label(
                            shown,
                            self.settings.extras.tab_name_from_host,
                        )),
                        TARGET_TITLE_CHARS,
                    ),
                })
            })
            .collect()
    }

    /// Moves the tab `id` of the acting window into another window (`to`: `None` for a new one;
    /// `at`: where in its strip, `None`: at the end). Its panes keep running, recordings
    /// included. It leaves its host group and its panes leave their broadcasts (a broadcast
    /// across windows is made on purpose, by choosing its panes). The window it leaves closes
    /// when it has no tab left; the window it goes to becomes the current one.
    pub(crate) fn move_tab_to(
        &mut self,
        id: TabId,
        to: Option<WinKey>,
        at: Option<usize>,
    ) -> Task<Message> {
        let Some(index) = self.tab_index(id) else {
            return Task::none();
        };
        // tmux keeps a session's windows in one Patina window.
        if self.w.tabs[index].tmux.is_some() {
            self.show_toast(tr("Not available in tmux tabs.").to_owned());
            return Task::none();
        }
        let alone = self.w.tabs.len() == 1;
        match to {
            // Its window already is "that tab".
            None if alone => return Task::none(),
            None if self.window_count() >= MAX_WINDOWS => return self.too_many_windows(),
            Some(key) if key == self.w.key || self.win(key).is_none() => return Task::none(),
            _ => {}
        }
        let mut tab = self.detach_tab(index);
        if tab.group.take().is_some() {
            self.add_notice(tr("The tab left its host group.").to_owned());
        }
        crate::modules::broadcast::app::leave_rings(&mut tab, self.metrics);
        tab.input_line = None;
        self.prune_input_lines();
        tab.finished = None;
        tab.bell = false;
        for (_, pane) in tab.panes.iter() {
            pane.cache.clear();
        }
        let mut tasks = Vec::new();
        if alone {
            // Nothing is left in this window: it closes (a recording goes on in the tab).
            tasks.push(self.drop_acting_window());
        }
        let Some(key) = to else {
            tasks.push(self.add_window(tab));
            return Task::batch(tasks);
        };
        self.make_acting(key);
        let pinned = self.pinned_count();
        let at = at.unwrap_or(self.w.tabs.len());
        let at = if tab.pinned {
            at.min(pinned)
        } else {
            at.clamp(pinned, self.w.tabs.len())
        };
        self.w.tabs.insert(at, tab);
        self.select_tab(at);
        self.make_current(key);
        // The window system decides on Wayland; X11 brings the window to the front.
        if let Some(window) = self.w.window {
            tasks.push(iced::window::gain_focus(window));
        }
        Task::batch(tasks)
    }

    /// Whether `position` (window coordinates) is inside the acting window.
    pub(crate) fn inside_window(&self, position: Point) -> bool {
        (0.0..=self.w.window_width).contains(&position.x)
            && (0.0..=self.w.window_height).contains(&position.y)
    }

    /// The pointer is over the acting window after a tab was released outside its own: dropped
    /// on another window, the tab moves there (into its strip where the pointer is, or at its
    /// end); back over its own window, nothing happens.
    pub(crate) fn tear_landed(&mut self, position: Point) -> Task<Message> {
        let Some(tear) = self.pending_tear else {
            return Task::none();
        };
        if tear.from == self.w.key {
            // Its own window still reports positions outside it: not landed yet.
            if self.inside_window(position) {
                self.pending_tear = None;
            }
            return Task::none();
        }
        self.pending_tear = None;
        let pinned = self
            .win(tear.from)
            .and_then(|win| win.tabs.iter().find(|tab| tab.id == tear.tab))
            .is_some_and(|tab| tab.pinned);
        let at = (position.y <= crate::theme::dim::header_height()).then(|| {
            let x = titlebar::strip_x(position.x, self.w.tab_scroll);
            tabdrag::insert_index(x, &self.strip(), self.w.tabs.len(), pinned)
        });
        let target = self.w.key;
        if !self.make_acting(tear.from) {
            return Task::none();
        }
        self.move_tab_to(tear.tab, Some(target), at)
    }

    /// No window showed the pointer after a tab was released outside its window: it opens in a
    /// new one (the only tab of a window stays where it is).
    pub(crate) fn tear_timeout(&mut self) -> Task<Message> {
        let Some(tear) = self.pending_tear.take() else {
            return Task::none();
        };
        if !self.make_acting(tear.from) {
            return Task::none();
        }
        self.move_tab_to(tear.tab, None, None)
    }

    /// Their windows to move a tab into changed: open tab menus close.
    fn close_tab_menus(&mut self) {
        for win in self.windows_mut() {
            win.tab_menu = None;
        }
    }

    /// Gives the keyboard focus back to the field that had it in the acting window: a focus
    /// change in another window took it away (iced focuses in every window).
    pub(crate) fn refocus_window(&self) -> Task<Message> {
        if let Some(dialog) = &self.w.host_dialog {
            return dialog.refocus().map(Message::HostDialog);
        }
        if let Some(card) = &self.w.host_note {
            return card.refocus().map(Message::HostNote);
        }
        if let Some(card) = &self.w.snippet_card {
            return card.focus_first().map(Message::SnippetCard);
        }
        match self.refocus_target() {
            Some(id) => iced::widget::operation::focus(id),
            None => Task::none(),
        }
    }

    /// The field `refocus_window` gives the focus to. Under a question, a dialog or a card the
    /// fields behind it stay without the focus (what is typed must not land there): only the
    /// field of the card itself, if it has one.
    pub(crate) fn refocus_target(&self) -> Option<iced::widget::Id> {
        // Every one but click mode, which has no field.
        if self.any_open(|modal| modal != Modal::ClickMode) {
            return self.search_focus_target();
        }
        self.open_field()
            .or_else(|| self.editor_field())
            .cloned()
            .or_else(|| self.search_focus_target())
    }

    /// Tests (and stress tests): opens a window as the new-window shortcut does and returns its
    /// key. As after every message, the new (current) window is the acting one.
    #[cfg(test)]
    pub(crate) fn open_window_for_test(&mut self) -> WinKey {
        let _ = self.open_window(None);
        let key = self.current;
        self.make_acting(key);
        key
    }

    /// How a window of `size` (logical pixels) opens.
    pub(crate) fn window_settings(size: Size) -> iced::window::Settings {
        iced::window::Settings {
            size,
            min_size: Some(scaled_size(MIN_SIZE)),
            icon: window_icon(),
            // The title bar (titlebar.rs) replaces the window decorations.
            decorations: false,
            // The close request is handled by the app so the layout is saved first.
            exit_on_close_request: false,
            // See-through pane bodies need an alpha channel from the start (see `theme::surface`).
            transparent: crate::theme::surface::window_transparent(),
            blur: crate::theme::surface::window_blur(),
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: "io.github.chrweiss123.Patina".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// The title of the window `id`.
    pub(crate) fn title_of(&self, id: iced::window::Id) -> String {
        let tab = self
            .windows()
            .find(|win| win.window == Some(id))
            .map_or_else(|| self.tab(), Win::tab);
        // Screen sharing pickers and task bars show it too: masked in presentation mode.
        self.present_text(
            Self::tab_title(tab, self.settings.extras.tab_name_from_host)
                .unwrap_or(crate::APP_TITLE)
                .to_owned(),
        )
    }

    /// Every window has the same theme.
    pub(crate) fn theme_of(&self, _id: iced::window::Id) -> Theme {
        self.theme()
    }

    /// The clear colour of every window: none where the pane bodies let the desktop through
    /// (the bars and gaps paint their own background then), else the window colour.
    pub(crate) fn style_of(&self, _theme: &Theme) -> iced::theme::Style {
        let t = crate::theme::tokens();
        iced::theme::Style {
            background_color: if crate::theme::surface::see_through() {
                iced::Color::TRANSPARENT
            } else {
                t.window
            },
            text_color: t.text,
        }
    }

    /// The view of the window `id`; its messages say which window they come from. A window
    /// that is not known (any more) shows nothing.
    pub(crate) fn view_of(&self, id: iced::window::Id) -> Element<'_, Message> {
        let Some(win) = self.windows().find(|win| win.window == Some(id)) else {
            return iced::widget::Space::new().into();
        };
        // The keyboard focus rings of its overlays belong to this window.
        focus::set_window(win.key.0);
        let view = self.render(win).map(move |message| in_window(id, message));
        focus::set_window(self.w.key.0);
        view
    }
}

impl Win {
    /// What the session keeps of the window besides its tabs.
    pub(crate) fn snap(&self) -> session_state::WindowSnap {
        let side = |value: f32| (value > 0.0).then_some(value);
        let size = self
            .normal_size
            .unwrap_or(Size::new(self.window_width, self.window_height));
        session_state::WindowSnap {
            tabs: self.tabs.len(),
            active: self.active,
            width: side(size.width),
            height: side(size.height),
            maximized: self.maximized,
            dropdown: self.dropdown,
        }
    }

    /// The dropdown window while it is hidden: it keeps its tabs, but there is nothing on the
    /// screen to show, focus or move a tab into.
    pub(crate) fn hidden(&self) -> bool {
        self.dropdown && self.window.is_none()
    }

    /// The visible tab.
    pub(crate) fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    /// Tab index and pane in any tab (including hidden ones).
    pub(crate) fn locate(&self, id: PaneId) -> Option<(usize, PaneId)> {
        self.tabs.iter().enumerate().find_map(|(index, tab)| {
            tab.panes
                .iter()
                .find(|(_, pane)| pane.id == id)
                .map(|(handle, _)| (index, handle))
        })
    }

    pub(crate) fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub(crate) fn focused(&self) -> &Pane {
        let tab = self.tab();
        tab.panes.get(tab.focus()).expect("focused pane exists")
    }

    /// The number of pinned tabs (they come first).
    pub(crate) fn pinned_count(&self) -> usize {
        self.tabs.iter().take_while(|tab| tab.pinned).count()
    }

    /// The geometry of the tab strip now.
    pub(crate) fn strip(&self) -> titlebar::StripLayout {
        let meter = titlebar::meter_space(&self.meter_items, self.window_width);
        let hint = titlebar::items_space(&self.plugin_top, self.window_width, meter).1;
        // The pills next to the meter, as the header lays them out (`titlebar::view`).
        let (automatic, tunnels) = &self.header_pills;
        let automatic = titlebar::automatic_space(*automatic, self.window_width, meter + hint);
        let tunnels = titlebar::tunnel_space(
            tunnels.as_ref(),
            self.window_width,
            meter + hint + automatic,
        );
        titlebar::strip_layout(
            self.window_width,
            self.tabs.len(),
            self.pinned_count(),
            meter + hint + automatic + tunnels,
        )
    }

    /// Indices of the tabs a broadcast in tab `index` spans: all tabs of its group,
    /// or the tab alone.
    pub(crate) fn scope_tabs(&self, index: usize) -> Vec<usize> {
        match self.tabs.get(index).and_then(|tab| tab.group.as_ref()) {
            Some(tag) => (0..self.tabs.len())
                .filter(|i| self.tabs[*i].group.as_ref().map(|g| g.id) == Some(tag.id))
                .collect(),
            None if index < self.tabs.len() => vec![index],
            None => Vec::new(),
        }
    }

    /// A pane in any tab, by ID.
    pub(crate) fn pane_by_id(&self, id: PaneId) -> Option<&Pane> {
        let (index, handle) = self.locate(id)?;
        self.tabs[index].panes.get(handle)
    }

    /// The tabs in the order the strip shows them, with where each is drawn (strip
    /// coordinates): their slots, except while a tab is dragged: then the strip shows the
    /// order of the drop and the dragged tab under the pointer.
    pub(crate) fn tab_slots(&self) -> Vec<(usize, f32)> {
        let layout = self.strip();
        let drag = self.tab_drag.filter(|drag| drag.is_active());
        let order = match drag.and_then(|drag| Some((drag, drag.target(&layout)?))) {
            Some((drag, to)) => tabdrag::display_order(self.tabs.len(), drag.from, to),
            None => (0..self.tabs.len()).collect(),
        };
        order
            .into_iter()
            .enumerate()
            .map(|(slot, index)| {
                let left = match drag {
                    Some(drag) if drag.from == index => {
                        drag.left(&layout).unwrap_or(layout.slot_left(slot))
                    }
                    _ => layout.slot_left(slot),
                };
                (index, left)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_env::app;

    /// Tabs and panes of every window, as the session file would hold them.
    fn counts(app: &App) -> (usize, usize) {
        let mut tabs = 0;
        let mut panes = 0;
        for key in app.window_keys() {
            let win = app.win(key).unwrap();
            tabs += win.tabs.len();
            panes += win.tabs.iter().map(|tab| tab.panes.len()).sum::<usize>();
        }
        (tabs, panes)
    }

    #[test]
    fn a_long_walk_over_tabs_splits_and_reopening_keeps_the_session_consistent() {
        use crate::keymap::Action::*;
        let ops = [
            NewTab,
            SplitBelow,
            SplitBeside,
            ClosePane,
            CloseTab,
            ReopenClosed,
            ReopenClosed,
            MoveTabLeft,
            MoveTabRight,
            NextTab,
            PrevTab,
            FocusLeft,
            FocusRight,
            FocusUp,
            FocusDown,
            MaximizePane,
            MovePaneLeft,
            MovePaneRight,
            MovePaneUp,
            MovePaneDown,
            SplitBeside,
            MaximizePane,
            NewTab,
            SplitBelow,
        ];
        for round in 0..4_u64 {
            let (mut app, _first, _second) = two_windows();
            let mut seed = 0x9e37_79b9_7f4a_7c15_u64 ^ (round * 0x1234_5678_9abc);
            let mut log = Vec::new();
            let mut most = (0, 0);
            for step in 0..160 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let op = ops[(seed >> 33) as usize % ops.len()];
                log.push(op);
                // Keep the walk within the app's own limits and away from the end of the last window.
                if matches!(op, CloseTab | ClosePane)
                    && counts(&app).0 <= 2
                    && app.w.tabs.len() <= 1
                {
                    continue;
                }
                let _ = app.run_action(op);
                let (tabs, panes) = counts(&app);
                most = (most.0.max(tabs), most.1.max(panes));
                let context = format!("step {step}: {log:?}");
                assert!(!app.w.tabs.is_empty(), "{context}");
                assert!(app.w.active < app.w.tabs.len(), "{context}");
                let tab = app.w.tab();
                assert!(tab.panes.get(tab.focus()).is_some(), "{context}");
                let snapshot = app.snapshot();
                assert_eq!(snapshot.tabs.len(), tabs, "{context}");
                let saved: usize = snapshot.tabs.iter().map(|t| t.leaf_count()).sum();
                assert_eq!(saved, panes, "{context}");
                // What is written reads back whole.
                let text = serde_json::to_string(&snapshot).unwrap();
                let back: session_state::Snapshot = serde_json::from_str(&text).unwrap();
                let back = session_state::sanitize(back).expect(&context);
                assert_eq!(back.tabs.len(), tabs, "{context}");
                assert_eq!(
                    back.tabs.iter().map(|t| t.leaf_count()).sum::<usize>(),
                    panes,
                    "{context}"
                );
            }
            assert!(most.0 >= 4 && most.1 >= 8, "the walk did little: {most:?}");
        }
    }

    #[test]
    fn a_message_of_another_window_is_dropped() {
        let mut app = app();
        let id = iced::window::Id::unique();
        app.w.window = Some(id);
        let size = Size::new(1500.0, 900.0);
        let _ = app.update(in_window(
            iced::window::Id::unique(),
            Message::WindowResized(size),
        ));
        assert_ne!(app.w.window_width, size.width, "not this window's size");
        let _ = app.update(in_window(id, Message::WindowResized(size)));
        assert_eq!((app.w.window_width, app.w.window_height), (1500.0, 900.0));
        // Messages without a window are the current window's (tests, tasks).
        let _ = app.update(Message::WindowResized(Size::new(1000.0, 700.0)));
        assert_eq!(app.w.window_width, 1000.0);
    }

    #[test]
    fn the_close_request_of_the_window_asks_for_protected_tabs() {
        let mut app = app();
        let id = iced::window::Id::unique();
        app.w.window = Some(id);
        app.w.tabs[0].protected = true;
        let _ = app.update(in_window(
            iced::window::Id::unique(),
            Message::CloseRequested,
        ));
        assert!(app.w.pending_close.is_none(), "another window's request");
        let _ = app.update(in_window(id, Message::CloseRequested));
        assert_eq!(
            app.w
                .pending_close
                .as_ref()
                .map(|pending| pending.why.clone()),
            Some(crate::tabmenu::CloseWhy::Window { protected: 1 })
        );
    }

    /// The `iced` id of the window `key`.
    fn id_of(app: &App, key: WinKey) -> iced::window::Id {
        app.win(key).and_then(|win| win.window).expect("window id")
    }

    fn tab_ids(app: &App, key: WinKey) -> Vec<TabId> {
        app.win(key)
            .map(|win| win.tabs.iter().map(|tab| tab.id).collect())
            .unwrap_or_default()
    }

    fn first_pane(app: &App, key: WinKey) -> PaneId {
        app.win(key)
            .expect("window")
            .tab()
            .panes
            .iter()
            .next()
            .unwrap()
            .1
            .id
    }

    /// The app with a second window (the current one now); returns both keys.
    fn two_windows() -> (App, WinKey, WinKey) {
        let mut app = app();
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        let second = app.open_window_for_test();
        (app, first, second)
    }

    #[test]
    fn closing_a_window_remembers_its_tabs_to_reopen_them_in_order() {
        let (mut app, first, second) = two_windows();
        for _ in 0..2 {
            let _ = app.run_action(crate::keymap::Action::NewTab);
        }
        assert_eq!(app.w.key, second);
        for (index, name) in ["a", "b", "c"].into_iter().enumerate() {
            app.w.tabs[index].name = Some(name.into());
        }
        let _ = app.close_window();
        assert_eq!((app.window_count(), app.w.key), (1, first));
        let titles = |app: &App| -> Vec<String> {
            app.closed
                .infos()
                .into_iter()
                .map(|info| info.title)
                .collect()
        };
        // The first tab is the newest: reopened one by one they come back in their order.
        assert_eq!(titles(&app), ["a", "b", "c"]);
        for _ in 0..3 {
            let _ = app.run_action(crate::keymap::Action::ReopenClosed);
        }
        let names: Vec<Option<&str>> = app.w.tabs.iter().map(|tab| tab.name.as_deref()).collect();
        assert_eq!(names, [None, Some("a"), Some("b"), Some("c")]);
        // A window with twelve tabs: the history keeps ten, the first ten.
        let third = app.open_window_for_test();
        for _ in 0..11 {
            let _ = app.run_action(crate::keymap::Action::NewTab);
        }
        assert_eq!((app.w.key, app.w.tabs.len()), (third, 12));
        for (index, tab) in app.w.tabs.iter_mut().enumerate() {
            tab.name = Some(format!("t{index}"));
        }
        let _ = app.close_window();
        let titles = titles(&app);
        assert_eq!(titles.len(), crate::reopen::MAX_CLOSED);
        assert_eq!((titles[0].as_str(), titles[9].as_str()), ("t0", "t9"));
    }

    #[test]
    fn a_new_window_has_its_own_tabs() {
        let (mut app, first, second) = two_windows();
        assert_eq!(app.window_count(), 2);
        assert_eq!((app.current, app.w.key), (second, second));
        assert_eq!(tab_ids(&app, first).len(), 1);
        assert_eq!(tab_ids(&app, second).len(), 1);
        assert_ne!(tab_ids(&app, first), tab_ids(&app, second));
        // A new tab from the strip of the first window lands there.
        let _ = app.update(in_window(
            id_of(&app, first),
            Message::Title(titlebar::Event::NewTab),
        ));
        assert_eq!(tab_ids(&app, first).len(), 2);
        assert_eq!(tab_ids(&app, second).len(), 1);
        // The shortcut acts in the current window.
        let _ = app.run_action(crate::keymap::Action::NewTab);
        assert_eq!(tab_ids(&app, second).len(), 2);
        // Between messages the current window acts.
        assert_eq!(app.w.key, second);
        // The view of each window is its own.
        let _ = app.view_of(id_of(&app, first));
        let _ = app.view_of(id_of(&app, second));
    }

    #[test]
    fn the_shortcut_opens_a_window_and_their_number_is_bounded() {
        let mut app = app();
        let _ = app.update(press_new_window());
        assert_eq!(app.window_count(), 2);
        assert_eq!(app.current, app.w.key);
        for _ in 0..MAX_WINDOWS + 2 {
            let _ = app.run_action(crate::keymap::Action::NewWindow);
        }
        assert_eq!(app.window_count(), MAX_WINDOWS);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains(&MAX_WINDOWS.to_string())));
    }

    fn press_new_window() -> Message {
        Message::Key(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Character("M".into()),
            modified_key: iced::keyboard::Key::Character("M".into()),
            physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyM),
            location: iced::keyboard::Location::Standard,
            modifiers: iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::SHIFT,
            text: None,
            repeat: false,
        })
    }

    #[test]
    fn events_of_a_pane_reach_it_in_a_window_in_the_background() {
        let (mut app, first, _second) = two_windows();
        let pane = first_pane(&app, first);
        let _ = app.update(Message::Term(
            pane,
            crate::TermEvent::Title("in the background".into()),
        ));
        let win = app.win(first).unwrap();
        assert_eq!(win.pane_by_id(pane).unwrap().title, "in the background");
        assert_eq!(app.title_of(id_of(&app, first)), "in the background");
        assert_ne!(
            app.title(),
            "in the background",
            "the current window's title"
        );
        // Events of panes that are gone are dropped.
        let _ = app.update(Message::Term(9999, crate::TermEvent::ResetTitle));
    }

    #[test]
    fn settings_reach_the_panes_of_every_window() {
        let (mut app, first, _second) = two_windows();
        let pane = first_pane(&app, first);
        let columns = |app: &App| {
            app.win(first)
                .unwrap()
                .pane_by_id(pane)
                .unwrap()
                .session
                .window_size()
                .num_cols
        };
        let before = columns(&app);
        app.zoom(crate::Zoom::In);
        app.zoom(crate::Zoom::In);
        app.zoom(crate::Zoom::In);
        assert!(columns(&app) < before, "bigger font, fewer columns");
        assert!(app.any_pane(pane).is_some());
    }

    #[test]
    fn closing_a_window_keeps_the_others() {
        let (mut app, first, second) = two_windows();
        let kept = tab_ids(&app, first);
        let _ = app.update(in_window(id_of(&app, second), Message::CloseRequested));
        assert_eq!(app.window_count(), 1);
        assert!(app.win(second).is_none());
        assert_eq!((app.current, app.w.key), (first, first));
        assert_eq!(tab_ids(&app, first), kept);
        // A message of the closed window is dropped.
        let _ = app.update(in_window(
            iced::window::Id::unique(),
            Message::Title(titlebar::Event::NewTab),
        ));
        assert_eq!(tab_ids(&app, first), kept);
    }

    #[test]
    fn the_last_tab_of_a_window_closes_only_that_window() {
        let (mut app, first, second) = two_windows();
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(
            tab_ids(&app, second)[0],
        )));
        assert_eq!(app.window_count(), 1);
        assert_eq!(app.w.key, first);
        assert_eq!(tab_ids(&app, first).len(), 1);
    }

    #[test]
    fn protected_tabs_ask_in_their_own_window() {
        let (mut app, first, second) = two_windows();
        app.make_acting(first);
        app.w.tabs[0].protected = true;
        app.make_acting(second);
        let _ = app.update(in_window(id_of(&app, first), Message::CloseRequested));
        assert_eq!(app.window_count(), 2, "asked first");
        assert!(app.win(first).unwrap().pending_close.is_some());
        assert!(app.win(second).unwrap().pending_close.is_none());
        let _ = app.update(in_window(
            id_of(&app, first),
            Message::CloseConfirm(tabmenu::CloseMsg::Confirm),
        ));
        assert_eq!(app.window_count(), 1);
        assert!(app.win(first).is_none());
        // The other window closes at once: it has no protected tab.
        assert_eq!(app.w.key, second);
    }

    #[test]
    fn focus_reports_and_the_current_window_follow_the_focus() {
        let (mut app, first, second) = two_windows();
        let (a, b) = (first_pane(&app, first), first_pane(&app, second));
        let _ = app.update(in_window(id_of(&app, second), Message::WindowFocus(true)));
        assert_eq!(app.focus_reported, Some(b));
        let _ = app.update(in_window(id_of(&app, second), Message::WindowFocus(false)));
        let _ = app.update(in_window(id_of(&app, first), Message::WindowFocus(true)));
        assert_eq!((app.current, app.w.key), (first, first));
        assert_eq!(app.focus_reported, Some(a));
        // Closing it makes the window that was current before it the current one.
        let _ = app.update(in_window(id_of(&app, first), Message::CloseRequested));
        assert_eq!(app.current, second);
    }

    #[test]
    fn the_settings_dialog_is_shown_in_one_window() {
        let (mut app, first, second) = two_windows();
        let _ = app.update(in_window(
            id_of(&app, first),
            Message::Title(titlebar::Event::OpenSettings),
        ));
        assert_eq!(app.settings_window, Some(first));
        assert!(app.settings_dialog.is_some());
        // Keys in the other window are not the dialog's.
        assert!(!app.settings_here());
        app.make_acting(first);
        assert!(app.settings_here());
        app.make_acting(second);
        // Opened in the other window, it moves there.
        app.open_settings();
        assert_eq!(app.settings_window, Some(second));
        // Its window closes: the dialog closes with it.
        let _ = app.update(in_window(id_of(&app, second), Message::CloseRequested));
        assert!(app.settings_dialog.is_none());
        assert_eq!(app.settings_window, None);
    }

    #[test]
    fn the_session_keeps_the_tabs_of_every_window() {
        let (mut app, _first, _second) = two_windows();
        let _ = app.run_action(crate::keymap::Action::NewTab);
        assert_eq!(app.snapshot().tabs.len(), 3);
    }

    #[test]
    fn a_session_with_several_windows_opens_them_again() {
        let dir = crate::test_dir::TempDir::sub("windows-session");
        let file = dir.join("session.json");
        let shell = || Some(crate::test_env::shell());
        let (mut app, _) = App::with_state(shell(), Some(file.clone()), true);
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let _ = app.update(Message::WindowResized(Size::new(1100.0, 640.0)));
        let second = app.open_window_for_test();
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let _ = app.update(Message::WindowResized(Size::new(900.0, 500.0)));
        app.make_acting(second);
        app.w.active = 1;
        app.make_acting(first);
        app.w.active = 0;
        let snapshot = app.snapshot();
        assert_eq!(snapshot.window_counts(), [2, 3]);
        assert_eq!(
            (snapshot.windows[1].width, snapshot.windows[1].height),
            (Some(900.0), Some(500.0))
        );
        app.save_session();
        drop(app);
        let (app, _) = App::with_state(shell(), Some(file.clone()), true);
        assert_eq!(app.window_count(), 2);
        let keys = app.window_keys();
        assert_eq!(app.w.key, keys[0], "the first window is the one at start");
        let other = app.win(keys[1]).unwrap();
        assert_eq!((app.w.tabs.len(), other.tabs.len()), (2, 3));
        assert_eq!((app.w.active, other.active), (0, 1));
        assert_eq!((other.window_width, other.window_height), (900.0, 500.0));
        assert!(other.window.is_some() && !other.focused);
        assert_eq!(app.snapshot().window_counts(), [2, 3]);
        // One window again: the file is that of one window, with its size, which the next
        // start opens with.
        let (mut app, _) = App::with_state(shell(), Some(file.clone()), true);
        let _ = app.update(Message::WindowResized(Size::new(1100.0, 640.0)));
        app.make_acting(app.window_keys()[1]);
        let _ = app.close_window();
        assert_eq!(app.window_count(), 1);
        let saved = session_state::load(&file).unwrap();
        assert_eq!(saved.window_counts(), [2]);
        assert_eq!(saved.tabs.len(), 2);
        drop(app);
        let (app, _) = App::with_state(shell(), Some(file.clone()), true);
        assert_eq!(app.window_count(), 1);
        assert_eq!(app.boot_window, Some((Size::new(1100.0, 640.0), false)));
    }

    #[test]
    fn all_windows_are_saved_as_one_layout_and_open_again() {
        let (mut app, first, second) = two_windows();
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let _ = app.run_palette_command(crate::palette_entries::Command::SaveAllWindowsAsLayout);
        let layout = app.settings.layouts.list.last().cloned().unwrap();
        assert_eq!(layout.name, "Windows");
        assert_eq!(layout.windows, [1, 2]);
        assert!(app
            .windows()
            .flat_map(|win| &win.tabs)
            .all(|tab| tab.layouts.contains(&layout.id)));
        // Opened: the first window's tabs join the current window, the others open new windows.
        app.make_acting(first);
        app.make_current(first);
        let _ = app.open_layout(&layout.name);
        assert_eq!(app.window_count(), 3);
        assert_eq!(app.w.key, first);
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(tab_ids(&app, second).len(), 2);
        let third = app.window_keys()[2];
        assert_eq!(tab_ids(&app, third).len(), 2);
        assert!(app.win(third).unwrap().window.is_some());
        // The session has all three windows.
        assert_eq!(app.snapshot().window_counts(), [2, 2, 2]);
    }

    fn pane_ids(app: &App, key: WinKey, tab: TabId) -> Vec<PaneId> {
        let win = app.win(key).unwrap();
        let tab = win.tabs.iter().find(|t| t.id == tab).unwrap();
        tab.panes.iter().map(|(_, pane)| pane.id).collect()
    }

    fn choose(app: &mut App, key: WinKey, tab: TabId, choice: tabmenu::Choice) {
        let id = id_of(app, key);
        let _ = app.update(in_window(id, Message::Title(titlebar::Event::TabMenu(tab))));
        assert_eq!(
            app.win(key).unwrap().tab_menu.map(|menu| menu.tab),
            Some(tab)
        );
        let _ = app.update(in_window(
            id,
            Message::TabMenu(tabmenu::Message::Choose(tab, choice)),
        ));
    }

    #[test]
    fn a_tab_moves_into_a_new_window_with_its_panes() {
        let mut app = app();
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        app.split_focused(crate::pages::Axis::Vertical);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let _ = app.run_action(crate::keymap::Action::SplitBelow);
        let moved = app.tab().id;
        let panes = pane_ids(&app, first, moved);
        assert_eq!(panes.len(), 2);
        // The only other entry of its window to move to: a new one.
        let _ = app.update(Message::Title(titlebar::Event::TabMenu(moved)));
        let menu = app.w.tab_menu.unwrap();
        assert!(menu.new_window);
        assert_eq!(menu.targets, 0);
        app.w.tab_menu = None;
        choose(&mut app, first, moved, tabmenu::Choice::MoveToNewWindow);
        assert_eq!(app.window_count(), 2);
        let second = app.current;
        assert_ne!(second, first);
        assert_eq!(app.w.key, second);
        assert_eq!(tab_ids(&app, second), vec![moved]);
        assert_eq!(pane_ids(&app, second, moved), panes, "the same panes");
        assert_eq!(tab_ids(&app, first).len(), 1);
        // A window with one tab offers no new window for it, but the other window.
        let only = tab_ids(&app, first)[0];
        let _ = app.update(in_window(
            id_of(&app, first),
            Message::Title(titlebar::Event::TabMenu(only)),
        ));
        let menu = app.win(first).unwrap().tab_menu.unwrap();
        assert!(!menu.new_window);
        assert_eq!(menu.targets, 1);
        let _ = app.move_tab_to(only, None, None);
        assert_eq!(app.window_count(), 2, "its window already is that tab");
    }

    #[test]
    fn a_tab_moves_into_another_window_and_an_empty_window_closes() {
        let (mut app, first, second) = two_windows();
        let kept = tab_ids(&app, second)[0];
        let moved = tab_ids(&app, first)[0];
        let panes = pane_ids(&app, first, moved);
        choose(&mut app, first, moved, tabmenu::Choice::MoveToWindow(0));
        assert_eq!(app.window_count(), 1, "the window it left had no tab left");
        assert!(app.win(first).is_none());
        assert_eq!((app.current, app.w.key), (second, second));
        assert_eq!(tab_ids(&app, second), vec![kept, moved]);
        assert_eq!(app.tab().id, moved, "shown in its new window");
        assert_eq!(pane_ids(&app, second, moved), panes);
        // Its panes still get their events there.
        let _ = app.update(Message::Term(
            panes[0],
            crate::TermEvent::Title("moved".into()),
        ));
        assert_eq!(app.any_pane(panes[0]).unwrap().title, "moved");
    }

    #[test]
    fn a_moved_tab_leaves_its_group_and_its_broadcast() {
        let (mut app, first, second) = two_windows();
        app.make_acting(first);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let moved = app.tab().id;
        app.w.tabs[1].group = Some(crate::group::GroupTag {
            id: 3,
            name: "web".into(),
        });
        app.w.tabs[1].title = Some("web (1/2)".into());
        app.set_broadcast(1, true);
        app.w.tabs[1].pinned = true;
        let _ = app.move_tab_to(moved, Some(second), Some(1));
        let win = app.win(second).unwrap();
        let tab = win.tabs.iter().find(|tab| tab.id == moved).unwrap();
        assert!(tab.group.is_none() && !tab.broadcasting());
        assert_eq!(tab.title.as_deref(), Some("web (1/2)"));
        // A pinned tab goes among the pinned tabs, before the others.
        assert_eq!(win.tabs[0].id, moved);
        assert!(app.notices.iter().any(|notice| notice.contains("group")));
        assert_eq!(tab_ids(&app, first).len(), 1);
    }

    #[test]
    fn a_tab_dragged_out_lands_in_the_window_under_the_pointer() {
        let (mut app, first, second) = two_windows();
        app.make_acting(first);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let moved = app.tab().id;
        app.make_acting(second);
        let source = id_of(&app, first);
        // Pressed, pulled down out of the window, released there.
        let _ = app.update(in_window(
            source,
            Message::Title(titlebar::Event::SelectTab(moved)),
        ));
        let _ = app.update(in_window(
            source,
            Message::TabDragMove(Point::new(300.0, 20.0)),
        ));
        let below = Point::new(300.0, 5000.0);
        let _ = app.update(in_window(source, Message::TabDragMove(below)));
        assert!(app.win(first).unwrap().tab_drag.unwrap().is_outside());
        let _ = app.update(in_window(source, Message::TabDragEnd));
        assert_eq!(
            app.pending_tear,
            Some(Tear {
                tab: moved,
                from: first
            })
        );
        // Its own window still reports a position outside: nothing yet.
        let _ = app.update(in_window(source, Message::TearLanded(below)));
        assert!(app.pending_tear.is_some());
        // The pointer shows up over the strip of the other window, left of its tab.
        let _ = app.update(in_window(
            id_of(&app, second),
            Message::TearLanded(Point::new(0.0, 10.0)),
        ));
        assert!(app.pending_tear.is_none());
        assert_eq!(tab_ids(&app, second)[0], moved);
        assert_eq!(tab_ids(&app, first).len(), 1);
        assert_eq!(app.current, second);
    }

    #[test]
    fn a_tab_dragged_out_onto_nothing_opens_in_a_new_window() {
        let mut app = app();
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let moved = app.tab().id;
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(moved)));
        let _ = app.update(Message::TabDragMove(Point::new(300.0, 20.0)));
        // The window system reports no position outside, only that the pointer left.
        let _ = app.update(Message::PointerLeft);
        let _ = app.update(Message::TabDragEnd);
        assert!(app.pending_tear.is_some());
        let _ = app.update(Message::TearTimeout);
        assert!(app.pending_tear.is_none());
        assert_eq!(app.window_count(), 2);
        assert_eq!(tab_ids(&app, app.current), vec![moved]);
        assert_eq!(tab_ids(&app, first).len(), 1);
        // Back over its own window instead: nothing moves.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(
            tab_ids(&app, app.current)[0],
        )));
        let _ = app.update(Message::TabDragMove(Point::new(300.0, 20.0)));
        let _ = app.update(Message::TabDragMove(Point::new(300.0, -400.0)));
        let _ = app.update(Message::TabDragEnd);
        let _ = app.update(Message::TearLanded(Point::new(30.0, 30.0)));
        assert!(app.pending_tear.is_none());
        let _ = app.update(Message::TearTimeout);
        assert_eq!(app.window_count(), 2);
    }

    #[test]
    fn the_window_shows_the_title_of_its_tab() {
        let mut app = app();
        let id = iced::window::Id::unique();
        app.w.window = Some(id);
        app.w.tabs[0].name = None;
        let focus = app.w.tabs[0].focus();
        app.w.tabs[0].panes.get_mut(focus).unwrap().name = Some("build".into());
        assert_eq!(app.title_of(id), "build");
        let _ = app.view_of(id);
        let _ = app.view_of(iced::window::Id::unique());
    }

    #[test]
    fn see_through_windows_are_created_with_an_alpha_channel() {
        let theme = Theme::Dark;
        let mut app = app();
        // Opaque (the default): the window colour clears the window, no alpha channel.
        crate::theme::surface::start(100, true);
        let opaque = App::window_settings(Size::new(800.0, 600.0));
        assert!(!opaque.transparent && !opaque.blur);
        assert_eq!(
            app.style_of(&theme).background_color,
            crate::theme::tokens().window
        );
        // See-through: created with alpha (and blur when asked), cleared to nothing; the
        // view (gap canvas, opaque bars) builds for a split tab too.
        crate::theme::surface::start(80, true);
        let clear = App::window_settings(Size::new(800.0, 600.0));
        assert!(clear.transparent && clear.blur);
        assert_eq!(
            app.style_of(&theme).background_color,
            iced::Color::TRANSPARENT
        );
        let id = iced::window::Id::unique();
        app.w.window = Some(id);
        let _ = app.view_of(id);
        let _ = app.run_action(crate::keymap::Action::SplitBeside);
        let _ = app.view_of(id);
        // The setting back at 100 % in such a window: opaque again at once.
        crate::theme::surface::set_opacity(100);
        assert_eq!(
            app.style_of(&theme).background_color,
            crate::theme::tokens().window
        );
        crate::theme::surface::start(100, false);
    }

    // Stage-5 review findings.

    #[test]
    fn a_paste_goes_to_the_window_that_asked_for_it() {
        let (mut app, first, second) = two_windows();
        app.make_current(first);
        app.make_acting(first);
        let _ = app.run_action(crate::keymap::Action::SplitBeside);
        app.set_broadcast(0, true);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let moved = app.w.tabs[1].id;
        let _ = app.move_tab_to(moved, Some(second), None);
        app.make_acting(app.current);
        assert_eq!(app.current, second, "the window the tab went to is current");
        for win in app.windows_mut() {
            win.focused = win.key == first;
        }
        // The clipboard answer of the shortcut pressed in window 1 carries window 1.
        let answer = for_window(first, Message::Paste(Some("a\nb\n".into())));
        assert!(matches!(answer, Message::For(key, _) if key == first));
        let _ = app.update(answer);
        assert!(app.win(first).unwrap().pending_paste.is_some());
        assert!(app.win(second).unwrap().pending_paste.is_none());
        // Answers for a window that is gone are dropped; those of the whole app stay as they are.
        assert!(app
            .route(Message::For(WinKey(999), Box::new(Message::Paste(None))))
            .is_none());
        assert!(matches!(
            app.route(Message::For(first, Box::new(Message::Paste(None)))),
            Some((key, Message::Paste(None))) if key == first
        ));
        assert!(matches!(
            for_window(first, Message::Housekeeping),
            Message::Housekeeping
        ));
    }

    #[test]
    fn focusing_a_window_leaves_the_fields_under_a_dialog_alone() {
        let (mut app, first, _second) = two_windows();
        app.make_current(first);
        app.make_acting(first);
        let _ = app.run_action(crate::keymap::Action::Search);
        let search = app.focused().search.as_ref().unwrap().id.clone();
        assert_eq!(app.refocus_target(), Some(search.clone()));
        app.open_settings();
        assert_eq!(
            app.refocus_target(),
            None,
            "not the search field behind the settings"
        );
        let _ = app.close_settings();
        assert_eq!(app.refocus_target(), Some(search.clone()));
        let _ = app.run_action(crate::keymap::Action::SearchAllPanes);
        let card = app.w.all_search.as_ref().unwrap().input_id.clone();
        assert_eq!(app.refocus_target(), Some(card), "the card's own field");
        app.w.all_search = None;
        assert_eq!(app.refocus_target(), Some(search));
    }

    #[test]
    fn output_in_a_background_window_leaves_the_blink_phase_alone() {
        use crate::terminal_settings::{Blink, BLINK_INTERVAL};
        let (mut app, first, second) = two_windows();
        app.make_current(first);
        app.make_acting(first);
        for win in app.windows_mut() {
            win.focused = win.key == first;
        }
        let now = std::time::Instant::now();
        app.fx.blink = Blink::new(now.checked_sub(BLINK_INTERVAL).unwrap_or(now));
        app.fx.blink.tick(now);
        assert!(!app.fx.blink.is_on());
        let background = first_pane(&app, second);
        let _ = app.update(Message::Term(background, crate::TermEvent::Wakeup));
        assert!(!app.fx.blink.is_on(), "another window's output");
        let own = first_pane(&app, first);
        let _ = app.update(Message::Term(own, crate::TermEvent::Wakeup));
        assert!(
            app.fx.blink.is_on(),
            "output in the focused window restarts it"
        );
    }

    #[test]
    fn only_the_current_window_moves_the_text_focus() {
        let (mut app, first, second) = two_windows();
        app.make_acting(first);
        assert!(!app.takes_text_focus());
        app.make_acting(second);
        assert!(app.takes_text_focus());
    }

    #[test]
    fn the_first_window_opens_as_saved_and_keeps_its_size_while_maximised() {
        use crate::session_state::{Snapshot, WindowSnap};
        let part = |width: f32, maximized, dropdown| WindowSnap {
            tabs: 1,
            active: 0,
            width: Some(width),
            height: Some(500.0),
            maximized,
            dropdown,
        };
        let mut snapshot = Snapshot::new(0, Vec::new());
        snapshot.windows = vec![part(700.0, false, true), part(900.0, true, false)];
        assert_eq!(
            boot_window(&snapshot),
            Some((Size::new(900.0, 500.0), true)),
            "the dropdown window is not the first window"
        );
        snapshot.windows.clear();
        assert_eq!(boot_window(&snapshot), None);

        let mut app = app();
        let resized = |app: &mut App, width: f32, maximized| {
            let _ = app.update(Message::WindowResized(Size::new(width, 600.0)));
            let _ = app.update(Message::Maximized(maximized));
        };
        resized(&mut app, 1000.0, false);
        resized(&mut app, 3000.0, true);
        assert_eq!(app.w.window_width, 3000.0);
        assert_eq!(
            app.w.snap().width,
            Some(1000.0),
            "the size before maximising"
        );
        assert_eq!(app.new_window_size(), Size::new(1000.0, 600.0));
        resized(&mut app, 1000.0, false);
        resized(&mut app, 1100.0, false);
        assert_eq!(app.w.snap().width, Some(1100.0));
    }
}
