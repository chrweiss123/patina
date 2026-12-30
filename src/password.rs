// SPDX-License-Identifier: GPL-3.0-or-later
//! The password filler without the app (see `password_app.rs`): which prompt asks for which
//! password, how the system keyring is searched for it, and the secret itself.
//!
//! # Which prompt
//! A prompt counts only when its row passes `broadcast_history::asks_secret` (bounded, ends
//! with `:` and names a password, passphrase, PIN …). [`parse`] then reads who asks from the
//! fixed shapes of `sudo`, `doas`, `su`, ssh and ssh-add: `[sudo] password for chris:`,
//! `doas (chris@web01) password:`, `chris@db01's password:`, `(chris@db01) Password:`,
//! `Password for chris@db01:`, `Enter passphrase for key '/home/chris/.ssh/id_ed25519':`.
//!
//! # Which password
//! [`target`] decides the host and user to look for, and trusts text only as far as it can:
//! * A program on this machine reads the line without echo (`Session::echo_hidden`): the row
//!   was written by a local `sudo`, `su` or `ssh`, so the host and user it names count. A row
//!   without a host means the host of the pane's connection, else this machine.
//! * A prompt on the far side of ssh (the local terminal modes cannot tell, see
//!   `Session::echo_hidden`) or of telnet (whose server can switch the local echo off, see
//!   `password_app::runs_telnet`): the remote host wrote the row and could claim any name.
//!   Only the host the pane is connected to counts (as Patina started it, or the ssh command
//!   line in the foreground); a row naming another host gets no offer, and key passphrases
//!   (paths on the far side) get none either.
//!
//! The `user@host` of the prompt tracker (`userhost.rs`) is not used: any output can draw it.
//!
//! # The keyring
//! Searched by exact attributes ([`searches`]), in this order:
//! 1. Patina's own scheme: `patina-host` and `patina-user` (or `patina-key` with the path of an
//!    ssh key). `secret-tool store --label='root@db01' patina-host db01 patina-user root` adds
//!    one.
//! 2. The libsecret network password scheme (`server`, `user`) of GNOME's tools.
//! 3. KeePassXC's attributes: `UserName` with a `Title` or `URL` naming the host, or a `Title`
//!    that is the host.
//! 4. gnome-keyring's ssh key passphrases (`unique` = `ssh-store:<path>`).
//!
//! # The vault
//! While Patina's own vault (`secrets/`) is unlocked, its entries are offered too, before the
//! keyring's, for the same [`Target`] (so the trust rules above hold for them unchanged):
//! [`vault_choices`] takes an entry whose "where used" names the target's host (`host`,
//! `user@host`, `ssh://user@host:22`; the case of the host does not matter) and, when the
//! target names a user, whose user (from that reference, else the entry's user field) is that
//! user; a key's passphrase matches a reference that is exactly the key's path. The approval
//! level of an entry is for scripts; here the click or the shortcut is the user's own choice.
//! A locked vault offers nothing, and an entry is read only when it is inserted.
//!
//! Labels are shown, never secrets; reading labels never asks to unlock anything. A secret is
//! read only after a click or the shortcut, checked ([`checked`]: no control characters, so
//! a keyring entry can never press Enter or type a second line), written to the PTY and
//! overwritten.

use std::collections::HashMap;

use zeroize::Zeroize;

use crate::hosts::{validate_host, validate_user};
use crate::modules::broadcast::history as broadcast_history;
use crate::plugin::secret::SecretError;

/// Most entries an offer lists.
pub const MAX_CHOICES: usize = 5;
/// Longest secret that is written (a canonical terminal line holds 4095 bytes).
pub const MAX_SECRET: usize = 1024;
/// Longest key path read from a prompt.
const MAX_KEY_PATH: usize = 1024;

/// What kind of program asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sudo,
    Doas,
    /// ssh's login prompt (`user@host's password:`, `(user@host) Password:`).
    Ssh,
    /// The passphrase of an ssh key.
    Passphrase,
    /// Anything else that asks for a password (`su`'s `Password:`).
    Other,
}

