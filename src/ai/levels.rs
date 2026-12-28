// SPDX-License-Identifier: GPL-3.0-or-later
//! Classification levels and redaction for the AI assistant: which provider may get which data,
//! and what is replaced before anything is sent.
//!
//! **Levels** (off by default) are names in a fixed order, lowest first (`public`, `internal`,
//! `confidential`, `secret`; the names are the user's or the policy's). Providers get a level,
//! and so do hosts, broadcast groups (saved selections), workspaces and panes (the pane's for as
//! long as Patina runs). The level of what a request sends is the highest level of everything
//! it came from; a pane none of whose sources has a level is *unclassified* and counts as the
//! highest level. A provider without a level counts as the lowest. A request goes out only when
//! the provider's level is at least the data's; `gate::check_and_prepare` decides, before any
//! connection. A level name that is no longer one of the names counts as unclassified (data) or
//! as the lowest (provider): renaming never lets data out.
//!
//! **Redaction** replaces what the evidence redaction finds (the categories chosen: IP addresses,
//! host names, user names, tokens and passwords, e-mail addresses, own patterns) in every text a
//! request sends, with placeholders such as `[IP-1]`. It is on by default for tokens and
//! passwords only; the user can switch it off or choose more.
//!
//! The settings are kept in `ai-levels.toml` beside `config.toml` (mode 600, written atomically).
//! The assignments of hosts, groups and workspaces are kept here by name, not in the files of
//! those objects: their editors never drop a level, and an object renamed falls back to
//! unclassified, the safe side.
//!
//! ```toml
//! levels = true
//! names = ["public", "internal", "confidential", "secret"]
//! redact = true
//! redact_categories = ["ip", "host", "user", "secret", "email", "custom"]
//!
//! [[provider]]
//! id = "p1"
//! level = "secret"
//!
//! [[host]]
//! host = "db1.example.com"
//! level = "confidential"
//!
//! [[group]]
//! name = "DNS live"
//! level = "internal"
//!
//! [[workspace]]
//! name = "Ops"
//! level = "internal"
//! ```
//!
//! Plain Rust without iced (the fuzz crate compiles it with the gate and the policy).

use std::path::{Path, PathBuf};

use crate::config::{parse_line, quote, scan_array, Line, Value};
use crate::evidence::redact::{self, Category};
use crate::i18n::{fill, tr};
use crate::policy::AiPolicy;

/// The file beside `config.toml`.
pub const FILE_NAME: &str = "ai-levels.toml";
/// The names a new setup starts with, lowest first.
pub const DEFAULT_NAMES: [&str; 4] = ["public", "internal", "confidential", "secret"];
/// The fewest and most levels.
pub const MIN_LEVELS: usize = 2;
pub const MAX_LEVELS: usize = 8;
/// Longest level name, in characters.
pub const MAX_NAME_CHARS: usize = 30;
/// Most assignments of one kind (providers, hosts, groups, workspaces) kept.
pub const MAX_ENTRIES: usize = 1000;
/// The largest file read.
const MAX_FILE: u64 = 256 << 10;

/// What kind of thing an assignment is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Provider,
    Host,
    Group,
    Workspace,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Provider, Kind::Host, Kind::Group, Kind::Workspace];

    /// The table in the file.
    fn table(self) -> &'static str {
        match self {
            Kind::Provider => "provider",
            Kind::Host => "host",
            Kind::Group => "group",
            Kind::Workspace => "workspace",
        }
    }

    /// The key that names the thing in its table.
    fn key(self) -> &'static str {
        match self {
            Kind::Provider => "id",
            Kind::Host => "host",
            Kind::Group | Kind::Workspace => "name",
        }
    }

    fn from_table(table: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.table() == table)
    }

    /// The thing's name as it is kept: a host cleaned like the saved selections keep it
    /// (lower case, without `user@`), a provider id as it is, a group or workspace name on one
    /// line. `None`: not usable.
    pub fn clean(self, raw: &str) -> Option<String> {
        match self {
            Kind::Provider => {
                let ok = !raw.is_empty()
                    && raw.len() <= 16
                    && raw
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
                ok.then(|| raw.to_owned())
            }
            Kind::Host => crate::broadcast_saved::clean_host(raw),
            Kind::Group | Kind::Workspace => crate::cleantext::name(raw, 100),
        }
    }

    /// Whether `a` and `b` name the same thing (names of groups and workspaces ignore case).
    fn same(self, a: &str, b: &str) -> bool {
        match self {
            Kind::Provider | Kind::Host => a == b,
            Kind::Group | Kind::Workspace => crate::cleantext::same_name(a, b),
        }
    }
}

