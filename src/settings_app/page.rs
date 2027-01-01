// SPDX-License-Identifier: GPL-3.0-or-later
//! The pages of the settings window, generated from the schema: the items of a page grouped under
//! their headings, one row per item with the control its kind asks for, the help below the
//! title, a mark and "Reset" when it differs from the default, the lock and the restart notice.

use super::items::{self, intern, Msg};
use super::table::Row;
use super::titles::Catalog;
use super::{bridge, hooks, rights};
use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::settings_pages::{
    self as pages, advanced, button_of, choice_pick, error_hint, field, locked_switch,
    locked_value, muted, policy_hint, segmented_of, setting, step_targets, stepper, stepper_value,
    switch_with, text_area, tick, value_input,
};
use crate::settings_ui::{Category, Message};
use crate::theme::{dim, ButtonKind};
use crate::ui::{self, Hue};
use iced::widget::column;
use iced::{Element, Length};
use patina_settings::{Item, Kind, Schema, Value};
use patina_when::{Context, Value as When};
use std::collections::BTreeMap;

/// Width of the number between the buttons of a stepper.
const NUMBER_WIDTH: f32 = 54.0 - 20.0;
/// Segments up to this many; more choices make a pick list.
const MAX_SEGMENTS: usize = 5;

/// What a page needs to be drawn.
pub struct View<'a> {
    pub schema: &'a Schema,
    pub catalog: &'a Catalog,
    pub settings: &'a Settings,
    /// The value of every item in force.
    pub values: BTreeMap<String, Value>,
    pub when: Context,
    pub items: &'a items::State,
    pub env: &'a pages::Environment,
    /// The Updates and "Report a problem" cards of the General page.
    pub help: crate::update_card::Help<'a>,
    pub fonts: &'a pages::FontList,
    pub hosts: &'a crate::settings_hosts::State,
    pub editor: &'a crate::settings_editor::State,
    pub keymap: &'a crate::keymap::Keymap,
    pub tools: Option<&'a crate::toolcheck::Report>,
    pub lock: &'a crate::modules::secrets::vaultui::lock::State,
}

/// The values of the core settings and of `extra` (modules, plugins) over the schema defaults.
pub fn values_of(
    schema: &Schema,
    settings: &Settings,
    extra: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    let mut values = bridge::plain_values(settings);
    for item in schema.items() {
        if !values.contains_key(&item.key) {
            let value = extra.get(&item.key).unwrap_or(&item.default);
            values.insert(item.key.clone(), value.clone());
        }
    }
    values.retain(|key, _| schema.item(key).is_some());
    values
}

/// The facts the `when` of an item reads: `setting.<key>` for each value, `ai.provider`.
pub fn when_of(values: &BTreeMap<String, Value>, ai_provider: bool) -> Context {
    let mut ctx = Context::default();
    for (key, value) in values {
        let value = match value {
            Value::Bool(b) => When::Bool(*b),
            Value::Text(t) => When::Text(t.clone()),
            Value::Int(i) => When::Text(i.to_string()),
            Value::Float(f) => When::Text(f.to_string()),
            Value::List(l) => When::Bool(!l.is_empty()),
        };
        ctx.set(&format!("setting.{key}"), value);
    }
    ctx.set("ai.provider", When::Bool(ai_provider));
    ctx
}

impl<'a> View<'a> {
    fn value<'b>(&'b self, item: &'b Item) -> &'b Value {
        self.values.get(&item.key).unwrap_or(&item.default)
    }

    fn locked(&self, item: &Item) -> bool {
        item.lock.as_ref().is_some_and(|r| rights::locked(&r.0))
    }

    /// An item that differs from its default and can be reset. A button has no value and the
    /// rows of a tree belong to their owner, so neither is ever "changed".
    pub fn changed(&self, item: &Item) -> bool {
        !matches!(item.kind, Kind::Button(_) | Kind::Tree)
            && !self.locked(item)
            && self.value(item) != &item.default
    }

    fn shown_title(&self, item: &Item) -> String {
        self.catalog.shown(&item.title)
    }

