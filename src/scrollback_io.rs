// SPDX-License-Identifier: GPL-3.0-or-later
//! Saving a pane's scrollback (history and screen) as a text file, or opening it in a new
//! pane with `$EDITOR` or `less`.
//!
//! * Saved files go into the recording folder (Settings → Recording folder):
//!   `<label>-scrollback-<YYYYmmdd-HHMMSS>.txt`, mode 0600, never overwriting a file and never
//!   following a link (`recorder::create_file`). `.txt`: the clean-up of old recordings only
//!   takes `.log` files, so it never deletes them.
//! * For viewing, the text goes into a temporary file (mode 0600) in a private folder of this
//!   user: `$XDG_RUNTIME_DIR/patina/scrollback`, else `<state folder>/scrollback`. The viewer
//!   is started directly with the file as its last argument, never through a shell: `$EDITOR`
//!   is split into words like the arguments of a profile (quotes understood, nothing
//!   expanded). The file is deleted when the viewer's pane goes; only a viewer that ended by
//!   itself within a few seconds (a GUI editor that hands the file to its own window and
//!   returns at once) leaves it for a minute after it was written. At quit (also on SIGTERM
//!   and SIGHUP) every file still there is deleted; at the start, leftovers of a Patina that
//!   no longer runs (crashed, killed) and files older than a day are swept.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point};
use alacritty_terminal::term::Term;

use crate::envpath::{find_in_path, is_executable};

/// The most text saved or opened; beyond it the oldest lines are left out.
pub const MAX_TEXT_BYTES: usize = 64 << 20;

/// A temporary file whose viewer ended at once is kept this long after it was written (an
/// editor such as `code` without `--wait` returns at once and reads the file later).
const MIN_KEEP: Duration = Duration::from_secs(60);

/// A viewer that ends by itself sooner than this after the file was written has most likely
/// handed it to a window of its own; one that ran longer (less, vim in the pane) is done.
const QUICK_EXIT: Duration = Duration::from_secs(5);

/// Temporary files older than this are leftovers (of a crash or a quit within `MIN_KEEP`).
pub const SWEEP_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The prefix of the temporary files (the sweep only takes those).
const VIEW_PREFIX: &str = "scrollback-";

/// Most folder entries one sweep looks at.
const MAX_SWEEP_ENTRIES: usize = 10_000;

/// The whole scrollback and screen of `term` as plain text (hidden cells blank, soft-wrapped
/// rows joined, blank lines at the end dropped), ending with a newline; empty without any
/// text. Over `cap` bytes the oldest part is left out, at a line start; the flag says so.
pub fn scrollback_text<T>(term: &Term<T>, cap: usize) -> (String, bool) {
    let start = Point::new(term.topmost_line(), Column(0));
    let end = Point::new(term.bottommost_line(), term.last_column());
    finish_text(crate::selection_text::range_text(term, start, end), cap)
}

