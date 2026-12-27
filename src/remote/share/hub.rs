// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of live sharing on this device, both as sharer and as viewer, and every rule
//! about it: who may watch, who may type, when a viewer is dropped, what goes on the wire.
//!
//! The hub owns no socket and no window. It talks to the transport through [`Links`] (the
//! end-to-end connections to paired devices) and to the device store through [`Devices`]
//! (who a peer is, what it may, guest codes, the remote-access evidence log); what the
//! application has to do comes back as [`Effect`]s. So everything here runs in tests with
//! in-process fakes, and the application glue (`app.rs`) stays thin.
//!
//! Rules, enforced on the sharer's side (the viewer's side only mirrors them for its display):
//! * A viewer gets only what the shared pane shows, masked by presentation mode, and only
//!   after it accepted the offer; a paired device needs the right to watch at its trust level.
//! * Typing starts off for everybody. The sharer allows it per viewer; an own or trusted
//!   device also needs the right to type at its level, a guest gets it only through this
//!   explicit grant (and only until its time ends). Revoking, blocking the device, a narrower
//!   grant or the end of a guest's time take effect for the very next key: each key is checked
//!   when it arrives, not only on the next tick.
//! * Granted input goes the way of typed input and pastes in Patina (`Effect::Input`): the
//!   live-host guard, the paste cleaning and its questions apply.
//! * A connection whose status deviates (a new key of the peer, an outer layer that is not
//!   post-quantum) gets no offer and no screen until the user answered the question.
//! * Every share, viewer, grant, revoke and end goes into the evidence log on both sides.

use std::time::Duration;

use patina_link::{Fingerprint, Grant, Rights, Suite, TrustLevel};
use zeroize::Zeroizing;

use super::policy::SharePolicy;
use super::proto::ShareMsg;
use super::screen::{self, InputSplitter, Snapshot, Typed, ViewerScreen};
use crate::i18n::{fill, tr};
use crate::session::PaneId;

/// A connection of the transport (paths part of remote access).
pub type ConnId = u64;

/// How a connection reaches the peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathKind {
    /// LAN or WireGuard, without a relay.
    Direct,
    /// Through the relay of this name (as the user registered it).
    Relay(String),
}

/// The layer around the end-to-end session (TLS to a relay).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outer {
    /// None (the direct path carries only the end-to-end session).
    None,
    /// TLS 1.3 with this key exchange group.
    Tls { group: String, post_quantum: bool },
}

/// What the transport knows about a connection, for the security status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionFacts {
    /// The verified peer (its root key's fingerprint).
    pub peer: Fingerprint,
    /// `Session::info().suite`: the status names its algorithms from it, never by itself.
    pub suite: Suite,
    pub path: PathKind,
    pub outer: Outer,
    /// Time to the next key update of the end-to-end session.
    pub next_rekey: Option<Duration>,
    /// The peer presented another device or KEM key than last time (a valid rotation under
    /// its pinned root key, else there would be no connection).
    pub peer_key_changed: bool,
}

/// The end-to-end connections to paired devices (provided by the paths part).
pub trait Links {
    /// A connection to a paired device (an open one is reused); `None` if it cannot be made.
    /// Messages sent before it is up wait in the transport.
    fn open(&mut self, peer: &Fingerprint) -> Option<ConnId>;
    /// Sends one session payload (the transport encrypts it); false if the connection is gone.
    fn send(&mut self, conn: ConnId, payload: &[u8]) -> bool;
    fn close(&mut self, conn: ConnId);
    /// Ends every connection (emergency stop).
    fn close_all(&mut self);
    fn facts(&self, conn: ConnId) -> Option<ConnectionFacts>;
    fn connections(&self) -> Vec<ConnId>;
}

/// A paired device that is let in now (not blocked, expired or kept out by the policy), its
/// grant as it counts (clamped by the policy).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub fingerprint: Fingerprint,
    pub name: String,
    pub grant: Grant,
}

/// A one-time code for a guest (the device store runs the pairing with it).
pub struct GuestInvite {
    pub id: u64,
    /// The code the guest types (`ABCD-EFGH-JKMN`).
    pub code: Zeroizing<String>,
}

/// Where the pairing of a guest's one-time code stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteState {
    /// The code is shown; the guest has not answered yet.
    Waiting,
    /// Both sides have the result: the users compare these digits.
    Compare(String),
    /// The digits matched and the guest is paired (this fingerprint): it may connect.
    Paired(Fingerprint),
    /// It failed (a text for the user); the code is used up.
    Failed(String),
}

/// The device store: the registry of paired devices and running connections
/// (`remote/devices`, see [`super::registry`]); fakes in the tests.
pub trait Devices {
    /// A paired device that is let in now.
    fn device(&self, peer: &Fingerprint) -> Option<Device>;
    fn devices(&self) -> Vec<Device>;
    /// Whether the device `peer` on connection `conn` may use `right` in a shared pane now:
    /// this device's current grant decides (asked for every frame; `now` for stores without
    /// a clock of their own).
    fn allows(&self, conn: ConnId, peer: &Fingerprint, right: Rights, now: u64) -> bool;
    /// A one-time code for a guest whose grant ends at `until` (Unix seconds); the pairing
    /// with it runs in the background.
    fn invite_guest(&mut self, until: u64) -> Result<GuestInvite, String>;
    fn invite_state(&self, id: u64) -> InviteState;
    /// The users compared the digits of a guest's pairing: `matches` stores the guest.
    fn confirm_invite(&mut self, id: u64, matches: bool) -> Result<(), String>;
    fn cancel_invite(&mut self, id: u64);
    /// Every guest's grant ends now (screen lock, idle, emergency stop).
    fn end_guest_grants(&mut self);
    /// Every running connection ends (emergency stop).
    fn end_all(&mut self);
    /// The user accepted the peer's new key.
    fn accept_peer_key(&mut self, peer: &Fingerprint);
    /// An entry of the remote-access evidence log (fixed English text).
    fn record(&mut self, entry: &str);
    /// Where guests' pairings meet (the connection layer's; `None` until it is set up).
    fn set_rendezvous(
        &mut self,
        _rendezvous: Option<std::sync::Arc<dyn crate::remote::devices::pairing::Rendezvous>>,
    ) {
    }
}

/// What the hub needs for one step, and what it leaves for the application.
pub struct Env<'a> {
    pub links: &'a mut dyn Links,
    pub devices: &'a mut dyn Devices,
    pub policy: &'a SharePolicy,
    /// Connections whose outer layer is not post-quantum end at once (setting or policy).
    pub outer_pq_only: bool,
    /// Unix seconds.
    pub now: u64,
    pub effects: Vec<Effect>,
}

impl Env<'_> {
    /// An evidence entry: the remote-access log, and the pane's own log if it records.
    fn evidence(&mut self, pane: Option<PaneId>, text: String) {
        self.devices.record(&text);
        if let Some(pane) = pane {
            self.effects.push(Effect::Note { pane, text });
        }
    }

    fn send(&mut self, conn: ConnId, msg: &ShareMsg) -> bool {
        self.links.send(conn, &msg.encode())
    }

    fn name(&self, peer: &Fingerprint) -> String {
        self.devices
            .device(peer)
            .map(|device| device.name)
            .unwrap_or_else(|| peer.short())
    }
}

/// What the application does for the hub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Granted input of a viewer for the shared pane (through Patina's input checks).
    Input { pane: PaneId, typed: Typed },
    /// The user accepted an offer: open the read-only tab, then call [`Hub::view_opened`].
    OpenView {
        view: u64,
        title: String,
        from: String,
    },
    /// Bytes for the read-only tab's terminal.
    Draw { pane: PaneId, bytes: Vec<u8> },
    /// A short message for the user.
    Notice(String),
    /// An offer or a question waits: show the remote access panel.
    Attention,
    /// An evidence entry for the pane's own log (when it records).
    Note { pane: PaneId, text: String },
}

