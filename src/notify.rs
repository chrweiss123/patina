// SPDX-License-Identifier: GPL-3.0-or-later
//! "Command finished" desktop notifications.
//!
//! When a command that the shell integration marked (see `blocks.rs`) ends after a
//! long run while nobody looks at its pane, Patina shows a notice and marks the tab
//! (`done_notice.rs`). Optionally, and off by default (`[notifications] desktop`), a
//! desktop notification is sent with `notify-send` as well; only local panes send one.
//! What leaves Patina is deliberately little: the program name (never
//! its arguments, they may hold secrets), the exit code, the duration and the
//! name of the pane if the user gave it one. No output, no host names.
//!
//! The decision ([`should_notify`]) and the command line ([`notify_argv`]) are pure
//! functions. The program is started without a shell with fixed options and `--`
//! before the texts, on its own thread with a time limit ([`SystemRunner`]); when it
//! is missing or fails nothing happens. Tests use a [`Runner`] that only records.

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::blocks::{format_duration, FinishedBlock};
use crate::config::Notifications;
use crate::i18n::{fill, tr};
use crate::session::PaneId;

/// The program that shows the notification.
#[cfg_attr(test, allow(dead_code, reason = "tests never start the real program"))]
const PROGRAM: &str = "notify-send";
/// The icon is a name from the icon theme.
const ICON: &str = "utilities-terminal";
/// `notify-send` is stopped after this long.
#[cfg_attr(test, allow(dead_code, reason = "tests never start the real program"))]
const RUN_LIMIT: Duration = Duration::from_secs(3);
/// Longest text (characters) of a part of the notification.
const MAX_PART_CHARS: usize = 60;
/// A pane may notify once per this long ...
const PANE_GAP: Duration = Duration::from_secs(5);
/// ... and all panes together at most `MAX_PER_WINDOW` times in this window.
const WINDOW: Duration = Duration::from_secs(60);
const MAX_PER_WINDOW: usize = 5;

/// What a notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub summary: String,
    pub body: String,
}

/// The marker of a tab where a command finished while it was in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabMark {
    Success,
    Failure,
}

impl TabMark {
    /// A failure stays visible until the tab is shown; otherwise the newest mark is shown.
    pub fn merged(old: Option<TabMark>, new: TabMark) -> TabMark {
        if old == Some(TabMark::Failure) {
            TabMark::Failure
        } else {
            new
        }
    }
}

/// When notifications were sent last (limits floods).
#[derive(Debug, Default)]
pub struct RateState {
    last_by_pane: HashMap<PaneId, Instant>,
    recent: VecDeque<Instant>,
}

impl RateState {
    /// Whether `pane` may notify at `now`; records the notification when it may.
    fn allow(&mut self, pane: PaneId, now: Instant) -> bool {
        self.last_by_pane
            .retain(|_, at| now.saturating_duration_since(*at) < PANE_GAP);
        while self
            .recent
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= WINDOW)
        {
            self.recent.pop_front();
        }
        if self.last_by_pane.contains_key(&pane) || self.recent.len() >= MAX_PER_WINDOW {
            return false;
        }
        self.last_by_pane.insert(pane, now);
        self.recent.push_back(now);
        true
    }
}

/// Where the finished command was and whether anybody looks.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub pane: PaneId,
    /// Name the user gave the pane.
    pub pane_name: Option<&'a str>,
    /// Its tab is shown and the pane is not hidden by a maximised one.
    pub pane_visible: bool,
    pub window_focused: bool,
    pub now: Instant,
}

/// How long the command ran if that makes it worth a notification.
fn long_run(settings: &Notifications, info: &FinishedBlock) -> Option<Duration> {
    let duration = info.duration?;
    (settings.enabled && duration >= Duration::from_secs(u64::from(settings.finished_after_secs)))
        .then_some(duration)
}

/// The mark for the tab of a finished command: long commands in tabs that are not shown.
pub fn tab_mark(
    settings: &Notifications,
    info: &FinishedBlock,
    tab_active: bool,
) -> Option<TabMark> {
    long_run(settings, info)?;
    if tab_active {
        return None;
    }
    Some(if info.exit.is_some_and(|code| code != 0) {
        TabMark::Failure
    } else {
        TabMark::Success
    })
}

