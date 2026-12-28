# Sidebars

With API 3 a plugin can have sidebars of its own: you describe what a sidebar shows as a tree of
elements (JSON in your answer), Patina draws it in its own style at the right edge of the window
and tells you what the user did. You never draw anything yourself, and you pick colours by name
from Patina's theme, so a sidebar always looks like Patina and works with the keyboard and in
presentation mode.

Sidebars need the right `panel`, which the user confirms once with your other rights at install.
Nothing asks again later.

## The manifest

```toml
api = 3
rights = ["panel", "palette"]

[[panel]]
id = "alarms"          # a name: a-z, 0-9 and -, unique
title = "Alarms"
title_de = "Alarme"    # optional

[[panel]]
id = "filters"
title = "Alarm filters"
```

Up to 8 sidebars. The right and the `[[panel]]` tables come together: one without the other
refuses the manifest. Each sidebar gets an entry in the command palette; Ctrl+Shift+Alt+G shows
the one the user opened last.

## The call

Opening a sidebar, and everything the user does in it, is a `panel` call:

```json
{"api": 3, "call": "panel", "panel": "alarms", "event": {"event": "open"}, "lang": "en", "settings": {...}}
```

| `event` | Other keys | When |
|---|---|---|
| `open` | – | the sidebar was opened, or the user pressed F5 / "Read again" |
| `click` | `id` | a button |
| `select` | `table`, `row` (the row's `key`) | a row was chosen (click, right click, arrow keys) |
| `row_action` | `table`, `row`, `action` | an action of the selected row |
| `filter` | `table`, `text` | the filter text of a table with `"filter_events": true`, after a pause in typing |
| `form_change`, `form_submit`, `form_cancel` | `form`, `values` | a [form](forms.md) |

Calls of one sidebar never overlap: while one runs, the next events wait. A newer `select`,
`filter` or `form_change` replaces the one that waits (only the last selection counts), clicks,
row actions and submits keep their order.

A `panel` call may ask for HTTPS requests like a command ([Network](network.md)); the `fetched`
call then has `"for": "panel"` and the sidebar's id in `panel` (the event is not repeated: keep
what you need in `state`).

## The answer

```json
{
  "panel": [ ...elements... ],     // optional: the new tree; without it the sidebar keeps its tree
  "actions": [ ...actions... ]     // optional, at most 8
}
```

Besides these, the answer may start, change or stop timers (`timers`, see [Timers](timers.md)),
ask for requests (`fetch` and `state`, see above) and, after an event the user started (`open`,
`click`, `row_action`, `form_submit`), for a save or open dialog (`file`, see
[Files](files.md)). Other members are ignored; an action of another kind (`send`, `status`,
and before API 4 `publish`) in `actions` refuses the answer.

An answer `{"error": "…"}` shows your message in the sidebar. A tree that breaks a rule is
refused whole with a message that names the place (`panel[1].rows[17].cells[2]: an unknown
colour`); the sidebar keeps what it showed. Repeated invalid answers stop the plugin, as for
every other call.

Answer to every event with what changed: a new tree when the content changed, nothing when it
did not (a selection that only shows the row's details needs no answer at all, because Patina
shows them itself).

## Elements

Every element is an object with a `type`. The sidebar shows them from top to bottom.

| `type` | Keys | Shows |
|---|---|---|
| `text` | `text` (line breaks kept), `style`: `body`, `title`, `dim`, `mono`; `color` | a paragraph |
| `badges` | `items`: texts or `{"text", "color"}` | small coloured labels |
| `properties` | `items`: `{"label", "value", "color"}` | label and value pairs |
| `row` | `children` | its children side by side (buttons, badges) |
| `section` | `title` (optional), `children` | its children below a heading |
| `divider` | – | a line |
| `button` | `id`, `label`, `style`: `secondary` (default), `primary`, `danger` | a button; a click sends `click` |
| `table` | see below | a table |
| `form` | see [Forms](forms.md) | an editor |

Colours (`color`): `default`, `dim`, `accent`, `success`, `warning`, `danger`, `info`. Patina
maps them to its theme, light or dark.

Every element is as high as its content. Buttons that follow each other stand side by side and
wrap only when the room runs out; a badge never wraps. A table inside a `row` or `section` is as
high as its rows, up to 320 px; a form beside a top-level table up to 360 px, then it scrolls.

