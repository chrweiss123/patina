// SPDX-License-Identifier: GPL-3.0-or-later
//! System state when connecting: one read-only look at a Linux host, shown on the host card.
//!
//! What runs on the host is one constant command ([`COMMAND`]): `sh -c '<script>'`. It is never
//! built from a host name, a user name or any input; the host only ever receives these bytes.
//! The script reads the kernel name (`uname -s`) first and stops there on anything but Linux. On
//! Linux it prints a few lines and changes nothing: `nproc`, `/proc/loadavg`, `/proc/uptime`,
//! `systemctl --failed`, `df -P -k`, `/var/run/reboot-required` or `needs-restarting -r` (only
//! a Debian system without that file needs no reboot; elsewhere nothing tells).
//!
//! It goes over the second session of the pane's shared ssh connection, the way the connection
//! checks do (`engine::exec_agent`: no login of its own is possible). Without a shared connection
//! the host card offers a click, which then may open a connection of its own: key or agent
//! login only (`BatchMode`), no question, no forwarding.
//!
//! The output is untrusted. [`parse`] reads it strictly: at most [`MAX_OUTPUT`] bytes, at most
//! [`MAX_LINES`] lines of at most [`MAX_LINE`] bytes, known line kinds only, counts and names
//! cut. [`report`] turns what it found into the lines of the card.

use std::path::Path;
use std::time::Duration;

use crate::cleantext::one_line_max;
use crate::i18n::{count_text, decimal, fill, tr};
use crate::modules::checks::engine::{self, Cancel, Ended, Remote, Target};

/// How long the command may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// How long a result is kept per host.
pub const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
/// Most bytes read of the output; more counts as no answer.
pub const MAX_OUTPUT: usize = 64 * 1024;
/// Most lines and longest line (bytes) the parser reads.
pub const MAX_LINES: usize = 400;
pub const MAX_LINE: usize = 1024;
/// The head line must be among the first lines (what the host's startup output may take).
const HEAD_LINES: usize = 20;
/// Most failed units and file systems kept.
pub const MAX_UNITS: usize = 50;
pub const MAX_DISKS: usize = 64;
/// Longest name shown (a unit, a mount point, a kernel name).
const MAX_NAME: usize = 60;
/// `[checks] state_fs`: default, smallest, largest (percent).
pub const FS_THRESHOLD: (u32, u32, u32) = (90, 50, 99);
/// The load per core above which the load is flagged (the 15-minute average).
pub const LOAD_PER_CORE: f64 = 1.0;

/// The one command, a constant. One line of printable ASCII without `'`, `!` and `\` (it goes
/// through the login shell of the host, which may be bash, zsh, fish or csh, as the text of one
/// single-quoted word). Everything in it reads: no command writes anywhere but to `/dev/null`.
pub const COMMAND: &str = concat!(
    "sh -c '",
    "u=$(uname -s 2>/dev/null); echo \"@patina 1\"; echo \"os $u\"; ",
    "[ \"$u\" = Linux ] || exit 0; ",
    "echo \"cores $(nproc 2>/dev/null || grep -c ^processor /proc/cpuinfo 2>/dev/null)\"; ",
    "echo \"load $(cat /proc/loadavg 2>/dev/null)\"; ",
    "echo \"up $(cat /proc/uptime 2>/dev/null)\"; ",
    "if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; ",
    "then echo \"S yes\"; ",
    "systemctl --failed --no-legend --plain --no-pager 2>/dev/null | head -n 50 | sed \"s/^/U /\"; ",
    "else echo \"S na\"; fi; ",
    "(df -P -k -l 2>/dev/null || df -P -k 2>/dev/null) | head -n 200 | sed \"s/^/F /\"; ",
    "if [ -e /var/run/reboot-required ]; then echo \"R yes\"; ",
    "elif command -v needs-restarting >/dev/null 2>&1; ",
    "then needs-restarting -r >/dev/null 2>&1; echo \"R rc$?\"; ",
    "elif [ -e /etc/debian_version ]; then echo \"R no\"; ",
    "else echo \"R na\"; fi",
    "'"
);

/// The checks, each switched on or off by its key (`[checks] state_checks`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Services,
    Disks,
    Load,
    Uptime,
    Reboot,
}

