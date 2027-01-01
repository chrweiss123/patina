// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Remote access" page of the settings dialog, its "This device", "Pair a device" and
//! "Devices" sections (the relays and the sharing add their own sections from their own files).
//!
//! The page shows what the application gives it ([`State::show`]) and hands every action over
//! as a [`Request`]; the keys, the pairing and the decisions are the application's
//! (`app.rs`). A pairing code is never shown while presentation mode is on (it is a secret for
//! as long as it waits).

use crate::present_view::{text, text_input};
use iced::widget::{column, row};
use iced::{Alignment, Element, Length};

use patina_link::{Fingerprint, Grant, Rights, TrustLevel};
use zeroize::{Zeroize, Zeroizing};

use super::access::Listed;
use super::pairing::Phase;
use super::policy::{level_label, right_names, rights_label, DeviceRules};
use crate::focus::{self, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::remote::paths::shell_proto::Listed as ListedShell;
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field_button, muted, note_hint, path_row, secret_row,
    section, segmented_of, setting, tick,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The ids of the text fields (keyboard focus).
pub const NAME_FIELD: &str = "remote-device-name";
pub const CODE_FIELD: &str = "remote-pairing-code";
pub const PAIR_NAME_FIELD: &str = "remote-pairing-name";
pub const ADDRESS_FIELD: &str = "remote-pairing-address";

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Create this device's identity (keys into the keyring).
    CreateIdentity,
    /// Renew the device key (signed by the root key; the fingerprint stays).
    RotateKey,
    /// Read the keys from the keyring, which may ask to be unlocked.
    Unlock,
    SetName(String),
    /// Show a code and wait (`typed`: a code to type instead of a QR code; `direct`: listen on
    /// the direct path's approved addresses instead of meeting on a relay).
    ShowCode {
        typed: bool,
        direct: bool,
    },
    /// Pair with the code of the other device (`direct`: at this address, without a relay).
    EnterCode {
        code: Zeroizing<String>,
        direct: Option<std::net::SocketAddr>,
    },
    /// The digits match on both screens: store the device with this name and grant.
    Matches {
        name: String,
        grant: Grant,
    },
    /// The digits differ, or the user cancelled: store nothing.
    CancelPairing,
    Block(Fingerprint, bool),
    SetGrant(Fingerprint, Grant),
    /// Set up a security key for the device (`true`, the user touches it) or take it off.
    SecurityKey(Fingerprint, bool),
    Remove(Fingerprint),
    /// Show the kept shells of a paired device (`None`: close the list).
    Shells(Option<Fingerprint>),
    RefreshShells,
    /// Open the listed shell `id` in a new tab (`None`: start a new shell there).
    OpenShell(Option<u64>),
}

/// How long a grant lasts, as the page offers it.
pub type Duration = Option<u64>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Create,
    AskRotate,
    Rotate,
    CancelRotate,
    Unlock,
    Name(String),
    NameDone,
    /// The grant of the next pairing.
    Level(TrustLevel),
    Right(u8, bool),
    Time(Duration),
    ShowCode(bool),
    ShowDirectCode,
    Code(Zeroizing<String>),
    Address(String),
    EnterCode,
    PairName(String),
    Matches,
    CancelPairing,
    Block(Fingerprint, bool),
    Edit(Fingerprint),
    EditLevel(TrustLevel),
    EditRight(u8, bool),
    EditTime(Duration),
    SaveEdit,
    CancelEdit,
    SecurityKey(Fingerprint, bool),
    AskRemove(Fingerprint),
    Remove,
    CancelRemove,
    /// The device's kept shells: show them, or close them when they are shown.
    Shells(Fingerprint),
    RefreshShells,
    CloseShells,
    OpenShell(Option<u64>),
}

/// The kept shells of a paired device, as the application shows them under its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shells {
    pub device: Fingerprint,
    /// What the other device granted this device; `None` while connecting.
    pub rights: Option<Rights>,
    pub list: Vec<ListedShell>,
    /// Why there is no list: refused, or no connection.
    pub problem: Option<String>,
}

/// A level, rights and duration being chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draft {
    pub level: TrustLevel,
    pub rights: Rights,
    /// Minutes from when it is saved (`None`: no end; never for guests).
    pub minutes: Duration,
}

impl Draft {
    fn new(level: TrustLevel) -> Self {
        Self {
            level,
            rights: level.max_rights(),
            minutes: (level == TrustLevel::Guest).then_some(60),
        }
    }

    fn set_level(&mut self, level: TrustLevel) {
        *self = Draft {
            rights: self.rights.intersection(level.max_rights()),
            ..Draft::new(level)
        };
        if self.rights.is_empty() {
            self.rights = level.max_rights();
        }
    }

    fn set_right(&mut self, bits: u8, on: bool) {
        let Some(right) = Rights::from_bits(bits) else {
            return;
        };
        self.rights = if on {
            self.rights
                .union(right)
                .intersection(self.level.max_rights())
        } else {
            self.rights.without(right)
        };
    }

    /// The grant from `now` on.
    pub fn grant(&self, now: u64) -> Grant {
        Grant {
            level: self.level,
            rights: self.rights.intersection(self.level.max_rights()),
            expires_at: self.minutes.map(|minutes| now.saturating_add(minutes * 60)),
        }
    }
}