/// Why sharing was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The system policy forbids sharing.
    Policy,
    /// The system policy forbids sharing panes the hint flags.
    Flagged,
    /// The system policy forbids guests.
    Guests,
    /// Nobody to share with.
    NoViewers,
    /// This device may not watch (or type) at its trust level.
    NoRight(String),
    /// The device store could not make a guest code.
    Invite(String),
}

impl Refusal {
    pub fn text(&self) -> String {
        match self {
            Refusal::Policy => tr("The system policy does not allow sharing panes.").to_owned(),
            Refusal::Flagged => {
                tr("The system policy does not allow sharing panes of flagged hosts or VPNs.")
                    .to_owned()
            }
            Refusal::Guests => tr("The system policy does not allow guests.").to_owned(),
            Refusal::NoViewers => tr("Choose a device or invite a guest.").to_owned(),
            Refusal::NoRight(name) => fill(
                tr("“{name}” may not do that at its trust level."),
                &[("name", name)],
            ),
            Refusal::Invite(why) => why.clone(),
        }
    }
}

/// A status deviation that needs the user's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deviation {
    NewPeerKey,
    OuterNotPq,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub conn: ConnId,
    pub peer: Fingerprint,
    pub deviation: Deviation,
}

/// Someone who watches (or was offered) one of my shares.
#[derive(Debug)]
pub struct Viewer {
    pub conn: ConnId,
    pub peer: Fingerprint,
    pub name: String,
    pub guest: bool,
    /// A guest's end (Unix seconds).
    pub until: Option<u64>,
    pub offered: bool,
    pub watching: bool,
    pub may_type: bool,
    /// What it has of the screen.
    sent: Option<Snapshot>,
}

/// A one-time code waiting for its guest.
pub struct Invite {
    pub id: u64,
    pub code: Zeroizing<String>,
    pub until: u64,
}

/// A pane I share.
pub struct Share {
    pub id: u32,
    pub pane: PaneId,
    pub title: String,
    pub viewers: Vec<Viewer>,
    pub invites: Vec<Invite>,
}

/// A share of another device I watch.
#[derive(Debug)]
pub struct View {
    pub id: u64,
    pub conn: ConnId,
    pub share: u32,
    pub name: String,
    pub title: String,
    /// The read-only tab's pane, once open.
    pub pane: Option<PaneId>,
    pub may_type: bool,
    pub ended: bool,
    screen: ViewerScreen,
    input: InputSplitter,
    /// Drawing that came before the tab was open.
    backlog: Vec<u8>,
}

/// A share another device offered me.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub conn: ConnId,
    pub share: u32,
    pub peer: Fingerprint,
    pub name: String,
    pub title: String,
}

/// Longest shown title (characters).
const MAX_SHOWN_TITLE: usize = 80;
/// Most offers waiting from one connection; more are declined without asking anybody.
const MAX_OFFERS: usize = 8;

#[derive(Default)]
pub struct Hub {
    next_share: u32,
    next_view: u64,
    pub shares: Vec<Share>,
    pub views: Vec<View>,
    pub offers: Vec<Offer>,
    pub questions: Vec<Question>,
    /// Deviations the user accepted, per connection.
    accepted: Vec<(ConnId, Deviation)>,
}

impl Hub {
    /// Whether anything is going on (the application ticks only then).
    pub fn active(&self) -> bool {
        !self.shares.is_empty()
            || !self.views.is_empty()
            || !self.offers.is_empty()
            || !self.questions.is_empty()
    }

    pub fn share_of(&self, pane: PaneId) -> Option<&Share> {
        self.shares.iter().find(|share| share.pane == pane)
    }

    pub fn view_of(&self, pane: PaneId) -> Option<&View> {
        self.views.iter().find(|view| view.pane == Some(pane))
    }

    /// Whether any guest watches or is invited (screen lock and idle end them).
    pub fn has_guests(&self) -> bool {
        self.shares
            .iter()
            .any(|share| !share.invites.is_empty() || share.viewers.iter().any(|v| v.guest))
    }

