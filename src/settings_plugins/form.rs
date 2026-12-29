// SPDX-License-Identifier: GPL-3.0-or-later
//! The page of one plugin on the Plugins page: a control for each of its settings fields (the
//! manifest's `[[setting]]` tables), its tokens, and [Reset to defaults] [Cancel] [Save].
//!
//! What is typed stays in the [`Form`] until "Save"; every field is checked as it is typed, and
//! "Save" stays off while one is not valid. The application checks the values again before it
//! saves them (`plugin_app.rs`).

use crate::present_view::{text, text_input};
use std::collections::BTreeMap;

use iced::widget::{button, column, container, row, space, text_editor};
use iced::{Alignment, Element, Length};

use super::{action_button, head, msg, token_rows, Msg, Request, Row, State};
use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::{language, tr};
use crate::overlay;
use crate::plugin::settings::{self, Invalid, Kind, SettingDef, Value, Values, MAX_SETTINGS_V4};
use crate::settings_pages::{
    choice_pick, error_hint, muted, note_hint, section, segmented_of, setting, stepper,
    switch_with, text_area,
};
use crate::settings_ui::Message;
use crate::theme::{self, dim, ButtonKind};

/// The keyboard ids of the fields, by position in the manifest (focus ids are `'static`).
pub const FIELD_IDS: [&str; MAX_SETTINGS_V4] = [
    "plugin-setting-0",
    "plugin-setting-1",
    "plugin-setting-2",
    "plugin-setting-3",
    "plugin-setting-4",
    "plugin-setting-5",
    "plugin-setting-6",
    "plugin-setting-7",
    "plugin-setting-8",
    "plugin-setting-9",
    "plugin-setting-10",
    "plugin-setting-11",
    "plugin-setting-12",
    "plugin-setting-13",
    "plugin-setting-14",
    "plugin-setting-15",
    "plugin-setting-16",
    "plugin-setting-17",
    "plugin-setting-18",
    "plugin-setting-19",
    "plugin-setting-20",
    "plugin-setting-21",
    "plugin-setting-22",
    "plugin-setting-23",
    "plugin-setting-24",
    "plugin-setting-25",
    "plugin-setting-26",
    "plugin-setting-27",
    "plugin-setting-28",
    "plugin-setting-29",
    "plugin-setting-30",
    "plugin-setting-31",
    "plugin-setting-32",
    "plugin-setting-33",
    "plugin-setting-34",
    "plugin-setting-35",
    "plugin-setting-36",
    "plugin-setting-37",
    "plugin-setting-38",
    "plugin-setting-39",
    "plugin-setting-40",
    "plugin-setting-41",
    "plugin-setting-42",
    "plugin-setting-43",
    "plugin-setting-44",
    "plugin-setting-45",
    "plugin-setting-46",
    "plugin-setting-47",
    "plugin-setting-48",
    "plugin-setting-49",
    "plugin-setting-50",
    "plugin-setting-51",
    "plugin-setting-52",
    "plugin-setting-53",
    "plugin-setting-54",
    "plugin-setting-55",
    "plugin-setting-56",
    "plugin-setting-57",
    "plugin-setting-58",
    "plugin-setting-59",
    "plugin-setting-60",
    "plugin-setting-61",
    "plugin-setting-62",
    "plugin-setting-63",
];

/// Choices up to this many are a segmented control, more a pick list.
const SEGMENTS_MAX: usize = 4;
/// Choices with colour dots (API 5) up to this many are segments, more a pick list.
const DOT_SEGMENTS_MAX: usize = 6;
/// The page's content from this width on shows the cards of the sections in two columns.
pub const TWO_COLUMNS_FROM: f32 = 760.0;
/// The widest a group of chips of a multi-select gets before it wraps.
const CHIPS_WIDTH: f32 = 380.0;

/// A change on the page of a plugin (fields by key).
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Text(String, String),
    /// Text typed into a number field.
    Number(String, String),
    /// "−" or "+" of a number field (or an arrow key on it): the new number.
    Step(String, i64),
    Switch(String, bool),
    /// The value of the option chosen.
    Choice(String, String),
    /// An option of a multi-select (API 5) clicked: on when it was off, off when it was on.
    Multi(String, String),
    List(String, text_editor::Action),
    Reset,
    Cancel,
    Save,
}

