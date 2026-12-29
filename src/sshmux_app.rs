// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared ssh connections in the app (see `sshmux.rs`): the shell of a host pane with Patina's
//! options when the decision allows them, "Disconnect shared connection" (context menu,
//! palette), and "Reconnect" after a network warning, which first stops the shared connection
//! from taking new panes. Any later connection to a host whose shared connection was in use
//! when the network went away (Connect, a group's "Reconnect all", a tmux link) stops it first
//! the same way.
//!
//! Patina never creates, reads or deletes the control sockets: ssh does. It only runs
//! `ssh -O exit` (Disconnect) and `ssh -O stop` (after a network loss), short and time-limited,
//! on a background thread.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::Task;

use crate::connection::Launch;
use crate::group::{GroupAction, PendingGroup};
use crate::hosts::{self, ssh_config};
use crate::i18n::{fill, tr};
use crate::session::{PaneId, Shell};
use crate::sshmux::{self, ControlOp, Decision, Reason};
use crate::{focus, App, Message};

/// How long one scan of the ssh configuration is used again (opening a group of 100 hosts
/// reads the files once).
const SCAN_REUSE: Duration = Duration::from_secs(2);

/// Where Patina looks: the runtime folder and the files ssh reads.
pub(crate) struct Env {
    pub(crate) runtime: Option<OsString>,
    pub(crate) roots: Vec<ssh_config::Root>,
    pub(crate) homes: Vec<PathBuf>,
}

impl Env {
    /// From the user database, `$HOME` and `$XDG_RUNTIME_DIR`. `None` in tests: they never read
    /// the real ssh configuration or use the real runtime folder (they set their own).
    fn system() -> Option<Env> {
        if cfg!(test) {
            return None;
        }
        let homes = sshmux::homes();
        Some(Env {
            runtime: std::env::var_os("XDG_RUNTIME_DIR"),
            roots: sshmux::config_roots(&homes),
            homes,
        })
    }
}

/// The state of connection sharing in the app.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) env: Option<Env>,
    /// The last scan of the ssh configuration, and when it was made.
    scan: Cell<Option<(Instant, ssh_config::Sharing)>>,
    /// The kind of the last decision that was logged (`Some(None)`: shared).
    logged: Cell<Option<Option<Reason>>>,
    /// Panes whose "Reconnect" waits for `ssh -O stop`: a second click starts no second stop,
    /// and the pane connects when the stop ends only while it is still marked (a new session or
    /// Disconnect meanwhile takes the mark away, see `State::settled`).
    stopping: HashSet<PaneId>,
    /// Shared connections (by `sshmux::key`) that were in use when the network went away: they
    /// may be dead, so the next connection to them stops them first.
    suspect: HashSet<Key>,
    /// The `ssh -O stop` of a suspect connection that runs, and what connects when it ended.
    stops: HashMap<Key, Vec<Waiter>>,
    /// Every connection Patina started with its options in this run: its master may linger
    /// (`ControlPersist`) after the last pane over it closed.
    used: RefCell<HashSet<Key>>,
    /// New host panes made disconnected because their shared connection is suspect: they
    /// connect after the message that made them (see `App::sharing_flush`).
    connect_soon: Vec<PaneId>,
    /// Tests: the fake ssh started instead of the real one (panes and control commands).
    #[cfg(test)]
    pub(crate) fake_ssh: Option<PathBuf>,
    /// Tests: a longer limit for the socket folder (temporary folders have long paths).
    #[cfg(test)]
    pub(crate) dir_limit: Option<usize>,
    /// Tests: the arguments of every host pane started, in order.
    #[cfg(test)]
    pub(crate) started: RefCell<Vec<Vec<String>>>,
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            env: Env::system(),
            ..Self::default()
        }
    }

    /// What the ssh configuration says about sharing (scanned again after `SCAN_REUSE`).
    /// Without an environment nothing can be known.
    pub(crate) fn sharing(&self) -> ssh_config::Sharing {
        let Some(env) = &self.env else {
            return ssh_config::Sharing::Unknown;
        };
        if let Some((at, sharing)) = self.scan.get() {
            if at.elapsed() < SCAN_REUSE {
                return sharing;
            }
        }
        let sharing = ssh_config::sharing(&env.roots, &env.homes);
        self.scan.set(Some((Instant::now(), sharing)));
        sharing
    }

    /// The folder of the control sockets (created if needed).
    pub(crate) fn dir(&self) -> Result<PathBuf, Reason> {
        let Some(env) = &self.env else {
            return Err(Reason::NoRuntimeDir);
        };
        #[cfg(test)]
        let limit = self.dir_limit.unwrap_or(sshmux::MAX_DIR_BYTES);
        #[cfg(not(test))]
        let limit = sshmux::MAX_DIR_BYTES;
        sshmux::control_dir(env.runtime.clone(), limit)
    }

    /// Pane `id` got a new session or was disconnected: a Reconnect waiting for `ssh -O stop`
    /// no longer applies to it.
    pub(crate) fn settled(&mut self, id: PaneId) {
        self.stopping.remove(&id);
    }

    /// Logs the kind of a decision when it differs from the last one (never a host, a user or
    /// a path).
    fn log(&self, decision: &Decision) {
        let kind = match decision {
            Decision::Share(_) => None,
            Decision::Own(reason) => Some(*reason),
        };
        if self.logged.get() != Some(kind) {
            self.logged.set(Some(kind));
            match kind {
                None => log::info!("shared ssh connections: Patina adds its options"),
                Some(reason) => log::info!("shared ssh connections: not added ({reason:?})"),
            }
        }
    }
}

/// A shared connection: `sshmux::key`.
type Key = (String, Option<String>);

/// What waits for the stop of a suspect shared connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiter {
    /// A host pane; `forced`: it still runs (see `App::connect_pane_as`).
    Pane { id: PaneId, forced: bool },
    /// A tmux link.
    Link(crate::tmux_app::LinkId),
}

