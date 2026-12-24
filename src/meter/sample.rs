// SPDX-License-Identifier: GPL-3.0-or-later
//! The pure part of the performance meter: parsers for the files of `/proc` and `/sys` it
//! reads, the formulas between two samples, and the short texts the header shows. No I/O
//! here, so every function can be tested with fixed text and fuzzed (`fuzz/fuzz_targets/meter.rs`).
//!
//! The parsers never panic and never trust a number: what does not parse is left out, sums
//! saturate, and a counter that went backwards gives no value for that round.

/// Times of one CPU line of `/proc/stat` in clock ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    /// All ticks (user, nice, system, idle, iowait, irq, softirq, steal).
    pub total: u64,
    /// Ticks spent idle or waiting for I/O.
    pub idle: u64,
}

impl CpuTimes {
    /// Busy share in percent since `prev`; `None` if no time passed or a counter went back.
    pub fn busy_since(&self, prev: &CpuTimes) -> Option<f32> {
        let total = self.total.checked_sub(prev.total)?;
        let idle = self.idle.checked_sub(prev.idle)?;
        if total == 0 || idle > total {
            return None;
        }
        Some(((total - idle) as f64 / total as f64 * 100.0) as f32)
    }
}

/// The `cpu` lines of `/proc/stat`: `None` for the summary line, `Some(n)` for `cpuN`.
pub fn parse_cpu_lines(text: &str) -> Vec<(Option<u32>, CpuTimes)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("cpu") else {
            // The cpu lines come first; the rest of the file is not needed.
            if !out.is_empty() {
                break;
            }
            continue;
        };
        let mut fields = rest.split_ascii_whitespace();
        let Some(name) = fields.next() else { continue };
        let index = if rest.starts_with(' ') {
            // `cpu  4539550 …`: the first field already is a number.
            None
        } else {
            match name.parse::<u32>() {
                Ok(n) => Some(n),
                Err(_) => continue,
            }
        };
        let numbers: Vec<u64> = std::iter::once(name)
            .filter(|_| index.is_none())
            .chain(fields)
            .take(8)
            .map_while(|field| field.parse::<u64>().ok())
            .collect();
        if numbers.len() < 4 {
            continue;
        }
        let total = numbers.iter().fold(0u64, |sum, n| sum.saturating_add(*n));
        // idle + iowait
        let idle = numbers[3].saturating_add(numbers.get(4).copied().unwrap_or(0));
        out.push((index, CpuTimes { total, idle }));
    }
    out
}

/// What the meter takes from `/proc/meminfo`, in KiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemInfo {
    pub total: Option<u64>,
    pub available: Option<u64>,
    pub swap_total: Option<u64>,
    pub swap_free: Option<u64>,
}

impl MemInfo {
    /// Used memory in percent (total minus available); `None` without `MemAvailable`.
    pub fn used_percent(&self) -> Option<f32> {
        percent_used(self.total?, self.available?)
    }

    pub fn swap_percent(&self) -> Option<f32> {
        percent_used(self.swap_total?, self.swap_free?)
    }
}

fn percent_used(total: u64, free: u64) -> Option<f32> {
    (total > 0 && free <= total).then(|| ((total - free) as f64 / total as f64 * 100.0) as f32)
}

pub fn parse_meminfo(text: &str) -> MemInfo {
    let mut info = MemInfo::default();
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "MemTotal" => &mut info.total,
            "MemAvailable" => &mut info.available,
            "SwapTotal" => &mut info.swap_total,
            "SwapFree" => &mut info.swap_free,
            _ => continue,
        };
        *slot = rest
            .split_ascii_whitespace()
            .next()
            .and_then(|n| n.parse().ok());
    }
    info
}

/// The three load averages of `/proc/loadavg`.
pub fn parse_loadavg(text: &str) -> Option<[f32; 3]> {
    let mut fields = text.split_ascii_whitespace();
    let mut out = [0.0; 3];
    for slot in &mut out {
        *slot = fields
            .next()?
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)?;
    }
    Some(out)
}

