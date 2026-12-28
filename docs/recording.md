# Recording output

Recording what a pane shows is the [evidence log](evidence-log.md): **Ctrl+Shift+Alt+L** or
"Start evidence log" in the pane's context menu. Logs of the older "Record output" (Patina
0.12 and older) stay readable and are kept or deleted like the new ones.

## Bookmarks and the scrollback

- **Ctrl+Shift+K** sets or removes a bookmark on the line where the selection
  starts (else the top visible line when scrolled back, else the cursor line;
  in the context menu: the clicked line). **Alt+PageUp / PageDown** jump between
  them, the palette lists them. A bookmark is a thin copper bar at the right
  edge and goes with its line (out of the history, `clear`, reset, reflow, a new
  session of a host pane). Main screen only; without bookmarks the keys go to
  the program.
- "Save scrollback to a file" (palette, context menu) writes the pane's
  scrollback to the [evidence log](evidence-log.md#the-file) folder as
  `<pane>-scrollback-<date-time>.txt` (mode 600). It may hold passwords or other secrets
  you typed or saw.
- "Open scrollback in a new pane" opens it in `$EDITOR` (or `less`), started
  directly, never through a shell. The temporary copy (mode 600, in
  `$XDG_RUNTIME_DIR/patina/scrollback`) is deleted when that pane closes, when
  Patina quits and, after a crash, at the next start.
