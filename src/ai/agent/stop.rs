// SPDX-License-Identifier: GPL-3.0-or-later
//! Stop ends the agent's command that still runs in its pane (see `app.rs`).
//!
//! On this computer the command is the foreground process group of the pane's terminal (the
//! shell gives every command line a group of its own). It is ended only when one of its
//! members runs a program of the agent's command line ([`runs_one_of`]): what the user started
//! in the pane after it (an editor, an ssh) is never hit. The group gets `SIGTERM`, and
//! `SIGKILL` after [`GRACE`] if it is still the pane's foreground group then. The shell is the
//! parent of the ended processes and collects them, so none stays behind as a zombie.
//!
//! On an ssh host the local foreground is the ssh connection, which must not be ended: there
//! Stop types Ctrl+C into the pane instead, as the user would.

use std::path::Path;
use std::time::Duration;

/// How long the command has to end after `SIGTERM` before it gets `SIGKILL`.
pub const GRACE: Duration = Duration::from_secs(2);

/// Whether a member of a process group (its command lines) runs one of `programs` (by the
/// name of the program, without its folder).
pub fn runs_one_of(argvs: &[Vec<String>], programs: &[String]) -> bool {
    argvs.iter().any(|argv| {
        argv.first()
            .and_then(|program| Path::new(program).file_name())
            .is_some_and(|name| programs.iter().any(|wanted| name == wanted.as_str()))
    })
}

/// Sends `signal` to the process group `group`; never to group 0 or 1 or to Patina's own
/// group. Whether it was sent.
pub fn signal_group(group: u32, signal: libc::c_int) -> bool {
    let Ok(group) = libc::pid_t::try_from(group) else {
        return false;
    };
    // SAFETY: `getpgrp` only reads.
    if group <= 1 || group == unsafe { libc::getpgrp() } {
        return false;
    }
    // SAFETY: kill only sends a signal; the negative id names the process group.
    unsafe { libc::kill(-group, signal) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn only_a_group_that_runs_the_command_counts() {
        let programs = vec!["df".to_owned(), "sort".to_owned()];
        assert!(runs_one_of(&[argv(&["/usr/bin/sort", "-n"])], &programs));
        assert!(runs_one_of(
            &[argv(&["vim"]), argv(&["df", "-h"])],
            &programs
        ));
        assert!(!runs_one_of(&[argv(&["ssh", "host"])], &programs));
        assert!(!runs_one_of(&[argv(&["sorted"])], &programs));
        assert!(!runs_one_of(&[], &programs));
        assert!(!runs_one_of(&[argv(&["df"])], &[]));
    }

    #[test]
    fn no_signal_reaches_everything_or_patina_itself() {
        assert!(!signal_group(0, 0));
        assert!(!signal_group(1, 0));
        // SAFETY: `getpgrp` only reads.
        let own = unsafe { libc::getpgrp() } as u32;
        assert!(!signal_group(own, 0));
        assert!(!signal_group(u32::MAX, 0));
    }
}
