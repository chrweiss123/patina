// SPDX-License-Identifier: GPL-3.0-or-later
//! Connection checks: read-only commands that a host pane's shared ssh connection runs on the
//! server or device beside the user's session, and the result as a badge and a card (the app
//! side is `checks_app.rs`, the profiles with the commands and their evaluation are
//! `check_profiles.rs`).
//!
//! Off unless the user opts a host in (`[checks] hosts`, host name patterns) or a host list or
//! group (`[checks] lists`). Only a pane that runs with Patina's shared connection
//! (`sshmux.rs`) is checked, and only over that connection:
//!
//! - First `ssh -O check` with Patina's control path asks whether the master is there; that
//!   never logs in (without a socket ssh ends at once). No master: "needs a shared connection".
//! - Each command is then a second session of the master: `ssh -T -n -o BatchMode=yes
//!   -o ControlMaster=no -o ControlPath=<dir>/%C …`. Should the master go away between the two,
//!   ssh would try a connection of its own: every way to log in is switched off for it
//!   ([`CHANNEL_OPTIONS`]: no key, no password, no keyboard-interactive, no GSSAPI, no host-based
//!   login, no prompt), so it cannot get in. Forwardings, agent and X11 forwarding, a local
//!   command, a remote command and a terminal of the user's ssh configuration are switched off
//!   too: a check asks for nothing but its command.
//! - Host and user come only from `Launch::command` (validated again); the program is started
//!   without a shell on this computer, the command is one argument for the remote side.
//! - Every command comes from a profile, and right before it runs it must pass the profile's
//!   allow rules (`check_profiles::validate_command`) and the live protection: a command that
//!   `guard::dangerous` names (the built-in list and the user's own) is never run.
//! - Each command has a time limit, a run has one in all, the output is read up to a cap (a
//!   larger one counts as no answer), at most one run per pane at a time, and a run ends when
//!   its pane closes ([`Cancel`]).
//! - Device output is untrusted: control and invisible characters are removed before the
//!   profile reads it, and everything shown is one plain line of limited length.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use crate::check_profiles::{self, CommandOutput, Detected, Profiles, Status};
use crate::cleantext::{one_line_max, same_name};
use crate::connection::Launch;
use crate::hosts::lists::HostList;
use crate::hosts::Connect;
use crate::i18n::tr;

/// `[checks] interval_minutes`: default, smallest, largest.
pub const INTERVAL_MINUTES: (u32, u32, u32) = (5, 1, 60);
/// Most check keys in `[checks] off`.
pub const MAX_OFF: usize = 64;
/// Longest check key.
const MAX_KEY_CHARS: usize = 48;
/// Longest value of `[checks] hosts` and `[checks] lists`, in characters.
pub const MAX_SCOPE_CHARS: usize = 1000;

/// How long `ssh -O check` may take.
pub const MASTER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long one command may take.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a whole run may take.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(60);
/// Most bytes read of one command's output; more counts as no answer.
pub const MAX_OUTPUT: usize = 64 * 1024;
/// Most commands of one run (probe and checks).
pub const MAX_COMMANDS: usize = 32;
/// Most items shown of one run.
pub const MAX_ITEMS: usize = 64;
/// Longest label and detail of an item, and longest other text from a profile or device.
pub const MAX_LABEL_CHARS: usize = 60;
pub const MAX_DETAIL_CHARS: usize = 200;
/// Longest title and body of a suggested issue.
const MAX_ISSUE_TITLE_CHARS: usize = 120;
const MAX_ISSUE_BODY_CHARS: usize = 1500;
/// The longest address handed to the browser (`links::validate_link` takes 2048).
const MAX_ISSUE_URL_CHARS: usize = 2000;
/// Where an enhancement issue is opened (after the user's review and click only).
pub const ISSUE_URL: &str = "https://github.com/chrweiss123/patina/issues/new";

/// Options of every check session, in front of `[-l user] -- host command`: no terminal, stdin
/// from /dev/null, never a question, only over Patina's master (the control path follows), and
/// every way to log in switched off in case the master went away (see the module comment).
pub const CHANNEL_OPTIONS: [&str; 34] = [
    "-T",
    "-n",
    "-o",
    "BatchMode=yes",
    "-o",
    "ControlMaster=no",
    "-o",
    "PubkeyAuthentication=no",
    "-o",
    "PasswordAuthentication=no",
    "-o",
    "KbdInteractiveAuthentication=no",
    "-o",
    "GSSAPIAuthentication=no",
    "-o",
    "HostbasedAuthentication=no",
    "-o",
    "NumberOfPasswordPrompts=0",
    "-o",
    "ConnectTimeout=5",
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
];

/// The `[checks]` settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Host name patterns (globs, comma-separated) whose panes are checked. Empty: none.
    pub hosts: String,
    /// Host lists and groups (names, comma-separated) whose hosts and tabs are checked.
    pub lists: String,
    /// Minutes between two runs of a pane.
    pub interval_minutes: u32,
    /// Keys of checks that are switched off (for every profile that has them).
    pub off: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hosts: String::new(),
            lists: String::new(),
            interval_minutes: INTERVAL_MINUTES.0,
            off: Vec::new(),
        }
    }
}

impl Settings {
    /// Whether no host and no list is opted in (then nothing ever runs).
    pub fn is_off(&self) -> bool {
        entries(&self.hosts).next().is_none() && entries(&self.lists).next().is_none()
    }

    /// Whether the check `key` is switched on.
    pub fn enabled(&self, key: &str) -> bool {
        !self.off.iter().any(|off| off == key)
    }

    /// The time between two runs.
    pub fn interval(&self) -> Duration {
        let (_, min, max) = INTERVAL_MINUTES;
        Duration::from_secs(u64::from(self.interval_minutes.clamp(min, max)) * 60)
    }

    /// Switches the check `key` on or off (keys stay in order, none twice, at most
    /// [`MAX_OFF`]).
    pub fn set_enabled(&mut self, key: &str, on: bool) {
        self.off.retain(|off| off != key);
        if !on && key_ok(key) && self.off.len() < MAX_OFF {
            self.off.push(key.to_owned());
        }
    }
}

/// Whether `key` can be a check key: 1 to 48 of `a-z 0-9 _ . -`.
pub fn key_ok(key: &str) -> bool {
    (1..=MAX_KEY_CHARS).contains(&key.len())
        && key.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
        })
}

/// The non-empty, trimmed entries of a comma-separated setting.
fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
}

/// Whether a pane connected to `host` (its launch host), in a tab of the group `group`, is
/// opted in: `host` matches a pattern of `settings.hosts`, or a list or group of
/// `settings.lists` is its tab's group or has it as a member (`lists`: the saved host lists).
pub fn opted_in(settings: &Settings, host: &str, group: Option<&str>, lists: &[HostList]) -> bool {
    if entries(&settings.hosts).any(|pattern| crate::snippet_scope::host_matches(pattern, host)) {
        return true;
    }
    let host = crate::hosts::comparable_host(host);
    entries(&settings.lists).any(|name| {
        group.is_some_and(|group| same_name(group, name))
            || lists
                .iter()
                .filter(|list| same_name(&list.name, name))
                .any(|list| {
                    list.hosts
                        .iter()
                        .any(|member| crate::hosts::comparable_host(&member.host) == host)
                })
    })
}

