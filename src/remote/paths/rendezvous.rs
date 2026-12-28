// SPDX-License-Identifier: GPL-3.0-or-later
//! Where two devices meet for a pairing: the devices part's [`Rendezvous`] on Patina's relays.
//!
//! The device that shows the code registers the invite's rendezvous address (with the
//! invite's address key, so nobody without the code or the QR code can claim it) on every
//! allowed relay it has an access key for; the device that entered the code sends its first
//! message to that address on all of its relays, each from a fresh random address. The first
//! relay on which an answer comes, from the first peer that answers, is the one the pairing
//! stays on; the other relay connections end then. Every pairing message is already protected
//! by the pairing protocol (the code is never sent), so a relay sees only addresses and
//! ciphertext.
//!
//! A pairing on the direct path, without a relay, is [`super::pair_direct`]: an invite carries
//! no network address, so the user types it.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use patina_link::{AddressKey, PairingInvite};

use super::access::AccessStore;
use super::client::{Connector, Event, LinkError};
use super::relays::{Addr, Relay};
use crate::remote::devices::pairing::{PairingChannel, Rendezvous};

/// How long one relay connection waits for frames before it looks at its queue again.
const POLL: Duration = Duration::from_millis(20);

/// The relays a pairing may use, with how to reach them.
pub struct RelayRendezvous {
    /// Allowed by the policy, in the user's order.
    pub relays: Vec<Relay>,
    pub pq_only: bool,
    pub connector: Arc<dyn Connector>,
    pub store: Arc<dyn AccessStore>,
}

/// A frame from relay `leg`, sent by `from`.
type Arrived = (usize, Addr, Vec<u8>);

/// Where to queue frames for one relay: the address to send to and the frame.
type Leg = mpsc::Sender<(Addr, Vec<u8>)>;

/// The pairing's way to the other device over the relays.
struct Channel {
    /// Per relay: where to queue frames for it (`None` once given up).
    legs: Vec<Option<Leg>>,
    inbox: mpsc::Receiver<Arrived>,
    /// The address to reach: the rendezvous (entering) or, once it wrote, the peer (showing).
    peer: Option<Addr>,
    /// The relay the pairing stays on.
    chosen: Option<usize>,
    stop: Arc<AtomicBool>,
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl PairingChannel for Channel {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        let to = self
            .peer
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "nobody answered yet"))?;
        let mut sent = false;
        for (i, leg) in self.legs.iter().enumerate() {
            if self.chosen.is_some_and(|c| c != i) {
                continue;
            }
            if let Some(leg) = leg {
                sent |= leg.send((to, frame.to_vec())).is_ok();
            }
        }
        if sent {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "no relay left"))
        }
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let (leg, from, payload) = match self.inbox.recv_timeout(left) {
                Ok(arrived) => arrived,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "no relay could be reached",
                    ))
                }
            };
            match self.chosen {
                Some(c) if c == leg && self.peer == Some(from) => return Ok(Some(payload)),
                // Another relay or another sender: not this pairing's peer.
                Some(_) => continue,
                None => {
                    if self.peer.is_some_and(|p| p != from) {
                        continue;
                    }
                    self.peer = Some(from);
                    self.chosen = Some(leg);
                    // The other relays are not needed any more.
                    for (i, l) in self.legs.iter_mut().enumerate() {
                        if i != leg {
                            *l = None;
                        }
                    }
                    return Ok(Some(payload));
                }
            }
        }
    }
}

impl RelayRendezvous {
    /// Opens one connection per relay that has an access key, each registering the address of
    /// `key(relay)`; frames for `peer` go out on all of them until one answers.
    fn open(
        &self,
        key: &dyn Fn() -> Option<AddressKey>,
        peer: Option<Addr>,
    ) -> io::Result<Box<dyn PairingChannel>> {
        let (inbox_tx, inbox) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut legs = Vec::new();
        for relay in &self.relays {
            let Ok(Some(credentials)) = self.store.get(&relay.fingerprint, false) else {
                continue;
            };
            let Some(address_key) = key() else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the invite has no rendezvous key",
                ));
            };
            let (out_tx, out_rx) = mpsc::channel();
            let leg = legs.len();
            let (relay, connector, pq_only) =
                (relay.clone(), Arc::clone(&self.connector), self.pq_only);
            let (inbox_tx, stop) = (inbox_tx.clone(), Arc::clone(&stop));
            let started = std::thread::Builder::new()
                .name("pairing relay".into())
                .spawn(move || {
                    let result = run_leg(
                        &*connector,
                        &relay,
                        pq_only,
                        &credentials.access_key,
                        &address_key,
                        &credentials.address_key,
                        leg,
                        &out_rx,
                        &inbox_tx,
                        &stop,
                    );
                    drop(credentials);
                    if let Err(e) = result {
                        log::debug!("pairing: relay {} – {}", relay.name, e.message());
                    }
                });
            if started.is_ok() {
                legs.push(Some(out_tx));
            }
        }
        if legs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no relay with an access key",
            ));
        }
        Ok(Box::new(Channel {
            legs,
            inbox,
            peer,
            chosen: None,
            stop,
        }))
    }
}