/// The values on the page of a plugin, while it is open.
#[derive(Clone, Debug)]
pub struct Form {
    /// The plugin (by name).
    pub(super) plugin: String,
    /// The value of every field that is not a secret (a number field that holds no number keeps
    /// its last one, with an error).
    values: Values,
    /// What is typed into the number fields.
    edits: BTreeMap<String, String>,
    /// The boxes of the list fields, one item per line.
    lists: BTreeMap<String, text_editor::Content>,
    /// The fields whose value is not valid now.
    errors: BTreeMap<String, Invalid>,
}

impl PartialEq for Form {
    fn eq(&self, other: &Self) -> bool {
        let texts = |lists: &BTreeMap<String, text_editor::Content>| {
            lists
                .iter()
                .map(|(key, content)| (key.clone(), content.text()))
                .collect::<Vec<_>>()
        };
        self.plugin == other.plugin
            && self.values == other.values
            && self.edits == other.edits
            && self.errors == other.errors
            && texts(&self.lists) == texts(&other.lists)
    }
}

/// The items of a list box: its lines without the spaces around them, empty ones left out.
fn list_items(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Form {
    /// The page of `row` with its saved values.
    pub fn new(row: &Row) -> Self {
        let mut form = Self {
            plugin: row.name.clone(),
            values: Values::default(),
            edits: BTreeMap::new(),
            lists: BTreeMap::new(),
            errors: BTreeMap::new(),
        };
        form.fill(&row.settings, row.values.clone());
        form
    }

    /// Shows `values` in the fields of `defs`.
    fn fill(&mut self, defs: &[SettingDef], values: Values) {
        self.edits.clear();
        self.lists.clear();
        self.errors.clear();
        for def in defs {
            match values.0.get(&def.key) {
                Some(Value::Number(n)) => {
                    self.edits.insert(def.key.clone(), n.to_string());
                }
                Some(Value::List(items)) => {
                    self.lists.insert(
                        def.key.clone(),
                        text_editor::Content::with_text(&items.join("\n")),
                    );
                }
                _ => {}
            }
        }
        self.values = values;
        for def in defs {
            self.check(def);
        }
    }

    /// Checks the value of `def` again.
    fn check(&mut self, def: &SettingDef) {
        let Some(value) = self.values.0.get(&def.key) else {
            return;
        };
        match settings::validate(def, value) {
            Ok(()) => self.errors.remove(&def.key),
            Err(invalid) => self.errors.insert(def.key.clone(), invalid),
        };
    }

    /// Sets the value of `def` and checks it.
    fn set(&mut self, def: &SettingDef, value: Value) {
        self.values.0.insert(def.key.clone(), value);
        self.check(def);
    }

    /// All values together fit into a request.
    fn total_ok(&self) -> bool {
        settings::check_total(&self.values).is_ok()
    }

    /// Something differs from the saved values of `row`.
    fn changed(&self, row: &Row) -> bool {
        self.values != row.values || !self.errors.is_empty()
    }

    /// "Reset to defaults" does something: a value differs from its default or is not valid.
    pub fn may_reset(&self, row: &Row) -> bool {
        self.values != settings::defaults(&row.settings) || !self.errors.is_empty()
    }

    /// "Save" may be pressed: every value valid, together small enough, and something changed.
    pub fn may_save(&self, row: &Row) -> bool {
        self.errors.is_empty() && self.total_ok() && self.values != row.values
    }

    /// Handles a change; "Save" gives the request that saves the values.
    pub fn update(&mut self, edit: Edit, row: &Row) -> Option<Request> {
        let def_of = |key: &str| row.settings.iter().find(|def| def.key == key).cloned();
        match edit {
            Edit::Text(key, typed) => {
                let def = def_of(&key).filter(|def| matches!(def.kind, Kind::Text { .. }))?;
                self.set(&def, Value::Text(typed));
            }
            Edit::Number(key, typed) => {
                let def = def_of(&key)?;
                let Kind::Number { .. } = def.kind else {
                    return None;
                };
                match typed.trim().parse::<i64>() {
                    Ok(n) => self.set(&def, Value::Number(n)),
                    Err(_) => {
                        self.errors.insert(key.clone(), Invalid::Range);
                    }
                }
                self.edits.insert(key, typed);
            }
            Edit::Step(key, n) => {
                let def = def_of(&key)?;
                let Kind::Number { min, max, .. } = def.kind else {
                    return None;
                };
                let n = n.clamp(min, max);
                self.set(&def, Value::Number(n));
                self.edits.insert(key, n.to_string());
            }
            Edit::Switch(key, on) => {
                let def = def_of(&key).filter(|def| matches!(def.kind, Kind::Switch { .. }))?;
                self.set(&def, Value::Switch(on));
            }
            Edit::Choice(key, value) => {
                let def = def_of(&key).filter(|def| matches!(def.kind, Kind::Choice { .. }))?;
                self.set(&def, Value::Choice(value));
            }
            Edit::Multi(key, value) => {
                let def = def_of(&key)?;
                let Kind::Multi { options, .. } = &def.kind else {
                    return None;
                };
                let chosen = match self.values.0.get(&key) {
                    Some(Value::List(chosen)) => chosen.clone(),
                    _ => Vec::new(),
                };
                let set = toggled(options, &chosen, &value)?;
                self.set(&def, Value::List(set));
            }
            Edit::List(key, action) => {
                let def = def_of(&key).filter(|def| matches!(def.kind, Kind::List { .. }))?;
                let content = self.lists.get_mut(&key)?;
                let edited = action.is_edit();
                content.perform(action);
                if edited {
                    let items = list_items(&content.text());
                    self.set(&def, Value::List(items));
                }
            }
            Edit::Reset => self.fill(&row.settings, settings::defaults(&row.settings)),
            Edit::Cancel => self.fill(&row.settings, row.values.clone()),
            Edit::Save => {
                if !self.may_save(row) {
                    return None;
                }
                return Some(Request::SaveSettings {
                    name: row.name.clone(),
                    values: self.values.clone(),
                });
            }
        }
        None
    }
}

/// `chosen` with option `value` switched, in the order of the options (`None`: no option).
fn toggled(
    options: &[settings::ChoiceOption],
    chosen: &[String],
    value: &str,
) -> Option<Vec<String>> {
    options.iter().find(|option| option.value == value)?;
    let on = !chosen.iter().any(|item| item == value);
    Some(
        options
            .iter()
            .filter(|option| {
                if option.value == value {
                    on
                } else {
                    chosen.contains(&option.value)
                }
            })
            .map(|option| option.value.clone())
            .collect(),
    )
}

fn edit(edit: Edit) -> Message {
    msg(Msg::Form(edit))
}

/// A one-line text field `id` of a plugin's setting (Enter saves).
fn text_field<'a>(
    id: &'static str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let input = text_input("", value)
        .id(id)
        .on_input(on_input)
        .on_submit(edit(Edit::Save))
        .size(dim::font_ui())
        .padding([dim::scaled(10.0), dim::space_l()])
        .width(Length::Fixed(dim::scaled(260.0)))
        .style(overlay::input_style(dim::radius_button_large()));
    focus::control(input, Spec::text(id.into()), dim::radius_button_large())
}

