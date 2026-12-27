// SPDX-License-Identifier: GPL-3.0-or-later
//! The system `git` for a team library: the only way Patina reaches a library repository.
//!
//! Patina never speaks a git protocol itself and never stores a password: git uses what the
//! user has set up (an ssh agent or key, a credential helper). Every call is started directly
//! with an argument list, never through a shell, with `--` before the positional arguments
//! where git takes them; URLs and branches are checked before (`layout.rs`). The child gets:
//!
//! - `GIT_TERMINAL_PROMPT=0`: git never asks on a terminal Patina does not show (it fails
//!   instead, and the page says why);
//! - ssh in batch mode (`ssh -o BatchMode=yes`, or the `core.sshCommand` of the user's global
//!   or system git config with `-o BatchMode=yes`) unless the user set `GIT_SSH_COMMAND` or
//!   `GIT_SSH` themselves: no passphrase or host key question on a hidden terminal;
//! - a fixed set of `-c` options of Patina's own: no hooks (`core.hooksPath=/dev/null`), no
//!   fsmonitor, no `ext::` transport, objects checked on fetch; nothing from the repository's
//!   content ever becomes configuration;
//! - no other `GIT_*` variable of Patina's environment (`GIT_DIR`, `GIT_CONFIG_*` and the
//!   like would redirect the call), except the user's identity and askpass;
//! - `LC_ALL=C`, so that the few messages Patina recognises (a missing branch, a rejected
//!   push) read the same everywhere.
//!
//! The clone is bare (`<library>/repo.git`): the repository's files are never checked out,
//! so a link or an odd file in it can never point anywhere on this computer. Items are read
//! straight from git's objects (`ls-tree`, `cat-file --batch`); a publish builds its commit
//! with a private index file (`read-tree`, `update-index`, `write-tree`, `commit-tree`) and
//! pushes it without force. Each call has a time limit and a cap on its output.
//!
//! Never called on the UI thread (see `library_app.rs`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::layout::{self, MAX_ITEMS, MAX_ITEM_BYTES, MAX_TOTAL_BYTES};
use crate::i18n::{fill, tr};

/// How long a call that reaches the network may take.
const NET_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a local call may take.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
/// The most a call may write to stdout (the objects of a library are bounded far below).
const MAX_OUTPUT: usize = MAX_TOTAL_BYTES + (4 << 20);
/// The most of stderr that is kept for the message.
const MAX_STDERR: usize = 16 << 10;
/// The most disk space a library's clone (`repo.git`) may take: a fetch that grows it past
/// this is stopped (git itself has no limit for what a server sends).
pub const MAX_REPO_BYTES: u64 = 256 << 20;
/// How often a fetch looks at the size of the clone.
const WATCH_EVERY: Duration = Duration::from_millis(200);

/// The options every call gets (Patina's own, never from the repository).
const SAFE_CONFIG: [&str; 6] = [
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "core.symlinks=false",
    "protocol.ext.allow=never",
    "transfer.fsckObjects=true",
    "submodule.recurse=false",
];

/// Environment variables of Patina's own that the child keeps among the `GIT_*` ones.
const KEPT_GIT_VARS: [&str; 7] = [
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_ASKPASS",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
];

/// Why a git call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitError {
    /// No `git` in `PATH`.
    NotInstalled,
    /// It could not be started or its output not read.
    Start(String),
    Timeout,
    TooLarge,
    /// The clone grew past [`MAX_REPO_BYTES`] during a fetch (it was removed).
    RepoTooLarge,
    /// The push was refused because the library has newer commits (fetch first).
    Rejected,
    /// git has no name and e-mail address for the commit.
    NoIdentity,
    /// git ended with an error: its last lines.
    Failed(String),
}

