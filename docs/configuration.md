# Configuration file

`$XDG_CONFIG_HOME/patina/config.toml`, by default
`~/.config/patina/config.toml` (directory mode 700, file mode 600). The file
is created when a setting is first changed; you can also write it by hand. It
uses a small subset of TOML: `[tables]`, `[[arrays of tables]]` (for
[profiles](profiles.md)), strings, booleans, numbers, arrays
of strings (also over several lines, trailing comma allowed) and `#` comments.
The values below are the defaults; comments marked "e.g." show an example.

Patina 3.0 reads no configuration of 2.x: its first start renames the old config folder to
`patina.vor-3.0` and begins with the defaults (see [Upgrading to 3.0](upgrading-to-3.md)).

In 3.0 the plain settings (switches, numbers, choices, lists of the options below) are
not in this file but in `settings.toml` beside it, which holds only the values that differ
from the default and keeps keys it does not know. The settings window writes it; the keys
and tables are the same as below. This file keeps the profiles, the shortcuts (`[keys]`),
the window place and what is not a plain value. Patina does not read the plain values of a
2.x `config.toml`.

```toml
version = 1

[general]
language = "auto"          # "auto", "en", "de"
check_updates = true
restore_session = true
single_instance = true     # a second start opens a window in the running Patina
on_start = "session"       # "session", "layout", "both"; see Saved layouts
start_layout = ""          # name of the start layout
animations = true          # subtle fades; see Troubleshooting
whats_new = true           # show "What's new" once after an update (never on the first start)
persistent_sessions = false # keep shells running in the background; see Persistent sessions
default_profile = ""       # name of the profile for new tabs; empty = built-in Default
log_level = "info"         # "error", "warn", "info", "debug", "trace"; PATINA_LOG overrides
settings_width = 0         # size of the settings dialog in pixels as last left; 0 = preferred
settings_height = 0
settings_x = 50            # its place in the free room of the window: 0 left, 50 centred, 100 right
settings_y = 50            # 0 top, 50 centred, 100 bottom; these four are never exported

[appearance]
scheme = "patina-dark"     # "system", a scheme id (see Colour schemes) or "custom:<file name>"
# font_family = "DejaVu Sans Mono"   # unset = bundled JetBrains Mono
font_size = 14.0           # 8 to 32; also the zoom level
ligatures = false          # true: => == <= as one symbol where the font has them (see Font)
ui_scale = 100             # interface size in percent, 70 to 200
background_opacity = 100   # terminal area in percent, 30 to 100 (below 100: see-through)
accent = ""                # accent colour: "blue", "green", "violet", "orange", "rose" or "#rrggbb"; empty = the scheme's own
blur = false               # blur behind a see-through window (KDE Plasma on Wayland only)
software_rendering = false # draw without the graphics card (after a restart; see Troubleshooting)

[terminal]
cursor_shape = "block"     # "block", "beam", "underline"
cursor_blink = false
scrollback_lines = 10000   # 0 to 100000
copy_on_select = false
link_modifier = "ctrl"     # click on a link opens it with: "ctrl", "ctrl_shift", "off" (see Mouse)
clipboard_history_minutes = 15 # clipboard history, 0 (off) to 120
highlight_user_host = true # prompt's user@host in bold colour, label in the pane header
images = true              # kitty graphics and Sixel images (see Images)
images_ssh = false         # ... also in panes of hosts and with ssh/tsh in the foreground
kitty_keyboard = true      # programs may ask for the kitty keyboard protocol; false: classic keys only
log_highlight = false      # colour IPs, hashes, URLs, timestamps, error words (see Log highlighting)
mark_iocs = false          # dotted line under the IOCs "Find IOCs" takes (see docs/soc-tools.md)
ioc_files = []             # IOC lists (.txt / .csv, absolute or ~/), at most 16; never exported
git_info = true            # branch, changes, ahead/behind, last commit in local panes' header (read-only git)
files_follow = true        # the open file browser shows the focused pane's folder (see File browser)
csv_formula_guard = true   # table view's CSV copy: ' before cells starting with = + - @ tab CR (spreadsheet formulas)
time_hover = true          # pointer over a timestamp: it in UTC and local time (see Time zones)

[editor]                   # the input editor, see Input editor
enabled = false            # true: new panes start with it; Ctrl+Shift+J toggles it per pane
history = "file"           # "file", "memory" (this session only), "off"
history_max = 1000         # commands kept per host, 10 to 10000
suggestions = true         # grey suggestion from history and snippets

[search]                   # the semantic search, see semantic-search.md
enabled = false            # true: index history, evidence logs and case files, search them in plain words
provider = ""              # id of the AI provider for the embeddings (a local Ollama); empty = the first that may
model = "nomic-embed-text" # the embedding model

[agent]                    # the AI agent, see ai-agent.md; what it may do is chosen in its panel
place = "channel"          # where read commands run: "channel" (beside the pane, invisible) or "pane" (typed into it)
autonomous = false         # true: the panel offers autonomous mode (always with a warning, per window, never saved)
hints = true               # tell the agent about events in its panes (a command ended, a prompt waits); shown as muted lines
reach = "one"              # panes the agent may read at the start: "one" (the focused one) or "all" (every pane of the window)
plugins = []               # ids of plugins whose published ai.* data the agent may read (at most 16)
keep_history = "ask"       # what happens with the conversation of an ended session: "off", "ask" (offer to save it to the case file) or "case" (save it there, redacted)

[shell]
integration = true         # command blocks via OSC 133, for plain bash/zsh/fish

[notifications]
enabled = true             # notice in Patina + tab mark when a long command ends out of sight
desktop = false            # also a desktop notification (notify-send)
finished_after_secs = 10   # 1 to 3600; also from when on the job overview lists a command
agents = true              # mark coding agents (claude, codex, ...) that wait for input, offer to resume them; see coding-agents.md
agent_quiet_secs = 60      # a question on the agent's screen is the main signal; silence alone counts after this (10 to 3600; 0 = never)

[recording]                # the evidence log, see evidence-log.md
folder = ""                # empty = $XDG_DOCUMENTS_DIR/patina-protokolle; or an absolute path / ~/...
keep_days = 0              # delete logs older than this many days; 0 = never (0 to 3650)
auto_hosts = ""            # host patterns that start the log by themselves, comma-separated; empty = never
redact = ["secret"]        # ticked in exports: "ip", "host", "user", "secret", "email", "custom"
redact_patterns = []       # own redaction patterns (regular expressions), at most 16; Settings → Terminal → Redaction, independent of the case module

[presentation]             # presentation mode, see presentation-mode.md (on/off is not saved)
mask = ["ip", "host", "user", "secret", "email", "custom"]  # what it masks; "custom" = redact_patterns

[dropdown]                 # the window of `patina --toggle`
height = 40                # percent of the screen, 10 to 100
width = 100                # percent of the screen, 20 to 100
screen = "follow"          # "follow" (the last Patina window's), "primary", "1" to "8"; X11 only
always_on_top = true       # X11 only
hide_on_unfocus = false    # hide when another app gets the focus

[plugins]
enabled = true             # false: no plugin is loaded

[sharing]                  # live sharing of panes (see Live sharing)
hint_hosts = ""            # host patterns: sharing a pane there shows a hint first; e.g. "prod-*, *.prod.example.net"
hint_vpn = true            # the same for panes with a VPN
guest_minutes = 60         # a guest's one-time code and access, 5 to 480
idle_minutes = 15          # guests end after this long without typing in Patina, 1 to 240

[secrets]                  # Patina Secrets (see Secrets)
lock_after_minutes = 15    # the vault locks after this long without use, 1 to 240
lock_on_screen_lock = true # the vault locks with the screen (turning it off is allowed, with a warning on the page)
max_unlocked_hours = "12"  # the password is asked again after at most this long: "4", "8", "12" or "24"
lock_notice = true         # after an automatic lock, a notice with the reason and the time stays until dismissed
pending_minutes = 10       # an access that waited for the unlock expires after this long, 1 to 30
quick_unlock = "off"       # "off", "keyring" or "tpm": open again after the idle lock without the password
quick_unlock_minutes = 60  # quick unlock stays possible this long, 5 to 1440
clipboard_clear_seconds = 30  # a copied secret leaves the clipboard after this long (only if still there), 5 to 300; 0 = never
rotation_days = 0          # remind to change secrets older than this many days, 0 = off, up to 3650
script_access = "confirm"  # level for scripts: "free", "confirm", "confirm-touch", "blocked"; a secret's stricter level wins
backup_dir = ""            # folder for encrypted vault backups (a full path; "" = none)
backup_weekly = false      # write a backup into backup_dir every week while the vault is unlocked
table_columns = ["user", "place", "source", "changed", "level"] # columns of the entries table besides the name
kdbx_files = []            # KeePass files of the Entries & sources page: "/path/file.kdbx" or "/path/file.kdbx\t/path/key.keyx" (never a password)

[meter]                    # performance meter in the title bar
enabled = false
interval_ms = 2000         # 500 to 60000
items = ["cpu", "load1", "ram", "net", "vpn", "clock", "clock_other"]   # order = shown order
# more: cpu_cores cpu_freq load5 load15 swap psi_cpu psi_mem psi_io "net:<interface>" "tz:<zone>"
#       disk disk_fill temp fan gpu gpu_temp battery uptime clock_other self_cpu self_ram ssh
clock = "utc"              # "utc" or "local"; clock_other shows the other one
vpn_interfaces = ["cscotun*", "tun*", "vpn*", "wg*"]
vpn_by_type = true         # also tun/tap and WireGuard interfaces, whatever their name
vpn_names = []             # display names "<interface or pattern>=<name>" (this computer only); e.g. ["wg0=Firma"]
net_interfaces = []        # for "net"; empty = the physical interfaces
disk_device = ""           # for "disk", e.g. "nvme0n1"; empty = all physical disks
mount = "/"                # for disk_fill
temp_sensor = ""           # for "temp", "<hwmon name>/<label>"; empty = the CPU package
gpu_card = ""              # for "gpu", e.g. "card0"; empty = found automatically
thresholds = []            # "<item>=<warn>,<critical>", only the ones you change; e.g. ["cpu=70,90"]
hidden_plugins = []        # plugins whose header bar entries are hidden (plugin API 4), by name

# [[profile]] entries and general.default_profile: see the Profiles page

[keys]                     # only overrides; chord = ctrl/shift/alt + key
"tab.new" = "ctrl+shift+t" # command id = chord, e.g.

[hosts]
ssh_config = true
lists = true
history = true
teleport = true
per_tab = 12               # 1 to 64
layout = "distributed"     # "distributed", "single_tab"
keep_ended_connections = true
share_connections = true   # panes to the same host share one ssh connection
share_keep_seconds = 300   # 10 to 3600: an unused shared connection stays open this long
share_except = ""          # host patterns that never share, comma-separated; empty = none
auto_check = false         # the host cockpit checks the first hosts by itself

[checks]                   # connection checks of host panes; off unless hosts or lists are named
hosts = ""                 # host name patterns, comma-separated
lists = ""                 # host lists and groups, comma-separated
interval_minutes = 5       # 1 to 60
off = []                   # keys of checks that are switched off, e.g. ["updates"]
state_mode = "off"         # system state when connecting: "off", "hosts", "all"
state_hosts = ""           # host name patterns of the mode "hosts"
state_checks = ["services", "disks", "load", "uptime", "reboot"]   # what to look at
state_fs = 90              # 50 to 99: file systems above this many percent are flagged

[preview]                  # the file preview pane (see File preview)
max_size_mib = 8           # 1 to 8: how much of a file it reads
follow = false             # a log follows its end
wrap = false               # long lines wrap

[broadcast]
groups_default = true
live_pattern = "-live-"
confirm_commands = [
    "rm -rf",
    "reboot",
    # ...
]
history_file = false       # keep the broadcast history across restarts
compare_outputs = true     # compare the outputs of input line commands

[extras]                   # all off by default; see Extras
copy_markdown = false      # "Copy as Markdown" in the menus and the palette
copy_without_prompt = false # copying leaves out the prompts of command blocks
clean_paste = false        # typographic quotes, dashes and odd spaces become plain ones when pasting
putty_mode = false         # select = copy, right click = paste, Shift+right click = menu
ctrl_click_hosts = false   # Ctrl+click a host name or IP: quick connect filled in, never connects
word_boundaries = "default" # "default", "hosts" (host names with - and . whole), "custom"
word_separators = ""       # the characters that end a word with "custom"
tab_name_from_host = false # a tab without a name shows the ssh host of its pane
dim_inactive_panes = false # dim the panes without the focus
dim_strength = 30          # how much, in percent (10 to 70)
block_timestamps = false   # the start time of each command at the end of its prompt line
tab_progress = false       # progress reported by programs as a thin bar in their tab
visual_bell = false        # the bell lights up the pane and marks its tab
focus_follows_mouse = false # the pane under the pointer gets the focus after a short pause
pane_zoom = false          # Ctrl+mouse wheel zooms the pane under the pointer only
confirm_close_running = false # closing asks while a program other than the shell runs

[menu]
hidden = []                # ids of context menu entries to leave out; see below
```

