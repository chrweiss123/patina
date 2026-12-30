// SPDX-License-Identifier: GPL-3.0-or-later
//! Check profiles: how the connection checks recognise a device and read the output of their
//! read-only commands (see docs/check-profiles.md).
//!
//! A profile is a small TOML file (`format.rs`): an id and vendor, a probe command with a
//! pattern that recognises the device and captures its software version, the versions it
//! supports, and its checks (a read-only command and a rule that reads the output, `rules.rs`).
//! Built-in profiles are compiled in; files in `check-profiles/` next to the config file add
//! profiles or replace built-in ones with the same id.
//!
//! This module only reads text: it runs nothing. The runner asks for the probe commands, runs
//! them, lets [`Profiles::detect`] pick a profile, runs the commands of the enabled checks and
//! hands the outputs to [`Profiles::evaluate`]. Every command a profile names passed
//! [`validate_command`] when the profile was loaded; the runner checks it again before it runs
//! it.
//!
//! Trust: user profile files and device output are untrusted (sizes are bounded before
//! anything is read or allocated, patterns run on a linear engine with limits, nothing panics);
//! [`enhancement_issue`] puts no host data into what may leave the machine.

#[cfg(test)]
mod attack;
mod command;
mod format;
mod issue;
mod matcher;
mod rules;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use crate::i18n::{fill, tr};

pub use command::{validate_command, VYATTA_WRAPPER};
pub use issue::enhancement_issue;

use format::Profile;

/// Largest profile file that is read, in bytes.
pub const MAX_FILE_BYTES: u64 = 64 << 10;
/// Most user profile files that are read.
pub const MAX_USER_FILES: usize = 32;
/// Longest probe output that detection reads, in bytes.
const MAX_PROBE_BYTES: usize = 64 << 10;

/// The result of one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Ok,
    Warn,
    Bad,
    /// The output could not be read (no answer, an error, an output not understood).
    Unknown,
}

impl Status {
    /// How much attention it needs: Ok < Unknown < Warn < Bad.
    pub fn rank(self) -> u8 {
        match self {
            Status::Ok => 0,
            Status::Unknown => 1,
            Status::Warn => 2,
            Status::Bad => 3,
        }
    }
}

/// One line of a report.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The check's key (stable, for settings).
    pub key: String,
    /// The check's label, translated for the built-in ones.
    pub label: String,
    pub status: Status,
    /// What was found, one line, cut.
    pub detail: String,
}

/// Why a device is not supported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    /// The vendor, when a profile or the probe output named one Patina knows.
    pub vendor: Option<String>,
    /// The software version, when it was recognised (cleaned, see `issue::clean_version`).
    pub version: Option<String>,
    /// A sentence for the user.
    pub reason: String,
}

/// The result of all checks of one device.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub profile: String,
    pub vendor: String,
    /// The software version, when the probe output was among the outputs.
    pub version: Option<String>,
    pub items: Vec<Item>,
    pub unsupported: Option<Unsupported>,
}

/// What a command gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub stdout: String,
    /// The exit code; `None` when the device sent none (many network devices).
    pub exit: Option<i32>,
    pub timed_out: bool,
}

/// What [`Profiles::detect`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detected {
    Profile { id: String, version: Option<String> },
    Unsupported(Unsupported),
}

/// The built-in profiles, in the order they are tried: the probes that cost least on the
/// devices that do not answer them come first, and a more specific profile before a general
/// one with the same probe.
const BUILT_IN: &[(&str, &str)] = &[
    (
        "unifi-switch",
        include_str!("check_profiles/builtin/unifi-switch.toml"),
    ),
    ("vyos", include_str!("check_profiles/builtin/vyos.toml")),
    (
        "unifi-gateway",
        include_str!("check_profiles/builtin/unifi-gateway.toml"),
    ),
    (
        "linux-debian",
        include_str!("check_profiles/builtin/linux-debian.toml"),
    ),
    (
        "linux-rhel",
        include_str!("check_profiles/builtin/linux-rhel.toml"),
    ),
    ("linux", include_str!("check_profiles/builtin/linux.toml")),
    ("junos", include_str!("check_profiles/builtin/junos.toml")),
    (
        "cisco-nxos",
        include_str!("check_profiles/builtin/cisco-nxos.toml"),
    ),
    (
        "cisco-ios",
        include_str!("check_profiles/builtin/cisco-ios.toml"),
    ),
    (
        "aruba-cx",
        include_str!("check_profiles/builtin/aruba-cx.toml"),
    ),
    (
        "aruba-aoss",
        include_str!("check_profiles/builtin/aruba-aoss.toml"),
    ),
    (
        "hpe-comware",
        include_str!("check_profiles/builtin/hpe-comware.toml"),
    ),
];

