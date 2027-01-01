// SPDX-License-Identifier: GPL-3.0-or-later
//! The input editor in the app (see `editor/` for its rules): the field of each pane, the bar
//! it sits in below the terminal, and the glue to the one path input takes.
//!
//! Every pane can have its own editor (`Pane::editor`; Ctrl+Shift+J, the context menu, the
//! palette; new panes follow `[editor] enabled`). Its state is not saved in the session.
//!
//! What it sends goes through `App::send_input`'s checks with the origin
//! [`Origin::Editor`]: the broadcast targets of typing in its pane, the live host guard
//! (checked with the editor's own text), held input, and the question before a text with line
//! breaks goes to several panes. `App::deliver` writes `editor::submit_bytes` to each target
//! (the text as a paste, then Enter). Nothing runs before Enter.
//!
//! While the gate is not `Active` (no recognised prompt, a password prompt, a full-screen
//! program, the shell's own line has text, Esc) the field is shown without its action: iced
//! then gives it no key at all, and every key reaches the program as without the editor.
//!
//! What went out is kept in the input history (`editor::history`) under the host the pane is
//! guessed to be on (worked out when the gate turns `Active`), for ↑/↓, the grey suggestion
//! after the cursor and the list Ctrl+R opens (`editor::suggest`, with the snippets that fit
//! the pane). Suggestions only fill the field; nothing runs before Enter.

use crate::present_view::{span, text};
use std::sync::Arc;

use iced::keyboard::key::{Named, NativeCode, Physical};
use iced::keyboard::{Key, Modifiers};
use iced::widget::text::Span;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_editor::{Binding, Content, KeyPress, Status};
use iced::widget::{button, column, container, rich_text, row, scrollable, text_editor};
use iced::{Background, Border, Color, Element, Length, Task};

use crate::config::{EditorSettings, HistoryMode};
use crate::editor::history::{self, History};
use crate::editor::keys::{self, Command, EditKey, Motion, Outcome};
use crate::editor::suggest::{self, Candidate, SnippetCandidate, Source};
use crate::editor::{self, highlight, lex, Gate, PromptKey};
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::keymap::Keymap;
use crate::modules::broadcast::history as broadcast_history;
use crate::modules::broadcast::ring::{self as broadcast, Origin};
use crate::session::PaneId;
use crate::theme::{self, dim};
use crate::view::CellMetrics;
use crate::{clock, focus, overlay, settings_editor, App, Message, Pane, Win};

/// The editor of one pane.
pub(crate) struct PaneEditor {
    /// The field's id (keyboard focus).
    pub(crate) id: iced::widget::Id,
    pub(crate) content: Content,
    /// Whether the field takes the keys now (see `editor::gate`).
    pub(crate) gate: Gate,
    /// Esc switched to normal input at this prompt (see `editor::escape_over`).
    pub(crate) escaped: Option<PromptKey>,
    /// The recognised prompt that waited at the last look.
    pub(crate) prompt: Option<PromptKey>,
    /// The input history's key of the host the pane is on (`""`: this computer; `None`: a
    /// host name that cannot be a key), worked out when the gate turned `Active`.
    pub(crate) history_key: Option<String>,
    /// ↑/↓ shows the history entry at this index; the text typed before (the draft).
    pub(crate) browse: Option<(usize, String)>,
    /// The grey rest of a suggestion after the cursor.
    pub(crate) ghost: Option<String>,
    /// The list of suggestions (Ctrl+R).
    pub(crate) list: Option<List>,
    /// The snippets that fit the pane (worked out with the history key).
    pub(crate) snippets: Vec<SnippetCandidate>,
    /// The id of the list's scroll area (keeps the selected entry in view).
    list_id: iced::widget::Id,
    /// Sending the text would ask first on a live host (a hint; the check runs at Enter).
    pub(crate) live: Option<LiveHint>,
}

/// What the live host confirmation would ask about the text in the field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LiveHint {
    /// The rule of `confirm_commands` the text matches.
    pub(crate) rule: String,
    /// The live hosts that would run it.
    pub(crate) hosts: Vec<String>,
}

/// The open list of suggestions.
pub(crate) struct List {
    /// The text the items were found for.
    pub(crate) query: String,
    pub(crate) items: Vec<Candidate>,
    pub(crate) selected: usize,
}

impl PaneEditor {
    pub(crate) fn new() -> Self {
        Self {
            id: iced::widget::Id::unique(),
            content: Content::new(),
            gate: Gate::NoPrompt,
            escaped: None,
            prompt: None,
            history_key: None,
            browse: None,
            ghost: None,
            list: None,
            snippets: Vec::new(),
            list_id: iced::widget::Id::unique(),
            live: None,
        }
    }

    /// An editor for a new pane, if the setting says new panes have one.
    pub(crate) fn for_new_pane(enabled: bool) -> Option<Self> {
        enabled.then(Self::new)
    }

    /// The field's text.
    pub(crate) fn text(&self) -> String {
        self.content.text()
    }

    fn clear(&mut self) {
        self.set_text("");
    }

    /// Puts `text` into the field, the cursor at its end; ↑/↓, the suggestion and the list
    /// start afresh.
    fn set_text(&mut self, text: &str) {
        self.live = None;
        self.content = Content::with_text(text);
        self.content
            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        self.browse = None;
        self.ghost = None;
        self.list = None;
    }

    /// What the key mapping needs to know about the field.
    fn ctx(&self) -> keys::Ctx {
        let cursor = self.content.cursor();
        let lines = self.content.line_count().max(1);
        let last = lines - 1;
        let last_len = self.content.line(last).map_or(0, |line| line.text.len());
        keys::Ctx {
            list_open: self.list.is_some(),
            ghost: self.ghost.is_some(),
            empty: self.content.is_empty() || self.text().is_empty(),
            single_line: lines == 1,
            at_end: cursor.position.line == last && cursor.position.column >= last_len,
            first_line: cursor.position.line == 0,
            last_line: cursor.position.line >= last,
            has_selection: cursor
                .selection
                .is_some_and(|selection| selection != cursor.position),
        }
    }

    /// The lines of text the field shows (at least one, at most `editor::MAX_VISIBLE_LINES`).
    fn visible_lines(&self) -> usize {
        self.content
            .line_count()
            .clamp(1, editor::MAX_VISIBLE_LINES)
    }
}

/// Messages of an editor's field.
#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// The field did something (typing, a click, a paste).
    Action(text_editor::Action),
    /// A key of the editor's own (see `editor::keys::Command`).
    Key(Command),
    /// A click on an entry of the list of suggestions.
    ListClick(usize),
    /// The paste key in the field: the clipboard comes as a paste (cleaned like every paste).
    PasteKey,
    /// The copy or cut key in the field: the app writes the clipboard (masked while
    /// presentation mode is on), not the field.
    CopyKey { cut: bool },
}

