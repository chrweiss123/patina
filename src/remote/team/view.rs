// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of one relay's management as the settings page shows it: [`Snapshot`], made from
//! a [`Slot`] after each sync. Members and waiting devices are identified by their access key
//! verifier: a short fingerprint plus the name from the log (`Approve { name }`); this
//! device is "this device".

use patina_link::team::wire::{Membership, PendingDevice, StatusReply};
use patina_link::team::{Action, Entry, Features, MemberId, Role, Settings, State, Status};
use patina_relay::codes::hex;

use super::ledger::Slot;
use crate::i18n::{fill, tr};
use crate::remote::paths::relays::{Mode, Relay};

/// A member as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub id: MemberId,
    /// The short fingerprint (16 hex digits).
    pub short: String,
    /// The name from the approval (empty for Admins by code and the first Admin).
    pub name: String,
    pub role: Role,
    pub status: Status,
    /// The member's own override (`None`: the default).
    pub features: Option<Features>,
    /// What it has in effect.
    pub effective: Features,
    /// This device.
    pub me: bool,
    /// Made Admin with the relay's admin code (the operator can do this).
    pub by_code: bool,
    /// Published a storage key.
    pub storage_key: bool,
}

/// A device in the approval queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRow {
    pub id: MemberId,
    pub short: String,
    pub name: String,
    pub since: u64,
}

/// An invitation the log recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteRow {
    pub id: [u8; 8],
    pub name: String,
    pub expires: u64,
    pub uses: u32,
    pub withdrawn: bool,
}

/// One readable row of the verified log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRow {
    pub seq: u64,
    pub time: u64,
    /// Who did it (name or short fingerprint; "this device").
    pub actor: String,
    /// What happened (translated).
    pub text: String,
}

/// A secret text for the page (an invitation line): wiped, never printed by `Debug`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretLine(pub zeroize::Zeroizing<String>);

impl std::fmt::Debug for SecretLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretLine(..)")
    }
}

/// The line `patina-relay invite` prints for Patina, for an invitation made here.
pub fn invitation_line(relay: &Relay, code: &str) -> String {
    let host = if relay.host.contains(':') {
        format!("[{}]", relay.host)
    } else {
        relay.host.clone()
    };
    let path = if relay.mode == Mode::Tls {
        ""
    } else {
        relay.path.as_str()
    };
    let fingerprint: String = relay
        .fingerprint
        .as_str()
        .chars()
        .filter(|c| *c != ':')
        .collect();
    format!(
        "patina-relay://{host}:{}{path}?mode={}&fp={fingerprint}&code={code}",
        relay.port,
        relay.mode.key()
    )
}

/// One relay's management for the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The relay has a team (management is active).
    pub team: bool,
    /// Synced at least once.
    pub known: bool,
    pub membership: Option<Membership>,
    pub role: Option<Role>,
    pub features: Features,
    /// This device's short fingerprint.
    pub me: String,
    pub members: Vec<MemberRow>,
    pub pending: Vec<PendingRow>,
    pub invites: Vec<InviteRow>,
    pub settings: Settings,
    /// Newest first.
    pub log: Vec<LogRow>,
    /// The pinned genesis as a fingerprint (groups of four hex digits, first 32 bytes).
    pub genesis: Option<String>,
    /// The last problem, translated.
    pub error: Option<String>,
    pub busy: bool,
    /// The verified log lets this device approve waiting devices (Admins, Approvers, and
    /// Members while "Every member may approve devices" is on): the relay's own rule.
    pub approver: bool,
    /// The invitation line just made (shown once).
    pub invitation: Option<SecretLine>,
    /// How this device sees each member (the end-to-end trust anchor).
    /// (`None`: not known yet; then no labels are shown.)
    pub trust: Option<super::trust::TrustSet>,
}

impl Snapshot {
    /// Whether the management part (queue, devices, settings, log) is shown: Admins and
    /// Approvers only.
    pub fn manages(&self) -> bool {
        self.team
            && self.membership == Some(Membership::Active)
            && self
                .role
                .is_some_and(|role| role_may(role, "relay.approve"))
    }

