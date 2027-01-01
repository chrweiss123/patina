# Settings

Open with the gear in the title bar, the context menu entry "Settings" or
Ctrl+Comma. Changes apply immediately (except on the pages with a lock, see
[Saving](#saving)) and are written to `settings.toml` (the plain values) and the
[configuration file](configuration.md) (the rest).

The pages General, Appearance, Terminal and Advanced and the search are generated from one
schema of all settings: each option has a title, a help text, its default, its bounds and
the condition under which it shows. Another module or plugin that adds options gets its own
section the same way; its values are kept as `plugin.<id>.<key>`.

## The settings window

The settings open as a panel over the Patina window: a header with the title and the
version, the search field, the navigation at the left and the page at the right. The
navigation has twelve groups, each with an icon: General, Appearance, Terminal, Keyboard
shortcuts, Hosts & Broadcast, Connections, Modules, AI assistant, Security & privacy (Secrets,
Privacy, Policy, Rights), Relay & sharing, Plugins and Advanced. A group with more than one
page shows its pages indented below it while it is chosen. A lock marks the pages that
change what Patina may do (AI assistant, Security & privacy, Relay & sharing, Plugins):
they save differently, see [Saving](#saving). The page has a title and a line that says what
it is for, and its settings stand in cards; from a window width of 1100 pixels (at interface
size 100 %) the cards stand in two columns. The path of the settings file is at the bottom
right, with a grip to resize the panel.

- **Size and place**: drag the right or bottom edge or the corner to resize the
  panel, drag its title ("Settings" or the section's name) to move it. The
  smallest panel is 640 × 420 pixels (at interface size 100 %); in a smaller
  window it shrinks with the window. Size and place are kept in
  `config.toml` (`general.settings_width`, `settings_height`, `settings_x`,
  `settings_y`) and come back the next time, on X11 and Wayland alike: the
  panel lives inside the Patina window, so it needs no window position from the
  desktop. A double click on the title brings back the preferred size,
  centred. These keys belong to the machine and are never exported.
- **Changed values**: a row whose value differs from the default says "changed · reset"
  and "Default: …"; "reset" puts back the default of that one option and leaves
  everything else as it is.
- **Locked values**: a control the [system policy](policy.md) holds shows a
  lock, is greyed out, says "Set by the system policy." and offers no "Reset".
- **Not set up**: options of a feature that is not set up stay hidden, in the
  page and in the search. The AI classification levels, the redaction before
  sending and the semantic search show once an AI provider exists.

Keys: Tab and Shift+Tab move between the search field, the navigation, the controls
of the page, the confirm bar and the close button. Up and Down move between the
navigation entries (and Left and Right between the buttons of a choice); Enter or Space
press the control with the focus (also "reset"). Ctrl+F, or / outside a text field,
goes to the search field, Esc closes the panel (in a text field it leaves the field first). Long lists (snippets, layouts, host
lists) scroll in a box of their own; like the shortcut list, they build only
the rows near the visible part, so thousands of entries stay smooth.

## Saving

Most pages apply a change at once and write it: a message at the bottom says "Saved: …"
with an "Undo" that puts the old value back (and writes it) for a few seconds.

The pages with a lock (AI assistant, Security & privacy, Relay & sharing, Plugins) do not
change anything at once. Their changes collect in a bar at the bottom ("2 changes: …" with
"Discard" and "Apply"); the changed fields say "changed (not applied yet)". Nothing is written
before "Apply". Closing the settings, choosing another page or ending Patina with changes
waiting opens the dialog "Unsaved changes" with "Cancel", "Discard" and "Apply" (Esc cancels;
Enter applies only when you moved to the button with Tab). Actions (installing or removing a
plugin, pairing, deleting) are no setting changes: they run when you press their button and
keep their own confirmation.

| Section › page | Option | Values (default first) |
|---|---|---|
| General | Language | Automatic, English, Deutsch (see [Languages](#languages)) |
| General | Check for updates automatically | on / off; the Updates card above it checks once ("Check for updates now", also with the automatic check off), updates and shows the update log (see [Updates](updates.md)) |
| General | Restore session at startup | on / off |
| General | Keep shells running in the background | off / on (see [Persistent sessions](persistent-sessions.md)) |
| General | Show "What's new" after updates | on / off (see [What's new](updates.md#whats-new)) |
| General | Animations | on / off (subtle fades; also off when GNOME animations are off or `PATINA_NO_ANIMATIONS=1`) |
| General | Dropdown window | height, width, screen, always on top, hide when another app is focused (see [windows](windows.md#one-patina-dropdown-window)) |
| General › Layouts | When Patina starts, saved layouts, workspaces | on start: Last session, Start layout, Both (see [Layouts](layouts.md), [Workspaces](workspaces.md)) |
| Appearance | Color scheme | Patina Dark, Patina Light, Follow system, the other built-in schemes and your own (see [Colour schemes](colour-schemes.md)) |
| Appearance | Accent color | the scheme's own accent (empty), a preset (blue, green, violet, orange, rose) or any `#RRGGBB`; replaces the accent of every scheme, shows the readability and, if needed, the adjusted color; Reset to default (see [Theme editor](colour-schemes.md#theme-editor-and-accent-colour)) |
| Appearance › Theme | your own color schemes | create, edit with live preview and contrast warnings, duplicate, delete, import, export (see [Theme editor](colour-schemes.md#theme-editor-and-accent-colour)) |
| Appearance | Font | bundled JetBrains Mono, DejaVu Sans Mono or an installed monospace font; size 14 (8 to 32); ligatures off / on (see [Font](fonts.md)) |
| Appearance | Interface size | 100 % (70 to 200 %): bars, buttons, dialogs; the terminal text keeps its own size. − and + step by 10 |
| Appearance | Transparency | background opacity 100 % (30 to 100 %); blur behind the terminal off / on (see [Transparency](colour-schemes.md#transparency)) |
| Appearance › Performance meter | values, order, clock, more time zones, thresholds, interval, sources, VPN names | off (see [Performance meter](performance-meter.md)) |
| Terminal | Cursor | Block, Beam, Underline; blink off / on |
| Terminal | Scrollback and selection | 10000 lines (0 to 100000); copy on select off / on (the primary selection is always set); clipboard history 15 min (off, 5, 15, 60; see [Clipboard history](clipboard-history.md)) |
| Terminal | Images | on / off; also in ssh panes off / on (see [Images](images.md)) |
| Terminal | Log highlighting | off / on (see [Log highlighting](log-highlighting.md)); timestamps in UTC and local time on hover on / off (see [Time zones](time-zones.md)) |
| Terminal | Notifications | notify when long commands finish on / off, only for commands that ran at least 10 s (1 to 3600); also as a desktop notification off / on (see [Notifications](notifications.md)); watch coding agents on / off, also count silence as waiting after 60 s (Off, 10 to 3600) (see [Coding agents](coding-agents.md)) |
| Terminal | Input editor | off / on; suggestions on / off; input history: Kept on disk, This session only, Off; commands kept per host 1000 (10 to 10000); delete a host's history (see [Input editor](input-editor.md)) |
| Terminal | Evidence log | start automatically for hosts, "Show evidence logs…", redact by default, own patterns, folder, delete after (see [Evidence log](evidence-log.md#settings-and-config)) |
| Terminal | Shell | shell integration on / off (for new panes); highlight user@host in the prompt on / off; git info in the pane header on / off; file browser follows the pane's folder on / off; guard CSV copies against formulas on / off |
| Terminal | Keyboard | kitty keyboard protocol on / off (off: classic xterm keys for all programs) |
| Terminal › Profiles | list, editor | name, shell, start directory, color scheme, arguments, environment variables; use for new tabs (see [Profiles](profiles.md)) |
| Keyboard shortcuts | all actions ([list](shortcuts.md)) | change by pressing the new keys (Backspace: no shortcut); conflicts are reported; reset one or all |
| Hosts & Broadcast | Groups | 12 hosts per tab (1 to 64); layout: grid spread over tabs, or all in one tab; keep panes open when a connection ends on / off |
| Hosts & Broadcast | Shared ssh connections | on / off; keep an unused connection open for 5 min (30 s to 1 h); not for these hosts (see [Shared ssh connections](ssh-sharing.md)) |
| Hosts & Broadcast | Live hosts | pattern `-live-`, a test field, the commands that need confirmation (see [Live hosts](live-hosts.md)) |
| Hosts & Broadcast | History, host lists, host notes, saved broadcast selections | see [Hosts](hosts.md) and [Broadcast](broadcast.md) |
| Hosts & Broadcast | Sources | SSH config, host lists, history, Teleport: each on / off (Teleport only with `tsh` installed and logged in) |
| Hosts & Broadcast | Broadcast, broadcast input line | broadcast on for opened groups on / off; compare outputs on / off; keep the broadcast history after a restart off / on |
| Connections › Tunnels | list, editor | see [SSH tunnels](tunnels.md) |
| Connections › VPN | Import, Profiles | import a WireGuard `.conf` file, remove a profile (see [VPN for a pane](vpn.md)) |
| Relay & sharing | this device, pairing, devices, relays, reachability, paths, sharing | see [Paired devices](remote-devices.md), [Relays and the direct path](remote-paths.md), [Live sharing](sharing.md) |
| Security & privacy › Privacy | Presentation mode | what is masked; all ticked (see [Presentation mode](presentation-mode.md)) |
| Security & privacy › Privacy | Classification levels, redaction | only with an AI provider set up (see [AI assistant](ai-assistant.md)) |
| Security & privacy › Policy | – | read only: what the [system policy](policy.md) holds, or that there is none |
| Terminal › Snippets | list, editor | name, description, text with `{{placeholders}}`, send Enter, show in (see [Snippets](snippets.md)) |
| Terminal › Rules | automatic runs, allow list, rules, rule log | automatic runs off (see [Rules](rules.md)) |
| Terminal › Extras | copy and paste, hosts and groups, display and control, context menu | each off / on (see [Extras](extras.md)) |
| Advanced › Team library | libraries, add a library | see [Team library](team-library.md) |
| AI assistant | assistant, providers, semantic search | all off; the semantic search only with an AI provider (see [AI assistant](ai-assistant.md), [Semantic search](semantic-search.md)) |
| Plugins | plugins, repositories, install from file | see [Plugins](plugins.md) |
| Advanced › System | One Patina for all windows | on / off |
| Advanced › System | Log level | info (error, warn, info, debug, trace; `PATINA_LOG` wins) |
| Advanced › System | Software rendering | off / on: draw without the graphics card (after a restart; see [Troubleshooting](troubleshooting.md#drawing-is-slow-or-the-window-stays-empty)) |
| Advanced › System | Tool check | read only: which programs Patina's features use are found (see [Troubleshooting](troubleshooting.md#a-feature-does-not-work-the-tool-check)) |
| Advanced › Export & Import | Export, Import | see [Export and import](export-import.md) |

Rows the system policy holds are read only and say so. The live host pattern and the command
list apply after a short pause in typing. The hosts, host lists and notes (`inventory.json`) and the history
(`host-history.json`) are files of their own: Save, Delete and Clear write them at once. Every
file Patina keeps is listed in [Files and formats](formats.md).

Which keys a shortcut may use: see [Keyboard shortcuts](shortcuts.md#changing-shortcuts).

## Searching the settings

The field at the top of the sidebar searches every page. Ctrl+F (only while
the settings are open) puts the focus there; in the shell Ctrl+F stays cursor
forward. From 2 characters on, the page area lists the options that match, at
most 50, each with its section, page and part and a mark when it sits in the
page's "Advanced" block. The search knows the labels in English and German,
whichever language is shown, the keys of `config.toml` (`scrollback_lines`
finds "Scrollback lines") and a few other words ("sprung" or "bastion" find the
jump hosts of a tunnel). Enter opens the first hit; a click or Enter on a hit opens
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
| Appearance        | Blur behind the terminal                                         |
| Terminal          | Shell (shell integration, highlight user@host, git info, file browser follows, CSV guard), the minimum duration of notifications, folder for evidence logs, delete evidence logs after, kitty keyboard protocol |
| Performance meter | Interval, thresholds, sources (VPN, network, disk, mount point, temperature, graphics card), VPN names |
| Profiles          | Arguments and environment variables of each profile              |
| Snippets          | "Show in" of each snippet                                        |
| Hosts & Broadcast | Sources, keep panes open when a connection ends, broadcast on for opened groups, broadcast input line |
| Tunnels           | User, SSH port, jump hosts and listen address of each tunnel     |
| Extras            | Word boundaries for double click                                 |
| Rules             | Rule log                                                         |

## Languages

English and German. The language follows the system locale (the first non-empty of
`LC_ALL`, `LC_MESSAGES`, `LANG` decides; anything but German means English) and can be
overridden under Settings, General, Language.
