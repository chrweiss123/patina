// SPDX-License-Identifier: GPL-3.0-or-later
//! The performance meter in the application: switched on and off with the settings, its
//! collector subscription (paused while no window is visible, slower without focus), the
//! header element and the detail card of each window.
//!
//! "Visible": a window is on the screen and not minimised. iced reports no minimising, so a
//! window counts as minimised after its own minimise button until it gets the focus again;
//! while no window has the focus, the window system is asked as well (X11 answers, Wayland
//! does not: there a window minimised by the desktop keeps the slower unfocused cadence).

use std::sync::Arc;

use iced::{Element, Subscription, Task};

use crate::meter::{self, Meter, Plan};
use crate::windows::in_window;
use crate::{titlebar, App, Message, Win};

impl App {
    /// Starts or stops the meter after the settings changed; every window shows the new items.
    pub(crate) fn sync_meter(&mut self) {
        let settings = &self.settings.meter;
        let items = if settings.enabled {
            meter::items(settings)
        } else {
            Vec::new()
        };
        if !settings.enabled {
            // Nothing is kept: switched on again, it starts afresh.
            self.meter = None;
        } else if self.meter.is_none() {
            self.meter = Some(Meter::new());
        }
        let enabled = settings.enabled;
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            win.meter_items.clone_from(&items);
            win.meter_card &= enabled;
        }
    }

    /// How often the meter samples now; `None` while it is off or no window is visible.
    pub(crate) fn meter_cadence(&self) -> Option<std::time::Duration> {
        self.meter.as_ref()?;
        let visible = self
            .windows()
            .any(|win| win.window.is_some() && !win.minimised);
        let focused = self.windows().any(|win| win.focused);
        meter::cadence(self.settings.meter.interval_ms, focused, visible)
    }

    /// The collector thread, while the meter samples.
    pub(crate) fn meter_subscription(&self) -> Subscription<Message> {
        match (&self.meter, self.meter_cadence()) {
            (Some(meter), Some(interval)) => {
                let card = self.windows().any(|win| win.meter_card);
                meter
                    .subscription(Plan::new(&self.settings.meter, card), interval)
                    .map(Message::Meter)
            }
            _ => Subscription::none(),
        }
    }

    /// New values arrived. Without focus anywhere, the window system is asked whether the
    /// windows are minimised (then the meter pauses).
    pub(crate) fn meter_snapshot(&mut self, snapshot: Arc<meter::Snapshot>) -> Task<Message> {
        let Some(meter) = &mut self.meter else {
            return Task::none();
        };
        meter.receive(snapshot);
        if self.windows().any(|win| win.focused) {
            return Task::none();
        }
        Task::batch(self.windows().filter_map(|win| win.window).map(|id| {
            iced::window::is_minimized(id)
                .map(move |answer| in_window(id, Message::Minimised(answer)))
        }))
    }

    /// The meter as the header bar of `win` shows it.
    pub(crate) fn bar_meter<'a>(&'a self, win: &'a Win) -> Option<titlebar::BarMeter<'a>> {
        let meter = self.meter.as_ref()?;
        Some(titlebar::BarMeter {
            readings: &meter.snapshot.readings,
            items: &win.meter_items,
            settings: &self.settings.meter,
            open: win.meter_card,
        })
    }

    /// The detail card of `win`, while it is open.
    pub(crate) fn meter_card<'a>(&'a self, win: &'a Win) -> Option<Element<'a, Message>> {
        let meter = self.meter.as_ref().filter(|_| win.meter_card)?;
        Some(meter::card::overlay(
            &meter.snapshot,
            &win.meter_items,
            &self.settings.meter,
            1.0,
            Message::MeterCardClose,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use alacritty_terminal::tty::Shell;
    use iced::keyboard::{self, key::Named, Key, Modifiers};

    use crate::test_dir::TempDir;
    use crate::{config, meter, App, Message};

    fn temp_dir(name: &str) -> TempDir {
        TempDir::sub(name)
    }

    /// An app whose settings live in a fresh temporary config file.
    fn app_with_config(dir: &std::path::Path) -> App {
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let path = dir.join("patina").join("config.toml");
        let report = config::load_from(&path);
        App::build(Some(shell), Some(path), report, None, true).0
    }

    fn press_escape(app: &mut App) {
        let key = Key::Named(Named::Escape);
        let _ = app.update(Message::Key(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
    }

    fn enable(app: &mut App, enabled: bool) {
        let mut settings = app.settings.clone();
        settings.meter.enabled = enabled;
        let _ = app.update(Message::settings_changed(settings));
    }

    #[test]
    fn the_meter_follows_the_setting() {
        let dir = temp_dir("meter-setting");
        let mut app = app_with_config(&dir);
        assert!(app.meter.is_none(), "off by default");
        assert!(app.w.meter_items.is_empty());
        enable(&mut app, true);
        assert!(app.meter.is_some());
        assert_eq!(app.w.meter_items.len(), meter::DEFAULT_ITEMS.len());
        // Tests open no real window: nothing is visible, so nothing is sampled.
        assert_eq!(app.meter_cadence(), None);
        app.w.window = Some(iced::window::Id::unique());
        assert_eq!(app.meter_cadence(), Some(Duration::from_secs(2)));
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenMeter));
        assert!(app.w.meter_card);
        enable(&mut app, false);
        assert!(app.meter.is_none() && !app.w.meter_card);
        assert!(app.w.meter_items.is_empty());
        assert_eq!(app.meter_cadence(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn minimised_and_unfocused_windows_slow_down_or_pause_the_meter() {
        let dir = temp_dir("meter-cadence");
        let mut app = app_with_config(&dir);
        enable(&mut app, true);
        app.w.window = Some(iced::window::Id::unique());
        let _ = app.update(Message::WindowFocus(false));
        assert_eq!(app.meter_cadence(), Some(meter::UNFOCUSED));
        let _ = app.update(Message::WindowFocus(true));
        let _ = app.update(Message::Title(crate::titlebar::Event::Minimize));
        assert!(app.w.minimised);
        assert_eq!(app.meter_cadence(), None, "paused");
        let _ = app.update(Message::WindowFocus(true));
        assert!(!app.w.minimised);
        assert_eq!(app.meter_cadence(), Some(Duration::from_secs(2)));
        // The window system says it is minimised (X11) while it has no focus.
        let _ = app.update(Message::WindowFocus(false));
        let _ = app.update(Message::Minimised(Some(true)));
        assert_eq!(app.meter_cadence(), None);
        let _ = app.update(Message::Minimised(None));
        assert_eq!(app.meter_cadence(), None, "no answer changes nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_card_opens_and_closes() {
        let dir = temp_dir("meter-card");
        let mut app = app_with_config(&dir);
        // Off: the event does nothing.
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenMeter));
        assert!(!app.w.meter_card);
        enable(&mut app, true);
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenMeter));
        assert!(app.w.meter_card);
        assert!(app.meter_card(&app.w).is_some());
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenMeter));
        assert!(!app.w.meter_card, "the meter closes it again");
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenMeter));
        let _ = app.update(Message::MeterCardClose);
        assert!(!app.w.meter_card);
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenMeter));
        press_escape(&mut app);
        assert!(!app.w.meter_card, "Escape closes it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn equal_values_change_nothing_and_the_tab_strip_makes_room() {
        let dir = temp_dir("meter-values");
        let mut app = app_with_config(&dir);
        let before = app.w.strip().viewport;
        enable(&mut app, true);
        let mut snapshot = meter::Snapshot::default();
        snapshot
            .readings
            .items
            .push(meter::Shown::new(meter::Item::Cpu, "5%"));
        let snapshot = std::sync::Arc::new(snapshot);
        let _ = app.update(Message::Meter(snapshot.clone()));
        assert_eq!(app.meter.as_ref().unwrap().snapshot, snapshot);
        assert!(!app
            .meter
            .as_mut()
            .unwrap()
            .receive(std::sync::Arc::new((*snapshot).clone())));
        // Many tabs: the strip ends left of the meter.
        assert!(app.w.strip().viewport <= before);
        let space = crate::titlebar::meter_space(&app.w.meter_items, app.w.window_width);
        assert!(space > 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
