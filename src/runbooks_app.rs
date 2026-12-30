// SPDX-License-Identifier: GPL-3.0-or-later
//! The runbooks panel of the sidebar (see `sidebar.rs`, `runbook.rs`): the list of the
//! runbook files, one runbook step by step, and the way a step goes to a pane.
//!
//! A step never runs by itself and never without the confirmation card
//! (`runbook_card.rs`): choosing it (Enter, a click on "Run…") only opens the card, and only
//! its Run (Ctrl+Enter, or the button) sends. From there the step takes the path of a pasted
//! snippet with "send Enter" (`App::paste_with`): with the broadcast it reaches every
//! participating pane, a multi-line step into several panes asks again, and a dangerous
//! command for a live host asks again in the live host confirmation (`guard.rs`). Nothing
//! moves on to the next step by itself either; the highlight only moves down one after a
//! run, for the user to choose again.
//!
//! An evidence log that runs for a pane the step reaches gets a note with the runbook, the
//! step and its code as written (the variables as `{{name}}`, never their values); the
//! command itself is in the log as for any typed command.

use crate::present_view::text;
use std::collections::BTreeMap;
use std::path::PathBuf;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, scrollable};
use iced::{Border, Element, Length, Task};

use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::modules::broadcast::ring::Origin;
use crate::overlay;
use crate::runbook::{self, Entry, Item, Runbook};
use crate::runbook_card::{self, Outcome, Target};
use crate::session::PaneId;
use crate::sidebar::{self, Content};
use crate::theme::{self, dim, ButtonKind};
use crate::{fonts, App, Message, Win};

/// Id of the scrollable of the panel.
const SCROLL: &str = "runbooks-scroll";

/// Longest code shown in the evidence log note, in characters.
const NOTE_CODE_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Read the folder (and the open runbook) again.
    Reload,
    /// Open the runbook with this index in the list.
    Open(usize),
    /// Back to the list.
    Back,
    /// Ask before step `index` runs (opens the confirmation card; sends nothing).
    Ask(usize),
    /// A message of the confirmation card.
    Card(runbook_card::Msg),
}

/// A runbook that is open in the panel.
pub struct Open {
    pub entry: Entry,
    pub book: Runbook,
    /// The values typed for its variables in this run (by name, shared by its steps; never
    /// written anywhere).
    pub values: BTreeMap<String, String>,
}

/// A step on its way: the note the evidence log gets once it is delivered.
pub struct PendingNote {
    origin: Origin,
    text: String,
    note: String,
}

/// The panel's state in one window.
#[derive(Default)]
pub struct State {
    pub entries: Vec<Entry>,
    /// More files than the list keeps.
    pub more: bool,
    /// Why the folder or the runbook could not be read.
    pub error: Option<String>,
    pub open: Option<Open>,
    /// The highlighted row: a runbook of the list, or a step of the open runbook.
    pub selected: usize,
    /// The confirmation before a step runs.
    pub card: Option<runbook_card::State>,
    note: Option<PendingNote>,
}

impl App {
    /// The folder of the runbooks (none without a config file: tests).
    fn runbooks_folder(&self) -> Option<PathBuf> {
        self.config_file.path.as_deref().map(runbook::folder_beside)
    }

    /// The panel was opened: the list is read again. A missing folder is made (private), so
    /// the user finds it.
    pub(crate) fn runbooks_opened(&mut self) {
        self.runbooks_reload();
    }

    fn runbooks_reload(&mut self) {
        let folder = self.runbooks_folder();
        let state = &mut self.w.runbooks;
        state.error = None;
        let Some(folder) = folder else {
            state.entries.clear();
            return;
        };
        if !folder.exists() {
            use std::os::unix::fs::DirBuilderExt;
            let _ = std::fs::DirBuilder::new().mode(0o700).create(&folder);
        }
        match runbook::list(&folder) {
            Ok((entries, more)) => {
                state.entries = entries;
                state.more = more;
            }
            Err(err) => {
                state.entries.clear();
                state.error = Some(fill(
                    tr("The runbooks folder could not be read: {error}"),
                    &[("error", &err.to_string())],
                ));
            }
        }
        // The open runbook is read again too (it may have been edited).
        if let Some(open) = &mut state.open {
            match runbook::load(&open.entry.path) {
                Ok(book) => open.book = book,
                Err(error) => {
                    state.open = None;
                    state.error = Some(error);
                }
            }
        }
        let rows = match &state.open {
            Some(open) => open.book.steps.len(),
            None => state.entries.len(),
        };
        state.selected = state.selected.min(rows.saturating_sub(1));
    }

