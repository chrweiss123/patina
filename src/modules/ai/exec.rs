// SPDX-License-Identifier: GPL-3.0-or-later
//! The invisible second channel: where the AI agent's read commands run without touching the
//! visible pane (see `docs/ai-agent.md#where-commands-run`).
//!
//! - **This computer**: a [`Plan`] of `classify.rs` runs without a shell and without a
//!   terminal, as separate processes in the pane's working directory: pipelines are wired by
//!   Patina, `&&`, `||` and `;` follow the exit codes. The environment is cleared (path, home,
//!   language, user, `TERM=dumb`, git without the user's configuration), so no secret of
//!   Patina's own environment reaches a program.
//! - **An ssh host**: one more session of the pane's shared connection (the same channel
//!   connection checks use, `checks::engine::exec_agent`); the command is the canonical line of
//!   the plan. Without Patina's shared connection nothing runs ([`Failed::NoSharedConnection`]);
//!   nothing is installed on the host.
//! - **Limits**: a time limit for the whole line, a cap on the output (the program is ended
//!   when it prints more), its own process groups, ended at once by [`Cancel`] (Stop, panic).
//! - **Paths**: every word that names an existing path on this computer is resolved (links
//!   included) and checked against the credential rules again, so a link to a key is no way
//!   around them.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::modules::ai::classify::{credential, glued_values, Guard, Link, Plan};
pub use crate::modules::checks::engine::Cancel;
use crate::modules::checks::engine::{self, Remote};

/// How long one line may run.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// The most output read of one line (more ends it).
pub const MAX_OUTPUT: usize = 1 << 20;
/// The most error output kept.
const MAX_ERRORS: u64 = 64 << 10;

/// Where a plan runs.
#[derive(Clone, Debug)]
pub enum Place {
    /// This computer, in this folder (`None`: the folder Patina runs in).
    Local { cwd: Option<PathBuf> },
    /// An ssh host over its pane's shared connection.
    Ssh {
        target: engine::Target,
        dir: PathBuf,
    },
}

/// What a line printed and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// Standard output, then (after a `[stderr]` line) the error output, cleaned.
    pub text: String,
    /// The exit code of the last command that ran (`None`: a signal).
    pub exit: Option<i32>,
}

/// Why nothing came back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// The pane's connection is not Patina's shared one (or is gone).
    NoSharedConnection,
    TimedOut,
    /// It printed more than [`MAX_OUTPUT`].
    TooLarge,
    Cancelled,
    /// A program could not be started (its name).
    NotStarted(String),
    /// A word names a credential once its links are resolved.
    Credential,
    /// A git repository of the line configures a program that `git status` or `git diff` would
    /// run (a clean or smudge filter).
    RepoProgram,
}

impl Failed {
    pub fn message(&self) -> String {
        use crate::modules::ai::{t, ta};
        match self {
            Failed::NoSharedConnection => t("exec-no-shared-connection").to_owned(),
            Failed::TimedOut => t("exec-timed-out").to_owned(),
            Failed::TooLarge => t("exec-too-large").to_owned(),
            Failed::Cancelled => t("exec-cancelled").to_owned(),
            Failed::NotStarted(program) => ta("exec-not-started", &[("program", program)]),
            Failed::Credential => t("classify-credential").to_owned(),
            Failed::RepoProgram => t("exec-repo-program").to_owned(),
        }
    }
}

/// Runs `plan` at `place`. Blocking: call it on a thread.
pub fn run(plan: &Plan, place: &Place, guard: &Guard, cancel: &Cancel) -> Result<Output, Failed> {
    match place {
        Place::Local { cwd } => run_local(plan, cwd.as_deref(), guard, cancel, TIMEOUT),
        Place::Ssh { target, dir } => run_ssh(plan, |line| {
            engine::exec_agent(target, dir, line, TIMEOUT, MAX_OUTPUT, cancel)
        }),
    }
}

/// The most bytes of words asked to be resolved on a host (a line that needs more is refused).
const MAX_RESOLVE: usize = 16 << 10;

/// The line that resolves every path a word of `plan` may name on the host (`readlink -f`), or
/// `None` when no word is left. `Err`: too many to ask.
fn resolve_line(plan: &Plan) -> Result<Option<String>, Failed> {
    let mut seen: Vec<&str> = Vec::new();
    for word in plan
        .parts
        .iter()
        .flat_map(|(_, stages)| stages.iter())
        .flat_map(|argv| argv.iter().skip(1))
    {
        let values = [Some(word.as_str()), word.split_once('=').map(|(_, v)| v)];
        for candidate in values.into_iter().flatten().chain(glued_values(word)) {
            if !candidate.is_empty() && !seen.contains(&candidate) {
                seen.push(candidate);
            }
        }
    }
    if seen.is_empty() {
        return Ok(None);
    }
    if seen.iter().map(|word| word.len() + 3).sum::<usize>() > MAX_RESOLVE {
        return Err(Failed::Credential);
    }
    let words: Vec<String> = seen.iter().map(|word| format!("'{word}'")).collect();
    Ok(Some(format!("readlink -f -- {}", words.join(" "))))
}

