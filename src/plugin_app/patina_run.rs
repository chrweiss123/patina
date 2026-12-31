// SPDX-License-Identifier: GPL-3.0-or-later
//! A plugin starts a command of Patina (`commands.run` with an id that is not `plugin.…`, API
//! 7.1). Three things have to hold, in this order:
//!
//! 1. The plugin asked for the right `commands.patina` and names the command in `[commands]
//!    patina` of its plugin.toml (the gate checks both, and the policy).
//! 2. The arguments fit the command's own spec (`plugin::patina_args`).
//! 3. The user confirms on the question card of the rights engine, which names the plugin, the
//!    command and its arguments. "Always" is offered only for a command that is not risky
//!    (no free text, no host, no right of its own); a risky run is confirmed for one run, and
//!    a policy that asks at every use takes "always" away from the others as well.
//!
//! The run itself goes through the one executor of the commands, as the plugin: the command's own
//! right is still asked on top (typing into a pane stays `pane.send`, asked at every use).
//! The card is asked when the plugin calls; the call returns `ok` then ("handed to the user"),
//! and the command runs when the user allows it. A refusal ends the run without a word to the
//! plugin, as it does for any card.

use iced::Task;
use patina_commands::{Args, Caller, RightCheck};
use patina_ids::{CommandId, PluginId, Right};
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_rights::{Decision, Request};

use super::api::error;
use crate::plugin::patina_args;
use crate::rights_app::{self, Verdict};
use crate::{App, Message};

/// The most runs that wait for an answer at the same time.
const MAX_HELD: usize = 8;

/// A run that waits for the user: the question, and what to ask again when it is allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub question: u64,
    pub plugin: PluginId,
    pub id: String,
    pub args: Vec<(String, String)>,
}

/// The commands' rights as a run the user confirmed: `commands.invoke` is what the card was
/// for (the policy still closes it), every other right of the command is asked as usual.
struct Confirmed<R>(R);

impl<R: RightCheck> RightCheck for Confirmed<R> {
    fn allowed(&self, caller: &Caller, right: &Right) -> bool {
        if right.as_str() == "commands.invoke" {
            return rights_app::may_ever("commands.invoke");
        }
        self.0.allowed(caller, right)
    }
}

impl App {
    /// Handles `commands.run` of a plugin for a command of Patina.
    pub(crate) fn plugin_run_patina(
        &mut self,
        caller: &PluginId,
        id: &str,
        given: Vec<(String, String)>,
    ) -> (Result<(), wit::Error>, Task<Message>) {
        let refused = |code, m: &str| (Err(error(code, m)), Task::none());
        let Some(consent) = self.plugins.gate().consent(caller) else {
            return refused(wit::ErrorCode::Denied, "the plugin is not running");
        };
        if !consent.rights.contains("commands.patina") || !consent.commands.contains(id) {
            return refused(
                wit::ErrorCode::Denied,
                "this command is not on the plugin's list",
            );
        }
        let Ok(command_id) = CommandId::parse(id) else {
            return refused(wit::ErrorCode::Invalid, "not a command id");
        };
        if crate::commands_app::USER_ONLY.contains(&id) {
            return refused(wit::ErrorCode::Denied, "only the user can run this command");
        }
        let Some(command) = self.keymap.registry().get(&command_id) else {
            return refused(wit::ErrorCode::NotFound, "no such command");
        };
        let args = match patina_args::typed(&command.args, &given) {
            Ok(args) => args,
            Err(message) => return refused(wit::ErrorCode::Invalid, &message),
        };
        let right = if patina_args::risky(command) {
            "commands.patina.risky"
        } else {
            "commands.patina"
        };
        // A policy line (`never`, `only`) names the command, not its arguments: ask with the plain
        // id as well, under both rights, so that such a line cannot be dodged by an argument.
        let policy_closes = ["commands.patina", "commands.patina.risky"]
            .iter()
            .any(|right| {
                let plain = Request {
                    subject: consent.subject(caller),
                    right: Right((*right).to_owned()),
                    resource: Some(id.to_owned()),
                    why: None,
                };
                rights_app::with(|engine| matches!(engine.decide(&plain), Decision::Deny(_)))
            });
        if policy_closes {
            return refused(
                wit::ErrorCode::Denied,
                "the policy does not allow this command",
            );
        }
        let title = self.keymap.title_of(id);
        let request = Request {
            subject: consent.subject(caller),
            right: Right(right.to_owned()),
            resource: Some(patina_args::resource(id, &args)),
            why: Some(title),
        };
        match rights_app::request(&request) {
            Verdict::Allow => self.plugin_patina_now(caller, &command_id, &args),
            Verdict::Deny(_) => refused(
                wit::ErrorCode::Denied,
                "the policy or an earlier answer does not allow this command",
            ),
            Verdict::Asked(question) => {
                // The same question may be asked twice (the card is shared); each call is run
                // when it is allowed, and asks again for its own use.
                if self.plugins.patina_held.len() >= MAX_HELD {
                    self.plugins.patina_held.remove(0);
                }
                self.plugins.patina_held.push(Held {
                    question,
                    plugin: caller.clone(),
                    id: id.to_owned(),
                    args: given,
                });
                (Ok(()), Task::none())
            }
        }
    }

    /// Runs the confirmed command as the plugin.
    fn plugin_patina_now(
        &mut self,
        caller: &PluginId,
        id: &CommandId,
        args: &Args,
    ) -> (Result<(), wit::Error>, Task<Message>) {
        let rights = Confirmed(self.command_rights());
        match self.run_command_with(id, args, &Caller::Plugin(caller.clone()), &rights) {
            Ok(task) => (Ok(()), task),
            Err(e) => (
                Err(error(wit::ErrorCode::Denied, e.to_string())),
                Task::none(),
            ),
        }
    }

    /// The user answered question `question`: runs the waiting calls when it was a yes, drops
    /// them when it was a no.
    pub(crate) fn plugin_patina_answered(&mut self, question: u64, allowed: bool) -> Task<Message> {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.plugins.patina_held)
            .into_iter()
            .partition(|held| held.question == question);
        self.plugins.patina_held = rest;
        if !allowed {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for held in mine {
            let (result, task) = self.plugin_run_patina(&held.plugin, &held.id, held.args);
            if let Err(e) = result {
                log::debug!("plugin {}: {}: {}", held.plugin.0, held.id, e.message);
            }
            tasks.push(task);
        }
        Task::batch(tasks)
    }
}
