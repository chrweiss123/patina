// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault in the running Patina: locked (no [`Vault`]) or unlocked, and the rules that lock
//! it (Settings, Secrets, "Locking and notices"; the rules and their kinds are in `settings.rs`).
//!
//! * Locked by itself: the **idle time**, a **screen lock**, a **sleep** of the machine, the
//!   **longest time unlocked** (counted from the last *full* unlock, so a quick unlock never
//!   extends it) and quitting. Sleep and quit lock always; the screen lock rule may be turned
//!   off, with a warning the page shows. A manual lock is the user's own act.
//! * After an **automatic** lock a [`Notice`] (reason and local time) stays until the user
//!   dismisses it or unlocks. The bar that shows it takes no focus. A manual lock leaves none.
//! * **Quick unlock** (`quick/`): only the idle lock leaves a way back without the password.
//! * Time comes through [`Clock`] and system news through [`Signals`], so every path is tested
//!   without waiting and without a bus.
//!
//! The idle time counts from the last use: `vault_mut()` and `touch()` are use (interactive
//! work), `vault()` is not (a status line may look every second).

pub mod clock;
pub mod factors;
pub mod ops;
pub mod quick;
pub mod settings;
pub mod signals;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub use clock::{BootTime, Clock, SystemClock};
pub use quick::{QuickStore, Reopened, Unavailable};
pub use settings::{
    LockRules, QuickCeiling, QuickMode, Rule, RuleId, RuleValue, SecretSettings, SecretsPolicy,
    Strength,
};
pub use signals::{SignalSet, Signals};

use super::vault::{mask, LockedBytes};
use super::vault2::{Id, LegacyInfo, Vault};

/// Why the vault was locked by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockReason {
    Idle,
    ScreenLocked,
    Suspend,
    /// The longest time unlocked was reached.
    MaxAge,
}

impl LockReason {
    /// For the log (English, fixed).
    pub fn why(self) -> &'static str {
        match self {
            LockReason::Idle => "idle time reached",
            LockReason::ScreenLocked => "screen locked",
            LockReason::Suspend => "machine went to sleep",
            LockReason::MaxAge => "longest time unlocked reached",
        }
    }

    /// For the user, the part of "The vault was locked by {reason}".
    pub fn text(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            LockReason::Idle => tr("The vault locked itself after the idle time."),
            LockReason::ScreenLocked => tr("The vault locked itself because the screen locked."),
            LockReason::Suspend => tr("The vault locked itself because the machine went to sleep."),
            LockReason::MaxAge => {
                tr("The vault locked itself: the longest time unlocked was reached.")
            }
        }
    }

    /// The short cause for the bar ("Vault locked on {cause}").
    pub fn cause(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            LockReason::Idle => tr("idle time"),
            LockReason::ScreenLocked => tr("screen lock"),
            LockReason::Suspend => tr("sleep"),
            LockReason::MaxAge => tr("age limit"),
        }
    }
}

/// What the bar after an automatic lock says: the reason and the time (Unix seconds; the page
/// formats it as local time, `Notice::time_text`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub reason: LockReason,
    pub at: i64,
}

impl Notice {
    /// "08:41", local time.
    pub fn time_text(&self) -> String {
        let at = u64::try_from(self.at).unwrap_or(0);
        crate::clock::fmt_hm(at, crate::clock::local_offset(at))
    }
}

/// What the status bar and the page show of the lock: data only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockStatus {
    pub unlocked: bool,
    /// Minutes until the vault locks by itself (idle time or longest time unlocked, whichever
    /// comes first; rounded up, at least 1), while it is unlocked.
    pub minutes_left: Option<u32>,
    /// A quick unlock is possible now: the mode and the minutes it stays possible.
    pub quick: Option<(QuickMode, u32)>,
}

