// SPDX-License-Identifier: GPL-3.0-or-later
//! Strict validation of host and user names, and the command line that opens a
//! connection.
//!
//! The command is a program plus an argument vector, meant to be executed
//! directly (as the shell of a new pane), never through `sh -c`. Validation is
//! the second line of defence: it keeps option injection (`-oProxyCommand=…`)
//! and odd characters out even where an argument vector would be safe anyway.

use std::net::Ipv6Addr;

use super::{Connect, Host, SourceId};
use crate::i18n::{fill, tr};

/// Longest host name (DNS limit for a full name).
const MAX_HOST: usize = 253;
/// Longest label between dots (DNS limit).
const MAX_LABEL: usize = 63;
/// Longest user name.
const MAX_USER: usize = 64;

/// The ssh ports of the hosts the user typed in (and the modules'), by `host_key` of the name;
/// set by the application's inventory.
static PORTS: std::sync::Mutex<Option<std::collections::HashMap<String, u16>>> =
    std::sync::Mutex::new(None);

/// Replaces the known ports.
pub fn set_ports(ports: std::collections::HashMap<String, u16>) {
    if let Ok(mut known) = PORTS.lock() {
        *known = Some(ports);
    }
}

/// The port ssh is given for `host`: one of a host from `~/.ssh/config` is left to ssh.
fn port_of(host: &Host) -> Option<u16> {
    if host.connect != Connect::Ssh || host.source == SourceId::SshConfig {
        return None;
    }
    let known = PORTS.lock().ok()?;
    known.as_ref()?.get(&super::host_key(&host.name)).copied()
}

