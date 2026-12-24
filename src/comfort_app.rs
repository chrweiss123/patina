// SPDX-License-Identifier: GPL-3.0-or-later
//! The comfort features in the application: the shortcut overview (`keyhelp.rs`) and
//! reopening closed tabs and panes (`reopen.rs`). The glue between those pure modules and the
//! panes, the palette and the keys.

use iced::keyboard::Modifiers;
use iced::widget::pane_grid::{self, Axis};
use iced::Task;

use crate::i18n::tr;
use crate::keymap::Action;
use crate::palette_entries::{self, Command, Kind};
use crate::{envpath, keyhelp, palette, reopen, session_state};
use crate::{App, Message, Pane};

impl App {
    /// Whether the shortcut of a comfort action applies now (`shortcut_applies`); `None` for
    /// the other actions. One that does not apply leaves the key to the program as before.
    pub(crate) fn comfort_applies(&self, action: Action) -> Option<bool> {
        match action {
            Action::ShowShortcuts | Action::ReopenClosed => Some(true),
            Action::ToggleBookmark | Action::PrevBookmark | Action::NextBookmark => Some(false),
            _ => None,
        }
    }

    /// Whether a key that the keymap gives to `action` is taken by it (`key_action`): the
    /// overview's F1 stays with a full-screen program (mc, htop and vim have their help there).
    pub(crate) fn comfort_key_applies(&self, action: Action, modifiers: Modifiers) -> bool {
        action != Action::ShowShortcuts
            || !keyhelp::yields_to_programs(modifiers)
            || !self.focused_in_full_screen()
    }

    /// A full-screen program (vim, less, mc) has the focused pane's screen.
    fn focused_in_full_screen(&self) -> bool {
        self.focused()
            .session
            .mode()
            .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
    }