/// The labels and detail templates of the built-in profiles: shown translated. (A user
/// profile's own texts are shown as written.)
const BUILT_IN_TEXTS: &[&str] = &[
    "Interfaces",
    "Interface errors",
    "Uptime",
    "Version",
    "Failed units",
    "Load per CPU",
    "File systems",
    "Last reboot",
    "Pending updates",
    "{value} per CPU",
    "{value} days ago",
    "{name}: {value} %",
    "{name}: {value} errors",
];

/// A text of a profile as it is shown: translated when it is one of the built-in ones.
fn shown(text: &str) -> String {
    BUILT_IN_TEXTS
        .iter()
        .find(|known| **known == text)
        .map_or_else(|| text.to_owned(), |known| tr(known).to_owned())
}

/// The loaded profiles, in the order detection tries them.
#[derive(Clone, Debug)]
pub struct Profiles {
    list: Vec<Profile>,
}

// The runner shows every check of a profile.
const _: () = assert!(format::MAX_CHECKS <= crate::checks::MAX_ITEMS);

// The runner shares the profiles with its worker threads.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Profiles>();
};

impl Profiles {
    /// The built-in profiles and those in `user_dir` (`*.toml`; a file whose id is that of a
    /// built-in profile replaces it in its place, new profiles are tried first, in the order of
    /// their file names). The warnings name the file and what was left out.
    pub fn load(user_dir: Option<&Path>) -> (Profiles, Vec<String>) {
        let mut warnings = Vec::new();
        let mut list: Vec<Profile> = BUILT_IN
            .iter()
            .filter_map(|(name, text)| match format::parse(text) {
                Ok((profile, _)) => Some(profile),
                Err(err) => {
                    // Tested; it cannot happen in a release.
                    warnings.push(format!("{name}: {err}"));
                    None
                }
            })
            .collect();
        let mut added: Vec<Profile> = Vec::new();
        if let Some(dir) = user_dir {
            for (name, path) in user_files(dir, &mut warnings) {
                let shown_name = format!("check-profiles/{name}");
                let text = match crate::config::read_bounded(&path, MAX_FILE_BYTES) {
                    Ok(Some(text)) => text,
                    Ok(None) => continue,
                    Err(err) => {
                        warnings.push(fill(
                            tr("{file}: cannot be read: {error}"),
                            &[
                                ("file", &shown_name),
                                (
                                    "error",
                                    &crate::cleantext::one_line_max(&err.to_string(), 120),
                                ),
                            ],
                        ));
                        continue;
                    }
                };
                let profile = match format::parse(&text) {
                    Ok((profile, problems)) => {
                        warnings.extend(
                            problems
                                .into_iter()
                                .map(|problem| format!("{shown_name}: {problem}")),
                        );
                        profile
                    }
                    Err(err) => {
                        warnings.push(fill(
                            tr("{file}: the profile is not used: {problem}"),
                            &[("file", &shown_name), ("problem", &err)],
                        ));
                        continue;
                    }
                };
                if added.iter().any(|p| p.id == profile.id) {
                    warnings.push(fill(
                        tr("{file}: another file already has the id “{id}”; this one is not used."),
                        &[("file", &shown_name), ("id", &profile.id)],
                    ));
                } else if let Some(slot) = list.iter_mut().find(|p| p.id == profile.id) {
                    *slot = profile.clone();
                    added.push(profile);
                } else {
                    added.push(profile);
                }
            }
        }
        let built_in_ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
        let mut ordered: Vec<Profile> = added
            .iter()
            .filter(|p| !built_in_ids.contains(&p.id.as_str()))
            .cloned()
            .collect();
        ordered.extend(list);
        // A probe of a device's command line (`show`, `display`) only after every probe a shell
        // answers, own profiles included: a Linux host is recognised before it would get one.
        ordered.sort_by_key(|profile| cli_command(&profile.probe));
        (Profiles { list: ordered }, warnings)
    }

    fn get(&self, id: &str) -> Option<&Profile> {
        self.list.iter().find(|p| p.id == id)
    }

    /// The ids of the profiles, in the order detection tries them.
    pub fn ids(&self) -> Vec<String> {
        self.list.iter().map(|p| p.id.clone()).collect()
    }

    /// The read-only commands that identify a device, in the order of the profiles. Run them
    /// in this order and call [`Profiles::detect`] with the outputs so far after each: once it
    /// gives a profile, the rest need not run.
    pub fn probe_commands(&self) -> Vec<String> {
        let mut commands: Vec<String> = Vec::new();
        for profile in &self.list {
            if !commands.contains(&profile.probe) {
                commands.push(profile.probe.clone());
            }
        }
        commands
    }

