// SPDX-License-Identifier: GPL-3.0-or-later
//! Shell integration: the scripts that make bash, zsh and fish report prompts and
//! commands (OSC 133, see `osc133.rs`), and how a pane's shell is started with them.
//!
//! The scripts are part of the program (`include_str!`). When a pane starts a
//! plain local shell they are written to a per-user directory
//! (`$XDG_RUNTIME_DIR/patina/shell-integration/`, else
//! `$XDG_STATE_HOME/patina/shell-integration/`; directories 0700, files 0600), so
//! no packaging change is needed. Every directory on the way must be a real directory
//! of this user that others cannot write to (the runtime directory must be 0700);
//! otherwise the next one is tried, and without one the shell starts without integration. Nothing else is installed and nothing in the
//! user's own files is touched.
//!
//! # How each shell gets the integration
//! Patina starts the shell as a non-login interactive shell (the program from
//! `$SHELL` without arguments), so
//! * **bash** is started with `--rcfile <generated file>`. That file reads what an
//!   interactive non-login bash reads (`/etc/bash.bashrc`, `~/.bashrc`) and then
//!   sources the integration. A login shell would ignore `--rcfile`; Patina never
//!   starts one, so nothing needs to be done for that case.
//! * **zsh** gets `ZDOTDIR` pointing to a generated directory. Its `.zshenv` runs
//!   the user's own `.zshenv`, its `.zshrc` gives `ZDOTDIR` back to the user, runs
//!   the user's `.zshrc` and then sources the integration.
//! * **fish** gets `--init-command 'source <script>'`, which runs after `config.fish`.
//!
//! The shell is started directly (program and arguments), never through `sh -c`.
//! The only values written into the generated files are our own fixed paths, and
//! they are only used if they contain nothing that could end a quote.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The folder of the files below `<base>/patina`.
pub const DIR_NAME: &str = "shell-integration";
pub const BASH_SCRIPT: &str = include_str!("../assets/shell-integration/patina.bash");
pub const ZSH_SCRIPT: &str = include_str!("../assets/shell-integration/patina.zsh");
pub const FISH_SCRIPT: &str = include_str!("../assets/shell-integration/patina.fish");

/// The shells that have an integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bash,
    Zsh,
    Fish,
}

/// The shell for a program path, by the name of the file (`/usr/bin/zsh` is zsh;
/// `zsh5`, `rbash`, `-bash` and the like are not recognised).
pub fn kind(program: &str) -> Option<Kind> {
    match Path::new(program).file_name()?.to_str()? {
        "bash" => Some(Kind::Bash),
        "zsh" => Some(Kind::Zsh),
        "fish" => Some(Kind::Fish),
        _ => None,
    }
}

/// Where the generated files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    dir: PathBuf,
}

impl Files {
    /// Files below `dir`; `None` if the path could not be quoted safely inside the generated files.
    pub fn in_dir(dir: &Path) -> Option<Self> {
        let files = Self {
            dir: dir.to_owned(),
        };
        // Every path that goes into a generated file or an argument must be safe.
        files
            .all()
            .iter()
            .all(|path| safe_path(path).is_some())
            .then_some(files)
    }

    fn bash_script(&self) -> PathBuf {
        self.dir.join("patina.bash")
    }
    fn bash_rc(&self) -> PathBuf {
        self.dir.join("bashrc")
    }
    fn zsh_script(&self) -> PathBuf {
        self.dir.join("patina.zsh")
    }
    fn zsh_dir(&self) -> PathBuf {
        self.dir.join("zdotdir")
    }
    fn fish_script(&self) -> PathBuf {
        self.dir.join("patina.fish")
    }

    fn all(&self) -> [PathBuf; 5] {
        [
            self.bash_script(),
            self.bash_rc(),
            self.zsh_script(),
            self.zsh_dir().join(".zshrc"),
            self.fish_script(),
        ]
    }

    /// Every file with its content.
    pub fn contents(&self) -> Vec<(PathBuf, String)> {
        let quoted = |path: PathBuf| quote(&path).expect("paths were checked in `in_dir`");
        vec![
            (self.bash_script(), BASH_SCRIPT.to_owned()),
            (self.bash_rc(), bash_rc(&quoted(self.bash_script()))),
            (self.zsh_script(), ZSH_SCRIPT.to_owned()),
            (
                self.zsh_dir().join(".zshenv"),
                zshenv(&quoted(self.zsh_dir())),
            ),
            (
                self.zsh_dir().join(".zshrc"),
                zshrc(&quoted(self.zsh_script())),
            ),
            (self.fish_script(), FISH_SCRIPT.to_owned()),
        ]
    }

    /// Writes the files below `base` (directories 0700, files 0600), leaving those that are
    /// up to date alone. The shell runs these files, so every directory on the way must be a
    /// real directory (not a link) of this user that nobody else can write to; otherwise
    /// someone else could swap the scripts for their own. Fails if one is not.
    pub fn install(&self, base: &Base) -> io::Result<()> {
        let uid = effective_uid();
        if !base.runtime
            && matches!(fs::symlink_metadata(&base.path), Err(err) if err.kind() == io::ErrorKind::NotFound)
        {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&base.path)?;
        }
        // The XDG spec demands a runtime directory that only its owner can enter.
        check_dir(&base.path, uid, if base.runtime { 0o077 } else { 0o022 })?;
        let below = self
            .dir
            .strip_prefix(&base.path)
            .map_err(|_| io::Error::other("the folder is not below its base"))?;
        let mut dir = base.path.clone();
        for part in below.components() {
            dir.push(part);
            own_dir(&dir, uid)?;
        }
        own_dir(&self.zsh_dir(), uid)?;
        for (path, content) in self.contents() {
            write_file(&path, &content)?;
        }
        Ok(())
    }
}

/// A folder the generated files are placed below.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    pub path: PathBuf,
    /// `$XDG_RUNTIME_DIR`: used only if it exists and is private (0700). Otherwise it is the
    /// state folder, which is created when missing and must not be writable by others.
    pub runtime: bool,
}

impl Base {
    /// The generated files below this folder (`patina/shell-integration`).
    pub fn files(&self) -> Option<Files> {
        Files::in_dir(&self.path.join("patina").join(DIR_NAME))
    }
}

/// How to start a shell with the integration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub program: String,
    pub args: Vec<String>,
    /// Environment variables for the shell, on top of the usual ones.
    pub env: Vec<(String, String)>,
}

