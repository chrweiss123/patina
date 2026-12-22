// SPDX-License-Identifier: GPL-3.0-or-later
//! Recording the output of a pane to a plain-text file.
//!
//! The PTY reader (see `tap.rs`) hands every chunk it reads to a [`Slot`]; while a
//! recording runs, the slot copies the chunk into a channel and a small writer thread
//! turns it into text and writes it, so the terminal never waits for the disk.
//!
//! * [`Stripper`] converts the raw byte stream into plain text: escape sequences are
//!   dropped, a lone carriage return restarts the line (a progress bar leaves its last
//!   state), backspace removes a character, tabs stay, other control characters go.
//!   It is a small tolerant state machine that handles sequences and UTF-8 characters
//!   split across reads.
//! * While a full-screen program has the alternate screen, nothing is recorded; one
//!   marker line is written per switch.
//! * The folder, the file name and the way the file is created are decided here, too
//!   (mode 0600, never overwriting, never following a symbolic link).
//!
//! Nothing recorded is logged; nothing leaves the machine.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::logging;

/// The line written once per switch to a full-screen program.
pub const ALT_SCREEN_MARKER: &str = "[full-screen program: output not recorded]";
/// Name of the folder inside the documents folder.
pub const FOLDER_NAME: &str = "patina-protokolle";
/// The writer flushes at least this often while output arrives (and when it pauses).
const FLUSH_EVERY: Duration = Duration::from_secs(2);
/// Bytes that may wait for the writer; more than this and the recording stops.
const MAX_PENDING: usize = 16 << 20;
/// Longest escape sequence string (OSC, DCS, ...) that is swallowed; beyond it the
/// sequence is taken as broken and the text after it is recorded again.
const MAX_STRING: usize = 64 * 1024;
/// Parameter bytes of a control sequence that are kept (only mode numbers matter).
const MAX_PARAMS: usize = 32;
/// A line that grows beyond this many bytes is written out without waiting for its end.
const MAX_LINE: usize = 8192;
/// Longest label used in a file name.
const MAX_LABEL: usize = 40;
/// How long stopping waits for the writer to finish before it lets it finish on its own.
const STOP_WAIT: Duration = Duration::from_millis(500);

// ---------------------------------------------------------------------------
// Escape sequence stripper
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    /// After ESC.
    Esc,
    /// After ESC and an intermediate byte (`ESC ( B`, `ESC # 8`).
    EscIntermediate,
    /// Inside a control sequence (`ESC [` ...).
    Csi,
    /// Inside a string sequence (OSC, DCS, APC, PM, SOS); `true` for OSC, which BEL also ends.
    Str(bool),
    /// ESC inside such a string: `\` ends it, anything else starts a new sequence.
    StrEsc(bool),
}

/// Converts terminal output into plain text, byte chunk by byte chunk.
pub struct Stripper {
    state: State,
    utf8: [u8; 4],
    utf8_len: usize,
    utf8_need: usize,
    /// The line being built; it is committed at its end (so a carriage return can restart it).
    line: String,
    /// A carriage return came: the next text replaces the line.
    cr: bool,
    /// Text of the current line was written out without its end (very long line).
    mid_line: bool,
    params: Vec<u8>,
    string_len: usize,
    alt: bool,
    /// The recording started inside a full-screen program: its marker is still to be written.
    announce_alt: bool,
}

impl Stripper {
    /// `alt_screen`: a full-screen program has the screen right now.
    pub fn new(alt_screen: bool) -> Self {
        Self {
            state: State::Ground,
            utf8: [0; 4],
            utf8_len: 0,
            utf8_need: 0,
            line: String::new(),
            cr: false,
            mid_line: false,
            params: Vec::new(),
            string_len: 0,
            alt: alt_screen,
            announce_alt: alt_screen,
        }
    }

