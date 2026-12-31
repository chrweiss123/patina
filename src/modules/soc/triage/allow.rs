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
//!   without a value and those with one, only as `--name=value` (an optional value is never
//!   taken from the next word by the program). An option's value is never a path or
//!   `@FILE`, and no word starts with `@` (a response file to binutils). `--` is refused (it
//!   would let a later word start with `-`). No option that writes a file, follows forever,
//!   runs a program, loads kernel modules, reaches another host or asks the resolver; tools
//!   that look up every address need `-n`, those that start a pager `--no-pager`.
//! - Operands: none, plain names (users, units, process ids), paths whose contents are not
//!   read (`ls`, `stat`, `find`; never under `/net`, the automounter's hosts), or paths that
//!   are opened or read ([`content_path`]): only from `/` or `~/`, never `.` or `..`, never
//!   under `/dev` (opening `/dev/watchdog` arms the watchdog), a file pattern only in the
//!   last part, and no `/proc` or `/sys` file that changes something when it is read
//!   (`/proc/kmsg` and `trace_pipe` take the messages away from the system's own logger, PCI
//!   configuration space can upset devices) or that leads elsewhere (`/proc/<pid>/root`,
//!   `cwd`, `fd`, `map_files`).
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
    /// Paths that are opened (like [`Operands::Content`]), none needed.
    Opened(usize),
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
        // An operand would set the name; `-f`, `-d`, `-i`, `-a`, `-A` ask the resolver.
        "hostname" => Spec {
            long: &["--short", "--all-ip-addresses"],
            ..spec("sI", None)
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
        "groups" => spec("", Names(4)),
        // An operand would be a utmp file to read (relative to the working folder).
        "users" => spec("", None),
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
            ],
            // One operand is a utmp file to read; `am i` is checked in `check`.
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
            ..spec("aFiRwx", Names(8))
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
            // df opens its operands (to trigger an automount).
            ..spec("ahHiklPTv", Opened(8))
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
        // `-D FILE` and `-v` open device files.
        "lsusb" => Spec {
            valued: "sd",
            ..spec("t", None)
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
                "--ipv4",
                "--ipv6",
                "--no-header",
                "--oneline",
                "--threads",
            ],
            long_valued: &["--family", "--query"],
            // `-r` asks the resolver; `-S`, `-d`, `-w`, `-0`, `-M` would load the kernel
            // modules of their protocols. The filter words are checked in `ss_word`.
            ..spec("hHOnaloempiTsZzb46tux", Listed(12))
        },
        // `-b` takes an optional boot (`-b -1`); `-f` follows forever; the operands are
        // matches (`_COMM=sshd`) or a program's path.
        "journalctl" => Spec {
            valued: "nupStUoFtM",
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
            // `-p` sets the access times back (and so changes the files' ctime), `-z`/`-Z`
            // may run decompressors.
            ..spec("bLhikN0", Content(8))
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
        "lsns" => Spec {
            valued: "otp",
            long: &["--json", "--list", "--noheadings", "--raw"],
            long_valued: &["--output", "--type", "--task"],
            ..spec("Jlnru", Names(1))
        },
        "lsipc" => Spec {
            valued: "o",
            long: &["--json", "--list", "--noheadings", "--raw", "--time"],
            long_valued: &["--output"],
            ..spec("Jlnrtmqsbge", None)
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
    // `@FILE` is a response file to several programs (binutils): read before anything else.
    if let Some(word) = args.iter().find(|word| word.starts_with('@')) {
        return Err(arg(word));
    }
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
    let operands = || {
        simple(name)
            .and_then(|spec| options(name, &spec, args).ok())
            .unwrap_or_default()
    };
    match name {
        // `vmstat DELAY` without a count never ends.
        "vmstat" if operands().len() == 1 => return Err(arg("")),
        // One operand is a utmp file to read, two are `am i`.
        "who" if !matches!(operands().as_slice(), [] | ["am", "i" | "I"]) => {
            return Err(arg(operands().first().copied().unwrap_or_default()))
        }
        // A host name in the filter would be asked from the resolver.
        "ss" => {
            if let Some(word) = operands().into_iter().find(|word| !ss_word(word)) {
                return Err(arg(word));
            }
        }
        // Without numbers the host names of every address are asked from the resolver.
        "netstat" | "lsof" if !numeric(args) => return Err(Refusal::Numeric(name.to_owned())),
        "iptables" | "ip6tables" | "iptables-legacy" | "ip6tables-legacy" | "iptables-nft"
        | "ip6tables-nft"
            if args.iter().any(|word| IPTABLES_LISTS.contains(word)) && !numeric(args) =>
        {
            return Err(Refusal::Numeric(name.to_owned()))
        }
        _ => {}
    }
    // A pager would wait for a key until the command's time is up.
    if PAGED.contains(&name) && !args.contains(&"--no-pager") {
        return Err(Refusal::Pager(name.to_owned()));
    }
    Ok(())
}

/// The programs that start a pager unless told not to: `--no-pager` is required.
const PAGED: &[&str] = &[
    "systemctl",
    "journalctl",
    "loginctl",
    "resolvectl",
    "dpkg",
    "dpkg-query",
];

/// Whether `-n` (also in a cluster of flags) or `--numeric` is among `args` (lsof's `-i…`
/// selections are no cluster).
fn numeric(args: &[&str]) -> bool {
    args.iter().any(|word| {
        *word == "--numeric"
            || (word.starts_with('-')
                && !word.starts_with("--")
                && !word.starts_with("-i")
                && word.contains('n'))
    })
}

/// A word of an `ss` filter: a keyword, a number, an address or prefix (also with a port), or
/// a port (`:22`, `:ssh`); never a host name.
fn ss_word(word: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "state",
        "exclude",
        "all",
        "connected",
        "synchronized",
        "bucket",
        "big",
        "established",
        "syn-sent",
        "syn-recv",
        "fin-wait-1",
        "fin-wait-2",
        "time-wait",
        "closed",
        "close-wait",
        "last-ack",
        "listening",
        "closing",
        "dst",
        "src",
        "dport",
        "sport",
        "and",
        "or",
        "not",
        "eq",
        "neq",
        "ne",
        "gt",
        "lt",
        "ge",
        "le",
        "=",
        "==",
    ];
    let address = |text: &str| {
        let text = text.split_once('/').map_or(text, |(address, bits)| {
            if bits.bytes().all(|b| b.is_ascii_digit()) && !bits.is_empty() {
                address
            } else {
                "-"
            }
        });
        let text = text.trim_start_matches('[').trim_end_matches(']');
        text.parse::<std::net::IpAddr>().is_ok()
    };
    if KEYWORDS.contains(&word) || word.bytes().all(|b| b.is_ascii_digit()) || address(word) {
        return true;
    }
    if let Some(port) = word.strip_prefix(':') {
        return !port.is_empty() && port.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    }
    // `192.0.2.7:22`, `[2001:db8::1]:22`.
    word.rsplit_once(':').is_some_and(|(host, port)| {
        address(host) && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The forms of `iptables -L` that `iptables` takes.
const IPTABLES_LISTS: &[&str] = &[
    "-L", "--list", "-nvL", "-vnL", "-nL", "-vL", "-Ln", "-Lnv", "-Lvn",
];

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

/// The value of an option (attached or the next word): a plain word, and never a path (no
/// value of an allowed option names a file to read; a program whose option takes an optional
/// value would read the next word as an operand instead) or a response file (`@FILE`).
fn option_value_ok(value: &str) -> bool {
    value_ok(value) && !value.starts_with(['/', '~', '@'])
}

/// A plain name: no path, no option.
fn name_ok(word: &str) -> bool {
    value_ok(word) && !word.contains('/') && !word.starts_with('~')
}

/// A path that is looked at, not read: never an option, `~` only as `~/`, not under `/net`
/// (the automounter's map of hosts: looking there asks the resolver and mounts the host).
fn listed_ok(word: &str) -> bool {
    value_ok(word)
        && (!word.starts_with('~') || word == "~" || word.starts_with("~/"))
        && !under_net(word)
}

/// Whether `word` leads below `/net` once `.` and `..` are taken out (`/./net/host`,
/// `/usr/../net/host`); a relative word is only looked at by its first part.
fn under_net(word: &str) -> bool {
    let mut parts: Vec<&str> = Vec::new();
    for part in word.split('/') {
        match part {
            "" | "." => {}
            ".." if word.starts_with('/') => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.first() == Some(&"net")
}

/// `/proc` and `/sys` entries that lead elsewhere, never end (`kcore`), take messages away
/// from the system's logger when read (`kmsg`) or read device
/// registers (PCI configuration space, option ROMs, VPD, EEPROMs, resource windows).
const PROC_LINKS: &[&str] = &[
    "root",
    "cwd",
    "fd",
    "map_files",
    "exe",
    "kcore",
    "kmsg",
    "config",
    "rom",
    "vpd",
    "eeprom",
];

/// Whether the contents of `word` may be read (or the file opened): from `/` or `~/` (also
/// when the home folder is `/`, the same rules), no `.` or `..`, not under `/dev` or `/net`,
/// no `initctl` (init's FIFO: reading takes its requests away); a file pattern only in the
/// last part, which does not start with `.` or `[` (`.[.]` matches `..` in older shells; `*`
/// and `?` never match a leading dot); under `/proc` and `/sys` no pattern, none of
/// [`PROC_LINKS`], no `trace_pipe`, no `resource…` file, nothing of `/sys/kernel/debug`,
/// `/sys/kernel/tracing` or `/proc/bus/pci`.
pub(super) fn content_path(word: &str) -> bool {
    let rest = if let Some(rest) = word.strip_prefix("~/") {
        rest
    } else if let Some(rest) = word.strip_prefix('/') {
        rest
    } else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let pattern = |part: &str| part.contains(['*', '?', '[']);
    let Some((last, folders)) = parts.split_last() else {
        return false;
    };
    if parts.iter().any(|part| *part == ".." || *part == ".")
        || folders.iter().any(|part| pattern(part))
        || (pattern(last) && last.starts_with(['.', '[']))
    {
        return false;
    }
    let top = parts[0];
    if matches!(top, "dev" | "net") || parts.contains(&"initctl") {
        return false;
    }
    if holds_credentials(&parts, pattern(last)) {
        return false;
    }
    if matches!(top, "proc" | "sys") {
        let under = |a: &str, b: &str| parts.get(1) == Some(&a) && parts.get(2) == Some(&b);
        if pattern(last)
            || under("kernel", "debug")
            || under("kernel", "tracing")
            || under("bus", "pci")
            || parts.iter().any(|part| {
                PROC_LINKS.contains(part)
                    || part.contains("trace_pipe")
                    || part.starts_with("resource")
            })
        {
            return false;
        }
    }
    true
}

/// Folders whose files are credentials, keys or the profile of a program that keeps logins.
const CREDENTIAL_FOLDERS: &[&str] = &[
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".password-store",
    ".mozilla",
    ".thunderbird",
    ".patina",
    "patina",
    "keyrings",
    "private",
    "secrets",
    "google-chrome",
    "chromium",
];

/// File names (lower case) that are credentials.
const CREDENTIAL_NAMES: &[&str] = &[
    "shadow",
    "shadow-",
    "gshadow",
    "gshadow-",
    "environ",
    "mem",
    "master.key",
    "htpasswd",
    "netrc",
    "pgpass",
    "my.cnf",
    "credentials",
    "authinfo",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "secrets.toml",
];

/// File name endings (lower case) of keys, key stores, tokens and shell histories.
const CREDENTIAL_ENDINGS: &[&str] = &[
    ".pem",
    ".key",
    ".kdbx",
    ".kdb",
    ".keyx",
    ".p12",
    ".pfx",
    ".jks",
    ".keystore",
    ".gpg",
    ".pgp",
    ".asc",
    ".keyring",
    ".keytab",
    ".token",
    ".secret",
    ".secrets",
    "_key",
    "_history",
];

/// Words in a file name that make it a credential.
const CREDENTIAL_WORDS: &[&str] = &[
    "token",
    "password",
    "secret",
    "credential",
    "apikey",
    "api_key",
    "private",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
];

/// Whether `name` is a file of credentials. A leading dot does not matter.
fn credential_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.trim_start_matches('.');
    CREDENTIAL_NAMES.contains(&name)
        || name == "env"
        || name.starts_with("env.")
        || CREDENTIAL_ENDINGS.iter().any(|end| name.ends_with(end))
        || CREDENTIAL_WORDS.iter().any(|word| name.contains(word))
        || matches!(
            name,
            "git-credentials" | "npmrc" | "pypirc" | "cookies.sqlite" | "logins.json" | "key4.db"
        )
}

/// Whether a path reads credentials: a file of [`credential_name`], anything under a
/// [`CREDENTIAL_FOLDERS`] folder, anything in `.ssh` but public keys and the like, or the user's own settings of Patina (`~/.config/patina`
/// holds the tokens of its providers). A trailing file pattern is tried against names a
/// credential file has, so `/etc/s*` does not get past by being a pattern; a set pattern
/// (`[..]`) is refused, and so is a pattern that starts with a wildcard where credentials live
/// (`~/*`, `/etc/*`, `/home/*`, `/root/*`).
fn holds_credentials(parts: &[&str], pattern_last: bool) -> bool {
    let Some((last, folders)) = parts.split_last() else {
        return false;
    };
    // In `.ssh` only what is no secret: public keys, the keys a login accepts, the hosts known
    // and the client's config (the persistence check reads `authorized_keys`).
    if folders.contains(&".ssh") {
        let public = matches!(
            last.to_ascii_lowercase().as_str(),
            "authorized_keys" | "authorized_keys2" | "known_hosts" | "config"
        ) || last.to_ascii_lowercase().ends_with(".pub");
        return folders.last() != Some(&".ssh") || !public;
    }
    if folders.iter().any(|folder| {
        let folder = folder.to_ascii_lowercase();
        CREDENTIAL_FOLDERS.contains(&folder.as_str()) || folder.contains("keyring")
    }) {
        return true;
    }
    if !pattern_last {
        return credential_name(last)
            || CREDENTIAL_FOLDERS.contains(&last.to_ascii_lowercase().as_str());
    }
    if last.contains('[') {
        return true;
    }
    // `*` alone in a folder that holds files of every kind is a bulk read, not a pointer at
    // credentials; in the folders where they live it is refused.
    if last.starts_with(['*', '?'])
        && matches!(folders, [] | ["etc"] | ["root"] | ["home"] | ["home", _])
    {
        return true;
    }
    if last.starts_with(['*', '?']) {
        return false;
    }
    CREDENTIAL_NAMES
        .iter()
        .copied()
        .chain(CREDENTIAL_FOLDERS.iter().copied())
        .map(str::to_owned)
        .chain(CREDENTIAL_ENDINGS.iter().map(|end| format!("x{end}")))
        .chain(CREDENTIAL_WORDS.iter().map(|word| format!("x{word}x")))
        .chain(["env", ".env.local", "git-credentials", "npmrc", "pypirc"].map(str::to_owned))
        .any(|name| glob_matches(last, &name) || glob_matches(last, &format!(".{name}")))
}

#[cfg(test)]
pub(super) fn holds_credentials_for_test(parts: &[&str]) -> bool {
    holds_credentials(
        parts,
        parts.last().is_some_and(|l| l.contains(['*', '?', '['])),
    )
}

/// `*` (any run) and `?` (one character) against a whole name; no sets.
fn glob_matches(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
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
            // Only `--name=value`: several of these take an optional value (`grep --color`),
            // which the program would never take from the next word.
            if !value.is_some_and(option_value_ok) {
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
                if !option_value_ok(value) {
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
        Operands::Opened(max) => (max, |word| value_ok(word) && content_path(word)),
    };
    if let Some(word) = operands.get(max) {
        return Err(arg(word));
    }
    match operands.iter().find(|word| !check(word)) {
        Some(word)
            if matches!(kind, Operands::Content(_) | Operands::Opened(_)) && value_ok(word) =>
        {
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
            "-S" | "--list-rules" => listed = true,
            _ if IPTABLES_LISTS.contains(word) => listed = true,
            "-n" | "--numeric" | "-v" | "--verbose" | "-x" | "--exact" | "--line-numbers"
            | "-nv" | "-vn" => {}
            // Listing another table loads its kernel module (`iptable_nat` starts connection
            // tracking): `nft list ruleset` shows them all without that.
            "-t" | "--table" => match rest.next() {
                Some(&"filter") => {}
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
    // A file pattern in the pattern word would be expanded by the shell: its first match is
    // the pattern and all the others are files that grep opens (`grep /dev/* x`).
    if !value_ok(pattern) || pattern.contains(['*', '?', '[']) {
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
    // `-i TCP@host` takes the next word as the selection too: a host name is asked from the
    // resolver whatever the word before it is.
    if let Some(word) = args.iter().find(|word| word.contains('@')) {
        return Err(arg(word));
    }
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        let ok = match *word {
            "-p" | "-u" | "-c" | "-d" | "-g" | "+D" | "+d" => {
                rest.next().is_some_and(|value| listed_ok(value))
            }
            "+L1" | "-i" | "-i4" | "-i6" => true,
            // No `@HOST`: a name would be asked from the resolver.
            _ if word.starts_with("-i") => word[2..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-')),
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
    // `-V` runs each package's `%verifyscript` unless told not to.
    let verify = args.iter().any(|word| word.starts_with("-V"));
    if verify && !args.contains(&"--noscripts") {
        return Err("");
    }
    for word in args {
        let ok = if *word == "--noscripts" {
            verify
        } else if let Some(letters) = word.strip_prefix("-q") {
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
    let args: Vec<&'a str> = args
        .iter()
        .copied()
        .filter(|word| *word != "--no-pager")
        .collect();
    match args.as_slice() {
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
            "-d" => rest.next().is_some_and(|value| name_ok(value)),
            // Only logs to read: `scterc,…`, `scttempint,…` and others with values set things.
            "-l" => rest.next().is_some_and(|value| SMART_LOGS.contains(value)),
            _ if word.starts_with("--log=") => SMART_LOGS.contains(&&word[6..]),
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

/// The logs `smartctl -l` may show.
const SMART_LOGS: &[&str] = &[
    "error",
    "xerror",
    "selftest",
    "xselftest",
    "devstat",
    "scttemp",
    "scttempsts",
    "scttemphist",
    "ssd",
    "sataphy",
    "background",
];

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
