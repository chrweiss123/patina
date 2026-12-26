// SPDX-License-Identifier: GPL-3.0-or-later
//! The checklist of full-screen programs: each one runs in the pane (80 × 24, then 100 × 30)
//! with a fresh HOME and without user configuration, and is checked for what applies of
//! display, colours, mouse and resizing (cases `<program>/<aspect>`; what does not apply is
//! recorded as such). Input is typed as the bytes the keys send (the key encoding has tests of
//! its own); clicks and the wheel go through the pane like the canvas sends them.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use super::vttest::Tmux;
use super::{have, Checks, Conf, QUIET, SETTLE, START};

/// `Ok` if `ok`, else what was expected and the screen.
fn expect(conf: &Conf, ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!(
            "expected {what}; the screen:\n{}",
            conf.screen().join("\n")
        ))
    }
}

/// A box-drawing character.
fn is_box(c: char) -> bool {
    ('\u{2500}'..='\u{257f}').contains(&c)
}

/// Some visible character on the screen is drawn in a colour of its own.
fn has_coloured_text(conf: &Conf) -> bool {
    conf.cells()
        .iter()
        .any(|(_, _, cell)| !cell.c.is_whitespace() && cell.coloured_fg())
}

/// Some row has a box-drawing character in `column`.
fn box_in_column(conf: &Conf, column: usize) -> bool {
    let lines = usize::from(conf.session().window_size().num_lines);
    (0..lines).any(|row| is_box(conf.cell(row, column).c))
}

/// Runs a checklist; an error that stops it early is the case `<program>/run`.
fn checklist(
    program: &'static str,
    binaries: &[&str],
    checks_of: fn(&mut Conf, &mut Checks) -> Result<(), String>,
) {
    if !have("apps", program, binaries) {
        return;
    }
    let mut conf = Conf::new(program);
    let mut checks = Checks::new("apps");
    let result = checks_of(&mut conf, &mut checks);
    checks.record(&format!("{program}/run"), result);
    checks.finish();
}

/// Resizes the pane to 100 × 30 and waits until the program drew again.
fn grow(conf: &mut Conf) -> Result<(), String> {
    conf.resize(100, 30)?;
    conf.wait_stable(QUIET, SETTLE)
}

// --- tmux -----------------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn tmux() {
    checklist("tmux", &["tmux"], tmux_checks);
}

fn tmux_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let server = Tmux::existing(&conf.h.dir().join("tmux"), "patina-app", "conf");
    let started = conf.start_program(
        "tmux -L patina-app -f /dev/null new-session -s conf",
        |conf| conf.row(23).contains("[conf]"),
    );
    if !checks.passed("tmux/display", started) {
        return Ok(());
    }
    let status = conf.cell(23, 0).bg;
    checks.record(
        "tmux/colours",
        expect(
            conf,
            matches!(status, Color::Named(NamedColor::Green) | Color::Indexed(2)),
            &format!("a green status line, not {status:?}"),
        ),
    );
    let mouse = tmux_mouse(conf, &server);
    checks.record("tmux/mouse", mouse);
    grow(conf)?;
    checks.record(
        "tmux/resize",
        expect(
            conf,
            conf.row(29).contains("[conf]"),
            "the status line in row 30",
        ),
    );
    server.run(&["kill-server"])?;
    checks.record("tmux/quit", conf.shell_ready(START));
    Ok(())
}

/// With the mouse on and two panes, a click into the upper pane makes it the active one.
fn tmux_mouse(conf: &mut Conf, server: &Tmux) -> Result<(), String> {
    server.run(&["set", "-g", "mouse", "on"])?;
    server.run(&["split-window", "-t", "conf"])?;
    conf.wait_stable(QUIET, SETTLE)?;
    let active = || server.run(&["display", "-p", "-t", "conf", "#{pane_index}"]);
    let before = active()?;
    conf.click(2, 5)?;
    conf.wait_stable(QUIET, SETTLE)?;
    let after = active()?;
    if (before.trim(), after.trim()) == ("1", "0") {
        Ok(())
    } else {
        Err(format!(
            "active pane {:?} before and {:?} after a click into the upper pane (1, then 0)",
            before.trim(),
            after.trim()
        ))
    }
}

// --- screen ---------------------------------------------------------------------------------

/// The screen session of the test, ended on drop (screen keeps it when its terminal goes).
struct ScreenSession(PathBuf);

