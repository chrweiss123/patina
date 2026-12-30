// SPDX-License-Identifier: GPL-3.0-or-later
//! Recording a pane: the evidence log (see `evidence/`).
//!
//! The PTY reader (see `tap.rs`) hands every chunk it reads to a [`Slot`], and the
//! shell-integration marks it finds, at their place in the stream; while a recording runs,
//! the slot copies them into a channel and a small writer thread turns them into timestamped
//! records (`evidence::framer`) and writes them, so the terminal never waits for the disk.
//!
//! * [`Stripper`] converts the raw byte stream into plain text: escape sequences are
//!   dropped, a lone carriage return restarts the line (a progress bar leaves its last
//!   state), backspace removes a character, tabs stay, other control characters go.
//!   It is a small tolerant state machine that handles sequences and UTF-8 characters
//!   split across reads.
//! * While a full-screen program has the alternate screen, nothing is recorded; one
//!   note is written per switch.
//! * The folder, the file name and the way the file is created are decided here, too
//!   (mode 0600, never overwriting, never following a symbolic link).
//!
//! Nothing recorded is logged; nothing leaves the machine. Keystrokes never reach the slot.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::blocks::Typed;
use crate::logging;
use crate::modules::case::evidence::format::{self, Header, Millis, Record};
use crate::modules::case::evidence::framer::Framer;
use crate::modules::case::evidence::Context;
use crate::osc133::Mark;

/// The line written once per switch to a full-screen program.
pub const ALT_SCREEN_MARKER: &str = "[full-screen program: output not recorded]";
/// Name of the folder inside the documents folder.
pub const FOLDER_NAME: &str = "patina-protokolle";
/// Bytes that may wait for the writer; more than this and the recording stops.
const MAX_PENDING: usize = 16 << 20;
/// Parameter bytes of a control sequence that are kept (only mode numbers matter).
const MAX_PARAMS: usize = 32;
/// A line that grows beyond this many bytes is written out without waiting for its end.
pub const MAX_LINE: usize = 8192;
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
    /// Like the terminal, it lasts until its end however long it is (an image can be megabytes):
    /// nothing of it is on the screen, so nothing of it is recorded. Nothing is stored meanwhile.
    Str(bool),
    /// ESC inside such a string: `\` ends it, anything else starts a new sequence.
    StrEsc(bool),
}