    /// Shares `pane` with the paired devices `peers` and, with `guest_minutes`, makes a
    /// one-time code for a guest. A pane already shared gets the new viewers.
    #[allow(
        clippy::too_many_arguments,
        reason = "what is shared, with whom and how, all from the form"
    )]
    pub fn share(
        &mut self,
        pane: PaneId,
        title: &str,
        peers: &[Fingerprint],
        guest_minutes: Option<u32>,
        flagged: bool,
        env: &mut Env<'_>,
    ) -> Result<u32, Refusal> {
        if !env.policy.sharing {
            return Err(Refusal::Policy);
        }
        if flagged && !env.policy.share_flagged {
            return Err(Refusal::Flagged);
        }
        if guest_minutes.is_some() && !env.policy.guest_sharing {
            return Err(Refusal::Guests);
        }
        if peers.is_empty() && guest_minutes.is_none() {
            return Err(Refusal::NoViewers);
        }
        let mut devices = Vec::new();
        for peer in peers {
            let device = env.devices.device(peer).ok_or(Refusal::NoViewers)?;
            if !device.grant.effective(env.now).contains(Rights::VIEW) {
                return Err(Refusal::NoRight(device.name));
            }
            devices.push(device);
        }
        let invite = guest_minutes
            .map(|minutes| {
                let until = env.now + u64::from(minutes.max(1)) * 60;
                env.devices
                    .invite_guest(until)
                    .map(|invite| Invite {
                        id: invite.id,
                        code: invite.code,
                        until,
                    })
                    .map_err(Refusal::Invite)
            })
            .transpose()?;
        let index = match self.shares.iter().position(|share| share.pane == pane) {
            Some(index) => index,
            None => {
                self.next_share = self.next_share.wrapping_add(1);
                self.shares.push(Share {
                    id: self.next_share,
                    pane,
                    title: crate::cleantext::one_line_max(title, MAX_SHOWN_TITLE),
                    viewers: Vec::new(),
                    invites: Vec::new(),
                });
                self.shares.len() - 1
            }
        };
        let share = &mut self.shares[index];
        for device in devices {
            if share.viewers.iter().any(|v| v.peer == device.fingerprint) {
                continue;
            }
            let Some(conn) = env.links.open(&device.fingerprint) else {
                env.effects.push(Effect::Notice(fill(
                    tr("“{name}” cannot be reached."),
                    &[("name", &device.name)],
                )));
                continue;
            };
            env.evidence(
                Some(pane),
                format!(
                    "Pane \"{}\" offered to {} ({})",
                    share.title,
                    device.name,
                    device.fingerprint.short()
                ),
            );
            share.viewers.push(Viewer {
                conn,
                peer: device.fingerprint,
                name: device.name,
                guest: device.grant.level == TrustLevel::Guest,
                until: device.grant.expires_at,
                offered: false,
                watching: false,
                may_type: false,
                sent: None,
            });
        }
        if let Some(invite) = invite {
            env.evidence(
                Some(pane),
                format!(
                    "One-time code for a guest made for pane \"{}\", valid for {} minutes",
                    share.title,
                    (invite.until - env.now) / 60
                ),
            );
            share.invites.push(invite);
        }
        let id = share.id;
        self.offer_pending(env);
        Ok(id)
    }

    /// The guest of a one-time code paired and its connection is up (the device store
    /// confirmed it): it gets the offer. The code is used up.
    pub fn guest_joined(&mut self, invite: u64, conn: ConnId, env: &mut Env<'_>) {
        let Some(share) = self
            .shares
            .iter_mut()
            .find(|share| share.invites.iter().any(|i| i.id == invite))
        else {
            return;
        };
        let at = share.invites.iter().position(|i| i.id == invite);
        let Some(invite) = at.map(|at| share.invites.remove(at)) else {
            return;
        };
        let Some(peer) = env.links.facts(conn).map(|facts| facts.peer) else {
            return;
        };
        let Some(device) = env.devices.device(&peer) else {
            return;
        };
        let until = device
            .grant
            .expires_at
            .unwrap_or(invite.until)
            .min(invite.until);
        env.evidence(
            Some(share.pane),
            format!(
                "Guest {} ({}) joined pane \"{}\"",
                device.name,
                peer.short(),
                share.title
            ),
        );
        share.viewers.push(Viewer {
            conn,
            peer,
            name: device.name,
            guest: true,
            until: Some(until),
            offered: false,
            watching: false,
            may_type: false,
            sent: None,
        });
        self.offer_pending(env);
    }

    /// A session payload from `conn`. Anything malformed is dropped without an answer.
    pub fn receive(&mut self, conn: ConnId, bytes: &[u8], env: &mut Env<'_>) {
        let Ok(Some(msg)) = ShareMsg::decode(bytes) else {
            return;
        };
        match msg {
            ShareMsg::Offer { share, title } => self.offered(conn, share, &title, env),
            ShareMsg::Accept { share } => {
                if let Some((pane, title, viewer)) = self.viewer_mut(share, conn) {
                    if viewer.offered && !viewer.watching {
                        viewer.watching = true;
                        let text = format!("{} started watching pane \"{title}\"", viewer.name);
                        env.evidence(Some(pane), text);
                    }
                }
            }
            ShareMsg::Decline { share } | ShareMsg::Leave { share } => {
                let left = matches!(msg, ShareMsg::Leave { .. });
                if let Some((pane, title, viewer)) = self.take_viewer(share, conn) {
                    let text = if left {
                        format!("{} stopped watching pane \"{title}\"", viewer.name)
                    } else {
                        format!("{} declined pane \"{title}\"", viewer.name)
                    };
                    env.evidence(Some(pane), text);
                }
            }
            ShareMsg::Keys { share, bytes } => self.input(conn, share, Typed::Keys(bytes), env),
            ShareMsg::Paste { share, text } => self.input(conn, share, Typed::Paste(text), env),
            ShareMsg::Screen(screen) => {
                if let Some(view) = self.view_mut(conn, screen.share).filter(|v| !v.ended) {
                    let bytes = view.screen.apply(&screen);
                    match view.pane {
                        Some(pane) => env.effects.push(Effect::Draw { pane, bytes }),
                        None => view.backlog.extend_from_slice(&bytes),
                    }
                }
            }
            ShareMsg::Typing { share, allowed } => {
                if let Some(view) = self.view_mut(conn, share).filter(|v| !v.ended) {
                    if view.may_type != allowed {
                        view.may_type = allowed;
                        let (pane, name, title) =
                            (view.pane, view.name.clone(), view.title.clone());
                        let (text, notice) = if allowed {
                            (
                                format!("{name} allowed typing in shared pane \"{title}\""),
                                tr("You may type in the shared pane now."),
                            )
                        } else {
                            (
                                format!("{name} stopped typing in shared pane \"{title}\""),
                                tr("Typing in the shared pane was stopped."),
                            )
                        };
                        env.evidence(pane, text);
                        env.effects.push(Effect::Notice(notice.to_owned()));
                    }
                }
            }
            ShareMsg::End { share } => {
                self.offers
                    .retain(|o| !(o.conn == conn && o.share == share));
                if let Some(view) = self.view_mut(conn, share).filter(|v| !v.ended) {
                    view.ended = true;
                    view.may_type = false;
                    let text = format!("{} ended sharing pane \"{}\"", view.name, view.title);
                    let pane = view.pane;
                    env.evidence(pane, text);
                    env.effects
                        .push(Effect::Notice(tr("The shared pane was ended.").to_owned()));
                }
            }
        }
    }

    /// An offer from `conn`: only from a paired device, and only while the policy allows
    /// sharing (else it is declined without asking anybody).
    fn offered(&mut self, conn: ConnId, share: u32, title: &str, env: &mut Env<'_>) {
        if !env.policy.sharing {
            env.send(conn, &ShareMsg::Decline { share });
            return;
        }
        let Some(peer) = env.links.facts(conn).map(|facts| facts.peer) else {
            return;
        };
        let Some(device) = env.devices.device(&peer) else {
            return;
        };
        if self
            .offers
            .iter()
            .any(|o| o.conn == conn && o.share == share)
            || self
                .views
                .iter()
                .any(|v| v.conn == conn && v.share == share)
        {
            return;
        }
        if self.offers.iter().filter(|o| o.conn == conn).count() >= MAX_OFFERS {
            env.send(conn, &ShareMsg::Decline { share });
            return;
        }
        let title = crate::cleantext::one_line_max(title, MAX_SHOWN_TITLE);
        env.evidence(
            None,
            format!(
                "{} ({}) offered pane \"{title}\"",
                device.name,
                peer.short()
            ),
        );
        env.effects.push(Effect::Notice(fill(
            tr("“{name}” wants to share a pane with you."),
            &[("name", &device.name)],
        )));
        env.effects.push(Effect::Attention);
        self.offers.push(Offer {
            conn,
            share,
            peer,
            name: device.name,
            title,
        });
    }

    /// Keys or a paste from a viewer: only while it watches and may type, checked now, and
    /// never while its connection has an open question (dropped, like screens are held).
    fn input(&mut self, conn: ConnId, share: u32, typed: Typed, env: &mut Env<'_>) {
        let now = env.now;
        if self.questions.iter().any(|q| q.conn == conn) {
            return;
        }
        let Some(share) = self.shares.iter().find(|s| s.id == share) else {
            return;
        };
        let Some(viewer) = share.viewers.iter().find(|v| v.conn == conn) else {
            return;
        };
        if viewer.watching && viewer.may_type && typing_allowed(viewer, env.devices, now) {
            env.effects.push(Effect::Input {
                pane: share.pane,
                typed,
            });
        }
    }

    /// Allows or stops a viewer's typing (the sharer's choice); takes effect at once.
    pub fn set_typing(
        &mut self,
        share: u32,
        conn: ConnId,
        allowed: bool,
        env: &mut Env<'_>,
    ) -> Result<(), Refusal> {
        let now = env.now;
        let Some((pane, title, viewer)) = self.viewer_mut(share, conn) else {
            return Ok(());
        };
        if allowed && !typing_allowed(viewer, &*env.devices, now) {
            return Err(Refusal::NoRight(viewer.name.clone()));
        }
        if viewer.may_type == allowed {
            return Ok(());
        }
        viewer.may_type = allowed;
        let text = if allowed {
            format!("{} may type in pane \"{title}\"", viewer.name)
        } else {
            format!("Typing revoked for {} in pane \"{title}\"", viewer.name)
        };
        let conn = viewer.conn;
        env.send(conn, &ShareMsg::Typing { share, allowed });
        env.evidence(Some(pane), text);
        Ok(())
    }

    /// Stops sharing with one viewer.
    pub fn remove_viewer(&mut self, share: u32, conn: ConnId, env: &mut Env<'_>) {
        if let Some((pane, title, viewer)) = self.take_viewer(share, conn) {
            env.send(conn, &ShareMsg::End { share });
            env.evidence(
                Some(pane),
                format!("Stopped sharing pane \"{title}\" with {}", viewer.name),
            );
        }
    }

    /// Cancels one guest code of a share.
    pub fn cancel_invite(&mut self, share: u32, invite: u64, env: &mut Env<'_>) {
        let Some(share) = self.shares.iter_mut().find(|s| s.id == share) else {
            return;
        };
        if let Some(at) = share.invites.iter().position(|i| i.id == invite) {
            share.invites.remove(at);
            env.devices.cancel_invite(invite);
            env.evidence(
                Some(share.pane),
                format!("Guest code for pane \"{}\" cancelled", share.title),
            );
        }
    }

    /// Ends a share for every viewer; its codes are cancelled.
    pub fn end_share(&mut self, share: u32, env: &mut Env<'_>) {
        let Some(at) = self.shares.iter().position(|s| s.id == share) else {
            return;
        };
        let share = self.shares.remove(at);
        for viewer in &share.viewers {
            env.send(viewer.conn, &ShareMsg::End { share: share.id });
        }
        for invite in &share.invites {
            env.devices.cancel_invite(invite.id);
        }
        env.evidence(
            Some(share.pane),
            format!("Sharing of pane \"{}\" ended", share.title),
        );
    }

    /// The user accepted offer `index`: the read-only tab opens (see [`Effect::OpenView`]).
    pub fn accept_offer(&mut self, index: usize, env: &mut Env<'_>) {
        if index >= self.offers.len() {
            return;
        }
        let offer = self.offers.remove(index);
        if !env.policy.sharing {
            env.send(offer.conn, &ShareMsg::Decline { share: offer.share });
            return;
        }
        self.next_view += 1;
        env.send(offer.conn, &ShareMsg::Accept { share: offer.share });
        env.evidence(
            None,
            format!("Watching pane \"{}\" of {}", offer.title, offer.name),
        );
        env.effects.push(Effect::OpenView {
            view: self.next_view,
            title: offer.title.clone(),
            from: offer.name.clone(),
        });
        self.views.push(View {
            id: self.next_view,
            conn: offer.conn,
            share: offer.share,
            name: offer.name,
            title: offer.title,
            pane: None,
            may_type: false,
            ended: false,
            screen: ViewerScreen::default(),
            input: InputSplitter::default(),
            backlog: Vec::new(),
        });
    }

    pub fn decline_offer(&mut self, index: usize, env: &mut Env<'_>) {
        if index < self.offers.len() {
            let offer = self.offers.remove(index);
            env.send(offer.conn, &ShareMsg::Decline { share: offer.share });
            env.evidence(
                None,
                format!("Declined pane \"{}\" of {}", offer.title, offer.name),
            );
        }
    }

    /// The read-only tab of `view` is open as `pane`: what came before is drawn.
    pub fn view_opened(&mut self, view: u64, pane: PaneId, env: &mut Env<'_>) {
        if let Some(view) = self.views.iter_mut().find(|v| v.id == view) {
            view.pane = Some(pane);
            let bytes = std::mem::take(&mut view.backlog);
            if !bytes.is_empty() {
                env.effects.push(Effect::Draw { pane, bytes });
            }
        }
    }

    /// The read-only tab could not be opened, or was closed: the viewer leaves.
    pub fn leave_view(&mut self, view: u64, env: &mut Env<'_>) {
        let Some(at) = self.views.iter().position(|v| v.id == view) else {
            return;
        };
        let view = self.views.remove(at);
        if !view.ended {
            env.send(view.conn, &ShareMsg::Leave { share: view.share });
        }
        env.evidence(
            None,
            format!("Stopped watching pane \"{}\" of {}", view.title, view.name),
        );
    }

    /// What the viewer's read-only tab sent (keys, pastes): to the sharer only while typing
    /// is allowed; otherwise dropped. True if it went out.
    pub fn view_input(&mut self, pane: PaneId, bytes: &[u8], env: &mut Env<'_>) -> bool {
        let Some(view) = self.views.iter_mut().find(|v| v.pane == Some(pane)) else {
            return false;
        };
        let typed = view.input.feed(bytes);
        let held = self.questions.iter().any(|q| q.conn == view.conn);
        if !view.may_type || view.ended || held {
            return false;
        }
        let (conn, share) = (view.conn, view.share);
        for typed in typed {
            let msg = match typed {
                Typed::Keys(bytes) => ShareMsg::Keys { share, bytes },
                Typed::Paste(text) => ShareMsg::Paste { share, text },
            };
            env.send(conn, &msg);
        }
        true
    }

    /// The tab's terminal changed its size: everything is drawn again.
    pub fn view_resized(&mut self, pane: PaneId, size: (u16, u16), env: &mut Env<'_>) {
        if let Some(view) = self.views.iter_mut().find(|v| v.pane == Some(pane)) {
            if let Some(bytes) = view.screen.redraw(size) {
                env.effects.push(Effect::Draw { pane, bytes });
            }
        }
    }

    /// Emergency stop: every share, view, offer, code and connection ends, and so does every
    /// guest's grant.
    pub fn emergency_stop(&mut self, env: &mut Env<'_>) {
        for id in self.shares.iter().map(|s| s.id).collect::<Vec<_>>() {
            self.end_share(id, env);
        }
        for id in self.views.iter().map(|v| v.id).collect::<Vec<_>>() {
            self.leave_view(id, env);
        }
        while !self.offers.is_empty() {
            self.decline_offer(0, env);
        }
        self.questions.clear();
        self.accepted.clear();
        env.devices.end_guest_grants();
        env.devices.end_all();
        env.links.close_all();
        env.evidence(
            None,
            "Emergency stop: all remote connections, shares and guest grants ended".to_owned(),
        );
        env.effects.push(Effect::Notice(
            tr("Emergency stop: all remote connections and shares ended.").to_owned(),
        ));
    }

    /// Every guest stops watching and every code is cancelled (`reason`: fixed English text
    /// for the log, such as "screen locked").
    pub fn end_guests(&mut self, reason: &str, env: &mut Env<'_>) {
        if !self.has_guests() {
            return;
        }
        for index in 0..self.shares.len() {
            let (id, guests): (u32, Vec<ConnId>) = {
                let share = &self.shares[index];
                let guests = share.viewers.iter().filter(|v| v.guest).map(|v| v.conn);
                (share.id, guests.collect())
            };
            for conn in guests {
                self.remove_viewer(id, conn, env);
            }
            for invite in std::mem::take(&mut self.shares[index].invites) {
                env.devices.cancel_invite(invite.id);
            }
        }
        env.devices.end_guest_grants();
        env.evidence(None, format!("Guest access ended ({reason})"));
        env.effects.push(Effect::Notice(
            tr("Guest access to shared panes ended.").to_owned(),
        ));
    }

    /// A connection ended: its viewers, views, offers and questions go.
    pub fn closed(&mut self, conn: ConnId, env: &mut Env<'_>) {
        for share in &mut self.shares {
            let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut share.viewers)
                .into_iter()
                .partition(|v| v.conn == conn);
            share.viewers = kept;
            for viewer in gone {
                env.evidence(
                    Some(share.pane),
                    format!(
                        "Connection to {} ended; it no longer watches pane \"{}\"",
                        viewer.name, share.title
                    ),
                );
            }
        }
        for view in self.views.iter_mut().filter(|v| v.conn == conn && !v.ended) {
            view.ended = true;
            view.may_type = false;
            let text = format!(
                "Connection to {} ended (pane \"{}\")",
                view.name, view.title
            );
            env.devices.record(&text);
            if let Some(pane) = view.pane {
                env.effects.push(Effect::Note { pane, text });
            }
        }
        self.offers.retain(|o| o.conn != conn);
        self.questions.retain(|q| q.conn != conn);
        self.accepted.retain(|(c, _)| *c != conn);
    }

    /// The user's answer to question `index`: keep the connection (the deviation is accepted
    /// for it) or end it.
    pub fn answer(&mut self, index: usize, keep: bool, env: &mut Env<'_>) {
        if index >= self.questions.len() {
            return;
        }
        let question = self.questions.remove(index);
        let name = env.name(&question.peer);
        let what = match question.deviation {
            Deviation::NewPeerKey => "a new key of the peer",
            Deviation::OuterNotPq => "an outer layer without post-quantum key exchange",
        };
        if keep {
            if question.deviation == Deviation::NewPeerKey {
                env.devices.accept_peer_key(&question.peer);
            }
            self.accepted.push((question.conn, question.deviation));
            env.evidence(None, format!("Accepted {what} for {name}"));
            self.offer_pending(env);
        } else {
            env.links.close(question.conn);
            env.evidence(None, format!("Disconnected {name} because of {what}"));
            self.closed(question.conn, env);
        }
    }

    /// The deviations of a connection's status (see `status.rs`).
    pub fn deviations(facts: &ConnectionFacts) -> Vec<Deviation> {
        let mut out = Vec::new();
        if facts.peer_key_changed {
            out.push(Deviation::NewPeerKey);
        }
        if matches!(
            facts.outer,
            Outer::Tls {
                post_quantum: false,
                ..
            }
        ) {
            out.push(Deviation::OuterNotPq);
        }
        out
    }

    /// Whether the user accepted `deviation` on `conn`.
    pub fn accepted(&self, conn: ConnId, deviation: Deviation) -> bool {
        self.accepted.contains(&(conn, deviation))
    }

    /// Sends the offers that wait (their connection has no open question).
    fn offer_pending(&mut self, env: &mut Env<'_>) {
        let held: Vec<ConnId> = self.questions.iter().map(|q| q.conn).collect();
        for share in &mut self.shares {
            for viewer in share.viewers.iter_mut().filter(|v| !v.offered) {
                if !held.contains(&viewer.conn) {
                    viewer.offered = true;
                    let msg = ShareMsg::Offer {
                        share: share.id,
                        title: share.title.clone(),
                    };
                    env.send(viewer.conn, &msg);
                }
            }
        }
    }

    /// The regular step (the application calls it often while [`Hub::active`] or while
    /// connections exist): statuses, rights and ends, then the screens. `snapshot` reads a
    /// shared pane (masked); `None` if the pane is gone.
    pub fn tick(
        &mut self,
        env: &mut Env<'_>,
        snapshot: &mut dyn FnMut(PaneId) -> Option<Snapshot>,
    ) {
        self.check_connections(env);
        self.check_viewers(env);
        self.offer_pending(env);
        // Codes past their time; guests that paired and connected join.
        let now = env.now;
        for share in &mut self.shares {
            for invite in share.invites.iter().filter(|i| i.until <= now) {
                env.devices.cancel_invite(invite.id);
            }
            share.invites.retain(|i| i.until > now);
        }
        let paired: Vec<(u64, Fingerprint)> = self
            .shares
            .iter()
            .flat_map(|share| &share.invites)
            .filter_map(|invite| match env.devices.invite_state(invite.id) {
                InviteState::Paired(peer) => Some((invite.id, peer)),
                _ => None,
            })
            .collect();
        for (invite, peer) in paired {
            let conn = env.links.connections().into_iter().find(|conn| {
                env.links
                    .facts(*conn)
                    .is_some_and(|facts| facts.peer == peer)
            });
            if let Some(conn) = conn {
                self.guest_joined(invite, conn, env);
            }
        }
        // The screens.
        let mut gone = Vec::new();
        for index in 0..self.shares.len() {
            if !self.shares[index].viewers.iter().any(|v| v.watching) {
                continue;
            }
            let Some(now) = snapshot(self.shares[index].pane) else {
                gone.push(self.shares[index].id);
                continue;
            };
            let held: Vec<ConnId> = self.questions.iter().map(|q| q.conn).collect();
            let share = &mut self.shares[index];
            for viewer in share.viewers.iter_mut().filter(|v| v.watching) {
                if held.contains(&viewer.conn) {
                    continue;
                }
                for part in screen::updates(share.id, viewer.sent.as_ref(), &now) {
                    env.send(viewer.conn, &ShareMsg::Screen(part));
                }
                viewer.sent = Some(now.clone());
            }
        }
        for id in gone {
            self.end_share(id, env);
        }
    }

    /// New deviations become questions; with "outer layer post-quantum only" such a
    /// connection ends at once.
    fn check_connections(&mut self, env: &mut Env<'_>) {
        for conn in env.links.connections() {
            let Some(facts) = env.links.facts(conn) else {
                continue;
            };
            for deviation in Self::deviations(&facts) {
                if deviation == Deviation::OuterNotPq && env.outer_pq_only {
                    env.links.close(conn);
                    let name = env.name(&facts.peer);
                    env.evidence(
                        None,
                        format!("Disconnected {name}: the outer layer is not post-quantum"),
                    );
                    env.effects.push(Effect::Notice(fill(
                        tr("The connection to “{name}” was ended: its outer layer is not post-quantum."),
                        &[("name", &name)],
                    )));
                    self.closed(conn, env);
                    break;
                }
                let asked = self
                    .questions
                    .iter()
                    .any(|q| q.conn == conn && q.deviation == deviation);
                if !asked && !self.accepted(conn, deviation) {
                    self.questions.push(Question {
                        conn,
                        peer: facts.peer,
                        deviation,
                    });
                    env.effects.push(Effect::Attention);
                }
            }
        }
    }

    /// Viewers of blocked devices, without the right to watch any more, or past a guest's
    /// end are dropped; typing ends where it is no longer allowed.
    fn check_viewers(&mut self, env: &mut Env<'_>) {
        let now = env.now;
        let mut drop = Vec::new();
        let mut stop_typing = Vec::new();
        for share in &self.shares {
            for viewer in &share.viewers {
                let watch = env
                    .devices
                    .allows(viewer.conn, &viewer.peer, Rights::VIEW, now);
                let expired = viewer.until.is_some_and(|until| until <= now);
                if !watch || expired {
                    drop.push((share.id, viewer.conn, expired));
                } else if viewer.may_type && !typing_allowed(viewer, &*env.devices, now) {
                    stop_typing.push((share.id, viewer.conn));
                }
            }
        }
        for (share, conn) in stop_typing {
            let _ = self.set_typing(share, conn, false, env);
        }
        for (share, conn, expired) in drop {
            if let Some((pane, title, viewer)) = self.take_viewer(share, conn) {
                env.send(conn, &ShareMsg::End { share });
                let why = if expired {
                    "its time ended"
                } else {
                    "it may no longer watch"
                };
                env.evidence(
                    Some(pane),
                    format!("{} no longer watches pane \"{title}\": {why}", viewer.name),
                );
            }
        }
    }

    fn viewer_mut(&mut self, share: u32, conn: ConnId) -> Option<(PaneId, String, &mut Viewer)> {
        let share = self.shares.iter_mut().find(|s| s.id == share)?;
        let (pane, title) = (share.pane, share.title.clone());
        let viewer = share.viewers.iter_mut().find(|v| v.conn == conn)?;
        Some((pane, title, viewer))
    }

    fn take_viewer(&mut self, share: u32, conn: ConnId) -> Option<(PaneId, String, Viewer)> {
        let share = self.shares.iter_mut().find(|s| s.id == share)?;
        let at = share.viewers.iter().position(|v| v.conn == conn)?;
        Some((share.pane, share.title.clone(), share.viewers.remove(at)))
    }

    fn view_mut(&mut self, conn: ConnId, share: u32) -> Option<&mut View> {
        self.views
            .iter_mut()
            .find(|v| v.conn == conn && v.share == share)
    }
}

