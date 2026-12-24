// SPDX-License-Identifier: GPL-3.0-or-later
//! Profiles: named ways to start a local shell (program and arguments, start
//! directory, colour scheme, environment variables).
//!
//! This module is pure data and logic: the model and its rules (names, the list
//! with its default), the small tokenizer for the argument field, the
//! `KEY=VALUE` text of the environment editor, and [`plan_spawn`], which turns a
//! profile into what a pane is started with. The file format lives in
//! `config.rs` (`[[profile]]` tables), the app starts the panes and the
//! settings page edits the list.
//!
//! Security: a profile never goes through a shell. The program, its arguments,
//! the variables and the directory are passed to the process directly; nothing
//! is interpolated or expanded (only a leading `~` of the start directory).
//! Environment variables that would change how the shell integration works or
//! load code into programs at start-up (`LD_*`, `BASH_ENV`, `PROMPT_COMMAND`, `HOME`,
//! `NODE_OPTIONS`, ...) are refused; `PATH` is not. The config file belongs to the
//! user, so this is a guard against mistakes, not a security boundary. Profiles are stored in plain text: no
//! secrets in `env`.

use std::path::{Path, PathBuf};

use crate::config::SchemeSetting;
use crate::i18n::{fill, tr, tr_in, Lang};
use crate::shellint;

/// The profile that always exists: the user's shell as Patina has always started it.
/// It is not stored in the config file and cannot be edited or deleted.
pub const BUILTIN_NAME: &str = "Default";
/// Longest profile name, in characters.
pub const MAX_NAME_CHARS: usize = 40;
/// Most profiles kept from the config file.
pub const MAX_PROFILES: usize = 64;
/// Most environment variables per profile.
pub const MAX_ENV_VARS: usize = 32;
/// Longest value of an environment variable, in characters.
pub const MAX_ENV_VALUE_CHARS: usize = 1024;
/// Most arguments per profile, and the longest one, in characters.
pub const MAX_ARGS: usize = 64;
pub const MAX_ARG_CHARS: usize = 1024;
/// Longest shell path or start directory, in characters.
pub const MAX_PATH_CHARS: usize = 4096;

/// One profile as stored in the config file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    /// Unique (case-insensitive), 1..=40 characters, no control or bidirectional characters.
    pub name: String,
    /// A program name (looked up in `PATH`) or an absolute path; empty: the user's shell.
    pub shell: String,
    pub args: Vec<String>,
    /// An absolute path or one starting with `~/`; empty: the directory the pane would
    /// start in anyway (that of the focused pane).
    pub cwd: String,
    /// `None`: follows the global scheme.
    pub scheme: Option<SchemeSetting>,
    /// `KEY`, `VALUE` pairs in file order; keys valid and not denied (see [`check_env`]).
    pub env: Vec<(String, String)>,
}

/// All profiles of the settings, and which one new tabs use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profiles {
    pub list: Vec<Profile>,
    /// Name of the default profile; empty (or a name that does not exist): the built-in one.
    pub default: String,
}

impl Profiles {
    pub fn get(&self, name: &str) -> Option<&Profile> {
        self.list.iter().find(|profile| profile.name == name)
    }

    /// The default profile; `None` means the built-in one.
    pub fn default_profile(&self) -> Option<&Profile> {
        if self.default.is_empty() {
            None
        } else {
            self.get(&self.default)
        }
    }

    /// Name of the profile new tabs use (the built-in name when there is no usable default).
    pub fn default_name(&self) -> &str {
        self.default_profile()
            .map_or(BUILTIN_NAME, |profile| profile.name.as_str())
    }

    /// Whether `name` is taken by a profile other than the one at `except` (or by the built-in one).
    pub fn name_taken(&self, name: &str, except: Option<usize>) -> bool {
        is_reserved(name)
            || self
                .list
                .iter()
                .enumerate()
                .any(|(index, profile)| Some(index) != except && same_name(&profile.name, name))
    }

    /// A free name starting with `base`: `base`, `base 2`, `base 3`, ...
    pub fn free_name(&self, base: &str) -> String {
        let base = sanitize_name(base).unwrap_or_else(|| "Profile".to_owned());
        let fits = |number: usize| -> String {
            let suffix = if number == 1 {
                String::new()
            } else {
                format!(" {number}")
            };
            let room = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
            let head: String = base.chars().take(room).collect();
            format!("{}{suffix}", head.trim_end())
        };
        (1..)
            .map(fits)
            .find(|name| !self.name_taken(name, None))
            .expect("a number is free")
    }

    /// Adds a new, empty profile; returns its index (`None`: the list is full).
    pub fn add_new(&mut self) -> Option<usize> {
        if self.list.len() >= MAX_PROFILES {
            return None;
        }
        let name = self.free_name(tr("New profile"));
        self.list.push(Profile {
            name,
            ..Profile::default()
        });
        Some(self.list.len() - 1)
    }

    /// Adds a copy of the profile at `index` under a free name; returns its index.
    pub fn duplicate(&mut self, index: usize) -> Option<usize> {
        if self.list.len() >= MAX_PROFILES {
            return None;
        }
        let mut copy = self.list.get(index)?.clone();
        copy.name = self.free_name(&format!("{} {}", copy.name, tr("copy")));
        self.list.insert(index + 1, copy);
        Some(index + 1)
    }

