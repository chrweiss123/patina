// SPDX-License-Identifier: GPL-3.0-or-later
//! The `[secrets]` settings and the lock rules made of them (Settings, Secrets, "Locking and
//! notices"). Each rule is one of three kinds: **free** (change it as you like), **with warning**
//! (turning the protection down asks for a confirmation the page shows) or **fixed** (no
//! switch). The system policy (`policy.rs`, `[secrets]`) can only tighten a rule, never loosen
//! it; [`SecretSettings::effective`] gives the values that apply and says which ones the policy
//! holds.
//!
//! ```toml
//! [secrets]
//! lock_after_minutes = 15     # idle time, 1 to 240
//! lock_on_screen_lock = true  # turning it off needs a confirmation
//! max_unlocked_hours = 12     # the longest time unlocked: 4, 8, 12 or 24
//! lock_notice = true          # a bar after an automatic lock
//! pending_minutes = 10        # pending accesses expire after this long, 1 to 30
//! quick_unlock = "off"        # off, keyring or tpm (only after the idle lock)
//! quick_unlock_minutes = 60   # how long quick unlock stays possible, 5 to 1440
//! clipboard_clear_seconds = 30 # a copied secret leaves the clipboard (0: never)
//! rotation_days = 0           # reminder for secrets older than this (0: off)
//! script_access = "confirm"   # the level for scripts: free, confirm, confirm-touch, blocked
//! backup_dir = ""             # folder for encrypted backups ("" = none)
//! backup_weekly = false       # write an encrypted backup into it every week while unlocked
//! table_columns = ["user", "place", "source", "changed", "level"] # columns of the entries table (Name is always shown)
//! kdbx_files = []             # KeePass files of the Secrets page: "path" or "path<TAB>key file"
//! ```

use std::time::Duration;

use super::super::vault::Approval;

/// Smallest, default and largest idle time before the vault locks (minutes).
pub const LOCK_MINUTES: (u32, u32, u32) = (1, 15, 240);
/// The longest time the vault may stay unlocked: the choices (hours), and the default.
pub const MAX_HOURS: [u32; 4] = [4, 8, 12, 24];
pub const DEFAULT_MAX_HOURS: u32 = 12;
/// Smallest, default and largest wait of pending accesses (minutes).
pub const PENDING_MINUTES: (u32, u32, u32) = (1, 10, 30);
/// Smallest, default and largest time quick unlock stays possible after the idle lock (minutes).
pub const QUICK_MINUTES: (u32, u32, u32) = (5, 60, 1440);
/// Clipboard clearing: smallest, default and largest (seconds); 0 is "never".
pub const CLIPBOARD_SECONDS: (u32, u32, u32) = (5, 30, 300);

/// The optional columns of the entries table, in the order shown (`vaultui::table::Column::id`).
pub const TABLE_COLUMNS: [&str; 5] = ["user", "place", "source", "changed", "level"];

/// How the vault may be opened again after the idle lock without the password.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum QuickMode {
    #[default]
    Off,
    /// A key in the system keyring.
    Keyring,
    /// A key sealed to the TPM 2.0 with a platform state policy.
    Tpm,
}

impl QuickMode {
    pub const ALL: [QuickMode; 3] = [QuickMode::Off, QuickMode::Keyring, QuickMode::Tpm];

    pub fn id(self) -> &'static str {
        match self {
            QuickMode::Off => "off",
            QuickMode::Keyring => "keyring",
            QuickMode::Tpm => "tpm",
        }
    }

    pub fn from_id(id: &str) -> Option<QuickMode> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }
}

/// The `[secrets]` settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSettings {
    pub lock_after_minutes: u32,
    pub lock_on_screen_lock: bool,
    pub max_unlocked_hours: u32,
    pub lock_notice: bool,
    pub pending_minutes: u32,
    pub quick_unlock: QuickMode,
    pub quick_unlock_minutes: u32,
    pub clipboard_clear_seconds: u32,
    pub rotation_days: u32,
    /// The approval level for every script access (`patina secret get`, `patina run`); a
    /// secret's own level applies where it is stricter.
    pub script_access: Approval,
    /// The folder of the encrypted backups (empty: none; a full path).
    pub backup_dir: String,
    /// A backup is written into `backup_dir` every week while the vault is unlocked.
    pub backup_weekly: bool,
    /// The KeePass files of the Secrets page (see `secret_sources::KdbxFile`); never a password.
    pub kdbx_files: Vec<String>,
    /// The columns of the entries table besides Name, by [`TABLE_COLUMNS`] name.
    pub table_columns: Vec<String>,
}

