# File preview (3.0)

The preview shows one file in a pane, next to your terminals. It only reads: it never writes,
never runs anything and never changes anything on a host.

## Open a file

- **Command palette or keyboard**: "Open preview…" (Ctrl+Shift+Alt+O), then type the path in the header of the new pane.
- **File browser**: choose a file, then "Preview in pane". A file on a host is read over the
  connection the file browser already has.
- **Terminal**: select a path (`/…` or `~/…`) and choose "Preview file" in the context menu.
  In an ssh pane the path is read on that host.
- **Drag a file** from your file manager onto a preview pane. Dropping on a terminal does what
  it always did.

A preview pane is saved with the session. After a restart the file of this computer is read
again; a file on a host waits until you press **Reload** (Patina does not connect by itself).

## What it shows

| Type | Shown as |
|------|----------|
| Markdown | Headings, lists, tables, fenced and indented code, quotes, links (also `[text][label]` with a `[label]: url` line). "Source" shows the text. |
| JSON, YAML | A tree you can fold. "Source" shows the text. |
| CSV, TSV | A table; the separator (`,` `;` tab `|`) is detected. |
| Log | The end of the file, with the colours of [log highlighting](log-highlighting.md). |
| PNG | The picture, fitted to the pane. |
| Anything else that is text | Plain lines. UTF-8 and UTF-16 (with a byte order mark) are read; the header says which. |
| Binary | A refusal and the first bytes as hex. |

Other picture formats (JPEG, GIF, WebP, SVG, …) are refused with a message; only PNG is decoded.

## Keys

| Key | Does |
|-----|------|
| Ctrl+F | Search in the file (Enter / F3 next, Shift+F3 previous, Esc closes) |
| Ctrl+C | Copy the selected lines |
| Ctrl+R | Read again |
| ↑ ↓ PageUp PageDown Home End | Scroll |

The header also has buttons for the source view, line wrap, follow (logs) and fit (pictures).
The follow timer checks the size, the time of the last change and the inode, so a log that is
rotated or rewritten to the same length is read again.
The same commands exist in the palette as `preview.*`.

## Limits

Only the first 8 MiB of a file are read (a log: the last 8 MiB), at most 100 000 lines, each
line cut after 4000 characters. A tree has at most 64 levels and 200 000 values, a CSV 100 000
rows and 256 columns, a picture 4096 px per side and 8 million pixels. When a limit applies, the
footer says so. Text that is not valid UTF-8 (or UTF-16) is shown with replacement characters.

## Switching it off

The preview is a module (Settings → Plugins & modules → Modules, "File preview"). Switched off, its commands, the
"Preview file" entry of the pane menu and its settings are gone, and the open previews are dropped
from memory. A preview pane that stays open shows a placeholder while the module is off and shows
its file again when the module is switched on. See [Modules](modules.md).

## Safety

- A file of this computer must be a regular file. Devices, pipes, sockets and `/proc` are
  refused. A link is followed only when you typed or chose that path yourself.
- A file on a host is read over SFTP with the size checked first. The path is never part of a
  shell command.
- A link in Markdown goes through the [link checks](mouse.md) and is never opened by
  itself. A remote image is never fetched; only a PNG below the folder of a file on this computer is shown (a file on a remote host shows no images) (at most 16,
  2 MiB each, never through a link, never from a path with `..` and never from a folder that
  is a link to somewhere else).
- YAML is read with a small strict reader: anchors, aliases and tags are not followed, so a
  "billion laughs" file stays small. Such a file is shown as text.
- In [presentation mode](presentation-mode.md) host names are masked and so are the pictures.
  Copy copies the real text.
- The readers are covered by the fuzz targets `preview_markdown` and `preview_structured`.