    /// The items of a core page: rows of the table in the schema, in table order.
    fn page_items(&self, category: Category) -> Vec<(&'a Item, &'static Row)> {
        super::table::ROWS
            .iter()
            .filter(|row| row.page == category)
            .filter_map(|row| Some((self.schema.item(row.key)?, row)))
            .filter(|(item, _)| item.visible(&self.when))
            .collect()
    }
}

/// How many items of the "Advanced" block of `category` differ from their default.
pub fn advanced_changed(
    schema: &Schema,
    values: &BTreeMap<String, Value>,
    category: Category,
) -> usize {
    super::table::ROWS
        .iter()
        .filter(|row| row.page == category && row.advanced)
        .filter(|row| {
            schema
                .item(row.key)
                .is_some_and(|item| values.get(row.key).is_some_and(|v| v != &item.default))
        })
        .count()
}

/// The keys of the items of `category` and whether each sits in its "Advanced" block.
#[cfg(test)]
pub fn keys_of(category: Category) -> Vec<(&'static str, bool)> {
    super::table::ROWS
        .iter()
        .filter(|row| row.page == category)
        .map(|row| (row.key, row.advanced))
        .collect()
}

/// The rows of the page `category` whose value differs from the default and can be reset:
/// the title as shown, the key and the default in words.
pub(crate) fn changed_rows(
    schema: &Schema,
    catalog: &Catalog,
    values: &BTreeMap<String, Value>,
    category: Category,
) -> Vec<pages::Changed> {
    super::table::ROWS
        .iter()
        .filter(|row| row.page == category)
        .filter_map(|row| {
            let item = schema.item(row.key)?;
            let locked = item.lock.as_ref().is_some_and(|r| rights::locked(&r.0));
            (!locked && values.get(row.key).is_some_and(|v| v != &item.default)).then(|| {
                pages::Changed {
                    label: catalog.shown(&item.title),
                    key: row.key,
                    default: crate::settings_save::value_text(
                        schema,
                        catalog,
                        row.key,
                        &item.default,
                    ),
                }
            })
        })
        .collect()
}

/// Numbers that are chosen from a few values, not stepped.
fn segments_of(key: &str) -> Option<&'static [i64]> {
    match key {
        "terminal.clipboard_history_minutes" => Some(&[0, 5, 15, 60]),
        _ => None,
    }
}

fn segment_label(minutes: i64) -> String {
    if minutes == 0 {
        tr("Off").to_owned()
    } else {
        fill(tr("{count} min"), &[("count", &minutes.to_string())])
    }
}

/// Numbers the user may type; the others only step.
fn typable(key: &str) -> bool {
    matches!(
        key,
        "appearance.font_size" | "appearance.ui_scale" | "terminal.scrollback_lines"
    )
}

fn unit_of(key: &str) -> Option<&'static str> {
    Some(match key {
        "appearance.font_size" => "pt",
        "appearance.ui_scale" | "appearance.background_opacity" | "extras.dim_strength" => "%",
        "dropdown.height" | "dropdown.width" => "%",
        "meter.interval_ms" => "ms",
        "recording.keep_days" => "d",
        k if k.ends_with("_secs") || k.ends_with("_seconds") => "s",
        k if k.ends_with("_minutes") => "min",
        _ => return None,
    })
}

/// The rungs of the notification delay, in seconds.
pub(super) const NOTIFY_STEPS: [i64; 18] = [
    1, 2, 3, 5, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600, 900, 1800, 3600,
];
/// The seconds of silence after which a coding agent counts as waiting: 0 (never) and round
/// values.
pub(super) const QUIET_STEPS: [i64; 15] = [
    0, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600, 900, 1800, 3600,
];

/// Rounds of values the stepper walks through, where a uniform step does not fit.
fn ladder_of(key: &str) -> Option<&'static [i64]> {
    match key {
        "notifications.finished_after_secs" => Some(&NOTIFY_STEPS),
        "notifications.agent_quiet_secs" => Some(&QUIET_STEPS),
        _ => None,
    }
}

/// The next lower and higher rung (`None` at the ends).
pub(super) fn ladder_steps(ladder: &[i64], now: i64) -> (Option<i64>, Option<i64>) {
    (
        ladder.iter().rev().find(|s| **s < now).copied(),
        ladder.iter().find(|s| **s > now).copied(),
    )
}

