// SPDX-License-Identifier: GPL-3.0-or-later
//! The terminfo entry `patina` in use: compiled with `tic` (as the packages do), what `tput`
//! prints for its capabilities has the intended effect in a pane, and tmux started with
//! `TERM=patina` passes true colour on. The key capabilities are checked without programs in
//! `terminfo_keys.rs`.

use std::process::{Command, Stdio};

use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, CursorShape, Rgb};

use super::vttest::Tmux;
use super::{have, repo_file, show, Checks, Conf, QUIET, SETTLE};

/// `text` as octal escapes for `printf`, so the command line typed does not show it.
fn hidden(text: &str) -> String {
    text.bytes().map(|byte| format!("\\{byte:03o}")).collect()
}

/// Prints `before` with the capability `on`, `after` with `off` (each through tput with
/// `TERM=patina`); the flags of the first characters of both.
fn styled(conf: &mut Conf, on: &str, off: &str) -> Result<(Flags, Flags), String> {
    conf.clear()?;
    conf.run(&format!(
        "TERM=patina tput {on}; printf '{}'; TERM=patina tput {off}; printf '{}\\n'",
        hidden("Q7"),
        hidden("W8")
    ))?;
    let row = conf.find_row("Q7W8").ok_or_else(|| {
        format!(
            "no output of tput {on}; the screen:\n{}",
            conf.screen().join("\n")
        )
    })?;
    let column = conf.row(row).find("Q7W8").unwrap_or_default();
    Ok((
        conf.cell(row, column).flags,
        conf.cell(row, column + 2).flags,
    ))
}

/// A style capability switches `flag` on and its partner off again.
fn style_case(conf: &mut Conf, on: &str, off: &str, flag: Flags) -> Result<(), String> {
    let (with, without) = styled(conf, on, off)?;
    if with.contains(flag) && !without.contains(flag) {
        Ok(())
    } else {
        Err(format!(
            "{on} gave {with:?}, {off} left {without:?} (expected {flag:?} only with {on})"
        ))
    }
}

/// `tput <cap>` switches the terminal mode `mode` on, `tput <off>` off.
fn mode_case(conf: &mut Conf, on: &str, off: &str, mode: TermMode) -> Result<(), String> {
    // The pane may parse the sequence a moment after the shell's marker came back: wait for it.
    conf.run(&format!("TERM=patina tput {on}"))?;
    let set = conf
        .wait_until(on, SETTLE, |conf| conf.mode().contains(mode))
        .is_ok();
    conf.run(&format!("TERM=patina tput {off}"))?;
    let reset = conf
        .wait_until(off, SETTLE, |conf| !conf.mode().contains(mode))
        .is_ok();
    if set && reset {
        Ok(())
    } else {
        Err(format!(
            "{mode:?}: {on} set it: {set}, {off} reset it: {reset}"
        ))
    }
}