impl Check {
    pub const ALL: [Check; 5] = [
        Check::Services,
        Check::Disks,
        Check::Load,
        Check::Uptime,
        Check::Reboot,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Check::Services => "services",
            Check::Disks => "disks",
            Check::Load => "load",
            Check::Uptime => "uptime",
            Check::Reboot => "reboot",
        }
    }
}

/// Which hosts get the state when a pane connects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Never by itself (the default), and the host card offers no button.
    #[default]
    Off,
    /// For the hosts of `[checks] state_hosts`.
    Hosts,
    /// For every host.
    All,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::Hosts, Mode::All];

    pub fn id(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Hosts => "hosts",
            Mode::All => "all",
        }
    }

    pub fn from_id(id: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| mode.id() == id)
    }
}

/// Whether the host named `host` gets the state by itself: the mode, and for `Hosts` a pattern
/// of `patterns` (comma-separated, as `[checks] hosts`). `labels` are the inventory labels.
pub fn opted_in(mode: Mode, patterns: &str, host: &str, labels: &[String]) -> bool {
    match mode {
        Mode::Off => false,
        Mode::All => true,
        Mode::Hosts => patterns
            .split(',')
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .any(|pattern| {
                match crate::modules::broadcast::filter::label_of(&pattern.to_lowercase()) {
                    Some(label) => labels.contains(&label),
                    None => crate::snippet_scope::host_matches(pattern, host),
                }
            }),
    }
}

/// What the command printed, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// The failed units; `None`: no systemd running.
    pub units: Option<Vec<String>>,
    /// The file systems that are no pseudo file systems, the fullest first.
    pub disks: Vec<Disk>,
    /// The 1, 5 and 15 minute load.
    pub load: Option<[f64; 3]>,
    pub cores: Option<u32>,
    pub uptime_secs: Option<u64>,
    pub reboot: Reboot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub mount: String,
    pub percent: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reboot {
    Yes,
    No,
    /// The tool is missing or gave no clear answer.
    #[default]
    Unknown,
}

/// A read output.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Linux(Box<Snapshot>),
    /// Not Linux: the kernel name (cleaned, cut).
    Other(String),
}

/// Reads the output of [`COMMAND`]. `None`: it is not its output (no head line among the first
/// [`HEAD_LINES`], too large, no kernel name).
pub fn parse(output: &str) -> Option<Parsed> {
    if output.len() > MAX_OUTPUT {
        return None;
    }
    let mut lines = output
        .lines()
        .take(MAX_LINES)
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| line.len() <= MAX_LINE);
    // A startup file or banner of the host may print before the command does: what precedes the
    // head line (within its first `HEAD_LINES` lines) is dropped, never read and never shown.
    lines
        .by_ref()
        .take(HEAD_LINES)
        .find(|line| line.trim() == "@patina 1")?;
    let mut snap = Snapshot::default();
    let mut os = None;
    let mut units: Vec<String> = Vec::new();
    let mut systemd = false;
    let mut seen_disks: Vec<(String, u64, u64)> = Vec::new();
    for line in lines {
        // The error output of the session follows the output after this line.
        if line == "[stderr]" {
            break;
        }
        let Some((tag, rest)) = line.split_once(' ') else {
            continue;
        };
        match tag {
            "os" => {
                let name = one_line_max(rest, 32);
                if name != "Linux" {
                    return Some(Parsed::Other(name));
                }
                os = Some(());
            }
            "cores" => snap.cores = rest.trim().parse().ok().filter(|n| (1..=65536).contains(n)),
            "load" => snap.load = load(rest),
            "up" => {
                snap.uptime_secs = rest
                    .split_whitespace()
                    .next()
                    .and_then(|secs| secs.parse::<f64>().ok())
                    .filter(|secs| secs.is_finite() && *secs >= 0.0)
                    // More than 100 years is a wrong value.
                    .filter(|secs| *secs < 3.2e9)
                    .map(|secs| secs as u64);
            }
            "S" => systemd = rest.trim() == "yes",
            "U" if units.len() < MAX_UNITS => units.extend(unit(rest)),
            "F" if snap.disks.len() < MAX_DISKS => {
                if let Some((device, total, used, disk)) = disk(rest) {
                    // Bind mounts and subvolumes show the same numbers again.
                    let key = (device, total, used);
                    if !seen_disks.contains(&key) {
                        seen_disks.push(key);
                        snap.disks.push(disk);
                    }
                }
            }
            "R" => {
                snap.reboot = match rest.trim() {
                    "yes" | "rc1" => Reboot::Yes,
                    "no" | "rc0" => Reboot::No,
                    _ => Reboot::Unknown,
                }
            }
            _ => {}
        }
    }
    os?;
    snap.units = systemd.then_some(units);
    // The fullest first; the sort is stable, so equal ones stay in the order of the host.
    snap.disks.sort_by(|a, b| b.percent.cmp(&a.percent));
    Some(Parsed::Linux(Box::new(snap)))
}

