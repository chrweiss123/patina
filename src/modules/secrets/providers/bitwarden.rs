// SPDX-License-Identifier: GPL-3.0-or-later
//! Bitwarden and Vaultwarden through the official `bw` program, when it is installed (Patina
//! never installs it; without it the provider is missing and says so). Read only.
//!
//! * Unlocking runs `bw unlock --passwordfile /dev/stdin --raw`: the master password goes
//!   through a pipe to that one child, written once and closed, never into an argument
//!   (visible to every user in `ps`), the child's environment (readable in
//!   `/proc/<pid>/environ` by every process of the user while `bw` runs) or a file.
//! * The session key it prints is kept in memory only (a wiped buffer) and handed to later
//!   children as `BW_SESSION` in their environment only. It never goes into an argument, a
//!   file, a log or an error text.
//! * Every child starts with an empty environment plus an allow list (`PATH`, `HOME`, `XDG_*`,
//!   language, proxy and CA variables): a `BW_SESSION` or any other secret in Patina's own
//!   environment is never passed on.
//! * Every run has a time limit and a cap on its output (the list of items includes the
//!   passwords: it is read into a wiped buffer and only names, users and URLs are kept).
//! * Locking forgets the session key and runs `bw lock`.
//!
//! Limits: `std::process::Command` keeps its own copy of the environment it is given (not
//! wiped), the child's environment with `BW_SESSION` is readable by processes of the same user
//! (as with every use of `BW_SESSION`; `bw` takes it nowhere else but an argument), and `bw`
//! itself may contact the user's server.

use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use zeroize::Zeroizing;

use super::{
    read_wiped, EntryRef, Listing, ProviderEntry, ProviderError, ProviderState, Secret,
    SecretProvider, MAX_ENTRIES,
};

/// The variable that carries the master password to `bw unlock`.
/// Where `bw unlock` reads the master password: the first line of its standard input, a pipe
/// Patina writes once and closes.
const PASSWORD_FILE: &str = "/dev/stdin";
/// The variable `bw` reads the session key from.
const SESSION_VAR: &str = "BW_SESSION";

const SHORT: Duration = Duration::from_secs(20);
const LONG: Duration = Duration::from_secs(90);

const MAX_STATUS: usize = 64 * 1024;
const MAX_SESSION: usize = 4096;
const MAX_LIST: usize = 32 << 20;
const MAX_PASSWORD: usize = 64 * 1024;
const MAX_STDERR: u64 = 4096;

const NOT_INSTALLED: &str = NOT_INSTALLED_TEXT;
pub(super) const NOT_INSTALLED_TEXT: &str =
    "The Bitwarden program bw is not installed. Patina never installs it; install the Bitwarden CLI yourself to use it.";

/// What `bw status` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not logged in: `bw login` first (in a terminal).
    Unauthenticated,
    Locked,
    Unlocked,
}

/// The Bitwarden provider.
pub struct BitwardenProvider {
    program: Option<PathBuf>,
    session: Mutex<Option<Zeroizing<String>>>,
}

/// How a run of `bw` ended.
struct Output {
    success: bool,
    stdout: Zeroizing<Vec<u8>>,
    stderr: String,
}

/// Variables `bw` may inherit: where it finds itself and its data (`PATH`, `HOME`, `XDG_*`),
/// the language, and the proxy and CA settings it needs to reach the user's server. Nothing
/// else (no tokens, `SSH_AUTH_SOCK`, `AWS_*`, `PATINA_*`, no `BW_*` that redirects it).
fn inherited(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    matches!(
        name,
        "PATH"
            | "HOME"
            | "USER"
            | "LANG"
            | "TMPDIR"
            | "HTTP_PROXY"
            | "HTTPS_PROXY"
            | "NO_PROXY"
            | "http_proxy"
            | "https_proxy"
            | "no_proxy"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "NODE_EXTRA_CA_CERTS"
    ) || name.starts_with("XDG_")
        || name.starts_with("LC_")
}

