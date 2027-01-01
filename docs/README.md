# Patina documentation

The handbook of Patina, the terminal for Linux with split panes: one topic per
page. Read it online at <https://chrweiss123.github.io/patina/docs/>, here on
GitHub, or offline in `/usr/share/doc/patina/docs/` once a package is
installed. The [README](https://github.com/chrweiss123/patina#readme) gives the
overview; the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/) is
for writing plugins.

## Getting started

- [Installation](install.md): packages, repositories, signatures, the command line
- [First steps](getting-started.md): the first start, the most important keys, where your files are
- [Updates](updates.md): the update check and "What's new"
- [Upgrading to 3.0](upgrading-to-3.md): the first start renames the folders of 2.x, what is not read, how to go back
- [Upgrading from 3.0 to 3.1](upgrading-to-3-1.md): what stays as it is, the vault takeover and its `.vor-3.1` copy, the idle lock limit

## Panes, tabs and windows

- [Panes and tabs](panes-and-tabs.md): split, focus, resize, maximise, move, name, close
- [Windows](windows.md), the dropdown window
- [Saved layouts](layouts.md)
- [Workspaces](workspaces.md): a layout, hosts, snippets and environment variables, switched with Ctrl+Shift+Alt+W
- [Session](session.md)
- [Persistent sessions](persistent-sessions.md): shells that keep running when Patina closes
- [Mouse](mouse.md): selection, panes, tabs, links
- [Presentation mode](presentation-mode.md): mask addresses, names and secrets while sharing the screen
- [Clipboard history](clipboard-history.md): copy one of Patina's recent copies again, kept in memory only

## SSH and hosts

- [Hosts](hosts.md): the host inventory, quick picker, tags and groups, host lists, host notes
- [user@host in the prompt](user-host.md)
- [Live hosts](live-hosts.md): marks and the confirmation of dangerous commands
- [SSH tunnels](tunnels.md): local, SOCKS and remote forwards, jump hosts, Reconnect
- [VPN for a pane](vpn.md): one pane's shell reaches the network only through a WireGuard tunnel
- [Remote access: pairing and devices](remote-devices.md): this device's keys, pairing with a code (on a relay or directly), trust levels, a security key per device, blocking devices, kept shells of a paired device
- [Remote access: relays and the direct path](remote-paths.md): add your relays with an invitation, failover, reachability while Patina is closed, the direct path in the LAN or WireGuard
- [Live sharing, security status, emergency stop](sharing.md): share a pane with devices or a guest, allow typing, the status of every connection, end everything at once
- [Relay (patina-relay)](relay.md): run your own relay for remote access and live sharing; what its operator can see
- [Relay management](relay-management.md): approve devices, roles, features and the verified log of your own relay
- [Sharing over a relay](relay-sharing.md): end-to-end encrypted folders with snippets and runbooks on your relay, rights and keys
- [Shared ssh connections](ssh-sharing.md): one login per host for all its panes
- [Connection checks](connection-checks.md): health of a server or network device as a badge in the pane header, read-only, over the shared connection
- [Check profiles](check-profiles.md): how the connection checks recognise a device and read its read-only commands; your own profiles
- [Password filler](password-filler.md): saved passwords from your vault, a password manager or the system keyring at a password prompt, inserted on request
- [Secrets](secrets.md): an encrypted vault of your own for passwords and tokens, with a security key as optional second factor; read-only password managers (Secret Service, KeePassXC, KeePass files, Bitwarden)
- [Locking the vault](secrets-locking.md): when the vault locks by itself, quick unlock, and what a locked vault shows
- [tmux](tmux.md): tmux windows on an SSH host as tabs, tmux panes as panes
- [Host cockpit](host-cockpit.md): all hosts with tags, search, a reachability check on click
- [Host info](host-info.md): notes with a level and documentation links per host, pattern or group
- [Connection types](connection-types.md): mosh and telnet (with its warning), per host or typed in the picker
- [Serial consoles](serial-console.md): USB serial adapters and serial ports in a pane, without extra programs
- [File browser](file-browser.md): local folders and ssh hosts over SFTP, preview, download, upload
- [File preview](file-preview.md): Markdown, JSON, YAML, CSV, logs and PNG in a read-only pane, local or over ssh
- [Drag and drop](drag-and-drop.md): a dropped file types its path into a local pane or uploads to an ssh host

## Broadcast

- [Groups and broadcast](broadcast.md): choosing panes, saved selections, comparing outputs

## Commands and the shell

