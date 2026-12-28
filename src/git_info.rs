// SPDX-License-Identifier: GPL-3.0-or-later
//! What `git` knows about the folder of a local pane: branch, changed files, ahead/behind of the
//! upstream, the last commit and the remote (see `git_app.rs`, which shows it in the pane's
//! header row, and `plugin::api`, which hands branch and remote to plugins with `pane.git`).
//!
//! **Read only, local only.** Patina runs exactly the three commands of [`COMMANDS`] (checked by
//! a test), with fixed argument vectors and never through a shell: a `config --list`, `status`
//! and `log -1`. None of them talks to a server or writes: `--no-optional-locks` and
//! `GIT_OPTIONAL_LOCKS=0` keep `status` from refreshing the index, `GIT_NO_LAZY_FETCH=1` and an
//! empty `GIT_ALLOW_PROTOCOL` keep a partial clone from fetching missing objects,
//! `--no-show-signature` keeps `log` from running gpg, and `GIT_TERMINAL_PROMPT=0` makes sure
//! nothing ever waits for input. Nothing the repository's own configuration names runs:
//! `core.fsmonitor=false` stops a file system monitor, every filter driver it defines gets an
//! empty `clean` and `process` command for `status` ([`filters_off`]), and
//! `safe.bareRepository=explicit` refuses a bare repository found inside the folders (one
//! checked in as plain files could name a work tree and commands). Each command has a time limit
//! and a cap on its output (`subprocess::run`). Git's own `safe.directory` check refuses
//! repositories of other users; folders the user cannot read are not looked at.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

/// How long one git command may take.
const TIMEOUT: Duration = Duration::from_secs(3);
/// The most output read from one git command (a status of some ten thousand changed files);
/// more ends it, and the pane shows no Git info.
const MAX_OUTPUT: u64 = 1 << 20;
/// The longest subject of the last commit kept (characters).
const MAX_SUBJECT: usize = 200;
/// Longest branch or upstream name kept (git allows longer ones; they are not shown then).
const MAX_NAME: usize = 255;

/// Options in front of every command: no optional locks (status would otherwise refresh the
/// index), no file system monitor from the repository's configuration, no bare repository that
/// was not named explicitly, file names quoted (a name that is no UTF-8 would else make the
/// whole output unreadable).
const PREFIX: [&str; 7] = [
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "core.quotePath=true",
];

/// The branch, its upstream, ahead/behind and every changed or untracked file (one line each).
/// Submodules are compared by their commit only: their own work trees are not scanned.
const STATUS: [&str; 5] = [
    "status",
    "--porcelain=v2",
    "--branch",
    "--untracked-files=normal",
    "--ignore-submodules=dirty",
];
/// The last commit: short hash and subject, separated by a NUL byte.
const LOG: [&str; 5] = [
    "log",
    "-1",
    "--no-show-signature",
    "--no-color",
    "--format=%h%x00%s",
];
/// The whole configuration as `scope\0key\nvalue\0` entries: the remotes' addresses and the
/// branches' upstreams for the info, and the filter drivers the repository defines (switched off
/// for `status`, see [`filters_off`]).
const CONFIG: [&str; 4] = ["config", "-z", "--show-scope", "--list"];

/// Every git command Patina runs (after [`PREFIX`]; `status` also after [`filters_off`]), in
/// this order: read-only ones only (checked by the test `git_reads_only`, and `read_with` runs
/// no other).
#[cfg(test)]
const COMMANDS: [&[&str]; 3] = [&CONFIG, &STATUS, &LOG];

/// What git knows about a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitInfo {
    /// The checked-out branch; `None` while HEAD is detached.
    pub branch: Option<String>,
    /// The commit HEAD points at (abbreviated to 7 characters); `None` before the first commit.
    pub head: Option<String>,
    /// The upstream as git names it (`origin/main`), if there is one.
    pub upstream: Option<String>,
    /// Commits ahead of and behind the upstream (both 0 without one).
    pub ahead: u32,
    pub behind: u32,
    /// Changed, conflicting and untracked files (an untracked folder counts once).
    pub changed: usize,
    /// The last commit: short hash and subject (one cleaned line).
    pub last: Option<(String, String)>,
    /// The upstream's branch name on its remote (`main` for `refs/heads/main`).
    pub remote_branch: Option<String>,
    /// The remote of the upstream (else `origin`), without user information.
    pub remote: Option<Remote>,
}