/// The command line of a run: `bw --nointeraction <args>` with an empty environment, then
/// the allowed variables of `parent`, then `env` (and only that).
fn command_from(
    parent: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    program: &Path,
    args: &[&str],
    env: &[(&str, &[u8])],
) -> Command {
    let mut command = Command::new(program);
    command.arg("--nointeraction").args(args).env_clear();
    for (name, value) in parent {
        if inherited(&name) {
            command.env(name, value);
        }
    }
    for (name, value) in env {
        command.env(name, OsStr::from_bytes(value));
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn command(program: &Path, args: &[&str], env: &[(&str, &[u8])]) -> Command {
    command_from(std::env::vars_os(), program, args, env)
}

/// The first executable file `name` in the absolute folders of `path` (`$PATH`).
fn find_in(path: &OsStr, name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// A Bitwarden item id: a GUID (8-4-4-4-12 hex digits). Nothing else ever goes into an
/// argument of `bw`.
fn valid_id(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A session key as `bw unlock --raw` prints it: base64, one line.
fn valid_session(key: &str) -> bool {
    (16..=1024).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// What a failed run means, from `bw`'s message (it never holds a secret; only matched here,
/// never shown).
fn failure(stderr: &str) -> ProviderError {
    let lower = stderr.to_lowercase();
    if lower.contains("invalid master password") {
        ProviderError::WrongKey
    } else if lower.contains("not logged in") || lower.contains("unauthenticated") {
        ProviderError::Unavailable("Log in to Bitwarden first: run bw login in a terminal.")
    } else if lower.contains("locked") {
        ProviderError::Locked
    } else if lower.contains("not found") {
        ProviderError::NotFound
    } else {
        ProviderError::Failed("bw failed".to_owned())
    }
}

#[derive(Deserialize)]
struct StatusJson {
    status: String,
}

#[derive(Deserialize)]
struct ItemJson {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type", default)]
    kind: u32,
    #[serde(default)]
    login: Option<LoginJson>,
    #[serde(rename = "revisionDate", default)]
    revision_date: Option<String>,
}

#[derive(Deserialize)]
struct LoginJson {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    uris: Option<Vec<UriJson>>,
    /// Whether a one-time code's secret is there; the secret itself is passed over, never kept.
    #[serde(default, deserialize_with = "present")]
    totp: bool,
}

/// `true` for a value that is not `null` or empty, without keeping it.
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    struct Seen;
    impl<'de> serde::de::Visitor<'de> for Seen {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a one-time code or null")
        }
        fn visit_unit<E>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_none<E>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_some<D2: serde::Deserializer<'de>>(self, inner: D2) -> Result<bool, D2::Error> {
            inner.deserialize_any(Seen)
        }
        fn visit_str<E>(self, text: &str) -> Result<bool, E> {
            Ok(!text.trim().is_empty())
        }
        fn visit_borrowed_str<E>(self, text: &'de str) -> Result<bool, E> {
            Ok(!text.trim().is_empty())
        }
        fn visit_string<E>(self, mut text: String) -> Result<bool, E> {
            let seen = !text.trim().is_empty();
            zeroize::Zeroize::zeroize(&mut text);
            Ok(seen)
        }
        fn visit_bool<E>(self, _: bool) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_i64<E>(self, _: i64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_u64<E>(self, _: u64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_f64<E>(self, _: f64) -> Result<bool, E> {
            Ok(false)
        }
    }
    deserializer.deserialize_option(Seen)
}

#[derive(Deserialize)]
struct UriJson {
    #[serde(default)]
    uri: Option<String>,
}

/// Reads at most [`MAX_STDERR`] bytes of `reader` and drains the rest.
fn read_stderr(mut reader: impl Read) -> String {
    let mut bytes = Vec::new();
    let _ = (&mut reader).take(MAX_STDERR).read_to_end(&mut bytes);
    let _ = std::io::copy(&mut reader, &mut std::io::sink());
    String::from_utf8_lossy(&bytes).into_owned()
}

impl BitwardenProvider {
    /// `bw` from `$PATH` (missing when it is not there).
    pub fn find() -> Self {
        let program = std::env::var_os("PATH").and_then(|path| find_in(&path, "bw"));
        Self::with_program(program)
    }

    /// A given program (tests: a fake `bw`).
    pub fn with_program(program: Option<PathBuf>) -> Self {
        BitwardenProvider {
            program,
            session: Mutex::new(None),
        }
    }

    pub fn program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Option<Zeroizing<String>>> {
        self.session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `bw --nointeraction <args>` with `env` added to a cleaned environment.
    fn run(
        &self,
        args: &[&str],
        env: &[(&str, &[u8])],
        timeout: Duration,
        max: usize,
    ) -> Result<Output, ProviderError> {
        self.run_with_input(args, env, None, timeout, max)
    }

    /// [`Self::run`] with `input` on the child's standard input (a pipe, closed right after
    /// it is written); without it the input is `/dev/null`.
    fn run_with_input(
        &self,
        args: &[&str],
        env: &[(&str, &[u8])],
        input: Option<&[u8]>,
        timeout: Duration,
        max: usize,
    ) -> Result<Output, ProviderError> {
        let program = self
            .program
            .as_ref()
            .ok_or(ProviderError::Unavailable(NOT_INSTALLED))?;
        let mut command = command(program, args, env);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut child = crate::subprocess::retry_busy(|| command.spawn())
            .map_err(|_| ProviderError::Unavailable(NOT_INSTALLED))?;
        drop(command);
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            use std::io::Write;
            // A `bw` that ends before it reads (a failure) closes the pipe: its exit says why.
            let _ = stdin.write_all(input);
        }
        let deadline = Instant::now() + timeout;
        let (Some(mut stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ProviderError::Failed("bw failed".to_owned()));
        };
        let (out_tx, out_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = out_tx.send(read_wiped(&mut stdout, max, "output of bw"));
        });
        let (err_tx, err_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = err_tx.send(read_stderr(stderr));
        });
        let stop = |child: &mut std::process::Child| {
            let _ = child.kill();
            let _ = child.wait();
        };
        let left = || deadline.saturating_duration_since(Instant::now());
        let stdout = match out_rx.recv_timeout(left()) {
            Ok(Ok(stdout)) => stdout,
            Ok(Err(error)) => {
                stop(&mut child);
                return Err(error);
            }
            Err(_) => {
                stop(&mut child);
                return Err(ProviderError::Failed("bw took too long".to_owned()));
            }
        };
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    stop(&mut child);
                    return Err(ProviderError::Failed("bw took too long".to_owned()));
                }
            }
        };
        let stderr = err_rx
            .recv_timeout(left().max(Duration::from_millis(200)))
            .unwrap_or_default();
        Ok(Output {
            success: status.success(),
            stdout,
            stderr,
        })
    }

    /// The session key as environment for a child, or [`ProviderError::Locked`]. The lock on
    /// the key is not held while the child runs (up to 90 s): a lock wipes the key at once, and
    /// what a run brings after it is dropped.
    fn with_session<T>(
        &self,
        run: impl FnOnce(&[(&str, &[u8])]) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let key = self
            .session()
            .as_ref()
            .ok_or(ProviderError::Locked)?
            .clone();
        let result = run(&[(SESSION_VAR, key.as_bytes())]);
        match &*self.session() {
            Some(now) if **now == **key => result,
            _ => Err(ProviderError::Locked),
        }
    }

    /// What `bw status` says (with the session key when Patina holds one).
    pub fn status(&self) -> Result<Status, ProviderError> {
        let key = self.session().clone();
        let env: Vec<(&str, &[u8])> = key
            .as_ref()
            .map(|key| vec![(SESSION_VAR, key.as_bytes())])
            .unwrap_or_default();
        let output = self.run(&["status"], &env, SHORT, MAX_STATUS)?;
        if key.is_some() && self.session().is_none() {
            return Err(ProviderError::Locked);
        }
        if !output.success {
            return Err(failure(&output.stderr));
        }
        let parsed: StatusJson = serde_json::from_slice(&output.stdout)
            .map_err(|_| ProviderError::Corrupt("output of bw"))?;
        match parsed.status.as_str() {
            "unauthenticated" => Ok(Status::Unauthenticated),
            "locked" => Ok(Status::Locked),
            "unlocked" => Ok(Status::Unlocked),
            _ => Err(ProviderError::Corrupt("output of bw")),
        }
    }

    /// Unlocks the vault with the master password (`bw unlock`); the session key is kept in
    /// memory. A wrong password is [`ProviderError::WrongKey`].
    pub fn unlock(&self, master_password: &[u8]) -> Result<(), ProviderError> {
        // Empty, or with a byte that ends the first line `bw` reads (or a NUL): no master
        // password of a Bitwarden account can be typed with them.
        if master_password.is_empty()
            || master_password
                .iter()
                .any(|b| matches!(b, 0 | b'\n' | b'\r'))
        {
            return Err(ProviderError::WrongKey);
        }
        let mut line = Zeroizing::new(Vec::with_capacity(master_password.len() + 1));
        line.extend_from_slice(master_password);
        line.push(b'\n');
        let output = self.run_with_input(
            &["unlock", "--passwordfile", PASSWORD_FILE, "--raw"],
            &[],
            Some(&line),
            LONG,
            MAX_SESSION,
        )?;
        if !output.success {
            return Err(failure(&output.stderr));
        }
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|_| ProviderError::Corrupt("output of bw"))?;
        let key = text.trim();
        if !valid_session(key) {
            return Err(ProviderError::Corrupt("output of bw"));
        }
        let mut session = Zeroizing::new(String::new());
        session.reserve_exact(key.len());
        session.push_str(key);
        *self.session() = Some(session);
        Ok(())
    }
}

