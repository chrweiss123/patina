// SPDX-License-Identifier: GPL-3.0-or-later
//! Crash reports: when Patina panics (in any thread) a small text file `crash-<time>.txt`
//! is written to the state directory (mode 600, directory 700). At the next start a
//! dismissible hint shows where it is. Nothing is sent anywhere.
//!
//! A report holds: the Patina version and build, platform, kernel and distribution name,
//! the time (UTC), the thread name, the panic message and location, and a backtrace.
//! It never holds: screen or terminal contents, environment variables, host names, the
//! configuration, command lines, or the home directory (shown as `~`). The report is cut
//! at 64 KB. At most [`KEEP_FILES`] reports are kept; older ones are removed at startup.
//!
//! The hook is installed from `main` only (`install`); tests use `build_report` and
//! `write_report` with their own directories and data.

use std::any::Any;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::logging::{file_stamp, iso_time, make_state_dir, no_follow, now_secs, strip_home};

/// Reports kept; older ones are deleted at startup.
pub const KEEP_FILES: usize = 10;
/// A report is never longer than this.
pub const MAX_REPORT_BYTES: usize = 64 * 1024;
/// The panic message is cut at this many characters before it goes into the report.
const MAX_MESSAGE_CHARS: usize = 4000;
/// Names of the files the user may have put in the folder are only looked at up to this number.
const MAX_ENTRIES_SCANNED: usize = 2000;
/// Remembers the newest report the user has seen (its file name).
const ACK_FILE: &str = "crash-acknowledged";
const PREFIX: &str = "crash-";
const SUFFIX: &str = ".txt";
const TRUNCATED: &str = "\n[report truncated]\n";

// ---------------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------------

/// What the panic hook learned about the panic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanicData {
    pub message: String,
    /// `file:line:column` in the source.
    pub location: Option<String>,
    pub thread: Option<String>,
}

/// What is known about the machine; everything in it comes from the build or the kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
    pub version: String,
    /// `debug` or `release`.
    pub build: &'static str,
    /// Architecture and OS the program was built for.
    pub target: String,
    /// Kernel and distribution name, if readable.
    pub system: String,
}

impl Platform {
    /// Version and build of this program, system from `/proc` and `/etc/os-release`.
    pub fn current() -> Self {
        Platform {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            build: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            target: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
            system: system_description(),
        }
    }
}

/// `Linux 6.8.0 (Ubuntu 24.04 LTS)` from the kernel files; empty parts are left out.
fn system_description() -> String {
    let read = |path: &str| {
        let text = fs::read_to_string(path).unwrap_or_default();
        text.lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(100)
            .collect::<String>()
    };
    let kernel = [
        read("/proc/sys/kernel/ostype"),
        read("/proc/sys/kernel/osrelease"),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let distribution = fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| pretty_name(&text));
    match (kernel.is_empty(), distribution) {
        (true, None) => "unknown".to_owned(),
        (true, Some(distribution)) => distribution,
        (false, None) => kernel,
        (false, Some(distribution)) => format!("{kernel} ({distribution})"),
    }
}

/// The `PRETTY_NAME` of an os-release file, without quotes and control characters.
pub fn pretty_name(os_release: &str) -> Option<String> {
    let line = os_release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    let name: String = line
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// The text of the panic payload. A `&'static str` is a message written in the program (`panic!("...")`)
/// and is kept. A `String` was formatted at run time (`unwrap` on an error, `expect`, an index out of
/// range, `panic!("{x}")`) and may hold data that came from outside, such as text from the terminal or a
/// file: it is left out, the location says where it happened. Anything else is named.
pub fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if payload.is::<String>() {
        "(formatted message omitted)".to_owned()
    } else {
        "(panic without a text message)".to_owned()
    }
}

