// SPDX-License-Identifier: GPL-3.0-or-later
//! Custom colour schemes: the files in `$XDG_CONFIG_HOME/patina/themes/*.toml`.
//!
//! A theme file is a small TOML file (the same subset as `config.toml`):
//!
//! ```toml
//! name = "My Scheme"        # required, shown in the settings and the palette
//! light = false             # optional; default: like `extends`, else false
//! extends = "graphite"      # optional built-in id to start from; else Patina Dark/Light
//!
//! [colors]                  # UI colours, "#RRGGBB" or "#RRGGBBAA"; see `TOKEN_KEYS`
//! accent = "#e0568f"
//!
//! [terminal]                # terminal colours, "#RRGGBB"
//! foreground = "#eeeeee"
//! ansi = ["#000000", ... 16 entries]   # or black, red, ..., bright_white
//! ```
//!
//! What is not set comes from the base, so a file with only a name works. A change of
//! `accent` also re-derives the translucent accent colours (soft, border, glow) unless they are
//! set too. The id of the scheme is `custom:<file name without .toml, lower case>`.
//!
//! Problems never crash anything. A value that cannot be used (bad hex, wrong type, unknown key)
//! is skipped and the base value stays; a file without a usable name or with a bad structure,
//! a duplicate name, a file over 32 KB, a link or a non-regular file is skipped as a whole. Each
//! file with problems gives ONE notice (file name and reasons); the log gets the file name and
//! the kinds only, never colour values or text from the file. A scheme whose text contrast is
//! below 4.5:1 is used, with a warning.
//!
//! Limits: 32 files (the first 32 by name), 32 KB per file, `.toml` regular files only.

use crate::config::{self, Line, Stamp, Value};
use crate::i18n::{fill, tr};
use crate::schemes::{self, CustomDef, Scheme, CUSTOM_PREFIX};
use crate::theme::Tokens;
use alacritty_terminal::vte::ansi::Rgb;
use iced::Color;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Largest theme file.
pub const MAX_FILE_BYTES: u64 = 32 * 1024;
/// Most theme files that are used.
pub const MAX_THEMES: usize = 32;
/// Most directory entries looked at (a folder with thousands of files costs nothing more).
const MAX_ENTRIES: usize = 1000;
/// Longest scheme name and file stem, in characters.
const MAX_NAME_CHARS: usize = 40;
/// Reasons listed in one notice before "and more".
const MAX_REASONS: usize = 4;

/// The folder of the scheme files for a config file path.
pub fn beside(config_file: &Path) -> PathBuf {
    config_file
        .parent()
        .map_or_else(|| PathBuf::from("themes"), |dir| dir.join("themes"))
}

/// `true` for names that end in `.toml` (any ASCII case) and have something before it.
/// Compares bytes: the name may hold any characters, so it must never be sliced at a fixed byte offset.
fn theme_file_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > ".toml".len()
        && bytes[bytes.len() - ".toml".len()..].eq_ignore_ascii_case(b".toml")
}

/// A stamp of the folder's theme files (names, modification times and sizes), to see changes by polling.
/// `None` if the folder does not exist.
pub fn dir_stamp(dir: &Path) -> Option<Stamp> {
    let entries = fs::read_dir(dir).ok()?;
    let mut items: Vec<(String, SystemTime, u64)> = Vec::new();
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !theme_file_name(&name) {
            continue;
        }
        // Links are listed by their own data: a link that appears or changes counts as a change too.
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        items.push((
            name,
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            meta.len(),
        ));
    }
    items.sort();
    let newest = items
        .iter()
        .map(|item| item.1)
        .max()
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    items.hash(&mut hasher);
    Some((newest, hasher.finish()))
}

/// What went wrong with a value or a file. The text of a kind is shown to the user and logged as `code`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Unreadable,
    TooLarge,
    NotUtf8,
    NotRegular,
    BadFileName,
    Syntax,
    MissingName,
    BadName,
    DuplicateName,
    UnknownSection,
    UnknownKey(String),
    DuplicateKey(String),
    WrongType(String),
    BadColor(String),
    BadAnsi,
    UnknownBase,
    LowContrast(Vec<&'static str>),
    TooManyChanges,
    /// The file is from a newer Patina (its format version).
    Newer(i64),
}

impl Kind {
    /// A short stable word for the log.
    pub fn code(&self) -> &'static str {
        match self {
            Kind::Unreadable => "unreadable",
            Kind::TooLarge => "too_large",
            Kind::NotUtf8 => "not_utf8",
            Kind::NotRegular => "not_regular",
            Kind::BadFileName => "bad_file_name",
            Kind::Syntax => "syntax",
            Kind::MissingName => "missing_name",
            Kind::BadName => "bad_name",
            Kind::DuplicateName => "duplicate_name",
            Kind::UnknownSection => "unknown_section",
            Kind::UnknownKey(_) => "unknown_key",
            Kind::DuplicateKey(_) => "duplicate_key",
            Kind::WrongType(_) => "wrong_type",
            Kind::BadColor(_) => "bad_color",
            Kind::BadAnsi => "bad_ansi",
            Kind::UnknownBase => "unknown_base",
            Kind::LowContrast(_) => "low_contrast",
            Kind::TooManyChanges => "too_many_changes",
            Kind::Newer(_) => "newer",
        }
    }

    /// The reason in the user's language.
    pub fn reason(&self) -> String {
        match self {
            Kind::Unreadable => tr("could not be read").to_owned(),
            Kind::TooLarge => tr("is larger than 32 KB").to_owned(),
            Kind::NotUtf8 => tr("is not valid UTF-8 text").to_owned(),
            Kind::NotRegular => tr("is a link or not a regular file").to_owned(),
            Kind::BadFileName => {
                tr("has a file name with unsupported characters (use letters, digits, - and _)")
                    .to_owned()
            }
            Kind::Syntax => tr("has lines that were not understood").to_owned(),
            Kind::MissingName => tr("has no name").to_owned(),
            Kind::BadName => {
                tr("has an unusable name (1 to 40 characters, no control characters)").to_owned()
            }
            Kind::DuplicateName => {
                tr("uses a name that another color scheme already has").to_owned()
            }
            Kind::UnknownSection => tr("has an unknown section").to_owned(),
            Kind::UnknownKey(key) => fill(tr("has an unknown setting '{key}'"), &[("key", key)]),
            Kind::DuplicateKey(key) => fill(tr("has '{key}' more than once"), &[("key", key)]),
            Kind::WrongType(key) => fill(tr("'{key}' has the wrong type"), &[("key", key)]),
            Kind::BadColor(key) => fill(
                tr("'{key}' is not a valid color (use #RRGGBB or #RRGGBBAA)"),
                &[("key", key)],
            ),
            Kind::BadAnsi => tr("'ansi' needs exactly 16 colors").to_owned(),
            Kind::UnknownBase => tr("'extends' names no built-in color scheme").to_owned(),
            Kind::LowContrast(what) => {
                let what: Vec<String> = what.iter().map(|part| tr(part).to_owned()).collect();
                fill(
                    tr("has low contrast (under 4.5:1): {what}"),
                    &[("what", &what.join(", "))],
                )
            }
            Kind::TooManyChanges => {
                tr("changed too often in this session; restart Patina to load it").to_owned()
            }
            Kind::Newer(version) => fill(
                tr("is from a newer Patina (format {version})"),
                &[("version", &version.to_string())],
            ),
        }
    }
}

