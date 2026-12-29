// SPDX-License-Identifier: GPL-3.0-or-later
//! "Compare outputs" in the application (the diff is `outdiff.rs`, the card `outdiff_card.rs`):
//! "Mark for comparison" in the menu of a finished command block (and in the palette) keeps a
//! copy of its output; "Compare with marked output" on another block, in any pane, tab or
//! window, opens the card with both side by side. The mark stays until another output is
//! marked, so one reference can be compared with several outputs. The palette does the same
//! with the focused pane's selection ("Mark selection for comparison", "Compare selection with
//! marked output").
//!
//! The marked text stays in memory only (at most `MAX_BYTES`), like a copy; nothing is written
//! anywhere. Presentation mode masks the card's texts and the copied diff.

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::focus::{self, Scope};
use crate::i18n::tr;
use crate::outdiff_card::{self, Msg, Source};
use crate::{menu, App, Message};

/// Most bytes of an output that are read for a comparison.
pub const MAX_BYTES: usize = 4_000_000;

/// The output marked for comparison: where it came from and its text.
#[derive(Clone, Debug, Default)]
pub(crate) struct Mark {
    /// The marked block (`None` for a marked selection).
    pub(crate) block: Option<menu::BlockRef>,
    pub(crate) source: Source,
}

/// Why two outputs cannot be compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Nothing is marked yet.
    NothingMarked,
    /// The second output is the marked one itself.
    SameOutput,
}

impl Refusal {
    /// The notice that says so.
    pub(crate) fn notice(self) -> &'static str {
        match self {
            Refusal::NothingMarked => {
                "Nothing is marked for comparison yet: choose “Mark for comparison” on a command block first."
            }
            Refusal::SameOutput => {
                "This is the output marked for comparison; choose another one to compare it with."
            }
        }
    }
}

/// The two sides of a comparison of `second` (from block `block`, if any) with the marked
/// output: the marked one on the left.
pub(crate) fn pair(
    marked: Option<&Mark>,
    block: Option<menu::BlockRef>,
    second: Source,
) -> Result<(Source, Source), Refusal> {
    let marked = marked.ok_or(Refusal::NothingMarked)?;
    if block.is_some() && marked.block == block {
        return Err(Refusal::SameOutput);
    }
    Ok((marked.source.clone(), second))
}

/// Whether "Compare with marked output" is offered for `block`: something is marked, and it
/// is not this block.
pub(crate) fn offers_compare(marked: Option<&Mark>, block: menu::BlockRef) -> bool {
    marked.is_some_and(|mark| mark.block != Some(block))
}

impl App {
    /// The output of the finished block `target` as a side of a comparison; `None` when the
    /// block or its output is gone.
    fn block_source(&self, target: menu::BlockRef) -> Option<Source> {
        let pane = self.any_pane(target.pane)?;
        let (text, cut) = pane.session.block_output(target.block, MAX_BYTES)?;
        Some(Source {
            command: pane.session.block_command(target.block).unwrap_or_default(),
            pane: Self::pane_label(pane),
            host: pane.host.clone(),
            text,
            cut,
        })
    }