/// What the stripper makes of the output (see [`Stripper::feed_pieces`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// A line that ended (without its line end).
    Line(String),
    /// The start (or more) of a line that grew beyond [`MAX_LINE`] bytes; it goes on.
    Partial(String),
    /// A full-screen program took the screen; nothing is recorded until it gives it back.
    AltScreen,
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
            alt: alt_screen,
            announce_alt: alt_screen,
        }
    }

    /// Takes the next chunk of output; the text it completes is appended to `out` (lines with
    /// their line end, the marker line for a full-screen program).
    pub fn feed(&mut self, bytes: &[u8], out: &mut String) {
        let mut pieces = Vec::new();
        self.feed_pieces(bytes, &mut pieces);
        append_text(pieces, out, false);
    }

    /// Takes the next chunk of output; the pieces it completes are appended to `out`.
    pub fn feed_pieces(&mut self, bytes: &[u8], out: &mut Vec<Piece>) {
        self.announce(out);
        for &byte in bytes {
            self.byte(byte, out);
        }
    }

    /// The unfinished last line as it stands; empty while it is about to be written over
    /// after a carriage return, and inside a full-screen program.
    pub fn pending(&self) -> &str {
        if self.cr || self.alt {
            ""
        } else {
            &self.line
        }
    }

    /// Takes the unfinished last line (also one about to be written over): the next text
    /// starts a new line.
    pub fn take_line(&mut self) -> String {
        self.cr = false;
        self.mid_line = false;
        std::mem::take(&mut self.line)
    }

    /// Whether a full-screen program has the screen.
    pub fn alt_screen(&self) -> bool {
        self.alt
    }

    /// Whether the unfinished last line is empty (or only blanks), or is about to be written
    /// over after a carriage return: then no prompt (or other text waiting for input) is shown.
    pub fn pending_is_blank(&self) -> bool {
        self.pending().trim().is_empty()
    }

    /// The stream ends: the unfinished last line is written out (without a line end).
    pub fn finish(&mut self, out: &mut String) {
        let mut pieces = Vec::new();
        self.finish_pieces(&mut pieces);
        append_text(pieces, out, true);
    }

    /// The stream ends: the unfinished last line becomes a [`Piece::Line`].
    pub fn finish_pieces(&mut self, out: &mut Vec<Piece>) {
        self.announce(out);
        if !self.alt && !self.line.is_empty() {
            out.push(Piece::Line(std::mem::take(&mut self.line)));
        }
        self.line.clear();
        self.state = State::Ground;
        self.utf8_len = 0;
        self.cr = false;
        self.mid_line = false;
    }

    fn announce(&mut self, out: &mut Vec<Piece>) {
        if self.announce_alt {
            self.announce_alt = false;
            self.marker(out);
        }
    }

    /// The switch to a full-screen program; the unfinished line is ended before it.
    fn marker(&mut self, out: &mut Vec<Piece>) {
        if !self.line.is_empty() || self.mid_line {
            out.push(Piece::Line(std::mem::take(&mut self.line)));
        }
        self.mid_line = false;
        out.push(Piece::AltScreen);
    }

    fn byte(&mut self, byte: u8, out: &mut Vec<Piece>) {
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
                _ => {}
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
        self.state = State::Str(osc);
    }

    fn ground(&mut self, byte: u8, out: &mut Vec<Piece>) {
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
    fn control_or_text(&mut self, byte: u8, out: &mut Vec<Piece>) {
        match byte {
            0x20..=0x7e => self.text(char::from(byte), out),
            _ => self.control(byte, out),
        }
    }

    /// A control character: line ends, carriage return, tab and backspace act; the rest is dropped.
    fn control(&mut self, byte: u8, out: &mut Vec<Piece>) {
        match byte {
            b'\n' | 0x0b | 0x0c => {
                if !self.alt {
                    out.push(Piece::Line(std::mem::take(&mut self.line)));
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
    fn text(&mut self, c: char, out: &mut Vec<Piece>) {
        if self.alt || is_dropped(c) {
            return;
        }
        if self.cr {
            self.line.clear();
            self.cr = false;
        }
        self.line.push(c);
        if self.line.len() >= MAX_LINE {
            out.push(Piece::Partial(std::mem::take(&mut self.line)));
            self.mid_line = true;
        }
    }

    fn utf8_byte(&mut self, byte: u8, out: &mut Vec<Piece>) {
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
    fn finish_csi(&mut self, final_byte: u8, out: &mut Vec<Piece>) {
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

/// Pieces as plain text: lines with their line end (the last one without it when `last_open`),
/// the switch to a full-screen program as [`ALT_SCREEN_MARKER`] on a line of its own.
fn append_text(pieces: Vec<Piece>, out: &mut String, last_open: bool) {
    let count = pieces.len();
    for (index, piece) in pieces.into_iter().enumerate() {
        match piece {
            Piece::Line(text) => {
                *out += &text;
                if !(last_open && index + 1 == count) {
                    out.push('\n');
                }
            }
            Piece::Partial(text) => *out += &text,
            Piece::AltScreen => {
                *out += ALT_SCREEN_MARKER;
                out.push('\n');
            }
        }
    }
}

/// Characters that are not written: C1 controls and the ones that reorder text. Zero-width
/// joiners and the like stay: some scripts and emoji need them, and they cannot reorder.
fn is_dropped(c: char) -> bool {
    matches!(c, '\u{80}'..='\u{9f}') || crate::cleantext::is_bidi_control(c)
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

/// Reads a small text file; `None` if it is missing, unreadable, no regular file or large.
fn read_small(path: &Path) -> Option<String> {
    crate::config::read_bounded(path, 64 * 1024).ok()?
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
    stamped_name(label, None, "log", unix_secs)
}

/// `<label>[-<kind>]-<YYYYmmdd-HHMMSS>.<extension>` (UTC), the label made safe for a file
/// name (`sanitize_label`). A name with a kind is never a recording's (`is_recording_name`),
/// so the recordings clean-up leaves such files alone.
pub fn stamped_name(label: &str, kind: Option<&str>, extension: &str, unix_secs: u64) -> String {
    let kind = kind.map(|kind| format!("-{kind}")).unwrap_or_default();
    format!(
        "{}{kind}-{}.{extension}",
        sanitize_label(label),
        logging::file_stamp(unix_secs)
    )
}

/// Why the recording folder is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderError {
    /// The folder itself is a symbolic link (its target could be anywhere).
    Link,
    /// Something else than a folder has the name.
    NotFolder,
    /// The folder belongs to another user.
    NotOwned,
    /// Other users can change the folder and its rights could not be fixed.
    Open,
}

impl FolderError {
    /// The reason as an English sentence part (translated where it is shown).
    pub fn reason(self) -> &'static str {
        match self {
            FolderError::Link => "the recording folder is a symbolic link",
            FolderError::NotFolder => "the recording folder is not a folder",
            FolderError::NotOwned => "the recording folder belongs to another user",
            FolderError::Open => "other users can write to the recording folder",
        }
    }
}

impl std::fmt::Display for FolderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for FolderError {}

/// Makes sure recordings can go into `folder`: it is created with mode 0700 where it is
/// missing (parents too). An existing one must be a real folder (not a symbolic link) of
/// this user; if other users have any rights on it, they are taken away (mode 0700) and
/// `Ok(true)` says so. Parent folders are not checked: they are the user's choice.
pub fn prepare_folder(folder: &Path) -> io::Result<bool> {
    let meta = match std::fs::symlink_metadata(folder) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            logging::make_dir(folder)?;
            std::fs::symlink_metadata(folder)?
        }
        Err(err) => return Err(err),
    };
    check_folder(folder, &meta, crate::shellint::effective_uid())
}

fn check_folder(folder: &Path, meta: &std::fs::Metadata, uid: u32) -> io::Result<bool> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let refuse = |problem: FolderError| Err(io::Error::other(problem));
    if meta.file_type().is_symlink() {
        return refuse(FolderError::Link);
    }
    if !meta.is_dir() {
        return refuse(FolderError::NotFolder);
    }
    if meta.uid() != uid {
        return refuse(FolderError::NotOwned);
    }
    if meta.mode() & 0o077 == 0 {
        return Ok(false);
    }
    match std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)) {
        Ok(()) => Ok(true),
        Err(_) if meta.mode() & 0o022 == 0 => Ok(false),
        Err(_) => refuse(FolderError::Open),
    }
}

/// The folder problem behind an error of `prepare_folder` or `create_file`, if it is one.
pub fn folder_error(err: &io::Error) -> Option<FolderError> {
    err.get_ref()?.downcast_ref::<FolderError>().copied()
}

/// Creates the folder (see `prepare_folder`) and a new file in it. An existing file
/// is never opened, a symbolic link in its place is not followed: the name gets a number
/// (`-2`, `-3`, ...) instead. The file has mode 0600.
pub fn create_file(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    prepare_folder(folder)?;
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
        // `create_new` already refuses any existing name, links included; `O_NOFOLLOW`
        // says the same once more, independently of how the flags are combined.
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(logging::NO_FOLLOW)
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

/// Writes `text` (and a final line break if `trailing_newline`) into a new file `name` in
/// `folder` (see `create_file`) and syncs it; a file that could not be written completely is
/// removed again. The end of the process waits for it ([`wait_for_writers`]): run in the
/// background, it is never cut off halfway by a quit and left looking like a finished file.
pub fn write_new_file(
    folder: &Path,
    name: &str,
    text: &str,
    trailing_newline: bool,
) -> io::Result<PathBuf> {
    let _running = Running::new();
    let (mut file, path) = create_file(folder, name)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| {
            if trailing_newline {
                file.write_all(b"\n")
            } else {
                Ok(())
            }
        })
        .and_then(|()| file.sync_all());
    if let Err(err) = written {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(err);
    }
    Ok(path)
}

/// Most folder entries one clean-up looks at (a folder with more is cleaned in later runs).
const MAX_SWEEP_ENTRIES: usize = 100_000;

/// Whether `name` is one Patina gives its recordings: `<label>-<YYYYmmdd-HHMMSS>.log`,
/// possibly with `-<number>` before `.log` (see `file_name` and `create_file`).
pub fn is_recording_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".log").filter(|stem| stem.is_ascii()) else {
        return false;
    };
    let stem = match stem.rsplit_once('-') {
        Some((head, number))
            if (1..=3).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => stem,
    };
    // `-YYYYmmdd-HHMMSS`
    const STAMP: usize = 16;
    if stem.len() <= STAMP {
        return false;
    }
    let (label, stamp) = stem.split_at(stem.len() - STAMP);
    let stamp = stamp.as_bytes();
    let digits = |range: std::ops::Range<usize>| stamp[range].iter().all(u8::is_ascii_digit);
    stamp[0] == b'-'
        && stamp[9] == b'-'
        && digits(1..9)
        && digits(10..16)
        && label.len() <= MAX_LABEL
        && !label.starts_with(['.', '-'])
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// When old recordings are cleaned up (`recording.keep_days`): when Patina starts, then once a
/// day (by the wall clock too, see `clock::period_passed`: a laptop that sleeps at night cleans
/// up once a calendar day, not once per day awake). A changed number of days counts only once
/// it has stayed the same for [`SweepPlan::SETTLE`] while the settings are closed: the stepper
/// in the settings walks through every value on the way (Off → 1 → 2 → … → 30), and a sweep at
/// "1 day" would delete what the user wanted to keep for 30.
#[derive(Debug, Default)]
pub struct SweepPlan {
    /// The last sweep: when (by the monotonic clock and by the wall clock, Unix seconds), and
    /// with which number of days.
    last: Option<(Instant, u64, u32)>,
    /// A number of days other than the last sweep's, and since when it holds.
    changed: Option<(Instant, u32)>,
}

