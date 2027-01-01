// SPDX-License-Identifier: GPL-3.0-or-later
//! Updates inside Patina: the state of an offer from the search to the installed version, the
//! "Updates" card on the General page of the settings and what the notice bar at the top of the
//! window says (the application draws the bar, `help_app.rs`).
//!
//! The flow: search (automatic, or "Check for updates now") → "Patina X is available" →
//! "Update now" downloads with progress (cancellable) → the signature is checked → the package
//! manager installs it (or the AppImage is replaced) → a restart uses it. Where a package
//! manager updates Patina (the Patina repository, the AUR) the card shows the command with a copy
//! button instead. Errors say which step failed and what to do. The network part and all checks
//! stay in `updater.rs`; every step is logged (`update_log.rs`), and "Show update log" shows
//! those lines here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use iced::widget::{column, container, progress_bar, row};
use iced::{Alignment, Element, Length};

use crate::i18n::{fill, tr};
use crate::settings_app::page::View;
use crate::settings_pages::{button_of, muted};
use crate::settings_ui::Message;
use crate::theme::ButtonKind;
use crate::ui::{self, Name, Severity};
use crate::update_log::Step;
use crate::updater::{self, Available, Failure, Progress};

/// Where a running update is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Download { done: u64, total: Option<u64> },
    Verify,
    Install,
}

/// What there is to say about an offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// A newer version; waiting for the user.
    Available(Available),
    /// Downloading, checking or installing it.
    Working { offer: Available, work: Work },
    /// Installed by this instance; takes effect after a restart.
    Installed(String),
    /// A step failed (`offer`: what "Try again" installs).
    Failed {
        offer: Option<Available>,
        step: Step,
        detail: String,
    },
}

/// The result of "Check for updates now" (an offer shows as the [`Phase`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Search {
    #[default]
    Idle,
    Running,
    UpToDate,
    Failed(String),
}

/// What the card, the bar and the application send.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// "Update now" or "Try again".
    Install,
    /// "Cancel" during the download.
    Cancel,
    /// "Later" or "×" of the bar.
    Later,
    /// "What's new": the release notes of the offer on GitHub.
    WhatsNew,
    /// "Copy" beside the command of the package manager.
    CopyCommand,
    /// "Open releases page" for installs Patina cannot update.
    Releases,
    /// "Show update log" / "Hide update log".
    ToggleLog,
    /// The automatic search found a newer version.
    Found(Available),
    /// A search asked for ended.
    Searched(Result<Option<Available>, String>),
    /// A running update reports its step.
    Progress(Progress),
    /// A running update ended (the version installed).
    Finished(Result<String, Failure>),
    /// The lines of the update log were read.
    Log(Vec<String>),
}

/// The update state of the application.
#[derive(Debug, Default)]
pub struct Updates {
    pub phase: Phase,
    pub search: Search,
    /// The version "Later" was chosen for (until the next start): the automatic search does not
    /// show it in the bar again.
    dismissed: Option<String>,
    /// The bar is closed for the current phase.
    hidden: bool,
    /// The version this instance installed. The running program still reports the old one, so
    /// offers not newer than this are not shown again.
    installed: Option<String>,
    /// The update log while it is shown.
    pub log: Option<Vec<String>>,
    /// The command was copied (the button says so until the phase changes).
    pub copied: bool,
    /// When the running download started (for the speed).
    started: Option<Instant>,
    /// Set to stop the running download.
    cancel: Arc<AtomicBool>,
}

impl Updates {
    /// Has this instance installed `offer`'s version or a newer one?
    fn covers(&self, offer: &Available) -> bool {
        self.installed
            .as_deref()
            .is_some_and(|version| !updater::is_newer(&offer.version, version))
    }