/// A number field `id` with "−" and "+" (Enter saves).
fn number_field<'a>(
    id: &'static str,
    key: &str,
    shown: &str,
    current: Option<i64>,
    (min, max): (i64, i64),
    invalid: bool,
) -> Element<'a, Message> {
    let typed = key.to_owned();
    let input = text_input("", shown)
        .id(id)
        .on_input(move |text| edit(Edit::Number(typed.clone(), text)))
        .on_submit(edit(Edit::Save))
        .size(dim::font_ui())
        .padding([dim::space_s(), 0.0])
        .align_x(Alignment::Center)
        .width(Length::Fixed(dim::scaled(90.0)))
        .style(overlay::bare_input_style);
    let input = focus::control(input, Spec::text(id.into()), dim::radius_small());
    let step = |n: i64| edit(Edit::Step(key.to_owned(), n));
    let minus = current
        .filter(|n| *n > min)
        .map(|n| step(n.saturating_sub(1)));
    let plus = current
        .filter(|n| *n < max)
        .map(|n| step(n.saturating_add(1)));
    stepper(input, None, minus, plus, invalid)
}

/// The control of a choice field: a segmented control for a few options, a pick list for more.
fn choice_control<'a>(
    key: &str,
    options: &[settings::ChoiceOption],
    selected: Option<&str>,
) -> Element<'a, Message> {
    let lang = language();
    let labelled: Vec<(usize, String)> = options
        .iter()
        .enumerate()
        .map(|(index, option)| (index, option.label_in(lang).to_owned()))
        .collect();
    let position = options
        .iter()
        .position(|option| Some(option.value.as_str()) == selected)
        .unwrap_or(0);
    let values: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
    let key = key.to_owned();
    let choose = move |index: usize| {
        edit(Edit::Choice(
            key.clone(),
            values.get(index).cloned().unwrap_or_default(),
        ))
    };
    let colored = options.iter().any(|option| option.color.is_some());
    if colored && options.len() <= DOT_SEGMENTS_MAX {
        return dot_segments(options, position, choose);
    }
    if options.len() <= SEGMENTS_MAX {
        segmented_of(labelled, position, choose)
    } else {
        // A pick list draws text only: the dot of the chosen option stands before it.
        let pick = choice_pick(labelled, position, choose, 220.0);
        match options
            .get(position)
            .and_then(|option| option.color)
            .and_then(head::dot_color)
        {
            Some(color) => row![head::dot(color), pick]
                .spacing(dim::space_s())
                .align_y(Alignment::Center)
                .into(),
            None => pick,
        }
    }
}

