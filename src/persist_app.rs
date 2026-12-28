// SPDX-License-Identifier: GPL-3.0-or-later
//! Persistent sessions in the window: new shells run in the session service
//! (`persist_daemon.rs`) when the setting is on; closing Patina asks whether they keep
//! running; the next start brings them back with their windows, tabs and splits.
//!
//! The service keeps the layout for the window: a session snapshot (`session_state.rs`) plus,
//! per tab and leaf, the id of the shell it holds. The ids never reach `session.json`, the
//! layouts or copies of tabs: they exist only in the service's memory and here.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::pane_grid;
use iced::Task;
use serde::{Deserialize, Serialize};

use crate::i18n::{count_text, tr};
use crate::persist_client::{Link, LinkError, Release};
use crate::persist_proto::Refusal;
use crate::session::{GridSize, Session};
use crate::session_state::{self, PaneSnap, Snapshot};
use crate::{
    cell_pixels, connection, editor_app, guard, panename, policy, windows, App, Message, Pane, Tab,
};

/// The answer to "Keep your shells running?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Keep,
    End,
}

/// Errors in a row after which the link to the service is given up (made again on demand).
const PUSH_ERRORS: u32 = 3;

/// What the window knows of the session service.
#[derive(Default)]
pub(crate) struct State {
    /// The control connection, once a shell is held or kept shells came back.
    pub(crate) link: Option<Arc<Link>>,
    /// The socket of the service (`None`: no runtime folder; tests set their own).
    pub(crate) path: Option<PathBuf>,
    /// The answer of the close question, for the `quit` that follows it.
    pub(crate) answer: Option<Answer>,
    /// The layout last given to the service.
    pushed: Option<Vec<u8>>,
    /// While the kept shells come back at the start: those not attached yet.
    live: HashSet<u64>,
    /// While the kept shells come back: the shell of each leaf of each tab of the layout.
    held_map: Option<HeldMap>,
    /// While the kept shells come back: those that use a shared ssh connection.
    shared: HashSet<u64>,
    /// The shell the next restored leaf attaches to (set by `restore_tabs`).
    pub(crate) next: Option<u64>,
    /// The kept shells came back at this start (no restore offer then).
    pub(crate) reattached: bool,
    /// Kept shells that got no pane at this start (the pane limit): they end with "End all"
    /// like the ones shown, or come back at the next start.
    unshown: Vec<u64>,
    /// The service could not be reached: new shells are local for the rest of the run.
    gave_up: bool,
    failed_notice: bool,
    version_notice: bool,
    push_errors: u32,
}

impl State {
    pub(crate) fn at(path: Option<PathBuf>) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    /// The shell of leaf `leaf` of tab `tab` of the layout that comes back now.
    pub(crate) fn held_at(&self, tab: usize, leaf: usize) -> Option<u64> {
        *self.held_map.as_ref()?.get(tab)?.get(leaf)?
    }
}

/// Per tab, per leaf (depth first): the id of the held shell.
type HeldMap = Vec<Vec<Option<u64>>>;

/// What the window gives the service to keep: the layout, and the shell of every leaf.
#[derive(Serialize, Deserialize)]
struct Kept {
    snapshot: Snapshot,
    /// Per tab of `snapshot`.
    held: HeldMap,
    /// The held shells that are ssh connections started with Patina's shared connection
    /// options (see `sshmux.rs`).
    #[serde(default)]
    shared: Vec<u64>,
    /// Per tab of `snapshot`: the names of the layouts it was opened from or saved as (the
    /// start layout's tabs stay out of the session file, see `App::save_session`).
    #[serde(default)]
    layouts: Vec<Vec<String>>,
}

/// What comes back of a kept layout (see `Kept::checked`).
struct Checked {
    snapshot: Snapshot,
    held: Option<HeldMap>,
    shared: Vec<u64>,
    /// Per tab of `snapshot` (empty when they do not fit it).
    layouts: Vec<Vec<String>>,
}

impl Kept {
    /// The layout as the session file would give it, and the ids only if they fit it.
    fn checked(self) -> Option<Checked> {
        let Kept {
            snapshot,
            held,
            shared,
            layouts,
        } = self;
        let clean = session_state::sanitize(snapshot.clone())?;
        // Anything cut or changed: the leaves no longer match their ids (the shells then come
        // back as tabs of their own).
        let fits = clean == snapshot
            && held.len() == clean.tabs.len()
            && clean
                .tabs
                .iter()
                .zip(&held)
                .all(|(tab, ids)| tab.layout.leaf_count() == ids.len());
        let layouts = if fits && layouts.len() == clean.tabs.len() {
            layouts
        } else {
            Vec::new()
        };
        Some(Checked {
            snapshot: clean,
            held: fits.then_some(held),
            shared,
            layouts,
        })
    }
}

