# Marks and hover cards

A **mark** is a coloured or dotted underline (or background) on text in the terminal, found by a
pattern. A **hover card** is the card with text and buttons that shows when the pointer rests on
a mark. Rights: `dock.mark` and `dock.hover`. `[docks]` keys: `mark` and `hover`.

```toml
[[rights]]
id = "dock.mark"
why = "Marks ticket numbers in the terminal."

[[rights]]
id = "dock.hover"
why = "Shows the ticket's state when you point at a mark."

[docks]
mark = ["ticket"]
hover = ["ticket-card"]
command = ["open-ticket"]
```

## Marks

```lua
patina.docks.register{
  marks = {{
    id = "ticket", pattern = "TCK-\\d{4,6}", hover = "ticket-card",
    style = {color = "accent", underline = "dotted"},
    applies = "",
  }},
  hovers = {{
    id = "ticket-card", title = "card-ticket",
    body = {"card-ticket-line"},
    buttons = {{label = "btn-open", command = "open-ticket"}},
  }},
  commands = {{id = "open-ticket", title = "cmd-open-ticket"}},
}
```

| Field | Meaning |
|---|---|
| `id` | the mark rule's id |
| `pattern` | a regular expression, at most 256 bytes (below) |
| `style` | `color`, `underline` (`none`, `solid`, `dotted`, `dashed`, `wavy`), `background` (fill) |
| `hover` | optional: the id of the hover card to show |
| `applies` | a [`when` expression](docks.md#applies): the panes the rule marks in (below) |

The line is drawn under the text in the colour of the token: `solid`, `dotted` (two dots a
cell), `dashed` (two dashes a cell) or `wavy` (a small wave). `background` also gives a solid line;
`none` without `background` draws nothing.

`applies` is looked at for each pane: `pane.is_ssh`, `pane.kind` (`terminal`, `ssh`, `preview` or
the id of a plugin's pane type), `pane.host`, `pane.command` (the program of the command running
now, such as `vim`), `module.<id>.enabled`. A rule that does not apply to a pane marks nothing in
it and shows no card there.

Patterns run in a matcher that never backtracks, so a bad pattern cannot slow the terminal down.
Accepted: printable ASCII, `.`, `\d \w \s \D \W \S`, sets `[a-z0-9_]` and `[^...]`, groups
`(...)` and `(?:...)`, alternation, `* + ?` and `{n}`, `{n,}`, `{n,m}` (numbers up to 64), a
leading `(?i)`. Refused: back references, look-around, `\b`, `^` and `$`, lazy repetition, other
flags, non-ASCII text, a pattern that can match nothing, nesting deeper than 8 and patterns that
expand to more than about 1000 states. At most 32 rules per plugin and 500 marks on one screen.

### Marks decided in code

A rule is declared; a plugin may also compute marks itself. For this it needs `pane.read` besides
`dock.mark`, because Patina hands it the text of the screen. Patina calls `marks(text)` with the
visible lines of a pane (one line per row, at most 64 KiB, never while presenting) when the screen
changed, at most twice a second per plugin and one call at a time; a plugin that fails is asked
less and less often (up to once a minute) and is stopped after five failures in a row, as for every
call. The plugin answers a list of `{start, end, style, hover, data}`: byte offsets into that text
(in Lua: the first and last character as `string.find` counts, from 1), at most 1000, checked
against the text before they get into the pane. `data` is handed back to `hover`. The marks are
drawn for exactly that screen: when the screen changes they vanish until the plugin answers for
the new one.

## Hover cards

A card is shown when the pointer rests on a mark; it stays while the pointer is over the card. It
is declared by `id`, `title`, `body` lines and `buttons` (at most 16 lines and 4 buttons); all texts
are message ids, and the text of the mark is passed to the message as the argument `match`. A
button names one of the plugin's [commands](dock-commands.md): it runs no code of its own.

For a card that depends on the text the plugin also answers `hover(id, ctx)`, with the right
`pane.read` (the call carries the marked text) and `dock.hover`: Patina shows the declared card at
once and replaces it with the plugin's card when that arrives, if the pointer is still on the
mark. A mark of `marks(text)` may name a card id that is not declared; then only the plugin's
card is shown. `ctx` has the pane, the marked text and the `data` of the mark; the answer has a
title, lines of styled spans and buttons (ready display text, at most 100 lines and 8 buttons; a
button must name one of the plugin's commands). One card is built at a time and at most ten a
second per plugin; in presentation mode no card is built.
