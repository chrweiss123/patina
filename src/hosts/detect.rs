// SPDX-License-Identifier: GPL-3.0-or-later
//! Recognising an ssh connection from a command line, for example the
//! foreground process of a pane (`Session::foreground_command`), and any program
//! that shows another computer (or a session Patina cannot look into) at all
//! ([`is_remote_command`]).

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
/// The destination of a command line, with the port of an `ssh` one (`-p`, `-o Port=` or
/// `ssh://host:port`; the first one wins). A port that is not 1 to 65535 gives `None`: such a
/// command never connects. `tsh` has no port here.
pub fn ssh_endpoint(argv: &[String]) -> Option<(String, Option<String>, Option<u16>)> {
    let program = Path::new(argv.first()?).file_name()?.to_str()?;
    let (destination, user, port) = match program {
        "ssh" => parse_ssh(&argv[1..])?,
        "tsh" => {
            let (destination, user) = parse_tsh(&argv[1..])?;
            (destination, user, None)
        }
        _ => return None,
    };
    validate_host(&destination)
        .then(|| (destination, user.filter(|user| validate_user(user)), port))
}

/// Programs that show another computer, a container or a device, or a terminal session Patina
/// cannot look into, whatever their arguments (recognised by file name).
const REMOTE_PROGRAMS: &[&str] = &[
    "abduco",
    "autossh",
    "byobu",
    "cu",
    "dbclient",
    "distrobox-enter",
    "dtach",
    "et",
    "lxc-attach",
    "lxc-console",
    "minicom",
    "mosh",
    "mosh-client",
    "nc",
    "ncat",
    "netcat",
    "nsenter",
    "picocom",
    "rlogin",
    "rsh",
    "screen",
    "slogin",
    "socat",
    "ssh",
    "sshpass",
    "systemd-nspawn",
    "telnet",
    "tio",
    "tmux",
    "toolbox",
    "tsh",
    "zellij",
];

/// Programs that show another computer or a container with one of these subcommands
/// (`docker exec`, `kubectl exec`, `gcloud compute ssh`): any later argument counts.
const REMOTE_SUBCOMMANDS: &[(&str, &[&str])] = &[
    ("aws", &["start-session"]),
    ("az", &["ssh"]),
    ("distrobox", &["enter"]),
    ("docker", &["attach", "exec", "run", "start"]),
    ("flyctl", &["console", "ssh"]),
    ("gcloud", &["ssh"]),
    ("incus", &["console", "exec", "shell"]),
    ("kubectl", &["attach", "debug", "exec", "run"]),
    ("limactl", &["shell"]),
    ("lxc", &["console", "exec", "shell"]),
    ("machinectl", &["login", "shell"]),
    ("multipass", &["exec", "shell"]),
    ("nerdctl", &["attach", "exec", "run", "start"]),
    ("oc", &["attach", "debug", "exec", "rsh", "run"]),
    ("openssl", &["s_client"]),
    ("podman", &["attach", "exec", "run", "start"]),
    ("vagrant", &["ssh"]),
    ("virsh", &["console"]),
];

/// Programs that run another one (an interpreter running a script such as `mosh`, `sudo`,
/// `timeout`): any later argument that names a remote program counts.
const WRAPPERS: &[&str] = &[
    "bash",
    "chrt",
    "dash",
    "doas",
    "env",
    "firejail",
    "flatpak-spawn",
    "ionice",
    "nice",
    "nohup",
    "perl",
    "proxychains",
    "proxychains4",
    "python",
    "python3",
    "ruby",
    "script",
    "sh",
    "stdbuf",
    "sudo",
    "taskset",
    "time",
    "timeout",
    "torsocks",
    "tsocks",
    "unbuffer",
    "waypipe",
    "watch",
    "zsh",
];

/// Most arguments looked at after a wrapper.
const MAX_WRAPPED_ARGS: usize = 64;

/// The file name of a program as it shows in a command line (`/usr/bin/ssh` is `ssh`, a login
/// shell's `-bash` is `bash`).
fn program_name(arg: &str) -> &str {
    let name = arg.rsplit('/').next().unwrap_or(arg);
    name.strip_prefix('-').unwrap_or(name)
}

/// Whether the program `name` with the arguments `rest` shows another computer.
fn names_remote(name: &str, rest: &[String]) -> bool {
    if REMOTE_PROGRAMS.contains(&name) {
        return true;
    }
    REMOTE_SUBCOMMANDS
        .iter()
        .find(|(program, _)| *program == name)
        .is_some_and(|(_, subcommands)| {
            rest.iter()
                .take(MAX_WRAPPED_ARGS)
                .any(|arg| subcommands.contains(&arg.as_str()))
        })
}