/// A remote's address as plugins get it: host and repository path, never a user or password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    /// Lower-case DNS name, without port.
    pub host: String,
    /// `owner/repo`: no leading or trailing `/`, no `.git`.
    pub path: String,
}

/// The `git` program on `PATH`, looked up once; `None`: no Git info at all.
pub fn git_program() -> Option<&'static Path> {
    static GIT: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIT.get_or_init(|| crate::envpath::find_in_path("git", std::env::var_os("PATH").as_deref()))
        .as_deref()
}

/// Whether `dir` is a folder the user may read and enter (others are never looked at).
pub fn within_reach(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    if !dir.is_absolute() || !dir.is_dir() {
        return false;
    }
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid NUL-terminated string that lives across the call.
    unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::X_OK) == 0 }
}

/// What git knows about `dir` (blocking: run it off the GUI thread); `None` when there is no
/// git, the folder is out of reach or not in a repository, or git fails or takes too long.
pub fn read(dir: &Path) -> Option<GitInfo> {
    read_with(git_program()?, dir)
}

/// [`read`] with the git program `git`.
pub fn read_with(git: &Path, dir: &Path) -> Option<GitInfo> {
    if !within_reach(dir) {
        return None;
    }
    // The configuration first: `status` must not run the repository's filter commands.
    let config = run(git, dir, &CONFIG)?;
    let config = config_entries(&config);
    let mut status = filters_off(&config)?;
    status.extend(STATUS.map(str::to_owned));
    let status: Vec<&str> = status.iter().map(String::as_str).collect();
    let mut info = parse_status(&run(git, dir, &status)?)?;
    info.last = run(git, dir, &LOG).and_then(|out| parse_log(&out));
    let (remote, merge) = upstream_of(&config, info.branch.as_deref());
    info.remote = remote;
    info.remote_branch = merge;
    Some(info)
}

/// The command line for `args` in `dir`: [`PREFIX`] and `args` as they are, an environment that
/// cannot make git write, prompt or fetch, and nothing inherited that points git elsewhere.
fn command(git: &Path, dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(git);
    command.args(PREFIX).args(args).current_dir(dir);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_EXTERNAL_DIFF",
        "GIT_TRACE",
    ] {
        command.env_remove(name);
    }
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        // No transport at all (older git ignores GIT_NO_LAZY_FETCH): overrides every
        // `protocol.*.allow` of the configuration.
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C");
    command
}

/// What a successful run of `git args` in `dir` printed.
fn run(git: &Path, dir: &Path, args: &[&str]) -> Option<String> {
    #[cfg(test)]
    tests::note_run(args);
    crate::subprocess::stdout_of(&mut command(git, dir, args), TIMEOUT, MAX_OUTPUT)
}

/// One entry of the `config -z --show-scope --list` output: scope, key and value.
type ConfigEntry<'a> = (&'a str, &'a str, &'a str);

/// The entries of the `config -z --show-scope --list` output (keys without a value are left out).
fn config_entries(config: &str) -> Vec<ConfigEntry<'_>> {
    let mut parts = config.split('\0');
    let mut entries = Vec::new();
    while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
        if let Some((key, value)) = entry.split_once('\n') {
            entries.push((scope, key, value));
        }
    }
    entries
}

/// `-c` options that give every filter driver the repository's own configuration defines (not
/// the user's global or the system one) an empty `clean` and `process` command: `status` would
/// run them on each file whose stat data changed (an unpacked archive, a copied folder). `None`
/// when a driver's name cannot be named after `-c` (it holds a `=`): such a folder is not read.
fn filters_off(config: &[ConfigEntry]) -> Option<Vec<String>> {
    let mut options = Vec::new();
    for (scope, key, _) in config {
        let Some((name, _)) = key
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
        else {
            continue;
        };
        if matches!(*scope, "system" | "global") {
            continue;
        }
        if name.contains('=') {
            return None;
        }
        for command in ["clean", "process"] {
            let option = format!("filter.{name}.{command}=");
            if !options.contains(&option) {
                options.extend(["-c".to_owned(), option]);
            }
        }
    }
    Some(options)
}