/// A password prompt as its text tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub kind: Kind,
    pub user: Option<String>,
    pub host: Option<String>,
    /// The key file of a passphrase prompt.
    pub key: Option<String>,
}

/// What the keyring is searched for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Login { host: String, user: Option<String> },
    Key(String),
}

impl Target {
    /// `user@host`, `host` or the key's file name, for the offer.
    pub fn who(&self) -> String {
        match self {
            Target::Login {
                host,
                user: Some(user),
            } => format!("{user}@{host}"),
            Target::Login { host, user: None } => host.clone(),
            Target::Key(path) => path.rsplit('/').next().unwrap_or(path).to_owned(),
        }
    }
}

/// The pane a prompt is in, as far as Patina itself knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pane {
    /// A program on this machine reads without echo (`Session::echo_hidden`).
    pub local: bool,
    /// The host (and user) of the pane's ssh connection: the one Patina started, else the ssh
    /// command line in the foreground.
    pub connection: Option<(String, Option<String>)>,
    /// This machine's name (used when nothing else names the host of a local prompt).
    pub hostname: Option<String>,
}

/// The prompt in `row` (the cursor's row up to the cursor), if it asks for a password.
pub fn parse(row: &str) -> Option<Prompt> {
    if !broadcast_history::asks_secret(row) {
        return None;
    }
    let row = row.trim();
    let body = row.strip_suffix(':').unwrap_or(row).trim_end();
    // ASCII only: the offsets found in `lower` cut `body`, so both must have the same bytes.
    let lower = body.to_ascii_lowercase();
    let plain = |kind| Prompt {
        kind,
        user: None,
        host: None,
        key: None,
    };
    let with = |kind, user: Option<&str>, host: Option<&str>| {
        let user = user.filter(|u| validate_user(u)).map(str::to_owned);
        let host = host.filter(|h| validate_host(h)).map(str::to_owned);
        Prompt {
            kind,
            user,
            host,
            key: None,
        }
    };
    // `[sudo] password for chris` (also translated: the user is the last word).
    if lower.starts_with("[sudo]") {
        return Some(with(Kind::Sudo, body.rsplit(' ').next(), None));
    }
    // `doas (chris@web01) password`
    if let Some(rest) = lower.strip_prefix("doas (").and(body.get("doas (".len()..)) {
        let inner = rest.split_once(')').map(|(inner, _)| inner);
        let (user, host) = split_at(inner);
        return Some(with(Kind::Doas, user, host));
    }
    // `(chris@db01) Password` (OpenSSH's keyboard-interactive)
    if let Some(rest) = body.strip_prefix('(') {
        if let Some((inner, _)) = rest.split_once(')') {
            let (user, host) = split_at(Some(inner));
            if host.is_some() {
                return Some(with(Kind::Ssh, user, host));
            }
        }
    }
    // `chris@db01's password`
    if let Some(name) = body.strip_suffix("'s password") {
        let (user, host) = split_at(Some(name));
        return Some(with(Kind::Ssh, user, host));
    }
    // `Enter passphrase for key '/path'`, `Enter passphrase for /path` (ssh-add)
    if let Some(at) = lower.find("passphrase for ") {
        let rest = &body[at + "passphrase for ".len()..];
        let rest = rest.strip_prefix("key ").unwrap_or(rest);
        let path = rest.trim_matches(|c| c == '\'' || c == '"');
        if path.starts_with('/') && path.len() <= MAX_KEY_PATH && !path.contains(char::is_control) {
            return Some(Prompt {
                key: Some(path.to_owned()),
                ..plain(Kind::Passphrase)
            });
        }
        return Some(plain(Kind::Passphrase));
    }
    // `Password for chris@db01`
    if let Some(at) = lower.find(" for ") {
        let (user, host) = split_at(Some(&body[at + " for ".len()..]));
        if host.is_some() {
            return Some(with(Kind::Other, user, host));
        }
    }
    Some(plain(Kind::Other))
}

/// `user@host` split at its last `@`; a name without `@` is the host.
fn split_at(text: Option<&str>) -> (Option<&str>, Option<&str>) {
    match text.map(str::trim) {
        Some(text) => match text.rsplit_once('@') {
            Some((user, host)) => (Some(user), Some(host)),
            None => (None, Some(text)),
        },
        None => (None, None),
    }
}

