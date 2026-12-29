// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Management" section of a relay on the "Remote access" settings page (below the
//! "Relays" section, for the relay whose "Management" button was clicked).
//!
//! Everything happens on a click: opening the section syncs that relay once, each button
//! sends one signed change and syncs again. "Activate management…" takes the relay's admin
//! code. The management part (queue, devices, invitations, settings, the verified log) is
//! shown only to Admins and Approvers; the queue also to Members while the team lets every
//! member approve devices.

use std::collections::BTreeMap;

use iced::widget::{column, row};
use iced::{Alignment, Element, Length};
use patina_link::team::{
    valid_name, Action, AdminCode, Features, MemberId, Role, State as TeamState, Status,
};
use zeroize::Zeroizing;

use super::ledger::Problem;
use super::view::{features_text, role_name, MemberRow, Snapshot};
use crate::i18n::{fill, tr};
use crate::present_view::text;
use crate::settings_pages::{
    button_of, error_hint, field, field_button, muted, note_hint, secret_row, section,
    segmented_of, setting, switch_with,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The id of the admin code field (keyboard focus).
pub const ADMIN_CODE_FIELD: &str = "remote-relay-admin-code";

/// What the application has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Sync this relay's management (status, log, queue).
    Sync(String),
    /// Activate management with an admin code (canonical form).
    Activate {
        relay: String,
        code: Zeroizing<String>,
    },
    /// Sign and append one change.
    Act { relay: String, action: Action },
    /// Switch one field of the settings or of a feature set to `on`: the action is made from
    /// the state it is signed on (see [`Toggle::action`]), never from the page's snapshot.
    Toggle {
        relay: String,
        toggle: Toggle,
        on: bool,
    },
    /// Create an invitation (Admin).
    Invite {
        relay: String,
        name: String,
        uses: u32,
        days: u32,
    },
}

/// A switch of the team settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKey {
    MembersCanApprove,
}

/// One switch of the "Management" part: a team setting, or one feature of a member's own set
/// or of the default set (`None`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Setting(SettingKey),
    Feature(Option<MemberId>, Features),
}

