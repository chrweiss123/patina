// SPDX-License-Identifier: GPL-3.0-or-later
//! The allow rule of triage commands: a command passes only when its program is one of the
//! known read-only programs below and every argument has one of the shapes that program only
//! reads with. Anything else is refused, also programs nobody thought of.
//!
//! The words come from [`super::check_command`], which has already refused shell characters,
//! `VAR=value`, misplaced file patterns and `sudo` with options. Here:
//!
//! - The program is a bare name or one of the system folders `/usr/bin/`, `/bin/`,
//!   `/usr/sbin/`, `/sbin/` followed by that name: never `./ps` or `/tmp/x/cat`, a program
//!   of somebody's choosing under a known name.
//! - Options: per program, the short letters without a value (clusters such as `-la` too),
//!   the short letters that take a value (attached or as the next word), the long options
//!   with and without a value. `--` is refused (it would let a later word start with `-`).
//!   No option that writes a file, follows forever, runs a program or reaches another host.
//! - Operands: none, plain names (users, units, process ids), paths whose contents are not
//!   read (`ls`, `stat`, `find`), or paths whose contents are read ([`content_path`]): only
//!   from `/` or `~/`, never `..`, never under `/dev`, and no `/proc` or `/sys` file that
//!   changes something when it is read (`/proc/kmsg` and `trace_pipe` take the messages
//!   away from the system's own logger) or that leads elsewhere (`/proc/<pid>/root`, `cwd`,
//!   `fd`, `map_files`). Opening a device can act on it: `/dev/watchdog` arms the watchdog.
//! - Programs with a grammar of their own (`systemctl`, `journalctl`, `ip`, `find`,
//!   `iptables`, `nft`, `crontab`, `date`, `grep`, `getent`, `rpm`, `dpkg`, `smartctl`, …)
//!   have their own small checks.

use super::Refusal;

/// The folders a program may be named from.
const SYSTEM_FOLDERS: &[&str] = &["/usr/bin/", "/bin/", "/usr/sbin/", "/sbin/"];

/// What the operands (the words that are no option) of a program may be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operands {
    None,
    /// Plain names (users, units, ids, filter words): no `/`, never starting with `-`.
    Names(usize),
    /// Paths that are looked at but whose contents are not read.
    Listed(usize),
    /// Paths whose contents are read: see [`content_path`]. At least one.
    Content(usize),
}

/// The options and operands one program may have.
struct Spec {
    /// Short options without a value (alone or in clusters).
    flags: &'static str,
    /// Short options that take a value (attached or the next word).
    valued: &'static str,
    /// Long options without a value.
    long: &'static [&'static str],
    /// Long options with a value (`--name=value` or `--name value`).
    long_valued: &'static [&'static str],
    /// A count such as `-20` (`head -20`, `last -20`).
    digits: bool,
    operands: Operands,
}

const fn spec(flags: &'static str, operands: Operands) -> Spec {
    Spec {
        flags,
        valued: "",
        long: &[],
        long_valued: &[],
        digits: false,
        operands,
    }
}

