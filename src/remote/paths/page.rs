// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Relays" and "Reachability" sections of the "Remote access" settings page (after the
//! devices' sections).
//!
//! A relay is added from the invitation line `patina-relay invite` prints (it carries the
//! relay's fingerprint, so it is pinned at once) or by hand with the one-time code: then the
//! relay's fingerprint is fetched and shown, and nothing is stored before the user confirms
//! it. The page hands every action over as a [`Request`] (`app.rs` does it).

use crate::present_view::text;
use iced::widget::{column, row};
use iced::{Alignment, Element, Length};
use zeroize::{Zeroize, Zeroizing};

use super::relays::Mode;
use crate::i18n::{fill, tr};
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field, field_button, locked_switch, muted, note_hint,
    path_row, secret_field, secret_row, section, segmented_of, setting, switch_with,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The ids of the text fields (keyboard focus).
pub const INVITE_FIELD: &str = "remote-relay-invite";
pub const NAME_FIELD: &str = "remote-relay-name";
pub const HOST_FIELD: &str = "remote-relay-host";
pub const PORT_FIELD: &str = "remote-relay-port";
pub const PATH_FIELD: &str = "remote-relay-path";
pub const CODE_FIELD: &str = "remote-relay-code";
pub const LISTEN_FIELD: &str = "remote-direct-listen";

/// A switch of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    /// Paired devices may connect to this device.
    Reachable,
    /// … also while no window is open (the session service).
    WhileClosed,
    /// The direct path (LAN, WireGuard).
    Direct,
}

/// A relay added by hand, before its fingerprint is confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hand {
    pub name: String,
    pub host: String,
    pub port: String,
    pub mode: Mode,
    pub path: String,
    /// The one-time code (every copy is wiped).
    pub code: Zeroizing<String>,
}

impl Default for Hand {
    fn default() -> Self {
        Self {
            name: String::new(),
            host: String::new(),
            port: "7443".into(),
            mode: Mode::Tls,
            path: "/".into(),
            code: Zeroizing::default(),
        }
    }
}

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Redeem an invitation line (pinned by the fingerprint in it).
    AddInvite(Zeroizing<String>),
    /// Fetch the fingerprint of a relay added by hand.
    Probe(Hand),
    /// The user confirmed the fingerprint shown: redeem the code with it pinned.
    Pin,
    CancelProbe,
    Remove(String),
    /// Moves a relay one place up (the order relays are tried in).
    Up(String),
    Set(Toggle, bool),
    /// The direct path's listen addresses.
    Listen(Vec<std::net::SocketAddr>),
    /// A device's relays (in order) and its direct address.
    Route {
        device: String,
        relays: Vec<String>,
        direct: Option<std::net::SocketAddr>,
    },
    /// Relay management (`remote::team`).
    Team(crate::remote::team::page::Request),
}

/// A relay as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayRow {
    pub name: String,
    pub address: String,
    pub fingerprint: String,
    /// Connected (with the outer layer), connecting, or why not.
    pub state: String,
    /// The connection is not post-quantum or failed.
    pub warn: bool,
    /// Preset by the system policy (cannot be removed here).
    pub preset: bool,
    /// Not allowed by the system policy.
    pub refused: Option<String>,
}

/// A paired device's paths as the page edits them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceRow {
    pub name: String,
    /// The fingerprint in its kept form (64 hex digits).
    pub device: String,
    pub relays: String,
    pub direct: String,
}

