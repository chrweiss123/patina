// SPDX-License-Identifier: GPL-3.0-or-later
//! What the process holds: memory, open files, threads and child processes (from `/proc`),
//! and the rule that tells a leak from warming up.

use std::path::Path;

const MIB: u64 = 1024;

/// One look at the process (kibibytes and counts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mem {
    /// Resident memory now.
    pub rss_kib: u64,
    /// The highest resident memory so far.
    pub hwm_kib: u64,
    /// Resident memory that belongs to no file: the heap and the stacks (a leak shows here;
    /// fonts and the program itself are mapped files).
    pub anon_kib: u64,
    pub threads: u64,
    /// Open file descriptors.
    pub fds: u64,
    /// Running child processes.
    pub children: u64,
    /// Ended child processes nobody waited for.
    pub zombies: u64,
}

impl Mem {
    /// The process as it is now.
    pub fn sample() -> Self {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let (rss_kib, hwm_kib, anon_kib, threads) = parse_status(&status);
        let fds = std::fs::read_dir("/proc/self/fd").map_or(0, |dir| dir.count() as u64);
        let (children, zombies) = children(Path::new("/proc"), std::process::id());
        Self {
            rss_kib,
            hwm_kib,
            anon_kib,
            threads,
            fds,
            children,
            zombies,
        }
    }

    pub fn rss_mib(&self) -> u64 {
        self.rss_kib / MIB
    }

    pub fn anon_mib(&self) -> u64 {
        self.anon_kib / MIB
    }

    pub fn hwm_mib(&self) -> u64 {
        self.hwm_kib / MIB
    }
}

/// `VmRSS`, `VmHWM`, `RssAnon` (kibibytes) and `Threads` of a `/proc/<pid>/status` text.
fn parse_status(text: &str) -> (u64, u64, u64, u64) {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    };
    (
        field("VmRSS:"),
        field("VmHWM:"),
        field("RssAnon:"),
        field("Threads:"),
    )
}

/// The state and the parent of a `/proc/<pid>/stat` line (the name in brackets may hold
/// spaces and brackets itself: the fields start after the last `)`).
fn parse_stat(text: &str) -> Option<(char, u32)> {
    let rest = &text[text.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let ppid = fields.next()?.parse().ok()?;
    Some((state, ppid))
}

/// Running and zombie children of `pid`.
fn children(proc: &Path, pid: u32) -> (u64, u64) {
    let (mut running, mut zombies) = (0, 0);
    let Ok(dir) = std::fs::read_dir(proc) else {
        return (0, 0);
    };
    for entry in dir.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        match parse_stat(&stat) {
            Some(('Z', ppid)) if ppid == pid => zombies += 1,
            Some((_, ppid)) if ppid == pid => running += 1,
            _ => {}
        }
    }
    (running, zombies)
}