/// 0 reads as "Off" for these.
fn zero_is_off(key: &str) -> bool {
    matches!(
        key,
        "notifications.agent_quiet_secs"
            | "recording.keep_days"
            | "terminal.clipboard_history_minutes"
    )
}

fn number_text(value: &Value) -> String {
    match value {
        Value::Int(i) => i.to_string(),
        Value::Float(f) => format!("{f}"),
        _ => String::new(),
    }
}

fn step_of(key: &str, value: &Value, kind: &Kind) -> (Option<Value>, Option<Value>) {
    match (kind, value) {
        (Kind::Int { min, max, step }, Value::Int(now)) => {
            if let Some(ladder) = ladder_of(key) {
                let (down, up) = ladder_steps(ladder, *now);
                return (down.map(Value::Int), up.map(Value::Int));
            }
            let (down, up) = step_targets(*now as f32, *step as f32, *min as f32, *max as f32);
            (
                down.map(|v| Value::Int(v.round() as i64)),
                up.map(|v| Value::Int(v.round() as i64)),
            )
        }
        (Kind::Float { min, max, step }, Value::Float(now)) => {
            let (down, up) = step_targets(*now as f32, *step as f32, *min as f32, *max as f32);
            let round = |v: f32| Value::Float((f64::from(v) * 100.0).round() / 100.0);
            (down.map(round), up.map(round))
        }
        _ => (None, None),
    }
}

/// The control of an item and, for a list of text, nothing around it.
pub(crate) fn control<'a>(
    v: &View<'a>,
    item: &'a Item,
    key: &'static str,
) -> Option<Element<'a, Message>> {
    let value = v.value(item);
    let set = move |value: Value| Message::Item(Msg::Set(key, value));
    Some(match (&item.kind, value) {
        (Kind::Bool, Value::Bool(on)) => {
            if v.locked(item) {
                locked_switch(false)
            } else {
                switch_with(*on, move |b| set(Value::Bool(b)))
            }
        }
        (Kind::Int { .. }, Value::Int(now)) if segments_of(key).is_some() => {
            let values = segments_of(key)?;
            if v.locked(item) {
                return Some(locked_value(segment_label(*now)));
            }
            let options = values
                .iter()
                .map(|n| (*n, segment_label(*n)))
                .collect::<Vec<_>>();
            segmented_of(options, *now, move |n| set(Value::Int(n)))
        }
        (Kind::Int { .. } | Kind::Float { .. }, _) => {
            if v.locked(item) {
                return Some(locked_value(number_text(value)));
            }
            let invalid = v.items.errors.contains_key(key);
            let (down, up) = step_of(key, value, &item.kind);
            let off = zero_is_off(key) && matches!(value, Value::Int(0));
            let shown = if off {
                tr("Off").to_owned()
            } else {
                v.items
                    .text
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| number_text(value))
            };
            let input = if ladder_of(key).is_some() || off || !typable(key) {
                stepper_value(shown, NUMBER_WIDTH)
            } else {
                value_input(
                    key,
                    &shown,
                    move |t| Message::Item(Msg::Input(key, t)),
                    NUMBER_WIDTH,
                )
            };
            stepper(
                input,
                (!off).then(|| unit_of(key)).flatten(),
                down.map(&set),
                up.map(&set),
                invalid,
            )
        }
        (Kind::Choice(choices), Value::Text(now)) => {
            let options: Vec<(usize, String)> = choices
                .iter()
                .enumerate()
                .map(|(i, c)| (i, v.catalog.shown(&c.title)))
                .collect();
            let selected = choices.iter().position(|c| &c.value == now).unwrap_or(0);
            let values: Vec<String> = choices.iter().map(|c| c.value.clone()).collect();
            if v.locked(item) {
                return Some(locked_value(options[selected].1.clone()));
            }
            let hue = choices
                .get(selected)
                .and_then(|c| c.color.as_deref())
                .and_then(Hue::named);
            let on = move |i: usize| set(Value::Text(values[i].clone()));
            let control = if choices.len() <= MAX_SEGMENTS {
                segmented_of(options, selected, on)
            } else {
                choice_pick(options, selected, on, 140.0)
            };
            // The colour of the value in force: a dot before the control.
            match hue {
                Some(hue) => iced::widget::row![ui::dot(hue), control]
                    .spacing(dim::space_s())
                    .align_y(iced::Alignment::Center)
                    .into(),
                None => control,
            }
        }
        (Kind::Button(label), _) => {
            let text = label
                .as_ref()
                .map_or_else(|| tr("Run").to_owned(), |l| v.catalog.shown(l));
            button_of(
                &text,
                ButtonKind::Secondary,
                Some(Message::Item(Msg::Press(key))),
            )
        }
        (Kind::Text { .. } | Kind::Path, Value::Text(now)) => {
            let shown = v.items.text.get(key).map_or(now.as_str(), String::as_str);
            let input = field(
                key,
                "",
                shown,
                move |t| Message::Item(Msg::Text(key, t)),
                Length::Fixed(dim::scaled(260.0)),
            );
            if v.locked(item) {
                locked_value(now.clone())
            } else {
                input
            }
        }
        (Kind::Color | Kind::Chord, Value::Text(now)) => {
            let shown = v.items.text.get(key).map_or(now.as_str(), String::as_str);
            field(
                key,
                "",
                shown,
                move |t| Message::Item(Msg::Text(key, t)),
                Length::Fixed(dim::scaled(160.0)),
            )
        }
        (Kind::Custom(view), _) => return hooks::custom_item(view.as_str(), v, item),
        // Lists are drawn below their label (see `list_block`).
        _ => return None,
    })
}

