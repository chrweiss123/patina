// SPDX-License-Identifier: GPL-3.0-or-later
//! "Report a problem" on the General page: a diagnostic report for a bug report, put together
//! from the version, the package type, the system, the desktop (Wayland or X11), the output of
//! `patina --check-config` and the last log lines. Everything but the version and the package
//! type is cleaned before it is shown: home folders become `~`, and host names, user names, IP
//! and e-mail addresses, tokens and passwords are replaced (the evidence redaction, with this
//! computer's name and the user's name as known names).
//!
//! The user sees the report first and ticks what goes along. Then it can be copied, saved as a
//! file (never over an existing one) or opened as a prefilled GitHub issue in the browser (the
//! usual way Patina opens links); a report too long for a link gets a short issue text that asks
//! to attach the saved file. Nothing is sent by Patina. "Open log folder" opens the state folder
//! with the log files in the file manager.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use iced::widget::{column, container, row, scrollable};
use iced::{Alignment, Element, Length};

use crate::i18n::{fill, tr};
use crate::modules::case::evidence::redact::{compile_custom, Category, Options, Redactor};
use crate::settings_pages::{button_of, field, muted, tick};
use crate::settings_ui::Message;
use crate::theme::ButtonKind;
use crate::ui::{self, Name};

/// How many of the newest log lines go along.
pub const LOG_LINES: usize = 200;
/// Where a new issue is opened.
pub const ISSUE_URL: &str = "https://github.com/chrweiss123/patina/issues/new";
/// The longest issue link: Patina opens no longer link (`links::validate_link`).
const MAX_ISSUE_URL: usize = 2000;
/// The most of the output of `--check-config` kept.
#[cfg_attr(
    test,
    allow(dead_code, reason = "tests never collect from the real system")
)]
const MAX_CHECK_BYTES: u64 = 32 << 10;
/// How long `--check-config` may run.
#[cfg_attr(
    test,
    allow(dead_code, reason = "tests never collect from the real system")
)]
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// The parts of a report, cleaned.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    /// `3.2.0 (release, x86_64-linux)`.
    pub version: String,
    /// How Patina was installed (`updater::InstallKind::label`).
    pub package: String,
    /// Kernel and distribution.
    pub system: String,
    /// `GNOME · Wayland`.
    pub desktop: String,
    /// The output of `patina --check-config`.
    pub check: String,
    /// The newest log lines.
    pub log: Vec<String>,
}

/// A part the user can leave out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    System,
    Check,
    Log,
}

/// What the card and the application send.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// "Create diagnostic report …".
    Create,
    /// "Open log folder".
    OpenLogFolder,
    Toggle(Part),
    Copy,
    /// The path to save to was edited.
    Path(String),
    Save,
    /// "Open issue on GitHub".
    OpenIssue,
    Close,
    /// The parts were collected and cleaned.
    Collected(Parts),
    /// Saving ended (the file's name, or why not).
    Saved(Result<String, String>),
    /// Opening the log folder ended (`false`: it could not be opened).
    FolderOpened(bool),
}

/// A line below the report: what the last action did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Done(String),
    Failed(String),
}

/// The report the user looks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub parts: Parts,
    pub system: bool,
    pub check: bool,
    pub log: bool,
    /// The report as it goes along (made again when a tick changes).
    pub text: String,
    /// The file to save to.
    pub path: String,
}

impl Draft {
    pub fn new(parts: Parts, path: String) -> Self {
        let mut draft = Draft {
            parts,
            system: true,
            check: true,
            log: true,
            text: String::new(),
            path,
        };
        draft.text = draft.compose();
        draft
    }

    pub fn toggle(&mut self, part: Part) {
        match part {
            Part::System => self.system = !self.system,
            Part::Check => self.check = !self.check,
            Part::Log => self.log = !self.log,
        }
        self.text = self.compose();
    }

    /// The report text with the ticked parts (English: it goes to the issue tracker).
    pub fn compose(&self) -> String {
        let p = &self.parts;
        let mut out = format!(
            "Patina diagnostic report\n\nVersion: {}\nPackage: {}\n",
            p.version, p.package
        );
        if self.system {
            out += &format!("System: {}\nDesktop: {}\n", p.system, p.desktop);
        }
        if self.check {
            out += "\n## patina --check-config\n\n";
            out += p.check.trim_end();
            out.push('\n');
        }
        if self.log {
            out += &format!("\n## Last {} log lines\n\n", p.log.len());
            for line in &p.log {
                out += line;
                out.push('\n');
            }
        }
        out
    }
}

/// The state of the card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The parts are being collected.
    pub busy: bool,
    pub draft: Option<Draft>,
    pub status: Option<Status>,
}

impl State {
    /// The settings open: an old report is not shown again.
    pub fn dialog_opened(&mut self) {
        if !self.busy {
            self.draft = None;
            self.status = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Cleaning
// ---------------------------------------------------------------------------

/// What identifies this user and computer, to mask it in the report.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub home: Option<String>,
    /// The home folder with links resolved (the log may name either).
    pub home_real: Option<String>,
    pub user: Option<String>,
    pub host: Option<String>,
    /// The host and user names Patina knows besides this computer's (inventory, tunnels, the
    /// open case: the names presentation mode masks), so short names such as `nas.lan` or
    /// `prod-db` are masked too.
    pub hosts: Vec<String>,
    pub users: Vec<String>,
    /// The user's own redaction patterns (`recording.redact_patterns`).
    pub patterns: Vec<String>,
}

impl Known {
    /// This user and computer.
    #[cfg_attr(
        test,
        allow(dead_code, reason = "tests never collect from the real system")
    )]
    pub fn current() -> Self {
        let user = ["USER", "LOGNAME"]
            .iter()
            .find_map(|name| std::env::var(name).ok())
            .filter(|user| !user.is_empty());
        let host =
            Some(crate::snippet_scope::local_hostname().to_owned()).filter(|h| !h.is_empty());
        let home = std::env::var("HOME").ok();
        Known {
            home_real: home
                .as_deref()
                .and_then(|home| std::fs::canonicalize(home).ok())
                .map(|path| path.to_string_lossy().into_owned()),
            home,
            user,
            host,
            ..Known::default()
        }
    }
}

