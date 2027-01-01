// SPDX-License-Identifier: GPL-3.0-or-later
//! Connection checks in the app (the rules are in `checks.rs`): which host panes are checked,
//! the runs on background threads, the badge in the pane header and the card with the items.
//!
//! A timer looks at every pane every [`TICK`] while some host or list is opted in. A pane is
//! checked when its launch host (never a host its prompt shows) or its tab's group is opted in,
//! it connects over ssh and runs. Without Patina's shared connection (sharing off, the host
//! excepted, the user's own ssh configuration owns multiplexing) the badge says "needs a shared
//! connection" and nothing runs. Otherwise a run starts after [`checks::Settings::interval`] or
//! on "Run now", never two at once per pane, and the pane's closing ends it
//! ([`PaneChecks`]' drop cancels it).
//!
//! For a device no profile supports the card shows an ⓘ with the reason and offers the
//! suggested enhancement issue: first only shown for review in the card, opened in the browser
//! (the link opener every link uses) only by the user's click on "Open issue in browser".

use crate::present_view::text;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::{button, column, container, row};
use iced::{Element, Length, Subscription, Task};

use crate::i18n::{count_text, fill, tr};
use crate::icons::{self, Glyph};
use crate::modules::checks::engine::{self as checks, Cancel, Job, Level, Outcome, Shown};
use crate::modules::checks::profiles::Profiles;
use crate::overlay::{self, CardKind};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::windows::all_tabs_mut;
use crate::{App, Message};

/// How often the panes are looked at.
const TICK: Duration = Duration::from_secs(15);
/// Most runs at the same time (a group of many hosts takes turns; a run that ends lets the
/// next one start).
const MAX_PARALLEL_RUNS: usize = 4;
/// How long the saved host lists are used again before they are read anew.
const LISTS_REUSE: Duration = Duration::from_secs(60);
/// Width of the card (before scaling).
const CARD_WIDTH: f32 = 420.0;
/// The profiles of Linux servers (`linux` and every `linux-…`), whose checks the settings
/// switch on and off: a switch is a check key, so it applies to all of them.
pub fn is_sod_profile(id: &str) -> bool {
    id == "linux" || id.starts_with("linux-")
}
/// The folder of the user's own profiles, beside the config file.
pub const PROFILE_DIR: &str = "check-profiles";

/// What a pane's checks show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum View {
    /// Not checked: no badge.
    #[default]
    None,
    /// Opted in, but without Patina's shared connection nothing runs.
    NeedsShared,
    /// The first run is under way.
    Waiting,
    /// The last run's result, and the local time it ended.
    Done(Box<Shown>, String),
}

/// A pane's connection checks.
#[derive(Debug, Default)]
pub(crate) struct PaneChecks {
    pub(crate) view: View,
    /// The run under way: its number (an answer of another run is ignored) and its cancel.
    running: Option<(u64, Cancel)>,
    /// When the last run started.
    last: Option<Instant>,
    /// "Run now" was asked for (runs at the next look, or after the running one).
    soon: bool,
    /// The system state was looked at for this connection (or is not due), see `state_app.rs`.
    pub(crate) state_tried: bool,
    /// The card is open.
    pub(crate) card: bool,
    /// The suggested issue is shown for review.
    pub(crate) issue: bool,
}

impl Drop for PaneChecks {
    /// The pane closed: its run ends at once.
    fn drop(&mut self) {
        self.stop();
    }
}

impl PaneChecks {
    /// Whether the header shows a badge.
    pub(crate) fn shows(&self) -> bool {
        self.view != View::None
    }

    /// Ends a run under way.
    fn stop(&mut self) {
        if let Some((_, cancel)) = self.running.take() {
            cancel.cancel();
        }
    }

    /// Back to "not checked".
    fn reset(&mut self) {
        self.stop();
        *self = PaneChecks::default();
    }

    /// Whether a run is due at `now`.
    fn due(&self, now: Instant, interval: Duration) -> bool {
        self.running.is_none()
            && (self.soon
                || self
                    .last
                    .is_none_or(|last| now.saturating_duration_since(last) >= interval))
    }
}

