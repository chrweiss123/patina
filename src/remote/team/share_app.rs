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

use super::app::Job;
use super::ledger::Problem;
use super::share::{self, Body, Content, Done, Keys, Library, Op, Work};
use super::share_page::{Access, Candidate, FormKind, Notice, RelayRow, Request};
use super::trust::{Anchors, TrustSet};
use super::trust_page::NotNow;
use crate::i18n::tr;
use crate::library::layout::Kind as ItemKind;
use crate::{App, Message};

/// The relay library of every relay.
#[derive(Default)]
pub struct Shares {
    relays: BTreeMap<String, RelayShare>,
    /// New devices whose banners "Not now" hid (until Patina restarts).
    not_now: NotNow,
    /// The trust set per relay for the pages, with the log head and the anchors it was
    /// computed for (computing verifies signatures, so not on every refresh).
    trust: BTreeMap<String, TrustMemo>,
}

/// A trust set computed for the pages.
struct TrustMemo {
    head: patina_link::team::Hash,
    anchors: Vec<String>,
    set: TrustSet,
}

#[derive(Default)]
struct RelayShare {
    keys: Keys,
    library: Option<Library>,
    notice: Option<Notice>,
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

    /// Forgets a removed relay: its folder keys, library, notice and running job's result are
    /// dropped at once, so nothing of them reaches a relay added again under the same name.
    pub fn forget(&mut self, relay: &str) {
        self.relays.remove(relay);
        self.trust.remove(relay);
        self.not_now.retain(|name| name != relay);
    }

    /// Tests: whether anything of `relay` is kept (keys, library, notice, a job's result).
    #[cfg(test)]
    pub fn knows(&self, relay: &str) -> bool {
        self.relays.contains_key(relay)
    }

    /// Tests: whether "Not now" hid `member`'s banners on `relay`.
    #[cfg(test)]
    pub fn not_now_hidden(&self, relay: &str, member: &patina_link::team::MemberId) -> bool {
        self.not_now.hidden(relay, member)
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

/// What a finished sharing job leaves for the page: its result, or (`Err`) why it ended
/// without one. A limit that cut the job short is told as such – what verified is kept – (the
/// job itself ends `Ok` after a failed step): it replaces a notice that is no error, and is
/// added after an earlier error, which is never hidden by it.
pub(super) fn finished_job(done: Option<Done>, problem: Option<&Problem>) -> Result<Done, Notice> {
    match done {
        Some(mut done) => {
            if let Some(limit @ Problem::Limit(_)) = problem {
                let text = limit.message();
                done.notice = Some(match done.notice.take() {
                    // An earlier error (of the step itself) stays first; the limit is added
                    // unless that error is the limit already.
                    Some(n) if n.error && n.text.contains(&text) => n,
                    Some(n) if n.error => n.then(&text),
                    _ => Notice::plain(text, true),
                });
            }
            Ok(done)
        }
        None => {
            let text =
                problem.map_or_else(|| tr("The job broke off.").to_owned(), Problem::message);
            Err(Notice::plain(text, true))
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
            Request::NotNow { relay, member } => {
                self.library.relay.not_now.hide(&relay, member);
                self.relay_library_refresh();
                Task::none()
            }
            Request::Share {
                relay,
                folder,
                candidate,
            } => {
                let text = item_kind(candidate.kind)
                    .and_then(|kind| self.library_own_text(kind, &candidate.name));
                let Some(text) = text else {
                    let text = tr("It could not be read.").to_owned();
                    self.relay_library_notice(&relay, Notice::plain(text, true));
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
                        Notice::named(
                            tr("Added to your own items as “{name}”."),
                            &[("name", &name)],
                            false,
                        ),
                    ),
                    Err(e) => self.relay_library_notice(&relay, Notice::plain(e, true)),
                }
                Task::none()
            }
        }
    }

    fn relay_library_notice(&mut self, relay: &str, notice: Notice) {
        self.library
            .relay
            .relays
            .entry(relay.to_owned())
            .or_default()
            .notice = Some(notice);
        self.relay_library_refresh();
    }

    /// Starts a sharing job for `relay` (unless one of its jobs runs).
    fn relay_library_start(&mut self, name: String, op: Op) -> Task<Message> {
        let rules = crate::remote::paths::policy::RemoteRules::current();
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
        let Some((job, lost)) = self.remote_paths.team.start(relay, store, Job::Share(work)) else {
            return Task::none();
        };
        share.out = Some(out);
        share.notice = None;
        self.remote_team_refresh();
        self.relay_library_refresh();
        Task::perform(crate::updater::blocking(job), move |r| {
            Message::RemotePaths(crate::remote::paths::app::Msg::Team(r.unwrap_or(lost)))
        })
    }

    /// A job of `relay`'s management came back: a sharing job's result is taken over.
    pub(crate) fn relay_library_finished(&mut self, relay: &str) {
        // Why a job ended before its sharing step (no connection, refused, keyring), or that
        // it stopped at its time or byte limit.
        let problem = self
            .remote_paths
            .team
            .slot(relay)
            .and_then(|s| s.problem.clone());
        if let Some(share) = self.library.relay.relays.get_mut(relay) {
            if let Some(out) = share.out.take() {
                let done = out.lock().ok().and_then(|mut d| d.take());
                match finished_job(done, problem.as_ref()) {
                    Ok(done) => share.take(done),
                    Err(notice) => share.notice = Some(notice),
                }
            }
        }
        self.relay_library_refresh();
    }

    /// How this device sees the members of `relay` now (`None`: no verified log or no
    /// membership yet). Computed again only when the log head or the paired devices that
    /// count changed.
    pub(crate) fn relay_trust(&mut self, relay: &str) -> Option<TrustSet> {
        let slot = self.remote_paths.team.slot(relay)?;
        let (ledger, me) = (slot.ledger.as_ref()?, slot.me?);
        let state = ledger.state();
        let anchors = Anchors::of(self.remote_devices.registry());
        let prints: Vec<String> = anchors
            .devices
            .iter()
            .map(|a| a.fingerprint.short())
            .collect();
        let memo = &mut self.library.relay.trust;
        if let Some(m) = memo.get(relay) {
            if m.head == state.head() && m.anchors == prints {
                return Some(m.set.clone());
            }
        }
        let set = TrustSet::compute(state, &me, &anchors);
        memo.insert(
            relay.to_owned(),
            TrustMemo {
                head: state.head(),
                anchors: prints,
                set: set.clone(),
            },
        );
        Some(set)
    }

    /// The "Relay library" sections show the relays as they are now.
    pub(crate) fn relay_library_refresh(&mut self) {
        let relays = crate::remote::paths::policy::RemoteRules::current()
            .effective(&self.remote_paths.paths.relays);
        let names: Vec<String> = relays.iter().map(|r| r.name.clone()).collect();
        self.library
            .relay
            .relays
            .retain(|name, _| names.contains(name));
        self.library
            .relay
            .not_now
            .retain(|name| names.iter().any(|n| n == name));
        self.library
            .relay
            .trust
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
            let library = share.and_then(|s| s.library.as_ref());
            let new_devices = self.library.relay.not_now.filter(
                &name,
                library.map(|l| l.new_devices.clone()).unwrap_or_default(),
            );
            rows.push(RelayRow {
                // The set the library's banners were made with, so both agree (Sync brings
                // them up to date).
                trust: library.map(|l| l.trust.clone()).unwrap_or_default(),
                new_devices,
                first_steps: library.is_some_and(|l| l.pair_hint && l.admin),
                busy: relays
                    .iter()
                    .any(|r| r.name == name && self.remote_paths.team.busy(r)),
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