/// The programs with a [`Spec`]: they only read, whatever of their allowed options are used.
fn simple(name: &str) -> Option<Spec> {
    use Operands::*;
    Some(match name {
        "whoami" | "lsmod" | "getenforce" | "tty" | "arch" => spec("", None),
        "uptime" => Spec {
            long: &["--pretty", "--since"],
            ..spec("ps", None)
        },
        // An operand would set the name.
        "hostname" => Spec {
            long: &[
                "--fqdn",
                "--long",
                "--short",
                "--domain",
                "--ip-address",
                "--all-ip-addresses",
                "--all-fqdns",
                "--alias",
            ],
            ..spec("fsdiIAa", None)
        },
        "id" => Spec {
            long: &[
                "--group",
                "--groups",
                "--name",
                "--real",
                "--user",
                "--zero",
                "--context",
            ],
            ..spec("gGnruzZa", Names(1))
        },
        "groups" | "users" => spec("", Names(4)),
        "who" => Spec {
            long: &[
                "--all",
                "--boot",
                "--dead",
                "--heading",
                "--login",
                "--process",
                "--count",
                "--runlevel",
                "--short",
                "--time",
                "--users",
                "--ips",
                "--lookup",
            ],
            ..spec("abdHlmpqrstTuw", Names(2))
        },
        "w" => Spec {
            long: &[
                "--no-header",
                "--ip-addr",
                "--short",
                "--from",
                "--old-style",
            ],
            ..spec("hiusfo", Names(1))
        },
        // `-f FILE` would read any file (a device file too).
        "last" | "lastb" => Spec {
            valued: "ntsp",
            long: &[
                "--fulltimes",
                "--dns",
                "--ip",
                "--nohostname",
                "--system",
                "--fullnames",
            ],
            long_valued: &[
                "--limit",
                "--since",
                "--until",
                "--present",
                "--time-format",
            ],
            digits: true,
            ..spec("adFiRwx", Names(8))
        },
        // `-C` clears and `-S` sets the records.
        "lastlog" => Spec {
            valued: "ubt",
            long_valued: &["--user", "--before", "--time"],
            ..spec("", None)
        },
        "uname" => Spec {
            long: &[
                "--all",
                "--kernel-name",
                "--nodename",
                "--kernel-release",
                "--kernel-version",
                "--machine",
                "--processor",
                "--hardware-platform",
                "--operating-system",
            ],
            ..spec("asnrvmpio", None)
        },
        "pstree" => spec("aAcglnpsStuUZ", Names(1)),
        // `-s` repeats forever.
        "free" => Spec {
            long: &[
                "--bytes", "--kibi", "--mebi", "--gibi", "--human", "--wide", "--total", "--si",
                "--lohi",
            ],
            ..spec("bkmghwtlv", None)
        },
        "df" => Spec {
            valued: "tx",
            long: &[
                "--all",
                "--human-readable",
                "--si",
                "--inodes",
                "--local",
                "--portability",
                "--print-type",
                "--total",
            ],
            long_valued: &["--type", "--exclude-type", "--output"],
            ..spec("ahHiklPTv", Listed(8))
        },
        "du" => Spec {
            valued: "d",
            long: &[
                "--all",
                "--apparent-size",
                "--bytes",
                "--total",
                "--human-readable",
                "--summarize",
                "--one-file-system",
                "--si",
            ],
            long_valued: &["--max-depth"],
            ..spec("abchkmsSx", Listed(8))
        },
        "lsblk" => Spec {
            valued: "ox",
            long: &[
                "--all",
                "--bytes",
                "--nodeps",
                "--discard",
                "--fs",
                "--json",
                "--list",
                "--noheadings",
                "--pairs",
                "--paths",
                "--raw",
                "--scsi",
                "--topology",
                "--perms",
            ],
            long_valued: &["--output", "--sort"],
            ..spec("abdDfJlnPprStm", Listed(4))
        },
        // `-p` polls and `-w` waits.
        "findmnt" => Spec {
            valued: "tSTo",
            long: &[
                "--all",
                "--ascii",
                "--canonicalize",
                "--df",
                "--first-only",
                "--list",
                "--noheadings",
                "--raw",
                "--submounts",
                "--uniq",
                "--json",
                "--kernel",
            ],
            long_valued: &["--types", "--source", "--target", "--output"],
            ..spec("AabDflnrsuUkJ", Listed(2))
        },
        "lscpu" => spec("aebcxyJ", None),
        // `-D FILE` opens a device file.
        "lsusb" => Spec {
            valued: "sd",
            ..spec("vt", None)
        },
        // `-q`/`-Q` ask a DNS server, `-x` reads configuration space.
        "lspci" => Spec {
            valued: "sd",
            ..spec("vkntDPm", None)
        },
        // `-c` repeats forever.
        "netstat" => Spec {
            long: &[
                "--tcp",
                "--udp",
                "--listening",
                "--program",
                "--numeric",
                "--all",
                "--extended",
                "--route",
                "--interfaces",
                "--statistics",
                "--wide",
                "--groups",
                "--verbose",
                "--unix",
                "--raw",
            ],
            ..spec("atuwxlpnerisogvW46", None)
        },
        // `-K` closes sockets, `-D FILE` writes, `-E` follows forever; the operands are a
        // filter (`state established`, `sport = :22`).
        "ss" => Spec {
            valued: "fA",
            long: &[
                "--numeric",
                "--resolve",
                "--all",
                "--listening",
                "--options",
                "--extended",
                "--memory",
                "--processes",
                "--info",
                "--summary",
                "--tcp",
                "--udp",
                "--unix",
                "--raw",
                "--ipv4",
                "--ipv6",
                "--packet",
                "--no-header",
                "--oneline",
                "--threads",
            ],
            long_valued: &["--family", "--query"],
            ..spec("hHOnraloempiTsZzb460tudwxSM", Names(12))
        },
        // `-b` takes an optional boot (`-b -1`); `-f` follows forever; the operands are
        // matches (`_COMM=sshd`) or a program's path.
        "journalctl" => Spec {
            valued: "nupStUoFtDM",
            long: &[
                "--no-pager",
                "--no-hostname",
                "--utc",
                "--reverse",
                "--quiet",
                "--merge",
                "--dmesg",
                "--list-boots",
                "--catalog",
                "--all",
                "--full",
                "--no-full",
                "--boot",
                "--system",
                "--user",
                "--disk-usage",
                "--fields",
            ],
            long_valued: &[
                "--lines",
                "--unit",
                "--user-unit",
                "--priority",
                "--since",
                "--until",
                "--output",
                "--identifier",
                "--boot",
                "--field",
                "--facility",
                "--directory",
                "--cursor",
                "--after-cursor",
                "--output-fields",
                "--namespace",
            ],
            digits: true,
            ..spec("bkrqxmNa", Names(8))
        },
        // `-c`/`-C` clear the buffer, `-D`/`-E`/`-n` switch the console, `-w` follows,
        // `-H` starts a pager.
        "dmesg" => Spec {
            valued: "lfs",
            long: &[
                "--ctime",
                "--decode",
                "--kernel",
                "--userspace",
                "--raw",
                "--notime",
                "--show-delta",
                "--nopager",
                "--reltime",
            ],
            long_valued: &[
                "--level",
                "--facility",
                "--time-format",
                "--since",
                "--until",
                "--color",
            ],
            ..spec("Txkutrd", None)
        },
        "stat" => Spec {
            valued: "c",
            long: &["--dereference", "--file-system", "--terse"],
            long_valued: &["--format", "--printf"],
            ..spec("Lft", Listed(8))
        },
        "cat" => Spec {
            long: &[
                "--show-all",
                "--number-nonblank",
                "--show-ends",
                "--number",
                "--squeeze-blank",
                "--show-tabs",
                "--show-nonprinting",
            ],
            ..spec("AbeEnstTuv", Content(8))
        },
        "head" => Spec {
            valued: "nc",
            long: &["--quiet", "--silent", "--verbose", "--zero-terminated"],
            long_valued: &["--lines", "--bytes"],
            digits: true,
            ..spec("qvz", Content(8))
        },
        // `-f`/`-F`/`--follow` never end.
        "tail" => Spec {
            valued: "nc",
            long: &["--quiet", "--silent", "--verbose", "--zero-terminated"],
            long_valued: &["--lines", "--bytes"],
            digits: true,
            ..spec("qvz", Content(8))
        },
        "wc" => Spec {
            long: &[
                "--bytes",
                "--chars",
                "--lines",
                "--words",
                "--max-line-length",
            ],
            ..spec("clmwL", Content(8))
        },
        // `-c` would read the files a list names.
        "md5sum" | "sha1sum" | "sha224sum" | "sha256sum" | "sha384sum" | "sha512sum" | "b2sum"
        | "cksum" => Spec {
            long: &["--binary", "--text", "--tag", "--zero"],
            ..spec("btz", Content(8))
        },
        "strings" => Spec {
            valued: "nte",
            long: &["--all"],
            ..spec("afdw", Content(8))
        },
        // `-s` reads device files, `-C` compiles a magic file into the working folder.
        "file" => Spec {
            long: &[
                "--brief",
                "--dereference",
                "--no-dereference",
                "--mime",
                "--keep-going",
            ],
            ..spec("bLhikNpzZ0", Content(8))
        },
        // `-R` would open every file below, device files too.
        "lsattr" => spec("Vadlpv", Content(8)),
        "getfacl" => Spec {
            long: &[
                "--access",
                "--default",
                "--omit-header",
                "--all-effective",
                "--no-effective",
                "--skip-base",
                "--recursive",
                "--logical",
                "--physical",
                "--tabular",
                "--numeric",
                "--absolute-names",
            ],
            ..spec("adcesERLPtnp", Listed(8))
        },
        "namei" => spec("xmolnv", Listed(8)),
        "readlink" => spec("fenmqsvz", Listed(8)),
        "realpath" => spec("eLmPqsz", Listed(8)),
        "printenv" => spec("0", Names(8)),
        "sestatus" => spec("vb", None),
        "aa-status" => Spec {
            long: &[
                "--enabled",
                "--profiled",
                "--enforced",
                "--complaining",
                "--verbose",
                "--json",
            ],
            ..spec("", None)
        },
        // Two numbers: a delay and a count.
        "vmstat" => Spec {
            valued: "S",
            long: &[
                "--active",
                "--forks",
                "--slabs",
                "--stats",
                "--disk",
                "--timestamp",
                "--wide",
            ],
            ..spec("afmsdDtw", Names(2))
        },
        "lsns" | "lsipc" => Spec {
            valued: "ot",
            long: &["--json", "--list", "--noheadings", "--raw"],
            long_valued: &["--output", "--type"],
            ..spec("Jlnrup", Names(1))
        },
        _ => return Option::None,
    })
}

