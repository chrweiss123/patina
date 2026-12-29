//! The values of the team log: members, roles, features, rights, settings, folders and the
//! actions, with their canonical encoding (strict decoding: every value has exactly one
//! encoding, unknown tags and bits are refused).

use std::fmt;

use crate::error::{Error, Result};
use crate::kem::{KemPublicKey, KEM_CIPHERTEXT_LEN, KEM_PUBLIC_LEN};
use crate::primitives::{TAG_LEN, XNONCE_LEN};
use crate::relay::access_verifier;
use crate::sign::{Signature, VerifyingKey, HYBRID_SIG_LEN};
use crate::wire::{Reader, Writer};

/// Longest name (member, invitation, folder) in bytes of UTF-8.
pub const MAX_NAME_LEN: usize = 64;
/// Most members a team can have (Active, Blocked and Removed together).
pub const MAX_MEMBERS: usize = 10_000;
/// Most folders a team can have.
pub const MAX_FOLDERS: usize = 4096;
/// Deepest folder nesting (a root folder has depth 1).
pub const MAX_DEPTH: usize = 32;
/// Length of a sealed folder name: nonce, the padded name, tag.
pub const SEALED_NAME_LEN: usize = XNONCE_LEN + 1 + MAX_NAME_LEN + TAG_LEN;
/// Length of a wrapped folder key: KEM ciphertext, nonce, the key, tag.
pub const WRAPPED_KEY_LEN: usize = KEM_CIPHERTEXT_LEN + XNONCE_LEN + 32 + TAG_LEN;

/// A member of a team: the [`access_verifier`] of the device's access key at that relay (the
/// full hash, not the short id). No device identity is involved.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MemberId(pub [u8; 32]);

impl MemberId {
    /// The member id of a public access key.
    pub fn of(public: &VerifyingKey) -> Self {
        Self(access_verifier(public))
    }

    /// The short form people compare (the relay's access key id: 8 bytes in hex).
    pub fn short(&self) -> String {
        self.0[..8].iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Debug for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemberId({})", self.short())
    }
}

impl fmt::Display for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.short())
    }
}

/// A folder of the shared storage: 16 random bytes chosen by its creator.
pub type FolderId = [u8; 16];
/// An object (snippet, runbook) in a folder: 16 random bytes chosen by its first writer.
pub type ObjectId = [u8; 16];
/// An invitation's public id (its code's hash stays in the relay's store).
pub type InviteId = [u8; 8];
/// A SHA-384 hash (entry hashes, chain links).
pub type Hash = [u8; 48];
/// A key commitment: SHA3-256 over a label, the relay, the folder, the epoch and the folder
/// key (see `crypto::key_commitment`). It is carried by the entry that starts an epoch.
pub type KeyCommit = [u8; 32];

/// The role of an Active member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Role {
    /// Plain member.
    Member = 0,
    /// May approve devices and block/unblock plain members.
    Approver = 1,
    /// May do everything.
    Admin = 2,
}

impl Role {
    pub(crate) fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(Self::Member),
            1 => Ok(Self::Approver),
            2 => Ok(Self::Admin),
            _ => Err(Error::Malformed("role")),
        }
    }
}

/// The status of a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    /// May use the relay within its role and features.
    Active,
    /// Refused by the relay until unblocked.
    Blocked,
    /// Gone for good (final).
    Removed,
}

/// A small bitset with a fixed set of known bits; unknown bits never decode.
macro_rules! bitset {
    ($name:ident, $all:expr, $what:literal) => {
        impl $name {
            /// No bit.
            pub const NONE: Self = Self(0);
            /// Every known bit.
            pub const ALL: Self = Self($all);

            /// The raw bits.
            pub fn bits(self) -> u8 {
                self.0
            }

            /// Whether every bit of `other` is set here.
            pub fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            /// Whether no bit is set.
            pub fn is_empty(self) -> bool {
                self.0 == 0
            }

            pub(crate) fn decode(v: u8) -> Result<Self> {
                let s = Self::from_bits(v).ok_or(Error::Malformed($what))?;
                if s.0 != v {
                    return Err(Error::Malformed($what));
                }
                Ok(s)
            }
        }

        impl std::ops::BitOr for $name {
            type Output = Self;
            fn bitor(self, rhs: Self) -> Self {
                Self::from_bits(self.0 | rhs.0).unwrap_or(Self::ALL)
            }
        }
    };
}

