// SPDX-License-Identifier: GPL-3.0-or-later
//! Rules suggested by plugins (right `rule.suggest`, API 2).
//!
//! A plugin answers the `rules` call with up to [`MAX_SUGGESTIONS`] rules in the keys of
//! `rules.toml` (see `examples/plugins/README.md`). A suggestion does nothing until the user
//! accepts it on the Rules page; then it is an ordinary rule with the origin `plugin:<name>`.
//! The format has no key for `enabled`, `automatic`, `origin`, `plugin` or `cooldown`, and an
//! unknown key drops the suggestion: a plugin can never ask for automatic runs, and its
//! `plugin` action always calls the suggesting plugin itself.
//!
//! Which suggestions the user accepted or dismissed is kept in the state folder
//! (`rule-suggestions`, mode 600, one `<plugin>/<id>` per line), so they do not come back.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::i18n::{language, Lang};
use crate::plugin::valid_name;
use crate::rules::{check, ActionKind, Origin, Spec, TriggerKind, DEFAULT_COOLDOWN_SECS};

/// At most this many suggestions per plugin (more are dropped and counted).
pub const MAX_SUGGESTIONS: usize = 8;
/// Longest description shown (characters; a longer one is cut).
pub const MAX_DESCRIPTION: usize = 200;
/// At most this many handled suggestions are remembered (the oldest are forgotten).
pub const MAX_HANDLED: usize = 256;
/// The file of handled suggestions, in the state folder.
pub const FILE: &str = "rule-suggestions";
const MAX_FILE_BYTES: u64 = 32 * 1024;

/// One suggestion as the plugin sends it: the keys of `rules.toml` a plugin may set.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    name_de: Option<String>,
    description: String,
    description_de: Option<String>,
    trigger: String,
    pattern: String,
    regex: bool,
    ignore_case: bool,
    exit: String,
    command_match: String,
    event: String,
    channel: String,
    panes: String,
    hosts: Vec<String>,
    groups: Vec<String>,
    action: String,
    message: String,
    mark: String,
    command: String,
    snippet: String,
}

/// A checked suggestion of one plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    /// Unique for the plugin (a plugin name: `[a-z0-9][a-z0-9-]{0,39}`).
    pub id: String,
    name: String,
    name_de: Option<String>,
    description: String,
    description_de: Option<String>,
    /// The rule with the English name: origin the plugin, on, never automatic.
    spec: Spec,
}

impl Suggestion {
    /// The name in the user's language.
    pub fn name(&self) -> &str {
        match (&self.name_de, language()) {
            (Some(name), Lang::De) => name,
            _ => &self.name,
        }
    }

    /// The description in the user's language (may be empty).
    pub fn description(&self) -> &str {
        match (&self.description_de, language()) {
            (Some(text), Lang::De) => text,
            _ => &self.description,
        }
    }

    /// The rule as it is accepted: named in the user's language.
    pub fn rule(&self) -> Spec {
        Spec {
            name: self.name().to_owned(),
            ..self.spec.clone()
        }
    }

    /// The channel a channel rule watches (`<plugin>.<channel>`).
    pub fn channel(&self) -> Option<&str> {
        (self.spec.trigger_kind() == Some(TriggerKind::Channel))
            .then_some(self.spec.channel.as_str())
    }
}

/// Checks the suggestions of plugin `plugin` (the values of its `rules` key). Invalid ones,
/// repeated ids and those over [`MAX_SUGGESTIONS`] are dropped and counted.
pub fn parse_all(raw: Vec<serde_json::Value>, plugin: &str) -> (Vec<Suggestion>, usize) {
    let total = raw.len();
    let mut out: Vec<Suggestion> = Vec::new();
    for value in raw {
        if out.len() == MAX_SUGGESTIONS {
            break;
        }
        let Some(suggestion) = parse_one(value, plugin) else {
            continue;
        };
        if out.iter().any(|known| known.id == suggestion.id) {
            continue;
        }
        out.push(suggestion);
    }
    let dropped = total - out.len();
    (out, dropped)
}

fn parse_one(value: serde_json::Value, plugin: &str) -> Option<Suggestion> {
    let raw: Raw = serde_json::from_value(value).ok()?;
    if !valid_name(&raw.id) {
        return None;
    }
    let plugin_action = raw.action == ActionKind::Plugin.id();
    let spec = Spec {
        name: raw.name.clone(),
        enabled: true,
        origin: Origin::Plugin(plugin.to_owned()),
        hosts: raw.hosts,
        groups: raw.groups,
        panes: raw.panes,
        trigger: raw.trigger,
        pattern: raw.pattern,
        regex: raw.regex,
        ignore_case: raw.ignore_case,
        exit: raw.exit,
        command_match: raw.command_match,
        event: raw.event,
        channel: raw.channel,
        action: raw.action,
        message: raw.message,
        mark: raw.mark,
        command: raw.command,
        snippet: raw.snippet,
        // The plugin action reaches the suggesting plugin, never another one.
        plugin: if plugin_action {
            plugin.to_owned()
        } else {
            String::new()
        },
        automatic: false,
        cooldown: DEFAULT_COOLDOWN_SECS,
        ..Spec::default()
    };
    check::check(&spec).ok()?;
    // The German name must make a valid rule as well.
    if let Some(name) = &raw.name_de {
        check::check(&Spec {
            name: name.clone(),
            ..spec.clone()
        })
        .ok()?;
    }
    let description = |text: &str| crate::plugin::shown(text, MAX_DESCRIPTION);
    Some(Suggestion {
        id: raw.id,
        name: raw.name,
        name_de: raw.name_de,
        description: description(&raw.description),
        description_de: raw.description_de.as_deref().map(description),
        spec,
    })
}

