// SPDX-License-Identifier: GPL-3.0-or-later
//! Conformance tests: the whole app without a window (the harness of the stress tests, see
//! `src/stress`), with real programs in a real pane of 80 × 24 cells.
//!
//! * `vttest`: vttest's menus in a Patina pane and in a detached tmux, compared screen by
//!   screen (tmux is the reference: an independent emulator that runs without a display).
//! * `answers`: the answers to queries (device attributes, status and mode reports, colours,
//!   sizes), and no answer where Patina deliberately gives none (`ci/conformance/query.py`).
//! * `widths`: the cursor advance of characters against glibc's `wcwidth`
//!   (`ci/conformance/widths.py`).
//! * `apps`: a checklist of full-screen programs (tmux, screen, vim, neovim, htop, btop, less,
//!   mc, nano, fzf): display, colours, mouse and resizing, each where it applies.
//! * `terminfo`: the entry `patina` compiled with tic and used through tput and tmux
//!   (`terminfo_keys` checks its keys in the normal test run, without programs).
//! * `keyboard`: the kitty keyboard protocol from a program's side: the flags reported after
//!   pushes, pops and sets, the limit of the stack, and the bytes of typed keys
//!   (`ci/conformance/keyprobe.py`).
//! * `render`: emoji, CJK and Hangul characters drawn by the software renderer: from a
//!   fallback font, inside their two cells.
//!
//! Every difference is either fixed or listed in `deviations.rs` (and so in
//! `docs/compatibility.md`); an unlisted one fails. The tests are ignored in the normal test
//! run; the CI job `conformance` runs them with the programs installed:
//! `cargo test --profile stress --locked conformance:: -- --ignored --test-threads=1`.
//! A program that is not installed skips its test with a notice, or fails it when
//! `PATINA_CONFORMANCE_REQUIRE=1` (set in CI). `PATINA_CONFORMANCE_REPORT=<file>` appends one
//! JSON line per case, `PATINA_CONFORMANCE_DIR=<dir>` receives text dumps of the screens.
//!
//! Sandboxed like every test: HOME, XDG folders, tmux's and screen's sockets and mc's folder
//! are in the harness's temporary folder; nothing uses the network, ssh or the desktop.

mod answers;
mod apps;
pub(crate) mod deviations;
mod keyboard;
mod render;
mod terminfo;
mod terminfo_keys;
mod vttest;
mod widths;

use std::io::Write as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Grid;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use iced::keyboard::Modifiers;
use iced::Size;

use crate::mouse_report::{self, Button};
use crate::session::{PaneId, Session};
use crate::stress::{Harness, Spec};
use crate::view::ViewEvent;
use crate::Message;

/// How long one conformance test may take in all.
const BUDGET: Duration = Duration::from_secs(1200);

/// How long the screen must stay unchanged to count as drawn.
pub(crate) const QUIET: Duration = Duration::from_millis(400);

/// How long a program may take to draw its screen.
pub(crate) const SETTLE: Duration = Duration::from_secs(10);

/// How long a program may take to start (or the shell to come back).
pub(crate) const START: Duration = Duration::from_secs(30);

/// The app with one pane of 80 × 24 cells running the test shell.
pub(crate) struct Conf {
    pub h: Harness,
    pub pane: PaneId,
}

/// One cell of the screen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellSnap {
    pub c: char,
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
}

impl CellSnap {
    /// The cell at `row`, `column` of `grid` (counted from 0).
    fn of(grid: &Grid<Cell>, row: usize, column: usize) -> Self {
        let cell = &grid[Line(row as i32)][Column(column)];
        Self {
            c: cell.c,
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags,
        }
    }

    /// Drawn in a colour other than the default text colour.
    pub fn coloured_fg(&self) -> bool {
        !matches!(self.fg, Color::Named(NamedColor::Foreground))
    }

