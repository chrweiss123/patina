// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Open hosts" dialog: paste any list of host names, see what was
//! recognised, optionally save it as a host list and open the hosts.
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
use crate::hosts::lists::{HostList, ListUser, MAX_NAME_CHARS};
use crate::hosts::{self, Connect, Host, ParsedList, SourceId};
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind, Place};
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
    pub hosts: Vec<Host>,
    /// The user field (trimmed); `None` keeps each host's own user.
    pub user: Option<String>,
    /// The list to save first, if "Save as host list" is checked.
    pub save: Option<HostList>,
}

/// The fields of the dialog and everything derived from them (no widgets).
#[derive(Clone, Debug, Default)]
pub struct Form {
    text: String,
    parsed: ParsedList,
    pub user: String,
    pub save: bool,
    pub name: String,
    /// Names of the host lists saved when the dialog was opened.
    existing: Vec<String>,
    /// Name of the saved list the dialog was filled from: the group name when the hosts are not saved again.
    group: Option<String>,
}

impl Form {
    pub fn new(existing: Vec<String>) -> Self {
        Self {
            existing,
            ..Self::default()
        }
    }

    /// New list text: parsed right away.
    pub fn set_text(&mut self, text: String) {
        if text != self.text {
            self.parsed = hosts::parse_list(&text);
            self.text = text;
        }
    }

    #[cfg(test)]
    pub fn parsed(&self) -> &ParsedList {
        &self.parsed
    }

    /// "N hosts" (valid, without duplicates).
    pub fn count_text(&self) -> String {
        match self.parsed.valid.len() {
            0 => tr("No hosts yet").to_owned(),
            1 => tr("1 host").to_owned(),
            count => fill(tr("{count} hosts"), &[("count", &count.to_string())]),
        }
    }

    /// "M duplicates removed", if there were any.
    pub fn duplicates_text(&self) -> Option<String> {
        match self.parsed.duplicates {
            0 => None,
            1 => Some(tr("1 duplicate removed").to_owned()),
            count => Some(fill(
                tr("{count} duplicates removed"),
                &[("count", &count.to_string())],
            )),
        }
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

    /// The user field, trimmed; `None` when empty.
    fn user_field(&self) -> Option<&str> {
        Some(self.user.trim()).filter(|user| !user.is_empty())
    }

    /// An empty user field is fine (ssh default); anything else must be a valid user.
    pub fn user_valid(&self) -> bool {
        self.user_field().is_none_or(hosts::validate_user)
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

    /// The user stored with a saved list: the user field, or the user all
    /// `user@host` entries share; `None` otherwise.
    fn list_user(&self) -> Option<String> {
        if let Some(user) = self.user_field() {
            return Some(user.to_owned());
        }
        let mut users = self.parsed.valid.iter().map(|host| host.user.as_deref());
        let first = users.next().flatten()?;
        users
            .all(|user| user == Some(first))
            .then(|| first.to_owned())
    }

    /// Saving would drop users given as `user@host` (they differ, or some hosts have none).
    pub fn users_lost(&self) -> bool {
        self.save
            && self.parsed.valid.iter().any(|host| host.user.is_some())
            && self.list_user().is_none()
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
                user: parsed.user.clone(),
                source: source.clone(),
                connect: Connect::Ssh,
            })
            .collect();
        let save = list_name.as_ref().map(|name| HostList {
            name: name.clone(),
            user: self.list_user().map_or(ListUser::Unset, ListUser::Other),
            hosts: self
                .parsed
                .valid
                .iter()
                .map(|parsed| parsed.host.as_str().into())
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
        Some(Request {
            name,
            hosts,
            user: self.user_field().map(str::to_owned),
            save,
        })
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
    /// Widget ids of the two text fields (each dialog its own: a focus change reaches every
    /// window).
    user_id: iced::widget::Id,
    name_id: iced::widget::Id,
}

impl State {
    /// `existing`: names of the saved host lists (for the "replaces" hint).
    pub fn new(existing: Vec<String>) -> Self {
        Self {
            form: Form::new(existing),
            content: text_editor::Content::new(),
            editor_id: iced::widget::Id::unique(),
            focus: focus::Ring::starting_at(0),
            user_id: iced::widget::Id::unique(),
            name_id: iced::widget::Id::unique(),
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
                }
            }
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
        column![overlay::section_label(tr("Pasted list")), editor]
            .spacing(dim::space_m())
            .width(Length::FillPortion(1))
            .into()
    }

    /// Right: chips with the counts, the recognised hosts, the user and list name fields.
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
        if let Some(duplicates) = form.duplicates_text() {
            chips.push(overlay::chip(duplicates, PillKind::Neutral));
        }
        let invalid = form.parsed.invalid.len();
        if invalid > 0 {
            chips.push(overlay::chip(
                fill(tr("{count} invalid"), &[("count", &invalid.to_string())]),
                PillKind::Live,
            ));
        }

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
        let preview = overlay::inset(
            scrollable(column(lines).spacing(dim::space_s()).width(Length::Fill))
                .direction(theme::scroll_vertical())
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fill)
        .height(Length::Fill);

        let user = text_input(tr("ssh default"), &form.user)
            .id(self.user_id.clone())
            .on_input(Msg::User)
            .on_submit(Msg::Open)
            .size(dim::font_ui())
            .padding(dim::scaled(10.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let user = focus::control(user, Spec::text(self.user_id.clone()), dim::radius_button());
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
        let fields = row![
            overlay::labeled(tr("User"), user),
            overlay::labeled(tr("List name"), name)
        ]
        .spacing(dim::scaled(10.0));

        let mut notes: Vec<Element<'_, Msg>> = vec![overlay::hint(tr(
            "Overrides the user of every host. Empty: user@host or the ssh default.",
        ))];
        if !form.user_valid() {
            notes.push(overlay::hint_colored(
                tr("Not a valid user name."),
                t.live_text,
            ));
        }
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
            if form.users_lost() {
                notes.push(overlay::hint(tr("The list keeps one user for all hosts; users from user@host entries are not saved.")));
            }
        }

