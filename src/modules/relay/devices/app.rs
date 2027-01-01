// SPDX-License-Identifier: GPL-3.0-or-later
//! The paired devices in the running application: the registry (shared with the connection
//! layer and the sharing), the "Remote access" settings page, the pairing on its background
//! thread, the confirmation card for incoming connections, and the timer that ends what ran
//! out of time.
//!
//! The connection layer gets the registry from [`State::registry`] (it is the
//! [`AccessGate`](super::access::AccessGate) for incoming handshakes) and gives back its
//! [`Rendezvous`] for pairings with [`State::set_rendezvous`].

use std::sync::Arc;
use std::time::Duration;

use iced::{Element, Subscription, Task};

use super::access::{Question, Registry};
use super::confirm;
use super::page::{self, Request};
use super::pairing::{Job, Phase, Rendezvous};
use super::policy::DeviceRules;
use crate::i18n::{fill, tr};
use crate::remote::paths::pair_direct::{DirectBrake, DirectRendezvous};
use crate::{App, Message};

/// How often the timer looks at connections, questions and the pairing.
const TICK: Duration = Duration::from_secs(1);

/// The policy's rules about devices.
fn rules() -> DeviceRules {
    DeviceRules::current()
}

pub(crate) struct State {
    registry: Registry,
    rendezvous: Option<Arc<dyn Rendezvous>>,
    direct_brake: DirectBrake,
    job: Option<Job>,
    /// The question the confirmation card shows.
    pub(crate) asked: Option<Question>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Tick,
    Card(confirm::Msg),
    /// A background action of the page finished: the text for the page, or an error.
    Done(Result<String, String>),
}

impl State {
    /// Reads `devices.toml` (problems become notices). The keys are read later, without asking
    /// the keyring to unlock, by the remote end once it holds the window lock (`paths::app`),
    /// or when the user asks for it.
    pub(crate) fn at(notices: &mut Vec<String>, log_folder: Option<std::path::PathBuf>) -> State {
        State {
            registry: Registry::open(
                super::book::default_path(),
                super::keys::session_vault(),
                rules(),
                log_folder,
                notices,
            ),
            rendezvous: None,
            direct_brake: DirectBrake::default(),
            job: None,
            asked: None,
        }
    }

    /// The registry for the connection layer and the sharing.
    pub(crate) fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Where pairings meet (the connection layer: its relays and the direct path).
    pub(crate) fn set_rendezvous(&mut self, rendezvous: Option<Arc<dyn Rendezvous>>) {
        self.rendezvous = rendezvous;
    }

    /// Where pairings meet (the sharing's guest codes use it too).
    pub(crate) fn rendezvous(&self) -> Option<Arc<dyn Rendezvous>> {
        self.rendezvous.clone()
    }

    fn ticking(&self) -> bool {
        self.job.is_some()
            || self.asked.is_some()
            || self.registry.busy()
            || !self.registry.list().is_empty()
    }
}

pub(crate) fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::RemoteDevices(Msg::Tick))
}

