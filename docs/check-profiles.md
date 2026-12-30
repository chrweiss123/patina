# Check profiles

The [connection checks](connection-checks.md) recognise a device and read the output of a
few read-only commands. How they do that for one kind of device is a check profile: a small
text file. Patina has profiles built in, and you can add your own or replace a built-in one.

## Built-in profiles

| Id | Devices | Versions | Checks |
| --- | --- | --- | --- |
| `linux-debian` | Debian, Ubuntu and derivatives | any | failed units, load per CPU, file systems, last reboot, pending updates (`apt list --upgradable`) |
| `linux-rhel` | RHEL, Fedora, CentOS, Rocky, AlmaLinux | any | the same, pending updates with `dnf -C` |
| `linux` | any other Linux | any | the same without pending updates |
| `junos` | Juniper Junos | 15.1 to 25.x | interfaces, interface errors, uptime, version |
| `cisco-ios` | Cisco IOS and IOS XE | 12.2 to 17.x | the same |
| `cisco-nxos` | Cisco NX-OS | 6.0 to 10.x | the same |
| `aruba-cx` | Aruba AOS-CX | 10.x | the same |
| `aruba-aoss` | Aruba AOS-S (ProCurve) | 16.x | the same |
| `hpe-comware` | HPE Comware 7 | 7.x | the same |
| `vyos` | VyOS | 1.3 to 1.5 | the same (errors and uptime from `/proc`) |
| `unifi-gateway` | UniFi Security Gateway (EdgeOS) | 4.4.x | the same |
| `unifi-switch` | UniFi switches | 4.0 to 7.x | load, interface errors, uptime, version (the ports' link state is not readable from the switch's shell) |

Interfaces: a port that is enabled but has no link is bad. Interface errors are counted
since the last boot or clear: 100 is a warning, 10000 bad. Newer UniFi gateways (UDM, UXG,
UCG) run a Debian and get the Debian profile.

Pending updates never refresh a package cache: they show what the host already knows.

## How a device is recognised

Each profile names a probe command (such as `show version`) and a pattern for its output.
Patina runs the probe commands one by one in the order of the profiles and takes the first
profile whose pattern matches; it stops as soon as that is certain, so a Linux host never
gets the `show` and `display` probes. A probe that is refused or gets no answer ends the
detection (the badge says unknown). A check whose command was a probe uses the probe's
output. The version is read from the output and compared with the versions the profile
supports. A device no profile recognises, or a version outside the range, shows
an ⓘ with the reason and a prepared GitHub issue "Support for `<vendor>` `<version>`". You see
the issue before anything is sent; it holds no host names, addresses, serial numbers or
command output.

## Your own profiles

Put files ending in `.toml` into the folder `check-profiles` next to the config file:

```
~/.config/patina/check-profiles/      ($XDG_CONFIG_HOME/patina/check-profiles/)
```

A file whose `id` is that of a built-in profile replaces it. Other profiles are tried before
the built-in ones, in the order of their file names; profiles whose probe is a `show` or
`display` command come after all others (after the Linux ones). At most 32 files of 64 KiB
each are read, once, before the first check runs (restart Patina after a change). A file with a
mistake is not used, or the check with the mistake is left out; the warning names the file
and line.

The checks of a profile whose id is `linux` or starts with `linux-` get a switch in the
settings. A switch goes by the check's `key`: switched off, it is off in every profile with
that key.

## The format

One profile per file. The keys of the profile come first, then one `[[check]]` per check.
Write patterns in single quotes: `'\d+'` keeps the backslash.

```toml
id = "acme-os"                      # lower-case letters, digits, - and _
vendor = "Acme OS"
probe = "show version"
detect = '^Acme OS Software'        # a line of the probe output must match
version = '^Acme OS Software, Version (?P<version>[0-9][0-9.]*)'
min_version = "3.0"                 # optional
max_version = "4"                   # optional: every 4.x
# versions = ["3.2", "4.1"]         # optional: only these (prefixes)

[[check]]
key = "interfaces"
label = "Interfaces"
command = "show interfaces brief"
rule = "count"
pattern = '^(?P<name>port[0-9]+)\s+enabled\s+down'
expect = '^Port\s+State\s+Link'     # without this header the output is not understood
bad = 1

[[check]]
key = "errors"
label = "Interface errors"
command = "show interfaces counters"
rule = "each"
block = '^Interface (?P<name>\S+)'
pattern = '(?P<value>[0-9]+) input errors, (?P<value2>[0-9]+) output errors'
detail = "{name}: {value} errors"
warn = 100
bad = 10000

[[check]]
key = "cpu"
label = "CPU"
command = "show system cpu"
rule = "value"
pattern = '^CPU utilization: (?P<value>[0-9.]+)%'
detail = "{value} %"
warn = 80
bad = 95

[[check]]
key = "uptime"
label = "Uptime"
command = "show version"
rule = "info"
pattern = 'uptime is (?P<value>.+)$'
warn_match = '^[0-9]+ (hours?|minutes?)'
```