/// `systemctl` subcommands that only read.
const SYSTEMCTL_READS: &[&str] = &[
    "status",
    "show",
    "cat",
    "list-units",
    "list-unit-files",
    "list-timers",
    "list-sockets",
    "list-dependencies",
    "list-jobs",
    "list-machines",
    "is-active",
    "is-enabled",
    "is-failed",
    "is-system-running",
];

/// Whether the program `name` may run with `args`.
pub(super) fn check(first: &str, args: &[&str]) -> Result<(), Refusal> {
    let name = program(first).ok_or_else(|| Refusal::Unknown(first.to_owned()))?;
    let arg = |word: &str| Refusal::Argument(name.to_owned(), word.to_owned());
    match name {
        "ls" => ls(args).map_err(arg),
        "ps" => ps(args).map_err(arg),
        "date" => date(args).map_err(arg),
        "crontab" => crontab(args).map_err(arg),
        "systemctl" => systemctl(args).map_err(arg),
        "loginctl" => loginctl(args).map_err(arg),
        "hostnamectl" | "timedatectl" | "localectl" => status_ctl(args).map_err(arg),
        "resolvectl" => resolvectl(args).map_err(arg),
        "ip" => ip(args).map_err(arg),
        "iptables" | "ip6tables" | "iptables-legacy" | "ip6tables-legacy" | "iptables-nft"
        | "ip6tables-nft" => iptables(args).map_err(arg),
        "nft" => nft(args).map_err(arg),
        "find" => find(args),
        "grep" | "egrep" | "fgrep" => grep(args),
        "getent" => getent(args).map_err(arg),
        "lsof" => lsof(args),
        "rpm" => rpm(args).map_err(arg),
        "dpkg" | "dpkg-query" => dpkg(args).map_err(arg),
        "smartctl" => smartctl(args).map_err(arg),
        _ => {
            let spec = simple(name).ok_or_else(|| Refusal::Unknown(name.to_owned()))?;
            with_spec(name, &spec, args)
        }
    }?;
    // `vmstat DELAY` without a count never ends.
    if name == "vmstat" && args.iter().filter(|word| !word.starts_with('-')).count() == 1 {
        return Err(Refusal::Argument(name.to_owned(), String::new()));
    }
    // A pager would wait for a key until the command's time is up.
    if PAGED.contains(&name) && !args.contains(&"--no-pager") {
        return Err(Refusal::Pager(name.to_owned()));
    }
    Ok(())
}

