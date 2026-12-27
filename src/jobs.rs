// SPDX-License-Identifier: GPL-3.0-or-later
//! The job overview (Ctrl+Shift+Alt+J or "Job overview" in the palette): every command that has
//! run at least as long as the done notice's threshold (`[notifications] finished_after_secs`),
//! in every pane of every window (the hidden dropdown's too), the longest first, with how long
//! it runs, its command, where it is and its host. Enter or a click shows the pane wherever it
//! is (`App::reveal_pane`, as the done notice and the search in all panes do).
//!
//! That a command runs, and since when, comes from the two sources the done notice uses: the
//! shell integration's marks (a block whose output started, `Blocks::running`; a block guessed
//! at a `user@host` prompt too), or without them the watch Enter started at a `user@host`
//! prompt (`done_notice::Watch`). A program started where neither applies (a shell without the
//! integration and without a recognisable prompt) is not listed: nothing tells when it started.
//! The threshold applies even while the done notice itself is switched off: the overview is
//! asked for, it interrupts nobody.
//!
//! The text shown is the command as typed (read from the screen, or the line submitted for a
//! guessed block), else the name of the local foreground program (`Session::foreground_job`).
//! It is cleaned to one line and cut, kept only while the card is open and never logged. The
//! list is collected again every second (`TICK`) while the card is open.

use crate::present_view::text;
use std::time::{Duration, Instant};

use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, responsive, row, scrollable};
use iced::{Element, Length, Padding, Task};

use crate::config::Notifications;
use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::icons::{self, Glyph};
use crate::keymap::Action;
use crate::overlay::{self, CardKind, Place};
use crate::palette::KeyCommand;
use crate::picker;
use crate::session::PaneId;
use crate::theme::{self, dim};
use crate::windows::WinKey;
use crate::{Message, Pane, Tab};

/// How often the open card collects the jobs again (and its durations move on).
pub const TICK: Duration = Duration::from_secs(1);
/// Longest command shown, in characters.
const COMMAND_CHARS: usize = 120;
/// Longest place (window, tab, pane) and host shown, in characters.
const PLACE_CHARS: usize = 60;
/// Rows shown before the list scrolls.
const MAX_ROWS: usize = 10;
/// Rows a Page Up/Down moves.
const PAGE_ROWS: isize = 8;
/// Distance of the card from the top edge in design pixels.
const TOP: f32 = 72.0;
/// Width of the duration column (design pixels).
const DURATION_WIDTH: f32 = 72.0;

/// A command that runs in a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub pane: PaneId,
    pub started: Instant,
    /// The command (or the foreground program), one line and short; empty when not known.
    pub command: String,
    /// "Window 2 · 3: tab · pane name" (the window only where there are several, the tab's
    /// number only where its window has several, the pane's name only when it has one).
    pub place: String,
    /// The host the pane is connected to or its prompt shows, if it is not this computer.
    pub host: Option<String>,
}

/// The duration from which a running command is listed: the done notice's threshold.
pub fn threshold(settings: &Notifications) -> Duration {
    Duration::from_secs(u64::from(settings.finished_after_secs))
}

/// The jobs that have run at least `threshold` at `now`, the longest first (in the order
/// given where they started at the same moment).
pub fn long_jobs(mut jobs: Vec<Job>, threshold: Duration, now: Instant) -> Vec<Job> {
    jobs.retain(|job| now.saturating_duration_since(job.started) >= threshold);
    jobs.sort_by_key(|job| job.started);
    jobs
}

/// A running duration as a clock that ticks every second: "0:42", "12:05", "1:02:03".
pub fn clock(duration: Duration) -> String {
    let secs = duration.as_secs();
    let (hours, minutes, seconds) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Messages of the card (and its timer).
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Collect the jobs again (every `TICK` while a card is open).
    Tick,
    /// Show the pane of a job (a click on its row).
    Open(PaneId),
    Scrolled(f32),
    /// A click beside the card.
    Close,
}

/// The open card.
#[derive(Debug)]
pub struct State {
    pub list_id: iced::widget::Id,
    pub jobs: Vec<Job>,
    pub threshold: Duration,
    /// The pane of the selected job (it stays selected while the list changes around it).
    selected: Option<PaneId>,
    offset: f32,
}

impl State {
    pub fn new(jobs: Vec<Job>, threshold: Duration) -> Self {
        Self {
            list_id: iced::widget::Id::unique(),
            selected: jobs.first().map(|job| job.pane),
            jobs,
            threshold,
            offset: 0.0,
        }
    }

