// SPDX-License-Identifier: GPL-3.0-or-later
//! The modules in the app: the registry of `patina-modules` with the built-in modules in it, the
//! texts of every module (`patina-fluent`), and the user's choice in `modules.toml`.
//!
//! The app asks it which modules are on ([`ModulesApp::is_enabled`], [`ModulesApp::set`]), what
//! they add ([`ModulesApp::active`]), and tells it what the user switches ([`ModulesApp::switch`]);
//! `App::switch_module` (`modules/switch.rs`) does the rest: the hooks, the keymap, the menus and
//! the settings window. Plugins are modules too: the plugin layer adds their manifests with
//! [`ModulesApp::registry_mut`] and their texts with [`ModulesApp::catalog_mut`].

use std::path::PathBuf;

use patina_commands::Command;
use patina_docks::{ActiveContributions, Owned};
use patina_fluent::{Args, Catalog, Locale};
use patina_ids::{ModuleId, MsgRef};
use patina_modules::{Kind, ModuleError, Registry, Switched};
use patina_rights::{Decision, Request, Subject};

use super::{page, store, BUILTINS};
use crate::commands_facts::ModuleSet;
use crate::i18n::{fill, tr, Lang};
use crate::keymap::Keymap;

/// The modules of the app.
pub struct ModulesApp {
    registry: Registry,
    pub(super) catalog: Catalog,
    /// The user's choices (the deviations from the defaults), as in `modules.toml`; ids of
    /// plugins that are not loaded stay in it.
    pub(super) choices: store::Choices,
    path: Option<PathBuf>,
    /// What the user should be told about the file (at the start).
    notices: Vec<String>,
}

/// May a plugin module use a dock point? Asks the rights engine of the app; an answer that needs
/// a question (`Ask`) counts as no until the user answered it.
fn dock_check(module: &ModuleId, right: &patina_ids::Right) -> bool {
    let Some(plugin) = module.as_str().strip_prefix("plugin.") else {
        return false;
    };
    let subject = Subject::Plugin(patina_ids::PluginId(plugin.to_owned()));
    crate::rights_app::with(|engine| {
        engine.decide(&Request::new(subject, right.as_str())) == Decision::Allow
    })
}

impl ModulesApp {
    /// The built-in modules in their default state, the choices of `path` (`modules.toml` beside
    /// the config file) over it. `None`: no file (tests).
    pub fn open(path: Option<PathBuf>) -> ModulesApp {
        let mut app = ModulesApp {
            registry: Registry::new(Box::new(dock_check)),
            catalog: Catalog::new(Locale::new("en")),
            choices: store::Choices::new(),
            path,
            notices: Vec::new(),
        };
        for builtin in BUILTINS {
            let id = builtin.module_id();
            if let Err(error) = app.registry.add(builtin.manifest()) {
                log::error!("module {id}: {error}");
                continue;
            }
            // Parsed when first asked for (`add_static`); the test
            // `every_builtin_file_parses_and_is_the_same_as_its_lazy_texts` checks the files.
            for (tag, ftl) in [("en", builtin.en), ("de", builtin.de)] {
                if let Err(errors) = app.catalog.add_static(&id, &Locale::new(tag), ftl) {
                    log::error!("module {id}: {tag}.ftl: {errors:?}");
                }
            }
        }
        app.registry.enable_defaults();
        if let Some(path) = app.path.clone() {
            let read = store::load(&path);
            if read.unusable {
                app.notices.push(
                    tr("modules.toml could not be read; it was kept as modules.toml.broken. Patina starts with the default modules.")
                        .to_owned(),
                );
            } else if read.dropped > 0 {
                app.notices.push(fill(
                    tr("{count} entries of modules.toml were not taken over."),
                    &[("count", &read.dropped.to_string())],
                ));
            }
            app.choices = read.choices;
            app.apply_choices();
        }
        app
    }