/// What a file gives: a scheme (maybe with problems) or nothing.
#[derive(Debug)]
pub struct Parsed {
    pub def: Option<CustomDef>,
    pub problems: Vec<Kind>,
}

// ---- Colours ----

/// `#RRGGBB` or `#RRGGBBAA`.
pub fn parse_hex(text: &str) -> Option<Color> {
    let digits = text.trim().strip_prefix('#')?;
    if !(digits.len() == 6 || digits.len() == 8) || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    let (r, g, b) = (byte(0)?, byte(2)?, byte(4)?);
    let a = if digits.len() == 8 { byte(6)? } else { 255 };
    Some(Color::from_rgba8(r, g, b, f32::from(a) / 255.0))
}

fn parse_rgb(text: &str) -> Option<Rgb> {
    let digits = text.trim().strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    parse_hex(text).map(schemes::rgb_of)
}

macro_rules! token_keys {
    ($($key:literal => $field:ident),* $(,)?) => {
        /// The keys of the `[colors]` table.
        #[cfg(test)]
        pub const TOKEN_KEYS: &[&str] = &[$($key),*];

        fn token_slot<'a>(tokens: &'a mut Tokens, key: &str) -> Option<&'a mut Color> {
            match key {
                $($key => Some(&mut tokens.$field),)*
                _ => None,
            }
        }
    };
}

token_keys! {
    "window" => window,
    "pane" => pane,
    "pane_excluded" => pane_excluded,
    "card" => card,
    "scrim" => scrim,
    "banner" => banner,
    "line_subtle" => line_subtle,
    "line" => line,
    "line_divider" => line_divider,
    "line_strong" => line_strong,
    "fill_subtle" => fill_subtle,
    "fill_faint" => fill_faint,
    "fill_button" => fill_button,
    "fill_button_hover" => fill_button_hover,
    "inset" => inset,
    "text" => text,
    "text_secondary" => text_secondary,
    "text_tertiary" => text_tertiary,
    "text_weak" => text_weak,
    "text_icon" => text_icon,
    "link" => link,
    "link_hover" => link_hover,
    "accent" => verdigris,
    "accent_hover" => verdigris_hover,
    "accent_text" => verdigris_text,
    "accent_soft" => verdigris_soft,
    "accent_soft_strong" => verdigris_soft_strong,
    "accent_border" => verdigris_border,
    "accent_border_soft" => verdigris_border_soft,
    "accent_glow" => verdigris_glow,
    "on_accent" => on_verdigris,
    "focus_ring" => focus_ring,
    "copper" => copper,
    "copper_hover" => copper_hover,
    "copper_text" => copper_text,
    "copper_text_strong" => copper_text_strong,
    "copper_soft" => copper_soft,
    "copper_border" => copper_border,
    "copper_border_soft" => copper_border_soft,
    "copper_glow" => copper_glow,
    "on_copper" => on_copper,
    "danger" => live_text,
    "danger_soft" => live_soft,
    "danger_soft_strong" => live_soft_strong,
    "info" => info_text,
    "info_soft" => info_soft,
    "shadow" => shadow,
}

/// Names of the ANSI colours in `[terminal]`, in order.
pub const ANSI_NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

// ---- Parsing ----

#[derive(Default)]
struct Raw {
    name: Option<Value>,
    light: Option<Value>,
    extends: Option<Value>,
    colors: Vec<(String, Value)>,
    terminal: Vec<(String, Value)>,
}

#[derive(PartialEq, Clone, Copy)]
enum Section {
    Top,
    Colors,
    Terminal,
    Unknown,
}