impl SecretProvider for BitwardenProvider {
    fn id(&self) -> String {
        "bitwarden".to_owned()
    }

    fn label(&self) -> String {
        crate::i18n::tr("Bitwarden (bw)").to_owned()
    }

    fn state(&self) -> ProviderState {
        if self.program.is_none() {
            return ProviderState::Missing;
        }
        if self.session().is_none() {
            return ProviderState::Locked;
        }
        match self.status() {
            Ok(Status::Unlocked) => ProviderState::Unlocked,
            Ok(_) => ProviderState::Locked,
            Err(_) => ProviderState::Missing,
        }
    }

    fn list(&self) -> Result<Listing, ProviderError> {
        let output = self.with_session(|env| self.run(&["list", "items"], env, LONG, MAX_LIST))?;
        if !output.success {
            return Err(failure(&output.stderr));
        }
        // Only the fields named in the types are kept; passwords and notes are passed over.
        let items: Vec<ItemJson> = serde_json::from_slice(&output.stdout)
            .map_err(|_| ProviderError::Corrupt("output of bw"))?;
        drop(output);
        let mut listing = Listing::default();
        for item in items {
            // Logins only (type 1): notes, cards and identities have no password.
            if item.kind != 1 || !valid_id(&item.id) {
                continue;
            }
            if listing.entries.len() >= MAX_ENTRIES {
                return Err(ProviderError::TooLarge("number of entries"));
            }
            let login = item.login.as_ref();
            let user = login.and_then(|l| l.username.as_deref()).unwrap_or("");
            let url = login
                .and_then(|l| l.uris.as_ref())
                .and_then(|uris| uris.iter().find_map(|u| u.uri.as_deref()))
                .unwrap_or("");
            let has_otp = login.is_some_and(|l| l.totp);
            let modified = item
                .revision_date
                .as_deref()
                .and_then(super::kdbx::xml::iso_seconds);
            listing.entries.push(
                ProviderEntry::shown(
                    EntryRef::new(item.id.to_ascii_lowercase()),
                    item.name.as_deref().unwrap_or(""),
                    user,
                    url,
                    "",
                )
                .with_otp(has_otp)
                .with_modified(modified),
            );
        }
        Ok(listing)
    }

