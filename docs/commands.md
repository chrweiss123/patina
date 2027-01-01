# Commands

Everything Patina can do is a **command** with an id such as `tab.new`, `pane.split.right` or
`ai.ask`. One registry holds them all. The keyboard shortcuts, the command palette, the context
menus, plugins and Lua scripts read it, and a command is run the same way whoever asks for it:
known? its module on? its `when` true here? may the caller (the user, a plugin, a script, the AI)
run it? Then it runs.

## What a command has

- **id**: lower-case words joined by dots (`[a-z0-9._-]`), the category first (`tab.new`,
  `broadcast.stop`). Ids of plugin commands are `plugin.<plugin>.<command>`.
- **owner**: the module that offers it, `core` for the shell itself. The features that are
  modules in 3.0 (`ai`, `files`, `case`, `secrets`, `checks`, `soc`, `relay`, `broadcast`,
  `agents`, `tunnels`, `blocks`, `filler`, `presentation`, `clipboard`, `preview`) use their module id as
  owner and as prefix. A module that is switched off leaves its commands out of the palette, the
  menus and the shortcuts, and they do not run.
- **title**: the Fluent id `cmd-<id with dashes>`, shown in English or German.
- **when**: where it applies, an expression over the context keys below
  (`pane.is_ssh && pane.host == "web01"`). Where it is false the command is not offered, a shortcut
  of it is not taken (the key reaches the program) and it does not run.
- **right**: what a plugin, a script or the AI needs to run it. The user needs none, but the
  system policy still counts (see "Who may run a command").
  Most commands need `commands.invoke`; the ones that type into a pane, record, copy secrets or
  open connections name the right of that feature (`pane.send`, `evidence.record`,
  `secrets.read`, `tunnel.start`, `share.start`, …, see the rights catalogue).
- **default shortcut**, if it has one. Where two commands share a chord, their `when` must tell
  them apart.

## Who may run a command

One rights engine (`rights_app`, see [Rights](rights.md)) decides for every caller.

- **A plugin, a Lua script, the AI, a script on the local socket or a remote party** is asked
  through the engine for the right of the command. `Allow` runs it. `Ask` puts the question card
  in front of the user and the command is refused until it is answered; the caller tries again.
  `Deny` and a caller that cannot be asked are refused. Every check is logged (names only).
  The AI is the agent of the AI page and a script is named like the scripts of Secrets, so the
  answers on the Rights & log page apply to commands too.
- **The user** is never asked: a shortcut, a menu or the palette just runs the command. The
  system policy still wins: a right that the policy denies (`deny`, or an `only` list that allows
  nothing) is closed to the user as well, and the command shows "The system policy does not allow
  …". A lock only means that the user's answers do not count for others, and a `never` list names
  resources, which a command does not carry, so neither stops the user. `commands.invoke` is the
  right of plugins to run commands by name; a policy line against it never takes the menus and
  shortcuts away from the user.
- **Two exceptions.** `presentation.toggle` is for the user only: no plugin, script or AI turns the
  presentation mode off, whatever it was granted. `relay.stop` (the emergency stop) and `relay.panel`
  only end or show things, so a policy against relays does not take them from the user.
- **A module that is off** runs nothing for any caller, whatever the rights say: the command
  is not in the registry. The user is told that the module is off.

## Shortcuts

The shortcuts of 2.x keep their chords (`clipboard.history` now comes from the clipboard module). They are listed in [Keyboard shortcuts](shortcuts.md).
Your own are in the `[keys]` table of the config file (command id → chord, `""` = none, see
[Configuration file](configuration.md)) and are set in Settings → General → Keyboard shortcuts, which lists
all commands. A chord that two commands have is allowed: the one you set wins and both rows are
marked. Patina 3.0 does not read the ids of 2.x; a line with an unknown id is reported and left out.
A plugin never takes a chord that is already used.

## Where a command is offered