    /// The profile of the device whose probe outputs are `probe` (command, output). The
    /// profiles are tried in order; a profile whose probe is not among the outputs stops the
    /// search (an earlier profile must not lose against a later one only because its probe
    /// did not run yet), so with the outputs of the first probes it gives a profile only when
    /// that is certain. A profile that recognises the device but not a supported version gives
    /// `Unsupported` with the vendor and version.
    pub fn detect(&self, probe: &[(String, CommandOutput)]) -> Detected {
        self.detect_so_far(probe).unwrap_or_else(|| {
            Detected::Unsupported(Unsupported {
                vendor: None,
                version: None,
                reason: tr("Not all probe commands were run.").to_owned(),
            })
        })
    }

    /// [`Profiles::detect`] for a runner that runs the probes one by one: `None` while a probe
    /// that must be read first has not run yet (run the next one), otherwise the answer, which
    /// later probes cannot change.
    pub fn detect_so_far(&self, probe: &[(String, CommandOutput)]) -> Option<Detected> {
        for profile in &self.list {
            let (_, output) = probe
                .iter()
                .find(|(command, _)| *command == profile.probe)?;
            if output.timed_out {
                continue;
            }
            let lines = rules::lines(crate::cleantext::cut_bytes(&output.stdout, MAX_PROBE_BYTES));
            let Ok(detect) = matcher::compile(&profile.detect) else {
                continue;
            };
            let budget = matcher::Budget::new(matcher::OUTPUT_BUDGET);
            if !matches_some_line(&detect, &lines, &budget) {
                continue;
            }
            let version = version_of(profile, &lines);
            if profile.has_range() {
                let reason = match version.as_deref().map(|v| (v, format::parse_version(v))) {
                    Some((_, Some(parts))) if profile.supports(&parts) => None,
                    Some((version, _)) => Some(fill(
                        tr("{vendor} {version} is not among the versions the profile “{id}” supports ({range})."),
                        &[
                            ("vendor", &profile.vendor),
                            ("version", version),
                            ("id", &profile.id),
                            ("range", &profile.range_text),
                        ],
                    )),
                    None => Some(fill(
                        tr("The software version of this {vendor} device was not recognised."),
                        &[("vendor", &profile.vendor)],
                    )),
                };
                if let Some(reason) = reason {
                    return Some(Detected::Unsupported(Unsupported {
                        vendor: Some(profile.vendor.clone()),
                        version,
                        reason,
                    }));
                }
            }
            return Some(Detected::Profile {
                id: profile.id.clone(),
                version,
            });
        }
        let answered: Vec<&str> = probe
            .iter()
            .filter(|(_, output)| !output.timed_out && !output.stdout.trim().is_empty())
            .map(|(_, output)| crate::cleantext::cut_bytes(&output.stdout, MAX_PROBE_BYTES))
            .collect();
        if answered.is_empty() {
            return Some(Detected::Unsupported(Unsupported {
                vendor: None,
                version: None,
                reason: tr("The device did not answer the probe commands.").to_owned(),
            }));
        }
        let vendor = answered.iter().find_map(|text| issue::guess_vendor(text));
        let version = vendor.and_then(|_| answered.iter().find_map(|text| guess_version(text)));
        Some(Detected::Unsupported(Unsupported {
            vendor: vendor.map(str::to_owned),
            version,
            reason: tr("No check profile recognises this device.").to_owned(),
        }))
    }

