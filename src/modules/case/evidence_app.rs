// SPDX-License-Identifier: GPL-3.0-or-later
//! The evidence log in the application (see `evidence/` for the format and `recorder.rs` for
//! the writer): starting and stopping a pane's log (context menu, Ctrl+Shift+Alt+L, palette,
//! REC pill), the automatic start for host patterns (`[recording] auto_hosts`, off by
//! default), what the log's header names, the system policy's `[recording] enabled`, and the
//! clean-up of old logs. Then the card "Evidence logs" (`evidence_list.rs`: list, search,
//! export) and "Copy block as evidence", whose work runs in the background.
//!
//! The log is fed by the PTY output and the shell-integration marks only: never by keys,
//! pastes, snippets or the broadcast input. Logs are only read here, never changed; a log is
//! shown in a pane through a temporary copy (see `comfort_app::open_text_in_pane`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::comfort_app::Viewed;
use crate::focus::{self, Scope};
use crate::i18n::{self, fill, tr};
use crate::modules::case::evidence::export::{
    self, BlockEvidence, ExportOptions, Format, Meta, Rendered,
};
use crate::modules::case::evidence::redact::{self, Category};
use crate::modules::case::evidence::{self as evidence, format, format::Header, store};
use crate::modules::case::evidence_list::{self, ExportView, Listing, Msg};
use crate::session::PaneId;
use crate::{blocks, clock, guard, menu, recorder, snippet_scope, updater};
use crate::{printable, reason_text, App, Message, Pane, RecordingInfo};

/// Bytes of the clipboard's limit kept for the header and command of "Copy block as
/// evidence" (its output is cut before).
const BLOCK_EVIDENCE_ROOM: usize = 256 << 10;

/// How long the search waits after the last key before it runs.
const SEARCH_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

/// The card "Evidence logs" and the answers of its work in the background.
#[derive(Clone)]
pub(crate) enum Event {
    Ui(Msg),
    /// The logs of the folder (or why they could not be listed).
    Listed(Result<Arc<Vec<store::Summary>>, String>),
    /// The pause after typing is over for the search of this number.
    SearchDue(u64),
    Searched(u64, Arc<store::Searched>),
    /// A log for the export was read.
    Loaded(PathBuf, Result<Arc<format::Log>, String>),
    /// The export of this number is rendered, with the log's name as the view shows it.
    Rendered(u64, Arc<Rendered>, String),
    /// The export of this number without redaction ("Show original briefly").
    Original(u64, Arc<Rendered>),
    /// An export was saved (its path), or why not.
    Saved(Result<PathBuf, String>),
    /// A log to show in a pane: its name, its text and whether it was cut; or why not.
    Viewed(Result<Arc<(String, String, bool)>, String>),
    /// A command block as evidence, and whether its output was cut.
    BlockReady(Arc<Rendered>, bool),
    /// The work in the background ended without an answer.
    Aborted(String),
}

/// The redaction settings of `[recording]` for the categories `categories`.
fn redact_options(categories: &[Category], patterns: &[String]) -> redact::Options {
    redact::Options {
        categories: categories.iter().copied().collect(),
        custom: redact::compile_custom(patterns).0,
        ..redact::Options::default()
    }
}

/// How many own patterns the redaction skips because they do not compile (0 when own patterns
/// are not ticked), for the export view and the copy to say so.
fn skipped_patterns(categories: &[Category], patterns: &[String]) -> usize {
    if categories.contains(&Category::Custom) {
        redact::compile_custom(patterns).1.len()
    } else {
        0
    }
}

/// The label of an export's file name: the log's pane, else its host, else "log".
fn export_label(log: &format::Log) -> String {
    log.header
        .pane
        .clone()
        .or_else(|| log.header.host.clone())
        .unwrap_or_else(|| "log".to_owned())
}

/// The label of a redacted export's file name: [`export_label`], unless the redaction chosen
/// for the export changes it (a host, user or own pattern in it): then "log", so the file
/// name does not give away what the text hides.
fn redacted_label(log: &format::Log, mut options: redact::Options) -> String {
    let label = export_label(log);
    let (hosts, users) = format::hosts_and_users(log);
    options.known_hosts.extend(hosts);
    options.known_users.extend(users);
    if redact::Redactor::new(options).line(&label) == label {
        label
    } else {
        "log".to_owned()
    }
}

/// The file name of a log as the export view shows it: as it is, unless the redaction chosen
/// changes its label (the part before the time) or the label of a saved export
/// ([`redacted_label`]): then the label is "log", as in the name of a saved export.
fn shown_log_name(log: &format::Log, name: &str, options: redact::Options) -> String {
    // `<label>-<YYYYmmdd>-<HHMMSS>.log`
    let mut pieces = name.rsplitn(3, '-');
    let (time, day, label) = (pieces.next(), pieces.next(), pieces.next());
    let mut known = options.clone();
    let (hosts, users) = format::hosts_and_users(log);
    known.known_hosts.extend(hosts);
    known.known_users.extend(users);
    let changes = |text: &str| redact::Redactor::new(known.clone()).line(text) != text;
    let hidden = redacted_label(log, options) != export_label(log);
    match (time, day, label) {
        (Some(time), Some(day), Some(label)) => {
            if hidden || changes(label) {
                format!("log-{day}-{time}")
            } else {
                name.to_owned()
            }
        }
        _ if hidden || changes(name) => "log".to_owned(),
        _ => name.to_owned(),
    }
}

/// The rendering of the export view (in the background): the export and the log's name as
/// shown. A stopped rendering's (empty) result has an older number: it is not taken.
fn export_rendering(
    log: &format::Log,
    chosen: Option<&[usize]>,
    name: &str,
    options: &ExportOptions,
    lang: i18n::Lang,
    cancel: &std::sync::atomic::AtomicBool,
) -> (Rendered, String) {
    let shown = shown_log_name(log, name, options.redact.clone());
    let rendered =
        export::render_until(log, chosen, options, &Meta::now(lang), cancel).unwrap_or_default();
    (rendered, shown)
}

