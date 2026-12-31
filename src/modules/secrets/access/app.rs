// SPDX-License-Identifier: GPL-3.0-or-later
//! The script requests in the app: they come in from the socket, the broker decides, the card
//! asks, a security key is touched or the vault unlocked on a thread of its own.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::futures::StreamExt;
use iced::{Element, Subscription, Task};
use zeroize::Zeroizing;

use super::broker::{Broker, Incoming, NoVault, Phase, Source, TouchJob};
use super::card;
use crate::focus::{self, Scope};
use crate::modules::secrets::vault::{Approval, Fido2, Fido2Cli, FidoError, Password};
use crate::modules::secrets::vault2::{Error, Vault};
use crate::{App, Message};

/// How often the card is refreshed while requests wait (arming, countdown, hung-up requesters).
const TICK: Duration = Duration::from_millis(250);

/// The vault password as typed into the card; wiped on drop, never printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PasswordText(Zeroizing<String>);

impl PasswordText {
    pub fn new(text: String) -> PasswordText {
        PasswordText(Zeroizing::new(text))
    }
}

impl std::fmt::Debug for PasswordText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PasswordText(***)")
    }
}

/// A vault unlocked on a thread, handed over once.
#[derive(Clone)]
pub struct Unlocked(Arc<Mutex<Option<Result<Vault, Error>>>>);

impl Unlocked {
    #[cfg(test)]
    pub(crate) fn for_tests(result: Result<Vault, Error>) -> Unlocked {
        Unlocked(Arc::new(Mutex::new(Some(result))))
    }
}

impl std::fmt::Debug for Unlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unlocked(..)")
    }
}

#[derive(Clone, Debug)]
pub enum Msg {
    /// A request from the socket.
    Incoming(Incoming),
    Tick,
    Allow(u64),
    Deny(u64),
    /// The security key's answer for a request.
    Touched(u64, Result<(), FidoError>),
    Password(PasswordText),
    Unlock,
    Unlocked(Unlocked),
}

/// The waiting requests and the card's unlock field.
#[derive(Debug, Default)]
pub struct State {
    broker: Broker,
    password: PasswordText,
    unlocking: bool,
    unlock_error: Option<String>,
    /// The request and phase the card showed last (a change resets its keyboard focus).
    shown: Option<(u64, Phase)>,
}

impl State {
    /// Whether the card is open (a request waits).
    pub fn is_open(&self) -> bool {
        !self.broker.is_empty()
    }

    /// A window of Patina got the focus (see [`Broker::rearm`]).
    pub fn window_focused(&mut self) {
        self.broker.rearm(Instant::now());
    }

    /// The module goes off: every waiting request is refused, the card and its password field go.
    pub(crate) fn stop(&mut self) {
        self.broker.tick(Instant::now(), Approval::Blocked, None);
        // What the refusal left (a request waiting for a key) is dropped: its sender with it.
        *self = State::default();
    }

    #[cfg(test)]
    pub(crate) fn broker(&self) -> &Broker {
        &self.broker
    }

    #[cfg(test)]
    pub(crate) fn broker_mut(&mut self) -> &mut Broker {
        &mut self.broker
    }
}

fn requests() -> impl iced::futures::Stream<Item = Message> {
    super::requests().map(|incoming| Message::SecretAccess(Msg::Incoming(incoming)))
}

fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::SecretAccess(Msg::Tick))
}