/// Own user and host names of at least this many characters are masked inside longer words too
/// (`alice-laptop`, `/mnt/alice-backup`, a kernel build named after the user); shorter ones are
/// real words (`ann`, `bob`) and only masked as whole names.
const EMBEDDED_MIN_CHARS: usize = 5;
/// The same for the other names Patina knows (saved lists, ssh config): more characters, as such
/// a list may hold a name that is a word (`deploy` in `deployment`).
const EMBEDDED_LISTED_MIN_CHARS: usize = 8;

/// What the report masks besides the evidence redaction: hardware and machine ids, host names
/// the redaction's pattern does not see (underscores, private and non-ASCII names), secrets in
/// the query of a link and serial numbers. Each find becomes `[REDACTED]`.
const EXTRA_PATTERNS: [&str; 11] = [
    // MAC addresses (`aa:bb:cc:dd:ee:ff`, `aa-bb-…`, `aabb.ccdd.eeff`).
    r"\b[0-9A-Fa-f]{2}(?:[:-][0-9A-Fa-f]{2}){5}\b",
    r"\b[0-9A-Fa-f]{4}(?:\.[0-9A-Fa-f]{4}){2}\b",
    // UUIDs (partitions, boot and network ids) and long hex ids (`/etc/machine-id`).
    r"\b[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\b",
    r"\b[0-9A-Fa-f]{32,}\b",
    // Serial numbers and asset tags as a tool prints them (`Serial Number: XYZ`).
    r"(?i)\b(?:serial(?:[ _-]?(?:number|no))?|service[ _-]?tag|asset[ _-]?tag|s/n)\b[ \t]*[:=#][ \t]*\S+",
    // Private names (`nas.lan`, `printer.local`), names with an underscore, punycode.
    r"\b[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*\.(?:local|lan|home|internal|intranet|corp|localdomain|private|home\.arpa)\b",
    r"\b(?:[A-Za-z0-9-]+\.)*[A-Za-z0-9-]*_[A-Za-z0-9_-]*(?:\.[A-Za-z0-9_-]+){2,}\b",
    r"\b(?:[A-Za-z0-9_-]+\.)*xn--[A-Za-z0-9-]+(?:\.[A-Za-z0-9_-]+)*\b",
    // Dotted names with a letter beyond ASCII (`büro.example.de`).
    r"(?:[A-Za-z0-9_-]+\.)*[\p{L}\p{N}_-]*[^\x00-\x7F][\p{L}\p{N}_-]*(?:\.[\p{L}\p{N}_-]+)+",
    // A long value in the query of a link (keys, signatures, sessions under any name).
    r"[?&][A-Za-z0-9_.-]+=[A-Za-z0-9_%.+/~=-]{20,}",
    // A WireGuard key, the fingerprint of an ssh key and the base64 of an ssh public key.
    r"[A-Za-z0-9+/]{43}=|\b(?:SHA256|MD5):[A-Za-z0-9+/=:]{16,}|\bAAAA[BCE][A-Za-z0-9+/]{30,}={0,2}",
];

/// Cleans the parts of one report: the same value gets the same placeholder in all of them.
pub struct Cleaner {
    homes: Vec<String>,
    /// Names that are masked inside longer words too, and what replaces them.
    embedded: Vec<(Vec<String>, &'static str)>,
    redactor: Redactor,
}

impl Cleaner {
    pub fn new(known: &Known) -> Self {
        let mut custom = compile_custom(&EXTRA_PATTERNS.map(str::to_owned)).0;
        custom.extend(compile_custom(&known.patterns).0);
        let redactor = Redactor::new(Options {
            categories: [
                Category::Ip,
                Category::Host,
                Category::User,
                Category::Secret,
                Category::Email,
                Category::Custom,
            ]
            .into_iter()
            .collect(),
            custom,
            known_hosts: known.host.iter().chain(&known.hosts).cloned().collect(),
            known_users: known.user.iter().chain(&known.users).cloned().collect(),
        });
        let host = known.host.as_deref().unwrap_or_default().trim();
        let long = |names: &[String], min: usize| -> Vec<String> {
            names
                .iter()
                .map(|name| name.trim().to_owned())
                .filter(|name| name.chars().count() >= min)
                .collect()
        };
        let mut users = long(
            &known.user.iter().cloned().collect::<Vec<_>>(),
            EMBEDDED_MIN_CHARS,
        );
        users.extend(long(&known.users, EMBEDDED_LISTED_MIN_CHARS));
        // `workbox` of `workbox.example.net` too.
        let own_host = [
            host.to_owned(),
            host.split('.').next().unwrap_or_default().to_owned(),
        ];
        let mut hosts = long(&own_host, EMBEDDED_MIN_CHARS);
        hosts.extend(long(&known.hosts, EMBEDDED_LISTED_MIN_CHARS));
        let embedded = vec![(users, "[USER]"), (hosts, "[HOST]")];
        Cleaner {
            homes: known.home.iter().chain(&known.home_real).cloned().collect(),
            embedded,
            redactor,
        }
    }

