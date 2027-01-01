// SPDX-License-Identifier: GPL-3.0-or-later
//! The catalogue: every built-in right with its default level per kind of subject.

use crate::model::{Level, Subject, SubjectKind};
use patina_ids::{valid_id, MsgRef, Right};
use std::collections::BTreeMap;

/// One right of the catalogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub right: Right,
    /// Fluent ids (`right-net-fetch-title`, `right-net-fetch-help`); the text is written by the
    /// owner of the wiring (see [`Catalog::msg_ids`]).
    pub title: MsgRef,
    pub help: MsgRef,
    /// Marked with a warning in the prompt and the install review.
    pub powerful: bool,
    /// Hands the subject what a pane shows (`pane.read`, `pane.selection`, `pane.host`).
    pub reads_panes: bool,
    /// The audit log may keep the resource (a name: host, channel, secret name). Not for text
    /// that can hold a secret, such as a command line.
    pub logs_resource: bool,
    /// Defaults of the kinds that have one level for all their subjects.
    pub user: Level,
    pub plugin: Level,
    pub ai: Level,
    pub script: Level,
    /// Defaults of a relay role (`admin`, `own`, `viewer`, ...); any other role gets `Deny`.
    pub roles: Vec<(String, Level)>,
    /// Kinds that can never be granted this right (grants for them are refused and ignored).
    pub ungrantable: Vec<SubjectKind>,
}

impl Entry {
    /// An entry with the Fluent ids derived from the right id.
    pub fn new(id: &str, user: Level, plugin: Level, ai: Level, script: Level) -> Self {
        let base = format!("right-{}", id.replace('.', "-"));
        Self {
            right: Right(id.to_owned()),
            title: MsgRef(format!("{base}-title")),
            help: MsgRef(format!("{base}-help")),
            powerful: false,
            reads_panes: false,
            logs_resource: false,
            user,
            plugin,
            ai,
            script,
            roles: Vec::new(),
            ungrantable: Vec::new(),
        }
    }

    /// The default level for this subject.
    pub fn default_level(&self, subject: &Subject) -> Level {
        match subject {
            Subject::User => self.user,
            Subject::Plugin(_) | Subject::Lua(_) => self.plugin,
            Subject::Ai { .. } => self.ai,
            Subject::Script { .. } => self.script,
            Subject::Relay { role } => self
                .roles
                .iter()
                .find(|(r, _)| r == role)
                .map_or(Level::Deny, |(_, l)| *l),
        }
    }

    /// The default level of a kind. For `Relay` it is `Deny`: it depends on the role.
    pub fn default_for_kind(&self, kind: SubjectKind) -> Level {
        match kind {
            SubjectKind::User => self.user,
            SubjectKind::Plugin | SubjectKind::Lua => self.plugin,
            SubjectKind::Ai => self.ai,
            SubjectKind::Script => self.script,
            SubjectKind::Relay => Level::Deny,
        }
    }

    pub fn grantable_to(&self, kind: SubjectKind) -> bool {
        !self.ungrantable.contains(&kind)
    }
}

/// Why an entry was refused by [`Catalog::add`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogError {
    BadId(String),
    Duplicate(String),
}

/// All rights the engine knows. A request for another right is refused.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    entries: BTreeMap<Right, Entry>,
}

impl Catalog {
    /// Adds the right of a module that the built-in list lacks (the id must be new).
    pub fn add(&mut self, e: Entry) -> Result<(), CatalogError> {
        if !valid_id(e.right.as_str()) {
            return Err(CatalogError::BadId(e.right.0));
        }
        if self.entries.contains_key(&e.right) {
            return Err(CatalogError::Duplicate(e.right.0));
        }
        self.entries.insert(e.right.clone(), e);
        Ok(())
    }

    pub fn get(&self, right: &Right) -> Option<&Entry> {
        self.entries.get(right)
    }

