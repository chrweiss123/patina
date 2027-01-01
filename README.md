<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/png/patina-logo-horizontal-on-dark.png">
    <img alt="Patina" src="assets/logo/png/patina-logo-horizontal-on-light.png" width="413">
  </picture>
</p>

<p align="center">
  A lean Linux terminal with split panes, built for working on many hosts at once.
</p>

<p align="center">
  <a href="https://github.com/chrweiss123/patina/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/chrweiss123/patina/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/chrweiss123/patina/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/chrweiss123/patina"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
</p>

<p align="center">
  <img alt="Patina with two panes: a local shell whose commands are blocks, the failed make test marked red with its time, duration and exit code, and an ssh pane to web1 with its host note" src="assets/screenshots/blocks.png" width="900">
</p>

<table>
  <tr>
    <td width="50%"><img alt="Broadcast to four hosts through the input line: the outputs are compared and web4, which answers differently, gets a Differs pill" src="assets/screenshots/broadcast.png"></td>
    <td width="50%"><img alt="Customise mode: the items of the head bar, pane header, pane footer and status bar as chips to drag, the docks of the sidebar views, and the module switches" src="assets/screenshots/customize.png"></td>
  </tr>
</table>

Patina runs natively on Wayland (X11 as a fallback) and is written in Rust with
[iced](https://iced.rs) and [alacritty_terminal](https://crates.io/crates/alacritty_terminal).
English and German.

## Why Patina

- **Made for ssh and ops work.** A quick picker over `~/.ssh/config`, your host
  lists, the history and Teleport; host groups open one pane per host, and
  ended connections stay open with Reconnect.
- **Broadcast with a safety net.** Type into chosen panes across tabs and
  windows and compare what they answer. Live hosts are marked red, and
  dangerous commands ask before they reach them.
- **Command blocks.** With the built-in shell integration for bash, zsh and
  fish every command is a block with its exit code and duration: jump to
  failed commands, copy their output, put them back on the command line.
- **Rules.** "When the output says *No space left on device*, suggest `df -h`."
  Rules suggest or ask; only commands on your allow list can run by
  themselves, and never on a live host.
- **Signed updates and package repositories.** Every package carries a
  minisign signature, the apt, dnf and pacman repositories are signed, and the
  updater installs nothing without a valid signature.
- **Plugins in a sandbox.** Plugins (WebAssembly components or Lua) run
  without any access of their own and only get the rights you tick, one by one,
  at install; each place they may add to (sidebar, pane, bars, marks, menus,
  settings) has a right of its own, and they reach only the servers you
  approved. Every plugin runs on a thread of its own with limits on time,
  memory and queued calls, so a slow plugin delays no other.
- **A policy for companies.** Administrators can switch plugins off, limit
  their rights, servers and repositories, restrict SSH tunnels, the AI
  assistant, VPNs and remote access, and control updates with
  `/etc/patina/policy.toml`.
- **No account, no telemetry.** Nothing to sign up for, nothing is sent home.

## Installation

Packages for x86_64 run on Ubuntu 22.04+, Debian 12+, current Fedora,
AlmaLinux 9+, Arch and CachyOS. The [installation guide](docs/install.md) has
all ways, the command line and the details.

### Package repositories

The simplest way: install and update Patina with the rest of the system. The
repositories are signed with their own key,
[`packaging/repo/patina-repo.asc`](packaging/repo/patina-repo.asc), fingerprint:

```
D884 3B9E 5895 67E2 3020  68E2 AE6B 3F46 16BB 163A
```

<details>
<summary>Ubuntu 22.04+, Debian 12+ (apt)</summary>

```bash
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://chrweiss123.github.io/patina/patina-repo.asc | sudo tee /etc/apt/keyrings/patina.asc >/dev/null
sudo tee /etc/apt/sources.list.d/patina.sources >/dev/null <<'EOF'
Types: deb
URIs: https://chrweiss123.github.io/patina/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By: /etc/apt/keyrings/patina.asc
EOF
sudo apt update && sudo apt install patina
```

</details>

<details>
<summary>Fedora, AlmaLinux 9+, RHEL (dnf)</summary>

```bash
sudo tee /etc/yum.repos.d/patina.repo >/dev/null <<'EOF'
[patina]
name=Patina
baseurl=https://chrweiss123.github.io/patina/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://chrweiss123.github.io/patina/patina-repo.asc
metadata_expire=1d
EOF
sudo dnf install patina
```

</details>

<details>
<summary>Arch Linux, CachyOS (pacman)</summary>

```bash
curl -fsSLO https://chrweiss123.github.io/patina/patina-repo.asc
sudo pacman-key --add patina-repo.asc
sudo pacman-key --lsign-key D8843B9E589567E2302068E2AE6B3F4616BB163A
printf '\n[patina]\nSigLevel = Required\nServer = https://chrweiss123.github.io/patina/arch/$arch\n' \
  | sudo tee -a /etc/pacman.conf >/dev/null
sudo pacman -Syu patina
```

</details>

### Download

Or take the `.deb`, `.rpm`, Arch package or AppImage from
[Releases](https://github.com/chrweiss123/patina/releases) (Arch also has
`patina-bin` in the AUR) and verify it with [minisign](https://jedisct1.github.io/minisign/):

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

Patina then tells you about new versions and installs them after checking
their signature ([Updates](docs/updates.md)). To build it yourself, see
[Building](docs/building.md).

### Upgrading from 2.x

Patina 3.0 is a rebuild and reads no file of 2.x. At its first start it renames your old
folders (`~/.config/patina` to `~/.config/patina.vor-3.0`, the same for the data, state and cache
folders), deletes nothing and starts with the defaults; renaming them back goes back. See
[Upgrading to 3.0](docs/upgrading-to-3.md).

### Upgrading from 3.0

Patina 3.1 reads the settings, vaults and plugins of 3.0. The vault is taken over on your
request, after a copy `vault.vor-3.1`; the old file is kept. See
[Upgrading from 3.0 to 3.1](docs/upgrading-to-3-1.md).

## First steps

Start Patina from the application menu or with `patina`. The most important
shortcuts (all of them can be changed):

| Shortcut | Action |
|---|---|
| Ctrl+Shift+T | New tab |
| Ctrl+Shift+E / Ctrl+Shift+O | Split the pane to the right / below |
| Alt+Arrow keys | Focus the neighbouring pane |
| Ctrl+Shift+C / Ctrl+Shift+V | Copy / paste |
| Ctrl+Shift+F | Search |
| Ctrl+Shift+P | Command palette: everything Patina can do |
| Ctrl+Shift+H | Connect to a host |
| Ctrl+Shift+B | Broadcast menu |
| Ctrl+Shift+Up / Down | Previous / next prompt |
| F1 | All shortcuts, searchable |

A short tour: [First steps](docs/getting-started.md). More in
[Keyboard shortcuts](docs/shortcuts.md), [Mouse](docs/mouse.md) and
[Keyboard operation](docs/keyboard-operation.md).

## Features

- **Tabs, panes and windows:** splits you can move and maximise, several
  windows, a dropdown window, saved layouts and the session restored at start
  – [Windows](docs/windows.md), [Saved layouts](docs/layouts.md),
  [Session](docs/session.md)
- **Hosts:** one inventory (`~/.ssh/config` with its includes, typed-in hosts, plugins) with
  tags and groups, quick picker, host lists pasted from anywhere, host notes –
  [Hosts](docs/hosts.md); host info (2.1) with Markdown notes, levels and
  documentation links per host, pattern or group – [Host info](docs/host-info.md); an editor
  for a host's Markdown note and "Open SSH pane" that takes over `-p`, `-J`, `-l`, `-i` of a
  typed ssh command (3.3) – [Hosts](docs/hosts.md#open-ssh-pane)
- **Broadcast:** to chosen panes across tabs and windows, saved selections,
  output comparison, group actions – [Groups and broadcast](docs/broadcast.md),
  [Live hosts](docs/live-hosts.md)
- **SSH tunnels:** local, SOCKS and remote forwards with jump hosts, started
  with one click and never by themselves – [SSH tunnels](docs/tunnels.md)
- **Persistent sessions** (2.0): shells keep running when Patina closes
  – [Persistent sessions](docs/persistent-sessions.md)
- **Shared ssh connections** (2.0): one login per host for all its panes
  – [Shared ssh connections](docs/ssh-sharing.md)
- **tmux integration** (2.0): tmux windows on an SSH host as tabs, its
  panes as panes – [tmux](docs/tmux.md)
- **Analysis** (2.0): [runbooks](docs/runbooks.md) with confirmed
  steps, [watch mode](docs/watch-mode.md), [log highlighting](docs/log-highlighting.md)
  with IOC lists, [tables](docs/table-view.md) for CSV and JSON output and
  [case files](docs/case-file.md) with a hash chain
- **Time zones** (2.1): clocks for more zones in the performance meter, and the pointer over a
  timestamp shows it in UTC and local time – [Time zones](docs/time-zones.md)
- **Comfort** (2.0): [workspaces](docs/workspaces.md),
  [presentation mode](docs/presentation-mode.md), a [job overview](docs/job-overview.md),
  [Git info](docs/git-info.md), a
  [file browser](docs/file-browser.md) over SFTP that follows the pane's folder (2.3) and a
  [host cockpit](docs/host-cockpit.md)
- **File preview** (3.0): Markdown, JSON, YAML, CSV, logs and PNG in a read-only pane, for
  files of this computer and of ssh hosts – [File preview](docs/file-preview.md)
- **Secrets** (2.4, vault format 2 in 3.1): an encrypted vault of your own for passwords and tokens
  (Argon2id, XChaCha20-Poly1305 or AES-256-GCM-SIV, security keys and a key file as extra factors,
  lock rules, optional quick unlock, a password generator, rotation reminders and a health check),
  read-only password managers (system keyring, KeePassXC and `.kdbx` files, Bitwarden),
  `patina secret get` and `patina run --env` for scripts with approval levels (requests that wait
  for the unlock are released one by one), and the [password filler](docs/password-filler.md) –
  [Secrets](docs/secrets.md); 3.1: [dialogs](docs/secrets.md#dialogs-of-the-vault) for protection levels with
  measured unlock times, a recovery code shown once, encrypted backups (weekly, optional), restore and the
  take-over of the vault of 3.0, new password manager pages (protection bar, table with reveal by level, rename and
  rotate, health check, access log, status pill) and [locking and notices](docs/secrets-locking.md);
  3.3: long URLs shortened with the whole address as tooltip, the chosen columns kept
- **Connection checks** (2.5): opt-in health badges in the pane header for Linux servers and
  Junos, Cisco, Aruba, Comware, VyOS and UniFi devices, read-only over the shared ssh connection,
  with your own profiles – [Connection checks](docs/connection-checks.md),
  [Check profiles](docs/check-profiles.md); 3.3: the
  [system state when connecting](docs/connection-checks.md#system-state-when-connecting) of a Linux
  host (failed services, full file systems, load, uptime, reboot needed) on its host card, one
  read-only command, off by default
- **SOC tools** (2.6): decode a selection step by step, find IOCs in a pane (also as dotted marks),
  a timeline of all panes and read-only triage sets that run on approval –
  [SOC tools](docs/soc-tools.md), [Timeline and triage sets](docs/soc-timeline-triage.md)
- **Clipboard history** (2.1): Patina's own recent copies, in memory only,
  without secrets – [Clipboard history](docs/clipboard-history.md)
- **Team library** (2.0): snippets, runbooks, host lists, rules and host info shared
  with your team through a git repository, fetched and published only on your
  click, every change reviewed before it applies – [Team library](docs/team-library.md)
- **AI assistant** (2.0, off by default): [chat](docs/ai-assistant.md)
  with Ollama or an OpenAI-compatible API, answers in Markdown, a
  [prompt injection](docs/ai-assistant.md#prompt-injection) notice, [agent
  mode](docs/ai-agent.md) with [rights](docs/ai-agent.md#rights) from read only
  to an autonomous mode (offered only on request, per window, never stored, with a red banner
  and a [panic button](docs/ai-agent.md#panic) in the bar, the status bar and the palette), approval
  cards with Alt+R, Alt+E and Alt+D, reading
  panes itself and running read commands beside the pane, for one, several or all panes,
  [classification levels](docs/ai-assistant.md#classification-levels),
  [semantic search](docs/semantic-search.md), [runbooks or wiki pages from
  sessions](docs/ai-docs.md) for BookStack and Confluence, and [runbook and host note
  drafts from an agent session](docs/ai-agent.md#documentation-from-sessions) that you
  review and save yourself, with the [session end](docs/ai-agent.md#session-end) keeping
  its conversation only if you say so
- **Remote access** (2.0): reach this Patina from your other devices,
  end to end encrypted with post-quantum keys; pairing by QR code or typed
  code with digit comparison, on a relay or directly; trust levels with
  rights, an optional security key per device, an immediate block; open the
  kept shells of a paired device in a tab –
  [Pairing and devices](docs/remote-devices.md),
  [Relays and the direct path](docs/remote-paths.md)
- **Own relay** (2.0): `patina-relay` connects your devices across NAT on
  its own port with post-quantum TLS, behind a reverse proxy or only inside
  WireGuard; it forwards only ciphertext – [Relay](docs/relay.md)
- **Relay management and sharing** (2.3): approve, block and invite devices
  of your relay in Patina, with roles and a signed log every member checks;
  share snippets and runbooks in end-to-end encrypted folders on the relay –
  [Relay management](docs/relay-management.md),
  [Sharing over a relay](docs/relay-sharing.md)
- **Live sharing** (2.0): show a pane to your devices or a guest, view
  only unless you allow typing; the emergency stop ends all remote access at
  once – [Live sharing](docs/sharing.md)
- **Networking** (2.0): [VPN for a pane](docs/vpn.md),
  [password filler](docs/password-filler.md), [drag and drop](docs/drag-and-drop.md),
  [serial consoles](docs/serial-console.md), [mosh and telnet](docs/connection-types.md)
- **Commands:** command blocks, notifications for long commands, the prompt's
  `user@host` highlighted, two outputs compared side by side (2.3) –
  [Command blocks](docs/command-blocks.md),
  [Compare outputs](docs/command-blocks.md#compare-outputs),
  [Notifications](docs/notifications.md), [user@host](docs/user-host.md)
- **Coding agents** (2.3): claude, codex, aider, gemini and others in a pane;
  a mark when one waits for you, and after a restart its resume command on a
  click – [Coding agents](docs/coding-agents.md)
- **Input editor:** a text field for the command line with mouse, several
  lines, shell colours, suggestions and a history per host –
  [Input editor](docs/input-editor.md)
- **Evidence log:** per pane, commands and output with UTC times, search,
  export as Markdown or text with redaction – [Evidence log](docs/evidence-log.md)
- **Automation:** rules on output, command ends and connections –
  [Rules](docs/rules.md)
- **Everyday tools:** command palette, snippets with placeholders, profiles,
  bookmarks and search in all panes –
  [Command palette](docs/command-palette.md), [Commands](docs/commands.md),
  [Snippets](docs/snippets.md),
  [Profiles](docs/profiles.md),
  [Bookmarks](docs/recording.md#bookmarks-and-the-scrollback)
- **Looks:** seven colour schemes and your own, an accent colour, a theme editor
  with live preview and contrast checks, transparency, bundled fonts,
  images (kitty graphics, Sixel), a performance meter, a "What's new" window after
  updates –
  [Colour schemes](docs/colour-schemes.md), [Updates](docs/updates.md#whats-new), [Images](docs/images.md),
  [Performance meter](docs/performance-meter.md), [Font](docs/fonts.md)
- **Plugins:** sidebar views, pane types, pane headers and footers, marks and hover
  cards, menu entries, commands, bars (counters, whole views) and settings pages; sandboxed, signed, installed from a
  file or a plugin repository –
  [Plugins](docs/plugins.md), [Plugin sidebars](docs/plugin-sidebars.md)
- **A modular core** (3.0): tabs, splits and docks are one layout tree, every action is a command
  with an id that menus, the palette, shortcuts, plugins and Lua all call, one rights engine
  decides for plugins, scripts, the AI and the policy, and settings, texts and colours come from
  one schema, catalogue and set of tokens – [Layout tree](docs/layout-tree.md),
  [Commands](docs/commands.md), [Rights](docs/rights.md)
- **Modules** (3.0): every built-in feature is a module you can switch off in Settings → Plugins & modules → Modules.
  A module that is off is gone from menus, palette, shortcuts and settings and does nothing;
  its data stays – [Modules](docs/modules.md)
- **Customise the window** (3.0): drag the items of the head bar, pane header, pane footer and
  status bar into the order you want (or use the keyboard), choose where each sidebar and plugin
  view lives (left or right dock with tabs and a drag handle for the width, a pane or a tab), add
  a clock, and switch modules with a one-line summary and details in the same view, with the
  entry "Customise the window" in the pane menu – [Customise](docs/customize.md)
- **Extras** you can switch on, such as PuTTY mode or clickable host names –
  [Extras](docs/extras.md)
- **A tidy interface:** a context menu you can trim, settings with a search
  field, a page per topic (two columns in a wide window), a message with "Undo" after each
  change and a bar "Apply / Discard" on the pages that decide what Patina may do –
  [Context menu](docs/extras.md#context-menu),
  [Saving](docs/settings.md#saving),
  [Searching the settings](docs/settings.md#searching-the-settings),
  [Advanced](docs/settings.md#advanced)
- **Compatibility:** checked against vttest, tmux, vim, htop, fzf and more;
  the kitty keyboard protocol, emoji, optional ligatures and terminfo entry –
  [Compatibility](docs/compatibility.md)
- **Robustness:** software rendering without a usable graphics driver, the
  last session offered back after a crash, a pane limit –
  [After a crash](docs/session.md#after-a-crash), [Known limits](docs/known-limits.md)
- **Stable file formats:** every file has a format version, files of an older 3.x
  version are read and kept as a backup before they move to the new format (the
  files of 2.x are not read) –
  [Files and formats](docs/formats.md)
- **Setup:** settings, the configuration file, export and import to another
  computer – [Settings](docs/settings.md),
  [Configuration file](docs/configuration.md),
  [Export and import](docs/export-import.md)
- **Help:** [FAQ](docs/faq.md), [Troubleshooting](docs/troubleshooting.md), [Known limits](docs/known-limits.md),
  and a [tool check](docs/troubleshooting.md#a-feature-does-not-work-the-tool-check) (2.3)
  that shows which programs Patina's features need

All pages: the handbook in [docs/](docs/README.md), online at
<https://chrweiss123.github.io/patina/docs/>.

## Security & privacy

Patina has no account and no telemetry. It goes on the network only for the
update check (signed packages from GitHub, redirects only to the GitHub release hosts, can be switched off), for plugin
requests to the servers you approved at install, for plugin repositories (none
is built in; only those you or your administrator added, and only when you press
Fetch, Install or Update, or once a day for a repository you switched that on for), for
team libraries over git and wiki uploads (only on your click, only to the
addresses you entered), for the AI providers you set up (off by default), for remote access, live sharing,
relay management and sharing over a relay (only through the relays you registered or your administrator preset, and the direct path on
the addresses you approved; end to end encrypted), and for the connections and
tunnels you start. Patina itself never sends screen contents anywhere, except
a pane you share, to the devices you share it with. Clipboard
access by programs (OSC 52) is off, `ssh` is started directly (never through
a shell), and settings, session and logs are private files (mode 600).
More in [Security](docs/security.md), the [system policy](docs/policy.md) and
[SECURITY.md](SECURITY.md), which also says how to report a vulnerability.

## Plugins

A plugin is a WebAssembly component or a few Lua files that add to Patina at
fixed dock points: views in the left and right sidebars, whole panes and tabs
(with a terminal below, if they want), fields and buttons above and below a
pane, marks on terminal text with hover cards, context menu entries, commands
and shortcuts, items in the top and status bar, and pages in the settings.
They run in a sandbox without files, programs or network of their own. You tick
each right they ask for at install, they reach only the servers you approve, and
a policy can restrict all of it. Packages carry a hybrid post-quantum
signature; an unsigned plugin or a changed key needs your explicit yes. Plugin
API 7.1 lets a plugin start commands of Patina (every run asks you and shows
the arguments), open its own sidebar view, learn the host of a pane, the time
zone and the language, ask you for a file to open or a place to save to (you
type the path; the plugin never sees it), take a server address you type in
its settings (inside the schema it declared, public addresses only unless it
says otherwise), and draw check boxes, struck text and
several coloured counters; a plugin's settings page can show coloured values,
a button that runs one of its commands and rows to read (design colours only,
no plugin drawing there); plugins of API 7.0 run unchanged.

Install them from a file or from signed plugin repositories
([Plugins](docs/plugins.md), [Plugin sidebars](docs/plugin-sidebars.md)). To
write your own, see the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/) and
the examples in [`examples/plugins`](examples/plugins/README.md) (`alarm-list`
in Rust, a JavaScript and two Lua plugins, `board-71` for API 7.1).

## Roadmap

Where Patina is heading: [ROADMAP.md](ROADMAP.md).

## How Patina is built

Patina is developed with AI assistance (Claude Code). The maintainer plans the
features, makes the decisions, reviews the changes and tests them. The checks in
CI (tests, test coverage, stress tests, a performance comparison with earlier
releases, clippy, rustfmt, cargo-deny, cargo-audit, fuzzing; see
[`SECURITY.md`](SECURITY.md)) run on every change.

## License

GPL-3.0-or-later, see `LICENSE`. Licenses of the crates used: `THIRDPARTY.md`.

The plugin SDK and the example plugins in `examples/plugins` are licensed under
`MIT OR Apache-2.0` (see `examples/plugins/LICENSE-MIT` and
`examples/plugins/LICENSE-APACHE`), so plugins written with the SDK can use any
licence. The bundled fonts have licences of their own, see [Font](docs/fonts.md).

The icons are from [Hugeicons Free](https://hugeicons.com) (MIT), see
`assets/icons/hugeicons/LICENSE.md`.
