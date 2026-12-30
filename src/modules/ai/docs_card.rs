// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Documentation from command blocks": the blocks of a pane to tick, what is sent with
//! its size, then the AI's answer in an editor with its ways out (save as a runbook or as any
//! Markdown or Confluence file, copy, upload to BookStack or Confluence). The logic is `docs.rs`,
//! the application's side `docs_app.rs`, the Confluence upload's form `docs_confluence.rs`.
//!
//! The card goes through three stages: choosing the blocks, waiting for the answer (streamed,
//! cancellable), and the result. Questions (overwrite a file, upload a page, approve a wiki's
//! address) show inside the card above its buttons and need a click.
//!
//! The keys: Tab moves through the controls, Enter and Space press the focused one, Escape
//! takes back a question or the wiki setup, else closes the card (also from a field).
//! Presentation mode: every text goes through `present_view`, the editor draws what is masked
//! invisible.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::present_view::{text, text_input};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, responsive, row, scrollable, text_editor, Id};
use iced::{Element, Length, Task};

use super::chat_app::Event;
use super::confluence_upload as cu;
use super::docs::{self, Entry, Kind};
use super::docs_confluence::{self, Cf};
use super::upload::Target;
use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::tr;
use crate::menu::BlockRef;
use crate::overlay::{self, CardKind, Place};
use crate::plugin::secret::SecretText;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{cleantext, fonts};

/// Characters of a command shown in the list.
const COMMAND_CHARS: usize = 90;
/// Characters of what is sent shown in the preview (the size counts all of it).
const PREVIEW_CHARS: usize = 20_000;

#[derive(Clone, Debug)]
pub enum Msg {
    /// Open the card for the focused pane (`None`) or the pane of a block, with that block ticked.
    Open(Option<BlockRef>),
    Kind(Kind),
    Title(String),
    /// Tick or untick block number `index` of the list.
    Toggle(usize),
    /// Tick all blocks, or none.
    All(bool),
    /// Show what is sent, or hide it.
    ShowSent(bool),
    /// Send the ticked blocks to the AI provider.
    Generate,
    /// Stop the request under way.
    Cancel,
    /// An event of the card's request number `gen`.
    Ai {
        gen: u64,
        event: Event,
    },
    /// Back from the result to the choice of blocks.
    Back,
    Edit(text_editor::Action),
    Name(String),
    Path(String),
    SaveRunbook,
    SaveFile,
    Copy,
    Upload,
    /// Yes to the open question.
    Confirm,
    /// No to the open question.
    Dismiss,
    /// The setup of the wiki upload, or back from it.
    Setup(bool),
    SetupUrl(String),
    SetupBook(String),
    SetupTokenId(String),
    SetupSecret(SecretText),
    SetupSave,
    /// Remove the wiki target and its token.
    SetupRemove,
    /// The upload ended: the page's address, or why not.
    Uploaded(Result<String, String>),
    /// The keyring saved or removed the token (the error as a sentence).
    TokenSaved(Result<(), String>),
    /// The Confluence upload (`docs_confluence.rs`).
    Confluence(Cf),
    Close,
}

/// Where the card is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Choose,
    /// The answer so far.
    Waiting(String),
    Result,
}

/// A question the card asks before it acts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The file exists: write over it?
    Overwrite(PathBuf),
    /// Upload the page `title` to the wiki at `base`?
    Upload { base: String, title: String },
    /// Approve `url` as the wiki uploads go to?
    Approve(String),
    /// Upload the page `title` to the space `space` of the Confluence site at `base`?
    ConfluenceUpload {
        base: String,
        space: String,
        title: String,
    },
    /// Approve `url` as the Confluence site uploads go to?
    ConfluenceApprove(String),
}

/// The fields of the wiki setup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    pub url: String,
    pub book: String,
    pub token_id: String,
    pub secret: SecretText,
}

/// A note under the card: what happened, or what went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub error: bool,
}

