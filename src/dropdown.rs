// SPDX-License-Identifier: GPL-3.0-or-later
//! The dropdown window ("quake mode"): `patina --toggle` shows it at the top of the screen and
//! hides it again.
//!
//! Wayland cannot hide a window, place it or keep it on top; so the dropdown window is hidden
//! by closing it on the screen while its tabs stay in the app (`Win::hidden`), and shown again
//! by opening a new window for them. The same on X11, where the window also opens at the top of
//! the chosen screen and stays on top. Its close button hides it too; its last tab closed ends
//! it.

use iced::{Point, Size, Task};

use crate::config::{Dropdown, DropdownScreen};
use crate::instance::{Command, Request};
use crate::windows::WinKey;
use crate::{scaled_size, App, Message, Tab};

/// The smallest dropdown window (design pixels).
const MIN_SIZE: Size = Size::new(320.0, 160.0);
/// The screen assumed before any window could say how large its screen is.
const FALLBACK_SCREEN: Size = Size::new(1280.0, 800.0);
/// How long after the dropdown window lost the focus another Patina window may take it, before
/// "hide when another app is focused" hides it.
const BLUR_GRACE: std::time::Duration = std::time::Duration::from_millis(150);

use crate::startup::on_wayland;

/// The size of the dropdown window on a screen of `screen` (logical pixels).
pub(crate) fn size_on(screen: Size, settings: &Dropdown) -> Size {
    let min = scaled_size(MIN_SIZE);
    let part = |side: f32, percent: u32| (side * percent as f32 / 100.0).round();
    Size::new(
        part(screen.width, settings.width).max(min.width),
        part(screen.height, settings.height).max(min.height),
    )
}

/// Where a window of `window` size goes on a screen of `screen` size: centred at its top (a
/// plain function, as `Position::SpecificWith` wants it).
pub(crate) fn top_center(window: Size, screen: Size) -> Point {
    Point::new(((screen.width - window.width) / 2.0).max(0.0).round(), 0.0)
}

/// A screen as the X server lists it (pixels of the screen, not logical ones).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Screen {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// The screen `choice` names among `screens` (`Follow` names none: the window system's choice).
pub(crate) fn pick(screens: &[Screen], choice: DropdownScreen) -> Option<Screen> {
    match choice {
        DropdownScreen::Follow => None,
        DropdownScreen::Primary => screens
            .iter()
            .find(|screen| screen.primary)
            .or(screens.first())
            .copied(),
        DropdownScreen::Number(number) => screens.get(usize::from(number).checked_sub(1)?).copied(),
    }
}

/// The size and the position (logical pixels) of the dropdown window on `screen`, with the
/// window system's scale factor `scale`.
pub(crate) fn place_on(screen: Screen, scale: f32, settings: &Dropdown) -> (Size, Point) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let logical = Size::new(screen.width as f32 / scale, screen.height as f32 / scale);
    let size = size_on(logical, settings);
    let offset = top_center(size, logical);
    let origin = Point::new(screen.x as f32 / scale, screen.y as f32 / scale);
    (size, Point::new(origin.x + offset.x, origin.y + offset.y))
}

/// The screens the X server knows (none without X11 or RandR).
fn x11_screens() -> Vec<Screen> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt;
    let Ok((connection, number)) = x11rb::connect(None) else {
        return Vec::new();
    };
    let Some(root) = connection.setup().roots.get(number).map(|root| root.root) else {
        return Vec::new();
    };
    let reply = connection
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok());
    reply
        .map(|reply| {
            reply
                .monitors
                .iter()
                .map(|monitor| Screen {
                    x: i32::from(monitor.x),
                    y: i32::from(monitor.y),
                    width: u32::from(monitor.width),
                    height: u32::from(monitor.height),
                    primary: monitor.primary,
                })
                .collect()
        })
        .unwrap_or_default()
}

impl App {
    /// A later start of Patina asks for something (see `instance.rs`).
    pub(crate) fn instance_request(&mut self, request: Request) -> Task<Message> {
        // The folder it ran in; the socket's thread made sure it is one.
        let cwd = request.cwd;
        log::info!("single instance: request {:?}", request.command);
        match request.command {
            Command::OpenWindow => self.open_window_with(cwd, request.token),
            Command::ToggleDropdown => self.toggle_dropdown(cwd, request.token),
        }
    }