    /// The jobs collected again. The selected job stays selected; when it is over, the one now
    /// in its row is.
    pub fn set_jobs(&mut self, jobs: Vec<Job>, threshold: Duration) {
        let row = self.selected_index().unwrap_or(0);
        self.jobs = jobs;
        self.threshold = threshold;
        if self.selected_index().is_none() {
            self.selected = self
                .jobs
                .get(row.min(self.jobs.len().saturating_sub(1)))
                .map(|job| job.pane);
        }
    }

    pub fn selected(&self) -> Option<PaneId> {
        self.selected
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected?;
        self.jobs.iter().position(|job| job.pane == selected)
    }

    /// Moves the selection (Up/Down and Tab wrap around, the others stop at the ends).
    pub fn navigate(&mut self, command: KeyCommand) {
        let count = self.jobs.len() as isize;
        if count == 0 {
            return;
        }
        let at = self.selected_index().unwrap_or(0) as isize;
        let target = match command {
            KeyCommand::Step(delta) => (at + delta).rem_euclid(count),
            KeyCommand::Page(pages) => (at + pages * PAGE_ROWS).clamp(0, count - 1),
            KeyCommand::First => 0,
            KeyCommand::Last => count - 1,
            KeyCommand::Run | KeyCommand::Close => at,
        };
        self.selected = Some(self.jobs[target as usize].pane);
    }

    pub fn scrolled(&mut self, offset: f32) {
        self.offset = offset;
    }

    fn shown_rows(&self) -> usize {
        self.jobs.len().clamp(1, MAX_ROWS)
    }

    /// The scroll offset that brings the selected row into view, if it is not.
    fn scroll_target(&self) -> Option<f32> {
        let index = self.selected_index()?;
        let pitch = picker::row_height();
        let height = self.shown_rows() as f32 * pitch;
        let top = index as f32 * pitch;
        if top < self.offset {
            Some(top)
        } else if top + pitch > self.offset + height {
            Some((top + pitch - height).max(0.0))
        } else {
            None
        }
    }

    /// The line under the title: how many run, and from when on a command is listed.
    fn status(&self) -> String {
        let secs = self.threshold.as_secs() as usize;
        let duration = count_text(secs, "1 second", "{count} seconds");
        let template = if self.jobs.is_empty() {
            tr("No command has been running for {duration} or longer.").to_owned()
        } else {
            count_text(
                self.jobs.len(),
                "One command running for {duration} or longer",
                "{count} commands running for {duration} or longer",
            )
        };
        fill(&template, &[("duration", &duration)])
    }