impl Drop for ScreenSession {
    fn drop(&mut self) {
        let _ = Command::new("screen")
            .args(["-S", "patina-conf", "-X", "quit"])
            .env("SCREENDIR", &self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn screen() {
    checklist("screen", &["screen"], screen_checks);
}

fn screen_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let _session = ScreenSession(conf.h.dir().join("screen"));
    let started = conf
        .start_program("screen -q -c /dev/null -S patina-conf", |conf| {
            conf.mode().contains(TermMode::ALT_SCREEN) && conf.row(0).starts_with('$')
        })
        .and_then(|()| {
            // A second window (Ctrl+A c) with its own shell.
            conf.type_text("\x01c");
            conf.wait_stable(QUIET, SETTLE)?;
            conf.type_text("echo win$WINDOW\n");
            conf.wait_until("the second window", SETTLE, |conf| {
                conf.screen().iter().any(|row| row == "win1")
            })
        });
    if !checks.passed("screen/display", started) {
        return Ok(());
    }
    conf.type_text("printf '\\033[31mRED\\033[0m\\n'\n");
    conf.wait_until("the red word", SETTLE, |conf| {
        conf.screen().iter().any(|row| row == "RED")
    })?;
    let row = conf
        .screen()
        .iter()
        .position(|row| row == "RED")
        .unwrap_or_default();
    let red = conf.cell(row, 0).fg;
    checks.record(
        "screen/colours",
        expect(
            conf,
            matches!(red, Color::Named(NamedColor::Red) | Color::Indexed(1)),
            &format!("red text, not {red:?}"),
        ),
    );
    checks.not_applicable(
        "screen/mouse",
        "screen has no mouse support of its own without configuration",
    );
    grow(conf)?;
    conf.type_text("stty size\n");
    let size = conf.wait_until("stty size", SETTLE, |conf| {
        conf.screen().iter().any(|row| row == "30 100")
    });
    checks.record("screen/resize", size);
    conf.type_text("exit\n");
    conf.wait_stable(QUIET, SETTLE)?;
    conf.type_text("exit\n");
    checks.record("screen/quit", conf.shell_ready(START));
    Ok(())
}

// --- vim and neovim -------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn vim() {
    checklist("vim", &["vim"], vim_checks);
}

fn vim_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    editor_checks(conf, checks, "vim", "vim -u NONE -N -i NONE")
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn neovim() {
    checklist("neovim", &["nvim"], neovim_checks);
}

fn neovim_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    editor_checks(conf, checks, "neovim", "nvim --clean")
}

/// A shell script of 40 lines.
fn sample_script() -> String {
    let mut text = String::from("#!/bin/sh\n");
    for line in 2..=40 {
        text += &format!("echo \"line {line} of the sample\"\n");
    }
    text
}

/// The ruler shows line 5, column 3 in the last row `last` or the status line above it (neovim
/// has one by default).
fn ruler_at(conf: &Conf, last: usize) -> bool {
    conf.row(last).contains("5,3") || conf.row(last - 1).contains("5,3")
}

fn editor_checks(
    conf: &mut Conf,
    checks: &mut Checks,
    name: &str,
    command: &str,
) -> Result<(), String> {
    let file = conf.h.file("sample.sh", sample_script().as_bytes());
    let started = conf.start_program(command, |conf| {
        (1..=10).all(|row| conf.row(row).starts_with('~'))
    });
    if !checks.passed(&format!("{name}/display"), started) {
        return Ok(());
    }
    conf.type_text(&format!(
        ":set mouse=a ruler\r:syntax on\r:e {}\r",
        file.display()
    ));
    conf.wait_until("the file", SETTLE, |conf| conf.row(1).contains("line 2"))?;
    conf.wait_stable(QUIET, SETTLE)?;
    checks.record(
        &format!("{name}/colours"),
        expect(conf, has_coloured_text(conf), "syntax colours"),
    );
    let mouse = conf
        .click(4, 2)
        .and_then(|()| conf.wait_until("the ruler at 5,3", SETTLE, |conf| ruler_at(conf, 23)));
    checks.record(&format!("{name}/mouse"), mouse);
    grow(conf)?;
    checks.record(
        &format!("{name}/resize"),
        expect(conf, ruler_at(conf, 29), "the ruler at the bottom"),
    );
    conf.type_text(":qa!\r");
    checks.record(&format!("{name}/quit"), conf.shell_ready(START));
    Ok(())
}

// --- htop and btop --------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn htop() {
    checklist("htop", &["htop"], htop_checks);
}

fn htop_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let started = conf.start_program("htop", |conf| conf.find_row("Tasks:").is_some());
    if !checks.passed("htop/display", started) {
        return Ok(());
    }
    checks.record(
        "htop/colours",
        expect(conf, has_coloured_text(conf), "coloured meters"),
    );
    let mouse = htop_mouse(conf);
    checks.record("htop/mouse", mouse);
    grow(conf)?;
    let header = conf.find_row("PID").unwrap_or_default();
    let (left, right) = (conf.cell(header, 0), conf.cell(header, 99));
    checks.record(
        "htop/resize",
        expect(
            conf,
            left.coloured_bg() && left.bg == right.bg,
            "the column header across all 100 columns",
        ),
    );
    conf.type_text("q");
    checks.record("htop/quit", conf.shell_ready(START));
    Ok(())
}