    /// `text` with the home folder as `~`, own folders hidden, without control characters (escape
    /// sequences) and with host and user names, addresses and secrets replaced; the values of the
    /// unlocked vault too.
    pub fn clean(&mut self, text: &str) -> String {
        // Hidden characters go first, so none can split a name or a path.
        let mut plain: String = text
            .chars()
            .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
            .filter(|c| !crate::cleantext::is_invisible_format(*c))
            .collect();
        // The vault's values before the rest: a mask below that takes a part of one (the user
        // name in `mira.kovac-2024`) would leave the rest of the value in the report.
        crate::modules::secrets::vault::mask::redact_in_place(&mut plain);
        let home = self.homes.iter().fold(plain, |text, home| {
            crate::logging::strip_home(&text, Some(home))
        });
        let mut masked = hide_paths(&home);
        for (names, mask) in &self.embedded {
            let mut out = String::with_capacity(masked.len());
            let mut at = 0;
            for range in crate::modules::case::evidence::redact::embedded_names(&masked, names) {
                out += &masked[at..range.start];
                out += mask;
                at = range.end;
            }
            out += &masked[at..];
            masked = out;
        }
        let mut out = mask_two_label_names(&self.redactor.text(&masked));
        crate::modules::secrets::vault::mask::redact_in_place(&mut out);
        out
    }
}

/// The top-level domains of two-label names (`acme.com`) that are masked; a file extension that is
/// also a domain (`.rs`, `.sh`, `.py`, `.md`, `.pl`) is not in the list.
const TWO_LABEL_TLDS: [&str; 34] = [
    "com", "net", "org", "de", "eu", "io", "co", "uk", "fr", "nl", "ch", "at", "info", "biz",
    "edu", "gov", "app", "dev", "cloud", "tech", "online", "site", "xyz", "ru", "cn", "jp", "us",
    "ca", "au", "it", "es", "se", "no", "dk",
];
/// Names that stay: the documentation names and the places Patina itself names.
const PUBLIC_NAMES: [&str; 6] = [
    "example.com",
    "example.org",
    "example.net",
    "github.com",
    "githubusercontent.com",
    "patina-cli.eu",
];

/// Masks names of two labels (`acme.com`, `corp.de`): the redaction takes names of three labels
/// and more, and a domain of the user's work is as telling as a host. Words that only look like
/// one (`patina.log`, `main.rs`) stay, as do [`PUBLIC_NAMES`].
fn mask_two_label_names(text: &str) -> String {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let start = rest.find(in_name).unwrap_or(rest.len());
        out += &rest[..start];
        rest = &rest[start..];
        let len = rest.find(|c: char| !in_name(c)).unwrap_or(rest.len());
        let run = &rest[..len];
        let name = run.trim_end_matches(['.', '-']);
        let masked = match name.split_once('.') {
            Some((first, last)) => {
                !first.is_empty()
                    && !last.contains('.')
                    && TWO_LABEL_TLDS
                        .iter()
                        .any(|tld| tld.eq_ignore_ascii_case(last))
                    && !PUBLIC_NAMES
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(name))
            }
            None => false,
        };
        if masked {
            out += "[REDACTED]";
            out += &run[name.len()..];
        } else {
            out += run;
        }
        rest = &rest[len..];
    }
    out
}

/// The folders of the home that tell what the user works on are hidden: `~/projects/acme/x`
/// becomes `~/[path]`, and so do paths on the places data lives (`/mnt/…`, `/media/…`, other
/// users' homes). The hidden folders Patina and the desktop keep their files in stay
/// (`~/.config/patina/settings.toml`), other hidden ones lose what follows them (`~/.ssh/[path]`).
fn hide_paths(text: &str) -> String {
    const PLACES: [&str; 9] = [
        "/mnt/",
        "/media/",
        "/run/media/",
        "/srv/",
        "/data/",
        "/home/",
        "/var/home/",
        "/root/",
        "/Users/",
    ];
    const KEPT: [&str; 4] = [".config", ".local", ".cache", ".var"];
    // Where a site, a customer or a project has a folder of its own: only that folder is
    // hidden, the rest of the path stays (`/opt/[path]/bin`), except the places of the system
    // and of Patina.
    const SHALLOW: [&str; 4] = ["/opt/", "/var/www/", "/var/lib/", "/tmp/"];
    const SHALLOW_KEPT: [&str; 10] = [
        "patina",
        "flatpak",
        "snapd",
        "dpkg",
        "pacman",
        "rpm",
        "systemd",
        "dbus",
        "apt",
        "NetworkManager",
    ];
    let on_path = |c: char| c.is_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | '~');
    let ends = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';' | '|'
            )
    };
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let starts = before.is_none_or(|c| !on_path(c)) || text[..at].ends_with("file://");
        let place = starts
            .then(|| {
                PLACES
                    .iter()
                    .chain(&SHALLOW)
                    .find(|place| rest.starts_with(**place))
                    .copied()
                    .or_else(|| rest.starts_with("~/").then_some("~/"))
            })
            .flatten();
        let Some(place) = place else {
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            at += c.len_utf8().max(1);
            continue;
        };
        // A quoted path runs to the closing quote of its line (it may hold blanks); without
        // one it ends as an unquoted path does, not at a quote of a later line.
        let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
        let end = before
            .filter(|c| matches!(c, '"' | '\''))
            .and_then(|quote| line.find(quote))
            .or_else(|| rest.find(ends))
            .unwrap_or(rest.len());
        let path = &rest[place.len()..end];
        let first = path.split('/').next().unwrap_or_default();
        if first.is_empty() {
            out += place;
            at += place.len();
        } else if SHALLOW.contains(&place) {
            if first.starts_with('.') || SHALLOW_KEPT.contains(&first) {
                out += &rest[..end];
            } else {
                out += place;
                out += "[path]";
                out += &rest[place.len() + first.len()..end];
            }
            at += end;
        } else if place == "~/" && KEPT.contains(&first) {
            out += &rest[..end];
            at += end;
        } else if place == "~/" && first.starts_with('.') {
            out += &format!("~/{first}/[path]");
            at += end;
        } else {
            out += place;
            out += "[path]";
            at += end;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Collecting (on a background thread)
// ---------------------------------------------------------------------------

/// `GNOME · Wayland` from the desktop variables.
pub fn desktop_of(current_desktop: Option<&str>, wayland: bool, x11: bool) -> String {
    let desktop = current_desktop
        .map(|name| crate::cleantext::one_line_max(name, 60))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "unknown desktop".to_owned());
    let session = if wayland {
        "Wayland"
    } else if x11 {
        "X11"
    } else {
        "unknown display server"
    };
    format!("{desktop} · {session}")
}

