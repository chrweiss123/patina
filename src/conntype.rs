// SPDX-License-Identifier: GPL-3.0-or-later
//! The connection types beside ssh and tsh (see `docs/connection-types.md`): whether their
//! program is installed here, and the hint when it is not.
//!
//! mosh and telnet are separate programs, started like ssh (`hosts::command` builds their
//! argument vector, never a shell command line). Patina never installs them: a connection
//! type whose program is missing is not offered (the picker) or refused with this module's
//! hint. Whether `mosh-server` exists on the host is mosh's own check. A serial console needs
//! no program (Patina opens the device, see `serial_port.rs`).

use crate::hosts::Connect;
use crate::i18n::{fill, tr};

/// The program a connection runs, looked up in `PATH` when it starts; `None` for ssh and tsh
/// (always offered: their absence shows when they start) and for a serial console (no program).
fn needed_program(connect: Connect) -> Option<&'static str> {
    match connect {
        Connect::Mosh => Some("mosh"),
        Connect::Telnet(_) => Some("telnet"),
        Connect::Ssh | Connect::Tsh | Connect::Serial => None,
    }
}

/// Whether `connect` can start with the search path `path`: mosh and telnet only when their
/// program is installed. Patina never installs anything; mosh checks for `mosh-server` on the
/// host itself.
pub fn available_in(connect: Connect, path: Option<&std::ffi::OsStr>) -> bool {
    needed_program(connect)
        .is_none_or(|program| crate::envpath::find_in_path(program, path).is_some())
}

/// [`available_in`] with this process' `PATH`.
pub fn available(connect: Connect) -> bool {
    available_in(connect, std::env::var_os("PATH").as_deref())
}

/// `Ok` when `connect` can start here (see [`available`]), else the hint for the user: which
/// program is missing and how it is usually installed (text only; Patina runs nothing).
pub fn require(connect: Connect) -> Result<(), String> {
    require_with(connect, available(connect))
}

/// [`require`] with the answer of [`available`] already known.
pub fn require_with(connect: Connect, available: bool) -> Result<(), String> {
    match needed_program(connect) {
        Some(program) if !available => Err(missing_text(program)),
        _ => Ok(()),
    }
}

/// "<program> is not installed on this computer …" with the usual package commands.
pub fn missing_text(program: &str) -> String {
    fill(
        tr("{program} is not installed on this computer. Install it with your package manager (for example “sudo pacman -S {program}” or “sudo apt install {program}”); Patina never installs anything."),
        &[("program", program)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mosh_and_telnet_need_their_program() {
        let temp = crate::test_dir::TempDir::new();
        let empty = Some(temp.0.as_os_str());
        assert!(!available_in(Connect::Mosh, empty));
        assert!(!available_in(Connect::Telnet(23), empty));
        assert!(!available_in(Connect::Mosh, None));
        // ssh, tsh and serial consoles are always offered.
        for connect in [Connect::Ssh, Connect::Tsh, Connect::Serial] {
            assert!(available_in(connect, empty), "{connect:?}");
        }
        let text = missing_text("mosh");
        assert!(
            text.contains("mosh") && text.contains("pacman -S mosh"),
            "{text}"
        );
    }
}
