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
| | Patina draws a line under the text: `solid` and `wavy` as a solid line, `dotted` and `dashed` as a dotted one; `background` also gives a solid line; `none` without `background` draws nothing |
| `hover` | optional: the id of the hover card to show |
| `applies` | a [`when` expression](docks.md#applies); marks are not limited by it in this version (a rule marks everywhere) |

Patterns run in a matcher that never backtracks, so a bad pattern cannot slow the terminal down.
Accepted: printable ASCII, `.`, `\d \w \s \D \W \S`, sets `[a-z0-9_]` and `[^...]`, groups
`(...)` and `(?:...)`, alternation, `* + ?` and `{n}`, `{n,}`, `{n,m}` (numbers up to 64), a
leading `(?i)`. Refused: back references, look-around, `\b`, `^` and `$`, lazy repetition, other
flags, non-ASCII text, a pattern that can match nothing, nesting deeper than 8 and patterns that
expand to more than about 1000 states. At most 32 rules per plugin and 500 marks on one screen.

### Marks decided in code (not in this version)

A rule is declared; the interface also lets a plugin compute marks itself, but this version of
Patina does not call `marks(text)` yet: only the declared rules mark text. Patina then calls
`marks(text)` with the visible lines (at most 64 KiB) and the plugin answers a list of
`{start, end, style, hover, data}`: byte offsets into that text (in Lua: the first and last
character as `string.find` counts, from 1), at most 1000. `data` is handed back to `hover`.

## Hover cards

A card is shown when the pointer rests on a mark; it stays while the pointer is over the card. It is declared by `id`, `title`, `body` lines and `buttons` (at most 16 lines and 4
buttons); all texts are message ids, and the text of the mark is passed to the message as the
argument `match`. A button names one of the plugin's [commands](dock-commands.md): it runs no
code of its own.

Patina shows the declared card. (The interface also has `hover(id, ctx)` for a card the plugin
builds at run time; this version of Patina does not call it yet.) The call would carry:
`ctx` has the pane, the marked text and the `data` of the mark; the answer has a title, lines of
styled spans and buttons (ready display text, at most 100 lines and 8 buttons).
