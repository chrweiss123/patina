// SPDX-License-Identifier: GPL-3.0-or-later
//! The notice when a long command ends where nobody sees it ("done notice").
//!
//! A command counts when it ran at least `[notifications] finished_after_secs` (and
//! `[notifications] enabled` is on). It is recognised by the shell integration's marks
//! (OSC 133, with the exit code) or, without them, by a `user@host` prompt coming back after
//! Enter (see `Watch`; no exit code then). The duration is always measured by Patina itself.
//! Enter at a prompt that waits starts a new watch (one left over is replaced); Enter at a
//! marked prompt drops it, the marks report that command.
//!
//! What follows ([`decide`]):
//! * a notice at the bottom of the window the user works in, when the pane is not on the
//!   screen of that window (another tab or window, a maximised other pane, the hidden
//!   dropdown). A click on it shows the pane (`App::reveal_pane`). Several endings while it is
//!   shown are summed up into one notice, so a broadcast to many hidden panes does not flicker.
//!   A minimised window gets none; while no window is on the screen the notice is held and
//!   shows in the first window that comes back;
//! * a mark on the pane's tab while that tab is in the background;
//! * a desktop notification (`notify.rs`) only when switched on (off by default), only for a
//!   local pane with the shell integration (no ssh or tsh in its foreground), and only when
//!   nobody looks at the pane.
//!
//! The notice's text is Patina's own: the pane's name the user gave it, the host it was
//! opened for, the checked `user@host` of its prompt or its tab's number; never a command,
//! a title or output of the pane.

use std::time::{Duration, Instant};

use iced::Task;

use crate::blocks::{format_duration, FinishedBlock};
use crate::config::Notifications;
use crate::i18n::{fill, tr};
use crate::notify::{self, TabMark};
use crate::session::PaneId;
use crate::toast::Toast;
use crate::windows::WinKey;
use crate::{App, Message};

/// Longest pane label in a notice, in characters.
const MAX_PANE_CHARS: usize = 40;

/// How the end of the command was recognised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The shell integration's marks (OSC 133).
    Marks,
    /// A `user@host` prompt came back after Enter.
    Prompt,
}

/// A command that ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) exit: Option<i32>,
    pub(crate) duration: Duration,
    pub(crate) source: Source,
}

impl Ended {
    /// The command failed (a known exit code other than 0).
    fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }
}

/// Where the pane of the command is and who can see it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// Its tab is the window's visible one.
    pub(crate) tab_active: bool,
    /// It is not hidden by a maximised other pane of its tab.
    pub(crate) shown_in_tab: bool,
    /// Its window is not on the screen (the hidden dropdown, a minimised window).
    pub(crate) window_hidden: bool,
    /// Its window is the one the user works in.
    pub(crate) window_current: bool,
    /// Its window has the keyboard focus.
    pub(crate) window_focused: bool,
    /// It shows a remote host (opened through the host picker or a group). A local pane with
    /// ssh or tsh in its foreground is checked after the decision (`long_command_ended`).
    pub(crate) remote: bool,
}

impl Seen {
    /// The pane is on the screen: its tab is shown, no other pane is maximised over it and its
    /// window is not hidden.
    fn visible(&self) -> bool {
        self.tab_active && self.shown_in_tab && !self.window_hidden
    }
}

/// What to do about an ended command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tell {
    /// A notice in the window the user works in.
    pub(crate) notice: bool,
    /// A mark for the pane's tab.
    pub(crate) mark: Option<TabMark>,
    /// A desktop notification (still subject to the rate limit of `notify.rs`).
    pub(crate) desktop: bool,
}

/// The decision table of the module docs.
pub(crate) fn decide(settings: &Notifications, ended: &Ended, seen: &Seen) -> Tell {
    let threshold = Duration::from_secs(u64::from(settings.finished_after_secs));
    if !settings.enabled || ended.duration < threshold {
        return Tell::default();
    }
    let visible = seen.visible();
    Tell {
        notice: !(visible && seen.window_current),
        mark: (!seen.tab_active).then(|| mark_for(ended.exit)),
        // A remote program can make up a command's end (and its program name): it never
        // reaches the desktop. Nor does a prompt coming back (no exit code, often remote).
        desktop: settings.desktop
            && !seen.remote
            && ended.source == Source::Marks
            && !(visible && seen.window_focused),
    }
}

/// The tab mark for an exit code: a check for 0, a warning for others, a grey check when
/// it is not known.
pub(crate) fn mark_for(exit: Option<i32>) -> TabMark {
    match exit {
        Some(0) => TabMark::Success,
        Some(_) => TabMark::Failure,
        None => TabMark::Ended,
    }
}

/// The notice for one command in the pane labelled `pane`.
pub(crate) fn notice_text(pane: &str, ended: &Ended) -> String {
    let duration = format_duration(ended.duration);
    match ended.exit {
        Some(code) => fill(
            if code == 0 {
                tr("Command finished in {pane} (exit {code}) · {duration}")
            } else {
                tr("Command failed in {pane} (exit {code}) · {duration}")
            },
            &[
                ("pane", pane),
                ("code", &code.to_string()),
                ("duration", &duration),
            ],
        ),
        None => fill(
            tr("Command finished in {pane} · {duration}"),
            &[("pane", pane), ("duration", &duration)],
        ),
    }
}

/// A command started with Enter at a `user@host` prompt the shell integration did not mark:
/// it ended when the next such prompt shows (`userhost::Tracker::prompt_count`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Watch {
    started: Instant,
    prompts: u64,
}

impl Watch {
    /// The watch for Enter at `now`, while `prompt` (`Tracker::unmarked_prompt`) says that such
    /// a prompt waits; `None` otherwise.
    pub(crate) fn start(prompt: Option<u64>, now: Instant) -> Option<Watch> {
        prompt.map(|prompts| Watch {
            started: now,
            prompts,
        })
    }

    /// When Enter started the command (the job overview).
    pub(crate) fn started(&self) -> Instant {
        self.started
    }