/// A list: one tick per choice, or one line per entry in an editor below the label.
fn list_block<'a>(
    v: &View<'a>,
    item: &'a Item,
    key: &'static str,
    title: String,
    help: Option<String>,
) -> Option<Element<'a, Message>> {
    let Kind::List(inner) = &item.kind else {
        return None;
    };
    let mut block = column![pages::row_label(&title)].spacing(dim::space_s());
    if let Some(help) = help {
        block = block.push(muted(help));
    }
    let locked = v.locked(item);
    match &**inner {
        Kind::Choice(choices) => {
            let Value::List(now) = v.value(item) else {
                return None;
            };
            let on: Vec<&str> = now
                .iter()
                .filter_map(|x| match x {
                    Value::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            for choice in choices {
                let label = v.catalog.shown(&choice.title);
                let is_on = on.contains(&choice.value.as_str());
                if locked {
                    block = block.push(pages::locked_tick(&label));
                    continue;
                }
                let all: Vec<String> = choices.iter().map(|c| c.value.clone()).collect();
                let current: Vec<String> = on.iter().map(|s| (*s).to_owned()).collect();
                let this = choice.value.clone();
                block = block.push(tick(&label, is_on, move |now_on| {
                    let list = all
                        .iter()
                        .filter(|c| {
                            if **c == this {
                                now_on
                            } else {
                                current.contains(c)
                            }
                        })
                        .map(|c| Value::Text(c.clone()))
                        .collect();
                    Message::Item(Msg::Set(key, Value::List(list)))
                }));
            }
        }
        _ => {
            let content = v.items.areas.get(key)?;
            block = block.push(text_area(
                key,
                content,
                None,
                dim::scaled(30.0) + 4.0 * dim::font_ui() * 1.4,
                move |a| Message::Item(Msg::Area(key, a)),
            ));
            if let Some(error) = v.items.errors.get(key) {
                block = block.push(error_hint(error.clone()));
            }
        }
    }
    Some(block.padding([dim::space_m(), 0.0]).into())
}

/// The rows a plugin wrote for a `tree` item, read-only: the label with the value at the right,
/// children indented, a value in its colour.
fn tree_block<'a>(
    v: &View<'a>,
    item: &'a Item,
    title: String,
    help: Option<String>,
) -> Option<Element<'a, Message>> {
    if !matches!(item.kind, Kind::Tree) {
        return None;
    }
    let Value::Text(text) = v.value(item) else {
        return None;
    };
    let rows = crate::plugin::tree::parse(text).unwrap_or_default();
    let mut block = column![pages::row_label(&title)].spacing(dim::space_s());
    if let Some(help) = help {
        block = block.push(muted(help));
    }
    if rows.is_empty() {
        block = block.push(muted(tr("Nothing to show.").to_owned()));
    }
    for (level, row) in crate::plugin::tree::flat(&rows) {
        let indent = dim::scaled(16.0) * (level - 1) as f32;
        let mut line = iced::widget::row![
            iced::widget::space::horizontal().width(indent),
            crate::present_view::text(row.label.clone()).size(dim::font_ui()),
            iced::widget::space::horizontal(),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center);
        if !row.value.is_empty() {
            line = line.push(match row.color.as_deref().and_then(Hue::named) {
                Some(hue) => ui::badge(
                    crate::present_view::shown(row.value.as_str()).into_owned(),
                    hue,
                ),
                None => muted(row.value.clone()),
            });
        }
        block = block.push(line);
    }
    Some(block.padding([dim::space_m(), 0.0]).into())
}