impl GitError {
    /// A sentence for the settings page.
    pub fn message(&self) -> String {
        match self {
            GitError::NotInstalled => {
                tr("git is not installed (it is needed for team libraries).").to_owned()
            }
            GitError::Start(why) => fill(tr("git could not be started: {error}"), &[("error", why)]),
            GitError::Timeout => tr("git took too long and was stopped.").to_owned(),
            GitError::TooLarge => tr("The library is too large.").to_owned(),
            GitError::RepoTooLarge => fill(
                tr("The library's repository is larger than {size}: the fetch was stopped and nothing was applied."),
                &[("size", &format!("{} MiB", MAX_REPO_BYTES >> 20))],
            ),
            GitError::Rejected => {
                tr("The library has changes you do not have yet: fetch them first.").to_owned()
            }
            GitError::NoIdentity => tr("git needs your name and e-mail address for a commit: set user.name and user.email (git config --global).").to_owned(),
            GitError::Failed(lines) => fill(tr("git failed: {error}"), &[("error", lines)]),
        }
    }

    /// The kind for the log (never the message: it may name a server).
    pub fn log_kind(&self) -> &'static str {
        match self {
            GitError::NotInstalled => "not installed",
            GitError::Start(_) => "start",
            GitError::Timeout => "timeout",
            GitError::TooLarge => "too large",
            GitError::RepoTooLarge => "repository too large",
            GitError::Rejected => "rejected",
            GitError::NoIdentity => "no identity",
            GitError::Failed(_) => "failed",
        }
    }
}

/// The git program and what every call gets.
#[derive(Clone, Debug)]
pub struct Git {
    program: PathBuf,
    /// Extra environment (tests: an identity, as the temporary home has no git config).
    env: Vec<(String, String)>,
    /// [`MAX_REPO_BYTES`] (tests: less).
    max_repo: u64,
}

/// The files of a library at one commit, read from git's objects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    /// Path → bytes of every item file of the layout and the manifest.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Files of the layout that were skipped (a link, too large, over the limits).
    pub skipped: usize,
    /// Every path of the layout in the tree, read or skipped (a new item never takes one).
    pub paths: std::collections::BTreeSet<String>,
}

/// One change of a publish: the path and its new bytes (`None`: remove it).
pub type Write_ = (String, Option<Vec<u8>>);

impl Git {
    /// The system git, if there is one.
    pub fn system() -> Option<Git> {
        crate::git_info::git_program().map(|program| Git {
            program: program.to_owned(),
            env: Vec::new(),
            max_repo: MAX_REPO_BYTES,
        })
    }

    /// Tests: git with this extra environment.
    #[cfg(test)]
    pub fn with_env(env: &[(&str, &str)]) -> Git {
        let mut git = Git::system().expect("git is installed for the tests");
        git.env = env
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        git
    }