/// The app's state of the checks.
#[derive(Default)]
pub(crate) struct State {
    /// The profiles, loaded off the UI thread before the first run (a folder of own profiles
    /// can take seconds) and then kept.
    pub(crate) profiles: Option<Arc<Profiles>>,
    /// The profiles are being loaded.
    loading: bool,
    /// The number of the last run started.
    last_run: u64,
    /// The saved host lists and when they were read (read again after [`LISTS_REUSE`]).
    lists: Option<(Instant, Vec<crate::hosts::lists::HostList>)>,
    /// Tests: the fake ssh run instead of the real one.
    #[cfg(test)]
    pub(crate) fake_ssh: Option<std::path::PathBuf>,
    /// The system state's results and runs (see `state_app.rs`).
    pub(crate) state: super::state_app::Runs,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Tick,
    /// Run `run` of `pane` ended.
    Done {
        pane: PaneId,
        run: u64,
        outcome: Outcome,
    },
    /// The badge: opens or closes the card.
    Toggle(PaneId),
    Close(PaneId),
    RunNow(PaneId),
    /// Shows or hides the suggested issue for review.
    Issue(PaneId, bool),
    /// "Open issue in browser": the user reviewed it.
    OpenIssue(PaneId),
    /// The profiles were loaded (with the warnings about the user's files).
    Loaded(Arc<Profiles>, Vec<String>),
    /// The system state on the host card (`state_app.rs`).
    State(super::state_app::Msg),
}

fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::Checks(Msg::Tick))
}

