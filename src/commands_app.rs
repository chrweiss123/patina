// SPDX-License-Identifier: GPL-3.0-or-later
//! Running a command: the one path that shortcuts, the palette, the menus, plugins, Lua, the AI
//! and scripts all take.
//!
//! * `commands_facts.rs` holds the pure parts: the `Facts` (what the focused pane and the window
//!   are now, as the `when` expressions read them) and the module switches.
//!   The key handling builds the facts from the app, the palette from its snapshot.
//! * `App::run_command` is `Registry::authorize` followed by the handler of the command; the
//!   rights come from [`CommandRights`] (the rights engine, see `command_rights.rs`).

use iced::Task;
use patina_commands::{Args, Caller, Executor, Lookup, Outcome, RightCheck, RunError};
use patina_ids::{CommandId, Right};
use patina_when::Context;

use crate::command_rights::CommandRights;
use crate::commands_facts::Facts;
use crate::commands_table;
use crate::i18n::{fill, tr};
use crate::keymap::{event_chord, Action};
use crate::{menu, App, Message};

impl App {
    /// The rights check for command callers (see [`CommandRights`]).
    pub(crate) fn command_rights(&self) -> CommandRights {
        CommandRights
    }

    /// What the focused pane and the window are now. `bare`: the key being looked up has
    /// neither Ctrl nor Alt.
    pub(crate) fn command_facts(&self, bare: bool) -> Facts {
        use alacritty_terminal::term::TermMode;
        let pane = self.focused();
        let tab = self.tab();
        let mut facts = Facts::new();
        let ssh = pane
            .launch
            .as_ref()
            .filter(|launch| launch.connect.is_ssh());
        facts
            .set("pane.is_ssh", ssh.is_some())
            .set("key.bare", bare)
            .set(
                "pane.alt_screen",
                pane.session.mode().contains(TermMode::ALT_SCREEN),
            )
            .set("pane.prompt_marks", pane.session.can_jump_prompts())
            .set("pane.failed_blocks", pane.session.has_failed_blocks())
            .set("pane.recordable", Self::pane_recordable(pane))
            .set("pane.password_prompt", self.password_shortcut_applies())
            .set("pane.bookmarks", self.focused_has_bookmarks())
            .set("selection", pane.session.has_copyable_selection())
            .set("tabs.several", self.w.tabs.len() > 1)
            .set("panes.several", tab.panes.len() > 1)
            .set("panes.maximised", tab.panes.maximized().is_some())
            .set("bars", self.bars_present())
            .set("closed.any", !self.closed.is_empty())
            .set("automatic", self.automatic_active())
            .set("broadcast.on", self.tab().ring().is_some())
            .set("pane.broadcast_member", self.focused().ring.is_some())
            .set(
                "pane.shared_connection",
                self.palette_shared_connection().is_some(),
            )
            .set("tunnels.any", self.tunnel_menu_entry(pane.id).is_some())
            .set("broadcast.grouped", tab.group.is_some())
            .set("broadcast.result", self.compare.has_result_for(tab.ring()))
            .set(
                "setting.copy_whole_block",
                self.settings.extras.copy_without_prompt,
            );
        // The block the block commands act on (the palette's rule). Whether its output reads as
        // a table is left to the command: parsing it here would cost every shortcut.
        if let Some(block) = pane.palette_block() {
            facts
                .set("pane.block", true)
                .set("pane.block_table", true)
                .set("pane.block_rerun", pane.rerun_command(block).is_ok());
        }
        if self.previews.contains_key(&pane.id) {
            facts.text("pane.kind", "preview");
        }
        if let Some(host) = self.command_ssh_host() {
            facts.text("pane.host", &host);
        }
        if self.settings_dialog.is_some() {
            facts.text("focus", "settings");
        } else if self.open_field().is_some() {
            facts.text("focus", "input");
        }
        facts
    }