/// The text field's padding: small above and below, and left and right the room the
/// terminal leaves between the pane's border and its text.
fn pad() -> iced::Padding {
    iced::Padding::new(dim::space_xs()).horizontal(dim::pane_padding_x() - dim::border_width())
}

/// The height of the editor's bar in a pane with cells of `metrics`, for `lines` lines of text.
fn field_height(lines: usize, metrics: CellMetrics) -> f32 {
    lines as f32 * metrics.height + pad().y()
}

/// Whether nothing on top of the window (a question, a menu, a dialog, a card, the palette;
/// `settings`: the settings dialog is open in it) takes the keys: the field then takes none
/// either, and never takes the keyboard focus from it.
pub(crate) fn keys_free(win: &Win, settings: bool) -> bool {
    !settings
        && win.pending_run.is_none()
        && win.pending_paste.is_none()
        && win.pending_close.is_none()
        && win.pending_group.is_none()
        && win.link_confirm.is_none()
        && win.snippet_scope_confirm.is_none()
        && win.menu.is_none()
        && win.profile_menu.is_none()
        && win.broadcast_menu.is_none()
        && win.tab_menu.is_none()
        && win.whats_new.is_none()
        && win.failures.is_none()
        && win.tunnel_list.is_none()
        && win.evidence_logs.is_none()
        && win.table.is_none()
        && win.case_card.is_none()
        && win.host_dialog.is_none()
        && win.host_note.is_none()
        && win.snippet_card.is_none()
        && win.broadcast_card.is_none()
        && win.picker.is_none()
        && win.broadcast_pick.is_none()
        && win.palette.is_none()
        && win.all_search.is_none()
}

/// The bar of `pane`'s editor below its terminal, if it has one that shows. `focused`: the pane
/// has the focus in its tab; `free`: nothing on top takes the keys (see `keys_free`).
pub(crate) fn bar<'a>(
    pane: &'a Pane,
    metrics: CellMetrics,
    keymap: &'a Keymap,
    focused: bool,
    free: bool,
) -> Option<Element<'a, Message>> {
    let ed = pane.editor.as_ref()?;
    if !ed.gate.shows_bar() || !pane.status.is_running() {
        return None;
    }
    let id = pane.id;
    let active = ed.gate == Gate::Active;
    let enabled = active && free;
    let state = ed.gate.state_text().map(tr);
    let empty = ed.content.is_empty() || ed.text().is_empty();
    let placeholder = match state {
        Some(state) if empty => state,
        _ => tr("Command – Enter sends, Shift+Enter new line"),
    };
    let ctx = ed.ctx();
    let typed = ed.text();
    let (pair, unclosed) = if active {
        marks(&typed, ed.content.cursor().position)
    } else {
        (None, None)
    };
    let mut field = text_editor(&ed.content)
        .id(ed.id.clone())
        .placeholder(placeholder)
        .font(metrics.font)
        .size(metrics.font_size)
        .line_height(LineHeight::Absolute(metrics.height.into()))
        .wrapping(Wrapping::Glyph)
        .padding(pad())
        .height(Length::Fixed(field_height(ed.visible_lines(), metrics)))
        .style(field_style(active))
        .highlight_with::<highlight::Shell>(
            highlight::Settings {
                pair: pair.map(|(open, close)| [place(&typed, open), place(&typed, close)]),
                unclosed: unclosed.map(|found| place(&typed, found.at)),
                scheme: crate::colors::scheme(),
                font: metrics.font,
                masking: crate::present_view::generation(),
            },
            highlight::format,
        )
        .key_binding(move |press| key_binding(press, ctx, keymap, focused && enabled, id));
    if enabled {
        field = field.on_action(move |action| Message::Editor(id, Msg::Action(action)));
    }
    // The grey rest of a suggestion, laid over the field exactly where the text goes on.
    let field: Element<'a, Message> = match ed.ghost.as_deref().filter(|_| enabled) {
        Some(rest) => iced::widget::stack![field, ghost(typed.clone(), rest, metrics)].into(),
        None => field.into(),
    };
    let t = theme::tokens();
    let glyph_color = match (active, pane.live) {
        (false, _) => t.text_weak,
        (true, true) => t.copper,
        (true, false) => t.verdigris,
    };
    let glyph = container(icons::icon(Glyph::Prompt, glyph_color, dim::scaled(14.0)))
        .height(Length::Fixed(field_height(1, metrics)))
        .align_y(iced::alignment::Vertical::Center);
    let mut parts: Vec<Element<'a, Message>> = vec![glyph.into(), field];
    // Hints beside the field while it takes the keys: the live host question Enter would
    // bring, a quote or bracket left open.
    if active {
        if let Some(live) = &ed.live {
            let label = fill(tr("Live: asks before “{rule}”"), &[("rule", &live.rule)]);
            let tip = match live.hosts.as_slice() {
                [host] => fill(
                    tr("Sending this runs “{rule}” on the live host {host}; Patina asks first."),
                    &[("rule", &live.rule), ("host", host)],
                ),
                hosts => fill(
                    tr("Sending this runs “{rule}” on {count} live hosts; Patina asks first."),
                    &[("rule", &live.rule), ("count", &hosts.len().to_string())],
                ),
            };
            parts.push(crate::tip::tip(
                overlay::pill(&label, theme::PillKind::Live),
                tip,
                crate::tip::Position::Top,
            ));
        }
        if let Some(found) = unclosed {
            let label = if found.quote {
                tr("Unclosed quote")
            } else {
                tr("Unclosed bracket")
            };
            parts.push(overlay::pill(label, theme::PillKind::Copper));
        }
    }
    // A text that waits: why the field does not take the keys now, beside it. Never taller
    // than the field (the bar keeps its height whatever the gate); the whole text as a tip.
    if let Some(state) = state.filter(|_| !empty) {
        let room = field_height(ed.visible_lines(), metrics);
        let note = container(
            text(state)
                .size(dim::font_caption())
                .line_height(LineHeight::Relative(NOTE_LINE_HEIGHT))
                .color(t.text_tertiary)
                .wrapping(note_wrapping(room)),
        )
        .max_width(dim::scaled(260.0))
        .max_height(room)
        .clip(true);
        parts.push(crate::tip::tip(
            note,
            state.to_owned(),
            crate::tip::Position::Top,
        ));
    }
    Some(
        row(parts)
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center)
            .width(Length::Fill)
            .into(),
    )
}

/// The line height of the text beside the field while it waits (relative to its size).
const NOTE_LINE_HEIGHT: f32 = 1.15;

/// How the text beside the field wraps in a bar `room` high: onto further lines only when
/// two fit, otherwise one line cut at the right (the whole text is in its tip), never a line
/// cut in half at the bottom.
fn note_wrapping(room: f32) -> Wrapping {
    if room >= 2.0 * dim::font_caption() * NOTE_LINE_HEIGHT {
        Wrapping::WordOrGlyph
    } else {
        Wrapping::None
    }
}