    /// On a background other than the default one.
    pub fn coloured_bg(&self) -> bool {
        !matches!(self.bg, Color::Named(NamedColor::Background))
    }
}

impl Conf {
    /// The harness (temporary HOME and XDG folders), its pane at 80 × 24 cells, and the
    /// variables for the programs: their sockets and folders inside the temporary folder.
    pub fn new(name: &'static str) -> Self {
        let spec = Spec {
            name,
            rounds: 1,
            budget: BUDGET,
            hwm_cap_mib: 0,
            heap_noise_mib: 0,
            settings: crate::stress::settings,
        };
        let h = Harness::new(&spec);
        let pane = h.focused();
        let mut conf = Self { h, pane };
        conf.wait_for_text("$", START)
            .expect("the prompt of the test shell");
        conf.resize(80, 24).expect("a pane of 80 × 24 cells");
        let home = conf.h.dir().to_path_buf();
        let mut exports = String::from("export SHELL=/bin/sh LANG=C.UTF-8 LC_ALL=C.UTF-8");
        for (var, sub) in [
            ("TMUX_TMPDIR", "tmux"),
            ("SCREENDIR", "screen"),
            ("MC_HOME", "mc"),
        ] {
            let dir = home.join(sub);
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .expect("a private folder for the program");
            exports += &format!(" {var}='{}'", dir.display());
            // The tests run one at a time; programs the test starts itself (tmux commands)
            // find the same folders.
            std::env::set_var(var, &dir);
        }
        conf.run(&exports).expect("the variables for the programs");
        conf.clear().expect("a clear screen");
        conf
    }

    /// The session of the pane.
    pub fn session(&self) -> &Session {
        &self.h.pane(self.pane).expect("the pane is open").session
    }

    /// The terminal modes of the pane.
    pub fn mode(&self) -> TermMode {
        self.session().mode()
    }

    /// Runs `command` in the shell and waits until it ended.
    pub fn run(&mut self, command: &str) -> Result<(), String> {
        self.h.run_with(self.pane, command, false)
    }

    /// Clears the screen and the scrollback (`clear` is not needed).
    pub fn clear(&mut self) -> Result<(), String> {
        self.run(r"printf '\033[H\033[2J\033[3J'")
    }

    /// The shell answers again within `limit` (the program before it ended). The command is
    /// typed only once the prompt is back: a program that is still ending would take it as
    /// its own input.
    pub fn shell_ready(&mut self, limit: Duration) -> Result<(), String> {
        self.wait_until("the shell's prompt", limit, |conf| {
            !conf.mode().contains(TermMode::ALT_SCREEN) && conf.session().cursor_row_text() == "$"
        })?;
        let marker = self.h.start(self.pane, "true", false)?;
        if self.h.wait_for(self.pane, &marker, limit)? {
            Ok(())
        } else {
            Err(format!(
                "the shell did not answer within {limit:?} (does the program still run?); the screen:\n{}",
                self.screen().join("\n")
            ))
        }
    }

    /// Gives the pane `columns` × `lines` cells, as the canvas does when its size changes.
    pub fn resize(&mut self, columns: usize, lines: usize) -> Result<(), String> {
        let metrics = self
            .h
            .pane(self.pane)
            .ok_or("the pane is gone")?
            .metrics(self.h.app.metrics);
        // Half a cell more: the grid is the whole cells that fit.
        let size = Size::new(
            (columns as f32 + 0.5) * metrics.width,
            (lines as f32 + 0.5) * metrics.height,
        );
        self.h.resize(self.pane, size);
        let have = self.session().window_size();
        if (usize::from(have.num_cols), usize::from(have.num_lines)) == (columns, lines) {
            Ok(())
        } else {
            Err(format!(
                "the grid is {}×{}, not {columns}×{lines}",
                have.num_cols, have.num_lines
            ))
        }
    }

