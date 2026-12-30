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
use iced::{Element, Task};

use crate::i18n::fill;
use crate::keymap::Action;
use crate::modules::broadcast::filter::{self as broadcast_filter, Facts};
use crate::modules::broadcast::history as broadcast_history;
use crate::modules::broadcast::menu::{self as broadcast_menu, Choice};
use crate::modules::broadcast::pick::{self as broadcast_pick, Clicks, Outcome, PickRow};
use crate::modules::broadcast::ring::{self as broadcast, Origin, Ring, RingId};
use crate::modules::broadcast::save::{self as broadcast_save, SaveCard};
use crate::modules::broadcast::saved as broadcast_saved;
use crate::session::PaneId;
use crate::urlhost;
use crate::view::CellMetrics;
use crate::windows::{self, WinKey};
use crate::{cleantext, clock, guard, settings_selections, settings_ui, titlebar};
use crate::{compare_app, compare_card};
use crate::{App, Message, Pane, Tab};

/// Longest pane label in the broadcast menu and the selection, in characters.
const LABEL_CHARS: usize = 40;
/// Longest tab title beside it, in characters.
const TAB_CHARS: usize = 28;
/// Longest command a row of the broadcast menu shows, in characters.
const COMMAND_CHARS: usize = 48;

/// A card of the broadcast over the window (one at a time).
pub(crate) enum Card {
    /// "Save selection…".
    Save(SaveCard),
    /// The result of comparing the outputs (see `compare_app.rs`).
    Result(compare_card::State),
}

/// A message of a broadcast card.
#[derive(Clone, Debug)]
pub(crate) enum CardMsg {
    Save(broadcast_save::Msg),
    Result(compare_card::Msg),
}

/// The open broadcast card as a layer over the window (`None`: nothing to show).
pub(crate) fn card_view<'a>(
    card: &'a Card,
    compare: &'a compare_app::Compare,
    anim: f32,
) -> Option<Element<'a, Message>> {
    match card {
        Card::Save(card) => Some(
            card.view(anim)
                .map(|msg| Message::BroadcastCard(CardMsg::Save(msg))),
        ),
        Card::Result(state) => compare_app::card_view(state, compare, anim),
    }
}

/// The panes of `tab` in layout order.
pub(crate) fn tab_pane_ids(tab: &Tab) -> Vec<PaneId> {
    tab.ordered_panes().map(|pane| pane.id).collect()
}

/// The panes input from `source` (`None`: the input line) goes to, among the members of its
/// broadcast (`active`: it has one), in display order (see `broadcast::targets`). Ended and
/// disconnected panes have no process to write to and are left out.
fn running_targets<'a>(
    source: Option<&'a Pane>,
    active: bool,
    members: &[&'a Pane],
) -> Vec<&'a Pane> {
    let scope: Vec<(PaneId, bool)> = members
        .iter()
        .map(|pane| (pane.id, pane.broadcast_excluded))
        .collect();
    broadcast::targets(source.map(|pane| pane.id), active, &scope)
        .into_iter()
        .filter_map(|id| {
            members
                .iter()
                .copied()
                .chain(source)
                .find(|pane| pane.id == id)
        })
        .filter(|pane| pane.status.is_running())
        .collect()
}

impl Tab {
    /// The panes of the tab, each with whether it is the maximised one (what `change_strip`
    /// needs to know).
    pub(crate) fn panes_mut_flagged(&mut self) -> impl Iterator<Item = (bool, &mut Pane)> {
        let maximised = self.panes.maximized();
        self.panes
            .iter_mut()
            .map(move |(handle, pane)| (maximised == Some(handle), pane))
    }
}

/// The panes of a tab that is taken out of its window (moved to another one) leave their
/// broadcasts.
pub(crate) fn leave_rings(tab: &mut Tab, metrics: CellMetrics) {
    for (maximised, pane) in tab.panes_mut_flagged() {
        if pane.ring.is_none() {
            continue;
        }
        pane.change_strip(maximised, metrics, |pane| pane.ring = None);
    }
}

/// How many panes of `tab` receive a broadcast (`None`: none of them takes part in one), for
/// the count chip of its tab.
pub(crate) fn receiving(tab: &Tab) -> Option<usize> {
    tab.broadcasting().then(|| {
        tab.panes
            .iter()
            .filter(|(_, pane)| pane.ring.is_some() && !pane.broadcast_excluded)
            .count()
    })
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

/// How the selection names a pane: the name given to it, else the title its program set,
/// else `#id`; on one line, whole (the patterns see all of it; rows shorten it for display).
fn pick_name(pane: &Pane) -> String {
    let name = pane
        .name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| Some(pane.title.clone()).filter(|title| !title.trim().is_empty()))
        .unwrap_or_else(|| format!("#{}", pane.id));
    cleantext::one_line(&name)
}

impl App {
    /// Every member of the ring `ring` with its "excluded" flag, in display order, over all
    /// windows.
    pub(crate) fn ring_scope(&self, ring: RingId) -> Vec<(PaneId, bool)> {
        self.ring_members(ring)
            .map(|pane| (pane.id, pane.broadcast_excluded))
            .collect()
    }

    /// Every member of the ring `ring`, in display order, over all windows.
    pub(crate) fn ring_members(&self, ring: RingId) -> impl Iterator<Item = &Pane> {
        self.panes_in_display_order()
            .map(|(_, _, pane)| pane)
            .filter(move |pane| pane.ring.is_some_and(|own| own.id == ring))
    }

    /// The panes input from `origin` goes to (see `broadcast::targets`), in any window. Ended
    /// and disconnected panes have no process to write to and are left out.
    pub(crate) fn input_targets(&self, origin: Origin) -> Vec<PaneId> {
        let (ring, source) = match origin {
            Origin::Typed(id)
            | Origin::Paste(id)
            | Origin::Snippet(id, _)
            | Origin::Plugin(id, _)
            | Origin::Editor(id) => match self.any_pane(id) {
                Some(pane) => (pane.ring.map(|ring| ring.id), Some(pane)),
                None => return Vec::new(),
            },
            Origin::InputLine(tab) => match self.any_tab(tab) {
                Some(tab) => (tab.ring(), None),
                None => return Vec::new(),
            },
        };
        let members: Vec<&Pane> = ring
            .map(|ring| self.ring_members(ring).collect())
            .unwrap_or_default();
        running_targets(source, ring.is_some(), &members)
            .into_iter()
            .map(|pane| pane.id)
            .collect()
    }

    /// What the input line of a tab whose broadcast has the members `members` (see
    /// `ring_members`) shows: how many panes its input goes to, and how many of those look
    /// live. It is drawn with every frame, so it does not look at the panes' processes (see
    /// `looks_live`).
    pub(crate) fn input_line_counts(&self, members: &[&Pane]) -> (usize, usize) {
        let targets = running_targets(None, true, members);
        let live = targets.iter().filter(|pane| self.looks_live(pane)).count();
        (targets.len(), live)
    }

    /// Whether the live host question of some window holds input back for one of `targets`.
    /// Its "Run" sends what it showed, so meanwhile nothing else may reach those panes: a
    /// broadcast spans windows, and keys from another window would change the line it runs.
    pub(crate) fn input_held(&self, targets: &[PaneId]) -> bool {
        self.windows().any(|win| {
            win.pending_run
                .as_ref()
                .is_some_and(|pending| pending.targets.iter().any(|id| targets.contains(id)))
        })
    }

    /// Input for `targets` that a question in another window holds back is dropped, with a
    /// hint in this window; whether it was.
    pub(crate) fn held_elsewhere(&mut self, targets: &[PaneId]) -> bool {
        if !self.input_held(targets) {
            return false;
        }
        self.show_toast(
            crate::modules::mt("broadcast", "a-question-about-these-panes-is-open-in").to_owned(),
        );
        true
    }

    /// Puts the panes `ids` (in any window) into `ring`, or takes them out of their ring
    /// (`None`). A pane leaves the ring it was in. The header rows follow (the broadcast pill),
    /// and input lines of tabs that no longer broadcast close.
    pub(crate) fn set_ring(&mut self, ids: &[PaneId], ring: Option<Ring>) {
        // The one door into a broadcast: while the module is off, nothing joins one.
        if ring.is_some() && !self.modules.is_enabled(super::ID) {
            return;
        }
        let wanted: HashSet<PaneId> = ids.iter().copied().collect();
        let metrics = self.metrics;
        for tab in windows::all_tabs_mut(&mut self.w, &mut self.parked) {
            for (maximised, pane) in tab.panes_mut_flagged() {
                // A tunnel console or a plugin view never takes part in a broadcast.
                if !wanted.contains(&pane.id)
                    || pane.ring == ring
                    || (ring.is_some() && (pane.is_tunnel() || pane.is_content_only()))
                {
                    continue;
                }
                pane.change_strip(maximised, metrics, |pane| pane.ring = ring);
            }
        }
        self.prune_input_lines();
    }

    /// Ends every broadcast in every window and closes what belongs to one: the input lines, the
    /// menu, the selection card, click mode, a paste question. Marks of panes that were left out
    /// stay (they show again when a pane takes part once more).
    pub(crate) fn broadcast_end_all(&mut self) {
        let members: Vec<PaneId> = self
            .panes_in_display_order()
            .filter(|(_, _, pane)| pane.ring.is_some())
            .map(|(_, _, pane)| pane.id)
            .collect();
        self.set_ring(&members, None);
        self.pick_click = None;
        for win in self.windows_mut() {
            win.broadcast_menu = None;
            win.broadcast_pick = None;
            win.broadcast_card = None;
            win.pending_paste = None;
            win.input_line_focused = false;
        }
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
        let ids: Vec<PaneId> = self.ring_members(ring).map(|pane| pane.id).collect();
        self.set_ring(&ids, None);
    }

