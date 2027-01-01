// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: the environment of the programs the tests start, fixed so that no result
//! depends on the machine (its `/bin/sh`, locale, prompt, readline settings or login shell).
//!
//! * [`sh`] is the POSIX shell of the tests: `/bin/sh`, or the absolute path in
//!   `$PATINA_TEST_SH` to run them with another one (e.g. bash, as on systems where `/bin/sh`
//!   is bash; the CI job `test-arch-de` runs them on such a system).
//! * [`child_env`] goes to every program a test starts in a PTY (see `Session::start`): a fixed
//!   prompt, no start-up file, no history file, readline settings of its own (bracketed paste
//!   off, as with a shell without line editing) and the C locale. A test's own variables win.
//! * The UI language, the colour scheme and the interface scale are per test thread (see
//!   `i18n`, `colors`, `theme::dim`), and the desktop is never asked for its colour scheme or
//!   animation setting (see `colors`, `portal`), so tests neither follow the machine nor
//!   disturb each other.
//! * [`app`] and [`key_press`] are the application and the key presses most tests use.
//! * [`alone`] runs a test again in a process of its own, for measurements of the whole
//!   process (its resident memory) that other tests running beside it would disturb.

use crate::session::Shell;
use iced::keyboard::key::{NativeCode, Physical};
use iced::keyboard::{self, Key, Modifiers};

/// The variable that names another POSIX shell for the tests.
const SH_VAR: &str = "PATINA_TEST_SH";

/// Readline settings for bash (and every other readline program) started by a test.
const INPUTRC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/test_env.inputrc");

/// The POSIX shell of the tests: `$PATINA_TEST_SH` if it is an absolute path, else `/bin/sh`.
pub fn sh() -> String {
    std::env::var(SH_VAR)
        .ok()
        .filter(|path| path.starts_with('/'))
        .unwrap_or_else(|| "/bin/sh".to_owned())
}

/// [`sh`] as the program of a pane, without arguments.
pub fn shell() -> Shell {
    Shell::new(sh(), Vec::new())
}

/// A program of a pane that prints nothing and stays: for tests that feed the pane themselves.
pub fn quiet_shell() -> Shell {
    Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()])
}

/// The application of a test, its pane running [`shell`].
pub fn app() -> crate::App {
    crate::App::with_shell(Some(shell())).0
}

/// An application whose settings live in a fresh config file under `dir`.
pub fn app_with_config(dir: &std::path::Path) -> crate::App {
    let path = dir.join("patina").join("config.toml");
    let report = crate::config::load_from(&path);
    crate::App::build(Some(shell()), Some(path), report, None, true).0
}

/// A first press of `key` with `modifiers`, typing `text`, as the application gets it.
pub fn key_press(key: Key, modifiers: Modifiers, text: Option<&str>) -> crate::Message {
    crate::Message::Key(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Unidentified(NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers,
        text: text.map(Into::into),
        repeat: false,
    })
}

/// Set in the process [`alone`] starts.
const ALONE_VAR: &str = "PATINA_TEST_ALONE";

/// `true` in a process of the test binary that runs only the test `name` (its full path, e.g.
/// `plugin_rt::tests::many_calls_do_not_grow_memory`): the caller then does its work. Else it
/// starts that process, asserts that the test passed there and gives `false` (the caller is
/// done). For measurements of the whole process: the tests beside it in this one allocate and
/// free memory at the same time.
pub fn alone(name: &str) -> bool {
    if std::env::var_os(ALONE_VAR).is_some() {
        return true;
    }
    let exe = std::env::current_exe().expect("the path of the test binary");
    let output = std::process::Command::new(exe)
        .args([name, "--exact", "--test-threads=1", "--include-ignored"])
        .env(ALONE_VAR, "1")
        .output()
        .expect("the test binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{name} alone: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

/// The fixed environment of a program started in a PTY by a test (before the test's own).
pub fn child_env() -> [(String, String); 9] {
    [
        // dash's prompt (`$ `, `# ` for root); bash as `sh` would show `sh-5.2$ `.
        ("PS1", "$ "),
        ("PS2", "> "),
        // No start-up file: an interactive POSIX shell (and bash as `sh`) reads `$ENV`.
        ("ENV", ""),
        ("HISTFILE", "/dev/null"),
        // bash turns bracketed paste on by default (5.1 and newer), dash has no line editing:
        // off, so that a paste behaves the same with both.
        ("INPUTRC", INPUTRC),
        ("LANG", "C.UTF-8"),
        ("LC_ALL", "C.UTF-8"),
        ("LANGUAGE", ""),
        ("TZ", "UTC"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_shell_is_absolute_and_its_environment_is_fixed() {
        assert!(sh().starts_with('/'));
        assert!(std::path::Path::new(INPUTRC).is_file());
        let rc = std::fs::read_to_string(INPUTRC).unwrap();
        assert!(rc.contains("set enable-bracketed-paste off"));
        let env = child_env();
        assert!(env
            .iter()
            .any(|(name, value)| name == "PS1" && value == "$ "));
        assert!(env
            .iter()
            .any(|(name, value)| name == "LC_ALL" && value == "C.UTF-8"));
    }
}
