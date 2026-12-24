// SPDX-License-Identifier: GPL-3.0-or-later
//! "Copy host names" in the app: the host of each pane, the scopes (a tab with its whole host
//! group, the receiving members of a broadcast) and the copy itself (see `hostcopy.rs`); and
//! the click on a pane's `user@host` label, which copies the label's host.

use iced::Task;

use crate::broadcast::RingId;
use crate::session::PaneId;
use crate::{hostcopy, picker, snippet_scope, App, Message, Pane};

/// The host a pane stands for, cheap: the one Patina opened it for, else the remote host its
/// prompt shows (not this computer). No /proc reads, for building menus.
fn cheap_host(pane: &Pane) -> Option<String> {
    pane.host
        .clone()
        .or_else(|| pane.launch.as_ref().map(|launch| launch.host.clone()))
        .or_else(|| prompt_host(pane))
}

/// The remote host the pane's prompt shows (`None` for this computer or without a prompt).
fn prompt_host(pane: &Pane) -> Option<String> {
    pane.prompt
        .current()
        .map(|identity| identity.host.clone())
        .filter(|host| !snippet_scope::is_local_name(host, snippet_scope::local_hostname()))
}

/// The host a pane stands for when its names are copied (the rule broadcast filters and
/// snippet scopes use): the opened host, else the ssh/tsh running in its foreground (two small
/// /proc reads, only on the explicit action), else the remote host its prompt shows.
fn copy_host(pane: &Pane) -> Option<String> {
    pane.host
        .clone()
        .or_else(|| pane.launch.as_ref().map(|launch| launch.host.clone()))
        .or_else(|| {
            pane.session
                .foreground_command()
                .and_then(|argv| picker::seen_connection(&argv))
                .map(|seen| seen.host)
        })
        .or_else(|| prompt_host(pane))
}

impl App {
    /// Whether one of the panes `ids` (of any window) has a host to copy, checked cheaply.
    pub(crate) fn has_cheap_host(&self, ids: &[PaneId]) -> bool {
        ids.iter()
            .filter_map(|id| self.any_pane(*id))
            .any(|pane| cheap_host(pane).is_some())
    }

    /// The host names of the panes `ids`, each once, only valid ones.
    pub(crate) fn host_names_of(&self, ids: &[PaneId]) -> Vec<String> {
        hostcopy::unique_hosts(
            ids.iter()
                .filter_map(|id| self.any_pane(*id))
                .filter_map(copy_host),
        )
    }

    /// The receiving members of the broadcast `ring` (all windows, running or not).
    pub(crate) fn receiving_members(&self, ring: RingId) -> Vec<PaneId> {
        self.ring_scope(ring)
            .into_iter()
            .filter(|(_, excluded)| !excluded)
            .map(|(id, _)| id)
            .collect()
    }

    /// "Copy host names" of the tab menu or the palette: the hosts of every pane of tab `index`
    /// and, when it belongs to a host group, of the whole group in every window.
    pub(crate) fn copy_tab_hosts(&mut self, index: usize) -> Task<Message> {
        let names = self.host_names_of(&self.tab_scope_panes(index));
        self.copy_host_names(names)
    }

    /// "Copy host names" of the broadcast menu or the palette: the hosts of the panes that
    /// receive the broadcast `ring`.
    pub(crate) fn copy_ring_hosts(&mut self, ring: RingId) -> Task<Message> {
        let names = self.host_names_of(&self.receiving_members(ring));
        self.copy_host_names(names)
    }

    /// Puts `names` (already checked, see `hostcopy::unique_hosts`) into the clipboard, one
    /// per line, and says how many; nothing to copy only gives the hint.
    pub(crate) fn copy_host_names(&mut self, names: Vec<String>) -> Task<Message> {
        self.show_toast(hostcopy::copied_hint(names.len()));
        if names.is_empty() {
            return Task::none();
        }
        iced::clipboard::write(hostcopy::clipboard_text(&names))
    }