/// A pairing as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pairing {
    pub phase: Option<Phase>,
    /// The code shown (`PATINA-PAIR1:…` or `ABCD-EFGH-JKMN`); every copy of a code is wiped.
    pub qr: Option<Zeroizing<String>>,
    pub typed: Option<Zeroizing<String>>,
    /// Where the other device connects (direct pairing).
    pub addresses: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// This device's fingerprint (full form); `None`: no identity yet.
    pub fingerprint: Option<String>,
    pub name: String,
    /// The identity is being made or renewed.
    pub busy: bool,
    /// Why the keys cannot be read.
    pub locked: Option<String>,
    /// The devices, as listed by the registry.
    pub rows: Vec<Listed>,
    pub rules: DeviceRules,
    /// A relay exists to meet another device on.
    pub reachable: bool,
    /// The policy allows the direct path: pairing directly at a typed address.
    pub direct: bool,
    /// ... and the direct path has approved addresses to listen on.
    pub direct_listen: bool,
    pub draft: Draft,
    pub code: Zeroizing<String>,
    /// The other device's address for a direct pairing (empty: through a relay).
    pub address: String,
    pub pair_name: String,
    pub pairing: Pairing,
    pub editing: Option<(Fingerprint, Draft)>,
    pub confirm_remove: Option<Fingerprint>,
    pub confirm_rotate: bool,
    /// The outcome of the last action; `true`: an error.
    pub result: Option<(String, bool)>,
    pub shells: Option<Shells>,
    /// Another window runs remote access: the devices are changed there, this page only shows
    /// them (two processes writing devices.toml would undo each other's changes).
    pub elsewhere: bool,
}

/// What the page says while another window runs remote access.
fn elsewhere_text() -> &'static str {
    tr("Another Patina window runs remote access: change the devices there.")
}

impl Default for State {
    fn default() -> Self {
        Self {
            fingerprint: None,
            name: String::new(),
            busy: false,
            locked: None,
            rows: Vec::new(),
            rules: DeviceRules::unrestricted(),
            reachable: false,
            direct: false,
            direct_listen: false,
            draft: Draft::new(TrustLevel::Trusted),
            code: Zeroizing::default(),
            address: String::new(),
            pair_name: String::new(),
            pairing: Pairing::default(),
            editing: None,
            confirm_remove: None,
            confirm_rotate: false,
            result: None,
            shells: None,
            elsewhere: false,
        }
    }
}

