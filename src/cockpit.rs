// SPDX-License-Identifier: GPL-3.0-or-later
//! The host cockpit's own logic (the panel is `cockpit_app.rs`): the tags of hosts, the search
//! over hosts and their tags, and the reachability check.
//!
//! Tags are the inventory's (`inventory_app.rs`, file `inventory.json`), never written to
//! `~/.ssh/config` (only ever read). What the user types is cleaned here: at most [`MAX_TAGS`]
//! tags of at most [`MAX_TAG_CHARS`] letters, digits, `-`, `_` or `.`.
//!
//! The check opens a TCP connection to the host's ssh port (a telnet host's telnet port; serial
//! consoles and mosh hosts are not checked) and closes it at once (Patina has
//! no ICMP ping: that needs privileges). The address and port are the ones ssh itself would
//! use, read from the ssh configuration by Patina (`hosts::ssh_resolve`). `ssh -G` would print
//! them too, but it evaluates `Match exec` and runs its commands: it runs only on an explicit
//! click for one host whose configuration Patina cannot read for sure, never when the panel
//! opens and never in the automatic check. Nothing is sent, no login is tried. The check only
//! ever runs when the user asks for it (or with the setting `hosts.auto_check`, off by default).

use std::collections::BTreeMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::hosts::{self, Connect, Host};
use crate::i18n::tr;

/// Most tags of one host.
pub const MAX_TAGS: usize = 16;
/// Longest tag, in characters.
pub const MAX_TAG_CHARS: usize = 32;

/// How long one connection attempt of the check may take.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(3);
/// How long `ssh -G` may take.
const SSH_G_TIMEOUT: Duration = Duration::from_secs(3);
/// Most addresses of one host name tried.
const MAX_ADDRESSES: usize = 4;

/// Tags by host (the key: [`hosts::host_key`] of the name).
pub type Tags = BTreeMap<String, Vec<String>>;

/// A tag as Patina keeps it: without a leading `#`, lowercase, 1 to [`MAX_TAG_CHARS`] letters,
/// digits, `-`, `_` or `.`; `None` for anything else.
pub fn clean_tag(raw: &str) -> Option<String> {
    let tag = raw.trim().trim_start_matches('#').to_lowercase();
    let ok = !tag.is_empty()
        && tag.chars().count() <= MAX_TAG_CHARS
        && tag
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then_some(tag)
}

/// The tags typed into the field (separated by spaces or commas): the valid ones, each once,
/// at most [`MAX_TAGS`]. Also returns how many were left out.
pub fn parse_typed(text: &str) -> (Vec<String>, usize) {
    let mut tags: Vec<String> = Vec::new();
    let mut dropped = 0;
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        if word.is_empty() {
            continue;
        }
        match clean_tag(word) {
            Some(tag) if tags.contains(&tag) => {}
            Some(tag) if tags.len() < MAX_TAGS => tags.push(tag),
            _ => dropped += 1,
        }
    }
    (tags, dropped)
}

/// The tags of `host`.
pub fn tags_of<'a>(tags: &'a Tags, host: &str) -> &'a [String] {
    tags.get(&hosts::host_key(host))
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Whether a host matches the search `query`: every word of it must be found, case-insensitive,
/// in the host name, the user, the source or a tag; a word starting with `#` only in the tags
/// (the start of a tag; `#` alone: any tag); `tag:x` is the same, and `group:x` finds the hosts
/// of a group of the inventory. A plain word is also searched in the groups.
pub fn matches(host: &Host, source: &str, tags: &[String], groups: &[String], query: &str) -> bool {
    let haystack = [
        host.name.to_lowercase(),
        host.user.as_deref().unwrap_or_default().to_lowercase(),
        source.to_lowercase(),
    ];
    query.split_whitespace().all(|word| {
        let word = word.to_lowercase();
        if let Some(group) = word.strip_prefix("group:") {
            return groups
                .iter()
                .any(|known| known.to_lowercase().starts_with(group));
        }
        match word.strip_prefix('#').or_else(|| word.strip_prefix("tag:")) {
            Some(tag) => tags.iter().any(|known| known.starts_with(tag)),
            None => {
                haystack.iter().any(|field| field.contains(&word))
                    || tags.iter().any(|known| known.contains(&word))
                    || groups
                        .iter()
                        .any(|known| known.to_lowercase().contains(&word))
            }
        }
    })
}