    fn value(&self, entry: &EntryRef) -> Result<Secret, ProviderError> {
        if !valid_id(entry.as_str()) {
            return Err(ProviderError::NotFound);
        }
        let output = self.with_session(|env| {
            self.run(
                &["get", "password", entry.as_str()],
                env,
                SHORT,
                MAX_PASSWORD,
            )
        })?;
        if !output.success {
            return Err(failure(&output.stderr));
        }
        let mut stdout = output.stdout;
        if stdout.is_empty() {
            return Err(ProviderError::NoValue);
        }
        Ok(Secret::new(std::mem::take(&mut *stdout)))
    }

    /// `bw get totp <id>`: `bw` makes the code itself (the secret never comes to Patina).
    fn otp(&self, entry: &EntryRef, now: u64) -> Result<super::OtpCode, ProviderError> {
        if !valid_id(entry.as_str()) {
            return Err(ProviderError::NotFound);
        }
        let output = self.with_session(|env| {
            self.run(&["get", "totp", entry.as_str()], env, SHORT, MAX_STATUS)
        })?;
        if !output.success {
            return Err(match failure(&output.stderr) {
                ProviderError::NotFound => ProviderError::NoValue,
                other => other,
            });
        }
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|_| ProviderError::Corrupt("output of bw"))?
            .trim();
        if !(5..=10).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(ProviderError::NoValue);
        }
        let mut code = Zeroizing::new(String::with_capacity(text.len()));
        code.push_str(text);
        Ok(super::OtpCode {
            code,
            valid_for: 30 - now % 30,
        })
    }

    /// Forgets the session key, then runs `bw lock` (without the key).
    fn lock(&self) -> Result<(), ProviderError> {
        *self.session() = None;
        if self.program.is_none() {
            return Ok(());
        }
        let output = self.run(&["lock"], &[], SHORT, MAX_STATUS)?;
        if output.success {
            Ok(())
        } else {
            Err(failure(&output.stderr))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    const MASTER: &str = "ops-day master pass";
    const SESSION: &str = "c2Vzc2lvbi1rZXktb2YtdGhlLXRlc3Qtb3BzLWRheQ==";
    const ID_WEB: &str = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0";
    const ID_NOTE: &str = "11111111-2222-3333-4444-555555555555";

    /// A fake `bw` in a folder of the test: logs its arguments, where it saw the master
    /// password (its standard input, its environment) and whether it saw a session; answers
    /// like `bw` does.
    fn fake(dir: &Path) -> PathBuf {
        let log = dir.join("calls.log");
        let script = format!(
            r#"#!/bin/sh
log='{log}'
printf 'ARGS' >> "$log"; for a in "$@"; do printf ' [%s]' "$a" >> "$log"; done; echo >> "$log"
env | grep -qF '{master}' && echo 'PASSWORD-IN-ENV' >> "$log"
case "$2" in unlock) ;; *) if IFS= read -r x; then echo 'STDIN-NOT-EMPTY' >> "$log"; fi ;; esac
[ "$BW_SESSION" = '{session}' ] && echo 'SESSION-OK' >> "$log"
[ "$1" = "--nointeraction" ] || exit 9
shift
case "$1" in
status)
  if [ "$BW_SESSION" = '{session}' ]; then echo '{{"serverUrl":null,"status":"unlocked"}}'; else echo '{{"serverUrl":null,"status":"locked"}}'; fi ;;
unlock)
  [ "$2" = "--passwordfile" ] && [ "$3" = "/dev/stdin" ] && [ "$4" = "--raw" ] || exit 8
  IFS= read -r line < "$3"
  echo 'PASSWORD-ON-STDIN' >> "$log"
  if IFS= read -r more; then echo 'MORE-INPUT' >> "$log"; fi
  if [ "$line" = '{master}' ]; then printf '%s' '{session}'; else echo 'Invalid master password.' >&2; exit 1; fi ;;
