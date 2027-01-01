# AI agent

Agent mode gives the [AI assistant](ai-assistant.md) a task, such as "analyse the log files
in this folder" or "why is the disk on this host full?", and works on it in steps. The agent
reads the panes in its reach itself, reads files, runs commands that only read without
asking, and asks you before every command that could change something. The
[rights](#rights) can allow less or more, and the [panic button](#panic) takes everything
back at once.

It needs the AI assistant set up (switched on, a provider approved) and uses the provider
chosen in the chat. The system policy can forbid agent mode with `[ai] agent = false` (see
[System policy](policy.md)); the chat stays available.

## Using it

Open it with the **AI agent** button (the sparkle) in the title of the AI chat, **AI
agent** in the command palette, or **AI assistance for this pane** in a pane's context menu
(the agent then works in that pane). It takes the place of the chat in the sidebar; its **AI
chat** button goes back.

1. **Rights**: what the agent may do with its commands (see [Rights](#rights)). The panel
   shows them as a stepper, **‹ Reads free, ask before changes ›**: click the arrows, or
   focus it and press Left and Right. A level the policy forbids is not in the row.
2. **Reach**: **This pane** (the focused one, or the one whose context menu opened the
   agent), **Chosen panes** (tick them with a click, or with the arrow keys
   and Space; at most 8) or **All panes** of the window (the first
   8, the focused one first). The panel notes when the window has more panes than that, or
   when 8 are ticked.
3. **Folder** (optional): the folder the agent may read. It starts with the directory of the
   focused pane when that pane is on this computer. Leave it empty for a task without files.
4. **Task**: what the agent should find out. **Start** (or Enter) begins a run.

The panel names the panes of the run in chips (**Reach**, with the folder) and marks an ssh
host. With several panes each
proposed command is offered once for each pane ("For …:"), and the model hears how many
panes there are and which are remote, never their names.

A card at the top shows what the run does (waiting for the model, the model answers,
reading files, a command runs, waiting for you) and how many approvals wait, its requests
(at most 40), and about how many tokens went out and came back (four bytes count as one
token; the provider does not report them). It holds the red **Panic** button. While a command
runs beside the pane or in it, a strip under the card names the command, the pane, where it
runs and for how long, with **Cancel**. **Stop** ends the run at any time.

Every step shows in the panel's log, in compact cards:

- **Listed the folder**: how many files (the listing goes with the task; no content yet).
- **Read …**: a file the model asked for, how many of its bytes were sent, or why it was
  not read.
- **Sent … bytes to …**: each request, with its size.
- The model's answer.
- Each proposed command is an **approval card** with a chip for what the classifier made of
  it: **read** (only reads), **writes** (may change something) or **credential: denied**
  (never runs). **Run…** opens the approval dialog (**Alt+R**), **Edit** puts the command
  into the input line of its pane, never with Enter (**Alt+E**), **Deny** drops it
  (**Alt+D**). The keys act on the first command that waits and are named in the tooltips.
  A command that only reads runs by itself (unless the rights say otherwise); a command that
  names a credential is shown with the reason and cannot be run. A card of a live host says
  so. The octagon on an open card is the panic button.
- **Hint to the AI**: an [event hint](#events), in a muted line, when the hints are on.
- After a command ran: **Send output to the agent** sends what it printed; nothing is sent
  without this click (unless the command ran without the dialog, see [Rights](#rights)). The
  output is the command's block when the shell marks its commands (shell integration), else
  the pane's last 60 lines. The card folds open and shut with a click on its header.

While the agent waits for the next step you can write to it in the field (**Send**).

**Stop** cancels the request under way and every pending step, closes an open approval
dialog of the agent, ends the commands running beside the pane, and ends the agent's command if it still runs in the pane ("Stopped:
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
| **Read only** | The agent reads panes, files and the output you send. It runs nothing. |
| **Suggest** | Commands are shown with **Put into input**: into the input line of the focused pane, never with Enter. |
| **Run after approval** (default) | Commands that only read run by themselves; every other command runs after the approval dialog. |
| **Allow list** | As above, and a command that is word for word on the allow list of automatic runs (Settings → Snippets & automation → Rules → Automatic runs) runs without the dialog. |
| **Autonomous** | Every command runs without the dialog, redirections included. No time limit. |

A command that runs without the dialog also sends its output by itself, once the commands of
the answer have ended, in one message.

- **Reads free** is the default: a command that [only reads](#read-commands) needs no
  approval. An administrator can make it ask too (`ceiling = ["ai.agent.read=ask"]`, see
  [System policy](policy.md)); then every command asks, as in 2.x.
- **Allow list**: a command with `;`, `&`, `|`, `<`, `>`, `$`, a backquote, parentheses,
  braces, a backslash or a line break never matches, so an allowed command cannot carry
  another one.
- **Autonomous** is for a task you watch and trust, for example in a test environment.
  It is not offered until you switch on **Offer autonomous mode** (Settings → AI assistant
  → Rights & autonomous mode, `[agent] autonomous`, off by default). Then it is switched on only by you, for this window
  and this session: choose it, read the warning (what runs without asking, that there is no
  time limit, that live hosts still ask; **Cancel** has the focus, so Enter does not switch it
  on), click **Switch on**. It is never stored (a new start, a new window or a new run
  begins without it). While it is on, the window shows a red banner across the top
  (**AI autonomous**, since when, how long, **Panic**), the panel has a red frame and a chip
  with the time since it began, the status bar item turns red and the panes of the run show
  a red **AI autonomous** mark. It ends with **Stop**,
  **New run**, **Panic**, another choice of rights or a run that stops at one of its
  [limits](#limits). It still asks (the dialog) for:
  - a **live host** and a pane that takes part in a **broadcast**, every time;
  - a command after a possible [prompt injection](#prompt-injection);
  - a command that names a **credential**: it never runs, at no level.
- With `deny = ["rules.auto"]` in the system policy neither **Allow list** nor
  **Autonomous** is offered. `deny = ["ai.agent.autonomous"]` forbids autonomous mode alone
  (the agent then uses the next lower allowed level); the other levels can be forbidden the
  same way (see [System policy](policy.md#from-the-2x-keys-to-rules)).

## Tools

The providers speak plain chat, so the agent calls a tool with a code block of the language
`tool`, one JSON object per line (at most 8 calls per answer); a line that starts with the
call counts without the block, as models often leave it out. The panes are numbered 1 to 8
in the run, never by host name.

| Call | What it does |
|---|---|
| `read_pane` | Reads a pane of the run: the last lines (default 60, at most 400), the newest finished commands with their exit code, or the lines around a search text. At most 16 KiB come back, the end of the output. Secrets are masked like in every text sent to a provider. |
| `run` | Runs a command in one pane, in several (`"panes":[1,2]`) or in all of them. Every pane goes through its own rights and approval; a pane that fails (an ssh host without a shared connection, a time-out) never stops the others. At most 4 run at the same time. |
| `read_file` | Reads a text file on the host of a pane (its first 64 KiB), as the command `head -c 65536`: so it follows the same rules as every command, including the ban on credentials. |
| `plugin_data` | Reads text a plugin published for the agent (see [Plugin data](#plugin-data)). |
| `case_note` | Adds a note or evidence entry to the open [case file](case-file.md), written as "AI agent: …". At most 20 per run. The case file only grows: nothing is rewritten or deleted. |
| `write_runbook` | Proposes a [runbook](runbooks.md) (a title, up to 40 steps with a text and an optional command, up to 8 tags). The result is only a draft, see [Documentation from sessions](#documentation-from-sessions). |
| `write_host_note` | Proposes a note for one host (at most 4000 characters), by the number of a pane of the run or, if you named it, a host name. Also only a draft. |

Reading a pane marks it as watched: when new output appears there, the agent gets an
[event](#events). A tool that is refused tells the agent why. The `read` code block of
earlier versions (files of the chosen folder) and a command in a `sh` block work as before.

## Events

Between two answers the agent gets short hints that something happened in a pane it
reads: **a command finished** (with its exit code), **an error** (a failed command) or **new
output**. A hint holds no output, no command and no host name, so it cannot carry a secret
or an instruction. Hints of the same kind in a pane are merged, at most one message of at
most two lines goes out per five seconds, and a hint never starts a request by itself: it
rides on the next one. The agent reads the pane to learn more. The panel shows each hint in a
muted line. **Event hints** (Settings → AI assistant → Rights & autonomous mode, `[agent] hints`, on by default) switches
them off: nothing is shown and nothing goes to the model.

## Where commands run

Setting **Where the agent runs read commands** (Settings → AI assistant → Rights & autonomous
mode, `[agent] place` in `config.toml`):

- **Beside the pane** (default): a command that only reads runs as a separate process, and
  you see nothing typed in the pane.
  - On this computer: without a shell and without a terminal, in the pane's folder, with a
    cleaned environment (`TERM=dumb`; no variable of Patina's own reaches it; programs are looked up
    only in the absolute folders of `PATH`, never in the pane's folder). Pipes and
    `&&`, `||`, `;` are done by Patina. It ends after 30 seconds or 1 MiB of output.
  - On an ssh host: one more session of the connection Patina already shares for the pane
    (the one connection checks use). Nothing is installed on the host and no login of its
    own happens. Without Patina's shared connection (an ssh you typed yourself, a
    connection sharing that is off) the command is typed into the pane after your approval
    instead. The folder of a remote shell is not known: the command starts in the home
    folder, so use absolute paths.
- **In the pane**: every command is typed into the pane, where you see it, and you see its
  block as usual.

Commands that change something are always typed into the pane, after the approval dialog
(unless the rights say otherwise), whatever the setting says. The panel shows a command
that runs beside the pane as "running beside the pane".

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

## Panic

**Ctrl+Shift+Alt+S** (command `ai.panic`, **AI agent: panic**) works everywhere in Patina,
also with a dialog open or a text field in front. The same button, an octagon with the label
**Panic** in the danger colour, stands where you will look for it while the AI is active: in
the card at the top of the AI panel (always, while a run or autonomous mode is active), in
the autonomous banner, as an icon on an open approval card, in the status bar (the **AI
agent** item shows **AI active · Panic**, and is hidden while nothing runs; add or remove it in
customise mode) and in the command palette. It does five things at once:

1. cancels the request under way;
2. ends the commands running beside the pane (their processes are killed);
3. interrupts the command the agent typed into a pane, as **Stop** does (only one the agent
   started, never one of yours);
4. ends the run: nothing more is sent, open proposals and dialogs of the agent are dropped;
5. takes back every right: autonomous mode and the allow list are off, the level is **Run
   after approval**, and approvals or grants the agent had are forgotten.

It then shows a report in a card at the top of the AI panel that stays until you click
**Dismiss** (or start a new run): what ran, what was ended, what was dropped, and which
rights were taken back. The status bar item then reads **AI stopped · report** and opens the
panel. The request log gets a line with counts only. Entries the agent
already wrote to the case file stay (the case file only grows); the report says how many.
Without a run it only says so.

## The settings page

Settings → AI assistant → Rights & autonomous mode holds the agent's cards (they show
once a provider exists). The page is a [sensitive page](settings-pages.md): changes wait for
**Apply**, and each row has its **Reset**.

- **Providers**: each with a chip for its approval (**approved**, **not approved**, **not
  allowed by the system policy**), name and model, kind, address and where its key is kept
  (the system keyring; the key is never shown).
- **What the AI agent may do**: reading is free, writing and changing asks first,
  credentials are blocked. These are fixed by Patina; where the system policy changed one,
  the row carries a lock. **Offer autonomous mode** (`[agent] autonomous`, off by default) is
  the one choice; it does not switch autonomous mode on, only lets a window ask for it.
- **Where commands run**: **Beside the pane** (default) or **In the pane**, see [Where
  commands run](#where-commands-run) (`[agent] place`).
- **Reach and hints**: **Panes the AI may read at the start**, **This pane** (default) or
  **All panes** (`[agent] reach`; a panel starts with it, and can change it per run), and
  **Event hints** (`[agent] hints`).
- **When a session ends**: **Keep the conversation of an ended session**, **Never**, **Ask**
  (default) or **Always, into the case file** (`[agent] keep_history`), see [Session
  end](#session-end).
- **Plugin data**: the plugins whose published `ai.*` data the agent may read (`[agent]
  plugins`), see below.

## Documentation from sessions

The agent can turn what it found into a [runbook](runbooks.md) or a host note. Ask it in the
chat, or use one of the commands **AI agent: write a runbook from this session…**, **AI agent:
write a host note from this session…** (`ai.agent.runbook`, `ai.agent.hostnote`), or the same
two **from the case file…** (`ai.agent.runbook.case`, `ai.agent.hostnote.case`). The commands
need a live run that waits for you. The case file variant sends the latest entries of the
open case file (at most 24 KiB, 800 bytes each, secrets replaced) to the provider as data;
the run then counts as having seen the highest [classification level](ai-assistant.md#classification-levels).

The result is never written by itself. It appears as a **draft** card (a purple chip, the
status bar item and the card at the top of the panel count the drafts that wait) in the agent panel
with the title, the content and where it will go. You can edit the text (and the host of a
note), then **Save** or **Discard**. Only your click on Save writes anything; the model has no
way to do it.

- **Runbook**: saved as a new file in the `runbooks` folder beside the config file. The file
  name is made from the title. An existing file is never overwritten: Patina takes the next
  free name (`-2`, `-3`, …). A file Patina cannot read back as a runbook is not saved; an
  edit is checked the same way as a file of the folder.
- **Host note**: added as a new entry of the host info for one host, named "AI note: host".
  Entries are never changed. The model never hears host names: it names a pane, the draft
  shows that pane's real host, and you may change it (one plain host name, no pattern).
- **Secrets**: the draft text is cleaned of secrets (patterns for keys, tokens and
  passwords, and every value of the secrets vault) when it is made and again when it is
  saved, whatever the redaction setting says. The card says how many were replaced.
  Presentation mode masks the card like every other view.
- **Provenance**: the file starts with a visible line "Created with the AI assistant on
  (the date) from session (the id)." Nothing else about you is in it.
- **Commands**: a command in a runbook is text. Nothing is run when a draft is made or saved;
  running a step later goes through the normal rights and confirmation of the runbook.
- **Injection**: when the session saw a possible [prompt injection](#prompt-injection) before
  the draft, the card says so.
- **Limits**: at most 6 drafts wait at once and 10 are made per run; a document is at most 64
  KiB; a command with control or invisible characters is refused, not cleaned.

## Session end

A session is one run. Its **reach** is the set of panes the run was started for. The session
ends when:

- the last pane of that set is closed (closing them one by one, a tab, or a whole window all
  count; a pane in the set that is still open anywhere in Patina keeps the session alive),
- the window of the run is closed,
- **New run** or a new task replaces it,
- you use [panic](#panic), or
- Patina quits.

After the end only the request log line stays (purpose `session`, counts only). The
conversation is dropped from memory and the task text is wiped; the step log keeps the notes
of the agent's reports, nothing that could run.

What happens with the conversation is the setting **Keep the conversation of an ended
session** (`[agent] keep_history`):

| Value | Effect |
|---|---|
| `off` | Nothing is kept. |
| `ask` (default) | A notice asks **Save this session to the case file?** with **Save** and **Discard**. Without an open case file nothing can be kept and nothing is asked. |
| `case` | A redacted transcript is appended to the open case file as one entry, at most 64 KiB (the first message and the newest ones that fit). |

The transcript is cleaned of secrets like a draft, and starts with the provenance line. A
session that had no answer from the model has nothing to keep.

**Quitting** never waits on this. With `ask`, a case file open and a conversation waiting,
Patina asks once before it closes (**Discard** is the first button, the default, and Esc),
and quits whichever you press. Quit by a signal asks nothing and discards. There is no timeout.
Unsaved drafts are dropped silently at quit; they only lived in memory.

Panic ends the session by the same path, so the setting applies after a panic as well.

## Plugin data

A plugin can publish text for the agent under a name that starts with `ai.` (for example
`ai.status`) with the publish call of the plugin API; names without that prefix stay
private to the plugin. The agent reads it only for plugins you list in Settings → AI
assistant → Rights & autonomous mode (`[agent] plugins` in `config.toml`; empty by default), only
through the `plugin_data` tool, and only text: a plugin gets no other access. At most 16
plugins, 16 topics each, 8 KiB per topic, kept in memory until Patina ends. Text of a plugin
has no [classification level](ai-assistant.md#classification-levels), so a run that read
it counts as the highest level. Plugin data is untrusted like every output.

## Read commands

A command is a read command only when Patina understands **all** of it; in doubt it
counts as a command that changes something and asks. The check is a parser, not a pattern:
the line is split into words the way a POSIX shell does, every program has a list of options
that cannot write or run something, and what runs is exactly what was checked (on this
computer without any shell; in a pane as a canonical line with `command` in front, so an
alias of the pane's shell does not apply).

- Programs: `ls`, `cat`, `zcat`, `head`, `tail`, `grep`, `egrep`, `fgrep`, `find`, `stat`,
  `df`, `du`, `free`, `ps`, `uptime`, `uname`, `id`, `whoami`, `hostname`, `date`, `wc`,
  `sort`, `uniq`, `cut`, `tr`, `lsblk`, `findmnt`, `lscpu`, `pwd`, `echo`, `journalctl`,
  `systemctl`, `ip`, `ss`, `git` (`status`, `log`, `diff`, `show`, `branch` to list,
  `rev-parse`, `ls-files`, `describe`, `shortlog`) and `kubectl` (`get`, `describe`, `logs`
  and the like, never secrets). By bare name only (no path), never with `sudo`, `su` or
  `doas`; `sed`, `awk`, `xargs`, `env`, `tee` and every program not on the list are commands
  that change something.
- Options: `find` without `-exec`, `-ok`, `-delete` or `-fprint…`; `sort` without `-o` or
  `--compress-program`; `uniq` with one file only; `date` and `hostname` only to show;
  `journalctl --no-pager` without `--vacuum-…`, `--rotate`, `--flush` and the like;
  `systemctl --no-pager` only with `status`, `is-active`, `is-enabled`, `is-failed`,
  `list-units`, `list-unit-files`, `list-timers` or `show`; `ip` only to show addresses,
  routes, rules, links and neighbours; `ss` only with its listing flags; `git` without the
  options that write a file or run a program (`--output`, `--ext-diff`, `--textconv`, …),
  with a pager, submodule recursion and the like switched off; on this computer a repository
  whose own configuration names a clean or smudge filter runs nothing (git would run that
  program for `git status` and `git diff`). Abbreviated long options do not count.
- Devices: no path with a `dev` segment (`/dev/…`), no glob whose folder part could match
  it. In a pane on this computer whose shell is in `/dev` or below, a command with operands
  is a command that changes something.
- The line: one line of at most 1000 characters without tabs, control or invisible
  characters; no redirections (`<`, `>`, here-documents), no `$`, backquotes, `!` or
  backslashes (not even in quotes: csh, tcsh and fish read some of them there), no `&`,
  parentheses, braces, comments, unquoted `*`, `?`, `[` or `~`, no variable assignments.
  Pipes only between allowed programs; `;`, `&&` and `||` only when every part is allowed.
  Quote patterns (`find . -name '*.log'`).
- **Credentials never run, at any level**: a word that names `~/.ssh`, `.gnupg`, `.aws`,
  `.kube`, a `.kdbx` file, a token or key file (`id_*`, `.env`, `.netrc`, …), shell histories
  (`*_history`), the folders of `gh`, `rclone`, `gcloud` and browsers, WireGuard, OpenVPN and
  saved Wi-Fi connections, keyrings, Terraform state, `/proc/*/environ`,
  or the folders of Patina itself (its configuration, secrets, rights and logs) refuses the
  command, `cat` included and also in autonomous mode. On this computer every word is
  resolved against the pane's folder and its links are followed before it is checked again,
  so a relative path or a link to a key is no way around it. On an ssh host the links are
  resolved by the host's own `readlink -f` in one more read-only call over the same channel
  before the command runs (a host without `readlink -f` cannot be asked).

The check runs when the model proposes a command and again right before it runs.
A command with letters beyond ASCII (such as `grep 'Prüfung'`) only goes to a shell that takes
pasted text as it is (bracketed paste: bash 5.1 and later, zsh, fish); an older shell in a C
locale could read those bytes as editing keys, so the step says so and nothing is sent.

## Limits

- At most 40 requests per run, 8 files per round, 40 files and 256 KiB of file content per
  run (the folder reads). Files up to 16 KiB are sent whole, larger ones as their first and
  last 8 KiB. The output of a command is sent up to its last 16 KiB.
- The listing holds up to 400 files, three folder levels deep.
- The check knows the programs, not the host: an alias or a changed program on the host is
  not seen (a command beside the pane is not affected by an alias).
- A symbolic link to a device, or the working directory of a shell on another host (Patina
  only knows it for panes on this computer), cannot be seen by the check.
- In autonomous mode a command with a shell trick that hides a credential's name (a name
  built from parts by a program the agent writes, for instance) cannot be told from any
  other command. Use autonomous mode only where nothing secret is within reach of the
  account, or forbid it by policy.

## Security

- Reading: Patina reads the files of the chosen folder itself, only inside it. Paths with
  `..`, absolute paths and hidden names (`.ssh`, `.env`, `.git`) are refused. The folder is
  opened once and every path is resolved inside it part by part without following symbolic
  links (`openat` with `O_NOFOLLOW`), so a link is never followed, also not one swapped in
  while the agent reads. A folder or file whose name is a credential by the rules of the
  commands (`id_rsa`, `*.pem`, `credentials.json`, `secrets/`, Patina's own folders) is not
  listed and not read. Only regular files are opened, never devices, sockets or pipes;
  binary files are not sent. The folder cannot be `/`. Listing and reading run in the
  background, never in the window's own thread. Files elsewhere (`read_file`) are read as
  commands, so the command rules apply.
- What leaves the computer: the task, the folder's path and listing, the files the model
  asked for (within the limits), what the agent read from the panes, your messages and the
  output of commands. Secrets in it are masked as in the chat. Every request goes
  through the same approval of providers as the chat and gets a line in the request log
  (purpose `agent`, sizes only; `exec` and `panic` lines hold counts, never text). The host
  name of the pane is not sent, only whether it is local or remote.
- Documents: drafts from [sessions](#documentation-from-sessions) are inert until you press
  Save, are written as new files or entries only, never overwrite, are cleaned of secrets
  twice and are size capped. The history of an ended session is dropped from memory unless
  you chose to keep it, and then only in the case file, redacted.
- Commands: a command that changes something never runs without the approval dialog unless
  you chose **Allow list** (word for word) or **Autonomous**; the agent installs nothing on
  a host. A live host always asks.
- With [classification levels](ai-assistant.md#classification-levels) on, a run counts its
  panes' levels, and for every output sent the level the pane had when the command ended (also
  after the pane left that host); a run with a folder, or with plugin data, counts as the
  highest level and only goes to a provider of the highest level; otherwise the step log says
  why.