    fn header(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let title = row![
            icons::icon(Glyph::Hourglass, t.verdigris_text, dim::scaled(18.0)),
            text(tr("Job overview"))
                .size(dim::font_heading())
                .font(fonts::UI_SEMIBOLD)
                .color(t.text),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let status = text(self.status())
            .size(dim::font_small())
            .color(t.text_tertiary);
        container(column![title, status].spacing(dim::space_xs()))
            .padding([dim::scaled(12.0), dim::space_xl()])
            .width(Length::Fill)
            .into()
    }

    fn row_view<'a>(&'a self, job: &'a Job, now: Instant) -> Element<'a, Msg> {
        let t = theme::tokens();
        let duration = container(
            text(clock(now.saturating_duration_since(job.started)))
                .size(dim::font_ui())
                .font(fonts::TERMINAL_FONT)
                .color(t.verdigris_text),
        )
        .width(Length::Fixed(dim::scaled(DURATION_WIDTH)));
        let command = if job.command.is_empty() {
            text(tr("unknown command")).color(t.text_tertiary)
        } else {
            text(job.command.as_str())
                .font(fonts::TERMINAL_FONT)
                .color(t.text)
        };
        let command = container(
            command
                .size(dim::font_ui())
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .width(Length::FillPortion(3))
        .clip(true);
        let place = match &job.host {
            Some(host) => format!("{} · {host}", job.place),
            None => job.place.clone(),
        };
        let place = container(
            text(place)
                .size(dim::font_small())
                .color(t.text_secondary)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .width(Length::FillPortion(2))
        .align_x(iced::alignment::Horizontal::Right)
        .clip(true);
        let line = row![duration, command, place]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        let entry = button(container(line).center_y(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(dim::list_row_height()))
            .padding([0.0, dim::scaled(10.0)])
            .on_press(Msg::Open(job.pane))
            .style(overlay::row_style(
                self.selected == Some(job.pane),
                dim::radius_button_large(),
            ));
        container(entry)
            .padding(Padding {
                bottom: picker::row_gap(),
                ..Padding::ZERO
            })
            .into()
    }

    fn list(&self) -> Element<'_, Msg> {
        let pitch = picker::row_height();
        if self.jobs.is_empty() {
            return iced::widget::space::vertical()
                .height(Length::Fixed(pitch))
                .into();
        }
        let now = Instant::now();
        let rows = column(self.jobs.iter().map(|job| self.row_view(job, now)));
        scrollable(
            container(rows)
                .padding(Padding {
                    right: dim::space_l(),
                    ..Padding::ZERO
                })
                .width(Length::Fill),
        )
        .direction(theme::scroll_vertical())
        .id(self.list_id.clone())
        .on_scroll(|viewport| Msg::Scrolled(viewport.absolute_offset().y))
        .height(Length::Fixed(self.shown_rows() as f32 * pitch))
        .into()
    }

    fn panel(&self, width: f32, anim: f32) -> Element<'_, Msg> {
        let hints = row![
            overlay::key_hint("↑↓", tr("move")),
            overlay::key_hint("Enter", tr("go to")),
            overlay::key_hint("Esc", tr("close"))
        ]
        .spacing(dim::scaled(14.0));
        let footer = container(hints)
            .padding([dim::scaled(10.0), dim::space_xl()])
            .width(Length::Fill)
            .style(overlay::footer_style(CardKind::Panel.radius()));
        let list = container(self.list()).padding([dim::space_s(), dim::space_m()]);
        let content = column![
            self.header(),
            overlay::divider(),
            list,
            overlay::divider(),
            footer
        ];
        overlay::card(content, CardKind::Panel, anim)
            .width(Length::Fixed(width))
            .into()
    }

    /// The modal card over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window| {
            let width =
                (dim::picker_width() * 1.3).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
            overlay::modal(
                self.panel(width, anim),
                Place::Top(TOP),
                Some(Msg::Close),
                anim,
            )
        })
        .into()
    }
}

/// The timer of the open card.
pub fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::Jobs(Msg::Tick))
}

/// What runs in `pane` and since when (see the module docs); `None` when nothing does or the
/// pane's connection has ended.
fn running_in(pane: &Pane) -> Option<(Instant, String)> {
    if !pane.status.is_running() {
        return None;
    }
    crate::blocks::lock(pane.session.blocks())
        .running()
        .or_else(|| {
            pane.done_watch
                .map(|watch| (watch.started(), String::new()))
        })
}

/// The card in the app: opening, the keys, collecting the jobs and the jump.
impl crate::App {
    /// Opens the card (or closes it, when it is open).
    pub(crate) fn toggle_jobs(&mut self) -> Task<Message> {
        if self.w.jobs.is_some() {
            return self.close_jobs();
        }
        self.close_for_card();
        let threshold = threshold(&self.settings.notifications);
        self.w.jobs = Some(State::new(self.running_jobs(), threshold));
        self.release_if_text_focused()
    }

    fn close_jobs(&mut self) -> Task<Message> {
        self.w.jobs = None;
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    /// The long commands of every window, the longest first.
    pub(crate) fn running_jobs(&self) -> Vec<Job> {
        let threshold = threshold(&self.settings.notifications);
        let now = Instant::now();
        let mut jobs = Vec::new();
        for key in self.window_keys() {
            let Some(win) = self.win(key) else {
                continue;
            };
            for (number, tab) in win.tabs.iter().enumerate() {
                for pane in tab.ordered_panes() {
                    let Some((started, command)) = running_in(pane) else {
                        continue;
                    };
                    if now.saturating_duration_since(started) < threshold {
                        continue;
                    }
                    jobs.push(Job {
                        pane: pane.id,
                        started,
                        command: job_command(pane, &command),
                        place: self.job_place(key, number, win.tabs.len(), tab, pane),
                        host: pane
                            .connected_host()
                            .or_else(|| pane.prompt_remote_host())
                            .map(|host| crate::cleantext::one_line_max(host, PLACE_CHARS)),
                    });
                }
            }
        }
        long_jobs(jobs, threshold, now)
    }

    /// Where a job runs: its window (where there are several), tab and the pane's own name.
    fn job_place(&self, key: WinKey, number: usize, tabs: usize, tab: &Tab, pane: &Pane) -> String {
        let mut parts: Vec<String> = self.window_name(key).into_iter().collect();
        let label = Self::tab_label(tab, self.settings.extras.tab_name_from_host);
        parts.push(if tabs > 1 {
            format!("{}: {label}", number + 1)
        } else {
            label
        });
        if let Some(name) = pane.name.as_ref().filter(|name| !name.trim().is_empty()) {
            parts.push(name.clone());
        }
        crate::urlhost::truncate_middle(
            &crate::cleantext::one_line(&parts.join(" · ")),
            PLACE_CHARS,
        )
    }

    /// Keys while the card is open; none of them reaches a shell.
    pub(crate) fn jobs_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Task<Message> {
        let action = self.keymap.action_for(key, modifiers, text);
        let Some(state) = self.w.jobs.as_mut() else {
            return Task::none();
        };
        if let Some(command) = crate::palette::key_command(key, modifiers) {
            match command {
                KeyCommand::Run => {
                    return match state.selected() {
                        Some(pane) => self.jobs_open(pane),
                        None => self.close_jobs(),
                    };
                }
                KeyCommand::Close => return self.close_jobs(),
                navigation => state.navigate(navigation),
            }
            return self.jobs_scroll();
        }
        match action {
            Some(Action::JobOverview) => self.close_jobs(),
            Some(action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomReset)) => {
                self.run_action(action)
            }
            _ => Task::none(),
        }
    }

