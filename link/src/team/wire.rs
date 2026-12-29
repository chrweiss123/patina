//! The bodies of the relay frames `Team { id, body }` (device → relay) and
//! `TeamReply { id, body }` (relay → device): canonical encoding, strict decoding with caps.

use super::code::{AdminCode, ADMIN_CODE_CHARS};
use super::crypto::Envelope;
use super::entry::{Entry, Proposal, MAX_ENTRY_LEN};
use super::state::{State, TeamError};
use super::types::Status;
use super::types::{read_name, read_opt, Features, FolderId, Hash, MemberId, ObjectId, Role};
use crate::error::{Error, Result};
use crate::wire::{Reader, Writer};
use zeroize::Zeroizing;

/// Largest body of a team frame (fits a relay frame of 128 KiB with room for the header).
pub const MAX_BODY_LEN: usize = 120 * 1024;
/// Most entries in one log page.
pub const MAX_PAGE_ENTRIES: usize = 256;
/// Most devices in one pending list.
pub const MAX_PENDING: usize = 1000;
/// Most objects in one list page.
pub const MAX_LIST: usize = 2048;
/// Longest invitation code in [`Request::AppendInvite`].
pub const MAX_INVITE_CODE_LEN: usize = 64;

/// An invitation code made by the inviting device (the format of `patina-relay invite`: 32
/// characters of its base32 alphabet, dashes and spaces allowed), wiped when dropped and never
/// shown by `Debug`. The relay keeps only its hash.
#[derive(Clone, PartialEq, Eq)]
pub struct InviteCode(Zeroizing<String>);

impl std::fmt::Debug for InviteCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InviteCode(..)")
    }
}

impl InviteCode {
    /// Wraps a code: printable ASCII, at most [`MAX_INVITE_CODE_LEN`] bytes. (Whether it is a
    /// valid code is the relay's check.)
    pub fn new(text: &str) -> Option<Self> {
        (text.len() <= MAX_INVITE_CODE_LEN
            && text.bytes().all(|b| b.is_ascii_graphic() || b == b' '))
        .then(|| Self(Zeroizing::new(text.to_string())))
    }

    /// The code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A request of a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The own membership, the log head and (for approvers) the queue length.
    Status,
    /// Log entries from `from_seq` on, at most about `max_bytes` (at least one entry).
    GetLog {
        /// First seq wanted.
        from_seq: u64,
        /// Size budget of the page.
        max_bytes: u32,
    },
    /// Appends an actor-signed entry; with the one-time admin code for `Genesis` and
    /// `AdminByCode`.
    Append {
        /// The entry without the relay signature.
        proposal: Proposal,
        /// The one-time admin code (sent in its canonical form).
        admin_code: Option<AdminCode>,
    },
    /// The queue of waiting devices (approvers only).
    Pending,
    /// The objects of a folder (READ), in id order after `after`.
    List {
        /// The folder.
        folder: FolderId,
        /// Continue after this object id (paging).
        after: Option<ObjectId>,
    },
    /// One object (READ).
    Get {
        /// The folder.
        folder: FolderId,
        /// The object.
        object: ObjectId,
    },
    /// Stores a new version (WRITE, SHARE_STORAGE, current epoch, no rekey pending):
    /// `envelope.version` must be `base_version + 1` (`base_version` 0 = a new object).
    Put {
        /// The sealed object.
        envelope: Envelope,
        /// The version the writer started from.
        base_version: u64,
    },
    /// Deletes an object (WRITE) if it still has `base_version`.
    Delete {
        /// The folder.
        folder: FolderId,
        /// The object.
        object: ObjectId,
        /// The version the deleter saw.
        base_version: u64,
    },
    /// Appends an `Invite` entry together with the invitation's code, which the inviting
    /// Admin's device made: the relay stores only its hash (as `patina-relay invite` does) and
    /// the log records id, name, expiry and uses. Other actions are refused here.
    AppendInvite {
        /// The entry (action `Invite`) without the relay signature.
        proposal: Proposal,
        /// The invitation code.
        code: InviteCode,
    },
}