/// Whether `host` may be passed to ssh/tsh.
///
/// Accepted:
/// - Names of 1 to 253 characters from `A-Z a-z 0-9 . - _` (`_` is common in
///   ssh aliases), made of labels of 1 to 63 characters separated by single dots.
///   No label (and so the name) starts with `-`; no leading, trailing or double
///   dots.
/// - IPv6 addresses, bare (`fe80::1`) or in brackets (`[fe80::1]`), optionally
///   with a zone (`fe80::1%eth0`, zone from `A-Z a-z 0-9 . - _`).
///
/// IPv4 addresses are plain names under these rules. Everything else is
/// rejected: spaces, `@`, `:` outside IPv6, `%`, quotes, control characters,
/// non-ASCII.
pub fn validate_host(host: &str) -> bool {
    if host.contains(':') || host.starts_with('[') {
        return validate_ipv6(
            host.strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host),
        );
    }
    if host.is_empty() || host.len() > MAX_HOST {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL
            && !label.starts_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

/// Splits `:port` off the end of `[user@]host[:port]` or `[user@][v6][:port]`. A port needs its
/// colon after the only colon of a name or after the closing bracket; a bare IPv6 address has
/// none (`::1:2222` is an address). `None` for a bad port (not 1 to 65535 in plain digits) or
/// text after the bracket. The returned text is the input without the port.
pub fn split_port(text: &str) -> Option<(&str, Option<u16>)> {
    let start = text.rfind('@').map_or(0, |at| at + 1);
    let host = &text[start..];
    let colon = match host.rfind(']') {
        Some(close) if host[close + 1..].is_empty() => None,
        Some(close) => Some(close + 1),
        None if host.matches(':').count() == 1 => host.find(':'),
        None => None,
    };
    let Some(colon) = colon else {
        return Some((text, None));
    };
    let port = host[colon..]
        .strip_prefix(':')
        .and_then(super::parse_port)?;
    Some((&text[..start + colon], Some(port)))
}

fn validate_ipv6(text: &str) -> bool {
    let (address, zone) = match text.split_once('%') {
        Some((address, zone)) => (address, Some(zone)),
        None => (text, None),
    };
    let zone_ok = zone.is_none_or(|zone| {
        !zone.is_empty()
            && zone.len() <= MAX_LABEL
            && !zone.starts_with('-')
            && zone
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    });
    zone_ok && address.parse::<Ipv6Addr>().is_ok()
}

/// Whether `name` may name a serial profile: a host name without IPv6 (1 to 253 characters
/// from `A-Z a-z 0-9 . - _`, no label starting with `-`), so a serial console can stand where
/// a host does (a pane's connection, a session, a layout) and passes the same checks.
pub fn validate_profile_name(name: &str) -> bool {
    !name.contains(':') && !name.starts_with('[') && validate_host(name)
}

/// Whether `user` may be passed as a login name: 1 to 64 characters from
/// `A-Z a-z 0-9 . _ -`, not starting with `-`.
pub fn validate_user(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= MAX_USER
        && !user.starts_with('-')
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// The login name of this process' user (what ssh uses without `-l`), if it is known and a
/// valid user name (`validate_user`). Looked up once. In tests always `tester`, so they do
/// not depend on the machine.
pub fn own_user() -> Option<&'static str> {
    #[cfg(test)]
    {
        Some("tester")
    }
    #[cfg(not(test))]
    {
        static OWN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        OWN.get_or_init(lookup_own_user).as_deref()
    }
}

/// The name of the effective user from the user database, else `$USER`, else `$LOGNAME`;
/// only a valid user name counts.
fn lookup_own_user() -> Option<String> {
    passwd_name()
        .filter(|name| validate_user(name))
        .or_else(|| {
            ["USER", "LOGNAME"]
                .into_iter()
                .filter_map(|key| std::env::var(key).ok())
                .find(|name| validate_user(name))
        })
}

/// `pw_name` of the effective user (`getpwuid_r`), as UTF-8.
fn passwd_name() -> Option<String> {
    passwd_field(|entry| entry.pw_name)?.into_string().ok()
}

/// `pw_dir` of the effective user (`getpwuid_r`), when it is absolute: the home directory ssh
/// itself uses for `~/.ssh/config` and `~` in its configuration (it may differ from `$HOME`).
pub fn passwd_home() -> Option<std::path::PathBuf> {
    passwd_field(|entry| entry.pw_dir)
        .map(std::path::PathBuf::from)
        .filter(|home| home.is_absolute())
}

/// One string field of the effective user's entry in the user database (`getpwuid_r`).
fn passwd_field(field: fn(&libc::passwd) -> *mut libc::c_char) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::OsStrExt;
    let mut size = 1024;
    while size <= 64 * 1024 {
        let mut buffer = vec![0 as libc::c_char; size];
        // SAFETY: an all-zero `passwd` is a valid value (null pointers and zero ids).
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call: `entry` and `found` are locals and
        // `buffer` holds `size` bytes, its length as passed. The strings `entry` points to
        // live in `buffer`, which outlives their use below.
        let result = unsafe {
            libc::getpwuid_r(
                libc::geteuid(),
                &mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut found,
            )
        };
        if result == libc::ERANGE {
            size *= 2;
            continue;
        }
        let text = field(&entry);
        if result != 0 || found.is_null() || text.is_null() {
            return None;
        }
        // SAFETY: the field is non-null and points to a NUL-terminated string in `buffer`.
        let text = unsafe { std::ffi::CStr::from_ptr(text) };
        return Some(std::ffi::OsStr::from_bytes(text.to_bytes()).to_owned());
    }
    None
}

/// Most hops of a `-J` list taken over from a typed command (ssh itself has no such limit).
pub const MAX_JUMPS: usize = 8;
/// Longest identity file path taken over.
const MAX_IDENTITY: usize = 4096;

/// What "Open SSH pane" takes over from a typed `ssh` command besides host, user and port: the
/// jump hosts (`-J`) and the identity file (`-i`). Both are checked again whenever the
/// argument vector is built (see [`SshExtras::args`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshExtras {
    /// The hops of `-J`, each `[user@]host[:port]` with a host and user that pass the checks
    /// of every host.
    pub jump: Vec<String>,
    /// The file of `-i`: an absolute path.
    pub identity: Option<String>,
}

impl SshExtras {
    pub fn is_empty(&self) -> bool {
        self.jump.is_empty() && self.identity.is_none()
    }

    /// Whether `hop` is `[user@]host[:port]` (IPv6 in brackets when it has a port), nothing else:
    /// no option can hide in it and no comma or blank splits it.
    pub fn valid_hop(hop: &str) -> bool {
        let Some((rest, _port)) = split_port(hop) else {
            return false;
        };
        let (user, host) = rest
            .rsplit_once('@')
            .map_or((None, rest), |(u, h)| (Some(u), h));
        validate_host(host) && user.is_none_or(validate_user)
    }

