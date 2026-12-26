// SPDX-License-Identifier: GPL-3.0-or-later
//! Robustness in the running application: the restore offer after a crash (see `recovery.rs`),
//! the notice about the renderer (see `render_mode.rs`), and the limit of panes (see
//! `session::pane_limit`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::widget::text;
use iced::{Element, Length, Task};

use crate::i18n::{fill, tr};
use crate::{overlay, recovery, render_mode, session, session_state, theme, App, Message};

/// The buttons of the restore offer.
#[derive(Clone, Debug)]
pub enum Msg {
    Restore,
    Dismiss,
}

/// How long the first picture must have been on screen before the run marker says so.
const DRAWN_AFTER: Duration = Duration::from_secs(3);

/// The app's part of crash recovery and the renderer notice.
pub(crate) struct State {
    /// This process owns the session and keeps the run marker (only `App::new`, never in tests
    /// unless they ask for it): the crash-recovery snapshot is written while restore is off.
    pub enabled: bool,
    /// The session of the last run, offered after it ended uncleanly.
    pub offer: Option<recovery::Offer>,
    /// Whether the session that `last_saved` holds was written with restore on (`session.json`)
    /// or off (`recovery.json`).
    saved_with_restore: Option<bool>,
    /// The renderer was looked at (logged, maybe a notice).
    render_seen: bool,
    /// The run marker says the first picture was drawn.
    drawn_marked: bool,
    started: Instant,
}