/// The pair at the cursor (`cursor`: line and byte in the line) and the first quote or bracket
/// left open in `text`, as byte offsets.
fn marks(
    text: &str,
    cursor: text_editor::Position,
) -> (Option<(usize, usize)>, Option<lex::Unclosed>) {
    let mut offset = 0;
    for (index, line) in text.split('\n').enumerate() {
        if index == cursor.line {
            offset += cursor.column.min(line.len());
            break;
        }
        offset += line.len() + 1;
    }
    (lex::matching_pair(text, offset), lex::unclosed(text))
}

/// A byte offset of `text` as (line, byte in the line).
fn place(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    (line, offset - start)
}

/// The grey suggestion: the typed text in transparent characters, then the rest, in the
/// field's font, size, line height, wrapping and padding, so the rest starts right after the
/// cursor whatever the characters' widths.
fn ghost<'a>(typed: String, rest: &str, metrics: CellMetrics) -> Element<'a, Message> {
    // Masked as one text: a find may start in what was typed.
    let mut parts = crate::present_view::shown_parts([typed.as_str(), rest]).into_iter();
    let spans: Vec<Span<'a, (), iced::Font>> = vec![
        span(parts.next().unwrap_or_default()).color(Color::TRANSPARENT),
        span(parts.next().unwrap_or_default()).color(theme::tokens().text_tertiary),
    ];
    container(
        rich_text::<(), Message, iced::Theme, iced::Renderer>(spans)
            .font(metrics.font)
            .size(metrics.font_size)
            .line_height(LineHeight::Absolute(metrics.height.into()))
            .wrapping(Wrapping::Glyph)
            .width(Length::Fill),
    )
    .padding(pad())
    .width(Length::Fill)
    .into()
}

/// Rows of the list of suggestions shown at once (more scroll).
const LIST_ROWS: usize = 8;
/// Characters of an entry the list shows (longer ones end in "…").
const LIST_CHARS: usize = 200;

/// The height of a row of the list of suggestions.
fn list_row_height() -> f32 {
    dim::list_row_height()
}

/// An entry as one line: line breaks as "↵", tabs as spaces, cut with "…".
fn one_line(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(LIST_CHARS)
        .map(|c| match c {
            '\n' => '↵',
            '\t' => ' ',
            c => c,
        })
        .collect();
    if text.chars().count() > LIST_CHARS {
        out.pop();
        out.push('…');
    }
    out
}

/// `label` as runs: the matched characters (`positions`) in verdigris.
fn match_spans<'a>(label: &str, positions: &[usize]) -> Vec<Span<'a, (), iced::Font>> {
    let t = theme::tokens();
    let mut runs: Vec<(String, bool)> = Vec::new();
    for (index, c) in crate::present_view::shown(label).chars().enumerate() {
        let hit = positions.binary_search(&index).is_ok();
        match runs.last_mut() {
            Some((run, flag)) if *flag == hit => run.push(c),
            _ => runs.push((c.to_string(), hit)),
        }
    }
    runs.into_iter()
        .map(|(run, hit)| span(run).color(if hit { t.verdigris_text } else { t.text }))
        .collect()
}

/// The hint below the list of suggestions: how to take an entry, only when there is one.
fn list_footer(empty: bool) -> Option<&'static str> {
    (!empty).then(|| tr("Enter or Tab takes it, Esc closes."))
}

/// The list of suggestions of `pane`'s editor (Ctrl+R), above its bar, if it is open.
pub(crate) fn list_overlay(pane: &Pane, metrics: CellMetrics) -> Option<Element<'_, Message>> {
    let ed = pane.editor.as_ref()?;
    let list = ed.list.as_ref().filter(|_| ed.gate == Gate::Active)?;
    let id = pane.id;
    let t = theme::tokens();
    let mut rows = column![].width(Length::Fill);
    for (index, item) in list.items.iter().enumerate() {
        let label = rich_text::<(), Message, iced::Theme, iced::Renderer>(match_spans(
            &one_line(&item.label),
            &item.positions,
        ))
        .font(metrics.font)
        .size(dim::font_ui())
        .wrapping(Wrapping::None);
        let tag = match item.source {
            Source::History => overlay::tag(tr("History"), theme::PillKind::Neutral),
            Source::Snippet => overlay::tag(tr("Snippet"), theme::PillKind::Verdigris),
        };
        let line = row![container(label).width(Length::Fill).clip(true), tag]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        rows = rows.push(
            button(container(line).center_y(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fixed(list_row_height()))
                .padding([0.0, dim::space_m()])
                .style(overlay::row_style(
                    index == list.selected,
                    dim::radius_small(),
                ))
                .on_press(Message::Editor(id, Msg::ListClick(index))),
        );
    }
    let shown = list.items.len().clamp(1, LIST_ROWS);
    let body: Element<'_, Message> = if list.items.is_empty() {
        container(
            text(tr("No matching suggestion."))
                .size(dim::font_ui())
                .color(t.text_tertiary),
        )
        .padding([dim::space_xs(), dim::space_m()])
        .into()
    } else {
        scrollable(rows)
            .id(ed.list_id.clone())
            .height(Length::Fixed(shown as f32 * list_row_height()))
            .into()
    };
    let mut content = column![body].spacing(dim::space_s());
    if let Some(hint) = list_footer(list.items.is_empty()) {
        content = content.push(
            container(text(hint).size(dim::font_caption()).color(t.text_tertiary))
                .padding([0.0, dim::space_m()]),
        );
    }
    Some(
        overlay::card(content, overlay::CardKind::Menu, 1.0)
            .padding(dim::space_s())
            .width(Length::Fill)
            .into(),
    )
}

/// The input history for the settings `editor`, in the mode that applies (the system policy
/// may make it stricter). A file of a mode the user did not choose is never deleted, nor one
/// when the config file had problems (`clean` false).
pub(crate) fn open_history(editor: &EditorSettings, clean: bool) -> (History, Vec<String>) {
    open_history_at(history::default_path(), editor, clean)
}

/// [`open_history`] with the file at `path` (tests: a temporary folder).
fn open_history_at(
    path: Option<std::path::PathBuf>,
    editor: &EditorSettings,
    clean: bool,
) -> (History, Vec<String>) {
    let mode = crate::policy::current().editor_history(editor.history);
    let tidy = clean && mode == editor.history;
    History::open(path, mode, editor.history_max, tidy)
}

/// The field's look: dimmed while it does not take the keys.
fn field_style(active: bool) -> impl Fn(&iced::Theme, Status) -> text_editor::Style {
    move |_, status| {
        let t = theme::tokens();
        let focused = matches!(status, Status::Focused { .. });
        text_editor::Style {
            background: Background::Color(t.inset),
            border: Border {
                color: if focused {
                    t.verdigris_border_soft
                } else {
                    t.line
                },
                width: dim::border_width(),
                radius: dim::scaled(6.0).into(),
            },
            placeholder: t.text_weak,
            value: if active { t.text } else { t.text_weak },
            selection: t.verdigris_border_soft,
        }
    }
}

