// SPDX-License-Identifier: MIT OR Apache-2.0
//! Forms for plugin sidebars (API 3; a multiple choice, segments and inline fields API 4):
//! editors whose fields Patina draws in its own style.
//!
//! Build a form with [`Form::new`] and [`Field`]s, put its JSON ([`Form::json`]) into a sidebar
//! of the plugin, and read what the user did from the event Patina sends back ([`FormEvent`]).
//! The chapter "Forms" of the plugin book describes every key.
//!
//! ```
//! use patina_plugin_sdk::form::{Field, Form};
//!
//! let editor = Form::new("filters")
//!     .title("Filters")
//!     .field(Field::text("name", "Name").required())
//!     .field(
//!         Field::list("rules", "Rules")
//!             .entry_fields(vec![Field::text("pattern", "Pattern")])
//!             .toggle()
//!             .invert(),
//!     )
//!     .cancel();
//! assert_eq!(editor.json()["fields"][1]["toggle"], true);
//! ```

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::panel::Color;

/// A form: `{"type": "form", "id": …, "fields": […]}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Form(Map<String, Value>);

impl Form {
    /// A form with the given id (1 to 64 characters) and a submit button.
    pub fn new(id: &str) -> Self {
        let mut node = Map::new();
        node.insert("type".into(), json!("form"));
        node.insert("id".into(), json!(id));
        node.insert("fields".into(), json!([]));
        Form(node)
    }

    pub fn title(mut self, title: &str) -> Self {
        self.0.insert("title".into(), json!(title));
        self
    }

    pub fn field(mut self, field: Field) -> Self {
        if let Some(Value::Array(fields)) = self.0.get_mut("fields") {
            fields.push(field.0);
        }
        self
    }

    /// The submit button's label (instead of "Save").
    pub fn submit(mut self, label: &str) -> Self {
        self.0.insert("submit".into(), json!(label));
        self
    }

    /// No submit button (a live form).
    pub fn no_submit(mut self) -> Self {
        self.0.insert("submit".into(), json!(false));
        self
    }

    /// A cancel button: it puts back the values of the form and sends `form_cancel`.
    pub fn cancel(mut self) -> Self {
        self.0.insert("cancel".into(), json!(true));
        self
    }

    /// Every change sends `form_change`, not only a submit.
    pub fn live(mut self) -> Self {
        self.0.insert("live".into(), json!(true));
        self
    }

    pub fn json(&self) -> Value {
        Value::Object(self.0.clone())
    }
}

/// A field of a form. Start with one of the type functions, then add what it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Field(Value);

impl Field {
    fn of(kind: &str, id: &str, label: &str) -> Self {
        let mut node = json!({"type": kind, "label": label});
        if !id.is_empty() {
            node["id"] = json!(id);
        }
        Field(node)
    }

    /// Text only, no value.
    pub fn label(text: &str) -> Self {
        Field::of("label", "", text)
    }

    pub fn text(id: &str, label: &str) -> Self {
        Field::of("text", id, label)
    }

    pub fn number(id: &str, label: &str) -> Self {
        Field::of("number", id, label)
    }

    pub fn switch(id: &str, label: &str) -> Self {
        Field::of("switch", id, label)
    }

    /// A drop-down of `(value, label)` options.
    pub fn select(id: &str, label: &str, options: &[(&str, &str)]) -> Self {
        let mut field = Field::of("select", id, label);
        field.0["options"] = options
            .iter()
            .map(|(value, label)| json!({"value": value, "label": label}))
            .collect();
        field
    }

    /// Any number of `(value, label)` options (API 4); its value is the list of chosen values.
    pub fn multiselect(id: &str, label: &str, options: &[(&str, &str)]) -> Self {
        let mut field = Field::select(id, label, options);
        field.0["type"] = json!("multiselect");
        field
    }

    /// One of `(value, label, colour)` options as buttons side by side, each with a dot in its
    /// colour (API 4; [`Color::Default`]: no dot).
    pub fn segment(id: &str, label: &str, options: &[(&str, &str, Color)]) -> Self {
        let mut field = Field::of("segment", id, label);
        field.0["options"] = options
            .iter()
            .map(|(value, label, color)| json!({"value": value, "label": label, "color": color}))
            .collect();
        field
    }

    /// `YYYY-MM-DD`
    pub fn date(id: &str, label: &str) -> Self {
        Field::of("date", id, label)
    }

    /// `HH:MM` or `HH:MM:SS`
    pub fn time(id: &str, label: &str) -> Self {
        Field::of("time", id, label)
    }

    /// `YYYY-MM-DDTHH:MM[:SS]`, local time
    pub fn datetime(id: &str, label: &str) -> Self {
        Field::of("datetime", id, label)
    }

    /// A list; give its entries a single value ([`Field::entry`]) or fields ([`Field::entry_fields`]).
    pub fn list(id: &str, label: &str) -> Self {
        Field::of("list", id, label)
    }

    fn set(mut self, key: &str, value: Value) -> Self {
        self.0[key] = value;
        self
    }

    pub fn hint(self, hint: &str) -> Self {
        self.set("hint", json!(hint))
    }

    pub fn required(self) -> Self {
        self.set("required", json!(true))
    }

    /// Drawn beside the field before it, e.g. a search next to a choice (API 4).
    pub fn inline(self) -> Self {
        self.set("inline", json!(true))
    }

    /// The value the field starts with (and gets again when the plugin changes it).
    pub fn value(self, value: impl Into<Value>) -> Self {
        self.set("value", value.into())
    }