fn load(rest: &str) -> Option<[f64; 3]> {
    let mut values = rest.split_whitespace().map(|word| word.parse::<f64>().ok());
    let one = |v: Option<Option<f64>>| {
        v.flatten()
            .filter(|v| v.is_finite() && (0.0..1e6).contains(v))
    };
    Some([
        one(values.next())?,
        one(values.next())?,
        one(values.next())?,
    ])
}

/// The unit name of a line of `systemctl --failed --plain --no-legend`: `name.type LOAD ACTIVE
/// SUB description`; a leading mark (`●`) of the older format is skipped.
fn unit(rest: &str) -> Option<String> {
    let mut words = rest
        .split_whitespace()
        .skip_while(|word| matches!(*word, "●" | "*" | "○" | "×"));
    let name = words.next()?;
    // A unit has a type suffix, and there are at least the three state columns.
    let known = name.rsplit_once('.').is_some_and(|(stem, kind)| {
        !stem.is_empty() && kind.bytes().all(|b| b.is_ascii_lowercase())
    });
    (known && words.count() >= 3).then(|| one_line_max(name, MAX_NAME))
}

/// File systems that are no storage the user fills: by the device column of `df` (the mount
/// point decides for the rest).
const PSEUDO_DEVICES: [&str; 22] = [
    "tmpfs",
    "devtmpfs",
    "devfs",
    "overlay",
    "overlayfs",
    "squashfs",
    "efivarfs",
    "udev",
    "shm",
    "none",
    "cgroup",
    "cgroup2",
    "proc",
    "sysfs",
    "ramfs",
    "rootfs",
    "tracefs",
    "debugfs",
    "securityfs",
    "fusectl",
    "gvfsd-fuse",
    "portal",
];
/// Mount points of what is not the user's storage (the runtime, the kernel, containers,
/// images of snaps).
const PSEUDO_MOUNTS: [&str; 8] = [
    "/run",
    "/dev",
    "/sys",
    "/proc",
    "/snap",
    "/var/lib/docker",
    "/var/lib/containers",
    "/var/lib/kubelet",
];

/// One line of `df -P -k`: the device, the total and used blocks and the file system; `None`
/// for the head line, a pseudo file system or a line that is not one.
fn disk(rest: &str) -> Option<(String, u64, u64, Disk)> {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let [device, total, used, _avail, capacity, mount @ ..] = words.as_slice() else {
        return None;
    };
    if mount.is_empty() {
        return None;
    }
    let (total, used): (u64, u64) = (total.parse().ok()?, used.parse().ok()?);
    let percent: u8 = capacity
        .strip_suffix('%')?
        .parse()
        .ok()
        .filter(|p| *p <= 100)?;
    let mount = mount.join(" ");
    let under = |root: &&str| {
        mount == **root
            || mount
                .strip_prefix(*root)
                .is_some_and(|tail| tail.starts_with('/'))
    };
    if total == 0
        || PSEUDO_DEVICES.contains(device)
        || device.starts_with("/dev/loop")
        || !mount.starts_with('/')
        || PSEUDO_MOUNTS.iter().any(under)
    {
        return None;
    }
    let disk = Disk {
        mount: one_line_max(&mount, MAX_NAME),
        percent,
    };
    Some(((*device).to_owned(), total, used, disk))
}

