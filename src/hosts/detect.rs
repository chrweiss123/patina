// SPDX-License-Identifier: GPL-3.0-or-later
//! Recognising an ssh connection from a command line, for example the
//! foreground process of a pane (`Session::foreground_command`).

use std::path::Path;

use super::launch::{validate_host, validate_user};

/// Short options of OpenSSH's `ssh` that take a value (from its getopt string).
const SSH_VALUE_OPTIONS: &str = "BDEFIJLOPQRSWbceilmopw";

/// Short options of `tsh` (global and `tsh ssh`) that take a value.
const TSH_VALUE_OPTIONS: &str = "DJLRciklop";

/// Long options of `tsh` (global and `tsh ssh`) that take a value. Options of
/// the form `--name=value` need no entry; the others here consume the next
/// argument. Unknown long options are taken for switches.
const TSH_VALUE_LONG: &[&str] = &[
    "add-keys-to-agent",
    "auth",
    "bind-addr",
    "callback",
    "cert-format",
    "cluster",
    "dynamic-forward",
    "forward",
    "identity",
    "invite",
    "jumphost",
    "log-dir",
    "login",
    "mfa-mode",
    "mlock",
    "option",
    "piv-slot",
    "port",
    "proxy",
    "reason",
    "relay",
    "remote-forward",
    "request-mode",
    "request-reason",
    "ttl",
    "user",
    "x11-untrusted-timeout",
];

/// Host and user of an ssh connection, from its command line:
/// - `ssh [options] [user@]host [command]`, also `ssh://[user@]host[:port]`.
///   Options may follow the host (OpenSSH reads them there too); `--` ends them.
///   The user comes from `-l`, `-o User=…` or `user@`, the first one wins (as in
///   ssh). Calls that do not open a session (`-G`, `-V`, `-O`, `-Q`) are `None`.
/// - `tsh [options] ssh [options] [user@]host [command]`; the user comes from
///   `-l`/`--login` or `user@`.
///
/// The program is recognised by its file name (`ssh`, `/usr/bin/ssh`). The host
/// must pass [`validate_host`], otherwise the result is `None`; a user that does
/// not pass [`validate_user`] is dropped. The remote command is ignored.
pub fn ssh_destination(argv: &[String]) -> Option<(String, Option<String>)> {
    let program = Path::new(argv.first()?).file_name()?.to_str()?;
    let (destination, user) = match program {
        "ssh" => parse_ssh(&argv[1..])?,
        "tsh" => parse_tsh(&argv[1..])?,
        _ => return None,
    };
    validate_host(&destination).then(|| (destination, user.filter(|user| validate_user(user))))
}

/// Splits `user@host` at the last `@` (as ssh does) and `ssh://` URIs.
fn split_destination(text: &str) -> (Option<String>, String) {
    if let Some(uri) = text.strip_prefix("ssh://") {
        let (user, rest) = match uri.rsplit_once('@') {
            Some((user, rest)) => (Some(user.to_owned()), rest),
            None => (None, uri),
        };
        let host = match rest.strip_prefix('[') {
            Some(inner) => inner.split(']').next().unwrap_or(""),
            None => rest.split([':', '/']).next().unwrap_or(""),
        };
        return (user, host.to_owned());
    }
    match text.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_owned()), host.to_owned()),
        None => (None, text.to_owned()),
    }
}

/// `User=x`, `User x` or `user = x` from an `-o` value.
fn user_from_option(option: &str) -> Option<String> {
    let option = option.trim_start();
    let key_end = option.find(|c: char| c == '=' || c.is_whitespace())?;
    let (key, rest) = option.split_at(key_end);
    if !key.eq_ignore_ascii_case("user") {
        return None;
    }
    let rest = rest.trim_start();
    let value = rest.strip_prefix('=').unwrap_or(rest).trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn parse_ssh(args: &[String]) -> Option<(String, Option<String>)> {
    let mut user: Option<String> = None;
    let mut host = None;
    let mut terminated = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if !terminated && arg == "--" {
            terminated = true;
            continue;
        }
        if !terminated && arg.len() > 1 && arg.starts_with('-') {
            let chars: Vec<char> = arg[1..].chars().collect();
            for (k, &option) in chars.iter().enumerate() {
                if matches!(option, 'G' | 'V') {
                    return None;
                }
                if SSH_VALUE_OPTIONS.contains(option) {
                    let value: String = if k + 1 < chars.len() {
                        chars[k + 1..].iter().collect()
                    } else {
                        let value = args.get(i)?.clone();
                        i += 1;
                        value
                    };
                    match option {
                        'l' => {
                            user.get_or_insert(value);
                        }
                        'o' => {
                            if let Some(value) = user_from_option(&value) {
                                user.get_or_insert(value);
                            }
                        }
                        'O' | 'Q' => return None,
                        _ => {}
                    }
                    break;
                }
            }
            continue;
        }
        if host.is_some() {
            // The remote command starts here.
            break;
        }
        let (from_destination, name) = split_destination(arg);
        if let Some(from_destination) = from_destination {
            user.get_or_insert(from_destination);
        }
        host = Some(name);
        if terminated {
            break;
        }
    }
    Some((host?, user))
}