Ids (of buttons, tables and forms) have 1 to 64 letters, digits or `-_.:` and are unique in the
tree. Texts are one line (except `text` and property values) with hidden characters removed.

## Tables

```json
{
  "type": "table", "id": "alarms",
  "columns": [
    {"id": "host", "title": "Host", "width": 3},
    {"id": "state", "title": "State", "width": 2},
    {"id": "age", "title": "Age", "align": "right", "sortable": true}
  ],
  "rows": [
    {"key": "a-17", "group": "Critical", "color": "danger",
     "cells": ["db-1.example.com", {"text": "open", "color": "danger", "badge": true}, {"text": "5 min", "sort": 300}],
     "detail": [{"label": "Since", "value": "10:42"}, {"label": "Text", "value": "Disk full"}],
     "actions": ["connect", "ack"]}
  ],
  "actions": [
    {"id": "connect", "label": "Connect", "style": "primary"},
    {"id": "ack", "label": "Acknowledge"}
  ],
  "search": true, "filter_events": false, "placeholder": "Filter alarms",
  "sort": {"column": "age", "descending": true},
  "selected": "a-17",
  "empty": "No alarms."
}
```

- **Columns**: `id` (unique in the table), `title`, `width` (a share of 1 to 12, default 1),
  `align` (`left`, `right`), `sortable` (default `true`). 1 to 32 columns. A column is as wide
  as its widest cell and title (at least 48 px, at most its `width` share); the last left-aligned
  column with text takes the rest. A text that does not fit is cut at its end with "…".
- **Rows**: `key` (unique in the table, 1 to 512 bytes: the events name the row by it), `cells`
  (one per column, missing ones are empty; a cell is a text, a number, or `{"text", "color",
  "badge", "sort"}`), `color` (a mark at the row's start), `group`, `detail` (properties shown
  below the table while the row is selected), `actions` (the ids of the table's actions this
  row offers; without it, all of them).
- **Sorting**: a click on a column's title sorts by it, a second click turns it round. Cells
  sort by `sort` if set, else by their text: numbers first (in order), then texts without case.
  `sort` sets the first order; it also wins later whenever your tree changes it.
- **Filtering**: with `search` a field above the table narrows the rows down while the user
  types (any cell or the group, without case), right in Patina. With `filter_events` you also
  get the text as a `filter` event, for example to ask your server.
- **Groups**: rows with a `group` show under its heading, the groups in the order they first
  appear. A click on a heading folds the group.
