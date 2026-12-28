# Job overview

The job overview lists every command that has been running for a while, in all panes of
all windows (the hidden [dropdown window](windows.md) too), the longest first. A click on a
row or Enter shows that pane: its window comes forward, its tab is selected, a maximised
other pane makes room, and the pane gets the keyboard focus.

## Opening it

- **Ctrl+Shift+Alt+J** (`job_overview`, can be changed in the [settings](settings.md)), or
- "Job overview" in the [command palette](command-palette.md).

The same shortcut or Escape closes it again. Up/Down (or Tab/Shift+Tab), Page Up/Down,
Home and End move the selection.

## What a row shows

- how long the command has been running, as a clock (`0:42`, `12:05`, `1:02:03`); it moves
  on every second while the overview is open,
- the command as typed, or, where that is not known, the name of the program in the
  foreground of a local pane ("unknown command" otherwise),
- where it runs: the window (when several are open), the tab (with its number when the
  window has several) and the name you gave the pane,
- the host the pane is connected to or its prompt shows, unless it is this computer.

## Which commands count

A command is listed once it has been running for at least
`[notifications] finished_after_secs` seconds (default 10, see
[Notifications](notifications.md)), the same threshold that decides on the notice when a
long command ends. The threshold applies even while those notices are switched off.

Patina has to know when a command started. That works

- with the [shell integration](command-blocks.md#shell-integration) (OSC 133 marks): the command and its
  start come from the marks;
- without it, at a recognised [`user@host` prompt](user-host.md): Enter starts the clock
  and the line you submitted is the command.

## Limits

- A program started in a shell without the shell integration and without a recognisable
  `user@host` prompt is not listed: nothing tells when it started.
- For a command on a remote host without the shell integration the program name is not
  known (only the local `ssh` runs in the foreground); the row then shows the line you
  typed, or "unknown command".
- An ended host connection lists nothing, even if its last command never reported its end.

## Privacy and security

The command texts are read from the screen (or from what you typed), cleaned to one line
and shortened. They are kept only while the overview is open, are never written to a file
or a log and leave the computer nowhere. A remote program can make up a command's marks;
the overview only shows its text, nothing in a row is a link or runs anything.
