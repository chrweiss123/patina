// SPDX-License-Identifier: GPL-3.0-or-later
//! vttest, compared with tmux: the same menus run in a Patina pane and in a detached tmux of
//! the same size, and every screen is compared as text. vttest only "verifies itself" for a
//! human looking at it; tmux is an independent, mature emulator that runs without a display,
//! and comparing with it does not tie the test to one vttest version. Equal screens pass; a
//! difference must be a documented deviation (`deviations.rs`, case `<menu path>#<screen>`).
//!
//! Not run: menu 5 (keyboard: needs a person pressing keys), 7 (VT52 mode, which the core
//! does not have; see docs/compatibility.md), 10.2 (the terminal's self-test) and 12 (vttest's
//! own settings). Items that are menus themselves (11.1, 11.2, ...) show only that menu.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{dump, have, Checks, Conf, QUIET, SETTLE, START};

/// The menu paths, as typed into vttest's menus (a submenu's items after its number).
const MENUS: &[&[&str]] = &[
    &["1"],
    &["2"],
    &["3"],
    &["4"],
    &["6", "1"],
    &["6", "2"],
    &["6", "3"],
    &["6", "4"],
    &["6", "5"],
    &["6", "6"],
    &["6", "7"],
    &["8"],
    &["9", "1"],
    &["9", "2"],
    &["9", "3"],
    &["9", "4"],
    &["9", "5"],
    &["9", "6"],
    &["9", "7"],
    &["9", "8"],
    &["9", "9"],
    &["10", "1"],
    &["10", "3"],
    &["11", "1"],
    &["11", "2"],
    &["11", "5"],
    &["11", "6"],
    &["11", "7"],
    &["11", "8"],
];

/// The most screens one menu path may show before it returns to a menu.
const MAX_STEPS: usize = 80;

/// How long a blank screen may stay before it counts as a screen of its own.
const BLANK_WAIT: Duration = Duration::from_secs(8);

/// The size of both terminals, and vttest's geometry argument for it.
const COLUMNS: usize = 80;
const LINES: usize = 24;
const GEOMETRY: &str = "24x80.80";

/// Something vttest runs in.
trait Screen {
    /// Types `text` (Return as `\r`).
    fn send(&mut self, text: &str) -> Result<(), String>;
    /// The screen once it stopped changing.
    fn settled(&mut self) -> Result<Vec<String>, String>;
}

/// vttest in the Patina pane.
struct InPatina<'a>(&'a mut Conf);

impl Screen for InPatina<'_> {
    fn send(&mut self, text: &str) -> Result<(), String> {
        self.0.type_text(text);
        Ok(())
    }

    fn settled(&mut self) -> Result<Vec<String>, String> {
        self.0.wait_stable(QUIET, SETTLE)?;
        Ok(self.0.screen())
    }
}

/// A detached tmux with a private socket in the temporary folder, killed on drop.
pub(crate) struct Tmux {
    socket: String,
    dir: PathBuf,
    target: String,
}

impl Tmux {
    /// Starts `command` (no shell) in a new detached session of `columns` × `lines` without a
    /// status line.
    pub fn start(
        dir: &Path,
        socket: &str,
        command: &[&str],
        columns: usize,
        lines: usize,
    ) -> Result<Self, String> {
        let config = dir.join(format!("{socket}.conf"));
        std::fs::write(&config, "set -g status off\nset -g escape-time 0\n")
            .map_err(|error| format!("tmux config: {error}"))?;
        let tmux = Self {
            socket: socket.to_owned(),
            dir: dir.to_path_buf(),
            target: "conf".to_owned(),
        };
        let (columns, lines) = (columns.to_string(), lines.to_string());
        let config = config.display().to_string();
        let mut args = vec![
            "-f",
            config.as_str(),
            "new-session",
            "-d",
            "-s",
            tmux.target.as_str(),
            "-x",
            columns.as_str(),
            "-y",
            lines.as_str(),
        ];
        args.extend_from_slice(command);
        tmux.run(&args)?;
        Ok(tmux)
    }

    /// The server on `socket` (sockets in `dir`) that a program in the pane started, with its
    /// session `target`; killed on drop too.
    pub fn existing(dir: &Path, socket: &str, target: &str) -> Self {
        Self {
            socket: socket.to_owned(),
            dir: dir.to_path_buf(),
            target: target.to_owned(),
        }
    }