    fn runbooks_open(&mut self, index: usize) {
        let state = &mut self.w.runbooks;
        let Some(entry) = state.entries.get(index).cloned() else {
            return;
        };
        match runbook::load(&entry.path) {
            Ok(book) => {
                state.error = None;
                state.open = Some(Open {
                    entry,
                    book,
                    values: BTreeMap::new(),
                });
                state.selected = 0;
            }
            Err(error) => state.error = Some(error),
        }
    }

    fn runbooks_back(&mut self) {
        let state = &mut self.w.runbooks;
        if let Some(open) = state.open.take() {
            state.selected = state
                .entries
                .iter()
                .position(|entry| entry.path == open.entry.path)
                .unwrap_or(0);
        }
        state.error = None;
    }

    pub(crate) fn runbooks_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Reload => self.runbooks_reload(),
            Msg::Open(index) => {
                self.w.runbooks.selected = index;
                self.runbooks_open(index);
            }
            Msg::Back => self.runbooks_back(),
            Msg::Ask(index) => return self.runbook_ask(index),
            Msg::Card(message) => return self.runbook_card_message(message),
        }
        self.runbooks_scroll()
    }

    /// Keeps the highlighted row in view.
    fn runbooks_scroll(&self) -> Task<Message> {
        crate::focus::scroll_into_view(SCROLL.into(), row_id(self.w.runbooks.selected))
    }

    /// The panel's keys while the sidebar has the keyboard: Up, Down, Home and End move the
    /// highlight, Enter and Space open the runbook or ask before the step runs, Backspace goes
    /// back to the list, F5 reads the folder again. `None`: not one of them.
    pub(crate) fn runbooks_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
    ) -> Option<Task<Message>> {
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        let Key::Named(named) = key else {
            return None;
        };
        let state = &mut self.w.runbooks;
        let rows = match &state.open {
            Some(open) => open.book.steps.len(),
            None => state.entries.len(),
        };
        let last = rows.saturating_sub(1);
        match named {
            Named::ArrowUp => state.selected = state.selected.saturating_sub(1),
            Named::ArrowDown => state.selected = (state.selected + 1).min(last),
            Named::Home => state.selected = 0,
            Named::End => state.selected = last,
            Named::Enter | Named::Space => {
                if rows == 0 {
                    return Some(Task::none());
                }
                let selected = state.selected;
                let message = if state.open.is_some() {
                    Msg::Ask(selected)
                } else {
                    Msg::Open(selected)
                };
                return Some(self.runbooks_message(message));
            }
            Named::Backspace => self.runbooks_back(),
            Named::F5 => self.runbooks_reload(),
            _ => return None,
        }
        Some(self.runbooks_scroll())
    }

    /// Opens the confirmation for step `index` of the open runbook. Sends nothing.
    fn runbook_ask(&mut self, index: usize) -> Task<Message> {
        // Another question is open: one at a time.
        if self.top_modal(false).is_some() {
            return Task::none();
        }
        let Some(open) = &self.w.runbooks.open else {
            return Task::none();
        };
        let Some(step) = open.book.steps.get(index).cloned() else {
            return Task::none();
        };
        let title = book_title(open);
        let total = open.book.steps.len();
        let values = open.values.clone();
        // The panes of the visible tab that run a program; the focused one chosen first.
        let focused = self.focused().id;
        let targets: Vec<Target> = self
            .tab()
            .panes
            .iter()
            .map(|(_, pane)| pane)
            .filter(|pane| pane.status.is_running())
            .map(|pane| Target {
                pane: pane.id,
                label: Self::pane_label(pane),
                reach: self.input_targets(Origin::Snippet(pane.id, true)).len(),
            })
            .collect();
        if targets.is_empty() {
            self.show_toast(tr("No pane in this tab can take the step.").to_owned());
            return Task::none();
        }
        let chosen = targets
            .iter()
            .position(|target| target.pane == focused)
            .unwrap_or(0);
        self.w.runbooks.selected = index;
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        crate::focus::clear(crate::focus::Scope::RunbookCard);
        let card =
            runbook_card::State::new(title, (index + 1, total), step, &values, targets, chosen);
        let task = card.focus_first().map(card_message);
        self.w.runbooks.card = Some(card);
        task
    }

    pub(crate) fn runbook_card_message(&mut self, message: runbook_card::Msg) -> Task<Message> {
        // Covered by the close question: the card takes nothing until it is answered.
        if self.w.pending_close.is_some() || self.w.pending_group.is_some() {
            return Task::none();
        }
        let Some(card) = &mut self.w.runbooks.card else {
            return Task::none();
        };
        match card.update(message) {
            Outcome::Nothing => Task::none(),
            Outcome::Cancel => {
                self.w.runbooks.card = None;
                Task::none()
            }
            Outcome::Run { pane, command } => match self.w.runbooks.card.take() {
                Some(card) => self.runbook_run(&card, pane, command),
                None => Task::none(),
            },
        }
    }

    /// The confirmed step goes to `pane`: the path of a snippet with "send Enter".
    fn runbook_run(
        &mut self,
        card: &runbook_card::State,
        pane: PaneId,
        command: String,
    ) -> Task<Message> {
        if let Some(open) = &mut self.w.runbooks.open {
            open.values.extend(card.values());
            if card.number < open.book.steps.len() {
                self.w.runbooks.selected = card.number;
            }
        }
        // The pane ended or closed while the card was open: nothing goes anywhere else.
        if !self
            .any_pane(pane)
            .is_some_and(|pane| pane.status.is_running())
        {
            self.show_toast(tr("The step was not sent: its pane is gone.").to_owned());
            return Task::none();
        }
        // What `paste_with` sends, to know it again when it is delivered (`runbook_delivered`).
        let text: String = command
            .chars()
            .filter(|&c| !crate::keys::dropped_from_paste(c))
            .collect();
        let code =
            crate::cleantext::one_line_max(&card.step.code.replace('\n', " ↵ "), NOTE_CODE_CHARS);
        let note = format!(
            "runbook step {} of {} in \"{}\": {code}",
            card.number, card.total, card.runbook
        );
        self.w.runbooks.note = Some(PendingNote {
            origin: Origin::Snippet(pane, true),
            text,
            note,
        });
        Task::batch([
            self.paste_with(pane, command, Some(true)),
            self.runbooks_scroll(),
        ])
    }

    /// Input was delivered to `reached`: if it is the runbook step on its way (also after the
    /// questions of the broadcast or the live host guard), the evidence logs of those panes
    /// get its note.
    pub(crate) fn runbook_delivered(&mut self, reached: &[PaneId], bytes: &[u8], origin: Origin) {
        // shortcut: a step whose question was cancelled keeps its note until the next step;
        // the same text from the same pane's snippet path would then get it. A sequence
        // number would need `Origin` to carry it.
        let matches = self
            .w
            .runbooks
            .note
            .as_ref()
            .is_some_and(|note| note.origin == origin && note.text.as_bytes() == bytes);
        if !matches {
            return;
        }
        let Some(note) = self.w.runbooks.note.take() else {
            return;
        };
        for id in reached {
            if let Some(pane) = self.any_pane(*id) {
                pane.session.recording_note(note.note.clone());
            }
        }
    }

    /// Keys while the card is open: Escape cancels, Ctrl+Enter runs; Tab, Enter, Space and
    /// Left/Right operate the controls (not while a text field took the key, `captured`).
    pub(crate) fn runbook_card_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        captured: bool,
    ) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.runbook_card_message(runbook_card::Msg::Cancel);
        }
        if runbook_card::is_run_chord(key, modifiers) {
            return self.runbook_card_message(runbook_card::Msg::Run);
        }
        if captured {
            return Task::none();
        }
        let Some(card) = self.w.runbooks.card.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(card_message);
        match message {
            Some(message) => Task::batch([task, self.runbook_card_message(message)]),
            None => task,
        }
    }

    /// The card over the window, if it is open.
    pub(crate) fn runbook_card_layer<'a>(
        &'a self,
        win: &'a Win,
        anim: f32,
    ) -> Option<Element<'a, Message>> {
        let card = win.runbooks.card.as_ref()?;
        Some(card.view(anim).map(card_message))
    }

    /// What the sidebar shows for the runbooks.
    pub(crate) fn runbooks_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let state = &win.runbooks;
        let mut buttons = Vec::new();
        if state.open.is_some() {
            buttons.push(sidebar::header_button(
                Glyph::List,
                tr("All runbooks"),
                panel_message(Msg::Back),
            ));
        }
        buttons.push(sidebar::header_button(
            Glyph::Clock,
            tr("Read again"),
            panel_message(Msg::Reload),
        ));
        let mut rows: Vec<Element<'_, Message>> = Vec::new();
        if let Some(error) = &state.error {
            rows.push(overlay::hint_colored(
                error.clone(),
                theme::tokens().copper_text,
            ));
        }
        let (title, hint) = match &state.open {
            Some(open) => {
                book_rows(open, state.selected, &mut rows);
                (
                    book_title(open),
                    tr("↑↓ choose · Enter run… · Backspace list · Esc terminal"),
                )
            }
            None => {
                self.list_rows(state, &mut rows);
                (
                    tr("Runbooks").to_owned(),
                    tr("↑↓ choose · Enter open · F5 read again · Esc terminal"),
                )
            }
        };
        let body = scrollable(column(rows).spacing(dim::space_s()))
            .id(SCROLL)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill)
            .into();
        Content {
            title,
            buttons,
            body,
            hint: hint.to_owned(),
        }
    }

    fn list_rows<'a>(&'a self, state: &'a State, rows: &mut Vec<Element<'a, Message>>) {
        if state.entries.is_empty() {
            rows.push(overlay::hint(tr(
                "No runbooks yet. Put Markdown files (.md) into this folder; each code block becomes a step:",
            )));
            let folder = self
                .runbooks_folder()
                .map(|folder| {
                    crate::recorder::display_path(&folder, self.recording_env.home.as_deref())
                })
                .unwrap_or_default();
            rows.push(
                text(folder)
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .into(),
            );
            return;
        }
        for (index, entry) in state.entries.iter().enumerate() {
            let file = entry
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let shown = match crate::library::badge(crate::library::Kind::Runbook, file) {
                Some(badge) => format!("{} · {badge}", entry.name),
                None => entry.name.clone(),
            };
            let label = text(shown)
                .size(dim::font_ui())
                .wrapping(text::Wrapping::None);
            let row = button(label)
                .on_press(panel_message(Msg::Open(index)))
                .width(Length::Fill)
                .padding([dim::space_s(), dim::space_m()])
                .style(overlay::row_style(
                    index == state.selected,
                    dim::radius_button(),
                ));
            rows.push(container(row).id(row_id(index)).into());
        }
        if state.more {
            rows.push(overlay::hint(fill(
                tr("Only the first {count} runbooks are listed."),
                &[("count", &runbook::MAX_FILES.to_string())],
            )));
        }
    }
}

