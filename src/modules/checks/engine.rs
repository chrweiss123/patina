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
//!   allow rules (`profiles::validate_command`) and the live protection: a command that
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

use crate::cleantext::{one_line_max, same_name};
use crate::connection::Launch;
use crate::hosts::lists::HostList;
use crate::i18n::tr;
use crate::modules::checks::profiles::{self, CommandOutput, Detected, Profiles, Status};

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
/// Most bytes read of one command's output; more counts as no answer (the profiles read the
/// first 1 MiB; `cat /proc/cpuinfo` of a large server or `show interfaces` of a large switch
/// is several hundred KiB).
pub const MAX_OUTPUT: usize = 1024 * 1024;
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
pub const CHANNEL_OPTIONS: [&str; 38] = [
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
    "-o",
    "Tunnel=no",
    "-o",
    "EscapeChar=none",
];

/// Options of OpenSSH 8.7 and newer, added when `ssh -G` shows that this ssh knows them (an
/// older one would end at an unknown option): a session that runs the command, does not go to
/// the background and reads nothing, whatever the user's configuration says.
pub const NEW_CHANNEL_OPTIONS: [&str; 6] = [
    "-o",
    "SessionType=default",
    "-o",
    "ForkAfterAuthentication=no",
    "-o",
    "StdinNull=yes",
];

/// Whether the output of [`resolve_argv`] comes from an ssh that knows
/// [`NEW_CHANNEL_OPTIONS`].
pub fn knows_new_options(output: &str) -> bool {
    output.lines().any(|line| line.starts_with("sessiontype "))
}

/// Whether the ssh of `target` knows [`NEW_CHANNEL_OPTIONS`] (`ssh -G` connects nowhere); a
/// session without a shared connection asks before it sends them.
pub(crate) fn ssh_knows_new_options(target: &Target, cancel: &Cancel) -> bool {
    let mut args = vec!["-G".to_owned()];
    args.extend(target.args.iter().cloned());
    matches!(
        run_program(&target.program, &args, MASTER_TIMEOUT, MAX_OUTPUT, cancel),
        Ended::Exit(Some(0), output) if knows_new_options(&output)
    )
}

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
    /// System state when connecting (see `state.rs`): for which hosts it runs by itself.
    pub state_mode: crate::modules::checks::state::Mode,
    /// Host name patterns (as `hosts`) of the mode "for host patterns".
    pub state_hosts: String,
    /// The state checks that are switched on (keys of `state::Check`).
    pub state_checks: Vec<String>,
    /// File systems above this many percent are flagged.
    pub state_fs: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hosts: String::new(),
            lists: String::new(),
            interval_minutes: INTERVAL_MINUTES.0,
            off: Vec::new(),
            state_mode: crate::modules::checks::state::Mode::Off,
            state_hosts: String::new(),
            state_checks: crate::modules::checks::state::Check::ALL
                .iter()
                .map(|check| check.key().to_owned())
                .collect(),
            state_fs: crate::modules::checks::state::FS_THRESHOLD.0,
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
#[cfg(test)]
pub fn opted_in(settings: &Settings, host: &str, group: Option<&str>, lists: &[HostList]) -> bool {
    opted_in_with(settings, host, group, lists, &[])
}

