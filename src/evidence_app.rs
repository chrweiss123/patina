// SPDX-License-Identifier: GPL-3.0-or-later
//! The evidence log in the application (see `evidence/` for the format and `recorder.rs` for
//! the writer): starting and stopping a pane's log (context menu, Ctrl+Shift+Alt+L, palette,
//! REC pill), the automatic start for host patterns (`[recording] auto_hosts`, off by
//! default), what the log's header names, the system policy's `[recording] enabled`, and the
//! clean-up of old logs.
//!
//! The log is fed by the PTY output and the shell-integration marks only: never by keys,
//! pastes, snippets or the broadcast input.

use std::path::PathBuf;
use std::time::Instant;

use iced::Task;

use crate::evidence::{self, format::Header};
use crate::i18n::{self, tr};
use crate::session::PaneId;
use crate::{clock, guard, policy, recorder, snippet_scope};
use crate::{printable, reason_text, App, Message, Pane, RecordingInfo};

/// Whether a pane's evidence log was started automatically in its current session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AutoRecord {
    /// Not yet: its host is compared with the patterns.
    #[default]
    Idle,
    /// It was started automatically (once per session).
    Started,
    /// The user stopped it (or the start failed): not again in this session.
    Stopped,
}

/// Who and where, as the evidence log names it: the pane's name (else its title), and the
/// `user@host` of its prompt, else the host it was opened for, else the ssh/tsh connection in
/// its foreground, else this computer and its user.
pub(crate) fn pane_context(pane: &Pane) -> evidence::Context {
    let name = pane
        .name
        .clone()
        .or_else(|| Some(pane.title.clone()).filter(|title| !title.is_empty()));
    let (host, user) = if let Some(identity) = pane.prompt.current() {
        (Some(identity.host.clone()), Some(identity.user.clone()))
    } else if let Some(launch) = &pane.launch {
        (Some(launch.host.clone()), launch.user.clone())
    } else if let Some(seen) = pane.foreground_connection() {
        (Some(seen.host), seen.user)
    } else {
        (
            Some(snippet_scope::local_hostname().to_owned()),
            crate::hosts::launch::own_user().map(str::to_owned),
        )
    };
    evidence::Context {
        pane: name,
        host,
        user,
    }
    .cleaned()
}

/// The host of `pane` that matches `pattern` (see `guard::is_live`): the one it was opened
/// for, the ssh/tsh connection in its foreground, or the host its prompt shows.
fn auto_host(pane: &Pane, pattern: &str) -> Option<String> {
    [
        pane.host.clone(),
        pane.foreground_connection().map(|seen| seen.host),
        pane.prompt.current().map(|identity| identity.host.clone()),
    ]
    .into_iter()
    .flatten()
    .find(|host| guard::is_live(host, pattern))
}

/// Recording the output of panes: the evidence log.
impl App {
    /// Whether the pane's output could be recorded: its process runs.
    fn pane_recordable(pane: &Pane) -> bool {
        // Never the console of an SSH tunnel (it is hidden and dropped without a stop).
        pane.session.can_record() && pane.status.is_running() && !pane.is_tunnel()
    }

    /// Whether an evidence log can be started for the pane: it is recordable and the system
    /// policy allows evidence logs.
    pub(crate) fn can_record(pane: &Pane) -> bool {
        policy::current().recording_allowed() && Self::pane_recordable(pane)
    }

    /// Whether Ctrl+Shift+Alt+L is taken: the focused pane could be recorded (with the policy
    /// against it the key says so instead of reaching the program).
    pub(crate) fn evidence_shortcut_applies(&self) -> bool {
        Self::pane_recordable(self.focused())
    }

    /// Ctrl+Shift+Alt+L: starts or stops the focused pane's evidence log.
    pub(crate) fn toggle_evidence_log_key(&mut self) -> Task<Message> {
        let id = self.focused().id;
        self.toggle_recording(id)
    }

