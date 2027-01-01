# Groups and broadcast

A host group opens one pane per host, each running its own program (such as
`ssh`) directly, without a shell. The panes form an even grid; larger groups
are spread over several tabs (12 panes per tab by default), titled like
"DNS live (1/2)". Each pane is named after its host.

Broadcast sends what you type in one pane to several panes at once.
Ctrl+Shift+B or the broadcast button in the title bar (while on, it shows how
many panes receive your input) opens the broadcast menu; Up / Down move,
Enter chooses, Esc closes it:

- Without a broadcast it offers "To all panes in this tab" and, in a group
  tab, "To all panes of the group" (every pane of all its tabs), "Choose
  panes…" and "Click panes in the window…" (see
  [Choosing panes for a broadcast](#choosing-panes-for-a-broadcast)).
  Enter right away starts the group's broadcast in a group tab and the tab's
  otherwise. Below come your saved selections and the recent commands of the
  input line (see
  [Saved selections and the broadcast history](#saved-selections-and-the-broadcast-history)).
- While a broadcast is on, it shows "Broadcast to 3 of 4 panes", one check
  box per pane (Space or Enter leaves a pane out or takes it back in; the menu
  stays open), "Add more panes…", "Click panes…", "Save selection…", "Copy
  host names" (see [Copy host names](#copy-host-names)), "Show last result"
  (see [Comparing the outputs](#comparing-the-outputs)), the recent commands
  and "Stop broadcast", where Enter lands.
- Several broadcasts can run side by side, for example one per tab; a pane
  takes part in one at most. A pane split off a participating pane joins its
  broadcast.
- Participating panes have a copper border with a soft glow and a "Broadcast"
  pill. Click the pill (or use the context menu) to exclude a pane; it then
  shows "Broadcast off", is dimmed and only gets what you type into it directly.
- Keys are encoded for the pane you type in and sent unchanged to the others.
- A paste goes to all participating panes. If it contains a line break, Patina
  asks first ("Paste 3 lines into 4 panes?"; Enter pastes, Esc cancels). It
  pastes into the panes it named only; if one of them left the broadcast while
  the question was open, nothing is sent.
- The input line (Ctrl+Shift+I) at the bottom of the tab sends its text plus
  Enter to all participating panes, also those in other tabs and windows; in
  red it shows how many of them are live. Opening it starts a broadcast if the
  tab has none (as Enter in the menu would); stopping the broadcast closes it.
  While no pane receives it (all left out, their connections ended), Enter
  keeps the text in the line and says so.
- The [input editor](input-editor.md) of a participating pane (Ctrl+Shift+J)
  sends its text to all participating panes, like typing there.
- Hosts whose names match the live pattern are marked, and dangerous commands
  ask before they reach them, see [Live hosts](live-hosts.md).
- When ssh/tsh ends in a pane opened for a host, the pane stays open with its
  output and a bar "Connection ended (exit code N)". R (or "Reconnect")
  starts the connection again in the same pane, Enter or Esc (or "Close")
  closes it; other keys do nothing. R reconnects only the pane you press it
  in, also while broadcast is on, and ended panes get no broadcast input. A
  pane waiting to be connected shows "Disconnected – host": Enter (or
  "Connect") connects it, Esc does nothing, "Connect all" connects every such
  pane of its group. Shell panes still close on `exit`; to close host panes
  the same way, switch off "Keep panes open when a connection ends".

A restored [session](session.md) brings groups back with their tabs, names
and broadcast exclusions, but disconnected and with broadcast off.

## Choosing panes for a broadcast

"Choose panes…" in the broadcast menu (or "Broadcast: choose panes…" in the
command palette) opens a card with every pane of every window: a check box,
its tab (with "Window 2 · …" while several windows are open), its name, the
`user@host` its prompt shows and a LIVE mark. "Start broadcast" makes the
checked panes one broadcast; with a broadcast on, "Add more panes…" opens the
card with its members checked, and "Apply" makes the broadcast exactly the
checked panes. A broadcast chosen this way stays as it is: a pane split off
one of its panes does not join it.

- The filter field takes patterns separated by commas or spaces, such as
  `*-live-*, dns-*`. A pattern with `*` or `?` must match a whole host name or
  the whole pane name; one without them matches anywhere in either, as for
  the [live pattern](live-hosts.md). Case does not matter. `tag:prod` and
  `group:berlin` take the panes of the hosts that have that tag or are in
  that group of the [host inventory](hosts.md#the-host-inventory); a saved
  selection keeps them like any pattern.
- "All panes", "Only live" and "Without live" narrow the list further; "All",
  "None" and "Invert" change only the panes the filters show.
- Up / Down move, Tab checks or unchecks a pane and moves on, Enter applies,
  Esc cancels. What you type goes to the filter, never to a pane.

Click mode ("Click panes in the window…" / "Click panes…" in the menu,
"Broadcast: click panes…" in the palette, or "Click in window" in the card)
chooses panes right where they are, in every window: a click on a pane
chooses it (copper frame, "Selected") or leaves it out again; the other panes
are veiled. A bar at the bottom of each window counts the chosen panes.
Enter (or "Apply") makes them the broadcast, Esc (or "Cancel") leaves
everything as it was. Meanwhile no key, paste or click reaches a pane; the
tabs can still be switched (also with Ctrl+PageUp / Ctrl+PageDown) to choose
panes in other tabs.

## Saved selections and the broadcast history

"Save selection…" in the broadcast menu saves the running broadcast under a
name, as host names and patterns (never as panes): the hosts of the panes
that receive input, and the patterns typed in "Choose panes…". Without a
broadcast the menu lists the saved selections (up to eight; the palette has
them all as "Broadcast selection: name") with the number of open panes each
takes in and a LIVE mark. Choosing one starts a broadcast over the panes open
right now whose host is in it or whose host or pane name matches one of its
patterns. Nothing is connected: hosts without an open pane are only counted
("2 hosts of “DNS live” are not open."). Settings → Connections → Hosts & Broadcast →
"Saved broadcast selections" adds, edits and deletes them. They live in
`~/.config/patina/broadcast-selections.json` (readable only by you, at most
1 MiB: a change that would make it larger is refused); a file Patina cannot
read is never overwritten. A file with entries Patina had to leave out is
copied to `broadcast-selections.json.bak` before the next save rewrites it,
and a hand edit Patina has not read yet is read instead of overwritten
(repeat your change then).

The broadcast history keeps the commands you send with the input line, with
their time and the hosts they went to, never their output. Keystrokes typed
into panes, pastes and snippets are not kept, and neither is a command that
starts with a space (as with bash's `ignorespace`) or one that the live host
question cancelled. A line sent while one of its panes waits for a password
is the password: it is never kept and its outputs are not compared. Patina
sees that when the pane's program reads without echo (a local `sudo`, `su`,
ssh's own prompt) or when the line the cursor stands on asks for one
(`[sudo] password for chris:`, `web01's password:`, `Enter passphrase…:`,
also on the far side of ssh, where only that text tells). "Recent commands" in the broadcast menu shows the five
newest ("uptime · 19:49 · 6 hosts"), the palette all of them ("Broadcast
history: uptime"). Choosing one puts it into the input line of the tab
(opening it, and with it a broadcast over the tab, if needed); it is never
sent until you press Enter there. The history stays in memory (the 100
newest) unless "Keep the broadcast history after a restart" (Settings → Connections →
Hosts & Broadcast → "Broadcast input line") is on: then the newest (up to 200,
as many as fit into 1 MiB) are also kept in
`~/.local/state/patina/broadcast-history.json`, readable only by you.
Switching the setting off deletes that file; "Clear broadcast history"
forgets everything.

## Comparing the outputs

After a command of the input line that goes to two panes or more, Patina
collects what each pane prints, only in memory, until the pane has been quiet
for 1.5 seconds after a new prompt (at most 30 seconds, or until the pane
ends), and groups equal outputs. The input bar counts the panes meanwhile
("Comparing… 4/6") and then shows "Same output" (only when every pane
answered alike; panes without a proper answer count as groups of their own)
or "3 groups"; the largest
group is the reference, and every pane whose output differs gets a pill
"Differs · B" beside its "Broadcast" pill ("No answer", "Still running" or
"Full-screen" for panes that ended, timed out or ran a full-screen program).
Nothing opens by itself: the button in the bar, a pill, "Show last result"
in the broadcast menu or "Broadcast: show last result" in the palette open
the result card.

- What naturally differs between hosts does not count: each pane's own host
  names and addresses, dates, times and process ids. The same output always
  stays in one group, also when it names some of the hosts (a shared
  `/etc/hosts`). "Ignore numbers" and "Ignore IP addresses" in the card group
  again without numbers or any addresses.
- The output is what came after the echo of the command and before the next
  prompt; with Patina's shell integration the shell marks it exactly.
- The card lists each group with its panes and the first lines of its output
  ("B · 1 pane · differs from line 3 on"). A pane's chip shows that pane, in
  whatever window and tab it is; the card never types anything. "Stop and
  compare" stops waiting for slow panes (a pane whose prompt is back counts
  as answered, the others as "Still running"), "Clear marks" removes the
  pills. A pane's output ends when the pane is done: what it prints later is
  not compared.
- "Copy as text" and "Copy as Markdown" in the card put the result on the
  clipboard as a short report for a ticket or a chat: the command, the time
  (UTC), the counts, and per group its hosts and the first lines of its
  output ("… 8 more lines" when there are more). "Host names only" leaves
  the outputs out. The headings follow the interface language.
- "Select only outliers (2)" in the card opens "Choose panes" with exactly
  the panes outside the reference group checked: the other groups and the
  panes still running or showing a full-screen program (not the ones that
  ended or were closed). Nothing changes and nothing is sent until you press
  "Apply" there; then those panes are the broadcast and the next command of
  the input line goes only to them.
- The output is kept for one command at a time, at most 64 KiB per pane (less
  with more than 227 panes), and is dropped with the next command of the
  input line (also one that is not compared) or when the broadcast ends; it
  is never written anywhere (only a report you copy reaches the clipboard).
  At most 2000 lines of 4096 characters are compared; a longer output is
  marked "Output cut: only its start is compared", and cut outputs are
  compared on the lines all of them have.
  Settings → Connections → Hosts & Broadcast → "Compare outputs after input line commands"
  switches it off.

## Copy host names

"Copy host names" puts host names into the clipboard, one per line, each once
(case does not count), without a line break after the last one. A single name
pasted into a shell runs nothing by itself; with several names, every line break
but the last acts as Enter unless the shell takes bracketed paste (bash, zsh and
fish do by default) or Patina asks first (a paste into several panes), so paste
several names into a shell only where multi-line paste is confirmed:

- in the tab menu (and "Copy host names" in the palette): the hosts of every
  pane of the tab, or of all tabs of its group in every window, also of ended
  panes and those left out of the broadcast;
- in the broadcast menu (and "Broadcast: copy host names" in the palette):
  the hosts of the panes that receive the broadcast, in every window.

A pane's host is the one Patina opened it for, else the ssh/tsh running in
it, else the remote host its prompt shows. Only valid host names are copied;
local shells are skipped. Pasted into "Open hosts", the list opens the hosts
again.

## Group actions and failed connections

The tab menu of a tab with host panes (and the command palette) has:

- **Reconnect all**: every host pane of the tab, or of all tabs of its group
  in every window, connects again; running connections end first.
- **Reconnect ended connections**: only the ended and disconnected ones
  connect again; running ones are left alone.
- **Disconnect all**: every running connection ends. The panes stay where they
  are, with their names and live marks, and show "Disconnected – host" with
  "Connect".

Before a running connection ends, Patina asks ("Disconnect 4 running
connections?", naming live hosts among them); Cancel is the default, Enter and
Esc keep everything. Reconnecting builds and checks the ssh/tsh command again,
as when the host was opened.

**Failed connections…** (tab menu, or "Failed connections" in the palette)
lists the connections that ended with an exit code other than 0, by a signal,
or could not start: host, how it ended, the time, the group and the last lines
the pane showed. From a group's tab it shows that group ("Show all groups"
lifts the filter). "Go to pane" shows the pane in its tab and window,
"Reconnect" connects an ended one again, "Reconnect all ended" all listed ones,
"Clear the list" forgets them. The list is kept in memory only (at most 50
entries) and never saved; a normal logout (exit code 0) and "Disconnect all"
are not failures.

## As a module

Broadcast is the module `broadcast` ([Modules](modules.md)). Its commands (`broadcast.menu`,
`broadcast.input.toggle`, `broadcast.start.tab`, `broadcast.start.group`, `broadcast.stop`,
`broadcast.pick`, `broadcast.click`, `broadcast.result`, `broadcast.copy-hosts`,
`broadcast.pane.toggle`), the shortcuts Ctrl+Shift+B and Ctrl+Shift+I, the broadcast button of the
header bar with its pill, the input line, the saved selections and the history in the palette, the
"Exclude from broadcast" entry of the pane menu and the settings page are the module's.

Switched off, all of that is gone, and nothing can start a broadcast: not a command, not the group
default, not a plugin. **A broadcast that runs when the module goes off ends at once in every tab and
window**, its input lines, menu and selection card close, and typing reaches only the focused pane from
then on. The saved selections, the history file, the settings and the "left out" marks stay, so
switching it on again brings the feature back (the broadcast itself does not start again).

A command now runs only where the palette offers it: "Broadcast to all panes of the group" in a group
tab, "Broadcast: show last result" while a result exists.