/// The fingerprint fetched from a relay added by hand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probed {
    pub fingerprint: String,
    pub outer: String,
    pub pq: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub relays: Vec<RelayRow>,
    pub devices: Vec<DeviceRow>,
    pub reachable: bool,
    pub while_closed: bool,
    pub direct: bool,
    /// The policy forbids the direct path.
    pub direct_locked: bool,
    pub listen: String,
    /// The policy switched remote access off.
    pub off: bool,
    /// The policy allows only its own relays.
    pub only_preset: bool,
    /// Where the remote end stands (running, or why not).
    pub status: Option<(String, bool)>,
    pub invite: Zeroizing<String>,
    pub hand: Hand,
    pub hand_open: bool,
    pub probed: Option<Probed>,
    pub busy: bool,
    pub confirm_remove: Option<String>,
    /// The outcome of the last action; `true`: an error.
    pub result: Option<(String, bool)>,
    /// Relay management.
    pub team: crate::remote::team::page::State,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Invite(Zeroizing<String>),
    AddInvite,
    OpenHand(bool),
    HandName(String),
    HandHost(String),
    HandPort(String),
    HandMode(Mode),
    HandPath(String),
    HandCode(Zeroizing<String>),
    Probe,
    Pin,
    CancelProbe,
    AskRemove(String),
    Remove,
    CancelRemove,
    Up(String),
    Set(Toggle, bool),
    Listen(String),
    ListenDone,
    DeviceRelays(usize, String),
    DeviceDirect(usize, String),
    SaveDevice(usize),
    Team(crate::remote::team::page::Msg),
}

/// Comma- or space-separated socket addresses; `Err` names the first that is not one.
pub fn parse_addresses(text: &str) -> Result<Vec<std::net::SocketAddr>, String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().map_err(|_| s.to_owned()))
        .collect()
}

impl State {
    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Invite(text) => self.invite = text,
            Msg::AddInvite => {
                let line = Zeroizing::new(self.invite.trim().to_owned());
                if line.is_empty() || self.busy {
                    return None;
                }
                self.busy = true;
                self.result = None;
                return Some(Request::AddInvite(line));
            }
            Msg::OpenHand(open) => self.hand_open = open,
            Msg::HandName(v) => self.hand.name = v,
            Msg::HandHost(v) => self.hand.host = v.trim().to_owned(),
            Msg::HandPort(v) => self.hand.port = v.trim().to_owned(),
            Msg::HandMode(m) => {
                if m == Mode::Proxy && self.hand.port == "7443" {
                    self.hand.port = "443".into();
                }
                self.hand.mode = m;
            }
            Msg::HandPath(v) => self.hand.path = v.trim().to_owned(),
            Msg::HandCode(v) => self.hand.code = v,
            Msg::Probe => {
                if self.busy {
                    return None;
                }
                self.busy = true;
                self.result = None;
                self.probed = None;
                return Some(Request::Probe(self.hand.clone()));
            }
            Msg::Pin => {
                if self.busy || self.probed.is_none() {
                    return None;
                }
                self.busy = true;
                return Some(Request::Pin);
            }
            Msg::CancelProbe => {
                self.probed = None;
                return Some(Request::CancelProbe);
            }
            Msg::AskRemove(name) => self.confirm_remove = Some(name),
            Msg::CancelRemove => self.confirm_remove = None,
            Msg::Remove => return self.confirm_remove.take().map(Request::Remove),
            Msg::Up(name) => return Some(Request::Up(name)),
            Msg::Set(toggle, on) => return Some(Request::Set(toggle, on)),
            Msg::Listen(text) => self.listen = text,
            Msg::ListenDone => match parse_addresses(&self.listen) {
                Ok(list) => return Some(Request::Listen(list)),
                Err(bad) => {
                    self.result = Some((
                        fill(
                            tr("“{text}” is not an address with a port."),
                            &[("text", &bad)],
                        ),
                        true,
                    ))
                }
            },
            Msg::DeviceRelays(i, text) => {
                if let Some(d) = self.devices.get_mut(i) {
                    d.relays = text;
                }
            }
            Msg::DeviceDirect(i, text) => {
                if let Some(d) = self.devices.get_mut(i) {
                    d.direct = text;
                }
            }
            Msg::Team(m) => return self.team.update(m).map(Request::Team),
            Msg::SaveDevice(i) => {
                let d = self.devices.get(i)?;
                let relays: Vec<String> = d
                    .relays
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                if let Some(unknown) = relays
                    .iter()
                    .find(|n| !self.relays.iter().any(|r| &r.name == *n))
                {
                    self.result = Some((
                        fill(
                            tr("There is no relay named “{name}”."),
                            &[("name", unknown)],
                        ),
                        true,
                    ));
                    return None;
                }
                let direct = match d.direct.trim() {
                    "" => None,
                    text => match text.parse::<std::net::SocketAddr>() {
                        Ok(a) if super::relays::listen_ok(&a) => Some(a),
                        _ => {
                            self.result = Some((
                                fill(
                                    tr("“{text}” is not an address with a port."),
                                    &[("text", text)],
                                ),
                                true,
                            ));
                            return None;
                        }
                    },
                };
                return Some(Request::Route {
                    device: d.device.clone(),
                    relays,
                    direct,
                });
            }
        }
        None
    }

    /// The application finished an action.
    pub fn finished(&mut self, text: String, error: bool) {
        self.busy = false;
        self.result = Some((text, error));
        if !error {
            self.invite.zeroize();
        }
    }
}