    /// Changes something about a pane that may add or remove its header row (the REC pill),
    /// and adapts the terminal's size to it.
    pub(crate) fn with_strip_update<R>(
        &mut self,
        id: PaneId,
        change: impl FnOnce(&mut Pane) -> R,
    ) -> Option<R> {
        let metrics = self.metrics;
        let (index, handle) = self.locate(id)?;
        let panes = &mut self.w.tabs[index].panes;
        let maximised = panes.maximized() == Some(handle);
        Some(
            panes
                .get_mut(handle)?
                .change_strip(maximised, metrics, change),
        )
    }

    /// Starts or stops the evidence log of pane `id` (menu, palette, shortcut). Stopping is
    /// always possible; starting needs the system policy's consent.
    pub(crate) fn toggle_recording(&mut self, id: PaneId) -> Task<Message> {
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        if pane.session.is_recording() {
            return self.stop_recording_by_user(id);
        }
        if !policy::current().recording_allowed() {
            self.add_notice(tr("Evidence logs are turned off by the system policy.").to_owned());
            return Task::none();
        }
        self.start_recording(id)
    }

    /// Starts the evidence log of pane `id` in a new file (never overwriting one).
    /// Problems become notices; the pane is never affected by them.
    pub(crate) fn start_recording(&mut self, id: PaneId) -> Task<Message> {
        let Some(pane) = self
            .pane_by_id(id)
            .filter(|pane| Self::can_record(pane) && !pane.session.is_recording())
        else {
            return Task::none();
        };
        let label = pane
            .name
            .clone()
            .or_else(|| pane.host.clone())
            .unwrap_or_default();
        let context = pane_context(pane);
        let folder = match self.recording_folder_checked() {
            Ok(folder) => folder,
            Err(err) => {
                if let Some(err) = err {
                    self.recording_start_failed(&err);
                }
                return Task::none();
            }
        };
        self.sweep_recordings_if_due(Instant::now());
        let now = clock::now_millis();
        let (file, path) =
            match recorder::create_file(&folder, &recorder::file_name(&label, now / 1000)) {
                Ok(created) => created,
                Err(err) => {
                    self.recording_start_failed(&err);
                    return Task::none();
                }
            };
        let shown = printable(&recorder::display_path(
            &path,
            self.recording_env.home.as_deref(),
        ));
        let started_notice = i18n::fill(
            tr("Evidence log: {path}. It holds commands and output with UTC times (never keystrokes) and may contain secrets shown on screen."),
            &[("path", &shown)],
        );
        let started = self.with_strip_update(id, |pane| {
            let header = Header::new(now, &context);
            let result = pane.session.start_recording(Box::new(file), header);
            if result.is_ok() {
                pane.recording = Some(RecordingInfo {
                    path: path.clone(),
                    started_notice: started_notice.clone(),
                });
            }
            result
        });
        match started {
            Some(Ok(())) => {
                self.add_notice(started_notice);
                // No file name: it contains the pane's label, which can be `user@host`.
                log::info!("recording started");
            }
            Some(Err(err)) => {
                // The empty file is of no use.
                let _ = std::fs::remove_file(&path);
                self.recording_start_failed(&err);
            }
            None => {}
        }
        Task::none()
    }

    fn recording_start_failed(&mut self, err: &std::io::Error) {
        log::warn!("could not start a recording: {}", err.kind());
        let reason = reason_text(&recorder::reason_of(err));
        self.add_notice(i18n::fill(
            tr("Could not start the evidence log: {reason}."),
            &[("reason", &reason)],
        ));
    }

    /// The user stops pane `id`'s evidence log (menu, palette, shortcut, REC pill): it is not
    /// started automatically again in this session.
    pub(crate) fn stop_recording_by_user(&mut self, id: PaneId) -> Task<Message> {
        if let Some(pane) = self.pane_mut(id) {
            if pane.session.is_recording() {
                pane.auto_record = AutoRecord::Stopped;
            }
        }
        self.stop_recording(id)
    }

