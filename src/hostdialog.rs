// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Open hosts" dialog: paste any list of host names, see what was
//! recognised, find and replace in the host names, optionally save it as a host
//! list and open the hosts.
//!
//! The pure part is [`Form`] (counts, hints, the rules for "Open" and the
//! request it builds); [`State`] adds the text editor and the view. Opening is
//! done by the app through `open_hosts`, which validates every host again and
//! starts ssh directly, never through a shell.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{
    button, column, container, responsive, row, scrollable, space, text, text_editor, text_input,
};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::hostedit::{self, Preview, Replace};
use crate::hosts::lists::{HostList, ListHost, ListUser, MAX_NAME_CHARS};
use crate::hosts::paste::ParsedHost;
use crate::hosts::{self, Connect, Host, ParsedList, SourceId};
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind, Place};
use crate::settings_pages::segmented_of;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::tip;

/// Invalid entries listed by name; the rest are summed up with "…".
pub const MAX_INVALID_SHOWN: usize = 6;
/// Longest invalid entry shown, in characters.
const MAX_TOKEN_CHARS: usize = 24;
/// Height of the dialog and the room kept at the window edges (design pixels).
fn panel_height() -> f32 {
    dim::scaled(640.0)
}
fn margin() -> f32 {
    dim::scaled(24.0)
}
/// Recognised hosts listed in the preview; the rest is summed up.
const MAX_PREVIEW_HOSTS: usize = 200;

/// Messages of the dialog.
#[derive(Clone, Debug)]
pub enum Msg {
    Edit(text_editor::Action),
    /// The search text of find and replace.
    Find(String),
    /// The replacement.
    ReplaceWith(String),
    /// "Only at the end".
    AtEnd(bool),
    /// Applies find and replace to the list (when every result is valid).
    ApplyReplace,
    /// Brings back the list as it was before the last replacement.
    UndoReplace,
    /// Which user the hosts without their own get.
    UserMode(UserMode),
    /// The "Other user" field.
    User(String),
    Save(bool),
    Name(String),
    Open,
    Cancel,
}

/// What the app has to do after a message.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Cancel,
    Open(Request),
}

/// Everything needed to open the chosen hosts.
#[derive(Debug, PartialEq)]
pub struct Request {
    /// Group name: the list name, or "Hosts (N)".
    pub name: String,
    /// The hosts, each with the login it is opened with (its own user, else the list's).
    pub hosts: Vec<Host>,
    /// The list to save first, if "Save as host list" is checked.
    pub save: Option<HostList>,
}

/// The user of the hosts without their own `user@host` (the list user, see `ListUser`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UserMode {
    /// ssh decides.
    #[default]
    None,
    /// The login name on this computer.
    Own,
    /// The name in the field.
    Other,
}

impl UserMode {
    /// The mode of a saved list.
    pub fn of(user: &ListUser) -> Self {
        match user {
            ListUser::Unset => Self::None,
            ListUser::Own => Self::Own,
            ListUser::Other(_) => Self::Other,
        }
    }

    /// The three modes with their labels, for a segmented control.
    pub fn options() -> Vec<(Self, String)> {
        vec![
            (Self::None, tr("No user").to_owned()),
            (Self::Own, tr("Own user").to_owned()),
            (Self::Other, tr("Other user").to_owned()),
        ]
    }

    /// The list user for this mode and the "Other user" field.
    pub fn list_user(self, field: &str) -> ListUser {
        match self {
            Self::None => ListUser::Unset,
            Self::Own => ListUser::Own,
            Self::Other => ListUser::Other(field.trim().to_owned()),
        }
    }

    /// The placeholder of the user field: the ssh default, the own login name, or "User name".
    pub fn placeholder(self, own: Option<&str>) -> String {
        match (self, own) {
            (Self::Other, _) => tr("User name").to_owned(),
            (Self::Own, Some(own)) => hosts::printable(own),
            (Self::Own | Self::None, _) => tr("ssh default").to_owned(),
        }
    }

    /// The one-line hint under the user choice.
    pub fn hint(self, own: Option<&str>) -> String {
        match (self, own) {
            (Self::None, _) => tr("Hosts without their own user@host use the ssh default.").to_owned(),
            (Self::Own, Some(own)) => fill(
                tr("Hosts without their own user@host use your login name ({user})."),
                &[("user", &hosts::printable(own))],
            ),
            (Self::Own, None) => tr("Your login name is unknown here; hosts without their own user@host use the ssh default.").to_owned(),
            (Self::Other, _) => tr("Hosts without their own user@host use this user.").to_owned(),
        }
    }
}

/// The fields of the dialog and everything derived from them (no widgets).
#[derive(Clone, Debug, Default)]
pub struct Form {
    text: String,
    parsed: ParsedList,
    /// The find and replace fields, and what they would change (kept up to date: the view
    /// is built many times).
    pub replace: Replace,
    preview: Preview,
    /// Which user the hosts without their own get.
    pub mode: UserMode,
    /// The "Other user" field (kept while another mode is chosen).
    pub user: String,
    /// The login name on this computer (`launch::own_user`; tests pass their own).
    own: Option<String>,
    pub save: bool,
    pub name: String,
    /// Names of the host lists saved when the dialog was opened.
    existing: Vec<String>,
    /// Name of the saved list the dialog was filled from: the group name when the hosts are not saved again.
    group: Option<String>,
}

impl Form {
    /// `own`: the login name on this computer, if known.
    pub fn new(existing: Vec<String>, own: Option<String>) -> Self {
        Self {
            existing,
            own,
            ..Self::default()
        }
    }

    /// New list text: parsed right away.
    pub fn set_text(&mut self, text: String) {
        if text != self.text {
            self.parsed = hosts::parse_list(&text);
            self.text = text;
            self.refresh_preview();
        }
    }

    /// New find and replace fields (each cut to `hostedit::MAX_FIELD_CHARS`).
    pub fn set_replace(&mut self, replace: Replace) {
        self.replace = Replace {
            find: hostedit::cut_field(replace.find),
            with: hostedit::cut_field(replace.with),
            at_end: replace.at_end,
        };
        self.refresh_preview();
    }

    fn refresh_preview(&mut self) {
        self.preview = hostedit::preview(&self.parsed, &self.replace);
    }

    /// What find and replace would change.
    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    /// The list text after find and replace, if it can be applied.
    pub fn replaced_text(&self) -> Option<String> {
        self.preview
            .can_apply()
            .then(|| hostedit::rewritten(&self.parsed, &self.replace))
    }

