// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Case file" (Ctrl+Shift+Alt+C, the palette): the case files of the folder, a new
//! case (ID and title), and the open case with its timeline, the check of its chain, its head
//! hash (to copy, and to compare with one noted earlier), a note field and the export (Markdown
//! or JSON, redacted as ticked). The work runs in the background (see `case_app.rs`); this is
//! the card's state and view.

use crate::present_view::{text, text_input};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, Id};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::modules::case::evidence::format;
use crate::modules::case::evidence::redact::Category;
use crate::modules::case::file::export::{self, Format};
use crate::modules::case::file::store::Summary;
use crate::modules::case::file::{Case, Entry, HeadMatch, Kind};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Timeline rows shown (the newest; the export has them all).
pub const MAX_ROWS: usize = 300;

/// The case the application works on (one for all windows).
#[derive(Clone, Debug)]
pub struct Open {
    pub path: PathBuf,
    pub case: Arc<Case>,
}

/// Where entry `seq` is in the timeline the card shows (0 at the top, 1 at the bottom).
pub fn entry_offset(case: &Case, seq: u64) -> Option<f32> {
    let skip = case.entries.len().saturating_sub(MAX_ROWS);
    let shown = &case.entries[skip..];
    let at = shown.iter().position(|entry| entry.seq == seq)?;
    Some(if shown.len() > 1 {
        at as f32 / (shown.len() - 1) as f32
    } else {
        0.0
    })
}

/// The palette's case entries (see `case_app.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    New,
    Open,
    AddPane,
    AddNote,
    AddBookmarks,
    Check,
    Export,
}

/// What the card shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The case files of the folder.
    #[default]
    List,
    /// The fields of a new case.
    New,
    /// The open case.
    Case,
}

/// What the user does on the card.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Close,
    /// To the list of case files (and read it again).
    List,
    /// To the fields of a new case.
    New,
    Id(String),
    Title(String),
    Create,
    /// Open this case file.
    Open(PathBuf),
    /// Back to the open case.
    Show,
    Note(String),
    AddNote,
    /// Read the file again and check its chain.
    Check,
    Redact(Category, bool),
    Export(Format),
    /// Stop working on the case (the file stays).
    CloseCase,
    /// Copy the whole head hash.
    CopyHead,
    /// The field of a noted head hash changed.
    Noted(String),
    /// Read the file again and compare its head with the noted one.
    Compare,
}

/// The case files as far as they are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Listing {
    #[default]
    Loading,
    Ready(Arc<Vec<Summary>>),
    Failed(String),
}

#[derive(Debug)]
pub struct State {
    pub mode: Mode,
    pub listing: Listing,
    pub id: String,
    pub title: String,
    pub note: String,
    pub redact: BTreeSet<Category>,
    /// The folder, as shown.
    pub folder: String,
    /// Something to say on the card (a refusal, a missing case).
    pub notice: Option<String>,
    /// A head hash noted earlier, as typed or pasted.
    pub noted: String,
    /// The noted head waiting for the file to be read again.
    pub comparing: Option<crate::modules::case::file::Noted>,
    /// The result of the last comparison.
    pub compared: Option<String>,
    pub scroll_id: Id,
    pub focus: focus::Ring,
    /// The entry (its `seq`) a search result opened the card at: marked and scrolled to.
    pub focus_entry: Option<u64>,
    /// The case file being opened (read and checked in the background).
    pub opening: Option<PathBuf>,
}

pub fn id_field() -> Id {
    Id::new("case-id")
}

pub fn title_field() -> Id {
    Id::new("case-title")
}

pub fn note_field() -> Id {
    Id::new("case-note")
}

pub fn noted_field() -> Id {
    Id::new("case-noted")
}

impl State {
    pub fn new(mode: Mode, folder: String, redact: &[Category]) -> Self {
        Self {
            mode,
            listing: Listing::Loading,
            id: String::new(),
            title: String::new(),
            note: String::new(),
            redact: redact.iter().copied().collect(),
            folder,
            notice: None,
            noted: String::new(),
            comparing: None,
            compared: None,
            scroll_id: Id::unique(),
            focus: focus::Ring::default(),
            focus_entry: None,
            opening: None,
        }
    }

    /// Escape goes back from the new case to the list, else closes the card; Tab moves between
    /// the controls, Enter and Space press the focused one.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            let message = if self.mode == Mode::New {
                Msg::List
            } else {
                Msg::Close
            };
            return (Some(message), Task::none());
        }
        let slots = focus::slots(Scope::Case);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Case, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

/// A compact button of a card in the keyboard focus (also the evidence logs card's).
pub(crate) fn button<'a, M: Clone + 'static>(
    label: &str,
    kind: ButtonKind,
    message: Option<M>,
) -> Element<'a, M> {
    focus::control(
        overlay::compact_action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

fn big_button<'a>(label: &str, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button_large(),
    )
}

