# Mouse

- Drag selects (double click: word, triple click: line). The selection goes
  into the primary selection; middle click pastes it. Dragging past the top or
  bottom edge of the pane scrolls the history while you hold the button (the
  further past the edge, the faster) and the selection grows with it.
- The mouse wheel scrolls the history.
- Panes and tabs (focus, dividers, moving a pane by its name pill, the
  "maximised" pill, dragging, closing and renaming tabs, the tab menu, the dot
  in front of a tab title): see [Panes and tabs](panes-and-tabs.md).
- Right click (or Shift+F10, the Menu key) opens the context menu of the pane:
  copy and paste, search, split, rename and close the pane, host list,
  snippets, settings, the scrollback, a bookmark on the clicked line, the
  evidence log, the input editor, and entries for what is set up (broadcast,
  [SSH tunnels](tunnels.md), plugin commands, VPN, sharing, AI, …). Any entry
  but "Settings" can be hidden (see [Context menu](extras.md#context-menu)); a
  hidden action stays in the command palette and on its shortcut.
- The "Tunnels" pill in the title bar (only with SSH tunnels set up) opens the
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
- **Links.** Addresses in the output are links: `http://`, `https://`, `ftp://`, `file://`
  and `mailto:`, also when they wrap over several rows and in ssh, tmux and mosh panes.
  Punctuation and unbalanced closing brackets at the end are not part of the address
  (`(see https://example.org/a).` opens `https://example.org/a`; a balanced pair as in
  `…/wiki/Rust_(language)` stays). Ctrl+click opens a link with its default program
  (`xdg-open`: the browser, the mail program, …); a plain click only selects. Holding Ctrl
  over a link underlines it and shows its real target at the bottom edge of the pane.
  Right click on a link: "Open link" (as a Ctrl+click) and "Copy link" (the real target).
  `terminal.link_modifier` (Settings → Terminal → "Open links with") makes it
  Ctrl+Shift+click or switches the click off ([Configuration](configuration.md)).
- **What asks first.** `http`, `https`, `ftp` and `mailto` open directly unless Patina has a
  reason to ask (below). A `mailto:` link may only hold plain addresses (no `%` escapes), a
  subject and a body, so no `cc`/`bcc` can be slipped in. It asks first if its text shows an
  address or host of another domain (`support@yourbank.com` leading to another domain), if
  an address goes to a domain the text does not show while the text shows one, and if a
  domain has non-ASCII characters; mail domains are shown in punycode. `file://` links (only
  with an empty host, `localhost` or this computer's name, and without a raw `?` or `#`,
  which openers read differently; `%3F` and `%23` are fine) always ask, showing the path, and
  only open from a local pane, never from an ssh, tmux, mosh, serial or host pane. Types
  their program would run (`.desktop`, `.exe`, `.jar`, `.bat`, `.cmd`, `.com`, `.msi`,
  `.ps1`, `.sh`, `.AppImage`, `.run`, `.flatpakref`) are refused at the click; programs
  (execute bit) are refused after "Open anyway": Patina does not look at the file before
  you answer, and then looks in the background, so a network path cannot freeze the window
  or be mounted by a click alone. Any other scheme a program sends (`ssh:`, `vscode:`, …) asks and shows the whole
  target; one that starts like an option (`ssh://-o…`) is refused. `javascript:`, `data:` and `vbscript:` are
  never opened. An address with a user name in front of the host or with a non-ASCII host
  asks first, as program links do. Hidden text (SGR 8, or text in its own background
  colour) ends an address, so what opens is what is shown.
- Links that programs send (OSC 8, e.g. `ls --hyperlink`, `gcc`, `ripgrep`) are underlined
  subtly. Hover one to see its real target at the bottom edge of the pane (long
  addresses shortened in the path, never in the host; non-ASCII host names in punycode) and the whole link
  underlined; Ctrl+click opens it. Their targets go through the same check and rules as
  plain addresses. Patina also asks first ("Open anyway?", Cancel is the default) if anything in the link
  text (any word, such as "Log in at paypal.com", also with punctuation or symbols around
  it or cut into several links, an e-mail address such as `support@paypal.com`, an IP
  address or an `[IPv6]` literal; text glued to the link
  counts, hidden text and text in its own background colour do not) looks like an address
  of another host than the target,
  if the target host has non-ASCII characters (or `%` escapes), or if the target has a user
  name in front of the host (`https://name@host/`). As with plain addresses, nothing is clickable while a program uses the mouse
  (hold Shift to get it back).
  A program cannot make Patina keep more than 32 MiB of links per pane (see
  [Known limits](known-limits.md)); past that, links print as plain text.
- A click at the left edge of a finished command block (where a failed one
  shows its red mark) selects it and opens its menu (see
  [Command blocks](command-blocks.md)); the context menu inside a block has the
  same entries.