/// Whether `settings.lists` names any list (only then are the saved lists read).
pub fn needs_lists(settings: &Settings) -> bool {
    entries(&settings.lists).next().is_some()
}

/// The program and the target arguments `[-l user] -- host` of a pane's ssh launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub program: String,
    pub args: Vec<String>,
}

/// The target of `launch`: `launch.command()` of an ssh host (host and user validated again),
/// which ends in `-- host`; anything else is refused (a check must never put its command where
/// ssh reads options).
pub fn target(launch: &Launch) -> Result<Target, String> {
    if launch.connect != Connect::Ssh {
        return Err(tr("Connection checks work with ssh hosts only.").to_owned());
    }
    let (program, args) = launch.command()?;
    if args.len() < 2 || args[args.len() - 2] != "--" {
        return Err(tr("Connection checks work with ssh hosts only.").to_owned());
    }
    Ok(Target { program, args })
}

/// `ssh -G -o ControlPath=<dir>/%C [-l user] -- host`: ssh prints its configuration for the
/// pane's target (it connects nowhere), with the control path of Patina's master expanded.
pub fn resolve_argv(dir: &Path, target: &Target) -> Vec<String> {
    let mut args = vec![
        "-G".to_owned(),
        "-o".to_owned(),
        format!("ControlPath={}/%C", dir.display()),
    ];
    args.extend(target.args.iter().cloned());
    args
}

/// The socket of Patina's master from the output of [`resolve_argv`]: the `controlpath` line,
/// which must be `<dir>/` followed by the 40 lowercase hex digits of `%C` (anything else, an
/// unexpanded `%C` of an old ssh included, is refused).
pub fn socket_from(output: &str, dir: &Path) -> Option<std::path::PathBuf> {
    let value = output
        .lines()
        .find_map(|line| line.strip_prefix("controlpath "))?
        .trim();
    let name = value.strip_prefix(dir.to_str()?)?.strip_prefix('/')?;
    let hex = name.len() == 40
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    hex.then(|| dir.join(name))
}

/// `ssh -O check -o ControlPath=<socket> [-l user] -- host`: whether Patina's master is there.
/// Never connects: without a master ssh ends at once.
pub fn master_argv(socket: &Path, target: &Target) -> Vec<String> {
    let mut args = vec![
        "-O".to_owned(),
        "check".to_owned(),
        "-o".to_owned(),
        format!("ControlPath={}", socket.display()),
    ];
    args.extend(target.args.iter().cloned());
    args
}

/// Options after the control path of a check session: should ssh not get a session from the
/// master (no socket any more, the master refuses one more session), the connection of its own
/// that it then tries goes nowhere: no proxy or jump host of the user's configuration, the
/// local discard of port 1, one attempt. They do not change the master's socket: the control
/// path is the literal one [`socket_from`] found.
pub const FALLBACK_OPTIONS: [&str; 12] = [
    "-o",
    "ProxyCommand=none",
    "-o",
    "ProxyJump=none",
    "-o",
    "HostName=127.0.0.1",
    "-o",
    "Port=1",
    "-o",
    "CanonicalizeHostname=no",
    "-o",
    "ConnectionAttempts=1",
];

/// `ssh <CHANNEL_OPTIONS> -o ControlPath=<socket> <FALLBACK_OPTIONS> [-l user] -- host`: the
/// start of every check session; the command goes after it as one argument.
pub fn channel_argv(socket: &Path, target: &Target) -> Vec<String> {
    let mut args: Vec<String> = CHANNEL_OPTIONS.iter().map(|o| (*o).to_owned()).collect();
    args.push("-o".to_owned());
    args.push(format!("ControlPath={}", socket.display()));
    args.extend(FALLBACK_OPTIONS.iter().map(|o| (*o).to_owned()));
    args.extend(target.args.iter().cloned());
    args
}

/// Why a command of a profile was not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The profile's allow rules refuse it.
    NotAllowed(String),
    /// The live protection names it dangerous (the rule).
    Dangerous(String),
}

/// Longest command sent.
const MAX_COMMAND_CHARS: usize = 512;

/// Whether `command` may run: the framework's own floor ([`floor`]), the profile's allow rules,
/// then the live protection with the built-in rules and the user's own `rules` (a command
/// either list names is never run).
pub fn allowed(command: &str, rules: &[String]) -> Result<(), Refusal> {
    if let Some(why) = floor(command) {
        return Err(Refusal::NotAllowed(why.to_owned()));
    }
    check_profiles::validate_command(command).map_err(Refusal::NotAllowed)?;
    let builtin = crate::config::default_confirm_commands();
    if let Some(rule) = crate::guard::dangerous(command, &builtin)
        .or_else(|| crate::guard::dangerous(command, rules))
    {
        return Err(Refusal::Dangerous(rule));
    }
    Ok(())
}

/// Device command lines whose every command only shows something (`show …` and the like on
/// network devices).
const SHOWING: [&str; 4] = ["show", "display", "get", "info"];
/// Server programs that only read, with any arguments.
const READING: [&str; 13] = [
    "uname",
    "uptime",
    "df",
    "free",
    "nproc",
    "who",
    "w",
    "last",
    "lsblk",
    "findmnt",
    "ps",
    "lsb_release",
    "needs-restarting",
];
/// What may follow a `|`: the output filters of device command lines and of a shell.
const FILTERS: [&str; 22] = [
    "include", "inc", "i", "exclude", "excl", "ex", "e", "begin", "beg", "b", "section", "sec",
    "count", "no-more", "match", "except", "display", "last", "grep", "head", "tail", "wc",
];

/// The floor every command must pass, whatever a profile (built-in or the user's own file)
/// allows. The remote side may hand the command to a shell or a device's command line, so it is
/// an allow list: one line without shell syntax (no chaining, substitution, redirection,
/// quoting or variables), a first word that only shows or reads (package and service managers
/// only with their reading verbs and the cache, see [`reading_manager`]), and after a `|` only
/// output filters. `None`: it passes.
pub fn floor(command: &str) -> Option<&'static str> {
    if command.trim().is_empty() || command.chars().count() > MAX_COMMAND_CHARS {
        return Some("empty or too long");
    }
    if command.chars().any(crate::cleantext::is_hidden) {
        return Some("control or invisible characters");
    }
    if command.contains([';', '&', '`', '>', '<', '\'', '"', '\\', '(', ')', '{', '}']) {
        return Some("shell syntax");
    }
    // `$` only at the end of a filter pattern (`up$`), never a variable.
    let bytes = command.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        if *byte == b'$'
            && bytes
                .get(at + 1)
                .is_some_and(|next| !next.is_ascii_whitespace())
        {
            return Some("shell syntax");
        }
    }
    for (index, segment) in command.split('|').enumerate() {
        let words: Vec<&str> = segment.split_whitespace().collect();
        let Some((first, rest)) = words.split_first() else {
            return Some("an empty part");
        };
        let fine = if index > 0 {
            FILTERS.contains(first)
        } else {
            first_word_reads(first, rest)
        };
        if !fine {
            return Some("not a command that only reads");
        }
    }
    None
}

