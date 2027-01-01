// SPDX-License-Identifier: GPL-3.0-or-later
//! Coding agents in panes, in the app (the pure part is `agents.rs`): spotting one in a local
//! pane's foreground, the mark, notice and desktop notification when it starts to wait, the
//! palette's list of running agents, and after a restart the bar that offers to resume one.
//!
//! * The foreground program is looked at on new output, like the ssh connection of
//!   `Pane::watch_foreground` (at most `agents::MAX_LOOKS` times per program). Only local
//!   shells: a host pane, a pane started with its own program and a tmux pane never.
//! * While an agent works, a timer (`TICK`) looks whether it waits: the bottom rows are read
//!   once each time the screen went still (a question there is the main signal), and silence
//!   alone counts after `[notifications] agent_quiet_secs` (0: never).
//! * When it starts to wait ([`decide`]): a mark on its tab while that tab is in the background
//!   (`TabMark::Waiting`), a notice in the window the user works in while the pane is not on its
//!   screen (a click shows the pane), and a desktop notification only when desktop
//!   notifications are on (`[notifications] desktop`, off by default) and nobody looks at the
//!   pane, within the rate limit of `notify.rs`. Texts are Patina's own: the program's name
//!   from the table and the pane's label; never output of the pane.
//! * Resume: the session keeps the agent of a local pane; when such a pane comes back in its
//!   saved folder, a bar below it asks. Only a click types the command from the table (with
//!   Enter for "Run", without for "Insert"), and only while the shell is in front.
//!
//! All of it follows `[notifications] agents` (on by default).

use std::time::{Duration, Instant};

use crate::present_view::text;
use iced::widget::container;
use iced::{Element, Length, Subscription, Task};

use super::detect::{self as agents, AgentInfo, State, Tracker};
use crate::i18n::tr;
use crate::modules::broadcast::ring::Origin;
use crate::notify::{self, TabMark};
use crate::overlay::{self, BarKind};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::toast::Toast;
use crate::{App, Message, Pane};

/// How often working agents are looked at.
pub const TICK: Duration = Duration::from_secs(1);
/// Most bytes of the screen read for a question.
const SCREEN_BYTES: usize = 64 * 1024;

/// Messages of the coding-agent features.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The timer while an agent works.
    Tick,
    /// A click on the resume bar's "Run" (`enter`) or "Insert".
    Resume { pane: PaneId, enter: bool },
    /// "Not now" on the resume bar.
    Dismiss(PaneId),
}

/// Where the pane of an agent that started to wait is, and who can see it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) tab_active: bool,
    /// Not hidden by a maximised other pane of its tab.
    pub(crate) shown_in_tab: bool,
    /// Its window is not on the screen (the hidden dropdown, minimised).
    pub(crate) window_hidden: bool,
    pub(crate) window_current: bool,
    pub(crate) window_focused: bool,
}

/// What to do when an agent starts to wait.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tell {
    pub(crate) notice: bool,
    pub(crate) mark: bool,
    pub(crate) desktop: bool,
}

/// The decision of the module docs; `desktop`: desktop notifications are switched on
/// (`[notifications] enabled` and `desktop`).
pub(crate) fn decide(desktop: bool, look: Look) -> Tell {
    let visible = look.tab_active && look.shown_in_tab && !look.window_hidden;
    Tell {
        notice: !(visible && look.window_current),
        mark: !look.tab_active,
        desktop: desktop && !(visible && look.window_focused),
    }
}

/// The timer while an agent works.
fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::Agents(Msg::Tick))
}

impl Pane {
    /// New output in the pane at `now` (after `watch_foreground`): finds the agent in its
    /// foreground, or tells the one there that it printed.
    pub(crate) fn agent_output(&mut self, enabled: bool, now: Instant) {
        if !enabled || self.launched || self.launch.is_some() || self.tmux.is_some() {
            self.agent.forget();
            return;
        }
        // The shell is in front (or an ssh connection is): no agent here.
        if self.foreground != Some(false) {
            self.agent.forget();
            return;
        }
        if let Some(tracker) = &mut self.agent.tracker {
            tracker.output(now);
            return;
        }
        if !self.agent.may_look(now) {
            return;
        }
        let found = self
            .session
            .foreground_command()
            .as_deref()
            .and_then(agents::detect);
        if let Some(agent) = found {
            self.agent.tracker = Some(Tracker::new(agent, now));
            // It runs again: no offer to resume it.
            self.agent.resume = None;
        }
    }