/// The newest `max` lines of the log files in `dir` (the newest rotated file, then the current).
pub fn log_tail(dir: &Path, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for name in [
        format!("{}.1", crate::logging::FILE_NAME),
        crate::logging::FILE_NAME.to_owned(),
    ] {
        if let Ok(bytes) =
            crate::config::read_capped_to(&dir.join(name), crate::logging::MAX_FILE_BYTES)
        {
            lines.extend(String::from_utf8_lossy(&bytes).lines().map(str::to_owned));
        }
    }
    let skip = lines.len().saturating_sub(max);
    lines.split_off(skip)
}

/// The output of `patina --check-config` of this very program (run without a shell, with a
/// time limit; the check changes no file).
#[cfg_attr(
    test,
    allow(dead_code, reason = "tests never collect from the real system")
)]
fn check_config_output() -> String {
    let failed = |why: String| format!("(patina --check-config could not be run: {why})");
    // Not `current_exe()`: after a package upgrade that names a file that is gone (`… (deleted)`).
    let mut child = match Command::new("/proc/self/exe")
        .arg("--check-config")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => return failed(err.to_string()),
    };
    let read = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(stream) = stream {
                let _ = stream.take(MAX_CHECK_BYTES).read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let end = Instant::now() + CHECK_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let mut out = stdout.join().unwrap_or_default();
    out += &stderr.join().unwrap_or_default();
    match status {
        Some(_) => out,
        None => out + "\n(stopped after 20 seconds)\n",
    }
}

/// Collects and cleans the parts of a report (reads files and runs `--check-config`: never on
/// the thread of the interface).
#[cfg_attr(
    test,
    allow(dead_code, reason = "tests never collect from the real system")
)]
pub fn collect(names: Known) -> Parts {
    let platform = crate::crashlog::Platform::current();
    // The saved lists and `~/.ssh/config` are masked whether or not presentation mode is on.
    let (mut hosts, mut users) = crate::inventory_lists::stored_names();
    hosts.extend(names.hosts);
    users.extend(names.users);
    let mut cleaner = Cleaner::new(&Known {
        hosts,
        users,
        patterns: names.patterns,
        ..Known::current()
    });
    let desktop = desktop_of(
        std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
        crate::startup::on_wayland(),
        std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty()),
    );
    let log = crate::logging::state_dir()
        .map(|dir| log_tail(&dir, LOG_LINES))
        .unwrap_or_default();
    let log = cleaner.clean(&log.join("\n"));
    Parts {
        version: format!(
            "{} ({}, {})",
            platform.version, platform.build, platform.target
        ),
        package: crate::updater::detect_kind().label().to_owned(),
        system: cleaner.clean(&platform.system),
        desktop: cleaner.clean(&desktop),
        check: cleaner.clean(&check_config_output()),
        log: log.lines().map(str::to_owned).collect(),
    }
}

/// Where "Save as file" suggests to save: `~/patina-report-<time>.txt`.
pub fn default_path(now: u64) -> String {
    format!("~/patina-report-{}.txt", crate::logging::file_stamp(now))
}

// ---------------------------------------------------------------------------
// The issue link
// ---------------------------------------------------------------------------

/// `text` for a query value: everything but the unreserved characters percent-encoded.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn issue_link(title: &str, body: &str) -> String {
    format!("{ISSUE_URL}?title={}&body={}", encode(title), encode(body))
}

/// The link of a new issue with `report` in its text. A report too long for a link gets a short
/// text that asks to attach the saved file instead (`true`).
pub fn issue_url(parts: &Parts, report: &str) -> (String, bool) {
    let title = format!("Problem report (Patina {})", parts.version);
    let intro = "**What happened?**\n\n<!-- What did you do, what did you expect, what happened instead? -->\n\n";
    let full = format!("{intro}**Diagnostic report**\n\n```text\n{report}```\n");
    let url = issue_link(&title, &full);
    if url.len() <= MAX_ISSUE_URL {
        return (url, false);
    }
    let short = format!(
        "{intro}**Diagnostic report**\n\nVersion: {}\nPackage: {}\n\nThe full report is too long for a link: please attach the saved report file to this issue.\n",
        parts.version, parts.package
    );
    (issue_link(&title, &short), true)
}

/// The `file://` address of a folder (for the file manager).
pub fn folder_url(dir: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &byte in dir.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------

fn send(message: Msg) -> Message {
    Message::Report(message)
}

/// The "Report a problem" card of the General page.
pub fn card<'a>(state: &'a State) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let side = crate::theme::dim::scaled(44.0);
    let mark = container(ui::icon(Name::Info, 22.0, c.warning.text))
        .width(side)
        .height(side)
        .center_x(side)
        .center_y(side)
        .style(ui::boxed(
            c.warning.soft,
            c.warning.soft,
            0.0,
            look.radius.l,
        ));
    let text = column![
        ui::label(tr("Report a problem"), look.font.heading, c.text).font(crate::fonts::UI_SEMIBOLD),
        ui::label(
            tr("Creates a diagnostic report (version, system, configuration check, last log lines, cleaned). You see it first and decide what goes along; then a prefilled issue opens on GitHub. Nothing is sent automatically."),
            look.font.body,
            c.muted,
        ),
    ]
    .spacing(look.space.xxs)
    .width(Length::Fill);
    let create_label = if state.busy {
        tr("Collecting …")
    } else {
        tr("Create diagnostic report …")
    };
    let head = row![
        mark,
        text,
        button_of(
            tr("Open log folder"),
            ButtonKind::Secondary,
            Some(send(Msg::OpenLogFolder))
        ),
        button_of(
            create_label,
            ButtonKind::Primary,
            (!state.busy && state.draft.is_none()).then_some(send(Msg::Create)),
        ),
    ]
    .spacing(look.space.l)
    .align_y(Alignment::Center);
    let mut rows: Vec<Element<'a, Message>> = vec![head.into()];
    if let Some(draft) = &state.draft {
        rows.push(preview(draft));
    }
    if let Some(status) = &state.status {
        rows.push(match status {
            Status::Done(text) => ui::Notice::new(ui::Severity::Success, text.clone()).into(),
            Status::Failed(text) => ui::Notice::new(ui::Severity::Error, text.clone()).into(),
        });
    }
    container(column(rows).spacing(look.space.l))
        .padding(look.space.xl)
        .width(Length::Fill)
        .style(ui::boxed(c.card, c.border, 1.0, look.radius.xl))
        .into()
}