    /// Takes the next chunk of output; the text it completes is appended to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut String) {
        self.announce(out);
        for &byte in bytes {
            self.byte(byte, out);
        }
    }

    /// The stream ends: the unfinished last line is written out.
    pub fn finish(&mut self, out: &mut String) {
        self.announce(out);
        if !self.alt && !self.line.is_empty() {
            out.push_str(&self.line);
        }
        self.line.clear();
        self.state = State::Ground;
        self.utf8_len = 0;
        self.cr = false;
    }

    fn announce(&mut self, out: &mut String) {
        if self.announce_alt {
            self.announce_alt = false;
            self.marker(out);
        }
    }

    /// The marker line, on a line of its own.
    fn marker(&mut self, out: &mut String) {
        self.commit_line(out);
        if self.mid_line {
            out.push('\n');
            self.mid_line = false;
        }
        out.push_str(ALT_SCREEN_MARKER);
        out.push('\n');
    }

    /// Writes the unfinished line out with a line end (if there is one).
    fn commit_line(&mut self, out: &mut String) {
        if !self.line.is_empty() {
            out.push_str(&self.line);
            out.push('\n');
            self.line.clear();
            self.mid_line = false;
        }
    }

    fn byte(&mut self, byte: u8, out: &mut String) {
        match self.state {
            State::Ground => self.ground(byte, out),
            State::Esc => match byte {
                b'[' => {
                    self.params.clear();
                    self.state = State::Csi;
                }
                b']' => self.start_string(true),
                b'P' | b'_' | b'^' | b'X' => self.start_string(false),
                0x20..=0x2f => self.state = State::EscIntermediate,
                0x1b => {}
                0x00..=0x1f => {
                    self.state = State::Ground;
                    self.ground(byte, out);
                }
                // A full reset leaves the alternate screen and starts a fresh line.
                b'c' => {
                    self.state = State::Ground;
                    self.cr = false;
                    if self.alt {
                        self.alt = false;
                        self.line.clear();
                    }
                }
                // The final byte of a two-byte sequence (`ESC 7`, `ESC =`, a stray ST).
                _ => self.state = State::Ground,
            },
            State::EscIntermediate => match byte {
                0x20..=0x2f => {}
                0x1b => self.state = State::Esc,
                0x00..=0x1f => {
                    if byte == 0x18 || byte == 0x1a {
                        self.state = State::Ground;
                    } else {
                        self.control(byte, out);
                    }
                }
                _ => self.state = State::Ground,
            },
            State::Csi => match byte {
                0x20..=0x3f => {
                    if self.params.len() < MAX_PARAMS {
                        self.params.push(byte);
                    }
                }
                0x40..=0x7e => {
                    self.state = State::Ground;
                    self.finish_csi(byte, out);
                }
                0x1b => self.state = State::Esc,
                0x18 | 0x1a => self.state = State::Ground,
                0x00..=0x1f => self.control(byte, out),
                0x7f => {}
                // Not valid in a sequence: it is over, the byte is text.
                _ => {
                    self.state = State::Ground;
                    self.ground(byte, out);
                }
            },
            State::Str(osc) => match byte {
                0x07 if osc => self.state = State::Ground,
                0x1b => self.state = State::StrEsc(osc),
                0x18 | 0x1a => self.state = State::Ground,
                _ => {
                    self.string_len += 1;
                    if self.string_len > MAX_STRING {
                        self.state = State::Ground;
                    }
                }
            },
            State::StrEsc(_) => {
                if byte == b'\\' {
                    self.state = State::Ground;
                } else {
                    self.state = State::Esc;
                    self.byte(byte, out);
                }
            }
        }
    }

    fn start_string(&mut self, osc: bool) {
        self.string_len = 0;
        self.state = State::Str(osc);
    }

    fn ground(&mut self, byte: u8, out: &mut String) {
        if self.utf8_len > 0 && !(0x80..0xc0).contains(&byte) {
            // The character was cut short.
            self.utf8_len = 0;
            self.text('\u{fffd}', out);
        }
        match byte {
            0x1b => self.state = State::Esc,
            0x00..=0x7f => self.control_or_text(byte, out),
            _ => self.utf8_byte(byte, out),
        }
    }

    /// An ASCII byte in the ground state.
    fn control_or_text(&mut self, byte: u8, out: &mut String) {
        match byte {
            0x20..=0x7e => self.text(char::from(byte), out),
            _ => self.control(byte, out),
        }
    }

    /// A control character: line ends, carriage return, tab and backspace act; the rest is dropped.
    fn control(&mut self, byte: u8, out: &mut String) {
        match byte {
            b'\n' | 0x0b | 0x0c => {
                if !self.alt {
                    out.push_str(&self.line);
                    out.push('\n');
                }
                self.line.clear();
                self.cr = false;
                self.mid_line = false;
            }
            b'\r' => self.cr = true,
            b'\t' => self.text('\t', out),
            0x08 => {
                if !self.cr {
                    self.line.pop();
                }
            }
            _ => {}
        }
    }

    /// A character of text.
    fn text(&mut self, c: char, out: &mut String) {
        if self.alt || is_dropped(c) {
            return;
        }
        if self.cr {
            self.line.clear();
            self.cr = false;
        }
        self.line.push(c);
        if self.line.len() >= MAX_LINE {
            out.push_str(&self.line);
            self.line.clear();
            self.mid_line = true;
        }
    }

    fn utf8_byte(&mut self, byte: u8, out: &mut String) {
        if self.utf8_len == 0 {
            self.utf8_need = match byte {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => {
                    self.text('\u{fffd}', out);
                    return;
                }
            };
            self.utf8[0] = byte;
            self.utf8_len = 1;
        } else {
            // A continuation byte (`ground` has dealt with anything else).
            self.utf8[self.utf8_len] = byte;
            self.utf8_len += 1;
            if self.utf8_len == self.utf8_need {
                let len = self.utf8_len;
                self.utf8_len = 0;
                match std::str::from_utf8(&self.utf8[..len]) {
                    Ok(decoded) => {
                        for c in decoded.chars().collect::<Vec<_>>() {
                            self.text(c, out);
                        }
                    }
                    Err(_) => self.text('\u{fffd}', out),
                }
            }
        }
    }

    /// A control sequence ended with `final_byte`; only the switches of the alternate screen matter.
    fn finish_csi(&mut self, final_byte: u8, out: &mut String) {
        if !matches!(final_byte, b'h' | b'l') || self.params.first() != Some(&b'?') {
            return;
        }
        let switches = self.params[1..]
            .split(|byte| *byte == b';')
            .any(|mode| matches!(mode, b"47" | b"1047" | b"1049"));
        if !switches {
            return;
        }
        let enter = final_byte == b'h';
        if enter && !self.alt {
            self.marker(out);
            self.alt = true;
        } else if !enter && self.alt {
            self.alt = false;
            self.line.clear();
            self.cr = false;
        }
    }
}

/// Characters that are not written: C1 controls and the ones that reorder text.
fn is_dropped(c: char) -> bool {
    matches!(c, '\u{80}'..='\u{9f}' | '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The text a chunk sequence turns into (convenience for callers that have it all).
#[cfg(test)]
fn strip_all(chunks: &[&[u8]]) -> String {
    let mut stripper = Stripper::new(false);
    let mut out = String::new();
    for chunk in chunks {
        stripper.feed(chunk, &mut out);
    }
    stripper.finish(&mut out);
    out
}

// ---------------------------------------------------------------------------
// Folder, file name, file
// ---------------------------------------------------------------------------

/// The environment the folder is resolved from (plain data, so it is testable).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    pub home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_documents_dir: Option<PathBuf>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            home: var("HOME"),
            xdg_config_home: var("XDG_CONFIG_HOME"),
            xdg_documents_dir: var("XDG_DOCUMENTS_DIR"),
        }
    }

    fn config_home(&self) -> Option<PathBuf> {
        self.xdg_config_home
            .clone()
            .filter(|dir| dir.is_absolute())
            .or_else(|| self.home.as_ref().map(|home| home.join(".config")))
    }
}

/// The value of `XDG_DOCUMENTS_DIR` in the text of a `user-dirs.dirs` file: the quoted
/// path, with a leading `$HOME` (or `${HOME}`) replaced; no other expansion. `None` if
/// the line is missing or the path is not absolute.
pub fn parse_user_dirs(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("XDG_DOCUMENTS_DIR=") else {
            continue;
        };
        let rest = rest.trim();
        let value = match rest.strip_prefix('"') {
            Some(quoted) => &quoted[..quoted.find('"')?],
            None => rest
                .strip_prefix('\'')
                .and_then(|quoted| quoted.split('\'').next())
                .unwrap_or(rest),
        };
        let path = if let Some(tail) = value
            .strip_prefix("${HOME}")
            .or_else(|| value.strip_prefix("$HOME"))
        {
            if !(tail.is_empty() || tail.starts_with('/')) {
                return None;
            }
            home?.join(tail.trim_start_matches('/'))
        } else {
            PathBuf::from(value)
        };
        if value.contains('$') && !(value.starts_with("$HOME") || value.starts_with("${HOME}"))
            || path.to_string_lossy().contains('$')
        {
            return None;
        }
        return path.is_absolute().then_some(path);
    }
    None
}