    /// The user typed in the pane at `now` (its echo is no work of the agent).
    pub(crate) fn agent_typed(&mut self, now: Instant) {
        if let Some(tracker) = &mut self.agent.tracker {
            tracker.typed(now);
        }
    }
}

impl App {
    /// Whether coding agents are looked for: the module is on and `[notifications] agents` too.
    pub(crate) fn agents_on(&self) -> bool {
        self.settings.notifications.agents && self.modules.is_enabled(super::ID)
    }

    /// The timer runs while the feature is on and an agent works.
    pub(crate) fn agents_subscription(&self) -> Subscription<Message> {
        if self.agents_timer_wanted() {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// Whether the timer runs: the feature is on and an agent works.
    pub(crate) fn agents_timer_wanted(&self) -> bool {
        self.agents_on()
            && self.windows().any(|win| {
                win.tabs.iter().any(|tab| {
                    tab.panes.iter().any(|(_, pane)| {
                        pane.agent
                            .tracker
                            .is_some_and(|tracker| tracker.state() == State::Working)
                    })
                })
            })
    }

    pub(crate) fn agents_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Tick => {
                self.agents_tick(Instant::now());
                Task::none()
            }
            Msg::Resume { pane, enter } => self.agent_resume(pane, enter),
            Msg::Dismiss(pane) => {
                if let Some(pane) = self.any_pane_mut(pane) {
                    pane.agent.resume = None;
                }
                Task::none()
            }
        }
    }

    /// Looks whether working agents went quiet (or show a question) at `now`.
    pub(crate) fn agents_tick(&mut self, now: Instant) {
        if !self.agents_on() {
            return;
        }
        let quiet = agents::quiet_delay(self.settings.notifications.agent_quiet_secs);
        let mut waiting = Vec::new();
        for win in self.windows_mut() {
            for tab in &mut win.tabs {
                for (_, pane) in tab.panes.iter_mut() {
                    let Some(tracker) = &mut pane.agent.tracker else {
                        continue;
                    };
                    let prompt = tracker
                        .wants_screen(now)
                        .then(|| agents::waiting_prompt(&pane.session.screen_text(SCREEN_BYTES)));
                    if tracker.tick(now, prompt, quiet) {
                        waiting.push(pane.id);
                    }
                }
            }
        }
        for id in waiting {
            self.agent_waiting(id, now);
        }
    }

    /// The agent in pane `id` started to wait: mark, notice and desktop notification as
    /// [`decide`] says.
    fn agent_waiting(&mut self, id: PaneId, now: Instant) {
        let Some(owner) = self.owner_of(id) else {
            return;
        };
        let back = self.w.key;
        self.make_acting(owner);
        let found = self.agent_look(id);
        self.make_acting(back);
        let Some((look, program)) = found else {
            return;
        };
        let settings = &self.settings.notifications;
        let tell = decide(settings.enabled && settings.desktop, look);
        let pane = self.notice_label(id, None);
        if tell.notice {
            if let Some(key) = self.notice_window() {
                let text = self.present_text(crate::modules::agents::ta(
                    "program-waits-for-input-in-pane",
                    &[
                        ("program", program),
                        ("pane", &self.notice_label(id, Some(key))),
                    ],
                ));
                if let Some(win) = self.win_mut(key) {
                    win.toast = Some(Toast::with_action(text, now, id));
                }
                // The notice of ended commands it replaced is not summed up into it.
                self.done_batch = None;
            }
        }
        if tell.desktop && self.notify_rate.allow(id, now) {
            // Presentation mode: the desktop shows it on the shared screen too.
            let notification = notify::Notification {
                summary: self.present_text(crate::modules::agents::ta(
                    "program-waits-for-input",
                    &[("program", program)],
                )),
                body: self.present_text(pane),
            };
            self.notifier.send(notify::notify_argv(&notification));
        }
    }

