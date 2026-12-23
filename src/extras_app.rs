// SPDX-License-Identifier: GPL-3.0-or-later
//! The extras in the application (see `extras.rs`): the short hint of each window, and the
//! glue between the extras' pure helpers and the panes, menus and clipboard.

use std::time::Instant;

use iced::Task;

use crate::i18n::{fill, tr};
use crate::session::PaneId;
use crate::toast::Toast;
use crate::{blocks, cleantext, copyfmt, menu, App, Message};

impl App {
    /// Shows a short hint at the bottom of the window the message is for (replacing one that
    /// is shown).
    pub(crate) fn show_toast(&mut self, text: String) {
        self.w.toast = Some(Toast::new(text, Instant::now()));
    }

    /// Pasted text as it is sent: cleaned up when "Clean up pasted text" is on, with a short
    /// hint saying how many characters were replaced.
    pub(crate) fn clean_pasted(&mut self, text: String) -> String {
        if !self.settings.extras.clean_paste {
            return text;
        }
        let (clean, replaced) = cleantext::clean_paste(&text);
        if replaced > 0 {
            self.show_toast(replaced_hint(replaced));
        }
        clean
    }

    /// Whether selected text also goes to the clipboard: "Copy on select", or the PuTTY mode.
    pub(crate) fn copy_on_select(&self) -> bool {
        self.settings.terminal.copy_on_select || self.settings.extras.putty_mode
    }

    /// Whether copies leave out the prompts of command blocks ("Copy without prompts").
    pub(crate) fn strip_prompts(&self) -> bool {
        self.settings.extras.copy_without_prompt
    }

    /// The copy entries the extras add to the pane and block menus (`None`: none of them is on).
    pub(crate) fn menu_copy_extras(&self) -> Option<menu::CopyExtras> {
        let extras = &self.settings.extras;
        (extras.copy_markdown || extras.copy_without_prompt).then_some(menu::CopyExtras {
            markdown: extras.copy_markdown,
            whole_block: extras.copy_without_prompt,
        })
    }

    /// "Copy as Markdown": the pane's selection (copied as usual) in a code block.
    pub(crate) fn copy_markdown(&self, pane: PaneId) -> Task<Message> {
        let text = self
            .pane_by_id(pane)
            .and_then(|pane| pane.session.copy_text(self.strip_prompts()));
        match text {
            Some(text) if !text.trim().is_empty() => {
                iced::clipboard::write(copyfmt::markdown_block(&text, ""))
            }
            _ => Task::none(),
        }
    }

    /// "Copy command and output" (without the prompt), or the same as a Markdown block.
    pub(crate) fn copy_block(&mut self, markdown: bool, target: menu::BlockRef) -> Task<Message> {
        let Some(pane) = self.pane_by_id(target.pane) else {
            return Task::none();
        };
        let command = pane.session.block_command(target.block).unwrap_or_default();
        let (output, cut) = pane
            .session
            .block_output(target.block, blocks::MAX_TEXT_BYTES)
            .unwrap_or_default();
        if command.is_empty() && output.is_empty() {
            return Task::none();
        }
        if cut {
            self.add_notice(
                tr("The output is larger than 10 MB; only the first 10 MB were copied.").to_owned(),
            );
        }
        iced::clipboard::write(block_text(markdown, &command, &output))
    }

    /// Takes away the hints that are over.
    pub(crate) fn expire_toasts(&mut self, now: Instant) {
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            if win.toast.as_ref().is_some_and(|toast| !toast.shown_at(now)) {
                win.toast = None;
            }
        }
    }
}

/// A command block as copied: the command, then its output; or both as a Markdown block.
fn block_text(markdown: bool, command: &str, output: &str) -> String {
    if markdown {
        copyfmt::console_block(command, output)
    } else if output.is_empty() {
        command.to_owned()
    } else {
        format!("{command}\n{output}")
    }
}

