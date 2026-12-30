// SPDX-License-Identifier: GPL-3.0-or-later
//! The values over the defaults, and the settings file.

use crate::schema::Schema;
use crate::search::{self, Hit, Titles};
use crate::toml::{self, ProblemKind};
use crate::value::{Invalid, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Most problems reported for one file; the last one says that more were left out.
pub const MAX_ISSUES: usize = 100;
/// Most values of keys the schema does not know that are kept.
const MAX_UNKNOWN: usize = 1000;

/// A problem with the settings file. Nothing is dropped without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// 1-based; 0 when it concerns the whole file.
    pub line: usize,
    pub key: Option<String>,
    pub kind: IssueKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// Text the reader does not understand (the line is ignored).
    Syntax(&'static str),
    /// The key twice (the first value counts).
    Duplicate,
    /// No item of the schema (a module that is off, or a newer version). The value is kept and
    /// written back.
    UnknownKey,
    /// The value is refused; the default counts and the bad value is lost on the next save.
    Invalid(Invalid),
    /// More than [`crate::MAX_INPUT`] bytes: the file is not read at all.
    TooLarge,
    /// More problems than [`MAX_ISSUES`].
    TooMany,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: ", self.line)?;
        }
        if let Some(k) = &self.key {
            write!(f, "{k}: ")?;
        }
        match &self.kind {
            IssueKind::Syntax(why) => f.write_str(why),
            IssueKind::Duplicate => f.write_str("set twice, the first value counts"),
            IssueKind::UnknownKey => f.write_str("unknown setting, kept as it is"),
            IssueKind::Invalid(i) => write!(f, "value refused, {i}"),
            IssueKind::TooLarge => f.write_str("the file is too large and was not read"),
            IssueKind::TooMany => f.write_str("more problems follow"),
        }
    }
}

/// The values of all settings: what the user changed, over the defaults of the schema.
#[derive(Clone, Debug, Default)]
pub struct Store {
    defaults: BTreeMap<String, Value>,
    secret: BTreeSet<String>,
    lockable: BTreeSet<String>,
    /// Only values that differ from the default.
    values: BTreeMap<String, Value>,
    /// Values a policy pins; the user's value stays underneath.
    pinned: BTreeMap<String, Value>,
    /// Valid values of keys the schema lacks; written back by `to_toml`.
    unknown: BTreeMap<String, Value>,
    changed: BTreeSet<String>,
}

static MISSING: Value = Value::Bool(false);

impl Store {
    /// Everything at its default.
    pub fn new(schema: &Schema) -> Store {
        let mut s = Store::default();
        s.adopt_schema(schema);
        s
    }

    fn adopt_schema(&mut self, schema: &Schema) {
        self.defaults.clear();
        self.secret.clear();
        self.lockable.clear();
        for item in schema.items() {
            self.defaults.insert(item.key.clone(), item.default.clone());
            if matches!(item.kind, crate::Kind::Text { secret: true, .. }) {
                self.secret.insert(item.key.clone());
            }
            if item.lock.is_some() {
                self.lockable.insert(item.key.clone());
            }
        }
    }

    /// The value in force: pinned by a policy, else the user's, else the default. A key the
    /// schema lacks gives `false` (see [`Store::try_get`]).
    pub fn get(&self, key: &str) -> &Value {
        self.try_get(key).unwrap_or(&MISSING)
    }

    pub fn try_get(&self, key: &str) -> Option<&Value> {
        self.pinned
            .get(key)
            .or_else(|| self.values.get(key))
            .or_else(|| self.defaults.get(key))
    }

    pub fn get_bool(&self, key: &str) -> bool {
        matches!(self.get(key), Value::Bool(true))
    }
    pub fn get_int(&self, key: &str) -> i64 {
        match self.get(key) {
            Value::Int(i) => *i,
            _ => 0,
        }
    }
    pub fn get_float(&self, key: &str) -> f64 {
        match self.get(key) {
            Value::Float(f) => *f,
            Value::Int(i) => *i as f64,
            _ => 0.0,
        }
    }
    pub fn get_text(&self, key: &str) -> &str {
        match self.get(key) {
            Value::Text(s) => s,
            _ => "",
        }
    }

    /// Sets a value after checking it against the item's kind and bounds. A value equal to the
    /// default removes the user's value.
    pub fn set(&mut self, schema: &Schema, key: &str, v: Value) -> Result<(), Invalid> {
        let item = schema.item(key).ok_or(Invalid::UnknownKey)?;
        if self.pinned.contains_key(key) {
            return Err(Invalid::Locked);
        }
        let v = item.kind.validate(&v)?;
        self.store(key, v);
        Ok(())
    }

    fn store(&mut self, key: &str, v: Value) {
        let before = self.values.get(key).cloned();
        if self.defaults.get(key) == Some(&v) {
            self.values.remove(key);
        } else {
            self.values.insert(key.to_owned(), v);
        }
        if before.as_ref() != self.values.get(key) {
            self.changed.insert(key.to_owned());
        }
    }

    /// Back to the default (also for a key the policy pins: the user's value under it goes).
    pub fn reset(&mut self, key: &str) {
        if self.values.remove(key).is_some() {
            self.changed.insert(key.to_owned());
        }
    }

    /// Whether the value in force is the default.
    pub fn is_default(&self, key: &str) -> bool {
        self.try_get(key) == self.defaults.get(key)
    }

    pub fn is_pinned(&self, key: &str) -> bool {
        self.pinned.contains_key(key)
    }

