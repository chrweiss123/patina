// SPDX-License-Identifier: GPL-3.0-or-later
//! The password filler in the application (see `password.rs` for the parts without the app).
//!
//! Why this way: Patina already knows when a program reads a line without echo
//! (`Session::echo_hidden`) and what a password prompt looks like
//! (`broadcast_history::asks_secret`). When the focused pane waits at such a prompt, a bar
//! below its terminal offers the matching entries of the system keyring by their labels; only
//! a click or the shortcut (Ctrl+Shift+Alt+K) reads the secret and types it, never anything
//! by itself.
//!
//! The secret takes the shortest way: read on a background thread, handed over once in a
//! [`SecretBox`], checked (`password::checked`), written straight to the PTY's master side
//! (`Session::write_secret`) and overwritten. It never passes `App::deliver`, so it reaches
//! neither the other panes of a broadcast, nor the line buffer, the broadcast and editor
//! histories, the comparison, runbooks, the evidence log (which sees the screen, and the
//! prompt does not echo), the case file, recordings, the clipboard or the session. "Insert"
//! types it without Enter (the user sends it); "Insert and send" adds Enter.
//!
//! While Patina's vault is unlocked, its matching entries come first in the offer (then those of
//! the unlocked KeePass files and Bitwarden of the Secrets page, read on a thread when chosen)
//! (`password::vault_choices`, same target and trust rules); inserting one reads its value from
//! the vault at that moment (a vault locked meanwhile types nothing) and writes it the same
//! short way.
//!
//! Before writing, the pane must still be the focused one and still wait at the same prompt
//! (same row, same line): a keyring that took its time (KeePassXC may ask) cannot type the
//! password into whatever came after. In presentation mode the bar names neither host, user
//! nor labels.

use std::sync::{Arc, Mutex, OnceLock};

use crate::present_view::text;
use iced::widget::container;
use iced::{Element, Length, Task};

use crate::i18n::{fill, tr};
use crate::modules::filler::password::{
    self as password, Choice, Found, PasswordStore, Secret, Target,
};
use crate::overlay::{self, BarKind};
use crate::plugin::secret::SecretError;
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{updater, App, Message};

/// The keyring of the session (nothing is connected before a prompt needs it).
#[cfg(not(test))]
fn new_store() -> Arc<dyn PasswordStore> {
    Arc::new(crate::keyring::Keyring::session())
}

/// Tests never reach the user's keyring: without a store of their own there is none.
#[cfg(test)]
fn new_store() -> Arc<dyn PasswordStore> {
    Arc::new(password::FakeStore {
        missing: true,
        ..password::FakeStore::default()
    })
}

/// Where a prompt stands: the cursor row's text and its line (counted with the scrollback, so
/// the same prompt asked again on the next line is another one).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    row: String,
    line: i64,
}

/// The offer's state.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Looking,
    Found(Vec<Choice>),
    /// Entries may match, but the keyring is locked.
    Locked(Vec<String>),
    /// The secret is being read (or the keyring unlocked).
    Busy,
    /// Written; `true` with Enter.
    Inserted(bool),
    Failed(String),
    /// Closed by the user, or nothing found: not offered (or searched) again at this prompt.
    Dismissed,
}

#[derive(Clone, Debug)]
struct Offer {
    pane: PaneId,
    serial: u64,
    spot: Spot,
    target: Target,
    phase: Phase,
    selected: usize,
    /// Asked for with the shortcut: "nothing found" is said, not kept quiet.
    asked: bool,
    /// The vault's entries for the target (found when the offer started, while unlocked).
    vault: Vec<Choice>,
    /// What decided which saved entries were offered (see [`App::password_stamp`]).
    stamp: Stamp,
}

/// The state of the vault and the password managers an offer was made under: whether the vault
/// is unlocked, its lock count and size, and how many sources are unlocked with how many
/// entries. A change withdraws or renews the offer (see [`App::password_vault_sync`]).
type Stamp = (bool, u64, usize, usize, usize);

/// The password filler's state (application-wide; one offer, for the focused pane).
#[derive(Default)]
pub(crate) struct Passwords {
    store: Arc<OnceLock<Arc<dyn PasswordStore>>>,
    offer: Option<Offer>,
    serial: u64,
}

impl Passwords {
    fn store(&self) -> Arc<dyn PasswordStore> {
        self.store.get_or_init(new_store).clone()
    }

    /// Tests: `store` in place of the keyring.
    #[cfg(test)]
    pub(crate) fn set_store(&mut self, store: Arc<dyn PasswordStore>) {
        self.store = Arc::new(OnceLock::from(store));
    }
}

/// A secret handed from the background thread to the app once: taken out by the first reader;
/// dropped unread, it is overwritten all the same (see [`Secret`]).
#[derive(Clone)]
pub(crate) struct SecretBox(Arc<Mutex<Option<Secret>>>);

impl SecretBox {
    pub(crate) fn take(&self) -> Option<Secret> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretBox(***)")
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// The keyring's answer for the offer `serial`.
    Found(u64, Result<Found, SecretError>),
    /// Another entry of the list.
    Pick(usize),
    /// Type the chosen entry; `true`: and press Enter.
    Insert(bool),
    /// The secret for the offer `serial` (with Enter or not), or why it is not typed.
    Fetched(u64, bool, Result<SecretBox, String>),
    Unlock,
    Unlocked(u64, Result<(), SecretError>),
    Dismiss,
}

/// The keyring's answer for the offer `serial` (on a background thread).
fn look_up(serial: u64, store: &dyn PasswordStore, target: &Target) -> Message {
    Message::Password(Msg::Found(serial, password::find(store, target)))
}

/// The secret of the entry `id` for the offer `serial`, checked (on a background thread).
fn read_secret(serial: u64, send: bool, store: &dyn PasswordStore, id: &str) -> Message {
    let result = store
        .secret(id)
        .map_err(|error| error.message())
        .and_then(checked_secret);
    Message::Password(Msg::Fetched(serial, send, result))
}

/// `secret` if it may be typed (`password::checked`), boxed for the app; else why not.
pub(crate) fn checked_secret(secret: Secret) -> Result<SecretBox, String> {
    password::checked(secret)
        .map_err(|refused| {
            match refused {
                password::Refused::Empty => tr("The saved password is empty."),
                password::Refused::TooLong => tr("The saved password is too long."),
                password::Refused::Control => tr(
                    "The saved password contains control characters (such as a line break); Patina does not type it.",
                ),
            }
            .to_owned()
        })
        .map(|secret| SecretBox(Arc::new(Mutex::new(Some(secret)))))
}

/// Whether telnet shows the pane's lines: Patina opened it as a telnet connection, or telnet
/// runs in its foreground. telnet sets echo off and line editing on when its server asks for it
/// (`WILL ECHO` without `SGA`), so a prompt of the server looks like one of this machine.
/// Any program named like telnet counts (`inetutils-telnet`, `telnet-ssl`, `telnet.netkit`).
fn runs_telnet(pane: &crate::Pane) -> bool {
    pane.launch
        .as_ref()
        .is_some_and(|launch| matches!(launch.connect, crate::hosts::Connect::Telnet(_)))
        || pane.session.foreground_command().is_some_and(|argv| {
            argv.first()
                .and_then(|program| std::path::Path::new(program).file_name())
                .is_some_and(|name| name.to_string_lossy().contains("telnet"))
        })
}

