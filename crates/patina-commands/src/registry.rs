// SPDX-License-Identifier: GPL-3.0-or-later
//! The command registry: every action of Patina is a [`Command`] with an id. Menu, palette,
//! context menu, shortcut, plugin, Lua, AI and script all run it through one [`Executor`].

use crate::args::{ArgError, ArgSpec, ArgValue, Args, MAX_ARGS};
use patina_ids::{valid_id, CommandId, ModuleId, MsgRef, PluginId, Right};
use patina_when::{Context, When};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The owner of the commands of the shell itself (`pane.split.right`, `tab.new`): it may register
/// any id outside the name space of the plugins (`plugin.`). Only the app registers under it; a
/// plugin's commands always carry the plugin's own owner.
pub const CORE_OWNER: &str = "core";

/// The most commands of all owners, and of one owner.
pub const MAX_COMMANDS: usize = 8192;
pub const MAX_COMMANDS_PER_OWNER: usize = 512;

/// A command as a module or plugin declares it.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: CommandId,
    pub owner: ModuleId,
    /// A Fluent id of the owner.
    pub title: MsgRef,
    /// For the palette: "pane", "ai", ...
    pub category: &'static str,
    /// Typed arguments; empty for most commands.
    pub args: Vec<ArgSpec>,
    /// Where it is offered at all.
    pub when: When,
    /// A right needed to run it from a plugin, Lua, the AI or a script (never from the user).
    pub right: Option<Right>,
    /// Whether a held shortcut repeats it (moving the focus, a tab, zooming). Everything else
    /// acts once per press.
    pub repeats: bool,
}

impl Command {
    /// A command without arguments, available everywhere, without a right, not repeating.
    pub fn new(
        id: &str,
        owner: &str,
        title: &str,
        category: &'static str,
    ) -> Result<Command, patina_ids::IdError> {
        Ok(Command {
            id: CommandId::parse(id)?,
            owner: ModuleId::parse(owner)?,
            title: MsgRef::new(title),
            category,
            args: Vec::new(),
            when: When::always(),
            right: None,
            repeats: false,
        })
    }
}

/// Who runs a command.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Caller {
    User,
    Plugin(PluginId),
    Lua(PluginId),
    Ai,
    Script(String),
    Remote,
}

impl Caller {
    pub fn is_user(&self) -> bool {
        matches!(self, Caller::User)
    }
}

/// Answers whether a caller holds a right. The rights engine (`patina-rights`) implements it in
/// the app; this crate knows no rules. A closure `Fn(&Caller, &Right) -> bool` works too.
pub trait RightCheck {
    fn allowed(&self, caller: &Caller, right: &Right) -> bool;
}

impl<F: Fn(&Caller, &Right) -> bool> RightCheck for F {
    fn allowed(&self, caller: &Caller, right: &Right) -> bool {
        self(caller, right)
    }
}

/// Allows nothing: for a caller that has no rights engine behind it.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRights;

impl RightCheck for NoRights {
    fn allowed(&self, _caller: &Caller, _right: &Right) -> bool {
        false
    }
}

/// What a command returns when it ran.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// A result for a plugin, script or AI that asked.
    Value(ArgValue),
}

/// Why a command did not run.
#[derive(Clone, Debug, PartialEq)]
pub enum RunError {
    Unknown(CommandId),
    /// The owner is switched off.
    Disabled(CommandId),
    /// The caller lacks this right.
    Denied(CommandId, Right),
    /// The command's `when` is false in this context.
    NotApplicable(CommandId),
    BadArgs(CommandId, ArgError),
    /// The executor failed; the text is for the log, not for secrets.
    Failed(CommandId, String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Unknown(id) => write!(f, "unknown command \"{id}\""),
            RunError::Disabled(id) => write!(f, "command \"{id}\" is switched off"),
            RunError::Denied(id, right) => {
                write!(f, "command \"{id}\" needs the right \"{right}\"")
            }
            RunError::NotApplicable(id) => write!(f, "command \"{id}\" does not apply here"),
            RunError::BadArgs(id, err) => write!(f, "command \"{id}\": {err}"),
            RunError::Failed(id, why) => write!(f, "command \"{id}\" failed: {why}"),
        }
    }
}
impl std::error::Error for RunError {}

/// The one entry for running a command. The app implements it; every caller goes through
/// [`Registry::authorize`] first.
pub trait Executor {
    fn execute(&mut self, id: &CommandId, args: &Args, caller: Caller)
        -> Result<Outcome, RunError>;
}