/// `2026-12-27 14:05` in local time.
pub fn local_time(unix: u64) -> String {
    let (year, month, day, hour, minute, _) =
        crate::clock::civil_at(unix, crate::clock::local_offset(unix));
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// The line under a device's name.
pub fn detail(row: &Listed) -> String {
    let mut parts = vec![level_label(row.grant.level).to_owned()];
    match row.allowed_level {
        None => parts.push(tr("not allowed by the system policy").to_owned()),
        Some(level) if level != row.grant.level => parts.push(fill(
            tr("counts as {level} (system policy)"),
            &[("level", level_label(level))],
        )),
        Some(_) => {}
    }
    parts.push(rights_label(row.grant.rights));
    if row.security_key {
        parts.push(tr("security key").to_owned());
    }
    if row.blocked {
        parts.push(tr("blocked").to_owned());
    } else if row.expired {
        parts.push(tr("expired").to_owned());
    } else if let Some(end) = row.grant.expires_at {
        parts.push(fill(tr("until {time}"), &[("time", &local_time(end))]));
    }
    parts.push(match row.last_contact {
        Some(at) => fill(tr("last contact {time}"), &[("time", &local_time(at))]),
        None => tr("never connected").to_owned(),
    });
    if row.connections > 0 {
        parts.push(count_text(
            row.connections,
            "1 connection",
            "{count} connections",
        ));
    }
    parts.push(row.fingerprint.short());
    parts.join(" · ")
}

impl State {
    /// Opens the editor of a device with its current grant.
    fn edit(&mut self, fingerprint: Fingerprint) {
        let Some(row) = self.rows.iter().find(|row| row.fingerprint == fingerprint) else {
            return;
        };
        let now = crate::clock::now_secs();
        let minutes = row
            .grant
            .expires_at
            .map(|end| end.saturating_sub(now).div_ceil(60).max(1));
        let mut draft = Draft {
            level: row.grant.level,
            rights: row.grant.rights,
            minutes,
        };
        // The page offers a few durations; a remaining time between them shows as the next.
        draft.minutes = draft.minutes.map(|left| {
            durations(draft.level)
                .into_iter()
                .filter_map(|(minutes, _)| minutes)
                .find(|offered| *offered >= left)
                .unwrap_or(left)
        });
        self.editing = Some((fingerprint, draft));
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        let changes = matches!(
            msg,
            Msg::Create
                | Msg::AskRotate
                | Msg::Rotate
                | Msg::NameDone
                | Msg::ShowCode(_)
                | Msg::ShowDirectCode
                | Msg::EnterCode
                | Msg::Matches
                | Msg::Block(..)
                | Msg::Edit(_)
                | Msg::SaveEdit
                | Msg::SecurityKey(..)
                | Msg::AskRemove(_)
                | Msg::Remove
        );
        if self.elsewhere && changes {
            self.editing = None;
            self.confirm_remove = None;
            self.confirm_rotate = false;
            self.result = Some((elsewhere_text().to_owned(), true));
            return None;
        }
        match msg {
            Msg::Create => {
                if self.busy {
                    return None;
                }
                self.busy = true;
                self.result = None;
                Some(Request::CreateIdentity)
            }
            Msg::AskRotate => {
                self.confirm_rotate = true;
                None
            }
            Msg::CancelRotate => {
                self.confirm_rotate = false;
                None
            }
            Msg::Rotate => {
                self.confirm_rotate = false;
                if self.busy {
                    return None;
                }
                self.busy = true;
                self.result = None;
                Some(Request::RotateKey)
            }
            Msg::Unlock => Some(Request::Unlock),
            Msg::Name(name) => {
                self.name = name;
                None
            }
            Msg::NameDone => Some(Request::SetName(self.name.clone())),
            Msg::Level(level) => {
                self.draft.set_level(level);
                None
            }
            Msg::Right(bits, on) => {
                self.draft.set_right(bits, on);
                None
            }
            Msg::Time(minutes) => {
                self.draft.minutes = minutes;
                None
            }
            Msg::ShowCode(typed) => {
                self.result = None;
                Some(Request::ShowCode {
                    typed,
                    direct: false,
                })
            }
            Msg::ShowDirectCode => {
                self.result = None;
                Some(Request::ShowCode {
                    typed: true,
                    direct: true,
                })
            }
            Msg::Code(code) => {
                self.code = code;
                None
            }
            Msg::Address(address) => {
                self.address = address;
                None
            }
            Msg::EnterCode => {
                let code = Zeroizing::new(self.code.trim().to_owned());
                if code.is_empty() {
                    return None;
                }
                let address = self.address.trim();
                let direct = if address.is_empty() {
                    None
                } else {
                    match address.parse() {
                        Ok(addr) => Some(addr),
                        Err(_) => {
                            self.result = Some((
                                tr("Enter the address with its port, such as 192.168.1.20:7450 or [fd00::2]:7450.").to_owned(),
                                true,
                            ));
                            return None;
                        }
                    }
                };
                self.result = None;
                Some(Request::EnterCode { code, direct })
            }
            Msg::PairName(name) => {
                self.pair_name = name;
                None
            }
            Msg::Matches => {
                if !matches!(self.pairing.phase, Some(Phase::Compare(_))) {
                    return None;
                }
                let name = if self.pair_name.trim().is_empty() {
                    tr("Device").to_owned()
                } else {
                    self.pair_name.trim().to_owned()
                };
                self.pair_name.clear();
                self.code.zeroize();
                self.address.clear();
                Some(Request::Matches {
                    name,
                    grant: self.draft.grant(crate::clock::now_secs()),
                })
            }
            Msg::CancelPairing => {
                self.pair_name.clear();
                Some(Request::CancelPairing)
            }
            Msg::Block(fingerprint, blocked) => Some(Request::Block(fingerprint, blocked)),
            Msg::Edit(fingerprint) => {
                self.edit(fingerprint);
                None
            }
            Msg::EditLevel(level) => {
                if let Some((_, draft)) = &mut self.editing {
                    draft.set_level(level);
                }
                None
            }
            Msg::EditRight(bits, on) => {
                if let Some((_, draft)) = &mut self.editing {
                    draft.set_right(bits, on);
                }
                None
            }
            Msg::EditTime(minutes) => {
                if let Some((_, draft)) = &mut self.editing {
                    draft.minutes = minutes;
                }
                None
            }
            Msg::SaveEdit => {
                let (fingerprint, draft) = self.editing.take()?;
                Some(Request::SetGrant(
                    fingerprint,
                    draft.grant(crate::clock::now_secs()),
                ))
            }
            Msg::CancelEdit => {
                self.editing = None;
                None
            }
            Msg::SecurityKey(fingerprint, set) => {
                if self.busy {
                    return None;
                }
                self.busy = true;
                self.result = set.then(|| {
                    (
                        tr("Touch your security key now (within 30 seconds).").to_owned(),
                        false,
                    )
                });
                Some(Request::SecurityKey(fingerprint, set))
            }
            Msg::AskRemove(fingerprint) => {
                self.confirm_remove = Some(fingerprint);
                None
            }
            Msg::CancelRemove => {
                self.confirm_remove = None;
                None
            }
            Msg::Remove => self.confirm_remove.take().map(Request::Remove),
            Msg::Shells(fingerprint) => {
                let shown = self.shells.as_ref().map(|shells| shells.device);
                Some(Request::Shells(
                    (shown != Some(fingerprint)).then_some(fingerprint),
                ))
            }
            Msg::RefreshShells => Some(Request::RefreshShells),
            Msg::CloseShells => Some(Request::Shells(None)),
            Msg::OpenShell(id) => Some(Request::OpenShell(id)),
        }
    }

    /// The application finished an action.
    pub fn finished(&mut self, text: String, error: bool) {
        self.busy = false;
        self.result = Some((text, error));
    }
}

fn msg(msg: Msg) -> Message {
    Message::RemoteDevices(msg)
}

/// The durations offered for `level`.
fn durations(level: TrustLevel) -> Vec<(Duration, String)> {
    let mut options = Vec::new();
    if level == TrustLevel::Guest {
        options.push((Some(15), tr("15 min").to_owned()));
    } else {
        options.push((None, tr("No end").to_owned()));
    }
    options.push((Some(60), tr("1 hour").to_owned()));
    options.push((Some(24 * 60), tr("1 day").to_owned()));
    options.push((Some(7 * 24 * 60), tr("7 days").to_owned()));
    options
}

/// Level, rights and duration of a draft. `level`/`right`/`time` make the messages.
fn grant_controls<'a>(
    draft: &Draft,
    rules: &DeviceRules,
    level: impl Fn(TrustLevel) -> Msg + 'a,
    right: impl Fn(u8, bool) -> Msg + 'a,
    time: impl Fn(Duration) -> Msg + 'a,
) -> Vec<Element<'a, Message>> {
    let levels: Vec<(TrustLevel, String)> =
        [TrustLevel::Own, TrustLevel::Trusted, TrustLevel::Guest]
            .into_iter()
            .filter(|candidate| rules.allows(*candidate))
            .map(|candidate| (candidate, level_label(candidate).to_owned()))
            .collect();
    let mut out = Vec::new();
    if levels.is_empty() {
        out.push(error_hint(
            tr("The system policy lets no device in.").to_owned(),
        ));
        return out;
    }
    out.push(segmented_of(levels, draft.level, move |chosen| {
        msg(level(chosen))
    }));
    out.push(muted(
        match draft.level {
            TrustLevel::Own => tr("Own device: connects without asking, with the rights ticked here."),
            TrustLevel::Trusted => tr("Trusted: every connection must be allowed on this device; it only sees and types in sessions you share with it."),
            TrustLevel::Guest => tr("Guest: every connection must be allowed, it watches shared sessions and types only where you let it, and its access ends."),
        }
        .to_owned(),
    ));
    let mut ticks = row![].spacing(dim::space_s()).align_y(Alignment::Center);
    for (candidate, name) in right_names() {
        if draft.level.max_rights().contains(candidate) {
            let bits = candidate.bits();
            let right = &right;
            let on_message = right(bits, true);
            let off_message = right(bits, false);
            ticks = ticks.push(tick(name, draft.rights.contains(candidate), move |on| {
                msg(if on {
                    on_message.clone()
                } else {
                    off_message.clone()
                })
            }));
        }
    }
    out.push(ticks.into());
    out.push(segmented_of(
        durations(draft.level),
        draft.minutes,
        move |minutes| msg(time(minutes)),
    ));
    out
}

