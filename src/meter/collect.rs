// SPDX-License-Identifier: GPL-3.0-or-later
//! The meter's background thread and one sample of it.
//!
//! [`Sampler::sample`] reads what the plan shows (and nothing else) through an [`Fs`], turns
//! counters into rates and shares against the previous sample, records the history and
//! formats the texts. It is synchronous, so tests (and the stress tests) can call it directly.
//! [`run`] is the thread: it samples at the interval and sends a [`Snapshot`] only when a
//! shown text changed (or every time while the detail card is open).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::pin::Pin;
use std::sync::mpsc::{self as std_mpsc, RecvTimeoutError};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc;
use iced::futures::Stream;

use super::fs::{Fs, RealFs, MAX_ENTRIES, MAX_READ};
use super::history::Ring;
use super::sample::{self, CpuTimes};
use super::vpn;
use super::{CardData, Item, Plan, Proc, Readings, Shown, Slot, Snapshot, ZoneName};

/// Sources read less often than every sample.
const FILL_EVERY: Duration = Duration::from_secs(30);
const BATTERY_EVERY: Duration = Duration::from_secs(10);
/// Hardware numbering (hwmon, drm cards, interfaces) changes after a resume or hotplug.
const DISCOVER_EVERY: Duration = Duration::from_secs(60);
/// A source slower than this twice in a row is no longer read (until the meter restarts).
const SLOW: Duration = Duration::from_millis(250);
/// Bounds of the walk through Patina's own processes (ssh count).
const SSH_DEPTH: usize = 6;
const SSH_VISITS: usize = 4096;
/// Small sysfs files and `/proc/<pid>/stat`.
const SMALL: usize = 1024;
/// How many processes the card lists per column.
const TOP: usize = 5;
/// The most cores drawn as bars (more are averaged into groups).
pub const MAX_BARS: usize = 16;

/// Where the values come from on this machine (found by [`discover`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources {
    /// Online CPUs (for load per core).
    pub cpus: usize,
    /// Interfaces the network value adds up.
    pub net: Vec<String>,
    /// Disks the disk rate adds up.
    pub disks: Vec<String>,
    /// `temp*_input` of the chosen sensor, and its name for the tooltip.
    pub temp: Option<(String, String)>,
    pub fans: Vec<String>,
    pub gpu: Option<GpuSource>,
    /// Folders of the batteries.
    pub batteries: Vec<String>,
    /// `scaling_cur_freq` of every CPU.
    pub freqs: Vec<String>,
}

/// The graphics card and the files its values come from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuSource {
    pub card: String,
    pub vendor: u16,
    /// AMD: busy share in percent.
    pub busy: Option<String>,
    /// Intel: the current frequency in MHz.
    pub freq_mhz: Option<String>,
    /// Discrete AMD and Intel cards: milli-degrees.
    pub temp: Option<String>,
}

pub const VENDOR_AMD: u16 = 0x1002;
pub const VENDOR_NVIDIA: u16 = 0x10de;
pub const VENDOR_INTEL: u16 = 0x8086;

/// The state between samples (kept while the thread restarts).
pub struct Sampler {
    epoch: Instant,
    last: Option<Instant>,
    cpu: Vec<(Option<u32>, CpuTimes)>,
    net: HashMap<String, (u64, u64)>,
    disk: HashMap<String, (u64, u64)>,
    self_ticks: Option<u64>,
    /// pid → (start time, ticks) of the last process scan.
    procs: HashMap<u32, (u64, u64)>,
    top_cpu: Option<Vec<Proc>>,
    top_ram: Option<Vec<Proc>>,
    history: BTreeMap<Item, Ring>,
    sources: Sources,
    discovered: Option<(Instant, Plan)>,
    /// The tunnel types looked up, forgotten at every rediscovery.
    vpn_kinds: vpn::Kinds,
    /// The time zones of the zone clocks, read once each (`None`: not in the database).
    pub(crate) zones: HashMap<ZoneName, Option<crate::tzif::Tz>>,
    fill: Option<(Instant, Option<f32>)>,
    battery: Option<(Instant, Option<sample::Battery>)>,
    /// Sources that were slow once, and those no longer read.
    slow: HashSet<&'static str>,
    disabled: HashSet<&'static str>,
    /// Logged once each.
    warned: HashSet<&'static str>,
    /// What was last sent to the windows.
    pub last_sent: Option<Readings>,
    page_size: u64,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

/// Values of one sample that several items share.
#[derive(Default)]
struct Raw {
    seconds: Option<f64>,
    cpu_total: Option<f32>,
    cores: Vec<f32>,
    /// Ticks of all CPUs together since the last sample, divided by the number of CPUs.
    ticks_per_cpu: Option<f64>,
    load: Option<[f32; 3]>,
    mem: sample::MemInfo,
}

impl Sampler {
    pub fn new() -> Self {
        // SAFETY: `sysconf` only reads a configuration value.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Self {
            epoch: Instant::now(),
            last: None,
            cpu: Vec::new(),
            net: HashMap::new(),
            disk: HashMap::new(),
            self_ticks: None,
            procs: HashMap::new(),
            top_cpu: None,
            top_ram: None,
            history: BTreeMap::new(),
            sources: Sources::default(),
            discovered: None,
            vpn_kinds: vpn::Kinds::new(),
            zones: HashMap::new(),
            fill: None,
            battery: None,
            slow: HashSet::new(),
            disabled: HashSet::new(),
            warned: HashSet::new(),
            last_sent: None,
            page_size: u64::try_from(page_size)
                .ok()
                .filter(|p| *p > 0)
                .unwrap_or(4096),
        }
    }

    /// Whether the counters of the last sample are missing or older than `stale`: rates
    /// against them would be averages over a long pause.
    pub fn needs_baseline(&self, now: Instant, stale: Duration) -> bool {
        self.last
            .is_none_or(|last| now.saturating_duration_since(last) > stale)
    }

    /// Time since the last sample.
    pub fn since_last(&self, now: Instant) -> Option<Duration> {
        self.last.map(|last| now.saturating_duration_since(last))
    }

    /// One sample of everything `plan` shows, at `now` (monotonic) and `wall` (Unix seconds,
    /// for the clock). Counters older than `stale` are taken as a new start.
    pub fn sample(
        &mut self,
        fs: &dyn Fs,
        plan: &Plan,
        now: Instant,
        wall: u64,
        stale: Duration,
    ) -> Readings {
        if self.needs_baseline(now, stale) {
            self.forget_counters();
        }
        let rediscover = self.discovered.as_ref().is_none_or(|(at, seen)| {
            seen != plan || now.saturating_duration_since(*at) >= DISCOVER_EVERY
        });
        if rediscover {
            self.sources = discover(fs, plan);
            self.discovered = Some((now, plan.clone()));
            self.vpn_kinds.clear();
        }
        let mut raw = Raw {
            seconds: self
                .last
                .map(|last| now.saturating_duration_since(last).as_secs_f64())
                .filter(|s| *s > 0.0),
            ..Raw::default()
        };
        if plan.needs_stat() {
            self.read_stat(fs, &mut raw);
        }
        if plan.needs_load() {
            raw.load = fs
                .read("/proc/loadavg", SMALL)
                .and_then(|t| sample::parse_loadavg(&t));
        }
        if plan.needs_meminfo() {
            raw.mem = fs
                .read("/proc/meminfo", MAX_READ)
                .map(|t| sample::parse_meminfo(&t))
                .unwrap_or_default();
        }
        let net = if plan.needs_net() {
            self.read_net(fs, &raw)
        } else {
            HashMap::new()
        };
        let mut items = Vec::with_capacity(plan.items.len());
        for &item in &plan.items {
            let shown = self.item(fs, plan, item, &raw, &net, now, wall);
            items.push(shown);
        }
        if plan.card {
            self.scan_procs(fs, &raw);
        } else {
            // A scan from before the card was closed is no baseline: the ticks since then
            // against one interval's would show far too much CPU when it opens again.
            self.procs.clear();
            self.top_cpu = None;
        }
        let t_ms = self.t_ms(now);
        for shown in &items {
            if let Some((value, second)) = history_value(shown, &raw, &net) {
                self.history
                    .entry(shown.item)
                    .or_default()
                    .push(t_ms, value, second);
            }
        }
        // Items no longer shown keep no history.
        self.history.retain(|item, _| plan.items.contains(item));
        self.last = Some(now);
        Readings { items }
    }

    /// The snapshot to send for `readings`: with the card's data while it is open.
    pub fn snapshot(&self, plan: &Plan, readings: Readings, now: Instant) -> Snapshot {
        let card = plan.card.then(|| CardData {
            history: plan
                .items
                .iter()
                .filter_map(|item| Some((*item, self.history.get(item)?)))
                .filter(|(_, ring)| !ring.is_empty())
                .map(|(item, ring)| (item, ring.clone()))
                .collect(),
            now_ms: self.t_ms(now),
            top_cpu: self.top_cpu.clone(),
            top_ram: self.top_ram.clone(),
        });
        Snapshot { readings, card }
    }

