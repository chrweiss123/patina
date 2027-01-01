// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared ssh connections (OpenSSH `ControlMaster`) for host panes: whether Patina adds its own
//! options to a pane's ssh, which ones, the control commands that end a shared connection, and
//! the folder of the control sockets. No shell anywhere: host and user go through
//! `Launch::command` (validated again), Patina's options are constants plus the socket folder,
//! whose bytes are restricted so that ssh expands nothing in them.
//!
//! The hands-off rule: when any file ssh reads mentions `ControlMaster`, `ControlPath` or
//! `ControlPersist` (or cannot be read for sure), Patina adds nothing for any host, so the
//! user's own setup is never overridden (see `hosts::ssh_config::sharing`).

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::config::{MAX_SHARE_KEEP_SECONDS, MIN_SHARE_KEEP_SECONDS};
use crate::connection::Launch;
use crate::hosts;
use crate::hosts::ssh_config::{Root, Sharing};
use crate::i18n::{fill, tr};

/// Longest socket folder: folder + `/` + 40 (`%C`, a SHA-1 in hex) + 17 (ssh's temporary
/// `.XXXXXXXXXXXXXXXX` while the master starts) must stay below 104 bytes, the smallest
/// `sun_path` (BSD; Linux has 108).
pub const MAX_DIR_BYTES: usize = 45;
/// How long `ssh -O exit|stop` may take.
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
/// What `ssh -O …` may print on stdout (it prints nothing there).
const CONTROL_MAX_OUTPUT: u64 = 4096;

/// Why a pane gets no options of Patina's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A `tsh` pane: Teleport has its own connection handling.
    Tsh,
    /// The system policy forbids it (`[ssh] connection_sharing = false`).
    Policy,
    /// The setting is off.
    Off,
    /// The host matches `hosts.share_except`.
    Excepted,
    /// The pane has jump hosts or an identity file of its own (from a typed ssh command).
    Options,
    /// The runtime folder is missing or not private, or the socket folder cannot be made ours.
    NoRuntimeDir,
    /// The socket folder path is too long or has characters ssh would expand.
    OddPath,
    /// The ssh configuration sets up sharing itself ([`Sharing::Set`]).
    UserConfig,
    /// The ssh configuration could not be read for sure ([`Sharing::Unknown`]).
    ConfigUnclear,
}

/// What a host pane's ssh gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Put these arguments in front of ssh's own (`[-l user] -- host`).
    Share(Vec<String>),
    /// Start ssh as it is.
    Own(Reason),
}

/// The settings a decision needs (the app fills it in; tests build it).
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    /// The system policy allows it.
    pub allowed: bool,
    /// `hosts.share_connections`.
    pub enabled: bool,
    /// `hosts.share_except`: host patterns as for live hosts (`guard::is_live`).
    pub except: &'a str,
    /// `hosts.share_keep_seconds`.
    pub keep_seconds: u32,
}

/// The decision for `launch`. The steps run in this order, the costly ones last and only when
/// the cheap ones pass: tsh, policy, setting, exceptions, then `sharing` (reads the ssh
/// configuration) and only then `dir` (creates the socket folder), so a configuration with its
/// own sharing makes Patina create nothing at all.
pub fn decide(
    launch: &Launch,
    inputs: &Inputs,
    dir: impl FnOnce() -> Result<PathBuf, Reason>,
    sharing: impl FnOnce() -> Sharing,
) -> Decision {
    let refused = if !launch.connect.is_ssh() {
        Some(Reason::Tsh)
    } else if !inputs.allowed {
        Some(Reason::Policy)
    } else if !inputs.enabled {
        Some(Reason::Off)
    } else if crate::guard::is_live(&launch.host, inputs.except) {
        Some(Reason::Excepted)
    } else if !launch.extras.is_empty() {
        Some(Reason::Options)
    } else {
        None
    };
    if let Some(reason) = refused {
        return Decision::Own(reason);
    }
    match sharing() {
        Sharing::Set => return Decision::Own(Reason::UserConfig),
        Sharing::Unknown => return Decision::Own(Reason::ConfigUnclear),
        Sharing::Unset => {}
    }
    match dir() {
        Ok(dir) => Decision::Share(options(&dir, inputs.keep_seconds)),
        Err(reason) => Decision::Own(reason),
    }
}