/// The result of a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    /// Asked for, not answered yet.
    Running,
    /// The port took the connection; `target` is `address:port`, `millis` the time it took.
    Reachable { target: String, millis: u64 },
    /// No connection; why (printable).
    Unreachable { target: String, reason: String },
    /// Not checked; why.
    NotPossible(String),
    /// Not checked: only `ssh -G` can tell where ssh connects (why, printable). Offered on an
    /// explicit click.
    NeedsSshG(String),
}

pub use crate::hosts::ssh_resolve::Target;

/// The address, port and proxy of the output of `ssh -G` (`None`: no host name in it).
pub fn parse_ssh_g(output: &str) -> Option<Target> {
    let mut host = None;
    let mut port = 22;
    let mut proxied = false;
    for line in output.lines() {
        let Some((key, value)) = line.trim().split_once(' ') else {
            continue;
        };
        let value = value.trim();
        match key.to_ascii_lowercase().as_str() {
            "hostname" => host = Some(value.to_owned()),
            "port" => port = value.parse().unwrap_or(22),
            "proxyjump" | "proxycommand" => proxied |= !value.eq_ignore_ascii_case("none"),
            _ => {}
        }
    }
    Some(Target {
        host: host?,
        port,
        proxied,
    })
}

/// Why `host` cannot be checked at all: Teleport hosts are reached through the Teleport proxy
/// only, serial consoles and mosh hosts not over TCP from here, and an invalid name is never
/// passed on.
fn not_checkable(host: &Host) -> Option<String> {
    match host.connect {
        Connect::Tsh => {
            return Some(tr("Teleport hosts are reached through the proxy only.").to_owned())
        }
        // Not reached over TCP from here: a device, or mosh's UDP after an ssh login.
        Connect::Serial => {
            return Some(tr("A serial console is not reached over the network.").to_owned())
        }
        Connect::Mosh => {
            return Some(
                tr("mosh hosts are not checked: mosh talks UDP after its ssh login.").to_owned(),
            )
        }
        Connect::Ssh | Connect::SshPort(_) | Connect::Telnet(_) => {}
    }
    (!hosts::validate_host(&host.name)).then(|| tr("Not a valid host name.").to_owned())
}

/// Where `host` is reached by `ssh -G` (run only on an explicit click: it evaluates
/// `Match exec`), or the name itself on port 22 without ssh.
pub fn target(host: &Host, ssh: Option<&Path>) -> Result<Target, String> {
    if let Some(reason) = not_checkable(host) {
        return Err(reason);
    }
    // Telnet: the host name on its telnet port (ssh's configuration does not apply).
    if let Connect::Telnet(port) = host.connect {
        return Ok(Target {
            host: host.name.clone(),
            port,
            proxied: false,
        });
    }
    let port = match host.connect {
        Connect::SshPort(port) => Some(port),
        _ => None,
    };
    let plain = Target {
        host: host.name.clone(),
        port: port.unwrap_or(22),
        proxied: false,
    };
    let Some(ssh) = ssh else {
        return Ok(plain);
    };
    // Validated above and after `--`: no option, and no shell in between.
    let mut command = Command::new(ssh);
    command.arg("-G");
    if let Some(port) = port {
        command.args(["-p", &port.to_string()]);
    }
    if let Some(user) = host
        .user
        .as_deref()
        .filter(|user| hosts::validate_user(user))
    {
        command.args(["-l", user]);
    }
    command.args(["--", &host.name]);
    match crate::subprocess::run(&mut command, SSH_G_TIMEOUT, 256 * 1024) {
        Ok(output) if output.status.success() => {
            Ok(parse_ssh_g(&String::from_utf8_lossy(&output.stdout)).unwrap_or(plain))
        }
        // An older ssh without -G: the name on port 22.
        _ => Ok(plain),
    }
}

/// `ssh` from `PATH`; `None` in tests, so they never run the real one.
pub fn find_ssh() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::envpath::find_in_path("ssh", std::env::var_os("PATH").as_deref())
}

