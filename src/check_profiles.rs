// SPDX-License-Identifier: GPL-3.0-or-later
//! Connection check profiles: STAND-IN of the profile engine (the real one, with data files,
//! vendor detection and output parsing, replaces this file). It holds exactly the items of the
//! contract between the framework (`checks.rs`, `checks_app.rs`) and the engine, and one small
//! built-in Linux profile, so the framework can be built and tested on its own.

/// How a checked item stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Unknown,
}

/// One checked item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub label: String,
    pub status: Status,
    pub detail: String,
}

/// A device no profile supports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub vendor: Option<String>,
    pub version: Option<String>,
    pub reason: String,
}

/// The result of one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub profile: String,
    pub vendor: String,
    pub version: Option<String>,
    pub items: Vec<Item>,
    pub unsupported: Option<Unsupported>,
}

/// What one command gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub stdout: String,
    pub exit: Option<i32>,
    pub timed_out: bool,
}

/// What the probe found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detected {
    Profile { id: String, version: Option<String> },
    Unsupported(Unsupported),
}

/// The loaded profiles.
#[derive(Debug)]
pub struct Profiles {
    _private: (),
}

const PROBE: &str = "uname -s";
const CHECKS: [(&str, &str, &str); 5] = [
    (
        "failed_units",
        "Failed systemd units",
        "systemctl --failed --no-legend --plain",
    ),
    ("load", "Load", "cat /proc/loadavg"),
    ("filesystems", "Full file systems", "df -P"),
    ("last_reboot", "Last reboot", "cat /proc/uptime"),
    ("updates", "Pending updates", "apt list --upgradable"),
];

impl Profiles {
    /// The built-in profiles and those of `user_dir`, with warnings about files left out.
    pub fn load(_user_dir: Option<&std::path::Path>) -> (Profiles, Vec<String>) {
        (Profiles { _private: () }, Vec::new())
    }

    /// Read-only commands that identify the device.
    pub fn probe_commands(&self) -> Vec<String> {
        vec![PROBE.to_owned()]
    }

    /// The profile of the device the probe answers come from.
    pub fn detect(&self, probe: &[(String, CommandOutput)]) -> Detected {
        let answer = probe
            .iter()
            .find(|(command, _)| command == PROBE)
            .map(|(_, output)| output.stdout.trim());
        match answer {
            Some("Linux") => Detected::Profile {
                id: "linux".to_owned(),
                version: None,
            },
            other => Detected::Unsupported(Unsupported {
                vendor: other.filter(|text| !text.is_empty()).map(str::to_owned),
                version: None,
                reason: "No profile knows this device.".to_owned(),
            }),
        }
    }

    /// `(key, label)` of the checks of profile `id`.
    pub fn checks(&self, id: &str) -> Vec<(String, String)> {
        if id != "linux" {
            return Vec::new();
        }
        CHECKS
            .iter()
            .map(|(key, label, _)| ((*key).to_owned(), (*label).to_owned()))
            .collect()
    }

    /// The commands of the enabled checks of profile `id`.
    pub fn commands(&self, id: &str, enabled: &dyn Fn(&str) -> bool) -> Vec<String> {
        if id != "linux" {
            return Vec::new();
        }
        CHECKS
            .iter()
            .filter(|(key, _, _)| enabled(key))
            .map(|(_, _, command)| (*command).to_owned())
            .collect()
    }

    /// The items of profile `id` from the outputs of its commands.
    pub fn evaluate(&self, id: &str, outputs: &[(String, CommandOutput)]) -> Report {
        let items = CHECKS
            .iter()
            .filter_map(|(key, label, command)| {
                let (_, output) = outputs.iter().find(|(run, _)| run == command)?;
                let (status, detail) = if output.timed_out || output.exit.is_none() {
                    (Status::Unknown, "no answer".to_owned())
                } else {
                    evaluate_one(key, output)
                };
                Some(Item {
                    key: (*key).to_owned(),
                    label: (*label).to_owned(),
                    status,
                    detail,
                })
            })
            .collect();
        Report {
            profile: id.to_owned(),
            vendor: "Linux".to_owned(),
            version: None,
            items,
            unsupported: None,
        }
    }
}

fn evaluate_one(key: &str, output: &CommandOutput) -> (Status, String) {
    let text = output.stdout.trim();
    match key {
        "failed_units" => {
            let count = text.lines().filter(|line| !line.trim().is_empty()).count();
            let status = if count == 0 { Status::Ok } else { Status::Bad };
            (status, format!("{count} failed"))
        }
        "load" => match text
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
        {
            Some(load) if load < 4.0 => (Status::Ok, format!("{load}")),
            Some(load) if load < 8.0 => (Status::Warn, format!("{load}")),
            Some(load) => (Status::Bad, format!("{load}")),
            None => (Status::Unknown, String::new()),
        },
        "filesystems" => {
            let fullest = text
                .lines()
                .skip(1)
                .filter_map(|line| {
                    line.split_whitespace()
                        .nth(4)?
                        .strip_suffix('%')?
                        .parse::<u32>()
                        .ok()
                })
                .max()
                .unwrap_or(0);
            let status = match fullest {
                0..=84 => Status::Ok,
                85..=94 => Status::Warn,
                _ => Status::Bad,
            };
            (status, format!("{fullest}%"))
        }
        "last_reboot" => match text
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
        {
            Some(seconds) => (
                Status::Ok,
                format!("{} days ago", (seconds / 86_400.0) as u64),
            ),
            None => (Status::Unknown, String::new()),
        },
        "updates" => {
            let count = text
                .lines()
                .filter(|line| line.contains("upgradable"))
                .count();
            let status = if count == 0 { Status::Ok } else { Status::Warn };
            (status, format!("{count} pending"))
        }
        _ => (Status::Unknown, String::new()),
    }
}

/// The read-only allow rules of commands (the framework calls it again before every run).
pub fn validate_command(cmd: &str) -> Result<(), String> {
    if cmd.is_empty() || cmd.len() > 256 {
        return Err("empty or too long".to_owned());
    }
    if cmd.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                ';' | '|'
                    | '&'
                    | '$'
                    | '`'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '\\'
                    | '\''
                    | '"'
                    | '*'
                    | '?'
                    | '~'
                    | '{'
                    | '}'
                    | '#'
                    | '!'
            )
    }) {
        return Err("characters a shell would read".to_owned());
    }
    let allowed = PROBE == cmd || CHECKS.iter().any(|(_, _, command)| *command == cmd);
    if allowed {
        Ok(())
    } else {
        Err("not a known read-only command".to_owned())
    }
}

/// The title and body of an enhancement issue for `unsupported`, without host data.
pub fn enhancement_issue(unsupported: &Unsupported) -> (String, String) {
    let vendor = unsupported.vendor.as_deref().unwrap_or("unknown vendor");
    let version = unsupported.version.as_deref().unwrap_or("unknown version");
    (
        format!("Connection checks: support {vendor}"),
        format!(
            "Please add a connection check profile.\n\nVendor: {vendor}\nVersion: {version}\nReason: {}\n",
            unsupported.reason
        ),
    )
}