/// The programs that start a pager unless told not to: `--no-pager` is required.
const PAGED: &[&str] = &["systemctl", "journalctl", "loginctl"];

/// The program's name: a bare name, or one from the system folders. `None` for any other
/// path (`./ps`, `/tmp/x/cat`, `~/bin/ls`).
fn program(word: &str) -> Option<&str> {
    if !word.contains('/') {
        return Some(word);
    }
    SYSTEM_FOLDERS
        .iter()
        .find_map(|folder| word.strip_prefix(folder))
        .filter(|name| !name.is_empty() && !name.contains('/'))
}

/// A value of an option: a plain word, not an option itself.
fn value_ok(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('-') && value.len() <= 128
}

/// A plain name: no path, no option.
fn name_ok(word: &str) -> bool {
    value_ok(word) && !word.contains('/') && !word.starts_with('~')
}

/// A path that is looked at, not read: never an option, `~` only as `~/`.
fn listed_ok(word: &str) -> bool {
    value_ok(word) && (!word.starts_with('~') || word == "~" || word.starts_with("~/"))
}

/// `/proc` and `/sys` entries that lead elsewhere (or, `kcore`, never end).
const PROC_LINKS: &[&str] = &["root", "cwd", "fd", "map_files", "exe", "kcore"];

/// Whether the contents of `word` may be read: from `/` or `~/`, no `..`, not under
/// `/dev`; under `/proc` and `/sys` no file pattern, no link into another root or file
/// table and none of the files whose reading takes messages away from the system's logger.
pub(super) fn content_path(word: &str) -> bool {
    let rest = if let Some(rest) = word.strip_prefix("~/") {
        rest
    } else if let Some(rest) = word.strip_prefix('/') {
        rest
    } else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    if parts.iter().any(|part| *part == ".." || *part == ".") {
        return false;
    }
    if word.starts_with("~/") {
        return true;
    }
    let pattern = |part: &str| part.contains(['*', '?', '[']);
    let Some(top) = parts.first() else {
        return false;
    };
    // The first folder decides where the path leads: it must be written out.
    if pattern(top) || *top == "dev" {
        return false;
    }
    if matches!(*top, "proc" | "sys") {
        if word.contains(['*', '?', '[']) {
            return false;
        }
        if parts
            .iter()
            .any(|part| PROC_LINKS.contains(part) || *part == "kmsg" || part.contains("trace_pipe"))
        {
            return false;
        }
    }
    true
}

/// Checks `args` against `spec`.
fn with_spec(name: &str, spec: &Spec, args: &[&str]) -> Result<(), Refusal> {
    let operands = options(name, spec, args)?;
    operands_ok(name, spec.operands, &operands)
}

