// SPDX-License-Identifier: GPL-3.0-or-later
//! The performance meter in the header bar (off by default): CPU, load, memory, network, VPN,
//! a clock and many optional values of this computer, read from `/proc` and `/sys` only.
//!
//! One background thread (`collect.rs`) samples only what is shown, at the chosen interval
//! (at least every 5 s without focus, paused while no window is visible) and sends the texts
//! to the window only when one of them changed. Its state (the counters of the last sample,
//! the history of the detail card) is kept between restarts of the thread in a shared slot.
//! Nothing is ever started and nothing goes over the network.

pub mod card;
pub mod collect;
pub mod fs;
pub mod history;
pub mod nvml;
pub mod sample;
pub mod view;
pub mod vpn;

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::Subscription;

use crate::clock::ClockZone;
use crate::config::MeterSettings;

/// A network interface name (at most 15 bytes, `[A-Za-z0-9_.-]`), small enough to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IfName {
    bytes: [u8; 15],
    len: u8,
}

impl IfName {
    pub fn new(name: &str) -> Option<Self> {
        let ok = !name.is_empty()
            && name.len() <= 15
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
        if !ok {
            return None;
        }
        let mut bytes = [0; 15];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Some(Self {
            bytes,
            len: name.len() as u8,
        })
    }

    pub fn as_str(&self) -> &str {
        // Only ASCII went in.
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}

/// The name of a time zone of the system database (`America/New_York`), for an extra clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZoneName {
    bytes: [u8; ZoneName::MAX],
    len: u8,
}

impl ZoneName {
    /// The longest name (the longest in the database has 32 characters).
    pub const MAX: usize = 40;

    pub fn new(name: &str) -> Option<Self> {
        if name.len() > Self::MAX || !crate::plugin::timezone::valid_name(name) {
            return None;
        }
        let mut bytes = [0; Self::MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Some(Self {
            bytes,
            len: name.len() as u8,
        })
    }

    pub fn as_str(&self) -> &str {
        // Only ASCII went in.
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}

/// One value the meter can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    Cpu,
    CpuCores,
    CpuFreq,
    Load1,
    Load5,
    Load15,
    Ram,
    Swap,
    PsiCpu,
    PsiMem,
    PsiIo,
    Net,
    NetIf(IfName),
    Vpn,
    Disk,
    DiskFill,
    Temp,
    Fan,
    Gpu,
    GpuTemp,
    Battery,
    Uptime,
    Clock,
    ClockOther,
    /// A clock in a time zone of the system database.
    Zone(ZoneName),
    SelfCpu,
    SelfRam,
    Ssh,
}

/// The items shown when the meter is switched on and nothing else was chosen.
pub const DEFAULT_ITEMS: [&str; 7] = ["cpu", "load1", "ram", "net", "vpn", "clock", "clock_other"];
/// The interval between samples: default, shortest, longest (milliseconds).
pub const INTERVAL_MS: (u32, u32, u32) = (2000, 500, 60_000);
/// The interval while no Patina window has the focus, at least.
pub const UNFOCUSED: Duration = Duration::from_secs(5);
/// The most items the meter shows.
pub const MAX_ITEMS: usize = 32;

impl Item {
    /// Every item except the per-interface network ones and the time zone clocks, in the order
    /// of the settings page.
    pub const ALL: [Item; 26] = [
        Item::Cpu,
        Item::CpuCores,
        Item::CpuFreq,
        Item::Load1,
        Item::Load5,
        Item::Load15,
        Item::Ram,
        Item::Swap,
        Item::PsiCpu,
        Item::PsiMem,
        Item::PsiIo,
        Item::Net,
        Item::Vpn,
        Item::Disk,
        Item::DiskFill,
        Item::Temp,
        Item::Fan,
        Item::Gpu,
        Item::GpuTemp,
        Item::Battery,
        Item::Uptime,
        Item::Clock,
        Item::ClockOther,
        Item::SelfCpu,
        Item::SelfRam,
        Item::Ssh,
    ];

