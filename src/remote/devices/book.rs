// SPDX-License-Identifier: GPL-3.0-or-later
//! The paired devices and this device's public identity: the file `devices.toml` beside the
//! config file (mode 600 in a folder of mode 700, written atomically). It holds no secret: the
//! pair secrets and this device's private keys are in the keyring (`keys.rs`). The same small
//! TOML subset as `config.toml`:
//!
//! ```toml
//! version = 1
//! name = "pc"                      # this device's name, as peers see it
//! identity = "…"                   # this device's public identity (base32)
//!
//! [[device]]
//! name = "Laptop"
//! level = "own"                    # own, trusted, guest
//! rights = ["view", "type", "existing", "new", "files"]
//! expires = 1767225600             # end of the grant, Unix seconds (missing: none)
//! blocked = false
//! paired = 1766000000              # Unix seconds
//! granted = 1766000000             # when level or rights were last set
//! last_contact = 1766100000        # last connection, Unix seconds (missing: never)
//! last_handshake = 1766100000123456789   # newest handshake timestamp (replay protection)
//! kem_known = 3                    # newest epoch of this device's KEM key it is known to hold
//! security_key = "…:…"            # optional: a security key to touch before every connection
//! identity = "…"                   # the device's pinned public identity (base32)
//! ```
//!
//! Reading is bounded and never panics: a device whose identity does not verify, whose level
//! or rights are unknown, or that is listed twice, is left out and counted (the file is copied
//! to a new `devices.toml.bak[.N]` before Patina rewrites it then).

use std::io::Write;
use std::path::{Path, PathBuf};

use patina_link::codec::{base32_decode, base32_encode};
use patina_link::identity::PUBLIC_IDENTITY_LEN;
use patina_link::{Fingerprint, Grant, PublicIdentity, Rights, TrustLevel};

use super::fido::SecurityKey;
use super::policy::{level_id, level_of_id};
use crate::config::{self, Line, Value};
use crate::i18n::{fill, tr};

pub const FILE_NAME: &str = "devices.toml";
/// The most paired devices kept.
pub const MAX_DEVICES: usize = 64;
/// Longest device name (characters).
pub const MAX_NAME_CHARS: usize = 40;
/// Largest file read: the identities are about 62 000 characters each.
pub const MAX_FILE_BYTES: u64 = 6 << 20;
const VERSION: i64 = 1;
const HEADER: &str = "# Patina remote access: paired devices (Settings → Remote access). Written by Patina; comments are not kept.\n# No secret is kept here: the keys are in the system keyring.\n";

/// The ids of the rights in the file, in the order of `Rights`' bits.
const RIGHT_IDS: [(Rights, &str); 5] = [
    (Rights::VIEW, "view"),
    (Rights::TYPE, "type"),
    (Rights::EXISTING_SESSIONS, "existing"),
    (Rights::NEW_SESSIONS, "new"),
    (Rights::FILES, "files"),
];

/// A paired device.
#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub grant: Grant,
    pub blocked: bool,
    pub paired: u64,
    /// When level, rights or end were last set (the start of a guest's time).
    pub granted: u64,
    pub last_contact: Option<u64>,
    /// The newest handshake timestamp accepted from the device (0: none yet).
    pub last_handshake: u64,
    /// The newest epoch of this device's KEM certificate the device is known to hold (0:
    /// unknown); this device renews its KEM key only once every device holds the current one.
    pub kem_known: u32,
    /// The pinned identity (the newest verified chain up to the pinned root).
    pub identity: PublicIdentity,
    /// A security key to touch before every connection with it (`fido.rs`).
    pub security_key: Option<SecurityKey>,
}

impl Device {
    pub fn fingerprint(&self) -> Fingerprint {
        self.identity.fingerprint()
    }
}

/// Whether `name` can name a device: 1 to 40 characters, one line, no control characters.
pub fn name_ok(name: &str) -> bool {
    let count = name.chars().count();
    (1..=MAX_NAME_CHARS).contains(&count)
        && name.trim() == name
        && !name
            .chars()
            .any(|c| c.is_control() || crate::cleantext::is_bidi_control(c))
}

/// A name made fit for [`name_ok`] (cut, one line); "Device" when nothing is left.
pub fn fit_name(name: &str) -> String {
    let name: String = crate::cleantext::one_line_max(name, MAX_NAME_CHARS)
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim().to_owned();
    if name_ok(&name) {
        name
    } else {
        tr("Device").to_owned()
    }
}

/// The content of the file.
#[derive(Clone, Debug, Default)]
pub struct Book {
    /// This device's name (empty: the host name is used).
    pub name: String,
    /// This device's public identity (`None`: none created yet).
    pub identity: Option<PublicIdentity>,
    pub devices: Vec<Device>,
}

