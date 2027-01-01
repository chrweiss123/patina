// SPDX-License-Identifier: GPL-3.0-or-later
//! Git info in the header row of local panes (setting `terminal.git_info`): branch, changed
//! files, ahead/behind of the upstream and the last commit of the folder the pane's shell is in.
//!
//! The folder is the shell's working directory as the kernel knows it (`/proc/<pid>/cwd`, as for
//! new panes): it is right also without a prompt that reports it (OSC 7, which only the file
//! browser follows, see `modules/files/follow.rs`). A timer looks at the panes of the visible tabs every [`TICK`], but only while something
//! happened since a look found nothing to do (an idle window wakes up for nothing): a pane whose
//! folder changed, or in which a command ended since the last look, is read again on a background
//! thread (`git_info::read`, read-only commands only), at most once per [`MIN_GAP`] and never
//! twice at the same time. Host panes, tmux panes, tunnel consoles and panes with ssh or tsh in
//! the foreground (or a prompt of another host) are never looked at: their folder is not the
//! one on screen.

use crate::present_view::text;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::{container, row};
use iced::{Element, Subscription, Task};

use crate::git_info::{self, GitInfo};
use crate::i18n::{count_text, fill, tr};
use crate::session::PaneId;
use crate::windows::all_tabs_mut;
use crate::{theme, App, Message, Pane};

/// How often the visible panes are looked at.
const TICK: Duration = Duration::from_secs(2);
/// The shortest time between two reads of one pane.
const MIN_GAP: Duration = Duration::from_secs(2);
/// The last commit's subject in the header row is cut after this many characters (the tooltip
/// has it whole).
const SUBJECT_CHARS: usize = 40;

/// A pane's Git info and when it was read.
#[derive(Debug, Default)]
pub(crate) struct PaneGit {
    /// The folder last read (or being read).
    cwd: Option<PathBuf>,
    /// What git found there; `None` outside a repository.
    pub(crate) info: Option<Arc<GitInfo>>,
    /// A command ended since the last read.
    due: bool,
    /// A read runs.
    running: bool,
    last: Option<Instant>,
}

impl PaneGit {
    /// Whether the folder at `cwd` should be read now (`now`).
    fn wants_read(&self, cwd: &PathBuf, now: Instant) -> bool {
        (self.cwd.as_ref() != Some(cwd) || self.due)
            && !self.running
            && self
                .last
                .is_none_or(|last| now.saturating_duration_since(last) >= MIN_GAP)
    }
}

#[derive(Clone, Debug)]
pub enum Msg {
    Tick,
    /// What git found in `cwd` of `pane`.
    Read {
        pane: PaneId,
        cwd: PathBuf,
        info: Option<Arc<GitInfo>>,
    },
}

fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::Git(Msg::Tick))
}

impl Pane {
    /// Whether the pane's shell runs on this computer and shows its own folder: not a host pane,
    /// tmux pane or tunnel console, no prompt of another host, and the shell itself or only
    /// local programs in the foreground (no ssh, mosh, et, telnet, `docker exec`, `kubectl
    /// exec` …, see `Session::foreground_remote`; when that cannot be told, not local).
    pub(crate) fn shows_local_folder(&self) -> bool {
        self.is_local_shell()
            && self.host.is_none()
            && self.tmux.is_none()
            && !self.session.is_virtual()
            && self.status.is_running()
            && self.prompt_remote_host().is_none()
            && !self.session.foreground_remote()
    }

    /// The pane's Git info, while there is one to show.
    pub(crate) fn git_info(&self) -> Option<&GitInfo> {
        self.git.info.as_deref()
    }
}

impl App {
    /// Whether the Git info needs its timer: it is switched on and something happened since the
    /// last look found nothing to do. A folder only changes when the shell does something, and
    /// that always brings a message (output, a key, a command's end, a tab switch).
    pub(crate) fn git_ticking(&self) -> bool {
        self.settings.terminal.git_info && self.git_look
    }