/// Whether the sharer may let `viewer` type (or keep it typing): this device's grant for it
/// holds the right to type on its connection now, and a guest's time has not ended. Typing
/// itself is on only after the sharer's explicit release (`Viewer::may_type`), never by
/// default; for a guest the right to type is no more than that ceiling.
fn typing_allowed(viewer: &Viewer, devices: &dyn Devices, now: u64) -> bool {
    devices.allows(viewer.conn, &viewer.peer, Rights::TYPE, now)
        && (!viewer.guest || viewer.until.is_some_and(|until| until > now))
}

#[cfg(test)]
pub(crate) mod fake {
    //! In-process stand-ins for the transport and the device store.

    use std::collections::BTreeMap;

    use super::*;

    pub fn fingerprint(n: u8) -> Fingerprint {
        Fingerprint([n; 32])
    }

    pub fn facts(peer: u8) -> ConnectionFacts {
        ConnectionFacts {
            peer: fingerprint(peer),
            suite: Suite::MlKem1024FrodoKem1344X25519,
            path: PathKind::Relay("home".into()),
            outer: Outer::Tls {
                group: "X25519MLKEM768".into(),
                post_quantum: true,
            },
            next_rekey: Some(Duration::from_secs(420)),
            peer_key_changed: false,
        }
    }

