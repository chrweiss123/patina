// SPDX-License-Identifier: GPL-3.0-or-later
//! Stress tests: the whole app without a window, with real shells in real PTYs, fed with
//! large, broken and hostile output, resized, split and closed in quick succession. The
//! terminal events go through `update` as in the real event loop and every 16 ms a frame is
//! laid out and drawn with the software renderer (`draw.rs`).
//!
//! Each scenario runs several rounds of the same work. The process is measured after the
//! second round (warm: caches, scrollback and allocator are filled; see [`WARM_ROUNDS`]; the
//! baseline keeps the highest memory in use of the warm rounds, see `mem::warm_base`) and
//! after the last two (growth must show in both, see `mem::sustained`);
//! growth beyond the rule in `mem::verdict`, a leaked file, thread or child process, a
//! panic in any thread, a dead terminal or a scenario over its time budget fails the test.
//!
//! The tests are ignored in the normal test run; the CI job `stress` runs them with the
//! `stress` profile (optimised, with debug assertions):
//! `cargo test --profile stress --locked stress:: -- --ignored --test-threads=1`.
//! `PATINA_STRESS_SCALE` (default 1) scales payloads and counts, for a quick local run of a
//! debug build: `PATINA_STRESS_SCALE=0.05 cargo test stress:: -- --ignored --test-threads=1`.
//! `PATINA_STRESS_REPORT=<file>` appends one JSON line per scenario.
//! The soak test (`soak_simulated_use`, see `soak.rs`) runs `PATINA_SOAK_MINUTES` rounds of a
//! minute of simulated use each; the CI job `soak` runs it for three hours.

mod blocks;
mod bookmarks;
mod broadcast;
pub(crate) mod draw;
mod images;
mod mem;
mod meter;
mod output;
mod pane_limit;
mod panes;
pub(crate) mod payload;
mod plugins;
mod resize;
mod rules;
mod scrollback;
mod soak;
mod windows;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event;
use iced::futures::channel::mpsc::{TryRecvError, UnboundedReceiver};
use iced::Size;

use crate::keymap::Action;
use crate::session::PaneId;
use crate::test_dir::TempDir;
use crate::view::ViewEvent;
use crate::{config, App, Message, TermEvent};
use mem::Mem;

/// A scenario: its name, how many rounds, how long it may take, the highest resident memory
/// it may reach (MiB), the growth of memory in use it may show without a leak (MiB, see
/// `mem::verdict`; 0 for the plain rule) and its settings.
pub(crate) struct Spec {
    pub name: &'static str,
    pub rounds: usize,
    pub budget: Duration,
    pub hwm_cap_mib: u64,
    pub heap_noise_mib: u64,
    pub settings: fn() -> config::Settings,
}

/// The settings of most scenarios: the defaults, without update checks and session.
pub(crate) fn settings() -> config::Settings {
    let mut settings = config::Settings::default();
    settings.general.check_updates = false;
    settings.general.restore_session = false;
    settings
}

/// The size of the window the harness draws at the start.
pub(crate) const WINDOW: Size = Size::new(1200.0, 800.0);

/// The start of the titles `Harness::start` makes the shell print.
const MARKER: &str = "STRESS-";

/// Rounds before the baseline of the growth rule is taken. One round is not enough: after
/// many panes or large buffers are freed, glibc keeps part of the freed heap in its arenas
/// (pages pinned by allocations that live on: the pane that stays open, caches), and the
/// second round settles that level higher, depending on the number of CPUs (CI, 4 CPUs:
/// `many_panes_tabs` 384 → 480 → 479 → 497 MiB after rounds 1 to 4; 12 CPUs: no step). A
/// leak keeps growing in every round after that; leaks of the big things (terminals with
/// their scrollback) are also checked directly where a scenario closes panes.
const WARM_ROUNDS: usize = 2;

/// Panics of every thread since the counter was installed (caught ones included).
static PANICS: AtomicUsize = AtomicUsize::new(0);

