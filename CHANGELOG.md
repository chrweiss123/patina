# Changelog

All notable changes to Patina are listed here, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the version numbers
follow [Semantic Versioning](https://semver.org/).

Patina shows the entries of a new version once after an update ("What's new",
also available from the command palette). The file is built into the program;
nothing is fetched from the network.

## [0.7.1] - 2026-12-22

### Added

- The context menu opens from the keyboard: the Menu key or Shift+F10 (new rebindable shortcut `context_menu`) shows it at the text cursor (above the cursor line when there is no room below), or in the middle of the pane when the cursor is hidden. The same key closes it again. If your own shortcuts already use Shift+F10, they keep it and only the Menu key opens the menu.
- Icon-only buttons (header bar, tabs, search bar, dialogs, settings) show a short tooltip with their name and keyboard shortcut, in English and German; rebound shortcuts show the new keys.

### Changed

- The `user@host` in the prompt is bold coloured text instead of a pill (verdigris, copper for root, red for live hosts; verdigris turns grey while its command runs), with at least 4.5:1 contrast on every scheme. The pill in the pane's header stays. The setting is now called "Highlight user@host in the prompt".

### Fixed

- A prompt of several rows, or one with a long typed command, keeps its highlighted `user@host` when the window is resized, instead of only at the next prompt.
- Without shell integration, text left on the row before a bare `$` prompt no longer counts as `user@host` (best effort: output and a prompt that arrive at once still read as one prompt).
- bash: the shell integration's marks survive `source ~/.bashrc` (bash 5.1 or newer), also when it sets `PS0`, and sourcing the integration again no longer adds its hooks twice.
- The "Open hosts" dialog keeps what you typed when a close question (window, protected tab) comes up in the meantime, and the keyboard focus goes back to the field or button it was on.
- A close question no longer leaves the keys in the broadcast input line, the search bar or a name field: the Enter that answers it no longer sends the half-typed input line to all panes.
- "Copy" is greyed out, and the copy shortcut does nothing, when the selection holds only empty cells or spaces; copy-on-select leaves the clipboard alone for such a selection too.
- Tooltips of the header buttons no longer show on top of an open context, tab or profile menu.

## [0.7.0] - 2026-12-22

### Added

- Tabs can be renamed inline by double click, from the tab menu or with Ctrl+F2; Enter or leaving the field saves, Esc cancels and an empty name brings the automatic title back.
- Right click on a tab opens a tab menu: rename, colour, pin, protect, duplicate, close others, close to the right and close, with their shortcuts. The same actions are in the command palette.
- Pinned tabs stay narrow at the left (status dot and name), have no close button and only move among each other.
- Protected tabs show a lock and ask before they close: from the menu, by shortcut, when their last shell exits (Keep starts a new shell in the same folder) and when the window closes. When several protected shells end, one question asks about all of them.
- Duplicating a tab copies its layout, folders, profiles and names; host panes start disconnected.
- Saved layouts: save the current tab or the whole window under a name ("Save tab as layout…", "Save window as layout…" in the command palette) and open it again from the palette or the menu at "+". A layout keeps tabs, splits with their ratios, working folders, profiles, pane names and the tab's name, colour, pinned and protected state; host panes keep only host, user and ssh/tsh and open disconnected, nothing connects by itself. Pinned tabs of a layout join the pinned tabs at the left. With "Both", the start layout's tabs are left out of the saved session only while that layout is still the start layout, so deleting or switching it never loses them; changes in those tabs are not kept across restarts (the Layouts page says so).
- Settings › Layouts: rename and delete layouts, choose a start layout and what the first window opens at start: the last session (default), the start layout, or both (the start layout, then the rest of the session). Layouts live in `layouts.toml` next to the config (mode 600, written atomically, size-capped, backed up as `layouts.toml.bak` before a rewrite that would lose something).
- The `user@host` of the newest prompt gets a pill behind it in the terminal (verdigris; copper for root; red for live hosts and in every pane opened as a live host) and is shown in the pane's header next to its name. It follows `sudo -i`, `su`, ssh hops and `exit`. With shell integration the prompt is known exactly, and it only counts while the cursor waits at it, so marks in output cannot fake it. Elsewhere only the cursor's line is read, left of the cursor, when it ends there like a prompt (`[user@host dir]$`, `user@host:dir$`, `user@host dir #`), so output never matches. While a command runs the label may be out of date: verdigris turns grey (copper and red stay). Output can only colour it, never trigger anything. Red after a typed `ssh` is a colour only; the confirmation before dangerous commands applies to panes opened as live hosts. Switch it off under Settings › Terminal (`[terminal] highlight_user_host`).
- The menu at "+" scrolls with the mouse wheel and shows a scroll bar when it has more than 12 rows.
- New rebindable shortcuts: `rename_tab` (Ctrl+F2) and `close_tab` (Ctrl+F4).
- New fuzz targets for `layouts.toml` and the prompt detection.

### Changed

- Dragging a tab shows it: the tab lifts and follows the pointer, a mark shows where it lands and the other tabs slide aside. Esc cancels.
- Tab name, colour, pinned and protected state are saved with the session.

### Fixed

- Switching to another app no longer animates anything in Patina: tab hover changes are instant while the window has no focus and right after a focus change.

## [0.6.1] - 2026-12-22

### Added

- Interface size can be typed: the value between − and + is a text field (70–200 %). It applies on Enter or when you leave the field; an invalid value or Esc brings back the old one.
- `SECURITY.md`: how to report a vulnerability privately, which checks run and how to verify the signed releases. The README has a short section "How Patina is built".
- More checks in CI: clippy and rustfmt; cargo-deny (licences compatible with GPL-3.0-or-later, crates.io as the only source, known vulnerabilities, unsound, unmaintained and yanked crates) and cargo-audit, also in a weekly run; fuzzing of the parsers for program output (including OSC 8, OSC 52, OSC 133 and titles), the config, session, hosts, snippets and theme files, the pasted host list, the link guard and shortcuts. A release is only published when all of them pass.

### Changed

- Maximise a pane and bring the others back is now Ctrl+Shift+X (was Ctrl+Shift+Z). Configs that kept the default switch on their own; a shortcut you set yourself stays. If you had given Ctrl+Shift+X to another action, that stays and maximising keeps Ctrl+Shift+Z.
- Holding a shortcut down acts once. Only step-like actions repeat: switching and moving tabs and panes, word steps, zoom in and out and prompt jumps.
- Only the first Patina window restores and saves the session (lock file `session.json.lock`). A second window opens a fresh tab and leaves the saved session alone.
- Saving the host lists keeps a copy as `hosts.toml.bak` first when the file has content Patina cannot keep (comments, unknown keys or tables, lists without a name or with a duplicate name). Saving the settings also keeps `config.toml.bak` when the file has comments of your own.
- Holding Ctrl over a plain address shows its real target at the bottom of the pane, as for program links. Search no longer finds text that is hidden on screen.
- Patina no longer wakes up every 3 seconds when there is nothing to do; a terminal whose reader stops is detected right away.
- "Follow system" asks the desktop the same way everywhere: the desktop portal first, then gsettings.
- Search during heavy output no longer waits for the terminal when no new scan is due, and redrawing text makes fewer copies.
- The settings pages for hosts, profiles and snippets save edits with the same short delay; the profile list can be walked with the arrow keys, and the hosts page asks before deleting with [Cancel, Delete] like the other pages.

### Fixed

- "Follow system" switches the colours as soon as the desktop changes its colour scheme (this took up to about 30 seconds). Patina listens to the desktop portal's change signal and only asks every 30 seconds where no portal is available. It also follows a change of the GTK theme while the desktop reports no light or dark preference. This also applies to profiles whose colour scheme is "System".
- Esc in the interface size field throws away the typed number; after a click elsewhere a single Esc closes the dialog. Zooming no longer throws away a number typed into that field.
- Shortcut notices (unknown action, invalid, reserved or duplicate shortcut) follow the interface language.
- Saving snippets no longer overwrites a hand edit made since the last load; the file is reloaded and you are asked to repeat the change.
- A recording left open by an ended connection is finished properly when the pane reconnects, and a recording's write failure can no longer affect the next recording in the same pane.
- Shell marks (OSC 133) inside a synchronized update are ignored instead of landing on the wrong line.
- Programs that ask for focus reports (mode 1004) get them for every focus change.
- Window and tab titles set by programs, pane names and notices no longer keep characters that reverse or hide text (bidi controls, zero-width characters).
- Helper programs (gdbus, gsettings, tsh) can no longer stall Patina when they print a lot; they are stopped after a time or size limit.
- Link texts shorter than three characters no longer crash the shortening helper behind the link preview (found by fuzzing).

### Security

- Shell integration only uses folders that are yours and that nobody else can write to (the runtime folder must be private); otherwise it falls back to the state folder, or the shell starts without integration. Before, another local user who could create `$XDG_RUNTIME_DIR` could swap the generated scripts.
- Self-update runs `pkexec`, `apt` and `dnf` by absolute path, so a program placed earlier in `PATH` cannot get root rights when you type the password.
- Links from programs: a text cut into several links, text glued to a link (`paypal` + `.com`), hidden text and characters that look like a full stop no longer get past the "Open anyway?" question.
- Plain addresses: hidden text ends an address, so an invisible prefix or suffix is not opened; an address with a user name or a non-ASCII host asks first, like program links. Links whose host contains characters that cannot be part of a host name are not clickable.
- URLs are handed to the browser with the user name, host and port unchanged and with characters that a shell would read into path, query and fragment percent-encoded. Copy command and Copy output leave out hidden text.
- Shells get empty `WINDOWID` and `ALACRITTY_WINDOW_ID` instead of values that pointed at the wrong window.
- The small files Patina reads (session, host lists and history, "what's new", crash reports, recordings, config, snippets) refuse FIFOs, devices and other non-regular files without blocking, and all state files go through one atomic, private writer that also checks the state folder.

## [0.6.0] - 2026-12-22

### Added

- A completely new look: floating rounded panes, a header bar with tabs that carry a status dot, round window buttons, name and status pills on the panes, and restyled dialogs, menus and bars. All of it follows Patina Dark and Patina Light.
- Inter is the interface font and JetBrains Mono the new default terminal font (DejaVu Sans Mono stays selectable). Both are bundled.
- A new settings dialog with a sidebar, section headings, colour scheme preview cards, steppers and switches. Every page, including hosts and broadcast, uses it.
- Subtle animations (about 150 ms) for dialogs, menus and tabs. They can be switched off under Settings › General, and they stay off when the desktop has animations turned off.
- "Interface size" (70–200 %) under Appearance: scales the whole interface, independent of the terminal zoom.
- Programs in the terminal now receive mouse clicks, drags and wheel movements (mouse modes 1000, 1002, 1003 and 1006), so editors, `htop`, `tmux` and the like can be used with the mouse. Hold Shift to select text as usual. The application keypad and focus reports are supported as well.
- Command blocks: with shell integration (bash, zsh and fish; switch on under Settings › Terminal) Patina marks where each command starts, shows whether it succeeded or failed and how long long-running commands took. Ctrl+Shift+Up and Ctrl+Shift+Down jump between prompts. Clicking the marker offers to copy the command, copy its output or select the output.
- Command palette (Ctrl+Shift+P): search every action, settings page, open tab and saved host list, with the shortcut shown next to it.
- Maximise a pane (Ctrl+Shift+Z) and bring the others back with the same key or the "maximised" pill.
- Move panes by dragging their name to the left, right, top, bottom or centre (swap) of another pane. From the keyboard: Ctrl+Shift+Alt+arrow keys.
- Desktop notification when a long command finishes while its pane is out of sight or the window is not focused. It shows the program name and exit code only, never arguments or output. Configure it under Settings › Terminal (default: commands longer than 10 seconds). Background tabs get a marker for finished commands.
- Crash reports (`crash-<time>.txt`) and a rotating log file (`patina.log`) in the state folder, both readable by you only. A hint with the path appears on the next start after a crash. The log level can be set under Settings › General or with `PATINA_LOG`.
- Everything can be used with the keyboard: Tab, Shift+Tab, the arrow keys, Enter, Space and Esc work in all dialogs, menus and bars, with a visible focus ring. Ctrl+Shift+N moves the focus to the bars at the top.
- "What's new": after an update this card shows what changed; open it again any time from the command palette.
- Profiles: a profile bundles a shell with arguments, a start directory, a colour scheme for the terminal text area and environment variables. Manage them under Settings › Profiles (stored as `[[profile]]` in the config file), open a tab with one from the arrow next to "+" or the command palette, and choose which one new tabs (Ctrl+Shift+T) use. The session remembers the profile of each pane. Do not put secrets into a profile: they are stored in plain text.
- Record output: right-click a pane (or use the command palette) and choose "Record output" to save what the pane prints to a plain-text file, without colours or other escape sequences. A "REC" pill marks the pane; click it to stop. The folder defaults to `patina-protokolle` in your documents folder and can be changed under Settings › Terminal. Files are private (mode 600). The log can contain sensitive data, and Patina says so when it starts.
- Snippets: your own commands or text pieces with a name, optional `{{placeholders}}` (a small input card asks for the values) and an optional "Send Enter". Insert one with Ctrl+Shift+S, the context menu entry "Snippets…" or the command palette; manage them under Settings › Snippets (stored in `snippets.toml`, separate from the config file). Do not put secrets into a snippet: they are stored in plain text.
- Links that programs send (OSC 8) are underlined subtly. Hover one to see where it really leads, at the bottom edge of the pane; Ctrl+click opens it. Only `http` and `https` links count, everything else stays plain text.
- Programs started in a pane see `TERM_PROGRAM=patina`, so shell prompts and scripts can tell they run in Patina.
- Five more colour schemes: Blue White and Paper (light), Deep Blue, Graphite and High Contrast (dark), each with all 16 terminal colours and every interface colour, and a contrast of at least 4.5:1 for text (High Contrast: 7:1). Choose them under Settings › Appearance, in the command palette ("Color scheme: …") or for a single profile.
- Your own colour schemes: put a small TOML file into `~/.config/patina/themes/` and it shows up next to the built-in ones, also while Patina is running. Start from a built-in scheme with `extends` and change only what you like. Problems in a file are reported in a notice and never stop Patina; see the README for the file format.

### Changed

- The terminal text colour of Patina Dark follows the new design.
- Searching a large scrollback is faster and no longer rescans everything when new lines arrive.
- Patina redraws less while it is idle, which lowers the CPU use of a quiet window.
- The "follow system" colour scheme is re-checked every 30 seconds instead of only at start.
- The window cannot be made smaller than 640 × 360 pixels.
- The session file is saved without waiting for the disk, so closing tabs and panes no longer stalls on a slow drive.

### Fixed

- Text fields in the "Open hosts" dialog had the wrong height.
- Translucent colours (shadows, glows, hover areas) are blended the way the designs specify instead of looking too light.
- A colour scheme file with a non-ASCII name (such as `café.txt`) in the themes folder no longer makes Patina crash at every start.
- A custom colour scheme that is briefly broken, renamed or missing is no longer replaced by Patina Dark in the config file for good: its name stays configured and it is used again when the file is back. The same holds for the scheme of a profile.
- Values that Patina cannot keep (an unknown colour scheme name, a profile with bad arguments or forbidden environment variables, more broadcast commands than allowed) now make Patina keep a `config.toml.bak` before the next save, like other unusable content. A mistyped scheme name no longer switches the running scheme on a reload.
- Reloading the config file no longer removes notices about colour scheme files, snippets or saving problems.
- Keys under a section header that Patina does not understand (such as `[general.extra]`) are skipped instead of being applied to the section before it.
- A literal tab inside a quoted text in `config.toml`, `snippets.toml` or a scheme file is accepted.
- Links from programs: the check whether the link text shows another address than the target now looks at every word of the text (also with punctuation around it, with fullwidth full stops, IP addresses and IPv6 literals) and at much longer text. Targets with a user name in front of the host and hosts with `%` escapes now ask first, and the hover pill and the question never cut the real host out of the address.
- Changing a setting within two seconds of editing the config file by hand no longer overwrites the edit: Patina loads the file first and asks you to repeat the change.
- A snippets file with many large snippets (over 1 MiB) was rejected as too large and all snippets disappeared; the limit is now 2 MiB, and Patina never writes a bigger file.
- Command blocks: a prompt that is drawn again (two-line prompts, a resized window, `reset-prompt` of prompt themes) no longer discards all earlier blocks, and a prompt printed above old output only drops the blocks it covers.
- Bash integration: a `PROMPT_COMMAND` that ends in `;`, `&` or a comment, or is an array, no longer breaks the integration (no more `syntax error` at every prompt).
- The prompt that follows a very large output (over 64 KiB) is shown at once instead of waiting for the next key press.
- Keypad: with NumLock off, the keypad's Home, End, arrow, Page and Delete keys work in programs that switch the keypad to application mode (such as the shell's line editor or `vim`); only digits, operators and Enter use the application sequences.
- Programs that ask for focus reports are told when their pane gets the focus back after a neighbouring pane or the tab in front is closed.
- Recordings: a full reset (`reset`, `tput reset`) after a program left the screen without cleaning up no longer leaves the rest of the recording empty, and the last output of an ended connection is in the file. All recordings are finished together when the window closes, and the message for a recording that stopped because the output came too fast now says so.
- Settings: Enter, the arrow keys and Space in a text field no longer press buttons or switch pages; clicking the page that is shown no longer resets an unsaved list or snippet; text typed shortly before closing the window is saved; Cancel (not Delete) is first in the "delete this profile / snippet", "clear history" questions, and holding Enter never confirms them.
- Snippets: a field of a long snippet card scrolls into view with Tab; a snippet is not inserted while the search bar or the pane name field is open (a short hint says so); the search bar no longer takes the keyboard from a dialog or card above it when the window is resized.
- Settings › Terminal: editing only the recording folder no longer wipes the live host patterns and confirmation commands.
- Opening the context menu or the command palette in a pane with a huge selection no longer builds the whole text just to see that something is selected.
- Moving the mouse over a window no longer makes every pane wait for the terminal: hover and selection stay smooth next to a pane that prints a lot, and a pane with a program that uses the mouse keeps getting its motion reports.
- A pane that prints a lot while a command mark is being handled no longer keeps a processor core busy.
- A pane whose terminal thread has died unexpectedly is closed (or shown as ended for a connection) with a notice instead of staying frozen.
- Choosing "Follow system" for the colour scheme, reloading the config file or changing a profile no longer freezes the window while the desktop is asked for its scheme; panes whose profile follows the system also follow a later switch of the desktop when the window itself has a fixed scheme.
- Pasting a very large text into a snippet's placeholder field no longer freezes the window.
- The command palette builds only the rows near the visible part of its list, which makes it smoother with many entries.
- Output in a tab that is not shown no longer redraws or searches that tab; it catches up when you switch to it.

