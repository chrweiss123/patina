// SPDX-License-Identifier: GPL-3.0-or-later
//! User settings: data model plus a small, strict reader and writer for the
//! `config.toml` file.
//!
//! The file uses a subset of TOML: `version = 1`, the tables `[general]`,
//! `[appearance]`, `[terminal]` and `[keys]`, values that are strings, booleans,
//! integers or floats, and `#` comments. No external TOML crate is used.
//!
//! Reading never fails and never panics: a missing file means defaults, and
//! every missing or unusable value falls back to a default and produces one
//! user-facing notice. Writing is atomic (temp file + rename) with mode 600 in
//! a directory with mode 700.

// Parts of the data model are only consumed by the settings dialog (later work).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use iced::futures::channel::mpsc;
use iced::futures::Stream;
use iced::Subscription;

use crate::i18n::{fill, tr};

/// Schema version written to and expected in the file.
pub const SCHEMA_VERSION: i64 = 1;
pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 32.0;
pub const DEFAULT_FONT_SIZE: f32 = 14.0;
pub const MAX_SCROLLBACK_LINES: u32 = 100_000;
pub const DEFAULT_SCROLLBACK_LINES: u32 = 10_000;
/// Larger files are not read at all.
const MAX_FILE_BYTES: u64 = 1 << 20;
/// Limits that keep a hostile or broken file from blowing up memory or the notice bar.
const MAX_KEY_ENTRIES: usize = 256;
const MAX_TEXT_LEN: usize = 200;
const MAX_NOTICES: usize = 20;
/// How often the file is checked for outside changes.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub general: General,
    pub appearance: Appearance,
    pub terminal: Terminal,
    /// Action ID → chord such as `ctrl+shift+t`. Only user overrides are stored.
    pub keys: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct General {
    pub language: LanguageSetting,
    pub check_updates: bool,
    pub restore_session: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    pub scheme: SchemeSetting,
    /// `None`: the bundled monospace font.
    pub font_family: Option<String>,
    /// Also the zoom level; clamped to `MIN_FONT_SIZE..=MAX_FONT_SIZE`.
    pub font_size: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    pub cursor_shape: CursorShapeSetting,
    pub cursor_blink: bool,
    /// Clamped to `0..=MAX_SCROLLBACK_LINES`.
    pub scrollback_lines: u32,
    /// Also copy to the clipboard when selecting (the primary selection is always set).
    pub copy_on_select: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguageSetting {
    #[default]
    Auto,
    English,
    German,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SchemeSetting {
    #[default]
    PatinaDark,
    PatinaLight,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShapeSetting {
    #[default]
    Block,
    Beam,
    Underline,
}

impl Default for General {
    fn default() -> Self {
        Self { language: LanguageSetting::Auto, check_updates: true, restore_session: true }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self { scheme: SchemeSetting::PatinaDark, font_family: None, font_size: DEFAULT_FONT_SIZE }
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            cursor_shape: CursorShapeSetting::Block,
            cursor_blink: false,
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            copy_on_select: false,
        }
    }
}

impl Settings {
    /// Brings numeric values into their valid range (for values that come from the UI).
    pub fn clamped(mut self) -> Self {
        self.appearance.font_size = clamp_font_size(self.appearance.font_size);
        self.terminal.scrollback_lines = self.terminal.scrollback_lines.min(MAX_SCROLLBACK_LINES);
        self
    }
}

/// Limits a font size to the allowed range (NaN and infinity give the default).
pub fn clamp_font_size(size: f32) -> f32 {
    if size.is_finite() { size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE) } else { DEFAULT_FONT_SIZE }
}

/// Stable file identifiers of the enum settings.
macro_rules! id_enum {
    ($ty:ident { $($variant:ident => $id:literal),+ $(,)? }) => {
        impl $ty {
            #[cfg(test)]
            pub const ALL: &'static [$ty] = &[$($ty::$variant),+];

            /// The identifier used in the config file.
            pub fn id(self) -> &'static str {
                match self { $($ty::$variant => $id),+ }
            }

            pub fn from_id(id: &str) -> Option<Self> {
                match id.to_ascii_lowercase().as_str() {
                    $($id => Some($ty::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

id_enum!(LanguageSetting { Auto => "auto", English => "en", German => "de" });
id_enum!(SchemeSetting { PatinaDark => "patina-dark", PatinaLight => "patina-light", System => "system" });
id_enum!(CursorShapeSetting { Block => "block", Beam => "beam", Underline => "underline" });

// ---------------------------------------------------------------------------
// Result of reading
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadReport {
    pub settings: Settings,
    /// User-facing hints about problems in the file (already translated).
    pub notices: Vec<String>,
}

/// Outcome of re-reading the file while the program runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Reload {
    /// The file does not exist (any more): keep the current settings.
    Missing,
    /// The file cannot be used at all: keep the current settings and show the notice.
    Unusable(String),
    Loaded(LoadReport),
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// `$XDG_CONFIG_HOME/patina/config.toml`, default `~/.config/patina/config.toml`.
pub fn config_path() -> Option<PathBuf> {
    path_from(std::env::var("XDG_CONFIG_HOME").ok(), std::env::var("HOME").ok())
}

fn path_from(xdg_config_home: Option<String>, home: Option<String>) -> Option<PathBuf> {
    // Per the XDG spec, a relative XDG_CONFIG_HOME is invalid and ignored.
    let base = match xdg_config_home.filter(|dir| Path::new(dir).is_absolute()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(home.filter(|dir| !dir.is_empty())?).join(".config"),
    };
    Some(base.join("patina").join("config.toml"))
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Parses file content; invalid values fall back to the defaults.
#[cfg(test)]
pub fn parse(text: &str) -> LoadReport {
    parse_onto(text, &Settings::default()).report
}

/// Reads a config file. Never fails: problems become notices.
pub fn load_from(path: &Path) -> LoadReport {
    match reload_from(path, &Settings::default()) {
        Reload::Missing => LoadReport::default(),
        Reload::Unusable(notice) => LoadReport { settings: Settings::default(), notices: vec![notice] },
        Reload::Loaded(report) => report,
    }
}

/// Re-reads the file. Values that are present but invalid keep their value from
/// `current`, so a typo while editing does not reset a setting.
pub fn reload_from(path: &Path, current: &Settings) -> Reload {
    let bytes = match read_capped(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Reload::Missing,
        Err(err) => {
            return Reload::Unusable(tr("The config file could not be read: {error}").replace("{error}", &err.to_string()))
        }
        Ok(bytes) => bytes,
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Reload::Unusable(tr("The config file is too large and was ignored.").to_owned());
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Reload::Unusable(tr("The config file is not valid UTF-8 text and was ignored.").to_owned());
    };
    let parsed = parse_onto(&text, current);
    if parsed.syntax_errors > 0 && parsed.recognized == 0 {
        return Reload::Unusable(tr("The config file could not be understood; the settings stay as they are.").to_owned());
    }
    Reload::Loaded(parsed.report)
}

/// Identifies a state of the file (modification time and size) to detect outside changes.
pub type Stamp = (SystemTime, u64);

pub fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Emits a unit value every two seconds (the app then checks the file's stamp).
pub fn poll() -> Subscription<()> {
    Subscription::run(ticks)
}

fn ticks() -> impl Stream<Item = ()> {
    let (tx, rx) = mpsc::unbounded();
    // One idle thread; it ends once the subscription (the receiver) is gone.
    std::thread::spawn(move || loop {
        std::thread::sleep(POLL_INTERVAL);
        if tx.unbounded_send(()).is_err() {
            break;
        }
    });
    rx
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f32),
}

enum Line {
    Blank,
    Table(String),
    Pair(String, Value),
}

/// Parses one line; `None` if it is not valid in the supported subset.
fn parse_line(line: &str) -> Option<Line> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Some(Line::Blank);
    }
    if let Some(rest) = line.strip_prefix('[') {
        let (name, rest) = rest.split_once(']')?;
        let name = name.trim();
        if !is_bare_key(name) || !only_comment(rest) {
            return None;
        }
        return Some(Line::Table(name.to_owned()));
    }
    let (key, rest) = if line.starts_with(['"', '\'']) {
        parse_string(line)?
    } else {
        let end = line.find(|c: char| !is_bare_char(c)).unwrap_or(line.len());
        (line[..end].to_owned(), &line[end..])
    };
    if key.is_empty() {
        return None;
    }
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let (value, rest) = if rest.starts_with(['"', '\'']) {
        let (text, rest) = parse_string(rest)?;
        (Value::Str(text), rest)
    } else {
        let end = rest.find(|c: char| c.is_whitespace() || c == '#').unwrap_or(rest.len());
        (parse_scalar(&rest[..end])?, &rest[end..])
    };
    only_comment(rest).then_some(Line::Pair(key, value))
}

fn only_comment(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with('#')
}

fn is_bare_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_bare_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(is_bare_char)
}

fn parse_scalar(token: &str) -> Option<Value> {
    match token {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "" => return None,
        _ => {}
    }
    if !token.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')) {
        return None;
    }
    if token.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-')) {
        return token.parse().ok().map(Value::Int);
    }
    // Rejects `inf` and overflow; `NaN` cannot get here (letters are filtered above).
    token.parse::<f32>().ok().filter(|f| f.is_finite()).map(Value::Float)
}

/// Parses a `"basic"` or `'literal'` string at the start of `input`; returns the text and the rest.
fn parse_string(input: &str) -> Option<(String, &str)> {
    let mut chars = input.char_indices();
    let (_, quote) = chars.next()?;
    let mut out = String::new();
    while let Some((index, c)) = chars.next() {
        if c == quote {
            return Some((out, &input[index + c.len_utf8()..]));
        }
        if c.is_control() {
            return None;
        }
        if c != '\\' || quote == '\'' {
            out.push(c);
            continue;
        }
        let (_, escape) = chars.next()?;
        match escape {
            'b' => out.push('\u{8}'),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'f' => out.push('\u{c}'),
            'r' => out.push('\r'),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'u' => {
                let mut code = 0u32;
                for _ in 0..4 {
                    code = code * 16 + chars.next()?.1.to_digit(16)?;
                }
                out.push(char::from_u32(code)?);
            }
            _ => return None,
        }
    }
    None
}

struct Parsed {
    report: LoadReport,
    /// Lines that could not be understood at all.
    syntax_errors: usize,
    /// Known settings that were read from the file (valid or not).
    recognized: usize,
    /// Content a rewrite would silently drop: syntax errors, unknown sections and
    /// settings, duplicates, shortcuts over the limit, a newer schema version.
    /// (Invalid values of known settings do not count: the effective value is kept.)
    dropped: usize,
}

/// Where invalid values take their fallback from: `base`.
fn parse_onto(text: &str, base: &Settings) -> Parsed {
    let mut reader = Reader {
        out: Settings::default(),
        base,
        notices: Vec::new(),
        seen: HashSet::new(),
        syntax_errors: 0,
        recognized: 0,
        dropped: 0,
    };
    let mut section = String::new();
    // Unknown sections are reported once; their content is skipped.
    let mut skipping = false;
    for (index, line) in text.strip_prefix('\u{feff}').unwrap_or(text).lines().enumerate() {
        match parse_line(line) {
            None => {
                reader.syntax_errors += 1;
                reader.dropped += 1;
                let number = (index + 1).to_string();
                reader.notice(tr("Config file, line {line}: not understood and ignored.").replace("{line}", &number));
            }
            Some(Line::Blank) => {}
            Some(Line::Table(name)) => {
                skipping = !matches!(name.as_str(), "general" | "appearance" | "terminal" | "keys");
                if skipping {
                    reader.dropped += 1;
                    reader.notice(tr("Unknown section [{name}] ignored.").replace("{name}", &name));
                }
                section = name;
            }
            Some(Line::Pair(key, value)) => {
                if !skipping {
                    reader.pair(&section, &key, value);
                }
            }
        }
    }
    Parsed {
        report: LoadReport { settings: reader.out, notices: reader.notices },
        syntax_errors: reader.syntax_errors,
        recognized: reader.recognized,
        dropped: reader.dropped,
    }
}

struct Reader<'a> {
    out: Settings,
    base: &'a Settings,
    notices: Vec<String>,
    seen: HashSet<String>,
    syntax_errors: usize,
    recognized: usize,
    dropped: usize,
}

impl Reader<'_> {
    fn notice(&mut self, text: String) {
        if self.notices.len() < MAX_NOTICES && !self.notices.contains(&text) {
            self.notices.push(text);
        }
    }

    fn invalid(&mut self, name: &str) {
        self.notice(tr("Setting '{name}' has an invalid value and was ignored.").replace("{name}", name));
    }

    fn limited(&mut self, name: &str, limit: &str) {
        self.notice(
            tr("Setting '{name}' is out of range and was limited to {value}.")
                .replace("{name}", name)
                .replace("{value}", limit),
        );
    }

    fn pair(&mut self, section: &str, key: &str, value: Value) {
        let name = if section.is_empty() { key.to_owned() } else { format!("{section}.{key}") };
        if !self.seen.insert(name.clone()) {
            self.dropped += 1;
            self.notice(tr("Setting '{name}' appears more than once; the later one is ignored.").replace("{name}", &name));
            return;
        }
        if section == "keys" {
            return self.shortcut(key, &name, value);
        }
        let base = self.base;
        let known = match (section, key) {
            ("", "version") => {
                match value {
                    Value::Int(v) if v > SCHEMA_VERSION => {
                        self.dropped += 1;
                        self.notice(
                            tr("The config file is from a newer Patina (schema {version}); unknown settings are ignored.")
                                .replace("{version}", &v.to_string()),
                        )
                    }
                    Value::Int(v) if v >= 1 => {}
                    _ => self.invalid(&name),
                }
                true
            }
            ("general", "language") => {
                self.out.general.language = self.choice(&name, &value, LanguageSetting::from_id, base.general.language);
                true
            }
            ("general", "check_updates") => {
                self.out.general.check_updates = self.boolean(&name, &value, base.general.check_updates);
                true
            }
            ("general", "restore_session") => {
                self.out.general.restore_session = self.boolean(&name, &value, base.general.restore_session);
                true
            }
            ("appearance", "scheme") => {
                self.out.appearance.scheme = self.choice(&name, &value, SchemeSetting::from_id, base.appearance.scheme);
                true
            }
            ("appearance", "font_family") => {
                match &value {
                    Value::Str(family) if family.chars().count() <= MAX_TEXT_LEN && !family.chars().any(char::is_control) => {
                        let family = family.trim();
                        self.out.appearance.font_family = (!family.is_empty()).then(|| family.to_owned());
                    }
                    _ => {
                        self.invalid(&name);
                        self.out.appearance.font_family = base.appearance.font_family.clone();
                    }
                }
                true
            }
            ("appearance", "font_size") => {
                let number = match value {
                    Value::Float(f) => Some(f),
                    Value::Int(i) => Some(i as f32),
                    _ => None,
                };
                self.out.appearance.font_size = match number {
                    Some(size) => {
                        let clamped = clamp_font_size(size);
                        if clamped != size {
                            self.limited(&name, &clamped.to_string());
                        }
                        clamped
                    }
                    None => {
                        self.invalid(&name);
                        base.appearance.font_size
                    }
                };
                true
            }
            ("terminal", "cursor_shape") => {
                self.out.terminal.cursor_shape = self.choice(&name, &value, CursorShapeSetting::from_id, base.terminal.cursor_shape);
                true
            }
            ("terminal", "cursor_blink") => {
                self.out.terminal.cursor_blink = self.boolean(&name, &value, base.terminal.cursor_blink);
                true
            }
            ("terminal", "scrollback_lines") => {
                self.out.terminal.scrollback_lines = match value {
                    Value::Int(lines) => {
                        let clamped = lines.clamp(0, i64::from(MAX_SCROLLBACK_LINES));
                        if clamped != lines {
                            self.limited(&name, &clamped.to_string());
                        }
                        clamped as u32
                    }
                    _ => {
                        self.invalid(&name);
                        base.terminal.scrollback_lines
                    }
                };
                true
            }
            ("terminal", "copy_on_select") => {
                self.out.terminal.copy_on_select = self.boolean(&name, &value, base.terminal.copy_on_select);
                true
            }
            _ => false,
        };
        if known {
            self.recognized += 1;
        } else {
            self.dropped += 1;
            self.notice(tr("Unknown setting '{name}' ignored.").replace("{name}", &name));
        }
    }

    fn boolean(&mut self, name: &str, value: &Value, fallback: bool) -> bool {
        match value {
            Value::Bool(b) => *b,
            _ => {
                self.invalid(name);
                fallback
            }
        }
    }

    fn choice<T>(&mut self, name: &str, value: &Value, parse: fn(&str) -> Option<T>, fallback: T) -> T {
        match value {
            Value::Str(text) => parse(text.trim()).unwrap_or_else(|| {
                self.invalid(name);
                fallback
            }),
            _ => {
                self.invalid(name);
                fallback
            }
        }
    }

    /// An entry of `[keys]`: action ID → chord. The chord itself is checked by the keymap.
    fn shortcut(&mut self, action: &str, name: &str, value: Value) {
        self.recognized += 1;
        let usable = |text: &str| !text.is_empty() && text.chars().count() <= 64 && !text.chars().any(char::is_control);
        match value {
            Value::Str(chord) if usable(&chord) && usable(action) => {
                if self.out.keys.len() < MAX_KEY_ENTRIES {
                    self.out.keys.insert(action.to_owned(), chord);
                } else {
                    self.dropped += 1;
                    self.notice(tr("Too many shortcuts in the config file; the rest is ignored.").to_owned());
                }
            }
            _ => {
                self.invalid(name);
                if let Some(chord) = self.base.keys.get(action) {
                    self.out.keys.insert(action.to_owned(), chord.clone());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// The file content for `settings`.
pub fn serialize(settings: &Settings) -> String {
    let mut out = String::from(
        "# Patina settings. Changes made here take effect while Patina is running.\n\
         # Invalid values are ignored and replaced by their defaults.\n\n",
    );
    out.push_str(&format!("version = {SCHEMA_VERSION}\n\n"));

    out.push_str("[general]\n");
    out.push_str(&format!("language = {}\n", quote(settings.general.language.id())));
    out.push_str(&format!("check_updates = {}\n", settings.general.check_updates));
    out.push_str(&format!("restore_session = {}\n\n", settings.general.restore_session));

    out.push_str("[appearance]\n");
    out.push_str(&format!("scheme = {}\n", quote(settings.appearance.scheme.id())));
    if let Some(family) = &settings.appearance.font_family {
        out.push_str(&format!("font_family = {}\n", quote(family)));
    }
    out.push_str(&format!("font_size = {}\n\n", float(clamp_font_size(settings.appearance.font_size))));

    out.push_str("[terminal]\n");
    out.push_str(&format!("cursor_shape = {}\n", quote(settings.terminal.cursor_shape.id())));
    out.push_str(&format!("cursor_blink = {}\n", settings.terminal.cursor_blink));
    out.push_str(&format!("scrollback_lines = {}\n", settings.terminal.scrollback_lines.min(MAX_SCROLLBACK_LINES)));
    out.push_str(&format!("copy_on_select = {}\n", settings.terminal.copy_on_select));

    if !settings.keys.is_empty() {
        out.push_str("\n[keys]\n");
        for (action, chord) in &settings.keys {
            let action = if is_bare_key(action) { action.clone() } else { quote(action) };
            out.push_str(&format!("{action} = {}\n", quote(chord)));
        }
    }
    out
}

/// A float that is read back as a float (always with a decimal point).
fn float(value: f32) -> String {
    let text = value.to_string();
    if text.contains(['.', 'e', 'E']) { text } else { format!("{text}.0") }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// Protecting a file Patina did not fully understand
//
// Before a save replaces a config file whose content Patina could not fully
// take in (not readable as UTF-8, over the size limit, lines it cannot parse,
// unknown sections or settings, duplicates, a newer schema version), that file
// is first copied to `config.toml.bak` (mode 600, written atomically); then the
// save goes ahead and a notice names the backup. Saves are not refused instead:
// zoom and the settings dialog save on their own, and changes that silently do
// not persist would surprise the user too, while the backup keeps every byte.
//
// The check looks at the file on disk at the moment of the save, not at what
// was read at startup or on the last reload: what must not get lost is exactly
// what is about to be replaced. That also covers edits made since the last poll
// and a second Patina window that already rewrote the file.
//
// Rule for the backup file: a backup that this process wrote is never
// overwritten with different content. If the file needs a backup a second time
// in the same run while that backup still exists, the save is refused with a
// notice; nothing is lost, and fixing the file or moving the backup away lets
// saves go through again. A backup left over from an earlier run is replaced.

/// Backup files written by this process (see above).
#[derive(Debug, Default)]
pub struct Backups {
    written: Vec<PathBuf>,
}

/// What a successful `save` did.
#[derive(Debug, PartialEq)]
pub enum Saved {
    Written,
    /// The replaced file had content Patina could not keep; it is preserved at this path.
    BackedUp(PathBuf),
}

#[derive(Debug)]
pub enum SaveError {
    Io(io::Error),
    /// The file needs a backup, but this path already holds a different backup from this run.
    BackupInUse(PathBuf),
}

impl From<io::Error> for SaveError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl Saved {
    /// The notice to show, if any (already translated).
    pub fn notice(&self) -> Option<String> {
        match self {
            Self::Written => None,
            Self::BackedUp(backup) => Some(fill(
                tr("The config file had content Patina could not keep; the previous version was saved as {path}."),
                &[("path", &backup.display().to_string())],
            )),
        }
    }
}

impl SaveError {
    /// The notice to show (already translated).
    pub fn notice(&self) -> String {
        match self {
            Self::Io(err) => fill(tr("Settings could not be saved: {error}"), &[("error", &err.to_string())]),
            Self::BackupInUse(backup) => fill(
                tr("Settings were not saved: the config file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
        }
    }
}

/// `config.toml` → `config.toml.bak` next to it.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map_or_else(|| "config.toml".into(), std::ffi::OsStr::to_os_string);
    name.push(".bak");
    path.with_file_name(name)
}

/// Saves the settings; first backs up a file that would lose content (see above).
pub fn save(path: &Path, settings: &Settings, backups: &mut Backups) -> Result<Saved, SaveError> {
    let mut saved = Saved::Written;
    if would_lose_content(path)? {
        let backup = backup_path(path);
        let identical = same_content(path, &backup)?;
        if !identical {
            if backups.written.contains(&backup) && fs::symlink_metadata(&backup).is_ok() {
                return Err(SaveError::BackupInUse(backup));
            }
            write_atomic(&backup, |out| io::copy(&mut fs::File::open(path)?, out).map(drop))?;
        }
        if !backups.written.contains(&backup) {
            backups.written.push(backup.clone());
        }
        saved = Saved::BackedUp(backup);
    }
    save_to(path, settings)?;
    Ok(saved)
}

/// True if rewriting the file at `path` would drop content (a missing file has none).
fn would_lose_content(path: &Path) -> io::Result<bool> {
    let bytes = match read_capped(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Ok(true);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(true);
    };
    Ok(parse_onto(&text, &Settings::default()).dropped > 0)
}

/// Reads at most `MAX_FILE_BYTES + 1` bytes (one more than allowed, to detect oversized files).
fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// True if both files exist and have the same bytes.
fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let open = |path: &Path| match fs::File::open(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    };
    let (Some(a), Some(b)) = (open(a)?, open(b)?) else {
        return Ok(false);
    };
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (io::BufReader::new(a), io::BufReader::new(b));
    let (mut left, mut right) = ([0u8; 8192], [0u8; 8192]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(b.read(&mut right[..1])? == 0);
        }
        b.read_exact(&mut right[..read]).map_err(|_| io::Error::other("file changed while comparing"))?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

/// Atomic write of the settings: see `write_atomic`. Does not look at what it replaces.
pub fn save_to(path: &Path, settings: &Settings) -> io::Result<()> {
    write_atomic(path, |file| file.write_all(serialize(settings).as_bytes()))
}

/// Makes the temp file names of `write_atomic` unique within the process.
static TEMP_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Atomic write: temp file (mode 600) in the same directory, then rename. A
/// symbolic link at `path` is replaced, never followed. The directory gets mode
/// 700, also when it already existed.
fn write_atomic(path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = dir {
        // `mode` only applies to directories this call creates.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let dir = dir.unwrap_or(Path::new("."));
    let name = path.file_name().map_or_else(|| "config".into(), |name| name.to_string_lossy().into_owned());
    let temp = dir.join(format!(".{name}.{}.{}.tmp", std::process::id(), TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
    let result: io::Result<()> = (|| {
        // `create_new` never follows a symbolic link. A leftover with the same name
        // (crash plus PID reuse) is removed once; removing a link does not follow it either.
        let open = || fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp);
        let mut file = match open() {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                fs::remove_file(&temp)?;
                open()?
            }
            other => other?,
        };
        // Independent of the umask.
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        write(&mut file)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory below the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir()
                .join(format!("patina-config-test-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn custom() -> Settings {
        let mut settings = Settings::default();
        settings.general.language = LanguageSetting::German;
        settings.general.check_updates = false;
        settings.general.restore_session = false;
        settings.appearance.scheme = SchemeSetting::System;
        settings.appearance.font_family = Some("Fira \"Code\" \\ Mono".to_owned());
        settings.appearance.font_size = 12.5;
        settings.terminal.cursor_shape = CursorShapeSetting::Underline;
        settings.terminal.cursor_blink = true;
        settings.terminal.scrollback_lines = 123;
        settings.terminal.copy_on_select = true;
        settings.keys.insert("new-tab".to_owned(), "ctrl+alt+t".to_owned());
        settings.keys.insert("weird id \"stuff\"".to_owned(), "ctrl+shift+\\".to_owned());
        settings
    }

    #[test]
    fn defaults_match_the_contract() {
        let settings = Settings::default();
        assert_eq!(settings.general, General { language: LanguageSetting::Auto, check_updates: true, restore_session: true });
        assert_eq!(settings.appearance, Appearance { scheme: SchemeSetting::PatinaDark, font_family: None, font_size: 14.0 });
        assert_eq!(settings.terminal.scrollback_lines, 10_000);
        assert_eq!(settings.terminal.cursor_shape, CursorShapeSetting::Block);
        assert!(!settings.terminal.cursor_blink && !settings.terminal.copy_on_select);
        assert!(settings.keys.is_empty());
    }

    #[test]
    fn empty_and_comment_only_files_give_defaults() {
        for text in ["", "\n\n", "# nothing here\n   # indented\n", "\u{feff}version = 1\n"] {
            let report = parse(text);
            assert_eq!(report.settings, Settings::default(), "{text:?}");
            assert!(report.notices.is_empty(), "{text:?}: {:?}", report.notices);
        }
    }

    #[test]
    fn round_trip() {
        for settings in [Settings::default(), custom()] {
            let text = serialize(&settings);
            let report = parse(&text);
            assert_eq!(report.notices, Vec::<String>::new(), "{text}");
            assert_eq!(report.settings, settings);
            // Writing again gives the same text.
            assert_eq!(serialize(&report.settings), text);
        }
    }

    #[test]
    fn parses_hand_written_file() {
        let text = "version = 1 # schema\n[general]\nlanguage = 'de'\ncheck_updates = false\n\n\
                    [appearance]\nfont_size = 16 # integer is fine\nscheme = \"PATINA-LIGHT\"\n\
                    [terminal]\nscrollback_lines = 500\n[keys]\nnew-tab = \"ctrl+t\"\n\"split-below\" = \"ctrl+o\"\n";
        let report = parse(text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let s = report.settings;
        assert_eq!(s.general.language, LanguageSetting::German);
        assert!(!s.general.check_updates);
        assert_eq!(s.appearance.font_size, 16.0);
        assert_eq!(s.appearance.scheme, SchemeSetting::PatinaLight);
        assert_eq!(s.terminal.scrollback_lines, 500);
        assert_eq!(s.keys.get("new-tab").map(String::as_str), Some("ctrl+t"));
        assert_eq!(s.keys.get("split-below").map(String::as_str), Some("ctrl+o"));
    }

    #[test]
    fn invalid_values_fall_back_to_defaults_with_one_notice_each() {
        let text = "[general]\nlanguage = \"klingon\"\ncheck_updates = \"yes\"\nrestore_session = 1\n\
                    [appearance]\nscheme = 3\nfont_family = true\nfont_size = \"big\"\n\
                    [terminal]\ncursor_shape = \"star\"\ncursor_blink = 0.5\nscrollback_lines = 1.5\ncopy_on_select = \"\"\n\
                    [keys]\nnew-tab = 5\n";
        let report = parse(text);
        assert_eq!(report.settings, Settings::default());
        assert_eq!(report.notices.len(), 11, "{:?}", report.notices);
        assert!(report.notices[0].contains("general.language"));
    }

    #[test]
    fn out_of_range_numbers_are_limited() {
        let report = parse("[appearance]\nfont_size = 500\n[terminal]\nscrollback_lines = -5\n");
        assert_eq!(report.settings.appearance.font_size, MAX_FONT_SIZE);
        assert_eq!(report.settings.terminal.scrollback_lines, 0);
        assert_eq!(report.notices.len(), 2);
        let report = parse("[appearance]\nfont_size = 1\n[terminal]\nscrollback_lines = 99999999999\n");
        assert_eq!(report.settings.appearance.font_size, MIN_FONT_SIZE);
        assert_eq!(report.settings.terminal.scrollback_lines, MAX_SCROLLBACK_LINES);
        // Values at the limits are fine.
        let report = parse("[appearance]\nfont_size = 8.0\n[terminal]\nscrollback_lines = 100000\n");
        assert!(report.notices.is_empty());
        // Huge float: parsed as infinity → invalid, not a limit.
        assert_eq!(parse("[appearance]\nfont_size = 1e999\n").settings.appearance.font_size, DEFAULT_FONT_SIZE);
    }

    #[test]
    fn clamped_limits_ui_values() {
        let mut settings = Settings::default();
        settings.appearance.font_size = f32::NAN;
        settings.terminal.scrollback_lines = u32::MAX;
        let settings = settings.clamped();
        assert_eq!(settings.appearance.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(settings.terminal.scrollback_lines, MAX_SCROLLBACK_LINES);
        let mut settings = Settings::default();
        settings.appearance.font_size = 3.0;
        assert_eq!(settings.clamped().appearance.font_size, MIN_FONT_SIZE);
    }

    #[test]
    fn unknown_keys_sections_and_duplicates_are_reported() {
        let report = parse("colour = 1\n[general]\nlanguage = \"de\"\nfoo = 1\nlanguage = \"en\"\n[nonsense]\na = 1\nb = 2\n");
        assert_eq!(report.settings.general.language, LanguageSetting::German, "first wins");
        // colour, general.foo, duplicate language, [nonsense] (its keys stay silent)
        assert_eq!(report.notices.len(), 4, "{:?}", report.notices);
    }

    #[test]
    fn unknown_version_uses_known_keys_and_warns() {
        let report = parse("version = 7\n[general]\ncheck_updates = false\nfuture_thing = 1\n[future]\nx = 1\n");
        assert!(!report.settings.general.check_updates);
        assert_eq!(report.notices.len(), 3, "{:?}", report.notices);
        assert!(report.notices[0].contains('7'));
        // Missing version is fine; a broken one is reported.
        assert!(parse("[general]\ncheck_updates = true\n").notices.is_empty());
        assert_eq!(parse("version = \"one\"\n").notices.len(), 1);
        assert_eq!(parse("version = 0\n").notices.len(), 1);
    }

    #[test]
    fn syntax_errors_skip_only_the_bad_line() {
        let report = parse("[general]\ncheck_updates = false\nlanguage = \"de\" garbage\n= 5\nrestore_session = \"unterminated\n[appearance\n");
        assert!(!report.settings.general.check_updates);
        assert_eq!(report.settings.general.language, LanguageSetting::Auto);
        assert_eq!(report.notices.len(), 4, "{:?}", report.notices);
    }

    #[test]
    fn string_escapes() {
        let text = "[appearance]\nfont_family = \"a b\\\\c\\\"d\\u00e4\\u0041\"\n";
        assert_eq!(parse(text).settings.appearance.font_family.as_deref(), Some("a b\\c\"d\u{e4}A"));
        // Bad escapes, surrogates and raw control characters are syntax errors.
        for bad in ["\"\\q\"", "\"\\uD800\"", "\"\\u12\"", "\"a\u{1}b\"", "\"abc"] {
            let report = parse(&format!("[appearance]\nfont_family = {bad}\n"));
            assert_eq!(report.notices.len(), 1, "{bad:?}");
            assert_eq!(report.settings.appearance.font_family, None, "{bad:?}");
        }
        // Control characters are always written escaped; a font name with them is not accepted back.
        let mut settings = Settings::default();
        settings.appearance.font_family = Some("x\u{1}\u{7f}\n\r\"y".to_owned());
        let text = serialize(&settings);
        assert!(!text.contains('\u{1}') && !text.contains('\u{7f}') && text.matches('\n').count() == text.lines().count());
        assert_eq!(parse(&text).settings.appearance.font_family, None);
        let mut settings = Settings::default();
        settings.appearance.font_family = Some("quote\" back\\slash".to_owned());
        assert_eq!(parse(&serialize(&settings)).settings, settings);
    }

    #[test]
    fn keys_table_limits() {
        let mut text = String::from("[keys]\n");
        for index in 0..(MAX_KEY_ENTRIES + 10) {
            text.push_str(&format!("a{index} = \"ctrl+x\"\n"));
        }
        text.push_str("empty = \"\"\n");
        let report = parse(&text);
        assert_eq!(report.settings.keys.len(), MAX_KEY_ENTRIES);
        assert!(report.notices.len() >= 2);
    }

    #[test]
    fn garbage_never_panics() {
        let samples: Vec<String> = vec![
            "\u{0}\u{1}\u{2}".into(),
            "[".into(),
            "]]]".into(),
            "[[a]]".into(),
            "=".into(),
            "\"".into(),
            "'".into(),
            "\"\\".into(),
            "\"\\u".into(),
            "a = ".into(),
            "a = #".into(),
            "a = [1,2]".into(),
            "a = {b=1}".into(),
            "a = 1e".into(),
            "a = +-+".into(),
            "a = ....".into(),
            "a = nan".into(),
            "a = inf".into(),
            "a = 99999999999999999999999".into(),
            "\"\" = \"\"".into(),
            "[general]\nlanguage".into(),
            "é = ü\n[ä]\n".into(),
            "\r\n\r\r\n".into(),
            "a".repeat(100_000),
            "[general]\n".to_owned() + &"x = 1\n".repeat(10_000),
        ];
        for sample in &samples {
            let report = parse(sample);
            assert!(report.notices.len() <= MAX_NOTICES);
        }
        // Pseudo-random byte soup from a simple generator (deterministic).
        let alphabet: Vec<char> = "[]=\"'\\#.+-eE0123456789 \t\n\rabcdefxyz_é{}ntu".chars().collect();
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2000 {
            let mut text = String::new();
            for _ in 0..(state % 120) {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text.push(alphabet[(state >> 33) as usize % alphabet.len()]);
            }
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let report = parse(&text);
            // Whatever came out must be valid, and writing it back loses nothing.
            assert_eq!(report.settings.clone().clamped(), report.settings, "{text:?}");
            assert_eq!(parse(&serialize(&report.settings)).settings, report.settings, "{text:?}");
            assert_eq!(parse_onto(&serialize(&report.settings), &Settings::default()).dropped, 0, "{text:?}");
        }
    }

    #[test]
    fn path_resolution() {
        let p = |x: Option<&str>, h: Option<&str>| path_from(x.map(Into::into), h.map(Into::into));
        assert_eq!(p(Some("/x/cfg"), Some("/home/u")), Some(PathBuf::from("/x/cfg/patina/config.toml")));
        assert_eq!(p(None, Some("/home/u")), Some(PathBuf::from("/home/u/.config/patina/config.toml")));
        assert_eq!(p(Some(""), Some("/home/u")), Some(PathBuf::from("/home/u/.config/patina/config.toml")));
        assert_eq!(p(Some("relative"), Some("/home/u")), Some(PathBuf::from("/home/u/.config/patina/config.toml")));
        assert_eq!(p(None, None), None);
        assert_eq!(p(None, Some("")), None);
    }

    #[test]
    fn save_creates_private_directory_and_file() {
        let temp = TempDir::new();
        let path = temp.0.join("nested").join("patina").join("config.toml");
        save_to(&path, &custom()).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(path.parent().unwrap().parent().unwrap()), 0o700);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Patina settings"));
        let report = load_from(&path);
        assert!(report.notices.is_empty());
        assert_eq!(report.settings, custom());
        // No temp files are left behind.
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn save_overwrites_and_tightens_permissions() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        save_to(&path, &Settings::default()).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert!(fs::read_to_string(&path).unwrap().contains("version = 1"));
    }

    #[test]
    fn save_replaces_a_symlink_instead_of_following_it() {
        let temp = TempDir::new();
        let target = temp.0.join("target.txt");
        fs::write(&target, "precious").unwrap();
        let path = temp.0.join("config.toml");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        save_to(&path, &Settings::default()).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "precious");
        assert!(!fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
        assert!(fs::read_to_string(&path).unwrap().contains("[general]"));
    }

    #[test]
    fn save_tightens_an_existing_directory() {
        let temp = TempDir::new();
        let dir = temp.0.join("patina");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        save_to(&dir.join("config.toml"), &Settings::default()).unwrap();
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn save_survives_stale_temp_files() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let victim = temp.0.join("victim.txt");
        fs::write(&victim, "precious").unwrap();
        // Leftovers with the names the next saves will use (as after a crash plus PID reuse),
        // one of them a symbolic link that must not be followed.
        let next = TEMP_COUNTER.load(Ordering::Relaxed);
        for n in next..next + 32 {
            let stale = temp.0.join(format!(".config.toml.{}.{n}.tmp", std::process::id()));
            if n == next {
                std::os::unix::fs::symlink(&victim, &stale).unwrap();
            } else {
                fs::write(&stale, "stale").unwrap();
            }
        }
        save_to(&path, &custom()).unwrap();
        assert_eq!(load_from(&path).settings, custom());
        assert_eq!(fs::read_to_string(&victim).unwrap(), "precious");
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn save_backs_up_a_file_it_cannot_keep() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("latin-1 byte", b"[appearance]\nfont_family = \"Caf\xe9 Mono\"\n".to_vec()),
            ("too large", [b"version = 1\n".as_slice(), vec![b'#'; MAX_FILE_BYTES as usize].as_slice()].concat()),
            ("only syntax errors", b"this is not toml\n[[[\n".to_vec()),
            ("underscore number", b"[terminal]\nscrollback_lines = 1_000\ncursor_blink = true\n".to_vec()),
            ("array", b"[general]\ncheck_updates = false\nlanguages = [\"de\", \"en\"]\n".to_vec()),
            ("newer schema", b"version = 2\n[general]\ncheck_updates = false\n".to_vec()),
            ("unknown setting", b"[general]\ncolour = \"red\"\n".to_vec()),
            ("unknown section", b"[profiles]\nname = \"work\"\n".to_vec()),
            ("duplicate", b"[general]\ncheck_updates = false\ncheck_updates = true\n".to_vec()),
        ];
        for (case, original) in cases {
            let temp = TempDir::new();
            let path = temp.0.join("patina").join("config.toml");
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, &original).unwrap();
            let mut backups = Backups::default();
            let saved = save(&path, &custom(), &mut backups).unwrap();
            let backup = temp.0.join("patina").join("config.toml.bak");
            assert_eq!(saved, Saved::BackedUp(backup.clone()), "{case}");
            assert!(saved.notice().unwrap().contains("config.toml.bak"), "{case}");
            assert_eq!(fs::read(&backup).unwrap(), original, "{case}");
            assert_eq!(mode(&backup), 0o600, "{case}");
            assert_eq!(load_from(&path).settings, custom(), "{case}");
            // The rewritten file is Patina's own: the next save needs no backup.
            assert_eq!(save(&path, &Settings::default(), &mut backups).unwrap(), Saved::Written, "{case}");
            assert_eq!(fs::read(&backup).unwrap(), original, "{case}");
        }
    }

    #[test]
    fn save_needs_no_backup_for_missing_clean_or_merely_invalid_files() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let mut backups = Backups::default();
        assert_eq!(save(&path, &custom(), &mut backups).unwrap(), Saved::Written, "missing");
        for text in ["", "# just a comment\n", "[appearance]\nfont_size = \"big\"\n[general]\nlanguage = \"klingon\"\n", "version = 0\n"] {
            fs::write(&path, text).unwrap();
            assert_eq!(save(&path, &custom(), &mut backups).unwrap(), Saved::Written, "{text:?}");
        }
        assert!(!backup_path(&path).exists());
    }

    #[test]
    fn backup_from_this_run_is_never_overwritten() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let backup = backup_path(&path);
        assert_eq!(backup, temp.0.join("config.toml.bak"));
        // A backup from an earlier run is replaced.
        fs::write(&backup, "older run").unwrap();
        fs::write(&path, "first = broken\n").unwrap();
        let mut backups = Backups::default();
        assert_eq!(save(&path, &custom(), &mut backups).unwrap(), Saved::BackedUp(backup.clone()));
        assert_eq!(fs::read_to_string(&backup).unwrap(), "first = broken\n");

        // Broken again in the same run: refused, both files stay as they are.
        fs::write(&path, "second = broken\n").unwrap();
        let err = save(&path, &custom(), &mut backups).unwrap_err();
        assert!(matches!(&err, SaveError::BackupInUse(p) if *p == backup), "{err:?}");
        assert!(err.notice().contains("config.toml.bak"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "second = broken\n");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "first = broken\n");

        // Once the backup is moved away, the save goes through with a fresh backup.
        fs::rename(&backup, temp.0.join("kept.bak")).unwrap();
        assert_eq!(save(&path, &custom(), &mut backups).unwrap(), Saved::BackedUp(backup.clone()));
        assert_eq!(fs::read_to_string(&backup).unwrap(), "second = broken\n");

        // A backup that already holds exactly the file is fine (e.g. after a failed write).
        fs::write(&path, "second = broken\n").unwrap();
        assert_eq!(save(&path, &custom(), &mut backups).unwrap(), Saved::BackedUp(backup.clone()));
        assert_eq!(load_from(&path).settings, custom());
    }

    #[test]
    fn unreadable_file_is_not_replaced() {
        let temp = TempDir::new();
        // A directory where the file should be cannot be read, so it is not replaced.
        let path = temp.0.join("config.toml");
        fs::create_dir(&path).unwrap();
        let err = save(&path, &Settings::default(), &mut Backups::default()).unwrap_err();
        assert!(matches!(err, SaveError::Io(_)));
        assert!(path.is_dir());
        assert!(!backup_path(&path).exists());
    }

    #[test]
    fn save_reports_errors() {
        let temp = TempDir::new();
        // A file where the directory should be.
        let blocker = temp.0.join("blocker");
        fs::write(&blocker, "x").unwrap();
        assert!(save_to(&blocker.join("patina").join("config.toml"), &Settings::default()).is_err());
    }

    #[test]
    fn load_handles_missing_big_and_binary_files() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        assert_eq!(load_from(&path), LoadReport::default(), "missing file is normal");
        assert_eq!(reload_from(&path, &Settings::default()), Reload::Missing);

        fs::write(&path, vec![b'#'; (MAX_FILE_BYTES + 10) as usize]).unwrap();
        let report = load_from(&path);
        assert_eq!(report.settings, Settings::default());
        assert_eq!(report.notices.len(), 1);

        fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(load_from(&path).notices.len(), 1);

        // A directory instead of a file.
        let dir = temp.0.join("dir");
        fs::create_dir(&dir).unwrap();
        assert_eq!(load_from(&dir).notices.len(), 1);
    }

    #[test]
    fn reload_keeps_current_values_for_invalid_ones() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let mut current = Settings::default();
        current.appearance.font_size = 20.0;
        current.general.check_updates = false;
        current.keys.insert("new-tab".to_owned(), "ctrl+t".to_owned());
        fs::write(&path, "[appearance]\nfont_size = \"x\"\n[general]\ncheck_updates = 5\nrestore_session = false\n[keys]\nnew-tab = 3\n").unwrap();
        let Reload::Loaded(report) = reload_from(&path, &current) else { panic!("expected a loaded file") };
        assert_eq!(report.settings.appearance.font_size, 20.0);
        assert!(!report.settings.general.check_updates);
        assert!(!report.settings.general.restore_session, "valid values are applied");
        assert_eq!(report.settings.keys.get("new-tab").map(String::as_str), Some("ctrl+t"));
        assert_eq!(report.notices.len(), 3);

        // A missing key means the default (the user removed the line).
        fs::write(&path, "[general]\nrestore_session = false\n").unwrap();
        let Reload::Loaded(report) = reload_from(&path, &current) else { panic!("expected a loaded file") };
        assert_eq!(report.settings.appearance.font_size, DEFAULT_FONT_SIZE);

        // Nothing usable at all: keep everything.
        fs::write(&path, "this is not toml\n[[[\n").unwrap();
        assert!(matches!(reload_from(&path, &current), Reload::Unusable(_)));
        // An empty file is a valid file: all defaults.
        fs::write(&path, "").unwrap();
        assert!(matches!(reload_from(&path, &current), Reload::Loaded(_)));
    }

    #[test]
    fn stamp_changes_with_the_file() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        assert_eq!(stamp_of(&path), None);
        save_to(&path, &Settings::default()).unwrap();
        let first = stamp_of(&path).unwrap();
        save_to(&path, &custom()).unwrap();
        assert_ne!(stamp_of(&path).unwrap(), first, "size differs at least");
    }

    #[test]
    fn enum_ids_round_trip() {
        for lang in LanguageSetting::ALL {
            assert_eq!(LanguageSetting::from_id(lang.id()), Some(*lang));
        }
        for scheme in SchemeSetting::ALL {
            assert_eq!(SchemeSetting::from_id(scheme.id()), Some(*scheme));
        }
        for shape in CursorShapeSetting::ALL {
            assert_eq!(CursorShapeSetting::from_id(shape.id()), Some(*shape));
        }
        assert_eq!(LanguageSetting::from_id("DE"), Some(LanguageSetting::German));
        assert_eq!(LanguageSetting::from_id(""), None);
    }
}