/// The open card.
pub struct State {
    pub kind: Kind,
    pub title: String,
    pub entries: Vec<Entry>,
    pub show_sent: bool,
    pub stage: Stage,
    /// The answer, editable.
    pub editor: text_editor::Content,
    /// Why the answer is no runbook Patina reads (empty: it is, or it is a wiki article).
    pub problems: Vec<String>,
    /// The runbook's file name.
    pub name: String,
    /// The path of a Markdown file.
    pub path: String,
    pub ask: Option<Ask>,
    pub note: Option<Note>,
    /// The wiki uploads go to (`wiki.toml`).
    pub target: Option<Target>,
    pub setup: Option<Setup>,
    /// The Confluence site uploads go to (`confluence.toml`).
    pub confluence: Option<cu::Target>,
    pub confluence_setup: Option<docs_confluence::Setup>,
    /// An upload is under way.
    pub uploading: bool,
    /// The provider writing, for the waiting stage (`name/model`).
    pub provider: String,
    /// The number of the request under way; answers of older ones are dropped.
    pub gen: u64,
    pub cancel: Option<Arc<AtomicBool>>,
    pub focus: focus::Ring,
    /// The pane the blocks come from; its classification level is the data's.
    pub pane: Option<crate::session::PaneId>,
    /// The pane's level when the card opened and took its blocks (`None`: levels were off or
    /// the pane was unclassified); counted even when the pane is closed or on another host by
    /// then.
    pub level: Option<String>,
}

impl State {
    pub fn new(entries: Vec<Entry>, target: Option<Target>) -> Self {
        State {
            kind: Kind::Runbook,
            title: String::new(),
            entries,
            show_sent: false,
            stage: Stage::Choose,
            editor: text_editor::Content::new(),
            problems: Vec::new(),
            name: String::new(),
            path: String::new(),
            ask: None,
            note: None,
            target,
            setup: None,
            confluence: None,
            confluence_setup: None,
            uploading: false,
            provider: String::new(),
            gen: 0,
            cancel: None,
            focus: focus::Ring::starting_at(0),
            pane: None,
            level: None,
        }
    }

    /// The text of the answer as edited.
    pub fn text(&self) -> String {
        self.editor.text()
    }

    pub fn chosen(&self) -> usize {
        self.entries.iter().filter(|entry| entry.chosen).count()
    }

    /// What would be sent to the provider, as the user's message.
    pub fn sent_text(&self) -> String {
        docs::user_text(&self.title, &self.entries)
    }

    pub fn set_note(&mut self, text: impl Into<String>, error: bool) {
        self.note = Some(Note {
            text: text.into(),
            error,
        });
    }

    /// The answer `text` into the editor, checked as a runbook.
    pub fn set_result(&mut self, text: &str) {
        self.editor = text_editor::Content::with_text(text);
        self.stage = Stage::Result;
        self.recheck();
        if self.name.is_empty() {
            self.name = docs::name_for(&docs::title_of(text, &self.title), "runbook");
        }
    }

    /// The runbook check again (after an edit).
    pub fn recheck(&mut self) {
        self.problems = match self.kind {
            Kind::Runbook => docs::runbook_problems(&self.text()),
            Kind::Wiki => Vec::new(),
        };
    }

    /// Feeds a key: Escape takes back the question or the setup, else closes; Tab moves
    /// between the controls, Enter and Space press the focused one.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            let message = if self.ask.is_some() {
                Msg::Dismiss
            } else if self.setup.is_some() {
                Msg::Setup(false)
            } else if self.confluence_setup.is_some() {
                Msg::Confluence(Cf::Setup(false))
            } else {
                Msg::Close
            };
            return (Some(message), Task::none());
        }
        let slots = focus::slots(Scope::Docs);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Docs, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

/// The id of the editor of the answer.
pub fn editor_id() -> Id {
    Id::new("docs-editor")
}

fn button_for<'a>(label: &str, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button_large(),
    )
}

