// SPDX-License-Identifier: GPL-3.0-or-later
//! The hosts of `~/.ssh/config` and the files it includes, for the inventory.
//!
//! The ssh configuration is only ever read, never written, and nothing in it is run: a `Match`
//! block (with its `exec`) is skipped by the parser. The parser of the `patina-inventory` crate
//! does no file access; this module reads the files, under these rules:
//! - only regular files whose real path (every link resolved) lies under the user's home or
//!   `/etc/ssh`; a link that leads elsewhere is refused with a visible issue, never followed;
//! - at most 1 MiB per file, 256 files and 8 MiB in all, 16 levels of `Include`;
//! - a file that includes itself (directly or over others) is read once and the loop is
//!   reported;
//! - `~/x` is the home, a relative path is looked up in `~/.ssh` (in `/etc/ssh` for a file
//!   there, as ssh does); `*` and `?` are expanded, `%`, `$`, `[…]`, `\` and `~user` are not
//!   (an issue says so).
//!
//! The files read and their state are kept, so the app can tell by their modification time
//! (when the window gets the focus) whether to read again: no watcher thread.

use crate::hosts::ssh_config::expand_glob;
use patina_inventory::{Host, Inventory, ParseIssue, SshConfig};
use std::collections::HashSet;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_FILES: usize = 256;
pub const MAX_DEPTH: usize = 16;
/// Most issues kept over all files.
pub const MAX_ISSUES: usize = 200;

/// The places files may be read from.
#[derive(Clone, Debug)]
pub struct Roots {
    pub home: PathBuf,
    /// `/etc/ssh`.
    pub system: PathBuf,
}

impl Roots {
    /// `$HOME` and `/etc/ssh`; `None` when there is no absolute `$HOME`. In tests: none, so no
    /// test reads the real files.
    pub fn real() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())?;
        Some(Self {
            home,
            system: PathBuf::from("/etc/ssh"),
        })
    }

    /// The user's file.
    pub fn config(&self) -> PathBuf {
        self.home.join(".ssh").join("config")
    }
}

/// A problem with a file or a line of it, for the hosts page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub file: String,
    /// 0: the whole file.
    pub line: u32,
    pub text: String,
}

/// The state of a file or folder as the check for changes compares it.
pub type Stamp = Option<(SystemTime, u64)>;

pub fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// What reading the configuration gave.
#[derive(Clone, Debug, Default)]
pub struct Imported {
    pub hosts: Vec<Host>,
    /// Every file and folder that took part, with its state when it was read (a missing main
    /// file too, so that its appearance is noticed).
    pub watched: Vec<(PathBuf, Stamp)>,
    pub issues: Vec<Issue>,
    /// How many files were read.
    pub files: usize,
}

impl Imported {
    /// Whether a file or folder that took part changed since it was read.
    pub fn changed(&self) -> bool {
        self.watched.iter().any(|(path, was)| stamp(path) != *was)
    }
}

/// Reads the user's ssh configuration and its includes.
pub fn import(roots: &Roots) -> Imported {
    let mut walk = Walk {
        roots,
        canon_roots: [
            roots.home.canonicalize().ok(),
            roots.system.canonicalize().ok(),
        ],
        stack: Vec::new(),
        seen: HashSet::new(),
        total: 0,
        out: Imported::default(),
        config: SshConfig::default(),
    };
    let main = roots.config();
    walk.out.watched.push((main.clone(), stamp(&main)));
    walk.file(&main, 0, true);
    walk.out.hosts = std::mem::take(&mut walk.config.hosts);
    walk.out
}

struct Walk<'a> {
    roots: &'a Roots,
    canon_roots: [Option<PathBuf>; 2],
    /// The files being read, from the main file down (loop detection).
    stack: Vec<PathBuf>,
    /// Every file read.
    seen: HashSet<PathBuf>,
    total: u64,
    out: Imported,
    config: SshConfig,
}

enum Refused {
    Outside,
    NotRegular,
    TooLarge,
    TotalTooLarge,
    NotUtf8,
    Unreadable,
}