/// What a key press does in the field of pane `id` (`takes`: the field takes keys now: the
/// gate is active, the pane has the focus and nothing on top takes the keys).
fn key_binding(
    press: KeyPress,
    ctx: keys::Ctx,
    keymap: &Keymap,
    takes: bool,
    id: PaneId,
) -> Option<Binding<Message>> {
    if !takes || !matches!(press.status, Status::Focused { .. }) {
        return None;
    }
    let key = crate::keys::effective_key(
        press.key.clone(),
        press.modified_key.clone(),
        press.physical_key,
        iced::keyboard::Location::Standard,
        press.modifiers,
    );
    let text = press.text.as_deref();
    let action = keymap.action_for_chord(&key, press.modifiers, text);
    match keys::outcome(&key, press.modifiers, text, ctx, action) {
        Outcome::App => None,
        // The clipboard is read by the app, so that only a real paste is cleaned (the field's
        // own paste also carries what an input method composed).
        Outcome::Edit(EditKey::Paste) => Some(Binding::Custom(Message::Editor(id, Msg::PasteKey))),
        Outcome::Edit(edit) => Some(own_clipboard(binding_of(edit), id)),
        Outcome::Msg(command) => Some(Binding::Custom(Message::Editor(id, Msg::Key(command)))),
        Outcome::Default => {
            Binding::from_key_press(press).map(|binding| own_clipboard(binding, id))
        }
    }
}

/// Copy and cut of the field go through the app (`Msg::CopyKey`), so that presentation mode
/// masks what reaches the clipboard; other bindings stay as they are.
fn own_clipboard(binding: Binding<Message>, id: PaneId) -> Binding<Message> {
    match binding {
        Binding::Copy => Binding::Custom(Message::Editor(id, Msg::CopyKey { cut: false })),
        Binding::Cut => Binding::Custom(Message::Editor(id, Msg::CopyKey { cut: true })),
        other => other,
    }
}

/// The text field's binding for an edit.
fn binding_of(edit: EditKey) -> Binding<Message> {
    match edit {
        EditKey::Copy => Binding::Copy,
        EditKey::Paste => Binding::Paste,
        EditKey::SelectAll => Binding::SelectAll,
        EditKey::NewLine => Binding::Enter,
        EditKey::Delete => Binding::Delete,
        EditKey::Move(motion) => Binding::Move(motion_of(motion)),
        EditKey::DeleteTo(motion) => Binding::Sequence(vec![
            Binding::Select(motion_of(motion)),
            if motion.backwards() {
                Binding::Backspace
            } else {
                Binding::Delete
            },
        ]),
    }
}

fn motion_of(motion: Motion) -> text_editor::Motion {
    match motion {
        Motion::Right => text_editor::Motion::Right,
        Motion::Up => text_editor::Motion::Up,
        Motion::Down => text_editor::Motion::Down,
        Motion::Home => text_editor::Motion::Home,
        Motion::End => text_editor::Motion::End,
        Motion::WordLeft => text_editor::Motion::WordLeft,
        Motion::WordRight => text_editor::Motion::WordRight,
    }
}

/// The input editor of the app.
impl App {
    /// Switches the editor of `pane` on or off (never for the console of a tunnel). On, its
    /// field gets the keys if it can take them.
    pub(crate) fn toggle_editor(&mut self, pane: PaneId) -> Task<Message> {
        let Some(found) = self.any_pane_mut(pane) else {
            return Task::none();
        };
        if found.is_tunnel() || found.is_content_only() {
            return Task::none();
        }
        if found.editor.take().is_some() {
            found.cache.clear();
            return Task::none();
        }
        found.editor = Some(PaneEditor::new());
        found.cache.clear();
        self.editor_refresh(pane, true)
    }

    /// [`keys_free`] for `win`, with the settings dialog if it is open there.
    pub(crate) fn editor_free(&self, win: &Win) -> bool {
        keys_free(
            win,
            self.settings_dialog.is_some() && self.settings_window == Some(win.key),
        )
    }

    /// The context menu's "Turn on/off the input editor": the pane and whether it has one
    /// (`None` for the consoles of SSH tunnels).
    pub(crate) fn editor_menu_entry(&self, pane: PaneId) -> Option<(PaneId, bool)> {
        self.any_pane(pane)
            .filter(|found| !found.is_tunnel() && !found.is_content_only())
            .map(|found| (pane, found.editor.is_some()))
    }

    /// Looks at the gate of `pane`'s editor again: the prompt, the terminal's modes, the
    /// shell's line, the end of Esc's normal input. When the field becomes able to take the
    /// keys (or `focus` asks for it) in the focused pane, the task gives it the keyboard focus.
    pub(crate) fn editor_refresh(&mut self, pane: PaneId, focus: bool) -> Task<Message> {
        // Never under something that has the keys (a palette, a dialog, a card), and never
        // from a window in the background: a focus operation reaches the fields of every
        // window (see `takes_text_focus`).
        let focused_pane = self.focused().id == pane
            && self.open_field().is_none()
            && self.editor_free(&self.w)
            && self.takes_text_focus();
        let Some(found) = self.any_pane_mut(pane) else {
            return Task::none();
        };
        let running = found.status.is_running();
        let look = if running {
            // The PTY thread holds the terminal: the gate stays until the next look.
            match found.session.editor_look() {
                Some(look) => Some(look),
                None => return Task::none(),
            }
        } else {
            None
        };
        let look = look.unwrap_or_default();
        let prompt = if look.full_screen {
            None
        } else if let Some(block) = look.marked {
            Some(PromptKey::Marked(block))
        } else {
            found.prompt.unmarked_prompt().map(PromptKey::Unmarked)
        };
        let line_clean = found.line.line().is_empty() && !found.line.uncertain();
        let password = running
            && !look.full_screen
            && (found.session.echo_hidden() || broadcast_history::asks_secret(&look.cursor_row));
        let Some(ed) = found.editor.as_mut() else {
            return Task::none();
        };
        if let Some(at) = ed.escaped {
            if editor::escape_over(at, prompt, line_clean) {
                ed.escaped = None;
            }
        }
        let facts = editor::Facts {
            running,
            full_screen: look.full_screen,
            password,
            escaped: ed.escaped.is_some(),
            prompt,
            line_clean,
        };
        let before = ed.gate;
        ed.gate = editor::gate(&facts);
        ed.prompt = prompt;
        let active = ed.gate == Gate::Active;
        let id = ed.id.clone();
        if before != ed.gate {
            found.cache.clear();
            if !active {
                ed.ghost = None;
                ed.list = None;
            }
        }
        // At a new prompt: where the pane is now (the history's host, the snippets that fit).
        if active && before != Gate::Active {
            self.editor_look_around(pane);
            self.editor_suggest(pane);
        }
        if active && focused_pane && (focus || before != Gate::Active) {
            return iced::widget::operation::focus(id);
        }
        // A field that stops taking the keys gives up the focus: iced would otherwise keep
        // drawing its caret, frozen, in the dimmed field (the keys go on without it anyway).
        if !active && before == Gate::Active && focused_pane {
            return iced::advanced::widget::operate(
                iced::advanced::widget::operation::focusable::unfocus(),
            );
        }
        Task::none()
    }