impl Snapshot {
    /// The snapshot without the names the host chose (units, mount points): what presentation
    /// mode shows of it (`nginx.service` or `/srv/client-x` may tell who a server belongs to).
    pub fn without_names(&self) -> Snapshot {
        Snapshot {
            units: self
                .units
                .as_ref()
                .map(|units| units.iter().map(|_| "[unit]".to_owned()).collect()),
            disks: self
                .disks
                .iter()
                .map(|disk| Disk {
                    mount: "[path]".to_owned(),
                    percent: disk.percent,
                })
                .collect(),
            ..self.clone()
        }
    }
}

/// One line of the card: what a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub check: Check,
    /// Worth a look: it is in the compact line.
    pub attention: bool,
    /// The few words of the compact line (empty unless `attention`).
    pub short: String,
    /// The sentence of the details.
    pub detail: String,
}

/// The checks of a snapshot that are switched on, in the order of [`Check::ALL`].
pub fn report(snap: &Snapshot, enabled: &[String], threshold: u32) -> Vec<Line> {
    let (_, min, max) = FS_THRESHOLD;
    let threshold = threshold.clamp(min, max);
    Check::ALL
        .into_iter()
        .filter(|check| enabled.iter().any(|key| key == check.key()))
        .map(|check| match check {
            Check::Services => services(snap),
            Check::Disks => disks(snap, threshold),
            Check::Load => load_line(snap),
            Check::Uptime => uptime(snap),
            Check::Reboot => reboot(snap),
        })
        .collect()
}

fn line(check: Check, attention: bool, short: String, detail: String) -> Line {
    Line {
        check,
        attention,
        short,
        detail,
    }
}

fn services(snap: &Snapshot) -> Line {
    match snap.units.as_deref() {
        None => line(
            Check::Services,
            false,
            String::new(),
            tr("Services: not available (systemd is not running)").to_owned(),
        ),
        Some([]) => line(
            Check::Services,
            false,
            String::new(),
            tr("Services: none failed").to_owned(),
        ),
        Some(units) => {
            let shown: Vec<&str> = units.iter().take(5).map(String::as_str).collect();
            let more = units.len() - shown.len();
            let mut list = shown.join(", ");
            if more > 0 {
                list = fill(
                    tr("{list} and {count} more"),
                    &[("list", &list), ("count", &more.to_string())],
                );
            }
            line(
                Check::Services,
                true,
                count_text(units.len(), "1 service failed", "{count} services failed"),
                fill(tr("Failed services: {list}"), &[("list", &list)]),
            )
        }
    }
}

fn disks(snap: &Snapshot, threshold: u32) -> Line {
    let t = threshold.to_string();
    let over: Vec<&Disk> = snap
        .disks
        .iter()
        .filter(|disk| u32::from(disk.percent) > threshold)
        .collect();
    let of = |disk: &Disk| format!("{} {} %", disk.mount, disk.percent);
    if over.is_empty() {
        let detail = match snap.disks.first() {
            Some(fullest) => fill(
                tr("File systems: all below {threshold} % (fullest: {fullest})"),
                &[("threshold", &t), ("fullest", &of(fullest))],
            ),
            None => tr("File systems: not available").to_owned(),
        };
        return line(Check::Disks, false, String::new(), detail);
    }
    let mut short: Vec<String> = over.iter().take(2).map(|disk| of(disk)).collect();
    if over.len() > 2 {
        short.push(fill(
            tr("+{count} more"),
            &[("count", &(over.len() - 2).to_string())],
        ));
    }
    let list: Vec<String> = over.iter().take(8).map(|disk| of(disk)).collect();
    line(
        Check::Disks,
        true,
        short.join(", "),
        fill(
            tr("File systems above {threshold} %: {list}"),
            &[("threshold", &t), ("list", &list.join(", "))],
        ),
    )
}

