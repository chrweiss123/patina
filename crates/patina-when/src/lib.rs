// SPDX-License-Identifier: GPL-3.0-or-later
//! The `when` expressions and the context they are evaluated in (commands, settings, dock points).
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//! This is the stub the other crates build against: the signatures are final, the parser is
//! written by the owner of this crate and replaces the body.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A parsed expression such as `pane.is_ssh && module.ai.enabled` or `focus == "terminal"`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct When {
    source: String,
}

/// Why an expression does not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhenError(pub String);

/// The values the expressions read: `pane.kind`, `pane.is_ssh`, `focus`, `selection`, `module.<id>.enabled`, ...
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    values: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Text(String),
}

impl Context {
    pub fn set(&mut self, key: &str, v: Value) {
        self.values.insert(key.to_owned(), v);
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }
}

impl When {
    /// Always true (the empty expression).
    pub fn always() -> When {
        When::default()
    }
    pub fn parse(s: &str) -> Result<When, WhenError> {
        Ok(When {
            source: s.trim().to_owned(),
        })
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    /// Stub: true. The real evaluator reads `ctx`.
    pub fn eval(&self, _ctx: &Context) -> bool {
        true
    }
    /// True unless the two expressions can never both be true (conservative: when unsure, true).
    pub fn may_overlap(&self, _other: &When) -> bool {
        true
    }
}
