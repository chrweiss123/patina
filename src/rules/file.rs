// SPDX-License-Identifier: GPL-3.0-or-later
//! The file `rules.toml` next to the config file: the same small TOML subset as `config.toml`,
//! a table `[automatic]` and an array of tables `[[rule]]`.
//!
//! Reading never fails and never panics. A rule with a problem is kept with every key as it was
//! read (unknown keys and values of the wrong kind too) but switched off; only rules over the
//! limit are dropped (the file is then backed up before it is rewritten). Written with mode 600
//! into a folder with mode 700, atomically; a link at the path is replaced, never followed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::config::{self, Line, Value};
use crate::formats::{self, Kind as Format};
use crate::i18n::{fill, tr};

use super::check::{self, Problem};
use super::{Origin, RuleSet, Spec, DEFAULT_COOLDOWN_SECS, MAX_ALLOW, MAX_FILE_BYTES, MAX_RULES};

/// Most "switched off" notices of one read; the rest is counted in one more.
const MAX_OFF_NOTICES: usize = 5;

/// The comment lines at the top of the file as Patina writes it.
const HEADER: &str = "# Patina rules (Settings → Rules). Plain text: do not store secrets here.\n\
# A rule does one thing when something happens in a pane or a plugin channel.\n\
# {{host}}, {{user}}, {{exit}}, {{match}}, {{g1}} or a named group in a command are\n\
# replaced by the value, quoted for the shell. Commands run only after you confirm,\n\
# unless [automatic] is on, the rule allows it and the command is on the allow list.\n";

/// `rules.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("rules.toml")
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub rules: RuleSet,
    /// What could not be used (`entries`: `[[rule]]` entries seen; no faults: rules with a
    /// problem are kept).
    report: config::FileReport<()>,
    /// Rules the file has switched on that have a problem (switched off now): name and problem.
    switched_off: Vec<(String, Problem)>,
    /// Entries of the allow list that were dropped (not usable or over the limit).
    bad_allow: usize,
}

impl Parsed {
    /// Whether rewriting the file would drop anything it holds.
    pub fn lossy(&self) -> bool {
        self.report.lossy() || self.bad_allow > 0
    }

    /// The hints for the user (already translated); empty for a clean file.
    pub fn notices(&self) -> Vec<String> {
        let texts = config::ReportTexts {
            syntax: tr(
                "The rules file has lines that were not understood; they are ignored ({count}).",
            ),
            unknown: tr(
                "The rules file has unknown sections or settings; they are ignored ({count}).",
            ),
            faults: tr("Rules ignored because of problems in the rules file: {count} ({reasons})."),
            over_limit: tr("There are more than {count} rules; the rest is ignored."),
            max: MAX_RULES,
            kind: Format::Rules,
        };
        let mut notices = self.report.notices(&texts, |()| "");
        if self.bad_allow > 0 {
            notices.push(check::BadAllowEntry.message().to_owned());
        }
        for (index, (name, problem)) in self.switched_off.iter().enumerate() {
            if index == MAX_OFF_NOTICES {
                notices.push(fill(
                    tr("{count} more rules are switched off because of problems."),
                    &[("count", &(self.switched_off.len() - index).to_string())],
                ));
                break;
            }
            notices.push(fill(
                tr("Rule “{name}” is switched off: {problem}"),
                &[("problem", &problem.message()), ("name", name)],
            ));
        }
        notices
    }

    /// A line for the log: counts only, never a name or a pattern.
    pub fn log_line(&self) -> String {
        format!(
            "{}, {} allowed commands dropped, {} rules switched off",
            self.report.log_line("rules"),
            self.bad_allow,
            self.switched_off.len()
        )
    }
}

/// Where the reader is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    /// Before any header.
    Top,
    Automatic,
    Rule,
    /// A section Patina does not know: its keys are skipped.
    Skip,
}

/// A rule being read and the keys it had so far.
struct Reading {
    spec: Spec,
    seen: HashSet<String>,
}

