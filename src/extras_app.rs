// SPDX-License-Identifier: GPL-3.0-or-later
//! The extras in the application (see `extras.rs`): the short hint of each window, and the
//! glue between the extras' pure helpers and the panes, menus and clipboard.

use std::time::{Duration, Instant};

use iced::Task;

use crate::clock::ClockZone;
use crate::extras::Extras;
use crate::i18n::{fill, tr};
use crate::session::PaneId;
use crate::toast::Toast;
use crate::{blocks, cleantext, copyfmt, hosts, menu, progress, ticker};
use crate::{App, Message, Pane, Tab};

/// How long the visual bell lights a pane up.
pub(crate) const BELL_FLASH: Duration = Duration::from_millis(150);

/// A pane lights up at most once in this time, however often the bell rings (it never
/// flashes more than three times a second, the limit for people sensitive to flashing).
pub(crate) const BELL_COOLDOWN: Duration = Duration::from_secs(1);

/// How long the pointer rests on a pane before it gets the focus ("Focus follows the mouse").
pub(crate) const FOCUS_FOLLOW_DELAY: Duration = Duration::from_millis(150);

/// Progress not updated for this long is taken away (the program that reported it ended
/// without saying so).
pub(crate) const PROGRESS_STALE: Duration = Duration::from_secs(15 * 60);

/// Whether the visual bell lights `pane` up at `now`.
pub(crate) fn flashing(pane: &Pane, now: Instant) -> bool {
    pane.bell_at
        .is_some_and(|at| now.saturating_duration_since(at) < BELL_FLASH)
}

/// How much a pane's text is dimmed: only an inactive pane of a tab with `several`.
pub(crate) fn pane_dim(extras: &Extras, several: bool, focused: bool) -> f32 {
    if several && !focused {
        extras.dim_amount()
    } else {
        0.0
    }
}

/// Ticks while a pane lights up for the bell.
pub(crate) fn bell_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(Duration::from_millis(50), || Message::BellTick)
}

/// Ticks while the pointer rests on a pane that may get the focus.
pub(crate) fn focus_follow_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(Duration::from_millis(50), || Message::FocusFollowTick)
}

/// Ticks while a selection is dragged past the edge of a pane (the history scrolls).
pub(crate) fn select_scroll_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(Duration::from_millis(60), || Message::SelectScrollTick)
}

impl App {
    /// One step of the history scrolling of a selection that is dragged past the edge of a pane.
    pub(crate) fn select_scroll_step(&mut self) {
        let Some((id, lines, column, side)) = self.w.select_scroll else {
            return;
        };
        match self.any_pane(id) {
            Some(pane) => {
                pane.session.drag_scroll(lines, column, side);
                pane.cache.clear();
            }
            None => self.w.select_scroll = None,
        }
    }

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
                self.copy_to_clipboard(copyfmt::markdown_block(&text, ""))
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
        self.copy_to_clipboard(block_text(markdown, &command, &output))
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

    /// The settings changed: the extras that were switched off leave nothing behind, and the
    /// panes are drawn again where the look changed.
    pub(crate) fn apply_extras(&mut self, old: &Extras, old_clock: ClockZone) {
        let new = &self.settings.extras;
        let stamps = |extras: &Extras, clock: ClockZone| extras.block_timestamps.then_some(clock);
        if old.dim_amount() != new.dim_amount()
            || stamps(old, old_clock) != stamps(new, self.settings.meter.clock)
        {
            self.clear_pane_caches();
        }
        let (bell, follow, progress) = (new.visual_bell, new.focus_follows_mouse, new.tab_progress);
        let (zoom, global) = (new.pane_zoom, self.metrics);
        for win in self.windows_mut() {
            if !follow {
                win.hover_focus = None;
            }
            for tab in &mut win.tabs {
                if !bell {
                    tab.bell = false;
                }
                for (_, pane) in tab.panes.iter_mut() {
                    if !bell {
                        pane.bell_at = None;
                    }
                    if !progress {
                        pane.progress = None;
                    }
                    if !zoom && pane.zoom != 0 {
                        pane.reset_zoom(global);
                    }
                }
            }
        }
    }