impl App {
    /// The timer: only while a host or a list is opted in.
    pub(crate) fn checks_subscription(&self) -> Subscription<Message> {
        if !self.modules.is_enabled(super::ID) {
            return Subscription::none();
        }
        if self.checks_subscription_on() || self.checks_shown() || self.state_wanted() {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// Whether a host or a list is opted in.
    pub(crate) fn checks_subscription_on(&self) -> bool {
        !self.settings.checks.is_off()
    }

    pub(crate) fn checks_message(&mut self, msg: Msg) -> Task<Message> {
        // Switched off: a late answer, a tick or a click on an old badge does nothing.
        if !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        match msg {
            Msg::Tick => {
                let now = Instant::now();
                Task::batch([self.state_tick(now), self.checks_tick(now)])
            }
            Msg::State(msg) => self.state_message(msg),
            Msg::Done { pane, run, outcome } => {
                self.checks_done(pane, run, outcome);
                // A place became free: a run that waited for it starts now.
                self.checks_tick(Instant::now())
            }
            Msg::Toggle(id) => {
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.checks.card = !pane.checks.card;
                    pane.checks.issue = false;
                }
                Task::none()
            }
            Msg::Close(id) => {
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.checks.card = false;
                    pane.checks.issue = false;
                }
                Task::none()
            }
            Msg::RunNow(id) => {
                // A run going on already is the answer to "run now".
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.checks.soon = pane.checks.running.is_none();
                }
                self.checks_tick(Instant::now())
            }
            Msg::Issue(id, open) => {
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.checks.issue = open && pane.checks.card;
                }
                Task::none()
            }
            Msg::Loaded(profiles, warnings) => {
                self.checks_loaded(profiles, &warnings);
                self.checks_tick(Instant::now())
            }
            Msg::OpenIssue(id) => {
                let url = self.any_pane(id).and_then(|pane| {
                    let View::Done(shown, _) = &pane.checks.view else {
                        return None;
                    };
                    let unsupported = shown.unsupported.as_ref()?;
                    pane.checks.issue.then(|| {
                        checks::issue_url(&unsupported.issue_title, &unsupported.issue_body)
                    })
                });
                if let Some(url) = url {
                    if crate::links::validate_link(&url).is_ok() {
                        self.open_link(&url);
                    }
                }
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.checks.issue = false;
                }
                Task::none()
            }
        }
    }

    /// Looks at every pane: starts the runs that are due, and sets the badge of panes that are
    /// no longer (or not yet) checked.
    fn checks_tick(&mut self, now: Instant) -> Task<Message> {
        if self.checks.profiles.is_none() {
            return self.checks_start_loading();
        }
        let jobs = self.checks_due(now);
        Task::batch(jobs.into_iter().map(|(pane, run, job)| {
            Task::perform(
                crate::updater::blocking(move || job.run()),
                move |outcome| {
                    // A run that broke off shows as unknown, never the last result.
                    let outcome = outcome.unwrap_or_else(|_| {
                        Outcome::Done(Box::new(Shown {
                            failed: 1,
                            ..Shown::default()
                        }))
                    });
                    Message::Checks(Msg::Done { pane, run, outcome })
                },
            )
        }))
    }

    /// The runs due at `now` (marked as running), and every pane's badge brought up to date.
    pub(crate) fn checks_due(&mut self, now: Instant) -> Vec<(PaneId, u64, Job)> {
        if !self.modules.is_enabled(super::ID) {
            return Vec::new();
        }
        let settings = self.settings.checks.clone();
        if settings.is_off() && !self.checks_shown() {
            return Vec::new();
        }
        let lists = self.checks_lists(&settings, now);
        let rules = self.settings.broadcast.confirm_commands.clone();
        // The socket folder, looked up once and only for a pane that needs it.
        let mut dir: Option<Option<std::path::PathBuf>> = None;
        let metrics = self.metrics;
        let interval = settings.interval();
        let mut jobs = Vec::new();
        let mut free = MAX_PARALLEL_RUNS.saturating_sub(self.checks_running());
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            let group = tab.group.as_ref().map(|group| group.name.clone());
            for (maximised, pane) in tab.panes_mut_flagged() {
                // Only the host Patina connected the pane to counts, never one its prompt shows.
                let launch = pane
                    .launch
                    .clone()
                    .filter(|launch| launch.connect.is_ssh())
                    .filter(|_| pane.status.is_running() && !settings.is_off())
                    .filter(|launch| {
                        let labels = self
                            .inventory
                            .labels_of(&launch.host)
                            .map(|l| {
                                crate::modules::broadcast::filter::labels_of(&l.tags, &l.groups)
                            })
                            .unwrap_or_default();
                        checks::opted_in_with(
                            &settings,
                            &launch.host,
                            group.as_deref(),
                            &lists,
                            &labels,
                        )
                    });
                let Some(launch) = launch else {
                    if pane.checks.shows() || pane.checks.running.is_some() {
                        pane.change_strip(maximised, metrics, |pane| pane.checks.reset());
                    }
                    continue;
                };
                let usable = if pane.shared {
                    dir.get_or_insert_with(|| self.mux.dir().ok()).as_ref()
                } else {
                    None
                };
                let Some(dir) = usable else {
                    if pane.checks.view != View::NeedsShared {
                        pane.change_strip(maximised, metrics, |pane| {
                            pane.checks.stop();
                            pane.checks.view = View::NeedsShared;
                        });
                    }
                    continue;
                };
                // After a network warning the shared connection may be dead: no run until the
                // pane reconnects (it would only wait for its time limits).
                if pane.net_warning.is_some() || !pane.checks.due(now, interval) || free == 0 {
                    continue;
                }
                let Some(job) = make_job(&self.checks, &settings, launch, dir, &rules) else {
                    continue;
                };
                pane.change_strip(maximised, metrics, |pane| {
                    if matches!(pane.checks.view, View::None | View::NeedsShared) {
                        pane.checks.view = View::Waiting;
                    }
                });
                self.checks.last_run += 1;
                let run = self.checks.last_run;
                pane.checks.soon = false;
                pane.checks.last = Some(now);
                pane.checks.running = Some((run, job.cancel.clone()));
                free -= 1;
                jobs.push((pane.id, run, job));
            }
        }
        jobs
    }

    /// The module was switched off: every run under way ends, the badges and cards go and the
    /// host lists read for it are dropped. The settings and the user's own profiles stay.
    pub(crate) fn checks_stop_all(&mut self) {
        let metrics = self.metrics;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (maximised, pane) in tab.panes_mut_flagged() {
                if pane.checks.shows() || pane.checks.running.is_some() || pane.checks.card {
                    pane.change_strip(maximised, metrics, |pane| pane.checks.reset());
                }
            }
        }
        self.checks.lists = None;
        self.checks.state.clear();
    }

    /// The checks of the Linux profiles, for the switches in the settings: those of the loaded
    /// profiles, or of the built-in ones before the first load.
    pub(crate) fn checks_available(&self) -> Vec<(String, String)> {
        match &self.checks.profiles {
            Some(profiles) => sod_checks(profiles),
            None => sod_checks(built_in()),
        }
    }

    /// The saved host lists when `settings` names any (read again after [`LISTS_REUSE`]).
    fn checks_lists(
        &mut self,
        settings: &checks::Settings,
        now: Instant,
    ) -> Vec<crate::hosts::lists::HostList> {
        if !checks::needs_lists(settings) {
            self.checks.lists = None;
            return Vec::new();
        }
        if let Some((at, lists)) = &self.checks.lists {
            if now.saturating_duration_since(*at) < LISTS_REUSE {
                return lists.clone();
            }
        }
        let lists = self.inventory.host_lists().to_vec();
        self.checks.lists = Some((now, lists.clone()));
        lists
    }

    /// How many runs are under way.
    fn checks_running(&self) -> usize {
        self.windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .filter(|pane| pane.checks.running.is_some())
            .count()
    }

    /// Whether any pane shows a badge (a switched-off setting takes them away at the next look).
    fn checks_shown(&self) -> bool {
        self.windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .any(|pane| pane.checks.shows() || pane.checks.running.is_some())
    }

    /// Starts loading the profiles off the UI thread, once, while a host or list is opted in.
    fn checks_start_loading(&mut self) -> Task<Message> {
        if self.checks.loading || self.settings.checks.is_off() {
            return Task::none();
        }
        self.checks.loading = true;
        let user_dir = crate::hosts::files::config_file(PROFILE_DIR);
        Task::perform(
            crate::updater::blocking(move || Profiles::load(user_dir.as_deref())),
            |loaded| {
                let (profiles, warnings) = loaded.unwrap_or_else(|_| {
                    let (profiles, mut warnings) = Profiles::load(None);
                    warnings.insert(
                        0,
                        tr("Own check profiles could not be read; only the built-in ones are used.")
                            .to_owned(),
                    );
                    (profiles, warnings)
                });
                Message::Checks(Msg::Loaded(Arc::new(profiles), warnings))
            },
        )
    }

    /// Keeps the loaded profiles; the warnings become notices.
    fn checks_loaded(&mut self, profiles: Arc<Profiles>, warnings: &[String]) {
        self.checks.loading = false;
        for warning in warnings.iter().take(5) {
            self.add_notice(fill(
                tr("Connection check profiles: {warning}"),
                &[("warning", &crate::cleantext::one_line_max(warning, 200))],
            ));
        }
        self.checks.profiles = Some(profiles);
    }

    /// The answer of a run: shown if the pane still waits for it.
    fn checks_done(&mut self, id: PaneId, run: u64, outcome: Outcome) {
        let metrics = self.metrics;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (maximised, pane) in tab.panes_mut_flagged() {
                if pane.id != id {
                    continue;
                }
                if !matches!(pane.checks.running, Some((current, _)) if current == run) {
                    return;
                }
                pane.checks.running = None;
                let view = match outcome {
                    Outcome::Cancelled => return,
                    Outcome::NoShared => View::NeedsShared,
                    Outcome::Done(shown) => View::Done(shown, now_hm()),
                };
                // A review of the suggested issue was for the text shown until now.
                pane.checks.issue = false;
                pane.change_strip(maximised, metrics, |pane| pane.checks.view = view);
                return;
            }
        }
    }

    /// The badge of pane `id` for its header, if it is checked.
    pub(crate) fn checks_badge(
        &self,
        id: PaneId,
        checks: &PaneChecks,
    ) -> Option<Element<'_, Message>> {
        let (label, kind) = badge(&checks.view)?;
        Some(crate::tip::tip(
            overlay::pill_button(label, kind, Message::Checks(Msg::Toggle(id))),
            tr("Connection checks: click for details").to_owned(),
            crate::tip::Position::Bottom,
        ))
    }
}