    /// Whether the approval queue (with its "Approve" buttons) is shown: to those who manage,
    /// and to Members while the team lets every member approve – the same rule the relay
    /// applies (`State::can_approve`). Nothing else of the management part goes with it.
    pub fn approves(&self) -> bool {
        self.team
            && self.membership == Some(Membership::Active)
            && (self.manages()
                || (self.approver && crate::rights_app::would_allow("relay.approve", None)))
    }

    /// Admin only: roles, features, settings, invitations.
    pub fn admin(&self) -> bool {
        self.manages()
            && self.role == Some(Role::Admin)
            && role_may(Role::Admin, "relay.admin.settings")
    }

    /// Whether "Remove…" is offered for `id`: Admins only, never for this device and never
    /// for the last active Admin (the rules refuse that).
    pub fn may_remove(&self, id: &MemberId) -> bool {
        let active_admin = |m: &MemberRow| m.role == Role::Admin && m.status == Status::Active;
        let admins = self.members.iter().filter(|m| active_admin(m)).count();
        self.admin()
            && role_may(Role::Admin, "relay.admin.remove")
            && self
                .members
                .iter()
                .find(|m| m.id == *id)
                .is_some_and(|m| !m.me && (!active_admin(m) || admins > 1))
    }

    /// Made from the slot after a sync.
    pub fn of(slot: &Slot) -> Self {
        let mut snap = Snapshot {
            busy: slot.busy,
            error: slot.problem.as_ref().map(|p| p.message()),
            genesis: slot.genesis.map(|g| fingerprint(&g)),
            invitation: slot.invitation.clone().map(SecretLine),
            ..Snapshot::default()
        };
        let me = slot.me;
        snap.me = me.map(|m| m.short()).unwrap_or_default();
        if let Some(status) = &slot.status {
            snap.known = true;
            snap.team = status.team;
            snap.membership = Some(status.membership);
            snap.role = status.role;
            snap.features = status.features;
        }
        let Some(ledger) = &slot.ledger else {
            return snap;
        };
        let state = ledger.state();
        snap.settings = *state.settings();
        snap.approver = me.is_some_and(|m| state.can_approve(&m));
        snap.members = state
            .members()
            .iter()
            .filter(|(_, m)| m.status != Status::Removed)
            .map(|(id, m)| MemberRow {
                id: *id,
                short: id.short(),
                name: m.name.clone(),
                role: m.role,
                status: m.status,
                features: m.features,
                effective: state.features_of(id),
                me: Some(*id) == me,
                by_code: m.admin_by_code.is_some(),
                storage_key: m.storage_key.is_some(),
            })
            .collect();
        snap.pending = slot.pending.iter().map(pending_row).collect();
        snap.invites = state
            .invites()
            .iter()
            .map(|(id, i)| InviteRow {
                id: *id,
                name: i.name.clone(),
                expires: i.expires,
                uses: i.uses,
                withdrawn: i.withdrawn,
            })
            .collect();
        snap.log = ledger
            .entries()
            .iter()
            .rev()
            .map(|e| log_row(state, e, me))
            .collect();
        snap
    }
}

fn pending_row(p: &PendingDevice) -> PendingRow {
    PendingRow {
        id: p.member,
        short: p.member.short(),
        name: p.name.clone(),
        since: p.since,
    }
}

/// The first 32 bytes of a hash in groups of four hex digits (as relay fingerprints are shown).
pub fn fingerprint(hash: &[u8; 48]) -> String {
    hash[..32].chunks(2).map(hex).collect::<Vec<_>>().join(":")
}

/// A member as named in texts: "this device", its name with the short fingerprint, or the
/// short fingerprint alone.
pub fn who(state: &State, id: &MemberId, me: Option<MemberId>) -> String {
    if Some(*id) == me {
        return tr("this device").to_owned();
    }
    match state.member(id).map(|m| m.name.as_str()) {
        // A device approved without a name of its own is named by its short fingerprint.
        Some(name) if !name.is_empty() && name != id.short() => {
            format!("{name} ({})", id.short())
        }
        _ => id.short(),
    }
}

