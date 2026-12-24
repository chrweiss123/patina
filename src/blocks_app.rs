// SPDX-License-Identifier: GPL-3.0-or-later
//! Command blocks in the application (see `blocks.rs`): the blocks guessed without the shell
//! integration, and the glue between the panes and their blocks.

use std::cell::Cell;
use std::time::Instant;

use alacritty_terminal::term::Term;
use iced::widget::stack;
use iced::{Element, Point, Task};

use crate::block_header::{self, Op};
use crate::blocks::{self, BlockId, Estimate, HeaderInfo};
use crate::clock::ClockZone;
use crate::session::PaneId;
use crate::view::ViewEvent;
use crate::{done_notice, menu, userhost, App, Message, Pane};

/// What a pane keeps about its command blocks besides the blocks themselves.
#[derive(Debug, Default)]
pub(crate) struct PaneBlocks {
    /// A guessed block's command runs (Enter at an unmarked `user@host` prompt): its end is
    /// the next such prompt, so the pane's prompt is followed in a hidden tab too.
    pub(crate) estimating: bool,
    /// The block under the pointer (its header shows).
    pub(crate) hover: Option<BlockId>,
    /// The selected block (a click on its strip or header, the keys that jump between
    /// prompts): its header shows while the pointer is on no other block.
    pub(crate) selected: Option<BlockId>,
    /// The header last shown: kept while the PTY thread holds the terminal at a redraw.
    header: Cell<Option<HeaderInfo>>,
}

/// The terminal area of `pane` with the header of its hovered (else selected) block over it,
/// if that block is in view. `cell_height`: the pane's row height; `zone`: for the times.
pub(crate) fn with_header<'a>(
    canvas: Element<'a, Message>,
    pane: &'a Pane,
    cell_height: f32,
    zone: ClockZone,
) -> Element<'a, Message> {
    let state = &pane.blocks;
    let Some(target) = state.hover.or(state.selected) else {
        return canvas;
    };
    let info = match pane.session.block_header(target) {
        Some(info) => {
            state.header.set(info);
            info
        }
        // The terminal is busy: the header stays as it was drawn last.
        None => state.header.get().filter(|info| info.id == target),
    };
    let Some(info) = info else {
        return canvas;
    };
    let id = pane.id;
    let header =
        block_header::layer(&info, zone, cell_height).map(move |op| Message::BlockHeader {
            pane: id,
            block: target,
            op,
        });
    stack![canvas, header].into()
}

impl App {
    /// The pointer moved onto another block of `pane` (`None`: off any).
    pub(crate) fn block_hovered(&mut self, pane: PaneId, block: Option<BlockId>) {
        if let Some(pane) = self.any_pane_mut(pane) {
            pane.blocks.hover = block;
        }
    }

    /// A button or click in a block's header.
    pub(crate) fn block_header_op(
        &mut self,
        pane: PaneId,
        block: BlockId,
        op: Op,
    ) -> Task<Message> {
        match op {
            Op::Block(op) => self.block_action(op, menu::BlockRef { pane, block }),
            Op::Select => {
                self.select_block(pane, Some(block));
                Task::none()
            }
            Op::More => {
                // The block's menu opens below the header, at the right edge of the pane.
                let Some(position) = self.any_pane(pane).and_then(|pane| {
                    let origin = pane.origin.get()?;
                    let row = pane.blocks.header.get()?.row;
                    let height = pane.metrics(self.metrics).height;
                    Some(Point::new(
                        origin.x + (pane.area.width - crate::theme::dim::menu_width()).max(0.0),
                        origin.y + (row + 1) as f32 * height,
                    ))
                }) else {
                    return Task::none();
                };
                self.update_view(pane, ViewEvent::BlockMenu { block, position })
            }
        }
    }