    fn t_ms(&self, now: Instant) -> u32 {
        u32::try_from(now.saturating_duration_since(self.epoch).as_millis()).unwrap_or(u32::MAX)
    }

    fn forget_counters(&mut self) {
        self.cpu.clear();
        self.net.clear();
        self.disk.clear();
        self.self_ticks = None;
        self.procs.clear();
        self.last = None;
    }

    fn warn_once(&mut self, key: &'static str, message: &str) {
        if self.warned.insert(key) {
            log::warn!("meter: {message}");
        }
    }

    /// Runs a read of `source` unless it was turned off for being slow; a read slower than
    /// [`SLOW`] twice in a row turns it off.
    fn timed<T>(&mut self, source: &'static str, read: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if self.disabled.contains(source) {
            return None;
        }
        let started = Instant::now();
        let value = read(self);
        if started.elapsed() > SLOW {
            if !self.slow.insert(source) {
                self.disabled.insert(source);
                log::warn!("meter: reading {source} is too slow; it is no longer read");
            }
        } else {
            self.slow.remove(source);
        }
        Some(value)
    }

    fn read_stat(&mut self, fs: &dyn Fs, raw: &mut Raw) {
        let Some(text) = fs.read("/proc/stat", MAX_READ) else {
            return;
        };
        let lines = sample::parse_cpu_lines(&text);
        let previous = |index: Option<u32>| {
            self.cpu
                .iter()
                .find(|(i, _)| *i == index)
                .map(|(_, times)| *times)
        };
        if let Some((_, all)) = lines.iter().find(|(index, _)| index.is_none()) {
            if let Some(prev) = previous(None) {
                raw.cpu_total = all.busy_since(&prev);
                let cores = lines.iter().filter(|(index, _)| index.is_some()).count();
                if let Some(delta) = all.total.checked_sub(prev.total) {
                    raw.ticks_per_cpu =
                        Some(delta as f64 / cores.max(1) as f64).filter(|t| *t > 0.0);
                }
            }
        }
        raw.cores = lines
            .iter()
            .filter(|(index, _)| index.is_some())
            .map(|(index, times)| {
                previous(*index)
                    .and_then(|prev| times.busy_since(&prev))
                    .unwrap_or(0.0)
            })
            .collect();
        self.cpu = lines;
    }

    /// Rates per interface in bytes per second: (received, sent).
    fn read_net(&mut self, fs: &dyn Fs, raw: &Raw) -> HashMap<String, (f64, f64)> {
        let Some(text) = fs.read("/proc/net/dev", MAX_READ) else {
            return HashMap::new();
        };
        let counters = sample::parse_net_dev(&text);
        let mut rates = HashMap::new();
        if let Some(seconds) = raw.seconds {
            for (name, rx, tx) in &counters {
                if let Some((prev_rx, prev_tx)) = self.net.get(name) {
                    if let (Some(rx), Some(tx)) = (
                        sample::rate(*prev_rx, *rx, seconds),
                        sample::rate(*prev_tx, *tx, seconds),
                    ) {
                        rates.insert(name.clone(), (rx, tx));
                    }
                }
            }
        }
        self.net = counters
            .into_iter()
            .map(|(name, rx, tx)| (name, (rx, tx)))
            .collect();
        rates
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one call site; the values of one sample"
    )]
    fn item(
        &mut self,
        fs: &dyn Fs,
        plan: &Plan,
        item: Item,
        raw: &Raw,
        net: &HashMap<String, (f64, f64)>,
        now: Instant,
        wall: u64,
    ) -> Shown {
        let percent = |value: Option<f32>| match value {
            Some(v) => {
                let mut shown = Shown::new(item, sample::fmt_percent(v));
                shown.level = Some(v.clamp(0.0, 100.0).round());
                shown
            }
            None => Shown::unknown(item),
        };
        match item {
            Item::Cpu => percent(raw.cpu_total),
            Item::CpuCores => cores(raw),
            Item::CpuFreq => self
                .timed("cpufreq", |this| max_reading(fs, &this.sources.freqs))
                .flatten()
                .map_or(Shown::unknown(item), |khz| {
                    Shown::new(item, sample::fmt_freq_khz(khz))
                }),
            Item::Load1 | Item::Load5 | Item::Load15 => match raw.load {
                Some(load) => {
                    let value = load[load_index(item)];
                    let mut shown = Shown::new(item, sample::fmt_load(value));
                    let per_cpu = value / self.sources.cpus.max(1) as f32;
                    shown.level = Some((per_cpu * 100.0).round() / 100.0);
                    shown.detail = format!("{} CPUs", self.sources.cpus.max(1));
                    shown
                }
                None => Shown::unknown(item),
            },
            Item::Ram => {
                let mut shown = percent(raw.mem.used_percent());
                if let (Some(total), Some(available)) = (raw.mem.total, raw.mem.available) {
                    shown.detail = format!(
                        "{:.1} / {:.1} GiB",
                        total.saturating_sub(available) as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    );
                }
                shown
            }
            Item::Swap => percent(raw.mem.swap_percent()),
            Item::PsiCpu | Item::PsiMem | Item::PsiIo => {
                let file = match item {
                    Item::PsiCpu => "/proc/pressure/cpu",
                    Item::PsiMem => "/proc/pressure/memory",
                    _ => "/proc/pressure/io",
                };
                match fs.read(file, SMALL).and_then(|t| sample::parse_psi(&t)) {
                    Some(psi) => {
                        let mut shown = percent(Some(psi.some10));
                        if let Some(full) = psi.full10 {
                            shown.detail = format!("full {full:.0}%");
                        }
                        shown
                    }
                    None => Shown::unknown(item),
                }
            }
            Item::Net | Item::NetIf(_) => {
                let rates: Vec<(f64, f64)> = match item {
                    Item::NetIf(name) => net.get(name.as_str()).copied().into_iter().collect(),
                    _ => self
                        .sources
                        .net
                        .iter()
                        .filter_map(|name| net.get(name).copied())
                        .collect(),
                };
                if raw.seconds.is_none() || rates.is_empty() {
                    return Shown::unknown(item);
                }
                let (rx, tx) = rates
                    .iter()
                    .fold((0.0, 0.0), |(a, b), (rx, tx)| (a + rx, b + tx));
                let mut shown = Shown::new(item, sample::fmt_bytes(rx));
                shown.second = Some(sample::fmt_bytes(tx));
                shown
            }
            Item::Vpn => vpn::shown(
                &vpn::detect_cached(fs, &plan.vpn_globs, plan.vpn_by_type, &mut self.vpn_kinds),
                &plan.vpn_names,
            ),
            Item::Disk => self.disk_rate(fs, raw),
            Item::DiskFill => {
                let due = self
                    .fill
                    .is_none_or(|(at, _)| now.saturating_duration_since(at) >= FILL_EVERY);
                if due {
                    let mount = plan.mount.clone();
                    let value = self.timed("statvfs", |_| fs.fill(&mount)).flatten();
                    self.fill = Some((now, value));
                }
                let mut shown = percent(self.fill.and_then(|(_, value)| value));
                shown.detail = plan.mount.clone();
                shown
            }
            Item::Temp => {
                let source = self.sources.temp.clone();
                let read = source.as_ref().and_then(|(path, _)| {
                    self.timed("temperature", |_| {
                        fs.read(path, SMALL).and_then(|t| sample::parse_i64(&t))
                    })
                    .flatten()
                });
                match (read, source) {
                    (Some(milli), Some((_, name))) => {
                        let mut shown = Shown::new(item, sample::fmt_temp(milli));
                        shown.level = Some((milli as f32 / 1000.0).round());
                        shown.detail = name;
                        shown
                    }
                    _ => Shown::unknown(item),
                }
            }
            Item::Fan => self
                .timed("fans", |this| max_reading(fs, &this.sources.fans))
                .flatten()
                .map_or(Shown::unknown(item), |rpm| {
                    Shown::new(item, sample::fmt_rpm(rpm))
                }),
            Item::Gpu | Item::GpuTemp => self.gpu(fs, item),
            Item::Battery => {
                let due = self
                    .battery
                    .is_none_or(|(at, _)| now.saturating_duration_since(at) >= BATTERY_EVERY);
                if due {
                    let value = self
                        .timed("battery", |this| {
                            read_batteries(fs, &this.sources.batteries)
                        })
                        .flatten();
                    self.battery = Some((now, value));
                }
                match self.battery.and_then(|(_, value)| value) {
                    Some(battery) => {
                        let mut shown = percent(Some(battery.percent));
                        shown.on = Some(battery.charging);
                        // A full battery on the charger draws nothing: no "0.0 W" then.
                        let mut parts = Vec::new();
                        if battery.watts >= 0.05 {
                            parts.push(format!("{:.1} W", battery.watts));
                        }
                        if let Some(hours) = battery.hours_left {
                            parts.push(sample::fmt_hours(hours));
                        }
                        shown.detail = parts.join(" · ");
                        shown
                    }
                    None => Shown::unknown(item),
                }
            }
            Item::Uptime => fs
                .read("/proc/uptime", SMALL)
                .and_then(|t| sample::parse_uptime(&t))
                .map_or(Shown::unknown(item), |s| {
                    Shown::new(item, sample::fmt_uptime(s))
                }),
            Item::Clock | Item::ClockOther => {
                let zone = if item == Item::Clock {
                    plan.clock
                } else {
                    plan.clock.other()
                };
                let mut shown = Shown::new(item, crate::clock::fmt_hm(wall, zone.offset(wall)));
                if zone == crate::clock::ClockZone::Utc {
                    shown.second = Some("UTC".to_owned());
                } else {
                    shown.detail = crate::clock::zone_caption(zone, wall);
                }
                shown
            }
            Item::Zone(name) => {
                let zone = self
                    .zones
                    .entry(name)
                    .or_insert_with(|| crate::tzif::load(name.as_str()));
                match zone {
                    Some(zone) => {
                        let (offset, abbr) = zone.at(wall as i64);
                        let mut shown = Shown::new(item, crate::clock::fmt_hm(wall, offset));
                        shown.second = Some(abbr.chars().take(5).collect());
                        shown.detail = crate::clock::offset_caption(offset);
                        shown
                    }
                    None => Shown::unknown(item),
                }
            }
            Item::SelfCpu => {
                let ticks = fs
                    .read("/proc/self/stat", SMALL)
                    .and_then(|t| sample::parse_pid_stat(&t))
                    .map(|stat| stat.ticks);
                let value = match (ticks, self.self_ticks, raw.ticks_per_cpu) {
                    (Some(now), Some(prev), Some(per_cpu)) => now
                        .checked_sub(prev)
                        .map(|delta| (delta as f64 / per_cpu * 100.0) as f32),
                    _ => None,
                };
                self.self_ticks = ticks;
                match value {
                    Some(v) => {
                        let v = v.clamp(0.0, 999.0);
                        let mut shown = Shown::new(item, format!("{}%", v.round() as u32));
                        shown.level = Some(v.round());
                        shown
                    }
                    None => Shown::unknown(item),
                }
            }
            Item::SelfRam => match fs
                .read("/proc/self/status", MAX_READ)
                .and_then(|t| sample::parse_vm_rss(&t))
            {
                Some(kib) => {
                    let bytes = kib.saturating_mul(1024);
                    let mut shown = Shown::new(item, sample::fmt_bytes(bytes as f64));
                    shown.level = Some((kib / 1024) as f32);
                    shown
                }
                None => Shown::unknown(item),
            },
            Item::Ssh => match ssh_count(fs) {
                Some(count) => Shown::new(item, sample::fmt_count(count)),
                None => {
                    self.warn_once(
                        "children",
                        "/proc/<pid>/task/<tid>/children is missing; the ssh count stays unknown",
                    );
                    Shown::unknown(item)
                }
            },
        }
    }

    fn disk_rate(&mut self, fs: &dyn Fs, raw: &Raw) -> Shown {
        let Some(text) = fs.read("/proc/diskstats", MAX_READ) else {
            return Shown::unknown(Item::Disk);
        };
        let counters: HashMap<String, (u64, u64)> = sample::parse_diskstats(&text)
            .into_iter()
            .filter(|(name, _, _)| self.sources.disks.contains(name))
            .map(|(name, read, written)| (name, (read, written)))
            .collect();
        let mut total: Option<(f64, f64)> = None;
        if let Some(seconds) = raw.seconds {
            for (name, (read, written)) in &counters {
                let Some((prev_read, prev_written)) = self.disk.get(name) else {
                    continue;
                };
                if let (Some(r), Some(w)) = (
                    sample::rate(*prev_read, *read, seconds),
                    sample::rate(*prev_written, *written, seconds),
                ) {
                    let (a, b) = total.unwrap_or((0.0, 0.0));
                    // Sectors of /proc/diskstats are always 512 bytes.
                    total = Some((a + r * 512.0, b + w * 512.0));
                }
            }
        }
        self.disk = counters;
        match total {
            Some((read, written)) => {
                let mut shown = Shown::new(Item::Disk, sample::fmt_bytes(read + written));
                shown.detail = format!(
                    "↓{} ↑{}",
                    sample::fmt_bytes(read),
                    sample::fmt_bytes(written)
                );
                shown
            }
            None => Shown::unknown(Item::Disk),
        }
    }

    fn gpu(&mut self, fs: &dyn Fs, item: Item) -> Shown {
        let Some(gpu) = self.sources.gpu.clone() else {
            return Shown::unknown(item);
        };
        if gpu.vendor == VENDOR_NVIDIA {
            let reading = self.timed("nvml", |_| super::nvml::read()).flatten();
            let value = reading.and_then(|r| if item == Item::Gpu { r.util } else { r.temp });
            return match value {
                Some(v) if item == Item::Gpu => {
                    let mut shown = Shown::new(item, sample::fmt_percent(v as f32));
                    shown.level = Some(v as f32);
                    if let Some((used, total)) = reading.and_then(|r| r.memory) {
                        shown.detail = format!(
                            "{} / {}",
                            sample::fmt_bytes(used as f64),
                            sample::fmt_bytes(total as f64)
                        );
                    }
                    shown
                }
                Some(v) => {
                    let mut shown = Shown::new(item, format!("{v}°"));
                    shown.level = Some(v as f32);
                    shown
                }
                None => Shown::unknown(item),
            };
        }
        let read = |path: &Option<String>| {
            path.as_ref()
                .and_then(|path| fs.read(path, SMALL))
                .and_then(|t| sample::parse_i64(&t))
        };
        let value = self
            .timed("gpu", |_| {
                if item == Item::GpuTemp {
                    read(&gpu.temp).map(|milli| (milli, true))
                } else if gpu.busy.is_some() {
                    read(&gpu.busy).map(|busy| (busy, false))
                } else {
                    read(&gpu.freq_mhz).map(|mhz| (mhz, false))
                }
            })
            .flatten();
        let mut shown = match value {
            Some((milli, true)) => {
                let mut shown = Shown::new(item, sample::fmt_temp(milli));
                shown.level = Some((milli as f32 / 1000.0).round());
                shown
            }
            Some((busy, false)) if gpu.busy.is_some() => {
                let busy = busy.clamp(0, 100) as f32;
                let mut shown = Shown::new(item, sample::fmt_percent(busy));
                shown.level = Some(busy);
                shown
            }
            Some((mhz, false)) => Shown::new(
                item,
                sample::fmt_freq_khz(u64::try_from(mhz).unwrap_or(0).saturating_mul(1000)),
            ),
            None => Shown::unknown(item),
        };
        shown.detail = gpu.card.clone();
        shown
    }

    /// The top processes by CPU and memory (`/proc/<pid>/stat` of every process).
    fn scan_procs(&mut self, fs: &dyn Fs, raw: &Raw) {
        let mut seen = HashMap::new();
        let mut found = Vec::new();
        for name in fs.list("/proc") {
            let Ok(pid) = name.parse::<u32>() else {
                continue;
            };
            let Some(stat) = fs
                .read(&format!("/proc/{pid}/stat"), SMALL)
                .and_then(|t| sample::parse_pid_stat(&t))
            else {
                continue;
            };
            let cpu = match (self.procs.get(&pid), raw.ticks_per_cpu) {
                (Some((start, ticks)), Some(per_cpu)) if *start == stat.start => stat
                    .ticks
                    .checked_sub(*ticks)
                    .map(|delta| (delta as f64 / per_cpu * 100.0) as f32),
                _ => None,
            };
            seen.insert(pid, (stat.start, stat.ticks));
            found.push(RawProc {
                cpu,
                pid,
                comm: stat.comm,
                ram_bytes: stat.rss_pages.saturating_mul(self.page_size),
            });
        }
        let had_baseline = !self.procs.is_empty() && raw.ticks_per_cpu.is_some();
        self.procs = seen;
        // Sorted by index; the names are cleaned in that order until enough are found, which
        // gives the same lists as leaving out the unnamed processes first.
        let mut by_ram: Vec<usize> = (0..found.len()).collect();
        by_ram.sort_by(|&a, &b| {
            found[b]
                .ram_bytes
                .cmp(&found[a].ram_bytes)
                .then(found[a].pid.cmp(&found[b].pid))
        });
        self.top_ram = Some(top_named(&found, by_ram));
        self.top_cpu = had_baseline.then(|| {
            let cpu = |index: usize| found[index].cpu.unwrap_or(0.0);
            let mut by_cpu: Vec<usize> = (0..found.len())
                .filter(|&index| found[index].cpu.is_some())
                .collect();
            by_cpu.sort_by(|&a, &b| {
                cpu(b)
                    .total_cmp(&cpu(a))
                    .then(found[a].pid.cmp(&found[b].pid))
            });
            top_named(&found, by_cpu)
        });
    }
}

