// SPDX-License-Identifier: GPL-3.0-or-later
//! The built-in features of Patina as modules (`docs/modules.md`).
//!
//! A module is a folder `src/modules/<name>/` with `module.rs` (the [`Builtin`]: id, what it
//! needs, whether it is on by default, its texts and what it adds), the code of the feature and
//! `locales/{en,de}.ftl` (the texts of the module's own, read by `patina-fluent`). [`BUILTINS`]
//! lists them all; [`ModulesApp`] holds the registry of the ones that are on, keeps the user's
//! choice in `modules.toml` and feeds what they add into the command registry, the shortcuts,
//! the menus, the palette and the settings.
//!
//! Every built-in module lives in its folder (the `clipboard` module is the example). A row of
//! `commands_table.rs` that has a module as owner (a menu-only entry) is switched off with it.

use patina_commands::{Binding, Command};
use patina_docks::Contributions;
use patina_ids::{CommandId, ModuleId, MsgRef, Right};
use patina_modules::{Kind, ModuleManifest};
use patina_when::When;

use crate::{App, Message};
use iced::Task;

pub(crate) mod agents;
pub(crate) mod ai;
mod app;
pub(crate) mod blocks;
pub(crate) mod broadcast;
pub(crate) mod case;
pub(crate) mod checks;
pub(crate) mod clipboard;
pub(crate) mod files;
pub(crate) mod filler;
pub(crate) mod page;
pub(crate) mod presentation;
pub(crate) mod preview;
pub(crate) mod relay;
pub(crate) mod secrets;
pub(crate) mod soc;
pub mod store;
mod switch;
mod text;
pub(crate) mod tunnels;

pub use app::ModulesApp;
#[allow(
    unused_imports,
    reason = "each module that has moved reads its own texts through these"
)]
pub(crate) use text::{mt, mt_in, mta, mtf, mtn, mtt};

/// An entry modules brought to the open context menu.
#[derive(Clone, Debug)]
pub(crate) struct MenuEntry {
    pub label: String,
    pub command: CommandId,
}

/// A built-in module.
pub(crate) struct Builtin {
    pub id: &'static str,
    /// Modules that must be on while this one is on.
    pub needs: &'static [&'static str],
    pub default_on: bool,
    /// `locales/en.ftl` and `locales/de.ftl`: `module-title`, `module-summary`, `module-short`, `module-adds` and
    /// the titles of its commands (`cmd-<id with dashes>`) and menu entries.
    pub en: &'static str,
    pub de: &'static str,
    /// What the module adds besides the rows `commands_table.rs` still holds for it.
    pub contributes: fn() -> Contributions,
    /// Starts the module's background work after it was switched on (also at the start).
    pub on_enable: fn(&mut App),
    /// Stops it after the module was switched off. The module's stored data stays.
    pub on_disable: fn(&mut App),
    /// Runs one of the module's commands that has no other handler (`None`: not one of its own).
    pub run: fn(&mut App, &str) -> Option<Task<Message>>,
}

impl Builtin {
    pub(crate) fn module_id(&self) -> ModuleId {
        ModuleId(self.id.to_owned())
    }

    /// The manifest: the module's own contributions plus the table rows it still owns.
    pub(crate) fn manifest(&self) -> ModuleManifest {
        let mut contributes = (self.contributes)();
        let (commands, bindings) = crate::keymap::table_parts(self.id);
        contributes.commands.extend(commands);
        contributes.bindings.extend(bindings);
        ModuleManifest {
            id: self.module_id(),
            title: MsgRef::new("module-title"),
            summary: MsgRef::new("module-summary"),
            default_on: self.default_on,
            contributes,
            needs: self
                .needs
                .iter()
                .map(|n| ModuleId((*n).to_owned()))
                .collect(),
            kind: Kind::Builtin,
        }
    }
}

/// All built-in modules, by id. One line each: a module that moves into its folder changes only
/// its own `module.rs`.
pub(crate) static BUILTINS: &[&Builtin] = &[
    &agents::MODULE,
    &ai::MODULE,
    &blocks::MODULE,
    &broadcast::MODULE,
    &case::MODULE,
    &checks::MODULE,
    &clipboard::MODULE,
    &files::MODULE,
    &filler::MODULE,
    &presentation::MODULE,
    &preview::MODULE,
    &relay::MODULE,
    &secrets::MODULE,
    &soc::MODULE,
    &tunnels::MODULE,
];

/// The entries of the core's context menus that a module owns (by the entry's id): hidden while
/// the module is off, also when it was off from the start and its commands were never registered.
pub(crate) fn menu_entries_of(module: &str) -> &'static [&'static str] {
    match module {
        "case" => case::MENU_ENTRIES,
        _ => &[],
    }
}

/// A command of module `owner` for its `module.rs`: the id must be `<owner>` or start with
/// `<owner>.`, the title is the message `cmd-<id with dashes>` of the module's catalogue, `right`
/// is what a plugin, script or the AI needs to run it (`commands.invoke` for most commands).
/// `when` says where it applies (`""`: everywhere).
pub(crate) fn command(
    owner: &'static str,
    id: &str,
    right: &str,
    when: &str,
    repeats: bool,
) -> Command {
    Command {
        id: CommandId(id.to_owned()),
        owner: ModuleId(owner.to_owned()),
        title: MsgRef::new(&format!("cmd-{}", id.replace('.', "-"))),
        category: owner,
        args: Vec::new(),
        when: command_when(id, when),
        right: Some(Right(right.to_owned())),
        repeats,
    }
}

/// The `when` of a command. An expression that does not parse hides the command (it is never
/// true) and is logged once, so a typo cannot make a command show up where it must not.
fn command_when(id: &str, when: &str) -> When {
    use std::sync::{Mutex, PoisonError};
    static REPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    match When::parse(when) {
        Ok(parsed) => parsed,
        Err(err) => {
            let mut reported = REPORTED.lock().unwrap_or_else(PoisonError::into_inner);
            if !reported.iter().any(|seen| seen == id) {
                reported.push(id.to_owned());
                log::warn!("the command {id} is hidden: its `when` {when:?} is not valid ({err})");
            }
            When::never()
        }
    }
}

/// A default shortcut of a command of `module.rs` (`chord` in the text form of the config file).
pub(crate) fn binding(id: &str, chord: &str) -> Option<Binding> {
    Some(Binding::new(
        crate::keymap::Chord::parse(chord).ok()?,
        CommandId(id.to_owned()),
        patina_commands::Source::Default,
    ))
}

#[cfg(test)]
mod all_tests;
#[cfg(test)]
mod groupa_tests;
#[cfg(test)]
pub(crate) mod probe;
#[cfg(test)]
mod tests;