fn this_device(state: &State) -> Element<'_, Message> {
    let mut rows = Vec::new();
    match &state.fingerprint {
        None => {
            rows.push(muted(
                tr("This device has no keys for remote access yet. They are made once and kept in the system keyring; only the public part is saved in devices.toml.")
                    .to_owned(),
            ));
            rows.push(
                row![button_of(
                    if state.busy {
                        tr("Creating…")
                    } else {
                        tr("Create keys")
                    },
                    ButtonKind::Primary,
                    (!state.busy && !state.elsewhere).then_some(msg(Msg::Create)),
                )]
                .into(),
            );
        }
        Some(fingerprint) => {
            rows.push(setting(
                tr("Fingerprint of this device").to_owned(),
                Some(tr("Compare it with what the other device shows for this one. It stays the same when the device key is renewed.").to_owned()),
                row![].into(),
            ));
            rows.push(
                text(fingerprint.clone())
                    .size(dim::font_small())
                    .font(crate::fonts::TERMINAL_FONT)
                    .into(),
            );
            let name_input = text_input(tr("Name shown to other devices"), &state.name)
                .id(NAME_FIELD)
                .on_input_maybe((!state.elsewhere).then_some(|name| msg(Msg::Name(name))))
                .on_submit_maybe((!state.elsewhere).then_some(msg(Msg::NameDone)))
                .size(dim::font_ui())
                .padding([dim::space_m(), dim::space_l()])
                .width(Length::Fixed(dim::scaled(240.0)))
                .style(crate::overlay::input_style(dim::radius_button_large()));
            rows.push(setting(
                tr("Name of this device").to_owned(),
                Some(tr("Enter saves it.").to_owned()),
                focus::control(
                    name_input,
                    Spec::text(NAME_FIELD.into()),
                    dim::radius_button_large(),
                ),
            ));
            if state.confirm_rotate {
                rows.push(confirm_row(
                    tr("Renew the device key? Paired devices learn the new key with the next connection."),
                    msg(Msg::CancelRotate),
                    tr("Renew"),
                    msg(Msg::Rotate),
                ));
            } else {
                rows.push(setting(
                    tr("Renew the device key").to_owned(),
                    Some(tr("A new key, signed by this device's root key. Use it when the old one may have been seen.").to_owned()),
                    button_of(
                        if state.busy { tr("Renewing…") } else { tr("Renew") },
                        ButtonKind::Secondary,
                        (!state.busy && !state.elsewhere).then_some(msg(Msg::AskRotate)),
                    ),
                ));
            }
        }
    }
    if let Some(why) = &state.locked {
        rows.push(error_hint(why.clone()));
        rows.push(
            row![button_of(
                tr("Unlock keyring"),
                ButtonKind::Secondary,
                Some(msg(Msg::Unlock))
            )]
            .into(),
        );
    }
    section(Some(tr("This device")), rows)
}

