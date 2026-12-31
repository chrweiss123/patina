// SPDX-License-Identifier: GPL-3.0-or-later
//! What plugins published for the AI agent (see `docs/ai-agent.md#plugin-data`).
//!
//! No new channel: a plugin that may publish (`events.publish`) publishes under a name that
//! starts with `ai.`, and Patina keeps the latest text of each name here when the user listed
//! the plugin in `[agent] plugins`. The agent's tool `plugin_data` reads it (the list of
//! topics, or one topic's text). The store is small and fixed in size: a plugin that floods it
//! only replaces its own topics, and what the agent reads is cut and marked as data.
//!
//! Plain Rust: no state of the application.

use std::collections::BTreeMap;

/// The prefix of a published name that is meant for the agent.
pub const PREFIX: &str = "ai.";
/// The most plugins kept.
pub const MAX_PLUGINS: usize = 16;
/// The most topics of one plugin.
pub const MAX_TOPICS: usize = 16;
/// The most bytes of one topic's text (the rest is cut).
pub const MAX_TOPIC_BYTES: usize = 8 << 10;
/// The longest topic name, in bytes.
pub const MAX_TOPIC_NAME: usize = 64;

/// The latest text of each topic of each plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Store {
    plugins: BTreeMap<String, BTreeMap<String, String>>,
}

/// Whether `name` is a topic name: 1 to [`MAX_TOPIC_NAME`] of `a-z`, `0-9`, `_`, `-` and `.`.
pub fn topic_ok(name: &str) -> bool {
    (1..=MAX_TOPIC_NAME).contains(&name.len())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
}

impl Store {
    /// Keeps `data` for the published `name` of `plugin` when `name` starts with [`PREFIX`]
    /// and the rest is a topic name. Returns whether it was kept.
    pub fn publish(&mut self, plugin: &str, name: &str, data: &str) -> bool {
        let Some(topic) = name.strip_prefix(PREFIX).filter(|topic| topic_ok(topic)) else {
            return false;
        };
        if !self.plugins.contains_key(plugin) && self.plugins.len() >= MAX_PLUGINS {
            return false;
        }
        let topics = self.plugins.entry(plugin.to_owned()).or_default();
        if !topics.contains_key(topic) && topics.len() >= MAX_TOPICS {
            return false;
        }
        let (text, _) = crate::modules::ai::toolcall::head_bytes(data, MAX_TOPIC_BYTES);
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .filter(|c| !crate::cleantext::is_invisible_format(*c))
            .collect();
        topics.insert(topic.to_owned(), clean);
        true
    }

    /// The topics a plugin published, sorted.
    pub fn topics(&self, plugin: &str) -> Vec<&str> {
        self.plugins
            .get(plugin)
            .map(|topics| topics.keys().map(String::as_str).collect())
            .unwrap_or_default()
    }

    pub fn get(&self, plugin: &str, topic: &str) -> Option<&str> {
        self.plugins.get(plugin)?.get(topic).map(String::as_str)
    }

    /// Keeps only the plugins in `allowed`.
    pub fn retain(&mut self, allowed: &[String]) {
        self.plugins.retain(|plugin, _| allowed.contains(plugin));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ai_names_with_a_clean_topic_are_kept_and_the_store_is_bounded() {
        let mut store = Store::default();
        assert!(store.publish("weather", "ai.now", "sunny\u{1b}[31m\u{202e}"));
        assert_eq!(store.get("weather", "now"), Some("sunny[31m"));
        assert!(!store.publish("weather", "now", "x"));
        assert!(!store.publish("weather", "ai.", "x"));
        assert!(!store.publish("weather", "ai.Bad Name", "x"));
        assert!(store.publish("weather", "ai.now", "rain"));
        assert_eq!(store.topics("weather"), ["now"]);
        for n in 0..MAX_TOPICS + 4 {
            store.publish("weather", &format!("ai.t{n}"), "x");
        }
        assert_eq!(store.topics("weather").len(), MAX_TOPICS);
        for n in 0..MAX_PLUGINS + 4 {
            store.publish(&format!("p{n}"), "ai.a", "x");
        }
        assert!(store.plugins.len() <= MAX_PLUGINS);
        store.publish("weather", "ai.now", &"y".repeat(MAX_TOPIC_BYTES * 2));
        assert_eq!(
            store.get("weather", "now").map(str::len),
            Some(MAX_TOPIC_BYTES)
        );
        store.retain(&[]);
        assert!(store.topics("weather").is_empty());
    }
}
