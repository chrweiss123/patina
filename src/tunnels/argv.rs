// SPDX-License-Identifier: GPL-3.0-or-later
//! The ssh command of a tunnel: the only place that builds one.
//!
//! The command is a program and an argument vector, executed directly (never through a
//! shell). Injection is kept out twice: every value from the user passed [`check`] (strict
//! character sets, nothing starts with `-`), and values only ever stand where ssh reads them
//! as values: as the argument of an option that takes one (`-l`, `-p`, `-J`, `-L`/`-D`/`-R`,
//! the forward always starting with the listen IP), or as the single argument after `--`.
//! The `-o` options are constants; the name of the tunnel never reaches the command.

use crate::policy::Policy;

use super::allowed::PolicyRefusal;
use super::{addr, bare_host, check, parse_hop, Kind, Problem, Tunnel};

/// The program: a bare name, looked up in `PATH` like the one of ssh panes.
pub const PROGRAM: &str = "ssh";

/// The fixed options, each after a `-o`:
/// - a forward that cannot be set up ends ssh (the tunnel fails instead of half working);
/// - a dead connection ends ssh within about 45 seconds;
/// - an unreachable host fails after 20 seconds;
/// - no connection sharing (Stop must end the forward, and the listen check must see it);
/// - ssh says when the login is done ("Authenticated to …"), the sign that a remote tunnel is up.
pub const OPTIONS: [&str; 7] = [
    "ExitOnForwardFailure=yes",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "ConnectTimeout=20",
    "ControlMaster=no",
    "ControlPath=none",
    "LogLevel=VERBOSE",
];

/// Why a tunnel's command is not built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Invalid(Problem),
    Policy(PolicyRefusal),
}

impl Refusal {
    /// For the user (translated).
    pub fn message(&self) -> String {
        match self {
            Refusal::Invalid(problem) => problem.message(),
            Refusal::Policy(refusal) => refusal.message(),
        }
    }
}

/// `ssh -N -o … [-l user] [-p port] [-J hops] -L|-D|-R forward -- host`. Checks the tunnel again
/// (its stored `problem` is not trusted) and applies `policy`.
pub fn command(tunnel: &Tunnel, policy: &Policy) -> Result<(String, Vec<String>), Refusal> {
    policy
        .tunnels
        .check(tunnel.kind, &tunnel.bind)
        .map_err(Refusal::Policy)?;
    check(tunnel).map_err(Refusal::Invalid)?;
    let mut args = vec!["-N".to_owned()];
    for option in OPTIONS {
        args.push("-o".to_owned());
        args.push(option.to_owned());
    }
    if let Some(user) = &tunnel.user {
        args.push("-l".to_owned());
        args.push(user.clone());
    }
    if let Some(port) = tunnel.ssh_port {
        args.push("-p".to_owned());
        args.push(port.to_string());
    }
    if !tunnel.jump.is_empty() {
        let hops: Vec<String> = tunnel
            .jump
            .iter()
            .filter_map(|hop| parse_hop(hop))
            .map(|hop| hop.arg())
            .collect();
        args.push("-J".to_owned());
        args.push(hops.join(","));
    }
    args.push(tunnel.kind.flag().to_owned());
    args.push(forward_spec(tunnel));
    args.push("--".to_owned());
    args.push(bare_host(&tunnel.host).to_owned());
    Ok((PROGRAM.to_owned(), args))
}

