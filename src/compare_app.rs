// SPDX-License-Identifier: GPL-3.0-or-later
//! The comparison run after a command of the broadcast input line: when it goes to two
//! panes or more (and `broadcast.compare_outputs` is on), each pane's capture is armed before
//! the command is written (`capture.rs`); a 250 ms tick, only while a run collects, decides
//! when a pane is done (quiet for 1.5 s after a prompt, or 30 s, or the pane ended). Then the
//! captures are taken and compared in a background task (`compare::evaluate`). The result
//! marks the panes that differ, and the result card (`compare_card.rs`) shows it.
//!
//! Everything stays in memory and goes with the next command, "Clear marks" (the marks) or
//! the end of the broadcast. Nothing here writes to a pane.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::{Element, Task};

use crate::compare::{self, End, Options, Outcome, Special};
use crate::compare_card::{self, Focus, Shown};
use crate::i18n::{fill, tr};
use crate::modules::broadcast::app::Card;
use crate::modules::broadcast::ring::{BarStatus, Origin, RingId};
use crate::session::PaneId;
use crate::theme::PillKind;
use crate::{capture, clock, ticker, updater};
use crate::{App, Message};

/// The selection card's note after "Select only outliers".
fn outliers_note(count: usize) -> String {
    if count == 1 {
        tr("Checked: the pane outside the reference group. Applying makes it the broadcast; nothing is sent.").to_owned()
    } else {
        fill(
            tr("Checked: the {n} panes outside the reference group. Applying makes them the broadcast; nothing is sent."),
            &[("n", &count.to_string())],
        )
    }
}

/// How often a collecting run looks at its panes.
pub const TICK: Duration = Duration::from_millis(250);

/// A pane whose shell integration marked the command's end is done once it was quiet this
/// long (the prompt is drawn right after the mark).
pub const MARK_SETTLE: Duration = Duration::from_millis(200);

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// A look at the collecting panes.
    Tick,
    /// The background comparison of run `.0` finished.
    Done(u64, Arc<Outcome>),
    /// The background comparison of run `.0` could not finish.
    Failed(u64),
    /// The result card, at the group of this pane (its mark was clicked) or at the top.
    Show(Option<PaneId>),
}

/// Ticks while a run collects.
pub(crate) fn ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(TICK, || Message::Compare(Msg::Tick))
}

/// When a pane counts as done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Timing {
    /// Quiet this long after a prompt.
    pub quiet: Duration,
    /// At most this long after the command.
    pub max: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(1500),
            max: Duration::from_secs(30),
        }
    }
}

/// A pane of a collecting run.
#[derive(Debug)]
pub(crate) struct RunPane {
    pub id: PaneId,
    pub label: String,
    pub own: compare::Own,
    /// A full-screen program had the screen when the command was sent.
    pub full_screen: bool,
    pub prompt_row: Option<String>,
    pub end: Option<End>,
    /// What the capture collected, taken as soon as the pane was done (so what it prints
    /// later, a background job's note or a message to all users, is not part of it).
    pub captured: Option<capture::Captured>,
}

/// A run that collects.
#[derive(Debug)]
pub(crate) struct Run {
    pub id: u64,
    pub command: String,
    pub at_unix: u64,
    pub started: Instant,
    pub panes: Vec<RunPane>,
}

impl Run {
    /// How many panes are done.
    pub fn done(&self) -> usize {
        self.panes.iter().filter(|pane| pane.end.is_some()).count()
    }
}

/// A run whose captures are compared in the background.
#[derive(Debug)]
pub(crate) struct Comparing {
    pub id: u64,
    pub command: String,
    /// How many panes it compares.
    pub total: usize,
}

/// The comparison's state (application-wide: a broadcast spans windows).
#[derive(Debug, Default)]
pub(crate) struct Compare {
    pub run: Option<Run>,
    pub comparing: Option<Comparing>,
    pub outcome: Option<Arc<Outcome>>,
    /// The broadcast the run or result belongs to.
    pub ring: Option<RingId>,
    /// The panes show their marks.
    pub marks: bool,
    /// The result card's switches (kept for the next runs; memory only).
    pub options: Options,
    /// "Host names only" for the copied report (kept like the switches).
    pub host_names_only: bool,
    pub timing: Timing,
    next_run: u64,
}

/// The number of groups the input bar names for `outcome`: 1 ("Same output") only when every
/// pane answered alike; panes that did not answer properly count as groups of their own, as
/// the result card lists them; 0 ("Show last result") when no pane answered properly.
fn bar_groups(outcome: &Outcome) -> usize {
    match outcome.groups.len() {
        0 => 0,
        groups => groups + outcome.special.len(),
    }
}

impl Compare {
    /// What the input bar of the broadcast `ring` shows about the comparison: collecting,
    /// then comparing (all collected), then the number of groups (see `bar_groups`).
    pub fn status(&self, ring: Option<RingId>) -> Option<BarStatus> {
        if !self.has_result_for(ring) {
            return None;
        }
        if let Some(run) = &self.run {
            return Some(BarStatus::Collecting {
                done: run.done(),
                total: run.panes.len(),
            });
        }
        if let Some(comparing) = &self.comparing {
            return Some(BarStatus::Collecting {
                done: comparing.total,
                total: comparing.total,
            });
        }
        self.outcome
            .as_ref()
            .map(|outcome| BarStatus::Groups(bar_groups(outcome)))
    }

    /// Whether there is a run or result of the broadcast `ring` (`None`: no broadcast).
    pub fn has_result_for(&self, ring: Option<RingId>) -> bool {
        ring.is_some() && ring == self.ring && self.any()
    }