/// A usable file stem: 1..=40 of `A-Za-z0-9_-`.
pub fn stem_ok(stem: &str) -> bool {
    !stem.is_empty()
        && stem.chars().count() <= MAX_NAME_CHARS
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn name_ok(name: &str) -> bool {
    let count = name.chars().count();
    (1..=MAX_NAME_CHARS).contains(&count) && !name.chars().any(crate::cleantext::is_hidden)
}

/// Reads the text of the theme file `<stem>.toml`. Pure: no files, no registry.
pub fn parse(stem: &str, text: &str) -> Parsed {
    let mut problems: Vec<Kind> = Vec::new();
    let mut raw = Raw::default();
    let mut section = Section::Top;
    let mut syntax = false;
    let mut seen: HashSet<(u8, String)> = HashSet::new();
    let mut unknown_section = false;
    config::each_line(text, |_, line, taken| {
        let header_like = config::is_header_line(taken[0]);
        match line {
            None => {
                syntax = true;
                if header_like {
                    // A header that is not understood: its keys are skipped, not applied to the table before.
                    section = Section::Unknown;
                }
            }
            Some(Line::Blank | Line::ArrayStart(..)) => {}
            Some(Line::TableArray(_)) => {
                section = Section::Unknown;
                unknown_section = true;
            }
            Some(Line::Table(name)) => {
                section = match name.as_str() {
                    "colors" => Section::Colors,
                    "terminal" => Section::Terminal,
                    _ => {
                        unknown_section = true;
                        Section::Unknown
                    }
                };
            }
            Some(Line::Pair(key, value)) => {
                let tag = section as u8;
                if section == Section::Unknown {
                    return;
                }
                if !seen.insert((tag, key.clone())) {
                    problems.push(Kind::DuplicateKey(shown(&key)));
                    return;
                }
                match section {
                    Section::Top => match key.as_str() {
                        "name" => raw.name = Some(value),
                        "light" => raw.light = Some(value),
                        "extends" => raw.extends = Some(value),
                        // The optional format version (see formats.rs); a newer file is still read.
                        "version" => match value {
                            Value::Int(number) => {
                                match crate::formats::check(crate::formats::Kind::Theme, number) {
                                    crate::formats::Check::Ok(_) => {}
                                    crate::formats::Check::Newer(number) => {
                                        problems.push(Kind::Newer(number));
                                    }
                                    crate::formats::Check::Invalid => {
                                        problems.push(Kind::WrongType(shown(&key)));
                                    }
                                }
                            }
                            _ => problems.push(Kind::WrongType(shown(&key))),
                        },
                        _ => problems.push(Kind::UnknownKey(shown(&key))),
                    },
                    Section::Colors => raw.colors.push((key, value)),
                    Section::Terminal => raw.terminal.push((key, value)),
                    Section::Unknown => {}
                }
            }
        }
    });
    if syntax {
        problems.push(Kind::Syntax);
    }
    if unknown_section {
        problems.push(Kind::UnknownSection);
    }

    // The name decides whether the file is usable at all.
    let name = match raw.name {
        None => {
            problems.push(Kind::MissingName);
            return Parsed {
                def: None,
                problems,
            };
        }
        Some(Value::Str(name)) if name_ok(name.trim()) => name.trim().to_owned(),
        Some(_) => {
            problems.push(Kind::BadName);
            return Parsed {
                def: None,
                problems,
            };
        }
    };

    let mut base_scheme: Option<Scheme> = None;
    match &raw.extends {
        None => {}
        Some(Value::Str(id)) => match schemes::BUILT_IN
            .iter()
            .find(|scheme| scheme.id().eq_ignore_ascii_case(id.trim()))
        {
            Some(scheme) => base_scheme = Some(*scheme),
            None => problems.push(Kind::UnknownBase),
        },
        Some(_) => problems.push(Kind::WrongType("extends".to_owned())),
    }
    let light = match &raw.light {
        None => base_scheme.is_some_and(Scheme::light),
        Some(Value::Bool(flag)) => *flag,
        Some(_) => {
            problems.push(Kind::WrongType("light".to_owned()));
            base_scheme.is_some_and(Scheme::light)
        }
    };
    let base = base_scheme.unwrap_or(if light {
        Scheme::PatinaLight
    } else {
        Scheme::PatinaDark
    });
    let mut tokens = *base.tokens();
    let mut palette = base.palette().clone();

    // UI colours.
    let mut set: HashSet<&str> = HashSet::new();
    let mut semantic = schemes::Semantic::NONE;
    for (key, value) in &raw.colors {
        // The status colours of the 3.1 look: `success` and `warning` are new, `danger` and `info`
        // also keep their older meaning (red and blue text in the bars).
        let status = match key.as_str() {
            "success" => Some(&mut semantic.success),
            "warning" => Some(&mut semantic.warning),
            "danger" => Some(&mut semantic.danger),
            "info" => Some(&mut semantic.info),
            _ => None,
        };
        if let Some(slot) = status {
            // `danger` and `info` go on to the token below, which reports a bad value.
            let own = matches!(key.as_str(), "success" | "warning");
            match value {
                Value::Str(text) => match parse_hex(text) {
                    Some(color) => *slot = Some(color),
                    None if own => problems.push(Kind::BadColor(shown(key))),
                    None => {}
                },
                _ if own => problems.push(Kind::WrongType(shown(key))),
                _ => {}
            }
            if own {
                continue;
            }
        }
        let Some(slot) = token_slot(&mut tokens, key) else {
            problems.push(Kind::UnknownKey(shown(key)));
            continue;
        };
        match value {
            Value::Str(text) => match parse_hex(text) {
                Some(color) => {
                    *slot = color;
                    set.insert(key.as_str());
                }
                None => problems.push(Kind::BadColor(shown(key))),
            },
            _ => problems.push(Kind::WrongType(shown(key))),
        }
    }
    // A new accent brings its translucent variants along (same alpha as the base, new colour).
    if set.contains("accent") {
        let accent = tokens.verdigris;
        let derive = |keep: Color| Color {
            r: accent.r,
            g: accent.g,
            b: accent.b,
            a: keep.a,
        };
        let base_tokens = base.tokens();
        if !set.contains("accent_soft") {
            tokens.verdigris_soft = derive(base_tokens.verdigris_soft);
        }
        if !set.contains("accent_soft_strong") {
            tokens.verdigris_soft_strong = derive(base_tokens.verdigris_soft_strong);
        }
        if !set.contains("accent_border") {
            tokens.verdigris_border = derive(base_tokens.verdigris_border);
        }
        if !set.contains("accent_border_soft") {
            tokens.verdigris_border_soft = derive(base_tokens.verdigris_border_soft);
        }
        if !set.contains("accent_glow") {
            tokens.verdigris_glow = derive(base_tokens.verdigris_glow);
        }
    }

    // Terminal colours.
    let mut terminal_set: HashSet<&str> = HashSet::new();
    // The array first, so that the named entries refine it.
    let mut ordered: Vec<&(String, Value)> = raw
        .terminal
        .iter()
        .filter(|(key, _)| key == "ansi")
        .collect();
    ordered.extend(raw.terminal.iter().filter(|(key, _)| key != "ansi"));
    for (key, value) in ordered {
        let key = key.as_str();
        if key == "ansi" {
            match value {
                Value::Array(items) if items.len() == 16 => {
                    let colors: Vec<Option<Rgb>> =
                        items.iter().map(|item| parse_rgb(item)).collect();
                    if colors.iter().all(Option::is_some) {
                        for (slot, color) in palette.ansi.iter_mut().zip(colors) {
                            *slot = color.unwrap_or(*slot);
                        }
                        terminal_set.insert("ansi");
                    } else {
                        problems.push(Kind::BadColor("ansi".to_owned()));
                    }
                }
                Value::Array(_) => problems.push(Kind::BadAnsi),
                _ => problems.push(Kind::WrongType("ansi".to_owned())),
            }
            continue;
        }
        let slot: Option<&mut Rgb> = match key {
            "foreground" => Some(&mut palette.foreground),
            "background" => Some(&mut palette.background),
            "cursor" => Some(&mut palette.cursor),
            "selection" => Some(&mut palette.selection),
            "search_match" => Some(&mut palette.search_match),
            "search_match_active" => Some(&mut palette.search_match_active),
            _ => ANSI_NAMES
                .iter()
                .position(|name| *name == key)
                .map(|i| &mut palette.ansi[i]),
        };
        let Some(slot) = slot else {
            problems.push(Kind::UnknownKey(shown(key)));
            continue;
        };
        match value {
            Value::Str(text) => match parse_rgb(text) {
                Some(color) => {
                    *slot = color;
                    terminal_set.insert(key);
                }
                None => problems.push(Kind::BadColor(shown(key))),
            },
            _ => problems.push(Kind::WrongType(shown(key))),
        }
    }
    // The terminal background is the pane, the text and the cursor follow the UI unless set.
    let opaque = schemes::rgb_of;
    if !terminal_set.contains("background") {
        palette.background = opaque(tokens.pane);
    }
    if !terminal_set.contains("foreground") && set.contains("text") {
        palette.foreground = opaque(tokens.text);
    }
    if !terminal_set.contains("cursor") && set.contains("copper") {
        palette.cursor = opaque(tokens.copper);
    }
    if !terminal_set.contains("search_match_active") && set.contains("copper") {
        palette.search_match_active = opaque(tokens.copper);
    }

    // Only what the file changed is held to the rules (the Patina schemes keep their original ANSI black).
    let background_changed = palette.background != base.palette().background;
    let mut ansi_to_check = [background_changed; 16];
    for (index, flag) in ansi_to_check.iter_mut().enumerate() {
        *flag |= palette.ansi[index] != base.palette().ansi[index];
    }
    let low = schemes::low_contrast(light, &tokens, &palette, &ansi_to_check);
    if !low.is_empty() {
        problems.push(Kind::LowContrast(low));
    }
    let id = format!("{CUSTOM_PREFIX}{}", stem.to_ascii_lowercase());
    Parsed {
        def: Some(CustomDef {
            id,
            name,
            light,
            tokens,
            palette,
            semantic,
        }),
        problems,
    }
}

/// A key name from the file for a message (bare keys only contain safe characters; quoted ones
/// lose control characters and those that reorder or hide text; the length is capped).
fn shown(key: &str) -> String {
    key.chars()
        .filter(|&c| !crate::cleantext::is_hidden(c))
        .take(MAX_NAME_CHARS)
        .collect()
}

// ---- Loading the folder ----

/// The result of reading the folder.
#[derive(Debug, Default)]
pub struct Loaded {
    pub schemes: Vec<Scheme>,
    /// One notice per file with problems (translated).
    pub notices: Vec<String>,
}

pub fn read_theme(path: &Path) -> Result<String, Kind> {
    let meta = fs::symlink_metadata(path).map_err(|_| Kind::Unreadable)?;
    if !meta.is_file() {
        return Err(Kind::NotRegular);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(Kind::TooLarge);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| Kind::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Kind::TooLarge);
    }
    String::from_utf8(bytes).map_err(|_| Kind::NotUtf8)
}