/// The key of a suggestion in the store.
fn key(plugin: &str, id: &str) -> String {
    format!("{plugin}/{id}")
}

fn valid_key(line: &str) -> bool {
    line.split_once('/')
        .is_some_and(|(plugin, id)| valid_name(plugin) && valid_name(id))
}

/// The suggestions the user accepted or dismissed (they are not offered again).
#[derive(Debug, Default)]
pub struct Store {
    /// `None`: kept in memory only (tests, no state folder).
    path: Option<PathBuf>,
    /// Oldest first.
    handled: Vec<String>,
    set: HashSet<String>,
}

impl Store {
    /// The store in `dir` (the state folder); a missing or broken file is an empty store.
    pub fn open(dir: Option<&Path>) -> Self {
        let path = dir.map(|dir| dir.join(FILE));
        // A link is not read (writing replaces it).
        let link = path.as_deref().is_some_and(|path| {
            std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        });
        let text = match path
            .as_deref()
            .filter(|_| !link)
            .map(|path| crate::config::read_bounded(path, MAX_FILE_BYTES))
        {
            Some(Ok(Some(text))) => text,
            Some(Err(err)) => {
                log::warn!("rules: the handled rule suggestions could not be read: {err}");
                String::new()
            }
            _ => String::new(),
        };
        let mut store = Self {
            path,
            ..Self::default()
        };
        for line in text.lines().map(str::trim).filter(|line| valid_key(line)) {
            store.remember(line.to_owned());
        }
        store
    }

    fn remember(&mut self, key: String) {
        if self.set.insert(key.clone()) {
            self.handled.push(key);
        }
        while self.handled.len() > MAX_HANDLED {
            let old = self.handled.remove(0);
            self.set.remove(&old);
        }
    }

    pub fn handled(&self, plugin: &str, id: &str) -> bool {
        self.set.contains(&key(plugin, id))
    }

    /// Remembers an accepted or dismissed suggestion and saves the store.
    pub fn add(&mut self, plugin: &str, id: &str) {
        self.remember(key(plugin, id));
        if let Err(err) = self.save() {
            log::warn!("rules: the handled rule suggestions could not be saved: {err}");
        }
    }

    fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut text = String::new();
        for line in &self.handled {
            text += line;
            text += "\n";
        }
        crate::config::write_atomic(path, |file| file.write_all(text.as_bytes()))
    }
}