/// What connection sharing hears from the menus and from its background work.
#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// Menu or palette: the shared connection of this pane is to end (asks first while panes
    /// over it run).
    Disconnect(PaneId),
    /// `ssh -O exit` ended: the target shown, and its answer.
    Exited {
        target: String,
        result: Result<bool, String>,
    },
    /// `ssh -O stop` ended (its answer does not matter): the pane connects again now, unless it
    /// got a new session or was disconnected meanwhile.
    Stopped(PaneId),
    /// `ssh -O stop` of a suspect shared connection ended: what waited for it connects now.
    StoppedSuspect(Key),
}

/// Why Patina leaves sharing to ssh or cannot share here, for the settings and notices; `None`
/// for the reasons the user chose (setting, exceptions, tsh) or the policy (shown elsewhere).
pub(crate) fn reason_text(reason: Reason) -> Option<&'static str> {
    match reason {
        Reason::UserConfig => Some(tr(
            "Your ssh configuration sets up connection sharing itself (ControlMaster, ControlPath or ControlPersist), so Patina leaves it to ssh.",
        )),
        Reason::ConfigUnclear => Some(tr(
            "Patina cannot read all of your ssh configuration, so it leaves connection sharing to ssh.",
        )),
        Reason::NoRuntimeDir => Some(tr(
            "Not available here: the runtime folder ($XDG_RUNTIME_DIR) is missing or not private.",
        )),
        Reason::OddPath => Some(tr(
            "Not available here: the path of the runtime folder is too long or unusual for ssh's control sockets.",
        )),
        Reason::Tsh | Reason::Policy | Reason::Off | Reason::Excepted => None,
    }
}

impl App {
    /// The decision for `launch` now: policy, settings, the ssh configuration, the folder.
    pub(crate) fn sharing_decision(&self, launch: &Launch) -> Decision {
        let hosts = &self.settings.hosts;
        let inputs = sshmux::Inputs {
            allowed: crate::policy::current().connection_sharing_allowed(),
            enabled: hosts.share_connections,
            except: &hosts.share_except,
            keep_seconds: hosts.share_keep_seconds,
        };
        let decision = sshmux::decide(launch, &inputs, || self.mux.dir(), || self.mux.sharing());
        self.mux.log(&decision);
        decision
    }

    /// The shell of a host pane: `program` and `args` as `Launch::command` built and validated
    /// them, with Patina's options in front when the decision allows them. Also returns
    /// whether the pane shares. A shared connection that may have died with the network (see
    /// [`Self::suspect_shared_connections`]) is never joined: new panes to it wait for its stop
    /// ([`Self::joins_suspect`]); any other way here logs in on its own. Tests start the fake ssh when they set one (else
    /// `launch_program`, as for every host pane).
    pub(crate) fn host_shell(
        &self,
        launch: &Launch,
        program: String,
        args: Vec<String>,
    ) -> (Shell, bool) {
        let key = sshmux::key(launch);
        let suspect = self.mux.suspect.contains(&key) || self.mux.stops.contains_key(&key);
        let (args, shared) = match self.sharing_decision(launch) {
            Decision::Share(options) if !suspect => (sshmux::with_options(options, args), true),
            Decision::Share(_) | Decision::Own(_) => (args, false),
        };
        if shared {
            self.note_shared(launch);
        }
        #[cfg(test)]
        {
            self.mux.started.borrow_mut().push(args.clone());
            if let Some(fake) = &self.mux.fake_ssh {
                return (Shell::new(fake.display().to_string(), args), shared);
            }
        }
        (self.launch_shell(program, args), shared)
    }

