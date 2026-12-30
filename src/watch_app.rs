// SPDX-License-Identifier: GPL-3.0-or-later
//! Watch mode in the application (see `watch.rs` for the parts without the app).
//!
//! Why this way: a watch reuses what the pane already has instead of running the command on
//! the side. Each run goes into the pane's own shell, exactly like a snippet that presses
//! Enter (`App::deliver`, never to the other panes of a broadcast), and the shell
//! integration's marks (OSC 133, `blocks.rs`) say where that run's output starts and ends and
//! with which exit code. So the command runs where the user is (also over ssh, in the remote
//! shell, with its environment), nothing new is started on any host, and the output of two
//! consecutive runs is compared from the grid. Without the marks nothing can tell where a run
//! ends: the form says so and does not start.
//!
//! A run is only sent while the shell waits at a marked prompt with an empty command line and
//! no question about the pane is open; otherwise it waits (it is never queued twice). The next
//! run is due one interval after the last was sent, once that one ended. Ticks only run while
//! a watch runs (a stopped one keeps its bar and history without them).
//!
//! Safety: nothing runs before the user presses "Start watch"; on a live host that needs the
//! form's confirmation first, and a pane that turns live later stops a watch that was not
//! confirmed for one. "Stop" always works (a run under way is not interrupted); a closed pane
//! takes its watch with it. With "Stop when a run fails" an exit code other than 0 stops it.

use crate::present_view::text;
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime};

use iced::widget::container;
use iced::{Element, Length, Task};

use crate::blocks::{self, BlockId};
use crate::i18n::{count_text, fill, tr};
use crate::modules::broadcast::ring::Origin;
use crate::overlay::{self, BarKind};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::watch::{self, Phase, Stop, Watch};
use crate::watch_card::{self, LiveNote, Mode, Setup};
use crate::{guard, ticker, App, Message, Pane, Win};

/// How often running watches look at their panes (and their bars count down).
pub const TICK: Duration = Duration::from_millis(500);

/// The watches by pane (application-wide: a pane may be in any window).
pub(crate) type Watches = BTreeMap<PaneId, Watch>;

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// A look at the watches.
    Tick,
    /// "Watch command…" for this pane: the form (or its runs while a watch runs there).
    Open(PaneId),
    /// The runs of the pane's watch.
    Show(PaneId),
    /// Stop the pane's watch (its history stays).
    Stop(PaneId),
    /// Forget the pane's stopped watch and its history (the bar's "Close").
    Dismiss(PaneId),
    Card(watch_card::Msg),
}

/// Ticks while there is a watch.
pub(crate) fn ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(TICK, || Message::Watch(Msg::Tick))
}

/// The watch's state in words, for its bar and card.
pub(crate) fn status_text(watch: &Watch, now: Instant) -> String {
    match watch.stopped {
        Some(Stop::User) => tr("stopped").to_owned(),
        Some(Stop::Failed(code)) => fill(
            tr("stopped: a run ended with exit code {code}"),
            &[("code", &code.to_string())],
        ),
        Some(Stop::Live) => tr("stopped: the pane is on a live host now").to_owned(),
        Some(Stop::Ended) => tr("stopped: the program in the pane ended").to_owned(),
        None => match watch.phase {
            Phase::Running { .. } => fill(
                tr("run {number} is running"),
                &[("number", &watch.runs.to_string())],
            ),
            Phase::Due(_) if watch.waiting => {
                tr("waiting for the shell to take a command").to_owned()
            }
            Phase::Due(at) => {
                let secs = at.saturating_duration_since(now).as_millis().div_ceil(1000);
                let secs = usize::try_from(secs).unwrap_or(usize::MAX);
                count_text(secs, "next run in 1 s", "next run in {count} s")
            }
        },
    }
}

/// What a tick does with one watch (worked out first, done after: the panes are borrowed
/// while they are looked at).
enum Step {
    /// The pane is gone: the watch goes with it.
    Gone,
    Stop(Stop),
    Send(BlockId),
    Wait,
    Finished(Option<i32>, String, bool),
    Lost,
}