/// Checks the options of `args` against `spec`; the operands, in order.
fn options<'a>(name: &str, spec: &Spec, args: &[&'a str]) -> Result<Vec<&'a str>, Refusal> {
    let arg = |word: &str| Refusal::Argument(name.to_owned(), word.to_owned());
    let mut operands = Vec::new();
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        if *word == "--" || *word == "-" {
            return Err(arg(word));
        }
        if let Some(long) = word.strip_prefix("--") {
            let (option, value) = match long.split_once('=') {
                Some((option, value)) => (option, Some(value)),
                None => (long, None),
            };
            let option = format!("--{option}");
            if value.is_none() && spec.long.contains(&option.as_str()) {
                continue;
            }
            if !spec.long_valued.contains(&option.as_str()) {
                return Err(arg(word));
            }
            let value = match value {
                Some(value) => value,
                None => rest.next().copied().unwrap_or_default(),
            };
            if !value_ok(value) {
                return Err(arg(word));
            }
            continue;
        }
        if let Some(cluster) = word.strip_prefix('-') {
            if spec.digits && cluster.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            for (at, c) in cluster.char_indices() {
                if spec.flags.contains(c) {
                    continue;
                }
                if !spec.valued.contains(c) {
                    return Err(arg(word));
                }
                let attached = &cluster[at + c.len_utf8()..];
                let value = if attached.is_empty() {
                    rest.next().copied().unwrap_or_default()
                } else {
                    attached
                };
                if !value_ok(value) {
                    return Err(arg(word));
                }
                break;
            }
            continue;
        }
        operands.push(*word);
    }
    Ok(operands)
}

fn operands_ok(name: &str, kind: Operands, operands: &[&str]) -> Result<(), Refusal> {
    let arg = |word: &str| Refusal::Argument(name.to_owned(), word.to_owned());
    let (max, check): (usize, fn(&str) -> bool) = match kind {
        Operands::None => (0, |_| false),
        Operands::Names(max) => (max, name_ok),
        Operands::Listed(max) => (max, listed_ok),
        Operands::Content(max) => {
            if operands.is_empty() {
                // It would read what is typed into the pane.
                return Err(Refusal::Argument(name.to_owned(), String::new()));
            }
            (max, |word| value_ok(word) && content_path(word))
        }
    };
    if let Some(word) = operands.get(max) {
        return Err(arg(word));
    }
    match operands.iter().find(|word| !check(word)) {
        Some(word) if matches!(kind, Operands::Content(_)) && value_ok(word) => {
            Err(Refusal::Path(word.to_string()))
        }
        Some(word) => Err(arg(word)),
        None => Ok(()),
    }
}

/// `ls`: any of its options (none writes or runs anything), paths.
fn ls<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    for word in args {
        let ok = if let Some(long) = word.strip_prefix("--") {
            !long.is_empty()
                && long.split('=').next().is_some_and(|option| {
                    option.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                })
        } else if let Some(cluster) = word.strip_prefix('-') {
            !cluster.is_empty() && cluster.bytes().all(|b| b.is_ascii_alphanumeric())
        } else {
            listed_ok(word)
        };
        if !ok {
            return Err(word);
        }
    }
    Ok(())
}

/// `ps`: its options in any of its three styles (`auxf`, `-ef`, `-o pid,cmd`): none writes
/// or runs anything.
fn ps<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let ok = |word: &&&str| {
        word.len() <= 128
            && word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b',' | b'=' | b':' | b'_'))
            && **word != "--"
    };
    match args.iter().find(|word| !ok(word)) {
        Some(word) => Err(word),
        None => Ok(()),
    }
}

/// `date`: showing only (`-s`/`--set` set the clock, `-f` reads a file of dates).
fn date<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut rest = args.iter();
    let mut format = false;
    while let Some(word) = rest.next() {
        let ok = match *word {
            "-u" | "--utc" | "--universal" | "-R" | "--rfc-email" | "-I" | "--iso-8601" => true,
            "-d" => rest.next().is_some_and(|value| value_ok(value)),
            _ if word.starts_with("-I") => {
                matches!(&word[2..], "date" | "hours" | "minutes" | "seconds" | "ns")
            }
            _ if word.starts_with("--iso-8601=") || word.starts_with("--rfc-3339=") => true,
            _ if word.starts_with("--date=") => value_ok(&word[7..]),
            _ if word.starts_with('+') => !std::mem::replace(&mut format, true),
            _ => false,
        };
        if !ok {
            return Err(word);
        }
    }
    Ok(())
}

/// `crontab -l` or `crontab -u USER -l`.
fn crontab<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut rest = args.iter();
    let mut listed = false;
    while let Some(word) = rest.next() {
        match *word {
            "-l" => listed = true,
            "-u" => match rest.next() {
                Some(user) if name_ok(user) => {}
                Some(user) => return Err(user),
                None => return Err(word),
            },
            _ => return Err(word),
        }
    }
    if listed {
        Ok(())
    } else {
        Err("")
    }
}

