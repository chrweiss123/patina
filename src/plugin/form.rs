// SPDX-License-Identifier: GPL-3.0-or-later
// stub: replaced by p22-forms
//! Forms in plugin sidebars (built on the branch of the forms; this stub only keeps the
//! interface so the sidebars compile: every form is refused).

use serde_json::Value;

pub struct Form;

pub struct FormState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormMsg {}

/// Reads a `{"type": "form"}` node.
pub fn parse(_value: &Value) -> Result<Form, String> {
    Err("forms are not supported".to_owned())
}

impl FormState {
    pub fn new(_form: &Form) -> Self {
        FormState
    }

    pub fn refresh(&mut self, _form: &Form) {}

    pub fn update(&mut self, _form: &Form, message: FormMsg) -> Option<Value> {
        match message {}
    }
}