fn pairing(state: &State) -> Element<'_, Message> {
    let mut rows = Vec::new();
    let ready = state.fingerprint.is_some() && state.locked.is_none();
    match &state.pairing.phase {
        Some(Phase::Compare(sas)) => {
            rows.push(setting(
                tr("Do these digits match on both screens?").to_owned(),
                Some(
                    tr("Store the pairing only if the other device shows exactly the same digits.")
                        .to_owned(),
                ),
                row![].into(),
            ));
            rows.push(
                text(sas.clone())
                    .size(dim::scaled(28.0))
                    .font(crate::fonts::TERMINAL_FONT)
                    .into(),
            );
            rows.push(path_row(
                PAIR_NAME_FIELD,
                tr("Name for the other device"),
                &state.pair_name,
                |name| msg(Msg::PairName(name)),
                Some(msg(Msg::Matches)),
                field_button(
                    tr("They match"),
                    ButtonKind::Primary,
                    Some(msg(Msg::Matches)),
                ),
            ));
            rows.push(
                row![button_of(
                    tr("They differ"),
                    ButtonKind::Danger,
                    Some(msg(Msg::CancelPairing))
                )]
                .into(),
            );
            return section(Some(tr("Pair a device")), rows);
        }
        Some(Phase::Waiting) => {
            // The mode as the view is built now, not as the page last heard of it.
            if crate::present_view::active() {
                rows.push(note_hint(
                    tr("The pairing code is hidden while presentation mode is on.").to_owned(),
                ));
            } else if let Some(payload) = &state.pairing.qr {
                rows.push(muted(
                    tr("Scan this code with the other device, or paste its text there:").to_owned(),
                ));
                if let Some(code) = super::qr::view(payload, dim::scaled(220.0)) {
                    rows.push(code);
                }
                rows.push(
                    text(payload.as_str())
                        .size(dim::font_small())
                        .font(crate::fonts::TERMINAL_FONT)
                        .into(),
                );
            } else if let Some(code) = &state.pairing.typed {
                rows.push(muted(tr("Enter this code on the other device:").to_owned()));
                rows.push(
                    text(code.as_str())
                        .size(dim::scaled(28.0))
                        .font(crate::fonts::TERMINAL_FONT)
                        .into(),
                );
                if !state.pairing.addresses.is_empty() {
                    rows.push(muted(
                        tr("… and one of these addresses as the other device's address:")
                            .to_owned(),
                    ));
                    rows.push(
                        text(state.pairing.addresses.join("   "))
                            .font(crate::fonts::TERMINAL_FONT)
                            .into(),
                    );
                }
            } else {
                rows.push(muted(tr("Waiting for the other device…").to_owned()));
            }
            let mut buttons = row![].spacing(dim::space_m());
            if state.pairing.qr.is_some() && state.reachable {
                buttons = buttons.push(button_of(
                    tr("Show a code to type instead"),
                    ButtonKind::Secondary,
                    Some(msg(Msg::ShowCode(true))),
                ));
            }
            buttons = buttons.push(button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(msg(Msg::CancelPairing)),
            ));
            rows.push(buttons.into());
            return section(Some(tr("Pair a device")), rows);
        }
        Some(Phase::Failed(why)) => rows.push(error_hint(why.clone())),
        None => {}
    }
    rows.push(muted(tr("Pairing connects two of your Patina installations once: one shows a code, the other enters it, then both compare the same digits. Choose first what the other device may do here.").to_owned()));
    if !state.reachable && !state.direct {
        rows.push(note_hint(
            tr("Add a relay or turn on the direct path first (see below).").to_owned(),
        ));
    }
    rows.extend(grant_controls(
        &state.draft,
        &state.rules,
        Msg::Level,
        Msg::Right,
        Msg::Time,
    ));
    let presenting = crate::present_view::active();
    let can = ready && !presenting && state.rules.allows(state.draft.level);
    let direct = !state.address.trim().is_empty();
    let can_enter = can
        && if direct {
            state.direct
        } else {
            state.reachable
        };
    if presenting {
        rows.push(note_hint(
            tr("The pairing code is hidden while presentation mode is on.").to_owned(),
        ));
    }
    rows.push(setting(
        tr("Show a pairing code").to_owned(),
        Some(tr("This device shows a QR code; the other device scans or pastes it.").to_owned()),
        button_of(
            tr("Show code"),
            ButtonKind::Primary,
            (can && state.reachable).then_some(msg(Msg::ShowCode(false))),
        ),
    ));
    if state.direct {
        rows.push(setting(
            tr("Pair directly").to_owned(),
            Some(if state.direct_listen {
                tr("Without a relay, on the LAN or WireGuard: this device shows a code and listens on the approved addresses of the direct path until the pairing ends.").to_owned()
            } else {
                tr("Without a relay, on the LAN or WireGuard: add an address to listen on under “Direct path” first.").to_owned()
            }),
            button_of(
                tr("Show code"),
                ButtonKind::Secondary,
                (can && state.direct_listen).then_some(msg(Msg::ShowDirectCode)),
            ),
        ));
    }
    let enter = field_button(
        tr("Pair"),
        ButtonKind::Primary,
        (can_enter && !state.code.trim().is_empty()).then_some(msg(Msg::EnterCode)),
    );
    rows.push(setting(
        tr("Enter a pairing code").to_owned(),
        Some(tr("The code or QR text the other device shows.").to_owned()),
        row![].into(),
    ));
    rows.push(secret_row(
        CODE_FIELD,
        "ABCD-EFGH-JKMN",
        &state.code,
        presenting,
        |code| msg(Msg::Code(Zeroizing::new(code))),
        can_enter.then_some(msg(Msg::EnterCode)),
        enter,
    ));
    if state.direct {
        rows.push(path_row(
            ADDRESS_FIELD,
            tr("Address of the other device, only to pair directly (192.168.1.20:7450)"),
            &state.address,
            |address| msg(Msg::Address(address)),
            can_enter.then_some(msg(Msg::EnterCode)),
            row![].into(),
        ));
    }
    section(Some(tr("Pair a device")), rows)
}

/// The line under a kept shell's name.
pub fn shell_detail(shell: &ListedShell) -> String {
    let mut parts = Vec::new();
    if !shell.host.is_empty() {
        parts.push(shell.host.clone());
    }
    parts.push(format!("{}×{}", shell.cols, shell.rows));
    parts.push(if shell.last_active > 0 {
        fill(
            tr("active {time}"),
            &[("time", &local_time(shell.last_active))],
        )
    } else {
        fill(
            tr("started {time}"),
            &[("time", &local_time(shell.created))],
        )
    });
    if shell.attached {
        parts.push(tr("open elsewhere").to_owned());
    }
    parts.join(" · ")
}