    /// The host the focused pane runs ssh to, for the `pane.host` fact.
    pub(crate) fn command_ssh_host(&self) -> Option<String> {
        self.focused()
            .launch
            .as_ref()
            .filter(|launch| launch.connect.is_ssh())
            .map(|launch| crate::hosts::printable(&launch.title()))
    }

    /// The context for the commands of the focused pane.
    pub(crate) fn command_context(&self, bare: bool) -> Context {
        self.command_facts(bare).context(&self.modules.set())
    }

    /// What a key press runs: the Menu key and the Help key always, any other key what the
    /// keymap gives it here. The context is built only for a chord some binding has, so typing
    /// costs nothing.
    pub(crate) fn key_command(
        &self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        text: Option<&str>,
    ) -> Option<(CommandId, Args)> {
        use iced::keyboard::key::Named;
        if matches!(key, iced::keyboard::Key::Named(Named::ContextMenu)) {
            return Some((Action::ContextMenu.command(), Args::new()));
        }
        // Ctrl+Shift+? arrives as the Help key (see `keyhelp::is_help_chord`).
        if matches!(key, iced::keyboard::Key::Named(Named::Help)) {
            return Some((Action::ShowShortcuts.command(), Args::new()));
        }
        let chord = event_chord(key, modifiers, text)?;
        if !self.keymap.is_bound(&chord) {
            return None;
        }
        let ctx = self.command_context(!modifiers.control() && !modifiers.alt());
        match self.keymap.lookup_event(key, modifiers, text, &ctx) {
            Lookup::Run(id, args) => Some((id, args)),
            Lookup::None | Lookup::Ambiguous(_) => None,
        }
    }