    fn command(&self, repo: Option<&Path>) -> Command {
        let mut command = Command::new(&self.program);
        for (key, _) in std::env::vars_os() {
            let Some(key) = key.to_str() else { continue };
            if key.starts_with("GIT_") && !KEPT_GIT_VARS.contains(&key) {
                command.env_remove(key);
            }
        }
        let user_ssh =
            std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some();
        if !user_ssh {
            command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .env("LANGUAGE", "")
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        for option in SAFE_CONFIG {
            command.arg("-c").arg(option);
        }
        if let Some(repo) = repo {
            command.arg("-C").arg(repo);
        }
        command
    }

    /// Runs git with `args`, `input` on stdin; its stdout.
    fn run(
        &self,
        repo: Option<&Path>,
        args: &[OsString],
        input: Option<Vec<u8>>,
        env: &[(&str, &std::ffi::OsStr)],
        timeout: Duration,
    ) -> Result<Vec<u8>, GitError> {
        self.run_watched(repo, args, input, env, timeout, None)
    }

    /// [`Git::run`]; with `watch`, git is stopped when that folder grows past `max_repo`.
    fn run_watched(
        &self,
        repo: Option<&Path>,
        args: &[OsString],
        input: Option<Vec<u8>>,
        env: &[(&str, &std::ffi::OsStr)],
        timeout: Duration,
        watch: Option<&Path>,
    ) -> Result<Vec<u8>, GitError> {
        let over = |dir: &Path| dir_size(dir, self.max_repo) > self.max_repo;
        let mut command = self.command(repo);
        command
            .args(args)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|err| GitError::Start(err.to_string()))?;
        if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
            std::thread::spawn(move || {
                let _ = stdin.write_all(&input);
            });
        }
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitError::Start("no pipes".into()));
        };
        let (tx, rx) = mpsc::channel();
        let out_tx = tx.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = stdout.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut bytes);
            let _ = out_tx.send((true, read.map(|_| bytes)));
        });
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = stderr.take(MAX_STDERR as u64).read_to_end(&mut bytes);
            let _ = tx.send((false, read.map(|_| bytes)));
        });
        let deadline = Instant::now() + timeout;
        let (mut out, mut err) = (None, None);
        while out.is_none() || err.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = if watch.is_some() {
                left.min(WATCH_EVERY)
            } else {
                left
            };
            match rx.recv_timeout(wait) {
                Ok((true, read)) => out = Some(read),
                Ok((false, read)) => err = Some(read),
                Err(mpsc::RecvTimeoutError::Timeout) if !left.is_zero() && watch.is_some() => {
                    if watch.is_some_and(over) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(GitError::RepoTooLarge);
                    }
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(GitError::Timeout);
                }
            }
        }
        let status = child
            .wait()
            .map_err(|err| GitError::Start(err.to_string()))?;
        if watch.is_some_and(over) {
            return Err(GitError::RepoTooLarge);
        }
        let out = out
            .and_then(Result::ok)
            .ok_or_else(|| GitError::Start("unreadable output".into()))?;
        let err =
            String::from_utf8_lossy(&err.and_then(Result::ok).unwrap_or_default()).into_owned();
        if out.len() > MAX_OUTPUT {
            return Err(GitError::TooLarge);
        }
        if status.success() {
            return Ok(out);
        }
        if err.contains("Author identity unknown")
            || err.contains("Committer identity unknown")
            || err.contains("unable to auto-detect email address")
        {
            return Err(GitError::NoIdentity);
        }
        if err.contains("[rejected]")
            || err.contains("non-fast-forward")
            || err.contains("fetch first")
        {
            return Err(GitError::Rejected);
        }
        Err(GitError::Failed(last_lines(&err)))
    }

    /// The ssh command for a call that reaches the network when the user has no `GIT_SSH` or
    /// `GIT_SSH_COMMAND` but a `core.sshCommand` in the global or system git config: that
    /// command in batch mode (git runs it; Patina never does).
    fn ssh_env(&self) -> SshEnv {
        let user_set =
            std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some();
        if user_set {
            return SshEnv(None);
        }
        for scope in ["--global", "--system"] {
            let args: Vec<OsString> = ["config", scope, "--get", "core.sshCommand"]
                .iter()
                .map(OsString::from)
                .collect();
            let Ok(out) = self.run(None, &args, None, &[], LOCAL_TIMEOUT) else {
                continue;
            };
            let value = String::from_utf8_lossy(&out).trim().to_owned();
            if !value.is_empty() {
                return SshEnv(Some(OsString::from(format!("{value} -o BatchMode=yes"))));
            }
        }
        SshEnv(None)
    }

    fn local(&self, repo: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        self.run(Some(repo), &args, None, &[], LOCAL_TIMEOUT)
    }

    /// Creates the bare clone at `repo` (empty) pointing at `url`. Nothing is fetched yet.
    pub fn init(&self, repo: &Path, url: &str, branch: &str) -> Result<(), GitError> {
        layout::check_url(url).map_err(|why| GitError::Failed(why.message().to_owned()))?;
        layout::check_branch(branch).map_err(|why| GitError::Failed(why.message().to_owned()))?;
        let args: Vec<OsString> = vec![
            "init".into(),
            "-q".into(),
            "--bare".into(),
            "-b".into(),
            branch.into(),
            "--".into(),
            repo.as_os_str().to_owned(),
        ];
        self.run(None, &args, None, &[], LOCAL_TIMEOUT)?;
        self.local(repo, &["config", "--", "remote.origin.url", url])?;
        Ok(())
    }

    /// Fetches `branch` of the library; the commit it is at (`None`: the branch does not exist
    /// yet, a new library).
    pub fn fetch(&self, repo: &Path, branch: &str) -> Result<Option<String>, GitError> {
        layout::check_branch(branch).map_err(|why| GitError::Failed(why.message().to_owned()))?;
        let refspec = format!("+refs/heads/{branch}:{}", remote_ref(branch));
        let args: Vec<OsString> = [
            "fetch",
            "-q",
            "--no-tags",
            "--no-recurse-submodules",
            "origin",
            "--",
        ]
        .iter()
        .map(OsString::from)
        .chain([OsString::from(refspec)])
        .collect();
        let ssh = self.ssh_env();
        let fetched = self.run_watched(
            Some(repo),
            &args,
            None,
            &ssh.as_env(),
            NET_TIMEOUT,
            Some(repo),
        );
        match fetched {
            Ok(_) => {}
            Err(GitError::RepoTooLarge) => {
                // Its disk space back; the next fetch makes a new clone.
                let _ = std::fs::remove_dir_all(repo);
                return Err(GitError::RepoTooLarge);
            }
            Err(GitError::Failed(lines)) if lines.contains("couldn't find remote ref") => {
                return Ok(None);
            }
            Err(err) => return Err(err),
        }
        self.commit_of(repo, &remote_ref(branch))
    }

    /// The commit `reference` names, if it exists.
    fn commit_of(&self, repo: &Path, reference: &str) -> Result<Option<String>, GitError> {
        let spec = format!("{reference}^{{commit}}");
        match self.local(
            repo,
            &["rev-parse", "-q", "--verify", "--end-of-options", &spec],
        ) {
            Ok(out) => Ok(Some(String::from_utf8_lossy(&out).trim().to_owned())),
            Err(GitError::Failed(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// The item files and the manifest at `commit`.
    pub fn read(&self, repo: &Path, commit: &str) -> Result<Files, GitError> {
        check_hex(commit)?;
        let listing = self.local(repo, &["ls-tree", "-r", "-z", "-l", "--full-tree", commit])?;
        let mut files = Files::default();
        let mut wanted: Vec<(String, String)> = Vec::new();
        let mut total = 0usize;
        for entry in listing.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
                continue;
            };
            let (head, path) = (&entry[..tab], &entry[tab + 1..]);
            let Ok(path) = std::str::from_utf8(path) else {
                continue;
            };
            let head = String::from_utf8_lossy(head);
            let fields: Vec<&str> = head.split_whitespace().collect();
            let is_item = path == layout::MANIFEST || layout::kind_of(path).is_some();
            if !is_item {
                continue;
            }
            files.paths.insert(path.to_owned());
            let [mode, kind, sha, size] = fields[..] else {
                files.skipped += 1;
                continue;
            };
            let size: usize = size.parse().unwrap_or(usize::MAX);
            let regular = kind == "blob" && (mode == "100644" || mode == "100755");
            if !regular
                || size > MAX_ITEM_BYTES
                || wanted.len() >= MAX_ITEMS
                || total + size > MAX_TOTAL_BYTES
                || check_hex(sha).is_err()
            {
                files.skipped += 1;
                continue;
            }
            total += size;
            wanted.push((path.to_owned(), sha.to_owned()));
        }
        if wanted.is_empty() {
            return Ok(files);
        }
        let input: String = wanted.iter().map(|(_, sha)| format!("{sha}\n")).collect();
        let args: Vec<OsString> = vec!["cat-file".into(), "--batch".into()];
        let out = self.run(
            Some(repo),
            &args,
            Some(input.into_bytes()),
            &[],
            LOCAL_TIMEOUT,
        )?;
        let mut rest = &out[..];
        for (path, sha) in wanted {
            let Some(newline) = rest.iter().position(|&b| b == b'\n') else {
                return Err(GitError::Failed("cat-file".into()));
            };
            let header = String::from_utf8_lossy(&rest[..newline]).into_owned();
            rest = &rest[newline + 1..];
            let parts: Vec<&str> = header.split(' ').collect();
            let size = match parts[..] {
                [got, "blob", size] if got == sha => size.parse::<usize>().ok(),
                _ => None,
            };
            let Some(size) = size.filter(|size| *size <= rest.len().saturating_sub(1)) else {
                return Err(GitError::Failed("cat-file".into()));
            };
            files.files.insert(path, rest[..size].to_vec());
            rest = &rest[size + 1..];
        }
        Ok(files)
    }

    /// Makes a commit on top of `parent` (`None`: the first one) with `writes` and pushes it to
    /// `branch` without force; the new commit. A push the library refuses because it moved on
    /// is [`GitError::Rejected`]: the caller fetches and shows what came in.
    pub fn publish(
        &self,
        repo: &Path,
        branch: &str,
        parent: Option<&str>,
        writes: &[Write_],
        message: &str,
    ) -> Result<String, GitError> {
        layout::check_branch(branch).map_err(|why| GitError::Failed(why.message().to_owned()))?;
        let work = repo.join("patina-publish");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir(&work).map_err(|err| GitError::Start(err.to_string()))?;
        let result = self.publish_in(&work, repo, branch, parent, writes, message);
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    fn publish_in(
        &self,
        work: &Path,
        repo: &Path,
        branch: &str,
        parent: Option<&str>,
        writes: &[Write_],
        message: &str,
    ) -> Result<String, GitError> {
        let index = work.join("index");
        let index_env = [("GIT_INDEX_FILE", index.as_os_str())];
        let os = |args: &[&str]| -> Vec<OsString> { args.iter().map(OsString::from).collect() };
        match parent {
            Some(parent) => {
                check_hex(parent)?;
                self.run(
                    Some(repo),
                    &os(&["read-tree", parent]),
                    None,
                    &index_env,
                    LOCAL_TIMEOUT,
                )?;
            }
            None => {
                self.run(
                    Some(repo),
                    &os(&["read-tree", "--empty"]),
                    None,
                    &index_env,
                    LOCAL_TIMEOUT,
                )?;
            }
        }
        // The new contents as objects: written to files of the private folder, hashed in one
        // call (no filters: the bytes as they are).
        let mut paths = String::new();
        let added: Vec<&Write_> = writes.iter().filter(|(_, bytes)| bytes.is_some()).collect();
        for (number, (_, bytes)) in added.iter().enumerate() {
            let file = work.join(format!("{number}"));
            std::fs::write(&file, bytes.as_deref().unwrap_or_default())
                .map_err(|err| GitError::Start(err.to_string()))?;
            paths += &format!("{}\n", file.display());
        }
        let shas = if added.is_empty() {
            Vec::new()
        } else {
            let out = self.run(
                Some(repo),
                &os(&["hash-object", "-w", "--no-filters", "--stdin-paths"]),
                Some(paths.into_bytes()),
                &[],
                LOCAL_TIMEOUT,
            )?;
            String::from_utf8_lossy(&out)
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        if shas.len() != added.len() {
            return Err(GitError::Failed("hash-object".into()));
        }
        let mut info = String::new();
        let mut shas = shas.iter();
        for (path, bytes) in writes {
            if layout::kind_of(path).is_none() && path != layout::MANIFEST {
                return Err(GitError::Failed("path".into()));
            }
            match bytes {
                Some(_) => {
                    let sha = shas.next().ok_or_else(|| GitError::Failed("sha".into()))?;
                    check_hex(sha)?;
                    info += &format!("100644 {sha}\t{path}\n");
                }
                None => info += &format!("0 {}\t{path}\n", "0".repeat(40)),
            }
        }
        self.run(
            Some(repo),
            &os(&["update-index", "--index-info"]),
            Some(info.into_bytes()),
            &index_env,
            LOCAL_TIMEOUT,
        )?;
        let tree = self.run(
            Some(repo),
            &os(&["write-tree"]),
            None,
            &index_env,
            LOCAL_TIMEOUT,
        )?;
        let tree = String::from_utf8_lossy(&tree).trim().to_owned();
        check_hex(&tree)?;
        let mut args = os(&["commit-tree", &tree]);
        if let Some(parent) = parent {
            args.extend(os(&["-p", parent]));
        }
        args.extend(os(&["-F", "-"]));
        let commit = self.run(
            Some(repo),
            &args,
            Some(message.as_bytes().to_vec()),
            &[],
            LOCAL_TIMEOUT,
        )?;
        let commit = String::from_utf8_lossy(&commit).trim().to_owned();
        check_hex(&commit)?;
        let refspec = format!("{commit}:refs/heads/{branch}");
        let push: Vec<OsString> = os(&["push", "-q", "--no-verify", "origin", "--", &refspec]);
        let ssh = self.ssh_env();
        self.run(Some(repo), &push, None, &ssh.as_env(), NET_TIMEOUT)?;
        // The remote branch is where the push put it.
        self.local(repo, &["update-ref", "--", &remote_ref(branch), &commit])?;
        Ok(commit)
    }
}

/// `GIT_SSH_COMMAND` for a network call (`None`: the default of [`Git::command`]).
struct SshEnv(Option<OsString>);

impl SshEnv {
    fn as_env(&self) -> Vec<(&'static str, &std::ffi::OsStr)> {
        self.0
            .iter()
            .map(|command| ("GIT_SSH_COMMAND", command.as_os_str()))
            .collect()
    }
}

/// Where the fetched branch is kept in the bare clone.
fn remote_ref(branch: &str) -> String {
    format!("refs/remotes/origin/{branch}")
}

/// The bytes of the files under `dir` (links not followed), counted until past `stop`.
fn dir_size(dir: &Path, stop: u64) -> u64 {
    let mut total = 0u64;
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                folders.push(entry.path());
            } else {
                total += meta.len();
            }
            if total > stop {
                return total;
            }
        }
    }
    total
}