    /// Closes the input lines of tabs without a broadcast; a window whose visible tab has no
    /// input line any more gives the keys back to its terminal.
    pub(crate) fn prune_input_lines(&mut self) {
        // The patterns and the comparison of broadcasts that ended are forgotten.
        if !self.ring_patterns.is_empty() || self.compare.ring.is_some() {
            let alive: HashSet<RingId> = self
                .windows()
                .flat_map(|win| win.tabs.iter())
                .flat_map(|tab| tab.panes.iter())
                .filter_map(|(_, pane)| pane.ring.map(|ring| ring.id))
                .collect();
            self.ring_patterns.retain(|ring, _| alive.contains(ring));
            self.compare_ring_check(|ring| alive.contains(&ring));
        }
        for win in self.windows_mut() {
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
        self.pane_facts(tab, pane).live
    }

    /// Whether `host` is a live host: it fits the live pattern or carries the tag `live`.
    pub(crate) fn is_live_host(&self, host: &str) -> bool {
        guard::is_live(host, &self.settings.broadcast.live_pattern)
            || self.inventory.is_live_tagged(host)
    }

    /// Whether `pane` looks live without asking its processes: it was opened for a live host,
    /// or its host or the host its prompt shows matches the live pattern.
    fn looks_live(&self, pane: &Pane) -> bool {
        pane.live
            || pane
                .host
                .as_deref()
                .is_some_and(|host| self.is_live_host(host))
            || pane
                .prompt
                .current()
                .is_some_and(|identity| self.is_live_host(&identity.host))
    }

    /// Whether the live host guard asks before a dangerous command reaches `pane`: whenever
    /// Patina shows it as live (the red count of the input line, the LIVE mark of the menu and
    /// the selection), so what `looks_live` says, or the ssh/tsh started in its shell goes to a
    /// live host.
    pub(crate) fn guard_live(&self, pane: &Pane) -> bool {
        self.looks_live(pane) || self.runs_live_connection(pane)
    }

    /// Whether the ssh/tsh in the foreground of a shell pane (one not opened for a host) goes to
    /// a live host. Reads `/proc`: asked only when a dangerous command was found.
    fn runs_live_connection(&self, pane: &Pane) -> bool {
        pane.host.is_none()
            && pane
                .foreground_connection()
                .is_some_and(|seen| self.is_live_host(&seen.host))
    }

    /// What the pattern filter of the selection knows about `pane` (of `tab`).
    pub(crate) fn pane_facts(&self, tab: &Tab, pane: &Pane) -> Facts {
        let hosts = self.scope_target(tab, pane).hosts;
        let live = pane.live || hosts.iter().any(|host| self.is_live_host(host));
        let labels = hosts
            .iter()
            .filter_map(|host| self.inventory.labels_of(host))
            .flat_map(|l| crate::modules::broadcast::filter::labels_of(&l.tags, &l.groups))
            .collect();
        Facts {
            name: pick_name(pane),
            hosts,
            live,
            labels,
        }
    }

    /// Every pane of every window as the selection lists it; checked: the receiving members
    /// of `ring`.
    fn pick_rows(&self, ring: Option<RingId>) -> Vec<PickRow> {
        // The place is worked out once per tab.
        let mut place = (None, String::new());
        let mut rows = Vec::new();
        for (key, tab, pane) in self.panes_in_display_order() {
            if place.0 != Some(tab.id) {
                place = (Some(tab.id), self.place_label(key, tab));
            }
            let facts = self.pane_facts(tab, pane);
            let user_host = pane
                .prompt
                .current()
                .map(crate::userhost::Identity::label)
                .or_else(|| facts.hosts.first().cloned())
                .unwrap_or_default();
            let member = ring.is_some_and(|ring| {
                pane.ring.is_some_and(|own| own.id == ring) && !pane.broadcast_excluded
            });
            rows.push(PickRow {
                pane: pane.id,
                place: place.1.clone(),
                name: urlhost::truncate_middle(&facts.name, LABEL_CHARS),
                user_host,
                facts,
                checked: member,
            });
        }
        rows
    }

    /// Opens the card that chooses panes from all windows: for a new broadcast, or for
    /// `editing` (pre-checked with its receiving members).
    pub(crate) fn open_broadcast_pick(&mut self, editing: Option<RingId>) -> Task<Message> {
        self.pick_click = None;
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        self.w.tab_menu = None;
        self.w.picker = None;
        let state = broadcast_pick::State::new(self.pick_rows(editing), editing);
        let focus = iced::widget::operation::focus(state.filter_id.clone());
        self.w.broadcast_pick = Some(state);
        focus
    }

    /// A message of the selection card.
    pub(crate) fn broadcast_pick_message(&mut self, message: broadcast_pick::Msg) -> Task<Message> {
        match message {
            broadcast_pick::Msg::ClickPane(pane) => {
                if let Some(clicks) = &mut self.pick_click {
                    clicks.toggle(pane);
                }
                return Task::none();
            }
            broadcast_pick::Msg::ClickApply => {
                self.click_apply();
                return Task::none();
            }
            broadcast_pick::Msg::ClickCancel => {
                self.pick_click = None;
                return Task::none();
            }
            _ => {}
        }
        let scrolled = matches!(message, broadcast_pick::Msg::Scrolled(_));
        let Some(state) = self.w.broadcast_pick.as_mut() else {
            return Task::none();
        };
        let outcome = state.update(message);
        if scrolled {
            return Task::none();
        }
        self.pick_outcome(outcome)
    }

    /// Keys while the selection card is open; none of them reaches a shell. `captured`: its
    /// filter field has handled the key already. The broadcast shortcut closes the card; zoom
    /// keeps working.
    pub(crate) fn broadcast_pick_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        captured: bool,
    ) -> Task<Message> {
        let action = self.key_action(key, modifiers, text);
        let menu_key = self
            .key_command(key, modifiers, text)
            .is_some_and(|(id, _)| id.as_str() == "broadcast.menu");
        let Some(state) = self.w.broadcast_pick.as_mut() else {
            return Task::none();
        };
        if let Some(outcome) = state.key(key, modifiers) {
            return self.pick_outcome(outcome);
        }
        match action {
            // The shortcut of the broadcast menu closes the card as well.
            _ if menu_key => {
                self.w.broadcast_pick = None;
                Task::none()
            }
            Some(action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomReset)) => {
                self.run_action(action)
            }
            // Typing while the filter does not have the focus (after a click elsewhere).
            _ if !captured && !matches!(key, Key::Named(_)) => {
                iced::widget::operation::focus(state.filter_id.clone())
            }
            _ => Task::none(),
        }
    }

    /// Acts on what the selection card asks for.
    fn pick_outcome(&mut self, outcome: Outcome) -> Task<Message> {
        let Some(state) = self.w.broadcast_pick.as_mut() else {
            return Task::none();
        };
        let focus = iced::widget::operation::focus(state.filter_id.clone());
        match outcome {
            // A button or a row took the focus from the filter field: back into it.
            Outcome::Nothing => focus,
            Outcome::Moved => {
                let Some(offset) = state.scroll_target() else {
                    return focus;
                };
                state.view.offset = offset;
                Task::batch([
                    focus,
                    iced::widget::operation::scroll_to(
                        broadcast_pick::LIST,
                        iced::widget::operation::AbsoluteOffset { x: 0.0, y: offset },
                    ),
                ])
            }
            Outcome::Filtered => {
                state.view.offset = 0.0;
                Task::batch([
                    focus,
                    iced::widget::operation::scroll_to(
                        broadcast_pick::LIST,
                        iced::widget::operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                    ),
                ])
            }
            Outcome::Cancel => {
                self.w.broadcast_pick = None;
                Task::none()
            }
            Outcome::Apply { panes, editing } => {
                let patterns = state.patterns().to_vec();
                self.w.broadcast_pick = None;
                self.pick_apply(&panes, editing);
                self.remember_patterns(&panes, patterns);
                Task::none()
            }
            Outcome::Click(clicks) => {
                self.start_click_mode(clicks);
                Task::none()
            }
        }
    }

    /// Click mode starts (it replaces an open selection card): every pane of every window
    /// takes a click to choose it; `clicks` holds those chosen already.
    pub(crate) fn start_click_mode(&mut self, clicks: Clicks) {
        for win in self.windows_mut() {
            win.broadcast_pick = None;
            win.broadcast_menu = None;
            win.menu = None;
        }
        self.pick_click = Some(clicks);
    }

    /// Click mode for the broadcast `editing` (its receiving members chosen), or for a new one.
    fn click_mode_for(&mut self, editing: Option<RingId>) {
        let chosen = editing
            .map(|ring| self.ring_scope(ring))
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, excluded)| !excluded)
            .map(|(pane, _)| pane)
            .collect();
        self.start_click_mode(Clicks { chosen, editing });
    }

    /// How many panes click mode has chosen that are still open.
    pub(crate) fn click_count(&self, clicks: &Clicks) -> usize {
        clicks
            .chosen
            .iter()
            .filter(|id| self.any_pane(**id).is_some())
            .count()
    }

    /// Ends click mode and makes the chosen panes the broadcast; without one (still open)
    /// click mode goes on.
    pub(crate) fn click_apply(&mut self) {
        let Some(clicks) = &self.pick_click else {
            return;
        };
        if self.click_count(clicks) == 0 {
            return;
        }
        let Some(clicks) = self.pick_click.take() else {
            return;
        };
        let panes: Vec<PaneId> = clicks.chosen.into_iter().collect();
        self.pick_apply(&panes, clicks.editing);
    }

    /// Keys in click mode, in any window: Enter applies, Escape cancels, switching tabs and
    /// zooming work; every other key is swallowed, so none reaches a shell.
    pub(crate) fn click_mode_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Task<Message> {
        let plain = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
        match key {
            Key::Named(iced::keyboard::key::Named::Enter) if plain => {
                self.click_apply();
                return Task::none();
            }
            Key::Named(iced::keyboard::key::Named::Escape) => {
                self.pick_click = None;
                return Task::none();
            }
            _ => {}
        }
        match self.key_action(key, modifiers, text) {
            Some(
                action @ (Action::NextTab
                | Action::PrevTab
                | Action::ZoomIn
                | Action::ZoomOut
                | Action::ZoomReset),
            ) => self.run_action(action),
            _ => Task::none(),
        }
    }

    /// Makes `panes` (those still open) the broadcast `editing` (former members that are not
    /// among them leave it), or a new one. They all receive: none is left out. A picked
    /// broadcast does not take in panes split off later.
    pub(crate) fn pick_apply(&mut self, panes: &[PaneId], editing: Option<RingId>) {
        let open: Vec<PaneId> = panes
            .iter()
            .copied()
            .filter(|id| self.any_pane(*id).is_some())
            .collect();
        if open.is_empty() {
            return;
        }
        let former = editing
            .map(|ring| self.ring_scope(ring))
            .unwrap_or_default();
        match editing {
            Some(id) if !former.is_empty() => {
                // Joining first: a tab keeps its input line when one member replaces another.
                self.set_ring(&open, Some(Ring { id, whole: false }));
                let leaving: Vec<PaneId> = former
                    .into_iter()
                    .map(|(pane, _)| pane)
                    .filter(|pane| !open.contains(pane))
                    .collect();
                self.set_ring(&leaving, None);
            }
            _ => {
                self.start_ring(&open, false);
            }
        }
        for id in open {
            if let Some(pane) = self.any_pane_mut(id) {
                if pane.broadcast_excluded {
                    pane.broadcast_excluded = false;
                    pane.cache.clear();
                }
            }
        }
    }

    /// The patterns typed for the broadcast `panes` now make up (for "Save selection…"); no
    /// pattern keeps those it had.
    fn remember_patterns(&mut self, panes: &[PaneId], patterns: Vec<String>) {
        if patterns.is_empty() {
            return;
        }
        let ring = panes
            .iter()
            .find_map(|id| self.any_pane(*id).and_then(|pane| pane.ring));
        if let Some(ring) = ring {
            self.ring_patterns.insert(ring.id, patterns);
        }
    }

    /// Every pane of every window with what the filters know about it, in display order.
    pub(crate) fn all_facts(&self) -> Vec<(PaneId, Facts)> {
        self.panes_in_display_order()
            .map(|(_, tab, pane)| (pane.id, self.pane_facts(tab, pane)))
            .collect()
    }

    /// The saved selections as the broadcast menu lists them: how many open panes each
    /// takes in, and whether one of them is live (only for the rows it shows).
    fn menu_saved(&self) -> Vec<broadcast_menu::Saved> {
        if self.selections.list.is_empty() {
            return Vec::new();
        }
        let facts = self.all_facts();
        self.selections
            .list
            .iter()
            .enumerate()
            .map(|(index, selection)| {
                let label =
                    urlhost::truncate_middle(&cleantext::one_line(&selection.name), LABEL_CHARS);
                if index >= broadcast_menu::MAX_SAVED_ROWS {
                    return broadcast_menu::Saved {
                        label,
                        ..broadcast_menu::Saved::default()
                    };
                }
                let found = broadcast_saved::resolve(selection, &facts);
                let live = facts
                    .iter()
                    .any(|(pane, facts)| facts.live && found.panes.contains(pane));
                let detail = match found.panes.len() {
                    0 => crate::modules::mt("broadcast", "no-open-pane").to_owned(),
                    1 => crate::modules::mt("broadcast", "t-1-open-pane").to_owned(),
                    count => crate::modules::mta(
                        "broadcast",
                        "count-open-panes",
                        &[("count", &count.to_string())],
                    ),
                };
                broadcast_menu::Saved {
                    label,
                    detail,
                    live,
                }
            })
            .collect()
    }

    /// Starts a broadcast over the open panes the saved selection `name` takes in. Nothing
    /// is connected: hosts without an open pane are only counted, in a short hint.
    pub(crate) fn apply_selection(&mut self, name: &str) {
        let Some(selection) = self.selections.find(name).cloned() else {
            return;
        };
        let found = broadcast_saved::resolve(&selection, &self.all_facts());
        let shown = crate::hosts::printable(&selection.name);
        if found.panes.is_empty() {
            self.show_toast(crate::modules::mta(
                "broadcast",
                "no-open-pane-matches-name",
                &[("name", &shown)],
            ));
            return;
        }
        self.pick_apply(&found.panes, None);
        self.remember_patterns(&found.panes, selection.patterns.clone());
        if found.missing > 0 {
            let template = if found.missing == 1 {
                crate::modules::mtt("broadcast", "t-1-host-of-name-is-not-open")
            } else {
                crate::modules::mtt("broadcast", "count-hosts-of-name-are-not-open")
            };
            self.show_toast(fill(
                template,
                &[("count", &found.missing.to_string()), ("name", &shown)],
            ));
        }
    }

    /// Opens "Save selection…" for the broadcast `ring`: the first host of each receiving
    /// member and the patterns typed for it.
    fn open_save_card(&mut self, ring: RingId) -> Task<Message> {
        let patterns = self.ring_patterns.get(&ring).cloned().unwrap_or_default();
        let mut hosts: Vec<String> = Vec::new();
        let mut left_out = 0;
        // Only the receiving members are looked at (`pane_facts` may read /proc).
        for (_, tab, pane) in self.panes_in_display_order().filter(|(_, _, pane)| {
            pane.ring.is_some_and(|own| own.id == ring) && !pane.broadcast_excluded
        }) {
            let facts = self.pane_facts(tab, pane);
            match facts
                .hosts
                .first()
                .and_then(|host| broadcast_saved::clean_host(host))
            {
                Some(host) => {
                    if !hosts.contains(&host) {
                        hosts.push(host);
                    }
                }
                None if !patterns
                    .iter()
                    .any(|pattern| broadcast_filter::matches(pattern, &facts)) =>
                {
                    left_out += 1;
                }
                None => {}
            }
        }
        hosts.truncate(broadcast_saved::MAX_HOSTS);
        let known = self
            .selections
            .list
            .iter()
            .map(|selection| selection.name.clone())
            .collect();
        self.w.broadcast_menu = None;
        self.w.broadcast_card = Some(Card::Save(SaveCard::new(
            &hosts, &patterns, left_out, known,
        )));
        SaveCard::focus_first().map(|msg| Message::BroadcastCard(CardMsg::Save(msg)))
    }

    /// A message of a broadcast card.
    pub(crate) fn broadcast_card_message(&mut self, message: CardMsg) -> Task<Message> {
        match message {
            CardMsg::Save(msg) => {
                let Some(Card::Save(card)) = self.w.broadcast_card.as_mut() else {
                    return Task::none();
                };
                let outcome = card.update(msg);
                self.save_card_outcome(outcome);
            }
            CardMsg::Result(msg) => {
                if matches!(self.w.broadcast_card, Some(Card::Result(_))) {
                    return self.compare_card_message(msg);
                }
            }
        }
        Task::none()
    }

    /// Keys while a broadcast card is open (`captured`: a field took the key already);
    /// none of them reaches a shell.
    pub(crate) fn broadcast_card_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        match self.w.broadcast_card.as_mut() {
            Some(Card::Save(card)) => {
                let (outcome, task) = card.key(key, modifiers);
                self.save_card_outcome(outcome);
                task.map(|msg| Message::BroadcastCard(CardMsg::Save(msg)))
            }
            // The result card only reads: Escape and Enter close it.
            Some(Card::Result(_)) => match key {
                Key::Named(
                    iced::keyboard::key::Named::Escape | iced::keyboard::key::Named::Enter,
                ) => self.compare_card_message(compare_card::Msg::Close),
                _ => Task::none(),
            },
            None => Task::none(),
        }
    }

    fn save_card_outcome(&mut self, outcome: broadcast_save::Outcome) {
        match outcome {
            broadcast_save::Outcome::Nothing => {}
            broadcast_save::Outcome::Cancel => self.w.broadcast_card = None,
            broadcast_save::Outcome::Save(selection) => {
                let name = crate::hosts::printable(&selection.name);
                let result = self.selections.upsert(selection);
                self.selection_notices();
                match result {
                    Ok(()) => {
                        self.w.broadcast_card = None;
                        self.show_toast(crate::modules::mta(
                            "broadcast",
                            "saved-name",
                            &[("name", &name)],
                        ));
                    }
                    Err(err) => {
                        if let Some(Card::Save(card)) = &mut self.w.broadcast_card {
                            card.error = Some(err);
                        }
                    }
                }
                // Saved, or the file was read again.
                self.selections_changed();
            }
        }
    }

    /// The saved selections changed (saved, edited in the settings, the file changed): the
    /// open broadcast menus (whose rows count them) close, the settings page shows the list.
    fn selections_changed(&mut self) {
        for win in self.windows_mut() {
            win.broadcast_menu = None;
        }
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.selections.show(&self.selections.list);
        }
    }

    /// Shows what the store has to say about the last change (a backup it made, the file it
    /// read again).
    fn selection_notices(&mut self) {
        for notice in self.selections.take_notices() {
            self.add_notice(notice);
        }
    }

    /// Reads the saved selections again when their file changed on disk.
    pub(crate) fn reload_selections(&mut self) {
        let Some(notices) = self.selections.reload() else {
            return;
        };
        for notice in notices {
            self.add_notice(notice);
        }
        self.selections_changed();
    }

    /// What the broadcast sections of the settings ask for.
    pub(crate) fn broadcast_settings_request(
        &mut self,
        request: settings_selections::Request,
    ) -> Task<Message> {
        match request {
            settings_selections::Request::Selections(list) => {
                let result = self.selections.put(list);
                self.selection_notices();
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.selections.saved(result, &self.selections.list);
                }
                self.selections_changed();
            }
            settings_selections::Request::ClearHistory => {
                if let Some(error) = self.broadcast_history.clear() {
                    self.add_notice(error);
                }
                for win in self.windows_mut() {
                    win.broadcast_menu = None;
                }
            }
        }
        Task::none()
    }

    /// Whether one of `targets` (in any window) waits for a password: its terminal modes say so
    /// (`Session::echo_hidden`, a local `sudo` or ssh's own prompt), or its cursor row is a
    /// password prompt (`broadcast_history::asks_secret`, also `sudo` on the far side of ssh).
    pub(crate) fn waits_for_secret(&self, targets: &[PaneId]) -> bool {
        targets
            .iter()
            .filter_map(|id| self.any_pane(*id))
            .any(|pane| {
                pane.session.echo_hidden()
                    || broadcast_history::asks_secret(&pane.session.cursor_row_text())
            })
    }

    /// Keeps a command of the input line in the broadcast history, once it reached `reached`
    /// (see `deliver`; `bytes` are what the panes got, Enter at the end).
    pub(crate) fn remember_command(&mut self, reached: &[PaneId], bytes: &[u8]) {
        if reached.is_empty() {
            return;
        }
        let command = String::from_utf8_lossy(bytes.strip_suffix(b"\r").unwrap_or(bytes));
        let hosts = reached
            .iter()
            .take(broadcast_history::MAX_HOSTS)
            .filter_map(|id| self.any_pane(*id))
            .map(Self::pane_label)
            .collect();
        let (_, error) =
            self.broadcast_history
                .record(clock::now_secs(), &command, hosts, reached.len());
        if let Some(error) = error {
            self.add_notice(error);
        }
    }

    /// Follows the setting "Keep the broadcast history after a restart": writes the file when
    /// it is switched on, deletes it when it is switched off (only stops writing it without
    /// `tidy`: see `broadcast_history::History::set_file`).
    pub(crate) fn sync_history_file(&mut self, tidy: bool) {
        let on = self.settings.broadcast.history_file;
        if let Some(error) = self.broadcast_history.set_file(on, tidy) {
            self.add_notice(error);
        }
    }

    /// "19:49 · 6 hosts": when a command of the history was sent (local time), and to how
    /// many panes.
    fn history_detail(entry: &broadcast_history::Entry) -> String {
        let time = clock::fmt_hm(entry.at, clock::local_offset(entry.at));
        let template = if entry.panes == 1 {
            crate::modules::mtt("broadcast", "time-1-host")
        } else {
            crate::modules::mtt("broadcast", "time-count-hosts")
        };
        fill(
            template,
            &[("time", &time), ("count", &entry.panes.to_string())],
        )
    }

    /// The newest commands of the broadcast history as the broadcast menu lists them.
    fn menu_recent(&self) -> Vec<broadcast_menu::Recent> {
        self.broadcast_history
            .entries()
            .take(broadcast_menu::MAX_RECENT_ROWS)
            .map(|entry| broadcast_menu::Recent {
                label: cleantext::one_line_max(&entry.command, COMMAND_CHARS),
                detail: Self::history_detail(entry),
                seq: entry.seq,
            })
            .collect()
    }

    /// The broadcast history for the command palette (all of it, newest first).
    pub(crate) fn palette_history(&self) -> Vec<crate::palette_entries::HistoryInfo> {
        self.broadcast_history
            .entries()
            .map(|entry| crate::palette_entries::HistoryInfo {
                seq: entry.seq,
                command: entry.command.clone(),
                detail: Self::history_detail(entry),
            })
            .collect()
    }

    /// Puts a command of the broadcast history into the visible tab's input line, opening it
    /// if needed (like Ctrl+Shift+I: a tab without a broadcast gets one over all its panes,
    /// which the bar shows). Never sends: Enter in the field does. While a question is open it
    /// waits, and a notice says so.
    pub(crate) fn recall_into_input_line(&mut self, command: String) -> Task<Message> {
        if self.w.pending_run.is_some() || self.w.pending_close.is_some() {
            // The question decides first; the command stays in the history.
            self.show_toast(
                crate::modules::mt("broadcast", "answer-the-open-question-first").to_owned(),
            );
            return Task::none();
        }
        if self.tab().input_line.is_none() {
            let _ = self.toggle_input_line();
        }
        let Some(line) = self.tab_mut().input_line.as_mut() else {
            return Task::none();
        };
        line.value = command;
        let id = line.id.clone();
        self.w.input_line_focused = true;
        Task::batch([
            iced::widget::operation::focus(id.clone()),
            iced::widget::operation::move_cursor_to_end(id),
        ])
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
        // The dropdown window has no number (as in the search in all panes): hidden, it is
        // not among the windows "Window N" counts.
        if self.win(window).is_some_and(|win| win.dropdown) {
            return crate::modules::mta("broadcast", "dropdown-tab", &[("tab", &title)]);
        }
        let number = self
            .shown_keys()
            .iter()
            .position(|key| *key == window)
            .map_or(1, |index| index + 1);
        crate::modules::mta(
            "broadcast",
            "window-n-tab",
            &[("n", &number.to_string()), ("tab", &title)],
        )
    }

    /// The members of the ring `ring` as the broadcast menu lists them.
    fn menu_members(&self, ring: RingId) -> Vec<broadcast_menu::Member> {
        self.panes_in_display_order()
            .filter(|(_, _, pane)| pane.ring.is_some_and(|own| own.id == ring))
            .map(|(key, tab, pane)| broadcast_menu::Member {
                pane: pane.id,
                label: member_label(pane),
                detail: self.place_label(key, tab),
                live: self.shows_live(tab, pane),
                excluded: pane.broadcast_excluded,
                running: pane.status.is_running(),
            })
            .collect()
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
            saved: if ring.is_none() {
                self.menu_saved()
            } else {
                Vec::new()
            },
            recent: self.menu_recent(),
            result: self.compare.has_result_for(ring),
        };
        (context, ring)
    }

    /// Opens the broadcast menu below the broadcast button (Ctrl+Shift+B, the button), or
    /// closes it when it is open.
    ///
    /// The menu takes the keys: a text field that had them (the input line) loses the iced
    /// focus while it is open, else its Enter would send the line instead of choosing a row.
    /// Closing the menu gives the field the focus back.
    pub(crate) fn open_broadcast_menu(&mut self) -> Task<Message> {
        if self.w.broadcast_menu.take().is_some() {
            return self.refocus_after_menu();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.tab_menu = None;
        let (context, ring) = self.menu_context();
        let anchor = titlebar::broadcast_anchor(self.w.window_width, ring.is_some());
        self.w.broadcast_menu = Some(broadcast_menu::State::new(anchor, &context, ring));
        crate::focus::release_text()
    }

    /// Gives the keyboard focus back to the input field that had it before the broadcast menu
    /// opened (if it is still there).
    fn refocus_after_menu(&self) -> Task<Message> {
        self.refocus_open_field().unwrap_or_else(Task::none)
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
                self.refocus_after_menu()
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
            Choice::Pick => return self.open_broadcast_pick(ring.or_else(|| self.tab().ring())),
            // No text field gets the keys back in click mode.
            Choice::Click => {
                self.click_mode_for(ring.or_else(|| self.tab().ring()));
                return Task::none();
            }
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
            Choice::Apply(index) => {
                if let Some(name) = self.selections.list.get(index).map(|s| s.name.clone()) {
                    self.apply_selection(&name);
                }
            }
            Choice::Save => {
                if let Some(ring) = ring.or_else(|| self.tab().ring()) {
                    return self.open_save_card(ring);
                }
            }
            Choice::CopyHosts => {
                if let Some(ring) = ring.or_else(|| self.tab().ring()) {
                    let copy = self.copy_ring_hosts(ring);
                    return Task::batch([copy, self.refocus_after_menu()]);
                }
            }
            Choice::Manage => {
                self.open_settings();
                return self
                    .settings_message(settings_ui::Message::Select(settings_ui::Category::Hosts));
            }
            Choice::ShowResult => return self.show_result(None),
            Choice::Recall(seq) => {
                if let Some(entry) = self.broadcast_history.find(seq) {
                    let command = entry.command.clone();
                    return self.recall_into_input_line(command);
                }
            }
            Choice::Toggle(_) => {}
        }
        // Nothing else took the keys: the field that had them before gets them back.
        self.refocus_after_menu()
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
                Some(self.refocus_after_menu())
            }
            broadcast_menu::Step::Other => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Axis;
    use crate::windows::WinKey;

    use crate::test_env::app;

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
        let _ = app.update(crate::test_env::key_press(key, modifiers, None));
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
        // The heading, two members with check boxes, then rows without.
        assert_eq!(checks(&app)[..4], [None, Some(true), Some(true), None]);
        choose(&mut app, Choice::Toggle(ids[1]));
        assert_eq!(checks(&app)[..4], [None, Some(true), Some(false), None]);
        let menu = app.w.broadcast_menu.as_ref().unwrap();
        assert_eq!(menu.rows[0].label, "Broadcast to 1 of 2 panes");
        assert_eq!(app.input_targets(Origin::Typed(ids[0])), [ids[0]]);
        choose(&mut app, Choice::Toggle(ids[1]));
        assert_eq!(checks(&app)[..4], [None, Some(true), Some(true), None]);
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

    fn pick(app: &mut App, message: broadcast_pick::Msg) {
        let _ = app.update(Message::BroadcastPick(message));
    }

    fn type_into(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(crate::test_env::key_press(
                Key::Character(s.as_str().into()),
                Modifiers::empty(),
                Some(&s),
            ));
        }
    }

    #[test]
    fn the_selection_lists_the_panes_of_every_window_and_starts_a_picked_broadcast() {
        let (mut app, first, second) = two_windows();
        app.split_focused(Axis::Vertical);
        let (a, b) = (first_pane(&app, first), first_pane(&app, second));
        let c = tab_pane_ids(app.tab())[1];
        app.any_pane_mut(a).unwrap().host = Some("dns-live-01".into());
        // From the menu: "Choose panes…".
        shortcut(&mut app);
        choose(&mut app, Choice::Pick);
        assert!(app.w.broadcast_menu.is_none());
        let card = app.w.broadcast_pick.as_ref().expect("the card is open");
        assert_eq!(card.editing, None);
        let listed: Vec<(PaneId, String, bool)> = card
            .rows
            .iter()
            .map(|row| (row.pane, row.place.clone(), row.checked))
            .collect();
        let place = |window: usize, key| format!("Window {window} · {}", tab_title(&app, key));
        assert_eq!(
            listed,
            [
                (a, place(1, first), false),
                (b, place(2, second), false),
                (c, place(2, second), false),
            ]
        );
        assert!(card.rows[0].facts.live, "a live pattern match is marked");
        // Typing goes to the filter, never to a pane.
        type_into(&mut app, "x");
        assert_eq!(app.any_pane(b).unwrap().line.line(), "");
        // The filter keeps the live pane; "All" checks it, Apply starts a picked broadcast.
        pick(&mut app, broadcast_pick::Msg::Query("*-live-*".into()));
        pick(&mut app, broadcast_pick::Msg::All);
        pick(&mut app, broadcast_pick::Msg::Query(String::new()));
        pick(&mut app, broadcast_pick::Msg::Click(2));
        pick(&mut app, broadcast_pick::Msg::Apply);
        assert!(app.w.broadcast_pick.is_none());
        let ring = app.any_pane(a).unwrap().ring.expect("a member");
        assert!(!ring.whole);
        assert_eq!(app.ring_scope(ring.id), [(a, false), (c, false)]);
        assert_eq!(app.input_targets(Origin::Typed(c)), [a, c]);
        // A pane split off a picked member stays out.
        let handle = app.w.locate(c).unwrap().1;
        app.set_focus(handle);
        app.split_focused(Axis::Horizontal);
        assert_eq!(app.ring_scope(ring.id).len(), 2);
    }

    fn tab_title(app: &App, key: WinKey) -> String {
        let win = app.win(key).unwrap();
        let title = App::tab_label(win.tab(), app.settings.extras.tab_name_from_host);
        urlhost::truncate_middle(&cleantext::one_line(&title), TAB_CHARS)
    }

    #[test]
    fn editing_a_broadcast_checks_its_members_and_drops_the_unchecked_ones() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        app.set_broadcast(0, true);
        let ring = app.tab().ring().unwrap();
        // A muted member is shown unchecked.
        let _ = app.update(Message::Broadcast(broadcast::Msg::TogglePane(ids[2])));
        shortcut(&mut app);
        choose(&mut app, Choice::Pick);
        let card = app.w.broadcast_pick.as_ref().unwrap();
        assert_eq!(card.editing, Some(ring));
        assert_eq!(
            card.rows.iter().map(|row| row.checked).collect::<Vec<_>>(),
            [true, true, false]
        );
        // Unchecking the first and checking the muted one: it receives, the first leaves.
        pick(&mut app, broadcast_pick::Msg::Click(0));
        pick(&mut app, broadcast_pick::Msg::Click(2));
        pick(&mut app, broadcast_pick::Msg::Apply);
        assert_eq!(app.ring_scope(ring), [(ids[1], false), (ids[2], false)]);
        assert!(app.any_pane(ids[0]).unwrap().ring.is_none());
        assert!(!app.any_pane(ids[1]).unwrap().ring.unwrap().whole);
        // With nothing checked Apply does nothing; Escape and the shortcut close the card.
        let _ = app.open_broadcast_pick(Some(ring));
        pick(&mut app, broadcast_pick::Msg::None);
        pick(&mut app, broadcast_pick::Msg::Apply);
        assert!(app.w.broadcast_pick.is_some());
        named(&mut app, iced::keyboard::key::Named::Escape);
        assert!(app.w.broadcast_pick.is_none());
        let _ = app.open_broadcast_pick(None);
        shortcut(&mut app);
        assert!(app.w.broadcast_pick.is_none() && app.w.broadcast_menu.is_none());
        assert_eq!(app.ring_scope(ring).len(), 2, "nothing changed");
        // Panes that closed while the card was open are left out.
        app.pick_apply(&[999_999], None);
        assert_eq!(app.ring_scope(ring).len(), 2);
    }

    #[test]
    fn click_mode_chooses_panes_in_every_window_and_enter_applies() {
        use iced::keyboard::key::Named;
        let (mut app, first, second) = two_windows();
        app.split_focused(Axis::Vertical);
        let (a, b) = (first_pane(&app, first), first_pane(&app, second));
        let c = tab_pane_ids(app.tab())[1];
        shortcut(&mut app);
        choose(&mut app, Choice::Click);
        assert!(app.w.broadcast_menu.is_none());
        assert_eq!(app.pick_click, Some(Clicks::default()));
        // Without a chosen pane Enter does nothing yet.
        named(&mut app, Named::Enter);
        assert!(app.pick_click.is_some());
        for pane in [a, b, c, b] {
            pick(&mut app, broadcast_pick::Msg::ClickPane(pane));
        }
        assert_eq!(app.click_count(app.pick_click.as_ref().unwrap()), 2);
        // The tabs can be switched meanwhile (Ctrl+PageDown: the next tab).
        let _ = app.update(Message::Title(titlebar::Event::NewTab));
        let before = app.w.active;
        press(&mut app, Key::Named(Named::PageDown), Modifiers::CTRL);
        assert_ne!(app.w.active, before);
        assert!(app.pick_click.is_some());
        named(&mut app, Named::Enter);
        assert!(app.pick_click.is_none());
        let ring = app.any_pane(a).unwrap().ring.expect("a member");
        assert!(!ring.whole);
        assert_eq!(app.ring_scope(ring.id), [(a, false), (c, false)]);
    }

    #[test]
    fn escape_leaves_click_mode_and_the_broadcast_as_it_was() {
        use iced::keyboard::key::Named;
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        app.set_broadcast(0, true);
        let ring = app.tab().ring().unwrap();
        // "Click panes…" starts with the members chosen.
        shortcut(&mut app);
        choose(&mut app, Choice::Click);
        let clicks = app.pick_click.clone().unwrap();
        assert_eq!(clicks.editing, Some(ring));
        assert_eq!(clicks.chosen.iter().copied().collect::<Vec<_>>(), ids);
        pick(&mut app, broadcast_pick::Msg::ClickPane(ids[0]));
        named(&mut app, Named::Escape);
        assert!(app.pick_click.is_none());
        assert_eq!(app.ring_scope(ring), [(ids[0], false), (ids[1], false)]);
        // "Click in window" in the card takes its checks along; the bar's buttons work too.
        let _ = app.open_broadcast_pick(None);
        pick(&mut app, broadcast_pick::Msg::Click(1));
        pick(&mut app, broadcast_pick::Msg::ClickInWindow);
        assert!(app.w.broadcast_pick.is_none());
        let clicks = app.pick_click.clone().unwrap();
        assert_eq!(clicks.chosen.iter().copied().collect::<Vec<_>>(), [ids[1]]);
        pick(&mut app, broadcast_pick::Msg::ClickCancel);
        assert!(app.pick_click.is_none());
        let _ = app.open_broadcast_pick(None);
        pick(&mut app, broadcast_pick::Msg::Click(0));
        pick(&mut app, broadcast_pick::Msg::ClickInWindow);
        pick(&mut app, broadcast_pick::Msg::ClickApply);
        assert!(app.pick_click.is_none());
        let picked = app.any_pane(ids[0]).unwrap().ring.unwrap();
        assert_eq!(app.ring_scope(picked.id), [(ids[0], false)]);
        assert_eq!(app.ring_scope(ring), [(ids[1], false)]);
    }

    #[test]
    fn in_click_mode_no_key_no_paste_and_no_click_reaches_a_pane() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        let focused = app.focused().id;
        app.start_click_mode(Clicks::default());
        type_into(&mut app, "echo typed");
        let _ = app.update(Message::Paste(Some("echo pasted".into())));
        let other = ids.iter().copied().find(|id| *id != focused).unwrap();
        let _ = app.update(Message::View(
            other,
            crate::view::ViewEvent::Press(b"\x1b[M !!".to_vec()),
        ));
        let _ = app.update(Message::View(
            other,
            crate::view::ViewEvent::Write(b"report".to_vec()),
        ));
        assert_eq!(
            app.focused().id,
            focused,
            "the press did not focus the pane"
        );
        for id in &ids {
            assert_eq!(app.any_pane(*id).unwrap().line.line(), "", "pane {id}");
        }
        // Each window draws the layers and the bar.
        let _ = crate::view::measure_cell(14.0);
        pick(&mut app, broadcast_pick::Msg::ClickPane(other));
        let _ = app.view();
        // Afterwards typing reaches the shell again.
        app.pick_click = None;
        type_into(&mut app, "e");
        assert_eq!(app.any_pane(focused).unwrap().line.line(), "e");
    }

    // ---- Across tabs and windows ----

    fn screen(app: &App, id: PaneId) -> String {
        app.any_pane(id).expect("pane").session.visible_text()
    }

    fn shows(app: &App, id: PaneId, output: &str) -> bool {
        screen(app, id)
            .lines()
            .any(|line| line.ends_with(output) && !line.contains("echo"))
    }

    /// Waits until every pane of `ids` shows `output`.
    fn wait_for(app: &App, ids: &[PaneId], output: &str) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < end {
            if ids.iter().all(|id| shows(app, *id, output)) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    /// Nothing shows up in `ids` for a moment.
    fn silent(app: &App, ids: &[PaneId], output: &str) -> bool {
        std::thread::sleep(std::time::Duration::from_millis(300));
        ids.iter().all(|id| !shows(app, *id, output))
    }

    /// Two windows: `a` in the first, `b` and `c` in the second (one tab each); the first
    /// window is the current one, and `a` and `b` broadcast.
    fn ring_over_two_windows() -> (App, WinKey, WinKey, [PaneId; 3], RingId) {
        let (mut app, first, second) = two_windows();
        app.split_focused(Axis::Vertical);
        let (a, b) = (first_pane(&app, first), first_pane(&app, second));
        let c = tab_pane_ids(app.tab())[1];
        let ring = app.start_ring(&[a, b], false);
        app.make_current(first);
        assert!(app.make_acting(first));
        (app, first, second, [a, b, c], ring)
    }

    fn send_line(app: &mut App, line: &str) {
        let _ = app.update(Message::Broadcast(broadcast::Msg::Input(line.to_owned())));
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
    }

    #[test]
    fn typing_and_the_input_line_reach_the_members_in_other_windows() {
        let (mut app, _, second, [a, b, c], _) = ring_over_two_windows();
        assert_eq!(app.focused().id, a);
        type_into(&mut app, "echo tw-$((2*7))");
        named(&mut app, iced::keyboard::key::Named::Enter);
        assert!(wait_for(&app, &[a, b], "tw-14"), "{}", screen(&app, b));
        assert!(silent(&app, &[c], "tw-14"));
        // The input line of the first window sends to the second one too.
        let _ = app.toggle_input_line();
        let tab = app.tab().id;
        assert_eq!(app.input_targets(Origin::InputLine(tab)), [a, b]);
        send_line(&mut app, "echo il-$((3*5))");
        assert!(wait_for(&app, &[a, b], "il-15"));
        // A pane left out in the second window gets nothing.
        let _ = app.update(Message::Broadcast(broadcast::Msg::TogglePane(b)));
        assert_eq!(app.input_targets(Origin::InputLine(tab)), [a]);
        send_line(&mut app, "echo ex-$((4*4))");
        assert!(wait_for(&app, &[a], "ex-16"));
        assert!(silent(&app, &[b, c], "ex-16"));
        // The tabs count their receiving panes; the input bar is drawn with them.
        assert_eq!(receiving(app.tab()), Some(1));
        assert_eq!(receiving(app.win(second).unwrap().tab()), Some(0));
        let _ = crate::view::measure_cell(14.0);
        let _ = app.view();
    }

    #[test]
    fn the_guard_asks_for_a_shell_pane_whose_prompt_shows_a_live_host() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        let _ = app.toggle_input_line();
        assert!(wait_for_row(&app, &ids, "$"), "{}", screen(&app, ids[0]));
        // `ssh db-live-01` typed in a plain shell: its prompt is all Patina knows.
        {
            let pane = app.any_pane_mut(ids[0]).unwrap();
            crate::blocks::tests::feed_session(&pane.session, "\r\nroot@db-live-01:~# ");
            let term = pane.session.term.lock();
            pane.prompt.refresh(&term, pane.session.blocks());
        }
        let pane = app.any_pane(ids[0]).unwrap();
        assert!(!pane.live && pane.host.is_none());
        assert!(app.guard_live(pane));
        assert!(!app.guard_live(app.any_pane(ids[1]).unwrap()));
        let members: Vec<&Pane> = app.ring_members(app.tab().ring().unwrap()).collect();
        assert_eq!(
            app.input_line_counts(&members).1,
            1,
            "the input bar says 1 live"
        );
        // The guard agrees with the red count: the input line asks.
        submit(&mut app, "rm -rf /tmp/patina-guard-prompt");
        let pending = app.w.pending_run.clone().expect("asks first");
        assert_eq!(pending.warning.hosts, [format!("#{}", ids[0])]);
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        // Typed keys ask too; a harmless command does not.
        let _ = app.broadcast_send(
            b"rm -rf /tmp/patina-guard-typed\r".to_vec(),
            Origin::Typed(ids[0]),
        );
        assert!(app.w.pending_run.is_some());
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        submit(&mut app, "uptime");
        assert!(app.w.pending_run.is_none());
    }

    #[test]
    fn the_live_confirmation_names_a_live_pane_of_another_window() {
        use iced::keyboard::key::Named;
        let (mut app, first, second, [a, b, _], _) = ring_over_two_windows();
        let live = app.any_pane_mut(b).unwrap();
        live.live = true;
        live.host = Some("dns-live-02".into());
        let _ = app.toggle_input_line();
        let members: Vec<&Pane> = app.ring_members(app.tab().ring().unwrap()).collect();
        assert_eq!(
            app.input_line_counts(&members).1,
            1,
            "the input bar says 1 live"
        );
        let line = "echo lw-$((5*5)); rm -rf /tmp/patina-guard-none";
        send_line(&mut app, line);
        let pending = app
            .w
            .pending_run
            .clone()
            .expect("asks first, in this window");
        assert_eq!(pending.warning.hosts, ["dns-live-02"]);
        assert_eq!(pending.targets, [a, b]);
        assert!(app.win(second).unwrap().pending_run.is_none());
        // Escape cancels: nothing anywhere.
        named(&mut app, Named::Escape);
        assert!(app.w.pending_run.is_none());
        assert!(silent(&app, &[a, b], "lw-25"));
        // Ctrl+Enter runs it on both.
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
        assert!(app.w.pending_run.is_some());
        press(&mut app, Key::Named(Named::Enter), Modifiers::CTRL);
        assert!(app.w.pending_run.is_none());
        assert!(wait_for(&app, &[a, b], "lw-25"), "{}", screen(&app, b));
        assert_eq!(app.w.key, first);
    }

    #[test]
    fn a_paste_asks_with_the_panes_of_both_windows_and_closing_one_shrinks_the_broadcast() {
        let (mut app, _, second, [a, b, c], ring) = ring_over_two_windows();
        let _ = app.update(Message::Paste(Some("echo p1\necho p2\n".into())));
        let pending = app.w.pending_paste.clone().expect("asks first");
        assert_eq!(pending.panes(), 2);
        let _ = app.update(Message::Broadcast(broadcast::Msg::CancelPaste));
        // The second window closes: its panes leave the broadcast, nothing else changes.
        let id = app.win(second).and_then(|win| win.window).unwrap();
        let _ = app.update(crate::windows::in_window(id, Message::CloseRequested));
        assert!(app.win(second).is_none());
        assert!(app.any_pane(b).is_none() && app.any_pane(c).is_none());
        assert_eq!(app.ring_scope(ring), [(a, false)]);
        assert_eq!(app.input_targets(Origin::Typed(a)), [a]);
        assert_eq!(receiving(app.tab()), Some(1));
    }

    #[test]
    fn a_confirmed_paste_goes_only_to_the_panes_the_question_named() {
        let (mut app, first, second, [a, b, c], ring) = ring_over_two_windows();
        let _ = app.update(Message::Paste(Some("echo cp-1\necho cq-$((4*7))\n".into())));
        let pending = app.w.pending_paste.clone().expect("asks first");
        assert_eq!(pending.panes(), 2);
        assert!(!pending.targets.contains(&c));
        // `c` joins the broadcast while the question is open: "Paste" does not reach it.
        app.pick_apply(&[a, b, c], Some(ring));
        assert_eq!(app.input_targets(Origin::Paste(a)).len(), 3);
        let _ = app.update(Message::Broadcast(broadcast::Msg::ConfirmPaste));
        assert!(app.w.pending_paste.is_none());
        assert!(wait_for(&app, &[a, b], "cq-28"), "{}", screen(&app, b));
        assert!(silent(&app, &[c], "cq-28"));
        // A pane the question named leaves the broadcast meanwhile (in the second window):
        // nothing is sent, with a hint.
        let _ = app.update(Message::Paste(Some("echo cr-1\necho cs-$((6*7))\n".into())));
        let pending = app.w.pending_paste.clone().expect("asks again");
        assert_eq!(pending.panes(), 3);
        app.make_current(second);
        assert!(app.make_acting(second));
        let _ = app.update(Message::Broadcast(broadcast::Msg::TogglePane(c)));
        app.make_current(first);
        assert!(app.make_acting(first));
        let _ = app.update(Message::Broadcast(broadcast::Msg::ConfirmPaste));
        assert!(app.w.pending_paste.is_none());
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("The broadcast changed while the question was open; nothing was sent.")
        );
        assert!(silent(&app, &[a, b, c], "cs-42"));
    }

    #[test]
    fn a_snippet_meant_for_some_hosts_asks_for_members_in_other_windows() {
        let (mut app, _, _, [a, b, _], _) = ring_over_two_windows();
        app.any_pane_mut(a).unwrap().host = Some("web01".into());
        app.any_pane_mut(b).unwrap().host = Some("db01".into());
        app.settings.snippets.list.push(crate::snippets::Snippet {
            name: "Web".into(),
            description: String::new(),
            text: "echo web".into(),
            enter: false,
            scope: crate::snippet_scope::Scope {
                hosts: vec!["web*".into()],
                ..Default::default()
            },
        });
        let _ =
            app.run_palette_command(crate::palette_entries::Command::InsertSnippet("Web".into()));
        let pending = app.w.snippet_scope_confirm.clone().expect("asks first");
        assert_eq!(pending.misses, ["db01"]);
        assert_eq!(pending.total, 2);
    }

    /// A key that a text field took itself (it arrives as a captured key).
    fn captured(app: &mut App, key: iced::keyboard::key::Named) {
        let _ = app.update(Message::SearchKey(iced::keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modified_key: Key::Named(key),
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
    }

    fn line_buffers(app: &App, ids: &[PaneId]) -> Vec<String> {
        ids.iter()
            .map(|id| app.any_pane(*id).unwrap().line.line().to_owned())
            .collect()
    }

    #[test]
    fn the_menu_takes_enter_and_escape_while_the_input_line_had_the_keys() {
        use iced::keyboard::key::Named;
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        let _ = app.toggle_input_line();
        let _ = app.update(Message::Broadcast(broadcast::Msg::Input(
            "echo typed".into(),
        )));
        assert!(app.w.input_line_focused);
        let before = line_buffers(&app, &ids);
        let value = |app: &App| app.tab().input_line.as_ref().map(|line| line.value.clone());
        // Escape closes the menu; the line keeps its text and gets the keys back.
        shortcut(&mut app);
        assert!(app.w.broadcast_menu.is_some());
        captured(&mut app, Named::Escape);
        assert!(app.w.broadcast_menu.is_none());
        assert!(app.tab().broadcasting() && app.w.input_line_focused);
        assert_eq!(value(&app).as_deref(), Some("echo typed"));
        // Another key closes it too and reaches no pane; the line keeps its text and the keys.
        shortcut(&mut app);
        type_into(&mut app, "x");
        assert!(app.w.broadcast_menu.is_none());
        assert!(app.w.input_line_focused && app.refocus_open_field().is_some());
        assert_eq!(value(&app).as_deref(), Some("echo typed"));
        assert_eq!(line_buffers(&app, &ids), before);
        // While the menu is open, what the field might still pass on changes and sends
        // nothing; its Enter chooses the highlighted row, "Stop broadcast".
        shortcut(&mut app);
        let _ = app.update(Message::Broadcast(broadcast::Msg::Input(
            "echo other".into(),
        )));
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
        assert_eq!(value(&app).as_deref(), Some("echo typed"));
        captured(&mut app, Named::Enter);
        assert!(app.w.broadcast_menu.is_none());
        assert!(!app.tab().broadcasting() && app.tab().input_line.is_none());
        assert_eq!(line_buffers(&app, &ids), before, "no pane got a key");
        assert!(app.broadcast_history.is_empty());
        // The same when the keys reach the menu the usual way.
        let _ = app.toggle_input_line();
        shortcut(&mut app);
        named(&mut app, Named::Enter);
        assert!(!app.tab().broadcasting());
        assert_eq!(line_buffers(&app, &ids), before);
    }

    #[test]
    fn a_tab_whose_last_member_closes_gives_the_keys_back_to_its_terminal() {
        use iced::keyboard::key::Named;
        let (mut app, _, second, [a, b, c], ring) = ring_over_two_windows();
        // The second window's tab: b takes part, c does not; its input line has the keys.
        app.make_current(second);
        assert!(app.make_acting(second));
        let handle = app.w.locate(c).unwrap().1;
        app.set_focus(handle);
        let _ = app.toggle_input_line();
        assert!(app.w.input_line_focused && app.tab().input_line.is_some());
        // b closes (its shell ended): the tab broadcasts no more, and its line goes with it.
        let (index, handle) = app.w.locate(b).unwrap();
        let _ = app.close_pane_now(index, handle);
        assert!(!app.tab().broadcasting());
        assert!(app.tab().input_line.is_none() && !app.w.input_line_focused);
        assert!(app.refocus_open_field().is_none());
        assert_eq!(app.ring_scope(ring), [(a, false)]);
        // The keys reach the pane left again.
        assert_eq!(app.focused().id, c);
        type_into(&mut app, "echo back-$((3+4))");
        named(&mut app, Named::Enter);
        assert!(wait_for(&app, &[c], "back-7"), "{}", screen(&app, c));
        assert!(silent(&app, &[a], "back-7"));
    }

    #[test]
    fn the_line_of_a_tab_that_stopped_broadcasting_never_takes_the_keys() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let _ = app.toggle_input_line();
        // A line left behind (as no path leaves it any more) does not count as open.
        let ring = app.tab().ring().unwrap();
        for id in tab_pane_ids(app.tab()) {
            app.any_pane_mut(id).unwrap().ring = None;
        }
        assert!(app.tab().input_line.is_some() && app.w.input_line_focused);
        assert!(app.refocus_open_field().is_none());
        assert!(app.ring_scope(ring).is_empty());
    }

    #[test]
    fn a_question_in_one_window_holds_input_for_its_panes_in_every_window() {
        use iced::keyboard::key::Named;
        let (mut app, first, second, [a, b, c], _) = ring_over_two_windows();
        let live = app.any_pane_mut(b).unwrap();
        live.live = true;
        live.host = Some("dns-live-02".into());
        let _ = app.toggle_input_line();
        send_line(&mut app, "rm -rf /tmp/patina-held-none");
        assert!(app.w.pending_run.is_some(), "asks in the first window");
        let before = line_buffers(&app, &[a, b]);
        // In the second window keys and pastes for b go nowhere meanwhile, with a hint.
        app.make_current(second);
        assert!(app.make_acting(second));
        let handle = app.w.locate(b).unwrap().1;
        app.set_focus(handle);
        type_into(&mut app, " /srv");
        assert_eq!(line_buffers(&app, &[a, b]), before);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("A question about these panes is open in another window.")
        );
        let _ = app.update(Message::Paste(Some("echo p1\necho p2\n".into())));
        assert!(app.w.pending_paste.is_none() && app.w.pending_run.is_none());
        assert_eq!(line_buffers(&app, &[a, b]), before);
        // A pane the question does not hold takes keys as always.
        let handle = app.w.locate(c).unwrap().1;
        app.set_focus(handle);
        type_into(&mut app, "echo free-$((2+2))");
        named(&mut app, Named::Enter);
        assert!(wait_for(&app, &[c], "free-4"));
        // Once the question is answered, b's keys reach the broadcast again.
        app.make_current(first);
        assert!(app.make_acting(first));
        named(&mut app, Named::Escape);
        assert!(app.w.pending_run.is_none());
        app.make_current(second);
        assert!(app.make_acting(second));
        let handle = app.w.locate(b).unwrap().1;
        app.set_focus(handle);
        type_into(&mut app, "echo again-$((3+3))");
        named(&mut app, Named::Enter);
        assert!(wait_for(&app, &[a, b], "again-6"), "{}", screen(&app, a));
    }

    #[test]
    fn the_input_line_keeps_a_command_that_a_question_in_another_window_holds() {
        use iced::keyboard::key::Named;
        let (mut app, first, second, [a, b, _], _) = ring_over_two_windows();
        let live = app.any_pane_mut(b).unwrap();
        live.live = true;
        live.host = Some("dns-live-02".into());
        let _ = app.toggle_input_line();
        send_line(&mut app, "rm -rf /tmp/patina-held-none");
        assert!(app.w.pending_run.is_some(), "asks in the first window");
        // The second window's input line over the same broadcast: Enter sends nothing and the
        // command stays in the field.
        app.make_current(second);
        assert!(app.make_acting(second));
        let _ = app.toggle_input_line();
        let typed = "echo kept-$((4+5))";
        send_line(&mut app, typed);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("A question about these panes is open in another window.")
        );
        let value = |app: &App| app.tab().input_line.as_ref().map(|line| line.value.clone());
        assert_eq!(value(&app).as_deref(), Some(typed));
        assert!(history(&app).is_empty());
        // Once the question is answered, Enter sends it and empties the field.
        app.make_current(first);
        assert!(app.make_acting(first));
        named(&mut app, Named::Escape);
        app.make_current(second);
        assert!(app.make_acting(second));
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
        assert!(wait_for(&app, &[a, b], "kept-9"), "{}", screen(&app, a));
        assert_eq!(value(&app).as_deref(), Some(""));
    }

    #[test]
    fn the_input_line_keeps_a_command_that_no_pane_receives() {
        let mut app = app();
        let a = app.focused().id;
        app.split_focused(Axis::Vertical);
        let b = app.focused().id;
        let _ = app.start_ring(&[a, b], false);
        let _ = app.toggle_input_line();
        for id in [a, b] {
            let _ = app.update(Message::Broadcast(broadcast::Msg::TogglePane(id)));
        }
        let tab = app.tab().id;
        assert!(app.input_targets(Origin::InputLine(tab)).is_empty());
        let sent = |app: &App, id| app.pane_by_id(id).unwrap().session.take_sent();
        let (_, _) = (sent(&app, a), sent(&app, b));
        let typed = "echo nobody-$((6*7))";
        send_line(&mut app, typed);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("No pane receives this input: the text stays in the line.")
        );
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some(typed),
            "the line keeps the command"
        );
        assert!(history(&app).is_empty());
        assert!(sent(&app, a).is_empty() && sent(&app, b).is_empty());
        // With a pane back in, Enter sends it and empties the line.
        let _ = app.update(Message::Broadcast(broadcast::Msg::TogglePane(a)));
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
        assert!(!sent(&app, a).is_empty());
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some("")
        );
    }

    #[test]
    fn run_sends_nothing_when_a_pane_left_the_broadcast_while_the_question_was_open() {
        let (mut app, first, second, [a, b, _], _) = ring_over_two_windows();
        let live = app.any_pane_mut(b).unwrap();
        live.live = true;
        live.host = Some("dns-live-02".into());
        let _ = app.toggle_input_line();
        let line = "echo gone-$((2*4)); rm -rf /tmp/patina-left-none";
        send_line(&mut app, line);
        assert!(app.w.pending_run.is_some(), "asks in the first window");
        // In the second window the live pane is taken out of the broadcast.
        app.make_current(second);
        assert!(app.make_acting(second));
        let _ = app.update(Message::Broadcast(broadcast::Msg::TogglePane(b)));
        app.make_current(first);
        assert!(app.make_acting(first));
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert!(app.w.pending_run.is_none());
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("The broadcast changed while the question was open; nothing was sent.")
        );
        assert!(silent(&app, &[a, b], "gone-8"));
        assert!(history(&app).is_empty());
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some(line),
            "the line keeps the command"
        );
        // Sent again it goes to the panes that receive now: no live one, no question.
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
        assert!(app.w.pending_run.is_none());
        assert!(wait_for(&app, &[a], "gone-8"), "{}", screen(&app, a));
        assert!(silent(&app, &[b], "gone-8"));
    }

    #[test]
    fn a_plugin_text_asks_naming_every_target_in_every_window() {
        struct Quiet;
        impl crate::plugin::Caller for Quiet {
            fn call(
                &self,
                _: &str,
                _: Vec<u8>,
                _: std::time::Duration,
            ) -> Result<Vec<u8>, crate::plugin::CallError> {
                Ok(br#"{"actions":[]}"#.to_vec())
            }
        }
        let (mut app, _, second, [a, b, _], _) = ring_over_two_windows();
        app.plugins = crate::plugin_app::Plugins::with(
            vec![crate::plugin::fixtures::installed(
                "demo",
                &["palette", "pane.send"],
                &["go"],
            )],
            std::sync::Arc::new(Quiet),
        );
        let live = app.any_pane_mut(b).unwrap();
        live.live = true;
        live.host = Some("dns-live-02".into());
        let answer = serde_json::json!({
            "actions": [{"send": {"to": "active", "text": "systemctl restart nginx"}}]
        })
        .to_string();
        let _ = app.update(Message::Plugin(crate::plugin_app::Msg::Reply {
            plugin: "demo".to_owned(),
            load: app.plugins.generation,
            kind: crate::plugin_app::Kind::Command,
            pane: Some(a),
            result: Ok(answer.into_bytes()),
        }));
        let pending = app.w.pending_run.clone().expect("asks first");
        assert_eq!(pending.targets, [a, b]);
        assert_eq!(
            pending.warning.hosts,
            [format!("#{a}"), "dns-live-02".into()]
        );
        assert!(app.win(second).unwrap().pending_run.is_none());
        assert_eq!(line_buffers(&app, &[a, b]), ["", ""], "nothing typed yet");
    }

    #[test]
    fn patterns_see_the_whole_name_of_a_pane() {
        let mut app = app();
        let id = app.focused().id;
        app.any_pane_mut(id).unwrap().name =
            Some("customer-frankfurt-production-database-replica-03.example.net".into());
        let facts = app.all_facts().remove(0).1;
        assert!(broadcast_filter::matches("*database*", &facts));
        assert!(broadcast_filter::matches("database", &facts));
        // The selection shows it shortened.
        let rows = app.pick_rows(None);
        assert!(rows[0].name.chars().count() <= LABEL_CHARS);
        assert!(rows[0].name.contains('…'));
        assert!(rows[0].facts.name.contains("database"));
    }

    #[test]
    fn the_hidden_dropdown_window_is_named_apart_from_the_numbered_ones() {
        let (mut app, first, second) = two_windows();
        let third = app.open_window_for_test();
        // The second window is the dropdown, hidden.
        assert!(app.make_acting(second));
        app.w.dropdown = true;
        app.w.window = None;
        assert!(app.make_acting(first));
        let label = |app: &App, key: WinKey| {
            let win = app.win(key).unwrap();
            app.place_label(key, win.tab())
        };
        assert!(label(&app, first).starts_with("Window 1 · "));
        assert!(label(&app, second).starts_with("Dropdown · "));
        assert!(label(&app, third).starts_with("Window 2 · "));
    }

    // ---- Saved selections ----

    fn card_message(app: &mut App, message: broadcast_save::Msg) {
        let _ = app.update(Message::BroadcastCard(CardMsg::Save(message)));
    }

    fn save_card(app: &App) -> &SaveCard {
        match app.w.broadcast_card.as_ref() {
            Some(Card::Save(card)) => card,
            _ => panic!("the save card is open"),
        }
    }

    #[test]
    fn a_broadcast_is_saved_as_hosts_and_patterns_and_applied_again() {
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join(broadcast_saved::FILE_NAME);
        let mut app = app();
        app.selections = broadcast_saved::Store::open(Some(path.clone())).0;
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        app.any_pane_mut(ids[0]).unwrap().host = Some("dns-live-01".into());
        app.any_pane_mut(ids[1]).unwrap().host = Some("Root@DNS-LIVE-02.".into());
        app.any_pane_mut(ids[2]).unwrap().name = Some("bash-local".into());
        // A picked broadcast over all three with a pattern typed in the selection.
        let _ = app.open_broadcast_pick(None);
        pick(&mut app, broadcast_pick::Msg::Query("dns-*".into()));
        pick(&mut app, broadcast_pick::Msg::Query(String::new()));
        pick(&mut app, broadcast_pick::Msg::Query("dns-* bash".into()));
        pick(&mut app, broadcast_pick::Msg::All);
        pick(&mut app, broadcast_pick::Msg::Apply);
        let ring = app.tab().ring().expect("a broadcast");
        assert_eq!(app.ring_patterns.get(&ring).unwrap(), &["dns-*", "bash"]);
        // "Save selection…": the hosts of the members and the patterns, the third pane has
        // no host but "bash" (its name) takes it in.
        shortcut(&mut app);
        choose(&mut app, Choice::Save);
        assert!(app.w.broadcast_menu.is_none());
        let card = save_card(&app);
        assert_eq!(card.hosts, "dns-live-01, dns-live-02");
        assert_eq!(card.patterns, "dns-*, bash");
        // Typing goes to the card, never to a pane.
        type_into(&mut app, "x");
        assert_eq!(app.any_pane(ids[0]).unwrap().line.line(), "");
        card_message(&mut app, broadcast_save::Msg::Name("DNS live".into()));
        card_message(&mut app, broadcast_save::Msg::Patterns("dns-*".into()));
        card_message(&mut app, broadcast_save::Msg::Save);
        assert!(app.w.broadcast_card.is_none());
        assert_eq!(app.w.toast.as_ref().unwrap().text, "Saved “DNS live”.");
        let saved = broadcast_saved::Selection {
            name: "DNS live".into(),
            hosts: vec!["dns-live-01".into(), "dns-live-02".into()],
            patterns: vec!["dns-*".into()],
        };
        assert_eq!(app.selections.list, [saved]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("dns-live-02") && !text.contains("bash"));
        // Stopping forgets the typed patterns.
        app.stop_ring(ring);
        assert!(app.ring_patterns.is_empty());
        // The menu offers it without a broadcast, with the panes it takes in now.
        app.any_pane_mut(ids[1]).unwrap().host = Some("web01".into());
        shortcut(&mut app);
        let row = app
            .w
            .broadcast_menu
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .find(|row| row.choice == Some(Choice::Apply(0)))
            .cloned()
            .expect("the saved selection's row");
        assert_eq!(
            (row.label.as_str(), row.detail.as_str()),
            ("DNS live", "1 open pane")
        );
        assert!(row.live, "dns-live-01 matches the live pattern");
        choose(&mut app, Choice::Apply(0));
        let applied = app.any_pane(ids[0]).unwrap().ring.expect("a member");
        assert!(!applied.whole);
        assert_eq!(app.ring_scope(applied.id), [(ids[0], false)]);
        assert_eq!(app.ring_patterns.get(&applied.id).unwrap(), &["dns-*"]);
        assert_eq!(
            app.w.toast.as_ref().unwrap().text,
            "1 host of “DNS live” is not open."
        );
        // Nothing matches: nothing starts, a hint says so.
        app.stop_ring(applied.id);
        app.any_pane_mut(ids[0]).unwrap().host = Some("web02".into());
        let _ = app.run_palette_command(crate::palette_entries::Command::BroadcastSelection(
            "dns live".into(),
        ));
        assert!(app
            .windows()
            .flat_map(|win| win.tabs.iter())
            .all(|tab| !tab.broadcasting()));
        assert_eq!(
            app.w.toast.as_ref().unwrap().text,
            "No open pane matches “DNS live”."
        );
        // The palette lists it.
        let entries = crate::palette_entries::build(&app.palette_snapshot());
        assert!(entries
            .iter()
            .any(|entry| entry.id == "broadcast:sel:DNS live"));
    }

    #[test]
    fn the_save_card_keeps_errors_and_replaces_a_selection_of_the_same_name() {
        let mut app = app();
        app.set_broadcast(0, true);
        let ring = app.tab().ring().unwrap();
        app.selections
            .put(vec![broadcast_saved::Selection {
                name: "Web".into(),
                hosts: vec!["web01".into()],
                patterns: Vec::new(),
            }])
            .unwrap();
        let _ = app.open_save_card(ring);
        // A local pane has no host and no pattern takes it in: it is left out.
        assert_eq!(save_card(&app).left_out, 1);
        card_message(&mut app, broadcast_save::Msg::Save);
        assert_eq!(
            save_card(&app).error.as_deref(),
            Some("A selection needs a name.")
        );
        card_message(&mut app, broadcast_save::Msg::Name("web".into()));
        assert!(save_card(&app).replaces());
        card_message(&mut app, broadcast_save::Msg::Hosts("web02".into()));
        card_message(&mut app, broadcast_save::Msg::Save);
        assert_eq!(app.selections.list.len(), 1);
        assert_eq!(app.selections.list[0].hosts, ["web02"]);
        // Escape cancels.
        let _ = app.open_save_card(ring);
        named(&mut app, iced::keyboard::key::Named::Escape);
        assert!(app.w.broadcast_card.is_none());
    }

    #[test]
    fn the_settings_and_the_file_change_the_saved_selections() {
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join(broadcast_saved::FILE_NAME);
        let mut app = app();
        app.selections = broadcast_saved::Store::open(Some(path.clone())).0;
        app.open_settings();
        let list = vec![broadcast_saved::Selection {
            name: "DB".into(),
            hosts: vec!["db01".into()],
            patterns: Vec::new(),
        }];
        let _ =
            app.broadcast_settings_request(settings_selections::Request::Selections(list.clone()));
        assert_eq!(app.selections.list, list);
        assert!(std::fs::read_to_string(&path).unwrap().contains("db01"));
        let dialog = app.settings_dialog.as_ref().unwrap();
        assert_eq!(dialog.selections.list, list);
        // Changed on disk: read again on the next look at the files; an open menu closes.
        std::fs::write(
            &path,
            r#"{"version":1,"selections":[{"name":"Web","patterns":["web*"]},{"name":""}]}"#,
        )
        .unwrap();
        let _ = app.close_settings();
        shortcut(&mut app);
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.selections.list[0].name, "Web");
        assert!(app.w.broadcast_menu.is_none());
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("1 saved broadcast selection could not be read.")));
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

    fn submit(app: &mut App, line: &str) {
        let _ = app.update(Message::Broadcast(broadcast::Msg::Input(line.to_owned())));
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
    }

    fn history(app: &App) -> Vec<String> {
        app.broadcast_history
            .entries()
            .map(|entry| entry.command.clone())
            .collect()
    }

    #[test]
    fn the_history_keeps_only_input_line_commands_that_were_delivered() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        let _ = app.toggle_input_line();
        submit(&mut app, "echo one");
        // A leading space keeps a command out (bash's ignorespace); an empty line too.
        submit(&mut app, " echo secret");
        submit(&mut app, "");
        assert_eq!(history(&app), ["echo one"]);
        let entry = app.broadcast_history.entries().next().unwrap();
        assert_eq!(entry.panes, 2);
        assert_eq!(
            entry.hosts,
            ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>()
        );
        // Held back by the live host guard: a cancelled command is not kept, a run one is.
        let pane = app.any_pane_mut(ids[0]).unwrap();
        pane.live = true;
        pane.host = Some("dns-live-01".into());
        submit(&mut app, "rm -rf /tmp/patina-history-none");
        assert!(app.w.pending_run.is_some());
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(history(&app), ["echo one"]);
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
        assert!(app.w.pending_run.is_some());
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert_eq!(
            history(&app),
            ["rm -rf /tmp/patina-history-none", "echo one"]
        );
        assert_eq!(
            app.broadcast_history.entries().next().unwrap().hosts[0],
            "dns-live-01"
        );
        // Typed keys, pastes and snippets are not kept.
        let _ = app.broadcast_send(b"echo typed\r".to_vec(), Origin::Typed(ids[1]));
        let _ = app.broadcast_send(b"echo pasted\n".to_vec(), Origin::Paste(ids[1]));
        assert_eq!(history(&app).len(), 2);
    }

    /// Waits until the cursor row of every pane of `ids` reads `row`.
    fn wait_for_row(app: &App, ids: &[PaneId], row: &str) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < end {
            if ids
                .iter()
                .all(|id| app.any_pane(*id).unwrap().session.cursor_row_text() == row)
            {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn a_line_for_a_password_prompt_is_neither_kept_nor_compared() {
        let mut app = app();
        app.settings.broadcast.compare_outputs = true;
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        let _ = app.toggle_input_line();
        assert!(wait_for_row(&app, &ids, "$"), "{}", screen(&app, ids[1]));
        // One pane shows sudo's prompt on the far side of ssh: only its text tells.
        let session = &app.any_pane(ids[0]).unwrap().session;
        crate::blocks::tests::feed_session(session, "\r\n[sudo] password for chris: ");
        assert!(app.waits_for_secret(&ids));
        assert!(!app.waits_for_secret(&ids[1..]));
        submit(&mut app, "S3cret-pw");
        assert!(history(&app).is_empty());
        assert!(app.compare.run.is_none());
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some(""),
            "it was sent"
        );
        // Back at the prompt the next command is kept again.
        assert!(wait_for_row(&app, &ids, "$"), "{}", screen(&app, ids[0]));
        submit(&mut app, "echo pw-$((6*7))");
        assert_eq!(history(&app), ["echo pw-$((6*7))"]);
    }

    #[test]
    fn a_program_that_reads_without_echo_counts_as_a_password_prompt() {
        let mut app = app();
        let members = vec![crate::group::Member {
            title: "sudo".to_owned(),
            program: crate::test_env::sh(),
            args: vec![
                "-c".to_owned(),
                "stty -echo; echo ready-pw; sleep 30".to_owned(),
            ],
            live: false,
            host: None,
            launch: None,
        }];
        let _ = app.open_group(
            "PW".to_owned(),
            members,
            crate::group::DEFAULT_PER_TAB,
            crate::group::Layout::Distributed,
            false,
        );
        let ids = tab_pane_ids(app.tab());
        assert_eq!(ids.len(), 1);
        assert!(wait_for(&app, &ids, "ready-pw"), "{}", screen(&app, ids[0]));
        let session = &app.any_pane(ids[0]).unwrap().session;
        // The text says nothing; the terminal modes do (echo off, line editing on).
        assert!(!broadcast_history::asks_secret(&session.cursor_row_text()));
        assert!(session.echo_hidden());
        let _ = app.toggle_input_line();
        submit(&mut app, "S3cret-pw");
        assert!(history(&app).is_empty());
        // A shell at its prompt does not hide what is typed.
        let plain = self::app();
        let id = plain.focused().id;
        assert!(wait_for_row(&plain, &[id], "$"));
        assert!(!plain.any_pane(id).unwrap().session.echo_hidden());
    }

    #[test]
    fn a_recall_while_a_question_is_open_says_why_it_waits() {
        let mut app = app();
        let id = app.focused().id;
        let toast = |app: &App| app.w.toast.as_ref().map(|toast| toast.text.clone());
        app.w.pending_run = Some(guard::PendingRun {
            origin: Origin::InputLine(app.tab().id),
            bytes: b"reboot\r".to_vec(),
            targets: vec![id],
            warning: guard::LiveWarning {
                line: "reboot".into(),
                rule: "reboot".into(),
                hosts: vec!["db-live-1".into()],
                uncertain: false,
                plugin: None,
                from_rule: None,
                after_rule: None,
            },
        });
        let _ = app.recall_into_input_line("ls".into());
        assert!(app.tab().input_line.is_none(), "nothing opens meanwhile");
        assert_eq!(
            toast(&app).as_deref(),
            Some("Answer the open question first.")
        );
        app.w.pending_run = None;
        app.w.toast = None;
        app.w.pending_close = Some(crate::tabmenu::PendingClose::new(
            vec![app.tab().id],
            crate::tabmenu::CloseWhy::Tab("work".into()),
        ));
        let _ = app.recall_into_input_line("ls".into());
        assert!(app.tab().input_line.is_none());
        assert_eq!(
            toast(&app).as_deref(),
            Some("Answer the open question first.")
        );
        // Once answered, the recall works.
        app.w.pending_close = None;
        let _ = app.recall_into_input_line("ls".into());
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some("ls")
        );
    }

    #[test]
    fn a_command_of_the_history_fills_the_input_line_and_is_never_sent() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        let ids = tab_pane_ids(app.tab());
        let _ = app.toggle_input_line();
        submit(&mut app, "echo rc-$((40+2))");
        assert!(wait_for(&app, &ids[..1], "rc-42"));
        // Without a broadcast and an input line: the menu offers it.
        let ring = app.tab().ring().unwrap();
        app.stop_ring(ring);
        assert!(app.tab().input_line.is_none());
        let lines: Vec<String> = ids
            .iter()
            .map(|id| app.any_pane(*id).unwrap().line.line().to_owned())
            .collect();
        shortcut(&mut app);
        let row = {
            let menu = app.w.broadcast_menu.as_ref().expect("menu open");
            assert!(menu.rows.iter().any(|row| row.label == "Recent commands"));
            menu.rows
                .iter()
                .find(|row| matches!(row.choice, Some(Choice::Recall(_))))
                .cloned()
                .expect("a recent command")
        };
        assert_eq!(row.label, "echo rc-$((40+2))");
        assert!(row.detail.ends_with(" · 2 hosts"), "{}", row.detail);
        choose(&mut app, row.choice.unwrap());
        // The line is open again (over the whole tab), filled and focused; nothing was sent.
        assert!(app.tab().broadcasting());
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some("echo rc-$((40+2))")
        );
        assert!(app.w.input_line_focused);
        let after: Vec<String> = ids
            .iter()
            .map(|id| app.any_pane(*id).unwrap().line.line().to_owned())
            .collect();
        assert_eq!(after, lines, "no pane got a key");
        assert_eq!(history(&app).len(), 1);
        // The palette has it too, outside of the "recently used" order.
        let _ = app.update(Message::Broadcast(broadcast::Msg::Input(String::new())));
        let _ = app.open_palette(None);
        let _ = app.update(Message::Palette(crate::palette::Msg::Query(
            "Broadcast history".into(),
        )));
        let _ = app.palette_run(0);
        assert_eq!(
            app.tab()
                .input_line
                .as_ref()
                .map(|line| line.value.as_str()),
            Some("echo rc-$((40+2))")
        );
        assert!(!app
            .palette_mru
            .ids()
            .iter()
            .any(|id| id.starts_with(crate::palette_entries::HISTORY_ID_PREFIX)));
        assert_eq!(history(&app).len(), 1);
    }

    #[test]
    fn the_history_file_follows_the_setting() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join("state").join(broadcast_history::FILE_NAME);
        let mut app = app();
        app.broadcast_history = broadcast_history::History::open(Some(path.clone()), false, true).0;
        let id = app.focused().id;
        let _ = app.toggle_input_line();
        // Off (the default): no file.
        assert!(!app.settings.broadcast.history_file);
        submit(&mut app, "echo hf-$((6*7))");
        assert!(wait_for(&app, &[id], "hf-42"));
        assert!(!path.exists());
        // On: the history so far is written, readable only by the user, without any output.
        let mut settings = app.settings.clone();
        settings.broadcast.history_file = true;
        let _ = app.update(Message::SettingsChanged(Box::new(settings.clone())));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("echo hf-$((6*7))"));
        assert!(!text.contains("hf-42"));
        submit(&mut app, "uptime");
        assert!(std::fs::read_to_string(&path).unwrap().contains("uptime"));
        // "Clear broadcast history" empties memory and file.
        let _ = app.broadcast_settings_request(settings_selections::Request::ClearHistory);
        assert!(app.broadcast_history.is_empty());
        assert!(!path.exists());
        // Off again deletes the file.
        submit(&mut app, "w");
        assert!(path.exists());
        settings.broadcast.history_file = false;
        let _ = app.update(Message::SettingsChanged(Box::new(settings)));
        assert!(!path.exists());
        assert_eq!(history(&app), ["w"]);
    }

    #[test]
    fn a_host_with_the_tag_live_is_live_like_one_that_fits_the_pattern() {
        let mut app = app();
        app.settings.broadcast.live_pattern = "prod-*".into();
        app.inventory
            .add_manual(crate::inventory_store::StoredHost {
                name: "db-x".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(app.is_live_host("prod-web") && !app.is_live_host("db-x"));
        let tags = ["live".to_owned()].into();
        app.inventory.set_tags("db-x", &tags).unwrap();
        assert!(app.is_live_host("db-x") && app.is_live_host("root@DB-X."));
        assert!(!app.is_live_host("db-y"));
    }
}