    /// A pane's mark: its group if that is not the reference, or why it did not answer.
    pub fn mark(&self, pane: PaneId) -> Option<(String, PillKind)> {
        if !self.marks {
            return None;
        }
        let outcome = self.outcome.as_ref()?;
        if let Some(group) = outcome.group_of(pane) {
            return group.first_diff.is_some().then(|| {
                (
                    fill(tr("Differs · {group}"), &[("group", &group.letter)]),
                    PillKind::Info,
                )
            });
        }
        let label = match outcome.special_of(pane)? {
            Special::Running => tr("Still running"),
            Special::NoAnswer => tr("No answer"),
            Special::FullScreen => tr("Full-screen"),
        };
        Some((label.to_owned(), PillKind::Neutral))
    }

    /// What the result card shows now.
    pub fn shown(&self) -> Option<Shown<'_>> {
        if let Some(run) = &self.run {
            return Some(Shown::Collecting {
                command: &run.command,
                done: run.done(),
                total: run.panes.len(),
            });
        }
        if let Some(comparing) = &self.comparing {
            return Some(Shown::Comparing {
                command: &comparing.command,
                total: comparing.total,
            });
        }
        self.outcome.as_deref().map(Shown::Result)
    }

    /// Whether there is a result or a run to show.
    pub fn any(&self) -> bool {
        self.run.is_some() || self.comparing.is_some() || self.outcome.is_some()
    }
}

/// The view of the result card for the open card's state.
pub(crate) fn card_view<'a>(
    state: &'a compare_card::State,
    compare: &'a Compare,
    anim: f32,
) -> Option<Element<'a, Message>> {
    let shown = compare.shown()?;
    Some(
        compare_card::view(state, shown, compare.marks, anim).map(|msg| {
            Message::BroadcastCard(crate::modules::broadcast::app::CardMsg::Result(msg))
        }),
    )
}

impl App {
    /// Starts comparing for a command of the input line, before it is written to `targets`
    /// (so no output is missed). Needs the setting, a command, and two running panes or more.
    pub(crate) fn start_compare(&mut self, targets: &[PaneId], bytes: &[u8], origin: Origin) {
        let Origin::InputLine(tab) = origin else {
            return;
        };
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let ring = self.any_tab(tab).and_then(|tab| tab.ring());
        let Some((command, running)) = self.compared_command(targets, bytes) else {
            // Not compared: the result shown is no longer that of the broadcast's last
            // command, so it goes (with its marks and cards).
            if ring.is_some() && self.compare.ring == ring {
                self.end_compare(true);
            }
            return;
        };
        // A new command replaces the old run and result (an open card shows the new run).
        self.end_compare(false);
        let id = self.compare.next_run;
        self.compare.next_run += 1;
        let cap = capture::cap_for(running.len());
        let now = Instant::now();
        let mut panes = Vec::with_capacity(running.len());
        for pane_id in running {
            let Some((tab, pane)) = self.tab_and_pane(pane_id) else {
                continue;
            };
            let mut candidates = self.scope_target(tab, pane).hosts;
            if let Some(identity) = pane.prompt.current() {
                candidates.push(format!("{}@{}", identity.user, identity.host));
            }
            if let Some(name) = pane
                .name
                .as_deref()
                .filter(|name| crate::hosts::validate_host(name))
            {
                candidates.push(name.to_owned());
            }
            pane.session.capture().arm(id, cap, now);
            panes.push(RunPane {
                id: pane_id,
                label: Self::pane_label(pane),
                own: compare::Own::new(candidates.iter().map(String::as_str)),
                full_screen: pane
                    .session
                    .mode()
                    .contains(alacritty_terminal::term::TermMode::ALT_SCREEN),
                prompt_row: pane.session.row_above_cursor(),
                end: None,
                captured: None,
            });
        }
        self.compare.ring = ring;
        self.compare.run = Some(Run {
            id,
            command,
            at_unix: clock::now_secs(),
            started: now,
            panes,
        });
    }

    /// The command of an input line to compare and the running panes it goes to: needs the
    /// setting, a command, and two running panes or more.
    fn compared_command(&self, targets: &[PaneId], bytes: &[u8]) -> Option<(String, Vec<PaneId>)> {
        if !self.settings.broadcast.compare_outputs {
            return None;
        }
        let command = String::from_utf8_lossy(bytes.strip_suffix(b"\r").unwrap_or(bytes));
        if command.trim().is_empty() {
            return None;
        }
        let running: Vec<PaneId> = targets
            .iter()
            .copied()
            .filter(|id| {
                self.any_pane(*id)
                    .is_some_and(|pane| pane.status.is_running())
            })
            .collect();
        (running.len() >= 2).then(|| (command.into_owned(), running))
    }

    /// Ends the run (its captures are dropped) and forgets the result and the marks;
    /// `close_cards` closes the result cards too.
    pub(crate) fn end_compare(&mut self, close_cards: bool) {
        if let Some(run) = self.compare.run.take() {
            for pane in &run.panes {
                if let Some(pane) = self.any_pane(pane.id) {
                    pane.session.capture().disarm();
                }
            }
        }
        self.compare.comparing = None;
        self.compare.outcome = None;
        self.compare.marks = false;
        self.compare.ring = None;
        if close_cards {
            self.close_result_cards();
        }
    }

    /// Closes the result card in every window.
    fn close_result_cards(&mut self) {
        for win in self.windows_mut() {
            if matches!(win.broadcast_card, Some(Card::Result(_))) {
                win.broadcast_card = None;
            }
        }
    }

