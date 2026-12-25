// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules a plugin suggests (API 2, right `rule.suggest`): the answer to the `rules` call.
//!
//! The keys are those of Patina's `rules.toml`. The user accepts or dismisses each suggestion in
//! Settings → Rules; an accepted rule never runs without asking, and its `plugin` action calls
//! the suggesting plugin. Patina's own tests read this file, too.

use serde::Serialize;

/// One suggested rule. Start with one of the `on_*` functions, then set the action.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RuleSuggestion {
    /// Unique for the plugin: `[a-z0-9][a-z0-9-]{0,39}`.
    pub id: String,
    /// At most 60 characters.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_de: Option<String>,
    /// One line, shown below the name (at most 200 characters are shown).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_de: Option<String>,
    /// `output`, `command_end`, `connection` or `channel`.
    pub trigger: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pattern: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub regex: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ignore_case: bool,
    /// `N`, `!=N` or `N-M`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub exit: String,
    /// A pattern (`*` and `?`) for the command line.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command_match: String,
    /// `opened`, `closed` or `failed`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub event: String,
    /// `<plugin>.<channel>`: one of the plugin's own channels or one it may read.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub channel: String,
    /// `all`, `local` or `ssh`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub panes: String,
    /// Host name patterns (`*` and `?`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Tab group names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// `notice`, `mark`, `host_note`, `suggest`, `run` or `plugin`.
    pub action: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// `block`, `pane` or `tab`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mark: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub snippet: String,
}

impl RuleSuggestion {
    fn new(id: &str, name: &str, trigger: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            trigger: trigger.to_owned(),
            ..Self::default()
        }
    }

    /// When the output of a command contains `text`.
    pub fn on_output(id: &str, name: &str, text: &str) -> Self {
        Self {
            pattern: text.to_owned(),
            ..Self::new(id, name, "output")
        }
    }

    /// When a command ends with an exit code that matches `exit` (`N`, `!=N` or `N-M`).
    pub fn on_command_end(id: &str, name: &str, exit: &str) -> Self {
        Self {
            exit: exit.to_owned(),
            ..Self::new(id, name, "command_end")
        }
    }

    /// When an ssh pane is `opened`, `closed` or `failed`.
    pub fn on_connection(id: &str, name: &str, event: &str) -> Self {
        Self {
            event: event.to_owned(),
            ..Self::new(id, name, "connection")
        }
    }

    /// When the channel `channel` (`<plugin>.<channel>`) gets new data.
    pub fn on_channel(id: &str, name: &str, channel: &str) -> Self {
        Self {
            channel: channel.to_owned(),
            ..Self::new(id, name, "channel")
        }
    }

    pub fn description(mut self, text: &str) -> Self {
        self.description = text.to_owned();
        self
    }

    /// The German name and description.
    pub fn german(mut self, name: &str, description: &str) -> Self {
        self.name_de = Some(name.to_owned());
        self.description_de = Some(description.to_owned());
        self
    }

    /// The pattern is a regular expression (its groups are placeholders).
    pub fn regex(mut self) -> Self {
        self.regex = true;
        self
    }

    pub fn ignore_case(mut self) -> Self {
        self.ignore_case = true;
        self
    }

    /// Only for command lines that match `pattern` (`*` and `?`).
    pub fn command_match(mut self, pattern: &str) -> Self {
        self.command_match = pattern.to_owned();
        self
    }

    /// `all`, `local` or `ssh`.
    pub fn panes(mut self, panes: &str) -> Self {
        self.panes = panes.to_owned();
        self
    }

    pub fn hosts(mut self, hosts: &[&str]) -> Self {
        self.hosts = hosts.iter().map(|host| (*host).to_owned()).collect();
        self
    }

    pub fn groups(mut self, groups: &[&str]) -> Self {
        self.groups = groups.iter().map(|group| (*group).to_owned()).collect();
        self
    }

    fn action(mut self, action: &str) -> Self {
        self.action = action.to_owned();
        self
    }

    /// Shows `text` as a hint.
    pub fn notice(mut self, text: &str) -> Self {
        self.message = text.to_owned();
        self.action("notice")
    }

    /// Marks the `block`, `pane` or `tab`.
    pub fn mark(mut self, target: &str) -> Self {
        self.mark = target.to_owned();
        self.action("mark")
    }

    /// Shows the note of the pane's host.
    pub fn host_note(self) -> Self {
        self.action("host_note")
    }

    /// Puts `command` into the input line (never sent).
    pub fn suggest(mut self, command: &str) -> Self {
        self.command = command.to_owned();
        self.action("suggest")
    }

    /// Runs `command` after the user approves it.
    pub fn run(mut self, command: &str) -> Self {
        self.command = command.to_owned();
        self.action("run")
    }

    /// Hands the event to this plugin (it needs the right `rule.events`).
    pub fn call_plugin(self) -> Self {
        self.action("plugin")
    }
}
