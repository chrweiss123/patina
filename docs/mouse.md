# Mouse

- Drag selects (double click: word, triple click: line). The selection goes
  into the primary selection; middle click pastes it.
- A click focuses a pane. Dividers between panes can be dragged.
  Drag a pane by its name pill to move it: drop it on the left, right, top or
  bottom quarter of another pane to place it beside that pane, or on the middle
  to swap the two. Esc cancels. Only named panes show the pill (Ctrl+Shift+R),
  and it only moves panes within their tab. Ctrl+Shift+X (or the command
  palette) shows one pane alone in its tab: the others keep running (and stay in
  a broadcast) but are hidden, with a "maximised" pill (click it to restore).
  Moving the focus, closing the pane or splitting brings the layout back; it is
  not saved. The mouse
  wheel scrolls the history.
- Right click (or Shift+F10, the Menu key) opens the context menu (copy,
  paste, select all, search, split, rename pane, close pane, open host list,
  snippets, settings, save or open the scrollback, a bookmark on the clicked
  line, "Start evidence log" (see [Evidence log](evidence-log.md)) and the
  input editor (see [Input editor](input-editor.md)); while broadcasting also
  exclude / include the pane; with
  [SSH tunnels](tunnels.md) set up also "SSH tunnels…", which for a host pane
  lists the tunnels via that host; "Plugin commands…" while a plugin offers
  some). Entries for things that are not set up are left out, and any entry but
  "Settings" can be hidden in Settings, Extras, Context menu (see
  [Context menu](extras.md#context-menu)); a hidden action stays in the command
  palette and on its shortcut.
- The "Tunnels" pill in the header (only with SSH tunnels set up) opens the
  list of the tunnels.
- Programs that ask for the mouse (vim with `mouse=a`, htop, mc, less, tmux, …)
  get clicks, drags, motion and the wheel, also sideways (xterm modes
  1000/1002/1003 with the 1005/1006 encodings); a click into another pane also
  focuses it. **Hold Shift to bypass this**: selecting, middle-click paste, scrolling the history
  and the context menu (Shift+right click) then work as usual; a selection started with
  Shift stays a selection until the button is released, also when Shift is let go first.
  The terminal also keeps the mouse while the view is scrolled back and in a pane whose
  process has ended. The application keypad (DECKPAM) and focus reports
  (mode 1004) are supported as well.
- A program that ends without cleaning up (an ssh connection cut with `~.`, a killed
  full-screen program) does not leave its modes behind: at the shell's next prompt (with
  the [shell integration](command-blocks.md)), or when the program in the foreground ends,
  mouse and focus reports and the alternate screen go off and the cursor is shown again.
  With the shell integration the cursor keys, keypad, bracketed paste and kitty keyboard
  modes return to what the shell had at its prompt; without it the kitty keyboard modes go
  off and the others stay as the shell set them. The `user@host` of an ended ssh connection
  leaves the header. "Reset terminal" (context menu and command palette) does the same on
  request; nothing is sent to the shell and the screen's content stays.
- Ctrl+click on an `http`/`https` address opens it in the browser; holding Ctrl over it
  shows its real target at the bottom edge of the pane. An address with a user name in
  front of the host or with a non-ASCII host asks first, as program links do. Hidden text
  (SGR 8, or text in its own background colour) ends an address, so what opens is what is
  shown.
- Links that programs send (OSC 8, e.g. `ls --hyperlink`, `gcc`, `ripgrep`) are underlined
  subtly. Hover one to see its real target at the bottom edge of the pane (long
  addresses shortened in the path, never in the host; non-ASCII host names in punycode) and the whole link
  underlined; Ctrl+click opens it. Only `http` and `https` targets that pass the same check
  as plain addresses count; everything else (`file:`, `javascript:`, `ssh:`, …) is plain
  text. Patina asks first ("Open anyway?", Cancel is the default) if anything in the link
  text (any word, such as "Log in at paypal.com", also with punctuation or symbols around
  it or cut into several links, an IP address or an `[IPv6]` literal; text glued to the link
  counts, hidden text and text in its own background colour do not) looks like an address
  of another host than the target,
  if the target host has non-ASCII characters (or `%` escapes), or if the target has a user
  name in front of the host (`https://name@host/`). As with plain addresses, nothing is clickable while a program uses the mouse
  (hold Shift to get it back).
- A click at the left edge of a finished command block (where a failed one
  shows its red mark) selects it and opens its menu (see
  [Command blocks](command-blocks.md)); the context menu inside a block has the
  same entries.
- Tabs: drag to reorder, middle click or the x button to close, mouse wheel
  over the tab bar to scroll when there are many tabs. A dot in front of each
  tab title shows its state: green for an ordinary tab, copper for a host
  group or broadcasting tab, red for a tab with live hosts (red wins). A tab
  with panes in a broadcast also shows how many of them receive, in a small
  copper chip after its title (not when pinned).
- Drag a tab to move it (Esc cancels). Double click (or Ctrl+F2) renames it;
  an empty name brings the automatic title back. Right click opens the tab menu:
  rename, colour, pin, protect, duplicate, move to a new or another
  [window](windows.md), close others / to the right, close.
  Pinned tabs stay narrow at the left and only move among each other. A
  protected tab (lock icon) asks before it closes, also when its shell exits
  or the window closes. Duplicating copies the layout, directories and
  profiles; host panes start disconnected. Name, colour, pinned and protected
  are saved with the session.
- Panes can be named: context menu "Rename pane" or Ctrl+Shift+R. The name is
  shown as a small pill at the top of the pane and replaces the tab title
  that the shell would set.
- `exit` in the shell closes the pane.
