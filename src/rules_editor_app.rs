// SPDX-License-Identifier: GPL-3.0-or-later
//! The rule editor in the application: what the Rules page shows of the running rules (hits,
//! the rule log, the policy, the block for the dry run) and what only the application can do
//! for it (resume automatic, clear the log). The rules themselves are settings: the page changes
//! them through `SettingsChanged` like any other setting.

use std::collections::HashMap;
use std::path::PathBuf;

use iced::Task;

use crate::blocks::{self, BlockId};
use crate::cleantext::same_name;
use crate::i18n::tr;
use crate::menu;
use crate::policy::Locked;
use crate::rule_form::{BlockInfo, Form};
use crate::rules::engine::MAX_SCAN_BYTES;
use crate::session::PaneId;
use crate::settings_rules::{Request, RuleStat, Snapshot, LOG_SHOWN};
use crate::settings_ui::{self, Category};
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

    /// "Create rule from this block": the Rules page with a form prefilled from the block (and
    /// the pane's selected text), tested against it at once. Nothing is saved yet.
    pub(crate) fn create_rule_from_block(&mut self, target: menu::BlockRef) -> Task<Message> {
        let Some(block) = self.rule_block_info(target.pane, target.block, true) else {
            self.show_toast(tr("This command block is no longer available.").to_owned());
            return Task::none();
        };
        let selection = self
            .pane_by_id(target.pane)
            .and_then(|pane| pane.session.copy_text(true));
        let list = &self.settings.rules.list;
        let (form, field) = Form::from_block(&block, selection.as_deref(), |name| {
            list.iter().any(|spec| same_name(&spec.name, name))
        });
        self.open_settings();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.rules.new_from_block(form, block, &self.settings);
        }
        let page = self.settings_message(settings_ui::Message::Select(Category::Rules));
        let field = iced::widget::Id::from(field);
        let focus = iced::widget::operation::focus(field.clone()).chain(Task::done(
            Message::Settings(settings_ui::Message::FieldFocused(field)),
        ));
        Task::batch([page, focus])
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
        assert!(page(&app).editor.is_none(), "closed once applied");
        assert!(!app.rules.engine.is_empty());
        // Clearing the log empties the page and the memory.
        let _ = app.settings_message(UiMessage::Rules(Msg::ClearLog));
        let _ = app.settings_message(UiMessage::Rules(Msg::ClearLogConfirm));
        assert!(page(&app).data.log.is_empty());
        assert!(app.rules.runtime.log.is_empty());
    }

    #[test]
    fn a_rule_from_a_block_opens_the_page_prefilled_and_tested_without_acting() {
        use crate::blocks::tests::{command_output, feed_session};
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        let pane = app.focused().id;
        let session = &app.focused().session;
        feed_session(
            session,
            &command_output("make all", "error: disk full\r\n", 2),
        );
        feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        let block = app.focused().palette_block().expect("a finished block");
        let _ = app.block_action(menu::BlockOp::CreateRule, menu::BlockRef { pane, block });
        let page = page(&app);
        assert_eq!(
            app.settings_dialog.as_ref().unwrap().category,
            Category::Rules
        );
        let editor = page.editor.as_ref().expect("the form");
        assert_eq!(editor.original, None);
        assert_eq!(editor.form.name, "When “make” fails");
        assert_eq!(editor.form.exit, "!=0");
        let dry = editor.dry.as_ref().expect("tested at once");
        assert!(dry.fires, "{dry:?}");
        assert_eq!(page.block.as_ref().unwrap().command, "make all");
        // Nothing happened: no rule yet, nothing logged or counted.
        assert!(app.settings.rules.list.is_empty());
        assert!(app.rules.runtime.log.is_empty());
        assert!(app.rules.log_file.entries().next().is_none());
        // Saved, it is a rule like any other.
        let _ = app.settings_message(UiMessage::Rules(Msg::Save));
        assert_eq!(app.settings.rules.list.len(), 1);
        assert_eq!(app.settings.rules.list[0].trigger, "command_end");
        // A block that is gone says so.
        let _ = app.block_action(
            menu::BlockOp::CreateRule,
            menu::BlockRef {
                pane,
                block: block + 1000,
            },
        );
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

    #[test]
    fn the_page_resumes_only_what_is_paused() {
        let mut app = app();
        app.settings.rules.automatic.enabled = true;
        open_rules(&mut app);
        assert!(app.automatic_active());
        assert!(!app.rules.runtime.paused);
        let _ = app.rules_request(Request::SetPaused(false));
        assert!(!app.rules.runtime.paused, "not paused: nothing to resume");
        let _ = app.rules_request(Request::SetPaused(true));
        assert!(app.rules.runtime.paused);
        let _ = app.rules_request(Request::SetPaused(true));
        assert!(app.rules.runtime.paused, "a second pause does not resume");
        let _ = app.settings_message(UiMessage::Rules(Msg::Resume));
        assert!(!app.rules.runtime.paused);
    }
}
