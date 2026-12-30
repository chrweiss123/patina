// SPDX-License-Identifier: GPL-3.0-or-later
//! The schema: sections owned by modules, each with items.

use crate::value::{Kind, Value, MAX_DEPTH};
use patina_ids::{valid_id, ModuleId, MsgRef, Right};
use patina_when::{Context, When};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// One setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// `terminal.font_size`: dotted, unique, ASCII `[a-z0-9._-]`. The file holds it as the key
    /// `font_size` in the table `[terminal]`.
    pub key: String,
    pub title: MsgRef,
    pub help: Option<MsgRef>,
    pub kind: Kind,
    pub default: Value,
    /// The item is shown only while this is true.
    pub when: When,
    /// A change needs a restart (the page says so).
    pub restart: bool,
    /// The right a policy locks to pin this item.
    pub lock: Option<Right>,
}

impl Item {
    pub fn new(key: &str, title: &str, kind: Kind, default: Value) -> Self {
        Self {
            key: key.to_owned(),
            title: MsgRef::new(title),
            help: None,
            kind,
            default,
            when: When::always(),
            restart: false,
            lock: None,
        }
    }
    pub fn help(mut self, id: &str) -> Self {
        self.help = Some(MsgRef::new(id));
        self
    }
    /// Panics on an expression that does not parse: expressions are written in code.
    pub fn when(mut self, expr: &str) -> Self {
        self.when = When::parse(expr).expect("a valid `when` expression");
        self
    }
    pub fn restart(mut self) -> Self {
        self.restart = true;
        self
    }
    pub fn lock(mut self, right: &str) -> Self {
        self.lock = Some(Right(right.to_owned()));
        self
    }
    /// Whether the item is shown in this context.
    pub fn visible(&self, ctx: &Context) -> bool {
        self.when.eval(ctx)
    }
}

/// A group of items, owned by a module; gone when the module is switched off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub owner: ModuleId,
    pub title: MsgRef,
    pub items: Vec<Item>,
    /// Lower first; equal orders sort by id.
    pub order: u32,
}

impl Section {
    pub fn new(id: &str, owner: &str, title: &str, order: u32) -> Self {
        Self {
            id: id.to_owned(),
            owner: ModuleId(owner.to_owned()),
            title: MsgRef::new(title),
            items: Vec::new(),
            order,
        }
    }
    pub fn item(mut self, item: Item) -> Self {
        self.items.push(item);
        self
    }
}

/// What is wrong with a schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SchemaError {
    BadId(String),
    DuplicateSection(String),
    DuplicateKey(String),
    /// `a.b` is an item and `a.b.c` another: the file could not hold both.
    KeyIsPrefix {
        key: String,
        other: String,
    },
    /// Empty range, zero or negative step, a NaN or an empty or duplicate choice.
    BadKind(String),
    /// The default does not pass its own kind.
    BadDefault {
        key: String,
        why: String,
    },
    BadLock(String),
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchemaError::BadId(id) => write!(f, "not a valid id: {id:?}"),
            SchemaError::DuplicateSection(id) => write!(f, "section {id:?} exists twice"),
            SchemaError::DuplicateKey(k) => write!(f, "key {k:?} exists twice"),
            SchemaError::KeyIsPrefix { key, other } => {
                write!(f, "key {key:?} is the start of key {other:?}")
            }
            SchemaError::BadKind(k) => write!(f, "item {k:?}: the kind is not usable"),
            SchemaError::BadDefault { key, why } => write!(f, "item {key:?}: the default {why}"),
            SchemaError::BadLock(k) => write!(f, "item {k:?}: the lock is not a valid right"),
        }
    }
}
impl std::error::Error for SchemaError {}

/// All sections of the enabled modules, in display order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Schema {
    pub sections: Vec<Section>,
}

/// Collects sections and checks them all at once.
#[derive(Default)]
pub struct SchemaBuilder {
    sections: Vec<Section>,
}