The command palette lists the commands that apply to the focused pane right now, with their
chord, and finds them by their English or German title. The context menus keep their layout; an
entry that is a plain command carries the command's id, which is also the id in `[menu] hidden`.
Per-item lines (one tab, one profile, one snippet, one layout, one workspace, one tunnel, one VPN
profile, one colour scheme, one host list, one bookmark, one closed tab, one saved broadcast
selection) stay lines of the palette that call the same code; they are not commands of their own.

## Context keys

Yes or no: `pane.is_ssh`, `selection`, `key.bare`, `pane.alt_screen`, `pane.prompt_marks`, `pane.failed_blocks`, `pane.recordable`, `pane.password_prompt`, `pane.bookmarks`, `pane.zoomed`, `pane.viewer`, `pane.shared_connection`, `pane.host_docs`, `pane.watchable`, `pane.watching`, `pane.editor_history`, `pane.block`, `pane.block_table`, `pane.block_rerun`, `tabs.several`, `panes.several`, `panes.maximised`, `windows.several`, `bars`, `closed.any`, `automatic`, `tmux.can_connect`, `tmux.can_reconnect`, `tmux.attached`, `broadcast.on`, `pane.broadcast_member`, `broadcast.grouped`, `broadcast.result`, `tunnels.any`, `workspace.active`, `tab.hosts_copy`, `tab.hosts_any`, `tab.hosts_stopped`, `tab.hosts_running`, `tab.has_right`, `setting.copy_markdown`, `setting.copy_whole_block`.

Text: `pane.kind`, `pane.host`, `focus`, `os`.

`module.<id>.enabled` is true for every module that is on (`ai`, `files`, `case`, `secrets`, `checks`, `soc`, `relay`, `broadcast`, `agents`, `tunnels`, `blocks`, `filler`, `presentation`, `clipboard`, `preview`).
A key that is not set is false (or empty text), so a typo in a `when` hides a command instead of
showing it.

## All commands

Every command of the registry with its English title, default shortcut and owner (a shortcut you set
is shown in Settings → General → Keyboard shortcuts). A test keeps this table equal to the registry. Plugins
add `plugin.<plugin>.<command>` ids on top.

