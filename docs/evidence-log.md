# Evidence log

The evidence log writes what one pane shows to a file on your computer: the
commands with their exit code and duration, their output, and who and where
(host, user, pane), each line with its time in UTC. It is meant as a record of
work on servers (changes, incidents, audits). It never records keystrokes, it
is only written locally, and nothing of it goes anywhere unless you export it.

## Start and stop

- Right-click a pane and choose **Start evidence log**, press
  **Ctrl+Shift+Alt+L**, or run "Start evidence log" from the
  [command palette](command-palette.md). A red **REC** pill appears on the pane;
  click it, choose **Stop evidence log** or press the shortcut again to stop.
  Patina says where the file goes when the log starts.
- The log also ends when the pane or tab closes, when its program ends and when
  Patina quits. It is per pane, is not part of broadcast and is not restored
  with the session. Consoles of SSH tunnels are never recorded.
- **Start automatically for hosts** (Settings → Terminal → Evidence log, or
  `[recording] auto_hosts`): host patterns separated by commas, as for live
  hosts (`*-live-*, db-?`). A pane connected to a matching host starts its log
  by itself, once per session: not again after you stopped it, again after a
  reconnect. Empty (the default): never.
- An administrator can switch evidence logs off for everyone with the
  [system policy](policy.md#from-the-2x-keys-to-rules) (`[recording] enabled = false`).
  Logs written before stay where they are and can still be read.

## What is in it

- With the [shell integration](command-blocks.md) (bash, zsh, fish): each
  command as Patina read it from the screen when it started, its output, and
  its exit code and duration when it ends. The prompt itself is not written;
  the `user@host` in it becomes a context record when it changes. Output that
  comes while the prompt waits (a background job) is written as output, and so
  is everything after a prompt of a shell whose integration sends only part of
  the marks.
- Without it (ssh into a server, other shells): every output line, prompt lines
  included. A line that looks like a `user@host` prompt updates the host and
  user.
- Full-screen programs (vim, htop, ...): one note per switch, nothing of their
  screen.
- Passwords: a program that reads a password without echo prints nothing, so
  nothing is written. When a remote host echoes the input after a line that
  asks for a password (`Password:`, `[sudo] password for ...:`, `Enter
  passphrase ...:`), the rest of that line is left out and a note says so.
- Old content shown again is not written: the screen of a [tmux](tmux.md)
  pane as it was when Patina attached, and the kept output of a
  [persistent session](persistent-sessions.md) when it comes back. Only what
  comes after it is new output.
- Very long lines are split into pieces of 8 KiB.
- Secrets that are shown on the screen (a `cat` of a key file, a token in
  output) are in the log. Keep the files private, as they are by default.

## The file

Logs go to `$XDG_DOCUMENTS_DIR/patina-protokolle` (from the environment, else
`user-dirs.dirs`, else `~/Documents`), or to the folder set under **Settings →
Terminal**, "Advanced" (`[recording] folder`, an absolute path or one starting
with `~/`). The folder is created with mode 700, files have mode 600.
A symbolic link or a folder of another user is refused; if other users have
rights on it, Patina sets it to 700 when a log starts and says so. Names look
like `<pane or host>-<YYYYmmdd-HHMMSS>.log` (UTC); a file is never overwritten
and a symbolic link in its place is never followed.

The format is plain UTF-8 text, one record per line:

```text
# Patina evidence log 1
# Started: 2026-12-25T09:59:58.000Z
# Pane: web-1
# Host: db-live-1.example.com
# User: root
# Patina: 2.0.0
2026-12-25T10:00:01.123Z $ ls -la /etc
2026-12-25T10:00:01.130Z | total 120
2026-12-25T10:00:01.300Z = 0 177
2026-12-25T10:00:09.500Z @ host db-live-2
2026-12-25T10:00:15.000Z ! input at a password prompt not recorded
# Ended: 2026-12-25T10:01:00.000Z
```

| Kind | Meaning |
|------|---------|
| `$`  | A command started (first line) |
| `>`  | A further line of the same command |
| `\|` | A line of output |
| `+`  | More of the previous output line (it was longer than 8 KiB) |
| `=`  | The command ended: exit code and milliseconds (`-` if unknown) |
| `@`  | The host, user or pane changed (`host`, `user` or `pane` and the value) |
| `!`  | A note: a full-screen program, a left-out password input, a [runbook](runbooks.md) step sent, why the log stopped early |

Times never go back: if the clock does, the last time is kept. Texts hold no
control characters other than tab and no characters that reorder text. The
output is written by a separate thread, so a slow disk never stalls the
terminal; if the disk fills up, the log stops with a notice.

**Delete evidence logs after** (Settings → Terminal, "Advanced";
`[recording] keep_days`, off by default): at start and then once a
day, logs in the folder that were last written longer ago are deleted. Only
files with a log's name that start with an evidence log's first line (or are
empty), never links, other files or running logs.

Plain output logs of Patina 0.12 and older stay readable: they are listed as "Older
format" and exported without times.

## Finding logs

**Evidence logs…** (command palette, or **Show evidence logs…** in Settings →
Terminal) lists the logs in the folder, newest first, with pane, host, user,
period and size; a running log is marked. Search by text and by host, and limit
the list to the last 24 hours, 7 or 30 days or to days you type (UTC). The
files are only read, never changed; at most 64 MiB of a log are read, and a
search stops after 1 GB of logs.

**Open** shows a log in a new pane. Patina writes a temporary copy of it (mode
600, in `$XDG_RUNTIME_DIR/patina/scrollback`) and opens only that copy, in
`$EDITOR` if it is set, else in `less` (the same order as "Open scrollback in a
new pane"), started directly, never through a shell. The original log is never
opened, neither by `$EDITOR` nor by `less`: changes saved in the editor go to
the copy, which is deleted when that pane closes.

## Export

**Export…** on a log: the whole log or chosen commands (and the output between
them; a log with more than 200 parts is exported whole), as **Markdown** (a short header, one heading per command, the lines in
code blocks) or **Text**, optionally with the time on every line. The header
names host, user, pane, the period in UTC and the Patina version (both versions
if the log was written by another one); for chosen commands only the hosts and
users of those. The words are in the language of the
interface; the texts of the log stay as they are.

**Copy to clipboard** (up to 10 MB) or **Save to file**: a new file
`<pane or host>-evidence-<YYYYmmdd-HHMMSS>.md` (or `.txt`) with mode 600 in the
log folder, never overwriting one. When the chosen redaction would change that
name (a host or user in it), the file is called `log-evidence-...` instead. The preview shows the first 500 lines of
exactly what is copied or saved.

The export view shows only what the export shows: the preview, the commands in
the list to choose from and the log's name in the title come from the same
redaction as the export, with the categories ticked now. Their placeholders
(`[SECRET]`, `[HOST-1]`, ...) are marked in the redaction colour, so you see
what was replaced; a command reads in the list exactly as in the export. While
a newly ticked category is still being applied, the list shows `…` for the
commands, never the text before. When the log is named after its host and
host names are ticked, the title shows `log-<time>.log`, as the saved file is
called.

**Show original briefly** (only when something is ticked) shows the preview,
the commands and the name without redaction for as long as you hold it: with
the mouse until you let go or leave the button, with Space or Enter until you
let go of the key or press another one; also when the window loses the focus
or the view closes. It is off whenever the export opens, it is never saved,
and it never changes what is copied or saved: the export stays redacted.

### Redaction

Redaction applies to the export only; the log file stays unchanged.

| Category | Finds | Replaced by |
|----------|-------|-------------|
| IP addresses | IPv4 and IPv6 addresses (not times like `10:30:00`) | `[IP-1]`, `[IP-2]`, ... |
| Host names | the hosts the log names, names like `db.example.com` | `[HOST-1]`, ... |
| User names | the users the log names, `user@host`, `/home/user`, `~user` (never `root`) | `[USER-1]`, ... |
| Tokens and passwords | `password=…`, `token: …` (also `DB_PASSWORD=…`, `AWS_SECRET_ACCESS_KEY=…`, JSON `"password": "…"`), `--password …`, `--token …`, `mysql -p…`, `sshpass -p …`, `curl -u user:…`, an echoed `password for user: …`, `Authorization:` and `Bearer` values, passwords in URLs, typical API tokens (GitHub, GitLab, AWS, Slack, Google, Stripe, npm, JWT), password hashes, private keys (also inside one line of JSON, or behind the line numbers or file names of `cat -n`, `grep -n` and the like) | `[SECRET]` |
| E-mail addresses | `name@example.com` | `[EMAIL-1]`, ... |
| Own patterns | your regular expressions (Settings → Terminal → Evidence log, one per line, at most 16; no look-around, no backreferences: a pattern that cannot be used is skipped, and a notice says so) | `[REDACTED]` |

The same value gets the same number in one export, so a reader can still follow
"the same host". Overlapping finds are merged, so nothing of a find is left.
The patterns run on the linear engine of the [rules](rules.md) with a time
limit per line; a line that takes too long, or in which one pattern finds more
than 4096 places, is replaced whole by `[REDACTED]`.
Redaction finds typical patterns only: check the preview before you pass an
export on. **Redact by default** (Settings → Terminal → Evidence log;
`[recording] redact`, tokens and passwords by default) chooses what is ticked
when an export opens.

### Copy block as evidence

In the menu of a [command block](command-blocks.md) (or "Command block: copy as
evidence" in the palette): the command and its output as Markdown with the
short header, redacted with the default choice, to the clipboard (a longer
output is cut so that the whole block fits the clipboard's 10 MB). It works
without a running log. Host and user are the ones the block's own prompt shows
(else, in a pane opened for a host whose prompts show none, that host); without
either they are left out rather than guessed from a later prompt.

## Settings and config

```toml
[recording]
folder = ""            # empty: $XDG_DOCUMENTS_DIR/patina-protokolle; or an absolute path / ~/...
keep_days = 0          # delete logs older than this many days; 0 = never (0 to 3650)
auto_hosts = ""        # host patterns that start the log by themselves; empty = never
redact = ["secret"]    # ticked in the export: ip, host, user, secret, email, custom
redact_patterns = []   # own regular expressions, at most 16
```

## Limits

- An evidence log is not tamper-evident: it is plain text you can edit, and
  any program can print shell-integration marks and so fake command records. It
  is a record of what the terminal showed.
- Host and user are best effort (the pane's connection and what prompts show).
- Redaction finds typical patterns only; the preview is the check.
- An ssh typed into a shell starts an automatic log when Patina sees the
  connection or the prompt, a moment after it began; host panes start with the
  connection.
- Nothing recorded is written to `patina.log` or sent anywhere.

## Switching it off

The evidence log belongs to the module "Case file" (Settings → Plugins & modules → Modules). Switched off, running logs
are finished and kept, a new one cannot be started (not by hand, not by the automatic start for hosts)
and old logs are no longer cleaned up. The logs on disk stay. See [Case files](case-file.md) and
[Modules](modules.md).
