// SPDX-License-Identifier: GPL-3.0-or-later
//! The app side of the `presentation` module: the menu of the status button (a right click on it).
//! Switching the mode and the masking itself are core (`present_app.rs`): they must work whether
//! or not the module is on.

use iced::{Element, Task};

use super::menu;
use crate::settings_ui::{Change, Message as SettingsMessage};
use crate::{App, Message, Win};

impl App {
    /// Right click on the button: opens its menu (or closes it).
    pub(crate) fn present_open_menu(&mut self) -> Task<Message> {
        if self.present.menu.take().is_some() || !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        self.w.tab_menu = None;
        let wide = self.tab().ring().is_some();
        let anchor = crate::titlebar::presentation_anchor(self.w.window_width, wide);
        self.present.menu = Some((self.w.key, anchor));
        crate::focus::release_text()
    }

    /// The menu as a layer over the window `win`, while it is open there.
    pub(crate) fn present_menu<'a>(&self, win: &Win, anim: f32) -> Option<Element<'a, Message>> {
        let (key, position) = self.present.menu?;
        (key == win.key).then(|| {
            menu::overlay(
                position,
                self.present.on,
                &self.settings.presentation.mask,
                anim,
            )
            .map(Message::PresentMenu)
        })
    }

    /// A choice in the menu: a tick changes the setting and keeps the menu open.
    pub(crate) fn present_menu_message(&mut self, message: menu::Message) -> Task<Message> {
        match message {
            menu::Message::Close => {
                self.present.menu = None;
                Task::none()
            }
            menu::Message::Choose(menu::Choice::Toggle) => self.present_toggle(),
            menu::Message::Choose(menu::Choice::Mask(category)) => {
                let on = !self.settings.presentation.mask.contains(&category);
                let settings = Change::PresentationMask(category, on).applied_to(&self.settings);
                Task::done(Message::SettingsChanged(Box::new(settings)))
            }
            menu::Message::Choose(menu::Choice::Settings) => {
                self.present.menu = None;
                self.open_settings();
                self.settings_message(SettingsMessage::Select(
                    crate::settings_ui::Category::Privacy,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::case::evidence::redact::Category;

    #[test]
    fn the_menu_opens_the_settings_page_of_the_presentation_mode() {
        let mut app = crate::test_env::app();
        let _ = app.present_menu_message(menu::Message::Choose(menu::Choice::Settings));
        assert_eq!(
            app.settings_dialog.as_ref().map(|dialog| dialog.category),
            Some(crate::settings_ui::Category::Privacy)
        );
    }

    #[test]
    fn ticking_keeps_the_order_of_the_categories() {
        let mask = super::super::settings::ticked(vec![Category::Email], Category::Ip, true);
        assert_eq!(mask, vec![Category::Ip, Category::Email]);
        assert_eq!(
            super::super::settings::ticked(mask, Category::Email, false),
            vec![Category::Ip]
        );
    }
}