/// `-o ControlMaster=auto -o ControlPath=<dir>/%C -o ControlPersist=<keep>`, the keep time
/// limited to `MIN_SHARE_KEEP_SECONDS..=MAX_SHARE_KEEP_SECONDS`.
pub fn options(dir: &Path, keep_seconds: u32) -> Vec<String> {
    let keep = keep_seconds.clamp(MIN_SHARE_KEEP_SECONDS, MAX_SHARE_KEEP_SECONDS);
    vec![
        "-o".to_owned(),
        "ControlMaster=auto".to_owned(),
        "-o".to_owned(),
        control_path(dir),
        "-o".to_owned(),
        format!("ControlPersist={keep}"),
    ]
}

/// `ControlPath=<dir>/%C`: one socket per local host, remote host, port, user and jump host.
fn control_path(dir: &Path) -> String {
    format!("ControlPath={}/%C", dir.display())
}

/// `options` followed by ssh's own arguments `args` (`[-l user] -- host`).
pub fn with_options(options: Vec<String>, args: Vec<String>) -> Vec<String> {
    let mut all = options;
    all.extend(args);
    all
}

/// A request to a running master.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlOp {
    /// The master ends, and every session over it.
    Exit,
    /// The master takes no new sessions and removes its socket; the running ones go on.
    Stop,
}

impl ControlOp {
    fn id(self) -> &'static str {
        match self {
            ControlOp::Exit => "exit",
            ControlOp::Stop => "stop",
        }
    }
}

/// `ssh -O exit|stop -o ControlPath=<dir>/%C [-l user] -- host`, built from `launch.command()`
/// (so host and user are validated again). `Err` for tsh or names that are not valid.
pub fn control_command(
    op: ControlOp,
    dir: &Path,
    launch: &Launch,
) -> Result<(String, Vec<String>), String> {
    if !launch.connect.is_ssh() {
        return Err(tr("Only ssh connections can be shared.").to_owned());
    }
    let (program, args) = launch.command()?;
    let control = vec![
        "-O".to_owned(),
        op.id().to_owned(),
        "-o".to_owned(),
        control_path(dir),
    ];
    Ok((program, with_options(control, args)))
}

/// The folder of the control sockets, `patina/ssh` in the runtime folder `runtime`
/// (`$XDG_RUNTIME_DIR`): `instance::socket_dir` checks the runtime folder (absolute, ours,
/// private, no link) and makes `patina` in it; `ssh` below is created 0700, checked without
/// following a link (a folder of ours) and made private if it is not. `OddPath` when the path
/// is longer than `max_bytes` (production: [`MAX_DIR_BYTES`]) or has a byte other than
/// `A-Z a-z 0-9 / . _ -` (ssh would expand `%`, `~` and `$` in a control path).
pub fn control_dir(runtime: Option<OsString>, max_bytes: usize) -> Result<PathBuf, Reason> {
    let patina = crate::instance::socket_dir(runtime).map_err(|_| Reason::NoRuntimeDir)?;
    let dir = patina.join("ssh");
    if !usable_path(&dir, max_bytes) {
        return Err(Reason::OddPath);
    }
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(Reason::NoRuntimeDir),
    }
    let meta = fs::symlink_metadata(&dir).map_err(|_| Reason::NoRuntimeDir)?;
    if !meta.is_dir() || meta.uid() != crate::shellint::effective_uid() {
        return Err(Reason::NoRuntimeDir);
    }
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .map_err(|_| Reason::NoRuntimeDir)?;
    }
    Ok(dir)
}

/// Short enough for a control socket, and nothing ssh would expand.
fn usable_path(dir: &Path, max_bytes: usize) -> bool {
    let bytes = dir.as_os_str().as_encoded_bytes();
    bytes.len() <= max_bytes
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
}