    /// Removes the profile at `index`. The default falls back to the built-in profile
    /// when it was the one removed.
    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.list.len() {
            return false;
        }
        let removed = self.list.remove(index);
        if self.default == removed.name {
            self.default.clear();
        }
        true
    }

    /// Renames the profile at `index` (the default follows it). `Err` says why not.
    pub fn rename(&mut self, index: usize, raw: &str) -> Result<(), NameProblem> {
        let name = check_name(raw)?;
        if self.name_taken(&name, Some(index)) {
            return Err(if is_reserved(&name) {
                NameProblem::Reserved
            } else {
                NameProblem::Taken
            });
        }
        let Some(profile) = self.list.get_mut(index) else {
            return Ok(());
        };
        if self.default == profile.name {
            self.default = name.clone();
        }
        profile.name = name;
        Ok(())
    }

    /// Makes the profile at `index` the default (`None`: the built-in one).
    pub fn set_default(&mut self, index: Option<usize>) {
        self.default = index
            .and_then(|index| self.list.get(index))
            .map(|profile| profile.name.clone())
            .unwrap_or_default();
    }

    /// Brings values from the UI into their limits (the file reader does the full check).
    pub fn limited(&mut self) {
        self.list.truncate(MAX_PROFILES);
    }
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// Why a name is not usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    /// The name of the built-in profile.
    Reserved,
    Taken,
}

impl NameProblem {
    pub fn message(self) -> &'static str {
        match self {
            NameProblem::Empty => tr("The name must not be empty."),
            NameProblem::Reserved => tr("This name is used by the built-in profile."),
            NameProblem::Taken => tr("Another profile already has this name."),
        }
    }
}

/// A name made harmless for one line: control and bidirectional formatting characters
/// removed, white space collapsed, at most [`MAX_NAME_CHARS`] characters. `None` if nothing is left.
pub fn sanitize_name(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NAME_CHARS)
}

/// The sanitised name, or why it cannot be used at all (uniqueness is checked against the list).
pub fn check_name(raw: &str) -> Result<String, NameProblem> {
    sanitize_name(raw).ok_or(NameProblem::Empty)
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The built-in profile's name in either language.
pub fn is_reserved(name: &str) -> bool {
    same_name(name, BUILTIN_NAME) || same_name(name, tr_in(Lang::De, BUILTIN_NAME))
}

/// The built-in profile's name as shown.
pub fn builtin_label() -> &'static str {
    tr(BUILTIN_NAME)
}

// ---------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------

/// The argument text could not be split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgsError {
    /// A quote is not closed.
    Unterminated,
    /// The text ends in a backslash.
    TrailingBackslash,
}

impl ArgsError {
    pub fn message(self) -> &'static str {
        match self {
            ArgsError::Unterminated => tr("A quotation mark is not closed."),
            ArgsError::TrailingBackslash => tr("The text must not end with a backslash."),
        }
    }
}

/// Splits the argument field into arguments. White space separates; `'…'` keeps
/// everything literally; `"…"` keeps everything but understands `\"` and `\\`; outside
/// quotes a backslash makes the next character literal. Nothing is expanded (no `$`,
/// `~`, globs, no commands).
pub fn split_args(text: &str) -> Result<Vec<String>, ArgsError> {
    let mut args = Vec::new();
    let mut current = String::new();
    // Whether an argument has started (so `''` gives an empty argument).
    let mut started = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => current.push(c),
                        None => return Err(ArgsError::Unterminated),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => current.push(c),
                            Some(c) => {
                                current.push('\\');
                                current.push(c);
                            }
                            None => return Err(ArgsError::Unterminated),
                        },
                        Some(c) => current.push(c),
                        None => return Err(ArgsError::Unterminated),
                    }
                }
            }
            '\\' => {
                started = true;
                current.push(chars.next().ok_or(ArgsError::TrailingBackslash)?);
            }
            c => {
                started = true;
                current.push(c);
            }
        }
    }
    if started {
        args.push(current);
    }
    Ok(args)
}

/// The argument field's text for a list of arguments: `split_args(&join_args(x)) == x`.
pub fn join_args(args: &[String]) -> String {
    let quoted = |arg: &String| -> String {
        let plain = !arg.is_empty()
            && !arg
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '\\'));
        if plain {
            arg.clone()
        } else if !arg.contains('\'') {
            format!("'{arg}'")
        } else {
            format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
        }
    };
    args.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// Whether an argument can be stored (no control characters, not too long).
pub fn arg_ok(arg: &str) -> bool {
    arg.chars().count() <= MAX_ARG_CHARS && !arg.chars().any(char::is_control)
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

/// A line number of the environment editor and what is wrong on that line.
pub type LineProblem = (usize, EnvProblem);

/// Why an environment entry is not usable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvProblem {
    /// No `=`.
    NoEquals,
    /// The name is not `[A-Za-z_][A-Za-z0-9_]*`.
    BadKey,
    /// Would break the shell integration or load code into programs.
    Denied,
    /// The value is too long.
    TooLong,
    /// The value contains a control character.
    BadValue,
}

impl EnvProblem {
    pub fn message(&self) -> &'static str {
        match self {
            EnvProblem::NoEquals => tr("must look like NAME=value"),
            EnvProblem::BadKey => {
                tr("the name may only use letters, digits and _ and must not start with a digit")
            }
            EnvProblem::Denied => tr("this variable is not allowed"),
            EnvProblem::TooLong => tr("the value is too long (at most 1024 characters)"),
            EnvProblem::BadValue => tr("the value contains a control character"),
        }
    }
}