pub(super) fn small_button<'a>(
    label: &str,
    kind: ButtonKind,
    message: Option<Msg>,
) -> Element<'a, Msg> {
    focus::control(
        overlay::compact_action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

pub(super) fn field<'a>(
    placeholder: &str,
    value: &str,
    id: &'static str,
    on_input: impl Fn(String) -> Msg + 'a,
) -> Element<'a, Msg> {
    let input = text_input(placeholder, value)
        .id(Id::new(id))
        .on_input(on_input)
        .size(dim::font_ui())
        .padding(dim::scaled(8.0))
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button()));
    focus::control(input, Spec::text(Id::new(id)), dim::radius_button())
}

/// A row with a tick box (a block of the list, a kind).
fn tick<'a>(on: bool, label: Element<'a, Msg>, message: Msg) -> Element<'a, Msg> {
    let row = button(
        row![overlay::checkbox_mark(on), label]
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center),
    )
    .padding([dim::space_xs(), dim::space_s()])
    .width(Length::Fill)
    .on_press(message.clone())
    .style(overlay::row_style(false, dim::radius_button()));
    focus::control(row, Spec::press(Some(message)), dim::radius_button())
}

fn hint_note<'a>(note: &Note) -> Element<'a, Msg> {
    let t = theme::tokens();
    if note.error {
        overlay::hint_colored(note.text.clone(), t.copper_text)
    } else {
        overlay::hint(note.text.clone())
    }
}

/// One block of the list: its tick box, command, exit code and size.
fn block_row<'a>(index: usize, entry: &'a Entry) -> Element<'a, Msg> {
    let t = theme::tokens();
    // Masked whole before it is cut, so no part of a find shows at the cut.
    let command = if entry.command.is_empty() {
        crate::modules::ai::t("command-unknown").to_owned()
    } else {
        cleantext::one_line_max(&crate::present_view::shown(&entry.command), COMMAND_CHARS)
    };
    let exit = match entry.exit {
        Some(0) => overlay::chip("0", PillKind::Neutral),
        Some(code) => overlay::chip(code.to_string(), PillKind::Copper),
        None => overlay::chip("?", PillKind::Neutral),
    };
    let label = row![
        text(command)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill),
        exit,
        text(docs::size_text(entry.text().len()))
            .size(dim::font_small())
            .color(t.text_weak),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    tick(entry.chosen, label.into(), Msg::Toggle(index))
}

fn choose<'a>(state: &'a State, ready: Option<&'a str>, list_height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let kinds = row![
        tick(
            state.kind == Kind::Runbook,
            text(tr("Runbook")).size(dim::font_small()).into(),
            Msg::Kind(Kind::Runbook)
        ),
        tick(
            state.kind == Kind::Wiki,
            text(crate::modules::ai::t("wiki-article"))
                .size(dim::font_small())
                .into(),
            Msg::Kind(Kind::Wiki)
        ),
    ]
    .spacing(dim::space_s());
    let title = field(
        crate::modules::ai::t("title-optional"),
        &state.title,
        "docs-title",
        Msg::Title,
    );
    let mut list: Vec<Element<'a, Msg>> = Vec::new();
    if state.entries.is_empty() {
        list.push(overlay::hint(crate::modules::ai::t(
            "this-pane-has-no-finished-command-blocks-they",
        )));
    }
    for (index, entry) in state.entries.iter().enumerate() {
        list.push(block_row(index, entry));
    }
    let list = overlay::inset(
        scrollable(column(list).spacing(dim::space_xxs()))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style),
    )
    .padding(dim::space_s())
    .width(Length::Fill)
    .max_height(list_height);
    let sent = state.sent_text();
    let size = crate::modules::ai::ta(
        "chosen-of-count-sent-size",
        &[
            ("chosen", &state.chosen().to_string()),
            (
                "count",
                &crate::modules::ai::tn("count-blocks", state.entries.len()),
            ),
            ("size", &docs::size_text(sent.len())),
        ],
    );
    let all = state.chosen() < state.entries.len();
    let mut body = column![
        kinds,
        title,
        list,
        row![
            text(size).size(dim::font_small()).color(t.text_secondary),
            iced::widget::space::horizontal(),
            small_button(
                if all {
                    tr("Select all")
                } else {
                    crate::modules::ai::t("select-none")
                },
                ButtonKind::Ghost,
                Some(Msg::All(all))
            ),
            small_button(
                if state.show_sent {
                    crate::modules::ai::t("hide-what-is-sent")
                } else {
                    crate::modules::ai::t("show-what-is-sent")
                },
                ButtonKind::Ghost,
                Some(Msg::ShowSent(!state.show_sent))
            ),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center),
    ]
    .spacing(dim::space_m());
    if state.show_sent {
        let shown: String = sent.chars().take(PREVIEW_CHARS).collect();
        body = body.push(
            overlay::inset(
                scrollable(
                    text(shown)
                        .size(dim::font_small())
                        .font(fonts::TERMINAL_FONT),
                )
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style),
            )
            .padding(dim::space_s())
            .width(Length::Fill)
            .max_height(list_height),
        );
        body = body.push(overlay::hint(crate::modules::ai::t(
            "besides-this-only-the-instructions-for-the-ai",
        )));
    }
    if let Some(why) = ready {
        body = body.push(overlay::hint_colored(why, t.copper_text));
    }
    body.into()
}

