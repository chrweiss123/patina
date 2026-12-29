// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings fields of a plugin (manifest `[[setting]]`, API 2): text, number, switch, choice,
//! list and secret. API 4 adds sections (consecutive fields of one section share a card), a
//! unit after a number and up to 64 fields. API 5 adds colour dots on the options of a choice
//! (`option_colors`) and the type `multi` (several options at once, a list of their values).
//! Patina builds the plugin's settings page from them, keeps the values the user
//! saves in a file of its own (`$XDG_CONFIG_HOME/patina/plugin-settings/<name>.toml`, mode 600,
//! outside the plugin's folder so an update keeps them) and hands them to the plugin in every
//! request (`"settings"`). A secret field is kept in the system keyring like the `[secret]` token
//! and never reaches the plugin: Patina puts it into the header the manifest names.
//!
//! A stored value that is not valid (any more) is replaced by the default, and the page says so;
//! keys the manifest does not define are dropped at the next save.
//!
//! The fields are read in `manifest.rs`; this module holds the types, the checks and the values
//! file. Plain Rust (compiled in the fuzz crate too).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::{parse_line, scan_array, Line, Value as Toml};
use crate::i18n::{count_text, fill, tr, Lang};
use crate::plugin::manifest::{localized, SecretSpec};

/// The most `[[setting]]` tables of a manifest (API 4: [`MAX_SETTINGS_V4`]), and the most of
/// them of type secret.
pub const MAX_SETTINGS: usize = 16;
pub const MAX_SETTINGS_V4: usize = 64;
pub const MAX_SECRET_SETTINGS: usize = 3;
/// A field's label and description, in characters.
pub const MAX_LABEL: usize = 60;
pub const MAX_DESCRIPTION: usize = 200;
/// A section's title and a number's unit (API 4), in characters.
pub const MAX_SECTION: usize = 60;
pub const MAX_UNIT: usize = 12;
/// A text field: the longest `max_length`, and the default.
pub const MAX_TEXT: usize = 512;
pub const DEFAULT_MAX_TEXT: usize = 200;
/// A list: the most items (`max_items`) and the default.
pub const MAX_ITEMS: usize = 64;
pub const DEFAULT_MAX_ITEMS: usize = 16;
/// A list item: the longest `max_length`, and the default.
pub const MAX_ITEM: usize = 256;
pub const DEFAULT_MAX_ITEM: usize = 100;
/// Values of a choice.
pub const MAX_OPTIONS: usize = 16;
/// A pattern, in characters.
pub const MAX_PATTERN: usize = 200;
/// The values file that is read at most.
pub const MAX_VALUES_FILE: u64 = 32 << 10;
/// All values together as JSON in a request.
pub const MAX_SETTINGS_JSON: usize = 16 << 10;
/// The folder of the values files (in Patina's config folder).
pub const DIR: &str = "plugin-settings";

/// A settings field of the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingDef {
    /// A plugin name's rules: `[a-z0-9][a-z0-9-]{0,39}`, unique in the manifest.
    pub key: String,
    pub label: String,
    pub label_de: Option<String>,
    pub description: Option<String>,
    pub description_de: Option<String>,
    /// The card it is drawn in with the fields around it of the same section (API 4).
    pub section: Option<String>,
    pub section_de: Option<String>,
    /// Shown after a number (API 4).
    pub unit: Option<String>,
    pub unit_de: Option<String>,
    pub kind: Kind,
}

/// The most `[[setting]]` tables a manifest of API `api` may have.
pub fn max_settings(api: u32) -> usize {
    if api >= 4 {
        MAX_SETTINGS_V4
    } else {
        MAX_SETTINGS
    }
}

