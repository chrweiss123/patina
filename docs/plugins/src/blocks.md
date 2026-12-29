# Sidebar and form building blocks

API 4 (Patina 2.2) adds to [Sidebars](panels.md), [Forms](forms.md) and the [header
element](display.md#header-element). A plugin with `api = 4` gets more; for an older plugin these keys are not read and the new
types, colours and actions are unknown (as before).

## Elements

- **Colours**: `yellow`, `orange` and `purple` too, wherever a `color` goes.
- **Buttons** and table `actions`: `color` (a colour of its own instead of `style`), `variant`
  (`solid`, `soft`, `ghost`) and `disabled` (dimmed, a click does nothing).
- **Tiles**: `{"type": "tiles", "items": [{"id", "label", "value", "color"}]}`, at most 200;
  a tile with an `id` is clicked like a button (`click`). A badge with an `id` too.
- **Cells**: `style` (`bold`, `dim`, `mono`, or a list of them) and `sub` (a second, dimmed
  line, found by the filter too). A table with a `sub` anywhere has lines two high.
- **Unfolding rows**: with `"expandable": true` a row with `detail` or actions gets ▸; it
  unfolds its details in `detail_columns` columns (1 to 4, default 2) and its actions in place,
  instead of below the table. Each detail shows its label small and dimmed above its value; a
  long value wraps (up to 6 lines). Actions that do not fit on one line wrap onto the next.
- **Forms**: new field types and `inline` ([Forms](forms.md)); typing in a `live` form reaches
  you 300 ms after the last key, not with every key.

## Actions

| Action | What Patina does |
|---|---|
| `{"open_host": {..., "target": "tab", "live": true}}` | `target`: `pane` (beside the focused one, the default), `split` (below it) or `tab`; `live: true` protects the pane as a live host whatever its name (it never lifts a protection) |
| `{"open_settings": {}}` | opens your page in Patina's settings; only after something the user started |
| `{"copy": {"text": "10.0.0.1"}}` | the text into the clipboard, through the clipboard history (right `clipboard`); at most 64 KiB, no control characters but line breaks and tabs; only after a click in the sidebar (a button, a tile or badge, a row action, a submit), never in the answer to `open` |
| `{"publish": {"channel": "alarms", "data": {...}}}` | publishes in your channel (right `channel.publish`, its size and rate limits), from any sidebar answer: a sidebar call never carries what a pane shows |

Also in API 4, a `command` answer may publish when the plugin lacks `screen.read` (a command
of such a plugin cannot hold what a pane shows).

## Header counters

`counters` in a `header` action: up to 4 numbers after the text, each in its colour, see
[Header element](display.md#header-element).

## Settings fields

`section` and `unit`, and up to 64 fields: [Settings fields](settings.md).

## With the Rust SDK

SDK 0.7 has the types: `panel::Tile`, `Look`, `Variant`, `CellStyle`, `HostTarget`,
`Element::Tiles`, `Element::button_with`, `Badge::id`, `Cell::style`, `Cell::second_line`,
`Table::expandable`, `RowAction::look`, `Action::OpenSettings`, `Action::Copy`,
`display::Counter` (`Header::counter`), `form::Field::multiselect`, `segment` and `inline`.

```rust
use patina_plugin_sdk::panel::{Cell, CellStyle, Color, Column, Element, Look, Row, Table, Tile, Variant};

let tiles = Element::Tiles { items: vec![Tile::new("Critical", "3", Color::Orange).id("critical")] };
let ack = Element::button_with("ack", "Acknowledge all", Look::color(Color::Purple).variant(Variant::Soft));
let table = Table::new("alarms", vec![Column::new("host", "Host")])
    .expandable(2)
    .rows(vec![Row::new("a1", vec![Cell::text("db-1").style(CellStyle::Bold).second_line("10.0.0.1")])]);
let _ = (tiles, ack, Element::Table(table));
```