/// What to look for in the keyring for `prompt` in `pane` (see the module notes); `None`: no
/// offer.
pub fn target(prompt: &Prompt, pane: &Pane) -> Option<Target> {
    let connection = pane
        .connection
        .as_ref()
        .filter(|(host, _)| validate_host(host));
    if prompt.kind == Kind::Passphrase {
        return prompt.key.clone().filter(|_| pane.local).map(Target::Key);
    }
    if !pane.local {
        // The far side of ssh: only the connection's host, whatever the row claims.
        let (host, user) = connection?;
        if prompt.host.as_ref().is_some_and(|named| named != host) {
            return None;
        }
        let user = prompt.user.clone().or_else(|| {
            // ssh's own prompt names the login; `su` and others ask for someone else.
            (prompt.kind == Kind::Ssh).then(|| user.clone()).flatten()
        });
        return Some(Target::Login {
            host: host.clone(),
            user,
        });
    }
    if let Some(host) = &prompt.host {
        return Some(Target::Login {
            host: host.clone(),
            user: prompt.user.clone(),
        });
    }
    // A local prompt without a host: the connection's host (ssh asking for the login), else
    // this machine (sudo, su).
    match connection {
        Some((host, user)) if matches!(prompt.kind, Kind::Ssh | Kind::Other) => {
            let user = prompt
                .user
                .clone()
                .or_else(|| (prompt.kind == Kind::Ssh).then(|| user.clone()).flatten());
            Some(Target::Login {
                host: host.clone(),
                user,
            })
        }
        _ => {
            let host = pane.hostname.clone().filter(|h| validate_host(h))?;
            Some(Target::Login {
                host,
                user: prompt.user.clone(),
            })
        }
    }
}

/// One search: attributes that must all match exactly, and whether an item found must also
/// name the host in its `Title` or `URL` (KeePassXC's `UserName` search).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    pub attributes: Vec<(&'static str, String)>,
    pub host_in_title: Option<String>,
}

/// The searches for `target`, in the order of the module notes.
pub fn searches(target: &Target) -> Vec<Search> {
    let exact = |attributes: Vec<(&'static str, String)>| Search {
        attributes,
        host_in_title: None,
    };
    match target {
        Target::Key(path) => vec![
            exact(vec![("patina-key", path.clone())]),
            exact(vec![("unique", format!("ssh-store:{path}"))]),
        ],
        Target::Login { host, user } => {
            let mut list = Vec::new();
            match user {
                Some(user) => {
                    list.push(exact(vec![
                        ("patina-host", host.clone()),
                        ("patina-user", user.clone()),
                    ]));
                    list.push(exact(vec![
                        ("server", host.clone()),
                        ("user", user.clone()),
                    ]));
                    list.push(Search {
                        attributes: vec![("UserName", user.clone())],
                        host_in_title: Some(host.clone()),
                    });
                }
                None => {
                    list.push(exact(vec![("patina-host", host.clone())]));
                    list.push(exact(vec![("server", host.clone())]));
                    list.push(exact(vec![("Title", host.clone())]));
                }
            }
            list
        }
    }
}

/// Whether an item's `Title` or `URL` attribute names `host` (case does not matter; a URL's
/// scheme, user, port and path are left out).
pub fn names_host(attributes: &HashMap<String, String>, host: &str) -> bool {
    let title = attributes
        .get("Title")
        .is_some_and(|title| title.trim().eq_ignore_ascii_case(host));
    let url = attributes.get("URL").is_some_and(|url| {
        let rest = url.trim().split_once("://").map_or(url.trim(), |(_, r)| r);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
        let name = match authority.strip_prefix('[') {
            Some(v6) => v6.split(']').next().unwrap_or(""),
            None => authority.split(':').next().unwrap_or(""),
        };
        name.eq_ignore_ascii_case(host)
    });
    title || url
}

/// An item of the keyring as a search returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Its object path (or the fake store's number).
    pub id: String,
    /// Empty for a locked item (its label is not read).
    pub label: String,
    pub attributes: HashMap<String, String>,
    pub locked: bool,
}

