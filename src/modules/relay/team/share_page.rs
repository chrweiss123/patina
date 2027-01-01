// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Relay library" sections of the team library page: per relay where this device is an
//! Active member with sharing, the folder tree with its sync status, the objects (take one
//! into the own snippets or runbooks, delete), "Share here" for an own snippet or runbook,
//! new folders and the rights editor — each offered only to those the verified log allows.
//! Everything the page cannot do itself goes to the application as a [`Request`]
//! (`share_app.rs`).

use std::collections::BTreeSet;

use iced::widget::{column, row, space};
use iced::{Alignment, Element, Length};
use patina_link::team::crypto::Kind;
use patina_link::team::{FolderId, MemberId, ObjectId, Rights, Role};

use super::share::{rights_label, Content, FolderView, ItemView, Library, Op, RightsRow};
use super::trust::{NewDevice, TrustSet};
use super::trust_page;
use crate::i18n::{count_text, fill, tr};
use crate::present_view::text;
use crate::settings_library::Msg as LibraryMsg;
use crate::settings_pages::{
    button_of, choice_pick, confirm_row, error_hint, field, muted, note_hint, section,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The id of the name field (keyboard focus).
pub const NAME_FIELD: &str = "relay-library-name";
/// The most objects listed per folder.
const MAX_LISTED: usize = 200;

/// What a relay's row can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// Not synced yet.
    Unknown,
    /// No active membership with sharing.
    NoSharing,
    Ready,
}

/// One relay as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayRow {
    pub name: String,
    pub access: Access,
    pub busy: bool,
    pub notice: Option<Notice>,
    pub library: Option<Library>,
    /// Folders with a conflict copy since the last sync by hand.
    pub conflicts: BTreeSet<FolderId>,
    /// The rights editor of the open folder (when one is open for this relay).
    pub rights: Vec<RightsRow>,
    /// How this device sees each member (the end-to-end trust anchor).
    pub trust: TrustSet,
    /// Members not checked by this device that may read a folder (not hidden by "Not now").
    pub new_devices: Vec<NewDevice>,
    /// This device is an Admin and trusts no other member yet: the first-steps hint.
    pub first_steps: bool,
}

/// Which form is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormKind {
    /// A new folder (root without a folder, else a subfolder).
    Folder,
    /// Share an own item into the folder.
    Share,
    /// The rights editor.
    Rights,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub relay: String,
    pub folder: Option<FolderId>,
    pub kind: FormKind,
}

/// An own snippet or runbook that can be shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub kind: Kind,
    /// The snippet's name or the runbook's file name.
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub relays: Vec<RelayRow>,
    pub form: Option<Form>,
    /// The name typed for a new folder.
    pub name: String,
    pub candidates: Vec<Candidate>,
    pub pick: usize,
    /// An object waiting for the confirmation of its delete.
    pub confirm: Option<(String, ObjectId)>,
    /// A new device whose confirmation is open: relay, the folder of the banner, member.
    pub confirm_device: Option<(String, FolderId, MemberId)>,
}

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Sync by hand (also clears the conflict marks).
    Sync(String),
    /// A sharing step built by the page.
    Op(String, Op),
    /// Share the own item `candidate` into `folder` (a new version when the folder holds an
    /// object of that kind and name).
    Share {
        relay: String,
        folder: FolderId,
        candidate: Candidate,
    },
    /// Take an object into the own snippets or runbooks.
    Take { relay: String, object: ObjectId },
    /// The own items are needed (the share form opened).
    Candidates,
    /// Hide a new device's banners until Patina restarts.
    NotNow { relay: String, member: MemberId },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Name(String),
    /// Open (or close, when it is open) a form.
    Open(Form),
    Pick(usize),
    Create,
    AskDelete(String, ObjectId),
    CancelDelete,
    ConfirmDelete,
    /// Open the confirmation of a new device (from its banner in a folder).
    AskConfirmDevice(String, FolderId, MemberId),
    CancelConfirmDevice,
    ConfirmDevice,
    Do(Request),
}

