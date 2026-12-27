# Shared ssh connections

When you open a second pane to a host you are already logged in to, Patina
lets it use the ssh connection that is already open: no second login, no
second password or 2FA prompt, and the pane is there at once. This uses
OpenSSH's own connection sharing (ControlMaster). Patina adds these options to
the ssh command line of a host pane:

```text
ssh -o ControlMaster=auto -o ControlPath=$XDG_RUNTIME_DIR/patina/ssh/%C -o ControlPersist=300 -- web01
```

Panes to the same host with the same user share one connection. A pane that
leaves the user to ssh (a host from `~/.ssh/config`, or no user given) shares
with a pane that names the same user ssh would pick. It is on by default.

## When Patina leaves it to ssh

Patina adds nothing, for every host, when:

- your ssh configuration sets up sharing itself: `~/.ssh/config`,
  `/etc/ssh/ssh_config` or a file they include mentions `ControlMaster`,
  `ControlPath` or `ControlPersist` anywhere (any value, any `Host` or `Match`
  block). Your own setup always wins and Patina never changes it.
- Patina cannot read all of that configuration (an unreadable file, an
  `Include` with `%` tokens, `${…}`, `~user`, `[…]` or `\`, a folder of an
  `Include` pattern that cannot be listed or holds a name that is not UTF-8,
  a pattern with too many matches, too many or too deeply nested includes).
- the runtime folder (`$XDG_RUNTIME_DIR`) is missing or not private, or its
  path is too long for ssh's sockets.

The settings say which of these applies. Teleport (`tsh`) panes and
[SSH tunnels](tunnels.md) never share.

## Settings and policy

Settings → **Hosts & Broadcast**, "Shared ssh connections":

- **Share one connection per host**: on or off.
- **Keep an unused connection open for**: 30 s to 1 h (default 5 min).
- **Not for these hosts**: host patterns separated by commas, as for
  [live hosts](live-hosts.md) (for example `db-*, *.prod`). These hosts always
  get a connection of their own.

The keys in the configuration file are `share_connections`,
`share_keep_seconds` and `share_except` in `[hosts]` (see
[Configuration file](configuration.md)). Administrators can forbid sharing
with `[ssh] connection_sharing = false` (see [System policy](policy.md)).

## In the pane

- A pane started with a shared connection shows the pill
  **shared connection** in its header.
- **Disconnect shared connection** (context menu and command palette) ends
  the connection and with it every pane that uses it. When other panes still
  run over it, Patina asks first. The question also counts panes to the same
  host that leave the user to ssh, and a [tmux connection](tmux.md) to the
  host, which detaches (the tmux session keeps running there). The menu entry
  can be hidden like the others. An alias and the host name it stands for can
  end up on the same connection; their panes then end together (Reconnect
  starts them again).
- **Reconnect** after a network warning first stops the shared connection, so
  the pane logs in anew instead of waiting on a dead connection. Any other way
  back to that host after the network went away (Connect after Disconnect, a
  group's **Reconnect all**, a new pane, connecting or reconnecting tmux)
  stops it first the same way, once; a new pane waits for that. This also
  holds for a connection Patina opened earlier whose panes had all ended: it
  may still be open for the time set under **Keep an unused connection open
  for**.

## How long a connection lives

After the last pane to the host closed, the connection stays open for the keep
time, also when Patina quits, and then ends by itself. It also ends with
Disconnect shared connection and becomes unreachable when you log out.

While it is open, any program of your own user can open sessions over it
without logging in (as with ssh-agent). Turn sharing off, or exclude hosts,
where that matters. An import that changes sharing or the excluded hosts is
marked "Check" in the import preview.

## Passwords and 2FA

The first pane logs in as usual; the following ones need no login. Panes
opened at the same moment (a group) may each log in on their own; ssh then
prints a line like "ControlSocket … already exists, disabling multiplexing".
This is harmless.

## Your own setup

If you prefer your own settings, put them in `~/.ssh/config`; Patina then
stays out completely:

```text
Host *
    ControlMaster auto
    ControlPath ~/.ssh/cm-%C
    ControlPersist 10m
```

## Not OpenSSH?

If `ssh` on your computer is not OpenSSH and does not know these options,
turn **Share one connection per host** off.
