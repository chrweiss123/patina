# tmux

Patina can show a tmux session on an SSH host as its own tabs and panes. It
uses tmux control mode: each tmux window becomes a tab, each tmux pane a
pane. The session keeps running on the host, so you can close Patina, come
back later and attach again, from Patina or from a plain `tmux attach`.

## Requirements

- A pane opened for an SSH host (from the quick picker, a host list, a
  group or a profile). "Connect with tmux" is not offered for a local shell.
- tmux 3.2 or newer, already installed on the host. Patina never installs or
  changes anything on a host; without tmux you get a notice and no tab.
- A login without a password prompt: an SSH key, an agent or a
  [shared connection](ssh-sharing.md). The tmux connection is a separate ssh
  process without a terminal (`ssh -T` with `BatchMode=yes`), so it cannot ask
  for a password. When Patina shares connections for the host, the tmux
  connection gets the same options as the host's panes: with the host pane
  you started from logged in, it needs no login of its own.
- SSH only; Teleport (`tsh`) hosts are not supported.

## Connect

Focus the host pane and choose **Connect with tmux** in the command palette
(Ctrl+Shift+P). Patina attaches to the tmux session `patina` on that host and
creates it if it does not exist yet. A toast says when the connection is up.

- Every tmux window opens as a tab named "window (tmux)", next to the tab you
  were in; the active tmux window becomes the visible tab.
- The host pane you started from stays as it is.
- At most 50 windows are shown; a notice says when the session has more.

## Working in tmux tabs

- Typing, pasting and the mouse work as in any pane; the input goes to tmux.
- Splitting a pane (shortcut, context menu or command palette) splits it in
  tmux.
- **New tmux window** (command palette) opens a new tmux window as a tab.
- The layout follows tmux: panes, sizes and window names change when tmux
  changes them, also after `tmux` commands typed inside a pane or from another
  client attached to the same session.
- The size Patina reports to tmux follows the tab, the window and the font
  size.

## Detach and reconnect

- Closing a tmux pane or tab, or **Detach from tmux** (command palette),
  detaches from the session. Nothing is ended on the host: the session, its
  windows and their programs keep running.
- After a detach, or when the connection drops, the tmux tabs stay with the
  bar "Connection ended". R (or **Reconnect tmux** in the command palette)
  attaches again and fills the same panes; Enter closes the pane.
- When the tmux session ends on the host (its last window closes), Patina
  shows a notice and the tabs stay as they were.
- Quitting Patina detaches too.

## The same protections

tmux panes are host panes: [live hosts](live-hosts.md) marks and confirmations,
the paste confirmation, [broadcast](broadcast.md) and
[evidence logs](evidence-log.md) work in them as in any other host pane.
OSC 52 (clipboard writes from programs) stays off. Commands Patina sends to
tmux are fixed words, ids and numbers; typed text is sent hex-encoded, never
as tmux command text.

## Limits

- On attach each pane shows its last 2000 lines of history.
- The screen behind a full-screen program (an editor, `top`) is not restored
  on attach; the program shows its screen again on its next redraw.
- Terminal modes a program set before you attached (mouse reporting,
  bracketed paste, …) return when the program sets them again.
- In tmux tabs, moving panes or tabs (also to another window), dragging a
  divider, maximising, zooming a pane, saving the tab as a layout and
  duplicating the tab are not available; tmux decides the layout.
- tmux tabs are not saved with the session or in layouts; after a restart,
  connect again.
- A zoomed tmux window shows all its panes.

## System policy

Administrators can turn the integration off:

```toml
[tmux]
enabled = false
```

More in [System policy](policy.md).