list)
  [ "$BW_SESSION" = '{session}' ] || {{ echo 'Vault is locked.' >&2; exit 1; }}
  cat <<'EOF'
[{{"object":"item","id":"{web}","type":1,"name":"web01 \u202e admin","notes":"secret note","login":{{"uris":[{{"match":null,"uri":"ssh://web01.example.com"}}],"username":"root","password":"W3b-pw-in-list","totp":"otpauth://totp/x?secret=JBSWY3DPEHPK3PXP"}},"revisionDate":"2024-03-01T12:30:00.000Z"}},
 {{"object":"item","id":"{note}","type":2,"name":"a secure note","notes":"note text"}},
 {{"object":"item","id":"--evil","type":1,"name":"bad id","login":{{"password":"x"}}}}]
EOF
  ;;
get)
  [ "$BW_SESSION" = '{session}' ] || {{ echo 'Vault is locked.' >&2; exit 1; }}
  case "$2" in
  password)
    if [ "$3" = '{web}' ]; then printf 'W3b-pw'; else echo 'Not found.' >&2; exit 1; fi ;;
  totp)
    if [ "$3" = '{web}' ]; then echo '482913'; else echo 'Not found.' >&2; exit 1; fi ;;
  *) exit 7 ;;
  esac ;;
lock)
  echo 'Your vault is locked.' ;;
