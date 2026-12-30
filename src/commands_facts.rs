// SPDX-License-Identifier: GPL-3.0-or-later
//! The pure parts of running a command: what the focused pane and the window are now ([`Facts`],
//! the keys in [`KEYS`] and in `docs/commands.md`), which modules are on ([`ModulesApp`], a
//! placeholder that says "all on" until the module registry of 3.0 lands) and who may run what
//! ([`CommandRights`], the one place to swap for the rights engine). `commands_app.rs` wires them
//! to the app; the palette builds its `Facts` from its snapshot.

use std::collections::{BTreeMap, BTreeSet};

use patina_commands::{Caller, RightCheck};
use patina_ids::Right;
use patina_when::{Context, Value};

use crate::keymap::Keymap;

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
    "preview",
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
