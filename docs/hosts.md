# Hosts

## The host inventory

Patina keeps one list of hosts for the quick picker, the [host cockpit](host-cockpit.md),
[broadcast](broadcast.md), [live hosts](live-hosts.md) and the host info. It is filled from:

- `~/.ssh/config` and the files it `Include`s. Patina only reads them, runs nothing in them
  and skips `Match` blocks. It reads regular files below your home folder and `/etc/ssh`
  only (at most 256 files of 1 MiB, 16 levels deep); a link that leads elsewhere, a loop
  and an entry that is not a valid host name are not used, and the page says so. Patina
  looks again when the window gets the focus and a file changed, or on "Rescan ssh config".
- the hosts you typed in (Settings → Connections → Hosts & Broadcast → Hosts → "Add host"): name,
  address, user, port, tags and groups,
- [plugins](plugins.md) with the right to supply hosts, and Teleport.

A host of a plugin or Teleport never replaces a host you typed in or one from your ssh
configuration: its row is left out and a notice names it.

Every host can have **tags** and **groups** (spaces and commas are not part of one; at most
64 characters). They are Patina's own: for a host of your ssh configuration they are kept
beside it and survive a rescan, nothing is written to `~/.ssh/config`. A host list of
earlier versions is a group now. A `# patina: group name` comment above a `Host` line in
the ssh configuration makes the group too; the host list dialogs show it with its hosts (to
change it, edit the comment). The tag `live` marks a live host like the
[live pattern](live-hosts.md) does.

The hosts, their labels, groups, notes, connection types and the
[host info](host-info.md) are in `inventory.json` next to `config.toml`
(mode 600, at most 8 MiB, written atomically). A file Patina cannot read is never
overwritten; entries it cannot use are left out with a notice, and the file is copied to
`inventory.json.bak` before it is rewritten (also when an earlier copy exists). Before
every save Patina checks that the file is still the one it read: if another Patina process
wrote it meanwhile, nothing is overwritten, the other version is loaded, and a notice asks you
to make your change again. Patina 3.0 does not read the `hosts.toml`,
`host-info.toml` and `host-tags.txt` of earlier versions.

Two names for one address are two hosts, but the old views (the cockpit, the lists) know a typed-in
host by its address only: there the tags and groups of both names are joined, so the tag `live` is
never lost.

Host names, users and ports go to ssh as separate arguments, never through a shell. A port you
typed in is passed as `-p`; a host from your ssh configuration gets its port from ssh itself.
[Presentation mode](presentation-mode.md) masks the hosts on the page, in the picker and in
the cockpit.

## Host quick picker

Ctrl+Shift+H opens a search over all hosts Patina knows: the inventory above
(`~/.ssh/config` and typed-in hosts can be switched off in Settings → Connections → Hosts &
Broadcast), the history and Teleport, your [serial consoles](serial-console.md)
and hosts from [plugins](plugins.md). Type to filter (fuzzy); the search also finds
tags and groups. Each row shows its source, its tags (`#prod`) and its groups.

- Up / Down move, Tab (Shift+Tab) selects a row and moves on, a click
  selects too. Enter opens the selection, or the highlighted host without one.
  A double click opens that host alone. Esc closes.
- One host opens in a new pane, several as a group (named after their host
  list if they all come from one).
- User: empty leaves it to the host's own user or ssh; a name here applies to
  all hosts.
- A host name no source knows (also `user@host`) is offered as "Connect to
  ...", so any host can be reached.
- Connections start directly, without a shell; names are checked strictly first.
  `mosh://`, `telnet://` and `ssh://` in front of a host choose the
  [connection type](connection-types.md).
- A second pane to the same host reuses the open ssh connection, see
  [Shared ssh connections](ssh-sharing.md).
