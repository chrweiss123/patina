// SPDX-License-Identifier: GPL-3.0-or-later
//! The desktop's colour scheme from the XDG desktop portal: `org.freedesktop.portal.Settings`,
//! namespace `org.freedesktop.appearance`, key `color-scheme` (0 no preference, 1 dark, 2 light).
//!
//! "Follow the system" reads the value once (`ReadOne`, `Read` on portals older than version 2)
//! and then listens to the `SettingChanged` signal, so a switch on the desktop shows at once.
//! While the value is 0 ("no preference") the GTK theme decides, so a change of GNOME's
//! `gtk-theme` setting (which the portal reports as well) is followed too.
//! Both go through `gdbus` (part of GLib, on every desktop that has a portal): a local process
//! with a fixed argument list, started without a shell, whose output is read by the pure parsers
//! below. Patina links no D-Bus library for this one value. Without a portal (or without `gdbus`)
//! the watch falls back to asking `gsettings` every `SYSTEM_RECHECK_INTERVAL` (`Event::Poll`).

use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc;
use iced::futures::Stream;

use crate::colors::{self, Scheme};
use crate::ticker;

const DEST: &str = "org.freedesktop.portal.Desktop";
const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
/// What `gdbus monitor` prints before the arguments of the signal that matters.
const CHANGED_PREFIX: &str =
    "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.freedesktop.appearance', 'color-scheme', ";
/// The same for GNOME's `gtk-theme` setting, which decides while `color-scheme` is 0.
const GTK_THEME_PREFIX: &str =
    "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.gnome.desktop.interface', 'gtk-theme', ";
/// Longest monitor line that is looked at; longer ones (other settings with big values) are skipped.
const MAX_LINE: u64 = 64 * 1024;
/// How long a read from a background thread may take (the portal may have to be started for it).
pub const READ_TIMEOUT: Duration = Duration::from_secs(3);

/// A `uint32` in GVariant text form, possibly inside variants: `uint32 1`, `<uint32 1>`, `<<uint32 1>>`.
fn variant_uint32(text: &str) -> Option<u32> {
    let mut text = text.trim();
    while let Some(inner) = text
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
    {
        text = inner.trim();
    }
    let digits = text.strip_prefix("uint32 ")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The value of a `color-scheme` change in a line of `gdbus monitor`, e.g.
/// `/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged
/// ('org.freedesktop.appearance', 'color-scheme', <uint32 1>)`. `None` for every other line
/// (other signals, other namespaces or keys, status lines, anything malformed).
pub fn parse_setting_changed(line: &str) -> Option<u32> {
    let rest = line.trim_end().strip_prefix(CHANGED_PREFIX)?;
    variant_uint32(rest.strip_suffix(')')?)
}

/// The new theme name in a line of `gdbus monitor` about GNOME's `gtk-theme` setting, quoted as
/// `gsettings` prints it (`'Adwaita-dark'`). `None` for every other line and for anything but a
/// plain quoted string.
pub fn parse_gtk_theme_changed(line: &str) -> Option<String> {
    let mut value = line
        .trim_end()
        .strip_prefix(GTK_THEME_PREFIX)?
        .strip_suffix(')')?
        .trim();
    while let Some(inner) = value
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
    {
        value = inner.trim();
    }
    let name = value.strip_prefix('\'')?.strip_suffix('\'')?;
    (!name.contains(['\'', '\\'])).then(|| value.to_owned())
}

/// A change the portal reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The `color-scheme` value.
    ColorScheme(u32),
    /// GNOME's `gtk-theme` setting (quoted, see [`parse_gtk_theme_changed`]).
    GtkTheme(String),
}

/// The change in a line of `gdbus monitor`, if it is one that matters.
fn parse_change(line: &str) -> Option<Change> {
    parse_setting_changed(line)
        .map(Change::ColorScheme)
        .or_else(|| parse_gtk_theme_changed(line).map(Change::GtkTheme))
}

/// The value in the reply of `ReadOne` (`(<uint32 1>,)`) or of the older `Read`
/// (`(<<uint32 1>>,)`) as `gdbus call` prints it.
pub fn parse_read_reply(output: &str) -> Option<u32> {
    let inner = output.trim().strip_prefix('(')?.strip_suffix(",)")?;
    variant_uint32(inner)
}