hang)
  exec sleep 30 ;;
*) exit 6 ;;
esac
"#,
            log = log.display(),
            session = SESSION,
            master = MASTER,
            web = ID_WEB,
            note = ID_NOTE,
        );
        let path = dir.join("bw");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn calls(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default()
    }

    /// No file in the folder holds the session key or the master password.
    fn assert_nothing_written(dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name() == Some(OsStr::new("bw")) {
                continue;
            }
            let content = std::fs::read(&path).unwrap();
            let text = String::from_utf8_lossy(&content);
            assert!(
                !text.contains(SESSION),
                "{} holds the session",
                path.display()
            );
            assert!(
                !text.contains(MASTER),
                "{} holds the password",
                path.display()
            );
        }
    }

    #[test]
    fn a_lock_during_a_run_of_bw_wipes_the_key_at_once_and_the_run_gives_nothing() {
        use std::time::{Duration, Instant};
        let dir = TempDir::for_programs();
        let started = dir.0.join("started");
        let release = dir.0.join("release");
        let path = dir.0.join("bw");
        // `list` says it started, then waits for the test (at most 20 s).
        let script = format!(
            r#"#!/bin/sh
shift
case "$1" in
unlock) printf '%s' '{SESSION}' ;;
list) : > '{started}'; n=0; while [ ! -e '{release}' ] && [ $n -lt 200 ]; do sleep 0.1; n=$((n+1)); done; echo '[]' ;;
lock) echo locked ;;
*) exit 6 ;;
esac
"#,
            started = started.display(),
            release = release.display(),
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let provider = BitwardenProvider::with_program(Some(path));
        provider.unlock(MASTER.as_bytes()).unwrap();
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| provider.list());
            let until = Instant::now() + Duration::from_secs(60);
            while !started.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(started.exists());
            let at = Instant::now();
            provider.lock().unwrap();
            let waited = at.elapsed();
            std::fs::write(&release, b"").unwrap();
            assert!(waited < Duration::from_secs(5), "the lock waited for bw");
            assert!(provider.session().is_none());
            assert_eq!(reader.join().unwrap().err(), Some(ProviderError::Locked));
        });
    }

    #[test]
    fn unlock_list_get_and_lock_through_bw() {
        let dir = TempDir::for_programs();
        let provider = BitwardenProvider::with_program(Some(fake(&dir.0)));
        assert_eq!(provider.state(), ProviderState::Locked);
        assert_eq!(provider.list().err(), Some(ProviderError::Locked));
        assert_eq!(provider.status(), Ok(Status::Locked));
        assert_eq!(provider.unlock(b"wrong"), Err(ProviderError::WrongKey));
        assert_eq!(provider.unlock(b""), Err(ProviderError::WrongKey));
        assert_eq!(provider.unlock(b"ops\0day"), Err(ProviderError::WrongKey));
        // A second line would not reach `bw` (it reads the first line only).
        assert_eq!(
            provider.unlock(format!("x\n{MASTER}").as_bytes()),
            Err(ProviderError::WrongKey)
        );
        assert_eq!(
            provider.unlock(format!("{MASTER}\r").as_bytes()),
            Err(ProviderError::WrongKey)
        );
        provider.unlock(MASTER.as_bytes()).unwrap();
        assert_eq!(provider.status(), Ok(Status::Unlocked));
        assert_eq!(provider.state(), ProviderState::Unlocked);
        let listing = provider.list().unwrap();
        assert_eq!(
            listing.entries,
            [ProviderEntry::shown(
                EntryRef::new(ID_WEB),
                "web01 admin",
                "root",
                "ssh://web01.example.com",
                ""
            )
            .with_otp(true)
            .with_modified(Some(1_709_296_200))]
        );
        assert_eq!(
            provider.value(&EntryRef::new(ID_WEB)).unwrap().expose(),
            b"W3b-pw"
        );
        // The one-time code comes from bw (the secret stays there); none for the note.
        let code = provider.otp(&EntryRef::new(ID_WEB), 100).unwrap();
        assert_eq!((code.code.as_str(), code.valid_for), ("482913", 20));
        assert_eq!(
            provider.otp(&EntryRef::new(ID_NOTE), 100).err(),
            Some(ProviderError::NoValue)
        );
        assert_eq!(
            provider.value(&EntryRef::new(ID_NOTE)).err(),
            Some(ProviderError::NotFound)
        );
        provider.lock().unwrap();
        assert_eq!(provider.state(), ProviderState::Locked);
        assert_eq!(provider.list().err(), Some(ProviderError::Locked));
        let log = calls(&dir.0);
        // The master password reached the two unlock runs on their standard input only (one
        // line, then the end), never an environment, another run, or an argument; the session
        // only the runs after the unlock that needed it (never `lock`).
        assert_eq!(log.matches("PASSWORD-ON-STDIN").count(), 2, "{log}");
        assert!(!log.contains("PASSWORD-IN-ENV"), "{log}");
        assert!(!log.contains("STDIN-NOT-EMPTY"), "{log}");
        assert!(!log.contains("MORE-INPUT"), "{log}");
        assert!(!log.contains(SESSION));
        assert!(!log.contains(MASTER));
        assert!(
            log.contains("ARGS [--nointeraction] [unlock] [--passwordfile] [/dev/stdin] [--raw]")
        );
        let lines: Vec<&str> = log.lines().collect();
        let lock_line = lines.iter().rposition(|l| l.contains("[lock]")).unwrap();
        assert!(!lines
            .get(lock_line + 1)
            .copied()
            .unwrap_or("")
            .contains("SESSION-OK"));
        assert_nothing_written(&dir.0);
    }

    #[test]
    fn ids_never_reach_bw_unless_they_are_guids() {
        let dir = TempDir::for_programs();
        let provider = BitwardenProvider::with_program(Some(fake(&dir.0)));
        provider.unlock(MASTER.as_bytes()).unwrap();
        for bad in [
            "",
            "--evil",
            "web01",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0 --raw",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1fg",
            "0f1e2d3c4b5a-6978-8796-a5b4-c3d2e1f0",
        ] {
            assert_eq!(
                provider.value(&EntryRef::new(bad)).err(),
                Some(ProviderError::NotFound),
                "{bad:?}"
            );
            assert_eq!(
                provider.otp(&EntryRef::new(bad), 0).err(),
                Some(ProviderError::NotFound),
                "{bad:?}"
            );
        }
        assert!(!calls(&dir.0).contains("[get]"));
    }

    #[test]
    fn bw_runs_with_an_empty_environment_and_an_allow_list() {
        let dir = TempDir::for_programs();
        let out = dir.0.join("env.log");
        let path = dir.0.join("bw");
        std::fs::write(
            &path,
            format!("#!/bin/sh\n/usr/bin/env > '{}'\n", out.display()),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let parent = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/home/x"),
            ("XDG_CONFIG_HOME", "/home/x/.config"),
            ("LC_ALL", "C"),
            ("HTTPS_PROXY", "http://proxy:3128"),
            ("BW_SESSION", "parent-session"),
            ("BW_SERVER", "https://evil.example"),
            ("PATINA_BW_PASSWORD", "parent-password"),
            ("PATINA_TOKEN", "t"),
            ("SSH_AUTH_SOCK", "/run/agent"),
            ("AWS_SECRET_ACCESS_KEY", "k"),
            ("GITHUB_TOKEN", "g"),
        ]
        .map(|(k, v)| (k.into(), v.into()));
        let mut command = command_from(
            parent,
            &path,
            &["status"],
            &[(SESSION_VAR, SESSION.as_bytes())],
        );
        assert!(command.status().unwrap().success());
        let seen = std::fs::read_to_string(&out).unwrap();
        let mut names: Vec<&str> = seen.lines().filter_map(|l| l.split('=').next()).collect();
        names.sort_unstable();
        // The shell adds PWD (and maybe SHLVL, _) itself.
        names.retain(|n| !matches!(*n, "PWD" | "SHLVL" | "_" | "OLDPWD"));
        assert_eq!(
            names,
            [
                "BW_SESSION",
                "HOME",
                "HTTPS_PROXY",
                "LC_ALL",
                "PATH",
                "XDG_CONFIG_HOME"
            ]
        );
        assert!(seen.contains(&format!("BW_SESSION={SESSION}")));
        // Without a session of its own, the parent's session is not passed on either.
        let plain = command_from(
            [("BW_SESSION".into(), "x".into())],
            Path::new("/bin/bw"),
            &["status"],
            &[],
        );
        assert!(plain.get_envs().all(|(_, v)| v.is_none()));
        let args: Vec<_> = plain.get_args().collect();
        assert_eq!(args, ["--nointeraction", "status"]);
    }

    #[test]
    fn a_missing_program_is_missing_with_a_hint() {
        let provider = BitwardenProvider::with_program(None);
        assert_eq!(provider.state(), ProviderState::Missing);
        assert_eq!(
            provider.unlock(b"x"),
            Err(ProviderError::Unavailable(NOT_INSTALLED))
        );
        let dir = TempDir::new();
        assert_eq!(find_in(dir.0.as_os_str(), "bw"), None);
        assert_eq!(find_in(OsStr::new("relative/dir:"), "bw"), None);
        let gone = BitwardenProvider::with_program(Some(dir.0.join("bw")));
        assert_eq!(
            gone.unlock(b"x"),
            Err(ProviderError::Unavailable(NOT_INSTALLED))
        );
    }

    #[test]
    fn hanging_or_flooding_programs_are_stopped() {
        let dir = TempDir::for_programs();
        let provider = BitwardenProvider::with_program(Some(fake(&dir.0)));
        let started = Instant::now();
        let result = provider.run(&["hang"], &[], Duration::from_millis(300), 1024);
        assert_eq!(
            result.err(),
            Some(ProviderError::Failed("bw took too long".into()))
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        // Output over the cap.
        let flood = dir.0.join("flood");
        std::fs::write(&flood, "#!/bin/sh\nexec yes\n").unwrap();
        std::fs::set_permissions(&flood, std::fs::Permissions::from_mode(0o755)).unwrap();
        let provider = BitwardenProvider::with_program(Some(flood));
        let result = provider.run(&["status"], &[], Duration::from_secs(10), 4096);
        assert_eq!(result.err(), Some(ProviderError::TooLarge("output of bw")));
    }

    #[test]
    fn garbage_answers_are_refused() {
        let dir = TempDir::for_programs();
        let liar = dir.0.join("bw");
        std::fs::write(
            &liar,
            "#!/bin/sh\ncase \"$2\" in unlock) printf 'not a key; rm -rf /' ;; status) echo '[1,2' ;; *) echo '{}' ;; esac\n",
        )
        .unwrap();
        std::fs::set_permissions(&liar, std::fs::Permissions::from_mode(0o755)).unwrap();
        let provider = BitwardenProvider::with_program(Some(liar));
        assert_eq!(
            provider.unlock(b"x"),
            Err(ProviderError::Corrupt("output of bw"))
        );
        assert_eq!(
            provider.status(),
            Err(ProviderError::Corrupt("output of bw"))
        );
        assert_eq!(provider.state(), ProviderState::Locked);
    }

    #[test]
    fn ids_and_session_keys_are_checked() {
        assert!(valid_id(ID_WEB));
        assert!(valid_id(&ID_WEB.to_uppercase()));
        assert!(!valid_id("0f1e2d3c-4b5a-6978-8796"));
        assert!(valid_session(SESSION));
        assert!(!valid_session("short"));
        assert!(!valid_session("has space in it and is long enough"));
        assert!(!valid_session(&"a".repeat(2000)));
    }
}
