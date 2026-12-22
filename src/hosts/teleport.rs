// SPDX-License-Identifier: GPL-3.0-or-later
//! Nodes from Teleport (`tsh ls --format=json`).
//!
//! The source is active only if `tsh` is found in `PATH` (searched here, absolute
//! directories only, no shell) and `tsh status` reports a valid login: exit code
//! 0 and no "Not logged in" (an expired login also exits with 1). Otherwise it
//! yields no hosts and no error.
//!
//! `tsh` runs as its own process with stdin closed, a timeout (3 s for
//! `status`, 5 s for `ls`; the child is killed when it runs out) and a cap of
//! 8 MiB on its output. Its stderr is discarded. Nothing is stored; Patina
//! never sees credentials, `tsh` keeps its own login. The hosts connect with
//! `tsh ssh`.

use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::launch::validate_host;
use super::{Connect, Host, HostSource, SourceId, SOURCE_TELEPORT};
use crate::i18n::{fill, tr};

const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
const LIST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

/// Whether Teleport can be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NotInstalled,
    NotLoggedIn,
    LoggedIn,
}

/// The Teleport source.
pub struct TeleportSource {
    tsh: Option<PathBuf>,
    status_timeout: Duration,
    list_timeout: Duration,
}

impl TeleportSource {
    /// Uses `tsh` from `PATH`. In tests: never the real one.
    pub fn new() -> Self {
        Self {
            tsh: find_tsh(),
            status_timeout: STATUS_TIMEOUT,
            list_timeout: LIST_TIMEOUT,
        }
    }

    /// An explicit program and timeouts.
    #[cfg(test)]
    pub fn with_program(tsh: PathBuf, status_timeout: Duration, list_timeout: Duration) -> Self {
        Self {
            tsh: Some(tsh),
            status_timeout,
            list_timeout,
        }
    }

    /// Installed and logged in? Blocks up to the status timeout.
    pub fn status(&self) -> Status {
        let Some(tsh) = &self.tsh else {
            return Status::NotInstalled;
        };
        match run(tsh, &["status"], self.status_timeout, MAX_OUTPUT) {
            Ok(Output { status, stdout })
                if status.success()
                    && !String::from_utf8_lossy(&stdout).contains("Not logged in") =>
            {
                Status::LoggedIn
            }
            _ => Status::NotLoggedIn,
        }
    }
}

impl HostSource for TeleportSource {
    fn id(&self) -> &str {
        SOURCE_TELEPORT
    }

    fn label(&self) -> String {
        "Teleport".to_owned()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let Some(tsh) = &self.tsh else {
            return Ok(Vec::new());
        };
        if self.status() != Status::LoggedIn {
            return Ok(Vec::new());
        }
        let output = run(tsh, &["ls", "--format=json"], self.list_timeout, MAX_OUTPUT)
            .map_err(|err| err.message())?;
        if !output.status.success() {
            return Err(tr("\"tsh ls\" failed.").to_owned());
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| tr("\"tsh ls\" returned invalid output.").to_owned())?;
        Ok(parse_nodes(&text)?
            .into_iter()
            .map(|name| Host {
                name,
                user: None,
                source: SourceId::Teleport,
                connect: Connect::Tsh,
            })
            .collect())
    }
}

/// `tsh` from `PATH`; `None` in tests, so they never run the real one.
pub fn find_tsh() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    find_in_path("tsh", std::env::var_os("PATH").as_deref())
}

/// The first executable regular file `name` in the directories of `path`.
/// Relative and empty entries (which would mean the current directory) are
/// skipped.
pub fn find_in_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| {
            std::fs::metadata(file)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// Node host names from the JSON of `tsh ls --format=json`: an array of
/// resources (also accepted: an object with an `items` or `nodes` array).
/// Resources of another `kind` than `node` are skipped. The name is
/// `spec.hostname`, else `metadata.name`; invalid names and duplicates
/// (case-insensitive) are dropped. Sorted as `tsh` returns them.
pub fn parse_nodes(json: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|_| tr("\"tsh ls\" returned invalid output.").to_owned())?;
    let items = match &value {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(object) => {
            match object.get("items").or_else(|| object.get("nodes")) {
                Some(serde_json::Value::Array(items)) => items,
                _ => return Err(tr("\"tsh ls\" returned invalid output.").to_owned()),
            }
        }
        serde_json::Value::Null => return Ok(Vec::new()),
        _ => return Err(tr("\"tsh ls\" returned invalid output.").to_owned()),
    };
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    for item in items {
        if item
            .get("kind")
            .and_then(|kind| kind.as_str())
            .is_some_and(|kind| kind != "node")
        {
            continue;
        }
        let hostname = item
            .pointer("/spec/hostname")
            .and_then(|name| name.as_str())
            .filter(|name| !name.is_empty());
        let name = hostname.or_else(|| {
            item.pointer("/metadata/name")
                .and_then(|name| name.as_str())
        });
        if let Some(name) = name.filter(|name| validate_host(name)) {
            if seen.insert(name.to_ascii_lowercase()) {
                names.push(name.to_owned());
            }
        }
    }
    Ok(names)
}

