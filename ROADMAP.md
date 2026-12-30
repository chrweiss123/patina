# Roadmap

Patina is a private project. This roadmap shows direction, not dates.

## Released

- 1.0: rule engine and admin policy, plugin management, SSH tunnels, evidence log, input editor.
- 2.0 (2026-12-28): VPN per pane, persistent sessions, tmux, remote access and live sharing over your own relay (post-quantum), runbooks, watch mode, tables, case files, AI assistant, team library, plugin API 3 with sidebars, host cockpit. See the [changelog](CHANGELOG.md).
- 2.1 (2026-12-28): settings with a sidebar, search and reset per option; host info with documentation links; clocks for more time zones and timestamps in UTC and local time; a clipboard history of Patina's own copies; the CI in stages.
- 2.2 (2026-12-29): plugin API 4 with tiles, rows that unfold, richer forms, context menu entries, hover cards, pane badges, header bar entries, shortcuts and copy, each a right of its own, SDK 0.7; the plugin page with tabs; AI agent rights from read only to autonomous, its reach and progress.
- 2.3 (2026-12-29): relay management (one-time admin code, roles, approval queue, blocks, invitations, features per member, a signed append-only log) and end-to-end encrypted sharing over the relay (folders, rights per folder, a Relay source in the team library), relay protocol 2; support for coding agents, a tool check, the file browser follows the pane's folder, compare outputs, clickable ftp/file/mailto links.
- 2.3.1 (2026-12-29): plugin API 5 with a free layout of sidebars (rows, columns, grids, badges, chips, tiles, inputs, keyed lists of many thousand items, updates of only what changed), sidebars as wide as you drag them and as panes or tabs, plugin settings in two columns, SDK 0.8.
- 2.4 (2026-12-30): Patina Secrets: an encrypted vault of your own (Argon2id, XChaCha20-Poly1305, optionally a YubiKey), read-only password managers (system keyring and KeePassXC, .kdbx files, Bitwarden), `patina secret get` and `patina run --env` for scripts with approval levels, a Secrets page in the settings.
- 2.5 (2026-12-30): connection checks for SoD/NOC: opt-in health badges in the pane header, read-only over the shared ssh connection, Linux checks and profiles for Junos, Cisco IOS/NX-OS, Aruba, HPE Comware, VyOS and UniFi as editable TOML data files, a prepared enhancement issue for devices not supported.
- 2.6 (2026-12-30): SOC tools: a decoder card (Base64, hex, URL, gzip, JWT and more, chainable), IOC search with defang, export and plugin lookup (plugin API 6), IOC marks in the output, a timeline of all panes, read-only triage sets that run on approval and file their output into the case.

## 2.7

- Change mode, BMC access (IPMI SOL), optional session handover

## Later

- Ticket systems, containers, script automation, accessibility, a theme editor, a canvas, session replay, log queries

## 3.0

The rebuild ("Neubau"): a modular shell around the parts that stay. No backward compatibility: plugin API, interfaces, file formats and user data start fresh (the old folders are renamed at the first start, never deleted). The design is in [architecture-3.md](docs/architecture-3.md).

- Modular core: a layout tree with docks and stacked tabs, one command registry (menus, palette, shortcuts, plugins and Lua call the same commands), an event bus, a settings schema that generates the pages, design tokens, one rights engine, Fluent translations, a host inventory
- Plugin API 7: WebAssembly components (WIT) and Lua in the same sandbox with the same rights; dock points for sidebar views, pane types (also with an embedded terminal), pane headers and footers, marks and hover cards in the terminal text, context menu, commands and shortcuts, the head and status bar, settings pages, data channels
- Patina's own features as modules that can be switched off (assistant and agent, file tree, case file, secrets, connection checks, SOC tools, relay, broadcast, coding agents, tunnels and VPN, command blocks, password filler, presentation mode, clipboard history)
- File preview as a built-in pane type (Markdown, images, JSON/YAML/CSV, logs; local and over ssh, read only)
- Customise mode: drag items into the head bar, pane header, pane footer and status bar; modules page

## 4.0

Deliberately six big features, above the [release scope guideline](#release-scope-guideline):

- Windows and macOS
- Teleport natively: hosts with labels, login state, several clusters, ssh, tunnels and files over Teleport, access requests, recording notice and moderated sessions, App Access, databases and Kubernetes, labels in the cockpit
- Quarantine pane
- Fleet queries
- patina-hub, built on the relay: shift log, plugin repository mirror, login with an SSH key or an SSH CA, an invitation as fallback
- AI 2 (only listed here, not built; details below)

### AI 2

- Reading along: the assistant reads the panes within its reach itself (the last lines, blocks, a search of the history) and gets short event hints (block finished, exit code). No more "send output to the assistant". The classification and redaction rules apply; what it reads is shown in the pane.
- Running commands, a setting with two modes: A) read commands over a hidden second channel (shown in the assistant bar and logged), anything that writes visibly in the pane; B) everything visibly in the pane. The output goes back to the assistant automatically.
- Rights: by default reading is free (checked with a shell parser; `/dev/null` and the assistant's own working folder are allowed) and writing asks. Autonomous mode: everything is free, no time limit, live hosts still ask, the policy can forbid it, a red indicator shows it.
- Panic button in the head bar, the pane header and on a fixed shortcut: stops the command, ends the session and its rights, and gives a report (what, when, where, exit code).
- Tools: read files (local and over ssh), query several hosts in parallel, read plugin data, keep the case file and its timeline.
- Session: a button "End AI session" and an overview of all sessions. A session ends by itself when the last pane closes or Patina quits. Afterwards only the log stays; on request the history becomes a note in the case file.

## Small candidates

Ed448, hybrid relay certificates, HQC, the crypto crates from 1.0 on. Plugin table columns measured instead of estimated. CI: the fast checks once per push while a pull request is open.

## Release scope guideline

From 4.0 on, each major release aims at:

- 3–4 big features
- 5–10 add-ons (medium size)
- any number of small adjustments

This is a guideline, not a rule: the maintainer may deliberately deviate from it.

## Not planned

Central management or distributing policies, a four-eyes principle, SIEM export.