impl Default for SecretSettings {
    fn default() -> Self {
        Self {
            lock_after_minutes: LOCK_MINUTES.1,
            lock_on_screen_lock: true,
            max_unlocked_hours: DEFAULT_MAX_HOURS,
            lock_notice: true,
            pending_minutes: PENDING_MINUTES.1,
            quick_unlock: QuickMode::Off,
            quick_unlock_minutes: QUICK_MINUTES.1,
            clipboard_clear_seconds: CLIPBOARD_SECONDS.1,
            rotation_days: 0,
            script_access: Approval::Confirm,
            backup_dir: String::new(),
            backup_weekly: false,
            kdbx_files: Vec::new(),
            table_columns: TABLE_COLUMNS.iter().map(|id| (*id).to_owned()).collect(),
        }
    }
}

/// The system policy's say on the vault (`[secrets]` of the policy file). Every field only
/// tightens; [`SecretsPolicy::default`] holds nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecretsPolicy {
    /// The idle time is at most this (minutes).
    pub max_idle_minutes: Option<u32>,
    /// The time unlocked is at most this (hours).
    pub max_unlocked_hours: Option<u32>,
    /// The vault locks with the screen, and the user cannot turn that off.
    pub force_screen_lock: bool,
    /// Pending accesses expire after at most this (minutes).
    pub max_pending_minutes: Option<u32>,
    /// The highest quick unlock allowed: `Off` forbids it, `Tpm` allows only the TPM.
    pub quick_unlock: Option<QuickCeiling>,
    /// A copied secret leaves the clipboard after at most this (seconds).
    pub max_clipboard_seconds: Option<u32>,
}

/// What a policy allows of quick unlock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickCeiling {
    /// None.
    Off,
    /// Only the TPM.
    TpmOnly,
}

impl SecretsPolicy {
    /// The strictest the policy can say (a trusted file that cannot be used).
    pub fn strictest() -> SecretsPolicy {
        SecretsPolicy {
            max_idle_minutes: Some(LOCK_MINUTES.0.max(5)),
            max_unlocked_hours: Some(MAX_HOURS[0]),
            force_screen_lock: true,
            max_pending_minutes: Some(PENDING_MINUTES.0),
            quick_unlock: Some(QuickCeiling::Off),
            max_clipboard_seconds: Some(CLIPBOARD_SECONDS.1),
        }
    }
}

/// The kinds of a rule (the three tags of the page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Free,
    /// Turning the protection down asks for a confirmation (the page shows the warning).
    Warn,
    Fixed,
}

/// The rules of the page "Locking and notices", in the order of the mockup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleId {
    ScreenLock,
    Idle,
    Suspend,
    Quit,
    MaxAge,
    Notice,
    PendingExpiry,
    QuickUnlock,
    ClipboardClear,
}

impl RuleId {
    pub const ALL: [RuleId; 9] = [
        RuleId::ScreenLock,
        RuleId::Idle,
        RuleId::Suspend,
        RuleId::Quit,
        RuleId::MaxAge,
        RuleId::Notice,
        RuleId::PendingExpiry,
        RuleId::QuickUnlock,
        RuleId::ClipboardClear,
    ];

    pub fn strength(self) -> Strength {
        match self {
            RuleId::ScreenLock | RuleId::QuickUnlock => Strength::Warn,
            RuleId::Suspend | RuleId::Quit => Strength::Fixed,
            _ => Strength::Free,
        }
    }