    /// The focused pane's selection as a side of a comparison; `None` without a selection.
    fn selection_source(&self) -> Option<Source> {
        let pane = self.focused();
        let mut text = pane.session.copy_text(self.strip_prompts())?;
        let cut = text.len() > MAX_BYTES;
        if cut {
            let mut end = MAX_BYTES;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        Some(Source {
            command: String::new(),
            pane: Self::pane_label(pane),
            host: pane.host.clone(),
            text,
            cut,
        })
    }

    /// The palette's "Mark selection for comparison" (`mark`) and "Compare selection with
    /// marked output".
    pub(crate) fn selection_compare(&mut self, mark: bool) -> Task<Message> {
        let Some(source) = self.selection_source() else {
            return Task::none();
        };
        if mark {
            self.output_mark = Some(Mark {
                block: None,
                source,
            });
            self.add_notice(tr("Selection marked for comparison.").to_owned());
            return Task::none();
        }
        match pair(self.output_mark.as_ref(), None, source) {
            Ok((left, right)) => self.open_outdiff(left, right),
            Err(refusal) => {
                self.add_notice(tr(refusal.notice()).to_owned());
                Task::none()
            }
        }
    }

    /// Whether "Compare with marked output" is offered for `block` (the block menu).
    pub(crate) fn offers_output_compare(&self, block: menu::BlockRef) -> bool {
        offers_compare(self.output_mark.as_ref(), block)
    }

    /// "Mark for comparison": keeps the output of `target`; a notice says what comes next.
    pub(crate) fn mark_output(&mut self, target: menu::BlockRef) -> Task<Message> {
        let Some(source) = self.block_source(target) else {
            return Task::none();
        };
        self.output_mark = Some(Mark {
            block: Some(target),
            source,
        });
        self.add_notice(
            tr("Output marked for comparison. Choose “Compare with marked output” on another command block.")
                .to_owned(),
        );
        Task::none()
    }

    /// "Compare with marked output": opens the card with the marked output and the one of
    /// `target`, or a notice says why not.
    pub(crate) fn compare_with_marked(&mut self, target: menu::BlockRef) -> Task<Message> {
        let Some(source) = self.block_source(target) else {
            return Task::none();
        };
        match pair(self.output_mark.as_ref(), Some(target), source) {
            Ok((left, right)) => self.open_outdiff(left, right),
            Err(refusal) => {
                self.add_notice(tr(refusal.notice()).to_owned());
                Task::none()
            }
        }
    }

    /// Opens the card. Menus and the cards that take typing close.
    fn open_outdiff(&mut self, left: Source, right: Source) -> Task<Message> {
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::OutDiff);
        self.w.outdiff = Some(outdiff_card::State::new(left, right));
        Task::none()
    }