    /// In id order.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    /// Every title and help id, for the files of the `.ftl` writers.
    pub fn msg_ids(&self) -> Vec<MsgRef> {
        self.entries()
            .flat_map(|e| [e.title.clone(), e.help.clone()])
            .collect()
    }

    /// Whether a plugin with these rights is "powerful" (marked everywhere): it can read a
    /// terminal (`reads_panes`) and also type into one, reach the network or publish data
    /// (what it read may leave through them). The rule of plugin API 3 to 5.
    pub fn powerful_set<'a>(&self, rights: impl IntoIterator<Item = &'a Right>) -> bool {
        let (mut read, mut out) = (false, false);
        for r in rights {
            read |= self.get(r).is_some_and(|e| e.reads_panes);
            out |= matches!(
                r.as_str(),
                "pane.send" | "net.fetch" | "data.channel.publish"
            );
        }
        read && out
    }

    /// The built-in rights.
    pub fn builtin() -> Self {
        let mut c = Catalog::default();
        for row in ROWS {
            let mut e = Entry::new(row.0, row.1, row.2, row.3, row.4);
            e.powerful = row.5 & POWERFUL != 0;
            e.reads_panes = row.5 & READS != 0;
            e.logs_resource = row.5 & NAMED != 0;
            if row.5 & NO_PLUGIN != 0 {
                e.ungrantable
                    .extend([SubjectKind::Plugin, SubjectKind::Lua]);
            }
            if row.5 & USER_ONLY != 0 {
                e.ungrantable.extend([
                    SubjectKind::Plugin,
                    SubjectKind::Lua,
                    SubjectKind::Ai,
                    SubjectKind::Script,
                    SubjectKind::Relay,
                ]);
            }
            e.roles = row.6.iter().map(|(r, l)| ((*r).to_owned(), *l)).collect();
            // Rows are unique by the test `ids_are_unique`; `add` would only fail on a typo.
            c.entries.insert(e.right.clone(), e);
        }
        c
    }
}

const POWERFUL: u8 = 1;
const READS: u8 = 2;
const NAMED: u8 = 4;
const NO_PLUGIN: u8 = 8;
const USER_ONLY: u8 = 16;

use Level::{Allow as A, Ask as K, AskEach as E, Deny as D};

type Roles = &'static [(&'static str, Level)];
const NO_ROLES: Roles = &[];
const ADMIN: Roles = &[("admin", A)];
const ADMIN_APPROVER: Roles = &[("admin", A), ("approver", A)];
const OWN: Roles = &[("own", A)];
const OWN_TRUSTED: Roles = &[("own", A), ("trusted", E)];
const OWN_TRUSTED_GUEST: Roles = &[("own", A), ("trusted", E), ("guest", E)];
const SHARE_VIEW: Roles = &[("own", A), ("trusted", E), ("guest", E), ("viewer", A)];

