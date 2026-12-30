// SPDX-License-Identifier: GPL-3.0-or-later
//! Effects of the terminal and font settings: they apply at once, without a restart.
//!
//! * Font family: remeasured, all panes of all tabs are resized (see `App::apply_font_size`).
//! * Cursor shape: the *default* shape of every session. A shape a program requests
//!   itself (DECSCUSR, `CSI n SP q`) wins while it is active; `CSI 0 SP q` returns to
//!   the default, i.e. the setting.
//! * Cursor blink: a phase kept in the app; the focused pane is the only one redrawn.
//! * Scrollback: the history limit of all sessions, shrinking drops old lines at once.
//! * Copy on select: selecting also fills the clipboard, not only the primary selection.
//! * Ligatures: all panes are drawn anew.
//! * Kitty keyboard protocol: switched for every session; off empties their keyboard modes.

use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::CursorShape;
use iced::{Subscription, Task};

use crate::config::{CursorShapeSetting, Settings};
use crate::i18n::tr;
use crate::session::TermOptions;
use crate::view::{measure_cell, measure_family, CellMetrics};
use crate::{App, Message};

/// Time the cursor stays on or off while blinking.
pub const BLINK_INTERVAL: Duration = Duration::from_millis(530);

/// The blink phase. Pure logic: the caller passes the current time.
#[derive(Clone, Copy, Debug)]
pub struct Blink {
    on: bool,
    /// When `on` last changed or the phase was restarted.
    changed: Instant,
}

impl Blink {
    pub fn new(now: Instant) -> Self {
        Self {
            on: true,
            changed: now,
        }
    }

    /// Whether the cursor is drawn.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Restarts the phase with a visible cursor (input or output). `true` if the
    /// cursor was hidden before, i.e. a redraw is needed.
    pub fn reset(&mut self, now: Instant) -> bool {
        let redraw = !self.on;
        self.on = true;
        self.changed = now;
        redraw
    }

    /// Handles a tick of the free-running timer: switches if at least half an
    /// interval has passed since the last change. A tick right after a restart is
    /// skipped, so a restarted phase never shows a shortened "on" time. `true` if
    /// the cursor changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.changed) < BLINK_INTERVAL / 2 {
            return false;
        }
        self.on = !self.on;
        self.changed = now;
        true
    }
}

/// Ticks for `Message::BlinkTick`. Only subscribed to while blinking is wanted.
pub fn blink_ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(BLINK_INTERVAL, || Message::BlinkTick)
}

/// State of the applied terminal settings.
pub struct Effects {
    pub blink: Blink,
    /// Options currently applied to all sessions (and used for new ones).
    pub options: TermOptions,
    /// Family the settings asked for last time (a missing font is reported once).
    requested_family: Option<String>,
    /// Family in use; `None` is the bundled font.
    family: Option<String>,
    /// Ligatures are drawn (the panes are drawn anew when this changes).
    ligatures: bool,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            blink: Blink::new(Instant::now()),
            options: TermOptions::default(),
            requested_family: None,
            family: None,
            ligatures: false,
        }
    }
}

impl Effects {
    /// Cell metrics at `size` in the font in use.
    pub fn measure(&self, size: f32) -> CellMetrics {
        measure_family(self.family.as_deref(), size).unwrap_or_else(|| measure_cell(size))
    }

    #[cfg(test)]
    pub fn family(&self) -> Option<&str> {
        self.family.as_deref()
    }
}

/// The terminal core's options for the settings.
pub fn term_options(settings: &Settings) -> TermOptions {
    TermOptions {
        scrollback_lines: settings.terminal.scrollback_lines as usize,
        default_cursor_shape: match settings.terminal.cursor_shape {
            CursorShapeSetting::Block => CursorShape::Block,
            CursorShapeSetting::Beam => CursorShape::Beam,
            CursorShapeSetting::Underline => CursorShape::Underline,
        },
        images: crate::graphics::PolicySetting {
            local: settings.terminal.images,
            // Only together with images at all.
            ssh: settings.terminal.images && settings.terminal.images_ssh,
        },
        word_separators: settings.extras.separators(),
        kitty_keyboard: settings.terminal.kitty_keyboard,
    }
}