/// Per held shell of a kept layout (`Link::layout`): the name of its pane (else of its tab) and
/// the host the pane was connected to, as far as the window gave them.
pub(crate) fn kept_labels(json: &[u8]) -> HashMap<u64, (String, String)> {
    fn leaves<'a>(layout: &'a session_state::Layout, out: &mut Vec<&'a session_state::Layout>) {
        match layout {
            session_state::Layout::Split { a, b, .. } => {
                leaves(a, out);
                leaves(b, out);
            }
            pane => out.push(pane),
        }
    }
    let Some(Checked {
        snapshot,
        held: Some(held),
        ..
    }) = serde_json::from_slice::<Kept>(json)
        .ok()
        .and_then(Kept::checked)
    else {
        return HashMap::new();
    };
    let mut labels = HashMap::new();
    for (tab, ids) in snapshot.tabs.iter().zip(&held) {
        let mut panes = Vec::new();
        leaves(&tab.layout, &mut panes);
        for (pane, id) in panes.into_iter().zip(ids) {
            let (Some(id), session_state::Layout::Pane { name, launch, .. }) = (id, pane) else {
                continue;
            };
            let name = name.clone().or_else(|| tab.options.name.clone());
            let host = launch.as_ref().map(|l| l.host().to_owned());
            labels.insert(*id, (name.unwrap_or_default(), host.unwrap_or_default()));
        }
    }
    labels
}

/// The socket at the start: the one in the runtime folder; in tests the one a test chose.
pub(crate) fn socket_at_start() -> Option<PathBuf> {
    #[cfg(test)]
    {
        tests::SOCKET.with(|socket| socket.borrow().clone())
    }
    #[cfg(not(test))]
    {
        crate::persist_client::socket_path()
    }
}

impl App {
    /// Whether this Patina may keep shells: it owns the session, the policy allows it and
    /// there is a runtime folder.
    pub(crate) fn persist_allowed(&self) -> bool {
        self.state_file.is_some()
            && policy::current().persistent_sessions_allowed()
            && self.persist.path.is_some()
    }

    /// Whether new shells are held (the setting is on too).
    pub(crate) fn persist_wanted(&self) -> bool {
        self.persist_allowed() && self.settings.general.persistent_sessions
    }

    /// The link to the service for a new shell, made (and the service started) if needed.
    /// `None`: the shell runs in this window only.
    pub(crate) fn persist_link(&mut self) -> Option<Arc<Link>> {
        if !self.persist_wanted() || self.persist.gave_up {
            return None;
        }
        if let Some(link) = &self.persist.link {
            return Some(Arc::clone(link));
        }
        let path = self.persist.path.clone()?;
        match Link::connect_or_start(&path) {
            Ok(link) => {
                let link = Arc::new(link);
                self.persist.link = Some(Arc::clone(&link));
                Some(link)
            }
            Err(err) => {
                log::warn!(
                    "session service: not reachable ({}); shells run in the window",
                    err.kind()
                );
                self.persist.gave_up = true;
                self.persist_link_failed(&err);
                None
            }
        }
    }

    /// A held shell could not start: the pane gets a local one. The link is made again for
    /// the next shell (the service may have ended).
    pub(crate) fn persist_start_failed(&mut self, err: &io::Error) {
        log::warn!(
            "session service: a shell could not start there ({:?}); a local shell is used",
            err.kind()
        );
        self.persist.link = None;
        self.persist.pushed = None;
        if !self.persist.failed_notice {
            self.persist.failed_notice = true;
            self.add_notice(tr("The background service for kept shells could not be started; new shells run in this window only.").to_owned());
        }
    }

    fn persist_link_failed(&mut self, err: &LinkError) {
        if matches!(
            err,
            LinkError::Version | LinkError::Refused(Refusal::Version)
        ) {
            if !self.persist.version_notice {
                self.persist.version_notice = true;
                self.add_notice(tr("Shells kept by another Patina version are still running in the background; they end when you log out.").to_owned());
            }
        } else if !self.persist.failed_notice {
            self.persist.failed_notice = true;
            self.add_notice(tr("The background service for kept shells could not be started; new shells run in this window only.").to_owned());
        }
    }

    /// Every pane of every window (hidden ones too).
    pub(crate) fn all_panes(&self) -> impl Iterator<Item = &Pane> {
        self.windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
    }

    /// Whether closing Patina asks "Keep your shells running?" first.
    pub(crate) fn persist_asks(&self) -> bool {
        self.persist_wanted()
            && self.persist.answer.is_none()
            && (!self.persist.unshown.is_empty()
                || self
                    .all_panes()
                    .any(|pane| pane.session.held_id().is_some()))
    }

