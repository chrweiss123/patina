// SPDX-License-Identifier: GPL-3.0-or-later
//! Broadcast in the application: which panes take part in which broadcast (their rings, see
//! `broadcast::Ring`), across tabs and windows.
//!
//! A ring is a broadcast: every pane in any window whose `ring` names it, in display order
//! (windows in the order they were opened, tabs in strip order, panes in layout order).
//! `set_ring` is the only place that changes a pane's ring; it keeps the header rows (the
//! broadcast pill) and the input lines in step.

use std::collections::HashSet;

use crate::broadcast::{self, Origin, Ring, RingId};
use crate::session::PaneId;
use crate::view::CellMetrics;
use crate::{session_state, App, Tab};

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
