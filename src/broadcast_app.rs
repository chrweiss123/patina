// SPDX-License-Identifier: GPL-3.0-or-later
//! Broadcast in the application: which panes take part in which broadcast (their rings, see
//! `broadcast::Ring`), across tabs and windows.
//!
//! A ring is a broadcast: every pane in any window whose `ring` names it, in display order
//! (windows in the order they were opened, tabs in strip order, panes in layout order).
//! `set_ring` is the only place that changes a pane's ring; it keeps the header rows (the
//! broadcast pill) and the input lines in step.

use std::collections::HashSet;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::broadcast::{self, Origin, Ring, RingId};
use crate::broadcast_menu::{self, Choice};
use crate::i18n::{fill, tr};
use crate::session::PaneId;
use crate::view::CellMetrics;
use crate::{cleantext, guard, session_state, titlebar, urlhost, windows::WinKey};
use crate::{App, Message, Pane, Tab};

/// Longest pane label in the broadcast menu and the selection, in characters.
const LABEL_CHARS: usize = 40;
/// Longest tab title beside it, in characters.
const TAB_CHARS: usize = 28;

/// The panes of `tab` in layout order.
pub(crate) fn tab_pane_ids(tab: &Tab) -> Vec<PaneId> {
    session_state::leaf_handles(tab.panes.layout())
        .into_iter()
        .filter_map(|handle| tab.panes.get(handle))
        .map(|pane| pane.id)
        .collect()
}

/// The panes of a tab that is taken out of its window (moved to another one) leave their
/// broadcasts.
pub(crate) fn leave_rings(tab: &mut Tab, metrics: CellMetrics) {
    let maximised = tab.panes.maximized();
    for (handle, pane) in tab.panes.iter_mut() {
        if pane.ring.is_none() {
            continue;
        }
        let shown = maximised == Some(*handle);
        let had_strip = pane.has_strip(true);
        pane.ring = None;
        pane.strip_changed(had_strip, shown, metrics);
    }
}

/// How the broadcast menu and the selection name a pane: its host, else its name, else the
/// title its program set, else `#id`; on one line, shortened in the middle.
pub(crate) fn member_label(pane: &Pane) -> String {
    let label = pane
        .host
        .clone()
        .or_else(|| pane.name.clone())
        .filter(|label| !label.trim().is_empty())
        .or_else(|| Some(pane.title.clone()).filter(|title| !title.trim().is_empty()))
        .unwrap_or_else(|| format!("#{}", pane.id));
    urlhost::truncate_middle(&cleantext::one_line(&label), LABEL_CHARS)
}

