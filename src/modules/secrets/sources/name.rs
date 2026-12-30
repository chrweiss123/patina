// SPDX-License-Identifier: GPL-3.0-or-later
//! Names a script asks for: a secret of the vault (`db-backup`) or an entry of a password
//! manager, `<source>:<entry>`:
//!
//! * `keyring:<label>`: an item of the system keyring (Secret Service) by its label.
//! * `kdbx:<file>/<group>/…/<title>`: an entry of an added KeePass file; `<file>` is the file
//!   name without `.kdbx`, then the groups below the database's top group, then the title.
//! * `bw:<name>` or `bw:<id>`: a Bitwarden login item by its name or its id.
//!
//! A vault name never contains `:` (see `SecretName`), so the two kinds cannot be mixed up.
//! An entry name is looked up exactly (case and all) among the names the Secrets page lists for
//! the source; a name that fits two entries fits none (it is refused, never guessed).
//!
//! Entry names are one clean line (no control or hidden characters, no blanks at the ends, no
//! runs of blanks), at most [`MAX_REF`] bytes, so they read the same on the command line, on
//! the approval card and in the access log.

use std::fmt;

use crate::modules::secrets::vault::SecretName;

/// The longest name a script may ask for, in bytes (the protocol's length byte).
pub const MAX_REF: usize = 255;

/// The kinds of password managers a name can point into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceKind {
    Keyring,
    Kdbx,
    Bitwarden,
}

impl SourceKind {
    pub const ALL: [SourceKind; 3] = [SourceKind::Keyring, SourceKind::Kdbx, SourceKind::Bitwarden];

    /// The prefix before the `:`.
    pub fn prefix(self) -> &'static str {
        match self {
            SourceKind::Keyring => "keyring",
            SourceKind::Kdbx => "kdbx",
            SourceKind::Bitwarden => "bw",
        }
    }

    fn from_prefix(prefix: &str) -> Option<SourceKind> {
        SourceKind::ALL
            .into_iter()
            .find(|kind| kind.prefix() == prefix)
    }
}

/// A name a script asks for: the vault's or a password manager's.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SecretRef {
    Vault(SecretName),
    /// `kind:entry` (the whole text is kept; `entry` starts after the `:`).
    Entry(SourceKind, String),
}

/// Why a name was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefError {
    /// Not a valid vault name.
    Vault(crate::modules::secrets::vault::NameError),
    /// A `:` but no known source before it.
    UnknownSource,
    /// Nothing after the `:`.
    Empty,
    TooLong,
    /// Control or hidden characters, blanks at the ends or runs of blanks.
    NotClean,
}

impl SecretRef {
    pub fn new(text: &str) -> Result<SecretRef, RefError> {
        let Some((prefix, entry)) = text.split_once(':') else {
            return SecretName::new(text)
                .map(SecretRef::Vault)
                .map_err(RefError::Vault);
        };
        let kind = SourceKind::from_prefix(prefix).ok_or(RefError::UnknownSource)?;
        if entry.is_empty() {
            return Err(RefError::Empty);
        }
        if text.len() > MAX_REF {
            return Err(RefError::TooLong);
        }
        if crate::cleantext::one_line(entry) != entry {
            return Err(RefError::NotClean);
        }
        Ok(SecretRef::Entry(kind, text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        match self {
            SecretRef::Vault(name) => name.as_str(),
            SecretRef::Entry(_, text) => text,
        }
    }

    /// The vault name, if it is one.
    pub fn vault_name(&self) -> Option<&SecretName> {
        match self {
            SecretRef::Vault(name) => Some(name),
            SecretRef::Entry(..) => None,
        }
    }

    /// The source and the entry part, if it names a password manager's entry.
    pub fn entry(&self) -> Option<(SourceKind, &str)> {
        match self {
            SecretRef::Vault(_) => None,
            SecretRef::Entry(kind, text) => text.split_once(':').map(|(_, entry)| (*kind, entry)),
        }
    }

    /// Whether the two ask for the same secret: vault names differing only in case do (the
    /// vault refuses such twins), entry names only when equal.
    pub fn same(&self, other: &SecretRef) -> bool {
        match (self, other) {
            (SecretRef::Vault(a), SecretRef::Vault(b)) => a.same_ignoring_case(b),
            (a, b) => a == b,
        }
    }
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretRef({})", self.as_str())
    }
}

impl fmt::Display for RefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::i18n::tr;
        match self {
            RefError::Vault(error) => error.fmt(f),
            RefError::UnknownSource => f.write_str(tr(
                "Unknown source: entries of password managers start with keyring:, kdbx: or bw:.",
            )),
            RefError::Empty => f.write_str(tr("The entry name after the source is empty.")),
            RefError::TooLong => f.write_str(tr("The name is longer than 255 bytes.")),
            RefError::NotClean => f.write_str(tr(
                "The entry name contains control characters or extra blanks.",
            )),
        }
    }
}

