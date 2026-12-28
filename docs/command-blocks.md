# Command blocks

Every command is a block: command, output, start time, duration and exit code.
With [shell integration](#shell-integration) the shell tells Patina where each
prompt, command and output starts and ends, and how the command ended (OSC 133
`A`, `B`, `C`, `D;<exit>`). Patina then draws, quietly and only in panes that
received such marks:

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
a full-screen program (alternate screen), these keys go to the program as
before. A click at the left edge of a block or on its header selects it
(verdigris mark); typing clears the selection. The block menu (a click on the
left edge, **More…**, a right click inside a block, Shift+F10 on the selected
block; also "Command block: …" in the palette) offers **Copy command**, **Copy
output**, **Copy as Markdown**, **Copy block as evidence** (redacted Markdown,
see [Evidence log](evidence-log.md#copy-block-as-evidence)), **Select output**,
**Save output to a file** (`<pane>-output-<date-time>.txt`, mode 600, in the
evidence log folder), **Open as table** (when the output is CSV or JSON, see
[Table view](table-view.md)) and **Run again**, which only puts the command
into the command line: Enter is yours.
The output is the plain screen text between the start of the output and the
end of the command, without trailing blanks; more than 10 MB is cut with a
note.

Without the integration (ssh sessions, other shells) blocks are estimated from
`user@host` prompts and Enter (needs [Highlight user@host in the
prompt](user-host.md)): they have a lighter, dashed line, their
header says "estimated", and their exit code is unknown.

The marks are read from the byte stream and only ever *record* positions,
times and an exit status clamped to 0 to 255; text in the sequence is never
used and nothing is ever executed because of it. Everything else, split
reads, either terminator (BEL or ESC \), malformed or oversized sequences, is
ignored or tolerated, and the terminal receives exactly the bytes the program
wrote. Marks follow the text when the screen scrolls; they are dropped when
the position can no longer be determined (clear screen, `clear`, Ctrl+L,
window width change/reflow, reset, more output than the scrollback holds,
scrollback 0). Blocks grow with the scrollback and go with it, nothing is
stored in saved sessions, and no marks are made or drawn on the alternate
screen.

## Shell integration

In short: Patina sets it up by itself for local `bash`, `zsh` and `fish`; your
own dotfiles stay untouched and are loaded as before. Nothing of it reaches ssh
sessions or remote hosts: no variables, no files. To switch it off: **Settings,
Terminal, Shell, Shell integration**, or `integration = false` under `[shell]`
in `config.toml` (applies to new panes).

Setting **Terminal, Shell, Shell integration** (`[shell] integration`, on by
default). When it is on and a pane runs a plain local `bash`, `zsh` or `fish`
(decided by the file name of `$SHELL`; never `ssh`, `tsh`, host groups or other
programs), Patina starts the shell with a small generated start-up file that
first loads your own configuration and then the integration:

| Shell | How                                                                                       |
|-------|-------------------------------------------------------------------------------------------|
| bash  | `bash --rcfile <generated>`; the file sources `/etc/bash.bashrc` and `~/.bashrc` first    |
| zsh   | `ZDOTDIR=<generated dir>`; its `.zshenv` / `.zshrc` run yours, then hand `ZDOTDIR` back   |
| fish  | `fish --init-command 'source <script>'`                                                   |

Patina starts the shell as an ordinary (non-login) shell, so `--rcfile` loses
nothing: login files are not read in a terminal tab anyway. Nothing is passed
through `sh -c`, no untrusted value is put into a command line (the
generated paths must be absolute and free of quotes, `$`, backslashes,
backticks and control characters, otherwise the shell simply starts without
integration). The files come from `assets/shell-integration/` (compiled in) and are
written on demand to `$XDG_RUNTIME_DIR/patina/shell-integration/`
(else `$XDG_STATE_HOME/patina/…`, by default `~/.local/state/patina/…`) with
mode 600 in directories with mode 700; an identical file is not rewritten, so
no packaging step is needed. Every directory on the way must be yours and not
writable by others (the runtime directory must be private); otherwise the next
place is tried, and without one the shell starts without integration. The scripts keep `$?`, your `PROMPT_COMMAND` /
`PS1` / prompt functions, do nothing twice (also in nested shells) and only act
when `TERM_PROGRAM=patina` (Patina sets it, together with
`TERM_PROGRAM_VERSION`, in every pane). They do not use bash-preexec; the bash
script needs bash 4.4 or newer, and with bash 5.1 or newer its marks survive a
`source ~/.bashrc` that sets `PS1`, `PS0` and `PROMPT_COMMAND` anew. Over ssh
nothing is installed on the remote side; a remote shell that prints the same sequences is recognised as well.