    /// The id in the config file (`cpu`, `net:wlan0`, `tz:Asia/Tokyo`).
    pub fn id(&self) -> String {
        match self {
            Item::NetIf(name) => format!("net:{}", name.as_str()),
            Item::Zone(name) => format!("tz:{}", name.as_str()),
            _ => self.static_id().unwrap_or_default().to_owned(),
        }
    }

    /// The id of every item but the per-interface network ones and the time zone clocks
    /// (`None` for those).
    pub fn static_id(self) -> Option<&'static str> {
        Some(match self {
            Item::Cpu => "cpu",
            Item::CpuCores => "cpu_cores",
            Item::CpuFreq => "cpu_freq",
            Item::Load1 => "load1",
            Item::Load5 => "load5",
            Item::Load15 => "load15",
            Item::Ram => "ram",
            Item::Swap => "swap",
            Item::PsiCpu => "psi_cpu",
            Item::PsiMem => "psi_mem",
            Item::PsiIo => "psi_io",
            Item::Net => "net",
            Item::NetIf(_) => return None,
            Item::Vpn => "vpn",
            Item::Disk => "disk",
            Item::DiskFill => "disk_fill",
            Item::Temp => "temp",
            Item::Fan => "fan",
            Item::Gpu => "gpu",
            Item::GpuTemp => "gpu_temp",
            Item::Battery => "battery",
            Item::Uptime => "uptime",
            Item::Clock => "clock",
            Item::ClockOther => "clock_other",
            Item::Zone(_) => return None,
            Item::SelfCpu => "self_cpu",
            Item::SelfRam => "self_ram",
            Item::Ssh => "ssh",
        })
    }

    pub fn from_id(id: &str) -> Option<Item> {
        let id = id.trim();
        if let Some(name) = id.strip_prefix("net:") {
            return IfName::new(name).map(Item::NetIf);
        }
        if let Some(name) = id.strip_prefix("tz:") {
            return ZoneName::new(name).map(Item::Zone);
        }
        Item::ALL
            .into_iter()
            .find(|item| item.static_id() == Some(id))
    }

    /// The thresholds (warn, critical) when the user set none; `None`: the item has no colours.
    /// Load counts per CPU core; for the battery lower is worse.
    pub fn default_thresholds(&self) -> Option<(f32, f32)> {
        Some(match self {
            Item::Cpu | Item::CpuCores => (70.0, 90.0),
            Item::Load1 | Item::Load5 | Item::Load15 => (0.8, 1.2),
            Item::Ram => (80.0, 95.0),
            Item::Swap => (50.0, 80.0),
            Item::PsiCpu | Item::PsiMem | Item::PsiIo => (10.0, 30.0),
            Item::DiskFill => (85.0, 95.0),
            Item::Temp | Item::GpuTemp => (75.0, 90.0),
            Item::Gpu => (80.0, 95.0),
            Item::Battery => (20.0, 10.0),
            Item::SelfCpu => (50.0, 100.0),
            Item::SelfRam => (1024.0, 2048.0),
            _ => return None,
        })
    }

    /// Lower values are the bad ones (the battery).
    pub fn inverted(&self) -> bool {
        *self == Item::Battery
    }
}

/// How a value stands against its thresholds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warn,
    Critical,
}

/// The level of `value` for `(warn, crit)`; `inverted`: below the thresholds is bad.
pub fn level(value: f32, (warn, crit): (f32, f32), inverted: bool) -> Level {
    if inverted {
        if value <= crit {
            Level::Critical
        } else if value <= warn {
            Level::Warn
        } else {
            Level::Normal
        }
    } else if value >= crit {
        Level::Critical
    } else if value >= warn {
        Level::Warn
    } else {
        Level::Normal
    }
}

