// SPDX-License-Identifier: GPL-3.0-or-later
//! Command blocks in the application (see `blocks.rs`): the blocks guessed without the shell
//! integration, and the glue between the panes and their blocks.

use std::time::Instant;

use alacritty_terminal::term::Term;

use crate::blocks::{self, Estimate};
use crate::{done_notice, userhost, Pane};

/// What a pane keeps about its command blocks besides the blocks themselves.
#[derive(Debug, Default)]
pub(crate) struct PaneBlocks {
    /// A guessed block's command runs (Enter at an unmarked `user@host` prompt): its end is
    /// the next such prompt, so the pane's prompt is followed in a hidden tab too.
    pub(crate) estimating: bool,
}

impl Pane {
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
    use crate::session::PaneId;
    use crate::{App, Message};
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