/// The kept shells of a paired device under its row: each to open, a new one, or why not.
fn shells_view(shells: &Shells) -> Element<'_, Message> {
    let mut block = column![].spacing(dim::space_s());
    match (&shells.problem, shells.rights) {
        (Some(problem), _) => block = block.push(error_hint(problem.clone())),
        (None, None) => block = block.push(muted(tr("Connecting…").to_owned())),
        (None, Some(_)) if shells.list.is_empty() => {
            block = block.push(muted(tr("No kept shells on this device.").to_owned()));
        }
        _ => {}
    }
    let rights = shells.rights.unwrap_or(Rights::NONE);
    let may = |right| rights.contains(Rights::VIEW) && rights.contains(right);
    for shell in &shells.list {
        let title = if shell.name.is_empty() {
            fill(tr("Shell {id}"), &[("id", &shell.id.to_string())])
        } else {
            shell.name.clone()
        };
        block = block.push(
            row![
                column![
                    text(title).size(dim::font_ui()),
                    crate::overlay::hint(shell_detail(shell))
                ]
                .spacing(dim::space_xxs())
                .width(Length::Fill),
                button_of(
                    tr("Open"),
                    ButtonKind::Secondary,
                    may(Rights::EXISTING_SESSIONS).then_some(msg(Msg::OpenShell(Some(shell.id))))
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center),
        );
    }
    block = block.push(
        row![
            button_of(
                tr("New shell"),
                ButtonKind::Primary,
                may(Rights::NEW_SESSIONS).then_some(msg(Msg::OpenShell(None)))
            ),
            button_of(
                tr("Refresh"),
                ButtonKind::Secondary,
                shells.rights.is_some().then_some(msg(Msg::RefreshShells))
            ),
            button_of(
                tr("Close"),
                ButtonKind::Secondary,
                Some(msg(Msg::CloseShells))
            ),
        ]
        .spacing(dim::space_m()),
    );
    block
        .padding(iced::Padding {
            bottom: dim::space_m(),
            left: dim::space_xl(),
            ..iced::Padding::ZERO
        })
        .into()
}

