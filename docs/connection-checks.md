# Connection checks

Patina can look at the health of a server while you work on it: failed
systemd units, the load, full file systems, the last reboot and pending
updates. The result is a badge in the pane header (**Checks OK**,
**Checks: 1 warning**, **Checks: 2 bad**); a click on it opens a card with
each item as OK, Warning, Bad or Unknown.

## Off unless you opt in

Nothing is checked until you name hosts or host lists. Settings →
**Hosts & Broadcast**, "Connection checks":

- **Check these hosts**: host name patterns separated by commas
  (`web-*, db01.example.com`). Only the host Patina connected the pane to
  counts, never a host its prompt shows.
- **Check these host lists and groups**: names of your
  [host lists](hosts.md) or groups, separated by commas. Their hosts, and the
  panes in the tabs of such a group, are checked.
- **Check every**: 1 to 60 minutes (default 5). **Run now** in the card
  checks at once.
- One switch per check (failed units, load, file systems, last reboot,
  pending updates).

The keys in the configuration file are in `[checks]` (see
[Configuration file](configuration.md)).

## Only over the shared connection

A check never logs in on its own and never asks for a password. It runs
only in a pane that uses Patina's [shared ssh connection](ssh-sharing.md):

1. `ssh -O check` asks whether Patina's connection to the host is open. Without
   it nothing runs and the badge says **Checks: needs a shared connection**
   (sharing is off, the host is excepted, or your own ssh configuration sets
   up `ControlMaster`, which Patina leaves alone).
2. Each command is a second session of that connection:
   `ssh -T -n -o BatchMode=yes -o ControlMaster=no -o ControlPath=… -- host
   command`. Every way to log in is switched off for it (no key, password,
   keyboard-interactive, GSSAPI or host-based login), so should the shared
   connection end in between, ssh cannot log in by itself. Forwardings, agent
   and X11 forwarding, `LocalCommand` and `RemoteCommand` of your ssh
   configuration are switched off for checks too.

Host and user go to ssh as separate arguments, validated as for every host
pane; no shell runs on this computer.

## Read-only, always

- The commands come from check profiles only. Right before it runs, each
  command must pass the profile's read-only rules and the
  [live host](live-hosts.md) protection: a command the built-in list or your
  own "Commands that need confirmation on live hosts" names is never run
  (the card says so).
- Whatever a profile allows (also one of your own), Patina itself refuses a
  command that chains, substitutes or redirects (`;`, `&`, `>`, `<`, `` ` ``,
  `$(…)`), starts a shell, enters a configuration mode (`configure`, `edit`,
  `set`, `commit`, `write`, `copy` …) or asks a package or service manager for
  a change (`install`, `upgrade`, `update`, `remove`, `stop` …).
- Nothing is installed, written or configured on the server, and no
  configuration mode is entered. Pending updates are read from the package
  cache only: `apt list --upgradable` reads it, `dnf -C` uses it without a
  refresh. A check never refreshes the cache.
- Each command has 10 seconds, a whole run 60 seconds; output beyond 64 KiB
  counts as no answer. A pane runs one check at a time, and closing the pane
  ends a running check.

Output from the server is untrusted: control and invisible characters are
removed and every text in the card is one line of limited length. In
[presentation mode](presentation-mode.md) the card is masked like every
other text.

## Devices without a profile

When no profile knows the device, the card shows ⓘ with the reason and
**Suggest support …**. That shows a prefilled GitHub issue (vendor, version,
reason; no host name, address or user) for you to read. Only your click on
**Open issue in browser** opens it in the browser; Patina sends nothing
itself.

## Own profiles

Profiles are data files. Your own go into the folder `check-profiles` beside
the configuration file (`~/.config/patina/check-profiles/`).