fn msg(msg: Msg) -> Message {
    Message::RemotePaths(msg)
}

fn relays(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = vec![muted(
        tr("A relay forwards the encrypted traffic between your devices when they cannot reach each other directly. Run your own (patina-relay) and add it with the invitation line it prints; Patina connects only to relays listed here.")
            .to_owned(),
    )];
    if state.off {
        rows.push(note_hint(
            tr("The system policy switched remote access off.").to_owned(),
        ));
    } else if state.only_preset {
        rows.push(note_hint(
            tr("The system policy allows only the relays it sets.").to_owned(),
        ));
    }
    rows.push(muted(
        tr("Relays and reverse proxies without a post-quantum key exchange in TLS are refused, and the access key is never sent to them.").to_owned(),
    ));
    if state.relays.is_empty() {
        rows.push(muted(tr("No relays yet.").to_owned()));
    }
    for (i, relay) in state.relays.iter().enumerate() {
        if state.confirm_remove.as_ref() == Some(&relay.name) {
            rows.push(confirm_row(
                &fill(
                    tr("Remove the relay “{name}” and its access key?"),
                    &[("name", &relay.name)],
                ),
                msg(Msg::CancelRemove),
                tr("Remove"),
                msg(Msg::Remove),
            ));
            continue;
        }
        let mut detail = vec![relay.address.clone(), relay.fingerprint.clone()];
        if relay.preset {
            detail.push(tr("set by the system policy").to_owned());
        }
        let mut texts = column![
            text(relay.name.clone()).size(dim::font_ui()),
            crate::overlay::hint(detail.join(" · ")),
        ]
        .spacing(dim::space_xxs())
        .width(Length::Fill);
        texts = texts.push(match &relay.refused {
            Some(why) => error_hint(why.clone()),
            None if relay.warn => error_hint(relay.state.clone()),
            None => muted(relay.state.clone()),
        });
        let mut line = row![texts]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .padding([dim::scaled(10.0), 0.0]);
        if i > 0 {
            line = line.push(button_of(
                tr("Up"),
                ButtonKind::Secondary,
                Some(msg(Msg::Up(relay.name.clone()))),
            ));
        }
        line = line.push(crate::remote::team::page::button(&state.team, &relay.name));
        if !relay.preset {
            line = line.push(button_of(
                tr("Remove"),
                ButtonKind::Secondary,
                Some(msg(Msg::AskRemove(relay.name.clone()))),
            ));
        }
        rows.push(line.into());
    }
    if let Some((text, error)) = &state.result {
        rows.push(if *error {
            error_hint(text.clone())
        } else {
            muted(text.clone())
        });
    }
    let can = !state.off && !state.busy;
    rows.push(setting(
        tr("Add a relay").to_owned(),
        Some(tr("Paste the line patina-relay invite printed (it begins with patina-relay://). The relay's fingerprint in it is pinned.").to_owned()),
        row![].into(),
    ));
    // The line holds the relay's one-time code, which the masking cannot recognise.
    rows.push(secret_row(
        INVITE_FIELD,
        "patina-relay://…",
        &state.invite,
        crate::present_view::active(),
        |t| msg(Msg::Invite(Zeroizing::new(t))),
        can.then_some(msg(Msg::AddInvite)),
        field_button(
            if state.busy {
                tr("Adding…")
            } else {
                tr("Add")
            },
            ButtonKind::Primary,
            (can && !state.invite.trim().is_empty()).then_some(msg(Msg::AddInvite)),
        ),
    ));
    rows.push(hand(state, can));
    section(Some(tr("Relays")), rows)
}

