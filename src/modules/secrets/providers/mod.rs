// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only secret providers: password managers Patina reads entries and single values from,
//! without ever writing to them.
//!
//! * [`secret_service`]: the Secret Service on the session bus (GNOME Keyring, KWallet, and
//!   KeePassXC when its Secret Service integration is on). Locked collections are listed as
//!   locked; unlocking one asks the keyring and happens only on the user's request.
//! * [`kdbx`]: KeePass database files (KDBX 4.x) read by Patina itself, with a password and/or
//!   a key file. The file is untrusted: every size is checked before anything is allocated,
//!   the key derivation has caps, the header and every block are authenticated before
//!   anything is decrypted.
//! * [`bitwarden`]: Bitwarden or Vaultwarden through the `bw` program when it is installed
//!   (never installed by Patina). The session key lives in memory only.
//!
//! A provider lists entries (names, users, URLs, a group; never values) and returns one value
//! (the entry's password) on request, as a [`Secret`] that is overwritten when dropped. Every
//! call may block (a bus, a file, a child program, a key derivation): call them on a background
//! thread, never in `update`/`view`.
//!
//! Patina's own vault is `crate::secrets`; this module only reads what other programs keep.

pub mod bitwarden;
pub mod kdbx;
// Needs the keyring (D-Bus), which the fuzz crate does not build.
#[cfg(not(fuzzing))]
pub mod secret_service;

use crate::i18n::{fill, tr};

/// A value read from a provider: overwritten when dropped, never printed.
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
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// Most characters of a name, user, URL or group shown for an entry (longer ones are cut and
/// end in '…').
pub const MAX_FIELD_CHARS: usize = 512;

/// Most entries a provider lists; more are an error rather than a silent cut.
pub const MAX_ENTRIES: usize = 100_000;

/// Where an entry lives in its provider: an opaque reference the provider checks again before
/// it uses it (a D-Bus object path, a KDBX entry UUID as hex, a Bitwarden item id).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryRef(String);

impl EntryRef {
    pub fn new(reference: impl Into<String>) -> EntryRef {
        EntryRef(reference.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One entry as listed: what identifies it to the user, never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderEntry {
    pub reference: EntryRef,
    /// Title (KDBX), label (Secret Service), name (Bitwarden).
    pub name: String,
    pub user: String,
    pub url: String,
    /// Group path (KDBX, "Servers / Linux"), collection (Secret Service), empty for Bitwarden.
    pub group: String,
    /// The entry has a one-time code (TOTP) that [`SecretProvider::otp`] can make.
    pub has_otp: bool,
    /// The last change in Unix seconds, where the provider says it.
    pub modified: Option<i64>,
}

impl ProviderEntry {
    /// An entry with every text made safe to show: one line, no hidden characters, at most
    /// [`MAX_FIELD_CHARS`] characters.
    pub fn shown(reference: EntryRef, name: &str, user: &str, url: &str, group: &str) -> Self {
        let clean = |text: &str| crate::cleantext::one_line_max(text, MAX_FIELD_CHARS);
        ProviderEntry {
            reference,
            name: clean(name),
            user: clean(user),
            url: clean(url),
            group: clean(group),
            has_otp: false,
            modified: None,
        }
    }

    pub fn with_otp(mut self, has_otp: bool) -> Self {
        self.has_otp = has_otp;
        self
    }

    pub fn with_modified(mut self, modified: Option<i64>) -> Self {
        self.modified = modified;
        self
    }
}

/// A one-time code made from an entry, and how long it stays valid.
pub use crate::modules::secrets::tools::totp::Code as OtpCode;

/// A part of a provider that is locked and can be unlocked on the user's request (a Secret
/// Service collection).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedPart {
    pub reference: EntryRef,
    pub label: String,
}

/// What [`SecretProvider::list`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<ProviderEntry>,
    /// Locked parts whose entries are not listed.
    pub locked: Vec<LockedPart>,
}

/// The state of a provider as far as Patina knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderState {
    /// Not there: no Secret Service, `bw` not installed, the file is gone.
    Missing,
    /// There, but Patina cannot read entries before it is unlocked.
    Locked,
    /// Entries can be listed (some parts may still be locked).
    Unlocked,
}