/// Whether a command line starting with `first` (then `rest`) only shows or reads.
fn first_word_reads(first: &str, rest: &[&str]) -> bool {
    if SHOWING.contains(&first) || READING.contains(&first) {
        return true;
    }
    match first {
        // VyOS: its operational commands run through this wrapper over ssh.
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper" => rest.first() == Some(&"show"),
        // UniFi devices.
        "mca-cli-op" => rest.first() == Some(&"info"),
        "cat" => !rest.is_empty() && rest.iter().all(|path| readable_file(path)),
        _ => reading_manager(first, rest),
    }
}

/// The files `cat` may show: below `/proc` and `/sys`, and the release files.
fn readable_file(path: &str) -> bool {
    !path.split('/').any(|part| part == "..")
        && (path.starts_with("/proc/")
            || path.starts_with("/sys/")
            || matches!(
                path,
                "/etc/os-release"
                    | "/usr/lib/os-release"
                    | "/etc/debian_version"
                    | "/etc/redhat-release"
            ))
}

/// Package and service managers with only their reading verbs: `systemctl` listing (no `-H` or
/// `-M` to reach elsewhere), `apt list`, `dnf`/`yum` from the cache (`-C`), `zypper
/// --no-refresh` listing updates, `pacman -Qu`. Nothing that refreshes the package cache.
fn reading_manager(first: &str, rest: &[&str]) -> bool {
    let (options, verbs): (Vec<&str>, Vec<&str>) =
        rest.iter().partition(|word| word.starts_with('-'));
    let verb = verbs.first().copied();
    let options_in = |allowed: &[&str], prefixes: &[&str]| {
        options.iter().all(|option| {
            allowed.contains(option) || prefixes.iter().any(|p| option.starts_with(p))
        })
    };
    match first {
        "systemctl" => {
            options_in(
                &[
                    "--failed",
                    "--no-legend",
                    "--plain",
                    "--no-pager",
                    "--all",
                    "-a",
                    "--quiet",
                    "-q",
                    "--value",
                ],
                &["--state=", "--type=", "--property=", "--output="],
            ) && match verb {
                None => options.contains(&"--failed"),
                Some(verb) => matches!(
                    verb,
                    "list-units"
                        | "is-system-running"
                        | "status"
                        | "is-active"
                        | "is-failed"
                        | "show"
                        | "list-timers"
                ),
            }
        }
        "apt" => {
            options_in(&["--upgradable", "--installed", "-q", "-qq"], &[]) && verb == Some("list")
        }
        "dnf" | "yum" => {
            (options.contains(&"-C") || options.contains(&"--cacheonly"))
                && options_in(
                    &[
                        "-C",
                        "--cacheonly",
                        "-q",
                        "--quiet",
                        "--security",
                        "--bugfix",
                        "--upgrades",
                        "--updates",
                        "--installed",
                        "--available",
                    ],
                    &[],
                )
                && matches!(verb, Some("check-update" | "list" | "updateinfo"))
        }
        "zypper" => {
            options.contains(&"--no-refresh")
                && options_in(
                    &[
                        "--no-refresh",
                        "-q",
                        "--quiet",
                        "-n",
                        "--non-interactive",
                        "--terse",
                    ],
                    &[],
                )
                && matches!(
                    verb,
                    Some("list-updates" | "lu" | "list-patches" | "lp" | "patch-check" | "pchk")
                )
        }
        "pacman" => verbs.is_empty() && matches!(options.as_slice(), ["-Qu"] | ["-Qqu"]),
        _ => false,
    }
}

/// Device output made safe for the profile: invalid UTF-8 replaced, control and invisible
/// characters removed except line breaks and tabs, `\r\n` read as a line break.
pub fn clean_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.chars()
        .filter(|&c| c == '\n' || c == '\t' || !crate::cleantext::is_hidden(c))
        .collect()
}

/// Ends a run: set when the pane closes (or the run is no longer wanted); the running command
/// is killed at once.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// How one program ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    /// Its exit code (`None`: a signal) and stdout (already cleaned).
    Exit(Option<i32>, String),
    TimedOut,
    TooLarge,
    Cancelled,
    /// It could not be started.
    NotStarted,
}

/// Runs `program args` without a shell (stdin from /dev/null, stderr dropped, its own process
/// group), reading at most `max` bytes of stdout, for at most `timeout`; `cancel` kills it.
fn run_program(
    program: &str,
    args: &[String],
    timeout: Duration,
    max: usize,
    cancel: &Cancel,
) -> Ended {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let Ok(mut child) = crate::subprocess::retry_busy(|| command.spawn()) else {
        return Ended::NotStarted;
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Ended::NotStarted;
    };
    let (tx, rx) = mpsc::channel();
    let cap = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = (&mut stdout)
            .take(cap)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + timeout;
    let read = loop {
        if cancel.is_cancelled() {
            break Err(Ended::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Ok(bytes)) if bytes.len() > max => break Err(Ended::TooLarge),
            Ok(Ok(bytes)) => break Ok(bytes),
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => break Err(Ended::NotStarted),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                break Err(Ended::TimedOut)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(ended) => {
            kill(&mut child);
            return ended;
        }
    };
    loop {
        if cancel.is_cancelled() {
            kill(&mut child);
            return Ended::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ended::Exit(status.code(), clean_output(&bytes)),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                kill(&mut child);
                return Ended::TimedOut;
            }
        }
    }
}

/// Kills the child's process group and reaps it.
fn kill(child: &mut std::process::Child) {
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: a plain signal to the group the child leads (it was started in its own).
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// One run of a pane's checks, done on a background thread.
pub struct Job {
    /// The pane's ssh target (see [`target`]).
    pub target: Target,
    /// Patina's socket folder (`sshmux_app::State::dir`).
    pub dir: std::path::PathBuf,
    pub profiles: Arc<Profiles>,
    /// `[checks] off`.
    pub off: Vec<String>,
    /// The user's own live protection rules (the built-in ones always apply).
    pub rules: Vec<String>,
    pub cancel: Cancel,
    /// What the suggested issue must not contain (see [`private_words`]).
    pub private: Vec<String>,
}

/// What a run found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No master of Patina's for the host: nothing ran.
    NoShared,
    /// The pane closed or the run was ended.
    Cancelled,
    /// The device and its items.
    Done(Box<Shown>),
}

/// A finished run as the card shows it: every text cleaned and cut.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub profile: String,
    pub vendor: String,
    pub version: Option<String>,
    pub items: Vec<ShownItem>,
    /// No profile supports the device: why, and the suggested issue (title, body).
    pub unsupported: Option<ShownUnsupported>,
    /// Commands that were not run, and why (shown as notes).
    pub refused: Vec<String>,
    /// Commands that gave no answer in time, too much output or could not start.
    pub failed: usize,
    /// The run hit its overall time limit.
    pub out_of_time: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownItem {
    pub key: String,
    pub label: String,
    pub status: Level,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownUnsupported {
    pub vendor: Option<String>,
    pub version: Option<String>,
    pub reason: String,
    pub issue_title: String,
    pub issue_body: String,
}

/// An item's state (`check_profiles::Status`, kept here so the app needs nothing else).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    #[default]
    Unknown,
    Warn,
    Bad,
}

