# Windows

* Ctrl+Shift+M or "New window" in the command palette opens another window
  (at most 16) with a fresh tab in the directory of the focused pane.
* To move a tab to another window, use the tab menu ("Move to new window",
  "Move to window 2", …) or drag the tab out of the tab bar: dropped on another
  Patina window it joins the tabs there, dropped anywhere else it opens in a new
  window. A moved tab leaves its host group, and its panes leave their
  broadcast. On Wayland the compositor decides whether Patina sees where a tab
  was dropped; if not, the tab opens in a new window.
* A broadcast can span windows: choose its panes with "Choose panes…" or click
  mode (see [Choosing panes for a broadcast](broadcast.md#choosing-panes-for-a-broadcast)).
  Every tab with panes in a broadcast shows a copper count of the panes that
  receive; the menu names the window of each pane ("Window 2 · web"). The
  live confirmation, the paste question and the input line count and check
  the panes of every window; the input line shows in red how many of its
  targets are live ("2 live"), also in tabs and windows you do not see.
* The close button of a window closes it with its tabs (protected tabs ask
  first). Patina ends with its last window.
* The settings open in the window they were called from and apply to all
  windows.
* The [session](session.md) keeps every window with its tabs and size.

## One Patina, dropdown window

* Starting `patina` while Patina runs opens a new window in the running
  Patina (in the folder it was started in) instead of a second program.
  `patina --new-instance` starts a separate Patina; **Settings, General, One
  Patina for all windows** (`general.single_instance`) turns this off.
  `patina --toggle` reaches the running Patina either way (only that one has
  the dropdown window).
* `patina --toggle` shows and hides the **dropdown window**: a Patina window
  at the top of the screen with tabs of its own. It starts Patina if it is not
  running. Its close button and minimise button hide it, its tabs keep
  running; closing its last tab ends it. Patina keeps running while only the
  hidden dropdown window is left; `patina` opens a normal window again. A
  Patina that a later start cannot reach (`--new-instance`, or no
  `$XDG_RUNTIME_DIR`) never hides its dropdown window: it closes and
  minimises like a normal window, and a saved one opens as a normal window.
* **Settings, General, Dropdown window**: height and width (percent of the
  screen), the screen, always on top, hide when another app gets the focus
  (`[dropdown]` in `config.toml`). Changes apply the next time it shows.
* A desktop shortcut for it, in GNOME: **Settings, Keyboard, View and
  Customise Shortcuts, Custom Shortcuts, +**: name `Patina dropdown`, command
  `patina --toggle` (for the AppImage its full path), shortcut e.g. F12.
  Or in a terminal (the third command *replaces* the list of custom shortcuts:
  add the entries the first command shows, if there are any):

  ```sh
  gsettings get org.gnome.settings-daemon.plugins.media-keys custom-keybindings
  P=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/patina-toggle/
  gsettings set org.gnome.settings-daemon.plugins.media-keys custom-keybindings "['$P']"
  gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:$P name 'Patina dropdown'
  gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:$P command 'patina --toggle'
  gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:$P binding 'F12'
  ```

* Limits under Wayland (GNOME): an app cannot have a global shortcut of its
  own (hence the desktop shortcut), cannot place its window, keep it on top or
  hide it. So the dropdown window opens as a normal window of the chosen size
  where the desktop puts it (usually on the screen with the pointer), and
  hiding closes it on the screen while its tabs stay. **Super+Up** maximises
  it, **Alt+Space** opens the window menu with "Always on Top". Without an
  activation token from the launcher GNOME may show "Patina is ready" instead
  of focusing the window. Top placement, the screen choice and always on top
  work on X11.
* The running Patina listens on a socket in `$XDG_RUNTIME_DIR/patina/`
  (folder mode 700, socket mode 600, only your own user is accepted). A start
  can only ask for a new window or the dropdown window; without
  `$XDG_RUNTIME_DIR` every start is a separate Patina.