fn hand(state: &State, can: bool) -> Element<'_, Message> {
    if !state.hand_open {
        return row![button_of(
            tr("Add by hand…"),
            ButtonKind::Secondary,
            Some(msg(Msg::OpenHand(true))),
        )]
        .into();
    }
    let h = &state.hand;
    let mut col = column![].spacing(dim::space_s());
    col = col.push(
        row![
            field(
                NAME_FIELD,
                tr("Name"),
                &h.name,
                |t| msg(Msg::HandName(t)),
                Length::FillPortion(2)
            ),
            field(
                HOST_FIELD,
                tr("Host"),
                &h.host,
                |t| msg(Msg::HandHost(t)),
                Length::FillPortion(3)
            ),
            field(
                PORT_FIELD,
                tr("Port"),
                &h.port,
                |t| msg(Msg::HandPort(t)),
                Length::FillPortion(1)
            ),
        ]
        .spacing(dim::space_m()),
    );
    let modes: Vec<(Mode, String)> = vec![
        (Mode::Tls, tr("TLS").to_owned()),
        (Mode::Wss, tr("WebSocket").to_owned()),
        (Mode::Proxy, tr("Behind a reverse proxy").to_owned()),
    ];
    col = col.push(segmented_of(modes, h.mode, |m| msg(Msg::HandMode(m))));
    if h.mode != Mode::Tls {
        col = col.push(field(
            PATH_FIELD,
            tr("WebSocket path"),
            &h.path,
            |t| msg(Msg::HandPath(t)),
            Length::Fill,
        ));
    }
    col = col.push(secret_field(
        CODE_FIELD,
        tr("One-time code from patina-relay invite"),
        &h.code,
        |t| msg(Msg::HandCode(Zeroizing::new(t))),
        Length::Fill,
    ));
    match &state.probed {
        Some(p) => {
            col = col.push(muted(
                tr("Compare this fingerprint with the one patina-relay prints on the relay (patina-relay fingerprint). Add the relay only if they are the same.").to_owned(),
            ));
            col = col.push(
                text(p.fingerprint.clone())
                    .size(dim::font_small())
                    .font(crate::fonts::TERMINAL_FONT),
            );
            col = col.push(if p.pq {
                muted(p.outer.clone())
            } else {
                error_hint(p.outer.clone())
            });
            col = col.push(
                row![
                    button_of(
                        tr("Cancel"),
                        ButtonKind::Secondary,
                        Some(msg(Msg::CancelProbe))
                    ),
                    button_of(
                        tr("Same fingerprint: add"),
                        ButtonKind::Primary,
                        (!state.busy).then_some(msg(Msg::Pin)),
                    ),
                ]
                .spacing(dim::space_m()),
            );
        }
        None => {
            col = col.push(
                row![
                    button_of(
                        tr("Cancel"),
                        ButtonKind::Secondary,
                        Some(msg(Msg::OpenHand(false)))
                    ),
                    button_of(
                        if state.busy {
                            tr("Connecting…")
                        } else {
                            tr("Fetch fingerprint")
                        },
                        ButtonKind::Primary,
                        (can && !h.host.is_empty() && !h.name.trim().is_empty())
                            .then_some(msg(Msg::Probe)),
                    ),
                ]
                .spacing(dim::space_m()),
            );
        }
    }
    col.into()
}