    pub fn placeholder(self, placeholder: &str) -> Self {
        self.set("placeholder", json!(placeholder))
    }

    /// A text's most characters.
    pub fn max_length(self, max: usize) -> Self {
        self.set("max_length", json!(max))
    }

    /// A number's range and the step of its "−" and "+" buttons.
    pub fn range(self, min: f64, max: f64, step: f64) -> Self {
        self.set("min", json!(min))
            .set("max", json!(max))
            .set("step", json!(step))
    }

    /// Each entry of a list is one value of this field (its id is not used).
    pub fn entry(self, item: Field) -> Self {
        self.set("item", item.0)
    }

    /// Each entry of a list is an object of these fields.
    pub fn entry_fields(self, fields: Vec<Field>) -> Self {
        self.set(
            "fields",
            Value::Array(fields.into_iter().map(|field| field.0).collect()),
        )
    }

    /// An eye per list entry switches it on and off (`"enabled"` in the values).
    pub fn toggle(self) -> Self {
        self.set("toggle", json!(true))
    }

    /// An invert toggle per list entry (`"invert"` in the values).
    pub fn invert(self) -> Self {
        self.set("invert", json!(true))
    }

    pub fn max_items(self, max: usize) -> Self {
        self.set("max_items", json!(max))
    }

    /// The add button's label (instead of "Add").
    pub fn add_label(self, label: &str) -> Self {
        self.set("add_label", json!(label))
    }

    pub fn json(&self) -> Value {
        self.0.clone()
    }
}

/// What the user did in a form: `{"event": "form_submit", "form": "filters", "values": {…}}`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct FormEvent {
    /// `form_change`, `form_submit` or `form_cancel`.
    pub event: String,
    pub form: String,
    /// The value of every field by its id (none for `form_cancel`).
    #[serde(default)]
    pub values: Map<String, Value>,
}

impl FormEvent {
    pub fn submitted(&self) -> bool {
        self.event == "form_submit"
    }

    pub fn text(&self, id: &str) -> Option<&str> {
        self.values.get(id).and_then(Value::as_str)
    }

    pub fn number(&self, id: &str) -> Option<f64> {
        self.values.get(id).and_then(Value::as_f64)
    }

    pub fn switch(&self, id: &str) -> Option<bool> {
        self.values.get(id).and_then(Value::as_bool)
    }

    /// The chosen values of a multiple choice.
    pub fn chosen(&self, id: &str) -> Vec<&str> {
        self.list(id).iter().filter_map(Value::as_str).collect()
    }

    /// The entries of a list (with toggles: objects of `enabled`, `invert` and `value`).
    pub fn list(&self, id: &str) -> &[Value] {
        self.values
            .get(id)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_4_fields_are_the_json_of_the_book() {
        let tree = Form::new("find")
            .field(Field::text("q", "Search"))
            .field(
                Field::segment(
                    "state",
                    "State",
                    &[
                        ("open", "Open", Color::Warning),
                        ("all", "All", Color::Default),
                    ],
                )
                .inline(),
            )
            .field(Field::multiselect(
                "kinds",
                "Kinds",
                &[("fire", "Fire"), ("water", "Water")],
            ))
            .json();
        assert_eq!(tree["fields"][1]["type"], "segment");
        assert_eq!(tree["fields"][1]["inline"], true);
        assert_eq!(tree["fields"][1]["options"][0]["color"], "warning");
        assert_eq!(tree["fields"][2]["type"], "multiselect");
        assert_eq!(tree["fields"][2]["options"][1]["value"], "water");
        let event: FormEvent = serde_json::from_value(json!({
            "event": "form_change", "form": "find", "values": {"kinds": ["water"]}
        }))
        .unwrap();
        assert_eq!(event.chosen("kinds"), ["water"]);
    }

    #[test]
    fn a_filter_editor_is_the_json_of_the_book() {
        let editor = Form::new("filters")
            .title("Filters")
            .live()
            .field(Field::text("name", "Name").required().max_length(40))
            .field(
                Field::number("limit", "Limit")
                    .range(0.0, 10.0, 0.5)
                    .value(1),
            )
            .field(Field::select(
                "level",
                "Level",
                &[("low", "Low"), ("high", "High")],
            ))
            .field(
                Field::list("rules", "Rules")
                    .entry_fields(vec![Field::text("pattern", "Pattern").required()])
                    .toggle()
                    .invert()
                    .value(
                        json!([{"enabled": true, "invert": false, "value": {"pattern": "disk"}}]),
                    ),
            )
            .field(Field::list("tags", "Tags").entry(Field::text("", "")))
            .cancel();
        let tree = editor.json();
        assert_eq!(tree["type"], "form");
        assert_eq!(tree["fields"][1]["step"], 0.5);
        assert_eq!(tree["fields"][2]["options"][1]["value"], "high");
        assert_eq!(tree["fields"][3]["fields"][0]["id"], "pattern");
        assert_eq!(
            tree["fields"][4]["item"],
            json!({"type": "text", "label": ""})
        );
        assert_eq!(tree["cancel"], true);
        let event: FormEvent = serde_json::from_value(json!({
            "event": "form_submit", "form": "filters",
            "values": {"name": "Night", "limit": 1.5, "rules": [{"enabled": false}]}
        }))
        .unwrap();
        assert!(event.submitted());
        assert_eq!(event.text("name"), Some("Night"));
        assert_eq!(event.number("limit"), Some(1.5));
        assert_eq!(event.list("rules").len(), 1);
        assert!(event.list("tags").is_empty());
    }
}