    fn set_phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.hidden = false;
        self.copied = false;
    }

    /// The automatic search found `offer`: shown when nothing else goes on (in the bar too,
    /// unless "Later" was chosen for that version); a newer one replaces an older offer.
    pub fn found(&mut self, offer: Available) {
        if self.covers(&offer) {
            return;
        }
        let replace = match &self.phase {
            Phase::Idle => true,
            Phase::Available(old) => updater::is_newer(&offer.version, &old.version),
            _ => false,
        };
        if replace {
            let later = self.dismissed.as_ref() == Some(&offer.version);
            self.set_phase(Phase::Available(offer));
            self.hidden = later;
        }
    }

    /// "Check for updates now" starts a search unless one runs.
    pub fn start_search(&mut self) -> bool {
        if self.search == Search::Running {
            return false;
        }
        self.search = Search::Running;
        true
    }

    /// The search asked for ended. A newer version is offered in the bar too, even after
    /// "Later" (the user asked), in place of a failed update or an older installed version; not
    /// while an update runs.
    pub fn searched(&mut self, result: Result<Option<Available>, String>) {
        self.search = match result {
            Ok(None) => Search::UpToDate,
            Err(error) => Search::Failed(error),
            Ok(Some(offer)) => {
                if !self.covers(&offer) && !matches!(self.phase, Phase::Working { .. }) {
                    self.dismissed = None;
                    self.set_phase(Phase::Available(offer));
                }
                Search::Idle
            }
        };
    }

    /// "Update now" (or "Try again"): the offer to install and the flag that cancels the
    /// download; `None` when there is nothing Patina can install itself.
    pub fn accept(&mut self) -> Option<(Available, Arc<AtomicBool>)> {
        let offer = match &self.phase {
            Phase::Available(offer)
            | Phase::Failed {
                offer: Some(offer), ..
            } => offer.clone(),
            _ => return None,
        };
        if !offer.installable() {
            return None;
        }
        let total = offer.asset.as_ref().and_then(|asset| asset.size);
        // A fresh flag for every run: a late "Cancel" cannot stop the next one.
        self.cancel = Arc::new(AtomicBool::new(false));
        self.started = Some(Instant::now());
        self.search = Search::Idle;
        self.set_phase(Phase::Working {
            offer: offer.clone(),
            work: Work::Download { done: 0, total },
        });
        Some((offer, Arc::clone(&self.cancel)))
    }

    /// A running update reports its step.
    pub fn progress(&mut self, step: Progress) {
        if let Phase::Working { work, .. } = &mut self.phase {
            *work = match step {
                Progress::Download { done, total } => Work::Download { done, total },
                Progress::Verify => Work::Verify,
                Progress::Install => Work::Install,
            };
        }
    }

    /// "Cancel": stops the download (checking and installing cannot be stopped).
    pub fn cancel(&mut self) {
        if let Phase::Working {
            work: Work::Download { .. },
            ..
        } = self.phase
        {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The running update ended.
    pub fn finished(&mut self, result: Result<String, Failure>) {
        let Phase::Working { offer, .. } = &self.phase else {
            return;
        };
        let offer = offer.clone();
        self.started = None;
        match result {
            Ok(version) => {
                self.installed = Some(version.clone());
                self.set_phase(Phase::Installed(version));
            }
            Err(Failure::Cancelled) => self.set_phase(Phase::Available(offer)),
            Err(Failure::Failed { step, detail }) => self.set_phase(Phase::Failed {
                offer: Some(offer),
                step,
                detail,
            }),
        }
    }

    /// "Later" or "×": closes the bar (the card keeps the state). An offer is not shown in the
    /// bar again until the next start; a running update keeps its bar.
    pub fn later(&mut self) {
        match &self.phase {
            Phase::Working { .. } | Phase::Idle => {}
            Phase::Available(offer) => {
                self.dismissed = Some(offer.version.clone());
                self.hidden = true;
            }
            Phase::Installed(_) | Phase::Failed { .. } => self.hidden = true,
        }
    }

    /// The settings open: a finished search result and the log are not shown again; a running
    /// search is.
    pub fn dialog_opened(&mut self) {
        if self.search != Search::Running {
            self.search = Search::Idle;
        }
        self.log = None;
    }

    /// What the bar shows, if anything.
    pub fn bar(&self) -> Option<&Phase> {
        (!self.hidden && self.phase != Phase::Idle).then_some(&self.phase)
    }

    /// Does the bar have buttons (it takes part in the keyboard focus of the bars)?
    pub fn bar_has_buttons(&self) -> bool {
        match self.bar() {
            None
            | Some(Phase::Working {
                work: Work::Verify | Work::Install,
                ..
            }) => false,
            Some(_) => true,
        }
    }

    /// Bytes per second of the running download, once it ran for a moment.
    fn speed(&self) -> Option<f64> {
        let Phase::Working {
            work: Work::Download { done, .. },
            ..
        } = self.phase
        else {
            return None;
        };
        let secs = self.started?.elapsed().as_secs_f64();
        (secs >= 0.5).then(|| done as f64 / secs)
    }

    /// The offer the card or the bar talks about.
    pub fn offer(&self) -> Option<&Available> {
        match &self.phase {
            Phase::Available(offer) | Phase::Working { offer, .. } => Some(offer),
            Phase::Failed { offer, .. } => offer.as_ref(),
            Phase::Idle | Phase::Installed(_) => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Texts
// ---------------------------------------------------------------------------

/// `14.2 MB` (decimal megabytes, a comma in German).
pub fn megabytes(bytes: u64) -> String {
    crate::i18n::decimal(format!("{:.1} MB", bytes as f64 / 1_000_000.0))
}

/// `62 % · 4.1 MB/s`, as much as is known.
pub fn progress_text(done: u64, total: Option<u64>, speed: Option<f64>) -> String {
    let mut parts: Vec<String> = Vec::new();
    match total.filter(|total| *total > 0) {
        Some(total) => parts.push(format!("{} %", (done.min(total) * 100) / total)),
        None => parts.push(megabytes(done)),
    }
    if let Some(speed) = speed {
        parts.push(format!("{}/s", megabytes(speed as u64)));
    }
    parts.join(" · ")
}

/// The share done of a download, 0 to 1 (0 while the size is unknown).
fn share(done: u64, total: Option<u64>) -> f32 {
    match total.filter(|total| *total > 0) {
        Some(total) => (done.min(total) as f64 / total as f64) as f32,
        None => 0.0,
    }
}

/// What a failed step is called.
pub fn failure_title(step: Step) -> &'static str {
    match step {
        Step::Search => tr("The search for updates failed"),
        Step::Download => tr("The download failed"),
        Step::Signature => tr("The signature check failed"),
        Step::Install => tr("The installation failed"),
    }
}

/// What to do after a failed step.
pub fn failure_hint(step: Step) -> &'static str {
    match step {
        Step::Search | Step::Download => {
            tr("Check the internet connection and try again later.")
        }
        Step::Signature => tr(
            "Nothing was installed. Try again later; if it keeps failing, report a problem.",
        ),
        Step::Install => tr(
            "Nothing was changed. Install the package by hand (see the message) or download it from the releases page.",
        ),
    }
}

/// "today 09:41" or "2027-01-01 09:41" for `at`, local time `offset` seconds east of UTC.
pub fn when_text(at: u64, now: u64, offset: i32) -> String {
    let (y, mo, d, _, _, _) = crate::clock::civil_at(at, offset);
    let today = crate::clock::civil_at(now, offset);
    let time = crate::clock::fmt_hm(at, offset);
    if (y, mo, d) == (today.0, today.1, today.2) {
        fill(tr("today {time}"), &[("time", &time)])
    } else {
        format!("{y:04}-{mo:02}-{d:02} {time}")
    }
}

/// The line of the bar for `phase` (`None` for an idle phase).
pub fn bar_text(phase: &Phase) -> Option<String> {
    Some(match phase {
        Phase::Idle => return None,
        Phase::Available(offer) if offer.installable() => fill(
            tr("Patina {version} is available."),
            &[("version", &offer.version)],
        ),
        Phase::Available(offer) => fill(
            tr("Patina {version} is available. {hint}"),
            &[("version", &offer.version), ("hint", &offer.manual_hint())],
        ),
        Phase::Working { offer, work } => match work {
            Work::Download { done, total } => fill(
                tr("Downloading Patina {version} … {progress}"),
                &[
                    ("version", &offer.version),
                    ("progress", &progress_text(*done, *total, None)),
                ],
            ),
            Work::Verify => fill(
                tr("Checking the signature of Patina {version} …"),
                &[("version", &offer.version)],
            ),
            Work::Install => fill(
                tr("Installing Patina {version} … (your password may be asked)"),
                &[("version", &offer.version)],
            ),
        },
        Phase::Installed(version) => fill(
            tr("Patina {version} is installed · signature checked. Restart Patina to use it."),
            &[("version", version)],
        ),
        Phase::Failed { step, .. } => format!("{} · {}", failure_title(*step), failure_hint(*step)),
    })
}

// ---------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------

/// What the settings pages get of the application's help state (Updates and "Report a problem").
#[derive(Clone, Copy)]
pub struct Help<'a> {
    pub updates: &'a Updates,
    pub report: &'a crate::report::State,
}

#[cfg(test)]
impl Help<'static> {
    /// Nothing going on (tests of the settings dialog).
    pub fn idle() -> Self {
        static UPDATES: std::sync::LazyLock<Updates> = std::sync::LazyLock::new(Updates::default);
        static REPORT: std::sync::LazyLock<crate::report::State> =
            std::sync::LazyLock::new(crate::report::State::default);
        Help {
            updates: &UPDATES,
            report: &REPORT,
        }
    }
}