/// An entry the offer may list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// What the searches found: unlocked entries (at most [`MAX_CHOICES`]) and the locked ones
/// that may match.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub choices: Vec<Choice>,
    pub locked: Vec<String>,
}

/// Where passwords are kept: the Secret Service (`password_keyring.rs`); tests use
/// [`FakeStore`]. Called on background threads only.
pub trait PasswordStore: Send + Sync {
    /// The items with all of `attributes`. Never asks the user to unlock anything.
    fn search(&self, attributes: &[(&str, &str)]) -> Result<Vec<Item>, SecretError>;
    /// The secret of the item `id` (an unlocked one; reading may make the keyring ask whether
    /// Patina may: called on a user action only).
    fn secret(&self, id: &str) -> Result<Secret, SecretError>;
    /// Asks the user to unlock the items `ids` (a user action).
    fn unlock(&self, ids: &[String]) -> Result<(), SecretError>;
}

/// Runs the [`searches`] for `target` and merges what they found.
pub fn find(store: &dyn PasswordStore, target: &Target) -> Result<Found, SecretError> {
    let mut found = Found::default();
    for search in searches(target) {
        let attributes: Vec<(&str, &str)> = search
            .attributes
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        for item in store.search(&attributes)? {
            let known =
                found.choices.iter().any(|c| c.id == item.id) || found.locked.contains(&item.id);
            if known {
                continue;
            }
            if item.locked {
                // A locked item's attributes cannot be checked against the host.
                if search.host_in_title.is_none() {
                    found.locked.push(item.id);
                }
                continue;
            }
            if let Some(host) = &search.host_in_title {
                if !names_host(&item.attributes, host) {
                    continue;
                }
            }
            if found.choices.len() < MAX_CHOICES {
                let label = crate::cleantext::name(&item.label, 80).unwrap_or_else(|| "…".into());
                found.choices.push(Choice { id: item.id, label });
            }
        }
    }
    Ok(found)
}

/// The id prefix of a vault entry among the choices (keyring ids are object paths).
pub const VAULT_ID: &str = "vault:";

/// An entry of the unlocked vault as the filler sees it: never its value.
#[derive(Clone, Copy, Debug)]
pub struct VaultEntry<'a> {
    pub name: &'a str,
    pub user: Option<&'a str>,
    pub used_in: &'a [String],
}

/// The host (and user) a "where used" reference names: `user@host`, `ssh://user@host:22/…`,
/// `[2001:db8::1]`, `host`. A phrase ("backup job") or an invalid name names none.
pub fn reference_target(reference: &str) -> Option<(Option<&str>, &str)> {
    let rest = reference.trim();
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return None;
    }
    let rest = rest.split_once("://").map_or(rest, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (user, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => match host.rsplit_once(':') {
            Some((name, port))
                if !name.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) =>
            {
                name
            }
            _ => host,
        },
    };
    let user = user.filter(|user| validate_user(user));
    validate_host(host).then_some((user, host))
}

/// The vault's entries for `target` (see the module notes), at most [`MAX_CHOICES`], by name.
pub fn vault_choices<'a>(
    target: &Target,
    entries: impl IntoIterator<Item = VaultEntry<'a>>,
) -> Vec<Choice> {
    let fits = |entry: &VaultEntry<'_>| match target {
        Target::Key(path) => entry.used_in.iter().any(|place| place.trim() == path),
        Target::Login { host, user } => entry.used_in.iter().any(|place| {
            let Some((named_user, named_host)) = reference_target(place) else {
                return false;
            };
            named_host.eq_ignore_ascii_case(host)
                && user
                    .as_deref()
                    .is_none_or(|wanted| named_user.or(entry.user.map(str::trim)) == Some(wanted))
        }),
    };
    entries
        .into_iter()
        .filter(fits)
        .take(MAX_CHOICES)
        .map(|entry| Choice {
            id: format!("{VAULT_ID}{}", entry.name),
            label: crate::i18n::fill(crate::i18n::tr("Vault: {name}"), &[("name", entry.name)]),
        })
        .collect()
}