    /// Stops the evidence log of pane `id` (also called when it ended by itself): the file is
    /// finished and a notice says where it is.
    pub(crate) fn stop_recording(&mut self, id: PaneId) -> Task<Message> {
        let ended = self
            .with_strip_update(id, |pane| {
                let reason = pane.session.stop_recording()?;
                Some((reason, pane.recording.take()))
            })
            .flatten();
        let Some((reason, info)) = ended else {
            return Task::none();
        };
        let Some(info) = info else {
            return Task::none();
        };
        self.notices.retain(|notice| *notice != info.started_notice);
        let shown = printable(&recorder::display_path(
            &info.path,
            self.recording_env.home.as_deref(),
        ));
        // The log never gets the file name: it contains the pane's label, which can be `user@host`.
        match reason {
            None => {
                log::info!("recording saved");
                self.add_notice(i18n::fill(
                    tr("Evidence log saved: {path}"),
                    &[("path", &shown)],
                ));
            }
            Some(reason) => {
                log::warn!("recording stopped early: {reason}");
                self.add_notice(i18n::fill(
                    tr("Evidence log stopped: {reason}. Saved so far: {path}"),
                    &[("reason", &reason_text(&reason)), ("path", &shown)],
                ));
            }
        }
        Task::none()
    }

    /// Starts the evidence log of pane `id` when one of its hosts matches `[recording]
    /// auto_hosts`: once per session, never after the user stopped it, never against the
    /// policy. A notice says why it started.
    pub(crate) fn auto_record_if_due(&mut self, id: PaneId) -> Task<Message> {
        let pattern = self.settings.recording.auto_hosts.trim().to_owned();
        if pattern.is_empty() || !policy::current().recording_allowed() {
            return Task::none();
        }
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        if pane.auto_record != AutoRecord::Idle
            || pane.session.is_recording()
            || !Self::can_record(pane)
        {
            return Task::none();
        }
        let Some(host) = auto_host(pane, &pattern) else {
            return Task::none();
        };
        let task = self.start_recording(id);
        let started = self
            .pane_by_id(id)
            .is_some_and(|pane| pane.session.is_recording());
        if let Some(pane) = self.pane_mut(id) {
            // A start that failed is not tried on every tick again (its notice said why).
            pane.auto_record = if started {
                AutoRecord::Started
            } else {
                AutoRecord::Stopped
            };
        }
        if started {
            self.add_notice(i18n::fill(
                tr("Evidence log started automatically for {host}."),
                &[("host", &printable(&host))],
            ));
        }
        task
    }

    /// The automatic start for every pane of every window (the housekeeping tick; a host
    /// pane is also looked at when it connects).
    pub(crate) fn auto_record_panes(&mut self) {
        if self.settings.recording.auto_hosts.trim().is_empty() {
            return;
        }
        self.for_each_window(|app| {
            let ids: Vec<PaneId> = app
                .w
                .tabs
                .iter()
                .flat_map(|tab| tab.panes.iter())
                .filter(|(_, pane)| {
                    pane.auto_record == AutoRecord::Idle && !pane.session.is_recording()
                })
                .map(|(_, pane)| pane.id)
                .collect();
            for id in ids {
                let _ = app.auto_record_if_due(id);
            }
        });
    }

    /// Whether the automatic start needs the housekeeping tick.
    pub(crate) fn auto_record_wanted(&self) -> bool {
        !self.settings.recording.auto_hosts.trim().is_empty()
    }