fn send(message: Msg) -> Message {
    Message::Updates(message)
}

/// A link that takes part in the keyboard focus.
pub(crate) fn focus_link<'a>(label: &str, message: Message) -> Element<'a, Message> {
    crate::focus::control(
        ui::link(label.to_owned(), message.clone()),
        crate::focus::Spec::press(Some(message)),
        ui::tokens().radius.s,
    )
}

/// The box at the top of the card: an icon, the headline and a line below it.
fn status_box<'a>(
    icon: Name,
    headline: String,
    detail: String,
    accent: bool,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let (tile, tile_fg, border) = if accent {
        (c.accent.soft, c.accent.text, c.accent.base)
    } else {
        (c.inset, c.muted, c.border)
    };
    let side = crate::theme::dim::scaled(36.0);
    let mark = container(ui::icon(icon, 18.0, tile_fg))
        .width(side)
        .height(side)
        .center_x(side)
        .center_y(side)
        .style(ui::boxed(tile, tile, 0.0, look.radius.m));
    let text = column![
        ui::label(headline, look.font.heading, c.text).font(crate::fonts::UI_SEMIBOLD),
        ui::label(detail, look.font.small, c.muted),
    ]
    .spacing(look.space.xxs)
    .width(Length::Fill);
    container(
        row![mark, text]
            .spacing(look.space.l)
            .align_y(Alignment::Center),
    )
    .padding(look.space.l)
    .width(Length::Fill)
    .style(ui::boxed(c.inset, border, 1.0, look.radius.l))
    .into()
}