/// Where the vault stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultState {
    /// No data folder: no vault possible.
    Unavailable,
    /// There is a vault of 3.0: the question "Take over the vault?" comes first.
    MigrationPending(LegacyInfo),
    /// A vault file is there (the current one, or the one of 3.0) but cannot be read: damaged,
    /// cut off, not a file, or no right to read it. Never taken for "no vault": nothing is
    /// offered that could replace it.
    Unreadable(Which),
    NoVault,
    Locked,
    Unlocked,
    /// Unlocked, and a slow job has the vault ([`Secrets::start_job`]).
    Busy,
}

/// Which file [`VaultState::Unreadable`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// The vault of 3.1 (`secrets/vault2`).
    Current,
    /// The vault of 3.0 (`secrets/vault`).
    Legacy,
}

/// What a file looked like when it was judged: if this is the same, so is the verdict.
type Seen = Option<(u64, u64, u64, i64, i64, u32)>;

fn seen(path: &Path) -> Seen {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime_nsec() + meta.mtime() * 1_000_000_000,
        meta.ctime_nsec() + meta.ctime() * 1_000_000_000,
        meta.mode(),
    ))
}

/// What is at `path`, short of reading it.
enum Entry {
    Nothing,
    /// A regular file.
    File,
    /// Anything else (a folder, a link, a pipe), or something that cannot even be looked at.
    Odd,
}

fn entry(path: &Path) -> Entry {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Entry::File,
        Ok(_) => Entry::Odd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Entry::Nothing,
        Err(_) => Entry::Odd,
    }
}

/// What the file of 3.0 is, as far as the page needs to know.
#[derive(Clone, Copy, Debug)]
enum Legacy {
    Nothing,
    /// A vault of 3.0 that can be taken over.
    Offer(LegacyInfo),
    /// There is a file, and it is no vault of 3.0 that can be read (damaged, cut off, ...).
    Broken,
}

/// A quick unlock to run on a thread (it may wait for the TPM): see [`QuickJob::run`].
pub struct QuickJob {
    pub store: Arc<QuickStore>,
    pub vault_id: Id,
    pub path: PathBuf,
    pub now: BootTime,
}

pub struct Secrets {
    path: Option<PathBuf>,
    vault: Option<Vault>,
    clock: Arc<dyn Clock>,
    last_use: BootTime,
    /// When the vault was last opened with the password (or a recovery code), not by quick
    /// unlock.
    full_unlock: BootTime,
    signals: Option<Box<dyn Signals>>,
    /// The quick unlock stores by mode (index of [`QuickMode`] minus the "off").
    quick: [Option<Arc<QuickStore>>; 2],
    /// The id of the vault last unlocked: quick unlock material is filed under it.
    vault_id: Option<Id>,
    notice: Option<Notice>,
    /// The mode quick unlock material was stored under (so a rule that changed ends it).
    quick_mode: Option<QuickMode>,
    /// The rule "lock with the screen" as of the last check (a screen lock during an unlock
    /// counts only with it).
    screen_rule: bool,
    /// The vault is in a worker thread ([`Secrets::start_job`]).
    away: bool,
    /// A lock came while it was away: it is wiped when it returns.
    dead: bool,
    /// The vault file of 3.0 (format 1), if there may be one: offered for import until the new
    /// vault exists.
    legacy: Option<PathBuf>,
    legacy_info: std::cell::RefCell<Option<(Seen, Legacy)>>,
    /// Whether the vault file passed the structure check, for the file as it was seen.
    file_ok: std::cell::RefCell<Option<(Seen, bool)>>,
    /// An unlock is on its way ([`Secrets::begin_unlock`]): a screen lock meanwhile counts.
    unlocking: bool,
    /// The vault may have changed since the masking got its values ([`Secrets::sync_mask`]).
    mask_stale: bool,
    /// The masking's generation the app last saw ([`Secrets::mask_changed`]).
    mask_seen: u64,
    /// Counts the locks (shared with background reads: a value read for a script is dropped
    /// when the vault locked meanwhile, see [`Secrets::lock_count`]).
    locks: Arc<AtomicU64>,
    /// Counts the ends of quick unlock: a store that runs on its thread while this changes
    /// removes what it made ([`store_quick_job`]).
    quick_gen: Arc<AtomicU64>,
}