/// What `tput` prints for `args` with `TERM=patina` (run directly, without a shell).
fn tput(dir: &std::path::Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("tput")
        .args(["-T", "patina"])
        .args(args)
        .env("TERMINFO", dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("tput: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!("tput {args:?}: {}", output.status))
    }
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn terminfo_entry_works_in_a_pane() {
    if !have("terminfo", "all", &["tic", "tput", "infocmp", "tmux"]) {
        return;
    }
    let mut conf = Conf::new("conformance-terminfo");
    let mut checks = Checks::new("terminfo");
    let dir = conf.h.dir().join("terminfo");
    let compiled = Command::new("tic")
        .args(["-x", "-o"])
        .arg(&dir)
        .arg(repo_file("packaging/terminfo/patina.terminfo"))
        .stdin(Stdio::null())
        .status()
        .map_err(|error| format!("tic: {error}"))
        .and_then(|status| {
            if status.success() && dir.join("p").join("patina").is_file() {
                Ok(())
            } else {
                Err(format!("tic: {status}, no {}/p/patina", dir.display()))
            }
        });
    if !checks.passed("tic", compiled) {
        checks.finish();
        return;
    }
    let infocmp = Command::new("infocmp")
        .args(["-x", "patina"])
        .env("TERMINFO", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("infocmp: {error}"))
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(format!("infocmp: {status}"))
            }
        });
    checks.record("infocmp", infocmp);
    let bytes = [
        ("Sync-begin", vec!["Sync", "1"], b"\x1b[?2026h".to_vec()),
        ("Sync-end", vec!["Sync", "2"], b"\x1b[?2026l".to_vec()),
        ("Smulx", vec!["Smulx", "3"], b"\x1b[4:3m".to_vec()),
        ("Ss", vec!["Ss", "5"], b"\x1b[5 q".to_vec()),
        ("Se", vec!["Se"], b"\x1b[0 q".to_vec()),
    ];
    for (case, args, want) in bytes {
        let got = tput(&dir, &args).and_then(|got| {
            if got == want {
                Ok(())
            } else {
                Err(format!("{:?}, expected {:?}", show(&got), show(&want)))
            }
        });
        checks.record(&format!("bytes/{case}"), got);
    }
    conf.run(&format!("export TERMINFO='{}'", dir.display()))
        .expect("TERMINFO for the shell");
    let strike = style_case(&mut conf, "smxx", "rmxx", Flags::STRIKEOUT);
    checks.record("smxx", strike);
    let italic = style_case(&mut conf, "sitm", "ritm", Flags::ITALIC);
    checks.record("sitm", italic);
    let undercurl = style_case(&mut conf, "Smulx 3", "Smulx 0", Flags::UNDERCURL);
    checks.record("Smulx", undercurl);
    let cursor = conf.run("TERM=patina tput Ss 5").and_then(|()| {
        let beam = conf.session().term.lock().cursor_style().shape;
        conf.run("TERM=patina tput Se")?;
        let back = conf.session().term.lock().cursor_style().shape;
        if beam == CursorShape::Beam && back == CursorShape::Block {
            Ok(())
        } else {
            Err(format!(
                "Ss 5 gave {beam:?}, Se gave {back:?} (beam, then block)"
            ))
        }
    });
    checks.record("Ss-Se", cursor);
    let paste = mode_case(&mut conf, "BE", "BD", TermMode::BRACKETED_PASTE);
    checks.record("BE-BD", paste);
    let focus = mode_case(&mut conf, "fe", "fd", TermMode::FOCUS_IN_OUT);
    checks.record("fe-fd", focus);
    let alternate = mode_case(&mut conf, "smcup", "rmcup", TermMode::ALT_SCREEN);
    checks.record("smcup-rmcup", alternate);
    let clear = conf.run("seq 100; TERM=patina tput E3").and_then(|()| {
        let history = conf.session().term.lock().grid().history_size();
        if history == 0 {
            Ok(())
        } else {
            Err(format!("{history} lines of scrollback left"))
        }
    });
    checks.record("E3", clear);
    let colour = true_colour_in_tmux(&mut conf);
    checks.record("tmux-true-colour", colour);
    checks.finish();
}

/// tmux started with `TERM=patina` passes a true colour on as it is (the entry says `Tc`).
fn true_colour_in_tmux(conf: &mut Conf) -> Result<(), String> {
    let config = conf.h.file("terminfo-tmux.conf", b"set -g status off\n");
    let server = Tmux::existing(&conf.h.dir().join("tmux"), "patina-terminfo", "conf");
    conf.clear()?;
    conf.start_program(
        &format!(
            "TERM=patina tmux -L patina-terminfo -f '{}' new-session -s conf",
            config.display()
        ),
        |conf| conf.mode().contains(TermMode::ALT_SCREEN),
    )?;
    conf.wait_for_text("$", SETTLE)?;
    conf.type_text(&format!(
        "printf '\\033[38;2;1;2;3m{}\\033[0m\\n'\n",
        hidden("K5")
    ));
    conf.wait_for_text("K5", SETTLE)?;
    conf.wait_stable(QUIET, SETTLE)?;
    let row = conf.find_row("K5").unwrap_or_default();
    let column = conf.row(row).find("K5").unwrap_or_default();
    let fg = conf.cell(row, column).fg;
    server.run(&["kill-server"])?;
    if fg == Color::Spec(Rgb { r: 1, g: 2, b: 3 }) {
        Ok(())
    } else {
        Err(format!("the colour arrived as {fg:?}"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hidden_text_is_octal() {
        assert_eq!(super::hidden("A1"), "\\101\\061");
    }
}