/// The documents folder: `XDG_DOCUMENTS_DIR`, else the entry of `user-dirs.dirs`, else `~/Documents`.
pub fn documents_dir(env: &Env) -> Option<PathBuf> {
    let home = env.home.as_deref().filter(|home| home.is_absolute());
    if let Some(dir) = env
        .xdg_documents_dir
        .as_ref()
        .filter(|dir| dir.is_absolute())
    {
        return Some(dir.clone());
    }
    let from_file = env
        .config_home()
        .and_then(|dir| read_small(&dir.join("user-dirs.dirs")))
        .and_then(|text| parse_user_dirs(&text, home))
        // The file's way of saying "no documents folder" is to point it at the home folder.
        .filter(|dir| Some(dir.as_path()) != home);
    from_file.or_else(|| home.map(|home| home.join("Documents")))
}

/// Reads a small text file; `None` if it is missing, unreadable or large.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(64 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// The folder recordings go to when none is set: `<documents>/patina-protokolle`.
pub fn default_folder(env: &Env) -> Option<PathBuf> {
    documents_dir(env).map(|dir| dir.join(FOLDER_NAME))
}

/// Why the folder of the settings was not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderProblem {
    /// The setting is not an absolute path (and not `~/...`).
    NotAbsolute(String),
    /// There is no home folder to start from.
    NoFolder,
}

/// Where recordings go: the folder of the setting (empty: the default). A path that is
/// not absolute is refused; the default is used then, and the problem is reported.
pub fn resolve_folder(setting: &str, env: &Env) -> (Option<PathBuf>, Option<FolderProblem>) {
    let setting = setting.trim();
    if setting.is_empty() {
        let folder = default_folder(env);
        let problem = folder.is_none().then_some(FolderProblem::NoFolder);
        return (folder, problem);
    }
    let expanded = match setting.strip_prefix("~/") {
        Some(rest) => env
            .home
            .as_ref()
            .filter(|home| home.is_absolute())
            .map(|home| home.join(rest)),
        None => Some(PathBuf::from(setting)),
    };
    match expanded.filter(|path| path.is_absolute()) {
        Some(path) => (Some(path), None),
        None => {
            let folder = default_folder(env);
            (folder, Some(FolderProblem::NotAbsolute(setting.to_owned())))
        }
    }
}

/// Whether the folder of the setting is acceptable: empty (the default), absolute or `~/...`.
pub fn folder_setting_is_absolute(setting: &str) -> bool {
    let setting = setting.trim();
    setting.is_empty() || setting.starts_with('/') || setting.starts_with("~/")
}

/// A path for display: the home folder written as `~`.
pub fn display_path(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home.filter(|home| home.is_absolute() && *home != Path::new("/")) {
        if let Ok(rest) = path.strip_prefix(home) {
            return if rest.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~/{}", rest.display())
            };
        }
    }
    path.display().to_string()
}

/// A label made safe for a file name: letters, digits, `.`, `_` and `-` stay, everything
/// else becomes `_`; at most 40 characters; never starts with a dot or a dash; never empty.
pub fn sanitize_label(label: &str) -> String {
    if label.trim().is_empty() {
        return "pane".to_owned();
    }
    let mut out: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(MAX_LABEL)
        .collect();
    if out.starts_with(['.', '-']) {
        out.replace_range(..1, "_");
    }
    out
}

/// `<label>-<YYYYmmdd-HHMMSS>.log` (UTC).
pub fn file_name(label: &str, unix_secs: u64) -> String {
    format!(
        "{}-{}.log",
        sanitize_label(label),
        logging::file_stamp(unix_secs)
    )
}

/// Creates the folder (mode 0700 where it is new) and a new file in it. An existing file
/// is never opened, a symbolic link in its place is not followed: the name gets a number
/// (`-2`, `-3`, ...) instead. The file has mode 0600.
pub fn create_file(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    logging::make_dir(folder)?;
    if !folder.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a folder"));
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name, String::new()),
    };
    for attempt in 1..=100 {
        let candidate = if attempt == 1 {
            name.to_owned()
        } else {
            format!("{stem}-{attempt}{extension}")
        };
        let path = folder.join(candidate);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((file, path)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many files with this name",
    ))
}

/// The first lines of a log: what was recorded, where and since when.
pub fn header(pane_name: Option<&str>, host: Option<&str>, started: u64) -> String {
    let mut text = String::from("# Patina output log\n");
    match (pane_name, host) {
        (None, None) => text.push_str("# Pane: (unnamed)\n"),
        (name, host) => {
            if let Some(name) = name {
                text.push_str(&format!("# Pane: {}\n", one_line(name)));
            }
            if let Some(host) = host {
                text.push_str(&format!("# Host: {}\n", one_line(host)));
            }
        }
    }
    text.push_str(&format!("# Started: {}\n", logging::iso_time(started)));
    text.push_str(&format!("# Patina {}\n\n", env!("CARGO_PKG_VERSION")));
    text
}

/// `# Recording ended <time>`.
pub fn footer(ended: u64) -> String {
    format!("# Recording ended {}\n", logging::iso_time(ended))
}

/// A name or host as one safe line of the header.
fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !is_dropped(*c))
        .take(120)
        .collect()
}

// ---------------------------------------------------------------------------
// The recording: slot (reader side) and writer thread
// ---------------------------------------------------------------------------

enum Msg {
    Data(Vec<u8>),
    Stop,
}

/// The state of one recording, shared by its feed, its writer thread and its `Recording`.
/// Every recording has its own: a writer that outlives `stop` (a slow disk) never marks or
/// closes the next recording of the same pane.
#[derive(Default)]
struct Shared {
    /// Bytes handed to the writer and not written yet.
    pending: AtomicUsize,
    /// Why the recording ended on its own (disk full, output too fast).
    failure: Mutex<Option<String>>,
    failed: AtomicBool,
}

impl Shared {
    fn fail(&self, reason: String) {
        if let Ok(mut failure) = self.failure.lock() {
            failure.get_or_insert(reason);
        }
        self.failed.store(true, Ordering::Release);
    }

    fn reason(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|failure| failure.clone())
    }
}

/// The reader's end of a running recording.
struct Feed {
    tx: Sender<Msg>,
    shared: Arc<Shared>,
}