impl App {
    pub(crate) fn secret_access_subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![Subscription::run(requests)];
        if self.secret_access.is_open() {
            subscriptions.push(Subscription::run(ticks));
        }
        Subscription::batch(subscriptions)
    }

    #[allow(dead_code, reason = "called by the lock notice of the UI stage")]
    /// The accesses that wait (for the unlock, the card or the key), front first: for the
    /// notice bar of a locked vault ("2 accesses wait") and its list. No values.
    pub(crate) fn secrets_pending(&self) -> Vec<super::broker::PendingInfo> {
        self.secret_access.broker.pending(Instant::now())
    }

    #[allow(dead_code, reason = "called by the lock notice of the UI stage")]
    /// "Deny" on a pending access (also while the vault is locked).
    pub(crate) fn secrets_pending_deny(&mut self, id: u64) -> Task<Message> {
        self.secret_access_message(Msg::Deny(id))
    }

    #[allow(dead_code, reason = "called by the lock notice of the UI stage")]
    /// "Release" on the pending access in front: it works only after the unlock, when the card
    /// asks and is armed, and then follows the level of the secret (a touch if it asks for one).
    pub(crate) fn secrets_pending_release(&mut self, id: u64) -> Task<Message> {
        self.secret_access_message(Msg::Allow(id))
    }

    /// The level for scripts from the settings.
    fn script_level(&self) -> Approval {
        self.settings.secrets.script_access
    }

    pub(crate) fn secret_access_message(&mut self, msg: Msg) -> Task<Message> {
        if !self.secrets_on() {
            // Off: every request is refused at once, an unlock on its way is dropped (wiped).
            match msg {
                Msg::Incoming(incoming) => {
                    self.secret_access.broker.arrive(
                        incoming,
                        Instant::now(),
                        Approval::Blocked,
                        None,
                    );
                }
                Msg::Unlocked(Unlocked(slot)) => {
                    drop(slot.lock().unwrap_or_else(|e| e.into_inner()).take());
                }
                _ => {}
            }
            return Task::none();
        }
        // A screen lock or the idle time that the regular check has not seen yet locks the
        // vault first: nothing is decided or delivered for a script behind a locked screen.
        self.secrets_tick();
        let now = Instant::now();
        let global = self.script_level();
        let pending_wait = self.secret_rules().pending;
        self.secret_access.broker.set_unlock_wait(pending_wait);
        // Without a vault there is nothing to find (and nothing to unlock).
        let no_vault = !self.secrets.is_unlocked() && !self.secrets.exists();
        // The vault and, with it, the password managers unlocked on the Secrets page.
        let lookup = self
            .secrets
            .vault()
            .map(|vault| crate::modules::secrets::sources::Lookup {
                vault,
                sources: &self.secret_sources,
                locks: self.secrets.lock_count(),
            });
        let source: Option<&dyn Source> = if no_vault {
            Some(&NoVault)
        } else {
            lookup.as_ref().map(|lookup| lookup as &dyn Source)
        };
        let was_open = self.secret_access.is_open();
        let state = &mut self.secret_access;
        let mut task = Task::none();
        match msg {
            Msg::Incoming(incoming) => state.broker.arrive(incoming, now, global, source),
            Msg::Tick => state.broker.tick(now, global, source),
            Msg::Allow(id) => {
                if let Some(job) = state.broker.allow(id, now, global, source) {
                    task = touch(job);
                }
            }
            Msg::Deny(id) => state.broker.deny(id, now),
            Msg::Touched(id, result) => state.broker.touched(id, result, now, global, source),
            Msg::Password(text) => {
                state.password = text;
                state.unlock_error = None;
            }
            Msg::Unlock => {
                if !state.unlocking && !state.password.0.is_empty() {
                    if let Some(path) = self.secrets.path().map(PathBuf::from) {
                        state.unlocking = true;
                        state.unlock_error = None;
                        let password =
                            Password::from_string(std::mem::take(&mut *state.password.0));
                        self.secrets.begin_unlock();
                        task = unlock(path, password);
                    }
                }
            }
            Msg::Unlocked(Unlocked(slot)) => {
                state.unlocking = false;
                let result = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                match result {
                    Some(Ok(vault)) => {
                        // A screen lock while it ran keeps the vault locked: asked again.
                        self.secret_access.unlock_error =
                            (!self.secrets.opened(vault)).then(|| {
                                crate::i18n::tr(
                                    "The screen was locked meanwhile: unlock the vault again.",
                                )
                                .to_owned()
                            });
                        let lookup = self.secrets.vault().map(|vault| {
                            crate::modules::secrets::sources::Lookup {
                                vault,
                                sources: &self.secret_sources,
                                locks: self.secrets.lock_count(),
                            }
                        });
                        let source = lookup.as_ref().map(|lookup| lookup as &dyn Source);
                        self.secret_access.broker.tick(now, global, source);
                    }
                    Some(Err(err)) => state.unlock_error = Some(err.to_string()),
                    None => {}
                }
            }
        }
        self.secret_access_settle();
        // A card that just came up asks for the user's attention (it may be behind other
        // windows or on another desktop).
        if !was_open && self.secret_access.is_open() {
            if let Some(window) = self.w.window {
                task = Task::batch([
                    task,
                    iced::window::request_user_attention(
                        window,
                        Some(iced::window::UserAttention::Informational),
                    ),
                ]);
            }
        }
        task
    }

    /// After every change: a new request or phase on the card starts with "Deny" focused.
    fn secret_access_settle(&mut self) {
        let state = &mut self.secret_access;
        let shown = state.broker.front().map(|front| (front.id, front.phase));
        if shown != state.shown {
            state.shown = shown;
            self.w.confirm_focus = focus::Ring::starting_at(0);
            focus::clear(Scope::SecretAccess);
        }
        if state
            .broker
            .front()
            .is_none_or(|front| front.phase != Phase::Unlock)
        {
            state.password = PasswordText::default();
            state.unlock_error = None;
        }
    }

    /// Keys while the card is open: Escape and Enter deny; Tab moves between the buttons,
    /// Enter and Space press the one with the focus (Allow only once it is armed). A key a
    /// text field took (the password) is the field's, Escape still denies.
    pub(crate) fn secret_access_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        captured: bool,
    ) -> Task<Message> {
        use iced::keyboard::key::Named;
        let Some(id) = self.secret_access.broker.front().map(|front| front.id) else {
            return Task::none();
        };
        if matches!(key, iced::keyboard::Key::Named(Named::Escape)) {
            return self.secret_access_message(Msg::Deny(id));
        }
        if captured {
            return Task::none();
        }
        let before = self.w.confirm_focus.current();
        let pressed = focus::card_key(
            &mut self.w.confirm_focus,
            Scope::SecretAccess,
            key,
            modifiers,
            (Named::Enter, Msg::Deny(id)),
        );
        let now_on_allow = self.w.confirm_focus.current() == Some(card::ALLOW_SLOT);
        let asking = self
            .secret_access
            .broker
            .front()
            .is_some_and(|front| front.phase == Phase::Ask);
        if asking && now_on_allow && before != Some(card::ALLOW_SLOT) {
            // The keyboard focus just came to "Allow once": it waits the arming delay again,
            // so a Tab and a Space typed in one go (a completion, then the next word, while the
            // card came up unnoticed) never approve.
            self.secret_access.broker.rearm(Instant::now());
        }
        match pressed {
            Some(msg) => self.secret_access_message(msg),
            None => Task::none(),
        }
    }

    /// The card, while a request waits (in every window).
    pub(crate) fn secret_access_card(
        &self,
        anim: f32,
        shown: Option<usize>,
    ) -> Option<Element<'_, Message>> {
        let state = &self.secret_access;
        let front = state.broker.front()?;
        let now = Instant::now();
        let requester = &front.incoming.requester;
        let mut details: Vec<(&'static str, String)> = Vec::new();
        let process = &requester.process;
        details.push((
            "Program: {value}",
            self.present_text(format!(
                "{} ({} {})",
                process.exe.as_deref().unwrap_or("?"),
                crate::i18n::tr("process"),
                process.pid
            )),
        ));
        if !process.cmdline.is_empty() {
            details.push((
                "Command: {value}",
                self.present_text(process.cmdline.clone()),
            ));
        }
        if let Some(parent) = &requester.parent {
            let started_by = match (&parent.exe, parent.cmdline.is_empty()) {
                (Some(exe), false) => format!("{exe} · {}", parent.cmdline),
                (Some(exe), true) => exe.clone(),
                (None, false) => parent.cmdline.clone(),
                (None, true) => format!("{} {}", crate::i18n::tr("process"), parent.pid),
            };
            details.push(("Started by: {value}", self.present_text(started_by)));
        }
        if let Some(cwd) = &requester.cwd {
            details.push(("Folder: {value}", self.present_text(cwd.clone())));
        }
        let view = card::View {
            id: front.id,
            names: front
                .incoming
                .names
                .iter()
                .map(|name| self.present_text(name.as_str().to_owned()))
                .collect(),
            details,
            phase: front.phase,
            level: front.level,
            armed: state.broker.armed(now),
            seconds_left: front.seconds_left(now),
            waiting: state.broker.waiting(),
            password: state.password.0.as_str(),
            unlocking: state.unlocking,
            unlock_error: state.unlock_error.as_deref(),
        };
        Some(card::dialog(&view, anim, shown).map(Message::SecretAccess))
    }
}