### Security

- Terminal programs cannot trigger any action through the new shell integration marks: they only mark positions in the output. Clipboard access by programs (OSC 52) stays off.
- Relative `HOME`, `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` values are ignored (as the XDG specification says) instead of making Patina read, write or clean up files below the current directory.
- Crash reports keep a panic message only when it is a fixed text of the program; messages put together at run time (which can hold data from a file or the terminal) are replaced by a note.
- Panes that show a remote host (`ssh`, `tsh`) no longer send finished-command notifications or mark their tab: the remote program can send any shell integration mark. The notification names only the first word of the program.
- The log never contains the name of a recording file (it holds the pane label, possibly `user@host`).
- The log, the crash report folder and the marker file are opened without following symbolic links, and an existing state folder with open rights is made private (mode 700) again.
- Profiles also refuse `HOME`, `SHELL`, `XDG_CONFIG_HOME`, `XDG_DATA_DIRS`, `INPUTRC` and variables that load code into programs at start-up (`GCONV_PATH`, `LOCPATH`, `NLSPATH`, `GLIBC_TUNABLES`, `PYTHONSTARTUP`, `PERL5OPT`, `NODE_OPTIONS`, `RUBYOPT`, `JAVA_TOOL_OPTIONS`); `PATH` stays allowed.
- Notifications are sent without a shell, with fixed options and sanitised text.
- Crash reports contain no screen contents and no environment variables.
- Profiles start programs directly, never through a shell, and refuse environment variables that load code into programs or disturb the shell integration (such as `LD_PRELOAD`, `BASH_ENV`, `PROMPT_COMMAND`). Log lines and notices name a profile and the kind of problem, never a value.
- Links from programs go through the same check as plain addresses (only `http`/`https`, valid host, no control characters, limited length). If the text of such a link looks like an address of another host, or the host has non-ASCII characters (shown in punycode), Patina asks first and Cancel is the default. Nothing is opened through a shell.
- Recordings of a pane's output are never started by themselves, are written with mode 600 into a folder with mode 700, never overwrite an existing file or follow a symbolic link, and are not part of the broadcast or of the restored session.
- Colour scheme files are read as plain data only: links and other non-regular files are skipped, a file over 32 KB or a 33rd file is ignored, and notices and the log name the file and the kind of problem, never its content.
- Snippets take the same path as pasted text: with broadcast on, a text with a line break or Enter asks first, and in a live pane a dangerous command asks as it does when typed. Values typed into a placeholder can never carry line breaks or other control characters. `snippets.toml` is private (mode 600), is written atomically, a copy is kept before unusable entries are dropped, and no snippet content is ever logged.

