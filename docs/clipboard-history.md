# Clipboard history

Patina remembers its own recent copies for a few minutes, so you can copy an earlier one
again without selecting it once more.

## Using it

- **Ctrl+Shift+Alt+V** (`clipboard.history`), or "Clipboard history…" in the command palette,
  lists the copies newest first: the first line of each, and the number of lines. Type to
  search, Up/Down to move, Enter to choose, Escape to close.
- Choosing an entry puts it on the clipboard again and moves it to the top. It is not pasted:
  paste it as always (Ctrl+Shift+V, middle click for a selection).
- The last row, "Clear clipboard history", forgets every entry at once.

## What is kept

- Only copies made in Patina: a copied selection, blocks, "Copy as Markdown", host names,
  reports and the like, and with "Copy on select" every selection. What other programs copy
  is never read.
- At most 50 entries; an equal copy only moves up. Copies longer than 256 KiB are not kept.
- Entries go after 15 minutes; time the computer spent asleep counts too. Settings → Terminal → "Clipboard history" sets 5, 15 or 60
  minutes, or "Off" (`clipboard_history_minutes` in `config.toml`, 0 to 120).
- A copy in which the redaction finds a secret (passwords, tokens, `Authorization:` headers,
  private keys and the other "Tokens and passwords" of [presentation mode](presentation-mode.md))
  is never kept, nor one with a line too long to search in time. One-time codes such as a
  guest code are never kept either.
- While presentation mode is on, nothing is kept: its copies are masked and of no use later.
  Entries kept before are listed masked, and choosing one copies it masked.

## Switching it off

Clipboard history is a module (Settings → Plugins & modules → Modules, "Clipboard history"). Switched off, it is gone
from the palette, the pane menu, the shortcut and the settings, copies are no longer kept and the
ones kept so far are dropped. The "how long" setting keeps its value for when you switch it on again.
See [Modules](modules.md).

## Where it lives

Only in memory: the history is never written to disk, not into the session, an export or a
log, and each entry is wiped from memory when it goes (expired, cleared, pushed out, at the
end of Patina). Plugins cannot read it. What the desktop's own clipboard tool does with a copy
is up to the desktop.

The system policy can turn the history off: `[clipboard] history = false`, see
[System policy](policy.md#from-the-2x-keys-to-rules).
