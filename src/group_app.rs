// SPDX-License-Identifier: GPL-3.0-or-later
//! The group actions in the app (see `group::GroupAction`): which host panes they work on,
//! the question before running connections end, and disconnecting a pane. Also the overview of
//! failed connections (`failures.rs`), whose buttons reconnect and show panes the same way.
//!
//! A group action works on the host panes (panes with a `launch`) of a tab, or of every tab of
//! its host group in every window. Reconnecting goes through `App::connect_pane`, which builds
//! and validates the command again (`hosts::command`); nothing is ever run through a shell.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::failures::{self, PaneState};
use crate::group::{GroupAction, GroupId, PendingGroup};
use crate::session::{PaneId, Session};
use crate::tabmenu::{CloseMsg, HostActions};
use crate::{cell_pixels, connection, focus, grid_size_of, guard, App, Message, Pane};

/// How many of some host panes run, and what the others are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HostCounts {
    pub(crate) total: usize,
    pub(crate) running: usize,
    /// Ended or disconnected.
    pub(crate) stopped: usize,
    /// Running ones whose target is a live host.
    pub(crate) live_running: usize,
}

impl App {
    /// The panes of tab `index` (of the acting window) and, when it belongs to a host group,
    /// of every tab of that group in every window. Windows in the order they were opened, their
    /// tabs in strip order, the panes in layout order.
    pub(crate) fn tab_scope_panes(&self, index: usize) -> Vec<PaneId> {
        self.tab_scope(index, |_| true)
    }

    /// The host panes a group action of tab `index` works on: the panes with a `launch` among
    /// [`App::tab_scope_panes`].
    pub(crate) fn group_action_panes(&self, index: usize) -> Vec<PaneId> {
        self.tab_scope(index, |pane| pane.launch.is_some())
    }

    /// The panes of [`App::tab_scope_panes`] that `keep` keeps.
    fn tab_scope(&self, index: usize, keep: impl Fn(&Pane) -> bool) -> Vec<PaneId> {
        let Some(tab) = self.w.tabs.get(index) else {
            return Vec::new();
        };
        let group = tab.group.as_ref().map(|tag| tag.id);
        // Tab ids are unique across windows.
        let own = tab.id;
        self.panes_in_display_order()
            .filter(|(_, tab, pane)| {
                let in_scope = match group {
                    Some(id) => tab.group.as_ref().is_some_and(|tag| tag.id == id),
                    None => tab.id == own,
                };
                in_scope && keep(pane)
            })
            .map(|(_, _, pane)| pane.id)
            .collect()
    }

    /// What the host panes `ids` (of any window) are doing now.
    pub(crate) fn host_counts(&self, ids: &[PaneId]) -> HostCounts {
        let mut counts = HostCounts::default();
        for pane in ids.iter().filter_map(|id| self.any_pane(*id)) {
            counts.total += 1;
            if pane.status.is_running() {
                counts.running += 1;
                counts.live_running += usize::from(pane.live);
            } else {
                counts.stopped += 1;
            }
        }
        counts
    }

    /// The host actions tab `index` (of the acting window) offers, in its menu and the palette.
    pub(crate) fn host_actions(&self, index: usize) -> HostActions {
        let hosts = self.host_counts(&self.group_action_panes(index));
        HostActions {
            copy: self.has_cheap_host(&self.tab_scope_panes(index)),
            group: hosts.total > 0,
            running: hosts.running > 0,
            stopped: hosts.stopped > 0,
        }
    }

    /// Carries out `action` for tab `index`; asks first when it would end running connections.
    pub(crate) fn group_action(&mut self, index: usize, action: GroupAction) -> Task<Message> {
        let panes = self.group_action_panes(index);
        let counts = self.host_counts(&panes);
        if action == GroupAction::ReconnectEnded || counts.running == 0 {
            return self.run_group_action(action, &panes);
        }
        self.ask_group(PendingGroup {
            action,
            panes,
            running: counts.running,
            live: counts.live_running,
            focus: focus::Ring::starting_at(0),
            end_master: None,
            tmux: None,
        })
    }

