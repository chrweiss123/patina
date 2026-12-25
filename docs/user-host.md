# user@host in the prompt

Setting **Terminal, Shell, Highlight user@host in the prompt** (`[terminal]
highlight_user_host`, on by default). The `user@host` of the newest prompt
is drawn in bold colour in the terminal (no background; at least 4.5:1 on
every scheme) and is shown in the pane's header row next to its name:
verdigris, copper for root (user `root` or a `#` prompt),
red for a live host (the same `live_pattern` as the LIVE mark, matched
against the host name the prompt shows, often the short one). In a pane
opened as a live host every prompt is red. It follows `sudo -i`, `su`, `ssh`
and `exit`: the newest prompt decides.

- With shell integration the prompt's rows are known exactly, and a prompt
  without `user@host` clears the label.
- Elsewhere (ssh, tsh, root shells) only the line the cursor is on counts,
  only left of the cursor, and only if it ends there like a prompt:
  `[user@host dir]$ `, `user@host:dir$ `, `user@host dir # ` (also `%`, `>`;
  a `(venv) ` in front is fine). Text in the middle of the output never matches,
  nor does a prompt after text that output left on the row (`chris@laptop:~`
  before a bare `$ `). This is best effort: when such output and the prompt
  arrive at once (often over ssh), Patina cannot tell them apart.
- Resizing the window keeps the highlight, also for prompts of several rows
  and long typed commands.
- While a command runs, or once the prompt is not recognised, the label may be
  out of date: verdigris turns grey until the next recognised prompt (copper
  and red stay).
- A click on the label in the header row copies its host name (not the user)
  to the clipboard ("Copied: web-01"); nothing reaches the pane. The pane's
  name stays the handle for moving the pane.

Output can only colour: nothing in the terminal is clickable, nothing runs,
nothing connects.
User and host must pass the same checks as hosts Patina connects to, and are
length-limited. A program can print something that looks like a prompt, or
set a mid-grey terminal background on which the colours fade, so the label
is a hint, not a proof; the header row keeps its colours. The confirmation
before dangerous commands follows what Patina shows as live: after a typed
`ssh db-live-01` the red prompt host (or the ssh in the shell) makes the pane
ask like one opened as a live host, the same panes the input line counts as
live in red.