    /// The bell rang in a pane: with "Visual bell" it lights up (at most once a second) and
    /// its tab is marked while it is in the background. Never a sound.
    pub(crate) fn ring_bell(&mut self, index: usize, handle: PaneId) {
        let on = self.settings.extras.visual_bell;
        let shown = index == self.w.active;
        let Some(tab) = self.w.tabs.get_mut(index) else {
            return;
        };
        let Some(pane) = tab.panes.get_mut(handle) else {
            return;
        };
        pane.session.bell_handled();
        if !on {
            return;
        }
        if !shown {
            tab.bell = true;
        }
        let now = Instant::now();
        if pane
            .bell_at
            .is_some_and(|at| now.saturating_duration_since(at) < BELL_COOLDOWN)
        {
            return;
        }
        pane.bell_at = Some(now);
    }

    /// Whether a pane of any window lights up for the bell at `now`.
    pub(crate) fn bell_flashing(&self, now: Instant) -> bool {
        self.windows()
            .flat_map(|win| &win.tabs)
            .any(|tab| tab.panes.iter().any(|(_, pane)| flashing(pane, now)))
    }

    /// What the tab shows of its panes' progress (`None`: nothing, or the extra is off).
    pub(crate) fn tab_progress(&self, tab: &Tab) -> Option<progress::Progress> {
        if !self.settings.extras.tab_progress {
            return None;
        }
        progress::of_tab(
            tab.panes
                .iter()
                .filter(|(_, pane)| pane.status.is_running())
                .filter_map(|(_, pane)| pane.progress.map(|(progress, _)| progress)),
        )
    }

    /// Whether some pane shows progress (the housekeeping takes it away when it goes stale).
    pub(crate) fn progress_shown(&self) -> bool {
        self.windows()
            .flat_map(|win| &win.tabs)
            .any(|tab| tab.panes.iter().any(|(_, pane)| pane.progress.is_some()))
    }

    /// The command in a pane finished: its progress is over.
    pub(crate) fn progress_ended(&mut self, id: PaneId) {
        if let Some(pane) = self.pane_mut(id) {
            pane.end_progress();
        }
    }

    /// Takes away progress that was not updated for `PROGRESS_STALE`.
    pub(crate) fn expire_progress(&mut self, now: Instant) {
        for win in self.windows_mut() {
            for tab in &mut win.tabs {
                for (_, pane) in tab.panes.iter_mut() {
                    if pane
                        .progress
                        .is_some_and(|(_, at)| now.saturating_duration_since(at) >= PROGRESS_STALE)
                    {
                        pane.end_progress();
                    }
                }
            }
        }
    }

    /// The pointer came into a pane ("Focus follows the mouse"): it gets the focus once the
    /// pointer rested there a moment, unless something else has the mouse or the keyboard
    /// (a drag, a menu, a dialog, a field being typed in).
    pub(crate) fn pointer_entered(&mut self, id: PaneId) {
        if !self.settings.extras.focus_follows_mouse {
            return;
        }
        let wanted = self.locate(id).is_some_and(|(index, handle)| {
            index == self.w.active
                && (handle != self.tab().focus() || self.w.sidebar.focused)
                && !self.focus_follow_blocked()
        });
        // Coming back into the focused pane (or a blocked one) cancels a pending switch.
        self.w.hover_focus = wanted.then(|| (id, Instant::now()));
    }

    /// Whether moving the focus with the pointer would get in the way right now.
    fn focus_follow_blocked(&self) -> bool {
        let w = &self.w;
        let focused = self.focused();
        !w.focused
            || w.selecting
            || w.tab_drag.is_some()
            || w.pane_drag.is_some()
            || w.menu.is_some()
            || w.profile_menu.is_some()
            || w.tab_menu.is_some()
            || w.tab_rename.is_some()
            || w.picker.is_some()
            || w.palette.is_some()
            || w.all_search.is_some()
            || w.meter_card
            || w.input_line_focused
            || focused.search.is_some()
            || focused.rename.is_some()
            || self.dialog_open()
    }

    /// The pointer rested on a pane long enough: it gets the focus (in the shown tab only;
    /// the tab and the window stay as they are). The ticks are for the current window: the
    /// pointer is in no other.
    pub(crate) fn follow_focus_tick(&mut self, now: Instant) {
        for win in &mut self.parked {
            win.hover_focus = None;
        }
        let Some((id, at)) = self.w.hover_focus else {
            return;
        };
        if now.saturating_duration_since(at) < FOCUS_FOLLOW_DELAY {
            return;
        }
        self.w.hover_focus = None;
        if self.focus_follow_blocked() {
            return;
        }
        if let Some((index, handle)) = self.locate(id) {
            if index == self.w.active {
                self.set_focus(handle);
                // The keyboard goes with the pointer: out of a dock panel into the pane.
                self.w.sidebar.focused = false;
            }
        }
    }