    /// Who can see pane `id` of the acting window, with its agent's program; marks its tab
    /// when that is in the background.
    fn agent_look(&mut self, id: PaneId) -> Option<(Look, &'static str)> {
        let (index, handle) = self.locate(id)?;
        let active = self.w.active;
        let window_hidden = self.w.hidden() || self.w.minimised;
        let window_current = self.w.key == self.current;
        let window_focused = self.w.focused;
        let tab = &mut self.w.tabs[index];
        let shown_in_tab = tab.panes.maximized().is_none_or(|shown| shown == handle);
        let program = tab.panes.get(handle)?.agent.program()?;
        let look = Look {
            tab_active: index == active,
            shown_in_tab,
            window_hidden,
            window_current,
            window_focused,
        };
        if decide(false, look).mark {
            tab.finished = Some(TabMark::merged(tab.finished, TabMark::Waiting));
        }
        Some((look, program))
    }

    /// The running agents of every window for the palette, those that wait first.
    pub(crate) fn agent_infos(&self) -> Vec<AgentInfo> {
        if !self.agents_on() {
            return Vec::new();
        }
        let now = Instant::now();
        let mut infos = Vec::new();
        for key in self.window_keys() {
            let Some(win) = self.win(key) else {
                continue;
            };
            for (number, tab) in win.tabs.iter().enumerate() {
                for pane in tab.ordered_panes() {
                    let Some(tracker) = pane.agent.tracker else {
                        continue;
                    };
                    let since = crate::jobs::clock(now.saturating_duration_since(tracker.since()));
                    infos.push(AgentInfo {
                        pane: pane.id,
                        program: tracker.agent.program,
                        state: tracker.state(),
                        place: self.present_text(self.job_place(
                            key,
                            number,
                            win.tabs.len(),
                            tab,
                            pane,
                        )),
                        since: crate::modules::agents::ta(
                            "since-duration",
                            &[("duration", &since)],
                        ),
                    });
                }
            }
        }
        infos.sort_by_key(|info| info.state != State::Waiting);
        infos
    }

    /// The palette's entry of an agent: shows its pane wherever it is.
    pub(crate) fn show_agent_pane(&mut self, id: PaneId) -> Task<Message> {
        match self.reveal_pane(id) {
            Some(revealed) => self.finish_reveal(revealed),
            None => {
                self.show_toast(tr("This pane is closed.").to_owned());
                Task::none()
            }
        }
    }

    /// A click on the resume bar of pane `id`: types the agent's resume command into it (with
    /// Enter if `enter`), only while its local shell is in front, its command line is empty
    /// (nothing is typed onto a half-typed line; the offer stays until the line is cleared) and
    /// the shell is still in the folder the agent ran in (another folder would resume another
    /// conversation). Otherwise the offer goes, with a hint where something was in the way.
    fn agent_resume(&mut self, id: PaneId, enter: bool) -> Task<Message> {
        let Some(pane) = self.any_pane_mut(id) else {
            return Task::none();
        };
        let Some(command) = pane.agent.resume.and_then(|agent| agent.resume) else {
            pane.agent.resume = None;
            return Task::none();
        };
        let local = !pane.launched && pane.launch.is_none() && pane.tmux.is_none();
        if !local || !pane.status.is_running() {
            pane.agent.resume = None;
            return Task::none();
        }
        if pane.session.shell_in_front() != Some(true) {
            pane.agent.resume = None;
            self.show_toast(
                crate::modules::agents::t("another-program-runs-in-this-pane-nothing-was")
                    .to_owned(),
            );
            return Task::none();
        }
        if pane.line.uncertain() || !pane.line.line().is_empty() {
            self.show_toast(tr("Clear the command line first.").to_owned());
            return Task::none();
        }
        let here = pane.session.working_directory();
        let same = agents::same_folder(pane.agent.resume_in.as_deref(), here.as_deref());
        pane.agent.resume = None;
        if !same {
            self.show_toast(
                crate::modules::agents::t("the-shell-is-in-another-folder-now-nothing").to_owned(),
            );
            return Task::none();
        }
        // To this pane only (not to a broadcast), past the checks every input passes.
        self.send_input_to(&[id], command.as_bytes(), Origin::Snippet(id, enter));
        match self.reveal_pane(id) {
            Some(revealed) => self.finish_reveal(revealed),
            None => Task::none(),
        }
    }

