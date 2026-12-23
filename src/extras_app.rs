// SPDX-License-Identifier: GPL-3.0-or-later
//! The extras in the application (see `extras.rs`): the short hint of each window, and the
//! glue between the extras' pure helpers and the panes, menus and clipboard.

use std::time::Instant;

use iced::Task;

use crate::i18n::{fill, tr};
use crate::session::PaneId;
use crate::toast::Toast;
use crate::{blocks, cleantext, copyfmt, group, hosts, menu, App, Message};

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

    /// The host names of the group of the tab at `index` (all its tabs in this window; groups
    /// never span windows), for "Copy host names" (see `group::host_list`).
    pub(crate) fn group_hosts(&self, index: usize) -> Vec<String> {
        let Some(group) = self.w.tabs.get(index).and_then(|tab| tab.group.as_ref()) else {
            return Vec::new();
        };
        let items: Vec<_> = self
            .w
            .tabs
            .iter()
            .filter(|tab| tab.group.as_ref().is_some_and(|tag| tag.id == group.id))
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .filter_map(|pane| {
                let host = pane
                    .launch
                    .as_ref()
                    .map(|launch| launch.host.as_str())
                    .or(pane.host.as_deref())?;
                Some((pane.id, host, pane.broadcast_excluded))
            })
            .collect();
        group::host_list(&items)
    }

    /// "Copy host names": the group's host names, one per line, to the clipboard.
    pub(crate) fn copy_group_hosts(&mut self, index: usize) -> Task<Message> {
        let names = self.group_hosts(index);
        if names.is_empty() {
            self.show_toast(tr("No host names to copy").to_owned());
            return Task::none();
        }
        self.show_toast(fill(
            tr("Host names copied: {n}"),
            &[("n", &names.len().to_string())],
        ));
        iced::clipboard::write(names.join("\n"))
    }

    /// Ctrl+click on a host in a pane's output: the quick connect opens with it typed in. It
    /// never connects by itself; the user presses Enter there. The target came from program
    /// output, so it is checked again like every typed host.
    pub(crate) fn open_host_link(&mut self, target: &str) -> Task<Message> {
        if !self.settings.extras.ctrl_click_hosts || !host_target_ok(target) {
            return Task::none();
        }
        self.open_picker(Some(target.to_owned()))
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

/// Whether a clicked host is `host` or `user@host` with names ssh may get.
fn host_target_ok(target: &str) -> bool {
    let (user, host) = match target.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, target),
    };
    hosts::validate_host(host) && user.is_none_or(hosts::validate_user)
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

    #[test]
    fn a_tab_is_named_after_its_ssh_host_while_nobody_named_it() {
        let mut app = test_app();
        let id = app.focused().id;
        app.pane_mut(id).expect("pane").title = "user@laptop: ~".into();
        let label = |app: &App| App::tab_label(app.tab(), app.settings.extras.tab_name_from_host);
        // Nothing connected: the shell title, with or without the extra.
        app.settings.extras.tab_name_from_host = true;
        assert_eq!(label(&app), "user@laptop: ~");
        assert!(app.housekeeping_wanted(), "connections are followed");
        // An ssh in the foreground names the tab only with the extra.
        app.pane_mut(id).expect("pane").connection = Some(crate::picker::Seen {
            host: "web01.example.org".into(),
            user: Some("root".into()),
            connect: crate::hosts::Connect::Ssh,
        });
        assert_eq!(label(&app), "web01.example.org");
        app.settings.extras.tab_name_from_host = false;
        assert_eq!(label(&app), "user@laptop: ~");
        app.settings.extras.tab_name_from_host = true;
        // The ssh ended: back to the shell title (worked out each time, never stored).
        app.pane_mut(id).expect("pane").connection = None;
        assert_eq!(label(&app), "user@laptop: ~");
        // A pane opened for a host counts too.
        app.pane_mut(id).expect("pane").host = Some("db02".into());
        assert_eq!(label(&app), "db02");
        // A name given to the pane or the tab always wins.
        app.pane_mut(id).expect("pane").name = Some("my pane".into());
        assert_eq!(label(&app), "my pane");
        app.pane_mut(id).expect("pane").name = None;
        app.tab_mut().name = Some("my tab".into());
        assert_eq!(label(&app), "my tab");
    }

    #[test]
    fn a_clicked_host_only_fills_the_quick_connect() {
        let mut app = test_app();
        let panes = app.w.tabs.iter().map(|tab| tab.panes.len()).sum::<usize>();
        // Off: nothing happens.
        let _ = app.open_host_link("web01.example.com");
        assert!(app.w.picker.is_none());
        app.settings.extras.ctrl_click_hosts = true;
        // Not a host ssh may get: nothing happens.
        for bad in [
            "-oProxyCommand=x",
            "a b",
            "user@",
            "@host",
            "x;y.example.com",
            "",
        ] {
            let _ = app.open_host_link(bad);
            assert!(app.w.picker.is_none(), "{bad}");
        }
        let _ = app.open_host_link("root@web01.example.com");
        let picker = app.w.picker.as_ref().expect("the quick connect is open");
        assert_eq!(picker.query, "root@web01.example.com");
        assert!(picker.has_typed_row(), "\"Connect to …\" is offered");
        // Even a single known match after loading does not connect by itself.
        let id = picker.load_id;
        let known = crate::hosts::Host {
            name: "web01.example.com".into(),
            user: Some("root".into()),
            source: crate::hosts::SourceId::List("work".into()),
            connect: crate::hosts::Connect::Ssh,
        };
        let _ = app.update(Message::Picker(crate::picker::Msg::Loaded(
            id,
            Ok((vec![known], Vec::new())),
        )));
        assert!(app.w.picker.is_some(), "still open, waiting for Enter");
        assert_eq!(
            app.w.tabs.iter().map(|tab| tab.panes.len()).sum::<usize>(),
            panes,
            "nothing connected"
        );
        // A second click replaces the query.
        let _ = app.open_host_link("10.0.0.1");
        assert_eq!(app.w.picker.as_ref().unwrap().query, "10.0.0.1");
        assert!(super::host_target_ok("fe80::1%eth0"));
        assert!(!super::host_target_ok("a@b@c"));
    }
}