/// Pressure stall information (`/proc/pressure/*`): the 10-second averages in percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Psi {
    pub some10: f32,
    /// Missing for `cpu` on older kernels.
    pub full10: Option<f32>,
}

pub fn parse_psi(text: &str) -> Option<Psi> {
    let avg10 = |kind: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(kind)?.strip_prefix(' '))
            .and_then(|rest| {
                rest.split_ascii_whitespace()
                    .find_map(|field| field.strip_prefix("avg10="))
            })
            .and_then(|n| n.parse::<f32>().ok())
            .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
    };
    Some(Psi {
        some10: avg10("some")?,
        full10: avg10("full"),
    })
}

/// Received and sent bytes per interface of `/proc/net/dev`.
pub fn parse_net_dev(text: &str) -> Vec<(String, u64, u64)> {
    text.lines()
        .filter_map(|line| {
            // Interface names cannot contain a colon; the counters follow it, perhaps without a space.
            let (name, rest) = line.split_once(':')?;
            let name = name.trim();
            if name.is_empty() || name.len() > 15 || name.contains(' ') || name.contains('|') {
                return None;
            }
            let fields: Vec<u64> = rest
                .split_ascii_whitespace()
                .take(9)
                .map_while(|n| n.parse().ok())
                .collect();
            (fields.len() == 9).then(|| (name.to_owned(), fields[0], fields[8]))
        })
        .collect()
}

/// Read and written sectors (512 bytes each) per device of `/proc/diskstats`.
pub fn parse_diskstats(text: &str) -> Vec<(String, u64, u64)> {
    text.lines()
        .filter_map(|line| {
            // Fields 2 (name), 5 (sectors read) and 9 (sectors written).
            let mut fields = line.split_ascii_whitespace();
            let name = fields.nth(2)?;
            let read = fields.nth(2)?.parse().ok()?;
            let written = fields.nth(3)?.parse().ok()?;
            Some((name.to_owned(), read, written))
        })
        .collect()
}

/// Bytes per second between two counter values `seconds` apart; `None` if the counter went
/// back (an interface or device came back anew) or no time passed.
pub fn rate(prev: u64, now: u64, seconds: f64) -> Option<f64> {
    let delta = now.checked_sub(prev)?;
    (seconds > 0.0 && seconds.is_finite()).then(|| delta as f64 / seconds)
}

/// What the meter takes from `/proc/<pid>/stat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PidStat {
    /// The command name as the kernel has it (not cleaned yet).
    pub comm: String,
    /// User plus system time in clock ticks.
    pub ticks: u64,
    /// Start time after boot in clock ticks (tells a reused pid from the old process).
    pub start: u64,
    /// Resident set size in pages.
    pub rss_pages: u64,
}

pub fn parse_pid_stat(text: &str) -> Option<PidStat> {
    // The name may contain anything, `)` too: it ends at the last one.
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close < open {
        return None;
    }
    let comm = text[open + 1..close].to_owned();
    // After the name: state (index 0 here), ppid, … utime is field 14 of the line, index 11;
    // then stime (12), starttime (19) and rss (21). `nth` counts from the field after the last.
    let mut fields = text[close + 1..].split_ascii_whitespace();
    let mut number = |skip: usize| fields.nth(skip)?.parse::<u64>().ok();
    let utime = number(11)?;
    let stime = number(0)?;
    let start = number(6)?;
    let rss_pages = number(1)?;
    Some(PidStat {
        comm,
        ticks: utime.saturating_add(stime),
        start,
        rss_pages,
    })
}