impl SchemaBuilder {
    pub fn section(mut self, s: Section) -> Self {
        self.sections.push(s);
        self
    }
    pub fn build(self) -> Result<Schema, Vec<SchemaError>> {
        let mut schema = Schema::default();
        let mut errors = Vec::new();
        for s in self.sections {
            if let Err(e) = schema.add_section(s) {
                errors.extend(e);
            }
        }
        if errors.is_empty() {
            Ok(schema)
        } else {
            Err(errors)
        }
    }
}

impl Schema {
    pub fn builder() -> SchemaBuilder {
        SchemaBuilder::default()
    }

    /// Adds a section (a module was switched on). Nothing changes when it is refused. The
    /// defaults are stored in their normal form.
    pub fn add_section(&mut self, mut section: Section) -> Result<(), Vec<SchemaError>> {
        let mut errors = Vec::new();
        if !valid_id(&section.id) {
            errors.push(SchemaError::BadId(section.id.clone()));
        }
        if self.sections.iter().any(|s| s.id == section.id) {
            errors.push(SchemaError::DuplicateSection(section.id.clone()));
        }
        let mut keys: BTreeSet<String> = self.items().map(|i| i.key.clone()).collect();
        for item in &mut section.items {
            check_item(item, &mut keys, &mut errors);
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        self.sections.push(section);
        self.sections
            .sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        Ok(())
    }

    /// Removes the sections of a module (switched off).
    pub fn remove_owner(&mut self, owner: &ModuleId) {
        self.sections.retain(|s| &s.owner != owner);
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flat_map(|s| s.items.iter())
    }

    pub fn item(&self, key: &str) -> Option<&Item> {
        self.items().find(|i| i.key == key)
    }

    /// The section that holds `key`.
    pub fn section_of(&self, key: &str) -> Option<&Section> {
        self.sections
            .iter()
            .find(|s| s.items.iter().any(|i| i.key == key))
    }
}

fn check_item(item: &mut Item, keys: &mut BTreeSet<String>, errors: &mut Vec<SchemaError>) {
    let key = item.key.clone();
    let key = key.as_str();
    if !valid_id(key) {
        errors.push(SchemaError::BadId(key.to_owned()));
        return;
    }
    if keys.contains(key) {
        errors.push(SchemaError::DuplicateKey(key.to_owned()));
        return;
    }
    let mut prefix = key;
    while let Some((head, _)) = prefix.rsplit_once('.') {
        if keys.contains(head) {
            errors.push(SchemaError::KeyIsPrefix {
                key: head.to_owned(),
                other: key.to_owned(),
            });
        }
        prefix = head;
    }
    let below = format!("{key}.");
    if let Some(other) = keys.range(below.clone()..).next() {
        if other.starts_with(&below) {
            errors.push(SchemaError::KeyIsPrefix {
                key: key.to_owned(),
                other: other.clone(),
            });
        }
    }
    keys.insert(key.to_owned());
    if !kind_ok(&item.kind, 0) {
        errors.push(SchemaError::BadKind(item.key.clone()));
        return;
    }
    if item.lock.as_ref().is_some_and(|r| !right_ok(&r.0)) {
        errors.push(SchemaError::BadLock(item.key.clone()));
    }
    match item.kind.validate(&item.default) {
        Ok(normal) => item.default = normal,
        Err(why) => errors.push(SchemaError::BadDefault {
            key: item.key.clone(),
            why: why.to_string(),
        }),
    }
}

/// A right is an id; a policy pattern may end in `.*`, an item's lock must not.
fn right_ok(r: &str) -> bool {
    valid_id(r)
}

fn kind_ok(kind: &Kind, depth: usize) -> bool {
    match kind {
        Kind::Int { min, max, step } => min <= max && *step > 0,
        Kind::Float { min, max, step } => {
            min.is_finite() && max.is_finite() && min <= max && step.is_finite() && *step > 0.0
        }
        Kind::Choice(list) => {
            let mut seen = BTreeSet::new();
            !list.is_empty() && list.iter().all(|c| seen.insert(c.value.as_str()))
        }
        Kind::List(inner) => depth < MAX_DEPTH && kind_ok(inner, depth + 1),
        _ => true,
    }
}