    /// Does `action` to the panes `ids`, in whatever window each one is (each pane is looked at
    /// again: one that ended meanwhile is not disconnected, one that runs is not connected).
    fn run_group_action(&mut self, action: GroupAction, ids: &[PaneId]) -> Task<Message> {
        let mut tasks = Vec::new();
        self.for_each_window(|app| {
            let here: Vec<PaneId> = ids
                .iter()
                .copied()
                .filter(|id| app.w.locate(*id).is_some())
                .collect();
            for id in here {
                match action {
                    GroupAction::ReconnectEnded => tasks.push(app.connect_pane(id)),
                    GroupAction::DisconnectAll => tasks.push(app.disconnect_pane(id)),
                    GroupAction::ReconnectAll => {
                        tasks.push(app.disconnect_pane(id));
                        tasks.push(app.connect_pane(id));
                    }
                }
            }
        });
        Task::batch(tasks)
    }

    /// Opens the question before a group action ends running connections (Cancel has the
    /// focus, in the question's own ring). Menus and the cards that take typing close first;
    /// fields under it lose the keyboard focus, so nothing typed now lands in them.
    pub(crate) fn ask_group(&mut self, pending: PendingGroup) -> Task<Message> {
        self.close_for_card();
        self.w.pending_group = Some(pending);
        focus::clear(focus::Scope::GroupConfirm);
        self.release_if_text_focused()
    }

    /// The answer to the question: Confirm carries out the action on the panes that still
    /// exist. What had the keys before the question gets them back.
    pub(crate) fn group_confirm_message(&mut self, answer: CloseMsg) -> Task<Message> {
        let Some(pending) = self.w.pending_group.take() else {
            return Task::none();
        };
        focus::clear(focus::Scope::GroupConfirm);
        let action = match answer {
            CloseMsg::Confirm => {
                let action = self.run_group_action(pending.action, &pending.panes);
                // "Disconnect shared connection": the master ends after its panes.
                match pending.end_master {
                    Some(launch) => Task::batch([action, self.end_master(launch)]),
                    None => action,
                }
            }
            CloseMsg::Cancel | CloseMsg::Keep => Task::none(),
        };
        let refocus = if let Some(dialog) = &self.w.host_dialog {
            dialog.refocus().map(Message::HostDialog)
        } else if let Some(card) = &self.w.snippet_card {
            card.refocus().map(Message::SnippetCard)
        } else {
            self.refocus_open_field().unwrap_or_else(Task::none)
        };
        Task::batch([action, refocus])
    }

    /// Keys while the question is open: Escape and Enter cancel (Enter presses the focused
    /// button once Tab moved the ring), nothing reaches a shell.
    pub(crate) fn group_confirm_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.group_confirm_message(CloseMsg::Cancel);
        }
        let Some(pending) = self.w.pending_group.as_mut() else {
            return Task::none();
        };
        match focus::card_key(
            &mut pending.focus,
            focus::Scope::GroupConfirm,
            key,
            modifiers,
            (Named::Enter, CloseMsg::Cancel),
        ) {
            Some(message) => self.group_confirm_message(message),
            None => Task::none(),
        }
    }

    /// Ends the connection of the running host pane `id` (of the acting window): an idle
    /// terminal takes the place of its session, as for a pane restored from the session, and
    /// the pane shows "Disconnected" with "Connect". It keeps its id, name, live mark,
    /// broadcast exclusion and place. The old session is dropped: its process gets the hang-up
    /// of a closed terminal, and its late exit is ignored (`pane_exited` asks the current
    /// session). The user ended it, so it is no failed connection. A recording ends first.
    pub(crate) fn disconnect_pane(&mut self, id: PaneId) -> Task<Message> {
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        if pane.launch.is_none() || !pane.status.is_running() {
            return Task::none();
        }
        let size = grid_size_of(&pane.session);
        // A Reconnect waiting for `ssh -O stop` does not connect it again (see `sshmux_app.rs`).
        self.mux.settled(id);
        let stopped = self.stop_recording(id);
        let session = Session::idle(
            id,
            size,
            cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let Some(pane) = self.pane_mut(id) else {
            return stopped;
        };
        pane.session = session;
        pane.status = connection::Status::Disconnected;
        pane.line = guard::LineBuffer::new();
        pane.search = None;
        pane.prompt.forget_session();
        pane.prompt_due = false;
        pane.done_watch = None;
        // The blocks, their selection and the bookmarks were on the old session's lines.
        pane.clear_block_selection();
        pane.blocks = crate::blocks_app::PaneBlocks::default();
        pane.bookmarks.get_mut().clear();
        pane.title.clear();
        pane.connection = None;
        pane.progress = None;
        pane.cache.clear();
        stopped
    }
}

