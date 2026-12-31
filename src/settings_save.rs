// SPDX-License-Identifier: GPL-3.0-or-later
//! The save rules of the settings dialog.
//!
//! A page is in one of two modes ([`PageMode`], `Category::mode`):
//!
//! * `Immediate`: a change applies at once and is written as before. The dialog shows the
//!   toast "Saved: <what> · Undo" ([`Toast`]); undo puts the old value back and writes it.
//! * `Confirm` (secrets, sharing, policy, rights, AI, plugins): changes collect in a
//!   [`Pending`] set. Nothing is written before "Apply" in the confirm bar; "Discard" drops the
//!   set. Leaving the page, closing the dialog or quitting Patina with a pending set asks first
//!   (`Leaving`).
//!
//! What a page has to do (see `docs/settings-pages.md`): nothing for plain settings and for
//! items of the schema, they are staged by the dialog. A page that changes the settings in its
//! own `update` returns `Outcome::Apply(settings)` as before; on a confirm page the dialog stages
//! it (the page is drawn with the staged settings, so its controls show the pending values).
//! A page whose messages do something else (a request to the application) says which of them
//! wait for "Apply" in [`stage_label`]: the message is kept and replayed on "Apply".

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use patina_settings::{Kind, Schema, Value};

use crate::config::{self, Settings};
use crate::i18n::tr;
use crate::settings_app::{items, Catalog};
use crate::settings_ui::{Category, Message};

/// How a page saves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageMode {
    /// A change applies at once (toast with "Undo", "reset" per field).
    Immediate,
    /// Changes wait in the confirm bar until "Apply".
    Confirm,
}

/// How long the toast stays.
pub const TOAST_FOR: Duration = crate::ui::TOAST_FOR;

/// One line of a list of changes: what, the old and the new value as text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub from: String,
    pub to: String,
    /// The settings key, when the row is one (marks the field as "not applied yet").
    pub key: Option<String>,
}

/// A message of a confirm page that waits for "Apply" instead of running at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Staged {
    pub row: Row,
    pub message: Message,
}

/// What a confirm page changed and has not applied yet.
#[derive(Clone, Debug, Default)]
pub struct Pending {
    /// The settings when the first change was made, and with all changes.
    settings: Option<(Settings, Settings)>,
    /// Values of items that modules and plugins own: (old, new).
    extra: BTreeMap<String, (Value, Value)>,
    /// Messages that wait.
    messages: Vec<Staged>,
    /// The rows of the settings and extra changes, worked out when they were staged.
    rows: Vec<Row>,
    /// When the set became non-empty (the pulse of "Apply" starts there).
    since: Option<Instant>,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        self.settings.is_none() && self.extra.is_empty() && self.messages.is_empty()
    }

    /// How many changes wait.
    pub fn count(&self) -> usize {
        self.rows.len() + self.messages.len()
    }

    /// The changes, in the order they were made (settings first, then messages).
    pub fn rows(&self) -> Vec<&Row> {
        self.rows
            .iter()
            .chain(self.messages.iter().map(|s| &s.row))
            .collect()
    }

    /// The settings the page is drawn with: the staged ones, or `current`.
    pub fn effective<'a>(&'a self, current: &'a Settings) -> &'a Settings {
        self.settings.as_ref().map_or(current, |(_, staged)| staged)
    }

    /// The staged value of an item of modules and plugins.
    pub fn extra_value(&self, key: &str) -> Option<&Value> {
        self.extra.get(key).map(|(_, new)| new)
    }

    /// The staged values of modules and plugins (they overlay the stored ones).
    pub fn extras(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.extra.iter().map(|(key, (_, new))| (key, new))
    }

    /// Whether the item or row with this key waits.
    pub fn has_key(&self, key: &str) -> bool {
        self.rows.iter().any(|r| r.key.as_deref() == Some(key))
    }

    /// Whether a staged message satisfies `pred` (a page draws a pending removal differently).
    pub fn has_message(&self, pred: impl Fn(&Message) -> bool) -> bool {
        self.messages.iter().any(|s| pred(&s.message))
    }

    /// The keys of the items that wait, with their labels as shown.
    pub fn keyed(&self) -> Vec<(String, String)> {
        self.rows
            .iter()
            .filter_map(|r| Some((r.label.clone(), r.key.clone()?)))
            .collect()
    }

    /// Time since the set began, for the pulse.
    pub fn elapsed(&self, now: Instant) -> Duration {
        self.since.map_or(Duration::ZERO, |s| now.duration_since(s))
    }

    fn touch(&mut self, now: Instant) {
        if self.since.is_none() {
            self.since = Some(now);
        }
    }

    /// The staged settings are `new` (a page's `update` made them out of the effective ones).
    /// A change back to the first state empties the set again.
    pub fn stage_settings(
        &mut self,
        current: &Settings,
        new: Settings,
        schema: &Schema,
        catalog: &Catalog,
        now: Instant,
    ) {
        let base = self
            .settings
            .take()
            .map_or_else(|| current.clone(), |(base, _)| base);
        if base == new {
            self.settings = None;
            self.rows.clear();
        } else {
            self.settings = Some((base.clone(), new.clone()));
            self.rows = diff_rows(&base, &new, schema, catalog);
            self.touch(now);
        }
        self.after_change(schema, catalog);
    }

    /// New values of items of modules and plugins; `old` are the values before the first stage.
    pub fn stage_extra(
        &mut self,
        changes: Vec<(String, Value)>,
        old: &BTreeMap<String, Value>,
        schema: &Schema,
        catalog: &Catalog,
        now: Instant,
    ) {
        for (key, value) in changes {
            let before = self
                .extra
                .get(&key)
                .map(|(before, _)| before.clone())
                .or_else(|| old.get(&key).cloned());
            let Some(before) = before else { continue };
            if before == value {
                self.extra.remove(&key);
            } else {
                self.extra.insert(key, (before, value));
                self.touch(now);
            }
        }
        self.after_change(schema, catalog);
    }

    /// Keeps the message for "Apply" (a second one of the same page and label replaces the first).
    pub fn stage_message(&mut self, row: Row, message: Message, now: Instant) {
        self.messages.retain(|s| s.row.label != row.label);
        self.messages.push(Staged { row, message });
        self.touch(now);
    }

    fn after_change(&mut self, schema: &Schema, catalog: &Catalog) {
        let mut extra_rows: Vec<Row> = self
            .extra
            .iter()
            .map(|(key, (from, to))| Row {
                label: label_of(schema, catalog, key),
                from: value_text(schema, catalog, key, from),
                to: value_text(schema, catalog, key, to),
                key: Some(key.clone()),
            })
            .collect();
        self.rows.retain(|r| {
            !r.key
                .as_ref()
                .is_some_and(|k| self.extra.contains_key(k.as_str()))
        });
        self.rows.append(&mut extra_rows);
        if self.is_empty() {
            self.since = None;
        }
    }

    /// Everything that waits, to be run on "Apply": the new settings (put over `current`, which
    /// may have moved on), the values of modules and plugins and the messages. The set is empty
    /// afterwards.
    pub fn take(&mut self, current: &Settings) -> Taken {
        let settings = self
            .settings
            .take()
            .map(|(base, staged)| patch(current, &base, &staged));
        let extra = std::mem::take(&mut self.extra)
            .into_iter()
            .map(|(key, (_, new))| (key, new))
            .collect();
        let messages = std::mem::take(&mut self.messages)
            .into_iter()
            .map(|s| s.message)
            .collect();
        self.rows.clear();
        self.since = None;
        Taken {
            settings,
            extra,
            messages,
        }
    }

    /// Drops everything that waits.
    pub fn discard(&mut self) {
        *self = Self::default();
    }
}