/// The thresholds of `item` in `settings` (the user's, else the defaults).
pub fn thresholds(settings: &MeterSettings, item: Item) -> Option<(f32, f32)> {
    let defaults = item.default_thresholds()?;
    // Only items with a static id have default thresholds.
    let id = item.static_id();
    Some(
        settings
            .thresholds
            .iter()
            .find(|(key, _, _)| Some(key.as_str()) == id)
            .map_or(defaults, |(_, warn, crit)| (*warn, *crit)),
    )
}

/// The items of `settings` in their order (unknown ids are dropped; none: the defaults).
pub fn items(settings: &MeterSettings) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for id in &settings.items {
        if let Some(item) = Item::from_id(id) {
            if !items.contains(&item) && items.len() < MAX_ITEMS {
                items.push(item);
            }
        }
    }
    if items.is_empty() {
        items = DEFAULT_ITEMS
            .iter()
            .filter_map(|id| Item::from_id(id))
            .collect();
    }
    items
}

/// What the collector measures and where (the part of the settings that needs a new thread).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Plan {
    pub items: Vec<Item>,
    pub vpn_globs: Vec<String>,
    /// Tunnels count by their type too (WireGuard, tun, tap), whatever their name.
    pub vpn_by_type: bool,
    /// Display names of tunnels (`wg0=Firma`).
    pub vpn_names: Vec<crate::config::VpnName>,
    pub net_globs: Vec<String>,
    /// Empty: all physical disks.
    pub disk: String,
    pub mount: String,
    /// Empty: the CPU package, found automatically.
    pub temp_sensor: String,
    /// Empty: found automatically.
    pub gpu_card: String,
    pub clock: ClockZone,
    /// The detail card is open: history goes along, and the top processes are measured.
    pub card: bool,
}

impl Plan {
    pub fn new(settings: &MeterSettings, card: bool) -> Self {
        Self {
            items: items(settings),
            vpn_globs: settings.vpn_interfaces.clone(),
            vpn_by_type: settings.vpn_by_type,
            vpn_names: settings.vpn_names.clone(),
            net_globs: settings.net_interfaces.clone(),
            disk: settings.disk_device.clone(),
            mount: settings.mount.clone(),
            temp_sensor: settings.temp_sensor.clone(),
            gpu_card: settings.gpu_card.clone(),
            clock: settings.clock,
            card,
        }
    }

    pub fn has(&self, item: Item) -> bool {
        self.items.contains(&item)
    }

    fn any(&self, items: &[Item]) -> bool {
        items.iter().any(|item| self.has(*item))
    }

    pub fn needs_stat(&self) -> bool {
        self.card || self.any(&[Item::Cpu, Item::CpuCores, Item::SelfCpu])
    }

    pub fn needs_net(&self) -> bool {
        self.has(Item::Net) || self.items.iter().any(|i| matches!(i, Item::NetIf(_)))
    }

    pub fn needs_load(&self) -> bool {
        self.any(&[Item::Load1, Item::Load5, Item::Load15])
    }

    pub fn needs_meminfo(&self) -> bool {
        self.any(&[Item::Ram, Item::Swap])
    }

    pub fn needs_hwmon(&self) -> bool {
        self.any(&[Item::Temp, Item::Fan])
    }

    pub fn needs_gpu(&self) -> bool {
        self.any(&[Item::Gpu, Item::GpuTemp])
    }
}

/// The text of an item that could not be measured.
const UNKNOWN: &str = "–";

/// One item as the header shows it: short texts that only change when the shown value does.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub item: Item,
    /// The value (`37%`), at most `view::max_chars(item)` characters; `–` when unknown.
    pub text: String,
    /// The second value of network and disk (sent / written).
    pub second: Option<String>,
    /// The value in threshold units, rounded like the text; `None`: no colour.
    pub level: Option<f32>,
    /// VPN connected, battery charging.
    pub on: Option<bool>,
    /// Per-core bars (CPU per core): 0..=10 in steps of 10 %.
    pub bars: Vec<u8>,
    /// More precise text for the tooltip and the card (`6.1 / 14.2 GiB`), may be empty.
    pub detail: String,
}