/// Options of the systemd tools that are fine everywhere.
fn systemd_option(word: &str) -> bool {
    matches!(
        word,
        "--no-pager"
            | "--no-legend"
            | "--plain"
            | "--full"
            | "-l"
            | "--all"
            | "-a"
            | "--quiet"
            | "-q"
            | "--no-ask-password"
            | "--value"
            | "--failed"
            | "--user"
            | "--system"
            | "--static"
            | "--transient"
            | "--pretty"
    ) || [
        "--state=",
        "--type=",
        "--property=",
        "--lines=",
        "--output=",
    ]
    .iter()
    .any(|prefix| word.strip_prefix(prefix).is_some_and(value_ok))
}

/// `systemctl` listing and showing units (never another host: `-H`, `--host`, `-M`).
fn systemctl<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut verb = None;
    for word in args {
        if systemd_option(word) {
            continue;
        }
        if word.starts_with('-') {
            return Err(word);
        }
        match verb {
            None if SYSTEMCTL_READS.contains(word) => verb = Some(*word),
            Some(_) if name_ok(word) => {}
            _ => return Err(word),
        }
    }
    Ok(())
}

/// `loginctl` listing and showing sessions, users and seats.
fn loginctl<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut verb = None;
    for word in args {
        if systemd_option(word) {
            continue;
        }
        if word.starts_with('-') {
            return Err(word);
        }
        let reads = |word: &str| {
            word.starts_with("list-")
                || word.starts_with("show-")
                || matches!(word, "user-status" | "session-status" | "seat-status")
        };
        match verb {
            None if reads(word) => verb = Some(*word),
            Some(_) if name_ok(word) => {}
            _ => return Err(word),
        }
    }
    Ok(())
}

/// `hostnamectl`, `timedatectl`, `localectl`: `status` or `show` (or nothing).
fn status_ctl<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut verb = false;
    for word in args {
        if systemd_option(word) {
            continue;
        }
        if verb || !matches!(*word, "status" | "show") {
            return Err(word);
        }
        verb = true;
    }
    Ok(())
}

/// `resolvectl status|statistics|dns|domain [LINK]` (with a server or domain they set; a
/// query would ask a DNS server).
fn resolvectl<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let words: Vec<&str> = args
        .iter()
        .copied()
        .filter(|word| *word != "--no-pager")
        .collect();
    match words.as_slice() {
        [] => Ok(()),
        [verb, rest @ ..] if matches!(*verb, "status" | "statistics" | "dns" | "domain") => {
            match rest {
                [] => Ok(()),
                [link] if name_ok(link) => Ok(()),
                [link, extra, ..] if name_ok(link) => Err(extra),
                [word, ..] => Err(word),
            }
        }
        [word, ..] => Err(word),
    }
}

/// `ip [OPTIONS] OBJECT [show|list [SELECTORS]]` for the objects that only show.
fn ip<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut rest = args.iter().peekable();
    while let Some(word) = rest.peek() {
        let option = word
            .strip_prefix('-')
            .map(|o| o.strip_prefix('-').unwrap_or(o));
        match option {
            Some(
                "4" | "6" | "s" | "stats" | "statistics" | "d" | "details" | "o" | "oneline" | "br"
                | "brief" | "j" | "json" | "p" | "pretty" | "h" | "human" | "c" | "color=never",
            ) => {
                rest.next();
            }
            Some("f" | "family") => {
                rest.next();
                match rest.next() {
                    Some(&("inet" | "inet6" | "link")) => {}
                    Some(word) => return Err(word),
                    None => return Err(""),
                }
            }
            Some(_) => return Err(word),
            None => break,
        }
    }
    let Some(object) = rest.next() else {
        return Err("");
    };
    if !matches!(
        *object,
        "link"
            | "l"
            | "addr"
            | "address"
            | "a"
            | "route"
            | "r"
            | "ro"
            | "neigh"
            | "neighbour"
            | "neighbor"
            | "n"
            | "rule"
            | "ru"
            | "maddr"
            | "m"
            | "netns"
            | "tunnel"
            | "netconf"
    ) {
        return Err(object);
    }
    let tail: Vec<&str> = rest.copied().collect();
    match tail.as_slice() {
        [] => Ok(()),
        [verb, selectors @ ..] if matches!(*verb, "show" | "list" | "ls" | "lst") => {
            if *object == "netns" && !selectors.is_empty() {
                return Err(selectors[0]);
            }
            if selectors.len() > 6 {
                return Err(selectors[6]);
            }
            match selectors
                .iter()
                .find(|word| !name_ok(word) && !address(word))
            {
                Some(word) => Err(word),
                None => Ok(()),
            }
        }
        [word, ..] => Err(word),
    }
}