struct Output {
    status: ExitStatus,
    stdout: Vec<u8>,
}

enum RunError {
    Start(std::io::Error),
    Timeout,
    TooLarge,
    Read,
}

impl RunError {
    fn message(&self) -> String {
        match self {
            Self::Start(err) => fill(
                tr("Could not start tsh: {error}"),
                &[("error", &super::printable(&err.to_string()))],
            ),
            Self::Timeout => tr("\"tsh ls\" did not answer in time.").to_owned(),
            Self::TooLarge | Self::Read => tr("\"tsh ls\" returned invalid output.").to_owned(),
        }
    }
}

/// Runs `program args` without a shell, stdin closed, stderr discarded. Kills
/// the child when it takes longer than `timeout` or writes more than `max`
/// bytes.
fn run(program: &Path, args: &[&str], timeout: Duration, max: u64) -> Result<Output, RunError> {
    let mut child = spawn(program, args).map_err(RunError::Start)?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(RunError::Read);
    };
    let (tx, rx) = mpsc::channel();
    // The reader ends at EOF: when the child exits or is killed.
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = (&mut stdout)
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + timeout;
    let outcome = loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Ok(bytes)) if bytes.len() as u64 > max => break Err(RunError::TooLarge),
            Ok(Ok(bytes)) => break Ok(bytes),
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => break Err(RunError::Read),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                break Err(RunError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    let stdout = match outcome {
        Ok(stdout) => stdout,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
    };
    // Output is complete; the child exits now or is made to.
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Output { status, stdout }),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Timeout);
            }
        }
    }
}

fn spawn(program: &Path, args: &[&str]) -> std::io::Result<std::process::Child> {
    let command = || {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    };
    // "Text file busy": the program is being replaced right now; try again shortly.
    for _ in 0..3 {
        match command().spawn() {
            Err(err) if err.raw_os_error() == Some(26) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            other => return other,
        }
    }
    command().spawn()
}

#[cfg(test)]
mod tests {
    use super::super::files::test_support::TempDir;
    use super::*;