/// The type of a field, with its default and its rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text {
        default: String,
        required: bool,
        /// In characters.
        max_length: usize,
        pattern: Option<Pattern>,
    },
    /// Whole numbers only.
    Number {
        default: i64,
        min: i64,
        max: i64,
    },
    Switch {
        default: bool,
    },
    Choice {
        default: String,
        options: Vec<ChoiceOption>,
    },
    /// Several of the options at once (API 5): the value is a list of option values, each at
    /// most once (the page keeps them in the order of the options). Shown as a group of chips.
    Multi {
        default: Vec<String>,
        options: Vec<ChoiceOption>,
    },
    /// One-line texts.
    List {
        default: Vec<String>,
        required: bool,
        max_items: usize,
        /// Of each item, in characters.
        max_length: usize,
        pattern: Option<Pattern>,
    },
    /// A token in the system keyring, sent like the `[secret]` one (never to the plugin).
    Secret(SecretSpec),
}

/// A value of a choice and how the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
    pub label_de: Option<String>,
    /// A dot in this colour before the label (API 5, `option_colors`).
    pub color: Option<crate::plugin::ui::Color>,
}

impl ChoiceOption {
    pub fn label_in(&self, lang: Lang) -> &str {
        localized(&self.label, self.label_de.as_deref(), lang)
    }
}

/// The pattern a text (or each list item) must match as a whole: its source and the compiled
/// matcher (linear time, `rules::pattern`). Compared and shown by its source only.
#[derive(Clone)]
pub struct Pattern {
    source: String,
    matcher: Arc<crate::rules::pattern::Matcher>,
}

impl Pattern {
    /// `None` if `source` is empty, longer than [`MAX_PATTERN`] or no valid regular expression.
    pub fn new(source: &str) -> Option<Pattern> {
        if source.is_empty() || source.chars().count() > MAX_PATTERN {
            return None;
        }
        // The source must be a valid expression by itself: one that closes the wrapping group
        // (`a)|(b`) would escape it and match any text.
        crate::rules::pattern::compile(source, true, false).ok()?;
        let whole = format!(r"\A(?:{source})\z");
        let matcher = crate::rules::pattern::compile(&whole, true, false).ok()?;
        Some(Pattern {
            source: source.to_owned(),
            matcher: Arc::new(matcher),
        })
    }

    #[cfg(test)]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Whether `text` matches as a whole (a search that takes too long counts as no match).
    pub fn matches(&self, text: &str) -> bool {
        self.matcher.is_match(text).unwrap_or(false)
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for Pattern {}

impl std::fmt::Debug for Pattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pattern({:?})", self.source)
    }
}

/// A value of a field that is not a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(i64),
    Switch(bool),
    Choice(String),
    List(Vec<String>),
}

/// The values of a plugin's fields, by key (secret fields have none).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values(pub BTreeMap<String, Value>);

/// Why a value is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// Not the kind of value the field holds.
    Type,
    /// The field (or a list item) is empty and must not be.
    Empty,
    TooLong,
    /// A line break, a control or an invisible character.
    Hidden,
    /// Does not match the field's pattern.
    Pattern,
    /// A number outside its range.
    Range,
    NotAnOption,
    /// More list items than allowed.
    TooMany,
    /// All values together are larger than a request may carry ([`MAX_SETTINGS_JSON`]).
    TooLargeInTotal,
}

impl Invalid {
    /// What the user is told about a value of `def`.
    pub fn message(self, def: &SettingDef) -> String {
        match self {
            Invalid::Type => tr("Not a valid value for this field.").to_owned(),
            Invalid::Empty => tr("This field must not be empty.").to_owned(),
            Invalid::TooLong => {
                let max = match &def.kind {
                    Kind::Text { max_length, .. } | Kind::List { max_length, .. } => *max_length,
                    _ => 0,
                };
                count_text(
                    max,
                    "Too long: at most 1 character.",
                    "Too long: at most {count} characters.",
                )
            }
            Invalid::Hidden => {
                tr("No line breaks, control or invisible characters, please.").to_owned()
            }
            Invalid::Pattern => match &def.kind {
                Kind::List { .. } => {
                    tr("An entry is not in the format this plugin expects.").to_owned()
                }
                _ => tr("Not in the format this plugin expects.").to_owned(),
            },
            Invalid::Range => match &def.kind {
                Kind::Number { min, max, .. } => fill(
                    tr("A whole number from {min} to {max}."),
                    &[("min", &min.to_string()), ("max", &max.to_string())],
                ),
                _ => tr("Out of range.").to_owned(),
            },
            Invalid::NotAnOption => tr("Not one of the choices.").to_owned(),
            Invalid::TooMany => {
                let max = match &def.kind {
                    Kind::List { max_items, .. } => *max_items,
                    _ => 0,
                };
                fill(
                    tr("Too many entries: at most {max}."),
                    &[("max", &max.to_string())],
                )
            }
            Invalid::TooLargeInTotal => {
                tr("All settings of this plugin together are too large.").to_owned()
            }
        }
    }
}