    /// The timer of the Git info: only while it is wanted and git is there.
    pub(crate) fn git_subscription(&self) -> Subscription<Message> {
        if self.git_ticking() && git_info::git_program().is_some() {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// Every message but the idle timers' may have changed what the next look finds.
    pub(crate) fn git_note(&mut self, message: &Message) {
        if !matches!(
            message,
            Message::Git(Msg::Tick)
                | Message::Housekeeping
                | Message::SchemeTick
                | Message::BlinkTick
        ) {
            self.git_look = true;
        }
    }

    pub(crate) fn git_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Tick => self.git_tick(Instant::now()),
            Msg::Read { pane, cwd, info } => {
                self.git_read(pane, &cwd, info);
                Task::none()
            }
        }
    }

    /// A command ended in `pane`: its Git info is read again at the next look.
    pub(crate) fn git_command_finished(&mut self, pane: PaneId) {
        if let Some(pane) = self.any_pane_mut(pane) {
            pane.git.due = true;
        }
    }

    /// Takes the setting: switched off, every pane's Git info goes (and is read again from
    /// scratch when it is switched on).
    pub(crate) fn sync_git_info(&mut self) {
        if self.settings.terminal.git_info {
            return;
        }
        let metrics = self.metrics;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (maximised, pane) in tab.panes_mut_flagged() {
                if pane.git.info.is_some() {
                    pane.change_strip(maximised, metrics, |pane| pane.git = PaneGit::default());
                } else {
                    pane.git = PaneGit::default();
                }
            }
        }
    }

    /// Looks at the panes of the visible tabs: a changed folder or a command that ended starts a
    /// read; a pane that no longer shows a local folder loses its Git info.
    fn git_tick(&mut self, now: Instant) -> Task<Message> {
        if !self.settings.terminal.git_info {
            return Task::none();
        }
        let metrics = self.metrics;
        let mut reads = Vec::new();
        let mut pending = false;
        for win in self.windows_mut() {
            let Some(tab) = win.tabs.get_mut(win.active) else {
                continue;
            };
            for (maximised, pane) in tab.panes_mut_flagged() {
                let cwd = pane
                    .shows_local_folder()
                    .then(|| pane.session.working_directory())
                    .flatten();
                let Some(cwd) = cwd else {
                    if pane.git.info.is_some() {
                        pane.change_strip(maximised, metrics, |pane| pane.git.info = None);
                    }
                    pane.git.cwd = None;
                    continue;
                };
                if pane.git.wants_read(&cwd, now) {
                    pane.git.cwd = Some(cwd.clone());
                    pane.git.due = false;
                    pane.git.running = true;
                    pane.git.last = Some(now);
                    reads.push((pane.id, cwd.clone()));
                }
                // A read runs or had to wait for the gap: the next look is needed.
                pending |= pane.git.running || pane.git.due || pane.git.cwd.as_ref() != Some(&cwd);
            }
        }
        self.git_look = pending;
        Task::batch(reads.into_iter().map(|(pane, cwd)| {
            let dir = cwd.clone();
            Task::perform(
                crate::updater::blocking(move || git_info::read(&dir)),
                move |result| {
                    Message::Git(Msg::Read {
                        pane,
                        cwd: cwd.clone(),
                        info: result.ok().flatten().map(Arc::new),
                    })
                },
            )
        }))
    }

    /// The answer of a read: shown if the pane is still in that folder (a header row that comes
    /// or goes resizes the terminal).
    fn git_read(&mut self, id: PaneId, cwd: &PathBuf, info: Option<Arc<GitInfo>>) {
        let metrics = self.metrics;
        let on = self.settings.terminal.git_info;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (maximised, pane) in tab.panes_mut_flagged() {
                if pane.id != id {
                    continue;
                }
                pane.git.running = false;
                if !on || pane.git.cwd.as_ref() != Some(cwd) || pane.git.info == info {
                    return;
                }
                pane.change_strip(maximised, metrics, |pane| pane.git.info = info);
                return;
            }
        }
    }
}