        column![
            overlay::section_label(tr("Recognized")),
            row(chips).spacing(dim::space_s()).wrap(),
            preview,
            fields,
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
        let mut form = Form::new(vec!["DNS live".to_owned()]);
        form.set_text(text.to_owned());
        form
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
            hosts: vec!["dns1".into(), "dns2".into(), "-bad".into()],
            ..HostList::default()
        };
        let mut state = State::with_list(vec!["DNS live".to_owned()], &list);
        assert_eq!(state.form.count_text(), "2 hosts");
        assert_eq!(state.form.user, "root");
        assert!(
            state.form.invalid_text().is_some(),
            "entries that are no host name are shown as invalid"
        );
        // Opening it is the user's step; the group carries the list's name, nothing is saved again.
        let request = state.form.request().expect("can open");
        assert_eq!(request.name, "DNS live");
        assert_eq!(request.user.as_deref(), Some("root"));
        assert_eq!(request.save, None);
        assert_eq!(
            request
                .hosts
                .iter()
                .map(|host| host.name.as_str())
                .collect::<Vec<_>>(),
            ["dns1", "dns2"]
        );
        assert!(matches!(state.update(Msg::Open), Outcome::Open(_)));
        // A list without a usable name falls back to the count.
        let nameless = HostList {
            name: "\u{1b}".into(),
            user: ListUser::Unset,
            hosts: vec!["a".into(), "b".into()],
            ..HostList::default()
        };
        assert_eq!(
            State::with_list(Vec::new(), &nameless)
                .form
                .request()
                .unwrap()
                .name,
            "Hosts (2)"
        );
    }

    #[test]
    fn counts_hosts_and_duplicates() {
        let empty = form("");
        assert_eq!(empty.count_text(), "No hosts yet");
        assert_eq!(empty.duplicates_text(), None);
        assert_eq!(empty.invalid_text(), None);
        assert_eq!(form("web01").count_text(), "1 host");
        let list = form("web01, web02\tweb03;web01\nWEB02 root@db1");
        assert_eq!(list.count_text(), "4 hosts");
        assert_eq!(
            list.duplicates_text().as_deref(),
            Some("2 duplicates removed")
        );
        assert_eq!(
            form("a a").duplicates_text().as_deref(),
            Some("1 duplicate removed")
        );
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
        for bad in [
            "-oProxyCommand=x",
            "a b",
            "root;id",
            "x".repeat(65).as_str(),
        ] {
            list.user = bad.to_owned();
            assert!(
                !list.user_valid() && !list.can_open() && list.request().is_none(),
                "{bad}"
            );
        }
        for good in ["", "  ", "root", " deploy "] {
            list.user = good.to_owned();
            assert!(list.user_valid() && list.can_open(), "{good:?}");
        }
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
        let mut list = form("web01 root@db1 web01");
        list.user = "  ".to_owned();
        let request = list.request().unwrap();
        assert_eq!(request.name, "Hosts (2)");
        assert_eq!(request.user, None);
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
        list.user = " admin ".to_owned();
        assert_eq!(list.request().unwrap().user.as_deref(), Some("admin"));
    }

    #[test]
    fn request_with_saving() {
        let mut list = form("dns-live-01 dns-live-02");
        list.save = true;
        list.name = " DNS live ".to_owned();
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
                hosts: vec!["dns-live-01".into(), "dns-live-02".into()],
                ..HostList::default()
            })
        );
        assert!(!list.users_lost());
    }

    #[test]
    fn saved_lists_keep_one_user() {
        let mut list = form("root@a root@b");
        list.save = true;
        list.name = "x".to_owned();
        // All entries share a user: it becomes the list's user.
        assert_eq!(
            list.request().unwrap().save.unwrap().user.name(),
            Some("root")
        );
        assert!(!list.users_lost());
        // Mixed users (or some without): they cannot be kept.
        list.set_text("root@a b".to_owned());
        assert_eq!(list.request().unwrap().save.unwrap().user, ListUser::Unset);
        assert!(list.users_lost());
        list.set_text("root@a admin@b".to_owned());
        assert!(list.users_lost());
        // The user field wins and is saved.
        list.user = "deploy".to_owned();
        assert_eq!(
            list.request().unwrap().save.unwrap().user.name(),
            Some("deploy")
        );
        assert!(!list.users_lost());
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
        assert_eq!(state.update(Msg::User("-x".into())), Outcome::Nothing);
        assert_eq!(state.update(Msg::Open), Outcome::Nothing, "invalid user");
        let _ = state.update(Msg::User(String::new()));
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
        assert_eq!(request.hosts.len(), 2);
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

    #[test]
    fn tab_goes_through_the_fields_the_switch_and_the_buttons_and_wraps() {
        let mut state = State::new(Vec::new());
        state.rebuild();
        let slots = focus::slots(Scope::HostDialog);
        // Editor, user, list name, switch, Cancel, Open, close.
        assert_eq!(slots.len(), 7);
        assert_eq!(slots[0].kind, focus::Kind::Text);
        assert_eq!(slots[0].text, Some(state.editor_id.clone()));
        assert!(
            !slots[2].enabled,
            "the list name is inert without 'Save as host list'"
        );
        assert!(!slots[5].enabled, "Open needs hosts");
        assert_eq!(
            state.focus.current(),
            Some(0),
            "the list editor has the focus when the dialog opens"
        );

        let order: Vec<_> = (0..4)
            .map(|_| tab(&mut state, Modifiers::empty()).1.unwrap())
            .collect();
        assert_eq!(order, [1, 3, 4, 6], "disabled controls are skipped");
        assert_eq!(tab(&mut state, Modifiers::empty()).1, Some(0), "wraps");
        assert_eq!(
            tab(&mut state, Modifiers::SHIFT).1,
            Some(6),
            "Shift+Tab goes backwards"
        );

        // With hosts and 'Save' on, everything can be reached.
        let _ = state.update(Msg::Save(true));
        let _ = state.update(Msg::Name("My list".to_owned()));
        state.form.set_text("web01 web02".to_owned());
        state.rebuild();
        let slots = focus::slots(Scope::HostDialog);
        assert!(slots.iter().all(|slot| slot.enabled));
        state.focus.reset();
        let order: Vec<_> = (0..7)
            .map(|_| tab(&mut state, Modifiers::empty()).1.unwrap())
            .collect();
        assert_eq!(order, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn enter_and_space_press_the_focused_button_or_flip_the_switch() {
        let mut state = State::new(Vec::new());
        state.form.set_text("web01".to_owned());
        state.rebuild();
        // The switch.
        state.focus.set(3, &focus::slots(Scope::HostDialog));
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
        state.focus.set(4, &focus::slots(Scope::HostDialog));
        let (message, _) = state.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert!(matches!(message, Some(Msg::Cancel)));
        state.focus.set(5, &focus::slots(Scope::HostDialog));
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
                    state.form.set_text("web01, -bad".to_owned());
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
    }
}
