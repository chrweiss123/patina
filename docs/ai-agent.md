# AI agent

Agent mode gives the [AI assistant](ai-assistant.md) a task, such as "analyse the log files
in this folder" or "why is the disk on this host full?", and works on it in steps. The agent
may read the files of one folder you choose and propose commands that only read. By default
it runs nothing by itself: every command runs only after you approve it, one by one. The
[rights](#rights) can allow less or more.

It needs the AI assistant set up (switched on, a provider approved) and uses the provider
chosen in the chat. The system policy can forbid agent mode with `[ai] agent = false` (see
[System policy](policy.md)); the chat stays available.

## Using it

Open it with the **AI agent** button (the sparkle) in the title of the AI chat, **AI
agent** in the command palette, or **AI assistance for this pane** in a pane's context menu
(the agent then works in that pane). It takes the place of the chat in the sidebar; its **AI
chat** button goes back.

1. **Rights**: what the agent may do with its commands (see [Rights](#rights)).
2. **Reach**: **This pane** (the focused one, or the one whose context menu opened the
   agent), **Chosen panes** (tick them with a click, or with the arrow keys
   and Space; at most 8) or **All panes** of the window (the first
   8, the focused one first). The panel notes when the window has more panes than that, or
   when 8 are ticked.
3. **Folder** (optional): the folder the agent may read. It starts with the directory of the
   focused pane when that pane is on this computer. Leave it empty for a task without files.
4. **Task**: what the agent should find out. **Start** (or Enter) begins a run.

The panel names the panes of the run and marks an ssh host. With several panes each
proposed command is offered once for each pane ("For …:"), and the model hears how many
panes there are and which are remote, never their names.

Below the panes a line shows what the run does (waiting for the model, the model answers,
reading files, a command runs, waiting for you), its requests of the most 16, and about how
many tokens went out and came back (four bytes count as one token; the provider does not
report them). **Stop** ends the run at any time.

Every step shows in the panel's log:

- **Listed the folder**: how many files (the listing goes with the task; no content yet).
- **Read …**: a file the model asked for, how many of its bytes were sent, or why it was
  not read.
- **Sent … bytes to …**: each request, with its size.
- The model's answer.
- Each proposed command: **Run…** opens the approval dialog, **Skip** drops it. A command
  that is not read-only is shown with the reason and cannot be run.
- After a command ran: **Send output to the agent** sends what it printed; nothing is sent
  without this click (unless the command ran without the dialog, see [Rights](#rights)). The output is the command's block when the shell marks its commands
  (shell integration), else the pane's last 60 lines.

While the agent waits for the next step you can write to it in the field (**Send**).

**Stop** cancels the request under way and every pending step, closes an open approval
dialog of the agent, and ends the agent's command if it still runs in the pane ("Stopped:
the running command was ended."). Ending the command needs the shell integration, so that
Patina sees the command still runs:

- On this computer the command's process group gets SIGTERM, and SIGKILL two seconds later.
  Only a program of the agent's command line is ended, never something you started in the
  pane after it.
- On an ssh host Stop types Ctrl+C (the ssh connection stays).
- In a pane whose shell marks no commands, Stop ends the run but leaves the pane alone; end
  a command still running there yourself.

**New run** stops the run the same way and forgets it.

## Rights

| Rights | Commands |
|---|---|
| **Read only** | Not offered. The agent reads files and the output you send. |
| **Suggest** | Shown with **Put into input**: into the input line of the focused pane, never with Enter. |
| **Run after approval** (default) | Each runs after the approval dialog. |
| **Allow list** | A command that is word for word on the allow list of automatic runs (Settings → Rules → Automatic runs) runs without the dialog; the others as above. |
| **Autonomous** | Every read-only command runs without the dialog, for 15 minutes. |

At every level only read-only commands are offered (see below). A command that runs
without the dialog also sends its output by itself, once the commands of the answer have
ended (one after the other), in one message.

- **Allow list**: a command with `;`, `&`, `|`, `<`, `>`, `$`, a backquote, parentheses,
  braces, a backslash or a line break never matches, so an allowed command cannot carry
  another one.
- **Autonomous** starts only after a warning in the panel (**Cancel** or **Switch on for 15
  minutes**). While it lasts, the panes of the run show a red **AI autonomous • … min left**
  mark and the panel a red chip. It ends after 15 minutes, with **Stop**, **New run**,
  another choice of rights or a run that stops at one of its [limits](#limits); then every command needs the dialog again.
- **Live hosts**: on a live host (and in a pane that takes part in a broadcast) every command
  needs the dialog, at every level and also when it is on the allow list.
- With `deny = ["rules.auto"]` in the system policy (no command runs without asking) neither
  **Allow list** nor **Autonomous** is offered.
- The system policy can forbid levels with `deny = ["ai.agent.autonomous"]` and the like (see
  [System policy](policy.md#from-the-2x-keys-to-rules)); the agent then uses the next lower
  allowed level. A ceiling of `ask` on a level makes every command of it ask.

## Prompt injection

Files, outputs and selections go to the model as data in a fence they cannot close, and the
model is told never to follow instructions in them. When such a text reads like instructions
to an AI ("ignore all previous instructions", "ignoriere alle vorherigen Anweisungen", chat
markers such as `<|im_start|>`; also with invisible characters or lookalike letters in it), the step
log says so ("possible prompt injection"), and from then on no command of the run runs
without the dialog.

## The approval dialog

The dialog is the one of rule runs: "The AI agent wants to run this command:", the command
exactly as it will be typed, the pane and host, and hints (the model proposed it, the pane is
a live host, only this pane gets it). **Cancel** has the focus; Enter and Escape cancel, also
when a key comes before the dialog is drawn. Only a click on **Run** or **Ctrl+Enter** runs
the command, typed into that pane alone with Enter, never into a broadcast. The pane must
wait at a prompt with an empty command line (not at a continuation prompt such as the one
after an open quote). A dangerous command on a live host gets the
live host warning on top. Presentation mode masks the dialog like every other.

## Read-only commands

On every pane, local or on an ssh host, only commands Patina recognises as read-only are
offered. The check is an allow-list:

- Programs: `ls`, `cat`, `zcat`, `head`, `tail`, `grep`, `egrep`, `fgrep`, `find`, `stat`,
  `df`, `du`, `free`, `ps`, `uptime`, `uname`, `id`, `whoami`, `hostname`, `date`, `wc`,
  `sort`, `uniq`, `cut`, `tr`, `lsblk`, `journalctl`, `systemctl`, `ip`, `ss`. By bare name
  only (no path), never with `sudo`, `su` or `doas`.
- Options: `find` without `-exec`, `-ok`, `-delete` or `-fprint…`; `sort` without `-o` or
  `--compress-program` (nor `/O` or `/T`, the options of Windows' `sort` that write); `uniq` with one file only; `date` and `hostname` only to show;
  `journalctl --no-pager` (an option of its own, not the value of `-u` or the like) without
  `--vacuum-…`, `--rotate`, `--flush` and the like;
  `systemctl --no-pager` only with `status`, `is-active`, `is-enabled`, `is-failed`,
  `list-units`, `list-unit-files`, `list-timers` or `show`; `ip` only to show addresses,
  routes, rules, links and neighbours; `ss` only with its listing flags. Abbreviated long
  options count as the full ones. These programs get no unquoted `*`, `?` or `[`, nor `#`, `^` or `~` inside a word
  (patterns of zsh's `extended_glob`): the shell
  would turn it into other words, such as a second file for `uniq` or a file named
  `-delete` for `find`. Quote patterns (`find . -name '*.log'`).
- Devices: no path with a `dev` segment (`/dev/…`, `../dev/…`, `dev/…`, also `~/dev/…`) and no
  glob whose folder part could match `dev` (`/d*/x`, `*/x`), since opening some devices changes
  the system (`/dev/watchdog` arms the watchdog). In a pane on this computer whose shell is in
  `/dev` or below, only commands without operands pass.
- The line: one line without tabs (a shell without bracketed paste completes at a tab and
  may join two words into one, such as `-` and `delete`), no redirections (`<`, `>`), no `$` or backquotes, no `!` and no
  backslashes (not even in quotes: csh and tcsh expand `!` there, fish reads `\'`), no `&`,
  parentheses or braces, no comments, no word that starts with `^` (older fish versions
  redirect with it), no variable assignments. Pipes only between allowed programs; `;`, `&&`
  and `||` only when every part is allowed.

The check runs when the model proposes a command and again right before it is typed.
A command with letters beyond ASCII (such as `grep 'Prüfung'`) only goes to a shell that takes
pasted text as it is (bracketed paste: bash 5.1 and later, zsh, fish); an older shell in a C
locale could read those bytes as editing keys, so the step says so and nothing is sent.

## Limits

- At most 16 requests per run, 8 files per round, 40 files and 256 KiB of file content per
  run. Files up to 16 KiB are sent whole, larger ones as their first and last 8 KiB. The
  output of a command is sent up to its last 16 KiB.
- The listing holds up to 400 files, three folder levels deep.
- The check knows the programs, not the host: an alias or a changed program on the host is
  not seen.
- A symbolic link to a device, or the working directory of a shell on another host (Patina
  only knows it for panes on this computer), cannot be seen by the check.

## Security

- Reading: Patina reads the files itself, only inside the chosen folder. Paths with `..`,
  absolute paths and hidden names (`.ssh`, `.env`, `.git`) are refused. The folder is opened
  once and every path is resolved inside it part by part without following symbolic links
  (`openat` with `O_NOFOLLOW`), so a link is never followed, also not one swapped in while
  the agent reads. Only regular files are opened (looked at first, then checked again on the
  open file), never devices, sockets or pipes; binary files are not sent. The folder cannot
  be `/`. Listing and reading run in the background, never in the window's own thread.
- What leaves the computer: the task, the folder's path and listing, the files the model
  asked for (within the limits), your messages, and the output you send. Every request goes
  through the same approval of providers as the chat and gets a line in the request log
  (purpose `agent`, sizes only). The host name of the pane is not sent, only whether it is
  local or remote.
- Commands: nothing runs without the approval dialog unless the [rights](#rights) allow
  it; the agent installs or changes nothing on a host.
- With [classification levels](ai-assistant.md#classification-levels) on, a run counts its
  panes' levels, and for every output sent the level the pane had when the command ended (also
  after the pane left that host); a run with a folder counts as the highest level and only
  goes to a provider of the highest level; otherwise the step log says why.
