# SSH tunnels

Patina keeps a list of SSH port forwards ("tunnels") and starts each one only
when you click Start. Nothing starts by itself: not at launch, not after a
network change, not from a rule, a plugin, a session or a layout.

## Kinds

- **Local (-L)**: a port on this computer leads to a target seen from the SSH
  host (for example `127.0.0.1:5432` → `db.internal:5432`).
- **SOCKS (-D)**: a SOCKS proxy on this computer; it has no target.
- **Remote (-R)**: a port on the SSH host leads to a target seen from this
  computer. The settings page always shows a warning for it: a remote tunnel
  opens a way from that host into this computer. Use it only with hosts you
  trust.

## Setting up a tunnel

Settings → **Connections → Tunnels**, "Add tunnel". Each tunnel has:

- **Name**: shown in the list, on the console and in the command palette.
- **Kind of tunnel**: Local, SOCKS or Remote.
- **SSH host**: an alias of your `~/.ssh/config`, a host name or an IP
  address. **Choose from your hosts** fills it from your host lists.
- **User**, **SSH port** and **Jump hosts** (optional). Jump hosts are
  `[user@]host[:port]`, in order, separated by commas, at most 4.
- **Listen address** (default `127.0.0.1`) and **Listen port**. For local and
  SOCKS tunnels the address is on this computer, for remote tunnels on the
  SSH host.
- **Target host** and **Target port** (local and remote only).

A line under the form says what the tunnel does. A problem (a missing host, a
port that is not 1 to 65535, a name used twice, a listen address that is not
an IP address, …) is shown next to the field, and such a tunnel cannot start.
Notes, not problems:

- A listen address other than `127.0.0.1` or `::1`: other computers can then
  use the tunnel.
- A listen port below 1024: it needs administrator rights (on the SSH host
  for remote tunnels), so ssh will probably not be able to listen.

You can change a running tunnel; the changes apply when you start it again.

ssh reads your `~/.ssh/config` as usual (aliases, HostName, User, Port,
IdentityFile, ProxyJump); user, SSH port and jump hosts set here win over it.
Patina adds its own options so that a tunnel is its own connection and a
failure is noticed: `-N`, `ExitOnForwardFailure=yes`, `ServerAliveInterval=15`,
`ServerAliveCountMax=3`, `ConnectTimeout=20`, `ControlMaster=no`,
`ControlPath=none`, `LogLevel=VERBOSE`. ssh is started directly (never through
a shell), every value is checked first, and the host comes last, after `--`.

## Starting and stopping

- **Title bar**: the pill "Tunnels {n}" shows how many tunnels are active.
  Red when one failed or may be broken, green when one is active, copper while
  one starts or stops. A click opens the list. The pill appears only when you
  have tunnels.
- **The list** shows every tunnel with its state (Stopped, Starting…, Active,
  Stopping…, Failed), what it does and, when it failed, why. Buttons:
  **Start**, **Stop**, **Console**, and for a failed tunnel **Reconnect** and
  **Dismiss**. **Settings…** opens Settings → Connections → Tunnels. A tunnel that still runs
  but was removed from the settings is listed with Stop only.
- **Command palette**: "SSH tunnels…" opens the list; "Start tunnel “…”",
  "Stop tunnel “…”" and "Reconnect tunnel “…”" act directly.
- **Context menu** of a pane: "SSH tunnels…" opens the list. For a pane
  connected to a host it shows only the tunnels via that host ("Show all"
  shows the rest).

There are no shortcuts for tunnels.

## The console

Starting a tunnel opens a small console pane below the focused pane: ssh asks
there for passwords, one-time codes or a new host key. Once the tunnel is
active, the console hides itself and the focus goes back to where it was.
**Console** in the list shows it again; **Hide** in its bar hides it (the
tunnel keeps running). Closing the tab or window that shows a console only
hides it.

Console panes never join a broadcast, plugins cannot type into them, rules
ignore them, and they are not part of sessions, layouts or the reopen history.

## Status and reasons

A local or SOCKS tunnel is **Active** when its port listens on this computer
(read from `/proc/net`; no connection is opened). A remote tunnel is Active
when ssh has logged in and still runs two seconds later; the remote side is
not checked.