/// The buttons of a row, left to right.
fn buttons<'a>(items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    row(items)
        .spacing(ui::tokens().space.m)
        .align_y(Alignment::Center)
        .wrap()
        .into()
}

/// The command of the package manager in a code line with its copy button.
fn command_row<'a>(command: &'static str, copied: bool) -> Element<'a, Message> {
    let look = ui::tokens();
    let code = container(
        crate::present_view::text(command)
            .font(crate::fonts::TERMINAL_FONT)
            .size(look.font.mono),
    )
    .padding([look.space.s, look.space.m])
    .width(Length::Fill)
    .style(ui::boxed(look.c.inset, look.c.border, 1.0, look.radius.m));
    let label = if copied { tr("Copied") } else { tr("Copy") };
    row![
        code,
        button_of(label, ButtonKind::Secondary, Some(send(Msg::CopyCommand)))
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center)
    .into()
}

/// The part of the card about the offer and a running update.
fn offer_part<'a>(updates: &'a Updates, searchable: bool) -> Vec<Element<'a, Message>> {
    let installed = env!("CARGO_PKG_VERSION");
    let search_button = |updates: &Updates| {
        let running = updates.search == Search::Running;
        let label = if running {
            tr("Checking…")
        } else {
            tr("Check for updates now")
        };
        button_of(
            label,
            ButtonKind::Secondary,
            (searchable && !running).then_some(Message::CheckUpdatesNow),
        )
    };
    let whats_new = || {
        button_of(
            tr("What's new"),
            ButtonKind::Secondary,
            Some(send(Msg::WhatsNew)),
        )
    };
    let mut parts: Vec<Element<'a, Message>> = Vec::new();
    match &updates.phase {
        Phase::Idle => {
            let detail = match &updates.search {
                Search::UpToDate => tr("Patina is up to date.").to_owned(),
                Search::Running => tr("Checking…").to_owned(),
                _ => fill(
                    tr("Installed version: {version}"),
                    &[("version", installed)],
                ),
            };
            parts.push(status_box(
                Name::Check,
                fill(tr("Patina {version}"), &[("version", installed)]),
                detail,
                false,
            ));
            if let Search::Failed(error) = &updates.search {
                parts.push(
                    ui::Notice::new(
                        Severity::Error,
                        format!("{error}\n{}", failure_hint(Step::Search)),
                    )
                    .title(failure_title(Step::Search))
                    .into(),
                );
            }
            if !searchable && cfg!(debug_assertions) {
                parts.push(muted(
                    tr("Debug builds do not check for updates.").to_owned(),
                ));
            }
            parts.push(buttons(vec![search_button(updates)]));
        }
        Phase::Available(offer) => {
            let mut detail = fill(tr("installed {version}"), &[("version", installed)]);
            if let Some(size) = offer.asset.as_ref().and_then(|asset| asset.size) {
                detail = format!("{detail} · {}", megabytes(size));
            }
            parts.push(status_box(
                Name::Download,
                fill(
                    tr("Patina {version} is available"),
                    &[("version", &offer.version)],
                ),
                detail,
                true,
            ));
            if offer.installable() {
                parts.push(muted(
                    tr("The package is checked against Patina's signature key before it is installed; running shells stay open.")
                        .to_owned(),
                ));
                parts.push(buttons(vec![
                    button_of(
                        tr("Update now"),
                        ButtonKind::Primary,
                        Some(send(Msg::Install)),
                    ),
                    whats_new(),
                ]));
            } else {
                parts.push(muted(offer.manual_hint()));
                if let Some(command) = offer.kind.update_command() {
                    parts.push(command_row(command, updates.copied));
                }
                let mut row_items = vec![whats_new()];
                if matches!(offer.kind, updater::InstallKind::Manual) {
                    row_items.push(button_of(
                        tr("Open releases page"),
                        ButtonKind::Secondary,
                        Some(send(Msg::Releases)),
                    ));
                }
                parts.push(buttons(row_items));
            }
        }
        Phase::Working { offer, work } => {
            let mut detail = fill(tr("installed {version}"), &[("version", installed)]);
            if let Some(size) = offer.asset.as_ref().and_then(|asset| asset.size) {
                detail = format!("{detail} · {}", megabytes(size));
            }
            parts.push(status_box(
                Name::Download,
                fill(
                    tr("Patina {version} is available"),
                    &[("version", &offer.version)],
                ),
                detail,
                true,
            ));
            let look = ui::tokens();
            let (label, right, value, cancellable) = match work {
                Work::Download { done, total } => (
                    tr("Downloading …"),
                    progress_text(*done, *total, updates.speed()),
                    share(*done, *total),
                    true,
                ),
                Work::Verify => (tr("Checking the signature …"), String::new(), 1.0, false),
                Work::Install => (
                    tr("Installing … (your password may be asked)"),
                    String::new(),
                    1.0,
                    false,
                ),
            };
            parts.push(
                column![
                    row![
                        ui::label(label, look.font.body, look.c.muted).width(Length::Fill),
                        ui::label(right, look.font.body, look.c.muted),
                    ],
                    progress_bar(0.0..=1.0, value)
                        .girth(crate::theme::dim::scaled(6.0))
                        .style(progress_style),
                ]
                .spacing(look.space.s)
                .into(),
            );
            let cancel = button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                cancellable.then_some(send(Msg::Cancel)),
            );
            parts.push(buttons(vec![whats_new(), cancel]));
        }
        Phase::Installed(version) => {
            parts.push(status_box(
                Name::Check,
                fill(tr("Patina {version} is installed"), &[("version", version)]),
                tr("Signature checked ✓ · Restart Patina to use it.").to_owned(),
                true,
            ));
        }
        Phase::Failed {
            offer,
            step,
            detail,
        } => {
            parts.push(
                ui::Notice::new(
                    Severity::Error,
                    format!("{detail}\n{}", failure_hint(*step)),
                )
                .title(failure_title(*step))
                .into(),
            );
            let mut row_items = Vec::new();
            if offer.as_ref().is_some_and(Available::installable) {
                row_items.push(button_of(
                    tr("Try again"),
                    ButtonKind::Primary,
                    Some(send(Msg::Install)),
                ));
            }
            row_items.push(search_button(updates));
            parts.push(buttons(row_items));
        }
    }
    parts
}