/// A file name for a message: control characters and those that reorder or hide text become '?'.
fn shown_file(name: &str) -> String {
    name.chars()
        .map(|c| {
            if crate::cleantext::is_hidden(c) {
                '?'
            } else {
                c
            }
        })
        .take(MAX_NAME_CHARS + 8)
        .collect()
}

fn notice(file: &str, problems: &[Kind]) -> String {
    let mut reasons: Vec<String> = problems
        .iter()
        .take(MAX_REASONS)
        .map(Kind::reason)
        .collect();
    if problems.len() > MAX_REASONS {
        reasons.push(fill(
            tr("and {count} more"),
            &[("count", &(problems.len() - MAX_REASONS).to_string())],
        ));
    }
    fill(
        tr("Color scheme file {file}: {reasons}."),
        &[("file", file), ("reasons", &reasons.join("; "))],
    )
}

/// The entries of a theme folder that may be theme files, sorted by name: named `<stem>.toml`
/// (any case of the ending), no folders. Looks at the first `MAX_ENTRIES` entries; `to_text`
/// turns a file name into text (`None` skips the entry). Each: the name, the path, and whether
/// it is a regular file (a link is not followed).
pub fn candidate_files(
    entries: fs::ReadDir,
    to_text: impl Fn(&std::ffi::OsStr) -> Option<String>,
) -> Vec<(String, PathBuf, bool)> {
    let mut files: Vec<(String, PathBuf, bool)> = Vec::new();
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let Some(name) = to_text(entry.file_name().as_os_str()) else {
            continue;
        };
        if !theme_file_name(&name) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        // Folders are not theme files; a link is reported (it is not followed).
        if kind.is_dir() {
            continue;
        }
        files.push((name, entry.path(), kind.is_file()));
    }
    files.sort();
    files
}

/// Reads all theme files of `dir` and returns the usable schemes. Never fails; a missing folder is no problem.
pub fn load_dir(dir: &Path) -> Loaded {
    let mut loaded = Loaded::default();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return loaded
        }
        Err(err) => {
            log::warn!("theme folder could not be read: {:?}", err.kind());
            loaded
                .notices
                .push(tr("The folder with color scheme files could not be read.").to_owned());
            return loaded;
        }
    };
    let mut files = candidate_files(entries, |name| Some(name.to_string_lossy().into_owned()));
    let skipped = files.len().saturating_sub(MAX_THEMES);
    files.truncate(MAX_THEMES);

    let mut ids: HashSet<String> = HashSet::new();
    let mut names: HashSet<String> = schemes::BUILT_IN
        .iter()
        .map(|scheme| scheme.name().to_lowercase())
        .collect();
    for (name, path, regular) in files {
        let shown_name = shown_file(&name);
        let stem = &name[..name.len() - ".toml".len()];
        let fail = |loaded: &mut Loaded, problems: Vec<Kind>| {
            let codes: Vec<&str> = problems.iter().map(Kind::code).collect();
            log::warn!("color scheme file {shown_name}: {}", codes.join(","));
            loaded.notices.push(notice(&shown_name, &problems));
        };
        if !stem_ok(stem) {
            fail(&mut loaded, vec![Kind::BadFileName]);
            continue;
        }
        if !regular {
            fail(&mut loaded, vec![Kind::NotRegular]);
            continue;
        }
        let text = match read_theme(&path) {
            Ok(text) => text,
            Err(kind) => {
                fail(&mut loaded, vec![kind]);
                continue;
            }
        };
        let Parsed { def, mut problems } = parse(stem, &text);
        let Some(def) = def else {
            fail(&mut loaded, problems);
            continue;
        };
        // Both checked before either is taken: a file rejected for its name must not keep its
        // id from a later file (`Dark.toml` and `dark.toml` share `custom:dark`).
        let lower = def.name.to_lowercase();
        if ids.contains(&def.id) || names.contains(&lower) {
            problems.push(Kind::DuplicateName);
            fail(&mut loaded, problems);
            continue;
        }
        ids.insert(def.id.clone());
        names.insert(lower);
        match schemes::intern(def) {
            Some(scheme) => loaded.schemes.push(scheme),
            None => problems.push(Kind::TooManyChanges),
        }
        if !problems.is_empty() {
            fail(&mut loaded, problems);
        }
    }
    if skipped > 0 {
        log::warn!("color scheme files: {skipped} over the limit ignored");
        loaded.notices.push(fill(
            tr("There are more than {limit} color scheme files; {count} of them are ignored."),
            &[
                ("limit", &MAX_THEMES.to_string()),
                ("count", &skipped.to_string()),
            ],
        ));
    }
    loaded
}

