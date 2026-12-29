# Session

Patina remembers the windows (with their size and whether they were
maximised), their tabs (order and active tab), the split layout including the
divider ratios, the working directory, name and profile name of each pane, and
the title of group tabs (see [Groups and broadcast](broadcast.md)). Screen
contents are never saved.

Host panes and groups are saved too: per pane the host, the user and the
[connection type](connection-types.md), per group its name, how it is spread
over tabs and which panes are excluded from broadcast. Never passwords or
commands. They come back disconnected: each host pane shows its host with
"Connect" (Enter) and, in a group, "Connect all"; nothing connects by itself,
and broadcast starts off. A saved host or user name that fails the usual
checks turns that pane into a plain shell; a group whose saved tabs do not fit
together comes back as plain tabs.

A pane or tab that shows a [plugin sidebar](plugin-sidebars.md#as-a-pane-or-tab)
is saved by the plugin's name and the sidebar's id only (never what it showed). It
comes back and asks the plugin again; if the plugin is gone or switched off, the
pane says so. Patina versions before 2.3.1 start a shell in its place.

The state is written to `$XDG_STATE_HOME/patina/session.json`, by default
`~/.local/state/patina/session.json` (directory mode 700, file mode 600),
when you close the window, when Patina is ended with SIGTERM or SIGHUP (for
example at logout; a second signal two or more seconds later ends a Patina
that hangs at once) and every few seconds while something changes. At
the next start it is restored if "Restore session at startup" is on. A directory that no
longer exists falls back to your home directory; an unreadable or foreign
file is ignored and a single fresh tab opens. Closing the last pane with
`exit` does not overwrite the saved session with an empty one. Only the first
Patina process restores and saves the session (a lock file `session.json.lock`
next to it tells them apart). Starting Patina again normally opens a window in
the running one (see [One Patina, dropdown window](windows.md#one-patina-dropdown-window));
a separate Patina (`--new-instance`, or with **One Patina for all windows** off)
opens a single fresh tab and leaves the saved session alone. Up to 256 tabs
are restored; a tab with more than 256 panes or splits nested deeper than 100
levels is left out. If not every pane of the saved session can start (the
[pane limit](known-limits.md), a shell that fails), the file is copied to
`session.json.bak` before it is saved again, and a notice says so. An existing
`session.json.bak` with other content is never replaced, and a link is never
read or copied: then `session.json` stays unchanged while this Patina runs.

With [persistent sessions](persistent-sessions.md) on, the shells themselves
keep running in the background when Patina closes, and come back with their
output at the next start.

Closing windows one after another removes them from the session one after
another, as in a browser: the next start brings back the windows that were
open when the last one closed.

## After a crash

If Patina did not end cleanly last time (a crash, a kill, a power cut), a bar
offers to bring back the tabs and panes of that session: **Restore** opens them
after the tabs there are (host panes disconnected, as always), **Dismiss** drops
the offer. Nothing else comes back: no output, no commands. The offer appears
only when the session did not come back by itself: with "Restore session at startup" off,
or when a start layout opened instead of the session.

For this, the Patina that owns the session keeps two small files in the state
folder (mode 600, never followed when they are links): `running` (process id,
start time and whether the first picture was drawn) and, while "Restore
session at startup" is off, `recovery.json` (the same content as `session.json`). Both
are deleted when Patina ends cleanly.