impl Secrets {
    /// Locked; `path` is the vault file (`None`: no vault possible, as in tests).
    pub fn new(path: Option<PathBuf>) -> Secrets {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        Secrets {
            path,
            vault: None,
            last_use: clock.boot(),
            full_unlock: clock.boot(),
            clock,
            signals: None,
            quick: [None, None],
            vault_id: None,
            notice: None,
            quick_mode: None,
            screen_rule: true,
            away: false,
            dead: false,
            legacy: None,
            legacy_info: std::cell::RefCell::new(None),
            file_ok: std::cell::RefCell::new(None),
            unlocking: false,
            mask_stale: false,
            mask_seen: 0,
            locks: Arc::new(AtomicU64::new(0)),
            quick_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    #[cfg(test)]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.last_use = clock.boot();
        self.full_unlock = clock.boot();
        self.clock = clock;
        self
    }

    #[cfg(test)]
    pub fn with_signals(mut self, signals: Box<dyn Signals>) -> Self {
        self.signals = Some(signals);
        self
    }

    /// Quick unlock for `store.mode()`. What an earlier Patina left behind (a crash) is
    /// removed: quitting is a full lock.
    pub fn with_quick(mut self, store: QuickStore) -> Self {
        store.clear_all();
        let slot = match store.mode() {
            QuickMode::Keyring => 0,
            QuickMode::Tpm => 1,
            QuickMode::Off => return self,
        };
        self.quick[slot] = Some(Arc::new(store));
        self
    }

    /// The system's news (D-Bus) and, when the vault module is on, the system's quick unlock
    /// stores. Not in tests.
    #[cfg(not(any(test, fuzzing)))]
    pub fn with_system(self) -> Self {
        use quick::{KeyringHolder, TpmHolder};
        // From the start, not at the first unlock: the password is typed (and sits in the
        // fields of the page) before the vault is opened.
        super::vault2::harden_process();
        self.with_quick(QuickStore::system(Box::new(KeyringHolder::session())))
            .with_quick(QuickStore::system(Box::new(TpmHolder::system())))
    }

    /// The number of locks so far: it grows the moment the vault locks, so a background read
    /// that started with one number and finds another when it is done knows the vault locked
    /// meanwhile.
    pub fn lock_count(&self) -> Arc<AtomicU64> {
        self.locks.clone()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether there is a vault file.
    pub fn exists(&self) -> bool {
        self.path.as_deref().is_some_and(super::vault::exists)
    }

    /// Unlocked, also while the vault is away on a job.
    pub fn is_unlocked(&self) -> bool {
        self.vault.is_some() || (self.away && !self.dead)
    }

    /// The vault file of 3.0 to import from.
    pub fn with_legacy(mut self, path: Option<PathBuf>) -> Self {
        self.legacy = path;
        self
    }

    /// The 3.0 vault that can be imported: there is such a file and no vault of the new kind
    /// yet. (Judged again when the file changes; [`Secrets::imported`] forgets it.)
    pub fn legacy_info(&self) -> Option<LegacyInfo> {
        match self.legacy_verdict() {
            Legacy::Offer(info) => Some(info),
            _ => None,
        }
    }

    fn legacy_verdict(&self) -> Legacy {
        let Some(path) = self.legacy.as_deref() else {
            return Legacy::Nothing;
        };
        // A file of the new kind, however it looks, comes first: nothing of 3.0 is offered.
        if !matches!(self.current(), Entry::Nothing) {
            return Legacy::Nothing;
        }
        let now = seen(path);
        if let Some((then, verdict)) = &*self.legacy_info.borrow() {
            if *then == now && now.is_some() {
                return *verdict;
            }
        }
        let verdict = match entry(path) {
            Entry::Nothing => Legacy::Nothing,
            _ => match super::vault2::inspect_legacy(path) {
                Ok(info) => Legacy::Offer(info),
                Err(super::vault2::Error::NoVault) => Legacy::Nothing,
                Err(_) => Legacy::Broken,
            },
        };
        *self.legacy_info.borrow_mut() = Some((now, verdict));
        verdict
    }

    pub fn legacy_path(&self) -> Option<&Path> {
        self.legacy.as_deref()
    }

    /// The import is done (or the vault exists otherwise): nothing is offered any more.
    pub fn imported(&mut self) {
        *self.legacy_info.borrow_mut() = None;
    }

    fn current(&self) -> Entry {
        self.path.as_deref().map_or(Entry::Nothing, entry)
    }

    /// Whether the vault file passes the structure check (judged again when the file changes).
    fn file_readable(&self, path: &Path) -> bool {
        let now = seen(path);
        if let Some((then, ok)) = &*self.file_ok.borrow() {
            if *then == now && now.is_some() {
                return *ok;
            }
        }
        let ok = super::vault2::is_readable_vault(path);
        *self.file_ok.borrow_mut() = Some((now, ok));
        ok
    }

    /// The file [`VaultState::Unreadable`] is about.
    pub fn unreadable_path(&self) -> Option<(&Path, Which)> {
        match self.state() {
            VaultState::Unreadable(Which::Current) => {
                self.path.as_deref().map(|path| (path, Which::Current))
            }
            VaultState::Unreadable(Which::Legacy) => {
                self.legacy.as_deref().map(|path| (path, Which::Legacy))
            }
            _ => None,
        }
    }

    /// Where the vault stands, for the page and the dialogs.
    pub fn state(&self) -> VaultState {
        if self.is_unlocked() {
            return self.unlocked_state();
        }
        let Some(path) = self.path.as_deref() else {
            return VaultState::Unavailable;
        };
        match entry(path) {
            Entry::File if self.file_readable(path) => VaultState::Locked,
            Entry::File | Entry::Odd => VaultState::Unreadable(Which::Current),
            Entry::Nothing => match self.legacy_verdict() {
                Legacy::Offer(info) => VaultState::MigrationPending(info),
                Legacy::Broken => VaultState::Unreadable(Which::Legacy),
                Legacy::Nothing => VaultState::NoVault,
            },
        }
    }

    fn unlocked_state(&self) -> VaultState {
        if self.away {
            VaultState::Busy
        } else {
            VaultState::Unlocked
        }
    }

    /// Hands the open vault to a worker thread (`ops::run`); `None` if it is locked or away.
    /// Give it back with [`Secrets::finish_job`].
    pub fn start_job(&mut self) -> Option<Vault> {
        if self.away {
            return None;
        }
        let vault = self.vault.take()?;
        self.away = true;
        self.touch();
        Some(vault)
    }

    /// The vault is back from its job. False if a lock came meanwhile: it is wiped and stays
    /// locked.
    pub fn finish_job(&mut self, vault: Option<Vault>) -> bool {
        self.away = false;
        let dead = std::mem::take(&mut self.dead);
        let Some(vault) = vault.filter(|_| !dead) else {
            if !dead {
                self.locks.fetch_add(1, Ordering::SeqCst);
            }
            mask::publish(None);
            if let Some(signals) = self.signals.as_mut() {
                signals.arm(false);
                signals.sleep_ready();
            }
            return false;
        };
        self.vault = Some(vault);
        self.touch();
        self.mask_stale = true;
        true
    }

    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    fn watch(&mut self) {
        #[cfg(not(any(test, fuzzing)))]
        if self.signals.is_none() {
            self.signals = Some(Box::new(signals::System::start()));
        }
    }

    /// What the system said since the last look; also wipes a quick unlock that a screen lock
    /// or a sleep makes void, whether the vault is open or not.
    fn news(&mut self) -> SignalSet {
        let set = self.signals.as_mut().map(|s| s.take()).unwrap_or_default();
        if set.any() {
            self.clear_quick();
        }
        set
    }

    /// Whether `set` locks under the rule "lock with the screen" as of the last check.
    fn locks(&self, set: SignalSet) -> bool {
        set.suspend || (set.screen_locked && self.screen_rule)
    }

    /// An unlock starts (Argon2 and the security key run on a thread): the screen lock is
    /// watched from now on, and a lock before [`Secrets::opened`] keeps the vault locked.
    pub fn begin_unlock(&mut self) {
        self.watch();
        // A lock of the screen before this unlock does not count for it, but it locks a vault
        // that is open (the regular check has not seen it yet).
        let set = self.news();
        if self.locks(set) && self.vault.is_some() {
            self.lock_for(LockReason::ScreenLocked, None, false);
        }
        self.unlocking = true;
    }

    /// Takes a vault that was just made or unlocked with the password or a recovery code.
    pub fn opened(&mut self, vault: Vault) -> bool {
        let now = self.clock.boot();
        self.accept(vault, now)
    }

    /// Takes a vault that was opened by quick unlock; `full_unlock` is when it was last opened
    /// with the password.
    pub fn opened_quick(&mut self, vault: Vault, full_unlock: BootTime) -> bool {
        self.accept(vault, full_unlock)
    }

    /// After [`Secrets::begin_unlock`], a screen lock or sleep while the unlock ran wins: the
    /// vault is wiped and stays locked (false).
    fn accept(&mut self, vault: Vault, full_unlock: BootTime) -> bool {
        self.watch();
        let set = self.news();
        let locked = self.locks(set);
        // While the unlock ran, or while a vault was open (not seen yet by the regular check):
        // the lock wins.
        let during = std::mem::take(&mut self.unlocking) || self.vault.is_some();
        if locked && during {
            log::info!(
                "secrets: the screen was locked while the vault was unlocked; it stays locked"
            );
            drop(vault);
            self.lock_for(LockReason::ScreenLocked, None, false);
            return false;
        }
        self.vault_id = Some(vault.vault_id());
        self.vault = Some(vault);
        self.notice = None;
        self.full_unlock = full_unlock;
        self.publish_mask();
        self.mask_stale = false;
        self.touch();
        if let Some(signals) = self.signals.as_mut() {
            signals.arm(true);
        }
        true
    }

    fn publish_mask(&self) {
        mask::publish_entries(
            self.vault
                .as_ref()
                .map(|vault| vault.entries().map(|(_, entry)| entry)),
        );
    }

    /// The open vault, for reading (does not count as use).
    pub fn vault(&self) -> Option<&Vault> {
        self.vault.as_ref()
    }

    /// The open vault, for changes (counts as use).
    pub fn vault_mut(&mut self) -> Option<&mut Vault> {
        if self.vault.is_some() {
            self.touch();
            self.mask_stale = true;
        }
        self.vault.as_mut()
    }

    /// After a change through [`Secrets::vault_mut`] (the app calls it after every message):
    /// the masking gets the values as they are now.
    pub fn sync_mask(&mut self) {
        if std::mem::take(&mut self.mask_stale) {
            self.publish_mask();
        }
    }

    /// Whether the masking got other values since the last call (the vault's, or ones read from
    /// a password manager): what was kept before may hold one.
    pub fn mask_changed(&mut self) -> bool {
        let generation = mask::generation();
        std::mem::replace(&mut self.mask_seen, generation) != generation
    }

    /// Counts as use: the idle time starts again.
    pub fn touch(&mut self) {
        self.last_use = self.clock.boot();
    }

    /// Locks on the user's word: the key and all values are wiped, quick unlock ends, no
    /// notice. True if it was unlocked.
    pub fn lock(&mut self) -> bool {
        self.clear_quick();
        self.wipe()
    }

    /// Patina ends: the same as a lock, and nothing is left for a quick unlock.
    pub fn quit(&mut self) {
        self.lock();
        self.notice = None;
    }

    fn wipe(&mut self) -> bool {
        // Away on a job, the thread has the key: it is wiped when it comes back.
        let was = if self.away {
            !std::mem::replace(&mut self.dead, true)
        } else {
            self.vault.take().is_some()
        };
        if was {
            self.locks.fetch_add(1, Ordering::SeqCst);
            // Nothing of the values stays in the masking either.
            mask::publish(None);
            self.mask_stale = false;
            if let Some(signals) = self.signals.as_mut() {
                signals.arm(false);
                // A machine that waited to sleep may go on: the key is gone.
                signals.sleep_ready();
            }
        }
        was
    }

    /// The automatic lock: `reason`, a notice if `notice`, and a quick unlock if `quick` names
    /// a mode and how long it stays possible (only the idle lock passes one).
    fn lock_for(&mut self, reason: LockReason, quick: Option<(QuickMode, Duration)>, notice: bool) {
        let kept = quick.and_then(|(mode, expiry)| {
            let vault = self.vault.as_ref()?;
            Some((mode, expiry, vault.vault_id(), vault.vault_key()))
        });
        let was = self.wipe();
        match kept {
            Some((mode, expiry, id, key)) if was => self.store_quick(mode, expiry, &id, &key),
            _ => self.clear_quick(),
        }
        if was {
            self.notice = notice.then(|| Notice {
                reason,
                at: self.clock.unix(),
            });
            log::info!("secrets: vault locked ({})", reason.why());
        }
    }

    /// Prepares the quick unlock. The sealing may wait for the TPM (several tools, each with a
    /// time limit) or the keyring's bus: it runs on a thread, the vault is wiped already.
    fn store_quick(&mut self, mode: QuickMode, expiry: Duration, id: &Id, key: &LockedBytes) {
        let Some(store) = self.store_for(mode).cloned() else {
            return;
        };
        let now = self.clock.boot();
        let job = move |at: u64, gen: Arc<AtomicU64>, id: Id, key: LockedBytes, full: BootTime| {
            store_quick_job(&store, &gen, at, &id, &key, full, now.plus(expiry))
        };
        let (gen, at) = (
            self.quick_gen.clone(),
            self.quick_gen.load(Ordering::SeqCst),
        );
        let (id, key, full) = (
            *id,
            LockedBytes::from_slice(key.as_slice()),
            self.full_unlock,
        );
        self.quick_mode = Some(mode);
        #[cfg(test)]
        if !job(at, gen, id, key, full) {
            self.quick_mode = None;
        }
        #[cfg(not(test))]
        if let Err(err) = std::thread::Builder::new()
            .name("quick-unlock".to_owned())
            .spawn(move || {
                job(at, gen, id, key, full);
            })
        {
            log::info!("secrets: quick unlock was not prepared ({err})");
            self.quick_mode = None;
        }
    }

    fn store_for(&self, mode: QuickMode) -> Option<&Arc<QuickStore>> {
        match mode {
            QuickMode::Off => None,
            QuickMode::Keyring => self.quick[0].as_ref(),
            QuickMode::Tpm => self.quick[1].as_ref(),
        }
    }

    fn clear_quick(&mut self) {
        self.quick_gen.fetch_add(1, Ordering::SeqCst);
        self.quick_mode = None;
        if let Some(id) = self.vault_id {
            for store in self.quick.iter().flatten() {
                store.clear(&id);
            }
        }
    }

    /// The regular check (every second while it matters): locks when a rule says so. Also ends
    /// a quick unlock that the rules no longer allow.
    pub fn tick(&mut self, rules: &LockRules) -> Option<LockReason> {
        self.screen_rule = rules.screen_lock;
        let set = self.news();
        if self.quick_mode.is_some_and(|mode| mode != rules.quick) {
            self.clear_quick();
        }
        if self.away {
            // Nothing but the system's word locks a vault that is at work.
            let reason = if set.suspend {
                LockReason::Suspend
            } else if set.screen_locked && rules.screen_lock {
                LockReason::ScreenLocked
            } else {
                return None;
            };
            self.lock_for(reason, None, rules.notice);
            return Some(reason);
        }
        self.vault.as_ref()?;
        let now = self.clock.boot();
        let reason = if set.suspend {
            LockReason::Suspend
        } else if set.screen_locked && rules.screen_lock {
            LockReason::ScreenLocked
        } else if now.since(self.full_unlock) >= rules.max_unlocked {
            LockReason::MaxAge
        } else if now.since(self.last_use) >= rules.idle {
            LockReason::Idle
        } else {
            return None;
        };
        // Only the idle lock leaves a quick unlock behind.
        let quick = (reason == LockReason::Idle && rules.quick != QuickMode::Off)
            .then_some((rules.quick, rules.quick_expiry));
        self.lock_for(reason, quick, rules.notice);
        Some(reason)
    }

    /// Whether the clock has something to check: an unlocked vault, or a quick unlock that
    /// waits (it ends with a screen lock or a sleep).
    pub fn wants_ticks(&self) -> bool {
        self.vault.is_some() || self.away || self.quick_mode.is_some()
    }

    /// What the status bar and the page show of the lock.
    pub fn status(&self, rules: &LockRules) -> LockStatus {
        let now = self.clock.boot();
        let minutes_left = self.vault.as_ref().map(|_| {
            let idle_left = rules.idle.saturating_sub(now.since(self.last_use));
            let age_left = rules
                .max_unlocked
                .saturating_sub(now.since(self.full_unlock));
            minutes_up(idle_left.min(age_left))
        });
        LockStatus {
            unlocked: self.vault.is_some(),
            minutes_left,
            quick: self.quick_offer(),
        }
    }

    /// A quick unlock that is possible now: the mode and the minutes left.
    pub fn quick_offer(&self) -> Option<(QuickMode, u32)> {
        let mode = self.quick_mode?;
        let id = self.vault_id?;
        let left = self.store_for(mode)?.expires(&id)?.since(self.clock.boot());
        (!left.is_zero()).then(|| (mode, minutes_up(left)))
    }

    /// The quick unlock to run on a thread, if one is possible now.
    pub fn quick_job(&self) -> Option<QuickJob> {
        self.quick_offer()?;
        Some(QuickJob {
            store: self.store_for(self.quick_mode?)?.clone(),
            vault_id: self.vault_id?,
            path: self.path.clone()?,
            now: self.clock.boot(),
        })
    }

    /// Why a quick unlock mode is not possible here (`None`: it is), for the page.
    pub fn quick_unavailable(&self, mode: QuickMode) -> Option<Unavailable> {
        match self.store_for(mode) {
            Some(store) => store.available().err(),
            None => Some(match mode {
                QuickMode::Tpm => Unavailable::Tpm,
                _ => Unavailable::Keyring,
            }),
        }
    }

    /// The lock notice, if the last lock was automatic and not dismissed.
    pub fn notice(&self) -> Option<Notice> {
        self.notice
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }
}

impl Drop for Secrets {
    fn drop(&mut self) {
        self.quit();
    }
}

/// The store of one quick unlock (on its thread). `at` is the generation when it began: if a
/// lock, a screen lock or a rule ended quick unlock meanwhile, what was just stored goes again.
fn store_quick_job(
    store: &QuickStore,
    gen: &AtomicU64,
    at: u64,
    id: &Id,
    key: &LockedBytes,
    full_unlock: BootTime,
    expires: BootTime,
) -> bool {
    match store.store(id, key, full_unlock, expires) {
        Ok(()) if gen.load(Ordering::SeqCst) != at => {
            store.clear(id);
            false
        }
        Ok(()) => true,
        Err(err) => {
            log::info!("secrets: quick unlock was not prepared ({err:?})");
            false
        }
    }
}

fn minutes_up(span: Duration) -> u32 {
    u32::try_from(span.as_secs().div_ceil(60).max(1)).unwrap_or(u32::MAX)
}

impl QuickJob {
    /// Opens the vault with the stored key (blocking: the TPM). The result goes to
    /// [`Secrets::opened_quick`]; any failure leaves nothing stored.
    pub fn run(self, env: super::vault2::Env) -> Result<(Vault, BootTime), super::vault2::Error> {
        use super::vault2::{Credential, Error, OpenOptions};
        let Reopened {
            vault_key,
            full_unlock,
        } = self
            .store
            .take(&self.vault_id, self.now)
            .map_err(|_| Error::Unlock)?;
        let vault = Vault::open(
            env,
            &self.path,
            Credential::VaultKey(&vault_key),
            OpenOptions::default(),
        )?;
        Ok((vault, full_unlock))
    }
}

#[cfg(test)]
pub mod testing;
#[cfg(test)]
mod tests;