    /// Takes the choices over the defaults: what is off goes off (with what needs it), what is
    /// on goes on when what it needs is on, over several rounds. A module that cannot come on
    /// stays off and is reported.
    pub(super) fn apply_choices(&mut self) {
        let wanted: Vec<(ModuleId, bool)> = self
            .choices
            .iter()
            .map(|(id, on)| (ModuleId(id.clone()), *on))
            .filter(|(id, _)| self.registry.manifest(id).is_some())
            .collect();
        for (id, _) in wanted.iter().filter(|(_, on)| !on) {
            let _ = self.registry.set_enabled(id, false);
        }
        let mut open: Vec<&ModuleId> = wanted
            .iter()
            .filter(|(_, on)| *on)
            .map(|(id, _)| id)
            .collect();
        loop {
            let before = open.len();
            open.retain(|id| self.registry.set_enabled(id, true).is_err());
            if open.is_empty() || open.len() == before {
                break;
            }
        }
        for id in open {
            self.notices.push(fill(
                tr("The module {name} stays off: a module it needs is off."),
                &[("name", &self.title_of(id))],
            ));
        }
    }

    /// What the user should be told about `modules.toml` (at the start).
    pub fn notices(&self) -> &[String] {
        &self.notices
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// For the plugin layer: it adds and removes the manifests of plugins here. Call
    /// `App::modules_changed` afterwards.
    #[allow(dead_code, reason = "the plugin layer adds its modules here")]
    pub fn registry_mut(&mut self) -> &mut Registry {
        &mut self.registry
    }

    /// For the plugin layer: the texts of a plugin's own catalogue.
    #[allow(dead_code, reason = "the plugin layer adds its texts here")]
    pub fn catalog_mut(&mut self) -> &mut Catalog {
        &mut self.catalog
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.registry.is_enabled(&ModuleId(id.to_owned()))
    }

    /// The copy the context keys, the palette and the key lookup read.
    pub fn set(&self) -> ModuleSet {
        ModuleSet::of(
            self.registry
                .modules()
                .filter(|m| self.registry.is_enabled(&m.id))
                .map(|m| m.id.as_str()),
        )
    }

    /// What the modules that are on add, with the commands and shortcuts of the core.
    pub fn active(&self) -> ActiveContributions {
        let mut active = self.registry.active();
        let (commands, bindings) = crate::keymap::table_parts("core");
        let core = ModuleId("core".to_owned());
        active.commands.splice(
            0..0,
            commands.into_iter().map(|value| Owned {
                owner: core.clone(),
                value,
            }),
        );
        active.bindings.splice(
            0..0,
            bindings.into_iter().map(|value| Owned {
                owner: core.clone(),
                value,
            }),
        );
        // The one entry of the core in the pane menu: customise mode.
        active.menu.push(Owned {
            owner: core,
            value: patina_docks::MenuItem {
                id: "customize".to_owned(),
                title: patina_ids::MsgRef::new("Customise the window"),
                command: patina_ids::CommandId("ui.customize".to_owned()),
                applies: patina_when::When::always(),
                group: patina_docks::MenuGroup::Other,
            },
        });
        active
    }

    /// Makes the commands and the shortcuts of `keymap` those of the modules that are on.
    /// Returns what could not be taken over.
    pub fn apply(&self, keymap: &mut Keymap) -> Vec<String> {
        let title =
            |c: &Command| [Lang::En, Lang::De].map(|lang| self.text(lang, &c.owner, &c.title));
        keymap.apply_active(&self.active(), &title)
    }

    /// The text of a message of a module's catalogue in a language; the message id itself when
    /// the module has none.
    pub fn text(&self, lang: Lang, module: &ModuleId, id: &MsgRef) -> String {
        let tag = if lang == Lang::De { "de" } else { "en" };
        self.catalog
            .tr(&Locale::new(tag), module, id.as_str(), &Args::new())
    }

    /// [`ModulesApp::text`] in the shown language.
    pub fn shown(&self, module: &ModuleId, id: &MsgRef) -> String {
        self.text(crate::i18n::language(), module, id)
    }

    /// A message with one number, `{ $count }`, in the shown language.
    pub fn shown_count(&self, module: &ModuleId, id: &MsgRef, count: usize) -> String {
        let tag = if crate::i18n::language() == Lang::De {
            "de"
        } else {
            "en"
        };
        let args = Args::new().number("count", count as f64);
        self.catalog
            .tr(&Locale::new(tag), module, id.as_str(), &args)
    }

    /// The name of a module in the shown language.
    pub fn title_of(&self, id: &ModuleId) -> String {
        match self.registry.manifest(id) {
            Some(m) => self.shown(id, &m.title),
            None => id.as_str().to_owned(),
        }
    }

    /// The texts of the settings sections the modules add, as the settings window wants them:
    /// message id and text in the shown language.
    pub fn setting_texts(&self, active: &ActiveContributions) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for section in &active.settings {
            let owner = &section.owner;
            let mut ids = vec![&section.value.title];
            for item in &section.value.items {
                ids.push(&item.title);
                ids.extend(item.help.as_ref());
                if let patina_settings::Kind::Choice(choices) = &item.kind {
                    ids.extend(choices.iter().map(|c| &c.title));
                }
            }
            out.extend(
                ids.into_iter()
                    .map(|id| (id.as_str().to_owned(), self.shown(owner, id))),
            );
        }
        out
    }