/// An address or prefix (`192.0.2.0/24`, `2001:db8::/32`).
fn address(word: &str) -> bool {
    word.len() <= 64
        && word
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b':' | b'/'))
        && word.bytes().any(|b| b.is_ascii_digit())
}

/// `iptables -L`/`-S` with the options that only change how the list looks.
fn iptables<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut listed = false;
    let mut rest = args.iter();
    let mut names = 0;
    while let Some(word) = rest.next() {
        match *word {
            "-L" | "--list" | "-S" | "--list-rules" => listed = true,
            "-nvL" | "-vnL" | "-nL" | "-vL" | "-Ln" | "-Lnv" | "-Lvn" => listed = true,
            "-n" | "--numeric" | "-v" | "--verbose" | "-x" | "--exact" | "--line-numbers"
            | "-nv" | "-vn" => {}
            "-t" | "--table" => match rest.next() {
                Some(&("filter" | "nat" | "mangle" | "raw" | "security")) => {}
                Some(table) => return Err(table),
                None => return Err(word),
            },
            _ if !word.starts_with('-') && name_ok(word) && names < 1 => names += 1,
            _ => return Err(word),
        }
    }
    if listed {
        Ok(())
    } else {
        Err("")
    }
}

/// `nft [-a -n -s -j] list WHAT [FAMILY] [NAME …]` (`-f` would read commands from a file).
fn nft<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut rest = args.iter().skip_while(|word| {
        matches!(
            **word,
            "-a" | "--handle" | "-n" | "--numeric" | "-s" | "--stateless" | "-j" | "--json"
        )
    });
    match rest.next() {
        Some(&"list") => {}
        Some(word) => return Err(word),
        None => return Err(""),
    }
    let what: Vec<&&str> = rest.collect();
    if what.is_empty() || what.len() > 4 {
        return Err("");
    }
    match what.iter().find(|word| !name_ok(word)) {
        Some(word) => Err(word),
        None => Ok(()),
    }
}

/// `find PATHS EXPRESSION` with the tests and the printing actions only (never `-exec`,
/// `-ok`, `-delete`, `-fprint`, `-fls`).
fn find(args: &[&str]) -> Result<(), Refusal> {
    let arg = |word: &str| Refusal::Argument("find".to_owned(), word.to_owned());
    let mut rest = args.iter();
    let mut in_paths = true;
    while let Some(word) = rest.next() {
        if in_paths && matches!(*word, "-L" | "-H" | "-P") {
            continue;
        }
        if !word.starts_with('-') {
            if in_paths && listed_ok(word) {
                continue;
            }
            return Err(arg(word));
        }
        in_paths = false;
        let takes = match *word {
            "-print" | "-print0" | "-ls" | "-xdev" | "-mount" | "-depth" | "-daystart"
            | "-follow" | "-noleaf" | "-prune" | "-quit" | "-true" | "-false" | "-empty"
            | "-executable" | "-readable" | "-writable" | "-nouser" | "-nogroup" | "-o" | "-or"
            | "-a" | "-and" | "-not" => 0,
            "-name" | "-iname" | "-path" | "-ipath" | "-wholename" | "-iwholename" | "-type"
            | "-xtype" | "-mtime" | "-mmin" | "-ctime" | "-cmin" | "-atime" | "-amin"
            | "-newer" | "-anewer" | "-cnewer" | "-newermt" | "-newerct" | "-newerat" | "-perm"
            | "-user" | "-group" | "-uid" | "-gid" | "-size" | "-maxdepth" | "-mindepth"
            | "-links" | "-inum" | "-samefile" | "-regex" | "-iregex" | "-lname" | "-ilname"
            | "-fstype" | "-used" | "-printf" => 1,
            _ => return Err(arg(word)),
        };
        if takes == 1 {
            // Values such as `-2` (`-mtime -2`) and `-4000` (`-perm -4000`) are fine here.
            match rest.next() {
                Some(value) if !value.is_empty() && value.len() <= 128 => {}
                _ => return Err(arg(word)),
            }
        }
    }
    Ok(())
}

/// `grep [OPTIONS] PATTERN FILES`: the pattern first, then the files read (no recursion:
/// `-r` over `/proc` reads `kmsg`; no `-f FILE`; files required, or it reads the pane).
fn grep(args: &[&str]) -> Result<(), Refusal> {
    let spec = Spec {
        valued: "mABC",
        long: &[
            "--ignore-case",
            "--count",
            "--files-with-matches",
            "--files-without-match",
            "--line-number",
            "--invert-match",
            "--word-regexp",
            "--line-regexp",
            "--with-filename",
            "--no-filename",
            "--only-matching",
            "--no-messages",
            "--extended-regexp",
            "--fixed-strings",
            "--text",
        ],
        long_valued: &[
            "--max-count",
            "--after-context",
            "--before-context",
            "--context",
            "--color",
        ],
        ..spec("iEFGHhIlLnosvwxcaqzZ", Operands::Names(1))
    };
    let operands = options("grep", &spec, args)?;
    let Some((pattern, files)) = operands.split_first() else {
        return Err(Refusal::Argument("grep".to_owned(), String::new()));
    };
    if !value_ok(pattern) {
        return Err(Refusal::Argument("grep".to_owned(), pattern.to_string()));
    }
    operands_ok("grep", Operands::Content(8), files)
}

