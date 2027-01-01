// SPDX-License-Identifier: GPL-3.0-or-later
//! The log file: `patina.log` in the state directory, rotated by size (at most
//! [`MAX_FILES`] files of [`MAX_FILE_BYTES`] each), mode 600.
//!
//! Records come through the `log` crate, so our own code (`log::info!` etc.) and the
//! libraries we use end up in the same place. The level is chosen by the setting
//! `[general] log_level` and overridden by the environment variable `PATINA_LOG`
//! (`error`, `warn`, `info`, `debug`, `trace`). Our own records (target `patina…`) use
//! that level; other crates only report errors (warnings too at `debug` and `trace`),
//! otherwise wgpu or iced would flood the file. The few lines of the update log
//! (`update_log.rs`) are written at any level ([`record`]).
//!
//! Privacy: the log never gets terminal output, typed input, commands, clipboard
//! contents, environment variables or the host names of connections. Call sites keep to
//! that; on top of it every line loses control characters, is cut short and shows the
//! home directory as `~`. Nothing is logged per frame or per key.
//!
//! Nothing is installed while the tests run (`init` is only called from `main`).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::config::LogLevelSetting;

/// The current log file; the older ones are `patina.log.1` (newest) to `patina.log.4`.
pub const FILE_NAME: &str = "patina.log";
/// The current file and the rotated ones together.
pub const MAX_FILES: usize = 5;
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// Longest message kept (characters); longer ones end in `…`.
const MAX_MESSAGE_CHARS: usize = 1000;
/// More lines than this within one second are dropped (a loop must not eat the history).
const MAX_LINES_PER_SECOND: u32 = 200;
/// The environment variable that overrides the setting.
pub const ENV_VAR: &str = "PATINA_LOG";

// ---------------------------------------------------------------------------
// Levels
// ---------------------------------------------------------------------------

/// The level from a setting or the environment.
pub fn filter_of(level: LogLevelSetting) -> LevelFilter {
    match level {
        LogLevelSetting::Error => LevelFilter::Error,
        LogLevelSetting::Warn => LevelFilter::Warn,
        LogLevelSetting::Info => LevelFilter::Info,
        LogLevelSetting::Debug => LevelFilter::Debug,
        LogLevelSetting::Trace => LevelFilter::Trace,
    }
}

/// The level `PATINA_LOG` asks for; `None` if it is unset, empty or not a level name.
pub fn parse_env(value: Option<&str>) -> Option<LogLevelSetting> {
    LogLevelSetting::from_id(value?.trim())
}

/// The level that counts: the environment wins over the setting; an unusable
/// environment value is ignored.
pub fn effective(env: Option<&str>, setting: LogLevelSetting) -> LogLevelSetting {
    parse_env(env).unwrap_or(setting)
}

/// Whether `PATINA_LOG` is set to a usable level (the settings page says so).
pub fn env_overrides() -> Option<LogLevelSetting> {
    parse_env(std::env::var(ENV_VAR).ok().as_deref())
}

/// Whether a record is written: our own code at the chosen level, other crates only
/// errors (and warnings when debugging).
pub fn allowed(target: &str, level: Level, chosen: LevelFilter) -> bool {
    let own = target == "patina" || target.starts_with("patina::");
    let limit = if own {
        chosen
    } else if chosen >= LevelFilter::Debug {
        LevelFilter::Warn.min(chosen)
    } else {
        LevelFilter::Error.min(chosen)
    };
    level <= limit
}

// ---------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------

/// Replaces the home directory by `~` where a path starts (not in the middle of a longer
/// path). Nothing happens for an unusable home (empty, relative, or just `/`).
pub fn strip_home(text: &str, home: Option<&str>) -> String {
    let Some(home) = home
        .map(|h| h.trim_end_matches('/'))
        .filter(|h| h.starts_with('/') && h.len() > 1)
    else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        // Only the whole directory name: `/home/ann` must not eat `/home/anna`.
        let whole = after.is_empty()
            || !after.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
        let before = rest[..at].chars().last().or_else(|| out.chars().last());
        let starts_path = before
            .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | '~')));
        out.push_str(&rest[..at]);
        out.push_str(if whole && starts_path { "~" } else { home });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// One line of text: control characters (also line breaks) become spaces, the home
