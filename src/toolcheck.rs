// SPDX-License-Identifier: GPL-3.0-or-later
//! The tool check: which programs on this computer Patina's features start, whether each is
//! found, what needs it and how it is usually installed (Advanced → System, see
//! `docs/troubleshooting.md`).
//!
//! Read only: a program counts as found when an executable file of its name is in a folder of
//! `PATH` ([`crate::envpath::find_in_path`], the lookup the features use themselves). Nothing is
//! started (no `--version`), nothing is installed, no network. The install hint is text to
//! copy; Patina never runs it. Programs on hosts (tmux, `mosh-server`) are not checked here.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::i18n::{fill, tr};

/// How much a feature of Patina depends on the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// ssh hosts and much around them do not work without it.
    Required,
    /// One feature does not work without it; the rest of Patina does.
    Optional,
    /// No feature of Patina starts it; shown so the user sees what is there (coding agents).
    Info,
}

/// One program and what uses it.
#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    /// The file name looked up in `PATH`.
    pub program: &'static str,
    /// The features that start it (English; shown through `tr`).
    pub features: &'static str,
    pub need: Need,
    /// The package with the program on Debian and Ubuntu, Fedora and Arch Linux; `None`: the
    /// distribution has none (the [`Tool::elsewhere`] text says where it comes from).
    pub apt: Option<&'static str>,
    pub dnf: Option<&'static str>,
    pub pacman: Option<&'static str>,
    /// Where the program comes from when no distribution package has it (English).
    pub elsewhere: Option<&'static str>,
}

const fn packaged(
    program: &'static str,
    features: &'static str,
    need: Need,
    [apt, dnf, pacman]: [&'static str; 3],
) -> Tool {
    Tool {
        program,
        features,
        need,
        apt: Some(apt),
        dnf: Some(dnf),
        pacman: Some(pacman),
        elsewhere: None,
    }
}

const fn agent(program: &'static str) -> Tool {
    Tool {
        program,
        features: "Coding agent in a pane (information only, Patina does not start it)",
        need: Need::Info,
        apt: None,
        dnf: None,
        pacman: None,
        elsewhere: None,
    }
}

/// The programs on this computer that Patina starts (a test checks the sources against this
/// list), then the coding agents as information.
pub const TOOLS: &[Tool] = &[
    packaged(
        "ssh",
        "ssh hosts, the file browser (SFTP over ssh), tmux on hosts, shared connections, tunnels, host cockpit",
        Need::Required,
        ["openssh-client", "openssh-clients", "openssh"],
    ),
    Tool {
        program: "tsh",
        features: "Teleport hosts",
        need: Need::Optional,
        apt: None,
        dnf: None,
        pacman: None,
        elsewhere: Some("tsh comes from Teleport (goteleport.com), not from the distribution."),
    },
    packaged("mosh", "mosh hosts", Need::Optional, ["mosh", "mosh", "mosh"]),
    packaged(
        "telnet",
        "telnet hosts",
        Need::Optional,
        ["telnet", "telnet", "inetutils"],
    ),
    packaged(
        "git",
        "Git info in the pane header, team library",
        Need::Optional,
        ["git", "git", "git"],
    ),
    packaged(
        "xdg-open",
        "Opening links in the browser",
        Need::Optional,
        ["xdg-utils", "xdg-utils", "xdg-utils"],
    ),
    packaged(
        "notify-send",
        "Desktop notifications",
        Need::Optional,
        ["libnotify-bin", "libnotify", "libnotify"],
    ),
    packaged(
        "gdbus",
        "Following the desktop colour scheme",
        Need::Optional,
        ["libglib2.0-bin", "glib2", "glib2"],
    ),
    packaged(
        "gsettings",
        "Desktop colour scheme without a portal, the desktop's animation setting",
        Need::Optional,
        ["libglib2.0-bin", "glib2", "glib2"],
    ),
    packaged(
        "less",
        "Opening the scrollback in a pane when no editor is set",
        Need::Optional,
        ["less", "less", "less"],
    ),
    packaged(
        "minisign",
        "Signing plugins (patina --plugin-tool)",
        Need::Optional,
        ["minisign", "minisign", "minisign"],
    ),
    agent("claude"),
    agent("codex"),
    agent("aider"),
    agent("gemini"),
    agent("opencode"),
];

/// The package manager an install hint is written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Apt,
    Dnf,
    Pacman,
    /// A distribution of none of the three (openSUSE, Alpine, NixOS, …) or no os-release:
    /// a neutral hint and no command, rather than a guess.
    Unknown,
}