## [0.5.1] - 2026-12-21

This version also contains the changes of 0.5.0, which was not published as a separate release.

### Added

- Host support (0.5.0): open hosts from your ssh config, saved host lists, the history of earlier connections and Teleport (`tsh`). `ssh` and `tsh` start directly, never through a shell, and host names are checked strictly first.
- Host quick picker (Ctrl+Shift+H) and an "Open hosts" dialog for pasted host lists, which can be saved under a name.
- Host groups: several hosts open as an even grid of panes in one tab.
- Broadcast: type in one pane and send the same input to all panes of a group, with a copper frame on the participating panes, an input line (Ctrl+Shift+I) and a confirmation for pastes with line breaks.
- Live host warning: hosts whose names match a configurable pattern (by default those containing `-live-`) are marked, and dangerous commands such as `rm -rf` or `reboot` ask for confirmation first.
- The new settings page "Hosts & Broadcast".
- Word editing shortcuts (Ctrl+Left/Right, Ctrl+Backspace/Delete), a search button in the header bar and a search entry in the context menu.
- When ssh or tsh ends in a pane opened for a host, the pane stays open and shows that the connection ended.
- The session also remembers host panes, groups and broadcast exclusions. They are restored disconnected, so nothing connects by itself.
- `PATINA_DEBUG_KEYS=1` prints keyboard events for diagnosing keyboard layouts.