    /// The config key of the setting (None: fixed rules have none).
    #[cfg(test)]
    pub fn key(self) -> Option<&'static str> {
        match self {
            RuleId::ScreenLock => Some("lock_on_screen_lock"),
            RuleId::Idle => Some("lock_after_minutes"),
            RuleId::Suspend | RuleId::Quit => None,
            RuleId::MaxAge => Some("max_unlocked_hours"),
            RuleId::Notice => Some("lock_notice"),
            RuleId::PendingExpiry => Some("pending_minutes"),
            RuleId::QuickUnlock => Some("quick_unlock"),
            RuleId::ClipboardClear => Some("clipboard_clear_seconds"),
        }
    }

    /// The name of the rule on the page.
    pub fn title(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            RuleId::ScreenLock => tr("Lock when the screen locks"),
            RuleId::Idle => tr("Lock after being idle"),
            RuleId::Suspend => tr("Lock when the machine goes to sleep"),
            RuleId::Quit => tr("Lock when Patina quits"),
            RuleId::MaxAge => tr("Unlock again after at most"),
            RuleId::Notice => tr("Notice after an automatic lock"),
            RuleId::PendingExpiry => tr("Pending accesses expire after"),
            RuleId::QuickUnlock => tr("Quick unlock"),
            RuleId::ClipboardClear => tr("Clear a copied secret after"),
        }
    }

    /// The warning a rule of the kind "with warning" shows when it is turned down.
    pub fn warning(self) -> Option<&'static str> {
        use crate::i18n::tr;
        match self {
            RuleId::ScreenLock => Some(tr(
                "Without this, the vault stays open behind a locked screen until the idle time ends. Turn it off only on a machine nobody else can reach.",
            )),
            RuleId::QuickUnlock => Some(tr(
                "Quick unlock opens the vault without the password after the idle lock. Anyone at your unlocked session can use it until it expires.",
            )),
            _ => None,
        }
    }
}

/// The value of a rule as the page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleValue {
    On(bool),
    Minutes(u32),
    Hours(u32),
    Seconds(u32),
    Always,
    Quick(QuickMode),
}

/// One rule with what applies: the strength, the value and whether the policy holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: RuleId,
    pub strength: Strength,
    pub value: RuleValue,
    /// The policy changed or limits the value (the page greys the control out or shows the
    /// limit).
    pub held_by_policy: bool,
}

/// What applies now: the settings, tightened by the policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockRules {
    pub idle: Duration,
    pub screen_lock: bool,
    pub max_unlocked: Duration,
    pub notice: bool,
    pub pending: Duration,
    pub quick: QuickMode,
    pub quick_expiry: Duration,
    /// `None`: never.
    pub clipboard_clear: Option<Duration>,
    held: [bool; RuleId::ALL.len()],
}

impl LockRules {
    /// The rules as the page lists them.
    pub fn rules(&self) -> Vec<Rule> {
        RuleId::ALL
            .iter()
            .map(|&id| Rule {
                id,
                strength: id.strength(),
                value: self.value(id),
                held_by_policy: self.held[id as usize],
            })
            .collect()
    }

    pub fn value(&self, id: RuleId) -> RuleValue {
        let minutes = |d: Duration| u32::try_from(d.as_secs() / 60).unwrap_or(u32::MAX);
        match id {
            RuleId::ScreenLock => RuleValue::On(self.screen_lock),
            RuleId::Idle => RuleValue::Minutes(minutes(self.idle)),
            RuleId::Suspend | RuleId::Quit => RuleValue::Always,
            RuleId::MaxAge => RuleValue::Hours(minutes(self.max_unlocked) / 60),
            RuleId::Notice => RuleValue::On(self.notice),
            RuleId::PendingExpiry => RuleValue::Minutes(minutes(self.pending)),
            RuleId::QuickUnlock => RuleValue::Quick(self.quick),
            RuleId::ClipboardClear => RuleValue::Seconds(
                self.clipboard_clear
                    .map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX)),
            ),
        }
    }

    #[cfg(test)]
    pub fn held(&self, id: RuleId) -> bool {
        self.held[id as usize]
    }
}