impl Manager {
    /// The manager of the distribution an os-release file describes (its `ID` and `ID_LIKE`);
    /// [`Manager::Unknown`] when it names none of the three.
    pub fn of_os_release(text: &str) -> Self {
        let mut words = Vec::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if matches!(key.trim(), "ID" | "ID_LIKE") {
                let value = value.trim().trim_matches(['"', '\'']);
                words.extend(value.split_whitespace().map(str::to_ascii_lowercase));
            }
        }
        let has = |names: &[&str]| words.iter().any(|word| names.contains(&word.as_str()));
        if has(&["debian", "ubuntu"]) {
            Self::Apt
        } else if has(&["fedora", "rhel", "centos"]) {
            Self::Dnf
        } else if has(&["arch"]) {
            Self::Pacman
        } else {
            Self::Unknown
        }
    }

    /// The manager of this computer (`/etc/os-release`, at most 16 KB read).
    fn here() -> Self {
        let mut text = String::new();
        let read = std::fs::File::open("/etc/os-release")
            .and_then(|file| file.take(16 * 1024).read_to_string(&mut text));
        match read {
            Ok(_) => Self::of_os_release(&text),
            Err(_) => Self::Unknown,
        }
    }
}

impl Tool {
    /// The command that installs the program with `manager` ("sudo apt install mosh"), if the
    /// distribution has a package for it; `None` for an unknown distribution. Text only:
    /// Patina never runs it.
    pub fn install_command(&self, manager: Manager) -> Option<String> {
        let (package, command) = match manager {
            Manager::Apt => (self.apt?, "sudo apt install"),
            Manager::Dnf => (self.dnf?, "sudo dnf install"),
            Manager::Pacman => (self.pacman?, "sudo pacman -S"),
            Manager::Unknown => return None,
        };
        Some(format!("{command} {package}"))
    }

    /// The feature text in the interface language.
    pub fn features_text(&self) -> &'static str {
        tr(self.features)
    }
}

/// The answer for one program.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub tool: &'static Tool,
    /// Where it was found (`None`: not in `PATH`).
    pub path: Option<PathBuf>,
}

impl Row {
    /// The path for display: the home folder written as `~` (no user name on the screen).
    pub fn shown_path(&self, home: Option<&Path>) -> Option<String> {
        self.path
            .as_deref()
            .map(|path| crate::recorder::display_path(path, home))
    }

    /// The hint under a program that is missing: the install command, or where it comes from;
    /// `None` when it is found or there is nothing to say.
    pub fn missing_hint(&self, manager: Manager) -> Option<String> {
        if self.path.is_some() {
            return None;
        }
        if let Some(command) = self.tool.install_command(manager) {
            return Some(fill(
                tr("Install with: {command}"),
                &[("command", &command)],
            ));
        }
        let packaged = self
            .tool
            .apt
            .or(self.tool.dnf)
            .or(self.tool.pacman)
            .is_some();
        if manager == Manager::Unknown && packaged {
            return Some(tr("Install it with your distribution's package manager.").to_owned());
        }
        self.tool.elsewhere.map(|text| tr(text).to_owned())
    }
}