/// Connects to `target` (each of its first addresses, `timeout` each) and closes the
/// connection at once. Blocks: background thread only.
pub fn probe(target: &Target, timeout: Duration) -> Check {
    let host = target
        .host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(&target.host);
    let shown = if host.contains(':') {
        format!("[{host}]:{}", target.port)
    } else {
        format!("{host}:{}", target.port)
    };
    if target.proxied {
        return Check::NotPossible(
            tr("ssh reaches this host through a jump host or a proxy.").to_owned(),
        );
    }
    let addresses = match (host, target.port).to_socket_addrs() {
        Ok(addresses) => addresses.take(MAX_ADDRESSES).collect::<Vec<_>>(),
        Err(error) => {
            return Check::Unreachable {
                target: shown,
                reason: hosts::printable(&error.to_string()),
            }
        }
    };
    let mut reason = tr("The name has no address.").to_owned();
    for address in addresses {
        let start = Instant::now();
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(stream) => {
                drop(stream);
                return Check::Reachable {
                    target: shown,
                    millis: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
                };
            }
            Err(error) => reason = hosts::printable(&error.to_string()),
        }
    }
    Check::Unreachable {
        target: shown,
        reason,
    }
}

/// The files ssh reads (the user's, then the system's) and the home `~` stands for: the one
/// of the user database, as ssh takes it. `None` in tests: they never read the real files.
fn ssh_files() -> Option<(Vec<hosts::ssh_config::Root>, Vec<PathBuf>)> {
    if cfg!(test) {
        return None;
    }
    let homes: Vec<PathBuf> = crate::sshmux::homes().into_iter().take(1).collect();
    Some((crate::sshmux::config_roots(&homes), homes))
}

/// Where `host` is reached, from the ssh configuration as Patina reads it (`roots` and `homes`,
/// see [`ssh_files`]; `None`: no files, the name on port 22). Never runs ssh.
/// `Err` holds the check's result when there is nothing to connect to.
pub fn config_target(
    host: &Host,
    files: Option<&(Vec<hosts::ssh_config::Root>, Vec<PathBuf>)>,
) -> Result<Target, Check> {
    if let Some(reason) = not_checkable(host) {
        return Err(Check::NotPossible(reason));
    }
    // Telnet: the host name on its telnet port (ssh's configuration does not apply).
    if let Connect::Telnet(port) = host.connect {
        return Ok(Target {
            host: host.name.clone(),
            port,
            proxied: false,
        });
    }
    let Some((roots, homes)) = files else {
        return Ok(Target {
            host: host.name.clone(),
            port: 22,
            proxied: false,
        });
    };
    hosts::ssh_resolve::resolve(&host.name, roots, homes).map_err(Check::NeedsSshG)
}

/// The check of `host` with the address from the ssh configuration (never `ssh -G`; unsure:
/// [`Check::NeedsSshG`]). Blocks: background thread only.
pub fn check(host: &Host) -> Check {
    match config_target(host, ssh_files().as_ref()) {
        Ok(target) => probe(&target, CHECK_TIMEOUT),
        Err(check) => check,
    }
}