/// CPU per core: bars of at most [`MAX_BARS`] groups in steps of 10 %.
fn cores(raw: &Raw) -> Shown {
    if raw.cores.is_empty() || raw.cpu_total.is_none() {
        return Shown::unknown(Item::CpuCores);
    }
    let groups = raw.cores.len().min(MAX_BARS);
    let per = raw.cores.len().div_ceil(groups);
    let bars: Vec<u8> = raw
        .cores
        .chunks(per)
        .map(|chunk| {
            let average = chunk.iter().sum::<f32>() / chunk.len() as f32;
            (average / 10.0).round().clamp(0.0, 10.0) as u8
        })
        .collect();
    let highest = raw.cores.iter().copied().fold(0.0f32, f32::max);
    let mut shown = Shown::new(Item::CpuCores, sample::fmt_percent(highest));
    shown.level = bars.iter().max().map(|bar| f32::from(*bar) * 10.0);
    shown.bars = bars;
    shown
}

/// The value the history keeps for a shown item (with the second one of network and disk).
fn history_value(
    shown: &Shown,
    raw: &Raw,
    net: &HashMap<String, (f64, f64)>,
) -> Option<(f32, Option<f32>)> {
    if shown.is_unknown() {
        return None;
    }
    match shown.item {
        Item::Cpu => raw.cpu_total.map(|v| (v, None)),
        Item::CpuCores => raw
            .cores
            .iter()
            .copied()
            .reduce(f32::max)
            .map(|v| (v, None)),
        Item::NetIf(name) => net
            .get(name.as_str())
            .map(|(rx, tx)| (*rx as f32, Some(*tx as f32))),
        Item::Net | Item::Disk => parse_back(shown),
        Item::Load1 | Item::Load5 | Item::Load15 => {
            raw.load.map(|load| (load[load_index(shown.item)], None))
        }
        Item::CpuFreq
        | Item::Fan
        | Item::Uptime
        | Item::Clock
        | Item::ClockOther
        | Item::Zone(_)
        | Item::Vpn => None,
        Item::Ssh => shown.text.parse::<f32>().ok().map(|v| (v, None)),
        _ => shown.level.map(|v| (v, None)),
    }
}