/// Where a device stands at the relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Membership {
    /// No team yet, or the key is not known to the team.
    None = 0,
    /// Waiting for approval.
    Pending = 1,
    /// Active member.
    Active = 2,
    /// Blocked.
    Blocked = 3,
    /// Removed.
    Removed = 4,
}

/// The answer to [`Request::Status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusReply {
    /// Whether the team exists (genesis applied).
    pub team: bool,
    /// The asking device's membership.
    pub membership: Membership,
    /// Its role (Active or Blocked members).
    pub role: Option<Role>,
    /// Its features.
    pub features: Features,
    /// seq of the next entry.
    pub next_seq: u64,
    /// Hash of the last entry (genesis link before genesis).
    pub head: Hash,
    /// Waiting devices (0 for non-approvers).
    pub pending: u32,
}

/// A device in the approval queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDevice {
    /// Its access key verifier.
    pub member: MemberId,
    /// The name it gave.
    pub name: String,
    /// When it asked (unix seconds).
    pub since: u64,
}

/// One object of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectInfo {
    /// The object.
    pub object: ObjectId,
    /// Its current version.
    pub version: u64,
    /// The key epoch it is sealed with.
    pub epoch: u32,
    /// Its sealed size.
    pub size: u32,
}

/// Why the relay refused a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyError {
    /// Role, rights or features do not allow it.
    NotAuthorized,
    /// The proposal does not continue the head: sign again on this head.
    Stale {
        /// seq of the next entry.
        next_seq: u64,
        /// The head hash.
        head: Hash,
    },
    /// The object changed meanwhile (or exists): store a conflict copy instead.
    Conflict {
        /// Its version now.
        current_version: u64,
    },
    /// Above the object or body limit.
    TooLarge,
    /// The relay's storage or the folder's object count is full.
    QuotaExceeded,
    /// The folder waits for a new key epoch.
    NeedsRekey,
    /// The device is blocked.
    Blocked,
    /// The device waits for approval.
    Pending,
    /// The device is not an Active member.
    NotActive,
    /// The request does not parse.
    Malformed,
    /// Something failed on the relay.
    Internal,
    /// No such object.
    NotFound,
    /// The team rules refused the entry.
    Rejected(TeamError),
    /// The admin code is wrong or used up.
    BadCode,
    /// Too many failed attempts; try later.
    Throttled,
    /// The relay has no team yet.
    NoTeam,
}

/// An answer of the relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// See [`StatusReply`].
    Status(StatusReply),
    /// Log entries in order.
    LogPage {
        /// The entries.
        entries: Vec<Entry>,
        /// More entries follow.
        more: bool,
    },
    /// The entry is in the log.
    Appended {
        /// Its seq.
        seq: u64,
        /// Its hash (the new head).
        hash: Hash,
    },
    /// The approval queue.
    PendingList(Vec<PendingDevice>),
    /// A page of objects.
    Objects {
        /// The objects.
        items: Vec<ObjectInfo>,
        /// More objects follow.
        more: bool,
    },
    /// One object.
    Object(Envelope),
    /// Stored as this version.
    Stored {
        /// The new version.
        version: u64,
    },
    /// Deleted.
    Deleted,
    /// Refused.
    Error(ReplyError),
}

impl StatusReply {
    /// The status of `member` as the relay sees it: `waiting` = the key is in the approval
    /// queue, `queue_len` = the queue's length (reported to approvers only).
    pub fn of(state: &State, member: &MemberId, waiting: bool, queue_len: u32) -> Self {
        let membership = match state.status_of(member) {
            Some(Status::Active) => Membership::Active,
            Some(Status::Blocked) => Membership::Blocked,
            Some(Status::Removed) => Membership::Removed,
            None if waiting => Membership::Pending,
            None => Membership::None,
        };
        Self {
            team: state.is_active(),
            membership,
            role: state.role_of(member),
            features: state.features_of(member),
            next_seq: state.next_seq(),
            head: state.head(),
            pending: if state.can_approve(member) {
                queue_len
            } else {
                0
            },
        }
    }
}