/// Why a secret is not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Empty,
    TooLong,
    /// A control character (Enter, Ctrl+C, Ctrl+U …) would do more than type the password.
    Control,
}

/// The secret if it may be typed: 1 to [`MAX_SECRET`] bytes without control characters (C0,
/// DEL or C1).
pub fn checked(secret: Secret) -> Result<Secret, Refused> {
    let bytes = secret.expose();
    if bytes.is_empty() {
        Err(Refused::Empty)
    } else if bytes.len() > MAX_SECRET {
        Err(Refused::TooLong)
    } else if bytes.iter().any(|&b| b < 0x20 || b == 0x7f) || has_c1(bytes) {
        Err(Refused::Control)
    } else {
        Ok(secret)
    }
}

/// Whether `bytes` hold a C1 control (U+0080..U+009F, such as CSI): as a character of UTF-8
/// text, or as a single byte when the bytes are no UTF-8 (an 8-bit terminal reads them so).
fn has_c1(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.chars().any(|c| ('\u{80}'..='\u{9f}').contains(&c)),
        Err(_) => bytes.iter().any(|b| (0x80..=0x9f).contains(b)),
    }
}

/// A password read from the keyring. Its bytes are overwritten when it is dropped; its `Debug`
/// shows nothing; it has no `Clone`, `Display` or `Serialize`.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// Tests: a keyring in memory (`items`; `missing`: no keyring at all), counting what was read.
#[cfg(test)]
#[derive(Default)]
pub struct FakeStore {
    pub items: std::sync::Mutex<Vec<(Item, Vec<u8>)>>,
    pub missing: bool,
    pub secrets_read: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
impl FakeStore {
    /// An unlocked item `label` with `attributes` and `secret`.
    pub fn add(&self, label: &str, attributes: &[(&str, &str)], secret: &str) {
        let mut items = self.items.lock().unwrap();
        let id = format!("/item/{}", items.len());
        items.push((
            Item {
                id,
                label: label.to_owned(),
                attributes: attributes
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
                locked: false,
            },
            secret.as_bytes().to_vec(),
        ));
    }

    pub fn lock_all(&self, locked: bool) {
        for (item, _) in self.items.lock().unwrap().iter_mut() {
            item.locked = locked;
        }
    }
}

#[cfg(test)]
impl PasswordStore for FakeStore {
    fn search(&self, attributes: &[(&str, &str)]) -> Result<Vec<Item>, SecretError> {
        if self.missing {
            return Err(SecretError::Unavailable);
        }
        Ok(self
            .items
            .lock()
            .unwrap()
            .iter()
            .filter(|(item, _)| {
                attributes
                    .iter()
                    .all(|(k, v)| item.attributes.get(*k).is_some_and(|have| have == v))
            })
            .map(|(item, _)| {
                let mut item = item.clone();
                if item.locked {
                    item.label.clear();
                    item.attributes.clear();
                }
                item
            })
            .collect())
    }

    fn secret(&self, id: &str) -> Result<Secret, SecretError> {
        self.secrets_read
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let items = self.items.lock().unwrap();
        let (item, secret) = items
            .iter()
            .find(|(item, _)| item.id == id)
            .ok_or_else(|| SecretError::Failed("gone".into()))?;
        if item.locked {
            return Err(SecretError::Locked);
        }
        Ok(Secret::new(secret.clone()))
    }

