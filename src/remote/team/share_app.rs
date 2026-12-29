// SPDX-License-Identifier: GPL-3.0-or-later
//! The team library source "Relay" in the running window: per relay the unwrapped folder keys
//! (memory only), the last library a job brought, its notice and the conflict marks; the
//! requests of the "Relay library" sections. Every network step runs as a job of the relay's
//! management ([`super::app::Job::Share`]), so it never runs beside a management change of the
//! same relay.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use iced::Task;
use patina_link::team::crypto::Kind;
use patina_link::team::FolderId;
use zeroize::Zeroizing;

use super::app::{Job, Returned};
use super::share::{self, Body, Content, Done, Keys, Library, Op, Work};
use super::share_page::{Access, Candidate, FormKind, RelayRow, Request};
use crate::i18n::{fill, tr};
use crate::library::layout::Kind as ItemKind;
use crate::{App, Message};

/// The relay library of every relay.
#[derive(Default)]
pub struct Shares {
    relays: BTreeMap<String, RelayShare>,
}

#[derive(Default)]
struct RelayShare {
    keys: Keys,
    library: Option<Library>,
    notice: Option<(String, bool)>,
    conflicts: BTreeSet<FolderId>,
    /// Where the running job leaves its result.
    out: Option<Arc<Mutex<Option<Done>>>>,
}

impl Shares {
    /// Tests: a relay's library as a job would have brought it.
    #[cfg(test)]
    pub fn set_library(&mut self, relay: &str, library: Library) {
        self.relays.entry(relay.to_owned()).or_default().library = Some(library);
    }
}

impl RelayShare {
    /// Takes over what a job brought.
    fn take(&mut self, done: Done) {
        self.keys = done.keys;
        if done.library.is_some() {
            self.library = done.library;
        }
        self.notice = done.notice;
        if let Some(folder) = done.conflict {
            self.conflicts.insert(folder);
        }
    }
}

fn item_kind(kind: Kind) -> Option<ItemKind> {
    match kind {
        Kind::Snippet => Some(ItemKind::Snippet),
        Kind::Runbook => Some(ItemKind::Runbook),
        Kind::Other => None,
    }
}