/// Whether the command line `argv` (a foreground process of a pane) shows another computer, a
/// container or a device, or a terminal session Patina cannot look into (`ssh`, `mosh`,
/// `mosh-client`, `et`, `telnet`, `nc`, `socat`, `openssl s_client`, `docker exec`, `kubectl
/// exec`, `lxc exec`, `tmux`, also when started by `sudo`, `sshpass`, `timeout`, or an
/// interpreter running a script). What it shows is
/// then not this computer's files: file links and reported folders are not taken as local. The
/// list errs on the side of "remote": a wrapper with a remote program anywhere in its arguments
/// counts.
pub fn is_remote_command(argv: &[String]) -> bool {
    let Some(first) = argv.first() else {
        return false;
    };
    let name = program_name(first);
    if names_remote(name, &argv[1..]) {
        return true;
    }
    if !WRAPPERS.contains(&name) {
        return false;
    }
    let wrapped = &argv[1..argv.len().min(MAX_WRAPPED_ARGS + 1)];
    wrapped
        .iter()
        .enumerate()
        .any(|(i, arg)| names_remote(program_name(arg), &wrapped[i + 1..]))
}

/// Splits `user@host` at the last `@` (as ssh does) and `ssh://[user@]host[:port]` URIs (the
/// port is part of neither user nor host). `None` for a URI with a bad port.
fn split_destination(text: &str) -> Option<(Option<String>, String, Option<u16>)> {
    if let Some(uri) = text.strip_prefix("ssh://") {
        let authority = uri.split(['/', '?', '#']).next().unwrap_or("");
        let (without_port, port) = super::split_port(authority)?;
        let (user, host) = match without_port.rsplit_once('@') {
            Some((user, host)) => (Some(user.to_owned()), host),
            None => (None, without_port),
        };
        let host = match host.strip_prefix('[') {
            Some(inner) => inner.split(']').next().unwrap_or(""),
            None => host,
        };
        return Some((user, host.to_owned(), port));
    }
    Some(match text.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_owned()), host.to_owned(), None),
        None => (None, text.to_owned(), None),
    })
}