    /// The transport: connection `n` leads to the device with fingerprint `[n; 32]`.
    #[derive(Default)]
    pub struct FakeLinks {
        pub conns: BTreeMap<ConnId, ConnectionFacts>,
        pub sent: Vec<(ConnId, ShareMsg)>,
        pub closed: Vec<ConnId>,
    }

    impl FakeLinks {
        pub fn take(&mut self) -> Vec<(ConnId, ShareMsg)> {
            std::mem::take(&mut self.sent)
        }
    }

    impl Links for FakeLinks {
        fn open(&mut self, peer: &Fingerprint) -> Option<ConnId> {
            let conn = ConnId::from(peer.0[0]);
            self.conns.entry(conn).or_insert_with(|| facts(peer.0[0]));
            Some(conn)
        }
        fn send(&mut self, conn: ConnId, payload: &[u8]) -> bool {
            if !self.conns.contains_key(&conn) {
                return false;
            }
            let msg = ShareMsg::decode(payload).unwrap().unwrap();
            self.sent.push((conn, msg));
            true
        }
        fn close(&mut self, conn: ConnId) {
            self.conns.remove(&conn);
            self.closed.push(conn);
        }
        fn close_all(&mut self) {
            let all: Vec<_> = self.conns.keys().copied().collect();
            for conn in all {
                self.close(conn);
            }
        }
        fn facts(&self, conn: ConnId) -> Option<ConnectionFacts> {
            self.conns.get(&conn).cloned()
        }
        fn connections(&self) -> Vec<ConnId> {
            self.conns.keys().copied().collect()
        }
    }