/// The row of one item.
pub(crate) fn item_row<'a>(
    v: &View<'a>,
    item: &'a Item,
    extra_help: Option<String>,
) -> Option<Element<'a, Message>> {
    let key = intern(&item.key)?;
    let title = v.shown_title(item);
    let mut help = item.help.as_ref().map(|h| v.catalog.shown(h));
    if let Some(note) = hooks::note(&item.key, v) {
        help = Some(note);
    }
    if let Some(extra) = extra_help {
        help = Some(extra);
    }
    if v.locked(item) {
        help = Some(policy_hint());
    } else if item.restart {
        let restart = tr("Applies after a restart of Patina.").to_owned();
        help = Some(help.map_or(restart.clone(), |h| format!("{h} {restart}")));
    }
    if let Some(block) = list_block(v, item, key, title.clone(), help.clone()) {
        return Some(block);
    }
    if let Some(block) = tree_block(v, item, title.clone(), help.clone()) {
        return Some(block);
    }
    let control = control(v, item, key)?;
    // Three or more segments and text fields get the whole width below the label.
    let stacked = match &item.kind {
        Kind::Choice(choices) => (3..=MAX_SEGMENTS).contains(&choices.len()) && !v.locked(item),
        Kind::Text { .. } | Kind::Path => !v.locked(item),
        _ => false,
    };
    let mut line = vec![if stacked {
        pages::setting_stacked(title, help, control)
    } else {
        setting(title, help, control)
    }];
    if let Some(error) = v.items.errors.get(key) {
        line.push(error_hint(error.clone()));
    }
    Some(column(line).into())
}

/// The cards of an "Advanced" block or of the page itself, by group, each with its weight (about
/// how tall it is, for the two columns).
fn groups<'a>(
    v: &View<'a>,
    rows: &[(&'a Item, &'static Row)],
    category: Category,
) -> Vec<(f32, Element<'a, Message>)> {
    let mut order: Vec<Option<&'static str>> = Vec::new();
    for (_, row) in rows {
        if !order.contains(&row.group) {
            order.push(row.group);
        }
    }
    order
        .into_iter()
        .filter_map(|group| {
            let members: Vec<&(&Item, &Row)> =
                rows.iter().filter(|(_, row)| row.group == group).collect();
            if let Some(view) = group.and_then(|g| hooks::group_view(category, g, v)) {
                return Some((6.0, view));
            }
            let mut elements: Vec<Element<'a, Message>> = Vec::new();
            if let Some(intro) = group.and_then(hooks::group_intro) {
                elements.push(muted(tr(intro).to_owned()));
            }
            for (item, row) in &members {
                if let Some(before) = hooks::before(row.key, v) {
                    elements.push(before);
                }
                if let Some(element) = item_row(v, item, None) {
                    elements.push(element);
                }
                elements.extend(hooks::after(row.key, v));
            }
            if elements.is_empty() {
                return None;
            }
            let reset: Vec<&'static str> = members
                .iter()
                .filter(|(item, _)| v.changed(item))
                .map(|(_, row)| row.key)
                .collect();
            let weight = 2.0 + elements.len() as f32;
            Some((weight, group_section(group, elements, reset)))
        })
        .collect()
}