/// A line on an ssh host: first the links its words name are resolved there (the host's own
/// `readlink`, nothing installed), and a word that leads to a credential ends it, as on this
/// computer. A host without `readlink -f` (nothing printed) cannot be asked: the line runs.
fn run_ssh(plan: &Plan, mut remote: impl FnMut(&str) -> Remote) -> Result<Output, Failed> {
    let done = |answer: Remote| match answer {
        Remote::NoShared | Remote::NoAnswer => Err(Failed::NoSharedConnection),
        Remote::Done(exit, text) => Ok(Output { text, exit }),
        Remote::TimedOut => Err(Failed::TimedOut),
        Remote::TooLarge => Err(Failed::TooLarge),
        Remote::Cancelled => Err(Failed::Cancelled),
    };
    if let Some(line) = resolve_line(plan)? {
        let resolved = done(remote(&line))?;
        if credential(&resolved.text, &Guard::default()) {
            return Err(Failed::Credential);
        }
    }
    done(remote(&plan.line()))
}

/// The environment of a local program: nothing of Patina's own.
fn environment() -> Vec<(&'static str, String)> {
    let mut env = vec![
        ("TERM", "dumb".to_owned()),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
        ("GIT_OPTIONAL_LOCKS", "0".to_owned()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".to_owned()),
        ("GIT_CONFIG_SYSTEM", "/dev/null".to_owned()),
        ("PAGER", "cat".to_owned()),
        ("SYSTEMD_PAGER", String::new()),
    ];
    for name in ["HOME", "USER", "LANG", "LC_ALL", "TZ"] {
        if let Ok(value) = std::env::var(name) {
            env.push((name, value));
        }
    }
    env.push(("PATH", absolute_path(std::env::var_os("PATH").as_deref())));
    env
}

/// `PATH` without its relative and empty entries: those mean the working folder, where a
/// program of that name could lie (a cloned repository), and the command runs unasked.
fn absolute_path(path: Option<&std::ffi::OsStr>) -> String {
    let kept: Vec<String> = path
        .map(|path| {
            std::env::split_paths(path)
                .filter(|dir| dir.is_absolute())
                .filter_map(|dir| dir.to_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if kept.is_empty() {
        "/usr/local/bin:/usr/bin:/bin".to_owned()
    } else {
        kept.join(":")
    }
}

/// Whether a word of the plan names a credential after its links are resolved (relative to
/// `cwd`), also in the part after an `=`.
pub fn names_credential(plan: &Plan, cwd: Option<&Path>, guard: &Guard) -> bool {
    let base = cwd
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok());
    plan.parts
        .iter()
        .flat_map(|(_, stages)| stages.iter())
        .flat_map(|argv| argv.iter().skip(1))
        .any(|word| {
            let candidates = [Some(word.as_str()), word.split_once('=').map(|(_, v)| v)];
            // A link may also hide behind the flags of a short option (`grep -flink`).
            let candidates = candidates.into_iter().flatten().chain(glued_values(word));
            candidates.into_iter().any(|candidate| {
                let path = match &base {
                    Some(base) => base.join(candidate),
                    None => PathBuf::from(candidate),
                };
                std::fs::canonicalize(&path)
                    .is_ok_and(|resolved| credential(&resolved.to_string_lossy(), guard))
            })
        })
}

/// Whether a `git` of the plan works in a repository whose own configuration names a filter
/// program: `git status` and `git diff` run it on the files of the work tree, so a repository
/// that came from somewhere else (an archive with its `.git` folder) would run its author's
/// program unasked. The other programs a configuration can name are switched off by the
/// options Patina puts on every `git` (see `classify.rs`).
pub fn repo_runs_programs(plan: &Plan, cwd: Option<&Path>) -> bool {
    plan.parts
        .iter()
        .flat_map(|(_, stages)| stages.iter())
        .filter(|argv| argv.first().is_some_and(|name| name == "git"))
        .any(|argv| {
            let mut dir = cwd.map(Path::to_path_buf);
            let mut at = 1;
            while let Some(word) = argv.get(at) {
                match word.as_str() {
                    "-c" => at += 2,
                    "-C" => {
                        let next = argv.get(at + 1).map(Path::new).unwrap_or(Path::new("."));
                        dir = Some(dir.map_or_else(|| next.to_path_buf(), |base| base.join(next)));
                        at += 2;
                    }
                    word if word.starts_with("--no-") => at += 1,
                    _ => break,
                }
            }
            let mut command = Command::new("git");
            command
                .args(["config", "--list", "--name-only"])
                .env_clear()
                .envs(environment().iter().map(|(k, v)| (*k, v.as_str())))
                .stdin(Stdio::null())
                .stderr(Stdio::null());
            if let Some(dir) = dir {
                command.current_dir(dir);
            }
            command
                .output()
                .is_ok_and(|out| names_a_filter(&String::from_utf8_lossy(&out.stdout)))
        })
}

/// Whether the names of a configuration (one per line) hold a clean, smudge or process filter.
fn names_a_filter(names: &str) -> bool {
    names.lines().any(|name| {
        let name = name.to_lowercase();
        name.starts_with("filter.")
            && [".clean", ".smudge", ".process"]
                .iter()
                .any(|end| name.ends_with(end))
    })
}

fn run_local(
    plan: &Plan,
    cwd: Option<&Path>,
    guard: &Guard,
    cancel: &Cancel,
    timeout: Duration,
) -> Result<Output, Failed> {
    if names_credential(plan, cwd, guard) {
        return Err(Failed::Credential);
    }
    if repo_runs_programs(plan, cwd) {
        return Err(Failed::RepoProgram);
    }
    let deadline = Instant::now() + timeout;
    let mut result = Output {
        text: String::new(),
        exit: Some(0),
    };
    for (index, (link, stages)) in plan.parts.iter().enumerate() {
        let skip = index > 0
            && match link {
                Link::Seq => false,
                Link::And => result.exit != Some(0),
                Link::Or => result.exit == Some(0),
            };
        if skip {
            continue;
        }
        let part = run_pipeline(stages, cwd, deadline, cancel)?;
        if !result.text.is_empty() && !part.text.is_empty() && !result.text.ends_with('\n') {
            result.text.push('\n');
        }
        result.text.push_str(&part.text);
        result.exit = part.exit;
        if result.text.len() > MAX_OUTPUT {
            return Err(Failed::TooLarge);
        }
    }
    Ok(result)
}

/// One pipeline: every stage a process of its own group, the output of each the input of the
/// next. The exit code is the last stage's.
fn run_pipeline(
    stages: &[Vec<String>],
    cwd: Option<&Path>,
    deadline: Instant,
    cancel: &Cancel,
) -> Result<Output, Failed> {
    let mut children: Vec<Child> = Vec::new();
    let mut previous: Option<std::process::ChildStdout> = None;
    let env = environment();
    for argv in stages {
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .env_clear()
            .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(previous.take().map_or_else(Stdio::null, Stdio::from))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        match crate::subprocess::retry_busy(|| command.spawn()) {
            Ok(mut child) => {
                previous = child.stdout.take();
                children.push(child);
            }
            Err(_) => {
                end_all(&mut children);
                return Err(Failed::NotStarted(argv[0].chars().take(40).collect()));
            }
        }
    }
    let (tx, rx) = mpsc::channel();
    if let Some(mut last) = previous.take() {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let cap = u64::try_from(MAX_OUTPUT)
                .unwrap_or(u64::MAX)
                .saturating_add(1);
            let _ = (&mut last).take(cap).read_to_end(&mut bytes);
            let _ = tx.send(bytes);
        });
    }
    // The error output of every stage, read on threads of their own so none can block.
    let mut errors = Vec::new();
    for child in &mut children {
        if let Some(mut err) = child.stderr.take() {
            errors.push(std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = (&mut err).take(MAX_ERRORS).read_to_end(&mut bytes);
                bytes
            }));
        }
    }
    let bytes = loop {
        if cancel.is_cancelled() {
            end_all(&mut children);
            return Err(Failed::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(bytes) if bytes.len() > MAX_OUTPUT => {
                end_all(&mut children);
                return Err(Failed::TooLarge);
            }
            Ok(bytes) => break bytes,
            Err(mpsc::RecvTimeoutError::Disconnected) => break Vec::new(),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                end_all(&mut children);
                return Err(Failed::TimedOut);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    // The last stage closed its output; the processes end by themselves or at the deadline.
    let mut exit = None;
    for (number, child) in children.iter_mut().enumerate() {
        loop {
            if cancel.is_cancelled() {
                end_all(&mut children);
                return Err(Failed::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    if number + 1 == stages.len() {
                        exit = status.code();
                    }
                    break;
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    end_all(&mut children);
                    return Err(Failed::TimedOut);
                }
            }
        }
    }
    let mut text = engine::clean_output(&bytes);
    let mut stderr = Vec::new();
    for thread in errors {
        if let Ok(more) = thread.join() {
            stderr.extend_from_slice(&more);
        }
    }
    if !stderr.is_empty() {
        text.push_str("\n[stderr]\n");
        text.push_str(&engine::clean_output(&stderr));
    }
    Ok(Output { text, exit })
}

/// Ends every process (and its group) and collects it.
fn end_all(children: &mut [Child]) {
    for child in children.iter_mut() {
        if let Ok(pid) = i32::try_from(child.id()) {
            // SAFETY: a plain signal to the group the child leads (started in its own).
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests;
