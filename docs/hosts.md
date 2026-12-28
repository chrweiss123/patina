# Hosts

## Host quick picker

Ctrl+Shift+H opens a search over all hosts Patina knows: `~/.ssh/config`,
your host lists, the history and Teleport (each can be switched off in
Settings → Hosts & Broadcast), your [serial consoles](serial-console.md) and
hosts from [plugins](plugins.md). Type to filter (fuzzy); each row shows its
source.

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

Settings → Hosts & Broadcast → "Host notes" keeps a short note per host, one
per line: the host name, then the note (`web01 Primary web server`). A note is
one plain line of at most 120 characters (line breaks, control and invisible
characters are removed); a line without a valid host name (also `user@host`),
without a note, or for a host that already has one is named in red, and
"Save notes" waits until every line is a note. Host names are matched without
regard to case.

A note shows in the header row of the host's panes (cut to 40 characters; the
whole note is its tooltip) and in the host's row of the quick picker. It is
only shown, never searched or sent anywhere. Saved notes show at once; a note
edited by hand in `hosts.toml` shows when the quick picker opens next.

A host list can be marked "Only on this device" in its editor (the list shows
"This device"): an export of the settings leaves such lists out. Saving a list
from the "Open hosts" dialog keeps that mark.

Notes and the mark live in `hosts.toml` (`[[note]]` tables with `host` and
`text`, `device_only = true` in a `[[list]]`), as do a list's user (`user =
"root"`, or `own_user = true` for "Own user") and hosts with their own user
(`hosts = ["web01", "admin@web02"]`). An older Patina reads such a file too
(without the `user@host` entries; "Own user" becomes no user) and backs it up
to `hosts.toml.bak` before it rewrites it.

## tmux on a host

"Connect with tmux" in the command palette shows the tmux session `patina` of
the focused host pane's host as tabs and panes. See [tmux](tmux.md).