impl Book {
    pub fn find(&self, fingerprint: &Fingerprint) -> Option<&Device> {
        self.devices
            .iter()
            .find(|device| device.fingerprint().ct_eq(fingerprint))
    }

    pub fn find_mut(&mut self, fingerprint: &Fingerprint) -> Option<&mut Device> {
        self.devices
            .iter_mut()
            .find(|device| device.fingerprint().ct_eq(fingerprint))
    }
}

/// The result of reading the file.
#[derive(Debug, Default)]
pub struct Parsed {
    pub book: Book,
    /// Lines, keys and devices left out (a rewrite would drop them).
    pub dropped: usize,
    /// The file is from a newer Patina.
    pub newer: bool,
}

fn identity_of(text: &str) -> Option<PublicIdentity> {
    let bytes = base32_decode(text, PUBLIC_IDENTITY_LEN)?;
    let identity = PublicIdentity::from_bytes(&bytes).ok()?;
    identity.verify().ok()?;
    Some(identity)
}

fn rights_of(ids: &[String]) -> Option<Rights> {
    ids.iter().try_fold(Rights::NONE, |rights, id| {
        RIGHT_IDS
            .iter()
            .find(|(_, known)| known == id)
            .map(|(right, _)| rights.union(*right))
    })
}

fn unix(value: i64) -> Option<u64> {
    u64::try_from(value).ok()
}

/// A device while it is read.
#[derive(Default)]
struct Draft {
    name: Option<String>,
    level: Option<TrustLevel>,
    rights: Option<Rights>,
    expires: Option<u64>,
    blocked: bool,
    paired: u64,
    granted: u64,
    last_contact: Option<u64>,
    last_handshake: u64,
    kem_known: u32,
    identity: Option<PublicIdentity>,
    security_key: Option<SecurityKey>,
    broken: bool,
}