/// The desktop notification for a finished command, if one is due: desktop notifications
/// are switched on, it ran long enough, nobody looks at its pane (hidden, or the window has
/// no focus) and the rate limit allows it.
pub fn should_notify(
    settings: &Notifications,
    info: &FinishedBlock,
    ctx: &Context<'_>,
    rate: &mut RateState,
) -> Option<Notification> {
    if !settings.desktop {
        return None;
    }
    let duration = long_run(settings, info)?;
    if ctx.pane_visible && ctx.window_focused {
        return None;
    }
    if !rate.allow(ctx.pane, ctx.now) {
        return None;
    }
    let summary = match info.exit {
        Some(code) if code != 0 => fill(
            tr("Command failed (exit {code})"),
            &[("code", &code.to_string())],
        ),
        _ => tr("Command finished").to_owned(),
    };
    let mut parts = Vec::new();
    if let Some(name) = ctx
        .pane_name
        .map(|name| clean(name, MAX_PART_CHARS))
        .filter(|name| !name.is_empty())
    {
        parts.push(name);
    }
    if let Some(program) = program_name(&info.command) {
        parts.push(program);
    }
    parts.push(format_duration(duration));
    // "pane: program · 12.0 s" (the parts that exist).
    let duration_text = parts.pop().unwrap_or_default();
    let body = if parts.is_empty() {
        duration_text
    } else {
        format!("{} · {duration_text}", parts.join(": "))
    };
    Some(Notification { summary, body })
}

/// The command line for `notify-send`: fixed options, then `--` so that no text can
/// be taken for an option, then summary and body.
pub fn notify_argv(notification: &Notification) -> Vec<OsString> {
    let mut argv: Vec<OsString> = vec![
        "--app-name=Patina".into(),
        "--urgency=normal".into(),
        format!("--icon={ICON}").into(),
        "--".into(),
        notification.summary.as_str().into(),
    ];
    if !notification.body.is_empty() {
        argv.push(notification.body.as_str().into());
    }
    argv
}

// ---------------------------------------------------------------------------
// Texts
// ---------------------------------------------------------------------------

/// Characters that never reach a notification: control and format characters that reorder
/// or hide text (`cleantext::is_hidden`) and the markup characters of notification bodies.
fn is_dropped(c: char) -> bool {
    crate::cleantext::is_hidden(c) || matches!(c, '<' | '>' | '&')
}

/// Plain one-line text of at most `max` characters: no control or format characters
/// (a newline included), no markup characters, runs of white space made into one space.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if is_dropped(c) {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    if out.chars().count() > max {
        out = out
            .chars()
            .take(max.saturating_sub(1))
            .collect::<String>()
            .trim_end()
            .to_owned();
        out.push('…');
    }
    out
}

/// The name of the program a typed command starts: the first word that is not a variable
/// assignment (`FOO=secret cmd`), reduced to its file name (`/usr/bin/ssh` → `ssh`) and
/// cleaned. Never anything of the arguments. `None` where there is no such word (an empty
/// line, a subshell, a redirection first).
pub fn program_name(command: &str) -> Option<String> {
    let mut rest = command.trim_start();
    loop {
        let (end, word) = first_word(rest)?;
        if !is_assignment(&rest[..end]) {
            // A quoted word may hold white space (`"Your account is locked"`): only the first word of the file
            // name is kept, so that no sentence can be put into a notification through a command line.
            let file_name = word.rsplit('/').next().unwrap_or_default();
            let file_name = file_name.split_whitespace().next().unwrap_or_default();
            let name = clean(file_name, MAX_PART_CHARS);
            return (!name.is_empty()).then_some(name);
        }
        rest = rest[end..].trim_start();
    }
}

/// The first shell word of `text`: where it ends and its text without quotes and escapes.
/// It ends at unquoted white space or an operator character; `None` if it is empty.
fn first_word(text: &str) -> Option<(usize, String)> {
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.char_indices();
    let mut end = text.len();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => {
                if let Some((_, escaped)) = chars.next() {
                    word.push(escaped);
                }
            }
            Some(_) => word.push(c),
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '\\' => {
                if let Some((_, escaped)) = chars.next() {
                    word.push(escaped);
                }
            }
            None if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')') => {
                end = i;
                break;
            }
            None => word.push(c),
        }
    }
    (end > 0 && !word.is_empty()).then_some((end, word))
}

/// `NAME=value` as the shell reads it before a command.
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// ---------------------------------------------------------------------------
// Running notify-send
// ---------------------------------------------------------------------------