fn switch_row<'a>(
    label: &str,
    hint: String,
    on: bool,
    locked: bool,
    toggle: Toggle,
) -> Element<'a, Message> {
    let control = if locked {
        locked_switch(on)
    } else {
        switch_with(on, move |v| msg(Msg::Set(toggle, v)))
    };
    setting(label.to_owned(), Some(hint), control)
}

fn reachability(state: &State) -> Element<'_, Message> {
    let mut rows = Vec::new();
    if let Some((text, error)) = &state.status {
        rows.push(if *error {
            error_hint(text.clone())
        } else {
            muted(text.clone())
        });
    }
    rows.push(switch_row(
        tr("Paired devices may connect to this device"),
        tr("Off: this device only connects to others; it holds no address for them and answers nobody.").to_owned(),
        state.reachable,
        state.off,
        Toggle::Reachable,
    ));
    rows.push(switch_row(
        tr("Also while Patina is closed"),
        tr("The session service keeps the kept shells reachable for your own devices while no window is open. Trusted devices and guests need a window, since someone has to allow them.").to_owned(),
        state.while_closed,
        state.off || !state.reachable,
        Toggle::WhileClosed,
    ));
    rows.push(switch_row(
        tr("Direct path (LAN, WireGuard)"),
        if state.direct_locked {
            tr("The system policy does not allow the direct path.").to_owned()
        } else {
            tr("Listens only on the addresses below, never on all interfaces. Unknown devices get no answer.").to_owned()
        },
        state.direct && !state.direct_locked,
        state.direct_locked || state.off,
        Toggle::Direct,
    ));
    if state.direct && !state.direct_locked {
        rows.push(setting(
            tr("Listen addresses").to_owned(),
            Some(tr("This device's addresses with a port, e.g. 192.168.1.10:7450 or the WireGuard address. Enter saves.").to_owned()),
            row![].into(),
        ));
        rows.push(path_row(
            LISTEN_FIELD,
            "192.168.1.10:7450",
            &state.listen,
            |t| msg(Msg::Listen(t)),
            Some(msg(Msg::ListenDone)),
            field_button(
                tr("Save"),
                ButtonKind::Secondary,
                Some(msg(Msg::ListenDone)),
            ),
        ));
    }
    section(Some(tr("Reachability")), rows)
}