/// Reads the text of a rules file. Never fails: what cannot be used is counted.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut section = Section::Top;
    let mut automatic_seen: HashSet<String> = HashSet::new();
    let mut reading: Option<Reading> = None;
    // Whether the file switched each kept rule on.
    let mut switched_on: Vec<bool> = Vec::new();
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        // An array may go on in the next lines; a broken one costs only its own lines.
        let parsed_line = match config::parse_line(line) {
            Some(Line::ArrayStart(key, first)) => {
                match config::scan_array(first, &lines[index..]) {
                    Ok((items, used)) => {
                        index += used;
                        Some(Line::Pair(key, Value::Array(items)))
                    }
                    Err(skip) => {
                        index += skip;
                        None
                    }
                }
            }
            other => other,
        };
        match parsed_line {
            None if config::is_header_line(line) => {
                finish(&mut reading, &mut parsed, &mut switched_on);
                section = Section::Skip;
                parsed.report.syntax_errors += 1;
            }
            None | Some(Line::ArrayStart(..)) => parsed.report.syntax_errors += 1,
            Some(Line::Blank) => {}
            Some(Line::Table(name)) => {
                finish(&mut reading, &mut parsed, &mut switched_on);
                if name == "automatic" {
                    section = Section::Automatic;
                } else {
                    section = Section::Skip;
                    parsed.report.unknown += 1;
                }
            }
            Some(Line::TableArray(name)) => {
                finish(&mut reading, &mut parsed, &mut switched_on);
                if name == "rule" {
                    section = Section::Rule;
                    reading = Some(Reading {
                        // A rule without a trigger or an action is not usable (no silent default).
                        spec: Spec {
                            trigger: String::new(),
                            action: String::new(),
                            ..Spec::default()
                        },
                        seen: HashSet::new(),
                    });
                } else {
                    section = Section::Skip;
                    parsed.report.unknown += 1;
                }
            }
            Some(Line::Pair(key, value)) => match section {
                Section::Top if key == "version" => parsed.report.version(Format::Rules, &value),
                Section::Top => parsed.report.unknown += 1,
                Section::Skip => {}
                Section::Automatic => {
                    automatic_pair(&mut parsed, &mut automatic_seen, key, value);
                }
                Section::Rule => {
                    if let Some(reading) = reading.as_mut() {
                        rule_pair(reading, key, value);
                    }
                }
            },
        }
    }
    finish(&mut reading, &mut parsed, &mut switched_on);
    check::check_set(&mut parsed.rules);
    parsed.switched_off = parsed
        .rules
        .list
        .iter()
        .zip(switched_on)
        .filter_map(|(spec, on)| {
            let problem = spec.problem.clone().filter(|_| on)?;
            let name = crate::cleantext::one_line_max(&spec.name, super::MAX_NAME_CHARS);
            Some((name, problem))
        })
        .collect();
    parsed
}

fn automatic_pair(parsed: &mut Parsed, seen: &mut HashSet<String>, key: String, value: Value) {
    if !seen.insert(key.clone()) {
        parsed.report.unknown += 1;
        return;
    }
    match (key.as_str(), value) {
        ("enabled", Value::Bool(enabled)) => parsed.rules.automatic.enabled = enabled,
        ("allow", Value::Array(items)) => {
            for item in items {
                let allow = &mut parsed.rules.automatic.allow;
                if check::check_allow(&item).is_ok() && allow.len() < MAX_ALLOW {
                    allow.push(item);
                } else {
                    parsed.bad_allow += 1;
                }
            }
        }
        _ => parsed.report.unknown += 1,
    }
}