    /// The panic button of the AI agent (`ai.panic`): a key bound to it acts at once, whatever
    /// has the keyboard (a dialog, a card, a text field), and never reaches a shell.
    pub(crate) fn panic_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        text: Option<&str>,
    ) -> Option<iced::Task<crate::Message>> {
        let (id, _) = self.key_command(key, modifiers, text)?;
        (id.as_str() == "ai.panic").then(|| self.run_user_command("ai.panic"))
    }

    /// The typed action of a key press, for the 65 commands that have one.
    pub(crate) fn key_action(
        &self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        text: Option<&str>,
    ) -> Option<Action> {
        let (id, _) = self.key_command(key, modifiers, text)?;
        Action::from_id(id.as_str())
    }

    /// Whether a held key repeats its command.
    pub(crate) fn command_repeats(&self, id: &CommandId) -> bool {
        self.keymap
            .registry()
            .get(id)
            .is_some_and(|command| command.repeats)
    }

    /// Whether the shortcut of `action` takes its key now (its `when` holds in the context of
    /// the focused pane); a key that does not apply reaches the program as usual.
    pub(crate) fn shortcut_applies(&self, action: Action) -> bool {
        self.keymap
            .registry()
            .resolve(&action.command(), &self.command_context(false))
            .is_ok()
    }

    /// Runs a command for a caller: known, its module on, the caller holds its right, it applies
    /// here and the arguments fit; then its handler. The tasks the handler asks for are returned.
    pub(crate) fn run_command_with(
        &mut self,
        id: &CommandId,
        args: &Args,
        caller: &Caller,
        rights: &dyn RightCheck,
    ) -> Result<Task<Message>, RunError> {
        let ctx = self.command_context(false);
        let registry = self.keymap.registry();
        registry.authorize(id, args, &ctx, caller, rights)?;
        if !caller.is_user() && USER_ONLY.contains(&id.as_str()) {
            let right = registry.get(id).and_then(|c| c.right.clone());
            return Err(RunError::Denied(
                id.clone(),
                right.unwrap_or_else(|| Right("commands.invoke".to_owned())),
            ));
        }
        // The registry asks only the other callers; the policy wins over the user as well.
        if let (true, Some(right)) = (
            caller.is_user() && !OPEN_TO_THE_USER.contains(&id.as_str()),
            registry.get(id).and_then(|c| c.right.as_ref()),
        ) {
            if !rights.allowed(caller, right) {
                return Err(RunError::Denied(id.clone(), right.clone()));
            }
        }
        Ok(self.run_handler(id.as_str(), args, caller.is_user()))
    }

    /// What the user sees when a command does not run: only a refusal by the policy says
    /// something (every other refusal is a key or entry that does not apply here).
    fn user_refusal(&mut self, error: &RunError) -> Task<Message> {
        log::debug!("{error}");
        if let RunError::Denied(id, _) = error {
            let title = self.keymap.title_of(id.as_str());
            let text = fill(
                tr("The system policy does not allow “{title}”."),
                &[("title", &title)],
            );
            self.show_toast(text);
        }
        Task::none()
    }

    /// Runs a command for the user (a menu, the palette, a shortcut): a refusal is only logged,
    /// the user sees nothing happen as when a key does not apply.
    pub(crate) fn run_user_command(&mut self, id: &str) -> Task<Message> {
        let rights = self.command_rights();
        match self.run_command_with(
            &CommandId(id.to_owned()),
            &Args::new(),
            &Caller::User,
            &rights,
        ) {
            Ok(task) => task,
            Err(error) => self.user_refusal(&error),
        }
    }

    /// Runs the command a key press gave (with the arguments of its binding), for the user.
    pub(crate) fn run_key_command(&mut self, id: &CommandId, args: &Args) -> Task<Message> {
        let rights = self.command_rights();
        match self.run_command_with(id, args, &Caller::User, &rights) {
            Ok(task) => task,
            Err(error) => self.user_refusal(&error),
        }
    }

    /// Carries out an app action, from a shortcut or the context menu.
    pub(crate) fn run_action(&mut self, action: Action) -> Task<Message> {
        self.run_user_command(action.id())
    }

    /// The tasks that commands run through [`Executor`] asked for; `update` hands them to iced.
    pub(crate) fn take_command_tasks(&mut self) -> Task<Message> {
        Task::batch(std::mem::take(&mut self.command_tasks))
    }

    /// The handler of an authorized command: the existing code of its feature.
    fn run_handler(&mut self, id: &str, args: &Args, by_user: bool) -> Task<Message> {
        self.handler(id, args, by_user).unwrap_or_else(|| {
            log::warn!("command {id} has no handler");
            Task::none()
        })
    }

    /// Opens a pane to the host `text` names: an entry of the inventory (by its key or its
    /// name), or an address typed as in the quick connect (`user@host`, `ssh://host:port`, ...)
    /// that passes the same checks. Anything else is refused with a toast; nothing runs through
    /// a shell.
    pub(crate) fn connect_named_host(&mut self, text: &str) -> Task<Message> {
        let (rows, keys) = self.inventory.rows(true, true);
        let text = text.trim();
        let known = keys
            .iter()
            .position(|k| k.as_str() == text)
            .or_else(|| rows.iter().position(|r| r.name == text))
            .or_else(|| rows.iter().position(|r| r.name.eq_ignore_ascii_case(text)));
        let host = known
            .and_then(|i| rows.get(i).cloned())
            .or_else(|| crate::picker::typed_host(text, &rows));
        match host {
            Some(host) => self.open_hosts(host.name.clone(), vec![host], None),
            None => {
                self.show_toast(tr("This is not a host Patina can connect to.").to_owned());
                Task::none()
            }
        }
    }

    /// Runs the handler of `id`; `None` when no code answers to that id.
    fn handler(&mut self, id: &str, args: &Args, by_user: bool) -> Option<Task<Message>> {
        if let Some(name) = id.strip_prefix("preview.") {
            return Some(match name {
                "selection" => self.preview_selection(self.focused().id),
                _ => self.preview_command(name, args.text("path")),
            });
        }
        // `hosts.connect` with a host: the one plugins (API 7.1) and keys can give it.
        if id == "hosts.connect" {
            if let Some(text) = args.text("host") {
                return Some(self.connect_named_host(text));
            }
        }
        if let Some(action) = Action::from_id(id) {
            return Some(self.run_action_handler(action));
        }
        if let Some(payload) = commands_table::fixed(id) {
            return Some(self.run_palette_command(payload));
        }
        if let Some((plugin, command)) = id
            .strip_prefix(crate::keymap::PLUGIN_PREFIX)
            .and_then(|rest| rest.split_once('.'))
        {
            let args = args
                .iter()
                .map(|(name, value)| (name.to_owned(), arg_text(value)))
                .collect();
            return Some(self.run_plugin_command_as(plugin, command, args, by_user));
        }
        if let Some(task) = self.run_module_command(id) {
            return Some(task);
        }
        let pane = self.focused().id;
        Some(match id {
            "ai.ask" => self.menu_message(menu::Message::AskAi(pane)),
            "ai.level" => self.menu_message(menu::Message::AiLevel(pane)),
            "links.open" => self.menu_message(menu::Message::OpenLink(pane)),
            "links.copy" => self.menu_message(menu::Message::CopyLink(pane)),
            "plugins.commands" => self.menu_message(menu::Message::PluginCommands),
            "search.selection" => self.menu_message(menu::Message::SearchSelection(pane)),
            "hosts.note" => self.menu_message(menu::Message::HostNote(pane)),
            _ => return None,
        })
    }
}