    /// Ctrl+mouse wheel over a pane ("Zoom panes with Ctrl+mouse wheel"): its text grows or
    /// shrinks by `steps` points, its neighbours stay as they are.
    pub(crate) fn zoom_pane(&mut self, id: PaneId, steps: i32) {
        if !self.settings.extras.pane_zoom || steps == 0 {
            return;
        }
        let global = self.metrics;
        let Some((index, handle)) = self.locate(id) else {
            return;
        };
        let fx = &self.fx;
        let Some(pane) = self.w.tabs[index].panes.get_mut(handle) else {
            return;
        };
        // tmux decides the size of a tmux pane.
        if pane.tmux.is_some() {
            return;
        }
        let (zoom, own) = pane_zoom_metrics(fx, global.font_size, i32::from(pane.zoom) + steps);
        if zoom == pane.zoom {
            return;
        }
        let before = pane.metrics(global);
        (pane.zoom, pane.own_metrics) = (zoom, own);
        pane.apply_metrics(before, pane.metrics(global));
        let size = global.font_size + f32::from(zoom);
        self.show_toast(fill(
            tr("Pane zoom: {size} pt"),
            &[(
                "size",
                &crate::i18n::decimal(format!("{}", (size * 10.0).round() / 10.0)),
            )],
        ));
    }

    /// "Reset pane zoom": the pane goes back to the window's text size.
    pub(crate) fn reset_pane_zoom(&mut self, id: PaneId) {
        let global = self.metrics;
        if let Some(pane) = self.pane_mut(id).filter(|pane| pane.zoom != 0) {
            pane.reset_zoom(global);
        }
    }

    /// For each tab at `indices` of the acting window: the programs other than the shell that
    /// run in its panes (nothing while "Ask before closing running programs" is off). Read
    /// from `/proc` when something is about to close, never on a timer.
    pub(crate) fn running_programs(&self, indices: &[usize]) -> Vec<(usize, Vec<String>)> {
        if !self.settings.extras.confirm_close_running {
            return Vec::new();
        }
        indices
            .iter()
            .filter_map(|&index| {
                let tab = self.w.tabs.get(index)?;
                // A tunnel console hides when its tab closes: its ssh runs on.
                let names = tab
                    .panes
                    .iter()
                    .filter(|(_, pane)| !pane.is_tunnel())
                    .filter_map(|(_, pane)| pane.session.foreground_job())
                    .collect();
                Some((index, names))
            })
            .collect()
    }

    /// Takes away the hints that are over.
    pub(crate) fn expire_toasts(&mut self, now: Instant) {
        for win in self.windows_mut() {
            if win.toast.as_ref().is_some_and(|toast| !toast.shown_at(now)) {
                win.toast = None;
            }
        }
    }
}

/// The zoom of a pane `wanted` points away from the window's font size `global`, as far as
/// the font size limits allow, and the cell size for it (`None` at the window's size).
pub(crate) fn pane_zoom_metrics(
    fx: &crate::terminal_settings::Effects,
    global: f32,
    wanted: i32,
) -> (i8, Option<crate::view::CellMetrics>) {
    let wanted = wanted.clamp(-100, 100) as f32;
    let target = crate::config::clamp_font_size(global + wanted);
    let zoom = (target - global).round() as i8;
    (zoom, (zoom != 0).then(|| fx.measure(target)))
}

