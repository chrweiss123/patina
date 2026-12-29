# Performance meter

A small meter in the title bar, between search and broadcast, shows how your
own computer is doing. It is off by default: turn it on in **Settings,
Performance meter** (`[meter] enabled`). Switched on, it shows CPU, load
(1 minute), memory, network down/up, VPN, a UTC clock and one with local time. Each value has an
icon and turns from green to copper to red at thresholds you can change
(load counts per CPU core, the battery warns when low).

More values can be switched on and ordered there: CPU per core and frequency,
load 5/15, swap, pressure (PSI cpu/memory/io), network per interface, disk
rate and fill of a mount, temperature, fans, GPU load and temperature (AMD and
Intel from `/sys`, NVIDIA through the driver's `libnvidia-ml.so.1`, loaded
only when a GPU value is on), battery, uptime, clocks in more time zones ([Time zones](time-zones.md)), Patina's own
CPU and memory, and the number of open `ssh`/`tsh` connections started in
Patina. VPN is "on" when an interface matching `cscotun*`, `tun*`, `vpn*`
(NetworkManager VPNs such as openconnect/AnyConnect) or `wg*` (or your own
patterns) is up, or, with "Detect tunnels by type" (on by default), any
WireGuard, tun or tap interface whatever its name (tap devices on a bridge,
the ports of virtual machines, are left out). The meter shows the tunnel's
name, the tooltip and the card list the tunnel interfaces. Under "VPN names"
you can give the tunnels found on this computer a display name ("Firma",
"Privat"): the meter shows it instead of the interface, the tooltip both
(`Firma (wg0) ✓`). The names belong to this computer and are never exported.
When the window is narrow, values are left out from
the end; the tab strip always ends left of the meter and scrolls (mouse wheel)
with faded edges.

Click the meter for a card with the last 5 minutes of each value and the top 5
processes by CPU and memory (process names as `ps` shows them, also those of
other users).

How it measures: one background thread reads `/proc` and `/sys` of this
computer, nothing else (no programs, no network, never a remote host), and only
the values that are shown. It samples every 2 s (0.5 s to 60 s), every 5 s
while no Patina window has the focus, and not at all while all windows are
minimised. On Wayland Patina only learns of minimising through its own
minimise button; minimised by the desktop it keeps the 5 s pace. A source that
answers slowly twice (for example the fill of a mount on a hanging network file
system, which is given up after 1 s) is left out until the meter is switched off
and on again.

Plugins with the right `status.bar` may put up to two short entries beside the
meter ([Plugin API 4](plugins.md#plugin-api-4)). They show also while the meter
is off. "Plugin entries" on this page has a switch per plugin to hide them.