    pub(crate) fn jobs_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Tick => self.jobs_refresh(),
            Msg::Open(pane) => return self.jobs_open(pane),
            Msg::Scrolled(offset) => {
                if let Some(state) = self.w.jobs.as_mut() {
                    state.scrolled(offset);
                }
            }
            Msg::Close => return self.close_jobs(),
        }
        Task::none()
    }

    /// Collects the jobs again for every open card (one timer serves all windows).
    fn jobs_refresh(&mut self) {
        if self.windows().all(|win| win.jobs.is_none()) {
            return;
        }
        let jobs = self.running_jobs();
        let threshold = threshold(&self.settings.notifications);
        for win in self.windows_mut() {
            if let Some(state) = win.jobs.as_mut() {
                state.set_jobs(jobs.clone(), threshold);
            }
        }
    }

    /// Scrolls the list so that the selected job is visible.
    fn jobs_scroll(&mut self) -> Task<Message> {
        let Some(state) = self.w.jobs.as_mut() else {
            return Task::none();
        };
        let Some(offset) = state.scroll_target() else {
            return Task::none();
        };
        state.scrolled(offset);
        iced::widget::operation::scroll_to(
            state.list_id.clone(),
            iced::widget::operation::AbsoluteOffset { x: 0.0, y: offset },
        )
    }

    /// Shows the pane of a job (its window, tab and place, with the focus); the card closes.
    /// A pane closed meanwhile only makes the list current again.
    pub(crate) fn jobs_open(&mut self, pane: PaneId) -> Task<Message> {
        if self.owner_of(pane).is_none() {
            self.jobs_refresh();
            return Task::none();
        }
        let close = self.close_jobs();
        match self.reveal_pane(pane) {
            Some(revealed) => Task::batch([close, self.finish_reveal(revealed)]),
            None => close,
        }
    }
}