    /// Works out the input history's key of `pane` (the first host of its snippet target:
    /// the host Patina connected it to, an ssh in the foreground, the prompt's host; else this
    /// computer) and the snippets that fit it. Once per prompt: it may look at `/proc` and
    /// read the saved host lists.
    fn editor_look_around(&mut self, pane: PaneId) {
        let Some((tab, found)) = self.tab_and_pane(pane) else {
            return;
        };
        let target = self.scope_target(tab, found);
        let key = match target.hosts.first() {
            Some(host) => Some(host.clone()).filter(|host| history::valid_key(host)),
            None => Some(history::LOCAL.to_owned()),
        };
        let list = &self.settings.snippets.list;
        let lists = if list.iter().any(|snippet| !snippet.scope.is_everywhere()) {
            crate::inventory_lists::saved()
        } else {
            Vec::new()
        };
        let snippets = list
            .iter()
            .filter(|snippet| crate::snippet_scope::matches(&snippet.scope, &target, &lists))
            .map(|snippet| SnippetCandidate {
                name: snippet.name.clone(),
                text: snippet.text.clone(),
                placeholders: !crate::snippets::placeholders(&snippet.text).is_empty(),
            })
            .collect();
        if let Some(ed) = self.editor_of(pane) {
            ed.history_key = key;
            ed.snippets = snippets;
        }
    }

    /// The commands of the input history for `pane`'s host, newest first.
    fn editor_commands(&self, pane: PaneId) -> Vec<&str> {
        let key = self
            .editor_ref(pane)
            .and_then(|ed| ed.history_key.as_deref());
        match key {
            Some(key) => self
                .editor_history
                .entries(key)
                .map(|entry| entry.command.as_str())
                .collect(),
            None => Vec::new(),
        }
    }

    /// Looks again after the field changed: the grey rest (while the cursor is at the end of a
    /// single line, no ↑/↓ entry is shown and the list is closed), the list's entries for the
    /// text typed now, and whether Enter would bring the live host question.
    fn editor_suggest(&mut self, pane: PaneId) {
        let suggestions = self.settings.editor.suggestions;
        let Some(ed) = self.editor_ref(pane) else {
            return;
        };
        if ed.gate != Gate::Active {
            return;
        }
        let commands = self.editor_commands(pane);
        let text = ed.text();
        let ctx = ed.ctx();
        let ghost = if suggestions
            && ed.list.is_none()
            && ed.browse.is_none()
            && ctx.single_line
            && ctx.at_end
            && !ctx.has_selection
        {
            suggest::inline(&text, &commands, &ed.snippets)
        } else {
            None
        };
        let items = ed
            .list
            .as_ref()
            .filter(|list| list.query != text)
            .map(|_| suggest::list(&text, &commands, &ed.snippets));
        let live = self.editor_live_hint(pane, &text);
        if let Some(ed) = self.editor_of(pane) {
            ed.ghost = ghost;
            ed.live = live;
            if let (Some(list), Some(items)) = (ed.list.as_mut(), items) {
                list.query = text;
                list.items = items;
                list.selected = 0;
            }
        }
    }

    /// What the live host confirmation would ask if `text` were sent from `pane` now: a dry
    /// run of the check Enter makes (`live_warning`), only while dangerous commands are listed.
    fn editor_live_hint(&self, pane: PaneId, text: &str) -> Option<LiveHint> {
        if self.settings.broadcast.confirm_commands.is_empty() {
            return None;
        }
        let text = editor::submit_text(text);
        if text.is_empty() {
            return None;
        }
        let origin = Origin::Editor(pane);
        let targets = self.input_targets(origin);
        self.live_warning(&targets, text.as_bytes(), origin)
            .map(|warning| LiveHint {
                rule: warning.rule,
                hosts: warning.hosts,
            })
    }

    /// The field of the focused pane while it takes the keys.
    pub(crate) fn editor_field(&self) -> Option<&iced::widget::Id> {
        self.focused()
            .editor
            .as_ref()
            .filter(|ed| ed.gate == Gate::Active)
            .map(|ed| &ed.id)
    }

    /// The pane whose editor takes what the keyboard, a paste or a snippet brings now: the
    /// focused pane, while its gate is active and no other field is open.
    pub(crate) fn active_editor(&self) -> Option<PaneId> {
        (self.open_field().is_none() && self.editor_field().is_some()).then(|| self.focused().id)
    }

    /// A message of the field of `pane`.
    pub(crate) fn editor_message(&mut self, pane: PaneId, msg: Msg) -> Task<Message> {
        // A question or a menu on top has the keys (the field is disabled then; a message
        // that was on its way is dropped).
        if !self.editor_free(&self.w) {
            return Task::none();
        }
        // The wheel over another pane's field scrolls it and leaves the focus where it is.
        if let Msg::Action(action @ text_editor::Action::Scroll { .. }) = &msg {
            if self.focused().id != pane {
                if let Some(ed) = self.editor_of(pane) {
                    ed.content.perform(action.clone());
                }
                return Task::none();
            }
        }
        // A click into the field of another pane gives that pane the focus.
        if self.focused().id != pane {
            match self.locate(pane) {
                Some((index, handle)) if index == self.w.active => self.set_focus(handle),
                _ => return Task::none(),
            }
        }
        let task = match msg {
            // What an input method composed (the paste key comes as `PasteKey`): typed text,
            // not cleaned like a paste.
            Msg::Action(text_editor::Action::Edit(text_editor::Edit::Paste(text))) => {
                self.editor_insert(pane, &text, false);
                self.editor_suggest(pane);
                Task::none()
            }
            Msg::PasteKey => iced::clipboard::read().map(Message::Paste),
            Msg::CopyKey { cut } => {
                self.editor_perform(pane, if cut { Binding::Cut } else { Binding::Copy })
            }
            Msg::Action(action) => {
                if let Some(ed) = self.editor_of(pane) {
                    // Typing leaves the ↑/↓ entry: it is the text now.
                    if matches!(action, text_editor::Action::Edit(_)) {
                        ed.browse = None;
                    }
                    ed.content.perform(action);
                }
                self.editor_suggest(pane);
                Task::none()
            }
            Msg::Key(command) => self.editor_command(pane, command),
            Msg::ListClick(index) => self.editor_pick(pane, index),
        };
        Task::batch([task, self.editor_refresh(pane, false)])
    }