    /// The comfort actions, from a shortcut, the palette or the overview.
    pub(crate) fn run_comfort_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::ShowShortcuts => self.toggle_shortcuts(),
            Action::ReopenClosed => self.reopen(None),
            _ => Task::none(),
        }
    }

    /// The palette commands of the comfort features.
    pub(crate) fn run_comfort_command(&mut self, command: Command) -> Task<Message> {
        match command {
            Command::Reopen(seq) => self.reopen(Some(seq)),
            _ => Task::none(),
        }
    }

    /// What the palette offers of the comfort features.
    pub(crate) fn comfort_info(&self) -> palette_entries::ComfortInfo {
        palette_entries::ComfortInfo {
            closed: self.closed.infos(),
            ..palette_entries::ComfortInfo::default()
        }
    }

    // ---------------------------------------------------------------------------------------
    // Shortcut overview
    // ---------------------------------------------------------------------------------------

    /// Opens the overview of the shortcuts, or closes it when it is open. An open palette
    /// gives way to it.
    fn toggle_shortcuts(&mut self) -> Task<Message> {
        if self
            .w
            .palette
            .as_ref()
            .is_some_and(|state| state.only() == Some(Kind::Shortcut))
        {
            self.w.palette = None;
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.all_search = None;
        self.w.input_line_focused = false;
        let visible =
            palette::visible_rows(iced::Size::new(self.w.window_width, self.w.window_height));
        // In the keymap's order (no "recently used" first): the list is a reference.
        let state = palette::State::open_with_kind(
            keyhelp::entries(&self.keymap),
            &palette::Mru::default(),
            visible,
            Kind::Shortcut,
        );
        let focus = iced::widget::operation::focus(state.input_id.clone());
        self.w.palette = Some(state);
        focus
    }

    // ---------------------------------------------------------------------------------------
    // Reopen closed tabs and panes
    // ---------------------------------------------------------------------------------------

    /// Whether a pane about to be closed is worth remembering (see `reopen::worth_keeping`).
    fn pane_worth_keeping(&self, pane: &Pane) -> bool {
        !self.closed.muted
            && reopen::worth_keeping(
                pane.launch.is_some(),
                pane.launched,
                pane.session.exit().is_some(),
            )
    }

    /// How a closed pane is listed: its name, host, title or folder.
    fn closed_pane_label(pane: &Pane) -> String {
        pane.name
            .clone()
            .or_else(|| pane.host.clone())
            .or_else(|| (!pane.title.is_empty()).then(|| pane.title.clone()))
            .or_else(|| {
                pane.session
                    .working_directory()
                    .and_then(|dir| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
            })
            .unwrap_or_else(|| tr("Pane").to_owned())
    }

    /// Remembers pane `handle` of tab `index` right before the user closes it (its folder is
    /// read while its shell still runs).
    pub(crate) fn remember_pane(&mut self, index: usize, handle: pane_grid::Pane) {
        let Some(pane) = self.w.tabs.get(index).and_then(|tab| tab.panes.get(handle)) else {
            return;
        };
        if !self.pane_worth_keeping(pane) {
            return;
        }
        let label = Self::closed_pane_label(pane);
        let snap = Self::pane_snap(pane);
        self.closed.push(reopen::What::Pane(snap), label);
    }

    /// Remembers tab `index` right before it is closed, if a pane of it is worth it. Like a
    /// copy of a tab it leaves its host group (and the group's "name (1/2)").
    pub(crate) fn remember_tab(&mut self, index: usize) {
        let Some(tab) = self.w.tabs.get(index) else {
            return;
        };
        if !tab
            .panes
            .iter()
            .any(|(_, pane)| self.pane_worth_keeping(pane))
        {
            return;
        }
        let mut snap = Self::tab_snap(tab);
        if snap.group.take().is_some() {
            snap.title = None;
        }
        let label = Self::tab_label(tab, self.settings.extras.tab_name_from_host);
        self.closed.push(reopen::What::Tab(snap), label);
    }

    /// Closes a pane whose process ended by itself: it is not offered to be reopened.
    pub(crate) fn close_ended_pane(
        &mut self,
        index: usize,
        handle: pane_grid::Pane,
    ) -> Task<Message> {
        self.closed.muted = true;
        let task = self.close_pane_at(index, handle);
        self.closed.muted = false;
        task
    }

    /// Opens the closed tab or pane `seq` again (`None`: the most recent one). A tab comes back
    /// at the end (pinned ones among the pinned) and is shown; a pane is split beside the
    /// focused one. Host panes come back disconnected.
    fn reopen(&mut self, seq: Option<u64>) -> Task<Message> {
        let closed = match seq {
            Some(seq) => self.closed.take(seq),
            None => self.closed.take_newest(),
        };
        let Some(closed) = closed else {
            self.show_toast(tr("Nothing to reopen.").to_owned());
            return Task::none();
        };
        let opened = match closed.what {
            reopen::What::Tab(tab) => self.reopen_tab(tab),
            reopen::What::Pane(pane) => self.reopen_pane(pane),
        };
        if opened {
            log::info!("a closed tab or pane was opened again");
        } else {
            self.add_notice(tr("The closed tab or pane could not be opened again.").to_owned());
        }
        Task::none()
    }

    fn reopen_tab(&mut self, tab: session_state::TabSnap) -> bool {
        let Some((first, _)) = self.append_snapshot(&session_state::Snapshot::new(0, vec![tab]))
        else {
            return false;
        };
        let id = self.w.tabs[first].id;
        self.pinned_first();
        if let Some(index) = self.tab_index(id) {
            self.select_tab(index);
        }
        true
    }

    fn reopen_pane(&mut self, leaf: session_state::PaneSnap) -> bool {
        let size = crate::grid_size_of(&self.focused().session);
        let Some(pane) = self.spawn_from_snap(size, leaf, envpath::home()) else {
            return false;
        };
        self.split_in(Axis::Vertical, pane);
        true
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::pane_grid;

    use crate::keymap::Action;
    use crate::palette_entries::{Command, Kind};
    use crate::session_state::TabColor;
    use crate::{App, Message};

    fn app() -> App {
        crate::test_env::app()
    }

    fn press(app: &mut App, key: Key, modified: Key, modifiers: Modifiers) {
        let _ = app.update(Message::Key(iced::keyboard::Event::KeyPressed {
            key,
            modified_key: modified,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }));
    }

    fn overview_open(app: &App) -> bool {
        app.w
            .palette
            .as_ref()
            .is_some_and(|state| state.only() == Some(Kind::Shortcut))
    }

    #[test]
    fn f1_and_ctrl_shift_question_mark_open_the_overview() {
        let mut app = app();
        let f1 = || Key::Named(Named::F1);
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(overview_open(&app));
        let state = app.w.palette.as_ref().unwrap();
        assert!((0..20).all(|i| state
            .entry_at(i)
            .is_none_or(|entry| entry.kind == Kind::Shortcut)));
        // F1 again closes it.
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(app.w.palette.is_none());
        // Ctrl+Shift+? on a US ("/") and a German ("ß") keyboard.
        let cs = Modifiers::CTRL | Modifiers::SHIFT;
        for base in ["/", "ß"] {
            press(
                &mut app,
                Key::Character(base.into()),
                Key::Character("?".into()),
                cs,
            );
            assert!(overview_open(&app), "{base}");
            app.w.palette = None;
        }
        // The full palette gives way to the overview.
        let _ = app.run_action(Action::CommandPalette);
        assert!(app.w.palette.is_some() && !overview_open(&app));
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(overview_open(&app));
        app.w.palette = None;
        // A full-screen program keeps F1; Ctrl+Shift+? still opens the overview.
        crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1049h");
        assert_eq!(
            app.key_action(&f1(), Modifiers::empty(), None),
            None,
            "F1 goes to the program"
        );
        press(&mut app, f1(), f1(), Modifiers::empty());
        assert!(app.w.palette.is_none());
        press(
            &mut app,
            Key::Character("/".into()),
            Key::Character("?".into()),
            cs,
        );
        assert!(overview_open(&app));
    }

    #[test]
    fn enter_on_a_fixed_key_keeps_the_overview_open_and_nothing_is_recent() {
        let mut app = app();
        let _ = app.run_action(Action::ShowShortcuts);
        let fixed = {
            let state = app.w.palette.as_ref().unwrap();
            (0..200)
                .find(|i| {
                    state
                        .entry_at(*i)
                        .is_some_and(|entry| entry.command == Command::Noop)
                })
                .expect("a row that does nothing")
        };
        let _ = app.palette_run(fixed);
        assert!(overview_open(&app), "still open");
        // A runnable row runs its action (zoom) and is not remembered as recent.
        let zoom = {
            let state = app.w.palette.as_ref().unwrap();
            (0..200)
                .find(|i| {
                    state
                        .entry_at(*i)
                        .is_some_and(|entry| entry.command == Command::Action(Action::ZoomIn))
                })
                .expect("zoom in")
        };
        let size = app.settings.appearance.font_size;
        let _ = app.palette_run(zoom);
        assert!(app.w.palette.is_none());
        assert!(app.settings.appearance.font_size > size);
        assert!(app
            .palette_mru
            .ids()
            .iter()
            .all(|id| !id.starts_with("shortcut:")));
    }

    fn tab_panes(app: &App) -> usize {
        app.tab().panes.len()
    }

    #[test]
    fn a_closed_tab_comes_back_with_its_name_colour_and_panes() {
        let mut app = app();
        app.new_tab();
        app.split_focused(pane_grid::Axis::Vertical);
        app.tab_mut().name = Some("logs".into());
        app.tab_mut().color = Some(TabColor::Copper);
        let tabs = app.w.tabs.len();
        let _ = app.run_action(Action::CloseTab);
        assert_eq!(app.w.tabs.len(), tabs - 1);
        assert!(!app.closed.is_empty());
        let infos = app.closed.infos();
        assert_eq!(infos[0].title, "logs");
        // The palette offers it, and the action shows up.
        let entries = crate::palette_entries::build(&app.palette_snapshot());
        assert!(entries
            .iter()
            .any(|entry| entry.command == Command::Reopen(infos[0].seq)));
        assert!(entries
            .iter()
            .any(|entry| entry.command == Command::Action(Action::ReopenClosed)));
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(app.w.tabs.len(), tabs);
        assert_eq!(app.tab().name.as_deref(), Some("logs"));
        assert_eq!(app.tab().color, Some(TabColor::Copper));
        assert_eq!(tab_panes(&app), 2);
        assert!(app.closed.is_empty());
        // Nothing left: a short hint, nothing opens.
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(app.w.tabs.len(), tabs);
        assert!(app.w.toast.is_some());
    }

    #[test]
    fn a_closed_host_pane_comes_back_disconnected() {
        let mut app = app();
        let launch = crate::connection::Launch {
            host: "web01".into(),
            user: Some("deploy".into()),
            connect: crate::hosts::Connect::Ssh,
        };
        let size = crate::grid_size_of(&app.focused().session);
        let pane = app.spawn_disconnected(size, launch, None).unwrap();
        app.split_in(pane_grid::Axis::Vertical, pane);
        assert_eq!(tab_panes(&app), 2);
        let _ = app.close_pane(app.tab().focus);
        assert_eq!(tab_panes(&app), 1);
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(tab_panes(&app), 2);
        let pane = app.focused();
        assert_eq!(pane.status, crate::connection::Status::Disconnected);
        let launch = pane.launch.as_ref().expect("a host pane");
        assert_eq!(
            (launch.host.as_str(), launch.user.as_deref()),
            ("web01", Some("deploy"))
        );
        assert!(!pane.session.has_process(), "nothing connects by itself");
    }

    #[test]
    fn only_what_the_user_closed_is_remembered() {
        let mut app = app();
        app.split_focused(pane_grid::Axis::Vertical);
        let ended = app.focused().id;
        // A shell that ended by itself (`exit`) closes, but is not offered again.
        let _ = app.update(Message::Term(ended, crate::TermEvent::Exit(Some(0))));
        assert_eq!(tab_panes(&app), 1);
        assert!(app.closed.is_empty());
        // One the user closes is; it comes back beside the focused pane.
        app.split_focused(pane_grid::Axis::Vertical);
        app.focused_mut().name = Some("build".into());
        let _ = app.run_action(Action::ClosePane);
        assert_eq!(app.closed.infos()[0].title, "build");
        let _ = app.run_action(Action::ReopenClosed);
        assert_eq!(tab_panes(&app), 2);
        assert_eq!(app.focused().name.as_deref(), Some("build"));
    }

    #[test]
    fn the_last_ten_are_listed_newest_first_and_one_can_be_picked() {
        let mut app = app();
        for n in 0..11 {
            app.split_focused(pane_grid::Axis::Vertical);
            app.focused_mut().name = Some(format!("p{n}"));
            let _ = app.run_action(Action::ClosePane);
        }
        let infos = app.closed.infos();
        assert_eq!(infos.len(), crate::reopen::MAX_CLOSED);
        assert_eq!(infos[0].title, "p10");
        // Picking one from the palette reopens that one and leaves the "recent" list alone.
        let _ = app.run_action(Action::CommandPalette);
        let index = {
            let state = app.w.palette.as_ref().unwrap();
            (0..300)
                .find(|i| {
                    state
                        .entry_at(*i)
                        .is_some_and(|entry| entry.command == Command::Reopen(infos[3].seq))
                })
                .expect("listed")
        };
        let _ = app.palette_run(index);
        assert_eq!(app.focused().name.as_deref(), Some("p7"));
        assert_eq!(app.closed.infos().len(), crate::reopen::MAX_CLOSED - 1);
        assert!(app
            .palette_mru
            .ids()
            .iter()
            .all(|id| !id.starts_with("reopen:")));
    }

    #[test]
    fn a_reopened_group_tab_is_a_plain_tab() {
        let mut app = app();
        app.new_tab();
        app.tab_mut().group = Some(crate::group::GroupTag {
            id: 7,
            name: "DNS".into(),
        });
        app.tab_mut().title = Some("DNS (1/2)".into());
        let _ = app.run_action(Action::CloseTab);
        let _ = app.run_action(Action::ReopenClosed);
        assert!(app.tab().group.is_none());
        assert!(app.tab().title.is_none());
    }
}
