// SPDX-License-Identifier: GPL-3.0-or-later
//! The commands a check may run: an allow rule, not a list of bad commands.
//!
//! A command is one line of at most [`MAX_COMMAND_BYTES`] printable ASCII characters made of
//! letters, digits, spaces and `- _ . / : , = +`: no shell meta character (`; | & $ < > ` and
//! backticks, quotes, globs, `#`, `(`), so the remote shell sees plain words, no redirection,
//! no second command and no expansion. Its first word must be one of the read-only verbs below,
//! and for the Linux programs every argument must be one the program only reads with. No word
//! anywhere may be one that changes or acts on a device (`configure`, `set`, `delete`,
//! `commit`, `write`, `copy`, `request`, `reload`, `reboot`, `clear` …).
//!
//! Families:
//! - Network operating systems: `show …` (Junos, IOS, IOS-XE, NX-OS, AOS-CX, AOS-S, VyOS,
//!   EdgeOS) and `display …` (Comware); VyOS and EdgeOS also through their wrapper for a
//!   non-interactive shell, `/opt/vyatta/bin/vyatta-op-cmd-wrapper show …`. Their arguments
//!   come from a fixed list of words ([`NETWORK_WORDS`]) plus interface names: no option
//!   (`display -write` is ImageMagick on a Linux host), no configuration, no file names.
//! - Linux: `cat` of a fixed list of files (`/proc/loadavg` and the like, `/etc/os-release`),
//!   `systemctl` listing units, `df`, `uptime`, `uname`, `who -b`, `nproc`, `free`, `ip … show`,
//!   and the package lists that read the local cache only: `apt list --upgradable`,
//!   `dnf -C …`/`yum -C …` (`--cacheonly`), `pacman -Qu`.

use crate::i18n::{fill, tr};

/// Longest command, in bytes.
pub const MAX_COMMAND_BYTES: usize = 200;
/// Most words of a command.
pub const MAX_WORDS: usize = 16;
/// Longest word, in bytes.
pub const MAX_WORD_BYTES: usize = 64;

/// The wrapper VyOS and EdgeOS run operational commands through outside their interactive
/// shell.
pub const VYATTA_WRAPPER: &str = "/opt/vyatta/bin/vyatta-op-cmd-wrapper";

/// Words that change or act on a device, or start a shell, in any position (compared without
/// case).
const FORBIDDEN_WORDS: &[&str] = &[
    "add",
    "append",
    "archive",
    "bash",
    "change",
    "chmod",
    "chown",
    "clear",
    "commit",
    "conf",
    "config",
    "configure",
    "copy",
    "dd",
    "debug",
    "del",
    "delete",
    "disable",
    "edit",
    "enable",
    "erase",
    "exec",
    "file",
    "flush",
    "format",
    "ftp",
    "guestshell",
    "halt",
    "install",
    "kill",
    "load",
    "monitor",
    "mv",
    "no",
    "ping",
    "poweroff",
    "prepend",
    "python",
    "reboot",
    "reload",
    "remove",
    "replace",
    "request",
    "reset",
    "restart",
    "restore",
    "rm",
    "rollback",
    "run",
    "save",
    "scp",
    "set",
    "sh",
    "shell",
    "shutdown",
    "ssh",
    "start",
    "stop",
    "su",
    "sudo",
    "system-view",
    "tclsh",
    "tech",
    "tech-support",
    "tee",
    "telnet",
    "terminal",
    "test",
    "tftp",
    "traceroute",
    "undebug",
    "undo",
    "uninstall",
    "unset",
    "update",
    "upgrade",
    "wr",
    "write",
];

/// The files `cat` may read: small, read-only status files that say nothing secret.
const READABLE_FILES: &[&str] = &[
    "/proc/loadavg",
    "/proc/uptime",
    "/proc/meminfo",
    "/proc/cpuinfo",
    "/proc/stat",
    "/proc/version",
    "/proc/net/dev",
    "/proc/mounts",
    "/proc/swaps",
    "/proc/diskstats",
    "/proc/pressure/cpu",
    "/proc/pressure/io",
    "/proc/pressure/memory",
    "/etc/os-release",
    "/usr/lib/os-release",
    "/etc/debian_version",
    "/etc/redhat-release",
    "/etc/version",
    "/etc/board.info",
];