impl Shown {
    pub fn new(item: Item, text: impl Into<String>) -> Self {
        Self {
            item,
            text: text.into(),
            second: None,
            level: None,
            on: None,
            bars: Vec::new(),
            detail: String::new(),
        }
    }

    /// The item could not be measured.
    pub fn unknown(item: Item) -> Self {
        Self::new(item, UNKNOWN)
    }

    /// Whether this is [`Shown::unknown`].
    pub fn is_unknown(&self) -> bool {
        self.text == UNKNOWN
    }
}

/// The texts of all shown items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readings {
    pub items: Vec<Shown>,
}

impl Readings {
    pub fn get(&self, item: Item) -> Option<&Shown> {
        self.items.iter().find(|shown| shown.item == item)
    }
}

/// A process in the top lists of the detail card.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    /// Cleaned for display.
    pub name: String,
    /// CPU in percent of one core.
    pub cpu: f32,
    pub ram_bytes: u64,
}

/// What the detail card shows besides the current texts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardData {
    /// The recent values per item that has numbers, in the order of the items.
    pub history: Vec<(Item, history::Ring)>,
    /// Time of the newest sample (ms since the sampler started).
    pub now_ms: u32,
    /// The five busiest processes by CPU and by memory (`None` until the second sample).
    pub top_cpu: Option<Vec<Proc>>,
    pub top_ram: Option<Vec<Proc>>,
}

/// What the collector sends to the windows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub readings: Readings,
    /// Only while the detail card is open.
    pub card: Option<CardData>,
}

/// The interval to sample at, or `None` to pause: no window is visible. Without focus at
/// most every [`UNFOCUSED`].
pub fn cadence(configured_ms: u32, any_focused: bool, any_visible: bool) -> Option<Duration> {
    if !any_visible {
        return None;
    }
    let interval =
        Duration::from_millis(u64::from(configured_ms.clamp(INTERVAL_MS.1, INTERVAL_MS.2)));
    Some(if any_focused {
        interval
    } else {
        interval.max(UNFOCUSED)
    })
}

/// The collector's state shared with its thread (kept while the thread restarts).
pub type Slot = Arc<Mutex<Option<collect::Sampler>>>;

/// The meter of the application: exists while it is switched on.
#[derive(Default)]
pub struct Meter {
    slot: Slot,
    /// The newest snapshot (empty until the first one arrives).
    pub snapshot: Arc<Snapshot>,
}

/// Identity of the collector subscription: a new plan or interval starts a new thread.
struct Key {
    plan: Plan,
    interval: Duration,
    slot: Slot,
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.plan.hash(state);
        self.interval.hash(state);
        std::ptr::hash(Arc::as_ptr(&self.slot), state);
    }
}

impl Meter {
    pub fn new() -> Self {
        Self::default()
    }

    /// The collector thread for `plan`, sampling every `interval`.
    pub fn subscription(&self, plan: Plan, interval: Duration) -> Subscription<Arc<Snapshot>> {
        let key = Key {
            plan,
            interval,
            slot: self.slot.clone(),
        };
        Subscription::run_with(key, |key| {
            collect::run(key.plan.clone(), key.interval, key.slot.clone())
        })
    }