impl State {
    pub fn relay(&self, name: &str) -> Option<&RelayRow> {
        self.relays.iter().find(|r| r.name == name)
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Name(name) => self.name = name,
            Msg::Open(form) => {
                let share = form.kind == FormKind::Share;
                if self.form.as_ref() == Some(&form) {
                    self.form = None;
                } else {
                    self.form = Some(form);
                    self.name.clear();
                    self.pick = 0;
                    if share {
                        return Some(Request::Candidates);
                    }
                }
            }
            Msg::Pick(index) => self.pick = index,
            Msg::Create => {
                let form = self.form.take()?;
                let name = std::mem::take(&mut self.name);
                return Some(Request::Op(
                    form.relay,
                    Op::CreateFolder {
                        parent: form.folder,
                        name,
                    },
                ));
            }
            Msg::AskDelete(relay, object) => self.confirm = Some((relay, object)),
            Msg::CancelDelete => self.confirm = None,
            Msg::ConfirmDelete => {
                let (relay, object) = self.confirm.take()?;
                let item = self
                    .relay(&relay)?
                    .library
                    .as_ref()?
                    .items
                    .iter()
                    .find(|i| i.object == object)?;
                return Some(Request::Op(
                    relay,
                    Op::Delete {
                        folder: item.folder,
                        object,
                        base_version: item.version,
                    },
                ));
            }
            Msg::AskConfirmDevice(relay, folder, member) => {
                if self.may_confirm_device(&relay, &folder, &member) {
                    self.confirm_device = Some((relay, folder, member));
                }
            }
            Msg::CancelConfirmDevice => self.confirm_device = None,
            Msg::ConfirmDevice => {
                let (relay, folder, member) = self.confirm_device.take()?;
                if !self.may_confirm_device(&relay, &folder, &member) {
                    return None;
                }
                // The log position of the library the notice was shown from.
                let seen = self.relay(&relay)?.library.as_ref()?.seq;
                return Some(Request::Op(
                    relay,
                    Op::Confirm {
                        folder,
                        member,
                        seen,
                    },
                ));
            }
            Msg::Do(Request::NotNow { relay, member }) => {
                if self
                    .confirm_device
                    .as_ref()
                    .is_some_and(|(r, _, m)| *r == relay && *m == member)
                {
                    self.confirm_device = None;
                }
                return Some(Request::NotNow { relay, member });
            }
            Msg::Do(request) => return Some(request),
        }
        None
    }

    /// Whether "Confirm device" is offered for `member` in `folder`: it is a new device there
    /// that this device may confirm (trusted end to end, this device manages the folder and
    /// holds its key) and no job runs.
    pub fn may_confirm_device(&self, relay: &str, folder: &FolderId, member: &MemberId) -> bool {
        self.relay(relay).is_some_and(|row| {
            !row.busy
                && row.access == Access::Ready
                && row
                    .new_devices
                    .iter()
                    .any(|d| d.folder == *folder && d.member == *member && d.can_confirm)
        })
    }

    /// Keeps the page's own choices valid after the application's data changed.
    pub fn trim(&mut self) {
        self.pick = self.pick.min(self.candidates.len().saturating_sub(1));
        let known = |relay: &str| self.relays.iter().any(|r| r.name == relay);
        if self.form.as_ref().is_some_and(|f| !known(&f.relay)) {
            self.form = None;
        }
        if self.confirm.as_ref().is_some_and(|(r, _)| !known(r)) {
            self.confirm = None;
        }
        if let Some((relay, folder, member)) = self.confirm_device.clone() {
            let listed = self.relay(&relay).is_some_and(|r| {
                r.new_devices
                    .iter()
                    .any(|d| d.folder == folder && d.member == member)
            });
            if !listed {
                self.confirm_device = None;
            }
        }
    }
}

fn msg(m: Msg) -> Message {
    Message::Library(LibraryMsg::Relay(m))
}