/// Hands a command line to whatever shows notifications. Fire and forget: it must not
/// block the caller and reports nothing.
pub trait Runner: Send + Sync {
    fn send(&self, argv: Vec<OsString>);
}

/// Starts `notify-send` on a thread of its own.
#[cfg_attr(test, allow(dead_code, reason = "tests never start the real program"))]
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn send(&self, argv: Vec<OsString>) {
        // Tests must never start the real program.
        if cfg!(test) {
            return;
        }
        // No thread, no notification: nothing else to do about it.
        let _ = std::thread::Builder::new()
            .name("notify".to_owned())
            .spawn(move || {
                // Missing program, failure or time-out: nothing for the user, a line in the log.
                match run_limited(OsStr::new(PROGRAM), &argv, RUN_LIMIT) {
                    Ok(Some(status)) if status.success() => {
                        log::debug!("notification handed to {PROGRAM}")
                    }
                    Ok(Some(status)) => log::debug!("{PROGRAM} ended with {status}"),
                    Ok(None) => log::debug!("{PROGRAM} took too long and was stopped"),
                    Err(err) => log::debug!(
                        "notification skipped: {PROGRAM} could not be started ({:?})",
                        err.kind()
                    ),
                }
            });
    }
}

/// Runs `program` without a shell and without input or output; stops it after `limit`.
/// `Ok(None)`: it had to be stopped.
fn run_limited(
    program: &OsStr,
    argv: &[OsString],
    limit: Duration,
) -> io::Result<Option<ExitStatus>> {
    let mut child = Command::new(program)
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if started.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::blocks::Block;
    use std::sync::{Arc, Mutex};

    /// A runner that only records what it was asked to send.
    #[derive(Clone, Default)]
    pub(crate) struct Recorder(pub Arc<Mutex<Vec<Vec<OsString>>>>);

    impl Runner for Recorder {
        fn send(&self, argv: Vec<OsString>) {
            self.0.lock().unwrap().push(argv);
        }
    }

    impl Recorder {
        pub(crate) fn sent(&self) -> Vec<Vec<OsString>> {
            self.0.lock().unwrap().clone()
        }
    }

    pub(crate) fn finished(command: &str, exit: Option<i32>, secs: Option<u64>) -> FinishedBlock {
        FinishedBlock {
            block: Block {
                id: 1,
                prompt_line: 0,
                prompt_col: 0,
                cmd_start: None,
                output_start: None,
                output_end: None,
                exit,
                started_at: None,
                started_wall: None,
                finished_at: None,
            },
            command: command.to_owned(),
            exit,
            duration: secs.map(Duration::from_secs),
        }
    }

    fn settings() -> Notifications {
        Notifications {
            enabled: true,
            desktop: true,
            finished_after_secs: 10,
        }
    }

    fn away(pane: PaneId, now: Instant) -> Context<'static> {
        Context {
            pane,
            pane_name: None,
            pane_visible: false,
            window_focused: true,
            now,
        }
    }

    fn text(os: &[OsString]) -> Vec<String> {
        os.iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn only_commands_at_least_as_long_as_the_threshold_notify() {
        let now = Instant::now();
        let mut rate = RateState::default();
        let s = settings();
        assert!(should_notify(
            &s,
            &finished("sleep 9", Some(0), Some(9)),
            &away(1, now),
            &mut rate
        )
        .is_none());
        assert!(should_notify(
            &s,
            &finished("sleep 10", Some(0), Some(10)),
            &away(1, now),
            &mut rate
        )
        .is_some());
        // A command without a known duration cannot be judged.
        assert!(
            should_notify(&s, &finished("x", Some(0), None), &away(2, now), &mut rate).is_none()
        );
        // Disabled.
        let off = Notifications {
            enabled: false,
            ..s.clone()
        };
        assert!(should_notify(
            &off,
            &finished("x", Some(0), Some(500)),
            &away(3, now),
            &mut rate
        )
        .is_none());
        // Another threshold.
        let one = Notifications {
            finished_after_secs: 1,
            ..s.clone()
        };
        assert!(should_notify(
            &one,
            &finished("x", Some(0), Some(1)),
            &away(4, now),
            &mut rate
        )
        .is_some());
    }

    #[test]
    fn nothing_reaches_the_desktop_unless_switched_on() {
        let now = Instant::now();
        let info = finished("make", Some(1), Some(500));
        let off = Notifications {
            desktop: false,
            ..settings()
        };
        let mut rate = RateState::default();
        assert!(should_notify(&off, &info, &away(1, now), &mut rate).is_none());
        // The default is off, too.
        assert!(
            should_notify(&Notifications::default(), &info, &away(2, now), &mut rate).is_none()
        );
        // It did not use up the rate limit.
        assert!(should_notify(&settings(), &info, &away(1, now), &mut rate).is_some());
        // The tab mark does not depend on it.
        assert_eq!(tab_mark(&off, &info, false), Some(TabMark::Failure));
    }

    #[test]
    fn only_unseen_panes_notify() {
        let now = Instant::now();
        let info = finished("make", Some(0), Some(30));
        let cases = [
            // (pane visible, window focused, notifies)
            (true, true, false),
            (true, false, true),
            (false, true, true),
            (false, false, true),
        ];
        for (index, (pane_visible, window_focused, expected)) in cases.into_iter().enumerate() {
            let ctx = Context {
                pane: index as PaneId,
                pane_name: None,
                pane_visible,
                window_focused,
                now,
            };
            let got = should_notify(&settings(), &info, &ctx, &mut RateState::default());
            assert_eq!(got.is_some(), expected, "{pane_visible} {window_focused}");
        }
    }

    #[test]
    fn a_seen_pane_does_not_use_up_the_rate_limit() {
        let now = Instant::now();
        let mut rate = RateState::default();
        let info = finished("make", Some(0), Some(30));
        let seen = Context {
            pane_visible: true,
            ..away(1, now)
        };
        assert!(should_notify(&settings(), &info, &seen, &mut rate).is_none());
        assert!(should_notify(&settings(), &info, &away(1, now), &mut rate).is_some());
    }

    #[test]
    fn rate_limits_per_pane_and_overall() {
        let t0 = Instant::now();
        let mut rate = RateState::default();
        let info = finished("make", Some(0), Some(30));
        let s = settings();
        assert!(should_notify(&s, &info, &away(1, t0), &mut rate).is_some());
        // The same pane again within 5 s: nothing; after 5 s: yes.
        assert!(
            should_notify(&s, &info, &away(1, t0 + Duration::from_secs(4)), &mut rate).is_none()
        );
        assert!(
            should_notify(&s, &info, &away(1, t0 + Duration::from_secs(5)), &mut rate).is_some()
        );
        // Other panes are not held back by that, up to 5 per minute.
        let mut rate = RateState::default();
        for pane in 1..=5 {
            assert!(
                should_notify(
                    &s,
                    &info,
                    &away(pane, t0 + Duration::from_millis(pane * 10)),
                    &mut rate
                )
                .is_some(),
                "{pane}"
            );
        }
        assert!(
            should_notify(&s, &info, &away(6, t0 + Duration::from_secs(30)), &mut rate).is_none(),
            "sixth within a minute"
        );
        // The window moves on: the first one counts no more after a minute.
        assert!(
            should_notify(&s, &info, &away(6, t0 + Duration::from_secs(61)), &mut rate).is_some()
        );
        // A pane that was held back is not blocked for longer because of it.
        assert!(
            should_notify(&s, &info, &away(7, t0 + Duration::from_secs(62)), &mut rate).is_some()
        );
    }

    #[test]
    fn exit_codes_decide_the_summary() {
        let now = Instant::now();
        let notify = |exit: Option<i32>| {
            should_notify(
                &settings(),
                &finished("make", exit, Some(20)),
                &away(1, now),
                &mut RateState::default(),
            )
            .unwrap()
        };
        assert_eq!(notify(Some(0)).summary, "Command finished");
        assert_eq!(notify(Some(2)).summary, "Command failed (exit 2)");
        assert_eq!(notify(Some(-1)).summary, "Command failed (exit -1)");
        // The shell did not say: it ended, that is all we know.
        assert_eq!(notify(None).summary, "Command finished");
    }

    #[test]
    fn the_body_has_the_program_and_the_duration_only() {
        let now = Instant::now();
        let body = |command: &str, name: Option<&str>| {
            let ctx = Context {
                pane_name: name,
                ..away(1, now)
            };
            should_notify(
                &settings(),
                &finished(command, Some(0), Some(125)),
                &ctx,
                &mut RateState::default(),
            )
            .unwrap()
            .body
        };
        assert_eq!(
            body("cargo build --release --token=hunter2", None),
            "cargo · 2 m 05 s"
        );
        assert_eq!(
            body("/usr/local/bin/backup.sh /secret/dir", None),
            "backup.sh · 2 m 05 s"
        );
        assert_eq!(
            body("make", Some("build box")),
            "build box: make · 2 m 05 s"
        );
        assert_eq!(
            body("", None),
            "2 m 05 s",
            "no command text: the duration alone"
        );
        assert_eq!(body("   ", Some("")), "2 m 05 s");
        let text = body(
            "API_KEY=abc123 TOKEN='x y' curl -H 'Authorization: Bearer abc' https://example.org",
            None,
        );
        assert_eq!(text, "curl · 2 m 05 s");
        assert!(!text.contains("abc"));
    }

    #[test]
    fn a_quoted_word_gives_only_its_first_part() {
        assert_eq!(
            program_name("\"Your account is locked, call 555\" now").as_deref(),
            Some("Your")
        );
        assert_eq!(program_name("'my prog' x").as_deref(), Some("my"));
        assert_eq!(program_name("\"  \" x"), None);
        assert_eq!(program_name("FOO=1 'a b'").as_deref(), Some("a"));
        assert_eq!(program_name("'ls' -l").as_deref(), Some("ls"));
        assert_eq!(
            program_name("\"/usr/bin/some tool\"").as_deref(),
            Some("some")
        );
    }

    #[test]
    fn program_names() {
        assert_eq!(program_name("ls -la").as_deref(), Some("ls"));
        assert_eq!(program_name("  ls").as_deref(), Some("ls"));
        assert_eq!(program_name("ls;rm -rf x").as_deref(), Some("ls"));
        assert_eq!(program_name("ls|grep x").as_deref(), Some("ls"));
        assert_eq!(program_name("./run.sh").as_deref(), Some("run.sh"));
        assert_eq!(program_name("../bin/tool x").as_deref(), Some("tool"));
        // Paths with spaces, quoted or escaped.
        assert_eq!(
            program_name("'/opt/my tools/run it' --x").as_deref(),
            Some("run"),
            "a file name is cut at its first space"
        );
        assert_eq!(
            program_name("\"/opt/my tools/run\" --x").as_deref(),
            Some("run")
        );
        assert_eq!(
            program_name("/opt/my\\ tools/run --x").as_deref(),
            Some("run")
        );
        // Unicode.
        assert_eq!(
            program_name("ärger-größe --ü").as_deref(),
            Some("ärger-größe")
        );
        assert_eq!(program_name("日本語 x").as_deref(), Some("日本語"));
        // Assignments in front are skipped, also quoted ones with spaces.
        assert_eq!(
            program_name("A=1 B=\"two words\" C= make").as_deref(),
            Some("make")
        );
        assert_eq!(program_name("A=1").as_deref(), None);
        // Nothing usable.
        for none in [
            "",
            "   ",
            "(cd x && ls)",
            "> file",
            "/",
            "/usr/bin/",
            "''",
            "&& x",
            "\"unterminated",
        ] {
            let got = program_name(none);
            assert!(
                got.is_none() || none == "\"unterminated",
                "{none:?} -> {got:?}"
            );
        }
        // A word that merely contains '=' later is a program.
        assert_eq!(program_name("a-b=c").as_deref(), Some("a-b=c"));
        assert_eq!(program_name("1A=x ls").as_deref(), Some("1A=x"));
    }

    #[test]
    fn texts_are_made_safe() {
        assert_eq!(clean("a\nb\tc\u{1b}[31md\u{7f}", 60), "a b c[31md");
        assert_eq!(
            clean("a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{061c}f\u{200f}", 60),
            "abcdef"
        );
        assert_eq!(clean("<b>x</b> & <a href=y>", 60), "bx/b a href=y");
        assert_eq!(
            clean("  many   spaces \u{2028} here ", 60),
            "many spaces here"
        );
        assert_eq!(clean("\u{1b}\u{7}", 60), "");
        let long = "x".repeat(500);
        let cut = clean(&long, 60);
        assert_eq!(cut.chars().count(), 60);
        assert!(cut.ends_with('…'));
        // Unicode counts by characters, not bytes.
        let wide = "界".repeat(100);
        assert_eq!(clean(&wide, 10).chars().count(), 10);
        assert_eq!(clean("exactly", 7), "exactly");
        // A leading dash stays (the argv has `--`), but is still just text.
        assert_eq!(clean("-rf", 60), "-rf");
    }

    #[test]
    fn hostile_names_never_get_beyond_the_limits() {
        let now = Instant::now();
        let name = format!("\u{202e}{}\n\u{1b}]0;x\u{7}", "p".repeat(300));
        let command = format!("--{} arg", "c".repeat(300));
        let ctx = Context {
            pane_name: Some(&name),
            ..away(1, now)
        };
        let n = should_notify(
            &settings(),
            &finished(&command, Some(1), Some(99)),
            &ctx,
            &mut RateState::default(),
        )
        .unwrap();
        assert!(!n.body.chars().any(is_dropped), "{:?}", n.body);
        assert!(
            n.body.chars().count() <= 2 * MAX_PART_CHARS + 30,
            "{}",
            n.body.chars().count()
        );
        assert!(
            n.body.contains("-ccc") || n.body.contains("--c"),
            "a leading dash stays plain text"
        );
    }

    #[test]
    fn argv_has_fixed_options_then_double_dash_then_texts() {
        let n = Notification {
            summary: "-Command finished".into(),
            body: "--version · 12.0 s".into(),
        };
        let argv = text(&notify_argv(&n));
        assert_eq!(
            argv,
            [
                "--app-name=Patina",
                "--urgency=normal",
                "--icon=utilities-terminal",
                "--",
                "-Command finished",
                "--version · 12.0 s"
            ]
        );
        let dashes = argv.iter().position(|a| a == "--").unwrap();
        assert!(
            argv[..dashes]
                .iter()
                .all(|a| a.starts_with("--") && a.contains('=')),
            "options before `--` are fixed"
        );
        assert!(argv[dashes + 1..].iter().all(|a| !a.is_empty()));
        // Without a body only the summary follows.
        let n = Notification {
            summary: "x".into(),
            body: String::new(),
        };
        assert_eq!(text(&notify_argv(&n)).len(), 5);
        // Whatever the texts are, they stay single arguments (no shell is involved).
        let n = Notification {
            summary: "a b; rm -rf ~ $(x) `y`".into(),
            body: "c\"d'".into(),
        };
        assert_eq!(notify_argv(&n).len(), 6);
    }

    #[test]
    fn tab_marks_follow_the_same_threshold() {
        let s = settings();
        let mark = |exit, secs, active| tab_mark(&s, &finished("x", exit, secs), active);
        assert_eq!(mark(Some(0), Some(30), false), Some(TabMark::Success));
        assert_eq!(mark(None, Some(30), false), Some(TabMark::Success));
        assert_eq!(mark(Some(1), Some(30), false), Some(TabMark::Failure));
        assert_eq!(
            mark(Some(1), Some(30), true),
            None,
            "the shown tab needs no mark"
        );
        assert_eq!(
            mark(Some(1), Some(3), false),
            None,
            "short commands do not mark"
        );
        assert_eq!(mark(Some(1), None, false), None);
        assert_eq!(
            tab_mark(
                &Notifications {
                    enabled: false,
                    ..s
                },
                &finished("x", Some(1), Some(30)),
                false
            ),
            None
        );
        assert_eq!(TabMark::merged(None, TabMark::Success), TabMark::Success);
        assert_eq!(
            TabMark::merged(Some(TabMark::Success), TabMark::Failure),
            TabMark::Failure
        );
        assert_eq!(
            TabMark::merged(Some(TabMark::Failure), TabMark::Success),
            TabMark::Failure
        );
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_hang() {
        let started = Instant::now();
        let result = run_limited(
            OsStr::new("patina-no-such-notifier"),
            &[],
            Duration::from_secs(1),
        );
        assert!(result.is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let started = Instant::now();
        let argv: Vec<OsString> = vec!["30".into()];
        let result = run_limited(OsStr::new("sleep"), &argv, Duration::from_millis(200)).unwrap();
        assert!(result.is_none(), "stopped");
        assert!(started.elapsed() < Duration::from_secs(5));
        let argv: Vec<OsString> = vec!["0".into()];
        let status = run_limited(OsStr::new("sleep"), &argv, Duration::from_secs(5)).unwrap();
        assert!(status.is_some_and(|s| s.success()));
    }
}
