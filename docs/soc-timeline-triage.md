# Timeline and triage sets

Two tools for incident work: one timeline of what ran in all panes, and triage sets,
read-only command sets that run one after the other after you approved them.

## Timeline

"Timeline of all panes…" in the [command palette](command-palette.md) opens the card.

- It lists the [command blocks](command-blocks.md) of every pane of every window and the
  [evidence logs](evidence-log.md) that run for them, sorted by time. A command that a pane's
  block and its running log both know is listed once (marked "logged"); a command only the
  log still knows is a "Logged command"; notes and host or user changes of a log are rows too.
- Each row shows its time in local time and in UTC, its kind, where it ran (window, tab,
  pane), the command or note, and a failed exit code.
- Filters: text (command, place, host, user), pane, host (‹ › choose, also with the arrow
  keys on the focused control) and kind.
- **Enter** (or a click on a row) goes to the block in its pane, scrolled to its prompt and
  selected. A row that is only in a log points to the "Evidence logs" card.
- **Add to case**: the ticked rows (Space or the box), else the row at the cursor, go into the
  open [case file](case-file.md), a command with its output (from the pane, or from the log).
  Rows the case file has already are marked "in case" and not added again.
- **Export**: the rows the filter shows as Markdown, CSV or JSON into the file you type
  (absolute or `~/…`, ending in `.md`, `.csv` or `.json`). Patina never writes over an existing
  file; the new file is private (mode 600). The redaction switches work as in the evidence
  log's export (host names, users, addresses, secrets, e-mail addresses, your own patterns).
  CSV cells that a spreadsheet would read as a formula start with `'`.

Blocks appear with the shell integration or a recognised `user@host` prompt; older blocks go
with the scrollback. Patina reads the logs only while the card is open; it changes nothing.

## Triage sets

"Run a triage set…" in the palette opens the list of sets:

- built in: **Linux first response** (who, w, last, ps, ss, ip, df, journal, failed units,
  crontab, temporary folders …), **Linux network view** and **Linux persistence check**;
- your own: files in `triage/` next to `config.toml` (`~/.config/patina/triage/*.toml`).

Choosing a set shows its approval: every command, the pane it runs in (‹ › for another pane
of the tab) and its host, a mark for a live host and for sudo, and where the output goes.
Nothing runs before **Run** (Ctrl+Enter). Then:

- the pane's evidence log starts if it does not run yet (where the system policy allows it);
  the log gets a note for the set and for each command;
- the commands go one after the other into that pane only (no broadcast), each when the
  prompt is back; the card shows each command's exit code and output size;
- with an open case file each command goes into it with its output (cut at the set's limit);
- a command that takes longer than the set's timeout gets Ctrl+C and the set ends; **Stop**
  (or Escape) does the same at once.
- if the pane's prompt shows another host than the card did (a dropped connection, say),
  the set stops before the next command.

The pane needs a prompt that [shell integration](command-blocks.md) marks: without one
Patina cannot tell when a command ends, and the set does not start. The prompt must also be
empty: text already typed at it would be completed by the first command, so the set does not
start until you clear the line (Ctrl+U).

### Own sets

```toml
name = "Web host look"
description = "Sockets and disks"
sudo = false          # true: commands may start with "sudo " (shown on the card)
timeout = 60          # seconds per command, 5 to 600
max_output_kib = 256  # output kept per command, 16 to 256
commands = [
  "ss -tlpn",
  "df -h",
]
```

Every command must pass an allow rule, not a list of bad commands:

- Letters, digits, blanks and `- _ . / : , = + ~ @ % * ? [ ]` only: nothing that chains,
  redirects, substitutes, quotes or expands history. No `VAR=value` in front. File patterns
  (`*`, `?`, `[`) only in paths that start with `/` or `~/`.
- The program is one of the known read-only programs, as a bare name or from `/usr/bin`,
  `/bin`, `/usr/sbin`, `/sbin` (never `./ps` or `/tmp/x/cat`): `ls`, `stat`, `find`, `du`,
  `df`, `cat`, `head`, `tail`, `wc`, `grep`, `file`, `strings`, the checksum tools, `ps`,
  `pstree`, `lsof`, `ss`, `netstat`, `ip`, `iptables`, `nft list`, `who`, `w`, `last`,
  `lastlog`, `id`, `uptime`, `uname`, `hostname`, `date`, `free`, `vmstat`, `lsblk`,
  `findmnt`, `lsmod`, `lscpu`, `lspci`, `lsusb`, `systemctl` (listing and showing),
  `journalctl`, `dmesg`, `loginctl`, `timedatectl`, `hostnamectl`, `localectl`,
  `resolvectl status`, `crontab -l`, `getent` (local databases), `getfacl`, `lsattr`,
  `rpm -q`/`-V`, `dpkg -l`/`-L`/`-S`/`-s`/`-V`, `smartctl` (health of a disk) and a few more.
- Every option and operand has a shape the program only reads with: no option that writes a
  file, follows forever (`tail -f`, `journalctl -f`), clears something (`dmesg -c`), runs a
  program (`find -exec`, `rpm -V` without `--noscripts`), loads kernel modules
  (`iptables -t nat`: use `nft list ruleset`), reaches another host (`systemctl -H`) or asks
  the DNS (`hostname -f`, a host name in an `ss` filter, a `@host` in an `lsof -i`); no `--`, no word starting with `@`,
  long options with a value only as `--name=value`. `systemctl`, `journalctl`, `loginctl`,
  `resolvectl` and `dpkg` need `--no-pager` (a pager would wait for a key); `netstat`,
  `lsof` and `iptables -L` need `-n`.
- Files that are opened or read (`cat`, `head`, `grep`, `df` …) only from `/` or `~/`, never
  with `.` or `..`, never under `/dev` (opening `/dev/watchdog` arms the watchdog) or `/net`,
  a file pattern only in the last part (`/etc/cron.d/*`), and not `/proc/kmsg`, `trace_pipe`
  (reading them takes the messages away from the system's logger), `/proc/kcore`, PCI
  configuration space, `/sys/kernel/debug` or the links `/proc/<pid>/root`, `cwd`, `fd`,
  `map_files`, `exe`. A `grep` pattern holds no `*`, `?` or `[` (the shell would expand a
  pattern that looks like a path into more files than the rule has checked).
- Never a file that holds credentials: keys and certificates, `.kdbx` files, token and
  password files, keyrings, and everything below `.gnupg`, `.aws`, `.kube`, `.docker`,
  `.password-store`, browser profiles and Patina's own folders. In `~/.ssh` only
  `authorized_keys`, `known_hosts`, `config` and `*.pub` pass. A pattern that starts with a
  wildcard is not allowed directly in `/`, `/etc`, `/root` or `/home`.
- `sudo` only where the set allows it and without options (what follows passes the same
  rule), and nothing the [live host guard](live-hosts.md) calls dangerous (your list and the
  built-in one).

A set with one command that does not pass is refused as a whole, with a notice that names the
file, the command and the reason. The check runs again right before each command goes. It is
a safety net, not a sandbox: read the commands on the card.

## As a module

The timeline and the triage sets belong to the module `soc` ([Modules](modules.md), [SOC
tools](soc-tools.md)). Switched off, `soc.timeline` and `soc.triage` are gone from the palette and no
card opens. A set that runs when the module goes off is stopped like with Stop: Ctrl+C goes to its pane,
the evidence log notes how many commands ran, and nothing more is sent. Your
sets on disk are not touched.