    /// Types `text` (keys that produce these bytes; Return is `\r`).
    pub fn type_text(&mut self, text: &str) {
        self.session().write(text.as_bytes().to_vec());
    }

    /// The rows of the screen, without trailing blanks.
    pub fn screen(&self) -> Vec<String> {
        self.session()
            .visible_text()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Row `row` of the screen (empty below the screen).
    pub fn row(&self, row: usize) -> String {
        self.screen().get(row).cloned().unwrap_or_default()
    }

    /// The first row holding `text`.
    pub fn find_row(&self, text: &str) -> Option<usize> {
        self.screen().iter().position(|row| row.contains(text))
    }

    /// The cell at `row`, `column` of the screen (counted from 0).
    pub fn cell(&self, row: usize, column: usize) -> CellSnap {
        let term = self.session().term.lock();
        CellSnap::of(term.grid(), row, column)
    }

    /// Every cell of the screen with its position (one lock of the terminal for all of them).
    pub fn cells(&self) -> Vec<(usize, usize, CellSnap)> {
        let have = self.session().window_size();
        let (columns, lines) = (usize::from(have.num_cols), usize::from(have.num_lines));
        let mut cells = Vec::with_capacity(columns * lines);
        let term = self.session().term.lock();
        let grid = term.grid();
        for row in 0..lines {
            for column in 0..columns {
                cells.push((row, column, CellSnap::of(grid, row, column)));
            }
        }
        cells
    }

    /// Takes in output until the screen (and the cursor) stayed the same for `quiet`, at most
    /// for `limit`: a program that keeps drawing (a clock, a meter) is taken as it is then.
    pub fn wait_stable(&mut self, quiet: Duration, limit: Duration) -> Result<(), String> {
        let until = Instant::now() + limit;
        let state = |conf: &Self| {
            (
                conf.session().visible_text(),
                conf.session().cursor_on_screen(),
            )
        };
        let mut last = state(&*self);
        let mut since = Instant::now();
        loop {
            self.h.idle(Duration::from_millis(50))?;
            let now = state(&*self);
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() >= quiet {
                return Ok(());
            }
            if Instant::now() >= until {
                return Ok(());
            }
        }
    }

    /// Takes in output until `ok` holds; fails after `limit` with the screen.
    pub fn wait_until(
        &mut self,
        what: &str,
        limit: Duration,
        mut ok: impl FnMut(&Self) -> bool,
    ) -> Result<(), String> {
        let until = Instant::now() + limit;
        loop {
            if ok(&*self) {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(format!(
                    "{what}: not within {limit:?}; the screen:\n{}",
                    self.screen().join("\n")
                ));
            }
            self.h.idle(Duration::from_millis(50))?;
        }
    }

    /// Takes in output until a row holds `text`.
    pub fn wait_for_text(&mut self, text: &str, limit: Duration) -> Result<(), String> {
        self.wait_until(&format!("{text:?} on the screen"), limit, |conf| {
            conf.find_row(text).is_some()
        })
    }

    /// Starts `command` in the shell and waits until `ready` holds and the screen is drawn.
    pub fn start_program(
        &mut self,
        command: &str,
        ready: impl FnMut(&Self) -> bool,
    ) -> Result<(), String> {
        self.type_text(&format!("{command}\n"));
        self.wait_until(&format!("`{command}` started"), START, ready)?;
        self.wait_stable(QUIET, SETTLE)
    }

    /// A click with the left button on `row`, `column` (counted from 0) of a program that asked
    /// for the mouse, delivered as the canvas delivers it (the report for the pane's modes).
    pub fn click(&mut self, row: usize, column: usize) -> Result<(), String> {
        let mode = self.mode();
        let encode =
            |event| mouse_report::encode(mode, event, Modifiers::empty(), column + 1, row + 1);
        let press = encode(mouse_report::Event::Press(Button::Left))
            .ok_or_else(|| format!("the program did not ask for the mouse (modes {mode:?})"))?;
        let release = encode(mouse_report::Event::Release(Button::Left)).unwrap_or_default();
        let _ = self
            .h
            .app
            .update(Message::View(self.pane, ViewEvent::Press(press)));
        if !release.is_empty() {
            let _ = self
                .h
                .app
                .update(Message::View(self.pane, ViewEvent::Write(release)));
        }
        Ok(())
    }

    /// One notch of the mouse wheel (towards the user: `down`) over `row`, `column`.
    pub fn wheel(&mut self, down: bool, row: usize, column: usize) -> Result<(), String> {
        let mode = self.mode();
        let bytes = mouse_report::encode(
            mode,
            mouse_report::Event::Wheel { up: !down },
            Modifiers::empty(),
            column + 1,
            row + 1,
        )
        .ok_or_else(|| format!("the program did not ask for the mouse (modes {mode:?})"))?;
        let _ = self
            .h
            .app
            .update(Message::View(self.pane, ViewEvent::Write(bytes)));
        Ok(())
    }
}

/// The results of one test: each case is reported; a failed case that is not a documented
/// deviation fails the test at the end (after all cases ran).
pub(crate) struct Checks {
    suite: &'static str,
    failures: Vec<String>,
}

impl Checks {
    pub fn new(suite: &'static str) -> Self {
        Self {
            suite,
            failures: Vec::new(),
        }
    }