impl ReplyError {
    /// The answer to a refused `Append`: a proposal that does not continue the head gets
    /// `Stale` with the current head (the client signs again), everything else its rule.
    pub fn for_append(e: TeamError, state: &State) -> Self {
        match e {
            TeamError::BadLink => ReplyError::Stale {
                next_seq: state.next_seq(),
                head: state.head(),
            },
            e => e.into(),
        }
    }
}

impl From<TeamError> for ReplyError {
    fn from(e: TeamError) -> Self {
        match e {
            TeamError::NotAuthorized => ReplyError::NotAuthorized,
            TeamError::NotActive => ReplyError::NotActive,
            TeamError::NeedsRekey => ReplyError::NeedsRekey,
            e => ReplyError::Rejected(e),
        }
    }
}

fn check_len(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_BODY_LEN {
        Err(Error::TooLarge)
    } else {
        Ok(())
    }
}

fn read_count(r: &mut Reader<'_>, max: usize, what: &'static str) -> Result<usize> {
    let n = usize::from(r.u16(what)?);
    if n > max {
        return Err(Error::TooLarge);
    }
    Ok(n)
}

fn write_count(w: &mut Writer, n: usize) {
    w.u16(u16::try_from(n).unwrap_or(u16::MAX));
}

fn write_bool(w: &mut Writer, v: bool) {
    w.u8(u8::from(v));
}

fn read_bool(r: &mut Reader<'_>, what: &'static str) -> Result<bool> {
    super::types::read_bool(r, what)
}

impl Request {
    /// The canonical encoding.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Request::Status => {
                w.u8(1);
            }
            Request::GetLog {
                from_seq,
                max_bytes,
            } => {
                w.u8(2).u64(*from_seq).u32(*max_bytes);
            }
            Request::Append {
                proposal,
                admin_code,
            } => {
                w.u8(3).bytes(&proposal.encode());
                match admin_code {
                    None => {
                        w.u8(0);
                    }
                    Some(c) => {
                        w.u8(1).str(c.as_str());
                    }
                }
            }
            Request::Pending => {
                w.u8(4);
            }
            Request::List { folder, after } => {
                w.u8(5).raw(folder);
                match after {
                    None => {
                        w.u8(0);
                    }
                    Some(a) => {
                        w.u8(1).raw(a);
                    }
                }
            }
            Request::Get { folder, object } => {
                w.u8(6).raw(folder).raw(object);
            }
            Request::Put {
                envelope,
                base_version,
            } => {
                w.u8(7);
                envelope.write(&mut w);
                w.u64(*base_version);
            }
            Request::Delete {
                folder,
                object,
                base_version,
            } => {
                w.u8(8).raw(folder).raw(object).u64(*base_version);
            }
            Request::AppendInvite { proposal, code } => {
                w.u8(9).bytes(&proposal.encode()).str(code.as_str());
            }
        }
        w.finish()
    }

    /// Strict decoding (at most [`MAX_BODY_LEN`] bytes, nothing trailing).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        check_len(bytes)?;
        let mut r = Reader::new(bytes);
        let req = match r.u8("request")? {
            1 => Request::Status,
            2 => Request::GetLog {
                from_seq: r.u64("from_seq")?,
                max_bytes: r.u32("max_bytes")?,
            },
            3 => Request::Append {
                proposal: Proposal::decode(r.bytes(MAX_ENTRY_LEN, "proposal")?)?,
                admin_code: read_opt(&mut r, "admin code", |r| {
                    AdminCode::from_canonical(r.str(ADMIN_CODE_CHARS, "admin code")?)
                        .ok_or(Error::Malformed("admin code"))
                })?,
            },
            4 => Request::Pending,
            5 => Request::List {
                folder: r.array::<16>("folder")?,
                after: read_opt(&mut r, "after", |r| r.array::<16>("after"))?,
            },
            6 => Request::Get {
                folder: r.array::<16>("folder")?,
                object: r.array::<16>("object")?,
            },
            7 => Request::Put {
                envelope: Envelope::read(&mut r)?,
                base_version: r.u64("base_version")?,
            },
            8 => Request::Delete {
                folder: r.array::<16>("folder")?,
                object: r.array::<16>("object")?,
                base_version: r.u64("base_version")?,
            },
            9 => Request::AppendInvite {
                proposal: Proposal::decode(r.bytes(MAX_ENTRY_LEN, "proposal")?)?,
                code: InviteCode::new(r.str(MAX_INVITE_CODE_LEN, "invite code")?)
                    .ok_or(Error::Malformed("invite code"))?,
            },
            _ => return Err(Error::Malformed("request tag")),
        };
        r.finish("request")?;
        Ok(req)
    }
}

