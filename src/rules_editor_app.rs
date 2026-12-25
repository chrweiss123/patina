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
use crate::i18n::{fill, tr};
use crate::menu;
use crate::policy::Locked;
use crate::rule_form::{BlockInfo, Form};
use crate::rules::engine::MAX_SCAN_BYTES;
use crate::rules::{check, Origin, Spec, MAX_NAME_CHARS, MAX_RULES};
use crate::session::PaneId;
use crate::settings_rules::{Offered, Request, RuleStat, Snapshot, LOG_SHOWN};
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
            suggestions: self.rule_suggestions_offered(),
        }
    }

    /// The suggestions of running plugins with the right that are not accepted or dismissed
    /// (none while the policy forbids rules from plugins).
    fn rule_suggestions_offered(&self) -> Vec<Offered> {
        let mut out = Vec::new();
        for plugin in self.plugins.list.iter().filter(|p| p.may_suggest_rules()) {
            // A channel rule only for a channel the plugin may read now (a read revoked later
            // hides it).
            let readable = plugin.readable();
            for suggestion in &plugin.rule_suggestions {
                if self
                    .rules
                    .suggestions
                    .handled(plugin.name(), &suggestion.id)
                    || suggestion
                        .channel()
                        .is_some_and(|channel| !readable.contains(channel))
                {
                    continue;
                }
                out.push(Offered {
                    plugin: plugin.name().to_owned(),
                    title: plugin.title().to_owned(),
                    id: suggestion.id.clone(),
                    rule: suggestion.rule(),
                    description: suggestion.description().to_owned(),
                });
            }
        }
        out
    }

    /// Plugin `name` (titled `title`) answered the rules call: a notice for suggestions not
    /// told about yet in this run.
    pub(crate) fn rules_suggestions_changed(&mut self, name: &str, title: &str) {
        let fresh: Vec<String> = self
            .rule_suggestions_offered()
            .into_iter()
            .filter(|offered| offered.plugin == name)
            .map(|offered| format!("{}/{}", offered.plugin, offered.id))
            .filter(|key| !self.rules.noticed.contains(key))
            .collect();
        if !fresh.is_empty() {
            let count = fresh.len();
            self.rules.noticed.extend(fresh);
            let text = if count == 1 {
                fill(
                    tr("Plugin “{plugin}” suggests a rule. Review it in Settings → Rules."),
                    &[("plugin", title)],
                )
            } else {
                fill(
                    tr("Plugin “{plugin}” suggests {count} rules. Review them in Settings → Rules."),
                    &[("plugin", title), ("count", &count.to_string())],
                )
            };
            self.add_notice(text);
        }
        self.rules_page_refresh();
    }

    /// Accepts suggestion `id` of plugin `plugin` (`edited`: as the user changed it). Checked
    /// again here: the policy, the plugin and its right, the suggestion still offered. The rule
    /// keeps the plugin as its origin and never runs without asking.
    fn rule_suggestion_accept(
        &mut self,
        plugin: &str,
        id: &str,
        edited: Option<Spec>,
    ) -> Task<Message> {
        let offered = self
            .rule_suggestions_offered()
            .into_iter()
            .find(|offered| offered.plugin == plugin && offered.id == id);
        let Some(offered) = offered else {
            log::info!("rules: the suggestion {plugin}/{id} is no longer offered");
            return Task::none();
        };
        let mut settings = self.settings.clone();
        if settings.rules.list.len() >= MAX_RULES {
            return Task::none();
        }
        let mut rule = edited.unwrap_or(offered.rule);
        rule.origin = Origin::Plugin(plugin.to_owned());
        rule.automatic = false;
        let list = &settings.rules.list;
        rule.name = crate::cleantext::free_name(&rule.name, MAX_NAME_CHARS, |name| {
            list.iter().any(|spec| same_name(&spec.name, name))
        });
        if let Err(problem) = check::check(&rule) {
            self.show_toast(problem.message());
            return Task::none();
        }
        let name = rule.name.clone();
        settings.rules.list.push(rule);
        check::check_set(&mut settings.rules);
        let task = self.update_message(Message::settings_changed(settings));
        // Handled only once the rule is in the settings: a save skipped because rules.toml
        // changed on disk leaves the suggestion offered.
        let origin = Origin::Plugin(plugin.to_owned());
        if self
            .settings
            .rules
            .list
            .iter()
            .any(|spec| spec.name == name && spec.origin == origin)
        {
            self.rules.suggestions.add(plugin, id);
            log::info!("rules: the suggestion {plugin}/{id} was accepted");
        }
        task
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
            Request::Accept { plugin, id, rule } => {
                self.rule_suggestion_accept(&plugin, &id, rule.map(|rule| *rule))
            }
            Request::Dismiss { plugin, id } => {
                self.rules.suggestions.add(&plugin, &id);
                log::info!("rules: the suggestion {plugin}/{id} was dismissed");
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
        let shell =
            alacritty_terminal::tty::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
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

    const SUGGESTER: &str = "api = 2\nname = \"tips\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Tips.\"\nrights = [\"rule.suggest\"]\n";

    /// Records the calls; answers each one with no actions.
    #[derive(Default)]
    struct Calls(std::sync::Mutex<Vec<String>>);

    impl crate::plugin::Caller for Calls {
        fn call(
            &self,
            plugin: &str,
            input: Vec<u8>,
            _: std::time::Duration,
        ) -> Result<Vec<u8>, crate::plugin::CallError> {
            let request: serde_json::Value = serde_json::from_slice(&input).unwrap();
            self.0.lock().unwrap().push(format!(
                "{plugin}:{}",
                request["call"].as_str().unwrap_or("")
            ));
            Ok(br#"{"actions":[]}"#.to_vec())
        }
    }

    fn suggestion(id: &str, name: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": name,
            "description": "Puts df -h into the input line.",
            "trigger": "output",
            "pattern": "No space left on device",
            "action": "suggest",
            "command": "df -h"
        })
    }

    fn suggester(app: &mut App) {
        app.plugins = crate::plugin_app::Plugins::with(
            vec![crate::plugin::fixtures::installed_from(SUGGESTER)],
            std::sync::Arc::new(Calls::default()),
        );
    }

    fn answer(app: &mut App, rules: Vec<serde_json::Value>) {
        let answer = serde_json::json!({ "rules": rules });
        let _ = app.update(Message::Plugin(crate::plugin_app::Msg::Reply {
            plugin: "tips".to_owned(),
            load: app.plugins.generation,
            kind: crate::plugin_app::Kind::Rules,
            pane: None,
            result: Ok(answer.to_string().into_bytes()),
        }));
    }

    fn offered(app: &App) -> Vec<String> {
        page(app)
            .data
            .suggestions
            .iter()
            .map(|offered| offered.id.clone())
            .collect()
    }

    #[test]
    fn an_accept_that_cannot_go_in_changes_nothing() {
        let mut app = app();
        suggester(&mut app);
        open_rules(&mut app);
        answer(&mut app, vec![suggestion("disk", "Disk full")]);
        assert_eq!(offered(&app), ["disk"]);
        // A reviewed copy that is not a usable rule: a hint, nothing saved, still offered.
        let broken = Spec {
            name: "Disk full".into(),
            pattern: "No space".into(),
            action: "run".into(),
            command: "echo '{{host}}'".into(),
            ..Spec::default()
        };
        let _ = app.rules_request(Request::Accept {
            plugin: "tips".into(),
            id: "disk".into(),
            rule: Some(Box::new(broken)),
        });
        assert!(app.settings.rules.list.is_empty());
        let toast = app
            .w
            .toast
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default();
        assert!(toast.contains("{{host}}"), "{toast}");
        assert_eq!(offered(&app), ["disk"]);
        // A full list takes no more rules.
        app.settings.rules.list = (0..MAX_RULES).map(|i| rule(&format!("R{i}"))).collect();
        check::check_set(&mut app.settings.rules);
        let _ = app.rules_request(Request::Accept {
            plugin: "tips".into(),
            id: "disk".into(),
            rule: None,
        });
        assert_eq!(app.settings.rules.list.len(), MAX_RULES);
        assert_eq!(offered(&app), ["disk"]);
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

    #[test]
    fn suggestions_are_offered_until_accepted_or_dismissed() {
        let mut app = app();
        suggester(&mut app);
        open_rules(&mut app);
        answer(
            &mut app,
            vec![
                suggestion("disk", "Disk full"),
                suggestion("tmp", "Temp full"),
                serde_json::json!({"id": "auto", "name": "Auto", "automatic": true}),
            ],
        );
        assert_eq!(offered(&app), ["disk", "tmp"]);
        assert_eq!(
            app.notices
                .iter()
                .filter(|notice| notice.contains("suggests 2 rules"))
                .count(),
            1
        );
        // The same answer again tells nothing new.
        let notices = app.notices.len();
        answer(&mut app, vec![suggestion("disk", "Disk full")]);
        answer(
            &mut app,
            vec![
                suggestion("disk", "Disk full"),
                suggestion("tmp", "Temp full"),
            ],
        );
        assert_eq!(app.notices.len(), notices);
        // A user rule of the same name: the accepted one gets a free name.
        app.settings.rules.list = vec![rule("Disk full")];
        check::check_set(&mut app.settings.rules);
        let accept = Msg::Accept("tips".into(), "disk".into());
        let _ = app.settings_message(UiMessage::Rules(accept));
        let accepted = app.settings.rules.list.last().unwrap();
        assert_eq!(accepted.name, "Disk full 2");
        assert_eq!(accepted.origin, Origin::Plugin("tips".into()));
        assert!(!accepted.automatic && accepted.enabled && accepted.problem.is_none());
        assert_eq!(offered(&app), ["tmp"]);
        // Reviewed: the user's changes go in, automatic stays off.
        let _ = app.settings_message(UiMessage::Rules(Msg::Review("tips".into(), "tmp".into())));
        let editor = page(&app).editor.as_ref().expect("the form");
        assert_eq!(editor.suggestion, Some(("tips".into(), "tmp".into())));
        for message in [
            Msg::Name("Tmp is full".into()),
            Msg::Action(ActionKind::Run),
            Msg::AllowAutomatic(true),
            Msg::Save,
        ] {
            let _ = app.settings_message(UiMessage::Rules(message));
        }
        let reviewed = app.settings.rules.list.last().unwrap();
        assert_eq!(reviewed.name, "Tmp is full");
        assert_eq!(reviewed.action, "run");
        assert_eq!(reviewed.origin, Origin::Plugin("tips".into()));
        assert!(!reviewed.automatic);
        assert!(offered(&app).is_empty());
        // Accepted ones are not offered again, also after a new answer.
        answer(
            &mut app,
            vec![
                suggestion("disk", "Disk full"),
                suggestion("tmp", "Temp full"),
                suggestion("home", "Home full"),
            ],
        );
        assert_eq!(offered(&app), ["home"]);
        let _ = app.settings_message(UiMessage::Rules(Msg::Dismiss("tips".into(), "home".into())));
        assert!(offered(&app).is_empty());
        assert!(app.rules.suggestions.handled("tips", "home"));
        assert_eq!(app.settings.rules.list.len(), 3, "dismissing adds nothing");
        // A forged accept of something never offered does nothing.
        let _ = app.rules_request(Request::Accept {
            plugin: "tips".into(),
            id: "never".into(),
            rule: None,
        });
        assert_eq!(app.settings.rules.list.len(), 3);
    }

    #[test]
    fn suggestions_need_the_right_and_the_policy() {
        let mut app = app();
        suggester(&mut app);
        open_rules(&mut app);
        // A channel rule only for a channel the plugin publishes or may read.
        let channel = serde_json::json!({
            "id": "alarm",
            "name": "Alarm",
            "trigger": "channel",
            "channel": "feed.alarms",
            "action": "notice",
            "message": "New alarm"
        });
        answer(&mut app, vec![suggestion("disk", "Disk full"), channel]);
        assert_eq!(offered(&app), ["disk"]);
        // The right taken back: gone.
        let _ = app.plugin_set_right("tips", crate::plugin::Right::RuleSuggest, false);
        assert!(offered(&app).is_empty());
        answer(&mut app, vec![suggestion("disk", "Disk full")]);
        assert!(
            offered(&app).is_empty(),
            "an answer without the right is refused"
        );
        let _ = app.plugin_set_right("tips", crate::plugin::Right::RuleSuggest, true);
        answer(&mut app, vec![suggestion("disk", "Disk full")]);
        assert_eq!(offered(&app), ["disk"]);
        // A policy against rules from plugins: nothing offered, nothing accepted.
        crate::policy::set_policy_for_test(crate::policy::Policy {
            plugin_rules: false,
            ..crate::policy::Policy::unrestricted()
        });
        app.rules_page_refresh();
        assert!(offered(&app).is_empty());
        let _ = app.rules_request(Request::Accept {
            plugin: "tips".into(),
            id: "disk".into(),
            rule: None,
        });
        assert!(app.settings.rules.list.is_empty());
        // Neither after loading nor when the right is switched on is the plugin asked.
        assert!(!app.plugins.list[0].may_suggest_rules());
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    }

    #[test]
    fn channel_suggestions_need_a_channel_the_plugin_may_read() {
        const READING: &str = "api = 2\nname = \"tips\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Tips.\"\nrights = [\"rule.suggest\", \"channel.read\"]\nreads = [\"feed.alarms\"]\n";
        let channel = serde_json::json!({
            "id": "alarm",
            "name": "Alarm",
            "trigger": "channel",
            "channel": "feed.alarms",
            "action": "notice",
            "message": "New alarm"
        });
        // Declared in the manifest, but the user did not approve the read: dropped.
        let mut refused = app();
        let mut installed = crate::plugin::fixtures::installed_from(READING);
        installed.grants.reads.clear();
        refused.plugins = crate::plugin_app::Plugins::with(
            vec![installed],
            std::sync::Arc::new(Calls::default()),
        );
        open_rules(&mut refused);
        answer(&mut refused, vec![channel.clone()]);
        assert!(offered(&refused).is_empty());
        // Approved: offered. The policy then denies reading: hidden, and no accept goes in.
        let mut approved = app();
        approved.plugins = crate::plugin_app::Plugins::with(
            vec![crate::plugin::fixtures::installed_from(READING)],
            std::sync::Arc::new(Calls::default()),
        );
        open_rules(&mut approved);
        answer(&mut approved, vec![channel]);
        assert_eq!(offered(&approved), ["alarm"]);
        crate::policy::set_policy_for_test(crate::policy::Policy {
            denied_rights: [crate::plugin::Right::ChannelRead].into_iter().collect(),
            ..crate::policy::Policy::unrestricted()
        });
        approved.rules_page_refresh();
        assert!(offered(&approved).is_empty());
        let _ = approved.rules_request(Request::Accept {
            plugin: "tips".into(),
            id: "alarm".into(),
            rule: None,
        });
        assert!(approved.settings.rules.list.is_empty());
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    }

    #[test]
    fn an_accept_whose_save_was_skipped_stays_offered() {
        let dir = crate::test_dir::TempDir::sub("rule-accept-skipped");
        let mut app = crate::test_env::app_with_config(dir.path());
        suggester(&mut app);
        open_rules(&mut app);
        answer(&mut app, vec![suggestion("disk", "Disk full")]);
        assert_eq!(offered(&app), ["disk"]);
        // rules.toml is written by hand before the accept saves.
        let path = crate::rules::file::path_beside(&dir.path().join("patina").join("config.toml"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "[[rule]]\nname = \"Hand\"\npattern = \"x\"\nmessage = \"Look\"\n",
        )
        .unwrap();
        let accept = Msg::Accept("tips".into(), "disk".into());
        let _ = app.settings_message(UiMessage::Rules(accept.clone()));
        let names: Vec<&str> = app
            .settings
            .rules
            .list
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["Hand"], "read again, the save skipped");
        assert!(!app.rules.suggestions.handled("tips", "disk"));
        assert_eq!(offered(&app), ["disk"]);
        // Accepted again, it goes in.
        let _ = app.settings_message(UiMessage::Rules(accept));
        assert!(app
            .settings
            .rules
            .list
            .iter()
            .any(|s| s.name == "Disk full"));
        assert!(app.rules.suggestions.handled("tips", "disk"));
    }
}