/// The overview of failed connections.
impl App {
    /// Opens the overview: from the tab menu of a group's tab (`tab`) with that group's
    /// failures, otherwise with all of them. Menus and the cards that take typing close.
    pub(crate) fn open_failures(&mut self, tab: Option<usize>) -> Task<Message> {
        let group = tab
            .and_then(|index| self.w.tabs.get(index))
            .and_then(|tab| tab.group.as_ref())
            .map(|tag| (tag.id, tag.name.clone()));
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::Failures);
        self.w.failures = Some(failures::State::new(group));
        self.release_if_text_focused()
    }

    /// The listed failures (of `group`, or all), newest first, with what their panes do now.
    pub(crate) fn failure_rows(&self, group: Option<GroupId>) -> Vec<failures::Row<'_>> {
        self.failures
            .newest_first(group)
            .map(|failure| {
                let pane = match self.any_pane(failure.pane) {
                    None => PaneState::Gone,
                    Some(pane) if pane.status.is_running() => PaneState::Running,
                    Some(_) => PaneState::Stopped,
                };
                (failure, pane)
            })
            .collect()
    }

    fn close_failures(&mut self) -> Task<Message> {
        self.w.failures = None;
        focus::clear(focus::Scope::Failures);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn failures_message(&mut self, message: failures::Msg) -> Task<Message> {
        let Some(state) = self.w.failures.as_mut() else {
            return Task::none();
        };
        let filter = state.filter();
        match message {
            failures::Msg::Close => self.close_failures(),
            failures::Msg::ShowAll => {
                state.group = None;
                state.focus = focus::Ring::default();
                focus::clear(focus::Scope::Failures);
                Task::none()
            }
            failures::Msg::Clear => {
                self.failures.clear(filter);
                state.focus = focus::Ring::default();
                focus::clear(focus::Scope::Failures);
                Task::none()
            }
            // The pane, wherever it is now, with the focus; the overview closes.
            failures::Msg::GoTo(id) => {
                if self.owner_of(id).is_none() {
                    return Task::none();
                }
                let close = self.close_failures();
                match self.reveal_pane(id) {
                    Some(revealed) => Task::batch([close, self.finish_reveal(revealed)]),
                    None => close,
                }
            }
            // Nothing that runs is touched, so nothing asks first.
            failures::Msg::Reconnect(id) => {
                self.run_group_action(GroupAction::ReconnectEnded, &[id])
            }
            failures::Msg::ReconnectEnded => {
                let mut ids: Vec<PaneId> = Vec::new();
                for (failure, pane) in self.failure_rows(filter) {
                    if pane == PaneState::Stopped && !ids.contains(&failure.pane) {
                        ids.push(failure.pane);
                    }
                }
                self.run_group_action(GroupAction::ReconnectEnded, &ids)
            }
        }
    }

    /// Keys while the overview is open; none of them reaches a shell.
    pub(crate) fn failures_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.failures.as_mut() else {
            return Task::none();
        };
        match failures::key(state, key, modifiers) {
            Some(message) => self.failures_message(message),
            None => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::session::Shell;
    use iced::widget::pane_grid;

    use super::*;
    use crate::session::GridSize;
    use crate::{group, hosts, session_state, tabmenu, Tab, TermEvent};

    use crate::test_env::app;

    fn press(named: Named) -> Message {
        crate::test_env::key_press(Key::Named(named), Modifiers::empty(), None)
    }

    /// Host launches start `sh -c script` instead of ssh (after the usual validation).
    fn launch_script(app: &mut App, script: &str) {
        app.launch_program = Some(Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), script.to_owned()],
        ));
    }

    fn host(name: &str) -> hosts::Host {
        hosts::Host {
            name: name.to_owned(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        }
    }

    /// Opens `names` as a group (its tab is shown); returns the index of that tab.
    fn open_group(app: &mut App, names: &[&str]) -> usize {
        let hosts = names.iter().map(|name| host(name)).collect();
        let _ = app.open_hosts("g".to_owned(), hosts, None);
        assert!(app.tab().group.is_some());
        app.w.active
    }

    fn status(app: &App, id: PaneId) -> connection::Status {
        app.any_pane(id).expect("pane exists").status
    }

    /// The terminal of pane `id` (a new session has a new one). Held, not its address: a
    /// freed terminal's memory can be the next one's, so an address compared later could match.
    fn term_of(app: &App, id: PaneId) -> std::sync::Arc<dyn std::any::Any + Send + Sync> {
        app.any_pane(id).unwrap().session.term.clone()
    }

    fn same(
        a: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
        b: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
    ) -> bool {
        std::sync::Arc::ptr_eq(a, b)
    }

    /// Ends the process of pane `id` (it reads a line) and delivers its exit.
    fn end(app: &mut App, id: PaneId) {
        app.any_pane(id).unwrap().session.write(b"\n".as_slice());
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(code) = app.any_pane(id).and_then(|pane| pane.session.exit()) {
                let _ = app.update(Message::Term(id, TermEvent::Exit(code)));
                return;
            }
            assert!(Instant::now() < until, "pane {id} did not end");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn choose(app: &mut App, index: usize, action: GroupAction) {
        let tab = app.w.tabs[index].id;
        let _ = app.update(Message::TabMenu(tabmenu::Message::Choose(
            tab,
            tabmenu::Choice::Group(action),
        )));
    }

    #[test]
    fn disconnect_all_keeps_the_panes_and_asks_first() {
        let mut app = app();
        launch_script(&mut app, "read line; exit 3");
        let index = open_group(&mut app, &["web-live-01", "web02", "web03"]);
        let ids = app.group_action_panes(index);
        assert_eq!(ids.len(), 3);
        let names = |app: &App| -> Vec<(Option<String>, bool)> {
            ids.iter()
                .map(|id| {
                    let pane = app.any_pane(*id).unwrap();
                    (pane.name.clone(), pane.live)
                })
                .collect()
        };
        let before = names(&app);
        assert!(before[0].1, "a live host");
        assert_eq!(
            app.host_counts(&ids),
            HostCounts {
                total: 3,
                running: 3,
                stopped: 0,
                live_running: 1
            }
        );
        // The question comes first; Cancel changes nothing.
        choose(&mut app, index, GroupAction::DisconnectAll);
        let pending = app.w.pending_group.clone().expect("asks first");
        assert_eq!((pending.running, pending.live), (3, 1));
        assert_eq!(pending.panes, ids);
        let _ = app.view();
        let _ = app.update(Message::GroupConfirm(CloseMsg::Cancel));
        assert!(app.w.pending_group.is_none());
        assert!(ids
            .iter()
            .all(|id| status(&app, *id) == connection::Status::Running));
        // Escape cancels too; Enter keeps everything (Cancel is the default).
        choose(&mut app, index, GroupAction::DisconnectAll);
        let _ = app.update(press(Named::Enter));
        assert!(app.w.pending_group.is_none());
        assert!(ids
            .iter()
            .all(|id| status(&app, *id) == connection::Status::Running));
        // Confirmed: every pane stays where it was, disconnected, without a process.
        choose(&mut app, index, GroupAction::DisconnectAll);
        let _ = app.update(Message::GroupConfirm(CloseMsg::Confirm));
        assert_eq!(
            app.group_action_panes(index),
            ids,
            "same panes, same places"
        );
        for id in &ids {
            let pane = app.any_pane(*id).unwrap();
            assert_eq!(pane.status, connection::Status::Disconnected);
            assert!(!pane.session.has_process());
        }
        assert_eq!(names(&app), before);
        // A late exit of the old session changes nothing and is no failure.
        let _ = app.update(Message::Term(ids[1], TermEvent::Exit(Some(3))));
        let _ = app.update(Message::Term(ids[1], TermEvent::Exit(None)));
        assert_eq!(status(&app, ids[1]), connection::Status::Disconnected);
        assert!(app.failures.is_empty());
        // Nothing runs any more: no question, nothing to do.
        choose(&mut app, index, GroupAction::DisconnectAll);
        assert!(app.w.pending_group.is_none());
        // "Reconnect all" now asks nothing either and connects them all.
        choose(&mut app, index, GroupAction::ReconnectAll);
        assert!(app.w.pending_group.is_none());
        assert!(ids
            .iter()
            .all(|id| status(&app, *id) == connection::Status::Running));
    }

    #[test]
    fn the_group_question_keeps_cancel_under_the_close_question() {
        let mut app = app();
        launch_script(&mut app, "read line");
        let index = open_group(&mut app, &["k1", "k2"]);
        let ids = app.group_action_panes(index);
        choose(&mut app, index, GroupAction::DisconnectAll);
        assert!(app.w.pending_group.is_some());
        // The question before a protected tab closes comes on top; Tab moves its ring to
        // "Close", Escape keeps everything.
        let tab = app.w.tabs[index].id;
        let _ = app.ask_close(tabmenu::PendingClose::new(
            vec![tab],
            tabmenu::CloseWhy::Tab("g".to_owned()),
        ));
        let _ = app.view();
        let _ = app.update(press(Named::Tab));
        assert_eq!(app.w.confirm_focus.shown(), Some(1));
        let _ = app.update(press(Named::Escape));
        assert!(app.w.pending_close.is_none());
        // The group question still has Cancel: Enter keeps every connection.
        let pending = app.w.pending_group.clone().expect("still asking");
        assert_eq!(pending.focus.current(), Some(0));
        let _ = app.view();
        let _ = app.update(press(Named::Enter));
        assert!(app.w.pending_group.is_none());
        assert!(ids
            .iter()
            .all(|id| status(&app, *id) == connection::Status::Running));
    }

    #[test]
    fn reconnect_all_restarts_the_running_ones_and_reconnect_ended_skips_them() {
        let mut app = app();
        launch_script(&mut app, "read line; exit 3");
        let index = open_group(&mut app, &["db1", "db2", "db3"]);
        let ids = app.group_action_panes(index);
        end(&mut app, ids[0]);
        assert_eq!(
            status(&app, ids[0]),
            connection::Status::Ended { code: Some(3) }
        );
        // Only the ended one connects again, without a question.
        let running = term_of(&app, ids[1]);
        choose(&mut app, index, GroupAction::ReconnectEnded);
        assert!(app.w.pending_group.is_none());
        assert_eq!(status(&app, ids[0]), connection::Status::Running);
        assert!(
            same(&term_of(&app, ids[1]), &running),
            "the running one is left alone"
        );
        // "Reconnect all" asks about the running ones, then starts every one anew.
        end(&mut app, ids[2]);
        let terms: Vec<_> = ids.iter().map(|id| term_of(&app, *id)).collect();
        choose(&mut app, index, GroupAction::ReconnectAll);
        assert_eq!(app.w.pending_group.as_ref().map(|p| p.running), Some(2));
        let _ = app.update(Message::GroupConfirm(CloseMsg::Confirm));
        for (id, term) in ids.iter().zip(terms) {
            assert_eq!(status(&app, *id), connection::Status::Running);
            assert!(
                !same(&term_of(&app, *id), &term),
                "pane {id} has a new session"
            );
            assert!(app.any_pane(*id).unwrap().session.exit().is_none());
        }
        // The question names the action; the buttons build.
        choose(&mut app, index, GroupAction::ReconnectAll);
        let pending = app.w.pending_group.clone().unwrap();
        assert_eq!(
            group::question(&pending),
            "Reconnect 3 running connections?"
        );
        let _ = app.view();
        let _ = app.update(press(Named::Escape));
        assert!(app.w.pending_group.is_none());
    }

    #[test]
    fn group_actions_reach_the_group_in_every_window() {
        let mut app = app();
        launch_script(&mut app, "read line");
        let index = open_group(&mut app, &["n1", "n2"]);
        let first = app.w.key;
        let tag = app.w.tabs[index].group.clone().unwrap();
        // A tab of the same group in a second window, with a pane waiting to connect.
        let second = app.open_window_for_test();
        let size = GridSize {
            columns: 40,
            lines: 10,
        };
        let launch = connection::Launch {
            host: "n3".to_owned(),
            user: None,
            connect: hosts::Connect::Ssh,
        };
        let pane = app.spawn_disconnected(size, launch, None).unwrap();
        let far = pane.id;
        let state =
            pane_grid::State::with_configuration(group::grid_configuration(vec![pane]).unwrap());
        let focus = session_state::leaf_handles(state.layout())[0];
        let mut tab = Tab::new(app.next_tab_id, state, focus);
        app.next_tab_id += 1;
        tab.group = Some(tag);
        app.w.tabs.push(tab);
        assert!(app.make_acting(first));
        let ids = app.group_action_panes(index);
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[2], far, "the other window's pane comes last");
        // The tab menu of the first window offers both kinds of rows.
        let tab_id = app.w.tabs[index].id;
        app.open_tab_menu(tab_id);
        let menu = app.w.tab_menu.expect("open");
        assert!(menu.hosts.group && menu.hosts.running && menu.hosts.stopped);
        app.w.tab_menu = None;
        // Reconnecting the ended ones from the first window connects the pane in the second.
        let for_first = |message| Message::For(first, Box::new(message));
        let choice = tabmenu::Choice::Group(GroupAction::ReconnectEnded);
        let _ = app.update(for_first(Message::TabMenu(tabmenu::Message::Choose(
            tab_id, choice,
        ))));
        assert_eq!(status(&app, far), connection::Status::Running);
        assert_eq!(app.w.key, second, "the update ends in the current window");
        // Disconnecting asks in the first window and reaches both.
        let choice = tabmenu::Choice::Group(GroupAction::DisconnectAll);
        let _ = app.update(for_first(Message::TabMenu(tabmenu::Message::Choose(
            tab_id, choice,
        ))));
        assert!(app.win(first).unwrap().pending_group.is_some());
        assert!(app.win(second).unwrap().pending_group.is_none());
        let _ = app.update(for_first(Message::GroupConfirm(CloseMsg::Confirm)));
        assert!(ids
            .iter()
            .all(|id| status(&app, *id) == connection::Status::Disconnected));
        // "Connect all" of a pane's bar reaches the group in the other window too.
        let _ = app.update(Message::Connection(connection::Msg::ConnectAll(far)));
        assert!(ids
            .iter()
            .all(|id| status(&app, *id) == connection::Status::Running));
    }

    #[test]
    fn plain_tabs_offer_no_group_actions() {
        let mut app = app();
        let index = app.w.active;
        assert!(app.group_action_panes(index).is_empty());
        assert!(app.group_action_panes(99).is_empty());
        let tab_id = app.tab().id;
        app.open_tab_menu(tab_id);
        let menu = app.w.tab_menu.expect("open");
        assert!(!menu.hosts.group && !menu.hosts.running && !menu.hosts.stopped);
        let snapshot = app.palette_snapshot();
        assert!(!snapshot.tab.hosts.group);
        // A shell pane is never disconnected.
        let id = app.focused().id;
        let _ = app.disconnect_pane(id);
        assert_eq!(status(&app, id), connection::Status::Running);
        // A tab with one host pane (no group) offers them for its own panes.
        launch_script(&mut app, "read line");
        let _ = app.open_hosts(String::new(), vec![host("web01")], None);
        let ids = app.group_action_panes(app.w.active);
        assert_eq!(ids.len(), 1);
        let snapshot = app.palette_snapshot();
        assert!(snapshot.tab.hosts.group && snapshot.tab.hosts.running);
        assert!(!snapshot.tab.hosts.stopped);
    }

    #[test]
    fn a_new_session_starts_without_the_old_blocks_and_bookmarks() {
        let mut app = app();
        launch_script(&mut app, "read line");
        let _ = app.open_hosts(String::new(), vec![host("web01")], None);
        let id = app.group_action_panes(app.w.active)[0];
        let mark = |app: &mut App| {
            let pane = app.pane_mut(id).expect("pane exists");
            pane.blocks.selected = Some(7);
            let term = pane.session.term.lock();
            let mut marks = pane.bookmarks.borrow_mut();
            marks.set_scrollback(1000);
            assert_eq!(marks.toggle(&term, 0), crate::bookmarks::Toggled::Added);
        };
        let clean = |app: &App| {
            let pane = app.any_pane(id).expect("pane exists");
            pane.bookmarks.borrow().is_empty() && pane.blocks.selected.is_none()
        };
        mark(&mut app);
        let _ = app.disconnect_pane(id);
        assert_eq!(status(&app, id), connection::Status::Disconnected);
        assert!(clean(&app), "disconnected");
        mark(&mut app);
        let _ = app.connect_pane(id);
        assert_eq!(status(&app, id), connection::Status::Running);
        assert!(clean(&app), "connected again");
    }

    fn gone_failure(pane: PaneId) -> failures::Failure {
        failures::Failure {
            at: 0,
            pane,
            target: "gone".to_owned(),
            end: failures::End::Signal,
            tail: Vec::new(),
            group: None,
        }
    }

    fn rows(app: &App, group: Option<GroupId>) -> Vec<(PaneId, PaneState)> {
        app.failure_rows(group)
            .into_iter()
            .map(|(failure, pane)| (failure.pane, pane))
            .collect()
    }

    #[test]
    fn the_overview_lists_the_failures_and_reconnects_them() {
        let mut app = app();
        launch_script(&mut app, "read line; exit 3");
        let index = open_group(&mut app, &["f1", "f2"]);
        let group = app.w.tabs[index].group.clone().unwrap().id;
        let ids = app.group_action_panes(index);
        for id in &ids {
            end(&mut app, *id);
        }
        app.failures.record(gone_failure(999));
        // From the tab menu of the group's tab: the failures of that group.
        let tab = app.w.tabs[index].id;
        let _ = app.update(Message::TabMenu(tabmenu::Message::Choose(
            tab,
            tabmenu::Choice::Failures,
        )));
        let filter = app.w.failures.as_ref().expect("open").filter();
        assert_eq!(filter, Some(group));
        assert_eq!(
            rows(&app, filter),
            [(ids[1], PaneState::Stopped), (ids[0], PaneState::Stopped)]
        );
        let _ = app.view();
        // All of them: the pane of the other one is closed.
        let _ = app.update(Message::Failures(failures::Msg::ShowAll));
        let filter = app.w.failures.as_ref().unwrap().filter();
        assert_eq!(filter, None);
        assert_eq!(rows(&app, filter)[0], (999, PaneState::Gone));
        let _ = app.view();
        // One reconnects, then the other ended ones.
        let _ = app.update(Message::Failures(failures::Msg::Reconnect(ids[0])));
        assert_eq!(status(&app, ids[0]), connection::Status::Running);
        assert_eq!(
            status(&app, ids[1]),
            connection::Status::Ended { code: Some(3) }
        );
        assert!(rows(&app, None).contains(&(ids[0], PaneState::Running)));
        let _ = app.update(Message::Failures(failures::Msg::ReconnectEnded));
        assert_eq!(status(&app, ids[1]), connection::Status::Running);
        let _ = app.view();
        // "Clear the list" forgets what is listed; the card stays until Escape.
        let _ = app.update(Message::Failures(failures::Msg::Clear));
        assert!(app.failures.is_empty());
        assert!(app.w.failures.is_some());
        let _ = app.view();
        let _ = app.update(press(Named::Escape));
        assert!(app.w.failures.is_none());
        // The palette's entry lists all of them; Enter closes it.
        let _ = app.run_command(crate::palette_entries::Command::Failures);
        assert_eq!(
            app.w.failures.as_ref().map(failures::State::filter),
            Some(None)
        );
        let _ = app.update(press(Named::Enter));
        assert!(app.w.failures.is_none());
    }

    #[test]
    fn go_to_pane_shows_the_pane_in_its_tab_and_window() {
        let mut app = app();
        launch_script(&mut app, "read line; exit 3");
        let index = open_group(&mut app, &["g1", "g2"]);
        let ids = app.group_action_panes(index);
        end(&mut app, ids[1]);
        let first = app.w.key;
        let group_tab = app.w.tabs[index].id;
        app.new_tab();
        assert_ne!(app.tab().id, group_tab);
        // The overview of a second window shows the pane in the first.
        let second = app.open_window_for_test();
        let _ = app.run_command(crate::palette_entries::Command::Failures);
        assert!(app.w.failures.is_some());
        let _ = app.update(Message::Failures(failures::Msg::GoTo(ids[1])));
        assert!(app.win(second).unwrap().failures.is_none(), "closed");
        let win = app.win(first).unwrap();
        assert_eq!(win.tab().id, group_tab);
        assert_eq!(win.focused().id, ids[1]);
        assert_eq!(app.w.key, second, "the update ends where it began");
        // A pane that is gone: nothing happens.
        app.failures.record(gone_failure(999));
        let _ = app.run_command(crate::palette_entries::Command::Failures);
        let _ = app.update(Message::Failures(failures::Msg::GoTo(999)));
        assert!(app.w.failures.is_some());
    }

    #[test]
    fn group_texts_have_german_translations() {
        use crate::i18n::tests::{assert_translated, has_german};
        for source in [
            include_str!("group.rs"),
            include_str!("group_app.rs"),
            include_str!("failures.rs"),
            include_str!("tabmenu.rs"),
        ] {
            assert_translated(source);
        }
        for key in [
            "Reconnect all",
            "Reconnect ended connections",
            "Disconnect all",
            "Failed connections…",
        ] {
            assert!(has_german(key), "missing German text: {key}");
        }
    }
}
