// SPDX-License-Identifier: GPL-3.0-or-later
//! The rights engine behind the two checks the app needs: who may run a command, and which dock
//! points a plugin module may use.

use patina_commands::Caller;
use patina_ids::{ModuleId, PluginId, Right};
use patina_rights::{Decision, Engine, Request, Subject};
use std::sync::{Arc, Mutex};

/// The engine subject of a command caller. A remote caller is the least trusted relay role.
pub fn subject_of(caller: &Caller) -> Subject {
    match caller {
        Caller::User => Subject::User,
        Caller::Plugin(p) => Subject::Plugin(p.clone()),
        Caller::Lua(p) => Subject::Lua(p.clone()),
        Caller::Ai => Subject::Ai {
            agent: "ai".to_owned(),
        },
        Caller::Script(name) => Subject::Script { name: name.clone() },
        Caller::Remote => Subject::Relay {
            role: "viewer".to_owned(),
        },
    }
}

/// [`patina_commands::RightCheck`] over an engine. Only `Allow` passes: a right that needs a
/// question to the user (`Ask`) is refused here, the app asks and grants, then the caller retries.
pub struct EngineRights<'a>(pub &'a Engine);

impl patina_commands::RightCheck for EngineRights<'_> {
    fn allowed(&self, caller: &Caller, right: &Right) -> bool {
        self.0
            .decide(&Request::new(subject_of(caller), right.as_str()))
            == Decision::Allow
    }
}

/// The check for [`crate::Registry::new`]: a plugin module (`plugin.<id>`) may use a dock point
/// when the engine allows the right to the plugin `<id>`. A poisoned lock refuses everything.
pub fn dock_rights(engine: Arc<Mutex<Engine>>) -> crate::RightCheck {
    Box::new(move |module: &ModuleId, right: &Right| {
        let Some(plugin) = module.as_str().strip_prefix("plugin.") else {
            return false;
        };
        let subject = Subject::Plugin(PluginId(plugin.to_owned()));
        engine
            .lock()
            .is_ok_and(|e| e.decide(&Request::new(subject, right.as_str())) == Decision::Allow)
    })
}