/// directory becomes `~`, and the result has at most `MAX_MESSAGE_CHARS` characters.
pub fn clean_message(message: &str, home: Option<&str>) -> String {
    let stripped = strip_home(message, home);
    let mapped: String = stripped
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_MESSAGE_CHARS + 1)
        .collect();
    crate::cleantext::ellipsize_after(&mapped, MAX_MESSAGE_CHARS)
}

/// `2026-12-22T03:15:00Z WARN  config: message` (UTC; our own modules by their short name).
pub fn format_line(unix_secs: u64, level: Level, target: &str, message: &str) -> String {
    let target = target.strip_prefix("patina::").unwrap_or(target);
    let target = if target == "patina" { "app" } else { target };
    format!(
        "{} {:<5} {}: {}\n",
        iso_time(unix_secs),
        level,
        target,
        message
    )
}

/// `2026-12-22T03:15:00Z` for seconds since the Unix epoch.
pub fn iso_time(unix_secs: u64) -> String {
    let (y, mo, d, h, mi, s) = crate::clock::civil(unix_secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `2026-12-22T04:15:00+01:00` for seconds since the Unix epoch, as local time `offset` seconds
/// east of UTC (RFC 3339; the offset always written, `+00:00` for UTC). The output logs of
/// Patina 0.12 and older had such times (tests write them).
#[cfg(test)]
pub fn iso_time_with_offset(unix_secs: u64, offset: i32) -> String {
    let (y, mo, d, h, mi, s) = crate::clock::civil_at(unix_secs, offset);
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / 60;
    format!(
        "{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}{sign}{:02}:{:02}",
        minutes / 60,
        minutes % 60
    )
}

/// `20261222-031500` for seconds since the Unix epoch (UTC), for file names.
pub fn file_stamp(unix_secs: u64) -> String {
    let (y, mo, d, h, mi, s) = crate::clock::civil(unix_secs);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// The log file and its rotation. The file stays open; the size is tracked, so a write
/// costs one `write` call and, once per megabyte, the rotation.
pub struct Rotator {
    dir: PathBuf,
    name: String,
    max_files: usize,
    max_bytes: u64,
    file: Option<File>,
    size: u64,
}

impl Rotator {
    /// Opens (creates) `patina.log` in `dir`; the directory gets mode 700 if it is new (or too open).
    pub fn open(dir: &Path, max_files: usize, max_bytes: u64) -> io::Result<Self> {
        Self::open_named(dir, FILE_NAME, max_files, max_bytes)
    }

    /// [`Rotator::open`] for another log file `name` in `dir` (the plugin action log).
    pub fn open_named(
        dir: &Path,
        name: &str,
        max_files: usize,
        max_bytes: u64,
    ) -> io::Result<Self> {
        make_state_dir(dir)?;
        let mut rotator = Rotator {
            dir: dir.to_owned(),
            name: name.to_owned(),
            max_files: max_files.max(1),
            max_bytes: max_bytes.max(1),
            file: None,
            size: 0,
        };
        rotator.reopen()?;
        Ok(rotator)
    }

    fn path(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.dir.join(&self.name)
        } else {
            self.dir.join(format!("{}.{index}", self.name))
        }
    }

    fn reopen(&mut self) -> io::Result<()> {
        // Never through a symbolic link: the log (or a link someone left in its place) is not followed.
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(NO_FOLLOW)
            .open(self.path(0))?;
        let meta = file.metadata()?;
        // A file somebody made with other rights is fixed once.
        if meta.permissions().mode() & 0o777 != 0o600 {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        self.size = meta.len();
        self.file = Some(file);
        Ok(())
    }

    /// Appends one line (it ends with a line break); rotates first if it would not fit.
    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        let len = line.len() as u64;
        if self.size > 0 && self.size + len > self.max_bytes {
            self.rotate()?;
        }
        if self.file.is_none() {
            self.reopen()?;
        }
        let Some(file) = self.file.as_mut() else {
            return Err(io::Error::other("log file is not open"));
        };
        file.write_all(line.as_bytes())?;
        self.size += len;
        Ok(())
    }

    /// Removes every file of this log and starts an empty one.
    pub fn clear(&mut self) -> io::Result<()> {
        self.file = None;
        for index in 0..self.max_files {
            match fs::remove_file(self.path(index)) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        self.reopen()
    }

    /// The lines of the current file and the newest rotated one (oldest first), at most
    /// `max_bytes` of each, for showing a log again after a start.
    pub fn read_recent(&self, max_bytes: u64) -> Vec<String> {
        let mut lines = Vec::new();
        for index in [1, 0] {
            if index >= self.max_files {
                continue;
            }
            let Ok(bytes) = crate::config::read_capped_to(&self.path(index), max_bytes) else {
                continue;
            };
            lines.extend(String::from_utf8_lossy(&bytes).lines().map(str::to_owned));
        }
        lines
    }

    /// `patina.log` becomes `.1`, `.1` becomes `.2` and so on; the oldest one goes.
    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        // `max_files` files in total: the current one and `max_files - 1` rotated ones.
        let oldest = self.max_files - 1;
        if oldest == 0 {
            fs::remove_file(self.path(0))?;
        } else {
            let _ = fs::remove_file(self.path(oldest));
            for index in (0..oldest).rev() {
                match fs::rename(self.path(index), self.path(index + 1)) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
            }
        }
        self.reopen()
    }
}

/// Creates `dir` (and parents) with mode 700 where it is missing. An existing folder is left as it is
/// (for a folder the user chose, such as the one for recordings).
pub fn make_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Creates the state folder `dir` with mode 700, or makes sure it is private: an existing folder with wider
/// rights gets mode 700 again (if it is ours; a failure to change it is not an error). A symbolic link in
/// its place is refused: the files in it hold logs and crash reports that must not be written elsewhere.
pub fn make_state_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(io::Error::other("the state folder is a symbolic link"))
        }
        Ok(meta) if meta.is_dir() => {
            if meta.permissions().mode() & 0o077 != 0 {
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            }
            Ok(())
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "the state folder is not a folder",
        )),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            // A parent that was created on the way is not ours to change; the folder itself is.
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        }
        Err(err) => Err(err),
    }
}