/// `VmRSS` of `/proc/<pid>/status` in KiB.
pub fn parse_vm_rss(text: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_ascii_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Seconds since boot (`/proc/uptime`).
pub fn parse_uptime(text: &str) -> Option<f64> {
    text.split_ascii_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// The pids of `/proc/<pid>/task/<tid>/children`.
pub fn parse_children(text: &str) -> Vec<u32> {
    text.split_ascii_whitespace()
        .map_while(|n| n.parse().ok())
        .collect()
}

/// A whole number in a sysfs file (`55000\n`).
pub fn parse_u64(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// A signed whole number in a sysfs file (`current_now` may be negative).
pub fn parse_i64(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// Whether a network interface counts as connected: `flags` (`0x1091`) has IFF_UP and the
/// operational state is not a down one (tunnels report `unknown` while up).
pub fn vpn_up(flags: &str, operstate: &str) -> bool {
    let flags = flags.trim();
    let flags = flags
        .strip_prefix("0x")
        .and_then(|hex| u32::from_str_radix(hex, 16).ok());
    flags.is_some_and(|flags| flags & 0x1 != 0)
        && !matches!(
            operstate.trim(),
            "down" | "lowerlayerdown" | "notpresent" | "dormant"
        )
}

/// The values of one battery (`/sys/class/power_supply/BATx`), as far as it offers them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatteryFields {
    pub status: String,
    pub capacity: Option<u64>,
    /// µWh
    pub energy_now: Option<u64>,
    pub energy_full: Option<u64>,
    /// µAh
    pub charge_now: Option<u64>,
    pub charge_full: Option<u64>,
    /// µW
    pub power_now: Option<u64>,
    /// µA (may be negative while discharging on some machines)
    pub current_now: Option<i64>,
    /// µV
    pub voltage_now: Option<u64>,
}

/// The batteries together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: f32,
    pub charging: bool,
    /// Watts flowing in or out (0 if unknown).
    pub watts: f32,
    /// Hours until empty (discharging) or full (charging), when the rate is known.
    pub hours_left: Option<f32>,
}

/// Several batteries combine: their energies add up; the charge state is that of any one charging.
pub fn battery(all: &[BatteryFields]) -> Option<Battery> {
    let mut now_wh = 0.0f64;
    let mut full_wh = 0.0f64;
    let mut watts = 0.0f64;
    let mut percents = Vec::new();
    let mut charging = false;
    let mut discharging = false;
    for b in all {
        let volts = b.voltage_now.map(|v| v as f64 / 1e6);
        let energy = |e: Option<u64>, c: Option<u64>| {
            e.map(|e| e as f64 / 1e6)
                .or_else(|| Some(c? as f64 / 1e6 * volts?))
        };
        let now = energy(b.energy_now, b.charge_now);
        let full = energy(b.energy_full, b.charge_full);
        if let (Some(now), Some(full)) = (now, full) {
            if full > 0.0 {
                now_wh += now;
                full_wh += full;
            }
        }
        let power = b
            .power_now
            .map(|p| p as f64 / 1e6)
            .or_else(|| Some(b.current_now?.unsigned_abs() as f64 / 1e6 * volts?));
        watts += power.unwrap_or(0.0);
        match b.status.trim() {
            "Charging" => charging = true,
            "Discharging" => discharging = true,
            _ => {}
        }
        if let Some(capacity) = b.capacity {
            percents.push(capacity.min(100) as f64);
        }
    }
    let percent = if full_wh > 0.0 {
        (now_wh / full_wh * 100.0).min(100.0)
    } else if !percents.is_empty() {
        percents.iter().sum::<f64>() / percents.len() as f64
    } else {
        return None;
    };
    let hours_left = (watts > 0.1 && full_wh > 0.0)
        .then(|| {
            if charging {
                Some((full_wh - now_wh).max(0.0) / watts)
            } else if discharging {
                Some(now_wh / watts)
            } else {
                None
            }
        })
        .flatten()
        .filter(|h| h.is_finite() && *h < 100.0)
        .map(|h| h as f32);
    Some(Battery {
        percent: percent as f32,
        charging,
        watts: watts as f32,
        hours_left,
    })
}

// ---------------------------------------------------------------------------
// Short texts (every one has a fixed maximum length, so the header does not jitter)
// ---------------------------------------------------------------------------

/// `37%`, at most 4 characters.
pub fn fmt_percent(value: f32) -> String {
    format!("{}%", round_clamped(value, 0.0, 100.0))
}

fn round_clamped(value: f32, min: f32, max: f32) -> u32 {
    if value.is_nan() {
        return min as u32;
    }
    value.clamp(min, max).round() as u32
}

/// A load average: `0.26`, `12.3`, `123`, at most 4 characters.
pub fn fmt_load(value: f32) -> String {
    let value = if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    };
    if value < 9.995 {
        format!("{value:.2}")
    } else if value < 99.95 {
        format!("{value:.1}")
    } else {
        format!("{}", value.min(9999.0).round() as u32)
    }
}

/// A size in bytes with a binary unit: `512B`, `1.2K`, `340M`, at most 4 characters.
pub fn fmt_bytes(bytes: f64) -> String {
    const UNITS: [char; 6] = ['B', 'K', 'M', 'G', 'T', 'P'];
    let mut value = if bytes.is_finite() {
        bytes.max(0.0)
    } else {
        0.0
    };
    let mut unit = 0;
    // Three digits at most: from 999.5 on, the next unit.
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let value = value.min(999.0);
    if unit > 0 && value < 9.95 {
        format!("{value:.1}{}", UNITS[unit])
    } else {
        format!("{}{}", value.round() as u32, UNITS[unit])
    }
}

/// A temperature in degrees Celsius from milli-degrees: `55°`, at most 4 characters.
pub fn fmt_temp(milli: i64) -> String {
    let degrees = (milli as f64 / 1000.0).round().clamp(-99.0, 999.0) as i32;
    format!("{degrees}°")
}

/// A frequency from kHz: `2.4G`, `800M`, at most 4 characters.
pub fn fmt_freq_khz(khz: u64) -> String {
    let mhz = khz as f64 / 1000.0;
    if mhz >= 999.5 {
        let ghz = mhz / 1000.0;
        if ghz < 9.95 {
            format!("{ghz:.1}G")
        } else {
            format!("{}G", ghz.min(999.0).round() as u32)
        }
    } else {
        format!("{}M", mhz.round() as u32)
    }
}

/// Fan speed: `1189`, `12k`, at most 4 characters.
pub fn fmt_rpm(rpm: u64) -> String {
    if rpm < 10_000 {
        rpm.to_string()
    } else {
        format!("{}k", (rpm / 1000).min(999))
    }
}

/// Time since boot: `42m`, `23h59m`, `3d4h`, `12d`, at most 6 characters.
pub fn fmt_uptime(seconds: f64) -> String {
    let minutes = if seconds.is_finite() {
        (seconds.max(0.0) / 60.0) as u64
    } else {
        0
    };
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days >= 10 {
        format!("{}d", days.min(9999))
    } else if days > 0 {
        format!("{days}d{hours}h")
    } else if hours > 0 {
        format!("{hours}h{minutes:02}m")
    } else {
        format!("{minutes}m")
    }
}

/// Hours left: `2h 10m`, `45m`.
pub fn fmt_hours(hours: f32) -> String {
    let minutes = (hours.max(0.0) * 60.0).round() as u32;
    if minutes >= 60 {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

/// A small count: `3`, at most 3 characters.
pub fn fmt_count(count: usize) -> String {
    count.min(999).to_string()
}

/// A threshold override as the config file has it: `cpu=70,90` → (`cpu`, 70, 90).
pub fn parse_threshold(text: &str) -> Option<(String, f32, f32)> {
    let (id, values) = text.split_once('=')?;
    let (warn, crit) = values.split_once(',')?;
    let number = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && (0.0..=1e6).contains(v))
    };
    let id = id.trim();
    if id.is_empty() || id.len() > 32 {
        return None;
    }
    Some((id.to_owned(), number(warn)?, number(crit)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT: &str = "cpu  4539550 2441274 1654414 339033644 322334 0 52040 0 0 0\n\
        cpu0 487761 444812 241692 27674882 33328 0 4608 0 0 0\n\
        cpu1 267362 317144 89785 28330860 13488 0 2465 0 0 0\n\
        intr 1 2 3\nctxt 5\n";

    #[test]
    fn cpu_lines_are_read() {
        let lines = parse_cpu_lines(STAT);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].0, None);
        assert_eq!(lines[1].0, Some(0));
        assert_eq!(lines[2].0, Some(1));
        let all = lines[0].1;
        assert_eq!(
            all.total,
            4539550 + 2441274 + 1654414 + 339033644 + 322334 + 52040
        );
        assert_eq!(all.idle, 339033644 + 322334);
        // Garbage and empty text give nothing.
        assert!(parse_cpu_lines("").is_empty());
        assert!(parse_cpu_lines("cpu x y z\ncpuabc 1 2 3 4\n").is_empty());
        // Huge numbers saturate instead of overflowing.
        let huge = format!("cpu  {0} {0} {0} {0} {0}\n", u64::MAX);
        assert_eq!(parse_cpu_lines(&huge)[0].1.total, u64::MAX);
    }

    #[test]
    fn busy_share_between_two_samples() {
        let a = CpuTimes {
            total: 1000,
            idle: 800,
        };
        let b = CpuTimes {
            total: 1100,
            idle: 830,
        };
        assert_eq!(b.busy_since(&a), Some(70.0));
        // No time, or counters that went back: no value.
        assert_eq!(a.busy_since(&a), None);
        assert_eq!(a.busy_since(&b), None);
        let odd = CpuTimes {
            total: 1100,
            idle: 1000,
        };
        assert_eq!(odd.busy_since(&a), None);
    }

    #[test]
    fn meminfo_gives_used_shares() {
        let info = parse_meminfo(
            "MemTotal:       14906404 kB\nMemFree: 1 kB\nMemAvailable:   11235152 kB\n\
             SwapTotal:       4194300 kB\nSwapFree:        1881556 kB\n",
        );
        assert_eq!(info.total, Some(14906404));
        let used = info.used_percent().unwrap();
        assert!((used - 24.63).abs() < 0.01, "{used}");
        assert!((info.swap_percent().unwrap() - 55.14).abs() < 0.01);
        // Kernels before 3.14 have no MemAvailable; no swap gives no swap share.
        let old = parse_meminfo("MemTotal: 100 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n");
        assert_eq!(old.used_percent(), None);
        assert_eq!(old.swap_percent(), None);
        assert_eq!(parse_meminfo("garbage"), MemInfo::default());
    }

    #[test]
    fn loadavg_psi_uptime_and_children() {
        assert_eq!(
            parse_loadavg("0.51 0.45 0.38 1/1246 4039618\n"),
            Some([0.51, 0.45, 0.38])
        );
        assert_eq!(parse_loadavg("0.51 x"), None);
        assert_eq!(parse_loadavg("-1 0 0"), None);
        let psi = parse_psi(
            "some avg10=3.50 avg60=0.00 avg300=0.00 total=653804479\n\
             full avg10=1.25 avg60=0.00 avg300=0.00 total=0\n",
        )
        .unwrap();
        assert_eq!((psi.some10, psi.full10), (3.5, Some(1.25)));
        let cpu_only = parse_psi("some avg10=0.00 avg60=0.00 avg300=0.00 total=1\n").unwrap();
        assert_eq!(cpu_only.full10, None);
        assert_eq!(parse_psi("full avg10=1.0"), None);
        assert_eq!(parse_uptime("305365.71 3390336.50\n"), Some(305365.71));
        assert_eq!(parse_uptime("nan"), None);
        assert_eq!(parse_children("12 345 6\n"), vec![12, 345, 6]);
        assert!(parse_children("").is_empty());
    }

    #[test]
    fn net_dev_is_read_per_interface() {
        let text = "Inter-|   Receive                                                |  Transmit\n \
            face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
            lo: 246328901 1088146    0    0    0     0          0         0 246328901 1088146    0    0    0     0       0          0\n\
            wlp0s20f3:1234 0 0 0 0 0 0 0 5678 0 0 0 0 0 0 0\n\
            broken: 1 2 3\n";
        let ifaces = parse_net_dev(text);
        assert_eq!(
            ifaces,
            vec![
                ("lo".to_owned(), 246328901, 246328901),
                ("wlp0s20f3".to_owned(), 1234, 5678)
            ]
        );
        assert_eq!(rate(100, 300, 2.0), Some(100.0));
        assert_eq!(rate(300, 100, 2.0), None, "a counter that went back");
        assert_eq!(rate(1, 2, 0.0), None);
    }

    #[test]
    fn diskstats_give_sectors() {
        let text = " 259       0 nvme0n1 8801629 2282561 367673372 1660794 9973757 5557880 988588938 53277751 0 2898194 55192903\n   7 0 loop0 1 2\n";
        assert_eq!(
            parse_diskstats(text),
            vec![("nvme0n1".to_owned(), 367673372, 988588938)]
        );
    }

    #[test]
    fn pid_stat_handles_odd_names() {
        let line = "4039636 (cat) R 4039614 4039636 4039614 0 -1 4194304 494 0 0 0 7 3 0 0 20 0 1 0 30536575 18214912 1857 18446744073709551615 1 2";
        let stat = parse_pid_stat(line).unwrap();
        assert_eq!(stat.comm, "cat");
        assert_eq!(stat.ticks, 10);
        assert_eq!(stat.start, 30536575);
        assert_eq!(stat.rss_pages, 1857);
        let odd = line.replace("(cat)", "(a) (b)");
        assert_eq!(parse_pid_stat(&odd).unwrap().comm, "a) (b");
        assert_eq!(parse_pid_stat("12 (x"), None);
        assert_eq!(parse_pid_stat(") 1 2 ("), None);
        assert_eq!(parse_pid_stat("1 (x) R 1 2"), None);
        assert_eq!(
            parse_vm_rss("Name:\tpatina\nVmRSS:\t  183012 kB\n"),
            Some(183012)
        );
        assert_eq!(parse_vm_rss("VmRSS: kB"), None);
    }

    #[test]
    fn vpn_state_from_flags_and_operstate() {
        assert!(vpn_up("0x1091\n", "unknown\n"));
        // vpn0 of NetworkManager's openconnect (AnyConnect): a tun device, up, state unknown.
        assert!(vpn_up("0x1091", "unknown"));
        assert!(vpn_up("0x1003", "up"));
        assert!(!vpn_up("0x1002", "up"), "not IFF_UP");
        assert!(!vpn_up("0x1003", "down"));
        assert!(!vpn_up("garbage", "up"));
    }

    #[test]
    fn batteries_combine() {
        let discharging = BatteryFields {
            status: "Discharging\n".to_owned(),
            capacity: Some(50),
            charge_now: Some(2_000_000),
            charge_full: Some(4_000_000),
            current_now: Some(-1_000_000),
            voltage_now: Some(12_000_000),
            ..BatteryFields::default()
        };
        let one = battery(std::slice::from_ref(&discharging)).unwrap();
        assert_eq!(one.percent, 50.0);
        assert!(!one.charging);
        assert!((one.watts - 12.0).abs() < 0.001);
        assert_eq!(one.hours_left, Some(2.0));
        let charging = BatteryFields {
            status: "Charging".to_owned(),
            energy_now: Some(30_000_000),
            energy_full: Some(40_000_000),
            power_now: Some(10_000_000),
            ..BatteryFields::default()
        };
        let both = battery(&[discharging, charging]).unwrap();
        assert!(both.charging);
        // 24 Wh + 30 Wh of 48 Wh + 40 Wh.
        assert!((both.percent - 54.0 / 88.0 * 100.0).abs() < 0.01);
        // Only a capacity.
        let plain = BatteryFields {
            capacity: Some(77),
            status: "Full".to_owned(),
            ..BatteryFields::default()
        };
        let plain = battery(&[plain]).unwrap();
        assert_eq!((plain.percent, plain.hours_left), (77.0, None));
        assert_eq!(battery(&[]), None);
    }

    #[test]
    fn short_texts_keep_their_width() {
        for v in [-5.0, 0.0, 0.4, 37.6, 99.6, 100.0, 1e9, f32::NAN] {
            assert!(fmt_percent(v).chars().count() <= 4, "{v}");
        }
        assert_eq!(fmt_percent(37.6), "38%");
        for v in [0.0, 0.26, 9.999, 12.34, 99.96, 123.4, 1e9, f32::NAN, -1.0] {
            let s = fmt_load(v);
            assert!(s.chars().count() <= 4, "{v}: {s}");
        }
        assert_eq!(fmt_load(0.26), "0.26");
        assert_eq!(fmt_load(12.34), "12.3");
        let mut b = 0.0;
        while b < 1e18 {
            let s = fmt_bytes(b);
            assert!(s.chars().count() <= 4, "{b}: {s}");
            b = b * 1.37 + 1.0;
        }
        assert_eq!(fmt_bytes(512.0), "512B");
        assert_eq!(fmt_bytes(1000.0), "1.0K");
        assert_eq!(fmt_bytes(1.2 * 1024.0 * 1024.0), "1.2M");
        assert_eq!(fmt_bytes(340.0 * 1024.0), "340K");
        assert_eq!(fmt_bytes(f64::NAN), "0B");
        for m in [-200_000, -5_400, 0, 55_400, 125_000, 9_999_999, i64::MAX] {
            assert!(fmt_temp(m).chars().count() <= 4, "{m}");
        }
        assert_eq!(fmt_temp(55_400), "55°");
        for k in [0, 800_000, 999_499, 999_500, 2_400_000, 9_960_000, u64::MAX] {
            let s = fmt_freq_khz(k);
            assert!(s.chars().count() <= 4, "{k}: {s}");
        }
        assert_eq!(fmt_freq_khz(2_400_000), "2.4G");
        assert_eq!(fmt_freq_khz(800_000), "800M");
        for r in [0, 1189, 9999, 10_000, u64::MAX] {
            assert!(fmt_rpm(r).chars().count() <= 4, "{r}");
        }
        for s in [
            0.0,
            59.0,
            2520.0,
            18720.0,
            86_399.0,
            280_000.0,
            1e12,
            f64::NAN,
        ] {
            let t = fmt_uptime(s);
            assert!(t.chars().count() <= 6, "{s}: {t}");
        }
        assert_eq!(fmt_uptime(2520.0), "42m");
        assert_eq!(fmt_uptime(5.0 * 3600.0 + 12.0 * 60.0), "5h12m");
        assert_eq!(fmt_uptime(3.0 * 86400.0 + 4.0 * 3600.0), "3d4h");
        assert_eq!(fmt_hours(2.0 + 10.0 / 60.0), "2h 10m");
        assert_eq!(fmt_hours(0.75), "45m");
        assert_eq!(fmt_uptime(12.0 * 86400.0 + 4.0 * 3600.0), "12d");
        assert_eq!(fmt_count(12_345), "999");
    }

    #[test]
    fn thresholds_parse() {
        assert_eq!(
            parse_threshold("cpu=60,85"),
            Some(("cpu".to_owned(), 60.0, 85.0))
        );
        assert_eq!(
            parse_threshold(" battery = 25 , 10 "),
            Some(("battery".to_owned(), 25.0, 10.0))
        );
        for bad in [
            "cpu",
            "cpu=1",
            "cpu=a,b",
            "=1,2",
            "cpu=-1,2",
            "cpu=inf,2",
            "cpu=1,2e9",
        ] {
            assert_eq!(parse_threshold(bad), None, "{bad}");
        }
    }
}
