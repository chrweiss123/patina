# First steps

Start Patina from the application menu or with `patina` in a terminal. The
first window opens with one tab and your usual shell in your home folder. When
you close Patina, it remembers the windows, tabs and panes and brings them back
at the next start (see [Session](session.md)); screen contents are never saved.

## The most important keys

All of them can be changed in the settings.

| Shortcut | Action |
|---|---|
| Ctrl+Shift+T | New tab |
| Ctrl+Shift+E / Ctrl+Shift+O | Split the pane to the right / below |
| Alt+Arrow keys | Focus the neighbouring pane |
| Ctrl+Shift+W | Close the pane |
| Ctrl+Shift+C / Ctrl+Shift+V | Copy / paste |
| Ctrl+Shift+F | Search |
| Ctrl+Shift+P | Command palette: everything Patina can do |
| Ctrl+Shift+H | Connect to a host |
| Ctrl+Shift+B | Broadcast menu |
| Ctrl+Shift+Up / Down | Previous / next prompt |
| Ctrl+Comma | Settings |
| F1 | All shortcuts, searchable |

Programs that use the mouse (vim, htop, mc, tmux) get the clicks; hold Shift to
select text anyway. More in [Keyboard shortcuts](shortcuts.md),
[Mouse](mouse.md) and [Keyboard operation](keyboard-operation.md).

## Split the window

Ctrl+Shift+E puts a new pane to the right of the focused one, Ctrl+Shift+O
below it. Drag a divider to change the sizes, Alt+Arrow keys move the focus,
Ctrl+Shift+X shows one pane alone and brings the others back. Everything about
panes, tabs and windows is in [Panes and tabs](panes-and-tabs.md). A layout is
at most 32 levels deep; a split beyond that shows a notice instead.

## Open a host

Ctrl+Shift+H opens the quick picker with the hosts of `~/.ssh/config`, your
host lists and the hosts you used before. Type a few letters, press Enter, and
the host opens in a new pane with `ssh` (started directly, never through a
shell). Several hosts open as a group, ready for a broadcast. A host no source
knows (also `user@host`) is offered as "Connect to …". See [Hosts](hosts.md)
and [Groups and broadcast](broadcast.md).

## Find any action: the command palette

Ctrl+Shift+P searches everything Patina can do: actions with their shortcuts,
settings pages, open tabs, host lists, snippets and profiles. If you remember
only part of a name, type that. See [Command palette](command-palette.md).

## Help and settings

- **F1** (or Ctrl+Shift+?) lists every shortcut, searchable by name or key;
  Enter runs the action. In full-screen programs (mc, htop, vim) F1 stays with
  the program; Ctrl+Shift+? always opens the list.
- **Settings**: the gear in the title bar, Ctrl+Comma or the context menu
  (right click). Changes apply at once. The search field finds an option by
  name. See [Settings](settings.md).
- **Command blocks**: with the shell integration (on by default for local
  bash, zsh and fish), every command gets a quiet frame with its duration and exit code,
  and Ctrl+Shift+Up / Down jump between prompts. See
  [Command blocks](command-blocks.md).

## Where your files are

| Folder | What is in it |
|---|---|
| `~/.config/patina/` | `settings.toml` and `config.toml` (settings, shortcuts, profiles), `inventory.json` (your hosts, tags and groups), snippets, layouts, rules, tunnels, `bars.toml`, `modules.toml`, `rights.toml`, your colour schemes |
| `~/.local/state/patina/` | the session, histories, the log `patina.log` and crash reports |
| `~/.local/share/patina/` | installed plugins and their data, team libraries, the encrypted [secrets vault](secrets.md) |
| `~/Documents/patina-protokolle/` | [evidence logs](evidence-log.md), only when you start one (the folder can be changed) |

The folders follow `$XDG_CONFIG_HOME`, `$XDG_STATE_HOME` and `$XDG_DATA_HOME`
when those are set. Folders have mode 700 and files mode 600: only you can read
them. Every file and folder is listed in [Files and formats](formats.md). Coming from Patina 2.x? Your old
folders were renamed to `patina.vor-3.0` at the first start: [Upgrading to 3.0](upgrading-to-3.md). To
take your setup to another computer, use [Export and import](export-import.md).

## Next

- [Panes and tabs](panes-and-tabs.md)
- [Hosts](hosts.md) and [SSH tunnels](tunnels.md)
- [Profiles](profiles.md) and [Snippets](snippets.md)
- [Colour schemes](colour-schemes.md) and [Font](fonts.md)
- [Customise the window](customize.md) and [Modules](modules.md)
- [FAQ](faq.md) and [Troubleshooting](troubleshooting.md)
