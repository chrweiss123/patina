// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina secret get NAME` and `patina run --env VAR=secret:NAME ... -- program args...`.
//!
//! Both ask the running Patina over its secrets socket and never start a window, never read
//! the vault file and never write a value anywhere but to standard output (`secret get`) or
//! into the environment of the one program they start (`run`). `run` fetches every value
//! first and starts nothing if one is missing or denied; the program is started directly
//! (`exec`, argv only, no shell), with the current environment plus exactly the variables
//! asked for.
//!
//! Exit codes (also in docs/secrets.md): see [`exit`].

use std::ffi::{OsStr, OsString};
use std::io::{IsTerminal, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

use zeroize::Zeroizing;

use super::proto::{Denied, ProtoError, Received, MAX_NAMES};
use super::sock::{self, ConnectError, CLIENT_WAIT};
use crate::modules::secrets::sources::SecretRef;

/// The exit codes of `patina secret get` and of `patina run` before the program starts.
pub mod exit {
    pub const OK: i32 = 0;
    /// Denied: by the user, by the level "blocked", for want of a touch, or busy.
    pub const DENIED: i32 = 1;
    /// No secret of this name.
    pub const NOT_FOUND: i32 = 2;
    /// The vault stayed locked, or nobody answered in time.
    pub const LOCKED: i32 = 3;
    /// No running Patina to ask (or its socket is not safe to use).
    pub const NO_PATINA: i32 = 4;
    /// Anything else: the answer was not understood, a value cannot be used, output failed.
    pub const FAILED: i32 = 5;
    /// The program could not be started: not executable (as in shells).
    pub const NOT_EXECUTABLE: i32 = 126;
    /// The program was not found (as in shells).
    pub const NOT_STARTED: i32 = 127;
    /// Wrong use of the command line.
    pub const USAGE: i32 = 64;
}

pub const USAGE: &str = "Usage: patina secret get NAME\n\
\x20      patina run --env VAR=secret:NAME [--env VAR=secret:NAME ...] -- PROGRAM [ARGS...]\n\
\n\
\x20 secret get NAME   print the value of the secret NAME (to a pipe or a file, not to a terminal)\n\
\x20 run               start PROGRAM with the secrets in its environment (no shell)\n\
\n\
NAME is a secret of the vault, or an entry of a password manager unlocked on the\n\
Secrets page: keyring:LABEL, kdbx:FILE/GROUP/TITLE, bw:NAME (quote names with blanks).\n\
\n\
The running Patina answers, after your approval if the secret's level asks for it.\n\
Exit codes: 0 ok, 1 denied, 2 not found, 3 locked or no answer in time,\n\
4 no running Patina, 5 failed, 64 wrong use; run: 126/127 if PROGRAM cannot be started.\n";

/// Longest variable name.
const MAX_VAR: usize = 128;
/// Most `--env` options.
const MAX_VARS: usize = 64;

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    Help,
    Get(SecretRef),
    Run {
        /// `VAR` and the secret it gets.
        env: Vec<(String, SecretRef)>,
        program: OsString,
        args: Vec<OsString>,
    },
}

/// `Some(exit code)` if the arguments are `secret ...` or `run ...` (nothing else of Patina
/// runs then); `None` for every other command line.
pub fn run_from_args(args: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let args: Vec<OsString> = args.into_iter().collect();
    let first = args.first()?.to_str()?;
    if first != "secret" && first != "run" {
        return None;
    }
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("patina: {message}\n{USAGE}");
            return Some(exit::USAGE);
        }
    };
    let client = Client {
        runtime: std::env::var_os("XDG_RUNTIME_DIR"),
        uid: crate::shellint::effective_uid(),
        stdout_is_terminal: std::io::stdout().is_terminal(),
    };
    let mut stderr = std::io::stderr().lock();
    Some(match cli {
        Cli::Help => {
            print!("{USAGE}");
            exit::OK
        }
        // Straight to the descriptor: the buffer of `std::io::stdout` would keep a copy.
        Cli::Get(name) => client.get(&name, &mut RawStdout, &mut stderr),
        Cli::Run { env, program, args } => client.run(&env, &program, &args, &mut stderr, exec),
    })
}