/// The branch (or the detached commit), ahead/behind and the number of changed files, as the
/// pill shows them: `main ↑1 ↓2 · 3 changed`.
pub(crate) fn label(info: &GitInfo) -> String {
    let mut label = match (&info.branch, &info.head) {
        (Some(branch), _) => crate::cleantext::ellipsize_after(branch, 32),
        (None, Some(head)) => head.clone(),
        (None, None) => tr("detached").to_owned(),
    };
    if info.ahead > 0 {
        label.push_str(&format!(" ↑{}", info.ahead));
    }
    if info.behind > 0 {
        label.push_str(&format!(" ↓{}", info.behind));
    }
    if info.changed > 0 {
        label += " · ";
        label.push_str(&fill(
            &count_text(info.changed, "1 changed", "{count} changed"),
            &[("count", &info.changed.to_string())],
        ));
    }
    label
}

/// Everything in words, for the tooltip.
pub(crate) fn details(info: &GitInfo) -> String {
    let mut lines = Vec::new();
    lines.push(match (&info.branch, &info.head) {
        (Some(branch), _) => fill(tr("Branch: {branch}"), &[("branch", branch)]),
        (None, Some(head)) => fill(tr("Detached HEAD at {commit}"), &[("commit", head)]),
        (None, None) => tr("Detached HEAD").to_owned(),
    });
    lines.push(match &info.upstream {
        Some(upstream) => fill(
            tr("{ahead} ahead, {behind} behind {upstream}"),
            &[
                ("ahead", &info.ahead.to_string()),
                ("behind", &info.behind.to_string()),
                ("upstream", upstream),
            ],
        ),
        None => tr("No upstream branch").to_owned(),
    });
    lines.push(if info.changed == 0 {
        tr("No changed files").to_owned()
    } else {
        fill(
            &count_text(info.changed, "1 changed file", "{count} changed files"),
            &[("count", &info.changed.to_string())],
        )
    });
    lines.push(match &info.last {
        Some((hash, subject)) => fill(
            tr("Last commit: {hash} {subject}"),
            &[("hash", hash), ("subject", subject)],
        ),
        None => tr("No commits yet").to_owned(),
    });
    lines.push(tr("Read only: Patina never fetches, pulls or pushes.").to_owned());
    lines.join("\n")
}

