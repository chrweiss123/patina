// SPDX-License-Identifier: GPL-3.0-or-later
//! The first start of Patina 3.0: the folders of an earlier version are renamed, never read.
//!
//! 3.0 keeps no backward compatibility. Its marker file `format-3` in the config folder says
//! that the folders are 3.0's. Without it, the folders of Patina's own names (`patina` in the
//! config, data, state and cache home) are renamed to `patina.vor-3.0` (a taken name gets
//! `patina.vor-3.0-2`, `-3`, … and is never replaced), fresh folders are made and the marker is
//! written. Nothing is deleted or copied, so every file keeps its mode (the vault, the keys).
//!
//! * Two starts at once: the one that holds a lock on the config home does it, the other
//!   waits and finds the marker.
//! * A link at a folder's place is renamed as a link (never followed), and only when it lies
//!   in the user's home; a folder of another user is not touched. Where one such problem or a
//!   rename that fails is found, nothing is renamed or only what was done stays; the next start
//!   goes on, and the notice says what is open.
//! * All or nothing: a rename that fails takes back the ones before it (a folder that is a mount
//!   point, for example), so 3.0 never starts with half of the old folders renamed.
//! * While a Patina runs on the old folders (it holds the session lock of the old state folder),
//!   nothing is renamed: that Patina would write its files into the new folders again.
//! * Without an absolute `HOME` nothing is touched.

use std::ffi::{CString, OsString};
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::cleantext::one_line;
use crate::i18n::{fill, tr};

/// The file in the config folder that says the folders are 3.0's.
pub const MARKER: &str = "format-3";
/// A file in a fresh folder of 3.0 (the config folder has the marker): a later start never
/// renames such a folder, also when an earlier start was cut off after it made the folder.
const TAG: &str = ".format-3";
/// Appended to the name of a renamed folder.
const SUFFIX: &str = ".vor-3.0";
/// Most names tried for one folder.
const MAX_NAMES: u32 = 99;

/// The four base folders Patina keeps a `patina` folder in, and the home they must lie in when
/// they are links.
#[derive(Clone, Debug)]
pub struct Bases {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
}

impl Bases {
    /// From the environment (`HOME` must be absolute, `XDG_*` values only when absolute).
    pub fn from_env() -> Option<Self> {
        let var = |name| std::env::var_os(name);
        Self::from_vars(
            var("HOME"),
            [
                var("XDG_CONFIG_HOME"),
                var("XDG_DATA_HOME"),
                var("XDG_STATE_HOME"),
                var("XDG_CACHE_HOME"),
            ],
        )
    }

    /// From the values of `HOME` and of `XDG_{CONFIG,DATA,STATE,CACHE}_HOME`. Without an
    /// absolute home: `None`, whatever the `XDG_*` values say.
    fn from_vars(home: Option<OsString>, xdg: [Option<OsString>; 4]) -> Option<Self> {
        let [config, data, state, cache] = xdg;
        let place = |xdg, default: fn(Option<OsString>, Option<OsString>) -> Option<PathBuf>| {
            default(xdg, home.clone())
        };
        Some(Self {
            config: place(config, crate::envpath::config_home_from)?,
            data: place(data, crate::envpath::data_home_from)?,
            state: place(state, crate::envpath::state_home_from)?,
            cache: place(cache, crate::envpath::cache_home_from)?,
            home: crate::envpath::absolute(home)?,
        })
    }

    fn marker(&self) -> PathBuf {
        self.config.join("patina").join(MARKER)
    }

    /// The folders; the config folder is last, so a rename that fails leaves the settings (and
    /// with them the missing marker) where the next start finds them.
    fn folders(&self) -> [PathBuf; 4] {
        [&self.data, &self.state, &self.cache, &self.config].map(|base| base.join("patina"))
    }
}

/// Why a folder was not renamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A link that does not lie in the home folder.
    LinkOutsideHome,
    /// It belongs to another user.
    NotYours,
    /// A Patina runs on the old folders (it holds the session lock): they stay for now.
    Running,
    /// The system refused (the text of the error).
    Failed(String),
}