impl Draft {
    /// One key; `false` when it is unknown or its value does not fit.
    fn pair(&mut self, key: &str, value: Value) -> bool {
        match (key, value) {
            ("name", Value::Str(name)) if name_ok(&name) => self.name = Some(name),
            ("level", Value::Str(id)) => self.level = level_of_id(&id),
            ("rights", Value::Array(ids)) => self.rights = rights_of(&ids),
            ("expires", Value::Int(at)) => self.expires = unix(at),
            ("blocked", Value::Bool(on)) => self.blocked = on,
            ("paired", Value::Int(at)) => self.paired = unix(at).unwrap_or(0),
            ("granted", Value::Int(at)) => self.granted = unix(at).unwrap_or(0),
            ("last_contact", Value::Int(at)) => self.last_contact = unix(at),
            ("last_handshake", Value::Int(at)) => self.last_handshake = unix(at).unwrap_or(0),
            // Out of range counts as unknown (the safe side: no renewal).
            ("kem_known", Value::Int(epoch)) => self.kem_known = u32::try_from(epoch).unwrap_or(0),
            ("identity", Value::Str(text)) => self.identity = identity_of(&text),
            // One that does not read leaves the device out: never a device without its key.
            ("security_key", Value::Str(text)) => match SecurityKey::from_text(&text) {
                Some(key) => self.security_key = Some(key),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn finish(self) -> Option<Device> {
        if self.broken {
            return None;
        }
        Some(Device {
            name: self.name?,
            grant: Grant {
                level: self.level?,
                rights: self.rights?,
                expires_at: self.expires,
            },
            blocked: self.blocked,
            paired: self.paired,
            granted: self.granted,
            last_contact: self.last_contact,
            last_handshake: self.last_handshake,
            kem_known: self.kem_known,
            identity: self.identity?,
            security_key: self.security_key,
        })
    }
}

/// Reads the text of the file. Never fails and never panics.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut draft: Option<Draft> = None;
    let mut top = true;
    let finish = |draft: &mut Option<Draft>, parsed: &mut Parsed| {
        let Some(device) = draft.take() else {
            return;
        };
        match device.finish() {
            Some(device)
                if parsed.book.find(&device.fingerprint()).is_none()
                    && parsed.book.devices.len() < MAX_DEVICES
                    && parsed
                        .book
                        .identity
                        .as_ref()
                        .is_none_or(|own| own.root != device.identity.root) =>
            {
                parsed.book.devices.push(device);
            }
            _ => parsed.dropped += 1,
        }
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = config::parse_line(lines[index]);
        index += 1;
        let pair = match line {
            Some(Line::Blank) => continue,
            Some(Line::TableArray(name)) if name == "device" => {
                finish(&mut draft, &mut parsed);
                draft = Some(Draft::default());
                top = false;
                continue;
            }
            Some(Line::TableArray(_) | Line::Table(_)) => {
                finish(&mut draft, &mut parsed);
                top = false;
                parsed.dropped += 1;
                continue;
            }
            Some(Line::Pair(key, value)) => Some((key, value)),
            Some(Line::ArrayStart(key, first)) => {
                match config::scan_array(first, &lines[index..]) {
                    Ok((items, used)) => {
                        index += used;
                        Some((key, Value::Array(items)))
                    }
                    Err(_) => None,
                }
            }
            None => None,
        };
        let Some((key, value)) = pair else {
            parsed.dropped += 1;
            if let Some(draft) = draft.as_mut() {
                draft.broken = true;
            }
            continue;
        };
        if top {
            match (key.as_str(), value) {
                ("version", Value::Int(VERSION)) => {}
                ("version", Value::Int(number)) if number > VERSION => {
                    parsed.newer = true;
                    parsed.dropped += 1;
                }
                ("name", Value::Str(name)) if name_ok(&name) => parsed.book.name = name,
                ("identity", Value::Str(text)) => match identity_of(&text) {
                    Some(identity) => parsed.book.identity = Some(identity),
                    None => parsed.dropped += 1,
                },
                _ => parsed.dropped += 1,
            }
        } else if let Some(draft) = draft.as_mut() {
            if !draft.pair(&key, value) {
                parsed.dropped += 1;
                draft.broken = true;
            }
        } else {
            parsed.dropped += 1;
        }
    }
    finish(&mut draft, &mut parsed);
    parsed
}

/// The file content; [`parse`] reads it back unchanged.
pub fn serialize(book: &Book) -> String {
    use config::quote;
    let mut out = format!("{HEADER}version = {VERSION}\n");
    if name_ok(&book.name) {
        out += &format!("name = {}\n", quote(&book.name));
    }
    if let Some(identity) = &book.identity {
        out += &format!("identity = \"{}\"\n", base32_encode(&identity.to_bytes()));
    }
    for device in book.devices.iter().take(MAX_DEVICES) {
        out += "\n[[device]]\n";
        out += &format!("name = {}\n", quote(&fit_name(&device.name)));
        out += &format!("level = \"{}\"\n", level_id(device.grant.level));
        let rights: Vec<String> = RIGHT_IDS
            .iter()
            .filter(|(right, _)| device.grant.rights.contains(*right))
            .map(|(_, id)| format!("\"{id}\""))
            .collect();
        out += &format!("rights = [{}]\n", rights.join(", "));
        if let Some(end) = device.grant.expires_at {
            out += &format!("expires = {}\n", end.min(i64::MAX as u64));
        }
        out += &format!("blocked = {}\n", device.blocked);
        out += &format!("paired = {}\n", device.paired.min(i64::MAX as u64));
        out += &format!("granted = {}\n", device.granted.min(i64::MAX as u64));
        if let Some(at) = device.last_contact {
            out += &format!("last_contact = {}\n", at.min(i64::MAX as u64));
        }
        out += &format!(
            "last_handshake = {}\n",
            device.last_handshake.min(i64::MAX as u64)
        );
        if device.kem_known > 0 {
            out += &format!("kem_known = {}\n", device.kem_known);
        }
        if let Some(key) = &device.security_key {
            out += &format!("security_key = \"{}\"\n", key.to_text());
        }
        out += &format!(
            "identity = \"{}\"\n",
            base32_encode(&device.identity.to_bytes())
        );
    }
    out
}

/// The real file. In tests: `None`.
pub fn default_path() -> Option<PathBuf> {
    crate::hosts::files::config_file(FILE_NAME)
}

/// Reads the file at `path`; a missing file holds nothing. The error is a text for the user.
pub fn load(path: &Path) -> Result<Parsed, String> {
    match crate::hosts::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => Ok(parse(&text)),
        Ok(None) => Ok(Parsed::default()),
        Err(err) => Err(crate::hosts::read_error(path, err)),
    }
}

/// Writes `book` (atomic, mode 600, folder 700). A file with something the rewrite would drop
/// is copied to a new `devices.toml.bak[.N]` first: `Ok(Some(notice))` then says so. A file
/// that cannot be read is never overwritten.
pub fn save(path: &Path, book: &Book) -> Result<Option<String>, String> {
    let mut notice = None;
    match crate::hosts::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) if parse(&text).dropped > 0 => {
            let backup = crate::formats::lossy_backup(path, text.as_bytes())
                .map_err(|(backup, err)| crate::hosts::write_error(&backup, err))?;
            notice = Some(fill(
                tr("The paired devices file had content Patina could not keep; the previous version was saved as {path}."),
                &[("path", &backup.display().to_string())],
            ));
        }
        Ok(_) => {}
        Err(err) => return Err(crate::hosts::read_error(path, err)),
    }
    config::write_atomic(path, |out| out.write_all(serialize(book).as_bytes()))
        .map_err(|err| crate::hosts::write_error(path, err))?;
    Ok(notice)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    /// Two device identities for the tests (generated once: a root signature takes a second).
    pub(crate) fn identities() -> &'static [patina_link::DeviceIdentity; 3] {
        static IDS: std::sync::OnceLock<[patina_link::DeviceIdentity; 3]> =
            std::sync::OnceLock::new();
        IDS.get_or_init(|| {
            std::thread::scope(|scope| {
                let made: Vec<_> = (0..3)
                    .map(|_| scope.spawn(|| patina_link::DeviceIdentity::generate(1).unwrap()))
                    .collect();
                let mut made = made.into_iter().map(|h| h.join().unwrap());
                [
                    made.next().unwrap(),
                    made.next().unwrap(),
                    made.next().unwrap(),
                ]
            })
        })
    }

    pub(crate) fn device(name: &str, identity: &PublicIdentity, level: TrustLevel) -> Device {
        Device {
            name: name.to_owned(),
            grant: Grant {
                level,
                rights: level.max_rights(),
                expires_at: (level == TrustLevel::Guest).then_some(u64::MAX / 4),
            },
            blocked: false,
            paired: 100,
            granted: 100,
            last_contact: None,
            last_handshake: 0,
            kem_known: 0,
            identity: identity.clone(),
            security_key: None,
        }
    }

    #[test]
    fn the_file_reads_back_as_written_and_holds_no_secret() {
        let ids = identities();
        let mut book = Book {
            name: "pc".into(),
            identity: Some(ids[0].public().clone()),
            devices: vec![device("Laptop", ids[1].public(), TrustLevel::Own)],
        };
        book.devices[0].grant.rights = Rights::VIEW.union(Rights::FILES);
        book.devices[0].grant.expires_at = Some(5000);
        book.devices[0].last_contact = Some(4000);
        book.devices[0].last_handshake = 1_766_100_000_123_456_789;
        book.devices[0].kem_known = 3;
        book.devices[0].security_key = Some(SecurityKey {
            handle: vec![7; 64],
            public: [4; 65],
        });
        let text = serialize(&book);
        assert!(text.contains("rights = [\"view\", \"files\"]"));
        let parsed = parse(&text);
        assert_eq!(parsed.dropped, 0, "{text:.300}");
        let back = &parsed.book.devices[0];
        assert_eq!(back.grant, book.devices[0].grant);
        assert_eq!(back.last_contact, Some(4000));
        assert_eq!(back.last_handshake, 1_766_100_000_123_456_789);
        assert_eq!(back.kem_known, 3);
        assert_eq!(back.security_key, book.devices[0].security_key);
        // A security key that does not read leaves the device out (never without its key).
        let cut = text.replace(&format!(":{}", "04".repeat(65)), ":04");
        assert_ne!(cut, text);
        assert!(parse(&cut).book.devices.is_empty());
        assert!(back.fingerprint().ct_eq(&ids[1].fingerprint()));
        assert_eq!(parsed.book.name, "pc");
        assert_eq!(serialize(&parsed.book), text);
        // No secret of either side is in the file.
        let secret = ids[0].secret_bytes();
        let hex: String = secret[..16].iter().map(|b| format!("{b:02X}")).collect();
        assert!(!text.contains(&base32_encode(&secret[..16])) && !text.contains(&hex));

        // Saved with mode 600; a broken device is dropped and backed up before a rewrite.
        let dir = TempDir::new();
        let path = dir.join(FILE_NAME);
        save(&path, &book).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let broken = text.replace("level = \"own\"", "level = \"root\"");
        std::fs::write(&path, &broken).unwrap();
        let parsed = load(&path).unwrap();
        assert!(parsed.book.devices.is_empty() && parsed.dropped > 0);
        assert!(save(&path, &parsed.book).unwrap().is_some());
        assert!(dir.join("devices.toml.bak").is_file());
        // A link at the next name is never followed, and no older backup is overwritten.
        let elsewhere = dir.join("elsewhere");
        std::os::unix::fs::symlink(&elsewhere, dir.join("devices.toml.bak.2")).unwrap();
        let first = std::fs::read(dir.join("devices.toml.bak")).unwrap();
        std::fs::write(&path, format!("{broken}# second\n")).unwrap();
        let parsed = load(&path).unwrap();
        let notice = save(&path, &parsed.book).unwrap().expect("backed up");
        assert!(notice.contains("devices.toml.bak.3"), "{notice}");
        assert_eq!(std::fs::read(dir.join("devices.toml.bak")).unwrap(), first);
        assert!(!elsewhere.exists());
        // A changed identity does not verify: the device is left out.
        let mut bytes = ids[2].public().to_bytes();
        bytes[100] ^= 1;
        let tampered = text.replace(
            &base32_encode(&ids[1].public().to_bytes()),
            &base32_encode(&bytes),
        );
        assert!(parse(&tampered).book.devices.is_empty());
        assert!(parse("version = 9\n").newer);
    }
}