impl SweepPlan {
    /// How often old recordings are cleaned up.
    pub const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
    /// How long a changed number of days must hold before it is used.
    pub const SETTLE: Duration = Duration::from_secs(30);

    /// Whether to clean up now with `days` (and then notes the sweep). `editing`: the settings
    /// are open, so a changed value may still be on its way somewhere else.
    pub fn due(&mut self, days: u32, now: Instant, editing: bool) -> bool {
        self.due_at(days, now, crate::clock::now_secs(), editing)
    }

    /// [`SweepPlan::due`] with `now_secs` the wall-clock time now.
    fn due_at(&mut self, days: u32, now: Instant, now_secs: u64, editing: bool) -> bool {
        let Some((at, at_secs, swept)) = self.last else {
            self.last = Some((now, now_secs, days));
            return true;
        };
        if days == swept {
            self.changed = None;
            let awake = now.saturating_duration_since(at);
            if !crate::clock::period_passed(Self::EVERY, awake, at_secs, now_secs) {
                return false;
            }
        } else {
            let since = match self.changed {
                Some((since, value)) if value == days => since,
                _ => {
                    self.changed = Some((now, days));
                    now
                }
            };
            if editing || now.saturating_duration_since(since) < Self::SETTLE {
                return false;
            }
            self.changed = None;
        }
        self.last = Some((now, now_secs, days));
        true
    }

    /// A changed number of days waits to be used (the housekeeping tick checks it).
    pub fn waiting(&self) -> bool {
        self.changed.is_some()
    }

    /// When the last sweep was.
    #[cfg(test)]
    pub fn last_at(&self) -> Option<Instant> {
        self.last.map(|(at, _, _)| at)
    }
}

/// Deletes the recordings in `folder` that were last written more than `keep_days` days
/// before `now`; returns how many. Only regular files with a recording's name (see
/// `is_recording_name`) that start with an evidence log's first line (or are empty) are
/// touched, never a link, a folder or another file, and never one of `skip` (recordings that
/// run). The folder must be a real folder of this user that
/// others cannot write to; a missing one has nothing to clean. `keep_days` 0: nothing.
pub fn sweep(
    folder: &Path,
    keep_days: u32,
    now: std::time::SystemTime,
    skip: &[PathBuf],
) -> io::Result<usize> {
    use std::os::unix::fs::MetadataExt;
    if keep_days == 0 {
        return Ok(0);
    }
    let meta = match std::fs::symlink_metadata(folder) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    };
    if meta.file_type().is_symlink() {
        return Err(io::Error::other(FolderError::Link));
    }
    if !meta.is_dir() {
        return Err(io::Error::other(FolderError::NotFolder));
    }
    if meta.uid() != crate::shellint::effective_uid() {
        return Err(io::Error::other(FolderError::NotOwned));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(FolderError::Open));
    }
    let Some(cutoff) = now.checked_sub(Duration::from_secs(u64::from(keep_days) * 86_400)) else {
        return Ok(0);
    };
    let mut deleted = 0;
    for entry in std::fs::read_dir(folder)?.take(MAX_SWEEP_ENTRIES) {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if !name.to_str().is_some_and(is_recording_name) {
            continue;
        }
        let path = entry.path();
        if skip.contains(&path) {
            continue;
        }
        // `DirEntry::metadata` does not follow a symbolic link.
        let Ok(meta) = entry.metadata() else { continue };
        let old = meta.modified().is_ok_and(|modified| modified < cutoff);
        if meta.file_type().is_file()
            && old
            && starts_like_a_log(&path)
            && std::fs::remove_file(&path).is_ok()
        {
            deleted += 1;
        }
    }
    Ok(deleted)
}

/// Whether the file at `path` starts with an evidence log's first line (or an older log's), or
/// is empty (a log whose header could not be written; nothing is lost), so the clean-up never
/// deletes another file that only has a log's name. No link is followed, and at most a line
/// is read.
fn starts_like_a_log(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = crate::modules::case::evidence::store::open_log(path) else {
        return false;
    };
    let mut head = Vec::with_capacity(64);
    if file.take(64).read_to_end(&mut head).is_err() {
        return false;
    }
    let first = head.split(|&byte| byte == b'\n').next().unwrap_or_default();
    let first = first.strip_suffix(b"\r").unwrap_or(first);
    head.is_empty() || first == format::MAGIC.as_bytes() || first == format::LEGACY_MAGIC.as_bytes()
}

// ---------------------------------------------------------------------------
// The recording: slot (reader side) and writer thread
// ---------------------------------------------------------------------------

enum Msg {
    /// Output bytes, read at this time (milliseconds since the epoch).
    Data(Vec<u8>, Millis),
    /// A shell-integration mark at this place in the stream, with the command as read from the
    /// screen (for `C`).
    Mark(Mark, Option<Typed>, Millis),
    /// Who and where changed (the GUI's view).
    Context(Context, Millis),
    /// A note the GUI adds (a runbook step was sent, see `runbooks_app.rs`).
    Note(String, Millis),
    Stop,
}