impl SettingDef {
    pub fn label_in(&self, lang: Lang) -> &str {
        localized(&self.label, self.label_de.as_deref(), lang)
    }

    pub fn description_in(&self, lang: Lang) -> Option<&str> {
        match (lang, &self.description_de) {
            (Lang::De, Some(de)) => Some(de),
            _ => self.description.as_deref(),
        }
    }

    pub fn section_in(&self, lang: Lang) -> Option<&str> {
        let section = self.section.as_deref()?;
        Some(localized(section, self.section_de.as_deref(), lang))
    }

    pub fn unit_in(&self, lang: Lang) -> Option<&str> {
        let unit = self.unit.as_deref()?;
        Some(localized(unit, self.unit_de.as_deref(), lang))
    }

    pub fn is_secret(&self) -> bool {
        matches!(self.kind, Kind::Secret(_))
    }

    /// The default value (`None` for a secret).
    pub fn default_value(&self) -> Option<Value> {
        match &self.kind {
            Kind::Text { default, .. } => Some(Value::Text(default.clone())),
            Kind::Number { default, .. } => Some(Value::Number(*default)),
            Kind::Switch { default } => Some(Value::Switch(*default)),
            Kind::Choice { default, .. } => Some(Value::Choice(default.clone())),
            Kind::List { default, .. } | Kind::Multi { default, .. } => {
                Some(Value::List(default.clone()))
            }
            Kind::Secret(_) => None,
        }
    }
}

/// One line of text: no control, bidi or invisible characters, at most `max` characters, and
/// the pattern (if any) matched as a whole. `required`: not empty.
fn check_line(
    text: &str,
    required: bool,
    max: usize,
    pattern: Option<&Pattern>,
) -> Result<(), Invalid> {
    if text.is_empty() {
        return if required {
            Err(Invalid::Empty)
        } else {
            Ok(())
        };
    }
    if text.chars().any(crate::cleantext::is_hidden) {
        return Err(Invalid::Hidden);
    }
    if text.chars().count() > max {
        return Err(Invalid::TooLong);
    }
    if pattern.is_some_and(|pattern| !pattern.matches(text)) {
        return Err(Invalid::Pattern);
    }
    Ok(())
}

/// Whether `value` is valid for `def`.
pub fn validate(def: &SettingDef, value: &Value) -> Result<(), Invalid> {
    match (&def.kind, value) {
        (
            Kind::Text {
                required,
                max_length,
                pattern,
                ..
            },
            Value::Text(text),
        ) => check_line(text, *required, *max_length, pattern.as_ref()),
        (Kind::Number { min, max, .. }, Value::Number(n)) => {
            if (*min..=*max).contains(n) {
                Ok(())
            } else {
                Err(Invalid::Range)
            }
        }
        (Kind::Switch { .. }, Value::Switch(_)) => Ok(()),
        (Kind::Choice { options, .. }, Value::Choice(value)) => {
            if options.iter().any(|option| option.value == *value) {
                Ok(())
            } else {
                Err(Invalid::NotAnOption)
            }
        }
        (Kind::Multi { options, .. }, Value::List(chosen)) => {
            // Each an option, each once (so never more than there are options).
            let mut seen = std::collections::BTreeSet::new();
            if chosen.iter().all(|value| {
                options.iter().any(|option| option.value == *value) && seen.insert(value)
            }) {
                Ok(())
            } else {
                Err(Invalid::NotAnOption)
            }
        }
        (
            Kind::List {
                required,
                max_items,
                max_length,
                pattern,
                ..
            },
            Value::List(items),
        ) => {
            if *required && items.is_empty() {
                return Err(Invalid::Empty);
            }
            if items.len() > *max_items {
                return Err(Invalid::TooMany);
            }
            for item in items {
                check_line(item, true, *max_length, pattern.as_ref())?;
            }
            Ok(())
        }
        _ => Err(Invalid::Type),
    }
}

