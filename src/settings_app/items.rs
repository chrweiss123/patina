// SPDX-License-Identifier: GPL-3.0-or-later
//! What the controls of the generated pages do: set a value, type a number or a text, edit a
//! list, reset an item or a group. A value is checked against the kind and the bounds of its
//! item; the result is new `Settings` (a core key) or the values of a module or plugin.

use super::{bridge, rights, schema};
use crate::config::Settings;
use crate::settings_pages::SaveTimer;
use iced::widget::text_editor;
use iced::Subscription;
use patina_settings::{Item, Kind, Schema, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::Instant;

/// Most keys of modules and plugins that get a `'static` name (ids of controls need one).
const MAX_INTERNED: usize = 4096;

/// The `'static` form of a key: the table's own for a core key, else one kept for good (bounded).
pub fn intern(key: &str) -> Option<&'static str> {
    if let Some(row) = schema::row_of(key) {
        return Some(row.key);
    }
    static KEYS: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut keys = KEYS.lock().ok()?;
    if let Some(known) = keys.get(key) {
        return Some(known);
    }
    if keys.len() >= MAX_INTERNED {
        return None;
    }
    let leaked: &'static str = Box::leak(key.to_owned().into_boxed_str());
    keys.insert(leaked);
    Some(leaked)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A control chose a value.
    Set(&'static str, Value),
    /// Text typed into a number field.
    Input(&'static str, String),
    /// Text typed into a text or path field.
    Text(&'static str, String),
    /// An edit in the editor of a list.
    Area(&'static str, text_editor::Action),
    /// Enter in a number field that applies when it is done (see [`deferred`]).
    Submit(&'static str),
    /// "Reset" of a group: these items go back to their defaults.
    ResetGroup(Vec<&'static str>),
    Tick(Instant),
    /// A button of an item (a plugin's button).
    Press(&'static str),
}

/// What the application has to do with a change.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "a short-lived return value, never stored or collected"
)]
pub enum Out {
    Apply(Settings),
    /// Values of items that are not core settings (modules, plugins), by key.
    Extra(Vec<(String, Value)>),
}

/// Typed text that is not a value (yet), and the editors of the lists.
#[derive(Default)]
pub struct State {
    /// Numbers typed that are no valid value, text typed that waits for its pause.
    pub text: BTreeMap<&'static str, String>,
    /// Why the typed text of an item is refused.
    pub errors: BTreeMap<&'static str, String>,
    pub areas: BTreeMap<&'static str, text_editor::Content>,
    /// Values of modules and plugins that were applied together with something else (a flush
    /// when a page is left or the dialog closes); the dialog hands them on ([`State::take_extra`]).
    extra: Vec<(String, Value)>,
    save: SaveTimer,
}

/// Numbers the user types digit by digit, which would change the window under their fingers
/// (the interface size): they apply on Enter or when the field is left.
pub fn deferred(key: &str) -> bool {
    key == "appearance.ui_scale"
}

fn parse(kind: &Kind, text: &str) -> Option<Value> {
    let text = text.trim().trim_end_matches('%').trim_end();
    match kind {
        Kind::Int { .. } => text.parse().ok().map(Value::Int),
        Kind::Float { .. } => text.replace(',', ".").parse().ok().map(Value::Float),
        _ => None,
    }
}

fn lines(content: &text_editor::Content) -> Value {
    Value::List(
        content
            .text()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| Value::Text(l.to_owned()))
            .collect(),
    )
}

fn joined(value: &Value) -> String {
    match value {
        Value::List(items) => items
            .iter()
            .filter_map(|i| match i {
                Value::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Whether the items of this kind are edited as lines of text.
pub fn is_lines(kind: &Kind) -> bool {
    matches!(kind, Kind::List(inner) if matches!(**inner, Kind::Text { .. } | Kind::Path))
}

/// The message of a refused value, as the page shows it.
pub fn why(kind: &Kind, error: &patina_settings::Invalid) -> String {
    use crate::i18n::{fill, tr};
    use patina_settings::Invalid;
    match (kind, error) {
        (Kind::Int { min, max, .. }, Invalid::OutOfRange { .. } | Invalid::WrongType { .. }) => {
            fill(
                tr("Enter a whole number from {min} to {max}."),
                &[("min", &min.to_string()), ("max", &max.to_string())],
            )
        }
        (Kind::Float { min, max, .. }, Invalid::OutOfRange { .. } | Invalid::WrongType { .. }) => {
            fill(
                tr("Enter a number from {min} to {max}."),
                &[("min", &min.to_string()), ("max", &max.to_string())],
            )
        }
        _ => error.to_string(),
    }
}

impl State {
    /// Fills the editors of the list items that are not being edited with their values.
    pub fn refresh(&mut self, schema: &Schema, values: &BTreeMap<String, Value>) {
        if self.save.pending() {
            return;
        }
        self.areas.clear();
        self.text.clear();
        self.errors.clear();
        for item in schema.items().filter(|i| is_lines(&i.kind)) {
            if let (Some(key), Some(value)) = (intern(&item.key), values.get(&item.key)) {
                self.areas
                    .insert(key, text_editor::Content::with_text(&joined(value)));
            }
        }
    }

    /// Forgets what was typed (the settings changed from outside).
    pub fn clear(&mut self, schema: &Schema, values: &BTreeMap<String, Value>) {
        self.save.clear();
        self.refresh(schema, values);
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
    }

    /// Checks and applies changes (`None`: nothing changed).
    fn commit(
        &mut self,
        schema: &Schema,
        current: &Settings,
        values: &BTreeMap<String, Value>,
        changes: Vec<(&'static str, Value)>,
    ) -> Option<Out> {
        let mut core = Vec::new();
        let mut extra = Vec::new();
        for (key, value) in changes {
            let Some(item) = schema.item(key) else {
                continue;
            };
            if item.lock.as_ref().is_some_and(|r| rights::locked(&r.0)) {
                continue;
            }
            match item.kind.validate(&value) {
                Ok(value) => {
                    self.text.remove(key);
                    self.errors.remove(key);
                    if values.get(key) != Some(&value) {
                        if bridge::is_plain(key) {
                            core.push((key, value));
                        } else {
                            extra.push((key.to_owned(), value));
                        }
                    }
                }
                Err(error) => {
                    self.errors.insert(key, why(&item.kind, &error));
                }
            }
        }
        if core.is_empty() {
            return (!extra.is_empty()).then_some(Out::Extra(extra));
        }
        // Core values and values of plugins together: the settings go out, the others wait for
        // `take_extra`, so neither is dropped.
        self.extra.extend(extra);
        let next = bridge::apply(current, core.iter().map(|(k, v)| (*k, v)));
        (&next != current).then_some(Out::Apply(next))
    }

    /// The values of modules and plugins that were applied without an `Out` of their own.
    pub fn take_extra(&mut self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.extra)
    }

    /// Applies the numbers typed into the fields of [`deferred`] keys (`only`: just this one),
    /// and gives up the text that is no value: the field shows the setting again.
    pub fn commit_deferred(
        &mut self,
        schema: &Schema,
        current: &Settings,
        values: &BTreeMap<String, Value>,
        only: Option<&'static str>,
    ) -> Option<Out> {
        let keys: Vec<&'static str> = self
            .text
            .keys()
            .copied()
            .filter(|k| deferred(k) && only.is_none_or(|o| o == *k))
            .collect();
        let mut changes = Vec::new();
        for key in keys {
            let text = self.text.remove(key)?;
            self.errors.remove(key);
            let value = schema.item(key).and_then(|i| parse(&i.kind, &text));
            if let Some(value) = value {
                changes.push((key, value));
            }
        }
        self.commit(schema, current, values, changes)
    }

    /// Applies the typed texts that wait (the page is left, the dialog closes, typing paused).
    pub fn flush(
        &mut self,
        schema: &Schema,
        current: &Settings,
        values: &BTreeMap<String, Value>,
    ) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let mut changes = Vec::new();
        for (key, text) in &self.text {
            if let Some(item) = schema.item(key) {
                if matches!(item.kind, Kind::Text { .. } | Kind::Path) {
                    changes.push((*key, Value::Text(text.clone())));
                }
            }
        }
        for (key, content) in &self.areas {
            if schema.item(key).is_some_and(|i| is_lines(&i.kind)) {
                let value = lines(content);
                if values.get(*key) != Some(&value) {
                    changes.push((*key, value));
                }
            }
        }
        match self.commit(schema, current, values, changes) {
            Some(Out::Apply(settings)) => Some(settings),
            Some(Out::Extra(extra)) => {
                self.extra.extend(extra);
                None
            }
            None => None,
        }
    }

    pub fn update(
        &mut self,
        msg: Msg,
        schema: &Schema,
        current: &Settings,
        values: &BTreeMap<String, Value>,
    ) -> Option<Out> {
        match msg {
            Msg::Set(key, value) => {
                // Text typed before goes along with this change, so it is not undone.
                self.commit(schema, current, values, vec![(key, value)])
            }
            Msg::Input(key, text) => {
                let item = schema.item(key)?;
                if deferred(key) {
                    match parse(&item.kind, &text) {
                        Some(value) if item.kind.validate(&value).is_ok() => {
                            self.errors.remove(key);
                        }
                        _ => {
                            let error = patina_settings::Invalid::WrongType {
                                expected: "a number",
                            };
                            self.errors.insert(key, why(&item.kind, &error));
                        }
                    }
                    self.text.insert(key, text);
                    return None;
                }
                match parse(&item.kind, &text) {
                    Some(value) => {
                        let out = self.commit(schema, current, values, vec![(key, value)]);
                        // Valid but unchanged: the field shows the value, not the typed text.
                        if !self.errors.contains_key(key) {
                            self.text.remove(key);
                        } else {
                            self.text.insert(key, text);
                        }
                        out
                    }
                    None => {
                        let kind = &item.kind;
                        let error = patina_settings::Invalid::WrongType {
                            expected: "a number",
                        };
                        self.errors.insert(key, why(kind, &error));
                        self.text.insert(key, text);
                        None
                    }
                }
            }
            Msg::Submit(key) => self.commit_deferred(schema, current, values, Some(key)),
            Msg::Text(key, text) => {
                self.text.insert(key, text);
                self.errors.remove(key);
                self.save.touch();
                None
            }
            Msg::Area(key, action) => {
                let edit = action.is_edit();
                self.areas.get_mut(key)?.perform(action);
                if edit {
                    self.save.touch();
                }
                None
            }
            Msg::ResetGroup(keys) => {
                let changes = keys
                    .into_iter()
                    .filter_map(|key| {
                        let item: &Item = schema.item(key)?;
                        Some((key, item.default.clone()))
                    })
                    .collect();
                let out = self.commit(schema, current, values, changes);
                self.refresh_after_reset(schema, values);
                out
            }
            Msg::Tick(now) if self.save.due(now) => match self.flush(schema, current, values) {
                Some(settings) => Some(Out::Apply(settings)),
                None => {
                    let extra = self.take_extra();
                    (!extra.is_empty()).then_some(Out::Extra(extra))
                }
            },
            Msg::Tick(_) => None,
            // The dialog hands a press on (`Outcome::Plugins`); nothing changes here.
            Msg::Press(_) => None,
        }
    }

    fn refresh_after_reset(&mut self, schema: &Schema, values: &BTreeMap<String, Value>) {
        self.save.clear();
        self.refresh(schema, values);
    }
}