/// Variables a profile may not set. This is a guard against mistakes, not a security boundary (the config
/// file is the user's own, and a shell started by the profile can set anything): the refused names are the
/// ones Patina's own start depends on (the shell integration, `HOME`, `SHELL`, the XDG folders) and the ones
/// that load code or libraries into a program when it starts, before the user's shell has a say (`LD_*`,
/// `GCONV_PATH`, `PYTHONSTARTUP`, `NODE_OPTIONS`, ...). `PATH` and `CDPATH` stay allowed: setting them per
/// profile is a normal use.
pub fn is_denied_key(key: &str) -> bool {
    const EXACT: [&str; 26] = [
        // Patina's shell integration and state.
        "TERM_PROGRAM",
        "TERM_PROGRAM_VERSION",
        "ZDOTDIR",
        "BASH_ENV",
        "ENV",
        "PROMPT_COMMAND",
        "SHELLOPTS",
        "BASHOPTS",
        "PS4",
        "PATINA_USER_ZDOTDIR",
        "PATINA_LOG",
        "XDG_RUNTIME_DIR",
        // Where programs look for their files: a profile has the "start directory", not a new home.
        "HOME",
        "SHELL",
        "XDG_CONFIG_HOME",
        "XDG_DATA_DIRS",
        "INPUTRC",
        // Load code or data into any program at start-up.
        "GCONV_PATH",
        "LOCPATH",
        "NLSPATH",
        "GLIBC_TUNABLES",
        "PYTHONSTARTUP",
        "PERL5OPT",
        "NODE_OPTIONS",
        "RUBYOPT",
        "JAVA_TOOL_OPTIONS",
    ];
    EXACT.contains(&key)
        || key.starts_with("LD_")
        || key.starts_with("BASH_FUNC_")
        || key.starts_with("PATINA_")
}

/// Checks one variable; `Ok` has the pair as it is stored.
pub fn check_env(key: &str, value: &str) -> Result<(String, String), EnvProblem> {
    let valid_key = key
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_key || key.len() > 128 {
        return Err(EnvProblem::BadKey);
    }
    if is_denied_key(key) {
        return Err(EnvProblem::Denied);
    }
    if value.chars().count() > MAX_ENV_VALUE_CHARS {
        return Err(EnvProblem::TooLong);
    }
    if value.chars().any(|c| c.is_control() && c != '\t') {
        return Err(EnvProblem::BadValue);
    }
    Ok((key.to_owned(), value.to_owned()))
}

/// One `KEY=VALUE` entry as the config file stores it.
pub fn parse_env_entry(entry: &str) -> Result<(String, String), EnvProblem> {
    let (key, value) = entry.split_once('=').ok_or(EnvProblem::NoEquals)?;
    check_env(key.trim(), value)
}

/// The entries of the environment editor (one `KEY=VALUE` per line, empty lines skipped).
/// Returns the usable pairs (a later line for the same name replaces an earlier one) and
/// the problems as (line number, problem). Over [`MAX_ENV_VARS`] variables: the rest is
/// left out and reported on the line where the limit was hit.
pub fn env_from_text(text: &str) -> (Vec<(String, String)>, Vec<LineProblem>) {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut problems = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        match parse_env_entry(line) {
            Ok((key, value)) => match pairs.iter().position(|(known, _)| *known == key) {
                Some(position) => pairs[position].1 = value,
                None if pairs.len() >= MAX_ENV_VARS => {
                    problems.push((index + 1, EnvProblem::TooLong))
                }
                None => pairs.push((key, value)),
            },
            Err(problem) => problems.push((index + 1, problem)),
        }
    }
    (pairs, problems)
}

/// The editor text for a list of pairs.
pub fn env_to_text(env: &[(String, String)]) -> String {
    env.iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Starting a pane
// ---------------------------------------------------------------------------

/// What the plan needs to know about the machine; tests use a fake.
pub trait Host {
    /// A regular file with an execute bit.
    fn is_executable_file(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// The first executable file `name` in the `PATH` folders.
    fn search_path(&self, name: &str) -> Option<PathBuf>;
    fn home(&self) -> Option<PathBuf>;
}

/// The real machine.
pub struct System;

impl Host for System {
    fn is_executable_file(&self, path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn search_path(&self, name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|candidate| self.is_executable_file(candidate))
    }

    fn home(&self) -> Option<PathBuf> {
        crate::envpath::home()
    }
}

/// What went wrong while turning a profile into a start; the pane starts anyway,
/// with the fallback named here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpawnProblem {
    /// The shell does not exist, is not executable or is a relative path: the user's shell starts.
    ShellUnusable,
    /// The arguments are ignored (no shell to give them to).
    ArgsIgnored,
    /// The start directory is not an existing directory: the usual one is used.
    CwdUnusable,
    /// A variable was left out (denied or invalid); only its name is kept.
    EnvLeftOut(String),
}

impl SpawnProblem {
    /// The hint for the user (names the profile, never a value).
    pub fn notice(&self, profile: &str) -> String {
        match self {
            SpawnProblem::ShellUnusable => fill(
                tr("Profile “{name}”: the shell was not found or cannot be run; your usual shell was started instead."),
                &[("name", profile)],
            ),
            SpawnProblem::ArgsIgnored => {
                fill(tr("Profile “{name}”: the arguments were ignored because no shell is available."), &[("name", profile)])
            }
            SpawnProblem::CwdUnusable => fill(
                tr("Profile “{name}”: the start directory does not exist; the usual directory was used instead."),
                &[("name", profile)],
            ),
            SpawnProblem::EnvLeftOut(key) => {
                fill(tr("Profile “{name}”: the variable {key} was left out."), &[("name", profile), ("key", key)])
            }
        }
    }

    /// A word for the log (no names, no values).
    pub fn kind(&self) -> &'static str {
        match self {
            SpawnProblem::ShellUnusable => "shell unusable",
            SpawnProblem::ArgsIgnored => "arguments ignored",
            SpawnProblem::CwdUnusable => "start directory unusable",
            SpawnProblem::EnvLeftOut(_) => "variable left out",
        }
    }
}