/// Puts selected text into the primary selection and, with "copy on select", into the clipboard too.
pub fn publish_selection(text: String, copy_on_select: bool) -> Task<Message> {
    let primary = iced::clipboard::write_primary(text.clone());
    if copy_on_select {
        Task::batch([primary, iced::clipboard::write(text)])
    } else {
        primary
    }
}

impl App {
    /// Makes the terminal-related settings take effect: font family, cursor shape,
    /// scrollback and blinking. Part of `App::apply_settings`.
    pub(crate) fn apply_terminal_settings(&mut self) {
        let options = term_options(&self.settings);
        if options != self.fx.options {
            self.fx.options = options.clone();
            for tab in self.windows().flat_map(|win| &win.tabs) {
                for (_, pane) in tab.panes.iter() {
                    pane.session.set_options(options.clone());
                    pane.bookmarks
                        .borrow_mut()
                        .set_scrollback(options.scrollback_lines);
                    pane.cache.clear();
                }
            }
        }

        let ligatures = self.settings.appearance.ligatures;
        if ligatures != self.fx.ligatures {
            self.fx.ligatures = ligatures;
            for tab in self.windows().flat_map(|win| &win.tabs) {
                for (_, pane) in tab.panes.iter() {
                    pane.cache.clear();
                }
            }
        }

        let requested = self.settings.appearance.font_family.clone();
        if requested != self.fx.requested_family {
            let size = self.settings.appearance.font_size;
            if measure_family(requested.as_deref(), size).is_some() {
                self.fx.family = requested.clone();
            } else {
                self.fx.family = None;
                let notice = tr("Font \"{font}\" is not available; the default font is used.")
                    .replace("{font}", requested.as_deref().unwrap_or_default());
                self.add_notice(notice);
            }
            self.fx.requested_family = requested;
            self.apply_font_size(size);
        }

        // Switching blinking on or off starts with a visible cursor.
        self.restart_blink();
    }

    /// Restarts the blink phase (key input, output of the focused pane).
    pub(crate) fn restart_blink(&mut self) {
        if self.fx.blink.reset(Instant::now()) {
            if let Some(pane) = self.tab().panes.get(self.tab().focus()) {
                pane.cache.clear();
            }
        }
    }

    /// The blink timer fired: toggles the cursor of the focused pane, if blinking is wanted.
    pub(crate) fn blink_tick(&mut self) {
        if !self.blink_wanted() {
            return;
        }
        if self.fx.blink.tick(Instant::now()) {
            if let Some(pane) = self.tab().panes.get(self.tab().focus()) {
                pane.cache.clear();
            }
        }
    }

    /// The window gained or lost the keyboard focus; the cursor stays steady without it. The
    /// focused pane's program is told at the end of the message (`sync_focus_reports`).
    pub(crate) fn set_window_focus(&mut self, focused: bool) {
        self.w.focused = focused;
        if !focused {
            self.release_keys_down();
        }
        self.restart_blink();
    }

    fn blink_wanted(&self) -> bool {
        self.settings.terminal.cursor_blink && self.w.focused
    }