fn act(r: Request) -> Message {
    msg(Msg::Do(r))
}

/// The label of an object kind.
pub fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Snippet => tr("Snippet"),
        Kind::Runbook => tr("Runbook"),
        Kind::Other => tr("Other"),
    }
}

/// A folder name in presentation mode: hidden.
fn folder_name(folder: &FolderView, index: usize) -> String {
    if crate::present_view::active() {
        return fill(tr("Folder {n}"), &[("n", &(index + 1).to_string())]);
    }
    folder
        .name
        .clone()
        .unwrap_or_else(|| tr("(locked folder)").to_owned())
}

/// A notice of the "Relay library" sections: the outcome of a job or a click.
///
/// A notice that names something (a snippet, a folder) is made from its `tr()` template twice:
/// with the names, and with every name replaced by "…" for presentation mode. So hiding never
/// parses translated text, and no language or quotation mark can let a name through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    /// The text with the names hidden.
    masked: String,
}

impl Notice {
    /// A notice that names nothing.
    pub fn plain(text: String, error: bool) -> Self {
        Self {
            masked: text.clone(),
            text,
            error,
        }
    }

    /// `template` (translated) filled with `names`; in presentation mode with "…" instead.
    pub fn named(template: &str, names: &[(&str, &str)], error: bool) -> Self {
        let hidden: Vec<(&str, &str)> = names.iter().map(|(key, _)| (*key, "…")).collect();
        Self {
            text: fill(template, names),
            masked: fill(template, &hidden),
            error,
        }
    }

    /// This notice with `more` (which names nothing) added as a further sentence.
    pub fn then(self, more: &str) -> Self {
        Self {
            text: format!("{} {more}", self.text),
            masked: format!("{} {more}", self.masked),
            error: self.error,
        }
    }

    /// The text to show now (presentation mode decides).
    pub fn shown(&self) -> &str {
        if crate::present_view::active() {
            &self.masked
        } else {
            &self.text
        }
    }
}

fn item_name(name: &str, index: usize) -> String {
    if crate::present_view::active() {
        fill(tr("Item {n}"), &[("n", &(index + 1).to_string())])
    } else {
        name.to_owned()
    }
}

fn member_name(row: &RightsRow, index: usize) -> String {
    if crate::present_view::active() {
        return fill(tr("Device {n}"), &[("n", &(index + 1).to_string())]);
    }
    if row.name.is_empty() || row.name == row.short {
        row.short.clone()
    } else {
        format!("{} · {}", row.name, row.short)
    }
}

/// The relay sections of the page (none without a relay to show).
pub fn sections(state: &State) -> Vec<Element<'_, Message>> {
    let mut out = Vec::new();
    for relay in &state.relays {
        let title = fill(tr("Relay library: {name}"), &[("name", &relay.name)]);
        out.push(section(Some(&title), relay_rows(state, relay)));
    }
    out
}