impl App {
    /// Every member of the ring `ring` with its "excluded" flag, in display order, over all
    /// windows.
    pub(crate) fn ring_scope(&self, ring: RingId) -> Vec<(PaneId, bool)> {
        self.window_keys()
            .into_iter()
            .filter_map(|key| self.win(key))
            .flat_map(|win| win.tabs.iter())
            .flat_map(|tab| {
                session_state::leaf_handles(tab.panes.layout())
                    .into_iter()
                    .filter_map(|handle| tab.panes.get(handle))
                    .filter(|pane| pane.ring.is_some_and(|own| own.id == ring))
                    .map(|pane| (pane.id, pane.broadcast_excluded))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The panes input from `origin` goes to (see `broadcast::targets`), in any window. Ended
    /// and disconnected panes have no process to write to and are left out.
    pub(crate) fn input_targets(&self, origin: Origin) -> Vec<PaneId> {
        let (ring, source) = match origin {
            Origin::Typed(id)
            | Origin::Paste(id)
            | Origin::Snippet(id, _)
            | Origin::Plugin(id, _) => match self.any_pane(id) {
                Some(pane) => (pane.ring.map(|ring| ring.id), Some(id)),
                None => return Vec::new(),
            },
            Origin::InputLine(tab) => match self.any_tab(tab) {
                Some(tab) => (tab.ring(), None),
                None => return Vec::new(),
            },
        };
        let scope = ring.map(|ring| self.ring_scope(ring)).unwrap_or_default();
        broadcast::targets(source, ring.is_some(), &scope)
            .into_iter()
            .filter(|id| {
                self.any_pane(*id)
                    .is_some_and(|pane| pane.status.is_running())
            })
            .collect()
    }

    /// Puts the panes `ids` (in any window) into `ring`, or takes them out of their ring
    /// (`None`). A pane leaves the ring it was in. The header rows follow (the broadcast pill),
    /// and input lines of tabs that no longer broadcast close.
    pub(crate) fn set_ring(&mut self, ids: &[PaneId], ring: Option<Ring>) {
        let wanted: HashSet<PaneId> = ids.iter().copied().collect();
        let metrics = self.metrics;
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            for tab in &mut win.tabs {
                let maximised = tab.panes.maximized();
                for (handle, pane) in tab.panes.iter_mut() {
                    if !wanted.contains(&pane.id) || pane.ring == ring {
                        continue;
                    }
                    let shown = maximised == Some(*handle);
                    let had_strip = pane.has_strip(pane.ring.is_some() || shown);
                    pane.ring = ring;
                    pane.strip_changed(had_strip, ring.is_some() || shown, metrics);
                }
            }
        }
        self.prune_input_lines();
    }

    /// Starts a new broadcast over `ids` (`whole`: all panes of a tab or a group); the panes
    /// leave the broadcasts they were in.
    pub(crate) fn start_ring(&mut self, ids: &[PaneId], whole: bool) -> RingId {
        let id = RingId(self.next_ring);
        self.next_ring += 1;
        self.set_ring(ids, Some(Ring { id, whole }));
        id
    }

    /// Ends the broadcast `ring` in every window. Exclusions are kept (they show again when
    /// the pane takes part in a broadcast once more).
    pub(crate) fn stop_ring(&mut self, ring: RingId) {
        let ids: Vec<PaneId> = self
            .ring_scope(ring)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        self.set_ring(&ids, None);
    }

    /// Closes the input lines of tabs without a broadcast; a window whose visible tab has no
    /// input line any more gives the keys back to its terminal.
    pub(crate) fn prune_input_lines(&mut self) {
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            for tab in &mut win.tabs {
                if tab.input_line.is_some() && !tab.broadcasting() {
                    tab.input_line = None;
                }
            }
            if win
                .tabs
                .get(win.active)
                .is_none_or(|tab| tab.input_line.is_none())
            {
                win.input_line_focused = false;
            }
        }
    }

    /// Turns broadcast on (a new broadcast over all panes of tab `index`, or of all tabs of its
    /// group) or off (the broadcast the tab shows ends, in every window). Exclusions are kept.
    pub(crate) fn set_broadcast(&mut self, index: usize, on: bool) {
        if on {
            let ids: Vec<PaneId> = self
                .scope_tabs(index)
                .into_iter()
                .flat_map(|i| tab_pane_ids(&self.w.tabs[i]))
                .collect();
            if !ids.is_empty() {
                self.start_ring(&ids, true);
            }
        } else if let Some(ring) = self.w.tabs.get(index).and_then(Tab::ring) {
            self.stop_ring(ring);
        }
    }

    /// Whether `pane` (of `tab`) is shown as live: it was opened for a live host, or one of
    /// its hosts (the ssh/tsh in it, the host its prompt shows) matches the live pattern.
    pub(crate) fn shows_live(&self, tab: &Tab, pane: &Pane) -> bool {
        let pattern = &self.settings.broadcast.live_pattern;
        pane.live
            || self
                .scope_target(tab, pane)
                .hosts
                .iter()
                .any(|host| guard::is_live(host, pattern))
    }

    /// Where a pane is, for a row of the broadcast menu or the selection: its tab's title, with
    /// "Window N" before it while there are several windows.
    pub(crate) fn place_label(&self, window: WinKey, tab: &Tab) -> String {
        let title = urlhost::truncate_middle(
            &cleantext::one_line(&Self::tab_label(
                tab,
                self.settings.extras.tab_name_from_host,
            )),
            TAB_CHARS,
        );
        if self.window_count() < 2 {
            return title;
        }
        let shown = self.shown_keys();
        let number = shown
            .iter()
            .position(|key| *key == window)
            .or_else(|| self.window_keys().iter().position(|key| *key == window))
            .map_or(1, |index| index + 1);
        fill(
            tr("Window {n} · {tab}"),
            &[("n", &number.to_string()), ("tab", &title)],
        )
    }

    /// The members of the ring `ring` as the broadcast menu lists them.
    fn menu_members(&self, ring: RingId) -> Vec<broadcast_menu::Member> {
        let mut members = Vec::new();
        for key in self.window_keys() {
            let Some(win) = self.win(key) else {
                continue;
            };
            for tab in &win.tabs {
                for handle in session_state::leaf_handles(tab.panes.layout()) {
                    let Some(pane) = tab.panes.get(handle) else {
                        continue;
                    };
                    if pane.ring.is_none_or(|own| own.id != ring) {
                        continue;
                    }
                    members.push(broadcast_menu::Member {
                        pane: pane.id,
                        label: member_label(pane),
                        detail: self.place_label(key, tab),
                        live: self.shows_live(tab, pane),
                        excluded: pane.broadcast_excluded,
                    });
                }
            }
        }
        members
    }

    /// What the broadcast menu of the visible tab shows, and the broadcast it is about.
    fn menu_context(&self) -> (broadcast_menu::Context, Option<RingId>) {
        let tab = self.tab();
        let ring = tab.ring();
        let group_panes = tab.group.as_ref().map(|_| {
            self.scope_tabs(self.w.active)
                .into_iter()
                .map(|index| self.w.tabs[index].panes.len())
                .sum()
        });
        let context = broadcast_menu::Context {
            tab_panes: tab.panes.len(),
            group_panes,
            members: ring.map(|ring| self.menu_members(ring)),
        };
        (context, ring)
    }

    /// Opens the broadcast menu below the broadcast button (Ctrl+Shift+B, the button), or
    /// closes it when it is open.
    pub(crate) fn open_broadcast_menu(&mut self) {
        if self.w.broadcast_menu.take().is_some() {
            return;
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.tab_menu = None;
        let (context, ring) = self.menu_context();
        let anchor = titlebar::broadcast_anchor(self.w.window_width, ring.is_some());
        self.w.broadcast_menu = Some(broadcast_menu::State::new(anchor, &context, ring));
    }

    /// A message of the broadcast menu.
    pub(crate) fn broadcast_menu_message(
        &mut self,
        message: broadcast_menu::Message,
    ) -> Task<Message> {
        match message {
            broadcast_menu::Message::Scroll(rows) => {
                if let Some(state) = &mut self.w.broadcast_menu {
                    broadcast_menu::scroll(state, rows);
                }
                Task::none()
            }
            broadcast_menu::Message::Close => {
                self.w.broadcast_menu = None;
                Task::none()
            }
            broadcast_menu::Message::Choose(choice) => self.broadcast_choice(choice),
        }
    }

    /// Carries out a choice of the broadcast menu (or of the palette). Every choice closes the
    /// menu, except a member's check box: the menu shows the change.
    pub(crate) fn broadcast_choice(&mut self, choice: Choice) -> Task<Message> {
        let ring = self.w.broadcast_menu.as_ref().and_then(|state| state.ring);
        if let Choice::Toggle(pane) = choice {
            self.toggle_excluded(pane);
            let (context, _) = self.menu_context();
            if let Some(state) = &mut self.w.broadcast_menu {
                state.refresh(&context);
            }
            return Task::none();
        }
        self.w.broadcast_menu = None;
        match choice {
            Choice::AllInTab => {
                let ids = tab_pane_ids(self.tab());
                self.start_ring(&ids, true);
            }
            Choice::AllInGroup => self.set_broadcast(self.w.active, true),
            Choice::Stop => {
                if let Some(ring) = ring.or_else(|| self.tab().ring()) {
                    self.stop_ring(ring);
                }
            }
            Choice::Toggle(_) => {}
        }
        Task::none()
    }

    /// Keys of the open broadcast menu (see `broadcast_menu::key`); `None` for any other key,
    /// which closes the menu.
    pub(crate) fn broadcast_menu_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
    ) -> Option<Task<Message>> {
        let state = self.w.broadcast_menu.as_mut()?;
        match broadcast_menu::key(state, key, modifiers) {
            broadcast_menu::Step::Moved => Some(Task::none()),
            broadcast_menu::Step::Choose(choice) => Some(self.broadcast_choice(choice)),
            broadcast_menu::Step::Close => {
                self.w.broadcast_menu = None;
                Some(Task::none())
            }
            broadcast_menu::Step::Other => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::WinKey;
    use iced::widget::pane_grid::Axis;

    fn app() -> App {
        let shell = crate::test_env::shell();
        App::with_shell(Some(shell)).0
    }

    /// The app with a second window (the current one now); returns both keys.
    fn two_windows() -> (App, WinKey, WinKey) {
        let mut app = app();
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        let second = app.open_window_for_test();
        (app, first, second)
    }

    /// An app with a group of `count` `sh` panes opened in tabs 1, 2, … (12 to a tab).
    fn app_with_group(count: usize) -> App {
        let mut app = app();
        let members = (1..=count)
            .map(|i| crate::group::Member {
                title: format!("host-{i}"),
                program: crate::test_env::sh(),
                args: Vec::new(),
                live: false,
                host: None,
                launch: None,
            })
            .collect();
        let _ = app.open_group(
            "DNS".to_owned(),
            members,
            crate::group::DEFAULT_PER_TAB,
            crate::group::Layout::Distributed,
            false,
        );
        app
    }

    fn press(app: &mut App, key: Key, modifiers: Modifiers) {
        let _ = app.update(Message::Key(iced::keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }));
    }

    fn shortcut(app: &mut App) {
        press(
            app,
            Key::Character("B".into()),
            Modifiers::CTRL | Modifiers::SHIFT,
        );
    }

    fn named(app: &mut App, key: iced::keyboard::key::Named) {
        press(app, Key::Named(key), Modifiers::empty());
    }

    fn choose(app: &mut App, choice: Choice) {
        let _ = app.update(Message::BroadcastMenu(broadcast_menu::Message::Choose(
            choice,
        )));
    }

    fn checks(app: &App) -> Vec<Option<bool>> {
        let menu = app.w.broadcast_menu.as_ref().expect("menu open");
        menu.rows.iter().map(|row| row.checked).collect()
    }

    fn first_pane(app: &App, key: WinKey) -> PaneId {
        let win = app.win(key).expect("window");
        tab_pane_ids(win.tab())[0]
    }

    #[test]
    fn a_ring_spans_windows_and_only_its_members_take_part() {
        let (mut app, first, second) = two_windows();
        app.split_focused(Axis::Vertical);
        let (a, b) = (first_pane(&app, first), first_pane(&app, second));
        let c = tab_pane_ids(app.tab())[1];
        let ring = app.start_ring(&[a, b], false);
        assert_eq!(app.ring_scope(ring), [(a, false), (b, false)]);
        // Typing in a member reaches both windows; the other pane of the tab is not a member.
        assert_eq!(app.input_targets(Origin::Typed(b)), [a, b]);
        assert_eq!(app.input_targets(Origin::Typed(c)), [c]);
        assert!(app.tab().broadcasting());
        assert_eq!(app.tab().ring(), Some(ring), "the first member's ring");
        // A picked ring does not grow when a member is split.
        let handle = app.w.locate(b).unwrap().1;
        app.set_focus(handle);
        app.split_focused(Axis::Horizontal);
        assert_eq!(app.ring_scope(ring).len(), 2);
        // Joining another ring leaves the first one.
        let other = app.start_ring(&[a], true);
        assert_eq!(app.ring_scope(ring), [(b, false)]);
        assert_eq!(app.ring_scope(other), [(a, false)]);
        app.stop_ring(ring);
        assert!(app.any_pane(b).unwrap().ring.is_none());
        assert_eq!(app.input_targets(Origin::Typed(b)), [b]);
        assert!(
            app.any_pane(a).unwrap().ring.is_some(),
            "the other ring stays"
        );
    }

    #[test]
    fn the_shortcut_opens_the_menu_whose_default_row_starts_or_stops_the_broadcast() {
        use iced::keyboard::key::Named;
        let mut app = app_with_group(13);
        assert_eq!(app.w.active, 1);
        // The menu opens without changing anything; the shortcut and Escape close it again.
        shortcut(&mut app);
        assert!(app.w.broadcast_menu.is_some() && !app.tab().broadcasting());
        shortcut(&mut app);
        assert!(app.w.broadcast_menu.is_none() && !app.tab().broadcasting());
        shortcut(&mut app);
        named(&mut app, Named::Escape);
        assert!(app.w.broadcast_menu.is_none() && !app.tab().broadcasting());
        // In a group tab Enter starts the group's broadcast, as the shortcut did on its own.
        shortcut(&mut app);
        named(&mut app, Named::Enter);
        assert!(app.w.broadcast_menu.is_none());
        assert!(app.w.tabs[1].broadcasting() && app.w.tabs[2].broadcasting());
        assert!(!app.w.tabs[0].broadcasting());
        assert_eq!(app.input_targets(Origin::Typed(app.focused().id)).len(), 13);
        // Then the default row is "Stop broadcast".
        shortcut(&mut app);
        named(&mut app, Named::Enter);
        assert!(!app.w.tabs[1].broadcasting() && !app.w.tabs[2].broadcasting());
        // The header button opens the same menu.
        let _ = app.update(Message::Title(titlebar::Event::ToggleBroadcast));
        assert!(app.w.broadcast_menu.is_some() && !app.tab().broadcasting());
    }

    #[test]
    fn to_all_panes_in_this_tab_leaves_the_other_tabs_of_the_group_out() {
        let mut app = app_with_group(13);
        shortcut(&mut app);
        choose(&mut app, Choice::AllInTab);
        assert!(app.w.broadcast_menu.is_none());
        assert!(app.w.tabs[1].broadcasting() && !app.w.tabs[2].broadcasting());
        let in_tab = tab_pane_ids(&app.w.tabs[1]);
        assert_eq!(app.input_targets(Origin::Typed(app.focused().id)), in_tab);
        // Stop from the menu ends it.
        shortcut(&mut app);
        choose(&mut app, Choice::Stop);
        assert!(!app.tab().broadcasting());
    }

    #[test]
    fn a_check_box_row_mutes_and_unmutes_a_member_and_keeps_the_menu_open() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        app.set_broadcast(0, true);
        shortcut(&mut app);
        // Heading, two members, "Stop broadcast".
        assert_eq!(checks(&app), [None, Some(true), Some(true), None]);
        choose(&mut app, Choice::Toggle(ids[1]));
        assert_eq!(checks(&app), [None, Some(true), Some(false), None]);
        let menu = app.w.broadcast_menu.as_ref().unwrap();
        assert_eq!(menu.rows[0].label, "Broadcast to 1 of 2 panes");
        assert_eq!(app.input_targets(Origin::Typed(ids[0])), [ids[0]]);
        choose(&mut app, Choice::Toggle(ids[1]));
        assert_eq!(checks(&app), [None, Some(true), Some(true), None]);
        assert_eq!(app.input_targets(Origin::Typed(ids[0])), ids);
        assert!(app.w.broadcast_menu.is_some());
    }

    #[test]
    fn stop_ends_the_broadcast_in_every_tab_of_the_group() {
        let mut app = app_with_group(13);
        app.set_broadcast(1, true);
        app.select_tab(2);
        shortcut(&mut app);
        choose(&mut app, Choice::Stop);
        assert!(app.w.tabs.iter().all(|tab| !tab.broadcasting()));
    }

    #[test]
    fn only_members_of_a_broadcast_are_offered_to_leave_it_in_the_context_menu() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        app.start_ring(&ids[..1], false);
        let context = |app: &mut App, id| {
            let _ = app.update(Message::View(
                id,
                crate::view::ViewEvent::ContextMenu {
                    position: iced::Point::ORIGIN,
                    block: None,
                },
            ));
            app.w.menu.and_then(|menu| menu.broadcast)
        };
        assert_eq!(context(&mut app, ids[0]), Some((ids[0], false)));
        assert_eq!(context(&mut app, ids[1]), None);
    }