fn waiting<'a>(state: &'a State, so_far: &'a str, list_height: f32) -> Element<'a, Msg> {
    let label = if state.provider.is_empty() {
        crate::modules::ai::t("writing").to_owned()
    } else {
        crate::modules::ai::ta("provider-is-writing", &[("provider", &state.provider)])
    };
    column![
        overlay::hint(label),
        overlay::inset(
            scrollable(
                text(so_far.to_owned())
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
            )
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
        )
        .padding(dim::space_s())
        .width(Length::Fill)
        .height(Length::Fixed(list_height)),
    ]
    .spacing(dim::space_m())
    .into()
}

fn setup_form(setup: &Setup) -> Element<'_, Msg> {
    let secret = text_input(
        crate::modules::ai::t("token-secret-empty-keep-the-saved-one"),
        setup.secret.as_str(),
    )
    .id(Id::new("docs-setup-secret"))
    .secure(true)
    .on_input(|text| Msg::SetupSecret(SecretText::new(text)))
    .size(dim::font_ui())
    .padding(dim::scaled(8.0))
    .width(Length::Fill)
    .style(overlay::input_style(dim::radius_button()));
    let secret = focus::control(
        secret,
        Spec::text(Id::new("docs-setup-secret")),
        dim::radius_button(),
    );
    column![
        overlay::section_label(crate::modules::ai::t("wiki-upload-bookstack")),
        overlay::hint(crate::modules::ai::t(
            "pages-go-to-a-book-of-a-bookstack-wiki"
        )),
        field(
            crate::modules::ai::t("address-e-g-https-wiki-example-org"),
            &setup.url,
            "docs-setup-url",
            Msg::SetupUrl
        ),
        field(
            crate::modules::ai::t("book-id"),
            &setup.book,
            "docs-setup-book",
            Msg::SetupBook
        ),
        row![
            field(
                crate::modules::ai::t("token-id-empty-keep-the-saved-one"),
                &setup.token_id,
                "docs-setup-token",
                Msg::SetupTokenId
            ),
            secret,
        ]
        .spacing(dim::space_s()),
        row![
            small_button(
                crate::modules::ai::t("remove-wiki-upload"),
                ButtonKind::Ghost,
                Some(Msg::SetupRemove)
            ),
            iced::widget::space::horizontal(),
            small_button(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Setup(false))),
            small_button(tr("Save"), ButtonKind::Primary, Some(Msg::SetupSave)),
        ]
        .spacing(dim::space_s()),
    ]
    .spacing(dim::space_s())
    .into()
}