impl Default for State {
    fn default() -> Self {
        Self {
            enabled: false,
            offer: None,
            saved_with_restore: None,
            render_seen: false,
            drawn_marked: false,
            started: Instant::now(),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: the pane limit instead of the one from the open file limit.
    pub(crate) static PANE_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The most panes of all windows together (from the open file limit, read each time: it can
/// change, and the stress scenario `pane_limit` lowers it).
fn pane_limit() -> usize {
    forced_pane_limit().unwrap_or_else(|| session::pane_limit(session::soft_fd_limit()))
}

#[cfg(test)]
fn forced_pane_limit() -> Option<usize> {
    PANE_LIMIT.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn forced_pane_limit() -> Option<usize> {
    None
}

impl App {
    /// The session owner at its start (`App::new`): writes the run marker and, when the last
    /// run ended uncleanly and its session did not come back by itself, keeps the offer.
    pub(crate) fn begin_recovery(&mut self) {
        let Some(file) = self.state_file.clone() else {
            return;
        };
        let Some(dir) = file.parent() else {
            return;
        };
        self.recovery.enabled = true;
        let previous = recovery::begin(dir, crate::clock::now_secs());
        self.recovery.offer = recovery::offer(
            previous.is_some(),
            &file,
            self.settings.general.restore_session,
            self.last_saved.is_some(),
            session_state::load,
        );
        if previous.is_some() {
            log::info!(
                "start: the last run did not end cleanly{}",
                if self.recovery.offer.is_some() {
                    "; offering its session"
                } else {
                    ""
                }
            );
        }
    }

    /// Where `save_session` writes: `session.json` (`file`) with restore on, `recovery.json`
    /// beside it while restore is off and crash recovery runs, else nowhere. Nothing while the
    /// restore offer still waits for an answer and was read from that file: a second crash
    /// before the answer keeps the offered state.
    pub(crate) fn session_target(&mut self, file: PathBuf) -> Option<PathBuf> {
        let restore = self.settings.general.restore_session;
        let target = if restore {
            file
        } else if self.recovery.enabled {
            recovery::recovery_file(&file)
        } else {
            return None;
        };
        // After a switch the other file holds an older state: write afresh.
        if self
            .recovery
            .saved_with_restore
            .is_some_and(|before| before != restore)
        {
            self.last_saved = None;
        }
        self.recovery.saved_with_restore = Some(restore);
        if self
            .recovery
            .offer
            .as_ref()
            .is_some_and(|offer| offer.source == target)
        {
            return None;
        }
        Some(target)
    }

    /// Housekeeping: once the first picture has been drawn and Patina has run for a few
    /// seconds, the run marker says so.
    pub(crate) fn recovery_housekeeping(&mut self) {
        if self.recovery.enabled
            && !self.recovery.drawn_marked
            && render_mode::observed().is_some()
            && self.recovery.started.elapsed() >= DRAWN_AFTER
        {
            recovery::mark_drawn();
            self.recovery.drawn_marked = true;
        }
    }

    /// After every message until the first picture: which renderer draws goes into the log,
    /// and a notice says when software draws without being asked for, or after a start that
    /// drew nothing.
    pub(crate) fn render_check(&mut self) {
        if self.recovery.render_seen {
            return;
        }
        let Some(observed) = render_mode::observed() else {
            return;
        };
        self.recovery.render_seen = true;
        // Tests never choose (see `render_mode::apply`).
        let Some(choice) = render_mode::choice() else {
            return;
        };
        log::info!("renderer: {}", render_mode::describe(choice, observed));
        if let Some(notice) = render_mode::notice(choice, Some(observed)) {
            self.add_notice(notice);
        }
    }

    /// The restore offer under the title bar, while there is one.
    pub(crate) fn recovery_banner(&self) -> Option<Element<'_, Message>> {
        self.recovery.offer.as_ref()?;
        let message = text(tr("Patina was not closed properly last time. Restore the tabs and panes of that session? Host panes come back disconnected."))
            .size(theme::dim::font_ui())
            .width(Length::Fill);
        let buttons = vec![
            Self::bar_button(
                "Restore",
                theme::ButtonKind::Primary,
                Message::Recovery(Msg::Restore),
            ),
            Self::bar_button(
                "Dismiss",
                theme::ButtonKind::Secondary,
                Message::Recovery(Msg::Dismiss),
            ),
        ];
        Some(Self::banner(overlay::bar_row(message.into(), buttons)))
    }

    pub(crate) fn recovery_message(&mut self, message: Msg) -> Task<Message> {
        let Some(offer) = self.recovery.offer.take() else {
            return Task::none();
        };
        match message {
            Msg::Dismiss => Task::none(),
            // Like opening a layout: after the tabs there are, host panes disconnected, the
            // tabs of other windows in windows of their own. The fresh start tab stays.
            Msg::Restore => {
                let Some((first, restored)) = self.append_snapshot(&offer.snapshot) else {
                    self.add_notice(
                        tr("The last session could not be restored: none of its panes started.")
                            .to_owned(),
                    );
                    return Task::none();
                };
                log::info!("the last session was restored: {} tab(s)", restored.len());
                let windows = self.restore_windows(first, &restored, &offer.snapshot);
                self.pinned_first();
                self.select_tab(self.w.active);
                windows
            }
        }
    }

    /// Panes of all windows.
    pub(crate) fn pane_count(&self) -> usize {
        self.windows()
            .flat_map(|win| &win.tabs)
            .map(|tab| tab.panes.len())
            .sum()
    }

    /// Whether no further pane may start: then a notice says so (once while it is shown).
    pub(crate) fn pane_limit_reached(&mut self) -> bool {
        let count = self.pane_count();
        if count < pane_limit() {
            return false;
        }
        log::warn!("pane limit reached: {count} panes");
        self.add_notice(fill(
            tr("There are already {count} panes, the most possible here."),
            &[("count", &count.to_string())],
        ));
        true
    }

    /// A shell did not start: a notice with the system's reason (an error text, no paths).
    pub(crate) fn shell_start_failed(&mut self, err: &std::io::Error) {
        log::warn!("a new shell could not be started ({:?})", err.kind());
        self.add_notice(fill(
            tr("A new shell could not be started ({reason})."),
            &[("reason", &err.to_string())],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::keymap::Action;
    use crate::session_state::{Layout, Snapshot, TabOptions, TabSnap};
    use crate::test_dir::TempDir;

    fn settings(restore: bool) -> config::Settings {
        let mut settings = config::Settings::default();
        settings.general.check_updates = false;
        settings.general.restore_session = restore;
        settings
    }

    fn snapshot(cwd: &str) -> Snapshot {
        Snapshot::new(
            0,
            vec![TabSnap {
                title: None,
                focus: 0,
                layout: Layout::Pane {
                    cwd: Some(cwd.to_owned()),
                    name: Some("from the crash".to_owned()),
                    launch: None,
                    excluded: false,
                    profile: None,
                },
                group: None,
                options: TabOptions::default(),
            }],
        )
    }

    fn pane_name(snapshot: &Snapshot) -> Option<&str> {
        match &snapshot.tabs.first()?.layout {
            Layout::Pane { name, .. } => name.as_deref(),
            Layout::Split { .. } => None,
        }
    }

    /// An app with crash recovery on (as `App::new` makes it for the session owner, without
    /// the marker) and a session file in a temporary folder.
    fn owner_app(restore: bool, dir: &TempDir) -> (App, PathBuf) {
        let file = dir.join("session.json");
        let (mut app, _) = App::with_settings(
            Some(crate::test_env::shell()),
            Some(file.clone()),
            settings(restore),
        );
        app.recovery.enabled = true;
        (app, file)
    }

    #[test]
    fn with_restore_off_the_state_goes_to_recovery_json() {
        let dir = TempDir::new();
        let (mut app, file) = owner_app(false, &dir);
        app.save_session();
        assert!(!file.exists());
        let recovery = recovery::recovery_file(&file);
        assert_eq!(session_state::load(&recovery).unwrap().tabs.len(), 1);
        // Without crash recovery (a second Patina, tests): nothing at all, as before.
        let other = TempDir::new();
        let (mut plain, file) = owner_app(false, &other);
        plain.recovery.enabled = false;
        plain.save_session();
        assert!(!file.exists() && !recovery::recovery_file(&file).exists());
    }

    #[test]
    fn switching_restore_writes_the_other_file_afresh() {
        let dir = TempDir::new();
        let (mut app, file) = owner_app(false, &dir);
        app.save_session();
        app.settings.general.restore_session = true;
        app.save_session();
        assert_eq!(session_state::load(&file).unwrap().tabs.len(), 1);
    }

    #[test]
    fn a_waiting_offer_is_not_overwritten_and_restore_brings_its_tabs() {
        let dir = TempDir::new();
        let (mut app, file) = owner_app(false, &dir);
        let recovery = recovery::recovery_file(&file);
        let cwd = dir.path().to_string_lossy().into_owned();
        session_state::save(&recovery, &snapshot(&cwd)).unwrap();
        app.recovery.offer = recovery::offer(true, &file, false, false, session_state::load);
        assert!(app.recovery.offer.is_some());
        assert!(app.bars_present() && app.recovery_banner().is_some());
        // The housekeeping leaves the offered state alone.
        let _ = app.update(Message::Housekeeping);
        let kept = session_state::load(&recovery).unwrap();
        assert_eq!(pane_name(&kept), Some("from the crash"));
        let tabs = app.w.tabs.len();
        let _ = app.update(Message::Recovery(Msg::Restore));
        assert!(app.recovery.offer.is_none() && app.recovery_banner().is_none());
        assert_eq!(app.w.tabs.len(), tabs + 1);
        let restored = app.w.tabs.last().unwrap();
        let pane = restored.panes.iter().next().unwrap().1;
        assert_eq!(pane.name.as_deref(), Some("from the crash"));
        // From now on the current state is saved again.
        app.save_session();
        assert_eq!(session_state::load(&recovery).unwrap().tabs.len(), tabs + 1);
    }

    #[test]
    fn dismiss_drops_the_offer_and_quit_saves_the_current_state() {
        let dir = TempDir::new();
        let (mut app, file) = owner_app(true, &dir);
        session_state::save(&file, &snapshot("/")).unwrap();
        app.recovery.offer = recovery::offer(true, &file, true, false, session_state::load);
        assert!(app.recovery.offer.is_some());
        let _ = app.update(Message::Recovery(Msg::Dismiss));
        assert!(app.recovery.offer.is_none());
        // A second answer does nothing.
        let _ = app.update(Message::Recovery(Msg::Restore));
        // Quitting while an offer waits writes the current state (one fresh tab).
        app.recovery.offer = recovery::offer(true, &file, true, false, session_state::load);
        let _ = app.quit();
        assert!(app.recovery.offer.is_none());
        let saved = session_state::load(&file).unwrap();
        assert_eq!(pane_name(&saved), None);
    }

    #[test]
    fn the_pane_limit_refuses_further_panes_with_one_notice() {
        let (mut app, _) =
            App::with_settings(Some(crate::test_env::shell()), None, settings(false));
        PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let _ = app.run_action(Action::SplitBeside);
        assert_eq!(app.pane_count(), 2);
        let _ = app.run_action(Action::SplitBeside);
        let _ = app.run_action(Action::NewTab);
        PANE_LIMIT.with(|limit| limit.set(None));
        assert_eq!(app.pane_count(), 2);
        let text = "There are already 2 panes, the most possible here.";
        assert_eq!(
            app.notices.iter().filter(|notice| *notice == text).count(),
            1
        );
    }

    #[test]
    fn a_failed_shell_start_says_why() {
        let (mut app, _) =
            App::with_settings(Some(crate::test_env::shell()), None, settings(false));
        app.shell_start_failed(&std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("A new shell could not be started (")));
    }
}