    #[test]
    fn a_whole_ring_takes_in_panes_split_off_its_members() {
        let mut app = app();
        app.set_broadcast(0, true);
        let before = tab_pane_ids(app.tab());
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        assert_eq!(ids.len(), before.len() + 1);
        let ring = app.tab().ring().unwrap();
        assert_eq!(app.ring_scope(ring).len(), ids.len());
        assert_eq!(app.input_targets(Origin::InputLine(app.tab().id)), ids);
    }

    #[test]
    fn stopping_a_ring_closes_the_input_lines_of_its_tabs_in_every_window() {
        let (mut app, first, second) = two_windows();
        let (a, b) = (first_pane(&app, first), first_pane(&app, second));
        let ring = app.start_ring(&[a, b], false);
        // The input line of the second window's tab sends to both windows.
        let _ = app.toggle_input_line();
        let tab = app.tab().id;
        assert!(app.w.input_line_focused);
        assert_eq!(app.input_targets(Origin::InputLine(tab)), [a, b]);
        assert!(app.make_acting(first));
        app.stop_ring(ring);
        assert!(app.make_acting(second));
        assert!(app.tab().input_line.is_none());
        assert!(!app.w.input_line_focused);
        assert!(app.input_targets(Origin::InputLine(tab)).is_empty());
    }
}
