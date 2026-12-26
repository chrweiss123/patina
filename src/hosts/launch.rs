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

/// Program and arguments that connect to `host`:
/// - `Connect::Ssh`: `ssh [-l user] -- host`
/// - `Connect::Tsh`: `tsh ssh [-l user] -- host` (`-l` is `tsh ssh`'s short form
///   of `--login`; `--` ends the options there as well)
///
/// The user is `user_override` if that is given and not blank, otherwise the
/// host's own user. Exception: for hosts from `~/.ssh/config` the user of the
/// config is not passed on, because ssh applies its own configuration (with its
/// first-match rules, including wildcard blocks) anyway.
///
/// IPv6 addresses are passed without brackets. The program is a bare name that
/// is looked up in `PATH` when it is executed. Host and user are validated first;
/// an invalid one is an error for the user.
pub fn command(host: &Host, user_override: Option<&str>) -> Result<(String, Vec<String>), String> {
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
        Connect::Tsh => ("tsh", vec!["ssh".to_owned()]),
    };
    if let Some(user) = user {
        args.push("-l".to_owned());
        args.push(user.to_owned());
    }
    args.push("--".to_owned());
    args.push(name.to_owned());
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
}