/// What "Apply" runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taken {
    pub settings: Option<Settings>,
    pub extra: Vec<(String, Value)>,
    pub messages: Vec<Message>,
}

/// `current` with the changes that turn `base` into `staged`. When nothing else changed in
/// between (the usual case) that is `staged` itself; otherwise only the keys that differ are
/// set, so a change made elsewhere meanwhile (the panel's place, a reload) is kept.
pub fn patch(current: &Settings, base: &Settings, staged: &Settings) -> Settings {
    if current == base {
        return staged.clone();
    }
    let before = entries_of(base);
    let changes: Vec<(String, config::Value)> = entries_of(staged)
        .into_iter()
        .filter(|(key, value)| before.get(key) != Some(value))
        .collect();
    let text = patch_text(&changes);
    let patched = config::apply_keys(&text, current);
    // What the keys cannot say (lists that are no keys) goes with `staged` when nothing else
    // of `current` differs from `base` there: the keys are the whole truth otherwise.
    patched
}

fn entries_of(settings: &Settings) -> BTreeMap<String, config::Value> {
    config::entries(&config::serialize(settings))
        .into_iter()
        .collect()
}

fn patch_text(changes: &[(String, config::Value)]) -> String {
    let mut by_table: BTreeMap<&str, String> = BTreeMap::new();
    for (key, value) in changes {
        let Some((table, name)) = key.split_once('.') else {
            continue;
        };
        by_table
            .entry(table)
            .or_default()
            .push_str(&format!("{name} = {}\n", config::value_text(value)));
    }
    by_table
        .into_iter()
        .map(|(table, lines)| format!("[{table}]\n{lines}\n"))
        .collect()
}

/// The rows that tell what turns `from` into `to`, by setting.
pub fn diff_rows(from: &Settings, to: &Settings, schema: &Schema, catalog: &Catalog) -> Vec<Row> {
    let before = entries_of(from);
    entries_of(to)
        .into_iter()
        .filter(|(key, value)| before.get(key) != Some(value))
        .map(|(key, value)| {
            let old = before.get(&key);
            Row {
                label: label_of(schema, catalog, &key),
                from: old.map_or_else(String::new, |v| config_text(schema, catalog, &key, v)),
                to: config_text(schema, catalog, &key, &value),
                key: Some(key),
            }
        })
        .collect()
}