    /// A snapshot arrived; `false` if it shows nothing new (no redraw needed).
    pub fn receive(&mut self, snapshot: Arc<Snapshot>) -> bool {
        // With the card open every snapshot is new (its time moved, the history grew): the
        // rings are not compared.
        if snapshot.card.is_none() && *snapshot == *self.snapshot {
            return false;
        }
        self.snapshot = snapshot;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_read_back() {
        for item in Item::ALL {
            assert_eq!(Item::from_id(&item.id()), Some(item), "{item:?}");
        }
        let wlan = Item::from_id("net:wlp0s20f3").unwrap();
        assert_eq!(wlan.id(), "net:wlp0s20f3");
        let zone = Item::from_id("tz:America/Argentina/ComodRivadavia").unwrap();
        assert_eq!(zone.id(), "tz:America/Argentina/ComodRivadavia");
        for bad in [
            "",
            "net:",
            "net:a b",
            "net:0123456789abcdef",
            "cpu2",
            "net:a/b",
            "tz:",
            "tz:../etc/passwd",
            "tz:/etc/localtime",
            "tz:CET-1CEST",
            "tz:Europe/Some_Very_Long_Name_Beyond_Forty_Chars",
        ] {
            assert_eq!(Item::from_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn levels_follow_the_thresholds() {
        assert_eq!(level(50.0, (70.0, 90.0), false), Level::Normal);
        assert_eq!(level(70.0, (70.0, 90.0), false), Level::Warn);
        assert_eq!(level(95.0, (70.0, 90.0), false), Level::Critical);
        // The battery: low is bad.
        assert_eq!(level(50.0, (20.0, 10.0), true), Level::Normal);
        assert_eq!(level(15.0, (20.0, 10.0), true), Level::Warn);
        assert_eq!(level(10.0, (20.0, 10.0), true), Level::Critical);
        assert!(Item::Battery.inverted() && !Item::Cpu.inverted());
    }

    #[test]
    fn settings_give_items_and_thresholds() {
        let mut settings = MeterSettings::default();
        assert_eq!(
            items(&settings).iter().map(Item::id).collect::<Vec<_>>(),
            DEFAULT_ITEMS
        );
        settings.items = vec!["ram".into(), "bogus".into(), "ram".into(), "cpu".into()];
        assert_eq!(items(&settings), vec![Item::Ram, Item::Cpu]);
        settings.items.clear();
        assert_eq!(
            items(&settings).len(),
            DEFAULT_ITEMS.len(),
            "none: defaults"
        );
        settings.thresholds = vec![("cpu".into(), 60.0, 85.0)];
        assert_eq!(thresholds(&settings, Item::Cpu), Some((60.0, 85.0)));
        assert_eq!(thresholds(&settings, Item::Ram), Some((80.0, 95.0)));
        assert_eq!(thresholds(&settings, Item::Net), None);
    }

    #[test]
    fn cadence_pauses_and_slows_down() {
        let s = Duration::from_millis;
        assert_eq!(cadence(2000, true, true), Some(s(2000)));
        assert_eq!(cadence(2000, false, true), Some(s(5000)));
        assert_eq!(cadence(10_000, false, true), Some(s(10_000)));
        assert_eq!(cadence(2000, true, false), None);
        assert_eq!(cadence(100, true, true), Some(s(500)), "clamped");
        assert_eq!(cadence(1_000_000, true, true), Some(s(60_000)));
    }

    #[test]
    fn plans_say_what_to_read() {
        let mut settings = MeterSettings {
            items: vec!["cpu".into()],
            ..MeterSettings::default()
        };
        let plan = Plan::new(&settings, false);
        assert!(plan.needs_stat() && !plan.needs_net() && !plan.needs_meminfo());
        settings.items = vec!["net:eth0".into(), "load5".into()];
        let plan = Plan::new(&settings, false);
        assert!(!plan.needs_stat() && plan.needs_net() && plan.needs_load());
        assert!(
            Plan::new(&settings, true).needs_stat(),
            "the card's top list"
        );
    }

    #[test]
    fn equal_snapshots_change_nothing() {
        let mut meter = Meter::new();
        let mut snapshot = Snapshot::default();
        snapshot.readings.items.push(Shown::new(Item::Cpu, "3%"));
        assert!(meter.receive(Arc::new(snapshot.clone())));
        assert!(!meter.receive(Arc::new(snapshot)));
    }
}