impl SecretSettings {
    pub fn clamped(mut self) -> Self {
        self.lock_after_minutes = self
            .lock_after_minutes
            .clamp(LOCK_MINUTES.0, LOCK_MINUTES.2);
        // The nearest choice at or above (a value of 3.0, up to 720 minutes, is not a choice).
        self.max_unlocked_hours = MAX_HOURS
            .into_iter()
            .find(|hours| *hours >= self.max_unlocked_hours)
            .unwrap_or(MAX_HOURS[MAX_HOURS.len() - 1]);
        self.pending_minutes = self
            .pending_minutes
            .clamp(PENDING_MINUTES.0, PENDING_MINUTES.2);
        self.quick_unlock_minutes = self
            .quick_unlock_minutes
            .clamp(QUICK_MINUTES.0, QUICK_MINUTES.2);
        if self.clipboard_clear_seconds != 0 {
            self.clipboard_clear_seconds = self
                .clipboard_clear_seconds
                .clamp(CLIPBOARD_SECONDS.0, CLIPBOARD_SECONDS.2);
        }
        self.rotation_days = self.rotation_days.min(3650);
        self.kdbx_files
            .truncate(crate::modules::secrets::sources::MAX_FILES);
        // Known names only, in the order of the table, each once.
        self.table_columns = TABLE_COLUMNS
            .iter()
            .filter(|id| self.table_columns.iter().any(|own| own == *id))
            .map(|id| (*id).to_owned())
            .collect();
        self
    }

