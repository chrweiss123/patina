// SPDX-License-Identifier: GPL-3.0-or-later
//! System state in the app (the command, the parser and the rules are `state.rs`): when it
//! runs, what is kept, and the line on the host card of the cockpit.
//!
//! By itself it runs only when the setting names the host (`[checks] state_mode`), a pane of
//! the host connected with Patina's shared ssh connection, and the policy allows `ssh.state`:
//! once per connection of the pane, as a second session of the shared connection, so nothing
//! shows in the pane. Without a shared connection nothing runs by itself; the host card offers
//! "Check state", which runs it on the click (over the shared connection if one is open, else
//! over one of its own that never asks anything).
//!
//! A run is short ([`state::TIMEOUT`]), never repeated, never two at once for one host, and
//! its result is kept per host identity (name, user and way, see [`state::identity`]) for
//! [`state::CACHE_TTL`]; a fresh result is not asked for again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::widget::{button, column, container, row};
use iced::{Element, Length, Task};

use crate::connection::Launch;
use crate::fonts;
use crate::hosts::Host;
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::modules::checks::app::now_hm;
use crate::modules::checks::engine::{self as checks, Cancel};
use crate::modules::checks::state::{self, Failure, Mode, Outcome};
use crate::overlay;
use crate::present_view::text;
use crate::theme::{self, dim, ButtonKind};
use crate::windows::all_tabs_mut;
use crate::{App, Message};

/// Most results kept (the oldest go first).
const MAX_CACHED: usize = 256;
/// Most runs at the same time (by themselves; a click always runs).
const MAX_PARALLEL: usize = 4;
/// The right that switches the feature off for everybody (`deny = ["ssh.state"]`).
const RIGHT: &str = "ssh.state";

#[derive(Clone, Debug)]
pub enum Msg {
    /// A run ended: the host's identity, the run's number and what it found.
    Done {
        key: String,
        run: u64,
        outcome: Outcome,
    },
    /// "Check state" or "Check again" on the host card.
    Run(Launch),
    /// Opens or closes the details of the host with this identity.
    Toggle(String),
}

/// What is kept of a result.
#[derive(Debug)]
struct Cached {
    at: Instant,
    /// The local time it ended, "14:05".
    time: String,
    outcome: Outcome,
}

/// The app's state of the system state: results, runs under way, the open details.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    cache: HashMap<String, Cached>,
    running: HashMap<String, (u64, Cancel)>,
    last_run: u64,
    expanded: Option<String>,
    /// Tests: how long a run may take instead of [`state::TIMEOUT`].
    #[cfg(test)]
    pub(crate) timeout: Option<Duration>,
}

impl Runs {
    /// Whether the host has a result younger than [`state::CACHE_TTL`].
    pub(crate) fn fresh(&self, key: &str, now: Instant) -> bool {
        self.cache
            .get(key)
            .is_some_and(|c| now.saturating_duration_since(c.at) < state::CACHE_TTL)
    }

    pub(crate) fn is_running(&self, key: &str) -> bool {
        self.running.contains_key(key)
    }

    /// Marks a run of the host as started (its number and cancel); `None` when one is under way
    /// already, or (`limit`) when [`MAX_PARALLEL`] are.
    pub(crate) fn begin(&mut self, key: &str, limit: bool) -> Option<(u64, Cancel)> {
        if self.running.contains_key(key) || (limit && self.running.len() >= MAX_PARALLEL) {
            return None;
        }
        self.last_run += 1;
        let cancel = Cancel::default();
        self.running
            .insert(key.to_owned(), (self.last_run, cancel.clone()));
        Some((self.last_run, cancel))
    }

