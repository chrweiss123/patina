# Forms

A form is an editor inside a plugin's sidebar (API 3): you describe its fields as JSON, Patina
draws them in its own style (labels, hints, checks, buttons), keeps what the user types and
sends you the values as an event. A form is a node of the sidebar tree, so it goes wherever the
sidebar puts it; forms need no right of their own.

## A form

```json
{
  "type": "form",
  "id": "filters",              // 1 to 64 characters, unique in the sidebar
  "title": "Filters",           // optional, a small heading
  "fields": [ ... ],            // see below
  "submit": "Apply",            // optional: a label, true (default, "Save") or false (none)
  "cancel": true,               // optional: a label, true ("Cancel") or false (default, none)
  "live": false                 // optional: true sends form_change on every change
}
```

## Fields

Every field has a `type` and, except a label, an `id` (1 to 64 characters, unique among its
siblings). All of them take `label`, `hint` (a line below the control), `required` (an empty
value cannot be submitted) and `value` (what the field starts with).

| `type` | Extra keys | `value` |
|---|---|---|
| `label` | none: `label` is the text | none |
| `text` | `placeholder`, `max_length` (1 to 65,536, default 65,536) | string |
| `number` | `min`, `max`, `step` (default 1; the "−" and "+" buttons) | number or `null` |
| `switch` | none | `true` or `false` |
| `select` | `options`: strings, or `{"value": …, "label": …}` (1 to 1,000) | the option's value or `null` |
| `date` | none; typed as `YYYY-MM-DD` | string |
| `time` | none; typed as `HH:MM` or `HH:MM:SS` | string |
| `datetime` | none; typed as `YYYY-MM-DDTHH:MM[:SS]` (local time, no offset) | string |
| `list` | `item` or `fields`, `toggle`, `invert`, `max_items`, `add_label` | array of entries |
| `multiselect` (API 4) | `options` as in `select` | array of the chosen values |
| `segment` (API 4) | `options` as in `select`; an object option may add `"color"` | the option's value or `null` |

API 4 adds two field types and one key:

- `multiselect`: any number of the options, drawn as chips the user turns on and off. With
  `required`, at least one must be on.
- `segment`: one option, drawn as buttons side by side. `"color"` names a theme colour for a
  dot in front of the label: `default` (no dot), `dim`, `accent`, `success`, `warning`,
  `danger`, `info`, `yellow`, `orange`, `purple`.
- `"inline": true` on any field puts it beside the field before it, for example a search text
  next to a segment. Fields in one line share the width.

An API 3 plugin cannot use them: the two types refuse its form, `inline` is ignored.

Patina checks the values while the user types and shows what is wrong below the field: a
number that is no number or outside `min`/`max`, a date that is not in the format or does not
exist (`2025-02-29`), a text longer than `max_length`. "This field must not be empty" shows
only after the user tried to submit. A form with a problem is not submitted.

### Lists

Each entry of a list is either a single value (`"item"`: a field without an id) or an object of
fields (`"fields"`: a small form per entry; lists inside lists go four levels deep). The user
adds entries at the end, moves them up and down and removes them.

`"toggle": true` gives each entry an eye that switches it on and off, `"invert": true` a toggle
that inverts it: the parts a filter editor needs. With either of them an entry is an object
`{"enabled": …, "invert": …, "value": …}`, in `value` as well as in the events; without them an
entry is the bare value. A field an entry leaves out gets the field's own `value`, as a new
entry does.

## Events

Patina hands what the user did to the plugin as one of these events (how the sidebar delivers
them is described in the sidebar chapter):

```json
{"event": "form_submit", "form": "filters", "values": {"name": "Night", "limit": 1.5}}
{"event": "form_change", "form": "filters", "values": { ... }}   // live forms only
{"event": "form_cancel", "form": "filters"}
```

`values` holds every field but labels by its id. Cancel puts back the values the form started
with.

## Sending the form again

Send the same form again whenever you like (after loading saved filters, for example): what the
user typed stays in every field whose id and type are the same. A field whose `value` you
changed since the last tree takes your new value, so you can set a field without losing the
others. A new form id starts afresh.

## Example: a filter editor

```json
{
  "type": "form", "id": "filters", "title": "Alarm filters", "live": true, "submit": false,
  "fields": [
    {"id": "name", "type": "text", "label": "Name", "required": true, "max_length": 40},
    {"id": "min-level", "type": "select", "label": "From level",
     "options": [{"value": "info", "label": "Info"}, {"value": "major", "label": "Major"}],
     "value": "major"},
    {"id": "since", "type": "datetime", "label": "Since", "hint": "Empty: all alarms"},
    {"id": "rules", "type": "list", "label": "Rules", "toggle": true, "invert": true,
     "add_label": "Add rule",
     "fields": [
       {"id": "field", "type": "select", "options": ["source", "text"], "value": "text"},
       {"id": "pattern", "type": "text", "placeholder": "Pattern", "required": true}
     ],
     "value": [
       {"enabled": true, "invert": false, "value": {"field": "source", "pattern": "fw-"}},
       {"enabled": false, "invert": true, "value": {"pattern": "test"}}
     ]}
  ]
}
```

With the Rust SDK (`patina_plugin_sdk::form`):

```rust
use patina_plugin_sdk::form::{Field, Form, FormEvent};

let editor = Form::new("filters")
    .title("Alarm filters")
    .live()
    .no_submit()
    .field(Field::text("name", "Name").required().max_length(40))
    .field(
        Field::list("rules", "Rules")
            .entry_fields(vec![
                Field::select("field", "", &[("source", "Source"), ("text", "Text")]),
                Field::text("pattern", "").placeholder("Pattern").required(),
            ])
            .toggle()
            .invert()
            .add_label("Add rule"),
    );
let tree = editor.json(); // into the sidebar

// Later, from an event:
fn apply(event: &FormEvent) {
    for rule in event.list("rules") {
        let on = rule["enabled"].as_bool().unwrap_or(true);
        let pattern = rule["value"]["pattern"].as_str().unwrap_or_default();
        // ...
    }
}
```

## Limits

Only against broken trees, never in the way of a real editor: at most 500 fields in a form
(those of list entries counted once), lists four deep, 5,000 entries per list and 50,000 in all
lists of a tree, 1,000 options per select, labels and hints of 1,000 characters, values of
65,536 characters. A tree over a limit is refused with a message that names the field.

Presentation mode masks labels and values like every other text Patina shows.
