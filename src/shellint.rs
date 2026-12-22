// SPDX-License-Identifier: GPL-3.0-or-later
//! Shell integration: the scripts that make bash, zsh and fish report prompts and
//! commands (OSC 133, see `osc133.rs`), and how a pane's shell is started with them.
//!
//! The scripts are part of the program (`include_str!`). When a pane starts a
//! plain local shell they are written to a per-user directory
//! (`$XDG_RUNTIME_DIR/patina/shell-integration/`, else
//! `$XDG_STATE_HOME/patina/shell-integration/`; directories 0700, files 0600), so
//! no packaging change is needed. Nothing else is installed and nothing in the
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
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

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

    /// Writes the files (directories 0700, files 0600), leaving those that are up to date alone.
    pub fn install(&self) -> io::Result<()> {
        make_dir(&self.dir)?;
        make_dir(&self.zsh_dir())?;
        for (path, content) in self.contents() {
            write_file(&path, &content)?;
        }
        Ok(())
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

/// Where the generated files go: the runtime directory, or the state directory without one.
pub fn default_dir(
    runtime: Option<&str>,
    state: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    let absolute = |value: Option<&str>| {
        value
            .filter(|v| Path::new(v).is_absolute())
            .map(PathBuf::from)
    };
    let base = absolute(runtime)
        .or_else(|| absolute(state))
        .or_else(|| absolute(home).map(|home| home.join(".local").join("state")))?;
    Some(base.join("patina").join("shell-integration"))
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
    let dir = default_dir(
        env("XDG_RUNTIME_DIR").as_deref(),
        env("XDG_STATE_HOME").as_deref(),
        env("HOME").as_deref(),
    )?;
    let files = Files::in_dir(&dir)?;
    if let Err(err) = files.install() {
        eprintln!("Shell integration not available: {err}");
        log::warn!(
            "shell integration files could not be written: {:?}",
            err.kind()
        );
        return None;
    }
    Some(plan(kind, program, &files, env("ZDOTDIR").as_deref()))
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

fn make_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Writes a file (mode 0600) through a temporary file in the same directory, unless it is already right.
fn write_file(path: &Path, content: &str) -> io::Result<()> {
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
    file.write_all(content.as_bytes())?;
    drop(file);
    fs::rename(&temp, path).inspect_err(|_| {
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
        let dir = |r, s, h| default_dir(r, s, h).map(|p| p.display().to_string());
        assert_eq!(
            dir(Some("/run/user/1"), Some("/s"), Some("/h")).as_deref(),
            Some("/run/user/1/patina/shell-integration")
        );
        assert_eq!(
            dir(None, Some("/s"), Some("/h")).as_deref(),
            Some("/s/patina/shell-integration")
        );
        assert_eq!(
            dir(None, None, Some("/h")).as_deref(),
            Some("/h/.local/state/patina/shell-integration")
        );
        // Relative or missing values are not used.
        assert_eq!(
            dir(Some("run"), None, Some("/h")).as_deref(),
            Some("/h/.local/state/patina/shell-integration")
        );
        assert_eq!(dir(None, None, None), None);
        assert_eq!(dir(Some("rel"), Some("rel"), Some("rel")), None);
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
            assert!(
                script.contains("__patina_integrated"),
                "{name}: not idempotent"
            );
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
        let base =
            std::env::temp_dir().join(format!("patina-shellint-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dir = base.join("patina").join("shell-integration");
        let f = Files::in_dir(&dir).unwrap();
        f.install().unwrap();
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
        f.install().unwrap();
        assert_eq!(
            fs::metadata(f.bash_script()).unwrap().modified().unwrap(),
            stamp
        );
        fs::write(f.bash_script(), "tampered").unwrap();
        f.install().unwrap();
        assert_eq!(fs::read_to_string(f.bash_script()).unwrap(), BASH_SCRIPT);
        // No temporary files are left behind.
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&base);
    }

    // --- End to end: real shells in a pseudo terminal, with the generated files ---

    use crate::blocks::{self, State};
    use crate::session::{GridSize, Session, TermOptions};
    use alacritty_terminal::tty::Shell;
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
        let base = std::env::temp_dir().join(format!("patina-e2e-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let home = base.join("home");
        fs::create_dir_all(&home).unwrap();
        for (path, content) in rc {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        let files = Files::in_dir(&base.join("integration")).unwrap();
        files.install().unwrap();
        let plan = plan(kind, program, &files, None);
        let mut env = plan.env.clone();
        let home_text = home.to_str().unwrap().to_owned();
        env.push(("HOME".to_owned(), home_text.clone()));
        env.push(("XDG_CONFIG_HOME".to_owned(), format!("{home_text}/.config")));
        env.push((
            "XDG_DATA_HOME".to_owned(),
            format!("{home_text}/.local/share"),
        ));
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
        let _ = fs::remove_dir_all(&base);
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

    #[test]
    fn zsh_reports_commands_through_the_generated_zdotdir() {
        let Some(zsh) = installed("zsh") else {
            return;
        };
        let rc = [(".zshrc", "PROMPT='PROMPT> '\nHISTFILE=/dev/null\n")];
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

    #[test]
    fn a_burst_of_marks_through_a_real_pty_is_recorded_completely() {
        // 1500 commands printed as fast as the shell can, all marks in a few reads.
        let script = "i=0; while [ $i -lt 1500 ]; do printf '\\033]133;A\\007$ \\033]133;B\\007c\\r\\n\\033]133;C\\007o\\r\\n\\033]133;D;0\\007'; i=$((i+1)); done; echo burst-finished; sleep 5";
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let shell = Shell::new(
            "/bin/sh".to_owned(),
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
        let started = Instant::now();
        // The shell stays alive a little longer: marks of a shell that has ended are only
        // recorded when the terminal happens to be free (nothing is left to show anyway).
        wait_until(&session, "the end of the burst", |s| {
            s.visible_text().contains("burst-finished")
                && blocks::lock(s.blocks())
                    .iter()
                    .last()
                    .is_some_and(|b| b.id == 1500 && b.state() == State::Finished)
        });
        let _ = started;
        let mut guard = blocks::lock(session.blocks());
        assert_eq!(guard.len(), blocks::MAX_BLOCKS, "the newest 1000 of 1500");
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
            "/bin/sh".to_owned(),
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