/// Starts the security key's touch for a request (blocking up to 40 s, on a thread).
fn touch(job: TouchJob) -> Task<Message> {
    let TouchJob { id, credentials } = job;
    Task::perform(
        crate::updater::blocking(move || {
            let fido = Fido2Cli::find()?;
            // Any key of the vault will do; the one that is not plugged in fails at once.
            let mut last = FidoError::NotConfirmed;
            for credential in &credentials {
                match fido.touch(credential) {
                    Ok(()) => return Ok(()),
                    Err(err) => last = err,
                }
            }
            Err(last)
        }),
        move |result| {
            let result = result.unwrap_or(Err(FidoError::NotConfirmed));
            Message::SecretAccess(Msg::Touched(id, result))
        },
    )
}

/// Unlocks the vault on a thread (Argon2 about a second, and the security key if set up).
fn unlock(path: PathBuf, password: Password) -> Task<Message> {
    Task::perform(
        crate::updater::blocking(move || {
            crate::modules::secrets::app::unlock_job(&path, &password, None)
                .map(|opened| opened.vault)
                .map_err(|err| match err {
                    crate::modules::secrets::session::ops::OpError::Vault(err) => err,
                    crate::modules::secrets::session::ops::OpError::Enroll(_) => Error::Unlock,
                })
        }),
        |result| {
            let result = result.unwrap_or(Err(Error::Unlock));
            Message::SecretAccess(Msg::Unlocked(Unlocked(Arc::new(Mutex::new(Some(result))))))
        },
    )
}
