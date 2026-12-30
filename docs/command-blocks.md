# Command blocks

Every command is a block: command, output, start time, duration and exit code.
With [shell integration](#shell-integration) the shell tells Patina where each
prompt, command and output starts and ends, and how the command ended (OSC 133
`A`, `B`, `C`, `D;<exit>`). Patina then draws, only in panes that received such
marks:

- a hairline above every prompt,
- a fine red mark at the left edge of a failed command,
- the duration at the right end of the prompt line for commands that took two
  seconds or more ("3.4 s", "2 m 05 s"), in weak text and only where the line
  is empty,
- for the block under the pointer and the selected one, a small header at the
  right of its prompt row ("14:03:07 · 3.4 s · exit 1") with **Copy output**,
  **Copy command** and **More…**.

Ctrl+Shift+Up / Down jump to the previous / next prompt and select its block,
Shift+Alt+Up / Down to the previous / next failed command. Without marks, or in
a full-screen program (alternate screen), these keys go to the program. A click
at the left edge of a block or on its header selects it (verdigris mark);
typing clears the selection.

The block menu opens with a click on the left edge, **More…**, a right click
inside a block or Shift+F10 on the selected block; the palette has the same
entries as "Command block: …". It offers:

- **Copy command**, **Copy output**, **Copy as Markdown**, and **Copy command
  and output** with the extra [Copy without prompts](extras.md),
- **Copy block as evidence** (redacted Markdown, see
  [Evidence log](evidence-log.md#copy-block-as-evidence)) and **Add to case**
  (see [Case files](case-file.md)),
- **Select output**,
- **Save output to a file** (`<pane>-output-<date-time>.txt`, mode 600, in the
  evidence log folder),
- **Open as table** (when the output is CSV or JSON, see
  [Table view](table-view.md)),
- **Mark for comparison** and **Compare with marked output** (see
  [Compare outputs](#compare-outputs)),
- **Run again**, which only puts the command into the command line: Enter is
  yours,
- **Create rule from this block** (see [Rules](rules.md)),
- **Ask AI about this block** and **Create documentation from blocks…** (when
  the [AI assistant](ai-assistant.md) is set up, see
  [Documentation from command blocks](ai-docs.md)).

The output is the plain screen text between the start of the output and the
end of the command, without trailing blanks; more than 10 MB is cut with a
note.

Without the integration (ssh sessions, other shells) blocks are estimated from
`user@host` prompts and Enter (needs [Highlight user@host in the
prompt](user-host.md)): they have a lighter, dashed line, their
header says "estimated", and their exit code is unknown.

The marks are read from the byte stream and only ever *record* positions,
times and an exit status clamped to 0 to 255; text in the sequence is never
used and nothing is ever executed because of it. Split reads, either
terminator (BEL or ESC \), malformed or oversized sequences are tolerated or
ignored, and the terminal receives exactly the bytes the program wrote. Marks
follow the text when the screen scrolls; they are dropped when the position
can no longer be determined (clear screen, `clear`, Ctrl+L, window width
change/reflow, reset, more output than the scrollback holds, scrollback 0).
Blocks grow with the scrollback and go with it, nothing is stored in saved
sessions, and no marks are made or drawn on the alternate screen.

## Compare outputs

**Mark for comparison** in a block's menu (or the palette) keeps a copy of
its output; **Compare with marked output** on another block, in any pane, tab
or window, shows both side by side: changed lines tinted copper, removed ones
red, added ones green, with line numbers and counts. With text selected, the
palette offers the same for the selection: **Mark selection for comparison**
and **Compare selection with marked output**. The header names both
commands and panes. Switches compare without whitespace, or without host
names, addresses, numbers, dates and times (the normalisation of the
[broadcast output comparison](broadcast.md#comparing-the-outputs)), and **Only differences** hides
unchanged lines except three around each change. **Copy as unified diff**
copies the diff as text (the card draws the first 1000 rows; the copy has
all). Escape closes the card; the arrow keys, Page Up/Down, Home and End
scroll.

The mark stays (in memory only) until another output is marked, so one
reference can be compared with several outputs. At most 4 MB and 5000 lines
of each output are compared ("Too large: compared the first 5000 lines"),
lines are cut after 2000 characters, and outputs that need more than 1000
edits have their differing part paired line by line. When only a part was
compared and that part is equal, the card says "Same in the compared part".
Cells keep indentation and runs of blanks. Presentation mode masks the card and
the copied diff (a private key on every line of its body).

## Shell integration

Setting **Terminal → Advanced → Shell integration** (`[shell] integration`, on by
default, applies to new panes). When it is on and a pane runs a plain local
`bash`, `zsh` or `fish` (decided by the file name of `$SHELL`; never `ssh`,
`tsh`, host groups or other programs), Patina starts the shell with a small
generated start-up file that first loads your own configuration and then the
integration. Your dotfiles stay untouched. Nothing reaches ssh sessions or
remote hosts: no variables, no files; a remote shell that prints the same
sequences is recognised as well.

| Shell | How                                                                                       |
|-------|-------------------------------------------------------------------------------------------|
| bash  | `bash --rcfile <generated>`; the file sources `/etc/bash.bashrc` and `~/.bashrc` first    |
| zsh   | `ZDOTDIR=<generated dir>`; its `.zshenv` / `.zshrc` run yours, then hand `ZDOTDIR` back   |
| fish  | `fish --init-command 'source <script>'`                                                   |

Patina starts the shell as an ordinary (non-login) shell, so `--rcfile` loses
nothing: login files are not read in a terminal tab anyway. Nothing is passed
through `sh -c`, and no untrusted value is put into a command line: the
generated paths must be absolute and free of quotes, `$`, backslashes,
backticks and control characters, otherwise the shell starts without
integration.

The files are compiled in (`assets/shell-integration/`) and written on demand
to `$XDG_RUNTIME_DIR/patina/shell-integration/` (else
`$XDG_STATE_HOME/patina/…`, by default `~/.local/state/patina/…`) with mode
600 in directories with mode 700; an identical file is not rewritten. Every
directory on the way must be yours and not writable by others (the runtime
directory must be private); otherwise the next place is tried, and without one
the shell starts without integration.

The scripts keep `$?` and your `PROMPT_COMMAND` / `PS1` / prompt functions, do
nothing twice (also in nested shells) and only act when
`TERM_PROGRAM=patina` (Patina sets it, together with `TERM_PROGRAM_VERSION`,
in every pane). They do not use bash-preexec. The bash script needs bash 4.4
or newer; with bash 5.1 or newer its marks survive a `source ~/.bashrc` that
sets `PS1`, `PS0` and `PROMPT_COMMAND` anew.

## As a module

Command blocks are the module `blocks` ([Modules](modules.md)). The header with its buttons, the commands
`blocks.copy-output`, `blocks.copy-command`, `blocks.copy-block`, `blocks.copy-markdown`,
`blocks.copy-evidence`, `blocks.add-to-case`, `blocks.save-output`, `blocks.select-output`,
`blocks.open-table`, `blocks.mark-compare`, `blocks.compare-marked`, `blocks.run-again`,
`blocks.create-rule` and `blocks.ask-ai`, the block menu and the entries for a block in the context menu, and
the settings section are the module's.

Switched off, all of that is gone: no header over a block, no menu on the exit marker, no entry in the
palette or the context menu, and no command acts on a block. Recognising the blocks stays on, because the
notices for long commands, the jump between prompts (Ctrl+Shift+Up and Down), the evidence log, the rules and
the SOC tools use them. Your settings stay, and switching the module on again brings everything back.