/// The user's settings (`ai-levels.toml`); [`Rules`] is what counts once the policy had its say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Levels on (off by default).
    pub on: bool,
    /// The level names, lowest first (see [`clean_names`]).
    pub names: Vec<String>,
    /// (kind, thing, level name), at most [`MAX_ENTRIES`] of each kind, each thing once.
    pub assigned: Vec<(Kind, String, String)>,
    /// Redaction on (on by default, of tokens and passwords only).
    pub redact: bool,
    pub categories: Vec<Category>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: false,
            names: DEFAULT_NAMES.map(str::to_owned).to_vec(),
            assigned: Vec::new(),
            // Secrets never need to reach a provider; what else to replace is the user's choice.
            redact: true,
            categories: vec![Category::Secret],
        }
    }
}

impl Settings {
    /// The level given to `thing` of `kind`, if any.
    pub fn level(&self, kind: Kind, thing: &str) -> Option<&str> {
        self.assigned
            .iter()
            .find(|(k, name, _)| *k == kind && kind.same(name, thing))
            .map(|(_, _, level)| level.as_str())
    }

    /// Gives `thing` the level `level` (`None`: takes its level away). A thing that cannot be
    /// kept, or one more than [`MAX_ENTRIES`], is left out: `false`.
    pub fn set(&mut self, kind: Kind, thing: &str, level: Option<&str>) -> bool {
        let Some(thing) = kind.clean(thing) else {
            return false;
        };
        let at = self
            .assigned
            .iter()
            .position(|(k, name, _)| *k == kind && kind.same(name, &thing));
        match (at, level) {
            (Some(at), None) => {
                self.assigned.remove(at);
            }
            (Some(at), Some(level)) => self.assigned[at].2 = level.to_owned(),
            (None, None) => {}
            (None, Some(level)) => {
                if self.assigned.iter().filter(|(k, ..)| *k == kind).count() >= MAX_ENTRIES {
                    return false;
                }
                self.assigned.push((kind, thing, level.to_owned()));
            }
        }
        true
    }

    /// The things of `kind` with a level, in the order given.
    pub fn of(&self, kind: Kind) -> impl Iterator<Item = (&str, &str)> {
        self.assigned
            .iter()
            .filter(move |(k, ..)| *k == kind)
            .map(|(_, thing, level)| (thing.as_str(), level.as_str()))
    }
}

/// Level names as they are kept: each on one line, at most [`MAX_NAME_CHARS`], no two the same
/// (ignoring case), [`MIN_LEVELS`] to [`MAX_LEVELS`] of them. `None`: not usable.
pub fn clean_names(raw: &[String]) -> Option<Vec<String>> {
    if !(MIN_LEVELS..=MAX_LEVELS).contains(&raw.len()) {
        return None;
    }
    let mut names: Vec<String> = Vec::new();
    for name in raw {
        let name = crate::cleantext::name(name.trim(), MAX_NAME_CHARS)?;
        if names
            .iter()
            .any(|known| crate::cleantext::same_name(known, &name))
        {
            return None;
        }
        names.push(name);
    }
    Some(names)
}

/// What counts: the user's settings with the policy's keys over them.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// The level names while levels are on (lowest first); `None`: levels are off.
    pub names: Option<Vec<String>>,
    /// The providers' levels (provider id, level name).
    providers: Vec<(String, String)>,
    /// The policy's providers (`None`: any approved one).
    allowed: Option<Vec<crate::policy::Server>>,
    /// What redaction finds while it is on; the application adds the own patterns and the
    /// names it knows (see `App::ai_rules`).
    pub redact: Option<redact::Options>,
}

impl Rules {
    pub fn new(settings: &Settings, policy: &AiPolicy) -> Rules {
        let on = policy.levels.unwrap_or(settings.on);
        let names = policy
            .level_names
            .clone()
            .unwrap_or_else(|| settings.names.clone());
        let redact = policy.redact.unwrap_or(settings.redact).then(|| {
            let categories = policy
                .redact_categories
                .clone()
                .unwrap_or_else(|| settings.categories.clone());
            redact::Options {
                categories: categories.into_iter().collect(),
                ..redact::Options::default()
            }
        });
        Rules {
            names: on.then_some(names),
            providers: settings
                .of(Kind::Provider)
                .map(|(id, level)| (id.to_owned(), level.to_owned()))
                .collect(),
            allowed: policy.providers.clone(),
            redact,
        }
    }

    /// Levels are on.
    pub fn on(&self) -> bool {
        self.names.is_some()
    }