/// Writes a file in the state folder atomically and privately (`config::write_atomic_as`, with
/// or without `fsync`). The folder is made sure of first, as for the logs (`make_state_dir`): a
/// symbolic link in its place is refused, whichever file is written.
pub fn write_state_file(
    path: &Path,
    fsync: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| io::Error::other("the file has no folder"))?;
    make_state_dir(dir)?;
    crate::config::write_atomic_as(path, fsync, write)
}

/// `O_NOFOLLOW`: opening a symbolic link fails instead of writing to its target.
pub const NO_FOLLOW: i32 = libc::O_NOFOLLOW;

// ---------------------------------------------------------------------------
// Flood guard
// ---------------------------------------------------------------------------

/// Counts the lines of the current second; says when the limit is reached.
#[derive(Default)]
struct FloodGuard {
    second: u64,
    count: u32,
    dropped: u32,
}

/// What to do with a line.
#[derive(Debug, PartialEq, Eq)]
enum Flood {
    Write,
    /// Not written. The first dropped line of a burst is announced by a note.
    Drop {
        first: bool,
    },
}

impl FloodGuard {
    fn check(&mut self, second: u64, limit: u32) -> Flood {
        if second != self.second {
            self.second = second;
            self.count = 0;
            self.dropped = 0;
        }
        if self.count < limit {
            self.count += 1;
            return Flood::Write;
        }
        self.dropped += 1;
        Flood::Drop {
            first: self.dropped == 1,
        }
    }
}

// ---------------------------------------------------------------------------
// The logger
// ---------------------------------------------------------------------------

struct Sink {
    rotator: Rotator,
    flood: FloodGuard,
}

/// Writes records into the rotating file. Without a state directory nothing is written.
pub struct Logger {
    sink: Mutex<Option<Sink>>,
    /// The level in force (a `LogLevelSetting` as `u8`).
    level: AtomicU8,
    home: Option<String>,
}

fn level_to_u8(level: LogLevelSetting) -> u8 {
    level as u8
}

fn level_from_u8(value: u8) -> LogLevelSetting {
    match value {
        0 => LogLevelSetting::Error,
        1 => LogLevelSetting::Warn,
        3 => LogLevelSetting::Debug,
        4 => LogLevelSetting::Trace,
        _ => LogLevelSetting::Info,
    }
}

