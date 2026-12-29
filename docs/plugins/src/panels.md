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

The user can drag the left edge of a plugin sidebar to make it wider or narrower; Patina keeps
the width per sidebar. It starts 340 px wide. With API 5 a `[[panel]]` may say how wide:
`min_width` (240 to 1600, default 280) and `preferred_width` (from `min_width` to 1600,
default 340, where it starts and where a double click on the edge puts it back). Older
manifests do not know the two keys. A sidebar is never wider than 1600 px or than the window
leaves for the terminal (360 px).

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
| `refresh` | – | API 5: the plugin asked for it with `{"refresh_panel": {"id": "alarms"}}` in another answer (a timer's, a fetch's, …) and the sidebar is open somewhere; not started by the user, a newer one replaces one that waits (nothing happens while the sidebar is not open) |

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
Beside top-level tables, the other elements between them scroll in a part of the height that
leaves each table room for its rows, so nothing covers the key hint below the sidebar.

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
  as its widest cell and title (at least 24 px, at most its `width` share of the sidebar's
  width); the last left-aligned column with text takes the rest. A text that does not fit is cut at its end with "…".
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
| `{"open_panel": {"id": "filters"}}` | shows another of your sidebars, only in answers to `open`, `click`, `row_action` and `form_submit` that the user started. The plugin asked for that sidebar, not the user: the answer to its `open` only shows it (the tree, notices, the header element, timers); `command`, `open_host`, `input`, `copy`, `open_settings`, a file dialog and a further `open_panel` in it are refused and logged, so sidebars and commands never call each other without end. The same holds for the `open` Patina sends by itself (a pane restored with the session, the plugins loaded again). A sidebar that is open already (in the sidebar or in a pane) is brought up, not read again. API 5: also in the answers to a palette command or its shortcut, a context menu entry and a [card's button](extensions.md#api-5-colours-and-buttons); an id the manifest does not declare refuses the whole answer, a background answer (status, timer, start) with it is refused |
| `{"settings_footer": {"text": "…", "color": "success"}}` | API 5: the line at the foot of your settings page, or `null` to take it away ([details](display.md#the-line-at-the-foot-of-the-settings-page-api-5)) |
| `{"notice": {...}}`, `{"header": {...}}`, `{"notify": {...}}` | a notice, the header element (right `status`), a desktop notification (right `notify`), exactly as in the answers of other calls ([Notices, header element and desktop notifications](display.md)) |

## API 4

Plugins of API 4 get tiles, coloured and dimmed buttons, cell styles, rows that unfold and
more actions: [Sidebar and form building blocks](blocks.md).

## API 5

Plugins of API 5 may answer with a free layout instead of the element list: rows, columns,
grids, chips, inputs and keyed lists, and updates of only what changed. There a `remove` (the
✕ of a chip) counts as started by the user like a `click`. [Layout](layout.md)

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