/// The SDK's types for suggestions (`examples/plugins/sdk`), to check they fit this format.
#[cfg(test)]
#[path = "../examples/plugins/sdk/src/rules.rs"]
mod sdk_rules;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::set_language;
    use crate::test_dir::TempDir;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    fn disk_full() -> serde_json::Value {
        json!({
            "id": "disk-full",
            "name": "Disk full: suggest df -h",
            "name_de": "Platte voll: df -h vorschlagen",
            "description": "When a command reports a full disk, put df -h into the input line.",
            "description_de": "Meldet ein Befehl eine volle Platte, steht df -h in der Eingabe.",
            "trigger": "output",
            "pattern": "No space left on device",
            "panes": "ssh",
            "hosts": ["*.example.org"],
            "action": "suggest",
            "command": "df -h"
        })
    }

    #[test]
    fn a_suggestion_becomes_a_rule_of_the_plugin_that_never_runs_by_itself() {
        let (list, dropped) = parse_all(vec![disk_full()], "hosts-list");
        assert_eq!(dropped, 0);
        let rule = list[0].rule();
        assert_eq!(rule.origin, Origin::Plugin("hosts-list".into()));
        assert!(rule.enabled && !rule.automatic);
        assert_eq!(rule.cooldown, DEFAULT_COOLDOWN_SECS);
        assert_eq!(rule.command, "df -h");
        assert_eq!(rule.hosts, ["*.example.org"]);
        assert!(check::check(&rule).is_ok());
        set_language(Lang::De);
        assert_eq!(list[0].rule().name, "Platte voll: df -h vorschlagen");
        assert!(list[0].description().starts_with("Meldet"));
        set_language(Lang::En);
        assert_eq!(list[0].name(), "Disk full: suggest df -h");
    }

    #[test]
    fn keys_a_plugin_may_not_set_drop_the_suggestion() {
        for (key, value) in [
            ("automatic", json!(true)),
            ("enabled", json!(false)),
            ("origin", json!("user")),
            ("plugin", json!("other")),
            ("cooldown", json!(1)),
            ("colour", json!("red")),
        ] {
            let mut value_of = disk_full();
            value_of[key] = value;
            assert_eq!(parse_all(vec![value_of], "p"), (vec![], 1), "{key}");
        }
    }

    #[test]
    fn invalid_repeated_and_surplus_suggestions_are_dropped() {
        let mut bad_id = disk_full();
        bad_id["id"] = json!("Disk Full");
        let mut bad_rule = disk_full();
        bad_rule["pattern"] = json!("");
        let mut bad_german = disk_full();
        bad_german["name_de"] = json!("");
        let mut hidden = disk_full();
        hidden["command"] = json!("df\u{202e} -h");
        let (list, dropped) = parse_all(
            vec![
                disk_full(),
                disk_full(),
                bad_id,
                bad_rule,
                bad_german,
                hidden,
                json!("text"),
            ],
            "p",
        );
        assert_eq!((list.len(), dropped), (1, 6));
        let many: Vec<_> = (0..12)
            .map(|n| {
                let mut value = disk_full();
                value["id"] = json!(format!("rule-{n}"));
                value
            })
            .collect();
        let (list, dropped) = parse_all(many, "p");
        assert_eq!(
            (list.len(), dropped),
            (MAX_SUGGESTIONS, 12 - MAX_SUGGESTIONS)
        );
    }

    #[test]
    fn the_plugin_action_calls_the_suggesting_plugin() {
        let mut value = disk_full();
        value["action"] = json!("plugin");
        value["command"] = json!("");
        let (list, _) = parse_all(vec![value], "watcher");
        assert_eq!(list[0].rule().plugin, "watcher");
        let mut channel = json!({
            "id": "alarm",
            "name": "Alarm",
            "trigger": "channel",
            "channel": "feed.alarms",
            "action": "notice",
            "message": "New alarm"
        });
        let (list, _) = parse_all(vec![channel.clone()], "watcher");
        assert_eq!(list[0].channel(), Some("feed.alarms"));
        channel["description"] = json!("line\nbreak\u{1b}[31m");
        let (list, _) = parse_all(vec![channel], "watcher");
        assert!(!list[0].description().chars().any(char::is_control));
    }

    #[test]
    fn what_the_sdk_builds_is_accepted_as_it_is() {
        use super::sdk_rules::RuleSuggestion as Sdk;
        let built = [
            Sdk::on_output(
                "disk-full",
                "Disk full: suggest df -h",
                "No space left on device",
            )
            .description("Puts df -h into the input line.")
            .german("Platte voll", "Legt df -h in die Eingabe.")
            .panes("ssh")
            .hosts(&["*.example.org"])
            .suggest("df -h"),
            Sdk::on_output("error", "Error", "(?P<word>err)or")
                .regex()
                .ignore_case()
                .command_match("make*")
                .groups(&["build"])
                .run("echo {{word}}"),
            Sdk::on_command_end("failed", "Failed", "!=0").mark("block"),
            Sdk::on_connection("lost", "Lost", "failed").host_note(),
            Sdk::on_channel("alarm", "Alarm", "feed.alarms").notice("New alarm"),
            Sdk::on_command_end("ask", "Ask", "1-5").call_plugin(),
        ];
        let values: Vec<_> = built
            .iter()
            .map(|rule| serde_json::to_value(rule).unwrap())
            .collect();
        let (list, dropped) = parse_all(values, "tips");
        assert_eq!(dropped, 0, "{built:?}");
        assert_eq!(list.len(), built.len());
        assert_eq!(list[5].rule().plugin, "tips");
    }

    #[test]
    fn the_store_remembers_handled_suggestions_in_a_private_file() {
        let dir = TempDir::new();
        let mut store = Store::open(Some(dir.path()));
        assert!(!store.handled("p", "a"));
        store.add("p", "a");
        store.add("p", "b");
        let path = dir.path().join(FILE);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let again = Store::open(Some(dir.path()));
        assert!(again.handled("p", "a") && again.handled("p", "b") && !again.handled("q", "a"));
        // Lines that are no key are left out; the list is bounded.
        std::fs::write(&path, "p/a\nnot a key\n../x/y\n").unwrap();
        let mut store = Store::open(Some(dir.path()));
        assert!(store.handled("p", "a"));
        for n in 0..MAX_HANDLED + 5 {
            store.add("p", &format!("n{n}"));
        }
        assert!(!store.handled("p", "a"));
        assert_eq!(Store::open(Some(dir.path())).handled.len(), MAX_HANDLED);
    }

    #[test]
    fn a_link_in_place_of_the_store_is_replaced_not_followed() {
        let dir = TempDir::new();
        let target = dir.path().join("target");
        std::fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join(FILE)).unwrap();
        let mut store = Store::open(Some(dir.path()));
        store.add("p", "a");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }
}
