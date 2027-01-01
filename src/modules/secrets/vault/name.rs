// SPDX-License-Identifier: GPL-3.0-or-later
//! Names of secrets: short and from a safe set of characters, so a name is the same on the
//! command line (`patina secret get NAME`, `VAR=secret:NAME`), in logs and on the screen.

use std::fmt;

/// The longest name (bytes, which are ASCII characters).
pub const MAX_NAME: usize = 64;

/// A valid name: 1 to [`MAX_NAME`] of `A-Z a-z 0-9 . _ -`, starting with a letter or a digit.
/// Names are compared exactly; the vault refuses a second name that differs only in case.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SecretName(String);

/// Why a name was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    /// A character outside the set, or a first character that is not a letter or a digit.
    BadCharacter,
}

impl SecretName {
    pub fn new(name: &str) -> Result<SecretName, NameError> {
        let bytes = name.as_bytes();
        let Some(first) = bytes.first() else {
            return Err(NameError::Empty);
        };
        if bytes.len() > MAX_NAME {
            return Err(NameError::TooLong);
        }
        let allowed = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
        if !first.is_ascii_alphanumeric() || !bytes.iter().all(allowed) {
            return Err(NameError::BadCharacter);
        }
        Ok(SecretName(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A name Patina keeps for itself in the vault: `_` and a valid name. No user can type one
    /// ([`SecretName::new`] wants a letter or a digit first), and the vault never lists it,
    /// never gives it to a script and never lets the user change it (`Vault::own`).
    pub fn reserved(rest: &str) -> Result<SecretName, NameError> {
        let rest = SecretName::new(rest)?;
        if rest.0.len() + 1 > MAX_NAME {
            return Err(NameError::TooLong);
        }
        Ok(SecretName(format!("_{}", rest.0)))
    }

    /// Whether this is one of Patina's own names ([`SecretName::reserved`]).
    pub fn is_reserved(&self) -> bool {
        self.0.starts_with('_')
    }

    /// A name as a vault file stores it: a user's name or one of Patina's own.
    pub fn stored(name: &str) -> Result<SecretName, NameError> {
        match name.strip_prefix('_') {
            Some(rest) => SecretName::reserved(rest),
            None => SecretName::new(name),
        }
    }

    /// Whether the two names differ only in case (or not at all).
    pub fn same_ignoring_case(&self, other: &SecretName) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl fmt::Display for SecretName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for SecretName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretName({})", self.0)
    }
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::i18n::tr;
        let text = match self {
            NameError::Empty => tr("The name is empty."),
            NameError::TooLong => tr("The name is longer than 64 characters."),
            NameError::BadCharacter => tr(
                "A name may only contain letters A-Z, digits, '.', '_' and '-', and starts with a letter or a digit.",
            ),
        };
        f.write_str(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_names_cannot_be_typed_and_read_back_as_stored() {
        let own = SecretName::reserved("kdbx.0011aabb").unwrap();
        assert_eq!(own.as_str(), "_kdbx.0011aabb");
        assert!(own.is_reserved());
        assert_eq!(
            SecretName::new("_kdbx.0011aabb"),
            Err(NameError::BadCharacter)
        );
        assert_eq!(SecretName::stored("_kdbx.0011aabb"), Ok(own));
        assert_eq!(SecretName::stored("__x"), Err(NameError::BadCharacter));
        assert!(!SecretName::stored("db").unwrap().is_reserved());
        assert_eq!(
            SecretName::reserved(&"a".repeat(MAX_NAME)),
            Err(NameError::TooLong)
        );
    }

    #[test]
    fn names_are_short_and_from_a_safe_set() {
        for good in [
            "a",
            "db-prod.password",
            "GITHUB_TOKEN",
            "0day",
            "x".repeat(64).as_str(),
        ] {
            assert_eq!(SecretName::new(good).unwrap().as_str(), good);
        }
        assert_eq!(SecretName::new(""), Err(NameError::Empty));
        assert_eq!(SecretName::new(&"x".repeat(65)), Err(NameError::TooLong));
        for bad in [
            "-rf",
            ".hidden",
            "_x",
            "a b",
            "a/b",
            "a\\b",
            "a:b",
            "a=b",
            "$(id)",
            "a;b",
            "a\nb",
            "a\0b",
            "ä",
            "naïve",
            "a\u{202e}b",
            "secret:x",
            "~x",
            "*",
            "a\tb",
        ] {
            assert_eq!(
                SecretName::new(bad),
                Err(NameError::BadCharacter),
                "{bad:?}"
            );
        }
        let a = SecretName::new("Token").unwrap();
        assert!(a.same_ignoring_case(&SecretName::new("tOKEN").unwrap()));
        assert!(!a.same_ignoring_case(&SecretName::new("token2").unwrap()));
        assert_eq!(a.to_string(), "Token");
    }
}
