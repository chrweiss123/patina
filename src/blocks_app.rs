// SPDX-License-Identifier: GPL-3.0-or-later
//! Command blocks in the application (see `blocks.rs`): the blocks guessed without the shell
//! integration, and the glue between the panes and their blocks.

use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use alacritty_terminal::term::Term;
use iced::widget::stack;
use iced::{Element, Point, Task};

use crate::block_header::{self, Op};
use crate::blocks::{self, BlockId, Estimate, HeaderInfo};
use crate::clock::ClockZone;
use crate::i18n::{self, tr};
use crate::session::PaneId;
use crate::view::ViewEvent;
use crate::{done_notice, logging, menu, recorder, snippets, updater, userhost};
use crate::{App, Message, Pane};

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

    /// "Save output to file": the block's output goes into a new file (mode 0600, never
    /// overwriting, links not followed) in the recording folder, written in the background.
    pub(crate) fn save_block_output(&mut self, target: menu::BlockRef) -> Task<Message> {
        let Some((folder, name, text)) = self.output_save(target) else {
            return Task::none();
        };
        Task::perform(
            updater::blocking(move || write_output(&folder, &name, &text)),
            |result| Message::BlockSaved(result.and_then(|saved| saved)),
        )
    }

    /// Folder, file name and text for saving the output of `target` (notices say what is
    /// wrong with the folder setting); `None` when there is nothing to save or no folder.
    pub(crate) fn output_save(
        &mut self,
        target: menu::BlockRef,
    ) -> Option<(PathBuf, String, String)> {
        let pane = self.pane_by_id(target.pane)?;
        let (text, cut) = pane
            .session
            .block_output(target.block, blocks::MAX_TEXT_BYTES)?;
        let label = pane
            .name
            .clone()
            .or_else(|| pane.host.clone())
            .unwrap_or_default();
        let (folder, problem) =
            recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env);
        if let Some(recorder::FolderProblem::NotAbsolute(setting)) = problem {
            self.add_notice(i18n::fill(
                tr("The recording folder {folder} is not an absolute path; the default folder is used."),
                &[("folder", &crate::printable(&setting))],
            ));
        }
        let Some(folder) = folder else {
            self.add_notice(
                tr("No folder for recordings could be found (no home folder).").to_owned(),
            );
            return None;
        };
        if cut {
            self.add_notice(
                tr("The output is larger than 10 MB; only the first 10 MB were saved.").to_owned(),
            );
        }
        Some((folder, output_file_name(&label, logging::now_secs()), text))
    }

    /// The file of "Save output to file" was written, or why not.
    pub(crate) fn block_saved(&mut self, result: Result<PathBuf, String>) {
        let notice = match result {
            Ok(path) => i18n::fill(
                tr("Output saved: {path}"),
                &[(
                    "path",
                    &crate::printable(&recorder::display_path(
                        &path,
                        self.recording_env.home.as_deref(),
                    )),
                )],
            ),
            Err(reason) => i18n::fill(
                tr("The output could not be saved: {reason}"),
                &[("reason", &crate::reason_text(&reason))],
            ),
        };
        self.add_notice(notice);
    }

    /// "Run again": the block's command goes into the shell's command line like a snippet
    /// that does not press Enter (bracketed paste, broadcast, confirmations; the live-host
    /// guard asks when the user presses Enter). A notice says why when it cannot.
    pub(crate) fn rerun_block(&mut self, target: menu::BlockRef) -> Task<Message> {
        let Some((index, handle)) = self.w.locate(target.pane) else {
            return Task::none();
        };
        let Some(pane) = self.pane_by_id(target.pane) else {
            return Task::none();
        };
        let command = match pane.rerun_command(target.block) {
            Ok(command) => command,
            Err(why) => {
                self.add_notice(tr(why).to_owned());
                return Task::none();
            }
        };
        if index == self.w.active {
            self.set_focus(handle);
        }
        self.paste_with(target.pane, command, Some(false))
    }

    /// An entry of the palette for a command block: the focused pane's selected block, else
    /// its newest finished one.
    pub(crate) fn palette_block_action(&mut self, op: menu::BlockOp) -> Task<Message> {
        let pane = self.focused();
        let Some(block) = pane.palette_block() else {
            return Task::none();
        };
        let target = menu::BlockRef {
            pane: pane.id,
            block,
        };
        self.block_action(op, target)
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

    /// The block the palette's block entries act on: the selected one, else the newest
    /// finished one.
    pub(crate) fn palette_block(&self) -> Option<BlockId> {
        self.selected_finished_block()
            .or_else(|| self.session.newest_finished_block())
    }

    /// The command of block `id` if "Run again" can put it into the shell's command line now,
    /// else why not (English, for `tr`): a prompt must wait with an empty command line, and
    /// only a single-line command goes (a multi-line one shows continuation prompts in the
    /// grid).
    pub(crate) fn rerun_command(&self, id: BlockId) -> Result<String, &'static str> {
        let Some(marked) = self.session.marked_prompt_waits() else {
            return Err("Close the full-screen program first.");
        };
        if !marked && self.prompt.unmarked_prompt().is_none() {
            return Err("Run again works when the shell waits for a command.");
        }
        if self.line.uncertain() || !self.line.line().is_empty() {
            return Err("Clear the command line first.");
        }
        let command = self.session.block_command(id).unwrap_or_default();
        if command.contains('\n') {
            return Err("Only a single-line command can be run again.");
        }
        // A tab the program wrote stays in the grid as one; typed into a shell it would
        // complete instead.
        let command = snippets::clean_text(&command).replace('\t', " ");
        if command.trim().is_empty() {
            return Err("Only a single-line command can be run again.");
        }
        Ok(command)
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
            } else if self.done_watch.is_some()
                && self
                    .session
                    .foreground_command()
                    .is_some_and(|argv| done_notice::interactive_shell(&argv))
            {
                // Enter at a prompt that is not recognised (`$ `), and a shell has the
                // terminal: the watched command is over (e.g. `exit` left an ssh session to
                // a local shell whose prompt has no `user@host`). Kept, the watch would end
                // at the next remote prompt with a duration that is far too long.
                self.done_watch = None;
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

/// `<label>-output-<YYYYmmdd-HHMMSS>.txt` (UTC): not a recording's name, so the recordings
/// clean-up leaves it alone.
fn output_file_name(label: &str, unix_secs: u64) -> String {
    format!(
        "{}-output-{}.txt",
        recorder::sanitize_label(label),
        logging::file_stamp(unix_secs)
    )
}

/// Writes `text` (and a final line break) into a new file `name` in `folder` (see
/// `recorder::create_file`); the error as the recorder's reason.
pub(crate) fn write_output(
    folder: &std::path::Path,
    name: &str,
    text: &str,
) -> Result<PathBuf, String> {
    let write = || -> std::io::Result<PathBuf> {
        let (mut file, path) = recorder::create_file(folder, name)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(path)
    };
    write().map_err(|err| {
        log::warn!("could not save a command's output: {}", err.kind());
        recorder::reason_of(&err)
    })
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
        // The guessed block can be run again at the `user@host` prompt that waits.
        assert_eq!(pane_ref.rerun_command(id).as_deref(), Ok("make"));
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

    #[test]
    fn run_again_puts_the_command_into_the_line_without_enter() {
        let (mut app, pane, ids) = app_with_failures();
        let target = |block| menu::BlockRef { pane, block };
        // The menu of a block offers it while the shell waits with an empty command line.
        let _ = app.update(Message::View(
            pane,
            ViewEvent::BlockMenu {
                block: ids[1],
                position: Point::ORIGIN,
            },
        ));
        assert!(app.w.menu.is_some_and(|menu| menu.rerun));
        app.w.menu = None;
        let _ = app.rerun_block(target(ids[1]));
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        assert_eq!(app.focused().line.line(), "b", "typed, not sent");
        wait_for_echo(&app, pane, "$ b");
        assert_eq!(
            blocks_of(&app, pane).last(),
            Some(&(false, State::Prompt)),
            "no Enter: nothing runs"
        );
        // Now the command line has text: refused, and the menu leaves the entry out.
        let _ = app.rerun_block(target(ids[0]));
        assert_eq!(app.notices, [tr("Clear the command line first.")]);
        assert_eq!(app.focused().line.line(), "b");
        let _ = app.update(Message::View(
            pane,
            ViewEvent::BlockMenu {
                block: ids[1],
                position: Point::ORIGIN,
            },
        ));
        assert!(app.w.menu.is_some_and(|menu| !menu.rerun));
        app.w.menu = None;
        // While a command runs no prompt waits.
        app.notices.clear();
        app.focused_mut().line.reset();
        feed(&mut app, pane, "\r\n\x1b]133;C\x07");
        let _ = app.rerun_block(target(ids[1]));
        assert_eq!(
            app.notices,
            [tr("Run again works when the shell waits for a command.")]
        );
        // Over a full-screen program.
        app.notices.clear();
        feed(&mut app, pane, "\x1b[?1049h");
        let _ = app.rerun_block(target(ids[1]));
        assert_eq!(app.notices, [tr("Close the full-screen program first.")]);
        assert_eq!(app.focused().line.line(), "");
    }

    #[test]
    fn run_again_refuses_a_command_of_several_lines() {
        let mut app = app();
        let pane = app.focused().id;
        let mut text =
            blocks::tests::command_output("for i in 1\r\n> do echo $i; done", "1\r\n", 0);
        text.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
        feed(&mut app, pane, &text);
        let id = blocks::lock(app.focused().session.blocks())
            .iter()
            .next()
            .unwrap()
            .id;
        assert_eq!(
            app.focused().rerun_command(id),
            Err("Only a single-line command can be run again.")
        );
        let _ = app.rerun_block(menu::BlockRef { pane, block: id });
        assert_eq!(
            app.notices,
            [tr("Only a single-line command can be run again.")]
        );
        assert_eq!(app.focused().line.line(), "");
    }

    #[test]
    fn save_output_writes_a_private_file_and_never_overwrites() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::sub("block-save");
        let (mut app, pane, ids) = app_with_failures();
        let out = dir.path().join("out");
        app.settings.recording.folder = out.display().to_string();
        let target = menu::BlockRef {
            pane,
            block: ids[0],
        };
        let (folder, name, text) = app.output_save(target).expect("something to save");
        assert_eq!((folder.as_path(), text.as_str()), (out.as_path(), "out"));
        assert!(name.starts_with("pane-output-") && name.ends_with(".txt"));
        assert!(
            !recorder::is_recording_name(&name),
            "the recordings clean-up leaves it alone"
        );
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let first = write_output(&folder, &name, &text).expect("written");
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "out\n");
        assert_eq!((mode(&first), mode(&out)), (0o600, 0o700));
        // A second save gets a new name; a link in the place of the next one is not followed.
        let second = write_output(&folder, &name, "again").expect("written");
        assert_ne!(second, first);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "out\n");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::write(&elsewhere, "keep").unwrap();
        let stem = name.trim_end_matches(".txt");
        std::os::unix::fs::symlink(&elsewhere, out.join(format!("{stem}-3.txt"))).unwrap();
        let fourth = write_output(&folder, &name, "more").expect("written");
        assert_eq!(fourth, out.join(format!("{stem}-4.txt")));
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "keep");
        // The notices.
        app.block_saved(Ok(first.clone()));
        app.block_saved(Err("permission denied".to_owned()));
        assert_eq!(
            app.notices,
            [
                i18n::fill(
                    tr("Output saved: {path}"),
                    &[("path", &first.display().to_string())]
                ),
                i18n::fill(
                    tr("The output could not be saved: {reason}"),
                    &[("reason", tr("permission denied"))]
                ),
            ]
        );
        // The menu's entry writes in the background.
        assert!(app.save_block_output(target).units() > 0);
        // Without a folder (no home folder in the tests): a notice, nothing to write.
        app.notices.clear();
        app.settings.recording.folder.clear();
        assert!(app.output_save(target).is_none());
        assert_eq!(
            app.notices,
            [tr(
                "No folder for recordings could be found (no home folder)."
            )]
        );
    }
}