    /// The keys that jump between prompts (`only_failed`: between failed commands) in the
    /// focused pane: the block they land on becomes the selected one; past the last prompt
    /// the selection goes.
    pub(crate) fn jump_block(&mut self, forward: bool, only_failed: bool) {
        let pane = self.focused_mut();
        let jump = pane
            .session
            .jump_block(forward, only_failed, pane.blocks.selected);
        if !jump.landed {
            return;
        }
        if jump.moved || pane.blocks.selected != jump.block {
            pane.blocks.selected = jump.block;
            pane.cache.clear();
        }
    }

    /// Makes `block` the selected block of `pane` (`None`: none).
    pub(crate) fn select_block(&mut self, pane: PaneId, block: Option<BlockId>) {
        if let Some(pane) = self.any_pane_mut(pane) {
            if pane.blocks.selected != block {
                pane.blocks.selected = block;
                pane.cache.clear();
            }
        }
    }
}

impl Pane {
    /// Forgets the selected block (input reached the pane, a text selection started, a new
    /// session): its bar goes.
    pub(crate) fn clear_block_selection(&mut self) {
        if self.blocks.selected.take().is_some() {
            self.cache.clear();
        }
    }

    /// The selected block if it still exists and its command ran (the keyboard's context
    /// menu acts on it).
    pub(crate) fn selected_finished_block(&self) -> Option<BlockId> {
        let id = self.blocks.selected?;
        blocks::lock(self.session.blocks())
            .get(id)
            .filter(|block| block.state() == blocks::State::Finished)
            .map(|block| block.id)
    }

    /// Whether the pane's prompt is followed while its tab is hidden: it waits for the end of
    /// a command (done notice, guessed block).
    pub(crate) fn follows_prompt_hidden(&self) -> bool {
        self.done_watch.is_some() || self.blocks.estimating
    }

    /// Enter reached the pane (outside a full-screen program). `submitted`: the line the line
    /// buffer says it submitted (`uncertain`: the buffer did not know the line before).
    /// `watch`: Enter at an unmarked prompt starts the done notice's watch.
    pub(crate) fn enter_pressed(
        &mut self,
        submitted: Option<&str>,
        uncertain: bool,
        watch: bool,
        now: Instant,
    ) {
        // At a marked prompt the shell integration reports the end itself; at a prompt that
        // waits, a watch left from an earlier command is replaced.
        let marked = self.prompt.at_marked_prompt();
        if watch {
            if marked {
                self.done_watch = None;
            } else if let Some(watch) =
                done_notice::Watch::start(self.prompt.unmarked_prompt(), now)
            {
                self.done_watch = Some(watch);
            }
        }
        // A command typed at a `user@host` prompt without marks: its guessed block starts.
        // (An empty Enter starts nothing; the next prompt replaces the empty one.)
        let typed = submitted.is_some_and(|line| uncertain || !line.trim().is_empty());
        if !marked && typed && self.prompt.unmarked_prompt().is_some() {
            self.session.estimate_command_start(now);
            self.blocks.estimating = true;
        }
    }
}