/// The built-in profiles alone (for the settings before the first load; quick to load).
fn built_in() -> &'static Profiles {
    static BUILT_IN: std::sync::OnceLock<Profiles> = std::sync::OnceLock::new();
    BUILT_IN.get_or_init(|| Profiles::load(None).0)
}

/// The checks of every Linux profile, each key once (the first label), for the switches.
pub(crate) fn sod_checks(profiles: &Profiles) -> Vec<(String, String)> {
    let mut checks: Vec<(String, String)> = Vec::new();
    for id in profiles.ids().iter().filter(|id| is_sod_profile(id)) {
        for (key, label) in profiles.checks(id) {
            if checks::key_ok(&key) && !checks.iter().any(|(k, _)| *k == key) {
                let label = crate::cleantext::one_line_max(&label, checks::MAX_LABEL_CHARS);
                checks.push((key, label));
            }
        }
    }
    checks
}

/// A run for `launch` from the state and settings (the profiles must be loaded).
fn make_job(
    state: &State,
    settings: &checks::Settings,
    launch: crate::connection::Launch,
    dir: &std::path::Path,
    rules: &[String],
) -> Option<Job> {
    let profiles = state.profiles.clone()?;
    let target = checks::target(&launch).ok()?;
    // Tests: the fake ssh instead of the real one.
    #[cfg(test)]
    let target = checks::Target {
        program: state.fake_ssh.as_ref()?.display().to_string(),
        ..target
    };
    Some(Job {
        private: checks::private_words(&launch),
        target,
        dir: dir.to_path_buf(),
        profiles,
        off: settings.off.clone(),
        rules: rules.to_vec(),
        cancel: Cancel::default(),
    })
}

