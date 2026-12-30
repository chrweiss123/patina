// SPDX-License-Identifier: GPL-3.0-or-later
//! The remote access in the evidence log: every pairing, connection, decision, rights change,
//! block and end, on both sides (the target writes what it decided, the initiator what it was
//! granted). One log per run of Patina, `remote-access-<time>.log` in the recording folder, in
//! the evidence log format (`evidence/format.rs`): a header naming "Remote access" as its pane
//! and one note per event. It is listed, searched, exported and cleaned up with the recordings.
//!
//! Notes are fixed English texts plus the device's name and the start of its fingerprint;
//! never a key, a pair secret or a pairing code.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

use patina_link::{Fingerprint, Rights, TrustLevel};

use super::policy::{level_id, right_names};
use crate::modules::case::evidence::format::{header_text, write_record, Header, Record};
use crate::modules::case::evidence::Context;

/// Which way a connection goes, seen from this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Another device connects to this one (this one decides).
    Incoming,
    /// This device connects to another one.
    Outgoing,
}

/// A device as the log names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Who {
    pub name: String,
    pub fingerprint: Fingerprint,
}

/// One event of the remote access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    IdentityCreated,
    DeviceKeyRotated,
    /// The static KEM key was renewed (every paired device held the previous one).
    KemKeyRenewed,
    Paired {
        who: Who,
        level: TrustLevel,
    },
    PairingAborted {
        why: &'static str,
    },
    Connected {
        who: Who,
        side: Side,
        route: String,
    },
    /// Access was granted (incoming: by this device; outgoing: by the other one).
    Granted {
        who: Who,
        side: Side,
        rights: Rights,
        expires_at: Option<u64>,
        confirmed: bool,
    },
    Refused {
        who: Who,
        side: Side,
        why: &'static str,
    },
    RightsChanged {
        who: Who,
        side: Side,
        level: TrustLevel,
        rights: Rights,
        expires_at: Option<u64>,
    },
    Blocked {
        who: Who,
    },
    Unblocked {
        who: Who,
    },
    Removed {
        who: Who,
    },
    /// A security key was set up for the device (`true`) or taken off it.
    SecurityKey {
        who: Who,
        set: bool,
    },
    Ended {
        who: Who,
        side: Side,
        why: &'static str,
    },
    /// Live sharing: a share, a viewer, a typing release or its end (a fixed English sentence
    /// of `remote/share/hub.rs` with names and titles, never a code).
    Sharing {
        text: String,
    },
}

fn rights_ids(rights: Rights) -> String {
    let ids: Vec<&str> = [
        (Rights::VIEW, "view"),
        (Rights::TYPE, "type"),
        (Rights::EXISTING_SESSIONS, "existing sessions"),
        (Rights::NEW_SESSIONS, "new sessions"),
        (Rights::FILES, "files"),
    ]
    .into_iter()
    .filter(|(right, _)| rights.contains(*right))
    .map(|(_, id)| id)
    .collect();
    debug_assert_eq!(right_names().len(), 5);
    if ids.is_empty() {
        "none".to_owned()
    } else {
        ids.join(", ")
    }
}

fn until(expires_at: Option<u64>) -> String {
    match expires_at {
        Some(end) => format!(
            " until {}",
            crate::modules::case::evidence::format::stamp(end.saturating_mul(1000))
        ),
        None => String::new(),
    }
}

fn side(side: Side) -> &'static str {
    match side {
        Side::Incoming => "incoming",
        Side::Outgoing => "outgoing",
    }
}

impl Who {
    fn shown(&self) -> String {
        format!(
            "“{}” ({})",
            crate::cleantext::one_line_max(&self.name, 40),
            self.fingerprint.short()
        )
    }
}

