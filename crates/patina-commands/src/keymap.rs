// SPDX-License-Identifier: GPL-3.0-or-later
//! Key bindings with contexts.
//!
//! A [`Binding`] says: this chord runs this command (with these arguments) where its `when` is
//! true. Three sources add bindings: the modules' defaults, the plugins, and the user.
//!
//! # Which binding wins
//! For one chord in one context, [`Keymap::lookup`] looks at the bindings whose `when` is true.
//! The user beats a plugin, a plugin beats a default. A binding of a lower source is shadowed only
//! where a higher one *applies*: a user binding for `focus == "input"` does not take the chord
//! away from a default for `focus == "terminal"`. Two bindings of the same source with different
//! commands make the answer [`Lookup::Ambiguous`]; nothing runs then.
//!
//! The user's rebinding or removing of a command (see [`Keymap::rebind`]) replaces *all* default
//! and plugin bindings of that command: the old chord is free afterwards.
//!
//! # The user's changes
//! [`Keymap::user_overrides`] and [`Keymap::apply_overrides`] turn them to and from a map
//! `command id -> chord` (an empty value is a removed shortcut), the form of the `[keys]` table.
//! A user binding does not need its command to exist: the override of a plugin that is not loaded
//! now stays in the keymap, and shadows the plugin's own chord when it loads.

use crate::args::Args;
use crate::chord::{Chord, ParseError, Reserved};
use crate::registry::Registry;
use patina_ids::{CommandId, PluginId};
use patina_when::{Context, When};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The most bindings (and removed shortcuts) of a keymap.
pub const MAX_BINDINGS: usize = 4096;

/// Who added a binding.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    Default,
    User,
    Plugin(PluginId),
}

impl Source {
    /// Higher wins.
    fn rank(&self) -> u8 {
        match self {
            Source::Default => 0,
            Source::Plugin(_) => 1,
            Source::User => 2,
        }
    }
}

/// A chord that runs a command where `when` is true.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub chord: Chord,
    pub command: CommandId,
    pub args: Args,
    pub when: When,
    pub source: Source,
}

impl Binding {
    /// A binding without arguments that applies everywhere.
    pub fn new(chord: Chord, command: CommandId, source: Source) -> Binding {
        Binding {
            chord,
            command,
            args: Args::new(),
            when: When::always(),
            source,
        }
    }

    pub fn with_when(mut self, when: When) -> Binding {
        self.when = when;
        self
    }

    pub fn with_args(mut self, args: Args) -> Binding {
        self.args = args;
        self
    }

    fn same_target(&self, other: &Binding) -> bool {
        self.command == other.command && self.args == other.args
    }
}

/// The answer of [`Keymap::lookup`].
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Run(CommandId, Args),
    None,
    /// Two bindings of the same source with different commands (or arguments) apply; the commands,
    /// sorted, without repeats.
    Ambiguous(Vec<CommandId>),
}

/// Why a binding was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindError {
    Reserved(Reserved),
    /// More than [`MAX_BINDINGS`].
    TooMany,
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BindError::Reserved(r) => r.fmt(f),
            BindError::TooMany => f.write_str("too many shortcuts"),
        }
    }
}
impl std::error::Error for BindError {}

impl From<Reserved> for BindError {
    fn from(r: Reserved) -> Self {
        BindError::Reserved(r)
    }
}

/// Two live bindings of one chord that can apply together, for the shortcut list in the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub chord: Chord,
    pub first: Binding,
    pub second: Binding,
    /// The sources differ, so the higher one wins in the overlap: a notice, not an error. When
    /// `false` the lookup is ambiguous there and neither runs.
    pub resolved: bool,
}

/// A line of the user's overrides that could not be applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverrideIssue {
    pub key: String,
    pub problem: OverrideProblem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverrideProblem {
    NotACommandId,
    BadChord(ParseError),
    Reserved(Reserved),
    TooMany,
}

/// All bindings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keymap {
    bindings: Vec<Binding>,
    /// Commands whose shortcut the user removed.
    unbound: BTreeSet<CommandId>,
    /// Commands the user has bound or unbound: their default and plugin bindings are shadowed.
    overridden: BTreeSet<CommandId>,
}

impl Keymap {
    pub fn new() -> Keymap {
        Keymap::default()
    }

    fn refresh(&mut self) {
        self.overridden = self
            .bindings
            .iter()
            .filter(|b| b.source == Source::User)
            .map(|b| b.command.clone())
            .chain(self.unbound.iter().cloned())
            .collect();
    }

    fn live(&self, b: &Binding) -> bool {
        b.source == Source::User || !self.overridden.contains(&b.command)
    }

    fn room(&self) -> Result<(), BindError> {
        if self.bindings.len() + self.unbound.len() >= MAX_BINDINGS {
            Err(BindError::TooMany)
        } else {
            Ok(())
        }
    }