/// Why a provider could not do it. The texts are fixed English keys (translated by
/// [`ProviderError::message`]); nothing of a secret is ever put into an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderError {
    /// The provider is not there; the text says what is missing.
    Unavailable(&'static str),
    /// Locked: unlock it first.
    Locked,
    /// The password, key file or master password is wrong (or the file was changed).
    WrongKey,
    /// A format or feature Patina does not read; the text names it.
    Unsupported(&'static str),
    /// The file or answer is damaged or not what it claims; the text says where.
    Corrupt(&'static str),
    /// Over one of the limits; the text names it.
    TooLarge(&'static str),
    /// No such entry (any more).
    NotFound,
    /// The entry has no value of the kind asked for.
    NoValue,
    /// Anything else, with a short description (never containing a secret).
    Failed(String),
}

impl ProviderError {
    /// The error for the user, in their language.
    pub fn message(&self) -> String {
        match self {
            ProviderError::Unavailable(what) => tr(what).to_owned(),
            ProviderError::Locked => tr("The password manager is locked.").to_owned(),
            ProviderError::WrongKey => {
                tr("Wrong password or key file (or the database file was changed).").to_owned()
            }
            ProviderError::Unsupported(what) => {
                fill(tr("Not supported: {what}"), &[("what", tr(what))])
            }
            ProviderError::Corrupt(what) => {
                fill(tr("The data is damaged: {what}"), &[("what", tr(what))])
            }
            ProviderError::TooLarge(what) => {
                fill(tr("Over a limit: {what}"), &[("what", tr(what))])
            }
            ProviderError::NotFound => tr("The entry was not found.").to_owned(),
            ProviderError::NoValue => tr("The entry has no password.").to_owned(),
            ProviderError::Failed(detail) => fill(
                tr("The password manager failed: {error}"),
                &[("error", &crate::cleantext::one_line_max(detail, 200))],
            ),
        }
    }
}

/// Reads the rest of `reader` (at most `max` bytes, else [`ProviderError::TooLarge`] naming
/// `what`) into a wiped buffer that grows by copying into a larger wiped one, never by moving:
/// no copy of what was read is left behind in freed memory. A read error is
/// [`ProviderError::Failed`] (or `TooLarge` when the reader reports
/// [`std::io::ErrorKind::FileTooLarge`]).
pub fn read_wiped(
    reader: &mut impl std::io::Read,
    max: usize,
    what: &'static str,
) -> Result<zeroize::Zeroizing<Vec<u8>>, ProviderError> {
    use zeroize::Zeroizing;
    let mut out = Zeroizing::new(Vec::new());
    out.try_reserve_exact(max.min(64 * 1024))
        .map_err(|_| ProviderError::TooLarge(what))?;
    let mut chunk = Zeroizing::new([0u8; 16 * 1024]);
    loop {
        let n = match reader.read(&mut chunk[..]) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
                return Err(ProviderError::TooLarge("decompressed size"))
            }
            Err(error) => return Err(ProviderError::Failed(error.kind().to_string())),
        };
        if n == 0 {
            return Ok(out);
        }
        if out.len() + n > max {
            return Err(ProviderError::TooLarge(what));
        }
        if out.capacity() - out.len() < n {
            let wanted = (out.capacity() * 2).max(out.len() + n).min(max);
            let mut bigger = Zeroizing::new(Vec::new());
            bigger
                .try_reserve_exact(wanted)
                .map_err(|_| ProviderError::TooLarge(what))?;
            bigger.extend_from_slice(&out);
            out = bigger;
        }
        out.extend_from_slice(&chunk[..n]);
    }
}

/// A read-only password manager. Every method may block; call them on a background thread.
/// How a provider is unlocked differs (a prompt of the keyring, a password and key file, a
/// master password): see the provider types.
pub trait SecretProvider: Send + Sync {
    /// A stable id for settings and logs ("secret-service", "kdbx:<path hash>", "bitwarden").
    fn id(&self) -> String;
    /// The name shown to the user.
    fn label(&self) -> String;
    /// Whether it is there and unlocked.
    fn state(&self) -> ProviderState;
    /// Every entry (names, users, URLs; never values).
    fn list(&self) -> Result<Listing, ProviderError>;
    /// The password of one entry. Never asks the user to unlock anything.
    fn value(&self, entry: &EntryRef) -> Result<Secret, ProviderError>;
    /// The current one-time code of an entry at `now` (Unix seconds): [`ProviderError::NoValue`]
    /// when it has none (the default).
    fn otp(&self, _entry: &EntryRef, _now: u64) -> Result<OtpCode, ProviderError> {
        Err(ProviderError::NoValue)
    }
    /// A copy of the key that opens it, where Patina may keep it in its vault to unlock it
    /// together with the vault (a KeePass file's composite key); `None` by default.
    fn remembered_key(&self) -> Option<zeroize::Zeroizing<[u8; 32]>> {
        None
    }
    /// Forgets every key Patina holds for this provider (and locks it where Patina unlocked
    /// it). Nothing to do by default.
    fn lock(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_wiped_grows_and_stops_at_the_limit() {
        let data: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
        let read = read_wiped(&mut data.as_slice(), data.len(), "file size").unwrap();
        assert_eq!(read.as_slice(), data.as_slice());
        assert_eq!(
            read_wiped(&mut data.as_slice(), data.len() - 1, "file size").err(),
            Some(ProviderError::TooLarge("file size"))
        );
        assert!(read_wiped(&mut &b""[..], 0, "file size")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_secret_never_shows_its_value() {
        let secret = Secret::new(b"s3cret".to_vec());
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(secret.expose(), b"s3cret");
    }

    #[test]
    fn listed_texts_are_one_clean_line_and_capped() {
        let long = "x".repeat(MAX_FIELD_CHARS + 10);
        let entry = ProviderEntry::shown(
            EntryRef::new("r"),
            "web\u{202e}01\nadmin",
            "root\x1b[31m",
            &long,
            " Servers\t/ Linux ",
        );
        assert_eq!(entry.name, "web01 admin");
        assert_eq!(entry.user, "root[31m");
        assert_eq!(entry.url.chars().count(), MAX_FIELD_CHARS + 1);
        assert!(entry.url.ends_with('…'));
        assert_eq!(entry.group, "Servers / Linux");
    }

    /// Every fixed text of an error (the literal of an unavailable, unsupported, corrupt or
    /// too-large error, in every file of the providers) and every name has a German entry.
    #[test]
    fn every_error_text_is_translated() {
        let sources = [
            include_str!("mod.rs"),
            include_str!("secret_service.rs"),
            include_str!("bitwarden.rs"),
            include_str!("kdbx/mod.rs"),
            include_str!("kdbx/header.rs"),
            include_str!("kdbx/kdf.rs"),
            include_str!("kdbx/keyfile.rs"),
            include_str!("kdbx/payload.rs"),
            include_str!("kdbx/xml.rs"),
        ];
        let mut checked = 0;
        for source in sources {
            crate::i18n::tests::assert_translated(source);
            let source = crate::i18n::tests::join_call_lines(source);
            for kind in ["Unavailable", "Unsupported", "Corrupt", "TooLarge"] {
                let kind = format!("{kind}(");
                for (at, _) in source.match_indices(&kind) {
                    let rest = source[at + kind.len()..].trim_start();
                    let Some(literal) = rest.strip_prefix('"') else {
                        continue;
                    };
                    let text = &literal[..literal.find('"').unwrap()];
                    assert!(
                        crate::i18n::tests::has_german(text),
                        "no German for {text:?}"
                    );
                    checked += 1;
                }
            }
        }
        assert!(crate::i18n::tests::has_german(
            bitwarden::NOT_INSTALLED_TEXT
        ));
        assert!(checked > 40, "{checked}");
    }

    #[test]
    fn errors_read_in_both_languages_and_never_echo_secrets() {
        let errors = [
            ProviderError::Unavailable("No system keyring (Secret Service) found."),
            ProviderError::Locked,
            ProviderError::WrongKey,
            ProviderError::Unsupported("KDBX 3.1 and older"),
            ProviderError::Corrupt("header"),
            ProviderError::TooLarge("file size"),
            ProviderError::NotFound,
            ProviderError::NoValue,
            ProviderError::Failed("exit status 1".into()),
        ];
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(lang);
            for error in &errors {
                let text = error.message();
                assert!(!text.is_empty());
                assert!(!text.contains('{'), "{text}");
            }
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