    /// A broadcast ended (or changed): a run or result of a broadcast that no longer exists
    /// goes. `alive`: whether a ring still has panes.
    pub(crate) fn compare_ring_check(&mut self, alive: impl Fn(RingId) -> bool) {
        if let Some(ring) = self.compare.ring {
            if !alive(ring) {
                self.end_compare(true);
            }
        }
    }

    /// The tick: which panes are done, and once all are, the comparison in the background.
    pub(crate) fn compare_tick(&mut self, now: Instant) -> Task<Message> {
        let Some(run) = self.compare.run.as_ref() else {
            return Task::none();
        };
        let timing = self.compare.timing;
        let mut ends = Vec::new();
        for (index, pane) in run.panes.iter().enumerate() {
            if pane.end.is_some() {
                continue;
            }
            let found = self.any_pane(pane.id);
            let end = match found {
                None => Some(End::Closed),
                Some(found) if !found.status.is_running() => Some(End::Ended),
                Some(found) => match found.session.capture().progress(run.id) {
                    None => Some(End::Closed),
                    Some(progress) => {
                        let since_last = now.saturating_duration_since(progress.last);
                        let quiet = since_last >= timing.quiet;
                        let timed_out = now.saturating_duration_since(run.started) >= timing.max;
                        let full_screen = || {
                            found
                                .session
                                .mode()
                                .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
                        };
                        if progress.marked_end && since_last >= MARK_SETTLE {
                            // The marks said where the command ended: no need to wait for quiet.
                            Some(End::Done)
                        } else if quiet && full_screen() {
                            Some(End::Done)
                        } else if !quiet && !timed_out {
                            // Still busy: whether its prompt came back does not matter yet.
                            None
                        } else {
                            let prompt = compare::prompt_seen(&progress.tail);
                            if quiet && prompt {
                                Some(End::Done)
                            } else if timed_out {
                                Some(End::Timeout {
                                    prompt_seen: prompt,
                                })
                            } else {
                                None
                            }
                        }
                    }
                },
            };
            if let Some(end) = end {
                let captured = found.and_then(|found| found.session.capture().take(run.id));
                ends.push((index, end, captured));
            }
        }
        if let Some(run) = self.compare.run.as_mut() {
            for (index, end, captured) in ends {
                run.panes[index].end = Some(end);
                run.panes[index].captured = captured;
            }
            if run.panes.iter().all(|pane| pane.end.is_some()) {
                return self.finish_compare();
            }
        }
        Task::none()
    }

    /// Stops collecting ("Stop and compare", or every pane is done): a pane not done yet
    /// counts as answered when its prompt came back, else as still running; the captures go
    /// to the background comparison.
    pub(crate) fn finish_compare(&mut self) -> Task<Message> {
        let Some(run) = self.compare.run.take() else {
            return Task::none();
        };
        let mut inputs = Vec::with_capacity(run.panes.len());
        for pane in run.panes {
            let (end, captured) = match (self.any_pane(pane.id), pane.end) {
                (None, _) => (End::Closed, None),
                (Some(_), Some(end)) => (end, pane.captured),
                (Some(found), None) => {
                    let tap = found.session.capture();
                    let prompt_seen = tap
                        .progress(run.id)
                        .is_some_and(|progress| compare::prompt_seen(&progress.tail));
                    (End::Timeout { prompt_seen }, tap.take(run.id))
                }
            };
            let captured = captured.unwrap_or_default();
            inputs.push(compare::Input {
                pane: pane.id,
                label: pane.label,
                own: pane.own,
                end,
                bytes: captured.bytes,
                truncated: captured.truncated,
                full_screen: pane.full_screen,
                prompt_row: pane.prompt_row,
            });
        }
        let id = run.id;
        self.compare.comparing = Some(Comparing {
            id,
            command: run.command.clone(),
            total: inputs.len(),
        });
        let options = self.compare.options;
        let (command, at_unix) = (run.command, run.at_unix);
        let work = move || compare::evaluate(id, &command, at_unix, inputs, options);
        // Tests cannot run a task: they get the result right away.
        if cfg!(test) {
            self.compare_done(id, Arc::new(work()));
            return Task::none();
        }
        Task::perform(updater::blocking(work), move |result| match result {
            Ok(outcome) => Message::Compare(Msg::Done(id, Arc::new(outcome))),
            Err(_) => Message::Compare(Msg::Failed(id)),
        })
    }