impl Level {
    fn of(status: &Status) -> Level {
        match status {
            Status::Ok => Level::Ok,
            Status::Warn => Level::Warn,
            Status::Bad => Level::Bad,
            Status::Unknown => Level::Unknown,
        }
    }
}

impl Shown {
    /// The worst state of the items (`Unknown` without any, or for an unsupported device).
    pub fn worst(&self) -> Level {
        if self.unsupported.is_some() {
            return Level::Unknown;
        }
        let worst = self.items.iter().map(|item| item.status).max();
        match worst {
            // Unknown sorts below Warn: only when nothing is known it is the badge's state.
            Some(Level::Ok) if self.failed > 0 || !self.refused.is_empty() => Level::Unknown,
            Some(level) => level,
            None => Level::Unknown,
        }
    }

    /// How many items are in `level`.
    pub fn count(&self, level: Level) -> usize {
        self.items
            .iter()
            .filter(|item| item.status == level)
            .count()
    }
}

/// One plain line of at most `max` characters.
fn line(text: &str, max: usize) -> String {
    one_line_max(text, max)
}

/// `text` with every `private` word (host name, its first label, user; at least two
/// characters) replaced by `<host>`, ignoring ASCII case: the suggested issue never names the
/// host, whatever the profile put in it.
fn scrub(text: &str, private: &[String]) -> String {
    let mut out = text.to_owned();
    for word in private.iter().filter(|word| word.chars().count() >= 2) {
        let lower_word = word.to_ascii_lowercase();
        let mut result = String::with_capacity(out.len());
        let mut rest = out.as_str();
        loop {
            let lower = rest.to_ascii_lowercase();
            match lower.find(&lower_word) {
                // ASCII lowercasing keeps byte offsets.
                Some(at) => {
                    result.push_str(&rest[..at]);
                    result.push_str("<host>");
                    rest = &rest[at + lower_word.len()..];
                }
                None => {
                    result.push_str(rest);
                    break;
                }
            }
        }
        out = result;
    }
    out
}

/// The words of `launch` a suggested issue must not contain: the host, its first label, the
/// user.
pub fn private_words(launch: &Launch) -> Vec<String> {
    let host = crate::hosts::comparable_host(&launch.host);
    let mut words = vec![host.clone()];
    if let Some((first, _)) = host.split_once('.') {
        if first.parse::<u32>().is_err() {
            words.push(first.to_owned());
        }
    }
    words.extend(launch.user.clone());
    words.retain(|word| !word.is_empty());
    words
}

fn shown_unsupported(
    unsupported: &check_profiles::Unsupported,
    private: &[String],
) -> ShownUnsupported {
    let (title, body) = check_profiles::enhancement_issue(unsupported);
    let (title, body) = (scrub(&title, private), scrub(&body, private));
    // Whatever else of the device's text came along (its own name, addresses, users, e-mail
    // addresses, tokens) is masked as presentation mode masks it.
    use crate::evidence::redact::Category;
    let categories: Vec<Category> = Category::ALL
        .into_iter()
        .filter(|category| *category != Category::Custom)
        .collect();
    let masker = crate::present::Masker::new(&categories, &[], private.to_vec(), Vec::new());
    let (title, body) = (masker.text(&title), masker.text(&body));
    ShownUnsupported {
        vendor: unsupported
            .vendor
            .as_deref()
            .map(|v| line(v, MAX_LABEL_CHARS)),
        version: unsupported
            .version
            .as_deref()
            .map(|v| line(v, MAX_LABEL_CHARS)),
        reason: line(&unsupported.reason, MAX_DETAIL_CHARS),
        issue_title: line(&title, MAX_ISSUE_TITLE_CHARS),
        issue_body: issue_body(&body),
    }
}

/// The body of a suggested issue: lines kept, control and invisible characters removed, cut.
fn issue_body(body: &str) -> String {
    let cleaned: String = body
        .chars()
        .filter(|&c| c == '\n' || !crate::cleantext::is_hidden(c))
        .collect();
    crate::cleantext::ellipsize_after(&cleaned, MAX_ISSUE_BODY_CHARS)
}

/// The commands' outputs of one part of a run.
type Outputs = Vec<(String, CommandOutput)>;

impl Job {
    /// Runs it: the master check, the probe, then the enabled checks of the profile found.
    pub fn run(self) -> Outcome {
        self.run_within(MASTER_TIMEOUT, COMMAND_TIMEOUT, RUN_TIMEOUT)
    }

    /// [`Job::run`] with other limits (tests).
    pub fn run_within(self, master: Duration, command: Duration, total: Duration) -> Outcome {
        let deadline = Instant::now() + total;
        let program = &self.target.program;
        // The literal socket of Patina's master for this target (`ssh -G` connects nowhere).
        let resolve = resolve_argv(&self.dir, &self.target);
        let socket = match run_program(program, &resolve, master, MAX_OUTPUT, &self.cancel) {
            Ended::Exit(Some(0), output) => socket_from(&output, &self.dir),
            Ended::Cancelled => return Outcome::Cancelled,
            _ => None,
        };
        let Some(socket) = socket else {
            return Outcome::NoShared;
        };
        match run_program(
            program,
            &master_argv(&socket, &self.target),
            master,
            4096,
            &self.cancel,
        ) {
            Ended::Exit(Some(0), _) => {}
            Ended::Cancelled => return Outcome::Cancelled,
            _ => return Outcome::NoShared,
        }
        let channel = channel_argv(&socket, &self.target);
        let mut shown = Shown::default();
        let mut budget = MAX_COMMANDS;
        let probe = self.profiles.probe_commands();
        let Some(probed) =
            self.run_commands(&channel, &probe, &mut shown, &mut budget, command, deadline)
        else {
            return Outcome::Cancelled;
        };
        let (id, version) = match self.profiles.detect(&probed) {
            Detected::Profile { id, version } => (id, version),
            Detected::Unsupported(unsupported) => {
                shown.unsupported = Some(shown_unsupported(&unsupported, &self.private));
                shown.vendor = unsupported
                    .vendor
                    .as_deref()
                    .map(|v| line(v, MAX_LABEL_CHARS))
                    .unwrap_or_default();
                return Outcome::Done(Box::new(shown));
            }
        };
        let off = self.off.clone();
        let commands = self
            .profiles
            .commands(&id, &|key: &str| !off.iter().any(|o| o == key));
        let Some(outputs) = self.run_commands(
            &channel,
            &commands,
            &mut shown,
            &mut budget,
            command,
            deadline,
        ) else {
            return Outcome::Cancelled;
        };
        let report = self.profiles.evaluate(&id, &outputs);
        shown.profile = line(&report.profile, MAX_LABEL_CHARS);
        shown.vendor = line(&report.vendor, MAX_LABEL_CHARS);
        shown.version = report
            .version
            .as_deref()
            .or(version.as_deref())
            .map(|v| line(v, MAX_LABEL_CHARS));
        shown.items = report
            .items
            .iter()
            .filter(|item| self.off.iter().all(|o| *o != item.key))
            .take(MAX_ITEMS)
            .map(|item| ShownItem {
                key: line(&item.key, MAX_LABEL_CHARS),
                label: line(&item.label, MAX_LABEL_CHARS),
                status: Level::of(&item.status),
                detail: line(&item.detail, MAX_DETAIL_CHARS),
            })
            .collect();
        if let Some(unsupported) = &report.unsupported {
            shown.unsupported = Some(shown_unsupported(unsupported, &self.private));
        }
        Outcome::Done(Box::new(shown))
    }

