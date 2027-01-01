# Keyboard shortcuts

Defaults; all of them can be changed (see [Changing shortcuts](#changing-shortcuts)).

| Shortcut                | Action                                         | Command id      |
|-------------------------|------------------------------------------------|-----------------|
| Ctrl+Shift+T            | New tab (default [profile](profiles.md))         | `tab.new`       |
| Ctrl+Shift+M            | New [window](windows.md)                         | `window.new`    |
| Ctrl+PageDown           | Next tab                                       | `tab.next`      |
| Ctrl+PageUp             | Previous tab                                   | `tab.prev`      |
| Ctrl+Shift+PageUp       | Move tab left                                  | `tab.move.left` |
| Ctrl+Shift+PageDown     | Move tab right                                 | `tab.move.right`|
| Ctrl+F2                 | Rename tab                                     | `tab.rename`    |
| Ctrl+F4                 | Close tab                                      | `tab.close`     |
| Ctrl+Shift+O            | Split pane below                               | `pane.split.down`   |
| Ctrl+Shift+E            | Split pane to the right                        | `pane.split.right`  |
| Ctrl+Shift+W            | Close pane (the last one: tab, then window)    | `pane.close`    |
| Ctrl+Shift+X            | Maximise the pane / bring the others back      | `pane.maximize` |
| Alt+Left / Right / Up / Down | Focus neighboring pane                    | `pane.focus.left`, `pane.focus.right`, `pane.focus.up`, `pane.focus.down` |
| Ctrl+Shift+Alt+Left / Right / Up / Down | Move the pane one place that way (swaps with its neighbour) | `pane.move.left`, `pane.move.right`, `pane.move.up`, `pane.move.down` |
| Ctrl+Shift+C            | Copy selection                                 | `edit.copy`          |
| Ctrl+Shift+V            | Paste                                          | `edit.paste`         |
| Ctrl+Shift+A            | Select all (including scrollback)              | `edit.select-all`    |
| Ctrl+Shift+F            | Search bar (also: context menu, magnifier button) | `search.pane`     |
| Ctrl+Shift+G            | Search in all panes of all windows             | `search.all` |
| Ctrl+Shift+Up / Down    | Jump to the previous / next prompt (needs [command blocks](command-blocks.md)) | `prompt.prev`, `prompt.next` |
| Shift+Alt+Up / Down     | Jump to the previous / next failed command     | `prompt.failed.prev`, `prompt.failed.next` |
| Ctrl+Shift+K            | Set or remove a [bookmark](recording.md#bookmarks-and-the-scrollback) | `bookmark.toggle` |
| Alt+PageUp / PageDown   | Jump to the previous / next bookmark           | `bookmark.prev`, `bookmark.next` |
| Ctrl+Shift+Alt+L        | Start or stop the [evidence log](evidence-log.md) of the pane | `case.evidence.toggle` |
| Ctrl+Shift+Alt+C        | Open the [case file](case-file.md) card        | `case.open` |
| Ctrl+Shift+Alt+B        | Show or hide the [runbooks](runbooks.md) in the sidebar | `runbooks.toggle` |
| Ctrl+Shift+Alt+J        | [Job overview](job-overview.md): the long commands of all panes | `jobs.overview` |
| Ctrl+Shift+Alt+P        | Switch [presentation mode](presentation-mode.md) on or off | `presentation.toggle` |
| Ctrl+Shift+Alt+H        | Show or hide the [host cockpit](host-cockpit.md) in the sidebar | `cockpit.toggle` |
| Ctrl+Shift+Alt+F        | Show or hide the [file browser](file-browser.md) in the sidebar | `files.toggle` |
| Ctrl+Shift+Alt+A        | Show or hide the [AI assistant](ai-assistant.md) in the sidebar | `ai.toggle` |
| Ctrl+Shift+Alt+S        | [Panic button](ai-agent.md#panic) of the AI agent: stop everything, work in every window and with a dialog open | `ai.panic` |
| Alt+R / Alt+E / Alt+D   | In the [AI agent](ai-agent.md#using-it) panel: run (the approval dialog opens), edit (into the input line) or deny the first command that waits | fixed |
| Ctrl+Shift+Alt+G        | Show or hide a [plugin sidebar](plugin-sidebars.md) (the one shown last) | `panel.plugin.toggle` |
| Ctrl+Shift+Alt+K        | Insert the saved password offered at a [password prompt](password-filler.md) (only there; elsewhere the key reaches the program) | `filler.insert` |
| Ctrl+Shift+Alt+V        | Choose one of Patina's recent copies to copy again ([clipboard history](clipboard-history.md)) | `clipboard.history` |
| Ctrl+Shift+Alt+O        | Open a [file preview](file-preview.md) in a new pane (type the path in its header) | `preview.open` |
| Ctrl+Backspace          | Delete the word to the left                    | `input.word.delete-left` |
| Ctrl+Delete             | Delete the word to the right                   | `input.word.delete-right` |
| Ctrl+Left / Right       | Move one word left / right                     | `input.word.left`, `input.word.right` |
| Ctrl+Plus               | Zoom in                                        | `view.zoom.in`       |
| Ctrl+Minus              | Zoom out                                       | `view.zoom.out`      |
| Ctrl+0                  | Reset zoom                                     | `view.zoom.reset`    |
| Ctrl+Shift+R            | Rename pane                                    | `pane.rename`   |
| Ctrl+Comma              | Open settings                                  | `settings.open` |
| Ctrl+Shift+L            | Open a host list (paste host names)            | `hosts.open` |
| Ctrl+Shift+H            | Connect to host (quick picker)                 | `hosts.connect` |
| Ctrl+Shift+P            | Command palette                                | `palette.open` |
| Ctrl+Shift+B            | Open the broadcast menu (Enter: start / stop)  | `broadcast.menu` |
| Ctrl+Shift+I            | Toggle the broadcast input line                | `broadcast.input.toggle` |
| Ctrl+Shift+J            | Toggle the [input editor](input-editor.md) of the pane | `editor.toggle` |
| Ctrl+Shift+N            | Put the keyboard focus on the notice / crash / update bar | `bars.focus` |
| Ctrl+Shift+S            | Snippets (also: context menu "Snippets…")       | `snippets.open` |
| Shift+F10 (also: Menu key) | Context menu at the text cursor             | `menu.context`  |
| Ctrl+Shift+Alt+T        | Reopen the last closed tab or pane             | `reopen.closed` |
| Ctrl+Shift+Alt+W        | Switch the [workspace](workspaces.md)          | `workspace.switch` |
| F1 (also: Ctrl+Shift+?) | Shortcut overview                              | `shortcuts.show` |
| Ctrl+Shift+Z            | Pause or resume automatic [rules](rules.md) (only while they are on) | `rules.pause` |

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
`"menu.context" = ""` in `[keys]`. The same works for every shortcut.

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

Settings → General → Keyboard shortcuts lists every [command](commands.md), not only the ones above. Press
the new keys on a row (Backspace: no shortcut). A chord that another command has is taken all the
same: yours wins, the row says whose it was, and both rows keep a red marker with "Same shortcut
as …" until one of them is changed. A row can be reset to its default, or all of them.
In `config.toml` the `[keys]` table maps command ids to chords (see
[Configuration file](configuration.md)); the ids are the last column above, in quotes because
they contain dots. The ids of Patina 2.x (`new_tab`, `split_below`, …) are not read; the
[Commands](commands.md) page lists the new id of each.

Commands of plugins with a default shortcut (right `dock.command`) are listed at the
end, named after the plugin. Patina's own shortcuts always win: a row whose shortcut another
action or plugin command has says so and has none until you give it another one. Their ids in
`[keys]` are `plugin.<plugin>.<command>`.

A shortcut must include Ctrl or Alt (F1 to F12 are exempt). Not assignable:
Escape, Enter, Alt+C (search bar) and, without Shift/Alt, Ctrl plus a letter,
Space, 2 to 8 or one of `@ [ \ ] ^ / ?` (terminal control codes such as
Ctrl+C). Ctrl+Shift with a symbol that produces a control code (Ctrl+Shift+-
is Ctrl+_, undo in readline) always goes to the terminal.