    /// The position of `name` among the levels (ignoring case); `None`: no such level, or
    /// levels are off.
    pub fn rank(&self, name: &str) -> Option<usize> {
        self.names
            .as_ref()?
            .iter()
            .position(|known| crate::cleantext::same_name(known, name.trim()))
    }

    /// The position of the highest level (0 while levels are off).
    pub fn highest(&self) -> usize {
        self.names
            .as_ref()
            .map_or(0, |names| names.len().saturating_sub(1))
    }

    /// The name of the level at `rank` (the highest for a rank above it).
    pub fn name(&self, rank: usize) -> String {
        self.names
            .as_ref()
            .and_then(|names| names.get(rank.min(names.len().saturating_sub(1))))
            .cloned()
            .unwrap_or_default()
    }

    /// The highest of `levels` (names; unknown ones are left out); `None` when none is known:
    /// unclassified.
    pub fn max_rank<'a>(&self, levels: impl IntoIterator<Item = &'a str>) -> Option<usize> {
        levels.into_iter().filter_map(|name| self.rank(name)).max()
    }

    /// The rank data of level `level` counts as: unclassified (`None`) or an unknown name is
    /// the highest.
    pub fn data_rank(&self, level: Option<&str>) -> usize {
        level
            .and_then(|name| self.rank(name))
            .unwrap_or_else(|| self.highest())
    }

    /// The rank of provider `id`: without a level (or with an unknown one) the lowest.
    pub fn provider_rank(&self, id: &str) -> usize {
        self.providers
            .iter()
            .find(|(known, _)| known == id)
            .and_then(|(_, level)| self.rank(level))
            .unwrap_or(0)
    }

    /// The policy lets requests go to a provider at `host` and `port`.
    pub fn provider_allowed(&self, host: &str, port: u16) -> bool {
        self.allowed
            .as_ref()
            .is_none_or(|list| list.iter().any(|server| server.allows(host, port)))
    }
}

/// The port of a checked provider URL (`base` of `provider::Endpoint`).
pub fn port_of(base: &str, secure: bool) -> u16 {
    crate::urlhost::split(base)
        .port
        .strip_prefix(':')
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(if secure { 443 } else { 80 })
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// `ai-levels.toml` beside `config.toml`.
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name(FILE_NAME)
}

/// Reads `ai-levels.toml`; what is wrong comes back as notices (the rest is kept). A level name
/// that is none of the names stays as it is: it counts as unclassified.
pub fn parse(text: &str) -> (Settings, Vec<String>) {
    let mut settings = Settings::default();
    let mut notices = Vec::new();
    // The table being read, its first line and what it said.
    let mut table: Option<(Kind, usize, Option<String>, Option<String>)> = None;
    let finish = |table: Option<(Kind, usize, Option<String>, Option<String>)>,
                  settings: &mut Settings,
                  notices: &mut Vec<String>| {
        let Some((kind, line, thing, level)) = table else {
            return;
        };
        let level = level.and_then(|level| crate::cleantext::name(&level, MAX_NAME_CHARS));
        let kept = match (thing, level) {
            (Some(thing), Some(level)) => {
                settings.level(kind, &thing).is_none() && settings.set(kind, &thing, Some(&level))
            }
            _ => false,
        };
        if !kept {
            notices.push(fill(
                tr("ai-levels.toml, line {line}: the entry is left out."),
                &[("line", &line.to_string())],
            ));
        }
    };
    let not_understood = |notices: &mut Vec<String>, number: usize| {
        notices.push(fill(
            tr("ai-levels.toml, line {line}: not understood, ignored."),
            &[("line", &number.to_string())],
        ));
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let number = index + 1;
        let line = parse_line(lines[index]);
        index += 1;
        // Arrays (`names`, `redact_categories`) may go on in the next lines.
        let line = match line {
            Some(Line::ArrayStart(key, first)) => match scan_array(first, &lines[index..]) {
                Ok((items, used)) => {
                    index += used;
                    Some(Line::Pair(key, Value::Array(items)))
                }
                Err(skip) => {
                    index += skip;
                    None
                }
            },
            other => other,
        };
        match line {
            Some(Line::Blank) => {}
            Some(Line::TableArray(name)) => {
                finish(table.take(), &mut settings, &mut notices);
                match Kind::from_table(&name) {
                    Some(kind) => table = Some((kind, number, None, None)),
                    None => not_understood(&mut notices, number),
                }
            }
            Some(Line::Pair(key, value)) => match (&mut table, key.as_str(), value) {
                (None, "levels", Value::Bool(on)) => settings.on = on,
                (None, "redact", Value::Bool(on)) => settings.redact = on,
                (None, "names", Value::Array(names)) => match clean_names(&names) {
                    Some(names) => settings.names = names,
                    None => notices.push(fill(
                        tr("ai-levels.toml, line {line}: the level names are not usable; the usual ones count."),
                        &[("line", &number.to_string())],
                    )),
                },
                (None, "redact_categories", Value::Array(ids)) => {
                    let mut categories = Vec::new();
                    for id in &ids {
                        match Category::from_id(id) {
                            Some(category) if !categories.contains(&category) => {
                                categories.push(category);
                            }
                            Some(_) => {}
                            None => not_understood(&mut notices, number),
                        }
                    }
                    settings.categories = categories;
                }
                (Some((kind, _, thing, level)), key, Value::Str(text)) => {
                    if key == kind.key() {
                        *thing = Some(text);
                    } else if key == "level" {
                        *level = Some(text);
                    } else {
                        not_understood(&mut notices, number);
                    }
                }
                _ => not_understood(&mut notices, number),
            },
            _ => not_understood(&mut notices, number),
        }
    }
    finish(table.take(), &mut settings, &mut notices);
    notices.truncate(10);
    (settings, notices)
}