/// The program names of `running_programs`, each once, in order.
pub(crate) fn program_names(running: &[(usize, Vec<String>)]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in running.iter().flat_map(|(_, names)| names) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

/// Whether a clicked host is `host` or `user@host` with names ssh may get.
pub(crate) fn host_target_ok(target: &str) -> bool {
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

impl Pane {
    /// The pane goes back to the window's text size `global` (its own zoom is dropped).
    fn reset_zoom(&mut self, global: crate::view::CellMetrics) {
        let before = self.metrics(global);
        (self.zoom, self.own_metrics) = (0, None);
        self.apply_metrics(before, global);
    }

    /// Its progress is over.
    fn end_progress(&mut self) {
        self.progress = None;
        self.session.clear_progress();
    }
}

/// "3 characters replaced while pasting".
fn replaced_hint(count: usize) -> String {
    crate::i18n::count_text(
        count,
        "1 character replaced while pasting",
        "{count} characters replaced while pasting",
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::session::Shell;
    use crate::toast::SHOW_FOR;
    use crate::{App, Message};

    #[test]
    fn a_hint_shows_and_goes_by_itself_or_by_a_click() {
        let mut app = crate::test_env::app();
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
        let mut app = crate::test_env::app();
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
            can_copy,
            block,
            copy_extras: copy,
            block_output: true,
            ..crate::menu::State::at(iced::Point::ORIGIN)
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
                "Copy block as evidence",
                "Add to case",
                "Select output",
                "Save output to a file",
                "Find IOCs in output",
                "Mark for comparison",
                "Create rule from this block"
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
        let mut app = crate::test_env::app();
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
        let mut app = crate::test_env::app();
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

    /// An app with a real `/bin/sh` and its recordings below `dir`.
    fn shell_app(dir: &std::path::Path) -> App {
        let mut app = crate::test_env::app();
        app.recording_env = crate::recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        app
    }

    /// Types `sleep 30` into the pane and waits until it runs in the foreground.
    fn run_sleep(app: &App, id: crate::session::PaneId) {
        let session = &app.pane_by_id(id).expect("pane").session;
        // Generous deadlines: a loaded machine is slow, never wrong.
        let wait = |what: &str, ready: &dyn Fn() -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while !ready() {
                assert!(std::time::Instant::now() < end, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        // Wait for the shell first, so the line is not typed into nothing.
        wait("the shell", &|| session.foreground_command().is_some());
        session.write(b"sleep 30\n".as_slice());
        // The job reads "sh" for a moment after the fork, before the exec.
        wait("sleep in the foreground", &|| {
            session.foreground_job().as_deref() == Some("sleep")
        });
    }

    fn pane_count(app: &App) -> usize {
        app.tab().panes.len()
    }

    #[test]
    fn closing_a_running_program_asks_once_and_cancel_keeps_the_pane_and_its_recording() {
        use crate::tabmenu::{CloseMsg, CloseWhy, RunScope};
        let dir = crate::test_dir::TempDir::sub("close-running");
        let mut app = shell_app(&dir);
        app.split_focused(crate::pages::Axis::Vertical);
        assert_eq!(pane_count(&app), 2);
        let id = app.focused().id;
        // Off: an idle shell and a running program both close at once.
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        assert_eq!(pane_count(&app), 1);
        app.split_focused(crate::pages::Axis::Vertical);
        app.settings.extras.confirm_close_running = true;
        // On, idle shell: no question.
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        assert_eq!(pane_count(&app), 1);
        assert!(app.w.pending_close.is_none());
        // On, `sleep` runs in a pane that records: the question names it.
        app.split_focused(crate::pages::Axis::Vertical);
        let id2 = app.focused().id;
        assert_ne!(id, id2);
        let _ = app.toggle_recording(id2);
        assert!(app.focused().session.is_recording());
        run_sleep(&app, id2);
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        let pending = app.w.pending_close.clone().expect("asked");
        assert_eq!(
            pending.why,
            CloseWhy::Running(RunScope::Pane("sleep".into()))
        );
        assert_eq!(pending.pane, Some(id2));
        // Cancel keeps the pane, and its recording goes on.
        let _ = app.update(Message::CloseConfirm(CloseMsg::Cancel));
        assert_eq!(pane_count(&app), 2);
        assert!(app.pane_by_id(id2).unwrap().session.is_recording());
        // Close closes it.
        let _ = app.close_pane(handle);
        let _ = app.update(Message::CloseConfirm(CloseMsg::Confirm));
        assert_eq!(pane_count(&app), 1);
        assert!(app.pane_by_id(id2).is_none());
    }

    #[test]
    fn a_protected_tab_with_a_running_program_asks_one_question_and_cancel_keeps_the_recording() {
        use crate::tabmenu::{CloseMsg, CloseWhy, RunScope};
        let dir = crate::test_dir::TempDir::sub("close-protected");
        let mut app = shell_app(&dir);
        app.new_tab();
        let id = app.focused().id;
        let tab = app.tab().id;
        app.tab_mut().protected = true;
        let _ = app.toggle_recording(id);
        // The last pane of a protected tab (the extra is off): the recording survives Cancel.
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        assert!(matches!(
            app.w.pending_close.as_ref().map(|p| &p.why),
            Some(CloseWhy::Tab(_))
        ));
        let _ = app.update(Message::CloseConfirm(CloseMsg::Cancel));
        assert!(app.tab_index(tab).is_some());
        assert!(
            app.pane_by_id(id).unwrap().session.is_recording(),
            "Cancel keeps the recording"
        );
        // With the extra and a running program: still one question, naming the program.
        app.settings.extras.confirm_close_running = true;
        run_sleep(&app, id);
        let _ = app.close_tabs_checked(vec![tab]);
        let pending = app.w.pending_close.clone().expect("asked");
        assert!(matches!(pending.why, CloseWhy::Tab(_)));
        assert_eq!(pending.running, ["sleep"]);
        let _ = app.update(Message::CloseConfirm(CloseMsg::Cancel));
        // Not protected: the running program alone asks.
        app.tab_mut().protected = false;
        let _ = app.close_tabs_checked(vec![tab]);
        let pending = app.w.pending_close.clone().expect("asked");
        assert!(matches!(pending.why, CloseWhy::Running(RunScope::Tab(_))));
        let _ = app.update(Message::CloseConfirm(CloseMsg::Cancel));
        // Closing the others: the count of tabs with programs.
        let first = app.w.tabs[0].id;
        let _ = app.close_tabs_checked(vec![first, tab]);
        let pending = app.w.pending_close.clone().expect("asked");
        assert_eq!(pending.why, CloseWhy::Running(RunScope::Tabs(1)));
        let _ = app.update(Message::CloseConfirm(CloseMsg::Cancel));
        // The window.
        let _ = app.request_close_window();
        let pending = app.w.pending_close.clone().expect("asked");
        assert_eq!(pending.why, CloseWhy::Running(RunScope::Window));
        assert_eq!(pending.running, ["sleep"]);
        let _ = app.update(Message::CloseConfirm(CloseMsg::Cancel));
        // Confirm closes the tab.
        let _ = app.close_tabs_checked(vec![tab]);
        let _ = app.update(Message::CloseConfirm(CloseMsg::Confirm));
        assert!(app.tab_index(tab).is_none());
    }

    #[test]
    fn confirming_the_pane_question_still_asks_for_a_protected_tab_whose_other_pane_ended() {
        use crate::tabmenu::{CloseMsg, CloseWhy, RunScope};
        use crate::TermEvent;
        let dir = crate::test_dir::TempDir::sub("close-pane-protected");
        let mut app = shell_app(&dir);
        app.new_tab();
        let tab = app.tab().id;
        app.tab_mut().protected = true;
        app.settings.extras.confirm_close_running = true;
        let other = app.focused().id;
        app.split_focused(crate::pages::Axis::Vertical);
        let id = app.focused().id;
        run_sleep(&app, id);
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        assert_eq!(
            app.w.pending_close.as_ref().map(|p| &p.why),
            Some(&CloseWhy::Running(RunScope::Pane("sleep".to_owned())))
        );
        // The other pane's shell ends while the question is open.
        let _ = app.update(Message::Term(other, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(other, TermEvent::Exit(None)));
        assert_eq!(pane_count(&app), 1);
        // "Close pane" would close the protected tab now: that asks first.
        let _ = app.update(Message::CloseConfirm(CloseMsg::Confirm));
        assert!(app.tab_index(tab).is_some());
        assert!(app.pane_by_id(id).is_some());
        let pending = app.w.pending_close.clone().expect("asked");
        assert!(matches!(pending.why, CloseWhy::Tab(_)));
        assert_eq!(pending.running, ["sleep"]);
        let _ = app.update(Message::CloseConfirm(CloseMsg::Confirm));
        assert!(app.tab_index(tab).is_none());
        // Not protected: Confirm closes the last pane, and with it the tab, at once.
        app.new_tab();
        let tab = app.tab().id;
        let other = app.focused().id;
        app.split_focused(crate::pages::Axis::Vertical);
        let id = app.focused().id;
        run_sleep(&app, id);
        let _ = app.close_pane(app.tab().focus());
        assert!(app.w.pending_close.is_some());
        let _ = app.update(Message::Term(other, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(other, TermEvent::Exit(None)));
        let _ = app.update(Message::CloseConfirm(CloseMsg::Confirm));
        assert!(app.w.pending_close.is_none());
        assert!(app.tab_index(tab).is_none());
    }

    #[test]
    fn the_bell_flashes_at_most_once_a_second_and_marks_a_tab_in_the_background() {
        let mut app = quiet_app();
        let first = (0, app.tab().focus());
        app.new_tab();
        let ring = |app: &mut App, (index, handle)| app.ring_bell(index, handle);
        // Off: nothing.
        ring(&mut app, first);
        assert!(!app.w.tabs[0].bell);
        assert!(!app.bell_flashing(std::time::Instant::now()));
        app.settings.extras.visual_bell = true;
        ring(&mut app, first);
        assert!(app.w.tabs[0].bell, "a tab in the background is marked");
        let pane = app.w.tabs[0].panes.get(first.1).unwrap();
        let at = pane.bell_at.expect("lights up");
        assert!(super::flashing(pane, at));
        assert!(!super::flashing(pane, at + super::BELL_FLASH));
        // A second bell within the second: no new flash.
        ring(&mut app, first);
        assert_eq!(app.w.tabs[0].panes.get(first.1).unwrap().bell_at, Some(at));
        // The shown tab is not marked; showing a marked tab clears its mark.
        let shown = (1, app.tab().focus());
        ring(&mut app, shown);
        assert!(!app.w.tabs[1].bell);
        app.select_tab(0);
        assert!(!app.w.tabs[0].bell);
        // Switching the extra off takes away marks and flashes.
        app.w.tabs[1].bell = true;
        let old = app.settings.extras.clone();
        app.settings.extras.visual_bell = false;
        app.apply_extras(&old, app.settings.meter.clock);
        assert!(!app.w.tabs[1].bell);
        assert!(!app.bell_flashing(std::time::Instant::now()));
    }

    #[test]
    fn progress_shows_in_the_tab_only_with_the_extra_and_ends_with_the_command() {
        use crate::progress::{Progress, State};
        let mut app = quiet_app();
        let id = app.focused().id;
        let now = std::time::Instant::now();
        let progress = Progress {
            state: State::Normal,
            percent: 40,
        };
        app.pane_mut(id).unwrap().progress = Some((progress, now));
        assert_eq!(app.tab_progress(app.tab()), None, "off");
        app.settings.extras.tab_progress = true;
        assert_eq!(app.tab_progress(app.tab()), Some(progress));
        assert!(app.progress_shown() && app.housekeeping_wanted());
        // Stale after a quarter of an hour.
        app.expire_progress(now + super::PROGRESS_STALE - Duration::from_secs(1));
        assert!(app.progress_shown());
        app.expire_progress(now + super::PROGRESS_STALE);
        assert!(!app.progress_shown());
        // The command finished (OSC 133 D).
        app.pane_mut(id).unwrap().progress = Some((progress, now));
        app.progress_ended(id);
        assert_eq!(app.tab_progress(app.tab()), None);
        // Switched off: gone.
        app.pane_mut(id).unwrap().progress = Some((progress, now));
        let old = app.settings.extras.clone();
        app.settings.extras.tab_progress = false;
        app.apply_extras(&old, app.settings.meter.clock);
        assert!(!app.progress_shown());
    }

    #[test]
    fn the_focus_follows_the_pointer_after_a_pause_unless_something_has_the_mouse() {
        use crate::view::ViewEvent;
        let mut app = quiet_app();
        app.split_focused(crate::pages::Axis::Vertical);
        app.split_focused(crate::pages::Axis::Horizontal);
        let ids: Vec<_> = app.tab().panes.iter().map(|(_, pane)| pane.id).collect();
        let focused = |app: &App| app.focused().id;
        let other = |app: &App, n: usize| {
            ids.iter()
                .copied()
                .filter(|id| *id != app.focused().id)
                .nth(n)
                .unwrap()
        };
        let enter = |app: &mut App, id| {
            let _ = app.update(Message::View(id, ViewEvent::PointerEntered));
        };
        let later = |app: &mut App| {
            app.follow_focus_tick(std::time::Instant::now() + super::FOCUS_FOLLOW_DELAY);
        };
        // Off: nothing.
        let a = other(&app, 0);
        enter(&mut app, a);
        later(&mut app);
        assert_ne!(focused(&app), a);
        app.settings.extras.focus_follows_mouse = true;
        // Not before the pause.
        enter(&mut app, a);
        app.follow_focus_tick(std::time::Instant::now());
        assert_ne!(focused(&app), a);
        later(&mut app);
        assert_eq!(focused(&app), a);
        // A then B within the pause: B.
        let (b, c) = (other(&app, 0), other(&app, 1));
        enter(&mut app, b);
        enter(&mut app, c);
        later(&mut app);
        assert_eq!(focused(&app), c);
        // While a selection is dragged, or the search bar of the focused pane is open: no.
        let d = other(&app, 0);
        app.w.selecting = true;
        enter(&mut app, d);
        later(&mut app);
        assert_eq!(focused(&app), c);
        app.w.selecting = false;
        app.focused_mut().search = Some(crate::search::SearchState::new(0));
        enter(&mut app, d);
        later(&mut app);
        assert_eq!(focused(&app), c);
        app.focused_mut().search = None;
        // The pointer left the window: nothing moves.
        enter(&mut app, d);
        let _ = app.update(Message::PointerLeft);
        later(&mut app);
        assert_eq!(focused(&app), c);
    }

    #[test]
    fn a_pane_zooms_on_its_own_and_keeps_its_distance_to_the_window_size() {
        use crate::view::ViewEvent;
        let mut app = quiet_app();
        app.split_focused(crate::pages::Axis::Vertical);
        let ids: Vec<_> = app.tab().panes.iter().map(|(_, pane)| pane.id).collect();
        let area = iced::Size::new(400.0, 400.0);
        for id in &ids {
            let _ = app.update(Message::View(*id, ViewEvent::Resized(area)));
        }
        let lines = |app: &App, id| {
            usize::from(app.pane_by_id(id).unwrap().session.window_size().num_lines)
        };
        let before = lines(&app, ids[0]);
        assert_eq!(before, lines(&app, ids[1]));
        // Off: Ctrl+wheel does nothing.
        let _ = app.update(Message::View(ids[0], ViewEvent::Zoom(3)));
        assert_eq!(lines(&app, ids[0]), before);
        app.settings.extras.pane_zoom = true;
        let _ = app.update(Message::View(ids[0], ViewEvent::Zoom(4)));
        let zoomed = lines(&app, ids[0]);
        assert!(zoomed < before, "{zoomed} < {before}");
        assert_eq!(lines(&app, ids[1]), before, "the neighbour stays");
        assert_eq!(app.pane_by_id(ids[0]).unwrap().zoom, 4);
        assert!(app
            .w
            .toast
            .as_ref()
            .is_some_and(|t| t.text.starts_with("Pane zoom: ")));
        // Zooming far in stops at the largest font size.
        let _ = app.update(Message::View(ids[0], ViewEvent::Zoom(500)));
        let max = crate::config::clamp_font_size(f32::MAX);
        assert_eq!(
            app.metrics.font_size + f32::from(app.pane_by_id(ids[0]).unwrap().zoom),
            max
        );
        app.reset_pane_zoom(ids[0]);
        let _ = app.update(Message::View(ids[0], ViewEvent::Zoom(2)));
        // The window's zoom keeps the pane's distance.
        let zoom = app.pane_by_id(ids[0]).unwrap().zoom;
        let size = app.metrics.font_size;
        app.apply_font_size(size - 2.0);
        assert_eq!(app.pane_by_id(ids[0]).unwrap().zoom, zoom);
        app.apply_font_size(size);
        // Reset from the palette, and switching the extra off resets too.
        app.reset_pane_zoom(ids[0]);
        assert_eq!(lines(&app, ids[0]), before);
        let _ = app.update(Message::View(ids[1], ViewEvent::Zoom(-2)));
        assert!(lines(&app, ids[1]) > before);
        let old = app.settings.extras.clone();
        app.settings.extras.pane_zoom = false;
        app.apply_extras(&old, app.settings.meter.clock);
        assert_eq!(lines(&app, ids[1]), before);
        assert_eq!(app.pane_by_id(ids[1]).unwrap().zoom, 0);
    }

    #[test]
    fn only_inactive_panes_of_a_split_tab_are_dimmed() {
        let mut extras = crate::extras::Extras::default();
        assert_eq!(super::pane_dim(&extras, true, false), 0.0);
        extras.dim_inactive_panes = true;
        assert!(super::pane_dim(&extras, true, false) > 0.0);
        assert_eq!(
            super::pane_dim(&extras, true, true),
            0.0,
            "the focused pane"
        );
        assert_eq!(super::pane_dim(&extras, false, false), 0.0, "a single pane");
    }
}