    /// Switches a module on or off (what needs it goes off first, `Switched` lists them) and
    /// keeps the choice in `modules.toml`. A file that cannot be written does not undo the
    /// switch: the answer says so in the second part.
    pub fn switch(&mut self, id: &str, on: bool) -> Result<(Switched, bool), ModuleError> {
        let id = ModuleId(id.to_owned());
        let switched = self.registry.set_enabled(&id, on)?;
        if switched.switched.is_empty() {
            return Ok((switched, true));
        }
        Ok((switched, self.remember()))
    }

    /// The choices as the deviations from the defaults, written to the file; false when the
    /// file could not be written.
    pub fn remember(&mut self) -> bool {
        for m in self.registry.modules() {
            let default = m.kind == Kind::Builtin && m.default_on;
            let on = self.registry.is_enabled(&m.id);
            if on == default {
                self.choices.remove(m.id.as_str());
            } else {
                self.choices.insert(m.id.as_str().to_owned(), on);
            }
        }
        match &self.path {
            Some(path) => match store::save(path, &self.choices) {
                Ok(()) => true,
                Err(error) => {
                    log::warn!("modules.toml was not saved: {error}");
                    false
                }
            },
            None => true,
        }
    }

    /// The rows of the Modules page, in registry order.
    pub fn rows(&self) -> Vec<page::Row> {
        let modules = self;
        let both = |f: &dyn Fn(Lang) -> String| [f(Lang::En), f(Lang::De)];
        let title_of = |id: &patina_ids::ModuleId| {
            both(&|lang| match modules.registry().manifest(id) {
                Some(m) => modules.text(lang, id, &m.title),
                None => id.as_str().to_owned(),
            })
        };
        modules
            .registry()
            .modules()
            .map(|m| page::Row {
                id: m.id.as_str().to_owned(),
                title: both(&|lang| modules.text(lang, &m.id, &m.title)),
                summary: both(&|lang| modules.text(lang, &m.id, &m.summary)),
                // A plugin's module may have no short text: its summary stands in.
                short: both(&|lang| {
                    let short = patina_ids::MsgRef::new("module-short");
                    if modules.catalog.has(&m.id, short.as_str()) {
                        modules.text(lang, &m.id, &short)
                    } else {
                        modules.text(lang, &m.id, &m.summary)
                    }
                }),
                adds: both(&|lang| {
                    modules.text(lang, &m.id, &patina_ids::MsgRef::new("module-adds"))
                }),
                on: modules.registry().is_enabled(&m.id),
                plugin: m.kind == Kind::Plugin,
                needs: m
                    .needs
                    .iter()
                    .map(|n| (title_of(n), modules.registry().is_enabled(n)))
                    .collect(),
                dependants: modules
                    .dependants(m.id.as_str())
                    .iter()
                    .map(&title_of)
                    .collect(),
            })
            .collect()
    }

    /// The modules that are on and that need `id`: what switching it off turns off.
    pub fn dependants(&self, id: &str) -> Vec<ModuleId> {
        self.registry.dependants(&ModuleId(id.to_owned()))
    }
}