/// [`opted_in`] with the labels of the host in the inventory (`tag:x`, `group:y`, see
/// `broadcast_filter::labels_of`): an entry of `settings.hosts` written `tag:x` or `group:y`
/// opts in the hosts with that label.
pub fn opted_in_with(
    settings: &Settings,
    host: &str,
    group: Option<&str>,
    lists: &[HostList],
    labels: &[String],
) -> bool {
    let by_pattern = |pattern: &str| match crate::modules::broadcast::filter::label_of(
        &pattern.to_lowercase(),
    ) {
        Some(label) => labels.contains(&label),
        None => crate::snippet_scope::host_matches(pattern, host),
    };
    if entries(&settings.hosts).any(by_pattern) {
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
    if !launch.connect.is_ssh() {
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

/// `ssh <CHANNEL_OPTIONS> [NEW_CHANNEL_OPTIONS] -o ControlPath=<socket> <FALLBACK_OPTIONS>
/// [-l user] -- host`: the start of every check session; the command goes after it as one
/// argument.
pub fn channel_argv(socket: &Path, target: &Target, new_options: bool) -> Vec<String> {
    let mut args: Vec<String> = CHANNEL_OPTIONS.iter().map(|o| (*o).to_owned()).collect();
    if new_options {
        args.extend(NEW_CHANNEL_OPTIONS.iter().map(|o| (*o).to_owned()));
    }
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

/// Longest command sent, in bytes.
const MAX_COMMAND_CHARS: usize = 512;

/// Whether `command` may run, checked right before it runs: the framework's own floor
/// ([`floor`]), the profiles' command rule (`profiles::validate_command`, the same one a
/// profile file is checked with when it is loaded), then the live protection with the built-in
/// rules and the user's own `rules` (a command either list names is never run).
pub fn allowed(command: &str, rules: &[String]) -> Result<(), Refusal> {
    if let Some(why) = floor(command) {
        return Err(Refusal::NotAllowed(why.to_owned()));
    }
    profiles::validate_command(command).map_err(Refusal::NotAllowed)?;
    let builtin = crate::config::default_confirm_commands();
    if let Some(rule) = crate::guard::dangerous(command, &builtin)
        .or_else(|| crate::guard::dangerous(command, rules))
    {
        return Err(Refusal::Dangerous(rule));
    }
    Ok(())
}

/// The first words a check command may start with: the read-only verbs of
/// `profiles::validate_command` (which then decides about every argument).
const VERBS: [&str; 16] = [
    "show",
    "display",
    profiles::VYATTA_WRAPPER,
    "cat",
    "systemctl",
    "df",
    "uptime",
    "uname",
    "who",
    "nproc",
    "free",
    "apt",
    "dnf",
    "yum",
    "pacman",
    "ip",
];

/// Words the floor refuses anywhere in a command (compared without case): what changes or acts
/// on a device or a service, or reaches elsewhere.
const FLOOR_FORBIDDEN: [&str; 38] = [
    "configure",
    "conf",
    "config",
    "set",
    "delete",
    "del",
    "commit",
    "write",
    "wr",
    "copy",
    "request",
    "reload",
    "reboot",
    "reset",
    "clear",
    "debug",
    "install",
    "update",
    "upgrade",
    "remove",
    "add",
    "shell",
    "start",
    "stop",
    "restart",
    "kill",
    "exec",
    "run",
    "edit",
    "load",
    "save",
    "undo",
    "isolate",
    "enable",
    "disable",
    "flush",
    "netns",
    "system-view",
];

/// The floor every command must pass besides `profiles::validate_command`, kept apart
/// from it on purpose: the remote side hands the command to a shell or a device's command line,
/// so a mistake in the profile rule must not be enough to run something else. One line of
/// printable ASCII without any shell syntax (no chaining, pipes, substitution, redirection,
/// quoting, globs, comments or variables), no word that changes something
/// ([`FLOOR_FORBIDDEN`]), a first word from [`VERBS`] and, per verb, only arguments that read
/// ([`floor_args`]). `None`: it passes.
pub fn floor(command: &str) -> Option<&'static str> {
    if command.trim().is_empty() || command.len() > MAX_COMMAND_CHARS {
        return Some("empty or too long");
    }
    if !command.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {
        return Some("control, invisible or non-ASCII characters");
    }
    if command.contains([
        ';', '&', '|', '`', '$', '>', '<', '\'', '"', '\\', '(', ')', '{', '}', '[', ']', '*', '?',
        '~', '#', '!', '%', '^',
    ]) {
        return Some("shell syntax");
    }
    let words: Vec<&str> = command.split(' ').filter(|word| !word.is_empty()).collect();
    if words.iter().any(|word| {
        FLOOR_FORBIDDEN
            .iter()
            .any(|bad| bad.eq_ignore_ascii_case(word))
    }) {
        return Some("a word that changes something");
    }
    let Some((first, rest)) = words.split_first() else {
        return Some("empty or too long");
    };
    if !VERBS.contains(first) {
        return Some("not a command that only reads");
    }
    if !floor_args(first, rest) {
        return Some("arguments that do not only read");
    }
    None
}

/// The arguments the floor lets each verb have (the profile rule then narrows them further).
fn floor_args(verb: &str, args: &[&str]) -> bool {
    let options = || args.iter().filter(|a| a.starts_with('-'));
    let words = || args.iter().filter(|a| !a.starts_with('-'));
    match verb {
        // A device's command line: words only, no options (`display -write` is ImageMagick).
        "show" | "display" => !args.is_empty() && options().next().is_none(),
        profiles::VYATTA_WRAPPER => args.first() == Some(&"show") && options().next().is_none(),
        "cat" => !args.is_empty() && args.iter().all(|path| READABLE_FILES.contains(path)),
        "systemctl" => {
            words().all(|w| matches!(*w, "list-units" | "is-system-running"))
                && options().all(|o| {
                    o.starts_with("--") && !o.starts_with("--host") && !o.starts_with("--machine")
                })
        }
        "uptime" | "uname" | "who" | "nproc" | "free" => words().next().is_none(),
        // File system types after -x/-t, never a path.
        "df" => !args.iter().any(|a| a.contains('/')),
        "apt" => args == ["list", "--upgradable"],
        "dnf" | "yum" => {
            options().any(|o| matches!(*o, "-C" | "--cacheonly"))
                && options().all(|o| {
                    matches!(
                        *o,
                        "-C" | "--cacheonly"
                            | "-q"
                            | "--quiet"
                            | "--upgrades"
                            | "--security"
                            | "--bugfix"
                    )
                })
                && words().all(|w| matches!(*w, "check-update" | "list" | "updateinfo" | "updates"))
        }
        "pacman" => matches!(args, ["-Qu"] | ["-Qqu"]),
        "ip" => {
            let mut rest = args
                .iter()
                .skip_while(|a| matches!(**a, "-o" | "-s" | "-br" | "-brief" | "-d" | "-4" | "-6"));
            let object = rest.next();
            let tail: Vec<&&str> = rest.collect();
            object.is_some_and(|o| matches!(*o, "link" | "addr" | "address" | "route" | "neigh"))
                && tail.len() <= 3
                && tail.first().is_none_or(|w| matches!(**w, "show" | "list"))
                // A name or address after `show`: no option, no word the remote shell would
                // treat specially (`=ls` of zsh, `+x`), no `..`.
                && tail.iter().skip(1).all(|w| {
                    w.starts_with(|c: char| c.is_ascii_alphanumeric() || c == ':')
                        && !w.contains("..")
                })
        }
        _ => false,
    }
}

/// The files `cat` may show: small status files, named one by one (a prefix like `/proc/`
/// would take `/proc/self/root/…`, any file, or `/proc/kmsg`, which a read consumes).
const READABLE_FILES: [&str; 19] = [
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

/// Device output made safe for the profile: invalid UTF-8 replaced, control and invisible
/// characters removed except line breaks and tabs, `\r\n` read as a line break.
pub fn clean_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.chars()
        .filter(|&c| c == '\n' || c == '\t' || !crate::cleantext::is_hidden(c))
        .collect()
}

/// Whether `text` holds the prompt of a pager (`--More--`, `---- More ----`, `<--- More --->`,
/// `---(more 12%)---`, `-- MORE --`, "Press any key to continue", `(END)`): the output stopped
/// there for want of a key, so it is not complete and must not be read as if it were.
pub fn paged(text: &str) -> bool {
    text.lines().any(|line| {
        let squeezed: String = line
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        line.trim() == "(END)"
            || [
                "--more--",
                "--(more",
                "pressanykey",
                "presskeytocontinue",
                "pressentertocontinue",
                "pressreturntocontinue",
                "hitanykey",
            ]
            .iter()
            .any(|marker| squeezed.contains(marker))
    })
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
pub(crate) enum Ended {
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
    run_program_with(program, args, timeout, max, cancel, false)
}

/// [`run_program`]; with `stderr` the error output of the program (at most `max` bytes more)
/// follows the output in what is returned.
pub(crate) fn run_program_with(
    program: &str,
    args: &[String],
    timeout: Duration,
    max: usize,
    cancel: &Cancel,
    stderr: bool,
) -> Ended {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .process_group(0);
    let Ok(mut child) = crate::subprocess::retry_busy(|| command.spawn()) else {
        return Ended::NotStarted;
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Ended::NotStarted;
    };
    let errors = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = (&mut err).take(64 << 10).read_to_end(&mut bytes);
            bytes
        })
    });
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
    let mut bytes = match read {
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
            Ok(Some(status)) => {
                if let Some(errors) = errors {
                    if let Ok(more) = errors.join() {
                        if !more.is_empty() {
                            bytes.extend_from_slice(b"\n[stderr]\n");
                            bytes.extend_from_slice(&more);
                        }
                    }
                }
                return Ended::Exit(status.code(), clean_output(&bytes));
            }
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

/// How one read command of the AI agent ended over a pane's shared connection.
#[derive(Debug, PartialEq, Eq)]
pub enum Remote {
    /// No master of Patina's for the host: nothing ran.
    NoShared,
    /// The exit code (`None`: a signal) and what it printed (output, then its error output
    /// after a `[stderr]` line), cleaned.
    Done(Option<i32>, String),
    TimedOut,
    TooLarge,
    Cancelled,
    /// ssh could not use the master (exit code 255), or could not start.
    NoAnswer,
}

/// Runs `command` (one line that `ai::classify` wrote) as one more session of the pane's
/// shared connection, the way a check does (see the module documentation): no login of its
/// own is possible, nothing is installed, the visible session is not touched.
pub fn exec_agent(
    target: &Target,
    dir: &Path,
    command: &str,
    timeout: Duration,
    max: usize,
    cancel: &Cancel,
) -> Remote {
    let program = &target.program;
    let resolve = resolve_argv(dir, target);
    let (socket, new_options) =
        match run_program(program, &resolve, MASTER_TIMEOUT, MAX_OUTPUT, cancel) {
            Ended::Exit(Some(0), output) => (socket_from(&output, dir), knows_new_options(&output)),
            Ended::Cancelled => return Remote::Cancelled,
            _ => (None, false),
        };
    let Some(socket) = socket else {
        return Remote::NoShared;
    };
    match run_program(
        program,
        &master_argv(&socket, target),
        MASTER_TIMEOUT,
        4096,
        cancel,
    ) {
        Ended::Exit(Some(0), _) => {}
        Ended::Cancelled => return Remote::Cancelled,
        _ => return Remote::NoShared,
    }
    let mut args = channel_argv(&socket, target, new_options);
    args.push(command.to_owned());
    match run_program_with(program, &args, timeout, max, cancel, true) {
        Ended::Exit(Some(255) | None, _) | Ended::NotStarted => Remote::NoAnswer,
        Ended::Exit(exit, text) => Remote::Done(exit, text),
        Ended::TimedOut => Remote::TimedOut,
        Ended::TooLarge => Remote::TooLarge,
        Ended::Cancelled => Remote::Cancelled,
    }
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
    /// A probe command was refused or got no answer: the device was not recognised and no
    /// check ran.
    pub undetected: bool,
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

/// An item's state (`profiles::Status`, kept here so the app needs nothing else).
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
    /// The worst state of the items (`Unknown` without any, for an unsupported device or one
    /// that was not recognised).
    pub fn worst(&self) -> Level {
        if self.unsupported.is_some() || self.undetected {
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

fn shown_unsupported(unsupported: &profiles::Unsupported, private: &[String]) -> ShownUnsupported {
    let (title, body) = profiles::enhancement_issue(unsupported);
    let (title, body) = (scrub(&title, private), scrub(&body, private));
    // Whatever else of the device's text came along (its own name, addresses, users, e-mail
    // addresses, tokens) is masked as presentation mode masks it.
    use crate::modules::case::evidence::redact::Category;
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

/// What became of one command of a run.
enum Fate {
    /// The device answered (its output may still be an error message).
    Answer(CommandOutput),
    /// The rules or the live protection refused it: it was not sent.
    Refused,
    /// No answer: ssh could not use the master, the time or output limit was hit, or the run
    /// was out of time or commands.
    NoAnswer { timed_out: bool },
    /// The run was ended.
    Cancelled,
}

/// The ssh calls of one run: a check session, and the master check that tells whether an exit
/// code 255 came from ssh or from the device.
struct Session {
    channel: Vec<String>,
    master: Vec<String>,
    master_timeout: Duration,
    command_timeout: Duration,
    deadline: Instant,
}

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
        let (socket, new_options) =
            match run_program(program, &resolve, master, MAX_OUTPUT, &self.cancel) {
                Ended::Exit(Some(0), output) => {
                    (socket_from(&output, &self.dir), knows_new_options(&output))
                }
                Ended::Cancelled => return Outcome::Cancelled,
                _ => (None, false),
            };
        let Some(socket) = socket else {
            return Outcome::NoShared;
        };
        let session = Session {
            channel: channel_argv(&socket, &self.target, new_options),
            master: master_argv(&socket, &self.target),
            master_timeout: master,
            command_timeout: command,
            deadline,
        };
        match run_program(program, &session.master, master, 4096, &self.cancel) {
            Ended::Exit(Some(0), _) => {}
            Ended::Cancelled => return Outcome::Cancelled,
            _ => return Outcome::NoShared,
        }
        let mut shown = Shown::default();
        let mut budget = MAX_COMMANDS;
        // The probes one by one, in the profiles' order, until one profile is certain: a Linux
        // host never gets the `show`/`display` probes of the network devices. A probe that is
        // refused or gets no answer ends the detection (the next probes are for other devices).
        let mut probed: Outputs = Vec::new();
        let probes = self.profiles.probe_commands();
        let mut detected = None;
        for command in &probes {
            match self.run_one(&session, command, &mut shown, &mut budget, true) {
                Fate::Answer(output) => probed.push((command.clone(), output)),
                Fate::Cancelled => return Outcome::Cancelled,
                Fate::Refused | Fate::NoAnswer { .. } => {
                    shown.undetected = true;
                    return Outcome::Done(Box::new(shown));
                }
            }
            detected = self.profiles.detect_so_far(&probed);
            if detected.is_some() {
                break;
            }
        }
        let detected = detected.unwrap_or_else(|| self.profiles.detect(&probed));
        let (id, version) = match detected {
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
        let enabled = |key: &str| !self.off.iter().any(|o| o == key);
        let mut outputs: Outputs = Vec::new();
        // What became of each command that got no answer: the checks it serves are shown as
        // unknown with the reason (never left out, never fine).
        let mut missing: Vec<(String, String)> = Vec::new();
        for command in self.profiles.commands(&id, &enabled) {
            // A probe's answer of a moment ago is used again (`show version` and the like),
            // unless it came without an exit code from a command of a shell (see `run_one`).
            let cli = profiles::cli_command(&command);
            if let Some((_, output)) = probed
                .iter()
                .find(|(probe, output)| *probe == command && (cli || output.exit.is_some()))
            {
                outputs.push((command, output.clone()));
                continue;
            }
            let why = match self.run_one(&session, &command, &mut shown, &mut budget, cli) {
                Fate::Answer(output) => {
                    outputs.push((command, output));
                    continue;
                }
                Fate::Cancelled => return Outcome::Cancelled,
                Fate::Refused => tr("Not run (see the note below)."),
                Fate::NoAnswer { timed_out: true } => tr("No answer in time."),
                Fate::NoAnswer { timed_out: false } => tr("No answer."),
            };
            missing.push((command, why.to_owned()));
        }
        let report = self.profiles.evaluate(&id, &outputs);
        shown.profile = line(&report.profile, MAX_LABEL_CHARS);
        shown.vendor = line(&report.vendor, MAX_LABEL_CHARS);
        shown.version = report
            .version
            .as_deref()
            .or(version.as_deref())
            .map(|v| line(v, MAX_LABEL_CHARS));
        let labels = self.profiles.checks(&id);
        let mut items: Vec<ShownItem> = Vec::new();
        for (key, command) in self.profiles.check_commands(&id) {
            if !enabled(&key) || items.iter().any(|item| item.key == key) {
                continue;
            }
            let found = report.items.iter().find(|item| item.key == key);
            let item = match (found, missing.iter().find(|(c, _)| *c == command)) {
                (Some(item), _) => ShownItem {
                    key: line(&item.key, MAX_LABEL_CHARS),
                    label: line(&item.label, MAX_LABEL_CHARS),
                    status: Level::of(&item.status),
                    detail: line(&item.detail, MAX_DETAIL_CHARS),
                },
                // A check without a result: unknown, with what became of its command.
                (None, why) => ShownItem {
                    key: line(&key, MAX_LABEL_CHARS),
                    label: labels
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, label)| line(label, MAX_LABEL_CHARS))
                        .unwrap_or_else(|| line(&key, MAX_LABEL_CHARS)),
                    status: Level::Unknown,
                    detail: why.map_or_else(|| tr("No result.").to_owned(), |(_, why)| why.clone()),
                },
            };
            items.push(item);
        }
        items.truncate(MAX_ITEMS);
        shown.items = items;
        if let Some(unsupported) = &report.unsupported {
            shown.unsupported = Some(shown_unsupported(unsupported, &self.private));
        }
        Outcome::Done(Box::new(shown))
    }

    /// Runs one command over the master, if the rules let it and the run has time and commands
    /// left. Exit code 255 is ssh's own failure (no session, the connection broke), so it is no
    /// answer and never an empty, "fine" output; but a device that sends no exit code at all
    /// also ends in 255. With `no_exit_code` (a probe, or a command of a device's command line)
    /// an output with 255 therefore counts, without an exit code, when the master is still
    /// there afterwards. An empty one never does: a session ssh could not open has none. A
    /// shell always sends an exit code, so for its commands 255 is never an answer (a cut
    /// output must not look complete).
    fn run_one(
        &self,
        session: &Session,
        command: &str,
        shown: &mut Shown,
        budget: &mut usize,
        no_exit_code: bool,
    ) -> Fate {
        if self.cancel.is_cancelled() {
            return Fate::Cancelled;
        }
        if let Err(refusal) = allowed(command, &self.rules) {
            shown.refused.push(refusal_text(command, &refusal));
            return Fate::Refused;
        }
        let left = session.deadline.saturating_duration_since(Instant::now());
        if *budget == 0 || left.is_zero() {
            shown.out_of_time |= left.is_zero();
            shown.failed += 1;
            return Fate::NoAnswer { timed_out: true };
        }
        *budget -= 1;
        let mut args = session.channel.clone();
        args.push(command.to_owned());
        let program = &self.target.program;
        let timeout = session.command_timeout.min(left);
        let fate = match run_program(program, &args, timeout, MAX_OUTPUT, &self.cancel) {
            Ended::Exit(Some(255), stdout) if no_exit_code && !stdout.trim().is_empty() => {
                let left = session.deadline.saturating_duration_since(Instant::now());
                match run_program(
                    program,
                    &session.master,
                    session.master_timeout.min(left),
                    4096,
                    &self.cancel,
                ) {
                    Ended::Exit(Some(0), _) => Fate::Answer(CommandOutput {
                        stdout,
                        exit: None,
                        timed_out: false,
                    }),
                    Ended::Cancelled => Fate::Cancelled,
                    _ => Fate::NoAnswer { timed_out: false },
                }
            }
            Ended::Exit(Some(255) | None, _) | Ended::TooLarge | Ended::NotStarted => {
                Fate::NoAnswer { timed_out: false }
            }
            Ended::Exit(exit, stdout) => Fate::Answer(CommandOutput {
                stdout,
                exit,
                timed_out: false,
            }),
            Ended::Cancelled => Fate::Cancelled,
            Ended::TimedOut => Fate::NoAnswer { timed_out: true },
        };
        // A device that pages stops its output at a prompt when it gets no key: what came
        // before is the first page, not the answer.
        let fate = match fate {
            Fate::Answer(output) if paged(&output.stdout) => Fate::NoAnswer { timed_out: false },
            other => other,
        };
        if matches!(fate, Fate::NoAnswer { .. }) {
            shown.failed += 1;
        }
        fate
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
    use crate::hosts::Connect;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;
    use crate::hosts::lists::ListHost;
    use crate::test_dir::TempDir;

    pub(super) fn launch(host: &str, user: Option<&str>) -> Launch {
        Launch {
            extras: Default::default(),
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
        // A label of the inventory opts a host in.
        let labelled = Settings {
            hosts: "tag:prod, group:Berlin".into(),
            ..Settings::default()
        };
        let labels = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(opted_in_with(
            &labelled,
            "x",
            None,
            &[],
            &labels(&["tag:prod"])
        ));
        assert!(opted_in_with(
            &labelled,
            "x",
            None,
            &[],
            &labels(&["group:berlin"])
        ));
        assert!(!opted_in_with(
            &labelled,
            "x",
            None,
            &[],
            &labels(&["tag:dev"])
        ));
        assert!(
            !opted_in(&labelled, "prod", None, &[]),
            "a label is no host name"
        );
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
        // An ssh of 8.7 or newer also gets the options that keep the session a plain command.
        let new = channel_argv(&socket, &v6, true);
        for option in NEW_CHANNEL_OPTIONS.iter().skip(1).step_by(2) {
            assert!(new.contains(&(*option).to_owned()), "{option}");
        }
        assert!(knows_new_options("user ops\nsessiontype default\n"));
        assert!(!knows_new_options("user ops\ncontrolpath /x\n"));
        let args = channel_argv(&socket, &v6, false);
        assert!(!args.iter().any(|a| a.starts_with("SessionType")));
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
                extras: Default::default(),
                connect: Connect::Tsh,
                ..launch("web01", None)
            },
            Launch {
                extras: Default::default(),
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
            // The floor alone refuses each, whatever the profile rule would say.
            assert!(floor(command).is_some(), "{command:?}");
            assert!(
                matches!(allowed(command, &[]), Err(Refusal::NotAllowed(_))),
                "{command:?}"
            );
        }
        assert!(floor(&"a".repeat(513)).is_some());
        // Reading commands the profiles' rule allows pass the floor as well.
        for command in [
            "show interfaces terse",
            "show version",
            "display interface brief",
            "show system uptime",
            "show interfaces ge-0/0/1 extensive",
            "/opt/vyatta/bin/vyatta-op-cmd-wrapper show interfaces",
            "cat /proc/loadavg /proc/cpuinfo",
            "cat /etc/version",
            "cat /etc/board.info",
            "systemctl --failed --no-legend --plain --no-pager",
            "systemctl is-system-running",
            "df -P -l -x tmpfs --exclude-type=overlay",
            "apt list --upgradable",
            "dnf -C -q check-update",
            "yum --cacheonly list --upgrades",
            "pacman -Qu",
            "who -b",
            "uptime -s",
            "uname -a",
            "nproc --all",
            "free -m",
            "ip -br link show dev eth0",
        ] {
            assert_eq!(floor(command), None, "{command:?}");
            assert_eq!(allowed(command, &[]), Ok(()), "{command:?}");
        }
    }

    #[test]
    fn every_command_of_the_built_in_profiles_passes_every_gate() {
        let profiles = Profiles::load(None).0;
        let mut commands = profiles.probe_commands();
        for id in profiles.ids() {
            commands.extend(profiles.commands(&id, &|_| true));
        }
        assert!(commands.len() > 20, "{commands:?}");
        for command in &commands {
            assert_eq!(floor(command), None, "{command}");
            assert_eq!(profiles::validate_command(command), Ok(()), "{command}");
            // Nor does the built-in live protection call any of them dangerous.
            assert_eq!(allowed(command, &[]), Ok(()), "{command}");
        }
    }

    #[test]
    fn the_floor_refuses_shell_syntax_on_its_own() {
        // Whatever the profiles' rule says: no second command, pipe, expansion, redirection,
        // quoting, glob or comment reaches the remote shell, and no other first word.
        for command in [
            "show version | include x",
            "show version|sh",
            "cat /proc/loadavg;id",
            "show interfaces $x",
            "show version #",
            "cat /proc/*",
            "show [x]",
            "cat ~/x",
            "show versi\u{f3}n",
            "show\tversion",
            "show version\n",
            "show !!",
            "cat /proc/%s",
            "rm -rf /",
            "sh ver",
            "get system status",
            "mca-cli-op info",
            "w",
            "ps aux",
            "cat /etc/shadow",
            "cat /proc/../etc/shadow",
            "cat /etc/version/../shadow",
            // Reading verbs with arguments that change or reach elsewhere.
            "ip link set eth0 down",
            "ip netns exec x id",
            "ip route add 192.0.2.0/24 dev eth0",
            "systemctl kill nginx",
            "systemctl isolate rescue.target",
            "systemctl -H other list-units",
            "systemctl --host=other list-units",
            "apt -o APT::Update::Pre-Invoke::=reboot update",
            "pacman -Syu",
            "yum -C --setopt=x=y list",
            "dnf -C -c /tmp/x list",
            "/opt/vyatta/bin/vyatta-op-cmd-wrapper reset ip bgp all",
            "/opt/vyatta/bin/vyatta-op-cmd-wrapper add system image x",
            "display -write /tmp/x version",
            "show -x version",
            "uname /etc",
            "df /home",
            "cat /proc/self/root/etc/shadow",
            "cat /proc/1/environ",
            "cat /proc/kmsg",
            "cat /sys/kernel/tracing/trace_pipe",
            "show running-config RELOAD",
        ] {
            assert!(floor(command).is_some(), "{command:?}");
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
            &profiles::Unsupported {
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
            &profiles::Unsupported {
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
    fn fake_ssh(dir: &TempDir, master: &str, replies: &[(String, String)]) -> String {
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

    pub(super) fn calls(dir: &TempDir) -> Vec<Vec<String>> {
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

    /// A recorded output of `testdata/checks/<profile>/<name>`, as a reply of the fake ssh.
    fn recorded(profile: &str, name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/checks")
            .join(profile)
            .join(name);
        assert!(path.is_file(), "{}", path.display());
        format!("cat '{}'", path.display())
    }

    /// A Debian server: its probe and the commands of its checks, with recorded outputs.
    fn linux() -> Vec<(String, String)> {
        [
            ("cat /etc/os-release", "os-release.txt"),
            (
                "systemctl --failed --no-legend --plain --no-pager",
                "systemctl-failed.txt",
            ),
            ("cat /proc/loadavg /proc/cpuinfo", "loadavg-cpuinfo.txt"),
            (
                "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs",
                "df.txt",
            ),
            ("cat /proc/uptime", "uptime.txt"),
            ("apt list --upgradable", "apt-upgradable.txt"),
        ]
        .into_iter()
        .map(|(command, name)| (command.to_owned(), recorded("linux-debian", name)))
        .collect()
    }

    /// The reply to `command` in `replies` set to `reply`.
    fn reply(replies: &mut [(String, String)], command: &str, reply: &str) {
        let at = replies.iter().position(|(c, _)| c == command).unwrap();
        replies[at].1 = reply.to_owned();
    }

    const LOAD: &str = "cat /proc/loadavg /proc/cpuinfo";
    const DF: &str = "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs";
    const FAILED: &str = "systemctl --failed --no-legend --plain --no-pager";

    /// The state of item `key`.
    fn state(shown: &Shown, key: &str) -> Level {
        shown
            .items
            .iter()
            .find(|item| item.key == key)
            .unwrap_or_else(|| panic!("no {key}: {:?}", shown.items))
            .status
    }

    /// The commands the sessions of a run sent, in order.
    pub(super) fn sent(dir: &TempDir) -> Vec<String> {
        calls(dir)
            .iter()
            .filter(|call| call.first().is_some_and(|first| first == "-T"))
            .map(|call| call.last().unwrap().clone())
            .collect()
    }

    #[test]
    fn a_run_checks_the_master_then_probes_then_runs_the_checks() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, "exit 0", &linux());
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
                ("failed-units", Level::Bad),
                ("load", Level::Ok),
                ("filesystems", Level::Bad),
                ("last-reboot", Level::Ok),
                ("updates", Level::Warn),
            ]
        );
        assert_eq!(shown.profile, "linux-debian");
        assert_eq!(shown.version.as_deref(), Some("12"));
        assert_eq!(shown.worst(), Level::Bad);
        assert_eq!(shown.failed, 0);
        let calls = calls(&dir);
        // Socket lookup, master check, three probes, five checks.
        assert_eq!(calls.len(), 10);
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
        // The probes in the profiles' order until Debian is certain: never `show` or `display`.
        assert_eq!(
            sent(&dir)[..4],
            [
                "cat /etc/version",
                "/opt/vyatta/bin/vyatta-op-cmd-wrapper show version",
                "cat /etc/os-release",
                FAILED,
            ]
        );
        assert_eq!(calls[9].last().unwrap(), "apt list --upgradable");
    }

    #[test]
    fn without_patinas_master_nothing_runs() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, "exit 255", &linux());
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
    fn switched_off_and_refused_checks_do_not_run_and_never_look_fine() {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, "exit 0", &linux());
        let Outcome::Done(shown) = job(&ssh, &["df"], &["updates", "load"]).run() else {
            panic!("no result");
        };
        // Switched off: left out. Refused by the live protection: unknown, with a note.
        let keys: Vec<&str> = shown.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["failed-units", "filesystems", "last-reboot"]);
        assert_eq!(state(&shown, "filesystems"), Level::Unknown);
        assert_eq!(shown.refused.len(), 1);
        assert!(shown.refused[0].contains("df -P"), "{:?}", shown.refused);
        assert!(
            shown.refused[0].contains("live protection"),
            "{:?}",
            shown.refused
        );
        assert_eq!(
            sent(&dir)[3..],
            [FAILED, "cat /proc/uptime"],
            "neither the switched-off nor the refused commands were sent"
        );
    }

    #[test]
    fn slow_and_flooding_commands_are_cut_off() {
        let dir = TempDir::for_programs();
        let mut replies = linux();
        reply(&mut replies, LOAD, "exec sleep 30");
        reply(&mut replies, DF, "head -c 2000000 /dev/zero");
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
        assert_eq!(state(&shown, "load"), Level::Unknown);
        assert_eq!(state(&shown, "filesystems"), Level::Unknown);
        assert_eq!(state(&shown, "failed-units"), Level::Bad);
    }

    fn agent_target(ssh: &str) -> Target {
        let mut target = target(&launch("web01.example.com", Some("ops"))).unwrap();
        target.program = ssh.to_owned();
        target
    }

    #[test]
    fn an_agent_command_is_one_more_session_of_the_shared_connection() {
        let dir = TempDir::for_programs();
        let replies = vec![(
            "uptime".to_owned(),
            "echo ' 10:00 up 3 days'; echo oops >&2; exit 0".to_owned(),
        )];
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let target = agent_target(&ssh);
        let run_dir = PathBuf::from("/run/user/1000/patina/ssh");
        let got = exec_agent(
            &target,
            &run_dir,
            "uptime",
            Duration::from_secs(5),
            4096,
            &Cancel::default(),
        );
        let Remote::Done(Some(0), text) = got else {
            panic!("{got:?}");
        };
        assert!(text.contains("up 3 days") && text.contains("[stderr]") && text.contains("oops"));
        // Every call goes through the master (no login of its own), and only the last call
        // carries the command, as one argument.
        let calls = calls(&dir);
        let last = calls.last().unwrap();
        assert_eq!(last.last().unwrap(), "uptime");
        assert!(calls
            .iter()
            .all(|call| !call.iter().any(|a| a.contains("uptime")) || call == last));
        assert!(last.iter().any(|a| a.starts_with("ControlPath=")));
    }

    #[test]
    fn an_agent_command_without_a_master_runs_nothing() {
        let dir = TempDir::for_programs();
        let replies = vec![(
            "uptime".to_owned(),
            "echo ran > ran-marker; exit 0".to_owned(),
        )];
        let ssh = fake_ssh(&dir, "exit 255", &replies);
        let got = exec_agent(
            &agent_target(&ssh),
            &PathBuf::from("/run/user/1000/patina/ssh"),
            "uptime",
            Duration::from_secs(5),
            4096,
            &Cancel::default(),
        );
        assert_eq!(got, Remote::NoShared);
        assert!(!calls(&dir)
            .iter()
            .any(|call| call.last().is_some_and(|a| a == "uptime")));
    }

    #[test]
    fn an_agent_command_that_floods_or_hangs_is_cut_off_and_can_be_cancelled() {
        let dir = TempDir::for_programs();
        let replies = vec![
            ("flood".to_owned(), "head -c 2000000 /dev/zero".to_owned()),
            ("hang".to_owned(), "exec sleep 30".to_owned()),
        ];
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let target = agent_target(&ssh);
        let run_dir = PathBuf::from("/run/user/1000/patina/ssh");
        let flood = exec_agent(
            &target,
            &run_dir,
            "flood",
            Duration::from_secs(5),
            4096,
            &Cancel::default(),
        );
        assert_eq!(flood, Remote::TooLarge);
        let started = Instant::now();
        let hang = exec_agent(
            &target,
            &run_dir,
            "hang",
            Duration::from_millis(500),
            4096,
            &Cancel::default(),
        );
        assert_eq!(hang, Remote::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
        let cancel = Cancel::default();
        let stopper = cancel.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            stopper.cancel();
        });
        let hang = exec_agent(
            &target,
            &run_dir,
            "hang",
            Duration::from_secs(20),
            4096,
            &cancel,
        );
        thread.join().unwrap();
        assert_eq!(hang, Remote::Cancelled);
    }

    #[test]
    fn a_session_ssh_could_not_open_is_no_answer() {
        let dir = TempDir::for_programs();
        let mut replies = linux();
        reply(&mut replies, FAILED, "exit 255");
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run() else {
            panic!("no result");
        };
        assert_eq!(shown.failed, 1);
        // Never an empty and so "fine" list of failed units.
        assert_eq!(state(&shown, "failed-units"), Level::Unknown);
        assert_ne!(shown.worst(), Level::Ok);
    }

    #[test]
    fn the_whole_run_has_a_time_limit() {
        let dir = TempDir::for_programs();
        let mut replies = linux();
        for reply in &mut replies[1..] {
            reply.1 = "exec sleep 30".to_owned();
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
        assert_eq!(shown.items.len(), 5);
        assert!(shown.items.iter().all(|item| item.status == Level::Unknown));
        assert_eq!(shown.worst(), Level::Unknown);
    }

    #[test]
    fn a_closed_pane_ends_the_run_at_once() {
        let dir = TempDir::for_programs();
        let mut replies = linux();
        reply(&mut replies, FAILED, "exec sleep 30");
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
        // Answers every probe with the same text (and no exit code: ssh ends with 255).
        let replies: Vec<(String, String)> = Profiles::load(None)
            .0
            .probe_commands()
            .into_iter()
            .map(|probe| {
                let answer = "printf 'AcmeOS 9.1 on web01\\033[31m\\n'; exit 255";
                (probe, answer.to_owned())
            })
            .collect();
        let ssh = fake_ssh(&dir, "exit 0", &replies);
        let Outcome::Done(shown) = job(&ssh, &[], &[]).run() else {
            panic!("no result");
        };
        let unsupported = shown.unsupported.clone().unwrap();
        assert_eq!(unsupported.vendor, None);
        assert!(!unsupported.issue_body.contains("web01"));
        assert!(!unsupported.issue_title.contains("web01"));
        assert_eq!(shown.worst(), Level::Unknown);
        // Only the probes ran.
        assert_eq!(sent(&dir).len(), 5);
    }

    #[test]
    fn device_text_is_cleaned_and_cut_for_the_card() {
        let long = format!("\u{1b}[2J{}\u{202E}", "x".repeat(5000));
        let shown = shown_unsupported(
            &profiles::Unsupported {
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

#[cfg(test)]
mod attack;
#[cfg(test)]
mod replay_tests;