fn field<'a>(
    placeholder: &str,
    value: &str,
    id: Id,
    on: fn(String) -> Msg,
    submit: Msg,
) -> Element<'a, Msg> {
    let input = text_input(placeholder, value)
        .id(id.clone())
        .on_input(on)
        .on_submit(submit)
        .size(dim::font_ui())
        .padding(dim::scaled(8.0))
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button()));
    focus::control(input, Spec::text(id), dim::radius_button())
}

/// `2026-12-25 10:00:01 UTC`.
pub fn utc_text(ms: format::Millis) -> String {
    let stamp = format::stamp(ms);
    format!("{} {} UTC", &stamp[..10], &stamp[11..19])
}

/// "Case INC-42: Disk full".
pub fn case_title(case: &Case) -> String {
    let id = crate::cleantext::one_line(case.id());
    let title = crate::cleantext::one_line(case.title());
    format!("{}: {title}", fill(tr("Case {id}"), &[("id", &id)]))
}

/// What the comparison of a noted head with the case file found.
pub fn compare_text(case: &Case, found: HeadMatch) -> String {
    let count = case.entries.len();
    match found {
        HeadMatch::Same => count_text(
            count,
            "Matches: the case file is unchanged since the noted head (1 entry).",
            "Matches: the case file is unchanged since the noted head ({count} entries).",
        ),
        HeadMatch::Grown { at } => count_text(
            at,
            "The noted entry is unchanged; the file has more entries since.",
            "The noted {count} entries are unchanged; the file has more entries since.",
        ),
        HeadMatch::Differs { noted: Some(noted) } if noted > count => fill(
            tr("Does not match: {noted} entries were noted, the file has only {count}."),
            &[("noted", &noted.to_string()), ("count", &count.to_string())],
        ),
        HeadMatch::Differs { noted: Some(noted) } => fill(
            tr("Does not match: entry {entry} or one before it is not what was noted."),
            &[("entry", &noted.to_string())],
        ),
        HeadMatch::Differs { noted: None } => {
            tr("Does not match: the noted hash is no entry of this case file.").to_owned()
        }
    }
}

/// What a timeline row says after its kind: the pane or host, and the title or text.
pub fn entry_summary(entry: &Entry) -> String {
    let mut parts = Vec::new();
    let place = if entry.host.is_empty() {
        &entry.pane
    } else {
        &entry.host
    };
    if !place.is_empty() && entry.kind != Kind::Open {
        parts.push(place.clone());
    }
    let what = if entry.kind == Kind::Block || entry.text.is_empty() {
        &entry.title
    } else {
        &entry.text
    };
    if !what.is_empty() {
        parts.push(crate::cleantext::one_line_max(what, 120));
    }
    if let Some(code) = entry.exit.filter(|code| *code != 0) {
        parts.push(fill(tr("exit code {code}"), &[("code", &code.to_string())]));
    }
    parts.join(" · ")
}

fn entry_row<'a>(entry: &Entry, marked: bool) -> Element<'a, Msg> {
    let t = theme::tokens();
    row![
        text(format!("{}", entry.seq))
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(if marked { t.copper_text } else { t.text_weak })
            .width(Length::Fixed(dim::scaled(36.0))),
        text(utc_text(entry.at))
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(t.text_weak),
        text(tr(entry.kind.label()).to_owned())
            .size(dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .color(t.text),
        text(entry_summary(entry))
            .size(dim::font_small())
            .color(t.text_tertiary)
            .wrapping(text::Wrapping::WordOrGlyph)
            .width(Length::Fill),
    ]
    .spacing(dim::space_m())
    .into()
}

fn scrolled<'a>(content: Element<'a, Msg>, state: &State, height: f32) -> Element<'a, Msg> {
    let list = scrollable(
        container(content)
            .padding(iced::Padding {
                right: dim::space_xl(),
                ..iced::Padding::ZERO
            })
            .width(Length::Fill),
    )
    .direction(theme::scroll_vertical())
    .id(state.scroll_id.clone());
    container(list).max_height(height).into()
}

fn footer<'a>(buttons: Vec<Element<'a, Msg>>, escape: &str) -> Element<'a, Msg> {
    let mut line = row![
        overlay::key_hint("Esc", escape),
        iced::widget::space::horizontal()
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    for button in buttons {
        line = line.push(button);
    }
    line.into()
}

