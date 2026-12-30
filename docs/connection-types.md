# Connection types: mosh, telnet, serial

Besides ssh (and `tsh ssh` for Teleport), a host can be reached with **mosh**, with
**telnet** or over a **serial console**. Patina starts mosh and telnet as programs, the same
way it starts ssh: as an argument vector, never through a shell. A serial console needs no
program at all; see [Serial consoles](serial-console.md).

## Choosing the type

**In the host picker** (Ctrl+Shift+H), type the type in front of the host:

| Typed | Starts |
|---|---|
| `mosh://web01`, `mosh://root@web01` | `mosh -- [root@]web01` |
| `telnet://sw01`, `telnet://admin@sw01:2001` | `telnet [-l admin] -- sw01 23` (or port 2001) |
| `telnet://[fe80::1]:2323` | an IPv6 address with a port needs the brackets |
| `ssh://web01` | the usual ssh connection |
| `ssh://root@web01:2222`, `ssh://[::1]:2222` | `ssh -p 2222 [-l root] -- web01`; a port is 1 to 65535 (22 is the default) |

Your serial consoles appear in the picker as hosts of their own (source "Serial").

**For hosts of your host lists**, set the type once in **Settings → Hosts & Broadcast →
Connection types**, one host per line:

```text
sw01 telnet 2001
edge-02 mosh
console-a serial usb0
web01 ssh
```

The line names the host, then `ssh` (the default), `tsh`, `mosh`, `telnet` with an optional
port (23 without one), or `serial` with the name of a serial console (without a name, the
console named like the host). It applies to that host in every host list; the picker and the
[host cockpit](host-cockpit.md) show the type beside the host.

## mosh

mosh is offered only when the `mosh` program is installed on this computer (Patina looks it
up in `PATH`). Without it, a typed `mosh://` host is not offered and the picker says why;
opening a host of type mosh says the same. `mosh-server` must be installed on the host: mosh
checks that itself and reports it in the pane. Patina never installs anything, here or on the
host.

mosh logs in with ssh (so `~/.ssh/config` applies), then talks UDP. The host cockpit does not
check mosh hosts (there is no TCP port to try).

## telnet

**Telnet is unencrypted.** Everything, passwords included, crosses the network in the clear
and can be read and changed on the way. Use it only for devices that offer nothing better
(old switches, terminal servers, lab equipment), ideally on a separate network.

Patina makes that visible:

- A telnet pane never connects by itself. It opens disconnected, its bar says
  "… – Telnet, unencrypted", and only **Connect** (or Enter) starts it. That holds for every
  new pane and for every telnet pane that comes back after a restart.
- The pane's header row shows **Telnet – unencrypted** while the pane exists.
- The host cockpit shows "telnet, unencrypted" beside the host and checks its telnet port.

Telnet uses the system's `telnet` program (inetutils or netkit). Without it, Patina says how
to install it.

## Files and compatibility

The types are kept in `hosts.toml` as `[[connection]]` tables (see [Files and
formats](formats.md)). Saved sessions and layouts keep the type of each pane; the host history
does not take mosh, telnet and serial connections. An older Patina ignores the tables (and
backs the file up before it rewrites it) and does not reconnect such panes.

## Limits

- No mosh options (prediction, ports) and no telnet options beyond user and port: use a
  snippet or a profile for anything special.
- File browser, tunnels, shared connections and tmux work over ssh only.