/// What a start did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Old folder and its new name.
    pub renamed: Vec<(PathBuf, PathBuf)>,
    /// Folders that were found but not renamed.
    pub problems: Vec<(PathBuf, Problem)>,
}

fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// The folders of an earlier version that are there (a missing one is no problem).
fn found(bases: &Bases) -> (Vec<PathBuf>, Vec<(PathBuf, Problem)>) {
    // SAFETY: plain system call without arguments.
    let me = unsafe { libc::geteuid() };
    let (mut folders, mut problems) = (Vec::new(), Vec::new());
    for folder in bases.folders() {
        match fs::symlink_metadata(&folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => problems.push((folder, Problem::Failed(error.to_string()))),
            Ok(meta) if meta.uid() != me => problems.push((folder, Problem::NotYours)),
            Ok(meta) if meta.is_symlink() && !folder.starts_with(&bases.home) => {
                problems.push((folder, Problem::LinkOutsideHome));
            }
            Ok(_) if folder.join(TAG).symlink_metadata().is_ok() => {}
            // Looked at first: a parent that refuses is found before the first rename.
            Ok(_) if !parent_is_writable(&folder) => problems.push((
                folder,
                Problem::Failed(io::Error::from_raw_os_error(libc::EACCES).to_string()),
            )),
            Ok(_) => folders.push(folder),
        }
    }
    (folders, problems)
}

/// Whether new names can be made in the folder that holds `folder`.
fn parent_is_writable(folder: &Path) -> bool {
    let Some(parent) = folder
        .parent()
        .and_then(|parent| CString::new(parent.as_os_str().as_bytes()).ok())
    else {
        return false;
    };
    // SAFETY: a NUL-terminated path that lives for the call.
    unsafe { libc::access(parent.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// Whether the folders of an earlier version wait for the first start (nothing is changed).
pub fn pending(bases: &Bases) -> bool {
    !is_file(&bases.marker())
        && bases
            .folders()
            .iter()
            .any(|folder| folder.symlink_metadata().is_ok())
}

/// A lock on the config home, held until it is dropped: two starts at once do not both rename.
fn lock(config_home: &Path) -> Option<fs::File> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(config_home)
        .ok()?;
    let dir = fs::File::open(config_home).ok()?;
    loop {
        // SAFETY: `flock` on a descriptor that `dir` owns and keeps open for the call.
        if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Some(dir);
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            // No lock (a file system without it): the renames below never replace anything.
            return None;
        }
    }
}

/// `rename(from, to)` that never replaces `to`: `AlreadyExists` instead.
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if tests::FAIL_FROM.with(|fail| fail.borrow().as_deref() == Some(from)) {
        return Err(io::Error::from_raw_os_error(libc::EBUSY));
    }
    let cstr = |path: &Path| {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    };
    let (from_c, to_c) = (cstr(from)?, cstr(to)?);
    // SAFETY: two NUL-terminated paths that live for the call.
    let done = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from_c.as_ptr(),
            libc::AT_FDCWD,
            to_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if done == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        // A file system or kernel without the flag: look first (the lock covers other Patinas).
        Some(libc::ENOSYS | libc::EINVAL) if to.symlink_metadata().is_err() => fs::rename(from, to),
        _ => Err(error),
    }
}

/// Renames `folder` to `<name>.vor-3.0`, or to the first free `<name>.vor-3.0-N`.
fn rename_aside(folder: &Path) -> io::Result<PathBuf> {
    let name = folder.file_name().unwrap_or_default().to_owned();
    for number in 1..=MAX_NAMES {
        let mut aside = name.clone();
        aside.push(SUFFIX);
        if number > 1 {
            aside.push(format!("-{number}"));
        }
        let to = folder.with_file_name(aside);
        match rename_noreplace(folder, &to) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            done => return done.map(|()| to),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "every name for the old folder is taken",
    ))
}

