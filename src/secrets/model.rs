// SPDX-License-Identifier: GPL-3.0-or-later
//! What the vault holds: entries with a value, an optional user name, a note, an approval
//! level, times and where the secret is used.

use std::fmt;

use zeroize::Zeroizing;

use super::memory::SecretValue;

/// Longest value (bytes).
pub const MAX_VALUE: usize = 64 * 1024;
/// Longest user name (bytes).
pub const MAX_USER: usize = 256;
/// Longest note (bytes).
pub const MAX_NOTE: usize = 16 * 1024;
/// Most "where used" references per entry, and the longest one (bytes).
pub const MAX_USED_IN: usize = 64;
pub const MAX_REFERENCE: usize = 256;
/// Most entries in a vault.
pub const MAX_ENTRIES: usize = 4096;

/// How a secret may be read by scripts (`patina secret get`, `patina run`). Ordered from
/// free to blocked: where a global and an entry's level meet, the stricter wins
/// ([`Approval::stricter`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Approval {
    /// Free while the vault is unlocked.
    #[default]
    Free,
    /// Each access is confirmed in Patina.
    Confirm,
    /// Each access is confirmed in Patina and with a touch of the security key.
    ConfirmTouch,
    /// Never for scripts.
    Blocked,
}

impl Approval {
    pub const ALL: [Approval; 4] = [
        Approval::Free,
        Approval::Confirm,
        Approval::ConfirmTouch,
        Approval::Blocked,
    ];

    /// The stricter of the two.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "for the socket and the command line")
    )]
    pub fn stricter(self, other: Approval) -> Approval {
        self.max(other)
    }

    /// The id in config files and on the command line.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "for the socket and the command line")
    )]
    pub fn id(self) -> &'static str {
        match self {
            Approval::Free => "free",
            Approval::Confirm => "confirm",
            Approval::ConfirmTouch => "confirm-touch",
            Approval::Blocked => "blocked",
        }
    }

    /// [`Approval::id`] read back (case and surrounding blanks ignored, `_` for `-`).
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "for the socket and the command line")
    )]
    pub fn from_id(text: &str) -> Option<Approval> {
        let text = text.trim().to_ascii_lowercase().replace('_', "-");
        Approval::ALL.into_iter().find(|level| level.id() == text)
    }

    pub(crate) fn code(self) -> u8 {
        match self {
            Approval::Free => 0,
            Approval::Confirm => 1,
            Approval::ConfirmTouch => 2,
            Approval::Blocked => 3,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Approval> {
        Approval::ALL.into_iter().find(|level| level.code() == code)
    }
}

/// An entry of the vault. The value, user name and note are never printed (`Debug` shows the
/// approval level, the times and the references only).
#[derive(Clone)]
pub struct Entry {
    pub(crate) value: SecretValue,
    pub(crate) user: Option<Zeroizing<String>>,
    pub(crate) note: Zeroizing<String>,
    pub(crate) approval: Approval,
    /// Unix seconds.
    pub(crate) created: i64,
    pub(crate) changed: i64,
    pub(crate) used_in: Vec<String>,
}

impl Entry {
    pub fn value(&self) -> &SecretValue {
        &self.value
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_ref().map(|user| user.as_str())
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    pub fn approval(&self) -> Approval {
        self.approval
    }

    /// When the entry was made (Unix seconds).
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "for the socket and the command line")
    )]
    pub fn created(&self) -> i64 {
        self.created
    }

    /// When it was last changed (Unix seconds).
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "for the socket and the command line")
    )]
    pub fn changed(&self) -> i64 {
        self.changed
    }

    /// Where the secret is used: free text references (a host, a runbook).
    pub fn used_in(&self) -> &[String] {
        &self.used_in
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("value", &"<hidden>")
            .field("approval", &self.approval)
            .field("created", &self.created)
            .field("changed", &self.changed)
            .field("used_in", &self.used_in)
            .finish_non_exhaustive()
    }
}

/// What [`super::Vault::put`] stores under a name. The times are set by the vault.
pub struct NewEntry {
    pub value: SecretValue,
    pub user: Option<String>,
    pub note: String,
    pub approval: Approval,
    pub used_in: Vec<String>,
}

impl fmt::Debug for NewEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewEntry")
            .field("approval", &self.approval)
            .field("used_in", &self.used_in)
            .finish_non_exhaustive()
    }
}

/// Why an entry was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryError {
    EmptyValue,
    ValueTooLong,
    UserTooLong,
    /// A control character in the user name or a reference, or one other than a line
    /// break or tab in the note.
    ControlCharacter,
    NoteTooLong,
    TooManyReferences,
    ReferenceTooLong,
}

impl fmt::Display for EntryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::i18n::tr;
        let text = match self {
            EntryError::EmptyValue => tr("The value is empty."),
            EntryError::ValueTooLong => tr("The value is longer than 64 KiB."),
            EntryError::UserTooLong => tr("The user name is longer than 256 bytes."),
            EntryError::ControlCharacter => tr("The entry contains control characters."),
            EntryError::NoteTooLong => tr("The note is longer than 16 KiB."),
            EntryError::TooManyReferences => tr("More than 64 places where the secret is used."),
            EntryError::ReferenceTooLong => {
                tr("A place where the secret is used is longer than 256 bytes.")
            }
        };
        f.write_str(text)
    }
}