fn load_line(snap: &Snapshot) -> Line {
    let Some(load) = snap.load else {
        return line(
            Check::Load,
            false,
            String::new(),
            tr("Load: not available").to_owned(),
        );
    };
    let values = format!("{:.2} {:.2} {:.2}", load[0], load[1], load[2]);
    let values = decimal(values);
    let Some(cores) = snap.cores else {
        return line(
            Check::Load,
            false,
            String::new(),
            fill(
                tr("Load: {values} (number of cores unknown)"),
                &[("values", &values)],
            ),
        );
    };
    let on = count_text(cores as usize, "1 core", "{count} cores");
    let high = load[2] / f64::from(cores) > LOAD_PER_CORE;
    let short = if high {
        fill(
            tr("load {load} on {cores}"),
            &[
                ("load", &decimal(format!("{:.1}", load[2]))),
                ("cores", &on),
            ],
        )
    } else {
        String::new()
    };
    let detail = if high {
        tr("Load: {values} on {cores}, above 1 per core")
    } else {
        tr("Load: {values} on {cores}")
    };
    line(
        Check::Load,
        high,
        short,
        fill(detail, &[("values", &values), ("cores", &on)]),
    )
}

fn uptime(snap: &Snapshot) -> Line {
    let detail = match snap.uptime_secs {
        None => tr("Uptime: not available").to_owned(),
        Some(secs) => fill(tr("Up for {time}"), &[("time", &duration_text(secs))]),
    };
    line(Check::Uptime, false, String::new(), detail)
}

/// "12 days 3 h", "5 h 20 min", "3 min".
fn duration_text(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    if days > 0 {
        fill(
            tr("{days} d {hours} h"),
            &[("days", &days.to_string()), ("hours", &hours.to_string())],
        )
    } else if hours > 0 {
        fill(
            tr("{hours} h {minutes} min"),
            &[
                ("hours", &hours.to_string()),
                ("minutes", &minutes.to_string()),
            ],
        )
    } else {
        fill(tr("{minutes} min"), &[("minutes", &minutes.to_string())])
    }
}

fn reboot(snap: &Snapshot) -> Line {
    match snap.reboot {
        Reboot::Yes => line(
            Check::Reboot,
            true,
            tr("reboot needed").to_owned(),
            tr("A reboot is needed (updates are waiting for it)").to_owned(),
        ),
        Reboot::No => line(
            Check::Reboot,
            false,
            String::new(),
            tr("No reboot needed").to_owned(),
        ),
        Reboot::Unknown => line(
            Check::Reboot,
            false,
            String::new(),
            tr("Reboot needed: not available").to_owned(),
        ),
    }
}

/// The compact line: what needs attention, joined; empty when nothing does.
pub fn compact(lines: &[Line]) -> String {
    lines
        .iter()
        .filter(|line| line.attention)
        .map(|line| line.short.as_str())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Why there is no state (shown as a muted note, never as an alarm).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The session gave no answer (a login that needs a password or a question, a host that
    /// cannot be reached, the shared connection went away).
    NoAnswer,
    /// The login needs more than a key or the agent.
    Denied,
    /// The host key is not known yet (connect once in a pane first).
    HostKey,
    TimedOut,
    TooLarge,
    /// The host has no `sh` or printed something else.
    Unreadable,
}

impl Failure {
    pub fn text(self) -> &'static str {
        match self {
            Failure::NoAnswer => "No answer from the host.",
            Failure::Denied => "The host needs more than a key login; connect in a pane first.",
            Failure::HostKey => "The host key is not known yet; connect in a pane first.",
            Failure::TimedOut => "No answer within 10 seconds.",
            Failure::TooLarge => "The answer was too large to read.",
            Failure::Unreadable => "The host did not answer the way a Linux system does.",
        }
    }
}

/// What a run found.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Linux(Box<Snapshot>),
    /// Not Linux: its kernel name.
    Other(String),
    Failed(Failure),
    /// The run was ended (the pane closed): nothing is kept.
    Cancelled,
}

/// Maps what a session gave to the outcome (`Remote` is what `exec_agent` returns).
pub fn outcome_of(remote: Remote) -> Outcome {
    match remote {
        Remote::Done(_, text) => match parse(&text) {
            Some(Parsed::Linux(snap)) => Outcome::Linux(snap),
            Some(Parsed::Other(name)) => Outcome::Other(name),
            None => Outcome::Failed(Failure::Unreadable),
        },
        Remote::NoShared | Remote::NoAnswer => Outcome::Failed(Failure::NoAnswer),
        Remote::TimedOut => Outcome::Failed(Failure::TimedOut),
        Remote::TooLarge => Outcome::Failed(Failure::TooLarge),
        Remote::Cancelled => Outcome::Cancelled,
    }
}