    /// The editor of `pane`, if it has one.
    fn editor_of(&mut self, pane: PaneId) -> Option<&mut PaneEditor> {
        self.any_pane_mut(pane)?.editor.as_mut()
    }

    /// The editor of `pane`, if it has one (read only).
    fn editor_ref(&self, pane: PaneId) -> Option<&PaneEditor> {
        self.any_pane(pane)?.editor.as_ref()
    }

    /// Carries out one of the editor's own keys.
    fn editor_command(&mut self, pane: PaneId, command: Command) -> Task<Message> {
        match command {
            Command::Submit => return self.editor_submit(pane),
            Command::ShellComplete => return self.editor_shell_complete(pane),
            Command::Escape => {
                if let Some(ed) = self.editor_of(pane) {
                    ed.escaped = ed.prompt;
                }
            }
            Command::Clear => {
                if let Some(ed) = self.editor_of(pane) {
                    ed.clear();
                }
            }
            Command::ToShell(byte) => return self.broadcast_send(vec![byte], Origin::Typed(pane)),
            Command::Accept => {
                if let Some(ed) = self.editor_of(pane) {
                    if let Some(rest) = ed.ghost.take() {
                        ed.content
                            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                        ed.content
                            .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                                Arc::new(rest),
                            )));
                    }
                }
                self.editor_suggest(pane);
            }
            Command::HistoryPrev => self.editor_browse(pane, true),
            Command::HistoryNext => self.editor_browse(pane, false),
            Command::OpenList => {
                let commands = self.editor_commands(pane);
                let found = self.editor_ref(pane);
                let list = found.map(|ed| {
                    let query = ed.text();
                    List {
                        items: suggest::list(&query, &commands, &ed.snippets),
                        query,
                        selected: 0,
                    }
                });
                if let Some(ed) = self.editor_of(pane) {
                    ed.list = list;
                    ed.ghost = None;
                }
                return self.editor_list_scroll(pane);
            }
            Command::ListMove(step) => {
                if let Some(list) = self.editor_of(pane).and_then(|ed| ed.list.as_mut()) {
                    let len = list.items.len();
                    if len > 0 {
                        let next = list.selected as isize + isize::from(step);
                        list.selected = next.rem_euclid(len as isize) as usize;
                    }
                }
                return self.editor_list_scroll(pane);
            }
            Command::ListPick => {
                let selected = self
                    .editor_ref(pane)
                    .and_then(|ed| ed.list.as_ref())
                    .map(|list| list.selected);
                if let Some(index) = selected {
                    return self.editor_pick(pane, index);
                }
            }
            Command::ListClose => {
                if let Some(ed) = self.editor_of(pane) {
                    ed.list = None;
                }
                self.editor_suggest(pane);
            }
        }
        Task::none()
    }

    /// ↑ (`older`) or ↓ in the editor of `pane`: the previous or next command of the host's
    /// history that starts with the text typed before the first ↑ (past the newest: that text
    /// again).
    fn editor_browse(&mut self, pane: PaneId, older: bool) {
        let commands = self.editor_commands(pane);
        let Some(ed) = self.editor_ref(pane) else {
            return;
        };
        let (draft, from) = match &ed.browse {
            Some((index, draft)) => (draft.clone(), Some(*index)),
            None => (ed.text(), None),
        };
        let step = suggest::browse(&draft, &commands, from, older);
        let Some(ed) = self.editor_of(pane) else {
            return;
        };
        match step {
            Some((index, command)) => {
                ed.set_text(&command);
                ed.browse = Some((index, draft));
            }
            None if !older && from.is_some() => ed.set_text(&draft),
            None => {}
        }
    }

    /// Keeps the selected entry of `pane`'s list in view (it is the last row shown when the
    /// list is scrolled).
    fn editor_list_scroll(&self, pane: PaneId) -> Task<Message> {
        let Some(ed) = self.editor_ref(pane) else {
            return Task::none();
        };
        let Some(list) = &ed.list else {
            return Task::none();
        };
        let first = (list.selected + 1).saturating_sub(LIST_ROWS);
        iced::widget::operation::scroll_to(
            ed.list_id.clone(),
            iced::widget::operation::AbsoluteOffset {
                x: 0.0,
                y: first as f32 * list_row_height(),
            },
        )
    }

    /// Takes the entry `index` of `pane`'s list: a command into the field (instead of the text
    /// typed), a snippet the way snippets go in (placeholders ask first); nothing is sent.
    fn editor_pick(&mut self, pane: PaneId, index: usize) -> Task<Message> {
        let Some(ed) = self.editor_of(pane) else {
            return Task::none();
        };
        let Some(item) = ed
            .list
            .take()
            .and_then(|list| list.items.into_iter().nth(index))
        else {
            return Task::none();
        };
        match item.snippet {
            Some(name) => {
                ed.clear();
                // Only into the field: its "Send Enter" waits for the user's own Enter.
                let snippet = self
                    .settings
                    .snippets
                    .get(&name)
                    .cloned()
                    .map(|mut snippet| {
                        snippet.enter = false;
                        snippet
                    });
                let task = self.insert_snippet_checked(snippet);
                self.editor_suggest(pane);
                Task::batch([task, self.editor_refocus(pane)])
            }
            None => {
                ed.set_text(&item.text);
                self.editor_suggest(pane);
                self.editor_refocus(pane)
            }
        }
    }

    /// Keeps a command the editor of `pane` sent in the input history of its host (see
    /// `deliver`: only once it went out, never at a password prompt).
    pub(crate) fn editor_remember(&mut self, pane: PaneId, command: &str) {
        let key = self.editor_ref(pane).and_then(|ed| ed.history_key.clone());
        let Some(key) = key else {
            return;
        };
        let (_, error) = self.editor_history.record(&key, clock::now_secs(), command);
        if let Some(error) = error {
            self.add_notice(error);
        }
    }

    /// The focused pane's host for the palette's "Delete the input history of this host", if
    /// its history has commands.
    pub(crate) fn palette_editor_history(&self) -> Option<String> {
        let key = self.focused().editor.as_ref()?.history_key.as_deref()?;
        self.editor_history
            .entries(key)
            .next()
            .map(|_| settings_editor::host_label(key))
    }

    /// The palette's "Delete the input history of this host".
    pub(crate) fn clear_editor_history(&mut self) -> Task<Message> {
        let key = self
            .focused()
            .editor
            .as_ref()
            .and_then(|ed| ed.history_key.clone());
        match key {
            Some(key) => self.editor_settings_request(settings_editor::Request::DeleteHost(key)),
            None => Task::none(),
        }
    }

    /// Deleting in the settings' input history section.
    pub(crate) fn editor_settings_request(
        &mut self,
        request: settings_editor::Request,
    ) -> Task<Message> {
        let error = match request {
            settings_editor::Request::DeleteHost(key) => self.editor_history.forget_host(&key),
            settings_editor::Request::DeleteAll => self.editor_history.clear(),
        };
        if let Some(error) = error {
            self.add_notice(error);
        }
        self.editor_page_refresh();
        Task::none()
    }

    /// The settings' input history section shows the history's hosts as they are now.
    fn editor_page_refresh(&mut self) {
        let hosts = self.editor_history.hosts();
        let file_left = self.editor_history.file_left();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.editor.file_left = file_left;
            dialog.editor.show(hosts);
        }
    }

    /// Enter in the editor of `pane`: the text goes the way of every input (broadcast, the
    /// live host guard, held input); a text with line breaks for several panes asks first.
    /// The field is cleared once the text went out; held back or asked about, it stays.
    pub(crate) fn editor_submit(&mut self, pane: PaneId) -> Task<Message> {
        self.editor_send(pane, false)
    }

    /// [`Self::editor_submit`]; `snippet`: a snippet's Enter sends it, which asks before it
    /// goes to several panes whatever its lines (as a snippet without the editor).
    fn editor_send(&mut self, pane: PaneId, snippet: bool) -> Task<Message> {
        if self.w.pending_run.is_some() {
            return Task::none();
        }
        let Some(ed) = self.editor_of(pane) else {
            return Task::none();
        };
        let text = editor::submit_text(&ed.text());
        // An empty field: Enter at the prompt, as typed.
        if text.is_empty() {
            if let Some(ed) = self.editor_of(pane) {
                ed.clear();
            }
            return self.broadcast_send(b"\r".to_vec(), Origin::Typed(pane));
        }
        let origin = Origin::Editor(pane);
        let targets = self.input_targets(origin);
        if self.held_elsewhere(&targets) || self.guard_hold(&targets, text.as_bytes(), origin) {
            return Task::none();
        }
        if (snippet || text.contains('\n')) && targets.len() > 1 {
            self.w.menu = None;
            self.w.profile_menu = None;
            self.w.pending_paste = Some(broadcast::PendingPaste {
                source: pane,
                text,
                targets,
                snippet: Some(true),
                editor: true,
            });
            // Send (the second button) has the focus; Enter keeps sending.
            self.w.confirm_focus = focus::Ring::starting_at(1);
            focus::clear(focus::Scope::PasteConfirm);
            return Task::none();
        }
        self.deliver(&targets, text.as_bytes(), origin);
        self.editor_sent(pane);
        Task::none()
    }

    /// The text of `pane`'s editor went out: the field starts empty.
    pub(crate) fn editor_sent(&mut self, pane: PaneId) {
        if let Some(ed) = self.editor_of(pane) {
            ed.clear();
        }
    }

    /// Tab without a suggestion: the line goes to the shell without Enter, then Tab, so the
    /// shell's own completion takes over; the editor waits for the next prompt (normal input).
    /// Only for a single line (a line break would run it).
    fn editor_shell_complete(&mut self, pane: PaneId) -> Task<Message> {
        let Some(ed) = self.editor_of(pane) else {
            return Task::none();
        };
        let text = editor::submit_text(&ed.text());
        if text.contains('\n') {
            return Task::none();
        }
        if !text.is_empty() && !self.send_input(text.as_bytes(), Origin::Snippet(pane, false)) {
            return Task::none();
        }
        self.send_input(b"\t", Origin::Typed(pane));
        if let Some(ed) = self.editor_of(pane) {
            ed.clear();
            ed.escaped = ed.prompt;
        }
        Task::none()
    }

    /// Text pasted into the editor of `pane` (Ctrl+V, the paste shortcut, the context menu, a
    /// middle click): cleaned like any paste, then put into the field. Nothing is sent.
    pub(crate) fn editor_paste(&mut self, pane: PaneId, text: String) -> Task<Message> {
        let text = editor::paste_text(&self.clean_pasted(text));
        if let Some(ed) = self.editor_of(pane) {
            ed.browse = None;
            ed.content
                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                    Arc::new(text),
                )));
        }
        self.editor_suggest(pane);
        Task::none()
    }

    /// Puts `text` into the editor of `pane` at the cursor (`replace`: instead of what is in the
    /// field). A snippet, "Run again".
    pub(crate) fn editor_insert(&mut self, pane: PaneId, text: &str, replace: bool) {
        let text = editor::paste_text(text);
        let Some(ed) = self.editor_of(pane) else {
            return;
        };
        if replace {
            ed.set_text(&text);
        } else {
            ed.browse = None;
            ed.content
                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                    Arc::new(text),
                )));
        }
        self.editor_suggest(pane);
    }

    /// A paste for the focused pane: into its editor while that takes the keys (`None`: the
    /// paste takes its usual way).
    pub(crate) fn editor_takes_paste(&mut self, text: String) -> Result<Task<Message>, String> {
        match self.active_editor() {
            Some(pane) => Ok(self.editor_paste(pane, text)),
            None => Err(text),
        }
    }

    /// A snippet's final text for the focused pane: into its editor while that takes the keys,
    /// sent with the editor's checks if it presses Enter (`Err`: the snippet takes its usual way).
    pub(crate) fn editor_takes_snippet(
        &mut self,
        text: String,
        enter: bool,
    ) -> Result<Task<Message>, String> {
        let Some(pane) = self.active_editor() else {
            return Err(text);
        };
        self.editor_insert(pane, &text, false);
        if enter {
            return Ok(self.editor_send(pane, true));
        }
        Ok(self.editor_refocus(pane))
    }

    /// "Run again" for a block of `pane`: the command goes into its editor while that takes the
    /// keys (`false`: it does not).
    pub(crate) fn editor_takes_rerun(&mut self, pane: PaneId, command: &str) -> bool {
        let active = self
            .editor_ref(pane)
            .is_some_and(|ed| ed.gate == Gate::Active);
        if active {
            self.editor_insert(pane, command, true);
        }
        active
    }

    /// Gives the field of `pane` the keyboard focus, if it is the focused pane's and takes keys
    /// (never under a palette, a dialog or a card: those keep the focus).
    pub(crate) fn editor_refocus(&self, pane: PaneId) -> Task<Message> {
        match self.editor_field() {
            Some(id) if self.focused().id == pane && self.editor_free(&self.w) => {
                iced::widget::operation::focus(id.clone())
            }
            _ => Task::none(),
        }
    }

    /// A key no field took, for the focused pane's editor (see `key_pressed`): while its field
    /// takes the keys, the key is the field's even if the field lost the keyboard focus (another
    /// pane was focused with the keyboard, a click into the terminal), and it never reaches the
    /// shell; a key the keymap gives an action is left to the action (`None`). While Esc's
    /// normal input lasts, Esc on an empty shell line returns to the editor. `None` otherwise:
    /// the key goes on as without the editor.
    pub(crate) fn editor_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Option<Task<Message>> {
        if self.open_field().is_some() || !self.editor_free(&self.w) {
            return None;
        }
        let pane = self.focused().id;
        self.focused().editor.as_ref()?;
        let refresh = self.editor_refresh(pane, false);
        let found = self.focused();
        let line_clean = found.line.line().is_empty() && !found.line.uncertain();
        let (gate, ctx, id) = found
            .editor
            .as_ref()
            .map(|ed| (ed.gate, ed.ctx(), ed.id.clone()))?;
        match gate {
            Gate::Active => {}
            Gate::Escaped
                if matches!(key, Key::Named(Named::Escape))
                    && modifiers.is_empty()
                    && line_clean =>
            {
                if let Some(ed) = self.editor_of(pane) {
                    ed.escaped = None;
                }
                return Some(Task::batch([refresh, self.editor_refresh(pane, true)]));
            }
            _ => return None,
        }
        let action = self.key_action(key, modifiers, text);
        let outcome = keys::outcome(key, modifiers, text, ctx, action);
        let focus = iced::widget::operation::focus(id);
        let task = match outcome {
            // A shortcut that applies now is left to its action.
            Outcome::App if action.is_some_and(|action| self.shortcut_applies(action)) => {
                return None;
            }
            // Never typed into the shell while the field takes the keys (nor a shortcut that
            // does nothing here, such as a prompt jump without marks).
            Outcome::App => return Some(Task::none()),
            Outcome::Msg(command) => self.editor_command(pane, command),
            Outcome::Edit(edit) => self.editor_perform(pane, binding_of(edit)),
            Outcome::Default => {
                let press = KeyPress {
                    key: key.clone(),
                    modified_key: key.clone(),
                    physical_key: Physical::Unidentified(NativeCode::Unidentified),
                    modifiers,
                    text: text.map(Into::into),
                    status: Status::Focused { is_hovered: false },
                };
                match Binding::from_key_press(press) {
                    Some(binding) => self.editor_perform(pane, binding),
                    None => Task::none(),
                }
            }
        };
        self.editor_suggest(pane);
        Some(Task::batch([focus, task, self.editor_refresh(pane, false)]))
    }

    /// Carries out a binding on the field of `pane` directly (it did not have the keyboard
    /// focus when its key came).
    fn editor_perform(&mut self, pane: PaneId, binding: Binding<Message>) -> Task<Message> {
        let perform = |app: &mut App, action: text_editor::Action| {
            if let Some(ed) = app.editor_of(pane) {
                if matches!(action, text_editor::Action::Edit(_)) {
                    ed.browse = None;
                }
                ed.content.perform(action);
            }
        };
        match binding {
            Binding::Unfocus => {}
            Binding::Copy | Binding::Cut => {
                let selection = self.editor_of(pane).and_then(|ed| ed.content.selection());
                let Some(selection) = selection else {
                    return Task::none();
                };
                if matches!(binding, Binding::Cut) {
                    perform(self, text_editor::Action::Edit(text_editor::Edit::Delete));
                }
                // Masked while presentation mode is on, like every copy.
                return self.copy_to_clipboard(selection);
            }
            Binding::Paste => return iced::clipboard::read().map(Message::Paste),
            Binding::Move(motion) => perform(self, text_editor::Action::Move(motion)),
            Binding::Select(motion) => perform(self, text_editor::Action::Select(motion)),
            Binding::SelectWord => perform(self, text_editor::Action::SelectWord),
            Binding::SelectLine => perform(self, text_editor::Action::SelectLine),
            Binding::SelectAll => perform(self, text_editor::Action::SelectAll),
            Binding::Insert(c) => perform(
                self,
                text_editor::Action::Edit(text_editor::Edit::Insert(c)),
            ),
            Binding::Enter => perform(self, text_editor::Action::Edit(text_editor::Edit::Enter)),
            Binding::Backspace => perform(
                self,
                text_editor::Action::Edit(text_editor::Edit::Backspace),
            ),
            Binding::Delete => perform(self, text_editor::Action::Edit(text_editor::Edit::Delete)),
            Binding::Sequence(bindings) => {
                let tasks: Vec<_> = bindings
                    .into_iter()
                    .map(|binding| self.editor_perform(pane, binding))
                    .collect();
                return Task::batch(tasks);
            }
            Binding::Custom(message) => return Task::done(message),
        }
        Task::none()
    }

    /// Follows `[editor]` after the settings changed from `old`: the input history's mode and
    /// size (a file is deleted only with `tidy`, see `open_history`), and `enabled`: every
    /// open pane (but the consoles of tunnels) gets the new value; the per-pane switch wins
    /// until then.
    pub(crate) fn sync_editor_settings(&mut self, old: &EditorSettings, tidy: bool) {
        let wanted = self.settings.editor.clone();
        let mode = crate::policy::current().editor_history(wanted.history);
        let tidy = tidy && mode == wanted.history;
        if let Some(error) = self.editor_history.set_mode(mode, wanted.history_max, tidy) {
            self.add_notice(error);
        }
        if mode == HistoryMode::Off || mode != old.history || !wanted.suggestions {
            self.editor_page_refresh();
            for tab in crate::windows::all_tabs_mut(&mut self.w, &mut self.parked) {
                for (_, pane) in tab.panes.iter_mut() {
                    if let Some(ed) = pane.editor.as_mut() {
                        ed.ghost = None;
                    }
                }
            }
        }
        let enabled = wanted.enabled;
        if enabled == old.enabled {
            return;
        }
        for tab in crate::windows::all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut() {
                if pane.is_tunnel() || pane.is_content_only() || pane.editor.is_some() == enabled {
                    continue;
                }
                pane.editor = PaneEditor::for_new_pane(enabled);
                pane.cache.clear();
            }
        }
        self.editor_refresh_all();
    }

    /// The snippets changed: every editor that takes the keys looks again which ones fit its
    /// pane (its grey suggestion and list never offer an old, re-scoped or deleted one).
    pub(crate) fn editor_snippets_changed(&mut self) {
        let ids: Vec<PaneId> = crate::windows::all_tabs_mut(&mut self.w, &mut self.parked)
            .flat_map(|tab| tab.panes.iter())
            .filter(|(_, pane)| {
                pane.editor
                    .as_ref()
                    .is_some_and(|ed| ed.gate == Gate::Active)
            })
            .map(|(_, pane)| pane.id)
            .collect();
        for id in ids {
            self.editor_look_around(id);
            self.editor_suggest(id);
        }
    }

    /// Looks at the gate of every editor again (the setting switched them, a tab was shown):
    /// a pane idle at its prompt takes the keys at once, without waiting for output or a key.
    /// No focus is moved.
    pub(crate) fn editor_refresh_all(&mut self) {
        let ids: Vec<PaneId> = crate::windows::all_tabs_mut(&mut self.w, &mut self.parked)
            .flat_map(|tab| tab.panes.iter())
            .filter(|(_, pane)| pane.editor.is_some())
            .map(|(_, pane)| pane.id)
            .collect();
        for id in ids {
            let _ = self.editor_refresh(id, false);
        }
    }
}

#[cfg(test)]
mod tests;