/// Reads `git status --porcelain=v2 --branch`.
fn parse_status(out: &str) -> Option<GitInfo> {
    let mut info = GitInfo::default();
    let mut seen_head = false;
    for line in out.lines() {
        if let Some(header) = line.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" if value != "(initial)" => {
                    info.head = Some(value.chars().take(7).collect());
                }
                "branch.head" => {
                    seen_head = true;
                    info.branch = (value != "(detached)").then(|| value.to_owned());
                }
                "branch.upstream" => info.upstream = Some(value.to_owned()),
                "branch.ab" => {
                    let mut parts = value.split(' ');
                    let mut count = |sign: char| {
                        parts
                            .next()
                            .and_then(|part| part.strip_prefix(sign))
                            .and_then(|digits| digits.parse().ok())
                            .unwrap_or(0)
                    };
                    info.ahead = count('+');
                    info.behind = count('-');
                }
                _ => {}
            }
        } else if matches!(line.get(..2), Some("1 " | "2 " | "u " | "? ")) {
            info.changed += 1;
        }
    }
    let fine = |name: &Option<String>| name.as_ref().is_none_or(|name| plain_name(name));
    if !seen_head || !fine(&info.branch) || !fine(&info.upstream) {
        return None;
    }
    Some(info)
}

/// A branch name that can be shown: not empty, not too long, no control or hidden characters.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name
            .chars()
            .any(|c| c.is_whitespace() || crate::cleantext::is_hidden(c))
}

/// Reads `git log -1 --format=%h%x00%s`: short hash and subject.
fn parse_log(out: &str) -> Option<(String, String)> {
    let (hash, subject) = out.trim_end_matches('\n').split_once('\0')?;
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let subject = crate::cleantext::one_line_max(subject, MAX_SUBJECT);
    Some((hash.to_owned(), subject))
}

/// The remote and the remote branch of `branch`'s upstream from the configuration: the
/// upstream's remote, else `origin`; the branch name of its `merge` ref.
fn upstream_of(config: &[ConfigEntry], branch: Option<&str>) -> (Option<Remote>, Option<String>) {
    // The last value of a key wins, as in git.
    let get = |key: &str| {
        config
            .iter()
            .rev()
            .find(|(_, name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, _, value)| *value)
    };
    let remote_name = branch
        .and_then(|branch| get(&format!("branch.{branch}.remote")))
        // `.`: the upstream is a local branch.
        .filter(|name| *name != ".")
        .unwrap_or("origin");
    let merge = branch
        .and_then(|branch| get(&format!("branch.{branch}.merge")))
        .and_then(|merge| merge.strip_prefix("refs/heads/"))
        .filter(|name| plain_name(name))
        .map(str::to_owned);
    let remote = get(&format!("remote.{remote_name}.url")).and_then(parse_remote);
    (remote, merge)
}

