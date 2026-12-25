// SPDX-License-Identifier: GPL-3.0-or-later
//! The rule editor in the application: what the Rules page shows of the running rules (hits,
//! the rule log, the policy, the block for the dry run) and what only the application can do
//! for it (resume automatic, clear the log). The rules themselves are settings: the page changes
//! them through `SettingsChanged` like any other setting.

use std::collections::HashMap;
use std::path::PathBuf;

use iced::Task;

use crate::blocks::{self, BlockId};
use crate::policy::Locked;
use crate::rule_form::BlockInfo;
use crate::rules::engine::MAX_SCAN_BYTES;
use crate::session::PaneId;
use crate::settings_rules::{Request, RuleStat, Snapshot, LOG_SHOWN};
use crate::settings_ui::Category;
use crate::{App, Message};

impl App {
    fn rules_page_shown(&self) -> bool {
        self.settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.category == Category::Rules)
    }

    /// What the Rules page shows, if the settings dialog is open on it. The block for the dry
    /// run is taken once per dialog (the focused pane's selected block, else its newest one).
    pub(crate) fn rules_page_refresh(&mut self) {
        if !self.rules_page_shown() {
            return;
        }
        let data = self.rules_snapshot();
        let wants_block = self
            .settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.rules.wants_block());
        let block = if wants_block {
            let pane = self.focused();
            let selected = pane.selected_finished_block();
            pane.palette_block()
                .and_then(|block| self.rule_block_info(pane.id, block, selected == Some(block)))
        } else {
            None
        };
        if let Some(dialog) = &mut self.settings_dialog {
            if wants_block {
                dialog.rules.set_block(block);
            }
            dialog.rules.set_data(data, &self.settings);
        }
    }

    fn rules_snapshot(&self) -> Snapshot {
        let last = self.rules.log_file.last_fired();
        let stats: HashMap<String, RuleStat> = self
            .settings
            .rules
            .list
            .iter()
            .map(|spec| {
                let running = self.rules.runtime.stats(&spec.name);
                let stat = RuleStat {
                    hits: running.map_or(0, |stats| stats.hits),
                    last: running
                        .and_then(|stats| stats.last)
                        .or_else(|| last.get(&spec.name).copied()),
                };
                (spec.name.clone(), stat)
            })
            .collect();
        let log = self
            .rules
            .log_file
            .entries()
            .rev()
            .take(LOG_SHOWN)
            .map(crate::rulelog::line_text)
            .collect();
        let policy = crate::policy::current();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Snapshot {
            stats,
            log,
            paused: self.rules.runtime.paused,
            automatic_locked: policy.locked(Locked::Automatic),
            plugin_rules_locked: policy.locked(Locked::PluginRules),
            file: self.rules_file.path.as_deref().map_or_else(
                || "rules.toml".to_owned(),
                |path| crate::settings_plugins::shown_path(path, home.as_deref()),
            ),
        }
    }

    /// A finished block of `pane` for the dry run; `None` if it is gone or not finished.
    pub(crate) fn rule_block_info(
        &self,
        pane: PaneId,
        block: BlockId,
        selected: bool,
    ) -> Option<BlockInfo> {
        let (tab, p) = self.tab_and_pane(pane)?;
        let found = blocks::lock(p.session.blocks())
            .get(block)
            .filter(|found| found.state() == blocks::State::Finished)
            .cloned()?;
        Some(BlockInfo {
            command: found
                .typed
                .as_ref()
                .map(|typed| typed.text.clone())
                .unwrap_or_default(),
            output: p
                .session
                .block_output(block, MAX_SCAN_BYTES)
                .map(|(text, _)| text),
            exit: found.exit,
            estimated: found.estimated,
            facts: self.rule_facts(tab, p),
            live: self.guard_live(p),
            broadcast: p.ring.is_some(),
            pane: Self::pane_label(p),
            selected,
        })
    }

    /// What the Rules page asked for.
    pub(crate) fn rules_request(&mut self, request: Request) -> Task<Message> {
        let task = match request {
            Request::SetPaused(paused) => {
                if self.rules.runtime.paused != paused {
                    self.toggle_automatic_pause()
                } else {
                    Task::none()
                }
            }
            Request::ClearLog => {
                self.rules.log_file.clear();
                self.rules.runtime.log.clear();
                log::info!("rules: the rule log was cleared");
                Task::none()
            }
        };
        self.rules_page_refresh();
        task
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::runtime::{Fired, Outcome};
    use crate::rules::{check, ActionKind, Spec};
    use crate::settings_rules::{self, Msg};
    use crate::settings_ui::Message as UiMessage;
    use crate::test_env::app;

    fn open_rules(app: &mut App) {
        app.open_settings();
        let _ = app.settings_message(UiMessage::Select(Category::Rules));
    }

    fn page(app: &App) -> &settings_rules::State {
        &app.settings_dialog.as_ref().expect("the dialog").rules
    }

    fn rule(name: &str) -> Spec {
        Spec {
            name: name.into(),
            pattern: "error".into(),
            message: "Look".into(),
            ..Spec::default()
        }
    }

    #[test]
    fn the_page_shows_hits_and_the_log_and_saves_through_the_settings() {
        let mut app = app();
        app.settings.rules.list = vec![rule("Disk")];
        check::check_set(&mut app.settings.rules);
        app.rules_rebuild();
        open_rules(&mut app);
        assert_eq!(
            page(&app).data.stats.get("Disk"),
            Some(&RuleStat::default())
        );
        assert!(page(&app).data.log.is_empty());
        assert!(!page(&app).wants_block(), "looked for once");
        app.rule_record(Fired {
            at: 1_766_651_862,
            rule: "Disk".into(),
            pane: Some("#1".into()),
            host: None,
            action: ActionKind::Notice,
            outcome: Outcome::Shown,
        });
        // Recorded while the page is shown: the hit and the line are there at once.
        let stat = page(&app).data.stats.get("Disk").copied().unwrap();
        assert_eq!(stat.hits, 1);
        assert_eq!(stat.last, Some(1_766_651_862));
        assert_eq!(page(&app).data.log.len(), 1);
        assert!(page(&app).data.log[0].contains(" · Disk · #1 · - · "));
        // A new rule from the form ends up in the settings and the engine.
        let _ = app.settings_message(UiMessage::Rules(Msg::New));
        for message in [
            Msg::Name("Fatal".into()),
            Msg::Pattern("fatal".into()),
            Msg::NoticeText("Look".into()),
            Msg::Save,
        ] {
            let _ = app.settings_message(UiMessage::Rules(message));
        }
        assert_eq!(app.settings.rules.list.len(), 2);
        assert_eq!(app.settings.rules.list[1].name, "Fatal");
        assert!(!app.rules.engine.is_empty());
        // Clearing the log empties the page and the memory.
        let _ = app.settings_message(UiMessage::Rules(Msg::ClearLog));
        let _ = app.settings_message(UiMessage::Rules(Msg::ClearLogConfirm));
        assert!(page(&app).data.log.is_empty());
        assert!(app.rules.runtime.log.is_empty());
    }

    #[test]
    fn the_policy_reaches_the_page() {
        let mut app = app();
        crate::policy::set_policy_for_test(crate::policy::Policy::strictest());
        open_rules(&mut app);
        assert!(page(&app).data.automatic_locked);
        assert!(page(&app).data.plugin_rules_locked);
        // A forged switch does nothing.
        let _ = app.settings_message(UiMessage::Rules(Msg::Automatic(true)));
        let _ = app.settings_message(UiMessage::Rules(Msg::AutomaticConfirm));
        assert!(!app.settings.rules.automatic.enabled);
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    }
}