/// This machine's name.
fn hostname() -> Option<String> {
    Some(crate::snippet_scope::local_hostname())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

impl App {
    /// Whether the module is on (see `modules.toml`). Off, no prompt is looked at, nothing is
    /// offered, and no answer that is still on its way is typed.
    pub(crate) fn password_on(&self) -> bool {
        self.modules.is_enabled(super::ID)
    }

    /// The module was switched off (before `secrets`, which it needs): the offer goes, and an
    /// answer on its way finds no offer to belong to (its secret is overwritten unread).
    pub(crate) fn password_stop(&mut self) {
        self.passwords.offer = None;
        self.passwords.serial += 1;
    }

    pub(crate) fn password_message(&mut self, message: Msg) -> Task<Message> {
        if !self.password_on() {
            if let Msg::Fetched(_, _, Ok(secret)) = message {
                drop(secret.take());
            }
            return Task::none();
        }
        match message {
            Msg::Found(serial, result) => {
                self.password_found(serial, result);
                Task::none()
            }
            Msg::Pick(index) => {
                if let Some(offer) = &mut self.passwords.offer {
                    offer.selected = index;
                }
                Task::none()
            }
            Msg::Insert(send) => self.password_insert(send),
            Msg::Fetched(serial, send, result) => {
                self.password_fetched(serial, send, result);
                Task::none()
            }
            Msg::Unlock => self.password_unlock(),
            Msg::Unlocked(serial, result) => self.password_unlocked(serial, result),
            Msg::Dismiss => {
                if let Some(offer) = &mut self.passwords.offer {
                    offer.phase = Phase::Dismissed;
                }
                Task::none()
            }
        }
    }

    /// The password prompt the focused pane `id` waits at and what it asks for; `None` when it
    /// waits at none (or Patina cannot tell for whom), or when the PTY thread holds the
    /// terminal (see [`App::password_look_busy`]).
    fn password_spot(&self, id: PaneId) -> Option<(Spot, Target)> {
        self.password_look_busy(id).flatten()
    }

    /// [`App::password_spot`] that tells a busy terminal (`None`) from no prompt
    /// (`Some(None)`). Never waits for the PTY thread: it runs after every wake-up.
    fn password_look_busy(&self, id: PaneId) -> Option<Option<(Spot, Target)>> {
        let pane = self.focused();
        if pane.id != id || !pane.status.is_running() || pane.tmux.is_some() {
            return Some(None);
        }
        let look = pane.session.editor_look()?;
        if look.full_screen {
            return Some(None);
        }
        let Some(prompt) = password::parse(&look.cursor_row) else {
            return Some(None);
        };
        let line = {
            use alacritty_terminal::grid::Dimensions;
            let term = pane.session.term.try_lock_unfair()?;
            let history = i64::try_from(term.history_size()).unwrap_or(i64::MAX);
            history + i64::from(term.grid().cursor.point.line.0)
        };
        let connection = match &pane.launch {
            Some(launch) => Some((launch.host.clone(), launch.user.clone())),
            None => pane
                .foreground_connection()
                .map(|seen| (seen.host, seen.user)),
        };
        let facts = password::Pane {
            local: pane.session.echo_hidden() && !runs_telnet(pane),
            connection,
            hostname: hostname(),
        };
        let spot = Spot {
            row: look.cursor_row,
            line,
        };
        Some(password::target(&prompt, &facts).map(|target| (spot, target)))
    }

    /// New output in pane `id`: an offer for a password prompt that came, gone with the prompt.
    pub(crate) fn password_look(&mut self, id: PaneId) -> Task<Message> {
        if !self.password_on() {
            return Task::none();
        }
        if self.focused().id != id {
            return Task::none();
        }
        // The PTY thread holds the terminal: the next wake-up looks again.
        let Some(spot) = self.password_look_busy(id) else {
            return Task::none();
        };
        let offer = self.passwords.offer.as_ref();
        match spot {
            Some((spot, _)) if offer.is_some_and(|o| o.pane == id && o.spot == spot) => {
                Task::none()
            }
            Some((spot, target)) => self.password_start(id, spot, target, false),
            None => {
                if offer.is_some_and(|o| o.pane == id) {
                    self.passwords.offer = None;
                }
                Task::none()
            }
        }
    }

    /// Looks for the passwords of `target` in the background.
    fn password_start(
        &mut self,
        pane: PaneId,
        spot: Spot,
        target: Target,
        asked: bool,
    ) -> Task<Message> {
        self.passwords.serial += 1;
        let serial = self.passwords.serial;
        let store = self.passwords.store();
        let wanted = target.clone();
        let mut vault = self.password_vault_choices(&target);
        // Then the unlocked password managers of the Secrets page (KeePass files, Bitwarden).
        vault.extend(self.secret_sources_filler_choices(&target));
        vault.truncate(password::MAX_CHOICES);
        self.passwords.offer = Some(Offer {
            pane,
            serial,
            spot,
            target,
            phase: Phase::Looking,
            selected: 0,
            asked,
            vault,
            stamp: self.password_stamp(),
        });
        Task::perform(
            updater::blocking(move || look_up(serial, store.as_ref(), &wanted)),
            move |result| {
                result.unwrap_or_else(|error| {
                    Message::Password(Msg::Found(serial, Err(SecretError::Failed(error))))
                })
            },
        )
    }

    /// What decides which entries of the vault and the unlocked password managers are offered.
    fn password_stamp(&self) -> Stamp {
        let open = self
            .secret_sources
            .list
            .iter()
            .filter(|source| source.unlocked())
            .fold((0, 0), |(sources, entries), source| {
                (sources + 1, entries + source.view.entries.len())
            });
        (
            self.secrets.is_unlocked(),
            self.secrets
                .lock_count()
                .load(std::sync::atomic::Ordering::SeqCst),
            self.secrets
                .vault()
                .map_or(0, crate::modules::secrets::vault::Vault::len),
            open.0,
            open.1,
        )
    }

    /// After every message: an offer made under another state of the vault or the password
    /// managers (the vault locked, a source locked or unlocked, entries added) is made again
    /// for the same prompt, so a lock takes the entries (and their names) off the bar at once
    /// and an unlock brings them. An entry read or being read is not touched here: a value
    /// that arrives after a lock is dropped (`App::filled`, `password_from_vault`).
    pub(crate) fn password_vault_sync(&mut self) -> Task<Message> {
        if !self.password_on() {
            return Task::none();
        }
        let Some(offer) = &self.passwords.offer else {
            return Task::none();
        };
        let stamp = self.password_stamp();
        if offer.stamp == stamp {
            return Task::none();
        }
        let renew = matches!(
            offer.phase,
            Phase::Looking | Phase::Found(_) | Phase::Locked(_) | Phase::Dismissed
        );
        let (pane, spot, target, asked) = (
            offer.pane,
            offer.spot.clone(),
            offer.target.clone(),
            offer.asked,
        );
        if !renew || self.password_current().is_none() {
            if let Some(offer) = &mut self.passwords.offer {
                offer.stamp = stamp;
            }
            return Task::none();
        }
        self.password_start(pane, spot, target, asked)
    }

    /// `who` of the offer as the interface may show it.
    fn password_who(&self, target: &Target) -> String {
        match self.present_masker() {
            Some(_) => tr("this prompt").to_owned(),
            None => target.who(),
        }
    }

    /// The unlocked vault's entries for `target` (none while it is locked).
    fn password_vault_choices(&self, target: &Target) -> Vec<Choice> {
        let Some(vault) = self.secrets.vault() else {
            return Vec::new();
        };
        password::vault_choices(
            target,
            vault.entries().map(|(name, entry)| password::VaultEntry {
                name: name.as_str(),
                user: entry.user(),
                used_in: entry.used_in(),
            }),
        )
    }

    fn password_found(&mut self, serial: u64, result: Result<Found, SecretError>) {
        let Some(offer) = self
            .passwords
            .offer
            .as_mut()
            .filter(|offer| offer.serial == serial)
        else {
            return;
        };
        let asked = offer.asked;
        // The vault's entries first, then the keyring's (whatever the keyring answered).
        let result = match result {
            _ if offer.vault.is_empty() => result,
            Ok(mut found) => {
                let mut choices = offer.vault.clone();
                choices.append(&mut found.choices);
                choices.truncate(password::MAX_CHOICES);
                found.choices = choices;
                Ok(found)
            }
            Err(_) => Ok(Found {
                choices: offer.vault.clone(),
                locked: Vec::new(),
            }),
        };
        match result {
            Ok(found) if !found.choices.is_empty() => offer.phase = Phase::Found(found.choices),
            Ok(found) if !found.locked.is_empty() => offer.phase = Phase::Locked(found.locked),
            Ok(_) => {
                // Hidden, so the same prompt is not searched again after every output.
                offer.phase = Phase::Dismissed;
                let target = offer.target.clone();
                if asked {
                    let who = self.password_who(&target);
                    self.add_notice(fill(
                        tr("No saved password for {who} in the keyring."),
                        &[("who", &who)],
                    ));
                }
            }
            Err(error) if asked => offer.phase = Phase::Failed(error.message()),
            // Unasked, a keyring that is missing or fails is not worth a bar at every prompt.
            Err(_) => offer.phase = Phase::Dismissed,
        }
    }

    /// The offer of the focused pane, while it still waits at the offer's prompt.
    fn password_current(&self) -> Option<&Offer> {
        let offer = self.passwords.offer.as_ref()?;
        let (spot, _) = self.password_spot(offer.pane)?;
        (spot == offer.spot).then_some(offer)
    }

    /// "Insert" / "Insert and send": reads the chosen entry's secret in the background.
    fn password_insert(&mut self, send: bool) -> Task<Message> {
        let Some(offer) = self.password_current() else {
            self.passwords.offer = None;
            return Task::none();
        };
        let Phase::Found(choices) = &offer.phase else {
            return Task::none();
        };
        let Some(choice) = choices.get(offer.selected).or(choices.first()) else {
            return Task::none();
        };
        let id = choice.id.clone();
        let serial = offer.serial;
        if let Some(name) = id.strip_prefix(password::VAULT_ID) {
            let result = self.password_from_vault(name);
            self.password_fetched(serial, send, result);
            return Task::none();
        }
        if id.starts_with(crate::modules::secrets::sources::app::FILLER_ID) {
            if let Some(offer) = &mut self.passwords.offer {
                offer.phase = Phase::Busy;
            }
            return self.secret_sources_fill(serial, send, &id);
        }
        let store = self.passwords.store();
        if let Some(offer) = &mut self.passwords.offer {
            offer.phase = Phase::Busy;
        }
        Task::perform(
            updater::blocking(move || read_secret(serial, send, store.as_ref(), &id)),
            move |result| {
                result.unwrap_or_else(|error| {
                    Message::Password(Msg::Fetched(serial, send, Err(error)))
                })
            },
        )
    }

    /// The value of the vault entry `name`, checked like a keyring's secret; the vault must
    /// still be unlocked.
    fn password_from_vault(&mut self, name: &str) -> Result<SecretBox, String> {
        let key =
            crate::modules::secrets::vault::SecretName::new(name).map_err(|err| err.to_string())?;
        self.secrets.touch();
        let value = self
            .secrets
            .vault()
            .ok_or_else(|| tr("The vault is locked.").to_owned())?
            .get(&key)
            .ok_or_else(|| tr("The vault no longer holds this entry.").to_owned())?
            .value()
            .as_bytes()
            .to_vec();
        let secret = password::checked(Secret::new(value)).map_err(|refused| {
            match refused {
                password::Refused::Empty => tr("The saved password is empty."),
                password::Refused::TooLong => tr("The saved password is too long."),
                password::Refused::Control => tr(
                    "The saved password contains control characters (such as a line break); Patina does not type it.",
                ),
            }
            .to_owned()
        })?;
        Ok(SecretBox(Arc::new(Mutex::new(Some(secret)))))
    }

    /// The secret arrived: typed into the pane if it still waits at the same prompt.
    pub(crate) fn password_fetched(
        &mut self,
        serial: u64,
        send: bool,
        result: Result<SecretBox, String>,
    ) {
        if self
            .passwords
            .offer
            .as_ref()
            .is_none_or(|offer| offer.serial != serial)
        {
            return;
        }
        let secret = match result {
            Ok(secret) => secret.take(),
            Err(message) => {
                if let Some(offer) = &mut self.passwords.offer {
                    offer.phase = Phase::Failed(message);
                }
                return;
            }
        };
        let Some(secret) = secret else {
            return;
        };
        // `password_current` holds only while the offer's pane is the focused one.
        if self.password_current().is_none() {
            self.passwords.offer = None;
            self.add_notice(
                tr("The password was not inserted: the pane no longer waits at that prompt.")
                    .to_owned(),
            );
            return;
        }
        // Whatever the manager gave is masked from now on (a program that echoes it after all).
        crate::modules::secrets::vault::mask::learn(&[
            crate::modules::secrets::vault::SecretValue::new(secret.expose()),
        ]);
        let pane = self.focused_mut();
        let mut written = pane.session.write_secret(secret.expose());
        drop(secret);
        if written && send {
            written = pane.session.write_secret(b"\r");
        }
        pane.session.scroll_to_bottom();
        pane.cache.clear();
        if let Some(offer) = &mut self.passwords.offer {
            offer.phase = if written {
                Phase::Inserted(send)
            } else {
                Phase::Failed(tr("The password could not be written to the terminal.").to_owned())
            };
        }
    }

    /// "Unlock": asks the keyring to unlock the entries that may match, then looks again.
    fn password_unlock(&mut self) -> Task<Message> {
        let Some(offer) = self.password_current() else {
            return Task::none();
        };
        let Phase::Locked(ids) = &offer.phase else {
            return Task::none();
        };
        let ids = ids.clone();
        let serial = offer.serial;
        let store = self.passwords.store();
        if let Some(offer) = &mut self.passwords.offer {
            offer.phase = Phase::Busy;
        }
        Task::perform(
            updater::blocking(move || store.unlock(&ids)),
            move |result| {
                let result = result.unwrap_or_else(|error| Err(SecretError::Failed(error)));
                Message::Password(Msg::Unlocked(serial, result))
            },
        )
    }

    fn password_unlocked(&mut self, serial: u64, result: Result<(), SecretError>) -> Task<Message> {
        let Some(offer) = self
            .passwords
            .offer
            .as_mut()
            .filter(|offer| offer.serial == serial)
        else {
            return Task::none();
        };
        match result {
            Ok(()) => {
                let (pane, spot, target) = (offer.pane, offer.spot.clone(), offer.target.clone());
                self.password_start(pane, spot, target, true)
            }
            Err(error) => {
                offer.phase = Phase::Failed(error.message());
                Task::none()
            }
        }
    }

    /// Whether Ctrl+Shift+Alt+K is Patina's: only while the focused pane waits at a password
    /// prompt (otherwise the key reaches the program).
    pub(crate) fn password_shortcut_applies(&self) -> bool {
        self.password_on() && self.password_spot(self.focused().id).is_some()
    }

    /// Ctrl+Shift+Alt+K: inserts the chosen entry (without Enter), unlocks a locked keyring, or
    /// looks for an offer at a prompt without one.
    pub(crate) fn password_shortcut(&mut self) -> Task<Message> {
        if !self.password_on() {
            return Task::none();
        }
        let id = self.focused().id;
        match self.password_current().map(|offer| &offer.phase) {
            Some(Phase::Found(_)) => return self.password_insert(false),
            Some(Phase::Locked(_)) => return self.password_unlock(),
            Some(Phase::Looking | Phase::Busy) => return Task::none(),
            _ => {}
        }
        match self.password_spot(id) {
            Some((spot, target)) => self.password_start(id, spot, target, true),
            None => Task::none(),
        }
    }

    /// What the offer's bar says and the labels of its list (one entry: no list); `None`: no
    /// bar. In presentation mode neither host, user nor labels.
    fn password_texts(&self, offer: &Offer) -> Option<(String, Vec<String>)> {
        let masked = self.present_masker().is_some();
        let who = self.password_who(&offer.target);
        let message = match &offer.phase {
            Phase::Looking if !offer.asked => return None,
            Phase::Dismissed => return None,
            Phase::Looking => tr("Looking in the keyring…").to_owned(),
            Phase::Busy => tr("Waiting for the keyring…").to_owned(),
            Phase::Found(choices) => {
                let key = self
                    .keymap
                    .chord_of("filler.insert")
                    .map(|chord| crate::keymap::chord_label(&chord));
                let message = match (&key, masked) {
                    (Some(key), false) => fill(
                        tr("Saved password for {who} available ({key} inserts it)"),
                        &[("who", &who), ("key", key)],
                    ),
                    (None, false) => {
                        fill(tr("Saved password for {who} available"), &[("who", &who)])
                    }
                    (Some(key), true) => fill(
                        tr("Saved password available ({key} inserts it)"),
                        &[("key", key)],
                    ),
                    (None, true) => tr("Saved password available").to_owned(),
                };
                let labels = choices
                    .iter()
                    .enumerate()
                    .filter(|_| choices.len() > 1)
                    .map(|(index, choice)| {
                        if masked {
                            fill(
                                tr("Entry {number}"),
                                &[("number", &(index + 1).to_string())],
                            )
                        } else {
                            crate::urlhost::truncate_middle(&choice.label, 24)
                        }
                    })
                    .collect();
                return Some((message, labels));
            }
            Phase::Locked(_) => fill(
                tr("A saved password for {who} may be in the locked keyring"),
                &[("who", &who)],
            ),
            Phase::Inserted(false) => tr("Password inserted. Press Enter to send it.").to_owned(),
            Phase::Inserted(true) => tr("Password sent.").to_owned(),
            Phase::Failed(message) => message.clone(),
        };
        Some((message, Vec::new()))
    }

    /// The bar below the focused pane's terminal while it has an offer.
    fn password_bar(
        &self,
        pane: PaneId,
        width: f32,
        focused: bool,
    ) -> Option<Element<'_, Message>> {
        let offer = self
            .passwords
            .offer
            .as_ref()
            .filter(|offer| offer.pane == pane && focused)?;
        let (message, labels) = self.password_texts(offer)?;
        let action = |label: &str, kind, message| {
            overlay::compact_action(label.to_owned(), kind, Some(Message::Password(message)))
        };
        let mut buttons: Vec<Element<'_, Message>> = labels
            .into_iter()
            .enumerate()
            .map(|(index, label)| {
                let kind = if index == offer.selected {
                    ButtonKind::Soft
                } else {
                    ButtonKind::Ghost
                };
                action(&label, kind, Msg::Pick(index))
            })
            .collect();
        match offer.phase {
            Phase::Found(_) => {
                buttons.push(action(
                    tr("Insert"),
                    ButtonKind::Primary,
                    Msg::Insert(false),
                ));
                buttons.push(action(
                    tr("Insert and send"),
                    ButtonKind::Secondary,
                    Msg::Insert(true),
                ));
            }
            Phase::Locked(_) => {
                buttons.push(action(tr("Unlock"), ButtonKind::Primary, Msg::Unlock))
            }
            _ => {}
        }
        buttons.push(action(tr("Close"), ButtonKind::Ghost, Msg::Dismiss));
        let t = theme::tokens();
        // Room for the pill and the buttons (estimated like the watch bar's).
        let room = width - dim::scaled(160.0 + 110.0 * buttons.len() as f32);
        let label = text(crate::titlebar::fit_title(
            &message,
            room.max(0.0),
            dim::font_ui(),
        ))
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None)
        .color(t.text);
        let label = container(label).width(Length::Fill).clip(true);
        let content = iced::widget::row![overlay::pill(tr("Password"), PillKind::Verdigris), label]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        Some(overlay::bar(overlay::bar_row(content.into(), buttons), BarKind::Accent).into())
    }

    /// The pane's terminal with the password offer below it, if it has one.
    pub(crate) fn with_password_bar<'a>(
        &'a self,
        canvas: Element<'a, Message>,
        pane: PaneId,
        width: f32,
        focused: bool,
    ) -> Element<'a, Message> {
        match self
            .password_bar(pane, width, focused)
            .filter(|_| self.password_on())
        {
            Some(bar) => iced::widget::column![canvas, bar]
                .spacing(dim::space_s())
                .into(),
            None => canvas,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;
    use crate::modules::filler::password::FakeStore;
    use crate::test_env::key_press as press;

    /// The secret of the tests: never on the screen, in a file or a store after it is typed.
    const SECRET: &str = "Pa55-w0rd~xq";

    /// What the test program prints for the line it read: its bytes in hex, so the screen
    /// shows that the password arrived without showing the password.
    fn hex(text: &str) -> String {
        text.bytes().map(|b| format!("{b:02x}")).collect()
    }

    /// The command that reads a password without echo and prints it in hex.
    const SILENT: &str = "stty -echo; printf 'Pass''word: '; read pw; stty echo; echo; printf %s \"$pw\" | od -An -tx1 | tr -d ' \\n'; echo";

    /// An app whose keyring holds `SECRET` for this machine, and that keyring.
    fn app_with_entry(dir: &Path) -> (App, Arc<FakeStore>) {
        let mut app = crate::test_env::app();
        app.recording_env = crate::recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        let store = Arc::new(FakeStore::default());
        let host = hostname().expect("a host name");
        store.add("This machine (test)", &[("patina-host", &host)], SECRET);
        app.passwords.set_store(store.clone());
        (app, store)
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(press(
                Key::Character(s.as_str().into()),
                Modifiers::empty(),
                Some(&s),
            ));
        }
    }

    fn enter(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
    }

    /// Ctrl+Shift+Alt+K.
    fn shortcut(app: &mut App) {
        let _ = app.update(press(
            Key::Character("K".into()),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
            None,
        ));
    }

    fn wait_until(what: &str, test: impl Fn() -> bool) {
        // Generous: a loaded machine or a stalled virtual machine is slow, never wrong.
        let end = Instant::now() + Duration::from_secs(60);
        while !test() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_for_line(app: &App, test: impl Fn(&str) -> bool) {
        wait_until("a line on the screen", || {
            app.focused()
                .session
                .visible_text()
                .lines()
                .any(|line| test(line.trim_end()))
        });
    }

    /// Runs `command` and waits for its password prompt (with echo off when `silent`).
    fn ask(app: &mut App, command: &str, silent: bool) {
        type_text(app, command);
        enter(app);
        // At the cursor: the prompt of an earlier `ask` may still be on the screen.
        wait_until("the prompt at the cursor", || {
            app.focused()
                .session
                .editor_look()
                .is_some_and(|look| look.cursor_row.starts_with("Password:"))
        });
        if silent {
            wait_until("echo off", || app.focused().session.echo_hidden());
        }
    }

    /// A look at the focused pane (as after its output), with the keyring's answer.
    fn look(app: &mut App, store: &FakeStore) {
        let _ = app.password_look(app.focused().id);
        answer(app, store);
    }

    /// The keyring's answer to a search that is under way.
    fn answer(app: &mut App, store: &FakeStore) {
        if let Some(offer) = app
            .passwords
            .offer
            .as_ref()
            .filter(|offer| offer.phase == Phase::Looking)
        {
            let message = look_up(offer.serial, store, &offer.target);
            let _ = app.update(message);
        }
    }

    fn choices(app: &App) -> Vec<Choice> {
        match app.passwords.offer.as_ref().map(|offer| &offer.phase) {
            Some(Phase::Found(choices)) => choices.clone(),
            other => panic!("no entries offered: {other:?}"),
        }
    }

    /// The keyring hands over the secret of `choice` for an insert under way.
    fn hand_over(app: &mut App, store: &FakeStore, choice: &Choice, send: bool) {
        let serial = app.passwords.offer.as_ref().expect("an offer").serial;
        let _ = app.update(read_secret(serial, send, store, &choice.id));
    }

    fn phase(app: &App) -> Option<Phase> {
        app.passwords
            .offer
            .as_ref()
            .map(|offer| offer.phase.clone())
    }

    #[test]
    fn only_a_prompt_that_hides_the_input_gets_an_offer_and_nothing_is_typed_unasked() {
        let dir = crate::test_dir::TempDir::sub("password-offer");
        let (mut app, store) = app_with_entry(&dir);
        // The prompt shows what is typed: no offer, and the shortcut stays with the program.
        ask(
            &mut app,
            "printf 'Pass''word: '; read pw; echo done-$((1+1))",
            false,
        );
        look(&mut app, &store);
        assert_eq!(phase(&app), None);
        assert!(!app.password_shortcut_applies());
        type_text(&mut app, "x");
        enter(&mut app);
        wait_for_line(&app, |line| line == "done-2");
        // The same prompt with echo off: the entry is offered by its label.
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered = choices(&app);
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].label, "This machine (test)");
        assert!(app.password_shortcut_applies());
        let (text, labels) = app
            .password_texts(app.passwords.offer.as_ref().unwrap())
            .unwrap();
        assert!(text.contains("Ctrl+Shift+Alt+K"), "{text}");
        assert!(labels.is_empty(), "one entry: no list");
        // Looking again changes nothing, and nothing was read or typed.
        look(&mut app, &store);
        assert!(matches!(phase(&app), Some(Phase::Found(_))));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(store.secrets_read.load(Ordering::SeqCst), 0);
        // The shortcut reads the secret and types it without Enter.
        shortcut(&mut app);
        assert_eq!(phase(&app), Some(Phase::Busy));
        hand_over(&mut app, &store, &offered[0], false);
        assert_eq!(phase(&app), Some(Phase::Inserted(false)));
        assert_eq!(store.secrets_read.load(Ordering::SeqCst), 1);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!app.focused().session.visible_text().contains(&hex(SECRET)));
        // Enter is the user's.
        enter(&mut app);
        wait_for_line(&app, |line| line == hex(SECRET));
        // The prompt is gone, and so is the offer.
        look(&mut app, &store);
        assert_eq!(phase(&app), None);
    }

    #[test]
    fn vault_entries_come_first_only_while_the_vault_is_unlocked() {
        use crate::modules::secrets::vault::{
            Approval, NewEntry, SecondFactor, SecretName, SecretValue, Vault,
        };
        let dir = crate::test_dir::TempDir::sub("password-vault");
        let (mut app, store) = app_with_entry(&dir);
        let host = hostname().expect("a host name");
        let path = dir.join("vault");
        let vault = Vault::create(
            &path,
            &SecretValue::new(b"correct horse battery"),
            SecondFactor::None,
        )
        .unwrap();
        app.secrets = crate::modules::secrets::vault::Secrets::new(Some(path));
        app.secrets.opened(vault);
        let entry = |used_in: Vec<String>| NewEntry {
            value: SecretValue::new(b"Vault-Pa55-q"),
            user: None,
            note: String::new(),
            // The level is for scripts: the filler offers it all the same.
            approval: Approval::Blocked,
            used_in,
        };
        let vault = app.secrets.vault_mut().unwrap();
        vault
            .put(SecretName::new("box").unwrap(), entry(vec![host.clone()]))
            .unwrap();
        vault
            .put(
                SecretName::new("other").unwrap(),
                entry(vec!["root@elsewhere.example.com".into()]),
            )
            .unwrap();
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered = choices(&app);
        let ids: Vec<&str> = offered.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids[0], "vault:box");
        assert_eq!(offered[0].label, "Vault: box");
        assert_eq!(offered[1].label, "This machine (test)");
        assert_eq!(offered.len(), 2, "{ids:?}");
        // Inserting the vault's entry reads nothing from the keyring.
        let _ = app.update(Message::Password(Msg::Insert(true)));
        assert_eq!(phase(&app), Some(Phase::Inserted(true)));
        assert_eq!(store.secrets_read.load(Ordering::SeqCst), 0);
        wait_for_line(&app, |line| line == hex("Vault-Pa55-q"));
        // Locked: only the keyring's entry.
        app.secrets.lock();
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered = choices(&app);
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].label, "This machine (test)");
        // A vault locked after the offer types nothing.
        let mut unlocked = crate::modules::secrets::vault::Secrets::new(Some(dir.join("vault")));
        unlocked.opened(
            Vault::unlock(
                &dir.join("vault"),
                &SecretValue::new(b"correct horse battery"),
                &crate::modules::secrets::vault::NoFido,
            )
            .unwrap(),
        );
        app.secrets = unlocked;
        // The answer ends the prompt of the offer above (made while the vault was locked): wait
        // until the command is through, else the next `ask` can find that prompt still on the
        // screen (echo is off until the shell goes on), `look` sees the same prompt and keeps
        // its offer, made without the vault. Only a slow shell shows it.
        type_text(&mut app, "x");
        enter(&mut app);
        wait_for_line(&app, |line| line == hex("x"));
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        assert_eq!(choices(&app)[0].id, "vault:box");
        app.secrets.lock();
        let _ = app.update(Message::Password(Msg::Insert(false)));
        assert_eq!(
            phase(&app),
            Some(Phase::Failed("The vault is locked.".into()))
        );
    }

    /// The vault of the tests with one entry for this machine, unlocked in `app`.
    fn open_vault_with_entry(app: &mut App, dir: &Path) {
        use crate::modules::secrets::vault::{
            Approval, NewEntry, SecondFactor, SecretName, SecretValue, Vault,
        };
        let path = dir.join("vault");
        let vault = Vault::create(
            &path,
            &SecretValue::new(b"correct horse battery"),
            SecondFactor::None,
        )
        .unwrap();
        app.secrets = crate::modules::secrets::vault::Secrets::new(Some(path));
        app.secrets.opened(vault);
        let host = hostname().expect("a host name");
        app.secrets
            .vault_mut()
            .unwrap()
            .put(
                SecretName::new("box").unwrap(),
                NewEntry {
                    value: SecretValue::new(b"Vault-Pa55-q"),
                    user: None,
                    note: String::new(),
                    approval: Approval::Blocked,
                    used_in: vec![host],
                },
            )
            .unwrap();
    }

    fn offered_ids(app: &App) -> Vec<String> {
        match phase(app) {
            Some(Phase::Found(choices)) => choices.into_iter().map(|c| c.id).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_vault_lock_takes_its_entries_off_an_offer_that_is_shown_and_an_unlock_brings_them() {
        let dir = crate::test_dir::TempDir::sub("password-relock");
        let (mut app, store) = app_with_entry(&dir);
        open_vault_with_entry(&mut app, &dir);
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        assert_eq!(offered_ids(&app)[0], "vault:box");
        assert!(app
            .password_texts(app.passwords.offer.as_ref().unwrap())
            .is_some());
        // The vault locks (the idle time, the screen lock, the button): with the next message
        // the entry and its name are off the bar, though the prompt is the same.
        assert!(app.secrets.lock());
        let _ = app.update(Message::SecretsTick);
        answer(&mut app, &store);
        let shown = |app: &App| {
            let offer = app.passwords.offer.as_ref().unwrap();
            let (text, labels) = app.password_texts(offer).unwrap_or_default();
            format!("{text} {labels:?} {:?} {:?}", offer.vault, offer.phase)
        };
        assert_eq!(offered_ids(&app).len(), 1, "{}", shown(&app));
        assert!(!offered_ids(&app)[0].starts_with("vault:"));
        assert!(!shown(&app).contains("box"), "{}", shown(&app));
        // A read of the vault's entry is refused as well (a stale click, a late message).
        assert_eq!(
            app.password_from_vault("box").err().as_deref(),
            Some("The vault is locked.")
        );
        // Unlocked again while the prompt waits: the entry comes back, no new output needed.
        std::fs::create_dir_all(dir.join("again")).unwrap();
        open_vault_with_entry(&mut app, &dir.join("again"));
        let _ = app.update(Message::SecretsTick);
        answer(&mut app, &store);
        assert_eq!(offered_ids(&app)[0], "vault:box", "{}", shown(&app));
    }

    #[test]
    fn a_locked_vault_gets_no_offer_of_its_entries_at_all() {
        let dir = crate::test_dir::TempDir::sub("password-locked");
        let (mut app, store) = app_with_entry(&dir);
        open_vault_with_entry(&mut app, &dir);
        assert!(app.secrets.lock());
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let ids = offered_ids(&app);
        assert_eq!(ids.len(), 1, "only the keyring's");
        assert!(!ids[0].starts_with("vault:") && !ids[0].starts_with("source:"));
        // Nothing of the vault in the bar, and the shortcut and a click cannot type its entry.
        assert!(app
            .password_vault_choices(&Target::Login {
                host: hostname().unwrap(),
                user: None
            })
            .is_empty());
        assert!(app.password_from_vault("box").is_err());
    }

    #[test]
    fn a_password_manager_that_locks_takes_its_entries_off_the_offer() {
        use crate::modules::secrets::sources::tests::{add_source, look_now, FakeProvider};
        use crate::modules::secrets::sources::SourceKind;
        let dir = crate::test_dir::TempDir::sub("password-source");
        let (mut app, store) = app_with_entry(&dir);
        open_vault_with_entry(&mut app, &dir);
        let host = hostname().expect("a host name");
        let provider = FakeProvider::new(
            "bitwarden",
            &[("r1", "shell", "root", &format!("ssh://{host}"))],
            true,
        );
        add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let ids = offered_ids(&app);
        assert!(ids.iter().any(|id| id.starts_with("source:bw:")), "{ids:?}");
        // The manager locks (the user's click on the page, `bw lock` elsewhere).
        *provider.unlocked.lock().unwrap() = false;
        look_now(&mut app, provider.as_ref(), None);
        answer(&mut app, &store);
        let ids = offered_ids(&app);
        assert!(!ids.iter().any(|id| id.starts_with("source:")), "{ids:?}");
        assert!(
            ids.iter().any(|id| id == "vault:box"),
            "the vault is still open"
        );
        // A stale click on its entry reads nothing.
        let task = app.secret_sources_fill(9, false, "source:bw:shell");
        drop(task);
        assert_eq!(provider.reads.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_secret_reaches_only_the_focused_pane_and_no_store() {
        let dir = crate::test_dir::TempDir::sub("password-stores");
        let (mut app, store) = app_with_entry(&dir);
        // Two panes in a broadcast, the first one focused; the evidence log of the first runs.
        app.split_focused(crate::pages::Axis::Vertical);
        let ids = crate::modules::broadcast::app::tab_pane_ids(app.tab());
        let (first, second) = (ids[0], ids[1]);
        let handle = app.w.locate(first).unwrap().1;
        app.set_focus(handle);
        let _ = app.start_ring(&ids, false);
        let _ = app.run_palette_command(crate::palette_entries::Command::Run(
            "case.evidence.toggle".to_owned(),
        ));
        assert!(app.focused().session.is_recording(), "{:?}", app.notices);
        let log = app.focused().recording.as_ref().unwrap().path.clone();
        // Typed while broadcasting: both panes run the program; only the focused one gets
        // the password.
        ask(&mut app, SILENT, true);
        let other = app.any_pane(second).unwrap();
        wait_until("the prompt in the other pane", || {
            other.session.visible_text().contains("Password:")
        });
        look(&mut app, &store);
        let offered = choices(&app);
        let _ = app.update(Message::Password(Msg::Insert(true)));
        hand_over(&mut app, &store, &offered[0], true);
        assert_eq!(phase(&app), Some(Phase::Inserted(true)));
        wait_for_line(&app, |line| line == hex(SECRET));
        let _ = app.run_palette_command(crate::palette_entries::Command::Run(
            "case.evidence.toggle".to_owned(),
        ));
        std::thread::sleep(Duration::from_millis(200));
        let other = app.any_pane(second).unwrap();
        assert!(!other.session.visible_text().contains(&hex(SECRET)));
        assert!(!String::from_utf8_lossy(&other.session.take_sent()).contains(SECRET));
        // Nowhere a copy of it: the input record of the panes, the line buffer, the screen, the
        // evidence log, the histories, the clipboard, the session.
        let pane = app.any_pane(first).unwrap();
        assert!(!String::from_utf8_lossy(&pane.session.take_sent()).contains(SECRET));
        assert!(!pane.line.line().contains(SECRET));
        assert!(!pane.session.visible_text().contains(SECRET));
        let evidence = std::fs::read_to_string(&log).unwrap();
        assert!(evidence.contains("Password:"), "{evidence}");
        assert!(!evidence.contains(SECRET), "{evidence}");
        assert!(app
            .broadcast_history
            .entries()
            .all(|entry| !entry.command.contains(SECRET)));
        for (key, _) in app.editor_history.hosts() {
            assert!(app
                .editor_history
                .entries(&key)
                .all(|entry| !entry.command.contains(SECRET)));
        }
        assert!(app
            .present
            .copies
            .borrow()
            .iter()
            .all(|copy| !copy.contains(SECRET)));
        let session = dir.join("session.json");
        crate::session_state::save(&session, &app.snapshot()).unwrap();
        assert!(!std::fs::read_to_string(&session).unwrap().contains(SECRET));
        // The case file takes the pane's context and screen text only.
        let context = crate::modules::case::evidence_app::pane_context(app.focused());
        assert!(!format!("{context:?}").contains(SECRET));
    }

    #[test]
    fn what_the_filler_types_is_masked_afterwards_while_the_vault_is_open() {
        let dir = crate::test_dir::TempDir::sub("password-learn");
        let (mut app, store) = app_with_entry(&dir);
        // The vault is locked: the keyring's value is typed and not kept (nothing to bound it).
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered = choices(&app);
        let _ = app.update(Message::Password(Msg::Insert(false)));
        hand_over(&mut app, &store, &offered[0], false);
        assert!(crate::modules::secrets::vault::mask::finds(SECRET).is_empty());
        enter(&mut app);
        wait_for_line(&app, |line| line == hex(SECRET));
        // The vault is open: the value is known from the moment it is typed, until the lock.
        open_vault_with_entry(&mut app, &dir);
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered: Vec<Choice> = choices(&app)
            .into_iter()
            .filter(|choice| !choice.id.starts_with("vault:"))
            .collect();
        hand_over(&mut app, &store, &offered[0], false);
        assert_eq!(
            crate::modules::secrets::vault::mask::finds(&format!("x {SECRET}")),
            vec![2..14]
        );
        assert!(app.secrets.lock());
        assert!(crate::modules::secrets::vault::mask::finds(SECRET).is_empty());
    }

    #[test]
    fn nothing_found_is_said_only_when_asked_and_not_searched_again() {
        let dir = crate::test_dir::TempDir::sub("password-none");
        let (mut app, _) = app_with_entry(&dir);
        let empty = Arc::new(FakeStore::default());
        app.passwords.set_store(empty.clone());
        ask(&mut app, SILENT, true);
        look(&mut app, &empty);
        assert_eq!(phase(&app), Some(Phase::Dismissed));
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        let serial = app.passwords.offer.as_ref().unwrap().serial;
        look(&mut app, &empty);
        assert_eq!(app.passwords.offer.as_ref().unwrap().serial, serial);
        shortcut(&mut app);
        answer(&mut app, &empty);
        assert!(
            app.notices.iter().any(|n| n.contains("No saved password")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn an_insert_after_the_prompt_went_away_types_nothing() {
        let dir = crate::test_dir::TempDir::sub("password-late");
        let (mut app, store) = app_with_entry(&dir);
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered = choices(&app);
        let _ = app.update(Message::Password(Msg::Insert(false)));
        // The user typed the password before the keyring answered.
        type_text(&mut app, "late");
        enter(&mut app);
        wait_for_line(&app, |line| line == hex("late"));
        hand_over(&mut app, &store, &offered[0], false);
        assert_eq!(phase(&app), None);
        assert!(
            app.notices.iter().any(|n| n.contains("not inserted")),
            "{:?}",
            app.notices
        );
        std::thread::sleep(Duration::from_millis(200));
        assert!(!app.focused().session.visible_text().contains(&hex(SECRET)));
    }

    #[test]
    fn a_telnet_server_cannot_pass_its_prompt_off_as_one_of_this_machine() {
        let dir = crate::test_dir::TempDir::sub("password-telnet");
        let (mut app, store) = app_with_entry(&dir);
        store.add(
            "Bank",
            &[("patina-host", "bank"), ("patina-user", "root")],
            "other-secret",
        );
        // telnet turns echo off and keeps line editing on when its server asks for it (WILL
        // ECHO without SGA): the terminal modes then look like those of a local sudo.
        const CLAIM: &str =
            "stty -echo; printf 'Password for root''@bank: '; read pw; stty echo; echo; echo answered";
        let claim = |app: &mut App, command: &str| {
            type_text(app, command);
            enter(app);
            wait_for_line(app, |line| line.starts_with("Password for root@bank:"));
            wait_until("echo off", || app.focused().session.echo_hidden());
        };
        let answer_it = |app: &mut App| {
            type_text(app, "x");
            enter(app);
            wait_for_line(app, |line| line == "answered");
            type_text(app, "clear");
            enter(app);
            wait_until("cleared", || {
                !app.focused().session.visible_text().contains("answered")
            });
        };
        // A program of this machine that asks so is trusted with the host it names.
        claim(&mut app, CLAIM);
        look(&mut app, &store);
        assert_eq!(choices(&app)[0].label, "Bank");
        answer_it(&mut app);
        look(&mut app, &store);
        // A pane Patina opened as a telnet connection: the prompt is the server's.
        app.focused_mut().launch = Some(crate::connection::Launch {
            host: "sw01".to_owned(),
            user: None,
            connect: crate::hosts::Connect::Telnet(23),
        });
        claim(&mut app, CLAIM);
        look(&mut app, &store);
        assert_eq!(
            phase(&app),
            None,
            "no offer for the host a telnet server names"
        );
        answer_it(&mut app);
        // telnet started in a shell (a renamed bash stands in for it).
        app.focused_mut().launch = None;
        let bash = crate::envpath::find_in_path("bash", std::env::var_os("PATH").as_deref())
            .expect("bash");
        let fake = dir.join("telnet");
        std::fs::copy(bash, &fake).unwrap();
        claim(
            &mut app,
            &format!("\"{}\" --norc -c \"{CLAIM}\"", fake.display()),
        );
        look(&mut app, &store);
        assert_eq!(phase(&app), None, "no offer inside a telnet run in a shell");
        answer_it(&mut app);
        // Also under another name of its package (Debian's `inetutils-telnet`).
        let fake = dir.join("inetutils-telnet");
        std::fs::copy(dir.join("telnet"), &fake).unwrap();
        claim(
            &mut app,
            &format!("\"{}\" --norc -c \"{CLAIM}\"", fake.display()),
        );
        look(&mut app, &store);
        assert_eq!(phase(&app), None, "no offer inside inetutils-telnet");
        answer_it(&mut app);
        assert_eq!(store.secrets_read.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_locked_keyring_is_unlocked_on_request_and_a_bad_entry_is_refused() {
        let dir = crate::test_dir::TempDir::sub("password-locked");
        let (mut app, store) = app_with_entry(&dir);
        let host = hostname().unwrap();
        store.add("Two lines", &[("patina-host", &host)], "pw\nrm -rf ~");
        store.lock_all(true);
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        assert!(matches!(phase(&app), Some(Phase::Locked(ids)) if ids.len() == 2));
        shortcut(&mut app);
        assert_eq!(phase(&app), Some(Phase::Busy));
        let serial = app.passwords.offer.as_ref().unwrap().serial;
        let _ = app.update(Message::Password(Msg::Unlocked(serial, store.unlock(&[]))));
        answer(&mut app, &store);
        let offered = choices(&app);
        assert_eq!(offered.len(), 2);
        // Several entries: listed, the second chosen; it holds a line break and is refused.
        let (_, labels) = app
            .password_texts(app.passwords.offer.as_ref().unwrap())
            .unwrap();
        assert_eq!(labels, ["This machine (test)", "Two lines"]);
        let _ = app.update(Message::Password(Msg::Pick(1)));
        shortcut(&mut app);
        hand_over(&mut app, &store, &offered[1], false);
        assert!(
            matches!(phase(&app), Some(Phase::Failed(ref m)) if m.contains("control characters")),
            "{:?}",
            phase(&app)
        );
        std::thread::sleep(Duration::from_millis(200));
        assert!(!app.focused().session.visible_text().contains(&hex("pw")));
    }

    #[test]
    fn presentation_mode_names_neither_host_user_nor_labels() {
        let mut app = crate::test_env::app();
        let offer = Offer {
            pane: app.focused().id,
            serial: 1,
            spot: Spot {
                row: "root@db01's password:".into(),
                line: 0,
            },
            target: Target::Login {
                host: "db01".into(),
                user: Some("root".into()),
            },
            phase: Phase::Found(vec![
                Choice {
                    id: "1".into(),
                    label: "db01 root (prod)".into(),
                },
                Choice {
                    id: "2".into(),
                    label: "KeePassXC db01".into(),
                },
            ]),
            selected: 0,
            vault: Vec::new(),
            asked: false,
            stamp: Stamp::default(),
        };
        let (text, labels) = app.password_texts(&offer).unwrap();
        assert!(text.contains("root@db01"), "{text}");
        assert_eq!(labels, ["db01 root (prod)", "KeePassXC db01"]);
        let _ = app.present_toggle();
        assert!(app.present_masker().is_some());
        let (text, labels) = app.password_texts(&offer).unwrap();
        assert!(!text.contains("db01") && !text.contains("root"), "{text}");
        assert_eq!(labels, ["Entry 1", "Entry 2"]);
        let locked = Offer {
            phase: Phase::Locked(vec!["1".into()]),
            ..offer.clone()
        };
        let (text, _) = app.password_texts(&locked).unwrap();
        assert!(!text.contains("db01"), "{text}");
        // An unasked search shows nothing; a dismissed offer neither.
        let looking = Offer {
            phase: Phase::Looking,
            ..offer.clone()
        };
        assert_eq!(app.password_texts(&looking), None);
        let dismissed = Offer {
            phase: Phase::Dismissed,
            ..offer
        };
        assert_eq!(app.password_texts(&dismissed), None);
    }
    #[test]
    fn switching_the_module_off_takes_the_offer_the_shortcut_and_the_answers_away() {
        let dir = crate::test_dir::TempDir::sub("password-module-off");
        let (mut app, store) = app_with_entry(&dir);
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        let offered = choices(&app);
        let serial = app.passwords.offer.as_ref().unwrap().serial;
        assert!(app.password_shortcut_applies());
        assert!(app
            .keymap
            .registry()
            .get(&patina_ids::CommandId("filler.insert".to_owned()))
            .is_some());

        let _ = app.switch_module("filler", false);
        assert!(app.passwords.offer.is_none());
        assert!(!app.password_shortcut_applies());
        // The key reaches the program; an answer of the keyring that was on its way types nothing.
        shortcut(&mut app);
        assert_eq!(phase(&app), None);
        let _ = app.update(read_secret(serial, true, store.as_ref(), &offered[0].id));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!app.focused().session.visible_text().contains(&hex(SECRET)));
        // A prompt is not looked at any more.
        let _ = app.password_look(app.focused().id);
        assert_eq!(phase(&app), None);
        assert!(!app.modules.is_enabled("filler") && app.modules.is_enabled("secrets"));

        // On again: the offer comes back.
        let _ = app.switch_module("filler", true);
        look(&mut app, &store);
        assert_eq!(choices(&app).len(), 1);
        let _ = app.switch_module("filler", false);
    }

    #[test]
    fn the_filler_goes_off_with_secrets_and_cannot_come_on_without_it() {
        let dir = crate::test_dir::TempDir::sub("password-needs-secrets");
        let (mut app, store) = app_with_entry(&dir);
        ask(&mut app, SILENT, true);
        look(&mut app, &store);
        assert!(app.passwords.offer.is_some());
        let _ = app.switch_module("secrets", false);
        assert!(!app.modules.is_enabled("filler"));
        assert!(app.passwords.offer.is_none());
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Secrets is off, and so are: Password filler.")
        );
        let _ = app.switch_module("filler", true);
        assert!(!app.modules.is_enabled("filler"), "needs secrets first");
        let _ = app.switch_module("secrets", true);
        let _ = app.switch_module("filler", true);
        assert!(app.modules.is_enabled("filler"));
    }
    #[test]
    fn a_start_with_secrets_off_has_the_filler_off_too() {
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join("modules.toml");
        std::fs::write(&path, "version = 1\n\n[modules]\n\"secrets\" = false\n").unwrap();
        let modules = crate::modules::ModulesApp::open(Some(path));
        assert!(!modules.is_enabled("secrets"));
        assert!(!modules.is_enabled("filler"));
        assert!(modules.is_enabled("case") && modules.is_enabled("checks"));
    }
}