| Command | Title | Default shortcut | Owner |
|---|---|---|---|
| `tab.new` | New tab | `Ctrl+Shift+T` | `core` |
| `window.new` | New window | `Ctrl+Shift+M` | `core` |
| `tab.next` | Next tab | `Ctrl+PageDown` | `core` |
| `tab.prev` | Previous tab | `Ctrl+PageUp` | `core` |
| `tab.move.left` | Move tab left | `Ctrl+Shift+PageUp` | `core` |
| `tab.move.right` | Move tab right | `Ctrl+Shift+PageDown` | `core` |
| `pane.split.down` | Split below | `Ctrl+Shift+O` | `core` |
| `pane.split.right` | Split beside | `Ctrl+Shift+E` | `core` |
| `pane.close` | Close pane | `Ctrl+Shift+W` | `core` |
| `pane.focus.left` | Focus pane left | `Alt+Left` | `core` |
| `pane.focus.right` | Focus pane right | `Alt+Right` | `core` |
| `pane.focus.up` | Focus pane above | `Alt+Up` | `core` |
| `pane.focus.down` | Focus pane below | `Alt+Down` | `core` |
| `edit.copy` | Copy | `Ctrl+Shift+C` | `core` |
| `edit.paste` | Paste | `Ctrl+Shift+V` | `core` |
| `edit.select-all` | Select all | `Ctrl+Shift+A` | `core` |
| `search.pane` | Search | `Ctrl+Shift+F` | `core` |
| `search.all` | Search in all panes | `Ctrl+Shift+G` | `core` |
| `input.word.delete-left` | Delete word left | `Ctrl+Backspace` | `core` |
| `input.word.delete-right` | Delete word right | `Ctrl+Delete` | `core` |
| `input.word.left` | Word left | `Ctrl+Left` | `core` |
| `input.word.right` | Word right | `Ctrl+Right` | `core` |
| `view.zoom.in` | Zoom in | `Ctrl+Plus` | `core` |
| `view.zoom.out` | Zoom out | `Ctrl+Minus` | `core` |
| `view.zoom.reset` | Reset zoom | `Ctrl+0` | `core` |
| `pane.rename` | Rename pane | `Ctrl+Shift+R` | `core` |
| `settings.open` | Settings | `Ctrl+Comma` | `core` |
| `hosts.open` | Open host list… | `Ctrl+Shift+L` | `core` |
| `editor.toggle` | Toggle input editor | `Ctrl+Shift+J` | `core` |
| `hosts.connect` | Connect to host | `Ctrl+Shift+H` | `core` |
| `prompt.prev` | Previous prompt | `Ctrl+Shift+Up` | `core` |
| `prompt.next` | Next prompt | `Ctrl+Shift+Down` | `core` |
| `prompt.failed.prev` | Previous failed command | `Shift+Alt+Up` | `core` |
| `prompt.failed.next` | Next failed command | `Shift+Alt+Down` | `core` |
| `palette.open` | Command palette | `Ctrl+Shift+P` | `core` |
| `pane.maximize` | Maximise pane | `Ctrl+Shift+X` | `core` |
| `pane.move.left` | Move pane left | `Ctrl+Shift+Alt+Left` | `core` |
| `pane.move.right` | Move pane right | `Ctrl+Shift+Alt+Right` | `core` |
| `pane.move.up` | Move pane up | `Ctrl+Shift+Alt+Up` | `core` |
| `pane.move.down` | Move pane down | `Ctrl+Shift+Alt+Down` | `core` |
| `bars.focus` | Focus the notice bar | `Ctrl+Shift+N` | `core` |
| `snippets.open` | Snippets… | `Ctrl+Shift+S` | `core` |
| `tab.rename` | Rename tab | `Ctrl+F2` | `core` |
| `tab.close` | Close tab | `Ctrl+F4` | `core` |
| `menu.context` | Open context menu | `Shift+F10` | `core` |
| `shortcuts.show` | Show keyboard shortcuts | `F1` | `core` |
| `reopen.closed` | Reopen closed tab or pane | `Ctrl+Shift+Alt+T` | `core` |
| `bookmark.toggle` | Toggle bookmark | `Ctrl+Shift+K` | `core` |
| `bookmark.prev` | Previous bookmark | `Alt+PageUp` | `core` |
| `bookmark.next` | Next bookmark | `Alt+PageDown` | `core` |
| `rules.pause` | Pause or resume automatic rules | `Ctrl+Shift+Z` | `core` |
| `runbooks.toggle` | Show or hide runbooks | `Ctrl+Shift+Alt+B` | `core` |
| `jobs.overview` | Job overview | `Ctrl+Shift+Alt+J` | `core` |
| `workspace.switch` | Switch workspace… | `Ctrl+Shift+Alt+W` | `core` |
| `cockpit.toggle` | Show or hide the host cockpit | `Ctrl+Shift+Alt+H` | `core` |
| `panel.plugin.toggle` | Show or hide a plugin sidebar | `Ctrl+Shift+Alt+G` | `core` |
| `terminal.reset` | Reset terminal |  | `core` |
| `edit.copy.markdown` | Copy selection as Markdown |  | `core` |
| `selection.compare.mark` | Mark selection for comparison |  | `core` |
| `selection.compare.run` | Compare selection with marked output |  | `core` |
| `pane.zoom.reset` | Reset pane zoom |  | `core` |
| `scrollback.save` | Save scrollback to a file |  | `core` |
| `scrollback.view` | Open scrollback in a new pane |  | `core` |
| `bookmark.show` | Show bookmarks |  | `core` |
| `bookmark.clear` | Remove all bookmarks |  | `core` |
| `ssh.shared.disconnect` | Disconnect shared connection |  | `core` |
| `hosts.docs.open` | Open documentation |  | `core` |
| `watch.open` | Watch command… |  | `core` |
| `watch.stop` | Stop watch |  | `core` |
| `editor.history.clear` | Delete the input history of this host |  | `core` |
| `tmux.connect` | Connect with tmux |  | `core` |
| `tmux.reconnect` | Reconnect tmux |  | `core` |
| `tmux.window.new` | New tmux window |  | `core` |
| `tmux.detach` | Detach from tmux |  | `core` |
| `preview.open` | Open preview… | `Ctrl+Shift+Alt+O` | `preview` |
| `preview.selection` | Preview file |  | `preview` |
| `preview.reload` | Read the previewed file again |  | `preview` |
| `preview.find` | Search in the preview |  | `preview` |
| `preview.copy` | Copy from the preview |  | `preview` |
| `preview.source` | Preview: show the text or the formatted view |  | `preview` |
| `preview.wrap` | Preview: wrap long lines |  | `preview` |
| `preview.follow` | Preview: follow the end of the file |  | `preview` |
| `ai.ask` | Ask AI about the selection |  | `ai` |
| `ai.level` | AI level for this pane… |  | `ai` |
| `search.semantic.open` | Semantic search… |  | `core` |
| `search.semantic.delete` | Delete search index… |  | `core` |
| `layout.save.tab` | Save tab as layout… |  | `core` |
| `layout.save.window` | Save window as layout… |  | `core` |
| `layout.save.windows` | Save all windows as layout… |  | `core` |
| `workspace.save` | Save current as workspace… |  | `core` |
| `workspace.leave` | Leave workspace |  | `core` |
| `info.whats-new` | What's new |  | `core` |
| `ui.customize` | Customise the window |  | `core` |
| `hosts.failures` | Failed connections |  | `core` |
| `tab.pin.toggle` | Pin or unpin tab |  | `core` |
| `tab.protect.toggle` | Protect or unprotect tab |  | `core` |
| `tab.duplicate` | Duplicate tab |  | `core` |
| `tab.copy-hosts` | Copy host names |  | `core` |
| `tab.reconnect.all` | Reconnect all |  | `core` |
| `tab.reconnect.ended` | Reconnect ended connections |  | `core` |
| `tab.disconnect.all` | Disconnect all |  | `core` |
| `tab.window.new` | Move tab to new window |  | `core` |
| `tab.close.others` | Close other tabs |  | `core` |
| `tab.close.right` | Close tabs to the right |  | `core` |
| `plugins.commands` | Plugin commands… |  | `core` |
| `links.open` | Open link |  | `core` |
| `links.copy` | Copy link |  | `core` |
| `search.selection` | Search for the selection |  | `core` |
| `hosts.note` | Host note… |  | `core` |
| `ai.toggle` | Show or hide the AI assistant | `Ctrl+Shift+Alt+A` | `ai` |
| `ai.log` | AI request log |  | `ai` |
| `ai.docs` | Create documentation from blocks… |  | `ai` |
| `ai.agent` | AI agent |  | `ai` |
| `ai.panic` | AI agent: panic (stop everything) | `Ctrl+Shift+Alt+S` | `ai` |
| `ai.agent.runbook` | AI agent: write a runbook from this session… |  | `ai` |
| `ai.agent.hostnote` | AI agent: write a host note from this session… |  | `ai` |
| `ai.agent.runbook.case` | AI agent: write a runbook from the case file… |  | `ai` |
| `ai.agent.hostnote.case` | AI agent: write a host note from the case file… |  | `ai` |
| `blocks.copy-output` | Command block: copy output |  | `blocks` |
| `blocks.copy-command` | Command block: copy command |  | `blocks` |
| `blocks.copy-block` | Command block: copy command and output |  | `blocks` |
| `blocks.copy-markdown` | Command block: copy as Markdown |  | `blocks` |
| `blocks.copy-evidence` | Command block: copy as evidence |  | `blocks` |
| `blocks.add-to-case` | Command block: add to case |  | `blocks` |
| `blocks.save-output` | Command block: save output to a file |  | `blocks` |
| `blocks.select-output` | Command block: select output |  | `blocks` |
| `blocks.open-table` | Command block: open as table |  | `blocks` |
| `blocks.mark-compare` | Command block: mark for comparison |  | `blocks` |
| `blocks.compare-marked` | Command block: compare with marked output |  | `blocks` |
| `blocks.run-again` | Command block: run again |  | `blocks` |
| `blocks.create-rule` | Command block: create rule |  | `blocks` |
| `blocks.ask-ai` | Command block: ask AI |  | `blocks` |
| `broadcast.menu` | Broadcast menu | `Ctrl+Shift+B` | `broadcast` |
| `broadcast.input.toggle` | Toggle broadcast input line | `Ctrl+Shift+I` | `broadcast` |
| `broadcast.start.tab` | Broadcast to all panes in this tab |  | `broadcast` |
| `broadcast.start.group` | Broadcast to all panes of the group |  | `broadcast` |
| `broadcast.stop` | Stop broadcast |  | `broadcast` |
| `broadcast.pick` | Broadcast: choose panes… |  | `broadcast` |
| `broadcast.click` | Broadcast: click panes… |  | `broadcast` |
| `broadcast.result` | Broadcast: show last result |  | `broadcast` |
| `broadcast.copy-hosts` | Broadcast: copy host names |  | `broadcast` |
| `broadcast.pane.toggle` | Exclude or include this pane in the broadcast |  | `broadcast` |
| `case.evidence.toggle` | Start or stop the evidence log | `Ctrl+Shift+Alt+L` | `case` |
| `case.open` | Case file… | `Ctrl+Shift+Alt+C` | `case` |
| `case.evidence.logs` | Evidence logs… |  | `case` |
| `case.new` | New case… |  | `case` |
| `case.list` | Open case… |  | `case` |
| `case.add.pane` | Add pane to case |  | `case` |
| `case.add.note` | Add note to case |  | `case` |
| `case.add.bookmarks` | Add bookmarks to case |  | `case` |
| `case.check` | Check case file |  | `case` |
| `case.export` | Export case… |  | `case` |
| `clipboard.history` | Clipboard history… | `Ctrl+Shift+Alt+V` | `clipboard` |
| `files.toggle` | Show or hide the file browser | `Ctrl+Shift+Alt+F` | `files` |
| `filler.insert` | Insert the saved password | `Ctrl+Shift+Alt+K` | `filler` |
| `presentation.toggle` | Presentation mode on or off | `Ctrl+Shift+Alt+P` | `presentation` |
| `relay.share.pane` | Share pane… |  | `relay` |
| `relay.panel` | Show remote access |  | `relay` |
| `relay.stop` | Emergency stop: end all remote connections and shares |  | `relay` |
| `secrets.details` | Secret details… |  | `secrets` |
| `soc.timeline` | Timeline of all panes… |  | `soc` |
| `soc.triage` | Run a triage set… |  | `soc` |
| `soc.decode` | Decode selection |  | `soc` |
| `soc.iocs.find` | Find IOCs |  | `soc` |
| `soc.iocs.block` | Command block: find IOCs in output |  | `soc` |
| `soc.iocs.copy` | Copy IOC |  | `soc` |
| `soc.iocs.copy-defanged` | Copy IOC defanged |  | `soc` |
| `tunnels.list` | SSH tunnels… |  | `tunnels` |
| `tunnels.vpn` | VPN for this pane or turn it off |  | `tunnels` |