    /// The `user@host` in pane `id`'s header row was clicked: the host of that label (the
    /// newest prompt's, as shown, never the user) to the clipboard, with a short hint. Nothing
    /// reaches the pane; a pane without a label copies nothing.
    pub(crate) fn copy_prompt_host(&mut self, id: PaneId) -> Task<Message> {
        let host = self
            .any_pane(id)
            .and_then(|pane| pane.prompt.current())
            .map(|identity| identity.host.clone());
        let Some(host) = hostcopy::unique_hosts(host).pop() else {
            return Task::none();
        };
        self.show_toast(hostcopy::copied_one_hint(&host));
        iced::clipboard::write(host)
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::pane_grid::{self, Axis};

    use super::*;
    use crate::broadcast_app::tab_pane_ids;
    use crate::session::GridSize;
    use crate::{
        broadcast_menu, connection, group, hosts, palette_entries, session_state, tabmenu, Tab,
    };

    fn app() -> App {
        App::with_shell(Some(crate::test_env::shell())).0
    }

    fn set_host(app: &mut App, id: PaneId, host: &str) {
        app.any_pane_mut(id).expect("pane").host = Some(host.to_owned());
    }

    fn toast(app: &App) -> Option<&str> {
        app.w.toast.as_ref().map(|toast| toast.text.as_str())
    }

    #[test]
    fn a_plain_tab_copies_its_host_panes_each_once() {
        let mut app = app();
        let index = app.w.active;
        // A local shell only: nothing offered, the action only says so.
        let tab = app.tab().id;
        app.open_tab_menu(tab);
        assert!(!app.w.tab_menu.expect("open").copy_hosts);
        assert!(!app.palette_snapshot().tab.copy_hosts);
        let _ = app.update(Message::TabMenu(tabmenu::Message::Choose(
            tab,
            tabmenu::Choice::CopyHosts,
        )));
        assert_eq!(toast(&app), Some("No host names to copy"));
        // Two host panes and a local one; the same host twice counts once.
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Horizontal);
        let ids = tab_pane_ids(app.tab());
        assert_eq!(ids.len(), 4);
        set_host(&mut app, ids[0], "web-01");
        set_host(&mut app, ids[1], "db-01");
        set_host(&mut app, ids[2], "WEB-01");
        assert_eq!(app.tab_scope_panes(index), ids);
        assert_eq!(app.host_names_of(&ids), ["web-01", "db-01"]);
        app.open_tab_menu(tab);
        let menu = app.w.tab_menu.take().expect("open");
        assert!(menu.copy_hosts, "no extra and no group needed");
        assert!(app.palette_snapshot().tab.copy_hosts);
        let _ = app.update(Message::TabMenu(tabmenu::Message::Choose(
            tab,
            tabmenu::Choice::CopyHosts,
        )));
        assert_eq!(toast(&app), Some("Host names copied: 2"));
        // A name with a control character is never copied (an ended pane still counts).
        set_host(&mut app, ids[1], "db\u{1b}[2J");
        app.any_pane_mut(ids[0]).unwrap().status = connection::Status::Disconnected;
        assert_eq!(app.host_names_of(&ids), ["web-01"]);
        let _ = app.copy_tab_hosts(index);
        assert_eq!(toast(&app), Some("Host name copied"));
    }