/// The pill and the last commit for the header row, with the details as tooltip.
pub(crate) fn header<'a, M: 'a>(info: &GitInfo) -> Element<'a, M> {
    let pill = crate::overlay::pill(&label(info), theme::PillKind::Neutral);
    let mut items = vec![pill];
    if let Some((hash, subject)) = &info.last {
        let shown = crate::cleantext::ellipsize_after(subject, SUBJECT_CHARS);
        items.push(
            text(format!("{hash} {shown}"))
                .size(theme::dim::font_caption())
                .color(theme::tokens().text_tertiary)
                .wrapping(text::Wrapping::None)
                .into(),
        );
    }
    crate::tip::tip(
        container(
            row(items)
                .spacing(theme::dim::space_xs())
                .align_y(iced::Alignment::Center),
        ),
        details(info),
        crate::tip::Position::Bottom,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> GitInfo {
        GitInfo {
            branch: Some("main".into()),
            head: Some("abc1234".into()),
            upstream: Some("origin/main".into()),
            ahead: 1,
            behind: 2,
            changed: 3,
            last: Some(("abc1234".into(), "Fix the thing".into())),
            remote_branch: Some("main".into()),
            remote: None,
        }
    }

    #[test]
    fn the_pill_and_the_tooltip_say_what_git_knows() {
        assert_eq!(label(&info()), "main ↑1 ↓2 · 3 changed");
        let clean = GitInfo {
            ahead: 0,
            behind: 0,
            changed: 1,
            ..info()
        };
        assert_eq!(label(&clean), "main · 1 changed");
        let detached = GitInfo {
            branch: None,
            changed: 0,
            ahead: 0,
            behind: 0,
            ..info()
        };
        assert_eq!(label(&detached), "abc1234");
        let details = details(&info());
        assert!(details.contains("Branch: main"), "{details}");
        assert!(
            details.contains("1 ahead, 2 behind origin/main"),
            "{details}"
        );
        assert!(details.contains("3 changed files"), "{details}");
        assert!(
            details.contains("Last commit: abc1234 Fix the thing"),
            "{details}"
        );
        let empty = GitInfo::default();
        assert!(super::details(&empty).contains("No upstream branch"));
        assert!(super::details(&empty).contains("No commits yet"));
    }

    #[test]
    fn a_pane_is_read_when_its_folder_changed_or_a_command_ended_but_not_too_often() {
        let now = Instant::now();
        let a = PathBuf::from("/a");
        let mut git = PaneGit::default();
        assert!(git.wants_read(&a, now));
        git.cwd = Some(a.clone());
        git.last = Some(now);
        // Same folder, nothing happened.
        assert!(!git.wants_read(&a, now + MIN_GAP * 10));
        // A command ended: again, but not within the gap.
        git.due = true;
        assert!(!git.wants_read(&a, now + MIN_GAP / 2));
        assert!(git.wants_read(&a, now + MIN_GAP));
        // Another folder; never while a read runs.
        git.due = false;
        assert!(git.wants_read(&PathBuf::from("/b"), now + MIN_GAP));
        git.running = true;
        assert!(!git.wants_read(&PathBuf::from("/b"), now + MIN_GAP));
    }

    #[test]
    fn host_panes_are_never_read_and_stale_or_switched_off_info_goes() {
        let mut app = crate::test_env::app();
        let id = app.focused().id;
        // A host pane: no read starts, and what it showed goes.
        app.focused_mut().host = Some("web-1.example.org".into());
        app.focused_mut().git.info = Some(Arc::new(info()));
        let _ = app.git_tick(Instant::now());
        assert!(app.focused().git.info.is_none());
        assert!(!app.focused().git.running);
        app.focused_mut().host = None;
        // An answer for a folder the pane has left is dropped.
        app.focused_mut().git.cwd = Some(PathBuf::from("/now"));
        app.focused_mut().git.running = true;
        let _ = app.git_message(Msg::Read {
            pane: id,
            cwd: PathBuf::from("/before"),
            info: Some(Arc::new(info())),
        });
        assert!(app.focused().git.info.is_none());
        assert!(!app.focused().git.running);
        // The right folder: shown; a command's end makes it due.
        let _ = app.git_message(Msg::Read {
            pane: id,
            cwd: PathBuf::from("/now"),
            info: Some(Arc::new(info())),
        });
        assert_eq!(app.focused().git_info(), Some(&info()));
        app.git_command_finished(id);
        assert!(app.focused().git.due);
        // Switched off: gone everywhere.
        app.settings.terminal.git_info = false;
        app.sync_git_info();
        assert!(app.focused().git_info().is_none());
    }

    #[test]
    fn the_timer_runs_only_after_something_happened() {
        let mut app = crate::test_env::app();
        let id = app.focused().id;
        assert!(app.git_ticking(), "the first look");
        // A look that finds nothing to do ends the timer; the idle timers do not bring it back.
        app.focused_mut().host = Some("web-1.example.org".into());
        let _ = app.git_tick(Instant::now());
        assert!(!app.git_ticking());
        for idle in [
            Message::Git(Msg::Tick),
            Message::Housekeeping,
            Message::SchemeTick,
            Message::BlinkTick,
        ] {
            app.git_note(&idle);
        }
        assert!(!app.git_ticking());
        // Output in a pane does.
        let _ = app.update(Message::Term(id, crate::TermEvent::Wakeup));
        assert!(app.git_ticking());
        // A read that runs keeps it (its answer is a message too).
        app.focused_mut().host = None;
        app.focused_mut().git.running = true;
        app.focused_mut().git.cwd = app.focused().session.working_directory();
        let _ = app.git_tick(Instant::now());
        assert!(app.git_ticking());
        // Switched off: no timer.
        app.settings.terminal.git_info = false;
        assert!(!app.git_ticking());
    }

    #[test]
    fn texts_in_german() {
        struct Back;
        impl Drop for Back {
            fn drop(&mut self) {
                crate::i18n::set_language(crate::i18n::Lang::En);
            }
        }
        let _back = Back;
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert_eq!(label(&info()), "main ↑1 ↓2 · 3 geändert");
        assert!(details(&info()).contains("Zweig: main"));
    }
}