    /// The checks of profile `id`: (key, label), for the settings.
    pub fn checks(&self, id: &str) -> Vec<(String, String)> {
        self.get(id)
            .map(|profile| {
                profile
                    .checks
                    .iter()
                    .map(|check| (check.key.clone(), shown(&check.label)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The checks of profile `id`: (key, command), so a runner can tell for each check what
    /// became of its command.
    pub fn check_commands(&self, id: &str) -> Vec<(String, String)> {
        self.get(id)
            .map(|profile| {
                profile
                    .checks
                    .iter()
                    .map(|check| (check.key.clone(), check.command.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The commands of the checks of profile `id` whose key `enabled` accepts, each once.
    pub fn commands(&self, id: &str, enabled: &dyn Fn(&str) -> bool) -> Vec<String> {
        let mut commands: Vec<String> = Vec::new();
        for check in self.get(id).into_iter().flat_map(|p| &p.checks) {
            if enabled(&check.key) && !commands.contains(&check.command) {
                commands.push(check.command.clone());
            }
        }
        commands
    }

    /// The report of profile `id` from the outputs of its commands (command, output). A check
    /// whose command is not among the outputs (it was not enabled) is left out.
    pub fn evaluate(&self, id: &str, outputs: &[(String, CommandOutput)]) -> Report {
        let Some(profile) = self.get(id) else {
            return Report {
                profile: id.to_owned(),
                vendor: String::new(),
                version: None,
                items: Vec::new(),
                unsupported: Some(Unsupported {
                    vendor: None,
                    version: None,
                    reason: tr("This check profile does not exist (any more).").to_owned(),
                }),
            };
        };
        let output_of = |command: &str| {
            outputs
                .iter()
                .find(|(c, _)| c == command)
                .map(|(_, output)| output)
        };
        let items = profile
            .checks
            .iter()
            .filter_map(|check| {
                output_of(&check.command).map(|output| rules::evaluate(check, output))
            })
            .collect();
        let version = output_of(&profile.probe)
            .filter(|output| !output.timed_out)
            .and_then(|output| {
                version_of(
                    profile,
                    &rules::lines(crate::cleantext::cut_bytes(&output.stdout, MAX_PROBE_BYTES)),
                )
            });
        Report {
            profile: profile.id.clone(),
            vendor: profile.vendor.clone(),
            version,
            items,
            unsupported: None,
        }
    }
}

/// Whether `command` is one of a network device's command line (`show …`, `display …`), which
/// a host with a shell does not know.
pub fn cli_command(command: &str) -> bool {
    matches!(command.split(' ').next(), Some("show" | "display"))
}

/// The `*.toml` files of `dir` (not hidden, regular files), sorted by name, at most
/// [`MAX_USER_FILES`].
fn user_files(dir: &Path, warnings: &mut Vec<String>) -> Vec<(String, PathBuf)> {
    let read = match std::fs::read_dir(dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            warnings.push(fill(
                tr("check-profiles: the folder cannot be read: {error}"),
                &[(
                    "error",
                    &crate::cleantext::one_line_max(&err.to_string(), 120),
                )],
            ));
            return Vec::new();
        }
        Ok(read) => read,
    };
    let mut files: Vec<(String, PathBuf)> = read
        .flatten()
        .take(MAX_USER_FILES * 20)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let stem = name.strip_suffix(".toml")?;
            let path = entry.path();
            // A link is followed (profiles may live in a dotfiles repository); what it points
            // to must be a regular file, and `read_bounded` checks that again on the open file.
            let usable = !stem.is_empty()
                && !name.starts_with('.')
                && name.chars().count() <= 64
                && !name.chars().any(crate::cleantext::is_hidden)
                && path.is_file();
            usable.then(|| (name.clone(), path))
        })
        .collect();
    files.sort();
    if files.len() > MAX_USER_FILES {
        warnings.push(fill(
            tr("check-profiles: more than {count} files; the later ones are not read."),
            &[("count", &MAX_USER_FILES.to_string())],
        ));
        files.truncate(MAX_USER_FILES);
    }
    files
}

fn matches_some_line(pattern: &matcher::Pattern, lines: &[&str], budget: &matcher::Budget) -> bool {
    for line in lines {
        if budget.spent() {
            return false;
        }
        if pattern.is_match(line) {
            return true;
        }
    }
    false
}

/// The version of `profile` in the probe output `lines`: group `version` (or the first group)
/// of the version pattern, cleaned.
fn version_of(profile: &Profile, lines: &[&str]) -> Option<String> {
    let pattern = matcher::compile(profile.version.as_deref()?).ok()?;
    let budget = matcher::Budget::new(matcher::OUTPUT_BUDGET);
    for line in lines {
        if budget.spent() {
            return None;
        }
        if let Some(found) = pattern.find(line) {
            let raw = found.group("version").or_else(|| {
                (pattern.group_count() > 0)
                    .then(|| found.index(1))
                    .flatten()
            })?;
            return issue::clean_version(raw);
        }
    }
    None
}

/// A version in the output of a device no profile knows (`Software image version: 4.30.1F`,
/// `Version 7.2.5`): a line that also says "software" first, then any line.
fn guess_version(text: &str) -> Option<String> {
    let pattern = matcher::compile(
        r"(?i)\bversion\s*:?\s*v?(?P<version>[0-9]+(?:\.[0-9]+)+[A-Za-z0-9.()-]*)",
    )
    .ok()?;
    let lines = rules::lines(text);
    let lines = &lines[..lines.len().min(200)];
    let software = lines
        .iter()
        .filter(|line| line.to_ascii_lowercase().contains("software"));
    software.chain(lines.iter()).find_map(|line| {
        pattern
            .find(line)
            .and_then(|f| f.group("version").and_then(issue::clean_version))
    })
}
