//! What the app tells plugins that listen: output, prompt marks, settings and module switches.
//!
//! Each kind of event is behind its own right (`events.<kind>`, checked when it is delivered)
//! and nothing is looked at while no plugin with that right listens for the kind. An event
//! never carries text from a pane: `output` says how many bytes arrived, sampled at most
//! every [`OUTPUT_EVERY`] per pane, and only a plugin that may also read panes (`pane.read`)
//! hears of it at all.

use super::Plugins;
use crate::App;
use patina_events::{Event as BusEvent, EventKind, PromptMark, MAX_SETTING_KEY};
use patina_ids::{ModuleId, PaneId, PluginId};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// The shortest time between two `output` events of one pane.
pub(crate) const OUTPUT_EVERY: Duration = Duration::from_millis(250);

/// The most settings one `setting.changed` burst names (a restore of the defaults changes
/// many at once; the rest is dropped, not queued).
pub(crate) const MAX_KEYS: usize = 32;

/// What was counted of one pane's output when it was last looked at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OutputSeen {
    total: u64,
    at: Instant,
}

impl Plugins {
    /// Whether a plugin that may receive events of `kind` listens for them.
    pub(crate) fn wants(&self, kind: EventKind) -> bool {
        self.subscribed
            .iter()
            .any(|(id, kinds)| kinds.contains(&kind) && self.may_hear(&PluginId(id.clone()), kind))
    }

    /// Whether `plugin` may be told of `kind` (its right, and for output also reading panes).
    pub(crate) fn may_hear(&self, plugin: &PluginId, kind: EventKind) -> bool {
        self.gate.granted(plugin, &kind.right_name())
            && (kind != EventKind::Output || self.gate.granted(plugin, "pane.read"))
    }
}

/// The settings that differ between two config files (as TOML text), as `section.key`. Tables
/// are walked, lists and values are compared as a whole, so no value is ever named. At most
/// [`MAX_KEYS`] keys, each short enough for an event.
pub(crate) fn changed_keys(old: &str, new: &str) -> Vec<String> {
    fn flat(prefix: &str, table: &toml::Table, out: &mut BTreeMap<String, String>) {
        for (key, value) in table {
            let name = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match value {
                toml::Value::Table(inner) => flat(&name, inner, out),
                other => {
                    out.insert(name, other.to_string());
                }
            }
        }
    }
    let read = |text: &str| {
        let mut out = BTreeMap::new();
        if let Ok(table) = text.parse::<toml::Table>() {
            flat("", &table, &mut out);
        }
        out
    };
    let (old, new) = (read(old), read(new));
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    names
        .into_iter()
        .filter(|name| old.get(*name) != new.get(*name) && name.len() <= MAX_SETTING_KEY)
        .take(MAX_KEYS)
        .cloned()
        .collect()
}

impl App {
    /// Counts what the listening plugins asked for in the panes: output (sampled) and prompt
    /// marks. Runs with the tick; costs nothing while no plugin listens.
    pub(crate) fn plugin_poll_streams(&mut self, now: Instant) {
        let want_output = self.plugins.wants(EventKind::Output);
        let want_marks = self.plugins.wants(EventKind::PromptMark);
        let mut events = Vec::new();
        let mut seen = std::mem::take(&mut self.plugins.output_seen);
        let mut alive = BTreeSet::new();
        for pane in self.all_panes() {
            pane.session.watch_marks(want_marks);
            alive.insert(pane.id);
            let pid = PaneId(pane.id);
            if want_marks {
                for mark in pane.session.take_marks() {
                    use crate::osc133::Mark;
                    let mark = match mark {
                        Mark::PromptStart => PromptMark::PromptStart,
                        Mark::PromptEnd => PromptMark::InputStart,
                        Mark::OutputStart => PromptMark::OutputStart,
                        // The end of a command is `block.finished`.
                        Mark::Finished(_) => continue,
                    };
                    events.push(BusEvent::PromptMark { pane: pid, mark });
                }
            }
            if !want_output {
                continue;
            }
            let total = pane.session.output_total();
            match seen.get(&pane.id).copied() {
                // The first look only sets the starting point.
                None => {
                    seen.insert(pane.id, OutputSeen { total, at: now });
                }
                Some(before) if now.duration_since(before.at) >= OUTPUT_EVERY => {
                    if total != before.total {
                        let bytes = total.wrapping_sub(before.total).min(u64::from(u32::MAX));
                        events.push(BusEvent::Output {
                            pane: pid,
                            bytes: bytes as u32,
                        });
                    }
                    seen.insert(pane.id, OutputSeen { total, at: now });
                }
                Some(_) => {}
            }
        }
        // Panes that went away and a plugin that stopped listening start over.
        seen.retain(|id, _| want_output && alive.contains(id));
        self.plugins.output_seen = seen;
        for event in events {
            self.plugins.publish(event);
        }
    }

    /// The settings changed from `old` to `new` (config file text): tell the plugins which.
    pub(crate) fn plugin_setting_changed(&mut self, old: &crate::config::Settings) {
        if !self.plugins.wants(EventKind::SettingChanged) {
            return;
        }
        let keys = changed_keys(
            &crate::config::serialize(old),
            &crate::config::serialize(&self.settings),
        );
        for key in keys {
            self.plugins.publish(BusEvent::SettingChanged { key });
        }
    }

    /// A module was switched.
    pub(crate) fn plugin_module_toggled(&mut self, module: &ModuleId, on: bool) {
        self.plugins.publish(BusEvent::ModuleToggled {
            module: module.clone(),
            on,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_keys_name_settings_never_values() {
        let old = "[general]\nlanguage = \"en\"\n[terminal]\nfont = \"x\"\n";
        let new = "[general]\nlanguage = \"de\"\n[terminal]\nfont = \"x\"\n[extra]\nnew = 1\n";
        assert_eq!(changed_keys(old, new), ["extra.new", "general.language"]);
        assert!(changed_keys(old, old).is_empty());
        assert!(changed_keys("not = [toml", new)
            .iter()
            .all(|k| !k.contains("de")));
    }

    #[test]
    fn changed_keys_are_bounded() {
        let many = |tag: &str| {
            (0..200)
                .map(|n| format!("k{n} = \"{tag}\"\n"))
                .collect::<String>()
        };
        assert_eq!(changed_keys(&many("a"), &many("b")).len(), MAX_KEYS);
        let long = "k".repeat(MAX_SETTING_KEY + 1);
        let new = format!("{long} = 1\nshort = 1\n");
        assert_eq!(changed_keys("", &new), ["short"]);
    }
}