    /// The bar below a restored pane that offers to resume its agent.
    pub(crate) fn agent_bar(&self, pane: &Pane, width: f32) -> Option<Element<'_, Message>> {
        if !self.agents_on() {
            return None;
        }
        let agent = pane.agent.resume?;
        let command = agent.resume?;
        let id = pane.id;
        let action = |label: String, kind, message| {
            overlay::compact_action(label, kind, Some(Message::Agents(message)))
        };
        let buttons = vec![
            action(
                crate::modules::agents::ta("run-command", &[("command", command)]),
                ButtonKind::Primary,
                Msg::Resume {
                    pane: id,
                    enter: true,
                },
            ),
            action(
                tr("Insert").to_owned(),
                ButtonKind::Secondary,
                Msg::Resume {
                    pane: id,
                    enter: false,
                },
            ),
            action(
                tr("Not now").to_owned(),
                ButtonKind::Ghost,
                Msg::Dismiss(id),
            ),
        ];
        let message = crate::modules::agents::ta(
            "program-ran-here-before-patina-closed-resume",
            &[("program", agent.program)],
        );
        let t = theme::tokens();
        // Room for the pill and the buttons (estimated like the password bar's).
        let room = width - dim::scaled(160.0 + 130.0 * buttons.len() as f32);
        let label = text(crate::titlebar::fit_title(
            &message,
            room.max(0.0),
            dim::font_ui(),
        ))
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None)
        .color(t.text);
        let label = container(label).width(Length::Fill).clip(true);
        let content = iced::widget::row![
            overlay::pill(tr("Coding agent"), PillKind::Verdigris),
            label
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        Some(overlay::bar(overlay::bar_row(content.into(), buttons), BarKind::Accent).into())
    }

    /// The pane's terminal with the resume bar below it, if it has one.
    pub(crate) fn with_agent_bar<'a>(
        &'a self,
        canvas: Element<'a, Message>,
        pane: &'a Pane,
        width: f32,
    ) -> Element<'a, Message> {
        match self.agent_bar(pane, width) {
            Some(bar) => iced::widget::column![canvas, bar]
                .spacing(dim::space_s())
                .into(),
            None => canvas,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pane is on the screen of the current, focused window.
    fn looking() -> Look {
        Look {
            tab_active: true,
            shown_in_tab: true,
            window_hidden: false,
            window_current: true,
            window_focused: true,
        }
    }

    #[test]
    fn the_decision_table() {
        // Seen: nothing.
        assert_eq!(decide(true, looking()), Tell::default());
        // Another tab: notice, mark, desktop (when on).
        let other_tab = Look {
            tab_active: false,
            ..looking()
        };
        assert_eq!(
            decide(true, other_tab),
            Tell {
                notice: true,
                mark: true,
                desktop: true
            }
        );
        assert!(!decide(false, other_tab).desktop, "desktop off: never");
        // Hidden by a maximised pane: notice, no mark.
        let maximised = Look {
            shown_in_tab: false,
            ..looking()
        };
        let tell = decide(true, maximised);
        assert!(tell.notice && !tell.mark && tell.desktop);
        // The window in the background with the pane on its screen: only the desktop.
        let background = Look {
            window_focused: false,
            ..looking()
        };
        assert_eq!(
            decide(true, background),
            Tell {
                notice: false,
                mark: false,
                desktop: true
            }
        );
        // Another window shows it and has the focus: a notice in the current one.
        let other_window = Look {
            window_current: false,
            ..looking()
        };
        let tell = decide(true, other_window);
        assert!(tell.notice && !tell.mark && !tell.desktop);
    }

    fn app() -> App {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    fn claude() -> &'static agents::Agent {
        agents::by_program("claude").unwrap()
    }

    /// The default delay after which silence alone makes an agent wait.
    fn quiet() -> Duration {
        Duration::from_secs(crate::config::DEFAULT_AGENT_QUIET_SECS.into())
    }

    #[test]
    fn a_question_on_the_screen_makes_it_wait_and_zero_keeps_silence_out() {
        let mut app = app();
        app.settings.notifications.agent_quiet_secs = 0;
        let first = app.focused().id;
        let t0 = Instant::now();
        app.any_pane_mut(first).unwrap().agent.tracker = Some(Tracker::new(claude(), t0));
        app.new_tab();
        // Silent for an hour without a question: still working.
        app.agents_tick(t0 + Duration::from_secs(2));
        app.agents_tick(t0 + Duration::from_secs(3600));
        assert_eq!(app.w.tabs[0].finished, None);
        // The agent asks.
        let later = t0 + Duration::from_secs(3601);
        let pane = app.any_pane_mut(first).unwrap();
        crate::blocks::tests::feed_session(
            &pane.session,
            "\r\n Do you want to proceed?\r\n ❯ 1. Yes\r\n   2. No\r\n",
        );
        pane.agent.tracker.as_mut().unwrap().output(later);
        app.agents_tick(later + agents::PROMPT_QUIET);
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Waiting));
        assert_eq!(app.agent_infos()[0].state, State::Waiting);
    }

    #[test]
    fn an_agent_in_a_background_tab_that_waits_marks_it_and_tells() {
        let mut app = app();
        let recorder = notify::tests::Recorder::default();
        app.notifier = std::sync::Arc::new(recorder.clone());
        let first = app.focused().id;
        let t0 = Instant::now();
        app.any_pane_mut(first).unwrap().agent.tracker = Some(Tracker::new(claude(), t0));
        app.new_tab();
        // Still working: no question on the screen, and silence alone counts much later.
        app.agents_tick(t0 + Duration::from_secs(2));
        app.agents_tick(t0 + Duration::from_secs(5));
        assert_eq!(app.w.tabs[0].finished, None);
        assert!(app.w.toast.is_none());
        // Quiet for the delay: it waits. Mark and notice; desktop notifications are off by
        // default.
        app.agents_tick(t0 + quiet());
        assert_eq!(app.w.tabs[0].finished, Some(TabMark::Waiting));
        let toast = app.w.toast.as_ref().expect("a notice");
        assert!(
            toast.text.contains("claude waits for input"),
            "{}",
            toast.text
        );
        assert_eq!(toast.action, Some(first));
        assert!(recorder.sent().is_empty());
        let infos = app.agent_infos();
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].state, State::Waiting);
        // Output: working again; the next wait reaches the desktop when that is on.
        app.settings.notifications.desktop = true;
        let later = t0 + Duration::from_secs(20);
        app.any_pane_mut(first)
            .unwrap()
            .agent
            .tracker
            .as_mut()
            .unwrap()
            .output(later);
        app.agents_tick(later + quiet());
        assert_eq!(recorder.sent().len(), 1);
        // Switched off: nothing is listed or looked at.
        app.settings.notifications.agents = false;
        assert!(app.agent_infos().is_empty());
    }

    #[test]
    fn resume_types_the_command_only_on_a_click_and_only_into_a_local_shell() {
        let mut app = app();
        let id = app.focused().id;
        let _ = app.focused().session.take_sent();
        let here = app.focused().session.working_directory();
        assert!(here.is_some());
        app.any_pane_mut(id).unwrap().agent.resume_in = here;
        app.any_pane_mut(id).unwrap().agent.resume = Some(claude());
        // Time passes, nothing is typed by itself.
        app.agents_tick(Instant::now() + Duration::from_secs(60));
        assert!(app.focused().session.take_sent().is_empty());
        // "Not now": the offer goes, nothing is typed.
        let _ = app.agents_message(Msg::Dismiss(id));
        assert!(app.focused().agent.resume.is_none());
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: true,
        });
        assert!(app.focused().session.take_sent().is_empty());
        // "Insert": the command without Enter.
        app.any_pane_mut(id).unwrap().agent.resume = Some(claude());
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: false,
        });
        let sent = String::from_utf8_lossy(&app.focused().session.take_sent()).into_owned();
        assert!(
            sent.contains("claude --continue") && !sent.contains('\r'),
            "{sent:?}"
        );
        assert!(app.focused().agent.resume.is_none(), "offered once");
        // "Run": with Enter (on an empty line again: the inserted text is still on it).
        assert_eq!(app.focused().line.line(), "claude --continue");
        app.any_pane_mut(id).unwrap().line.feed(b"\x15");
        app.any_pane_mut(id).unwrap().agent.resume = Some(claude());
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: true,
        });
        let sent = String::from_utf8_lossy(&app.focused().session.take_sent()).into_owned();
        assert!(sent.ends_with("claude --continue\r"), "{sent:?}");
        // A host pane: never.
        let pane = app.any_pane_mut(id).unwrap();
        pane.launch = Some(crate::connection::Launch {
            extras: Default::default(),
            host: "web01".into(),
            user: None,
            connect: crate::hosts::Connect::Ssh,
        });
        pane.agent.resume = Some(claude());
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: true,
        });
        assert!(app.focused().session.take_sent().is_empty());
    }

    #[test]
    fn resume_types_nothing_onto_a_typed_line_or_in_another_folder() {
        let toast = |app: &App| app.w.toast.as_ref().map(|toast| toast.text.clone());
        let mut app = app();
        let id = app.focused().id;
        let _ = app.focused().session.take_sent();
        let here = app.focused().session.working_directory();
        let pane = app.any_pane_mut(id).unwrap();
        pane.agent.resume = Some(claude());
        pane.agent.resume_in = here.clone();
        // Half a command on the line: nothing typed, a hint, the offer stays.
        pane.line.feed(b"rm -rf build");
        for enter in [true, false] {
            let _ = app.agents_message(Msg::Resume { pane: id, enter });
            assert!(app.focused().session.take_sent().is_empty());
            assert_eq!(
                toast(&app).as_deref(),
                Some(tr("Clear the command line first."))
            );
            assert!(app.focused().agent.resume.is_some(), "the offer stays");
        }
        // Line cleared, but the shell is in another folder: nothing typed, the offer goes.
        let pane = app.any_pane_mut(id).unwrap();
        pane.line.feed(b"\x15");
        assert_eq!(pane.line.line(), "");
        let elsewhere = crate::test_dir::TempDir::new();
        pane.agent.resume_in = Some(elsewhere.path().to_path_buf());
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: true,
        });
        assert!(app.focused().session.take_sent().is_empty());
        assert_eq!(
            toast(&app).as_deref(),
            Some(crate::modules::agents::t(
                "the-shell-is-in-another-folder-now-nothing"
            ))
        );
        assert!(app.focused().agent.resume.is_none());
        // An unknown folder counts as another one.
        let pane = app.any_pane_mut(id).unwrap();
        pane.agent.resume = Some(claude());
        pane.agent.resume_in = None;
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: true,
        });
        assert!(app.focused().session.take_sent().is_empty());
        // The same folder and an empty line: typed.
        let pane = app.any_pane_mut(id).unwrap();
        pane.agent.resume = Some(claude());
        pane.agent.resume_in = here;
        let _ = app.agents_message(Msg::Resume {
            pane: id,
            enter: true,
        });
        let sent = String::from_utf8_lossy(&app.focused().session.take_sent()).into_owned();
        assert!(sent.ends_with("claude --continue\r"), "{sent:?}");
    }

    #[test]
    fn same_folder_needs_both_and_follows_links() {
        use std::path::Path;
        let dir = crate::test_dir::TempDir::new();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real = std::fs::canonicalize(&real).unwrap();
        assert!(agents::same_folder(Some(&real), Some(&real)));
        assert!(agents::same_folder(Some(&link), Some(&real)));
        assert!(!agents::same_folder(Some(&real), Some(Path::new("/"))));
        assert!(!agents::same_folder(None, Some(&real)));
        assert!(!agents::same_folder(Some(&real), None));
    }

    #[test]
    fn the_session_keeps_the_agent_of_a_local_pane() {
        let mut app = app();
        let id = app.focused().id;
        app.any_pane_mut(id).unwrap().agent.tracker = Some(Tracker::new(claude(), Instant::now()));
        let snapshot = app.snapshot();
        let crate::session_state::testing::Layout::Pane { agent, .. } =
            &crate::session_state::testing::tree(&snapshot.tabs[0])
        else {
            panic!("one pane");
        };
        assert_eq!(agent.as_deref(), Some("claude"));
        // Without an agent: nothing.
        app.any_pane_mut(id).unwrap().agent.forget();
        let snapshot = app.snapshot();
        let crate::session_state::testing::Layout::Pane { agent, .. } =
            &crate::session_state::testing::tree(&snapshot.tabs[0])
        else {
            panic!("one pane");
        };
        assert_eq!(*agent, None);
    }
}