/// `["a", "b"]` on one line (the reader takes arrays of one line).
fn array(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| quote(item)).collect();
    format!("[{}]", quoted.join(", "))
}

/// The text of `ai-levels.toml`.
pub fn serialize(settings: &Settings) -> String {
    let mut out = String::from(
        "# Patina's classification levels and redaction for the AI assistant (see the\n\
         # documentation, \"AI assistant\"). Level names lowest first.\n",
    );
    out += &format!("levels = {}\n", settings.on);
    out += &format!("names = {}\n", array(&settings.names));
    out += &format!("redact = {}\n", settings.redact);
    let ids: Vec<String> = settings
        .categories
        .iter()
        .map(|category| category.id().to_owned())
        .collect();
    out += &format!("redact_categories = {}\n", array(&ids));
    for kind in Kind::ALL {
        for (thing, level) in settings.of(kind) {
            out += &format!("\n[[{}]]\n", kind.table());
            out += &format!("{} = {}\n", kind.key(), quote(thing));
            out += &format!("level = {}\n", quote(level));
        }
    }
    out
}

/// Reads `path` (missing: the defaults, levels off, redaction of secrets on).
pub fn load(path: &Path) -> (Settings, Vec<String>) {
    match crate::config::read_capped_to(path, MAX_FILE) {
        Ok(bytes) if bytes.len() as u64 > MAX_FILE => (
            Settings::default(),
            vec![tr("ai-levels.toml is too large and was not read.").to_owned()],
        ),
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            (Settings::default(), Vec::new())
        }
        Err(error) => (
            Settings::default(),
            vec![fill(
                tr("ai-levels.toml could not be read: {error}"),
                &[("error", &error.to_string())],
            )],
        ),
    }
}