    fn unlock(&self, _ids: &[String]) -> Result<(), SecretError> {
        self.lock_all(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(kind: Kind, user: Option<&str>, host: Option<&str>) -> Prompt {
        Prompt {
            kind,
            user: user.map(Into::into),
            host: host.map(Into::into),
            key: None,
        }
    }

    #[test]
    fn prompts_of_the_usual_programs_are_read() {
        let cases = [
            (
                "[sudo] password for chris:",
                prompt(Kind::Sudo, Some("chris"), None),
            ),
            (
                "[sudo] Passwort für chris: ",
                prompt(Kind::Sudo, Some("chris"), None),
            ),
            (
                "chris@db01's password:",
                prompt(Kind::Ssh, Some("chris"), Some("db01")),
            ),
            (
                "root@10.0.0.7's password: ",
                prompt(Kind::Ssh, Some("root"), Some("10.0.0.7")),
            ),
            (
                "(chris@db01) Password:",
                prompt(Kind::Ssh, Some("chris"), Some("db01")),
            ),
            (
                "doas (chris@web01) password:",
                prompt(Kind::Doas, Some("chris"), Some("web01")),
            ),
            (
                "Password for chris@db01:",
                prompt(Kind::Other, Some("chris"), Some("db01")),
            ),
            ("Password:", prompt(Kind::Other, None, None)),
            ("Passwort:", prompt(Kind::Other, None, None)),
            ("Enter PIN:", prompt(Kind::Other, None, None)),
        ];
        for (row, expected) in cases {
            assert_eq!(parse(row), Some(expected), "{row}");
        }
        assert_eq!(
            parse("Enter passphrase for key '/home/chris/.ssh/id_ed25519':"),
            Some(Prompt {
                kind: Kind::Passphrase,
                user: None,
                host: None,
                key: Some("/home/chris/.ssh/id_ed25519".into()),
            })
        );
        assert_eq!(
            parse("Enter passphrase for /home/chris/.ssh/id_rsa:").and_then(|p| p.key),
            Some("/home/chris/.ssh/id_rsa".into())
        );
        // Names that could not be connected to are dropped, not passed on.
        assert_eq!(
            parse("bad;rm -rf@db01's password:"),
            Some(prompt(Kind::Ssh, None, Some("db01")))
        );
        assert_eq!(
            parse("[sudo] password for $(id):"),
            Some(prompt(Kind::Sudo, None, None))
        );
    }

    #[test]
    fn letters_that_grow_when_lowercased_do_not_shift_the_cut() {
        // `İ` and `Ⱥ` take one byte more in lower case: any output may draw such a row.
        assert_eq!(
            parse("İ passphrase for äb:"),
            Some(prompt(Kind::Passphrase, None, None))
        );
        assert_eq!(
            parse("ȺȺȺ Password for chris@db01:"),
            Some(prompt(Kind::Other, Some("chris"), Some("db01")))
        );
        assert_eq!(
            parse("ȺȺȺȺȺȺȺȺ Password for ab:"),
            Some(prompt(Kind::Other, None, Some("ab")))
        );
    }

    #[test]
    fn other_rows_are_no_prompt() {
        for row in [
            "",
            "$ ",
            "chris@laptop:~$ ",
            "password",
            "Password: hunter2",
            "Your password expires in 3 days.",
            "pinned:",
            &format!("{}password:", "x".repeat(300)),
        ] {
            assert_eq!(parse(row), None, "{row}");
        }
    }

    fn local(hostname: &str) -> Pane {
        Pane {
            local: true,
            connection: None,
            hostname: Some(hostname.into()),
        }
    }

    fn login(host: &str, user: Option<&str>) -> Option<Target> {
        Some(Target::Login {
            host: host.into(),
            user: user.map(Into::into),
        })
    }

    #[test]
    fn a_local_prompt_names_its_host_or_this_machine() {
        let sudo = parse("[sudo] password for chris:").unwrap();
        assert_eq!(
            target(&sudo, &local("laptop")),
            login("laptop", Some("chris"))
        );
        let su = parse("Password:").unwrap();
        assert_eq!(target(&su, &local("laptop")), login("laptop", None));
        let ssh = parse("root@db01's password:").unwrap();
        assert_eq!(target(&ssh, &local("laptop")), login("db01", Some("root")));
        // ssh asking for the login without naming it: the connection's host and user.
        let pane = Pane {
            connection: Some(("db01".into(), Some("admin".into()))),
            ..local("laptop")
        };
        assert_eq!(target(&su, &pane), login("db01", None));
        let keyboard = Prompt {
            kind: Kind::Ssh,
            ..su.clone()
        };
        assert_eq!(target(&keyboard, &pane), login("db01", Some("admin")));
        // sudo in front of ssh is local.
        assert_eq!(target(&sudo, &pane), login("laptop", Some("chris")));
        // A key: only on this machine.
        let key = parse("Enter passphrase for key '/k':").unwrap();
        assert_eq!(
            target(&key, &local("laptop")),
            Some(Target::Key("/k".into()))
        );
        assert_eq!(target(&key, &Pane::default()), None);
        // No host known at all: nothing.
        assert_eq!(
            target(
                &su,
                &Pane {
                    local: true,
                    ..Pane::default()
                }
            ),
            None
        );
    }

    #[test]
    fn a_remote_prompt_only_gets_the_connections_host() {
        let pane = Pane {
            local: false,
            connection: Some(("db01".into(), Some("admin".into()))),
            hostname: Some("laptop".into()),
        };
        let sudo = parse("[sudo] password for chris:").unwrap();
        assert_eq!(target(&sudo, &pane), login("db01", Some("chris")));
        let su = parse("Password:").unwrap();
        assert_eq!(target(&su, &pane), login("db01", None));
        // The far side claims another host: no offer (it could ask for any password).
        let other = parse("root@bank's password:").unwrap();
        assert_eq!(target(&other, &pane), None);
        let same = parse("root@db01's password:").unwrap();
        assert_eq!(target(&same, &pane), login("db01", Some("root")));
        // Without a connection Patina knows, nothing; never this machine's passwords.
        let unknown = Pane {
            connection: None,
            ..pane.clone()
        };
        assert_eq!(target(&sudo, &unknown), None);
    }

    #[test]
    fn urls_and_titles_name_a_host() {
        let attrs = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        assert!(names_host(&attrs(&[("Title", "DB01")]), "db01"));
        assert!(names_host(
            &attrs(&[("URL", "ssh://root@db01:22/x")]),
            "db01"
        ));
        assert!(names_host(&attrs(&[("URL", "db01")]), "db01"));
        assert!(names_host(
            &attrs(&[("URL", "https://[fe80::1]:8/")]),
            "fe80::1"
        ));
        assert!(!names_host(
            &attrs(&[("URL", "https://db01.example/")]),
            "db01"
        ));
        assert!(!names_host(&attrs(&[("Title", "db011")]), "db01"));
        assert!(!names_host(&attrs(&[]), "db01"));
    }

    #[test]
    fn the_searches_merge_and_respect_the_host() {
        let store = FakeStore::default();
        store.add(
            "db01 root (Patina)",
            &[("patina-host", "db01"), ("patina-user", "root")],
            "a",
        );
        store.add("Network", &[("server", "db01"), ("user", "root")], "b");
        store.add(
            "KeePassXC",
            &[("UserName", "root"), ("URL", "ssh://db01")],
            "c",
        );
        store.add(
            "Other host",
            &[("UserName", "root"), ("Title", "web01")],
            "d",
        );
        store.add(
            "Other user",
            &[("patina-host", "db01"), ("patina-user", "chris")],
            "e",
        );
        let target = Target::Login {
            host: "db01".into(),
            user: Some("root".into()),
        };
        let found = find(&store, &target).unwrap();
        let labels: Vec<_> = found.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["db01 root (Patina)", "Network", "KeePassXC"]);
        assert!(found.locked.is_empty());
        // Without a user, every entry of the host.
        let host_only = Target::Login {
            host: "db01".into(),
            user: None,
        };
        assert_eq!(find(&store, &host_only).unwrap().choices.len(), 3);
        // Searching reads no secret.
        assert_eq!(
            store.secrets_read.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        // Locked: counted, not listed (the KeePassXC search cannot check them).
        store.lock_all(true);
        let found = find(&store, &target).unwrap();
        assert!(found.choices.is_empty());
        assert_eq!(found.locked.len(), 2);
        // At most MAX_CHOICES.
        let many = FakeStore::default();
        for n in 0..9 {
            many.add(&format!("n{n}"), &[("patina-host", "h")], "x");
        }
        let host = Target::Login {
            host: "h".into(),
            user: None,
        };
        assert_eq!(find(&many, &host).unwrap().choices.len(), MAX_CHOICES);
        let missing = FakeStore {
            missing: true,
            ..FakeStore::default()
        };
        assert_eq!(find(&missing, &host), Err(SecretError::Unavailable));
    }

    #[test]
    fn only_plain_secrets_are_typed() {
        assert!(checked(Secret::new(b"hunter2 x".to_vec())).is_ok());
        assert!(checked(Secret::new("Grüße€".as_bytes().to_vec())).is_ok());
        assert_eq!(checked(Secret::new(Vec::new())).err(), Some(Refused::Empty));
        for bad in [
            &b"pw\nrm -rf ~\n"[..],
            b"pw\r",
            b"\x03",
            b"pw\x15",
            b"pw\x7f",
            // C1 controls (U+0080..U+009F; U+009B is CSI), and as single bytes outside UTF-8.
            "pw\u{9b}31m".as_bytes(),
            "\u{85}".as_bytes(),
            b"pw\x9b",
        ] {
            assert_eq!(
                checked(Secret::new(bad.to_vec())).err(),
                Some(Refused::Control),
                "{bad:?}"
            );
        }
        assert_eq!(
            checked(Secret::new(vec![b'a'; MAX_SECRET + 1])).err(),
            Some(Refused::TooLong)
        );
        assert_eq!(
            format!("{:?}", Secret::new(b"hunter2".to_vec())),
            "Secret(***)"
        );
    }

    fn vault(
        name: &'static str,
        user: Option<&'static str>,
        used: &[&str],
    ) -> (String, Option<String>, Vec<String>) {
        (
            name.to_owned(),
            user.map(str::to_owned),
            used.iter().map(|s| (*s).to_owned()).collect(),
        )
    }

    fn offered(target: &Target, entries: &[(String, Option<String>, Vec<String>)]) -> Vec<String> {
        vault_choices(
            target,
            entries.iter().map(|(name, user, used_in)| VaultEntry {
                name,
                user: user.as_deref(),
                used_in,
            }),
        )
        .into_iter()
        .map(|choice| choice.id)
        .collect()
    }

    #[test]
    fn vault_entries_match_by_the_host_and_user_of_where_they_are_used() {
        let entries = [
            vault("db-root", None, &["root@db01.example.com"]),
            vault("db-app", Some("app"), &["ssh://DB01.example.com:22/"]),
            vault("web", Some("deploy"), &["web01", "backup job"]),
            vault("key", None, &["/home/ops/.ssh/id_ed25519"]),
            vault("nowhere", Some("root"), &[]),
        ];
        let login = |host: &str, user: Option<&str>| Target::Login {
            host: host.to_owned(),
            user: user.map(str::to_owned),
        };
        assert_eq!(
            offered(&login("db01.example.com", Some("root")), &entries),
            ["vault:db-root"]
        );
        assert_eq!(
            offered(&login("db01.example.com", Some("app")), &entries),
            ["vault:db-app"]
        );
        // No user asked for: every entry of the host.
        assert_eq!(
            offered(&login("db01.example.com", None), &entries),
            ["vault:db-root", "vault:db-app"]
        );
        assert_eq!(
            offered(&login("web01", Some("deploy")), &entries),
            ["vault:web"]
        );
        assert!(offered(&login("web01", Some("root")), &entries).is_empty());
        // A phrase names no host; another host gets nothing.
        assert!(offered(&login("backup", None), &entries).is_empty());
        assert!(offered(&login("db02.example.com", Some("root")), &entries).is_empty());
        assert_eq!(
            offered(&Target::Key("/home/ops/.ssh/id_ed25519".into()), &entries),
            ["vault:key"]
        );
        assert!(offered(&Target::Key("/home/ops/.ssh/other".into()), &entries).is_empty());
    }

    #[test]
    fn references_name_their_host() {
        assert_eq!(
            reference_target("admin@db.example.com"),
            Some((Some("admin"), "db.example.com"))
        );
        assert_eq!(
            reference_target("ssh://root@[2001:db8::1]:22/x"),
            Some((Some("root"), "2001:db8::1"))
        );
        assert_eq!(reference_target("2001:db8::1"), Some((None, "2001:db8::1")));
        assert_eq!(reference_target("web01:2222"), Some((None, "web01")));
        assert_eq!(reference_target("backup job"), None);
        assert_eq!(reference_target(""), None);
        assert_eq!(reference_target("bad;host"), None);
        assert_eq!(reference_target("-oProxyCommand=x"), None);
    }
}
