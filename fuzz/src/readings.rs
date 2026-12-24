// SPDX-License-Identifier: GPL-3.0-or-later
//! The performance meter's parsers of `/proc` and `/sys` files, and whole samples over a file
//! system whose every file holds the input.

use std::time::{Duration, Instant};

use crate::config::{MeterSettings, VpnName};
use crate::meter::collect::{self, Sampler};
use crate::meter::fs::Fs;
use crate::meter::{sample, view, vpn, Item, Plan};

/// Every file holds the same text; every folder lists the words of the text.
struct DataFs<'a>(&'a str);

impl Fs for DataFs<'_> {
    fn read(&self, _path: &str, cap: usize) -> Option<String> {
        let mut end = cap.min(self.0.len());
        while !self.0.is_char_boundary(end) {
            end -= 1;
        }
        Some(self.0[..end].to_owned())
    }

    fn list(&self, _dir: &str) -> Vec<String> {
        self.0
            .split_ascii_whitespace()
            .filter(|name| !name.contains('/'))
            .take(16)
            .map(String::from)
            .collect()
    }

    fn exists(&self, path: &str) -> bool {
        path.len() % 2 == 0
    }

    fn fill(&self, _mount: &str) -> Option<f32> {
        sample::parse_u64(self.0).map(|v| (v % 101) as f32)
    }
}

/// The first byte picks the parser, the rest is the file's text.
pub fn meter(data: &[u8]) {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    let text = text.as_ref();
    match which % 12 {
        0 => {
            let lines = sample::parse_cpu_lines(text);
            for pair in lines.windows(2) {
                if let Some(busy) = pair[1].1.busy_since(&pair[0].1) {
                    assert!((0.0..=100.0).contains(&busy), "{busy}");
                }
            }
        }
        1 => {
            let info = sample::parse_meminfo(text);
            for share in [info.used_percent(), info.swap_percent()]
                .into_iter()
                .flatten()
            {
                assert!((0.0..=100.0).contains(&share), "{share}");
            }
        }
        2 => {
            if let Some(load) = sample::parse_loadavg(text) {
                for value in load {
                    assert!(sample::fmt_load(value).chars().count() <= 4);
                }
            }
        }
        3 => {
            if let Some(psi) = sample::parse_psi(text) {
                assert!((0.0..=100.0).contains(&psi.some10));
            }
        }
        4 => {
            for (name, rx, tx) in sample::parse_net_dev(text) {
                assert!(!name.is_empty() && name.len() <= 15 && !name.contains(':'));
                let _ = sample::rate(rx, tx, 2.0);
            }
        }
        5 => {
            let _ = sample::parse_diskstats(text);
        }
        6 => {
            if let Some(stat) = sample::parse_pid_stat(text) {
                let _ = crate::cleantext::name(&stat.comm, 32);
            }
            let _ = sample::parse_vm_rss(text);
        }
        7 => {
            let _ = sample::parse_uptime(text).map(sample::fmt_uptime);
            let _ = sample::parse_children(text);
            let _ = collect::parse_cpu_list(text);
            let _ = sample::vpn_up(text, text);
        }
        8 => {
            if let Some((id, warn, crit)) = sample::parse_threshold(text) {
                assert!(warn.is_finite() && crit.is_finite() && !id.is_empty());
            }
        }
        9 => {
            // Formatters keep their widths for any number.
            let bytes: [u8; 8] = rest
                .get(..8)
                .and_then(|b| b.try_into().ok())
                .unwrap_or([0; 8]);
            let n = u64::from_le_bytes(bytes);
            let f = f64::from_bits(n);
            assert!(sample::fmt_bytes(f).chars().count() <= 4);
            assert!(sample::fmt_percent(f as f32).chars().count() <= 4);
            assert!(sample::fmt_temp(n as i64).chars().count() <= 4);
            assert!(sample::fmt_freq_khz(n).chars().count() <= 4);
            assert!(sample::fmt_rpm(n).chars().count() <= 4);
            assert!(sample::fmt_uptime(f).chars().count() <= 6);
        }
        _ => {
            // Whole samples over files that all hold the input (VPN by type too).
            let _ = vpn::parse_tun_flags(text);
            let _ = vpn::is_wireguard(text);
            let settings = MeterSettings {
                items: Item::ALL
                    .iter()
                    .filter(|i| **i != Item::Gpu && **i != Item::GpuTemp)
                    .map(Item::id)
                    .collect(),
                vpn_by_type: true,
                // A display name longer than the header slot (a pattern matching every word).
                vpn_names: vec![VpnName {
                    pattern: "*".to_owned(),
                    name: "Firmennetz Nord".to_owned(),
                }],
                ..MeterSettings::default()
            };
            let plan = Plan::new(&settings, which % 2 == 0);
            let fs = DataFs(text);
            let mut sampler = Sampler::new();
            let start = Instant::now();
            for step in 0..2u64 {
                let readings = sampler.sample(
                    &fs,
                    &plan,
                    start + Duration::from_secs(step),
                    step,
                    Duration::from_secs(10),
                );
                for shown in &readings.items {
                    assert!(
                        shown.text.chars().count() <= view::max_chars(shown.item),
                        "{shown:?}"
                    );
                    if shown.item == Item::Vpn {
                        assert!(
                            !shown
                                .text
                                .chars()
                                .chain(shown.detail.chars())
                                .any(char::is_control),
                            "{shown:?}"
                        );
                    }
                }
            }
        }
    }
}
