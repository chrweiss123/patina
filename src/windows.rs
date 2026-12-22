// SPDX-License-Identifier: GPL-3.0-or-later
//! The windows of the app: how they open, which window a message is for, and what each one shows.

use iced::{Element, Size, Theme};

use crate::{scaled_size, window_icon, App, Message, MIN_SIZE};

/// `message` as a message of the window `id`.
pub(crate) fn in_window(id: iced::window::Id, message: Message) -> Message {
    Message::In(id, Box::new(message))
}

impl App {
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
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: "io.github.chrweiss123.Patina".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// The title of the window `id`.
    pub(crate) fn title_of(&self, _id: iced::window::Id) -> String {
        self.title()
    }

    /// Every window has the same theme.
    pub(crate) fn theme_of(&self, _id: iced::window::Id) -> Theme {
        self.theme()
    }

    /// The view of the window `id`; its messages say which window they come from. A window
    /// that is not known (any more) shows nothing.
    pub(crate) fn view_of(&self, id: iced::window::Id) -> Element<'_, Message> {
        if self.w.window != Some(id) {
            return iced::widget::Space::new().into();
        }
        self.view().map(move |message| in_window(id, message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::tty::Shell;

    fn app() -> App {
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        App::with_shell(Some(shell)).0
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

    #[test]
    fn the_window_shows_the_title_of_its_tab() {
        let mut app = app();
        let id = iced::window::Id::unique();
        app.w.window = Some(id);
        app.w.tabs[0].name = None;
        let focus = app.w.tabs[0].focus;
        app.w.tabs[0].panes.get_mut(focus).unwrap().name = Some("build".into());
        assert_eq!(app.title_of(id), "build");
        let _ = app.view_of(id);
        let _ = app.view_of(iced::window::Id::unique());
    }
}