/// The report with its ticks and actions.
fn preview<'a>(draft: &'a Draft) -> Element<'a, Message> {
    let look = ui::tokens();
    let ticks = row![
        tick(tr("System and desktop"), draft.system, |_| send(
            Msg::Toggle(Part::System)
        )),
        tick(
            tr("Configuration check (patina --check-config)"),
            draft.check,
            |_| send(Msg::Toggle(Part::Check))
        ),
        tick(
            &fill(
                tr("Last {count} log lines"),
                &[("count", &draft.parts.log.len().to_string())]
            ),
            draft.log,
            |_| send(Msg::Toggle(Part::Log))
        ),
    ]
    .spacing(look.space.l)
    .wrap();
    let text = crate::present_view::text(draft.text.as_str())
        .font(crate::fonts::TERMINAL_FONT)
        .size(look.font.small);
    let shown = container(
        scrollable(container(text).padding(look.space.m).width(Length::Fill))
            .height(Length::Fixed(crate::theme::dim::scaled(240.0))),
    )
    .width(Length::Fill)
    .style(ui::boxed(look.c.inset, look.c.border, 1.0, look.radius.m));
    let actions = row![
        button_of(tr("Copy"), ButtonKind::Secondary, Some(send(Msg::Copy))),
        field(
            "report-path",
            "",
            &draft.path,
            |path| send(Msg::Path(path)),
            Length::Fill,
        ),
        button_of(
            tr("Save as file"),
            ButtonKind::Secondary,
            Some(send(Msg::Save))
        ),
        button_of(
            tr("Open issue on GitHub"),
            ButtonKind::Primary,
            Some(send(Msg::OpenIssue))
        ),
        button_of(tr("Close"), ButtonKind::Secondary, Some(send(Msg::Close))),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    column![
        muted(tr("Version and package type always go along. Home folders, host and user names, addresses and secrets are masked. Check the text before you share it.").to_owned()),
        ticks,
        shown,
        actions,
    ]
    .spacing(look.space.m)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Known {
        Known {
            home: Some("/home/alice".into()),
            user: Some("alice".into()),
            host: Some("workbox".into()),
            ..Known::default()
        }
    }

    #[test]
    fn short_names_patinas_lists_know_and_own_patterns_are_masked_too() {
        let mut cleaner = Cleaner::new(&Known {
            hosts: vec!["nas.lan".into(), "prod-db".into()],
            users: vec!["deploy".into()],
            patterns: vec!["TICKET-[0-9]+".into()],
            ..known()
        });
        let cleaned = cleaner
            .clean("ssh deploy@prod-db failed; backup on nas.lan; see TICKET-4711; local workbox");
        for leak in ["deploy", "prod-db", "nas.lan", "TICKET-4711", "workbox"] {
            assert!(!cleaned.contains(leak), "{leak} leaks: {cleaned}");
        }
    }

    /// A synthetic identity: nothing here is a real name, address or key.
    fn identity() -> Known {
        Known {
            home: Some("/home/mira.kovac".into()),
            home_real: Some("/var/home/mira.kovac".into()),
            user: Some("mira.kovac".into()),
            host: Some("lab-station.example.net".into()),
            hosts: vec!["prod_db".into(), "edge-1".into()],
            users: vec!["deploy".into()],
            ..Known::default()
        }
    }

    /// Lines that carry one personal value each, the value, and why a reader might miss it.
    fn probes() -> Vec<(&'static str, &'static str)> {
        vec![
            // Home folder, also through a link, and folders of the user's work.
            ("config in /home/mira.kovac/.config/patina", "mira"),
            (
                "opened /var/home/mira.kovac/projects/acme-audit/x.kdbx",
                "acme-audit",
            ),
            (
                "opened /var/home/mira.kovac/projects/acme-audit/x.kdbx",
                "mira",
            ),
            ("saved to ~/Clients/Globex/notes.md", "Globex"),
            ("file:///home/mira.kovac/Clients/Globex/a.txt", "Globex"),
            ("key ~/.ssh/id_globex_ed25519 loaded", "globex"),
            ("mounted /run/media/other/BACKUP-OF-GLOBEX", "GLOBEX"),
            ("copy to /mnt/nas-globex/share", "globex"),
            ("/home/someone-else/projects/x", "someone-else"),
            // The user's name in other words and other cases, beyond ASCII.
            ("kernel 6.1.0-mira.kovac-custom", "mira"),
            ("volume /mnt/MIRA.KOVAC-backup", "KOVAC"),
            ("user MIRA.KOVAC logged in", "KOVAC"),
            // Host names: short, fqdn, underscores, private and non-ASCII, punycode.
            ("connect lab-station.example.net:22", "lab-station"),
            ("host LAB-STATION refused", "LAB-STATION"),
            ("reach lab-station.lan", "lab-station"),
            ("ssh prod_db failed", "prod_db"),
            ("dns db_main.corp.example.com", "db_main"),
            ("dns db_main.lan", "db_main"),
            ("dns nas-büro.example.de", "büro"),
            ("dns shop.xn--bcher-kva.example", "bcher"),
            ("dns printer.local", "printer"),
            // Addresses of every kind.
            ("from 192.168.10.77 port 22", "192.168.10.77"),
            ("from [fe80::1c2b:3dff:fe4e:5f60%eth0]:22", "fe80"),
            ("mapped ::ffff:10.20.30.40 peer", "10.20.30.40"),
            ("2001:DB8:0:0:0:0:0:17 up", "2001:DB8"),
            ("link aa:bb:cc:11:22:33 up", "aa:bb:cc"),
            ("link AA-BB-CC-11-22-33 up", "AA-BB-CC"),
            ("link aabb.cc11.2233 up", "aabb.cc11"),
            (
                "machine 0123456789abcdef0123456789abcdef boot",
                "0123456789abcdef",
            ),
            (
                "root=UUID=0a1b2c3d-1111-2222-3333-444455556666 ro",
                "0a1b2c3d",
            ),
            ("Serial Number: SN-8842-XZ-01", "8842"),
            ("serial=WX1234567", "WX1234567"),
            // Mail, tokens and keys in links and text.
            ("contact mira@example.org", "mira@example"),
            ("mailto:jörg.müller@bäckerei-süd.de", "bäckerei"),
            (
                "GET https://api.example.org/v1/x?sig=QWERTYUIOPASDFGHJKLZXCVBNM12&a=1",
                "QWERTYUIOP",
            ),
            (
                "GET https://api.example.org/v1/x?session=abcdefghijklmnopqrstuvwxyz",
                "abcdefghij",
            ),
            ("https://user:pw-1234@git.example.org/r.git", "pw-1234"),
            (
                "Authorization: Bearer abcdefghijklmnop.qrstuvwxyz",
                "abcdefghijklmnop",
            ),
            (
                "wg key = 8Ux3f4ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi012=",
                "8Ux3f4",
            ),
            ("DB_PASSWORD=correct-horse-battery", "correct-horse"),
            (
                "api_key: \"sk-ant-abcdefghijklmnopqrstuvwx\"",
                "abcdefghijklmnopqrstuvwx",
            ),
            // A name split by invisible characters or control characters.
            ("/home/mira\u{200B}.kovac/x and mi\u{202E}ra.kovac", "kovac"),
            ("user\x1b[31m mira.kovac \x1b[0m", "kovac"),
        ]
    }

    #[test]
    fn nothing_personal_survives_the_probes_of_a_synthetic_identity() {
        let mut cleaner = Cleaner::new(&identity());
        let mut leaks = Vec::new();
        for (line, secret) in probes() {
            let cleaned = cleaner.clean(line);
            if cleaned.to_lowercase().contains(&secret.to_lowercase()) {
                leaks.push(format!("{line:?} -> {cleaned:?}"));
            }
        }
        assert!(leaks.is_empty(), "leaks:\n{}", leaks.join("\n"));
    }

    #[test]
    fn nothing_personal_survives_the_second_round_of_probes() {
        let mut cleaner = Cleaner::new(&identity());
        let mut leaks = Vec::new();
        for (line, secret) in [
            // Other spellings of an address.
            ("peer 192.168.010.077:2222 closed", "168"),
            ("peer 192.168.10.77/24 up", "10.77"),
            ("gateway=10.20.30.1,dns=10.20.30.2", "10.20.30"),
            // Secrets in headers, flags, URLs and dumps.
            ("Cookie: sid=9f8e7d6c5b4a; theme=dark", "9f8e7d6c5b4a"),
            ("Set-Cookie: session=abcDEF123456; Path=/", "abcDEF123456"),
            ("wifi 802-11-wireless-security.psk: s3cr3tpassphrase", "s3cr3tpassphrase"),
            ("psk=s3cr3tpassphrase", "s3cr3tpassphrase"),
            ("docker login -u mira -p s3cr3tpw registry.example.org", "s3cr3tpw"),
            ("sshpass -p s3cr3tpw ssh x", "s3cr3tpw"),
            ("mysql -u root -ps3cr3tpw db", "s3cr3tpw"),
            ("export GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789", "abcdefghijklmnop"),
            ("AWS_ACCESS_KEY_ID=AKIAABCDEFGHIJKLMNOP", "AKIAABCDEF"),
            ("\"client_secret\": \"abc123def456\"", "abc123def456"),
            ("password = 'x y z'", "x y z"),
            ("pass: hunter2", "hunter2"),
            ("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&issuer=y", "JBSWY3DP"),
            ("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDyour0wnPublicKeyMaterial0123456789abcd mira@box", "AAAAC3Nza"),
            ("SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s", "uNiVztks"),
            // A private key, line by line.
            ("-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\n-----END OPENSSH PRIVATE KEY-----", "b3BlbnNzaC1r"),
            // Names in other shapes.
            ("Accepted publickey for mira.kovac from 10.0.0.2", "kovac"),
            ("uid=1000(mira.kovac) gid=1000(mira.kovac)", "kovac"),
            ("/home/mira.kovac%2Fprojects", "kovac"),
            ("file:///home/mira%2Ekovac/x", "kovac"),
            ("user=Mira.Kovac@LAB-STATION", "kovac"),
        ] {
            let cleaned = cleaner.clean(line);
            if cleaned.to_lowercase().contains(&secret.to_lowercase()) {
                leaks.push(format!("{line:?} -> {cleaned:?}"));
            }
        }
        assert!(leaks.is_empty(), "leaks:\n{}", leaks.join("\n"));
    }

    #[test]
    fn the_extra_patterns_all_compile_and_stay_off_ordinary_text() {
        let sources: Vec<String> = EXTRA_PATTERNS.iter().map(|p| (*p).to_owned()).collect();
        let (compiled, errors) = compile_custom(&sources);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(compiled.len(), EXTRA_PATTERNS.len());
        let mut cleaner = Cleaner::new(&identity());
        for line in [
            "2027-01-01T09:00:00Z INFO  app: Patina 3.3.0 started (Wayland, scheme patina-dark)",
            "Linux 7.4.0-6-cachyos (CachyOS)",
            "KDE · Wayland",
            "update: signature check: valid (Patina v3.2.0)",
            "Konfigurationsordner: ~/.config/patina",
            "Keine Fehler gefunden. Größe wird später geprüft.",
            "the module pane_id ran; see https://github.com/chrweiss123/patina/issues",
            "renderer: graphics card (wgpu)",
            "a serial number is printed on the case",
            "~/.local/state/patina/patina.log",
            "/usr/bin/patina --root-install",
        ] {
            assert_eq!(cleaner.clean(line), line, "{line}");
        }
    }

    #[test]
    fn hidden_home_folders_of_patina_stay_and_the_rest_is_hidden() {
        assert_eq!(
            hide_paths("~/.config/patina/settings.toml"),
            "~/.config/patina/settings.toml"
        );
        assert_eq!(hide_paths("a ~/.cache/x, b"), "a ~/.cache/x, b");
        assert_eq!(hide_paths("~/.ssh/id_work"), "~/.ssh/[path]");
        assert_eq!(hide_paths("(~/projects/acme/x y)"), "(~/[path] y)");
        assert_eq!(hide_paths("~/ and ~"), "~/ and ~");
        assert_eq!(
            hide_paths("\"/mnt/data/a b\" and /srv/x;"),
            "\"/mnt/[path]\" and /srv/[path];"
        );
        // Not the middle of another path or word.
        assert_eq!(hide_paths("x/mnt/y and a~/b"), "x/mnt/y and a~/b");
        assert_eq!(
            hide_paths("/usr/home/x /etc/mnt/y"),
            "/usr/home/x /etc/mnt/y"
        );
    }

    #[test]
    fn a_path_with_an_open_quote_does_not_swallow_the_lines_after_it() {
        assert_eq!(
            hide_paths("can't open '/tmp/job-7: gone\nnext line\nlast 'word'"),
            "can't open '/tmp/[path] gone\nnext line\nlast 'word'"
        );
        assert_eq!(
            hide_paths("read \"/home/x/y\nline two \"q\""),
            "read \"/home/[path]\nline two \"q\""
        );
        // A quote closed on its line still holds blanks.
        assert_eq!(
            hide_paths("a '/mnt/my disk/x' b\nc"),
            "a '/mnt/[path]' b\nc"
        );
    }

    #[test]
    fn a_vault_value_that_holds_a_known_name_is_masked_whole() {
        crate::modules::secrets::vault::mask::tests::publish_values(&["Mira.Kovac-2024!x"]);
        let mut cleaner = Cleaner::new(&identity());
        let cleaned = cleaner.clean("typed Mira.Kovac-2024!x into the prompt");
        crate::modules::secrets::vault::mask::publish(None);
        assert_eq!(cleaned, "typed [SECRET] into the prompt");
    }

    #[test]
    fn two_label_names_and_the_folders_of_sites_and_projects_are_masked() {
        let mut cleaner = Cleaner::new(&identity());
        let cleaned = cleaner.clean(
            "GET https://Acme.com/x; mail corp.de. db_main.io, see acme-shop.eu:443\n\
             cd /opt/acme-erp/bin; /var/www/shop.acme/public /var/lib/customer-x/data \
             /tmp/projekt-globex/out \"/tmp/my proj/a\"",
        );
        for leak in [
            "cme", "corp", "db_main", "erp", "shop", "customer", "globex", "my proj",
        ] {
            assert!(!cleaned.to_lowercase().contains(leak), "{leak}: {cleaned}");
        }
        // What stays: documentation names, Patina's own, files, system and Patina folders.
        for keep in [
            "see https://example.com/docs and example.org, example.NET",
            "https://github.com/chrweiss123/patina/issues github.com",
            "main.rs patina.log settings.toml setup.py README.md v3.3.0 e.g. 1.2.3",
            "/opt/patina/bin /var/lib/flatpak/app /tmp/.mount_patinaX/usr /var/lib /tmp/",
        ] {
            assert_eq!(cleaner.clean(keep), keep, "{keep}");
        }
        assert_eq!(hide_paths("/opt/acme/bin/x"), "/opt/[path]/bin/x");
    }

    #[test]
    fn names_beyond_ascii_match_in_any_case() {
        let mut cleaner = Cleaner::new(&Known {
            user: Some("Jörg-Müller".into()),
            users: vec!["ÅSA".into()],
            hosts: vec!["büro-rechner".into()],
            ..Known::default()
        });
        for line in [
            "Benutzer JÖRG-MÜLLER angemeldet",
            "/mnt/jörg-müller_daten/x",
            "user åsa on BÜRO-RECHNER",
        ] {
            let cleaned = cleaner.clean(line).to_lowercase();
            for leak in ["rg-m", "åsa", "büro"] {
                assert!(!cleaned.contains(leak), "{leak}: {line} -> {cleaned}");
            }
        }
    }

    #[test]
    fn a_short_user_name_is_masked_as_a_word_but_not_inside_words() {
        let mut cleaner = Cleaner::new(&Known {
            user: Some("ann".into()),
            host: Some("pc".into()),
            ..Known::default()
        });
        let cleaned = cleaner.clean("ann ran the channel and the annual job; user ann@pc");
        assert!(
            cleaned.contains("channel") && cleaned.contains("annual"),
            "{cleaned}"
        );
        assert!(
            !cleaned.contains("ann ran") && !cleaned.contains("ann@"),
            "{cleaned}"
        );
    }

    #[test]
    fn the_report_also_masks_the_names_of_the_saved_lists_and_of_the_ssh_config() {
        let dir = crate::test_dir::TempDir::new();
        let ssh = dir.0.join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        std::fs::write(
            ssh.join("config"),
            "Host jump-box\n  HostName 10.9.8.7\n  User svc-backup\n",
        )
        .unwrap();
        let source = crate::hosts::ssh_config::SshConfigSource::with_paths(
            ssh.join("config"),
            ssh,
            Some(dir.0.clone()),
        );
        let (hosts, users) = crate::inventory_lists::names_of_for_test(&source);
        assert!(hosts.iter().any(|h| h == "jump-box"), "{hosts:?}");
        assert!(users.iter().any(|u| u == "svc-backup"), "{users:?}");
        let mut cleaner = Cleaner::new(&Known {
            hosts,
            users,
            ..Known::default()
        });
        let cleaned = cleaner.clean("ssh svc-backup@jump-box: connection refused");
        assert!(
            !cleaned.contains("jump-box") && !cleaned.contains("svc-backup"),
            "{cleaned}"
        );
    }

    #[test]
    fn cleaning_masks_home_users_hosts_addresses_and_secrets() {
        let mut cleaner = Cleaner::new(&known());
        let raw = "Config folder: /home/alice/.config/patina\n\
                   2027-01-01T09:00:00Z WARN  ssh: alice@workbox.example.net refused from 192.168.1.20\n\
                   user alice on workbox, token=ghp_0123456789abcdefghijklmnopqrstuvwxyz\n\
                   mail bob@example.org, other home /home/bob/x, password=hunter2\n\
                   escape \x1b]52;c;ZXZpbA==\x07 end";
        let cleaned = cleaner.clean(raw);
        for leak in [
            "/home/alice",
            "alice",
            "workbox",
            "192.168.1.20",
            "ghp_0123",
            "bob@example.org",
            "/home/bob",
            "hunter2",
            "\x1b",
            "\x07",
        ] {
            assert!(!cleaned.contains(leak), "{leak} leaks: {cleaned}");
        }
        assert!(cleaned.contains("~/.config/patina"), "{cleaned}");
        assert!(
            cleaned.contains("[IP-1]") && cleaned.contains("[SECRET]"),
            "{cleaned}"
        );
        // Line structure and timestamps stay readable.
        assert_eq!(cleaned.lines().count(), 5);
        assert!(cleaned.contains("2027-01-01T09:00:00Z WARN"), "{cleaned}");
    }

    #[test]
    fn the_report_holds_only_the_ticked_parts() {
        let parts = Parts {
            version: "3.2.0 (release, x86_64-linux)".into(),
            package: "deb package".into(),
            system: "Linux 6.8 (Ubuntu 24.04 LTS)".into(),
            desktop: "GNOME · Wayland".into(),
            check: "Config folder: ~/.config/patina\nNo problems found.\n".into(),
            log: vec!["line one".into(), "line two".into()],
        };
        let mut draft = Draft::new(parts, default_path(1_798_796_460));
        assert_eq!(draft.path, "~/patina-report-20270101-094100.txt");
        let all = draft.text.clone();
        for part in [
            "3.2.0",
            "deb package",
            "Ubuntu",
            "Wayland",
            "No problems found.",
            "line two",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
        assert!(all.contains("## Last 2 log lines"));
        draft.toggle(Part::Log);
        assert!(!draft.text.contains("line two"));
        draft.toggle(Part::System);
        assert!(!draft.text.contains("Ubuntu") && !draft.text.contains("Wayland"));
        draft.toggle(Part::Check);
        assert!(!draft.text.contains("No problems found."));
        // The version and the package type always go along.
        assert!(draft.text.contains("3.2.0") && draft.text.contains("deb package"));
        draft.toggle(Part::Log);
        assert!(draft.text.contains("line one"));
    }

    #[test]
    fn a_long_report_gets_a_short_issue_text_and_every_link_fits() {
        let parts = Parts {
            version: "3.2.0".into(),
            package: "AppImage".into(),
            ..Parts::default()
        };
        let (short, attach) = issue_url(&parts, "Version: 3.2.0\nNo problems found.\n");
        assert!(!attach);
        assert!(short.starts_with(ISSUE_URL));
        assert!(short.contains("No%20problems%20found."), "{short}");
        assert!(crate::links::validate_link(&short).is_ok(), "{short}");
        let long_report = "a log line with some text in it\n".repeat(LOG_LINES);
        let (url, attach) = issue_url(&parts, &long_report);
        assert!(attach);
        assert!(url.len() <= MAX_ISSUE_URL);
        assert!(url.contains("attach"), "{url}");
        assert!(!url.contains("a%20log%20line"), "{url}");
        assert!(crate::links::validate_link(&url).is_ok(), "{url}");
        // Nothing a shell or the opener would read into.
        assert!(!url.contains([' ', '\n', '"', '\'', '`', '$']));
    }

    #[test]
    fn the_log_tail_and_the_desktop_line() {
        let dir = crate::test_dir::TempDir::new();
        std::fs::write(dir.0.join("patina.log.1"), "old 1\nold 2\n").unwrap();
        std::fs::write(dir.0.join("patina.log"), "new 1\nnew 2\nnew 3\n").unwrap();
        assert_eq!(log_tail(&dir.0, 3), vec!["new 1", "new 2", "new 3"]);
        assert_eq!(log_tail(&dir.0, 10).len(), 5);
        assert_eq!(log_tail(&dir.0, 10)[0], "old 1");
        assert!(log_tail(&dir.0.join("none"), 10).is_empty());
        assert_eq!(desktop_of(Some("GNOME"), true, true), "GNOME · Wayland");
        assert_eq!(desktop_of(Some("KDE"), false, true), "KDE · X11");
        assert_eq!(
            desktop_of(None, false, false),
            "unknown desktop · unknown display server"
        );
        assert_eq!(
            desktop_of(Some("evil\x1b[2Jname"), false, true),
            "evil[2Jname · X11"
        );
    }

    #[test]
    fn the_log_folder_link_is_a_local_file_link() {
        let url = folder_url(Path::new("/home/a b/.local/state/patina"));
        assert_eq!(url, "file:///home/a%20b/.local/state/patina");
        assert_eq!(crate::links::classify(&url), Ok(crate::links::Kind::File));
        let odd = folder_url(Path::new("/tmp/x?y#z"));
        assert!(!odd.contains(['?', '#']), "{odd}");
    }

    #[test]
    fn every_text_has_a_german_translation() {
        crate::i18n::tests::assert_translated(include_str!("report.rs"));
    }
}