/// The result of one check.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub rows: Vec<Row>,
    pub manager: Manager,
    /// The home folder, for [`Row::shown_path`].
    pub home: Option<PathBuf>,
}

impl Report {
    /// How many programs a feature needs and are missing (the coding agents do not count).
    pub fn missing(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.path.is_none() && row.tool.need != Need::Info)
            .count()
    }
}

/// Looks every program of [`TOOLS`] up in the search path `path` (a `PATH` value).
pub fn check_in(path: Option<&OsStr>) -> Vec<Row> {
    TOOLS
        .iter()
        .map(|tool| Row {
            tool,
            path: crate::envpath::find_in_path(tool.program, path),
        })
        .collect()
}

/// The check with this process' `PATH`, the distribution's package manager and the home
/// folder. Tests look into an empty search path (nothing found, the same on every machine).
pub fn check_now() -> Report {
    if cfg!(test) {
        return Report {
            rows: check_in(Some(OsStr::new(""))),
            manager: Manager::Apt,
            home: None,
        };
    }
    Report {
        rows: check_in(std::env::var_os("PATH").as_deref()),
        manager: Manager::here(),
        home: crate::envpath::home(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_names_are_unique_plain_file_names() {
        let mut seen = std::collections::HashSet::new();
        for tool in TOOLS {
            assert!(seen.insert(tool.program), "twice: {}", tool.program);
            assert!(
                !tool.program.is_empty()
                    && tool
                        .program
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "{}",
                tool.program
            );
        }
    }

    #[test]
    fn every_text_has_a_german_translation() {
        for tool in TOOLS {
            for text in std::iter::once(tool.features).chain(tool.elsewhere) {
                assert!(
                    crate::i18n::tests::has_german(text),
                    "missing German text: {text}"
                );
            }
        }
        crate::i18n::tests::assert_translated(include_str!("toolcheck.rs"));
        crate::i18n::tests::assert_translated(include_str!("settings_tools.rs"));
    }

    #[test]
    fn a_program_a_feature_needs_has_a_way_to_get_it() {
        for tool in TOOLS {
            let packaged = tool.apt.is_some() && tool.dnf.is_some() && tool.pacman.is_some();
            match tool.need {
                Need::Info => assert!(!packaged && tool.elsewhere.is_none(), "{}", tool.program),
                _ => assert!(
                    packaged ^ tool.elsewhere.is_some(),
                    "{}: packages or where it comes from",
                    tool.program
                ),
            }
        }
    }

    /// The production part of every source file (before its test module).
    fn production_sources() -> Vec<(PathBuf, String)> {
        crate::i18n::tests::tree()
            .into_iter()
            .map(|(path, source)| {
                let end = source
                    .find("\n#[cfg(test)]\nmod tests")
                    .unwrap_or(source.len());
                (path, source[..end].to_owned())
            })
            .collect()
    }

    /// The programs the production code starts by a literal name: `Command::new("x")`,
    /// `find_in_path("x", …)` and the named program constants.
    fn started_programs() -> std::collections::BTreeSet<String> {
        let mut found = std::collections::BTreeSet::new();
        for (path, source) in production_sources() {
            // Test-only modules and files.
            let test_only = path.ends_with("toolcheck.rs")
                || path.ends_with("tests.rs")
                || path.components().any(|part| {
                    ["conformance", "stress", "tests"]
                        .contains(&&*part.as_os_str().to_string_lossy())
                });
            if test_only {
                continue;
            }
            for call in ["Command::new(\"", "find_in_path(\""] {
                for (at, _) in source.match_indices(call) {
                    let rest = &source[at + call.len()..];
                    found.insert(rest[..rest.find('"').expect("closing quote")].to_owned());
                }
            }
        }
        found
    }

    #[test]
    fn every_program_the_code_starts_is_listed() {
        // Not tools to install: the shell, and programs only tests outside a `mod tests` start.
        // (The updater starts pkexec and the package manager by absolute path, through
        // constants, only for package installs; its own notice says what is missing.)
        const NOT_LISTED: &[&str] = &["/bin/sh", "bash", "tail", "unshare"];
        let started = started_programs();
        for program in &started {
            assert!(
                NOT_LISTED.contains(&program.as_str())
                    || TOOLS.iter().any(|tool| tool.program == program),
                "{program} is started by the code but not in the tool check"
            );
        }
        // The other way round: each listed program (but the coding agents) is started
        // somewhere, by a literal name or through the module that names it.
        let sources = production_sources();
        for tool in TOOLS.iter().filter(|tool| tool.need != Need::Info) {
            let quoted = format!("\"{}\"", tool.program);
            assert!(
                sources
                    .iter()
                    .any(|(path, source)| !path.ends_with("toolcheck.rs")
                        && source.contains(&quoted)),
                "{} is listed but no code names it",
                tool.program
            );
        }
        for (program, module) in [
            ("ssh", include_str!("cockpit.rs")),
            ("tsh", include_str!("hosts/teleport.rs")),
            ("mosh", include_str!("conntype.rs")),
            ("telnet", include_str!("conntype.rs")),
            ("git", include_str!("git_info.rs")),
            ("xdg-open", include_str!("links.rs")),
            ("notify-send", include_str!("notify.rs")),
            ("gdbus", include_str!("portal.rs")),
            ("gsettings", include_str!("colors.rs")),
            ("less", include_str!("scrollback_io.rs")),
            ("minisign", include_str!("plugin_tool.rs")),
        ] {
            assert!(module.contains(&format!("\"{program}\"")), "{program}");
            assert!(
                TOOLS.iter().any(|tool| tool.program == program),
                "{program}"
            );
        }
    }

    fn fake_bin(names: &[&str]) -> TempDir {
        let dir = TempDir::new();
        for name in names {
            let file = dir.0.join(name);
            std::fs::write(&file, "#!/bin/false\n").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Not executable: does not count.
        let plain = dir.0.join("telnet");
        std::fs::write(&plain, "").unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
        dir
    }

    #[test]
    fn the_lookup_finds_only_executables_in_the_search_path() {
        let bin = fake_bin(&["mosh", "git", "claude"]);
        let empty = TempDir::new();
        let path = std::env::join_paths([empty.0.as_path(), bin.0.as_path()]).unwrap();
        let rows = check_in(Some(&path));
        assert_eq!(rows.len(), TOOLS.len());
        let found: Vec<&str> = rows
            .iter()
            .filter(|row| row.path.is_some())
            .map(|row| row.tool.program)
            .collect();
        assert_eq!(found, ["mosh", "git", "claude"]);
        let mosh = rows.iter().find(|row| row.tool.program == "mosh").unwrap();
        assert_eq!(mosh.path.as_deref(), Some(bin.0.join("mosh").as_path()));
        // A relative entry (the current folder) is never searched.
        assert!(check_in(Some(OsStr::new(".:bin")))
            .iter()
            .all(|row| row.path.is_none()));
        assert!(check_in(None).iter().all(|row| row.path.is_none()));
        let report = Report {
            rows,
            manager: Manager::Apt,
            home: None,
        };
        let needed = TOOLS.iter().filter(|tool| tool.need != Need::Info).count();
        assert_eq!(report.missing(), needed - 2, "claude does not count");
    }

    #[test]
    fn the_check_in_tests_finds_nothing() {
        let report = check_now();
        assert!(report.rows.iter().all(|row| row.path.is_none()));
        assert_eq!(report.home, None);
    }

    #[test]
    fn the_hint_names_the_package_of_the_distribution() {
        let mosh = TOOLS.iter().find(|tool| tool.program == "mosh").unwrap();
        let telnet = TOOLS.iter().find(|tool| tool.program == "telnet").unwrap();
        let ssh = TOOLS.iter().find(|tool| tool.program == "ssh").unwrap();
        assert_eq!(
            mosh.install_command(Manager::Apt).as_deref(),
            Some("sudo apt install mosh")
        );
        assert_eq!(
            ssh.install_command(Manager::Dnf).as_deref(),
            Some("sudo dnf install openssh-clients")
        );
        assert_eq!(
            telnet.install_command(Manager::Pacman).as_deref(),
            Some("sudo pacman -S inetutils")
        );
        let missing = Row {
            tool: mosh,
            path: None,
        };
        assert_eq!(
            missing.missing_hint(Manager::Apt).as_deref(),
            Some("Install with: sudo apt install mosh")
        );
        let found = Row {
            tool: mosh,
            path: Some(PathBuf::from("/usr/bin/mosh")),
        };
        assert_eq!(found.missing_hint(Manager::Apt), None);
        let tsh = TOOLS.iter().find(|tool| tool.program == "tsh").unwrap();
        let tsh = Row {
            tool: tsh,
            path: None,
        };
        assert!(tsh.missing_hint(Manager::Apt).unwrap().contains("Teleport"));
        let claude = TOOLS.iter().find(|tool| tool.program == "claude").unwrap();
        let claude = Row {
            tool: claude,
            path: None,
        };
        assert_eq!(claude.missing_hint(Manager::Dnf), None);
    }

    #[test]
    fn an_unknown_distribution_gets_a_neutral_hint_and_no_command() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let mosh = TOOLS.iter().find(|tool| tool.program == "mosh").unwrap();
        assert_eq!(mosh.install_command(Manager::Unknown), None);
        let missing = Row {
            tool: mosh,
            path: None,
        };
        let hint = missing.missing_hint(Manager::Unknown).unwrap();
        assert_eq!(hint, "Install it with your distribution's package manager.");
        assert!(!hint.contains("apt") && !hint.contains("sudo"));
        // A program no distribution packages still says where it comes from.
        let tsh = TOOLS.iter().find(|tool| tool.program == "tsh").unwrap();
        let tsh = Row {
            tool: tsh,
            path: None,
        };
        assert!(tsh
            .missing_hint(Manager::Unknown)
            .unwrap()
            .contains("Teleport"));
    }

    #[test]
    fn the_package_manager_comes_from_os_release() {
        for (text, manager) in [
            ("ID=ubuntu\nID_LIKE=debian\n", Manager::Apt),
            ("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", Manager::Apt),
            ("ID=fedora\n", Manager::Dnf),
            (
                "ID=\"almalinux\"\nID_LIKE=\"rhel centos fedora\"\n",
                Manager::Dnf,
            ),
            ("ID=arch\n", Manager::Pacman),
            ("ID=endeavouros\nID_LIKE=arch\n", Manager::Pacman),
            ("ID=nixos\n", Manager::Unknown),
            (
                "ID=opensuse-tumbleweed\nID_LIKE=\"opensuse suse\"\n",
                Manager::Unknown,
            ),
            ("ID=alpine\n", Manager::Unknown),
            ("", Manager::Unknown),
            ("garbage without equals", Manager::Unknown),
        ] {
            assert_eq!(Manager::of_os_release(text), manager, "{text}");
        }
    }

    #[test]
    fn a_path_in_the_home_folder_is_shown_with_a_tilde() {
        let tool = TOOLS.iter().find(|tool| tool.program == "claude").unwrap();
        let row = Row {
            tool,
            path: Some(PathBuf::from("/home/someone/.local/bin/claude")),
        };
        assert_eq!(
            row.shown_path(Some(Path::new("/home/someone"))).as_deref(),
            Some("~/.local/bin/claude")
        );
        assert_eq!(
            row.shown_path(None).as_deref(),
            Some("/home/someone/.local/bin/claude")
        );
        let missing = Row { tool, path: None };
        assert_eq!(missing.shown_path(None), None);
    }
}