    fn close_outdiff(&mut self) -> Task<Message> {
        self.w.outdiff = None;
        focus::clear(Scope::OutDiff);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn outdiff_message(&mut self, message: Msg) -> Task<Message> {
        // The copy is built from the sides masked as whole texts while presentation mode is on.
        let masker = self.present_masker_shared();
        let Some(state) = self.w.outdiff.as_mut() else {
            return Task::none();
        };
        match message {
            Msg::Close => return self.close_outdiff(),
            Msg::CopyUnified => {
                let text = state.unified(masker.as_deref());
                if text.is_empty() {
                    return Task::none();
                }
                return self.copy_to_clipboard(text);
            }
            message => state.update(&message),
        }
        Task::none()
    }

    /// Keys while the card is open; none of them reaches a shell.
    pub(crate) fn outdiff_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.outdiff.as_mut() else {
            return Task::none();
        };
        let (message, task) = state.key(key, modifiers);
        let task = task.map(Message::OutDiff);
        match message {
            Some(message) => Task::batch([task, self.outdiff_message(message)]),
            None => task,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Named;

    use crate::blocks::{self, BlockId};
    use crate::menu::{BlockOp, BlockRef};
    use crate::view::ViewEvent;

    fn source(text: &str) -> Source {
        Source {
            command: "ls".to_owned(),
            pane: "#1".to_owned(),
            text: text.to_owned(),
            ..Source::default()
        }
    }

    #[test]
    fn pairing_needs_a_mark_and_another_output() {
        let first = BlockRef { pane: 1, block: 2 };
        let second = BlockRef { pane: 3, block: 2 };
        assert_eq!(
            pair(None, Some(first), source("a")).unwrap_err(),
            Refusal::NothingMarked
        );
        let mark = Mark {
            block: Some(first),
            source: source("marked"),
        };
        assert_eq!(
            pair(Some(&mark), Some(first), source("a")).unwrap_err(),
            Refusal::SameOutput
        );
        let (left, right) = pair(Some(&mark), Some(second), source("b")).unwrap();
        assert_eq!((left.text.as_str(), right.text.as_str()), ("marked", "b"));
        // A selection is never the marked block.
        assert!(pair(Some(&mark), None, source("c")).is_ok());
        assert!(!offers_compare(None, second));
        assert!(!offers_compare(Some(&mark), first));
        assert!(offers_compare(Some(&mark), second));
    }

    fn quiet_app() -> App {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    /// A finished command block in the focused pane with `output`.
    fn finished_block(app: &App, command: &str, output: &str) -> BlockRef {
        let session = &app.focused().session;
        blocks::tests::feed_session(session, &blocks::tests::command_output(command, output, 0));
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

    fn offered(state: &menu::State, op: BlockOp, target: BlockRef) -> bool {
        menu::extras(state)
            .iter()
            .any(|extra| extra.message == menu::Message::Block(op, target))
    }

    #[test]
    fn mark_then_compare_opens_the_card() {
        let mut app = quiet_app();
        let first = finished_block(&app, "uptime", "up 3 days\r\nload 0.1\r\n");
        let second = finished_block(&app, "uptime", "up 4 days\r\nload 0.1\r\n");
        // Without a mark only marking is offered.
        let state = right_click(&mut app, first);
        assert!(offered(&state, BlockOp::MarkCompare, first));
        assert!(!offered(&state, BlockOp::CompareMarked, first));
        // Comparing without a mark says so.
        let _ = app.update(Message::Menu(menu::Message::Block(
            BlockOp::CompareMarked,
            first,
        )));
        assert!(app.w.outdiff.is_none());
        let _ = app.update(Message::Menu(menu::Message::Block(
            BlockOp::MarkCompare,
            first,
        )));
        let mark = app.output_mark.as_ref().expect("marked");
        assert_eq!(mark.source.command, "uptime");
        assert!(mark.source.text.starts_with("up 3 days"));
        // The marked block does not offer comparing with itself, the other one does.
        let state = right_click(&mut app, first);
        assert!(!offered(&state, BlockOp::CompareMarked, first));
        let state = right_click(&mut app, second);
        assert!(offered(&state, BlockOp::CompareMarked, second));
        let _ = app.update(Message::Menu(menu::Message::Block(
            BlockOp::CompareMarked,
            second,
        )));
        let card = app.w.outdiff.as_ref().expect("the card opens");
        assert!(card.sources[0].text.contains("up 3 days"));
        assert!(card.sources[1].text.contains("up 4 days"));
        assert!(card.diff.counts.changed >= 1, "{:?}", card.diff);
        assert!(card
            .diff
            .rows
            .iter()
            .any(|row| row.kind == crate::outdiff::Kind::Same));
        // The mark stays for the next comparison; Escape closes the card.
        assert!(app.output_mark.is_some());
        let _ = app.outdiff_key(&Key::Named(Named::Escape), Modifiers::empty());
        assert!(app.w.outdiff.is_none());
    }

    #[test]
    fn a_selection_can_be_marked_and_compared() {
        let mut app = quiet_app();
        let block = finished_block(&app, "cat a", "one\r\ntwo\r\n");
        // Without a selection nothing happens.
        let _ = app.selection_compare(true);
        assert!(app.output_mark.is_none());
        assert!(app.focused().session.select_block_output(block.block));
        let _ = app.selection_compare(true);
        let mark = app.output_mark.as_ref().expect("marked");
        assert_eq!(mark.block, None);
        assert!(mark.source.command.is_empty());
        assert!(mark.source.text.contains("two"));
        // The block offers comparing with the marked selection, and the selection compares
        // with itself (equal).
        assert!(app.offers_output_compare(block));
        let _ = app.selection_compare(false);
        let card = app.w.outdiff.as_ref().expect("the card opens");
        assert!(card.diff.counts.equal());
    }
}