/// Where the PTY reader hands its bytes: shared between the reader (in the event loop's
/// thread) and the pane. Without a recording `feed` costs one atomic load.
pub struct Slot {
    active: AtomicBool,
    feed: Mutex<Option<Feed>>,
    /// Asks the GUI to look at the pane (a recording failed).
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Slot {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            active: AtomicBool::new(false),
            feed: Mutex::new(None),
            wake: Box::new(wake),
        })
    }

    /// The bytes the PTY delivered, in order. Called by the reader for every read.
    pub fn feed(&self, bytes: &[u8]) {
        if bytes.is_empty() || !self.active.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut guard) = self.feed.lock() else {
            return;
        };
        let Some(feed) = guard.as_ref() else {
            return;
        };
        if feed.shared.pending.load(Ordering::Acquire) + bytes.len() > MAX_PENDING {
            // The disk cannot keep up: the recording ends here (the writer finishes the file).
            feed.shared
                .fail("the output came faster than it could be written".to_owned());
            *guard = None;
            self.active.store(false, Ordering::Release);
            drop(guard);
            (self.wake)();
            return;
        }
        feed.shared.pending.fetch_add(bytes.len(), Ordering::AcqRel);
        if feed.tx.send(Msg::Data(bytes.to_vec())).is_err() {
            *guard = None;
            self.active.store(false, Ordering::Release);
        }
    }

    /// Ends the feed of the recording `own`, if it is still the one in the slot (a later
    /// recording's feed stays); with `stop` the writer is told to finish.
    fn close(&self, own: &Arc<Shared>, stop: bool) {
        let Ok(mut guard) = self.feed.lock() else {
            return;
        };
        if !guard
            .as_ref()
            .is_some_and(|feed| Arc::ptr_eq(&feed.shared, own))
        {
            return;
        }
        self.active.store(false, Ordering::Release);
        if let Some(feed) = guard.take() {
            if stop {
                let _ = feed.tx.send(Msg::Stop);
            }
        }
    }
}

/// A running recording; stopping it (or dropping it) finishes the file.
pub struct Recording {
    slot: Arc<Slot>,
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}

/// Starts writing to `out`: the writer thread gets the header first. `alt_screen`: a
/// full-screen program has the screen right now (the first line is its marker).
pub fn start(
    slot: &Arc<Slot>,
    out: Box<dyn Write + Send>,
    header: String,
    alt_screen: bool,
) -> io::Result<Recording> {
    let (tx, rx) = mpsc::channel::<Msg>();
    let shared = Arc::new(Shared::default());
    {
        let mut guard = slot
            .feed
            .lock()
            .map_err(|_| io::Error::other("recorder state unavailable"))?;
        if guard.is_some() {
            return Err(io::Error::other("already recording"));
        }
        *guard = Some(Feed {
            tx,
            shared: shared.clone(),
        });
    }
    let writer_slot = slot.clone();
    let writer_shared = shared.clone();
    let join = std::thread::Builder::new()
        .name("patina-recorder".into())
        .spawn(move || {
            if let Err(err) = write_loop(rx, out, &header, alt_screen, &writer_shared) {
                writer_shared.fail(reason_of(&err));
                writer_slot.close(&writer_shared, false);
                (writer_slot.wake)();
            }
        });
    let join = match join {
        Ok(join) => join,
        Err(err) => {
            slot.close(&shared, false);
            return Err(err);
        }
    };
    slot.active.store(true, Ordering::Release);
    Ok(Recording {
        slot: slot.clone(),
        shared,
        join: Some(join),
    })
}

/// The kind of an I/O error, without a path or other details.
pub fn reason_of(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::StorageFull => "the disk is full".to_owned(),
        io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        io::ErrorKind::QuotaExceeded => "the quota is used up".to_owned(),
        kind => kind.to_string(),
    }
}