/// The first start in `bases` (a start that finds the marker does nothing).
pub fn run_in(bases: &Bases) -> Report {
    let mut report = Report::default();
    if is_file(&bases.marker()) {
        return report;
    }
    let _lock = lock(&bases.config);
    // The start that held the lock before may have done it.
    if is_file(&bases.marker()) {
        return report;
    }
    let (folders, problems) = found(bases);
    if !problems.is_empty() {
        report.problems = problems;
        return report;
    }
    let state = bases.state.join("patina");
    if !folders.is_empty()
        && !crate::session_state::lock_is_free(&state.join(crate::session_state::FILE_NAME))
    {
        report.problems.push((state, Problem::Running));
        return report;
    }
    for folder in folders {
        match rename_aside(&folder) {
            Ok(to) => report.renamed.push((folder, to)),
            // Gone since it was looked at: two homes set to one folder (XDG_STATE_HOME = XDG_DATA_HOME).
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                report
                    .problems
                    .push((folder, Problem::Failed(error.to_string())));
                // All or nothing: what was renamed goes back (what cannot go back stays listed).
                report
                    .renamed
                    .retain(|(from, to)| rename_noreplace(to, from).is_err());
                break;
            }
        }
    }
    // The fresh folders, also after a rename that failed (the next start must not take what
    // 3.0 puts there meanwhile for an old folder); the config folder comes with the marker.
    for (old, _) in report
        .renamed
        .iter()
        .filter(|(old, _)| *old != bases.config.join("patina"))
    {
        if fs::DirBuilder::new().mode(0o700).create(old).is_ok() {
            let _ = crate::config::write_new(&old.join(TAG), b"");
        }
    }
    if !report.problems.is_empty() {
        return report;
    }
    let text = report.renamed.iter().fold(
        "Patina 3.0 started on these folders. The folders of an earlier version were renamed:\n"
            .to_owned(),
        |text, (from, to)| format!("{text}{} -> {}\n", from.display(), to.display()),
    );
    if let Err(error) = crate::config::write_atomic(&bases.marker(), |file| {
        io::Write::write_all(file, text.as_bytes())
    }) {
        report
            .problems
            .push((bases.marker(), Problem::Failed(error.to_string())));
    }
    report
}

static REPORT: OnceLock<Report> = OnceLock::new();

/// The first start of this process (once; the same report for every call).
pub fn run() -> &'static Report {
    REPORT.get_or_init(|| {
        // The settings are not 3.0's yet: the language of the system (the start sets its own later).
        crate::i18n::set_language(crate::i18n::detect_system_language());
        let Some(bases) = Bases::from_env() else {
            return Report::default();
        };
        let report = run_in(&bases);
        for line in lines(&report, Some(&bases.home)) {
            eprintln!("patina: {line}");
        }
        report
    })
}

/// `patina --first-start`: the first start without a window; the exit code is 1 when a folder
/// could not be renamed.
pub fn run_cli() -> i32 {
    let report = run();
    if report.renamed.is_empty() && report.problems.is_empty() {
        println!(
            "{}",
            tr("Nothing to do: the folders are those of Patina 3.0.")
        );
    }
    i32::from(!report.problems.is_empty())
}

/// The notices of the first start for the window (translated, one line each).
pub fn notices() -> Vec<String> {
    let home = crate::envpath::home();
    lines(run(), home.as_deref())
}

fn shown(path: &Path, home: Option<&Path>) -> String {
    let text = home
        .and_then(|home| path.strip_prefix(home).ok())
        .map_or_else(
            || path.display().to_string(),
            |rest| format!("~/{}", rest.display()),
        );
    one_line(&text)
}