### Fixed

- The startup notification now completes on Wayland.
- Pressing a pane divider no longer starts a selection in the terminal behind it.

## [0.4.0] - 2026-12-21

This version also contains the changes of 0.3.0, which was not published as a separate release.

### Added

- Tabs, each with its own split panes, and a custom header bar with the logo, the tabs and window buttons (0.3.0).
- Search (Ctrl+Shift+F) in the visible screen and the scrollback, with all hits highlighted (0.3.0).
- Ctrl+click opens `http` and `https` addresses in the browser, after a safety check (0.3.0).
- Zoom with Ctrl+Plus, Ctrl+Minus and Ctrl+0 (0.3.0).
- Context menu on right click, and "Select all" (Ctrl+Shift+A) (0.3.0).
- The Patina Dark colour scheme with a checked contrast (0.3.0).
- Settings dialog (General, Appearance, Terminal, Keyboard shortcuts) with a gear button in the header bar.
- Configuration file `config.toml` in `$XDG_CONFIG_HOME/patina/`, reloaded while Patina runs. A bad file never crashes Patina; the program tells you what it ignored.
- Rebindable keyboard shortcuts, edited in the settings dialog or the config file.
- Colour schemes: Patina Dark, Patina Light, and "follow system".
- German translation of the interface; the language follows the system locale or can be set.
- Pane names (Ctrl+Shift+R or the context menu).
- Tabs, split layout, working directories and pane names are remembered between runs.
- Scrollable tab bar when there are many tabs; corner zones for resizing the undecorated window.