/// Program, arguments and environment that start `program` (a shell of `kind`) with the
/// integration. `user_zdotdir` is the `ZDOTDIR` of our own environment, if any.
pub fn plan(kind: Kind, program: &str, files: &Files, user_zdotdir: Option<&str>) -> Plan {
    let path = |path: PathBuf| {
        path.to_str()
            .expect("paths were checked in `in_dir`")
            .to_owned()
    };
    let (args, env) = match kind {
        Kind::Bash => (
            vec!["--rcfile".to_owned(), path(files.bash_rc())],
            Vec::new(),
        ),
        Kind::Zsh => (
            Vec::new(),
            vec![
                ("ZDOTDIR".to_owned(), path(files.zsh_dir())),
                (
                    "PATINA_USER_ZDOTDIR".to_owned(),
                    user_zdotdir.unwrap_or_default().to_owned(),
                ),
            ],
        ),
        Kind::Fish => (
            vec![
                "--init-command".to_owned(),
                format!("source {}", quote(&files.fish_script()).expect("checked")),
            ],
            Vec::new(),
        ),
    };
    Plan {
        program: program.to_owned(),
        args,
        env,
    }
}

/// Where the generated files can go, best first: the runtime directory, then the state
/// directory. Relative or missing values are not used.
pub fn bases(runtime: Option<&str>, state: Option<&str>, home: Option<&str>) -> Vec<Base> {
    let os = |value: Option<&str>| value.map(std::ffi::OsString::from);
    let state = crate::envpath::state_home_from(os(state), os(home));
    let runtime = crate::envpath::absolute(os(runtime)).map(|path| Base {
        path,
        runtime: true,
    });
    runtime
        .into_iter()
        .chain(state.map(|path| Base {
            path,
            runtime: false,
        }))
        .collect()
}

/// Installs the files below the first of `bases` where that is possible and safe.
fn install_first(bases: &[Base]) -> io::Result<Files> {
    let mut last = io::Error::other("no folder for the shell integration");
    for base in bases {
        let Some(files) = base.files() else {
            continue;
        };
        match files.install(base) {
            Ok(()) => return Ok(files),
            Err(err) => {
                log::warn!(
                    "shell integration files not written below the {} folder: {:?}",
                    if base.runtime { "runtime" } else { "state" },
                    err.kind()
                );
                last = err;
            }
        }
    }
    Err(last)
}

/// Everything needed to start the user's login shell (from `$SHELL`) with the integration:
/// installs the files and returns how to start it. `None` for shells without an
/// integration, when `$SHELL` is not usable, or when the files cannot be written
/// (then the shell simply starts as before).
pub fn prepare(shell: Option<&str>) -> Option<Plan> {
    let program = shell?;
    let kind = kind(program)?;
    if !Path::new(program).is_absolute() {
        return None;
    }
    prepare_kind(kind, program)
}

/// Like [`prepare`], for a shell of a profile: the program (an absolute path, checked by
/// the caller) and its kind are already known.
pub fn prepare_kind(kind: Kind, program: &str) -> Option<Plan> {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let bases = bases(
        env("XDG_RUNTIME_DIR").as_deref(),
        env("XDG_STATE_HOME").as_deref(),
        env("HOME").as_deref(),
    );
    match install_first(&bases) {
        Ok(files) => Some(plan(kind, program, &files, env("ZDOTDIR").as_deref())),
        Err(err) => {
            eprintln!("Shell integration not available: {err}");
            None
        }
    }
}

/// Whether a pane gets the integration: the setting is on and the pane is a plain local
/// shell (not a host connection or another program).
pub fn wanted(enabled: bool, plain_shell: bool) -> bool {
    enabled && plain_shell
}

/// The shell of this user as the environment says (`$SHELL`).
pub fn login_shell() -> Option<String> {
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())
}