/// The name scripts use for an entry of a source (`None` when it would be no valid name, as
/// for an empty title or one too long). `label` is the file name of a KeePass file; `group` is
/// the entry's group path as listed ("Servers / Linux").
pub fn entry_name(kind: SourceKind, label: &str, group: &str, title: &str) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let text = match kind {
        SourceKind::Keyring | SourceKind::Bitwarden => format!("{}:{title}", kind.prefix()),
        SourceKind::Kdbx => {
            let mut text = format!("kdbx:{label}/");
            if !group.is_empty() {
                text.push_str(&group.replace(" / ", "/"));
                text.push('/');
            }
            text.push_str(title);
            text
        }
    };
    // Only names a script can type back (and that come back as this very text).
    SecretRef::new(&text)
        .ok()
        .filter(|name| name.as_str() == text)
        .map(|_| text)
}

/// The label of a KeePass file in names: its file name without `.kdbx`, one clean line.
pub fn kdbx_label(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name
        .strip_suffix(".kdbx")
        .or_else(|| name.strip_suffix(".KDBX"))
        .filter(|stem| !stem.is_empty())
        .unwrap_or(&name);
    crate::cleantext::one_line(stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_names_and_entry_names_are_told_apart() {
        let vault = SecretRef::new("db-backup").unwrap();
        assert_eq!(vault.vault_name().unwrap().as_str(), "db-backup");
        assert_eq!(vault.entry(), None);
        let entry = SecretRef::new("kdbx:work/Servers/web01").unwrap();
        assert_eq!(entry.vault_name(), None);
        assert_eq!(
            entry.entry(),
            Some((SourceKind::Kdbx, "work/Servers/web01"))
        );
        assert_eq!(entry.as_str(), "kdbx:work/Servers/web01");
        let entry = SecretRef::new("bw:GitHub token").unwrap();
        assert_eq!(entry.entry(), Some((SourceKind::Bitwarden, "GitHub token")));
        let entry = SecretRef::new("keyring:Mail: ops@example.com").unwrap();
        assert_eq!(
            entry.entry(),
            Some((SourceKind::Keyring, "Mail: ops@example.com"))
        );
    }

    #[test]
    fn bad_names_are_refused() {
        assert_eq!(
            SecretRef::new("vault:db"),
            Err(RefError::UnknownSource),
            "only known sources"
        );
        assert_eq!(SecretRef::new("KDBX:work/x"), Err(RefError::UnknownSource));
        assert_eq!(SecretRef::new("bw:"), Err(RefError::Empty));
        assert!(matches!(SecretRef::new(""), Err(RefError::Vault(_))));
        assert!(matches!(SecretRef::new("$(id)"), Err(RefError::Vault(_))));
        for unclean in [
            "bw: leading",
            "bw:trailing ",
            "bw:two  blanks",
            "bw:line\nbreak",
            "bw:tab\there",
            "bw:esc\x1b[31m",
            "bw:rtl\u{202e}txt",
            "bw:nul\0",
        ] {
            assert_eq!(
                SecretRef::new(unclean),
                Err(RefError::NotClean),
                "{unclean:?}"
            );
        }
        let long = format!("bw:{}", "x".repeat(MAX_REF - 3));
        assert!(SecretRef::new(&long).is_ok());
        assert_eq!(SecretRef::new(&format!("{long}x")), Err(RefError::TooLong));
        for error in [
            RefError::UnknownSource,
            RefError::Empty,
            RefError::TooLong,
            RefError::NotClean,
        ] {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn twins_are_case_blind_only_in_the_vault() {
        let a = SecretRef::new("DB").unwrap();
        let b = SecretRef::new("db").unwrap();
        assert!(a.same(&b));
        let a = SecretRef::new("bw:DB").unwrap();
        let b = SecretRef::new("bw:db").unwrap();
        assert!(!a.same(&b));
        assert!(a.same(&a.clone()));
        assert!(!SecretRef::new("db")
            .unwrap()
            .same(&SecretRef::new("bw:db").unwrap()));
    }

    #[test]
    fn entry_names_follow_the_scheme() {
        assert_eq!(
            entry_name(SourceKind::Kdbx, "work", "Servers / Linux", "web01").as_deref(),
            Some("kdbx:work/Servers/Linux/web01")
        );
        assert_eq!(
            entry_name(SourceKind::Kdbx, "work", "", "Mail").as_deref(),
            Some("kdbx:work/Mail")
        );
        assert_eq!(
            entry_name(SourceKind::Keyring, "", "Login", "Mail").as_deref(),
            Some("keyring:Mail")
        );
        assert_eq!(
            entry_name(SourceKind::Bitwarden, "", "", "GitHub token").as_deref(),
            Some("bw:GitHub token")
        );
        assert_eq!(entry_name(SourceKind::Bitwarden, "", "", ""), None);
        assert_eq!(
            entry_name(SourceKind::Bitwarden, "", "", &"x".repeat(300)),
            None
        );
        assert_eq!(
            kdbx_label(std::path::Path::new("/home/ops/work.kdbx")),
            "work"
        );
        assert_eq!(kdbx_label(std::path::Path::new("/x/.kdbx")), ".kdbx");
        assert_eq!(kdbx_label(std::path::Path::new("/x/a\tb.kdbx")), "a b");
    }
}