/// How a pane is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnPlan {
    /// Program and arguments; `None`: the user's shell as always (without arguments).
    pub program: Option<(String, Vec<String>)>,
    /// Environment on top of the pane's usual variables.
    pub env: Vec<(String, String)>,
    /// The start directory; `None`: the shell's own default (the home directory).
    pub cwd: Option<PathBuf>,
    /// The program is a bash, zsh or fish that gets the shell integration.
    pub integration: Option<shellint::Kind>,
    pub problems: Vec<SpawnProblem>,
}

/// What to start.
pub struct SpawnRequest<'a> {
    /// `None`: the built-in profile.
    pub profile: Option<&'a Profile>,
    /// The directory the pane would start in without a profile (that of the focused pane).
    pub inherited_cwd: Option<PathBuf>,
    /// Whether the profile's start directory counts (a new tab); a split keeps the
    /// directory of the pane it is split from.
    pub use_profile_cwd: bool,
    /// The shell integration setting.
    pub integration: bool,
    /// `$SHELL`, used when a profile has arguments but no shell.
    pub login_shell: Option<&'a str>,
}

/// `~` and `~/x` with the home folder; other relative forms are refused.
pub fn expand_home(path: &str, home: Option<&Path>) -> Option<PathBuf> {
    let expanded = match path {
        "~" => home?.to_owned(),
        _ => match path.strip_prefix("~/") {
            Some(rest) => home?.join(rest),
            None => PathBuf::from(path),
        },
    };
    expanded.is_absolute().then_some(expanded)
}

/// A file the user typed into a path field: white space at either end is dropped, `~/` is the
/// home folder, an empty or other relative path is refused (the working folder of a terminal
/// emulator means nothing to the user).
pub fn typed_path(typed: &str, home: Option<&Path>) -> Option<PathBuf> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    expand_home(typed, home)
}

/// The pure part of starting a pane with a profile. Never fails: whatever cannot be
/// used is replaced by what Patina does without a profile and reported in `problems`.
pub fn plan_spawn(request: &SpawnRequest<'_>, host: &dyn Host) -> SpawnPlan {
    let mut problems = Vec::new();
    let mut plan = SpawnPlan {
        program: None,
        env: Vec::new(),
        cwd: request.inherited_cwd.clone(),
        integration: None,
        problems: Vec::new(),
    };
    let Some(profile) = request.profile else {
        return plan;
    };

    let shell = profile.shell.trim();
    let program = if shell.is_empty() {
        // Arguments without a shell go to the user's shell.
        match (profile.args.is_empty(), request.login_shell) {
            (true, _) => None,
            (false, Some(login)) => Some(login.to_owned()),
            (false, None) => {
                problems.push(SpawnProblem::ArgsIgnored);
                None
            }
        }
    } else {
        match resolve_shell(shell, host) {
            Some(path) => Some(path),
            None => {
                problems.push(SpawnProblem::ShellUnusable);
                None
            }
        }
    };
    // The arguments belong to the shell that was asked for: they are dropped with it.
    if let Some(program) = program.filter(|_| !problems.contains(&SpawnProblem::ShellUnusable)) {
        if request.integration && profile.args.is_empty() && !shell.is_empty() {
            plan.integration = shellint::kind(&program);
        }
        plan.program = Some((program, profile.args.clone()));
    }

    if request.use_profile_cwd && !profile.cwd.trim().is_empty() {
        match expand_home(profile.cwd.trim(), host.home().as_deref()).filter(|dir| host.is_dir(dir))
        {
            Some(dir) => plan.cwd = Some(dir),
            None => problems.push(SpawnProblem::CwdUnusable),
        }
    }

    for (key, value) in &profile.env {
        match check_env(key, value) {
            Ok(pair) => plan.env.push(pair),
            Err(_) => problems.push(SpawnProblem::EnvLeftOut(key.clone())),
        }
    }
    plan.problems = problems;
    plan
}

/// Whether a shell setting names something that can be started (for the hint in the settings).
pub fn shell_usable(shell: &str, host: &dyn Host) -> bool {
    resolve_shell(shell, host).is_some()
}

/// Whether a start directory setting names an existing directory (for the hint in the settings).
pub fn cwd_usable(cwd: &str, host: &dyn Host) -> bool {
    expand_home(cwd, host.home().as_deref()).is_some_and(|dir| host.is_dir(&dir))
}

/// An existing executable: an absolute path as it is, a bare name through `PATH`.
fn resolve_shell(shell: &str, host: &dyn Host) -> Option<String> {
    if shell.chars().any(char::is_control) {
        return None;
    }
    let path = if shell.contains('/') {
        let path = PathBuf::from(shell);
        (path.is_absolute() && host.is_executable_file(&path)).then_some(path)?
    } else {
        host.search_path(shell)?
    };
    path.to_str().map(str::to_owned)
}