    /// `tmux <args>` on the private socket, without a shell; its output.
    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("tmux")
            .arg("-u")
            .arg("-L")
            .arg(&self.socket)
            .args(args)
            .env("TMUX_TMPDIR", &self.dir)
            .env("LANG", "C.UTF-8")
            .env("LC_ALL", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env_remove("TMUX")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("tmux {args:?}: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "tmux {args:?}: {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// The screen of the session's pane as text rows.
    pub fn capture(&self) -> Result<Vec<String>, String> {
        let text = self.run(&["capture-pane", "-p", "-t", &self.target])?;
        Ok(text.lines().map(str::to_owned).collect())
    }
}

impl Screen for Tmux {
    fn send(&mut self, text: &str) -> Result<(), String> {
        for (index, part) in text.split('\r').enumerate() {
            if index > 0 {
                self.run(&["send-keys", "-t", &self.target, "Enter"])?;
            }
            if !part.is_empty() {
                self.run(&["send-keys", "-t", &self.target, "-l", part])?;
            }
        }
        Ok(())
    }

    fn settled(&mut self) -> Result<Vec<String>, String> {
        let until = Instant::now() + SETTLE;
        let mut last = self.capture()?;
        let mut since = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let now = self.capture()?;
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() >= QUIET || Instant::now() >= until {
                return Ok(last);
            }
        }
    }
}

impl Drop for Tmux {
    fn drop(&mut self) {
        let _ = self.run(&["kill-server"]);
    }
}

/// The DEC special graphics as the core draws them, back to the letters that select them:
/// tmux's text output may keep the letters, and both sides are compared the same way.
const DEC_GRAPHICS: [(char, char); 31] = [
    ('◆', '`'),
    ('▒', 'a'),
    ('\u{2409}', 'b'),
    ('\u{240c}', 'c'),
    ('\u{240d}', 'd'),
    ('\u{240a}', 'e'),
    ('°', 'f'),
    ('±', 'g'),
    ('\u{2424}', 'h'),
    ('\u{240b}', 'i'),
    ('┘', 'j'),
    ('┐', 'k'),
    ('┌', 'l'),
    ('└', 'm'),
    ('┼', 'n'),
    ('⎺', 'o'),
    ('⎻', 'p'),
    ('─', 'q'),
    ('⎼', 'r'),
    ('⎽', 's'),
    ('├', 't'),
    ('┤', 'u'),
    ('┴', 'v'),
    ('┬', 'w'),
    ('│', 'x'),
    ('≤', 'y'),
    ('≥', 'z'),
    ('π', '{'),
    ('≠', '|'),
    ('£', '}'),
    ('·', '~'),
];

/// A screen as compared: DEC graphics as their letters, tabs as blanks (the core keeps a tab
/// in the cell it starts at, for copying), no trailing blanks, `LINES` rows.
fn normalise(rows: &[String]) -> Vec<String> {
    let mut out: Vec<String> = rows
        .iter()
        .take(LINES)
        .map(|row| {
            row.chars()
                .map(|c| if c == '\t' { ' ' } else { c })
                .map(|c| {
                    DEC_GRAPHICS
                        .iter()
                        .find(|(glyph, _)| *glyph == c)
                        .map_or(c, |(_, letter)| *letter)
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect();
    out.resize(LINES, String::new());
    out
}

fn at_menu(screen: &[String]) -> bool {
    screen.iter().any(|row| row.contains("Enter choice number"))
}

fn at_main_menu(screen: &[String]) -> bool {
    at_menu(screen)
        && screen
            .iter()
            .any(|row| row.contains("Test of cursor movements"))
}

/// Runs one menu path from the main menu: the screens it showed, up to and including the
/// menu it returned to; then back to the main menu.
fn drive(screen: &mut impl Screen, path: &[&str]) -> Result<Vec<Vec<String>>, String> {
    for (index, choice) in path.iter().enumerate() {
        if index > 0 {
            screen.settled()?;
        }
        screen.send(&format!("{choice}\r"))?;
    }
    let mut steps = Vec::new();
    loop {
        let mut now = normalise(&screen.settled()?);
        // A blank screen is vttest pausing (after RIS it sleeps before it asks for Return):
        // a Return now would be taken early on one side and late on the other.
        let paused = Instant::now();
        while now.iter().all(String::is_empty) && paused.elapsed() < BLANK_WAIT {
            now = normalise(&screen.settled()?);
        }
        let back = at_menu(&now);
        steps.push(now);
        if back {
            break;
        }
        if steps.len() >= MAX_STEPS {
            return Err(format!("no menu after {MAX_STEPS} screens"));
        }
        screen.send("\r")?;
    }
    for _ in 0..4 {
        if at_main_menu(&normalise(&screen.settled()?)) {
            return Ok(steps);
        }
        screen.send("0\r")?;
    }
    Err("did not get back to the main menu".to_owned())
}

/// The rows that differ, `-` Patina, `+` tmux.
fn diff(patina: &[String], tmux: &[String]) -> String {
    let mut out = String::new();
    for (row, (left, right)) in patina.iter().zip(tmux).enumerate() {
        if left != right {
            out += &format!("row {row:2} - {left}\nrow {row:2} + {right}\n");
        }
    }
    out
}

/// Records every screen of a menu path, with dumps of all screens (for reading the menus)
/// and of the differences.
fn compare(checks: &mut Checks, path: &str, patina: &[Vec<String>], tmux: &[Vec<String>]) {
    let empty = Vec::new();
    for step in 0..patina.len().max(tmux.len()) {
        let case = format!("{path}#{}", step + 1);
        let left = patina.get(step).unwrap_or(&empty);
        let right = tmux.get(step).unwrap_or(&empty);
        let name = format!("vttest-{path}-{:02}", step + 1);
        dump(&format!("{name}.patina.txt"), &left.join("\n"));
        dump(&format!("{name}.tmux.txt"), &right.join("\n"));
        let result = if left == right {
            Ok(())
        } else if left.is_empty() || right.is_empty() {
            Err(format!(
                "Patina showed {} screen(s), tmux {}",
                patina.len(),
                tmux.len()
            ))
        } else {
            let diff = diff(left, right);
            dump(&format!("{name}.diff"), &diff);
            Err(format!("the screens differ:\n{diff}"))
        };
        checks.record(&case, result);
    }
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn vttest_matches_tmux() {
    if !have("vttest", "all", &["vttest", "tmux"]) {
        return;
    }
    let mut conf = Conf::new("conformance-vttest");
    let mut checks = Checks::new("vttest");
    let mut tmux = Tmux::start(
        conf.h.dir(),
        "patina-vttest",
        &["vttest", GEOMETRY],
        COLUMNS,
        LINES,
    )
    .expect("vttest in tmux");
    conf.type_text(&format!("vttest {GEOMETRY}\n"));
    conf.wait_until("vttest's main menu", START, |conf| {
        at_main_menu(&conf.screen())
    })
    .expect("vttest in Patina");
    let started = Instant::now();
    while !at_main_menu(&tmux.settled().expect("tmux")) {
        assert!(
            started.elapsed() < START,
            "vttest's main menu in tmux:\n{}",
            tmux.capture().unwrap_or_default().join("\n")
        );
    }
    for path in MENUS {
        let name = path.join(".");
        let patina = drive(&mut InPatina(&mut conf), path);
        let reference = drive(&mut tmux, path);
        match (patina, reference) {
            (Ok(patina), Ok(reference)) => compare(&mut checks, &name, &patina, &reference),
            (patina, reference) => {
                let error = |side: &str, result: &Result<Vec<Vec<String>>, String>| {
                    result
                        .as_ref()
                        .err()
                        .map(|error| format!("{side}: {error}"))
                };
                let errors: Vec<String> = [error("Patina", &patina), error("tmux", &reference)]
                    .into_iter()
                    .flatten()
                    .collect();
                checks.record(&format!("{name}#run"), Err(errors.join("; ")));
                // Both back at the main menu for the next path, as far as they can.
                break;
            }
        }
    }
    conf.type_text("0\r");
    let back = conf.shell_ready(START);
    checks.record("exit", back);
    checks.finish();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dec_graphics_are_compared_as_their_letters() {
        let rows = ["┌──┐ x".to_owned(), "│ab│   ".to_owned(), "a\tb".to_owned()];
        let screen = normalise(&rows);
        assert_eq!(screen.len(), LINES);
        assert_eq!(screen[0], "lqqk x");
        assert_eq!(screen[1], "xabx");
        assert_eq!(screen[2], "a b");
        assert!(screen[3].is_empty());
    }

    #[test]
    fn menus_are_recognised() {
        let main = [
            "1. Test of cursor movements".to_owned(),
            "Enter choice number (0 - 12):".to_owned(),
        ];
        assert!(at_main_menu(&main));
        let sub = ["Enter choice number (0 - 6):".to_owned()];
        assert!(at_menu(&sub) && !at_main_menu(&sub));
        let diff = diff(
            &["a".to_owned(), "b".to_owned()],
            &["a".to_owned(), "c".to_owned()],
        );
        assert_eq!(diff, "row  1 - b\nrow  1 + c\n");
    }
}
