# Live hosts

A host is live when its name matches the live host pattern (Settings → Connections → Hosts &
Broadcast, or `live_pattern` under `[broadcast]` in the
[configuration file](configuration.md)): comma-separated entries,
case is ignored. An entry with `*` or `?` must match the whole name
(`prod-*`); an entry without them matches anywhere in the name, dashes
included: `-live-` matches `dns-live-01`, but not `dns-live01` or
`live-dns-01`.

A host that carries the tag `live` in the [host inventory](hosts.md#the-host-inventory)
is live too (give it the tag in Settings → Connections → Hosts & Broadcast → Hosts, or in the host cockpit).
It counts everywhere the pattern does: the pane marks, the confirmation and the broadcast
filters.

Live panes are marked permanently: a red "LIVE" pill in the header row above
the terminal, and a red dot in front of the tab title. When
`live_pattern` changes, every open host pane is checked again.

Before a command from `confirm_commands` runs on a live host, Patina asks:
"Run “rm -rf /tmp/x” on 2 live hosts?", with up to five host names. This
also applies with broadcast off (a single live pane), and when a broadcast
mixes live and other panes (one question for all). A pane counts as live
when Patina shows it as live: opened as a live host, or its host, the
ssh/tsh started in its shell or the host its prompt shows matches the
pattern (the red label, the LIVE mark, the red count of the input line).
Other panes never ask. Rules are compared word by word after stripping these
command runners with their options: `sudo`, `doas`, `env`, `nohup`, `nice`,
`time`, `command`, `exec`, `builtin`, `timeout`, `chrt`, `taskset`, `flock`,
`ionice`, `stdbuf`, `pkexec`, `setsid`, `unbuffer`, `busybox` and `xargs`.
Options may come in any order or bundled (`rm -rf` also catches `rm -fr`,
`rm -r -f`, `rm --recursive --force`), and every command of a line joined with
`;`, `&&`, `|` and so on is checked. So are the scripts of `sh -c`, `su -c`,
`flock … -c`, `eval` and `watch`, the commands after `find`'s `-exec`,
`-execdir`, `-ok` and `-okdir`, and `$(…)` or backquotes, also inside double
quotes.

- Cancel is the default: Enter, Esc or a click beside the dialog cancel. Only
  the "Run" button or Ctrl+Enter sends the command.
- Typing: the Enter key is held back. Cancel drops just that key, so the
  command stays unsent on the shell's line (edit it, or clear it with Ctrl+C).
- Input line: Cancel keeps the text in the input line.
- [Input editor](input-editor.md): the text is checked before it is sent, and
  a red pill says so while you type. Cancel keeps the text in the field.
- Paste: a paste with a line break whose lines contain a dangerous command
  asks too. Into several panes, the same dialog also says "Paste 3 lines into
  4 panes?"; there is only one question. Text after the last line break is
  checked when you press Enter.

The input line of a broadcast is checked reliably. For typing directly into a
pane, Patina keeps its own copy of the line per pane, fed with exactly what is
sent to that pane. This is a best effort: it only sees the keys, not the
shell. After cursor movement, history (Up/Down, Ctrl+R), Tab completion or
editing in the middle of the line it no longer knows the exact line and only
checks the part it knows (the dialog then says so). It also cannot tell
whether a shell prompt is waiting at all; while a full-screen program (vim,
less) is shown, nothing is checked. This is a safety net against slips, not a
protection.