/// The defaults of every field that is not a secret.
pub fn defaults(defs: &[SettingDef]) -> Values {
    Values(
        defs.iter()
            .filter_map(|def| Some((def.key.clone(), def.default_value()?)))
            .collect(),
    )
}

/// The values of a values file, read leniently.
pub struct Loaded {
    /// A value for every field that is not a secret.
    pub values: Values,
    /// Fields whose stored value was not valid (the default is used): key and why.
    pub problems: Vec<(String, Invalid)>,
}

/// The value `raw` (as the file has it) for `def`, if it is the right kind.
fn from_toml(def: &SettingDef, raw: Toml) -> Option<Value> {
    match (&def.kind, raw) {
        (Kind::Text { .. }, Toml::Str(text)) => Some(Value::Text(text)),
        (Kind::Number { .. }, Toml::Int(n)) => Some(Value::Number(n)),
        (Kind::Switch { .. }, Toml::Bool(on)) => Some(Value::Switch(on)),
        (Kind::Choice { .. }, Toml::Str(text)) => Some(Value::Choice(text)),
        (Kind::List { .. } | Kind::Multi { .. }, Toml::Array(items)) => Some(Value::List(items)),
        _ => None,
    }
}

/// Reads the values of `defs` from `text` (a values file): every field gets the stored value if
/// it is valid, otherwise its default and a problem. Keys the manifest does not define, broken
/// lines and tables are ignored; of a key written twice the first counts.
pub fn parse_values(text: &str, defs: &[SettingDef]) -> Loaded {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut stored: BTreeMap<String, Toml> = BTreeMap::new();
    let mut index = 0;
    while index < lines.len() {
        let line = parse_line(lines[index]);
        index += 1;
        let (key, value) = match line {
            None | Some(Line::Blank) => continue,
            // The file has no tables; whatever follows one is not ours.
            Some(Line::Table(_) | Line::TableArray(_)) => break,
            Some(Line::Pair(key, value)) => (key, value),
            Some(Line::ArrayStart(key, first)) => match scan_array(first, &lines[index..]) {
                Ok((items, used)) => {
                    index += used;
                    (key, Toml::Array(items))
                }
                Err(skip) => {
                    index += skip;
                    continue;
                }
            },
        };
        stored.entry(key).or_insert(value);
    }
    let mut values = Values::default();
    let mut problems = Vec::new();
    for def in defs {
        let Some(default) = def.default_value() else {
            continue;
        };
        let value = match stored.remove(&def.key) {
            None => default,
            Some(raw) => match from_toml(def, raw) {
                None => {
                    problems.push((def.key.clone(), Invalid::Type));
                    default
                }
                Some(value) => match validate(def, &value) {
                    Ok(()) => value,
                    Err(why) => {
                        problems.push((def.key.clone(), why));
                        default
                    }
                },
            },
        };
        values.0.insert(def.key.clone(), value);
    }
    if check_total(&values).is_err() {
        problems.push((String::new(), Invalid::TooLargeInTotal));
        values = defaults(defs);
    }
    Loaded { values, problems }
}

/// The values file of plugin `plugin` (a valid plugin name) with `values`.
pub fn serialize_values(plugin: &str, values: &Values) -> String {
    let mut text = crate::formats::header_with_version(
        &format!("# Settings of the plugin \"{plugin}\" (Patina, Settings → Plugins).\n"),
        crate::formats::Kind::PluginSettings,
    );
    for (key, value) in &values.0 {
        let shown = match value {
            Value::Text(text) | Value::Choice(text) => crate::config::quote(text),
            Value::Number(n) => n.to_string(),
            Value::Switch(on) => on.to_string(),
            Value::List(items) => crate::config::array(items),
        };
        text += &format!("{key} = {shown}\n");
    }
    text
}

