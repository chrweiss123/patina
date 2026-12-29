// SPDX-License-Identifier: GPL-3.0-or-later
//! Forms of plugin sidebars (API 3 and 4): the JSON tree of a form and what the user does in it.

use serde_json::Value as Json;

use crate::plugin::form::{self, Field, FormMsg, FormState, Kind, Path, Value};

/// Every field a message can name: the top-level fields and those of every list entry.
fn paths(fields: &[Field], values: &[Value], at: &mut Path, out: &mut Vec<Path>) {
    for (index, (field, value)) in fields.iter().zip(values).enumerate() {
        at.push(index);
        out.push(at.clone());
        if let (Kind::List { item, .. }, Value::List(entries)) = (&field.kind, value) {
            for (number, entry) in entries.iter().enumerate() {
                at.push(number);
                paths(item, &entry.values, at, out);
                at.pop();
            }
        }
        at.pop();
    }
}

/// The fields hold values of their own kind, and no list more entries than it allows.
fn check_values(fields: &[Field], values: &[Value]) {
    assert_eq!(fields.len(), values.len());
    for (field, value) in fields.iter().zip(values) {
        match (&field.kind, value) {
            (Kind::Label, Value::None)
            | (Kind::Switch, Value::Switch(_))
            | (Kind::Text { .. } | Kind::Number { .. } | Kind::Date(_), Value::Text(_)) => {}
            (Kind::Select { options } | Kind::Segment { options, .. }, Value::Select(chosen)) => {
                assert!(chosen.is_none_or(|index| index < options.len()));
            }
            (Kind::Multi { options }, Value::Multi(chosen)) => {
                assert_eq!(chosen.len(), options.len());
            }
            (
                Kind::List {
                    item, max_items, ..
                },
                Value::List(entries),
            ) => {
                assert!(entries.len() <= *max_items && *max_items <= form::MAX_ENTRIES);
                for entry in entries {
                    check_values(item, &entry.values);
                }
            }
            _ => panic!("{field:?} holds {value:?}"),
        }
    }
}

fn count(fields: &[Field], depth: usize) -> usize {
    assert!(depth <= form::MAX_DEPTH);
    fields
        .iter()
        .map(|field| match &field.kind {
            Kind::List { item, .. } => 1 + count(item, depth + 1),
            _ => 1,
        })
        .sum()
}

/// A form tree (JSON), then after a `0xff` byte what the user does (two bytes a step: the
/// kind of message and which field): an accepted form keeps its limits, every step keeps the
/// values in the shape of the fields, events name the form, a refresh with the same tree
/// changes nothing and cancel brings back the plugin's values.
pub fn plugin_form(data: &[u8]) {
    let (tree, steps) = match data.iter().position(|&b| b == 0xff) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &[][..]),
    };
    let Ok(tree) = serde_json::from_slice::<Json>(tree) else {
        return;
    };
    // API 4 only adds to API 3: what API 3 reads, API 4 reads too.
    let three = form::parse(&tree, 3);
    let Ok(form) = form::parse(&tree, 4) else {
        assert!(three.is_err());
        return;
    };
    assert!(count(&form.fields, 0) <= form::MAX_FIELDS);
    let mut state = FormState::new(&form);
    check_values(&form.fields, &state.values);
    for step in steps.chunks(2) {
        let mut all = Vec::new();
        paths(&form.fields, &state.values, &mut Vec::new(), &mut all);
        let pick = step.get(1).copied().unwrap_or(0) as usize;
        let path = all
            .get(pick % all.len().max(1))
            .cloned()
            .unwrap_or_default();
        let small = pick % 4;
        let message = match step[0] % 13 {
            0 => FormMsg::Edit(path, "1.5".repeat(small)),
            1 => FormMsg::Step(path, small % 2 == 0),
            2 => FormMsg::Switch(path, small % 2 == 0),
            3 => FormMsg::Select(path, small),
            4 => FormMsg::Add(path),
            5 => FormMsg::Remove(path, small),
            6 => FormMsg::Move(path, small, small % 2 == 0),
            7 => FormMsg::Enabled(path, small, small % 2 == 0),
            8 => FormMsg::Invert(path, small, small % 2 == 0),
            9 => FormMsg::Submit,
            10 => FormMsg::Cancel,
            11 => FormMsg::Toggle(path, small),
            _ => FormMsg::Edit(path, "2026-12-27".into()),
        };
        let cancel = message == FormMsg::Cancel;
        if let Some(event) = state.update(&form, message) {
            assert_eq!(event["form"], form.id.as_str());
            if event["event"] == "form_submit" {
                assert!(form::problems(&form.fields, &state.values, true).is_empty());
            }
        }
        if cancel {
            assert_eq!(state, FormState::new(&form));
        }
        check_values(&form.fields, &state.values);
        let before = state.clone();
        state.refresh(&form);
        assert_eq!(state, before);
    }
    let values = state.values_json(&form);
    let ids = form.fields.iter().filter(|field| field.kind != Kind::Label);
    assert_eq!(values.as_object().map(|map| map.len()), Some(ids.count()));
}