/// The position of a load item in the three load averages (1, 5, 15 minutes).
fn load_index(item: Item) -> usize {
    match item {
        Item::Load1 => 0,
        Item::Load5 => 1,
        _ => 2,
    }
}

/// The largest number in the files `paths` (CPU frequencies, fan speeds).
fn max_reading(fs: &dyn Fs, paths: &[String]) -> Option<u64> {
    paths
        .iter()
        .filter_map(|path| fs.read(path, SMALL))
        .filter_map(|t| sample::parse_u64(&t))
        .max()
}

/// A process of the scan before its name is cleaned (only the shown ones are).
struct RawProc {
    cpu: Option<f32>,
    pid: u32,
    comm: String,
    ram_bytes: u64,
}

/// The first [`TOP`] processes of `found` in `order` that have a usable name.
fn top_named(found: &[RawProc], order: Vec<usize>) -> Vec<Proc> {
    order
        .into_iter()
        .filter_map(|index| {
            let raw = &found[index];
            Some(Proc {
                pid: raw.pid,
                name: crate::cleantext::name(&raw.comm, 32)?,
                cpu: raw.cpu.unwrap_or(0.0),
                ram_bytes: raw.ram_bytes,
            })
        })
        .take(TOP)
        .collect()
}

/// Network and disk rates back from their texts (good enough for a sparkline).
fn parse_back(shown: &Shown) -> Option<(f32, Option<f32>)> {
    let bytes = |text: &str| -> Option<f32> {
        let unit = text.chars().last()?;
        let number: f32 = text[..text.len() - unit.len_utf8()].parse().ok()?;
        let power = "BKMGTP".find(unit)?;
        Some(number * 1024f32.powi(power as i32))
    };
    let first = bytes(&shown.text)?;
    Some((first, shown.second.as_deref().and_then(bytes)))
}

fn read_batteries(fs: &dyn Fs, dirs: &[String]) -> Option<sample::Battery> {
    let fields: Vec<sample::BatteryFields> = dirs
        .iter()
        .map(|dir| {
            let text = |name: &str| fs.read(&format!("{dir}/{name}"), SMALL);
            let number = |name: &str| text(name).and_then(|t| sample::parse_u64(&t));
            sample::BatteryFields {
                status: text("status").unwrap_or_default(),
                capacity: number("capacity"),
                energy_now: number("energy_now"),
                energy_full: number("energy_full"),
                charge_now: number("charge_now"),
                charge_full: number("charge_full"),
                power_now: number("power_now"),
                current_now: text("current_now").and_then(|t| sample::parse_i64(&t)),
                voltage_now: number("voltage_now"),
            }
        })
        .collect();
    sample::battery(&fields)
}

/// The ssh and tsh processes below Patina (they are not looked into: a jump host's
/// helper is not counted twice). `None` if the kernel offers no `children` files.
pub fn ssh_count(fs: &dyn Fs) -> Option<usize> {
    let mut queue: Vec<(u32, usize)> = Vec::new();
    let mut any = false;
    for task in fs.list("/proc/self/task") {
        if task.parse::<u32>().is_err() {
            continue;
        }
        if let Some(text) = fs.read(&format!("/proc/self/task/{task}/children"), MAX_READ) {
            any = true;
            queue.extend(
                sample::parse_children(&text)
                    .into_iter()
                    .map(|pid| (pid, 1)),
            );
        }
    }
    if !any {
        return None;
    }
    let mut count = 0;
    let mut visited = HashSet::new();
    while let Some((pid, depth)) = queue.pop() {
        if visited.len() >= SSH_VISITS || !visited.insert(pid) {
            continue;
        }
        let comm = fs
            .read(&format!("/proc/{pid}/comm"), SMALL)
            .unwrap_or_default();
        if matches!(comm.trim_end(), "ssh" | "tsh") {
            count += 1;
            continue;
        }
        if depth < SSH_DEPTH {
            if let Some(text) = fs.read(&format!("/proc/{pid}/task/{pid}/children"), MAX_READ) {
                queue.extend(
                    sample::parse_children(&text)
                        .into_iter()
                        .map(|child| (child, depth + 1)),
                );
            }
        }
    }
    Some(count)
}

/// Finds the files of what `plan` shows (only those: nothing else is looked at).
pub fn discover(fs: &dyn Fs, plan: &Plan) -> Sources {
    let mut sources = Sources {
        cpus: 1,
        ..Sources::default()
    };
    if plan.needs_load() {
        sources.cpus = fs
            .read("/sys/devices/system/cpu/online", SMALL)
            .and_then(|t| parse_cpu_list(&t))
            .unwrap_or(1);
    }
    if plan.has(Item::Net) {
        let mut names = fs.list("/sys/class/net");
        names.sort();
        sources.net = names
            .into_iter()
            .filter(|name| {
                if plan.net_globs.is_empty() {
                    fs.exists(&format!("/sys/class/net/{name}/device"))
                } else {
                    plan.net_globs
                        .iter()
                        .any(|g| crate::guard::glob_match(g, name))
                }
            })
            .collect();
    }
    if plan.has(Item::Disk) {
        sources.disks = if plan.disk.is_empty() {
            let mut names = fs.list("/sys/block");
            names.sort();
            names
                .into_iter()
                .filter(|name| fs.exists(&format!("/sys/block/{name}/device")))
                .collect()
        } else {
            vec![plan.disk.clone()]
        };
    }
    if plan.needs_hwmon() {
        let chips = hwmon_chips(fs);
        if plan.has(Item::Temp) {
            sources.temp = pick_temp(fs, &chips, &plan.temp_sensor);
        }
        if plan.has(Item::Fan) {
            sources.fans = chips
                .iter()
                .flat_map(|chip| {
                    chip.files
                        .iter()
                        .filter(|f| f.starts_with("fan") && f.ends_with("_input"))
                        .map(|f| format!("{}/{f}", chip.dir))
                })
                .collect();
        }
    }
    if plan.needs_gpu() {
        sources.gpu = pick_gpu(fs, &plan.gpu_card);
    }
    if plan.has(Item::Battery) {
        let mut names = fs.list("/sys/class/power_supply");
        names.sort();
        sources.batteries = names
            .into_iter()
            .map(|name| format!("/sys/class/power_supply/{name}"))
            .filter(|dir| {
                let read = |file: &str| fs.read(&format!("{dir}/{file}"), SMALL);
                read("type").is_some_and(|t| t.trim() == "Battery")
                    && read("scope").is_none_or(|s| s.trim() != "Device")
            })
            .collect();
    }
    if plan.has(Item::CpuFreq) {
        let mut cpus: Vec<String> = fs
            .list("/sys/devices/system/cpu")
            .into_iter()
            .filter(|name| {
                name.strip_prefix("cpu")
                    .is_some_and(crate::cleantext::is_digits)
            })
            .collect();
        cpus.sort();
        sources.freqs = cpus
            .into_iter()
            .map(|cpu| format!("/sys/devices/system/cpu/{cpu}/cpufreq/scaling_cur_freq"))
            .filter(|path| fs.exists(path))
            .collect();
    }
    sources
}

