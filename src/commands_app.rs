// SPDX-License-Identifier: GPL-3.0-or-later
//! Running a command: the one path that shortcuts, the palette, the menus, plugins, Lua, the AI
//! and scripts all take.
//!
//! * [`Facts`] are what the focused pane and the window are now; [`Facts::context`] turns them
//!   into the `patina_when` context the `when` expressions of the commands read (the keys are
//!   listed in [`KEYS`] and in `docs/commands.md`). The key handling builds them from the app,
//!   the palette from its snapshot.
//! * [`ModulesApp`] says which modules are on. It is a placeholder that says "all on" until the
//!   module registry of 3.0 lands; a module that is off hides its commands and refuses to run them.
//! * `App::run_command` is `Registry::authorize` followed by the handler of the command; the
//!   rights come from [`CommandRights`] (see there for the one place to swap).

use std::collections::{BTreeMap, BTreeSet};

use iced::Task;
use patina_commands::{Args, Caller, Executor, Lookup, Outcome, RightCheck, RunError};
use patina_ids::{CommandId, Right};
use patina_when::{Context, Value};

use crate::commands_table;
use crate::keymap::{event_chord, Action, Keymap};
use crate::{menu, App, Message};

/// The context keys the `when` expressions of the commands and the `palette` expressions of the
/// table may read. A test holds the table to this list.
pub const KEYS: &[&str] = &[
    "pane.kind",
    "pane.is_ssh",
    "pane.host",
    "focus",
    "selection",
    "os",
    "key.bare",
    "pane.alt_screen",
    "pane.prompt_marks",
    "pane.failed_blocks",
    "pane.recordable",
    "pane.password_prompt",
    "pane.bookmarks",
    "pane.zoomed",
    "pane.viewer",
    "pane.shared_connection",
    "pane.host_docs",
    "pane.watchable",
    "pane.watching",
    "pane.editor_history",
    "pane.block",
    "pane.block_table",
    "pane.block_rerun",
    "tabs.several",
    "panes.several",
    "panes.maximised",
    "windows.several",
    "bars",
    "closed.any",
    "automatic",
    "tmux.can_connect",
    "tmux.can_reconnect",
    "tmux.attached",
    "broadcast.on",
    "pane.broadcast_member",
    "broadcast.grouped",
    "broadcast.result",
    "tunnels.any",
    "workspace.active",
    "tab.hosts_copy",
    "tab.hosts_any",
    "tab.hosts_stopped",
    "tab.hosts_running",
    "tab.has_right",
    "setting.copy_markdown",
    "setting.copy_whole_block",
];

/// The keys that hold text; every other key is a yes or no.
const TEXT_KEYS: &[&str] = &["pane.kind", "pane.host", "focus", "os"];

/// What the focused pane and the window are now, as the `when` expressions see it.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    on: BTreeSet<&'static str>,
    text: BTreeMap<&'static str, String>,
}

impl Facts {
    /// A terminal pane in the terminal focus, everything else off.
    pub fn new() -> Facts {
        let mut facts = Facts::default();
        facts.text("pane.kind", "terminal");
        facts.text("focus", "terminal");
        facts
    }

    /// Sets a yes/no key.
    pub fn set(&mut self, key: &'static str, on: bool) -> &mut Facts {
        debug_assert!(KEYS.contains(&key) && !TEXT_KEYS.contains(&key), "{key}");
        if on {
            self.on.insert(key);
        } else {
            self.on.remove(key);
        }
        self
    }

    /// Sets a text key.
    pub fn text(&mut self, key: &'static str, value: &str) -> &mut Facts {
        debug_assert!(TEXT_KEYS.contains(&key), "{key}");
        self.text.insert(key, value.chars().take(256).collect());
        self
    }

    /// The context: every key is set (yes/no keys false unless on), and `module.<id>.enabled`
    /// for the modules that exist.
    pub fn context(&self, modules: &ModulesApp) -> Context {
        let mut ctx = Context::default();
        for key in KEYS {
            if TEXT_KEYS.contains(key) {
                let value = self.text.get(key).cloned().unwrap_or_default();
                ctx.set(key, Value::Text(value));
            } else {
                ctx.set(key, Value::Bool(self.on.contains(key)));
            }
        }
        ctx.set("os", Value::Text(std::env::consts::OS.to_owned()));
        modules.fill(&mut ctx);
        ctx
    }
}

/// The built-in modules of 3.0 (the features of 2.x that can be switched off). Their commands
/// are owned by the module of the same name.
pub const MODULES: &[&str] = &[
    "ai",
    "files",
    "case",
    "secrets",
    "checks",
    "soc",
    "relay",
    "broadcast",
    "agents",
    "tunnels",
    "blocks",
    "filler",
    "presentation",
    "clipboard",
];