    pub(crate) fn compare_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Tick => self.compare_tick(Instant::now()),
            Msg::Done(id, outcome) => {
                self.compare_done(id, outcome);
                Task::none()
            }
            Msg::Show(pane) => self.show_result(pane),
            Msg::Failed(id) => {
                if self
                    .compare
                    .comparing
                    .as_ref()
                    .is_some_and(|comparing| comparing.id == id)
                {
                    // Nothing to show: a card left open would show nothing and take the keys.
                    self.compare.comparing = None;
                    self.close_result_cards();
                    self.show_toast(tr("The comparison failed.").to_owned());
                }
                Task::none()
            }
        }
    }

    /// The background comparison of run `id` finished (also after a switch in the card).
    fn compare_done(&mut self, id: u64, outcome: Arc<Outcome>) {
        let waited = self
            .compare
            .comparing
            .as_ref()
            .is_some_and(|comparing| comparing.id == id);
        if waited {
            self.compare.comparing = None;
            self.compare.outcome = Some(outcome);
            self.compare.marks = true;
            return;
        }
        // Grouped again with other switches: kept if it is still the result shown and the
        // switches are still these.
        let current = self
            .compare
            .outcome
            .as_ref()
            .is_some_and(|known| known.run == id);
        if current && outcome.options == self.compare.options {
            self.compare.outcome = Some(outcome);
        }
    }

    /// Opens the result card (at the group of `pane`), in the acting window.
    pub(crate) fn show_result(&mut self, pane: Option<PaneId>) -> Task<Message> {
        if !self.compare.any() {
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        let focus = pane.and_then(|pane| {
            let outcome = self.compare.outcome.as_ref()?;
            if let Some(group) = outcome.group_of(pane) {
                return Some(Focus::Group(group.letter.clone()));
            }
            outcome.special_of(pane).map(Focus::Special)
        });
        let state = compare_card::State::at(focus, self.compare.host_names_only);
        let scroll = self
            .compare
            .outcome
            .as_ref()
            .and_then(|outcome| state.scroll_share(outcome));
        self.w.broadcast_card = Some(Card::Result(state));
        match scroll {
            Some(share) => iced::widget::operation::snap_to(
                iced::widget::Id::new(compare_card::LIST_ID),
                iced::widget::operation::RelativeOffset { x: 0.0, y: share },
            ),
            None => Task::none(),
        }
    }

    /// A message of the result card. None of them writes to a pane.
    pub(crate) fn compare_card_message(&mut self, message: compare_card::Msg) -> Task<Message> {
        match message {
            compare_card::Msg::Close => self.w.broadcast_card = None,
            compare_card::Msg::ClearMarks => self.compare.marks = false,
            compare_card::Msg::Stop => return self.finish_compare(),
            compare_card::Msg::Numbers(on) => {
                let options = Options {
                    numbers: on,
                    ..self.compare.options
                };
                return self.regroup(options);
            }
            compare_card::Msg::Ips(on) => {
                let options = Options {
                    ips: on,
                    ..self.compare.options
                };
                return self.regroup(options);
            }
            compare_card::Msg::HostNamesOnly(on) => {
                self.compare.host_names_only = on;
                if let Some(Card::Result(state)) = &mut self.w.broadcast_card {
                    state.host_names_only = on;
                }
            }
            message @ (compare_card::Msg::CopyText | compare_card::Msg::CopyMarkdown) => {
                let markdown = message == compare_card::Msg::CopyMarkdown;
                let Some(report) = self.compare_report(markdown) else {
                    return Task::none();
                };
                self.show_toast(tr("Result copied.").to_owned());
                return self.copy_to_clipboard(report);
            }
            compare_card::Msg::SelectOutliers => return self.select_outliers(),
            compare_card::Msg::Jump(pane) => {
                self.w.broadcast_card = None;
                let Some(revealed) = self.reveal_pane(pane) else {
                    self.show_toast(tr("This pane is closed.").to_owned());
                    return Task::none();
                };
                return self.finish_reveal(revealed);
            }
        }
        Task::none()
    }

    /// "Select only outliers": the selection card opens with exactly the outliers that are
    /// still open and running checked (and a note saying so). It changes no broadcast and
    /// sends nothing; the card's Apply makes them the broadcast (the result's one while it has
    /// members, else a new one).
    fn select_outliers(&mut self) -> Task<Message> {
        let Some(outcome) = self.compare.outcome.clone() else {
            return Task::none();
        };
        let open: BTreeSet<PaneId> = compare::outliers(&outcome)
            .into_iter()
            .filter(|id| {
                self.any_pane(*id)
                    .is_some_and(|pane| pane.status.is_running())
            })
            .collect();
        if open.is_empty() {
            self.show_toast(tr("No outlier is open any more.").to_owned());
            return Task::none();
        }
        self.w.broadcast_card = None;
        let editing = self
            .compare
            .ring
            .filter(|ring| self.ring_members(*ring).next().is_some());
        let task = self.open_broadcast_pick(editing);
        if let Some(state) = &mut self.w.broadcast_pick {
            state.check_only(&open);
            state.note = Some(outliers_note(open.len()));
        }
        task
    }

    /// The result as a report for the clipboard (text or Markdown, with or without the
    /// outputs as "Host names only" says).
    pub(crate) fn compare_report(&self, markdown: bool) -> Option<String> {
        let outcome = self.compare.outcome.as_ref()?;
        let hosts_only = self.compare.host_names_only;
        Some(if markdown {
            compare::report_markdown(outcome, hosts_only)
        } else {
            compare::report_text(outcome, hosts_only)
        })
    }

    /// Groups the result again with other switches (in the background).
    fn regroup(&mut self, options: Options) -> Task<Message> {
        self.compare.options = options;
        let Some(outcome) = self.compare.outcome.clone() else {
            return Task::none();
        };
        let id = outcome.run;
        let work = move || outcome.regrouped(options);
        if cfg!(test) {
            self.compare_done(id, Arc::new(work()));
            return Task::none();
        }
        Task::perform(updater::blocking(work), move |result| match result {
            Ok(outcome) => Message::Compare(Msg::Done(id, Arc::new(outcome))),
            Err(_) => Message::Compare(Msg::Tick),
        })
    }

    /// The mark in a pane's header row, if it has one.
    pub(crate) fn compare_mark(&self, pane: PaneId) -> Option<Element<'_, Message>> {
        let (label, kind) = self.compare.mark(pane)?;
        Some(crate::overlay::pill_button(
            label,
            kind,
            Message::Compare(Msg::Show(Some(pane))),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::broadcast::app::tab_pane_ids;
    use crate::modules::broadcast::ring as broadcast;
    use crate::pages::Axis;
    use crate::windows::WinKey;

    fn app() -> App {
        let mut app = crate::test_env::app();
        app.compare.timing = Timing {
            quiet: Duration::from_millis(150),
            max: Duration::from_secs(5),
        };
        app
    }

    fn screen(app: &App, id: PaneId) -> String {
        app.any_pane(id).expect("pane").session.visible_text()
    }

    /// Waits until every pane shows its prompt (so the command does not race the shell's
    /// start).
    fn prompts(app: &App, ids: &[PaneId]) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if ids.iter().all(|id| screen(app, *id).contains('$')) {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        panic!("no prompt");
    }

    /// A tab with `count` panes and the input line open over all of them.
    fn panes(app: &mut App, count: usize) -> Vec<PaneId> {
        for _ in 1..count {
            app.split_focused(Axis::Vertical);
        }
        let ids = tab_pane_ids(app.tab());
        prompts(app, &ids);
        let _ = app.toggle_input_line();
        ids
    }

    fn submit(app: &mut App, line: &str) {
        let _ = app.update(Message::Broadcast(broadcast::Msg::Input(line.to_owned())));
        let _ = app.update(Message::Broadcast(broadcast::Msg::Submit));
    }

    /// Ticks until the run is compared.
    fn settle(app: &mut App) {
        let end = Instant::now() + Duration::from_secs(10);
        while app.compare.run.is_some() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(40));
            let _ = app.compare_tick(Instant::now());
        }
        assert!(app.compare.run.is_none(), "the run ended");
    }

    fn outcome(app: &App) -> Arc<Outcome> {
        app.compare.outcome.clone().expect("a result")
    }

    fn lines(app: &App, ids: &[PaneId]) -> Vec<(String, String)> {
        ids.iter()
            .map(|id| {
                let pane = app.any_pane(*id).unwrap();
                (pane.line.line().to_owned(), pane.session.visible_text())
            })
            .collect()
    }

    #[test]
    fn the_same_output_everywhere_is_one_group_without_marks() {
        let mut app = app();
        let ids = panes(&mut app, 3);
        submit(&mut app, "echo same-$((1+1))");
        let run = app.compare.run.as_ref().expect("a run");
        assert_eq!(run.panes.len(), 3);
        assert!(ids
            .iter()
            .all(|id| app.any_pane(*id).unwrap().session.capture().armed()));
        let ring = app.tab().ring();
        assert!(matches!(
            app.compare.status(ring),
            Some(BarStatus::Collecting { total: 3, .. })
        ));
        settle(&mut app);
        let result = outcome(&app);
        assert_eq!(result.groups.len(), 1, "{result:?}");
        assert_eq!(result.groups[0].members.len(), 3);
        assert_eq!(result.groups[0].excerpt, ["same-2"]);
        assert!(result.special.is_empty());
        assert_eq!(app.compare.status(ring), Some(BarStatus::Groups(1)));
        assert!(app.compare.marks);
        assert!(ids.iter().all(|id| app.compare.mark(*id).is_none()));
        // The captures are taken: nothing is collected any more.
        assert!(ids
            .iter()
            .all(|id| !app.any_pane(*id).unwrap().session.capture().armed()));
    }

    #[test]
    fn differing_outputs_form_groups_and_get_marks() {
        let mut app = app();
        let ids = panes(&mut app, 3);
        // Every shell has its own process id.
        submit(&mut app, "echo $$");
        settle(&mut app);
        let result = outcome(&app);
        assert_eq!(result.groups.len(), 3);
        let marked: Vec<PaneId> = ids
            .iter()
            .copied()
            .filter(|id| app.compare.mark(*id).is_some())
            .collect();
        assert_eq!(marked.len(), 2);
        let (label, kind) = app.compare.mark(marked[0]).unwrap();
        assert!(label.starts_with("Differs · "), "{label}");
        assert_eq!(kind, PillKind::Info);
        // "Ignore numbers" makes them one group (the switch stays for the next runs).
        let _ = app.show_result(None);
        let _ = app.compare_card_message(compare_card::Msg::Numbers(true));
        assert_eq!(outcome(&app).groups.len(), 1);
        assert!(app.compare.options.numbers);
        assert!(ids.iter().all(|id| app.compare.mark(*id).is_none()));
        // "Clear marks": the result stays, the marks go.
        let _ = app.compare_card_message(compare_card::Msg::Numbers(false));
        assert!(app.compare.mark(marked[0]).is_some());
        let _ = app.compare_card_message(compare_card::Msg::ClearMarks);
        assert!(app.compare.mark(marked[0]).is_none());
        assert!(app.compare.outcome.is_some());
    }

    #[test]
    fn a_pane_closed_during_the_run_did_not_answer() {
        let mut app = app();
        let ids = panes(&mut app, 3);
        submit(&mut app, "sleep 1; echo late");
        let (index, handle) = app.w.locate(ids[2]).unwrap();
        let _ = app.close_pane_now(index, handle);
        settle(&mut app);
        let result = outcome(&app);
        assert_eq!(result.special_of(ids[2]), Some(Special::NoAnswer));
        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].excerpt, ["late"]);
        let (label, _) = app.compare.mark(ids[2]).unwrap();
        assert_eq!(label, "No answer");
        // The bar does not say "Same output": it counts the pane without an answer as a
        // group of its own, as the card lists it.
        assert_eq!(
            app.compare.status(app.tab().ring()),
            Some(BarStatus::Groups(2))
        );
    }

    #[test]
    fn the_bar_says_same_output_only_when_every_pane_answered_alike() {
        let member = |pane: PaneId| compare::Member {
            pane,
            label: format!("#{pane}"),
        };
        let mut outcome = Outcome {
            run: 1,
            command: "uptime".into(),
            at_unix: 0,
            options: Options::default(),
            panes: Vec::new(),
            groups: Vec::new(),
            special: vec![(Special::NoAnswer, vec![member(1), member(2)])],
        };
        // Nobody answered properly: no group to name.
        assert_eq!(bar_groups(&outcome), 0);
        outcome.groups.push(compare::Group {
            letter: "A".into(),
            members: vec![member(3)],
            excerpt: vec!["up 3 days".into()],
            lines: 1,
            first_diff: None,
            truncated: false,
        });
        assert_eq!(bar_groups(&outcome), 2);
        outcome.special.clear();
        assert_eq!(bar_groups(&outcome), 1);
    }

    #[test]
    fn only_commands_to_two_panes_or_more_are_compared_and_only_with_the_setting() {
        let mut app = app();
        let ids = panes(&mut app, 1);
        submit(&mut app, "echo one");
        assert!(app.compare.run.is_none());
        let mut app = super::tests::app();
        let ids2 = panes(&mut app, 2);
        app.settings.broadcast.compare_outputs = false;
        submit(&mut app, "echo off");
        assert!(app.compare.run.is_none());
        assert!(ids.iter().chain(&ids2).all(|id| app
            .any_pane(*id)
            .is_none_or(|pane| !pane.session.capture().armed())));
        // An empty line is no command to compare.
        app.settings.broadcast.compare_outputs = true;
        submit(&mut app, "  ");
        assert!(app.compare.run.is_none());
    }

    #[test]
    fn a_new_command_replaces_the_result_and_the_end_of_the_broadcast_drops_it() {
        let mut app = app();
        let ids = panes(&mut app, 2);
        submit(&mut app, "echo $$");
        settle(&mut app);
        let first = outcome(&app).run;
        let _ = app.show_result(None);
        // The next command: the old result goes, the card shows the new run.
        submit(&mut app, "echo next");
        assert!(app.compare.outcome.is_none());
        assert!(!app.compare.marks);
        let run = app.compare.run.as_ref().unwrap();
        assert_ne!(run.id, first);
        assert!(matches!(
            app.compare.shown(),
            Some(Shown::Collecting { total: 2, .. })
        ));
        assert!(matches!(app.w.broadcast_card, Some(Card::Result(_))));
        // "Stop and compare" ends the wait at once.
        let _ = app.compare_card_message(compare_card::Msg::Stop);
        assert!(app.compare.run.is_none());
        assert!(app.compare.outcome.is_some());
        // Stopping the broadcast drops result, marks and card.
        let ring = app.tab().ring().unwrap();
        app.stop_ring(ring);
        assert!(!app.compare.any());
        assert!(app.compare.ring.is_none());
        assert!(app.w.broadcast_card.is_none());
        assert!(ids.iter().all(|id| app.compare.mark(*id).is_none()));
    }

    #[test]
    fn stop_and_compare_counts_panes_whose_prompt_came_back_as_answered() {
        let mut app = app();
        app.compare.timing = Timing {
            quiet: Duration::from_secs(60),
            max: Duration::from_secs(120),
        };
        let ids = panes(&mut app, 2);
        submit(&mut app, "echo s-$((1+1))");
        let run = app.compare.run.as_ref().expect("a run").id;
        let end = Instant::now() + Duration::from_secs(5);
        let answered = |app: &App| {
            ids.iter().all(|id| {
                app.any_pane(*id)
                    .and_then(|pane| pane.session.capture().progress(run))
                    .is_some_and(|progress| {
                        compare::prompt_seen(&progress.tail)
                            && progress.tail.windows(3).any(|w| w == b"s-2")
                    })
            })
        };
        while !answered(&app) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(answered(&app), "both panes answered");
        // Long before the quiet time: the panes are not done, but their prompt is back.
        let _ = app.compare_tick(Instant::now());
        assert!(app.compare.run.is_some());
        let _ = app.compare_card_message(compare_card::Msg::Stop);
        let result = outcome(&app);
        assert!(result.special.is_empty(), "{result:?}");
        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].members.len(), 2);
        assert_eq!(result.groups[0].excerpt, ["s-2"]);
        assert_eq!(compare::special_heading(Special::Running), "Still running");
    }

    #[test]
    fn a_pane_whose_marks_say_the_command_ended_is_done_without_the_quiet_time() {
        let mut app = app();
        app.compare.timing = Timing {
            quiet: Duration::from_secs(60),
            max: Duration::from_secs(120),
        };
        let ids = panes(&mut app, 2);
        // The marks a shell with the integration prints around a command's output.
        submit(
            &mut app,
            "printf '\\033]133;C\\007m-%s\\n\\033]133;D;0\\007' $((3+4))",
        );
        let started = Instant::now();
        settle(&mut app);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "long before the quiet time"
        );
        let result = outcome(&app);
        assert!(result.special.is_empty(), "{result:?}");
        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].members.len(), ids.len());
    }

    #[test]
    fn what_a_pane_prints_after_it_is_done_is_not_compared() {
        let mut app = app();
        let ids = panes(&mut app, 2);
        // The second pane waits two seconds before it answers.
        app.any_pane(ids[1]).unwrap().session.write(&b"W=2\r"[..]);
        assert!(shows(&app, &ids[1..], "W=2"));
        std::thread::sleep(Duration::from_millis(200));
        submit(&mut app, "sleep ${W:-0}; echo x-$((2+3))");
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            let _ = app.compare_tick(Instant::now());
            if app.compare.run.as_ref().unwrap().panes[0].end.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let run = app.compare.run.as_ref().expect("still collecting");
        assert_eq!(run.panes[0].end, Some(End::Done));
        assert_eq!(run.panes[1].end, None);
        assert!(!app.any_pane(ids[0]).unwrap().session.capture().armed());
        // Late output in the first pane: its old prompt line would become output.
        app.any_pane(ids[0])
            .unwrap()
            .session
            .write(&b"echo late-$((1))\r"[..]);
        assert!(shows(&app, &ids[..1], "late-1"));
        settle(&mut app);
        let result = outcome(&app);
        assert_eq!(result.groups.len(), 1, "{result:?}");
        assert_eq!(result.groups[0].excerpt, ["x-5"]);
    }

    #[test]
    fn a_command_that_is_not_compared_drops_the_last_result() {
        let mut app = app();
        let ids = panes(&mut app, 2);
        submit(&mut app, "echo $$");
        settle(&mut app);
        let ring = app.tab().ring();
        assert_eq!(app.compare.status(ring), Some(BarStatus::Groups(2)));
        let _ = app.show_result(None);
        // An empty line is no command: the result stays.
        submit(&mut app, " ");
        assert!(app.compare.outcome.is_some());
        // Only one pane still running: not compared, and the old result goes.
        app.any_pane_mut(ids[1]).unwrap().status = crate::connection::Status::Disconnected;
        submit(&mut app, "echo fixed");
        assert!(app.compare.run.is_none());
        assert!(!app.compare.any());
        assert_eq!(app.compare.status(ring), None);
        assert!(app.w.broadcast_card.is_none(), "no empty card is left open");
        assert!(ids.iter().all(|id| app.compare.mark(*id).is_none()));
        // The same with the setting switched off.
        app.any_pane_mut(ids[1]).unwrap().status = crate::connection::Status::Running;
        submit(&mut app, "echo $$");
        settle(&mut app);
        assert!(app.compare.outcome.is_some());
        app.settings.broadcast.compare_outputs = false;
        submit(&mut app, "echo off");
        assert!(!app.compare.any());
    }

    #[test]
    fn a_failed_comparison_closes_the_card_and_says_so() {
        let mut app = app();
        app.compare.comparing = Some(Comparing {
            id: 4,
            command: "uptime".into(),
            total: 2,
        });
        app.w.broadcast_card = Some(Card::Result(compare_card::State::default()));
        // Another run's failure changes nothing.
        let _ = app.compare_message(Msg::Failed(3));
        assert!(app.compare.comparing.is_some());
        assert!(app.w.broadcast_card.is_some());
        let _ = app.compare_message(Msg::Failed(4));
        assert!(app.compare.comparing.is_none());
        assert!(app.w.broadcast_card.is_none());
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("The comparison failed.")
        );
    }

    #[test]
    fn the_result_card_never_writes_to_a_pane() {
        let mut app = app();
        let ids = panes(&mut app, 3);
        submit(&mut app, "echo $$");
        settle(&mut app);
        std::thread::sleep(Duration::from_millis(200));
        let before = lines(&app, &ids);
        let rings: Vec<_> = ids
            .iter()
            .map(|id| app.any_pane(*id).unwrap().ring)
            .collect();
        let history = app.broadcast_history.entries().count();
        let _ = app.show_result(Some(ids[1]));
        assert!(matches!(app.w.broadcast_card, Some(Card::Result(_))));
        for message in [
            compare_card::Msg::Numbers(true),
            compare_card::Msg::Ips(true),
            compare_card::Msg::Numbers(false),
            compare_card::Msg::Ips(false),
            compare_card::Msg::Stop,
            compare_card::Msg::ClearMarks,
            compare_card::Msg::HostNamesOnly(true),
            compare_card::Msg::CopyText,
            compare_card::Msg::CopyMarkdown,
            compare_card::Msg::HostNamesOnly(false),
            compare_card::Msg::CopyText,
            compare_card::Msg::Jump(ids[2]),
            compare_card::Msg::Jump(9_999),
            compare_card::Msg::SelectOutliers,
            compare_card::Msg::Close,
        ] {
            let _ = app.show_result(None);
            let _ = app.update(Message::BroadcastCard(
                crate::modules::broadcast::app::CardMsg::Result(message),
            ));
        }
        // Keys too: Escape closes, nothing reaches a shell.
        let _ = app.show_result(None);
        let _ = app.broadcast_card_key(
            &iced::keyboard::Key::Character("x".into()),
            iced::keyboard::Modifiers::empty(),
        );
        let _ = app.broadcast_card_key(
            &iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            iced::keyboard::Modifiers::empty(),
        );
        assert!(app.w.broadcast_card.is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(lines(&app, &ids), before, "no pane got anything");
        let after: Vec<_> = ids
            .iter()
            .map(|id| app.any_pane(*id).unwrap().ring)
            .collect();
        assert_eq!(after, rings, "the broadcast is unchanged");
        assert_eq!(app.broadcast_history.entries().count(), history);
        assert!(app
            .notices
            .iter()
            .chain(app.w.toast.iter().map(|toast| &toast.text))
            .any(|text| text == "This pane is closed."));
        // The jump went to its pane.
        assert_eq!(app.focused().id, ids[2]);
    }

    /// Waits until every pane in `ids` shows `text`.
    fn shows(app: &App, ids: &[PaneId], text: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if ids.iter().all(|id| screen(app, *id).contains(text)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        false
    }

    #[test]
    fn select_only_outliers_checks_them_and_sends_nothing_until_applied() {
        let mut app = app();
        let ids = panes(&mut app, 3);
        // Every shell has its own process id: three groups, the first pane is the reference.
        submit(&mut app, "echo $$");
        settle(&mut app);
        std::thread::sleep(Duration::from_millis(200));
        let result = outcome(&app);
        assert_eq!(result.groups.len(), 3);
        assert_eq!(result.groups[0].members[0].pane, ids[0]);
        assert_eq!(compare::outliers(&result), [ids[1], ids[2]]);
        let ring = app.compare.ring.expect("the result's broadcast");
        let before = lines(&app, &ids);
        let _ = app.show_result(None);
        let _ = app.update(Message::BroadcastCard(
            crate::modules::broadcast::app::CardMsg::Result(compare_card::Msg::SelectOutliers),
        ));
        assert!(app.w.broadcast_card.is_none(), "the result card closes");
        let pick = app.w.broadcast_pick.as_ref().expect("the selection card");
        assert_eq!(pick.checked(), [ids[1], ids[2]]);
        assert_eq!(pick.editing, Some(ring));
        assert_eq!(
            pick.note.as_deref(),
            Some("Checked: the 2 panes outside the reference group. Applying makes them the broadcast; nothing is sent.")
        );
        // Nothing changed yet: the broadcast and the panes are as they were.
        assert_eq!(app.ring_scope(ring).len(), 3);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(lines(&app, &ids), before, "no pane got anything");
        // Apply: the broadcast is the outliers; the next command reaches only them.
        let _ = app.update(Message::BroadcastPick(
            crate::modules::broadcast::pick::Msg::Apply,
        ));
        assert!(app.w.broadcast_pick.is_none());
        assert_eq!(app.ring_scope(ring), [(ids[1], false), (ids[2], false)]);
        submit(&mut app, "echo out-$((6*7))");
        assert!(shows(&app, &ids[1..], "out-42"), "{}", screen(&app, ids[1]));
        assert!(!screen(&app, ids[0]).contains("out-42"));
    }

    #[test]
    fn select_only_outliers_without_an_open_outlier_says_so() {
        let mut app = app();
        let ids = panes(&mut app, 2);
        submit(&mut app, "echo $$");
        settle(&mut app);
        let _ = app.show_result(None);
        let outliers = compare::outliers(&outcome(&app));
        assert_eq!(outliers, [ids[1]]);
        app.any_pane_mut(ids[1]).unwrap().status = crate::connection::Status::Disconnected;
        let _ = app.compare_card_message(compare_card::Msg::SelectOutliers);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("No outlier is open any more.")
        );
        assert!(matches!(app.w.broadcast_card, Some(Card::Result(_))));
        assert!(app.w.broadcast_pick.is_none());
        // The note names a single pane.
        assert_eq!(
            outliers_note(1),
            "Checked: the pane outside the reference group. Applying makes it the broadcast; nothing is sent."
        );
    }

    #[test]
    fn the_result_is_copied_as_a_report() {
        let mut app = app();
        let _ids = panes(&mut app, 2);
        submit(&mut app, "echo same");
        settle(&mut app);
        let _ = app.show_result(None);
        let _ = app.compare_card_message(compare_card::Msg::CopyText);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Result copied.")
        );
        let text = app.compare_report(false).expect("a report");
        assert!(
            text.starts_with("Broadcast result\nCommand: echo same\nTime: "),
            "{text}"
        );
        assert!(text.contains("Panes: 2 · Groups: 1\n"), "{text}");
        assert!(text.contains("\n    same\n"), "{text}");
        // "Host names only" leaves out the outputs, and is kept for the next time.
        let _ = app.compare_card_message(compare_card::Msg::HostNamesOnly(true));
        assert!(matches!(
            &app.w.broadcast_card,
            Some(Card::Result(state)) if state.host_names_only
        ));
        let markdown = app.compare_report(true).expect("a report");
        assert!(markdown.starts_with("## Broadcast result\n"), "{markdown}");
        assert!(
            markdown.contains("- **Command:** `echo same`\n"),
            "{markdown}"
        );
        assert!(!markdown.contains("```"), "{markdown}");
        let _ = app.compare_card_message(compare_card::Msg::Close);
        let _ = app.show_result(None);
        assert!(matches!(
            &app.w.broadcast_card,
            Some(Card::Result(state)) if state.host_names_only
        ));
        // Without a result there is nothing to copy.
        app.end_compare(true);
        assert_eq!(app.compare_report(false), None);
    }

    #[test]
    fn a_chip_shows_its_pane_in_another_window() {
        let mut app = app();
        app.w.window = Some(iced::window::Id::unique());
        let first: WinKey = app.w.key;
        let a = tab_pane_ids(app.tab())[0];
        let second = app.open_window_for_test();
        let b = tab_pane_ids(app.tab())[0];
        prompts(&app, &[a, b]);
        app.start_ring(&[a, b], false);
        let _ = app.toggle_input_line();
        submit(&mut app, "echo $$");
        settle(&mut app);
        assert_eq!(outcome(&app).groups.len(), 2);
        // From the first window, the chip of the pane in the second one.
        assert!(app.make_acting(first));
        app.make_current(first);
        let _ = app.show_result(None);
        let _ = app.compare_card_message(compare_card::Msg::Jump(b));
        assert!(app.w.broadcast_card.is_none());
        let win = app.win(second).unwrap();
        assert_eq!(win.focused().id, b);
        if !crate::startup::on_wayland() {
            assert_eq!(app.current, second);
        }
    }
}