/// The number of CPUs in a list like `0-3,5,7-8` (`/sys/devices/system/cpu/online`).
pub fn parse_cpu_list(text: &str) -> Option<usize> {
    let mut count = 0usize;
    for part in text.trim().split(',') {
        let (from, to) = match part.split_once('-') {
            Some((a, b)) => (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?),
            None => {
                let n = part.parse::<usize>().ok()?;
                (n, n)
            }
        };
        count = count.checked_add(to.checked_sub(from)?.checked_add(1)?)?;
    }
    (count > 0).then_some(count.min(MAX_ENTRIES))
}

/// A hardware monitor chip: its folder, name and file names.
struct Chip {
    dir: String,
    name: String,
    files: Vec<String>,
}

fn hwmon_chips(fs: &dyn Fs) -> Vec<Chip> {
    let mut names = fs.list("/sys/class/hwmon");
    // hwmon2 before hwmon10.
    names.sort_by_key(|name| {
        name.trim_start_matches("hwmon")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    names
        .into_iter()
        .map(|entry| {
            let dir = format!("/sys/class/hwmon/{entry}");
            let name = fs
                .read(&format!("{dir}/name"), SMALL)
                .map(|t| t.trim().to_owned())
                .unwrap_or_default();
            let mut files = fs.list(&dir);
            files.sort();
            Chip { dir, name, files }
        })
        .collect()
}

/// The temperature inputs of a chip: (label or `tempN`, path of `tempN_input`).
fn temp_inputs(fs: &dyn Fs, chip: &Chip) -> Vec<(String, String)> {
    let mut inputs: Vec<(u32, String, String)> = chip
        .files
        .iter()
        .filter_map(|f| {
            let n = f.strip_prefix("temp")?.strip_suffix("_input")?;
            let number = n.parse::<u32>().ok()?;
            let label = fs
                .read(&format!("{}/temp{n}_label", chip.dir), SMALL)
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| format!("temp{n}"));
            Some((number, label, format!("{}/{f}", chip.dir)))
        })
        .collect();
    inputs.sort();
    inputs.into_iter().map(|(_, l, p)| (l, p)).collect()
}

/// The sensors offered for the temperature (settings page): `name/label`.
pub fn temp_sensors(fs: &dyn Fs) -> Vec<String> {
    hwmon_chips(fs)
        .iter()
        .flat_map(|chip| {
            temp_inputs(fs, chip)
                .into_iter()
                .map(|(label, _)| format!("{}/{label}", chip.name))
                .collect::<Vec<_>>()
        })
        .take(64)
        .collect()
}

/// The chosen sensor (`name/label`), or the CPU package found automatically: (path, name).
fn pick_temp(fs: &dyn Fs, chips: &[Chip], chosen: &str) -> Option<(String, String)> {
    let find = |name: &str, label: Option<&str>| {
        chips
            .iter()
            .filter(|chip| chip.name == name)
            .find_map(|chip| {
                temp_inputs(fs, chip)
                    .into_iter()
                    .find(|(l, _)| label.is_none_or(|label| l == label))
                    .map(|(l, path)| (path, format!("{}/{l}", chip.name)))
            })
    };
    if !chosen.is_empty() {
        let (name, label) = chosen.split_once('/').unwrap_or((chosen, ""));
        return find(name, (!label.is_empty()).then_some(label));
    }
    let auto = [
        ("coretemp", Some("Package id 0")),
        ("k10temp", Some("Tctl")),
        ("k10temp", Some("Tdie")),
        ("zenpower", Some("Tdie")),
        ("cpu_thermal", None),
    ];
    if let Some(found) = auto.iter().find_map(|(name, label)| find(name, *label)) {
        return Some(found);
    }
    // Thermal zones: the package zone, else the first CPU or ACPI zone.
    let mut zones = fs.list("/sys/class/thermal");
    zones.retain(|z| z.starts_with("thermal_zone"));
    zones.sort();
    let typed: Vec<(String, String)> = zones
        .into_iter()
        .map(|z| {
            let dir = format!("/sys/class/thermal/{z}");
            let kind = fs
                .read(&format!("{dir}/type"), SMALL)
                .map(|t| t.trim().to_owned())
                .unwrap_or_default();
            (format!("{dir}/temp"), kind)
        })
        .collect();
    ["x86_pkg_temp", "TCPU", "acpitz"]
        .iter()
        .find_map(|wanted| typed.iter().find(|(_, kind)| kind == wanted))
        .map(|(path, kind)| (path.clone(), kind.clone()))
}

/// The cards offered (settings page): `card0` and their vendor.
pub fn gpu_cards(fs: &dyn Fs) -> Vec<(String, u16)> {
    let mut cards: Vec<(String, u16)> = fs
        .list("/sys/class/drm")
        .into_iter()
        .filter(|name| {
            name.strip_prefix("card")
                .is_some_and(crate::cleantext::is_digits)
        })
        .filter_map(|card| {
            let vendor = fs.read(&format!("/sys/class/drm/{card}/device/vendor"), SMALL)?;
            let vendor = u16::from_str_radix(vendor.trim().strip_prefix("0x")?, 16).ok()?;
            Some((card, vendor))
        })
        .collect();
    cards.sort();
    cards
}

fn pick_gpu(fs: &dyn Fs, chosen: &str) -> Option<GpuSource> {
    let cards = gpu_cards(fs);
    let rank = |vendor: u16| match vendor {
        VENDOR_AMD | VENDOR_NVIDIA => 0,
        VENDOR_INTEL => 1,
        _ => 2,
    };
    let (card, vendor) = if chosen.is_empty() {
        cards
            .into_iter()
            .filter(|(_, vendor)| rank(*vendor) < 2)
            .min_by_key(|(card, vendor)| (rank(*vendor), card.clone()))?
    } else {
        cards.into_iter().find(|(card, _)| card == chosen)?
    };
    let dir = format!("/sys/class/drm/{card}");
    let existing = |path: String| fs.exists(&path).then_some(path);
    let mut hwmons = fs.list(&format!("{dir}/device/hwmon"));
    hwmons.sort();
    let temp = hwmons
        .into_iter()
        .find_map(|h| existing(format!("{dir}/device/hwmon/{h}/temp1_input")));
    let mut source = GpuSource {
        card: card.clone(),
        vendor,
        temp,
        ..GpuSource::default()
    };
    match vendor {
        VENDOR_AMD => source.busy = existing(format!("{dir}/device/gpu_busy_percent")),
        VENDOR_INTEL => {
            source.freq_mhz = existing(format!("{dir}/gt_act_freq_mhz"))
                .or_else(|| existing(format!("{dir}/gt_cur_freq_mhz")))
                .or_else(|| existing(format!("{dir}/device/tile0/gt0/freq0/act_freq")));
        }
        _ => {}
    }
    Some(source)
}

// ---------------------------------------------------------------------------
// The thread
// ---------------------------------------------------------------------------

/// The snapshots of the collector thread; dropping it ends the thread at once.
pub struct Samples {
    rx: mpsc::Receiver<Arc<Snapshot>>,
    _stop: std_mpsc::Sender<()>,
}

impl Stream for Samples {
    type Item = Arc<Snapshot>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.rx).poll_next(cx)
    }
}