- **Selection and row actions**: the selected row's `detail` and its actions show below the
  table; a click on an action sends `row_action`. `selected` selects a row (it wins whenever
  your tree changes it, otherwise the user's choice stays).

Order, filter text, selection, folded groups and scroll position stay when you send a new tree,
as long as the table keeps its id. Only the rows in view are laid out, so tables of many
thousand rows stay smooth.

## Actions

| Action | What Patina does |
|---|---|
| `{"open_host": {"name": "db-1.example.com", "user": "ops", "connect": "ssh"}}` | opens a pane to the host the way of the host picker: the name and user are checked again (an invalid one refuses the whole answer), ssh or `tsh` (`connect`) starts without a shell, live-host protection applies; only in answers to `open`, `click`, `row_action` and `form_submit` (otherwise refused) |
| `{"input": {"text": "journalctl -u alarmd"}}` | puts the line into the input editor of the focused pane (switching it on); never presses Enter. One line, no control characters, at most 4 KiB; only in answers to `open`, `click`, `row_action` and `form_submit` (in answers to `select`, `filter` and `form_change` it is ignored, so what the user typed is never replaced while they work in the sidebar) |
| `{"command": {"id": "sync"}}` | runs one of your `[[command]]`s, with its rights (`palette`, and `screen.read` / `pane.send` if it uses them); only in answers to `open`, `click`, `row_action` and `form_submit` (what the user started), otherwise refused |
| `{"open_panel": {"id": "filters"}}` | shows another of your sidebars, only in answers to `open`, `click`, `row_action` and `form_submit` (its `open` counts as the user's); in the answer to the `open` of a sidebar shown this way, a further `open_panel` is not followed (so two sidebars never open each other without end) |
| `{"notice": {...}}`, `{"header": {...}}`, `{"notify": {...}}` | a notice, the header element (right `status`), a desktop notification (right `notify`), exactly as in the answers of other calls ([Notices, header element and desktop notifications](display.md)) |

## API 4

A plugin with `api = 4` gets more; for an older plugin these keys are not read and the new
types, colours and actions are unknown (as before).

- **Colours**: `yellow`, `orange` and `purple` too, wherever a `color` goes.
- **Buttons** and table `actions`: `color` (a colour of its own instead of `style`), `variant`
  (`solid`, `soft`, `ghost`) and `disabled` (dimmed, a click does nothing).
- **Tiles**: `{"type": "tiles", "items": [{"id", "label", "value", "color"}]}`, at most 200;
  a tile with an `id` is clicked like a button (`click`). A badge with an `id` too.
- **Cells**: `style` (`bold`, `dim`, `mono`, or a list of them) and `sub` (a second, dimmed
  line, found by the filter too). A table with a `sub` anywhere has lines two high.
- **Unfolding rows**: with `"expandable": true` a row with `detail` or actions gets ▸; it
  unfolds its details in `detail_columns` columns (1 to 4, default 2) and its actions in place,
  instead of below the table.
- **Forms**: new field types and `inline` ([Forms](forms.md)); typing in a `live` form reaches
  you 300 ms after the last key, not with every key.

Actions of API 4:

| Action | What Patina does |
|---|---|
| `{"open_host": {..., "target": "tab", "live": true}}` | `target`: `pane` (beside the focused one, the default), `split` (below it) or `tab`; `live: true` protects the pane as a live host whatever its name (it never lifts a protection) |
| `{"open_settings": {}}` | opens your page in Patina's settings; only after something the user started |
| `{"copy": {"text": "10.0.0.1"}}` | the text into the clipboard, through the clipboard history (right `clipboard`); at most 64 KiB, no control characters but line breaks and tabs; only after something the user started |
| `{"publish": {"channel": "alarms", "data": {...}}}` | publishes in your channel (right `channel.publish`, its size and rate limits), from any sidebar answer: a sidebar call never carries what a pane shows |

Also in API 4, a `command` answer may publish when the plugin lacks `screen.read` (a command
of such a plugin cannot hold what a pane shows).

## Forms

A `form` element is an editor; its fields, values and checks are described in
[Forms](forms.md). Its events come as the `event` of a `panel` call like any other:
`form_submit` when the user presses the submit button (only when every check passes),
`form_cancel` for Cancel, and with `"live": true` `form_change` after every change (a newer one
replaces one that still waits). Answer with a new tree, actions, or nothing. What the user typed
stays when you send the form again with the same id.

## Limits

Only against trees that would hang Patina:

| What | Limit |
|---|---|
| answer of a `panel` call | 16 MiB of JSON |
| rows in all tables of a sidebar | 100,000 |
| other elements (each badge and property of a `properties` element counts) | 10,000 |
| nesting of rows and sections | 16 levels |
| columns of a table | 32 |
| a text | 8,192 characters |
| actions of a table / of an answer | 32 / 8 |
| properties of a detail or property list | 200 |

As a guide: a table of 2,000 rows with three short columns (one a badge), a group and one detail
line is about 410 KiB of JSON.

## Presentation mode

Everything a sidebar shows goes through the masking of presentation mode, like every text
Patina shows: host names, users, addresses, tokens and the user's own patterns are hidden.

## With the Rust SDK

```rust
use patina_plugin_sdk::panel::{Cell, Color, Column, Element, PanelEvent, Property, Row, RowAction, Table};
use patina_plugin_sdk::{Action, Call, Request, Response};

fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Panel("alarms") => match request.panel_event() {
            Some(PanelEvent::RowAction { row, action, .. }) if action == "connect" => {
                Response::empty().with_actions(vec![Action::OpenHost {
                    name: host_of(&row),
                    user: None,
                    connect: None,
                }])
            }
            _ => Response::panel(vec![
                Element::title("Alarms"),
                Element::Table(
                    Table::new("alarms", vec![Column::new("host", "Host").width(3), Column::new("state", "State")])
                        .search()
                        .actions(vec![RowAction::new("connect", "Connect")])
                        .rows(vec![Row::new("a-17", vec![Cell::text("db-1.example.com"), Cell::badge("open", Color::Danger)])
                            .group("Critical")
                            .detail(vec![Property::new("Since", "10:42")])]),
                ),
            ]),
        },
        _ => Response::empty(),
    }
}
# fn host_of(_: &str) -> String { String::new() }
```

A form goes into the tree with `Element::form(&form)`; its events read with
`request.form_event()`.