    pub(crate) fn sharing_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Disconnect(id) => self.ask_disconnect_shared(id),
            Msg::Exited { target, result } => {
                match result {
                    Ok(true) => self.show_toast(fill(
                        tr("Shared connection to {host} ended."),
                        &[("host", &target)],
                    )),
                    Ok(false) => self.show_toast(fill(
                        tr("No shared connection to {host} was open."),
                        &[("host", &target)],
                    )),
                    Err(error) => self.add_notice(fill(
                        tr("Could not end the shared connection to {host}: {error}"),
                        &[("host", &target), ("error", &error)],
                    )),
                }
                Task::none()
            }
            Msg::Stopped(id) => {
                if !self.mux.stopping.remove(&id) {
                    return Task::none();
                }
                // In whatever window the pane is now.
                let mut task = Task::none();
                self.for_each_window(|app| {
                    let waiting = app
                        .pane_by_id(id)
                        .is_some_and(|pane| pane.status != crate::connection::Status::Disconnected);
                    if waiting {
                        task = app.connect_pane_as(id, true);
                    }
                });
                task
            }
            Msg::StoppedSuspect(key) => {
                let Some(waiting) = self.mux.stops.remove(&key) else {
                    return Task::none();
                };
                let mut tasks = Vec::new();
                for waiter in waiting {
                    match waiter {
                        // In whatever window the pane is now; one disconnected meanwhile that
                        // still ran when it asked stays so.
                        Waiter::Pane { id, forced } => self.for_each_window(|app| {
                            let go = app.pane_by_id(id).is_some_and(|pane| {
                                !forced || pane.status != crate::connection::Status::Disconnected
                            });
                            if go {
                                tasks.push(app.connect_pane_as(id, forced));
                            }
                        }),
                        Waiter::Link(id) => tasks.push(self.tmux_start_after_stop(id)),
                    }
                }
                Task::batch(tasks)
            }
        }
    }

    /// The network or a VPN went away: every shared connection in use now, or used in this run
    /// and perhaps still lingering without a pane, may be dead (its master notices only minutes
    /// later), so the next connection to it stops it first.
    pub(crate) fn suspect_shared_connections(&mut self) {
        let mut keys: Vec<Key> = self
            .windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .filter(|pane| pane.shared && pane.status.is_running())
            .filter_map(|pane| pane.launch.as_ref().map(sshmux::key))
            .collect();
        keys.extend(self.tmux_shared_launches().iter().map(sshmux::key));
        keys.extend(self.mux.used.borrow().iter().cloned());
        self.mux.suspect.extend(keys);
    }

    /// Notes that a connection to `launch` was started with Patina's options.
    pub(crate) fn note_shared(&self, launch: &Launch) {
        self.mux.used.borrow_mut().insert(sshmux::key(launch));
    }

    /// Whether a new pane to `launch` would join a shared connection that may be dead (or is
    /// being stopped): it is made disconnected and connects once the stop ended.
    pub(crate) fn joins_suspect(&self, launch: &Launch) -> bool {
        let key = sshmux::key(launch);
        (self.mux.suspect.contains(&key) || self.mux.stops.contains_key(&key))
            && matches!(self.sharing_decision(launch), Decision::Share(_))
    }

    /// A new host pane made disconnected by [`Self::joins_suspect`] connects after this message
    /// (when it is in its tab): through the stop of its shared connection.
    pub(crate) fn connect_after_stop(&mut self, id: PaneId) {
        self.mux.connect_soon.push(id);
    }

    /// After every message: the panes of [`Self::connect_after_stop`] connect.
    pub(crate) fn sharing_flush(&mut self) -> Task<Message> {
        let ids = std::mem::take(&mut self.mux.connect_soon);
        let mut tasks = Vec::new();
        for id in ids {
            self.for_each_window(|app| {
                if app.pane_by_id(id).is_some() {
                    tasks.push(app.connect_pane(id));
                }
            });
        }
        Task::batch(tasks)
    }

    /// Before `waiter` connects to `launch` over a shared connection that may be dead (see
    /// [`Self::suspect_shared_connections`]): `ssh -O stop` first, once per connection; it
    /// connects when the stop ended (`Msg::StoppedSuspect`). `None`: it connects now.
    pub(crate) fn stop_suspect_first(
        &mut self,
        waiter: Waiter,
        launch: &Launch,
    ) -> Option<Task<Message>> {
        let key = sshmux::key(launch);
        if let Some(waiting) = self.mux.stops.get_mut(&key) {
            if !waiting.contains(&waiter) {
                waiting.push(waiter);
            }
            return Some(Task::none());
        }
        if !self.mux.suspect.contains(&key)
            || !matches!(self.sharing_decision(launch), Decision::Share(_))
        {
            return None;
        }
        self.mux.suspect.remove(&key);
        let (program, args) = self.control(ControlOp::Stop, launch).ok()?;
        self.mux.stops.insert(key.clone(), vec![waiter]);
        Some(Task::perform(
            crate::updater::blocking(move || sshmux::run_control(&program, &args)),
            move |_| Message::Sharing(Msg::StoppedSuspect(key)),
        ))
    }

    /// Whether `waiter` waits for the stop of a suspect shared connection.
    pub(crate) fn waits_for_stop(&self, waiter: Waiter) -> bool {
        self.mux
            .stops
            .values()
            .any(|waiting| waiting.contains(&waiter))
    }

    /// "Disconnect shared connection" for pane `id`: every pane that may be over the same
    /// shared connection (same host, a login that may be the same: `sshmux::may_share`, any
    /// window) is disconnected, then the connection ends. While some of them run, or a tmux
    /// connection over it, the question of "Disconnect all" comes first; it counts the tmux
    /// connection and says that it detaches.
    fn ask_disconnect_shared(&mut self, id: PaneId) -> Task<Message> {
        let Some(launch) = self
            .any_pane(id)
            .filter(|pane| pane.shared)
            .and_then(|pane| pane.launch.clone())
        else {
            return Task::none();
        };
        let panes = self.shared_panes(&launch);
        let counts = self.host_counts(&panes);
        let tmux = self.tmux_on_shared_connection(&launch);
        let running = counts.running + usize::from(tmux.is_some());
        if running == 0 {
            return self.end_master(launch);
        }
        self.ask_group(PendingGroup {
            action: GroupAction::DisconnectAll,
            panes,
            running,
            live: counts.live_running,
            focus: focus::Ring::starting_at(0),
            end_master: Some(launch),
            tmux,
        })
    }

    /// The panes of all windows that were started with a shared connection that may be the one
    /// of `launch`.
    fn shared_panes(&self, launch: &Launch) -> Vec<PaneId> {
        self.panes_in_display_order()
            .filter(|(_, _, pane)| pane.shared)
            .filter(|(_, _, pane)| {
                pane.launch
                    .as_ref()
                    .is_some_and(|other| sshmux::may_share(other, launch))
            })
            .map(|(_, _, pane)| pane.id)
            .collect()
    }

    /// Program and arguments of `ssh -O <op>` for `launch` (the socket folder as for its pane).
    /// Tests run the fake ssh, and nothing without one.
    fn control(&self, op: ControlOp, launch: &Launch) -> Result<(String, Vec<String>), String> {
        let dir = self
            .mux
            .dir()
            .map_err(|reason| reason_text(reason).unwrap_or_default().to_owned())?;
        let (program, args) = sshmux::control_command(op, &dir, launch)?;
        #[cfg(test)]
        let program = match &self.mux.fake_ssh {
            Some(fake) => {
                let _ = program;
                fake.display().to_string()
            }
            None => return Err("no fake ssh in this test".to_owned()),
        };
        Ok((program, args))
    }

    /// Ends the shared connection of `launch` (`ssh -O exit` on a background thread); a short
    /// hint or a notice says how it went.
    pub(crate) fn end_master(&self, launch: Launch) -> Task<Message> {
        let target = hosts::printable(&launch.title());
        match self.control(ControlOp::Exit, &launch) {
            Ok((program, args)) => Task::perform(
                crate::updater::blocking(move || sshmux::run_control(&program, &args)),
                move |result| {
                    Message::Sharing(Msg::Exited {
                        target,
                        result: result.and_then(|answer| answer),
                    })
                },
            ),
            Err(error) => Task::done(Message::Sharing(Msg::Exited {
                target,
                result: Err(error),
            })),
        }
    }

    /// "Reconnect" in the network warning of pane `id`: a pane with a shared connection first
    /// stops that connection from taking new panes (`ssh -O stop`, the running ones go on), so
    /// the new ssh logs in afresh instead of joining a connection that may be dead. The warning
    /// goes at once; a further click while the stop runs does nothing.
    pub(crate) fn reconnect_running(&mut self, id: PaneId) -> Task<Message> {
        if self.mux.stopping.contains(&id) {
            return Task::none();
        }
        let launch = self
            .pane_by_id(id)
            .filter(|pane| pane.shared && pane.status.is_running())
            .and_then(|pane| pane.launch.clone());
        if let Some(Ok((program, args))) = launch.map(|launch| {
            // This stop is the one a suspect connection needs.
            self.mux.suspect.remove(&sshmux::key(&launch));
            self.control(ControlOp::Stop, &launch)
        }) {
            self.mux.stopping.insert(id);
            if let Some(pane) = self.any_pane_mut(id) {
                pane.net_warning = None;
                pane.cache.clear();
            }
            return Task::perform(
                crate::updater::blocking(move || sshmux::run_control(&program, &args)),
                move |_| Message::Sharing(Msg::Stopped(id)),
            );
        }
        self.connect_pane_as(id, true)
    }

    /// The note under the switch in Settings: why Patina leaves sharing to the ssh
    /// configuration or cannot share here; `None` when it shares or the policy forbids it (the
    /// page says so itself).
    pub(crate) fn sharing_note(&self) -> Option<String> {
        if !crate::policy::current().connection_sharing_allowed() {
            return None;
        }
        let reason = match self.mux.sharing() {
            ssh_config::Sharing::Set => Reason::UserConfig,
            ssh_config::Sharing::Unknown => Reason::ConfigUnclear,
            ssh_config::Sharing::Unset => self.mux.dir().err()?,
        };
        reason_text(reason).map(str::to_owned)
    }

    /// The palette's "Disconnect shared connection": the focused pane's target, if it was
    /// started with a shared connection.
    pub(crate) fn palette_shared_connection(&self) -> Option<String> {
        let pane = self.focused();
        pane.launch
            .as_ref()
            .filter(|_| pane.shared)
            .map(|launch| hosts::printable(&launch.title()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::path::Path;
    use std::time::SystemTime;

    use super::*;
    use crate::connection::Status;
    use crate::hosts::Connect;
    use crate::policy::{self, Policy};
    use crate::tabmenu::CloseMsg;
    use crate::test_dir::TempDir;
    use crate::test_env;

    /// Records its arguments next to itself (`args` for a connection, `control` for a control
    /// command), whole or not at all; a control command (`-O`) ends at once, a connection keeps
    /// running.
    const FAKE_SSH: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
if [ "$1" = "-O" ]; then out="$dir/control"; else out="$dir/args"; fi
: > "$out.$$"
for a in "$@"; do printf '%s\n' "$a" >> "$out.$$"; done
mv "$out.$$" "$out"
[ "$1" = "-O" ] && exit 0
exec sleep 600
"#;

    /// A home with `.ssh/<name>` files, a private runtime folder and the fake ssh.
    struct Setup {
        home: TempDir,
        runtime: TempDir,
        bin: TempDir,
    }

    impl Setup {
        fn new(files: &[(&str, &str)]) -> Setup {
            let home = TempDir::new();
            fs::DirBuilder::new()
                .mode(0o700)
                .create(home.0.join(".ssh"))
                .unwrap();
            for (name, text) in files {
                let path = home.0.join(".ssh").join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            let bin = TempDir::for_programs();
            let fake = bin.0.join("ssh");
            fs::write(&fake, FAKE_SSH).unwrap();
            fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
            Setup {
                home,
                runtime: TempDir::sub("rt"),
                bin,
            }
        }

        /// The folder of the control sockets.
        fn sockets(&self) -> PathBuf {
            self.runtime.0.join("patina").join("ssh")
        }

        /// An application that uses this home (only its `~/.ssh/config`, never /etc), runtime
        /// folder and fake ssh.
        fn app(&self) -> App {
            let mut app = test_env::app();
            let ssh = self.home.0.join(".ssh");
            app.mux.env = Some(Env {
                runtime: Some(self.runtime.0.clone().into()),
                roots: vec![ssh_config::Root {
                    file: ssh.join("config"),
                    bases: vec![ssh],
                }],
                homes: vec![self.home.0.clone()],
            });
            app.mux.fake_ssh = Some(self.bin.0.join("ssh"));
            app.mux.dir_limit = Some(4096);
            app
        }

        /// What the fake ssh got last for a connection, once it holds `count` arguments (at
        /// most 5 s).
        fn recorded(&self, count: usize) -> Vec<String> {
            self.recorded_in("args", count)
        }

        /// The same from the file `name` (`args` or `control`).
        fn recorded_in(&self, name: &str, count: usize) -> Vec<String> {
            let path = self.bin.0.join(name);
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                let args: Vec<String> = fs::read_to_string(&path)
                    .map(|text| text.lines().map(str::to_owned).collect())
                    .unwrap_or_default();
                if args.len() == count || Instant::now() >= until {
                    return args;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// A path below a folder: a file's bytes and time of change, or `None` for a folder.
    type Entry = (PathBuf, Option<(Vec<u8>, SystemTime)>);

    /// Every file below `dir` with its bytes and time of change, and every folder.
    fn tree(dir: &Path) -> Vec<Entry> {
        let mut out = Vec::new();
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                out.push((path.clone(), None));
                out.extend(tree(&path));
            } else {
                out.push((
                    path.clone(),
                    Some((fs::read(&path).unwrap(), meta.modified().unwrap())),
                ));
            }
        }
        out
    }

    fn host(name: &str, connect: Connect) -> hosts::Host {
        hosts::Host {
            name: name.to_owned(),
            user: None,
            source: hosts::SourceId::History,
            connect,
        }
    }

    /// Opens `name` beside the focused pane (as the picker does); returns the new pane.
    fn open(app: &mut App, name: &str, user: Option<&str>) -> PaneId {
        open_with(app, host(name, Connect::Ssh), user)
    }

    fn open_with(app: &mut App, host: hosts::Host, user: Option<&str>) -> PaneId {
        let _ = app.open_hosts(String::new(), vec![host], user.map(str::to_owned));
        app.focused().id
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    /// The pane's context menu offers "Disconnect shared connection".
    fn menu_offers(app: &App, id: PaneId) -> bool {
        let pane = app.any_pane(id).unwrap();
        App::pane_menu(pane, iced::Point::ORIGIN, None, None, None).shared == Some(id)
    }

    fn last_started(app: &App) -> Vec<String> {
        app.mux.started.borrow().last().cloned().unwrap_or_default()
    }

    /// The order's required test: Patina adds no option when the ssh configuration mentions
    /// connection sharing anywhere, and leaves the configuration exactly as it was.
    #[test]
    fn the_users_own_controlmaster_setting_stays_untouched() {
        let own = "Host *\n    ControlMaster auto\n    ControlPath ~/.ssh/cm-%C\n    ControlPersist 10m\n";
        let cases: [(&str, Vec<(&str, &str)>); 4] = [
            ("own sharing for every host", vec![("config", own)]),
            (
                "sharing set (off) for another host only",
                vec![("config", "Host db1\n    ControlMaster no\n")],
            ),
            (
                "sharing in an included file",
                vec![
                    ("config", "Host a\nInclude conf.d/*.conf\n"),
                    ("conf.d/50-mux.conf", "ControlPersist yes\n"),
                ],
            ),
            (
                "an include Patina cannot follow",
                vec![("config", "Include %d/extra\n")],
            ),
        ];
        for (case, files) in cases {
            let setup = Setup::new(&files);
            let before = tree(&setup.home.0);
            let mut app = setup.app();
            let id = open(&mut app, "web01", None);
            // ssh gets exactly its own arguments.
            assert_eq!(setup.recorded(2), ["--", "web01"], "{case}");
            assert_eq!(last_started(&app), ["--", "web01"], "{case}");
            assert!(!app.any_pane(id).unwrap().shared, "{case}");
            assert!(!menu_offers(&app, id), "{case}");
            assert_eq!(app.palette_shared_connection(), None, "{case}");
            // The configuration and everything around it is untouched, and Patina made no
            // folder for sockets.
            assert_eq!(tree(&setup.home.0), before, "{case}");
            assert!(!setup.sockets().exists(), "{case}");
            let _ = app.view();
        }
    }

    #[test]
    fn without_a_setup_of_its_own_a_host_pane_shares() {
        let setup = Setup::new(&[("config", "Host web01\n    User deploy\n")]);
        let mut app = setup.app();
        let id = open(&mut app, "web01", Some("root"));
        let sockets = setup.sockets();
        let path = format!("ControlPath={}/%C", sockets.display());
        let expected = strings(&[
            "-o",
            "ControlMaster=auto",
            "-o",
            &path,
            "-o",
            "ControlPersist=300",
            "-l",
            "root",
            "--",
            "web01",
        ]);
        assert_eq!(setup.recorded(expected.len()), expected);
        assert_eq!(
            fs::symlink_metadata(&sockets).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(app.any_pane(id).unwrap().shared);
        assert!(menu_offers(&app, id));
        assert_eq!(
            app.palette_shared_connection().as_deref(),
            Some("root@web01")
        );
        let _ = app.view();
        // The keep time comes from the settings.
        app.settings.hosts.share_keep_seconds = 900;
        open(&mut app, "db01", None);
        assert_eq!(
            last_started(&app),
            strings(&[
                "-o",
                "ControlMaster=auto",
                "-o",
                &path,
                "-o",
                "ControlPersist=900",
                "--",
                "db01"
            ])
        );
    }

    #[test]
    fn policy_setting_exceptions_and_tsh_keep_their_own_connection() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        policy::set_policy_for_test(Policy {
            connection_sharing: false,
            ..Policy::unrestricted()
        });
        let id = open(&mut app, "web01", None);
        assert_eq!(last_started(&app), ["--", "web01"]);
        assert!(!app.any_pane(id).unwrap().shared);
        policy::set_policy_for_test(Policy::unrestricted());
        app.settings.hosts.share_connections = false;
        open(&mut app, "web01", None);
        assert_eq!(last_started(&app), ["--", "web01"]);
        app.settings.hosts.share_connections = true;
        app.settings.hosts.share_except = "db-*, web".to_owned();
        let id = open(&mut app, "web01", None);
        assert_eq!(last_started(&app), ["--", "web01"]);
        assert!(!app.any_pane(id).unwrap().shared);
        let id = open_with(&mut app, host("web01", Connect::Tsh), None);
        assert_eq!(last_started(&app), ["ssh", "--", "web01"]);
        assert!(!app.any_pane(id).unwrap().shared);
        // None of them made a folder for sockets.
        assert!(!setup.sockets().exists());
        // Another host shares.
        let id = open(&mut app, "app01", None);
        assert!(app.any_pane(id).unwrap().shared);
    }

    #[test]
    fn a_runtime_folder_ssh_cannot_use_means_no_sharing() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        app.mux.dir_limit = None;
        // The temporary runtime folder is longer than real ones.
        if setup.sockets().as_os_str().len() > sshmux::MAX_DIR_BYTES {
            let id = open(&mut app, "web01", None);
            assert_eq!(last_started(&app), ["--", "web01"]);
            assert!(!app.any_pane(id).unwrap().shared);
        }
        fs::set_permissions(&setup.runtime.0, fs::Permissions::from_mode(0o755)).unwrap();
        app.mux.dir_limit = Some(4096);
        let id = open(&mut app, "web02", None);
        assert_eq!(last_started(&app), ["--", "web02"]);
        assert!(!app.any_pane(id).unwrap().shared);
        fs::set_permissions(&setup.runtime.0, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn disconnect_shared_connection_ends_every_pane_over_it_and_the_connection() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        let shell = app.focused().id;
        let a = open(&mut app, "web01", Some("root"));
        let b = open(&mut app, "WEB01", Some("root"));
        let other = open(&mut app, "web01", Some("admin"));
        assert!([a, b, other]
            .iter()
            .all(|id| app.any_pane(*id).unwrap().shared));
        let launch = Launch {
            host: "web01".to_owned(),
            user: Some("root".to_owned()),
            connect: Connect::Ssh,
        };
        // The question of "Disconnect all" comes first, naming the connection; Cancel keeps all.
        let _ = app.update(Message::Sharing(Msg::Disconnect(a)));
        let pending = app.w.pending_group.clone().expect("asks first");
        let mut panes = pending.panes.clone();
        panes.sort_unstable();
        assert_eq!(panes, [a, b]);
        assert_eq!(
            (pending.running, pending.action),
            (2, GroupAction::DisconnectAll)
        );
        assert_eq!(pending.end_master, Some(launch.clone()));
        let _ = app.view();
        let _ = app.update(Message::GroupConfirm(CloseMsg::Cancel));
        assert!(app.w.pending_group.is_none());
        assert!([a, b]
            .iter()
            .all(|id| app.any_pane(*id).unwrap().status == Status::Running));
        // Confirmed: both are disconnected, the pane of another login runs on.
        let _ = app.update(Message::Sharing(Msg::Disconnect(b)));
        let _ = app.update(Message::GroupConfirm(CloseMsg::Confirm));
        for id in [a, b] {
            assert_eq!(app.any_pane(id).unwrap().status, Status::Disconnected);
        }
        assert_eq!(app.any_pane(other).unwrap().status, Status::Running);
        // The connection ends with `ssh -O exit` for the same host and login.
        let (program, args) = app.control(ControlOp::Exit, &launch).unwrap();
        let path = format!("ControlPath={}/%C", setup.sockets().display());
        assert_eq!(
            args,
            strings(&["-O", "exit", "-o", &path, "-l", "root", "--", "web01"])
        );
        assert_eq!(sshmux::run_control(&program, &args), Ok(true));
        assert_eq!(setup.recorded_in("control", args.len()), args);
        // Nothing runs over it any more: no question.
        let _ = app.update(Message::Sharing(Msg::Disconnect(a)));
        assert!(app.w.pending_group.is_none());
        // How it went.
        let _ = app.update(Message::Sharing(Msg::Exited {
            target: "root@web01".to_owned(),
            result: Ok(true),
        }));
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Shared connection to root@web01 ended.")
        );
        let _ = app.update(Message::Sharing(Msg::Exited {
            target: "root@web01".to_owned(),
            result: Ok(false),
        }));
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("No shared connection to root@web01 was open.")
        );
        let _ = app.update(Message::Sharing(Msg::Exited {
            target: "root@web01".to_owned(),
            result: Err("ssh did not answer in time.".to_owned()),
        }));
        assert!(app.notices.contains(
            &"Could not end the shared connection to root@web01: ssh did not answer in time."
                .to_owned()
        ));
        // A pane without a shared connection offers nothing.
        let _ = app.update(Message::Sharing(Msg::Disconnect(shell)));
        assert!(app.w.pending_group.is_none());
    }

    /// A pane whose login ssh takes from the configuration (`Host web01 / User root`) and one
    /// that names `root` use the same socket (`%C`): Disconnect on either asks about both.
    #[test]
    fn disconnect_asks_about_panes_whose_login_ssh_chooses() {
        let setup = Setup::new(&[("config", "Host web01\n User root\n")]);
        let mut app = setup.app();
        let from_config = open_with(
            &mut app,
            hosts::Host {
                name: "web01".to_owned(),
                user: Some("root".to_owned()),
                source: hosts::SourceId::SshConfig,
                connect: Connect::Ssh,
            },
            None,
        );
        let named = open(&mut app, "web01", Some("root"));
        let other_host = open(&mut app, "web02", Some("root"));
        let launch_of = |app: &App, id| app.any_pane(id).unwrap().launch.clone().unwrap();
        assert_eq!(launch_of(&app, from_config).user, None, "left to ssh");
        assert_eq!(launch_of(&app, named).user.as_deref(), Some("root"));
        assert!([from_config, named, other_host]
            .iter()
            .all(|id| app.any_pane(*id).unwrap().shared));
        for clicked in [named, from_config] {
            let _ = app.update(Message::Sharing(Msg::Disconnect(clicked)));
            let pending = app.w.pending_group.clone().expect("asks first");
            let mut panes = pending.panes.clone();
            panes.sort_unstable();
            assert_eq!(panes, [from_config, named]);
            assert_eq!(pending.running, 2);
            assert_eq!(pending.tmux, None);
            let _ = app.update(Message::GroupConfirm(CloseMsg::Cancel));
        }
        // The pane that names the login no longer runs, the other one does: still a question.
        let _ = app.disconnect_pane(named);
        assert_eq!(app.any_pane(named).unwrap().status, Status::Disconnected);
        let _ = app.update(Message::Sharing(Msg::Disconnect(named)));
        let pending = app.w.pending_group.clone().expect("asks first");
        assert_eq!(pending.running, 1);
        assert!(pending.panes.contains(&from_config));
        let _ = app.view();
    }

    /// A second click on Reconnect while `ssh -O stop` runs starts nothing more, and a pane
    /// disconnected meanwhile stays disconnected.
    #[test]
    fn reconnect_while_the_stop_runs_connects_once_and_not_after_disconnect() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        let shared = open(&mut app, "web01", None);
        let reconnect = |app: &mut App| {
            let _ = app.update(Message::Connection(
                crate::connection::Msg::ReconnectRunning(shared),
            ));
        };
        let started = app.mux.started.borrow().len();
        reconnect(&mut app);
        reconnect(&mut app);
        let _ = app.update(Message::Sharing(Msg::Stopped(shared)));
        let _ = app.update(Message::Sharing(Msg::Stopped(shared)));
        assert_eq!(app.mux.started.borrow().len(), started + 1);
        assert_eq!(app.any_pane(shared).unwrap().status, Status::Running);
        // Disconnected while the stop runs: it stays so.
        reconnect(&mut app);
        let _ = app.disconnect_pane(shared);
        let _ = app.update(Message::Sharing(Msg::Stopped(shared)));
        assert_eq!(app.mux.started.borrow().len(), started + 1);
        assert_eq!(app.any_pane(shared).unwrap().status, Status::Disconnected);
        let _ = app.update(Message::Connection(crate::connection::Msg::Connect(shared)));
        assert_eq!(app.mux.started.borrow().len(), started + 2);
        // Its ssh ends by itself while the stop runs and it is connected again by hand: the
        // late answer of the stop does not restart the new session.
        reconnect(&mut app);
        app.any_pane_mut(shared).unwrap().status = Status::Ended { code: Some(255) };
        let _ = app.update(Message::Connection(crate::connection::Msg::Connect(shared)));
        assert_eq!(app.mux.started.borrow().len(), started + 3);
        let _ = app.update(Message::Sharing(Msg::Stopped(shared)));
        assert_eq!(app.mux.started.borrow().len(), started + 3);
        assert_eq!(app.any_pane(shared).unwrap().status, Status::Running);
    }

    /// After a network loss every way back to a host whose shared connection was in use stops
    /// that connection first (it may be dead): a group's "Reconnect all", and Disconnect, then
    /// Connect. One stop per connection; the panes connect when it ended.
    #[test]
    fn after_a_network_loss_every_reconnect_stops_the_shared_connection_first() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        let hosts = vec![host("web01", Connect::Ssh), host("web02", Connect::Ssh)];
        let _ = app.open_hosts("g".to_owned(), hosts, None);
        let index = app.w.active;
        let ids = app.group_action_panes(index);
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| app.any_pane(*id).unwrap().shared));
        let net = |vpns: &[&str]| {
            Message::NetProbed(Some(crate::netwatch::NetState {
                online: true,
                vpns: vpns.iter().map(|name| (*name).to_owned()).collect(),
            }))
        };
        let loss = |app: &mut App| {
            let _ = app.update(net(&["wg0"]));
            let _ = app.update(net(&[]));
        };
        let key_of =
            |app: &App, id| sshmux::key(app.any_pane(id).unwrap().launch.as_ref().unwrap());
        loss(&mut app);
        assert!(ids
            .iter()
            .all(|id| app.any_pane(*id).unwrap().net_warning.is_some()));
        let started = app.mux.started.borrow().len();
        let tab = app.w.tabs[index].id;
        let _ = app.update(Message::TabMenu(crate::tabmenu::Message::Choose(
            tab,
            crate::tabmenu::Choice::Group(GroupAction::ReconnectAll),
        )));
        let _ = app.update(Message::GroupConfirm(CloseMsg::Confirm));
        assert_eq!(
            app.mux.started.borrow().len(),
            started,
            "the stops run first"
        );
        for id in &ids {
            let pane = app.any_pane(*id).unwrap();
            assert!(app.waits_for_stop(Waiter::Pane {
                id: *id,
                forced: false
            }));
            assert!(
                pane.net_warning.is_some(),
                "the warning stays until it connects"
            );
        }
        for id in &ids {
            let key = key_of(&app, *id);
            let _ = app.update(Message::Sharing(Msg::StoppedSuspect(key.clone())));
            let _ = app.update(Message::Sharing(Msg::StoppedSuspect(key)));
        }
        assert_eq!(app.mux.started.borrow().len(), started + 2);
        for id in &ids {
            let pane = app.any_pane(*id).unwrap();
            assert_eq!(pane.status, Status::Running);
            assert!(pane.net_warning.is_none());
        }
        // Without another loss nothing is stopped again.
        let _ = app.disconnect_pane(ids[0]);
        let _ = app.update(Message::Connection(crate::connection::Msg::Connect(ids[0])));
        assert_eq!(app.mux.started.borrow().len(), started + 3);
        // Another loss; Disconnect, then Connect (twice): one stop, one new session.
        loss(&mut app);
        let _ = app.disconnect_pane(ids[0]);
        let connect = |app: &mut App| {
            let _ = app.update(Message::Connection(crate::connection::Msg::Connect(ids[0])));
        };
        connect(&mut app);
        connect(&mut app);
        assert_eq!(
            app.mux.started.borrow().len(),
            started + 3,
            "the stop runs first"
        );
        let _ = app.update(Message::Sharing(Msg::StoppedSuspect(key_of(&app, ids[0]))));
        assert_eq!(app.mux.started.borrow().len(), started + 4);
        assert_eq!(app.any_pane(ids[0]).unwrap().status, Status::Running);
        // The other pane's connection is still suspect: its Reconnect button stops it itself,
        // and nothing stops it a second time afterwards.
        let _ = app.update(Message::Connection(
            crate::connection::Msg::ReconnectRunning(ids[1]),
        ));
        let _ = app.update(Message::Sharing(Msg::Stopped(ids[1])));
        assert_eq!(app.mux.started.borrow().len(), started + 5);
        assert!(app.mux.stops.is_empty());
        assert!(!app.mux.suspect.contains(&key_of(&app, ids[1])));
        // A new pane to a host whose shared connection may be dead waits for its stop (it is
        // made disconnected and connects after the message), then shares.
        loss(&mut app);
        let web01 = *ids
            .iter()
            .find(|id| app.any_pane(**id).unwrap().host.as_deref() == Some("web01"))
            .unwrap();
        let started = app.mux.started.borrow().len();
        let fresh = open(&mut app, "web01", None);
        assert_eq!(app.any_pane(fresh).unwrap().status, Status::Disconnected);
        let _ = app.sharing_flush();
        assert_eq!(
            app.mux.started.borrow().len(),
            started,
            "the stop runs first"
        );
        assert!(app.waits_for_stop(Waiter::Pane {
            id: fresh,
            forced: false
        }));
        let _ = app.update(Message::Sharing(Msg::StoppedSuspect(key_of(&app, web01))));
        assert_eq!(app.mux.started.borrow().len(), started + 1);
        assert_eq!(app.any_pane(fresh).unwrap().status, Status::Running);
        assert!(app.any_pane(fresh).unwrap().shared);
        let again = open(&mut app, "web01", None);
        assert!(app.any_pane(again).unwrap().shared);
    }

    /// A shared connection whose panes all ended before the network went away may still
    /// linger (`ControlPersist`): the next connection to it stops it first all the same.
    #[test]
    fn a_lingering_shared_connection_is_stopped_after_a_network_loss() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        let pane = open(&mut app, "web01", None);
        assert!(app.any_pane(pane).unwrap().shared);
        let key = sshmux::key(app.any_pane(pane).unwrap().launch.as_ref().unwrap());
        // No pane runs over it any more when the network goes.
        let _ = app.disconnect_pane(pane);
        let net = |vpns: &[&str]| {
            Message::NetProbed(Some(crate::netwatch::NetState {
                online: true,
                vpns: vpns.iter().map(|name| (*name).to_owned()).collect(),
            }))
        };
        let _ = app.update(net(&["wg0"]));
        let _ = app.update(net(&[]));
        let started = app.mux.started.borrow().len();
        let _ = app.update(Message::Connection(crate::connection::Msg::Connect(pane)));
        assert_eq!(
            app.mux.started.borrow().len(),
            started,
            "the stop runs first"
        );
        let _ = app.update(Message::Sharing(Msg::StoppedSuspect(key)));
        assert_eq!(app.mux.started.borrow().len(), started + 1);
        assert!(app.any_pane(pane).unwrap().shared);
        // A host never shared in this run is not stopped.
        let other = open(&mut app, "web02", None);
        assert!(app.any_pane(other).unwrap().shared);
    }

    #[test]
    fn reconnect_after_a_network_warning_stops_the_shared_connection_first() {
        let setup = Setup::new(&[]);
        let mut app = setup.app();
        let shared = open(&mut app, "web01", None);
        let started = app.mux.started.borrow().len();
        // A shared pane: `ssh -O stop` runs first, the pane connects when it is done.
        let _ = app.update(Message::Connection(
            crate::connection::Msg::ReconnectRunning(shared),
        ));
        assert_eq!(app.mux.started.borrow().len(), started, "not yet");
        let _ = app.update(Message::Sharing(Msg::Stopped(shared)));
        assert_eq!(app.mux.started.borrow().len(), started + 1);
        assert!(app.any_pane(shared).unwrap().shared);
        assert_eq!(app.any_pane(shared).unwrap().status, Status::Running);
        // A pane of its own connects again at once.
        app.settings.hosts.share_except = "own".to_owned();
        let own = open(&mut app, "own01", None);
        assert!(!app.any_pane(own).unwrap().shared);
        let started = app.mux.started.borrow().len();
        let _ = app.update(Message::Connection(
            crate::connection::Msg::ReconnectRunning(own),
        ));
        assert_eq!(app.mux.started.borrow().len(), started + 1);
    }

    #[test]
    fn the_settings_say_why_patina_does_not_share() {
        let setup = Setup::new(&[("config", "Host *\n  ControlMaster auto\n")]);
        assert_eq!(
            setup.app().sharing_note().as_deref(),
            reason_text(Reason::UserConfig)
        );
        let setup = Setup::new(&[("config", "Include ~bob/x\n")]);
        assert_eq!(
            setup.app().sharing_note().as_deref(),
            reason_text(Reason::ConfigUnclear)
        );
        let setup = Setup::new(&[]);
        let app = setup.app();
        assert_eq!(app.sharing_note(), None, "it shares");
        fs::set_permissions(&setup.runtime.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            app.sharing_note().as_deref(),
            reason_text(Reason::NoRuntimeDir)
        );
        fs::set_permissions(&setup.runtime.0, fs::Permissions::from_mode(0o700)).unwrap();
        // The policy's own hint is on the page instead.
        policy::set_policy_for_test(Policy {
            connection_sharing: false,
            ..Policy::unrestricted()
        });
        let setup = Setup::new(&[("config", "ControlPath none\n")]);
        assert_eq!(setup.app().sharing_note(), None);
        policy::set_policy_for_test(Policy::unrestricted());
    }

    #[test]
    fn the_settings_dialog_gets_the_note_when_it_opens() {
        let setup = Setup::new(&[("config", "ControlPersist 1m\n")]);
        let mut app = setup.app();
        // A dialog that reads no real files (as the dialog tests make it).
        app.settings_window = Some(app.w.key);
        app.settings_dialog = Some(crate::settings_ui::State::with_hosts(
            crate::settings_hosts::State::with_paths(None, None),
        ));
        app.open_settings();
        assert_eq!(
            app.settings_dialog
                .as_ref()
                .and_then(|dialog| dialog.hosts.sharing_note.as_deref()),
            reason_text(Reason::UserConfig)
        );
    }

    #[test]
    fn notes_for_what_keeps_patina_from_sharing() {
        assert!(reason_text(Reason::UserConfig)
            .unwrap()
            .contains("leaves it to ssh"));
        assert!(reason_text(Reason::ConfigUnclear).is_some());
        assert!(reason_text(Reason::NoRuntimeDir).is_some());
        assert!(reason_text(Reason::OddPath).is_some());
        for reason in [Reason::Tsh, Reason::Policy, Reason::Off, Reason::Excepted] {
            assert_eq!(reason_text(reason), None);
        }
    }
}