/// The local time now, "14:05".
pub(super) fn now_hm() -> String {
    let now = crate::clock::now_secs();
    crate::clock::fmt_hm(now, crate::clock::local_offset(now))
}

/// The badge's text and colour; `None`: no badge.
pub(crate) fn badge(view: &View) -> Option<(String, PillKind)> {
    Some(match view {
        View::None => return None,
        View::NeedsShared => (
            tr("Checks: needs a shared connection").to_owned(),
            PillKind::Neutral,
        ),
        View::Waiting => (tr("Checks …").to_owned(), PillKind::Neutral),
        View::Done(shown, _) => {
            if shown.unsupported.is_some() {
                return Some((tr("Checks: not supported").to_owned(), PillKind::Neutral));
            }
            match shown.worst() {
                Level::Ok => (tr("Checks OK").to_owned(), PillKind::Verdigris),
                Level::Bad => (
                    fill(
                        &count_text(
                            shown.count(Level::Bad),
                            "Checks: 1 bad",
                            "Checks: {count} bad",
                        ),
                        &[("count", &shown.count(Level::Bad).to_string())],
                    ),
                    PillKind::Live,
                ),
                Level::Warn => (
                    fill(
                        &count_text(
                            shown.count(Level::Warn),
                            "Checks: 1 warning",
                            "Checks: {count} warnings",
                        ),
                        &[("count", &shown.count(Level::Warn).to_string())],
                    ),
                    PillKind::Copper,
                ),
                Level::Unknown => (tr("Checks: unknown").to_owned(), PillKind::Neutral),
            }
        }
    })
}

/// The tag of an item's state.
fn level_tag<'a>(level: Level) -> Element<'a, Message> {
    let (label, kind) = match level {
        Level::Ok => (tr("OK"), PillKind::Verdigris),
        Level::Warn => (tr("Warning"), PillKind::Copper),
        Level::Bad => (tr("Bad"), PillKind::Live),
        Level::Unknown => (tr("Unknown"), PillKind::Neutral),
    };
    overlay::tag(label, kind)
}

/// The card over the top of a pane while it is open.
pub(crate) fn card(id: PaneId, checks: &PaneChecks) -> Option<Element<'_, Message>> {
    if !checks.card || !checks.shows() {
        return None;
    }
    let t = theme::tokens();
    let close = button(icons::icon(Glyph::Close, t.text_icon, dim::scaled(14.0)))
        .padding(dim::space_xs())
        .on_press(Message::Checks(Msg::Close(id)))
        .style(theme::button_style(ButtonKind::Ghost));
    let head = row![
        container(overlay::section_label(tr("Connection checks"))).width(Length::Fill),
        close
    ]
    .align_y(iced::Alignment::Center);
    let mut body: Vec<Element<'_, Message>> = vec![head.into()];
    let running = checks.running.is_some();
    match &checks.view {
        View::None => {}
        View::NeedsShared => body.push(
            text(tr("Connection checks run only over Patina's shared ssh connection of this host, never with a login of their own. Switch on \"Share one connection per host\" (Settings → Hosts & Broadcast) and connect again; with your own ControlMaster settings in ~/.ssh/config Patina leaves the connection alone and does not check."))
                .size(dim::font_ui())
                .into(),
        ),
        View::Waiting => body.push(overlay::hint(tr("The first check runs …"))),
        View::Done(shown, at) => body.extend(done_view(id, shown, at, checks.issue)),
    }
    let run_now = (!matches!(checks.view, View::NeedsShared)).then(|| {
        overlay::compact_action(
            if running {
                tr("Checking …")
            } else {
                tr("Run now")
            },
            ButtonKind::Secondary,
            (!running).then_some(Message::Checks(Msg::RunNow(id))),
        )
    });
    let mut foot = row![container(overlay::hint(tr(
        "Read-only commands over the shared connection."
    )))
    .width(Length::Fill)];
    if let Some(run_now) = run_now {
        foot = foot.push(run_now);
    }
    body.push(
        foot.spacing(dim::space_s())
            .align_y(iced::Alignment::Center)
            .into(),
    );
    Some(
        container(
            overlay::card(
                column(body).spacing(dim::space_s()),
                CardKind::Floating,
                1.0,
            )
            .padding(dim::space_m())
            .max_width(dim::scaled(CARD_WIDTH)),
        )
        .width(Length::Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .padding(dim::space_s())
        .into(),
    )
}