/// A click on the column header USER sorts by it: the header's highlight moves there.
fn htop_mouse(conf: &mut Conf) -> Result<(), String> {
    let row = conf.find_row("PID").ok_or("no column header")?;
    let column = conf.row(row).find("USER").ok_or("no column USER")?;
    let before = conf.cell(row, column).bg;
    conf.click(row, column + 1)?;
    conf.wait_until("the sort highlight on USER", SETTLE, |conf| {
        conf.cell(row, column).bg != before
    })
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn btop() {
    checklist("btop", &["btop"], btop_checks);
}

fn btop_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let framed = |conf: &Conf| {
        conf.screen()
            .iter()
            .any(|row| row.contains('╭') || row.contains('┌'))
    };
    let started = conf.start_program("btop --utf-force", framed);
    if !checks.passed("btop/display", started) {
        return Ok(());
    }
    checks.record(
        "btop/colours",
        expect(conf, has_coloured_text(conf), "coloured graphs"),
    );
    // Best effort: a click has no effect that stays put to check; btop must take it and go on.
    let mouse = conf.click(1, 3).and_then(|()| {
        conf.wait_stable(QUIET, SETTLE)?;
        expect(conf, framed(&*conf), "btop still drawing after a click")
    });
    checks.record("btop/mouse", mouse);
    grow(conf)?;
    checks.record(
        "btop/resize",
        expect(conf, box_in_column(conf, 99), "boxes up to column 100"),
    );
    conf.type_text("q");
    checks.record("btop/quit", conf.shell_ready(START));
    Ok(())
}

// --- less -----------------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn less() {
    checklist("less", &["less", "seq"], less_checks);
}

/// The number shown in `row`, if the row is one.
fn number_in(conf: &Conf, row: usize) -> Option<usize> {
    conf.row(row).trim().parse().ok()
}

fn less_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let started = conf.start_program("seq 1000 | less --mouse", |conf| {
        number_in(conf, 0) == Some(1) && number_in(conf, 22) == Some(23)
    });
    if !checks.passed("less/display", started) {
        return Ok(());
    }
    checks.not_applicable("less/colours", "plain text");
    let wheel = conf.wheel(true, 5, 5).and_then(|()| {
        conf.wait_until("scrolled down", SETTLE, |conf| {
            number_in(conf, 0).is_some_and(|first| first > 1)
        })
    });
    checks.record("less/mouse", wheel);
    grow(conf)?;
    let first = number_in(conf, 0).unwrap_or_default();
    checks.record(
        "less/resize",
        expect(
            conf,
            first > 0 && (0..29).all(|row| number_in(conf, row) == Some(first + row)),
            "29 lines of text",
        ),
    );
    conf.type_text("q");
    let quit = conf
        .wait_until("the main screen back", SETTLE, |conf| {
            !conf.mode().contains(TermMode::ALT_SCREEN)
        })
        .and_then(|()| conf.shell_ready(START));
    checks.record("less/quit", quit);
    Ok(())
}

// --- mc -------------------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn mc() {
    checklist("mc", &["mc"], mc_checks);
}

fn mc_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let started = conf.start_program("mc -u", |conf| {
        let keys = conf.row(23);
        keys.contains("Help") && keys.contains("Quit")
    });
    if !checks.passed("mc/display", started) {
        return Ok(());
    }
    checks.record(
        "mc/colours",
        expect(conf, conf.cell(3, 2).coloured_bg(), "coloured panels"),
    );
    let mouse = mc_mouse(conf);
    checks.record("mc/mouse", mouse);
    grow(conf)?;
    checks.record(
        "mc/resize",
        expect(
            conf,
            conf.row(29).contains("Help") && box_in_column(conf, 99),
            "panels and keys across 100 × 30",
        ),
    );
    // F10, and Return should mc ask.
    conf.type_text("\x1b[21~");
    conf.wait_stable(QUIET, SETTLE)?;
    if conf.find_row("really want to quit").is_some() {
        conf.type_text("\r");
    }
    checks.record("mc/quit", conf.shell_ready(START));
    Ok(())
}

/// A click on "Left" in the menu bar opens that menu.
fn mc_mouse(conf: &mut Conf) -> Result<(), String> {
    let column = conf.row(0).find("Left").ok_or("no menu bar")?;
    conf.click(0, column + 1)?;
    conf.wait_for_text("Listing", SETTLE)?;
    conf.type_text("\x1b\x1b");
    conf.wait_stable(QUIET, SETTLE)
}