    /// Adds a binding of any source. Reserved chords are refused for every source. An identical
    /// binding is not added twice. A user binding ends the removal of that command's shortcut.
    pub fn add(&mut self, b: Binding) -> Result<(), BindError> {
        b.chord.check_assignable()?;
        if self.bindings.contains(&b) {
            return Ok(());
        }
        self.room()?;
        if b.source == Source::User {
            self.unbound.remove(&b.command);
        }
        self.bindings.push(b);
        self.refresh();
        Ok(())
    }

    /// Removes the bindings of a plugin (it was unloaded or switched off).
    pub fn remove_plugin(&mut self, plugin: &PluginId) {
        self.bindings
            .retain(|b| b.source != Source::Plugin(plugin.clone()));
        self.refresh();
    }

    /// Removes the default and plugin bindings of commands that `keep` refuses (their module is
    /// gone). The user's own bindings stay.
    pub fn prune(&mut self, keep: impl Fn(&CommandId) -> bool) {
        self.bindings
            .retain(|b| b.source == Source::User || keep(&b.command));
        self.refresh();
    }

    /// The command to run for `chord` here, by the rules in the module docs.
    pub fn lookup(&self, chord: &Chord, ctx: &Context) -> Lookup {
        self.lookup_filtered(chord, ctx, |_| true)
    }

    /// Like [`Keymap::lookup`], but only commands that `registry` can resolve here count: a module
    /// that is off, or a command whose own `when` is false, leaves its chord to the next binding.
    pub fn lookup_in(&self, registry: &Registry, chord: &Chord, ctx: &Context) -> Lookup {
        self.lookup_filtered(chord, ctx, |c| registry.resolve(c, ctx).is_ok())
    }

    fn lookup_filtered(
        &self,
        chord: &Chord,
        ctx: &Context,
        usable: impl Fn(&CommandId) -> bool,
    ) -> Lookup {
        let mut best: Vec<&Binding> = Vec::new();
        let mut rank = 0;
        for b in &self.bindings {
            if b.chord != *chord || !self.live(b) || !b.when.eval(ctx) || !usable(&b.command) {
                continue;
            }
            let r = b.source.rank() + 1;
            if r > rank {
                rank = r;
                best.clear();
            }
            if r == rank {
                best.push(b);
            }
        }
        let Some(first) = best.first() else {
            return Lookup::None;
        };
        if best.iter().all(|b| b.same_target(first)) {
            return Lookup::Run(first.command.clone(), first.args.clone());
        }
        let commands: BTreeSet<_> = best.iter().map(|b| b.command.clone()).collect();
        Lookup::Ambiguous(commands.into_iter().collect())
    }