/// What a member may use at the relay besides the team itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Features(u8);

bitset!(Features, 0b111, "features");

impl Features {
    /// Remote access to own or paired devices.
    pub const REMOTE: Self = Self(1);
    /// Live sharing of a session.
    pub const SHARE_SESSION: Self = Self(2);
    /// The shared storage (snippets, runbooks).
    pub const SHARE_STORAGE: Self = Self(4);

    /// The bits, or `None` with an unknown bit.
    pub fn from_bits(v: u8) -> Option<Self> {
        (v & !Self::ALL.0 == 0).then_some(Self(v))
    }
}

/// Rights on a folder. WRITE implies READ, MANAGE implies WRITE and READ: only the four levels
/// `NONE`, `READ`, `WRITE`, `MANAGE` exist (as bits 0, 1, 3, 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rights(u8);

bitset!(Rights, 0b111, "rights");

impl Rights {
    /// Read objects and receive the folder key.
    pub const READ: Self = Self(1);
    /// Also write objects.
    pub const WRITE: Self = Self(3);
    /// Also manage the folder: subfolders, rights, keys.
    pub const MANAGE: Self = Self(7);

    /// The bits with their implications added (MANAGE → WRITE → READ), or `None` with an
    /// unknown bit.
    pub fn from_bits(v: u8) -> Option<Self> {
        if v & !0b111 != 0 {
            return None;
        }
        Some(Self(if v & 4 != 0 {
            7
        } else if v & 2 != 0 {
            3
        } else {
            v
        }))
    }

    /// The bits of `self` that `other` lacks.
    pub(crate) fn minus(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// The team settings (in the log; changed by Admins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Settings {
    /// New devices wait in the relay's queue for an `Approve` (the relay's policy; the log
    /// only records the setting).
    pub approval_required: bool,
    /// Every Active member may approve devices.
    pub members_can_approve: bool,
    /// Features of members without an override.
    pub default_features: Features,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            approval_required: true,
            members_can_approve: false,
            default_features: Features::NONE,
        }
    }
}

impl Settings {
    pub(crate) fn write(&self, w: &mut Writer) {
        w.u8(u8::from(self.approval_required))
            .u8(u8::from(self.members_can_approve))
            .u8(self.default_features.bits());
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            approval_required: read_bool(r, "settings")?,
            members_can_approve: read_bool(r, "settings")?,
            default_features: Features::decode(r.u8("settings")?)?,
        })
    }
}

pub(crate) fn read_bool(r: &mut Reader<'_>, what: &'static str) -> Result<bool> {
    match r.u8(what)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Malformed(what)),
    }
}

/// Whether `name` is a valid name: 1..=64 bytes of UTF-8 without control characters, without
/// format characters (bidi controls, zero-width characters: see [`is_format_char`]) and
/// without leading or trailing white space.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && !name.chars().any(|c| c.is_control() || is_format_char(c))
        && name.trim() == name
}