/// An argument as the text a plugin's `on-command` gets.
fn arg_text(value: &patina_commands::ArgValue) -> String {
    use patina_commands::ArgValue;
    match value {
        ArgValue::Text(text) => text.clone(),
        ArgValue::Number(number) => number.to_string(),
        ArgValue::Bool(flag) => flag.to_string(),
        ArgValue::Host(key) => key.to_string(),
    }
}

/// Commands that only show or end things: the system policy never takes them from the user (the
/// emergency stop works whatever it says); other callers still need their right.
pub(crate) const OPEN_TO_THE_USER: &[&str] = &["relay.stop", "relay.panel", "ai.panic"];

/// Commands no plugin, script or AI runs, whatever it was granted: turning presentation mode off
/// would show on a shared screen what it hides.
pub(crate) const USER_ONLY: &[&str] = &["presentation.toggle", "ai.panic"];

/// Plugins, Lua, the AI and scripts run commands here. The task a handler returns is kept in
/// `App::command_tasks` for `update` to hand to iced.
/// Whether the system policy leaves the command open to the user: one it closes is not offered
/// (the palette hides it, as 2.x hid what the policy forbade).
pub(crate) fn policy_leaves_open(keymap: &crate::keymap::Keymap, id: &CommandId) -> bool {
    OPEN_TO_THE_USER.contains(&id.as_str())
        || keymap
            .registry()
            .get(id)
            .and_then(|command| command.right.as_ref())
            .is_none_or(crate::command_rights::user_may)
}