/// Cuts `text` to at most `max` bytes at a character boundary.
fn cut(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// The text of a report. Pure: the caller supplies time, platform and backtrace.
/// Every path-like text loses the home directory (`~`); the result has at most
/// [`MAX_REPORT_BYTES`] bytes.
pub fn build_report(
    platform: &Platform,
    data: &PanicData,
    unix_secs: u64,
    backtrace: &str,
    home: Option<&str>,
) -> String {
    let clean = |text: &str| strip_home(text, home);
    let mut message: String = data.message.chars().take(MAX_MESSAGE_CHARS).collect();
    if data.message.chars().count() > MAX_MESSAGE_CHARS {
        message.push('…');
    }
    let mut out = String::new();
    out.push_str("Patina crash report\n===================\n\n");
    out.push_str(&format!(
        "Patina:   {} ({} build, {})\n",
        platform.version, platform.build, platform.target
    ));
    out.push_str(&format!("System:   {}\n", platform.system));
    out.push_str(&format!("Time:     {}\n", iso_time(unix_secs)));
    out.push_str(&format!(
        "Thread:   {}\n",
        clean(data.thread.as_deref().unwrap_or("<unnamed>"))
    ));
    out.push_str(&format!(
        "Location: {}\n",
        clean(data.location.as_deref().unwrap_or("<unknown>"))
    ));
    out.push_str("\nMessage:\n");
    out.push_str(&clean(&message));
    out.push_str("\n\nBacktrace:\n");
    out.push_str(&clean(backtrace));
    out.push_str(
        "\n\nThis file holds no screen contents, no environment variables, no host names and no\n\
         settings. It was not sent anywhere; it is only here if you want to attach it to a bug report.\n",
    );
    if out.len() > MAX_REPORT_BYTES {
        cut(&mut out, MAX_REPORT_BYTES - TRUNCATED.len());
        out.push_str(TRUNCATED);
    }
    out
}

/// Writes a report into `dir` as `crash-<time>.txt` (mode 600; the directory gets 700 if it
/// is new). Never replaces a file: a second report in the same second gets `-1`, `-2` …
pub fn write_report(dir: &Path, unix_secs: u64, content: &str) -> io::Result<PathBuf> {
    make_state_dir(dir)?;
    let stamp = file_stamp(unix_secs);
    for attempt in 0..10 {
        let name = if attempt == 0 {
            format!("{PREFIX}{stamp}{SUFFIX}")
        } else {
            format!("{PREFIX}{stamp}-{attempt}{SUFFIX}")
        };
        let path = dir.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(content.as_bytes())?;
                return Ok(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other("too many crash reports in one second"))
}

// ---------------------------------------------------------------------------
// The hook
// ---------------------------------------------------------------------------

/// Set while the hook works: a panic inside it (or in a second thread at the same time)
/// goes straight to the previous hook.
static IN_HOOK: AtomicBool = AtomicBool::new(false);

/// Installs the panic hook that writes reports into `dir` and then calls the hook that was
/// there before (so the message still reaches stderr). Only `main` calls this.
pub fn install(dir: Option<PathBuf>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = dir.as_deref() {
            if !IN_HOOK.swap(true, Ordering::SeqCst) {
                let data = PanicData {
                    message: payload_text(info.payload()),
                    location: info
                        .location()
                        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())),
                    thread: std::thread::current().name().map(str::to_owned),
                };
                report_panic(dir, &data);
                IN_HOOK.store(false, Ordering::SeqCst);
            }
        }
        previous(info);
    }));
}

/// Writes the report for a panic and notes it in the log (without the message).
fn report_panic(dir: &Path, data: &PanicData) {
    let now = now_secs();
    let home = std::env::var("HOME").ok();
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let content = build_report(&Platform::current(), data, now, &backtrace, home.as_deref());
    let note = match write_report(dir, now, &content) {
        Ok(path) => format!(
            "panic in thread '{}' at {}; crash report {}",
            data.thread.as_deref().unwrap_or("<unnamed>"),
            data.location.as_deref().unwrap_or("<unknown>"),
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        Err(err) => format!(
            "panic; the crash report could not be written ({})",
            err.kind()
        ),
    };
    crate::logging::error_no_wait("patina::crash", &note);
}

// ---------------------------------------------------------------------------
// Old reports and the hint at the next start
// ---------------------------------------------------------------------------

/// Whether `name` looks like a report file name we wrote.
pub fn is_report_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(PREFIX)
        && name.ends_with(SUFFIX)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
}

