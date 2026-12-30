// SPDX-License-Identifier: MIT OR Apache-2.0
//! The invented alarms and how a refresh changes them. No clock, no random numbers (a plugin
//! has neither): the state after refresh number `tick` is a function of `tick` alone.

use patina_plugin_sdk::Color;

/// How bad an alarm is; the colour is the name of a design token, never an RGB value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sev {
    Emergency,
    Alarm,
    Critical,
    Error,
    Warning,
}

/// Worst first.
pub const SEVERITIES: [Sev; 5] = [
    Sev::Emergency,
    Sev::Alarm,
    Sev::Critical,
    Sev::Error,
    Sev::Warning,
];

impl Sev {
    pub fn id(self) -> &'static str {
        match self {
            Sev::Emergency => "emergency",
            Sev::Alarm => "alarm",
            Sev::Critical => "critical",
            Sev::Error => "error",
            Sev::Warning => "warning",
        }
    }

    pub fn from_id(id: &str) -> Option<Sev> {
        SEVERITIES.into_iter().find(|s| s.id() == id)
    }

    /// 8 (emergency) to 4 (warning): the number the filter "severity >= 5" compares.
    pub fn level(self) -> u8 {
        match self {
            Sev::Emergency => 8,
            Sev::Alarm => 7,
            Sev::Critical => 6,
            Sev::Error => 5,
            Sev::Warning => 4,
        }
    }

    pub fn color(self) -> Color {
        match self {
            Sev::Emergency => Color::Purple,
            Sev::Alarm => Color::Danger,
            Sev::Critical => Color::Orange,
            Sev::Error => Color::Yellow,
            Sev::Warning => Color::Info,
        }
    }

    fn from_level(level: u8) -> Sev {
        SEVERITIES
            .into_iter()
            .find(|s| s.level() == level)
            .unwrap_or(Sev::Warning)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Open,
    Assigned,
    Escalated,
}

impl Status {
    pub fn id(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Assigned => "assigned",
            Status::Escalated => "escalated",
        }
    }
}

/// An alarm as it is after some refreshes (`age` in minutes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alarm {
    pub key: &'static str,
    pub host: &'static str,
    pub check: &'static str,
    pub message: &'static str,
    pub sev: Sev,
    pub team: &'static str,
    pub status: Status,
    pub age: u32,
}

macro_rules! alarm {
    ($host:literal, $check:literal, $message:literal, $sev:ident, $team:literal, $status:ident, $age:literal) => {
        Alarm {
            key: $host,
            host: $host,
            check: $check,
            message: $message,
            sev: Sev::$sev,
            team: $team,
            status: Status::$status,
            age: $age,
        }
    };
}

