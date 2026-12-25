// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of a started tunnel and why one failed, read from what ssh printed last (ssh's
//! messages are English on every system, so plain text matching works).

use crate::i18n::{fill, tr};

/// Characters kept of an error text shown in a reason.
const MAX_ERROR_CHARS: usize = 200;

/// Why a tunnel is not running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The listen address (as shown, `bind:port`) is taken by another program.
    PortBusy(String),
    /// The listen port needs administrator rights.
    PortPrivileged(u16),
    /// The listen address is not one of this computer.
    AddressNotLocal(String),
    /// Another running tunnel (its name) listens there.
    InUseByTunnel(String),
    AuthFailed,
    HostKey,
    HostUnknown,
    Unreachable,
    /// The ssh host refused to listen for a remote tunnel.
    RemoteRefused,
    /// It was active and ended by itself.
    ConnectionLost,
    /// ssh could not be started (the error, printable).
    NotStarted(String),
    /// The tunnel cannot start: the policy or a problem of its settings (translated text).
    Refused(String),
    /// ssh ended with this code (`None`: by a signal).
    Exit(Option<i32>),
}

impl Reason {
    /// The reason for the user (translated).
    pub fn text(&self) -> String {
        match self {
            Reason::PortBusy(address) => fill(
                tr("{address} is already in use by another program."),
                &[("address", address)],
            ),
            Reason::PortPrivileged(port) => fill(
                tr("Port {port} can only be used with administrator rights; choose a port from 1024 up."),
                &[("port", &port.to_string())],
            ),
            Reason::AddressNotLocal(address) => fill(
                tr("{address} is not an address of this computer."),
                &[("address", address)],
            ),
            Reason::InUseByTunnel(name) => fill(
                tr("The tunnel “{name}” already listens on this address."),
                &[("name", &crate::hosts::printable_max(name, 64))],
            ),
            Reason::AuthFailed => {
                tr("The login was refused: check the user, the key or the password.").to_owned()
            }
            Reason::HostKey => {
                tr("The host key could not be verified; see the console and ~/.ssh/known_hosts.")
                    .to_owned()
            }
            Reason::HostUnknown => tr("The host name could not be resolved.").to_owned(),
            Reason::Unreachable => tr("The host cannot be reached.").to_owned(),
            Reason::RemoteRefused => {
                tr("The SSH host refused to listen on the remote port.").to_owned()
            }
            Reason::ConnectionLost => tr("The connection was lost.").to_owned(),
            Reason::NotStarted(error) => fill(
                tr("ssh could not be started: {error}"),
                &[("error", &crate::hosts::printable_max(error, MAX_ERROR_CHARS))],
            ),
            Reason::Refused(text) => text.clone(),
            Reason::Exit(Some(code)) => fill(
                tr("ssh ended with exit code {code}."),
                &[("code", &code.to_string())],
            ),
            Reason::Exit(None) => tr("ssh was ended by a signal.").to_owned(),
        }
    }
}

/// Where a started tunnel is. A stopped one is not tracked at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// ssh runs; the forward is not up yet (a login may be asked for in the console).
    Starting,
    Active,
    /// Asked to end.
    Stopping,
    Failed(Reason),
}

impl Phase {
    /// Whether its ssh still runs (or is expected to).
    pub fn is_running(&self) -> bool {
        !matches!(self, Phase::Failed(_))
    }
}

/// Texts that name a reason, in the order they are looked for.
const PATTERNS: [(&str, Kind); 17] = [
    ("remote port forwarding failed", Kind::RemoteRefused),
    ("Address already in use", Kind::PortBusy),
    ("cannot listen to port", Kind::PortBusy),
    ("Could not request local forwarding", Kind::PortBusy),
    ("Permission denied", Kind::AuthFailed),
    ("Too many authentication failures", Kind::AuthFailed),
    ("Authentication failed", Kind::AuthFailed),
    ("Host key verification failed", Kind::HostKey),
    ("REMOTE HOST IDENTIFICATION HAS CHANGED", Kind::HostKey),
    ("Could not resolve hostname", Kind::HostUnknown),
    ("Name or service not known", Kind::HostUnknown),
    ("Temporary failure in name resolution", Kind::HostUnknown),
    ("Connection refused", Kind::Unreachable),
    ("Connection timed out", Kind::Unreachable),
    ("No route to host", Kind::Unreachable),
    ("Network is unreachable", Kind::Unreachable),
    ("Operation timed out", Kind::Unreachable),
];

#[derive(Clone, Copy)]
enum Kind {
    RemoteRefused,
    PortBusy,
    AuthFailed,
    HostKey,
    HostUnknown,
    Unreachable,
}

/// Why a tunnel's ssh ended: from its last lines (`tail`), its exit code and whether the tunnel
/// was active. `listen` is the listen address as shown (for a busy port).
pub fn classify(tail: &[String], code: Option<i32>, was_active: bool, listen: &str) -> Reason {
    let found = PATTERNS
        .iter()
        .find(|(text, _)| tail.iter().any(|line| line.contains(text)));
    match found.map(|(_, kind)| *kind) {
        Some(Kind::RemoteRefused) => Reason::RemoteRefused,
        Some(Kind::PortBusy) => Reason::PortBusy(listen.to_owned()),
        Some(Kind::AuthFailed) => Reason::AuthFailed,
        Some(Kind::HostKey) => Reason::HostKey,
        Some(Kind::HostUnknown) => Reason::HostUnknown,
        Some(Kind::Unreachable) if !was_active => Reason::Unreachable,
        _ if was_active => Reason::ConnectionLost,
        _ => Reason::Exit(code),
    }
}