/// Writes `path` atomically (mode 600, folder 700).
pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    use std::io::Write;
    let text = serialize(settings);
    crate::config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn level_names_are_two_to_eight_distinct_lines() {
        assert_eq!(
            clean_names(&names(&[" open ", "Secret"])),
            Some(names(&["open", "Secret"]))
        );
        assert_eq!(clean_names(&names(&["only"])), None);
        assert_eq!(
            clean_names(&names(&["a", "A"])),
            None,
            "the same ignoring case"
        );
        assert_eq!(clean_names(&names(&["a", " "])), None);
        assert_eq!(
            clean_names(&names(&["1", "2", "3", "4", "5", "6", "7", "8", "9"])),
            None
        );
        let long = "x".repeat(40);
        assert_eq!(
            clean_names(&[long, "b".into()]).unwrap()[0].chars().count(),
            MAX_NAME_CHARS
        );
    }

    #[test]
    fn unclassified_data_is_the_highest_and_an_unclassified_provider_the_lowest() {
        let mut settings = Settings {
            on: true,
            ..Settings::default()
        };
        assert!(settings.set(Kind::Provider, "p1", Some("internal")));
        assert!(settings.set(Kind::Provider, "p2", Some("gone")));
        let rules = Rules::new(&settings, &AiPolicy::unrestricted());
        assert!(rules.on());
        assert_eq!(rules.highest(), 3);
        assert_eq!(rules.data_rank(None), 3);
        assert_eq!(rules.data_rank(Some("INTERNAL")), 1);
        assert_eq!(
            rules.data_rank(Some("renamed")),
            3,
            "an unknown name counts as the highest"
        );
        assert_eq!(rules.provider_rank("p1"), 1);
        assert_eq!(
            rules.provider_rank("p2"),
            0,
            "an unknown name counts as the lowest"
        );
        assert_eq!(rules.provider_rank("p3"), 0);
        assert_eq!(rules.max_rank(["public", "confidential", "x"]), Some(2));
        assert_eq!(rules.max_rank(["x"]), None);
        assert_eq!(rules.name(9), "secret");
        // Off: no levels at all.
        let off = Rules::new(&Settings::default(), &AiPolicy::unrestricted());
        assert!(!off.on() && off.rank("public").is_none());
    }

    #[test]
    fn the_policy_holds_levels_names_redaction_and_providers() {
        let mut policy = AiPolicy::unrestricted();
        policy.levels = Some(true);
        policy.level_names = Some(names(&["low", "high"]));
        policy.redact = Some(true);
        policy.redact_categories = Some(vec![Category::Ip]);
        let rules = Rules::new(&Settings::default(), &policy);
        assert_eq!(rules.names, Some(names(&["low", "high"])));
        let redact = rules.redact.expect("forced on");
        assert_eq!(
            redact.categories.into_iter().collect::<Vec<_>>(),
            [Category::Ip]
        );
        policy.levels = Some(false);
        policy.redact = Some(false);
        let on = Settings {
            on: true,
            redact: true,
            ..Settings::default()
        };
        let rules = Rules::new(&on, &policy);
        assert!(!rules.on() && rules.redact.is_none(), "held off");
        assert!(rules.provider_allowed("anything", 443));
        let policy =
            crate::policy::parse("[ai]\nproviders = [\"ai.example.org\", \"localhost:11434\"]\n")
                .policy
                .ai;
        let rules = Rules::new(&Settings::default(), &policy);
        assert!(rules.provider_allowed("ai.example.org", 443));
        assert!(rules.provider_allowed("localhost", 11434));
        assert!(!rules.provider_allowed("localhost", 443));
        assert!(!rules.provider_allowed("api.openai.com", 443));
        assert_eq!(port_of("https://a.example/v1", true), 443);
        assert_eq!(port_of("http://localhost:11434", false), 11434);
        assert_eq!(port_of("http://[::1]", false), 80);
    }

    #[test]
    fn the_file_reads_back_as_written_and_bad_entries_are_left_out() {
        let mut settings = Settings {
            on: true,
            names: names(&["open", "closed"]),
            redact: true,
            categories: vec![Category::Secret, Category::Ip],
            assigned: Vec::new(),
        };
        settings.set(Kind::Provider, "p1", Some("closed"));
        settings.set(Kind::Host, "Admin@DB1.example.com.", Some("closed"));
        settings.set(Kind::Group, "DNS \"live\"", Some("open"));
        settings.set(Kind::Workspace, "Ops", Some("open"));
        assert_eq!(
            settings.level(Kind::Host, "db1.example.com"),
            Some("closed")
        );
        assert_eq!(settings.level(Kind::Group, "dns \"LIVE\""), Some("open"));
        assert!(!settings.set(Kind::Host, "-bad", Some("open")));
        let text = serialize(&settings);
        assert_eq!(parse(&text), (settings.clone(), Vec::new()));
        settings.set(Kind::Workspace, "OPS", None);
        assert_eq!(settings.level(Kind::Workspace, "Ops"), None);
        let (read, notices) = parse(
            "levels = true\nnames = [\"one\"]\nwhat = 1\n[[provider]]\nid = \"P1\"\nlevel = \"x\"\n\
             [[host]]\nhost = \"a.example\"\n[[thing]]\n[[group]]\nname = \"g\"\nlevel = \"x\"\n\
             [[group]]\nname = \"G\"\nlevel = \"y\"\n",
        );
        assert!(read.on);
        assert_eq!(
            read.names,
            Settings::default().names,
            "unusable names: the usual ones"
        );
        assert_eq!(
            read.assigned,
            [(Kind::Group, "g".to_owned(), "x".to_owned())]
        );
        assert_eq!(notices.len(), 6, "{notices:?}");
        // Levels off by default; redaction on, of tokens and passwords only.
        assert_eq!(parse(""), (Settings::default(), Vec::new()));
        assert!(!Settings::default().on && Settings::default().redact);
        assert_eq!(Settings::default().categories, [Category::Secret]);
    }

    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let path = dir.join("cfg").join(FILE_NAME);
        save(&path, &Settings::default()).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(load(&path).0, Settings::default());
        assert_eq!(
            load(&dir.join("missing.toml")),
            (Settings::default(), Vec::new())
        );
    }
}
