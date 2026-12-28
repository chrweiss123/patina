// SPDX-License-Identifier: GPL-3.0-or-later
//! A pairing as the user does it: this device shows a code (QR code, or a code to type) and
//! waits, or the user enters the other device's code. The messages are `patina_link::pairing`
//! (CPace confirms the code, the hybrid post-quantum KEM gives the keys); this module runs them
//! on a background thread over a [`Rendezvous`] of the connection layer (the relays, or the
//! direct path when the user pairs directly) and hands the result to
//! the page: the short authentication string both users compare. The pairing is stored only
//! when the user says the digits match on both screens ([`Job::confirm`]); "they differ" or
//! cancelling throws the result away and burns the code.
//!
//! One code serves exactly one attempt: a wrong code, a message that does not fit or a third
//! device that answers first ends the pairing, and a new code is needed.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use patina_link::{
    DeviceIdentity, PairingInitiator, PairingInvite, PairingRecord, PairingResponder,
};
use zeroize::Zeroizing;

use crate::i18n::tr;

/// How long a shown code waits for the other device.
pub const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// How long one message of a running pairing may take.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// The slice a wait sleeps before it looks at the cancel flag again.
const SLICE: Duration = Duration::from_millis(250);

/// One pairing's way to the other device, from the connection layer: through a relay at the
/// invite's rendezvous address, or on the direct path.
pub trait PairingChannel: Send {
    fn send(&mut self, frame: &[u8]) -> io::Result<()>;
    /// The next frame, waiting at most `timeout`; `Ok(None)`: nothing came.
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>>;
}

/// Where two devices meet for a pairing (implemented by the connection layer).
pub trait Rendezvous: Send + Sync {
    /// Waits at the rendezvous of an invite this device shows.
    fn listen(&self, invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>>;
    /// Meets the device that shows the invite the user entered.
    fn connect(&self, invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>>;
    /// The name of the relay to put into QR codes as a hint (`None`: none).
    fn relay_hint(&self) -> Option<String>;
    /// The addresses the other device may connect to (the direct path; else none).
    fn listening(&self) -> Vec<std::net::SocketAddr> {
        Vec::new()
    }
    /// What the user reads when the other device cannot be reached.
    fn unreachable(&self) -> &'static str {
        tr("No relay could be reached for the pairing.")
    }
    /// The pairing of a shown code ended (`ok`: both sides have the result).
    fn finished(&self, _ok: bool) {}
}

/// Where a pairing stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Showing the code / reaching the other device, waiting for its messages.
    Waiting,
    /// Both sides have the result: the users compare these digits.
    Compare(String),
    /// It failed or ended (a text for the user).
    Failed(String),
}

/// A running pairing.
pub struct Job {
    phase: Arc<Mutex<Phase>>,
    record: Arc<Mutex<Option<PairingRecord>>>,
    cancel: Arc<AtomicBool>,
    /// The code to show (this device shows it): QR text, or the typed form.
    pub shown: Option<Shown>,
}

/// The code this device shows.
#[derive(Clone)]
pub struct Shown {
    /// `PATINA-PAIR1:…` for the QR code.
    pub qr: Option<Zeroizing<String>>,
    /// `ABCD-EFGH-JKMN`.
    pub typed: Option<Zeroizing<String>>,
    /// Where the other device connects on the direct path (else empty).
    pub addresses: Vec<std::net::SocketAddr>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Job({:?})", self.phase())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn failed(text: &str) -> Phase {
    Phase::Failed(text.to_owned())
}

/// Waits for the next frame in slices, so a cancel is seen soon.
fn receive(
    channel: &mut dyn PairingChannel,
    cancel: &AtomicBool,
    within: Duration,
) -> Result<Vec<u8>, Phase> {
    let until = Instant::now() + within;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(failed(tr("The pairing was cancelled.")));
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(failed(tr(
                "The other device did not answer in time. Start the pairing again.",
            )));
        }
        match channel.receive(left.min(SLICE)) {
            Ok(Some(frame)) => return Ok(frame),
            Ok(None) => {}
            Err(_) => return Err(failed(tr("The connection to the other device was lost."))),
        }
    }
}

fn wrong_code() -> Phase {
    failed(tr(
        "The pairing failed: wrong code, or another device answered. The code is used up; start again.",
    ))
}

impl Job {
    fn new(shown: Option<Shown>) -> Job {
        Job {
            phase: Arc::new(Mutex::new(Phase::Waiting)),
            record: Arc::new(Mutex::new(None)),
            cancel: Arc::new(AtomicBool::new(false)),
            shown,
        }
    }