    /// Runs `commands` one after the other over the master; `None` when the run was ended.
    /// A command the rules refuse, one over the budget and those after the deadline are not
    /// run (they count as no answer).
    fn run_commands(
        &self,
        channel: &[String],
        commands: &[String],
        shown: &mut Shown,
        budget: &mut usize,
        timeout: Duration,
        deadline: Instant,
    ) -> Option<Outputs> {
        let mut outputs = Vec::new();
        for command in commands {
            if self.cancel.is_cancelled() {
                return None;
            }
            if let Err(refusal) = allowed(command, &self.rules) {
                shown.refused.push(refusal_text(command, &refusal));
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if *budget == 0 || left.is_zero() {
                shown.out_of_time |= left.is_zero();
                shown.failed += 1;
                outputs.push((command.clone(), no_answer(true)));
                continue;
            }
            *budget -= 1;
            let mut args = channel.to_vec();
            args.push(command.clone());
            let program = &self.target.program;
            let output =
                match run_program(program, &args, timeout.min(left), MAX_OUTPUT, &self.cancel) {
                    // ssh's own failure (no session, the connection broke) or a signal: nothing
                    // ran for sure, so it is no answer (never an empty, "fine" output).
                    Ended::Exit(Some(255) | None, _) => {
                        shown.failed += 1;
                        no_answer(false)
                    }
                    Ended::Exit(exit, stdout) => CommandOutput {
                        stdout,
                        exit,
                        timed_out: false,
                    },
                    Ended::Cancelled => return None,
                    Ended::TimedOut => {
                        shown.failed += 1;
                        no_answer(true)
                    }
                    Ended::TooLarge | Ended::NotStarted => {
                        shown.failed += 1;
                        no_answer(false)
                    }
                };
            outputs.push((command.clone(), output));
        }
        Some(outputs)
    }
}

fn no_answer(timed_out: bool) -> CommandOutput {
    CommandOutput {
        stdout: String::new(),
        exit: None,
        timed_out,
    }
}

/// The note of a command that was not run.
fn refusal_text(command: &str, refusal: &Refusal) -> String {
    let command = line(command, MAX_LABEL_CHARS);
    let text = match refusal {
        Refusal::NotAllowed(_) => crate::i18n::fill(
            tr("Not run, not a read-only command of the profile: {command}"),
            &[("command", &command)],
        ),
        Refusal::Dangerous(rule) => crate::i18n::fill(
            tr("Not run, the live protection calls it dangerous ({rule}): {command}"),
            &[
                ("command", &command),
                ("rule", &line(rule, MAX_LABEL_CHARS)),
            ],
        ),
    };
    line(&text, MAX_DETAIL_CHARS)
}

/// The address of a new enhancement issue with `title` and `body` (no host data: both come from
/// the profile's `enhancement_issue` and were shown to the user before). The body is cut so the
/// whole address stays within what the browser path takes.
pub fn issue_url(title: &str, body: &str) -> String {
    let start = format!(
        "{ISSUE_URL}?labels=enhancement&title={}&body=",
        encode(&line(title, MAX_ISSUE_TITLE_CHARS))
    );
    let mut url = start.clone();
    for c in body.chars() {
        let mut piece = String::new();
        encode_char(c, &mut piece);
        if url.len() + piece.len() > MAX_ISSUE_URL_CHARS {
            break;
        }
        url.push_str(&piece);
    }
    url
}

/// `text` percent-encoded for a query value (only unreserved characters stay).
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        encode_char(c, &mut out);
    }
    out
}