impl Event {
    /// The note text (English, one line).
    pub fn text(&self) -> String {
        let text = match self {
            Event::IdentityCreated => "remote access: identity of this device created".to_owned(),
            Event::DeviceKeyRotated => {
                "remote access: device key renewed, signed by the root key".to_owned()
            }
            Event::KemKeyRenewed => {
                "remote access: key exchange key renewed, the one before it is deleted".to_owned()
            }
            Event::Paired { who, level } => format!(
                "remote access: paired with {} as {}",
                who.shown(),
                level_id(*level)
            ),
            Event::PairingAborted { why } => format!("remote access: pairing aborted: {why}"),
            Event::Connected {
                who,
                side: s,
                route,
            } => format!(
                "remote access: {} connection {} {} via {}",
                side(*s),
                if *s == Side::Incoming { "from" } else { "to" },
                who.shown(),
                crate::cleantext::one_line_max(route, 60)
            ),
            Event::Granted {
                who,
                side: s,
                rights,
                expires_at,
                confirmed,
            } => format!(
                "remote access: {} {} granted {}{}{}",
                side(*s),
                who.shown(),
                rights_ids(*rights),
                until(*expires_at),
                if *confirmed {
                    " (confirmed by the user)"
                } else {
                    ""
                }
            ),
            Event::Refused { who, side: s, why } => {
                format!("remote access: {} {} refused: {why}", side(*s), who.shown())
            }
            Event::RightsChanged {
                who,
                side: s,
                level,
                rights,
                expires_at,
            } => format!(
                "remote access: {} rights of {} changed: {}, {}{}",
                side(*s),
                who.shown(),
                level_id(*level),
                rights_ids(*rights),
                until(*expires_at)
            ),
            Event::Blocked { who } => format!("remote access: {} blocked", who.shown()),
            Event::Unblocked { who } => format!("remote access: {} unblocked", who.shown()),
            Event::Removed { who } => format!("remote access: {} removed", who.shown()),
            Event::SecurityKey { who, set } => format!(
                "remote access: security key {} {}",
                if *set { "set up for" } else { "taken off" },
                who.shown()
            ),
            Event::Ended { who, side: s, why } => format!(
                "remote access: {} connection with {} ended: {why}",
                side(*s),
                who.shown()
            ),
            Event::Sharing { text } => format!(
                "remote access: sharing: {}",
                crate::cleantext::one_line_max(text, 300)
            ),
        };
        crate::cleantext::one_line(&text)
    }
}

/// The log of this run (created with the first event).
#[derive(Debug, Default)]
pub struct Log {
    /// The recording folder (`None`: nothing is written, as in tests without one).
    folder: Option<PathBuf>,
    file: Option<(File, PathBuf)>,
    /// Events written (tests).
    pub written: Vec<String>,
}

impl Log {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            ..Self::default()
        }
    }

    /// Another recording folder (the settings changed): the next event starts a new log there.
    pub fn set_folder(&mut self, folder: Option<PathBuf>) {
        if self.folder != folder {
            self.folder = folder;
            self.file = None;
        }
    }

    /// Writes `event` now. A failure is logged and does not stop the remote access.
    pub fn record(&mut self, event: &Event) {
        let at = crate::clock::now_millis();
        let text = event.text();
        self.written.push(text.clone());
        if self.written.len() > 1000 {
            self.written.remove(0);
        }
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let mut out = String::new();
        if self.file.is_none() {
            let name = crate::recorder::file_name("remote-access", at / 1000);
            match crate::recorder::create_file(&folder, &name) {
                Ok(file) => {
                    out = header_text(&Header::new(
                        at,
                        &Context {
                            pane: Some("Remote access".to_owned()),
                            host: None,
                            user: None,
                        },
                    ));
                    self.file = Some(file);
                }
                Err(error) => {
                    log::warn!("remote access: evidence log not written: {error}");
                    return;
                }
            }
        }
        write_record(&Record::Note { at, text }, &mut out);
        if let Some((file, path)) = self.file.as_mut() {
            if let Err(error) = file.write_all(out.as_bytes()) {
                log::warn!(
                    "remote access: evidence log {} not written: {error}",
                    path.display()
                );
                self.file = None;
            }
        }
    }

    /// The file written to (tests).
    #[cfg(test)]
    pub fn path(&self) -> Option<&std::path::Path> {
        self.file.as_ref().map(|(_, path)| path.as_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    #[test]
    fn events_are_notes_of_an_evidence_log_without_secrets() {
        let dir = TempDir::new();
        let mut log = Log::new(Some(dir.join("logs")));
        let who = Who {
            name: "Laptop\nfake line".into(),
            fingerprint: Fingerprint([0xAB; 32]),
        };
        log.record(&Event::Connected {
            who: who.clone(),
            side: Side::Incoming,
            route: "relay home".into(),
        });
        log.record(&Event::Granted {
            who: who.clone(),
            side: Side::Incoming,
            rights: Rights::VIEW.union(Rights::TYPE),
            expires_at: Some(1_767_225_600),
            confirmed: true,
        });
        log.record(&Event::Blocked { who });
        let path = log.path().unwrap().to_owned();
        assert!(crate::recorder::is_recording_name(
            &path.file_name().unwrap().to_string_lossy()
        ));
        let read = crate::modules::case::evidence::store::read_log(&path).unwrap();
        assert_eq!(read.header.pane.as_deref(), Some("Remote access"));
        let notes: Vec<_> = read
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Note { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 3);
        assert!(notes[0].contains("incoming connection from “Laptop fake line” (ABAB ABAB"));
        assert!(notes[1].contains("granted view, type until 2026-01-01T00:00:00.000Z (confirmed"));
        assert!(notes[2].ends_with("blocked"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