/// Gives freed memory back to the system, so the resident size shows what is still in use.
pub fn trim() {
    #[cfg(target_env = "gnu")]
    // SAFETY: `malloc_trim` only releases free heap memory; it takes no pointers and is safe
    // to call at any time from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// The process as the growth rule sees it after the last round: its heap and stacks are the
/// lower of the last two rounds (`before_last`, if that round came after the baseline). A leak
/// grows in every round, so the lower value still shows it; a level the allocator keeps for one
/// round only (freed arenas it has not given back yet) does not fail the scenario.
pub fn sustained(before_last: Option<&Mem>, last: &Mem) -> Mem {
    let mut seen = *last;
    if let Some(before) = before_last {
        seen.anon_kib = seen.anon_kib.min(before.anon_kib);
    }
    seen
}

/// The baseline after the warm rounds: the process as the last warm round left it, but with the
/// highest heap and stacks any warm round reached (`warm_peak_kib`). glibc keeps freed arenas and
/// gives them out again later, so the level can drop for a round and come back without a leak
/// (seen in CI: 432, 247, 354, 487 MiB with 55 panes). A leak still shows: it climbs above the
/// warm peak in each of the last two rounds (see `sustained`).
pub fn warm_base(last_warm: &Mem, warm_peak_kib: u64) -> Mem {
    let mut base = *last_warm;
    base.anon_kib = base.anon_kib.max(warm_peak_kib);
    base
}

/// The rule (see the module docs of `stress`): `base` is the process after the warm rounds,
/// `last` after the last one; `cap_mib` is the highest resident memory the scenario may reach.
/// `noise_mib` raises the allowed growth for a scenario whose allocator level swings more than
/// the rule allows between rounds without a leak (0: the plain rule).
pub fn verdict(base: &Mem, last: &Mem, cap_mib: u64, noise_mib: u64) -> Result<(), String> {
    let mut problems = Vec::new();
    // Heap and stacks only: fonts the text engine maps when a character needs one, and the
    // pages of the program itself, are files, not leaks.
    let allowed = (24 * MIB).max(base.anon_kib / 10).max(noise_mib * MIB);
    let growth = last.anon_kib.saturating_sub(base.anon_kib);
    if growth > allowed {
        problems.push(format!(
            "heap and stacks grew by {} MiB (allowed {} MiB)",
            growth / MIB,
            allowed / MIB
        ));
    }
    for (what, before, after) in [
        ("open files", base.fds, last.fds),
        ("threads", base.threads, last.threads),
        ("child processes", base.children, last.children),
    ] {
        if after > before + 2 {
            problems.push(format!("{what}: {before} -> {after}"));
        }
    }
    if last.zombies > 0 {
        problems.push(format!(
            "{} ended child process(es) were never waited for",
            last.zombies
        ));
    }
    if last.hwm_kib > cap_mib * MIB {
        problems.push(format!(
            "highest resident memory {} MiB is above the cap of {cap_mib} MiB",
            last.hwm_kib / MIB
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process with `anon_mib` of heap and stacks (and as much mapped from files).
    fn mem(anon_mib: u64) -> Mem {
        Mem {
            rss_kib: 2 * anon_mib * MIB,
            hwm_kib: 2 * anon_mib * MIB,
            anon_kib: anon_mib * MIB,
            threads: 10,
            fds: 20,
            children: 1,
            zombies: 0,
        }
    }

    #[test]
    fn status_and_stat_are_read() {
        let status = "Name:\tpatina\nVmHWM:\t  204800 kB\nVmRSS:\t  102400 kB\nRssAnon:\t   51200 kB\nThreads:\t17\n";
        assert_eq!(parse_status(status), (102_400, 204_800, 51_200, 17));
        assert_eq!(parse_status("garbage"), (0, 0, 0, 0));
        assert_eq!(parse_stat("42 (sh) S 7 42 42 0"), Some(('S', 7)));
        // A name with a space and a bracket.
        assert_eq!(parse_stat("42 (a) b) Z 9 1"), Some(('Z', 9)));
        assert_eq!(parse_stat("42 (sh"), None);
    }

    #[test]
    fn the_own_process_is_seen() {
        let now = Mem::sample();
        assert!(now.rss_kib > 0 && now.hwm_kib >= now.rss_kib);
        assert!(now.threads >= 1 && now.fds >= 3);
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .unwrap();
        assert!(Mem::sample().children > now.children);
        child.kill().unwrap();
        child.wait().unwrap();
        trim();
    }

    #[test]
    fn growth_beyond_the_rule_fails() {
        // Small processes: up to 24 MiB of growth is warming up.
        assert!(verdict(&mem(100), &mem(124), 2048, 0).is_ok());
        assert!(verdict(&mem(100), &mem(125), 2048, 0)
            .unwrap_err()
            .contains("grew by 25 MiB"));
        // Files mapped later (fonts) do not count.
        let mut fonts = mem(100);
        fonts.rss_kib += 500 * MIB;
        assert!(verdict(&mem(100), &fonts, 2048, 0).is_ok());
        // Large ones: 10 %.
        assert!(verdict(&mem(1000), &mem(1100), 4096, 0).is_ok());
        assert!(verdict(&mem(1000), &mem(1101), 4096, 0).is_err());
        // Shrinking is fine.
        assert!(verdict(&mem(500), &mem(100), 2048, 0).is_ok());
    }

    #[test]
    fn growth_must_last_for_two_rounds() {
        // CI, long_lines: 19 MiB after the warm rounds, then 13 and 49 MiB: one round's level,
        // not a leak.
        let base = mem(19);
        let seen = sustained(Some(&mem(13)), &mem(49));
        assert_eq!(seen.anon_kib, 13 * MIB);
        assert!(verdict(&base, &seen, 2048, 0).is_ok());
        // A leak grows in both rounds and still fails.
        let seen = sustained(Some(&mem(45)), &mem(70));
        assert!(verdict(&base, &seen, 2048, 0)
            .unwrap_err()
            .contains("grew by 26 MiB"));
        // Without a round between the baseline and the last one, the last one counts; the rest
        // (threads, files, the highest memory) always comes from the last round.
        let mut last = mem(49);
        last.threads += 3;
        assert_eq!(sustained(None, &last), last);
        assert!(verdict(&base, &sustained(Some(&mem(13)), &last), 2048, 0)
            .unwrap_err()
            .contains("threads"));
    }

    #[test]
    fn the_baseline_is_the_highest_warm_round() {
        // CI, many_panes_tabs: 432 and 247 MiB in the warm rounds, then 354 and 487 MiB.
        let base = warm_base(&mem(247), 432 * MIB);
        assert_eq!(base.anon_kib, 432 * MIB);
        assert_eq!(base.threads, mem(247).threads);
        assert!(verdict(&base, &sustained(Some(&mem(354)), &mem(487)), 2048, 0).is_ok());
        // A leak climbs above the warm peak in both last rounds and still fails.
        let seen = sustained(Some(&mem(480)), &mem(520));
        assert!(verdict(&base, &seen, 2048, 0)
            .unwrap_err()
            .contains("grew by 48 MiB (allowed 43 MiB)"));
        // A warm round lower than the last warm one does not lower the baseline.
        assert_eq!(warm_base(&mem(300), 200 * MIB).anon_kib, 300 * MIB);
    }

    #[test]
    fn a_noisy_scenario_may_grow_by_its_noise() {
        // CI, many_panes_tabs: 342 and 326 MiB in the warm rounds, then 427 and 495 MiB: the
        // same swing as 432, 247, 354, 487 MiB on 0.8 (no leak; the terminals were all freed).
        let base = warm_base(&mem(326), 342 * MIB);
        let seen = sustained(Some(&mem(427)), &mem(495));
        assert!(verdict(&base, &seen, 2048, 0)
            .unwrap_err()
            .contains("grew by 85 MiB (allowed 34 MiB)"));
        assert!(verdict(&base, &seen, 2048, 192).is_ok());
        // Beyond the noise it still fails.
        let seen = sustained(Some(&mem(540)), &mem(560));
        assert!(verdict(&base, &seen, 2048, 192)
            .unwrap_err()
            .contains("grew by 198 MiB (allowed 192 MiB)"));
    }

    #[test]
    fn leaked_files_threads_children_and_zombies_fail() {
        let base = mem(100);
        let mut last = base;
        last.fds += 2;
        last.threads += 2;
        last.children += 2;
        assert!(verdict(&base, &last, 2048, 0).is_ok());
        last.fds += 1;
        assert!(verdict(&base, &last, 2048, 0)
            .unwrap_err()
            .contains("open files: 20 -> 23"));
        let mut last = base;
        last.threads += 3;
        assert!(verdict(&base, &last, 2048, 0)
            .unwrap_err()
            .contains("threads"));
        let mut last = base;
        last.children += 3;
        assert!(verdict(&base, &last, 2048, 0)
            .unwrap_err()
            .contains("child processes"));
        let mut last = base;
        last.zombies = 1;
        assert!(verdict(&base, &last, 2048, 0)
            .unwrap_err()
            .contains("never waited for"));
    }

    #[test]
    fn the_cap_holds_for_the_highest_memory() {
        let base = mem(100);
        let mut last = base;
        last.hwm_kib = 1200 * MIB;
        assert!(verdict(&base, &last, 1200, 0).is_ok());
        last.hwm_kib += MIB;
        assert!(verdict(&base, &last, 1200, 0)
            .unwrap_err()
            .contains("above the cap"));
    }
}
