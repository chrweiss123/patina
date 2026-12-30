# Modules and dock points

Every feature of Patina is a **module**. A module adds things to the window at fixed places, the
**dock points**. A module that is switched off adds nothing: it is gone from menus, the command
palette, the bars, the settings and the shortcuts. Its background work stops. Its data stays, so
switching it on again brings everything back.

Plugins are modules too (`plugin.<id>`). They appear on the same page and follow the same rules,
plus one more: a plugin gets a dock point only when you have granted it the right for it.

## Switch a module off

Open **Settings → Modules** and turn the module off.

- A module that others need cannot go off alone. Patina lists the dependants and switches them off
  with it. To switch one on again, switch on what it needs first.
- A plugin shows which dock points it asked for and which it was refused.

## What a module adds

| Dock point | Right | What it is |
|---|---|---|
| Sidebar view | `dock.sidebar` | a view in the left or right dock |
| Pane type | `dock.pane` | a whole pane or tab, optionally with a terminal inside |
| Pane header item | `dock.pane.header` | field, badge, button or counter above a pane |
| Pane footer item | `dock.pane.footer` | the same below a pane |
| Mark | `dock.mark` | a coloured or dotted mark on terminal text, found by a pattern |
| Hover card | `dock.hover` | a card with text and buttons, shown over a mark |
| Context menu item | `dock.menu` | an entry in the pane context menu |
| Command and binding | `dock.command` | an entry in the palette, a shortcut |
| Top bar item | `dock.topbar` | an item in the head bar |
| Status bar item | `dock.statusbar` | an item in the bottom bar |
| Settings section | `dock.settings` | a page in the settings window |

Data channels and events are not dock points; they have rights of their own (`data.channel`,
`events.*`).

## Rules

A contribution that breaks one of these is refused when the module is added.

- **Ids** are ASCII (`a-z 0-9 . _ -`). A view, command, pane kind or settings section id starts
  with the module id (`files.tree` belongs to `files`, `plugin.alarm.open` to `plugin.alarm`). The
  other ids (bar items, marks, cards, menu entries) are local to the module and unique in it.
  Bar item ids are unique over all four bars.
- **Text** is always a message id of the module's own translation file, never display text.
- **Colours** are token names (`red`, `red_bg`, `text_muted`), never RGB.
- **`when`** expressions must parse.
- **Buttons and menu entries** name a command. They run no code; the command goes through the
  rights check of whoever runs it.
- **Limits** (per module): 16 views, 16 pane types, 64 bar items, 32 mark rules, 64 hover cards
  (16 lines and 4 buttons each), 32 menu entries, 256 commands, 256 bindings, 16 settings sections.

## Mark patterns

A mark pattern is checked when it is registered and runs in a matcher that never backtracks, so
a bad pattern cannot slow the terminal down. The pattern is at most 256 bytes. At most 500 marks
are drawn on one screen.

Accepted:

- literal printable ASCII, `.`, and `\d \w \s \D \W \S \t`
- sets: `[abc]`, `[a-z0-9_]`, `[^...]`
- groups `(...)` and `(?:...)`, alternation `a|b`
- repetition `* + ?`, `{n}`, `{n,}`, `{n,m}` (numbers up to 64)
- a leading `(?i)` to ignore case
- escape a special character with `\` (`\.`, `\(`, ...)

Refused: back references, look-around, `\b`, `^` and `$`, lazy repetition, other flags, non-ASCII
text, a pattern that can match the empty string, nesting deeper than 8 and patterns that expand to
more than about 1000 states (`((a{64}){64}){64}`).

## The bars and your order

The head bar, pane header, pane footer and status bar show the items of the enabled modules.
In customise mode you drag items from the list into a bar, within a bar to reorder and out of a
bar to remove them.

- With no changes, a bar shows the items that are on by default, sorted by their `order`, then by
  module and id.
- Your order is stored. An item that is new to you and on by default is added at the end of its
  bar. An item you took out stays out.
- An item of a module that is switched off is not shown. It keeps its place in your order for
  when the module comes back.
- **Reset** drops your order and returns to the defaults.
- An item belongs to one bar and cannot be dragged into another.

The order is a JSON file (`"format": 1`). A damaged, too large or inconsistent file is refused
as a whole.