    /// "No host changes", "1 host changes" or "N hosts change".
    pub fn changes_text(&self) -> String {
        match self.preview.changes.len() {
            0 => tr("No host changes").to_owned(),
            1 => tr("1 host changes").to_owned(),
            count => fill(tr("{count} hosts change"), &[("count", &count.to_string())]),
        }
    }

    #[cfg(test)]
    pub fn parsed(&self) -> &ParsedList {
        &self.parsed
    }

    /// The login name on this computer, if known.
    pub fn own(&self) -> Option<&str> {
        self.own.as_deref()
    }

    /// "N hosts" (valid, without duplicates), or "U of T unique" when duplicates were removed.
    pub fn count_text(&self) -> String {
        unique_text(self.parsed.valid.len(), self.parsed.duplicates)
    }

    /// "Not valid (3): a, -x, …" for the entries that are no host, if any.
    pub fn invalid_text(&self) -> Option<String> {
        let invalid = &self.parsed.invalid;
        if invalid.is_empty() {
            return None;
        }
        let mut shown: Vec<String> = invalid
            .iter()
            .take(MAX_INVALID_SHOWN)
            .map(|token| shown_token(token))
            .collect();
        if invalid.len() > MAX_INVALID_SHOWN {
            shown.push("…".to_owned());
        }
        Some(fill(
            tr("Not valid ({count}): {list}"),
            &[
                ("count", &invalid.len().to_string()),
                ("list", &shown.join(", ")),
            ],
        ))
    }

    /// The list user the mode and the field give.
    pub fn list_user(&self) -> ListUser {
        self.mode.list_user(&self.user)
    }

    /// "Other user" needs a valid name in the field; the other modes are always fine.
    pub fn user_valid(&self) -> bool {
        match self.list_user() {
            ListUser::Other(user) => hosts::validate_user(&user),
            ListUser::Unset | ListUser::Own => true,
        }
    }

    /// The login a recognised host is opened with: its own user, else the list's.
    fn login_of(&self, host: &ParsedHost) -> Option<String> {
        let list = self.list_user();
        host.user
            .as_deref()
            .or_else(|| list.resolve(self.own()))
            .map(str::to_owned)
    }

    /// Whether the list name is acceptable (only matters with "Save as host list").
    pub fn name_valid(&self) -> bool {
        let name = self.name.trim();
        !name.is_empty()
            && name.chars().count() <= MAX_NAME_CHARS
            && !name.chars().any(char::is_control)
    }

    /// A saved list with this name exists and would be replaced.
    pub fn replaces_existing(&self) -> bool {
        self.save
            && self.name_valid()
            && self.existing.iter().any(|known| known == self.name.trim())
    }

    /// "Open" is possible: at least one host, a valid user and, when saving, a valid name.
    pub fn can_open(&self) -> bool {
        !self.parsed.valid.is_empty() && self.user_valid() && (!self.save || self.name_valid())
    }

    /// The request for "Open", or `None` while it is not possible.
    pub fn request(&self) -> Option<Request> {
        if !self.can_open() {
            return None;
        }
        let list_name = self.save.then(|| self.name.trim().to_owned());
        let source = match &list_name {
            Some(name) => SourceId::List(name.clone()),
            None => SourceId::Other {
                id: "pasted".to_owned(),
                label: tr("Pasted").to_owned(),
            },
        };
        let hosts: Vec<Host> = self
            .parsed
            .valid
            .iter()
            .map(|parsed| Host {
                name: parsed.host.clone(),
                user: self.login_of(parsed),
                source: source.clone(),
                connect: Connect::Ssh,
            })
            .collect();
        let save = list_name.as_ref().map(|name| HostList {
            name: name.clone(),
            user: self.list_user(),
            hosts: self
                .parsed
                .valid
                .iter()
                .map(|parsed| ListHost {
                    host: parsed.host.clone(),
                    user: parsed.user.clone(),
                })
                .collect(),
            // A list it replaces keeps its mark (see `lists::add_list_keeping_mark`).
            device_only: false,
        });
        let name = list_name.or_else(|| self.group.clone()).unwrap_or_else(|| {
            fill(
                tr("Hosts ({count})"),
                &[("count", &hosts.len().to_string())],
            )
        });
        Some(Request { name, hosts, save })
    }
}

/// The count of recognised hosts: "No hosts yet", "1 host", "N hosts", or with duplicates
/// "U of T unique" (`total` = unique + duplicates; invalid entries are counted elsewhere).
pub fn unique_text(unique: usize, duplicates: usize) -> String {
    if duplicates > 0 {
        return fill(
            tr("{unique} of {total} unique"),
            &[
                ("unique", &unique.to_string()),
                ("total", &(unique + duplicates).to_string()),
            ],
        );
    }
    match unique {
        0 => tr("No hosts yet").to_owned(),
        1 => tr("1 host").to_owned(),
        count => fill(tr("{count} hosts"), &[("count", &count.to_string())]),
    }
}

/// An invalid entry made safe and short for the hint line.
fn shown_token(token: &str) -> String {
    crate::hosts::printable_max(token, MAX_TOKEN_CHARS)
}

/// Ctrl+Enter opens the hosts (plain Enter is a new line in the list).
pub fn is_open_chord(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Named(Named::Enter)) && modifiers.control() && !modifiers.alt()
}

/// The open dialog.
pub struct State {
    pub form: Form,
    content: text_editor::Content,
    /// The list editor, focused when the dialog opens.
    pub editor_id: iced::widget::Id,
    /// The keyboard focus (which control the ring is on); the list editor first.
    pub focus: focus::Ring,
    /// Widget ids of the text fields (each dialog its own: a focus change reaches every
    /// window).
    user_id: iced::widget::Id,
    name_id: iced::widget::Id,
    find_id: iced::widget::Id,
    with_id: iced::widget::Id,
    /// The list text before the last find and replace (until the list is edited).
    undo: Option<String>,
}

impl State {
    /// `existing`: names of the saved host lists (for the "replaces" hint).
    pub fn new(existing: Vec<String>) -> Self {
        Self {
            form: Form::new(existing, hosts::launch::own_user().map(str::to_owned)),
            content: text_editor::Content::new(),
            editor_id: iced::widget::Id::unique(),
            focus: focus::Ring::starting_at(0),
            user_id: iced::widget::Id::unique(),
            name_id: iced::widget::Id::unique(),
            find_id: iced::widget::Id::unique(),
            with_id: iced::widget::Id::unique(),
            undo: None,
        }
    }