/// One key of a rule: into its field, or into `extra` when it is unknown, of the wrong kind or
/// there a second time.
fn rule_pair(reading: &mut Reading, key: String, value: Value) {
    let spec = &mut reading.spec;
    if !reading.seen.insert(key.clone()) {
        spec.extra.push((key, value));
        return;
    }
    match (key.as_str(), value) {
        ("name", Value::Str(text)) => spec.name = text,
        ("enabled", Value::Bool(flag)) => spec.enabled = flag,
        ("origin", Value::Str(text)) if check::valid_origin(&text) => {
            spec.origin = match text.strip_prefix("plugin:") {
                Some(name) => Origin::Plugin(name.to_owned()),
                None => Origin::User,
            };
        }
        ("trigger", Value::Str(text)) => spec.trigger = text,
        ("event", Value::Str(text)) => spec.event = text,
        ("channel", Value::Str(text)) => spec.channel = text,
        ("pattern", Value::Str(text)) => spec.pattern = text,
        ("regex", Value::Bool(flag)) => spec.regex = flag,
        ("ignore_case", Value::Bool(flag)) => spec.ignore_case = flag,
        ("exit", Value::Str(text)) => spec.exit = text,
        ("command_match", Value::Str(text)) => spec.command_match = text,
        ("hosts", Value::Array(items)) => spec.hosts = items,
        ("groups", Value::Array(items)) => spec.groups = items,
        ("panes", Value::Str(text)) => spec.panes = text,
        ("action", Value::Str(text)) => spec.action = text,
        ("message", Value::Str(text)) => spec.message = text,
        ("mark", Value::Str(text)) => spec.mark = text,
        ("command", Value::Str(text)) => spec.command = text,
        ("snippet", Value::Str(text)) => spec.snippet = text,
        ("plugin", Value::Str(text)) => spec.plugin = text,
        ("automatic", Value::Bool(flag)) => spec.automatic = flag,
        ("cooldown", Value::Int(seconds)) if u32::try_from(seconds).is_ok() => {
            spec.cooldown = u32::try_from(seconds).unwrap_or(DEFAULT_COOLDOWN_SECS);
        }
        (_, value) => spec.extra.push((key.clone(), value)),
    }
}

/// Keeps the rule that was just read (or counts it over the limit).
fn finish(reading: &mut Option<Reading>, parsed: &mut Parsed, switched_on: &mut Vec<bool>) {
    let Some(reading) = reading.take() else {
        return;
    };
    parsed.report.entries += 1;
    if parsed.rules.list.len() >= MAX_RULES {
        parsed.report.over_limit += 1;
        return;
    }
    switched_on.push(reading.spec.enabled);
    parsed.rules.list.push(reading.spec);
}

/// The notice for `omitted` rules left out of a full file (see [`serialize_capped`]).
pub fn file_full_text(omitted: usize) -> String {
    crate::i18n::count_text(
        omitted,
        "The rules file is full: 1 rule was not saved.",
        "The rules file is full: {count} rules were not saved.",
    )
}

/// The file content, and how many rules did not fit under [`MAX_FILE_BYTES`] (they are left
/// out, so that a file Patina wrote is always one Patina reads back).
pub fn serialize_capped(set: &RuleSet) -> (String, usize) {
    write(set, set.automatic.enabled)
}

/// For an export: the same, but automatic is always written as off (the switch belongs to this
/// device; imported rules never run unattended before the user switches it on there).
pub fn serialize_portable(set: &RuleSet) -> (String, usize) {
    write(set, false)
}

fn write(set: &RuleSet, enabled: bool) -> (String, usize) {
    let mut out = formats::header_with_version(HEADER, Format::Rules);
    out += "\n[automatic]\n";
    out += &format!("enabled = {enabled}\n");
    out += &format!("allow = {}\n", config::array(&set.automatic.allow));
    let mut omitted = 0;
    for spec in set.list.iter().take(MAX_RULES) {
        let entry = rule_text(spec);
        if out.len() as u64 + entry.len() as u64 > MAX_FILE_BYTES {
            omitted += 1;
        } else {
            out += &entry;
        }
    }
    (out, omitted)
}