/// Whether `c` is a Unicode format character (general category Cf, Unicode 15.1): bidi
/// controls (U+061C, U+200E/F, U+202A–U+202E, U+2066–U+2069), zero-width characters
/// (U+200B–U+200D, U+2060–U+2064, U+FEFF), the soft hyphen and the rest of Cf. Names that may
/// contain them can render as another name, so names refuse them.
pub fn is_format_char(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

pub(crate) fn read_name<'a>(r: &mut Reader<'a>, what: &'static str) -> Result<&'a str> {
    let name = r.str(MAX_NAME_LEN, what)?;
    if !valid_name(name) {
        return Err(Error::Malformed(what));
    }
    Ok(name)
}

/// One change to the team. Who may do what is decided by [`super::State::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The first entry (seq 0): the actor becomes the first Admin. Relay-authorized (the
    /// request carried the valid one-time admin code).
    Genesis {
        /// The initial settings.
        settings: Settings,
    },
    /// A later admin code (issued only with the relay CLI): the actor becomes Admin.
    /// Relay-authorized, and visible to every member.
    AdminByCode,
    /// A waiting device becomes an Active Member.
    Approve {
        /// The device's access key verifier.
        member: MemberId,
        /// Its display name (visible to the relay operator).
        name: String,
    },
    /// Changes a member's role (Admin only).
    SetRole {
        /// Whose role.
        member: MemberId,
        /// The new role.
        role: Role,
    },
    /// Blocks a member (Admin; Approver for plain Members).
    Block {
        /// Who.
        member: MemberId,
    },
    /// Unblocks a member (Admin; Approver for plain Members).
    Unblock {
        /// Who.
        member: MemberId,
    },
    /// Removes a member for good (Admin).
    Remove {
        /// Who.
        member: MemberId,
    },
    /// Changes features (Admin): of one member (`features: None` = back to the default) or the
    /// default (`member: None`; then `features` must be set).
    SetFeatures {
        /// Whose features; `None` = the default.
        member: Option<MemberId>,
        /// The features; `None` = the default (only with a member).
        features: Option<Features>,
    },
    /// Changes the settings (Admin).
    SetSettings {
        /// The new settings.
        settings: Settings,
    },
    /// Records a new invitation (Admin). Its code's hash stays in the relay's store.
    Invite {
        /// The invitation's id.
        id: InviteId,
        /// Its label.
        name: String,
        /// Expiry (unix seconds).
        expires: u64,
        /// How many devices may redeem it (at least 1).
        uses: u32,
    },
    /// Withdraws an invitation (Admin).
    Withdraw {
        /// The invitation's id.
        id: InviteId,
    },
    /// Publishes the actor's storage key (replaces its previous one): folder keys are wrapped
    /// for it.
    StorageKey {
        /// The public hybrid KEM key.
        kem_public: KemPublicKey,
    },
    /// Creates a folder (root: Admin; subfolder: MANAGE on the parent) or, for an existing
    /// id with the same parent, renames it (MANAGE on the folder).
    Folder {
        /// The folder's id.
        id: FolderId,
        /// Its parent; `None` for a root folder.
        parent: Option<FolderId>,
        /// The epoch of the key that seals the name (0 when created).
        epoch: u32,
        /// The name, sealed with the folder key of `epoch` (see `crypto::seal_name`).
        name_sealed: Vec<u8>,
        /// The commitment to the key of epoch 0 (`crypto::key_commitment`): required when the
        /// folder is created, absent on a rename.
        commit: Option<KeyCommit>,
    },
    /// Sets (or with `None` clears, back to inheritance) a member's rights on a folder
    /// (MANAGE on the folder; nobody grants more than they hold).
    Rights {
        /// The folder.
        folder: FolderId,
        /// Whose rights.
        member: MemberId,
        /// The rights; `None` = inherit from the parent.
        rights: Option<Rights>,
    },
    /// A folder key wrapped for one recipient (MANAGE on the folder). `epoch` = current adds a
    /// recipient, current + 1 starts a new epoch (a rekey), an older epoch hands out a
    /// history key.
    FolderKey {
        /// The folder.
        folder: FolderId,
        /// The key's epoch.
        epoch: u32,
        /// Who can unwrap it (Active, READ on the folder, with a storage key).
        recipient: MemberId,
        /// The wrapped key (see `crypto::wrap_folder_key`).
        wrapped: Vec<u8>,
        /// The commitment to the key (`crypto::key_commitment`): required on the entry that
        /// starts a new epoch, absent on every other wrap (that epoch's commitment is in the
        /// log already).
        commit: Option<KeyCommit>,
    },
    /// The actor's binding to a paired device (any Active member with a storage key, for
    /// itself; replaces its previous one): a signature by the device key of the device's
    /// identity (`link::identity`) over this relay, the member and its storage key (see
    /// `trust::binding_message`). Only peers that paired with that device hold the key that
    /// verifies it; the relay and everybody else learn nothing from it.
    Bind {
        /// The device key's hybrid signature.
        sig: Signature,
    },
    /// The actor confirms another member's device for its current storage key (any Active
    /// member). Clients that trust the actor trust the member too (see `trust`).
    Vouch {
        /// Who is confirmed.
        member: MemberId,
        /// `trust::storage_key_hash` of the member's storage key that was confirmed.
        storage_key: Hash,
    },
    /// The actor withdraws its own vouch for `member` (any Active member that vouched for it;
    /// nobody withdraws another member's vouch). A later `Vouch` counts again.
    Unvouch {
        /// Whose confirmation is withdrawn.
        member: MemberId,
    },
}

