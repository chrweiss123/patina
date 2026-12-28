# Settings

Open with the gear in the title bar, the context menu entry "Settings" or
Ctrl+Comma. Changes apply immediately and are written to the
[configuration file](configuration.md). Long lists (snippets, layouts, host
lists) scroll in a box of their own; like the shortcut list, they build only
the rows near the visible part, so thousands of entries stay smooth.

| Page               | Option                 | Values (default first)                              |
|--------------------|------------------------|-----------------------------------------------------|
| General            | Language               | Automatic, English, Deutsch (see [Languages](#languages)) |
| General            | Check for updates automatically | on / off; "Check for updates now" checks once, also with the automatic check off |
| General            | Restore session at startup | on / off                                        |
| General            | Keep shells running in the background | off / on (see [Persistent sessions](persistent-sessions.md)) |
| General            | Animations             | on / off (subtle fades; also off when GNOME animations are off or `PATINA_NO_ANIMATIONS=1`) |
| General            | Dropdown window        | height, width, screen, always on top, hide when another app is focused (see [windows](windows.md#one-patina-dropdown-window)) |
| General            | One Patina for all windows | on / off                                        |
| General            | Log level              | info (error, warn, info, debug, trace; `PATINA_LOG` wins) |
| Appearance         | Color scheme           | Patina Dark, Patina Light, Follow system, the other built-in schemes and your own (see [Colour schemes](colour-schemes.md)) |
| Appearance         | Font                   | bundled JetBrains Mono, DejaVu Sans Mono or an installed monospace font; size 14 (8 to 32); ligatures off / on (see [Font](fonts.md)) |
| Appearance         | Interface size         | 100 % (70 to 200 %): bars, buttons, dialogs; the terminal text keeps its own size. − and + step by 10 |
| Appearance         | Transparency           | background opacity 100 % (30 to 100 %); blur behind the terminal off / on (see [Transparency](colour-schemes.md#transparency)) |
| Appearance         | Software rendering     | off / on: draw without the graphics card (after a restart; see [Troubleshooting](troubleshooting.md#drawing-is-slow-or-the-window-stays-empty)) |
| Terminal           | Cursor                 | Block, Beam, Underline; blink off / on              |
| Terminal           | Scrollback and selection | 10000 lines (0 to 100000); copy on select off / on (the primary selection is always set) |
| Terminal           | Images                 | on / off; also in ssh panes off / on (see [Images](images.md)) |
| Terminal           | Log highlighting       | off / on (see [Log highlighting](log-highlighting.md)) |
| Terminal           | Notifications          | notify when long commands finish on / off, only for commands that ran at least 10 s (1 to 3600); also as a desktop notification off / on (see [Notifications](notifications.md)) |
| Terminal           | Input editor           | off / on; suggestions on / off; input history: Kept on disk, This session only, Off; commands kept per host 1000 (10 to 10000); delete a host's history (see [Input editor](input-editor.md)) |
| Terminal           | Evidence log           | start automatically for hosts, "Show evidence logs…", redact by default, own patterns, folder, delete after (see [Evidence log](evidence-log.md#settings-and-config)) |
| Terminal           | Presentation mode      | what is masked; all ticked (see [Presentation mode](presentation-mode.md)) |
| Terminal           | Shell                  | shell integration on / off (for new panes); highlight user@host in the prompt on / off; git info in the pane header on / off; guard CSV copies against formulas on / off |
| Terminal           | Keyboard               | kitty keyboard protocol on / off (off: classic xterm keys for all programs) |
| Performance meter  | values, order, clock, thresholds, interval, sources, VPN names | off (see [Performance meter](performance-meter.md)) |
| Profiles           | list, editor           | name, shell, start directory, color scheme, arguments, environment variables; use for new tabs (see [Profiles](profiles.md)) |
| Snippets           | list, editor           | name, description, text with `{{placeholders}}`, send Enter, show in (see [Snippets](snippets.md)) |
| Layouts            | When Patina starts, saved layouts, workspaces | on start: Last session, Start layout, Both (see [Layouts](layouts.md), [Workspaces](workspaces.md)) |
| Hosts & Broadcast  | Groups                 | 12 hosts per tab (1 to 64); layout: grid spread over tabs, or all in one tab; keep panes open when a connection ends on / off |
| Hosts & Broadcast  | Shared ssh connections | on / off; keep an unused connection open for 5 min (30 s to 1 h); not for these hosts (see [Shared ssh connections](ssh-sharing.md)) |
| Hosts & Broadcast  | Live hosts             | pattern `-live-`, a test field, the commands that need confirmation (see [Live hosts](live-hosts.md)) |
| Hosts & Broadcast  | History, host lists, host notes, saved broadcast selections | see [Hosts](hosts.md) and [Broadcast](broadcast.md) |
| Hosts & Broadcast  | Sources                | SSH config, host lists, history, Teleport: each on / off (Teleport only with `tsh` installed and logged in) |
| Hosts & Broadcast  | Broadcast, broadcast input line | broadcast on for opened groups on / off; compare outputs on / off; keep the broadcast history after a restart off / on |
| Tunnels            | list, editor           | see [SSH tunnels](tunnels.md)                       |
| VPN                | Import, Profiles       | import a WireGuard `.conf` file, remove a profile (see [VPN for a pane](vpn.md)) |
| Remote access      | this device, pairing, devices, relays, reachability, paths, sharing | see [Paired devices](remote-devices.md), [Relays and the direct path](remote-paths.md), [Live sharing](sharing.md) |
| Extras             | copy and paste, hosts and groups, display and control, context menu | each off / on (see [Extras](extras.md)) |
| Keyboard shortcuts | all actions ([list](shortcuts.md)) | change by pressing the new keys (Backspace: no shortcut); conflicts are reported; reset one or all |
| Rules              | automatic runs, allow list, rules, rule log | automatic runs off (see [Rules](rules.md)) |
| Team library       | libraries, add a library | see [Team library](team-library.md)               |
| Plugins            | plugins, repositories, install from file | see [Plugins](plugins.md)                  |
| AI assistant       | assistant, providers, classification levels, redaction, semantic search | all off (see [AI assistant](ai-assistant.md), [Semantic search](semantic-search.md)) |
| Export & Import    | Export, Import         | see [Export and import](export-import.md)           |
| Policy             | –                      | read only: what the [system policy](policy.md) holds, or that there is none |

Rows the system policy holds are read only and say so. The live host pattern and the command
list apply after a short pause in typing. Host lists and notes (`hosts.toml`) and the history
(`host-history.json`) are files of their own: Save, Delete and Clear write them at once. Every
file Patina keeps is listed in [Files and formats](formats.md).

Which keys a shortcut may use: see [Keyboard shortcuts](shortcuts.md#changing-shortcuts).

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
| Terminal          | Shell (shell integration, highlight user@host, git info, CSV guard), the minimum duration of notifications, folder for evidence logs, delete evidence logs after, kitty keyboard protocol |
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