fn label_of(schema: &Schema, catalog: &Catalog, key: &str) -> String {
    schema
        .item(key)
        .map_or_else(|| key.to_owned(), |item| catalog.shown(&item.title))
}

fn config_text(schema: &Schema, catalog: &Catalog, key: &str, value: &config::Value) -> String {
    let plain = match value {
        config::Value::Str(s) => Value::Text(s.clone()),
        config::Value::Bool(b) => Value::Bool(*b),
        config::Value::Int(i) => Value::Int(*i),
        config::Value::Float(f) => Value::Float(f64::from(*f)),
        config::Value::Array(a) => Value::List(a.iter().cloned().map(Value::Text).collect()),
    };
    value_text(schema, catalog, key, &plain)
}

/// A value as a person reads it: "on", the title of a choice, the text, the list joined.
pub fn value_text(schema: &Schema, catalog: &Catalog, key: &str, value: &Value) -> String {
    match value {
        Value::Bool(true) => tr("on").to_owned(),
        Value::Bool(false) => tr("off").to_owned(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Text(t) => match schema.item(key).map(|item| &item.kind) {
            Some(Kind::Choice(choices)) => choices
                .iter()
                .find(|c| &c.value == t)
                .map_or_else(|| t.clone(), |c| catalog.shown(&c.title)),
            _ if t.is_empty() => tr("empty").to_owned(),
            _ => t.clone(),
        },
        Value::List(items) => {
            if items.is_empty() {
                tr("empty").to_owned()
            } else {
                items
                    .iter()
                    .map(|i| value_text(schema, catalog, "", i))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }
}

/// The toast after "Apply".
pub fn applied_text(count: usize) -> String {
    tr("Applied: {changes}").replace("{changes}", &crate::ui::count_text(count))
}

/// What the toast can take back.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo {
    /// The settings before and after: undo patches the old values over the current ones.
    Settings {
        before: Box<Settings>,
        after: Box<Settings>,
    },
    /// Values of modules and plugins: the old ones.
    Extra(Vec<(String, Value)>),
}

/// "Saved: <what> · Undo", shown at the bottom of the dialog for [`TOAST_FOR`].
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub undo: Option<Undo>,
    pub since: Instant,
}

impl Toast {
    /// The toast for these changes (`None` when nothing changed that a person asked for).
    pub fn of(rows: &[Row], undo: Undo, now: Instant) -> Option<Self> {
        let what = match rows {
            [] => return None,
            [one] => format!("{} „{}“", one.label, one.to),
            many => tr("{count} settings").replace("{count}", &many.len().to_string()),
        };
        Some(Self {
            text: tr("Saved: {what}").replace("{what}", &what),
            undo: Some(undo),
            since: now,
        })
    }

    pub fn expired(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= TOAST_FOR
    }
}

/// What a click on "Undo" does with the settings now.
pub fn undone(current: &Settings, before: &Settings, after: &Settings) -> Settings {
    patch(current, after, before)
}

/// What the dialog was asked to do while a pending set waits.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Close,
    Select(Category),
    Quit,
}

/// The dialog "Unsaved changes" (mockup 02): what the user wanted and which button has the
/// keyboard focus (`None` until Tab: Enter then does nothing).
#[derive(Clone, Debug, PartialEq)]
pub struct Leaving {
    pub then: Then,
    pub focus: Option<usize>,
}

/// The buttons of the dialog, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Cancel,
    Discard,
    Apply,
}

impl Choice {
    pub const ALL: [Choice; 3] = [Choice::Cancel, Choice::Discard, Choice::Apply];
}

impl Leaving {
    pub fn new(then: Then) -> Self {
        Self { then, focus: None }
    }

    /// Tab (or Shift+Tab) moves the focus along the buttons.
    pub fn step(&mut self, forward: bool) {
        let n = Choice::ALL.len();
        self.focus = Some(match (self.focus, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        });
    }

    /// Enter: the focused button; nothing when none has the focus.
    pub fn enter(&self) -> Option<Choice> {
        self.focus.map(|i| Choice::ALL[i])
    }
}

/// Which messages of a confirm page wait for "Apply" instead of running at once, with the row
/// the bar and the dialog list. A page adds its own arms here; the message is replayed as it is.
pub fn stage_label(page: Category, message: &Message) -> Option<Row> {
    use crate::settings_rights as rights;
    match (page, message) {
        (Category::Rights, Message::Rights(rights::Msg::Revoke(key))) => Some(Row {
            label: tr("Take answer back").to_owned(),
            from: String::new(),
            to: rights::row_title(key),
            key: None,
        }),
        _ => None,
    }
}

/// Whether a message of the generated pages is a change of a setting (the dialog stages the
/// settings it leads to; nothing to do here, kept for pages that want to ask).
pub fn is_item_change(message: &Message) -> bool {
    matches!(
        message,
        Message::Item(items::Msg::Set(..) | items::Msg::ResetGroup(..))
    )
}

#[cfg(test)]
mod tests;