fn relay_rows<'a>(state: &'a State, relay: &'a RelayRow) -> Vec<Element<'a, Message>> {
    let mut rows = Vec::new();
    let status = match (&relay.access, relay.busy) {
        (_, true) => tr("Working…").to_owned(),
        (Access::Unknown, _) => tr("Not synced yet.").to_owned(),
        (Access::NoSharing, _) => {
            tr("This device is no active member with sharing at this relay.").to_owned()
        }
        (Access::Ready, _) => {
            tr("Shared folders, end-to-end encrypted: the relay sees neither names nor contents.")
                .to_owned()
        }
    };
    let mut head = column![muted(status)]
        .spacing(dim::space_xxs())
        .width(Length::Fill);
    match &relay.notice {
        Some(n) if n.error => head = head.push(error_hint(n.shown().to_owned())),
        Some(n) => head = head.push(muted(n.shown().to_owned())),
        None => {}
    }
    let mut buttons = row![head]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    let idle = !relay.busy;
    let library = relay
        .library
        .as_ref()
        .filter(|_| relay.access == Access::Ready);
    if library.is_some_and(|l| l.admin) {
        buttons = buttons.push(button_of(
            tr("New folder"),
            ButtonKind::Secondary,
            idle.then(|| {
                msg(Msg::Open(Form {
                    relay: relay.name.clone(),
                    folder: None,
                    kind: FormKind::Folder,
                }))
            }),
        ));
    }
    buttons = buttons.push(button_of(
        tr("Sync"),
        ButtonKind::Secondary,
        idle.then(|| act(Request::Sync(relay.name.clone()))),
    ));
    rows.push(buttons.into());
    let Some(library) = library else {
        return rows;
    };
    if relay.first_steps && library.admin {
        rows.push(trust_page::first_steps());
    }
    let open = |folder: Option<FolderId>, kind: FormKind| {
        state
            .form
            .as_ref()
            .is_some_and(|f| f.relay == relay.name && f.folder == folder && f.kind == kind)
    };
    if open(None, FormKind::Folder) {
        rows.push(folder_form(state, relay, None));
    }
    if library.folders.is_empty() {
        rows.push(muted(
            tr("No shared folder yet. Admins create the first folders.").to_owned(),
        ));
    }
    for (index, folder) in library.folders.iter().enumerate() {
        rows.push(folder_row(state, relay, library, folder, index, idle));
        rows.extend(banners(state, relay, folder, idle));
        if open(Some(folder.id), FormKind::Folder) {
            rows.push(folder_form(state, relay, Some(folder.id)));
        }
        if open(Some(folder.id), FormKind::Share) {
            rows.push(share_form(state, relay, folder.id, idle));
        }
        if open(Some(folder.id), FormKind::Rights) {
            rows.push(rights_form(relay, folder));
        }
        let items: Vec<&ItemView> = library
            .items
            .iter()
            .filter(|i| i.folder == folder.id)
            .collect();
        for (n, item) in items.iter().take(MAX_LISTED).enumerate() {
            rows.push(item_row(state, relay, folder, item, n, idle));
        }
        if items.len() > MAX_LISTED {
            rows.push(muted(count_text(
                items.len() - MAX_LISTED,
                "… and 1 more",
                "… and {count} more",
            )));
        }
    }
    rows
}

/// The "New device with access" banners of a folder (or the open confirmation).
fn banners<'a>(
    state: &'a State,
    relay: &'a RelayRow,
    folder: &'a FolderView,
    idle: bool,
) -> Vec<Element<'a, Message>> {
    relay
        .new_devices
        .iter()
        .filter(|d| d.folder == folder.id)
        .map(|device| {
            // The same number for the same device in every folder (presentation mode).
            let index = relay
                .new_devices
                .iter()
                .position(|d| d.member == device.member)
                .unwrap_or_default();
            let key = (relay.name.clone(), folder.id, device.member);
            let asking = state.confirm_device.as_ref() == Some(&key);
            let actions = trust_page::Actions {
                ask: device
                    .can_confirm
                    .then(|| msg(Msg::AskConfirmDevice(key.0.clone(), key.1, key.2))),
                not_now: act(Request::NotNow {
                    relay: relay.name.clone(),
                    member: device.member,
                }),
                cancel: msg(Msg::CancelConfirmDevice),
                confirm: msg(Msg::ConfirmDevice),
            };
            let banner = trust_page::banner(device, index, asking, idle, actions);
            row![indent(folder.depth + 1), banner].into()
        })
        .collect()
}

fn indent(depth: usize) -> Element<'static, Message> {
    space::horizontal()
        .width(Length::Fixed(dim::scaled(18.0) * depth as f32))
        .into()
}

