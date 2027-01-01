// SPDX-License-Identifier: GPL-3.0-or-later
//! The types of the engine: subjects, levels, requests, decisions, policy, audit lines.

use crate::pattern::RightPattern;
use patina_ids::{PluginId, Right};
use serde::{Deserialize, Serialize};

/// Who asks.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Subject {
    /// The person at the keyboard (menus, palette, shortcuts, the settings).
    User,
    /// A WebAssembly plugin.
    Plugin(PluginId),
    /// A Lua script of a plugin (same rights, own grants).
    Lua(PluginId),
    /// The AI assistant or agent.
    Ai { agent: String },
    /// A program that asks Patina over the local socket (`patina secret get`).
    Script { name: String },
    /// A remote party: a member of a relay (`admin`, `approver`, `member`), a paired device
    /// (`own`, `trusted`, `guest`) or a viewer of a shared pane (`viewer`).
    Relay { role: String },
}

/// The kind of a subject: what defaults and "can it be asked" depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SubjectKind {
    User,
    Plugin,
    Lua,
    Ai,
    Script,
    Relay,
}

impl SubjectKind {
    pub const ALL: [SubjectKind; 6] = [
        SubjectKind::User,
        SubjectKind::Plugin,
        SubjectKind::Lua,
        SubjectKind::Ai,
        SubjectKind::Script,
        SubjectKind::Relay,
    ];

    /// Whether the GUI can show a prompt to the user for this kind. Scripts and remote parties
    /// cannot wait at a prompt of the engine: they get `Deny`, and the app may run its own
    /// approval (the secrets card, the device card) and then grant once.
    pub fn can_ask(self) -> bool {
        !matches!(self, SubjectKind::Script | SubjectKind::Relay)
    }
}

impl Subject {
    pub fn kind(&self) -> SubjectKind {
        match self {
            Subject::User => SubjectKind::User,
            Subject::Plugin(_) => SubjectKind::Plugin,
            Subject::Lua(_) => SubjectKind::Lua,
            Subject::Ai { .. } => SubjectKind::Ai,
            Subject::Script { .. } => SubjectKind::Script,
            Subject::Relay { .. } => SubjectKind::Relay,
        }
    }
}

/// Whom a grant is for: one subject, or every subject of a kind (a global level such as the
/// script access level of the secrets, which a grant of one subject overrides).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Who {
    Subject(Subject),
    Kind(SubjectKind),
}

impl From<Subject> for Who {
    fn from(s: Subject) -> Who {
        Who::Subject(s)
    }
}
impl From<SubjectKind> for Who {
    fn from(k: SubjectKind) -> Who {
        Who::Kind(k)
    }
}

/// How much is allowed, ordered by strictness: the larger one is the stricter and wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Without asking.
    Allow,
    /// Ask; the answer may last for this one use, the session or for good.
    Ask,
    /// Ask at every use; an answer never lasts longer than that use.
    AskEach,
    /// Never.
    Deny,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Allow, Level::Ask, Level::AskEach, Level::Deny];

    /// The id in files: `allow`, `ask`, `ask_each`, `deny`.
    pub fn id(self) -> &'static str {
        match self {
            Level::Allow => "allow",
            Level::Ask => "ask",
            Level::AskEach => "ask_each",
            Level::Deny => "deny",
        }
    }

    pub fn from_id(id: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.id() == id)
    }
}

/// How long an answer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// For the next use only (consumed by [`crate::Engine::check`]).
    Once,
    /// Until [`crate::Engine::end_session`] (the app calls it when Patina starts and ends).
    Session,
    /// Stored by the app and restored at the next start.
    Always,
}

/// A question to the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub subject: Subject,
    pub right: Right,
    /// What the right is used on: a host (`api.example.com:443`), a secret's name, a channel, a
    /// folder, a command id. Grants and policy lists can name it.
    pub resource: Option<String>,
    /// The reason the subject gives, shown in the prompt. Never logged.
    pub why: Option<String>,
}

impl Request {
    pub fn new(subject: Subject, right: &str) -> Self {
        Self {
            subject,
            right: Right(right.to_owned()),
            resource: None,
            why: None,
        }
    }