/// `PATINA_STRESS_SCALE`, between 0.001 and 10 (default 1).
fn scale() -> f64 {
    std::env::var("PATINA_STRESS_SCALE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .map_or(1.0, |value| value.clamp(0.001, 10.0))
}

pub(crate) struct Harness {
    pub app: App,
    rx: UnboundedReceiver<(PaneId, Event)>,
    pub painter: draw::Painter,
    dir: TempDir,
    started: Instant,
    budget: Duration,
    last_frame: Instant,
    next_prompt: Instant,
    next_blink: Instant,
    next_housekeeping: Instant,
    nonce: u64,
    commands: u64,
    /// Markers (see `start`) that arrived and nobody waited for yet.
    markers: HashSet<String>,
    /// Titles the output set (markers aside), each checked as the pane took it: how many,
    /// and the first one that kept a hidden character.
    titles_checked: usize,
    bad_title: Option<String>,
    pub scale: f64,
    /// Extra numbers for the report line (name, value).
    pub notes: Vec<(&'static str, serde_json::Value)>,
}

impl Harness {
    /// The app with one pane running the test shell, its HOME and XDG folders in a fresh
    /// temporary folder (also used by the conformance tests, see `src/conformance`).
    pub(crate) fn new(spec: &Spec) -> Self {
        let dir = TempDir::sub(spec.name);
        // The tests run one at a time (`--test-threads=1`) and the app does not exist yet:
        // nothing reads the environment while it is changed.
        for (name, sub) in [
            ("HOME", ""),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            let path = dir.join(sub);
            std::fs::create_dir_all(&path).expect("temporary folder");
            std::env::set_var(name, path);
        }
        let shell = crate::test_env::shell();
        let (mut app, rx) = App::with_events(Some(shell), (spec.settings)());
        let _ = app.update(Message::WindowResized(WINDOW));
        let now = Instant::now();
        Self {
            app,
            rx,
            painter: draw::Painter::new(WINDOW),
            dir,
            started: now,
            budget: spec.budget,
            last_frame: now,
            next_prompt: now,
            next_blink: now,
            next_housekeeping: now,
            nonce: {
                use std::hash::{BuildHasher, Hasher};
                std::collections::hash_map::RandomState::new()
                    .build_hasher()
                    .finish()
            },
            commands: 0,
            markers: HashSet::new(),
            titles_checked: 0,
            bad_title: None,
            scale: scale(),
            notes: Vec::new(),
        }
    }

    /// The temporary folder (HOME of the app and its shells).
    pub fn dir(&self) -> &std::path::Path {
        self.dir.path()
    }

    /// `n` scaled by `PATINA_STRESS_SCALE` (at least 1).
    pub fn n(&self, n: usize) -> usize {
        ((n as f64 * self.scale) as usize).max(1)
    }

    fn over_budget(&self) -> Result<(), String> {
        if self.started.elapsed() > self.budget {
            return Err(format!("over the time budget of {:?}", self.budget));
        }
        Ok(())
    }

    /// Feeds the terminal events and the timers to the app and draws a frame every 16 ms,
    /// until `done` says so: it sees every event before `update` does, and is asked once
    /// per pass without one. Fails after `limit` or when the scenario's budget is used up.
    pub fn pump(
        &mut self,
        limit: Duration,
        mut done: impl FnMut(&App, Option<(PaneId, &TermEvent)>) -> bool,
    ) -> Result<(), String> {
        let until = Instant::now() + limit;
        loop {
            let mut busy = false;
            let mut finished = false;
            // At most a batch per pass, so frames and timers still come during a flood.
            for _ in 0..256 {
                match self.rx.try_recv() {
                    Ok((id, event)) => {
                        busy = true;
                        let Some(event) = crate::term_event(event) else {
                            continue;
                        };
                        let mut title_event = false;
                        let mut output_title = false;
                        if let TermEvent::Title(title) = &event {
                            title_event = true;
                            if title.starts_with(MARKER) {
                                self.markers.insert(title.clone());
                            } else {
                                output_title = true;
                            }
                        }
                        finished |= done(&self.app, Some((id, &event)));
                        let _ = self.app.update(Message::Term(id, event));
                        // Titles are coalesced (see `session::Listener`): the pane took the
                        // latest one, which may be newer than the event's.
                        if title_event {
                            if let Some(title) = self
                                .pane(id)
                                .map(|pane| pane.title.clone())
                                .filter(|title| title.starts_with(MARKER))
                            {
                                self.markers.insert(title);
                            }
                        }
                        // Checked now: the next marker replaces the title.
                        if output_title {
                            self.check_title_taken(id);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return Err("the event channel closed".into()),
                }
            }
            self.timers();
            if finished || done(&self.app, None) {
                return Ok(());
            }
            self.over_budget()?;
            if Instant::now() > until {
                return Err(format!("nothing finished within {limit:?}"));
            }
            if !busy {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// The subscriptions' timers and the frames.
    fn timers(&mut self) {
        let now = Instant::now();
        if now >= self.next_prompt {
            self.next_prompt = now + Duration::from_millis(100);
            let _ = self.app.update(Message::PromptTick);
            let _ = self.app.update(Message::SearchTick);
        }
        if now >= self.next_blink {
            self.next_blink = now + Duration::from_millis(500);
            let _ = self.app.update(Message::BlinkTick);
        }
        if now >= self.next_housekeeping {
            self.next_housekeeping = now + Duration::from_secs(3);
            let _ = self.app.update(Message::Housekeeping);
        }
        if now.duration_since(self.last_frame) >= Duration::from_millis(16) {
            self.last_frame = now;
            let _ = self.app.update(Message::FrameTick);
            self.painter.frame(&self.app);
        }
    }

    /// Lets the app take in what is pending for `time`.
    pub fn idle(&mut self, time: Duration) -> Result<(), String> {
        let until = Instant::now() + time;
        self.pump(time + Duration::from_secs(1), |_, _| {
            Instant::now() >= until
        })
    }

    /// Runs `command` in the shell of `pane` and waits until all its output went through the
    /// terminal (see `start`).
    pub fn run_with(&mut self, pane: PaneId, command: &str, reset: bool) -> Result<(), String> {
        let marker = self.start(pane, command, reset)?;
        let limit = self.budget;
        if self.wait_for(pane, &marker, limit)? {
            Ok(())
        } else {
            Err(format!("`{command}` did not finish within {limit:?}"))
        }
    }

    /// Starts `command` in the shell of `pane`; right after it the shell prints a title with
    /// a fresh marker (returned), which arrives only after every byte before it was parsed.
    /// With `reset`, open strings are ended first (BEL, ST, CAN) and the terminal is reset
    /// (`ESC c`: modes, screen and scrollback), for payloads that may leave anything behind.
    pub fn start(&mut self, pane: PaneId, command: &str, reset: bool) -> Result<String, String> {
        self.commands += 1;
        let marker = format!("{MARKER}{}-{:x}", self.commands, self.nonce);
        let tail = if reset { r"\a\033\\\030\033c" } else { "" };
        // Ctrl+U first: answers of the terminal to queries in the previous payload may wait
        // in the line buffer of the PTY.
        let line = format!("\x15{command}; printf '{tail}\\033]2;{marker}\\a'\n");
        self.pane(pane)
            .ok_or_else(|| format!("pane {pane} is gone"))?
            .session
            .write(line.into_bytes());
        Ok(marker)
    }

    /// Takes in events for up to `time`; whether the title with `marker` arrived in `pane`
    /// (now or earlier). Fails when the pane's shell ended.
    pub fn wait_for(&mut self, pane: PaneId, marker: &str, time: Duration) -> Result<bool, String> {
        let until = Instant::now() + time;
        loop {
            if self.markers.remove(marker) {
                return Ok(true);
            }
            if self
                .pane(pane)
                .is_none_or(|pane| pane.session.exit().is_some())
            {
                return Err(format!("the shell of pane {pane} ended"));
            }
            let now = Instant::now();
            if now >= until {
                return Ok(false);
            }
            self.pump(
                until - now + Duration::from_secs(1),
                |app, event| match event {
                    Some((_, TermEvent::Title(title))) => title.starts_with(MARKER),
                    Some((id, TermEvent::Exit(_))) => id == pane,
                    // The marker may have come with the event of an earlier title.
                    _ => {
                        app.any_pane(pane).is_none_or(|pane| pane.title == marker)
                            || Instant::now() >= until
                    }
                },
            )?;
        }
    }

    /// The title of `pane` holds no control characters (it is sanitised).
    /// After the output set a title: the pane's title must hold no hidden character.
    fn check_title_taken(&mut self, id: PaneId) {
        let Some(title) = self.pane(id).map(|pane| pane.title.clone()) else {
            return;
        };
        self.titles_checked += 1;
        if self.bad_title.is_none() && title.chars().any(crate::cleantext::is_hidden) {
            self.bad_title = Some(title);
        }
    }

    /// The titles the output set so far were clean; `at_least`: how many must have come.
    pub fn check_titles(&self, at_least: usize) -> Result<(), String> {
        if let Some(title) = &self.bad_title {
            return Err(format!("the title {title:?} holds hidden characters"));
        }
        if self.titles_checked < at_least {
            return Err(format!(
                "{} title(s) from the output reached the pane, {at_least} expected",
                self.titles_checked
            ));
        }
        Ok(())
    }

    /// The path of the payload file `name`, made by `make` only the first time.
    pub fn payload(&self, name: &str, make: impl FnOnce() -> Vec<u8>) -> PathBuf {
        self.payload_parts(name, |write| write(&make()))
    }

    /// Like `payload`, written in parts (`make` hands each to the function it gets), so a
    /// large payload never has to fit into memory at once.
    pub fn payload_parts(&self, name: &str, make: impl FnOnce(&mut dyn FnMut(&[u8]))) -> PathBuf {
        use std::io::Write;

        let path = self.dir.join(name);
        if !path.exists() {
            let mut file =
                std::io::BufWriter::new(std::fs::File::create(&path).expect("payload file"));
            make(&mut |part| file.write_all(part).expect("payload file"));
            file.flush().expect("payload file");
        }
        path
    }

    /// `run_with` with a reset.
    pub fn run(&mut self, pane: PaneId, command: &str) -> Result<(), String> {
        self.run_with(pane, command, true)
    }

    /// Writes `bytes` into a file of the temporary folder; its path (shells `cat` it).
    pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.join(name);
        std::fs::write(&path, bytes).expect("payload file");
        path
    }

    /// `cat` of a payload file in `pane`.
    pub fn cat(&mut self, pane: PaneId, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.file(name, bytes);
        self.run(pane, &format!("cat '{}'", path.display()))
    }

    /// The pane's drawing area changed (as the canvas reports it).
    pub fn resize(&mut self, pane: PaneId, size: Size) {
        let _ = self
            .app
            .update(Message::View(pane, ViewEvent::Resized(size)));
    }

    /// The window changed its size.
    pub fn resize_window(&mut self, size: Size) {
        self.painter.size = size;
        let _ = self.app.update(Message::WindowResized(size));
    }

    /// Runs a shortcut action (its task is dropped).
    pub fn action(&mut self, action: Action) {
        let _ = self.app.run_action(action);
    }

    /// The panes of every window.
    pub fn panes(&self) -> Vec<PaneId> {
        self.app
            .windows()
            .flat_map(|win| win.tabs.iter())
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane.id))
            .collect()
    }

    /// Sets the extra number `name` of the report line.
    pub fn note(&mut self, name: &'static str, value: serde_json::Value) {
        self.notes.retain(|(other, _)| *other != name);
        self.notes.push((name, value));
    }

    /// The pane `id`, in whichever window it is.
    pub fn pane(&self, id: PaneId) -> Option<&crate::Pane> {
        self.app.any_pane(id)
    }

    /// The focused pane of the acting window.
    pub fn focused(&self) -> PaneId {
        self.app.focused().id
    }

    /// The terminals (grid and scrollback: most of the memory) of the panes `ids`, held
    /// weakly, to see that they are freed once their panes close (see [`Harness::terms_freed`]).
    pub fn terms(&self, ids: &[PaneId]) -> Vec<(PaneId, WeakTerm)> {
        ids.iter()
            .filter_map(|id| {
                self.pane(*id)
                    .map(|pane| (*id, Arc::downgrade(&pane.session.term)))
            })
            .collect()
    }

    /// Closes tabs, then panes, until the acting window has one tab with one pane.
    pub fn close_to_one_pane(&mut self) -> Result<(), String> {
        while self.app.w.tabs.len() > 1 {
            let before = self.app.w.tabs.len();
            self.action(Action::CloseTab);
            if self.app.w.tabs.len() >= before {
                return Err("a tab did not close (a question?)".into());
            }
        }
        while self.app.tab().panes.len() > 1 {
            let before = self.app.tab().panes.len();
            self.action(Action::ClosePane);
            if self.app.tab().panes.len() >= before {
                return Err("a pane did not close (a question?)".into());
            }
        }
        Ok(())
    }

    /// Every closed pane's terminal of `terms` is freed within `limit` once its reader thread
    /// has ended (a leak here would be ~25 MiB per pane, whatever the allocator keeps).
    pub fn terms_freed(
        &mut self,
        terms: &[(PaneId, WeakTerm)],
        limit: Duration,
    ) -> Result<(), String> {
        let kept = self.panes();
        let until = Instant::now() + limit;
        loop {
            let alive = terms
                .iter()
                .filter(|(id, term)| !kept.contains(id) && term.strong_count() > 0)
                .count();
            if alive == 0 {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(format!("{alive} closed pane(s) keep their terminal alive"));
            }
            self.idle(Duration::from_millis(50))?;
        }
    }
}

/// The terminal of a pane, held weakly.
pub type WeakTerm = std::sync::Weak<
    alacritty_terminal::sync::FairMutex<alacritty_terminal::term::Term<crate::session::Listener>>,
>;

/// A panic hook.
type Hook = dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send;

/// Counts the panics of every thread while a scenario runs; the hook before stays in charge
/// of printing them and is put back on drop.
struct PanicCounter {
    previous: Option<Arc<Hook>>,
}

impl PanicCounter {
    fn install() -> Self {
        let previous: Arc<Hook> = Arc::from(std::panic::take_hook());
        let chained = Arc::clone(&previous);
        std::panic::set_hook(Box::new(move |info| {
            PANICS.fetch_add(1, Ordering::SeqCst);
            chained(info);
        }));
        Self {
            previous: Some(previous),
        }
    }
}

impl Drop for PanicCounter {
    fn drop(&mut self) {
        // The hook cannot be changed while this thread panics; the counting one (which hands
        // on to the previous one) stays then.
        if std::thread::panicking() {
            return;
        }
        if let Some(previous) = self.previous.take() {
            let _ = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| previous(info)));
        }
    }
}

/// The process after a round: memory given back first, and up to two seconds for ended
/// panes' threads and processes to go (events are taken in meanwhile).
pub(crate) fn settle(harness: &mut Harness) -> Result<Mem, String> {
    let until = Instant::now() + Duration::from_secs(2);
    let mut last = Mem::sample();
    loop {
        harness.idle(Duration::from_millis(100))?;
        mem::trim();
        let now = Mem::sample();
        let steady = (now.threads, now.children, now.fds, now.zombies)
            == (last.threads, last.children, last.fds, last.zombies);
        if steady || Instant::now() >= until {
            return Ok(now);
        }
        last = now;
    }
}

/// Runs `spec` (see the module docs); panics with the reasons when it fails.
pub(crate) fn run_scenario(spec: Spec, round: fn(&mut Harness, usize) -> Result<(), String>) {
    let counter = PanicCounter::install();
    // The highest resident memory starts afresh for each scenario (Linux: "5" resets it).
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let panics_before = PANICS.load(Ordering::SeqCst);
    // A deadlock never ends a test by itself: after twice the budget the process stops.
    let (watch, watched) = std::sync::mpsc::channel::<()>();
    let (name, limit) = (spec.name, spec.budget * 2);
    let watchdog = std::thread::Builder::new()
        .name("stress-watchdog".to_owned())
        .spawn(move || {
            if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = watched.recv_timeout(limit) {
                eprintln!("stress {name}: no end after {limit:?} (deadlock?); aborting");
                std::process::abort();
            }
        })
        .expect("watchdog thread");
    let mut harness = Harness::new(&spec);
    let mut base = None;
    let mut last = Mem::default();
    // The most memory in use any warm round left: a later round may stay below an earlier one
    // and then return to its level.
    let mut warm_peak_kib = 0;
    // The round before the last one, once it came after the baseline (see `mem::sustained`).
    let mut before_last = None;
    let mut result = Ok(());
    for index in 0..spec.rounds {
        if let Err(error) = round(&mut harness, index) {
            result = Err(format!("round {}: {error}", index + 1));
            break;
        }
        match settle(&mut harness) {
            Ok(mem) => {
                if base.is_some() {
                    before_last = Some(last);
                }
                last = mem;
            }
            Err(error) => {
                result = Err(format!("round {}: {error}", index + 1));
                break;
            }
        }
        // The baseline: after the warm rounds (or the second to last round of a short scenario),
        // with the highest memory in use of those rounds (see `mem::warm_base`).
        if base.is_none() {
            warm_peak_kib = warm_peak_kib.max(last.live_kib);
        }
        if index + 1 == WARM_ROUNDS.min(spec.rounds.saturating_sub(1)).max(1) {
            base = Some(mem::warm_base(&last, warm_peak_kib));
        }
        eprintln!(
            "stress {}: round {} done after {:.1} s, {} MiB resident ({} MiB heap and stacks, {} MiB in use)",
            spec.name,
            index + 1,
            harness.started.elapsed().as_secs_f64(),
            last.rss_mib(),
            last.anon_mib(),
            last.live_mib()
        );
    }
    let base = base.unwrap_or(last);
    let seen = mem::sustained(before_last.as_ref(), &last);
    let result = result
        .and_then(|()| mem::verdict(&base, &seen, spec.hwm_cap_mib, spec.heap_noise_mib))
        .and_then(|()| {
            let panics = PANICS.load(Ordering::SeqCst) - panics_before;
            if panics > 0 {
                return Err(format!("{panics} panic(s), see above"));
            }
            let dead = crate::i18n::tr(
                "A terminal ended unexpectedly. Its pane was closed or marked as ended.",
            );
            if harness.app.notices.iter().any(|notice| notice == dead) {
                return Err("a terminal's event loop died".into());
            }
            Ok(())
        });
    let secs = harness.started.elapsed().as_secs_f64();
    harness.note("live_base_mib", base.live_mib().into());
    harness.note("live_last_mib", last.live_mib().into());
    harness.note("live_counted_mib", seen.live_mib().into());
    report(&spec, &harness, &base, &last, secs, &result);
    drop(harness);
    drop(watch);
    let _ = watchdog.join();
    drop(counter);
    if let Err(error) = result {
        panic!("stress {}: {error}", spec.name);
    }
}

/// One JSON line for the CI summary (`PATINA_STRESS_REPORT`).
fn report(
    spec: &Spec,
    harness: &Harness,
    base: &Mem,
    last: &Mem,
    secs: f64,
    result: &Result<(), String>,
) {
    let mut line = serde_json::json!({
        "name": spec.name,
        "rounds": spec.rounds,
        "scale": harness.scale,
        "secs": (secs * 10.0).round() / 10.0,
        "budget_secs": spec.budget.as_secs(),
        "rss_base_mib": base.rss_mib(),
        "rss_last_mib": last.rss_mib(),
        "anon_base_mib": base.anon_mib(),
        "anon_last_mib": last.anon_mib(),
        "hwm_mib": last.hwm_mib(),
        "hwm_cap_mib": spec.hwm_cap_mib,
        "heap_noise_mib": spec.heap_noise_mib,
        "fds_base": base.fds,
        "fds_last": last.fds,
        "threads_base": base.threads,
        "threads_last": last.threads,
        "children_base": base.children,
        "children_last": last.children,
        "frames": harness.painter.frames,
        "verdict": match result {
            Ok(()) => "ok".to_owned(),
            Err(error) => format!("FAILED: {error}"),
        },
    });
    for (name, value) in &harness.notes {
        line[*name] = value.clone();
    }
    eprintln!("stress report: {line}");
    let Some(path) = std::env::var_os("PATINA_STRESS_REPORT") else {
        return;
    };
    use std::io::Write;
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| writeln!(file, "{line}"));
    if let Err(error) = written {
        eprintln!("stress report: cannot write: {error}");
    }
}

/// One ignored test per scenario module (its `SPEC` and `round`).
macro_rules! stress_test {
    ($test:ident, $module:ident) => {
        #[test]
        #[ignore = "stress test: CI job `stress` (cargo test --profile stress -- --ignored stress::)"]
        fn $test() {
            run_scenario($module::SPEC, $module::round)
        }
    };
}

stress_test!(large_output, output);
stress_test!(binary_garbage, output_binary);
stress_test!(structured_garbage, output_structured);
stress_test!(long_lines, output_long);
stress_test!(fast_resize, resize);
stress_test!(many_panes_tabs, panes);
stress_test!(scrollback_full, scrollback);
stress_test!(pane_limit_open_files, pane_limit);
stress_test!(many_windows, windows);
stress_test!(image_flood, images);
stress_test!(meter_half_second, meter);
stress_test!(broadcast_many, broadcast);
stress_test!(many_blocks, blocks);
stress_test!(many_bookmarks, bookmarks);
stress_test!(many_rules, rules);
stress_test!(plugin_load, plugins);

use output::{binary as output_binary, long as output_long, structured as output_structured};

/// The soak test (see `soak`): its rounds come from `PATINA_SOAK_MINUTES`, so it is written
/// out instead of using `stress_test!`. The stress job runs the default of 3 minutes.
#[test]
#[ignore = "soak test: CI job `soak` (PATINA_SOAK_MINUTES=180); the stress job runs 3 minutes"]
fn soak_simulated_use() {
    run_scenario(soak::spec(), soak::round)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{draw, settings, WINDOW};
    use crate::App;

    /// A line that starts with right-to-left text (Hebrew, Arabic) is drawn; it used to be
    /// laid out at infinity (invisible; an overflow panic with overflow checks).
    #[test]
    fn right_to_left_text_is_drawn() {
        let shell = crate::test_env::shell();
        let (app, _events) = App::with_events(Some(shell), settings());
        let until = Instant::now() + Duration::from_secs(5);
        while !app.focused().session.visible_text().contains('$') && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));
        let mut painter = draw::Painter::new(WINDOW);
        app.focused().cache.clear();
        let before = painter.raster(&app);
        crate::blocks::tests::feed_session(
            &app.focused().session,
            "\x1b[12;4H\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{645}\u{631}\u{62d}\u{628}\u{627}",
        );
        app.focused().cache.clear();
        let after = painter.raster(&app);
        assert_eq!(before.len(), after.len());
        assert_ne!(before, after, "the text left no pixels");
    }

    /// One tree is kept between frames, as the window does: a tab with a single pane, then a
    /// tab with a split, then back. The page widgets differ in type from tab to tab and the
    /// diff must replace the tree instead of handing a split the state of another widget.
    #[test]
    fn switching_between_tabs_of_different_pages_draws() {
        let shell = crate::test_env::shell();
        let (mut app, _events) = App::with_events(Some(shell), settings());
        let mut painter = draw::Painter::new(WINDOW);
        let _ = painter.raster(&app);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let _ = app.run_action(crate::keymap::Action::SplitBeside);
        let _ = app.run_action(crate::keymap::Action::SplitBelow);
        for tab in [0, 1, 0, 1] {
            app.select_tab(tab);
            assert!(!painter.raster(&app).is_empty());
        }
    }

    /// With ligatures on, `=>` and `==` of the bundled font are drawn as one symbol; text
    /// without such pairs looks the same either way. (A pair with a line break opportunity
    /// inside, such as `->` or `!=`, is shaped as two words by the text engine and stays two
    /// characters.)
    #[test]
    fn ligatures_change_only_letter_pairs_the_font_joins() {
        let shell = crate::test_env::shell();
        let (mut app, _events) = App::with_events(Some(shell), settings());
        let until = Instant::now() + Duration::from_secs(5);
        while !app.focused().session.visible_text().contains('$') && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));
        let mut painter = draw::Painter::new(WINDOW);
        let mut both = |app: &mut App, text: &str| {
            crate::blocks::tests::feed_session(&app.focused().session, text);
            let mut frames = Vec::new();
            for ligatures in [false, true] {
                app.settings.appearance.ligatures = ligatures;
                app.focused().cache.clear();
                frames.push(painter.raster(app));
            }
            frames
        };
        let plain = both(&mut app, "\x1b[12;4Ha b c");
        assert_eq!(plain[0], plain[1], "no pair to join: the same pixels");
        let joined = both(&mut app, "\x1b[14;4Ha => b == c");
        assert_eq!(joined[0].len(), joined[1].len());
        assert_ne!(joined[0], joined[1], "=> and == are drawn as ligatures");
    }
}