    /// The dropdown window, if there is one.
    fn dropdown_key(&self) -> Option<WinKey> {
        self.windows().find(|win| win.dropdown).map(|win| win.key)
    }

    /// Shows the dropdown window (creates it the first time) or hides it when it has the focus;
    /// shown without the focus, it gets the focus.
    pub(crate) fn toggle_dropdown(
        &mut self,
        cwd: Option<std::path::PathBuf>,
        token: Option<String>,
    ) -> Task<Message> {
        let Some(key) = self.dropdown_key() else {
            return self.create_dropdown(cwd, token);
        };
        let Some(win) = self.win(key) else {
            return Task::none();
        };
        match (win.window, win.focused) {
            (None, _) => self.show_dropdown(key, token),
            (Some(_), true) => {
                self.make_acting(key);
                self.hide_dropdown()
            }
            (Some(id), false) => {
                self.make_current(key);
                if !on_wayland() {
                    return iced::window::gain_focus(id);
                }
                match token {
                    Some(token) => crate::startup::activate_with(id, token),
                    // Without a token only a new window gets the focus there.
                    None => {
                        self.make_acting(key);
                        let hide = self.hide_dropdown();
                        Task::batch([hide, self.show_dropdown(key, None)])
                    }
                }
            }
        }
    }

    /// The first `patina --toggle`: a dropdown window with one fresh tab in `cwd`.
    fn create_dropdown(
        &mut self,
        cwd: Option<std::path::PathBuf>,
        token: Option<String>,
    ) -> Task<Message> {
        if self.window_count() >= crate::windows::MAX_WINDOWS {
            return self.too_many_windows();
        }
        let cwd = cwd.or_else(crate::envpath::home);
        let Some(tab) = self.fresh_tab(cwd) else {
            return Task::none();
        };
        let key = self.add_hidden_dropdown(vec![tab], 0);
        self.show_dropdown(key, token)
    }

    /// Adds the dropdown window with `tabs` (`active` shown), hidden.
    pub(crate) fn add_hidden_dropdown(&mut self, tabs: Vec<Tab>, active: usize) -> WinKey {
        let size = self.dropdown_placement().0;
        let mut win = self.new_win(tabs, active, size);
        win.dropdown = true;
        let key = win.key;
        self.parked.push(win);
        key
    }

    /// Shows the hidden dropdown window `key`: a new window on the screen for its tabs.
    pub(crate) fn show_dropdown(&mut self, key: WinKey, token: Option<String>) -> Task<Message> {
        let (size, position) = self.dropdown_placement();
        let settings = self.dropdown_window_settings(size, position);
        let (id, open) = iced::window::open(settings);
        if !self.make_acting(key) {
            return Task::none();
        }
        self.w.window = Some(id);
        (self.w.window_width, self.w.window_height) = (size.width, size.height);
        self.w.maximized = false;
        // Drawn anew: the old drawings may belong to a renderer that is gone.
        for tab in &self.w.tabs {
            for (_, pane) in tab.panes.iter() {
                pane.cache.clear();
            }
        }
        self.focus_new_window(key);
        log::info!("dropdown window shown");
        Self::after_open(open, false, token)
    }