/// The result of a run: the device, the items, notes, and an unsupported device's ⓘ.
fn done_view<'a>(id: PaneId, shown: &'a Shown, at: &str, issue: bool) -> Vec<Element<'a, Message>> {
    let mut parts: Vec<Element<'a, Message>> = Vec::new();
    let mut device = shown.vendor.clone();
    if let Some(version) = &shown.version {
        device = format!("{device} {version}");
    }
    let caption = if device.trim().is_empty() {
        fill(tr("Checked at {time}"), &[("time", at)])
    } else {
        fill(
            tr("{device} · checked at {time}"),
            &[("device", device.trim()), ("time", at)],
        )
    };
    parts.push(overlay::hint(caption));
    for item in &shown.items {
        let mut line = row![
            level_tag(item.status),
            text(item.label.as_str())
                .size(dim::font_ui())
                .font(crate::fonts::UI_SEMIBOLD)
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center);
        if !item.detail.is_empty() {
            line = line.push(
                text(item.detail.as_str())
                    .size(dim::font_small())
                    .color(theme::tokens().text_secondary),
            );
        }
        parts.push(line.into());
    }
    if shown.undetected {
        parts.push(overlay::hint(tr(
            "The device was not recognised: a probe command was not run or gave no answer, so no check ran.",
        )));
    }
    for note in &shown.refused {
        parts.push(overlay::hint(note.as_str()));
    }
    if shown.failed > 0 {
        parts.push(overlay::hint(fill(
            &count_text(
                shown.failed,
                "1 command gave no answer in time or too much output.",
                "{count} commands gave no answer in time or too much output.",
            ),
            &[("count", &shown.failed.to_string())],
        )));
    }
    if let Some(unsupported) = &shown.unsupported {
        parts.push(
            row![
                text("ⓘ").size(dim::font_ui()),
                text(fill(
                    tr("Not supported yet: {reason}"),
                    &[("reason", &unsupported.reason)]
                ))
                .size(dim::font_ui())
            ]
            .spacing(dim::space_s())
            .into(),
        );
        if issue {
            parts.push(overlay::hint(tr(
                "Review the suggested issue. It holds no host name, address or user; Patina sends nothing itself, the browser opens GitHub with this text only after your click.",
            )));
            parts.push(
                text(unsupported.issue_title.as_str())
                    .size(dim::font_ui())
                    .font(crate::fonts::UI_SEMIBOLD)
                    .into(),
            );
            parts.push(
                container(
                    text(unsupported.issue_body.as_str())
                        .size(dim::font_small())
                        .font(crate::fonts::TERMINAL_FONT),
                )
                .padding(dim::space_xs())
                .width(Length::Fill)
                .into(),
            );
            parts.push(
                row![
                    overlay::compact_action(
                        tr("Open issue in browser"),
                        ButtonKind::Primary,
                        Some(Message::Checks(Msg::OpenIssue(id))),
                    ),
                    overlay::compact_action(
                        tr("Cancel"),
                        ButtonKind::Secondary,
                        Some(Message::Checks(Msg::Issue(id, false))),
                    ),
                ]
                .spacing(dim::space_s())
                .into(),
            );
        } else {
            parts.push(overlay::compact_action(
                tr("Suggest support …"),
                ButtonKind::Secondary,
                Some(Message::Checks(Msg::Issue(id, true))),
            ));
        }
    }
    parts
}

#[cfg(test)]
pub(super) mod tests;
