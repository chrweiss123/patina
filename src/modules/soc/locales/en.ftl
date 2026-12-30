# SPDX-License-Identifier: GPL-3.0-or-later
module-title = SOC tools
module-summary = Decode text, find and mark indicators of compromise, triage and a timeline.
module-short = Decoder, IOCs, triage
module-adds = Commands and menu entries to decode a selection and to find IOCs, the marks on IOCs and their settings.

# Commands
cmd-soc-timeline = Timeline of all panes…
cmd-soc-triage = Run a triage set…
cmd-soc-decode = Decode selection
cmd-soc-iocs-find = Find IOCs
cmd-soc-iocs-block = Command block: find IOCs in output
cmd-soc-iocs-copy = Copy IOC
cmd-soc-iocs-copy-defanged = Copy IOC defanged

# Texts of the module going off
triage-stopped-off = Stopped: the SOC tools were switched off.

# Texts that used to be in the central table
result-copied = Result copied.
result-copied-as-hex = Result copied as hex.
selection = Selection
count-bytes = { $count ->
    [one] 1 byte
   *[other] { $count } bytes
}
text = text
binary = binary
algorithm-alg-alg = Algorithm (alg): { $alg }
no-signature-nothing-was-verified = No signature. Nothing was verified.
signature-count-bytes-not-verified-anyone = Signature ({ $count } bytes) NOT verified: anyone could have made this token.
decode = Decode
local-only = Local only
auto-decoder = Auto: { $decoder }
auto-nothing-fits = Auto: nothing fits
only-the-first-4-kib-are-shown-as-a-hex = Only the first 4 KiB are shown as a hex dump; Copy result copies all of it.
only-the-first-32-kib-are-shown-copy-result = Only the first 32 KiB are shown; Copy result copies all of it.
hidden-characters-controls-direction-marks = Hidden characters (controls, direction marks) are shown as �.
close = close
back = Back
copy-result = Copy result
close-2 = Close
scrollback = Scrollback
command-output = Command output
copied-values = Copied { $values }.
saved-as-file = Saved as { $file }.
a-ticked-value-is-a-secret-it-is-not-sent = A ticked value is a secret; it is not sent to a plugin.
plugin-answered-for-values = { $plugin } answered for { $values }.
copy = Copy
open-host = Open { $host }
all-count = All ({ $count })
look-up-with-plugin = Look up with { $plugin }
asking-the-plugin = Asking the plugin…
tick-at-most-50-values-for-a-lookup = Tick at most 50 values for a lookup.
only-the-ticked-values-go-to-the-plugin = Only the ticked values go to the plugin.
file-iocs-csv = File (~/iocs.csv)
save = Save
indicators-of-compromise = Indicators of compromise
looking-for-iocs = Looking for IOCs…
no-ip-addresses-domains-urls-e-mail = No IP addresses, domains, URLs, e-mail addresses or hashes found.
defanged = Defanged
ticked-ticked = { $ticked } ticked
untick-all = Untick all
tick-all-shown = Tick all shown
the-first-drawn-of-count-values-are-shown = The first { $drawn } of { $count } values are shown; copies and saves cover all of them.
the-text-was-too-long-or-held-too-many = The text was too long or held too many values; only a part was searched.
count-values = { $count ->
    [one] 1 value
   *[other] { $count } values
}
saved-as-path = Saved as { $path }.
this-row-is-only-in-the-evidence-log-the = This row is only in the evidence log; the card "Evidence logs" shows it.
the-pane-of-this-row-is-closed = The pane of this row is closed.
the-block-has-left-the-scrollback = The block has left the scrollback.
open-or-create-a-case-first-palette-open = Open or create a case first (palette: "Open case…").
the-case-has-these-rows-already = The case has these rows already.
count-rows-go-into-the-case-file = { $count ->
    [one] 1 row goes into the case file.
   *[other] { $count } rows go into the case file.
}
a-file-of-this-name-exists-already-choose = A file of this name exists already; choose another name.
the-file-could-not-be-written-error = The file could not be written: { $error }
exit-code-code = exit code { $code }
logged = logged
in-case = in case
count-events = { $count ->
    [one] 1 event
   *[other] { $count } events
}
count-shown = { $count ->
    [one] 1 shown
   *[other] { $count } shown
}
count-ticked = { $count ->
    [one] 1 ticked
   *[other] { $count } ticked
}
timeline = Timeline
read-again = Read again
filter-by-text = Filter by text…
pane = Pane
all-panes = all panes
host = Host
all-hosts = all hosts
reading-the-evidence-logs = Reading the evidence logs…
no-commands-yet-blocks-appear-with-the = No commands yet: blocks appear with the shell integration or a user@host prompt, logs while an evidence log runs.
nothing-matches-the-filter = Nothing matches the filter.
count-older-rows-are-not-listed-the-export = { $count ->
    [one] 1 older row is not listed (the export has it).
   *[other] { $count } older rows are not listed (the export has them).
}
add-to-case = Add to case
export-as = Export as
file-absolute-or = File (absolute or ~/…)
export = Export
redact-in-the-export = Redact in the export:
row = row
tick = tick
go-to-the-block = go to the block
stopped = Stopped.
not-started-command-number-reason = Not started: command { $number }: { $reason }
not-started-the-pane-is-gone = Not started: the pane is gone.
not-started-patina-sees-no-prompt-in-this = Not started: Patina sees no prompt in this pane, so it cannot tell when a command ends (shell integration or a user@host prompt is needed).
not-started-the-prompt-is-not-empty-clear = Not started: the prompt is not empty. Clear the line (Ctrl+U) and open the card again.
not-started-the-pane-is-on-host-now-not-on = Not started: the pane is on { $host } now, not on the host the card showed. Open the card again.
the-pane-is-on-host-now-the-set-stopped = The pane is on { $host } now: the set stopped.
the-pane-is-gone = The pane is gone.
no-prompt-came-back-after-the-last-command = No prompt came back after the last command.
command-number-was-refused-reason = Command { $number } was refused: { $reason }
the-command-could-not-be-sent-a-question-is = The command could not be sent (a question is open).
command-number-took-longer-than-seconds-s = Command { $number } took longer than { $seconds } s and was stopped.
built-in = built-in
own = own
sudo = sudo
count-commands = { $count ->
    [one] 1 command
   *[other] { $count } commands
}
triage-sets = Triage sets
read-only-command-sets-each-command-runs = Read-only command sets. Each command runs only after you have seen the whole set and chosen Run.
review = Review…
running = running…
exit-code = exit { $code }
done = done
cut = cut
timed-out = timed out
stopped-2 = stopped
not-run = not run
run-name = Run "{ $name }"?
count-read-only-commands-one-after-the-other = { $count ->
    [one] 1 read-only command, one after the other
   *[other] { $count } read-only commands, one after the other
}
the-pane-is-on-a-live-host = The pane is on a live host.
the-output-goes-into-the-pane-s-running = The output goes into the pane's running evidence log.
an-evidence-log-is-started-for-the-pane-the = An evidence log is started for the pane; the output goes into it.
the-system-policy-allows-no-evidence-log = The system policy allows no evidence log: the output is not logged.
this-set-runs-commands-with-sudo = This set runs commands with sudo.
each-command-with-its-output-goes-into-the = Each command with its output goes into the case file "{ $case }".
no-case-file-is-open-the-output-only-goes = No case file is open: the output only goes into the evidence log.
each-command-may-take-seconds-s-it-is = Each command may take { $seconds } s; it is stopped (Ctrl+C) after that and the set ends.
ctrl-enter-runs-esc-goes-back = Ctrl+Enter runs, Esc goes back.
commands = Commands
cancel = Cancel
run = Run
running-name = Running "{ $name }"
name-ended = "{ $name }" ended
done-of-total-commands-ran = { $done } of { $total } commands ran
count-entries-for-the-case-file = { $count ->
    [one] 1 entry for the case file
   *[other] { $count } entries for the case file
}
stop = stop
stop-2 = Stop
the-command-is-empty = the command is empty
the-command-is-too-long = the command is too long
the-command-holds-characters-other-than = the command holds characters other than printable ASCII
the-shell-character-char-is-not-allowed = the shell character { $char } is not allowed
a-variable-assignment-in-front-of-the = a variable assignment in front of the command is not allowed
a-file-pattern-is-only-allowed-in-a-path = a file pattern (* ? [) is only allowed in a path that starts with / or ~/
sudo-is-not-allowed-here-or-has-options = sudo is not allowed here (or has options)
program-is-not-one-of-the-read-only = { $program } is not one of the read-only programs a triage set may run
program-an-argument-is-missing-or-the = { $program }: an argument is missing or the arguments are not allowed
program-the-argument-word-is-not-allowed-in = { $program }: the argument { $word } is not allowed in a triage set
program-needs-n-without-it-every-address-is = { $program } needs -n (without it every address is looked up in the DNS)
program-needs-no-pager-a-pager-would-wait = { $program } needs --no-pager (a pager would wait for a key)
the-contents-of-path-may-not-be-read-device = the contents of { $path } may not be read (device files, .., /proc links and log buffers are refused)
the-live-host-guard-calls-it-dangerous-rule = the live host guard calls it dangerous ({ $rule })
the-file-cannot-be-read = the file cannot be read
it-is-no-regular-file = it is no regular file
the-file-is-larger-than-32-kb = the file is larger than 32 KB
the-file-is-not-utf-8-text = the file is not UTF-8 text
line-line-is-not-understood = line { $line } is not understood
the-set-has-no-name = the set has no name
the-set-has-no-commands = the set has no commands
the-set-has-more-than-100-commands = the set has more than 100 commands
a-set-with-this-name-exists-already = a set with this name exists already
command-number-reason = command { $number }: { $reason }
triage-set-file-was-not-loaded-reasons = Triage set { $file } was not loaded: { $reasons }