/// The forward as ssh reads it: `bind:listen:target:port` (local, remote) or `bind:listen`
/// (SOCKS), IPv6 addresses in brackets. Meant for a tunnel that passed [`check`].
pub fn forward_spec(tunnel: &Tunnel) -> String {
    let listen = format!("{}:{}", addr(&tunnel.bind), tunnel.listen);
    match (tunnel.kind, &tunnel.target, tunnel.target_port) {
        (Kind::Local | Kind::Remote, Some(target), Some(port)) => {
            format!("{listen}:{}:{port}", addr(target))
        }
        _ => listen,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tunnels::tests::local;

    /// The fixed part every command starts with.
    fn fixed() -> Vec<String> {
        let mut out = vec!["-N".to_owned()];
        for option in OPTIONS {
            out.extend(["-o".to_owned(), option.to_owned()]);
        }
        out
    }

    fn with(tail: &[&str]) -> Vec<String> {
        let mut out = fixed();
        out.extend(tail.iter().map(|part| (*part).to_owned()));
        out
    }

    /// The options of the command that take a value.
    const TAKES_VALUE: [&str; 7] = ["-o", "-l", "-p", "-J", "-L", "-D", "-R"];

    /// Every element is either a known option, the value right after one, `--` or the single
    /// host after it; nothing has white space or control characters, and the host does not
    /// start with `-`.
    pub(crate) fn assert_positions(args: &[String], host: &str) {
        let end = args.iter().position(|arg| arg == "--").expect("a --");
        assert_eq!(end + 2, args.len(), "only the host after --: {args:?}");
        assert_eq!(args[end + 1], host);
        assert!(!host.starts_with('-'));
        let mut index = 0;
        while index < end {
            let arg = &args[index];
            if arg == "-N" {
                index += 1;
                continue;
            }
            assert!(TAKES_VALUE.contains(&arg.as_str()), "{arg:?} in {args:?}");
            assert!(index + 1 < end, "{arg} without value: {args:?}");
            if arg == "-o" {
                assert!(OPTIONS.contains(&args[index + 1].as_str()), "{args:?}");
            }
            index += 2;
        }
        for arg in args {
            assert!(
                !arg.chars().any(|c| c.is_whitespace() || c.is_control()),
                "{arg:?}"
            );
        }
    }

    #[test]
    fn the_command_of_each_kind() {
        let policy = Policy::unrestricted();
        let (program, args) = command(&local("db"), &policy).unwrap();
        assert_eq!(program, "ssh");
        assert_eq!(
            args,
            with(&["-L", "127.0.0.1:5432:db.internal:5432", "--", "db-bastion"])
        );
        let socks = Tunnel {
            kind: Kind::Socks,
            host: "bastion".into(),
            listen: 1080,
            target: None,
            target_port: None,
            ..local("s")
        };
        assert_eq!(
            command(&socks, &policy).unwrap().1,
            with(&["-D", "127.0.0.1:1080", "--", "bastion"])
        );
        let remote = Tunnel {
            kind: Kind::Remote,
            host: "demo.example.org".into(),
            listen: 8080,
            target: Some("localhost".into()),
            target_port: Some(3000),
            ..local("r")
        };
        assert_eq!(
            command(&remote, &policy).unwrap().1,
            with(&[
                "-R",
                "127.0.0.1:8080:localhost:3000",
                "--",
                "demo.example.org"
            ])
        );
    }

    #[test]
    fn user_port_jumps_and_ipv6() {
        let policy = Policy::unrestricted();
        let full = Tunnel {
            user: Some("deploy".into()),
            ssh_port: Some(2222),
            jump: vec![
                "jump1.example.org".into(),
                "admin@jump2.example.org:2222".into(),
            ],
            ..local("db")
        };
        assert_eq!(
            command(&full, &policy).unwrap().1,
            with(&[
                "-l",
                "deploy",
                "-p",
                "2222",
                "-J",
                "jump1.example.org,admin@jump2.example.org:2222",
                "-L",
                "127.0.0.1:5432:db.internal:5432",
                "--",
                "db-bastion",
            ])
        );
        let six = Tunnel {
            bind: "::1".into(),
            target: Some("2001:db8::5".into()),
            host: "[fe80::2]".into(),
            ..local("six")
        };
        let args = command(&six, &policy).unwrap().1;
        assert_eq!(
            args[args.len() - 4..],
            ["-L", "[::1]:5432:[2001:db8::5]:5432", "--", "fe80::2"]
        );
        assert_positions(&args, "fe80::2");
    }

    #[test]
    fn invalid_tunnels_and_the_policy_refuse() {
        let policy = Policy::unrestricted();
        // The stored problem (none here) is not trusted: the command checks again.
        let bad = Tunnel {
            host: "-oProxyCommand=touch /tmp/pwned".into(),
            ..local("x")
        };
        assert!(matches!(
            command(&bad, &policy),
            Err(Refusal::Invalid(Problem::BadHost(_)))
        ));
        let strict = Policy::strictest();
        assert_eq!(
            command(&local("db"), &strict),
            Err(Refusal::Policy(PolicyRefusal::Disabled))
        );
        assert!(!Refusal::Policy(PolicyRefusal::Disabled)
            .message()
            .is_empty());
    }

    #[test]
    fn every_valid_tunnel_keeps_values_in_value_positions() {
        let policy = Policy::unrestricted();
        let hosts = ["h", "web-01.example.org", "[::1]", "10.0.0.1", "my_alias"];
        let binds = ["127.0.0.1", "0.0.0.0", "::1", "::"];
        for kind in Kind::ALL {
            for host in hosts {
                for bind in binds {
                    let tunnel = Tunnel {
                        kind,
                        host: host.into(),
                        bind: bind.into(),
                        user: Some("u-1".into()),
                        jump: vec!["a@j:22".into(), "[2001:db8::1]".into()],
                        target: kind.has_target().then(|| "t.example".into()),
                        target_port: kind.has_target().then_some(80),
                        ..local("x")
                    };
                    let (_, args) = command(&tunnel, &policy).unwrap();
                    assert_positions(&args, bare_host(host));
                }
            }
        }
    }
}
