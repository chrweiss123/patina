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

/// The rule (see the module docs of `stress`): `base` is the process after the warm rounds,
/// `last` after the last one; `cap_mib` is the highest resident memory the scenario may reach.
pub fn verdict(base: &Mem, last: &Mem, cap_mib: u64) -> Result<(), String> {
    let mut problems = Vec::new();
    // Heap and stacks only: fonts the text engine maps when a character needs one, and the
    // pages of the program itself, are files, not leaks.
    let allowed = (24 * MIB).max(base.anon_kib / 10);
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
        assert!(verdict(&mem(100), &mem(124), 2048).is_ok());
        assert!(verdict(&mem(100), &mem(125), 2048)
            .unwrap_err()
            .contains("grew by 25 MiB"));
        // Files mapped later (fonts) do not count.
        let mut fonts = mem(100);
        fonts.rss_kib += 500 * MIB;
        assert!(verdict(&mem(100), &fonts, 2048).is_ok());
        // Large ones: 10 %.
        assert!(verdict(&mem(1000), &mem(1100), 4096).is_ok());
        assert!(verdict(&mem(1000), &mem(1101), 4096).is_err());
        // Shrinking is fine.
        assert!(verdict(&mem(500), &mem(100), 2048).is_ok());
    }

    #[test]
    fn leaked_files_threads_children_and_zombies_fail() {
        let base = mem(100);
        let mut last = base;
        last.fds += 2;
        last.threads += 2;
        last.children += 2;
        assert!(verdict(&base, &last, 2048).is_ok());
        last.fds += 1;
        assert!(verdict(&base, &last, 2048)
            .unwrap_err()
            .contains("open files: 20 -> 23"));
        let mut last = base;
        last.threads += 3;
        assert!(verdict(&base, &last, 2048).unwrap_err().contains("threads"));
        let mut last = base;
        last.children += 3;
        assert!(verdict(&base, &last, 2048)
            .unwrap_err()
            .contains("child processes"));
        let mut last = base;
        last.zombies = 1;
        assert!(verdict(&base, &last, 2048)
            .unwrap_err()
            .contains("never waited for"));
    }

    #[test]
    fn the_cap_holds_for_the_highest_memory() {
        let base = mem(100);
        let mut last = base;
        last.hwm_kib = 1200 * MIB;
        assert!(verdict(&base, &last, 1200).is_ok());
        last.hwm_kib += MIB;
        assert!(verdict(&base, &last, 1200)
            .unwrap_err()
            .contains("above the cap"));
    }
}