    fn spawn(
        &self,
        work: impl FnOnce(&AtomicBool) -> Result<PairingRecord, Phase> + Send + 'static,
    ) {
        let phase = self.phase.clone();
        let record = self.record.clone();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            let outcome = work(&cancel);
            let next = match outcome {
                Ok(result) if !cancel.load(Ordering::Relaxed) => {
                    let sas = result.sas.as_str().to_owned();
                    *record.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
                    Phase::Compare(sas)
                }
                Ok(_) => failed(tr("The pairing was cancelled.")),
                Err(phase) => phase,
            };
            *phase.lock().unwrap_or_else(|p| p.into_inner()) = next;
        });
    }

    /// This device shows a code and waits for the other one. `typed`: a code to type
    /// (12 characters) instead of a QR code (256-bit secret, pinned to this device).
    pub fn show(
        me: Arc<DeviceIdentity>,
        rendezvous: Arc<dyn Rendezvous>,
        typed: bool,
    ) -> Result<Job, String> {
        let invite = if typed {
            PairingInvite::new_short()
        } else {
            PairingInvite::new_qr(me.fingerprint(), rendezvous.relay_hint())
        }
        .map_err(|_| tr("No pairing code could be made.").to_owned())?;
        let shown = Shown {
            qr: (!typed).then(|| invite.qr_payload()),
            typed: invite.short_code(),
            addresses: rendezvous.listening(),
        };
        let job = Job::new(Some(shown));
        job.spawn(move |cancel| {
            let outcome = (|| {
                let mut channel = rendezvous
                    .listen(&invite)
                    .map_err(|_| failed(rendezvous.unreachable()))?;
                let responder = PairingResponder::new(invite);
                let p1 = receive(channel.as_mut(), cancel, CODE_LIFETIME)?;
                let (wait, p2) = responder.accept(&me, &p1).map_err(|_| wrong_code())?;
                channel
                    .send(&p2)
                    .map_err(|_| failed(tr("The connection to the other device was lost.")))?;
                let p3 = receive(channel.as_mut(), cancel, STEP_TIMEOUT)?;
                wait.finish(&me, &p3).map_err(|_| wrong_code())
            })();
            rendezvous.finished(outcome.is_ok());
            outcome
        });
        Ok(job)
    }

    /// The user entered (or pasted, or scanned) the other device's code.
    pub fn enter(
        me: Arc<DeviceIdentity>,
        rendezvous: Arc<dyn Rendezvous>,
        code: &str,
    ) -> Result<Job, String> {
        let invite =
            PairingInvite::parse(code).map_err(|_| tr("This is not a pairing code.").to_owned())?;
        let job = Job::new(None);
        job.spawn(move |cancel| {
            let mut channel = rendezvous
                .connect(&invite)
                .map_err(|_| failed(rendezvous.unreachable()))?;
            let (initiator, p1) = PairingInitiator::start(invite).map_err(|_| wrong_code())?;
            channel
                .send(&p1)
                .map_err(|_| failed(tr("The connection to the other device was lost.")))?;
            let p2 = receive(channel.as_mut(), cancel, STEP_TIMEOUT)?;
            let done = initiator
                .read_response(&me, &p2)
                .map_err(|_| wrong_code())?;
            channel
                .send(&done.finish)
                .map_err(|_| failed(tr("The connection to the other device was lost.")))?;
            Ok(done.record)
        });
        Ok(job)
    }

    pub fn phase(&self) -> Phase {
        self.phase.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The users said the digits match: the result to store (once).
    pub fn confirm(&self) -> Option<PairingRecord> {
        if !matches!(self.phase(), Phase::Compare(_)) {
            return None;
        }
        self.record.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    /// "They differ" or cancelled: the result is thrown away (its secret wiped).
    pub fn abort(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.record.lock().unwrap_or_else(|p| p.into_inner()).take();
        *self.phase.lock().unwrap_or_else(|p| p.into_inner()) =
            failed(tr("The pairing was cancelled."));
    }
}

/// Tests: two ends of a pairing in memory, met by rendezvous address.
#[cfg(test)]
pub(crate) mod memory {
    use std::collections::HashMap;
    use std::sync::mpsc::{channel, Receiver, Sender};

    use super::*;

    pub(crate) struct End {
        to: Sender<Vec<u8>>,
        from: Receiver<Vec<u8>>,
    }

    impl PairingChannel for End {
        fn send(&mut self, frame: &[u8]) -> io::Result<()> {
            self.to
                .send(frame.to_vec())
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
        }

        fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
            match self.from.recv_timeout(timeout) {
                Ok(frame) => Ok(Some(frame)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(None),
                Err(_) => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
            }
        }
    }

    /// A rendezvous in memory; `tamper` changes every frame the initiator sends.
    #[derive(Default)]
    pub(crate) struct Meeting {
        waiting: Mutex<HashMap<[u8; 16], End>>,
        pub(crate) tamper: AtomicBool,
    }

    struct Tampering(End, Arc<Meeting>);

    impl PairingChannel for Tampering {
        fn send(&mut self, frame: &[u8]) -> io::Result<()> {
            let mut frame = frame.to_vec();
            if self.1.tamper.load(Ordering::Relaxed) {
                let last = frame.len() - 1;
                frame[last] ^= 1;
            }
            self.0.send(&frame)
        }

        fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
            self.0.receive(timeout)
        }
    }

    pub(crate) struct Shared(pub(crate) Arc<Meeting>);

    impl Rendezvous for Shared {
        fn listen(&self, invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>> {
            let (a_to, b_from) = channel();
            let (b_to, a_from) = channel();
            self.0.waiting.lock().unwrap().insert(
                invite.rendezvous.0,
                End {
                    to: b_to,
                    from: b_from,
                },
            );
            Ok(Box::new(End {
                to: a_to,
                from: a_from,
            }))
        }

        fn connect(&self, invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>> {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(end) = self.0.waiting.lock().unwrap().remove(&invite.rendezvous.0) {
                    return Ok(Box::new(Tampering(end, self.0.clone())));
                }
                if Instant::now() > until {
                    return Err(io::ErrorKind::NotFound.into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn relay_hint(&self) -> Option<String> {
            Some("home".into())
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::memory::{Meeting, Shared};
    use super::*;
    use crate::remote::devices::book::tests::identities;

    /// Waits until the job is no longer waiting (at most 30 s).
    pub(crate) fn settled(job: &Job) -> Phase {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let phase = job.phase();
            if phase != Phase::Waiting || Instant::now() > until {
                return phase;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The identities of the tests behind an `Arc` (rebuilt from their parts, cheap).
    pub(crate) fn me(index: usize) -> Arc<DeviceIdentity> {
        let id = &identities()[index];
        Arc::new(DeviceIdentity::from_parts(&id.secret_bytes(), id.public().clone()).unwrap())
    }

    #[test]
    fn both_sides_see_the_same_digits_and_store_each_other() {
        for typed in [false, true] {
            let meeting = Arc::new(Meeting::default());
            let rendezvous: Arc<dyn Rendezvous> = Arc::new(Shared(meeting.clone()));
            let shower = Job::show(me(0), rendezvous.clone(), typed).unwrap();
            let shown = shower.shown.clone().unwrap();
            let code = if typed {
                shown.typed.clone().unwrap()
            } else {
                assert!(shown.qr.as_ref().unwrap().starts_with("PATINA-PAIR1:"));
                shown.qr.clone().unwrap()
            };
            let enterer = Job::enter(me(1), rendezvous, &code).unwrap();
            let (a, b) = (settled(&shower), settled(&enterer));
            assert!(matches!(a, Phase::Compare(_)), "{a:?}");
            assert_eq!(a, b, "the same digits on both screens");
            let at_shower = shower.confirm().unwrap();
            let at_enterer = enterer.confirm().unwrap();
            assert!(at_shower
                .peer
                .fingerprint()
                .ct_eq(&identities()[1].fingerprint()));
            assert!(at_enterer
                .peer
                .fingerprint()
                .ct_eq(&identities()[0].fingerprint()));
            assert_eq!(at_shower.secret.as_bytes(), at_enterer.secret.as_bytes());
            assert!(shower.confirm().is_none(), "handed out once");
        }
    }

    #[test]
    fn a_tampered_or_mistyped_pairing_fails_and_a_mismatch_stores_nothing() {
        let meeting = Arc::new(Meeting::default());
        meeting.tamper.store(true, Ordering::Relaxed);
        let rendezvous: Arc<dyn Rendezvous> = Arc::new(Shared(meeting.clone()));
        let shower = Job::show(me(0), rendezvous.clone(), true).unwrap();
        let code = shower.shown.clone().unwrap().typed.unwrap();
        let enterer = Job::enter(me(1), rendezvous.clone(), &code).unwrap();
        // One side notices at once (which one depends on the changed byte); neither ever
        // gets to the digits.
        let until = Instant::now() + Duration::from_secs(20);
        while ![shower.phase(), enterer.phase()]
            .iter()
            .any(|phase| matches!(phase, Phase::Failed(_)))
        {
            assert!(Instant::now() < until, "a tampered pairing fails");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(shower.confirm().is_none() && enterer.confirm().is_none());
        shower.abort();
        enterer.abort();
        assert!(matches!(enterer.phase(), Phase::Failed(_)));

        // A wrong code: the shower's one attempt is used up.
        meeting.tamper.store(false, Ordering::Relaxed);
        let shower = Job::show(me(0), rendezvous.clone(), true).unwrap();
        let code = shower.shown.clone().unwrap().typed.unwrap();
        let mut wrong: Vec<char> = code.chars().collect();
        let last = wrong.len() - 1;
        wrong[last] = if wrong[last] == 'A' { 'B' } else { 'A' };
        let wrong: String = wrong.into_iter().collect();
        let enterer = Job::enter(me(1), rendezvous.clone(), &wrong).unwrap();
        assert!(matches!(settled(&shower), Phase::Failed(_)));
        assert!(matches!(settled(&enterer), Phase::Failed(_)));

        // The digits differ (the user says so): nothing to store.
        let shower = Job::show(me(0), rendezvous.clone(), false).unwrap();
        let code = shower.shown.clone().unwrap().qr.unwrap();
        let enterer = Job::enter(me(1), rendezvous, &code).unwrap();
        assert!(matches!(settled(&shower), Phase::Compare(_)));
        assert!(matches!(settled(&enterer), Phase::Compare(_)));
        shower.abort();
        assert!(shower.confirm().is_none());
        assert!(Job::enter(me(1), Arc::new(Shared(Arc::default())), "no code").is_err());
    }
}