/// What `ssh -O …` said: `Ok(true)` it ended with 0, `Ok(false)` with anything else (no master
/// was listening), `Err(text)` it could not run or did not end in time. No shell, stdin closed,
/// stderr discarded.
pub fn run_control(program: &str, args: &[String]) -> Result<bool, String> {
    run_control_within(program, args, CONTROL_TIMEOUT)
}

/// [`run_control`] with another time limit (tests).
fn run_control_within(program: &str, args: &[String], timeout: Duration) -> Result<bool, String> {
    use crate::subprocess::{run, RunError};
    let mut command = Command::new(program);
    command.args(args);
    match run(&mut command, timeout, CONTROL_MAX_OUTPUT) {
        Ok(output) => Ok(output.status.success()),
        Err(RunError::Start(err)) => Err(fill(
            tr("ssh could not be started: {error}"),
            &[("error", &hosts::printable(&err.to_string()))],
        )),
        Err(RunError::Timeout) => Err(tr("ssh did not answer in time.").to_owned()),
        Err(RunError::TooLarge | RunError::Read) => {
            Err(tr("ssh gave no usable answer.").to_owned())
        }
    }
}

/// The host (`hosts::host_key`) and the login given of a pane's connection.
pub fn key(launch: &Launch) -> (String, Option<String>) {
    (hosts::host_key(&launch.host), launch.user.clone())
}

/// Whether the panes of `a` and `b` may use the same master: the same host, and the same login
/// or one of them leaves the login to ssh (its configuration's `User` or the local user name
/// may be the very login the other one names, and `%C` is the same then). Erring towards "may"
/// is safe: it puts more panes into the question before a shared connection ends, never fewer.
pub fn may_share(a: &Launch, b: &Launch) -> bool {
    let ((host_a, user_a), (host_b, user_b)) = (key(a), key(b));
    host_a == host_b && (user_a.is_none() || user_b.is_none() || user_a == user_b)
}

/// The files ssh reads: `~/.ssh/config` of every home, then the system's
/// `/etc/ssh/ssh_config` (relative includes below `/etc/ssh`). Relative includes of a user's
/// file resolve below `~/.ssh` with `~` from `$HOME` (glob(3) with `GLOB_TILDE`), which may not
/// be the home the file is in: `.ssh` of every home is looked at.
pub fn config_roots(homes: &[PathBuf]) -> Vec<Root> {
    let user_bases: Vec<PathBuf> = homes.iter().map(|home| home.join(".ssh")).collect();
    let mut roots: Vec<Root> = user_bases
        .iter()
        .map(|ssh| Root {
            file: ssh.join("config"),
            bases: user_bases.clone(),
        })
        .collect();
    let system = PathBuf::from("/etc/ssh");
    roots.push(Root {
        file: system.join("ssh_config"),
        bases: vec![system],
    });
    roots
}

/// The home directories ssh may use: the one of the user database (what ssh takes), and
/// `$HOME` when it differs.
pub fn homes() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = hosts::launch::passwd_home().into_iter().collect();
    if let Some(home) = crate::envpath::home() {
        if !homes.contains(&home) {
            homes.push(home);
        }
    }
    homes
}

#[cfg(test)]
mod tests {
    use crate::hosts::Connect;
    use std::cell::Cell;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::test_dir::TempDir;

    fn launch(host: &str, user: Option<&str>, connect: Connect) -> Launch {
        Launch {
            extras: Default::default(),
            host: host.to_owned(),
            user: user.map(str::to_owned),
            connect,
        }
    }