    /// Keeps the result of run `run` (an answer of another run, or of one that was ended, is
    /// ignored; an ended run keeps nothing).
    pub(crate) fn finish(
        &mut self,
        key: &str,
        run: u64,
        outcome: Outcome,
        now: Instant,
        time: String,
    ) {
        if !matches!(self.running.get(key), Some((current, _)) if *current == run) {
            return;
        }
        self.running.remove(key);
        if outcome == Outcome::Cancelled {
            return;
        }
        if self.cache.len() >= MAX_CACHED && !self.cache.contains_key(key) {
            if let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|(_, c)| c.at)
                .map(|(key, _)| key.clone())
            {
                self.cache.remove(&oldest);
            }
        }
        self.cache.insert(
            key.to_owned(),
            Cached {
                at: now,
                time,
                outcome,
            },
        );
    }

    /// Ends every run and forgets every result (the module was switched off).
    pub(crate) fn clear(&mut self) {
        for (_, cancel) in self.running.values() {
            cancel.cancel();
        }
        self.running.clear();
        self.cache.clear();
        self.expanded = None;
    }

    fn timeout(&self) -> Duration {
        #[cfg(test)]
        if let Some(timeout) = self.timeout {
            return timeout;
        }
        state::TIMEOUT
    }
}

/// A run on a background thread.
pub(crate) struct Job {
    target: checks::Target,
    /// Patina's socket folder: the run tries the shared connection first.
    dir: Option<PathBuf>,
    /// Without a shared connection of Patina's: a session of its own (a click only).
    direct: bool,
    timeout: Duration,
    cancel: Cancel,
}

impl Job {
    pub(crate) fn run(self) -> Outcome {
        let shared = self
            .dir
            .as_deref()
            .and_then(|dir| state::run_shared(&self.target, dir, self.timeout, &self.cancel));
        match shared {
            Some(outcome) => outcome,
            None if self.direct => state::run_direct(&self.target, self.timeout, &self.cancel),
            None => Outcome::Failed(Failure::NoAnswer),
        }
    }
}

impl App {
    /// Whether the feature is on at all: the module, the policy, a check switched on.
    fn state_allowed(&self) -> bool {
        self.modules.is_enabled(super::ID)
            && crate::rights_app::would_allow(RIGHT, None)
            && !self.settings.checks.state_checks.is_empty()
    }

    /// Whether the host gets the state by itself (or offers the button): by the mode and its
    /// patterns.
    fn state_opted_in(&self, host: &str) -> bool {
        let settings = &self.settings.checks;
        let labels = self
            .inventory
            .labels_of(host)
            .map(|l| crate::modules::broadcast::filter::labels_of(&l.tags, &l.groups))
            .unwrap_or_default();
        state::opted_in(settings.state_mode, &settings.state_hosts, host, &labels)
    }

    /// Whether the timer must run for the state (a pane may connect at any time).
    pub(crate) fn state_wanted(&self) -> bool {
        self.settings.checks.state_mode != Mode::Off
    }

    /// The target of `launch` (Tests: the fake ssh).
    fn state_target(&self, launch: &Launch) -> Option<checks::Target> {
        let target = checks::target(launch).ok()?;
        #[cfg(test)]
        let target = checks::Target {
            program: self.checks.fake_ssh.as_ref()?.display().to_string(),
            ..target
        };
        Some(target)
    }