    /// Hides the acting window (the dropdown window): what is open in it closes (questions as
    /// if cancelled), its tabs stay. Another window becomes the current one.
    pub(crate) fn hide_dropdown(&mut self) -> Task<Message> {
        let Some(id) = self.w.window.take() else {
            return Task::none();
        };
        // Its questions end as if cancelled: a tab whose shell ended and that stays gets a new
        // shell, a plugin's held text counts as declined.
        let mut restarts = Vec::new();
        if let Some(pending) = self.w.pending_close.take() {
            restarts = pending
                .ended
                .iter()
                .map(|tab| self.restart_shell(*tab))
                .collect();
        }
        if let Some(pending) = self.w.pending_run.take() {
            self.plugin_answered(&pending, false);
        }
        let win = &mut self.w;
        win.focused = false;
        win.menu = None;
        win.menu_highlight = None;
        win.profile_menu = None;
        win.broadcast_menu = None;
        win.broadcast_pick = None;
        win.broadcast_card = None;
        win.tab_menu = None;
        win.tab_drag = None;
        win.pane_drag = None;
        win.hovered_tab = None;
        win.pending_paste = None;
        win.pending_group = None;
        win.link_confirm = None;
        win.snippet_scope_confirm = None;
        win.snippet_card = None;
        win.host_dialog = None;
        win.picker = None;
        win.palette = None;
        win.all_search = None;
        win.whats_new = None;
        win.failures = None;
        win.tunnel_list = None;
        win.table = None;
        win.bar_focus = None;
        self.finish_tab_rename(true);
        if self
            .pending_tear
            .is_some_and(|tear| tear.from == self.w.key)
        {
            self.pending_tear = None;
        }
        let settings = if self.settings_window == Some(self.w.key) {
            self.close_settings()
        } else {
            Task::none()
        };
        // The most recent window on the screen is the current one now.
        let next = self
            .parked
            .iter()
            .filter(|win| !win.hidden())
            .max_by_key(|win| win.serial)
            .map(|win| win.key);
        if let Some(next) = next {
            self.make_current(next);
        }
        log::info!("dropdown window hidden");
        restarts.extend([settings, iced::window::close(id)]);
        Task::batch(restarts)
    }

    /// The size and position of the dropdown window as it opens now.
    fn dropdown_placement(&self) -> (Size, iced::window::Position) {
        let settings = &self.settings.dropdown;
        if on_wayland() {
            let screen = self.last_monitor.unwrap_or(FALLBACK_SCREEN);
            return (size_on(screen, settings), iced::window::Position::Default);
        }
        if settings.screen != DropdownScreen::Follow {
            if let Some(screen) = pick(&x11_screens(), settings.screen) {
                let (size, at) = place_on(screen, self.last_scale, settings);
                return (size, iced::window::Position::Specific(at));
            }
        }
        let screen = self.last_monitor.unwrap_or(FALLBACK_SCREEN);
        (
            size_on(screen, settings),
            iced::window::Position::SpecificWith(top_center),
        )
    }

    fn dropdown_window_settings(
        &self,
        size: Size,
        position: iced::window::Position,
    ) -> iced::window::Settings {
        iced::window::Settings {
            position,
            min_size: Some(scaled_size(MIN_SIZE)),
            level: if self.settings.dropdown.always_on_top {
                iced::window::Level::AlwaysOnTop
            } else {
                iced::window::Level::Normal
            },
            ..Self::window_settings(size)
        }
    }

    /// The window system said how large the screen of the acting window is (and the dropdown
    /// window takes its share of it, if it is the acting one and its screen was not known).
    pub(crate) fn monitor_known(&mut self, screen: Option<Size>) -> Task<Message> {
        let Some(screen) = screen.filter(|size| size.width > 0.0 && size.height > 0.0) else {
            return Task::none();
        };
        let unknown = self.last_monitor.is_none();
        self.last_monitor = Some(screen);
        let follows = self.settings.dropdown.screen == DropdownScreen::Follow || on_wayland();
        match self.w.window {
            Some(id) if self.w.dropdown && unknown && follows => {
                let size = size_on(screen, &self.settings.dropdown);
                Task::batch([
                    iced::window::resize(id, size),
                    if on_wayland() {
                        Task::none()
                    } else {
                        iced::window::move_to(id, top_center(size, screen))
                    },
                ])
            }
            _ => Task::none(),
        }
    }

    /// The dropdown window lost the focus: with "hide when another app is focused", it hides
    /// soon unless another Patina window took the focus.
    pub(crate) fn dropdown_blurred(&mut self) -> Task<Message> {
        if !self.w.dropdown || !self.settings.dropdown.hide_on_unfocus {
            return Task::none();
        }
        Task::perform(
            crate::updater::blocking(|| std::thread::sleep(BLUR_GRACE)),
            |_| Message::DropdownBlur,
        )
    }

    /// Time to hide the dropdown window after it lost the focus (see `dropdown_blurred`).
    pub(crate) fn dropdown_blur(&mut self) -> Task<Message> {
        if !self.settings.dropdown.hide_on_unfocus
            || !self.serving
            || self.windows().any(|win| win.focused)
        {
            return Task::none();
        }
        let Some(key) = self.dropdown_key() else {
            return Task::none();
        };
        if !self.make_acting(key) {
            return Task::none();
        }
        self.hide_dropdown()
    }