/// Why a command was not registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// The id is taken.
    Duplicate(CommandId),
    /// Not a valid id string.
    BadId(String),
    /// The id does not start with the owner's id: a module owns only the first word(s) it is
    /// named after, so no one can register `pane.close` but the owner of `pane`.
    NotOwned(CommandId, ModuleId),
    /// An argument spec is unsound or there are more than [`MAX_ARGS`].
    BadArgSpec(CommandId),
    /// A limit of [`MAX_COMMANDS`] or [`MAX_COMMANDS_PER_OWNER`].
    TooMany,
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::Duplicate(id) => write!(f, "command \"{id}\" exists already"),
            RegistryError::BadId(id) => write!(f, "not a valid command id: {id:?}"),
            RegistryError::NotOwned(id, owner) => {
                write!(
                    f,
                    "command \"{id}\" is not in the name space of \"{owner}\""
                )
            }
            RegistryError::BadArgSpec(id) => write!(f, "command \"{id}\" has bad argument specs"),
            RegistryError::TooMany => f.write_str("too many commands"),
        }
    }
}
impl std::error::Error for RegistryError {}

/// All commands, by id.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    commands: BTreeMap<CommandId, Command>,
    /// Owners that are switched off: their commands stay known but are neither offered nor run.
    disabled: BTreeSet<ModuleId>,
}

impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }

    /// Adds a command. The id must be unique and inside the owner's name space (`ai.ask` for
    /// `ai`, `plugin.alarm-list.refresh` for `plugin.alarm-list`); the id itself counts as inside.
    /// The owner [`CORE_OWNER`] may take any id outside `plugin.`.
    pub fn register(&mut self, c: Command) -> Result<(), RegistryError> {
        if !valid_id(c.id.as_str()) || !valid_id(c.owner.as_str()) {
            return Err(RegistryError::BadId(c.id.0.chars().take(64).collect()));
        }
        let own = c.id.as_str() == c.owner.as_str()
            || c.id
                .as_str()
                .strip_prefix(c.owner.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
            || (c.owner.as_str() == CORE_OWNER && !c.id.as_str().starts_with("plugin."));
        if !own {
            return Err(RegistryError::NotOwned(c.id, c.owner));
        }
        if self.commands.contains_key(&c.id) {
            return Err(RegistryError::Duplicate(c.id));
        }
        let mut names = BTreeSet::new();
        if c.args.len() > MAX_ARGS || !c.args.iter().all(|a| a.validate() && names.insert(&a.name))
        {
            return Err(RegistryError::BadArgSpec(c.id));
        }
        if self.commands.len() >= MAX_COMMANDS
            || self
                .commands
                .values()
                .filter(|o| o.owner == c.owner)
                .count()
                >= MAX_COMMANDS_PER_OWNER
        {
            return Err(RegistryError::TooMany);
        }
        self.commands.insert(c.id.clone(), c);
        Ok(())
    }

    /// Forgets all commands of an owner (a plugin that is unloaded). Its on/off state goes too.
    pub fn remove_owner(&mut self, owner: &ModuleId) {
        self.commands.retain(|_, c| &c.owner != owner);
        self.disabled.remove(owner);
    }

    /// Switches the commands of an owner on or off (a module that is switched off).
    pub fn set_owner_enabled(&mut self, owner: &ModuleId, on: bool) {
        if on {
            self.disabled.remove(owner);
        } else if self.commands.values().any(|c| &c.owner == owner) {
            self.disabled.insert(owner.clone());
        }
    }

    pub fn is_owner_enabled(&self, owner: &ModuleId) -> bool {
        !self.disabled.contains(owner)
    }

    /// The command, whether or not it is switched off or applies.
    pub fn get(&self, id: &CommandId) -> Option<&Command> {
        self.commands.get(id)
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// What menus and the palette offer: enabled owners, `when` true; in the order of the ids.
    pub fn visible(&self, ctx: &Context) -> Vec<&Command> {
        self.commands
            .values()
            .filter(|c| self.is_owner_enabled(&c.owner) && c.when.eval(ctx))
            .collect()
    }

    /// The command when it is known, enabled and its `when` is true.
    pub fn resolve(&self, id: &CommandId, ctx: &Context) -> Result<&Command, RunError> {
        let c = self
            .commands
            .get(id)
            .ok_or_else(|| RunError::Unknown(id.clone()))?;
        if !self.is_owner_enabled(&c.owner) {
            return Err(RunError::Disabled(id.clone()));
        }
        if !c.when.eval(ctx) {
            return Err(RunError::NotApplicable(id.clone()));
        }
        Ok(c)
    }

    /// Everything that must hold before an [`Executor`] runs a command: known, enabled, the
    /// caller holds the command's right (not asked of the user), `when` true, arguments right.
    /// The order is on purpose: a caller without the right learns nothing about the context.
    pub fn authorize(
        &self,
        id: &CommandId,
        args: &Args,
        ctx: &Context,
        caller: &Caller,
        rights: &dyn RightCheck,
    ) -> Result<&Command, RunError> {
        let c = self
            .commands
            .get(id)
            .ok_or_else(|| RunError::Unknown(id.clone()))?;
        if !self.is_owner_enabled(&c.owner) {
            return Err(RunError::Disabled(id.clone()));
        }
        if let (false, Some(right)) = (caller.is_user(), &c.right) {
            if !rights.allowed(caller, right) {
                return Err(RunError::Denied(id.clone(), right.clone()));
            }
        }
        if !c.when.eval(ctx) {
            return Err(RunError::NotApplicable(id.clone()));
        }
        args.check(&c.args)
            .map_err(|e| RunError::BadArgs(id.clone(), e))?;
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{ArgKind, ArgValue};
    use patina_when::Value;

    fn cmd(id: &str, owner: &str) -> Command {
        Command::new(id, owner, "title", "test").unwrap()
    }
    fn id(s: &str) -> CommandId {
        CommandId(s.into())
    }
    fn reg(list: &[(&str, &str)]) -> Registry {
        let mut r = Registry::new();
        for (i, o) in list {
            r.register(cmd(i, o)).unwrap();
        }
        r
    }
    /// The `when` crate may still be the stub that evaluates everything to true.
    fn when_is_real() -> bool {
        let w = When::parse("focus == \"terminal\"");
        w.is_ok_and(|w| !w.eval(&Context::default()))
    }

    #[test]
    fn the_core_owner_takes_shell_ids_but_never_a_plugin_name_space() {
        let mut r = Registry::new();
        r.register(cmd("pane.split.right", CORE_OWNER)).unwrap();
        r.register(cmd("tab.new", CORE_OWNER)).unwrap();
        assert!(matches!(
            r.register(cmd("plugin.alarm-list.refresh", CORE_OWNER)),
            Err(RegistryError::NotOwned(..))
        ));
        // A plugin is not core by naming itself so.
        assert!(matches!(
            r.register(cmd("tab.close", "plugin.core")),
            Err(RegistryError::NotOwned(..))
        ));
    }

    #[test]
    fn ids_are_unique_and_inside_the_owner_name_space() {
        let mut r = reg(&[("ai.ask", "ai")]);
        assert_eq!(
            r.register(cmd("ai.ask", "ai")),
            Err(RegistryError::Duplicate(id("ai.ask")))
        );
        // Another module cannot take a name of someone else's space.
        assert!(matches!(
            r.register(cmd("pane.close", "ai")),
            Err(RegistryError::NotOwned(..))
        ));
        assert!(matches!(
            r.register(cmd("aix.ask", "ai")),
            Err(RegistryError::NotOwned(..))
        ));
        // The id may be the owner's name itself, and a plugin owns `plugin.<id>.*`.
        r.register(cmd("ai", "ai")).unwrap();
        r.register(cmd("plugin.alarm-list.refresh", "plugin.alarm-list"))
            .unwrap();
        assert!(matches!(
            r.register(cmd("plugin.alarm-list.refresh2", "plugin.alarm")),
            Err(RegistryError::NotOwned(..))
        ));
        // A plugin cannot claim a built-in id by naming itself like one.
        assert!(matches!(
            r.register(cmd("plugin.x", "plugin.y")),
            Err(RegistryError::NotOwned(..))
        ));
        // Hand-made invalid ids.
        let mut bad = cmd("ai.ask2", "ai");
        bad.id = CommandId("AI Ask".into());
        assert!(matches!(r.register(bad), Err(RegistryError::BadId(_))));
        assert!(Command::new("Bad Id", "ai", "t", "c").is_err());
    }

    #[test]
    fn argument_specs_are_checked_at_registration() {
        let mut r = Registry::new();
        let spec = |n: &str| ArgSpec::new(n, MsgRef::new("m"), ArgKind::Bool);
        let mut c = cmd("ai.ask", "ai");
        c.args = vec![spec("a"), spec("a")];
        assert!(matches!(r.register(c), Err(RegistryError::BadArgSpec(_))));
        let mut c = cmd("ai.ask", "ai");
        c.args = (0..=MAX_ARGS).map(|i| spec(&format!("a{i}"))).collect();
        assert!(matches!(r.register(c), Err(RegistryError::BadArgSpec(_))));
        let mut c = cmd("ai.ask", "ai");
        c.args = vec![spec("Bad Name")];
        assert!(matches!(r.register(c), Err(RegistryError::BadArgSpec(_))));
        assert!(r.is_empty());
    }

    #[test]
    fn an_owner_cannot_flood_the_registry() {
        let mut r = Registry::new();
        for i in 0..MAX_COMMANDS_PER_OWNER {
            r.register(cmd(&format!("plugin.p.c{i}"), "plugin.p"))
                .unwrap();
        }
        assert_eq!(
            r.register(cmd("plugin.p.more", "plugin.p")),
            Err(RegistryError::TooMany)
        );
        // Other owners still can.
        r.register(cmd("ai.ask", "ai")).unwrap();
        assert_eq!(r.len(), MAX_COMMANDS_PER_OWNER + 1);
    }

    #[test]
    fn the_whole_registry_is_bounded_too() {
        let mut r = Registry::new();
        let mut n = 0;
        'fill: for owner in 0.. {
            for i in 0..MAX_COMMANDS_PER_OWNER {
                let o = format!("plugin.p{owner}");
                match r.register(cmd(&format!("{o}.c{i}"), &o)) {
                    Ok(()) => n += 1,
                    Err(RegistryError::TooMany) => break 'fill,
                    Err(e) => panic!("{e}"),
                }
            }
        }
        assert_eq!(n, MAX_COMMANDS);
    }

    #[test]
    fn remove_owner_forgets_commands_and_state() {
        let mut r = reg(&[("ai.ask", "ai"), ("ai.stop", "ai"), ("pane.close", "pane")]);
        r.set_owner_enabled(&ModuleId("ai".into()), false);
        r.remove_owner(&ModuleId("ai".into()));
        assert_eq!(r.len(), 1);
        assert!(r.get(&id("ai.ask")).is_none());
        // Registered again later it is on, not left over as switched off.
        r.register(cmd("ai.ask", "ai")).unwrap();
        assert!(r.resolve(&id("ai.ask"), &Context::default()).is_ok());
    }

    #[test]
    fn switched_off_owners_vanish_from_visible_and_resolve() {
        let mut r = reg(&[("ai.ask", "ai"), ("pane.close", "pane")]);
        let ctx = Context::default();
        assert_eq!(r.visible(&ctx).len(), 2);
        r.set_owner_enabled(&ModuleId("ai".into()), false);
        let ids: Vec<_> = r.visible(&ctx).iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["pane.close"]);
        assert_eq!(
            r.resolve(&id("ai.ask"), &ctx),
            Err(RunError::Disabled(id("ai.ask")))
        );
        r.set_owner_enabled(&ModuleId("ai".into()), true);
        assert!(r.resolve(&id("ai.ask"), &ctx).is_ok());
        // An owner without commands leaves no state behind.
        r.set_owner_enabled(&ModuleId("nobody".into()), false);
        assert!(r.is_owner_enabled(&ModuleId("nobody".into())));
    }

    #[test]
    fn resolve_says_why_not() {
        let r = reg(&[("ai.ask", "ai")]);
        let ctx = Context::default();
        assert_eq!(
            r.resolve(&id("nope.x"), &ctx),
            Err(RunError::Unknown(id("nope.x")))
        );
        assert!(r.resolve(&id("ai.ask"), &ctx).is_ok());
        for e in [
            RunError::Unknown(id("a")),
            RunError::Disabled(id("a")),
            RunError::Denied(id("a"), Right("net.fetch".into())),
            RunError::NotApplicable(id("a")),
            RunError::BadArgs(id("a"), ArgError::TooMany),
            RunError::Failed(id("a"), "x".into()),
        ] {
            assert!(e.to_string().contains('a'));
        }
    }

    #[test]
    fn when_decides_where_a_command_is_offered() {
        if !when_is_real() {
            eprintln!("patina-when is still the stub: skipped");
            return;
        }
        let mut r = Registry::new();
        let mut c = cmd("pane.reconnect", "pane");
        c.when = When::parse("pane.is_ssh").unwrap();
        r.register(c).unwrap();
        let mut ctx = Context::default();
        assert!(r.visible(&ctx).is_empty());
        assert_eq!(
            r.resolve(&id("pane.reconnect"), &ctx),
            Err(RunError::NotApplicable(id("pane.reconnect")))
        );
        ctx.set("pane.is_ssh", Value::Bool(true));
        assert_eq!(r.visible(&ctx).len(), 1);
        assert!(r.resolve(&id("pane.reconnect"), &ctx).is_ok());
    }

    #[test]
    fn rights_are_asked_of_every_caller_but_the_user() {
        let mut r = Registry::new();
        let mut c = cmd("secrets.copy", "secrets");
        c.right = Some(Right("secrets.read".into()));
        r.register(c).unwrap();
        r.register(cmd("pane.close", "pane")).unwrap();
        let ctx = Context::default();
        let plugin = Caller::Plugin(PluginId("p".into()));
        let args = Args::new();
        let sid = id("secrets.copy");

        // The user needs no right, and the check is not even asked.
        let never = |_: &Caller, _: &Right| -> bool { panic!("asked the rights for the user") };
        assert!(r
            .authorize(&sid, &args, &ctx, &Caller::User, &never)
            .is_ok());

        for caller in [
            plugin.clone(),
            Caller::Lua(PluginId("p".into())),
            Caller::Ai,
            Caller::Script("s".into()),
            Caller::Remote,
        ] {
            assert_eq!(
                r.authorize(&sid, &args, &ctx, &caller, &NoRights),
                Err(RunError::Denied(sid.clone(), Right("secrets.read".into()))),
                "{caller:?}"
            );
        }
        // Allowed by right and by caller: the check sees exactly who asks and for what.
        let only_plugin_p = |c: &Caller, right: &Right| {
            right.as_str() == "secrets.read" && *c == Caller::Plugin(PluginId("p".into()))
        };
        assert!(r
            .authorize(&sid, &args, &ctx, &plugin, &only_plugin_p)
            .is_ok());
        assert!(r
            .authorize(
                &sid,
                &args,
                &ctx,
                &Caller::Plugin(PluginId("q".into())),
                &only_plugin_p
            )
            .is_err());
        assert!(r
            .authorize(&sid, &args, &ctx, &Caller::Ai, &only_plugin_p)
            .is_err());
        // A command without a right asks nothing of the check.
        assert!(r
            .authorize(&id("pane.close"), &args, &ctx, &plugin, &never)
            .is_ok());
    }

    #[test]
    fn authorize_checks_the_arguments_after_the_right() {
        let mut r = Registry::new();
        let mut c = cmd("ssh.connect", "ssh");
        c.args = vec![ArgSpec::new("host", MsgRef::new("h"), ArgKind::Host)];
        c.right = Some(Right("ssh.connect".into()));
        r.register(c).unwrap();
        let ctx = Context::default();
        let good = Args::new()
            .with("host", ArgValue::Host(patina_ids::HostKey("web".into())))
            .unwrap();
        let allow = |_: &Caller, _: &Right| true;
        let sid = id("ssh.connect");
        assert!(r.authorize(&sid, &good, &ctx, &Caller::Ai, &allow).is_ok());
        assert!(matches!(
            r.authorize(&sid, &Args::new(), &ctx, &Caller::User, &allow),
            Err(RunError::BadArgs(_, ArgError::Missing(_)))
        ));
        // Without the right the arguments are not even looked at.
        assert!(matches!(
            r.authorize(&sid, &Args::new(), &ctx, &Caller::Ai, &NoRights),
            Err(RunError::Denied(..))
        ));
    }

    #[test]
    fn a_denied_caller_learns_nothing_about_the_context() {
        if !when_is_real() {
            eprintln!("patina-when is still the stub: skipped");
            return;
        }
        let mut r = Registry::new();
        let mut c = cmd("secrets.copy", "secrets");
        c.right = Some(Right("secrets.read".into()));
        c.when = When::parse("focus == \"terminal\"").unwrap();
        r.register(c).unwrap();
        let err = r
            .authorize(
                &id("secrets.copy"),
                &Args::new(),
                &Context::default(),
                &Caller::Ai,
                &NoRights,
            )
            .unwrap_err();
        assert!(matches!(err, RunError::Denied(..)), "{err:?}");
    }

    /// The trait is usable as the app will use it.
    struct Log(Vec<(String, Caller)>);
    impl Executor for Log {
        fn execute(
            &mut self,
            id: &CommandId,
            _: &Args,
            caller: Caller,
        ) -> Result<Outcome, RunError> {
            self.0.push((id.to_string(), caller));
            Ok(Outcome::Done)
        }
    }

    #[test]
    fn an_executor_gets_what_authorize_passed() {
        let r = reg(&[("pane.close", "pane")]);
        let mut ex = Log(Vec::new());
        let pid = id("pane.close");
        let args = Args::new();
        let c = r
            .authorize(&pid, &args, &Context::default(), &Caller::User, &NoRights)
            .unwrap();
        assert_eq!(ex.execute(&c.id, &args, Caller::User), Ok(Outcome::Done));
        assert_eq!(ex.0, [("pane.close".to_owned(), Caller::User)]);
    }
}
