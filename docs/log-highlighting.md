# Log highlighting

Log highlighting colours what matters when you read logs in the terminal:

| What | Example | Colour (from the colour scheme) |
|---|---|---|
| IP addresses, v4 and v6 | `10.0.0.1`, `fe80::1` | cyan |
| Hashes (MD5, SHA-1, SHA-256) | `d41d8cd98f00b204e9800998ecf8427e` | magenta |
| URLs | `https://example.com/x` | blue |
| Timestamps | `2024-05-01T10:20:30Z`, `May  1 10:20:30`, `01/May/2024:10:20:30 +0200`, `10:20:30` | green |
| Error words | `error`, `failed`, `fatal`, `critical`, `denied`, `refused`, `panic`, … | bright red, bold |
| Entries of your **IOC lists** | an address, domain, hash or URL from your list | bold, underlined, on red |

The colours are made readable on the terminal's background. A **click** on a coloured
text (press and release on the same cell, no Ctrl, Shift or Alt) copies it to the
clipboard and shows "Copied: …". Dragging still selects as usual.

## Switching it on

It is **off by default**: it changes how program output looks and a click on a coloured
text replaces the clipboard, which nobody should get by surprise. Switch it on

* for all panes: **Settings → Terminal → Log highlighting → Highlight log output**, or
  `log_highlight = true` in `[terminal]` of `config.toml`;
* for the panes of one profile only: `log_highlight = true` (or `false`) in its
  `[[profile]]` entry. Without the key the profile follows the global switch.

```toml
[terminal]
log_highlight = false
ioc_files = ["~/ioc/feed.csv", "/srv/cases/4711/iocs.txt"]

[[profile]]
name = "Analysis"
log_highlight = true
```

## IOC lists

`ioc_files` lists your own files (absolute paths or `~/…`):

* **Text** (any name not ending in `.csv`): one entry per line, the first word counts, the
  rest of the line is a note. Lines starting with `#` are comments.
* **CSV** (`.csv`): the first column, or the column whose header is `ioc`, `indicator` or
  `value` (any case). Quoted fields (`"a,b"`) work. Lines starting with `#` are comments.

Entries are compared without case. Defanged entries are made whole again (`evil[.]com`,
`hxxp://…`). An entry matches a whole token of the output only (`evil.com` is found in
`https://evil.com/x` and `root@evil.com`, not in `notevil.com`).

The files are read when the settings are applied (start, saving the settings, a change of
`config.toml`) and only while log highlighting is on somewhere; they are read again when the
list or a file's time or size changed. Problems (missing file, too large, skipped lines)
show in the notice bar.

## What wins

Strongest first: the selection, search matches, the cursor, the prompt's `user@host`
colour, IOC entries, then the other kinds. The detectors only colour text the program left
in its default colours: what a program coloured itself keeps its colours. IOC entries are
drawn over program colours too. Links keep their underline. Where two kinds overlap, a URL
wins over an address or hash inside it, an IOC entry over everything it overlaps.

## Limits

* Only the rows in view are looked at, each row on its own: a match cut by a line wrap is
  not found. A row's result is kept by a hash of its content (up to 8192 rows, shared by
  all panes), so scrolling and new output do not scan unchanged rows again.
* IOC lists: at most 16 files, 4 MiB each, 100,000 entries in all; lines longer than 512
  characters and entries shorter than 3 characters are skipped.
* The detectors are a hint for the eye, not a parser: a version number with four parts
  looks like an IPv4 address. Hashes are recognised by length only (32, 40 or 64 hex
  digits as a whole word).
* Full-screen programs (`less`, `vim`) are highlighted too.

## Security notes

* Nothing of this reaches the program, the shell or the copied selection; it is colour only.
* The clipboard is written only on your click, never through OSC 52. Text with control or
  hidden characters is never copied.
* IOC files are only read, never written; only regular files are read, with the size
  limit checked before and while reading. Nothing is fetched from the network.
