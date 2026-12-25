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

use std::sync::Arc;

use iced::keyboard::key::{Named, NativeCode, Physical};
use iced::keyboard::{Key, Modifiers};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_editor::{Binding, Content, KeyPress, Status};
use iced::widget::{container, row, text, text_editor};
use iced::{Background, Border, Element, Length, Task};

use crate::broadcast::{self, Origin};
use crate::editor::keys::{self, Command, EditKey, Motion, Outcome};
use crate::editor::{self, Gate, PromptKey};
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::keymap::Keymap;
use crate::session::PaneId;
use crate::theme::{self, dim};
use crate::view::CellMetrics;
use crate::{broadcast_history, focus, App, Message, Pane, Win};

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
}

impl PaneEditor {
    pub(crate) fn new() -> Self {
        Self {
            id: iced::widget::Id::unique(),
            content: Content::new(),
            gate: Gate::NoPrompt,
            escaped: None,
            prompt: None,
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
        self.content = Content::new();
    }

    /// What the key mapping needs to know about the field.
    fn ctx(&self) -> keys::Ctx {
        let cursor = self.content.cursor();
        let lines = self.content.line_count().max(1);
        let last = lines - 1;
        let last_len = self.content.line(last).map_or(0, |line| line.text.len());
        keys::Ctx {
            list_open: false,
            ghost: false,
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
}

/// The text field's padding.
fn pad() -> f32 {
    dim::space_xs()
}

/// The height of the editor's bar in a pane with cells of `metrics`, for `lines` lines of text.
fn field_height(lines: usize, metrics: CellMetrics) -> f32 {
    lines as f32 * metrics.height + 2.0 * pad()
}

/// Whether nothing on top of the window (a question, a menu) takes the keys: the field then
/// takes none either.
pub(crate) fn keys_free(win: &Win) -> bool {
    win.pending_run.is_none()
        && win.pending_paste.is_none()
        && win.pending_close.is_none()
        && win.pending_group.is_none()
        && win.link_confirm.is_none()
        && win.snippet_scope_confirm.is_none()
        && win.menu.is_none()
        && win.profile_menu.is_none()
        && win.broadcast_menu.is_none()
        && win.tab_menu.is_none()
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
        .key_binding(move |press| key_binding(press, ctx, keymap, focused && enabled, id));
    if enabled {
        field = field.on_action(move |action| Message::Editor(id, Msg::Action(action)));
    }
    let t = theme::tokens();
    let glyph_color = match (active, pane.live) {
        (false, _) => t.text_weak,
        (true, true) => t.copper,
        (true, false) => t.verdigris,
    };
    let glyph = container(icons::icon(Glyph::Prompt, glyph_color, dim::scaled(14.0)))
        .height(Length::Fixed(field_height(1, metrics)))
        .align_y(iced::alignment::Vertical::Center);
    let mut parts: Vec<Element<'a, Message>> = vec![glyph.into(), field.into()];
    // A text that waits: why the field does not take the keys now, beside it.
    if let Some(state) = state.filter(|_| !empty) {
        parts.push(
            container(
                text(state)
                    .size(dim::font_caption())
                    .color(t.text_tertiary)
                    .wrapping(Wrapping::WordOrGlyph),
            )
            .max_width(dim::scaled(260.0))
            .into(),
        );
    }
    Some(
        row(parts)
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center)
            .width(Length::Fill)
            .into(),
    )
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
    let action = keymap.action_for(&key, press.modifiers, text);
    match keys::outcome(&key, press.modifiers, text, ctx, action) {
        Outcome::App => None,
        Outcome::Edit(edit) => Some(binding_of(edit)),
        Outcome::Msg(command) => Some(Binding::Custom(Message::Editor(id, Msg::Key(command)))),
        Outcome::Default => Binding::from_key_press(press),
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
        if found.is_tunnel() {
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

    /// Looks at the gate of `pane`'s editor again: the prompt, the terminal's modes, the
    /// shell's line, the end of Esc's normal input. When the field becomes able to take the
    /// keys (or `focus` asks for it) in the focused pane, the task gives it the keyboard focus.
    pub(crate) fn editor_refresh(&mut self, pane: PaneId, focus: bool) -> Task<Message> {
        let focused_pane = self.focused().id == pane && self.open_field().is_none();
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
        }
        if active && focused_pane && (focus || before != Gate::Active) {
            return iced::widget::operation::focus(id);
        }
        Task::none()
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
    fn active_editor(&self) -> Option<PaneId> {
        (self.open_field().is_none() && self.editor_field().is_some()).then(|| self.focused().id)
    }

    /// A message of the field of `pane`.
    pub(crate) fn editor_message(&mut self, pane: PaneId, msg: Msg) -> Task<Message> {
        // A question or a menu on top has the keys (the field is disabled then; a message
        // that was on its way is dropped).
        if !keys_free(&self.w) {
            return Task::none();
        }
        // A click into the field of another pane gives that pane the focus.
        if self.focused().id != pane {
            match self.locate(pane) {
                Some((index, handle)) if index == self.w.active => self.set_focus(handle),
                _ => return Task::none(),
            }
        }
        let task = match msg {
            Msg::Action(text_editor::Action::Edit(text_editor::Edit::Paste(text))) => {
                let text = Arc::try_unwrap(text).unwrap_or_else(|text| (*text).clone());
                self.editor_paste(pane, text)
            }
            Msg::Action(action) => {
                if let Some(ed) = self.editor_of(pane) {
                    ed.content.perform(action);
                }
                Task::none()
            }
            Msg::Key(command) => self.editor_command(pane, command),
        };
        Task::batch([task, self.editor_refresh(pane, false)])
    }

    /// The editor of `pane`, if it has one.
    fn editor_of(&mut self, pane: PaneId) -> Option<&mut PaneEditor> {
        self.any_pane_mut(pane)?.editor.as_mut()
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
            // Suggestions and the history come with the input history.
            Command::Accept
            | Command::HistoryPrev
            | Command::HistoryNext
            | Command::OpenList
            | Command::ListMove(_)
            | Command::ListPick
            | Command::ListClose => {}
        }
        Task::none()
    }

    /// Enter in the editor of `pane`: the text goes the way of every input (broadcast, the
    /// live host guard, held input); a text with line breaks for several panes asks first.
    /// The field is cleared once the text went out; held back or asked about, it stays.
    pub(crate) fn editor_submit(&mut self, pane: PaneId) -> Task<Message> {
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
        if text.contains('\n') && targets.len() > 1 {
            self.w.menu = None;
            self.w.profile_menu = None;
            self.w.pending_paste = Some(broadcast::PendingPaste {
                source: pane,
                text,
                panes: targets.len(),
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
            ed.content
                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                    Arc::new(text),
                )));
        }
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
            ed.content = Content::with_text(&text);
            ed.content
                .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        } else {
            ed.content
                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                    Arc::new(text),
                )));
        }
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
            return Ok(self.editor_submit(pane));
        }
        Ok(self.editor_refocus(pane))
    }

    /// "Run again" for a block of `pane`: the command goes into its editor while that takes the
    /// keys (`false`: it does not).
    pub(crate) fn editor_takes_rerun(&mut self, pane: PaneId, command: &str) -> bool {
        let active = self
            .any_pane(pane)
            .and_then(|found| found.editor.as_ref())
            .is_some_and(|ed| ed.gate == Gate::Active);
        if active {
            self.editor_insert(pane, command, true);
        }
        active
    }

    /// Gives the field of `pane` the keyboard focus, if it is the focused pane's and takes keys.
    pub(crate) fn editor_refocus(&self, pane: PaneId) -> Task<Message> {
        match self.editor_field() {
            Some(id) if self.focused().id == pane => iced::widget::operation::focus(id.clone()),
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
        if self.open_field().is_some() || !keys_free(&self.w) {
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
            Outcome::App if action.is_some() => return None,
            // Never typed into the shell while the field takes the keys.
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
        Some(Task::batch([focus, task, self.editor_refresh(pane, false)]))
    }

    /// Carries out a binding on the field of `pane` directly (it did not have the keyboard
    /// focus when its key came).
    fn editor_perform(&mut self, pane: PaneId, binding: Binding<Message>) -> Task<Message> {
        let perform = |app: &mut App, action: text_editor::Action| {
            if let Some(ed) = app.editor_of(pane) {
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
                return iced::clipboard::write(selection);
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

    /// Follows `[editor] enabled` after the settings changed from `old`: every open pane (but
    /// the consoles of tunnels) gets the new value; the per-pane switch wins until then.
    pub(crate) fn sync_editor_settings(&mut self, old: &crate::config::EditorSettings) {
        let enabled = self.settings.editor.enabled;
        if enabled == old.enabled {
            return;
        }
        for tab in crate::windows::all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut() {
                if pane.is_tunnel() || pane.editor.is_some() == enabled {
                    continue;
                }
                pane.editor = PaneEditor::for_new_pane(enabled);
                pane.cache.clear();
            }
        }
        let focused = self.focused().id;
        let _ = self.editor_refresh(focused, false);
    }
}

#[cfg(test)]
mod tests;