fn folder_row<'a>(
    _state: &'a State,
    relay: &'a RelayRow,
    library: &'a Library,
    folder: &'a FolderView,
    index: usize,
    idle: bool,
) -> Element<'a, Message> {
    let count = library
        .items
        .iter()
        .filter(|i| i.folder == folder.id)
        .count();
    let status = if relay.conflicts.contains(&folder.id) {
        super::share::SyncStatus::Conflict.label()
    } else {
        folder.status.label()
    };
    let detail = format!(
        "{status} · {} · {}",
        fill(
            tr("Your rights: {rights}"),
            &[("rights", &rights_label(folder.rights))]
        ),
        count_text(count, "1 item", "{count} items"),
    );
    let texts = column![
        row![
            crate::ui::icon(
                crate::ui::Name::Folder,
                16.0,
                crate::theme::tokens().text_secondary
            ),
            text(folder_name(folder, index)).size(dim::font_ui())
        ]
        .spacing(dim::space_xs())
        .align_y(Alignment::Center),
        muted(detail)
    ]
    .spacing(dim::space_xxs())
    .width(Length::Fill);
    let form = |kind: FormKind| {
        msg(Msg::Open(Form {
            relay: relay.name.clone(),
            folder: Some(folder.id),
            kind,
        }))
    };
    let mut line = row![indent(folder.depth), texts]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    for kind in offered(folder) {
        let label = match kind {
            FormKind::Share => tr("Share here"),
            FormKind::Folder => tr("Subfolder"),
            FormKind::Rights => tr("Rights"),
        };
        line = line.push(button_of(
            label,
            ButtonKind::Secondary,
            idle.then(|| form(kind)),
        ));
    }
    line.into()
}

/// What a folder row offers this device: "Share here" with WRITE, "Subfolder" and "Rights"
/// with MANAGE (sharing and subfolders also need the folder's key).
pub fn offered(folder: &FolderView) -> Vec<FormKind> {
    let has_key = !matches!(
        folder.status,
        super::share::SyncStatus::WaitingForKey | super::share::SyncStatus::NoAccess
    );
    let mut out = Vec::new();
    if folder.rights.contains(Rights::WRITE) && has_key {
        out.push(FormKind::Share);
    }
    if folder.rights.contains(Rights::MANAGE) {
        if has_key {
            out.push(FormKind::Folder);
        }
        out.push(FormKind::Rights);
    }
    out
}

fn folder_form<'a>(
    state: &'a State,
    relay: &'a RelayRow,
    parent: Option<FolderId>,
) -> Element<'a, Message> {
    let placeholder = if parent.is_some() {
        tr("Name of the subfolder")
    } else {
        tr("Name of the folder, e.g. Ops")
    };
    let ok = !state.name.trim().is_empty() && !relay.busy;
    row![
        field(
            NAME_FIELD,
            placeholder,
            &state.name,
            |t| msg(Msg::Name(t)),
            Length::Fill
        ),
        button_of(
            tr("Create"),
            ButtonKind::Primary,
            ok.then(|| msg(Msg::Create))
        ),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center)
    .into()
}

fn share_form<'a>(
    state: &'a State,
    relay: &'a RelayRow,
    folder: FolderId,
    idle: bool,
) -> Element<'a, Message> {
    if state.candidates.is_empty() {
        return muted(tr("No own snippet or runbook to share.").to_owned());
    }
    let options: Vec<(usize, String)> = state
        .candidates
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (
                i,
                format!("{} · {}", kind_label(c.kind), item_name(&c.name, i)),
            )
        })
        .collect();
    let chosen = state.candidates.get(state.pick).cloned();
    row![
        choice_pick(options, state.pick, |i| msg(Msg::Pick(i)), 360.0),
        button_of(
            tr("Share"),
            ButtonKind::Primary,
            chosen.filter(|_| idle).map(|candidate| {
                act(Request::Share {
                    relay: relay.name.clone(),
                    folder,
                    candidate,
                })
            }),
        ),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center)
    .into()
}

/// The choices of a rights picker: inherit, then the levels up to what this device holds.
pub fn rights_choices(mine: Rights) -> Vec<(Option<Rights>, String)> {
    let mut out = vec![(None, tr("Inherit").to_owned())];
    for level in [Rights::NONE, Rights::READ, Rights::WRITE, Rights::MANAGE] {
        if mine.contains(level) {
            out.push((Some(level), rights_label(level)));
        }
    }
    out
}