impl ReplyError {
    fn write(&self, w: &mut Writer) {
        match self {
            ReplyError::NotAuthorized => {
                w.u8(1);
            }
            ReplyError::Stale { next_seq, head } => {
                w.u8(2).u64(*next_seq).raw(head);
            }
            ReplyError::Conflict { current_version } => {
                w.u8(3).u64(*current_version);
            }
            ReplyError::TooLarge => {
                w.u8(4);
            }
            ReplyError::QuotaExceeded => {
                w.u8(5);
            }
            ReplyError::NeedsRekey => {
                w.u8(6);
            }
            ReplyError::Blocked => {
                w.u8(7);
            }
            ReplyError::Pending => {
                w.u8(8);
            }
            ReplyError::NotActive => {
                w.u8(9);
            }
            ReplyError::Malformed => {
                w.u8(10);
            }
            ReplyError::Internal => {
                w.u8(11);
            }
            ReplyError::NotFound => {
                w.u8(12);
            }
            ReplyError::Rejected(e) => {
                w.u8(13).u8(e.code());
            }
            ReplyError::BadCode => {
                w.u8(14);
            }
            ReplyError::Throttled => {
                w.u8(15);
            }
            ReplyError::NoTeam => {
                w.u8(16);
            }
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok(match r.u8("error")? {
            1 => ReplyError::NotAuthorized,
            2 => ReplyError::Stale {
                next_seq: r.u64("next_seq")?,
                head: r.array::<48>("head")?,
            },
            3 => ReplyError::Conflict {
                current_version: r.u64("version")?,
            },
            4 => ReplyError::TooLarge,
            5 => ReplyError::QuotaExceeded,
            6 => ReplyError::NeedsRekey,
            7 => ReplyError::Blocked,
            8 => ReplyError::Pending,
            9 => ReplyError::NotActive,
            10 => ReplyError::Malformed,
            11 => ReplyError::Internal,
            12 => ReplyError::NotFound,
            13 => ReplyError::Rejected(
                TeamError::from_code(r.u8("rule")?).ok_or(Error::Malformed("rule"))?,
            ),
            14 => ReplyError::BadCode,
            15 => ReplyError::Throttled,
            16 => ReplyError::NoTeam,
            _ => return Err(Error::Malformed("error tag")),
        })
    }
}

fn membership(v: u8) -> Result<Membership> {
    Ok(match v {
        0 => Membership::None,
        1 => Membership::Pending,
        2 => Membership::Active,
        3 => Membership::Blocked,
        4 => Membership::Removed,
        _ => return Err(Error::Malformed("membership")),
    })
}

impl Reply {
    /// The canonical encoding.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Reply::Status(s) => {
                w.u8(1);
                write_bool(&mut w, s.team);
                w.u8(s.membership as u8);
                match s.role {
                    None => {
                        w.u8(0);
                    }
                    Some(r) => {
                        w.u8(1).u8(r as u8);
                    }
                }
                w.u8(s.features.bits())
                    .u64(s.next_seq)
                    .raw(&s.head)
                    .u32(s.pending);
            }
            Reply::LogPage { entries, more } => {
                w.u8(2);
                write_count(&mut w, entries.len());
                for e in entries {
                    w.bytes(&e.encode());
                }
                write_bool(&mut w, *more);
            }
            Reply::Appended { seq, hash } => {
                w.u8(3).u64(*seq).raw(hash);
            }
            Reply::PendingList(list) => {
                w.u8(4);
                write_count(&mut w, list.len());
                for p in list {
                    w.raw(&p.member.0).str(&p.name).u64(p.since);
                }
            }
            Reply::Objects { items, more } => {
                w.u8(5);
                write_count(&mut w, items.len());
                for i in items {
                    w.raw(&i.object).u64(i.version).u32(i.epoch).u32(i.size);
                }
                write_bool(&mut w, *more);
            }
            Reply::Object(env) => {
                w.u8(6);
                env.write(&mut w);
            }
            Reply::Stored { version } => {
                w.u8(7).u64(*version);
            }
            Reply::Deleted => {
                w.u8(8);
            }
            Reply::Error(e) => {
                w.u8(9);
                e.write(&mut w);
            }
        }
        w.finish()
    }

    /// Strict decoding (at most [`MAX_BODY_LEN`] bytes, nothing trailing).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        check_len(bytes)?;
        let mut r = Reader::new(bytes);
        let reply = match r.u8("reply")? {
            1 => Reply::Status(StatusReply {
                team: read_bool(&mut r, "team")?,
                membership: membership(r.u8("membership")?)?,
                role: read_opt(&mut r, "role", |r| Role::from_u8(r.u8("role")?))?,
                features: Features::decode(r.u8("features")?)?,
                next_seq: r.u64("next_seq")?,
                head: r.array::<48>("head")?,
                pending: r.u32("pending")?,
            }),
            2 => {
                let n = read_count(&mut r, MAX_PAGE_ENTRIES, "entries")?;
                let mut entries = Vec::with_capacity(n.min(16));
                for _ in 0..n {
                    entries.push(Entry::decode(r.bytes(MAX_ENTRY_LEN, "entry")?)?);
                }
                Reply::LogPage {
                    entries,
                    more: read_bool(&mut r, "more")?,
                }
            }
            3 => Reply::Appended {
                seq: r.u64("seq")?,
                hash: r.array::<48>("hash")?,
            },
            4 => {
                let n = read_count(&mut r, MAX_PENDING, "pending")?;
                let mut list = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    list.push(PendingDevice {
                        member: MemberId(r.array::<32>("member")?),
                        name: read_name(&mut r, "device name")?.to_string(),
                        since: r.u64("since")?,
                    });
                }
                Reply::PendingList(list)
            }
            5 => {
                let n = read_count(&mut r, MAX_LIST, "objects")?;
                let mut items = Vec::with_capacity(n.min(256));
                for _ in 0..n {
                    items.push(ObjectInfo {
                        object: r.array::<16>("object")?,
                        version: r.u64("version")?,
                        epoch: r.u32("epoch")?,
                        size: r.u32("size")?,
                    });
                }
                Reply::Objects {
                    items,
                    more: read_bool(&mut r, "more")?,
                }
            }
            6 => Reply::Object(Envelope::read(&mut r)?),
            7 => Reply::Stored {
                version: r.u64("version")?,
            },
            8 => Reply::Deleted,
            9 => Reply::Error(ReplyError::read(&mut r)?),
            _ => return Err(Error::Malformed("reply tag")),
        };
        r.finish("reply")?;
        Ok(reply)
    }
}