/// Sort key of a report name: the name without `.txt`, so that `crash-X` sorts before `crash-X-1`.
fn order_key(name: &str) -> &str {
    name.strip_suffix(SUFFIX).unwrap_or(name)
}

/// The report file names in `dir`, oldest first (regular files only).
pub fn list_reports(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .take(MAX_ENTRIES_SCANNED)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_report_name(name))
        .collect();
    names.sort_by(|a, b| order_key(a).cmp(order_key(b)));
    names
}

/// Deletes all but the newest `keep` reports; returns how many were removed.
pub fn prune(dir: &Path, keep: usize) -> usize {
    let names = list_reports(dir);
    let surplus = names.len().saturating_sub(keep);
    names
        .iter()
        .take(surplus)
        .filter(|name| fs::remove_file(dir.join(name)).is_ok())
        .count()
}

/// The name of the newest report the user has dismissed, if the marker is usable.
fn acknowledged(dir: &Path) -> Option<String> {
    // A report name is short; anything large or odd (a FIFO) is no marker.
    let text = crate::config::read_bounded(&dir.join(ACK_FILE), 1024).ok()??;
    let name = text.trim();
    is_report_name(name).then(|| name.to_owned())
}

/// The newest report that is newer than the last dismissed one (the one to point out).
pub fn pending(dir: &Path) -> Option<PathBuf> {
    let newest = list_reports(dir).pop()?;
    let seen = acknowledged(dir);
    let fresh = seen
        .as_deref()
        .is_none_or(|seen| order_key(&newest) > order_key(seen));
    fresh.then(|| dir.join(newest))
}

/// Remembers that the user has seen `report` (and everything older).
pub fn acknowledge(dir: &Path, report: &Path) -> io::Result<()> {
    let name = report
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| is_report_name(n))
        .ok_or_else(|| io::Error::other("not a report"))?;
    // Only ever move the marker forward.
    if acknowledged(dir).is_some_and(|seen| order_key(&seen) >= order_key(name)) {
        return Ok(());
    }
    make_state_dir(dir)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(no_follow())
        .open(dir.join(ACK_FILE))?;
    file.write_all(name.as_bytes())
}