Patterns are regular expressions (the syntax of Rust's `regex`, no look-around) and match
one line at a time. Only the first 1 MiB and 20000 lines of an output are read.

The rules:

- `count`: counts the lines that match `pattern` and lists them (group `name`, or the
  match). The count is compared with `warn` and `bad`; without them one is bad.
- `value`: the group `value` of the first line that matches. `per` divides it by the number
  of lines that match another pattern (load per CPU), `scale` by a number.
- `each`: a value per name: group `name` of the line, or of the last line that matched
  `block`. Every match in a line counts, and values of the same name are added.
- `info`: shows the group `value` (or the first group, or the match) of the first line that
  matches. `warn_match` and `bad_match` grade that text.

Other keys of a check:

- `warn`, `bad`: thresholds; a value at or above them is a warning or bad. With
  `lower = true` at or below (for values where less is worse).
- `value2` … `value9`: more groups whose numbers are added to `value`.
- `detail`: the text shown, with `{value}` and `{name}`.
- `expect`: a pattern that some line must match, or the output is not understood (shown as
  unknown). Use it for network devices: an error message must not look like "nothing found".
- `exit`: the exit codes that mean success, such as `"0, 100"` (default 0). Network devices
  often send none; then only `expect` helps, and a `count` check without `expect` shows as
  unknown there.

A command that times out, fails, says nothing or is not understood shows as unknown. When
only part of the output was read (more than 1 MiB, 20000 lines or 4096 names), a `count` or
`each` check that found nothing wrong shows as unknown too.

## Allowed commands

A check never changes anything on the device. Its command must be one line of letters,
digits, spaces and `- _ . / : , = +` (no `;`, `|`, `&`, `$`, `<`, `>`, quotes, backticks
or line breaks), and it must start with one of:

- `show …` or `display …` (network devices), or
  `/opt/vyatta/bin/vyatta-op-cmd-wrapper show …` (VyOS and EdgeOS outside their shell),
  followed only by these words: `address-table alarms arp associations bgp brief cdp chassis
  clock counters cpu cpu-usage description detail environment errors etherchannel extensive
  fan hardware interface interfaces inventory ip ipv6 lacp link-aggregation lldp mac memory
  module neighbor neighbors ntp ospf port-channel power processes redundancy
  resource-utilization route spanning-tree stack statistics status summary system
  temperature terse transceiver trunk uptime version vlan`, and an interface name right after
  `interface` or `interfaces` (`ge-0/0/1`, `Eth1/1`, `1/1/1`). Written out in full:
  abbreviations are refused. Nothing that shows the configuration is allowed.
- `cat` of status files: `/proc/loadavg`, `/proc/uptime`, `/proc/meminfo`, `/proc/cpuinfo`,
  `/proc/stat`, `/proc/version`, `/proc/net/dev`, `/proc/mounts`, `/proc/swaps`,
  `/proc/diskstats`, `/proc/pressure/*`, `/etc/os-release`, `/usr/lib/os-release`,
  `/etc/debian_version`, `/etc/redhat-release`, `/etc/version`, `/etc/board.info`
- `systemctl` listing units (`--failed`, `list-units`, `is-system-running`), `df` with
  output options, `uptime`, `uname`, `who -b`, `nproc`, `free`, `ip … link|addr|route|neigh
  show` (an interface name, address or prefix after `show`: letters, digits and `. - _ : /`)
- package lists from the local cache: `apt list --upgradable`, `dnf -C …` or `yum -C …`
  (`check-update`, `list`, `updateinfo`), `pacman -Qu`

Words that change or act on a device are refused anywhere in a command: `configure`,
`conf`, `edit`, `set`, `delete`, `commit`, `write`, `copy`, `request`, `reload`, `reboot`,
`clear`, `reset`, `debug`, `install`, `upgrade`, `update`, `shell`, `start`, `ping` and
more. The checks test every command again right before they run it, together with
Patina's own floor against shell syntax and the live host protection (see
[Connection checks](connection-checks.md#read-only-always)).