/// `getent DATABASE [KEY …]` for the local databases (a host lookup asks a DNS server).
fn getent<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    match args {
        [db, keys @ ..]
            if matches!(
                *db,
                "passwd" | "group" | "shadow" | "gshadow" | "services" | "protocols"
            ) && keys.len() <= 4 =>
        {
            match keys.iter().find(|key| !name_ok(key)) {
                Some(key) => Err(key),
                None => Ok(()),
            }
        }
        [word, ..] => Err(word),
        [] => Err(""),
    }
}

/// `lsof` with selections and the paths it looks at (no repeat mode `-r`/`+r`).
fn lsof(args: &[&str]) -> Result<(), Refusal> {
    let arg = |word: &str| Refusal::Argument("lsof".to_owned(), word.to_owned());
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        let ok = match *word {
            "-p" | "-u" | "-c" | "-d" | "-g" | "+D" | "+d" => {
                rest.next().is_some_and(|value| listed_ok(value))
            }
            "+L1" | "-i" | "-i4" | "-i6" => true,
            _ if word.starts_with("-i") => word[2..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'@' | b'-')),
            _ if word.starts_with('-') => {
                word.len() > 1 && word[1..].chars().all(|c| "abnNlPRtUwXKV".contains(c))
            }
            // `+r` repeats forever; the other `+` options are not needed.
            _ if word.starts_with('+') => false,
            _ => listed_ok(word),
        };
        if !ok {
            return Err(arg(word));
        }
    }
    Ok(())
}

/// `rpm` queries and verifies (`-qa`, `-qi NAME`, `-qf PATH`, `-Va`).
fn rpm<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut mode = false;
    for word in args {
        let ok = if let Some(letters) = word.strip_prefix("-q") {
            mode = true;
            letters.chars().all(|c| "ailfcdsR".contains(c))
        } else if let Some(letters) = word.strip_prefix("-V") {
            mode = true;
            letters.chars().all(|c| "af".contains(c))
        } else {
            // `-i` alone installs: the query letters only inside the `-q` cluster.
            *word == "--last" || (!word.starts_with('-') && listed_ok(word))
        };
        if !ok {
            return Err(word);
        }
    }
    if mode {
        Ok(())
    } else {
        Err("")
    }
}

/// `dpkg`/`dpkg-query` listing, showing, searching and verifying packages.
fn dpkg<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    match args {
        [mode, rest @ ..]
            if matches!(
                *mode,
                "-l" | "--list"
                    | "-L"
                    | "--listfiles"
                    | "-S"
                    | "--search"
                    | "-s"
                    | "--status"
                    | "-V"
                    | "--verify"
                    | "-W"
                    | "--show"
            ) && rest.len() <= 8 =>
        {
            match rest.iter().find(|word| !listed_ok(word)) {
                Some(word) => Err(word),
                None => Ok(()),
            }
        }
        [word, ..] => Err(word),
        [] => Err(""),
    }
}

/// `smartctl` showing a disk's health (never `-s`, `-t`, `-X`, `-o`, `-S`), only on a disk.
fn smartctl<'a>(args: &[&'a str]) -> Result<(), &'a str> {
    let mut rest = args.iter();
    let mut disk = false;
    while let Some(word) = rest.next() {
        let ok = match *word {
            "-a" | "--all" | "-x" | "--xall" | "-i" | "--info" | "-H" | "--health" | "-A"
            | "--attributes" | "-c" | "--capabilities" => true,
            "-l" | "-d" => rest.next().is_some_and(|value| name_ok(value)),
            _ if word.starts_with("--log=") => name_ok(&word[6..]),
            _ if word.starts_with('-') => false,
            _ => {
                disk = true;
                disk_device(word)
            }
        };
        if !ok {
            return Err(word);
        }
    }
    if disk {
        Ok(())
    } else {
        Err("")
    }
}

/// A disk: `/dev/sdX`, `/dev/hdX`, `/dev/vdX`, `/dev/xvdX`, `/dev/nvmeN…`.
fn disk_device(word: &str) -> bool {
    let Some(name) = word.strip_prefix("/dev/") else {
        return false;
    };
    ["sd", "hd", "vd", "xvd", "nvme"].iter().any(|kind| {
        name.strip_prefix(kind)
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
    })
}