    /// `patina --toggle` started this Patina: the dropdown window shows once the first window
    /// is up.
    pub(crate) fn toggle_at_start() -> Task<Message> {
        Task::done(Message::Instance(Request::new(Command::ToggleDropdown)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::in_window;

    fn app() -> App {
        let mut app = crate::test_env::app();
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    fn toggle(app: &mut App) {
        let _ = app.update(Message::Instance(Request::new(Command::ToggleDropdown)));
    }

    fn dropdown(app: &App) -> &crate::Win {
        app.windows()
            .find(|win| win.dropdown)
            .expect("a dropdown window")
    }

    #[test]
    fn the_size_follows_the_screen_and_the_settings() {
        crate::theme::dim::set_ui_scale(100);
        let settings = Dropdown::default();
        let screen = Size::new(1920.0, 1080.0);
        assert_eq!(size_on(screen, &settings), Size::new(1920.0, 432.0));
        let narrow = Dropdown {
            width: 50,
            height: 10,
            ..Dropdown::default()
        };
        // Never smaller than the smallest dropdown window.
        assert_eq!(size_on(screen, &narrow), Size::new(960.0, 160.0));
        assert_eq!(
            top_center(Size::new(960.0, 400.0), screen),
            Point::new(480.0, 0.0)
        );
        assert_eq!(top_center(Size::new(3000.0, 400.0), screen), Point::ORIGIN);
    }

    #[test]
    fn a_screen_is_chosen_by_number_or_as_the_primary_one() {
        let left = Screen {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: false,
        };
        let right = Screen {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            primary: true,
        };
        let screens = [left, right];
        assert_eq!(pick(&screens, DropdownScreen::Follow), None);
        assert_eq!(pick(&screens, DropdownScreen::Primary), Some(right));
        assert_eq!(pick(&[left], DropdownScreen::Primary), Some(left));
        assert_eq!(pick(&screens, DropdownScreen::Number(1)), Some(left));
        assert_eq!(pick(&screens, DropdownScreen::Number(3)), None);
        assert_eq!(pick(&[], DropdownScreen::Primary), None);
        crate::theme::dim::set_ui_scale(100);
        let half = Dropdown {
            width: 50,
            ..Dropdown::default()
        };
        let (size, at) = place_on(right, 2.0, &half);
        assert_eq!(size, Size::new(640.0, 288.0));
        assert_eq!(at, Point::new(960.0 + 320.0, 0.0));
        assert_eq!(place_on(left, f32::NAN, &half).1, Point::new(480.0, 0.0));
    }

    #[test]
    fn toggling_creates_hides_and_shows_the_dropdown_window() {
        let mut app = app();
        let first = app.w.key;
        toggle(&mut app);
        assert_eq!(app.window_count(), 2);
        let key = dropdown(&app).key;
        assert_eq!(app.current, key);
        assert!(dropdown(&app).window.is_some() && dropdown(&app).focused);
        let pane = dropdown(&app).tab().panes.iter().next().unwrap().1.id;
        // Shown with the focus: hidden; its shell keeps running.
        toggle(&mut app);
        assert!(dropdown(&app).hidden());
        assert_eq!(app.current, first, "the other window is the current one");
        assert!(app.any_pane(pane).is_some());
        assert!(dropdown(&app)
            .tab()
            .panes
            .iter()
            .next()
            .unwrap()
            .1
            .status
            .is_running());
        // The hidden window is no place to move a tab into.
        assert!(app.move_targets().is_empty());
        // Events of its panes still arrive.
        let _ = app.update(Message::Term(pane, crate::TermEvent::Title("bg".into())));
        assert_eq!(app.any_pane(pane).unwrap().title, "bg");
        // Shown again, with a new window on the screen.
        toggle(&mut app);
        let win = dropdown(&app);
        assert!(win.window.is_some() && win.focused);
        assert_eq!(app.current, key);
        assert_eq!(app.window_count(), 2);
    }

    #[test]
    fn hiding_closes_the_broadcast_menu_and_cards() {
        use crate::modules::broadcast::menu::Choice;
        let mut app = app();
        toggle(&mut app);
        let key = dropdown(&app).key;
        assert!(app.make_acting(key));
        app.set_broadcast(app.w.active, true);
        let open = |app: &mut App, what: usize| {
            assert!(app.make_acting(key));
            let _ = match what {
                0 => app.open_broadcast_menu(),
                1 => app.open_broadcast_pick(None),
                _ => app.broadcast_choice(Choice::Save),
            };
        };
        for what in 0..3 {
            open(&mut app, what);
            let win = dropdown(&app);
            assert!(
                win.broadcast_menu.is_some()
                    || win.broadcast_pick.is_some()
                    || win.broadcast_card.is_some(),
                "{what} opened"
            );
            toggle(&mut app);
            assert!(dropdown(&app).hidden());
            toggle(&mut app);
            let win = dropdown(&app);
            assert!(
                win.broadcast_menu.is_none()
                    && win.broadcast_pick.is_none()
                    && win.broadcast_card.is_none(),
                "{what} closed"
            );
        }
    }

    #[test]
    fn its_close_button_hides_it_and_its_last_tab_ends_it() {
        let mut app = app();
        toggle(&mut app);
        let key = dropdown(&app).key;
        let id = dropdown(&app).window.unwrap();
        let _ = app.update(in_window(id, Message::CloseRequested));
        assert!(dropdown(&app).hidden(), "hidden, not closed");
        toggle(&mut app);
        let id = dropdown(&app).window.unwrap();
        let tab = dropdown(&app).tab().id;
        let _ = app.update(in_window(
            id,
            Message::Title(crate::titlebar::Event::CloseTab(tab)),
        ));
        assert!(app.win(key).is_none(), "its last tab closed it");
        assert_eq!(app.window_count(), 1);
    }

    #[test]
    fn the_last_normal_window_closed_leaves_the_hidden_dropdown_window() {
        let mut app = app();
        let first = app.w.key;
        toggle(&mut app);
        toggle(&mut app);
        let id = app.win(first).unwrap().window.unwrap();
        let _ = app.update(in_window(id, Message::CloseRequested));
        assert!(app.win(first).is_none());
        assert_eq!(app.window_count(), 1);
        assert!(
            app.w.hidden(),
            "Patina keeps running for the dropdown window"
        );
        // A later `patina` opens a normal window again.
        let _ = app.update(Message::Instance(Request::new(Command::OpenWindow)));
        assert_eq!(app.window_count(), 2);
        assert!(!app.w.dropdown && app.w.window.is_some());
        assert_eq!(app.current, app.w.key);
    }

    #[test]
    fn a_shown_dropdown_window_without_the_focus_gets_it() {
        let mut app = app();
        let first = app.w.key;
        toggle(&mut app);
        let id = dropdown(&app).window.unwrap();
        let _ = app.update(in_window(id, Message::WindowFocus(false)));
        let first_id = app.win(first).unwrap().window.unwrap();
        let _ = app.update(in_window(first_id, Message::WindowFocus(true)));
        assert_eq!(app.current, first);
        toggle(&mut app);
        assert_eq!(app.current, dropdown(&app).key);
        assert!(dropdown(&app).window.is_some(), "not hidden");
    }

    #[test]
    fn hide_on_unfocus_hides_only_when_no_patina_window_is_focused() {
        let mut app = app();
        app.settings.dropdown.hide_on_unfocus = true;
        toggle(&mut app);
        let id = dropdown(&app).window.unwrap();
        let _ = app.update(in_window(id, Message::WindowFocus(false)));
        for win in app.windows_mut() {
            win.focused = false;
        }
        let _ = app.update(Message::DropdownBlur);
        assert!(dropdown(&app).hidden());
        // Another Patina window has the focus: it stays.
        toggle(&mut app);
        let first = app.window_keys()[0];
        for win in app.windows_mut() {
            win.focused = win.key == first;
        }
        let _ = app.update(Message::DropdownBlur);
        assert!(!dropdown(&app).hidden());
    }

    #[test]
    fn the_session_keeps_the_dropdown_window_and_opens_it_hidden() {
        let dir = crate::test_dir::TempDir::sub("dropdown-session");
        let file = dir.join("session.json");
        let shell = || Some(crate::test_env::shell());
        let (mut app, _) = App::with_state(shell(), Some(file.clone()), true);
        app.w.window = Some(iced::window::Id::unique());
        toggle(&mut app);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let snapshot = app.snapshot();
        assert_eq!(snapshot.window_counts(), [1, 2]);
        assert!(snapshot.windows[1].dropdown);
        // Never part of "Save all windows as layout".
        let _ = app.run_palette_command(crate::palette_entries::Command::SaveAllWindowsAsLayout);
        let layout = app.settings.layouts.list.last().unwrap();
        assert_eq!((layout.tabs.len(), layout.windows.len()), (1, 0));
        app.save_session();
        drop(app);
        let (app, _) = App::with_state(shell(), Some(file.clone()), true);
        assert_eq!(app.window_count(), 2);
        let win = dropdown(&app);
        assert!(win.hidden(), "restored hidden");
        assert_eq!(win.tabs.len(), 2);
        assert_eq!(app.current, app.w.key);
        assert!(!app.w.dropdown);
        assert_eq!(app.snapshot().window_counts(), [1, 2]);
    }

    #[test]
    fn a_dropdown_only_session_at_the_pane_limit_still_opens_a_window() {
        let dir = crate::test_dir::TempDir::sub("dropdown-alone-limit");
        let file = dir.join("session.json");
        let shell = || Some(crate::test_env::shell());
        let (mut app, _) = App::with_state(shell(), Some(file.clone()), true);
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        toggle(&mut app);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        toggle(&mut app);
        let id = app.win(first).unwrap().window.unwrap();
        let _ = app.update(in_window(id, Message::CloseRequested));
        app.save_session();
        drop(app);
        // The restore fills the limit with the hidden dropdown's tabs: the visible window
        // still gets its pane (before, the start ended with exit(1), every time).
        crate::recovery_app::PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let (app, _) = App::with_state(shell(), Some(file), true);
        crate::recovery_app::PANE_LIMIT.with(|limit| limit.set(None));
        assert_eq!(app.w.tabs.len(), 1);
        assert!(!app.w.dropdown);
        let win = dropdown(&app);
        assert!(win.hidden());
        assert_eq!(win.tabs.len(), 2);
    }

    #[test]
    fn a_session_of_the_dropdown_alone_gives_every_tab_its_own_id() {
        let dir = crate::test_dir::TempDir::sub("dropdown-alone");
        let file = dir.join("session.json");
        let shell = || Some(crate::test_env::shell());
        let (mut app, _) = App::with_state(shell(), Some(file.clone()), true);
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        toggle(&mut app);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        toggle(&mut app);
        // Patina runs on for the hidden dropdown alone and saves that.
        let id = app.win(first).unwrap().window.unwrap();
        let _ = app.update(in_window(id, Message::CloseRequested));
        assert_eq!(app.window_count(), 1);
        app.save_session();
        drop(app);
        let (mut app, _) = App::with_state(shell(), Some(file), true);
        app.w.window = Some(iced::window::Id::unique());
        let distinct = |app: &App| {
            let ids: Vec<_> = app
                .windows()
                .flat_map(|win| win.tabs.iter().map(|tab| tab.id))
                .collect();
            let mut unique = ids.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), ids.len(), "tab ids {ids:?}");
        };
        assert_eq!(dropdown(&app).tabs.len(), 2);
        distinct(&app);
        let boot = app.w.key;
        let boot_tab = app.w.tab().id;
        let _ = app.run_action(crate::keymap::Action::NewTab);
        distinct(&app);
        // A dropdown tab moved into the boot window and closed there: only it goes.
        toggle(&mut app);
        let moved = dropdown(&app).tabs[0].id;
        let _ = app.move_tab_to(moved, Some(boot), None);
        assert_eq!(app.w.key, boot);
        let id = app.w.window.unwrap();
        let _ = app.update(in_window(
            id,
            Message::Title(crate::titlebar::Event::CloseTab(moved)),
        ));
        let tabs: Vec<_> = app
            .win(boot)
            .unwrap()
            .tabs
            .iter()
            .map(|tab| tab.id)
            .collect();
        assert!(tabs.contains(&boot_tab), "the boot tab survives: {tabs:?}");
        assert!(!tabs.contains(&moved), "{tabs:?}");
    }

    #[test]
    fn hiding_cancels_the_question_of_an_ended_protected_tab_and_restarts_its_shell() {
        let mut app = app();
        toggle(&mut app);
        let key = dropdown(&app).key;
        assert_eq!(app.w.key, key);
        app.w.tabs[0].protected = true;
        let old = app.w.tab().panes.iter().next().unwrap().1.id;
        let _ = app.update(Message::Term(old, crate::TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(old, crate::TermEvent::Exit(None)));
        let tab = dropdown(&app).tab().id;
        let asked = dropdown(&app).pending_close.as_ref().expect("asked");
        assert_eq!(asked.ended, [tab]);
        toggle(&mut app);
        assert!(dropdown(&app).hidden());
        assert!(dropdown(&app).pending_close.is_none());
        toggle(&mut app);
        let win = dropdown(&app);
        assert_eq!(win.tabs.len(), 1, "the protected tab stays");
        let pane = win.tab().panes.iter().next().unwrap().1;
        assert_ne!(pane.id, old, "a new shell runs in it");
        assert!(pane.status.is_running());
        assert!(app.any_pane(old).is_none());
    }

    /// A Patina without the instance socket (single instance off, `--new-instance`, no
    /// runtime folder), with its first window on the screen.
    fn unreachable(state_file: Option<std::path::PathBuf>) -> App {
        let shell = crate::test_env::shell();
        let mut app = App::unreachable_with_state(Some(shell), state_file).0;
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    #[test]
    fn without_the_socket_the_dropdown_window_never_hides() {
        let mut app = unreachable(None);
        app.settings.dropdown.hide_on_unfocus = true;
        // `patina --toggle --new-instance`: the dropdown window shows at the start.
        toggle(&mut app);
        let key = dropdown(&app).key;
        let _ = app.update(Message::Title(crate::titlebar::Event::Minimize));
        assert!(!dropdown(&app).hidden(), "minimised, not hidden");
        for win in app.windows_mut() {
            win.focused = false;
        }
        let _ = app.update(Message::DropdownBlur);
        assert!(!dropdown(&app).hidden(), "another app got the focus");
        // Its close button closes it like a normal window.
        let id = dropdown(&app).window.unwrap();
        let _ = app.update(in_window(id, Message::CloseRequested));
        assert!(app.win(key).is_none(), "closed, not hidden");
        assert_eq!(app.window_count(), 1);
    }

    #[test]
    fn without_the_socket_hidden_windows_alone_do_not_keep_patina_running() {
        let mut app = unreachable(None);
        let first = app.w.key;
        toggle(&mut app);
        // Hidden somehow (a request that came in before the socket went away).
        toggle(&mut app);
        assert!(dropdown(&app).hidden());
        let id = app.win(first).unwrap().window.unwrap();
        let _ = app.update(in_window(id, Message::CloseRequested));
        // Patina quits instead of dropping its last window on the screen: nothing could show
        // the dropdown window again, and its shells would run on unseen.
        assert!(app.win(first).is_some(), "quit, the window was not dropped");
        assert_eq!(app.window_count(), 2);
    }

    #[test]
    fn without_the_socket_a_saved_dropdown_window_opens_as_a_normal_one() {
        let dir = crate::test_dir::TempDir::sub("dropdown-unreachable");
        let file = dir.join("session.json");
        let shell = || Some(crate::test_env::shell());
        let (mut app, _) = App::with_state(shell(), Some(file.clone()), true);
        app.w.window = Some(iced::window::Id::unique());
        toggle(&mut app);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        app.save_session();
        drop(app);
        let app = unreachable(Some(file));
        assert_eq!(app.window_count(), 2);
        assert!(app.windows().all(|win| !win.dropdown && !win.hidden()));
        assert_eq!(app.snapshot().window_counts(), [1, 2]);
    }

    #[test]
    fn a_new_window_opens_in_the_folder_of_the_request() {
        let mut app = app();
        let dir = crate::test_dir::TempDir::sub("instance-cwd");
        let request = Request {
            command: Command::OpenWindow,
            cwd: Some(dir.to_path_buf()),
            token: None,
        };
        let _ = app.update(Message::Instance(request));
        assert_eq!(app.window_count(), 2);
        assert!(app.w.window.is_some());
        // A folder that is gone: the new window opens anyway.
        let gone = Request {
            command: Command::OpenWindow,
            cwd: Some(std::path::PathBuf::from("/nonexistent/patina/folder")),
            token: None,
        };
        let _ = app.update(Message::Instance(gone));
        assert_eq!(app.window_count(), 3);
    }
}