/// The command line (with `secret` or `run` first), strictly.
pub fn parse(args: &[OsString]) -> Result<Cli, String> {
    let text = |arg: &OsString| arg.to_str().map(str::to_owned);
    match args.first().and_then(text).as_deref() {
        Some("secret") => match args.get(1).and_then(text).as_deref() {
            Some("--help" | "-h") if args.len() == 2 => Ok(Cli::Help),
            Some("get") => match &args[2..] {
                [name] => {
                    let name = name.to_str().ok_or("the name is not valid text")?;
                    SecretRef::new(name)
                        .map(Cli::Get)
                        .map_err(|_| "not a valid secret name".to_owned())
                }
                _ => Err("secret get takes exactly one name".to_owned()),
            },
            _ => Err("unknown secret command".to_owned()),
        },
        Some("run") => parse_run(&args[1..]),
        _ => Err("unknown command".to_owned()),
    }
}

fn parse_run(args: &[OsString]) -> Result<Cli, String> {
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        return Ok(Cli::Help);
    }
    let mut env: Vec<(String, SecretRef)> = Vec::new();
    let mut rest = args.iter();
    loop {
        match rest.next().map(|arg| arg.to_str()) {
            Some(Some("--env")) => {
                let spec = rest
                    .next()
                    .ok_or("--env needs VAR=secret:NAME")?
                    .to_str()
                    .ok_or("--env needs VAR=secret:NAME as text")?;
                let (var, name) = parse_env(spec)?;
                if env.iter().any(|(known, _)| *known == var) {
                    return Err(format!("the variable {var} is given twice"));
                }
                if env.len() == MAX_VARS {
                    return Err(format!("at most {MAX_VARS} variables"));
                }
                env.push((var, name));
            }
            Some(Some("--")) => break,
            Some(_) => return Err("run takes --env options, then -- and the program".to_owned()),
            None => return Err("run needs -- and the program to start".to_owned()),
        }
    }
    if env.is_empty() {
        return Err("run needs at least one --env VAR=secret:NAME".to_owned());
    }
    let mut names: Vec<&SecretRef> = Vec::new();
    for (_, name) in &env {
        match names.iter().find(|known| known.same(name)) {
            // Names are exact; a vault never holds two that differ only in case.
            Some(known) if *known != name => {
                return Err(format!("{known} and {name} differ only in case"));
            }
            Some(_) => {}
            None => names.push(name),
        }
    }
    if names.len() > MAX_NAMES {
        return Err(format!("at most {MAX_NAMES} different secrets"));
    }
    let program = rest.next().ok_or("run needs a program after --")?.clone();
    if program.is_empty() {
        return Err("the program name is empty".to_owned());
    }
    Ok(Cli::Run {
        env,
        program,
        args: rest.cloned().collect(),
    })
}

/// `VAR=secret:NAME`.
fn parse_env(spec: &str) -> Result<(String, SecretRef), String> {
    let (var, source) = spec.split_once('=').ok_or("--env needs VAR=secret:NAME")?;
    if !valid_var(var) {
        return Err(
            "the variable name must be letters, digits and _, not starting with a digit".to_owned(),
        );
    }
    let name = source
        .strip_prefix("secret:")
        .ok_or("--env takes values only from secrets: VAR=secret:NAME")?;
    let name = SecretRef::new(name).map_err(|_| "not a valid secret name".to_owned())?;
    Ok((var.to_owned(), name))
}