fn parse_tsh(args: &[String]) -> Option<(String, Option<String>)> {
    let mut user: Option<String> = None;
    let mut in_ssh = false;
    let mut terminated = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if !terminated && arg == "--" {
            terminated = true;
            continue;
        }
        if !terminated {
            if let Some(long) = arg.strip_prefix("--") {
                let (name, value) = match long.split_once('=') {
                    Some((name, value)) => (name, Some(value.to_owned())),
                    None => (long, None),
                };
                let value = match value {
                    Some(value) => Some(value),
                    None if TSH_VALUE_LONG.contains(&name) => {
                        let value = args.get(i)?.clone();
                        i += 1;
                        Some(value)
                    }
                    None => None,
                };
                if name == "login" {
                    if let Some(value) = value {
                        user.get_or_insert(value);
                    }
                }
                continue;
            }
            if arg.len() > 1 && arg.starts_with('-') {
                let chars: Vec<char> = arg[1..].chars().collect();
                for (k, &option) in chars.iter().enumerate() {
                    if TSH_VALUE_OPTIONS.contains(option) {
                        let value: String = if k + 1 < chars.len() {
                            // Kingpin accepts `-lroot` and `-l=root`.
                            let rest: String = chars[k + 1..].iter().collect();
                            rest.strip_prefix('=').map(str::to_owned).unwrap_or(rest)
                        } else {
                            let value = args.get(i)?.clone();
                            i += 1;
                            value
                        };
                        if option == 'l' {
                            user.get_or_insert(value);
                        }
                        break;
                    }
                }
                continue;
            }
        }
        if !in_ssh {
            // The first word is the subcommand; only `tsh ssh` connects.
            if arg != "ssh" {
                return None;
            }
            in_ssh = true;
            continue;
        }
        let (from_destination, name) = split_destination(arg);
        if let Some(from_destination) = from_destination {
            user.get_or_insert(from_destination);
        }
        // Everything after the host is the remote command.
        return Some((name, user));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(line: &str) -> Option<(String, Option<String>)> {
        let argv: Vec<String> = line.split(' ').map(str::to_owned).collect();
        ssh_destination(&argv)
    }

    fn hu(host: &str, user: Option<&str>) -> Option<(String, Option<String>)> {
        Some((host.to_owned(), user.map(str::to_owned)))
    }

    #[test]
    fn plain_ssh() {
        assert_eq!(dest("ssh web01"), hu("web01", None));
        assert_eq!(dest("/usr/bin/ssh web01"), hu("web01", None));
        assert_eq!(dest("ssh root@web01"), hu("web01", Some("root")));
        assert_eq!(dest("ssh -l root web01"), hu("web01", Some("root")));
        assert_eq!(dest("ssh -lroot web01"), hu("web01", Some("root")));
        assert_eq!(
            dest("ssh ssh://admin@web01:2222"),
            hu("web01", Some("admin"))
        );
        assert_eq!(dest("ssh ssh://[::1]:22"), hu("::1", None));
        assert_eq!(dest("ssh"), None);
        assert_eq!(dest("sshd -D"), None);
        assert_eq!(dest("bash"), None);
    }

    #[test]
    fn ssh_options_with_values_are_skipped() {
        assert_eq!(
            dest("ssh -p 2222 -i /home/u/.ssh/id -J jump web01"),
            hu("web01", None)
        );
        assert_eq!(
            dest("ssh -vA -p2222 -L 8080:localhost:80 web01"),
            hu("web01", None)
        );
        assert_eq!(dest("ssh -F cfg -E log -c aes -m hmac -b 10.0.0.1 -e none -S sock -w 1 -W x:1 -B eth0 -R 9:x:9 -D 1080 -I pkcs -P tag web01"), hu("web01", None));
        assert_eq!(
            dest("ssh -46CTtx -o ServerAliveInterval=5 web01"),
            hu("web01", None)
        );
        assert_eq!(dest("ssh -tp 22 web01"), hu("web01", None));
        // Value missing: no host.
        assert_eq!(dest("ssh -p"), None);
    }

    #[test]
    fn ssh_user_first_one_wins() {
        assert_eq!(dest("ssh -l a b@web01"), hu("web01", Some("a")));
        assert_eq!(dest("ssh b@web01 -l a"), hu("web01", Some("b")));
        assert_eq!(
            dest("ssh -o User=deploy web01"),
            hu("web01", Some("deploy"))
        );
        assert_eq!(dest("ssh -oUser=deploy web01"), hu("web01", Some("deploy")));
        assert_eq!(
            ssh_destination(&[
                "ssh".into(),
                "-o".into(),
                "user deploy".into(),
                "web01".into()
            ]),
            hu("web01", Some("deploy"))
        );
        // `user@` splits at the last `@`.
        assert_eq!(dest("ssh a@b@web01"), hu("web01", None));
    }

    #[test]
    fn options_after_the_host_and_remote_commands() {
        assert_eq!(dest("ssh web01 -l root"), hu("web01", Some("root")));
        assert_eq!(dest("ssh web01 uptime -l x"), hu("web01", None));
        assert_eq!(dest("ssh -t web01 sudo -i"), hu("web01", None));
        assert_eq!(dest("ssh -- web01 -l root"), hu("web01", None));
        assert_eq!(dest("ssh -l root -- web01 ls"), hu("web01", Some("root")));
    }

    #[test]
    fn non_session_calls_are_ignored() {
        assert_eq!(dest("ssh -G web01"), None);
        assert_eq!(dest("ssh -V"), None);
        assert_eq!(dest("ssh -O exit web01"), None);
        assert_eq!(dest("ssh -Q cipher"), None);
    }

    #[test]
    fn hostile_values_are_rejected() {
        assert_eq!(dest("ssh -- -oProxyCommand=x"), None);
        assert_eq!(dest("ssh a;b"), None);
        assert_eq!(dest("ssh host:22"), None);
        // An invalid user is dropped, the host stays.
        assert_eq!(dest("ssh -l -x web01"), hu("web01", None));
        assert_eq!(
            ssh_destination(&["ssh".into(), "a b@web01".into()]),
            hu("web01", None)
        );
    }

    #[test]
    fn teleport() {
        assert_eq!(dest("tsh ssh node1"), hu("node1", None));
        assert_eq!(dest("tsh ssh root@node1"), hu("node1", Some("root")));
        assert_eq!(dest("tsh ssh -l root node1"), hu("node1", Some("root")));
        assert_eq!(
            dest("tsh ssh --login=root node1"),
            hu("node1", Some("root"))
        );
        assert_eq!(
            dest("tsh ssh --login root node1"),
            hu("node1", Some("root"))
        );
        assert_eq!(
            dest("tsh --proxy proxy.example.org:443 ssh -A -p 22 --cluster main node1 ls -la"),
            hu("node1", None)
        );
        assert_eq!(
            dest("tsh -d ssh --no-relogin -t --request-reason why node1"),
            hu("node1", None)
        );
        assert_eq!(dest("tsh ssh -lroot node1"), hu("node1", Some("root")));
        assert_eq!(dest("tsh ssh -l=root node1"), hu("node1", Some("root")));
        assert_eq!(dest("tsh ssh -- node1"), hu("node1", None));
        assert_eq!(dest("/usr/local/bin/tsh ssh node1"), hu("node1", None));
        assert_eq!(dest("tsh ls"), None);
        assert_eq!(dest("tsh login --proxy x"), None);
        assert_eq!(dest("tsh ssh"), None);
        assert_eq!(dest("tsh"), None);
        assert_eq!(dest("tsh ssh -- -node1"), None);
    }

    #[test]
    fn never_panics_on_odd_input() {
        for line in [
            "ssh -",
            "ssh --",
            "ssh - x",
            "ssh -ä x",
            "ssh @",
            "ssh ssh://",
            "ssh ssh://[",
            "tsh -",
            "tsh --",
            "tsh ssh -l",
            "tsh --login",
        ] {
            let _ = dest(line);
        }
        assert_eq!(ssh_destination(&[]), None);
        assert_eq!(ssh_destination(&[String::new()]), None);
    }
}