/// The scheme for a portal value. "No preference" (0) is what GNOME reports for its light
/// style, so it is decided like a `color-scheme` of `'default'`: `$GTK_THEME`, then the
/// `gtk-theme` setting (asked only then). `None` for unknown values, or when 0 leaves the
/// answer to a `gtk-theme` query that gave none.
pub fn scheme_for(
    code: u32,
    gtk_theme_env: Option<&str>,
    gtk_theme_setting: impl FnOnce() -> Option<String>,
) -> Option<Scheme> {
    match code {
        1 => Some(Scheme::PatinaDark),
        2 => Some(Scheme::PatinaLight),
        0 => colors::scheme_from_known_hints(Some("default"), gtk_theme_env, gtk_theme_setting),
        _ => None,
    }
}

/// [`scheme_for`] with the hints of this process (from a background thread).
pub(crate) fn scheme_now(code: u32) -> Option<Scheme> {
    scheme_for(code, std::env::var("GTK_THEME").ok().as_deref(), || {
        colors::gsettings_get("gtk-theme")
    })
}

/// The scheme after `change`, given the last `color-scheme` value (`last`, updated): a new value
/// decides as in [`scheme_now`]; a new GTK theme only counts while the value is 0.
fn scheme_after(last: &mut u32, change: Change) -> Option<Scheme> {
    match change {
        Change::ColorScheme(code) => {
            *last = code;
            scheme_now(code)
        }
        Change::GtkTheme(theme) if *last == 0 => {
            scheme_for(0, std::env::var("GTK_THEME").ok().as_deref(), || {
                Some(theme)
            })
        }
        Change::GtkTheme(_) => None,
    }
}

/// Feeds the lines of `gdbus monitor` to `on_change` for every change that matters; lines longer
/// than `MAX_LINE` are skipped whole. Ends at the end of the output, on a read error, or when
/// `on_change` returns false (true is returned then: the receiver is gone).
pub fn read_changes(mut reader: impl BufRead, mut on_change: impl FnMut(Change) -> bool) -> bool {
    let mut line = Vec::new();
    let mut skipping = false;
    loop {
        line.clear();
        match (&mut reader).take(MAX_LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {}
        }
        let complete = line.last() == Some(&b'\n');
        if skipping || !complete {
            // Part of an over-long line: wait for its end.
            skipping = !complete;
            continue;
        }
        if let Some(change) = std::str::from_utf8(&line).ok().and_then(parse_change) {
            if !on_change(change) {
                return true;
            }
        }
    }
}

/// Runs `gdbus` with `args` and returns what it printed if it succeeded within `timeout`
/// (with at most 4 KiB of output).
fn gdbus_output(args: &[&str], timeout: Duration) -> Option<String> {
    // Tests never ask the machine's desktop portal.
    if cfg!(test) {
        return None;
    }
    crate::subprocess::stdout_of(&mut gdbus(args), timeout, 4096)
}

/// A `gdbus` command: no shell, no input, output to a pipe, errors discarded. The process gets
/// SIGTERM if the thread that started it ends (Patina quits or crashes), so no monitor is left.
fn gdbus(args: &[&str]) -> Command {
    let mut command = Command::new("gdbus");
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: between fork and exec the child only calls prctl(2), which is async-signal-safe
    // and touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    command
}

/// The portal's `color-scheme` value; `None` if there is no portal (or no `gdbus`), or it did
/// not answer within `timeout`. A local process (bounded wait): [`READ_TIMEOUT`] from a
/// background thread, shorter on the UI thread.
pub fn read_color_scheme(timeout: Duration) -> Option<u32> {
    let deadline = Instant::now() + timeout;
    let call = |method: &str| {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        // gdbus counts whole seconds; the process is ended after `left` anyway.
        let seconds = left.as_secs().saturating_sub(1).max(1).to_string();
        gdbus_output(
            &[
                "call",
                "--session",
                "--timeout",
                &seconds,
                "--dest",
                DEST,
                "--object-path",
                OBJECT_PATH,
                "--method",
                method,
                "'org.freedesktop.appearance'",
                "'color-scheme'",
            ],
            left,
        )
    };
    call("org.freedesktop.portal.Settings.ReadOne")
        .as_deref()
        .and_then(parse_read_reply)
        .or_else(|| {
            call("org.freedesktop.portal.Settings.Read")
                .as_deref()
                .and_then(parse_read_reply)
        })
}