/// The label of an option with its colour dot (API 5) before it.
fn dotted_label<'a>(option: &settings::ChoiceOption, chosen: bool) -> Element<'a, Message> {
    let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
    if let Some(color) = option.color.and_then(head::dot_color) {
        content = content.push(head::dot(color));
    }
    let font = if chosen {
        fonts::UI_MEDIUM
    } else {
        fonts::UI_FONT
    };
    content
        .push(
            text(option.label_in(language()).to_owned())
                .size(dim::font_ui())
                .font(font),
        )
        .into()
}

/// The segments of a choice whose options have colour dots: the chosen one filled; the arrow
/// keys move between them like a segmented control.
fn dot_segments<'a>(
    options: &[settings::ChoiceOption],
    position: usize,
    choose: impl Fn(usize) -> Message + 'a,
) -> Element<'a, Message> {
    let group = focus::new_group();
    let parts = options.iter().enumerate().map(|(index, option)| {
        let chosen = index == position;
        let message = choose(index);
        let kind = if chosen {
            ButtonKind::Soft
        } else {
            ButtonKind::Secondary
        };
        let segment = button(dotted_label(option, chosen))
            .padding([dim::scaled(5.0), dim::space_m()])
            .on_press(message.clone())
            .style(theme::button_style_with_radius(kind, dim::radius_button()));
        focus::control(
            segment,
            Spec::radio(group, chosen, message),
            dim::radius_button(),
        )
    });
    iced::widget::Row::with_children(parts)
        .spacing(dim::space_xxs())
        .into()
}

/// The chips of a multi-select (API 5): each option a chip, the chosen ones filled with a tick.
fn multi_chips<'a>(
    key: &str,
    options: &[settings::ChoiceOption],
    chosen: &[String],
) -> Element<'a, Message> {
    let parts = options.iter().map(|option| {
        let on = chosen.contains(&option.value);
        let message = edit(Edit::Multi(key.to_owned(), option.value.clone()));
        let kind = if on {
            ButtonKind::Soft
        } else {
            ButtonKind::Secondary
        };
        let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
        if on {
            content = content.push(text("✓").size(dim::font_small()));
        }
        content = content.push(dotted_label(option, on));
        let chip = button(content)
            .padding([dim::space_xs(), dim::space_m()])
            .on_press(message.clone())
            .style(theme::button_style_with_radius(kind, dim::radius_button()));
        focus::control(chip, Spec::press(Some(message)), dim::radius_button())
    });
    container(
        iced::widget::Row::with_children(parts)
            .spacing(dim::space_xs())
            .wrap(),
    )
    .max_width(dim::scaled(CHIPS_WIDTH))
    .into()
}