fn routes(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = vec![muted(
        tr("How this device reaches each paired device: its direct address (tried first) and the relays to use, in order, separated by commas. Empty: all relays.").to_owned(),
    )];
    if state.devices.is_empty() {
        rows.push(muted(tr("No paired devices yet.").to_owned()));
    }
    for (i, d) in state.devices.iter().enumerate() {
        // Not a `setting` row: a device's name is the user's, never a search entry.
        rows.push(text(d.name.clone()).size(dim::font_ui()).into());
        rows.push(
            row![
                text_field(&d.relays, tr("Relays, e.g. home, work"), move |t| msg(
                    Msg::DeviceRelays(i, t)
                )),
                text_field(&d.direct, tr("Direct address (optional)"), move |t| msg(
                    Msg::DeviceDirect(i, t)
                )),
                button_of(
                    tr("Save"),
                    ButtonKind::Secondary,
                    Some(msg(Msg::SaveDevice(i)))
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        );
    }
    section(Some(tr("Paths to paired devices")), rows)
}

/// A field without a keyboard id of its own (one per device row).
fn text_field<'a>(
    value: &str,
    placeholder: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    crate::present_view::text_input(placeholder, value)
        .on_input(on_input)
        .size(dim::font_ui())
        .padding([dim::scaled(10.0), dim::space_l()])
        .width(Length::Fill)
        .style(crate::overlay::input_style(dim::radius_button_large()))
        .into()
}

/// The page's sections after the devices' ones.
pub fn sections(state: &State) -> Vec<Element<'_, Message>> {
    let mut all = vec![relays(state)];
    all.extend(crate::remote::team::page::section_of(&state.team));
    all.extend([reachability(state), routes(state)]);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_checks_what_it_hands_over() {
        let mut state = State {
            relays: vec![RelayRow {
                name: "home".into(),
                address: String::new(),
                fingerprint: String::new(),
                state: String::new(),
                warn: false,
                preset: false,
                refused: None,
            }],
            devices: vec![DeviceRow {
                name: "Laptop".into(),
                device: "ab".repeat(32),
                ..DeviceRow::default()
            }],
            ..State::default()
        };
        assert_eq!(state.update(Msg::AddInvite), None);
        state.update(Msg::Invite(Zeroizing::new(" patina-relay://x ".into())));
        assert_eq!(
            state.update(Msg::AddInvite),
            Some(Request::AddInvite(Zeroizing::new(
                "patina-relay://x".into()
            )))
        );
        // Busy: a second click does nothing.
        assert_eq!(state.update(Msg::AddInvite), None);
        state.finished("ok".into(), false);
        assert!(state.invite.is_empty());
        // Nothing to pin before a fingerprint was fetched.
        assert_eq!(state.update(Msg::Pin), None);
        state.update(Msg::Listen("10.0.0.2:7450, nonsense".into()));
        assert_eq!(state.update(Msg::ListenDone), None);
        assert!(state.result.as_ref().is_some_and(|(_, e)| *e));
        state.update(Msg::Listen("10.0.0.2:7450 [fd00::2]:7450".into()));
        assert!(matches!(state.update(Msg::ListenDone), Some(Request::Listen(l)) if l.len() == 2));
        state.update(Msg::DeviceRelays(0, "home, work".into()));
        assert_eq!(state.update(Msg::SaveDevice(0)), None);
        state.update(Msg::DeviceRelays(0, "home".into()));
        state.update(Msg::DeviceDirect(0, "0.0.0.0:7450".into()));
        assert_eq!(state.update(Msg::SaveDevice(0)), None);
        state.update(Msg::DeviceDirect(0, "192.168.1.20:7450".into()));
        assert_eq!(
            state.update(Msg::SaveDevice(0)),
            Some(Request::Route {
                device: "ab".repeat(32),
                relays: vec!["home".into()],
                direct: Some("192.168.1.20:7450".parse().unwrap()),
            })
        );
        state.update(Msg::HandMode(Mode::Proxy));
        assert_eq!(state.hand.port, "443");
    }

    #[test]
    fn every_copy_of_a_relay_code_is_wiped() {
        fn wiped(_: &impl zeroize::ZeroizeOnDrop) {}
        let mut state = State::default();
        wiped(&state.invite);
        wiped(&state.hand.code);
        state.update(Msg::Invite(Zeroizing::new("patina-relay://x".into())));
        match state.update(Msg::AddInvite) {
            Some(Request::AddInvite(line)) => wiped(&line),
            other => panic!("{other:?}"),
        }
        let invite = crate::remote::paths::relays::parse_invite(&format!(
            "patina-relay://relay.example.org?mode=tls&fp={}&code={}",
            "ab".repeat(32),
            crate::remote::paths::relays::tests::CODE
        ))
        .unwrap();
        wiped(&invite.code);
    }

    #[test]
    fn relay_codes_are_not_shown_in_presentation_mode() {
        let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
        let mut state = State {
            invite: Zeroizing::new("patina-relay://myrelay.de:7443?mode=tls&code=wxyz-efgh".into()),
            hand_open: true,
            ..State::default()
        };
        state.hand.code = Zeroizing::new("wxyz-efgh".into());
        let shown = |state: &State| {
            crate::present_view::start_recording();
            let _ = sections(state);
            crate::present_view::take_shown()
        };
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        let presenting = shown(&state);
        crate::present_view::set(None);
        assert!(
            !presenting.iter().any(|t| t.contains("wxyz")),
            "{presenting:?}"
        );
        assert!(shown(&state).iter().any(|t| t.contains("wxyz")));
    }
}