fn rights_form<'a>(relay: &'a RelayRow, folder: &'a FolderView) -> Element<'a, Message> {
    let mut rows = column![muted(
        tr("Rights are inherited by the subfolders unless set there. Who loses read access keeps what they already fetched; new objects get a new key.").to_owned()
    )]
    .spacing(dim::space_xs());
    if relay.rights.is_empty() {
        rows = rows.push(muted(tr("No other member yet.").to_owned()));
    }
    for (index, member) in relay.rights.iter().enumerate() {
        let shown = member_name(member, index);
        let detail = match member.explicit {
            _ if member.role == Role::Admin => tr("Admin: always everything").to_owned(),
            Some(r) => fill(
                tr("Set here: {rights} (inherited: {inherited})"),
                &[
                    ("rights", &rights_label(r)),
                    ("inherited", &rights_label(member.inherited)),
                ],
            ),
            None => fill(
                tr("Inherited: {rights}"),
                &[("rights", &rights_label(member.inherited))],
            ),
        };
        let detail = format!(
            "{detail} · {}",
            trust_page::label(&relay.trust.of(&member.member))
        );
        let mut line = row![column![text(shown).size(dim::font_ui()), muted(detail)]
            .spacing(dim::space_xxs())
            .width(Length::Fill)]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        if member.role != Role::Admin {
            let relay_name = relay.name.clone();
            let folder_id = folder.id;
            let who: MemberId = member.member;
            line = line.push(choice_pick(
                rights_choices(folder.rights),
                member.explicit,
                move |rights| {
                    act(Request::Op(
                        relay_name.clone(),
                        Op::Rights {
                            folder: folder_id,
                            member: who,
                            rights,
                        },
                    ))
                },
                160.0,
            ));
        }
        rows = rows.push(line);
        if member.by_code_without_key && member.effective.contains(Rights::READ) {
            rows = rows.push(note_hint(
                tr("Made admin with the relay's admin code — the relay's operator can do that. Patina never hands such an admin the folder key on its own: give it only if you know who this is.").to_owned(),
            ));
        }
    }
    row![indent(folder.depth + 1), rows].into()
}

fn item_row<'a>(
    state: &'a State,
    relay: &'a RelayRow,
    folder: &'a FolderView,
    item: &'a ItemView,
    index: usize,
    idle: bool,
) -> Element<'a, Message> {
    if state.confirm.as_ref() == Some(&(relay.name.clone(), item.object)) {
        return confirm_row(
            tr("Delete it for everybody in this folder?"),
            msg(Msg::CancelDelete),
            tr("Delete"),
            msg(Msg::ConfirmDelete),
        );
    }
    let (label, open) = match &item.content {
        Content::Open { kind, name, .. } => (
            format!(
                "{} · {} · v{}",
                kind_label(*kind),
                item_name(name, index),
                item.version
            ),
            matches!(kind, Kind::Snippet | Kind::Runbook),
        ),
        Content::Unverified => (
            tr("Unverified object: its writer no longer may write here. Not opened.").to_owned(),
            false,
        ),
        Content::NoKey => (tr("No key for this object yet.").to_owned(), false),
    };
    let mut line = row![
        indent(folder.depth + 1),
        text(label).size(dim::font_ui()).width(Length::Fill)
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    if open {
        line = line.push(button_of(
            tr("Take into mine"),
            ButtonKind::Secondary,
            idle.then(|| {
                act(Request::Take {
                    relay: relay.name.clone(),
                    object: item.object,
                })
            }),
        ));
    }
    if folder.rights.contains(Rights::WRITE) {
        line = line.push(button_of(
            tr("Delete"),
            ButtonKind::Danger,
            idle.then(|| msg(Msg::AskDelete(relay.name.clone(), item.object))),
        ));
    }
    line.into()
}
