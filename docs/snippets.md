# Snippets

A snippet is a piece of text for the shell with a name: a command you type
often. Insert one with Ctrl+Shift+S or the context menu entry "Snippets…" (the
[command palette](command-palette.md) with only the snippets in it), or find it
in the normal palette by its name or description. The text goes to the focused
pane.

* **Placeholders**: `{{name}}` (a letter or `_`, then up to 30 letters, digits,
  `_`, `-` or spaces) asks for a value before the text is inserted. One small
  field for each different placeholder, in the order they appear; the same
  name twice is asked once. A live preview line shows the result (`↵` marks a
  line break; invisible characters such as zero-width spaces or direction marks,
  which are sent too, show as `�`). Tab moves between the fields, Enter inserts, Esc cancels. The
  values are remembered for the next use while Patina runs (never saved).
  `{{` that does not form a placeholder stays as it is.
* **Values are inserted as typed**, no quoting for the shell is added. But a
  value can never carry a line break or another control character (they are
  removed as you type, with a hint), so a value cannot add a second command.
  The line breaks you wrote into the snippet itself are kept.
* **Send Enter** presses Enter after the text. Without it the text is only
  inserted, and you press Enter yourself.
* **It goes the way pasted text goes**, nothing shorter: with broadcast on it
  reaches every participating pane; a text with a line break (or with Enter) into
  several panes asks first, like a multi-line paste; in a live pane a dangerous
  command asks as it does when typed or pasted (the question shows the text
  including the Enter). The text uses bracketed paste if the program asked for
  it, Enter follows outside of it. A text that runs (with Enter or a line break)
  into a shell without bracketed paste goes with spaces for its tabs (a tab would
  complete there), and not at all if it holds letters beyond ASCII (an older line
  editor in a C locale may read them as editing keys); a notice says so. The same
  holds for rule runs, runbook steps and plugins.
* Manage them under **Settings → Snippets & automation → Snippets**: add, duplicate, move up or down,
  delete (asks first), name, optional description, text (several lines),
  "Send Enter". The page lists the placeholders it found. A name must be
  unique, a text must not be empty (at most 8 KB, at most 12 different
  placeholders, 200 snippets); what cannot be applied is explained below the
  field and not applied. **Do not put secrets into snippets: they are stored
  in plain text.**
* They live in `$XDG_CONFIG_HOME/patina/snippets.toml` (mode 600, written
  atomically), separate from `config.toml`. Hand-edits are picked up within
  about two seconds. Entries that cannot be used (no or too long name, empty or
  too long text, control characters, duplicate names, too many placeholders)
  are left out with one notice (counts only; nothing of a snippet is ever
  logged). Before Patina rewrites a file that had such entries it keeps a copy
  as `snippets.toml.bak`.
* **Where a snippet is offered**: optionally limit it to host name patterns
  (`web-*`, `db?.example.com`), host lists or groups, profiles, or local panes
  (any of them fits; nothing set = everywhere). The host of the focused pane
  counts: the host Patina connected it to, an ssh/tsh running in it, or the
  host its prompt shows. With broadcast on, a snippet is offered only if it
  fits every participating pane. The palette row "Show hidden snippets" lists
  the others dimmed, with what they are for; inserting one of them asks first.
  The snippets page shows whether the snippet fits the current pane. This is a
  convenience, not a safety check: the live host guard still applies. Older
  versions of Patina ignore these settings (with a notice).
* Snippets are not part of the session and need no network.

Example (`\n` is a line break; write the text on one line, in quotes):

```toml
version = 1                                # the file format, see Files and formats

[[snippet]]
name = "Disk usage"
description = "Largest folders here"       # optional
text = "du -h --max-depth=1 | sort -h | tail"
enter = true                               # press Enter after the text (default false)

[[snippet]]
name = "Copy to host"
text = "scp {{file}} {{user}}@{{host}}:~/"

[[snippet]]
name = "Two steps"
text = "cd {{folder}}\nls -la\n"

[[snippet]]
name = "Restart nginx"
text = "sudo systemctl restart nginx"
hosts = ["web-*"]                          # host name patterns (* and ?)
host_lists = ["Production"]                # members of a host list, tabs of a group
profiles = ["Work"]                        # shell panes of a profile
local = true                               # panes without a remote host
```
