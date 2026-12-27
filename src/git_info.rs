// SPDX-License-Identifier: GPL-3.0-or-later
//! What `git` knows about the folder of a local pane: branch, changed files, ahead/behind of the
//! upstream, the last commit and the remote (see `git_app.rs`, which shows it in the pane's
//! header row, and `plugin::api`, which hands branch and remote to plugins with `pane.git`).
//!
//! **Read only, local only.** Patina runs exactly the three commands of [`COMMANDS`] (checked by
//! a test), with fixed argument vectors and never through a shell: `status`, `log -1` and a
//! `config --get-regexp`. None of them talks to a server or writes: `--no-optional-locks` and
//! `GIT_OPTIONAL_LOCKS=0` keep `status` from refreshing the index, `GIT_NO_LAZY_FETCH=1` keeps a
//! partial clone from fetching missing objects, `core.fsmonitor=false` keeps a repository's
//! configuration from starting a file system monitor, `--no-show-signature` keeps `log` from
//! running gpg, and `GIT_TERMINAL_PROMPT=0` makes sure nothing ever waits for input. Each command
//! has a time limit and a cap on its output (`subprocess::run`). Git's own `safe.directory` check
//! refuses repositories of other users; folders the user cannot read are not looked at.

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
/// index), no file system monitor from the repository's configuration.
const PREFIX: [&str; 3] = ["--no-optional-locks", "-c", "core.fsmonitor=false"];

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
/// The remotes' addresses and the branches' upstreams (`remote.<name>.url`,
/// `branch.<name>.remote`, `branch.<name>.merge`), as `key\nvalue\0` entries.
const CONFIG: [&str; 4] = [
    "config",
    "-z",
    "--get-regexp",
    r"^(remote\..+\.url|branch\..+\.(remote|merge))$",
];

/// Every git command Patina runs (after [`PREFIX`]): read-only ones only (checked by the test
/// `git_reads_only`, and `read_with` runs no other).
#[cfg(test)]
const COMMANDS: [&[&str]; 3] = [&STATUS, &LOG, &CONFIG];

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
    let mut info = parse_status(&run(git, dir, &STATUS)?)?;
    info.last = run(git, dir, &LOG).and_then(|out| parse_log(&out));
    let config = run(git, dir, &CONFIG).unwrap_or_default();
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

/// The remote and the remote branch of `branch`'s upstream from the `config -z --get-regexp`
/// output: the upstream's remote, else `origin`; the branch name of its `merge` ref.
fn upstream_of(config: &str, branch: Option<&str>) -> (Option<Remote>, Option<String>) {
    let entries: Vec<(&str, &str)> = config
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .collect();
    let get = |key: &str| {
        entries
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| *value)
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
            Some(&"config") => {
                argv.len() == 4
                    && argv[1] == "-z"
                    && argv[2] == "--get-regexp"
                    && !argv[3].starts_with('-')
            }
            _ => false,
        }
    }

    #[test]
    fn git_reads_only() {
        // The prefix: no optional locks, no file system monitor of the repository.
        assert_eq!(
            PREFIX,
            ["--no-optional-locks", "-c", "core.fsmonitor=false"]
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
        ] {
            assert!(
                env.contains(&(name.to_owned(), Some(value.to_owned()))),
                "{name}"
            );
        }
        assert!(env.contains(&("GIT_DIR".to_owned(), None)));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[..3], PREFIX.map(std::ffi::OsStr::new));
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
        let config = "remote.origin.url\nhttps://github.com/me/fork\0\
                      remote.upstream.url\ngit@github.com:owner/repo.git\0\
                      branch.main.remote\nupstream\0branch.main.merge\nrefs/heads/trunk\0";
        let (remote, merge) = upstream_of(config, Some("main"));
        assert_eq!(remote.unwrap().path, "owner/repo");
        assert_eq!(merge.as_deref(), Some("trunk"));
        // Without an upstream: origin.
        let (remote, merge) = upstream_of(config, Some("other"));
        assert_eq!(remote.unwrap().path, "me/fork");
        assert_eq!(merge, None);
        let (remote, _) = upstream_of(config, None);
        assert_eq!(remote.unwrap().path, "me/fork");
        assert_eq!(upstream_of("", Some("main")), (None, None));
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