fn encode_char(c: char, out: &mut String) {
    if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~') {
        out.push(c);
    } else if !crate::cleantext::is_hidden(c) || c == '\n' {
        let mut bytes = [0; 4];
        for byte in c.encode_utf8(&mut bytes).bytes() {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;
    use crate::hosts::lists::ListHost;
    use crate::test_dir::TempDir;

    fn launch(host: &str, user: Option<&str>) -> Launch {
        Launch {
            host: host.to_owned(),
            user: user.map(str::to_owned),
            connect: Connect::Ssh,
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn nothing_is_checked_unless_opted_in() {
        let defaults = Settings::default();
        assert!(defaults.is_off());
        assert!(!opted_in(
            &defaults,
            "web01.example.com",
            Some("ops-day"),
            &[]
        ));
        let settings = Settings {
            hosts: " web-*, db01.example.com ,".to_owned(),
            lists: "ops-day, DNS".to_owned(),
            ..Settings::default()
        };
        assert!(!settings.is_off());
        assert!(opted_in(&settings, "WEB-7.example.com", None, &[]));
        assert!(opted_in(&settings, "root@db01.example.com.", None, &[]));
        assert!(!opted_in(&settings, "db02.example.com", None, &[]));
        // A group by its tab, a list by its members.
        assert!(opted_in(&settings, "x.example.net", Some("OPS-DAY"), &[]));
        let lists = vec![HostList {
            name: "dns".to_owned(),
            hosts: vec![ListHost::from_entry("admin@ns1.example.net")],
            ..HostList::default()
        }];
        assert!(opted_in(&settings, "NS1.example.net", None, &lists));
        assert!(!opted_in(&settings, "ns2.example.net", None, &lists));
        assert!(needs_lists(&settings));
        assert!(!needs_lists(&Settings {
            lists: " , ".to_owned(),
            ..Settings::default()
        }));
    }

    #[test]
    fn checks_switch_on_and_off_by_key() {
        let mut settings = Settings::default();
        assert!(settings.enabled("updates"));
        settings.set_enabled("updates", false);
        settings.set_enabled("updates", false);
        assert_eq!(settings.off, ["updates"]);
        assert!(!settings.enabled("updates"));
        settings.set_enabled("updates", true);
        assert!(settings.off.is_empty());
        // Odd keys are never stored.
        settings.set_enabled("Up dates", false);
        settings.set_enabled("", false);
        assert!(settings.off.is_empty());
        assert!(key_ok("failed_units") && key_ok("junos.alarms-1"));
        assert!(!key_ok(&"a".repeat(49)) && !key_ok("a/b"));
        // The interval stays within its limits.
        for (minutes, seconds) in [(0, 60), (5, 300), (999, 3600)] {
            let settings = Settings {
                interval_minutes: minutes,
                ..Settings::default()
            };
            assert_eq!(settings.interval(), Duration::from_secs(seconds));
        }
    }

    const HEX: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn the_sessions_ride_on_patinas_master_only() {
        let dir = Path::new("/run/user/1000/patina/ssh");
        let web = target(&launch("web01", Some("root"))).unwrap();
        assert_eq!(web.program, "ssh");
        assert_eq!(
            resolve_argv(dir, &web),
            strings(&[
                "-G",
                "-o",
                "ControlPath=/run/user/1000/patina/ssh/%C",
                "-l",
                "root",
                "--",
                "web01"
            ])
        );
        let socket = dir.join(HEX);
        let socket_option = format!("ControlPath={}", socket.display());
        assert_eq!(
            master_argv(&socket, &web),
            strings(&[
                "-O",
                "check",
                "-o",
                &socket_option,
                "-l",
                "root",
                "--",
                "web01"
            ])
        );
        let v6 = target(&launch("[2001:db8::7]", None)).unwrap();
        let args = channel_argv(&socket, &v6);
        assert_eq!(args[args.len() - 2..], ["--", "2001:db8::7"]);
        for option in [
            "BatchMode=yes",
            "ControlMaster=no",
            socket_option.as_str(),
            "PubkeyAuthentication=no",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
            "NumberOfPasswordPrompts=0",
            "ClearAllForwardings=yes",
            "PermitLocalCommand=no",
            "RemoteCommand=none",
            // A connection of its own would go nowhere.
            "ProxyCommand=none",
            "ProxyJump=none",
            "HostName=127.0.0.1",
            "Port=1",
        ] {
            let at = args.iter().position(|arg| arg == option).unwrap();
            assert_eq!(args[at - 1], "-o", "{option}");
        }
        assert!(args.contains(&"-T".to_owned()) && args.contains(&"-n".to_owned()));
        // Never a master of its own, never a control path with tokens.
        assert!(!args.iter().any(|arg| arg.contains("ControlMaster=auto")
            || arg.starts_with("ControlPersist")
            || arg.contains('%')));
        // Names that are not valid, and anything but ssh, are refused.
        for bad in [
            launch("-oProxyCommand=x", None),
            launch("web01", Some("-oUser=x")),
            launch("web 01", None),
            Launch {
                connect: Connect::Tsh,
                ..launch("web01", None)
            },
            Launch {
                connect: Connect::Mosh,
                ..launch("web01", None)
            },
        ] {
            assert!(target(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_the_expanded_socket_in_patinas_folder_is_taken() {
        let dir = Path::new("/run/user/1000/patina/ssh");
        let line = |path: &str| format!("user ops\nhostname web01\ncontrolpath {path}\nport 22\n");
        assert_eq!(
            socket_from(&line(&format!("/run/user/1000/patina/ssh/{HEX}")), dir),
            Some(dir.join(HEX))
        );
        for odd in [
            "/run/user/1000/patina/ssh/%C".to_owned(),
            format!("/run/user/1000/patina/ssh/{}", HEX.to_uppercase()),
            format!("/run/user/1000/patina/ssh/{}", &HEX[1..]),
            format!("/run/user/1000/patina/ssh/../{HEX}"),
            format!("/run/user/1000/patina/sshx/{HEX}"),
            format!("/tmp/{HEX}"),
            "none".to_owned(),
        ] {
            assert_eq!(socket_from(&line(&odd), dir), None, "{odd}");
        }
        assert_eq!(socket_from("user ops\n", dir), None);
    }

    #[test]
    fn the_rules_and_the_live_protection_decide_what_runs() {
        assert_eq!(allowed("cat /proc/loadavg", &[]), Ok(()));
        // Not a command of a profile, or with shell syntax.
        for command in [
            "rm -rf /",
            "cat /proc/loadavg; reboot",
            "cat /proc/loadavg && reboot",
            "cat /proc/loadavg | sh",
            "cat /proc/loadavg $(reboot)",
            "cat `reboot`",
            "cat /proc/loadavg\nreboot",
            "",
        ] {
            assert!(
                matches!(allowed(command, &[]), Err(Refusal::NotAllowed(_))),
                "{command:?}"
            );
        }
        // A command the profile allows but the user's live protection names is never run.
        assert_eq!(
            allowed("cat /proc/loadavg", &strings(&["cat /proc/loadavg"])),
            Err(Refusal::Dangerous("cat /proc/loadavg".to_owned()))
        );
        assert_eq!(
            allowed("df -P", &strings(&["df"])),
            Err(Refusal::Dangerous("df".to_owned()))
        );
    }

    #[test]
    fn the_framework_floor_allows_only_reading_commands_whatever_a_profile_allows() {
        for command in [
            "cat /proc/loadavg;id",
            "cat /proc/loadavg & id",
            "cat /proc/loadavg > /tmp/x",
            "cat < /etc/shadow",
            "echo `id`",
            "echo $(id)",
            "echo ${HOME}",
            "cat /proc/loadavg\nid",
            "cat /proc/loadavg\u{0}",
            "cat\u{202E} /proc/loadavg",
            " ",
            // Configuration modes, writes, shells and package or service changes.
            "configure terminal",
            "conf t",
            "edit",
            "set system host-name x",
            "request system reboot",
            "copy running-config startup-config",
            "write memory",
            "show running-config | redirect flash:x",
            "show configuration | save /tmp/x",
            "df -P | tee /etc/motd",
            "cat /proc/loadavg | sh",
            "cat /proc/loadavg | /bin/bash",
            "apt-get update",
            "apt install nginx",
            "dnf upgrade",
            "zypper refresh",
            "dnf makecache",
            "systemctl stop nginx",
            "systemctl enable --now x",
            "/usr/bin/rm -r /x",
            "SUDO cat /etc/shadow",
            "start shell",
            // What a list of forbidden words would let through.
            "echo reboot | $0",
            "printf x | $SHELL",
            "rm$IFS-r$IFS/x",
            "\"mv\" a b",
            "\\cp a b",
            "exec mv a b",
            "env cp a b",
            "xargs rm",
            "find / -delete",
            "sed -i s/a/b/ /etc/hosts",
            "truncate -s 0 /var/log/x",
            "crontab -r",
            "iptables -F",
            "ip link set eth0 down",
            "systemctl reload nginx",
            "systemctl kill nginx",
            "systemctl daemon-reload",
            "systemctl -H other list-units",
            "configu t",
            "wri",
            "cop run st",
            "relo",
            "del flash:x",
            "req sys reb",
            "sta sh",
            "execute reboot",
            "/system reboot",
            "run bash",
            "clock set 10:00:00 1 Jan 2030",
            "sh ver",
            "show version | sh",
            "show version | redirect flash:x",
            "show version | tee x",
            "show version |",
            "cat /etc/shadow",
            "cat /proc/../etc/shadow",
            "cat",
            "dnf check-update",
            "dnf -C --refresh check-update",
            "dnf -C install x",
            "yum -C --setopt=x=y list",
            "zypper list-updates",
            "zypper --no-refresh install x",
            "pacman -Syu",
            "pacman -Sy",
            "apt list --upgradable -o Dir::Etc=x",
            "apt-get -s upgrade",
            "/opt/vyatta/bin/vyatta-op-cmd-wrapper configure",
            "mca-cli-op set-inform x",
        ] {
            assert!(floor(command).is_some(), "{command:?}");
        }
        assert!(floor(&"a".repeat(513)).is_some());
        for command in [
            "show interfaces terse | no-more",
            "show version",
            "cat /proc/loadavg",
            "show log | include ^Gi.*up$",
            "show interfaces status | include disabled",
            "display interface brief",
            "show system uptime",
            "systemctl --failed --no-legend --plain",
            "apt list --upgradable",
            "dnf -C check-update",
            "zypper --no-refresh list-updates",
            "df -P",
            "who -b",
            "uptime -s",
            "cat /proc/uptime /etc/os-release",
            "systemctl list-units --state=failed --no-legend",
            "systemctl is-system-running",
            "yum --cacheonly -q list --upgrades",
            "pacman -Qu",
            "/opt/vyatta/bin/vyatta-op-cmd-wrapper show interfaces",
            "mca-cli-op info",
            "get system status",
            "show interfaces | i up",
            "show log | last 20",
        ] {
            assert_eq!(floor(command), None, "{command:?}");
        }
    }

    #[test]
    fn the_suggested_issue_never_names_the_host_or_the_user() {
        let words = private_words(&launch("SW01.dc1.example.net", Some("netops")));
        assert_eq!(words, ["sw01.dc1.example.net", "sw01", "netops"]);
        assert_eq!(
            scrub("Device sw01 (SW01.DC1.example.net), user NetOps: Ü", &words),
            "Device <host> (<host>), user <host>: Ü"
        );
        // An address's first number is no name of its own.
        assert_eq!(private_words(&launch("192.0.2.7", None)), ["192.0.2.7"]);
        let shown = shown_unsupported(
            &check_profiles::Unsupported {
                vendor: Some("sw01 AcmeOS".to_owned()),
                version: Some("9.1".to_owned()),
                reason: "netops@sw01 said hello".to_owned(),
            },
            &words,
        );
        assert!(!shown.issue_title.to_lowercase().contains("sw01"));
        assert!(!shown.issue_body.to_lowercase().contains("sw01"));
        assert!(!shown.issue_body.to_lowercase().contains("netops"));
        // Other names and addresses from the device are masked too.
        let shown = shown_unsupported(
            &check_profiles::Unsupported {
                vendor: Some("AcmeOS".to_owned()),
                version: Some("9.1".to_owned()),
                reason: "core-sw7.dc1.example.net 192.0.2.44 admin@example.org".to_owned(),
            },
            &words,
        );
        for secret in ["core-sw7", "192.0.2.44", "admin@example.org"] {
            assert!(!shown.issue_body.contains(secret), "{}", shown.issue_body);
        }
        assert!(shown.issue_body.contains("AcmeOS"));
    }

    #[test]
    fn device_output_loses_control_characters() {
        let raw = b"ok\x1b]52;c;aGk=\x07\r\nnext\tcol\x00\xff\xe2\x80\xaeend";
        let clean = clean_output(raw);
        assert_eq!(clean, "ok]52;c;aGk=\nnext\tcol\u{FFFD}end");
        assert!(!clean
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'));
    }

    #[test]
    fn the_issue_address_is_encoded_and_bounded() {
        let url = issue_url(
            "Connection checks: support Acme OS",
            "Vendor: Acme\nVersion: 1.2 & more",
        );
        assert!(url.starts_with(
            "https://github.com/chrweiss123/patina/issues/new?labels=enhancement&title=Connection%20checks%3A%20support%20Acme%20OS&body=Vendor%3A%20Acme%0AVersion%3A%201.2%20%26%20more"
        ));
        crate::links::validate_link(&url).unwrap();
        let long = issue_url(&"t".repeat(500), &"ä".repeat(5000));
        assert!(long.len() <= MAX_ISSUE_URL_CHARS, "{}", long.len());
        crate::links::validate_link(&long).unwrap();
        // Hidden characters never reach the address.
        let odd = issue_url("a\u{202E}b", "c\u{0007}d\u{200B}");
        assert!(odd.ends_with("title=ab&body=cd"), "{odd}");
    }

    /// A fake ssh: records each call's arguments (one file per call) and answers like a server
    /// from `replies` (command → script line), `master` decides the `-O check`.
    fn fake_ssh(dir: &TempDir, master: &str, replies: &[(&str, &str)]) -> String {
        let path = dir.0.join("ssh");
        let mut script = String::from(
            "#!/bin/sh\nd=\"$(dirname \"$0\")\"\nn=$(ls \"$d\" | grep -c '^call')\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"$d/call$n\"\n",
        );
        // `-G`: the configuration with the control path expanded, as ssh prints it.
        script.push_str(&format!(
            "if [ \"$1\" = \"-G\" ]; then for a in \"$@\"; do case \"$a\" in ControlPath=*) p=\"${{a#ControlPath=}}\"; echo \"controlpath ${{p%/%C}}/{HEX}\";; esac; done; exit 0; fi\n"
        ));
        script.push_str(&format!("if [ \"$1\" = \"-O\" ]; then {master}; fi\n"));
        script.push_str("for last in \"$@\"; do :; done\ncase \"$last\" in\n");
        for (command, reply) in replies {
            script.push_str(&format!("  '{command}') {reply} ;;\n"));
        }
        script.push_str("  *) exit 127 ;;\nesac\n");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    }

    fn calls(dir: &TempDir) -> Vec<Vec<String>> {
        let mut calls = Vec::new();
        for n in 0.. {
            let Ok(text) = fs::read_to_string(dir.0.join(format!("call{n}"))) else {
                break;
            };
            calls.push(text.lines().map(str::to_owned).collect());
        }
        calls
    }

    fn job(program: &str, rules: &[&str], off: &[&str]) -> Job {
        let host = launch("web01.example.com", Some("ops"));
        let mut target = target(&host).unwrap();
        target.program = program.to_owned();
        Job {
            target,
            dir: PathBuf::from("/run/user/1000/patina/ssh"),
            profiles: Arc::new(Profiles::load(None).0),
            off: strings(off),
            rules: strings(rules),
            cancel: Cancel::default(),
            private: private_words(&host),
        }
    }

    const LINUX: [(&str, &str); 6] = [
        ("uname -s", "echo Linux"),
        ("systemctl --failed --no-legend --plain", "echo 'nginx.service loaded failed failed nginx'"),
        ("cat /proc/loadavg", "echo '0.42 0.30 0.20 1/123 4567'"),
        ("df -P", "printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\n/dev/sda1 100 91 9 91%% /\\n'"),
        ("cat /proc/uptime", "echo '172800.5 100.0'"),
        ("apt list --upgradable", "printf 'Listing...\\nbash/stable 5.2 amd64 [upgradable from: 5.1]\\n'"),
    ];

    #[test]
    fn a_run_checks_the_master_then_probes_then_runs_the_checks() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, "exit 0", &LINUX);
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run() else {
            panic!("no result");
        };
        let states: Vec<(&str, Level)> = shown
            .items
            .iter()
            .map(|item| (item.key.as_str(), item.status))
            .collect();
        assert_eq!(
            states,
            [
                ("failed_units", Level::Bad),
                ("load", Level::Ok),
                ("filesystems", Level::Warn),
                ("last_reboot", Level::Ok),
                ("updates", Level::Warn),
            ]
        );
        assert_eq!(shown.worst(), Level::Bad);
        assert_eq!(shown.failed, 0);
        let calls = calls(&dir);
        assert_eq!(calls.len(), 8);
        assert_eq!(calls[0][0], "-G");
        assert_eq!(&calls[1][..2], ["-O", "check"]);
        let socket = format!("ControlPath=/run/user/1000/patina/ssh/{HEX}");
        assert_eq!(calls[1][3], socket);
        // Every session: Patina's options, the validated target, the command as one argument.
        for call in &calls[2..] {
            assert_eq!(&call[..CHANNEL_OPTIONS.len()], CHANNEL_OPTIONS);
            assert!(call.contains(&socket), "{call:?}");
            let n = call.len();
            assert_eq!(
                &call[n - 5..n - 1],
                ["-l", "ops", "--", "web01.example.com"]
            );
        }
        assert_eq!(calls[2].last().unwrap(), "uname -s");
        assert_eq!(calls[7].last().unwrap(), "apt list --upgradable");
    }

    #[test]
    fn without_patinas_master_nothing_runs() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, "exit 255", &LINUX);
        assert_eq!(job(&ssh, &[], &[]).run(), Outcome::NoShared);
        assert_eq!(
            calls(&dir).len(),
            2,
            "only the socket lookup and the master check"
        );
        // A missing ssh is the same.
        assert_eq!(
            job("/nonexistent/patina-test-ssh", &[], &[]).run(),
            Outcome::NoShared
        );
    }

    #[test]
    fn switched_off_and_refused_checks_do_not_run() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, "exit 0", &LINUX);
        let Outcome::Done(shown) = job(&ssh, &["df"], &["updates", "load"]).run() else {
            panic!("no result");
        };
        let keys: Vec<&str> = shown.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["failed_units", "last_reboot"]);
        assert_eq!(shown.refused.len(), 1);
        assert!(shown.refused[0].contains("df -P"), "{:?}", shown.refused);
        let run: Vec<String> = calls(&dir)
            .iter()
            .skip(2)
            .map(|call| call.last().unwrap().clone())
            .collect();
        assert_eq!(
            run,
            [
                "uname -s",
                "systemctl --failed --no-legend --plain",
                "cat /proc/uptime"
            ]
        );
    }

    #[test]
    fn slow_and_flooding_commands_are_cut_off() {
        let dir = TempDir::for_programs();
        let mut replies = LINUX.to_vec();
        replies[2] = ("cat /proc/loadavg", "exec sleep 30");
        replies[3] = ("df -P", "head -c 200000 /dev/zero");
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let started = Instant::now();
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run_within(
            Duration::from_secs(5),
            Duration::from_millis(500),
            Duration::from_secs(20),
        ) else {
            panic!("no result");
        };
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(shown.failed, 2);
        let state = |key: &str| {
            shown
                .items
                .iter()
                .find(|item| item.key == key)
                .unwrap()
                .status
        };
        assert_eq!(state("load"), Level::Unknown);
        assert_eq!(state("filesystems"), Level::Unknown);
        assert_eq!(state("failed_units"), Level::Bad);
    }

    #[test]
    fn a_session_ssh_could_not_open_is_no_answer() {
        let dir = TempDir::for_programs();
        let mut replies = LINUX.to_vec();
        replies[1].1 = "exit 255";
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run() else {
            panic!("no result");
        };
        assert_eq!(shown.failed, 1);
        let state = |key: &str| {
            shown
                .items
                .iter()
                .find(|item| item.key == key)
                .unwrap()
                .status
        };
        // Never an empty and so "fine" list of failed units.
        assert_eq!(state("failed_units"), Level::Unknown);
        assert_ne!(shown.worst(), Level::Ok);
    }

    #[test]
    fn the_whole_run_has_a_time_limit() {
        let dir = TempDir::for_programs();
        let mut replies = LINUX.to_vec();
        for reply in &mut replies[1..] {
            reply.1 = "exec sleep 30";
        }
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let started = Instant::now();
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run_within(
            Duration::from_secs(5),
            Duration::from_secs(5),
            Duration::from_millis(1500),
        ) else {
            panic!("no result");
        };
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(shown.out_of_time);
        assert!(shown.items.iter().all(|item| item.status == Level::Unknown));
    }

    #[test]
    fn a_closed_pane_ends_the_run_at_once() {
        let dir = TempDir::for_programs();
        let mut replies = LINUX.to_vec();
        replies[1].1 = "exec sleep 30";
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let job = job(&ssh, &[], &[]);
        let cancel = job.cancel.clone();
        let started = Instant::now();
        let worker = std::thread::spawn(move || job.run());
        std::thread::sleep(Duration::from_millis(300));
        cancel.cancel();
        assert_eq!(worker.join().unwrap(), Outcome::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_unknown_device_gets_the_suggested_issue() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(
            &dir,
            "exit 0",
            &[("uname -s", "printf 'AcmeOS\\033[31m\\n'")],
        );
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run() else {
            panic!("no result");
        };
        let unsupported = shown.unsupported.clone().unwrap();
        assert_eq!(unsupported.vendor.as_deref(), Some("AcmeOS[31m"));
        assert!(unsupported.issue_title.contains("AcmeOS"));
        assert!(!unsupported.issue_body.contains("web01"));
        assert_eq!(shown.worst(), Level::Unknown);
        // Only the probe ran.
        assert_eq!(calls(&dir).len(), 3);
    }

    #[test]
    fn device_text_is_cleaned_and_cut_for_the_card() {
        let long = format!("\u{1b}[2J{}\u{202E}", "x".repeat(5000));
        let shown = shown_unsupported(
            &check_profiles::Unsupported {
                vendor: Some(long.clone()),
                version: Some("1\n2\r\u{7}".to_owned()),
                reason: long.clone(),
            },
            &[],
        );
        for text in [
            shown.vendor.as_deref().unwrap(),
            shown.version.as_deref().unwrap(),
            &shown.reason,
            &shown.issue_title,
        ] {
            assert!(
                text.chars().count() <= MAX_DETAIL_CHARS + 1,
                "{}",
                text.len()
            );
            assert!(!text.chars().any(crate::cleantext::is_hidden), "{text:?}");
        }
        assert_eq!(shown.version.as_deref(), Some("1 2"));
        assert!(shown.issue_body.chars().count() <= MAX_ISSUE_BODY_CHARS + 1);
        assert!(!shown
            .issue_body
            .chars()
            .any(|c| c != '\n' && crate::cleantext::is_hidden(c)));
    }
}