    /// The timer exists only while the cursor blinks; otherwise nothing runs.
    pub(crate) fn blink_subscription(&self) -> Subscription<Message> {
        if self.blink_wanted() {
            Subscription::run(blink_ticks)
        } else {
            Subscription::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn blink_toggles_with_the_timer() {
        let base = Instant::now();
        let mut blink = Blink::new(base);
        assert!(blink.is_on());
        let mut now = base;
        let mut seen = Vec::new();
        for _ in 0..4 {
            now += BLINK_INTERVAL;
            assert!(blink.tick(now));
            seen.push(blink.is_on());
        }
        assert_eq!(seen, [false, true, false, true]);
    }

    #[test]
    fn reset_shows_the_cursor_and_restarts_the_phase() {
        let base = Instant::now();
        let mut blink = Blink::new(base);
        assert!(blink.tick(at(base, 530)));
        assert!(!blink.is_on());
        // Input: visible again, a redraw is needed.
        assert!(blink.reset(at(base, 600)));
        assert!(blink.is_on());
        // A reset while visible needs no redraw.
        assert!(!blink.reset(at(base, 610)));
        // The next timer tick comes soon after the restart: skipped, still visible.
        assert!(!blink.tick(at(base, 700)));
        assert!(blink.is_on());
        // One that comes later than half an interval switches.
        assert!(blink.tick(at(base, 610 + 300)));
        assert!(!blink.is_on());
    }

    #[test]
    fn steady_typing_keeps_the_cursor_visible() {
        let base = Instant::now();
        let mut blink = Blink::new(base);
        for step in 0..20 {
            let now = at(base, step * 100);
            blink.reset(now);
            blink.tick(at(base, step * 100 + 50));
            assert!(blink.is_on());
        }
    }

    #[test]
    fn options_follow_the_settings() {
        let mut settings = Settings::default();
        assert_eq!(term_options(&settings), TermOptions::default());
        settings.terminal.cursor_shape = CursorShapeSetting::Beam;
        settings.terminal.scrollback_lines = 123;
        let options = term_options(&settings);
        assert_eq!(options.default_cursor_shape, CursorShape::Beam);
        assert_eq!(options.scrollback_lines, 123);
        settings.terminal.cursor_shape = CursorShapeSetting::Underline;
        assert_eq!(
            term_options(&settings).default_cursor_shape,
            CursorShape::Underline
        );
    }

    #[test]
    fn selection_goes_to_the_clipboard_only_on_request() {
        assert_eq!(publish_selection("x".into(), false).units(), 1);
        assert_eq!(publish_selection("x".into(), true).units(), 2);
    }

    // ---- App level -------------------------------------------------------------------

    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point, Side};
    use alacritty_terminal::selection::SelectionType;
    use iced::keyboard::{key::Named, Key, Modifiers};
    use iced::Size;

    use crate::menu;
    use crate::view::{Selecting, ViewEvent};
    use crate::{config, Message};

    /// An app with default settings, no config file and no remembered session.
    fn app() -> App {
        let shell = crate::test_env::shell();
        App::build(
            Some(shell),
            None,
            config::LoadReport::default(),
            None,
            false,
        )
        .0
    }

    fn change(app: &mut App, edit: impl FnOnce(&mut Settings)) {
        let mut settings = app.settings.clone();
        edit(&mut settings);
        let _ = app.update(Message::settings_changed(settings));
    }

    fn key(named: Named) -> Message {
        crate::test_env::key_press(Key::Named(named), Modifiers::empty(), None)
    }

    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn all_panes(app: &App) -> Vec<&crate::Pane> {
        app.w
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .collect()
    }

    #[test]
    fn cursor_shape_applies_to_all_sessions_and_new_ones() {
        let mut app = app();
        let _ = app.update(Message::Title(crate::titlebar::Event::NewTab));
        assert_eq!(app.w.tabs.len(), 2);
        change(&mut app, |s| {
            s.terminal.cursor_shape = CursorShapeSetting::Underline
        });
        for pane in all_panes(&app) {
            assert_eq!(
                pane.session.term.lock().cursor_style().shape,
                CursorShape::Underline
            );
        }
        // A new session starts with the setting as well.
        let _ = app.update(Message::Title(crate::titlebar::Event::NewTab));
        assert_eq!(
            app.focused().session.term.lock().cursor_style().shape,
            CursorShape::Underline
        );
        change(&mut app, |s| {
            s.terminal.cursor_shape = CursorShapeSetting::Block
        });
        assert_eq!(
            app.focused().session.term.lock().cursor_style().shape,
            CursorShape::Block
        );
    }

    #[test]
    fn scrollback_setting_limits_all_sessions_live() {
        let mut app = app();
        let _ = app.update(Message::Title(crate::titlebar::Event::NewTab));
        for pane in all_panes(&app) {
            pane.session
                .write(b"seq 1 400; echo done-$((6*7))\n".as_slice());
        }
        assert!(wait_until(|| all_panes(&app)
            .iter()
            .all(|p| p.session.visible_text().contains("done-42"))));
        assert!(all_panes(&app)
            .iter()
            .all(|p| p.session.term.lock().history_size() > 100));

        change(&mut app, |s| s.terminal.scrollback_lines = 25);
        assert!(all_panes(&app)
            .iter()
            .all(|p| p.session.term.lock().history_size() == 25));

        // Sessions started later use the setting from the beginning.
        let _ = app.update(Message::Title(crate::titlebar::Event::NewTab));
        app.focused()
            .session
            .write(b"seq 1 400; echo done-$((6*7))\n".as_slice());
        assert!(wait_until(|| app
            .focused()
            .session
            .visible_text()
            .contains("done-42")));
        assert_eq!(app.focused().session.term.lock().history_size(), 25);
    }

    #[test]
    fn scrollback_is_applied_at_startup() {
        let dir = crate::test_dir::TempDir::missing("startup");
        let path = dir.join("patina").join("config.toml");
        let mut settings = Settings::default();
        settings.terminal.scrollback_lines = 12;
        settings.terminal.cursor_shape = CursorShapeSetting::Beam;
        config::save_to(&path, &settings).unwrap();
        let report = config::load_from(&path);
        let shell = crate::test_env::shell();
        let app = App::build(Some(shell), Some(path), report, None, false).0;
        let term = app.focused().session.term.lock();
        assert_eq!(term.cursor_style().shape, CursorShape::Beam);
        drop(term);
        app.focused()
            .session
            .write(b"seq 1 100; echo done-$((6*7))\n".as_slice());
        assert!(wait_until(|| app
            .focused()
            .session
            .visible_text()
            .contains("done-42")));
        assert_eq!(app.focused().session.term.lock().history_size(), 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Selects everything in the focused pane and finishes the "mouse selection".
    fn finish_selection(app: &mut App) -> usize {
        app.focused()
            .session
            .write(b"echo sel-$((6*7))\n".as_slice());
        assert!(wait_until(|| app
            .focused()
            .session
            .visible_text()
            .contains("sel-42")));
        app.focused().session.select_all();
        let id = app.focused().id;
        app.update(Message::View(id, ViewEvent::Select(Selecting::End)))
            .units()
    }

    #[test]
    fn copy_on_select_adds_the_clipboard() {
        let mut app = app();
        assert_eq!(finish_selection(&mut app), 1, "primary selection only");
        change(&mut app, |s| s.terminal.copy_on_select = true);
        assert_eq!(
            finish_selection(&mut app),
            2,
            "primary selection and clipboard"
        );
        // The PuTTY mode includes it.
        change(&mut app, |s| {
            s.terminal.copy_on_select = false;
            s.extras.putty_mode = true;
        });
        assert_eq!(finish_selection(&mut app), 2, "PuTTY mode copies at once");
    }

    #[test]
    fn multi_click_and_select_all_follow_copy_on_select() {
        let mut app = app();
        app.focused()
            .session
            .write(b"echo word-$((6*7))\n".as_slice());
        assert!(wait_until(|| app
            .focused()
            .session
            .visible_text()
            .contains("word-42")));
        let id = app.focused().id;
        let select_all = |app: &mut App| {
            app.update(Message::Menu(menu::Message::Choose(
                crate::keymap::Action::SelectAll,
            )))
            .units()
        };
        let double_click = |app: &mut App| {
            let point = Point::new(Line(1), Column(1));
            let kind = SelectionType::Semantic;
            let _ = app.update(Message::View(
                id,
                ViewEvent::Select(Selecting::Start {
                    kind,
                    point,
                    side: Side::Left,
                }),
            ));
            app.update(Message::View(id, ViewEvent::Select(Selecting::End)))
                .units()
        };
        assert_eq!(select_all(&mut app), 1);
        assert_eq!(double_click(&mut app), 1);
        change(&mut app, |s| s.terminal.copy_on_select = true);
        assert_eq!(select_all(&mut app), 2);
        assert_eq!(double_click(&mut app), 2);
    }

    #[test]
    fn blink_runs_only_when_wanted_and_restarts_on_input() {
        // A tick switches once half an interval has passed since the last change.
        const PAST_HALF: Duration =
            Duration::from_millis(BLINK_INTERVAL.as_millis() as u64 / 2 + 20);
        let mut app = app();
        assert_eq!(
            app.blink_subscription().units(),
            0,
            "no timer while blinking is off"
        );
        // Off: ticks change nothing.
        std::thread::sleep(PAST_HALF);
        let _ = app.update(Message::BlinkTick);
        assert!(app.fx.blink.is_on());

        change(&mut app, |s| s.terminal.cursor_blink = true);
        assert_eq!(app.blink_subscription().units(), 1);
        std::thread::sleep(PAST_HALF);
        let _ = app.update(Message::BlinkTick);
        assert!(!app.fx.blink.is_on());
        // A key press shows the cursor again.
        let _ = app.update(key(Named::ArrowLeft));
        assert!(app.fx.blink.is_on());

        // Output of the focused pane restarts the phase as well.
        std::thread::sleep(PAST_HALF);
        let _ = app.update(Message::BlinkTick);
        assert!(!app.fx.blink.is_on());
        let id = app.focused().id;
        let _ = app.update(Message::Term(id, crate::TermEvent::Wakeup));
        assert!(app.fx.blink.is_on());

        // Without the window focus the cursor stays steady and the timer is gone.
        std::thread::sleep(PAST_HALF);
        let _ = app.update(Message::BlinkTick);
        assert!(!app.fx.blink.is_on());
        let _ = app.update(Message::WindowFocus(false));
        assert!(app.fx.blink.is_on());
        assert_eq!(app.blink_subscription().units(), 0);
        let _ = app.update(Message::WindowFocus(true));
        assert_eq!(app.blink_subscription().units(), 1);

        // Switching blinking off leaves a visible cursor.
        std::thread::sleep(PAST_HALF);
        let _ = app.update(Message::BlinkTick);
        assert!(!app.fx.blink.is_on());
        change(&mut app, |s| s.terminal.cursor_blink = false);
        assert!(app.fx.blink.is_on());
        assert_eq!(app.blink_subscription().units(), 0);
    }

    #[test]
    fn unknown_font_falls_back_with_a_notice() {
        let mut app = app();
        let before = app.metrics;
        change(&mut app, |s| {
            s.appearance.font_family = Some("No Such Family 4711".into())
        });
        assert_eq!(app.fx.family(), None);
        assert_eq!(app.metrics.width, before.width);
        assert_eq!(app.notices.len(), 1);
        assert!(
            app.notices[0].contains("No Such Family 4711"),
            "{:?}",
            app.notices
        );
        // The same request again does not pile up notices.
        change(&mut app, |s| s.terminal.cursor_blink = true);
        assert_eq!(app.notices.len(), 1);
        // A usable family is taken over, `None` returns to the bundled font.
        change(&mut app, |s| {
            s.appearance.font_family = Some("DejaVu Sans Mono".into())
        });
        assert_eq!(app.fx.family(), Some("DejaVu Sans Mono"));
        change(&mut app, |s| s.appearance.font_family = None);
        assert_eq!(app.fx.family(), None);
    }

    #[test]
    fn changing_the_font_resizes_the_panes_of_all_tabs() {
        // Needs a second installed family that is not as wide as the bundled one.
        let candidates: Vec<String> = {
            let mut fonts = iced::advanced::graphics::text::font_system()
                .write()
                .unwrap();
            let mut names: Vec<String> = fonts
                .raw()
                .db()
                .faces()
                .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
                .collect();
            names.sort();
            names.dedup();
            names
        };
        let default_width = measure_cell(14.0).width;
        let Some(other) = candidates.iter().find(|name| {
            measure_family(Some(name), 14.0).is_some_and(|m| (m.width - default_width).abs() > 0.5)
        }) else {
            eprintln!("skipped: no installed font with a different width");
            return;
        };

        let mut app = app();
        let first = app.focused().id;
        let _ = app.update(Message::View(
            first,
            ViewEvent::Resized(Size::new(800.0, 400.0)),
        ));
        let _ = app.update(Message::Title(crate::titlebar::Event::NewTab));
        let second = app.focused().id;
        let _ = app.update(Message::View(
            second,
            ViewEvent::Resized(Size::new(800.0, 400.0)),
        ));
        let _ = app.update(Message::Title(crate::titlebar::Event::SelectTab(1)));
        let before = app.metrics;

        change(&mut app, |s| s.appearance.font_family = Some(other.clone()));
        assert_eq!(app.fx.family(), Some(other.as_str()));
        assert_ne!(app.metrics.width, before.width);
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        let expected = crate::grid_size(Size::new(800.0, 400.0), app.metrics);
        for pane in all_panes(&app) {
            let size = pane.session.window_size();
            assert_eq!(
                (usize::from(size.num_cols), usize::from(size.num_lines)),
                (expected.columns, expected.lines)
            );
            assert_eq!(f32::from(size.cell_width), app.metrics.width.trunc());
        }
        // Zooming keeps the family.
        let zoomed = app.metrics.font_size + 1.0;
        change(&mut app, |s| s.appearance.font_size = zoomed);
        assert_eq!(app.fx.family(), Some(other.as_str()));
        assert_eq!(app.metrics.font_size, zoomed);
    }
}