/// The value of `key` in an `-o` value: `Key=x`, `Key x` or `key = x`.
fn option_value(option: &str, key: &str) -> Option<String> {
    let option = option.trim_start();
    let key_end = option.find(|c: char| c == '=' || c.is_whitespace())?;
    let (name, rest) = option.split_at(key_end);
    if !name.eq_ignore_ascii_case(key) {
        return None;
    }
    let rest = rest.trim_start();
    let value = rest.strip_prefix('=').unwrap_or(rest).trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn parse_ssh(args: &[String]) -> Option<(String, Option<String>, Option<u16>)> {
    let mut user: Option<String> = None;
    let mut port: Option<u16> = None;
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
                            if let Some(value) = option_value(&value, "user") {
                                user.get_or_insert(value);
                            }
                            if let Some(value) = option_value(&value, "port") {
                                port.get_or_insert(super::parse_port(&value)?);
                            }
                        }
                        'p' => {
                            port.get_or_insert(super::parse_port(&value)?);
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
        let (from_destination, name, from_uri) = split_destination(arg)?;
        if let Some(from_destination) = from_destination {
            user.get_or_insert(from_destination);
        }
        if let Some(from_uri) = from_uri {
            port.get_or_insert(from_uri);
        }
        host = Some(name);
        if terminated {
            break;
        }
    }
    Some((host?, user, port))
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
        let (from_destination, name, _) = split_destination(arg)?;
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

    fn ssh_destination(argv: &[String]) -> Option<(String, Option<String>)> {
        ssh_endpoint(argv).map(|(host, user, _)| (host, user))
    }

    fn endpoint(line: &str) -> Option<(String, Option<String>, Option<u16>)> {
        let argv: Vec<String> = line.split(' ').map(str::to_owned).collect();
        ssh_endpoint(&argv)
    }

    fn hup(
        host: &str,
        user: Option<&str>,
        port: Option<u16>,
    ) -> Option<(String, Option<String>, Option<u16>)> {
        Some((host.to_owned(), user.map(str::to_owned), port))
    }

    #[test]
    fn the_port_of_an_ssh_command_line() {
        for (line, want) in [
            ("ssh web01", hup("web01", None, None)),
            ("ssh -p 2222 web01", hup("web01", None, Some(2222))),
            (
                "ssh -p2222 root@web01",
                hup("web01", Some("root"), Some(2222)),
            ),
            ("ssh web01 -p 2222", hup("web01", None, Some(2222))),
            ("ssh -o Port=2200 web01", hup("web01", None, Some(2200))),
            (
                "ssh ssh://admin@web01:2222",
                hup("web01", Some("admin"), Some(2222)),
            ),
            ("ssh ssh://web01:2222/x@y", hup("web01", None, Some(2222))),
            ("ssh ssh://[::1]:2222", hup("::1", None, Some(2222))),
            ("ssh ssh://[::1]", hup("::1", None, None)),
            ("ssh ssh://web01", hup("web01", None, None)),
            // The first one wins, as in ssh.
            ("ssh -p 2 ssh://web01:3", hup("web01", None, Some(2))),
            // A command after the host is not read.
            ("ssh web01 ls -p 99999", hup("web01", None, None)),
        ] {
            assert_eq!(endpoint(line), want, "{line}");
        }
        for line in [
            "ssh -p 0 web01",
            "ssh -p 65536 web01",
            "ssh -p x web01",
            "ssh -o Port=99999 web01",
            "ssh ssh://web01:0",
            "ssh ssh://web01:65536",
            "ssh ssh://web01:",
            "ssh ssh://[::1]:x",
            "ssh ssh://[::1]2222",
        ] {
            assert_eq!(endpoint(line), None, "{line}");
        }
        // tsh has no port here.
        assert_eq!(
            endpoint("tsh ssh root@web01"),
            hup("web01", Some("root"), None)
        );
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

    fn remote(line: &str) -> bool {
        let argv: Vec<String> = line.split(' ').map(str::to_owned).collect();
        is_remote_command(&argv)
    }

    #[test]
    fn remote_programs_are_recognised() {
        for line in [
            "ssh web01",
            "/usr/bin/ssh -G web01",
            "tsh ssh node1",
            "mosh web01",
            "mosh-client -# web01 | 10.0.0.1 60001",
            "/usr/bin/perl /usr/bin/mosh web01",
            "et web01:8080",
            "autossh -M 0 web01",
            "sshpass -p x ssh web01",
            "sshpass -e ssh web01",
            "telnet 10.0.0.1",
            "nc 10.0.0.1 4444",
            "ncat --ssl web01 443",
            "netcat -l -p 4444",
            "socat - TCP:web01:22",
            "openssl s_client -connect web01:443",
            "tio /dev/ttyUSB0",
            "docker exec -it c sh",
            "docker compose exec web bash",
            "docker run --rm -it alpine",
            "podman exec -it c sh",
            "podman run -it fedora",
            "nerdctl exec c sh",
            "kubectl exec -it pod -- sh",
            "kubectl -n prod exec -it pod -- bash",
            "oc rsh pod",
            "lxc exec c -- bash",
            "incus shell c",
            "gcloud compute ssh vm1",
            "aws ssm start-session --target i-1",
            "vagrant ssh",
            "virsh console vm",
            "machinectl shell box",
            "toolbox enter",
            "distrobox enter box",
            "tmux attach",
            "screen -r",
            "zellij",
            "picocom /dev/ttyUSB0",
            "sudo ssh web01",
            "sudo -u deploy kubectl exec pod -- sh",
            "timeout 60 ssh web01",
            "env TERM=xterm ssh web01",
            "nice -n 5 mosh web01",
            "waypipe ssh web01 app",
            "-ssh web01",
        ] {
            assert!(remote(line), "{line}");
        }
    }

    #[test]
    fn local_programs_are_not_remote() {
        for line in [
            "bash",
            "-bash",
            "/bin/zsh -l",
            "vim notes.txt",
            "less ssh.log",
            "ls ssh",
            "docker ps",
            "docker images",
            "kubectl get pods",
            "kubectl logs pod",
            "podman build .",
            "lxc list",
            "gcloud config list",
            "sshd -D",
            "ssh-keygen -t ed25519",
            "sudo apt update",
            "timeout 5 sleep 10",
            "openssl x509 -in cert.pem -noout -text",
            "python3 manage.py runserver",
            "",
        ] {
            assert!(!remote(line), "{line}");
        }
        assert!(!is_remote_command(&[]));
    }

    #[test]
    fn long_wrapped_command_lines_are_bounded() {
        let mut argv = vec!["sudo".to_owned()];
        argv.extend(std::iter::repeat_n("docker".to_owned(), 10_000));
        assert!(!is_remote_command(&argv));
        argv.push("ssh".to_owned());
        // Past the bound: not looked at.
        assert!(!is_remote_command(&argv));
        let near = ["sudo", "x", "ssh", "web01"].map(str::to_owned);
        assert!(is_remote_command(&near));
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