/// `control` with the mark of a value that differs from the default before it.
fn marked<'a>(control: Element<'a, Message>, changed: bool) -> Element<'a, Message> {
    if !changed {
        return control;
    }
    let mark = crate::tip::tip(
        head::dot(theme::tokens().copper_text),
        tr("Changed from the default"),
        crate::tip::Position::Bottom,
    );
    row![mark, control]
        .spacing(dim::space_s())
        .align_y(Alignment::Center)
        .into()
}

/// The rows of a field that is not a secret: its control with label and description, the box of
/// a list field below, and what is wrong with it.
fn field_rows<'a>(
    form: &'a Form,
    row: &'a Row,
    index: usize,
    def: &'a SettingDef,
) -> Vec<Element<'a, Message>> {
    let lang = language();
    let id = FIELD_IDS[index.min(MAX_SETTINGS_V4 - 1)];
    let key = def.key.clone();
    let value = form.values.0.get(&def.key);
    let error = form.errors.get(&def.key).copied();
    let label = def.label_in(lang).to_owned();
    let hint = def.description_in(lang).map(str::to_owned);
    let changed = value.is_some() && def.default_value().as_ref() != value;
    let setting = |label, hint, control| setting(label, hint, marked(control, changed));
    let mut rows = Vec::new();
    match &def.kind {
        Kind::Text { .. } => {
            let shown = match value {
                Some(Value::Text(text)) => text.as_str(),
                _ => "",
            };
            let control = text_field(id, shown, move |typed| edit(Edit::Text(key.clone(), typed)));
            rows.push(setting(label, hint, control));
        }
        Kind::Number { min, max, .. } => {
            let current = match value {
                Some(Value::Number(n)) => Some(*n),
                _ => None,
            };
            let shown = form.edits.get(&def.key).map_or("", String::as_str);
            let control = number_field(id, &def.key, shown, current, (*min, *max), error.is_some());
            let control = match def.unit_in(lang) {
                Some(unit) => row![control, muted(unit.to_owned())]
                    .spacing(dim::space_s())
                    .align_y(Alignment::Center)
                    .into(),
                None => control,
            };
            rows.push(setting(label, hint, control));
        }
        Kind::Switch { .. } => {
            let on = matches!(value, Some(Value::Switch(true)));
            let control = switch_with(on, move |on| edit(Edit::Switch(key.clone(), on)));
            rows.push(setting(label, hint, control));
        }
        Kind::Choice { options, .. } => {
            let selected = match value {
                Some(Value::Choice(choice)) => Some(choice.as_str()),
                _ => None,
            };
            rows.push(setting(
                label,
                hint,
                choice_control(&def.key, options, selected),
            ));
        }
        Kind::Multi { options, .. } => {
            let chosen: &[String] = match value {
                Some(Value::List(chosen)) => chosen,
                _ => &[],
            };
            rows.push(setting(label, hint, multi_chips(&def.key, options, chosen)));
        }
        Kind::List { .. } => {
            rows.push(setting(label, hint, space::horizontal().into()));
            if let Some(content) = form.lists.get(&def.key) {
                rows.push(text_area(
                    id,
                    content,
                    Some(tr("One entry per line")),
                    110.0,
                    move |action| edit(Edit::List(key.clone(), action)),
                ));
            }
        }
        Kind::Secret(_) => return rows,
    }
    // Fields that can be invalid keep the line of the message, so typing never moves the page.
    let checked = matches!(
        def.kind,
        Kind::Text { .. } | Kind::Number { .. } | Kind::List { .. }
    );
    if let Some(invalid) = error {
        rows.push(error_hint(invalid.message(def)));
    } else if row
        .value_problems
        .iter()
        .any(|(problem, _)| *problem == def.key)
        && form.values == row.values
    {
        rows.push(note_hint(
            tr("The saved value was not valid; the default is used.").to_owned(),
        ));
    } else if checked {
        rows.push(error_hint(" ".to_owned()));
    }
    rows
}

/// A card of the fields of one section, below its title.
fn section_card<'a>(title: &str, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let body = column(items).spacing(dim::space_m()).width(Length::Fill);
    column![
        overlay::section_label(title),
        overlay::inset(body)
            .padding(dim::space_m())
            .width(Length::Fill),
    ]
    .spacing(dim::space_xs())
    .width(Length::Fill)
    .into()
}