    /// The dialog filled with a saved host list (opening it still needs "Open").
    pub fn with_list(existing: Vec<String>, list: &HostList) -> Self {
        let text = list
            .hosts
            .iter()
            .map(|entry| entry.entry())
            .collect::<Vec<_>>()
            .join("\n");
        let mut state = Self::new(existing);
        state.content = text_editor::Content::with_text(&text);
        state.form.set_text(text);
        state.form.mode = UserMode::of(&list.user);
        state.form.user = list.user.name().unwrap_or_default().to_owned();
        state.form.group =
            Some(crate::palette_entries::plain(&list.name)).filter(|name| !name.is_empty());
        state
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Edit(action) => {
                let edit = action.is_edit();
                self.content.perform(action);
                if edit {
                    self.form.set_text(self.content.text());
                    self.undo = None;
                }
            }
            Msg::Find(find) => self.form.set_replace(Replace {
                find,
                ..self.form.replace.clone()
            }),
            Msg::ReplaceWith(with) => self.form.set_replace(Replace {
                with,
                ..self.form.replace.clone()
            }),
            Msg::AtEnd(at_end) => self.form.set_replace(Replace {
                at_end,
                ..self.form.replace.clone()
            }),
            Msg::ApplyReplace => {
                if let Some(text) = self.form.replaced_text() {
                    self.undo = Some(self.form.text.clone());
                    self.set_list(text);
                    // Both fields are emptied: a second Enter cannot append twice.
                    self.form.set_replace(Replace {
                        at_end: self.form.replace.at_end,
                        ..Replace::default()
                    });
                }
            }
            Msg::UndoReplace => {
                if let Some(text) = self.undo.take() {
                    self.set_list(text);
                }
            }
            Msg::UserMode(mode) => self.form.mode = mode,
            Msg::User(user) => self.form.user = user,
            Msg::Save(save) => self.form.save = save,
            Msg::Name(name) => self.form.name = name,
            Msg::Cancel => return Outcome::Cancel,
            Msg::Open => {
                if let Some(request) = self.form.request() {
                    return Outcome::Open(request);
                }
            }
        }
        Outcome::Nothing
    }

    /// Puts `text` into the list editor (and the form).
    fn set_list(&mut self, text: String) {
        self.content = text_editor::Content::with_text(&text);
        self.form.set_text(text);
    }

    /// Whether "Undo" has something to bring back.
    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    /// Feeds a key to the keyboard focus (Tab, Shift+Tab, Enter and Space on the buttons and the
    /// switch). Returns the message of the activated control and what to do with the iced focus.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        let slots = focus::slots(Scope::HostDialog);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => (
                None,
                self.focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index)),
            ),
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::HostDialog, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }

    /// Gives the iced focus back to the control the focus ring is on (after the question
    /// before closing covered the dialog): its text field, or no text field for a button.
    pub fn refocus(&self) -> Task<Msg> {
        self.refocus_field()
            .map_or_else(focus::release_text, iced::widget::operation::focus)
    }

    /// The text field `refocus` focuses; the list editor before the dialog's first frame.
    fn refocus_field(&self) -> Option<iced::widget::Id> {
        let slots = focus::slots(Scope::HostDialog);
        match self.focus.current().and_then(|index| slots.get(index)) {
            Some(slot) => slot.text.clone(),
            None => Some(self.editor_id.clone()),
        }
    }

    /// Builds the panel once, so the controls register for the keyboard focus (tests).
    #[cfg(test)]
    pub fn rebuild(&self) {
        let _ = self.panel();
    }

    /// The modal dialog over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window| {
            let width = dim::host_list_width().min((window.width - 2.0 * margin()).max(0.0));
            let height = panel_height().min((window.height - 2.0 * margin()).max(0.0));
            let card = overlay::card(self.panel(), CardKind::Dialog, anim)
                .width(Length::Fixed(width))
                .height(Length::Fixed(height));
            // A click beside the card does not cancel, so a pasted list is not lost by accident.
            overlay::modal(card, Place::Center, None, anim)
        })
        .into()
    }

    /// Title, the two columns (pasted list; what was recognised and the fields) and the footer.
    fn panel(&self) -> Element<'_, Msg> {
        // The controls register for the keyboard focus in the order they are built:
        // the list, the user and name fields, the switch and buttons, the close button.
        focus::scoped(Scope::HostDialog, self.focus.shown(), || {
            let columns = row![self.list_column(), self.recognised_column()]
                .spacing(dim::scaled(18.0))
                .height(Length::Fill);
            let footer = self.footer();
            let header = self.header();
            column![
                header,
                overlay::divider(),
                container(columns)
                    .padding([dim::scaled(18.0), dim::scaled(22.0)])
                    .height(Length::Fill),
                overlay::divider(),
                footer,
            ]
            .into()
        })
    }

    fn header(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let heading = column![
            overlay::title_sized(tr("Open hosts"), dim::scaled(17.0)),
            overlay::hint(tr("Paste or type host names: one per line or separated by spaces, tabs, commas or semicolons. user@host keeps its own user.")),
        ]
        .spacing(dim::space_xxs())
        .width(Length::Fill);
        let close = button(
            container(icons::icon(
                Glyph::TabClose,
                t.text_tertiary,
                dim::scaled(13.0),
            ))
            .center(Length::Fill),
        )
        .padding(0)
        .width(Length::Fixed(dim::scaled(30.0)))
        .height(Length::Fixed(dim::scaled(30.0)))
        .on_press(Msg::Cancel)
        .style(theme::button_style(ButtonKind::Secondary));
        let close = focus::control(close, Spec::press(Some(Msg::Cancel)), dim::radius_button());
        let close = tip::tip(
            close,
            tip::with_key("Close", "Escape"),
            tip::Position::Bottom,
        );
        container(
            row![heading, close]
                .spacing(dim::space_l())
                .align_y(iced::Alignment::Center),
        )
        .padding([dim::scaled(18.0), dim::scaled(22.0)])
        .into()
    }

    /// Left: the editor with the pasted text.
    fn list_column(&self) -> Element<'_, Msg> {
        let editor = text_editor(&self.content)
            .id(self.editor_id.clone())
            .placeholder("web01 web02 web03\nroot@db01, db02")
            .on_action(Msg::Edit)
            .height(Length::Fill)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .padding(dim::space_l())
            .style(overlay::editor_style(dim::scaled(10.0)))
            // Ctrl+Enter and Escape are the dialog's (handled by the app), not the editor's.
            .key_binding(|press| {
                if is_open_chord(&press.key, press.modifiers)
                    || matches!(press.key, Key::Named(Named::Escape))
                {
                    return None;
                }
                text_editor::Binding::from_key_press(press)
            });
        let editor = focus::control(
            editor,
            Spec::text(self.editor_id.clone()),
            dim::scaled(10.0),
        );
        column![
            overlay::section_label(tr("Pasted list")),
            editor,
            self.replace_block()
        ]
        .spacing(dim::space_m())
        .width(Length::FillPortion(1))
        .into()
    }

    /// Under the editor: find and replace over the host names.
    fn replace_block(&self) -> Element<'_, Msg> {
        let replace = &self.form.replace;
        let field =
            |placeholder: &str, value: &str, id: &iced::widget::Id, on: fn(String) -> Msg| {
                let input = text_input(placeholder, value)
                    .id(id.clone())
                    .on_input(on)
                    .on_submit(Msg::ApplyReplace)
                    .size(dim::font_ui())
                    .padding(dim::scaled(8.0))
                    .width(Length::FillPortion(1))
                    .style(overlay::input_style(dim::radius_button()));
                focus::control(input, Spec::text(id.clone()), dim::radius_button())
            };
        let find_placeholder = if replace.at_end {
            tr("Find (empty: append)")
        } else {
            tr("Find")
        };
        let fields = row![
            field(find_placeholder, &replace.find, &self.find_id, Msg::Find),
            field(
                tr("Replace with"),
                &replace.with,
                &self.with_id,
                Msg::ReplaceWith
            ),
        ]
        .spacing(dim::scaled(8.0));
        let at_end = focus::control(
            overlay::switch(replace.at_end, tr("Only at the end"), Msg::AtEnd),
            Spec::press(Some(Msg::AtEnd(!replace.at_end))),
            dim::scaled(10.0),
        );
        let undo_message = self.can_undo().then_some(Msg::UndoReplace);
        let undo = focus::control(
            overlay::action(tr("Undo"), ButtonKind::Secondary, undo_message.clone()),
            Spec::press(undo_message),
            dim::radius_button_large(),
        );
        let apply_message = self.form.preview().can_apply().then_some(Msg::ApplyReplace);
        let apply = focus::control(
            overlay::action(tr("Replace"), ButtonKind::Primary, apply_message.clone()),
            Spec::press(apply_message),
            dim::radius_button_large(),
        );
        let buttons = row![at_end, space::horizontal(), undo, apply]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        let mut block = column![
            overlay::section_label(tr("Find and replace")),
            fields,
            buttons
        ]
        .spacing(dim::space_s());
        if replace.is_active() {
            block = block.push(overlay::hint(tr(
                "Replace writes the list one entry per line; comments are removed.",
            )));
        }
        block.into()
    }

    /// The rows of the right column while find and replace is active: each host that
    /// changes, before → after (results that are no host name marked).
    fn change_lines(&self) -> Vec<Element<'_, Msg>> {
        let t = theme::tokens();
        let changes = &self.form.preview().changes;
        let mut lines: Vec<Element<'_, Msg>> = changes
            .iter()
            .take(hostedit::MAX_PREVIEW_ROWS)
            .map(|change| {
                let (after, color) = if change.valid {
                    (change.after.clone(), t.text_icon)
                } else {
                    (
                        fill(
                            tr("{host} (not valid)"),
                            &[("host", &hosts::printable_max(&change.after, 64))],
                        ),
                        t.live_text,
                    )
                };
                let line = |content: String, color| {
                    text(content)
                        .size(dim::font_small())
                        .font(fonts::TERMINAL_FONT)
                        .color(color)
                };
                row![
                    line(change.before.clone(), t.text_secondary),
                    line("→".to_owned(), t.text_tertiary),
                    line(after, color),
                ]
                .spacing(dim::space_s())
                .into()
            })
            .collect();
        if changes.len() > hostedit::MAX_PREVIEW_ROWS {
            lines.push(overlay::hint(fill(
                tr("and {count} more"),
                &[(
                    "count",
                    &(changes.len() - hostedit::MAX_PREVIEW_ROWS).to_string(),
                )],
            )));
        }
        lines
    }

    /// The rows of the right column: the recognised hosts as typed, then the invalid entries.
    fn recognised_lines(&self) -> Vec<Element<'_, Msg>> {
        let t = theme::tokens();
        let form = &self.form;
        let valid = form.parsed.valid.len();
        let mut lines: Vec<Element<'_, Msg>> = form
            .parsed
            .valid
            .iter()
            .take(MAX_PREVIEW_HOSTS)
            .map(|host| {
                let shown = match &host.user {
                    Some(user) => format!("{user}@{}", host.host),
                    None => host.host.clone(),
                };
                text(shown)
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .color(t.text_icon)
                    .into()
            })
            .collect();
        if valid > MAX_PREVIEW_HOSTS {
            lines.push(overlay::hint(fill(
                tr("and {count} more"),
                &[("count", &(valid - MAX_PREVIEW_HOSTS).to_string())],
            )));
        }
        if let Some(invalid) = form.invalid_text() {
            lines.push(overlay::hint_colored(invalid, t.live_text));
        }
        lines
    }

    /// Right: chips with the counts, the recognised hosts (or what find and replace would
    /// change), the user and list name fields.
    fn recognised_column(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let form = &self.form;
        let valid = form.parsed.valid.len();
        let mut chips: Vec<Element<'_, Msg>> = vec![overlay::chip(
            form.count_text(),
            if valid > 0 {
                PillKind::Verdigris
            } else {
                PillKind::Neutral
            },
        )];
        let invalid = form.parsed.invalid.len();
        let replacing = form.replace.is_active();
        if replacing {
            let changes = form.preview().changes.len();
            chips.push(overlay::chip(
                form.changes_text(),
                if changes > 0 {
                    PillKind::Verdigris
                } else {
                    PillKind::Neutral
                },
            ));
            if form.preview().invalid > 0 {
                chips.push(overlay::chip(
                    fill(
                        tr("{count} would not be valid"),
                        &[("count", &form.preview().invalid.to_string())],
                    ),
                    PillKind::Live,
                ));
            }
        } else if invalid > 0 {
            chips.push(overlay::chip(
                fill(tr("{count} invalid"), &[("count", &invalid.to_string())]),
                PillKind::Live,
            ));
        }

        let lines = if replacing {
            self.change_lines()
        } else {
            self.recognised_lines()
        };
        let preview = overlay::inset(
            scrollable(column(lines).spacing(dim::space_s()).width(Length::Fill))
                .direction(theme::scroll_vertical())
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fill)
        .height(Length::Fill);
        let section = if replacing {
            tr("Preview")
        } else {
            tr("Recognized")
        };

        // The user for the hosts without their own: none, the own login name, or the field.
        let other = form.mode == UserMode::Other;
        let modes = segmented_of(UserMode::options(), form.mode, Msg::UserMode);
        let user = text_input(&form.mode.placeholder(form.own()), &form.user)
            .id(self.user_id.clone())
            .on_input_maybe(other.then_some(Msg::User))
            .on_submit(Msg::Open)
            .size(dim::font_ui())
            .padding(dim::scaled(10.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let mut user_slot = Spec::text(self.user_id.clone());
        user_slot.slot.enabled = other;
        let user = focus::control(user, user_slot, dim::radius_button());
        let mut user_notes: Vec<Element<'_, Msg>> = vec![overlay::hint(form.mode.hint(form.own()))];
        if !form.user_valid() {
            user_notes.push(overlay::hint_colored(
                tr("Not a valid user name."),
                t.live_text,
            ));
        }
        let user_block = column![
            row![modes, user]
                .spacing(dim::scaled(10.0))
                .align_y(iced::Alignment::Center),
            column(user_notes).spacing(dim::space_xxs()),
        ]
        .spacing(dim::space_xs());

        // The name only applies with "Save as host list": inert (greyed) without it.
        let name = text_input(tr("List name"), &form.name)
            .id(self.name_id.clone())
            .on_input_maybe(form.save.then_some(Msg::Name))
            .on_submit(Msg::Open)
            .size(dim::font_ui())
            .padding(dim::scaled(10.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let mut name_slot = Spec::text(self.name_id.clone());
        name_slot.slot.enabled = form.save;
        let name = focus::control(name, name_slot, dim::radius_button());

        let mut notes: Vec<Element<'_, Msg>> = Vec::new();
        if form.save {
            if !form.name_valid() {
                notes.push(overlay::hint_colored(
                    tr("Enter a name for the list (up to 100 characters)."),
                    t.live_text,
                ));
            } else if form.replaces_existing() {
                notes.push(overlay::hint_colored(
                    tr("Replaces the existing list with this name."),
                    t.copper_text_strong,
                ));
            }
        }

        column![
            overlay::section_label(section),
            row(chips).spacing(dim::space_s()).wrap(),
            preview,
            overlay::labeled(tr("User"), user_block),
            overlay::labeled(tr("List name"), name),
            column(notes).spacing(dim::space_xxs()),
        ]
        .spacing(dim::space_l())
        .width(Length::FillPortion(1))
        .into()
    }

    fn footer(&self) -> Element<'_, Msg> {
        let form = &self.form;
        let save = focus::control(
            overlay::switch(form.save, tr("Save as host list"), Msg::Save),
            Spec::press(Some(Msg::Save(!form.save))),
            dim::scaled(10.0),
        );
        let cancel = focus::control(
            overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Cancel)),
            Spec::press(Some(Msg::Cancel)),
            dim::radius_button_large(),
        );
        let open_message = form.can_open().then_some(Msg::Open);
        let open = focus::control(
            overlay::action(tr("Open"), ButtonKind::Primary, open_message.clone()),
            Spec::press(open_message),
            dim::radius_button_large(),
        );
        let line = row![
            save,
            overlay::hint(tr("Ctrl+Enter opens, Esc cancels.")),
            space::horizontal(),
            cancel,
            open
        ]
        .spacing(dim::space_xl())
        .align_y(iced::Alignment::Center);
        container(line)
            .padding([dim::scaled(14.0), dim::scaled(22.0)])
            .width(Length::Fill)
            .style(overlay::footer_style(CardKind::Dialog.radius()))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(text: &str) -> Form {
        let mut form = Form::new(vec!["DNS live".to_owned()], Some("tester".to_owned()));
        form.set_text(text.to_owned());
        form
    }

    /// The hosts of a request with their logins.
    fn logins(request: &Request) -> Vec<(&str, Option<&str>)> {
        request
            .hosts
            .iter()
            .map(|host| (host.name.as_str(), host.user.as_deref()))
            .collect()
    }

    #[test]
    fn the_focus_goes_back_to_the_control_the_ring_is_on() {
        let mut state = State::new(Vec::new());
        focus::clear(Scope::HostDialog);
        // Before the first frame: the list editor.
        assert_eq!(state.refocus_field(), Some(state.editor_id.clone()));
        state.rebuild();
        let slots = focus::slots(Scope::HostDialog);
        let at = |id: &iced::widget::Id| {
            slots
                .iter()
                .position(|slot| slot.text.as_ref() == Some(id))
                .expect("a slot for the field")
        };
        assert_eq!(state.refocus_field(), Some(state.editor_id.clone()));
        let user = state.user_id.clone();
        state.focus = focus::Ring::starting_at(at(&user));
        assert_eq!(state.refocus_field(), Some(user));
        // On a button no text field gets the keys.
        let button = slots
            .iter()
            .position(|slot| slot.text.is_none())
            .expect("a button");
        state.focus = focus::Ring::starting_at(button);
        assert_eq!(state.refocus_field(), None);
        focus::clear(Scope::HostDialog);
    }

    #[test]
    fn a_saved_list_fills_the_dialog_but_does_not_open_by_itself() {
        let list = HostList {
            name: "DNS live".into(),
            user: ListUser::Other("root".into()),
            hosts: vec!["dns1".into(), "admin@dns2".into(), "-bad".into()],
            ..HostList::default()
        };
        let mut state = State::with_list(vec!["DNS live".to_owned()], &list);
        assert_eq!(state.form.count_text(), "2 hosts");
        assert_eq!(state.form.mode, UserMode::Other);
        assert_eq!(state.form.user, "root");
        assert!(
            state.form.invalid_text().is_some(),
            "entries that are no host name are shown as invalid"
        );
        // Opening it is the user's step; the group carries the list's name, nothing is saved again.
        let request = state.form.request().expect("can open");
        assert_eq!(request.name, "DNS live");
        assert_eq!(request.save, None);
        assert_eq!(
            logins(&request),
            [("dns1", Some("root")), ("dns2", Some("admin"))]
        );
        assert!(matches!(state.update(Msg::Open), Outcome::Open(_)));
        // A list without a usable name falls back to the count; "own user" comes back as such.
        let nameless = HostList {
            name: "\u{1b}".into(),
            user: ListUser::Own,
            hosts: vec!["a".into(), "b".into()],
            ..HostList::default()
        };
        let state = State::with_list(Vec::new(), &nameless);
        assert_eq!(state.form.mode, UserMode::Own);
        assert_eq!(state.form.request().unwrap().name, "Hosts (2)");
    }

    #[test]
    fn counts_hosts_and_duplicates() {
        let empty = form("");
        assert_eq!(empty.count_text(), "No hosts yet");
        assert_eq!(empty.invalid_text(), None);
        assert_eq!(form("web01").count_text(), "1 host");
        assert_eq!(form("web01 web02 -bad").count_text(), "2 hosts");
        // Duplicates: unique of all valid entries (invalid ones have their own chip).
        let list = form("web01, web02\tweb03;web01\nWEB02 root@db1 -bad");
        assert_eq!(list.count_text(), "4 of 6 unique");
        assert_eq!(form("[::1] ::1").count_text(), "1 of 2 unique");
        assert_eq!(unique_text(22, 2), "22 of 24 unique");
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert_eq!(list.count_text(), "4 von 6 eindeutig");
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn invalid_entries_are_listed_capped_and_printable() {
        assert_eq!(
            form("ok -x host:22 ok2").invalid_text().as_deref(),
            Some("Not valid (2): -x, host:22")
        );
        let many = form("-1 -2 -3 -4 -5 -6 -7 -8 fine");
        assert_eq!(
            many.invalid_text().as_deref(),
            Some("Not valid (8): -1, -2, -3, -4, -5, -6, …")
        );
        assert_eq!(many.count_text(), "1 host");
        let long = format!("-{}", "y".repeat(40));
        let text = form(&format!("{long} bad\u{1b}x")).invalid_text().unwrap();
        assert!(text.contains(&format!("-{}…", "y".repeat(23))), "{text}");
        assert!(text.contains("bad?x") && !text.contains('\u{1b}'), "{text}");
    }

    #[test]
    fn open_needs_hosts_and_a_valid_user() {
        let mut list = form("");
        assert!(!list.can_open(), "no hosts");
        list.set_text("web01 -bad".to_owned());
        assert!(list.can_open(), "invalid entries alone do not block");
        // The field only counts for "Other user".
        list.user = "-oProxyCommand=x".to_owned();
        for mode in [UserMode::None, UserMode::Own] {
            list.mode = mode;
            assert!(list.user_valid() && list.can_open(), "{mode:?}");
        }
        list.mode = UserMode::Other;
        for bad in [
            "-oProxyCommand=x",
            "a b",
            "root;id",
            "x".repeat(65).as_str(),
            "",
            "  ",
        ] {
            list.user = bad.to_owned();
            assert!(
                !list.user_valid() && !list.can_open() && list.request().is_none(),
                "{bad:?}"
            );
        }
        for good in ["root", " deploy "] {
            list.user = good.to_owned();
            assert!(list.user_valid() && list.can_open(), "{good:?}");
        }
    }

    #[test]
    fn the_user_mode_gives_the_hosts_without_their_own_user_a_login() {
        let mut list = form("web01 root@db1");
        list.user = " deploy ".to_owned();
        let cases = [
            (UserMode::None, None),
            (UserMode::Own, Some("tester")),
            (UserMode::Other, Some("deploy")),
        ];
        for (mode, login) in cases {
            list.mode = mode;
            assert_eq!(
                logins(&list.request().unwrap()),
                [("web01", login), ("db1", Some("root"))],
                "{mode:?}"
            );
        }
        // The own login name unknown here: no user, and the hint says so.
        let mut unknown = Form::new(Vec::new(), None);
        unknown.set_text("web01".to_owned());
        unknown.mode = UserMode::Own;
        assert!(unknown.can_open());
        assert_eq!(logins(&unknown.request().unwrap()), [("web01", None)]);
        assert!(UserMode::Own.hint(None).contains("unknown"));
        assert!(UserMode::Own.hint(Some("tester")).contains("(tester)"));
        assert_eq!(UserMode::Own.placeholder(Some("tester")), "tester");
        assert_eq!(UserMode::Own.placeholder(None), "ssh default");
        assert_eq!(UserMode::Other.placeholder(Some("x")), "User name");
        // Switching the mode keeps the typed name.
        let mut state = State::new(Vec::new());
        let _ = state.update(Msg::UserMode(UserMode::Other));
        let _ = state.update(Msg::User("ops".into()));
        let _ = state.update(Msg::UserMode(UserMode::Own));
        let _ = state.update(Msg::UserMode(UserMode::Other));
        assert_eq!(state.form.user, "ops");
        assert_eq!(state.form.list_user(), ListUser::Other("ops".into()));
    }

    #[test]
    fn saving_needs_a_name() {
        let mut list = form("web01");
        list.save = true;
        for bad in ["", "   ", "x".repeat(MAX_NAME_CHARS + 1).as_str(), "a\tb"] {
            list.name = bad.to_owned();
            assert!(!list.name_valid() && !list.can_open(), "{bad:?}");
        }
        list.name = "x".repeat(MAX_NAME_CHARS);
        assert!(list.can_open());
        // Without saving the name does not matter.
        list.save = false;
        list.name.clear();
        assert!(list.can_open());
    }

    #[test]
    fn replacing_an_existing_list_is_noticed() {
        let mut list = form("web01");
        list.name = " DNS live ".to_owned();
        assert!(!list.replaces_existing(), "only when saving");
        list.save = true;
        assert!(list.replaces_existing());
        list.name = "DNS test".to_owned();
        assert!(!list.replaces_existing());
    }

    #[test]
    fn request_without_saving() {
        let list = form("web01 root@db1 web01");
        let request = list.request().unwrap();
        assert_eq!(request.name, "Hosts (2)");
        assert_eq!(request.save, None);
        let pasted = SourceId::Other {
            id: "pasted".to_owned(),
            label: "Pasted".to_owned(),
        };
        assert_eq!(
            request.hosts,
            [
                Host {
                    name: "web01".into(),
                    user: None,
                    source: pasted.clone(),
                    connect: Connect::Ssh
                },
                Host {
                    name: "db1".into(),
                    user: Some("root".into()),
                    source: pasted,
                    connect: Connect::Ssh
                },
            ]
        );
    }

    #[test]
    fn saving_keeps_the_mode_and_the_hosts_own_users() {
        let mut list = form("dns-live-01 admin@dns-live-02");
        list.save = true;
        list.name = " DNS live ".to_owned();
        list.mode = UserMode::Other;
        list.user = "root".to_owned();
        let request = list.request().unwrap();
        assert_eq!(request.name, "DNS live");
        assert!(request
            .hosts
            .iter()
            .all(|host| host.source == SourceId::List("DNS live".into())));
        assert_eq!(
            request.save,
            Some(HostList {
                name: "DNS live".into(),
                user: ListUser::Other("root".into()),
                hosts: vec!["dns-live-01".into(), "admin@dns-live-02".into()],
                ..HostList::default()
            })
        );
        // "Own user" is saved as the mode, not as the name of this computer's user.
        list.mode = UserMode::Own;
        assert_eq!(request_user(&list), ListUser::Own);
        list.mode = UserMode::None;
        assert_eq!(request_user(&list), ListUser::Unset);
        // What is saved fills the dialog again the same way.
        list.mode = UserMode::Other;
        let saved = list.request().unwrap().save.unwrap();
        let again = State::with_list(Vec::new(), &saved);
        assert_eq!(again.form.list_user(), saved.user);
        assert_eq!(again.form.text, "dns-live-01\nadmin@dns-live-02");
    }

    fn request_user(list: &Form) -> ListUser {
        list.request().unwrap().save.unwrap().user
    }

    #[test]
    fn dialog_messages() {
        let mut state = State::new(Vec::new());
        assert_eq!(
            state.update(Msg::Open),
            Outcome::Nothing,
            "nothing to open yet"
        );
        let paste = text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(
            "web01\nweb02".to_owned(),
        )));
        assert_eq!(state.update(Msg::Edit(paste)), Outcome::Nothing);
        assert_eq!(state.form.count_text(), "2 hosts");
        assert_eq!(
            state.update(Msg::UserMode(UserMode::Other)),
            Outcome::Nothing
        );
        assert_eq!(state.update(Msg::User("-x".into())), Outcome::Nothing);
        assert_eq!(state.update(Msg::Open), Outcome::Nothing, "invalid user");
        let _ = state.update(Msg::User("deploy".into()));
        let _ = state.update(Msg::Save(true));
        assert_eq!(
            state.update(Msg::Open),
            Outcome::Nothing,
            "a name is required"
        );
        let _ = state.update(Msg::Name("web".into()));
        let Outcome::Open(request) = state.update(Msg::Open) else {
            panic!("should open")
        };
        assert_eq!(request.name, "web");
        assert_eq!(
            logins(&request),
            [("web01", Some("deploy")), ("web02", Some("deploy"))]
        );
        assert_eq!(state.update(Msg::Cancel), Outcome::Cancel);
    }

    #[test]
    fn open_chord() {
        assert!(is_open_chord(&Key::Named(Named::Enter), Modifiers::CTRL));
        assert!(is_open_chord(
            &Key::Named(Named::Enter),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(!is_open_chord(
            &Key::Named(Named::Enter),
            Modifiers::empty()
        ));
        assert!(!is_open_chord(
            &Key::Named(Named::Enter),
            Modifiers::CTRL | Modifiers::ALT
        ));
        assert!(!is_open_chord(&Key::Character("j".into()), Modifiers::CTRL));
    }

    fn tab(state: &mut State, modifiers: Modifiers) -> (Option<Msg>, Option<usize>) {
        state.rebuild();
        let (message, _) = state.key(&Key::Named(Named::Tab), modifiers);
        (message, state.focus.current())
    }

    // The ring: 0 editor, 1 find, 2 replace with, 3 "Only at the end", 4 Undo, 5 Replace,
    // 6–8 the user modes (one stop), 9 the "Other user" field, 10 the list name, 11 the switch,
    // 12 Cancel, 13 Open, 14 close.
    const AT_END: usize = 3;
    const UNDO: usize = 4;
    const REPLACE: usize = 5;
    const MODES: usize = 6;
    const USER: usize = 9;
    const NAME: usize = 10;
    const SWITCH: usize = 11;
    const CANCEL: usize = 12;
    const OPEN: usize = 13;
    const CLOSE: usize = 14;

    #[test]
    fn tab_goes_through_the_fields_the_switch_and_the_buttons_and_wraps() {
        let mut state = State::new(Vec::new());
        state.rebuild();
        let slots = focus::slots(Scope::HostDialog);
        assert_eq!(slots.len(), 15);
        assert_eq!(slots[0].kind, focus::Kind::Text);
        assert_eq!(slots[0].text, Some(state.editor_id.clone()));
        assert_eq!(slots[1].text, Some(state.find_id.clone()));
        assert_eq!(slots[2].text, Some(state.with_id.clone()));
        assert!(
            !slots[UNDO].enabled && !slots[REPLACE].enabled,
            "nothing to undo or replace"
        );
        assert!(slots[MODES..MODES + 3]
            .iter()
            .all(|slot| slot.kind == focus::Kind::Radio));
        assert!(
            !slots[USER].enabled,
            "the user field is inert without 'Other user'"
        );
        assert!(
            !slots[NAME].enabled,
            "the list name is inert without 'Save as host list'"
        );
        assert!(!slots[OPEN].enabled, "Open needs hosts");
        assert_eq!(
            state.focus.current(),
            Some(0),
            "the list editor has the focus when the dialog opens"
        );

        let order: Vec<_> = (0..7)
            .map(|_| tab(&mut state, Modifiers::empty()).1.unwrap())
            .collect();
        assert_eq!(
            order,
            [1, 2, AT_END, MODES, SWITCH, CANCEL, CLOSE],
            "disabled controls and the other modes are skipped"
        );
        assert_eq!(tab(&mut state, Modifiers::empty()).1, Some(0), "wraps");
        assert_eq!(
            tab(&mut state, Modifiers::SHIFT).1,
            Some(CLOSE),
            "Shift+Tab goes backwards"
        );

        // With hosts, something to replace and undo, "Other user" and 'Save' on, everything
        // can be reached.
        state.form.set_text("web01 web02".to_owned());
        let _ = state.update(Msg::Find("web".to_owned()));
        let _ = state.update(Msg::ReplaceWith("app".to_owned()));
        let _ = state.update(Msg::ApplyReplace);
        let _ = state.update(Msg::Find("app".to_owned()));
        let _ = state.update(Msg::UserMode(UserMode::Other));
        let _ = state.update(Msg::User("root".to_owned()));
        let _ = state.update(Msg::Save(true));
        let _ = state.update(Msg::Name("My list".to_owned()));
        state.rebuild();
        let slots = focus::slots(Scope::HostDialog);
        assert!(slots.iter().all(|slot| slot.enabled));
        state.focus.reset();
        let order: Vec<_> = (0..13)
            .map(|_| tab(&mut state, Modifiers::empty()).1.unwrap())
            .collect();
        assert_eq!(
            order,
            [
                0,
                1,
                2,
                AT_END,
                UNDO,
                REPLACE,
                MODES + 2,
                USER,
                NAME,
                SWITCH,
                CANCEL,
                OPEN,
                CLOSE
            ]
        );
    }

    #[test]
    fn find_and_replace_previews_applies_and_undoes() {
        let mut state = State::new(Vec::new());
        state.set_list("web01 # main\nroot@WEB02 db1 -bad".to_owned());
        // The preview follows the fields.
        let _ = state.update(Msg::Find("web".into()));
        assert_eq!(state.form.preview().changes.len(), 2);
        assert_eq!(state.form.changes_text(), "2 hosts change");
        let _ = state.update(Msg::ReplaceWith("-app".into()));
        assert_eq!(state.form.preview().invalid, 2);
        // Refused while a result would not be valid, or nothing changes.
        let before = state.form.text.clone();
        let _ = state.update(Msg::ApplyReplace);
        assert_eq!(state.form.text, before);
        assert!(!state.can_undo());
        let _ = state.update(Msg::Find("nothing".into()));
        assert_eq!(state.form.changes_text(), "No host changes");
        let _ = state.update(Msg::ApplyReplace);
        assert_eq!(state.form.text, before);
        // Applied (Enter in a field sends the same message): fields emptied, Undo possible.
        let _ = state.update(Msg::Find("WEB".into()));
        let _ = state.update(Msg::ReplaceWith("app".into()));
        assert_eq!(state.form.changes_text(), "2 hosts change");
        let _ = state.update(Msg::ApplyReplace);
        assert_eq!(state.form.text, "app01\nroot@app02\ndb1\n-bad");
        assert_eq!(state.content.text().trim_end(), state.form.text);
        assert_eq!(state.form.replace, Replace::default());
        assert!(state.can_undo());
        let _ = state.update(Msg::UndoReplace);
        assert_eq!(state.form.text, before);
        assert!(!state.can_undo());
        // Appending with "only at the end"; the switch stays, a second Enter does nothing.
        let _ = state.update(Msg::AtEnd(true));
        let _ = state.update(Msg::ReplaceWith(".lan".into()));
        assert_eq!(state.form.changes_text(), "3 hosts change");
        let _ = state.update(Msg::ApplyReplace);
        assert_eq!(state.form.text, "web01.lan\nroot@WEB02.lan\ndb1.lan\n-bad");
        assert!(state.form.replace.at_end);
        let _ = state.update(Msg::ApplyReplace);
        assert_eq!(state.form.text, "web01.lan\nroot@WEB02.lan\ndb1.lan\n-bad");
        // Editing the list forgets what Undo would bring back.
        assert!(state.can_undo());
        let typed = text_editor::Action::Edit(text_editor::Edit::Insert('x'));
        let _ = state.update(Msg::Edit(typed));
        assert!(!state.can_undo());
        // New duplicates show in the count.
        state.set_list("web01.a web01.b".to_owned());
        let _ = state.update(Msg::Find(".a".into()));
        let _ = state.update(Msg::ApplyReplace);
        let _ = state.update(Msg::Find(".b".into()));
        let _ = state.update(Msg::ApplyReplace);
        assert_eq!(state.form.count_text(), "1 of 2 unique");
        // Long input is cut.
        let _ = state.update(Msg::Find("y".repeat(400)));
        assert_eq!(state.form.replace.find.len(), hostedit::MAX_FIELD_CHARS);
    }

    #[test]
    fn the_arrow_keys_choose_the_user_mode() {
        let mut state = State::new(Vec::new());
        state.rebuild();
        state.focus.set(MODES, &focus::slots(Scope::HostDialog));
        let (message, _) = state.key(&Key::Named(Named::ArrowRight), Modifiers::empty());
        let Some(message) = message else {
            panic!("the arrow chooses the next mode")
        };
        assert!(matches!(message, Msg::UserMode(UserMode::Own)));
        let _ = state.update(message);
        assert_eq!(state.form.mode, UserMode::Own);
    }

    #[test]
    fn enter_and_space_press_the_focused_button_or_flip_the_switch() {
        let mut state = State::new(Vec::new());
        state.form.set_text("web01".to_owned());
        state.rebuild();
        // The switch.
        state.focus.set(SWITCH, &focus::slots(Scope::HostDialog));
        let (message, _) = state.key(&Key::Named(Named::Space), Modifiers::empty());
        assert!(matches!(message, Some(Msg::Save(true))));
        let _ = state.update(Msg::Save(true));
        state.rebuild();
        let (message, _) = state.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert!(
            matches!(message, Some(Msg::Save(false))),
            "the switch now turns off"
        );
        let _ = state.update(Msg::Save(false));
        state.rebuild();
        // Cancel and Open.
        state.focus.set(CANCEL, &focus::slots(Scope::HostDialog));
        let (message, _) = state.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert!(matches!(message, Some(Msg::Cancel)));
        state.focus.set(OPEN, &focus::slots(Scope::HostDialog));
        let (message, _) = state.key(&Key::Named(Named::Space), Modifiers::empty());
        assert!(matches!(message, Some(Msg::Open)));
        // The text fields keep Enter and Space to themselves.
        state.focus.set(0, &focus::slots(Scope::HostDialog));
        assert!(state
            .key(&Key::Named(Named::Enter), Modifiers::empty())
            .0
            .is_none());
        assert!(state
            .key(&Key::Named(Named::Space), Modifiers::empty())
            .0
            .is_none());
    }

    #[test]
    fn the_dialog_builds_with_the_ring_in_every_scheme_and_scales() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                theme::dim::with_ui_scale(scale, || {
                    let mut state = State::new(Vec::new());
                    state.form.set_text("web01, -bad web01".to_owned());
                    state.form.mode = UserMode::Other;
                    if scale == 200 {
                        // With the preview of find and replace (one result not valid).
                        let _ = state.update(Msg::Find("0".into()));
                        let _ = state.update(Msg::ReplaceWith("..".into()));
                    }
                    state.rebuild();
                    let slots = focus::slots(Scope::HostDialog);
                    for index in 0..slots.len() {
                        state.focus.set(index, &slots);
                        state.rebuild();
                        let _ = state.view(1.0);
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        // In German, with every user mode.
        crate::i18n::set_language(crate::i18n::Lang::De);
        for mode in [UserMode::None, UserMode::Own, UserMode::Other] {
            let mut state = State::new(Vec::new());
            state.form.mode = mode;
            state.set_list("web01 web02".to_owned());
            let _ = state.update(Msg::Find("web".into()));
            state.rebuild();
            let _ = state.view(1.0);
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
