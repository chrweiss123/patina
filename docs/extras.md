# Extras

Small conveniences in **Settings, Extras** (`[extras]`), each with its own
switch and all off by default.

Copy and paste:

- **Copy as Markdown** adds "Copy as Markdown" for the selection to the pane
  menu and the palette: the selection in a fenced code block. A command block
  always offers it, as a `console` block (`$ command`, then its output).
- **Copy without prompts**: copying a selection leaves out the prompts of
  command blocks and the spaces at line ends; the block menu gets "Copy command
  and output". Needs the shell integration; a zsh right prompt stays.
- **Clean up pasted text**: typographic quotes (`“ ” ‘ ’`), dashes (`—` becomes
  `--`, `–` becomes `--` before a long option and `-` elsewhere), the ellipsis,
  no-break and thin spaces become plain characters, and invisible characters
  (zero-width spaces, soft hyphens, direction marks) are removed, before the
  live-host check and the paste confirmation see the text. A short hint says
  how many characters were replaced. Snippets and the broadcast input line are
  not changed; emoji built with zero-width joiners fall apart.
- **PuTTY mode**: selecting copies to the clipboard at once, a right click
  pastes the clipboard, Shift+right click opens the menu (the Menu key and
  Shift+F10 too). Programs that use the mouse (mc, htop, vim with `mouse=a`)
  still get the right click.

Hosts and groups:

- **Ctrl+click on host names**: host names (`web-01.example.com`), IPv4 and
  IPv6 addresses and `user@host` in the output are underlined under Ctrl; a
  click opens the quick connect with the host typed in. Nothing connects until
  you press Enter there. URLs win over host names inside them; file names
  (`main.rs`, `nginx.conf`), versions and times are left alone.
- **Word boundaries for double click**: "Standard" (as before), "Hosts" (`@`,
  `/`, `=` and similar also end a word, so a double click on
  `root@web-01.example.com:/var` selects the host name) or your own characters.
- **Name tabs after the ssh host**: a tab without a name of its own shows the
  host its active pane is connected to (opened as a host, or `ssh` typed in the
  shell), and the shell's title again when the connection ends.

Display and control:

- **Dim inactive panes**: in a tab with several panes, the text of the panes
  without the focus fades toward the background (strength 10 to 70 %).
- **Start time at command blocks**: the time each command started, at the right
  end of its prompt line (with its duration when it ran long), in the zone of
  the meter's clock (`[meter] clock`, UTC or local). Needs the shell integration.
- **Progress in the tab**: programs that report progress with `OSC 9;4` (as
  for Windows Terminal and ConEmu) show a thin bar at the top of their tab:
  green with the share done, red after an error, copper while paused, faint
  across the tab without a percentage. It goes when the program clears it, the
  command finishes or nothing came for 15 minutes.
- **Visual bell**: the bell lights the pane up briefly (at most once a second)
  and puts a bell on its tab while the tab is in the background. Never a sound.
- **Focus follows the mouse**: the pane under the pointer gets the keyboard
  focus after 150 ms, not while you drag, a menu or dialog is open or you type
  in a search bar or name field. It never switches tabs or windows.
- **Zoom panes with Ctrl+mouse wheel**: only the pane under the pointer changes
  its text size (also over programs that use the mouse); "Reset pane zoom" in
  the palette goes back, Ctrl+0 and the other zoom keys stay for the window.
  Pane zooms are not saved.
- **Ask before closing running programs**: closing a pane, tab or window asks
  first while a program other than the shell runs there (`vim`, `top`, an `ssh`
  typed in the shell) and names it. A protected tab asks one question for
  both. In a pane opened for a host the connection itself is the program, so
  only something ssh put in front of it would ask.

Copying never includes text a program hid (SGR 8): hidden cells are copied as
blanks, with or without the extras.

## Context menu

The pane menu and the command block menu leave out what is not set up:
"Snippets…" without snippets (your own or a plugin's), "SSH tunnels…" without
[tunnels](tunnels.md), "Plugin commands…" while no plugin offers commands,
"Exclude from or include in broadcast" outside a broadcast, "Copy selection as
Markdown" and the block's "Copy command and output" while their extra above is
off, and "Create rule from this block" without [rules](rules.md).

The list **Context menu** on this page hides any other entry as well: untick
it. Each row names the other way to it, its shortcut or the command palette,
and when it is left out anyway. "Settings" always stays in the menu (its tick cannot
be taken away), so the way back is never lost. "Show all again" brings every entry back (ids written by another version stay stored). Hiding only tidies the menu: the
action still works from the palette and its shortcut, and every safeguard
(live hosts, paste confirmation, broadcast) stays as it is. The ids are stored
in `[menu] hidden` (see [Configuration file](configuration.md#context-menu-entries)).