    /// The panes that connected since the last look and are due: starts their runs.
    pub(crate) fn state_tick(&mut self, now: Instant) -> Task<Message> {
        if !self.state_allowed() || self.settings.checks.state_mode == Mode::Off {
            return Task::none();
        }
        // The socket folder, looked up once and only for a pane that needs it.
        let mut dir: Option<Option<PathBuf>> = None;
        let mut starts: Vec<(String, u64, Job)> = Vec::new();
        let (mode, patterns) = (
            self.settings.checks.state_mode,
            self.settings.checks.state_hosts.clone(),
        );
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes_mut_flagged() {
                let Some(launch) = pane.launch.clone().filter(|l| l.connect.is_ssh()) else {
                    continue;
                };
                if !pane.status.is_running() {
                    // Connected again later: it counts as a new connection.
                    pane.checks.state_tried = false;
                    continue;
                }
                // Once per connection, without a shared connection never by itself.
                if pane.checks.state_tried || !pane.shared || pane.net_warning.is_some() {
                    continue;
                }
                let labels = self
                    .inventory
                    .labels_of(&launch.host)
                    .map(|l| crate::modules::broadcast::filter::labels_of(&l.tags, &l.groups))
                    .unwrap_or_default();
                if !state::opted_in(mode, &patterns, &launch.host, &labels) {
                    continue;
                }
                let key = state::identity(&launch);
                if self.checks.state.fresh(&key, now) || self.checks.state.is_running(&key) {
                    pane.checks.state_tried = true;
                    continue;
                }
                let Some(folder) = dir.get_or_insert_with(|| self.mux.dir().ok()).clone() else {
                    continue;
                };
                let target = checks::target(&launch).ok();
                #[cfg(test)]
                let target =
                    target
                        .zip(self.checks.fake_ssh.as_ref())
                        .map(|(t, fake)| checks::Target {
                            program: fake.display().to_string(),
                            ..t
                        });
                let Some(target) = target else {
                    pane.checks.state_tried = true;
                    continue;
                };
                // All places taken: the next look tries again.
                let Some((run, cancel)) = self.checks.state.begin(&key, true) else {
                    continue;
                };
                pane.checks.state_tried = true;
                let timeout = self.checks.state.timeout();
                starts.push((
                    key,
                    run,
                    Job {
                        target,
                        dir: Some(folder),
                        direct: false,
                        timeout,
                        cancel,
                    },
                ));
            }
        }
        Task::batch(
            starts
                .into_iter()
                .map(|(key, run, job)| spawn(key, run, job)),
        )
    }

    pub(crate) fn state_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Done { key, run, outcome } => {
                let time = now_hm();
                self.checks
                    .state
                    .finish(&key, run, outcome, Instant::now(), time);
                Task::none()
            }
            Msg::Toggle(key) => {
                let open = self.checks.state.expanded.as_ref() == Some(&key);
                self.checks.state.expanded = (!open).then_some(key);
                Task::none()
            }
            Msg::Run(launch) => self.state_click(&launch),
        }
    }

    /// The click: runs now, over a shared connection of a pane of the host if there is one.
    fn state_click(&mut self, launch: &Launch) -> Task<Message> {
        match self.state_click_job(launch) {
            Some((key, run, job)) => spawn(key, run, job),
            None => Task::none(),
        }
    }

    /// The run of [`Self::state_click`]. The target is that of the pane with the shared
    /// connection: the card's host has no `-J` and `-i` of a typed command, and without them
    /// ssh would neither find that connection (its control path covers the jump hosts) nor
    /// reach the host the way the pane does.
    fn state_click_job(&mut self, launch: &Launch) -> Option<(String, u64, Job)> {
        if !self.state_allowed() || !launch.connect.is_ssh() {
            return None;
        }
        let key = state::identity(launch);
        let pane_launch = self
            .windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .filter(|pane| pane.shared && pane.status.is_running())
            .find_map(|pane| {
                pane.launch
                    .clone()
                    .filter(|other| state::identity(other) == key)
            });
        let target = self.state_target(pane_launch.as_ref().unwrap_or(launch))?;
        let dir = if pane_launch.is_some() {
            self.mux.dir().ok()
        } else {
            None
        };
        let (run, cancel) = self.checks.state.begin(&key, false)?;
        let timeout = self.checks.state.timeout();
        Some((
            key,
            run,
            Job {
                target,
                dir,
                direct: true,
                timeout,
                cancel,
            },
        ))
    }

    /// The line of the host card for `host`: the result, or the button. `None`: the feature
    /// does not apply to this host.
    pub(crate) fn state_card<'a>(&'a self, host: &Host) -> Option<Element<'a, Message>> {
        if !self.state_allowed() || !host.connect.is_ssh() {
            return None;
        }
        let launch = card_launch(host);
        let key = state::identity(&launch);
        let runs = &self.checks.state;
        let cached = runs.cache.get(&key);
        // A result stays until it is replaced; a host the setting does not name shows no button.
        if cached.is_none() && !runs.is_running(&key) && !self.state_opted_in(&host.name) {
            return None;
        }
        let running = runs.is_running(&key);
        let open = runs.expanded.as_ref() == Some(&key);
        let again = |label: &'static str| {
            overlay::compact_action(
                if running {
                    tr("Checking …")
                } else {
                    tr(label)
                },
                ButtonKind::Secondary,
                (!running)
                    .then(|| Message::Checks(super::app::Msg::State(Msg::Run(launch.clone())))),
            )
        };
        let t = theme::tokens();
        let Some(cached) = cached else {
            let head = row![
                container(overlay::hint(tr("System state"))).width(Length::Fill),
                again("Check state")
            ]
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center);
            return Some(head.into());
        };
        let mut parts: Vec<Element<'a, Message>> = Vec::new();
        match &cached.outcome {
            Outcome::Linux(snap) => {
                let hidden;
                let snap = if crate::present_view::active() {
                    hidden = snap.without_names();
                    &hidden
                } else {
                    snap
                };
                let lines = state::report(
                    snap,
                    &self.settings.checks.state_checks,
                    self.settings.checks.state_fs,
                );
                let compact = state::compact(&lines);
                let head: Element<'a, Message> = if compact.is_empty() {
                    // Everything fine: a quiet check mark.
                    crate::tip::tip(
                        row![
                            icons::icon(Glyph::Check, t.verdigris_text, dim::scaled(14.0)),
                            overlay::hint(tr("System state: all fine"))
                        ]
                        .spacing(dim::space_xs())
                        .align_y(iced::Alignment::Center),
                        tr("Read once over the ssh connection; nothing on the host was changed."),
                        crate::tip::Position::Bottom,
                    )
                } else {
                    row![
                        icons::icon(Glyph::Warning, t.copper_text, dim::scaled(14.0)),
                        text(compact)
                            .size(dim::font_small())
                            .color(t.text_secondary)
                            .font(fonts::UI_MEDIUM)
                    ]
                    .spacing(dim::space_xs())
                    .align_y(iced::Alignment::Center)
                    .into()
                };
                let toggle = button(icons::icon(
                    if open {
                        Glyph::ChevronUp
                    } else {
                        Glyph::ChevronDown
                    },
                    t.text_icon,
                    dim::scaled(14.0),
                ))
                .padding(dim::space_xs())
                .on_press(Message::Checks(super::app::Msg::State(Msg::Toggle(
                    key.clone(),
                ))))
                .style(theme::button_style(ButtonKind::Ghost));
                parts.push(
                    row![container(head).width(Length::Fill), toggle]
                        .align_y(iced::Alignment::Center)
                        .into(),
                );
                if open {
                    for line in &lines {
                        parts.push(overlay::hint(line.detail.clone()));
                    }
                    parts.push(checked_at(&cached.time));
                    parts.push(again("Check again"));
                }
            }
            Outcome::Other(name) => {
                parts.push(overlay::hint(fill(
                    tr("System state: not a Linux host ({system})"),
                    &[("system", name)],
                )));
                parts.push(again("Check again"));
            }
            Outcome::Failed(failure) => {
                parts.push(overlay::hint(tr(failure.text())));
                parts.push(checked_at(&cached.time));
                parts.push(again("Check again"));
            }
            Outcome::Cancelled => return None,
        }
        Some(column(parts).spacing(dim::space_xs()).into())
    }
}

/// The launch of a pane that connects to `host` from the cockpit, for its identity: the login
/// is the host's own user, except that of a host from `~/.ssh/config`, which is left to ssh (as
/// `App::open_hosts_to` does; the pane's result would otherwise never show on the card).
fn card_launch(host: &Host) -> Launch {
    Launch {
        host: host.name.clone(),
        user: (host.source != crate::hosts::SourceId::SshConfig)
            .then(|| host.user.clone())
            .flatten(),
        connect: host.connect,
        extras: Default::default(),
    }
}

fn checked_at<'a>(time: &str) -> Element<'a, Message> {
    overlay::hint(fill(tr("Checked at {time}"), &[("time", time)]))
}

/// The run on a background thread and its answer as a message.
fn spawn(key: String, run: u64, job: Job) -> Task<Message> {
    Task::perform(
        crate::updater::blocking(move || job.run()),
        move |outcome| {
            // A run that broke off shows as "no answer", never as a result.
            let outcome = outcome.unwrap_or(Outcome::Failed(Failure::NoAnswer));
            Message::Checks(super::app::Msg::State(Msg::Done { key, run, outcome }))
        },
    )
}

#[cfg(test)]
mod tests;