fn progress_style(_: &iced::Theme) -> progress_bar::Style {
    let c = &ui::tokens().c;
    progress_bar::Style {
        background: c.inset.into(),
        bar: c.accent.base.into(),
        border: iced::Border {
            radius: ui::tokens().radius.pill.into(),
            ..iced::Border::default()
        },
    }
}

/// The "Updates" card of the General page: the offer and its progress, the switch of the
/// automatic search, the update log.
pub fn card<'a>(v: &View<'a>) -> Element<'a, Message> {
    let updates = v.help.updates;
    let look = ui::tokens();
    let searchable = updater::enabled();
    let mut rows: Vec<Element<'a, Message>> = vec![column(offer_part(updates, searchable))
        .spacing(look.space.m)
        .into()];
    // The switch of the automatic search, as the generated page draws it (reset, lock, notes).
    if let Some(item) = v
        .schema
        .item("general.check_updates")
        .filter(|item| item.visible(&v.when))
    {
        if let Some(switch) = crate::settings_app::page::item_row(v, item, None) {
            rows.push(switch);
        }
    }
    let log_label = if updates.log.is_some() {
        tr("Hide update log")
    } else {
        tr("Show update log")
    };
    let mut log_line = row![focus_link(log_label, send(Msg::ToggleLog))]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
    if let Some(at) = crate::update_log::last_search() {
        let now = crate::clock::now_secs();
        log_line = log_line.push(ui::label(
            fill(
                tr("last checked: {when}"),
                &[("when", &when_text(at, now, crate::clock::local_offset(at)))],
            ),
            look.font.small,
            look.c.muted,
        ));
    }
    let mut bottom = column![log_line].spacing(look.space.s);
    if let Some(lines) = &updates.log {
        bottom = bottom.push(log_view(lines));
    }
    // Not while the command itself is shown.
    let command_shown = updates
        .offer()
        .is_some_and(|offer| offer.kind.update_command().is_some());
    if !command_shown {
        bottom = bottom.push(muted(
            tr("Installed from a package repository? Then Patina shows the matching command here, e.g. sudo pacman -Syu patina.")
                .to_owned(),
        ));
    }
    rows.push(container(bottom).padding([look.space.s, 0.0]).into());
    crate::settings_pages::card(Some(tr("Updates")), None, rows)
}