fn case_row<'a>(summary: &Summary, open: Option<&Open>) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut head = row![text(format!(
        "{} – {}",
        crate::cleantext::one_line(&summary.id),
        crate::cleantext::one_line(&summary.title)
    ))
    .size(dim::font_ui())
    .font(fonts::UI_SEMIBOLD)
    .color(t.text)]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    if open.is_some_and(|open| open.path == summary.path) {
        head = head.push(overlay::tag(tr("Open"), PillKind::Verdigris));
    }
    let body = column![
        head,
        text(fill(
            tr("Opened {time}"),
            &[("time", &utc_text(summary.opened))]
        ))
        .size(dim::font_small())
        .color(t.text_weak),
    ]
    .spacing(dim::space_xs())
    .width(Length::Fill);
    overlay::inset(
        row![
            body,
            button(
                tr("Open"),
                ButtonKind::Secondary,
                Some(Msg::Open(summary.path.clone()))
            )
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center),
    )
    .padding([dim::space_m(), dim::space_l()])
    .width(Length::Fill)
    .into()
}

fn list_view<'a>(state: &'a State, open: Option<&'a Open>, height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let list: Element<'a, Msg> = match &state.listing {
        Listing::Loading => overlay::hint(tr("Searching…")),
        Listing::Failed(reason) => overlay::hint_colored(reason.clone(), t.copper_text),
        Listing::Ready(cases) if cases.is_empty() => overlay::hint(tr("No case files yet.")),
        Listing::Ready(cases) => scrolled(
            column(cases.iter().map(|summary| case_row(summary, open)))
                .spacing(dim::space_s())
                .into(),
            state,
            height,
        ),
    };
    let mut status = vec![fill(tr("Folder: {folder}"), &[("folder", &state.folder)])];
    if let Listing::Ready(cases) = &state.listing {
        status.push(count_text(cases.len(), "1 case", "{count} cases"));
    }
    let mut content = column![
        overlay::title_sized(tr("Case files"), dim::font_title()),
        list,
        overlay::hint(status.join(" · ")),
    ]
    .spacing(dim::scaled(16.0));
    if let Some(notice) = &state.notice {
        content = content.push(overlay::hint_colored(notice.clone(), t.copper_text));
    }
    let mut buttons = Vec::new();
    if open.is_some() {
        buttons.push(big_button(
            tr("Back to the case"),
            ButtonKind::Secondary,
            Some(Msg::Show),
        ));
    }
    buttons.push(big_button(
        tr("New case…"),
        ButtonKind::Secondary,
        Some(Msg::New),
    ));
    buttons.push(big_button(
        tr("Close"),
        ButtonKind::Primary,
        Some(Msg::Close),
    ));
    content.push(footer(buttons, tr("close"))).into()
}

fn new_view(state: &State) -> Element<'_, Msg> {
    let t = theme::tokens();
    let can_create = crate::modules::case::file::clean_id(&state.id).is_some()
        && crate::modules::case::file::clean_title(&state.title).is_some();
    let create = can_create.then_some(Msg::Create);
    let mut content = column![
        overlay::title_sized(tr("New case"), dim::font_title()),
        overlay::hint(tr(
            "Commands, notes and bookmarks you add are kept with UTC times in a file that is only ever appended to; a hash chain shows any later change."
        )),
        field(tr("Case ID"), &state.id, id_field(), Msg::Id, Msg::Create),
        field(tr("Title"), &state.title, title_field(), Msg::Title, Msg::Create),
    ]
    .spacing(dim::scaled(16.0));
    if let Some(notice) = &state.notice {
        content = content.push(overlay::hint_colored(notice.clone(), t.copper_text));
    }
    content
        .push(footer(
            vec![
                big_button(tr("Back"), ButtonKind::Secondary, Some(Msg::List)),
                big_button(tr("Create"), ButtonKind::Primary, create),
            ],
            tr("back"),
        ))
        .into()
}

/// A switch of a card in the keyboard focus (also the evidence logs card's).
pub(crate) fn switch<'a, M: Clone + 'static>(
    on: bool,
    label: String,
    message: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    let press = message(!on);
    focus::control(
        overlay::switch(on, label, message),
        Spec::press(Some(press)),
        dim::scaled(10.0),
    )
}