impl Toggle {
    /// The action that switches this field to `on` on `state` and leaves every other field as
    /// `state` has it (so a change another admin made meanwhile stays). The page showed the
    /// field as `!on`; when it is `on` already, or the member is gone, somebody changed it
    /// meanwhile: [`Problem::Changed`], and nothing is signed.
    pub fn action(&self, state: &TeamState, on: bool) -> Result<Action, Problem> {
        match *self {
            Toggle::Setting(SettingKey::MembersCanApprove) => {
                let mut settings = *state.settings();
                if settings.members_can_approve == on {
                    return Err(Problem::Changed);
                }
                settings.members_can_approve = on;
                Ok(Action::SetSettings { settings })
            }
            Toggle::Feature(member, bit) => {
                let default = state.settings().default_features;
                let current = match member {
                    // The stored override (or the default), also for blocked members, whose
                    // effective features are none – as the switches show it.
                    Some(id) => state
                        .member(&id)
                        .filter(|m| m.status != Status::Removed)
                        .ok_or(Problem::Changed)?
                        .features
                        .unwrap_or(default),
                    None => default,
                };
                if current.contains(bit) == on {
                    return Err(Problem::Changed);
                }
                let bits = if on {
                    current.bits() | bit.bits()
                } else {
                    current.bits() & !bit.bits()
                };
                let features = Features::from_bits(bits).ok_or(Problem::Protocol)?;
                Ok(Action::SetFeatures {
                    member,
                    features: Some(features),
                })
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The "Management" button of a relay row (again: closes it).
    Open(String),
    Refresh,
    ShowActivate(bool),
    Code(Zeroizing<String>),
    Activate,
    Approve(MemberId),
    Block(MemberId),
    Unblock(MemberId),
    /// "Remove…": asks first (final).
    Remove(MemberId),
    /// The confirmation's "Remove for good" (`true`) or "Cancel".
    ConfirmRemove(bool),
    Role(MemberId, Role),
    /// A member's feature (or the default's, `None`) switched.
    Feature(Option<MemberId>, Features, bool),
    /// Back to the default features.
    DefaultFeatures(MemberId),
    Setting(SettingKey, bool),
    Withdraw([u8; 8]),
    InviteName(String),
    InviteUses(String),
    InviteDays(String),
    CreateInvite,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The relay whose management is open.
    pub open: Option<String>,
    /// What the application last synced, per relay name.
    pub snapshots: BTreeMap<String, Snapshot>,
    pub activate_open: bool,
    /// The admin code being typed (wiped).
    pub code: Zeroizing<String>,
    /// A problem with the input (not from the relay).
    pub input_error: Option<String>,
    /// A new invitation: its label, uses and days (empty: 1 and 7).
    pub invite_name: String,
    pub invite_uses: String,
    pub invite_days: String,
    /// The member whose removal waits for the confirmation.
    pub confirm_remove: Option<MemberId>,
}

/// The ids of the invitation fields (keyboard focus).
pub const INVITE_NAME_FIELD: &str = "remote-relay-invite-name";
pub const INVITE_USES_FIELD: &str = "remote-relay-invite-uses";
pub const INVITE_DAYS_FIELD: &str = "remote-relay-invite-days";

/// A number field: empty → `default`; `None` outside `1..=max`.
fn number(text: &str, default: u32, max: u32) -> Option<u32> {
    match text.trim() {
        "" => Some(default),
        t => t.parse().ok().filter(|n| (1..=max).contains(n)),
    }
}

impl State {
    fn snapshot(&self) -> Option<(&String, &Snapshot)> {
        let relay = self.open.as_ref()?;
        self.snapshots.get(relay).map(|s| (relay, s))
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        let relay = self.open.clone();
        let act = |action: Action| relay.clone().map(|relay| Request::Act { relay, action });
        match msg {
            Msg::Open(name) => {
                // A typed admin code belongs to the relay it was typed for: never sent elsewhere.
                self.code = Zeroizing::default();
                if self.open.as_ref() == Some(&name) {
                    self.open = None;
                    return None;
                }
                self.open = Some(name.clone());
                self.activate_open = false;
                self.confirm_remove = None;
                self.input_error = None;
                return Some(Request::Sync(name));
            }
            Msg::Refresh => return relay.map(Request::Sync),
            Msg::ShowActivate(open) => {
                self.activate_open = open;
                self.input_error = None;
                if !open {
                    self.code = Zeroizing::default();
                }
            }
            Msg::Code(code) => self.code = code,
            Msg::Activate => {
                let relay = relay?;
                if self.snapshots.get(&relay).is_some_and(|s| s.busy) {
                    return None;
                }
                match AdminCode::parse(&self.code) {
                    Some(code) => {
                        self.input_error = None;
                        self.code = Zeroizing::default();
                        return Some(Request::Activate {
                            relay,
                            code: Zeroizing::new(code.as_str().to_owned()),
                        });
                    }
                    None => {
                        self.input_error = Some(
                            tr("This is not an admin code: 25 letters and digits, as patina-relay printed it.")
                                .to_owned(),
                        )
                    }
                }
            }
            Msg::Approve(member) => {
                let (_, snap) = self.snapshot()?;
                let pending = snap.pending.iter().find(|p| p.id == member)?;
                // The name goes into the signed log that every member reads: a device without a
                // usable name of its own gets its short fingerprint, which reads the same in
                // every language.
                let name = if valid_name(&pending.name) {
                    pending.name.clone()
                } else {
                    member.short()
                };
                return act(Action::Approve { member, name });
            }
            Msg::Block(member) => return act(Action::Block { member }),
            Msg::Unblock(member) => return act(Action::Unblock { member }),
            Msg::Remove(member) => {
                let (_, snap) = self.snapshot()?;
                if snap.may_remove(&member) {
                    self.confirm_remove = Some(member);
                }
            }
            Msg::ConfirmRemove(confirmed) => {
                let member = self.confirm_remove.take()?;
                let (_, snap) = self.snapshot()?;
                if confirmed && !snap.busy && snap.may_remove(&member) {
                    return act(Action::Remove { member });
                }
            }
            Msg::Role(member, role) => return act(Action::SetRole { member, role }),
            // Only the switched field travels: the job makes the action from the state it signs
            // on, so a change made meanwhile by another admin is neither reverted nor signed over.
            Msg::Feature(member, bit, on) => {
                return relay.map(|relay| Request::Toggle {
                    relay,
                    toggle: Toggle::Feature(member, bit),
                    on,
                })
            }
            Msg::DefaultFeatures(member) => {
                return act(Action::SetFeatures {
                    member: Some(member),
                    features: None,
                })
            }
            Msg::Setting(key, on) => {
                return relay.map(|relay| Request::Toggle {
                    relay,
                    toggle: Toggle::Setting(key),
                    on,
                })
            }
            Msg::Withdraw(id) => return act(Action::Withdraw { id }),
            Msg::InviteName(t) => self.invite_name = t,
            Msg::InviteUses(t) => self.invite_uses = t,
            Msg::InviteDays(t) => self.invite_days = t,
            Msg::CreateInvite => {
                let relay = relay?;
                let name = self.invite_name.trim().to_owned();
                let (Some(uses), Some(days)) = (
                    number(&self.invite_uses, 1, 1000),
                    number(&self.invite_days, 7, 365),
                ) else {
                    self.input_error = Some(tr("Uses: 1 to 1000; days: 1 to 365.").to_owned());
                    return None;
                };
                if !valid_name(&name) {
                    self.input_error =
                        Some(tr("Give the invitation a label (up to 64 characters).").to_owned());
                    return None;
                }
                self.input_error = None;
                self.invite_name.clear();
                return Some(Request::Invite {
                    relay,
                    name,
                    uses,
                    days,
                });
            }
        }
        None
    }
}

fn msg(m: Msg) -> Message {
    Message::RemotePaths(crate::remote::paths::page::Msg::Team(m))
}

/// The "Management" button of a relay row.
pub fn button<'a>(state: &State, relay: &str) -> Element<'a, Message> {
    let open = state.open.as_deref() == Some(relay);
    button_of(
        if open {
            tr("Close management")
        } else {
            tr("Management")
        },
        ButtonKind::Secondary,
        Some(msg(Msg::Open(relay.to_owned()))),
    )
}

/// A name in presentation mode: hidden like host names are.
fn shown_name(name: &str, i: usize) -> String {
    if crate::present_view::active() {
        fill(tr("Device {n}"), &[("n", &(i + 1).to_string())])
    } else {
        name.to_owned()
    }
}

/// A short fingerprint in presentation mode: hidden.
fn shown_id(short: &str) -> String {
    if crate::present_view::active() {
        "••••••••".to_owned()
    } else {
        short.to_owned()
    }
}

/// The section for the open relay (nothing when none is open).
pub fn section_of(state: &State) -> Option<Element<'_, Message>> {
    let relay = state.open.as_ref()?;
    let snap = state.snapshots.get(relay).cloned().unwrap_or_default();
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    rows.push(
        row![
            column![muted(status_line(&snap))].width(Length::Fill),
            button_of(
                if snap.busy {
                    tr("Syncing…")
                } else {
                    tr("Refresh")
                },
                ButtonKind::Secondary,
                (!snap.busy).then_some(msg(Msg::Refresh)),
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    if let Some(error) = &snap.error {
        rows.push(error_hint(error.clone()));
    }
    if let Some(g) = &snap.genesis {
        rows.push(muted(fill(
            tr("Management log fingerprint (pinned on first contact): {fingerprint}"),
            &[("fingerprint", g)],
        )));
    }
    activation(state, &snap, &mut rows);
    if snap.approves() {
        queue(&snap, &mut rows);
    }
    if snap.manages() {
        members(state, &snap, &mut rows);
        if snap.admin() {
            defaults(&snap, &mut rows);
        }
        invites(state, &snap, &mut rows);
        log(&snap, &mut rows);
    }
    let title = fill(tr("Management of “{relay}”"), &[("relay", relay)]);
    Some(section(Some(&title), rows))
}

fn status_line(snap: &Snapshot) -> String {
    use patina_link::team::wire::Membership;
    if !snap.known {
        return tr("Not synced yet.").to_owned();
    }
    if !snap.team {
        return tr("Management is not active at this relay.").to_owned();
    }
    let me = fill(tr("This device: {id}"), &[("id", &shown_id(&snap.me))]);
    let what = match (snap.membership, snap.role) {
        (Some(Membership::Active), Some(role)) => fill(
            tr("active, {role}; features: {features}"),
            &[
                ("role", role_name(role)),
                ("features", &features_text(snap.features)),
            ],
        ),
        (Some(Membership::Pending), _) => tr("waits for approval by the relay's admins").to_owned(),
        (Some(Membership::Blocked), _) => tr("blocked").to_owned(),
        (Some(Membership::Removed), _) => tr("removed").to_owned(),
        _ => tr("not a member").to_owned(),
    };
    format!("{me} · {what}")
}

fn activation<'a>(state: &'a State, snap: &Snapshot, rows: &mut Vec<Element<'a, Message>>) {
    if snap.admin() {
        return;
    }
    if !state.activate_open {
        rows.push(
            row![button_of(
                tr("Activate management…"),
                ButtonKind::Secondary,
                Some(msg(Msg::ShowActivate(true))),
            )]
            .into(),
        );
        return;
    }
    rows.push(muted(
        if snap.team {
            tr("Enter an admin code from patina-relay admin-code to become an admin. Every member sees in the log that an admin code was used.")
        } else {
            tr("Enter the admin code patina-relay init printed. This device becomes the relay's first admin; other devices then need an approval. Approved devices get every feature by default; you can change that below.")
        }
        .to_owned(),
    ));
    let can = !snap.busy && !state.code.trim().is_empty();
    rows.push(secret_row(
        ADMIN_CODE_FIELD,
        "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX",
        &state.code,
        true,
        |t| msg(Msg::Code(Zeroizing::new(t))),
        can.then_some(msg(Msg::Activate)),
        field_button(
            tr("Activate"),
            ButtonKind::Primary,
            can.then_some(msg(Msg::Activate)),
        ),
    ));
    if let Some(e) = &state.input_error {
        rows.push(error_hint(e.clone()));
    }
    rows.push(
        row![button_of(
            tr("Cancel"),
            ButtonKind::Secondary,
            Some(msg(Msg::ShowActivate(false))),
        )]
        .into(),
    );
}

fn heading<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_owned()).size(dim::font_ui()).into()
}

fn queue<'a>(snap: &Snapshot, rows: &mut Vec<Element<'a, Message>>) {
    rows.push(heading(tr("Waiting for approval")));
    if snap.pending.is_empty() {
        rows.push(muted(tr("No device is waiting.").to_owned()));
    }
    for (i, p) in snap.pending.iter().enumerate() {
        rows.push(
            row![
                column![muted(if p.name.is_empty() {
                    shown_id(&p.short)
                } else {
                    format!("{} · {}", shown_name(&p.name, i), shown_id(&p.short))
                })]
                .width(Length::Fill),
                button_of(
                    tr("Approve"),
                    ButtonKind::Primary,
                    (!snap.busy).then_some(msg(Msg::Approve(p.id))),
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        );
    }
}

fn member_label(snap: &Snapshot, m: &MemberRow, i: usize) -> String {
    let mut parts = Vec::new();
    if m.me {
        parts.push(tr("this device").to_owned());
    } else if !m.name.is_empty() && m.name != m.short {
        parts.push(shown_name(&m.name, i));
    }
    parts.push(shown_id(&m.short));
    // The trust state ("this device" is said already).
    if let Some(trust) = snap.trust.as_ref().filter(|_| !m.me) {
        parts.push(super::trust_page::label(&trust.of(&m.id)));
    }
    parts.push(role_name(m.role).to_owned());
    if m.status == Status::Blocked {
        parts.push(tr("blocked").to_owned());
    }
    parts.push(features_text(m.effective));
    parts.join(" · ")
}

fn members<'a>(state: &State, snap: &Snapshot, rows: &mut Vec<Element<'a, Message>>) {
    rows.push(heading(tr("Devices")));
    let admin = snap.admin();
    let can = !snap.busy;
    for (i, m) in snap.members.iter().enumerate() {
        let mut texts = column![muted(member_label(snap, m, i))].width(Length::Fill);
        if m.by_code {
            texts = texts.push(note_hint(
                tr("Made admin with the relay's admin code: the relay's operator can do this.")
                    .to_owned(),
            ));
        }
        let mut line = row![texts]
            .spacing(dim::space_m())
            .align_y(Alignment::Center);
        // Approvers may block plain members only; Admins anyone (the last Admin is protected
        // by the rules).
        let may_block = admin || m.role == Role::Member;
        if may_block && !m.me {
            line = line.push(match m.status {
                Status::Blocked => button_of(
                    tr("Unblock"),
                    ButtonKind::Secondary,
                    can.then_some(msg(Msg::Unblock(m.id))),
                ),
                _ => button_of(
                    tr("Block"),
                    ButtonKind::Secondary,
                    can.then_some(msg(Msg::Block(m.id))),
                ),
            });
        }
        if snap.may_remove(&m.id) {
            line = line.push(button_of(
                tr("Remove…"),
                ButtonKind::Secondary,
                can.then_some(msg(Msg::Remove(m.id))),
            ));
        }
        rows.push(line.into());
        if state.confirm_remove == Some(m.id) {
            remove_confirmation(snap, m, i, rows);
        }
        if !admin {
            continue;
        }
        let id = m.id;
        let roles = vec![
            (Role::Member, role_name(Role::Member).to_owned()),
            (Role::Approver, role_name(Role::Approver).to_owned()),
            (Role::Admin, role_name(Role::Admin).to_owned()),
        ];
        let mut controls = row![segmented_of(roles, m.role, move |r| msg(Msg::Role(id, r)))]
            .spacing(dim::space_m())
            .align_y(Alignment::Center);
        if m.role != Role::Admin {
            let own = m.features.unwrap_or(snap.settings.default_features);
            controls = controls.push(feature_switches(Some(id), own));
            if m.features.is_some() {
                controls = controls.push(button_of(
                    tr("Default"),
                    ButtonKind::Secondary,
                    can.then_some(msg(Msg::DefaultFeatures(id))),
                ));
            }
        }
        rows.push(controls.into());
    }
}

/// The question before a removal: it is final, and the device keeps what it downloaded.
fn remove_confirmation<'a>(
    snap: &Snapshot,
    m: &MemberRow,
    i: usize,
    rows: &mut Vec<Element<'a, Message>>,
) {
    let who = if m.name.is_empty() || m.name == m.short {
        shown_id(&m.short)
    } else {
        shown_name(&m.name, i)
    };
    let question = fill(
        tr("Remove {device} for good? This is final and cannot be undone. The device keeps everything it has already downloaded."),
        &[("device", &who)],
    );
    rows.push(text(question).size(dim::font_ui()).into());
    rows.push(
        row![
            button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(msg(Msg::ConfirmRemove(false))),
            ),
            button_of(
                tr("Remove for good"),
                ButtonKind::Danger,
                (!snap.busy).then_some(msg(Msg::ConfirmRemove(true))),
            ),
        ]
        .spacing(dim::space_m())
        .into(),
    );
}