- [Command blocks](command-blocks.md), shell integration
- [Git info](git-info.md): branch, changes and last commit of a local pane's folder (read only)
- [Input editor](input-editor.md): a text field for the command line, suggestions, history
- [Notifications](notifications.md) for long commands
- [Job overview](job-overview.md): the long commands of all panes and windows
- [Coding agents](coding-agents.md): claude, codex, aider and others in panes: which wait for you, resuming after a restart
- [Rules](rules.md)
- [Command palette](command-palette.md)
- [Commands](commands.md): every command with its id, title and shortcut
- [Snippets](snippets.md)
- [Team library](team-library.md): snippets, runbooks, host lists, rules and plugin data shared through a git repository, fetched and published on click
- [Profiles](profiles.md)
- [AI assistant](ai-assistant.md): questions about output, blocks and selections to Ollama or an OpenAI-compatible API, off until you set it up
- [Documentation from command blocks](ai-docs.md): a runbook or wiki article written by the AI assistant from the blocks you tick, saved (also for Confluence), copied or uploaded to BookStack or Confluence
- [AI agent](ai-agent.md): a task worked on in steps, reading one chosen folder and proposing read-only commands that run only after approval
- [Semantic search](semantic-search.md): questions in plain words over the input history, evidence logs and case files, with embeddings from Ollama on this computer, off by default

## Logs

- [Evidence log](evidence-log.md): commands and output with UTC times, search, export with redaction
- [Bookmarks and the scrollback](recording.md#bookmarks-and-the-scrollback) (and what became of "Record output")

## Analysis

- [Runbooks](runbooks.md): Markdown steps in a sidebar, each run only after a confirmation
- [Watch mode](watch-mode.md): run a command again and see what changed
- [Log highlighting](log-highlighting.md): IP addresses, hashes, URLs and your own IOC lists
- [Time zones](time-zones.md): clocks for more zones, timestamps in UTC and local time on hover
- [Table view](table-view.md): CSV and JSON output as a table
- [Case files](case-file.md): a timeline with a hash chain for an incident
- [SOC tools](soc-tools.md): decode a selection (Base64, gzip, JWT, …) and find IOCs in a pane, with defanging and export
- [Timeline and triage sets](soc-timeline-triage.md): the commands of all panes by time, and read-only command sets run after an approval

## Look and feel

- [Colour schemes](colour-schemes.md), your own schemes, transparency
- [Font](fonts.md)
- [Images](images.md): kitty graphics, Sixel
- [Performance meter](performance-meter.md)
- [Extras](extras.md)

## Plugins

- [Plugins](plugins.md): installing, the review and its rights, how Patina asks, the policy, network targets, plugin repositories, settings of a plugin
- [Plugin sidebars](plugin-sidebars.md): plugin views in the left and right sidebars, width, tabs, and as a pane or a tab

## For administrators

- [System policy](policy.md): what an administrator can limit for every user of a machine

## Settings and files

- [Settings](settings.md), languages
- [Configuration file](configuration.md)
- [Files and formats](formats.md): where Patina keeps its files, format versions, backups, what is stable
- [The vault format 2](vault-format.md): the encrypted vault file of 3.1, its keys and protections, and the API for the code that uses it
- [Export and import](export-import.md)

## Reference

- [Keyboard shortcuts](shortcuts.md), search
- [Compatibility](compatibility.md): TERM and terminfo, tested programs, deliberate deviations
- [Keyboard operation](keyboard-operation.md), [accessibility](accessibility.md)
- [Security](security.md): what Patina does to keep you safe; see also [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md)
- [Protocol of remote access](protocol.md): the end-to-end protocol of remote access and live sharing, for review
- [Hybrid cryptography](hybrid-crypto.md): the hybrid KEM (ML-KEM-1024 + FrodoKEM-1344 + X25519) and the hybrid signature (Ed25519 + ML-DSA-87): sizes, combiner and use of the API
- [Building](building.md): from source, tests
- [Architecture of 3.0](architecture-3.md): crates, interfaces and dock points of the rebuild
- [UI foundation](ui-foundation.md): design tokens, line icons and the shared building blocks of the interface
- [Settings pages](settings-pages.md): how a page of the settings window saves (at once, or after "Apply"), what a new page has to do
- [Modules and dock points](modules.md): switch a feature off, what a module may add, the bars
- [Customise the window](customize.md): move items between the bars, choose sidebar sides, switch modules, `bars.toml`
- [Rights of 3.0](rights.md): the one rights engine: levels, grants, policy
- [Security review of 3.0](security-review-3.md): the independent reviews of the rebuild: findings, fixes, what is left
- [Security review of 3.1](security-review-3.1.md): the review of what is new in 3.1: findings, fixes, the limits that remain
- [Security review of 3.2](security-review-3.2.md): the review of what is new in 3.2 (so far: the KeePass keys beside the vault)
- [Security review of 3.3](security-review-3.3.md): the review of what is new in 3.3 (system state, ssh options of a typed command, host notes, updater redirects, report masking)
- [The layout tree](layout-tree.md): windows, pages, splits, stacks, docks and what is saved
- [The shell widgets](shell-widgets.md): how the layout tree is drawn: split, tabs, docks, pane frame, drop zones

## Help

- [FAQ](faq.md): short answers to common questions
- [Troubleshooting](troubleshooting.md), crash reports and the log
- [Known limits](known-limits.md)