    /// Whether `path` can stand after `-i`: absolute, without control characters, bounded.
    /// (A relative path means the directory of a shell we cannot see; the file itself is
    /// looked at by [`Self::identity_usable`].)
    pub fn valid_identity(path: &str) -> bool {
        path.starts_with('/') && path.len() <= MAX_IDENTITY && !path.chars().any(|c| c.is_control())
    }

    /// Whether `path` is a regular file of this user (as ssh will look at it: symlinks followed).
    pub fn identity_usable(path: &str) -> bool {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).is_ok_and(|meta| {
            // SAFETY: `geteuid` has no preconditions, touches no memory of ours and cannot fail.
            meta.is_file() && meta.uid() == unsafe { libc::geteuid() }
        })
    }

    /// `[-J a,b] [-i file]`, or an error without the path in it (it is never shown).
    fn args(&self) -> Result<Vec<String>, String> {
        let mut args = Vec::new();
        if !self.jump.is_empty() {
            if self.jump.len() > MAX_JUMPS || !self.jump.iter().all(|hop| Self::valid_hop(hop)) {
                return Err(tr("Invalid jump host").to_owned());
            }
            args.push("-J".to_owned());
            args.push(self.jump.join(","));
        }
        if let Some(path) = &self.identity {
            if !Self::valid_identity(path) || !Self::identity_usable(path) {
                return Err(tr("The identity file is missing or not yours").to_owned());
            }
            args.push("-i".to_owned());
            args.push(path.clone());
        }
        Ok(args)
    }
}

/// Program and arguments that connect to `host`:
/// - `Connect::Ssh`: `ssh [-l user] -- host`; `Connect::SshPort(port)`: `ssh -p port [-l user] -- host`
/// - `Connect::Tsh`: `tsh ssh [-l user] -- host` (`-l` is `tsh ssh`'s short form
///   of `--login`; `--` ends the options there as well)
/// - `Connect::Mosh`: `mosh -- [user@]host` (mosh has no `-l`; it hands `user@host` to ssh,
///   and `--` ends its options; both names are validated, so neither can start with `-`)
/// - `Connect::Telnet(port)`: `telnet [-l user] -- host port`
/// - A host with a port in the inventory (not one from `~/.ssh/config`) gets `-p port` before
///   the `--`, as a separate argument.
/// - `Connect::Serial`: no program (an empty one, which never starts): Patina opens the
///   device itself, and the callers route serial consoles to `serial_app.rs` first. The name
///   is still checked.
///
/// Whether mosh or telnet is installed is not checked here (see `conntype::require`).
///
/// The user is `user_override` if that is given and not blank, otherwise the
/// host's own user. Exception: for hosts from `~/.ssh/config` the user of the
/// config is not passed on, because ssh applies its own configuration (with its
/// first-match rules, including wildcard blocks) anyway.
///
/// IPv6 addresses are passed without brackets. The program is a bare name that
/// is looked up in `PATH` when it is executed. Host and user are validated first;
/// an invalid one is an error for the user.
#[allow(dead_code, reason = "the plain form: tests and the fuzz targets")]
pub fn command(host: &Host, user_override: Option<&str>) -> Result<(String, Vec<String>), String> {
    command_with(host, user_override, &SshExtras::default())
}

