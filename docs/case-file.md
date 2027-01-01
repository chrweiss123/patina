# Case files

A case file collects what belongs to one incident: the panes involved, command blocks,
your notes and bookmarks, each with its time in UTC. The file is only ever appended to,
and its entries form a SHA-256 hash chain, so a change made afterwards shows up when the
file is checked.

## Using it

- **Ctrl+Shift+Alt+C** (or "Case file…" in the [command palette](command-palette.md))
  opens the card: the open case, else the list of case files.
- **New case…**: an ID (for example the ticket number, at most 64 characters) and a
  title. The file is created right away with its first entry.
- **Open case…**: the list of case files; opening one reads and checks the whole chain.
  One case is open at a time, for all windows.
- Adding to the open case:
  - a command block: **Add to case** in the block's context menu, or "Command block: add
    to case" in the palette (the selected block, else the newest finished one). The entry
    holds the command, the output (at most 256 KB), the exit code, the start time, the pane
    and the `user@host` of the block's own prompt, as "Copy block as evidence" names them;
  - a note: the note field on the card, or "Add note to case" in the palette;
  - the focused pane: "Add pane to case" (its name, host and user);
  - the focused pane's [bookmarks](recording.md#bookmarks-and-the-scrollback): "Add bookmarks
    to case" (the marked lines; those the case has already are not added again).
- **Check case file** (card or palette) reads the file again and says "Case file unchanged"
  or names the first broken entry and why.
- **Head hash**: the card shows the head hash (the hash of the last entry) and the number of
  entries; **Copy head hash** copies the whole hash. To compare it later, paste a noted head
  hash (all 64 hex digits, or at least the first 16 the card shows) into the field, with the
  entry count if you noted it, and press **Compare**. Patina reads the file again and says
  whether it **matches**, whether the noted entries are unchanged and **the file has more
  entries since**, or that it **does not match** (with the count: the first difference is at
  or before that entry).
- **Export Markdown** / **Export JSON** on the card (or "Export case…" in the palette)
  writes the case into the case folder, redacted as ticked on the card. The redaction is the
  one of the [evidence log](evidence-log.md#redaction): the same categories, own patterns and
  defaults (`[recording] redact`, `redact_patterns`).
- **Close case** stops working on the case; the file stays.

Without an open case the palette's entries open the list of case files and say so.

## Where the files are

In the folder `cases` inside the recording folder (`[recording] folder`, by default
`~/Documents/patina-protokolle/cases`): one file `<id>-case-<UTC time>.jsonl` per case, and
the exports `<id>-case-export-<UTC time>.md` / `.json`. The folder has mode 0700, the files
0600. A file in the place of a case file that is a symbolic link is not followed.

Several Patina processes may work on the same case: adding holds an exclusive lock (`flock`)
on the case file, checking a shared one. A process waits up to 2 seconds for another; then it
adds nothing and says "the case file is in use by another Patina".

## The chain format

Each line of a case file is one JSON object (JSON lines, UTF-8), ended by a line break,
with exactly these keys:

| Key     | Value |
|---------|-------|
| `v`     | `patina-case-1` |
| `case`  | the case ID (the same in every entry) |
| `seq`   | the entry's number, 1, 2, 3, … (a JSON number) |
| `at`    | when it was added, `2026-12-25T10:00:01.123Z` (UTC) |
| `kind`  | `open` (the first entry only), `pane`, `block`, `note` or `marker` |
| `when`  | when it happened, if not when it was added (a block's start), else empty |
| `pane`, `host`, `user` | where, if known, else empty |
| `title` | the case title (`open`), the command (`block`), else empty |
| `text`  | the output (`block`), the note, the marked line (`marker`) |
| `exit`  | the exit code of a block (decimal), else empty |
| `prev`  | the hash of the entry before; 64 times `0` for the first |
| `hash`  | the hash of this entry |

**Canonical form.** The hash is the lower-case hex SHA-256 of the entry's canonical form:
for each field in the order `v, case, seq, at, kind, when, pane, host, user, title, text,
exit, prev` the bytes

```text
<name>:<length>:<value>\n
```

where `<length>` is the length of the UTF-8 value in bytes, in decimal without leading
zeros, and `seq` is written in decimal. The length prefix makes the form unambiguous without
escaping. Only the values count, not how the JSON line spells them. Example, the first entry
of case `A` without a title at 2026-12-25 10:00 UTC:

```text
v:13:patina-case-1
case:1:A
seq:1:1
at:24:2026-12-25T10:00:00.000Z
kind:4:open
when:0:
pane:0:
host:0:
user:0:
title:0:
text:0:
exit:0:
prev:64:0000000000000000000000000000000000000000000000000000000000000000
```

**The check** goes through the lines in order and stops at the first entry that is not
valid: a line that is no such object or has a value that is not allowed (unknown keys,
missing or doubled keys, a control character, a value too long), a number out of order (an
entry removed, added or moved), another case ID or an `open` entry that is not the first, a
`prev` that is not the hash of the entry before, a `hash` that does not match the content.
**A last line without its line break** (an interrupted write, or a cut file) is reported as
incomplete; the entries before it are still shown. A broken case can be read and exported,
but nothing more is added to it.

The JSON export holds every entry with `prev` and `hash`; without redaction its entries,
with `"v": "patina-case-1"` added, are again lines of a valid case file. An export in which
something was redacted has no hashes (`head` is empty, the entries have no `prev` and
`hash`): see the limits below.

## Limits

- The chain makes changes visible, it does not prevent them: whoever can write the file can
  cut off entries at the end or rewrite it from some entry on with new hashes. Note the
  **head hash** and the number of entries (shown on the card and in every unredacted
  export) somewhere else — in a ticket, a mail — and compare them later (**Compare** on the card).
- The lock is advisory: it orders Patina processes, other programs can still write the
  file (the chain shows it).
- At most 10,000 entries per case, 256 KB of text per entry (longer output is cut and
  marked `[…]`), 64 MB per file.
- An export in which something was redacted leaves out every hash and the head hash. Each
  hash covers a whole entry: with the rest of the entry shown, a redacted value with few
  candidates (an address, a host of a known inventory) could be found again by hashing each
  candidate. An export without redaction has them all and can be checked against them.
- Notes, panes and bookmarks are added only when you add them: nothing is collected on its
  own, and keystrokes are never recorded.

## Security notes

The case file holds commands and their output as they were on screen and may contain
secrets; it is written unredacted (redaction applies to exports only), into a private folder
(0700) with private files (0600). Case files are read as untrusted input: lines, values and
the file size are bounded before anything is parsed.

## Switching it off

The case file, the evidence log and the timeline of a case are one module (Settings → Plugins & modules → Modules, "Case
file"). Switched off, its commands, shortcuts and settings page are gone from the palette, the menus
and the settings, "Copy block as evidence" and "Add to case" leave the block menu, the evidence logs
that run are finished and kept, the cards close and nothing starts a log by itself. The logs and case
files on disk and the settings stay. See [Modules](modules.md).