impl Logger {
    pub fn new(rotator: Option<Rotator>, level: LogLevelSetting, home: Option<String>) -> Self {
        Logger {
            sink: Mutex::new(rotator.map(|rotator| Sink {
                rotator,
                flood: FloodGuard::default(),
            })),
            level: AtomicU8::new(level_to_u8(level)),
            home,
        }
    }

    pub fn level(&self) -> LogLevelSetting {
        level_from_u8(self.level.load(Ordering::Relaxed))
    }

    pub fn set_level(&self, level: LogLevelSetting) {
        self.level.store(level_to_u8(level), Ordering::Relaxed);
    }

    /// Writes a line; `wait` false gives up instead of waiting for the file (the panic hook).
    fn write(&self, level: Level, target: &str, message: &str, wait: bool) {
        let mut guard = if wait {
            self.sink
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        } else {
            match self.sink.try_lock() {
                Ok(guard) => guard,
                Err(_) => return,
            }
        };
        let Some(sink) = guard.as_mut() else {
            return;
        };
        let now = crate::clock::now_secs();
        let message = clean_message(message, self.home.as_deref());
        let line = match sink.flood.check(now, MAX_LINES_PER_SECOND) {
            Flood::Write => format_line(now, level, target, &message),
            Flood::Drop { first: true } => format_line(
                now,
                Level::Warn,
                "log",
                "too many messages; some are dropped",
            ),
            Flood::Drop { first: false } => return,
        };
        // A full disk or a vanished directory must not disturb the program.
        let _ = sink.rotator.write_line(&line);
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        allowed(metadata.target(), metadata.level(), filter_of(self.level()))
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            self.write(
                record.level(),
                record.target(),
                &record.args().to_string(),
                true,
            );
        }
    }

    fn flush(&self) {}
}

// ---------------------------------------------------------------------------
// The global logger
// ---------------------------------------------------------------------------

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// The directory of the log file and the crash reports (see `session_state::state_dir_from`).
pub fn state_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::session_state::state_dir_from(
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Installs the logger. Called once from `main`; later calls do nothing. Problems with
/// the file (no directory, no rights) mean no log, not an error.
pub fn init(dir: Option<&Path>) {
    let rotator = dir.and_then(|dir| Rotator::open(dir, MAX_FILES, MAX_FILE_BYTES).ok());
    let level = effective(
        std::env::var(ENV_VAR).ok().as_deref(),
        LogLevelSetting::Info,
    );
    let home = std::env::var("HOME").ok();
    let logger = LOGGER.get_or_init(|| Logger::new(rotator, level, home));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(filter_of(logger.level()));
    }
}

/// The setting from the config file changed (or was read): applies it unless the
/// environment variable decides.
pub fn set_setting(setting: LogLevelSetting) {
    let level = effective(std::env::var(ENV_VAR).ok().as_deref(), setting);
    if let Some(logger) = LOGGER.get() {
        logger.set_level(level);
        log::set_max_level(filter_of(level));
    }
}

/// Writes a line whatever the level in force (the update log, `update_log.rs`: a few lines a
/// day that the settings show). Cleaned and flood-limited like every other line.
pub fn record(level: Level, target: &str, message: &str) {
    if let Some(logger) = LOGGER.get() {
        logger.write(level, target, message, true);
    }
}