fn result<'a>(state: &'a State, list_height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let editor = text_editor(&state.editor)
        .id(editor_id())
        .on_action(Msg::Edit)
        .height(Length::Fixed(list_height))
        .size(dim::font_small())
        .font(fonts::TERMINAL_FONT)
        .padding(dim::space_m())
        .style(overlay::editor_style(dim::radius_button()))
        .highlight_with::<crate::present_view::Hide>(
            crate::present_view::generation(),
            crate::present_view::hide_format,
        );
    let editor = focus::control(editor, Spec::text(editor_id()), dim::radius_button());
    let mut body = column![editor].spacing(dim::space_m());
    if state.kind == Kind::Runbook {
        if state.problems.is_empty() {
            body = body.push(overlay::hint(crate::modules::ai::ta(
                "patina-reads-this-as-a-runbook-with-steps",
                &[("steps", &docs::steps_text(&state.text()))],
            )));
        } else {
            for problem in &state.problems {
                body = body.push(overlay::hint_colored(problem.clone(), t.copper_text));
            }
        }
        let runbook_ok = state.problems.is_empty();
        body = body.push(
            row![
                field(
                    crate::modules::ai::t("runbook-name"),
                    &state.name,
                    "docs-name",
                    Msg::Name
                ),
                small_button(
                    crate::modules::ai::t("save-as-runbook"),
                    ButtonKind::Secondary,
                    runbook_ok.then_some(Msg::SaveRunbook)
                ),
            ]
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center),
        );
    }
    body = body.push(
        row![
            field(
                crate::modules::ai::t("path-of-a-file-md-for-markdown-xhtml-for"),
                &state.path,
                "docs-path",
                Msg::Path
            ),
            small_button(
                crate::modules::ai::t("save-as-file"),
                ButtonKind::Secondary,
                Some(Msg::SaveFile)
            ),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center),
    );
    match (&state.setup, &state.confluence_setup) {
        (Some(setup), _) => body = body.push(setup_form(setup)),
        (None, Some(setup)) => body = body.push(docs_confluence::form(setup)),
        (None, None) => {
            let mut wiki = row![]
                .spacing(dim::space_s())
                .align_y(iced::Alignment::Center);
            if state.target.is_some() {
                wiki = wiki.push(small_button(
                    crate::modules::ai::t("upload-to-wiki"),
                    ButtonKind::Secondary,
                    (!state.uploading).then_some(Msg::Upload),
                ));
            }
            wiki = wiki.push(small_button(
                if state.target.is_some() {
                    crate::modules::ai::t("wiki-settings")
                } else {
                    crate::modules::ai::t("set-up-wiki-upload")
                },
                ButtonKind::Ghost,
                Some(Msg::Setup(true)),
            ));
            if state.confluence.is_some() {
                wiki = wiki.push(small_button(
                    crate::modules::ai::t("upload-to-confluence"),
                    ButtonKind::Secondary,
                    (!state.uploading).then_some(Msg::Confluence(Cf::Upload)),
                ));
            }
            wiki = wiki.push(small_button(
                if state.confluence.is_some() {
                    crate::modules::ai::t("confluence-settings")
                } else {
                    crate::modules::ai::t("set-up-confluence-upload")
                },
                ButtonKind::Ghost,
                Some(Msg::Confluence(Cf::Setup(true))),
            ));
            if state.uploading {
                wiki = wiki.push(overlay::hint(crate::modules::ai::t("uploading")));
            }
            body = body.push(wiki);
        }
    }
    body.into()
}