/// Checks that `cmd` is a read-only command a check may run; the error is a sentence for the
/// user. The runner checks every command again right before it runs it.
pub fn validate_command(cmd: &str) -> Result<(), String> {
    if cmd.trim().is_empty() {
        return Err(tr("The command is empty.").to_owned());
    }
    if cmd.len() > MAX_COMMAND_BYTES {
        return Err(fill(
            tr("The command is longer than {count} characters."),
            &[("count", &MAX_COMMAND_BYTES.to_string())],
        ));
    }
    if let Some(bad) = cmd.chars().find(|c| !allowed_char(*c)) {
        return Err(if bad.is_ascii_graphic() {
            fill(
                tr("The command must not contain “{char}”."),
                &[("char", &bad.to_string())],
            )
        } else {
            tr("The command must contain only letters, digits, spaces and - _ . / : , = +.")
                .to_owned()
        });
    }
    let words: Vec<&str> = cmd.split(' ').filter(|word| !word.is_empty()).collect();
    if words.len() > MAX_WORDS || words.iter().any(|word| word.len() > MAX_WORD_BYTES) {
        return Err(tr("The command has too many or too long words.").to_owned());
    }
    if let Some(word) = words.iter().find(|word| forbidden(word)) {
        return Err(fill(
            tr("The command must not contain the word “{word}”."),
            &[("word", word)],
        ));
    }
    let (verb, args) = words.split_first().expect("not empty");
    let ok = match *verb {
        "show" | "display" => network_args(args),
        VYATTA_WRAPPER => args.first() == Some(&"show") && network_args(&args[1..]),
        "cat" => {
            !args.is_empty() && args.len() <= 4 && args.iter().all(|a| READABLE_FILES.contains(a))
        }
        "systemctl" => args.iter().all(|a| {
            [
                "--failed",
                "--no-legend",
                "--plain",
                "--no-pager",
                "--full",
                "--all",
                "--quiet",
                "--state=failed",
                "--type=service",
                "list-units",
                "is-system-running",
            ]
            .contains(a)
        }),
        "df" => df_args(args),
        "uptime" => only(args, &["-p", "-s", "--pretty", "--since"]),
        "uname" => only(args, &["-a", "-s", "-r", "-v", "-m", "-o", "-n"]),
        "who" => !args.is_empty() && only(args, &["-b", "-r"]),
        "nproc" => only(args, &["--all"]),
        "free" => only(args, &["-b", "-k", "-m", "-g", "-h", "-w", "-t"]),
        "apt" => args == ["list", "--upgradable"],
        "dnf" | "yum" => {
            args.iter().any(|a| matches!(*a, "-C" | "--cacheonly"))
                && args
                    .iter()
                    .any(|a| matches!(*a, "check-update" | "list" | "updateinfo"))
                && only(
                    args,
                    &[
                        "-C",
                        "--cacheonly",
                        "-q",
                        "--quiet",
                        "check-update",
                        "list",
                        "--upgrades",
                        "updates",
                        "updateinfo",
                        "--security",
                    ],
                )
        }
        "pacman" => args == ["-Qu"],
        "ip" => ip_args(args),
        _ => {
            return Err(tr(
                "Only read-only commands are allowed: show, display, cat of status files, \
                 systemctl --failed, df, uptime, uname, who -b, nproc, free, ip … show and the \
                 package lists that read the local cache.",
            )
            .to_owned())
        }
    };
    if ok {
        Ok(())
    } else {
        Err(fill(
            tr("These arguments of “{verb}” are not allowed in a check."),
            &[("verb", verb)],
        ))
    }
}