/// Logs from the panic hook: never waits for the file, because the panicking thread
/// might be the one that holds it.
pub fn error_no_wait(target: &str, message: &str) {
    if let Some(logger) = LOGGER.get() {
        logger.write(Level::Error, target, message, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::missing(tag)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn level_names_are_parsed_and_the_environment_wins() {
        assert_eq!(parse_env(Some("debug")), Some(LogLevelSetting::Debug));
        assert_eq!(parse_env(Some(" TRACE ")), Some(LogLevelSetting::Trace));
        assert_eq!(parse_env(Some("")), None);
        assert_eq!(parse_env(Some("verbose")), None);
        assert_eq!(parse_env(None), None);
        assert_eq!(
            effective(Some("error"), LogLevelSetting::Debug),
            LogLevelSetting::Error
        );
        assert_eq!(
            effective(None, LogLevelSetting::Debug),
            LogLevelSetting::Debug
        );
        // An unusable value does not switch anything off or on.
        assert_eq!(
            effective(Some("loud"), LogLevelSetting::Warn),
            LogLevelSetting::Warn
        );
        assert_eq!(
            effective(Some(""), LogLevelSetting::Info),
            LogLevelSetting::Info
        );
    }

    #[test]
    fn level_setting_round_trips_through_the_atomic() {
        for level in LogLevelSetting::ALL {
            assert_eq!(level_from_u8(level_to_u8(*level)), *level);
        }
        assert_eq!(level_from_u8(200), LogLevelSetting::Info);
        assert_eq!(filter_of(LogLevelSetting::Error), LevelFilter::Error);
        assert_eq!(filter_of(LogLevelSetting::Trace), LevelFilter::Trace);
    }

    #[test]
    fn other_crates_only_get_errors_and_warnings_when_debugging() {
        use LevelFilter as F;
        // Our own code: the chosen level.
        assert!(allowed("patina::config", Level::Info, F::Info));
        assert!(!allowed("patina::config", Level::Debug, F::Info));
        assert!(allowed("patina", Level::Warn, F::Warn));
        assert!(allowed("patina::notify", Level::Trace, F::Trace));
        // Libraries: errors; warnings with debug and trace.
        assert!(allowed("wgpu_core::device", Level::Error, F::Info));
        assert!(!allowed("wgpu_core::device", Level::Warn, F::Info));
        assert!(!allowed("naga::front", Level::Info, F::Trace));
        assert!(allowed("iced_winit", Level::Warn, F::Debug));
        assert!(!allowed("iced_winit", Level::Info, F::Debug));
        // Never above what was chosen.
        assert!(!allowed("wgpu_hal", Level::Error, F::Off));
        // A crate that merely starts with the name is not ours.
        assert!(!allowed("patinax::thing", Level::Info, F::Info));
        assert!(!allowed("patina_other", Level::Info, F::Info));
    }

    #[test]
    fn dates_are_formatted_in_utc() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(file_stamp(0), "19700101-000000");
        // 2026-12-22 03:15:00 UTC
        assert_eq!(iso_time(1_797_909_300), "2026-12-22T03:15:00Z");
        assert_eq!(file_stamp(1_797_909_300), "20261222-031500");
        // Leap day and the end of a year.
        assert_eq!(iso_time(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(iso_time(951_782_399), "2000-02-28T23:59:59Z");
        assert_eq!(iso_time(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_time(951_868_800), "2000-03-01T00:00:00Z");
        assert_eq!(iso_time(4_102_444_799), "2099-12-31T23:59:59Z");
        // With the local offset: east, west, half hours, across midnight and the year.
        assert_eq!(
            iso_time_with_offset(1_797_909_300, 3600),
            "2026-12-22T04:15:00+01:00"
        );
        assert_eq!(
            iso_time_with_offset(1_797_909_300, 0),
            "2026-12-22T03:15:00+00:00"
        );
        assert_eq!(
            iso_time_with_offset(1_797_909_300, -(3 * 3600 + 1800)),
            "2026-12-21T23:45:00-03:30"
        );
        assert_eq!(
            iso_time_with_offset(4_102_444_799, 5 * 3600 + 2700),
            "2100-01-01T05:44:59+05:45"
        );
        assert_eq!(iso_time_with_offset(0, -3600), "1970-01-01T00:00:00-01:00");
    }

    #[test]
    fn lines_have_time_level_and_short_target() {
        assert_eq!(
            format_line(1_797_909_300, Level::Warn, "patina::config", "bad value"),
            "2026-12-22T03:15:00Z WARN  config: bad value\n"
        );
        assert_eq!(
            format_line(0, Level::Error, "wgpu_core", "x"),
            "1970-01-01T00:00:00Z ERROR wgpu_core: x\n"
        );
        assert!(format_line(0, Level::Info, "patina", "x").contains(" app: x"));
    }

    #[test]
    fn home_directory_becomes_a_tilde() {
        let home = Some("/home/ann");
        assert_eq!(
            strip_home("open /home/ann/.config/patina/config.toml", home),
            "open ~/.config/patina/config.toml"
        );
        assert_eq!(strip_home("/home/ann and /home/ann/x", home), "~ and ~/x");
        // Another user with the same beginning is not touched.
        assert_eq!(strip_home("/home/anna/x", home), "/home/anna/x");
        assert_eq!(strip_home("/home/ann/x", Some("/home/ann/")), "~/x");
        // Only where a path starts.
        assert_eq!(strip_home("/mnt/home/ann/x", home), "/mnt/home/ann/x");
        assert_eq!(
            strip_home("in '/home/ann/x', (/home/ann)", home),
            "in '~/x', (~)"
        );
        assert_eq!(strip_home("HOME=/home/ann", home), "HOME=~");
        // Unusable home directories change nothing.
        assert_eq!(strip_home("/x", Some("/")), "/x");
        assert_eq!(strip_home("/x", Some("")), "/x");
        assert_eq!(strip_home("/x", Some("home")), "/x");
        assert_eq!(strip_home("/x", None), "/x");
    }

    #[test]
    fn messages_are_one_clean_line_of_limited_length() {
        assert_eq!(clean_message("a\nb\r\x1b[31mc\t", None), "a b  [31mc ");
        let long = "x".repeat(5000);
        let cleaned = clean_message(&long, None);
        assert_eq!(cleaned.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(cleaned.ends_with('…'));
        assert_eq!(
            clean_message(&"y".repeat(MAX_MESSAGE_CHARS), None)
                .chars()
                .count(),
            MAX_MESSAGE_CHARS
        );
        assert_eq!(
            clean_message("read /home/ann/f", Some("/home/ann")),
            "read ~/f"
        );
    }

    #[test]
    fn rotation_keeps_the_newest_files_and_the_right_names() {
        let dir = temp("rotate");
        let mut rotator = Rotator::open(&dir, 3, 40).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        for n in 0..10 {
            rotator
                .write_line(&format!("line {n:02} ........................\n"))
                .unwrap();
        }
        let names: Vec<String> = {
            let mut names: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        // Three files in total, however much was written.
        assert_eq!(names, ["patina.log", "patina.log.1", "patina.log.2"]);
        // One line per file (each is longer than half the limit): the newest is in the current file.
        assert!(fs::read_to_string(dir.join("patina.log"))
            .unwrap()
            .contains("line 09"));
        assert!(fs::read_to_string(dir.join("patina.log.1"))
            .unwrap()
            .contains("line 08"));
        assert!(fs::read_to_string(dir.join("patina.log.2"))
            .unwrap()
            .contains("line 07"));
        for name in &names {
            assert_eq!(mode(&dir.join(name)), 0o600, "{name}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_happens_at_the_size_limit_and_files_stay_below_it() {
        let dir = temp("size");
        let mut rotator = Rotator::open(&dir, MAX_FILES, 100).unwrap();
        for _ in 0..9 {
            rotator.write_line("0123456789\n").unwrap(); // 11 bytes: nine fit into 100
        }
        assert!(!dir.join("patina.log.1").exists());
        assert_eq!(fs::metadata(dir.join(FILE_NAME)).unwrap().len(), 99);
        rotator.write_line("0123456789\n").unwrap(); // 110 > 100
        assert_eq!(fs::metadata(dir.join("patina.log.1")).unwrap().len(), 99);
        assert_eq!(fs::metadata(dir.join(FILE_NAME)).unwrap().len(), 11);
        // A long run: at most MAX_FILES files, none above the limit.
        for _ in 0..500 {
            rotator.write_line("0123456789\n").unwrap();
        }
        let files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), MAX_FILES);
        assert!(files.iter().all(|f| fs::metadata(f).unwrap().len() <= 100));
        assert!(files.iter().all(|f| mode(f) == 0o600));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_file_is_continued_and_gets_the_right_mode() {
        let dir = temp("continue");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE_NAME);
        fs::write(&file, "old\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let mut rotator = Rotator::open(&dir, MAX_FILES, MAX_FILE_BYTES).unwrap();
        rotator.write_line("new\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "old\nnew\n");
        assert_eq!(mode(&file), 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_log_never_follows_a_symbolic_link() {
        let dir = temp("link");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("elsewhere.txt");
        fs::write(&target, "keep\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&target, dir.join(FILE_NAME)).unwrap();
        assert!(
            Rotator::open(&dir, MAX_FILES, MAX_FILE_BYTES).is_err(),
            "the link is refused"
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep\n");
        assert_eq!(mode(&target), 0o644, "the target keeps its rights");
        // A link to a file that is not there is not created through either.
        fs::remove_file(dir.join(FILE_NAME)).unwrap();
        let missing = dir.join("not-there.txt");
        std::os::unix::fs::symlink(&missing, dir.join(FILE_NAME)).unwrap();
        assert!(Rotator::open(&dir, MAX_FILES, MAX_FILE_BYTES).is_err());
        assert!(!missing.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_state_folder_is_made_private_and_a_link_is_refused() {
        let base = temp("statedir");
        fs::create_dir_all(&base).unwrap();
        // New: mode 700.
        let new = base.join("a").join("patina");
        make_state_dir(&new).unwrap();
        assert_eq!(mode(&new), 0o700);
        // Existing with wider rights: tightened.
        fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).unwrap();
        make_state_dir(&new).unwrap();
        assert_eq!(mode(&new), 0o700);
        // Already private: left alone.
        make_state_dir(&new).unwrap();
        // A link (even to a good folder) and a file are refused.
        let real = base.join("real");
        fs::create_dir(&real).unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(make_state_dir(&link).is_err());
        let file = base.join("file");
        fs::write(&file, "x").unwrap();
        assert!(make_state_dir(&file).is_err());
        // Opening the log goes through it too.
        fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).unwrap();
        let _rotator = Rotator::open(&new, MAX_FILES, MAX_FILE_BYTES).unwrap();
        assert_eq!(mode(&new), 0o700);
        assert!(Rotator::open(&link, MAX_FILES, MAX_FILE_BYTES).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_single_file_setup_replaces_the_file() {
        let dir = temp("single");
        let mut rotator = Rotator::open(&dir, 1, 20).unwrap();
        rotator.write_line("first line....\n").unwrap();
        rotator.write_line("second line...\n").unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(FILE_NAME)).unwrap(),
            "second line...\n"
        );
        assert!(!dir.join("patina.log.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn flood_guard_allows_a_burst_and_resets_each_second() {
        let mut guard = FloodGuard::default();
        for _ in 0..3 {
            assert_eq!(guard.check(10, 3), Flood::Write);
        }
        assert_eq!(guard.check(10, 3), Flood::Drop { first: true });
        assert_eq!(guard.check(10, 3), Flood::Drop { first: false });
        assert_eq!(guard.check(11, 3), Flood::Write);
    }

    #[test]
    fn logger_filters_by_level_and_target_and_writes_clean_lines() {
        let dir = temp("logger");
        let rotator = Rotator::open(&dir, MAX_FILES, MAX_FILE_BYTES).unwrap();
        let logger = Logger::new(
            Some(rotator),
            LogLevelSetting::Info,
            Some("/home/ann".to_owned()),
        );
        let record = |level, target: &str, message: &str| {
            logger.log(
                &Record::builder()
                    .level(level)
                    .target(target)
                    .args(format_args!("{message}"))
                    .build(),
            );
        };
        record(
            Level::Info,
            "patina::session",
            "restored 2 tabs from /home/ann/x\nsecond line",
        );
        record(Level::Debug, "patina::session", "too detailed");
        record(Level::Warn, "wgpu_core", "library warning");
        record(Level::Error, "wgpu_core", "library error");
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(
            text.contains(" INFO  session: restored 2 tabs from ~/x second line"),
            "{text}"
        );
        assert!(text.contains(" ERROR wgpu_core: library error"));
        assert!(
            !text.contains("too detailed")
                && !text.contains("library warning")
                && !text.contains("/home/ann")
        );
        // The level can change while running.
        logger.set_level(LogLevelSetting::Debug);
        record(Level::Debug, "patina::session", "now visible");
        assert!(fs::read_to_string(dir.join(FILE_NAME))
            .unwrap()
            .contains("now visible"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn logger_without_a_file_does_nothing_and_never_fails() {
        let logger = Logger::new(None, LogLevelSetting::Trace, None);
        logger.log(
            &Record::builder()
                .level(Level::Error)
                .target("patina")
                .args(format_args!("x"))
                .build(),
        );
        logger.write(Level::Error, "patina", "x", false);
        assert_eq!(logger.level(), LogLevelSetting::Trace);
    }

    #[test]
    fn the_test_build_never_addresses_the_real_state_directory() {
        assert_eq!(state_dir(), None);
    }
}