/// One `[[rule]]`: the keys with a value other than the default (name, switch, trigger and
/// action always), then `extra` as read. A key that is in `extra` too is always written, so the
/// file reads back the same (the first one goes into the field, the second into `extra`).
fn rule_text(spec: &Spec) -> String {
    let mut entry = String::from("\n[[rule]]\n");
    let in_extra = |key: &str| spec.extra.iter().any(|(extra, _)| extra == key);
    let mut put = |key: &str, value: String, default: bool| {
        if !default || in_extra(key) {
            entry += &format!("{key} = {value}\n");
        }
    };
    let text = |value: &str| (config::quote(value), value.is_empty());
    let flag = |value: bool| (value.to_string(), !value);
    let list = |items: &[String]| (config::array(items), items.is_empty());
    let origin = match &spec.origin {
        Origin::User => (config::quote("user"), true),
        Origin::Plugin(name) => (config::quote(&format!("plugin:{name}")), false),
    };
    for (key, (value, default)) in [
        ("name", (config::quote(&spec.name), false)),
        ("enabled", (spec.enabled.to_string(), false)),
        ("origin", origin),
        ("trigger", (config::quote(&spec.trigger), false)),
        ("event", text(&spec.event)),
        ("channel", text(&spec.channel)),
        ("pattern", text(&spec.pattern)),
        ("regex", flag(spec.regex)),
        ("ignore_case", flag(spec.ignore_case)),
        ("exit", text(&spec.exit)),
        ("command_match", text(&spec.command_match)),
        ("hosts", list(&spec.hosts)),
        ("groups", list(&spec.groups)),
        ("panes", text(&spec.panes)),
        ("action", (config::quote(&spec.action), false)),
        ("message", text(&spec.message)),
        ("mark", text(&spec.mark)),
        ("command", text(&spec.command)),
        ("snippet", text(&spec.snippet)),
        ("plugin", text(&spec.plugin)),
        ("automatic", flag(spec.automatic)),
        (
            "cooldown",
            (
                spec.cooldown.to_string(),
                spec.cooldown == DEFAULT_COOLDOWN_SECS,
            ),
        ),
    ] {
        put(key, value, default);
    }
    for (key, value) in &spec.extra {
        entry += &format!("{} = {}\n", key_text(key), value_text(value));
    }
    entry
}

/// A key as written: bare when it can be, else quoted.
fn key_text(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        config::quote(key)
    }
}

/// A value as written (read back as the same value).
fn value_text(value: &Value) -> String {
    match value {
        Value::Str(text) => config::quote(text),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => config::float(*number),
        Value::Array(items) => config::array(items),
    }
}

/// Outcome of reading the file while the program runs.
#[derive(Debug, PartialEq)]
pub enum Reload {
    /// There is no file (any more): keep what is there.
    Missing,
    /// The file cannot be used at all: keep the current rules and show the notice.
    Unusable(String),
    Loaded(Loaded),
}

#[derive(Debug, PartialEq)]
pub struct Loaded {
    pub rules: RuleSet,
    /// Hints about problems in the file (translated).
    pub notices: Vec<String>,
    /// For the log (counts only), if something was dropped or switched off.
    pub log: Option<String>,
}

/// Reads the file at `path`. Never fails and never panics.
pub fn reload_from(path: &Path) -> Reload {
    let bytes = match config::read_capped_to(path, MAX_FILE_BYTES) {
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Reload::Missing
        }
        Err(err) => {
            log::warn!("the rules file could not be read: {:?}", err.kind());
            return Reload::Unusable(fill(
                tr("The rules file could not be read: {error}"),
                &[("error", &err.to_string())],
            ));
        }
        Ok(bytes) => bytes,
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        log::warn!("the rules file is too large");
        return Reload::Unusable(tr("The rules file is too large and was ignored.").to_owned());
    }
    let Ok(text) = String::from_utf8(bytes) else {
        log::warn!("the rules file is not UTF-8 text");
        return Reload::Unusable(
            tr("The rules file is not valid UTF-8 text and was ignored.").to_owned(),
        );
    };
    let parsed = parse(&text);
    if parsed.report.syntax_errors > 0 && parsed.report.entries == 0 {
        log::warn!("{}", parsed.log_line());
        return Reload::Unusable(
            tr("The rules file could not be understood; the rules stay as they are.").to_owned(),
        );
    }
    let log = (parsed.lossy() || !parsed.switched_off.is_empty()).then(|| parsed.log_line());
    Reload::Loaded(Loaded {
        notices: parsed.notices(),
        log,
        rules: parsed.rules,
    })
}