/// The rows of an open runbook: its problems, then headings, paragraphs and steps in order.
fn book_rows<'a>(open: &'a Open, selected: usize, rows: &mut Vec<Element<'a, Message>>) {
    let t = theme::tokens();
    for line in open.book.problem_lines() {
        rows.push(overlay::hint_colored(line, t.copper_text));
    }
    if open.book.steps.is_empty() {
        rows.push(overlay::hint(tr(
            "This runbook has no steps (code blocks).",
        )));
    }
    for item in &open.book.items {
        match item {
            // The title is the panel's title already.
            Item::Heading(1, heading) if *heading == open.book.title => {}
            Item::Heading(level, heading) => rows.push(
                text(heading.clone())
                    .size(if *level <= 2 {
                        dim::font_ui() + 1.0
                    } else {
                        dim::font_ui()
                    })
                    .font(fonts::UI_SEMIBOLD)
                    .into(),
            ),
            Item::Text(paragraph) => rows.push(
                text(paragraph.clone())
                    .size(dim::font_small())
                    .color(t.text_secondary)
                    .into(),
            ),
            Item::Step(index) => {
                let step = &open.book.steps[*index];
                rows.push(step_row(*index, step, open.book.steps.len(), selected));
            }
        }
    }
}

/// A step: its number, language and variables, "Run…", and the code as it is written.
fn step_row(
    index: usize,
    step: &runbook::Step,
    total: usize,
    selected: usize,
) -> Element<'_, Message> {
    let t = theme::tokens();
    let mut label = fill(
        tr("Step {number} of {total}"),
        &[
            ("number", &(index + 1).to_string()),
            ("total", &total.to_string()),
        ],
    );
    if !step.lang.is_empty() {
        label = format!("{label} · {}", step.lang);
    }
    if !step.variables.is_empty() {
        let count = count_text(step.variables.len(), "1 variable", "{count} variables");
        label = format!("{label} · {count}");
    }
    let header = row![
        text(label)
            .size(dim::font_small())
            .color(t.text_tertiary)
            .width(Length::Fill),
        overlay::compact_action(
            tr("Run…"),
            ButtonKind::Secondary,
            Some(panel_message(Msg::Ask(index))),
        ),
    ]
    .align_y(iced::Alignment::Center);
    let code = overlay::inset(
        text(step.code.clone())
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(t.text_icon),
    )
    .padding([dim::space_s(), dim::space_m()])
    .width(Length::Fill);
    let highlighted = index == selected;
    container(column![header, code].spacing(dim::space_xs()))
        .id(row_id(index))
        .padding(dim::space_xs())
        .style(move |_| container::Style {
            border: Border {
                color: if highlighted {
                    theme::tokens().verdigris
                } else {
                    iced::Color::TRANSPARENT
                },
                width: 1.5,
                radius: dim::radius_button().into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// The title of an open runbook: its first heading, else the file name.
fn book_title(open: &Open) -> String {
    if open.book.title.is_empty() {
        open.entry.name.clone()
    } else {
        open.book.title.clone()
    }
}

fn row_id(index: usize) -> iced::widget::Id {
    iced::widget::Id::from(format!("runbook-row-{index}"))
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Runbooks(message))
}

fn card_message(message: runbook_card::Msg) -> Message {
    panel_message(Msg::Card(message))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;
    use crate::palette_entries::Command;
    use crate::test_dir::TempDir;
    use crate::test_env::key_press as press;

    /// An app with its config below `dir` and the runbook `name` in its runbooks folder.
    fn app_with(dir: &TempDir, name: &str, text: &str) -> App {
        let app = crate::test_env::app_with_config(dir);
        let folder = app.runbooks_folder().expect("a config file");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), text).unwrap();
        app
    }

    fn key(app: &mut App, named: Named, modifiers: Modifiers) {
        let _ = app.update(press(Key::Named(named), modifiers, None));
    }

    fn typed(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(press(
                Key::Character(s.as_str().into()),
                Modifiers::empty(),
                Some(&s),
            ));
        }
    }

    /// Ctrl+Shift+Alt+B.
    fn shortcut(app: &mut App) {
        let _ = app.update(press(
            Key::Character("B".into()),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
            None,
        ));
    }

    /// The card's controls register for the keyboard focus, as with a frame of the app.
    fn rebuild(app: &App) {
        crate::focus::set_window(app.w.key.0);
        if let Some(card) = &app.w.runbooks.card {
            card.rebuild();
        }
    }

    fn card(app: &mut App, message: runbook_card::Msg) {
        let _ = app.update(card_message(message));
    }

    fn has_output(app: &App, id: PaneId, output: &str) -> bool {
        app.pane_by_id(id)
            .expect("pane exists")
            .session
            .visible_text()
            .lines()
            .any(|line| line.trim_end().ends_with(output) && !line.contains("echo"))
    }

    fn wait_for(app: &App, id: PaneId, output: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if has_output(app, id, output) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn stays_silent(app: &App, id: PaneId, output: &str) -> bool {
        std::thread::sleep(Duration::from_millis(300));
        !has_output(app, id, output)
    }

    #[test]
    fn a_runbook_step_is_never_sent_without_confirmation() {
        let dir = TempDir::sub("runbook-confirm");
        let mut app = app_with(
            &dir,
            "check.md",
            "# Check\n\nSay the answer.\n\n```sh\necho rb-$((6*7))\n```\n",
        );
        let id = app.focused().id;
        // The shortcut opens the sidebar with the keyboard in it; Enter opens the runbook.
        shortcut(&mut app);
        assert!(app.w.sidebar.shows(sidebar::Panel::Runbooks) && app.w.sidebar.focused);
        assert_eq!(app.w.runbooks.entries.len(), 1);
        key(&mut app, Named::Enter, Modifiers::empty());
        let open = app.w.runbooks.open.as_ref().expect("the runbook is open");
        assert_eq!(open.book.title, "Check");
        let _ = app.view();
        // Typing while the sidebar has the keyboard reaches no shell.
        typed(&mut app, "zz");
        assert_eq!(app.focused().line.line(), "");
        // Enter on the step only asks; a held Enter lands on Cancel.
        key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.runbooks.card.is_some(), "the card asks first");
        assert!(stays_silent(&app, id, "rb-42"));
        rebuild(&app);
        typed(&mut app, "zz");
        let _ = app.update(Message::Paste(Some("echo pasted-$((1+1))\n".into())));
        assert_eq!(app.focused().line.line(), "");
        key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.runbooks.card.is_none(), "Enter pressed Cancel");
        assert!(stays_silent(&app, id, "rb-42"));
        // A click on "Run…" asks too; Escape and the scrim cancel.
        let _ = app.update(panel_message(Msg::Ask(0)));
        assert!(app.w.runbooks.card.is_some());
        key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.runbooks.card.is_none());
        let _ = app.update(panel_message(Msg::Ask(0)));
        card(&mut app, runbook_card::Msg::Cancel);
        assert!(app.w.runbooks.card.is_none());
        assert!(stays_silent(&app, id, "rb-42"));
        // A run message without a card sends nothing.
        card(&mut app, runbook_card::Msg::Run);
        assert!(stays_silent(&app, id, "rb-42"));
        // Ctrl+Enter in the card runs it, with Enter.
        let _ = app.update(panel_message(Msg::Ask(0)));
        key(&mut app, Named::Enter, Modifiers::CTRL);
        assert!(app.w.runbooks.card.is_none());
        assert!(wait_for(&app, id, "rb-42"));
        // Escape gives the keyboard back to the terminal; the shortcut closes the sidebar.
        key(&mut app, Named::Escape, Modifiers::empty());
        assert!(!app.w.sidebar.focused && app.w.sidebar.open.is_some());
        typed(&mut app, "x");
        assert_eq!(app.focused().line.line(), "x");
        shortcut(&mut app);
        assert!(app.w.sidebar.open.is_none());
    }

    #[test]
    fn variables_are_asked_for_and_quoted_as_one_word() {
        let dir = TempDir::sub("runbook-variables");
        let mut app = app_with(
            &dir,
            "say.md",
            "```\necho {{word}}\necho {{ word }}-2\n```\n",
        );
        let id = app.focused().id;
        let _ = app.run_action(crate::keymap::Action::ToggleRunbooks);
        let _ = app.update(panel_message(Msg::Open(0)));
        let _ = app.update(panel_message(Msg::Ask(0)));
        let names: Vec<String> = app
            .w
            .runbooks
            .card
            .as_ref()
            .unwrap()
            .fields
            .iter()
            .map(|f| f.name.clone())
            .collect();
        assert_eq!(names, ["word"]);
        // Without a value, or with one the quoting cannot carry: no run.
        card(&mut app, runbook_card::Msg::Input(0, "it's".into()));
        card(&mut app, runbook_card::Msg::Run);
        assert!(app.w.runbooks.card.is_some());
        card(&mut app, runbook_card::Msg::Input(0, "a b;uname -s".into()));
        card(&mut app, runbook_card::Msg::Run);
        assert!(app.w.runbooks.card.is_none());
        assert!(wait_for(&app, id, "a b;uname -s-2"));
        assert!(has_output(&app, id, "a b;uname -s"));
        let screen = app.focused().session.visible_text();
        assert!(
            !screen.lines().any(|line| line.trim_end() == "Linux"),
            "{screen}"
        );
        // The value is remembered for the next step of this runbook.
        let _ = app.update(panel_message(Msg::Ask(0)));
        assert_eq!(
            app.w.runbooks.card.as_ref().unwrap().fields[0].value,
            "a b;uname -s"
        );
    }

    #[test]
    fn a_step_can_go_to_another_pane_and_passes_the_live_host_guard() {
        let dir = TempDir::sub("runbook-panes");
        let mut app = app_with(
            &dir,
            "two.md",
            "```\necho other-$((3*3))\n```\n```\nrm -rf /tmp/patina-runbook-none\n```\n",
        );
        let first = app.focused().id;
        let _ = app.run_action(crate::keymap::Action::SplitBeside);
        let second = app.focused().id;
        assert_ne!(first, second);
        let _ = app.run_action(crate::keymap::Action::ToggleRunbooks);
        let _ = app.update(panel_message(Msg::Open(0)));
        let _ = app.update(panel_message(Msg::Ask(0)));
        let chosen = |app: &App| {
            let card = app.w.runbooks.card.as_ref().unwrap();
            card.targets[card.target].pane
        };
        assert_eq!(chosen(&app), second, "the focused pane first");
        card(&mut app, runbook_card::Msg::Pane(false));
        assert_eq!(chosen(&app), first);
        card(&mut app, runbook_card::Msg::Run);
        assert!(wait_for(&app, first, "other-9"));
        assert!(stays_silent(&app, second, "other-9"));
        // A dangerous command for a live host asks again in the live host confirmation.
        {
            let pane = app.pane_mut(second).unwrap();
            pane.live = true;
            pane.host = Some("db-live-1".into());
        }
        let _ = app.update(panel_message(Msg::Ask(1)));
        card(&mut app, runbook_card::Msg::Run);
        assert!(app.w.pending_run.is_some(), "the live host guard holds it");
        assert_eq!(
            app.pane_by_id(second).unwrap().line.line(),
            "",
            "nothing reached the live pane"
        );
    }

    #[test]
    fn an_executed_step_is_noted_in_the_evidence_log() {
        let dir = TempDir::sub("runbook-evidence");
        let mut app = app_with(
            &dir,
            "log.md",
            "# Logged\n```\necho {{x}} ev-$((2*21))\n```\n",
        );
        app.recording_env = crate::recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        let id = app.focused().id;
        let _ = app.run_palette_command(Command::Action(crate::keymap::Action::ToggleEvidenceLog));
        assert!(app.focused().session.is_recording(), "{:?}", app.notices);
        let path = app.focused().recording.as_ref().unwrap().path.clone();
        let _ = app.run_action(crate::keymap::Action::ToggleRunbooks);
        let _ = app.update(panel_message(Msg::Open(0)));
        let _ = app.update(panel_message(Msg::Ask(0)));
        card(&mut app, runbook_card::Msg::Input(0, "secret-value".into()));
        card(&mut app, runbook_card::Msg::Run);
        assert!(wait_for(&app, id, "ev-42"));
        let _ = app.run_palette_command(Command::Action(crate::keymap::Action::ToggleEvidenceLog));
        let text = std::fs::read_to_string(&path).unwrap();
        let note = text
            .lines()
            .find(|line| line.contains(" ! runbook step 1 of 1 in \"Logged\""))
            .unwrap_or_else(|| panic!("{text}"));
        assert!(note.ends_with("echo {{x}} ev-$((2*21))"), "{note}");
        assert!(app.w.runbooks.note.is_none());
    }
}