/// "3 characters replaced while pasting".
fn replaced_hint(count: usize) -> String {
    if count == 1 {
        tr("1 character replaced while pasting").to_owned()
    } else {
        fill(
            tr("{n} characters replaced while pasting"),
            &[("n", &count.to_string())],
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::toast::SHOW_FOR;
    use crate::{App, Message};
    use alacritty_terminal::tty::Shell;

    fn test_app() -> App {
        App::with_shell(Some(Shell::new("/bin/sh".to_owned(), Vec::new()))).0
    }

    #[test]
    fn a_hint_shows_and_goes_by_itself_or_by_a_click() {
        let mut app = test_app();
        app.show_toast("hello".into());
        assert_eq!(app.w.toast.as_ref().map(|t| t.text.as_str()), Some("hello"));
        let _ = app.update(Message::ToastTick);
        assert!(app.w.toast.is_some(), "still shown");
        app.expire_toasts(std::time::Instant::now() + SHOW_FOR + Duration::from_millis(1));
        assert!(app.w.toast.is_none());
        app.show_toast("again".into());
        let _ = app.update(Message::ToastDismiss);
        assert!(app.w.toast.is_none());
    }

    #[test]
    fn pasted_text_is_cleaned_before_the_live_guard_looks_at_it() {
        let mut app = test_app();
        let id = app.focused().id;
        {
            let pane = app.pane_mut(id).expect("pane");
            pane.live = true;
            pane.host = Some("db-live-01".into());
        }
        // Off: the zero-width space hides the command from the guard, and nothing is said.
        // (Only complete lines are checked: the guard looks at what Enter would run.)
        let hidden = "rm\u{200B} -rf /tmp/patina-clean-none\n".to_owned();
        let _ = app.paste_with(id, hidden.clone(), None);
        assert!(app.w.pending_run.is_none());
        assert!(app.w.toast.is_none());
        // On: cleaned first, so the guard asks, and the hint counts the character.
        app.settings.extras.clean_paste = true;
        let _ = app.paste_with(id, hidden.clone(), None);
        assert!(
            app.w.pending_run.is_some(),
            "the guard sees the cleaned text"
        );
        assert_eq!(
            app.w.toast.as_ref().map(|t| t.text.as_str()),
            Some("1 character replaced while pasting")
        );
        app.w.pending_run = None;
        app.w.toast = None;
        // A snippet is the user's own text: never cleaned.
        let _ = app.paste_with(id, "\u{200B}".to_owned(), Some(false));
        assert!(app.w.toast.is_none());
        assert_eq!(app.clean_pasted("plain".into()), "plain");
        assert!(app.w.toast.is_none(), "nothing replaced, nothing said");
        assert_eq!(
            super::replaced_hint(3),
            "3 characters replaced while pasting"
        );
    }

    fn quiet_app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    #[test]
    fn copies_leave_out_prompts_only_with_the_extra() {
        let mut app = quiet_app();
        let session = &app.focused().session;
        for (command, output) in [("echo a", "a\r\n"), ("echo b", "b\r\n")] {
            crate::blocks::tests::feed_session(
                session,
                &crate::blocks::tests::command_output(command, output, 0),
            );
        }
        session.select_all();
        // (Everything is selected: the empty rows below come along, as in any copy.)
        let plain = app.focused().session.copy_text(app.strip_prompts());
        assert_eq!(
            plain.as_deref().map(str::trim_end),
            Some("$ echo a\na\n$ echo b\nb")
        );
        app.settings.extras.copy_without_prompt = true;
        let stripped = app.focused().session.copy_text(app.strip_prompts());
        assert_eq!(
            stripped.as_deref().map(str::trim_end),
            Some("echo a\na\necho b\nb")
        );
    }

    #[test]
    fn the_menus_offer_the_copy_extras_only_when_switched_on() {
        let mut app = quiet_app();
        assert_eq!(app.menu_copy_extras(), None);
        app.settings.extras.copy_markdown = true;
        let copy = app.menu_copy_extras().expect("on");
        assert!(copy.markdown && !copy.whole_block);
        let id = app.focused().id;
        let block = crate::menu::BlockRef { pane: id, block: 1 };
        let state = |can_copy, block, copy| crate::menu::State {
            position: iced::Point::ORIGIN,
            can_copy,
            broadcast: None,
            recording: None,
            block,
            block_only: false,
            copy_extras: copy,
        };
        let labels = |state: &crate::menu::State| -> Vec<&'static str> {
            crate::menu::extras(state).iter().map(|e| e.label).collect()
        };
        // Off: nothing new.
        assert!(labels(&state(true, None, None)).is_empty());
        // The selection as Markdown, only with something to copy.
        assert_eq!(
            labels(&state(true, None, Some((id, copy)))),
            ["Copy as Markdown"]
        );
        assert!(labels(&state(false, None, Some((id, copy)))).is_empty());
        // Over a block: its own entries.
        let both = crate::menu::CopyExtras {
            markdown: true,
            whole_block: true,
        };
        assert_eq!(
            labels(&state(true, Some(block), Some((id, both)))),
            [
                "Copy command",
                "Copy output",
                "Copy command and output",
                "Copy as Markdown",
                "Select output"
            ]
        );
    }

    #[test]
    fn a_block_is_copied_with_its_output_or_as_markdown() {
        assert_eq!(super::block_text(false, "echo hi", "hi"), "echo hi\nhi");
        assert_eq!(super::block_text(false, "true", ""), "true");
        assert_eq!(
            super::block_text(true, "echo hi", "hi"),
            "```console\n$ echo hi\nhi\n```"
        );
    }
}