/// The check of `host` with the address from `ssh -G` (the user asked for it for this host).
/// Blocks: background thread only.
pub fn check_with_ssh_g(host: &Host) -> Check {
    let Some(ssh) = find_ssh() else {
        return Check::NotPossible(tr("ssh is not installed.").to_owned());
    };
    match target(host, Some(&ssh)) {
        Ok(target) => probe(&target, CHECK_TIMEOUT),
        Err(reason) => Check::NotPossible(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::SourceId;
    use crate::test_dir::TempDir;

    fn host(name: &str, user: Option<&str>) -> Host {
        Host {
            name: name.to_owned(),
            user: user.map(str::to_owned),
            source: SourceId::List("Web".into()),
            connect: Connect::Ssh,
        }
    }

    #[test]
    fn search_finds_names_users_sources_and_tags() {
        let web = host("web01.example", Some("deploy"));
        let tags = vec!["prod".to_owned(), "frontend".to_owned()];
        let groups = vec!["Berlin".to_owned()];
        for query in [
            "",
            "WEB",
            "deploy",
            "web list",
            "#prod",
            "#fro",
            "front",
            "#",
            "tag:prod",
            "group:berlin",
            "group:ber",
            "group:",
            "berlin",
            "tag:prod group:berlin",
        ] {
            assert!(matches(&web, "List web", &tags, &groups, query), "{query}");
        }
        for query in [
            "db",
            "#web",
            "web #db",
            "#prod db",
            "group:prod",
            "tag:berlin",
        ] {
            assert!(!matches(&web, "List web", &tags, &groups, query), "{query}");
        }
        assert!(!matches(&web, "List web", &[], &[], "#"));
    }

    #[test]
    fn ssh_g_output_gives_address_port_and_proxy() {
        let out = "user ann\nhostname 10.0.0.5\nport 2222\nproxyjump none\n";
        assert_eq!(
            parse_ssh_g(out),
            Some(Target {
                host: "10.0.0.5".into(),
                port: 2222,
                proxied: false
            })
        );
        let jumped = parse_ssh_g("hostname db\nproxyjump bastion\n").unwrap();
        assert!(jumped.proxied && jumped.port == 22);
        assert_eq!(parse_ssh_g("port 22\n"), None);
        // Without ssh: the name on port 22; Teleport and invalid names are not checked.
        assert_eq!(
            target(&host("web1", None), None).unwrap(),
            Target {
                host: "web1".into(),
                port: 22,
                proxied: false
            }
        );
        let mut ported = host("web1", None);
        ported.connect = Connect::SshPort(2222);
        assert_eq!(target(&ported, None).unwrap().port, 2222);
        let mut tsh = host("node1", None);
        tsh.connect = Connect::Tsh;
        assert!(target(&tsh, None).is_err());
        assert!(target(&host("-oProxyCommand=x", None), None).is_err());
        assert!(matches!(check(&tsh), Check::NotPossible(_)));
    }

    #[test]
    fn the_config_target_never_runs_ssh_and_says_when_it_is_unsure() {
        let dir = TempDir::sub("cockpit-config-target");
        let ssh = dir.join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        // A fake ssh that leaves a mark when it runs.
        let mark = dir.join("ran");
        let fake = dir.join("ssh");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\ntouch '{}'\necho hostname 127.0.0.9\necho port 2299\n",
                mark.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            ssh.join("config"),
            "Host web1\n  HostName 10.0.0.5\n  Port 2222\nMatch exec \"touch x\"\n  HostName y\n",
        )
        .unwrap();
        let files = (
            vec![crate::hosts::ssh_config::Root {
                file: ssh.join("config"),
                bases: vec![ssh.clone()],
            }],
            vec![dir.to_path_buf()],
        );
        assert_eq!(
            config_target(&host("web1", None), Some(&files)),
            Ok(Target {
                host: "10.0.0.5".into(),
                port: 2222,
                proxied: false
            })
        );
        assert!(matches!(
            config_target(&host("db1", None), Some(&files)),
            Err(Check::NeedsSshG(_))
        ));
        assert!(!mark.exists(), "ssh never ran");
        // The explicit way runs ssh -G (here the fake) and takes its answer.
        assert_eq!(
            target(&host("db1", Some("ann")), Some(&fake)).unwrap(),
            Target {
                host: "127.0.0.9".into(),
                port: 2299,
                proxied: false
            }
        );
        assert!(mark.exists());
    }

    #[test]
    fn the_port_check_connects_to_a_local_listener_only() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = Target {
            host: "127.0.0.1".into(),
            port,
            proxied: false,
        };
        match probe(&open, Duration::from_secs(10)) {
            Check::Reachable { target, .. } => assert_eq!(target, format!("127.0.0.1:{port}")),
            other => panic!("{other:?}"),
        }
        // A port that refuses (held, so that no parallel test can listen on it): unreachable.
        let refusing = crate::test_port::Refusing::new();
        let closed = Target {
            host: "127.0.0.1".into(),
            port: refusing.port,
            proxied: false,
        };
        assert!(matches!(
            probe(&closed, Duration::from_secs(10)),
            Check::Unreachable { .. }
        ));
        // Through a jump host: no direct connection at all.
        let proxied = Target {
            proxied: true,
            ..open
        };
        drop(listener);
        assert!(matches!(
            probe(&proxied, Duration::from_secs(2)),
            Check::NotPossible(_)
        ));
    }
}