/// The profiles that were renamed between `old` and `new`, as `(old name, new name)`: the
/// list kept its length and a profile at the same place has another name that neither list
/// had before (so adding, deleting and moving profiles are not taken for renames). Open
/// panes follow a rename, so they keep their scheme and a split starts the same profile.
pub fn renames(old: &[Profile], new: &[Profile]) -> Vec<(String, String)> {
    if old.len() != new.len() {
        return Vec::new();
    }
    old.iter()
        .zip(new)
        .filter(|(before, after)| {
            before.name != after.name
                && new.iter().all(|profile| profile.name != before.name)
                && old.iter().all(|profile| profile.name != after.name)
        })
        .map(|(before, after)| (before.name.clone(), after.name.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn renames_are_told_apart_from_adding_deleting_and_moving() {
        let named = |names: &[&str]| -> Vec<Profile> {
            names
                .iter()
                .map(|name| Profile {
                    name: (*name).to_owned(),
                    ..Profile::default()
                })
                .collect()
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let before = named(&["Work", "Home", "Ops"]);
        assert!(renames(&before, &before).is_empty());
        assert_eq!(
            renames(&before, &named(&["Office", "Home", "Ops"])),
            vec![pair("Work", "Office")]
        );
        // Only the case changed: still a rename (names are compared exactly).
        assert_eq!(
            renames(&before, &named(&["work", "Home", "Ops"])),
            vec![pair("Work", "work")]
        );
        // Two at once (an edited config file).
        assert_eq!(
            renames(&before, &named(&["A", "Home", "B"])),
            vec![pair("Work", "A"), pair("Ops", "B")]
        );
        // Moved, added, deleted: no renames.
        assert!(renames(&before, &named(&["Home", "Work", "Ops"])).is_empty());
        assert!(renames(&before, &named(&["Work", "Home", "Ops", "New"])).is_empty());
        assert!(renames(&before, &named(&["Work", "Home"])).is_empty());
        // A name swapped with another existing one is a move, not a rename.
        assert!(renames(&before, &named(&["Ops", "Home", "Work"])).is_empty());
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn split_args_handles_quotes_escapes_and_empties() {
        assert_eq!(split_args(""), Ok(vec![]));
        assert_eq!(split_args("   \t "), Ok(vec![]));
        assert_eq!(split_args("-l -i"), Ok(args(&["-l", "-i"])));
        assert_eq!(split_args("  a   b  "), Ok(args(&["a", "b"])));
        assert_eq!(split_args("'a b' c"), Ok(args(&["a b", "c"])));
        assert_eq!(
            split_args(r#""a b" "c\"d" "e\\f""#),
            Ok(args(&["a b", "c\"d", "e\\f"]))
        );
        assert_eq!(
            split_args(r#""a\nb""#),
            Ok(args(&["a\\nb"])),
            "only \\\" and \\\\ are escapes inside double quotes"
        );
        assert_eq!(split_args(r"a\ b"), Ok(args(&["a b"])));
        assert_eq!(split_args("''"), Ok(args(&[""])));
        assert_eq!(
            split_args(r#"a'b c'"d e"f"#),
            Ok(args(&["ab cd ef"])),
            "quotes join with their neighbours"
        );
        assert_eq!(
            split_args("héllo 'wörld ✓'"),
            Ok(args(&["héllo", "wörld ✓"]))
        );
        // Nothing is expanded.
        assert_eq!(
            split_args("$HOME ~ * `id` $(id)"),
            Ok(args(&["$HOME", "~", "*", "`id`", "$(id)"]))
        );
        assert_eq!(split_args("'abc"), Err(ArgsError::Unterminated));
        assert_eq!(split_args("\"abc"), Err(ArgsError::Unterminated));
        assert_eq!(split_args("\"abc\\"), Err(ArgsError::Unterminated));
        assert_eq!(split_args("abc\\"), Err(ArgsError::TrailingBackslash));
    }

    #[test]
    fn join_args_round_trips() {
        let samples = [
            args(&[]),
            args(&["-l"]),
            args(&["a b", "c"]),
            args(&[""]),
            args(&["", ""]),
            args(&["it's"]),
            args(&["say \"hi\""]),
            args(&["back\\slash", "'", "\"", "\\"]),
            args(&["mixed 'single' and \"double\" \\ all"]),
            args(&["ünï cödé ✓", "日本語 テキスト"]),
            args(&["tab\there"]),
            args(&["$HOME", "~", "*"]),
        ];
        for sample in samples {
            let text = join_args(&sample);
            assert_eq!(split_args(&text), Ok(sample.clone()), "text: {text}");
        }
        assert_eq!(join_args(&args(&["-l", "a b"])), "-l 'a b'");
    }

    #[test]
    fn names_are_cleaned_and_limited() {
        assert_eq!(sanitize_name("  Work   shell "), Some("Work shell".into()));
        assert_eq!(sanitize_name("a\u{1b}[31mb\n"), Some("a[31mb".into()));
        assert_eq!(
            sanitize_name("evil\u{202e}name\u{200b}"),
            Some("evilname".into())
        );
        assert_eq!(sanitize_name(""), None);
        assert_eq!(sanitize_name(" \u{1b}\t "), None);
        let long = "x".repeat(100);
        assert_eq!(
            sanitize_name(&long).unwrap().chars().count(),
            MAX_NAME_CHARS
        );
        assert_eq!(check_name(" "), Err(NameProblem::Empty));
    }

    #[test]
    fn names_are_unique_and_the_builtin_one_is_reserved() {
        let mut profiles = Profiles::default();
        let a = profiles.add_new().unwrap();
        assert_eq!(profiles.list[a].name, "New profile");
        let b = profiles.add_new().unwrap();
        assert_eq!(profiles.list[b].name, "New profile 2");
        assert_eq!(
            profiles.rename(b, "NEW PROFILE"),
            Err(NameProblem::Taken),
            "case-insensitive"
        );
        assert_eq!(profiles.rename(b, "default"), Err(NameProblem::Reserved));
        assert_eq!(
            profiles.rename(b, "standard"),
            Err(NameProblem::Reserved),
            "the German name too"
        );
        assert_eq!(profiles.rename(b, "  "), Err(NameProblem::Empty));
        assert_eq!(profiles.rename(b, "Work"), Ok(()));
        // Keeping the own name (even in another case) is fine.
        assert_eq!(profiles.rename(b, "WORK"), Ok(()));
        assert_eq!(profiles.list[b].name, "WORK");
        let copy = profiles.duplicate(b).unwrap();
        assert_eq!(profiles.list[copy].name, "WORK copy");
        let copy2 = profiles.duplicate(b).unwrap();
        assert_eq!(profiles.list[copy2].name, "WORK copy 2");
        let names: HashSet<_> = profiles
            .list
            .iter()
            .map(|profile| profile.name.to_lowercase())
            .collect();
        assert_eq!(names.len(), profiles.list.len());
    }

    #[test]
    fn the_default_follows_renames_and_falls_back_when_deleted() {
        let mut profiles = Profiles::default();
        assert_eq!(profiles.default_name(), BUILTIN_NAME);
        profiles.add_new();
        profiles.add_new();
        profiles.set_default(Some(1));
        assert_eq!(profiles.default, "New profile 2");
        assert_eq!(profiles.default_profile().unwrap().name, "New profile 2");
        profiles.rename(1, "Work").unwrap();
        assert_eq!(profiles.default, "Work", "renaming keeps the default");
        // Deleting another profile does not touch it.
        assert!(profiles.remove(0));
        assert_eq!(profiles.default_name(), "Work");
        // Deleting the default falls back to the built-in profile.
        assert!(profiles.remove(0));
        assert_eq!(profiles.default, "");
        assert_eq!(profiles.default_name(), BUILTIN_NAME);
        assert!(profiles.default_profile().is_none());
        assert!(!profiles.remove(5));
        // A default that names nothing counts as the built-in one.
        profiles.default = "Gone".into();
        assert_eq!(profiles.default_name(), BUILTIN_NAME);
        profiles.set_default(None);
        assert_eq!(profiles.default, "");
    }

    #[test]
    fn the_list_has_a_limit() {
        let mut profiles = Profiles::default();
        for _ in 0..MAX_PROFILES {
            assert!(profiles.add_new().is_some());
        }
        assert!(profiles.add_new().is_none());
        assert!(profiles.duplicate(0).is_none());
    }

    #[test]
    fn env_entries_are_checked() {
        assert_eq!(parse_env_entry("FOO=bar"), Ok(("FOO".into(), "bar".into())));
        assert_eq!(
            parse_env_entry(" _a1 = b c "),
            Ok(("_a1".into(), " b c ".into())),
            "the name is trimmed, the value is not"
        );
        assert_eq!(parse_env_entry("FOO="), Ok(("FOO".into(), String::new())));
        assert_eq!(parse_env_entry("FOO=a=b"), Ok(("FOO".into(), "a=b".into())));
        assert_eq!(parse_env_entry("FOO"), Err(EnvProblem::NoEquals));
        assert_eq!(parse_env_entry("1FOO=x"), Err(EnvProblem::BadKey));
        assert_eq!(parse_env_entry("A-B=x"), Err(EnvProblem::BadKey));
        assert_eq!(parse_env_entry("=x"), Err(EnvProblem::BadKey));
        assert_eq!(parse_env_entry("ÄB=x"), Err(EnvProblem::BadKey));
        assert_eq!(parse_env_entry("FOO=a\0b"), Err(EnvProblem::BadValue));
        assert_eq!(parse_env_entry("FOO=a\u{1b}b"), Err(EnvProblem::BadValue));
        assert_eq!(
            parse_env_entry(&format!("FOO={}", "x".repeat(1025))),
            Err(EnvProblem::TooLong)
        );
        assert!(parse_env_entry(&format!("FOO={}", "x".repeat(1024))).is_ok());
        for denied in [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "LD_AUDIT",
            "BASH_ENV",
            "ENV",
            "PROMPT_COMMAND",
            "ZDOTDIR",
            "TERM_PROGRAM",
            "TERM_PROGRAM_VERSION",
            "SHELLOPTS",
            "PATINA_X",
            "BASH_FUNC_x",
        ] {
            assert_eq!(
                parse_env_entry(&format!("{denied}=x")),
                Err(EnvProblem::Denied),
                "{denied}"
            );
        }
        for denied in [
            "HOME",
            "SHELL",
            "XDG_CONFIG_HOME",
            "XDG_DATA_DIRS",
            "INPUTRC",
            "GCONV_PATH",
            "LOCPATH",
            "NLSPATH",
            "GLIBC_TUNABLES",
            "PYTHONSTARTUP",
            "PERL5OPT",
            "NODE_OPTIONS",
            "RUBYOPT",
            "JAVA_TOOL_OPTIONS",
        ] {
            assert_eq!(
                parse_env_entry(&format!("{denied}=x")),
                Err(EnvProblem::Denied),
                "{denied}"
            );
        }
        // PATH and the usual per-profile settings stay possible.
        for fine in [
            "PATH",
            "CDPATH",
            "EDITOR",
            "TERM",
            "LANG",
            "HTTP_PROXY",
            "XDG_CACHE_HOME",
            "PYTHONPATH",
            "GOPATH",
        ] {
            assert!(parse_env_entry(&format!("{fine}=x")).is_ok(), "{fine}");
        }
    }

    #[test]
    fn env_text_round_trips_and_reports_lines() {
        let text = "FOO=bar\n\nBAZ=a b\nFOO=again\nbad line\nLD_PRELOAD=x\n1X=y";
        let (pairs, problems) = env_from_text(text);
        assert_eq!(
            pairs,
            [
                ("FOO".to_owned(), "again".to_owned()),
                ("BAZ".to_owned(), "a b".to_owned())
            ]
        );
        assert_eq!(
            problems,
            [
                (5, EnvProblem::NoEquals),
                (6, EnvProblem::Denied),
                (7, EnvProblem::BadKey)
            ]
        );
        assert_eq!(env_to_text(&pairs), "FOO=again\nBAZ=a b");
        assert_eq!(env_from_text(&env_to_text(&pairs)), (pairs, vec![]));
        assert_eq!(env_from_text(""), (vec![], vec![]));
        // The limit.
        let many: String = (0..40).map(|n| format!("V{n}=x\n")).collect();
        let (pairs, problems) = env_from_text(&many);
        assert_eq!(pairs.len(), MAX_ENV_VARS);
        assert_eq!(problems.len(), 8);
        assert_eq!(problems[0], (33, EnvProblem::TooLong));
        // Windows line ends do not become part of the value.
        assert_eq!(
            env_from_text("A=b\r\nC=d\r\n").0,
            [
                ("A".to_owned(), "b".to_owned()),
                ("C".to_owned(), "d".to_owned())
            ]
        );
    }

    /// A machine with a few files.
    struct Fake {
        executables: Vec<&'static str>,
        dirs: Vec<&'static str>,
        path: Vec<(&'static str, &'static str)>,
        home: Option<&'static str>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                executables: vec!["/usr/bin/zsh", "/bin/bash", "/opt/tool/mysh"],
                dirs: vec!["/srv/work", "/home/me", "/home/me/code"],
                path: vec![("fish", "/usr/bin/fish"), ("bash", "/bin/bash")],
                home: Some("/home/me"),
            }
        }
    }

    impl Host for Fake {
        fn is_executable_file(&self, path: &Path) -> bool {
            self.executables
                .iter()
                .any(|known| Path::new(known) == path)
        }
        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.iter().any(|known| Path::new(known) == path)
        }
        fn search_path(&self, name: &str) -> Option<PathBuf> {
            self.path
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, path)| PathBuf::from(path))
        }
        fn home(&self) -> Option<PathBuf> {
            self.home.map(PathBuf::from)
        }
    }

    fn profile(shell: &str, args: &[&str], cwd: &str, env: &[(&str, &str)]) -> Profile {
        Profile {
            name: "P".into(),
            shell: shell.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            cwd: cwd.into(),
            scheme: None,
            env: env
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    fn plan(
        profile: Option<&Profile>,
        inherited: Option<&str>,
        use_cwd: bool,
        integration: bool,
        login: Option<&str>,
    ) -> SpawnPlan {
        plan_spawn(
            &SpawnRequest {
                profile,
                inherited_cwd: inherited.map(PathBuf::from),
                use_profile_cwd: use_cwd,
                integration,
                login_shell: login,
            },
            &Fake::new(),
        )
    }

    #[test]
    fn the_builtin_profile_changes_nothing() {
        let got = plan(None, Some("/home/me/code"), true, true, Some("/bin/bash"));
        assert_eq!(
            got,
            SpawnPlan {
                program: None,
                env: vec![],
                cwd: Some("/home/me/code".into()),
                integration: None,
                problems: vec![]
            }
        );
        // An empty profile is the same.
        let empty = Profile {
            name: "E".into(),
            ..Profile::default()
        };
        assert_eq!(
            plan(Some(&empty), Some("/x"), true, true, Some("/bin/bash")),
            plan(None, Some("/x"), true, true, Some("/bin/bash"))
        );
    }

    #[test]
    fn a_shell_by_path_or_by_name_is_resolved_without_a_shell() {
        let by_path = profile("/usr/bin/zsh", &[], "", &[]);
        let got = plan(Some(&by_path), None, true, true, None);
        assert_eq!(got.program, Some(("/usr/bin/zsh".to_owned(), vec![])));
        assert_eq!(got.integration, Some(shellint::Kind::Zsh));
        assert!(got.problems.is_empty());
        // By name: the full path from PATH is used (and decides the integration).
        let by_name = profile("fish", &[], "", &[]);
        let got = plan(Some(&by_name), None, true, true, None);
        assert_eq!(got.program, Some(("/usr/bin/fish".to_owned(), vec![])));
        assert_eq!(got.integration, Some(shellint::Kind::Fish));
        // Integration off, or a shell without one.
        assert_eq!(
            plan(Some(&by_name), None, true, false, None).integration,
            None
        );
        let other = profile("/opt/tool/mysh", &[], "", &[]);
        let got = plan(Some(&other), None, true, true, None);
        assert_eq!(got.program, Some(("/opt/tool/mysh".to_owned(), vec![])));
        assert_eq!(got.integration, None);
    }

    #[test]
    fn arguments_are_passed_as_they_are_and_switch_the_integration_off() {
        let with_args = profile(
            "/bin/bash",
            &["-l", "--noprofile", "a b; rm -rf /", "$HOME"],
            "",
            &[],
        );
        let got = plan(Some(&with_args), None, true, true, None);
        assert_eq!(
            got.program,
            Some((
                "/bin/bash".to_owned(),
                args(&["-l", "--noprofile", "a b; rm -rf /", "$HOME"])
            ))
        );
        assert_eq!(
            got.integration, None,
            "a profile with arguments is started as asked"
        );
        // Arguments without a shell go to the user's shell.
        let only_args = profile("", &["-l"], "", &[]);
        let got = plan(Some(&only_args), None, true, true, Some("/bin/bash"));
        assert_eq!(got.program, Some(("/bin/bash".to_owned(), args(&["-l"]))));
        assert_eq!(got.integration, None);
        let got = plan(Some(&only_args), None, true, true, None);
        assert_eq!(got.program, None);
        assert_eq!(got.problems, [SpawnProblem::ArgsIgnored]);
    }

    #[test]
    fn an_unusable_shell_falls_back_to_the_default_shell() {
        for shell in [
            "/nope/zsh",
            "relative/zsh",
            "./bash",
            "nosuchshell",
            "/usr/bin",
            "/bin/ba\nsh",
        ] {
            let broken = profile(shell, &["-l"], "", &[("A", "1")]);
            let got = plan(
                Some(&broken),
                Some("/srv/work"),
                true,
                true,
                Some("/bin/bash"),
            );
            assert_eq!(got.program, None, "{shell:?}");
            assert_eq!(got.integration, None);
            assert_eq!(got.problems, [SpawnProblem::ShellUnusable], "{shell:?}");
            // The rest of the profile still applies.
            assert_eq!(got.env, [("A".to_owned(), "1".to_owned())]);
            assert_eq!(got.cwd, Some("/srv/work".into()));
        }
    }

    #[test]
    fn the_start_directory_counts_for_new_tabs_only_and_falls_back() {
        let p = profile("", &[], "/srv/work", &[]);
        assert_eq!(
            plan(Some(&p), Some("/home/me"), true, true, None).cwd,
            Some("/srv/work".into())
        );
        assert_eq!(
            plan(Some(&p), Some("/home/me"), false, true, None).cwd,
            Some("/home/me".into()),
            "a split keeps the directory"
        );
        let home = profile("", &[], "~/code", &[]);
        assert_eq!(
            plan(Some(&home), None, true, true, None).cwd,
            Some("/home/me/code".into())
        );
        let tilde = profile("", &[], "~", &[]);
        assert_eq!(
            plan(Some(&tilde), None, true, true, None).cwd,
            Some("/home/me".into())
        );
        for bad in ["/does/not/exist", "relative/dir", "~/missing", "~other/x"] {
            let p = profile("", &[], bad, &[]);
            let got = plan(Some(&p), Some("/home/me"), true, true, None);
            assert_eq!(got.cwd, Some("/home/me".into()), "{bad}");
            assert_eq!(got.problems, [SpawnProblem::CwdUnusable], "{bad}");
        }
        // Nothing to go on.
        let mut fake = Fake::new();
        fake.home = None;
        let p = profile("", &[], "~/code", &[]);
        let got = plan_spawn(
            &SpawnRequest {
                profile: Some(&p),
                inherited_cwd: None,
                use_profile_cwd: true,
                integration: true,
                login_shell: None,
            },
            &fake,
        );
        assert_eq!(got.cwd, None);
        assert_eq!(got.problems, [SpawnProblem::CwdUnusable]);
    }

    #[test]
    fn the_environment_is_filtered_at_spawn_time_too() {
        // A hand-built profile (not read through the config) cannot smuggle a denied variable in.
        let p = profile(
            "",
            &[],
            "",
            &[
                ("FOO", "bar"),
                ("LD_PRELOAD", "/evil.so"),
                ("ZDOTDIR", "/x"),
                ("BAD KEY", "x"),
                ("OK", "1"),
            ],
        );
        let got = plan(Some(&p), None, true, true, None);
        assert_eq!(
            got.env,
            [
                ("FOO".to_owned(), "bar".to_owned()),
                ("OK".to_owned(), "1".to_owned())
            ]
        );
        assert_eq!(
            got.problems,
            [
                SpawnProblem::EnvLeftOut("LD_PRELOAD".into()),
                SpawnProblem::EnvLeftOut("ZDOTDIR".into()),
                SpawnProblem::EnvLeftOut("BAD KEY".into())
            ]
        );
    }

    #[test]
    fn notices_name_the_profile_but_never_a_value() {
        let notice = SpawnProblem::EnvLeftOut("LD_PRELOAD".into()).notice("Work");
        assert!(
            notice.contains("Work") && notice.contains("LD_PRELOAD"),
            "{notice}"
        );
        for problem in [
            SpawnProblem::ShellUnusable,
            SpawnProblem::ArgsIgnored,
            SpawnProblem::CwdUnusable,
        ] {
            assert!(problem.notice("Work").contains("Work"));
            assert!(!problem.kind().contains("Work"));
        }
    }

    #[test]
    fn expand_home_only_knows_a_leading_tilde() {
        let home = Path::new("/home/me");
        assert_eq!(expand_home("~", Some(home)), Some("/home/me".into()));
        assert_eq!(
            expand_home("~/a/b", Some(home)),
            Some("/home/me/a/b".into())
        );
        assert_eq!(expand_home("/abs", Some(home)), Some("/abs".into()));
        assert_eq!(expand_home("rel", Some(home)), None);
        assert_eq!(expand_home("~x", Some(home)), None);
        assert_eq!(expand_home("~/a", None), None);
    }

    #[test]
    fn a_typed_path_is_trimmed_and_must_not_be_empty_or_relative() {
        let home = Path::new("/home/a");
        assert_eq!(
            typed_path(" ~/p/x.patina-plugin ", Some(home)),
            Some(PathBuf::from("/home/a/p/x.patina-plugin"))
        );
        assert_eq!(typed_path("~/x", None), None);
        assert_eq!(typed_path("  ", Some(home)), None);
        assert_eq!(typed_path("rel/x", Some(home)), None);
        assert_eq!(typed_path("/abs", None), Some(PathBuf::from("/abs")));
    }
}
