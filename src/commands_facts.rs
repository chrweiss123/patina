// SPDX-License-Identifier: GPL-3.0-or-later
//! The pure parts of running a command: what the focused pane and the window are now ([`Facts`],
//! the keys in [`KEYS`] and in `docs/commands.md`) and which modules are on ([`ModuleSet`], the
//! copy of what `modules::ModulesApp` holds). `commands_app.rs` wires them to the app; the palette
//! builds its `Facts` from its snapshot. Who may run what is `command_rights.rs`.

use std::collections::{BTreeMap, BTreeSet};

use patina_when::{Context, Value};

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
    pub fn context(&self, modules: &ModuleSet) -> Context {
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
/// are owned by the module of the same name. `preview` (file preview, new in 3.0) joins when it
/// exists.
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

/// Which modules are on, as the context keys, the palette and the key lookup need to know. The
/// state lives in `modules::ModulesApp` (the registry); this is the cheap copy it hands out.
/// Built-in modules not listed as off are on; other modules (plugins) only count when listed on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleSet {
    off: BTreeSet<String>,
    extra_on: BTreeSet<String>,
}

impl ModuleSet {
    /// The set of the modules in `enabled` (all ids that are on, built-in or plugin).
    pub fn of<'a>(enabled: impl IntoIterator<Item = &'a str>) -> ModuleSet {
        let on: BTreeSet<&str> = enabled.into_iter().collect();
        ModuleSet {
            off: MODULES
                .iter()
                .filter(|m| !on.contains(*m))
                .map(|m| (*m).to_owned())
                .collect(),
            extra_on: on
                .into_iter()
                .filter(|m| !MODULES.contains(m))
                .map(str::to_owned)
                .collect(),
        }
    }

    pub fn is_enabled(&self, module: &str) -> bool {
        if MODULES.contains(&module) {
            !self.off.contains(module)
        } else {
            module == "core" || self.extra_on.contains(module)
        }
    }

    /// `module.<id>.enabled` for every built-in module and every plugin that is on.
    fn fill(&self, ctx: &mut Context) {
        for module in MODULES {
            ctx.set(
                &format!("module.{module}.enabled"),
                Value::Bool(self.is_enabled(module)),
            );
        }
        for module in &self.extra_on {
            ctx.set(&format!("module.{module}.enabled"), Value::Bool(true));
        }
    }
}
