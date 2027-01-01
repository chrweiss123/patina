// SPDX-License-Identifier: GPL-3.0-or-later
//! The application's part of updates and "Report a problem": the messages of the Updates card,
//! of the update notice bar and of the report card (`update_card.rs`, `report.rs`), the
//! background work they start, and the notice bar at the top of the window.

use iced::widget::{container, row};
use iced::{Alignment, Element, Length, Task};

use crate::i18n::{fill, tr};
use crate::report::{self, Draft, Status};
use crate::update_card::{self, Msg, Phase};
use crate::updater::{self, Available};
use crate::{theme, ui, App, Message};

impl App {
    /// "Check for updates now": one search, also with the automatic search switched off.
    /// `allowed` is `updater::enabled()` (off in debug builds and with `PATINA_NO_UPDATE=1`).
    /// The task only reaches the network when it runs.
    pub(crate) fn start_update_search(&mut self, allowed: bool) -> Task<Message> {
        if !allowed || !self.updates.start_search() {
            return Task::none();
        }
        Task::perform(
            async {
                updater::blocking(updater::check)
                    .await
                    .and_then(|result| result)
            },
            |result| Message::Updates(Msg::Searched(result)),
        )
    }

    /// A message of the Updates card, of the bar or of the update running in the background.
    pub(crate) fn updates_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Found(offer) => self.updates.found(offer),
            Msg::Searched(result) => self.updates.searched(result),
            Msg::Install => {
                if let Some((offer, cancel)) = self.updates.accept() {
                    return run_update(offer, cancel);
                }
            }
            Msg::Cancel => self.updates.cancel(),
            Msg::Later => self.updates.later(),
            Msg::Progress(step) => self.updates.progress(step),
            Msg::Finished(result) => self.updates.finished(result),
            Msg::WhatsNew => {
                // The tag passed `updater::parse_release`: `v` and a version of digits.
                if let Some(offer) = self.updates.offer() {
                    let url = format!("{}/tag/{}", updater::RELEASES_URL, offer.tag);
                    self.open_link(&url);
                }
            }
            Msg::Releases => self.open_link(updater::RELEASES_URL),
            Msg::CopyCommand => {
                let command = self
                    .updates
                    .offer()
                    .and_then(|offer| offer.kind.update_command());
                if let Some(command) = command {
                    self.updates.copied = true;
                    return self.copy_to_clipboard(command.to_owned());
                }
            }
            Msg::ToggleLog => {
                if self.updates.log.take().is_none() {
                    return Task::perform(updater::blocking(crate::update_log::read), |lines| {
                        Message::Updates(Msg::Log(lines.unwrap_or_default()))
                    });
                }
            }
            Msg::Log(lines) => self.updates.log = Some(lines),
        }
        Task::none()
    }

    /// A message of the "Report a problem" card or of its background work.
    pub(crate) fn report_message(&mut self, message: report::Msg) -> Task<Message> {
        use report::Msg as R;
        // What Save and "Open issue" send is what the preview shows (masked in presentation
        // mode), like Copy.
        let shown = match message {
            R::Save | R::OpenIssue => self
                .report
                .draft
                .as_ref()
                .map(|draft| self.present_text(draft.text.clone())),
            _ => None,
        };
        let state = &mut self.report;
        match message {
            R::Create => {
                if state.busy || state.draft.is_some() {
                    return Task::none();
                }
                state.busy = true;
                state.status = None;
                // The names presentation mode masks and the own patterns are masked in the
                // report as well.
                let (hosts, users) = self.present_names();
                return collect_report(report::Known {
                    hosts,
                    users,
                    patterns: self.settings.recording.redact_patterns.clone(),
                    ..report::Known::default()
                });
            }
            R::Collected(parts) => {
                state.busy = false;
                state.draft = Some(Draft::new(
                    parts,
                    report::default_path(crate::clock::now_secs()),
                ));
            }
            R::Toggle(part) => {
                if let Some(draft) = &mut state.draft {
                    draft.toggle(part);
                }
            }
            R::Path(path) => {
                if let Some(draft) = &mut state.draft {
                    draft.path = path;
                }
            }
            R::Copy => {
                if let Some(draft) = &state.draft {
                    let text = draft.text.clone();
                    state.status = Some(Status::Done(
                        tr("The report is on the clipboard.").to_owned(),
                    ));
                    return self.copy_to_clipboard(text);
                }
            }
            R::Save => {
                let Some(draft) = &state.draft else {
                    return Task::none();
                };
                match crate::export_file::chosen_path(
                    &draft.path,
                    crate::envpath::home().as_deref(),
                ) {
                    Err(error) => state.status = Some(Status::Failed(error)),
                    Ok(path) => {
                        let text = shown.unwrap_or_default();
                        return Task::perform(
                            updater::blocking(move || {
                                crate::export_file::save(&path, text.as_bytes())
                            }),
                            |result| Message::Report(R::Saved(result.and_then(|saved| saved))),
                        );
                    }
                }
            }
            R::Saved(result) => {
                state.status = Some(match result {
                    Ok(name) => Status::Done(fill(
                        tr("Saved as {name}. Attach this file to the issue."),
                        &[("name", &name)],
                    )),
                    Err(error) => Status::Failed(fill(
                        tr("The report could not be saved: {error}"),
                        &[("error", &error)],
                    )),
                });
            }
            R::OpenIssue => {
                let Some(draft) = &state.draft else {
                    return Task::none();
                };
                let text = shown.unwrap_or_default();
                let (url, attach) = report::issue_url(&draft.parts, &text);
                let opened = (self.link_opener)(&url);
                self.report.status = Some(match opened {
                    Ok(()) if attach => Status::Done(
                        tr("The issue opened in your browser. The report is too long for the link: save it as a file and attach it to the issue (“Attach files”).")
                            .to_owned(),
                    ),
                    Ok(()) => Status::Done(tr("The issue opened in your browser.").to_owned()),
                    Err(error) => {
                        log::warn!("could not open the issue link: {error}");
                        Status::Failed(
                            tr("The browser could not be opened. Copy the report or save it instead.")
                                .to_owned(),
                        )
                    }
                });
            }
            R::OpenLogFolder => {
                let Some(dir) = crate::logging::state_dir() else {
                    state.status = Some(Status::Failed(
                        tr("There is no log folder (no state folder).").to_owned(),
                    ));
                    return Task::none();
                };
                // The check for a program looks at the file system: on a background thread.
                let url = report::folder_url(&dir);
                let opener = self.link_opener;
                return Task::perform(
                    updater::blocking(move || crate::links::open_file(&url, opener)),
                    |outcome| {
                        let opened = outcome.is_ok_and(|o| o == crate::links::FileOpen::Opened);
                        Message::Report(R::FolderOpened(opened))
                    },
                );
            }
            R::FolderOpened(opened) => {
                if !opened {
                    state.status = Some(Status::Failed(
                        tr("The log folder could not be opened.").to_owned(),
                    ));
                }
            }
            R::Close => {
                state.draft = None;
                state.status = None;
            }
        }
        Task::none()
    }

    /// The notice bar at the top of the window while there is something to say about updates.
    pub(crate) fn update_banner(&self) -> Option<Element<'_, Message>> {
        let phase = self.updates.bar()?;
        let message = update_card::bar_text(phase)?;
        let later = || Self::bar_button("Later", theme::ButtonKind::Secondary, later_message());
        let whats_new = || {
            Self::bar_button(
                "What's new",
                theme::ButtonKind::Secondary,
                Message::Updates(Msg::WhatsNew),
            )
        };
        let buttons: Vec<Element<'_, Message>> = match phase {
            Phase::Idle => return None,
            Phase::Available(offer) if offer.installable() => vec![
                Self::bar_button(
                    "Update now",
                    theme::ButtonKind::Primary,
                    Message::Updates(Msg::Install),
                ),
                whats_new(),
                later(),
                close_button(),
            ],
            Phase::Available(offer) => {
                let mut buttons = Vec::new();
                if offer.kind.update_command().is_some() {
                    buttons.push(Self::bar_button(
                        "Copy command",
                        theme::ButtonKind::Secondary,
                        Message::Updates(Msg::CopyCommand),
                    ));
                }
                buttons.extend([whats_new(), later(), close_button()]);
                buttons
            }
            Phase::Working {
                work: update_card::Work::Download { .. },
                ..
            } => vec![Self::bar_button(
                "Cancel",
                theme::ButtonKind::Secondary,
                Message::Updates(Msg::Cancel),
            )],
            Phase::Working { .. } => Vec::new(),
            Phase::Installed(_) => vec![close_button()],
            Phase::Failed { offer, .. } => {
                let mut buttons = Vec::new();
                if offer.as_ref().is_some_and(Available::installable) {
                    buttons.push(Self::bar_button(
                        "Try again",
                        theme::ButtonKind::Secondary,
                        Message::Updates(Msg::Install),
                    ));
                }
                buttons.push(close_button());
                buttons
            }
        };
        let look = ui::tokens();
        let icon = match phase {
            Phase::Failed { .. } => ui::Name::Warning,
            Phase::Installed(_) => ui::Name::Check,
            _ => ui::Name::Download,
        };
        let side = theme::dim::scaled(26.0);
        let mark = container(ui::icon(icon, 16.0, look.c.accent.text))
            .width(side)
            .height(side)
            .center_x(side)
            .center_y(side)
            .style(ui::boxed(
                look.c.accent.soft,
                look.c.accent.soft,
                0.0,
                look.radius.m,
            ));
        let line = row![
            mark,
            crate::present_view::text(message)
                .size(theme::dim::font_ui())
                .width(Length::Fill)
        ]
        .spacing(theme::dim::space_m())
        .align_y(Alignment::Center);
        Some(Self::banner(crate::overlay::bar_row(line.into(), buttons)))
    }
}