    /// How long the command ran, once a new prompt came (`fresh`: the label is not stale;
    /// `count`: the prompts so far); `None` while it runs.
    pub(crate) fn ended(&self, fresh: bool, count: u64, now: Instant) -> Option<Duration> {
        (fresh && count != self.prompts).then(|| now.saturating_duration_since(self.started))
    }
}

/// Whether `argv` (the command line of the terminal's foreground process) is an interactive
/// shell: a known shell without a command (`-c`) or a script to run. Options that take a
/// value (bash `--rcfile`/`--init-file`, fish `-C`/`--init-command`, `-o`) are skipped with it, so
/// a shell set up by the shell integration counts; `bash script.sh` does not.
pub(crate) fn interactive_shell(argv: &[String]) -> bool {
    const SHELLS: [&str; 10] = [
        "sh", "bash", "dash", "zsh", "fish", "ksh", "mksh", "tcsh", "csh", "ash",
    ];
    let Some(first) = argv.first() else {
        return false;
    };
    // A login shell's name starts with a dash.
    let mut name = first
        .rsplit('/')
        .next()
        .unwrap_or(first)
        .trim_start_matches('-');
    let mut rest = &argv[1..];
    if name == "busybox" {
        match rest.split_first() {
            Some((applet, more)) if applet == "sh" || applet == "ash" => {
                name = applet;
                rest = more;
            }
            _ => return false,
        }
    }
    if !SHELLS.contains(&name) {
        return false;
    }
    let takes_value = |arg: &str| match name {
        "bash" => matches!(arg, "--rcfile" | "--init-file" | "-o" | "+o"),
        "fish" => matches!(arg, "-C" | "--init-command"),
        "tcsh" | "csh" => false,
        _ => matches!(arg, "-o" | "+o"),
    };
    let mut args = rest.iter();
    while let Some(arg) = args.next() {
        if takes_value(arg) {
            args.next();
        } else if arg == "--" {
            // What follows is a script and its arguments.
            return args.next().is_none();
        } else if arg.starts_with("--") {
            // `--login`, `--norc`, `--init-command=...`, ...
            if arg == "--command" || arg.starts_with("--command=") {
                return false;
            }
        } else if let Some(short) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('+')) {
            if short.contains('c') {
                return false;
            }
        } else {
            // A script.
            return false;
        }
    }
    true
}

/// The endings one notice stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Batch {
    /// The window that shows the notice; `None` while it is held because no window is on
    /// the screen (it shows in the next window that comes back, see `show_held_notice`).
    window: Option<WinKey>,
    count: usize,
    failed: usize,
    latest: PaneId,
    first_failed: Option<PaneId>,
    /// The text while it stands for one command.
    single: String,
}

impl Batch {
    fn new(pane: PaneId, failed: bool, single: String) -> Self {
        Self {
            window: None,
            count: 1,
            failed: usize::from(failed),
            latest: pane,
            first_failed: failed.then_some(pane),
            single,
        }
    }

    fn add(&mut self, pane: PaneId, failed: bool) {
        self.count += 1;
        self.latest = pane;
        if failed {
            self.failed += 1;
            self.first_failed.get_or_insert(pane);
        }
    }

    /// "Command finished in …" for one, "3 commands finished · 1 failed" for more.
    fn text(&self) -> String {
        if self.count == 1 {
            return self.single.clone();
        }
        let count = self.count.to_string();
        if self.failed > 0 {
            fill(
                tr("{count} commands finished · {failed} failed"),
                &[("count", &count), ("failed", &self.failed.to_string())],
            )
        } else {
            fill(tr("{count} commands finished"), &[("count", &count)])
        }
    }

    /// Where a click goes: the first pane that failed, else the newest.
    fn target(&self) -> PaneId {
        self.first_failed.unwrap_or(self.latest)
    }
}

impl App {
    /// A long command may have ended in pane `id` (`info`: what the shell integration saw;
    /// `None` for a prompt coming back): marks its tab, shows the notice and sends the desktop
    /// notification as `decide` says. The window that has the pane acts meanwhile.
    pub(crate) fn long_command_ended(
        &mut self,
        id: PaneId,
        ended: Ended,
        info: Option<&FinishedBlock>,
    ) {
        let Some(owner) = self.owner_of(id) else {
            return;
        };
        let back = self.w.key;
        self.make_acting(owner);
        let tell = self.mark_and_notify(id, &ended, info);
        self.make_acting(back);
        if tell.notice {
            self.put_notice(id, &ended);
        }
    }

    /// The command `done_watch` waited for in pane `id` ended after `duration`: its prompt came
    /// back (no exit code). See `long_command_ended`.
    pub(crate) fn prompt_ended(&mut self, id: PaneId, duration: Duration) {
        let ended = Ended {
            exit: None,
            duration,
            source: Source::Prompt,
        };
        self.long_command_ended(id, ended, None);
    }

    /// The tab mark and the desktop notification for a command that ended in pane `id` of
    /// the acting window.
    fn mark_and_notify(&mut self, id: PaneId, ended: &Ended, info: Option<&FinishedBlock>) -> Tell {
        let Some((index, handle)) = self.locate(id) else {
            return Tell::default();
        };
        let tab = &self.w.tabs[index];
        let Some(pane) = tab.panes.get(handle) else {
            return Tell::default();
        };
        let seen = Seen {
            tab_active: index == self.w.active,
            shown_in_tab: tab.panes.maximized().is_none_or(|shown| shown == handle),
            window_hidden: self.w.hidden() || self.w.minimised,
            window_current: self.w.key == self.current,
            window_focused: self.w.focused,
            remote: pane.launch.is_some(),
        };
        let name = pane.name.clone();
        let mut tell = decide(&self.settings.notifications, ended, &seen);
        // ssh or tsh typed into a local pane: the marks may come from the other host. Looked
        // up (two small /proc reads) only when a notification would go out; the rule of images
        // and of copying host names.
        if tell.desktop && pane.foreground_connection().is_some() {
            tell.desktop = false;
        }
        if let Some(mark) = tell.mark {
            let tab = &mut self.w.tabs[index];
            tab.finished = Some(TabMark::merged(tab.finished, mark));
        }
        if let Some(info) = info.filter(|_| tell.desktop) {
            let ctx = notify::Context {
                pane: id,
                pane_name: name.as_deref(),
                pane_visible: seen.visible(),
                window_focused: seen.window_focused,
                now: Instant::now(),
            };
            if let Some(notification) = notify::should_notify(
                &self.settings.notifications,
                info,
                &ctx,
                &mut self.notify_rate,
            ) {
                // Presentation mode: the desktop shows it on the shared screen too.
                let notification = notify::Notification {
                    summary: self.present_text(notification.summary),
                    body: self.present_text(notification.body),
                };
                self.notifier.send(notify::notify_argv(&notification));
            }
        }
        tell
    }