/// The values as the plugin gets them: texts and choices as strings, numbers as integers,
/// switches as booleans, lists as arrays of strings.
pub fn to_json(values: &Values) -> serde_json::Map<String, serde_json::Value> {
    values
        .0
        .iter()
        .map(|(key, value)| {
            let json = match value {
                Value::Text(text) | Value::Choice(text) => serde_json::Value::from(text.as_str()),
                Value::Number(n) => serde_json::Value::from(*n),
                Value::Switch(on) => serde_json::Value::from(*on),
                Value::List(items) => serde_json::Value::from(items.clone()),
            };
            (key.clone(), json)
        })
        .collect()
}

/// Whether the values fit into a request: at most [`MAX_SETTINGS_JSON`] bytes as JSON.
pub fn check_total(values: &Values) -> Result<(), Invalid> {
    let size = serde_json::to_vec(&to_json(values)).map_or(usize::MAX, |json| json.len());
    if size <= MAX_SETTINGS_JSON {
        Ok(())
    } else {
        Err(Invalid::TooLargeInTotal)
    }
}

/// `<config home>/patina/plugin-settings/<plugin>.toml`.
pub fn values_path(config_home: &Path, plugin: &str) -> PathBuf {
    config_home
        .join("patina")
        .join(DIR)
        .join(format!("{plugin}.toml"))
}

/// `$XDG_CONFIG_HOME` (or `~/.config`). Tests never touch the real one.
pub fn config_home() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::envpath::config_home_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// The values of `defs` from the file at `path`: the defaults if it is missing; if it cannot be
/// read (too large, not a regular file, a link, not UTF-8) the defaults too, with a problem.
pub fn load(path: &Path, defs: &[SettingDef]) -> Loaded {
    match read_values_file(path) {
        Ok(None) => Loaded {
            values: defaults(defs),
            problems: Vec::new(),
        },
        Ok(Some(text)) => parse_values(&text, defs),
        Err(error) => {
            log::warn!(
                "plugins: the settings file {} could not be read: {error}",
                path.display()
            );
            Loaded {
                values: defaults(defs),
                problems: vec![(String::new(), Invalid::Type)],
            }
        }
    }
}

/// The text of a values file, never through a symbolic link (`None`: there is none).
fn read_values_file(path: &Path) -> io::Result<Option<String>> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(io::Error::other(tr("not a regular file")));
        }
        Ok(_) => {}
    }
    crate::config::read_bounded(path, MAX_VALUES_FILE)
}