/// The question above the buttons.
fn question(ask: &Ask) -> Element<'_, Msg> {
    let (question, confirm) = match ask {
        Ask::Overwrite(path) => (
            crate::modules::ai::ta(
                "path-exists-write-over-it",
                &[("path", &path.display().to_string())],
            ),
            crate::modules::ai::t("overwrite"),
        ),
        Ask::Upload { base, title } => (
            crate::modules::ai::ta(
                "upload-the-page-title-to-the-wiki-at-url",
                &[("title", title), ("url", base)],
            ),
            tr("Upload"),
        ),
        Ask::Approve(url) => (
            crate::modules::ai::ta("approve-url-as-the-wiki-for-uploads-only", &[("url", url)]),
            crate::modules::ai::t("approve-and-save"),
        ),
        Ask::ConfluenceUpload { base, space, title } => (
            crate::modules::ai::ta(
                "upload-the-page-title-to-the-space-space-of",
                &[("title", title), ("space", space), ("url", base)],
            ),
            tr("Upload"),
        ),
        Ask::ConfluenceApprove(url) => (
            crate::modules::ai::ta("approve-url-as-the-confluence-site-for", &[("url", url)]),
            crate::modules::ai::t("approve-and-save"),
        ),
    };
    container(
        column![
            text(question).size(dim::font_ui()),
            row![
                iced::widget::space::horizontal(),
                small_button(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Dismiss)),
                small_button(confirm, ButtonKind::Primary, Some(Msg::Confirm)),
            ]
            .spacing(dim::space_s()),
        ]
        .spacing(dim::space_s()),
    )
    .padding(dim::space_m())
    .width(Length::Fill)
    .style(overlay::inset_style(dim::radius_button()))
    .into()
}

fn panel<'a>(
    state: &'a State,
    ready: Option<&'a str>,
    width: f32,
    list_height: f32,
    anim: f32,
) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::Docs, state.focus.shown(), || {
        let head = row![
            overlay::title_sized(
                crate::modules::ai::t("documentation-from-command-blocks"),
                dim::font_title()
            ),
            overlay::pill(
                match state.kind {
                    Kind::Runbook => tr("Runbook"),
                    Kind::Wiki => crate::modules::ai::t("wiki-article"),
                },
                PillKind::Neutral
            ),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let body = match &state.stage {
            Stage::Choose => choose(state, ready, list_height),
            Stage::Waiting(so_far) => waiting(state, so_far, list_height),
            Stage::Result => result(state, list_height),
        };
        let mut all = column![head, body].spacing(dim::space_m());
        if let Some(note) = &state.note {
            all = all.push(hint_note(note));
        }
        if let Some(ask) = &state.ask {
            all = all.push(question(ask));
        }
        let mut buttons = row![overlay::key_hint("Esc", tr("close"))]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center)
            .push(iced::widget::space::horizontal());
        match &state.stage {
            Stage::Choose => {
                buttons = buttons
                    .push(button_for(
                        tr("Close"),
                        ButtonKind::Secondary,
                        Some(Msg::Close),
                    ))
                    .push(button_for(
                        crate::modules::ai::t("write-with-ai"),
                        ButtonKind::Primary,
                        (ready.is_none() && state.chosen() > 0).then_some(Msg::Generate),
                    ));
            }
            Stage::Waiting(_) => {
                buttons = buttons.push(button_for(
                    tr("Cancel"),
                    ButtonKind::Secondary,
                    Some(Msg::Cancel),
                ));
            }
            Stage::Result => {
                buttons = buttons
                    .push(button_for(tr("Back"), ButtonKind::Ghost, Some(Msg::Back)))
                    .push(button_for(
                        tr("Copy"),
                        ButtonKind::Secondary,
                        Some(Msg::Copy),
                    ))
                    .push(button_for(
                        tr("Close"),
                        ButtonKind::Primary,
                        Some(Msg::Close),
                    ));
            }
        }
        column![all, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window; `ready`: why nothing can be written now, if so.
pub fn view<'a>(state: &'a State, ready: Option<&'a str>, anim: f32) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = dim::scaled(900.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height =
            ((window.height - dim::scaled(2.0 * 40.0 + 360.0)) * 0.6).max(dim::scaled(120.0));
        overlay::modal(
            panel(state, ready, width, list_height, anim),
            Place::Center,
            // A click beside the card never throws away an answer.
            None,
            anim,
        )
    })
    .into()
}