/// Whether the relay's answer says this device is an Active member with neither remote access
/// nor session sharing: the relay refuses its forwarding then (`AccessDenied`).
pub fn forwarding_off(status: &StatusReply) -> bool {
    status.team
        && status.membership == Membership::Active
        && !status.features.contains(Features::REMOTE)
        && !status.features.contains(Features::SHARE_SESSION)
}

/// The relay status of an approved device whose admin left remote access and session sharing
/// off (the relay answers its forwarding with `AccessDenied`).
pub fn forwarding_off_text() -> String {
    fill(
        tr("Not connected: {why}"),
        &[(
            "why",
            tr("Your relay admin has not enabled remote access or session sharing for this device."),
        )],
    )
}

/// The id of the role in the rights catalogue.
fn role_id(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::Approver => "approver",
        Role::Member => "member",
    }
}

/// Whether the rights engine gives the relay role `right`. The relay's own log is the one that
/// decides what a member may do; the engine only takes away (the policy closes the relay's
/// management), so every use of this goes together with what the log says.
fn role_may(role: Role, right: &str) -> bool {
    crate::rights_app::role_allows(role_id(role), right)
}

/// The name of a role (translated).
pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::Admin => tr("Admin"),
        Role::Approver => tr("Approver"),
        Role::Member => tr("Member"),
    }
}

/// Features as a short list (translated): "remote access, session sharing, sharing".
pub fn features_text(f: Features) -> String {
    let mut parts = Vec::new();
    if f.contains(Features::REMOTE) {
        parts.push(tr("remote access"));
    }
    if f.contains(Features::SHARE_SESSION) {
        parts.push(tr("session sharing"));
    }
    if f.contains(Features::SHARE_STORAGE) {
        parts.push(tr("sharing"));
    }
    if parts.is_empty() {
        tr("no features").to_owned()
    } else {
        parts.join(", ")
    }
}

/// A readable row of the log (names as the state at the head knows them).
fn log_row(state: &State, e: &Entry, me: Option<MemberId>) -> LogRow {
    let w = |id: &MemberId| who(state, id, me);
    let text = match &e.action {
        Action::Genesis { .. } => tr("activated management (first admin)").to_owned(),
        Action::AdminByCode => {
            tr("became admin with the relay's admin code (issued by the operator)").to_owned()
        }
        Action::Approve { member, name } => fill(
            tr("approved {who} as “{name}”"),
            &[("who", &member.short()), ("name", name)],
        ),
        Action::SetRole { member, role } => fill(
            tr("made {who} {role}"),
            &[("who", &w(member)), ("role", role_name(*role))],
        ),
        Action::Block { member } => fill(tr("blocked {who}"), &[("who", &w(member))]),
        Action::Unblock { member } => fill(tr("unblocked {who}"), &[("who", &w(member))]),
        Action::Remove { member } => fill(tr("removed {who}"), &[("who", &w(member))]),
        Action::SetFeatures {
            member: Some(member),
            features,
        } => fill(
            tr("set the features of {who}: {features}"),
            &[
                ("who", &w(member)),
                (
                    "features",
                    &features.map_or_else(|| tr("default").to_owned(), features_text),
                ),
            ],
        ),
        Action::SetFeatures {
            member: None,
            features,
        } => fill(
            tr("set the default features: {features}"),
            &[(
                "features",
                &features_text(features.unwrap_or(Features::NONE)),
            )],
        ),
        Action::SetSettings { .. } => tr("changed the settings").to_owned(),
        Action::Invite { name, .. } => fill(tr("invited “{name}”"), &[("name", name)]),
        Action::Withdraw { id } => fill(tr("withdrew the invitation {id}"), &[("id", &hex(id))]),
        Action::StorageKey { .. } => tr("published its storage key").to_owned(),
        Action::Folder { .. } => tr("created or renamed a shared folder").to_owned(),
        Action::Rights { member, .. } => fill(
            tr("changed the folder rights of {who}"),
            &[("who", &w(member))],
        ),
        Action::FolderKey { recipient, .. } => fill(
            tr("handed a folder key to {who}"),
            &[("who", &w(recipient))],
        ),
        Action::Bind { .. } => tr("bound itself to its paired device").to_owned(),
    };
    LogRow {
        seq: e.seq,
        time: e.time,
        actor: w(&e.actor_id()),
        text,
    }
}