/// [`command`] with the jump hosts and identity file of a typed ssh command (`-J`, `-i` before
/// the `--`; only for ssh, the other programs have no such options here).
pub fn command_with(
    host: &Host,
    user_override: Option<&str>,
    extras: &SshExtras,
) -> Result<(String, Vec<String>), String> {
    if !validate_host(&host.name) {
        return Err(fill(
            tr("Invalid host name: {host}"),
            &[("host", &super::printable(&host.name))],
        ));
    }
    let user = match user_override.map(str::trim).filter(|user| !user.is_empty()) {
        Some(user) => Some(user),
        None if host.source == SourceId::SshConfig => None,
        None => host.user.as_deref(),
    };
    if let Some(user) = user {
        if !validate_user(user) {
            return Err(fill(
                tr("Invalid user name: {user}"),
                &[("user", &super::printable(user))],
            ));
        }
    }
    let name = host
        .name
        .strip_prefix('[')
        .and_then(|name| name.strip_suffix(']'))
        .unwrap_or(&host.name);

    let (program, mut args) = match host.connect {
        Connect::Ssh => ("ssh", Vec::new()),
        Connect::SshPort(port) => ("ssh", vec!["-p".to_owned(), port.to_string()]),
        Connect::Tsh => ("tsh", vec!["ssh".to_owned()]),
        Connect::Telnet(_) => ("telnet", Vec::new()),
        Connect::Mosh => {
            let target = match user {
                Some(user) => format!("{user}@{name}"),
                None => name.to_owned(),
            };
            return Ok(("mosh".to_owned(), vec!["--".to_owned(), target]));
        }
        Connect::Serial => return Ok((String::new(), Vec::new())),
    };
    if let Some(user) = user {
        args.push("-l".to_owned());
        args.push(user.to_owned());
    }
    if let Some(port) = port_of(host) {
        args.push("-p".to_owned());
        args.push(port.to_string());
    }
    if host.connect.is_ssh() {
        args.extend(extras.args()?);
    }
    args.push("--".to_owned());
    args.push(name.to_owned());
    if let Connect::Telnet(port) = host.connect {
        args.push(port.to_string());
    }
    Ok((program.to_owned(), args))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, user: Option<&str>, source: SourceId, connect: Connect) -> Host {
        Host {
            name: name.to_owned(),
            user: user.map(str::to_owned),
            source,
            connect,
        }
    }

    #[test]
    fn host_names() {
        for good in [
            "a",
            "web01",
            "dns-live-01.example.org",
            "my_alias",
            "10.0.0.1",
            "UPPER.Case",
            "x".repeat(63).as_str(),
            "::1",
            "[::1]",
            "fe80::1%eth0",
            "[fe80::1%wlp2s0]",
            "2001:db8::42",
        ] {
            assert!(validate_host(good), "{good}");
        }
        let long = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(62)
        );
        assert_eq!(long.len(), 254);
        for bad in [
            "",
            "-oProxyCommand=sh",
            "-host",
            "a.-b",
            ".a",
            "a.",
            "a..b",
            "a b",
            "a\tb",
            "user@host",
            "host:22",
            "a%b",
            "a;b",
            "a$(x)",
            "a`b`",
            "'a'",
            "\"a\"",
            "a\nb",
            "a\0b",
            "hösty",
            "a/b",
            "*",
            "x".repeat(64).as_str(),
            long.as_str(),
            "[::1",
            "::1]",
            "[]",
            "[web01]",
            ":::",
            "fe80::1%",
            "fe80::1%-x",
            "fe80::1%a b",
            "1.2.3.4:5",
        ] {
            assert!(!validate_host(bad), "{bad:?}");
        }
        assert!(validate_host(&long[1..]));
    }

    #[test]
    fn user_names() {
        for good in [
            "root",
            "first.last",
            "svc_backup",
            "a-b",
            "U1",
            "x".repeat(64).as_str(),
        ] {
            assert!(validate_user(good), "{good}");
        }
        for bad in [
            "",
            "-l",
            "-oUser=x",
            "a b",
            "a@b",
            "a:b",
            "ä",
            "a\n",
            "a;b",
            "x".repeat(65).as_str(),
        ] {
            assert!(!validate_user(bad), "{bad:?}");
        }
    }

    #[test]
    fn jump_hosts_and_identity_go_in_front_of_the_double_dash() {
        let h = host(
            "web01",
            Some("root"),
            SourceId::History,
            Connect::SshPort(2200),
        );
        let dir = crate::test_dir::TempDir::sub("launch-extras");
        let key = dir.path().join("id");
        std::fs::write(&key, "x").unwrap();
        let extras = SshExtras {
            jump: vec!["bastion".to_owned(), "ops@[::1]:22".to_owned()],
            identity: Some(key.display().to_string()),
        };
        let (program, args) = command_with(&h, None, &extras).unwrap();
        assert_eq!(program, "ssh");
        assert_eq!(
            args,
            [
                "-p".to_owned(),
                "2200".into(),
                "-l".into(),
                "root".into(),
                "-J".into(),
                "bastion,ops@[::1]:22".into(),
                "-i".into(),
                key.display().to_string(),
                "--".into(),
                "web01".into()
            ]
        );
        // Nothing of it for the other programs.
        let t = host("web01", None, SourceId::History, Connect::Tsh);
        assert_eq!(
            command_with(&t, None, &extras).unwrap().1,
            ["ssh", "--", "web01"]
        );
        // A hop or path that fails the checks is an error that names no path.
        for bad in [
            SshExtras {
                jump: vec!["-oProxyCommand=id".to_owned()],
                identity: None,
            },
            SshExtras {
                jump: vec!["a b".to_owned()],
                identity: None,
            },
            SshExtras {
                jump: vec!["a".to_owned(); MAX_JUMPS + 1],
                identity: None,
            },
            SshExtras {
                jump: vec![],
                identity: Some("relative".to_owned()),
            },
            SshExtras {
                jump: vec![],
                identity: Some("/does/not/exist/l1".to_owned()),
            },
            // A directory is no identity file.
            SshExtras {
                jump: vec![],
                identity: Some(dir.path().display().to_string()),
            },
        ] {
            let error = command_with(&h, None, &bad).unwrap_err();
            assert!(
                !error.contains("exist") && !error.contains("relative"),
                "{error}"
            );
        }
    }

    #[test]
    fn only_a_regular_file_of_this_user_is_an_identity_file() {
        use std::os::unix::fs::symlink;
        let dir = crate::test_dir::TempDir::sub("launch-identity");
        let key = dir.path().join("id");
        std::fs::write(&key, "x").unwrap();
        let usable =
            |path: &std::path::Path| SshExtras::identity_usable(&path.display().to_string());
        assert!(usable(&key));
        // A link to it is followed (as ssh does); a loop, a dangling link, a folder, a FIFO,
        // a device and a file of root's are no identity file.
        let link = dir.path().join("link");
        symlink(&key, &link).unwrap();
        assert!(usable(&link));
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        symlink(&b, &a).unwrap();
        symlink(&a, &b).unwrap();
        assert!(!usable(&a));
        symlink(dir.path().join("gone"), dir.path().join("dangling")).unwrap();
        assert!(!usable(&dir.path().join("dangling")));
        assert!(!usable(dir.path()));
        let fifo = dir.path().join("fifo");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a valid NUL-terminated path, no other memory involved.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(!usable(&fifo));
        assert!(!usable(std::path::Path::new("/dev/null")));
        assert!(!usable(std::path::Path::new("/etc/shadow")));
        // Process 1 belongs to root on a normal system; in a container the tests may run as
        // that very process's user, and then its file is this user's own and fine.
        {
            use std::os::unix::fs::MetadataExt;
            let init = std::path::Path::new("/proc/1/environ");
            // SAFETY: `geteuid` has no preconditions, touches no memory of ours and cannot fail.
            let me = unsafe { libc::geteuid() };
            if std::fs::metadata(init).is_ok_and(|m| m.uid() != me) {
                assert!(!usable(init));
            }
        }
        // A path with a NUL or a line break never reaches the check.
        assert!(!SshExtras::valid_identity("/a\0b"));
        assert!(!SshExtras::valid_identity("/a\nb"));
    }

    #[test]
    fn ssh_command_line() {
        let h = host("web01", None, SourceId::History, Connect::Ssh);
        assert_eq!(
            command(&h, None).unwrap(),
            ("ssh".to_owned(), vec!["--".to_owned(), "web01".to_owned()])
        );
        let h = host(
            "web01",
            Some("root"),
            SourceId::List("x".into()),
            Connect::Ssh,
        );
        assert_eq!(command(&h, None).unwrap().1, ["-l", "root", "--", "web01"]);
        // The override wins; blank means "no override".
        assert_eq!(
            command(&h, Some("admin")).unwrap().1,
            ["-l", "admin", "--", "web01"]
        );
        assert_eq!(
            command(&h, Some("  ")).unwrap().1,
            ["-l", "root", "--", "web01"]
        );
        // IPv6 without brackets.
        let h = host("[::1]", None, SourceId::History, Connect::Ssh);
        assert_eq!(command(&h, None).unwrap().1, ["--", "::1"]);
    }

    #[test]
    fn ssh_config_user_is_left_to_ssh() {
        let h = host("alias", Some("deploy"), SourceId::SshConfig, Connect::Ssh);
        assert_eq!(command(&h, None).unwrap().1, ["--", "alias"]);
        assert_eq!(
            command(&h, Some("root")).unwrap().1,
            ["-l", "root", "--", "alias"]
        );
    }

    #[test]
    fn tsh_command_line() {
        let h = host("node1", None, SourceId::Teleport, Connect::Tsh);
        assert_eq!(
            command(&h, None).unwrap(),
            (
                "tsh".to_owned(),
                vec!["ssh".to_owned(), "--".to_owned(), "node1".to_owned()]
            )
        );
        assert_eq!(
            command(&h, Some("root")).unwrap().1,
            ["ssh", "-l", "root", "--", "node1"]
        );
    }

    #[test]
    fn ssh_with_a_port_gets_dash_p_before_the_user_and_the_host() {
        let h = host(
            "web01",
            Some("root"),
            SourceId::History,
            Connect::SshPort(2222),
        );
        assert_eq!(
            command(&h, None).unwrap(),
            (
                "ssh".to_owned(),
                ["-p", "2222", "-l", "root", "--", "web01"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );
        let h = host("[::1]", None, SourceId::History, Connect::SshPort(2222));
        assert_eq!(command(&h, None).unwrap().1, ["-p", "2222", "--", "::1"]);
        let h = host(
            "-oProxyCommand=x",
            None,
            SourceId::History,
            Connect::SshPort(2222),
        );
        assert!(command(&h, None).is_err());
    }

    #[test]
    fn a_port_is_split_off_the_end_only() {
        for (text, want) in [
            ("web01", ("web01", None)),
            ("web01:2222", ("web01", Some(2222))),
            ("root@web01:22", ("root@web01", Some(22))),
            ("[::1]", ("[::1]", None)),
            ("[::1]:2222", ("[::1]", Some(2222))),
            (
                "root@[fe80::1%eth0]:65535",
                ("root@[fe80::1%eth0]", Some(65535)),
            ),
            // A bare IPv6 address has no port: all of it is the address.
            ("::1:2222", ("::1:2222", None)),
            ("fe80::1", ("fe80::1", None)),
            // The colon of a password-like user part is not a port.
            ("a:b@web01:2222", ("a:b@web01", Some(2222))),
        ] {
            assert_eq!(split_port(text), Some(want), "{text}");
        }
        for text in [
            "web01:",
            "web01:0",
            "web01:65536",
            "web01:-1",
            "web01:+1",
            "web01: 1",
            "web01:22x",
            "web01:123456",
            "[::1]:",
            "[::1]:x",
            "[::1]2222",
            "[::1]x:2222",
        ] {
            assert_eq!(split_port(text), None, "{text}");
        }
        // Never part of the name: the name that is left passes the check on its own.
        let (name, port) = split_port("web01:2222").unwrap();
        assert!(validate_host(name) && port == Some(2222));
        assert!(!validate_host("web01:2222"));
    }

    #[test]
    fn mosh_and_telnet_command_lines() {
        let h = host(
            "web01",
            Some("root"),
            SourceId::List("x".into()),
            Connect::Mosh,
        );
        assert_eq!(
            command(&h, None).unwrap(),
            (
                "mosh".to_owned(),
                vec!["--".to_owned(), "root@web01".to_owned()]
            )
        );
        let h = host("[fe80::1]", None, SourceId::History, Connect::Mosh);
        assert_eq!(command(&h, None).unwrap().1, ["--", "fe80::1"]);
        let h = host("sw01", None, SourceId::History, Connect::Telnet(23));
        assert_eq!(
            command(&h, None).unwrap(),
            (
                "telnet".to_owned(),
                vec!["--".to_owned(), "sw01".to_owned(), "23".to_owned()]
            )
        );
        assert_eq!(
            command(&h, Some("admin")).unwrap().1,
            ["-l", "admin", "--", "sw01", "23"]
        );
        let h = host("::1", None, SourceId::History, Connect::Telnet(2001));
        assert_eq!(command(&h, None).unwrap().1, ["--", "::1", "2001"]);
        // Option injection is refused for every connection type.
        for connect in [Connect::Mosh, Connect::Telnet(23), Connect::Serial] {
            let h = host("-oProxyCommand=x", None, SourceId::History, connect);
            assert!(command(&h, None).is_err(), "{connect:?}");
            let h = host("web01", None, SourceId::History, connect);
            assert!(command(&h, Some("-x")).is_err(), "{connect:?}");
        }
        // A serial console has no program: an empty one never starts.
        let h = host("usb0", None, SourceId::History, Connect::Serial);
        assert_eq!(command(&h, None).unwrap(), (String::new(), Vec::new()));
    }

    /// The argument vector reaches the program as it is, without a shell: a fake `mosh` and
    /// `telnet` write what they were given.
    #[test]
    fn fake_mosh_and_telnet_get_the_argument_vector() {
        use std::os::unix::fs::PermissionsExt;
        let temp = crate::test_dir::TempDir::new();
        for (program, connect, expected) in [
            ("mosh", Connect::Mosh, "--\nroot@web01\n"),
            (
                "telnet",
                Connect::Telnet(2001),
                "-l\nroot\n--\nweb01\n2001\n",
            ),
        ] {
            let fake = temp.0.join(program);
            let out = temp.0.join(format!("{program}.args"));
            std::fs::write(
                &fake,
                format!(
                    "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\n",
                    out.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(crate::conntype::available_in(
                connect,
                Some(temp.0.as_os_str())
            ));
            let h = host("web01", Some("root"), SourceId::History, connect);
            let (name, args) = command(&h, None).unwrap();
            assert_eq!(name, program);
            // `subprocess::run` tries again while another test's fork holds the file open.
            let mut run = std::process::Command::new(&fake);
            run.args(&args);
            let output =
                crate::subprocess::run(&mut run, std::time::Duration::from_secs(10), 4096).unwrap();
            assert!(output.status.success());
            assert_eq!(
                std::fs::read_to_string(&out).unwrap(),
                expected,
                "{program}"
            );
        }
    }

    #[test]
    fn invalid_input_is_refused() {
        let h = host(
            "-oProxyCommand=touch /tmp/x",
            None,
            SourceId::History,
            Connect::Ssh,
        );
        assert!(command(&h, None).is_err());
        let h = host(
            "web01",
            Some("-oProxyCommand=x"),
            SourceId::History,
            Connect::Ssh,
        );
        assert!(command(&h, None).is_err());
        let h = host("web01", None, SourceId::History, Connect::Tsh);
        assert!(command(&h, Some("a b")).is_err());
        assert!(command(&h, Some("$(id)")).is_err());
        // The message is printable.
        let h = host("a\x1b[2Jb", None, SourceId::History, Connect::Ssh);
        assert!(!command(&h, None).unwrap_err().contains('\x1b'));
    }

    #[test]
    fn the_own_login_name() {
        // Tests never depend on the machine they run on.
        assert_eq!(own_user(), Some("tester"));
        // What the lookup finds (if anything) can be passed to ssh.
        if let Some(name) = lookup_own_user() {
            assert!(validate_user(&name), "{name:?}");
        }
        // The home directory from the user database is only ever an absolute path.
        if let Some(home) = passwd_home() {
            assert!(home.is_absolute(), "{home:?}");
        }
    }

    #[test]
    fn a_port_of_the_inventory_is_a_separate_argument_before_the_dashes() {
        let mut ports = std::collections::HashMap::new();
        ports.insert("port-test-host".to_owned(), 2222);
        set_ports(ports);
        let typed = host(
            "Port-Test-Host",
            Some("ann"),
            SourceId::List("x".into()),
            Connect::Ssh,
        );
        let (_, args) = command(&typed, None).unwrap();
        assert_eq!(args, ["-l", "ann", "-p", "2222", "--", "Port-Test-Host"]);
        // ssh decides for a host of its own configuration; other ways of connecting have no -p.
        let own = host("port-test-host", None, SourceId::SshConfig, Connect::Ssh);
        assert_eq!(command(&own, None).unwrap().1, ["--", "port-test-host"]);
        let mosh = host("port-test-host", None, SourceId::History, Connect::Mosh);
        assert!(!command(&mosh, None).unwrap().1.contains(&"-p".to_owned()));
    }
}
