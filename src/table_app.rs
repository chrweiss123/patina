// SPDX-License-Identifier: GPL-3.0-or-later
//! The table view in the application (see `table.rs` for the model, `table_card.rs` for the
//! card): "Open as table" in the menu of a finished command block and in the palette reads the
//! block's output and opens the card in the acting window. The action is offered only when the
//! output reads as a table or tree (`App::block_table`), so it never opens empty.
//!
//! The output is read from the grid at most once per opening of a menu or the palette and
//! once when the card opens; it stays in memory only while the card is open.

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::focus::{self, Scope};
use crate::table_card::{self, Msg};
use crate::{menu, table, App, Message};

impl App {
    /// The output of the finished block `target` read as a table or tree; `None` when the
    /// block or its output is gone, the output is larger than `table::MAX_BYTES` or it is
    /// neither.
    pub(crate) fn block_table(&self, target: menu::BlockRef) -> Option<table::Model> {
        let pane = self.pane_by_id(target.pane)?;
        let (text, cut) = pane.session.block_output(target.block, table::MAX_BYTES)?;
        if cut {
            return None;
        }
        // Presentation mode masks the cells as it masks the terminal they come from.
        match self.present_masker() {
            Some(masker) => table::parse(&masker.text(&text)),
            None => table::parse(&text),
        }
    }

    /// Opens the table view of block `target`. Menus and the cards that take typing close.
    pub(crate) fn open_table(&mut self, target: menu::BlockRef) -> Task<Message> {
        let Some(model) = self.block_table(target) else {
            return Task::none();
        };
        let command = self
            .pane_by_id(target.pane)
            .and_then(|pane| pane.session.block_command(target.block))
            .map(|command| match self.present_masker() {
                Some(masker) => masker.text(&command),
                None => command,
            })
            .unwrap_or_default();
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::Table);
        self.w.table = Some(table_card::State::new(&command, model));
        iced::widget::operation::focus(table_card::filter_id())
    }

    fn close_table(&mut self) -> Task<Message> {
        self.w.table = None;
        focus::clear(Scope::Table);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn table_message(&mut self, message: Msg) -> Task<Message> {
        let Some(state) = self.w.table.as_mut() else {
            return Task::none();
        };
        match message {
            Msg::Filter(filter) => state.set_filter(filter),
            Msg::Sort(column) => state.sort_by(column),
            Msg::CopyCsv => {
                let text = state.copy(false, self.settings.terminal.csv_formula_guard);
                return self.copy_to_clipboard(text);
            }
            Msg::CopyMarkdown => {
                let text = state.copy(true, false);
                return self.copy_to_clipboard(text);
            }
            Msg::Close => return self.close_table(),
        }
        Task::none()
    }

    /// Keys while the card is open; none of them reaches a shell.
    pub(crate) fn table_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.table.as_mut() else {
            return Task::none();
        };
        let (message, task) = state.key(key, modifiers);
        let task = task.map(Message::Table);
        match message {
            Some(message) => Task::batch([task, self.table_message(message)]),
            None => task,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;

    use crate::blocks::{self, BlockId};
    use crate::menu::{self, BlockOp, BlockRef};
    use crate::modal::Modal;
    use crate::view::ViewEvent;
    use crate::{palette_entries, App, Message};

    fn quiet_app() -> App {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    /// A finished command block in the focused pane with `output`.
    fn finished_block(app: &App, output: &str) -> BlockRef {
        let session = &app.focused().session;
        blocks::tests::feed_session(session, &blocks::tests::command_output("cmd", output, 0));
        blocks::tests::feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        let block: BlockId = session.take_finished()[0].block.id;
        BlockRef {
            pane: app.focused().id,
            block,
        }
    }

    fn right_click(app: &mut App, target: BlockRef) -> menu::State {
        let _ = app.update(Message::View(
            target.pane,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: Some(target.block),
            },
        ));
        app.w.menu.take().expect("the menu opens")
    }

    fn offers(app: &App, state: &menu::State, target: BlockRef) -> bool {
        menu::choices(state, &app.keymap)
            .into_iter()
            .flatten()
            .any(|message| message == menu::Message::Block(BlockOp::OpenTable, target))
    }

    fn palette_offers(app: &App) -> bool {
        palette_entries::build(&app.palette_snapshot())
            .iter()
            .any(|entry| entry.id == "cmd:blocks.open-table")
    }

    #[test]
    fn only_a_block_with_a_table_offers_the_view() {
        let mut app = quiet_app();
        let plain = finished_block(&app, "total 0\r\nnothing here\r\n");
        let state = right_click(&mut app, plain);
        assert!(!offers(&app, &state, plain));
        assert!(!palette_offers(&app));
        let csv = finished_block(&app, "host,state\r\nweb,up\r\ndb,down\r\n");
        let state = right_click(&mut app, csv);
        assert!(state.block_table);
        assert!(offers(&app, &state, csv));
        assert!(palette_offers(&app));
    }

    #[test]
    fn the_view_opens_filters_copies_and_closes_with_escape() {
        let mut app = quiet_app();
        let target = finished_block(&app, "[{\"n\":2},{\"n\":10},{\"n\":1}]\r\n");
        let _ = app.update(Message::Menu(menu::Message::Block(
            BlockOp::OpenTable,
            target,
        )));
        assert!(app.is_open(Modal::Table));
        let state = app.w.table.as_ref().expect("open");
        assert_eq!(state.model.rows.len(), 3);
        assert_eq!(state.command, "cmd");
        let _ = app.update(Message::Table(crate::table_card::Msg::Sort(0)));
        assert_eq!(app.w.table.as_ref().unwrap().shown, [2, 0, 1]);
        let task = app.update(Message::Table(crate::table_card::Msg::CopyCsv));
        assert!(task.units() > 0, "the copy goes to the clipboard");
        // Escape closes it, also from the filter field (a captured key).
        let _ = app.modal_key(
            Modal::Table,
            &iced::keyboard::Key::Named(Named::Escape),
            iced::keyboard::Modifiers::empty(),
            None,
            true,
        );
        assert!(!app.is_open(Modal::Table));
    }

    #[test]
    fn a_block_without_a_table_opens_nothing() {
        let mut app = quiet_app();
        let target = finished_block(&app, "just text\r\n");
        let _ = app.update(Message::Menu(menu::Message::Block(
            BlockOp::OpenTable,
            target,
        )));
        assert!(app.w.table.is_none());
    }
}