When a tunnel fails, the list and a short notice say why: the port is already
in use, the login was refused, the host key could not be verified, the host
name could not be resolved, the host cannot be reached, the SSH host refused
the remote port, the connection was lost, or the exit code of ssh. An open
console stays with **Reconnect (R)** and **Close (Enter)**.

## Quitting

Quitting Patina stops all tunnels. While one runs, Patina asks first ("An SSH
tunnel is active. Quit Patina and stop it?"). When the close question already
asks about protected tabs or running programs, it adds "Patina ends: the SSH
tunnels that run stop too".

## Connection loss and Reconnect

- A tunnel whose connection drops is **Failed** ("The connection was lost.")
  with **Reconnect** in the list; the title bar pill turns red.
- An ssh pane that ends shows the bar "Connection ended" with
  **Reconnect (R)**.
- When the network goes away (no default route any more) or a VPN goes down
  while tunnels or ssh panes run, Patina says so once. Running tunnels get
  **Reconnect** in the list, running ssh panes a bar with **Reconnect** and
  **Dismiss**.

Patina never restarts a tunnel or a connection by itself; reconnecting always
needs your click. The network check reads `/proc/net/route`,
`/proc/net/ipv6_route` and the VPN interfaces the performance meter knows
(also with the meter off). It opens no connection and runs only while tunnels
or ssh panes run.

## The file `tunnels.toml`

The tunnels are saved in `$XDG_CONFIG_HOME/patina/tunnels.toml`
(`~/.config/patina/`; mode 600, written atomically, never through a link). It
is plain text: do not store secrets there. Passwords, keys and host keys stay
with ssh; Patina never sees or stores them. You can edit the file by hand;
Patina reads it again after a change.

```toml
version = 1                    # the file format, see Files and formats

[[tunnel]]
name = "Postgres prod"
kind = "local"                 # local | socks | remote
host = "db-bastion"            # ~/.ssh/config alias, host name or IP address
user = "deploy"                # optional
ssh_port = 2222                # optional
jump = ["jump1.example.org", "admin@jump2.example.org:2222"]   # optional, in order
bind = "127.0.0.1"             # listen address (default 127.0.0.1)
listen = 5432                  # listen port
target = "db.internal"         # local and remote only
target_port = 5432
```

At most 64 tunnels are read. A tunnel with a problem or an unknown key is
kept as it is, but cannot start. A value that cannot be used (a port out of
range, a wrong kind, a key given twice) is replaced when you type that field
or choose the kind on the settings page; an unknown key stays until you
remove it from the file.

## System policy

An administrator can limit tunnels in `/etc/patina/policy.toml` (see
[System policy](policy.md)):

```toml
[tunnels]
enabled = true                                # false: no SSH tunnels at all
allowed_kinds = ["local", "socks", "remote"]  # the kinds that may start
loopback_only = false                         # true: listen addresses 127.0.0.1 or ::1 only
```

Without tunnels allowed, the title bar pill, the palette entries and the menu
entry are gone and the settings page is read-only. A tunnel whose kind or
listen address is not allowed cannot start, and the list says why. The policy
never changes `tunnels.toml`.

`loopback_only` decides only the listen address Patina asks for. For a remote
tunnel the SSH server decides in the end: with `GatewayPorts yes` in its
`sshd_config` it listens on all its addresses, whatever address you choose.
To rule out listeners on SSH hosts, leave `"remote"` out of `allowed_kinds`.

## Export and import

Tunnels are an area of their own ("SSH tunnels") in Settings → General →
Export & Import (see [Export and import](export-import.md)). Tunnels via a host that
only lists marked "Only on this device" hold are left out.

## Switching it off

Tunnels and the VPN of a pane are the module `tunnels` (Settings → Plugins & modules → Modules, see
[Modules](modules.md)). Switched off, the "SSH tunnels…" entries, the tunnel pill, the palette
entries and the pages Tunnels and VPN are gone, and every running tunnel is asked to stop like
its "Stop" button does. Nothing starts while it is off. `tunnels.toml` stays.