/// The words a `show` or `display` command may use: what the status of interfaces, the system
/// and the protocols needs, nothing that shows the configuration or secrets, writes a file,
/// runs diagnostics or reaches out to the network. A full list, not prefixes: the CLIs accept
/// abbreviations, so `show tec` would be `show tech-support`.
const NETWORK_WORDS: &[&str] = &[
    "address-table",
    "alarms",
    "arp",
    "associations",
    "bgp",
    "brief",
    "cdp",
    "chassis",
    "clock",
    "counters",
    "cpu",
    "cpu-usage",
    "description",
    "detail",
    "environment",
    "errors",
    "etherchannel",
    "extensive",
    "fan",
    "hardware",
    "interface",
    "interfaces",
    "inventory",
    "ip",
    "ipv6",
    "lacp",
    "link-aggregation",
    "lldp",
    "mac",
    "memory",
    "module",
    "neighbor",
    "neighbors",
    "ntp",
    "ospf",
    "port-channel",
    "power",
    "processes",
    "redundancy",
    "resource-utilization",
    "route",
    "spanning-tree",
    "stack",
    "statistics",
    "status",
    "summary",
    "system",
    "temperature",
    "terse",
    "transceiver",
    "trunk",
    "uptime",
    "version",
    "vlan",
];

/// Whether `word` is an interface name (`ge-0/0/1`, `Eth1/1`, `1/1/1`, `XGE1/0/2`,
/// `Ten-GigabitEthernet1/0/1`, `ae0`, `port-channel10`, `ge-0/0/0.0`, `et-0/0/1:2`).
fn interface_name(word: &str) -> bool {
    let rest = word.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '-');
    let letters = &word[..word.len() - rest.len()];
    !rest.is_empty()
        && !rest.contains("..")
        && !letters.starts_with('-')
        && letters.len() <= 24
        && rest.starts_with(|c: char| c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '/' | ':' | '.'))
}

/// The arguments of `show` or `display`: words from [`NETWORK_WORDS`], and interface names
/// right after `interface` or `interfaces`.
fn network_args(args: &[&str]) -> bool {
    !args.is_empty()
        && args.iter().enumerate().all(|(index, word)| {
            NETWORK_WORDS.contains(word)
                || (index > 0
                    && matches!(args[index - 1], "interface" | "interfaces")
                    && interface_name(word))
        })
}

fn allowed_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '/' | ':' | ',' | '=' | '+')
}

fn forbidden(word: &str) -> bool {
    FORBIDDEN_WORDS
        .iter()
        .any(|bad| bad.eq_ignore_ascii_case(word))
}

/// Whether every argument is one of `allowed`.
fn only(args: &[&str], allowed: &[&str]) -> bool {
    args.iter().all(|a| allowed.contains(a))
}

/// `df` with output options and file system types to leave out or show (no paths).
fn df_args(args: &[&str]) -> bool {
    let fs_type = |word: &str| {
        word.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.')
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match *arg {
            "-P" | "-h" | "-k" | "-l" | "-T" | "-i" | "--local" | "--portability"
            | "--print-type" => {}
            "-x" | "-t" => {
                if !rest.next().is_some_and(|word| fs_type(word)) {
                    return false;
                }
            }
            other => {
                let Some(value) = other
                    .strip_prefix("--exclude-type=")
                    .or_else(|| other.strip_prefix("--type="))
                else {
                    return false;
                };
                if !fs_type(value) {
                    return false;
                }
            }
        }
    }
    true
}

/// An interface name, an address or a prefix after `ip … show`: letters, digits and `. - _ : /`
/// only, starting with a letter, a digit or `:` (`::1`), and no `..`. The login shell of the
/// remote side sees the word too, and a word such as `=ls` (zsh) or `+x` is no name.
fn ip_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphanumeric() || c == ':')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '/'))
        && !word.contains("..")
}

/// `ip [-o|-s|-br|-d|-4|-6] link|addr|route|neigh [show|list [[dev] NAME]]`.
fn ip_args(args: &[&str]) -> bool {
    let mut rest = args
        .iter()
        .skip_while(|a| matches!(**a, "-o" | "-s" | "-br" | "-brief" | "-d" | "-4" | "-6"));
    if !rest
        .next()
        .is_some_and(|object| matches!(*object, "link" | "addr" | "address" | "route" | "neigh"))
    {
        return false;
    }
    let tail: Vec<&&str> = rest.collect();
    match tail.as_slice() {
        [] => true,
        [show, more @ ..] if matches!(**show, "show" | "list") => match more {
            [] => true,
            [name] => ip_name(name),
            [dev, name] => **dev == "dev" && ip_name(name),
            _ => false,
        },
        _ => false,
    }
}