/// Accepts only an object name (40 or 64 hex digits).
fn check_hex(name: &str) -> Result<(), GitError> {
    let ok = matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then_some(())
        .ok_or_else(|| GitError::Failed("object name".into()))
}

/// The last lines of git's stderr, one line, at most 300 characters.
fn last_lines(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(2)..].join(" ");
    crate::cleantext::one_line_max(&tail, 300)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// git with an identity (the temporary home of the tests has no git config).
    pub fn git() -> Git {
        Git::with_env(&[
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
        ])
    }

    /// Whether git is missing (a test then says so and skips; CI's main test job has it).
    pub fn no_git() -> bool {
        let missing = Command::new("git").arg("--version").output().is_err();
        if missing {
            eprintln!("skipped: git is not installed");
        }
        missing
    }

    /// A bare repository as the "remote" library.
    pub fn remote(dir: &Path) -> PathBuf {
        let path = dir.join("remote.git");
        let status = Command::new("git")
            .args(["init", "-q", "--bare", "-b", "main", "--"])
            .arg(&path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success());
        path
    }

    #[test]
    fn a_publish_is_read_back_and_a_stale_one_is_rejected() {
        if no_git() {
            return;
        }
        let dir = crate::test_dir::TempDir::new();
        let remote = remote(dir.path());
        let url = remote.display().to_string();
        let git = git();
        let (a, b) = (dir.path().join("a.git"), dir.path().join("b.git"));
        git.init(&a, &url, "main").unwrap();
        git.init(&b, &url, "main").unwrap();
        // A new library: no branch yet.
        assert_eq!(git.fetch(&a, "main").unwrap(), None);
        let writes = vec![
            ("snippets/x.toml".to_string(), Some(b"one".to_vec())),
            (layout::MANIFEST.to_string(), Some(b"format = 1\n".to_vec())),
        ];
        let first = git.publish(&a, "main", None, &writes, "first").unwrap();
        assert_eq!(
            git.fetch(&b, "main").unwrap().as_deref(),
            Some(first.as_str())
        );
        let files = git.read(&b, &first).unwrap();
        assert_eq!(files.files.get("snippets/x.toml"), Some(&b"one".to_vec()));
        assert_eq!(files.files.len(), 2);
        // b publishes on top; a, still at the first commit, is refused (never forced).
        let second = git
            .publish(
                &b,
                "main",
                Some(&first),
                &[("snippets/x.toml".into(), Some(b"two".to_vec()))],
                "b",
            )
            .unwrap();
        let stale = git.publish(
            &a,
            "main",
            Some(&first),
            &[("snippets/x.toml".into(), None)],
            "a",
        );
        assert_eq!(stale, Err(GitError::Rejected));
        assert_eq!(
            git.fetch(&a, "main").unwrap().as_deref(),
            Some(second.as_str())
        );
        let removed = git
            .publish(
                &a,
                "main",
                Some(&second),
                &[("snippets/x.toml".into(), None)],
                "a",
            )
            .unwrap();
        let files = git.read(&a, &removed).unwrap();
        assert_eq!(files.files.keys().collect::<Vec<_>>(), [layout::MANIFEST]);
        // Paths outside the layout are never written.
        assert!(git
            .publish(
                &a,
                "main",
                Some(&removed),
                &[("../x".into(), Some(Vec::new()))],
                "x"
            )
            .is_err());
    }

    #[test]
    fn links_and_files_outside_the_layout_are_never_read() {
        if no_git() {
            return;
        }
        let dir = crate::test_dir::TempDir::new();
        let remote = remote(dir.path());
        // A working copy that commits a link, a README and an item, pushed to the remote.
        let work = dir.path().join("work");
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&work)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                .status()
                .unwrap();
            assert!(status.success(), "{args:?}");
        };
        std::fs::create_dir_all(work.join("snippets")).unwrap();
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(work.join("README.md"), "hi").unwrap();
        std::fs::write(work.join("snippets/ok.toml"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", work.join("snippets/link.toml")).unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "odd"]);
        run(&["push", "-q", remote.to_str().unwrap(), "main"]);
        let git = git();
        let clone = dir.path().join("clone.git");
        git.init(&clone, remote.to_str().unwrap(), "main").unwrap();
        let commit = git.fetch(&clone, "main").unwrap().unwrap();
        let files = git.read(&clone, &commit).unwrap();
        assert_eq!(files.files.keys().collect::<Vec<_>>(), ["snippets/ok.toml"]);
        assert_eq!(files.skipped, 1);
        assert!(git.read(&clone, "HEAD; rm -rf /").is_err());
    }

    #[test]
    fn git_messages_become_short_lines() {
        assert_eq!(
            last_lines("a\n\nfatal: one\nfatal: two\n"),
            "fatal: one fatal: two"
        );
        assert!(GitError::Rejected.message().contains("fetch"));
    }
}