/// The run over the second session of the pane's shared connection (`dir`: Patina's socket
/// folder). `None`: there is no shared connection of Patina's for the host.
pub fn run_shared(
    target: &Target,
    dir: &Path,
    timeout: Duration,
    cancel: &Cancel,
) -> Option<Outcome> {
    match engine::exec_agent(target, dir, COMMAND, timeout, MAX_OUTPUT, cancel) {
        Remote::NoShared => None,
        other => Some(outcome_of(other)),
    }
}

/// Options of the session of a click without a shared connection, in front of `[-l user] --
/// host command`: no question of any kind (a login needs a key or the agent), no terminal, no
/// forwarding, no local command, the host key must be known already (whatever the ssh
/// configuration says about trusting new ones) and nothing is written to `known_hosts`.
const DIRECT_OPTIONS: [&str; 30] = [
    "-T",
    "-n",
    "-o",
    "BatchMode=yes",
    "-o",
    "StrictHostKeyChecking=yes",
    "-o",
    "UpdateHostKeys=no",
    "-o",
    "ControlMaster=no",
    "-o",
    "ConnectTimeout=5",
    "-o",
    "ConnectionAttempts=1",
    "-o",
    "ClearAllForwardings=yes",
    "-o",
    "ForwardAgent=no",
    "-o",
    "ForwardX11=no",
    "-o",
    "PermitLocalCommand=no",
    "-o",
    "RemoteCommand=none",
    "-o",
    "RequestTTY=no",
    "-o",
    "LogLevel=ERROR",
    "-o",
    "EscapeChar=none",
];

/// `ssh <DIRECT_OPTIONS> [-l user] -- host COMMAND` (the target is the validated one of the
/// host, `[-l user] -- host`).
pub fn direct_argv(target: &Target, new_options: bool) -> Vec<String> {
    let mut args: Vec<String> = DIRECT_OPTIONS.iter().map(|o| (*o).to_owned()).collect();
    // The same options as the shared path (a configuration with `SessionType none` or
    // `ForkAfterAuthentication yes` would otherwise give no output or leave ssh behind).
    if new_options {
        args.extend(engine::NEW_CHANNEL_OPTIONS.iter().map(|o| (*o).to_owned()));
    }
    args.extend(target.args.iter().cloned());
    args.push(COMMAND.to_owned());
    args
}

/// The run of a click without a shared connection: a session of its own.
pub fn run_direct(target: &Target, timeout: Duration, cancel: &Cancel) -> Outcome {
    let args = direct_argv(target, engine::ssh_knows_new_options(target, cancel));
    match engine::run_program_with(&target.program, &args, timeout, MAX_OUTPUT, cancel, true) {
        // ssh's own failure (no login, no host key, no route): its error output says which.
        Ended::Exit(Some(255) | None, text) => Outcome::Failed(failure_of(&text)),
        Ended::Exit(_, text) => outcome_of(Remote::Done(None, text)),
        Ended::TimedOut => Outcome::Failed(Failure::TimedOut),
        Ended::TooLarge => Outcome::Failed(Failure::TooLarge),
        Ended::Cancelled => Outcome::Cancelled,
        Ended::NotStarted => Outcome::Failed(Failure::NoAnswer),
    }
}

/// What ssh's error output says, in a few words.
fn failure_of(errors: &str) -> Failure {
    let errors = errors.to_lowercase();
    if errors.contains("host key verification failed") {
        Failure::HostKey
    } else if errors.contains("permission denied") {
        Failure::Denied
    } else {
        Failure::NoAnswer
    }
}

/// The identity of a host for the cache: its name without brackets, a trailing dot and case,
/// the user and how it is reached (two users or ports of one address are two hosts).
pub fn identity(launch: &crate::connection::Launch) -> String {
    format!(
        "{}|{}|{:?}",
        crate::hosts::comparable_host(&launch.host),
        launch.user.as_deref().unwrap_or(""),
        launch.connect
    )
}

#[cfg(test)]
mod tests;