/// What the watch reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The desktop's scheme (the first value, then every change).
    Scheme(Scheme),
    /// No portal: time to ask `gsettings`.
    Poll,
}

/// The monitor process and whether the stream is gone; shared by the stream and its thread.
#[derive(Default)]
struct Slot {
    stopped: bool,
    child: Option<Child>,
}

fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ends the monitor process, if one runs, and reaps it.
fn end_monitor(slot: &Mutex<Slot>) {
    if let Some(mut child) = lock(slot).child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The stream of [`Event`]s. Dropping it (iced does that when nothing follows the desktop any
/// more) ends the monitor process at once and the thread with it (or the polling timer).
pub struct Watch {
    /// What the portal reports; ends when the portal cannot be used (any more).
    events: mpsc::UnboundedReceiver<Event>,
    slot: Arc<Mutex<Slot>>,
    interval: Duration,
    /// After the portal: `Event::Poll` every `interval`.
    polls: Option<ticker::Ticks<Event>>,
}

impl Stream for Watch {
    type Item = Event;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        let this = &mut *self;
        if this.polls.is_none() {
            match Pin::new(&mut this.events).poll_next(cx) {
                Poll::Ready(None) => {
                    log::info!(target: "patina::colors", "no desktop portal for the colour scheme; asking every {} s", this.interval.as_secs());
                    this.polls = Some(ticker::every(this.interval, || Event::Poll));
                }
                other => return other,
            }
        }
        match &mut this.polls {
            Some(polls) => Pin::new(polls).poll_next(cx),
            None => Poll::Pending,
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut slot = lock(&self.slot);
        slot.stopped = true;
        if let Some(child) = slot.child.as_mut() {
            // The thread sees the end of the output and reaps the process.
            let _ = child.kill();
        }
    }
}

/// Follows the desktop's scheme through the portal, or, without one, sends `Event::Poll` every
/// `interval` for as long as the stream exists.
pub fn watch(interval: Duration) -> Watch {
    let (events_tx, events) = mpsc::unbounded();
    let slot = Arc::new(Mutex::new(Slot::default()));
    let shared = slot.clone();
    // The thread ends with the portal; dropping `events_tx` then makes the stream poll.
    std::thread::spawn(move || follow_portal(&events_tx, &shared));
    Watch {
        events,
        slot,
        interval,
        polls: None,
    }
}

/// Reads the value and follows its changes until the monitor ends, the portal cannot be used
/// (any more), or the stream is gone.
fn follow_portal(events: &mpsc::UnboundedSender<Event>, slot: &Mutex<Slot>) {
    // Tests never listen to the machine's desktop portal (the watch polls instead).
    if cfg!(test) {
        return;
    }
    // The monitor starts first, so a change between the first read and the subscription is not lost.
    let output = {
        let mut slot = lock(slot);
        if slot.stopped {
            return;
        }
        let Ok(mut child) = gdbus(&[
            "monitor",
            "--session",
            "--dest",
            DEST,
            "--object-path",
            OBJECT_PATH,
        ])
        .spawn() else {
            return;
        };
        let output = child.stdout.take();
        slot.child = Some(child);
        output
    };
    let send = |scheme: Option<Scheme>| {
        scheme.is_none_or(|scheme| events.unbounded_send(Event::Scheme(scheme)).is_ok())
    };
    let followed = match (output, read_color_scheme(READ_TIMEOUT)) {
        (Some(output), Some(code)) => {
            let mut last = code;
            if send(scheme_now(code)) {
                read_changes(BufReader::new(output), |change| {
                    send(scheme_after(&mut last, change))
                });
            }
            true
        }
        _ => false,
    };
    end_monitor(slot);
    let gone = lock(slot).stopped || events.is_closed();
    if followed && !gone {
        log::warn!(target: "patina::colors", "the desktop portal monitor ended");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn changed(value: &str) -> String {
        format!("{CHANGED_PREFIX}{value})")
    }

    #[test]
    fn setting_changed_lines_are_read_for_the_colour_scheme_only() {
        assert_eq!(parse_setting_changed(&changed("<uint32 1>")), Some(1));
        assert_eq!(parse_setting_changed(&changed("<uint32 2>")), Some(2));
        assert_eq!(
            parse_setting_changed(&format!("{}\n", changed("<uint32 0>"))),
            Some(0)
        );
        assert_eq!(parse_setting_changed(&changed("<<uint32 1>>")), Some(1));
        let other = [
            // Another key, another namespace, another signal, another object.
            "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.freedesktop.appearance', 'accent-color', <(0.2, 0.4, 0.6)>)".to_owned(),
            "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.gnome.desktop.interface', 'color-scheme', <'prefer-dark'>)".to_owned(),
            "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.freedesktop.appearanceX', 'color-scheme', <uint32 1>)".to_owned(),
            "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.Other ('org.freedesktop.appearance', 'color-scheme', <uint32 1>)".to_owned(),
            "/elsewhere: org.freedesktop.portal.Settings.SettingChanged ('org.freedesktop.appearance', 'color-scheme', <uint32 1>)".to_owned(),
            // Status lines of gdbus.
            "Monitoring signals on object /org/freedesktop/portal/desktop owned by org.freedesktop.portal.Desktop".to_owned(),
            "The name org.freedesktop.portal.Desktop is owned by :1.42".to_owned(),
            String::new(),
            // Malformed values.
            changed("<int32 1>"),
            changed("<uint32 -1>"),
            changed("<uint32 >"),
            changed("<uint32 1"),
            changed("<'dark'>"),
            changed("<uint32 99999999999>"),
            changed("<uint32 1>, 'extra'"),
            CHANGED_PREFIX.to_owned(),
            format!("{CHANGED_PREFIX}<uint32 1>) trailing"),
        ];
        for line in &other {
            assert_eq!(parse_setting_changed(line), None, "{line:?}");
        }
        // Text before the path (another tool's output format) is no match either.
        assert_eq!(
            parse_setting_changed(&format!("x{}", changed("<uint32 1>"))),
            None
        );
    }

    #[test]
    fn read_replies_of_new_and_old_portals() {
        assert_eq!(parse_read_reply("(<uint32 1>,)\n"), Some(1));
        assert_eq!(parse_read_reply("(<uint32 2>,)"), Some(2));
        assert_eq!(
            parse_read_reply("(<<uint32 0>>,)\n"),
            Some(0),
            "Read wraps the value once more"
        );
        for bad in [
            "",
            "()",
            "(<uint32 1>)",
            "<uint32 1>",
            "(<'x'>,)",
            "(<uint32 1>, <uint32 2>)",
            "Error: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown",
        ] {
            assert_eq!(parse_read_reply(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn portal_values_map_to_schemes() {
        let never =
            || -> Option<String> { panic!("gtk-theme is only asked for \"no preference\"") };
        assert_eq!(
            scheme_for(1, Some("Adwaita"), never),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(
            scheme_for(2, Some("Adwaita-dark"), never),
            Some(Scheme::PatinaLight)
        );
        assert_eq!(scheme_for(3, None, never), None);
        assert_eq!(scheme_for(u32::MAX, None, never), None);
        // No preference: decided like gsettings' 'default'.
        assert_eq!(
            scheme_for(0, None, || Some("'Adwaita'".into())),
            Some(Scheme::PatinaLight)
        );
        assert_eq!(
            scheme_for(0, None, || Some("'Yaru-dark'".into())),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(
            scheme_for(0, Some("Adwaita:dark"), never),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(
            scheme_for(0, None, || None),
            None,
            "no answer: nothing changes"
        );
    }

    #[test]
    fn monitor_output_gives_the_changes_in_order() {
        let output = [
            "Monitoring signals on object /org/freedesktop/portal/desktop owned by org.freedesktop.portal.Desktop".to_owned(),
            "The name org.freedesktop.portal.Desktop is owned by :1.42".to_owned(),
            changed("<uint32 1>"),
            "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.gnome.desktop.interface', 'gtk-theme', <'Adwaita'>)".to_owned(),
            changed("<uint32 2>"),
            changed("<uint32 0>"),
        ]
        .join("\n")
            + "\n";
        let mut seen = Vec::new();
        assert!(!read_changes(Cursor::new(output.clone()), |change| {
            seen.push(change);
            true
        }));
        assert_eq!(
            seen,
            [
                Change::ColorScheme(1),
                Change::GtkTheme("'Adwaita'".into()),
                Change::ColorScheme(2),
                Change::ColorScheme(0)
            ]
        );
        // The receiver is gone after the first value: reading stops there.
        let mut seen = Vec::new();
        assert!(read_changes(Cursor::new(output), |change| {
            seen.push(change);
            false
        }));
        assert_eq!(seen, [Change::ColorScheme(1)]);
    }

    fn theme_changed(value: &str) -> String {
        format!("{GTK_THEME_PREFIX}{value})")
    }

    #[test]
    fn gtk_theme_lines_give_the_quoted_name() {
        assert_eq!(
            parse_gtk_theme_changed(&theme_changed("<'Adwaita-dark'>")),
            Some("'Adwaita-dark'".into())
        );
        assert_eq!(
            parse_gtk_theme_changed(&format!("{}\n", theme_changed("<<'Yaru'>>"))),
            Some("'Yaru'".into())
        );
        for bad in [
            theme_changed("<uint32 1>"),
            theme_changed("<'it\\'s'>"),
            theme_changed("<'a'b'>"),
            theme_changed("<'open>"),
            changed("<'Adwaita-dark'>"),
            "/org/freedesktop/portal/desktop: org.freedesktop.portal.Settings.SettingChanged ('org.gnome.desktop.interface', 'icon-theme', <'Adwaita-dark'>)".to_owned(),
        ] {
            assert_eq!(parse_gtk_theme_changed(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_new_gtk_theme_counts_only_while_the_value_is_no_preference() {
        let theme = |name: &str| Change::GtkTheme(format!("'{name}'"));
        let mut last = 1;
        // Dark is chosen explicitly: the theme does not matter.
        assert_eq!(scheme_after(&mut last, theme("Adwaita")), None);
        assert_eq!(
            scheme_after(&mut last, Change::ColorScheme(2)),
            Some(Scheme::PatinaLight)
        );
        assert_eq!(last, 2);
        assert_eq!(scheme_after(&mut last, theme("Adwaita-dark")), None);
        // No preference: the theme decides, and every switch of it is followed.
        last = 0;
        if std::env::var_os("GTK_THEME").is_none() {
            assert_eq!(
                scheme_after(&mut last, theme("Adwaita-dark")),
                Some(Scheme::PatinaDark)
            );
            assert_eq!(
                scheme_after(&mut last, theme("Adwaita")),
                Some(Scheme::PatinaLight)
            );
        }
        assert_eq!(last, 0);
    }

    #[test]
    fn over_long_and_unfinished_lines_are_skipped() {
        let long = format!(
            "{}{}\n",
            changed("<uint32 1>"),
            "x".repeat(MAX_LINE as usize * 2)
        );
        let output = format!("{long}{}\n{}", changed("<uint32 2>"), changed("<uint32 1>"));
        let mut seen = Vec::new();
        read_changes(Cursor::new(output), |code| {
            seen.push(code);
            true
        });
        // The long line is dropped whole; the last one has no line end (the monitor was cut off).
        assert_eq!(seen, [Change::ColorScheme(2)]);
        // Not UTF-8: skipped, the next line still counts.
        let mut bytes = b"\xff\xfe garbage\n".to_vec();
        bytes.extend_from_slice(format!("{}\n", changed("<uint32 2>")).as_bytes());
        let mut seen = Vec::new();
        read_changes(Cursor::new(bytes), |code| {
            seen.push(code);
            true
        });
        assert_eq!(seen, [Change::ColorScheme(2)]);
    }

    #[test]
    fn without_the_portal_the_watch_polls() {
        use iced::futures::StreamExt;
        let (tx, events) = mpsc::unbounded();
        let mut watch = Watch {
            events,
            slot: Arc::new(Mutex::new(Slot::default())),
            interval: Duration::from_millis(20),
            polls: None,
        };
        let light = Event::Scheme(Scheme::PatinaLight);
        tx.unbounded_send(light).unwrap();
        // The portal thread ends (no portal, or its monitor ended): the timer takes over.
        drop(tx);
        let got: Vec<Event> = iced::futures::executor::block_on(watch.by_ref().take(3).collect());
        assert_eq!(got, [light, Event::Poll, Event::Poll]);
    }
}