    /// Ended on a signal: nobody can be asked, kept shells keep running when the setting is
    /// on (the service ends with the login).
    pub(crate) fn persist_keep_on_signal(&mut self) {
        if self.persist_wanted() {
            self.persist.answer = Some(Answer::Keep);
        }
    }

    /// At `quit`: every held shell keeps running ("Keep running") or ends.
    pub(crate) fn persist_release_all(&mut self) {
        let how = match self.persist.answer.take() {
            Some(Answer::Keep) => Release::Detach,
            _ => Release::Kill,
        };
        for pane in self.all_panes() {
            pane.session.release(how);
        }
        let unshown = std::mem::take(&mut self.persist.unshown);
        if let (Release::Kill, Some(link)) = (how, &self.persist.link) {
            for id in unshown {
                if let Err(err) = link.kill_shell(id) {
                    log::warn!(
                        "session service: a kept shell could not be ended ({:?})",
                        err.kind()
                    );
                }
            }
        }
    }

    /// The held shell of each leaf of `tab`, in the order of the session snapshot (tunnel
    /// consoles are not kept there either).
    fn held_ids(tab: &Tab) -> Vec<Option<u64>> {
        session_state::leaf_handles(tab.panes.layout())
            .into_iter()
            .filter_map(|handle| tab.panes.get(handle))
            .filter(|pane| !pane.is_tunnel())
            .map(|pane| pane.session.held_id())
            .collect()
    }

    /// Gives the service the current layout with the ids of its shells (when it changed).
    pub(crate) fn persist_push_layout(&mut self) {
        let Some(link) = self.persist.link.clone() else {
            return;
        };
        if !self
            .all_panes()
            .any(|pane| pane.session.held_id().is_some())
        {
            return;
        }
        let tabs: Vec<&Tab> = self
            .window_keys()
            .into_iter()
            .filter_map(|key| self.win(key))
            // As in the snapshot: tmux tabs are tmux's to keep (they never hold a shell here).
            .flat_map(|win| win.tabs.iter().filter(|tab| tab.tmux.is_none()))
            .collect();
        let held = tabs.iter().map(|tab| Self::held_ids(tab)).collect();
        let layouts = tabs
            .iter()
            .map(|tab| {
                tab.layouts
                    .iter()
                    .filter_map(|id| {
                        let index = self.settings.layouts.index_of(*id)?;
                        Some(self.settings.layouts.list[index].name.clone())
                    })
                    .collect()
            })
            .collect();
        let mut shared: Vec<u64> = self
            .all_panes()
            .filter(|pane| pane.shared)
            .filter_map(|pane| pane.session.held_id())
            .collect();
        shared.sort_unstable();
        let kept = Kept {
            snapshot: self.snapshot(),
            held,
            shared,
            layouts,
        };
        let Ok(json) = serde_json::to_vec(&kept) else {
            return;
        };
        if self.persist.pushed.as_ref() == Some(&json) {
            return;
        }
        match link.set_layout(&json) {
            Ok(()) => {
                self.persist.pushed = Some(json);
                self.persist.push_errors = 0;
            }
            Err(err) => {
                self.persist.push_errors += 1;
                if self.persist.push_errors == 1 {
                    log::warn!(
                        "session service: the layout could not be kept ({:?})",
                        err.kind()
                    );
                }
                if self.persist.push_errors >= PUSH_ERRORS {
                    self.persist.link = None;
                    self.persist.push_errors = 0;
                }
            }
        }
    }