/// Atomic, protected save (see `config::save_protected`): a file whose content could not be
/// kept is copied to `rules.toml.bak` first. The file gets mode 600, its folder 700.
pub fn save(
    path: &Path,
    rules: &RuleSet,
    backups: &mut config::Backups,
) -> Result<config::Saved, config::SaveError> {
    config::save_protected(
        path,
        Format::Rules,
        backups,
        MAX_FILE_BYTES,
        |text| parse(text).lossy(),
        |file| std::io::Write::write_all(file, serialize_capped(rules).0.as_bytes()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    /// The example of the documentation (also the fuzz seed).
    const EXAMPLE: &str = include_str!("../../fuzz/corpus/rules_toml/basic-seed");

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_example_reads_and_round_trips() {
        let parsed = parse(EXAMPLE);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        assert!(parsed.notices().is_empty(), "{:?}", parsed.notices());
        let rules = &parsed.rules;
        assert!(!rules.automatic.enabled);
        assert_eq!(rules.automatic.allow, ["systemctl status nginx"]);
        assert_eq!(rules.list.len(), 5);
        for spec in &rules.list {
            assert_eq!(spec.problem, None, "{}", spec.name);
            assert!(spec.enabled);
        }
        assert_eq!(rules.list[1].hosts, ["web-*"]);
        assert!(rules.list[2].automatic);
        assert_eq!(rules.list[2].cooldown, 60);
        let (text, omitted) = serialize_capped(rules);
        assert_eq!(omitted, 0);
        assert_eq!(parse(&text).rules, *rules);
        assert!(text.starts_with("# Patina rules"));
    }

    #[test]
    fn invalid_rules_stay_with_their_keys_but_are_off() {
        let text = "[[rule]]\nname = \"Odd\"\ntrigger = \"output\"\npattern = \"x\"\naction = \"notice\"\n\
                    message = \"hi\"\ncolour = \"red\"\nregex = \"yes\"\ncooldown = 2.5\n\n\
                    [[rule]]\nname = \"odd\"\ntrigger = \"output\"\npattern = \"y\"\naction = \"notice\"\nmessage = \"x\"\n\n\
                    [[rule]]\nname = \"Mine\"\nenabled = false\ntrigger = \"output\"\npattern = \"(\"\nregex = true\n\
                    action = \"notice\"\nmessage = \"x\"\n";
        let parsed = parse(text);
        // Nothing is dropped: no backup needed.
        assert!(!parsed.lossy());
        let list = &parsed.rules.list;
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].problem, Some(Problem::UnknownKey("colour".into())));
        assert!(!list[0].enabled);
        assert_eq!(list[1].problem, Some(Problem::NameTaken));
        assert!(matches!(list[2].problem, Some(Problem::RegexInvalid(_))));
        // Two notices: the third rule was off in the file already.
        let notices = parsed.notices();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("Odd") && notices[0].contains("colour"));
        let (written, _) = serialize_capped(&parsed.rules);
        assert!(written.contains("colour = \"red\""), "{written}");
        assert!(written.contains("regex = \"yes\""), "{written}");
        assert!(written.contains("cooldown = 2.5"), "{written}");
        assert_eq!(written.matches("enabled = false").count(), 4, "{written}");
        let again = parse(&written);
        assert_eq!(again.rules, parsed.rules);
        // Read again, nothing is switched off any more.
        assert!(again.notices().is_empty(), "{:?}", again.notices());
    }

    #[test]
    fn a_rule_without_trigger_or_action_is_not_guessed() {
        let parsed = parse("[[rule]]\nname = \"Bare\"\npattern = \"x\"\n");
        assert_eq!(
            parsed.rules.list[0].problem,
            Some(Problem::TriggerUnknown(String::new()))
        );
    }

    #[test]
    fn duplicate_keys_and_origins_round_trip() {
        let text = "[[rule]]\nname = \"A\"\nname = \"B\"\nregex = false\nregex = true\norigin = \"plugin:demo\"\n\
                    trigger = \"output\"\npattern = \"x\"\naction = \"notice\"\nmessage = \"m\"\n\n\
                    [[rule]]\nname = \"C\"\norigin = \"elsewhere\"\ntrigger = \"output\"\npattern = \"x\"\n\
                    action = \"notice\"\nmessage = \"m\"\n\"odd key\" = 1\n";
        let parsed = parse(text);
        let list = &parsed.rules.list;
        assert_eq!(list[0].name, "A");
        assert_eq!(list[0].origin, Origin::Plugin("demo".into()));
        assert_eq!(list[0].problem, Some(Problem::KeyTwice("name".into())));
        assert_eq!(list[1].problem, Some(Problem::BadOrigin));
        let (written, _) = serialize_capped(&parsed.rules);
        assert!(written.contains("\"odd key\" = 1"), "{written}");
        assert_eq!(parse(&written).rules, parsed.rules);
    }

    #[test]
    fn the_list_and_the_allow_list_have_limits() {
        let mut text = String::from(
            "[automatic]\nenabled = true\nallow = [\"uptime\", \"ls {{x}}\", \"a\\nb\"]\n",
        );
        for index in 0..=MAX_RULES {
            text += &format!(
                "[[rule]]\nname = \"R{index}\"\ntrigger = \"output\"\npattern = \"x\"\naction = \"notice\"\nmessage = \"m\"\n"
            );
        }
        let parsed = parse(&text);
        assert_eq!(parsed.rules.list.len(), MAX_RULES);
        assert_eq!(parsed.rules.automatic.allow, ["uptime"]);
        assert!(parsed.rules.automatic.enabled);
        assert!(parsed.lossy());
        let notices = parsed.notices().join("\n");
        assert!(notices.contains("200"), "{notices}");
        assert!(notices.contains("allowed command"), "{notices}");
        assert!(parsed.log_line().contains("2 allowed commands dropped"));
    }

    #[test]
    fn unknown_sections_and_stray_keys_are_counted() {
        let parsed = parse(
            "\u{feff}stray = 1\n[other]\nkey = 2\n[[rule]]\nname = \"R\"\ntrigger = \"output\"\npattern = \"x\"\n\
             action = \"notice\"\nmessage = \"m\"\n[automatic]\nenabled = 3\nwho = \"me\"\n",
        );
        assert_eq!(parsed.rules.list.len(), 1);
        assert!(parsed.rules.list[0].problem.is_none());
        assert!(parsed.lossy());
        assert!(!parsed.rules.automatic.enabled);
        assert_eq!(parsed.report.unknown, 4);
    }

    #[test]
    fn many_switched_off_rules_give_a_few_notices_and_a_count() {
        let mut text = String::new();
        for index in 0..MAX_OFF_NOTICES + 3 {
            text += &format!(
                "[[rule]]\nname = \"R{index}\"\ntrigger = \"output\"\naction = \"notice\"\nmessage = \"m\"\n"
            );
        }
        let parsed = parse(&text);
        assert!(parsed
            .rules
            .list
            .iter()
            .all(|spec| !spec.enabled && spec.problem.is_some()));
        let notices = parsed.notices();
        assert_eq!(notices.len(), MAX_OFF_NOTICES + 1, "{notices:?}");
        assert!(notices[0].starts_with("Rule “R0” is switched off: "));
        assert_eq!(
            notices[MAX_OFF_NOTICES],
            "3 more rules are switched off because of problems."
        );
        assert!(parsed.log_line().ends_with(", 8 rules switched off"));
    }

    #[test]
    fn broken_headers_and_other_tables_are_skipped_with_their_keys() {
        let parsed = parse(
            "[automatic]\nenabled = true\nenabled = false\nallow = [\"uptime\"\n\n\
             [automatic\nallow = [\"ls\"]\n\
             [[other]]\nname = \"x\"\n\
             [[rule]]\nname = \"R\"\ntrigger = \"output\"\npattern = \"x\"\naction = \"notice\"\nmessage = \"m\"\n",
        );
        // The second `enabled` is not taken, the unclosed list is not understood.
        assert!(parsed.rules.automatic.enabled);
        assert!(parsed.rules.automatic.allow.is_empty());
        assert_eq!(parsed.rules.list.len(), 1);
        assert!(parsed.rules.list[0].problem.is_none());
        assert!(parsed.lossy());
        assert!(parsed.report.syntax_errors >= 2, "{:?}", parsed.report);
        assert!(parsed.report.unknown >= 2, "{:?}", parsed.report);
        let notices = parsed.notices().join("\n");
        assert!(notices.contains("not understood"), "{notices}");
        assert!(notices.contains("unknown sections"), "{notices}");
    }

    #[test]
    fn the_export_copy_has_automatic_off() {
        let mut rules = parse(EXAMPLE).rules;
        rules.automatic.enabled = true;
        assert!(parse(&serialize_capped(&rules).0).rules.automatic.enabled);
        let portable = parse(&serialize_portable(&rules).0).rules;
        assert!(!portable.automatic.enabled);
        assert_eq!(portable.list, rules.list);
        assert_eq!(portable.automatic.allow, rules.automatic.allow);
    }

    #[test]
    fn saving_writes_a_private_file_and_replaces_links() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("rules.toml");
        let rules = parse(EXAMPLE).rules;
        let mut backups = config::Backups::default();
        assert_eq!(
            save(&path, &rules, &mut backups).unwrap(),
            config::Saved::Written
        );
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.rules, rules);
                assert!(loaded.notices.is_empty() && loaded.log.is_none());
            }
            other => panic!("{other:?}"),
        }
        let target = temp.0.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        save(&path, &rules, &mut backups).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(mode(&path), 0o600);
        // A file with content Patina cannot keep is backed up before it is rewritten.
        std::fs::write(&path, "[odd]\nx = 1\n").unwrap();
        let mut backups = config::Backups::default();
        assert!(matches!(
            save(&path, &rules, &mut backups).unwrap(),
            config::Saved::BackedUp(_)
        ));
        assert_eq!(
            std::fs::read_to_string(config::backup_path(&path)).unwrap(),
            "[odd]\nx = 1\n"
        );
    }

    #[test]
    fn unusable_files_never_hang_or_crash() {
        let temp = TempDir::new();
        let missing = temp.0.join("rules.toml");
        assert_eq!(reload_from(&missing), Reload::Missing);
        std::fs::write(&missing, b"\xff\xfe").unwrap();
        assert!(matches!(reload_from(&missing), Reload::Unusable(_)));
        std::fs::write(&missing, "x".repeat(MAX_FILE_BYTES as usize + 1)).unwrap();
        assert!(matches!(reload_from(&missing), Reload::Unusable(_)));
        std::fs::write(&missing, "this is not toml\n").unwrap();
        assert!(matches!(reload_from(&missing), Reload::Unusable(_)));
        let fifo = temp.0.join("fifo.toml");
        config::make_fifo(&fifo);
        assert!(matches!(reload_from(&fifo), Reload::Unusable(_)));
    }

    #[test]
    fn the_file_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("file.rs"));
        crate::i18n::tests::assert_translated(include_str!("check.rs"));
    }
}