/// One relay connection of a pairing, until `stop` or until the channel gives it up.
#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one thread, passed in once"
)]
fn run_leg(
    connector: &dyn Connector,
    relay: &Relay,
    pq_only: bool,
    access_key: &str,
    address_key: &AddressKey,
    own: &AddressKey,
    leg: usize,
    out: &mpsc::Receiver<(Addr, Vec<u8>)>,
    inbox: &mpsc::Sender<Arrived>,
    stop: &AtomicBool,
) -> Result<(), LinkError> {
    let mut link = connector.connect(relay, pq_only, access_key)?;
    if pq_only && !link.outer().pq {
        return Err(LinkError::NotPq);
    }
    let me = link.register(address_key, own)?;
    while !stop.load(Ordering::SeqCst) {
        loop {
            match out.try_recv() {
                Ok((to, payload)) => link.send(&me, &to, &payload)?,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if let Some(Event::Deliver { from, to, payload }) = link.recv(POLL)? {
            if to == me && inbox.send((leg, from, payload)).is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

impl Rendezvous for RelayRendezvous {
    fn listen(&self, invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>> {
        let key = invite.rendezvous_key().cloned();
        self.open(&|| key.clone(), None)
    }

    fn connect(&self, invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>> {
        // A fresh random address per relay: nothing links this pairing across relays.
        self.open(&|| AddressKey::generate().ok(), Some(invite.rendezvous.0))
    }

    fn relay_hint(&self) -> Option<String> {
        // The other device tries all of its relays anyway; the host only tells the user.
        self.relays.first().map(|r| r.host.clone())
    }
}

#[cfg(test)]
mod tests {
    use patina_link::PairingInvite;

    use super::*;
    use crate::remote::paths::pool::tests::{relays_with_keys, FakeConnector, FakeNet};

    fn rendezvous(net: &Arc<FakeNet>, names: &[&str]) -> RelayRendezvous {
        let (relays, store) = relays_with_keys(names);
        RelayRendezvous {
            relays,
            pq_only: true,
            connector: Arc::new(FakeConnector(Arc::clone(net))),
            store,
        }
    }

    fn receive(channel: &mut dyn PairingChannel) -> Vec<u8> {
        channel
            .receive(Duration::from_secs(10))
            .unwrap()
            .expect("a frame")
    }

    #[test]
    fn two_devices_meet_on_the_relay_they_share_and_stay_there() {
        let net = Arc::new(FakeNet::default());
        for name in ["a", "b", "c"] {
            net.add(name, true);
        }
        // The showing device knows a and b; the entering device b and c (another key each).
        let shows = rendezvous(&net, &["a", "b"]);
        let enters = rendezvous(&net, &["b", "c"]);
        let invite = PairingInvite::new_short().unwrap();
        let typed = PairingInvite::parse(&invite.short_code().unwrap()).unwrap();
        let mut listening = shows.listen(&invite).unwrap();
        // Nobody wrote yet: nothing to send to.
        assert!(listening.send(b"early").is_err());
        let mut entering = enters.connect(&typed).unwrap();
        // The rendezvous takes a moment to be registered; the first message is repeated.
        let first = loop {
            entering.send(b"p1").unwrap();
            if let Some(f) = listening.receive(Duration::from_millis(100)).unwrap() {
                break f;
            }
        };
        assert_eq!(first, b"p1");
        listening.send(b"p2").unwrap();
        let mut got = receive(entering.as_mut());
        // Repeats of p1 may arrive before p2.
        while got == b"p1" {
            got = receive(listening.as_mut());
        }
        assert_eq!(got, b"p2");
        entering.send(b"p3").unwrap();
        let mut got = receive(listening.as_mut());
        while got == b"p1" {
            got = receive(listening.as_mut());
        }
        assert_eq!(got, b"p3");
        // Only relay b carried the pairing; a and c never saw its frames.
        let seen = net.seen.lock().unwrap();
        let carried = |relay: &str| {
            seen.get(relay)
                .is_some_and(|s| s.iter().any(|f| f.ends_with(b"p3")))
        };
        assert!(carried("b"));
        assert!(!carried("a") && !carried("c"));
    }

    #[test]
    fn without_an_access_key_or_a_relay_there_is_no_rendezvous() {
        let net = Arc::new(FakeNet::default());
        let none = rendezvous(&net, &[]);
        let invite = PairingInvite::new_short().unwrap();
        assert!(none.listen(&invite).is_err());
        assert!(none.connect(&invite).is_err());
        // A relay that is down: the channel reports it instead of waiting forever.
        net.add("a", true);
        net.kill("a");
        let down = rendezvous(&net, &["a"]);
        let mut channel = down.listen(&invite).unwrap();
        assert!(channel.receive(Duration::from_secs(5)).is_err());
        // A QR code read by the other device carries no rendezvous key: it cannot listen.
        let qr = PairingInvite::new_qr(
            crate::remote::devices::book::tests::identities()[0].fingerprint(),
            None,
        )
        .unwrap();
        let read = PairingInvite::parse(&qr.qr_payload()).unwrap();
        net.revive("a");
        assert!(down.listen(&read).is_err());
    }
}