/// The host and repository path of a remote address: `https://`, `http://`, `ssh://`, `git://`
/// and the scp-like `user@host:path`. User information and port are dropped; local paths,
/// `file://` and anything odd give `None`.
pub fn parse_remote(url: &str) -> Option<Remote> {
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = scheme.to_ascii_lowercase();
            if !matches!(
                scheme.as_str(),
                "https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git"
            ) {
                return None;
            }
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit('@').next()?;
            // A port (`host:2222`) is dropped.
            (host.split(':').next()?, path)
        }
        None => {
            let (authority, path) = url.split_once(':')?;
            if authority.contains('/') {
                return None;
            }
            (authority.rsplit('@').next()?, path)
        }
    };
    let host = authority.to_ascii_lowercase();
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let path_ok = !path.is_empty()
        && path.len() <= 200
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'));
    (host_ok && path_ok).then(|| Remote {
        host,
        path: path.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// The argument vectors of the git commands this thread ran.
        static RUNS: RefCell<Vec<Vec<String>>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn note_run(args: &[&str]) {
        RUNS.with(|runs| {
            runs.borrow_mut()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect())
        });
    }

    fn take_runs() -> Vec<Vec<String>> {
        RUNS.with(|runs| std::mem::take(&mut *runs.borrow_mut()))
    }

    /// Git subcommands and options that only read. A command outside this list fails the test.
    fn read_only(argv: &[&str]) -> bool {
        let options_ok = |allowed: &[&str]| argv[1..].iter().all(|arg| allowed.contains(arg));
        match argv.first() {
            Some(&"status") => options_ok(&[
                "--porcelain=v2",
                "--branch",
                "--untracked-files=normal",
                "--ignore-submodules=dirty",
            ]),
            Some(&"log") => options_ok(&[
                "-1",
                "--no-show-signature",
                "--no-color",
                "--format=%h%x00%s",
            ]),
            // Reading the configuration only: never --add, --unset, --replace-all, a value to set.
            Some(&"config") => argv[1..] == ["-z", "--show-scope", "--list"],
            _ => false,
        }
    }

    #[test]
    fn git_reads_only() {
        // The prefix: no optional locks, no file system monitor of the repository.
        assert_eq!(
            PREFIX,
            [
                "--no-optional-locks",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "safe.bareRepository=explicit",
                "-c",
                "core.quotePath=true"
            ]
        );
        for args in COMMANDS {
            assert!(read_only(args), "not in the read-only list: {args:?}");
        }
        // The list itself refuses what writes or talks to servers.
        for writes in [
            &["fetch"][..],
            &["pull"],
            &["push"],
            &["gc"],
            &["status", "--porcelain=v2", "--find-renames"],
            &["config", "--add", "a.b", "c"],
            &["config", "-z", "--get-regexp", "--unset"],
            &["config", "-z", "--show-scope", "--list", "a.b"],
            &["remote", "update"],
            &["ls-remote"],
        ] {
            assert!(!read_only(writes), "{writes:?}");
        }
        // The environment of every command.
        let command = command(Path::new("/usr/bin/git"), Path::new("/"), &STATUS);
        let env: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        for (name, value) in [
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_ALLOW_PROTOCOL", ""),
        ] {
            assert!(
                env.contains(&(name.to_owned(), Some(value.to_owned()))),
                "{name}"
            );
        }
        assert!(env.contains(&("GIT_DIR".to_owned(), None)));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[..PREFIX.len()], PREFIX.map(std::ffi::OsStr::new));
        assert_eq!(command.get_program(), "/usr/bin/git");
    }

    /// Every file below `dir` with its bytes and permissions (and every folder).
    fn snapshot(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>, u32)> {
        use std::os::unix::fs::PermissionsExt;
        let mut out = Vec::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(path) = todo.pop() {
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let mode = meta.permissions().mode();
            if meta.is_dir() {
                for entry in std::fs::read_dir(&path).unwrap() {
                    todo.push(entry.unwrap().path());
                }
                out.push((path, None, mode));
            } else {
                out.push((path.clone(), Some(std::fs::read(&path).unwrap()), mode));
            }
        }
        out.sort();
        out
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new(git_program().expect("git"))
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.org")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.org")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn a_real_repository_is_read_and_left_byte_for_byte_as_it_was() {
        let Some(git_path) = git_program() else {
            eprintln!("no git: skipped");
            return;
        };
        let temp = crate::test_dir::TempDir::sub("git-info");
        let origin = temp.join("origin.git");
        let work = temp.join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&temp, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        git(&work, &["add", "a.txt"]);
        git(&work, &["commit", "-q", "-m", "First commit"]);
        git(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        // The remote's address as a user would have it, with a password in it.
        git(
            &work,
            &[
                "remote",
                "set-url",
                "origin",
                "https://me:secret@GitHub.com/owner/repo.git",
            ],
        );
        std::fs::write(work.join("a.txt"), "two\n").unwrap();
        git(&work, &["commit", "-q", "-am", "Second\tcommit"]);
        std::fs::write(work.join("a.txt"), "three\n").unwrap();
        std::fs::write(work.join("new.txt"), "new\n").unwrap();
        // Make the index stat-dirty so a writing status would refresh it.
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(work.join("a.txt"), "three\n").unwrap();
        let sub = work.join("sub");
        std::fs::create_dir(&sub).unwrap();

        let before = snapshot(&temp);
        take_runs();
        let info = read_with(git_path, &sub).expect("info");
        let after = snapshot(&temp);
        assert!(before == after, "the repository changed");
        assert!(!work.join(".git/index.lock").exists());

        assert_eq!(info.branch.as_deref(), Some("main"));
        assert_eq!(info.upstream.as_deref(), Some("origin/main"));
        assert_eq!((info.ahead, info.behind), (1, 0));
        assert_eq!(info.changed, 2);
        let (hash, subject) = info.last.clone().unwrap();
        assert_eq!(subject, "Second commit");
        assert_eq!(info.head.as_deref(), Some(&hash[..7]));
        assert_eq!(info.remote_branch.as_deref(), Some("main"));
        assert_eq!(
            info.remote,
            Some(Remote {
                host: "github.com".into(),
                path: "owner/repo".into()
            })
        );
        // Exactly the read-only commands ran.
        let runs = take_runs();
        assert_eq!(runs.len(), COMMANDS.len());
        for (ran, args) in runs.iter().zip(COMMANDS) {
            assert_eq!(ran, args);
        }

        // A folder outside a repository, and one that does not exist.
        assert_eq!(read_with(git_path, &temp), None);
        assert_eq!(read_with(git_path, &temp.join("missing")), None);
    }

    #[test]
    fn filters_of_the_repository_never_run() {
        let Some(git_path) = git_program() else {
            eprintln!("no git: skipped");
            return;
        };
        let temp = crate::test_dir::TempDir::sub("git-filters");
        let work = temp.join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(
            work.join(".gitattributes"),
            "a.txt filter=clean-one\nb.txt filter=Process.Two\n",
        )
        .unwrap();
        std::fs::write(work.join("a.txt"), "a\n").unwrap();
        std::fs::write(work.join("b.txt"), "b\n").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "Files"]);
        // As an unpacked archive comes: filters in the repository's own configuration, and
        // files whose stat data no longer fits the index.
        let mark = temp.join("ran");
        let command = format!("touch '{}'; cat", mark.display());
        git(&work, &["config", "filter.clean-one.clean", &command]);
        git(&work, &["config", "filter.Process.Two.process", &command]);
        std::thread::sleep(Duration::from_millis(1100));
        for name in ["a.txt", "b.txt"] {
            let data = std::fs::read(work.join(name)).unwrap();
            std::fs::write(work.join(name), data).unwrap();
        }
        let info = read_with(git_path, &work).expect("info");
        assert!(!mark.exists(), "a filter of the repository ran");
        assert_eq!(info.branch.as_deref(), Some("main"));
        // A driver whose name cannot follow `-c`: the folder is not read at all.
        git(&work, &["config", "filter.x=y.clean", &command]);
        std::fs::write(work.join(".gitattributes"), "a.txt filter=x=y\n").unwrap();
        assert_eq!(read_with(git_path, &work), None);
        assert!(!mark.exists(), "a filter of the repository ran");
    }

    #[test]
    fn a_file_name_that_is_no_utf8_still_counts() {
        use std::os::unix::ffi::OsStrExt;
        let Some(git_path) = git_program() else {
            eprintln!("no git: skipped");
            return;
        };
        let temp = crate::test_dir::TempDir::sub("git-latin1");
        let work = temp.join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        // Common for names with umlauts; git then prints the name's bytes as they are.
        git(&work, &["config", "core.quotePath", "false"]);
        std::fs::write(
            work.join(std::ffi::OsStr::from_bytes(b"gr\xfc\xdfe.txt")),
            "",
        )
        .unwrap();
        let info = read_with(git_path, &work).expect("info");
        assert_eq!(info.changed, 1);
    }

    #[test]
    fn a_bare_repository_inside_the_folders_is_not_read() {
        let Some(git_path) = git_program() else {
            eprintln!("no git: skipped");
            return;
        };
        let temp = crate::test_dir::TempDir::sub("git-bare");
        let work = temp.join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("a.txt"), "a\n").unwrap();
        git(&work, &["add", "a.txt"]);
        git(&work, &["commit", "-q", "-m", "First"]);
        // A bare repository checked in as plain files, with a work tree of its own choosing.
        git(&work, &["init", "-q", "--bare", "-b", "evil", "nested"]);
        let nested = work.join("nested");
        git(&nested, &["config", "core.bare", "false"]);
        git(
            &nested,
            &["config", "core.worktree", work.to_str().unwrap()],
        );
        assert_eq!(read_with(git_path, &nested), None);
        // The repository around it is read as ever.
        let info = read_with(git_path, &work).expect("info");
        assert_eq!(info.branch.as_deref(), Some("main"));
    }

    #[test]
    fn only_the_repository_s_own_filters_are_switched_off() {
        let config = config_entries(
            "global\0filter.lfs.process\ngit-lfs filter-process\0\
             system\0filter.sys.clean\nx\0\
             local\0filter.a.b.clean\nx\0local\0filter.a.b.smudge\nx\0\
             worktree\0filter.w.process\nx\0local\0filter.clean\nx\0",
        );
        assert_eq!(
            filters_off(&config).unwrap(),
            [
                "-c",
                "filter.a.b.clean=",
                "-c",
                "filter.a.b.process=",
                "-c",
                "filter.w.clean=",
                "-c",
                "filter.w.process="
            ]
        );
        assert_eq!(
            filters_off(&config_entries("local\0filter.=.clean\nx\0")),
            None
        );
        assert_eq!(filters_off(&[]), Some(Vec::new()));
    }

    #[test]
    fn porcelain_status_is_read() {
        let out = "# branch.oid 0123456789abcdef\n# branch.head feature/x\n\
                   # branch.upstream origin/feature/x\n# branch.ab +3 -12\n\
                   1 .M N... 100644 100644 100644 a a src/a.rs\n\
                   2 R. N... 100644 100644 100644 a a R100 b.rs\ta.rs\n\
                   u UU N... 1 2 3 4 a b c d c.rs\n? \"odd\\nname\"\n! ignored\n";
        let info = parse_status(out).unwrap();
        assert_eq!(info.branch.as_deref(), Some("feature/x"));
        assert_eq!(info.head.as_deref(), Some("0123456"));
        assert_eq!(info.upstream.as_deref(), Some("origin/feature/x"));
        assert_eq!((info.ahead, info.behind, info.changed), (3, 12, 4));
        // Detached, before the first commit, nothing at all.
        let detached = parse_status("# branch.oid abcdef1234\n# branch.head (detached)\n").unwrap();
        assert_eq!(detached.branch, None);
        assert_eq!(detached.head.as_deref(), Some("abcdef1"));
        let initial = parse_status("# branch.oid (initial)\n# branch.head main\n").unwrap();
        assert_eq!((initial.head, initial.upstream), (None, None));
        assert_eq!(parse_status(""), None);
        // A name with a hidden character is not shown.
        assert_eq!(parse_status("# branch.head a\u{202e}b\n"), None);
    }

    #[test]
    fn the_last_commit_is_one_clean_line() {
        assert_eq!(
            parse_log("abc1234\0Fix \x1b[31mit\u{200b}\n"),
            Some(("abc1234".into(), "Fix [31mit".into()))
        );
        assert_eq!(parse_log("zzz\0x"), None);
        assert_eq!(parse_log("abc"), None);
        let long = parse_log(&format!("abc1234\0{}", "x".repeat(500))).unwrap();
        assert_eq!(long.1.chars().count(), MAX_SUBJECT + 1);
    }

    #[test]
    fn the_upstream_remote_is_found_in_the_configuration() {
        let config = "global\0remote.origin.url\nhttps://example.org/old/one\0\
                      local\0remote.origin.url\nhttps://github.com/me/fork\0\
                      local\0remote.upstream.url\ngit@github.com:owner/repo.git\0\
                      local\0core.bare\0\
                      local\0branch.main.remote\nupstream\0\
                      local\0branch.main.merge\nrefs/heads/trunk\0";
        let config = &config_entries(config);
        let (remote, merge) = upstream_of(config, Some("main"));
        assert_eq!(remote.unwrap().path, "owner/repo");
        assert_eq!(merge.as_deref(), Some("trunk"));
        // Without an upstream: origin.
        let (remote, merge) = upstream_of(config, Some("other"));
        assert_eq!(remote.unwrap().path, "me/fork");
        assert_eq!(merge, None);
        let (remote, _) = upstream_of(config, None);
        assert_eq!(remote.unwrap().path, "me/fork");
        assert_eq!(upstream_of(&[], Some("main")), (None, None));
    }

    #[test]
    fn remote_addresses_lose_users_passwords_and_ports() {
        let remote = |url: &str| parse_remote(url).map(|r| format!("{} {}", r.host, r.path));
        for (url, want) in [
            ("https://github.com/owner/repo.git", "github.com owner/repo"),
            (
                "https://user:ghp_secret@GitHub.com/owner/repo/",
                "github.com owner/repo",
            ),
            ("http://git.example.org:8080/a/b/c", "git.example.org a/b/c"),
            (
                "ssh://git@github.com:22/owner/repo.git",
                "github.com owner/repo",
            ),
            ("git@github.com:owner/repo.git", "github.com owner/repo"),
            ("github.com:owner/repo", "github.com owner/repo"),
            ("git://example.org/x.git", "example.org x"),
        ] {
            assert_eq!(remote(url).as_deref(), Some(want), "{url}");
        }
        for url in [
            "/srv/repo.git",
            "./repo",
            "file:///srv/repo.git",
            "https://github.com/",
            "https://github.com/a/../b",
            "https://exa mple.org/a",
            "https://[::1]/a",
            "ext::sh -c touch% /tmp/x",
            "https://github.com/a b",
            "-oProxyCommand=x:a/b",
        ] {
            assert_eq!(remote(url), None, "{url}");
        }
    }

    #[test]
    fn folders_out_of_reach_are_not_read() {
        assert!(within_reach(Path::new("/")));
        assert!(!within_reach(Path::new("relative")));
        assert!(!within_reach(Path::new("/nonexistent/patina")));
        assert_eq!(
            read_with(Path::new("/nonexistent/git"), Path::new("/nonexistent")),
            None
        );
    }
}
