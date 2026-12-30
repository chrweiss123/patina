# SPDX-License-Identifier: GPL-3.0-or-later
module-title = Broadcast
module-summary = Type into several panes at once, with saved selections and a history.
module-short = Input into several panes
module-adds = The commands and shortcuts to start, change and stop a broadcast, the broadcast button in the header bar with its menu and pill, the input line, the entries in the palette and the pane menu, and the settings.

# Texts that used to be in the central table
broadcast-off = Broadcast off
broadcast = Broadcast
n-of-1-pane = { $n } of 1 pane
n-of-total-panes = { $n } of { $total } panes
send-to-panes = Send to { $panes }
count-live = { $count } live
comparing-done-total = Comparing… { $done }/{ $total }
show-last-result = Show last result
same-output = Same output
count-groups = { $count } groups
send = Send
cancel = Cancel
paste = Paste
a-question-about-these-panes-is-open-in = A question about these panes is open in another window.
no-open-pane = No open pane
t-1-open-pane = 1 open pane
count-open-panes = { $count } open panes
no-open-pane-matches-name = No open pane matches “{ $name }”.
saved-name = Saved “{ $name }”.
answer-the-open-question-first = Answer the open question first.
dropdown-tab = Dropdown · { $tab }
window-n-tab = Window { $n } · { $tab }
unknown-version-version = unknown version { $version }
the-broadcast-history-could-not-be-read-it = The broadcast history could not be read; it starts empty: { $error }
the-broadcast-history-could-not-be-saved = The broadcast history could not be saved: { $error }
the-broadcast-history-file-could-not-be = The broadcast history file could not be read; it stays as it is until the next command replaces it: { $error }
the-broadcast-history-file-could-not-be-2 = The broadcast history file could not be deleted: { $error }
to-all-panes-in-this-tab = To all panes in this tab
to-all-panes-of-the-group = To all panes of the group
choose-panes = Choose panes…
click-panes-in-the-window = Click panes in the window…
broadcast-to-panes = Broadcast to { $panes }
add-more-panes = Add more panes…
click-panes = Click panes…
save-selection = Save selection…
copy-host-names = Copy host names
stop-broadcast = Stop broadcast
saved-selections = Saved selections
count-more-in-the-palette = { $count } more in the palette
manage-selections = Manage selections…
recent-commands = Recent commands
filter-by-host-or-pane-name-e-g-live-dns = Filter by host or pane name, e.g. *-live-*, dns-*
all-panes = All panes
only-live = Only live
without-live = Without live
all = All
none = None
invert = Invert
no-pane-matches-the-filter = No pane matches the filter.
n-of-total-selected = { $n } of { $total } selected
move = move
select = select
apply = Apply
start-broadcast = Start broadcast
click-in-window = Click in window
choose-panes-for-broadcast = Choose panes for broadcast
some-patterns-are-ignored-at-most-32-no = Some patterns are ignored (at most 32, no control characters).
selected = Selected
click-to-select = Click to select
count-selected = { $count } selected
click-panes-to-choose-them-for-broadcast = Click panes to choose them for broadcast
enter-applies-esc-cancels = Enter applies · Esc cancels
save-broadcast-selection = Save broadcast selection
saved-as-host-names-and-patterns-not-as = Saved as host names and patterns, not as panes: it applies to the panes open at that time.
name = Name
e-g-dns-live = e.g. DNS live
hosts = Hosts
separated-by-commas-or-spaces = Separated by commas or spaces
patterns = Patterns
t-1-pane-without-a-host-name-is-left-out = 1 pane without a host name is left out.
replace-selection = Replace selection
save = Save
count-hosts = { $count ->
    [one] 1 host
   *[other] { $count } hosts
}
count-patterns = { $count ->
    [one] 1 pattern
   *[other] { $count } patterns
}
a-selection-needs-a-name = A selection needs a name.
invalid-host-name-host = Invalid host name: { $host }
a-selection-can-hold-at-most-count-hosts = A selection can hold at most { $count } hosts.
check-the-patterns-at-most-32-without = Check the patterns: at most 32, without control characters.
add-a-host-or-a-pattern = Add a host or a pattern.
t-1-saved-broadcast-selection-could-not-be = 1 saved broadcast selection could not be read.
before-the-selections-are-saved-again-the = Before the selections are saved again, the file is copied to { $path }.
could-not-read-the-broadcast-selections = Could not read the broadcast selections: { $reason }
could-not-save-the-broadcast-selections = Could not save the broadcast selections: { $reason }
the-file-has-entries-patina-could-not-read = the file has entries Patina could not read, and { $path } already holds an earlier backup; correct the file or move the backup away
the-file-cannot-be-read-reason-correct-or = the file cannot be read ({ $reason }); correct or remove it first
the-broadcast-selections-file-had-entries = The broadcast selections file had entries Patina could not read; the previous version was saved as { $path }.
at-most-count-selections = at most { $count } selections

# Texts that used to be in the central table
the-selections-would-make-the-file-larger = the selections would make the file larger than 1 MiB
the-file-was-changed-on-disk-and-has-been = the file was changed on disk and has been read again; repeat your change

# Texts that used to be in the central table
send-1-line-to-panes-panes = Send 1 line to { $panes } panes?
send-lines-lines-to-panes-panes = Send { $lines } lines to { $panes } panes?
paste-1-line-into-panes-panes = Paste 1 line into { $panes } panes?
paste-lines-lines-into-panes-panes = Paste { $lines } lines into { $panes } panes?
t-1-host-of-name-is-not-open = 1 host of “{ $name }” is not open.
count-hosts-of-name-are-not-open = { $count } hosts of “{ $name }” are not open.
time-1-host = { $time } · 1 host
time-count-hosts = { $time } · { $count } hosts
count-panes-without-a-host-name-are-left-out = { $count } panes without a host name are left out.
count-saved-broadcast-selections-could-not = { $count } saved broadcast selections could not be read.

# Commands
cmd-broadcast-menu = Broadcast menu
cmd-broadcast-input-toggle = Toggle broadcast input line
cmd-broadcast-start-tab = Broadcast to all panes in this tab
cmd-broadcast-start-group = Broadcast to all panes of the group
cmd-broadcast-stop = Stop broadcast
cmd-broadcast-pick = Broadcast: choose panes…
cmd-broadcast-click = Broadcast: click panes…
cmd-broadcast-result = Broadcast: show last result
cmd-broadcast-copy-hosts = Broadcast: copy host names
cmd-broadcast-pane-toggle = Exclude or include this pane in the broadcast
cmd-broadcast-pane-toggle-exclude = Exclude this pane from broadcast
cmd-broadcast-pane-toggle-include = Include this pane in broadcast

# The header button
pill-all = Broadcast · { $n }
pill-some = Broadcast · { $n } of { $total }