/// Where a recording goes: a file, or memory in tests.
pub trait Output: Write + Send {
    /// Makes what was written durable; called once at the end.
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Output for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

/// The number of writer threads (and background file writes) that have not finished their file
/// yet; Patina waits for them before the process ends (see [`wait_for_writers`]).
static WRITERS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Counts one writer thread (or a file written in the background, see [`write_new_file`])
/// while it lives.
pub(crate) struct Running(());

impl Running {
    pub(crate) fn new() -> Self {
        *WRITERS
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) += 1;
        Running(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut count = WRITERS
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *count = count.saturating_sub(1);
        WRITERS.1.notify_all();
    }
}

/// Waits until every writer thread has finished its file (they have been told to stop),
/// at most `timeout`; `true` if none is left. Called when Patina ends, so that a slow disk
/// does not cost the last lines of a recording.
pub fn wait_for_writers(timeout: Duration) -> bool {
    let count = WRITERS
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (count, _) = WRITERS
        .1
        .wait_timeout_while(count, timeout, |count| *count > 0)
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *count == 0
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
/// thread) and the pane. Without a recording and a capture `feed` costs two atomic loads.
pub struct Slot {
    active: AtomicBool,
    feed: Mutex<Option<Feed>>,
    /// Asks the GUI to look at the pane (a recording failed).
    wake: Box<dyn Fn() + Send + Sync>,
    /// The output capture of the broadcast comparison (see `capture.rs`): fed with the same
    /// bytes, with or without a recording.
    pub capture: crate::capture::Tap,
}

impl Slot {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            active: AtomicBool::new(false),
            feed: Mutex::new(None),
            wake: Box::new(wake),
            capture: crate::capture::Tap::default(),
        })
    }

    /// The bytes the PTY delivered, in order. Called by the reader for every read.
    pub fn feed(&self, bytes: &[u8]) {
        self.capture.feed(bytes);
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
        let message = Msg::Data(bytes.to_vec(), crate::clock::now_millis());
        if feed.tx.send(message).is_err() {
            *guard = None;
            self.active.store(false, Ordering::Release);
        }
    }

    /// Whether a recording takes what the slot gets (one atomic load).
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Hands a message to the running recording, if there is one; never blocks for long.
    fn send(&self, message: impl FnOnce() -> Msg) {
        if !self.is_active() {
            return;
        }
        let Ok(mut guard) = self.feed.lock() else {
            return;
        };
        let Some(feed) = guard.as_ref() else {
            return;
        };
        if feed.tx.send(message()).is_err() {
            *guard = None;
            self.active.store(false, Ordering::Release);
        }
    }

    /// A shell-integration mark the reader found, right after the bytes up to it were fed;
    /// `typed`: the command as read from the screen (for `C`). Without a recording it costs
    /// one atomic load.
    pub fn mark(&self, mark: Mark, typed: Option<Typed>) {
        self.send(|| Msg::Mark(mark, typed, crate::clock::now_millis()));
    }

    /// Who and where changed (the pane was renamed, the prompt shows another host).
    pub fn context(&self, context: Context) {
        self.send(|| Msg::Context(context, crate::clock::now_millis()));
    }

    /// A note for the reader of the log (one line, see `Framer::note`).
    pub fn note(&self, text: String) {
        self.send(|| Msg::Note(text, crate::clock::now_millis()));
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

/// Starts writing to `out`: the writer thread gets the header first (its context is where
/// the records start from). `alt_screen`: a full-screen program has the screen right now (the
/// first record is its note).
pub fn start(
    slot: &Arc<Slot>,
    out: Box<dyn Output>,
    header: Header,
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
        // Open before the writer exists: a writer that fails at once (on the header) closes
        // the feed after this and is never undone by it.
        slot.active.store(true, Ordering::Release);
    }
    let writer_slot = slot.clone();
    let writer_shared = shared.clone();
    let running = Running::new();
    let join = std::thread::Builder::new()
        .name("patina-recorder".into())
        .spawn(move || {
            let _running = running;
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
    Ok(Recording {
        slot: slot.clone(),
        shared,
        join: Some(join),
    })
}

/// The kind of an I/O error, without a path or other details.
pub fn reason_of(err: &io::Error) -> String {
    if let Some(problem) = folder_error(err) {
        return problem.reason().to_owned();
    }
    match err.kind() {
        io::ErrorKind::StorageFull => "the disk is full".to_owned(),
        io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        io::ErrorKind::QuotaExceeded => "the quota is used up".to_owned(),
        kind => kind.to_string(),
    }
}

/// The writer thread: header, then the records of every message (see `evidence::framer`), then
/// the end. Each burst of output is handed to the kernel as soon as it has been taken (one
/// `write` for all messages that wait), so even a Patina that is killed loses only what it had
/// not taken yet; the end is synced to the disk.
fn write_loop(
    rx: mpsc::Receiver<Msg>,
    out: Box<dyn Output>,
    header: &Header,
    alt_screen: bool,
    shared: &Shared,
) -> io::Result<()> {
    let mut out = io::BufWriter::with_capacity(32 * 1024, out);
    out.write_all(format::header_text(header).as_bytes())?;
    out.flush()?;
    let started = header.started.unwrap_or_else(crate::clock::now_millis);
    let mut framer = Framer::new(header.context(), alt_screen, started);
    let mut records = Vec::new();
    let mut text = String::new();
    let mut take = |out: &mut io::BufWriter<Box<dyn Output>>, message: Msg| -> io::Result<bool> {
        match message {
            Msg::Data(bytes, at) => {
                shared.pending.fetch_sub(bytes.len(), Ordering::AcqRel);
                framer.data(&bytes, at, &mut records);
            }
            Msg::Mark(mark, typed, at) => framer.mark(mark, typed, at, &mut records),
            Msg::Context(context, at) => framer.context(context, at, &mut records),
            Msg::Note(text, at) => framer.note(&text, at, &mut records),
            Msg::Stop => return Ok(false),
        }
        write_records(out, &mut records, &mut text)?;
        Ok(true)
    };
    let mut ended = false;
    while !ended {
        match rx.recv() {
            Ok(message) => {
                if !take(&mut out, message)? {
                    break;
                }
            }
            Err(_) => break,
        }
        loop {
            match rx.try_recv() {
                Ok(message) => {
                    if !take(&mut out, message)? {
                        ended = true;
                        break;
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        out.flush()?;
    }
    let now = crate::clock::now_millis();
    framer.finish(now, shared.reason().as_deref(), &mut records);
    write_records(&mut out, &mut records, &mut text)?;
    out.write_all(format::footer_text(now).as_bytes())?;
    out.flush()?;
    out.get_mut().sync()
}

/// The values of the unlocked vault in a record replaced before it is written (see
/// `secrets::mask`). A line longer than [`MAX_LINE`] goes on in `More` records: a value cut
/// by that is hidden in both pieces. `before_more` says that the next record is one.
fn without_vault_values(record: &mut Record, before_more: bool) {
    // A piece the recorder cut ends close to the limit (the framer may have dropped a prompt).
    let cut = |text: &String| before_more || text.len() + 512 >= MAX_LINE;
    match record {
        Record::Command { text, .. } | Record::Note { text, .. } => {
            crate::modules::secrets::vault::mask::redact_in_place(text);
        }
        Record::Output { text, .. } => {
            let before = cut(text);
            crate::modules::secrets::vault::mask::redact_piece_in_place(text, false, before);
        }
        Record::More { text, .. } => {
            let before = cut(text);
            crate::modules::secrets::vault::mask::redact_piece_in_place(text, true, before);
        }
        Record::Context { value, .. } => {
            crate::modules::secrets::vault::mask::redact_in_place(value);
        }
        Record::End { .. } => {}
    }
}

/// Writes the records waiting in `records` (and empties it); `text` is a reused buffer.
fn write_records(
    out: &mut impl Write,
    records: &mut Vec<Record>,
    text: &mut String,
) -> io::Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    let mut pieces = records.drain(..).peekable();
    while let Some(mut record) = pieces.next() {
        let before_more = matches!(pieces.peek(), Some(Record::More { .. }));
        without_vault_values(&mut record, before_more);
        format::write_record(&record, text);
    }
    out.write_all(text.as_bytes())?;
    text.clear();
    Ok(())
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

    #[test]
    fn a_changed_number_of_days_counts_only_once_it_has_settled() {
        let start = Instant::now();
        let mut plan = SweepPlan::default();
        // At start: at once, with the configured value.
        assert!(plan.due(0, start, false));
        assert!(!plan.due(0, start + Duration::from_secs(60), false));
        // The stepper walks Off → 1 → 2 → 3 → 7 → 14 → 30 within a few seconds: no step sweeps.
        for (n, days) in [1, 2, 3, 7, 14, 30].into_iter().enumerate() {
            let at = start + Duration::from_secs(n as u64);
            assert!(!plan.due(days, at, true), "{days}");
            assert!(plan.waiting());
        }
        // Still open, long after: nothing.
        let later = start + Duration::from_secs(600);
        assert!(!plan.due(30, later, true));
        // Closed, but 30 has held for long enough already: now, once.
        assert!(plan.due(30, later, false));
        assert!(!plan.waiting());
        assert!(!plan.due(30, later + Duration::from_secs(1), false));
        // A value changed while the settings are closed (a hand edit) waits too.
        assert!(!plan.due(1, later + Duration::from_secs(2), false));
        assert!(!plan.due(1, later + Duration::from_secs(31), false));
        assert!(plan.due(1, later + Duration::from_secs(32), false));
        // Changed back before it settled: the old value keeps its daily rhythm.
        let at = later + Duration::from_secs(40);
        assert!(!plan.due(7, at, false));
        assert!(!plan.due(1, at + SweepPlan::SETTLE, false));
        assert!(!plan.waiting());
        assert!(plan.due(1, later + Duration::from_secs(32) + SweepPlan::EVERY, false));
    }

    #[test]
    fn old_recordings_are_cleaned_up_once_a_calendar_day_also_when_the_computer_slept() {
        let start = Instant::now();
        let secs = 1_800_000_000;
        let day = SweepPlan::EVERY.as_secs();
        let mut plan = SweepPlan::default();
        assert!(plan.due_at(7, start, secs, false));
        // An hour awake, the rest of the day asleep (the monotonic clock stopped): due.
        let hour = start + Duration::from_secs(3600);
        assert!(!plan.due_at(7, hour, secs + day - 1, false));
        assert!(plan.due_at(7, hour, secs + day, false));
        assert!(!plan.due_at(7, hour, secs + day + 60, false), "once");
        // The clock set back: a day awake still counts.
        let awake_day = hour + SweepPlan::EVERY;
        assert!(!plan.due_at(7, awake_day - Duration::from_secs(1), secs, false));
        assert!(plan.due_at(7, awake_day, secs, false));
        // A changed number of days still waits until it has settled, whatever the wall clock.
        let later = awake_day + Duration::from_secs(1);
        assert!(!plan.due_at(1, later, secs + 10 * day, false));
        assert!(plan.due_at(1, later + SweepPlan::SETTLE, secs + 10 * day, false));
    }

    fn strip(bytes: &[u8]) -> String {
        strip_all(&[bytes])
    }

    #[test]
    fn the_unfinished_line_tells_whether_a_prompt_waits() {
        let pending = |bytes: &[u8]| {
            let mut stripper = Stripper::new(false);
            stripper.feed(bytes, &mut String::new());
            stripper.pending_is_blank()
        };
        assert!(pending(b""));
        assert!(pending(b"uptime\r\n"));
        assert!(!pending(b"out\r\n\x1b[32m$\x1b[0m "));
        assert!(pending(b"out\r\n   "));
        // A carriage return at the end: the line is about to be written over.
        assert!(pending(b"50%\r"));
        assert!(!pending(b"50%\r$ "));
        // Inside a full-screen program nothing is pending.
        assert!(pending(b"\x1b[?1049htop"));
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
    fn a_huge_string_is_swallowed_to_its_end_like_on_the_screen() {
        // An image (sixel, a DCS string of hundreds of KiB) shows nothing of its payload as
        // text on the screen, so the log gets nothing of it either, in one chunk or many.
        let mut image = b"a\x1bPq".to_vec();
        while image.len() < 300 * 1024 {
            image.extend_from_slice(b"#0;2;0;0;0~~@@-");
        }
        image.extend_from_slice(b"\x1b\\b\n");
        assert_eq!(strip(&image), "ab\n");
        let mut stripper = Stripper::new(false);
        let mut out = String::new();
        for chunk in image.chunks(4096) {
            stripper.feed(chunk, &mut out);
        }
        assert_eq!(out, "ab\n");
        // Clipboard data (OSC 52, ignored by the terminal) ended by BEL, and an APC string.
        let mut clip = b"a\x1b]52;c;".to_vec();
        clip.extend(std::iter::repeat_n(b'Q', 200 * 1024));
        clip.extend_from_slice(b"\x07b\n");
        assert_eq!(strip(&clip), "ab\n");
        let mut apc = b"a\x1b_".to_vec();
        apc.extend(std::iter::repeat_n(b'x', 100 * 1024));
        apc.extend_from_slice(b"\x18b\n");
        assert_eq!(strip(&apc), "ab\n");
        // A lost terminator: the next sequence ends the string, as in the terminal.
        let mut lost = b"a\x1b]0;".to_vec();
        lost.extend(std::iter::repeat_n(b'x', 100 * 1024));
        lost.extend_from_slice(b"\x1b[0mb\n");
        assert_eq!(strip(&lost), "ab\n");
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

    fn scratch(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(tag)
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
        // 2024-01-02 03:04:05 UTC
        let at = 1_704_164_645;
        assert_eq!(
            stamped_name("deploy@web01", Some("scrollback"), "txt", at),
            "deploy_web01-scrollback-20240102-030405.txt"
        );
        assert_eq!(
            stamped_name("", Some("output"), "txt", at),
            "pane-output-20240102-030405.txt"
        );
        for kind in ["scrollback", "output"] {
            assert!(!is_recording_name(&stamped_name(
                "x",
                Some(kind),
                "txt",
                at
            )));
        }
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
    fn the_folder_must_be_a_real_private_folder_of_the_user() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let base = scratch("folder-checks");
        // Missing: created private.
        let fresh = base.join("new");
        assert!(!prepare_folder(&fresh).unwrap());
        assert_eq!(mode(&fresh), 0o700);
        // Ours but open to others: made private, and the caller is told.
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(prepare_folder(&open).unwrap());
        assert_eq!(mode(&open), 0o700);
        assert!(!prepare_folder(&open).unwrap(), "only once");
        // A symbolic link to a folder is refused (also through `create_file`), nothing is created at its target.
        let target = base.join("target");
        std::fs::create_dir(&target).unwrap();
        let link = base.join("link");
        symlink(&target, &link).unwrap();
        let err = prepare_folder(&link).unwrap_err();
        assert_eq!(folder_error(&err), Some(FolderError::Link));
        assert_eq!(reason_of(&err), "the recording folder is a symbolic link");
        let err = create_file(&link, "a-1.log").unwrap_err();
        assert_eq!(folder_error(&err), Some(FolderError::Link));
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        // A dangling link is not followed either (nothing is created where it points).
        let dangling = base.join("dangling");
        symlink(base.join("nowhere"), &dangling).unwrap();
        assert_eq!(
            folder_error(&prepare_folder(&dangling).unwrap_err()),
            Some(FolderError::Link)
        );
        assert!(!base.join("nowhere").exists());
        // A file in its place.
        let file = base.join("file");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(
            folder_error(&prepare_folder(&file).unwrap_err()),
            Some(FolderError::NotFolder)
        );
        // Another owner (simulated with another uid) is refused and nothing is changed.
        let meta = std::fs::symlink_metadata(&open).unwrap();
        let other = crate::shellint::effective_uid().wrapping_add(1);
        let err = check_folder(&open, &meta, other).unwrap_err();
        assert_eq!(folder_error(&err), Some(FolderError::NotOwned));
        // Other I/O errors carry no folder problem.
        assert_eq!(
            folder_error(&io::Error::from(io::ErrorKind::StorageFull)),
            None
        );
    }

    #[test]
    fn recording_names_are_recognised_and_nothing_else() {
        assert!(is_recording_name("web-01-20261223-042640.log"));
        assert!(is_recording_name("pane-20261223-042640-2.log"));
        assert!(is_recording_name("a.b_c-d-20261223-042640-100.log"));
        assert!(is_recording_name(&file_name("user@host:22", 1_798_000_000)));
        assert!(is_recording_name(&file_name("", 0)));
        for name in [
            "notes.log",
            "web-01-20261223-042640.txt",
            "web-01-20261223-042640.log.bak",
            "-20261223-042640.log",
            ".hidden-20261223-042640.log",
            "-rf-20261223-042640.log",
            "web 01-20261223-042640.log",
            "web-2026122x-042640.log",
            "web-20261223_042640.log",
            "web-20261223-042640-1234.log",
            "wéb-20261223-042640.log",
            "patina.log",
            "",
        ] {
            assert!(!is_recording_name(name), "{name}");
        }
        let long = format!("{}-20261223-042640.log", "x".repeat(MAX_LABEL + 1));
        assert!(!is_recording_name(&long));
    }

    #[test]
    fn the_clean_up_deletes_only_old_recordings_of_patina() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::time::SystemTime;
        let base = scratch("sweep");
        let folder = base.join("logs");
        prepare_folder(&folder).unwrap();
        let now = SystemTime::now();
        let days_ago = |days: u64| now - Duration::from_secs(days * 86_400 + 60);
        let log_start = format!("{}\n", format::MAGIC);
        let make_with = |name: &str, text: &str, age: SystemTime| {
            let path = folder.join(name);
            std::fs::write(&path, text).unwrap();
            File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(age)
                .unwrap();
            path
        };
        let make = |name: &str, age: SystemTime| make_with(name, &log_start, age);
        let old = make("web-20240101-000000.log", days_ago(40));
        let old_numbered = make("web-20240101-000000-2.log", days_ago(40));
        let legacy = make_with(
            "build-20240101-000000.log",
            &format!("{}\n# Pane: build\n", format::LEGACY_MAGIC),
            days_ago(40),
        );
        let young = make("web-20261201-000000.log", days_ago(3));
        let foreign = make("notes.log", days_ago(400));
        let running = make("db-20240101-000000.log", days_ago(40));
        // Another program's file with a log's name (`backup-$(date +%Y%m%d-%H%M%S).log`) and
        // one that only starts like a log stay; an empty one (nothing to lose) goes.
        let script = make_with("backup-20240101-000000.log", "rsync done\n", days_ago(400));
        let empty = make_with("empty-20240101-000000.log", "", days_ago(400));
        let longer = make_with(
            "longer-20240101-000000.log",
            &format!("{}0\n", format::MAGIC),
            days_ago(400),
        );
        // An old link with a recording's name: the link may go, its target never.
        let precious = base.join("precious-20240101-000000.log");
        std::fs::write(&precious, "keep").unwrap();
        File::options()
            .write(true)
            .open(&precious)
            .unwrap()
            .set_modified(days_ago(400))
            .unwrap();
        let link = folder.join("link-20240101-000000.log");
        symlink(&precious, &link).unwrap();
        // A folder with a recording's name stays.
        let sub = folder.join("sub-20240101-000000.log");
        std::fs::create_dir(&sub).unwrap();
        // Off: nothing happens.
        assert_eq!(sweep(&folder, 0, now, &[]).unwrap(), 0);
        assert!(old.exists());
        let deleted = sweep(&folder, 30, now, std::slice::from_ref(&running)).unwrap();
        assert_eq!(deleted, 4);
        assert!(!old.exists() && !old_numbered.exists() && !legacy.exists() && !empty.exists());
        assert!(young.exists() && foreign.exists() && running.exists() && sub.is_dir());
        assert!(script.exists() && longer.exists());
        assert!(
            std::fs::symlink_metadata(&link).is_ok(),
            "links are left alone"
        );
        assert_eq!(std::fs::read_to_string(&precious).unwrap(), "keep");
        // A missing folder has nothing to clean; a link as the folder, or one others can write to, is refused.
        assert_eq!(sweep(&base.join("missing"), 30, now, &[]).unwrap(), 0);
        let folder_link = base.join("folder-link");
        symlink(&folder, &folder_link).unwrap();
        let err = sweep(&folder_link, 1, now, &[]).unwrap_err();
        assert_eq!(folder_error(&err), Some(FolderError::Link));
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777)).unwrap();
        let err = sweep(&folder, 1, now, &[]).unwrap_err();
        assert_eq!(folder_error(&err), Some(FolderError::Open));
        assert!(young.exists());
        // A day count beyond the clock does not panic.
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            sweep(&folder, u32::MAX, SystemTime::UNIX_EPOCH, &[]).unwrap(),
            0
        );
    }

    // ---- the writer ----

    /// A writer into memory that tests can look into.
    #[derive(Clone, Default)]
    struct Memory(Arc<Mutex<Vec<u8>>>);

    impl Output for Memory {}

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

    /// The records of a log without their stamps (header and footer lines left out).
    fn records_of(text: &str) -> Vec<String> {
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| line.get(25..).unwrap_or(line).to_owned())
            .collect()
    }

    fn blank() -> Header {
        Header::default()
    }

    #[test]
    fn the_capture_gets_the_bytes_with_and_without_a_recording() {
        let (slot, _) = no_wake();
        let now = std::time::Instant::now();
        // Without a recording.
        slot.capture.arm(1, 1024, now);
        feed(&slot, b"\x1b[1mup\x1b[0m\r\n");
        assert_eq!(slot.capture.take(1).unwrap().bytes, b"\x1b[1mup\x1b[0m\r\n");
        // With one: both get the same bytes.
        let sink = Memory::default();
        let recording = start(&slot, Box::new(sink.clone()), blank(), false).unwrap();
        slot.capture.arm(2, 1024, now);
        feed(&slot, b"load 0.1\r\n");
        assert_eq!(slot.capture.take(2).unwrap().bytes, b"load 0.1\r\n");
        assert_eq!(recording.stop(), None);
        assert_eq!(records_of(&sink.text()), ["| load 0.1"]);
        // Unarmed it keeps nothing.
        feed(&slot, b"later");
        assert_eq!(slot.capture.take(2), None);
    }

    #[test]
    fn values_of_the_unlocked_vault_are_replaced_before_records_are_written() {
        crate::modules::secrets::vault::mask::tests::publish_values(&["Pl4ntain-77", "ab"]);
        let mut records = vec![
            Record::Command {
                at: 1,
                text: "mysql -pPl4ntain-77".into(),
            },
            Record::Output {
                at: 2,
                text: "echo Pl4ntain-77 ab".into(),
            },
            Record::Context {
                at: 3,
                key: format::ContextKey::User,
                value: "Pl4ntain-77".into(),
            },
        ];
        let mut out = Vec::new();
        let mut text = String::new();
        write_records(&mut out, &mut records, &mut text).unwrap();
        crate::modules::secrets::vault::mask::publish(None);
        let written = String::from_utf8(out).unwrap();
        assert!(!written.contains("Pl4ntain"), "{written}");
        assert_eq!(
            records_of(&written),
            [
                "$ mysql -p[SECRET]",
                "| echo [SECRET] ab",
                "@ user [SECRET]"
            ]
        );
    }

    #[test]
    fn a_value_cut_by_a_long_line_is_hidden_in_both_records() {
        crate::modules::secrets::vault::mask::tests::publish_values(&["Pl4ntain-77"]);
        let value = "Pl4ntain-77";
        for at in 1..value.len() {
            let mut records = vec![
                Record::Output {
                    at: 1,
                    text: format!("{}{}", "x".repeat(MAX_LINE - at), &value[..at]),
                },
                Record::More {
                    at: 2,
                    text: format!("{} tail", &value[at..]),
                },
            ];
            let mut out = Vec::new();
            let mut text = String::new();
            write_records(&mut out, &mut records, &mut text).unwrap();
            let written = String::from_utf8(out).unwrap();
            let lines = records_of(&written);
            assert_eq!(lines.len(), 2, "{at}");
            assert!(
                lines[0].ends_with("[SECRET]") && !lines[0].contains("Pl4"),
                "{at}"
            );
            assert_eq!(lines[1], "+ [SECRET] tail", "{at}");
        }
        // The first record alone (its `More` comes in a later batch): cut by its length.
        let mut records = vec![Record::Output {
            at: 1,
            text: format!("{}Pl4nta", "x".repeat(MAX_LINE - 6)),
        }];
        let mut out = Vec::new();
        write_records(&mut out, &mut records, &mut String::new()).unwrap();
        assert!(!String::from_utf8(out).unwrap().contains("Pl4n"));
        crate::modules::secrets::vault::mask::publish(None);
    }

    #[test]
    fn a_recording_has_header_records_and_footer() {
        let (slot, _) = no_wake();
        let sink = Memory::default();
        let header = Header {
            started: Some(0),
            pane: Some("p".into()),
            ..Header::default()
        };
        let recording = start(&slot, Box::new(sink.clone()), header, false).unwrap();
        feed(&slot, b"\x1b[32mhello\x1b[0m\r\nwor");
        feed(&slot, b"ld");
        assert_eq!(recording.stop(), None);
        let text = sink.text();
        assert!(
            text.starts_with(
                "# Patina evidence log 1\n# Started: 1970-01-01T00:00:00.000Z\n# Pane: p\n"
            ),
            "{text}"
        );
        // The unfinished last line is closed before the footer; every record has a UTC stamp.
        assert_eq!(records_of(&text), ["| hello", "| world"]);
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            assert!(
                line.len() > 25 && line.as_bytes()[23] == b'Z' && line.as_bytes()[10] == b'T',
                "{line}"
            );
        }
        assert!(
            text.lines().last().unwrap().starts_with("# Ended: 20"),
            "{text}"
        );
        // After the stop nothing more is taken.
        feed(&slot, b"late");
        assert!(!sink.text().contains("late"));
    }

    #[test]
    fn marks_and_context_reach_the_writer_in_stream_order() {
        let (slot, _) = no_wake();
        // Without a recording, marks and context cost nothing and go nowhere.
        slot.mark(Mark::PromptStart, None);
        slot.context(Context::default());
        let sink = Memory::default();
        let recording = start(&slot, Box::new(sink.clone()), blank(), false).unwrap();
        assert!(slot.is_active());
        slot.mark(Mark::PromptStart, None);
        feed(&slot, b"$ ");
        slot.mark(Mark::PromptEnd, None);
        feed(&slot, b"ls\r\n");
        slot.mark(
            Mark::OutputStart,
            Some(Typed {
                text: "ls".into(),
                certain: true,
            }),
        );
        feed(&slot, b"out-42\r\n");
        slot.mark(Mark::Finished(Some(0)), None);
        slot.context(Context {
            pane: Some("renamed".into()),
            ..Context::default()
        });
        assert_eq!(recording.stop(), None);
        let records = records_of(&sink.text());
        assert_eq!(records.len(), 4, "{records:?}");
        assert_eq!(records[..2], ["$ ls", "| out-42"]);
        assert!(records[2].starts_with("= 0 "), "{records:?}");
        assert_eq!(records[3], "@ pane renamed");
        assert!(!slot.is_active());
    }

    #[test]
    fn dropping_the_recording_finishes_the_file() {
        let (slot, _) = no_wake();
        let sink = Memory::default();
        let recording = start(&slot, Box::new(sink.clone()), blank(), false).unwrap();
        feed(&slot, b"line\n");
        drop(recording);
        let text = sink.text();
        assert_eq!(records_of(&text), ["| line"]);
        assert!(
            text.lines().last().unwrap().starts_with("# Ended: "),
            "{text}"
        );
    }

    /// A writer into memory that counts its flushes and syncs.
    #[derive(Clone, Default)]
    struct Counting {
        data: Memory,
        flushes: Arc<AtomicUsize>,
        syncs: Arc<AtomicUsize>,
    }

    impl Output for Counting {
        fn sync(&mut self) -> io::Result<()> {
            self.syncs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    impl Write for Counting {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.data.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn output_reaches_the_file_at_once_and_the_end_is_synced() {
        let (slot, _) = no_wake();
        let sink = Counting::default();
        let recording = start(&slot, Box::new(sink.clone()), blank(), false).unwrap();
        feed(&slot, b"first line\n");
        // Handed on without waiting for a timer or for the end of the recording.
        eventually("the line was written", || {
            records_of(&sink.data.text()) == ["| first line"]
        });
        assert_eq!(sink.syncs.load(Ordering::SeqCst), 0);
        recording.stop();
        assert!(sink.data.text().contains("# Ended: "));
        assert_eq!(sink.syncs.load(Ordering::SeqCst), 1);
        assert!(sink.flushes.load(Ordering::SeqCst) >= 2);
    }

    #[test]
    fn a_slow_disk_still_gets_the_last_bytes_before_patina_ends() {
        let (slot, _) = no_wake();
        let release = Arc::new(AtomicBool::new(false));
        let sink = Memory::default();
        struct SlowMemory(Arc<AtomicBool>, Memory);
        impl Output for SlowMemory {}
        impl Write for SlowMemory {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                while !self.0.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                self.1.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let recording = start(
            &slot,
            Box::new(SlowMemory(release.clone(), sink.clone())),
            blank(),
            false,
        )
        .unwrap();
        feed(&slot, b"the very last output\n");
        // The pane closes: `stop` waits a moment and gives up, the writer goes on alone.
        let releaser = {
            let release = release.clone();
            std::thread::spawn(move || {
                std::thread::sleep(STOP_WAIT + Duration::from_secs(1));
                release.store(true, Ordering::SeqCst);
            })
        };
        assert_eq!(recording.stop(), None);
        assert!(!sink.text().contains("the very last output"));
        // Before the process ends, the writers are waited for.
        wait_for_writers(Duration::from_secs(10));
        let text = sink.text();
        assert!(text.starts_with(format::MAGIC), "{text}");
        assert_eq!(records_of(&text), ["| the very last output"]);
        assert!(text.contains("# Ended: "), "{text}");
        releaser.join().unwrap();
    }

    #[test]
    fn only_one_recording_per_slot() {
        let (slot, _) = no_wake();
        let first = start(&slot, Box::new(Memory::default()), blank(), false).unwrap();
        assert!(start(&slot, Box::new(Memory::default()), blank(), false).is_err());
        drop(first);
        assert!(start(&slot, Box::new(Memory::default()), blank(), false).is_ok());
    }

    #[test]
    fn a_full_screen_program_at_the_start_is_marked() {
        let (slot, _) = no_wake();
        let sink = Memory::default();
        let recording = start(&slot, Box::new(sink.clone()), blank(), true).unwrap();
        feed(&slot, b"vim stuff");
        recording.stop();
        assert_eq!(
            records_of(&sink.text()),
            ["! full-screen program: output not recorded"]
        );
    }

    /// A writer that fails after a number of bytes.
    struct Failing(usize);

    impl Output for Failing {}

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

    /// Waits (up to 5 s) until the writer of `recording` has failed and woken the GUI. It marks
    /// the failure first and wakes the GUI after that, so the GUI always finds the failure:
    /// a test that only waits for the mark can look at the wakes too early.
    fn wait_for_failure(recording: &Recording, wakes: &AtomicUsize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(recording.failed() && wakes.load(Ordering::SeqCst) >= 1)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_failing_disk_ends_the_recording_without_a_crash_and_wakes_the_gui() {
        let (slot, wakes) = no_wake();
        let recording = start(&slot, Box::new(Failing(100)), blank(), false).unwrap();
        // Output that does not fit: the writer fails.
        for _ in 0..50 {
            feed(&slot, &[b'x'; 4000]);
            feed(&slot, b"\n");
        }
        wait_for_failure(&recording, &wakes);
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
        let recording = start(&slot, Box::new(Failing(0)), blank(), false).unwrap();
        wait_for_failure(&recording, &wakes);
        assert!(recording.failed());
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        // The feed stays closed: `start` opened it before the writer could fail.
        assert!(!slot.active.load(Ordering::SeqCst));
    }

    /// A writer that blocks until it is released and then fails (a stalled disk that fills up).
    struct StallThenFail(Arc<AtomicBool>);

    impl Output for StallThenFail {}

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
            blank(),
            false,
        )
        .unwrap();
        // `stop` gives up waiting for the blocked writer; a new recording starts at once.
        assert_eq!(first.stop(), None);
        let sink = Memory::default();
        let second_header = Header {
            pane: Some("second".into()),
            ..Header::default()
        };
        let second = start(&slot, Box::new(sink.clone()), second_header, false).unwrap();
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
        assert!(text.contains("# Pane: second\n"), "{text}");
        assert!(text.contains(" | still here\n"), "{text}");
        assert!(!text.contains("stopped early"), "{text}");
    }

    /// A writer that takes a long time for every write.
    struct Slow(Arc<AtomicBool>);

    impl Output for Slow {}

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
        let recording = start(&slot, Box::new(Slow(release.clone())), blank(), false).unwrap();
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
