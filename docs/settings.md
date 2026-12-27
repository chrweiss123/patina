# Settings

Open with the gear in the title bar, the context menu entry "Settings" or
Ctrl+Comma. Changes apply immediately and are written to the
[configuration file](configuration.md). Long lists (snippets, layouts, host
lists) scroll in a box of their own; like the shortcut list, they build only
the rows near the visible part, so thousands of entries stay smooth.

| Page               | Option                 | Values (default first)                              |
|--------------------|------------------------|-----------------------------------------------------|
| General            | Language               | Automatic, English, Deutsch                         |
| General            | Check for updates automatically | on / off                                   |
| General            | Check for updates now  | button: one check at once, the result shows below it (also with the automatic check off) |
| General            | Restore session        | on / off                                            |
| General            | Keep shells running in the background | off / on (see [Persistent sessions](persistent-sessions.md)) |
| General            | One Patina for all windows | on / off (see [One Patina, dropdown window](windows.md#one-patina-dropdown-window)) |
| General            | Dropdown window        | height, width, screen, always on top, hide when another app gets the focus |
| General            | Animations             | on / off (subtle fades; also off when GNOME animations are off or `PATINA_NO_ANIMATIONS=1`) |
| Appearance         | Colour scheme          | Patina Dark, Patina Light, Follow system, the other built-in schemes and your own (see [Colour schemes](colour-schemes.md)) |
| General            | Log level              | info (error, warn, info, debug, trace; `PATINA_LOG` wins) |
| Appearance         | Font                   | bundled JetBrains Mono, or DejaVu Sans Mono / an installed monospace font |
| Appearance         | Font size              | 14 (8 to 32)                                        |
| Appearance         | Ligatures              | off / on (`=>`, `==`, `<=` as one symbol where the font has them; see [Font](fonts.md#ligatures)) |
| Appearance         | Interface size         | 100 % (70 to 200 %): bars, buttons, dialogs; the terminal text keeps its own size (HiDPI scaling comes from the desktop). − and + step by 10; a typed value applies on Enter or when the field is left (Escape or an invalid value keeps the old one) |
| Appearance         | Background opacity     | 100 % (30 to 100 %): below 100 the terminal area is see-through, see [Transparency](colour-schemes.md#transparency) |
| Appearance         | Blur behind the terminal | off / on (KDE Plasma on Wayland only)             |
| Appearance         | Software rendering     | off / on: draw without the graphics card (after a restart; see [Troubleshooting](troubleshooting.md#drawing-is-slow-or-the-window-stays-empty)) |
| Terminal           | Cursor shape           | Block, Beam, Underline                              |
| Terminal           | Cursor blink           | off / on                                            |
| Terminal           | Scrollback lines       | 10000 (0 to 100000)                                 |
| Terminal           | Shell integration      | on / off (command blocks; takes effect for new panes) |
| Terminal           | Notify when long commands finish | on / off: a notice in the window and a tab mark (see [Notifications](notifications.md)), and the minimum duration in seconds (10; 1 to 3600) |
| Terminal           | Also as a desktop notification | off / on (`notify-send`; local panes with the shell integration only) |
| Terminal           | Copy on select         | off / on (also copies to the clipboard; the primary selection is always set) |
| Terminal           | Highlight user@host    | on / off (see [user@host in the prompt](user-host.md)) |
| Terminal           | Show images            | on / off (kitty graphics, Sixel; see [Images](images.md)) |
| Terminal           | Also in ssh panes      | off / on (only with images on)                      |
| Terminal           | Input editor           | off / on; suggestions on / off; input history: Kept on disk, This session only, Off; commands kept per host (1000; 10 to 10000); delete one host's history or all (see [Input editor](input-editor.md)) |
| Terminal           | Saved evidence logs    | button "Show evidence logs…": search, read and export (see [Evidence log](evidence-log.md)) |
| Terminal           | Start automatically for hosts | empty (never); host patterns separated by commas, as for live hosts |
| Terminal           | Redact by default      | tokens and passwords; also IP addresses, host names, user names, e-mail addresses, own patterns (see [Redaction](evidence-log.md#redaction)) |
| Terminal           | Own patterns           | empty; regular expressions, one per line, at most 16 |
| Terminal           | Folder for evidence logs | in "Advanced": empty = `$XDG_DOCUMENTS_DIR/patina-protokolle`; or an absolute path |
| Terminal           | Delete evidence logs after | in "Advanced": off / 1 to 365 days |
| Terminal           | Kitty keyboard protocol | in "Advanced": on / off (programs that ask for it get every key with its modifiers unambiguously; off: classic xterm keys for all programs) |
| Profiles           | list, editor           | new, duplicate, delete; name, shell, arguments, start directory, colour scheme, variables; use for new tabs (see [Profiles](profiles.md)) |
| Snippets           | list, editor           | new, duplicate, move, delete; name, description, text with `{{placeholders}}`, send Enter; show in: host names, host lists or groups, profiles, local panes (see [Snippets](snippets.md)) |
| Hosts & Broadcast  | Sources                | SSH config, host lists, history, Teleport: each on / off (Teleport is only asked when `tsh` is installed and logged in) |
| Hosts & Broadcast  | Hosts per tab          | 12 (1 to 64)                                        |
| Hosts & Broadcast  | Layout                 | Grid, spread over tabs; All in one tab              |
| Hosts & Broadcast  | Keep panes open when a connection ends | on / off (off: a host pane closes when ssh/tsh ends) |
| Hosts & Broadcast  | Shared ssh connections | Share one connection per host: on / off; Keep an unused connection open for: 5 min (30 s to 1 h); Not for these hosts: host patterns; read only when the system policy forbids it (see [Shared ssh connections](ssh-sharing.md)) |
| Hosts & Broadcast  | Broadcast on for opened groups | on / off                                    |
| Hosts & Broadcast  | Live host pattern      | `-live-`, comma-separated (see [Live hosts](live-hosts.md)); a test field shows whether a name counts as live |
| Hosts & Broadcast  | Commands that need confirmation | built-in list, one per line; "Reset to defaults" |
| Hosts & Broadcast  | History                | number of entries; "Clear history" (asks first)     |
| Hosts & Broadcast  | Host lists             | new, edit (name, user: none / own / other, hosts with optional `user@host`, only on this device), delete (asks first) |
| Hosts & Broadcast  | Host notes             | one per line, "Save notes" / "Revert notes" (see [Host notes](hosts.md#host-notes)) |
| Hosts & Broadcast  | Saved broadcast selections | add, edit (name, hosts, patterns), delete (see [Saved selections and the broadcast history](broadcast.md#saved-selections-and-the-broadcast-history)) |
| Hosts & Broadcast  | Broadcast input line   | Compare outputs after input line commands: on / off (see [Comparing the outputs](broadcast.md#comparing-the-outputs)); Keep the broadcast history after a restart: off / on; "Clear broadcast history" |
| Tunnels            | list, editor           | add, delete; name, kind, SSH host (or choose from your hosts), user, SSH port, jump hosts, listen address and port, target host and port; read only when the system policy allows no tunnels (see [SSH tunnels](tunnels.md)) |
| VPN                | Import, Profiles       | import a WireGuard `.conf` file (keys into the keyring), remove a profile (asks first); read only when the system policy forbids the VPN (see [VPN for a pane](vpn.md)) |
| Performance meter  | values, order, thresholds, interval, VPN by type, VPN names | off; see [Performance meter](performance-meter.md) |
| Extras             | copy, paste, hosts, display and control | each off / on (see [Extras](extras.md)) |
| Extras             | Context menu           | a tick per entry of the pane menu and the command block menu; "Show all again" (see [Context menu](extras.md#context-menu)) |
| Keyboard shortcuts | all actions ([list](shortcuts.md)) | change by pressing the new keys (Backspace: no shortcut); conflicts are reported; reset one or all |
| Rules              | Automatic runs, allow list, rules, rule log | automatic runs off; rule list with form editor and dry run, suggestions of plugins (see [Rules](rules.md)) |
| Plugins            | Plugins                | on / off (off: no plugin is loaded); install from file, installed plugins as tiles, the page of a plugin (its settings, rights, servers, channels and token, about), remove, activity (see [Plugins](plugins.md)) |
| Plugins            | Repositories           | Fetch, available plugins (install, update, replace), the repositories (add with Check, switch off, remove), check for plugin updates once a day: off / on (see [Plugin repositories](plugins.md#plugin-repositories)) |
| Export & Import    | Export, Import         | areas and file; preview of the changes, Merge or Replace per area (see [Export and import](export-import.md)) |
| Policy             | –                      | read only: what the [system policy](policy.md) holds, or that there is none |

The live host pattern and the command list are applied after a short pause
in typing, when you switch pages or when you close the dialog. Host lists and
notes (`$XDG_CONFIG_HOME/patina/hosts.toml`) and the history
(`$XDG_STATE_HOME/patina/host-history.json`) are separate files, mode 600:
Save, Delete and Clear write them at once. Before a save rewrites a
`hosts.toml` with content Patina cannot keep (comments, unknown keys or
tables, lists without a name or with a duplicate name, notes it drops), the file is first
copied to `hosts.toml.bak`, as for `config.toml`. Every file Patina keeps is listed in
[Files and formats](formats.md).

"Follow system" reads the desktop's `color-scheme` from the XDG desktop
portal (`org.freedesktop.portal.Settings`, namespace `org.freedesktop.appearance`:
dark, light or no preference) and then listens to its change signal, so a
switch on the desktop shows at once. Both go through `gdbus` (part of GLib; a
local process with a fixed argument list, no shell), which runs only while
something follows the system. "No preference" (what GNOME reports for its
light style) is decided like `default` below. Without a portal (or without
`gdbus`) Patina asks `gsettings` for `color-scheme` (`prefer-dark`,
`prefer-light`), then looks at `$GTK_THEME`. If `color-scheme` is `default`
(what GNOME Settings writes for "Light"), the `gtk-theme` setting decides: a
name containing "dark" means dark, any other name light. Without any of these
hints it falls back to dark. Without a portal Patina asks again every 30
seconds in the background while "Follow system" is selected; a failed or slow
call changes nothing. With a fixed scheme nothing is checked.

A shortcut must include Ctrl or Alt (F1 to F12 are exempt). Not assignable:
Escape, Enter, Alt+C (search bar) and, without Shift/Alt, Ctrl plus a letter,
Space, 2 to 8 or one of `@ [ \ ] ^ / ?` (terminal control codes such as
Ctrl+C). Ctrl+Shift with a symbol that produces a control code (Ctrl+Shift+-
is Ctrl+_, undo in readline) always goes to the terminal.

## Searching the settings

The field at the top of the sidebar searches every page. Ctrl+F (only while
the settings are open) puts the focus there; in the shell Ctrl+F stays cursor
forward. From 2 characters on, the page area lists the options that match, at
most 50, each with its page and section and a mark when it sits in the page's
"Advanced" block. The search knows the labels in English and German, whichever
language is shown, and a few other words ("sprung" or "bastion" find the jump
hosts of a tunnel). Enter opens the first hit; a click or Enter on a hit opens
it. Its page is shown, its "Advanced" block opened if needed, and the row or
section is highlighted and scrolled into view until the next change. Esc
empties the field first and leaves it the second time; choosing a page in the
sidebar also ends the search.

Only the texts of Patina are searched, never your hosts, snippets, profiles or
tunnels. The query stays in the dialog and is not saved.

## Advanced

Options most people set once or never sit in a block "Advanced" at the end of
their page, closed each time the dialog opens. Its header says how many of
them differ from the default ("· 2 changed"), so a changed value is never
hidden without a trace. Enter or a click opens it and scrolls it into view.
Rows that the [system policy](policy.md) holds and options that matter for
security always stay outside the block.

| Page              | In "Advanced"                                                    |
|-------------------|------------------------------------------------------------------|
| General           | One Patina for all windows, log level                            |
| Appearance        | Blur behind the terminal, software rendering                     |
| Terminal          | Shell integration, highlight user@host, the minimum duration of "Notify when long commands finish", folder for evidence logs, delete evidence logs after, kitty keyboard protocol |
| Performance meter | Interval, thresholds, sources (VPN, network, disk, mount point, temperature, graphics card), VPN names |
| Profiles          | Arguments and environment variables of each profile              |
| Snippets          | "Show in" of each snippet                                        |
| Hosts & Broadcast | Sources, keep panes open when a connection ends, broadcast on for opened groups, broadcast input line |
| Tunnels           | User, SSH port, jump hosts and listen address of each tunnel     |
| Extras            | Word boundaries for double click                                 |
| Rules             | Rule log                                                         |
| Plugins           | Install from file (an error of a dropped file shows outside the block) |

## Languages

English and German. The language follows the system locale (the first non-empty of
`LC_ALL`, `LC_MESSAGES`, `LANG` decides; anything but German means English) and can be
overridden under Settings, General, Language.