mod tag {
    pub const GENESIS: u8 = 1;
    pub const ADMIN_BY_CODE: u8 = 2;
    pub const APPROVE: u8 = 3;
    pub const SET_ROLE: u8 = 4;
    pub const BLOCK: u8 = 5;
    pub const UNBLOCK: u8 = 6;
    pub const REMOVE: u8 = 7;
    pub const SET_FEATURES: u8 = 8;
    pub const SET_SETTINGS: u8 = 9;
    pub const INVITE: u8 = 10;
    pub const WITHDRAW: u8 = 11;
    pub const STORAGE_KEY: u8 = 12;
    pub const FOLDER: u8 = 13;
    pub const RIGHTS: u8 = 14;
    pub const FOLDER_KEY: u8 = 15;
    pub const BIND: u8 = 16;
    pub const VOUCH: u8 = 17;
    pub const UNVOUCH: u8 = 18;
}

fn write_opt<T>(w: &mut Writer, v: Option<T>, f: impl FnOnce(&mut Writer, T)) {
    match v {
        None => {
            w.u8(0);
        }
        Some(v) => {
            w.u8(1);
            f(w, v);
        }
    }
}

pub(crate) fn read_opt<'a, T>(
    r: &mut Reader<'a>,
    what: &'static str,
    f: impl FnOnce(&mut Reader<'a>) -> Result<T>,
) -> Result<Option<T>> {
    if read_bool(r, what)? {
        f(r).map(Some)
    } else {
        Ok(None)
    }
}