/// The lines of the update log in a small monospace box.
fn log_view<'a>(lines: &[String]) -> Element<'a, Message> {
    let look = ui::tokens();
    let body: Element<'a, Message> = if lines.is_empty() {
        muted(tr("No update entries in the log yet.").to_owned())
    } else {
        column(lines.iter().map(|line| {
            crate::present_view::text(line.clone())
                .font(crate::fonts::TERMINAL_FONT)
                .size(look.font.small)
                .into()
        }))
        .spacing(look.space.xxs)
        .into()
    };
    container(
        iced::widget::scrollable(container(body).padding(look.space.m).width(Length::Fill))
            .height(Length::Shrink),
    )
    .max_height(crate::theme::dim::scaled(180.0))
    .width(Length::Fill)
    .style(ui::boxed(look.c.inset, look.c.border, 1.0, look.radius.m))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::{Asset, InstallKind, RepoTool};

    fn offer(version: &str, kind: InstallKind, with_asset: bool) -> Available {
        Available {
            tag: format!("v{version}"),
            version: version.to_owned(),
            kind,
            asset: with_asset.then(|| Asset {
                name: format!("patina_{version}_amd64.deb"),
                url: "https://example.invalid/p".into(),
                signature_url: "https://example.invalid/p.minisig".into(),
                size: Some(14_200_000),
            }),
        }
    }

    #[test]
    fn an_offer_is_shown_until_later_and_not_again_for_that_version() {
        let mut updates = Updates::default();
        assert_eq!(updates.bar(), None);
        let deb = offer("9.9.9", InstallKind::Deb, true);
        updates.found(deb.clone());
        assert_eq!(updates.bar(), Some(&Phase::Available(deb.clone())));
        assert!(updates.bar_has_buttons());
        updates.later();
        assert_eq!(updates.bar(), None);
        // The card keeps it.
        assert_eq!(updates.phase, Phase::Available(deb.clone()));
        // The daily search finds it again: still not in the bar.
        updates.phase = Phase::Idle;
        updates.found(deb.clone());
        assert_eq!(updates.bar(), None);
        assert_eq!(updates.offer(), Some(&deb));
        // A newer one replaces it and shows.
        let newer = offer("9.10.0", InstallKind::Deb, true);
        updates.found(newer.clone());
        assert_eq!(updates.bar(), Some(&Phase::Available(newer)));
        // An older one does not.
        updates.found(offer("9.9.8", InstallKind::Deb, true));
        assert_eq!(updates.offer().map(|o| o.version.as_str()), Some("9.10.0"));
    }

    #[test]
    fn an_update_runs_from_download_to_installed() {
        let mut updates = Updates::default();
        // Nothing to install.
        assert!(updates.accept().is_none());
        let deb = offer("9.9.9", InstallKind::Deb, true);
        updates.found(deb.clone());
        let (started, cancel) = updates.accept().expect("installable");
        assert_eq!(started, deb);
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(
            updates.phase,
            Phase::Working {
                offer: deb.clone(),
                work: Work::Download {
                    done: 0,
                    total: Some(14_200_000)
                }
            }
        );
        // A second "Update now" starts nothing.
        assert!(updates.accept().is_none());
        updates.progress(Progress::Download {
            done: 7_100_000,
            total: Some(14_200_000),
        });
        assert!(bar_text(&updates.phase).unwrap().contains("50 %"));
        // "Later" does not hide a running update.
        updates.later();
        assert!(updates.bar().is_some());
        updates.progress(Progress::Verify);
        assert!(!updates.bar_has_buttons());
        // Cancelling is only possible while downloading.
        updates.cancel();
        assert!(!cancel.load(Ordering::Relaxed));
        updates.progress(Progress::Install);
        updates.finished(Ok("9.9.9".into()));
        assert_eq!(updates.phase, Phase::Installed("9.9.9".into()));
        assert!(bar_text(&updates.phase).unwrap().contains("Restart"));
        // The same version (the running program still reports the old one) is not offered again.
        updates.later();
        updates.phase = Phase::Idle;
        updates.found(deb.clone());
        assert_eq!(updates.phase, Phase::Idle);
        updates.searched(Ok(Some(deb)));
        assert_eq!(updates.phase, Phase::Idle);
        // A late result of nothing running changes nothing.
        updates.finished(Err(Failure::Cancelled));
        assert_eq!(updates.phase, Phase::Idle);
    }

    #[test]
    fn cancelling_goes_back_to_the_offer_and_a_failure_can_be_retried() {
        let mut updates = Updates::default();
        let deb = offer("9.9.9", InstallKind::Deb, true);
        updates.found(deb.clone());
        let (_, cancel) = updates.accept().unwrap();
        updates.cancel();
        assert!(cancel.load(Ordering::Relaxed));
        updates.finished(Err(Failure::Cancelled));
        assert_eq!(updates.phase, Phase::Available(deb.clone()));
        // The next run has a fresh flag.
        let (_, again) = updates.accept().unwrap();
        assert!(!again.load(Ordering::Relaxed));
        updates.finished(Err(Failure::Failed {
            step: Step::Signature,
            detail: "Signature invalid".into(),
        }));
        assert!(matches!(
            &updates.phase,
            Phase::Failed { step: Step::Signature, offer: Some(o), .. } if *o == deb
        ));
        let text = bar_text(&updates.phase).unwrap();
        assert!(
            text.contains("signature check failed") && text.contains("Nothing was installed"),
            "{text}"
        );
        // "Try again".
        assert!(updates.accept().is_some());
    }

    #[test]
    fn package_manager_installs_show_the_command_and_offer_no_install() {
        let mut updates = Updates::default();
        let apt = offer("9.9.9", InstallKind::Repo(RepoTool::Apt), false);
        updates.found(apt.clone());
        assert!(updates.accept().is_none());
        assert_eq!(updates.phase, Phase::Available(apt.clone()));
        assert_eq!(
            apt.kind.update_command(),
            Some("sudo apt update && sudo apt install patina")
        );
        let text = bar_text(&updates.phase).unwrap();
        assert!(
            text.contains("9.9.9") && text.contains("package manager"),
            "{text}"
        );
        let aur = offer("9.9.9", InstallKind::Arch, false);
        assert_eq!(aur.kind.update_command(), Some("yay -Syu patina-bin"));
    }

    #[test]
    fn a_search_asked_for_reports_and_reopens_the_bar() {
        let mut updates = Updates::default();
        assert!(updates.start_search());
        assert!(!updates.start_search(), "one at a time");
        updates.searched(Ok(None));
        assert_eq!(updates.search, Search::UpToDate);
        // "Later" was chosen: asking again shows the bar.
        let deb = offer("9.9.9", InstallKind::Deb, true);
        updates.found(deb.clone());
        updates.later();
        assert_eq!(updates.bar(), None);
        assert!(updates.start_search());
        updates.searched(Ok(Some(deb.clone())));
        assert_eq!(updates.bar(), Some(&Phase::Available(deb.clone())));
        assert_eq!(updates.search, Search::Idle);
        // Not while an update runs.
        updates.accept().unwrap();
        updates.searched(Ok(Some(offer("9.10.0", InstallKind::Deb, true))));
        assert!(matches!(updates.phase, Phase::Working { .. }));
        updates.searched(Err("offline".into()));
        assert_eq!(updates.search, Search::Failed("offline".into()));
        // Opening the settings forgets a finished result, not a running search.
        updates.dialog_opened();
        assert_eq!(updates.search, Search::Idle);
        updates.start_search();
        updates.dialog_opened();
        assert_eq!(updates.search, Search::Running);
    }

    #[test]
    fn texts_for_sizes_progress_and_times() {
        assert_eq!(megabytes(14_200_000), "14.2 MB");
        assert_eq!(progress_text(62, Some(100), None), "62 %");
        assert_eq!(
            progress_text(6_200_000, Some(10_000_000), Some(4_100_000.0)),
            "62 % · 4.1 MB/s"
        );
        assert_eq!(progress_text(1_500_000, None, None), "1.5 MB");
        assert_eq!(share(5, Some(10)), 0.5);
        assert_eq!(share(5, None), 0.0);
        assert_eq!(share(50, Some(10)), 1.0);
        // 2027-01-01 09:41 UTC.
        let at = 1_798_796_460;
        assert_eq!(when_text(at, at + 60, 0), "today 09:41");
        assert_eq!(when_text(at, at + 86_400, 0), "2027-01-01 09:41");
        for step in [Step::Search, Step::Download, Step::Signature, Step::Install] {
            assert!(!failure_title(step).is_empty() && !failure_hint(step).is_empty());
        }
    }

    #[test]
    fn every_text_has_a_german_translation() {
        crate::i18n::tests::assert_translated(include_str!("update_card.rs"));
    }
}