/// Cards of sections next to each other: one column on a narrow page, two from
/// [`TWO_COLUMNS_FROM`] on (`None`: no cards; one card fills the width).
fn card_grid<'a>(mut cards: Vec<Element<'a, Message>>) -> Option<Element<'a, Message>> {
    match cards.len() {
        0 => None,
        1 => cards.pop(),
        _ => Some(
            // A cell is never wider than the threshold less a pixel: from the threshold on two
            // fit (three only on a page twice as wide).
            iced::widget::Grid::with_children(cards)
                .fluid(dim::scaled(TWO_COLUMNS_FROM - 1.0))
                .spacing(dim::space_l())
                .height(Length::Shrink)
                .into(),
        ),
    }
}

/// The section "Settings" of the page of a plugin: its settings fields and tokens, and
/// [Reset to defaults] [Cancel] [Save]. `None` if it has neither.
pub(super) fn settings_section<'a>(
    state: &'a State,
    form: &'a Form,
    row: &'a Row,
) -> Option<Element<'a, Message>> {
    if row.settings.is_empty() && row.secret.is_none() {
        return None;
    }
    let mut fields: Vec<Element<'a, Message>> = Vec::new();
    if row.value_problems.iter().any(|(key, _)| key.is_empty()) {
        fields.push(note_hint(
            tr("The saved settings could not be read; the defaults are used.").to_owned(),
        ));
    }
    // Consecutive fields of one section (API 4) share a card with its title.
    let lang = language();
    let mut card: Option<(&str, Vec<Element<'a, Message>>)> = None;
    // Consecutive cards share a grid: two columns on a wide page (API 4 sections).
    let mut cards: Vec<Element<'a, Message>> = Vec::new();
    for (index, def) in row.settings.iter().enumerate() {
        let item: Element<'a, Message> = if def.is_secret() {
            let secret = row
                .secret_settings
                .iter()
                .find(|(key, _)| *key == def.key)
                .map(|(_, secret)| secret);
            let Some(secret) = secret else {
                continue;
            };
            column(token_rows(state, Some(&def.key), secret, &secret.label))
                .spacing(dim::space_m())
                .into()
        } else {
            column(field_rows(form, row, index, def))
                .spacing(dim::space_xs())
                .into()
        };
        let section = def.section_in(lang);
        if card.as_ref().map(|(title, _)| *title) != section {
            cards.extend(card.take().map(|(title, items)| section_card(title, items)));
        }
        match (section, card.as_mut()) {
            (Some(_), Some((_, items))) => items.push(item),
            (Some(title), None) => card = Some((title, vec![item])),
            (None, _) => {
                fields.extend(card_grid(std::mem::take(&mut cards)));
                fields.push(item);
            }
        }
    }
    cards.extend(card.map(|(title, items)| section_card(title, items)));
    fields.extend(card_grid(cards));
    if let Some(secret) = &row.secret {
        fields.push(
            column(token_rows(state, None, secret, tr("Token")))
                .spacing(dim::space_m())
                .into(),
        );
    }
    if !form.total_ok() {
        if let Some(def) = row.settings.first() {
            fields.push(error_hint(Invalid::TooLargeInTotal.message(def)));
        }
    }
    let plain = row.settings.iter().any(|def| !def.is_secret());
    if plain {
        let buttons = row![
            muted(
                tr("Saved on this device only; the plugin gets them with every call.").to_owned()
            ),
            space::horizontal(),
            action_button(
                tr("Reset to defaults"),
                form.may_reset(row).then_some(Msg::Form(Edit::Reset)),
                ButtonKind::Secondary,
            ),
            action_button(
                tr("Cancel"),
                form.changed(row).then_some(Msg::Form(Edit::Cancel)),
                ButtonKind::Secondary,
            ),
            action_button(
                tr("Save"),
                form.may_save(row).then_some(Msg::Form(Edit::Save)),
                ButtonKind::Primary,
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        fields.push(buttons.into());
    }
    Some(section(Some(tr("Settings")), fields))
}