/// The writer thread: header, then text for every chunk, flushed regularly, then the end.
fn write_loop(
    rx: mpsc::Receiver<Msg>,
    out: Box<dyn Write + Send>,
    header: &str,
    alt_screen: bool,
    shared: &Shared,
) -> io::Result<()> {
    let mut out = io::BufWriter::with_capacity(32 * 1024, out);
    out.write_all(header.as_bytes())?;
    out.flush()?;
    let mut stripper = Stripper::new(alt_screen);
    let mut text = String::new();
    let mut at_line_start = true;
    let mut last_flush = Instant::now();
    let mut write =
        |out: &mut io::BufWriter<Box<dyn Write + Send>>, text: &mut String| -> io::Result<()> {
            if !text.is_empty() {
                out.write_all(text.as_bytes())?;
                at_line_start = text.ends_with('\n');
                text.clear();
            }
            Ok(())
        };
    loop {
        match rx.recv_timeout(FLUSH_EVERY) {
            Ok(Msg::Data(bytes)) => {
                shared.pending.fetch_sub(bytes.len(), Ordering::AcqRel);
                stripper.feed(&bytes, &mut text);
                write(&mut out, &mut text)?;
                if last_flush.elapsed() >= FLUSH_EVERY {
                    out.flush()?;
                    last_flush = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                out.flush()?;
                last_flush = Instant::now();
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    stripper.finish(&mut text);
    write(&mut out, &mut text)?;
    if !at_line_start {
        out.write_all(b"\n")?;
    }
    if let Some(reason) = shared.reason() {
        out.write_all(format!("# Recording stopped early: {reason}\n").as_bytes())?;
    }
    out.write_all(footer(logging::now_secs()).as_bytes())?;
    out.flush()
}

impl Recording {
    /// Why the recording ended on its own (disk full, output too fast), if it did.
    pub fn failure(&self) -> Option<String> {
        self.shared
            .failed
            .load(Ordering::Acquire)
            .then(|| self.shared.reason())
            .flatten()
    }

    /// Whether the recording ended on its own.
    #[cfg(test)]
    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    /// Ends the recording: what was received is written, the footer follows and the file
    /// is closed. Returns the reason if the recording had failed. Waits a moment for the
    /// writer, no longer.
    pub fn stop(mut self) -> Option<String> {
        self.finish();
        self.shared.reason()
    }

    /// Tells the writer to finish without waiting for it (see `stop`): with several recordings
    /// to end (the window closes), all are told first and then waited for, so the waits overlap.
    pub fn signal_stop(&self) {
        self.slot.close(&self.shared, true);
    }

    fn finish(&mut self) {
        self.slot.close(&self.shared, true);
        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + STOP_WAIT;
            while !join.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            if join.is_finished() {
                let _ = join.join();
            }
            // Otherwise the thread finishes the file on its own.
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(bytes: &[u8]) -> String {
        strip_all(&[bytes])
    }

    #[test]
    fn plain_text_passes_and_lines_end() {
        assert_eq!(strip(b"hello\r\nworld\r\n"), "hello\nworld\n");
        assert_eq!(strip(b"a\nb"), "a\nb");
        assert_eq!(strip(b""), "");
        assert_eq!(strip("héllo wörld ✓\n".as_bytes()), "héllo wörld ✓\n");
    }

    #[test]
    fn colours_and_cursor_movement_are_dropped() {
        assert_eq!(
            strip(b"\x1b[1;31mred\x1b[0m plain \x1b[38;2;1;2;3mtrue\x1b[m\n"),
            "red plain true\n"
        );
        assert_eq!(strip(b"a\x1b[2Ab\x1b[10;5Hc\x1b[Kd\x1b[2Je\n"), "abcde\n");
        assert_eq!(strip(b"x\x1b[?25ly\x1b[?25h\n"), "xy\n");
        assert_eq!(
            strip(b"\x1b(Bq\x1b)0w\x1b#8e\x1b7r\x1b8t\x1b=y\x1b>u\n"),
            "qwertyu\n"
        );
    }

    #[test]
    fn strings_end_with_bel_or_st() {
        assert_eq!(strip(b"a\x1b]0;window title\x07b\n"), "ab\n");
        assert_eq!(strip(b"a\x1b]0;window title\x1b\\b\n"), "ab\n");
        assert_eq!(
            strip(b"a\x1b]8;;https://example.org\x1b\\link\x1b]8;;\x1b\\b\n"),
            "alinkb\n"
        );
        assert_eq!(strip(b"a\x1bP1$r0m\x1b\\b\n"), "ab\n");
        assert_eq!(
            strip(b"a\x1b_Gi=1;data\x1b\\b\x1b^privacy\x1b\\c\x1bXsos\x1b\\d\n"),
            "abcd\n"
        );
        // BEL does not end a DCS string.
        assert_eq!(strip(b"a\x1bPabc\x07def\x1b\\b\n"), "ab\n");
        // A new escape inside a string starts a new sequence.
        assert_eq!(strip(b"a\x1b]0;title\x1b[1mb\n"), "ab\n");
        // CAN cancels.
        assert_eq!(strip(b"a\x1b]0;title\x18b\n"), "ab\n");
        assert_eq!(strip(b"a\x1b[12\x18b\n"), "ab\n");
    }

    #[test]
    fn a_huge_string_does_not_swallow_the_rest() {
        let mut stream = b"a\x1b]0;".to_vec();
        stream.extend(std::iter::repeat_n(b'x', MAX_STRING + 100));
        stream.extend_from_slice(b"\x07b\n");
        let text = strip(&stream);
        // The string is cut off at the limit; what follows it is text (the tail of the title).
        assert!(
            text.starts_with('a') && text.ends_with("b\n"),
            "{}",
            text.len()
        );
        assert!(text.len() < 200, "{}", text.len());
        // Within the limit it is swallowed completely.
        let mut ok = b"a\x1b]0;".to_vec();
        ok.extend(std::iter::repeat_n(b'x', MAX_STRING - 10));
        ok.extend_from_slice(b"\x07b\n");
        assert_eq!(strip(&ok), "ab\n");
    }

    #[test]
    fn a_long_parameter_list_is_harmless() {
        let mut stream = b"a\x1b[".to_vec();
        stream.extend(std::iter::repeat_n(b'1', 500));
        stream.extend_from_slice(b"mb\n");
        assert_eq!(strip(&stream), "ab\n");
    }

    #[test]
    fn a_bare_escape_at_the_end_is_dropped() {
        assert_eq!(strip(b"abc\x1b"), "abc");
        assert_eq!(strip(b"abc\x1b["), "abc");
        assert_eq!(strip(b"abc\x1b]0;unfinished"), "abc");
        // A bare escape followed by a control character does not eat it.
        assert_eq!(strip(b"a\x1b\nb\n"), "a\nb\n");
    }

    #[test]
    fn every_split_gives_the_same_text() {
        let stream: &[u8] = b"\x1b[1mbold\x1b[0m \x1b]0;t\x07 caf\xc3\xa9 \xe2\x9c\x93 \xf0\x9f\x98\x80\r\nline\x1bP1\x1b\\\x1b[?1049hhidden\x1b[?1049l after\x1b(0x\n";
        let whole = strip(stream);
        assert!(whole.contains("café ✓ 😀"), "{whole:?}");
        for split in 1..stream.len() {
            assert_eq!(
                strip_all(&[&stream[..split], &stream[split..]]),
                whole,
                "split at {split}"
            );
        }
        let singles: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(strip_all(&singles), whole);
    }

    #[test]
    fn utf8_split_across_chunks_and_invalid_bytes() {
        assert_eq!(strip_all(&[b"\xe2\x9c", b"\x93\n"]), "✓\n");
        assert_eq!(strip_all(&[b"\xf0", b"\x9f", b"\x98", b"\x80\n"]), "😀\n");
        // Invalid: a stray continuation byte, an interrupted character, an overlong form, an incomplete one at the end.
        assert_eq!(strip(b"a\x80b\n"), "a\u{fffd}b\n");
        assert_eq!(strip(b"a\xe2\x9cb\n"), "a\u{fffd}b\n");
        assert_eq!(strip(b"a\xc0\xafb\n"), "a\u{fffd}\u{fffd}b\n");
        assert_eq!(strip(b"a\xffb\n"), "a\u{fffd}b\n");
        assert_eq!(strip(b"a\xe2\x9c"), "a");
        assert_eq!(strip(b"a\xe2\xe2\x9c\x93\n"), "a\u{fffd}✓\n");
        // A surrogate encoded in UTF-8 is not a character.
        assert_eq!(strip(b"\xed\xa0\x80\n"), "\u{fffd}\n");
    }

    #[test]
    fn carriage_return_restarts_the_line() {
        assert_eq!(strip(b"abc\r\ndef\r\n"), "abc\ndef\n");
        assert_eq!(strip(b"10%\r50%\r100%\r\ndone\n"), "100%\ndone\n");
        // A bare CR at the end of a line changes nothing; text after an erase works as expected.
        assert_eq!(strip(b"abc\r"), "abc");
        assert_eq!(strip(b"old text\r\x1b[Knew\n"), "new\n");
        assert_eq!(strip(b"abc\r\r\n"), "abc\n");
    }

    #[test]
    fn tabs_stay_backspace_deletes_other_controls_go() {
        assert_eq!(strip(b"a\tb\n"), "a\tb\n");
        assert_eq!(strip(b"abc\x08\x08x\n"), "ax\n");
        assert_eq!(strip(b"ab\x08 \x08c\n"), "ac\n");
        assert_eq!(strip(b"\x08\x08x\n"), "x\n");
        assert_eq!(strip(b"a\x07b\x00c\x0e\x0fd\x7fe\n"), "abcde\n");
        // Form feed and vertical tab end the line like a line feed does.
        assert_eq!(strip(b"a\x0cb\x0bc\n"), "a\nb\nc\n");
        // C1 controls and bidirectional overrides are not written.
        assert_eq!(strip("a\u{85}b\u{202e}c\u{200f}d\n".as_bytes()), "abcd\n");
    }

    #[test]
    fn a_very_long_line_is_written_in_pieces() {
        let mut stream = vec![b'x'; MAX_LINE * 3 + 5];
        stream.push(b'\n');
        let text = strip(&stream);
        assert_eq!(text.len(), MAX_LINE * 3 + 6);
        assert!(text.ends_with("xxxxx\n"));
    }

    #[test]
    fn full_screen_programs_are_marked_and_not_recorded() {
        let marker = format!("{ALT_SCREEN_MARKER}\n");
        assert_eq!(
            strip(b"before\n\x1b[?1049hvim screen\r\n\x1b[2J text\x1b[?1049lafter\n"),
            format!("before\n{marker}after\n")
        );
        // An unfinished line is closed before the marker.
        assert_eq!(
            strip(b"$ vim\x1b[?1049hx\x1b[?1049l$ \n"),
            format!("$ vim\n{marker}$ \n")
        );
        // Once per switch; several mode numbers in one sequence; the older numbers too.
        assert_eq!(
            strip(b"\x1b[?1049h\x1b[?1049hxx\x1b[?1049l\x1b[?47h\x1b[?47l\n"),
            format!("{marker}{marker}\n")
        );
        assert_eq!(
            strip(b"\x1b[?25;1049hxx\x1b[?1047lok\n"),
            format!("{marker}ok\n")
        );
        // Other private modes are no switch.
        assert_eq!(strip(b"a\x1b[?2004hb\x1b[?1004lc\n"), "abc\n");
        // Still in the full-screen program at the end: nothing more is written.
        assert_eq!(strip(b"a\n\x1b[?1049hxyz"), format!("a\n{marker}"));
    }

    #[test]
    fn a_full_reset_leaves_the_alternate_screen() {
        let marker = ALT_SCREEN_MARKER;
        // A program killed without leaving its screen, then `reset`: the rest is recorded again.
        assert_eq!(
            strip(b"$ vim\x1b[?1049hjunk\x1bcback\r\nmore\n"),
            format!("$ vim\n{marker}\nback\nmore\n")
        );
        // Also when the sequence is split between reads, and for a recording that began in the program.
        assert_eq!(
            strip_all(&[b"\x1b[?1049hx\x1b", b"cok\n"]),
            format!("{marker}\nok\n")
        );
        let mut stripper = Stripper::new(true);
        let mut out = String::new();
        stripper.feed(b"junk\x1bcback\n", &mut out);
        assert_eq!(out, format!("{marker}\nback\n"));
        // Outside the alternate screen the text before it stays.
        assert_eq!(strip(b"abc\x1bcdef\n"), "abcdef\n");
    }

    #[test]
    fn a_recording_that_starts_in_a_full_screen_program_says_so() {
        let mut stripper = Stripper::new(true);
        let mut out = String::new();
        stripper.feed(b"junk\x1b[1m", &mut out);
        assert_eq!(out, format!("{ALT_SCREEN_MARKER}\n"));
        stripper.feed(b"\x1b[?1049lback\n", &mut out);
        assert_eq!(out, format!("{ALT_SCREEN_MARKER}\nback\n"));
    }

    // ---- folder ----

    fn env(home: Option<&str>, config: Option<&str>, documents: Option<&str>) -> Env {
        Env {
            home: home.map(PathBuf::from),
            xdg_config_home: config.map(PathBuf::from),
            xdg_documents_dir: documents.map(PathBuf::from),
        }
    }

    #[test]
    fn user_dirs_file_is_parsed_without_a_shell() {
        let home = Some(Path::new("/home/me"));
        let parse = |text: &str| parse_user_dirs(text, home);
        assert_eq!(
            parse("XDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\n"),
            Some(PathBuf::from("/home/me/Dokumente"))
        );
        assert_eq!(
            parse(
                "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desk\"\nXDG_DOCUMENTS_DIR=\"${HOME}/Docs\"\n"
            ),
            Some(PathBuf::from("/home/me/Docs"))
        );
        assert_eq!(
            parse("XDG_DOCUMENTS_DIR=\"/data/docs\"\n"),
            Some(PathBuf::from("/data/docs"))
        );
        assert_eq!(
            parse("  XDG_DOCUMENTS_DIR='/data/single'\n"),
            Some(PathBuf::from("/data/single"))
        );
        assert_eq!(
            parse("XDG_DOCUMENTS_DIR=\"$HOME\"\n"),
            Some(PathBuf::from("/home/me"))
        );
        // Other variables, command substitution, relative paths and a missing home are not accepted.
        assert_eq!(parse("XDG_DOCUMENTS_DIR=\"$OTHER/Docs\"\n"), None);
        assert_eq!(parse("XDG_DOCUMENTS_DIR=\"$HOMEx/Docs\"\n"), None);
        assert_eq!(parse("XDG_DOCUMENTS_DIR=\"/data/$(id)\"\n"), None);
        assert_eq!(parse("XDG_DOCUMENTS_DIR=\"Docs\"\n"), None);
        assert_eq!(
            parse_user_dirs("XDG_DOCUMENTS_DIR=\"$HOME/Docs\"\n", None),
            None
        );
        assert_eq!(parse("XDG_DOCUMENTS_DIR=\"unterminated\n"), None);
        assert_eq!(parse("XDG_MUSIC_DIR=\"$HOME/Music\"\n"), None);
        assert_eq!(parse(""), None);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("patina-rec-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn documents_folder_comes_from_the_variable_then_the_file_then_the_home() {
        let base = scratch("docs");
        let config = base.join("config");
        std::fs::create_dir_all(&config).unwrap();
        let home = base.join("home");
        let (home_s, config_s) = (home.to_str().unwrap(), config.to_str().unwrap());
        // Nothing set: ~/Documents.
        assert_eq!(
            documents_dir(&env(Some(home_s), Some(config_s), None)),
            Some(home.join("Documents"))
        );
        // The file.
        std::fs::write(
            config.join("user-dirs.dirs"),
            "XDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\n",
        )
        .unwrap();
        assert_eq!(
            documents_dir(&env(Some(home_s), Some(config_s), None)),
            Some(home.join("Dokumente"))
        );
        // The variable wins.
        assert_eq!(
            documents_dir(&env(Some(home_s), Some(config_s), Some("/elsewhere"))),
            Some(PathBuf::from("/elsewhere"))
        );
        // A relative variable is ignored.
        assert_eq!(
            documents_dir(&env(Some(home_s), Some(config_s), Some("rel"))),
            Some(home.join("Dokumente"))
        );
        // "No documents folder" (pointing at the home) falls back to ~/Documents.
        std::fs::write(
            config.join("user-dirs.dirs"),
            "XDG_DOCUMENTS_DIR=\"$HOME/\"\n",
        )
        .unwrap();
        assert_eq!(
            documents_dir(&env(Some(home_s), Some(config_s), None)),
            Some(home.join("Documents"))
        );
        // Without the config variable the file is looked for in ~/.config.
        let dot_config = home.join(".config");
        std::fs::create_dir_all(&dot_config).unwrap();
        std::fs::write(
            dot_config.join("user-dirs.dirs"),
            "XDG_DOCUMENTS_DIR=\"$HOME/Papiere\"\n",
        )
        .unwrap();
        assert_eq!(
            documents_dir(&env(Some(home_s), None, None)),
            Some(home.join("Papiere"))
        );
        // No home at all: nowhere to go.
        assert_eq!(documents_dir(&env(None, None, None)), None);
        assert_eq!(
            default_folder(&env(Some(home_s), None, Some("/d"))),
            Some(PathBuf::from("/d/patina-protokolle"))
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_folder_setting_must_be_absolute() {
        let e = env(Some("/home/me"), Some("/nonexistent-config"), Some("/docs"));
        assert_eq!(
            resolve_folder("", &e),
            (Some(PathBuf::from("/docs/patina-protokolle")), None)
        );
        assert_eq!(
            resolve_folder("   ", &e),
            (Some(PathBuf::from("/docs/patina-protokolle")), None)
        );
        assert_eq!(
            resolve_folder("/var/logs/term", &e),
            (Some(PathBuf::from("/var/logs/term")), None)
        );
        assert_eq!(
            resolve_folder("~/logs", &e),
            (Some(PathBuf::from("/home/me/logs")), None)
        );
        let (folder, problem) = resolve_folder("relative/dir", &e);
        assert_eq!(folder, Some(PathBuf::from("/docs/patina-protokolle")));
        assert_eq!(
            problem,
            Some(FolderProblem::NotAbsolute("relative/dir".into()))
        );
        assert!(matches!(
            resolve_folder("../x", &e).1,
            Some(FolderProblem::NotAbsolute(_))
        ));
        assert!(matches!(
            resolve_folder("~/x", &env(None, None, Some("/docs"))).1,
            Some(FolderProblem::NotAbsolute(_))
        ));
        assert_eq!(
            resolve_folder("", &env(None, None, None)),
            (None, Some(FolderProblem::NoFolder))
        );
    }

    #[test]
    fn paths_are_shown_with_a_tilde_and_settings_are_checked() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(
            display_path(Path::new("/home/me/Documents/patina-protokolle"), home),
            "~/Documents/patina-protokolle"
        );
        assert_eq!(display_path(Path::new("/home/me"), home), "~");
        assert_eq!(
            display_path(Path::new("/home/meer/x"), home),
            "/home/meer/x"
        );
        assert_eq!(display_path(Path::new("/srv/x"), home), "/srv/x");
        assert_eq!(display_path(Path::new("/srv/x"), None), "/srv/x");
        assert!(
            folder_setting_is_absolute("")
                && folder_setting_is_absolute(" /a ")
                && folder_setting_is_absolute("~/a")
        );
        assert!(
            !folder_setting_is_absolute("a/b")
                && !folder_setting_is_absolute("~")
                && !folder_setting_is_absolute("./x")
        );
    }

    // ---- file ----

    #[test]
    fn labels_become_safe_file_names() {
        assert_eq!(sanitize_label("web-01.example.org"), "web-01.example.org");
        assert_eq!(sanitize_label("my pane/../etc"), "my_pane_.._etc");
        assert_eq!(sanitize_label(".hidden"), "_hidden");
        assert_eq!(sanitize_label("-rf"), "_rf");
        assert_eq!(sanitize_label(""), "pane");
        assert_eq!(sanitize_label("   "), "pane");
        assert_eq!(sanitize_label("\u{1b}[31m"), "__31m");
        assert_eq!(sanitize_label("äöü").chars().count(), 3);
        assert!(sanitize_label("äöü").chars().all(|c| c == '_'));
        assert_eq!(sanitize_label(&"x".repeat(200)).len(), MAX_LABEL);
        // A file name never contains a path separator or starts with a dot.
        for label in ["a/b", "../../x", "/etc/passwd", "~", ".", ".."] {
            let name = file_name(label, 0);
            assert!(!name.contains('/') && !name.starts_with('.'), "{name}");
        }
        assert_eq!(
            file_name("web-01", 1_798_000_000),
            "web-01-20261223-042640.log"
        );
    }

    #[test]
    fn the_file_is_private_never_overwritten_and_never_follows_links() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let base = scratch("create");
        let folder = base.join("a").join("b");
        let (mut file, path) = create_file(&folder, "x-1.log").unwrap();
        file.write_all(b"first").unwrap();
        assert_eq!(path, folder.join("x-1.log"));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(base.join("a"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        // The same name: a numbered file, the first is untouched.
        let (mut second, path2) = create_file(&folder, "x-1.log").unwrap();
        second.write_all(b"second").unwrap();
        assert_eq!(path2, folder.join("x-1-2.log"));
        let (_third, path3) = create_file(&folder, "x-1.log").unwrap();
        assert_eq!(path3, folder.join("x-1-3.log"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        // A symbolic link in the way (even a dangling one) is neither followed nor overwritten.
        let target = base.join("victim");
        std::fs::write(&target, "precious").unwrap();
        symlink(&target, folder.join("y-1.log")).unwrap();
        symlink(base.join("does-not-exist"), folder.join("z-1.log")).unwrap();
        let (mut file, path) = create_file(&folder, "y-1.log").unwrap();
        file.write_all(b"new").unwrap();
        assert_eq!(path, folder.join("y-1-2.log"));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "precious");
        assert!(!std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        let (_file, path) = create_file(&folder, "z-1.log").unwrap();
        assert_eq!(path, folder.join("z-1-2.log"));
        assert!(!base.join("does-not-exist").exists());
        // A file where the folder should be is an error, not a crash.
        assert!(create_file(&folder.join("x-1.log"), "a.log").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn header_and_footer_say_what_was_recorded() {
        let text = header(Some("build"), Some("web-01"), 1_798_000_000);
        assert_eq!(
            text,
            format!("# Patina output log\n# Pane: build\n# Host: web-01\n# Started: 2026-12-23T04:26:40Z\n# Patina {}\n\n", env!("CARGO_PKG_VERSION"))
        );
        assert!(header(None, None, 0).contains("# Pane: (unnamed)\n"));
        assert!(!header(None, Some("h"), 0).contains("Pane:"));
        // Control characters of a name never break the header apart.
        let odd = header(Some("a\nb\u{1b}[31m\u{202e}c"), None, 0);
        assert_eq!(odd.lines().nth(1), Some("# Pane: ab[31mc"));
        assert_eq!(
            footer(1_798_000_000),
            "# Recording ended 2026-12-23T04:26:40Z\n"
        );
    }

    // ---- the writer ----

    /// A writer into memory that tests can look into.
    #[derive(Clone, Default)]
    struct Memory(Arc<Mutex<Vec<u8>>>);

    impl Write for Memory {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Memory {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    fn no_wake() -> (Arc<Slot>, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        (
            Slot::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
            wakes,
        )
    }

    fn feed(slot: &Slot, bytes: &[u8]) {
        slot.feed(bytes);
    }

    #[test]
    fn a_recording_has_header_text_and_footer() {
        let (slot, _) = no_wake();
        let sink = Memory::default();
        let recording = start(
            &slot,
            Box::new(sink.clone()),
            header(Some("p"), None, 0),
            false,
        )
        .unwrap();
        feed(&slot, b"\x1b[32mhello\x1b[0m\r\nwor");
        feed(&slot, b"ld");
        assert_eq!(recording.stop(), None);
        let text = sink.text();
        assert!(
            text.starts_with("# Patina output log\n# Pane: p\n# Started: 1970-01-01T00:00:00Z\n"),
            "{text}"
        );
        let body = text.split_once("\n\n").unwrap().1;
        // The unfinished last line is closed before the footer.
        assert!(
            body.starts_with("hello\nworld\n# Recording ended 20"),
            "{body:?}"
        );
        assert!(body.ends_with("Z\n"));
        // After the stop nothing more is taken.
        feed(&slot, b"late");
        assert!(!sink.text().contains("late"));
    }

    #[test]
    fn dropping_the_recording_finishes_the_file() {
        let (slot, _) = no_wake();
        let sink = Memory::default();
        let recording = start(&slot, Box::new(sink.clone()), String::new(), false).unwrap();
        feed(&slot, b"line\n");
        drop(recording);
        assert!(
            sink.text().starts_with("line\n# Recording ended "),
            "{}",
            sink.text()
        );
    }

    #[test]
    fn only_one_recording_per_slot() {
        let (slot, _) = no_wake();
        let first = start(&slot, Box::new(Memory::default()), String::new(), false).unwrap();
        assert!(start(&slot, Box::new(Memory::default()), String::new(), false).is_err());
        drop(first);
        assert!(start(&slot, Box::new(Memory::default()), String::new(), false).is_ok());
    }

    #[test]
    fn a_full_screen_program_at_the_start_is_marked() {
        let (slot, _) = no_wake();
        let sink = Memory::default();
        let recording = start(&slot, Box::new(sink.clone()), String::new(), true).unwrap();
        feed(&slot, b"vim stuff");
        recording.stop();
        assert!(
            sink.text()
                .starts_with(&format!("{ALT_SCREEN_MARKER}\n# Recording ended")),
            "{}",
            sink.text()
        );
    }

    /// A writer that fails after a number of bytes.
    struct Failing(usize);

    impl Write for Failing {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.0 < buf.len() {
                return Err(io::Error::from(io::ErrorKind::StorageFull));
            }
            self.0 -= buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failing_disk_ends_the_recording_without_a_crash_and_wakes_the_gui() {
        let (slot, wakes) = no_wake();
        let recording = start(&slot, Box::new(Failing(100)), "head\n".into(), false).unwrap();
        // Output that does not fit: the writer fails.
        for _ in 0..50 {
            feed(&slot, &[b'x'; 4000]);
            feed(&slot, b"\n");
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !recording.failed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(recording.failed());
        assert_eq!(recording.failure().as_deref(), Some("the disk is full"));
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        // The feed is closed: more output is ignored at no cost.
        assert!(!slot.active.load(Ordering::SeqCst));
        feed(&slot, b"more");
        assert_eq!(recording.stop().as_deref(), Some("the disk is full"));
    }

    #[test]
    fn a_failing_header_write_is_reported_too() {
        let (slot, wakes) = no_wake();
        let recording = start(&slot, Box::new(Failing(0)), "header\n".into(), false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !recording.failed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(recording.failed());
        assert!(wakes.load(Ordering::SeqCst) >= 1);
    }

    /// A writer that blocks until it is released and then fails (a stalled disk that fills up).
    struct StallThenFail(Arc<AtomicBool>);

    impl Write for StallThenFail {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            while !self.0.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(io::Error::from(io::ErrorKind::StorageFull))
        }
        fn flush(&mut self) -> io::Result<()> {
            self.write(&[]).map(|_| ())
        }
    }

    #[test]
    fn a_writer_that_outlives_stop_never_touches_the_next_recording() {
        let (slot, wakes) = no_wake();
        let release = Arc::new(AtomicBool::new(false));
        let first = start(
            &slot,
            Box::new(StallThenFail(release.clone())),
            "head\n".into(),
            false,
        )
        .unwrap();
        // `stop` gives up waiting for the blocked writer; a new recording starts at once.
        assert_eq!(first.stop(), None);
        let sink = Memory::default();
        let second = start(&slot, Box::new(sink.clone()), "second\n".into(), false).unwrap();
        // Now the old writer fails.
        release.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while wakes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(wakes.load(Ordering::SeqCst), 1, "the old writer failed");
        // The second recording goes on, without the old failure.
        assert!(!second.failed());
        assert_eq!(second.failure(), None);
        assert!(slot.active.load(Ordering::SeqCst));
        feed(&slot, b"still here\n");
        assert_eq!(second.stop(), None);
        let text = sink.text();
        assert!(text.starts_with("second\n"), "{text}");
        assert!(text.contains("still here\n"), "{text}");
        assert!(!text.contains("stopped early"), "{text}");
    }

    /// A writer that takes a long time for every write.
    struct Slow(Arc<AtomicBool>);

    impl Write for Slow {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            while !self.0.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            while !self.0.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
    }

    #[test]
    fn a_stalled_disk_never_stalls_the_reader_and_overflow_stops_the_recording() {
        let (slot, wakes) = no_wake();
        let release = Arc::new(AtomicBool::new(false));
        let recording = start(
            &slot,
            Box::new(Slow(release.clone())),
            "head\n".into(),
            false,
        )
        .unwrap();
        // Flood far beyond the limit while the writer is blocked: every call returns at once.
        let started = Instant::now();
        let chunk = vec![b'y'; 1 << 20];
        for _ in 0..40 {
            slot.feed(&chunk);
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "feeding took {:?}",
            started.elapsed()
        );
        // The overflow was noticed by the slot (through the failure callback given to feed) and the GUI woken.
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        assert!(!slot.active.load(Ordering::SeqCst));
        release.store(true, Ordering::SeqCst);
        drop(recording);
    }
}