fn case_view<'a>(state: &'a State, open: &'a Open, height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let case = &open.case;
    let (tag, kind) = if case.intact() {
        (tr("Unchanged"), PillKind::Success)
    } else {
        (tr("Changed"), PillKind::Copper)
    };
    let header = row![
        overlay::title_sized(case_title(case), dim::font_title()),
        overlay::tag(tag, kind),
        iced::widget::space::horizontal(),
        button(tr("Close case"), ButtonKind::Ghost, Some(Msg::CloseCase)),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let check_color = if case.intact() {
        t.text_weak
    } else {
        t.copper_text
    };
    let head = case.head();
    let head_line = row![
        overlay::hint(format!(
            "{} · {}",
            fill(
                tr("Head hash: {hash}"),
                &[("hash", &format!("{}…", &head[..16]))]
            ),
            count_text(case.entries.len(), "1 entry", "{count} entries")
        )),
        iced::widget::space::horizontal(),
        button(tr("Copy head hash"), ButtonKind::Ghost, Some(Msg::CopyHead)),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    let compare = row![
        field(
            tr("Noted head hash (and entry count)"),
            &state.noted,
            noted_field(),
            Msg::Noted,
            Msg::Compare
        ),
        button(
            tr("Compare"),
            ButtonKind::Secondary,
            state.comparing.is_none().then_some(Msg::Compare)
        ),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    let mut check = column![
        overlay::hint_colored(export::check_text(case), check_color),
        head_line,
        compare,
    ]
    .spacing(dim::space_xs());
    if let Some(compared) = &state.compared {
        check = check.push(overlay::hint(compared.clone()));
    }
    let skip = case.entries.len().saturating_sub(MAX_ROWS);
    let rows = column(
        case.entries
            .iter()
            .skip(skip)
            .map(|entry| entry_row(entry, state.focus_entry == Some(entry.seq))),
    )
    .spacing(dim::space_xs());
    let timeline = scrolled(rows.into(), state, height);
    let add = case.intact().then_some(Msg::AddNote);
    let note = row![
        field(
            tr("Note"),
            &state.note,
            note_field(),
            Msg::Note,
            Msg::AddNote
        ),
        button(tr("Add note"), ButtonKind::Secondary, add),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    let mut redact = row![text(tr("Redact in the export:"))
        .size(dim::font_small())
        .color(t.text_weak)]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    for category in Category::ALL {
        redact = redact.push(switch(
            state.redact.contains(&category),
            tr(category.label()).to_owned(),
            move |on| Msg::Redact(category, on),
        ));
    }
    let mut content = column![header, check, timeline, note, redact].spacing(dim::scaled(14.0));
    if let Some(notice) = &state.notice {
        content = content.push(overlay::hint_colored(notice.clone(), t.copper_text));
    }
    content
        .push(footer(
            vec![
                big_button(tr("Case files…"), ButtonKind::Ghost, Some(Msg::List)),
                big_button(
                    tr("Check case file"),
                    ButtonKind::Secondary,
                    Some(Msg::Check),
                ),
                big_button(
                    tr("Export Markdown"),
                    ButtonKind::Secondary,
                    Some(Msg::Export(Format::Markdown)),
                ),
                big_button(
                    tr("Export JSON"),
                    ButtonKind::Secondary,
                    Some(Msg::Export(Format::Json)),
                ),
                big_button(tr("Close"), ButtonKind::Primary, Some(Msg::Close)),
            ],
            tr("close"),
        ))
        .into()
}

fn panel<'a>(
    state: &'a State,
    open: Option<&'a Open>,
    width: f32,
    height: f32,
    anim: f32,
) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::Case, state.focus.shown(), || {
        match (state.mode, open) {
            (Mode::New, _) => new_view(state),
            (Mode::Case, Some(open)) => case_view(state, open, height),
            _ => list_view(state, open, height),
        }
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// Builds the card once, so the controls register for the keyboard focus (tests).
#[cfg(test)]
pub fn rebuild(state: &State, open: Option<&Open>) {
    let _ = panel(state, open, 760.0, 600.0, 1.0);
}

/// The modal card over the whole window.
pub fn view<'a>(state: &'a State, open: Option<&'a Open>, anim: f32) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = dim::scaled(860.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let height = (window.height - dim::scaled(2.0 * 40.0 + 330.0)).max(dim::scaled(80.0));
        overlay::modal(
            panel(state, open, width, height, anim),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::case::file::tests::sample;

    #[test]
    fn rows_name_the_place_and_what_happened() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let case = crate::modules::case::file::read(&sample());
        assert_eq!(case_title(&case), "Case INC-42: Disk full on web1");
        assert_eq!(entry_summary(&case.entries[0]), "Disk full on web1");
        assert_eq!(
            entry_summary(&case.entries[2]),
            "web1.example.org · df -h · exit code 1"
        );
        assert_eq!(
            entry_summary(&case.entries[3]),
            "web1.example.org · Löschen von /var/log/old geprüft"
        );
        assert_eq!(
            utc_text(crate::modules::case::file::tests::T0),
            "2026-12-25 10:00:00 UTC"
        );
    }

    #[test]
    fn escape_goes_back_from_a_new_case_and_closes_otherwise() {
        let mut state = State::new(Mode::New, String::new(), &[]);
        let escape = Key::Named(Named::Escape);
        assert_eq!(state.key(&escape, Modifiers::empty()).0, Some(Msg::List));
        state.mode = Mode::Case;
        assert_eq!(state.key(&escape, Modifiers::empty()).0, Some(Msg::Close));
    }
}