/// A group of rows in a card with its title; its "⋯" menu resets the rows that differ from
/// their defaults.
fn group_section<'a>(
    group: Option<&'static str>,
    rows: Vec<Element<'a, Message>>,
    reset: Vec<&'static str>,
) -> Element<'a, Message> {
    let reset = (!reset.is_empty()).then(|| Message::Item(Msg::ResetGroup(reset)));
    match group {
        Some(group) => pages::settings_card(tr(group), reset, rows),
        None => pages::section(None, rows),
    }
}

/// A core page: its head, the groups of its items, the "Advanced" block, its tail.
pub fn core_page<'a>(v: &View<'a>, category: Category) -> Element<'a, Message> {
    let rows = v.page_items(category);
    let (basic, adv): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(_, row)| !row.advanced);
    // Items the owner draws with their group stay as members (the group shows); the others it
    // draws elsewhere on the page are left out.
    let basic: Vec<_> = basic
        .into_iter()
        .filter(|(_, row)| {
            !hooks::drawn_elsewhere(row.key)
                || row.group.is_some_and(|g| hooks::group_drawn(category, g))
        })
        .collect();
    let adv: Vec<_> = adv
        .into_iter()
        .filter(|(_, row)| !hooks::drawn_elsewhere(row.key))
        .collect();
    let mut sections: Vec<(f32, Element<'a, Message>)> = hooks::head(category, v)
        .into_iter()
        .map(|e| (6.0, e))
        .collect();
    sections.extend(groups(v, &basic, category));
    let mut rest: Vec<Element<'a, Message>> = Vec::new();
    if !adv.is_empty() || hooks::has_advanced_views(category) {
        let changed = advanced_changed(v.schema, &v.values, category);
        rest.push(advanced(category, changed, move || {
            let mut sections: Vec<Element<'a, Message>> = groups(v, &adv, category)
                .into_iter()
                .map(|(_, e)| e)
                .collect();
            sections.extend(hooks::advanced_views(category, v));
            sections
        }));
    }
    rest.extend(hooks::tail(category, v));
    // The "Advanced" block and the tail stand across the whole width below the cards.
    let columns = pages::page_weighted(sections);
    if rest.is_empty() {
        return columns;
    }
    let mut all = vec![columns];
    all.extend(rest);
    pages::column_of(all)
}

/// The rows of some items of a custom page that the page does not draw itself, in a card with
/// `title` (its "⋯" menu resets them).
pub fn rows_of<'a>(v: &View<'a>, title: &str, keys: &[&str]) -> Element<'a, Message> {
    let rows: Vec<Element<'a, Message>> = keys
        .iter()
        .filter_map(|key| v.schema.item(key))
        .filter(|item| item.visible(&v.when))
        .filter_map(|item| item_row(v, item, None))
        .collect();
    let reset: Vec<&'static str> = keys
        .iter()
        .filter_map(|key| v.schema.item(key))
        .filter(|item| v.changed(item))
        .filter_map(|item| intern(&item.key))
        .collect();
    let reset = (!reset.is_empty()).then(|| Message::Item(Msg::ResetGroup(reset)));
    pages::settings_card(title, reset, rows)
}

/// The sections plugins and modules added, below the plugin list: each with its items.
pub fn extra_sections<'a>(v: &View<'a>) -> Vec<Element<'a, Message>> {
    v.schema
        .sections
        .iter()
        .filter(|section| !super::is_core_section(&section.id))
        .map(|section| {
            let rows: Vec<Element<'a, Message>> = section
                .items
                .iter()
                .filter(|item| item.visible(&v.when))
                .filter_map(|item| item_row(v, item, None))
                .collect();
            let reset: Vec<&'static str> = section
                .items
                .iter()
                .filter(|item| v.changed(item))
                .filter_map(|item| intern(&item.key))
                .collect();
            let title = v.catalog.shown(&section.title);
            let reset = (!reset.is_empty()).then(|| Message::Item(Msg::ResetGroup(reset)));
            pages::settings_card(&title, reset, rows)
        })
        .collect()
}