/// Takes the sampler out of the slot; an old thread may still be finishing a sample, so it is
/// waited for a moment before a fresh one is used.
fn take(slot: &Slot) -> Sampler {
    let end = Instant::now() + Duration::from_secs(1);
    loop {
        if let Some(sampler) = slot.lock().ok().and_then(|mut s| s.take()) {
            return sampler;
        }
        if Instant::now() >= end {
            return Sampler::new();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Starts the collector thread for `plan`.
pub fn run(plan: Plan, interval: Duration, slot: Slot) -> Samples {
    let (mut tx, rx) = mpsc::channel(1);
    let (stop, stopped) = std_mpsc::channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("meter".to_owned())
        .spawn(move || {
            let fs = RealFs;
            let mut sampler = take(&slot);
            let stale = interval * 2 + Duration::from_secs(1);
            let now = Instant::now();
            let mut wait = if sampler.needs_baseline(now, stale) {
                // A first sample for the counters only; values follow a moment later.
                let _ = sampler.sample(&fs, &plan, now, crate::clock::now_secs(), stale);
                interval.min(Duration::from_millis(500))
            } else if plan.card {
                Duration::ZERO
            } else {
                interval.saturating_sub(sampler.since_last(now).unwrap_or_default())
            };
            // Only a timeout is a tick; a message or a closed channel means the stream is gone.
            while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(wait) {
                wait = interval;
                let now = Instant::now();
                let readings = sampler.sample(&fs, &plan, now, crate::clock::now_secs(), stale);
                if !plan.card && sampler.last_sent.as_ref() == Some(&readings) {
                    continue;
                }
                let snapshot = sampler.snapshot(&plan, readings.clone(), now);
                match tx.try_send(Arc::new(snapshot)) {
                    Ok(()) => sampler.last_sent = Some(readings),
                    Err(err) if err.is_disconnected() => break,
                    // Full: the window has not taken the last one yet; try again next time.
                    Err(_) => {}
                }
            }
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(sampler);
            }
        });
    if let Err(err) = spawned {
        log::warn!("meter: cannot start the collector thread: {err}");
    }
    Samples { rx, _stop: stop }
}

#[cfg(test)]
mod tests {
    use super::super::fs::FakeFs;
    use super::*;
    use crate::config::MeterSettings;

    fn plan(items: &[&str]) -> Plan {
        Plan::new(
            &MeterSettings {
                items: items.iter().map(|s| (*s).to_owned()).collect(),
                ..MeterSettings::default()
            },
            false,
        )
    }

    const STAT_A: &str = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0\ncpu1 50 0 50 400 0 0 0 0\nintr 1\n";
    const STAT_B: &str = "cpu  200 0 150 850 0 0 0 0 0 0\ncpu0 140 0 60 400 0 0 0 0\ncpu1 60 0 90 450 0 0 0 0\nintr 1\n";

    fn machine() -> FakeFs {
        FakeFs::with(&[
            ("/proc/stat", STAT_A),
            ("/proc/loadavg", "1.60 0.45 0.38 1/1246 4039618\n"),
            (
                "/proc/meminfo",
                "MemTotal: 1000 kB\nMemAvailable: 250 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
            ),
            (
                "/proc/net/dev",
                "Inter-|\n face |\n    lo: 100 0 0 0 0 0 0 0 100 0 0 0 0 0 0 0\n  eth0: 1000 0 0 0 0 0 0 0 2000 0 0 0 0 0 0 0\n",
            ),
            ("/sys/class/net/lo/flags", "0x9"),
            ("/sys/class/net/eth0/device/vendor", "0x8086"),
            ("/sys/class/net/eth0/flags", "0x1003"),
            ("/sys/class/net/wg0/flags", "0x1091"),
            ("/sys/class/net/wg0/operstate", "unknown"),
            ("/sys/class/net/tun0/flags", "0x1090"),
            ("/sys/class/net/tun0/operstate", "down"),
            ("/sys/devices/system/cpu/online", "0-1\n"),
        ])
    }

    fn at(base: Instant, secs: u64) -> Instant {
        base + Duration::from_secs(secs)
    }

    const STALE: Duration = Duration::from_secs(10);

    #[test]
    fn tunnel_types_are_read_again_only_at_rediscovery() {
        let fs = machine();
        let plan = plan(&["vpn"]);
        assert!(plan.vpn_by_type);
        let base = Instant::now();
        let mut sampler = Sampler::new();
        let types_read = |fs: &FakeFs| fs.take().iter().any(|p| p.ends_with("/uevent"));
        let first = sampler.sample(&fs, &plan, base, 0, STALE);
        assert!(types_read(&fs));
        let second = sampler.sample(&fs, &plan, at(base, 1), 0, STALE);
        assert_eq!(first, second);
        assert!(!types_read(&fs), "known types are kept");
        sampler.sample(&fs, &plan, at(base, 61), 0, STALE);
        assert!(types_read(&fs), "looked up again after a rediscovery");
    }

    #[test]
    fn a_networkmanager_vpn_counts_as_connected_with_the_defaults() {
        // AnyConnect through NetworkManager (openconnect) creates vpn0, a tun device: up,
        // operational state unknown. The default patterns must find it.
        let fs = FakeFs::with(&[
            ("/sys/class/net/eth0/flags", "0x1003"),
            ("/sys/class/net/vpn0/flags", "0x1091"),
            ("/sys/class/net/vpn0/operstate", "unknown"),
        ]);
        let mut sampler = Sampler::new();
        let sample = sampler.sample(&fs, &plan(&["vpn"]), Instant::now(), 0, STALE);
        let vpn = sample.get(Item::Vpn).unwrap();
        assert_eq!((vpn.text.as_str(), vpn.on), ("vpn0", Some(true)));
        assert_eq!(vpn.detail, "vpn0 ✓");
    }

    #[test]
    fn a_named_tunnel_shows_its_name_and_the_tooltip_its_interface() {
        let fs = machine();
        let named = Plan {
            vpn_names: vec![crate::config::VpnName {
                pattern: "wg0".to_owned(),
                name: "Firma".to_owned(),
            }],
            ..plan(&["vpn"])
        };
        let readings = Sampler::new().sample(&fs, &named, Instant::now(), 0, STALE);
        let vpn = readings.get(Item::Vpn).unwrap();
        assert_eq!(
            (vpn.text.as_str(), vpn.detail.as_str()),
            ("Firma", "Firma (wg0) ✓, tun0")
        );
        let tip = super::super::view::tooltip(&readings, &[Item::Vpn]);
        assert!(tip.starts_with("VPN: Firma (wg0) ✓, tun0\n"), "{tip}");
    }

    #[test]
    fn only_what_is_shown_is_read() {
        let fs = machine();
        let mut sampler = Sampler::new();
        let _ = sampler.sample(&fs, &plan(&["cpu"]), Instant::now(), 0, STALE);
        assert_eq!(fs.take(), vec!["/proc/stat"]);
        let mut sampler = Sampler::new();
        let _ = sampler.sample(&fs, &plan(&["clock"]), Instant::now(), 0, STALE);
        assert!(fs.take().is_empty(), "the clock reads nothing");
        // The defaults: stat, loadavg, meminfo, net/dev and the interface folder.
        let mut sampler = Sampler::new();
        let defaults = Plan::new(&MeterSettings::default(), false);
        let _ = sampler.sample(&fs, &defaults, Instant::now(), 0, STALE);
        let touched = fs.take();
        for path in &touched {
            assert!(
                path.starts_with("/proc/stat")
                    || path.starts_with("/proc/loadavg")
                    || path.starts_with("/proc/meminfo")
                    || path.starts_with("/proc/net/dev")
                    || path.starts_with("/sys/class/net/")
                    || path.starts_with("?/sys/class/net/")
                    || path == "/sys/devices/system/cpu/online",
                "{path} read"
            );
        }
        assert!(touched.contains(&"/proc/stat".to_owned()));
    }

    #[test]
    fn zone_clocks_show_their_zone_and_unknown_zones_a_dash() {
        let fs = machine();
        let mut sampler = Sampler::new();
        let berlin = ZoneName::new("Europe/Berlin").unwrap();
        // The zone as read from the database, without depending on this computer's.
        sampler
            .zones
            .insert(berlin, Some(crate::tzif::tests::berlin()));
        let plan = plan(&["tz:Europe/Berlin", "tz:Nowhere/Nothing"]);
        let readings = sampler.sample(&fs, &plan, Instant::now(), 1_798_082_100, STALE);
        let clock = readings.get(Item::Zone(berlin)).unwrap();
        assert_eq!(clock.text, "04:15");
        assert_eq!(clock.second.as_deref(), Some("CET"));
        assert_eq!(clock.detail, "+01");
        let nowhere = Item::Zone(ZoneName::new("Nowhere/Nothing").unwrap());
        assert!(readings.get(nowhere).unwrap().is_unknown());
        assert!(
            fs.take().is_empty(),
            "zone clocks read nothing of /proc or /sys"
        );
        let tip = super::super::view::tooltip(&readings, &plan.items);
        assert!(tip.contains("Europe/Berlin: 04:15 CET (+01)"), "{tip}");
    }

    #[test]
    fn rates_and_shares_come_from_two_samples() {
        let mut fs = machine();
        let base = Instant::now();
        let plan = plan(&[
            "cpu",
            "cpu_cores",
            "load1",
            "ram",
            "net",
            "vpn",
            "clock",
            "clock_other",
        ]);
        let mut sampler = Sampler::new();
        let first = sampler.sample(&fs, &plan, base, 1_798_082_100, STALE);
        assert_eq!(first.get(Item::Cpu).unwrap().text, "–", "no baseline yet");
        assert_eq!(first.get(Item::Net).unwrap().text, "–");
        fs.set("/proc/stat", STAT_B);
        fs.set(
            "/proc/net/dev",
            "  eth0: 3048 0 0 0 0 0 0 0 4048 0 0 0 0 0 0 0\n",
        );
        let second = sampler.sample(&fs, &plan, at(base, 2), 1_798_082_100, STALE);
        let cpu = second.get(Item::Cpu).unwrap();
        // 200 ticks, 50 idle: 75 %.
        assert_eq!((cpu.text.as_str(), cpu.level), ("75%", Some(75.0)));
        let cores = second.get(Item::CpuCores).unwrap();
        // cpu0 100 of 100 busy, cpu1 50 of 100.
        assert_eq!(cores.bars, vec![10, 5]);
        let load = second.get(Item::Load1).unwrap();
        assert_eq!(load.text, "1.60");
        assert_eq!(load.level, Some(0.8), "per CPU (two)");
        let ram = second.get(Item::Ram).unwrap();
        assert_eq!(ram.text, "75%");
        let net = second.get(Item::Net).unwrap();
        // eth0 only (lo is not physical): 2048 B in 2 s each way.
        assert_eq!(net.text, "1.0K");
        assert_eq!(net.second.as_deref(), Some("1.0K"));
        let vpn = second.get(Item::Vpn).unwrap();
        assert_eq!((vpn.text.as_str(), vpn.on), ("wg0", Some(true)));
        assert_eq!(vpn.detail, "wg0 ✓, tun0");
        let clock = second.get(Item::Clock).unwrap();
        assert_eq!(clock.text, "03:15");
        assert_eq!(clock.second.as_deref(), Some("UTC"));
        assert_eq!(second.get(Item::ClockOther).unwrap().second, None);
        // History for the items with numbers.
        let snapshot = sampler.snapshot(
            &Plan {
                card: true,
                ..plan.clone()
            },
            second,
            at(base, 2),
        );
        let card = snapshot.card.unwrap();
        let items: Vec<Item> = card.history.iter().map(|(item, _)| *item).collect();
        assert!(items.contains(&Item::Cpu) && items.contains(&Item::Net));
        assert!(!items.contains(&Item::Clock) && !items.contains(&Item::Vpn));
    }

    #[test]
    fn counters_that_go_back_or_get_old_give_no_value() {
        let mut fs = machine();
        let base = Instant::now();
        let plan = plan(&["cpu", "net"]);
        let mut sampler = Sampler::new();
        let _ = sampler.sample(&fs, &plan, base, 0, STALE);
        // The interface came back anew: its counters start at zero.
        fs.set("/proc/net/dev", "  eth0: 5 0 0 0 0 0 0 0 5 0 0 0 0 0 0 0\n");
        fs.set("/proc/stat", STAT_B);
        let second = sampler.sample(&fs, &plan, at(base, 2), 0, STALE);
        assert_eq!(second.get(Item::Net).unwrap().text, "–");
        // A long pause: the old counters are dropped, not averaged over.
        fs.set("/proc/stat", STAT_A.replace("800", "900").as_str());
        let late = sampler.sample(&fs, &plan, at(base, 100), 0, STALE);
        assert_eq!(late.get(Item::Cpu).unwrap().text, "–");
        assert!(sampler.needs_baseline(at(base, 200), STALE));
        assert!(!sampler.needs_baseline(at(base, 101), STALE));
    }

    #[test]
    fn the_temperature_sensor_is_found_by_name() {
        let mut fs = FakeFs::with(&[
            ("/sys/class/hwmon/hwmon2/name", "nvme\n"),
            ("/sys/class/hwmon/hwmon2/temp1_input", "41000\n"),
            ("/sys/class/hwmon/hwmon7/name", "coretemp\n"),
            ("/sys/class/hwmon/hwmon7/temp1_input", "55400\n"),
            ("/sys/class/hwmon/hwmon7/temp1_label", "Package id 0\n"),
            ("/sys/class/hwmon/hwmon7/temp2_input", "50000\n"),
            ("/sys/class/hwmon/hwmon7/temp2_label", "Core 0\n"),
            ("/sys/class/hwmon/hwmon10/name", "k10temp\n"),
            ("/sys/class/hwmon/hwmon10/temp1_input", "70000\n"),
            ("/sys/class/hwmon/hwmon10/temp1_label", "Tctl\n"),
            ("/sys/class/hwmon/hwmon6/name", "dell_smm\n"),
            ("/sys/class/hwmon/hwmon6/fan1_input", "1189\n"),
            ("/sys/class/hwmon/hwmon6/fan2_input", "2400\n"),
        ]);
        let mut sampler = Sampler::new();
        let readings = sampler.sample(&fs, &plan(&["temp", "fan"]), Instant::now(), 0, STALE);
        let temp = readings.get(Item::Temp).unwrap();
        assert_eq!(temp.text, "55°");
        assert_eq!(temp.detail, "coretemp/Package id 0");
        assert_eq!(readings.get(Item::Fan).unwrap().text, "2400");
        // A chosen sensor wins; one without a label is named by its number.
        let chosen = Plan {
            temp_sensor: "nvme/temp1".to_owned(),
            ..plan(&["temp"])
        };
        let readings = Sampler::new().sample(&fs, &chosen, Instant::now(), 0, STALE);
        assert_eq!(readings.get(Item::Temp).unwrap().text, "41°");
        assert_eq!(
            temp_sensors(&fs),
            vec![
                "nvme/temp1",
                "coretemp/Package id 0",
                "coretemp/Core 0",
                "k10temp/Tctl"
            ]
        );
        // Without coretemp: k10temp's Tctl.
        fs.files.retain(|path, _| !path.contains("hwmon7"));
        let readings = Sampler::new().sample(&fs, &plan(&["temp"]), Instant::now(), 0, STALE);
        assert_eq!(readings.get(Item::Temp).unwrap().text, "70°");
        // Only a thermal zone.
        let zone = FakeFs::with(&[
            ("/sys/class/thermal/thermal_zone0/type", "acpitz\n"),
            ("/sys/class/thermal/thermal_zone0/temp", "48000\n"),
            ("/sys/class/thermal/thermal_zone1/type", "x86_pkg_temp\n"),
            ("/sys/class/thermal/thermal_zone1/temp", "61000\n"),
        ]);
        let readings = Sampler::new().sample(&zone, &plan(&["temp"]), Instant::now(), 0, STALE);
        assert_eq!(readings.get(Item::Temp).unwrap().text, "61°");
    }

    #[test]
    fn discrete_graphics_cards_come_first() {
        let fs = FakeFs::with(&[
            ("/sys/class/drm/card0/device/vendor", "0x8086\n"),
            ("/sys/class/drm/card0/gt_act_freq_mhz", "1200\n"),
            ("/sys/class/drm/card0-eDP-1/status", "connected"),
            ("/sys/class/drm/card1/device/vendor", "0x1002\n"),
            ("/sys/class/drm/card1/device/gpu_busy_percent", "37\n"),
            (
                "/sys/class/drm/card1/device/hwmon/hwmon9/temp1_input",
                "64000\n",
            ),
        ]);
        let mut sampler = Sampler::new();
        let readings = sampler.sample(&fs, &plan(&["gpu", "gpu_temp"]), Instant::now(), 0, STALE);
        let gpu = readings.get(Item::Gpu).unwrap();
        assert_eq!((gpu.text.as_str(), gpu.level), ("37%", Some(37.0)));
        assert_eq!(gpu.detail, "card1");
        assert_eq!(readings.get(Item::GpuTemp).unwrap().text, "64°");
        // The Intel card shows its frequency and has no temperature.
        let intel = Plan {
            gpu_card: "card0".to_owned(),
            ..plan(&["gpu", "gpu_temp"])
        };
        let readings = Sampler::new().sample(&fs, &intel, Instant::now(), 0, STALE);
        assert_eq!(readings.get(Item::Gpu).unwrap().text, "1.2G");
        assert_eq!(readings.get(Item::Gpu).unwrap().level, None);
        assert_eq!(readings.get(Item::GpuTemp).unwrap().text, "–");
        assert_eq!(
            gpu_cards(&fs),
            vec![
                ("card0".to_owned(), VENDOR_INTEL),
                ("card1".to_owned(), VENDOR_AMD)
            ]
        );
    }

    #[test]
    fn nvidia_cards_go_to_nvml_and_others_never_do() {
        let fs = FakeFs::with(&[("/sys/class/drm/card0/device/vendor", "0x10de\n")]);
        let sources = discover(&fs, &plan(&["gpu"]));
        let gpu = sources.gpu.unwrap();
        assert_eq!(gpu.vendor, VENDOR_NVIDIA);
        // No sysfs file is used for an NVIDIA card.
        assert!(gpu.busy.is_none() && gpu.freq_mhz.is_none());
        let amd = FakeFs::with(&[("/sys/class/drm/card0/device/vendor", "0x1002\n")]);
        assert_eq!(
            discover(&amd, &plan(&["gpu"])).gpu.unwrap().vendor,
            VENDOR_AMD
        );
        // No GPU shown: the cards are not even looked at.
        let _ = fs.take();
        let _ = discover(&fs, &plan(&["cpu"]));
        assert!(fs.take().is_empty());
        let none = FakeFs::default();
        let _ = discover(&none, &plan(&["cpu"]));
        assert!(none.take().is_empty());
    }

    #[test]
    fn batteries_skip_devices() {
        let fs = FakeFs::with(&[
            ("/sys/class/power_supply/AC/type", "Mains\n"),
            ("/sys/class/power_supply/BAT0/type", "Battery\n"),
            ("/sys/class/power_supply/BAT0/status", "Charging\n"),
            ("/sys/class/power_supply/BAT0/capacity", "98\n"),
            ("/sys/class/power_supply/hidpp_battery_0/type", "Battery\n"),
            ("/sys/class/power_supply/hidpp_battery_0/scope", "Device\n"),
            ("/sys/class/power_supply/hidpp_battery_0/capacity", "5\n"),
        ]);
        let readings = Sampler::new().sample(&fs, &plan(&["battery"]), Instant::now(), 0, STALE);
        let battery = readings.get(Item::Battery).unwrap();
        assert_eq!(
            (battery.text.as_str(), battery.on, battery.level),
            ("98%", Some(true), Some(98.0))
        );
    }

    #[test]
    fn ssh_connections_below_patina_are_counted() {
        let fs = FakeFs::with(&[
            ("/proc/self/task/100/children", "200 300"),
            ("/proc/self/task/101/children", ""),
            ("/proc/200/comm", "bash\n"),
            ("/proc/200/task/200/children", "201 202"),
            ("/proc/201/comm", "ssh\n"),
            // A jump host helper below ssh is not counted.
            ("/proc/201/task/201/children", "203"),
            ("/proc/203/comm", "ssh\n"),
            ("/proc/202/comm", "tsh\n"),
            ("/proc/300/comm", "ssh-agent\n"),
        ]);
        assert_eq!(ssh_count(&fs), Some(2));
        assert_eq!(ssh_count(&FakeFs::default()), None, "no children files");
        // A loop in the tree (impossible, but files are files) ends.
        let looped = FakeFs::with(&[
            ("/proc/self/task/1/children", "5"),
            ("/proc/5/comm", "sh"),
            ("/proc/5/task/5/children", "5"),
        ]);
        assert_eq!(ssh_count(&looped), Some(0));
        // Deep trees stop at the depth limit.
        let mut deep = FakeFs::with(&[("/proc/self/task/1/children", "10")]);
        for pid in 10..20 {
            deep.set(&format!("/proc/{pid}/comm"), "sh");
            deep.set(
                &format!("/proc/{pid}/task/{pid}/children"),
                &(pid + 1).to_string(),
            );
        }
        deep.set("/proc/20/comm", "ssh");
        assert_eq!(ssh_count(&deep), Some(0));
    }

    #[test]
    fn the_top_processes_are_ranked() {
        let mut fs = machine();
        let stat = |name: &str, ticks: u64, start: u64, rss: u64| {
            format!("1 ({name}) S 1 1 1 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 1 0 {start} 0 {rss} 0")
        };
        fs.set("/proc/10/stat", &stat("alpha", 100, 5, 10));
        fs.set("/proc/11/stat", &stat("beta", 100, 5, 30));
        fs.set("/proc/12/stat", &stat("gamma\u{7}", 100, 5, 20));
        let card = Plan {
            card: true,
            ..plan(&["cpu"])
        };
        let base = Instant::now();
        let mut sampler = Sampler::new();
        let _ = sampler.sample(&fs, &card, base, 0, STALE);
        assert!(sampler.top_cpu.is_none(), "CPU needs two scans");
        let ram: Vec<u32> = sampler
            .top_ram
            .as_ref()
            .unwrap()
            .iter()
            .map(|p| p.pid)
            .collect();
        assert_eq!(ram, vec![11, 12, 10]);
        fs.set("/proc/stat", STAT_B);
        fs.set("/proc/10/stat", &stat("alpha", 150, 5, 10));
        fs.set("/proc/11/stat", &stat("beta", 110, 5, 30));
        // Pid 12 was reused by another process: no CPU value for it this time.
        fs.set("/proc/12/stat", &stat("delta", 500, 9, 20));
        let _ = sampler.sample(&fs, &card, at(base, 2), 0, STALE);
        let top = sampler.top_cpu.clone().unwrap();
        assert_eq!(top.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![10, 11]);
        // 50 ticks of 100 per CPU (200 ticks over two CPUs).
        assert_eq!(top[0].cpu, 50.0);
        assert_eq!(top[0].name, "alpha");
        assert_eq!(
            sampler.top_ram.as_ref().unwrap()[0].ram_bytes,
            30 * sampler.page_size
        );
    }

    #[test]
    fn a_reopened_card_lists_cpu_without_the_scan_from_before_it_closed() {
        const STAT_C: &str = "cpu  300 0 200 900 0 0 0 0 0 0\ncpu0 190 0 85 425 0 0 0 0\ncpu1 110 0 115 475 0 0 0 0\nintr 1\n";
        const STAT_D: &str = "cpu  400 0 250 950 0 0 0 0 0 0\ncpu0 240 0 110 450 0 0 0 0\ncpu1 160 0 140 500 0 0 0 0\nintr 1\n";
        let mut fs = machine();
        let stat = |ticks: u64| {
            format!("1 (alpha) S 1 1 1 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 1 0 5 0 10 0")
        };
        fs.set("/proc/10/stat", &stat(100));
        let card = Plan {
            card: true,
            ..plan(&["cpu"])
        };
        let bar = plan(&["cpu"]);
        let base = Instant::now();
        let mut sampler = Sampler::new();
        let _ = sampler.sample(&fs, &card, base, 0, STALE);
        // The card is closed; the bar samples on while the process works a lot.
        fs.set("/proc/stat", STAT_B);
        fs.set("/proc/10/stat", &stat(5000));
        let _ = sampler.sample(&fs, &bar, at(base, 2), 0, STALE);
        // Opened again: the scan from before is no baseline (it gave 5000 %).
        fs.set("/proc/stat", STAT_C);
        fs.set("/proc/10/stat", &stat(5100));
        let _ = sampler.sample(&fs, &card, at(base, 4), 0, STALE);
        assert!(sampler.top_cpu.is_none(), "{:?}", sampler.top_cpu);
        // The next sample has one: 50 ticks of 100 per CPU.
        fs.set("/proc/stat", STAT_D);
        fs.set("/proc/10/stat", &stat(5150));
        let _ = sampler.sample(&fs, &card, at(base, 6), 0, STALE);
        let top = sampler.top_cpu.clone().unwrap();
        assert_eq!(top[0].pid, 10);
        assert_eq!(top[0].cpu, 50.0);
    }

    #[test]
    fn cpu_lists_are_counted() {
        assert_eq!(parse_cpu_list("0-11\n"), Some(12));
        assert_eq!(parse_cpu_list("0-3,5,7-8"), Some(7));
        assert_eq!(parse_cpu_list("0"), Some(1));
        for bad in ["", "x", "3-1", "1-", "0-18446744073709551615,1"] {
            assert_eq!(parse_cpu_list(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_real_sample_works_on_this_machine() {
        let settings = MeterSettings {
            items: Item::ALL.iter().map(Item::id).collect(),
            ..MeterSettings::default()
        };
        let plan = Plan::new(&settings, true);
        let mut sampler = Sampler::new();
        let base = Instant::now();
        let _ = sampler.sample(&RealFs, &plan, base, crate::clock::now_secs(), STALE);
        let readings = sampler.sample(
            &RealFs,
            &plan,
            base + Duration::from_millis(200),
            crate::clock::now_secs(),
            STALE,
        );
        assert_eq!(readings.items.len(), Item::ALL.len());
        for shown in &readings.items {
            assert!(
                shown.text.chars().count() <= super::super::view::max_chars(shown.item),
                "{shown:?}"
            );
        }
        // /proc is there on Linux: these always have values.
        for item in [
            Item::Ram,
            Item::Load1,
            Item::Uptime,
            Item::SelfRam,
            Item::Clock,
        ] {
            assert_ne!(readings.get(item).unwrap().text, "–", "{item:?}");
        }
    }

    #[test]
    fn the_thread_ends_when_the_stream_is_dropped_and_keeps_its_state() {
        let slot: Slot = Arc::new(std::sync::Mutex::new(None));
        let samples = run(plan(&["clock"]), Duration::from_secs(3600), slot.clone());
        // The first sample (the baseline) happens at once; dropping wakes the thread.
        std::thread::sleep(Duration::from_millis(50));
        drop(samples);
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if slot.lock().unwrap().is_some() {
                break;
            }
            assert!(Instant::now() < end, "the thread did not end");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(slot.lock().unwrap().as_ref().unwrap().last.is_some());
    }

    #[test]
    fn readings_arrive_from_the_thread() {
        use iced::futures::StreamExt;
        let slot: Slot = Arc::new(std::sync::Mutex::new(None));
        let mut samples = run(plan(&["clock", "ram"]), Duration::from_millis(50), slot);
        let first = iced::futures::executor::block_on(samples.next()).unwrap();
        assert_eq!(first.readings.items.len(), 2);
        assert!(first.card.is_none());
    }
}
