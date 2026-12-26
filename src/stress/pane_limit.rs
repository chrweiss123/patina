// SPDX-License-Identifier: GPL-3.0-or-later
//! As many panes as the limit of open files allows: the soft limit is lowered to 512 for the
//! scenario, tabs open until Patina refuses the next pane with its notice. No pane may fail to
//! start for want of file descriptors, each pane may hold at most `session::FDS_PER_PANE` of
//! them, and every shell still answers. Then all close again.

use std::time::Duration;

use super::mem::Mem;
use super::{settings, Harness, Spec};
use crate::i18n::{fill, tr};
use crate::keymap::Action;
use crate::session;

/// The soft limit of open files during a round.
const SOFT_LIMIT: u64 = 512;

pub(crate) const SPEC: Spec = Spec {
    name: "pane_limit",
    rounds: 3,
    budget: Duration::from_secs(150),
    hwm_cap_mib: 1536,
    heap_noise_mib: 64,
    settings,
};

fn get_limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` only writes the `rlimit` it is given, which lives for the call.
    unsafe {
        libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
    }
    limit
}

fn set_limit(limit: &libc::rlimit) -> Result<(), String> {
    // SAFETY: `setrlimit` only reads the `rlimit` it is given, which lives for the call.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, limit) } != 0 {
        return Err(format!(
            "the limit of open files cannot be set: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    let saved = get_limit();
    let lowered = libc::rlimit {
        rlim_cur: SOFT_LIMIT.min(saved.rlim_max),
        rlim_max: saved.rlim_max,
    };
    set_limit(&lowered)?;
    let result = fill_up(h, lowered.rlim_cur);
    set_limit(&saved)?;
    result?;
    let panes = h.panes();
    let terms = h.terms(&panes);
    h.close_to_one_pane()?;
    h.terms_freed(&terms, Duration::from_secs(10))?;
    h.idle(Duration::from_millis(200))
}

/// How many open descriptors of this process point at each kind of target ("socket",
/// "anon_inode:[eventfd]", "/dev/ptmx", "pipe", a path with its digits dropped).
fn fd_kinds() -> std::collections::BTreeMap<String, u64> {
    let mut kinds = std::collections::BTreeMap::new();
    let Ok(entries) = std::fs::read_dir("/proc/self/fd") else {
        return kinds;
    };
    for entry in entries.flatten() {
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        let target = target.to_string_lossy();
        let kind = match target.split_once(":[") {
            Some((kind, _)) if kind != "anon_inode" => kind.to_owned(),
            _ => target.chars().filter(|c| !c.is_ascii_digit()).collect(),
        };
        *kinds.entry(kind).or_insert(0) += 1;
    }
    kinds
}

/// The kinds that gained descriptors from `before` to `after`, with the number gained.
fn new_kinds(
    before: &std::collections::BTreeMap<String, u64>,
    after: &std::collections::BTreeMap<String, u64>,
) -> serde_json::Value {
    let mut gained = serde_json::Map::new();
    for (kind, count) in after {
        let old = before.get(kind).copied().unwrap_or(0);
        if *count > old {
            gained.insert(kind.clone(), (count - old).into());
        }
    }
    gained.into()
}

fn fill_up(h: &mut Harness, soft: u64) -> Result<(), String> {
    let limit = session::pane_limit(soft);
    let before = Mem::sample().fds;
    let kinds_before = fd_kinds();
    let first = h.panes().len();
    for _ in 0..limit + 4 {
        let count = h.panes().len();
        h.action(Action::NewTab);
        if h.panes().len() == count {
            break;
        }
    }
    let count = h.panes().len();
    h.note("pane_limit", limit.into());
    h.note("panes", count.into());
    if count != limit {
        return Err(format!("{count} panes opened, the limit is {limit}"));
    }
    let refused = fill(
        tr("There are already {count} panes, the most possible here."),
        &[("count", &count.to_string())],
    );
    if !h.app.notices.contains(&refused) {
        return Err(format!(
            "no notice about the limit; notices: {:?}",
            h.app.notices
        ));
    }
    let failed = tr("A new shell could not be started ({reason}).")
        .split("{reason}")
        .next()
        .unwrap_or_default()
        .to_owned();
    if let Some(notice) = h
        .app
        .notices
        .iter()
        .find(|notice| notice.starts_with(&failed))
    {
        return Err(format!("a shell did not start: {notice}"));
    }
    // Every shell answers (it started with the descriptors it needs).
    for pane in h.panes() {
        let marker = h.start(pane, "true", false)?;
        if !h.wait_for(pane, &marker, Duration::from_secs(30))? {
            return Err(format!("pane {pane} did not answer"));
        }
    }
    let after = Mem::sample().fds;
    h.note("new_fd_kinds", new_kinds(&kinds_before, &fd_kinds()));
    let opened = (count - first).max(1) as u64;
    let per_pane = after.saturating_sub(before) as f64 / opened as f64;
    h.note("fds_per_pane", ((per_pane * 100.0).round() / 100.0).into());
    if per_pane > session::FDS_PER_PANE as f64 {
        return Err(format!(
            "a pane holds {per_pane:.2} file descriptors, at most {} expected",
            session::FDS_PER_PANE
        ));
    }
    Ok(())
}