    /// A policy pins `key` to `v`: `set` refuses it, and the file keeps the user's value. Only
    /// items that name a lock right can be pinned.
    pub fn pin(&mut self, schema: &Schema, key: &str, v: Value) -> Result<(), Invalid> {
        let item = schema.item(key).ok_or(Invalid::UnknownKey)?;
        if item.lock.is_none() {
            return Err(Invalid::NotLockable);
        }
        let v = item.kind.validate(&v)?;
        self.pinned.insert(key.to_owned(), v);
        Ok(())
    }

    pub fn unpin_all(&mut self) {
        self.pinned.clear();
    }

    /// The keys changed since the last call, sorted; the app saves when it is not empty.
    pub fn take_changes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.changed).into_iter().collect()
    }

    /// Keys of the file that the schema does not know (kept, written back).
    pub fn unknown(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.unknown.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Drops the values of unknown keys (the user asked for it).
    pub fn forget_unknown(&mut self) {
        if !self.unknown.is_empty() {
            let keys: Vec<String> = self.unknown.keys().cloned().collect();
            self.unknown.clear();
            self.changed.extend(keys);
        }
    }

    /// The schema changed (a module was switched on or off): defaults are renewed, values of
    /// removed items are kept as unknown, unknown values that an item now claims are checked
    /// and taken over (a bad one is reported and dropped).
    pub fn sync(&mut self, schema: &Schema) -> Vec<Issue> {
        let gone: Vec<String> = self
            .values
            .keys()
            .filter(|k| schema.item(k).is_none())
            .cloned()
            .collect();
        for k in gone {
            if let Some(v) = self.values.remove(&k) {
                self.unknown.insert(k, v);
            }
        }
        self.pinned.retain(|k, _| schema.item(k).is_some());
        self.adopt_schema(schema);
        let claimed: Vec<String> = self
            .unknown
            .keys()
            .filter(|k| schema.item(k).is_some())
            .cloned()
            .collect();
        let mut issues = Vec::new();
        for key in claimed {
            let v = self.unknown.remove(&key).expect("listed above");
            match self.accept(schema, &key, v) {
                Ok(Some(v)) => {
                    self.values.insert(key, v);
                }
                Ok(None) => {}
                Err(i) => issues.push(Issue {
                    line: 0,
                    key: Some(key),
                    kind: IssueKind::Invalid(i),
                }),
            }
        }
        // Defaults may have changed under values that now equal them.
        let same: Vec<String> = self
            .values
            .iter()
            .filter(|(k, v)| self.defaults.get(*k) == Some(*v))
            .map(|(k, _)| k.clone())
            .collect();
        for k in same {
            self.values.remove(&k);
        }
        issues
    }

    /// The value of a file for a known key: `None` when it is the default.
    fn accept(&self, schema: &Schema, key: &str, v: Value) -> Result<Option<Value>, Invalid> {
        let item = schema.item(key).ok_or(Invalid::UnknownKey)?;
        if self.secret.contains(key) {
            return Err(Invalid::Secret);
        }
        let v = item.kind.validate(&v)?;
        Ok((self.defaults.get(key) != Some(&v)).then_some(v))
    }

    /// The file text: only the user's values that differ from the default (never a secret,
    /// never a pinned value of a policy), and the unknown keys read earlier.
    pub fn to_toml(&self) -> String {
        let all = self
            .values
            .iter()
            .filter(|(k, _)| !self.secret.contains(*k))
            .chain(self.unknown.iter());
        toml::write(all.map(|(k, v)| (k.as_str(), v)))
    }

    /// Reads a settings file. Never fails: what cannot be used is reported as an [`Issue`],
    /// and a store with the defaults for it is returned. A key the schema lacks is kept (and
    /// written back by [`Store::to_toml`]); a bad value of a known key is not.
    pub fn from_toml(schema: &Schema, text: &str) -> (Store, Vec<Issue>) {
        let mut store = Store::new(schema);
        let (entries, problems) = toml::parse(text);
        let mut issues: Vec<Issue> = problems
            .into_iter()
            .map(|p| Issue {
                line: p.line,
                key: p.key,
                kind: match p.kind {
                    ProblemKind::Syntax(w) => IssueKind::Syntax(w),
                    ProblemKind::Duplicate => IssueKind::Duplicate,
                    ProblemKind::TooLarge => IssueKind::TooLarge,
                },
            })
            .collect();
        for e in entries {
            if schema.item(&e.key).is_none() {
                let kind = if store.unknown.len() >= MAX_UNKNOWN {
                    IssueKind::Invalid(Invalid::TooMany)
                } else {
                    store.unknown.insert(e.key.clone(), e.value);
                    IssueKind::UnknownKey
                };
                issues.push(Issue {
                    line: e.line,
                    key: Some(e.key),
                    kind,
                });
                continue;
            }
            match store.accept(schema, &e.key, e.value) {
                Ok(Some(v)) => {
                    store.values.insert(e.key, v);
                }
                Ok(None) => {}
                Err(i) => issues.push(Issue {
                    line: e.line,
                    key: Some(e.key),
                    kind: IssueKind::Invalid(i),
                }),
            }
        }
        issues.sort_by_key(|i| i.line);
        if issues.len() > MAX_ISSUES {
            issues.truncate(MAX_ISSUES);
            issues.push(Issue {
                line: 0,
                key: None,
                kind: IssueKind::TooMany,
            });
        }
        (store, issues)
    }

    /// The search of the settings window; see [`search::search`].
    pub fn search(schema: &Schema, catalog: &dyn Titles, query: &str) -> Vec<Hit> {
        search::search(schema, catalog, query)
    }
}