/// Which modules are on. A placeholder: everything is on, until the module agent's registry
/// replaces it (it needs only `is_enabled`, `fill` and `apply`).
#[derive(Clone, Debug, Default)]
pub struct ModulesApp {
    off: BTreeSet<String>,
}

impl ModulesApp {
    pub fn all_on() -> ModulesApp {
        ModulesApp::default()
    }

    pub fn is_enabled(&self, module: &str) -> bool {
        !self.off.contains(module)
    }

    /// Switches a module on or off (a test, later the module page).
    #[cfg(test)]
    pub fn set_enabled(&mut self, module: &str, on: bool) {
        if on {
            self.off.remove(module);
        } else {
            self.off.insert(module.to_owned());
        }
    }

    /// `module.<id>.enabled` for every module and every plugin that has commands.
    fn fill(&self, ctx: &mut Context) {
        for module in MODULES {
            ctx.set(
                &format!("module.{module}.enabled"),
                Value::Bool(self.is_enabled(module)),
            );
        }
    }

    /// Switches the commands of the modules in the registry on or off.
    pub fn apply(&self, keymap: &mut Keymap) {
        for module in MODULES {
            keymap.set_owner_enabled(module, self.is_enabled(module));
        }
    }
}

/// The rights of the callers of a command. Until the rights service (`RightsApp`) lands only the
/// user may run commands: a plugin, Lua, the AI or a script is refused whatever right the command
/// names. This is the one place to swap: `App::command_rights` hands out the checker.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommandRights;

impl RightCheck for CommandRights {
    fn allowed(&self, caller: &Caller, _right: &Right) -> bool {
        caller.is_user()
    }
}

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
            .filter(|launch| launch.connect == crate::hosts::Connect::Ssh);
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
            );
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
            .filter(|launch| launch.connect == crate::hosts::Connect::Ssh)
            .map(|launch| crate::hosts::printable(&launch.title()))
    }

    /// The context for the commands of the focused pane.
    pub(crate) fn command_context(&self, bare: bool) -> Context {
        self.command_facts(bare).context(&self.modules)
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
        self.keymap
            .registry()
            .authorize(id, args, &ctx, caller, rights)?;
        Ok(self.run_handler(id.as_str()))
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
            Err(error) => {
                log::debug!("{error}");
                Task::none()
            }
        }
    }

    /// Runs the command a key press gave (with the arguments of its binding), for the user.
    pub(crate) fn run_key_command(&mut self, id: &CommandId, args: &Args) -> Task<Message> {
        let rights = self.command_rights();
        match self.run_command_with(id, args, &Caller::User, &rights) {
            Ok(task) => task,
            Err(error) => {
                log::debug!("{error}");
                Task::none()
            }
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
    fn run_handler(&mut self, id: &str) -> Task<Message> {
        if let Some(action) = Action::from_id(id) {
            return self.run_action_handler(action);
        }
        if let Some(payload) = commands_table::fixed(id) {
            return self.run_palette_command(payload);
        }
        if let Some((plugin, command)) = id
            .strip_prefix(crate::keymap::PLUGIN_PREFIX)
            .and_then(|rest| rest.split_once('.'))
        {
            return self.run_plugin_command(plugin, command);
        }
        let pane = self.focused().id;
        match id {
            "ai.ask" => self.menu_message(menu::Message::AskAi(pane)),
            "ai.level" => self.menu_message(menu::Message::AiLevel(pane)),
            "links.open" => self.menu_message(menu::Message::OpenLink(pane)),
            "links.copy" => self.menu_message(menu::Message::CopyLink(pane)),
            "vpn.pane" => self.menu_message(menu::Message::Vpn(pane)),
            "plugins.commands" => self.menu_message(menu::Message::PluginCommands),
            _ => {
                log::warn!("command {id} has no handler");
                Task::none()
            }
        }
    }
}

/// Plugins, Lua, the AI and scripts run commands here. The task a handler returns is kept in
/// `App::command_tasks` for `update` to hand to iced.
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
    use crate::session::Shell;
    use patina_ids::PluginId;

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
        app.modules.set_enabled("ai", false);
        app.modules.apply(&mut app.keymap);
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
        app.modules.set_enabled("ai", true);
        app.modules.apply(&mut app.keymap);
        let ctx = app.command_context(false);
        assert!(visible(&app, &ctx).iter().any(|shown| shown == "ai.toggle"));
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