// --- nano -----------------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn nano() {
    checklist("nano", &["nano"], nano_checks);
}

fn nano_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let mut text = String::new();
    for line in 1..=10 {
        text += &format!("line {line:02} of the sample text\n");
    }
    let file = conf.h.file("sample.txt", text.as_bytes());
    let started = conf.start_program(
        &format!("nano --ignorercfiles -m '{}'", file.display()),
        |conf| {
            // nano leaves "GNU nano <version>" out of its title bar when the path does not fit
            // beside it, and the temporary folder's name grows with the process id.
            let title = conf.row(0);
            (title.contains("GNU nano") || title.contains("sample.txt"))
                && conf.row(1).contains("line 01")
        },
    );
    if !checks.passed("nano/display", started) {
        return Ok(());
    }
    let title = conf.cell(0, 3);
    checks.record(
        "nano/colours",
        expect(
            conf,
            title.flags.contains(Flags::INVERSE) || title.coloured_bg(),
            "an inverse title bar",
        ),
    );
    let mouse = nano_mouse(conf);
    checks.record("nano/mouse", mouse);
    grow(conf)?;
    checks.record(
        "nano/resize",
        expect(
            conf,
            conf.row(28).contains("^G") && conf.row(29).contains("^X"),
            "the help lines in rows 29 and 30",
        ),
    );
    conf.type_text("\x18");
    checks.record("nano/quit", conf.shell_ready(START));
    Ok(())
}

/// A click on line 3, column 5 puts the cursor there (Ctrl+C shows where it is).
fn nano_mouse(conf: &mut Conf) -> Result<(), String> {
    conf.click(3, 4)?;
    conf.wait_stable(QUIET, SETTLE)?;
    conf.type_text("\x03");
    conf.wait_until("the cursor at line 3, column 5", SETTLE, |conf| {
        conf.screen().iter().any(|row| {
            // nano pads the numbers: "[ line  3/11 (27%), col  5/27 ( 18%) ... ]".
            let words = row.split_whitespace().collect::<Vec<_>>().join(" ");
            words.contains("line 3/") && words.contains("col 5/")
        })
    })
}

// --- fzf ------------------------------------------------------------------------------------

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn fzf() {
    checklist("fzf", &["fzf", "seq"], fzf_checks);
}

/// Whether the shell shows `text` as a row of its own on the main screen.
fn printed(conf: &Conf, text: &str) -> bool {
    !conf.mode().contains(TermMode::ALT_SCREEN) && conf.screen().iter().any(|row| row == text)
}

fn fzf_checks(conf: &mut Conf, checks: &mut Checks) -> Result<(), String> {
    let all = |conf: &Conf| conf.find_row("100/100").is_some();
    let started = conf.start_program("seq 100 | fzf", all);
    if !checks.passed("fzf/display", started) {
        return Ok(());
    }
    checks.record(
        "fzf/colours",
        expect(
            conf,
            has_coloured_text(conf),
            "a coloured prompt and pointer",
        ),
    );
    let mouse = fzf_mouse(conf);
    checks.record("fzf/mouse", mouse);
    conf.shell_ready(START)?;
    conf.clear()?;
    conf.start_program("seq 100 | fzf", all)?;
    grow(conf)?;
    checks.record(
        "fzf/resize",
        expect(
            conf,
            conf.row(29).starts_with('>') && all(&*conf),
            "the prompt in row 30",
        ),
    );
    conf.type_text("42");
    let typed = conf.wait_for_text("1/100", SETTLE).and_then(|()| {
        conf.type_text("\r");
        conf.wait_until("fzf printed 42", SETTLE, |conf| printed(conf, "42"))
    });
    checks.record("fzf/quit", typed.and_then(|()| conf.shell_ready(START)));
    Ok(())
}

/// A click on the item 3 selects it; Return prints it.
fn fzf_mouse(conf: &mut Conf) -> Result<(), String> {
    let row = conf
        .screen()
        .iter()
        // "  3" and fzf's scroll bar at the right edge.
        .position(|row| row.split_whitespace().next() == Some("3"))
        .ok_or("no item 3 on the screen")?;
    conf.click(row, 2)?;
    conf.wait_stable(QUIET, SETTLE)?;
    conf.type_text("\r");
    conf.wait_until("fzf printed 3", SETTLE, |conf| printed(conf, "3"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_drawing_characters_are_recognised() {
        assert!(is_box('─') && is_box('╭') && is_box('│') && is_box('╯'));
        assert!(!is_box('-') && !is_box('|') && !is_box('▒'));
    }

    #[test]
    fn the_sample_script_has_forty_lines() {
        let script = sample_script();
        assert_eq!(script.lines().count(), 40);
        assert!(script.starts_with("#!/bin/sh\necho \"line 2 of the sample\"\n"));
    }
}