impl Executor for App {
    fn execute(
        &mut self,
        id: &CommandId,
        args: &Args,
        caller: Caller,
    ) -> Result<Outcome, RunError> {
        let rights = self.command_rights();
        let task = self.run_command_with(id, args, &caller, &rights)?;
        self.command_tasks.push(task);
        Ok(Outcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands_facts::MODULES;
    use crate::session::Shell;
    use patina_ids::{PluginId, Right};
    use patina_when::Value;

    fn app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    fn id(text: &str) -> CommandId {
        CommandId(text.to_owned())
    }

    fn plugin() -> Caller {
        Caller::Plugin(PluginId("demo".to_owned()))
    }

    #[test]
    fn a_plugin_runs_a_command_only_with_its_right() {
        let mut app = app();
        let tabs = app.w.tabs.len();
        // The stand-in lets only the user in: nothing of a plugin, the AI or a script runs.
        for caller in [
            plugin(),
            Caller::Ai,
            Caller::Script("x".into()),
            Caller::Remote,
        ] {
            let result = app.execute(&id("tab.new"), &Args::new(), caller);
            assert!(matches!(result, Err(RunError::Denied(..))), "{result:?}");
        }
        assert_eq!(app.w.tabs.len(), tabs, "nothing ran");
        // With a checker that grants "commands.invoke" only, the command that needs more is
        // refused and the plain one runs.
        let invoke = |_: &Caller, right: &Right| right.0 == "commands.invoke";
        let paste = app.run_command_with(&id("edit.paste"), &Args::new(), &plugin(), &invoke);
        assert!(matches!(paste, Err(RunError::Denied(_, ref right)) if right.0 == "pane.send"));
        let new_tab = app.run_command_with(&id("tab.new"), &Args::new(), &plugin(), &invoke);
        assert!(new_tab.is_ok());
        assert_eq!(app.w.tabs.len(), tabs + 1);
        // An unknown command is unknown to everybody.
        let unknown = app.run_command_with(&id("no.such"), &Args::new(), &plugin(), &invoke);
        assert!(matches!(unknown, Err(RunError::Unknown(_))));
    }

    #[test]
    fn the_user_runs_commands_through_the_same_door() {
        let mut app = app();
        let tabs = app.w.tabs.len();
        let _ = app.run_user_command("tab.new");
        assert_eq!(app.w.tabs.len(), tabs + 1);
        // The executor path of a command the stand-in allows for the user only.
        assert!(app
            .execute(&id("tab.new"), &Args::new(), Caller::User)
            .is_ok());
        assert_eq!(app.w.tabs.len(), tabs + 2);
        assert_eq!(app.command_tasks.len(), 1, "its task waits for update()");
        let _ = app.take_command_tasks();
        assert!(app.command_tasks.is_empty());
    }

    #[test]
    fn a_command_of_a_disabled_owner_is_not_visible_and_does_not_run() {
        let mut app = app();
        let ctx = app.command_context(false);
        let visible = |app: &App, ctx: &Context| -> Vec<String> {
            app.keymap
                .visible(ctx)
                .iter()
                .map(|command| command.id.as_str().to_owned())
                .collect()
        };
        assert!(visible(&app, &ctx).iter().any(|shown| shown == "ai.toggle"));
        let _ = app.switch_module("ai", false);
        let ctx = app.command_context(false);
        let shown = visible(&app, &ctx);
        assert!(
            !shown.iter().any(|shown| shown.starts_with("ai.")),
            "{shown:?}"
        );
        assert!(shown.iter().any(|shown| shown == "tab.new"));
        let result = app.run_command_with(
            &id("ai.toggle"),
            &Args::new(),
            &Caller::User,
            &CommandRights,
        );
        assert!(matches!(result, Err(RunError::Disabled(_))), "{result:?}");
        assert_eq!(ctx.get("module.ai.enabled"), Some(&Value::Bool(false)));
        // Not in the palette either, and its shortcut falls through.
        let entries = crate::palette_entries::build(&app.palette_snapshot());
        assert!(!entries.iter().any(|entry| entry.id.starts_with("cmd:ai.")));
        // On again: everything is back.
        let _ = app.switch_module("ai", true);
        let ctx = app.command_context(false);
        assert!(visible(&app, &ctx).iter().any(|shown| shown == "ai.toggle"));
    }

    #[test]
    fn a_pane_of_an_ssh_host_with_a_port_is_an_ssh_pane() {
        let mut app = app();
        app.focused_mut().launch = Some(crate::connection::Launch {
            extras: Default::default(),
            host: "web01".to_owned(),
            user: None,
            connect: crate::hosts::Connect::SshPort(2222),
        });
        let ctx = app.command_context(false);
        assert_eq!(ctx.get("pane.is_ssh"), Some(&Value::Bool(true)));
        assert!(app.command_ssh_host().is_some());
    }

    #[test]
    fn the_context_of_the_focused_pane_restricts_what_runs() {
        let mut app = app();
        // A local pane: the ssh-only commands neither show nor run.
        let ctx = app.command_context(false);
        assert_eq!(ctx.get("pane.is_ssh"), Some(&Value::Bool(false)));
        for command in ["tmux.connect", "tmux.reconnect", "ssh.shared.disconnect"] {
            let result =
                app.run_command_with(&id(command), &Args::new(), &Caller::User, &CommandRights);
            assert!(
                matches!(result, Err(RunError::NotApplicable(_))),
                "{command}: {result:?}"
            );
            assert!(!app
                .keymap
                .visible(&ctx)
                .iter()
                .any(|c| c.id.as_str() == command));
        }
        // With nothing selected "Compare selection" has nothing to do.
        let result = app.run_command_with(
            &id("edit.copy"),
            &Args::new(),
            &Caller::User,
            &CommandRights,
        );
        assert!(
            result.is_ok(),
            "copy runs without a selection (nothing is copied)"
        );
        // The keys that depend on the program: Ctrl+Shift+Alt+K only at a password prompt.
        let key = iced::keyboard::Key::Character("k".into());
        let mods = iced::keyboard::Modifiers::CTRL
            | iced::keyboard::Modifiers::SHIFT
            | iced::keyboard::Modifiers::ALT;
        assert!(app.key_command(&key, mods, None).is_none());
    }

    /// Opens the app in a state the commands may meet: several tabs, splits, a zoomed pane, the
    /// settings window.
    fn odd_app(state: usize) -> App {
        let mut app = app();
        match state {
            1 => {
                let _ = app.run_user_command("tab.new");
                let _ = app.run_user_command("pane.split.right");
                let _ = app.run_user_command("pane.split.down");
            }
            2 => {
                let _ = app.run_user_command("pane.split.right");
                let _ = app.run_user_command("pane.maximize");
            }
            3 => app.open_settings(),
            _ => {}
        }
        app
    }

    #[test]
    fn every_command_of_the_registry_has_a_handler_and_none_panics_in_any_state() {
        let ids: Vec<CommandId> = app().keymap.ids().to_vec();
        assert!(ids.len() > 100);
        let mut failed = Vec::new();
        // One app per state; the commands run one after the other, so each meets what the
        // earlier ones left (closed panes, open dialogs).
        for state in 0..4 {
            let mut app = odd_app(state);
            for id in &ids {
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = app.run_user_command(id.as_str());
                }));
                if ran.is_err() {
                    failed.push(format!("{id} panics in state {state}"));
                    app = odd_app(state);
                }
            }
        }
        let mut app = app();
        for id in ids.iter().filter(|id| !id.as_str().starts_with("plugin.")) {
            // Entries of the context menu that no palette or shortcut can reach (`when` is
            // `false`, like "Copy IOC") are commands for their name only.
            if app
                .keymap
                .registry()
                .get(id)
                .is_some_and(|c| c.when.source() == "false")
            {
                continue;
            }
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                app.handler(id.as_str(), &Args::new(), true).is_some()
            }));
            if !matches!(found, Ok(true)) {
                failed.push(format!(
                    "{id} has no handler (or panics): {}",
                    found.is_ok()
                ));
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn the_facts_hold_the_keys_the_table_reads() {
        let app = app();
        let ctx = app.command_context(true);
        for key in [
            "pane.is_ssh",
            "key.bare",
            "tabs.several",
            "broadcast.on",
            "pane.alt_screen",
        ] {
            assert!(ctx.get(key).is_some(), "{key}");
        }
        assert_eq!(ctx.get("key.bare"), Some(&Value::Bool(true)));
        assert_eq!(ctx.get("module.files.enabled"), Some(&Value::Bool(true)));
        // Every module of the table's owners is known to the module set.
        for row in commands_table::ROWS {
            if row.owner != "core" && !row.owner.starts_with("plugin.") {
                assert!(MODULES.contains(&row.owner), "{}: {}", row.id, row.owner);
            }
        }
    }
}