    /// A sample in the shape of `tsh ls --format=json` (Teleport 18).
    const SAMPLE: &str = r#"[
      {"kind":"node","sub_kind":"teleport","version":"v2",
       "metadata":{"name":"0b6f-uuid","labels":{"env":"live"},"expires":"2026-12-21T12:00:00Z"},
       "spec":{"addr":"","hostname":"dns-live-01","rotation":{"current_id":"","started":"0001-01-01T00:00:00Z"},"version":"18.1.0"}},
      {"kind":"node","version":"v2","metadata":{"name":"web01"},"spec":{"hostname":""}},
      {"kind":"node","version":"v2","metadata":{"name":"x"},"spec":{"hostname":"DNS-LIVE-01"}},
      {"kind":"node","version":"v2","metadata":{"name":"bad"},"spec":{"hostname":"-oProxyCommand=x"}},
      {"kind":"app","metadata":{"name":"grafana"}},
      {"metadata":{"name":"no-kind"}},
      {"kind":"node"},
      42
    ]"#;

    #[test]
    fn parses_node_names() {
        assert_eq!(
            parse_nodes(SAMPLE).unwrap(),
            ["dns-live-01", "web01", "no-kind"]
        );
        assert_eq!(parse_nodes("[]").unwrap(), Vec::<String>::new());
        assert_eq!(parse_nodes("null").unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_nodes(r#"{"items":[{"spec":{"hostname":"a"}}]}"#).unwrap(),
            ["a"]
        );
        assert!(parse_nodes("ERROR: not logged in").is_err());
        assert!(parse_nodes("\"x\"").is_err());
        assert!(parse_nodes(r#"{"other":1}"#).is_err());
    }

    #[test]
    fn path_search_skips_relative_entries() {
        let temp = TempDir::new();
        let bin = temp.0.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        assert_eq!(
            find_in_path("tool", Some(bin.as_os_str())),
            None,
            "not executable"
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([PathBuf::from("/nonexistent"), bin.clone()]).unwrap();
        assert_eq!(find_in_path("tool", Some(&path)), Some(tool));
        assert_eq!(find_in_path("tool", Some(OsStr::new("bin:.:"))), None);
        assert_eq!(find_in_path("tool", None), None);
        std::fs::create_dir_all(bin.join("dir")).unwrap();
        assert_eq!(find_in_path("dir", Some(bin.as_os_str())), None);
        assert_eq!(find_tsh(), None);
    }

    /// A fake `tsh`: a shell script answering `status` and `ls`.
    fn fake_tsh(temp: &TempDir, status: &str, ls: &str) -> PathBuf {
        let path = temp.0.join("tsh");
        let script =
            format!("#!/bin/sh\ncase \"$1\" in\n  status) {status} ;;\n  ls) {ls} ;;\nesac\n");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn fake_source(path: PathBuf) -> TeleportSource {
        TeleportSource::with_program(path, Duration::from_secs(3), Duration::from_millis(1500))
    }

    #[test]
    fn logged_in_lists_nodes() {
        let temp = TempDir::new();
        let json = temp.0.join("nodes.json");
        std::fs::write(&json, SAMPLE).unwrap();
        let tsh = fake_tsh(
            &temp,
            "echo '> Profile URL: x'; exit 0",
            &format!("[ \"$2\" = --format=json ] && cat '{}'", json.display()),
        );
        let source = fake_source(tsh);
        assert_eq!(source.status(), Status::LoggedIn);
        let hosts = source.load().unwrap();
        assert_eq!(hosts.len(), 3);
        assert_eq!(
            hosts[0],
            Host {
                name: "dns-live-01".into(),
                user: None,
                source: SourceId::Teleport,
                connect: Connect::Tsh
            }
        );
    }

    #[test]
    fn not_logged_in_or_expired_means_no_hosts() {
        let temp = TempDir::new();
        let source = fake_source(fake_tsh(
            &temp,
            "echo 'ERROR: Not logged in.' >&2; exit 1",
            "echo '[{\"spec\":{\"hostname\":\"a\"}}]'",
        ));
        assert_eq!(source.status(), Status::NotLoggedIn);
        assert_eq!(source.load().unwrap(), []);
        let temp = TempDir::new();
        let source = fake_source(fake_tsh(&temp, "echo 'Not logged in'; exit 0", "echo '[]'"));
        assert_eq!(source.status(), Status::NotLoggedIn);
        let missing = TeleportSource {
            tsh: None,
            status_timeout: STATUS_TIMEOUT,
            list_timeout: LIST_TIMEOUT,
        };
        assert_eq!(missing.status(), Status::NotInstalled);
        assert_eq!(missing.load().unwrap(), []);
        assert_eq!(TeleportSource::new().load().unwrap(), []);
    }

    #[test]
    fn failures_are_reported() {
        let temp = TempDir::new();
        assert!(fake_source(fake_tsh(&temp, "exit 0", "echo garbage"))
            .load()
            .is_err());
        let temp = TempDir::new();
        assert!(fake_source(fake_tsh(&temp, "exit 0", "echo '[]'; exit 3"))
            .load()
            .is_err());
        let gone = TeleportSource::with_program(
            PathBuf::from("/nonexistent/tsh"),
            STATUS_TIMEOUT,
            LIST_TIMEOUT,
        );
        assert_eq!(gone.status(), Status::NotLoggedIn);
    }

    #[test]
    fn a_hanging_tsh_is_killed() {
        let temp = TempDir::new();
        let source = fake_source(fake_tsh(&temp, "exit 0", "exec sleep 30"));
        let start = Instant::now();
        let err = source.load().unwrap_err();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(err, "\"tsh ls\" did not answer in time.");
    }

    #[test]
    fn output_is_capped() {
        let temp = TempDir::new();
        let tsh = fake_tsh(&temp, "exit 0", "exec yes");
        let started = Instant::now();
        let result = run(&tsh, &["ls"], Duration::from_secs(5), 64 * 1024);
        assert!(matches!(result, Err(RunError::TooLarge)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
