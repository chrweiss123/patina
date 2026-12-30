// SPDX-License-Identifier: GPL-3.0-or-later
//! Robustness in the running application: the restore offer after a crash (see `recovery.rs`),
//! the notice about the renderer (see `render_mode.rs`), and the limit of panes (see
//! `session::pane_limit`).

use crate::present_view::text;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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

/// Panes that are built but in no tab yet (a group or a restored tab while it is built): they
/// count against the limits as if they were placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Unplaced {
    /// With a process (a PTY).
    live: usize,
    /// Without one (disconnected host panes).
    idle: usize,
}

/// What a pane start asks the limits for (see `App::pane_limit_reached`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    /// A new pane with a process.
    New,
    /// A new pane without a process (a disconnected host pane): only [`session::MAX_PANES`].
    Idle,
    /// A process for a pane that is there already (a connect, a restarted shell); `old_live`:
    /// its old session had one, which goes.
    InPlace { old_live: bool },
}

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
    /// A session file that is not written in this run: a restore of it was cut and it could
    /// not be backed up first (see `keep_cut_session`).
    held: Option<PathBuf>,
    /// Panes being built (see [`Unplaced`]).
    pub unplaced: Unplaced,
    /// The next pane start replaces a pane in place (`restart_shell`): `Some(old_live)`.
    pub replacing: Option<bool>,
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
            held: None,
            unplaced: Unplaced::default(),
            replacing: None,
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
        let (previous, written) = recovery::begin(dir, crate::clock::now_secs());
        // Without a marker nothing would remove `recovery.json` at the end: no snapshot then.
        self.recovery.enabled = written;
        self.recovery.offer = recovery::offer(
            previous.is_some(),
            &file,
            self.settings.general.restore_session,
            self.last_saved.is_some(),
            session_state::load,
        );
        // The kept shells came back from the session service: nothing to offer.
        if self.persist.reattached {
            self.recovery.offer = None;
        }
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
            || self.recovery.held.as_ref() == Some(&target)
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
                    // Its file must not be overwritten by the next save either.
                    self.keep_cut_session(self.w.tabs.len(), &offer.snapshot, &offer.source);
                    return Task::none();
                };
                log::info!("the last session was restored: {} tab(s)", restored.len());
                self.keep_cut_session(first, &offer.snapshot, &offer.source);
                let windows = self.restore_windows(first, &restored, &offer.snapshot);
                self.pinned_first();
                self.select_tab(self.w.active);
                windows
            }
        }
    }

    /// Panes of all windows, with and without a process, and the ones being built (at most
    /// [`session::MAX_PANES`]).
    pub(crate) fn pane_count(&self) -> usize {
        let placed: usize = self
            .windows()
            .flat_map(|win| &win.tabs)
            .map(|tab| tab.panes.len())
            .sum();
        placed + self.recovery.unplaced.live + self.recovery.unplaced.idle
    }

    /// Panes with a process (a PTY and its file descriptors, at most `pane_limit()`): in the
    /// tabs, the hidden consoles of tunnels, and the ones being built. Disconnected host panes
    /// hold none.
    pub(crate) fn live_pane_count(&self) -> usize {
        let placed = self
            .windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter())
            .filter(|(_, pane)| pane.session.has_process())
            .count();
        placed + self.tunnels.parked_live() + self.recovery.unplaced.live
    }

    /// Whether no further pane with a process may start (`start_pane`, a tunnel): then a
    /// notice says so (once while it is shown). A pane that replaces another one in place
    /// (`recovery.replacing`, a restarted shell) needs no extra slot.
    pub(crate) fn pane_limit_reached(&mut self) -> bool {
        let start = match self.recovery.replacing {
            Some(old_live) => Start::InPlace { old_live },
            None => Start::New,
        };
        self.limit_refuses(start)
    }

    /// Whether no further disconnected host pane may be made (only [`session::MAX_PANES`]).
    pub(crate) fn idle_pane_limit_reached(&mut self) -> bool {
        self.limit_refuses(Start::Idle)
    }

    /// Whether the pane `id`, which is there already, may not get a process (a connect or
    /// reconnect); `old_live`: its current session has one, which the new one replaces.
    pub(crate) fn connect_limit_reached(&mut self, old_live: bool) -> bool {
        self.limit_refuses(Start::InPlace { old_live })
    }

    fn limit_refuses(&mut self, start: Start) -> bool {
        let (live, total) = (self.live_pane_count(), self.pane_count());
        let count = match start {
            Start::New if total >= session::MAX_PANES => total,
            Start::New if live >= pane_limit() => live,
            Start::Idle if total >= session::MAX_PANES => total,
            Start::InPlace { old_live }
                if live.saturating_sub(usize::from(old_live)) >= pane_limit() =>
            {
                live.saturating_sub(usize::from(old_live))
            }
            _ => return false,
        };
        log::warn!("pane limit reached: {count} panes");
        self.add_notice(fill(
            tr("There are already {count} panes, the most possible here."),
            &[("count", &count.to_string())],
        ));
        true
    }

    /// `pane` was built for a tab that is not placed yet: it counts from now on (until
    /// `recovery.unplaced` is set back once the tab is placed or dropped).
    pub(crate) fn count_unplaced(&mut self, pane: &crate::Pane) {
        if pane.session.has_process() {
            self.recovery.unplaced.live += 1;
        } else {
            self.recovery.unplaced.idle += 1;
        }
    }

    /// After the session file `source` was restored from `snapshot` into the tabs from `first`
    /// on: when not every pane came back (the pane limit, a shell that did not start), the
    /// file is copied to `<file>.bak` before a save can overwrite it, with a notice. When that
    /// cannot be done, the file is not written in this run. Only for `session.json` (the
    /// crash-recovery snapshot is only kept while Patina runs).
    pub(crate) fn keep_cut_session(
        &mut self,
        first: usize,
        snapshot: &session_state::Snapshot,
        source: &std::path::Path,
    ) {
        if self.state_file.as_deref() != Some(source) {
            return;
        }
        let saved: usize = snapshot.tabs.iter().map(|tab| tab.leaf_count()).sum();
        let placed: usize = self
            .w
            .tabs
            .get(first..)
            .unwrap_or_default()
            .iter()
            .map(|tab| tab.panes.len())
            .sum();
        if placed >= saved {
            return;
        }
        log::warn!("session: {placed} of {saved} panes restored; keeping a copy of the file");
        let backup = crate::config::backup_path(source);
        let path = backup.display().to_string();
        match session_state::back_up(source, &backup) {
            Ok(()) => self.add_notice(fill(
                tr("Not every pane of the last session could start; the session file was copied to {path} first."),
                &[("path", &path)],
            )),
            Err(err) => {
                log::warn!("session: no copy ({:?}); the file is kept as it is", err.kind());
                self.recovery.held = Some(source.to_path_buf());
                self.add_notice(fill(
                    tr("Not every pane of the last session could start, and the session file could not be copied to {path}. It is not changed while Patina runs."),
                    &[("path", &path)],
                ));
            }
        }
    }

    /// A shell did not start: a notice with the system's reason (an error text, no paths).
    pub(crate) fn shell_start_failed(&mut self, err: &std::io::Error) {
        log::warn!("a new shell could not be started ({:?})", err.kind());
        self.add_notice(fill(
            tr("A new shell could not be started: {reason}"),
            &[("reason", &err.to_string())],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::keymap::Action;
    use crate::session_state::testing::Layout;
    use crate::session_state::{Snapshot, TabOptions, TabSnap};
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
                page: crate::session_state::testing::page(
                    Layout::Pane {
                        cwd: Some(cwd.to_owned()),
                        name: Some("from the crash".to_owned()),
                        launch: None,
                        excluded: false,
                        profile: None,
                        agent: None,
                        plugin_view: None,
                    },
                    0,
                ),
                group: None,
                options: TabOptions::default(),
            }],
        )
    }

    fn pane_name(snapshot: &Snapshot) -> Option<String> {
        match crate::session_state::testing::tree(snapshot.tabs.first()?) {
            Layout::Pane { name, .. } => name,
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
    fn without_a_run_marker_no_recovery_snapshot_is_kept() {
        // Something that is not a file in place of the marker: it cannot be written, so
        // nothing would remove `recovery.json` at the end either.
        let dir = TempDir::new();
        std::fs::create_dir(dir.join(recovery::MARKER)).unwrap();
        let (mut app, file) = owner_app(false, &dir);
        app.recovery.enabled = false;
        app.begin_recovery();
        assert!(!app.recovery.enabled);
        app.save_session();
        assert!(!recovery::recovery_file(&file).exists());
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
        assert_eq!(pane_name(&kept), Some("from the crash".to_owned()));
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

    /// Host launches start `sh -c "read line"` instead of ssh.
    fn no_ssh(app: &mut App) {
        app.launch_program = Some(crate::session::Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), "read line".to_owned()],
        ));
    }

    fn limit_notices(app: &App, count: usize) -> usize {
        let text = format!("There are already {count} panes, the most possible here.");
        app.notices.iter().filter(|notice| **notice == text).count()
    }

    /// A shell pane in `cwd`, or a host pane of `host`.
    fn leaf(cwd: &str, host: Option<&str>) -> Layout {
        Layout::Pane {
            cwd: host.is_none().then(|| cwd.to_owned()),
            name: None,
            launch: host.and_then(|host| {
                session_state::LaunchSnap::new(host, None, crate::hosts::Connect::Ssh)
            }),
            excluded: false,
            profile: None,
            agent: None,
            plugin_view: None,
        }
    }

    /// A tab of `leaves` side by side.
    fn tab_of(leaves: Vec<Layout>) -> TabSnap {
        let layout = leaves
            .into_iter()
            .reduce(|a, b| Layout::Split {
                axis: session_state::testing::SplitAxis::Vertical,
                ratio: 0.5,
                a: Box::new(a),
                b: Box::new(b),
            })
            .unwrap();
        TabSnap {
            title: None,
            page: crate::session_state::testing::page(layout, 0),
            group: None,
            options: TabOptions::default(),
        }
    }

    #[test]
    fn a_group_opens_only_as_far_as_the_pane_limit() {
        let mut app = crate::test_env::app();
        no_ssh(&mut app);
        let hosts = (1..=5)
            .map(|n| crate::hosts::Host {
                name: format!("web{n}"),
                user: None,
                source: crate::hosts::SourceId::History,
                connect: crate::hosts::Connect::Ssh,
            })
            .collect();
        PANE_LIMIT.with(|limit| limit.set(Some(3)));
        let _ = app.open_hosts("g".to_owned(), hosts, None);
        PANE_LIMIT.with(|limit| limit.set(None));
        // The first pane and two members.
        assert_eq!((app.pane_count(), app.live_pane_count()), (3, 3));
        assert_eq!(limit_notices(&app, 3), 1);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice == "Could not start 3 of 5 panes."));
    }

    #[test]
    fn a_restored_tab_opens_only_as_far_as_the_pane_limit() {
        let dir = TempDir::new();
        let cwd = dir.path().to_string_lossy().into_owned();
        // One tab of five shells, beside the first pane: one more fits.
        let (mut app, _) =
            App::with_settings(Some(crate::test_env::shell()), None, settings(false));
        PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let _ = app.append_snapshot(&Snapshot::new(0, vec![tab_of(vec![leaf(&cwd, None); 5])]));
        assert_eq!(app.pane_count(), 2);
        assert_eq!(limit_notices(&app, 2), 1);
        // Two tabs of two: the second one does not fit any more.
        let (mut app, _) =
            App::with_settings(Some(crate::test_env::shell()), None, settings(false));
        PANE_LIMIT.with(|limit| limit.set(Some(3)));
        let two = tab_of(vec![leaf(&cwd, None); 2]);
        let _ = app.append_snapshot(&Snapshot::new(0, vec![two.clone(), two]));
        PANE_LIMIT.with(|limit| limit.set(None));
        assert_eq!(app.pane_count(), 3);
        assert_eq!(app.w.tabs.len(), 2);
    }

    #[test]
    fn disconnected_host_panes_do_not_count_until_they_connect() {
        let dir = TempDir::new();
        let cwd = dir.path().to_string_lossy().into_owned();
        let (mut app, _) =
            App::with_settings(Some(crate::test_env::shell()), None, settings(false));
        no_ssh(&mut app);
        PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let hosts: Vec<TabSnap> = ["web1", "web2", "web3"]
            .into_iter()
            .map(|host| tab_of(vec![leaf(&cwd, Some(host))]))
            .collect();
        let _ = app.append_snapshot(&Snapshot::new(0, hosts));
        // All three come back, disconnected: they hold no PTY.
        assert_eq!((app.pane_count(), app.live_pane_count()), (4, 1));
        assert_eq!(limit_notices(&app, 2), 0);
        let ids: Vec<crate::session::PaneId> = app
            .w
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter())
            .filter(|(_, pane)| pane.launch.is_some())
            .map(|(_, pane)| pane.id)
            .collect();
        assert_eq!(ids.len(), 3);
        // Connecting one fills the limit; the next one is refused and stays disconnected.
        let _ = app.connect_pane(ids[0]);
        let _ = app.connect_pane(ids[1]);
        PANE_LIMIT.with(|limit| limit.set(None));
        let status = |id| app.pane_by_id(id).unwrap().status;
        assert_eq!(status(ids[0]), crate::connection::Status::Running);
        assert_eq!(status(ids[1]), crate::connection::Status::Disconnected);
        assert!(!app.pane_by_id(ids[1]).unwrap().session.has_process());
        assert_eq!(limit_notices(&app, 2), 1);
    }

    #[test]
    fn a_cut_restore_keeps_a_copy_of_the_session_file() {
        let dir = TempDir::new();
        let cwd = dir.path().to_string_lossy().into_owned();
        let file = dir.join("session.json");
        let three = Snapshot::new(0, vec![tab_of(vec![leaf(&cwd, None)]); 3]);
        session_state::save(&file, &three).unwrap();
        let full = std::fs::read(&file).unwrap();
        PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let (mut app, _) = App::with_settings(
            Some(crate::test_env::shell()),
            Some(file.clone()),
            settings(true),
        );
        PANE_LIMIT.with(|limit| limit.set(None));
        assert_eq!(app.w.tabs.len(), 2);
        let backup = crate::config::backup_path(&file);
        assert_eq!(std::fs::read(&backup).unwrap(), full);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("Not every pane of the last session could start;")));
        // The save that follows writes what runs; the copy keeps all three tabs.
        app.save_session();
        assert_eq!(session_state::load(&file).unwrap().tabs.len(), 2);
        assert_eq!(session_state::load(&backup).unwrap().tabs.len(), 3);
        // Cut again while the copy holds something else: the copy stays and so does the file.
        let other = Snapshot::new(0, vec![tab_of(vec![leaf("/", None)]); 3]);
        session_state::save(&file, &other).unwrap();
        let kept = std::fs::read(&file).unwrap();
        PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let (mut app, _) = App::with_settings(
            Some(crate::test_env::shell()),
            Some(file.clone()),
            settings(true),
        );
        PANE_LIMIT.with(|limit| limit.set(None));
        assert_eq!(app.w.tabs.len(), 2);
        app.new_tab();
        app.save_session();
        assert_eq!(std::fs::read(&file).unwrap(), kept);
        assert_eq!(std::fs::read(&backup).unwrap(), full);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.ends_with("It is not changed while Patina runs.")));
        // A restore that brings everything back keeps no copy.
        let fresh = TempDir::new();
        let file = fresh.join("session.json");
        session_state::save(&file, &three).unwrap();
        let (_app, _) = App::with_settings(
            Some(crate::test_env::shell()),
            Some(file.clone()),
            settings(true),
        );
        assert!(!crate::config::backup_path(&file).exists());
    }

    #[test]
    fn a_failed_shell_start_says_why() {
        let (mut app, _) =
            App::with_settings(Some(crate::test_env::shell()), None, settings(false));
        app.shell_start_failed(&std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("A new shell could not be started: ")));
    }
}