    /// A case that should match: a failure is a documented deviation or fails the test.
    pub fn record(&mut self, case: &str, result: Result<(), String>) {
        match result {
            Ok(()) => report(self.suite, case, "pass", ""),
            Err(detail) => match deviations::find(self.suite, case) {
                Some(deviation) => report(
                    self.suite,
                    case,
                    "deviation",
                    &format!("{} (documented): {detail}", deviation.id),
                ),
                None => {
                    report(self.suite, case, "fail", &detail);
                    self.failures.push(format!("{case}: {detail}"));
                }
            },
        }
    }

    /// `record`, and whether the case passed (the cases after it need it).
    pub fn passed(&mut self, case: &str, result: Result<(), String>) -> bool {
        let ok = result.is_ok();
        self.record(case, result);
        ok
    }

    /// A case whose expected result is itself a documented deviation (an answer Patina
    /// deliberately does not give): matching it is reported as that deviation, anything else
    /// fails (the documentation would be out of date).
    pub fn record_expected(&mut self, case: &str, result: Result<(), String>) {
        match (result, deviations::find(self.suite, case)) {
            (Ok(()), Some(deviation)) => report(
                self.suite,
                case,
                "deviation",
                &format!("{} (documented)", deviation.id),
            ),
            (Ok(()), None) => report(self.suite, case, "pass", ""),
            (Err(detail), _) => {
                report(self.suite, case, "fail", &detail);
                self.failures.push(format!("{case}: {detail}"));
            }
        }
    }

    /// A case that does not apply (recorded, never silently left out).
    pub fn not_applicable(&mut self, case: &str, why: &str) {
        report(self.suite, case, "n/a", why);
    }

    /// Fails the test if a case failed.
    pub fn finish(self) {
        assert!(
            self.failures.is_empty(),
            "{} case(s) of {} failed:\n\n{}",
            self.failures.len(),
            self.suite,
            self.failures.join("\n\n")
        );
    }
}

/// Appends one JSON line to `PATINA_CONFORMANCE_REPORT` (and prints it).
pub(crate) fn report(suite: &str, case: &str, verdict: &str, detail: &str) {
    let line = serde_json::json!({
        "suite": suite,
        "case": case,
        "verdict": verdict,
        "detail": detail,
    });
    eprintln!("conformance: {line}");
    let Some(path) = std::env::var_os("PATINA_CONFORMANCE_REPORT") else {
        return;
    };
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| writeln!(file, "{line}"));
    if let Err(error) = written {
        eprintln!("conformance report: cannot write: {error}");
    }
}