    #[derive(Default)]
    pub struct FakeDevices {
        pub devices: Vec<Device>,
        pub log: Vec<String>,
        pub invites: Vec<(u64, u64)>,
        pub invite_states: BTreeMap<u64, InviteState>,
        pub confirmed: Vec<(u64, bool)>,
        pub cancelled: Vec<u64>,
        pub guests_ended: usize,
        pub ended_all: usize,
        pub keys_accepted: Vec<Fingerprint>,
    }

    impl FakeDevices {
        pub fn with(&mut self, n: u8, level: TrustLevel, rights: Rights, end: Option<u64>) {
            self.devices.retain(|d| d.fingerprint != fingerprint(n));
            self.devices.push(Device {
                fingerprint: fingerprint(n),
                name: format!("dev{n}"),
                grant: Grant {
                    level,
                    rights,
                    expires_at: end,
                },
            });
        }
        pub fn block(&mut self, n: u8) {
            self.devices.retain(|d| d.fingerprint != fingerprint(n));
        }
    }

    impl Devices for FakeDevices {
        fn device(&self, peer: &Fingerprint) -> Option<Device> {
            self.devices
                .iter()
                .find(|d| d.fingerprint == *peer)
                .cloned()
        }
        fn devices(&self) -> Vec<Device> {
            self.devices.clone()
        }
        fn allows(&self, conn: ConnId, peer: &Fingerprint, right: Rights, now: u64) -> bool {
            conn == ConnId::from(peer.0[0])
                && self
                    .device(peer)
                    .is_some_and(|d| d.grant.effective(now).contains(right))
        }
        fn invite_guest(&mut self, until: u64) -> Result<GuestInvite, String> {
            let id = self.invites.len() as u64 + 1;
            self.invites.push((id, until));
            Ok(GuestInvite {
                id,
                code: Zeroizing::new("ABCD-EFGH-JKMN".into()),
            })
        }
        fn invite_state(&self, id: u64) -> InviteState {
            self.invite_states
                .get(&id)
                .cloned()
                .unwrap_or(InviteState::Waiting)
        }
        fn confirm_invite(&mut self, id: u64, matches: bool) -> Result<(), String> {
            self.confirmed.push((id, matches));
            Ok(())
        }
        fn cancel_invite(&mut self, id: u64) {
            self.cancelled.push(id);
        }
        fn end_guest_grants(&mut self) {
            self.guests_ended += 1;
            self.devices.retain(|d| d.grant.level != TrustLevel::Guest);
        }
        fn end_all(&mut self) {
            self.ended_all += 1;
        }
        fn accept_peer_key(&mut self, peer: &Fingerprint) {
            self.keys_accepted.push(*peer);
        }
        fn record(&mut self, entry: &str) {
            self.log.push(entry.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use crate::remote::share::proto::Line;

    const NOW: u64 = 1_000_000;
    const PANE: PaneId = 5;

    struct World {
        hub: Hub,
        links: FakeLinks,
        devices: FakeDevices,
        policy: SharePolicy,
        pq_only: bool,
        now: u64,
        screen: Snapshot,
    }

    impl World {
        fn new() -> Self {
            let mut devices = FakeDevices::default();
            devices.with(1, TrustLevel::Own, Rights::ALL, None);
            devices.with(2, TrustLevel::Trusted, Rights::VIEW, None);
            let mut screen = Snapshot {
                cols: 20,
                lines: vec![Line::default(); 3],
                cursor: Some((0, 0)),
                modes: 0,
            };
            screen.lines[0].text = "$ hello".into();
            World {
                hub: Hub::default(),
                links: FakeLinks::default(),
                devices,
                policy: SharePolicy::unrestricted(),
                pq_only: false,
                now: NOW,
                screen,
            }
        }

        fn run<R>(&mut self, f: impl FnOnce(&mut Hub, &mut Env<'_>) -> R) -> (R, Vec<Effect>) {
            let mut env = Env {
                links: &mut self.links,
                devices: &mut self.devices,
                policy: &self.policy,
                outer_pq_only: self.pq_only,
                now: self.now,
                effects: Vec::new(),
            };
            let out = f(&mut self.hub, &mut env);
            (out, env.effects)
        }

        fn tick(&mut self) -> Vec<Effect> {
            let screen = self.screen.clone();
            self.run(|hub, env| hub.tick(env, &mut |_| Some(screen.clone())))
                .1
        }

        fn from(&mut self, conn: ConnId, msg: ShareMsg) -> Vec<Effect> {
            self.run(|hub, env| hub.receive(conn, &msg.encode(), env)).1
        }

        /// Shares the pane with device `n`, which accepts and watches.
        fn watching(&mut self, n: u8) -> u32 {
            let (id, _) =
                self.run(|hub, env| hub.share(PANE, "build", &[fingerprint(n)], None, false, env));
            let id = id.unwrap();
            self.from(ConnId::from(n), ShareMsg::Accept { share: id });
            id
        }
    }

    fn inputs(effects: &[Effect]) -> Vec<Typed> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Input { pane: PANE, typed } => Some(typed.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_flood_of_offers_from_one_device_is_bounded() {
        let mut w = World::new();
        w.links.open(&fingerprint(1));
        let mut notices = 0;
        for share in 0..1000 {
            let title = "x".repeat(200);
            let effects = w.from(1, ShareMsg::Offer { share, title });
            notices += effects
                .iter()
                .filter(|e| matches!(e, Effect::Notice(_)))
                .count();
        }
        assert_eq!(w.hub.offers.len(), MAX_OFFERS);
        assert_eq!(notices, MAX_OFFERS);
        assert!(w.devices.log.len() <= MAX_OFFERS, "{}", w.devices.log.len());
    }

    #[test]
    fn a_device_is_offered_watches_and_gets_the_screen_once() {
        let mut w = World::new();
        let id = w.watching(1);
        let sent = w.links.take();
        assert_eq!(
            sent,
            [(
                1,
                ShareMsg::Offer {
                    share: id,
                    title: "build".into()
                }
            )]
        );
        w.tick();
        let sent = w.links.take();
        assert!(matches!(&sent[..], [(1, ShareMsg::Screen(s))] if s.lines[0].1.text == "$ hello"));
        // Nothing changed: nothing is sent.
        w.tick();
        assert!(w.links.take().is_empty());
        assert!(w
            .devices
            .log
            .iter()
            .any(|l| l.contains("dev1 started watching")));
    }

    #[test]
    fn a_viewer_cannot_type_without_the_grant_and_revoking_works_at_once() {
        let mut w = World::new();
        let id = w.watching(1);
        let keys = ShareMsg::Keys {
            share: id,
            bytes: b"rm -rf /\r".to_vec(),
        };
        assert!(
            inputs(&w.from(1, keys.clone())).is_empty(),
            "view only by default"
        );
        w.run(|hub, env| hub.set_typing(id, 1, true, env))
            .0
            .unwrap();
        assert!(w.links.take().contains(&(
            1,
            ShareMsg::Typing {
                share: id,
                allowed: true
            }
        )));
        assert_eq!(inputs(&w.from(1, keys.clone())).len(), 1);
        w.run(|hub, env| hub.set_typing(id, 1, false, env))
            .0
            .unwrap();
        // The very next key is refused, before any tick.
        assert!(inputs(&w.from(1, keys.clone())).is_empty());
        // Another connection cannot type for it.
        w.run(|hub, env| hub.set_typing(id, 1, true, env))
            .0
            .unwrap();
        assert!(inputs(&w.from(2, keys.clone())).is_empty());
        // Blocking the device stops its keys at once too.
        w.devices.block(1);
        assert!(inputs(&w.from(1, keys)).is_empty());
        assert!(w
            .devices
            .log
            .iter()
            .any(|l| l.contains("Typing revoked for dev1")));
    }

    #[test]
    fn levels_and_rights_decide_watching_and_typing() {
        let mut w = World::new();
        // A trusted device without the right to type cannot get typing.
        let id = w.watching(2);
        assert_eq!(
            w.run(|hub, env| hub.set_typing(id, 2, true, env)).0,
            Err(Refusal::NoRight("dev2".into()))
        );
        // An own device whose rights were narrowed to nothing may not even watch.
        w.devices.with(3, TrustLevel::Own, Rights::FILES, None);
        let refused = w
            .run(|hub, env| hub.share(PANE, "build", &[fingerprint(3)], None, false, env))
            .0;
        assert_eq!(refused, Err(Refusal::NoRight("dev3".into())));
        // A device that loses the right to watch is dropped at the next tick.
        w.devices.with(2, TrustLevel::Trusted, Rights::NONE, None);
        w.tick();
        assert!(w.hub.shares[0].viewers.is_empty());
        assert!(w.links.take().contains(&(2, ShareMsg::End { share: id })));
    }

    #[test]
    fn guests_type_only_when_granted_and_end_on_lock_idle_and_expiry() {
        let mut w = World::new();
        let id = w
            .run(|hub, env| hub.share(PANE, "build", &[], Some(30), false, env))
            .0
            .unwrap();
        assert_eq!(w.devices.invites, [(1, NOW + 1800)]);
        // The guest paired with the code (digits compared) and connected: it joins on the tick.
        let guest = TrustLevel::Guest.max_rights();
        w.devices
            .with(9, TrustLevel::Guest, guest, Some(NOW + 1800));
        w.devices
            .invite_states
            .insert(1, InviteState::Paired(fingerprint(9)));
        w.tick();
        assert!(
            !w.hub.shares[0].invites.is_empty(),
            "not before it connected"
        );
        w.links.open(&fingerprint(9));
        w.tick();
        assert!(w.hub.shares[0].invites.is_empty(), "the code is used up");
        assert!(w.hub.shares[0]
            .viewers
            .iter()
            .any(|v| v.guest && v.conn == 9));
        w.from(9, ShareMsg::Accept { share: id });
        let paste = ShareMsg::Paste {
            share: id,
            text: "ls\n".into(),
        };
        assert!(inputs(&w.from(9, paste.clone())).is_empty());
        w.run(|hub, env| hub.set_typing(id, 9, true, env))
            .0
            .unwrap();
        assert_eq!(
            inputs(&w.from(9, paste.clone())),
            [Typed::Paste("ls\n".into())]
        );
        // Screen lock (or idle: the same call with another reason) ends it.
        w.run(|hub, env| hub.end_guests("screen locked", env));
        assert!(w.hub.shares[0].viewers.is_empty());
        assert_eq!(w.devices.guests_ended, 1);
        assert!(inputs(&w.from(9, paste)).is_empty());
        assert!(w
            .devices
            .log
            .iter()
            .any(|l| l == "Guest access ended (screen locked)"));
        // Expiry: a guest whose time ends is dropped by the tick.
        w.devices
            .with(8, TrustLevel::Guest, Rights::VIEW, Some(NOW + 60));
        w.run(|hub, env| hub.share(PANE, "build", &[fingerprint(8)], None, false, env))
            .0
            .unwrap();
        w.from(8, ShareMsg::Accept { share: id });
        // A guest whose grant holds no right to type cannot be released.
        assert!(w
            .run(|hub, env| hub.set_typing(id, 8, true, env))
            .0
            .is_err());
        w.now = NOW + 61;
        w.links.take();
        w.tick();
        assert!(w.hub.shares[0].viewers.is_empty());
        assert!(w.links.take().contains(&(8, ShareMsg::End { share: id })));
        // Policy without guests: no code.
        w.policy.guest_sharing = false;
        let refused = w
            .run(|hub, env| hub.share(PANE, "x", &[], Some(5), false, env))
            .0;
        assert_eq!(refused, Err(Refusal::Guests));
    }

    #[test]
    fn the_policy_forbids_sharing_and_flagged_panes() {
        let mut w = World::new();
        w.policy.sharing = false;
        let refused = w
            .run(|hub, env| hub.share(PANE, "x", &[fingerprint(1)], None, false, env))
            .0;
        assert_eq!(refused, Err(Refusal::Policy));
        // Offers to watch are declined without asking.
        w.links.open(&fingerprint(2));
        let effects = w.from(
            2,
            ShareMsg::Offer {
                share: 4,
                title: "t".into(),
            },
        );
        assert!(effects.is_empty() && w.hub.offers.is_empty());
        assert_eq!(w.links.take(), [(2, ShareMsg::Decline { share: 4 })]);
        w.policy = SharePolicy::unrestricted();
        w.policy.share_flagged = false;
        let refused = w
            .run(|hub, env| hub.share(PANE, "x", &[fingerprint(1)], None, true, env))
            .0;
        assert_eq!(refused, Err(Refusal::Flagged));
        assert!(w.hub.shares.is_empty());
    }

    #[test]
    fn the_emergency_stop_ends_everything() {
        let mut w = World::new();
        let id = w.watching(1);
        w.run(|hub, env| hub.share(PANE, "build", &[], Some(10), false, env))
            .0
            .unwrap();
        w.links.open(&fingerprint(2));
        w.from(
            2,
            ShareMsg::Offer {
                share: 7,
                title: "theirs".into(),
            },
        );
        w.run(|hub, env| hub.accept_offer(0, env));
        w.links.take();
        w.run(|hub, env| hub.emergency_stop(env));
        assert!(!w.hub.active());
        let sent = w.links.take();
        assert!(sent.contains(&(1, ShareMsg::End { share: id })));
        assert!(sent.contains(&(2, ShareMsg::Leave { share: 7 })));
        assert_eq!(w.links.closed, [1, 2]);
        assert_eq!(w.devices.cancelled, [1]);
        assert_eq!(w.devices.guests_ended, 1);
        assert_eq!(w.devices.ended_all, 1);
        assert!(w.devices.log.last().unwrap().starts_with("Emergency stop"));
    }

    #[test]
    fn a_viewer_opens_draws_types_only_when_allowed_and_leaves() {
        let mut w = World::new();
        w.links.open(&fingerprint(1));
        let effects = w.from(
            1,
            ShareMsg::Offer {
                share: 3,
                title: "deploy\u{1b}[2J".into(),
            },
        );
        assert!(effects.contains(&Effect::Attention));
        // Unknown devices get nothing and cause nothing.
        w.links.conns.insert(77, facts(77));
        assert!(w
            .from(
                77,
                ShareMsg::Offer {
                    share: 1,
                    title: "x".into()
                }
            )
            .is_empty());
        let (_, effects) = w.run(|hub, env| hub.accept_offer(0, env));
        assert!(matches!(&effects[0], Effect::OpenView { title, .. } if title == "deploy[2J"));
        assert!(w.links.take().contains(&(1, ShareMsg::Accept { share: 3 })));
        // A screen before the tab exists is kept and drawn when it opens.
        let screen = screen::updates(3, None, &w.screen).remove(0);
        w.from(1, ShareMsg::Screen(screen));
        let (_, effects) = w.run(|hub, env| hub.view_opened(1, 40, env));
        assert!(
            matches!(&effects[..], [Effect::Draw { pane: 40, bytes }] if bytes.windows(7).any(|b| b == b"$ hello"))
        );
        // View only: nothing goes out.
        assert!(!w.run(|hub, env| hub.view_input(40, b"ls\r", env)).0);
        assert!(w.links.take().is_empty());
        w.from(
            1,
            ShareMsg::Typing {
                share: 3,
                allowed: true,
            },
        );
        assert!(w.run(|hub, env| hub.view_input(40, b"ls\r", env)).0);
        assert_eq!(
            w.links.take(),
            [(
                1,
                ShareMsg::Keys {
                    share: 3,
                    bytes: b"ls\r".to_vec()
                }
            )]
        );
        // While the connection has an open question, nothing typed goes out either.
        w.links.conns.get_mut(&1).unwrap().peer_key_changed = true;
        w.tick();
        assert!(!w.run(|hub, env| hub.view_input(40, b"ls\r", env)).0);
        assert!(w.links.take().is_empty());
        w.run(|hub, env| hub.answer(0, true, env));
        w.from(1, ShareMsg::End { share: 3 });
        assert!(!w.run(|hub, env| hub.view_input(40, b"x", env)).0);
        w.run(|hub, env| hub.leave_view(1, env));
        assert!(w.hub.views.is_empty());
        assert!(w
            .devices
            .log
            .iter()
            .any(|l| l.contains("Watching pane \"deploy[2J\" of dev1")));
    }

    #[test]
    fn a_new_peer_key_or_an_outer_layer_without_pq_asks_first() {
        let mut w = World::new();
        w.links.open(&fingerprint(1));
        w.links.conns.get_mut(&1).unwrap().peer_key_changed = true;
        let effects = w.tick();
        assert!(effects.contains(&Effect::Attention));
        assert_eq!(w.hub.questions.len(), 1);
        // While the question is open, no offer and no screen go to it.
        let id = w
            .run(|hub, env| hub.share(PANE, "build", &[fingerprint(1)], None, false, env))
            .0
            .unwrap();
        w.tick();
        assert!(w.links.take().is_empty());
        w.run(|hub, env| hub.answer(0, true, env));
        assert_eq!(w.devices.keys_accepted, [fingerprint(1)]);
        assert_eq!(
            w.links.take(),
            [(
                1,
                ShareMsg::Offer {
                    share: id,
                    title: "build".into()
                }
            )]
        );
        w.tick();
        assert!(w.hub.questions.is_empty(), "asked once per connection");
        // An outer layer without post-quantum key exchange: asked, and "disconnect" ends it.
        w.links.open(&fingerprint(2));
        w.links.conns.get_mut(&2).unwrap().outer = Outer::Tls {
            group: "X25519".into(),
            post_quantum: false,
        };
        w.tick();
        assert_eq!(w.hub.questions[0].deviation, Deviation::OuterNotPq);
        w.run(|hub, env| hub.answer(0, false, env));
        assert_eq!(w.links.closed, [2]);
        // With "outer layer post-quantum only" it ends without a question.
        w.pq_only = true;
        w.links.open(&fingerprint(3));
        w.links.conns.get_mut(&3).unwrap().outer = Outer::Tls {
            group: "X25519".into(),
            post_quantum: false,
        };
        w.tick();
        assert!(w.hub.questions.is_empty());
        assert_eq!(w.links.closed, [2, 3]);
    }

    #[test]
    fn keys_and_pastes_wait_while_their_connection_has_an_open_question() {
        let mut w = World::new();
        let id = w.watching(1);
        w.run(|hub, env| hub.set_typing(id, 1, true, env))
            .0
            .unwrap();
        let keys = ShareMsg::Keys {
            share: id,
            bytes: b"ls\r".to_vec(),
        };
        let paste = ShareMsg::Paste {
            share: id,
            text: "ls\n".into(),
        };
        assert_eq!(inputs(&w.from(1, keys.clone())).len(), 1);
        // A relay reconnect gives the connection an outer layer without post-quantum key
        // exchange: until the user answers, nothing typed from there reaches the pane.
        w.links.conns.get_mut(&1).unwrap().outer = Outer::Tls {
            group: "X25519".into(),
            post_quantum: false,
        };
        w.tick();
        assert_eq!(w.hub.questions.len(), 1);
        assert!(inputs(&w.from(1, keys.clone())).is_empty());
        assert!(inputs(&w.from(1, paste)).is_empty());
        w.run(|hub, env| hub.answer(0, true, env));
        assert_eq!(inputs(&w.from(1, keys)).len(), 1);
    }

    #[test]
    fn a_closed_pane_or_connection_ends_what_hangs_on_it() {
        let mut w = World::new();
        let id = w.watching(1);
        w.run(|hub, env| hub.closed(1, env));
        assert!(w.hub.shares[0].viewers.is_empty());
        w.watching(1);
        w.links.take();
        w.run(|hub, env| hub.tick(env, &mut |_| None));
        assert!(w.hub.shares.is_empty());
        assert!(w.links.take().contains(&(1, ShareMsg::End { share: id })));
    }
}