fn later_message() -> Message {
    Message::Updates(Msg::Later)
}

/// The "×" at the end of the bar (the same as "Later"; it takes part in the keyboard focus).
fn close_button() -> Element<'static, Message> {
    let message = later_message();
    crate::focus::control(
        ui::icon_button(
            ui::Name::Close,
            tr("Close"),
            ui::Kind::Ghost,
            Some(message.clone()),
        ),
        crate::focus::Spec::press(Some(message)),
        theme::dim::radius_button(),
    )
}

/// Runs the update on a thread; its steps and its end come back as messages.
#[cfg(not(test))]
fn run_update(
    offer: Available,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Task<Message> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        let steps = sender.clone();
        let mut progress = move |step| {
            let _ = steps.unbounded_send(Msg::Progress(step));
        };
        let version = offer.version.clone();
        let result = updater::install_with(&offer, &mut progress, &cancel).map(|()| version);
        let _ = sender.unbounded_send(Msg::Finished(result));
    });
    Task::run(receiver, Message::Updates)
}

/// Tests never download: the update stays at its first step.
#[cfg(test)]
fn run_update(
    _offer: Available,
    _cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Task<Message> {
    Task::none()
}

/// Collects the report on a thread (it reads files and runs `--check-config`).
#[cfg(not(test))]
fn collect_report(names: report::Known) -> Task<Message> {
    Task::perform(updater::blocking(move || report::collect(names)), |parts| {
        Message::Report(report::Msg::Collected(parts.unwrap_or_default()))
    })
}

/// Tests collect nothing from the real system: the test sends the parts itself.
#[cfg(test)]
fn collect_report(_names: report::Known) -> Task<Message> {
    Task::none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::{Asset, InstallKind, RepoTool};

    fn offer(kind: InstallKind, with_asset: bool) -> Available {
        Available {
            tag: "v9.9.9".into(),
            version: "9.9.9".into(),
            kind,
            asset: with_asset.then(|| Asset {
                name: "patina_9.9.9_amd64.deb".into(),
                url: "https://example.invalid/p".into(),
                signature_url: "https://example.invalid/p.minisig".into(),
                size: Some(1_000_000),
            }),
        }
    }

    fn opened() -> &'static std::sync::Mutex<Vec<String>> {
        static OPENED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        &OPENED
    }

    fn fake_opener(url: &str) -> Result<(), String> {
        opened().lock().unwrap().push(url.to_owned());
        Ok(())
    }

    #[test]
    fn the_bar_offers_update_now_and_follows_the_users_choice() {
        let mut app = crate::test_env::app();
        assert!(app.update_banner().is_none());
        assert!(!app.bars_present());
        let deb = offer(InstallKind::Deb, true);
        let _ = app.update(Message::Updates(Msg::Found(deb.clone())));
        assert!(app.update_banner().is_some());
        assert!(app.bars_present());
        let _ = app.update(Message::Updates(Msg::Later));
        assert!(app.update_banner().is_none());
        // "Update now" from the card (its task never runs in tests): the bar shows the download.
        let _ = app.update(Message::Updates(Msg::Install));
        assert!(matches!(app.updates.phase, Phase::Working { .. }));
        assert!(app.update_banner().is_some());
        let _ = app.update(Message::Updates(Msg::Progress(updater::Progress::Verify)));
        assert!(app.update_banner().is_some() && !app.bars_present());
        let _ = app.update(Message::Updates(Msg::Finished(Ok("9.9.9".into()))));
        assert_eq!(app.updates.phase, Phase::Installed("9.9.9".into()));
        assert!(app.bars_present());
        let _ = app.update(Message::Updates(Msg::Later));
        assert!(app.update_banner().is_none());
    }

    #[test]
    fn package_manager_installs_copy_the_command() {
        let mut app = crate::test_env::app();
        let repo = offer(InstallKind::Repo(RepoTool::Apt), false);
        let _ = app.update(Message::Updates(Msg::Found(repo)));
        let _ = app.update(Message::Updates(Msg::Install));
        assert!(matches!(app.updates.phase, Phase::Available(_)));
        let _ = app.update(Message::Updates(Msg::CopyCommand));
        assert!(app.updates.copied);
        assert_eq!(
            app.present.copies.borrow().last().map(String::as_str),
            Some("sudo apt update && sudo apt install patina")
        );
    }

    #[test]
    fn whats_new_opens_the_release_notes_of_the_offer() {
        let mut app = crate::test_env::app();
        app.link_opener = fake_opener;
        let _ = app.update(Message::Updates(Msg::Found(offer(InstallKind::Deb, true))));
        let _ = app.update(Message::Updates(Msg::WhatsNew));
        assert!(opened()
            .lock()
            .unwrap()
            .iter()
            .any(|url| url == "https://github.com/chrweiss123/patina/releases/tag/v9.9.9"));
    }

    #[test]
    fn the_search_button_asks_once_and_reports_in_the_card() {
        use crate::update_card::Search;
        let mut app = crate::test_env::app();
        // Not allowed (debug builds, PATINA_NO_UPDATE=1): nothing happens. The tasks are never
        // run: no network in tests.
        let _ = app.start_update_search(false);
        assert_eq!(app.updates.search, Search::Idle);
        let _ = app.start_update_search(true);
        assert_eq!(app.updates.search, Search::Running);
        let _ = app.update(Message::Updates(Msg::Searched(Ok(None))));
        assert_eq!(app.updates.search, Search::UpToDate);
        // Opening the settings forgets the finished result.
        let _ = app.update(Message::Title(crate::titlebar::Event::OpenSettings));
        assert_eq!(app.updates.search, Search::Idle);
        let _ = app.update(Message::Updates(Msg::Searched(Err("offline".into()))));
        assert_eq!(app.updates.search, Search::Failed("offline".into()));
        // The log opens and closes (no state folder in tests: empty).
        let _ = app.update(Message::Updates(Msg::ToggleLog));
        let _ = app.update(Message::Updates(Msg::Log(vec!["a".into()])));
        assert_eq!(app.updates.log.as_deref(), Some(&["a".to_owned()][..]));
        let _ = app.update(Message::Updates(Msg::ToggleLog));
        assert_eq!(app.updates.log, None);
    }

    #[test]
    fn a_report_is_previewed_copied_and_opened_as_an_issue() {
        let mut app = crate::test_env::app();
        app.link_opener = fake_opener;
        let _ = app.update(Message::Report(report::Msg::Create));
        assert!(app.report.busy);
        // A second press while collecting does nothing.
        let _ = app.update(Message::Report(report::Msg::Create));
        let parts = report::Parts {
            version: "3.2.0".into(),
            package: "deb package".into(),
            system: "Linux".into(),
            desktop: "GNOME · Wayland".into(),
            check: "No problems found.".into(),
            log: vec!["line".into()],
        };
        let _ = app.update(Message::Report(report::Msg::Collected(parts)));
        assert!(!app.report.busy);
        let text = app.report.draft.as_ref().unwrap().text.clone();
        assert!(text.contains("No problems found."));
        let _ = app.update(Message::Report(report::Msg::Toggle(report::Part::Check)));
        let _ = app.update(Message::Report(report::Msg::Copy));
        let copied = app.present.copies.borrow().last().cloned().unwrap();
        assert!(!copied.contains("No problems found.") && copied.contains("3.2.0"));
        let _ = app.update(Message::Report(report::Msg::OpenIssue));
        assert!(matches!(app.report.status, Some(Status::Done(_))));
        assert!(opened()
            .lock()
            .unwrap()
            .iter()
            .any(|url| url.starts_with(report::ISSUE_URL) && url.contains("3.2.0")));
        // A relative path is refused before anything is written.
        let _ = app.update(Message::Report(report::Msg::Path("report.txt".into())));
        let _ = app.update(Message::Report(report::Msg::Save));
        assert!(matches!(app.report.status, Some(Status::Failed(_))));
        // No state folder in tests: the log folder cannot be opened, and says so.
        let _ = app.update(Message::Report(report::Msg::OpenLogFolder));
        assert!(matches!(app.report.status, Some(Status::Failed(_))));
        let _ = app.update(Message::Report(report::Msg::Close));
        assert!(app.report.draft.is_none() && app.report.status.is_none());
    }

    #[test]
    fn every_text_has_a_german_translation() {
        crate::i18n::tests::assert_translated(include_str!("help_app.rs"));
        for label in [
            "Later",
            "What's new",
            "Update now",
            "Copy command",
            "Cancel",
            "Try again",
        ] {
            assert!(crate::i18n::tests::has_german(label), "{label}");
        }
    }
}