/// Drops the blank end, adds the final newline and keeps the newest `cap` bytes.
fn finish_text(mut text: String, cap: usize) -> (String, bool) {
    let kept = text.trim_end_matches(['\n', ' ']).len();
    text.truncate(kept);
    if text.is_empty() {
        return (text, false);
    }
    text.push('\n');
    if text.len() <= cap {
        return (text, false);
    }
    let from = text.len() - cap;
    // Only bytes are looked at: a newline is never inside a character.
    let start = text.as_bytes()[from..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(text.len(), |index| from + index + 1);
    (text[start..].to_owned(), true)
}

/// The name of a temporary file for viewing: `scrollback-<pid>-<YYYYmmdd-HHMMSS>.txt`.
pub fn view_name(unix_secs: u64) -> String {
    format!(
        "{VIEW_PREFIX}{}-{}.txt",
        std::process::id(),
        crate::logging::file_stamp(unix_secs)
    )
}

/// The private folder for temporary files: `<runtime>/patina/scrollback` when the runtime
/// folder is a private folder of this user (see `instance::socket_dir`), else
/// `<state>/scrollback`. The folder itself is made private when the file is created.
pub fn temp_dir_from(runtime: Option<OsString>, state: Option<PathBuf>) -> Option<PathBuf> {
    crate::instance::socket_dir(runtime)
        .ok()
        .or(state)
        .map(|dir| dir.join("scrollback"))
}

/// The program (an absolute path) and the arguments of `$EDITOR`; `None` if it is empty,
/// cannot be split, or names no executable: a bare name is looked up in `path_var`, a path
/// must be absolute (a relative one would depend on the folder Patina runs in).
fn editor_command(editor: &str, path_var: Option<&OsStr>) -> Option<(String, Vec<String>)> {
    let mut words = crate::profiles::split_args(editor.trim()).ok()?;
    if words.is_empty() {
        return None;
    }
    let program = words.remove(0);
    let resolved = if program.contains('/') {
        let path = Path::new(&program);
        if !(path.is_absolute() && is_executable(path)) {
            return None;
        }
        program
    } else {
        find_in_path(&program, path_var)?.to_str()?.to_owned()
    };
    Some((resolved, words))
}

/// The viewer without the file: `$EDITOR` if it can be used, else `less` from `path_var`.
pub fn viewer_program(
    editor: Option<&str>,
    path_var: Option<&OsStr>,
) -> Option<(String, Vec<String>)> {
    if let Some(command) = editor.and_then(|editor| editor_command(editor, path_var)) {
        return Some(command);
    }
    let less = find_in_path("less", path_var)?;
    Some((less.to_str()?.to_owned(), Vec::new()))
}

/// The program's name for display ("vim", "less").
pub fn program_name(program: &str) -> String {
    Path::new(program).file_name().map_or_else(
        || program.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// `+<line>` for a viewer known to start at that line with it (less and the usual terminal
/// editors); `None` for any other, which then starts at the top.
pub fn line_arg(program: &str, line: usize) -> Option<String> {
    const TAKE_LINE: [&str; 12] = [
        "less", "vi", "vim", "nvim", "view", "nano", "emacs", "mg", "micro", "kak", "joe", "ne",
    ];
    TAKE_LINE
        .contains(&program_name(program).as_str())
        .then(|| format!("+{}", line.max(1)))
}

/// The viewer's program and arguments with `file` (absolute) as the last argument.
pub fn viewer_argv(
    editor: Option<&str>,
    path_var: Option<&OsStr>,
    file: &Path,
) -> Option<(String, Vec<String>)> {
    if !file.is_absolute() {
        return None;
    }
    let file = file.to_str()?.to_owned();
    let (program, mut args) = viewer_program(editor, path_var)?;
    args.push(file);
    Some((program, args))
}

/// Deletes the temporary files in `dir` older than `older_than` (regular files with the
/// viewer's names only; links and other entries stay). Errors are ignored.
pub fn sweep(dir: &Path, older_than: Duration) {
    sweep_where(dir, |_, age| age >= older_than);
}

/// The sweep at the start: besides the files older than [`SWEEP_AGE`], the leftovers of a
/// Patina that no longer runs (it crashed or was killed) and of an earlier one with this
/// process id. The files of another Patina that runs stay.
pub fn sweep_at_start(dir: &Path) {
    // Without `/proc` nothing can be told about other processes: they count as running.
    let proc_mounted = Path::new("/proc/self").exists();
    sweep_at_start_with(dir, std::process::id(), |pid| {
        !proc_mounted || Path::new("/proc").join(pid.to_string()).exists()
    });
}

fn sweep_at_start_with(dir: &Path, own: u32, running: impl Fn(u32) -> bool) {
    sweep_where(dir, |name, age| {
        age >= SWEEP_AGE || owner_pid(name).is_some_and(|pid| pid == own || !running(pid))
    });
}

/// The process id in a temporary file's name (`scrollback-<pid>-<stamp>.txt`).
fn owner_pid(name: &str) -> Option<u32> {
    name.strip_prefix(VIEW_PREFIX)?
        .split('-')
        .next()?
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid > 0)
}

/// Deletes the regular files in `dir` with the viewer's names for which `old(name, age)`
/// holds (a file whose age cannot be told counts as new). Errors are ignored.
fn sweep_where(dir: &Path, old: impl Fn(&str, Duration) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(MAX_SWEEP_ENTRIES) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !(name.starts_with(VIEW_PREFIX) && name.ends_with(".txt")) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .unwrap_or(Duration::ZERO);
        if meta.file_type().is_file() && old(name, age) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// What the viewer of the scrollback is found with (the process environment; tests: their own).
#[derive(Clone, Debug, Default)]
pub struct ViewEnv {
    pub editor: Option<String>,
    pub path: Option<OsString>,
    pub runtime: Option<OsString>,
    pub state: Option<PathBuf>,
    /// The temporary files not deleted yet (deleted at quit).
    pub pending: Pending,
}

impl ViewEnv {
    pub fn from_process() -> Self {
        Self {
            editor: std::env::var("EDITOR")
                .ok()
                .filter(|editor| !editor.trim().is_empty()),
            path: std::env::var_os("PATH"),
            runtime: std::env::var_os("XDG_RUNTIME_DIR"),
            state: crate::logging::state_dir(),
            pending: Pending::default(),
        }
    }

    /// The process environment, with the leftovers of earlier viewers swept
    /// ([`sweep_at_start`]); once, when Patina starts.
    pub fn at_start() -> Self {
        let env = Self::from_process();
        if let Some(dir) = env.temp_dir() {
            sweep_at_start(&dir);
        }
        env
    }

    /// The folder for temporary files (see `temp_dir_from`).
    pub fn temp_dir(&self) -> Option<PathBuf> {
        temp_dir_from(self.runtime.clone(), self.state.clone())
    }

    /// The viewer's name for display, if one is found.
    pub fn viewer_name(&self) -> Option<String> {
        viewer_program(self.editor.as_deref(), self.path.as_deref())
            .map(|(program, _)| program_name(&program))
    }
}

/// The temporary files of this Patina that are not deleted yet: those of open viewers and
/// those kept a little longer for an editor that returned at once. [`Pending::delete_all`]
/// removes them at quit: the panes are not dropped when the app ends, and the threads that
/// wait end with the process.
#[derive(Clone, Debug, Default)]
pub struct Pending(Arc<Mutex<Vec<PathBuf>>>);

impl Pending {
    fn list(&self) -> MutexGuard<'_, Vec<PathBuf>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, path: &Path) {
        self.list().push(path.to_path_buf());
    }

    fn delete(&self, path: &Path) {
        let _ = std::fs::remove_file(path);
        self.list().retain(|other| other != path);
    }

    /// Deletes every temporary file not deleted yet (at quit).
    pub fn delete_all(&self) {
        let paths = std::mem::take(&mut *self.list());
        for path in paths {
            let _ = std::fs::remove_file(&path);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.list().len()
    }
}

/// A temporary file that is deleted when it is dropped (with the viewer's pane). Only after
/// [`TempFile::viewer_ended`] said the viewer ended at once does it stay until `MIN_KEEP`
/// after it was written.
#[derive(Debug)]
pub struct TempFile {
    path: PathBuf,
    created: Instant,
    keep: Duration,
    ended_at_once: bool,
    pending: Pending,
}

impl TempFile {
    /// Takes care of `path` (listed in `pending` until it is deleted).
    pub fn new(path: PathBuf, pending: &Pending) -> Self {
        pending.add(&path);
        Self {
            path,
            created: Instant::now(),
            keep: MIN_KEEP,
            ended_at_once: false,
            pending: pending.clone(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The viewer's process ended by itself (it was not closed with its pane). Within
    /// `QUICK_EXIT` after the file was written it most likely handed the file to a window of
    /// its own, which reads it later; a viewer that ran longer is done with it.
    pub fn viewer_ended(&mut self) {
        self.ended_at_once = self.created.elapsed() < QUICK_EXIT;
    }

    /// The file as if it had been written `ago` earlier.
    #[cfg(test)]
    fn written_ago(mut self, ago: Duration) -> Self {
        if let Some(at) = Instant::now().checked_sub(ago) {
            self.created = at;
        }
        self
    }

    #[cfg(test)]
    fn kept_for(mut self, keep: Duration) -> Self {
        self.keep = keep;
        self
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.path);
        let wait = if self.ended_at_once {
            self.keep.saturating_sub(self.created.elapsed())
        } else {
            Duration::ZERO
        };
        if wait.is_zero() {
            self.pending.delete(&path);
            return;
        }
        let pending = self.pending.clone();
        let later = path.clone();
        let spawned = std::thread::Builder::new()
            .name("scrollback-cleanup".to_owned())
            .spawn(move || {
                std::thread::sleep(wait);
                pending.delete(&later);
            });
        if spawned.is_err() {
            self.pending.delete(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::term_with_history;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};

    #[test]
    fn only_viewers_known_to_take_a_line_get_one() {
        assert_eq!(line_arg("/usr/bin/less", 12), Some("+12".into()));
        assert_eq!(line_arg("nvim", 0), Some("+1".into()));
        assert_eq!(line_arg("/usr/bin/code", 12), None);
        assert_eq!(line_arg("hx", 12), None);
    }

    #[test]
    fn the_text_joins_wrapped_rows_blanks_hidden_cells_and_drops_the_blank_end() {
        // 10 columns: "0123456789abc" wraps.
        let term = term_with_history(
            4,
            10,
            100,
            "first\r\n0123456789abc\r\nsecret: \x1b[8mhunter2\x1b[0m!\r\n\r\n",
        );
        let (text, cut) = scrollback_text(&term, MAX_TEXT_BYTES);
        assert!(!cut);
        assert!(
            text.starts_with("first\n0123456789abc\nsecret: "),
            "{text:?}"
        );
        assert!(!text.contains("hunter2"), "{text:?}");
        assert!(text.ends_with("!\n"), "{text:?}");
        // An empty terminal gives no text at all.
        let (text, cut) = scrollback_text(&term_with_history(4, 10, 100, ""), MAX_TEXT_BYTES);
        assert_eq!((text.as_str(), cut), ("", false));
    }

    #[test]
    fn the_history_is_included_and_the_cap_keeps_the_newest_lines() {
        let input: String = (0..50).map(|n| format!("line {n}\r\n")).collect();
        let term = term_with_history(5, 20, 100, &input);
        let (text, cut) = scrollback_text(&term, MAX_TEXT_BYTES);
        assert!(!cut);
        assert!(text.starts_with("line 0\n"), "{text:?}");
        assert!(text.ends_with("line 49\n"), "{text:?}");
        let (text, cut) = scrollback_text(&term, 30);
        assert!(cut);
        assert!(text.len() <= 30);
        assert!(text.starts_with("line "), "starts at a line: {text:?}");
        assert!(text.ends_with("line 49\n"));
        // Multi-byte characters are never cut in the middle.
        let (text, cut) = finish_text("ää\nöö\nüü".to_owned(), 7);
        assert!(cut);
        assert_eq!(text, "üü\n");
    }

    #[test]
    fn names() {
        // 2024-01-02 03:04:05 UTC
        let at = 1_704_164_645;
        let view = view_name(at);
        assert!(view.starts_with(VIEW_PREFIX) && view.ends_with("-20240102-030405.txt"));
    }

    /// A folder with executable stubs `names` (for `PATH`).
    fn bin_dir(names: &[&str]) -> TempDir {
        let dir = TempDir::for_programs();
        for name in names {
            let file = dir.join(name);
            std::fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    #[test]
    fn the_viewer_is_editor_without_a_shell_else_less() {
        let bin = bin_dir(&["nvim", "less", "my ed"]);
        let path = bin.as_os_str().to_owned();
        let path = Some(path.as_os_str());
        let file = Path::new("/run/user/1000/patina/scrollback/scrollback-1.txt");
        let at = |name: &str| bin.join(name).to_str().unwrap().to_owned();
        let argv = |editor: Option<&str>| viewer_argv(editor, path, file);
        // A bare name is looked up in PATH; its arguments stay, the file comes last.
        assert_eq!(
            argv(Some("nvim -R")),
            Some((
                at("nvim"),
                vec!["-R".to_owned(), file.to_str().unwrap().to_owned()]
            ))
        );
        // An absolute path, quoted; nothing is expanded.
        let quoted = format!("'{}' $HOME ~", at("my ed"));
        assert_eq!(
            argv(Some(&quoted)),
            Some((
                at("my ed"),
                vec![
                    "$HOME".to_owned(),
                    "~".to_owned(),
                    file.to_str().unwrap().to_owned()
                ]
            ))
        );
        // Relative paths, unknown programs, unclosed quotes and blanks fall back to less.
        for editor in ["./nvim", "bin/nvim", "nosuchprogram", "'nvim", "   ", ""] {
            assert_eq!(
                argv(Some(editor)),
                Some((at("less"), vec![file.to_str().unwrap().to_owned()])),
                "{editor:?}"
            );
        }
        assert_eq!(argv(None).map(|(program, _)| program), Some(at("less")));
        // No less either: nothing; a relative file: nothing.
        let empty = bin_dir(&[]);
        let empty_path = empty.as_os_str().to_owned();
        assert_eq!(viewer_argv(None, Some(empty_path.as_os_str()), file), None);
        assert_eq!(viewer_argv(Some("nvim"), path, Path::new("x.txt")), None);
        assert_eq!(program_name(&at("nvim")), "nvim");
    }

    #[test]
    fn the_temp_folder_is_private_or_the_state_folder() {
        let runtime = TempDir::sub("runtime");
        assert_eq!(
            temp_dir_from(Some(runtime.as_os_str().to_owned()), None),
            Some(runtime.join("patina").join("scrollback"))
        );
        // A runtime folder others can read is refused; the state folder is used then.
        let open = TempDir::missing("open");
        std::fs::DirBuilder::new()
            .mode(0o755)
            .create(&open.0)
            .unwrap();
        std::fs::set_permissions(&open.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = TempDir::sub("state");
        assert_eq!(
            temp_dir_from(Some(open.as_os_str().to_owned()), Some(state.0.clone())),
            Some(state.join("scrollback"))
        );
        // A link in place of the runtime folder is refused too.
        let link = TempDir::missing("link");
        symlink(&runtime.0, &link.0).unwrap();
        assert_eq!(temp_dir_from(Some(link.as_os_str().to_owned()), None), None);
        assert_eq!(temp_dir_from(None, None), None);
    }

    #[test]
    fn a_temp_file_goes_with_its_owner_and_the_sweep_takes_only_old_viewer_files() {
        let dir = TempDir::sub("temp");
        let file = dir.join(view_name(0));
        std::fs::write(&file, "text").unwrap();
        let pending = Pending::default();
        let temp = TempFile::new(file.clone(), &pending);
        assert_eq!(temp.path(), file.as_path());
        assert_eq!(pending.len(), 1);
        drop(temp);
        assert!(!file.exists());
        assert_eq!(pending.len(), 0);
        // The sweep: old viewer files go; new ones, other names and links stay.
        let old = dir.join("scrollback-1-old.txt");
        let other = dir.join("notes.txt");
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&other, "mine").unwrap();
        let target = dir.join("target");
        std::fs::write(&target, "kept").unwrap();
        let link = dir.join("scrollback-2-link.txt");
        symlink(&target, &link).unwrap();
        sweep(&dir, Duration::from_secs(3600));
        assert!(old.exists(), "too new");
        sweep(&dir, Duration::ZERO);
        assert!(!old.exists());
        assert!(other.exists());
        assert!(link.symlink_metadata().is_ok(), "a link is never taken");
        assert!(target.exists());
        // A missing folder is no error.
        sweep(&dir.join("missing"), Duration::ZERO);
    }

    #[test]
    fn a_viewer_that_ended_at_once_keeps_the_file_a_while_but_never_past_quit() {
        let dir = TempDir::sub("temp-keep");
        let pending = Pending::default();
        let file = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, "text").unwrap();
            path
        };
        // Closed with its pane while the viewer ran: deleted at once.
        let closed = file("scrollback-1-closed.txt");
        drop(TempFile::new(closed.clone(), &pending).kept_for(Duration::from_secs(600)));
        assert!(!closed.exists());
        // The viewer ran for a while (less, vim) and ended: deleted at once too.
        let used = file("scrollback-1-used.txt");
        let mut temp = TempFile::new(used.clone(), &pending)
            .kept_for(Duration::from_secs(600))
            .written_ago(QUICK_EXIT + Duration::from_secs(1));
        temp.viewer_ended();
        drop(temp);
        assert!(!used.exists());
        // It ended at once (a GUI editor that forked): kept, but deleted at quit.
        let forked = file("scrollback-1-forked.txt");
        let mut temp = TempFile::new(forked.clone(), &pending).kept_for(Duration::from_secs(600));
        temp.viewer_ended();
        drop(temp);
        assert!(forked.exists(), "an editor of its own reads it later");
        assert_eq!(pending.len(), 1);
        // An open viewer's file goes at quit as well.
        let open = file("scrollback-1-open.txt");
        let still_open = TempFile::new(open.clone(), &pending);
        assert_eq!(pending.len(), 2);
        pending.delete_all();
        assert!(!forked.exists() && !open.exists());
        assert_eq!(pending.len(), 0);
        drop(still_open);
        // Ended at once, but its time is up already: deleted at once.
        let late = file("scrollback-1-late.txt");
        let mut temp = TempFile::new(late.clone(), &pending).kept_for(Duration::ZERO);
        temp.viewer_ended();
        drop(temp);
        assert!(!late.exists());
        assert_eq!(pending.len(), 0);
    }

    #[test]
    fn the_sweep_at_the_start_takes_the_files_of_patinas_that_no_longer_run() {
        let dir = TempDir::sub("temp-start");
        let own = 4242;
        let running_pid = 77;
        let write = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, "text").unwrap();
            path
        };
        let mine = write("scrollback-4242-20240102-030405.txt");
        let dead = write("scrollback-99-20240102-030405.txt");
        let alive = write("scrollback-77-20240102-030405.txt");
        let odd = write("scrollback-x-20240102-030405.txt");
        let other = write("notes-99.txt");
        sweep_at_start_with(&dir, own, |pid| pid == running_pid);
        assert!(!mine.exists(), "an earlier Patina with this process id");
        assert!(!dead.exists(), "its Patina no longer runs");
        assert!(alive.exists(), "another Patina still uses it");
        assert!(odd.exists(), "no process id: only the age counts");
        assert!(other.exists());
        assert_eq!(owner_pid("scrollback-123-20240102-030405.txt"), Some(123));
        assert_eq!(owner_pid("scrollback-0-x.txt"), None);
        assert_eq!(owner_pid("notes.txt"), None);
        // The real check: this process runs, so its files would go only as leftovers of an
        // earlier one with the same id; a file of process 1 (always running) stays.
        let init = write("scrollback-1-20240102-030405.txt");
        sweep_at_start(&dir);
        assert!(init.exists() || !Path::new("/proc/1").exists());
    }
}