/// Hosts, checks and messages are invented.
pub const ALARMS: [Alarm; 14] = [
    alarm!(
        "db-ber-03",
        "mysql_replication",
        "Replication stopped: Slave_SQL_Running = No, Last_SQL_Errno 1062",
        Emergency,
        "sod",
        Escalated,
        3
    ),
    alarm!(
        "lb-fra-01",
        "haproxy_backend",
        "Backend web_pool: 0 of 4 servers up",
        Alarm,
        "noc",
        Escalated,
        6
    ),
    alarm!(
        "web-fra-12",
        "service_nginx",
        "nginx.service failed (exit-code), bind() 0.0.0.0:443 failed: address already in use",
        Critical,
        "sod",
        Open,
        9
    ),
    alarm!(
        "mx-ham-02",
        "disk_root",
        "/ is 97% full (1.2 GB free)",
        Alarm,
        "sod",
        Assigned,
        14
    ),
    alarm!(
        "k8s-node-07",
        "kubelet_ready",
        "Node NotReady for 5m",
        Critical,
        "sod",
        Open,
        22
    ),
    alarm!(
        "sw-core-02",
        "if_oper_status",
        "ge-0/0/11 down (uplink rack B12)",
        Critical,
        "noc",
        Open,
        31
    ),
    alarm!(
        "backup-ber-01",
        "backup_job",
        "Job nightly-vm failed: snapshot timeout",
        Error,
        "sod",
        Assigned,
        60
    ),
    alarm!(
        "web-fra-09",
        "http_latency",
        "p95 latency 2.4 s (threshold 1.5 s)",
        Error,
        "sod",
        Open,
        64
    ),
    alarm!(
        "stor-ham-01",
        "zfs_pool",
        "Pool tank: 1 device FAULTED",
        Critical,
        "storage",
        Open,
        75
    ),
    alarm!(
        "app-fra-03",
        "jvm_heap",
        "Heap 91% after full GC",
        Warning,
        "sod",
        Open,
        95
    ),
    alarm!(
        "dns-int-02",
        "ntp_offset",
        "Clock offset 812 ms",
        Error,
        "noc",
        Open,
        120
    ),
    alarm!(
        "stor-ham-02",
        "smart_health",
        "Disk sdd: 12 reallocated sectors",
        Warning,
        "storage",
        Open,
        180
    ),
    alarm!(
        "app-fra-04",
        "cert_expiry",
        "Certificate expires in 6 days",
        Warning,
        "noc",
        Open,
        300
    ),
    alarm!(
        "mon-ber-01",
        "check_latency",
        "Check run took 48 s",
        Warning,
        "noc",
        Assigned,
        20
    ),
];

/// A small integer hash (xorshift-multiply): the same input, the same output, everywhere.
fn mix(tick: u32, index: u32) -> u32 {
    let mut x =
        tick.wrapping_mul(0x9E37_79B1) ^ index.wrapping_mul(0x85EB_CA6B).wrapping_add(0x27D4_EB2F);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^ (x >> 15)
}

/// The alarms after `tick` refreshes: ages grow, some alarms get a level worse or better, some
/// are cleared (and are not in the list), cleared ones may come back. Refresh 0 is the list as
/// written above.
pub fn alarms(tick: u32) -> Vec<Alarm> {
    if tick == 0 {
        return ALARMS.to_vec();
    }
    ALARMS
        .iter()
        .enumerate()
        .filter_map(|(i, base)| {
            let h = mix(tick, i as u32);
            // About one alarm in nine is cleared at a time.
            if h.is_multiple_of(9) {
                return None;
            }
            let shift = match (h >> 8) % 5 {
                0 => 1,
                1 => -1,
                _ => 0,
            };
            let level = i16::from(base.sev.level()) + shift;
            Some(Alarm {
                sev: Sev::from_level(level.clamp(4, 8) as u8),
                age: base.age + tick * 5 + (h >> 16) % 4,
                ..base.clone()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_state_is_the_written_list() {
        let list = alarms(0);
        assert_eq!(list.len(), ALARMS.len());
        assert_eq!(list[0].host, "db-ber-03");
        assert_eq!(list[0].sev, Sev::Emergency);
    }

    #[test]
    fn a_refresh_is_deterministic_and_changes_something() {
        assert_eq!(alarms(3), alarms(3));
        assert_ne!(alarms(1), alarms(2));
        assert_ne!(alarms(1), alarms(0));
        // Ages only grow.
        for (before, after) in alarms(0).iter().zip(alarms(4).iter()) {
            assert!(after.age >= before.age || after.key != before.key);
        }
    }

    #[test]
    fn levels_and_ids_agree() {
        for s in SEVERITIES {
            assert_eq!(Sev::from_id(s.id()), Some(s));
            assert_eq!(Sev::from_level(s.level()), s);
        }
        assert_eq!(Sev::from_id("nope"), None);
    }

    #[test]
    fn some_alarms_clear_over_many_refreshes_but_not_all() {
        for tick in 1..40 {
            let n = alarms(tick).len();
            assert!(n > 0 && n <= ALARMS.len());
        }
        assert!((1..40).any(|t| alarms(t).len() < ALARMS.len()));
    }
}