fn feature_switches<'a>(member: Option<MemberId>, f: Features) -> Element<'a, Message> {
    let one = |label: &str, bit: Features| -> Element<'a, Message> {
        row![
            switch_with(f.contains(bit), move |on| msg(Msg::Feature(
                member, bit, on
            ))),
            text(label.to_owned()).size(dim::font_small()),
        ]
        .spacing(dim::space_xs())
        .align_y(Alignment::Center)
        .into()
    };
    row![
        one(tr("remote access"), Features::REMOTE),
        one(tr("session sharing"), Features::SHARE_SESSION),
        one(tr("sharing"), Features::SHARE_STORAGE),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center)
    .into()
}

fn defaults<'a>(snap: &Snapshot, rows: &mut Vec<Element<'a, Message>>) {
    let s = snap.settings;
    rows.push(setting(
        tr("Every member may approve devices").to_owned(),
        None,
        switch_with(s.members_can_approve, |on| {
            msg(Msg::Setting(SettingKey::MembersCanApprove, on))
        }),
    ));
    rows.push(setting(
        tr("Default features of approved devices").to_owned(),
        Some(
            tr("Admins always have every feature. A device's own switches override these.")
                .to_owned(),
        ),
        feature_switches(None, s.default_features),
    ));
}

fn invites<'a>(state: &'a State, snap: &Snapshot, rows: &mut Vec<Element<'a, Message>>) {
    rows.push(heading(tr("Invitations")));
    for i in &snap.invites {
        let mut line = row![column![muted(format!(
            "{} · {} · {}",
            shown_name(&i.name, 0),
            fill(tr("{count} uses"), &[("count", &i.uses.to_string())]),
            if i.withdrawn {
                tr("withdrawn").to_owned()
            } else {
                fill(tr("until {time}"), &[("time", &time_text(i.expires))])
            }
        ))]
        .width(Length::Fill)]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        if snap.admin() && !i.withdrawn {
            line = line.push(button_of(
                tr("Withdraw"),
                ButtonKind::Secondary,
                (!snap.busy).then_some(msg(Msg::Withdraw(i.id))),
            ));
        }
        rows.push(line.into());
    }
    if !snap.admin() {
        return;
    }
    if let Some(line) = &snap.invitation {
        if crate::present_view::active() {
            rows.push(note_hint(
                tr("The new invitation line is hidden while presentation mode is on.").to_owned(),
            ));
        } else {
            rows.push(note_hint(
                tr("Hand this line to the new device once (it adds the relay with it); Patina does not show it again.")
                    .to_owned(),
            ));
            rows.push(
                row![
                    column![text(line.0.to_string())
                        .size(dim::font_small())
                        .font(crate::fonts::TERMINAL_FONT)]
                    .width(Length::Fill),
                    button_of(
                        tr("Copy"),
                        ButtonKind::Secondary,
                        Some(Message::CopyText(line.0.to_string())),
                    ),
                ]
                .spacing(dim::space_m())
                .align_y(Alignment::Center)
                .into(),
            );
        }
    }
    let can = !snap.busy && !state.invite_name.trim().is_empty();
    rows.push(
        row![
            field(
                INVITE_NAME_FIELD,
                tr("Label, e.g. Laptop of Sam"),
                &state.invite_name,
                |t| msg(Msg::InviteName(t)),
                Length::FillPortion(3),
            ),
            field(
                INVITE_USES_FIELD,
                tr("Uses (1)"),
                &state.invite_uses,
                |t| msg(Msg::InviteUses(t)),
                Length::FillPortion(1),
            ),
            field(
                INVITE_DAYS_FIELD,
                tr("Days (7)"),
                &state.invite_days,
                |t| msg(Msg::InviteDays(t)),
                Length::FillPortion(1),
            ),
            button_of(
                tr("Create invitation"),
                ButtonKind::Primary,
                can.then_some(msg(Msg::CreateInvite)),
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    if let Some(e) = &state.input_error {
        if !state.activate_open {
            rows.push(error_hint(e.clone()));
        }
    }
}

/// Unix seconds as `yyyy-mm-dd hh:mm` (UTC).
pub fn time_text(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

fn log<'a>(snap: &Snapshot, rows: &mut Vec<Element<'a, Message>>) {
    rows.push(heading(tr("Log (verified, newest first)")));
    let presenting = crate::present_view::active();
    for r in snap.log.iter().take(200) {
        let actor = if presenting {
            shown_id(&r.actor)
        } else {
            r.actor.clone()
        };
        let what = if presenting {
            tr("(hidden while presenting)").to_owned()
        } else {
            r.text.clone()
        };
        rows.push(muted(format!(
            "#{} · {} UTC · {actor}: {what}",
            r.seq,
            time_text(r.time)
        )));
    }
    if snap.log.len() > 200 {
        rows.push(muted(fill(
            tr("… and {count} older entries"),
            &[("count", &(snap.log.len() - 200).to_string())],
        )));
    }
}