    fn inputs() -> Inputs<'static> {
        Inputs {
            allowed: true,
            enabled: true,
            except: "",
            keep_seconds: 300,
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_decision_steps_and_what_they_cost() {
        let web = launch("web01", Some("root"), Connect::Ssh);
        let dir = PathBuf::from("/run/user/1000/patina/ssh");
        // (launch, inputs, sharing, dir) → decision, whether the scan ran, whether the dir ran.
        let cases = vec![
            (
                launch("web01", None, Connect::Tsh),
                inputs(),
                Sharing::Unset,
                Ok(dir.clone()),
                Decision::Own(Reason::Tsh),
                false,
                false,
            ),
            (
                web.clone(),
                Inputs {
                    allowed: false,
                    ..inputs()
                },
                Sharing::Unset,
                Ok(dir.clone()),
                Decision::Own(Reason::Policy),
                false,
                false,
            ),
            (
                web.clone(),
                Inputs {
                    enabled: false,
                    ..inputs()
                },
                Sharing::Unset,
                Ok(dir.clone()),
                Decision::Own(Reason::Off),
                false,
                false,
            ),
            (
                web.clone(),
                Inputs {
                    except: "db-*, web",
                    ..inputs()
                },
                Sharing::Unset,
                Ok(dir.clone()),
                Decision::Own(Reason::Excepted),
                false,
                false,
            ),
            (
                web.clone(),
                Inputs {
                    except: "WEB0?",
                    ..inputs()
                },
                Sharing::Unset,
                Ok(dir.clone()),
                Decision::Own(Reason::Excepted),
                false,
                false,
            ),
            (
                web.clone(),
                inputs(),
                Sharing::Set,
                Ok(dir.clone()),
                Decision::Own(Reason::UserConfig),
                true,
                false,
            ),
            (
                web.clone(),
                inputs(),
                Sharing::Unknown,
                Ok(dir.clone()),
                Decision::Own(Reason::ConfigUnclear),
                true,
                false,
            ),
            (
                web.clone(),
                inputs(),
                Sharing::Unset,
                Err(Reason::NoRuntimeDir),
                Decision::Own(Reason::NoRuntimeDir),
                true,
                true,
            ),
            (
                web.clone(),
                inputs(),
                Sharing::Unset,
                Err(Reason::OddPath),
                Decision::Own(Reason::OddPath),
                true,
                true,
            ),
            (
                web.clone(),
                Inputs {
                    except: "db-*",
                    ..inputs()
                },
                Sharing::Unset,
                Ok(dir.clone()),
                Decision::Share(options(&dir, 300)),
                true,
                true,
            ),
        ];
        for (launch, inputs, sharing, dir, expected, scanned, made) in cases {
            let (scan_ran, dir_ran) = (Cell::new(false), Cell::new(false));
            let decision = decide(
                &launch,
                &inputs,
                || {
                    dir_ran.set(true);
                    dir
                },
                || {
                    scan_ran.set(true);
                    sharing
                },
            );
            assert_eq!(decision, expected);
            assert_eq!(
                (scan_ran.get(), dir_ran.get()),
                (scanned, made),
                "{expected:?}"
            );
        }
    }

    #[test]
    fn the_options_and_where_they_go() {
        let dir = Path::new("/run/user/1000/patina/ssh");
        assert_eq!(
            options(dir, 300),
            strings(&[
                "-o",
                "ControlMaster=auto",
                "-o",
                "ControlPath=/run/user/1000/patina/ssh/%C",
                "-o",
                "ControlPersist=300",
            ])
        );
        // The keep time is never shorter or longer than the limits (never "forever").
        assert_eq!(options(dir, 5)[5], "ControlPersist=10");
        assert_eq!(options(dir, 0)[5], "ControlPersist=10");
        assert_eq!(options(dir, 99_999)[5], "ControlPersist=3600");
        // In front of ssh's own options and the host.
        let (program, args) = launch("web01", Some("root"), Connect::Ssh)
            .command()
            .unwrap();
        assert_eq!(program, "ssh");
        assert_eq!(
            with_options(options(dir, 60), args),
            strings(&[
                "-o",
                "ControlMaster=auto",
                "-o",
                "ControlPath=/run/user/1000/patina/ssh/%C",
                "-o",
                "ControlPersist=60",
                "-l",
                "root",
                "--",
                "web01",
            ])
        );
    }

    #[test]
    fn control_commands_are_built_from_the_validated_launch() {
        let dir = Path::new("/run/user/1000/patina/ssh");
        assert_eq!(
            control_command(
                ControlOp::Exit,
                dir,
                &launch("web01", Some("root"), Connect::Ssh)
            )
            .unwrap(),
            (
                "ssh".to_owned(),
                strings(&[
                    "-O",
                    "exit",
                    "-o",
                    "ControlPath=/run/user/1000/patina/ssh/%C",
                    "-l",
                    "root",
                    "--",
                    "web01",
                ])
            )
        );
        assert_eq!(
            control_command(ControlOp::Stop, dir, &launch("[::1]", None, Connect::Ssh))
                .unwrap()
                .1,
            strings(&[
                "-O",
                "stop",
                "-o",
                "ControlPath=/run/user/1000/patina/ssh/%C",
                "--",
                "::1",
            ])
        );
        for bad in [
            launch("-oProxyCommand=x", None, Connect::Ssh),
            launch("web01", Some("-oUser=x"), Connect::Ssh),
            launch("web01", None, Connect::Tsh),
        ] {
            assert!(
                control_command(ControlOp::Exit, dir, &bad).is_err(),
                "{bad:?}"
            );
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_socket_folder_is_private_and_ours() {
        let runtime = TempDir::sub("rt");
        let dir = control_dir(Some(runtime.0.clone().into()), 4096).unwrap();
        assert_eq!(dir, runtime.0.join("patina").join("ssh"));
        assert_eq!(mode(&dir), 0o700);
        // An existing folder that is too open is made private.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            control_dir(Some(runtime.0.clone().into()), 4096),
            Ok(dir.clone())
        );
        assert_eq!(mode(&dir), 0o700);
        // A link in its place is refused, not followed.
        fs::remove_dir(&dir).unwrap();
        let elsewhere = TempDir::sub("elsewhere");
        std::os::unix::fs::symlink(&elsewhere.0, &dir).unwrap();
        assert_eq!(
            control_dir(Some(runtime.0.clone().into()), 4096),
            Err(Reason::NoRuntimeDir)
        );
        // So is a file.
        fs::remove_file(&dir).unwrap();
        fs::write(&dir, "x").unwrap();
        assert_eq!(
            control_dir(Some(runtime.0.clone().into()), 4096),
            Err(Reason::NoRuntimeDir)
        );
        // A runtime folder that is open to others, or none.
        let open = TempDir::sub("open");
        fs::set_permissions(&open.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            control_dir(Some(open.0.clone().into()), 4096),
            Err(Reason::NoRuntimeDir)
        );
        assert_eq!(control_dir(None, 4096), Err(Reason::NoRuntimeDir));
        assert_eq!(
            control_dir(Some("relative/dir".into()), 4096),
            Err(Reason::NoRuntimeDir)
        );
    }

    #[test]
    fn a_socket_folder_ssh_cannot_use_is_refused() {
        let runtime = TempDir::sub("rt");
        let wanted = runtime.0.join("patina").join("ssh");
        let length = wanted.as_os_str().len();
        assert_eq!(
            control_dir(Some(runtime.0.clone().into()), length - 1),
            Err(Reason::OddPath)
        );
        assert!(
            !wanted.exists(),
            "nothing is created for a path ssh cannot use"
        );
        assert_eq!(
            control_dir(Some(runtime.0.clone().into()), length),
            Ok(wanted)
        );
        // Characters ssh would expand, or a space.
        for name in ["a%h", "a b", "a~", "a$x"] {
            let odd = runtime.0.join(name);
            fs::DirBuilder::new().mode(0o700).create(&odd).unwrap();
            assert_eq!(
                control_dir(Some(odd.into()), 4096),
                Err(Reason::OddPath),
                "{name}"
            );
        }
        // Real runtime folders fit.
        assert!(usable_path(
            Path::new("/run/user/1000/patina/ssh"),
            MAX_DIR_BYTES
        ));
        assert!(usable_path(
            Path::new("/run/user/4294967294/patina/ssh"),
            MAX_DIR_BYTES
        ));
    }

    /// A script that exits with `code` after writing its arguments to `args` beside it.
    fn fake(dir: &TempDir, body: &str) -> String {
        let path = dir.0.join("ssh");
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nout=\"$(dirname \"$0\")/args\"; : > \"$out\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"$out\"; done\n{body}\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    }

    #[test]
    fn what_the_control_command_says() {
        let dir = TempDir::for_programs();
        let args = strings(&["-O", "exit", "--", "web01"]);
        let ok = fake(&dir, "exit 0");
        assert_eq!(run_control(&ok, &args), Ok(true));
        let recorded = fs::read_to_string(dir.0.join("args")).unwrap();
        assert_eq!(recorded, "-O\nexit\n--\nweb01\n");
        let none = fake(
            &dir,
            "echo 'Control socket connect: No such file' >&2; exit 255",
        );
        assert_eq!(run_control(&none, &args), Ok(false));
        assert!(run_control("/nonexistent/patina-test-ssh", &args).is_err());
        let hangs = fake(&dir, "exec sleep 60");
        assert!(run_control_within(&hangs, &args, Duration::from_millis(200)).is_err());
    }

    #[test]
    fn panes_of_the_same_host_and_login_share() {
        assert_eq!(
            key(&launch("Web01", Some("root"), Connect::Ssh)),
            key(&launch("web01", Some("root"), Connect::Ssh))
        );
        assert_eq!(
            key(&launch("[::1]", None, Connect::Ssh)),
            ("::1".to_owned(), None)
        );
        assert_ne!(
            key(&launch("web01", Some("root"), Connect::Ssh)),
            key(&launch("web01", None, Connect::Ssh))
        );
    }

    #[test]
    fn a_login_left_to_ssh_may_share_with_any_login() {
        let web = |user: Option<&str>| launch("web01", user, Connect::Ssh);
        assert!(may_share(&web(Some("root")), &web(Some("root"))));
        assert!(may_share(
            &web(Some("root")),
            &launch("WEB01", Some("root"), Connect::Ssh)
        ));
        // ssh may take `root` from `Host web01 / User root`, or the local user name.
        assert!(may_share(&web(None), &web(Some("root"))));
        assert!(may_share(&web(Some("root")), &web(None)));
        assert!(may_share(&web(None), &web(None)));
        // Two logins given, or another host: never.
        assert!(!may_share(&web(Some("root")), &web(Some("admin"))));
        assert!(!may_share(&web(None), &launch("web02", None, Connect::Ssh)));
    }

    #[test]
    fn the_files_ssh_reads() {
        let roots = config_roots(&[PathBuf::from("/home/a"), PathBuf::from("/srv/b")]);
        assert_eq!(
            roots,
            [
                Root {
                    file: PathBuf::from("/home/a/.ssh/config"),
                    bases: vec![PathBuf::from("/home/a/.ssh"), PathBuf::from("/srv/b/.ssh")],
                },
                Root {
                    file: PathBuf::from("/srv/b/.ssh/config"),
                    bases: vec![PathBuf::from("/home/a/.ssh"), PathBuf::from("/srv/b/.ssh")],
                },
                Root {
                    file: PathBuf::from("/etc/ssh/ssh_config"),
                    bases: vec![PathBuf::from("/etc/ssh")],
                },
            ]
        );
        // Only absolute homes, none twice.
        let homes = homes();
        assert!(homes.iter().all(|home| home.is_absolute()));
        let mut unique = homes.clone();
        unique.dedup();
        assert_eq!(unique, homes);
    }

    /// ssh reads the config of the user database's home (A), but resolves its relative
    /// includes below `$HOME/.ssh` (B): the scan looks there too.
    #[test]
    fn relative_includes_of_the_users_file_are_looked_for_in_every_home() {
        let passwd = TempDir::sub("a");
        let env = TempDir::sub("b");
        for (home, name, text) in [
            (&passwd, "config", "Include extra\n"),
            (&env, "extra", "ControlPersist 1m\n"),
        ] {
            fs::create_dir_all(home.0.join(".ssh")).unwrap();
            fs::write(home.0.join(".ssh").join(name), text).unwrap();
        }
        let homes = [passwd.0.clone(), env.0.clone()];
        let mut roots = config_roots(&homes);
        // Only the users' files: the system's is never read by tests.
        let system = roots.pop().unwrap();
        assert_eq!(system.file, PathBuf::from("/etc/ssh/ssh_config"));
        assert_eq!(
            crate::hosts::ssh_config::sharing(&roots, &homes),
            Sharing::Set
        );
    }
}