/// The text of a job: the command as known, else the local foreground program's name (not
/// that of an ssh or tsh in front: the command runs on the other host).
fn job_command(pane: &Pane, command: &str) -> String {
    let command = crate::cleantext::one_line(command);
    let command = command.trim();
    if !command.is_empty() {
        return crate::urlhost::truncate_middle(command, COMMAND_CHARS);
    }
    if pane.launch.is_some() || pane.foreground_connection().is_some() {
        return String::new();
    }
    pane.session.foreground_job().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(pane: PaneId, started: Instant) -> Job {
        Job {
            pane,
            started,
            command: format!("job {pane}"),
            place: String::new(),
            host: None,
        }
    }

    fn ago(now: Instant, secs: u64) -> Instant {
        now.checked_sub(Duration::from_secs(secs))
            .expect("the clock runs long enough")
    }

    #[test]
    fn long_jobs_are_the_ones_past_the_threshold_longest_first() {
        let now = Instant::now();
        let jobs = vec![
            job(1, ago(now, 15)),
            job(2, ago(now, 9)),
            job(3, ago(now, 300)),
            job(4, ago(now, 10)),
            job(5, ago(now, 300)),
        ];
        let listed: Vec<PaneId> = long_jobs(jobs, Duration::from_secs(10), now)
            .iter()
            .map(|job| job.pane)
            .collect();
        // 9 s is too short, exactly 10 s counts; the same start keeps the given order.
        assert_eq!(listed, [3, 5, 1, 4]);
        assert!(long_jobs(Vec::new(), Duration::ZERO, now).is_empty());
    }

    #[test]
    fn durations_tick_as_a_clock() {
        assert_eq!(clock(Duration::from_millis(999)), "0:00");
        assert_eq!(clock(Duration::from_secs(42)), "0:42");
        assert_eq!(clock(Duration::from_secs(12 * 60 + 5)), "12:05");
        assert_eq!(clock(Duration::from_secs(3600 + 2 * 60 + 3)), "1:02:03");
        assert_eq!(clock(Duration::from_secs(100 * 3600)), "100:00:00");
    }

    #[test]
    fn the_selection_follows_its_job_and_moves_with_the_keys() {
        let now = Instant::now();
        let mut state = State::new(
            vec![
                job(1, ago(now, 30)),
                job(2, ago(now, 20)),
                job(3, ago(now, 10)),
            ],
            Duration::from_secs(10),
        );
        assert_eq!(state.selected(), Some(1));
        state.navigate(KeyCommand::Step(-1));
        assert_eq!(state.selected(), Some(3), "Up wraps around");
        state.navigate(KeyCommand::Step(1));
        assert_eq!(state.selected(), Some(1));
        state.navigate(KeyCommand::Last);
        assert_eq!(state.selected(), Some(3));
        state.navigate(KeyCommand::Page(-1));
        assert_eq!(state.selected(), Some(1), "a page stops at the end");
        state.navigate(KeyCommand::Step(1));
        // A new longer job comes first: the selected one stays selected.
        state.set_jobs(
            vec![
                job(4, ago(now, 60)),
                job(1, ago(now, 30)),
                job(2, ago(now, 20)),
            ],
            Duration::from_secs(10),
        );
        assert_eq!(state.selected(), Some(2));
        // It ended: the job now in its row is selected, or the last one.
        state.set_jobs(
            vec![job(4, ago(now, 60)), job(1, ago(now, 30))],
            Duration::from_secs(10),
        );
        assert_eq!(state.selected(), Some(1));
        state.set_jobs(Vec::new(), Duration::from_secs(10));
        assert_eq!(state.selected(), None);
        state.navigate(KeyCommand::Step(1));
        assert_eq!(state.selected(), None);
    }

    #[test]
    fn status_texts_in_both_languages() {
        use crate::i18n::{set_language, Lang};
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        let now = Instant::now();
        let mut state = State::new(Vec::new(), Duration::from_secs(10));
        set_language(Lang::En);
        assert_eq!(
            state.status(),
            "No command has been running for 10 seconds or longer."
        );
        state.set_jobs(vec![job(1, ago(now, 30))], Duration::from_secs(1));
        assert_eq!(state.status(), "One command running for 1 second or longer");
        set_language(Lang::De);
        state.set_jobs(
            vec![job(1, ago(now, 30)), job(2, ago(now, 30))],
            Duration::from_secs(75),
        );
        assert_eq!(
            state.status(),
            "2 Befehle laufen seit 75 Sekunden oder länger"
        );
    }

    #[test]
    fn job_texts_have_german_translations() {
        use crate::i18n::tests::{assert_translated, has_german};
        assert_translated(include_str!("jobs.rs"));
        for key in [
            "Job overview",
            "1 second",
            "{count} seconds",
            "One command running for {duration} or longer",
            "{count} commands running for {duration} or longer",
        ] {
            assert!(has_german(key), "missing German text: {key}");
        }
    }

    /// The app: jobs of every window and tab, the jump, the timer, the keys.
    mod app {
        use super::*;
        use crate::test_env::{app, key_press};
        use iced::keyboard::key::Named;

        /// Lets pane `pane` run a command (`text`) since `secs` ago, as the shell integration
        /// reports it: the prompt, the command, the start of its output.
        fn run(app: &crate::App, pane: PaneId, text: &str, secs: u64) {
            let session = &app.any_pane(pane).expect("pane").session;
            crate::blocks::tests::feed_session(
                session,
                &format!("\x1b]133;A\x07$ \x1b]133;B\x07{text}\r\n\x1b]133;C\x07"),
            );
            // The start as if it had been `secs` ago (the marks take the moment they arrive).
            let mut blocks = crate::blocks::lock(session.blocks());
            blocks.backdate_running(Duration::from_secs(secs));
        }

        fn listed(app: &crate::App) -> Vec<(PaneId, String)> {
            app.w
                .jobs
                .as_ref()
                .expect("the card is open")
                .jobs
                .iter()
                .map(|job| (job.pane, job.command.clone()))
                .collect()
        }

        #[test]
        fn jobs_of_every_window_and_tab_longest_first_and_the_jump() {
            let mut app = app();
            app.settings.notifications.finished_after_secs = 10;
            let first = app.w.key;
            let one = app.focused().id;
            run(&app, one, "make all", 120);
            let _ = app.run_action(Action::NewTab);
            let short = app.focused().id;
            run(&app, short, "sleep 5", 5);
            let _ = app.run_action(Action::NewTab);
            let other_tab = app.focused().id;
            // Without the shell integration: the watch of a `user@host` prompt.
            app.pane_mut(other_tab).expect("pane").done_watch =
                crate::done_notice::Watch::start(Some(1), ago(Instant::now(), 600));
            app.select_tab(0);
            let second = app.open_window_for_test();
            let two = app.win(second).unwrap().focused().id;
            run(&app, two, "cargo test", 30);
            let tab = app.fresh_tab(None).unwrap();
            let dropdown = app.add_hidden_dropdown(vec![tab], 0);
            let three = app.win(dropdown).unwrap().focused().id;
            run(&app, three, "tail -f log", 60);
            app.make_current(first);
            app.make_acting(first);

            let _ = app.run_action(Action::JobOverview);
            let jobs = listed(&app);
            let panes: Vec<PaneId> = jobs.iter().map(|(pane, _)| *pane).collect();
            assert_eq!(panes, [other_tab, one, three, two], "the longest first");
            assert_eq!(jobs[1].1, "make all");
            assert!(!panes.contains(&short), "shorter than the threshold");
            let state = app.w.jobs.as_ref().unwrap();
            let place = |pane| {
                state
                    .jobs
                    .iter()
                    .find(|job| job.pane == pane)
                    .unwrap()
                    .place
                    .clone()
            };
            assert!(place(one).starts_with("Window 1 · 1: "), "{}", place(one));
            assert!(place(other_tab).starts_with("Window 1 · 3: "));
            assert!(place(two).starts_with("Window 2 · "), "{}", place(two));
            assert!(place(three).starts_with("Dropdown · "), "{}", place(three));
            let _ = app.view();

            // The timer collects again: the short one has become long meanwhile.
            run(&app, short, "sleep 5", 50);
            let _ = app.update(Message::Jobs(Msg::Tick));
            assert!(listed(&app).iter().any(|(pane, _)| *pane == short));

            // Down, Enter: the second job's pane in the first tab is shown; the card closes.
            app.select_tab(2);
            let _ = app.update(key_press(
                Key::Named(Named::ArrowDown),
                Modifiers::empty(),
                None,
            ));
            let _ = app.update(key_press(
                Key::Named(Named::Enter),
                Modifiers::empty(),
                None,
            ));
            assert!(app.w.jobs.is_none());
            assert_eq!(app.w.active, 0);
            assert_eq!(app.focused().id, one);

            // A click on the job in the hidden dropdown shows that window.
            let _ = app.run_action(Action::JobOverview);
            let _ = app.update(Message::Jobs(Msg::Open(three)));
            assert!(app.w.jobs.is_none());
            let win = app.win(dropdown).unwrap();
            assert!(!win.hidden(), "the dropdown window is shown");
            assert_eq!(win.focused().id, three);
        }

        #[test]
        fn the_shortcut_and_escape_close_it_and_a_closed_pane_only_refreshes() {
            let mut app = app();
            app.settings.notifications.finished_after_secs = 0;
            let _ = app.run_action(Action::JobOverview);
            assert!(app.w.jobs.is_some());
            let _ = app.update(key_press(
                Key::Named(Named::Escape),
                Modifiers::empty(),
                None,
            ));
            assert!(app.w.jobs.is_none());
            let _ = app.run_action(Action::JobOverview);
            let _ = app.run_action(Action::JobOverview);
            assert!(app.w.jobs.is_none(), "the shortcut toggles it");
            // A pane that is gone: the card stays.
            let _ = app.run_action(Action::JobOverview);
            let _ = app.update(Message::Jobs(Msg::Open(9_999)));
            assert!(app.w.jobs.is_some());
            // Nothing runs: Enter closes.
            let _ = app.update(key_press(
                Key::Named(Named::Enter),
                Modifiers::empty(),
                None,
            ));
            assert!(app.w.jobs.is_none());
        }
    }
}