## Ids of Patina 2.x

| 2.x action id | 3.0 command id |
|---|---|
| `new_tab` | `tab.new` |
| `new_window` | `window.new` |
| `next_tab` | `tab.next` |
| `prev_tab` | `tab.prev` |
| `move_tab_left` | `tab.move.left` |
| `move_tab_right` | `tab.move.right` |
| `split_below` | `pane.split.down` |
| `split_beside` | `pane.split.right` |
| `close_pane` | `pane.close` |
| `focus_left` | `pane.focus.left` |
| `focus_right` | `pane.focus.right` |
| `focus_up` | `pane.focus.up` |
| `focus_down` | `pane.focus.down` |
| `copy` | `edit.copy` |
| `paste` | `edit.paste` |
| `select_all` | `edit.select-all` |
| `search` | `search.pane` |
| `search_all_panes` | `search.all` |
| `delete_word_left` | `input.word.delete-left` |
| `delete_word_right` | `input.word.delete-right` |
| `word_left` | `input.word.left` |
| `word_right` | `input.word.right` |
| `zoom_in` | `view.zoom.in` |
| `zoom_out` | `view.zoom.out` |
| `zoom_reset` | `view.zoom.reset` |
| `rename_pane` | `pane.rename` |
| `open_settings` | `settings.open` |
| `open_host_list` | `hosts.open` |
| `toggle_broadcast` | `broadcast.menu` |
| `broadcast_input` | `broadcast.input.toggle` |
| `toggle_editor` | `editor.toggle` |
| `connect_to_host` | `hosts.connect` |
| `prev_prompt` | `prompt.prev` |
| `next_prompt` | `prompt.next` |
| `prev_failed_prompt` | `prompt.failed.prev` |
| `next_failed_prompt` | `prompt.failed.next` |
| `command_palette` | `palette.open` |
| `maximize_pane` | `pane.maximize` |
| `move_pane_left` | `pane.move.left` |
| `move_pane_right` | `pane.move.right` |
| `move_pane_up` | `pane.move.up` |
| `move_pane_down` | `pane.move.down` |
| `focus_bars` | `bars.focus` |
| `open_snippets` | `snippets.open` |
| `rename_tab` | `tab.rename` |
| `close_tab` | `tab.close` |
| `context_menu` | `menu.context` |
| `show_shortcuts` | `shortcuts.show` |
| `reopen_closed` | `reopen.closed` |
| `toggle_bookmark` | `bookmark.toggle` |
| `prev_bookmark` | `bookmark.prev` |
| `next_bookmark` | `bookmark.next` |
| `toggle_evidence_log` | `case.evidence.toggle` |
| `pause_automatic` | `rules.pause` |
| `open_case` | `case.open` |
| `toggle_runbooks` | `runbooks.toggle` |
| `job_overview` | `jobs.overview` |
| `toggle_presentation` | `presentation.toggle` |
| `switch_workspace` | `workspace.switch` |
| `toggle_host_cockpit` | `cockpit.toggle` |
| `toggle_files` | `files.toggle` |
| `toggle_ai` | `ai.toggle` |
| `insert_password` | `filler.insert` |
| `toggle_plugin_panel` | `panel.plugin.toggle` |
| `clipboard_history` | `clipboard.history` |

Commands that had no shortcut in 2.x (the palette and menu entries) are new ids: `terminal.reset`,
`edit.copy.markdown`, `selection.compare.mark`, `scrollback.save`, `bookmark.show`, `tmux.connect`,
`case.new`, `soc.decode`, `soc.iocs.find`, `preview.open`, `preview.find`, `broadcast.start.tab`, `ai.log`, `layout.save.tab`, `workspace.save`, `info.whats-new`,
`tab.pin.toggle`, `tab.close.others`, `relay.share.pane`, `tunnels.vpn` (2.x: `vpn.pane`), `blocks.copy-output`, …; all of them
show up in the palette and in Settings → General → Keyboard shortcuts, where they can be given a chord.
`[menu] hidden` uses the same ids (`pane.split.down`, `blocks.run-again`).