fn devices(state: &State) -> Element<'_, Message> {
    let mut list: Vec<Element<'_, Message>> = Vec::new();
    if state.rows.is_empty() {
        list.push(muted(tr("No paired devices yet.").to_owned()));
    }
    for device in &state.rows {
        let fingerprint = device.fingerprint;
        if state.confirm_remove == Some(fingerprint) {
            list.push(confirm_row(
                &fill(
                    tr("Remove “{name}” and its key? It can only connect again after a new pairing."),
                    &[("name", &device.name)],
                ),
                msg(Msg::CancelRemove),
                tr("Remove"),
                msg(Msg::Remove),
            ));
            continue;
        }
        // Not a `setting` row: a device's name is the user's, never a search entry.
        let change = |message: Msg| (!state.elsewhere).then_some(msg(message));
        let block = if device.blocked {
            button_of(
                tr("Unblock"),
                ButtonKind::Secondary,
                change(Msg::Block(fingerprint, false)),
            )
        } else {
            button_of(
                tr("Block"),
                ButtonKind::Danger,
                change(Msg::Block(fingerprint, true)),
            )
        };
        list.push(
            row![
                column![
                    text(device.name.clone()).size(dim::font_ui()),
                    crate::overlay::hint(detail(device))
                ]
                .spacing(dim::space_xxs())
                .width(Length::Fill),
                button_of(
                    tr("Shells"),
                    ButtonKind::Secondary,
                    (!device.blocked).then_some(msg(Msg::Shells(fingerprint)))
                ),
                block,
                button_of(
                    tr("Change"),
                    ButtonKind::Secondary,
                    change(Msg::Edit(fingerprint))
                ),
                button_of(
                    tr("Remove"),
                    ButtonKind::Secondary,
                    change(Msg::AskRemove(fingerprint))
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .padding([dim::space_m(), 0.0])
            .into(),
        );
        if let Some(shells) = state.shells.as_ref().filter(|s| s.device == fingerprint) {
            list.push(shells_view(shells));
        }
        if let Some((editing, draft)) = &state.editing {
            if *editing == fingerprint {
                let mut editor = column![].spacing(dim::space_s());
                for control in grant_controls(
                    draft,
                    &state.rules,
                    Msg::EditLevel,
                    Msg::EditRight,
                    Msg::EditTime,
                ) {
                    editor = editor.push(control);
                }
                editor = editor.push(
                    row![
                        column![
                            text(tr("Security key")).size(dim::font_ui()),
                            crate::overlay::hint(tr(
                                "Touch a security key (YubiKey or another FIDO key) before every connection with this device, either way.",
                            )),
                        ]
                        .spacing(dim::space_xxs())
                        .width(Length::Fill),
                        button_of(
                            if device.security_key {
                                tr("Take off")
                            } else {
                                tr("Set up")
                            },
                            ButtonKind::Secondary,
                            (!state.busy).then_some(msg(Msg::SecurityKey(
                                fingerprint,
                                !device.security_key
                            )))
                        ),
                    ]
                    .spacing(dim::space_m())
                    .align_y(Alignment::Center),
                );
                editor = editor.push(
                    row![
                        button_of(
                            tr("Cancel"),
                            ButtonKind::Secondary,
                            Some(msg(Msg::CancelEdit))
                        ),
                        button_of(
                            tr("Save"),
                            ButtonKind::Primary,
                            state
                                .rules
                                .allows(draft.level)
                                .then_some(msg(Msg::SaveEdit))
                        ),
                    ]
                    .spacing(dim::space_m()),
                );
                list.push(
                    editor
                        .padding(iced::Padding {
                            bottom: dim::space_m(),
                            left: dim::space_xl(),
                            ..iced::Padding::ZERO
                        })
                        .into(),
                );
            }
        }
    }
    section(Some(tr("Devices")), list)
}

/// The page's sections (the relays and the sharing add theirs after these).
pub fn sections(state: &State) -> Vec<Element<'_, Message>> {
    let mut intro = vec![muted(
        tr("Reach your sessions from your other devices, end to end encrypted with post-quantum keys. Only this device decides who gets in; a relay only forwards what it cannot read.")
            .to_owned(),
    )];
    match &state.result {
        Some((text, true)) => intro.push(error_hint(text.clone())),
        Some((text, false)) => intro.push(muted(text.clone())),
        None => {}
    }
    if state.elsewhere {
        if state
            .result
            .as_ref()
            .is_none_or(|(text, _)| text != elsewhere_text())
        {
            intro.push(error_hint(elsewhere_text().to_owned()));
        }
        // Pairing needs the remote end, which runs in the other window.
        return vec![
            section(Some(tr("How it works")), intro),
            this_device(state),
            devices(state),
        ];
    }
    vec![
        section(Some(tr("How it works")), intro),
        this_device(state),
        pairing(state),
        devices(state),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(level: TrustLevel) -> Listed {
        Listed {
            name: "Laptop".into(),
            fingerprint: Fingerprint([0x12; 32]),
            grant: Grant {
                level,
                rights: level.max_rights(),
                expires_at: None,
            },
            allowed_level: Some(level),
            blocked: false,
            expired: false,
            last_contact: None,
            connections: 1,
            security_key: false,
        }
    }

    #[test]
    fn drafts_stay_within_their_level_and_the_page_hands_actions_over() {
        let mut state = State::default();
        assert_eq!(state.update(Msg::Right(Rights::FILES.bits(), true)), None);
        assert_eq!(
            state.draft.rights,
            Rights::VIEW.union(Rights::TYPE),
            "trusted: no files"
        );
        state.update(Msg::Level(TrustLevel::Own));
        state.update(Msg::Right(Rights::FILES.bits(), true));
        assert!(state.draft.rights.contains(Rights::FILES));
        state.update(Msg::Level(TrustLevel::Guest));
        // At most view and type; typing still needs the sharer's release in a share.
        assert_eq!(state.draft.rights, Rights::VIEW.union(Rights::TYPE));
        assert_eq!(state.draft.minutes, Some(60), "a guest always has an end");
        let grant = state.draft.grant(1000);
        assert_eq!(grant.expires_at, Some(1000 + 3600));
        // Codes and the comparison.
        assert_eq!(state.update(Msg::EnterCode), None, "no code yet");
        state.update(Msg::Code(Zeroizing::new(" ABCD-EFGH-JKMN ".into())));
        assert_eq!(
            state.update(Msg::EnterCode),
            Some(Request::EnterCode {
                code: Zeroizing::new("ABCD-EFGH-JKMN".into()),
                direct: None
            })
        );
        // Pairing directly: the address must carry a port.
        state.update(Msg::Address("192.168.1.20".into()));
        assert_eq!(state.update(Msg::EnterCode), None);
        assert!(matches!(state.result, Some((_, true))));
        state.update(Msg::Address(" [fd00::2]:7450 ".into()));
        assert_eq!(
            state.update(Msg::EnterCode),
            Some(Request::EnterCode {
                code: Zeroizing::new("ABCD-EFGH-JKMN".into()),
                direct: Some("[fd00::2]:7450".parse().unwrap())
            })
        );
        assert_eq!(state.result, None);
        assert_eq!(
            state.update(Msg::ShowDirectCode),
            Some(Request::ShowCode {
                typed: true,
                direct: true
            })
        );
        state.update(Msg::Address(String::new()));
        assert_eq!(state.update(Msg::Matches), None, "nothing to compare yet");
        state.pairing.phase = Some(Phase::Compare("1234 5678".into()));
        state.update(Msg::PairName("Phone".into()));
        let _ = sections(&state);
        assert!(matches!(
            state.update(Msg::Matches),
            Some(Request::Matches { name, grant }) if name == "Phone" && grant.level == TrustLevel::Guest
        ));
        // Devices: block, change, remove.
        state.rows = vec![listed(TrustLevel::Own)];
        let fingerprint = state.rows[0].fingerprint;
        assert_eq!(
            state.update(Msg::Block(fingerprint, true)),
            Some(Request::Block(fingerprint, true))
        );
        state.update(Msg::Edit(fingerprint));
        state.update(Msg::EditRight(Rights::FILES.bits(), false));
        let _ = sections(&state);
        let Some(Request::SetGrant(_, grant)) = state.update(Msg::SaveEdit) else {
            panic!("saved");
        };
        assert!(!grant.rights.contains(Rights::FILES) && grant.expires_at.is_none());
        // The security key: one request at a time, with the hint to touch it.
        state.update(Msg::Edit(fingerprint));
        let _ = sections(&state);
        assert_eq!(
            state.update(Msg::SecurityKey(fingerprint, true)),
            Some(Request::SecurityKey(fingerprint, true))
        );
        assert!(state.busy && state.result.is_some());
        assert_eq!(state.update(Msg::SecurityKey(fingerprint, true)), None);
        state.finished("done".into(), false);
        state.rows[0].security_key = true;
        assert!(detail(&state.rows[0]).contains("security key"));
        state.update(Msg::CancelEdit);
        state.update(Msg::AskRemove(fingerprint));
        let _ = sections(&state);
        assert_eq!(
            state.update(Msg::Remove),
            Some(Request::Remove(fingerprint))
        );
        // A code is never on screen in presentation mode.
        state.pairing = Pairing {
            phase: Some(Phase::Waiting),
            qr: None,
            typed: Some(Zeroizing::new("ABCD-EFGH-JKMN".into())),
            addresses: vec!["192.168.1.20:7450".into()],
        };
        present(true);
        crate::present_view::start_recording();
        let _ = sections(&state);
        let shown = crate::present_view::take_shown();
        present(false);
        assert!(!shown.iter().any(|t| t.contains("ABCD")), "{shown:?}");
        state.direct = true;
        let _ = sections(&state);
    }

    /// While another window runs remote access, this page only shows the devices: nothing it
    /// offers changes devices.toml, and it says where to change them.
    #[test]
    fn the_page_only_shows_the_devices_while_another_window_runs_remote_access() {
        let mut state = State {
            rows: vec![listed(TrustLevel::Own)],
            fingerprint: Some("AAAA".into()),
            elsewhere: true,
            ..State::default()
        };
        let fingerprint = state.rows[0].fingerprint;
        state.code = Zeroizing::new("ABCD-EFGH-JKMN".into());
        state.pairing.phase = Some(Phase::Compare("1234 5678".into()));
        for msg in [
            Msg::Create,
            Msg::AskRotate,
            Msg::Rotate,
            Msg::NameDone,
            Msg::ShowCode(true),
            Msg::ShowDirectCode,
            Msg::EnterCode,
            Msg::Matches,
            Msg::Block(fingerprint, true),
            Msg::Block(fingerprint, false),
            Msg::Edit(fingerprint),
            Msg::SaveEdit,
            Msg::SecurityKey(fingerprint, true),
            Msg::AskRemove(fingerprint),
            Msg::Remove,
        ] {
            let shown = format!("{msg:?}");
            assert_eq!(state.update(msg), None, "{shown}");
            assert_eq!(
                state.result,
                Some((
                    "Another Patina window runs remote access: change the devices there.".into(),
                    true
                )),
                "{shown}"
            );
            assert!(!state.busy && state.editing.is_none() && state.confirm_remove.is_none());
        }
        let _ = sections(&state);
        // Looking stays possible; once this window runs remote access, changing works again.
        assert_eq!(
            state.update(Msg::Shells(fingerprint)),
            Some(Request::Shells(Some(fingerprint)))
        );
        state.elsewhere = false;
        assert_eq!(
            state.update(Msg::Block(fingerprint, true)),
            Some(Request::Block(fingerprint, true))
        );
    }

    /// Presentation mode on or off for the views built now.
    fn present(on: bool) {
        let masker =
            on.then(|| std::rc::Rc::new(crate::present::Masker::new(&[], &[], vec![], vec![])));
        crate::present_view::set(masker);
    }

    #[test]
    fn every_copy_of_a_pairing_code_is_wiped() {
        fn wiped(_: &impl zeroize::ZeroizeOnDrop) {}
        let mut state = State::default();
        wiped(&state.code);
        state.update(Msg::Code(Zeroizing::new("ABCD-EFGH-JKMN".into())));
        match state.update(Msg::EnterCode) {
            Some(Request::EnterCode { code, .. }) => wiped(&code),
            other => panic!("{other:?}"),
        }
        let shown = Pairing {
            qr: Some(Zeroizing::new("PATINA-PAIR1:x".into())),
            ..Pairing::default()
        };
        wiped(shown.qr.as_ref().unwrap());
    }

    #[test]
    fn a_shown_pairing_code_hides_as_soon_as_presentation_mode_is_on() {
        let state = State {
            pairing: Pairing {
                phase: Some(Phase::Waiting),
                qr: Some(Zeroizing::new("PATINA-PAIR1:SECRETPAYLOAD".into())),
                typed: None,
                addresses: Vec::new(),
            },
            ..State::default()
        };
        present(true);
        crate::present_view::start_recording();
        let _ = sections(&state);
        let shown = crate::present_view::take_shown();
        present(false);
        assert!(
            !shown.iter().any(|t| t.contains("SECRETPAYLOAD")),
            "{shown:?}"
        );
    }

    #[test]
    fn a_typed_pairing_code_is_not_shown_in_presentation_mode() {
        let mut state = State::default();
        state.update(Msg::Code(Zeroizing::new("WXYZ-EFGH-JKMN".into())));
        present(true);
        crate::present_view::start_recording();
        let _ = sections(&state);
        let shown = crate::present_view::take_shown();
        present(false);
        assert!(!shown.iter().any(|t| t.contains("WXYZ")), "{shown:?}");
        crate::present_view::start_recording();
        let _ = sections(&state);
        assert!(crate::present_view::take_shown()
            .iter()
            .any(|t| t.contains("WXYZ")));
    }

    #[test]
    fn the_shells_of_a_device_open_close_and_show_what_the_rights_allow() {
        let mut state = State {
            rows: vec![listed(TrustLevel::Own)],
            ..State::default()
        };
        let device = state.rows[0].fingerprint;
        assert_eq!(
            state.update(Msg::Shells(device)),
            Some(Request::Shells(Some(device)))
        );
        let shell = ListedShell {
            id: 3,
            cols: 80,
            rows: 24,
            created: 1_700_000_000,
            last_active: 0,
            attached: true,
            name: String::new(),
            host: "web01".into(),
        };
        state.shells = Some(Shells {
            device,
            rights: Some(Rights::VIEW.union(Rights::NEW_SESSIONS)),
            list: vec![shell.clone()],
            problem: None,
        });
        let _ = sections(&state);
        let line = shell_detail(&shell);
        assert!(
            line.starts_with("web01 · 80×24 · started ") && line.ends_with(" · open elsewhere"),
            "{line}"
        );
        // Shown: the same button closes it.
        assert_eq!(
            state.update(Msg::Shells(device)),
            Some(Request::Shells(None))
        );
        assert_eq!(state.update(Msg::CloseShells), Some(Request::Shells(None)));
        assert_eq!(
            state.update(Msg::OpenShell(Some(3))),
            Some(Request::OpenShell(Some(3)))
        );
        assert_eq!(
            state.update(Msg::RefreshShells),
            Some(Request::RefreshShells)
        );
    }

    #[test]
    fn the_device_line_tells_level_rights_state_and_fingerprint() {
        let mut row = listed(TrustLevel::Trusted);
        let line = detail(&row);
        assert!(
            line.starts_with("Trusted · view, type · never connected · 1 connection · 1212 1212"),
            "{line}"
        );
        row.blocked = true;
        row.allowed_level = Some(TrustLevel::Guest);
        let line = detail(&row);
        assert!(
            line.contains("counts as Guest") && line.contains("blocked"),
            "{line}"
        );
    }
}