impl Refused {
    fn text(&self) -> &'static str {
        match self {
            Refused::Outside => {
                "not read: it is outside your home folder and /etc/ssh (a link to it is not followed)"
            }
            Refused::NotRegular => "not read: it is not a regular file",
            Refused::TooLarge => "not read: the file is larger than 1 MiB",
            Refused::TotalTooLarge => "not read: the files together are larger than 8 MiB",
            Refused::NotUtf8 => "not read: the file is not valid UTF-8",
            Refused::Unreadable => "not read: the file cannot be opened",
        }
    }
}

impl Walk<'_> {
    fn issue(&mut self, file: &Path, line: u32, text: &str) {
        if self.out.issues.len() == MAX_ISSUES {
            self.out.issues.push(Issue {
                file: String::new(),
                line: 0,
                text: "more problems follow".to_owned(),
            });
        }
        if self.out.issues.len() < MAX_ISSUES {
            self.out.issues.push(Issue {
                file: file.display().to_string(),
                line,
                text: text.to_owned(),
            });
        }
    }

    /// Reads `path` safely: `Ok(None)` when it does not exist.
    fn read(&mut self, path: &Path) -> Result<Option<(String, PathBuf)>, Refused> {
        let real = match path.canonicalize() {
            Ok(real) => real,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Refused::Unreadable),
        };
        if !self
            .canon_roots
            .iter()
            .flatten()
            .any(|root| real.starts_with(root))
        {
            return Err(Refused::Outside);
        }
        // The resolved path, without waiting for a FIFO and without following a link that was
        // swapped in since.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&real)
            .map_err(|_| Refused::Unreadable)?;
        let meta = file.metadata().map_err(|_| Refused::Unreadable)?;
        if !meta.is_file() {
            return Err(Refused::NotRegular);
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(Refused::TooLarge);
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Refused::Unreadable)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(Refused::TooLarge);
        }
        self.total += bytes.len() as u64;
        if self.total > MAX_TOTAL_BYTES {
            return Err(Refused::TotalTooLarge);
        }
        let text = String::from_utf8(bytes).map_err(|_| Refused::NotUtf8)?;
        Ok(Some((text, real)))
    }

    fn file(&mut self, path: &Path, depth: usize, main: bool) {
        let (text, real) = match self.read(path) {
            Ok(Some(read)) => read,
            // A missing file is skipped, as ssh does.
            Ok(None) => return,
            Err(refused) => {
                self.issue(path, 0, refused.text());
                return;
            }
        };
        if self.stack.contains(&real) {
            self.issue(
                path,
                0,
                "Include loop: the file includes itself and was read once",
            );
            return;
        }
        if !self.seen.insert(real.clone()) || self.seen.len() > MAX_FILES {
            return;
        }
        if !main {
            self.out.watched.push((path.to_owned(), stamp(path)));
        }
        self.out.files += 1;
        let label = path.display().to_string();
        let mut parsed = Inventory::parse_ssh_config(&text, &label);
        for issue in std::mem::take(&mut parsed.issues) {
            self.parse_issue(path, &issue);
        }
        let includes = std::mem::take(&mut parsed.includes);
        self.config.extend(parsed);
        self.stack.push(real.clone());
        for include in includes {
            if depth + 1 > MAX_DEPTH {
                self.issue(path, include.line, "Include nested too deep, not read");
                break;
            }
            self.include(path, &real, include.line, &include.path, depth);
        }
        self.stack.pop();
    }

    fn parse_issue(&mut self, file: &Path, issue: &ParseIssue) {
        let text = ParseIssue {
            line: 0,
            kind: issue.kind.clone(),
        }
        .to_string();
        self.issue(file, issue.line, &text);
    }

    fn include(&mut self, from: &Path, from_real: &Path, line: u32, pattern: &str, depth: usize) {
        let user_tilde = pattern.starts_with('~') && !pattern.starts_with("~/");
        if pattern.contains(['%', '$', '[', '\\']) || user_tilde {
            self.issue(
                from,
                line,
                "Include with %, $, [ ], \\ or ~user is not read",
            );
            return;
        }
        let path = if let Some(rest) = pattern.strip_prefix("~/") {
            self.roots.home.join(rest)
        } else if Path::new(pattern).is_absolute() {
            PathBuf::from(pattern)
        } else if from_real.starts_with(
            self.canon_roots[1]
                .as_deref()
                .unwrap_or(Path::new("/nonexistent")),
        ) {
            self.roots.system.join(pattern)
        } else {
            self.roots.home.join(".ssh").join(pattern)
        };
        let (files, complete) = expand_glob(&path);
        if !complete {
            self.issue(
                from,
                line,
                "Include: the matches of the pattern are incomplete",
            );
        }
        if pattern.contains(['*', '?']) {
            if let Some(dir) = path.parent() {
                self.out.watched.push((dir.to_owned(), stamp(dir)));
            }
        }
        for file in files {
            if self.seen.len() >= MAX_FILES {
                self.issue(
                    from,
                    line,
                    "Include: more than 256 files, the rest is not read",
                );
                return;
            }
            self.file(&file, depth + 1, false);
        }
        if !pattern.contains(['*', '?']) {
            // A file that does not exist yet is noticed when it appears.
            self.out.watched.push((path.clone(), stamp(&path)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::fs;
    use std::os::unix::fs::symlink;

    struct Setup {
        _dir: TempDir,
        roots: Roots,
        outside: PathBuf,
    }

    fn setup() -> Setup {
        let dir = TempDir::new();
        let home = dir.0.join("home");
        let system = dir.0.join("etc-ssh");
        let outside = dir.0.join("elsewhere");
        for d in [home.join(".ssh"), system.clone(), outside.clone()] {
            fs::create_dir_all(d).unwrap();
        }
        Setup {
            roots: Roots { home, system },
            outside,
            _dir: dir,
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn names(imported: &Imported) -> Vec<&str> {
        imported.hosts.iter().map(|h| h.name.as_str()).collect()
    }

    #[test]
    fn hosts_and_includes_are_read_with_their_places() {
        let s = setup();
        write(
            &s.roots.config(),
            "Include conf.d/*.conf\nInclude ~/extra\nHost web01\n  User ann\n  Port 2222\n",
        );
        write(&s.roots.home.join(".ssh/conf.d/b.conf"), "Host b1\n");
        write(&s.roots.home.join(".ssh/conf.d/a.conf"), "Host a1\n");
        write(&s.roots.home.join("extra"), "Host x1\n");
        let imported = import(&s.roots);
        assert_eq!(names(&imported), ["web01", "a1", "b1", "x1"]);
        assert_eq!(imported.files, 4);
        assert!(imported.issues.is_empty(), "{:?}", imported.issues);
        let web = &imported.hosts[0];
        assert_eq!((web.user.as_deref(), web.port), (Some("ann"), Some(2222)));
        assert!(
            matches!(&imported.hosts[1].source, patina_inventory::Source::SshConfig { file, .. } if file.ends_with("a.conf"))
        );
    }

    #[test]
    fn an_include_loop_is_read_once_and_reported() {
        let s = setup();
        write(&s.roots.config(), "Host a\nInclude b\n");
        write(&s.roots.home.join(".ssh/b"), "Host b\nInclude c\n");
        write(
            &s.roots.home.join(".ssh/c"),
            "Host c\nInclude b\nInclude config\n",
        );
        let imported = import(&s.roots);
        assert_eq!(names(&imported), ["a", "b", "c"]);
        assert_eq!(imported.files, 3);
        assert_eq!(
            imported
                .issues
                .iter()
                .filter(|i| i.text.contains("loop"))
                .count(),
            2
        );
    }

    #[test]
    fn a_deep_chain_stops_at_the_limit() {
        let s = setup();
        write(&s.roots.config(), "Include f1\n");
        for i in 1..=30 {
            write(
                &s.roots.home.join(format!(".ssh/f{i}")),
                &format!("Host h{i}\nInclude f{}\n", i + 1),
            );
        }
        let imported = import(&s.roots);
        assert!(
            imported.hosts.len() <= MAX_DEPTH + 1,
            "{}",
            imported.hosts.len()
        );
        assert!(imported.issues.iter().any(|i| i.text.contains("too deep")));
    }

    #[test]
    fn a_link_out_of_the_home_is_refused_and_not_followed() {
        let s = setup();
        write(&s.outside.join("secret"), "Host leaked\n");
        write(
            &s.roots.config(),
            "Include escape\nInclude ~/escape2\nHost fine\n",
        );
        symlink(s.outside.join("secret"), s.roots.home.join(".ssh/escape")).unwrap();
        symlink(&s.outside, s.roots.home.join("escape2")).unwrap();
        // An absolute include outside is refused as well.
        let mut text = fs::read_to_string(s.roots.config()).unwrap();
        text.push_str(&format!("Include {}\n", s.outside.join("secret").display()));
        write(&s.roots.config(), &text);
        let imported = import(&s.roots);
        assert_eq!(names(&imported), ["fine"]);
        assert!(
            imported
                .issues
                .iter()
                .filter(|i| i.text.contains("outside"))
                .count()
                >= 2
        );
    }

    #[test]
    fn a_link_inside_the_home_is_followed_and_the_main_file_may_be_one() {
        let s = setup();
        write(&s.roots.home.join("dotfiles/ssh"), "Host linked\n");
        symlink(s.roots.home.join("dotfiles/ssh"), s.roots.config()).unwrap();
        assert_eq!(names(&import(&s.roots)), ["linked"]);
        // Out of the home it is not.
        fs::remove_file(s.roots.config()).unwrap();
        write(&s.outside.join("ssh"), "Host leaked\n");
        symlink(s.outside.join("ssh"), s.roots.config()).unwrap();
        let imported = import(&s.roots);
        assert!(imported.hosts.is_empty());
        assert_eq!(imported.issues.len(), 1);
    }

    #[test]
    fn the_system_folder_is_allowed_and_its_relative_includes_stay_there() {
        let s = setup();
        write(
            &s.roots.config(),
            &format!("Include {}/site.conf\n", s.roots.system.display()),
        );
        write(
            &s.roots.system.join("site.conf"),
            "Host site1\nInclude more.conf\n",
        );
        write(&s.roots.system.join("more.conf"), "Host site2\n");
        // Not under ~/.ssh: a file of that name there is not the one.
        write(&s.roots.home.join(".ssh/more.conf"), "Host wrong\n");
        assert_eq!(names(&import(&s.roots)), ["site1", "site2"]);
    }

    #[test]
    fn odd_files_and_forms_are_refused_with_an_issue() {
        let s = setup();
        write(
            &s.roots.config(),
            "Include ~root/x\nInclude $HOME/x\nInclude big\nInclude fifo\nInclude bin\nInclude dir\nHost ok\n",
        );
        write(
            &s.roots.home.join(".ssh/big"),
            &format!("# {}\n", "x".repeat(MAX_FILE_BYTES as usize)),
        );
        crate::config::make_fifo(&s.roots.home.join(".ssh/fifo"));
        fs::write(s.roots.home.join(".ssh/bin"), [0xff, 0xfe]).unwrap();
        fs::create_dir(s.roots.home.join(".ssh/dir")).unwrap();
        let imported = import(&s.roots);
        assert_eq!(names(&imported), ["ok"]);
        let texts: Vec<&str> = imported.issues.iter().map(|i| i.text.as_str()).collect();
        for want in ["~user", "larger than 1 MiB", "not a regular", "UTF-8"] {
            assert!(texts.iter().any(|t| t.contains(want)), "{want}: {texts:?}");
        }
    }

    #[test]
    fn hostile_entries_are_refused_with_a_visible_issue() {
        let s = setup();
        write(
            &s.roots.config(),
            "Host -oProxyCommand=evil\nHost \"a b\"\nHost good\n  HostName ;rm\nHost ok\n",
        );
        let imported = import(&s.roots);
        assert_eq!(names(&imported), ["good", "ok"]);
        assert!(imported.issues.len() >= 2, "{:?}", imported.issues);
        for host in &imported.hosts {
            host.validate().unwrap();
        }
    }

    #[test]
    fn changes_are_noticed_by_the_modification_time() {
        let s = setup();
        write(&s.roots.config(), "Include conf.d/*\n");
        let imported = import(&s.roots);
        assert!(!imported.changed());
        write(&s.roots.home.join(".ssh/conf.d/new"), "Host later\n");
        assert!(imported.changed(), "a new file in an included folder");
        assert_eq!(names(&import(&s.roots)), ["later"]);
        // A main file that did not exist counts too.
        fs::remove_file(s.roots.config()).unwrap();
        let none = import(&s.roots);
        assert!(none.hosts.is_empty() && !none.changed());
        write(&s.roots.config(), "Host back\n");
        assert!(none.changed());
    }
}
