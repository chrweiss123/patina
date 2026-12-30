// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching modules in the app: the hooks of the modules, then everything that shows what
//! they add (the commands and shortcuts, the open menu and palette, the settings window).

use iced::Task;
use patina_modules::ModuleError;

use super::{page, Builtin, MenuEntry, BUILTINS};
use crate::i18n::{fill, tr};
use crate::{App, Message};

/// The most entries modules may add to one context menu.
const MAX_MENU_ENTRIES: usize = 8;

impl App {
    /// What the settings window shows of the modules: the sections they add, with their texts
    /// in the shown language.
    pub(crate) fn settings_active(
        &self,
    ) -> (
        patina_docks::ActiveContributions,
        Vec<(String, String)>,
        crate::commands_facts::ModuleSet,
    ) {
        let active = self.modules.active();
        let texts = self.modules.setting_texts(&active);
        (active, texts, self.modules.set())
    }

    /// Everything that depends on which modules are on, after they changed: the commands and
    /// shortcuts, the menus and the palette that may still list what went, and the settings.
    pub(crate) fn modules_changed(&mut self) {
        for problem in self.modules.apply(&mut self.keymap) {
            log::warn!("modules: {problem}");
        }
        // Their items leave the bars and the customise list (or come back).
        self.bars_refresh();
        self.for_each_window(|app| app.customize_sync());
        // The user's own shortcuts stay; a menu or the palette that is open lists the old state.
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.palette = None;
        let (active, texts, set) = self.settings_active();
        let settings = self.settings.clone();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.set_active(&active, &texts, &settings, &set);
            dialog.modules.set_rows(self.modules.rows());
        }
        // The pages of the plugins are added again.
        self.plugins.page_seen = u64::MAX;
        self.plugin_page_refresh();
    }

    /// The hook of a built-in module, if it is one.
    fn builtin(id: &str) -> Option<&'static Builtin> {
        BUILTINS.iter().copied().find(|b| b.id == id)
    }

    /// Switches a module on or off for the user: what needs it goes off with it, the hooks run
    /// (dependants first when going off), the choice is kept and the user is told what happened.
    pub(crate) fn switch_module(&mut self, id: &str, on: bool) -> Task<Message> {
        let name = |app: &App, id: &str| app.modules.title_of(&patina_ids::ModuleId(id.to_owned()));
        match self.modules.switch(id, on) {
            Ok((switched, saved)) => {
                for module in &switched.switched {
                    if let Some(builtin) = Self::builtin(module.as_str()) {
                        let hook = if on {
                            builtin.on_enable
                        } else {
                            builtin.on_disable
                        };
                        hook(self);
                    }
                }
                self.modules_changed();
                for module in &switched.switched {
                    self.plugin_module_toggled(module, on);
                }
                if let Some(first) = switched.switched.last() {
                    let (head, rest) = (
                        name(self, first.as_str()),
                        switched
                            .switched
                            .iter()
                            .filter(|m| *m != first)
                            .map(|m| name(self, m.as_str()))
                            .collect::<Vec<_>>(),
                    );
                    let text = match (on, rest.is_empty()) {
                        (true, _) => fill(tr("{name} is on."), &[("name", &head)]),
                        (false, true) => fill(tr("{name} is off."), &[("name", &head)]),
                        (false, false) => fill(
                            tr("{name} is off, and so are: {list}."),
                            &[("name", &head), ("list", &rest.join(", "))],
                        ),
                    };
                    self.show_toast(text);
                }
                if !saved {
                    self.add_notice(
                        tr("The choice could not be saved to modules.toml.").to_owned(),
                    );
                }
            }
            Err(ModuleError::NeedsOff(needs)) => {
                let list = needs
                    .iter()
                    .map(|n| name(self, n.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.show_toast(fill(tr("Switch on first: {list}."), &[("list", &list)]));
            }
            Err(error) => {
                log::warn!("modules: {error}");
                self.show_toast(tr("There is no such module.").to_owned());
            }
        }
        Task::none()
    }

    /// Puts what the modules that are on bring to the context menu into `state`, and leaves
    /// out the entries of the core that belong to a module that is off.
    pub(crate) fn finish_module_menu(&mut self, state: &mut crate::menu::State) {
        let registry = self.keymap.registry();
        let off: Vec<&str> = crate::menu::ENTRIES
            .iter()
            .filter(|entry| {
                // A command that is not registered at all (its module was off from the start) is
                // as gone as one whose module was switched off later.
                registry
                    .get(&patina_ids::CommandId(entry.id.to_owned()))
                    .is_none_or(|command| !registry.is_owner_enabled(&command.owner))
                    || BUILTINS.iter().any(|b| {
                        !self.modules.is_enabled(b.id)
                            && super::menu_entries_of(b.id).contains(&entry.id)
                    })
            })
            .map(|entry| entry.id)
            .collect();
        let hidden = state.hidden;
        let hidden = crate::menu::Hidden::from_ids(
            crate::menu::ENTRIES
                .iter()
                .map(|entry| entry.id)
                .filter(|id| hidden.hides(id) || off.contains(id)),
        );
        state.hidden = hidden;
        let ctx = self.command_context(false);
        let mut items: Vec<_> = self.modules.active().menu;
        items.sort_by_key(|item| item.value.group);
        let entries: Vec<MenuEntry> = if state.block_only {
            Vec::new()
        } else {
            items
                .iter()
                .filter(|item| item.value.applies.eval(&ctx))
                .filter(|item| {
                    self.keymap
                        .registry()
                        .resolve(&item.value.command, &ctx)
                        .is_ok()
                })
                .take(MAX_MENU_ENTRIES)
                .map(|item| MenuEntry {
                    // The core has no catalogue: its title is a key of the i18n tables.
                    label: if item.owner.as_str() == "core" {
                        tr("Customise the window").to_owned()
                    } else {
                        self.modules.shown(&item.owner, &item.value.title)
                    },
                    command: item.value.command.clone(),
                })
                .collect()
        };
        state.module_entries = entries.len() as u8;
        self.w.menu_modules = entries;
    }

    /// An entry a module brought to the context menu was chosen: its command runs for the user.
    pub(crate) fn run_module_menu(&mut self, index: u8) -> Task<Message> {
        let Some(entry) = self.w.menu_modules.get(usize::from(index)).cloned() else {
            return Task::none();
        };
        self.run_user_command(entry.command.as_str())
    }

    /// Runs a command of a module that has no handler in the core (see [`Builtin::run`]).
    pub(crate) fn run_module_command(&mut self, id: &str) -> Option<Task<Message>> {
        let owner = self
            .keymap
            .registry()
            .get(&patina_ids::CommandId(id.to_owned()))?
            .owner
            .clone();
        let builtin = Self::builtin(owner.as_str())?;
        (builtin.run)(self, id)
    }

    /// Does what the modules page asked for.
    pub(crate) fn modules_request(&mut self, request: page::Request) -> Task<Message> {
        match request {
            page::Request::Switch { id, on } => self.switch_module(&id, on),
        }
    }

    /// Starts the background work of the modules that are on (at the start).
    #[allow(
        dead_code,
        reason = "called by the start of the app once a module has work to start"
    )]
    pub(crate) fn start_modules(&mut self) {
        for builtin in BUILTINS {
            if self.modules.is_enabled(builtin.id) {
                (builtin.on_enable)(self);
            }
        }
    }
}