/// Saves `values` of plugin `plugin` at `path` (atomic, file 600, folder 700; a link there is
/// replaced, never followed).
pub fn save(path: &Path, plugin: &str, values: &Values) -> io::Result<()> {
    use std::io::Write;
    let text = serialize_values(plugin, values);
    crate::formats::backup_before_rewrite(
        path,
        crate::formats::Kind::PluginSettings,
        MAX_VALUES_FILE,
    )?;
    crate::config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

/// Removes the values file (a missing one is fine; a link is removed, not followed).
pub fn delete(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_def(required: bool, max: usize, pattern: Option<&str>) -> SettingDef {
        SettingDef {
            key: "path".into(),
            label: "Path".into(),
            label_de: Some("Pfad".into()),
            description: Some("Where.".into()),
            description_de: None,
            section: None,
            section_de: None,
            unit: None,
            unit_de: None,
            kind: Kind::Text {
                default: "/x".into(),
                required,
                max_length: max,
                pattern: pattern.map(|p| Pattern::new(p).unwrap()),
            },
        }
    }

    fn defs() -> Vec<SettingDef> {
        vec![
            text_def(true, 20, Some("/[a-z/]*")),
            SettingDef {
                key: "count".into(),
                label: "Count".into(),
                label_de: None,
                description: None,
                description_de: None,
                section: None,
                section_de: None,
                unit: None,
                unit_de: None,
                kind: Kind::Number {
                    default: 1,
                    min: 0,
                    max: 10,
                },
            },
            SettingDef {
                key: "on".into(),
                label: "On".into(),
                label_de: None,
                description: None,
                description_de: None,
                section: None,
                section_de: None,
                unit: None,
                unit_de: None,
                kind: Kind::Switch { default: false },
            },
            SettingDef {
                key: "level".into(),
                label: "Level".into(),
                label_de: None,
                description: None,
                description_de: None,
                section: None,
                section_de: None,
                unit: None,
                unit_de: None,
                kind: Kind::Choice {
                    default: "b".into(),
                    options: ["a", "b"]
                        .map(|v| ChoiceOption {
                            value: v.into(),
                            label: v.to_uppercase(),
                            label_de: None,
                            color: None,
                        })
                        .to_vec(),
                },
            },
            SettingDef {
                key: "hosts".into(),
                label: "Hosts".into(),
                label_de: None,
                description: None,
                description_de: None,
                section: None,
                section_de: None,
                unit: None,
                unit_de: None,
                kind: Kind::List {
                    default: Vec::new(),
                    required: false,
                    max_items: 2,
                    max_length: 10,
                    pattern: Some(Pattern::new("[a-z0-9.-]+").unwrap()),
                },
            },
        ]
    }

    #[test]
    fn a_field_of_one_character_says_so_in_the_singular() {
        let one = text_def(false, 1, None);
        assert_eq!(
            validate(&one, &Value::Text("ab".into())),
            Err(Invalid::TooLong)
        );
        assert_eq!(
            Invalid::TooLong.message(&one),
            "Too long: at most 1 character."
        );
        assert_eq!(
            Invalid::TooLong.message(&text_def(false, 16, None)),
            "Too long: at most 16 characters."
        );
        crate::i18n::set_language(Lang::De);
        let german = (
            Invalid::TooLong.message(&one),
            Invalid::TooLong.message(&text_def(false, 16, None)),
        );
        crate::i18n::set_language(Lang::En);
        assert_eq!(
            german,
            (
                "Zu lang: höchstens 1 Zeichen.".to_owned(),
                "Zu lang: höchstens 16 Zeichen.".to_owned()
            )
        );
    }

    #[test]
    fn values_are_checked_against_their_field() {
        let defs = defs();
        let text = &defs[0];
        assert_eq!(validate(text, &Value::Text("/a/b".into())), Ok(()));
        assert_eq!(
            validate(text, &Value::Text(String::new())),
            Err(Invalid::Empty)
        );
        assert_eq!(
            validate(text, &Value::Text("/a\nb".into())),
            Err(Invalid::Hidden)
        );
        assert_eq!(
            validate(text, &Value::Text("/a\u{202e}".into())),
            Err(Invalid::Hidden)
        );
        assert_eq!(
            validate(text, &Value::Text(format!("/{}", "a".repeat(20)))),
            Err(Invalid::TooLong)
        );
        assert_eq!(
            validate(text, &Value::Text("/A".into())),
            Err(Invalid::Pattern),
            "the pattern matches the whole value"
        );
        assert_eq!(
            validate(text, &Value::Text("x/a".into())),
            Err(Invalid::Pattern)
        );
        assert_eq!(validate(text, &Value::Number(1)), Err(Invalid::Type));
        let optional = text_def(false, 5, Some("[0-9]+"));
        assert_eq!(validate(&optional, &Value::Text(String::new())), Ok(()));
        assert_eq!(validate(&defs[1], &Value::Number(10)), Ok(()));
        assert_eq!(validate(&defs[1], &Value::Number(11)), Err(Invalid::Range));
        assert_eq!(validate(&defs[1], &Value::Number(-1)), Err(Invalid::Range));
        assert_eq!(validate(&defs[2], &Value::Switch(true)), Ok(()));
        assert_eq!(validate(&defs[3], &Value::Choice("a".into())), Ok(()));
        assert_eq!(
            validate(&defs[3], &Value::Choice("c".into())),
            Err(Invalid::NotAnOption)
        );
        let list = &defs[4];
        assert_eq!(
            validate(list, &Value::List(vec!["a.b".into(), "c".into()])),
            Ok(())
        );
        assert_eq!(
            validate(list, &Value::List(vec!["a".into(); 3])),
            Err(Invalid::TooMany)
        );
        assert_eq!(
            validate(list, &Value::List(vec![String::new()])),
            Err(Invalid::Empty)
        );
        assert_eq!(
            validate(list, &Value::List(vec!["A".into()])),
            Err(Invalid::Pattern)
        );
        for why in [
            Invalid::Type,
            Invalid::Empty,
            Invalid::TooLong,
            Invalid::Hidden,
            Invalid::Pattern,
            Invalid::Range,
            Invalid::NotAnOption,
            Invalid::TooMany,
            Invalid::TooLargeInTotal,
        ] {
            for def in &defs {
                assert!(!why.message(def).is_empty());
            }
        }
        assert_eq!(
            Invalid::Range.message(&defs[1]),
            "A whole number from 0 to 10."
        );
        assert_eq!(defs[0].label_in(Lang::De), "Pfad");
        assert_eq!(defs[0].description_in(Lang::De), Some("Where."));
    }

    #[test]
    fn a_stored_value_that_is_not_valid_gives_the_default_and_a_problem() {
        let defs = defs();
        let text = "# x\npath = \"/A\"\ncount = 4\non = \"yes\"\nlevel = \"a\"\nextra = 1\nhosts = [\n  \"a\",\n  \"b\",\n]\ncount = 5\n[table]\nlevel = \"b\"\n";
        let loaded = parse_values(text, &defs);
        assert_eq!(loaded.values.0.get("path"), Some(&Value::Text("/x".into())));
        assert_eq!(loaded.values.0.get("count"), Some(&Value::Number(4)));
        assert_eq!(loaded.values.0.get("on"), Some(&Value::Switch(false)));
        assert_eq!(
            loaded.values.0.get("level"),
            Some(&Value::Choice("a".into()))
        );
        assert_eq!(
            loaded.values.0.get("hosts"),
            Some(&Value::List(vec!["a".into(), "b".into()]))
        );
        assert!(!loaded.values.0.contains_key("extra"), "unknown keys drop");
        assert_eq!(
            loaded.problems,
            [
                ("path".to_owned(), Invalid::Pattern),
                ("on".to_owned(), Invalid::Type)
            ]
        );
        // Missing: all defaults; nonsense: all defaults, nothing panics.
        assert_eq!(parse_values("", &defs).values, defaults(&defs));
        assert_eq!(
            parse_values("hosts = [\"a\"\nx = = 1\n\u{0}", &defs).values,
            defaults(&defs)
        );
    }

    #[test]
    fn values_go_round_trip_through_the_file_and_into_json() {
        let defs = defs();
        let mut values = defaults(&defs);
        values
            .0
            .insert("path".into(), Value::Text("/a \"q\" \\ b".into()));
        values.0.insert("count".into(), Value::Number(-0));
        values
            .0
            .insert("hosts".into(), Value::List(vec!["x.y".into(), "z".into()]));
        let text = serialize_values("demo", &values);
        assert!(text.starts_with("# Settings of the plugin \"demo\""));
        let back = parse_values(&text, &defs);
        assert_eq!(back.values.0.get("hosts"), values.0.get("hosts"));
        assert_eq!(back.values.0.get("count"), Some(&Value::Number(0)));
        // The path fails its pattern on reading: the default, with a problem.
        assert_eq!(back.problems.len(), 1);
        let json = serde_json::Value::Object(to_json(&back.values));
        assert_eq!(
            json,
            serde_json::json!({"path": "/x", "count": 0, "on": false, "level": "b",
                "hosts": ["x.y", "z"]})
        );
        assert_eq!(check_total(&values), Ok(()));
        let mut big = Values::default();
        for i in 0..20 {
            big.0
                .insert(format!("k{i}"), Value::List(vec!["x".repeat(256); 4]));
        }
        assert_eq!(check_total(&big), Err(Invalid::TooLargeInTotal));
    }

    #[test]
    fn the_values_file_is_private_and_never_followed_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let path = values_path(dir.path(), "demo");
        assert!(path.ends_with("patina/plugin-settings/demo.toml"));
        let defs = defs();
        let loaded = load(&path, &defs);
        assert!(loaded.problems.is_empty());
        assert_eq!(loaded.values, defaults(&defs));
        let mut values = defaults(&defs);
        values.0.insert("count".into(), Value::Number(7));
        save(&path, "demo", &values).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(load(&path, &defs).values, values);
        // A link in its place is not read, and saving replaces it.
        let target = dir.path().join("elsewhere.toml");
        std::fs::write(&target, "count = 3\n").unwrap();
        delete(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let loaded = load(&path, &defs);
        assert_eq!(loaded.values, defaults(&defs));
        assert_eq!(loaded.problems.len(), 1);
        save(&path, "demo", &values).unwrap();
        assert!(!std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "count = 3\n");
        delete(&path).unwrap();
        delete(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(config_home(), None, "tests never use the real folder");
    }

    #[test]
    fn patterns_are_whole_matches_compared_by_source() {
        let pattern = Pattern::new("[a-z]+").unwrap();
        assert!(pattern.matches("abc"));
        assert!(!pattern.matches("abc1"));
        assert!(!pattern.matches("x\nabc"));
        assert_eq!(pattern, Pattern::new("[a-z]+").unwrap());
        assert_ne!(pattern, Pattern::new("[a-z]*").unwrap());
        assert_eq!(format!("{pattern:?}"), "Pattern(\"[a-z]+\")");
        assert!(Pattern::new("").is_none());
        assert!(Pattern::new("(").is_none());
        assert!(Pattern::new(&"a".repeat(MAX_PATTERN + 1)).is_none());
        // An alternative cannot escape the anchors.
        let alt = Pattern::new("a|b").unwrap();
        assert!(alt.matches("a") && !alt.matches("ab"));
        // Nor can a source that closes the wrapping group.
        for escape in ["[a-z]+)|(.*", "a)|(b", ")(", "a)(?:b"] {
            assert!(Pattern::new(escape).is_none(), "{escape}");
        }
    }

    fn multi_def() -> SettingDef {
        SettingDef {
            key: "teams".into(),
            label: "Teams".into(),
            label_de: None,
            description: None,
            description_de: None,
            section: None,
            section_de: None,
            unit: None,
            unit_de: None,
            kind: Kind::Multi {
                default: vec!["ops".into()],
                options: ["ops", "db", "net"]
                    .map(|v| ChoiceOption {
                        value: v.into(),
                        label: v.to_uppercase(),
                        label_de: None,
                        color: Some(crate::plugin::ui::Color::Purple),
                    })
                    .to_vec(),
            },
        }
    }

    #[test]
    fn a_multi_value_is_a_list_of_its_options_each_once() {
        let def = multi_def();
        assert_eq!(def.default_value(), Some(Value::List(vec!["ops".into()])));
        let list = |items: &[&str]| Value::List(items.iter().map(|s| (*s).to_owned()).collect());
        assert_eq!(validate(&def, &list(&[])), Ok(()));
        assert_eq!(validate(&def, &list(&["net", "ops"])), Ok(()));
        assert_eq!(
            validate(&def, &list(&["ops", "ops"])),
            Err(Invalid::NotAnOption)
        );
        assert_eq!(validate(&def, &list(&["web"])), Err(Invalid::NotAnOption));
        assert_eq!(
            validate(&def, &Value::Choice("ops".into())),
            Err(Invalid::Type)
        );
        // Stored and handed to the plugin as a list.
        let defs = vec![def];
        let loaded = parse_values("teams = [\"db\", \"net\"]\n", &defs);
        assert!(loaded.problems.is_empty());
        assert_eq!(loaded.values.0["teams"], list(&["db", "net"]));
        let json = to_json(&loaded.values);
        assert_eq!(json["teams"], serde_json::json!(["db", "net"]));
        let text = serialize_values("p", &loaded.values);
        assert_eq!(parse_values(&text, &defs).values, loaded.values);
        // A stored value that is no longer valid falls back to the default.
        let broken = parse_values("teams = [\"gone\"]\n", &defs);
        assert_eq!(broken.values.0["teams"], list(&["ops"]));
        assert_eq!(
            broken.problems,
            vec![("teams".to_owned(), Invalid::NotAnOption)]
        );
        let wrong_type = parse_values("teams = \"ops\"\n", &defs);
        assert_eq!(
            wrong_type.problems,
            vec![("teams".to_owned(), Invalid::Type)]
        );
    }
}