fn one_line(text: &str) -> bool {
    !text.chars().any(char::is_control)
}

impl NewEntry {
    /// Checks the limits; blank references are dropped and the others trimmed.
    pub(crate) fn validated(mut self) -> Result<NewEntry, EntryError> {
        if self.value.is_empty() {
            return Err(EntryError::EmptyValue);
        }
        if self.value.len() > MAX_VALUE {
            return Err(EntryError::ValueTooLong);
        }
        if let Some(user) = &self.user {
            if user.len() > MAX_USER {
                return Err(EntryError::UserTooLong);
            }
            if !one_line(user) {
                return Err(EntryError::ControlCharacter);
            }
        }
        if self.user.as_deref().is_some_and(str::is_empty) {
            self.user = None;
        }
        if self.note.len() > MAX_NOTE {
            return Err(EntryError::NoteTooLong);
        }
        if self
            .note
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err(EntryError::ControlCharacter);
        }
        let mut used_in = Vec::new();
        for reference in &self.used_in {
            let reference = reference.trim();
            if reference.is_empty() {
                continue;
            }
            if reference.len() > MAX_REFERENCE {
                return Err(EntryError::ReferenceTooLong);
            }
            if !one_line(reference) {
                return Err(EntryError::ControlCharacter);
            }
            used_in.push(reference.to_owned());
        }
        if used_in.len() > MAX_USED_IN {
            return Err(EntryError::TooManyReferences);
        }
        self.used_in = used_in;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(value: &[u8]) -> NewEntry {
        NewEntry {
            value: SecretValue::new(value),
            user: None,
            note: String::new(),
            approval: Approval::Free,
            used_in: Vec::new(),
        }
    }

    #[test]
    fn approval_levels_are_ordered_and_the_stricter_wins() {
        use Approval::*;
        assert!(Free < Confirm && Confirm < ConfirmTouch && ConfirmTouch < Blocked);
        assert_eq!(Free.stricter(Confirm), Confirm);
        assert_eq!(Blocked.stricter(Free), Blocked);
        assert_eq!(ConfirmTouch.stricter(Confirm), ConfirmTouch);
        for level in Approval::ALL {
            assert_eq!(Approval::from_id(level.id()), Some(level));
            assert_eq!(Approval::from_code(level.code()), Some(level));
        }
        assert_eq!(Approval::from_id(" Confirm_Touch "), Some(ConfirmTouch));
        assert_eq!(Approval::from_id("never"), None);
        assert_eq!(Approval::from_code(4), None);
        assert_eq!(Approval::default(), Free);
    }

    #[test]
    fn entries_are_checked_and_never_print_their_secrets() {
        assert_eq!(entry(b"").validated().err(), Some(EntryError::EmptyValue));
        assert_eq!(
            entry(&vec![b'x'; MAX_VALUE + 1]).validated().err(),
            Some(EntryError::ValueTooLong)
        );
        assert!(entry(&vec![b'x'; MAX_VALUE]).validated().is_ok());
        let with = |f: &dyn Fn(&mut NewEntry)| {
            let mut e = entry(b"v");
            f(&mut e);
            e.validated().err()
        };
        assert_eq!(
            with(&|e| e.user = Some("a\u{1b}[2J".into())),
            Some(EntryError::ControlCharacter)
        );
        assert_eq!(
            with(&|e| e.user = Some("u".repeat(MAX_USER + 1))),
            Some(EntryError::UserTooLong)
        );
        assert_eq!(
            with(&|e| e.note = "n".repeat(MAX_NOTE + 1)),
            Some(EntryError::NoteTooLong)
        );
        assert_eq!(with(&|e| e.note = "line\nnext\ttab".into()), None);
        assert_eq!(
            with(&|e| e.note = "bell\u{7}".into()),
            Some(EntryError::ControlCharacter)
        );
        assert_eq!(
            with(&|e| e.used_in = vec!["x".into(); MAX_USED_IN + 1]),
            Some(EntryError::TooManyReferences)
        );
        assert_eq!(
            with(&|e| e.used_in = vec!["r".repeat(MAX_REFERENCE + 1)]),
            Some(EntryError::ReferenceTooLong)
        );
        assert_eq!(
            with(&|e| e.used_in = vec!["a\nb".into()]),
            Some(EntryError::ControlCharacter)
        );
        let mut e = entry(b"hunter2");
        e.user = Some(String::new());
        e.used_in = vec!["  db.example.com ".into(), "  ".into()];
        e.note = "my note secret".into();
        let e = e.validated().unwrap();
        assert_eq!(e.user, None);
        assert_eq!(e.used_in, ["db.example.com"]);
        let shown = format!("{e:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("note secret"),
            "{shown}"
        );
    }
}