impl App {
    /// A request of the "Relay library" sections.
    pub(crate) fn relay_library_request(&mut self, request: Request) -> Task<Message> {
        match request {
            Request::Candidates => {
                let candidates: Vec<Candidate> = self
                    .library_own_names()
                    .into_iter()
                    .map(|(kind, name)| Candidate {
                        kind: match kind {
                            ItemKind::Runbook => Kind::Runbook,
                            _ => Kind::Snippet,
                        },
                        name,
                    })
                    .collect();
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.library.relay.candidates = candidates;
                    dialog.library.relay.trim();
                }
                Task::none()
            }
            Request::Sync(relay) => {
                if let Some(share) = self.library.relay.relays.get_mut(&relay) {
                    share.conflicts.clear();
                }
                self.relay_library_start(relay, Op::Sync)
            }
            Request::Op(relay, op) => self.relay_library_start(relay, op),
            Request::Share {
                relay,
                folder,
                candidate,
            } => {
                let text = item_kind(candidate.kind)
                    .and_then(|kind| self.library_own_text(kind, &candidate.name));
                let Some(text) = text else {
                    self.relay_library_notice(&relay, tr("It could not be read.").to_owned(), true);
                    return Task::none();
                };
                // The folder holds it already (same kind and name): a new version of it.
                let base = self
                    .library
                    .relay
                    .relays
                    .get(&relay)
                    .and_then(|s| s.library.as_ref())
                    .and_then(|l| {
                        l.items.iter().find(|i| {
                            i.folder == folder
                                && matches!(&i.content, Content::Open { kind, name, .. }
                                    if *kind == candidate.kind && *name == candidate.name)
                        })
                    })
                    .map(|i| (i.object, i.version));
                let op = Op::Put {
                    folder,
                    base,
                    kind: candidate.kind,
                    name: candidate.name,
                    body: Body(Zeroizing::new(text.into_bytes())),
                };
                self.relay_library_start(relay, op)
            }
            Request::Take { relay, object } => {
                let found = self
                    .library
                    .relay
                    .relays
                    .get(&relay)
                    .and_then(|s| s.library.as_ref())
                    .and_then(|l| l.items.iter().find(|i| i.object == object))
                    .and_then(|i| match &i.content {
                        Content::Open { kind, name, body } => {
                            Some((*kind, name.clone(), body.clone()))
                        }
                        _ => None,
                    });
                let Some((kind, name, body)) = found else {
                    return Task::none();
                };
                let text = std::str::from_utf8(&body.0).ok().map(str::to_owned);
                let result = match (item_kind(kind), text) {
                    (Some(kind), Some(text)) => {
                        let text = Zeroizing::new(text);
                        self.library_add_own(kind, &name, &text)
                    }
                    _ => Err(tr("It could not be added to your own items.").to_owned()),
                };
                match result {
                    Ok(name) => self.relay_library_notice(
                        &relay,
                        fill(
                            tr("Added to your own items as “{name}”."),
                            &[("name", &name)],
                        ),
                        false,
                    ),
                    Err(e) => self.relay_library_notice(&relay, e, true),
                }
                Task::none()
            }
        }
    }

    fn relay_library_notice(&mut self, relay: &str, text: String, error: bool) {
        self.library
            .relay
            .relays
            .entry(relay.to_owned())
            .or_default()
            .notice = Some((text, error));
        self.relay_library_refresh();
    }

    /// Starts a sharing job for `relay` (unless one of its jobs runs).
    fn relay_library_start(&mut self, name: String, op: Op) -> Task<Message> {
        let rules = crate::policy::current().remote.clone();
        let Some(relay) = rules
            .effective(&self.remote_paths.paths.relays)
            .into_iter()
            .find(|r| r.name == name)
        else {
            return Task::none();
        };
        if rules.check_relay(&relay).is_err() {
            return Task::none();
        }
        let share = self.library.relay.relays.entry(name.clone()).or_default();
        let out = Arc::new(Mutex::new(None));
        let work = Work {
            op,
            keys: share.keys.clone(),
            anchors: Arc::new(super::trust::Anchors::of(self.remote_devices.registry())),
            out: Arc::clone(&out),
        };
        let store = Arc::clone(&self.remote_paths.store);
        let Some(job) = self.remote_paths.team.start(relay, store, Job::Share(work)) else {
            return Task::none();
        };
        share.out = Some(out);
        share.notice = None;
        self.remote_team_refresh();
        self.relay_library_refresh();
        Task::perform(crate::updater::blocking(job), move |r| {
            let done = r.unwrap_or_else(|_| (name, Returned(Arc::new(Mutex::new(None)))));
            Message::RemotePaths(crate::remote::paths::app::Msg::Team(done))
        })
    }

    /// A job of `relay`'s management came back: a sharing job's result is taken over.
    pub(crate) fn relay_library_finished(&mut self, relay: &str) {
        // Why a job ended before its sharing step (no connection, refused, keyring).
        let problem = self
            .remote_paths
            .team
            .slot(relay)
            .and_then(|s| s.problem.as_ref())
            .map(|p| p.message());
        if let Some(share) = self.library.relay.relays.get_mut(relay) {
            if let Some(out) = share.out.take() {
                let done = out.lock().ok().and_then(|mut d| d.take());
                match done {
                    Some(done) => share.take(done),
                    None => {
                        let text = problem.unwrap_or_else(|| tr("The job broke off.").to_owned());
                        share.notice = Some((text, true));
                    }
                }
            }
        }
        self.relay_library_refresh();
    }

    /// The "Relay library" sections show the relays as they are now.
    pub(crate) fn relay_library_refresh(&mut self) {
        let names: Vec<String> = crate::policy::current()
            .remote
            .effective(&self.remote_paths.paths.relays)
            .into_iter()
            .map(|r| r.name)
            .collect();
        self.library
            .relay
            .relays
            .retain(|name, _| names.contains(name));
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        let page = &mut dialog.library.relay;
        let rights_for = page
            .form
            .as_ref()
            .filter(|f| f.kind == FormKind::Rights)
            .and_then(|f| f.folder.map(|folder| (f.relay.clone(), folder)));
        let mut rows = Vec::new();
        for name in names {
            let slot = self.remote_paths.team.slot(&name);
            let access = match slot.and_then(|s| s.status.as_ref().map(|st| (s, st))) {
                None => Access::Unknown,
                Some((slot, _)) if share::can_share(slot) => Access::Ready,
                Some((_, status))
                    if status.team
                        && status.membership == patina_link::team::wire::Membership::Active =>
                {
                    Access::NoSharing
                }
                // No team, or not (yet) a member: nothing to share here.
                Some(_) => continue,
            };
            let share = self.library.relay.relays.get(&name);
            let rights = match (&rights_for, slot) {
                (Some((relay, folder)), Some(slot)) if *relay == name => {
                    match (&slot.ledger, &slot.me) {
                        (Some(ledger), Some(me)) => share::rights_rows(ledger.state(), me, folder),
                        _ => Vec::new(),
                    }
                }
                _ => Vec::new(),
            };
            rows.push(RelayRow {
                busy: slot.is_some_and(|s| s.busy),
                access,
                notice: share.and_then(|s| s.notice.clone()),
                library: share.and_then(|s| s.library.clone()),
                conflicts: share.map(|s| s.conflicts.clone()).unwrap_or_default(),
                rights,
                name,
            });
        }
        page.relays = rows;
        page.trim();
    }
}