/// id, user, plugin and Lua, ai, script, flags, relay roles.
type Row = (&'static str, Level, Level, Level, Level, u8, Roles);

#[rustfmt::skip]
const ROWS: &[Row] = &[
    // The 12 dock points of the architecture page (a plugin asks at install; undeclared: ask).
    ("dock.sidebar",     A, K, D, D, 0, NO_ROLES),
    ("dock.pane",        A, K, D, D, 0, NO_ROLES),
    ("dock.pane.header", A, K, D, D, 0, NO_ROLES),
    ("dock.pane.footer", A, K, D, D, 0, NO_ROLES),
    ("dock.mark",        A, K, D, D, 0, NO_ROLES),
    ("dock.hover",       A, K, D, D, 0, NO_ROLES),
    ("dock.menu",        A, K, D, D, 0, NO_ROLES),
    ("dock.command",     A, K, D, D, 0, NO_ROLES),
    ("dock.topbar",      A, K, D, D, 0, NO_ROLES),
    ("dock.statusbar",   A, K, D, D, 0, NO_ROLES),
    ("dock.settings",    A, K, D, D, 0, NO_ROLES),
    // Plugin API 7.1: a plugin opens its own sidebar view without a click of the user.
    ("dock.open",        A, K, D, D, 0, NO_ROLES),
    ("data.channel.publish", A, K, D, D, POWERFUL | NAMED, NO_ROLES),
    // Events a plugin or script may receive (`Output` never carries text).
    ("events.pane",    A, K, D, D, 0, NO_ROLES),
    ("events.focus",   A, K, D, D, 0, NO_ROLES),
    ("events.host",    A, K, D, D, 0, NO_ROLES),
    ("events.block",   A, K, D, D, 0, NO_ROLES),
    ("events.cwd",     A, K, D, D, 0, NO_ROLES),
    ("events.prompt",  A, K, D, D, 0, NO_ROLES),
    ("events.output",  A, K, D, D, 0, NO_ROLES),
    ("events.setting", A, A, D, D, 0, NO_ROLES),
    ("events.module",  A, A, D, D, 0, NO_ROLES),
    ("events.custom",  A, K, D, D, 0, NO_ROLES),
    // Panes.
    ("pane.read",      A, K, D, D, READS, NO_ROLES),
    ("pane.selection", A, K, D, D, READS, NO_ROLES),
    ("pane.host",      A, K, D, D, READS, NO_ROLES),
    ("pane.send",      A, E, D, D, POWERFUL, NO_ROLES),
    ("commands.invoke", A, K, D, D, NAMED, NO_ROLES),
    // Plugin API 7.1: a plugin starts a command of Patina; the user confirms each run on a card
    // that names the command and its arguments. "Risky" commands (they take text, reach a host or
    // type into a pane) can be confirmed for one run only.
    ("commands.patina",       A, K, D, D, NAMED, NO_ROLES),
    ("commands.patina.risky", A, E, D, D, POWERFUL | NAMED, NO_ROLES),
    // Plugin API 7.1: the user picks one file in a dialog of Patina; the plugin gets only that file.
    ("files.dialog",    A, K, D, D, NAMED, NO_ROLES),
    // Clipboard, notifications, store, network.
    ("clipboard.write",   A, K, D, D, 0, NO_ROLES),
    ("clipboard.history", A, D, D, D, USER_ONLY, NO_ROLES),
    ("notify.toast",   A, A, D, D, 0, NO_ROLES),
    ("store.use",      A, A, D, D, 0, NO_ROLES),
    ("net.fetch",      A, K, D, D, POWERFUL | NAMED, NO_ROLES),
    ("net.token",      A, K, D, D, POWERFUL | NAMED, NO_ROLES),
    ("rules.suggest", A, K, D, D, 0, NO_ROLES),
    ("rules.auto",    A, D, D, D, USER_ONLY, NO_ROLES),
    ("rules.plugin",  A, D, D, D, USER_ONLY, NO_ROLES),
    // Never granted to plugins (files and programs of API 3 to 5).
    ("fs.read",  A, D, K, D, NO_PLUGIN | NAMED, NO_ROLES),
    ("exec.run", A, D, D, D, POWERFUL | USER_ONLY, NO_ROLES),
    // Secrets (script access: Free = Allow, Confirm = AskEach, Blocked = Deny).
    ("secrets.read",   A, E, D, E, POWERFUL | NAMED, NO_ROLES),
    ("secrets.list",   A, K, D, D, NAMED, NO_ROLES),
    // The AI: assistant and the five levels of the agent.
    ("ai.chat",            A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("ai.agent.read",      A, D, A, D, 0, NO_ROLES),
    ("ai.agent.suggest",   A, D, A, D, 0, NO_ROLES),
    ("ai.agent.confirm",   A, D, E, D, POWERFUL, NO_ROLES),
    ("ai.agent.allowlist", A, D, D, D, POWERFUL, NO_ROLES),
    ("ai.agent.autonomous", A, D, D, D, POWERFUL, NO_ROLES),
    // Plugins, repositories, updates.
    ("plugin.install",    A, D, D, D, USER_ONLY, NO_ROLES),
    ("plugin.run",        A, D, D, D, USER_ONLY, NO_ROLES),
    ("plugin.trust.repo", A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("plugin.trust.key",  A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("plugin.repo.use",   A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("plugin.repo.add",   A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("updates.check",   A, D, D, D, USER_ONLY, NO_ROLES),
    ("updates.install", A, D, D, D, USER_ONLY, NO_ROLES),
    // Features the policy can switch off for everybody.
    ("tunnel.start",   A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("tunnel.listen",  A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("vpn.import",     A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("vpn.start",      A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("vpn.endpoint",   A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("input.history.file",   A, D, D, D, USER_ONLY, NO_ROLES),
    ("input.history.memory", A, D, D, D, USER_ONLY, NO_ROLES),
    ("evidence.record", A, D, D, D, USER_ONLY, NO_ROLES),
    ("session.persist", A, D, D, D, USER_ONLY, NO_ROLES),
    ("ssh.share",       A, D, D, D, USER_ONLY, NO_ROLES),
    ("ssh.state",       A, D, D, D, USER_ONLY, NO_ROLES),
    ("tmux.connect",    A, D, D, D, USER_ONLY, NO_ROLES),
    ("library.use",     A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    // Remote access, sharing, relays.
    ("remote.relay.connect", A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("remote.direct",        A, D, D, D, USER_ONLY, NO_ROLES),
    ("remote.pair",          A, D, D, D, NAMED | USER_ONLY, NO_ROLES),
    ("remote.view",              A, D, D, D, 0, OWN_TRUSTED_GUEST),
    ("remote.type",              A, D, D, D, POWERFUL, OWN_TRUSTED),
    ("remote.sessions.existing", A, D, D, D, 0, OWN),
    ("remote.sessions.new",      A, D, D, D, POWERFUL, OWN),
    ("remote.files",             A, D, D, D, POWERFUL, OWN),
    ("share.start",   A, D, D, D, USER_ONLY, NO_ROLES),
    ("share.guest",   A, D, D, D, USER_ONLY, NO_ROLES),
    ("share.flagged", A, D, D, D, USER_ONLY, NO_ROLES),
    ("share.view",    A, D, D, D, 0, SHARE_VIEW),
    ("share.type",    A, D, D, D, POWERFUL, OWN_TRUSTED),
    ("relay.admin.roles",    A, D, D, D, POWERFUL, ADMIN),
    ("relay.admin.settings", A, D, D, D, 0, ADMIN),
    ("relay.admin.features", A, D, D, D, 0, ADMIN),
    ("relay.admin.invite",   A, D, D, D, 0, ADMIN),
    ("relay.admin.remove",   A, D, D, D, POWERFUL, ADMIN),
    ("relay.approve", A, D, D, D, 0, ADMIN_APPROVER),
    ("relay.block",   A, D, D, D, 0, ADMIN_APPROVER),
    ("relay.use.remote",  A, D, D, D, 0, ADMIN),
    ("relay.use.session", A, D, D, D, 0, ADMIN),
    ("relay.use.storage", A, D, D, D, 0, ADMIN),
    // Folder rights come from grants on the folder (no role has them: a role never brings keys).
    ("relay.folder.read",   A, D, D, D, NAMED, NO_ROLES),
    ("relay.folder.write",  A, D, D, D, NAMED, NO_ROLES),
    ("relay.folder.manage", A, D, D, D, NAMED | POWERFUL, NO_ROLES),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_valid_and_the_page_rights_are_there() {
        let c = Catalog::builtin();
        assert_eq!(c.entries().count(), ROWS.len(), "a duplicate id in ROWS");
        for row in ROWS {
            assert!(valid_id(row.0), "{}", row.0);
        }
        for r in [
            "dock.sidebar",
            "dock.pane",
            "dock.pane.header",
            "dock.pane.footer",
            "dock.mark",
            "dock.hover",
            "dock.menu",
            "dock.command",
            "dock.topbar",
            "dock.statusbar",
            "dock.settings",
            "data.channel.publish",
            "events.pane",
            "secrets.read",
            "ai.agent.autonomous",
            "relay.approve",
        ] {
            assert!(c.get(&Right(r.into())).is_some(), "{r}");
        }
    }

    #[test]
    fn message_ids_are_fluent_ids_and_unique() {
        let c = Catalog::builtin();
        let ids = c.msg_ids();
        let mut seen = std::collections::BTreeSet::new();
        for m in &ids {
            let s = m.as_str();
            assert!(s.starts_with(|ch: char| ch.is_ascii_lowercase()), "{s}");
            assert!(
                s.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'-'
                    || b == b'_'),
                "{s}"
            );
            assert!(seen.insert(s.to_owned()), "{s}");
        }
        assert_eq!(ids.len(), c.entries().count() * 2);
    }

    #[test]
    fn delegates_never_get_a_default_allow_for_anything_outward() {
        // Plugin, Lua, AI and scripts start without a free pass on what reads, sends or leaves.
        for e in Catalog::builtin().entries() {
            if e.reads_panes || e.powerful {
                for l in [e.plugin, e.ai, e.script] {
                    assert!(l != Level::Allow, "{}", e.right);
                }
            }
        }
    }

    #[test]
    fn user_only_rights_are_not_grantable_to_others() {
        let c = Catalog::builtin();
        let e = c.get(&Right("tunnel.start".into())).unwrap();
        assert!(
            e.grantable_to(SubjectKind::User)
                && !e.grantable_to(SubjectKind::Plugin)
                && !e.grantable_to(SubjectKind::Script)
        );
        let e = c.get(&Right("fs.read".into())).unwrap();
        assert!(e.grantable_to(SubjectKind::Ai) && !e.grantable_to(SubjectKind::Lua));
    }

    #[test]
    fn add_refuses_duplicates_and_bad_ids() {
        let mut c = Catalog::builtin();
        assert_eq!(
            c.add(Entry::new("net.fetch", A, A, A, A)),
            Err(CatalogError::Duplicate("net.fetch".into()))
        );
        assert!(matches!(
            c.add(Entry::new("Bad Id", A, A, A, A)),
            Err(CatalogError::BadId(_))
        ));
        assert!(c.add(Entry::new("broadcast.send", A, E, D, D)).is_ok());
    }

    #[test]
    fn rights_nothing_ever_checked_are_gone() {
        let c = Catalog::builtin();
        for dead in [
            "ioc.enrich",
            "events.rule",
            "pane.git",
            "notify.desktop",
            "inventory.provide",
            "snippets.read",
            "plugin.fs",
            "data.channel.read",
        ] {
            assert!(c.get(&Right(dead.into())).is_none(), "{dead}");
        }
    }

    #[test]
    fn powerful_set_is_the_rule_of_api_3_to_5() {
        let c = Catalog::builtin();
        let r = |s: &str| Right(s.into());
        assert!(c.powerful_set(&[r("pane.read"), r("pane.send")]));
        assert!(c.powerful_set(&[r("net.fetch"), r("pane.selection")]));
        assert!(c.powerful_set(&[r("pane.host"), r("data.channel.publish")]));
        assert!(!c.powerful_set(&[r("pane.read"), r("dock.command")]));
        assert!(!c.powerful_set(&[r("pane.send"), r("net.fetch")]));
        assert!(!c.powerful_set(&[r("clipboard.write"), r("net.fetch")]));
        assert!(!c.powerful_set(&[r("data.channel.publish")]));
    }
}
