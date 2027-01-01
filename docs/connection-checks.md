# Connection checks

Patina can look at the health of a server or network device while you work
on it: on Linux failed systemd units, the load, full file systems, the last
reboot and pending updates; on switches and routers the interfaces, interface
errors, uptime and version. The result is a badge in the pane header
(**Checks OK**, **Checks: 1 warning**, **Checks: 2 bad**); a click on it
opens a card with each item as OK, Warning, Bad or Unknown. Which devices
Patina knows, and how to add your own, is in [Check profiles](check-profiles.md).

## Off unless you opt in

Nothing is checked until you name hosts or host lists. Settings → **Connections →
Connection checks**:

- **Check these hosts**: host name patterns separated by commas
  (`web-*, db01.example.com`), or labels of the [host inventory](hosts.md#the-host-inventory):
  `tag:prod` and `group:berlin` take the hosts with that tag or in that group. Only the host
  Patina connected the pane to counts, never a host its prompt shows.
- **Check these host lists and groups**: names of your
  [host lists](hosts.md) (the groups of the inventory) or tab groups, separated by commas. Their hosts, and the
  panes in the tabs of such a group, are checked.
- **Check every**: 1 to 60 minutes (default 5). **Run now** in the card
  checks at once.
- One switch per Linux check (failed units, load, file systems, last
  reboot, pending updates). A switch goes by the check's key, so it applies
  to every Linux profile (`linux`, `linux-debian`, `linux-rhel` and your own
  `linux-…` ones).

The keys in the configuration file are in `[checks]` (see
[Configuration file](configuration.md)).

## Only over the shared connection

A check never logs in on its own and never asks for a password. It runs
only in a pane that uses Patina's [shared ssh connection](ssh-sharing.md):

1. `ssh -G` (which only reads your ssh configuration) names the socket of
   Patina's connection to the host. Only a socket in Patina's own folder is
   used; from then on every call names that socket literally.
2. `ssh -O check` asks whether the connection on that socket is open; it never
   connects. Without it nothing runs and the badge says
   **Checks: needs a shared connection** (sharing is off, the host is
   excepted, or your own ssh configuration sets up `ControlMaster`, which
   Patina leaves alone).
3. Each command is a second session of that connection:
   `ssh -T -n -o BatchMode=yes -o ControlMaster=no -o ControlPath=<socket> …
   -- host command`. Should the shared connection end in between, or refuse
   another session, ssh would try to connect by itself; for checks that cannot
   reach the host: every way to log in is switched off (no key, password,
   keyboard-interactive, GSSAPI or host-based login), `ProxyCommand` and
   `ProxyJump` are off and the address is replaced by `127.0.0.1` port 1. Such
   a session counts as no answer. Forwardings, agent and X11 forwarding,
   `LocalCommand` and `RemoteCommand` of your ssh configuration are switched
   off for checks too, and with OpenSSH 8.7 or newer `SessionType`,
   `ForkAfterAuthentication` and `StdinNull`.

`Match exec` lines of your ssh configuration run for `ssh -G` and the checks
as for any ssh call. RemoteCommand needs OpenSSH 7.6 or newer.

Host and user go to ssh as separate arguments, validated as for every host
pane; no shell runs on this computer.

## Which device it is

Patina runs the probe commands of the [profiles](check-profiles.md#how-a-device-is-recognised)
one by one and stops as soon as one profile is certain. Probes of a device's
command line (`show`, `display`) come last, so a Linux server gets
`cat /etc/version`, the VyOS probe and `cat /etc/os-release` (and shell
probes of your own profiles), never `show` or `display`. When a probe is refused or gets no answer, Patina stops there:
the badge says **Checks: unknown** and nothing else runs.

## Read-only, always

- The commands come from check profiles only. Right before it runs, each
  command must pass three gates; a command one of them refuses is never sent
  and the card says so:
  1. Patina's own floor: one line of plain ASCII without any shell syntax
     (no `;`, `|`, `&`, `$`, `<`, `>`, quotes, backticks, brackets, globs or
     `#`), no word that changes something (`set`, `delete`, `reload`, `kill`
     …), a command the profiles may use, and per command only arguments that
     read (`cat` only of the listed status files).
  2. The [command rule of the profiles](check-profiles.md#allowed-commands):
     read-only commands with their allowed arguments, the same rule a
     profile file is checked with when it is loaded.
  3. The [live host](live-hosts.md) protection: a command the built-in list
     or your own "Commands that need confirmation on live hosts" names is
     never run.
- Nothing is installed, written or configured on the server, and no
  configuration mode is entered. Pending updates are read from the package
  cache only: `apt list --upgradable` reads it, `dnf -C` uses it without a
  refresh. A check never refreshes the cache.
- Each command has 10 seconds, a whole run 60 seconds; output beyond 1 MiB
  counts as no answer; so does an output that holds the prompt of a pager
  (`--More--`, `(END)`, "Press any key"), which is only the first page: its check
  shows **Unknown**, never OK, and a device that waits for the key runs into the time limit. A pane runs one check at a time, at most four run in
  all, and closing the pane ends a running check.
- A check that was not run or got no answer shows as **Unknown** with the
  reason, never as OK. Network devices often send no exit code, so ssh ends
  with 255: for probes and `show`/`display` commands the output then counts
  only while the shared connection is still there afterwards, and an empty
  one never. For a command of a shell, 255 is always no answer.

Output from the server is untrusted: control and invisible characters are
removed and every text in the card is one line of limited length. In
[presentation mode](presentation-mode.md) the card is masked like every
other text.

## System state when connecting

Besides the badge, Patina can read the state of a Linux host once when a pane connects
and show it on the host card of the [cockpit](host-cockpit.md): a compact line such as
`2 services failed · /var 94 %`, a small check mark when everything is fine, details behind the
arrow and **Check again**. Settings → Connections → Connection checks → **System state when
connecting**:

- **Read the system state of Linux hosts**: **Off** (the default), **For host patterns**
  (host name patterns or `tag:`/`group:` labels, as **Check these hosts**) or **For all
  systems**.
- **What to look at**: failed services, full file systems, system load, uptime, reboot needed;
  each one on or off.
- **Flag file systems above**: 50 to 99 percent used (default 90).

What is flagged: services that `systemctl --failed` lists; file systems above the threshold
(tmpfs, devtmpfs, overlay, squashfs, efivarfs, loop devices and the mounts under `/run`, `/dev`,
`/sys`, `/proc`, `/snap` and the container stores are left out); a 15-minute load above 1 per
core; a needed reboot (`/var/run/reboot-required` on Debian and Ubuntu, `needs-restarting -r` on
RPM systems; elsewhere it says "not available"). Uptime is only shown. A check whose tool is
missing (no systemd, no `needs-restarting`) says so quietly and never counts as a problem. Other errors (no answer, a login that needs a password,
a timeout) show as a muted note, never as an alarm.

How it runs:

- **By itself** only for a pane that uses Patina's [shared ssh connection](ssh-sharing.md), once per
  connection, about 15 seconds after the pane started at the latest, as a second session of that
  connection: nothing shows in the pane.
- **Off** shows nothing on the host card. For a host the setting names, the card offers
  **Check state** until it has a result.
- **Without a shared connection** nothing runs by itself. The host card offers **Check state**;
  the click runs it over the shared connection if one is open, else over one connection of its own
  that never asks anything (key or agent login only, the host key must be known, no forwarding).
- One command per run, 10 seconds at most, no retry. The result is kept per host (name, user and
  port, not the address alone) for 5 minutes and is not asked for again meanwhile; two runs for
  one host never overlap.
- It runs only on Linux: the command reads the kernel name first and stops on anything else (the
  card says "not a Linux host"). A switch or router has no `sh`; its command line answers the
  unknown command with an error and nothing else happens. Name only the hosts you mean in
  **For host patterns**.
- The system policy can switch it off: `deny = ["ssh.state"]` (see [System policy](policy.md)).
  The module switch stops it too.

What runs on the host is this one constant command, the same bytes for every host (no host name,
user or setting is ever part of it). It changes nothing; it writes only to `/dev/null`:

```sh
sh -c 'u=$(uname -s); echo "@patina 1"; echo "os $u"; [ "$u" = Linux ] || exit 0;
echo "cores $(nproc || grep -c ^processor /proc/cpuinfo)"; echo "load $(cat /proc/loadavg)";
echo "up $(cat /proc/uptime)";
if [ -d /run/systemd/system ] && command -v systemctl; then echo "S yes";
  systemctl --failed --no-legend --plain --no-pager | head -n 50 | sed "s/^/U /"; else echo "S na"; fi;
(df -P -k -l || df -P -k) | head -n 200 | sed "s/^/F /";
if [ -e /var/run/reboot-required ]; then echo "R yes";
elif command -v needs-restarting; then needs-restarting -r; echo "R rc$?";
elif [ -e /etc/debian_version ]; then echo "R no"; else echo "R na"; fi'
```

(Shown with line breaks and without the error redirections; the real command is one line.) The
answer is read strictly: at most 64 KiB and 400 lines, only the known line kinds, names cut, and
nothing of it runs or is sent anywhere. In [presentation mode](presentation-mode.md) the host
card masks host names like every other text.

## Devices without a profile

When no profile knows the device, or not its software version, the card
shows ⓘ with the reason and **Suggest support …**. That shows a prefilled
GitHub issue (vendor, version, reason; no host name, address, serial number,
user or output) for you to read. Only your click on **Open issue in
browser** opens it in the browser; Patina sends nothing itself.

## Own profiles

Profiles are data files. Your own go into the folder `check-profiles` beside
the configuration file (`~/.config/patina/check-profiles/`); see
[Check profiles](check-profiles.md). Patina reads them once, before the first
check runs; restart Patina after a change. Problems with a file show as a
notice.

## Switching it off

Connection checks are a module (Settings → Plugins & modules → Modules, "Connection checks"). Switched off, the timer
stops, a check under way ends, the badges and cards in the pane headers go and nothing is run over
ssh; the settings and your own check profiles stay for when you switch it on again. See
[Modules](modules.md).