    /// Deletes old recordings (`recording.keep_days`, 0: never) in the background: at start,
    /// then at most once a day, and after a change once the new value has settled (see
    /// `recorder::SweepPlan`); checked when the settings are applied, on the housekeeping tick
    /// and when a recording starts. Running recordings are never deleted.
    pub(crate) fn sweep_recordings_if_due(&mut self, now: Instant) {
        let days = self.settings.recording.keep_days;
        let editing = self.settings_dialog.is_some();
        if !self.recording_sweep.due(days, now, editing) || days == 0 {
            return;
        }
        let (Some(folder), _) =
            recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env)
        else {
            return;
        };
        let running: Vec<PathBuf> = self
            .windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter())
            .filter_map(|(_, pane)| pane.recording.as_ref().map(|info| info.path.clone()))
            .collect();
        let spawned = std::thread::Builder::new()
            .name("patina-sweep".into())
            .spawn(move || {
                match recorder::sweep(&folder, days, std::time::SystemTime::now(), &running) {
                    Ok(0) => {}
                    Ok(count) => log::info!("{count} old recording(s) deleted"),
                    Err(err) => log::warn!(
                        "old recordings were not cleaned up: {}",
                        recorder::reason_of(&err)
                    ),
                }
            });
        if spawned.is_err() {
            log::warn!("old recordings were not cleaned up: no thread");
        }
    }

    /// Finishes the recordings of the panes of tab `index` (the tab closes).
    pub(crate) fn stop_recordings_in_tab(&mut self, index: usize) {
        let ids: Vec<PaneId> = self.w.tabs[index]
            .panes
            .iter()
            .filter(|(_, pane)| pane.session.is_recording())
            .map(|(_, pane)| pane.id)
            .collect();
        for id in ids {
            let _ = self.stop_recording(id);
        }
    }

    /// Finishes every recording (the window closes).
    pub(crate) fn stop_all_recordings(&mut self) {
        // All writers are told first, so the waiting for them overlaps.
        for tab in self.windows().flat_map(|win| &win.tabs) {
            tab.panes
                .iter()
                .for_each(|(_, pane)| pane.session.signal_stop_recording());
        }
        self.for_each_window(|app| {
            for index in 0..app.w.tabs.len() {
                app.stop_recordings_in_tab(index);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::AutoRecord;
    use crate::palette_entries::{self, Command};
    use crate::policy::{self, Policy};
    use crate::session::PaneId;
    use crate::test_env::key_press as press;
    use crate::{recorder, App, Message};

    /// An app whose evidence logs go below `dir` (never into the real documents folder).
    fn app_in(dir: &Path) -> App {
        let mut app = crate::test_env::app();
        app.recording_env = recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        app
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(press(
                Key::Character(s.as_str().into()),
                Modifiers::empty(),
                Some(&s),
            ));
        }
    }

    fn enter(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
    }

    /// Ctrl+Shift+Alt+L.
    fn shortcut(app: &mut App) {
        let _ = app.update(press(
            Key::Character("L".into()),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
            None,
        ));
    }

    /// Waits until a line of the focused pane's screen (not the typed command) satisfies `test`.
    fn wait_for_line(app: &App, test: impl Fn(&str) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            let screen = app.focused().session.visible_text();
            if screen.lines().any(|line| test(line.trim_end())) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn log_path(app: &App, id: PaneId) -> PathBuf {
        app.pane_by_id(id)
            .and_then(|pane| pane.recording.as_ref())
            .expect("the pane records")
            .path
            .clone()
    }

    fn start_entries(app: &App) -> Vec<String> {
        palette_entries::build(&app.palette_snapshot())
            .into_iter()
            .filter(|entry| entry.command == Command::ToggleRecording)
            .map(|entry| entry.title)
            .collect()
    }

    #[test]
    fn the_shortcut_starts_and_stops_a_log_of_commands_and_output() {
        let dir = crate::test_dir::TempDir::sub("evidence-shortcut");
        let mut app = app_in(&dir);
        let id = app.focused().id;
        shortcut(&mut app);
        assert!(app.focused().session.is_recording(), "{:?}", app.notices);
        let path = log_path(&app, id);
        // Unmarked output, then a command between shell-integration marks.
        type_text(&mut app, "echo evidence-$((6*7))");
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line == "evidence-42"));
        type_text(
            &mut app,
            "printf '\\033]133;A\\007root@db-live-1:~# \\033]133;B\\007'; read cmd; \
             printf '\\033]133;C\\007out-%s\\n\\033]133;D;0\\007' $((40+2))",
        );
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line.ends_with("root@db-live-1:~#")));
        type_text(&mut app, "ls -la");
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line == "out-42"));
        shortcut(&mut app);
        assert!(!app.focused().session.is_recording());
        assert_eq!(
            app.focused().auto_record,
            AutoRecord::Stopped,
            "stopped by hand"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Patina evidence log 1\n"), "{text}");
        let lines: Vec<&str> = text.lines().collect();
        let has = |suffix: &str| lines.iter().any(|line| line.ends_with(suffix));
        assert!(has(" | evidence-42"), "{text}");
        assert!(has(" $ ls -la"), "{text}");
        assert!(has(" | out-42"), "{text}");
        assert!(has(" @ host db-live-1"), "{text}");
        assert!(
            lines.iter().any(|line| line.contains(" = 0 ")),
            "the exit status: {text}"
        );
        assert!(lines.last().unwrap().starts_with("# Ended: 20"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_at_a_password_prompt_never_reaches_the_log() {
        let dir = crate::test_dir::TempDir::sub("evidence-secret");
        let mut app = app_in(&dir);
        let id = app.focused().id;
        let _ = app.run_command(Command::ToggleRecording);
        let path = log_path(&app, id);
        // A program that echoes what is typed (the worst case), and one that does not.
        type_text(
            &mut app,
            "printf 'Pass''word: '; read pw; echo after-prompt",
        );
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line.starts_with("Password:")));
        type_text(&mut app, "hunter2-echoed");
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line == "after-prompt"));
        type_text(
            &mut app,
            "stty -echo; printf 'Pass''phrase: '; read pw; stty echo; echo; echo after-silent",
        );
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line.starts_with("Passphrase:")));
        type_text(&mut app, "hunter2-silent");
        enter(&mut app);
        assert!(wait_for_line(&app, |line| line == "after-silent"));
        let _ = app.run_command(Command::ToggleRecording);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.contains("Password:"), "{text}");
        assert!(
            text.contains(crate::evidence::format::NOTE_SECRET),
            "{text}"
        );
        assert!(text.contains(" | after-prompt"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_starts_by_itself_for_matching_hosts_once_per_session() {
        let dir = crate::test_dir::TempDir::sub("evidence-auto");
        let mut app = app_in(&dir);
        let id = app.focused().id;
        // Off by default.
        app.auto_record_panes();
        assert!(!app.focused().session.is_recording());
        app.settings.recording.auto_hosts = "web-*, *-live-*".into();
        app.auto_record_panes();
        assert!(!app.focused().session.is_recording(), "no host matches");
        app.focused_mut().host = Some("db-live-1".into());
        app.auto_record_panes();
        assert!(app.focused().session.is_recording());
        assert_eq!(app.focused().auto_record, AutoRecord::Started);
        assert!(
            app.notices
                .iter()
                .any(|notice| notice == "Evidence log started automatically for db-live-1."),
            "{:?}",
            app.notices
        );
        // Stopped by hand: not again in this session.
        let path = log_path(&app, id);
        let _ = app.update(Message::RecordingStop(id));
        assert!(!app.focused().session.is_recording());
        app.auto_record_panes();
        assert!(!app.focused().session.is_recording());
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_system_policy_can_turn_evidence_logs_off() {
        let dir = crate::test_dir::TempDir::sub("evidence-policy");
        let mut app = app_in(&dir);
        assert_eq!(start_entries(&app), ["Start evidence log"]);
        policy::set_policy_for_test(Policy {
            recording: false,
            ..Policy::unrestricted()
        });
        assert!(start_entries(&app).is_empty(), "no entry to start");
        shortcut(&mut app);
        assert!(!app.focused().session.is_recording());
        assert!(
            app.notices
                .iter()
                .any(|notice| notice == "Evidence logs are turned off by the system policy."),
            "{:?}",
            app.notices
        );
        app.settings.recording.auto_hosts = "*".into();
        app.focused_mut().host = Some("db-live-1".into());
        app.auto_record_panes();
        assert!(!app.focused().session.is_recording());
        assert_eq!(app.focused().auto_record, AutoRecord::Idle);
        policy::set_policy_for_test(Policy::unrestricted());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