    /// At the start: the shells the service kept come back in their windows, tabs and splits;
    /// shells the layout does not know get a tab each. `Some` with the task that opens the
    /// other windows when anything came back (then nothing else is restored).
    pub(crate) fn persist_reattach(&mut self, size: GridSize) -> Option<Task<Message>> {
        // Not the setting: kept shells must never stay out of sight.
        if !self.persist_allowed() {
            // Forbidden by the policy now: a service that still keeps shells reads the policy
            // when greeted, and ends with them.
            if self.state_file.is_some() && !policy::current().persistent_sessions_allowed() {
                if let Some(path) = &self.persist.path {
                    let _ = Link::connect(path);
                }
            }
            return None;
        }
        let path = self.persist.path.clone()?;
        let link = match Link::connect(&path) {
            Ok(link) => Arc::new(link),
            Err(err @ (LinkError::Version | LinkError::Refused(Refusal::Version))) => {
                log::info!("session service: another version runs; its shells stay there");
                self.persist.gave_up = true;
                self.persist_link_failed(&err);
                return None;
            }
            // No service: nothing was kept.
            Err(_) => return None,
        };
        let shells = match link.list() {
            Ok(shells) => shells,
            Err(err) => {
                log::warn!("session service: no list of shells ({:?})", err.kind());
                return None;
            }
        };
        if shells.is_empty() {
            if self.persist_wanted() {
                self.persist.link = Some(link);
            }
            return None;
        }
        self.persist.link = Some(Arc::clone(&link));
        self.persist.live = shells.iter().map(|shell| shell.id).collect();
        let kept = link
            .layout()
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_slice::<Kept>(&json).ok())
            .and_then(Kept::checked);
        let mut windows = Task::none();
        if let Some(Checked {
            snapshot,
            held,
            shared,
            layouts,
        }) = kept
        {
            self.persist.held_map = held;
            self.persist.shared = shared.into_iter().collect();
            let first = self.w.tabs.len();
            let restored = self.restore_tabs(&snapshot, size);
            // The tabs keep their layout marks (the layouts of this start, by name).
            for (offset, index) in restored.iter().enumerate() {
                let ids: Vec<_> = layouts
                    .get(*index)
                    .into_iter()
                    .flatten()
                    .filter_map(|name| self.settings.layouts.get(name))
                    .map(|layout| layout.id)
                    .collect();
                if let Some(tab) = self.w.tabs.get_mut(first + offset) {
                    tab.layouts = ids;
                }
            }
            self.persist.held_map = None;
            self.persist.shared.clear();
            self.persist.next = None;
            windows = self.restore_windows(first, &restored, &snapshot);
            self.boot_window = windows::boot_window(&snapshot);
        }
        // Shells the layout does not know (it was given before they started).
        let mut orphans: Vec<u64> = self.persist.live.drain().collect();
        orphans.sort_unstable();
        for id in orphans {
            match self.attach_pane(size, id, &PaneSnap::default()) {
                Some(pane) => {
                    let (panes, focus) = pane_grid::State::new(pane);
                    let tab = self.new_tab_of(panes, focus);
                    self.w.tabs.push(tab);
                }
                // Never out of sight and out of reach: said once, and ended with "End all".
                None => self.persist.unshown.push(id),
            }
        }
        if !self.persist.unshown.is_empty() {
            self.add_notice(count_text(
                self.persist.unshown.len(),
                "A shell kept in the background could not be shown. It keeps running until you choose End all.",
                "{count} shells kept in the background could not be shown. They keep running until you choose End all.",
            ));
        }
        let back = self
            .all_panes()
            .filter(|pane| pane.session.held_id().is_some())
            .count();
        let opened = !self.w.tabs.is_empty() || self.window_count() > 1;
        log::info!(
            "session service: {back} of {} kept shell(s) came back",
            shells.len()
        );
        if !opened {
            return None;
        }
        self.persist.reattached = true;
        if back > 0 {
            self.add_notice(count_text(
                back,
                "A shell kept in the background is back.",
                "Shells kept in the background are back ({count}).",
            ));
        }
        Some(windows)
    }

    /// The pane for leaf `leaf` while the kept layout comes back: its held shell, if it has
    /// one that is still there. `None`: the leaf starts as from the session file.
    pub(crate) fn attach_next(&mut self, size: GridSize, leaf: &PaneSnap) -> Option<Pane> {
        let id = self.persist.next.take()?;
        if !self.persist.live.remove(&id) {
            return None;
        }
        let pane = self.attach_pane(size, id, leaf);
        if pane.is_none() {
            // It may still come back as a tab of its own.
            self.persist.live.insert(id);
        }
        pane
    }

    /// A pane showing the held shell `held`, with name, profile and host of `leaf`: a host
    /// pane runs (its connection never ended) like a freshly connected one.
    pub(crate) fn attach_pane(
        &mut self,
        size: GridSize,
        held: u64,
        leaf: &PaneSnap,
    ) -> Option<Pane> {
        if self.pane_limit_reached() {
            return None;
        }
        let link = self.persist.link.clone()?;
        let id = self.next_id;
        let session = match Session::attach(
            id,
            held,
            size,
            cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
            &link,
        ) {
            Ok(session) => session,
            Err(err) => {
                log::info!("session service: a kept shell is gone ({:?})", err.kind());
                return None;
            }
        };
        self.next_id += 1;
        let mut pane = Pane::new(id, session);
        pane.editor = editor_app::PaneEditor::for_new_pane(self.settings.editor.enabled);
        pane.broadcast_excluded = leaf.excluded;
        match leaf.valid_launch() {
            Some(launch) => {
                let launch = connection::Launch {
                    host: launch.host().to_owned(),
                    user: launch.user().map(str::to_owned),
                    connect: launch.connect(),
                };
                pane.name = leaf
                    .name
                    .as_deref()
                    .and_then(panename::sanitize_name)
                    .or_else(|| panename::sanitize_name(&launch.title()));
                pane.launched = true;
                pane.live = guard::is_live(&launch.host, &self.settings.broadcast.live_pattern);
                pane.note = self.note_for(Some(launch.host.as_str()));
                pane.host = Some(launch.host.clone());
                pane.status = connection::Status::Running;
                pane.launch = Some(launch);
                // Its ssh still runs with the options it was started with.
                pane.shared = self.persist.shared.contains(&held);
            }
            None => {
                pane.name = leaf.name.clone();
                pane.profile = leaf.profile.clone();
            }
        }
        Some(pane)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::persist_client::Link;
    use crate::persist_daemon::{self, Handle};
    use crate::persist_proto::{SpawnRequest, Winsize};
    use crate::tabmenu::{CloseMsg, CloseWhy};
    use crate::test_dir::TempDir;
    use crate::{config, hosts, policy};

    thread_local! {
        /// The socket an `App` of this thread finds at its start.
        pub(crate) static SOCKET: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    /// An in-process service, and a folder for the session file.
    struct Setup {
        _service: (TempDir, Handle),
        socket: PathBuf,
        state: TempDir,
    }

    impl Setup {
        fn new() -> Self {
            Self::with(persist_daemon::serve_for_test())
        }

        fn with((tmp, handle, socket): (TempDir, Handle, PathBuf)) -> Self {
            Self {
                _service: (tmp, handle),
                socket,
                state: TempDir::new(),
            }
        }

        /// A Patina that owns the session, with the setting `on`.
        fn app(&self, on: bool) -> App {
            let mut settings = config::Settings::default();
            settings.general.persistent_sessions = on;
            self.app_with(settings)
        }

        /// A Patina that owns the session, with `settings`.
        fn app_with(&self, settings: config::Settings) -> App {
            SOCKET.with(|socket| *socket.borrow_mut() = Some(self.socket.clone()));
            let (app, _) = App::with_settings(
                Some(crate::test_env::shell()),
                Some(self.state.join("session.json")),
                settings,
            );
            SOCKET.with(|socket| *socket.borrow_mut() = None);
            app
        }

        fn link(&self) -> Link {
            Link::connect(&self.socket).expect("the service")
        }

        /// The ids of the shells the service holds.
        fn held(&self) -> Vec<u64> {
            let mut ids: Vec<u64> = self.link().list().unwrap().iter().map(|s| s.id).collect();
            ids.sort_unstable();
            ids
        }
    }

    fn held_ids(app: &App) -> Vec<u64> {
        let mut ids: Vec<u64> = app
            .all_panes()
            .filter_map(|pane| pane.session.held_id())
            .collect();
        ids.sort_unstable();
        ids
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        // Beyond the service's SIGKILL: a shell that misses the SIGHUP (still starting) only
        // ends with it.
        let end = Instant::now() + crate::persist_daemon::KILL_GRACE + Duration::from_secs(15);
        while !done() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn close_question(app: &App) -> Option<&CloseWhy> {
        app.w.pending_close.as_ref().map(|pending| &pending.why)
    }

    #[test]
    fn closing_asks_keep_or_end_when_on() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        assert_eq!(held_ids(&app).len(), 1, "the first shell is held");
        let _ = app.request_close_window();
        assert!(matches!(close_question(&app), Some(CloseWhy::KeepShells)));
        let (keep, end) = crate::tabmenu::buttons(&CloseWhy::KeepShells);
        assert_eq!((keep, end), ("Cancel", "End all"));
    }

    #[test]
    fn keep_detaches_and_the_shells_stay() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        app.split_focused(iced::widget::pane_grid::Axis::Vertical);
        let ids = held_ids(&app);
        assert_eq!(ids.len(), 2);
        let _ = app.request_close_window();
        let _ = app.close_confirm_message(CloseMsg::Keep);
        drop(app);
        assert_eq!(setup.held(), ids);
        // Each pane's connection has a thread of its own in the service: the detaches arrive
        // there a moment after this connection asks.
        let link = setup.link();
        eventually("every shell is detached", || {
            link.list().unwrap().iter().all(|shell| !shell.attached)
        });
    }

    #[test]
    fn a_window_that_came_meanwhile_makes_keep_close_nothing() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        let first = app.w.key;
        let ids = held_ids(&app);
        let _ = app.request_close_window();
        assert!(matches!(close_question(&app), Some(CloseWhy::KeepShells)));
        // Another window comes (a launcher start, `patina --toggle`) while the card is open.
        let _ = app.open_window(None);
        assert!(app.make_acting(first));
        let _ = app.close_confirm_message(CloseMsg::Keep);
        // Closing it would now end its shells, not Patina: nothing closes, nothing ends.
        assert_eq!(app.window_count(), 2);
        assert_eq!(app.w.key, first);
        assert_eq!(app.persist.answer, None);
        let all = held_ids(&app);
        assert_eq!(setup.held(), all);
        assert!(ids.iter().all(|id| all.contains(id)));
        drop(app);
    }

    #[test]
    fn an_answer_for_a_quit_that_did_not_happen_is_forgotten() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        let first = app.w.key;
        let _ = app.request_close_window();
        let _ = app.open_window(None);
        assert!(app.make_acting(first));
        // "End all" closes only this window now (as any window that is not the last one).
        let _ = app.close_confirm_message(CloseMsg::Confirm);
        assert_eq!(app.window_count(), 1);
        assert_eq!(app.persist.answer, None);
        // The last window asks again; nothing applies the old answer.
        assert!(app.persist_asks());
        let _ = app.request_close_window();
        assert!(matches!(close_question(&app), Some(CloseWhy::KeepShells)));
        let _ = app.close_confirm_message(CloseMsg::Cancel);
        drop(app);
    }

    #[test]
    fn end_kills_the_shells() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        let _ = app.request_close_window();
        let _ = app.close_confirm_message(CloseMsg::Confirm);
        // Nothing else asks: Patina ends, and so do its shells.
        assert!(app.w.pending_close.is_none());
        eventually("the shells end", || setup.held().is_empty());
        drop(app);
    }

    #[test]
    fn closing_the_last_tab_ends_its_held_shells() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        app.split_focused(iced::widget::pane_grid::Axis::Vertical);
        assert_eq!(held_ids(&app).len(), 2);
        let tab = app.tab().id;
        let _ = app.close_tabs_now(&[tab]);
        assert!(app.w.pending_close.is_none(), "nothing asks");
        // Patina ends without dropping its panes: the shells end all the same, as with any
        // closed tab (they never come back at the next start).
        eventually("the shells end", || setup.held().is_empty());
        drop(app);
    }

    /// The service's policy in `a_policy_that_forbids_ends_kept_shells_at_the_next_start` (only
    /// that test changes it).
    static SERVICE_FORBIDS: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    fn service_policy() -> policy::SessionsVerdict {
        if SERVICE_FORBIDS.load(std::sync::atomic::Ordering::SeqCst) {
            policy::SessionsVerdict::Forbidden
        } else {
            policy::SessionsVerdict::Allowed
        }
    }

    #[test]
    fn a_policy_that_forbids_ends_kept_shells_at_the_next_start() {
        // The service reads the policy only when greeted here (never on its own tick).
        let setup = Setup::with(persist_daemon::serve_for_test_with(
            service_policy,
            u32::MAX,
        ));
        let mut first = setup.app(true);
        first.persist.answer = Some(Answer::Keep);
        first.persist_release_all();
        drop(first);
        let shells = setup.link().list().unwrap();
        assert_eq!(shells.len(), 1, "kept");
        let pid = shells[0].pid;
        // The administrator forbids kept shells; the next start may not show them, so they end.
        SERVICE_FORBIDS.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut forbidden = policy::Policy::unrestricted();
        forbidden.persistent_sessions = false;
        policy::set_policy_for_test(forbidden);
        let app = setup.app(true);
        policy::set_policy_for_test(policy::Policy::unrestricted());
        assert!(!app.persist.reattached);
        assert!(held_ids(&app).is_empty());
        // Watched without a connection of its own (that would tell the service too).
        eventually("the service ends", || !setup.socket.exists());
        eventually("the kept shell ends", || {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
                stat.rsplit(')')
                    .next()
                    .is_some_and(|rest| rest.trim_start().starts_with('Z'))
            })
        });
        drop(app);
    }

    #[test]
    fn closing_does_not_ask_when_off() {
        // Off by default: shells run in the window, closing asks nothing new.
        assert!(!config::Settings::default().general.persistent_sessions);
        let setup = Setup::new();
        let mut app = setup.app(false);
        assert!(held_ids(&app).is_empty());
        assert!(!app.persist_asks());
        let _ = app.request_close_window();
        assert!(app.w.pending_close.is_none());
        assert!(setup.held().is_empty());
    }

    #[test]
    fn cancel_forgets_the_answer() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        app.tab_mut().protected = true;
        let _ = app.request_close_window();
        let _ = app.close_confirm_message(CloseMsg::Confirm);
        // "End all" goes on to the question about the protected tab; cancelling it forgets it.
        assert!(matches!(
            close_question(&app),
            Some(CloseWhy::Window { .. })
        ));
        assert_eq!(app.persist.answer, Some(Answer::End));
        let _ = app.close_confirm_message(CloseMsg::Cancel);
        assert_eq!(app.persist.answer, None);
        let _ = app.request_close_window();
        assert!(matches!(close_question(&app), Some(CloseWhy::KeepShells)));
        let _ = app.close_confirm_message(CloseMsg::Cancel);
        assert_eq!(app.persist.answer, None);
        assert_eq!(setup.held().len(), 1, "nothing ended");
    }

    /// Changes the second leaf of the first tab of the kept layout to a host pane.
    fn make_second_leaf_a_host(link: &Link) {
        let json = link.layout().unwrap().expect("a kept layout");
        let mut kept: Kept = serde_json::from_slice(&json).unwrap();
        let session_state::Layout::Split { b, .. } = &mut kept.snapshot.tabs[0].layout else {
            panic!("a split");
        };
        **b = session_state::Layout::from(PaneSnap {
            launch: session_state::LaunchSnap::new("example.org", Some("me"), hosts::Connect::Ssh),
            ..PaneSnap::default()
        });
        // Its ssh was started with the shared connection options.
        kept.shared = vec![kept.held[0][1].expect("a held shell")];
        link.set_layout(&serde_json::to_vec(&kept).unwrap())
            .unwrap();
    }

    #[test]
    fn reattach_restores_layout_and_host_panes() {
        let setup = Setup::new();
        let mut first = setup.app(true);
        first.split_focused(iced::widget::pane_grid::Axis::Vertical);
        first.persist_push_layout();
        let ids = held_ids(&first);
        first.persist.answer = Some(Answer::Keep);
        first.persist_release_all();
        drop(first);
        make_second_leaf_a_host(&setup.link());
        // What the remote shells view lists of them: the host of the host pane.
        let json = setup.link().layout().unwrap().unwrap();
        let kept: Kept = serde_json::from_slice(&json).unwrap();
        let (first_leaf, second_leaf) = (kept.held[0][0].unwrap(), kept.held[0][1].unwrap());
        let labels = kept_labels(&json);
        assert_eq!(labels.len(), 2);
        assert_eq!(
            labels[&second_leaf],
            (String::new(), "example.org".to_owned())
        );
        assert_eq!(labels[&first_leaf].1, "");
        assert!(kept_labels(b"{").is_empty());
        let app = setup.app(true);
        assert!(app.persist.reattached);
        assert_eq!(app.w.tabs.len(), 1, "no extra tab, no session file restore");
        let tab = &app.w.tabs[0];
        assert_eq!(tab.panes.len(), 2, "the split came back");
        assert_eq!(held_ids(&app), ids);
        let host = tab
            .panes
            .iter()
            .map(|(_, pane)| pane)
            .find(|pane| pane.launch.is_some())
            .expect("the host pane");
        assert_eq!(host.status, connection::Status::Running);
        assert_eq!(host.host.as_deref(), Some("example.org"));
        assert!(host.shared, "the pane still uses the shared connection");
        assert!(tab
            .panes
            .iter()
            .all(|(_, pane)| pane.shared == pane.launch.is_some()));
        assert!(app.notices.iter().any(|n| n.contains("(2)")));
        drop(app);
    }

    #[test]
    fn unknown_held_shells_open_as_tabs() {
        let setup = Setup::new();
        let request = SpawnRequest {
            program: Some(crate::test_env::sh()),
            args: Vec::new(),
            cwd: Some("/".to_owned()),
            env: Vec::new(),
            size: Winsize {
                cols: 80,
                rows: 24,
                cell_w: 8,
                cell_h: 16,
            },
        };
        let link = setup.link();
        drop(link.spawn(&request).unwrap());
        drop(link.spawn(&request).unwrap());
        drop(link);
        let app = setup.app(true);
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(held_ids(&app).len(), 2);
        assert!(app.notices.iter().any(|n| n.contains("(2)")));
    }

    /// Kept shells beyond the pane limit of this start get no pane: they are not forgotten.
    /// A notice says so, closing asks, and "End all" ends them too.
    #[test]
    fn kept_shells_that_get_no_pane_end_with_end_all() {
        let setup = Setup::new();
        let request = SpawnRequest {
            program: Some(crate::test_env::sh()),
            args: Vec::new(),
            cwd: Some("/".to_owned()),
            env: Vec::new(),
            size: Winsize {
                cols: 80,
                rows: 24,
                cell_w: 8,
                cell_h: 16,
            },
        };
        let link = setup.link();
        for _ in 0..3 {
            drop(link.spawn(&request).unwrap());
        }
        drop(link);
        crate::recovery_app::PANE_LIMIT.with(|limit| limit.set(Some(1)));
        let mut app = setup.app(true);
        assert_eq!(held_ids(&app).len(), 1);
        assert_eq!(setup.held().len(), 3);
        assert!(app.notices.iter().any(|n| n.starts_with("2 shells kept")));
        let _ = app.request_close_window();
        assert!(matches!(close_question(&app), Some(CloseWhy::KeepShells)));
        let _ = app.close_confirm_message(CloseMsg::Confirm);
        crate::recovery_app::PANE_LIMIT.with(|limit| limit.set(None));
        eventually("every kept shell ends", || setup.held().is_empty());
        drop(app);
    }

    /// The tabs of the start layout come back from the service with their mark: with "Both"
    /// they stay out of the session file (else the next start without kept shells would open
    /// them twice).
    #[test]
    fn start_layout_tabs_keep_their_mark_when_kept_shells_come_back() {
        let setup = Setup::new();
        let mut first = setup.app(true);
        let layout =
            crate::layouts::SavedLayout::from_snapshot("Desk".to_owned(), &first.snapshot())
                .unwrap();
        let id = layout.id;
        first.settings.layouts.add(layout).unwrap();
        first.settings.layouts.start = "Desk".to_owned();
        first.settings.general.on_start = config::OnStart::Both;
        first.mark_layout_tabs(0, id);
        first.new_tab();
        first.persist_push_layout();
        first.persist.answer = Some(Answer::Keep);
        first.persist_release_all();
        let settings = first.settings.clone();
        drop(first);
        let mut app = setup.app_with(settings);
        assert!(app.persist.reattached);
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.w.tabs[0].layouts, [id]);
        assert!(app.w.tabs[1].layouts.is_empty());
        app.save_session();
        let file = setup.state.join("session.json");
        let saved = session_state::load(&file)
            .or_else(|| session_state::load(&crate::recovery::recovery_file(&file)))
            .expect("a saved session");
        assert_eq!(saved.tabs.len(), 1, "only the tab of its own");
        drop(app);
    }

    #[test]
    fn held_ids_never_reach_session_json() {
        let setup = Setup::new();
        let mut app = setup.app(true);
        app.split_focused(iced::widget::pane_grid::Axis::Vertical);
        app.save_session();
        let file = setup.state.join("session.json");
        let saved = std::fs::read_to_string(&file)
            .or_else(|_| std::fs::read_to_string(crate::recovery::recovery_file(&file)))
            .unwrap_or_default();
        assert!(!saved.contains("held"), "{saved}");
        // The service got them.
        let kept = setup.link().layout().unwrap().expect("a kept layout");
        assert!(String::from_utf8_lossy(&kept).contains("\"held\""));
        let copy = serde_json::to_string(&app.window_snapshot()).unwrap();
        assert!(!copy.contains("held"));
    }

    #[test]
    fn policy_disables_holding() {
        let setup = Setup::new();
        let mut forbidden = policy::Policy::unrestricted();
        forbidden.persistent_sessions = false;
        policy::set_policy_for_test(forbidden);
        let mut app = setup.app(true);
        assert!(!app.persist_wanted());
        assert!(held_ids(&app).is_empty(), "a local shell, setting or not");
        let _ = app.request_close_window();
        assert!(app.w.pending_close.is_none());
        assert!(setup.held().is_empty());
        assert!(policy::current().locked(policy::Locked::PersistentSessions));
        policy::set_policy_for_test(policy::Policy::unrestricted());
    }

    #[test]
    fn a_failed_service_gives_a_local_shell_and_one_notice() {
        let dir = TempDir::new();
        let missing: &Path = &dir.join("nothing").join("sessions.sock");
        SOCKET.with(|socket| *socket.borrow_mut() = Some(missing.to_path_buf()));
        let mut settings = config::Settings::default();
        settings.general.persistent_sessions = true;
        let (mut app, _) = App::with_settings(
            Some(crate::test_env::shell()),
            Some(dir.join("session.json")),
            settings,
        );
        SOCKET.with(|socket| *socket.borrow_mut() = None);
        assert!(held_ids(&app).is_empty());
        assert_eq!(app.w.tabs.len(), 1);
        app.split_focused(iced::widget::pane_grid::Axis::Vertical);
        let notices = app
            .notices
            .iter()
            .filter(|n| n.contains("background service"))
            .count();
        assert_eq!(notices, 1);
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("persist_app.rs"));
    }
}
