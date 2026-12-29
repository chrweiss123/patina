# Keyboard shortcuts

Defaults; all of them can be changed (see [Changing shortcuts](#changing-shortcuts)).

| Shortcut                | Action                                         | Id              |
|-------------------------|------------------------------------------------|-----------------|
| Ctrl+Shift+T            | New tab (default [profile](profiles.md))         | `new_tab`       |
| Ctrl+Shift+M            | New [window](windows.md)                         | `new_window`    |
| Ctrl+PageDown           | Next tab                                       | `next_tab`      |
| Ctrl+PageUp             | Previous tab                                   | `prev_tab`      |
| Ctrl+Shift+PageUp       | Move tab left                                  | `move_tab_left` |
| Ctrl+Shift+PageDown     | Move tab right                                 | `move_tab_right`|
| Ctrl+F2                 | Rename tab                                     | `rename_tab`    |
| Ctrl+F4                 | Close tab                                      | `close_tab`     |
| Ctrl+Shift+O            | Split pane below                               | `split_below`   |
| Ctrl+Shift+E            | Split pane to the right                        | `split_beside`  |
| Ctrl+Shift+W            | Close pane (the last one: tab, then window)    | `close_pane`    |
| Ctrl+Shift+X            | Maximise the pane / bring the others back      | `maximize_pane` |
| Alt+Left / Right / Up / Down | Focus neighboring pane                    | `focus_left`, `focus_right`, `focus_up`, `focus_down` |
| Ctrl+Shift+Alt+Left / Right / Up / Down | Move the pane one place that way (swaps with its neighbour) | `move_pane_left`, `move_pane_right`, `move_pane_up`, `move_pane_down` |
| Ctrl+Shift+C            | Copy selection                                 | `copy`          |
| Ctrl+Shift+V            | Paste                                          | `paste`         |
| Ctrl+Shift+A            | Select all (including scrollback)              | `select_all`    |
| Ctrl+Shift+F            | Search bar (also: context menu, magnifier button) | `search`     |
| Ctrl+Shift+G            | Search in all panes of all windows             | `search_all_panes` |
| Ctrl+Shift+Up / Down    | Jump to the previous / next prompt (needs [command blocks](command-blocks.md)) | `prev_prompt`, `next_prompt` |
| Shift+Alt+Up / Down     | Jump to the previous / next failed command     | `prev_failed_prompt`, `next_failed_prompt` |
| Ctrl+Shift+K            | Set or remove a [bookmark](recording.md#bookmarks-and-the-scrollback) | `toggle_bookmark` |
| Alt+PageUp / PageDown   | Jump to the previous / next bookmark           | `prev_bookmark`, `next_bookmark` |
| Ctrl+Shift+Alt+L        | Start or stop the [evidence log](evidence-log.md) of the pane | `toggle_evidence_log` |
| Ctrl+Shift+Alt+C        | Open the [case file](case-file.md) card        | `open_case` |
| Ctrl+Shift+Alt+B        | Show or hide the [runbooks](runbooks.md) in the sidebar | `toggle_runbooks` |
| Ctrl+Shift+Alt+J        | [Job overview](job-overview.md): the long commands of all panes | `job_overview` |
| Ctrl+Shift+Alt+P        | Switch [presentation mode](presentation-mode.md) on or off | `toggle_presentation` |
| Ctrl+Shift+Alt+H        | Show or hide the [host cockpit](host-cockpit.md) in the sidebar | `toggle_host_cockpit` |
| Ctrl+Shift+Alt+F        | Show or hide the [file browser](file-browser.md) in the sidebar | `toggle_files` |
| Ctrl+Shift+Alt+A        | Show or hide the [AI assistant](ai-assistant.md) in the sidebar | `toggle_ai` |
| Ctrl+Shift+Alt+G        | Show or hide a [plugin sidebar](plugin-sidebars.md) (the one shown last) | `toggle_plugin_panel` |
| Ctrl+Shift+Alt+K        | Insert the saved password offered at a [password prompt](password-filler.md) (only there; elsewhere the key reaches the program) | `insert_password` |
| Ctrl+Shift+Alt+V        | Choose one of Patina's recent copies to copy again ([clipboard history](clipboard-history.md)) | `clipboard_history` |
| Ctrl+Backspace          | Delete the word to the left                    | `delete_word_left` |
| Ctrl+Delete             | Delete the word to the right                   | `delete_word_right` |
| Ctrl+Left / Right       | Move one word left / right                     | `word_left`, `word_right` |
| Ctrl+Plus               | Zoom in                                        | `zoom_in`       |
| Ctrl+Minus              | Zoom out                                       | `zoom_out`      |
| Ctrl+0                  | Reset zoom                                     | `zoom_reset`    |
| Ctrl+Shift+R            | Rename pane                                    | `rename_pane`   |
| Ctrl+Comma              | Open settings                                  | `open_settings` |
| Ctrl+Shift+L            | Open a host list (paste host names)            | `open_host_list` |
| Ctrl+Shift+H            | Connect to host (quick picker)                 | `connect_to_host` |
| Ctrl+Shift+P            | Command palette                                | `command_palette` |
| Ctrl+Shift+B            | Open the broadcast menu (Enter: start / stop)  | `toggle_broadcast` |
| Ctrl+Shift+I            | Toggle the broadcast input line                | `broadcast_input` |
| Ctrl+Shift+J            | Toggle the [input editor](input-editor.md) of the pane | `toggle_editor` |
| Ctrl+Shift+N            | Put the keyboard focus on the notice / crash / update bar | `focus_bars` |
| Ctrl+Shift+S            | Snippets (also: context menu "Snippets…")       | `open_snippets` |
| Shift+F10 (also: Menu key) | Context menu at the text cursor             | `context_menu`  |
| Ctrl+Shift+Alt+T        | Reopen the last closed tab or pane             | `reopen_closed` |
| Ctrl+Shift+Alt+W        | Switch the [workspace](workspaces.md)          | `switch_workspace` |
| F1 (also: Ctrl+Shift+?) | Shortcut overview                              | `show_shortcuts` |
| Ctrl+Shift+Z            | Pause or resume automatic [rules](rules.md) (only while they are on) | `pause_automatic` |

**F1** or **Ctrl+Shift+?** opens a searchable overview of all shortcuts, your
own and removed ones included, and of the fixed keys; search by name or by key
("ctrl+shift+k"), Enter runs the action. In full-screen programs (mc, htop,
vim) F1 stays with the program; Ctrl+Shift+? always opens the overview.
**Ctrl+Shift+Alt+T** brings back the last tab or pane you closed (folder or ssh
host, name, colour; host panes come back disconnected), the palette lists the
last 10. The list is kept in memory only.
**Ctrl+Shift+J** opens or closes the [input editor](input-editor.md) of the
focused pane (for new panes: Settings → Terminal). Its own keys (Enter,
Shift+Enter, Tab, Up/Down, Esc) only apply while the field has the focus; they
are listed in the overview as fixed keys.

The word shortcuts send the readline sequences ESC DEL, ESC d, ESC b and
ESC f to the shell. In full-screen programs (vim, less, ...) the keys keep
their normal terminal encoding, also in the panes of a broadcast while the
focused pane shows a shell. Programs that use the kitty keyboard protocol
(Neovim, Helix, fish 4 and others ask for it) get their keys in that encoding;
Patina's shortcuts still go to Patina, as everywhere. Shift+F10 never reaches programs; if one needs
it (mc), move the context menu to another key or remove its shortcut in the
settings (Keyboard shortcuts: Backspace while the new keys are awaited), or set
`context_menu = ""` in `[keys]`. The same works for every shortcut.

Search bar: Enter / Shift+Enter jump to the next / previous match, Alt+C
toggles case sensitivity, Esc closes it. Ctrl+F without Shift stays with the
shell (cursor forward), like every Ctrl+letter; only inside the settings dialog
it moves to the dialog's search field (see
[Searching the settings](settings.md#searching-the-settings)). It is a fixed key
and not in the list above. Zoom changes the font size and
is saved. In the rename field, Enter applies the name (empty clears it) and Esc
cancels.

Search in all panes (Ctrl+Shift+G or the command palette) searches the
scrollback of every pane in every window, the hidden dropdown window included,
from 2 characters on. The matches are listed by pane with their line; Enter
goes there (window, tab, pane) and opens that pane's search bar on the match.
Alt+C toggles case sensitivity. At most 500 matches per pane and 2000 in all
are listed. On Wayland, a match in another window makes that window ask for
attention instead of taking the focus.

## Changing shortcuts

Settings → Keyboard shortcuts: press the new keys on a row (Backspace: no shortcut);
conflicts are reported, one or all can be reset. In `config.toml` the `[keys]` table maps the
ids above to chords (see [Configuration file](configuration.md)).

Commands of plugins with a default shortcut (plugin API 4, right `shortcut`) are listed at the
end, named after the plugin. Patina's own shortcuts always win: a row whose shortcut another
action or plugin command has says so and has none until you give it another one. Their ids in
`[keys]` are `plugin.<plugin>.<command>`.

A shortcut must include Ctrl or Alt (F1 to F12 are exempt). Not assignable:
Escape, Enter, Alt+C (search bar) and, without Shift/Alt, Ctrl plus a letter,
Space, 2 to 8 or one of `@ [ \ ] ^ / ?` (terminal control codes such as
Ctrl+C). Ctrl+Shift with a symbol that produces a control code (Ctrl+Shift+-
is Ctrl+_, undo in readline) always goes to the terminal.