    #[test]
    fn a_group_tab_copies_the_whole_group_in_every_window() {
        let mut app = app();
        app.launch_program = Some(crate::Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), "read line".to_owned()],
        ));
        let host = |name: &str| hosts::Host {
            name: name.to_owned(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        };
        let _ = app.open_hosts("g".to_owned(), vec![host("n1"), host("n2")], None);
        let index = app.w.active;
        let first = app.w.key;
        let tag = app.w.tabs[index].group.clone().expect("a group");
        // A tab of the same group in a second window, with a pane waiting to connect.
        let _ = app.open_window_for_test();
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
        let state =
            pane_grid::State::with_configuration(group::grid_configuration(vec![pane]).unwrap());
        let focus = session_state::leaf_handles(state.layout())[0];
        let mut tab = Tab::new(app.next_tab_id, state, focus);
        app.next_tab_id += 1;
        tab.group = Some(tag);
        app.w.tabs.push(tab);
        assert!(app.make_acting(first));
        let scope = app.tab_scope_panes(index);
        assert_eq!(scope.len(), 3);
        assert_eq!(app.host_names_of(&scope), ["n1", "n2", "n3"]);
        // The group actions still see only the host panes of the same scope.
        assert_eq!(app.group_action_panes(index), scope);
        // A plain tab beside the group copies only its own panes.
        assert!(app.tab_scope_panes(0).iter().all(|id| !scope.contains(id)));
        let _ = app.copy_tab_hosts(index);
        assert_eq!(toast(&app), Some("Host names copied: 3"));
    }

    #[test]
    fn the_broadcast_copies_only_its_receiving_members_over_windows() {
        let mut app = app();
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        let a = app.focused().id;
        let _ = app.open_window_for_test();
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Vertical);
        let [b, c, d] = <[PaneId; 3]>::try_from(tab_pane_ids(app.tab())).unwrap();
        for (id, host) in [(a, "a1"), (b, "b1"), (c, "c1"), (d, "d1")] {
            set_host(&mut app, id, host);
        }
        let ring = app.start_ring(&[a, b, c], false);
        app.toggle_excluded(c);
        app.make_current(first);
        assert!(app.make_acting(first));
        assert_eq!(app.receiving_members(ring), [a, b]);
        assert_eq!(
            app.host_names_of(&app.receiving_members(ring)),
            ["a1", "b1"]
        );
        // The broadcast menu offers the row after "Save selection…", the palette the entry.
        let _ = app.open_broadcast_menu();
        let rows = &app.w.broadcast_menu.as_ref().expect("open").rows;
        let at = |choice| rows.iter().position(|row| row.choice == Some(choice));
        let save = at(broadcast_menu::Choice::Save).expect("save row");
        assert_eq!(at(broadcast_menu::Choice::CopyHosts), Some(save + 1));
        let _ = app.update(Message::BroadcastMenu(broadcast_menu::Message::Choose(
            broadcast_menu::Choice::CopyHosts,
        )));
        assert!(app.w.broadcast_menu.is_none(), "the menu closes");
        assert_eq!(toast(&app), Some("Host names copied: 2"));
        let entries = palette_entries::build(&app.palette_snapshot());
        assert!(entries
            .iter()
            .any(|entry| entry.id == "broadcast:copy-hosts"));
        // Without a broadcast there is nothing to copy from it.
        app.stop_ring(ring);
        let entries = palette_entries::build(&app.palette_snapshot());
        assert!(!entries
            .iter()
            .any(|entry| entry.id == "broadcast:copy-hosts"));
    }

    #[test]
    fn a_click_on_the_header_label_copies_its_host_and_nothing_else() {
        // A program that prints nothing: the test writes the prompts itself.
        let shell = crate::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        let id = app.focused().id;
        // No label yet: nothing is copied, no hint.
        let _ = app.update(Message::CopyPromptHost(id));
        assert_eq!(toast(&app), None);
        crate::blocks::tests::feed_session(&app.focused().session, "admin@web-01:~$ ");
        let _ = app.update(Message::Term(id, crate::TermEvent::Wakeup));
        assert_eq!(
            app.focused().prompt.current().map(|i| i.host.as_str()),
            Some("web-01")
        );
        let screen = app.focused().session.visible_text();
        let typed = app.focused().line.line().to_owned();
        let _ = app.update(Message::CopyPromptHost(id));
        assert_eq!(
            toast(&app),
            Some("Copied: web-01"),
            "the host, never the user"
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let _ = app.update(Message::CopyPromptHost(id));
        assert_eq!(toast(&app), Some("Kopiert: web-01"));
        crate::i18n::set_language(crate::i18n::Lang::En);
        // Nothing reached the pane.
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(app.focused().session.visible_text(), screen);
        assert_eq!(app.focused().line.line(), typed);
        // An unknown pane copies nothing.
        app.w.toast = None;
        let _ = app.update(Message::CopyPromptHost(9_999));
        assert_eq!(toast(&app), None);
    }
}