    pub fn on(mut self, resource: &str) -> Self {
        self.resource = Some(resource.to_owned());
        self
    }

    pub fn because(mut self, why: &str) -> Self {
        self.why = Some(why.to_owned());
        self
    }
}

/// Why a request is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// The right is not in the catalogue.
    UnknownRight,
    /// A `deny` pattern of the policy covers it.
    PolicyDeny,
    /// A policy list (`only`) names other resources, or none, or the request names none.
    ResourceNotAllowed,
    /// A policy list (`never`) names this resource.
    ResourceForbidden,
    /// A ceiling of the policy is `Deny`.
    Ceiling,
    /// The user (or the app for the user) denied it with a grant.
    Denied,
    /// Nothing allows it: the default level of this kind of subject is `Deny`.
    Default,
    /// An answer is needed, but this subject cannot be asked. The app may ask in its own way
    /// (the secrets card, the device card) and then grant `Allow` with `Scope::Once`.
    NotAskable(Level),
}

/// What the GUI shows when the decision is `Ask`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub subject: Subject,
    pub right: Right,
    pub resource: Option<String>,
    pub why: Option<String>,
    /// `Ask` or `AskEach`.
    pub level: Level,
    /// The answers the GUI may offer for "yes" (`Once` only for `AskEach`).
    pub scopes: Vec<Scope>,
    /// The right is marked powerful in the catalogue: show a warning.
    pub powerful: bool,
}

/// The answer of the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(Reason),
    Ask(Prompt),
}

impl Decision {
    pub fn outcome(&self) -> Outcome {
        match self {
            Decision::Allow => Outcome::Allow,
            Decision::Deny(r) => Outcome::Deny(*r),
            Decision::Ask(_) => Outcome::Ask,
        }
    }
}

/// What the audit log keeps of a decision or a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Allow,
    Ask,
    Deny(Reason),
    /// A grant was made.
    Granted(Level, Scope),
    /// A grant was removed.
    Revoked,
}

/// One line of the audit log. It holds names, never values: the resource only for rights that
/// the catalogue marks as named resources (`logs_resource`), cut to 200 characters; never the
/// reason text (`why`), a prompt or a command line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audit {
    /// Seconds since the epoch, as the app gave them.
    pub time: u64,
    pub subject: Subject,
    pub right: Right,
    pub resource: Option<String>,
    pub outcome: Outcome,
}

/// The rules of the system policy. A rule applies to every subject, the user included, and only
/// takes away. The file format is read by the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Rights nobody gets, whatever is granted.
    pub deny: Vec<RightPattern>,
    /// The most permissive level a right may have. Of several matching ceilings the most
    /// specific pattern counts (an exact id can lift `dock.*` for one right); of equal ones the
    /// stricter.
    pub ceiling: Vec<(RightPattern, Level)>,
    /// The user cannot change these rights: grants for them are refused and ignored.
    pub lock: Vec<RightPattern>,
    /// Resources a right may be used on (servers, providers, relays, URLs). Without a matching
    /// entry anything goes; an empty list allows nothing. All matching entries must agree. A
    /// request without a resource is refused. Entries: see [`crate::resource_matches`].
    pub only: Vec<(RightPattern, Vec<String>)>,
    /// Resources a right is never used on (forbidden relays).
    pub never: Vec<(RightPattern, Vec<String>)>,
}

impl Policy {
    /// What Patina 2.x did with a policy file it could not read: every feature the policy can
    /// switch off is off. (The relay, device and share rights of other parties go with them.)
    pub fn strictest() -> Self {
        let deny = [
            "plugin.*",
            "rules.*",
            "updates.*",
            "tunnel.*",
            "input.history.*",
            "evidence.record",
            "session.persist",
            "ssh.share",
            "ssh.state",
            "tmux.connect",
            "clipboard.history",
            "ai.*",
            "vpn.*",
            "remote.*",
            "share.*",
            "relay.*",
            "library.*",
        ];
        Self {
            deny: deny
                .iter()
                .filter_map(|p| RightPattern::parse(p).ok())
                .collect(),
            ..Self::default()
        }
    }
}