/// Reads the folder and replaces the custom schemes in the registry. Returns the notices.
pub fn reload(dir: Option<&Path>) -> Vec<String> {
    let loaded = dir.map(load_dir).unwrap_or_default();
    schemes::set_custom(loaded.schemes);
    loaded.notices
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn temp_dir(name: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(name)
    }

    fn rgb8(c: Color) -> (u8, u8, u8) {
        (
            (c.r * 255.0).round() as u8,
            (c.g * 255.0).round() as u8,
            (c.b * 255.0).round() as u8,
        )
    }

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex("#ff8000").map(rgb8), Some((255, 128, 0)));
        let translucent = parse_hex("#00000080").unwrap();
        assert!((translucent.a - 128.0 / 255.0).abs() < 0.001);
        for bad in [
            "ff8000",
            "#ff80",
            "#ff80001",
            "#gg0000",
            "",
            "#",
            "#ff 000",
            "#ff8000ffff",
            "rgb(1,2,3)",
            "#ＦＦ0000",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
        assert_eq!(
            parse_rgb("#102030"),
            Some(Rgb {
                r: 0x10,
                g: 0x20,
                b: 0x30
            })
        );
        assert_eq!(
            parse_rgb("#10203040"),
            None,
            "terminal colours have no alpha"
        );
    }

    #[test]
    fn a_minimal_file_works_and_starts_from_patina() {
        let parsed = parse("mini", "name = \"Mini\"\n");
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let def = parsed.def.unwrap();
        assert_eq!(
            (def.id.as_str(), def.name.as_str(), def.light),
            ("custom:mini", "Mini", false)
        );
        assert_eq!(def.tokens, theme_dark());
        let light = parse("L", "name = \"L\"\nlight = true\n").def.unwrap();
        assert!(light.light);
        assert_eq!(light.tokens, crate::theme::LIGHT);
        assert_eq!(light.id, "custom:l", "ids are lower case");
    }

    fn theme_dark() -> Tokens {
        crate::theme::DARK
    }

    #[test]
    fn extends_starts_from_a_built_in_and_overrides_values() {
        let text = "name = \"Mine\"\nextends = \"Graphite\"\n[colors]\naccent = \"#e0568f\"\ntext = \"#ffffff\"\n[terminal]\nred = \"#ff6060\"\n";
        let parsed = parse("mine", text);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let def = parsed.def.unwrap();
        let graphite = Scheme::Graphite;
        assert!(!def.light);
        assert_eq!(rgb8(def.tokens.verdigris), (0xe0, 0x56, 0x8f));
        assert_eq!(rgb8(def.tokens.text), (255, 255, 255));
        assert_eq!(
            def.tokens.window,
            graphite.tokens().window,
            "the rest comes from the base"
        );
        // The accent brings its translucent variants.
        assert_eq!(rgb8(def.tokens.verdigris_soft), (0xe0, 0x56, 0x8f));
        assert_eq!(
            def.tokens.verdigris_soft.a,
            graphite.tokens().verdigris_soft.a
        );
        assert_eq!(rgb8(def.tokens.verdigris_glow), (0xe0, 0x56, 0x8f));
        assert_eq!(
            def.palette.ansi[1],
            Rgb {
                r: 255,
                g: 0x60,
                b: 0x60
            }
        );
        assert_eq!(def.palette.ansi[2], graphite.palette().ansi[2]);
        assert_eq!(
            def.palette.foreground,
            Rgb {
                r: 255,
                g: 255,
                b: 255
            },
            "the terminal text follows `text`"
        );
        // A light flag from the base.
        assert!(
            parse("p", "name = \"P\"\nextends = \"paper\"\n")
                .def
                .unwrap()
                .light
        );
        assert!(
            !parse("p", "name = \"P\"\nextends = \"paper\"\nlight = false\n")
                .def
                .unwrap()
                .light
        );
    }

    #[test]
    fn explicit_soft_colors_are_not_overwritten_by_the_accent() {
        let text = "name = \"A\"\n[colors]\naccent = \"#112233\"\naccent_soft = \"#ff000040\"\n";
        let def = parse("a", text).def.unwrap();
        assert_eq!(rgb8(def.tokens.verdigris_soft), (255, 0, 0));
        assert!((def.tokens.verdigris_soft.a - 64.0 / 255.0).abs() < 0.001);
    }

    #[test]
    fn a_full_file_sets_everything() {
        let mut text = String::from("name = \"Full\"\nlight = false\n[colors]\n");
        for (i, key) in TOKEN_KEYS.iter().enumerate() {
            text.push_str(&format!(
                "{key} = \"#{:02x}{:02x}{:02x}\"\n",
                i * 5 + 1,
                200 - i,
                30 + i
            ));
        }
        text.push_str("[terminal]\nforeground = \"#101010\"\nbackground = \"#202020\"\ncursor = \"#303030\"\nselection = \"#404040\"\n");
        text.push_str("search_match = \"#505050\"\nsearch_match_active = \"#606060\"\nansi = [\n");
        for i in 0..16 {
            text.push_str(&format!("  \"#{:02x}0000\",\n", i * 10));
        }
        text.push_str("]\n");
        let parsed = parse("full", &text);
        // Only the contrast warning is expected (the colours are arbitrary).
        assert!(
            parsed
                .problems
                .iter()
                .all(|p| matches!(p, Kind::LowContrast(_))),
            "{:?}",
            parsed.problems
        );
        let def = parsed.def.unwrap();
        assert_eq!(rgb8(def.tokens.window), (1, 200, 30));
        assert_eq!(
            def.palette.background,
            Rgb {
                r: 0x20,
                g: 0x20,
                b: 0x20
            },
            "an explicit terminal background wins"
        );
        assert_eq!(def.palette.ansi[15], Rgb { r: 150, g: 0, b: 0 });
        assert_eq!(
            def.palette.search_match,
            Rgb {
                r: 0x50,
                g: 0x50,
                b: 0x50
            }
        );
        // Every key of the table exists on the tokens (the macro would not compile otherwise) and the keys are unique.
        let unique: HashSet<_> = TOKEN_KEYS.iter().collect();
        assert_eq!(unique.len(), TOKEN_KEYS.len());
    }

    #[test]
    fn named_ansi_keys_refine_the_array() {
        let mut text =
            String::from("name = \"N\"\n[terminal]\nbright_white = \"#ffffff\"\nansi = [");
        for _ in 0..16 {
            text.push_str("\"#808080\", ");
        }
        text.push_str("]\n");
        let def = parse("n", &text).def.unwrap();
        assert_eq!(
            def.palette.ansi[3],
            Rgb {
                r: 128,
                g: 128,
                b: 128
            }
        );
        assert_eq!(
            def.palette.ansi[15],
            Rgb {
                r: 255,
                g: 255,
                b: 255
            }
        );
    }

    #[test]
    fn broken_values_are_skipped_and_reported() {
        let text = "name = \"B\"\nlight = \"yes\"\nextends = \"nothing\"\ncolour = 1\n\
                    [colors]\naccent = \"#12\"\ntext = 5\nbogus = \"#ffffff\"\nwindow = \"#0a0b0c\"\n\
                    [terminal]\nansi = [\"#000000\"]\nred = \"red\"\nfoo = \"#ffffff\"\ncursor = \"#10203040\"\n\
                    [mystery]\nx = 1\nthis is not toml\n";
        let parsed = parse("b", text);
        let codes: Vec<&str> = parsed.problems.iter().map(Kind::code).collect();
        for expected in [
            "wrong_type",
            "unknown_base",
            "unknown_key",
            "bad_color",
            "bad_ansi",
            "unknown_section",
            "syntax",
        ] {
            assert!(codes.contains(&expected), "{expected} in {codes:?}");
        }
        let def = parsed
            .def
            .expect("a broken value does not make the file unusable");
        assert_eq!(
            rgb8(def.tokens.window),
            (0x0a, 0x0b, 0x0c),
            "good values are still applied"
        );
        assert_eq!(
            def.tokens.verdigris,
            crate::theme::DARK.verdigris,
            "a bad value keeps the base"
        );
        assert_eq!(def.palette.cursor, crate::colors::PATINA_DARK.cursor);
    }

    #[test]
    fn a_file_without_a_usable_name_is_dropped() {
        assert!(parse("x", "[colors]\ntext = \"#ffffff\"\n").def.is_none());
        assert_eq!(
            parse("x", "light = true\n").problems,
            vec![Kind::MissingName]
        );
        for bad in [
            "name = 5\n",
            "name = \"\"\n",
            "name = \"   \"\n",
            "name = \"a\\u0007b\"\n",
            "name = \"a\\u202eb\"\n",
        ] {
            let parsed = parse("x", bad);
            assert!(parsed.def.is_none(), "{bad}");
            assert!(parsed.problems.contains(&Kind::BadName), "{bad}");
        }
        let long = format!("name = \"{}\"\n", "n".repeat(41));
        assert!(parse("x", &long).def.is_none());
        assert!(parse("x", "").def.is_none());
        assert!(parse("x", "garbage\n").def.is_none());
    }

    #[test]
    fn a_second_value_of_the_same_key_is_ignored() {
        let parsed = parse(
            "d",
            "name = \"D\"\n[colors]\nwindow = \"#010203\"\nwindow = \"#ffffff\"\n",
        );
        assert!(parsed
            .problems
            .contains(&Kind::DuplicateKey("window".into())));
        assert_eq!(rgb8(parsed.def.unwrap().tokens.window), (1, 2, 3));
    }

    #[test]
    fn low_contrast_is_warned_about_but_used() {
        let parsed = parse("lc", "name = \"LC\"\n[colors]\ntext = \"#202020\"\n");
        assert!(parsed.def.is_some());
        assert!(parsed
            .problems
            .iter()
            .any(|p| matches!(p, Kind::LowContrast(what) if what.contains(&"text on pane"))));
        let ok = parse("ok", "name = \"OK\"\n");
        assert!(ok.problems.is_empty());
    }

    #[test]
    fn stems_and_names() {
        for ok in ["a", "My-Theme_2", &"x".repeat(40)] {
            assert!(stem_ok(ok), "{ok}");
        }
        for bad in ["", "a b", "ä", "a.b", "../x", &"x".repeat(41), "a/b"] {
            assert!(!stem_ok(bad), "{bad}");
        }
    }

    #[test]
    fn the_folder_is_read_with_all_its_rules() {
        let dir = temp_dir("load");
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("aaa.toml", "name = \"Alpha\"\nextends = \"paper\"\n");
        write("bbb.toml", "name = \"Beta\"\n[colors]\ntext = \"nope\"\n");
        write("ccc.toml", "name = \"alpha\"\n"); // same name as aaa (any case)
        write("ddd.toml", "no name here\n");
        write("eee.toml", "name = \"Patina Dark\"\n"); // a built-in's name
        write(
            "fff.toml",
            &format!("name = \"Big\"\n# {}\n", "x".repeat(40_000)),
        );
        write("ggg.toml.bak", "name = \"Bak\"\n");
        write("notes.txt", "name = \"Txt\"\n");
        write("bad name.toml", "name = \"Space\"\n");
        fs::create_dir(dir.join("folder.toml")).unwrap();
        fs::write(dir.join("target"), "name = \"Linked\"\n").unwrap();
        symlink(dir.join("target"), dir.join("hhh.toml")).unwrap();
        let loaded = load_dir(&dir);
        let names: Vec<&str> = loaded.schemes.iter().map(|s| s.name()).collect();
        assert_eq!(names, ["Alpha", "Beta"], "{:?}", loaded.notices);
        assert_eq!(loaded.schemes[0].id(), "custom:aaa");
        assert!(loaded.schemes[0].light(), "extends paper");
        // One notice per file with problems: bbb (bad value), ccc, ddd, eee, fff, hhh, "bad name"; none for the ignored files.
        assert_eq!(loaded.notices.len(), 7, "{:#?}", loaded.notices);
        let all = loaded.notices.join("\n");
        for needle in [
            "bbb.toml",
            "ccc.toml",
            "ddd.toml",
            "eee.toml",
            "fff.toml",
            "hhh.toml",
            "bad name.toml",
        ] {
            assert!(all.contains(needle), "{needle} in {all}");
        }
        for ignored in ["ggg", "notes", "folder"] {
            assert!(!all.contains(ignored), "{ignored}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn at_most_32_files_are_used() {
        let dir = temp_dir("many");
        for i in 0..33 {
            fs::write(
                dir.join(format!("t{i:02}.toml")),
                format!("name = \"Theme {i:02}\"\n"),
            )
            .unwrap();
        }
        let loaded = load_dir(&dir);
        assert_eq!(loaded.schemes.len(), MAX_THEMES);
        assert_eq!(loaded.schemes.last().map(|s| s.name()), Some("Theme 31"));
        assert_eq!(loaded.notices.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_folder_is_fine_and_a_file_in_its_place_too() {
        let dir = temp_dir("none");
        let missing = dir.join("nothing");
        let loaded = load_dir(&missing);
        assert!(loaded.schemes.is_empty() && loaded.notices.is_empty());
        let file = dir.join("file");
        fs::write(&file, "x").unwrap();
        assert!(load_dir(&file).notices.is_empty());
        assert_eq!(dir_stamp(&missing), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_stamp_sees_additions_edits_and_removals() {
        let dir = temp_dir("stamp");
        let empty = dir_stamp(&dir).unwrap();
        fs::write(dir.join("a.toml"), "name = \"A\"\n").unwrap();
        let one = dir_stamp(&dir).unwrap();
        assert_ne!(empty, one);
        fs::write(dir.join("a.toml"), "name = \"AA\"\n").unwrap();
        assert_ne!(one, dir_stamp(&dir).unwrap(), "the size changed");
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let two = dir_stamp(&dir).unwrap();
        fs::write(dir.join("other.txt"), "y").unwrap();
        assert_eq!(two, dir_stamp(&dir).unwrap(), "other files do not count");
        fs::remove_file(dir.join("a.toml")).unwrap();
        assert_ne!(two, dir_stamp(&dir).unwrap());
        assert_eq!(dir_stamp(&dir).unwrap().1, empty.1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_replaces_the_registry_and_an_unchanged_file_keeps_its_scheme() {
        let dir = temp_dir("reload");
        fs::write(dir.join("one.toml"), "name = \"Reload One\"\n").unwrap();
        assert!(reload(Some(&dir)).is_empty());
        let first = schemes::find("custom:one").unwrap();
        assert!(reload(Some(&dir)).is_empty());
        assert_eq!(
            schemes::find("custom:one"),
            Some(first),
            "equal content: the same scheme"
        );
        fs::write(
            dir.join("one.toml"),
            "name = \"Reload One\"\n[colors]\naccent = \"#123456\"\n",
        )
        .unwrap();
        reload(Some(&dir));
        let changed = schemes::find("custom:one").unwrap();
        assert_ne!(changed, first);
        assert_eq!(
            schemes::current_version(first),
            Some(changed),
            "the id leads to the new version"
        );
        fs::remove_file(dir.join("one.toml")).unwrap();
        reload(Some(&dir));
        assert_eq!(schemes::find("custom:one"), None);
        assert_eq!(schemes::current_version(changed), None);
        reload(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notices_name_the_file_and_the_reason_but_no_values() {
        let text = notice(
            "x.toml",
            &[
                Kind::BadColor("accent".into()),
                Kind::UnknownKey("foo".into()),
            ],
        );
        assert!(
            text.contains("x.toml") && text.contains("accent") && text.contains("foo"),
            "{text}"
        );
        let many: Vec<Kind> = (0..9).map(|i| Kind::UnknownKey(format!("k{i}"))).collect();
        let text = notice("y.toml", &many);
        assert!(
            text.contains("k3") && !text.contains("k4") && text.contains("5 more"),
            "{text}"
        );
    }

    /// `success` and `warning` only feed the 3.1 look; `danger` and `info` do that and keep their
    /// older meaning. A bad value is reported and skipped.
    #[test]
    fn status_colors_fill_the_semantic_overrides() {
        let parsed = parse(
            "s",
            "name = \"S\"\n[colors]\nsuccess = \"#102030\"\nwarning = \"#405060\"\ndanger = \"#708090\"\ninfo = \"#a0b0c0\"\n",
        );
        // Only the contrast warning is expected (the colours are arbitrary).
        assert!(
            parsed
                .problems
                .iter()
                .all(|p| matches!(p, Kind::LowContrast(_))),
            "{:?}",
            parsed.problems
        );
        let def = parsed.def.unwrap();
        let hex = |c: Option<iced::Color>| c.map(rgb8);
        assert_eq!(hex(def.semantic.success), Some((0x10, 0x20, 0x30)));
        assert_eq!(hex(def.semantic.warning), Some((0x40, 0x50, 0x60)));
        assert_eq!(hex(def.semantic.danger), Some((0x70, 0x80, 0x90)));
        assert_eq!(hex(def.semantic.info), Some((0xa0, 0xb0, 0xc0)));
        assert_eq!(rgb8(def.tokens.live_text), (0x70, 0x80, 0x90));
        let bad = parse(
            "s",
            "name = \"S\"\n[colors]\nsuccess = \"green\"\nwarning = 3\n",
        );
        assert_eq!(bad.problems.len(), 2, "{:?}", bad.problems);
        assert!(bad.def.unwrap().semantic.success.is_none());
    }

    /// The example file of docs/colour-schemes.md: parses without a single problem, names every
    /// key of the `[colors]` table and the whole `[terminal]` table, and starts from the base it
    /// says.
    #[test]
    fn the_documented_example_is_complete_and_valid() {
        let page = include_str!("../docs/colour-schemes.md");
        let start = page
            .find("```toml\nname = \"Plum\"")
            .expect("the example file")
            + "```toml\n".len();
        let example = &page[start..start + page[start..].find("```").unwrap()];
        let parsed = parse("plum", example);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let def = parsed.def.unwrap();
        assert_eq!(def.name, "Plum");
        for key in TOKEN_KEYS {
            assert!(
                example
                    .lines()
                    .any(|line| line.starts_with(&format!("{key} = "))),
                "the documented example lacks `{key}`"
            );
        }
        for key in [
            "foreground",
            "background",
            "cursor",
            "selection",
            "search_match",
            "search_match_active",
            "ansi",
        ] {
            assert!(
                example
                    .lines()
                    .any(|line| line.starts_with(&format!("{key} = "))),
                "the documented example lacks `{key}`"
            );
        }
        // The example is Deep Blue with a plum accent: the other colours are Deep Blue's.
        assert_eq!(
            rgb8(def.tokens.window),
            rgb8(Scheme::DeepBlue.tokens().window)
        );
        assert_eq!(rgb8(def.tokens.verdigris), (0xc0, 0x6a, 0xd8));
        // Every id the page names for `extends` exists.
        for id in [
            "patina-dark",
            "patina-light",
            "blue-white",
            "deep-blue",
            "graphite",
            "paper",
            "high-contrast",
        ] {
            assert!(example.contains(id), "{id}");
            assert!(schemes::BUILT_IN.iter().any(|scheme| scheme.id() == id));
        }
    }

    /// File names with non-ASCII characters (or no valid UTF-8 at all) must never crash the listing:
    /// the old suffix check cut the name at a byte offset inside a character.
    #[test]
    fn odd_file_names_are_listed_without_a_panic() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        assert!(
            theme_file_name("a.toml") && theme_file_name("A.TOML") && theme_file_name("é.toml")
        );
        for no in [
            "café.txt",
            "日本語.txt",
            ".toml",
            "é",
            "日本.md",
            "x.tom",
            "日.tomlé",
        ] {
            assert!(!theme_file_name(no), "{no}");
        }
        let dir = temp_dir("odd-names");
        for name in ["café.txt", "日本語.txt", "é.toml", "日本語.TOML"] {
            fs::write(dir.join(name), "name = \"X\"\n").unwrap();
        }
        // A name that is not UTF-8: 0xE9 alone is Latin-1 "é".
        let raw = OsString::from_vec(b"caf\xe9.toml".to_vec());
        fs::write(dir.join(&raw), "name = \"X\"\n").unwrap();
        let raw_other = OsString::from_vec(b"caf\xe9.txt".to_vec());
        fs::write(dir.join(&raw_other), "x").unwrap();
        assert!(dir_stamp(&dir).is_some());
        let before = dir_stamp(&dir);
        fs::write(dir.join("é.toml"), "name = \"Y\"\n# changed\n").unwrap();
        assert_ne!(
            before,
            dir_stamp(&dir),
            "a change to a non-ASCII file name is seen"
        );
        let loaded = load_dir(&dir);
        // None of them is a usable scheme (the file name must be plain ASCII), each one is reported, nothing panics.
        assert!(loaded.schemes.is_empty());
        assert_eq!(loaded.notices.len(), 3, "{:?}", loaded.notices);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Key and file names from a theme file reach a notice without characters that reorder or
    /// hide text (a quoted key or a file name may hold them).
    #[test]
    fn notice_names_lose_bidi_and_invisible_characters() {
        assert_eq!(shown("a\u{202E}b\u{2066}c\u{200B}d\u{1}e\u{FEFF}"), "abcde");
        assert_eq!(shown_file("x\u{202E}y\u{7}.toml"), "x?y?.toml");
        let parsed = parse(
            "spoof",
            "name = \"Spoof\"\n[colors]\n\"\u{202E}evil\u{2069}\" = \"#000000\"\n",
        );
        let unknown: Vec<&Kind> = parsed
            .problems
            .iter()
            .filter(|p| matches!(p, Kind::UnknownKey(_)))
            .collect();
        assert_eq!(
            unknown,
            [&Kind::UnknownKey("evil".into())],
            "{:?}",
            parsed.problems
        );

        let dir = temp_dir("bidi-name");
        fs::write(dir.join("a\u{202E}b.toml"), "name = \"Bidi\"\n").unwrap();
        let loaded = load_dir(&dir);
        assert!(loaded.schemes.is_empty());
        assert_eq!(loaded.notices.len(), 1, "{:?}", loaded.notices);
        assert!(
            loaded.notices[0].contains("a?b.toml")
                && !loaded.notices[0].chars().any(crate::cleantext::is_hidden),
            "{:?}",
            loaded.notices
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file rejected for its name must not keep its id: `Dark.toml` (a built-in's name) and
    /// `dark.toml` share the id `custom:dark`, and the second one is still loaded.
    #[test]
    fn a_file_rejected_for_its_name_does_not_block_its_id() {
        let dir = temp_dir("case-ids");
        fs::write(dir.join("Dark.toml"), "name = \"Patina Dark\"\n").unwrap();
        fs::write(dir.join("dark.toml"), "name = \"Case Dark\"\n").unwrap();
        let loaded = load_dir(&dir);
        let names: Vec<&str> = loaded.schemes.iter().map(|s| s.name()).collect();
        assert_eq!(names, ["Case Dark"], "{:?}", loaded.notices);
        assert_eq!(loaded.schemes[0].id(), "custom:dark");
        assert_eq!(loaded.notices.len(), 1, "{:?}", loaded.notices);
        assert!(
            loaded.notices[0].contains("Dark.toml"),
            "{:?}",
            loaded.notices
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_after_a_broken_header_are_skipped() {
        let parsed = parse(
            "broken",
            "name = \"Broken\"\n[colors.extra]\nwindow = \"#102030\"\n",
        );
        assert!(
            parsed.problems.contains(&Kind::Syntax),
            "{:?}",
            parsed.problems
        );
        let def = parsed.def.unwrap();
        assert_eq!(def.name, "Broken");
        assert_eq!(
            rgb8(def.tokens.window),
            rgb8(Scheme::PatinaDark.tokens().window),
            "not read as [colors]"
        );
        assert!(
            !parsed
                .problems
                .iter()
                .any(|p| matches!(p, Kind::UnknownKey(_) | Kind::BadColor(_))),
            "{:?}",
            parsed.problems
        );
    }

    #[test]
    fn german_reasons_exist() {
        use crate::i18n::{set_language, Lang};
        let kinds = [
            Kind::Unreadable,
            Kind::TooLarge,
            Kind::NotUtf8,
            Kind::NotRegular,
            Kind::BadFileName,
            Kind::Syntax,
            Kind::MissingName,
            Kind::BadName,
            Kind::DuplicateName,
            Kind::UnknownSection,
            Kind::UnknownKey("k".into()),
            Kind::DuplicateKey("k".into()),
            Kind::WrongType("k".into()),
            Kind::BadColor("k".into()),
            Kind::BadAnsi,
            Kind::UnknownBase,
            Kind::LowContrast(vec!["text on pane", "terminal colours"]),
            Kind::TooManyChanges,
            Kind::Newer(4),
        ];
        let english: Vec<String> = kinds.iter().map(Kind::reason).collect();
        set_language(Lang::De);
        let german: Vec<String> = kinds.iter().map(Kind::reason).collect();
        let notice_de = notice("f.toml", &[Kind::Syntax]);
        set_language(Lang::En);
        for (en, de) in english.iter().zip(&german) {
            assert_ne!(en, de, "{en}");
        }
        assert!(notice_de.contains("Farbschema"), "{notice_de}");
    }
}