/// Whether ssh says it logged in to the tunnel's host: a line `Authenticated to <host> …`
/// (printed at `LogLevel=VERBOSE`). A line that names one of `jump_hosts` is the login of a jump
/// host (its helper ssh may log verbosely through the user's own ssh_config) and does not
/// count. Limit: a jump host given as an ssh_config alias with another `HostName` still counts.
pub fn authenticated(tail: &[String], jump_hosts: &[String]) -> bool {
    let plain = |host: &str| {
        host.trim_start_matches('[')
            .trim_end_matches(']')
            .trim_end_matches('.')
            .to_ascii_lowercase()
    };
    let jumps: Vec<String> = jump_hosts.iter().map(|host| plain(host)).collect();
    tail.iter().any(|line| {
        line.trim_start()
            .strip_prefix("Authenticated to ")
            .is_some_and(|rest| {
                let host = rest.split_whitespace().next().unwrap_or_default();
                !jumps.contains(&plain(host))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn ssh_messages_name_the_reason() {
        let listen = "127.0.0.1:5432";
        let cases = [
            ("bind [127.0.0.1]:5432: Address already in use\nchannel_setup_fwd_listener_tcpip: cannot listen to port: 5432", Reason::PortBusy(listen.into())),
            ("Error: remote port forwarding failed for listen port 8080", Reason::RemoteRefused),
            ("deploy@db: Permission denied (publickey).", Reason::AuthFailed),
            ("Received disconnect from 10.0.0.1 port 22:2: Too many authentication failures", Reason::AuthFailed),
            ("@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed.", Reason::HostKey),
            ("ssh: Could not resolve hostname no-such: Name or service not known", Reason::HostUnknown),
            ("ssh: connect to host db port 22: Connection refused", Reason::Unreachable),
            ("ssh: connect to host db port 22: Connection timed out", Reason::Unreachable),
            ("ssh: connect to host db port 22: No route to host", Reason::Unreachable),
            ("something else", Reason::Exit(Some(255))),
            ("", Reason::Exit(Some(255))),
        ];
        for (text, reason) in cases {
            assert_eq!(
                classify(&lines(text), Some(255), false, listen),
                reason,
                "{text}"
            );
        }
        assert_eq!(classify(&[], None, false, listen), Reason::Exit(None));
    }

    #[test]
    fn an_active_tunnel_that_ends_lost_its_connection() {
        for text in [
            "Timeout, server db not responding.",
            "Connection to db closed by remote host.",
            "client_loop: send disconnect: Broken pipe",
            "ssh: connect to host db port 22: Network is unreachable",
        ] {
            assert_eq!(
                classify(&lines(text), Some(255), true, "x"),
                Reason::ConnectionLost,
                "{text}"
            );
        }
        // A login refused later (a re-key) is still named.
        assert_eq!(
            classify(&lines("Permission denied"), Some(255), true, "x"),
            Reason::AuthFailed
        );
    }

    #[test]
    fn the_login_line_is_found() {
        assert!(authenticated(
            &lines(
                "Warning: Permanently added 'db'\nAuthenticated to db ([10.0.0.1]:22) using \"publickey\"."
            ),
            &[]
        ));
        assert!(!authenticated(&lines("deploy@db's password:"), &[]));
        assert!(!authenticated(&lines("Not Authenticated to db"), &[]));
        // The login of a jump host (its helper ssh logs verbosely) does not count.
        let jumps = ["Bastion.corp.".to_owned(), "2001:db8::1".to_owned()];
        let bastion = lines("Authenticated to bastion.corp ([10.0.0.1]:22) using \"publickey\".");
        assert!(!authenticated(&bastion, &jumps));
        assert!(authenticated(&bastion, &[]));
        let v6 = lines("Authenticated to 2001:db8::1 ([2001:db8::1]:22) using \"publickey\".");
        assert!(!authenticated(&v6, &jumps));
        let both = lines(
            "Authenticated to bastion.corp ([10.0.0.1]:22).\nAuthenticated to db ([10.0.0.2]:22).",
        );
        assert!(authenticated(&both, &jumps));
    }

    #[test]
    fn every_reason_has_a_text() {
        let reasons = [
            Reason::PortBusy("127.0.0.1:5432".into()),
            Reason::PortPrivileged(80),
            Reason::AddressNotLocal("10.9.9.9".into()),
            Reason::InUseByTunnel("db".into()),
            Reason::AuthFailed,
            Reason::HostKey,
            Reason::HostUnknown,
            Reason::Unreachable,
            Reason::RemoteRefused,
            Reason::ConnectionLost,
            Reason::NotStarted("No such file or directory".into()),
            Reason::Refused("Not allowed".into()),
            Reason::Exit(Some(255)),
            Reason::Exit(None),
        ];
        for reason in reasons {
            let text = reason.text();
            assert!(!text.is_empty() && !text.contains('{'), "{text}");
        }
        assert!(Reason::PortBusy("127.0.0.1:5432".into())
            .text()
            .contains("127.0.0.1:5432"));
        assert!(Phase::Active.is_running() && !Phase::Failed(Reason::AuthFailed).is_running());
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("status.rs"));
    }
}