impl App {
    pub(crate) fn watch_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Tick => {
                self.watch_tick(Instant::now());
                Task::none()
            }
            Msg::Open(pane) => self.open_watch(pane),
            Msg::Show(pane) => {
                if self.watches.contains_key(&pane) {
                    self.close_menus_for_card();
                    self.w.watch_card = Some(watch_card::State::runs(pane));
                }
                Task::none()
            }
            Msg::Stop(pane) => {
                self.stop_watch(pane, Stop::User);
                Task::none()
            }
            Msg::Dismiss(pane) => {
                if self
                    .watches
                    .get(&pane)
                    .is_some_and(|watch| !watch.is_active())
                {
                    self.watches.remove(&pane);
                    self.close_watch_cards(|card| card.pane == pane);
                }
                Task::none()
            }
            Msg::Card(message) => self.watch_card_message(message),
        }
    }

    fn close_menus_for_card(&mut self) {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        crate::focus::clear(crate::focus::Scope::Watch);
    }

    /// "Watch command…": the runs while the pane has a running watch, else the form, filled
    /// from a stopped watch of the pane or else with the command of its selected (or newest)
    /// command block.
    pub(crate) fn open_watch(&mut self, id: PaneId) -> Task<Message> {
        if self.watches.get(&id).is_some_and(Watch::is_active) {
            return self.watch_message(Msg::Show(id));
        }
        let Some(pane) = self.any_pane(id).filter(|pane| pane.status.is_running()) else {
            return Task::none();
        };
        let (command, interval, stop_on_error) = match self.watches.get(&id) {
            Some(old) => (
                old.command.clone(),
                old.interval.as_secs(),
                old.stop_on_error,
            ),
            None => (
                pane.palette_block()
                    .and_then(|block| pane.session.block_command(block))
                    .and_then(|command| watch::clean_command(&command).ok())
                    .unwrap_or_default(),
                watch::DEFAULT_INTERVAL,
                false,
            ),
        };
        // A marked prompt waits, or a marked command ran: the shell integration is there.
        let marks = pane.session.open_prompt_block().is_some()
            || pane.session.newest_finished_block().is_some_and(|block| {
                blocks::lock(pane.session.blocks())
                    .get(block)
                    .is_some_and(|block| !block.estimated)
            });
        let live = self.watch_live_note(pane, &command);
        let setup = Setup {
            command,
            interval: interval.to_string(),
            stop_on_error,
            live,
            confirm_live: false,
            marks,
        };
        self.close_menus_for_card();
        let card = watch_card::State::setup(id, setup);
        let task = card.focus_first().map(|msg| Message::Watch(Msg::Card(msg)));
        self.w.watch_card = Some(card);
        task
    }

    /// The live host `pane` is on, as the form names it; `None` when the guard does not count
    /// the pane as live.
    fn watch_live_host(&self, pane: &Pane) -> Option<String> {
        self.guard_live(pane).then(|| {
            pane.host
                .clone()
                .or_else(|| pane.prompt.current().map(|identity| identity.host.clone()))
                .or_else(|| pane.foreground_connection().map(|seen| seen.host))
                .unwrap_or_else(|| Self::pane_label(pane))
        })
    }

    /// The live host `pane` is on, with the guard's rule `command` matches; `None` when the
    /// guard does not count the pane as live.
    fn watch_live_note(&self, pane: &Pane, command: &str) -> Option<LiveNote> {
        Some(LiveNote {
            host: self.watch_live_host(pane)?,
            rule: self.watch_rule(command),
        })
    }

    /// The rule of the live host guard `command` matches, if any.
    fn watch_rule(&self, command: &str) -> Option<String> {
        guard::dangerous_line(command, &self.settings.broadcast.confirm_commands)
            .map(|(_, rule)| rule)
    }

    fn watch_card_message(&mut self, message: watch_card::Msg) -> Task<Message> {
        let rule = match &message {
            watch_card::Msg::Command(command) => self.watch_rule(command),
            _ => None,
        };
        let Some(card) = self.w.watch_card.as_mut() else {
            return Task::none();
        };
        if card.update_form(&message) {
            // The guard's rule follows the command typed.
            if let (watch_card::Msg::Command(_), Mode::Setup(setup)) = (&message, &mut card.mode) {
                if let Some(live) = &mut setup.live {
                    live.rule = rule;
                }
            }
            return Task::none();
        }
        let pane = card.pane;
        match message {
            watch_card::Msg::Start => self.start_watch(),
            watch_card::Msg::Older | watch_card::Msg::Newer | watch_card::Msg::Newest => {
                if let (Some(card), Some(watch)) =
                    (self.w.watch_card.as_mut(), self.watches.get(&pane))
                {
                    card.step(&message, watch);
                }
                Task::none()
            }
            watch_card::Msg::Stop => {
                self.stop_watch(pane, Stop::User);
                Task::none()
            }
            watch_card::Msg::Close => {
                self.w.watch_card = None;
                Task::none()
            }
            watch_card::Msg::Command(_)
            | watch_card::Msg::Interval(_)
            | watch_card::Msg::StopOnError(_)
            | watch_card::Msg::ConfirmLive(_) => Task::none(),
        }
    }

    /// "Start watch" in the form: checked once more (the pane may have turned live, or gone to
    /// another live host, since the form opened: then the form asks first), then the watch
    /// replaces any old one of the pane and its first run goes out right away if the shell
    /// waits.
    fn start_watch(&mut self) -> Task<Message> {
        let Some(card) = &self.w.watch_card else {
            return Task::none();
        };
        let Mode::Setup(setup) = &card.mode else {
            return Task::none();
        };
        let id = card.pane;
        if setup.problem().is_some() {
            return Task::none();
        }
        let (Ok(command), Some(interval)) = (
            watch::clean_command(&setup.command),
            watch::parse_interval(&setup.interval),
        ) else {
            return Task::none();
        };
        let (stop_on_error, confirmed, asked) = (
            setup.stop_on_error,
            setup.confirm_live,
            setup.live.as_ref().map(|live| live.host.clone()),
        );
        let Some(pane) = self.any_pane(id).filter(|pane| pane.status.is_running()) else {
            self.w.watch_card = None;
            return Task::none();
        };
        let live = self.watch_live_host(pane);
        if live.is_some() && live != asked {
            if let Some(live) = self.watch_live_note(pane, &command) {
                if let Some(Mode::Setup(setup)) =
                    self.w.watch_card.as_mut().map(|card| &mut card.mode)
                {
                    setup.live = Some(live);
                    setup.confirm_live = false;
                }
                return Task::none();
            }
        }
        let watch = Watch::new(
            command,
            Duration::from_secs(interval),
            stop_on_error,
            live.filter(|_| confirmed),
            Instant::now(),
        );
        self.watches.insert(id, watch);
        self.w.watch_card = None;
        self.watch_tick(Instant::now());
        Task::none()
    }

    /// Stops the pane's watch (a run under way goes on in the shell; its result is not
    /// kept). Its bar and history stay until it is closed.
    pub(crate) fn stop_watch(&mut self, pane: PaneId, reason: Stop) {
        if let Some(watch) = self
            .watches
            .get_mut(&pane)
            .filter(|watch| watch.is_active())
        {
            watch.stopped = Some(reason);
            watch.waiting = false;
        }
    }

    /// Closes the watch cards that `close` picks, in every window.
    fn close_watch_cards(&mut self, close: impl Fn(&watch_card::State) -> bool) {
        for win in self.windows_mut() {
            if win.watch_card.as_ref().is_some_and(&close) {
                win.watch_card = None;
            }
        }
    }

    /// The prompt block a run can go into now: a marked prompt waits (no full-screen program)
    /// with an empty command line, and no question about the pane is open anywhere.
    fn watch_prompt(&self, pane: &Pane) -> Option<BlockId> {
        if pane.line.uncertain() || !pane.line.line().is_empty() || self.input_held(&[pane.id]) {
            return None;
        }
        pane.session.open_prompt_block()
    }

    /// Whether the watches need ticks: one runs, or the pane of a stopped one is gone (the
    /// tick takes it away). A stopped watch alone changes nothing over time.
    pub(crate) fn watch_ticking(&self) -> bool {
        self.watches
            .iter()
            .any(|(id, watch)| watch.is_active() || self.any_pane(*id).is_none())
    }

    /// One look at every watch at `now`: a closed pane takes its watch along, an ended run is
    /// recorded, a due run goes out when the shell waits.
    pub(crate) fn watch_tick(&mut self, now: Instant) {
        let ids: Vec<PaneId> = self.watches.keys().copied().collect();
        for id in ids {
            let Some(watch) = self.watches.get(&id) else {
                continue;
            };
            let step = match self.any_pane(id) {
                None => Step::Gone,
                Some(_) if !watch.is_active() => continue,
                Some(pane) if !pane.status.is_running() => Step::Stop(Stop::Ended),
                Some(pane) => match watch.phase {
                    Phase::Running { block, .. } => {
                        let found = blocks::lock(pane.session.blocks())
                            .get(block)
                            .map(|block| (block.state(), block.exit));
                        match found {
                            None => Step::Lost,
                            Some((blocks::State::Finished, exit)) => {
                                let (output, cut) = pane
                                    .session
                                    .block_output(block, watch::MAX_RUN_BYTES)
                                    .unwrap_or_default();
                                Step::Finished(exit, output, cut)
                            }
                            Some(_) => continue,
                        }
                    }
                    Phase::Due(_) if !watch.due(now) => continue,
                    // Checked before every run: the pane may have gone to a live host, or to
                    // another one than the start was confirmed for.
                    Phase::Due(_)
                        if self
                            .watch_live_host(pane)
                            .is_some_and(|host| watch.live_confirmed.as_ref() != Some(&host)) =>
                    {
                        Step::Stop(Stop::Live)
                    }
                    Phase::Due(_) => match self.watch_prompt(pane) {
                        Some(block) => Step::Send(block),
                        None => Step::Wait,
                    },
                },
            };
            if let Step::Send(_) = step {
                let command = watch.command.clone();
                // Only into its own pane, like a snippet that presses Enter.
                self.deliver(&[id], command.as_bytes(), Origin::Snippet(id, true));
            }
            if let Step::Gone = step {
                self.watches.remove(&id);
                self.close_watch_cards(|card| card.pane == id);
                continue;
            }
            let Some(watch) = self.watches.get_mut(&id) else {
                continue;
            };
            match step {
                Step::Gone => {}
                Step::Stop(reason) => watch.stopped = Some(reason),
                Step::Send(block) => watch.sent(block, now),
                Step::Wait => watch.waiting = true,
                Step::Finished(exit, output, cut) => {
                    watch.finished(exit, output, cut, SystemTime::now())
                }
                Step::Lost => watch.lost(),
            }
        }
    }

    /// The bar below a pane's terminal while it has a watch: what runs, how often, its state,
    /// and the buttons to show its runs and to stop (or, once stopped, to close) it.
    fn watch_bar(&self, pane: PaneId, width: f32, now: Instant) -> Option<Element<'_, Message>> {
        let watch = self.watches.get(&pane)?;
        let t = theme::tokens();
        let active = watch.is_active();
        let pill = if active {
            overlay::pill(tr("Watching"), PillKind::Verdigris)
        } else {
            overlay::pill(tr("Stopped"), PillKind::Neutral)
        };
        let mut buttons = vec![overlay::compact_action(
            tr("Show"),
            ButtonKind::Secondary,
            Some(Message::Watch(Msg::Show(pane))),
        )];
        buttons.push(if active {
            overlay::compact_action(
                tr("Stop"),
                ButtonKind::Danger,
                Some(Message::Watch(Msg::Stop(pane))),
            )
        } else {
            overlay::compact_action(
                tr("Close"),
                ButtonKind::Secondary,
                Some(Message::Watch(Msg::Dismiss(pane))),
            )
        });
        let message = fill(
            tr("{command} · every {seconds} s · {status}"),
            &[
                ("command", &watch.command),
                ("seconds", &watch.interval.as_secs().to_string()),
                ("status", &status_text(watch, now)),
            ],
        );
        // Room for the pill and two buttons (estimated like the tunnel bar's).
        let room = width - dim::scaled(260.0);
        let label = text(crate::titlebar::fit_title(
            &message,
            room.max(0.0),
            dim::font_ui(),
        ))
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None)
        .color(if active { t.text } else { t.text_secondary });
        let label = container(label).width(Length::Fill).clip(true);
        let content = iced::widget::row![pill, label]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        let kind = if active {
            BarKind::Accent
        } else {
            BarKind::Neutral
        };
        Some(overlay::bar(overlay::bar_row(content.into(), buttons), kind).into())
    }

    /// The pane's terminal with its watch bar below it, if it has a watch.
    pub(crate) fn with_watch_bar<'a>(
        &'a self,
        canvas: Element<'a, Message>,
        pane: PaneId,
        width: f32,
        now: Instant,
    ) -> Element<'a, Message> {
        match self.watch_bar(pane, width, now) {
            Some(bar) => iced::widget::column![canvas, bar]
                .spacing(dim::space_s())
                .into(),
            None => canvas,
        }
    }

    /// The open watch card of `win`.
    pub(crate) fn watch_card_layer<'a>(
        &'a self,
        win: &'a Win,
        anim: f32,
        now: Instant,
    ) -> Option<Element<'a, Message>> {
        let card = win.watch_card.as_ref()?;
        let watch = self.watches.get(&card.pane);
        let shown = watch_card::Shown {
            watch,
            status: watch
                .map(|watch| status_text(watch, now))
                .unwrap_or_default(),
            clock: self.settings.meter.clock,
        };
        Some(watch_card::view(card, shown, anim).map(|msg| Message::Watch(Msg::Card(msg))))
    }

    /// A key for the open card (`captured`: a text field took it; then only Escape counts).
    pub(crate) fn watch_card_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        captured: bool,
    ) -> Task<Message> {
        let escape = matches!(
            key,
            iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape)
        );
        if captured && !escape {
            return Task::none();
        }
        let Some(card) = self.w.watch_card.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(|msg| Message::Watch(Msg::Card(msg)));
        match message {
            Some(message) => Task::batch([task, self.watch_card_message(message)]),
            None => task,
        }
    }

    /// The context menu's entry for `pane`: whether it has a running watch ("Stop watch") or
    /// not ("Watch command…"); none for a pane whose program ended or a tunnel console.
    pub(crate) fn watch_menu_entry(&self, pane: PaneId) -> Option<(PaneId, bool)> {
        let found = self.any_pane(pane)?;
        if !found.status.is_running() || found.is_tunnel() {
            return None;
        }
        Some((pane, self.watches.get(&pane).is_some_and(Watch::is_active)))
    }

    /// The palette's watch entries for the focused pane (see `watch_menu_entry`).
    pub(crate) fn palette_watch(&self) -> Option<bool> {
        self.watch_menu_entry(self.focused().id)
            .map(|(_, active)| active)
    }

    /// The context menu's entry: stop a running watch, else open the form.
    pub(crate) fn watch_menu(&mut self, pane: PaneId) -> Task<Message> {
        if self.watches.get(&pane).is_some_and(Watch::is_active) {
            self.stop_watch(pane, Stop::User);
            return Task::none();
        }
        self.open_watch(pane)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Shell;
    use crate::watch_card::Msg as CardMsg;

    /// An app whose panes run `sleep` (the terminal itself echoes what is written).
    fn app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    fn feed(app: &mut App, pane: PaneId, text: &str) {
        let session = &app.any_pane(pane).expect("pane").session;
        crate::blocks::tests::feed_session(session, text);
        let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    }

    fn prompt(app: &mut App, pane: PaneId) {
        feed(app, pane, "\x1b]133;A\x07$ \x1b]133;B\x07");
    }

    fn screen(app: &App, pane: PaneId) -> String {
        app.any_pane(pane).expect("pane").session.visible_text()
    }

    /// Waits until the pane's terminal echoed `text`.
    fn wait_for(app: &App, pane: PaneId, text: &str) {
        wait_count(app, pane, text, 1);
    }

    /// Waits until the pane's terminal shows `text` `count` times.
    fn wait_count(app: &App, pane: PaneId, text: &str, count: usize) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if screen(app, pane).matches(text).count() >= count {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no {text:?} in {:?}", screen(app, pane));
    }

    /// The shell's answer to a run: its output, its end with `exit`, the next prompt.
    fn answer(app: &mut App, pane: PaneId, output: &str, exit: i32) {
        feed(
            app,
            pane,
            &format!(
                "\x1b]133;C\x07{output}\r\n\x1b]133;D;{exit}\x07\x1b]133;A\x07$ \x1b]133;B\x07"
            ),
        );
    }

    fn card(app: &mut App, message: CardMsg) {
        let _ = app.update(Message::Watch(Msg::Card(message)));
    }

    fn setup(app: &App) -> Setup {
        match &app.w.watch_card.as_ref().expect("the card is open").mode {
            Mode::Setup(setup) => setup.clone(),
            Mode::Runs { .. } => panic!("the runs, not the form"),
        }
    }

    /// Opens the form for `pane` with `command` every second.
    fn form(app: &mut App, pane: PaneId, command: &str, stop_on_error: bool) {
        let _ = app.update(Message::Watch(Msg::Open(pane)));
        card(app, CardMsg::Command(command.into()));
        card(app, CardMsg::Interval("1".into()));
        card(app, CardMsg::StopOnError(stop_on_error));
    }

    #[test]
    fn runs_are_compared_and_a_failed_run_stops_the_watch() {
        let mut app = app();
        let pane = app.focused().id;
        prompt(&mut app, pane);
        form(&mut app, pane, "uptime", true);
        assert_eq!(setup(&app).problem(), None);
        card(&mut app, CardMsg::Start);
        assert!(app.w.watch_card.is_none(), "the form closes");
        let start = Instant::now();
        let watch = &app.watches[&pane];
        assert_eq!(watch.runs, 1, "the first run goes out at once");
        assert!(matches!(watch.phase, Phase::Running { .. }));
        wait_for(&app, pane, "$ uptime");
        answer(&mut app, pane, "load 0.5", 0);
        app.watch_tick(start);
        assert_eq!(app.watches[&pane].history.len(), 1);
        assert_eq!(
            app.watches[&pane]
                .history
                .last()
                .map(|run| run.output.as_str()),
            Some("load 0.5")
        );
        // Not due yet; then the second run, with another output.
        app.watch_tick(start);
        assert_eq!(app.watches[&pane].runs, 1);
        app.watch_tick(start + Duration::from_secs(2));
        assert_eq!(app.watches[&pane].runs, 2);
        wait_count(&app, pane, "$ uptime", 2);
        answer(&mut app, pane, "load 0.7", 0);
        app.watch_tick(start + Duration::from_secs(2));
        let last = app.watches[&pane].history.last().cloned().expect("run 2");
        assert!(last.changed());
        assert_eq!(
            last.diff.map(|diff| diff.marks),
            Some(vec![watch::LineMark::Changed(7..8)])
        );
        // The third run fails: the watch stops and sends nothing more.
        app.watch_tick(start + Duration::from_secs(4));
        assert_eq!(app.watches[&pane].runs, 3);
        wait_count(&app, pane, "$ uptime", 3);
        answer(&mut app, pane, "no route", 2);
        app.watch_tick(start + Duration::from_secs(4));
        let watch = &app.watches[&pane];
        assert_eq!(watch.stopped, Some(Stop::Failed(2)));
        assert!(watch.history.last().is_some_and(watch::Run::failed));
        app.watch_tick(start + Duration::from_secs(60));
        assert_eq!(app.watches[&pane].runs, 3);
        assert!(status_text(&app.watches[&pane], start).contains("exit code 2"));
        // The bar's "Close" forgets it.
        let _ = app.update(Message::Watch(Msg::Dismiss(pane)));
        assert!(app.watches.is_empty());
    }

    #[test]
    fn a_failed_run_goes_on_without_the_switch_and_a_busy_shell_is_waited_for() {
        let mut app = app();
        let pane = app.focused().id;
        prompt(&mut app, pane);
        form(&mut app, pane, "false", false);
        card(&mut app, CardMsg::Start);
        let start = Instant::now();
        wait_for(&app, pane, "$ false");
        answer(&mut app, pane, "", 1);
        app.watch_tick(start);
        assert!(app.watches[&pane].is_active());
        assert_eq!(app.watches[&pane].history.len(), 1);
        // The user typed something at the prompt: the run waits.
        let _ = app.focused_mut().line.feed(b"ls");
        app.watch_tick(start + Duration::from_secs(2));
        assert_eq!(app.watches[&pane].runs, 1);
        assert!(app.watches[&pane].waiting);
        app.focused_mut().line.reset();
        app.watch_tick(start + Duration::from_secs(3));
        assert_eq!(app.watches[&pane].runs, 2);
        wait_count(&app, pane, "$ false", 2);
        // Stop: nothing more goes out.
        let _ = app.update(Message::Watch(Msg::Stop(pane)));
        answer(&mut app, pane, "", 0);
        app.watch_tick(start + Duration::from_secs(30));
        assert_eq!(app.watches[&pane].runs, 2);
        assert_eq!(app.watches[&pane].stopped, Some(Stop::User));
        // A stopped watch alone needs no ticks.
        assert!(!app.watch_ticking());
    }

    #[test]
    fn the_first_run_on_a_live_host_needs_the_confirmation() {
        let mut app = app();
        let pane = app.focused().id;
        prompt(&mut app, pane);
        {
            let found = app.pane_mut(pane).expect("pane");
            found.live = true;
            found.host = Some("db-live-1".into());
        }
        app.settings.broadcast.confirm_commands = vec!["rm -rf".into()];
        form(&mut app, pane, "rm -rf /tmp/x", false);
        let live = setup(&app).live.expect("the form knows the live host");
        assert_eq!(live.host, "db-live-1");
        assert!(live.rule.is_some(), "the guard's rule is named");
        // Start without the confirmation: nothing starts, nothing is sent.
        card(&mut app, CardMsg::Start);
        assert!(app.watches.is_empty());
        assert!(app.w.watch_card.is_some());
        card(&mut app, CardMsg::ConfirmLive(true));
        card(&mut app, CardMsg::Start);
        assert_eq!(
            app.watches[&pane].live_confirmed.as_deref(),
            Some("db-live-1")
        );
        assert_eq!(app.watches[&pane].runs, 1);
    }

    #[test]
    fn a_pane_that_turns_live_stops_a_watch_not_confirmed_for_it() {
        let mut app = app();
        let pane = app.focused().id;
        prompt(&mut app, pane);
        form(&mut app, pane, "date", false);
        // Live between opening the form and starting: the form asks first.
        app.pane_mut(pane).expect("pane").live = true;
        card(&mut app, CardMsg::Start);
        assert!(app.watches.is_empty());
        assert!(setup(&app).live.is_some());
        card(&mut app, CardMsg::Close);
        // Started while not live, live later: stopped before the next run.
        app.pane_mut(pane).expect("pane").live = false;
        form(&mut app, pane, "date", false);
        card(&mut app, CardMsg::Start);
        let start = Instant::now();
        wait_for(&app, pane, "$ date");
        answer(&mut app, pane, "Mon", 0);
        app.watch_tick(start);
        app.pane_mut(pane).expect("pane").live = true;
        app.watch_tick(start + Duration::from_secs(2));
        assert_eq!(app.watches[&pane].stopped, Some(Stop::Live));
        assert_eq!(app.watches[&pane].runs, 1);
    }

    #[test]
    fn a_watch_confirmed_for_one_live_host_stops_on_another() {
        let mut app = app();
        let pane = app.focused().id;
        prompt(&mut app, pane);
        {
            let found = app.pane_mut(pane).expect("pane");
            found.live = true;
            found.host = Some("db-live-1".into());
        }
        form(&mut app, pane, "date", false);
        card(&mut app, CardMsg::ConfirmLive(true));
        card(&mut app, CardMsg::Start);
        let start = Instant::now();
        wait_for(&app, pane, "$ date");
        answer(&mut app, pane, "Mon", 0);
        app.watch_tick(start);
        assert_eq!(app.watches[&pane].history.len(), 1);
        // Still the confirmed host: the next run goes out.
        app.watch_tick(start + Duration::from_secs(1));
        assert_eq!(app.watches[&pane].runs, 2);
        wait_count(&app, pane, "$ date", 2);
        answer(&mut app, pane, "Tue", 0);
        app.watch_tick(start + Duration::from_secs(1));
        // Another live host: stopped before the next run.
        app.pane_mut(pane).expect("pane").host = Some("db-live-2".into());
        app.watch_tick(start + Duration::from_secs(2));
        assert_eq!(app.watches[&pane].stopped, Some(Stop::Live));
        assert_eq!(app.watches[&pane].runs, 2);
    }

    #[test]
    fn without_marks_the_form_says_it_needs_the_shell_integration() {
        let mut app = app();
        let pane = app.focused().id;
        form(&mut app, pane, "date", false);
        let setup = setup(&app);
        assert!(!setup.marks);
        assert!(setup
            .problem()
            .is_some_and(|text| text.contains("shell integration")));
        card(&mut app, CardMsg::Start);
        assert!(app.watches.is_empty());
    }

    #[test]
    fn runs_go_only_into_their_own_pane_and_a_closed_pane_ends_the_watch() {
        let mut app = app();
        let pane = app.focused().id;
        prompt(&mut app, pane);
        app.split_focused(crate::pages::Axis::Vertical);
        let other = app.focused().id;
        assert_ne!(other, pane);
        prompt(&mut app, other);
        app.start_ring(&[pane, other], true);
        form(&mut app, pane, "hostname", false);
        card(&mut app, CardMsg::Start);
        wait_for(&app, pane, "$ hostname");
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !screen(&app, other).contains("hostname"),
            "never to the others"
        );
        // The form for a pane with a running watch shows its runs instead.
        let _ = app.update(Message::Watch(Msg::Open(pane)));
        assert!(matches!(
            app.w.watch_card.as_ref().map(|card| &card.mode),
            Some(Mode::Runs { shown: None })
        ));
        assert!(app.watch_ticking());
        // Closing the pane ends the watch and its card (a stopped one too).
        let _ = app.update(Message::Watch(Msg::Stop(pane)));
        let handle = app.w.locate(pane).expect("pane").1;
        let _ = app.close_pane(handle);
        assert!(app.watch_ticking(), "the tick takes the watch away");
        app.watch_tick(Instant::now());
        assert!(app.watches.is_empty());
        assert!(app.w.watch_card.is_none());
        assert!(!app.watch_ticking());
    }

    #[test]
    fn the_menu_and_the_palette_offer_start_and_stop() {
        let mut app = app();
        let pane = app.focused().id;
        assert_eq!(app.watch_menu_entry(pane), Some((pane, false)));
        assert_eq!(app.palette_watch(), Some(false));
        let ids = |app: &App| -> Vec<String> {
            crate::palette_entries::build(&app.palette_snapshot())
                .into_iter()
                .map(|entry| entry.id)
                .filter(|id| id.starts_with("cmd:watch."))
                .collect()
        };
        assert_eq!(ids(&app), ["cmd:watch.open"]);
        prompt(&mut app, pane);
        let _ = app.watch_menu(pane);
        assert!(app.w.watch_card.is_some(), "the menu opens the form");
        card(&mut app, CardMsg::Command("date".into()));
        card(&mut app, CardMsg::Start);
        assert_eq!(app.watch_menu_entry(pane), Some((pane, true)));
        assert_eq!(ids(&app), ["cmd:watch.open", "cmd:watch.stop"]);
        let _ = app.watch_menu(pane);
        assert_eq!(app.watches[&pane].stopped, Some(Stop::User));
        assert_eq!(ids(&app), ["cmd:watch.open"]);
        // Opened again, the form takes over the stopped watch's command.
        let _ = app.watch_menu(pane);
        assert_eq!(setup(&app).command, "date");
    }
}