/// Writes `text` as the file `name` into `PATINA_CONFORMANCE_DIR` (the CI artifact).
pub(crate) fn dump(name: &str, text: &str) {
    let Some(dir) = std::env::var_os("PATINA_CONFORMANCE_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let file: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(file), text));
    if let Err(error) = written {
        eprintln!("conformance dump {name}: cannot write: {error}");
    }
}

/// Whether `program` is found in `PATH`.
pub(crate) fn installed(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// Whether missing programs fail the tests (`PATINA_CONFORMANCE_REQUIRE=1`, set in CI).
fn required() -> bool {
    std::env::var("PATINA_CONFORMANCE_REQUIRE").is_ok_and(|value| value == "1")
}

/// Whether the programs of a test are installed. A missing one skips the test with a
/// notice, or fails it where they are required.
pub(crate) fn have(suite: &str, case: &str, programs: &[&str]) -> bool {
    let missing: Vec<&str> = programs
        .iter()
        .copied()
        .filter(|program| !installed(program))
        .collect();
    if missing.is_empty() {
        return true;
    }
    let detail = format!("not installed: {}", missing.join(", "));
    assert!(
        !required(),
        "{suite} {case}: {detail} (PATINA_CONFORMANCE_REQUIRE=1)"
    );
    eprintln!("conformance {suite} {case}: skipped, {detail}");
    report(suite, case, "skipped", &detail);
    false
}

/// Bytes as readable text (`\x1b[0n`).
pub(crate) fn show(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

/// A file of the repository (the probes in `ci/conformance`).
pub(crate) fn repo_file(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

#[cfg(test)]
mod tests {
    use super::deviations::ALL;

    const DOC: &str = include_str!("../../docs/compatibility.md");

    /// Every deviation has its anchor in docs/compatibility.md, and every anchor there is a
    /// deviation: the table and the page cannot drift apart.
    #[test]
    fn deviations_are_documented() {
        let mut seen = std::collections::HashSet::new();
        for deviation in ALL {
            assert!(seen.insert(deviation.id), "{} twice", deviation.id);
            assert!(
                deviation
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{}: lower case, digits and dashes only",
                deviation.id
            );
            assert!(
                ["vttest", "answers", "widths", "apps", "terminfo", "keyboard", "render"]
                    .contains(&deviation.suite),
                "{}: unknown suite {}",
                deviation.id,
                deviation.suite
            );
            assert!(!deviation.why.trim().is_empty(), "{}: why?", deviation.id);
            assert!(!deviation.layer.name().is_empty());
            assert!(!deviation.case.is_empty(), "{}: which case?", deviation.id);
            let anchor = format!("<a id=\"{}\"></a>", deviation.id);
            assert!(
                DOC.contains(&anchor),
                "docs/compatibility.md lacks {anchor} for the deviation {}",
                deviation.id
            );
        }
        for part in DOC.split("<a id=\"").skip(1) {
            let id = part.split('"').next().unwrap_or_default();
            assert!(
                ALL.iter().any(|deviation| deviation.id == id),
                "docs/compatibility.md has the anchor {id}, but no deviation has that id"
            );
        }
    }

    /// A deviation covers its case exactly, or every case starting with what comes before a
    /// final `*`.
    #[test]
    fn deviations_match_cases_and_prefixes() {
        for deviation in ALL {
            for case in deviation.case.split_whitespace() {
                let case = case.trim_end_matches('*');
                assert!(super::deviations::find(deviation.suite, case).is_some());
            }
        }
        assert!(super::deviations::find("vttest", "1#4").is_some());
        assert!(super::deviations::find("vttest", "1#5").is_none());
        assert!(super::deviations::find("vttest", "6.3#2").is_some());
        assert!(super::deviations::find("answers", "no such case").is_none());
        assert!(super::deviations::find("no such suite", "osc52").is_none());
    }
}