/// The name of a log's viewer pane: its pane or host, else the file name.
fn viewer_name(log: &format::Log, path: &std::path::Path) -> String {
    log.header
        .pane
        .clone()
        .or_else(|| log.header.host.clone())
        .unwrap_or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

/// The reason of an error of the folder or a file, in the current language.
fn io_reason(err: &std::io::Error) -> String {
    reason_text(&recorder::reason_of(err))
}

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
    let foreground = pane.foreground_connection();
    let prompt = pane.prompt.current().filter(|_| {
        prompt_names_the_pane(
            pane.prompt.fresh(),
            pane.launch.is_some(),
            foreground.is_some(),
        )
    });
    let (host, user) = if let Some(identity) = prompt {
        (Some(identity.host.clone()), Some(identity.user.clone()))
    } else if let Some(launch) = &pane.launch {
        (Some(launch.host.clone()), launch.user.clone())
    } else if let Some(seen) = foreground {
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

/// Whether the newest prompt's `user@host` says where a pane is: not while it is stale (its
/// command runs) and that command is an ssh/tsh connection the pane's own shell started
/// (`connection`): the prompt is then the one the connection was started from. In a pane
/// opened for a host the connection in the foreground is that pane's own and says no more.
fn prompt_names_the_pane(fresh: bool, launched: bool, connection: bool) -> bool {
    fresh || launched || !connection
}

/// The first `user@host` in a block's own prompt text (each row read as a marked prompt).
fn prompt_identity(text: &str) -> Option<crate::userhost::Identity> {
    text.lines().find_map(|row| {
        let chars: Vec<char> = row.chars().collect();
        crate::userhost::parse_marked(&chars).map(|found| found.identity)
    })
}

/// Who and where for "Copy block as evidence": the pane's name, and the `user@host` of the
/// block's own prompt (`prompt`, its text); without one, the host the pane was opened for
/// while no prompt of it showed a `user@host`; else no host and no user. Never the newest
/// prompt's: the block may have run before an ssh to another host, or after it ended.
pub(crate) fn block_context(pane: &Pane, prompt: Option<&str>) -> evidence::Context {
    let mut context = pane_context(pane);
    let (host, user) = match (prompt.and_then(prompt_identity), &pane.launch) {
        (Some(identity), _) => (Some(identity.host), Some(identity.user)),
        (None, Some(launch)) if pane.prompt.current().is_none() => {
            (Some(launch.host.clone()), launch.user.clone())
        }
        (None, _) => (None, None),
    };
    context.host = host;
    context.user = user;
    context.cleaned()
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
    pub(crate) fn pane_recordable(pane: &Pane) -> bool {
        // Never the console of an SSH tunnel (it is hidden and dropped without a stop).
        pane.session.can_record() && pane.status.is_running() && !pane.is_tunnel()
    }

    /// Whether an evidence log can be started for the pane: it is recordable and the system
    /// policy allows evidence logs.
    pub(crate) fn can_record(pane: &Pane) -> bool {
        crate::rights_app::would_allow("evidence.record", None) && Self::pane_recordable(pane)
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
        if !crate::rights_app::allowed("evidence.record", None) {
            self.add_notice(tr("Evidence logs are turned off by the system policy.").to_owned());
            return Task::none();
        }
        self.start_recording(id)
    }

    /// Starts the evidence log of pane `id` in a new file (never overwriting one).
    /// Problems become notices; the pane is never affected by them.
    pub(crate) fn start_recording(&mut self, id: PaneId) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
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
            tr("Could not start the evidence log: {reason}"),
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
        if !self.case_on() {
            return Task::none();
        }
        let pattern = self.settings.recording.auto_hosts.trim().to_owned();
        if pattern.is_empty() || !crate::rights_app::would_allow("evidence.record", None) {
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
        if !self.case_on() || self.settings.recording.auto_hosts.trim().is_empty() {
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
        self.case_on() && !self.settings.recording.auto_hosts.trim().is_empty()
    }

    /// Deletes old recordings (`recording.keep_days`, 0: never) in the background: at start,
    /// then once a day (also counting the time the computer slept), and after a change once the
    /// new value has settled (see `recorder::SweepPlan`); checked when the settings are applied,
    /// on the housekeeping tick (which runs while `keep_days` is set) and when a recording starts. Running recordings are never deleted.
    pub(crate) fn sweep_recordings_if_due(&mut self, now: Instant) {
        // Off, the module leaves the folder alone: its logs stay as they are.
        if !self.case_on() {
            return;
        }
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

/// The card "Evidence logs" and "Copy block as evidence".
impl App {
    /// The paths of the logs being written now.
    fn running_logs(&self) -> Vec<PathBuf> {
        self.windows()
            .flat_map(|win| &win.tabs)
            .flat_map(|tab| tab.panes.iter())
            .filter_map(|(_, pane)| pane.recording.as_ref().map(|info| info.path.clone()))
            .collect()
    }

    /// Runs `work` on a thread; its event comes back to this window.
    fn evidence_work(&self, work: impl FnOnce() -> Event + Send + 'static) -> Task<Message> {
        let key = self.w.key;
        Task::perform(updater::blocking(work), move |result| {
            let event = result.unwrap_or_else(Event::Aborted);
            Message::For(key, Box::new(Message::Evidence(event)))
        })
    }

    /// Opens the card "Evidence logs" (palette, settings): the folder is listed in the
    /// background. The folder is not created or changed for it.
    pub(crate) fn open_evidence_logs(&mut self) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::EvidenceLogs);
        let (folder, _) =
            recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env);
        let shown = folder
            .as_ref()
            .map(|folder| {
                printable(&recorder::display_path(
                    folder,
                    self.recording_env.home.as_deref(),
                ))
            })
            .unwrap_or_default();
        let mut card = evidence_list::State::new(shown);
        // The keys start in the search field (the first control); Tab goes on from there.
        card.focus = focus::Ring::starting_at(0);
        let task = match folder {
            Some(folder) => {
                let running = self.running_logs();
                self.evidence_work(move || {
                    Event::Listed(
                        store::list(&folder, &running)
                            .map(Arc::new)
                            .map_err(|err| io_reason(&err)),
                    )
                })
            }
            None => {
                card.listing = Listing::Failed(
                    tr("No folder for recordings could be found (no home folder).").to_owned(),
                );
                Task::none()
            }
        };
        self.w.evidence_logs = Some(card);
        Task::batch([
            task,
            iced::widget::operation::focus(evidence_list::text_id()),
        ])
    }

    pub(super) fn close_evidence_logs(&mut self) -> Task<Message> {
        self.w.evidence_logs = None;
        focus::clear(Scope::EvidenceLogs);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    /// Keys while the card is open.
    pub(crate) fn evidence_logs_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        let Some(card) = self.w.evidence_logs.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        if !matches!(message, Some(Msg::Reveal(true))) {
            // Any other key ends "Show original briefly".
            if let Some(view) = card.export.as_mut() {
                view.end_reveal();
            }
        }
        let task = task.map(|msg| Message::Evidence(Event::Ui(msg)));
        match message {
            Some(message) => Task::batch([task, self.evidence_ui(message)]),
            None => task,
        }
    }

    /// A message of the card or an answer of its work.
    pub(crate) fn evidence_event(&mut self, event: Event) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        match event {
            Event::Ui(msg) => return self.evidence_ui(msg),
            Event::Listed(result) => {
                if let Some(card) = self.w.evidence_logs.as_mut() {
                    card.listing = match result {
                        Ok(logs) => Listing::Ready(logs),
                        Err(reason) => Listing::Failed(fill(
                            tr("Could not read the folder: {reason}"),
                            &[("reason", &reason)],
                        )),
                    };
                }
                // Typed while the list was read.
                return self.evidence_search();
            }
            Event::SearchDue(generation) => {
                if self
                    .w
                    .evidence_logs
                    .as_ref()
                    .is_some_and(|card| card.generation == generation)
                {
                    return self.evidence_search();
                }
            }
            Event::Searched(generation, searched) => {
                if let Some(card) = self
                    .w
                    .evidence_logs
                    .as_mut()
                    .filter(|card| card.generation == generation)
                {
                    card.searching = false;
                    card.limit_reached = searched.limit_reached;
                    card.found = Some(searched.found.clone());
                }
            }
            Event::Loaded(path, result) => {
                if let Some(view) = self.export_view().filter(|view| view.path == path) {
                    if let Ok(log) = &result {
                        view.parts = format::parts(log);
                    }
                    view.log = Some(result);
                    return self.evidence_render();
                }
            }
            Event::Rendered(generation, rendered, name) => {
                if let Some(view) = self
                    .export_view()
                    .filter(|view| view.generation == generation)
                {
                    view.shown = Some(evidence_list::Shown {
                        redact: view.redact.clone(),
                        name,
                        rendered: Arc::clone(&rendered),
                    });
                    view.rendered = Some(rendered);
                }
            }
            Event::Original(generation, original) => {
                if let Some(view) = self
                    .export_view()
                    .filter(|view| view.reveal && view.original_generation == generation)
                {
                    view.original = Some(original);
                }
            }
            Event::Saved(result) => match result {
                Ok(path) => {
                    let shown = printable(&recorder::display_path(
                        &path,
                        self.recording_env.home.as_deref(),
                    ));
                    log::info!("evidence saved");
                    self.add_notice(fill(tr("Evidence saved: {path}"), &[("path", &shown)]));
                }
                Err(reason) => self.add_notice(fill(
                    tr("Could not save the evidence: {reason}"),
                    &[("reason", &reason)],
                )),
            },
            Event::Viewed(result) => match result {
                Ok(viewed) => {
                    let (name, text, cut) = &*viewed;
                    if *cut {
                        self.add_notice(
                            tr("The log is larger than 64 MB; only the first 64 MB are used.")
                                .to_owned(),
                        );
                    }
                    let close = self.close_evidence_logs();
                    let near = self.focused().id;
                    let title = fill(tr("Log: {name}"), &[("name", name)]);
                    if self.open_text_in_pane(near, &title, text, Viewed::Log, None) {
                        log::info!("evidence log opened in a new pane");
                    }
                    return close;
                }
                Err(reason) => self.add_notice(fill(
                    tr("Could not read the log: {reason}"),
                    &[("reason", &reason)],
                )),
            },
            Event::BlockReady(rendered, cut) => {
                // The cut is named only when the block is really copied (a too large one is
                // not, and `copy_evidence` says so instead).
                if cut && rendered.text.len() <= export::MAX_CLIPBOARD {
                    self.add_notice(
                        tr("The output is larger than 10 MB; only the first 10 MB were copied.")
                            .to_owned(),
                    );
                }
                return self.copy_evidence(&rendered);
            }
            Event::Aborted(reason) => self.add_notice(reason),
        }
        Task::none()
    }

    /// The open export view of this window's card.
    fn export_view(&mut self) -> Option<&mut ExportView> {
        self.w
            .evidence_logs
            .as_mut()
            .and_then(|card| card.export.as_mut())
    }

    fn evidence_ui(&mut self, msg: Msg) -> Task<Message> {
        let redact = self.settings.recording.redact.clone();
        let Some(card) = self.w.evidence_logs.as_mut() else {
            return Task::none();
        };
        if !matches!(msg, Msg::Reveal(true)) {
            // The original is shown only while its control is held: any other action (or
            // its release) ends it.
            if let Some(view) = card.export.as_mut() {
                view.end_reveal();
            }
        }
        match msg {
            Msg::Close => return self.close_evidence_logs(),
            Msg::Reveal(true) => return self.evidence_reveal(),
            Msg::Reveal(false) => {}
            Msg::Text(text) => {
                card.text = text;
                return self.evidence_search_later();
            }
            Msg::Host(host) => {
                card.host = host;
                return self.evidence_search_later();
            }
            Msg::Period(period) => {
                card.period = period;
                return self.evidence_search();
            }
            Msg::From(text) => {
                card.from = text;
                return self.evidence_search_later();
            }
            Msg::To(text) => {
                card.to = text;
                return self.evidence_search_later();
            }
            Msg::Open(path) => {
                let lang = i18n::language();
                return self.evidence_work(move || {
                    let viewed = store::read_log(&path).map(|log| {
                        let options = ExportOptions {
                            format: Format::Text,
                            line_times: true,
                            redact: redact::Options::default(),
                        };
                        let rendered = export::render(&log, &[], &options, &Meta::now(lang));
                        Arc::new((viewer_name(&log, &path), rendered.text, log.cut))
                    });
                    Event::Viewed(viewed.map_err(|err| io_reason(&err)))
                });
            }
            Msg::Export(path) => {
                card.export = Some(ExportView::new(path.clone(), &redact));
                card.focus.reset();
                return self.evidence_work(move || {
                    let log = store::read_log(&path)
                        .map(Arc::new)
                        .map_err(|err| io_reason(&err));
                    Event::Loaded(path, log)
                });
            }
            Msg::Back => {
                card.export = None;
                card.focus.reset();
            }
            Msg::Format(format) => {
                if let Some(view) = card.export.as_mut() {
                    view.format = format;
                }
                return self.evidence_render();
            }
            Msg::LineTimes(on) => {
                if let Some(view) = card.export.as_mut() {
                    view.line_times = on;
                }
                return self.evidence_render();
            }
            Msg::Redact(category, on) => {
                if let Some(view) = card.export.as_mut() {
                    if on {
                        view.redact.insert(category);
                    } else {
                        view.redact.remove(&category);
                    }
                }
                return self.evidence_render();
            }
            Msg::Whole(on) => {
                if let Some(view) = card.export.as_mut() {
                    view.chosen = if on {
                        None
                    } else {
                        Some(std::collections::BTreeSet::new())
                    };
                }
                return self.evidence_render();
            }
            Msg::Part(index, on) => {
                if let Some(view) = card.export.as_mut() {
                    view.choose(index, on);
                }
                return self.evidence_render();
            }
            Msg::Copy => {
                let rendered = card.export.as_ref().and_then(|view| view.rendered.clone());
                if let Some(rendered) = rendered {
                    if rendered.cut {
                        self.add_notice(
                            tr("The log is larger than 64 MB; only the first 64 MB are used.")
                                .to_owned(),
                        );
                    }
                    return self.copy_evidence(&rendered);
                }
            }
            Msg::Save => return self.save_evidence(),
        }
        Task::none()
    }

    /// Starts the search after the pause (if nothing was typed meanwhile).
    fn evidence_search_later(&mut self) -> Task<Message> {
        let Some(card) = self.w.evidence_logs.as_mut() else {
            return Task::none();
        };
        let (generation, _) = card.next_search();
        let key = self.w.key;
        Task::perform(
            updater::blocking(|| std::thread::sleep(SEARCH_PAUSE)),
            move |_| {
                Message::For(
                    key,
                    Box::new(Message::Evidence(Event::SearchDue(generation))),
                )
            },
        )
    }

    /// Searches the listed logs for the text and the host (in the background; one that runs
    /// stops). Without either the list shows every log of the period.
    fn evidence_search(&mut self) -> Task<Message> {
        let Some(card) = self.w.evidence_logs.as_mut() else {
            return Task::none();
        };
        let query = card.query(clock::now_millis());
        let (generation, cancel) = card.next_search();
        let Listing::Ready(logs) = &card.listing else {
            return Task::none();
        };
        if query.is_empty() {
            card.found = None;
            card.searching = false;
            card.limit_reached = false;
            return Task::none();
        }
        let logs = Arc::clone(logs);
        card.searching = true;
        self.evidence_work(move || {
            Event::Searched(generation, Arc::new(store::search(&logs, &query, &cancel)))
        })
    }

    /// Renders the export with the current choices in the background (with no part chosen
    /// too: the list of parts shows their commands as the export would).
    fn evidence_render(&mut self) -> Task<Message> {
        let patterns = self.settings.recording.redact_patterns.clone();
        let lang = i18n::language();
        let Some(view) = self.export_view() else {
            return Task::none();
        };
        // The rendering for the choices before stops.
        let (generation, cancel) = view.next_render();
        view.rendered = None;
        let Some(Ok(log)) = &view.log else {
            return Task::none();
        };
        let log = Arc::clone(log);
        let chosen = view.chosen_parts();
        let name = view.name.clone();
        let categories: Vec<Category> = view.redact.iter().copied().collect();
        let (format, line_times) = (view.format, view.line_times);
        self.evidence_work(move || {
            let options = ExportOptions {
                format,
                line_times,
                redact: redact_options(&categories, &patterns),
            };
            let (mut rendered, shown) =
                export_rendering(&log, chosen.as_deref(), &name, &options, lang, &cancel);
            rendered.skipped_patterns = skipped_patterns(&categories, &patterns);
            Event::Rendered(generation, Arc::new(rendered), shown)
        })
    }

    /// "Show original briefly" pressed: the export without redaction is rendered for the
    /// view (in the background) and shown while the control is held. It is never copied or
    /// saved, and dropped when the control is let go.
    fn evidence_reveal(&mut self) -> Task<Message> {
        let lang = i18n::language();
        let Some(view) = self.export_view() else {
            return Task::none();
        };
        if view.reveal || view.redact.is_empty() {
            return Task::none();
        }
        let Some(Ok(log)) = &view.log else {
            return Task::none();
        };
        let log = Arc::clone(log);
        let chosen = view.chosen_parts();
        let (format, line_times) = (view.format, view.line_times);
        let (generation, cancel) = view.start_reveal();
        self.evidence_work(move || {
            let options = ExportOptions {
                format,
                line_times,
                redact: redact::Options::default(),
            };
            let original =
                export::render_until(&log, chosen.as_deref(), &options, &Meta::now(lang), &cancel)
                    .unwrap_or_default();
            Event::Original(generation, Arc::new(original))
        })
    }

    /// Ends "Show original briefly" (a key let go, the pointer left the window, the window
    /// lost the focus).
    pub(crate) fn end_evidence_reveal(&mut self) {
        if let Some(view) = self.export_view() {
            view.end_reveal();
        }
    }

    /// Puts evidence on the clipboard (at most 10 MB), with a short hint.
    fn copy_evidence(&mut self, rendered: &Rendered) -> Task<Message> {
        if rendered.text.len() > export::MAX_CLIPBOARD {
            self.add_notice(
                tr("The export is larger than 10 MB and was not copied; save it to a file instead.")
                    .to_owned(),
            );
            return Task::none();
        }
        if rendered.skipped_patterns > 0 {
            self.add_notice(evidence_list::skipped_patterns_text(
                rendered.skipped_patterns,
            ));
        }
        let count = rendered.redacted();
        self.show_toast(if count == 0 {
            tr("Copied as evidence.").to_owned()
        } else if count == 1 {
            tr("Copied as evidence (1 place redacted).").to_owned()
        } else {
            fill(
                tr("Copied as evidence ({count} places redacted)."),
                &[("count", &count.to_string())],
            )
        });
        self.copy_to_clipboard(rendered.text.clone())
    }

    /// Saves the export into a new file in the folder of the logs (never over another file;
    /// a name with "-evidence" is never taken for a log or cleaned up).
    fn save_evidence(&mut self) -> Task<Message> {
        let patterns = self.settings.recording.redact_patterns.clone();
        let Some((text, label, extension, cut)) = self.export_view().and_then(|view| {
            let rendered = view.rendered.as_ref()?;
            let Some(Ok(log)) = &view.log else {
                return None;
            };
            let categories: Vec<Category> = view.redact.iter().copied().collect();
            Some((
                rendered.text.clone(),
                redacted_label(log, redact_options(&categories, &patterns)),
                view.format.extension(),
                rendered.cut,
            ))
        }) else {
            return Task::none();
        };
        let folder = match self.recording_folder_checked() {
            Ok(folder) => folder,
            Err(err) => {
                if let Some(err) = err {
                    self.add_notice(fill(
                        tr("Could not save the evidence: {reason}"),
                        &[("reason", &io_reason(&err))],
                    ));
                }
                return Task::none();
            }
        };
        if cut {
            self.add_notice(
                tr("The log is larger than 64 MB; only the first 64 MB are used.").to_owned(),
            );
        }
        let name = recorder::stamped_name(&label, Some("evidence"), extension, clock::now_secs());
        self.evidence_work(move || {
            Event::Saved(
                recorder::write_new_file(&folder, &name, &text, false)
                    .map_err(|err| io_reason(&err)),
            )
        })
    }

    /// "Copy block as evidence": the block's command and output with its time, duration, exit
    /// code and the host and user of its own prompt (see [`block_context`]), redacted as the
    /// settings say (in the background).
    pub(crate) fn copy_block_evidence(&mut self, target: menu::BlockRef) -> Task<Message> {
        if !self.case_on() {
            return Task::none();
        }
        let Some(pane) = self.pane_by_id(target.pane) else {
            return Task::none();
        };
        let command = pane.session.block_command(target.block).unwrap_or_default();
        // Room for the header and the command, so a cut output still fits on the clipboard.
        let most = blocks::MAX_TEXT_BYTES.min(export::MAX_CLIPBOARD - BLOCK_EVIDENCE_ROOM);
        let (output, cut) = pane
            .session
            .block_output(target.block, most)
            .unwrap_or_default();
        if command.is_empty() && output.is_empty() {
            return Task::none();
        }
        let (started, duration, exit) = pane.session.block_facts(target.block).unwrap_or_default();
        let prompt = pane.session.block_prompt(target.block);
        let block = BlockEvidence {
            context: block_context(pane, prompt.as_deref()),
            started: started
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_millis() as format::Millis),
            millis: duration.map(|ran| ran.as_millis() as u64),
            exit,
            command,
            output,
        };
        let categories = self.settings.recording.redact.clone();
        let patterns = self.settings.recording.redact_patterns.clone();
        let lang = i18n::language();
        self.evidence_work(move || {
            let options = ExportOptions {
                format: Format::Markdown,
                line_times: false,
                redact: redact_options(&categories, &patterns),
            };
            let mut rendered = export::block_evidence(&block, &options, &Meta::now(lang));
            rendered.skipped_patterns = skipped_patterns(&categories, &patterns);
            Event::BlockReady(Arc::new(rendered), cut)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use std::sync::Arc;

    use super::{AutoRecord, Event, Msg};
    use crate::modules::case::evidence::export;
    use crate::modules::case::evidence::redact::Category;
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
        eprintln!("screen:\n{}", app.focused().session.visible_text());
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
            .filter(|entry| entry.command == Command::Run("case.evidence.toggle".to_owned()))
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
        // The whole line: while its echo comes in, the typed command can end with the prompt too.
        assert!(wait_for_line(&app, |line| line == "root@db-live-1:~#"));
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
        let _ = app.run_palette_command(Command::Run("case.evidence.toggle".to_owned()));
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
        let _ = app.run_palette_command(Command::Run("case.evidence.toggle".to_owned()));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.contains("Password:"), "{text}");
        assert!(
            text.contains(crate::modules::case::evidence::format::NOTE_SECRET),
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
        policy::set_policy_for_test(Policy::denying(&["evidence.record"]));
        assert!(start_entries(&app).is_empty(), "no entry to start");
        // The logs already written stay at hand.
        assert!(palette_entries::build(&app.palette_snapshot())
            .iter()
            .any(|entry| entry.command == Command::Run("case.evidence.logs".to_owned())));
        shortcut(&mut app);
        assert!(!app.focused().session.is_recording());
        // The command check says so before the command runs; the shortcut is no way round it.
        assert!(
            app.w
                .toast
                .as_ref()
                .is_some_and(|toast| toast.text.starts_with("The system policy does not allow")),
            "{:?}",
            app.w.toast.as_ref().map(|toast| toast.text.clone())
        );
        app.settings.recording.auto_hosts = "*".into();
        app.focused_mut().host = Some("db-live-1".into());
        app.auto_record_panes();
        assert!(!app.focused().session.is_recording());
        assert_eq!(app.focused().auto_record, AutoRecord::Idle);
        policy::set_policy_for_test(Policy::unrestricted());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An evidence log as Patina writes it.
    fn log_text(pane: &str, host: &str, started: u64, output: &[&str]) -> String {
        use crate::modules::case::evidence::format::{self, Header, Record};
        let mut text = format::header_text(&Header {
            started: Some(started),
            pane: Some(pane.into()),
            host: Some(host.into()),
            user: Some("root".into()),
            patina: Some(env!("CARGO_PKG_VERSION").into()),
        });
        format::write_record(
            &Record::Command {
                at: started + 1,
                text: "cat notes".into(),
            },
            &mut text,
        );
        for (index, line) in output.iter().enumerate() {
            format::write_record(
                &Record::Output {
                    at: started + 2 + index as u64,
                    text: (*line).to_owned(),
                },
                &mut text,
            );
        }
        format::write_record(
            &Record::End {
                at: started + 100,
                exit: Some(0),
                millis: Some(99),
            },
            &mut text,
        );
        text + &format::footer_text(started + 1000)
    }

    fn ui(app: &mut App, msg: Msg) {
        let _ = app.update(Message::Evidence(Event::Ui(msg)));
    }

    fn export_view(app: &App) -> &crate::modules::case::evidence_list::ExportView {
        app.w
            .evidence_logs
            .as_ref()
            .and_then(|card| card.export.as_ref())
            .expect("the export view is open")
    }

    /// The rendering the app starts for the view's choices, run here (the app runs it in the
    /// background), and its answer given to the app.
    fn render_view(app: &mut App) -> Arc<export::Rendered> {
        let view = export_view(app);
        let Some(Ok(log)) = &view.log else {
            panic!("loaded");
        };
        let categories: Vec<Category> = view.redact.iter().copied().collect();
        let options = export::ExportOptions {
            format: view.format,
            line_times: view.line_times,
            redact: super::redact_options(&categories, &app.settings.recording.redact_patterns),
        };
        let (rendered, name) = super::export_rendering(
            log,
            view.chosen_parts().as_deref(),
            &view.name,
            &options,
            crate::i18n::Lang::En,
            &std::sync::atomic::AtomicBool::new(false),
        );
        let rendered = Arc::new(rendered);
        let generation = view.generation;
        let _ = app.update(Message::Evidence(Event::Rendered(
            generation,
            Arc::clone(&rendered),
            name,
        )));
        rendered
    }

    /// A log on db-live-1 (named after it) with a token in a command and a password in the output.
    fn secret_log_in(folder: &Path) -> PathBuf {
        use crate::modules::case::evidence::format::{self, Header, Record};
        let at = 1_798_192_801_123;
        let mut text = format::header_text(&Header {
            started: Some(at),
            pane: None,
            host: Some("db-live-1".into()),
            user: Some("alice".into()),
            patina: Some(env!("CARGO_PKG_VERSION").into()),
        });
        let token = format!("ghp_{}", "a".repeat(36));
        for (offset, command, output) in [
            (1, format!("export API_TOKEN={token}"), "done"),
            (10, "ssh alice@db-live-1".to_owned(), "password=hunter2"),
        ] {
            format::write_record(
                &Record::Command {
                    at: at + offset,
                    text: command,
                },
                &mut text,
            );
            format::write_record(
                &Record::Output {
                    at: at + offset + 1,
                    text: output.into(),
                },
                &mut text,
            );
            format::write_record(
                &Record::End {
                    at: at + offset + 2,
                    exit: Some(0),
                    millis: Some(2),
                },
                &mut text,
            );
        }
        text += &format::footer_text(at + 1000);
        let path = folder.join("db-live-1-20261225-100001.log");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn the_export_view_shows_only_what_is_exported() {
        use crate::modules::case::evidence::store;

        let dir = crate::test_dir::TempDir::sub("evidence-shown");
        let mut app = app_in(&dir);
        let folder = dir.path().join("logs");
        std::fs::create_dir(&folder).unwrap();
        let path = secret_log_in(&folder);
        app.settings.recording.folder = folder.to_string_lossy().into_owned();
        app.settings.recording.redact = vec![Category::Secret, Category::Host];
        let _ = app.run_palette_command(Command::Run("case.evidence.logs".to_owned()));
        ui(&mut app, Msg::Export(path.clone()));
        let log = store::read_log(&path)
            .map(Arc::new)
            .map_err(|err| err.to_string());
        let _ = app.update(Message::Evidence(Event::Loaded(path.clone(), log)));
        // Before the rendering: nothing of the log is shown for the ticked categories.
        let view = export_view(&app);
        assert_eq!(view.parts.len(), 2);
        assert_eq!(view.command_shown(0), None);
        assert_eq!(view.name_shown(), None);
        let rendered = render_view(&mut app);
        let view = export_view(&app);
        // The commands, the preview and the name: as exported, never the originals.
        for index in 0..2 {
            let command = view.command_shown(index).expect("rendered");
            assert!(
                rendered.text.contains(&format!("$ {}\n", command.text)),
                "{command:?}\n{}",
                rendered.text
            );
            assert!(!command.marks.is_empty(), "{command:?}");
        }
        assert!(rendered.text.starts_with(&rendered.preview.text));
        let name = view.name_shown().expect("rendered");
        assert_eq!(name, "log-20261225-100001.log");
        let shown: Vec<String> = (0..2)
            .filter_map(|index| view.command_shown(index).map(|command| command.text))
            .chain([rendered.preview.text.clone(), name.to_owned()])
            .collect();
        for original in ["ghp_aaaa", "hunter2", "db-live-1"] {
            assert!(
                shown.iter().all(|text| !text.contains(original)),
                "{original}: {shown:?}"
            );
            assert!(!rendered.text.contains(original), "{original}");
        }
        // User names are not ticked: they stay, in the list as in the export.
        assert!(shown[1].contains("alice") && rendered.text.contains("alice"));
        // A newly ticked category: the list waits for its rendering, it never shows the
        // older, less redacted one.
        ui(&mut app, Msg::Redact(Category::User, true));
        let view = export_view(&app);
        assert!(view.rendered.is_none());
        assert_eq!(view.command_shown(1), None);
        assert_eq!(view.name_shown(), None);
        let rendered = render_view(&mut app);
        let view = export_view(&app);
        let command = view.command_shown(1).expect("rendered").text;
        assert!(!command.contains("alice") && !rendered.text.contains("alice"));
        // A category unticked: the more redacted list stays until the new rendering.
        ui(&mut app, Msg::Redact(Category::User, false));
        assert_eq!(
            export_view(&app)
                .command_shown(1)
                .map(|command| command.text),
            Some(command)
        );
        let rendered = render_view(&mut app);
        let view = export_view(&app);
        let command = view.command_shown(1).expect("rendered").text;
        assert!(command.contains("alice") && rendered.text.contains("alice"));
        // Nothing ticked: the log as it is.
        for category in [Category::Secret, Category::Host] {
            ui(&mut app, Msg::Redact(category, false));
        }
        let view = export_view(&app);
        assert_eq!(view.name_shown(), Some("db-live-1-20261225-100001.log"));
        assert!(view
            .command_shown(0)
            .is_some_and(|command| command.text.contains("ghp_aaaa")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_original_is_shown_only_while_its_control_is_held() {
        use crate::modules::case::evidence::store;
        use iced::keyboard;

        let dir = crate::test_dir::TempDir::sub("evidence-reveal");
        let mut app = app_in(&dir);
        let folder = dir.path().join("logs");
        std::fs::create_dir(&folder).unwrap();
        let path = secret_log_in(&folder);
        app.settings.recording.folder = folder.to_string_lossy().into_owned();
        app.settings.recording.redact = vec![Category::Secret];
        let settings = app.settings.clone();
        let _ = app.run_palette_command(Command::Run("case.evidence.logs".to_owned()));
        ui(&mut app, Msg::Export(path.clone()));
        let log = store::read_log(&path)
            .map(Arc::new)
            .map_err(|err| err.to_string());
        let _ = app.update(Message::Evidence(Event::Loaded(path.clone(), log.clone())));
        render_view(&mut app);
        // Off when the view opens.
        let view = export_view(&app);
        assert!(!view.reveal && view.original.is_none());
        let original = || {
            let options = export::ExportOptions {
                format: export::Format::Markdown,
                line_times: false,
                redact: crate::modules::case::evidence::redact::Options::default(),
            };
            Arc::new(export::render(
                log.as_ref().unwrap(),
                &[],
                &options,
                &export::Meta::now(crate::i18n::Lang::En),
            ))
        };
        let hold = |app: &mut App| {
            ui(app, Msg::Reveal(true));
            let generation = export_view(app).original_generation;
            let _ = app.update(Message::Evidence(Event::Original(generation, original())));
            let view = export_view(app);
            assert!(view.reveal);
            assert!(view
                .command_shown(0)
                .is_some_and(|command| command.text.contains("ghp_aaaa")));
            assert_eq!(view.name_shown(), Some("db-live-1-20261225-100001.log"));
            generation
        };
        let released = |app: &App| {
            let view = export_view(app);
            !view.reveal
                && view.original.is_none()
                && view
                    .command_shown(0)
                    .is_some_and(|command| !command.text.contains("ghp_aaaa"))
        };
        // Mouse: let go (or the pointer left the control).
        let generation = hold(&mut app);
        ui(&mut app, Msg::Reveal(false));
        assert!(released(&app));
        // A late original is not taken.
        let _ = app.update(Message::Evidence(Event::Original(generation, original())));
        assert!(released(&app));
        // Keys: the key let go, or another key.
        hold(&mut app);
        let _ = app.update(Message::Key(keyboard::Event::KeyReleased {
            key: Key::Named(Named::Space),
            modified_key: Key::Named(Named::Space),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Space),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
        }));
        assert!(released(&app));
        hold(&mut app);
        let _ = app.update(press(Key::Named(Named::Tab), Modifiers::empty(), None));
        assert!(released(&app));
        // The window lost the focus; the pointer left the window; another action.
        hold(&mut app);
        let _ = app.update(Message::WindowFocus(false));
        assert!(released(&app));
        hold(&mut app);
        let _ = app.update(Message::PointerLeft);
        assert!(released(&app));
        hold(&mut app);
        ui(&mut app, Msg::Format(export::Format::Text));
        assert!(!export_view(&app).reveal);
        // The export stays redacted while the original is shown.
        let rendered = render_view(&mut app);
        hold(&mut app);
        assert!(!rendered.text.contains("ghp_aaaa"));
        assert!(Arc::ptr_eq(
            export_view(&app).rendered.as_ref().unwrap(),
            &rendered
        ));
        // Back to the list and into the export again: off.
        ui(&mut app, Msg::Back);
        ui(&mut app, Msg::Export(path.clone()));
        assert!(!export_view(&app).reveal);
        // Nothing of it is kept in the settings.
        assert_eq!(app.settings, settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cut_block_still_fits_on_the_clipboard() {
        let block = export::BlockEvidence {
            command: "cat big".into(),
            output: "x".repeat(
                crate::blocks::MAX_TEXT_BYTES
                    .min(export::MAX_CLIPBOARD - super::BLOCK_EVIDENCE_ROOM),
            ),
            started: Some(1_798_192_801_123),
            ..export::BlockEvidence::default()
        };
        let options = export::ExportOptions {
            format: export::Format::Markdown,
            line_times: false,
            redact: crate::modules::case::evidence::redact::Options::default(),
        };
        let rendered =
            export::block_evidence(&block, &options, &export::Meta::now(crate::i18n::Lang::En));
        assert!(rendered.text.len() <= export::MAX_CLIPBOARD);
    }

    #[test]
    fn the_card_lists_searches_and_exports_the_logs() {
        use std::sync::Arc;

        use crate::modules::case::evidence::{export, store};
        use crate::modules::case::evidence_list::Listing;

        let dir = crate::test_dir::TempDir::sub("evidence-card");
        let mut app = app_in(&dir);
        let folder = dir.path().join("logs");
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        // 2026-12-25T10:00:01.123Z and a day before.
        let at = 1_798_192_801_123;
        let web = folder.join("web-1-20261225-100001.log");
        std::fs::write(
            &web,
            log_text("web-1", "db-live-1", at, &["token=abc123", "fine"]),
        )
        .unwrap();
        let db = folder.join("db-20261224-100001.log");
        std::fs::write(
            &db,
            log_text("db", "db-2", at - 86_400_000, &["nothing here"]),
        )
        .unwrap();
        app.settings.recording.folder = folder.to_string_lossy().into_owned();
        app.settings.recording.redact = vec![Category::Secret];

        let _ = app.run_palette_command(Command::Run("case.evidence.logs".to_owned()));
        let card = app.w.evidence_logs.as_ref().expect("the card opens");
        assert_eq!(card.listing, Listing::Loading);
        assert!(card.folder.ends_with("logs"), "{}", card.folder);
        // The list (read in the background).
        let listed = store::list(&folder, &[])
            .map(Arc::new)
            .map_err(|err| err.to_string());
        let _ = app.update(Message::Evidence(Event::Listed(listed)));
        let now = crate::clock::now_millis();
        let card = app.w.evidence_logs.as_ref().unwrap();
        assert_eq!(card.shown(now).len(), 2);
        // A search after the pause; an older search's answer is not taken.
        ui(&mut app, Msg::Text("TOKEN".into()));
        let generation = app.w.evidence_logs.as_ref().unwrap().generation;
        let _ = app.update(Message::Evidence(Event::SearchDue(generation)));
        let card = app.w.evidence_logs.as_ref().unwrap();
        assert!(card.searching);
        let Listing::Ready(logs) = &card.listing else {
            panic!("listed");
        };
        let searched = store::search(
            logs,
            &card.query(now),
            &std::sync::atomic::AtomicBool::new(false),
        );
        let stale = card.generation - 1;
        let _ = app.update(Message::Evidence(Event::Searched(
            stale,
            Arc::new(store::Searched::default()),
        )));
        assert!(app.w.evidence_logs.as_ref().unwrap().found.is_none());
        let generation = app.w.evidence_logs.as_ref().unwrap().generation;
        let _ = app.update(Message::Evidence(Event::Searched(
            generation,
            Arc::new(searched),
        )));
        let card = app.w.evidence_logs.as_ref().unwrap();
        assert!(!card.searching);
        let shown = card.shown(now);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0.path, web);
        assert_eq!(shown[0].1.map(|found| found.hits), Some(1));
        // The export view: the log is read, the redaction starts from the settings.
        ui(&mut app, Msg::Export(web.clone()));
        let view = app
            .w
            .evidence_logs
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap();
        assert!(view.redact.contains(&Category::Secret) && view.log.is_none());
        let log = store::read_log(&web)
            .map(Arc::new)
            .map_err(|err| err.to_string());
        let _ = app.update(Message::Evidence(Event::Loaded(web.clone(), log)));
        let view = app
            .w
            .evidence_logs
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap();
        assert_eq!(view.parts.len(), 1);
        assert_eq!(view.chosen_parts(), Some(Vec::new()));
        ui(&mut app, Msg::Whole(false));
        let view = app
            .w
            .evidence_logs
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap();
        assert_eq!(view.chosen_parts(), None);
        assert!(view.rendered.is_none());
        ui(&mut app, Msg::Whole(true));
        ui(&mut app, Msg::Redact(Category::Ip, true));
        let view = app
            .w
            .evidence_logs
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap();
        assert!(view.redact.contains(&Category::Ip));
        // A rendering for older choices is not taken; the newest one is.
        let rendered = Arc::new(export::Rendered {
            text: "# Evidence\n".into(),
            ..export::Rendered::default()
        });
        let generation = view.generation;
        let _ = app.update(Message::Evidence(Event::Rendered(
            generation - 1,
            Arc::clone(&rendered),
            String::new(),
        )));
        assert!(app
            .w
            .evidence_logs
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap()
            .rendered
            .is_none());
        let _ = app.update(Message::Evidence(Event::Rendered(
            generation,
            rendered,
            String::new(),
        )));
        ui(&mut app, Msg::Copy);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Copied as evidence.")
        );
        // Escape goes back to the list, then closes the card.
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        let card = app.w.evidence_logs.as_ref().expect("still open");
        assert!(card.export.is_none());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.evidence_logs.is_none());
        // The files were only read.
        assert!(std::fs::read_to_string(&web)
            .unwrap()
            .contains("token=abc123"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copied_block_names_the_host_and_user_of_its_own_prompt() {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let app = App::with_shell(Some(shell)).0;
        let pane = app.focused();
        let session = &pane.session;
        // A command at the laptop's prompt, then the prompt of the host connected to after.
        crate::blocks::tests::feed_session(
            session,
            "\x1b]133;A\x07me@laptop:~$ \x1b]133;B\x07kubectl delete pod x\r\n\x1b]133;C\x07deleted\r\n\x1b]133;D;0\x07",
        );
        crate::blocks::tests::feed_session(
            session,
            "\x1b]133;A\x07root@db-live-1:~# \x1b]133;B\x07",
        );
        let ids: Vec<_> = crate::blocks::lock(session.blocks())
            .iter()
            .map(|block| block.id)
            .collect();
        assert_eq!(ids.len(), 2);
        let first = super::block_context(pane, session.block_prompt(ids[0]).as_deref());
        assert_eq!(first.host.as_deref(), Some("laptop"));
        assert_eq!(first.user.as_deref(), Some("me"));
        let second = super::block_context(pane, session.block_prompt(ids[1]).as_deref());
        assert_eq!(second.host.as_deref(), Some("db-live-1"));
        assert_eq!(second.user.as_deref(), Some("root"));
        // A prompt without `user@host` (or one that left the history): rather nothing than
        // another host's name.
        let plain = super::block_context(pane, Some("$ "));
        assert_eq!((plain.host, plain.user), (None, None));
        assert_eq!(super::block_context(pane, None).host, None);
    }

    #[test]
    fn a_stale_prompt_does_not_name_the_host_of_a_connection_started_from_it() {
        use super::prompt_names_the_pane as names;
        // Fresh: the prompt says where the pane is.
        assert!(names(true, false, true));
        // Stale while `ssh web-live-1` runs from the local shell: the prompt is the laptop's.
        assert!(!names(false, false, true));
        // Stale while another command runs: still the prompt's host.
        assert!(names(false, false, false));
        // A pane opened for a host: its own connection is in the foreground anyway.
        assert!(names(false, true, true));
    }

    #[test]
    fn a_redacted_export_is_saved_under_a_name_that_does_not_give_away_the_host() {
        use crate::modules::case::evidence::format;
        let log = format::parse(&log_text(
            "root@db-finance-1.corp.example",
            "db-finance-1.corp.example",
            1_798_192_801_123,
            &["fine"],
        ));
        let options = |categories: &[Category]| super::redact_options(categories, &[]);
        assert_eq!(
            super::redacted_label(&log, options(&[Category::Secret])),
            "root@db-finance-1.corp.example"
        );
        assert_eq!(
            super::redacted_label(&log, options(&[Category::Host])),
            "log"
        );
        let plain = format::parse(&log_text("build", "db-finance-1", 1_798_192_801_123, &[]));
        assert_eq!(
            super::redacted_label(&plain, options(&[Category::Host, Category::User])),
            "build"
        );
    }

    #[test]
    fn unusable_own_patterns_are_counted_for_the_export_notice() {
        let patterns = ["(".to_owned(), "x".to_owned()];
        assert_eq!(super::skipped_patterns(&[Category::Custom], &patterns), 1);
        // Own patterns not ticked: nothing is skipped.
        assert_eq!(super::skipped_patterns(&[Category::Secret], &patterns), 0);
        assert_eq!(
            super::skipped_patterns(&[Category::Custom], &patterns[1..]),
            0
        );
        // A copy with skipped patterns says so in a notice.
        let dir = crate::test_dir::TempDir::sub("evidence-skipped-patterns");
        let mut app = app_in(&dir);
        let rendered = export::Rendered {
            text: "x".into(),
            skipped_patterns: 1,
            ..export::Rendered::default()
        };
        let _ = app.update(Message::Evidence(Event::BlockReady(
            Arc::new(rendered),
            false,
        )));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice == "Own patterns that cannot be used were skipped: 1."),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn answers_of_the_background_work_become_notices() {
        use std::sync::Arc;

        use crate::modules::case::evidence::export;

        let dir = crate::test_dir::TempDir::sub("evidence-answers");
        let mut app = app_in(&dir);
        let saved = dir.path().join("web-1-evidence-20261225-100001.md");
        let _ = app.update(Message::Evidence(Event::Saved(Ok(saved))));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("Evidence saved: ")
                && notice.ends_with("web-1-evidence-20261225-100001.md")));
        let _ = app.update(Message::Evidence(Event::Saved(Err(
            "the disk is full".into()
        ))));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice == "Could not save the evidence: the disk is full"));
        let _ = app.update(Message::Evidence(Event::Viewed(Err(
            "permission denied".into()
        ))));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice == "Could not read the log: permission denied"));
        // A copied block says how much was redacted; a too large one is not copied.
        let mut counts = std::collections::BTreeMap::new();
        counts.insert(Category::Secret, 2);
        let rendered = export::Rendered {
            text: "x".into(),
            counts,
            ..export::Rendered::default()
        };
        let _ = app.update(Message::Evidence(Event::BlockReady(
            Arc::new(rendered),
            true,
        )));
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Copied as evidence (2 places redacted).")
        );
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("The output is larger than 10 MB")));
        let huge = export::Rendered {
            text: "x".repeat(export::MAX_CLIPBOARD + 1),
            ..export::Rendered::default()
        };
        app.notices.clear();
        let _ = app.update(Message::Evidence(Event::BlockReady(Arc::new(huge), true)));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("The export is larger than 10 MB")));
        // Nothing was copied: no notice says that a part of it was.
        assert!(!app
            .notices
            .iter()
            .any(|notice| notice.starts_with("The output is larger than 10 MB")));
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Whether the settings window has the page "Evidence log" of the module.
    fn settings_has_case_section(app: &mut App) -> bool {
        app.open_settings();
        let found = app
            .settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.schema.sections.iter().any(|s| s.id == "case"));
        app.settings_dialog = None;
        found
    }

    fn case_palette_ids(app: &App) -> Vec<String> {
        palette_entries::build(&app.palette_snapshot())
            .into_iter()
            .map(|entry| entry.id)
            .filter(|id| id.starts_with("cmd:case."))
            .collect()
    }

    #[test]
    fn switching_the_case_module_off_ends_the_logs_and_takes_its_commands_away() {
        let dir = crate::test_dir::TempDir::sub("case-module-off");
        let mut app = app_in(&dir);
        app.settings.recording.auto_hosts = "web*".to_owned();
        let id = app.focused().id;
        shortcut(&mut app);
        assert!(app.focused().session.is_recording(), "{:?}", app.notices);
        let path = log_path(&app, id);
        let _ = app.open_case_card(None);
        assert!(app.w.case_card.is_some());
        let on = case_palette_ids(&app);
        for command in ["open", "evidence.logs", "new", "list", "check", "export"] {
            assert!(
                on.contains(&format!("cmd:case.{command}")),
                "{command}: {on:?}"
            );
        }
        assert!(on.contains(&"cmd:case.evidence.toggle".to_owned()));
        assert!(settings_has_case_section(&mut app));
        assert!(app.auto_record_wanted());

        let _ = app.switch_module("case", false);
        // The log is finished and kept, the card is closed.
        assert!(!app.focused().session.is_recording());
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("# Ended: "));
        assert!(app.w.case_card.is_none() && app.case.is_none());
        // Nothing of it is offered or answers: palette, shortcut, direct calls, the timer.
        assert!(case_palette_ids(&app).is_empty());
        shortcut(&mut app);
        assert!(!app.focused().session.is_recording());
        let _ = app.start_recording(id);
        assert!(!app.focused().session.is_recording());
        let _ = app.run_user_command("case.open");
        let _ = app.open_case_card(None);
        let _ = app.open_evidence_logs();
        assert!(app.w.case_card.is_none() && app.w.evidence_logs.is_none());
        assert!(!app.auto_record_wanted());
        assert!(!settings_has_case_section(&mut app));
        // Its settings and the data stay.
        assert_eq!(app.settings.recording.auto_hosts, "web*");
        assert!(path.exists());
        // The module's texts are in both languages.
        assert_eq!(
            app.keymap.module_title("case.open", crate::i18n::Lang::De),
            None,
            "a command that is off has no title in the keymap"
        );

        let _ = app.switch_module("case", true);
        assert!(case_palette_ids(&app).contains(&"cmd:case.open".to_owned()));
        assert!(settings_has_case_section(&mut app));
        shortcut(&mut app);
        assert!(app.focused().session.is_recording(), "{:?}", app.notices);
        assert_eq!(
            app.keymap.module_title("case.open", crate::i18n::Lang::De),
            Some("Fallakte …".to_owned())
        );
        let _ = app.stop_recording(id);
    }

    #[test]
    fn a_module_that_starts_off_hides_the_context_menu_entries_it_owns() {
        let mut app = crate::test_env::app();
        // As after a start with `"case" = false` in modules.toml: no hook ran, no command exists.
        let _ = app.modules.switch("case", false);
        app.modules_changed();
        let pane = app.focused().id;
        let _ = app.update(Message::View(
            pane,
            crate::view::ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let state = app.w.menu.take().expect("the menu opens");
        for id in crate::modules::menu_entries_of("case") {
            assert!(state.hidden.hides(id), "{id}");
        }
    }
}