### Changed

- The updater accepts only the exact package file names of a release and gives downloads more time.
- Settings are applied in one place, so they take effect the same way after a change in the dialog and after editing the file.

### Fixed

- The terminal view state was shared between tabs.
- The cursor was drawn wrongly in some cases, and mouse wheel reports to programs used wrong coordinates.
- Dead keys, numpad digits and layout-specific symbols now work in shortcuts, and Ctrl combinations produce the right control characters.
- Search and links work across soft-wrapped lines and stay in step with scrolling and resizing.
- Config and session files are saved more safely, and a config file Patina could not fully read is backed up before it is saved over.
- The theme detection also reads the GTK theme when the desktop's colour scheme is "default".
- Environment variables of the AppImage runtime and the start notification token no longer leak into shells.

## [0.2.1] - 2026-12-21

### Added

- The Patina logo, as the window icon and in all packages (icons from 16 to 512 pixels and a scalable one).

## [0.2.0] - 2026-12-21

First public release.

### Added

- Terminal with split panes in the Terminator style: split below or beside, close, move focus with Alt+arrow keys, draggable dividers.
- Runs natively on Wayland, with X11 as a fallback.
- Text selection with the mouse (double click for a word, triple click for a line), copy and paste with Ctrl+Shift+C and Ctrl+Shift+V, primary selection, box drawing characters, scrollback with the mouse wheel.
- Packages for Debian and Ubuntu (`.deb`), Fedora and AlmaLinux (`.rpm`), a tarball, an AppImage and an Arch package (`patina-bin`), all with signatures.
- Signed self-update: Patina checks GitHub for a newer version at start and every 24 hours, and installs it only after you confirm and only if the signature is valid. `PATINA_NO_UPDATE=1` turns the check off.

### Security

- Clipboard access by programs (OSC 52) is disabled.
- Window titles set by programs are taken as plain text and shortened.
- Pasted text is stripped of escape characters in bracketed paste mode.