    /// The window the notice goes to: the current one, or (while that is the hidden dropdown
    /// or minimised) the visible window used last. `None` while no window is on the screen.
    pub(crate) fn notice_window(&self) -> Option<WinKey> {
        let on_screen = |win: &crate::Win| !win.hidden() && !win.minimised;
        if self.win(self.current).is_some_and(on_screen) {
            return Some(self.current);
        }
        self.windows()
            .filter(|&win| on_screen(win))
            .max_by_key(|win| win.serial)
            .map(|win| win.key)
    }

    /// How the notice in window `notice` names pane `id`: the name the user gave it, the host
    /// it was opened for, the `user@host` of its prompt or its tab's number; with its window
    /// when that is another one (not for a held notice, `None`).
    pub(crate) fn notice_label(&self, id: PaneId, notice: Option<WinKey>) -> String {
        let Some(owner) = self.owner_of(id) else {
            return String::new();
        };
        let Some(win) = self.win(owner) else {
            return String::new();
        };
        let Some((index, handle)) = win.locate(id) else {
            return String::new();
        };
        let label = win.tabs[index]
            .panes
            .get(handle)
            .and_then(|pane| {
                pane.name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| pane.launch.as_ref().map(|l| l.host.clone()))
                    .or_else(|| pane.prompt.current().map(|i| i.label()))
            })
            .unwrap_or_else(|| fill(tr("tab {number}"), &[("number", &(index + 1).to_string())]));
        let label = notify::clean(&label, MAX_PANE_CHARS);
        if notice.is_none_or(|key| key == owner) {
            return label;
        }
        match self.window_name(owner) {
            Some(window) => format!("{label} · {window}"),
            None => label,
        }
    }

    /// Shows the notice for pane `id`, summed up with the one that is shown (or held) if any.
    /// While no window is on the screen (all minimised), the notice is held: an 8 s hint in a
    /// minimised window would expire unseen.
    fn put_notice(&mut self, id: PaneId, ended: &Ended) {
        let window = self.notice_window();
        let now = Instant::now();
        let failed = ended.failed();
        let merge = self
            .done_batch
            .as_ref()
            .is_some_and(|batch| match batch.window {
                None => true,
                Some(shown) => {
                    window == Some(shown)
                        && self
                            .win(shown)
                            .and_then(|win| win.toast.as_ref())
                            .is_some_and(|toast| toast.action.is_some() && toast.shown_at(now))
                }
            });
        let mut batch = match self.done_batch.take() {
            Some(mut batch) if merge => {
                batch.add(id, failed);
                batch
            }
            _ => Batch::new(
                id,
                failed,
                notice_text(&self.notice_label(id, window), ended),
            ),
        };
        batch.window = window;
        if let Some(win) = window.and_then(|key| self.win_mut(key)) {
            win.toast = Some(Toast::with_action(batch.text(), now, batch.target()));
        }
        self.done_batch = Some(batch);
    }

    /// The acting window is on the screen again (it got the focus, or the window system says
    /// it is not minimised): the notice held while no window was on the screen shows there.
    pub(crate) fn show_held_notice(&mut self) {
        if self.w.window.is_none() || self.w.hidden() || self.w.minimised {
            return;
        }
        let Some(batch) = self
            .done_batch
            .as_mut()
            .filter(|batch| batch.window.is_none())
        else {
            return;
        };
        batch.window = Some(self.w.key);
        self.w.toast = Some(Toast::with_action(
            batch.text(),
            Instant::now(),
            batch.target(),
        ));
    }

    /// A click on the notice: shows its pane (window forward, tab selected, pane focused).
    pub(crate) fn toast_jump(&mut self, id: PaneId) -> Task<Message> {
        self.w.toast = None;
        self.done_batch = None;
        match self.reveal_pane(id) {
            Some(revealed) => self.finish_reveal(revealed),
            None => {
                self.show_toast(tr("This pane is closed.").to_owned());
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};
    use crate::modules::broadcast::ring::Origin;
    use crate::notify::tests::Recorder;
    use crate::session::Shell;
    use std::sync::Arc;

    fn settings() -> Notifications {
        Notifications {
            enabled: true,
            desktop: true,
            finished_after_secs: 10,
            agents: true,
            agent_quiet_secs: crate::config::DEFAULT_AGENT_QUIET_SECS,
        }
    }

    fn ended(exit: Option<i32>, secs: u64, source: Source) -> Ended {
        Ended {
            exit,
            duration: Duration::from_secs(secs),
            source,
        }
    }

    /// The pane is on the screen of the current, focused window.
    fn looking() -> Seen {
        Seen {
            tab_active: true,
            shown_in_tab: true,
            window_hidden: false,
            window_current: true,
            window_focused: true,
            remote: false,
        }
    }

    #[test]
    fn the_decision_table() {
        let s = settings();
        let marks = ended(Some(3), 42, Source::Marks);
        let tell = |seen: Seen| decide(&s, &marks, &seen);
        // Seen: nothing.
        assert_eq!(tell(looking()), Tell::default());
        // Another tab: notice, mark, desktop.
        let other_tab = Seen {
            tab_active: false,
            ..looking()
        };
        assert_eq!(
            tell(other_tab),
            Tell {
                notice: true,
                mark: Some(TabMark::Failure),
                desktop: true
            }
        );
        // Hidden by a maximised pane of the shown tab: notice and desktop, no mark.
        let maximised = Seen {
            shown_in_tab: false,
            ..looking()
        };
        assert_eq!(
            tell(maximised),
            Tell {
                notice: true,
                mark: None,
                desktop: true
            }
        );
        // The hidden dropdown with its tab active: notice, no mark.
        let dropdown = Seen {
            window_hidden: true,
            window_current: false,
            window_focused: false,
            ..looking()
        };
        let got = tell(dropdown);
        assert!(got.notice && got.mark.is_none() && got.desktop);
        // Another window, on the screen and shown there: notice; the desktop only when that
        // window has no focus.
        let other_window = Seen {
            window_current: false,
            ..looking()
        };
        assert_eq!(
            tell(other_window),
            Tell {
                notice: true,
                mark: None,
                desktop: false
            }
        );
        let other_unfocused = Seen {
            window_focused: false,
            ..other_window
        };
        assert!(tell(other_unfocused).desktop);
        // The current window in the background, the pane on its screen: no notice (it would
        // expire unseen), only the desktop.
        let background = Seen {
            window_focused: false,
            ..looking()
        };
        assert_eq!(
            tell(background),
            Tell {
                notice: false,
                mark: None,
                desktop: true
            }
        );
    }

    #[test]
    fn remote_panes_and_prompts_never_reach_the_desktop() {
        let s = settings();
        let away = Seen {
            tab_active: false,
            window_focused: false,
            ..looking()
        };
        let remote = Seen {
            remote: true,
            ..away
        };
        let tell = decide(&s, &ended(Some(1), 99, Source::Marks), &remote);
        assert!(tell.notice);
        assert_eq!(tell.mark, Some(TabMark::Failure));
        assert!(!tell.desktop);
        // Without an exit code: the neutral mark.
        let tell = decide(&s, &ended(None, 99, Source::Marks), &away);
        assert!(tell.notice && tell.desktop);
        assert_eq!(tell.mark, Some(TabMark::Ended));
        // A prompt coming back: notice and mark, never the desktop.
        let tell = decide(&s, &ended(None, 99, Source::Prompt), &away);
        assert!(tell.notice);
        assert_eq!(tell.mark, Some(TabMark::Ended));
        assert!(!tell.desktop);
        // Off by default.
        let tell = decide(
            &Notifications::default(),
            &ended(Some(1), 99, Source::Marks),
            &away,
        );
        assert!(tell.notice && !tell.desktop);
    }

    #[test]
    fn short_commands_and_switched_off_notices_do_nothing() {
        let away = Seen {
            tab_active: false,
            window_current: false,
            window_focused: false,
            ..looking()
        };
        assert_eq!(
            decide(&settings(), &ended(Some(1), 9, Source::Marks), &away),
            Tell::default()
        );
        assert_ne!(
            decide(&settings(), &ended(Some(1), 10, Source::Marks), &away),
            Tell::default()
        );
        let off = Notifications {
            enabled: false,
            ..settings()
        };
        assert_eq!(
            decide(&off, &ended(Some(1), 500, Source::Marks), &away),
            Tell::default(),
            "desktop alone does nothing while notices are off"
        );
    }

    #[test]
    fn marks_follow_the_exit_code() {
        assert_eq!(mark_for(Some(0)), TabMark::Success);
        assert_eq!(mark_for(Some(2)), TabMark::Failure);
        assert_eq!(mark_for(Some(-1)), TabMark::Failure);
        assert_eq!(mark_for(None), TabMark::Ended);
    }

    #[test]
    fn notice_texts_in_both_languages() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        set_language(Lang::En);
        let ok = ended(Some(0), 42, Source::Marks);
        let bad = ended(Some(3), 42, Source::Marks);
        let unknown = ended(None, 125, Source::Marks);
        assert_eq!(
            notice_text("web-01", &ok),
            "Command finished in web-01 (exit 0) · 42.0 s"
        );
        assert_eq!(
            notice_text("web-01", &bad),
            "Command failed in web-01 (exit 3) · 42.0 s"
        );
        assert_eq!(
            notice_text("build", &unknown),
            "Command finished in build · 2 m 05 s"
        );
        set_language(Lang::De);
        assert_eq!(
            notice_text("web-01", &ok),
            "Befehl in web-01 beendet (Exit 0) · 42,0 s"
        );
        assert_eq!(
            notice_text("web-01", &bad),
            "Befehl in web-01 fehlgeschlagen (Exit 3) · 42,0 s"
        );
        assert_eq!(
            notice_text("build", &unknown),
            "Befehl in build beendet · 2 m 05 s"
        );
    }

    #[test]
    fn a_watch_starts_at_an_unmarked_prompt_and_ends_with_the_next() {
        let t0 = Instant::now();
        assert_eq!(Watch::start(None, t0), None, "no unmarked prompt waits");
        let watch = Watch::start(Some(4), t0).expect("a watch");
        let later = t0 + Duration::from_secs(12);
        assert_eq!(watch.ended(true, 4, later), None, "the same prompt");
        assert_eq!(watch.ended(false, 5, later), None, "the label is stale");
        assert_eq!(watch.ended(true, 5, later), Some(Duration::from_secs(12)));
        assert_eq!(
            watch.ended(true, 9, t0),
            Some(Duration::ZERO),
            "never negative"
        );
    }

    #[test]
    fn a_batch_sums_up_and_points_at_the_first_failure() {
        let mut batch = Batch::new(1, false, "single".into());
        assert_eq!(batch.text(), "single");
        assert_eq!(batch.target(), 1);
        batch.add(2, false);
        assert_eq!(batch.text(), "2 commands finished");
        assert_eq!(batch.target(), 2, "the newest");
        batch.add(3, true);
        batch.add(4, true);
        batch.add(5, false);
        assert_eq!(batch.text(), "5 commands finished · 2 failed");
        assert_eq!(batch.target(), 3, "the first that failed");
        let failed_first = Batch::new(7, true, "x".into());
        assert_eq!(failed_first.target(), 7);
    }

    // -----------------------------------------------------------------------------------
    // In the app (panes run `sleep`; the recorder stands in for notify-send)
    // -----------------------------------------------------------------------------------

    fn app() -> (App, Recorder) {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        let recorder = Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        (app, recorder)
    }

    fn finish(app: &mut App, pane: PaneId, exit: Option<i32>, secs: u64) {
        let _ = app.update(Message::CommandFinished {
            pane,
            info: notify::tests::finished("make --token=hunter2", exit, Some(secs)),
        });
    }

    /// The text and the pane of the current window's hint.
    fn notice(app: &App) -> Option<(String, Option<PaneId>)> {
        app.w
            .toast
            .as_ref()
            .map(|toast| (toast.text.clone(), toast.action))
    }

    fn first_pane(app: &App, key: WinKey) -> PaneId {
        let win = app.win(key).expect("window");
        win.tab().panes.iter().next().expect("pane").1.id
    }

    #[test]
    fn a_command_in_a_background_tab_shows_a_notice_and_marks_the_tab() {
        let (mut app, recorder) = app();
        let first = app.focused().id;
        app.new_tab();
        finish(&mut app, first, Some(3), 42);
        assert_eq!(
            notice(&app),
            Some((
                "Command failed in tab 1 (exit 3) · 42.0 s".to_owned(),
                Some(first)
            ))
        );
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Failure));
        assert!(recorder.sent().is_empty(), "the desktop part is off");
        let _ = app.view();
        // The click shows the pane: its tab comes to the front, the mark and the notice go.
        let _ = app.update(Message::ToastJump(first));
        assert_eq!(app.w.active, 0);
        assert_eq!(app.focused().id, first);
        assert_eq!(app.w.tabs[0].finished, None);
        assert!(app.w.toast.is_none());
        assert!(app.done_batch.is_none());
    }

    #[test]
    fn a_command_in_the_pane_on_the_screen_says_nothing() {
        let (mut app, recorder) = app();
        app.settings.notifications.desktop = true;
        let pane = app.focused().id;
        finish(&mut app, pane, Some(1), 500);
        assert!(app.w.toast.is_none());
        assert_eq!(app.w.tabs[0].finished, None);
        assert!(recorder.sent().is_empty());
        // Short commands elsewhere neither.
        app.new_tab();
        finish(&mut app, pane, Some(1), 3);
        assert!(app.w.toast.is_none());
        assert_eq!(app.w.tabs[0].finished, None);
    }

    /// A remote program can send OSC 133 marks of its own: the notice and the mark are Patina's
    /// own texts and signs, the desktop never hears of it.
    #[test]
    fn panes_with_a_remote_host_never_send_a_desktop_notification() {
        let (mut app, recorder) = app();
        app.settings.notifications.desktop = true;
        let remote = app.focused().id;
        app.pane_mut(remote).expect("pane").launch = Some(crate::connection::Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: Some("admin".into()),
            connect: crate::hosts::Connect::Ssh,
        });
        app.new_tab();
        finish(&mut app, remote, Some(1), 99);
        let (text, action) = notice(&app).expect("a notice");
        assert_eq!(text, "Command failed in web01 (exit 1) · 1 m 39 s");
        assert!(!text.contains("make") && !text.contains("hunter2"));
        assert_eq!(action, Some(remote));
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Failure));
        assert!(recorder.sent().is_empty(), "no desktop notification");
        // A local pane in the same place does send one.
        let local = app.focused().id;
        app.new_tab();
        finish(&mut app, local, Some(0), 99);
        assert_eq!(recorder.sent().len(), 1);
    }

    /// ssh typed by hand into a local pane: the remote shell's marks never reach the desktop.
    /// (The pane runs bash under the name `ssh`; nothing connects anywhere.)
    #[test]
    fn a_local_pane_running_ssh_sends_no_desktop_notification() {
        let fake_ssh = ["bash", "-c", "exec -a ssh bash -c 'read -r _' db1"];
        let shell = Shell::new(
            "/usr/bin/env".to_owned(),
            fake_ssh.map(str::to_owned).to_vec(),
        );
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        let recorder = Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        app.settings.notifications.desktop = true;
        let pane = app.focused().id;
        let end = Instant::now() + Duration::from_secs(5);
        let mut argv = None;
        while Instant::now() < end {
            argv = app.focused().session.foreground_command();
            if argv
                .as_ref()
                .and_then(|argv| argv.first())
                .is_some_and(|arg0| arg0 == "ssh")
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let argv = argv.expect("a foreground program");
        assert!(crate::picker::seen_connection(&argv).is_some(), "{argv:?}");
        assert!(app.focused().launch.is_none(), "a local pane");
        app.new_tab();
        finish(&mut app, pane, Some(1), 99);
        assert!(notice(&app).is_some(), "the notice still shows");
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Failure));
        assert!(recorder.sent().is_empty(), "no desktop notification");
    }

    #[test]
    fn endings_while_a_notice_is_shown_are_summed_up() {
        let (mut app, _) = app();
        let a = app.focused().id;
        app.new_tab();
        let b = app.focused().id;
        app.new_tab();
        finish(&mut app, a, Some(0), 20);
        finish(&mut app, b, Some(2), 20);
        assert_eq!(
            notice(&app),
            Some(("2 commands finished · 1 failed".to_owned(), Some(b)))
        );
        finish(&mut app, a, Some(0), 20);
        assert_eq!(
            notice(&app),
            Some(("3 commands finished · 1 failed".to_owned(), Some(b)))
        );
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Success));
        assert_eq!(app.w.tabs[1].finished, Some(TabMark::Failure));
        // The click goes to the pane that failed.
        let _ = app.update(Message::ToastJump(b));
        assert_eq!(app.focused().id, b);
        // A notice that was dismissed starts a new count.
        finish(&mut app, a, Some(0), 20);
        let _ = app.update(Message::ToastDismiss);
        finish(&mut app, a, Some(0), 20);
        assert_eq!(
            notice(&app).map(|(text, _)| text),
            Some("Command finished in tab 1 (exit 0) · 20.0 s".to_owned())
        );
        // So does another hint that replaced it.
        app.show_toast("Result copied.".into());
        finish(&mut app, a, Some(0), 20);
        assert_eq!(
            notice(&app).map(|(text, _)| text),
            Some("Command finished in tab 1 (exit 0) · 20.0 s".to_owned())
        );
    }

    #[test]
    fn a_notice_for_a_closed_pane_says_so() {
        let (mut app, _) = app();
        let _ = app.update(Message::ToastJump(98_765));
        assert_eq!(
            notice(&app),
            Some(("This pane is closed.".to_owned(), None))
        );
    }

    #[test]
    fn a_command_in_another_window_shows_the_notice_where_the_user_works() {
        let (mut app, recorder) = app();
        let first = app.w.key;
        let pane = app.focused().id;
        // The pane's tab is in the background of the first window.
        app.new_tab();
        let second = app.open_window_for_test();
        assert_eq!(app.current, second);
        finish(&mut app, pane, Some(0), 42);
        assert_eq!(app.w.key, second);
        assert_eq!(
            notice(&app),
            Some((
                "Command finished in tab 1 · Window 1 (exit 0) · 42.0 s".to_owned(),
                Some(pane)
            ))
        );
        assert!(app.win(first).expect("first").toast.is_none());
        assert_eq!(
            app.win(first).expect("first").tabs[0].finished,
            Some(TabMark::Success)
        );
        assert!(recorder.sent().is_empty());
        let _ = app.view();
        // The click: the first window shows the pane's tab with the pane focused.
        let _ = app.update(Message::ToastJump(pane));
        let win = app.win(first).expect("first");
        assert_eq!(win.active, 0);
        assert_eq!(win.tabs[0].finished, None);
        let (index, handle) = win.locate(pane).expect("pane");
        assert_eq!(win.tabs[index].focus(), handle);
        assert!(app.win(second).expect("second").toast.is_none());
        if !crate::startup::on_wayland() {
            assert_eq!(app.current, first);
        }
    }

    #[test]
    fn a_command_in_the_hidden_dropdown_shows_a_notice_and_the_click_shows_it() {
        let (mut app, _) = app();
        let main = app.w.key;
        let tab = app.fresh_tab(None).expect("tab");
        let dropdown = app.add_hidden_dropdown(vec![tab], 0);
        assert!(app.win(dropdown).expect("dropdown").hidden());
        let pane = first_pane(&app, dropdown);
        finish(&mut app, pane, Some(0), 42);
        assert_eq!(app.w.key, main);
        assert_eq!(
            notice(&app),
            Some((
                "Command finished in tab 1 · Dropdown (exit 0) · 42.0 s".to_owned(),
                Some(pane)
            ))
        );
        // Its tab is the dropdown's visible one: no mark.
        assert_eq!(app.win(dropdown).expect("dropdown").tabs[0].finished, None);
        let _ = app.update(Message::ToastJump(pane));
        assert!(!app.win(dropdown).expect("dropdown").hidden(), "shown");
        assert!(app.win(main).expect("main").toast.is_none());
    }

    #[test]
    fn no_window_on_the_screen_holds_the_notice_and_marks_the_tab() {
        let (mut app, _) = app();
        let pane = app.focused().id;
        app.new_tab();
        // Only the hidden dropdown would be left: there is nowhere to show a notice.
        app.w.dropdown = true;
        app.w.window = None;
        assert_eq!(app.notice_window(), None);
        let ended = Ended {
            exit: Some(0),
            duration: Duration::from_secs(42),
            source: Source::Marks,
        };
        app.long_command_ended(pane, ended, None);
        assert!(app.w.toast.is_none());
        assert_eq!(
            app.done_batch.as_ref().map(|batch| batch.window),
            Some(None)
        );
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Success));
        // The window comes back: the notice shows there.
        app.w.window = Some(iced::window::Id::unique());
        app.w.dropdown = false;
        let _ = app.update(Message::WindowFocus(true));
        assert_eq!(
            notice(&app),
            Some((
                "Command finished in tab 1 (exit 0) · 42.0 s".to_owned(),
                Some(pane)
            ))
        );
    }

    /// A notice in a minimised window would expire unseen: it waits until the window is back.
    #[test]
    fn a_notice_waits_while_the_window_is_minimised() {
        let (mut app, _) = app();
        let pane = app.focused().id;
        app.w.minimised = true;
        finish(&mut app, pane, Some(0), 42);
        assert_eq!(app.notice_window(), None);
        assert!(app.w.toast.is_none(), "not into the minimised window");
        assert_eq!(app.w.tabs[0].finished, None, "its tab is the shown one");
        // A second ending meanwhile is summed up.
        finish(&mut app, pane, Some(2), 42);
        assert!(app.w.toast.is_none());
        let _ = app.update(Message::WindowFocus(true));
        assert!(!app.w.minimised);
        assert_eq!(
            notice(&app),
            Some(("2 commands finished · 1 failed".to_owned(), Some(pane)))
        );
        // Shown now: the next focus changes nothing, the click shows the pane.
        app.w.toast = None;
        let _ = app.update(Message::WindowFocus(true));
        assert!(app.w.toast.is_none());
        // The window system saying "not minimised" shows a held notice too.
        app.w.minimised = true;
        app.done_batch = None;
        finish(&mut app, pane, Some(0), 42);
        assert!(app.w.toast.is_none());
        app.w.focused = false;
        let _ = app.update(Message::Minimised(Some(false)));
        assert!(notice(&app).is_some());
    }

    #[test]
    fn a_notice_skips_a_minimised_window_for_a_visible_one() {
        let (mut app, _) = app();
        let first = app.w.key;
        let pane = app.focused().id;
        app.new_tab();
        let second = app.open_window_for_test();
        assert_eq!(app.w.key, second);
        app.w.minimised = true;
        finish(&mut app, pane, Some(0), 42);
        assert!(app.win(second).expect("second").toast.is_none());
        let shown = app.win(first).expect("first");
        assert_eq!(
            shown.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Command finished in tab 1 (exit 0) · 42.0 s")
        );
        assert_eq!(shown.tabs[0].finished, Some(TabMark::Success));
    }

    #[test]
    fn interactive_shells_are_told_from_scripts_and_commands() {
        let argv = |line: &str| -> Vec<String> { line.split(' ').map(str::to_owned).collect() };
        for shell in [
            "/bin/sh",
            "-bash",
            "bash --rcfile /run/user/1000/patina/shell-integration/bashrc",
            "/usr/bin/zsh -l",
            "zsh -i",
            "fish --init-command source",
            "fish -C source --login",
            "dash -o vi",
            "busybox sh",
            "/usr/bin/bash --norc --noprofile",
            "bash --",
        ] {
            assert!(interactive_shell(&argv(shell)), "{shell}");
        }
        for other in [
            "",
            "sleep 600",
            "ssh host",
            "bash script.sh",
            "bash -c ls",
            "sh -ec true",
            "bash -- script.sh",
            "fish --command ls",
            "fish --command=ls",
            "busybox ls",
            "busybox",
            "vim",
            "/usr/bin/python3",
        ] {
            assert!(!interactive_shell(&argv(other)), "{other}");
        }
        assert!(!interactive_shell(&[]));
    }

    // -----------------------------------------------------------------------------------
    // Without the shell integration: the prompt comes back
    // -----------------------------------------------------------------------------------

    /// Output as the pane's program would print it, then the wake-up.
    fn feed(app: &mut App, pane: PaneId, text: &str) {
        let session = &app.any_pane(pane).expect("pane").session;
        crate::blocks::tests::feed_session(session, text);
        let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    }

    /// Waits until the terminal echoed what was typed (the pane's program is `sleep`; the
    /// terminal itself echoes), so that output fed afterwards lands after it.
    fn wait_for_echo(app: &App, pane: PaneId, text: &str) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            let shown = app.any_pane(pane).expect("pane").session.visible_text();
            if shown.contains(text) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no echo of {text:?}");
    }

    /// Enter in the pane, then waits until the terminal echoed it (the cursor moved), so that
    /// output fed afterwards lands after the echo and not in the middle of the marks.
    fn press_enter(app: &mut App, pane: PaneId) {
        let before = app.any_pane(pane).expect("pane").session.cursor_on_screen();
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        let end = Instant::now() + Duration::from_secs(60);
        while app.any_pane(pane).expect("pane").session.cursor_on_screen() == before {
            assert!(Instant::now() < end, "no echo of Enter");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn watch(app: &App, pane: PaneId) -> Option<Watch> {
        app.any_pane(pane).expect("pane").done_watch
    }

    /// A watch that started `secs` ago at the prompt counted `prompts`.
    fn watch_since(prompts: u64, secs: u64) -> Option<Watch> {
        let started = Instant::now()
            .checked_sub(Duration::from_secs(secs))
            .expect("the clock runs long enough");
        Watch::start(Some(prompts), started)
    }

    #[test]
    fn enter_at_a_prompt_without_marks_starts_a_watch() {
        let (mut app, _) = app();
        let pane = app.focused().id;
        // No prompt with user@host: nothing to watch.
        app.deliver(&[pane], b"ls\r", Origin::Typed(pane));
        assert_eq!(watch(&app, pane), None);
        wait_for_echo(&app, pane, "ls");
        feed(&mut app, pane, "\r\nadmin@web-01:~$ ");
        let count = app.focused().prompt.prompt_count();
        assert_eq!(app.focused().prompt.unmarked_prompt(), Some(count));
        // Typing without Enter starts nothing.
        app.deliver(&[pane], b"sleep 5", Origin::Typed(pane));
        assert_eq!(watch(&app, pane), None);
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        let started = watch(&app, pane).expect("a watch");
        assert_eq!(started.prompts, count);
        // Switched off (either setting): no watch.
        let switches: [fn(&mut App); 2] = [
            |app| app.settings.notifications.enabled = false,
            |app| app.settings.terminal.highlight_user_host = false,
        ];
        for off in switches {
            let (mut app, _) = self::app();
            let pane = app.focused().id;
            feed(&mut app, pane, "admin@web-01:~$ ");
            off(&mut app);
            app.deliver(&[pane], b"\r", Origin::Typed(pane));
            assert_eq!(watch(&app, pane), None);
        }
        // A prompt the shell integration marked reports the end itself.
        let (mut app, _) = self::app();
        let pane = app.focused().id;
        feed(
            &mut app,
            pane,
            "\x1b]133;A\x07admin@web-01:~$ \x1b]133;B\x07",
        );
        assert!(app.focused().prompt.fresh());
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        assert_eq!(watch(&app, pane), None);
        // ... and drops a watch left from an ssh session that ended (its end is no prompt
        // with user@host).
        app.pane_mut(pane).expect("pane").done_watch = watch_since(0, 60);
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        assert_eq!(watch(&app, pane), None);
    }

    #[test]
    fn a_prompt_coming_back_in_a_hidden_tab_shows_a_notice_without_exit_code() {
        let (mut app, recorder) = app();
        app.settings.notifications.desktop = true;
        let pane = app.focused().id;
        feed(&mut app, pane, "admin@web-01:~$ ");
        let count = app.focused().prompt.prompt_count();
        // A command started 15 s ago; its tab went to the background meanwhile.
        app.pane_mut(pane).expect("pane").done_watch = watch_since(count, 15);
        app.new_tab();
        // Its output in the hidden tab is no new prompt.
        feed(&mut app, pane, "sleep 15\r\nstill running\r\n");
        assert!(watch(&app, pane).is_some());
        assert!(app.w.toast.is_none());
        // The prompt comes back: the hidden tab's pane is looked at at once.
        feed(&mut app, pane, "admin@web-01:~$ ");
        assert_eq!(watch(&app, pane), None, "the watch ended");
        let (text, action) = notice(&app).expect("a notice");
        assert!(
            text.starts_with("Command finished in admin@web-01 · 15.") && text.ends_with(" s"),
            "{text}"
        );
        assert!(!text.contains("exit"));
        assert_eq!(action, Some(pane));
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Ended));
        assert!(recorder.sent().is_empty(), "never a desktop notification");
    }

    #[test]
    fn a_busy_terminal_ends_the_watch_with_the_retry_timer() {
        let (mut app, _) = app();
        let pane = app.focused().id;
        feed(&mut app, pane, "admin@web-01:~$ ");
        let count = app.focused().prompt.prompt_count();
        app.pane_mut(pane).expect("pane").done_watch = watch_since(count, 30);
        app.new_tab();
        // The prompt came, but the wake-up found the terminal busy.
        crate::blocks::tests::feed_session(
            &app.any_pane(pane).expect("pane").session,
            "make\r\nadmin@web-01:~$ ",
        );
        app.any_pane_mut(pane).expect("pane").prompt_due = true;
        assert!(
            app.prompt_retry_wanted(),
            "a hidden pane with a watch is retried"
        );
        let _ = app.update(Message::PromptTick);
        assert_eq!(watch(&app, pane), None);
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Ended));
        assert!(notice(&app).is_some());
        // A hidden pane without a watch is left for its tab to be shown.
        app.any_pane_mut(pane).expect("pane").prompt_due = true;
        assert!(!app.prompt_retry_wanted());
    }

    #[test]
    fn short_commands_and_the_shown_pane_end_their_watch_quietly() {
        let (mut app, _) = app();
        let pane = app.focused().id;
        feed(&mut app, pane, "admin@web-01:~$ ");
        // A quick command: the prompt is back at once.
        app.deliver(&[pane], b"true\r", Origin::Typed(pane));
        assert!(watch(&app, pane).is_some());
        wait_for_echo(&app, pane, "true");
        app.new_tab();
        feed(&mut app, pane, "\r\nadmin@web-01:~$ ");
        assert_eq!(watch(&app, pane), None);
        assert!(app.w.toast.is_none());
        assert_eq!(app.w.tabs[0].finished, None);
        // A long command in the pane on the screen: nothing either.
        let (mut app, _) = self::app();
        let pane = app.focused().id;
        feed(&mut app, pane, "admin@web-01:~$ ");
        let count = app.focused().prompt.prompt_count();
        app.pane_mut(pane).expect("pane").done_watch = watch_since(count, 60);
        feed(&mut app, pane, "make\r\nadmin@web-01:~$ ");
        assert_eq!(watch(&app, pane), None);
        assert!(app.w.toast.is_none());
        assert_eq!(app.w.tabs[0].finished, None);
    }

    /// An app whose pane runs the tests' POSIX shell (an interactive shell in the foreground).
    fn shell_app() -> (App, Recorder) {
        let mut app = crate::test_env::app();
        app.w.window = Some(iced::window::Id::unique());
        let recorder = Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        (app, recorder)
    }

    #[test]
    fn enter_at_an_unknown_prompt_of_a_shell_ends_a_lingering_watch() {
        let (mut app, recorder) = shell_app();
        let pane = app.focused().id;
        // The shell runs (its foreground process is itself).
        let end = Instant::now() + Duration::from_secs(5);
        while !app
            .focused()
            .session
            .foreground_command()
            .is_some_and(|argv| interactive_shell(&argv))
        {
            assert!(Instant::now() < end, "the shell did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        // An ssh session's remote prompt; `exit` typed there started a watch.
        feed(&mut app, pane, "\r\nme@host-1:~$ ");
        let count = app.focused().prompt.prompt_count();
        app.pane_mut(pane).expect("pane").done_watch = watch_since(count, 600);
        // The local prompt has no user@host: the watch lingers ...
        feed(&mut app, pane, "\r\nlogout\r\n$ ");
        assert!(watch(&app, pane).is_some());
        app.new_tab();
        // ... until Enter at that prompt, while the shell has the terminal.
        press_enter(&mut app, pane);
        assert_eq!(watch(&app, pane), None);
        // The next ssh session's prompt brings no notice of a long-gone command.
        feed(&mut app, pane, "\r\nme@host-2:~$ ");
        assert!(app.win(app.w.key).expect("window").toast.is_none());
        assert_eq!(app.w.tabs[0].finished, None);
        assert!(recorder.sent().is_empty());
    }

    #[test]
    fn a_running_program_keeps_the_watch_and_the_marks_end_it() {
        // `sleep` in the foreground: Enter answers the program, the watch stays.
        let (mut app, _) = app();
        let pane = app.focused().id;
        feed(&mut app, pane, "me@host-1:~$ ");
        let count = app.focused().prompt.prompt_count();
        app.pane_mut(pane).expect("pane").done_watch = watch_since(count, 60);
        feed(&mut app, pane, "\r\nPassword: ");
        press_enter(&mut app, pane);
        assert!(watch(&app, pane).is_some());
        // The shell integration reports the end of a command: the watch goes with it.
        finish(&mut app, pane, Some(0), 1);
        assert_eq!(watch(&app, pane), None);
        // A prompt the shell integration marked ends it too, without a notice of its own.
        app.pane_mut(pane).expect("pane").done_watch = watch_since(count, 60);
        app.new_tab();
        app.w.toast = None;
        feed(&mut app, pane, "\r\n\x1b]133;A\x07$ \x1b]133;B\x07");
        assert_eq!(watch(&app, pane), None);
        assert!(app.w.toast.is_none());
    }
}