#[cfg(test)]
mod ssh_tests {
    use super::tests::{no_git, remote};
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_users_core_ssh_command_is_used_in_batch_mode() {
        if no_git() || std::env::var_os("GIT_SSH_COMMAND").is_some() {
            return;
        }
        let dir = crate::test_dir::TempDir::new();
        let log = dir.path().join("log");
        // Two fake ssh programs that only write down how they were called: the user's own
        // (in core.sshCommand) and a plain `ssh` first in PATH.
        let fake = |name: &str, path: &Path| {
            let script = format!(
                "#!/bin/sh\necho \"{name} $*\" >> '{}'\nexit 1\n",
                log.display()
            );
            std::fs::write(path, script).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        fake("plain", &bin.join("ssh"));
        let mine = dir.path().join("my-ssh");
        fake("mine", &mine);
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::write(
            home.join(".gitconfig"),
            format!("[core]\n\tsshCommand = {}\n", mine.display()),
        )
        .unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let git = Git::with_env(&[
            ("HOME", home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", home.to_str().unwrap()),
            ("PATH", &path),
        ]);
        let _ = remote(dir.path());
        let repo = dir.path().join("clone.git");
        git.init(&repo, "ssh://git.example.invalid/team/library.git", "main")
            .unwrap();
        assert!(git.fetch(&repo, "main").is_err());
        let called = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(called.starts_with("mine "), "{called}");
        assert!(called.contains("BatchMode=yes"), "{called}");
    }
}

#[cfg(test)]
mod size_tests {
    use super::tests::{git, no_git, remote};
    use super::*;

    #[test]
    fn a_fetch_that_grows_the_clone_past_its_limit_is_stopped() {
        if no_git() {
            return;
        }
        let dir = crate::test_dir::TempDir::new();
        let remote = remote(dir.path());
        // 1 MiB that does not compress, outside the layout (git fetches it all the same).
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let noise: Vec<u8> = (0..1 << 20)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect();
        std::fs::write(work.join("big.bin"), noise).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "big"],
            &["push", "-q", remote.to_str().unwrap(), "main"],
        ] {
            let status = Command::new("git")
                .arg("-C")
                .arg(&work)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                .status()
                .unwrap();
            assert!(status.success());
        }
        let mut git = git();
        git.max_repo = 512 << 10;
        let repo = dir.path().join("clone.git");
        git.init(&repo, remote.to_str().unwrap(), "main").unwrap();
        assert_eq!(git.fetch(&repo, "main"), Err(GitError::RepoTooLarge));
        // What it fetched is gone: the next fetch starts a new clone.
        assert!(!repo.exists());
        assert!(GitError::RepoTooLarge.message().contains("256 MiB"));
    }
}