impl Action {
    /// The canonical encoding.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        self.write(&mut w);
        w.finish()
    }

    pub(crate) fn write(&self, w: &mut Writer) {
        match self {
            Action::Genesis { settings } => {
                w.u8(tag::GENESIS);
                settings.write(w);
            }
            Action::AdminByCode => {
                w.u8(tag::ADMIN_BY_CODE);
            }
            Action::Approve { member, name } => {
                w.u8(tag::APPROVE).raw(&member.0).str(name);
            }
            Action::SetRole { member, role } => {
                w.u8(tag::SET_ROLE).raw(&member.0).u8(*role as u8);
            }
            Action::Block { member } => {
                w.u8(tag::BLOCK).raw(&member.0);
            }
            Action::Unblock { member } => {
                w.u8(tag::UNBLOCK).raw(&member.0);
            }
            Action::Remove { member } => {
                w.u8(tag::REMOVE).raw(&member.0);
            }
            Action::SetFeatures { member, features } => {
                w.u8(tag::SET_FEATURES);
                write_opt(w, *member, |w, m| {
                    w.raw(&m.0);
                });
                write_opt(w, *features, |w, f| {
                    w.u8(f.bits());
                });
            }
            Action::SetSettings { settings } => {
                w.u8(tag::SET_SETTINGS);
                settings.write(w);
            }
            Action::Invite {
                id,
                name,
                expires,
                uses,
            } => {
                w.u8(tag::INVITE).raw(id).str(name).u64(*expires).u32(*uses);
            }
            Action::Withdraw { id } => {
                w.u8(tag::WITHDRAW).raw(id);
            }
            Action::StorageKey { kem_public } => {
                w.u8(tag::STORAGE_KEY).raw(kem_public.as_bytes());
            }
            Action::Folder {
                id,
                parent,
                epoch,
                name_sealed,
                commit,
            } => {
                w.u8(tag::FOLDER).raw(id);
                write_opt(w, parent.as_ref(), |w, p| {
                    w.raw(p);
                });
                w.u32(*epoch).raw(name_sealed);
                write_opt(w, commit.as_ref(), |w, c| {
                    w.raw(c);
                });
            }
            Action::Rights {
                folder,
                member,
                rights,
            } => {
                w.u8(tag::RIGHTS).raw(folder).raw(&member.0);
                write_opt(w, *rights, |w, r| {
                    w.u8(r.bits());
                });
            }
            Action::FolderKey {
                folder,
                epoch,
                recipient,
                wrapped,
                commit,
            } => {
                w.u8(tag::FOLDER_KEY)
                    .raw(folder)
                    .u32(*epoch)
                    .raw(&recipient.0)
                    .raw(wrapped);
                write_opt(w, commit.as_ref(), |w, c| {
                    w.raw(c);
                });
            }
            Action::Bind { sig } => {
                w.u8(tag::BIND).raw(sig.as_bytes());
            }
            Action::Vouch {
                member,
                storage_key,
            } => {
                w.u8(tag::VOUCH).raw(&member.0).raw(storage_key);
            }
            Action::Unvouch { member } => {
                w.u8(tag::UNVOUCH).raw(&member.0);
            }
        }
    }

    /// Strict decoding of exactly one action.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        let a = Self::read(&mut r)?;
        r.finish("action")?;
        Ok(a)
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self> {
        let member = |r: &mut Reader<'_>| r.array::<32>("member").map(MemberId);
        Ok(match r.u8("action")? {
            tag::GENESIS => Action::Genesis {
                settings: Settings::read(r)?,
            },
            tag::ADMIN_BY_CODE => Action::AdminByCode,
            tag::APPROVE => Action::Approve {
                member: member(r)?,
                name: read_name(r, "member name")?.to_string(),
            },
            tag::SET_ROLE => Action::SetRole {
                member: member(r)?,
                role: Role::from_u8(r.u8("role")?)?,
            },
            tag::BLOCK => Action::Block { member: member(r)? },
            tag::UNBLOCK => Action::Unblock { member: member(r)? },
            tag::REMOVE => Action::Remove { member: member(r)? },
            tag::SET_FEATURES => {
                let m = read_opt(r, "features member", member)?;
                let f = read_opt(r, "features", |r| Features::decode(r.u8("features")?))?;
                if m.is_none() && f.is_none() {
                    return Err(Error::Malformed("default features"));
                }
                Action::SetFeatures {
                    member: m,
                    features: f,
                }
            }
            tag::SET_SETTINGS => Action::SetSettings {
                settings: Settings::read(r)?,
            },
            tag::INVITE => {
                let id = r.array::<8>("invite")?;
                let name = read_name(r, "invite name")?.to_string();
                let expires = r.u64("invite")?;
                let uses = r.u32("invite")?;
                if uses == 0 {
                    return Err(Error::Malformed("invite uses"));
                }
                Action::Invite {
                    id,
                    name,
                    expires,
                    uses,
                }
            }
            tag::WITHDRAW => Action::Withdraw {
                id: r.array::<8>("invite")?,
            },
            tag::STORAGE_KEY => Action::StorageKey {
                kem_public: KemPublicKey::from_bytes(r.raw(KEM_PUBLIC_LEN, "storage key")?)?,
            },
            tag::FOLDER => Action::Folder {
                id: r.array::<16>("folder")?,
                parent: read_opt(r, "parent", |r| r.array::<16>("parent"))?,
                epoch: r.u32("epoch")?,
                name_sealed: r.raw(SEALED_NAME_LEN, "folder name")?.to_vec(),
                commit: read_opt(r, "key commitment", |r| r.array::<32>("key commitment"))?,
            },
            tag::RIGHTS => Action::Rights {
                folder: r.array::<16>("folder")?,
                member: member(r)?,
                rights: read_opt(r, "rights", |r| Rights::decode(r.u8("rights")?))?,
            },
            tag::FOLDER_KEY => Action::FolderKey {
                folder: r.array::<16>("folder")?,
                epoch: r.u32("epoch")?,
                recipient: member(r)?,
                wrapped: r.raw(WRAPPED_KEY_LEN, "wrapped key")?.to_vec(),
                commit: read_opt(r, "key commitment", |r| r.array::<32>("key commitment"))?,
            },
            tag::BIND => Action::Bind {
                sig: Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "binding")?)?,
            },
            tag::VOUCH => Action::Vouch {
                member: member(r)?,
                storage_key: r.array::<48>("vouch")?,
            },
            tag::UNVOUCH => Action::Unvouch { member: member(r)? },
            _ => return Err(Error::Malformed("action tag")),
        })
    }

    /// A short name of the action (for logs and the UI).
    pub fn kind(&self) -> &'static str {
        match self {
            Action::Genesis { .. } => "genesis",
            Action::AdminByCode => "admin-by-code",
            Action::Approve { .. } => "approve",
            Action::SetRole { .. } => "set-role",
            Action::Block { .. } => "block",
            Action::Unblock { .. } => "unblock",
            Action::Remove { .. } => "remove",
            Action::SetFeatures { .. } => "set-features",
            Action::SetSettings { .. } => "set-settings",
            Action::Invite { .. } => "invite",
            Action::Withdraw { .. } => "withdraw",
            Action::StorageKey { .. } => "storage-key",
            Action::Folder { .. } => "folder",
            Action::Rights { .. } => "rights",
            Action::FolderKey { .. } => "folder-key",
            Action::Bind { .. } => "bind",
            Action::Vouch { .. } => "vouch",
            Action::Unvouch { .. } => "unvouch",
        }
    }
}
