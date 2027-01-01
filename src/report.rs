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
use crate::modules::case::evidence::redact::{Category, Options, Redactor};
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
        Known {
            home: std::env::var("HOME").ok(),
            user,
            host,
            ..Known::default()
        }
    }
}

/// Cleans the parts of one report: the same value gets the same placeholder in all of them.
pub struct Cleaner {
    home: Option<String>,
    redactor: Redactor,
}

impl Cleaner {
    pub fn new(known: &Known) -> Self {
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
            custom: crate::modules::case::evidence::redact::compile_custom(&known.patterns).0,
            known_hosts: known.host.iter().chain(&known.hosts).cloned().collect(),
            known_users: known.user.iter().chain(&known.users).cloned().collect(),
        });
        Cleaner {
            home: known.home.clone(),
            redactor,
        }
    }

    /// `text` with the home folder as `~`, without control characters (escape sequences) and with
    /// host and user names, addresses and secrets replaced; the values of the unlocked vault too.
    pub fn clean(&mut self, text: &str) -> String {
        let home = crate::logging::strip_home(text, self.home.as_deref());
        let plain: String = home
            .chars()
            .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
            .filter(|c| !crate::cleantext::is_invisible_format(*c))
            .collect();
        let mut out = self.redactor.text(&plain);
        crate::modules::secrets::vault::mask::redact_in_place(&mut out);
        out
    }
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
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(err) => return failed(err.to_string()),
    };
    let mut child = match Command::new(exe)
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
    let mut cleaner = Cleaner::new(&Known {
        hosts: names.hosts,
        users: names.users,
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