/// The path as text if it can be put inside single quotes in bash, zsh and fish
/// scripts without any escaping: absolute, and free of quotes, backslashes,
/// `$`, backticks and control characters.
fn safe_path(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    let safe = path.is_absolute()
        && !text.is_empty()
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\' | '$' | '`'));
    safe.then_some(text)
}

/// The path in single quotes.
fn quote(path: &Path) -> Option<String> {
    safe_path(path).map(|text| format!("'{text}'"))
}

/// The rcfile bash is started with: what an interactive non-login bash reads, then the integration.
fn bash_rc(script: &str) -> String {
    format!(
        "# Generated by Patina; do not edit.\n\
         # Reads what an interactive non-login bash reads, then enables the integration.\n\
         if [ -r /etc/bash.bashrc ]; then . /etc/bash.bashrc; fi\n\
         if [ -r \"$HOME/.bashrc\" ]; then . \"$HOME/.bashrc\"; fi\n\
         . {script}\n"
    )
}

/// `.zshenv` of the generated `ZDOTDIR`: runs the user's own, then makes zsh read our `.zshrc`.
fn zshenv(own_dir: &str) -> String {
    format!(
        "# Generated by Patina; do not edit.\n\
         # Runs the user's own .zshenv; ZDOTDIR points to this directory again afterwards\n\
         # so zsh reads the .zshrc next to this file (which hands ZDOTDIR back).\n\
         if [[ -n ${{PATINA_USER_ZDOTDIR-}} ]]; then ZDOTDIR=$PATINA_USER_ZDOTDIR; else ZDOTDIR=$HOME; fi\n\
         if [[ -r $ZDOTDIR/.zshenv ]]; then source $ZDOTDIR/.zshenv; fi\n\
         # The user's .zshenv may have moved ZDOTDIR itself.\n\
         if [[ $ZDOTDIR != ${{PATINA_USER_ZDOTDIR:-$HOME}} ]]; then PATINA_USER_ZDOTDIR=$ZDOTDIR; fi\n\
         ZDOTDIR={own_dir}\n"
    )
}

/// `.zshrc` of the generated `ZDOTDIR`: gives `ZDOTDIR` back, runs the user's own, then the integration.
fn zshrc(script: &str) -> String {
    format!(
        "# Generated by Patina; do not edit.\n\
         if [[ -n ${{PATINA_USER_ZDOTDIR-}} ]]; then ZDOTDIR=$PATINA_USER_ZDOTDIR; else unset ZDOTDIR; fi\n\
         unset PATINA_USER_ZDOTDIR\n\
         if [[ -r ${{ZDOTDIR:-$HOME}}/.zshrc ]]; then source ${{ZDOTDIR:-$HOME}}/.zshrc; fi\n\
         source {script}\n"
    )
}

/// The effective user id of this process.
pub(crate) fn effective_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions, touches no memory of ours and cannot fail.
    unsafe { libc::geteuid() }
}

/// Whether a directory (`symlink_metadata`, so a link is not followed) can be trusted: a real
/// directory owned by `uid` without any of the `forbidden` mode bits.
fn trusted(meta: &fs::Metadata, uid: u32, forbidden: u32) -> bool {
    meta.file_type().is_dir() && meta.uid() == uid && meta.mode() & forbidden == 0
}

fn check_dir(path: &Path, uid: u32, forbidden: u32) -> io::Result<()> {
    if trusted(&fs::symlink_metadata(path)?, uid, forbidden) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a folder for the shell integration is a link, belongs to someone else or others may write to it",
        ))
    }
}

/// A directory of our own: created (0700) when missing, then checked and made private.
fn own_dir(path: &Path, uid: u32) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    check_dir(path, uid, 0o022)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// Writes a file (mode 0600) through a temporary file in the same directory, unless it is already right.
fn write_file(path: &Path, content: &str) -> io::Result<()> {
    write_file_with(path, content, |file, bytes| file.write_all(bytes))
}

/// [`write_file`] with the writing step passed in (tests make it fail). The temporary file
/// is removed whenever writing or renaming fails: its name holds the process id, so a later
/// start would never clear it.
fn write_file_with(
    path: &Path,
    content: &str,
    write: impl FnOnce(&mut fs::File, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    if fs::read(path).is_ok_and(|existing| existing == content.as_bytes()) {
        return Ok(());
    }
    let temp = path.with_extension(format!("tmp{}", std::process::id()));
    let _ = fs::remove_file(&temp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let written = write(&mut file, content.as_bytes());
    drop(file);
    written
        .and_then(|()| fs::rename(&temp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn files(dir: &str) -> Files {
        Files::in_dir(Path::new(dir)).unwrap()
    }

    #[test]
    fn shells_are_recognised_by_the_file_name() {
        assert_eq!(kind("/bin/bash"), Some(Kind::Bash));
        assert_eq!(kind("/usr/bin/zsh"), Some(Kind::Zsh));
        assert_eq!(kind("/usr/local/bin/fish"), Some(Kind::Fish));
        assert_eq!(kind("bash"), Some(Kind::Bash));
        for other in [
            "/bin/sh",
            "/bin/dash",
            "/bin/rbash",
            "/usr/bin/zsh5",
            "-bash",
            "/usr/bin/nu",
            "",
            "/",
            "/bin/xbash",
        ] {
            assert_eq!(kind(other), None, "{other}");
        }
    }

    #[test]
    fn bash_gets_an_rcfile() {
        let plan = plan(
            Kind::Bash,
            "/bin/bash",
            &files("/run/user/1000/patina/shell-integration"),
            None,
        );
        assert_eq!(plan.program, "/bin/bash");
        assert_eq!(
            plan.args,
            ["--rcfile", "/run/user/1000/patina/shell-integration/bashrc"]
        );
        assert!(plan.env.is_empty());
    }

    #[test]
    fn zsh_gets_its_own_zdotdir_and_remembers_the_users() {
        let f = files("/run/user/1000/patina/shell-integration");
        let plan = plan(Kind::Zsh, "/usr/bin/zsh", &f, None);
        assert!(plan.args.is_empty());
        assert_eq!(
            plan.env,
            [
                (
                    "ZDOTDIR".to_owned(),
                    "/run/user/1000/patina/shell-integration/zdotdir".to_owned()
                ),
                ("PATINA_USER_ZDOTDIR".to_owned(), String::new()),
            ]
        );
        let plan = super::plan(Kind::Zsh, "/usr/bin/zsh", &f, Some("/home/me/.config/zsh"));
        assert_eq!(
            plan.env[1],
            (
                "PATINA_USER_ZDOTDIR".to_owned(),
                "/home/me/.config/zsh".to_owned()
            )
        );
    }

    #[test]
    fn fish_sources_the_script_after_its_configuration() {
        let plan = plan(
            Kind::Fish,
            "/usr/bin/fish",
            &files("/run/user/1000/patina/shell-integration"),
            None,
        );
        assert_eq!(
            plan.args,
            [
                "--init-command",
                "source '/run/user/1000/patina/shell-integration/patina.fish'"
            ]
        );
        assert!(plan.env.is_empty());
    }

    #[test]
    fn unsafe_directories_are_refused() {
        for bad in [
            "/tmp/it's",
            "/tmp/a\"b",
            "/tmp/a\\b",
            "/tmp/a$b",
            "/tmp/a`b",
            "/tmp/a\nb",
            "/tmp/a\tb",
            "relative/dir",
            "",
        ] {
            assert!(Files::in_dir(Path::new(bad)).is_none(), "{bad:?}");
        }
        // Spaces and non-ASCII letters are fine inside single quotes.
        let f = files("/home/jörg müller/state/patina");
        let rc = &f
            .contents()
            .iter()
            .find(|(path, _)| path.ends_with("bashrc"))
            .unwrap()
            .1
            .clone();
        assert!(
            rc.contains(". '/home/jörg müller/state/patina/patina.bash'\n"),
            "{rc}"
        );
    }

    #[test]
    fn the_directory_comes_from_the_runtime_or_state_directory() {
        let dir = |r, s, h| {
            bases(r, s, h)
                .iter()
                .map(|base| {
                    let files = base.files().unwrap();
                    (files.dir.display().to_string(), base.runtime)
                })
                .collect::<Vec<_>>()
        };
        let owned = |list: &[(&str, bool)]| {
            list.iter()
                .map(|(path, runtime)| (path.to_string(), *runtime))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            dir(Some("/run/user/1"), Some("/s"), Some("/h")),
            owned(&[
                ("/run/user/1/patina/shell-integration", true),
                ("/s/patina/shell-integration", false)
            ])
        );
        assert_eq!(
            dir(None, Some("/s"), Some("/h")),
            owned(&[("/s/patina/shell-integration", false)])
        );
        assert_eq!(
            dir(None, None, Some("/h")),
            owned(&[("/h/.local/state/patina/shell-integration", false)])
        );
        // Relative or missing values are not used.
        assert_eq!(
            dir(Some("run"), None, Some("/h")),
            owned(&[("/h/.local/state/patina/shell-integration", false)])
        );
        assert!(dir(None, None, None).is_empty());
        assert!(dir(Some("rel"), Some("rel"), Some("rel")).is_empty());
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn only_private_folders_of_this_user_are_trusted() {
        let temp = crate::test_dir::TempDir::new();
        let uid = effective_uid();
        let meta = |path: &Path| fs::symlink_metadata(path).unwrap();
        assert!(trusted(&meta(temp.path()), uid, 0o077));
        // Someone else's folder (another uid) is never trusted.
        assert!(!trusted(&meta(temp.path()), uid.wrapping_add(1), 0o077));
        set_mode(temp.path(), 0o755);
        assert!(trusted(&meta(temp.path()), uid, 0o022));
        assert!(!trusted(&meta(temp.path()), uid, 0o077));
        set_mode(temp.path(), 0o777);
        assert!(!trusted(&meta(temp.path()), uid, 0o022));
        set_mode(temp.path(), 0o700);
        // A link to a good folder and a file are not folders.
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(temp.path(), &link).unwrap();
        assert!(!trusted(&meta(&link), uid, 0o022));
        let file = temp.path().join("file");
        fs::write(&file, "").unwrap();
        set_mode(&file, 0o600);
        assert!(!trusted(&meta(&file), uid, 0o022));
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file_behind() {
        let temp = crate::test_dir::TempDir::new();
        let path = temp.path().join("patina.bash");
        // The disk fills up halfway through (ENOSPC): the error comes back and the
        // temporary file is gone.
        let result = write_file_with(&path, "content", |file, bytes| {
            file.write_all(&bytes[..3])?;
            Err(io::Error::other("the disk is full"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
        // A write that works leaves only the file itself.
        write_file(&path, "content").unwrap();
        let names: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["patina.bash"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "content");
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn folders_others_could_change_are_refused() {
        let state = |path: &Path| Base {
            path: path.to_owned(),
            runtime: false,
        };
        // A folder on the way that others may write to.
        let temp = crate::test_dir::TempDir::new();
        fs::create_dir(temp.path().join("patina")).unwrap();
        set_mode(&temp.path().join("patina"), 0o777);
        let base = state(temp.path());
        assert!(base.files().unwrap().install(&base).is_err());
        assert!(!temp.path().join("patina/shell-integration").exists());
        // `patina` is a link to another folder (even one of ours).
        let temp = crate::test_dir::TempDir::new();
        let elsewhere = crate::test_dir::TempDir::new();
        std::os::unix::fs::symlink(elsewhere.path(), temp.path().join("patina")).unwrap();
        let base = state(temp.path());
        assert!(base.files().unwrap().install(&base).is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        // The generated zsh folder is a link.
        let temp = crate::test_dir::TempDir::new();
        let base = state(temp.path());
        let files = base.files().unwrap();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&files.dir)
            .unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), files.zsh_dir()).unwrap();
        assert!(files.install(&base).is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_runtime_folder_that_is_not_private_falls_back_to_the_state_folder() {
        let runtime = crate::test_dir::TempDir::new();
        let state = crate::test_dir::TempDir::new();
        set_mode(runtime.path(), 0o755);
        // The state folder does not exist yet; it is created.
        let state_path = state.path().join("state");
        let bases = bases(
            runtime.path().to_str(),
            state_path.to_str(),
            Some("/nonexistent"),
        );
        let files = install_first(&bases).unwrap();
        assert_eq!(files.dir, state_path.join("patina/shell-integration"));
        assert!(!runtime.path().join("patina").exists());
        assert_eq!(mode(&state_path), 0o700);
        // A private runtime folder is used.
        set_mode(runtime.path(), 0o700);
        let files = install_first(&bases).unwrap();
        assert_eq!(files.dir, runtime.path().join("patina/shell-integration"));
        // A runtime folder that does not exist is not created, and with no usable state
        // folder either there is no integration.
        let gone = runtime.path().join("gone");
        let blocked = runtime.path().join("blocked");
        fs::create_dir(&blocked).unwrap();
        set_mode(&blocked, 0o777);
        let bases = super::bases(gone.to_str(), blocked.to_str(), None);
        assert!(install_first(&bases).is_err());
        assert!(!gone.exists());
        set_mode(&blocked, 0o700);
    }

    #[test]
    fn generated_files_quote_their_paths_and_have_balanced_quotes() {
        let f = files("/run/user/1000/patina/shell-integration");
        for (path, content) in f.contents() {
            let name = path.file_name().unwrap().to_str().unwrap();
            if name.starts_with("patina.") {
                assert!(
                    content.contains("TERM_PROGRAM"),
                    "{name} only runs inside Patina"
                );
                continue;
            }
            // Generated files: every line has an even number of single quotes (no stray quote).
            for line in content.lines().filter(|line| !line.starts_with('#')) {
                assert_eq!(line.matches('\'').count() % 2, 0, "{name}: {line}");
            }
        }
        let by_name = |name: &str| {
            f.contents()
                .into_iter()
                .find(|(path, _)| path.ends_with(name))
                .unwrap()
                .1
        };
        assert!(by_name("bashrc")
            .contains("\n. '/run/user/1000/patina/shell-integration/patina.bash'\n"));
        assert!(by_name("bashrc").contains("/etc/bash.bashrc"));
        assert!(by_name("bashrc").contains("$HOME/.bashrc"));
        assert!(by_name(".zshrc")
            .contains("source '/run/user/1000/patina/shell-integration/patina.zsh'\n"));
        assert!(by_name(".zshenv")
            .contains("ZDOTDIR='/run/user/1000/patina/shell-integration/zdotdir'\n"));
    }

    #[test]
    fn scripts_only_print_marks_and_only_inside_patina() {
        for (name, script) in [
            ("bash", BASH_SCRIPT),
            ("zsh", ZSH_SCRIPT),
            ("fish", FISH_SCRIPT),
        ] {
            assert!(script.contains("TERM_PROGRAM"), "{name}");
            // zsh and fish run once per shell; bash takes an earlier run's hooks out and puts
            // them in again (see the tests that source it twice).
            if name != "bash" {
                assert!(
                    script.contains("__patina_integrated"),
                    "{name}: not idempotent"
                );
            }
            assert!(
                script.contains("133;A")
                    && script.contains("133;B")
                    && script.contains("133;C")
                    && script.contains("133;D"),
                "{name}"
            );
            // Nothing is read from the network or run through eval.
            assert!(
                !script.contains("curl") && !script.contains("eval ") && !script.contains("nc "),
                "{name}"
            );
        }
    }

    #[test]
    fn install_writes_private_files_and_is_idempotent() {
        let temp = crate::test_dir::TempDir::new();
        let base = Base {
            path: temp.path().to_owned(),
            runtime: true,
        };
        let f = base.files().unwrap();
        let dir = f.dir.clone();
        f.install(&base).unwrap();
        for (path, content) in f.contents() {
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600,
                "{path:?}"
            );
        }
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(f.zsh_dir()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        // A second time changes nothing; a damaged file is repaired.
        let stamp = fs::metadata(f.bash_script()).unwrap().modified().unwrap();
        f.install(&base).unwrap();
        assert_eq!(
            fs::metadata(f.bash_script()).unwrap().modified().unwrap(),
            stamp
        );
        fs::write(f.bash_script(), "tampered").unwrap();
        f.install(&base).unwrap();
        assert_eq!(fs::read_to_string(f.bash_script()).unwrap(), BASH_SCRIPT);
        // No temporary files are left behind.
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
    }

    // --- End to end: real shells in a pseudo terminal, with the generated files ---

    use crate::blocks::{self, State};
    use crate::session::Shell;
    use crate::session::{GridSize, Session, TermOptions};
    use std::time::{Duration, Instant};

    /// Waits until `check` holds (at most 15 seconds).
    fn wait_until(session: &Session, what: &str, check: impl Fn(&Session) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if check(session) {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        panic!(
            "timed out waiting for {what}; screen:\n{}",
            session.visible_text()
        );
    }

    fn finished_blocks(session: &Session) -> usize {
        blocks::lock(session.blocks())
            .iter()
            .filter(|block| block.state() == State::Finished)
            .count()
    }

    /// Starts `kind` with the integration in a temporary home and waits for its first
    /// prompt. `rc`: the user's own startup files (path in the home, content).
    fn start_in(
        kind: Kind,
        program: &str,
        rc: &[(&str, &str)],
        name: &str,
    ) -> (crate::test_dir::TempDir, Files, Session) {
        start_with(kind, program, rc, None, name)
    }

    /// Like [`start_in`]; `zdotdir`: a folder in the home that Patina's own environment
    /// names as `ZDOTDIR` (zsh only).
    fn start_with(
        kind: Kind,
        program: &str,
        rc: &[(&str, &str)],
        zdotdir: Option<&str>,
        name: &str,
    ) -> (crate::test_dir::TempDir, Files, Session) {
        let temp = crate::test_dir::TempDir::sub(name);
        let base = temp.path();
        let home = base.join("home");
        fs::create_dir_all(&home).unwrap();
        // Like a real home: not writable by others (shells check that for their own files).
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        for (path, content) in rc {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        let files = Files::in_dir(&base.join("integration")).unwrap();
        files
            .install(&Base {
                path: base.to_owned(),
                runtime: false,
            })
            .unwrap();
        let user_zdotdir = zdotdir.map(|dir| home.join(dir).to_str().unwrap().to_owned());
        let plan = plan(kind, program, &files, user_zdotdir.as_deref());
        let mut env = plan.env.clone();
        let home_text = home.to_str().unwrap().to_owned();
        env.push(("HOME".to_owned(), home_text.clone()));
        env.push(("XDG_CONFIG_HOME".to_owned(), format!("{home_text}/.config")));
        env.push((
            "XDG_DATA_HOME".to_owned(),
            format!("{home_text}/.local/share"),
        ));
        env.push((
            "XDG_STATE_HOME".to_owned(),
            format!("{home_text}/.local/state"),
        ));
        env.push(("XDG_CACHE_HOME".to_owned(), format!("{home_text}/.cache")));
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 100,
            lines: 30,
        };
        let shell = Shell::new(plan.program.clone(), plan.args.clone());
        let session = Session::start(
            1,
            Some(shell),
            Some(home.clone()),
            size,
            (8, 16),
            tx,
            TermOptions::default(),
            &env,
        )
        .unwrap();

        // The first prompt: a block that waits for a command; the user's prompt is intact.
        wait_until(&session, "the first prompt", |s| {
            s.visible_text().contains("PROMPT>")
        });
        wait_until(&session, "the first prompt mark", |s| {
            !blocks::lock(s.blocks()).is_empty()
        });
        (temp, files, session)
    }

    /// Starts `kind` with the integration in a temporary home, runs a few commands and checks
    /// what the app model records. `rc`: the user's own startup files (path in the home, content);
    /// `status_command`: prints the exit status of the previous command in this shell's syntax.
    fn run_commands_in(
        kind: Kind,
        program: &str,
        rc: &[(&str, &str)],
        status_command: &str,
        name: &str,
    ) {
        let (_temp, _files, session) = start_in(kind, program, rc, name);
        for (n, command) in ["true", "false", status_command, "sleep 1"]
            .into_iter()
            .enumerate()
        {
            session.write(format!("{command}\n").into_bytes());
            wait_until(&session, command, |s| finished_blocks(s) > n);
        }
        wait_until(&session, "the last prompt", |s| {
            blocks::lock(s.blocks())
                .iter()
                .last()
                .is_some_and(|block| block.state() == State::Prompt)
        });

        let finished = session.take_finished();
        let summary: Vec<_> = finished
            .iter()
            .map(|f| (f.command.as_str(), f.exit))
            .collect();
        assert_eq!(
            summary,
            [
                ("true", Some(0)),
                ("false", Some(1)),
                (status_command, Some(0)),
                ("sleep 1", Some(0))
            ],
            "screen:\n{}",
            session.visible_text()
        );
        // The shell's own status survived the integration: the command saw the status of `false`.
        let text = session.visible_text();
        assert!(text.contains("status=1"), "{text}");
        // The long command took about a second; the quick ones much less.
        let durations: Vec<_> = finished.iter().map(|f| f.duration.unwrap()).collect();
        assert!(
            durations[3] >= Duration::from_millis(900) && durations[3] < Duration::from_secs(10),
            "{durations:?}"
        );
        assert!(durations[0] < Duration::from_millis(900), "{durations:?}");
        // No escape sequence leaked onto the screen, and the prompts look as the user set them.
        assert!(!text.contains("133;") && !text.contains("ran="), "{text}");
        assert!(
            text.contains("PROMPT> true") && text.contains("PROMPT> sleep 1"),
            "{text}"
        );
        // Output of a command can be read back by block.
        let echo = finished[2].block.id;
        let (output, cut) = session.block_output(echo, blocks::MAX_TEXT_BYTES).unwrap();
        // What a PROMPT_COMMAND of the user prints comes before the end mark, so it is part of the output.
        assert_eq!((output.lines().next(), cut), (Some("status=1"), false));
        assert_eq!(session.block_command(echo).as_deref(), Some(status_command));
        // Positions are consistent with the screen: every prompt line starts with the user's prompt.
        {
            use alacritty_terminal::index::{Column, Line};
            let guard = blocks::lock(session.blocks());
            let term = session.term.lock();
            assert_eq!(
                guard.iter().count(),
                5,
                "four commands and the prompt waiting for the next"
            );
            for block in guard.iter() {
                let line = guard.grid_line(block.prompt_line) as i32;
                let row: String = (0..8)
                    .map(|col| term.grid()[Line(line)][Column(col)].c)
                    .collect();
                assert_eq!(row, "PROMPT> ", "block {} at line {line}", block.id);
            }
        }
        drop(session);
    }

    fn installed(program: &str) -> Option<String> {
        ["/bin", "/usr/bin", "/usr/local/bin"]
            .iter()
            .map(|dir| format!("{dir}/{program}"))
            .find(|path| Path::new(path).exists())
    }

    #[test]
    fn bash_reports_commands_through_the_generated_rcfile() {
        let Some(bash) = installed("bash") else {
            return;
        };
        // The user's own prompt and PROMPT_COMMAND must keep working next to the integration.
        let rc = [(
            ".bashrc",
            "PS1='PROMPT> '\nPROMPT_COMMAND='__user_hook=1'\nHISTFILE=/dev/null\n",
        )];
        run_commands_in(Kind::Bash, &bash, &rc, "echo status=$?", "bash");
    }

    #[test]
    fn bash_keeps_working_with_awkward_prompt_commands() {
        let Some(bash) = installed("bash") else {
            return;
        };
        // A value that ends in `;`, one that ends in a comment, one that runs in the background,
        // and the array form (bash 5.1 and newer; older ones only read its first element).
        for (name, command) in [
            ("semicolon", "PROMPT_COMMAND='history -a;'"),
            ("comment", "PROMPT_COMMAND='echo x #c'"),
            ("background", "PROMPT_COMMAND='sleep 0 &'"),
            (
                "array",
                "PROMPT_COMMAND=('__user_hook=1' 'history -a;' 'echo y #c')",
            ),
        ] {
            let rc = [(
                ".bashrc",
                format!("PS1='PROMPT> '\n{command}\nHISTFILE=/dev/null\n"),
            )];
            let rc: Vec<(&str, &str)> = rc
                .iter()
                .map(|(path, text)| (*path, text.as_str()))
                .collect();
            run_commands_in(
                Kind::Bash,
                &bash,
                &rc,
                "echo status=$?",
                &format!("bash-{name}"),
            );
        }
    }

    /// Bash's version as `major * 100 + minor` (`None`: it could not be asked).
    fn bash_version(bash: &str) -> Option<u32> {
        let output = std::process::Command::new(bash)
            .args(["-c", "echo $((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1]))"])
            .env_clear()
            .output()
            .ok()?;
        String::from_utf8(output.stdout).ok()?.trim().parse().ok()
    }

    #[test]
    fn bash_before_5_1_takes_its_hooks_out_of_a_string_prompt_command_again() {
        let Some(bash) = installed("bash") else {
            return;
        };
        // The part of the script that bash before 5.1 runs, on any bash.
        let from = BASH_SCRIPT.find("__patina_pc=${PROMPT_COMMAND-}").unwrap();
        let to = BASH_SCRIPT.find("unset __patina_pc").unwrap() + "unset __patina_pc".len();
        let string_mode = &BASH_SCRIPT[from..to];
        let run = |setup: &str, rounds: &[&str]| {
            let mut script = format!("{setup}\n");
            for round in rounds {
                script.push_str(&format!("{round}\n{string_mode}\n"));
            }
            script.push_str("declare -p PROMPT_COMMAND");
            let output = std::process::Command::new(&bash)
                .args(["--norc", "--noprofile", "-c", &script])
                .env_clear()
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout)
                .unwrap()
                .trim_end()
                .to_owned()
        };
        let joined = |middle: &str| {
            format!("declare -- PROMPT_COMMAND=$'__patina_pre\\n{middle}__patina_post'")
        };
        // Sourced twice, and after a ~/.bashrc set the user's value anew.
        let user = "PROMPT_COMMAND='user_hook'";
        assert_eq!(run(user, &["", ""]), joined("user_hook\\n"));
        assert_eq!(run(user, &["", user]), joined("user_hook\\n"));
        // A value of the user's that ends in `;` or a comment stays as it is.
        let comment = "PROMPT_COMMAND='a; # c'";
        assert_eq!(run(comment, &["", ""]), joined("a; # c\\n"));
        // Empty and unset.
        assert_eq!(run("PROMPT_COMMAND=", &["", ""]), joined(""));
        assert_eq!(run("unset PROMPT_COMMAND", &["", ""]), joined(""));
        // An array: bash before 5.1 reads only its first element, which gets the hooks.
        assert_eq!(
            run("PROMPT_COMMAND=(user_hook)", &["", ""]),
            "declare -a PROMPT_COMMAND=([0]=$'__patina_pre\\nuser_hook\\n__patina_post')"
        );
    }

    #[test]
    fn bash_keeps_its_marks_when_the_bashrc_or_the_integration_is_sourced_again() {
        let Some(bash) = installed("bash") else {
            return;
        };
        // Older versions run only one string PROMPT_COMMAND, which a ~/.bashrc replaces.
        if bash_version(&bash).is_none_or(|version| version < 501) {
            return;
        }
        // A ~/.bashrc that sets the prompts (PS1, PS0) and PROMPT_COMMAND anew each time it
        // runs.
        let rc = [(
            ".bashrc",
            "PS1='PROMPT> '\nPS0='ran\\n'\nPROMPT_COMMAND='__user_hook=1'\nHISTFILE=/dev/null\n",
        )];
        let (_temp, files, session) = start_in(Kind::Bash, &bash, &rc, "bash-sourced-again");
        let script = files.bash_script();
        let script = format!(". '{}'", script.to_str().unwrap());
        let commands = [
            "source ~/.bashrc",
            "false",
            script.as_str(),
            script.as_str(),
            "source ~/.bashrc",
            "false",
            "echo status=$? hooks=$(declare -p PROMPT_COMMAND | grep -o __patina_post | wc -l)",
        ];
        for (n, command) in commands.into_iter().enumerate() {
            session.write(format!("{command}\n").into_bytes());
            wait_until(&session, command, |s| finished_blocks(s) > n);
        }
        wait_until(&session, "the last prompt", |s| {
            blocks::lock(s.blocks())
                .iter()
                .last()
                .is_some_and(|block| block.state() == State::Prompt)
        });
        let exits: Vec<_> = session.take_finished().iter().map(|f| f.exit).collect();
        assert_eq!(
            exits,
            [0, 1, 0, 0, 0, 1, 0].map(Some),
            "screen:\n{}",
            session.visible_text()
        );
        // The status of `false` reached the command, and the hook is there once.
        let text = session.visible_text();
        assert!(text.contains("status=1 hooks=1"), "{text}");
        assert!(!text.contains("133;") && !text.contains("ran="), "{text}");
        // Every prompt still starts where the marks say, with the user's prompt.
        {
            use alacritty_terminal::index::{Column, Line};
            let guard = blocks::lock(session.blocks());
            let term = session.term.lock();
            assert_eq!(guard.iter().count(), commands.len() + 1);
            for block in guard.iter() {
                let line = guard.grid_line(block.prompt_line) as i32;
                let row: String = (0..8)
                    .map(|col| term.grid()[Line(line)][Column(col)].c)
                    .collect();
                assert_eq!(row, "PROMPT> ", "block {} at line {line}", block.id);
            }
        }
        drop(session);
    }

    #[test]
    fn zsh_reports_commands_through_the_generated_zdotdir() {
        let Some(zsh) = installed("zsh") else {
            return;
        };
        // The distribution's /etc/zsh/zshrc stays out of the test: on some systems (CI
        // runners) its `compinit` finds group-writable system completion folders and stops at
        // a question before the first prompt. The integration does not depend on it.
        let rc = [
            (".zshenv", "unsetopt GLOBAL_RCS\n"),
            (".zshrc", "PROMPT='PROMPT> '\nHISTFILE=/dev/null\n"),
        ];
        run_commands_in(Kind::Zsh, &zsh, &rc, "echo status=$?", "zsh");
    }

    #[test]
    fn fish_reports_commands_through_init_command() {
        let Some(fish) = installed("fish") else {
            return;
        };
        let rc = [(
            ".config/fish/config.fish",
            "function fish_prompt\n    printf 'PROMPT> '\nend\nset -g fish_greeting\n",
        )];
        run_commands_in(Kind::Fish, &fish, &rc, "echo status=$status", "fish");
    }

    /// Every file below `home` (relative path → content); folders are followed, links are not.
    fn home_files(home: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut found = std::collections::BTreeMap::new();
        let mut pending = vec![home.to_owned()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap().filter_map(Result::ok) {
                let path = entry.path();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    pending.push(path);
                } else if kind.is_file() {
                    let relative = path
                        .strip_prefix(home)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned();
                    found.insert(relative, fs::read(&path).unwrap());
                }
            }
        }
        found
    }

    /// Starts `kind` with the integration and the user's own startup files `rc`, runs `checks`
    /// (command, first line of its output) and makes sure that
    /// * what the user's files define (aliases, functions, variables, prompt) still works,
    /// * nothing of the integration is left in the environment the user's commands see,
    /// * every mark still arrives (one finished block per command, exit 0),
    /// * the home holds exactly the user's files afterwards, unchanged; only files below
    ///   `shell_owned` (the shell's own history or variables) may have been added.
    fn user_config_keeps_working(
        kind: Kind,
        program: &str,
        rc: &[(&str, &str)],
        zdotdir: Option<&str>,
        checks: &[(&str, &str)],
        shell_owned: &[&str],
        name: &str,
    ) {
        let (temp, files, session) = start_with(kind, program, rc, zdotdir, name);
        let home = temp.path().join("home");
        for (n, (command, _)) in checks.iter().enumerate() {
            session.write(format!("{command}\n").into_bytes());
            wait_until(&session, command, |s| finished_blocks(s) > n);
        }
        let finished = session.take_finished();
        assert_eq!(finished.len(), checks.len());
        for (block, (command, expected)) in finished.iter().zip(checks) {
            let (output, _) = session
                .block_output(block.block.id, blocks::MAX_TEXT_BYTES)
                .unwrap();
            let expected = expected.replace("{home}", home.to_str().unwrap());
            assert_eq!(
                (block.command.as_str(), output.lines().next(), block.exit),
                (*command, Some(expected.as_str()), Some(0)),
                "screen:\n{}",
                session.visible_text()
            );
        }
        // Nothing points to the generated files any more (also checked by a command above).
        assert!(files.dir.starts_with(temp.path()));
        drop(session);
        // The shell gets a hang-up; give it a moment to write what it writes on exit.
        std::thread::sleep(Duration::from_millis(300));
        let after = home_files(&home);
        for (path, content) in rc {
            assert_eq!(
                after.get(*path).map(Vec::as_slice),
                Some(content.as_bytes()),
                "{path} changed"
            );
        }
        let added: Vec<_> = after
            .keys()
            .filter(|path| !rc.iter().any(|(own, _)| own == path))
            .filter(|path| !shell_owned.iter().any(|prefix| path.starts_with(prefix)))
            .collect();
        assert!(added.is_empty(), "written into the home: {added:?}");
    }

    /// A command (bash and zsh syntax) that prints how many environment variables mention the
    /// integration: the zsh hand-over variable or the folder of the generated files.
    fn leak_check(files: &str) -> String {
        format!("echo leaks=$(env | grep -c -F -e PATINA_USER_ZDOTDIR -e {files})")
    }

    #[test]
    fn bash_keeps_the_users_aliases_functions_and_variables() {
        let Some(bash) = installed("bash") else {
            return;
        };
        let rc = [(
            ".bashrc",
            "PS1='PROMPT> '\nHISTFILE=/dev/null\nalias hi='echo user-alias-ok'\n\
             f() { echo user-func-ok; }\nexport USER_VAR=from-bashrc\n",
        )];
        // The folder of the generated files is below the temporary directory, named
        // `integration` (see `start_with`).
        let leaks = leak_check("/integration/");
        let checks = [
            ("hi", "user-alias-ok"),
            ("f", "user-func-ok"),
            ("echo var=$USER_VAR", "var=from-bashrc"),
            (leaks.as_str(), "leaks=0"),
        ];
        user_config_keeps_working(
            Kind::Bash,
            &bash,
            &rc,
            None,
            &checks,
            &[],
            "bash-user-config",
        );
    }

    #[test]
    fn zsh_keeps_the_users_startup_files() {
        let Some(zsh) = installed("zsh") else {
            return;
        };
        let rc = [
            (".zshenv", "unsetopt GLOBAL_RCS\nexport ZENV_OK=1\n"),
            (
                ".zshrc",
                "PROMPT='PROMPT> '\nHISTFILE=/dev/null\nalias hi='echo user-alias-ok'\n\
                 f() { echo user-func-ok; }\n",
            ),
        ];
        let leaks = leak_check("/integration/");
        let checks = [
            ("hi", "user-alias-ok"),
            ("f", "user-func-ok"),
            ("echo zenv=$ZENV_OK", "zenv=1"),
            // ZDOTDIR is given back: unset, as it was.
            ("print -r -- zdotdir=$ZDOTDIR", "zdotdir="),
            (leaks.as_str(), "leaks=0"),
        ];
        user_config_keeps_working(Kind::Zsh, &zsh, &rc, None, &checks, &[], "zsh-user-config");
    }

    #[test]
    fn zsh_keeps_a_zdotdir_the_users_zshenv_sets() {
        let Some(zsh) = installed("zsh") else {
            return;
        };
        // ~/.zshenv moves the configuration to ~/.config/zsh (a common setup).
        let rc = [
            (
                ".zshenv",
                "unsetopt GLOBAL_RCS\nexport ZDOTDIR=$HOME/.config/zsh\n",
            ),
            (
                ".config/zsh/.zshrc",
                "PROMPT='PROMPT> '\nHISTFILE=/dev/null\nalias hi='echo user-alias-ok'\n",
            ),
        ];
        let leaks = leak_check("/integration/");
        let checks = [
            ("hi", "user-alias-ok"),
            ("print -r -- zdotdir=$ZDOTDIR", "zdotdir={home}/.config/zsh"),
            (leaks.as_str(), "leaks=0"),
        ];
        user_config_keeps_working(
            Kind::Zsh,
            &zsh,
            &rc,
            None,
            &checks,
            &[],
            "zsh-zdotdir-zshenv",
        );
    }

    #[test]
    fn zsh_keeps_a_zdotdir_patina_was_started_with() {
        let Some(zsh) = installed("zsh") else {
            return;
        };
        // Patina itself runs with ZDOTDIR=~/.config/zsh; there is no ~/.zshenv.
        let rc = [
            (
                ".config/zsh/.zshenv",
                "unsetopt GLOBAL_RCS\nexport ZENV_OK=1\n",
            ),
            (
                ".config/zsh/.zshrc",
                "PROMPT='PROMPT> '\nHISTFILE=/dev/null\nalias hi='echo user-alias-ok'\n",
            ),
        ];
        let leaks = leak_check("/integration/");
        let checks = [
            ("hi", "user-alias-ok"),
            ("echo zenv=$ZENV_OK", "zenv=1"),
            ("print -r -- zdotdir=$ZDOTDIR", "zdotdir={home}/.config/zsh"),
            (leaks.as_str(), "leaks=0"),
        ];
        user_config_keeps_working(
            Kind::Zsh,
            &zsh,
            &rc,
            Some(".config/zsh"),
            &checks,
            &[],
            "zsh-zdotdir-env",
        );
    }

    #[test]
    fn fish_keeps_the_users_functions_and_conf_d() {
        let Some(fish) = installed("fish") else {
            return;
        };
        let rc = [
            (
                ".config/fish/config.fish",
                "function fish_prompt\n    printf 'PROMPT> '\nend\nset -g fish_greeting\n\
                 set -g fish_history ''\nfunction hi\n    echo user-func-ok\nend\n",
            ),
            (".config/fish/conf.d/user.fish", "set -gx CONFD_OK 1\n"),
        ];
        let checks = [
            ("hi", "user-func-ok"),
            ("echo confd=$CONFD_OK", "confd=1"),
            (
                "echo leaks=(env | grep -c -F -e PATINA_USER_ZDOTDIR -e /integration/)",
                "leaks=0",
            ),
        ];
        // fish keeps its universal variables and history below its own folders.
        user_config_keeps_working(
            Kind::Fish,
            &fish,
            &rc,
            None,
            &checks,
            &[
                ".config/fish/fish_variables",
                ".local/share/fish/",
                ".cache/fish/",
            ],
            "fish-user-config",
        );
    }

    #[test]
    fn only_plain_shells_get_the_integration_and_only_when_it_is_on() {
        assert!(wanted(true, true));
        assert!(!wanted(false, true), "switched off");
        assert!(
            !wanted(true, false),
            "ssh, tsh and other programs start as they are"
        );
        assert!(!wanted(false, false));
    }

    /// A session running `script` with `sh -c`.
    fn script_session(script: &str) -> Session {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let shell = Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), script.to_owned()],
        );
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        Session::new(
            1,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn the_shells_next_prompt_resets_the_modes_a_program_left_behind() {
        use alacritty_terminal::term::TermMode;
        // The shell's first prompt has bracketed paste on; then something switches on what an
        // ssh connection cut with `~.` leaves behind; then the shell's next prompt.
        let script = "printf '\\033[?2004h\\033]133;A\\007$ \\033]133;B\\007'; \
            printf '\\033[?1049h\\033[?1000h\\033[?1002h\\033[?1006h\\033[?1004h\\033[?25l\\033[?1h\\033=\\033[?2004l\\033[>1u'; \
            printf '\\033]133;A\\007$ \\033]133;B\\007prompt-two'; sleep 5";
        let session = script_session(script);
        wait_until(&session, "the second prompt", |s| {
            s.visible_text().contains("prompt-two")
        });
        let mode = *session.term.lock().mode();
        assert!(
            !mode.intersects(
                TermMode::ALT_SCREEN
                    | TermMode::MOUSE_MODE
                    | TermMode::SGR_MOUSE
                    | TermMode::FOCUS_IN_OUT
                    | TermMode::APP_CURSOR
                    | TermMode::APP_KEYPAD
                    | TermMode::KITTY_KEYBOARD_PROTOCOL
            ),
            "{mode:?}"
        );
        assert!(mode.contains(TermMode::SHOW_CURSOR), "{mode:?}");
        assert!(
            mode.contains(TermMode::BRACKETED_PASTE),
            "as the shell had it at its prompt: {mode:?}"
        );
        // The second prompt went to the main screen, behind the first one.
        assert!(session.visible_text().contains("$ prompt-two"));
    }

    #[test]
    fn a_prompt_mark_from_a_program_in_the_foreground_resets_nothing() {
        use alacritty_terminal::term::TermMode;
        // With job control the inner shell is the foreground group, not the session's shell:
        // its mark is what a remote shell sends through ssh.
        let script = "set -m; sh -c \"printf '\\033[?1000h\\033]133;A\\007$ \\033]133;B\\007inner-done'; sleep 3\"; sleep 5";
        let session = script_session(script);
        wait_until(&session, "the inner prompt", |s| {
            s.visible_text().contains("inner-done")
        });
        assert!(
            session.shell_in_front() == Some(false),
            "the inner shell is in front"
        );
        let mode = *session.term.lock().mode();
        assert!(mode.contains(TermMode::MOUSE_REPORT_CLICK), "{mode:?}");
    }

    #[test]
    fn a_burst_of_marks_through_a_real_pty_is_recorded_completely() {
        // 1500 commands printed as fast as the shell can, all marks in a few reads.
        let script = "i=0; while [ $i -lt 1500 ]; do printf '\\033]133;A\\007$ \\033]133;B\\007c\\r\\n\\033]133;C\\007o\\r\\n\\033]133;D;0\\007'; i=$((i+1)); done; echo burst-finished; read -r _";
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let shell = Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), script.to_owned()],
        );
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let session = Session::new(
            1,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        // The shell stays alive until the session goes: marks of a shell that has ended are
        // only recorded when the terminal happens to be free (nothing is left to show anyway).
        // The shell and the PTY reader take turns for every command: on a busy machine each
        // turn waits for a CPU, so the burst may take long, but it must not stall.
        let mut progress = (0, Instant::now());
        loop {
            let last = blocks::lock(session.blocks())
                .iter()
                .last()
                .map(|b| (b.id, b.state()));
            if session.visible_text().contains("burst-finished")
                && last == Some((1500, State::Finished))
            {
                break;
            }
            let id = last.map_or(0, |(id, _)| id);
            if id > progress.0 {
                progress = (id, Instant::now());
            }
            assert!(
                progress.1.elapsed() < Duration::from_secs(15),
                "the burst stalled at block {id}; screen:\n{}",
                session.visible_text()
            );
            std::thread::sleep(Duration::from_millis(30));
        }
        let mut guard = blocks::lock(session.blocks());
        // 3000 lines fit into the history: every block stays (they go with the scrollback).
        assert_eq!(guard.len(), 1500);
        assert_eq!(guard.iter().next().unwrap().id, 1);
        assert!(guard
            .iter()
            .all(|block| block.state() == State::Finished && block.exit == Some(0)));
        let term = session.term.lock();
        guard.sync(&term);
        for block in guard.iter() {
            let line = guard.grid_line(block.prompt_line) as i32;
            assert_eq!(
                term.grid()[alacritty_terminal::index::Line(line)]
                    [alacritty_terminal::index::Column(0)]
                .c,
                '$',
                "block {}",
                block.id
            );
        }
        assert_eq!(guard.iter().last().unwrap().id, 1500);
    }

    #[test]
    fn a_prompt_right_behind_a_large_output_is_not_held_back() {
        // More than one locked read (65535 bytes) of output, then a mark and a prompt with
        // nothing after it: the prompt must appear without any further input.
        let script = "i=0; while [ $i -lt 3000 ]; do printf '%080d\\r\\n' 0; i=$((i+1)); done; printf '\\033]133;A\\007PROMPT-AFTER-BURST \\033]133;B\\007'; sleep 20";
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let shell = Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), script.to_owned()],
        );
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let session = Session::new(
            1,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        wait_until(&session, "the prompt after the burst", |s| {
            s.visible_text().contains("PROMPT-AFTER-BURST")
                && blocks::lock(s.blocks())
                    .iter()
                    .any(|b| b.state() == State::Prompt)
        });
    }

    #[test]
    fn unsupported_or_unusable_shells_get_nothing() {
        assert_eq!(prepare(None), None);
        assert_eq!(prepare(Some("/bin/sh")), None);
        assert_eq!(prepare(Some("/usr/bin/nu")), None);
        // A relative program is not trusted either.
        assert_eq!(prepare(Some("bash")), None);
    }
}
