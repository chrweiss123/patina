# Commands

Everything Patina can do is a **command** with an id such as `tab.new`, `pane.split.right` or
`ai.ask`. One registry holds them all. The keyboard shortcuts, the command palette, the context
menus, plugins and Lua scripts read it, and a command is run the same way whoever asks for it:
known? its module on? its `when` true here? may the caller (the user, a plugin, a script, the AI)
run it? Then it runs.

## What a command has

- **id**: lower-case words joined by dots (`[a-z0-9._-]`), the category first (`tab.new`,
  `broadcast.stop`). Ids of plugin commands are `plugin.<plugin>.<command>`.
- **owner**: the module that offers it, `core` for the shell itself. The features that become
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
  answers on the Rights page apply to commands too.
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
[Configuration file](configuration.md)) and are set in Settings → Keyboard shortcuts, which lists
all commands. A chord that two commands have is allowed: the one you set wins and both rows are
marked. Patina 3.0 does not read the ids of 2.x; a line with an unknown id is reported and left out.
A plugin never takes a chord that is already used.

## Where a command is offered

The command palette lists the commands that apply to the focused pane right now, with their
chord, and finds them by their English or German title. The context menus keep their layout; an
entry that is a plain command carries the command's id, which is also the id in `[menu] hidden`.
Per-item lines (one tab, one profile, one snippet, one layout, one workspace, one tunnel, one VPN
profile, one colour scheme, one host list, one bookmark, one closed tab, one saved broadcast
selection) stay lines of the palette that call the same code; they become commands with an
argument when their module lands.

## Context keys

Yes or no: `pane.is_ssh`, `selection`, `key.bare`, `pane.alt_screen`, `pane.prompt_marks`, `pane.failed_blocks`, `pane.recordable`, `pane.password_prompt`, `pane.bookmarks`, `pane.zoomed`, `pane.viewer`, `pane.shared_connection`, `pane.host_docs`, `pane.watchable`, `pane.watching`, `pane.editor_history`, `pane.block`, `pane.block_table`, `pane.block_rerun`, `tabs.several`, `panes.several`, `panes.maximised`, `windows.several`, `bars`, `closed.any`, `automatic`, `tmux.can_connect`, `tmux.can_reconnect`, `tmux.attached`, `broadcast.on`, `pane.broadcast_member`, `broadcast.grouped`, `broadcast.result`, `tunnels.any`, `workspace.active`, `tab.hosts_copy`, `tab.hosts_any`, `tab.hosts_stopped`, `tab.hosts_running`, `tab.has_right`, `setting.copy_markdown`, `setting.copy_whole_block`.

Text: `pane.kind`, `pane.host`, `focus`, `os`.

`module.<id>.enabled` is true for every module that is on (`ai`, `files`, `case`, `secrets`, `checks`, `soc`, `relay`, `broadcast`, `agents`, `tunnels`, `blocks`, `filler`, `presentation`, `clipboard`, `preview`).
A key that is not set is false (or empty text), so a typo in a `when` hides a command instead of
showing it.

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
show up in the palette and in Settings → Keyboard shortcuts, where they can be given a chord.
`[menu] hidden` uses the same ids (`pane.split.down`, `blocks.run-again`).