impl App {
    pub(crate) fn remote_devices_subscription(&self) -> Subscription<Message> {
        if self.relay_on() && self.remote_devices.ticking() {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// The module `relay` went off: a pairing that waits ends, a question that waits is denied
    /// and the device key leaves the memory (it is read again when the module comes back).
    pub(crate) fn remote_devices_halt(&mut self) {
        let state = &mut self.remote_devices;
        if let Some(job) = state.job.take() {
            job.abort();
            state.registry.pairing_aborted("remote access switched off");
        }
        for question in state.registry.questions() {
            state.registry.answer(question.id, None);
        }
        state.asked = None;
        crate::focus::clear(crate::focus::Scope::RemoteConfirm);
        state.set_rendezvous(None);
        state.registry.forget_keys();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.remote_devices.pairing = page::Pairing::default();
        }
    }

    pub(crate) fn remote_devices_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Tick => self.remote_devices_tick(),
            Msg::Card(answer) => {
                if let Some(question) = self.remote_devices.asked.take() {
                    self.remote_devices
                        .registry
                        .answer(question.id, answer.rights(&question));
                    crate::focus::clear(crate::focus::Scope::RemoteConfirm);
                }
                Task::none()
            }
            Msg::Done(result) => {
                let (text, error) = match result {
                    Ok(text) => (text, false),
                    Err(text) => (text, true),
                };
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.remote_devices.finished(text, error);
                }
                self.remote_devices_refresh();
                Task::none()
            }
        }
    }

    fn remote_devices_tick(&mut self) -> Task<Message> {
        let state = &mut self.remote_devices;
        state.registry.sweep();
        for notice in state.registry.take_notices() {
            self.add_notice(notice);
        }
        let state = &mut self.remote_devices;
        let questions = state.registry.questions();
        if let Some(asked) = &state.asked {
            match questions.iter().find(|question| question.id == asked.id) {
                // The security key was touched: the card now lets the user decide.
                Some(question) if question != asked => {
                    state.asked = Some(question.clone());
                    self.w.confirm_focus = crate::focus::Ring::starting_at(0);
                    crate::focus::clear(crate::focus::Scope::RemoteConfirm);
                }
                Some(_) => {}
                None => {
                    // Answered elsewhere, timed out, or the device was blocked meanwhile.
                    state.asked = None;
                    crate::focus::clear(crate::focus::Scope::RemoteConfirm);
                }
            }
        }
        if state.asked.is_none() {
            if let Some(question) = questions.into_iter().next() {
                state.asked = Some(question);
                // Deny (the first button) has the focus; Enter keeps denying.
                self.w.confirm_focus = crate::focus::Ring::starting_at(0);
                crate::focus::clear(crate::focus::Scope::RemoteConfirm);
            }
        }
        if let Some(job) = &self.remote_devices.job {
            if let Phase::Failed(why) = job.phase() {
                self.remote_devices.job = None;
                self.remote_devices
                    .registry
                    .pairing_aborted("pairing failed");
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.remote_devices.pairing = page::Pairing {
                        phase: Some(Phase::Failed(why)),
                        ..page::Pairing::default()
                    };
                }
            }
        }
        self.remote_devices_refresh();
        Task::none()
    }

    /// The evidence of the remote access goes into the recording folder of the settings.
    pub(crate) fn remote_devices_log_folder(&mut self) {
        let (folder, _) =
            crate::recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env);
        self.remote_devices.registry.set_log_folder(folder);
    }

    /// The page shows what the registry holds now.
    pub(crate) fn remote_devices_refresh(&mut self) {
        let direct = self.remote_direct().ok();
        let elsewhere = self.remote_paths.elsewhere();
        let state = &self.remote_devices;
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        let page = &mut dialog.remote_devices;
        page.fingerprint = state.registry.fingerprint().map(|fp| fp.to_string());
        page.locked = state.registry.locked();
        page.rows = state.registry.list();
        page.rules = state.registry.rules();
        page.reachable = state.rendezvous.is_some();
        page.direct_listen = direct.as_ref().is_some_and(|l| !l.is_empty());
        page.direct = direct.is_some();
        page.elsewhere = elsewhere;
        if page.name.is_empty() {
            page.name = state.registry.name();
        }
        if let Some(job) = &state.job {
            let shown = job.shown.as_ref();
            page.pairing = page::Pairing {
                phase: Some(job.phase()),
                qr: shown.and_then(|shown| shown.qr.clone()),
                typed: shown.and_then(|shown| shown.typed.clone()),
                addresses: shown
                    .map(|shown| shown.addresses.iter().map(|a| a.to_string()).collect())
                    .unwrap_or_default(),
            };
        } else if matches!(page.pairing.phase, Some(Phase::Waiting | Phase::Compare(_))) {
            page.pairing = page::Pairing::default();
        }
        if let Some(fingerprint) = page.confirm_remove {
            if !page.rows.iter().any(|row| row.fingerprint == fingerprint) {
                page.confirm_remove = None;
            }
        }
    }

    /// A request of the "Remote access" page.
    pub(crate) fn remote_devices_request(&mut self, request: Request) -> Task<Message> {
        let registry = self.remote_devices.registry.clone();
        let done = |result: Result<Result<String, String>, String>| {
            Message::RemoteDevices(Msg::Done(result.and_then(|inner| inner)))
        };
        let task = match request {
            Request::CreateIdentity => Task::perform(
                crate::updater::blocking(move || {
                    let identity = patina_link::DeviceIdentity::generate(crate::clock::now_secs())
                        .map_err(|_| tr("The keys could not be made.").to_owned())?;
                    registry.install_identity(identity)?;
                    Ok(tr("The keys of this device are ready.").to_owned())
                }),
                done,
            ),
            Request::RotateKey => Task::perform(
                crate::updater::blocking(move || {
                    registry.rotate_device_key()?;
                    Ok(tr("The device key was renewed.").to_owned())
                }),
                done,
            ),
            Request::Unlock => Task::perform(
                crate::updater::blocking(move || {
                    registry.unlock(true)?;
                    Ok(tr("The keys were read from the keyring.").to_owned())
                }),
                done,
            ),
            Request::SetName(name) => {
                registry.set_name(&name);
                Task::none()
            }
            Request::ShowCode {
                typed,
                direct: false,
            } => {
                let rendezvous = self.remote_devices.rendezvous.clone();
                self.remote_pairing_start(rendezvous.ok_or(""), |me, rendezvous| {
                    Job::show(me, rendezvous, typed)
                });
                Task::none()
            }
            Request::ShowCode { direct: true, .. } => {
                let rendezvous = self.remote_direct().and_then(|listen| {
                    DirectRendezvous::listen_on(
                        &listen,
                        super::pairing::CODE_LIFETIME,
                        &self.remote_devices.direct_brake,
                    )
                    .map(|r| Arc::new(r) as Arc<dyn Rendezvous>)
                });
                self.remote_pairing_start(rendezvous, |me, rendezvous| {
                    Job::show(me, rendezvous, true)
                });
                Task::none()
            }
            Request::EnterCode { code, direct } => {
                let rendezvous = match direct {
                    None => self.remote_devices.rendezvous.clone().ok_or(""),
                    Some(addr) => self.remote_direct().and_then(|_| {
                        DirectRendezvous::to(addr).map(|r| Arc::new(r) as Arc<dyn Rendezvous>)
                    }),
                };
                self.remote_pairing_start(rendezvous, |me, rendezvous| {
                    Job::enter(me, rendezvous, &code)
                });
                Task::none()
            }
            Request::Matches { name, grant } => {
                let record = self.remote_devices.job.take().and_then(|job| job.confirm());
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.remote_devices.pairing = page::Pairing::default();
                }
                let Some(record) = record else {
                    let why = tr("The pairing is no longer there; start again.").to_owned();
                    return Task::done(Message::RemoteDevices(Msg::Done(Err(why))));
                };
                // The keyring (D-Bus, perhaps an unlock prompt): a background thread.
                Task::perform(
                    crate::updater::blocking(move || {
                        registry
                            .store_pairing(&record, &name, grant)
                            .map(|()| fill(tr("Paired with “{name}”."), &[("name", &name)]))
                    }),
                    done,
                )
            }
            Request::CancelPairing => {
                if let Some(job) = self.remote_devices.job.take() {
                    let comparing = matches!(job.phase(), Phase::Compare(_));
                    job.abort();
                    registry.pairing_aborted(if comparing {
                        "the digits did not match"
                    } else {
                        "cancelled"
                    });
                }
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.remote_devices.pairing = page::Pairing::default();
                }
                Task::none()
            }
            Request::Block(fingerprint, blocked) => {
                registry.set_blocked(&fingerprint, blocked);
                Task::none()
            }
            Request::SetGrant(fingerprint, grant) => {
                match registry.set_grant(&fingerprint, grant) {
                    Ok(()) => Task::none(),
                    Err(why) => Task::done(Message::RemoteDevices(Msg::Done(Err(why)))),
                }
            }
            Request::Shells(device) => {
                self.remote_shells_list(device);
                Task::none()
            }
            Request::RefreshShells => {
                self.remote_shells_refresh();
                Task::none()
            }
            Request::OpenShell(id) => return self.remote_shells_open(id),
            Request::SecurityKey(fingerprint, set) => Task::perform(
                crate::updater::blocking(move || {
                    registry.set_security_key(&fingerprint, set)?;
                    Ok(if set {
                        tr("Security key set up: it must be touched before every connection with this device.")
                    } else {
                        tr("Security key taken off this device.")
                    }
                    .to_owned())
                }),
                done,
            ),
            Request::Remove(fingerprint) => Task::perform(
                crate::updater::blocking(move || {
                    registry.remove(&fingerprint)?;
                    Ok(tr("The device was removed.").to_owned())
                }),
                done,
            ),
        };
        self.remote_devices_refresh();
        task
    }

    /// The approved addresses of the direct path, if the policy allows pairing directly (may
    /// be empty: then only to a typed address).
    fn remote_direct(&self) -> Result<Vec<std::net::SocketAddr>, &'static str> {
        super::super::paths::policy::RemoteRules::current()
            .check_direct()
            .map(|()| self.remote_paths.paths.direct.listen.clone())
            .map_err(|refusal| refusal.message())
    }

    /// Starts a pairing on `rendezvous` (an error text: why there is none; empty: nothing to
    /// say, the page offered no such button).
    fn remote_pairing_start(
        &mut self,
        rendezvous: Result<Arc<dyn Rendezvous>, &'static str>,
        start: impl FnOnce(Arc<patina_link::DeviceIdentity>, Arc<dyn Rendezvous>) -> Result<Job, String>,
    ) {
        let state = &mut self.remote_devices;
        let Some(me) = state.registry.identity() else {
            return;
        };
        if rendezvous.as_ref().is_err_and(|why| why.is_empty()) {
            return;
        }
        if let Some(old) = state.job.take() {
            old.abort();
        }
        match rendezvous
            .map_err(str::to_owned)
            .and_then(|rendezvous| start(me, rendezvous))
        {
            Ok(job) => state.job = Some(job),
            Err(why) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.remote_devices.pairing = page::Pairing {
                        phase: Some(Phase::Failed(why)),
                        ..page::Pairing::default()
                    };
                }
            }
        }
    }

    /// Keys while the confirmation card is open: Enter and Escape deny; Tab moves between
    /// the buttons, Enter and Space press the one with the focus.
    pub(crate) fn remote_confirm_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
    ) -> Task<Message> {
        use iced::keyboard::key::Named;
        if matches!(key, iced::keyboard::Key::Named(Named::Escape)) {
            return self.remote_devices_message(Msg::Card(confirm::Msg::Deny));
        }
        match crate::focus::card_key(
            &mut self.w.confirm_focus,
            crate::focus::Scope::RemoteConfirm,
            key,
            modifiers,
            (Named::Enter, confirm::Msg::Deny),
        ) {
            Some(answer) => self.remote_devices_message(Msg::Card(answer)),
            None => Task::none(),
        }
    }

    /// The confirmation card, when a question waits (in every window).
    pub(crate) fn remote_confirm_card(
        &self,
        anim: f32,
        shown: Option<usize>,
    ) -> Option<Element<'_, Message>> {
        let question = self.remote_devices.asked.as_ref()?;
        let name = self.present_text(question.name.clone());
        let route = self.present_text(question.route.clone());
        Some(
            Element::from(confirm::dialog(question, &name, &route, anim, shown))
                .map(|answer| Message::RemoteDevices(Msg::Card(answer))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::devices::access::{AccessGate, Admission, Admitted};
    use crate::remote::devices::book::tests::identities;
    use crate::remote::devices::pairing::memory::{Meeting, Shared};
    use patina_link::{Rights, TrustLevel};

    #[test]
    fn an_incoming_question_shows_the_card_and_enter_denies() {
        let mut app = crate::test_env::app();
        let registry = app.remote_devices.registry().clone();
        let fingerprint =
            crate::remote::devices::access::tests::pair(&registry, 2, TrustLevel::Trusted);
        let Admission::Ask(ticket) = registry.admit(
            b"src",
            Admitted {
                peer: identities()[2].public().clone(),
                timestamp: 1,
                requested: Rights::VIEW,
                route: "relay home".into(),
                attended: true,
            },
        ) else {
            panic!("asks");
        };
        let _ = app.remote_devices_message(Msg::Tick);
        assert!(app.is_open(crate::modal::Modal::RemoteConfirm));
        assert!(app.remote_confirm_card(1.0, Some(0)).is_some());
        let _ = app.remote_confirm_key(
            &iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter),
            iced::keyboard::Modifiers::empty(),
        );
        assert!(!app.is_open(crate::modal::Modal::RemoteConfirm));
        assert_eq!(ticket.try_answer(), Some(None), "Enter denies");
        // Blocking while a question waits takes the card away.
        let Admission::Ask(_ticket) = registry.admit(
            b"src",
            Admitted {
                peer: identities()[2].public().clone(),
                timestamp: 2,
                requested: Rights::VIEW,
                route: "relay home".into(),
                attended: true,
            },
        ) else {
            panic!("asks again");
        };
        let _ = app.remote_devices_message(Msg::Tick);
        assert!(app.is_open(crate::modal::Modal::RemoteConfirm));
        registry.set_blocked(&fingerprint, true);
        let _ = app.remote_devices_message(Msg::Tick);
        assert!(!app.is_open(crate::modal::Modal::RemoteConfirm));
    }

    #[test]
    fn the_page_pairs_through_the_rendezvous_and_stores_only_on_match() {
        let mut app = crate::test_env::app();
        app.open_settings();
        let registry = app.remote_devices.registry().clone();
        let id = &identities()[0];
        registry
            .install_identity(
                patina_link::DeviceIdentity::from_parts(&id.secret_bytes(), id.public().clone())
                    .unwrap(),
            )
            .unwrap();
        let meeting = Arc::new(Meeting::default());
        app.remote_devices
            .set_rendezvous(Some(Arc::new(Shared(meeting.clone()))));
        let _ = app.remote_devices_request(Request::ShowCode {
            typed: true,
            direct: false,
        });
        app.remote_devices_refresh();
        let code = app
            .settings_dialog
            .as_ref()
            .unwrap()
            .remote_devices
            .pairing
            .typed
            .clone()
            .unwrap();
        // The other device enters the code (here: a job of its own).
        let other = &identities()[1];
        let other = Arc::new(
            patina_link::DeviceIdentity::from_parts(&other.secret_bytes(), other.public().clone())
                .unwrap(),
        );
        let enterer = Job::enter(other, Arc::new(Shared(meeting)), &code).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while !matches!(enterer.phase(), Phase::Compare(_)) {
            assert!(std::time::Instant::now() < until, "{:?}", enterer.phase());
            std::thread::sleep(Duration::from_millis(20));
        }
        while !matches!(
            app.settings_dialog
                .as_ref()
                .unwrap()
                .remote_devices
                .pairing
                .phase,
            Some(Phase::Compare(_))
        ) {
            assert!(std::time::Instant::now() < until);
            let _ = app.remote_devices_message(Msg::Tick);
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = app.remote_devices_request(Request::Matches {
            name: "Laptop".into(),
            grant: patina_link::Grant {
                level: TrustLevel::Own,
                rights: Rights::VIEW,
                expires_at: None,
            },
        });
        // The pair secret goes into the keyring on a background task, never on the UI
        // thread (the keyring may have to be unlocked first).
        assert!(registry.list().is_empty());
        assert!(app.remote_devices.job.is_none());
    }

    #[test]
    fn the_page_pairs_directly_without_a_relay() {
        let mut app = crate::test_env::app();
        app.open_settings();
        let id = &identities()[0];
        app.remote_devices
            .registry()
            .install_identity(
                patina_link::DeviceIdentity::from_parts(&id.secret_bytes(), id.public().clone())
                    .unwrap(),
            )
            .unwrap();
        let page = |app: &crate::App| app.settings_dialog.as_ref().unwrap().remote_devices.clone();
        // No relay and no approved address: only entering a code at a typed address.
        app.remote_devices_refresh();
        assert!(page(&app).direct && !page(&app).direct_listen && !page(&app).reachable);
        let _ = app.remote_devices_request(Request::ShowCode {
            typed: true,
            direct: true,
        });
        assert!(app.remote_devices.job.is_none(), "nothing to listen on");
        app.remote_paths.paths.direct.listen = vec!["127.0.0.1:0".parse().unwrap()];
        app.remote_devices_refresh();
        assert!(page(&app).direct_listen);
        let _ = app.remote_devices_request(Request::ShowCode {
            typed: true,
            direct: true,
        });
        app.remote_devices_refresh();
        let shown = page(&app).pairing;
        let addr: std::net::SocketAddr = shown.addresses[0].parse().unwrap();
        assert!(addr.ip().is_loopback() && addr.port() != 0);
        let other = &identities()[1];
        let other = Arc::new(
            patina_link::DeviceIdentity::from_parts(&other.secret_bytes(), other.public().clone())
                .unwrap(),
        );
        let to = crate::remote::paths::pair_direct::DirectRendezvous::to(addr).unwrap();
        let enterer = Job::enter(other, Arc::new(to), &shown.typed.unwrap()).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while !matches!(page(&app).pairing.phase, Some(Phase::Compare(_))) {
            assert!(std::time::Instant::now() < until, "{:?}", enterer.phase());
            let _ = app.remote_devices_message(Msg::Tick);
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = app.remote_devices_request(Request::CancelPairing);
    }
}