/// After a look at the prompt (see `Pane::look_at_prompt`): a new `user@host` prompt the
/// shell integration did not mark waits at the cursor (the count of prompts was `before`
/// the look) → a guessed block starts there and the one before it ends. Lock order: the
/// caller holds the terminal; the blocks are locked here.
pub(crate) fn prompt_looked_at<T>(
    state: &mut PaneBlocks,
    prompt: &userhost::Tracker,
    shared: &blocks::Shared,
    term: &Term<T>,
    before: u64,
) {
    if prompt.prompt_count() != before && prompt.fresh() && !prompt.at_marked_prompt() {
        blocks::lock(shared).record_estimated(term, Estimate::Prompt, Instant::now());
        state.estimating = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::State;
    use crate::broadcast::Origin;
    use alacritty_terminal::tty::Shell;
    use std::time::Duration;

    /// An app whose panes run `sleep` (the terminal itself echoes what is typed).
    fn app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    /// Output as the pane's program would print it, then the wake-up.
    fn feed(app: &mut App, pane: PaneId, text: &str) {
        let session = &app.any_pane(pane).expect("pane").session;
        crate::blocks::tests::feed_session(session, text);
        let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    }

    fn wait_for_echo(app: &App, pane: PaneId, text: &str) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if app
                .any_pane(pane)
                .expect("pane")
                .session
                .visible_text()
                .contains(text)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no echo of {text:?}");
    }

    /// (estimated, state) of the pane's blocks, oldest first.
    fn blocks_of(app: &App, pane: PaneId) -> Vec<(bool, State)> {
        blocks::lock(app.any_pane(pane).expect("pane").session.blocks())
            .iter()
            .map(|block| (block.estimated, block.state()))
            .collect()
    }

    #[test]
    fn a_user_at_host_prompt_and_enter_make_an_estimated_block() {
        let mut app = app();
        let pane = app.focused().id;
        feed(&mut app, pane, "admin@web-01:~$ ");
        assert_eq!(blocks_of(&app, pane), [(true, State::Prompt)]);
        // An empty Enter starts no command.
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        assert_eq!(blocks_of(&app, pane), [(true, State::Prompt)]);
        // (The terminal echoes the Enter as a line break; the next prompt comes after it.)
        std::thread::sleep(Duration::from_millis(300));
        feed(&mut app, pane, "admin@web-01:~$ ");
        assert_eq!(blocks_of(&app, pane), [(true, State::Prompt)]);
        // A command: its block runs, and the pane's prompt is followed in a hidden tab too.
        app.deliver(&[pane], b"make", Origin::Typed(pane));
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        assert_eq!(blocks_of(&app, pane), [(true, State::Running)]);
        assert!(app.focused().follows_prompt_hidden());
        wait_for_echo(&app, pane, "make");
        app.new_tab();
        feed(&mut app, pane, "\r\nbuilding\r\nadmin@web-01:~$ ");
        assert_eq!(
            blocks_of(&app, pane),
            [(true, State::Finished), (true, State::Prompt)],
            "the next prompt ended it, also in the hidden tab"
        );
        let pane_ref = app.any_pane(pane).expect("pane");
        assert!(!pane_ref.blocks.estimating);
        let id = blocks::lock(pane_ref.session.blocks())
            .iter()
            .next()
            .unwrap()
            .id;
        assert_eq!(pane_ref.session.block_command(id).as_deref(), Some("make"));
        // The guess never reaches the done notice as a report of the shell.
        assert!(app.w.toast.is_none());
    }

    #[test]
    fn a_finished_estimated_block_brings_no_notice_of_its_own() {
        let mut app = app();
        let first = app.focused().id;
        app.new_tab();
        let mut info = crate::notify::tests::finished("make", None, Some(60));
        info.block.estimated = true;
        let _ = app.update(Message::CommandFinished { pane: first, info });
        assert!(app.w.toast.is_none());
        assert_eq!(app.w.tabs[0].finished, None);
        // The same as a report of the shell integration gives one.
        let info = crate::notify::tests::finished("make", Some(0), Some(60));
        let _ = app.update(Message::CommandFinished { pane: first, info });
        assert!(app.w.toast.is_some());
    }

    /// Three finished commands (the first and the third failed) and a prompt that waits.
    fn app_with_failures() -> (App, PaneId, Vec<BlockId>) {
        let mut app = app();
        let pane = app.focused().id;
        let mut text = String::new();
        for (command, exit) in [("a", 1), ("b", 0), ("c", 2)] {
            text.push_str(&blocks::tests::command_output(command, "out\r\n", exit));
        }
        text.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
        feed(&mut app, pane, &text);
        let ids = blocks::lock(app.focused().session.blocks())
            .iter()
            .map(|block| block.id)
            .collect();
        (app, pane, ids)
    }

    fn selected(app: &App) -> Option<BlockId> {
        app.focused().blocks.selected
    }

    #[test]
    fn the_failed_jumps_select_the_failed_blocks() {
        use crate::keymap::Action;
        let (mut app, pane, ids) = app_with_failures();
        assert!(app.shortcut_applies(Action::PrevFailedPrompt));
        let _ = app.run_action(Action::PrevFailedPrompt);
        assert_eq!(selected(&app), Some(ids[2]), "the newest failed one");
        let _ = app.run_action(Action::PrevFailedPrompt);
        assert_eq!(selected(&app), Some(ids[0]));
        // Nothing failed before the first: the selection stays.
        let _ = app.run_action(Action::PrevFailedPrompt);
        assert_eq!(selected(&app), Some(ids[0]));
        let _ = app.run_action(Action::NextFailedPrompt);
        assert_eq!(selected(&app), Some(ids[2]));
        // The plain jumps go through every block; past the last one the selection goes.
        let _ = app.run_action(Action::PrevPrompt);
        assert_eq!(selected(&app), Some(ids[1]));
        let _ = app.run_action(Action::NextPrompt);
        assert_eq!(selected(&app), Some(ids[2]));
        let _ = app.run_action(Action::NextPrompt);
        assert_eq!(selected(&app), None);
        // Typing into the pane ends the selection.
        let _ = app.run_action(Action::PrevFailedPrompt);
        assert!(selected(&app).is_some());
        app.deliver(&[pane], b"x", Origin::Typed(pane));
        assert_eq!(selected(&app), None);
        // A click on a block's strip selects it, the keyboard's context menu has its entries.
        let _ = app.update(Message::View(
            pane,
            ViewEvent::BlockMenu {
                block: ids[1],
                position: Point::ORIGIN,
            },
        ));
        assert_eq!(selected(&app), Some(ids[1]));
        let _ = app.run_action(Action::ContextMenu);
        assert_eq!(
            app.w.menu.and_then(|menu| menu.block),
            Some(menu::BlockRef {
                pane,
                block: ids[1]
            })
        );
        // Without failures the failed jumps do not apply (the keys reach the program).
        let mut plain = self::app();
        let id = plain.focused().id;
        feed(&mut plain, id, &blocks::tests::command_output("ok", "", 0));
        assert!(!plain.shortcut_applies(Action::NextFailedPrompt));
    }

    #[test]
    fn the_header_shows_for_the_hovered_block_and_routes_its_buttons() {
        let (mut app, pane, ids) = app_with_failures();
        let _ = app.view();
        let _ = app.update(Message::View(pane, ViewEvent::BlockHover(Some(ids[0]))));
        assert_eq!(app.focused().blocks.hover, Some(ids[0]));
        let _ = app.view();
        let header = app
            .focused()
            .blocks
            .header
            .get()
            .expect("a header was drawn");
        assert_eq!((header.id, header.exit), (ids[0], Some(1)));
        // A click on the card selects the block; "More…" opens its menu.
        let _ = app.update(Message::BlockHeader {
            pane,
            block: ids[0],
            op: Op::Select,
        });
        assert_eq!(selected(&app), Some(ids[0]));
        app.focused().origin.set(Some(Point::ORIGIN));
        let _ = app.update(Message::BlockHeader {
            pane,
            block: ids[0],
            op: Op::More,
        });
        let menu = app.w.menu.expect("the block's menu");
        assert!(menu.block_only);
        assert_eq!(menu.block.map(|block| block.block), Some(ids[0]));
        // Off the blocks: the selected block's header stays.
        let _ = app.update(Message::View(pane, ViewEvent::BlockHover(None)));
        let _ = app.view();
        assert_eq!(
            app.focused().blocks.header.get().map(|h| h.id),
            Some(ids[0])
        );
    }

    #[test]
    fn without_the_user_at_host_highlight_nothing_is_estimated() {
        let mut app = app();
        app.settings.terminal.highlight_user_host = false;
        let pane = app.focused().id;
        feed(&mut app, pane, "admin@web-01:~$ ");
        app.deliver(&[pane], b"make\r", Origin::Typed(pane));
        feed(&mut app, pane, "\r\nadmin@web-01:~$ ");
        assert!(blocks_of(&app, pane).is_empty());
    }
}
