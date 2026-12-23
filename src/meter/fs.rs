// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the meter's reads go: the real `/proc` and `/sys`, or (in tests) a map of fixed
//! texts that also records which paths were read. Every read is bounded.

use std::io::Read;

/// The largest file the meter reads (`/proc/stat` of a machine with 512 cores is about 50 KiB).
pub const MAX_READ: usize = 64 * 1024;

pub trait Fs {
    /// The text of the file at `path`, at most `cap` bytes (lossy UTF-8); `None` if it cannot
    /// be read.
    fn read(&self, path: &str, cap: usize) -> Option<String>;
    /// The names in the folder `dir` (unsorted; empty if it cannot be read).
    fn list(&self, dir: &str) -> Vec<String>;
    /// Whether something is at `path` (links followed).
    fn exists(&self, path: &str) -> bool;
    /// Used share of the file system at `mount` in percent, like `df` counts it.
    fn fill(&self, mount: &str) -> Option<f32>;
}

/// The real file system.
pub struct RealFs;

impl Fs for RealFs {
    fn read(&self, path: &str, cap: usize) -> Option<String> {
        let file = std::fs::File::open(path).ok()?;
        let mut bytes = Vec::with_capacity(cap.min(4096));
        file.take(cap as u64).read_to_end(&mut bytes).ok()?;
        Some(match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        })
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .take(MAX_ENTRIES)
            .collect()
    }

    fn exists(&self, path: &str) -> bool {
        std::fs::metadata(path).is_ok()
    }

    fn fill(&self, mount: &str) -> Option<f32> {
        let path = std::ffi::CString::new(mount).ok()?;
        // SAFETY: `statvfs` is plain old data, so all zeroes is a valid value; the call reads
        // the NUL-terminated `path` and writes only into `stats`, both valid for the call.
        let stats = unsafe {
            let mut stats: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(path.as_ptr(), &mut stats) != 0 {
                return None;
            }
            stats
        };
        fill_percent(stats.f_blocks, stats.f_bfree, stats.f_bavail)
    }
}

/// The most entries a folder listing returns (`/proc` of a busy machine has some thousand).
pub const MAX_ENTRIES: usize = 65_536;

/// `df`'s use%: used blocks of those a normal user could have (the reserved ones left out).
pub fn fill_percent(blocks: u64, free: u64, available: u64) -> Option<f32> {
    let used = blocks.checked_sub(free)?;
    let room = used.checked_add(available)?;
    (room > 0).then(|| (used as f64 / room as f64 * 100.0) as f32)
}

/// Fixed texts for the tests; records every path that is read or listed.
#[cfg(test)]
#[derive(Default)]
pub struct FakeFs {
    pub files: std::collections::BTreeMap<String, String>,
    pub fills: std::collections::BTreeMap<String, f32>,
    pub touched: std::cell::RefCell<Vec<String>>,
}

#[cfg(test)]
impl FakeFs {
    pub fn with(files: &[(&str, &str)]) -> Self {
        let mut fs = Self::default();
        for (path, text) in files {
            fs.set(path, text);
        }
        fs
    }

    pub fn set(&mut self, path: &str, text: &str) {
        self.files.insert(path.to_owned(), text.to_owned());
    }

    /// The paths touched so far (read, listed or checked), and forgets them.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.touched.borrow_mut())
    }
}

#[cfg(test)]
impl Fs for FakeFs {
    fn read(&self, path: &str, cap: usize) -> Option<String> {
        self.touched.borrow_mut().push(path.to_owned());
        let text = self.files.get(path)?;
        let mut end = cap.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Some(text[..end].to_owned())
    }

    fn list(&self, dir: &str) -> Vec<String> {
        self.touched.borrow_mut().push(format!("{dir}/"));
        let prefix = format!("{dir}/");
        let mut names: Vec<String> = self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix))
            .map(|rest| rest.split('/').next().unwrap_or(rest).to_owned())
            .collect();
        names.dedup();
        names
    }

    fn exists(&self, path: &str) -> bool {
        self.touched.borrow_mut().push(format!("?{path}"));
        let prefix = format!("{path}/");
        self.files
            .keys()
            .any(|key| key == path || key.starts_with(&prefix))
    }

    fn fill(&self, mount: &str) -> Option<f32> {
        self.touched.borrow_mut().push(format!("statvfs {mount}"));
        self.fills.get(mount).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_follows_df() {
        // 100 blocks, 30 free of which 20 available to users: 70 used of 90.
        let percent = fill_percent(100, 30, 20).unwrap();
        assert!((percent - 77.78).abs() < 0.01, "{percent}");
        assert_eq!(fill_percent(0, 0, 0), None);
        assert_eq!(fill_percent(10, 20, 0), None);
    }

    #[test]
    fn real_reads_are_bounded() {
        let text = RealFs.read("/proc/self/status", 16).unwrap();
        assert!(text.len() <= 16);
        assert!(RealFs.read("/nonexistent/file", 16).is_none());
        assert!(RealFs.list("/nonexistent").is_empty());
        assert!(RealFs.fill("/").is_some());
        assert!(RealFs.fill("/nonexistent/mount").is_none());
    }

    #[test]
    fn the_fake_lists_folders_and_records_reads() {
        let fs = FakeFs::with(&[("/sys/class/net/eth0/flags", "0x1003"), ("/a", "x")]);
        assert_eq!(fs.list("/sys/class/net"), vec!["eth0"]);
        assert!(fs.exists("/sys/class/net/eth0"));
        assert_eq!(fs.read("/a", 10).as_deref(), Some("x"));
        assert_eq!(
            fs.take(),
            vec!["/sys/class/net/", "?/sys/class/net/eth0", "/a"]
        );
    }
}