    /// The rules that apply under `policy`: the settings, tightened.
    pub fn effective(&self, policy: &SecretsPolicy) -> LockRules {
        let own = self.clone().clamped();
        let mut held = [false; RuleId::ALL.len()];
        let mut hold = |id: RuleId, tightened: bool| held[id as usize] = tightened;

        let mut idle = own.lock_after_minutes;
        if let Some(max) = policy.max_idle_minutes {
            hold(RuleId::Idle, true);
            idle = idle.min(max.max(1));
        }
        let mut hours = own.max_unlocked_hours;
        if let Some(max) = policy.max_unlocked_hours {
            hold(RuleId::MaxAge, true);
            hours = hours.min(max.max(1));
        }
        let mut screen_lock = own.lock_on_screen_lock;
        if policy.force_screen_lock {
            hold(RuleId::ScreenLock, true);
            screen_lock = true;
        }
        let mut pending = own.pending_minutes;
        if let Some(max) = policy.max_pending_minutes {
            hold(RuleId::PendingExpiry, true);
            pending = pending.min(max.max(1));
        }
        let mut quick = own.quick_unlock;
        if let Some(ceiling) = policy.quick_unlock {
            hold(RuleId::QuickUnlock, true);
            quick = match (ceiling, quick) {
                (QuickCeiling::Off, _) => QuickMode::Off,
                (QuickCeiling::TpmOnly, QuickMode::Keyring) => QuickMode::Off,
                (QuickCeiling::TpmOnly, other) => other,
            };
        }
        let mut clipboard = own.clipboard_clear_seconds;
        if let Some(max) = policy.max_clipboard_seconds {
            hold(RuleId::ClipboardClear, true);
            clipboard = if clipboard == 0 {
                max
            } else {
                clipboard.min(max)
            };
        }
        LockRules {
            idle: Duration::from_secs(u64::from(idle) * 60),
            screen_lock,
            max_unlocked: Duration::from_secs(u64::from(hours) * 3600),
            notice: own.lock_notice,
            pending: Duration::from_secs(u64::from(pending) * 60),
            quick,
            quick_expiry: Duration::from_secs(u64::from(own.quick_unlock_minutes) * 60),
            clipboard_clear: (clipboard != 0).then(|| Duration::from_secs(u64::from(clipboard))),
            held,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_documented_ones() {
        let rules = SecretSettings::default().effective(&SecretsPolicy::default());
        assert_eq!(rules.idle, Duration::from_secs(15 * 60));
        assert!(rules.screen_lock && rules.notice);
        assert_eq!(rules.max_unlocked, Duration::from_secs(12 * 3600));
        assert_eq!(rules.pending, Duration::from_secs(10 * 60));
        assert_eq!(rules.quick, QuickMode::Off);
        assert_eq!(rules.clipboard_clear, Some(Duration::from_secs(30)));
        assert!(RuleId::ALL.iter().all(|id| !rules.held(*id)));
    }

    #[test]
    fn clamping_keeps_values_in_their_ranges_and_snaps_hours_to_a_choice() {
        let own = SecretSettings {
            lock_after_minutes: 720,
            max_unlocked_hours: 9,
            pending_minutes: 0,
            quick_unlock_minutes: 1,
            clipboard_clear_seconds: 1,
            rotation_days: 99_999,
            ..SecretSettings::default()
        }
        .clamped();
        assert_eq!(own.lock_after_minutes, 240);
        assert_eq!(own.max_unlocked_hours, 12);
        assert_eq!(own.pending_minutes, 1);
        assert_eq!(own.quick_unlock_minutes, 5);
        assert_eq!(own.clipboard_clear_seconds, 5);
        assert_eq!(own.rotation_days, 3650);
        let huge = SecretSettings {
            max_unlocked_hours: 100,
            ..SecretSettings::default()
        }
        .clamped();
        assert_eq!(huge.max_unlocked_hours, 24);
        let never = SecretSettings {
            clipboard_clear_seconds: 0,
            ..SecretSettings::default()
        }
        .clamped();
        assert_eq!(never.clipboard_clear_seconds, 0);
    }

    #[test]
    fn the_policy_only_tightens() {
        let loose = SecretSettings {
            lock_after_minutes: 200,
            max_unlocked_hours: 24,
            lock_on_screen_lock: false,
            pending_minutes: 30,
            quick_unlock: QuickMode::Keyring,
            clipboard_clear_seconds: 0,
            ..SecretSettings::default()
        };
        let policy = SecretsPolicy {
            max_idle_minutes: Some(10),
            max_unlocked_hours: Some(8),
            force_screen_lock: true,
            max_pending_minutes: Some(5),
            quick_unlock: Some(QuickCeiling::Off),
            max_clipboard_seconds: Some(20),
        };
        let rules = loose.effective(&policy);
        assert_eq!(rules.idle, Duration::from_secs(600));
        assert_eq!(rules.max_unlocked, Duration::from_secs(8 * 3600));
        assert!(rules.screen_lock);
        assert_eq!(rules.pending, Duration::from_secs(300));
        assert_eq!(rules.quick, QuickMode::Off);
        assert_eq!(rules.clipboard_clear, Some(Duration::from_secs(20)));
        assert!(RuleId::ALL
            .iter()
            .filter(|id| id.key().is_some())
            .all(|id| rules.held(*id) || *id == RuleId::Notice));
        // A stricter own value stays: the policy never loosens.
        let strict = SecretSettings {
            lock_after_minutes: 2,
            quick_unlock: QuickMode::Tpm,
            clipboard_clear_seconds: 10,
            ..SecretSettings::default()
        };
        let policy = SecretsPolicy {
            max_idle_minutes: Some(10),
            quick_unlock: Some(QuickCeiling::TpmOnly),
            max_clipboard_seconds: Some(20),
            ..SecretsPolicy::default()
        };
        let rules = strict.effective(&policy);
        assert_eq!(rules.idle, Duration::from_secs(120));
        assert_eq!(rules.quick, QuickMode::Tpm);
        assert_eq!(rules.clipboard_clear, Some(Duration::from_secs(10)));
        let keyring = SecretSettings {
            quick_unlock: QuickMode::Keyring,
            ..SecretSettings::default()
        };
        assert_eq!(keyring.effective(&policy).quick, QuickMode::Off);
    }

    #[test]
    fn the_rules_come_in_the_order_of_the_page_with_their_kinds() {
        let rules = SecretSettings::default()
            .effective(&SecretsPolicy::default())
            .rules();
        let kinds: Vec<_> = rules.iter().map(|rule| rule.strength).collect();
        assert_eq!(rules[0].id, RuleId::ScreenLock);
        assert_eq!(kinds[0], Strength::Warn);
        assert_eq!(kinds[2], Strength::Fixed);
        assert_eq!(kinds[3], Strength::Fixed);
        assert_eq!(rules[2].value, RuleValue::Always);
        assert!(RuleId::ScreenLock.warning().is_some());
        assert!(RuleId::Idle.warning().is_none());
    }
}
