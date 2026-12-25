# Recording output

Right-click a pane and choose **Record output** (or run "Record output" from
the [command palette](command-palette.md)) to write what the pane shows to a text
file. A red **REC** pill appears on the pane; click it, or choose **Stop
recording**, to end the recording. Recording is per pane, never starts by
itself, is not part of broadcast and is not restored with the session.

* The file is plain text: colours, cursor movement, window titles, links and
  other escape sequences are removed. A lone carriage return restarts the line
  (a progress bar leaves its last state), backspace deletes, tabs stay, other
  control characters and text-direction controls are dropped.
* It is a transcript of the **output**. What you type appears where the shell
  echoes it; a password typed at a prompt that does not echo is not recorded.
  The log can still contain sensitive data (typed commands, secrets shown on
  screen). Patina says so when a recording starts. Keep the files private, as
  they are by default.
* While a full-screen program (vim, htop, ...) has the screen, nothing is
  recorded; one line, `[full-screen program: output not recorded]`, marks each
  switch.
* The file starts with `# Patina output log`, the pane name or host as shown,
  the start time (local time with its offset from UTC, e.g.
  `2026-12-23T05:26:40+01:00`) and the Patina version, and ends with
  `# Recording ended <time>`. Names look like `<pane or host>-<YYYYmmdd-HHMMSS>.log`
  (UTC; the name is reduced to letters, digits, `.`, `_` and `-`). A file is
  never overwritten and a symbolic link in its place is never followed: a
  taken name gets a number.
* Folder: `$XDG_DOCUMENTS_DIR/patina-protokolle` (from the environment, else
  `user-dirs.dirs`, else `~/Documents`); change it under **Settings, Terminal,
  Recording** or with `[recording] folder = "/path"` (an absolute path or one
  starting with `~/`; a relative one is refused and the default is used). The
  folder is created with mode 700, files have mode 600. The folder must be a
  real folder of yours: a symbolic link or a folder of another user is refused;
  if other users have rights on it, Patina sets it to 700 and says so.
* The output is written by a separate thread, so a slow disk never stalls the
  terminal. Each burst of output is handed to the system at once, so little is
  lost even if Patina is killed. If the disk fills up or cannot keep up, the
  recording stops with a notice; the pane is not affected. Files are finished
  (and synced to the disk) when you stop, when the pane or tab closes, when the
  process ends and when Patina quits or is ended with SIGTERM or SIGHUP; on
  quit Patina waits up to 5 seconds for a slow disk.
* Old recordings can be deleted automatically: **Delete recordings after** (or
  `[recording] keep_days = 30`), off by default. At start and then once a day,
  files in the recording folder that were last written longer ago are deleted.
  A changed value is only used once the settings are closed and it has held
  for 30 seconds, so the values on the way (Off → 1 → 2 → … → 30 days) delete
  nothing. Only regular files with a recording's name
  (`<name>-<YYYYmmdd-HHMMSS>.log`) are touched, never links, other files or
  running recordings.
* Nothing recorded is written to `patina.log` or sent anywhere.

## Bookmarks and the scrollback

- **Ctrl+Shift+K** sets or removes a bookmark on the line where the selection
  starts (else the top visible line when scrolled back, else the cursor line;
  in the context menu: the clicked line). **Alt+PageUp / PageDown** jump between
  them, the palette lists them. A bookmark is a thin copper bar at the right
  edge and goes with its line (out of the history, `clear`, reset, reflow, a new
  session of a host pane). Main screen only; without bookmarks the keys go to
  the program.
- "Save scrollback to a file" (palette, context menu) writes the pane's
  scrollback to the recording folder as `<pane>-scrollback-<date-time>.txt`
  (mode 600). It may hold passwords or other secrets you typed or saw.
- "Open scrollback in a new pane" opens it in `$EDITOR` (or `less`), started
  directly, never through a shell. The temporary copy (mode 600, in
  `$XDG_RUNTIME_DIR/patina/scrollback`) is deleted when that pane closes, when
  Patina quits and, after a crash, at the next start.