fn lines(report: &Report, home: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    if !report.renamed.is_empty() {
        let list: Vec<String> = report
            .renamed
            .iter()
            .map(|(from, to)| format!("{} → {}", shown(from, home), shown(to, home)))
            .collect();
        out.push(fill(
            tr("Patina 3.0 starts new: the folders of your earlier version were renamed, nothing was deleted or copied: {list}"),
            &[("list", &list.join("; "))],
        ));
    }
    for (folder, problem) in &report.problems {
        let reason = match problem {
            Problem::Running => {
                out.push(tr("Patina 3.0 did not rename the folders of your earlier version because a Patina still runs on them: close all its windows, then start Patina again").to_owned());
                continue;
            }
            Problem::LinkOutsideHome => {
                tr("it is a link that does not lie in your home folder").to_owned()
            }
            Problem::NotYours => tr("it belongs to another user").to_owned(),
            Problem::Failed(error) => one_line(error),
        };
        out.push(fill(
            tr("Patina 3.0 could not rename the old folder {folder} ({reason}); rename it yourself, for example to {folder}.vor-3.0"),
            &[("folder", &shown(folder, home)), ("reason", &reason)],
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::{symlink, PermissionsExt};

    /// A temporary home with the XDG homes at their defaults.
    fn bases(temp: &TempDir) -> Bases {
        let home = temp.0.join("home");
        Bases {
            config: home.join(".config"),
            data: home.join(".local/share"),
            state: home.join(".local/state"),
            cache: home.join(".cache"),
            home,
        }
    }

    fn put(path: &Path, text: &str, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// The folders of the 2.x fixture (config, data with the vault, state), as a user has them.
    fn old_folders(bases: &Bases) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/upgrade/2.4.x");
        fn copy(from: &Path, to: &Path) {
            fs::create_dir_all(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let target = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    fs::copy(entry.path(), &target).unwrap();
                }
            }
        }
        copy(&root.join("config"), &bases.config.join("patina"));
        copy(&root.join("data"), &bases.data.join("patina"));
        copy(&root.join("state"), &bases.state.join("patina"));
        fs::set_permissions(
            bases.data.join("patina/secrets/vault"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }

    #[test]
    fn the_folders_of_2_x_are_renamed_with_their_files_and_modes() {
        let temp = TempDir::new();
        let b = bases(&temp);
        old_folders(&b);
        let vault = b.data.join("patina/secrets/vault");
        let before = fs::read(&vault).unwrap();
        assert!(pending(&b));

        let report = run_in(&b);
        assert_eq!(report.problems, vec![]);
        assert_eq!(report.renamed.len(), 3, "{report:?}");
        // The old files are all there under the new names, byte for byte, with their modes.
        let old = b.data.join("patina.vor-3.0/secrets/vault");
        assert_eq!(fs::read(&old).unwrap(), before);
        assert_eq!(mode(&old), 0o600);
        assert!(b.config.join("patina.vor-3.0/config.toml").is_file());
        assert!(b.state.join("patina.vor-3.0/session.json").is_file());
        // 3.0 starts clean: nothing of 2.x in the new folders, which are private.
        assert!(!b.config.join("patina/config.toml").exists());
        assert!(!b.data.join("patina/secrets").exists());
        assert!(!b.state.join("patina/session.json").exists());
        assert_eq!(mode(&b.config.join("patina")), 0o700);
        assert_eq!(mode(&b.data.join("patina")), 0o700);
        assert_eq!(mode(&b.config.join("patina").join(MARKER)), 0o600);
        // No cache folder existed: none is made.
        assert!(!b.cache.join("patina").exists() && !b.cache.join("patina.vor-3.0").exists());
        assert!(!pending(&b));

        // Once only: the next start changes nothing, also with files in the new folders.
        put(&b.config.join("patina/config.toml"), "version = 1\n", 0o600);
        assert_eq!(run_in(&b), Report::default());
        assert!(b.config.join("patina/config.toml").is_file());
        assert!(!b.config.join("patina.vor-3.0-2").exists());
    }

    #[test]
    fn the_notice_names_the_renamed_folders_in_both_languages() {
        let temp = TempDir::new();
        let b = bases(&temp);
        old_folders(&b);
        let report = run_in(&b);
        let text = lines(&report, Some(&b.home)).join("\n");
        assert!(
            text.contains("~/.config/patina → ~/.config/patina.vor-3.0"),
            "{text}"
        );
        assert!(text.contains("~/.local/share/patina.vor-3.0"), "{text}");
        assert!(!text.contains(b.home.to_str().unwrap()), "{text}");
        // The German text exists for both sentences.
        crate::i18n::set_language(crate::i18n::Lang::De);
        let de = lines(&report, Some(&b.home)).join("\n");
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(
            de.contains("beginnt neu") && de.contains("umbenannt"),
            "{de}"
        );
        let problem = lines(
            &Report {
                problems: vec![(b.config.join("patina"), Problem::NotYours)],
                ..Report::default()
            },
            Some(&b.home),
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let de = lines(
            &Report {
                problems: vec![(b.config.join("patina"), Problem::NotYours)],
                ..Report::default()
            },
            Some(&b.home),
        );
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(problem[0].contains("could not rename") && de[0].contains("nicht umbenennen"));
    }

    #[test]
    fn a_fresh_start_only_writes_the_marker() {
        let temp = TempDir::new();
        let b = bases(&temp);
        assert!(!pending(&b));
        assert_eq!(run_in(&b), Report::default());
        assert!(b.marker().is_file());
        let names: Vec<_> = fs::read_dir(&b.config).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn a_taken_name_is_never_replaced() {
        let temp = TempDir::new();
        let b = bases(&temp);
        put(&b.config.join("patina/config.toml"), "new\n", 0o600);
        put(
            &b.config.join("patina.vor-3.0/keep"),
            "an older rename\n",
            0o600,
        );
        put(
            &b.config.join("patina.vor-3.0-2/keep"),
            "and another\n",
            0o600,
        );
        let report = run_in(&b);
        assert_eq!(report.problems, vec![]);
        assert_eq!(report.renamed[0].1, b.config.join("patina.vor-3.0-3"));
        assert_eq!(
            fs::read_to_string(b.config.join("patina.vor-3.0/keep")).unwrap(),
            "an older rename\n"
        );
        assert_eq!(
            fs::read_to_string(b.config.join("patina.vor-3.0-3/config.toml")).unwrap(),
            "new\n"
        );
        // A dangling link on the name counts as taken too.
        let temp = TempDir::new();
        let b = bases(&temp);
        put(&b.config.join("patina/config.toml"), "x", 0o600);
        symlink("/nonexistent", b.config.join("patina.vor-3.0")).unwrap();
        assert_eq!(run_in(&b).renamed[0].1, b.config.join("patina.vor-3.0-2"));
    }

    #[test]
    fn a_link_inside_home_is_renamed_as_a_link_and_its_target_stays() {
        let temp = TempDir::new();
        let b = bases(&temp);
        let dotfiles = b.home.join("dotfiles/patina");
        put(&dotfiles.join("config.toml"), "mine\n", 0o600);
        fs::create_dir_all(&b.config).unwrap();
        symlink(&dotfiles, b.config.join("patina")).unwrap();
        let report = run_in(&b);
        assert_eq!(report.problems, vec![]);
        let aside = b.config.join("patina.vor-3.0");
        assert!(aside.symlink_metadata().unwrap().is_symlink());
        assert_eq!(
            fs::read_to_string(dotfiles.join("config.toml")).unwrap(),
            "mine\n"
        );
        // The new folder is a folder of its own, not the target.
        assert!(!b
            .config
            .join("patina")
            .symlink_metadata()
            .unwrap()
            .is_symlink());
        assert!(!dotfiles.join(MARKER).exists());
        assert!(b.marker().is_file());
    }

    #[test]
    fn a_link_outside_home_is_left_alone_and_nothing_is_renamed() {
        let temp = TempDir::new();
        let mut b = bases(&temp);
        // The state home is outside the home folder, and its `patina` is a link.
        b.state = temp.0.join("elsewhere");
        let target = temp.0.join("target");
        put(&target.join("session.json"), "{}", 0o600);
        fs::create_dir_all(&b.state).unwrap();
        symlink(&target, b.state.join("patina")).unwrap();
        put(&b.config.join("patina/config.toml"), "old\n", 0o600);
        let report = run_in(&b);
        assert_eq!(
            report.problems,
            vec![(b.state.join("patina"), Problem::LinkOutsideHome)]
        );
        assert!(report.renamed.is_empty());
        assert!(b.config.join("patina/config.toml").is_file());
        assert!(!b.marker().exists());
        assert!(target.join("session.json").is_file());
        // A real folder outside home is Patina's own and is renamed.
        fs::remove_file(b.state.join("patina")).unwrap();
        put(&b.state.join("patina/session.json"), "{}", 0o600);
        let report = run_in(&b);
        assert_eq!(report.problems, vec![]);
        assert!(b.state.join("patina.vor-3.0/session.json").is_file());
    }

    #[test]
    fn a_read_only_parent_refuses_without_losing_anything() {
        // A user that may write anywhere (root) cannot show it.
        // SAFETY: plain system call without arguments.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let temp = TempDir::new();
        let b = bases(&temp);
        put(&b.config.join("patina/config.toml"), "old\n", 0o600);
        put(&b.data.join("patina/x"), "old\n", 0o600);
        fs::set_permissions(&b.data, fs::Permissions::from_mode(0o555)).unwrap();
        let report = run_in(&b);
        fs::set_permissions(&b.data, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!report.problems.is_empty(), "{report:?}");
        assert!(!b.marker().exists());
        assert!(b.data.join("patina/x").is_file());
        // The config folder is the last to go: it is still there. The next start, with the
        // parent writable again, does it all and writes the marker.
        assert!(b.config.join("patina/config.toml").is_file());
        let second = run_in(&b);
        assert_eq!(second.problems, vec![]);
        assert!(b.marker().is_file());
        assert!(b.data.join("patina.vor-3.0/x").is_file());
        assert!(b.config.join("patina.vor-3.0/config.toml").is_file());
        assert!(!b.config.join("patina.vor-3.0-2").exists());
    }

    #[test]
    fn a_start_cut_off_halfway_never_renames_what_3_0_made_meanwhile() {
        let temp = TempDir::new();
        let b = bases(&temp);
        put(&b.config.join("patina/config.toml"), "old\n", 0o600);
        put(&b.state.join("patina/y"), "old\n", 0o600);
        // A start that was cut off: the data folder was renamed and 3.0 made a fresh one
        // (with its tag) and keeps a file there; the config folder is still the old one.
        put(&b.data.join("patina.vor-3.0/x"), "old\n", 0o600);
        put(&b.data.join("patina/vault"), "new\n", 0o600);
        put(&b.data.join("patina").join(TAG), "", 0o600);
        let second = run_in(&b);
        assert_eq!(second.problems, vec![]);
        assert!(
            b.data.join("patina/vault").is_file(),
            "3.0's data stays: {second:?}"
        );
        assert!(!b.data.join("patina.vor-3.0-2").exists());
        assert!(b.state.join("patina.vor-3.0/y").is_file());
        assert!(b.marker().is_file());
        assert_eq!(run_in(&b), Report::default());
    }

    #[test]
    fn two_starts_at_once_rename_once() {
        let temp = TempDir::new();
        let b = bases(&temp);
        old_folders(&b);
        let gate = std::sync::Barrier::new(4);
        let reports: Vec<Report> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        gate.wait();
                        run_in(&b)
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect()
        });
        assert!(
            reports.iter().all(|report| report.problems.is_empty()),
            "{reports:?}"
        );
        let renamed: usize = reports.iter().map(|report| report.renamed.len()).sum();
        assert_eq!(renamed, 3, "{reports:?}");
        assert!(!b.config.join("patina.vor-3.0-2").exists());
        assert!(b.config.join("patina.vor-3.0/config.toml").is_file());
        assert!(b.marker().is_file());
    }

    thread_local! {
        /// A folder whose rename fails (a mount point, for example).
        pub(super) static FAIL_FROM: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn a_failed_rename_takes_back_the_ones_before_it() {
        let temp = TempDir::new();
        let b = bases(&temp);
        old_folders(&b);
        // The state folder is the second to go: the data folder was renamed by then.
        FAIL_FROM.with(|fail| *fail.borrow_mut() = Some(b.state.join("patina")));
        let report = run_in(&b);
        FAIL_FROM.with(|fail| *fail.borrow_mut() = None);
        assert_eq!(
            report.problems,
            vec![(
                b.state.join("patina"),
                Problem::Failed(io::Error::from_raw_os_error(libc::EBUSY).to_string())
            )]
        );
        assert_eq!(report.renamed, vec![]);
        // Everything is where it was, the marker is not there, and the next start does it all.
        assert!(b.data.join("patina/secrets/vault").is_file());
        assert!(b.config.join("patina/config.toml").is_file());
        assert!(!b.data.join("patina.vor-3.0").exists() && !b.marker().exists());
        assert_eq!(run_in(&b).renamed.len(), 3);
        assert!(!b.data.join("patina.vor-3.0-2").exists());
    }

    #[test]
    fn a_config_home_that_refuses_is_found_before_anything_is_renamed() {
        // A user that may write anywhere (root) cannot show it.
        // SAFETY: plain system call without arguments.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let temp = TempDir::new();
        let b = bases(&temp);
        old_folders(&b);
        fs::set_permissions(&b.config, fs::Permissions::from_mode(0o555)).unwrap();
        let report = run_in(&b);
        fs::set_permissions(&b.config, fs::Permissions::from_mode(0o755)).unwrap();
        // The config folder is the last to be renamed; the data and state folders stay too.
        assert_eq!(report.renamed, vec![]);
        assert_eq!(report.problems.len(), 1, "{report:?}");
        assert!(b.data.join("patina/secrets/vault").is_file());
        assert!(b.state.join("patina/session.json").is_file());
        assert!(!b.data.join("patina.vor-3.0").exists());
    }

    #[test]
    fn homes_set_to_the_same_folder_are_renamed_once() {
        let temp = TempDir::new();
        let mut b = bases(&temp);
        b.state = b.data.clone();
        put(&b.data.join("patina/vault"), "old\n", 0o600);
        put(&b.config.join("patina/config.toml"), "old\n", 0o600);
        let report = run_in(&b);
        assert_eq!(report.problems, vec![]);
        assert_eq!(report.renamed.len(), 2, "{report:?}");
        assert!(b.data.join("patina.vor-3.0/vault").is_file());
        assert!(b.marker().is_file());
    }

    /// Holds the session lock of the state folder, as a running Patina does.
    fn hold_session_lock(b: &Bases) -> fs::File {
        use std::os::fd::AsRawFd;
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(b.state.join("patina/session.json.lock"))
            .unwrap();
        // SAFETY: `flock` on a descriptor that `file` owns.
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        assert_eq!(locked, 0);
        file
    }

    #[test]
    fn a_running_patina_keeps_the_old_folders_until_it_ends() {
        let temp = TempDir::new();
        let b = bases(&temp);
        old_folders(&b);
        let running = hold_session_lock(&b);
        let report = run_in(&b);
        assert_eq!(
            report.problems,
            vec![(b.state.join("patina"), Problem::Running)]
        );
        assert_eq!(report.renamed, vec![]);
        assert!(b.config.join("patina/config.toml").is_file());
        assert!(b.data.join("patina/secrets/vault").is_file());
        assert!(!b.marker().exists());
        // The notice says what to do, in both languages.
        assert!(lines(&report, Some(&b.home))[0].contains("close all its windows"));
        crate::i18n::set_language(crate::i18n::Lang::De);
        let de = lines(&report, Some(&b.home)).join("\n");
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(de.contains("Schließe alle seine Fenster"), "{de}");
        // Once it has ended, the next start renames.
        drop(running);
        let report = run_in(&b);
        assert_eq!(report.problems, vec![]);
        assert_eq!(report.renamed.len(), 3);
        assert!(b.marker().is_file());
    }

    #[test]
    fn a_marker_that_is_no_file_does_not_count() {
        let temp = TempDir::new();
        let b = bases(&temp);
        put(&b.config.join("patina/config.toml"), "old\n", 0o600);
        fs::create_dir_all(b.marker()).unwrap();
        assert_eq!(run_in(&b).renamed.len(), 1);
        assert!(b.marker().is_file());
    }

    #[test]
    fn without_an_absolute_home_there_are_no_folders_to_touch() {
        let os = |text: &str| Some(OsString::from(text));
        let xdg = [os("/x/c"), os("/x/d"), os("/x/s"), os("/x/k")];
        // XDG values alone are no reason: no home, no start.
        assert!(Bases::from_vars(None, xdg.clone()).is_none());
        assert!(Bases::from_vars(os(""), xdg.clone()).is_none());
        assert!(Bases::from_vars(os("home"), xdg).is_none());
        let b = Bases::from_vars(os("/h"), [None, None, os("rel"), os("")]).unwrap();
        assert_eq!(b.config, Path::new("/h/.config"));
        assert_eq!(b.state, Path::new("/h/.local/state"));
        assert_eq!(b.cache, Path::new("/h/.cache"));
    }
}
