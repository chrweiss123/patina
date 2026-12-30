// SPDX-License-Identifier: GPL-3.0-or-later
//! The decoder card in the application (see `decoder.rs` for the decoders, `decoder_card.rs`
//! for the card): "Decode selection" in a pane's context menu and in the palette opens the card
//! with the pane's selection in the acting window. The selection is read once, when the card
//! opens, and stays in memory only while it is open. Nothing is decoded in the background and
//! nothing leaves the machine.

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::focus::{self, Scope};
use crate::modules::soc::decoder_card::{self, Msg};
use crate::session::PaneId;
use crate::{App, Message};

impl App {
    /// Opens the decoder card with the selection of `pane`; nothing without a selection that
    /// holds more than blanks. Menus and the cards that take typing close.
    pub(crate) fn open_decoder(&mut self, pane: PaneId) -> Task<Message> {
        if !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        let Some(text) = self
            .pane_by_id(pane)
            .and_then(|pane| pane.session.copy_text(false))
            .filter(|text| !text.trim().is_empty())
        else {
            return Task::none();
        };
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::Decoder);
        self.w.decoder = Some(decoder_card::State::new(text.trim()));
        Task::none()
    }

    fn close_decoder(&mut self) -> Task<Message> {
        self.w.decoder = None;
        focus::clear(Scope::Decoder);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn decoder_message(&mut self, message: Msg) -> Task<Message> {
        let Some(state) = self.w.decoder.as_mut() else {
            return Task::none();
        };
        match message {
            Msg::Copy => {
                let text = state.copy();
                self.copy_to_clipboard(text)
            }
            Msg::Close => self.close_decoder(),
            other => {
                state.apply(&other);
                Task::none()
            }
        }
    }

    /// Keys while the card is open; none of them reaches a shell.
    pub(crate) fn decoder_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.decoder.as_mut() else {
            return Task::none();
        };
        let (message, task) = state.key(key, modifiers);
        let task = task.map(Message::Decoder);
        match message {
            Some(message) => Task::batch([task, self.decoder_message(message)]),
            None => task,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;

    use crate::menu;
    use crate::modal::Modal;
    use crate::modules::soc::decoder::Decoder;
    use crate::modules::soc::decoder_card::Msg;
    use crate::view::ViewEvent;
    use crate::{palette_entries, App, Message};

    fn quiet_app() -> App {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    /// The focused pane shows `text` with all of it selected.
    fn select(app: &App, text: &str) {
        let session = &app.focused().session;
        crate::blocks::tests::feed_session(session, &format!("{text}\r\n"));
        session.select_all();
    }

    fn offers(app: &mut App) -> bool {
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let state = app.w.menu.take().expect("the menu opens");
        menu::choices(&state, &app.keymap)
            .into_iter()
            .flatten()
            .any(|message| message == menu::Message::Decode(id))
    }

    fn palette_offers(app: &App) -> bool {
        palette_entries::build(&app.palette_snapshot())
            .iter()
            .any(|entry| entry.id == "cmd:soc.decode")
    }

    #[test]
    fn only_a_selection_offers_the_decoder() {
        let mut app = quiet_app();
        assert!(!offers(&mut app));
        assert!(!palette_offers(&app));
        select(&app, "aGVsbG8gd29ybGQ=");
        assert!(offers(&mut app));
        assert!(palette_offers(&app));
    }

    #[test]
    fn the_card_decodes_copies_and_closes_with_escape() {
        let mut app = quiet_app();
        select(&app, "aGVsbG8gd29ybGQ=");
        let id = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::Decode(id)));
        assert!(app.is_open(Modal::Decoder));
        let _ = app.update(Message::Decoder(Msg::Decode(Decoder::Base64)));
        assert_eq!(
            app.w.decoder.as_ref().unwrap().chain.current(),
            b"hello world"
        );
        let task = app.update(Message::Decoder(Msg::Copy));
        assert!(task.units() > 0, "the copy goes to the clipboard");
        assert_eq!(
            app.present.copies.borrow().last().map(String::as_str),
            Some("hello world")
        );
        let _ = app.modal_key(
            Modal::Decoder,
            &iced::keyboard::Key::Named(Named::Escape),
            iced::keyboard::Modifiers::empty(),
            None,
            false,
        );
        assert!(!app.is_open(Modal::Decoder));
    }

    #[test]
    fn without_a_selection_nothing_opens() {
        let mut app = quiet_app();
        let id = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::Decode(id)));
        assert!(app.w.decoder.is_none());
    }
}
