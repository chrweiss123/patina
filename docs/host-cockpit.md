# Host cockpit

The host cockpit shows all your hosts in the sidebar at the right edge of the window: with
their tags, a search, a reachability check and Connect.

## What it lists

The hosts of every source that is switched on in **Settings → Hosts & Broadcast**, the same
as the [host picker](hosts.md):

- your own host lists,
- `~/.ssh/config` (only read, never written),
- the hosts you opened before,
- Teleport (`tsh ls`, when you are logged in),
- hosts that [plugins](plugins.md) deliver.

A host that comes from several sources is one row; the row names all its sources.

## Using it

1. Press **Ctrl+Shift+Alt+H** or choose **Show or hide the host cockpit** in the command
   palette. The sidebar opens and takes the keyboard.
2. Type to search. Every word must be found in the host name, the user, the source or a tag.
   A word starting with `#` searches the tags only: `#prod web` finds hosts tagged `prod…`
   whose name, user or source contains `web`.
3. **Up/Down** (and Page Up/Down, Home, End) choose a host; a click does too.
4. **Enter** or **Connect** opens the host in a new pane beside the focused one, exactly as
   the host picker does.
5. **F3** or **Check** checks whether the host is reachable (see below).
6. **F2** or **Tags…** edits the host's tags; **Enter** or **Save** stores them.
7. **F5** or the clock button reads the hosts and the tags again.

**Esc** gives the keyboard back to the terminal (the sidebar stays open); the shortcut closes
the sidebar.

## Tags

Tags are separated by spaces or commas. A tag has at most 32 letters, digits, `-`, `_` or
`.`; a leading `#` is dropped and upper case becomes lower case. A host has at most 16 tags.
Save an empty field to remove a host's tags.

Patina keeps the tags in its own file next to the config file, only you can read it:

```
~/.config/patina/host-tags.txt      ($XDG_CONFIG_HOME/patina/host-tags.txt)
```

One host per line, then its tags:

```
web01.example.org prod web
db1 prod db
```

You can edit it by hand. Lines Patina cannot read are reported in the cockpit, and Patina does
not overwrite the file until you correct or remove them.

## Reachability check

A check only runs when you ask for it: opening the cockpit or reading the hosts again checks
nothing. With `hosts.auto_check = true` in the [configuration](configuration.md) the cockpit
checks the first 20 hosts it shows whenever it reads the hosts (off by default).

Patina has no ping (ICMP needs special rights). The check opens a TCP connection to the host's
ssh port and closes it again at once; it sends nothing and tries no login. Address and port are
the ones ssh would use: Patina reads `~/.ssh/config` and `/etc/ssh/ssh_config` itself
(`HostName` with `%h`, `Port`, `ProxyJump`, `ProxyCommand`, `Host` patterns with `*`, `?` and
`!`, `Include`; the first value wins, as in ssh). It never runs `ssh -G` by itself, because
`ssh -G` evaluates `Match exec` lines and so runs their commands. The result:

- **reachable** with the time the connection took,
- **unreachable** with the reason (no answer within 3 seconds, refused, unknown name),
- **not checked**: Teleport hosts (reached through the Teleport proxy only) and hosts that ssh
  reaches through `ProxyJump` or `ProxyCommand`, where a direct connection says nothing,
- **not checked · needs ssh -G**: Patina cannot tell for sure where ssh connects, and says
  why. The highlighted host then offers **Resolve with ssh -G**: only this click runs
  `ssh -G` for this one host (never the automatic check).

Patina is unsure, and does not guess, while the address is not settled and it meets a `Match`
block that may set it (or includes more), `CanonicalizeHostname`, `%` tokens other than `%h`
in `HostName`, a port that is not a number, an `Include` it cannot resolve (`%` tokens, `$`
variables, `~user`), or a file it cannot read.

## Limits

- At most 300 hosts are shown at once; search to find the others.
- The check tells whether the port takes a connection, not whether you can log in.
- **Resolve with ssh -G** evaluates your ssh configuration, including `Match exec` lines, as
  ssh does when it connects.

## Security notes

- `~/.ssh/config` is only read.
- Connect validates the host name again and starts ssh or tsh with an argument list, never
  through a shell.
- The check connects only to the host you chose (or, with `hosts.auto_check`, to the first
  hosts shown), only to its ssh port, and closes the connection at once.
- The tags file holds host names and tags only (mode 600, folder 700).