| Key                          | Default         | Meaning                                              |
|------------------------------|-----------------|------------------------------------------------------|
| `hosts.ssh_config`           | `true`          | Offer hosts from `~/.ssh/config`                     |
| `hosts.lists`                | `true`          | Offer hosts from your own host lists                 |
| `hosts.history`              | `true`          | Offer hosts you opened before                        |
| `hosts.teleport`             | `true`          | Offer Teleport hosts (`tsh ls`, only when logged in) |
| `hosts.per_tab`              | `12`            | Hosts per tab when a group is opened (1 to 64)       |
| `hosts.layout`               | `"distributed"` | `"distributed"`: even grid, spread over several tabs beyond `per_tab`; `"single_tab"`: all in one tab |
| `hosts.keep_ended_connections` | `true`        | A host pane stays open when ssh/tsh ends, with Reconnect (R) and Close (Enter); `false`: it closes like a shell |
| `hosts.share_connections`    | `true`          | Another pane to the same host uses the ssh connection that is already open, see [Shared ssh connections](ssh-sharing.md); Patina adds nothing when your ssh configuration mentions `ControlMaster`, `ControlPath` or `ControlPersist` |
| `hosts.share_keep_seconds`   | `300`           | How long an unused shared connection stays open after its last pane (10 to 3600 seconds, also after quitting) |
| `hosts.share_except`         | `""`            | Host patterns that never share, as for [live hosts](live-hosts.md); `""` = every host shares |
| `hosts.auto_check`           | `false`         | `true`: the [host cockpit](host-cockpit.md) checks the first 20 hosts it shows whenever it reads the hosts; `false`: a host is only checked when you ask |
| `checks.hosts`               | `""`            | Host name patterns (`*`, `?`) whose panes get [connection checks](connection-checks.md); `""` = none |
| `checks.lists`               | `""`            | Host lists and groups whose hosts and tabs get connection checks; `""` = none |
| `checks.interval_minutes`    | `5`             | Minutes between two runs of a pane (1 to 60)         |
| `checks.off`                 | `[]`            | Keys of the checks that are switched off (for every profile that has them) |
| `checks.state_mode`          | `"off"`         | [System state when connecting](connection-checks.md#system-state-when-connecting): `"off"`, `"hosts"` (the patterns of `state_hosts`) or `"all"`; a policy can force it off |
| `checks.state_hosts`         | `""`            | Host name patterns (or `tag:`, `group:` labels) of the mode `"hosts"` |
| `checks.state_checks`        | all five        | `services`, `disks`, `load`, `uptime`, `reboot`: the ones that are on |
| `checks.state_fs`            | `90`            | File systems above this many percent are flagged (50 to 99) |
| `preview.max_size_mib`       | `8`             | MiB of a file the [file preview](file-preview.md) reads (1 to 8; a log: the last part) |
| `preview.follow`             | `false`         | A previewed log follows its end                      |
| `preview.wrap`               | `false`         | The preview wraps long lines                         |
| `editor.enabled`             | `false`         | `true`: new panes start with the [input editor](input-editor.md) (open panes switch when it changes); Ctrl+Shift+J toggles it per pane either way |
| `editor.history`             | `"file"`        | `"file"`: the input history survives a restart; `"memory"`: this session only; `"off"`: none |
| `editor.history_max`         | `1000`          | Commands kept per host (10 to 10000)                 |
| `editor.suggestions`         | `true`          | Grey suggestion in the field, Tab takes it           |
| `broadcast.groups_default`   | `true`          | Broadcast is on for a freshly opened group           |
| `broadcast.live_pattern`     | `"-live-"`      | Which hosts are live, see [Live hosts](live-hosts.md); `""` = none |
| `broadcast.confirm_commands` | built-in list   | Commands that ask before they run on a live host; `[]` = none |
| `broadcast.history_file`     | `false`         | Also keep the broadcast history in a file, so it survives a restart |
| `broadcast.compare_outputs`  | `true`          | Compare the outputs after an input line command to two panes or more |

- `version` is the format version (currently `1`); see [Files and formats](formats.md).
- `[keys]` maps a command id (last column of the [shortcut table](shortcuts.md); the key is quoted because
  it has dots; an id that is no command is reported with a notice and ignored) to a chord
  such as `"ctrl+shift+t"`, `"ctrl+pageup"`, `"alt+left"`, `"ctrl+comma"`;
  an empty value (`""`) means no shortcut. Case-insensitive. Modifiers: `ctrl`, `shift`, `alt`. Keys: letters, digits,
  `comma`, `period`, `plus`, `minus`, `slash`, `backslash`, `semicolon`,
  `quote`, `bracketleft`, `bracketright`, `backtick`, `left`, `right`, `up`,
  `down`, `pageup`, `pagedown`, `home`, `end`, `insert`, `delete`,
  `backspace`, `space`, `tab`, `enter`, `escape`, `f1` to `f12`, and any
  other single character of the layout (`ctrl+#`, `ctrl+<`). With symbols
  and digits Shift is ignored. Action ids this version does not know are kept
  for other versions, also when the shortcut page changes or resets shortcuts.
- Changes made to the file while Patina runs take effect within about two
  seconds, no restart needed. The exception is whatever guards the vault and the AI
  assistant: a change of the file while Patina runs can make these stricter, never looser
  (the level for scripts, the lock rules of the vault, the weekly backup, `[agent]`
  autonomous mode, reach, hints, kept history and readable plugins). A toast says so; the settings
  page loosens them, and a restart reads the file as it is.
- `patina --check-config` reads this file and the other files beside it as a start
  does and prints every problem, without changing any file.
- Patina never crashes on a bad file. A missing or invalid value falls back
  to its default (when the file is reloaded while running, an invalid value
  keeps its current value), numbers out of range are limited, and a hint
  appears in the notice bar. The same applies to unknown settings, reserved
  or duplicate shortcuts. Files larger than 1 MiB are ignored.
- When Patina saves (zoom, settings dialog) over a file it could not fully take
  in (not UTF-8, larger than 1 MiB, lines it cannot parse, unknown settings or
  sections, duplicates, a newer `version`, a choice it does not know such as
  `cursor_shape = "hollow"` from a later version, or comments of your own: Patina
  writes the file anew and keeps only its own header), it first copies that file to
  `config.toml.bak` (mode 600) and says so in the notice bar. A backup made
  during the current run is never overwritten: if the file needs another one,
  the save is refused with a notice until you fix the file or move the backup
  away. The same holds for `settings.toml` (`settings.toml.bak`) with a number out of range or
  a choice it does not know, for example a value of another version. Other invalid values of
  known settings (a wrong type, a malformed text) need no backup.
- Without `confirm_commands` the built-in list applies: `rm -rf`, `reboot`,
  `shutdown`, `poweroff`, `halt`, `init 0`, `init 6`, `systemctl`
  `stop`/`restart`/`disable`/`reboot`/`poweroff`/`halt`, `dnf`/`yum`
  `remove`/`erase`, `apt`/`apt-get` `remove`/`purge`, `zypper remove`, `mkfs`,
  `wipefs`, `dd`, `kill -9 1`, `kill -9 -1`.

## Relays and the direct path

The relays, which relays each paired device is reached through, reachability and the direct
path are not in `config.toml` but in `relays.toml` next to it (Settings, Connections, Relay & sharing), see
[Remote access: relays and the direct path](remote-paths.md#relaystoml). Keys are in the
keyring, never in a file. A relay (or a reverse proxy in front of it) without a hybrid
post-quantum TLS key exchange is refused; an `outer_pq_only` key in `[sharing]` of older
versions is ignored.

## Context menu entries

`[menu] hidden` lists the context menu entries you hid (Settings, Terminal,
Extras, Context menu, or "Customize menu…" in the menu itself), for example `hidden = ["pane.split.down", "blocks.run-again"]`. A
hidden entry is only left out of the menu; its command stays in the command
palette and on its shortcut. At most 64 ids of at most 48 characters (lower-case
letters, digits, `_`, `-` and `.`, starting with a letter); a malformed id is left
out with a notice. Ids this version does not know are kept for other versions
and change nothing. `settings.open` cannot be hidden. The ids are the ids of the commands, see [Commands](commands.md).

| Id                      | Entry                                    | Menu          |
|-------------------------|------------------------------------------|---------------|
| `edit.copy`             | Copy                                     | pane          |
| `edit.paste`            | Paste                                    | pane          |
| `edit.select-all`       | Select all                               | pane          |
| `search.pane`           | Search                                   | pane          |
| `search.all`            | Search in all panes                      | pane          |
| `pane.split.down`       | Split below                              | pane          |
| `pane.split.right`      | Split beside                             | pane          |
| `pane.rename`           | Rename pane                              | pane          |
| `pane.close`            | Close pane                               | pane          |
| `hosts.open`            | Open host list…                          | pane          |
| `snippets.open`         | Snippets…                                | pane          |
| `edit.copy.markdown`    | Copy selection as Markdown               | pane          |
| `broadcast.pane.toggle` | Exclude from or include in broadcast     | pane          |
| `editor.toggle`         | Turn the input editor on or off          | pane          |
| `case.evidence.toggle`  | Start or stop the evidence log           | pane          |
| `scrollback.save`       | Save scrollback to a file                | pane          |
| `scrollback.view`       | Open scrollback in a new pane            | pane          |
| `terminal.reset`        | Reset terminal                           | pane          |
| `bookmark.toggle`       | Toggle bookmark                          | pane          |
| `tunnels.list`          | SSH tunnels…                             | pane          |
| `ssh.shared.disconnect` | Disconnect shared connection             | pane          |
| `plugins.commands`      | Plugin commands…                         | pane          |
| `watch.open`            | Watch command or stop the watch          | pane          |
| `ai.ask`                | Ask AI about the selection               | pane          |
| `ai.level`              | AI level for this pane…                  | pane          |
| `soc.decode` | Decode selection | pane |
| `search.selection`      | Search for the selection                 | pane          |
| `preview.selection` | Preview file | pane |
| `soc.iocs.find` | Find IOCs | pane |
| `ai.agent`              | AI assistance for this pane              | pane          |
| `tunnels.vpn`           | VPN for this pane or turn it off         | pane          |
| `relay.share.pane`      | Share pane                               | pane          |
| `hosts.connect`         | Open SSH pane / Connect to host…         | pane (host)   |
| `hosts.note`            | Host note…                               | pane (host)   |
| `hosts.docs.open`       | Open documentation                       | pane          |
| `links.open`            | Open link                                | pane          |
| `links.copy`            | Copy link                                | pane          |
| `soc.iocs.copy` | Copy IOC (on a marked IOC) | pane |
| `soc.iocs.copy-defanged` | Copy IOC defanged (on a marked IOC) | pane |
| `blocks.copy-command`   | Copy command                             | command block |
| `blocks.copy-output`    | Copy output                              | command block |
| `blocks.copy-block`     | Copy command and output                  | command block |
| `blocks.copy-markdown`  | Copy as Markdown                         | command block |
| `blocks.copy-evidence`  | Copy block as evidence                   | command block |
| `blocks.add-to-case`    | Add to case                              | command block |
| `blocks.select-output`  | Select output                            | command block |
| `blocks.save-output`    | Save output to a file                    | command block |
| `blocks.open-table`     | Open as table                            | command block |
| `soc.iocs.block` | Find IOCs in output | command block |
| `blocks.mark-compare`   | Mark for comparison                      | command block |
| `blocks.compare-marked` | Compare with marked output               | command block |
| `blocks.run-again`      | Run again                                | command block |
| `blocks.create-rule`    | Create rule from this block              | command block |
| `blocks.ask-ai`         | Ask AI about this block                  | command block |
| `ai.docs`               | Create documentation from blocks…        | command block |

## AI assistant

The [AI assistant](ai-assistant.md) keeps its own file, `ai.toml` beside `config.toml` (mode
600), written by Settings → AI assistant → Providers & models. API keys are never in it, only in the system keyring.

```toml
enabled = false            # the master switch; default off

[[provider]]
id = "p1"                  # Patina's own id, also the key's slot in the keyring
name = "Ollama here"
kind = "ollama"            # "ollama" or "openai" (any OpenAI-compatible API)
url = "http://localhost:11434"
model = "llama3.1:8b"
approved = "http://localhost:11434" # the URL you approved; requests go nowhere else
```

A provider whose `approved` is missing or differs from its `url` gets no request until you
save and approve it in the settings. An entry Patina cannot use is left out with a notice.

The [classification levels and redaction](ai-assistant.md#classification-levels) are kept in
`ai-levels.toml` beside it (mode 600), written by the same page:

```toml
levels = false             # classification levels; default off
names = ["public", "internal", "confidential", "secret"]   # lowest first, 2 to 8
redact = true              # redaction before sending; default on
redact_categories = ["secret"]   # default: tokens and passwords; also "ip", "host", "user", "email", "custom"

[[provider]]
id = "p1"                  # the provider's id in ai.toml
level = "secret"

[[host]]
host = "db1.example.com"   # lower case, without user@
level = "confidential"

[[group]]
name = "DNS live"          # a saved broadcast selection
level = "internal"

[[workspace]]
name = "Ops"
level = "internal"
```

A level that is none of the names counts as unclassified (data: the highest level; a
provider: the lowest).