- History: hosts opened this way, and hosts reached with `ssh` or `tsh ssh`
  in a pane (Patina checks the pane's foreground process every 3 seconds).
- Paired devices are listed as "Kept shells on “…”": such a row opens that device's kept
  shells (see [Shells of a paired device](remote-devices.md#shells-of-a-paired-device)).

## Open a host list

Ctrl+Shift+L (or "Open host list…" in the context menu) opens a dialog for
any list of host names: paste it from a spreadsheet, a ticket or a file.

- Host names may be separated by line breaks, spaces, tabs, commas or
  semicolons; `#` starts a comment. Duplicates are removed (the count then
  reads "22 of 24 unique"; case and the brackets of an IPv6 address do not
  matter), entries that are no valid host name are listed in red and skipped.
- User: "No user" (ssh decides), "Own user" (your login name on the computer
  the list is opened on) or "Other user" (the name in the field). It applies to
  the hosts without their own user; an entry's own `user@host` always wins.
- Find and replace changes the host names in the list: plain text, case is
  ignored, users are left alone. "Only at the end" replaces only a matching
  end; with an empty search it appends the replacement to every host (short
  names to full names). The right column shows each host before and after;
  "Replace" stays off while a result would be no valid host name. Replace
  rewrites the list one entry per line (comments are dropped); "Undo" brings
  it back.
- "Save as host list" stores the hosts under a name (an existing list with
  that name is replaced), with the user choice and each host's own user.
- Ctrl+Enter or "Open" opens one host in a new pane, several as a group (see
  above). Esc cancels.

## Host notes

Settings → Connections → Hosts & Broadcast → "Host notes" keeps a short note per host, one
per line: the host name, then the note (`web01 Primary web server`). A note is
one plain line of at most 120 characters (line breaks, control and invisible
characters are removed); a line without a valid host name (also `user@host`),
without a note, or for a host that already has one is named in red, and
"Save notes" waits until every line is a note. Host names are matched without
regard to case.

A note shows in the header row of the host's panes (cut to 40 characters; the
whole note is its tooltip) and in the host's row of the quick picker. It is
only shown, never searched or sent anywhere. Saved notes show at once.

A host list can be marked "Only on this device" in its editor (the list shows
"This device"): an export of the settings leaves such lists out. Saving a list
from the "Open hosts" dialog keeps that mark.

Notes, the mark, a list's user and the hosts with their own user live in
`inventory.json` (see above). A host list is a group of the inventory: its name has no
spaces or commas and at most 64 characters.

## Open SSH pane

"Open SSH pane" in the context menu of a host pane starts the same connection once more in a
new pane beside it. In a pane where you typed `ssh …` yourself it takes over, from the running
command line: `-p port`, `-l user` or `user@host`, `-J` (one or more jump hosts, `a,b`) and `-i`
(an absolute path to an identity file of yours). Nothing is evaluated and no shell is involved:
the new command is built as an argument list, and host, user and jump hosts pass the checks of
every host (no leading `-`, no blanks or control characters). `-o`, `-F` and the like are never
passed on. Options that are not taken over (`-L`, `-o ProxyCommand=…`, a second `-J`, …) are
named in a notice and the pane opens with the rest. A `-J` or `-i` value that is not usable, or an
identity file that is missing or not yours, opens no pane at all (it would connect another way than
typed). The options stay with the new pane for its reconnects, but not in the saved session: a
restored pane connects as the plain host. A pane with jump hosts or an identity file does not join
a shared connection.

## The note editor

"Host note…" (context menu, command palette) opens a card with a multi-line text for the host:
Markdown in the subset of [host info](host-info.md) (`**bold**`, lists, `` `code` ``, links), at
most 8000 characters. Ctrl+S saves, Esc closes; with unsaved changes Patina asks first (keep
editing, discard, save). The note is the host info entry `Note: <host>` for exactly that host in
`inventory.json`, shown on the card of the host's panes when one opens. Other entries are never
touched; an empty text removes the note. Nothing is written while `inventory.json` has
entries Patina cannot use, and a failed save leaves the card and the text as they are. The
short one-line notes above stay as they are. In presentation mode the host name and the text are
hidden.

## tmux on a host

"Connect with tmux" in the command palette shows the tmux session `patina` of
the focused host pane's host as tabs and panes. See [tmux](tmux.md).