/// The hint line at the next start: the text with the path (home shown as `~`).
pub fn hint_path(path: &Path, home: Option<&str>) -> String {
    strip_home(&path.to_string_lossy(), home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("patina-crash-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn platform() -> Platform {
        Platform {
            version: "9.8.7".to_owned(),
            build: "debug",
            target: "x86_64-linux".to_owned(),
            system: "Linux 6.1 (Test OS)".to_owned(),
        }
    }

    fn data() -> PanicData {
        PanicData {
            message: "index out of bounds: the len is 3 but the index is 7".to_owned(),
            location: Some("src/view.rs:42:9".to_owned()),
            thread: Some("pty-reader".to_owned()),
        }
    }

    #[test]
    fn report_has_the_facts_and_nothing_else() {
        let backtrace = "   0: patina::view::draw\n   1: std::rt::lang_start";
        let text = build_report(&platform(), &data(), 1_797_909_300, backtrace, None);
        for expected in [
            "Patina crash report",
            "9.8.7 (debug build, x86_64-linux)",
            "Linux 6.1 (Test OS)",
            "2026-12-22T03:15:00Z",
            "Thread:   pty-reader",
            "Location: src/view.rs:42:9",
            "index out of bounds: the len is 3 but the index is 7",
            "Backtrace:",
            "patina::view::draw",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in\n{text}");
        }
        assert!(text.contains("no environment variables"));
    }

    #[test]
    fn report_never_contains_the_environment() {
        // A unique value in the environment of the test process must not appear anywhere.
        let secret = format!("secret-{}-value", std::process::id());
        std::env::set_var("PATINA_TEST_CRASH_SECRET", &secret);
        let platform = Platform::current();
        let text = build_report(
            &platform,
            &data(),
            now_secs(),
            &std::backtrace::Backtrace::force_capture().to_string(),
            None,
        );
        std::env::remove_var("PATINA_TEST_CRASH_SECRET");
        assert!(!text.contains(&secret));
        assert!(!text.contains("PATINA_TEST_CRASH_SECRET"));
        // The current platform description is filled in.
        assert_eq!(platform.version, env!("CARGO_PKG_VERSION"));
        assert!(!platform.system.is_empty());
        assert!(platform.target.contains('-'));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn home_directory_is_stripped_everywhere() {
        let mut panic = data();
        panic.message = "could not read /home/ann/.config/patina/config.toml".to_owned();
        panic.location = Some("/home/ann/.cargo/registry/src/x/y.rs:1:2".to_owned());
        let text = build_report(
            &platform(),
            &panic,
            0,
            "  at /home/ann/projects/patina/src/main.rs:10",
            Some("/home/ann"),
        );
        assert!(!text.contains("/home/ann"), "{text}");
        assert!(text.contains("~/.config/patina/config.toml"));
        assert!(text.contains("~/.cargo/registry/src/x/y.rs:1:2"));
        assert!(text.contains("~/projects/patina/src/main.rs:10"));
    }

    #[test]
    fn long_messages_and_backtraces_are_cut() {
        let mut panic = data();
        panic.message = "m".repeat(100_000);
        let text = build_report(&platform(), &panic, 0, "", None);
        assert!(
            text.len() < 10_000,
            "the message is cut early: {}",
            text.len()
        );
        assert!(text.contains('…'));
        // A huge backtrace: the file as a whole stays within the limit, valid UTF-8 at the cut.
        let backtrace = "ä".repeat(100_000);
        let text = build_report(&platform(), &data(), 0, &backtrace, None);
        assert!(text.len() <= MAX_REPORT_BYTES, "{}", text.len());
        assert!(text.ends_with(TRUNCATED));
    }

    #[test]
    fn missing_thread_and_location_are_named() {
        let panic = PanicData {
            message: "boom".to_owned(),
            location: None,
            thread: None,
        };
        let text = build_report(&platform(), &panic, 0, "", None);
        assert!(text.contains("Thread:   <unnamed>") && text.contains("Location: <unknown>"));
    }

    #[test]
    fn payloads_of_all_kinds_have_a_text() {
        assert_eq!(payload_text(&"static text"), "static text");
        // A formatted message may hold data from outside: it is not written.
        assert_eq!(
            payload_text(&String::from("owned text with data")),
            "(formatted message omitted)"
        );
        assert!(payload_text(&42_u32).contains("without a text"));
        // A real panic payload, caught here without involving the global hook.
        let caught = std::panic::catch_unwind(|| {
            let numbers = [1, 2, 3];
            let index = std::hint::black_box(7);
            numbers[index]
        });
        let payload = caught.unwrap_err();
        assert_eq!(
            payload_text(payload.as_ref()),
            "(formatted message omitted)"
        );
        // A literal message stays.
        let caught = std::panic::catch_unwind(|| {
            if std::hint::black_box(true) {
                panic!("a literal message");
            }
        });
        assert_eq!(
            payload_text(caught.unwrap_err().as_ref()),
            "a literal message"
        );
        // The unwrap of an error shows its data in the panic message; the report has none of it.
        let caught =
            std::panic::catch_unwind(|| String::from_utf8(vec![0xff, b'p', b'w']).unwrap());
        let text = payload_text(caught.unwrap_err().as_ref());
        assert!(!text.contains("255") && !text.contains("pw"), "{text}");
    }

    #[test]
    fn the_marker_and_the_reports_are_not_written_through_links_and_the_folder_gets_tightened() {
        let dir = temp("links");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let victim = dir.join("victim.txt");
        fs::write(&victim, "keep").unwrap();
        // A link in the place of the marker: acknowledging fails and the target is untouched.
        std::os::unix::fs::symlink(&victim, dir.join(ACK_FILE)).unwrap();
        let report = write_report(&dir, 1_700_000_000, "x").unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700,
            "an open folder is made private"
        );
        assert!(acknowledge(&dir, &report).is_err());
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
        fs::remove_file(dir.join(ACK_FILE)).unwrap();
        acknowledge(&dir, &report).unwrap();
        assert_eq!(
            fs::metadata(dir.join(ACK_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        // A link in the place of the folder: nothing is written.
        let linked =
            std::env::temp_dir().join(format!("patina-crash-linked-{}", std::process::id()));
        let _ = fs::remove_file(&linked);
        std::os::unix::fs::symlink(&dir, &linked).unwrap();
        assert!(write_report(&linked, 1_700_000_001, "y").is_err());
        let _ = fs::remove_file(&linked);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn os_release_name_is_read() {
        assert_eq!(
            pretty_name("NAME=\"X\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nID=ubuntu\n").as_deref(),
            Some("Ubuntu 24.04.1 LTS")
        );
        assert_eq!(
            pretty_name("PRETTY_NAME=Arch Linux\n").as_deref(),
            Some("Arch Linux")
        );
        assert_eq!(pretty_name("NAME=x\n"), None);
        assert_eq!(pretty_name("PRETTY_NAME=\"\"\n"), None);
        assert_eq!(
            pretty_name("PRETTY_NAME=\"a\x1bb\"\n").as_deref(),
            Some("ab")
        );
    }

    #[test]
    fn files_and_directory_get_private_modes_and_unique_names() {
        let dir = temp("write").join("state").join("patina");
        let first = write_report(&dir, 1_797_909_300, "one").unwrap();
        assert_eq!(first.file_name().unwrap(), "crash-20261222-031500.txt");
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&first), 0o600);
        assert_eq!(fs::read_to_string(&first).unwrap(), "one");
        // Same second: nothing is overwritten.
        let second = write_report(&dir, 1_797_909_300, "two").unwrap();
        assert_eq!(second.file_name().unwrap(), "crash-20261222-031500-1.txt");
        assert_eq!(fs::read_to_string(&first).unwrap(), "one");
        assert_eq!(mode(&second), 0o600);
        assert_eq!(
            list_reports(&dir),
            ["crash-20261222-031500.txt", "crash-20261222-031500-1.txt"]
        );
        let _ = fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_existing_directory_keeps_its_mode_and_a_symlink_is_not_followed() {
        let base = temp("existing");
        fs::create_dir_all(&base).unwrap();
        let target = base.join("elsewhere.txt");
        fs::write(&target, "keep").unwrap();
        // A planted link with the name of the next report: creating the file must not write through it.
        std::os::unix::fs::symlink(&target, base.join("crash-20261222-031500.txt")).unwrap();
        let path = write_report(&base, 1_797_909_300, "new").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(path.file_name().unwrap(), "crash-20261222-031500-1.txt");
        // The link is no regular file and so not a report.
        assert_eq!(list_reports(&base), ["crash-20261222-031500-1.txt"]);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn only_the_newest_reports_are_kept() {
        let dir = temp("prune");
        for n in 0..14_u64 {
            write_report(&dir, 1_797_909_300 + n * 60, "x").unwrap();
        }
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        fs::write(dir.join("crash-other.log"), "mine").unwrap();
        assert_eq!(prune(&dir, KEEP_FILES), 4);
        let names = list_reports(&dir);
        assert_eq!(names.len(), KEEP_FILES);
        assert_eq!(
            names[0], "crash-20261222-031900.txt",
            "the four oldest are gone"
        );
        // Other files are never touched.
        assert!(dir.join("notes.txt").exists() && dir.join("crash-other.log").exists());
        assert_eq!(prune(&dir, KEEP_FILES), 0);
        assert_eq!(prune(&dir, 0), KEEP_FILES);
        assert_eq!(prune(&dir.join("missing"), KEEP_FILES), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn suffixed_reports_sort_after_the_plain_one_of_the_same_second() {
        let dir = temp("order");
        for name in [
            "crash-20261222-031500-1.txt",
            "crash-20261222-031500.txt",
            "crash-20261222-031459-3.txt",
        ] {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(name), "x").unwrap();
        }
        assert_eq!(
            list_reports(&dir),
            [
                "crash-20261222-031459-3.txt",
                "crash-20261222-031500.txt",
                "crash-20261222-031500-1.txt"
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_hint_shows_until_the_newest_report_is_dismissed() {
        let dir = temp("hint");
        assert_eq!(pending(&dir), None, "no folder, no reports");
        let first = write_report(&dir, 1_797_909_300, "a").unwrap();
        assert_eq!(pending(&dir), Some(first.clone()));
        // Not dismissed: it comes back at every start.
        assert_eq!(pending(&dir), Some(first.clone()));
        acknowledge(&dir, &first).unwrap();
        assert_eq!(pending(&dir), None);
        assert_eq!(mode(&dir.join(ACK_FILE)), 0o600);
        // A newer crash shows again, and dismissing it hides it.
        let second = write_report(&dir, 1_797_909_400, "b").unwrap();
        assert_eq!(pending(&dir), Some(second.clone()));
        acknowledge(&dir, &second).unwrap();
        assert_eq!(pending(&dir), None);
        // The marker never moves back.
        acknowledge(&dir, &first).unwrap();
        assert_eq!(pending(&dir), None);
        assert_eq!(
            fs::read_to_string(dir.join(ACK_FILE)).unwrap(),
            "crash-20261222-031640.txt"
        );
        // Same-second reports are told apart.
        let third = write_report(&dir, 1_797_909_400, "c").unwrap();
        assert_eq!(pending(&dir), Some(third));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_marker_means_nothing_was_dismissed() {
        let dir = temp("marker");
        let report = write_report(&dir, 1_797_909_300, "a").unwrap();
        for junk in [
            "",
            "../../etc/passwd",
            "zzz",
            "crash-99999999-999999.txt\nmore",
            "\u{0}",
        ] {
            fs::write(dir.join(ACK_FILE), junk).unwrap();
            let shown = pending(&dir);
            // Only a well-formed name can hide anything, and a newer-looking name hides the report.
            if is_report_name(junk.trim()) {
                assert_eq!(shown, None, "{junk:?}");
            } else {
                assert_eq!(shown, Some(report.clone()), "{junk:?}");
            }
        }
        // Not a report: refused.
        assert!(acknowledge(&dir, &dir.join("notes.txt")).is_err());
        assert!(acknowledge(&dir, Path::new("/")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_names_are_checked_strictly() {
        assert!(is_report_name("crash-20261222-031500.txt"));
        assert!(is_report_name("crash-20261222-031500-3.txt"));
        for bad in [
            "crash-.log",
            "crash.txt",
            "Crash-1.txt",
            "crash-1/2.txt",
            "crash-1 .txt",
            "../crash-1.txt",
            &format!("crash-{}.txt", "1".repeat(80)),
        ] {
            assert!(!is_report_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_hint_path_shows_the_home_directory_as_tilde() {
        let path = Path::new("/home/ann/.local/state/patina/crash-20261222-031500.txt");
        assert_eq!(
            hint_path(path, Some("/home/ann")),
            "~/.local/state/patina/crash-20261222-031500.txt"
        );
        assert_eq!(
            hint_path(path, None),
            "/home/ann/.local/state/patina/crash-20261222-031500.txt"
        );
    }

    #[test]
    fn the_hook_is_not_installed_by_the_tests() {
        // `install` is only called from `main`; the panic hook of the test process is the
        // default one, so a failing test still prints its message.
        assert!(!IN_HOOK.load(Ordering::SeqCst));
        assert_eq!(crate::logging::state_dir(), None);
    }
}