/// An environment variable name as POSIX shells take it: `[A-Za-z_][A-Za-z0-9_]*`.
pub fn valid_var(var: &str) -> bool {
    let mut chars = var.chars();
    var.len() <= MAX_VAR
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Where and as whom the client asks.
pub struct Client {
    pub runtime: Option<OsString>,
    pub uid: u32,
    pub stdout_is_terminal: bool,
}

/// What the running Patina said: the values, or the exit code and the message.
type Fetched = Result<Vec<Zeroizing<Vec<u8>>>, (i32, String)>;

impl Client {
    /// Asks for `names` (distinct, at most [`MAX_NAMES`]).
    pub fn fetch(&self, names: &[SecretRef]) -> Fetched {
        let path = sock::client_path(self.runtime.clone(), self.uid).map_err(refused)?;
        let stream = sock::connect(&path, self.uid).map_err(refused)?;
        let received = sock::ask(&stream, names, CLIENT_WAIT).map_err(|err| match err {
            ProtoError::Version(_) => (
                exit::FAILED,
                "the running Patina is of another version; restart it".to_owned(),
            ),
            ProtoError::Timeout => (exit::LOCKED, "no answer in time".to_owned()),
            ProtoError::Closed => (
                exit::NO_PATINA,
                "the running Patina closed the connection without an answer (did it end?)"
                    .to_owned(),
            ),
            _ => (
                exit::FAILED,
                "the answer of the running Patina was not understood".to_owned(),
            ),
        })?;
        let name = |index: usize| names.get(index).map_or("?", SecretRef::as_str);
        match received {
            Received::Values(values) => Ok(values),
            Received::Denied(reason) => Err((
                exit::DENIED,
                match reason {
                    Some(Denied::User) => "denied".to_owned(),
                    Some(Denied::Blocked) => "denied: blocked for scripts".to_owned(),
                    Some(Denied::NoSecurityKey) => "denied: the secret needs a touch of the \
                        security key, but the vault has no security key set up"
                        .to_owned(),
                    Some(Denied::Touch) => "denied: the security key did not confirm".to_owned(),
                    None => "denied".to_owned(),
                },
            )),
            Received::NotFound(index) => Err((
                exit::NOT_FOUND,
                format!("there is no secret named {}", name(index)),
            )),
            Received::Locked => Err((
                exit::LOCKED,
                "the vault is locked (unlock it in Patina)".to_owned(),
            )),
            Received::Timeout => Err((exit::LOCKED, "no answer in time: denied".to_owned())),
            Received::Busy => Err((exit::DENIED, "denied: too many requests at once".to_owned())),
            Received::Bad => Err((
                exit::FAILED,
                "the running Patina did not understand the request (another version?)".to_owned(),
            )),
        }
    }

    /// `patina secret get NAME`: the value on `out`, exactly (no line break added).
    pub fn get(&self, name: &SecretRef, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
        if self.stdout_is_terminal {
            let _ = writeln!(
                err,
                "patina: secret get does not print to a terminal; use it in $(...), a pipe or patina run"
            );
            return exit::USAGE;
        }
        match self.fetch(std::slice::from_ref(name)) {
            Ok(values) => {
                let Some(value) = values.first() else {
                    return exit::FAILED;
                };
                if out.write_all(value).and_then(|()| out.flush()).is_err() {
                    let _ = writeln!(err, "patina: the value could not be written");
                    return exit::FAILED;
                }
                exit::OK
            }
            Err((code, message)) => {
                let _ = writeln!(err, "patina: {message}");
                code
            }
        }
    }

    /// `patina run`: fetches every value, then hands the command to `start` (the real one
    /// replaces this process and returns only on failure).
    pub fn run(
        &self,
        env: &[(String, SecretRef)],
        program: &OsStr,
        args: &[OsString],
        err: &mut dyn Write,
        start: impl FnOnce(Command) -> std::io::Error,
    ) -> i32 {
        let mut names: Vec<SecretRef> = Vec::new();
        for (_, name) in env {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        let values = match self.fetch(&names) {
            Ok(values) => values,
            Err((code, message)) => {
                let _ = writeln!(err, "patina: {message}; nothing was started");
                return code;
            }
        };
        let mut command = Command::new(program);
        command.args(args);
        for (var, name) in env {
            let Some(index) = names.iter().position(|known| known == name) else {
                return exit::FAILED;
            };
            let value = &values[index];
            if value.contains(&0) {
                let _ = writeln!(
                    err,
                    "patina: the value of {name} cannot be put into an environment variable (it holds a NUL byte); nothing was started"
                );
                return exit::FAILED;
            }
            command.env(var, OsStr::from_bytes(value));
        }
        drop(values);
        let error = start(command);
        let _ = writeln!(
            err,
            "patina: {} cannot be started ({:?})",
            Path::new(program).display(),
            error.kind()
        );
        match error.kind() {
            std::io::ErrorKind::NotFound => exit::NOT_STARTED,
            _ => exit::NOT_EXECUTABLE,
        }
    }
}

fn refused(err: ConnectError) -> (i32, String) {
    match err {
        ConnectError::NoPatina(why) => (exit::NO_PATINA, format!("{why} (is Patina running?)")),
        ConnectError::Unsafe(why) => (exit::NO_PATINA, format!("refused: {why}")),
    }
}

/// Standard output without a buffer (no copy of a value is left in one).
struct RawStdout;

impl Write for RawStdout {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // SAFETY: `write(2)` on descriptor 1 with a pointer and length of a valid slice.
        let written = unsafe { libc::write(1, buf.as_ptr().cast(), buf.len()) };
        if written < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(written as usize)
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Replaces this process with `command` (returns only if that fails).
fn exec(mut command: Command) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    command.exec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn name(text: &str) -> SecretRef {
        SecretRef::new(text).unwrap()
    }

    #[test]
    fn other_command_lines_are_not_ours() {
        assert_eq!(run_from_args(args(&[])), None);
        assert_eq!(run_from_args(args(&["--toggle"])), None);
        assert_eq!(run_from_args(args(&["--new-instance", "run"])), None);
        assert_eq!(run_from_args(args(&["secrets"])), None);
        assert_eq!(run_from_args(vec![OsString::from_vec(vec![0xff])]), None);
    }

    #[test]
    fn the_help_keeps_its_indentation() {
        assert!(USAGE.contains("\n       patina run --env"));
        assert!(USAGE.contains("\n  secret get NAME   print"));
    }

    #[test]
    fn the_command_line_is_read_strictly() {
        assert_eq!(
            parse(&args(&["secret", "get", "DB_PASS"])),
            Ok(Cli::Get(name("DB_PASS")))
        );
        assert_eq!(parse(&args(&["secret", "--help"])), Ok(Cli::Help));
        assert_eq!(parse(&args(&["run", "--help"])), Ok(Cli::Help));
        for bad in [
            &["secret"][..],
            &["secret", "get"],
            &["secret", "get", "a", "b"],
            &["secret", "get", "$(id)"],
            &["secret", "get", "../vault"],
            &["secret", "put", "a"],
            &["secret", "get", ""],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse(&args(&[
                "run",
                "--env",
                "PGPASSWORD=secret:db.pw",
                "--env",
                "TOKEN=secret:db.pw",
                "--",
                "psql",
                "-h",
                "db.example.com",
                "--"
            ])),
            Ok(Cli::Run {
                env: vec![
                    ("PGPASSWORD".into(), name("db.pw")),
                    ("TOKEN".into(), name("db.pw"))
                ],
                program: "psql".into(),
                args: args(&["-h", "db.example.com", "--"]),
            })
        );
        for bad in [
            &["run"][..],
            &["run", "--", "true"],
            &["run", "--env", "A=secret:x"],
            &["run", "--env", "A=secret:x", "--"],
            &["run", "--env", "A=secret:x", "--", ""],
            &["run", "--env", "A=secret:x", "true"],
            &["run", "--env"],
            &["run", "--env", "A=plain", "--", "true"],
            &["run", "--env", "A=secret:", "--", "true"],
            &["run", "--env", "A=secret:a b", "--", "true"],
            &["run", "--env", "1A=secret:x", "--", "true"],
            &["run", "--env", "A-B=secret:x", "--", "true"],
            &["run", "--env", "A B=secret:x", "--", "true"],
            &["run", "--env", "=secret:x", "--", "true"],
            &[
                "run",
                "--env",
                "A=secret:x",
                "--env",
                "A=secret:y",
                "--",
                "true",
            ],
            &[
                "run",
                "--env",
                "A=secret:db.pw",
                "--env",
                "B=secret:DB.PW",
                "--",
                "true",
            ],
            &[
                "run",
                "--env",
                "A=secret:x",
                "-e",
                "B=secret:y",
                "--",
                "true",
            ],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
        let mut many = vec!["run".to_owned()];
        for i in 0..=MAX_NAMES {
            many.push("--env".into());
            many.push(format!("V{i}=secret:s{i}"));
        }
        many.extend(["--".into(), "true".into()]);
        let many: Vec<OsString> = many.into_iter().map(OsString::from).collect();
        assert!(parse(&many).is_err(), "too many different secrets");
    }

    #[test]
    fn variable_names() {
        for good in ["A", "_", "PGPASSWORD", "a_b_9", "_X1"] {
            assert!(valid_var(good), "{good}");
        }
        for bad in [
            "",
            "9A",
            "A-B",
            "A.B",
            "A=B",
            "Ä",
            "A B",
            "A\n",
            &"A".repeat(129),
        ] {
            assert!(!valid_var(bad), "{bad}");
        }
    }
}