    /// Live bindings of one chord that can apply together, for the settings page.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut by_chord: BTreeMap<Chord, Vec<&Binding>> = BTreeMap::new();
        for b in self.bindings.iter().filter(|b| self.live(b)) {
            by_chord.entry(b.chord).or_default().push(b);
        }
        let mut out = Vec::new();
        for (chord, list) in by_chord {
            for (i, a) in list.iter().enumerate() {
                for b in &list[i + 1..] {
                    if !a.same_target(b) && a.when.may_overlap(&b.when) {
                        out.push(Conflict {
                            chord,
                            first: (*a).clone(),
                            second: (*b).clone(),
                            resolved: a.source.rank() != b.source.rank(),
                        });
                    }
                }
            }
        }
        out
    }

    /// The commands that already use `chord` where `when` can be true, other than `command`:
    /// what the settings page warns about before it rebinds.
    pub fn would_conflict(
        &self,
        command: &CommandId,
        chord: &Chord,
        when: &When,
    ) -> Vec<CommandId> {
        let found: BTreeSet<_> = self
            .bindings
            .iter()
            .filter(|b| {
                b.chord == *chord
                    && &b.command != command
                    && self.live(b)
                    && b.when.may_overlap(when)
            })
            .map(|b| b.command.clone())
            .collect();
        found.into_iter().collect()
    }

    /// The user rebinds a command (`Some`) or removes its shortcut (`None`). All default and
    /// plugin bindings of the command are shadowed from now on; a new binding keeps the `when`
    /// and arguments of the first binding the command has, else it applies everywhere. Reserved chords are refused. The chord may be
    /// one another command uses: [`Keymap::conflicts`] then shows it, and the user's wins.
    pub fn rebind(&mut self, command: &CommandId, chord: Option<Chord>) -> Result<(), BindError> {
        self.rebind_taking(command, chord, true)
    }

    /// [`Keymap::rebind`]; `evict` false leaves the user's other commands on the chord alone.
    fn rebind_taking(
        &mut self,
        command: &CommandId,
        chord: Option<Chord>,
        evict: bool,
    ) -> Result<(), BindError> {
        if let Some(c) = &chord {
            c.check_assignable()?;
        }
        let template = self
            .bindings
            .iter()
            .find(|b| &b.command == command && b.source != Source::User)
            .or_else(|| self.bindings.iter().find(|b| &b.command == command))
            .map(|b| (b.args.clone(), b.when.clone()));
        let had = self
            .bindings
            .iter()
            .filter(|b| &b.command == command && b.source == Source::User)
            .count();
        if had == 0 {
            self.room()?;
        }
        self.bindings
            .retain(|b| !(&b.command == command && b.source == Source::User));
        match chord {
            Some(chord) => {
                self.unbound.remove(command);
                let (args, when) = template.unwrap_or_default();
                // Another command the user gave this chord loses it, as the newer choice wins:
                // two bindings of one source would make the lookup ambiguous and neither would
                // run. The loser is a removed shortcut, so a restart reads the same keymap.
                let mut losers = BTreeSet::new();
                self.bindings.retain(|b| {
                    let loses = evict
                        && b.source == Source::User
                        && b.chord == chord
                        && &b.command != command
                        && b.when.may_overlap(&when);
                    if loses {
                        losers.insert(b.command.clone());
                    }
                    !loses
                });
                for loser in losers {
                    if !self
                        .bindings
                        .iter()
                        .any(|b| b.source == Source::User && b.command == loser)
                    {
                        self.unbound.insert(loser);
                    }
                }
                self.bindings.push(Binding {
                    chord,
                    command: command.clone(),
                    args,
                    when,
                    source: Source::User,
                });
            }
            None => {
                self.unbound.insert(command.clone());
            }
        }
        self.refresh();
        Ok(())
    }

    /// Back to the defaults and plugin bindings for one command.
    pub fn reset(&mut self, command: &CommandId) {
        self.bindings
            .retain(|b| !(&b.command == command && b.source == Source::User));
        self.unbound.remove(command);
        self.refresh();
    }

    /// Drops all the user's changes.
    pub fn reset_all(&mut self) {
        self.bindings.retain(|b| b.source != Source::User);
        self.unbound.clear();
        self.refresh();
    }

    /// The live bindings of a command (for menus and the shortcut list): the user's, else the
    /// plugins', else the defaults'.
    pub fn bindings_for(&self, command: &CommandId) -> Vec<&Binding> {
        self.bindings
            .iter()
            .filter(|b| &b.command == command && self.live(b))
            .collect()
    }

    /// The chord a menu shows for a command: the first of [`Keymap::bindings_for`] that applies
    /// everywhere, else the first.
    pub fn chord_of(&self, command: &CommandId) -> Option<Chord> {
        let list = self.bindings_for(command);
        list.iter()
            .find(|b| b.when == When::always())
            .or(list.first())
            .map(|b| b.chord)
    }

    /// Whether the user removed the command's shortcut.
    pub fn is_unbound(&self, command: &CommandId) -> bool {
        self.unbound.contains(command)
    }

    /// Whether the command has none of the user's changes.
    pub fn is_default(&self, command: &CommandId) -> bool {
        !self.overridden.contains(command)
    }

    /// Every binding, in the order they were added.
    pub fn all(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// The user's changes as `command -> chord`; an empty text is a removed shortcut. Only the
    /// first user binding of a command is written; bindings made with [`Keymap::add`] that do
    /// not come from a rebind (own arguments or `when`) are not part of this form.
    pub fn user_overrides(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for b in self.bindings.iter().filter(|b| b.source == Source::User) {
            map.entry(b.command.to_string())
                .or_insert_with(|| b.chord.to_config_string());
        }
        for c in &self.unbound {
            map.insert(c.to_string(), String::new());
        }
        map
    }

    /// Applies `command -> chord` overrides (see [`Keymap::user_overrides`]). Lines that cannot
    /// be applied are returned and change nothing; the rest is applied. A command that has no
    /// binding yet (its plugin is not loaded) gets a user binding that applies everywhere.
    pub fn apply_overrides(&mut self, map: &BTreeMap<String, String>) -> Vec<OverrideIssue> {
        let mut issues = Vec::new();
        let issue = |key: &str, problem| OverrideIssue {
            key: key.chars().take(128).collect(),
            problem,
        };
        // A command without a binding (its module is off, its plugin not loaded) does not know its
        // `when`, which counts as everywhere: it is taken last and takes no chord from the others,
        // or a shortcut of a command that is here would be lost to one that is not.
        let known = |this: &Keymap, key: &str| {
            CommandId::parse(key).map_or(true, |c| this.bindings.iter().any(|b| b.command == c))
        };
        let (now, late): (Vec<_>, Vec<_>) = map.iter().partition(|(key, _)| known(self, key));
        let ordered = now
            .into_iter()
            .map(|(key, text)| (key, text, true))
            .chain(late.into_iter().map(|(key, text)| (key, text, false)));
        for (key, text, evict) in ordered {
            let Ok(command) = CommandId::parse(key) else {
                issues.push(issue(key, OverrideProblem::NotACommandId));
                continue;
            };
            let chord = if text.trim().is_empty() {
                None
            } else {
                match Chord::parse(text) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        issues.push(issue(key, OverrideProblem::BadChord(e)));
                        continue;
                    }
                }
            };
            match self.rebind_taking(&command, chord, evict) {
                Ok(()) => {}
                Err(BindError::Reserved(r)) => {
                    issues.push(issue(key, OverrideProblem::Reserved(r)))
                }
                Err(BindError::TooMany) => issues.push(issue(key, OverrideProblem::TooMany)),
            }
        }
        issues
    }
}

#[cfg(test)]
mod tests;
