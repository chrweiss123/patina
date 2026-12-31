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
- 2.6 (never released alone, part of 3.0): SOC tools: a decoder card (Base64, hex, URL, gzip, JWT and more, chainable), IOC search with defang and export, IOC marks in the output, a timeline of all panes, read-only triage sets that run on approval and file their output into the case.
- 3.0 (2026-12-31): the rebuild ("Neubau"), without backward compatibility (the first start renames the folders of 2.x, never deletes them): a modular core with a layout tree, docks and stacked tabs, one command registry, one rights engine, a settings schema, design tokens, Fluent texts and a host inventory; every built-in feature is a module you can switch off; plugin API 7 with WebAssembly components and Lua, a dock point and a right for each place a plugin may add to, signed packages (Ed25519 and ML-DSA-87) and plugin repositories; customise mode; a file preview pane. It includes 2.5 and 2.6. See [Upgrading to 3.0](docs/upgrading-to-3.md) and the [changelog](CHANGELOG.md).

## 3.0.x

Comfort gaps and small fixes found in the last review of 3.0, none of them a defect that blocks use:

- Docks and customise mode: only one sidebar view is open per window (the mockups show a left and a right dock at once); the built-in views all start in the right dock; a view placed as pane or tab opens a new one on every toggle instead of focusing the existing one; "Save layout" turns plugin and preview panes into plain shells; an item that fits several bars shows as separate rows; a counter item shows one number and one colour; the rights card at 640x360 cuts its Allow buttons (Deny and Esc work); the keyboard highlight of a scrolled menu does not scroll into view; settings rows with a wide control squeeze the label below 800 px.
- File preview: a keyboard shortcut and a picture for point 12 of the dock plan; Markdown without indented code blocks and reference links; UTF-16 files show as hex; a BOM in JSON is a syntax error; the follow timer sees only the size.
- Terminal: input method support (CJK, Ctrl+Shift+U); a selection dragged past the pane edge scrolls the history; a split beyond depth 32 shows a notice; a tab-switch shortcut leaves the keyboard in a dock.
- Hosts: the readers of the old shape key by address (two names for one address share tags and groups); groups from `# patina: group` in the ssh config are invisible to the host list dialogs; the settings export does not carry the port, user and tags of typed-in hosts; `inventory.json.bak` is not renewed; a change from another Patina process can be overwritten.
- Plugins: plugin toasts share the toast slot with system toasts; events are not coalesced; a stop and start inside one load window can mix results; requests of a stopped plugin that are still queued are executed; a plugin is not told that its pane closed; a result of an earlier load can be applied to a plugin that was switched off and on again quickly (a load generation counter is needed); the limit of 200 requests per 10 seconds is shared by publish, subscribe, refresh and setting changes, so a plugin with several counters at 10 Hz meets it.
- Rights and policy: remove the dead right `ioc.enrich` and the 2.x map `V2_PLUGIN_RIGHTS`; canonical forms of IP literals (`::ffff:1.2.3.4`) in `never` lines for relays; the triage allow list may read credential files (the user reviews each set before it runs); a mistyped `when` of a module command is always true (it should hide the command); `recording.redact_patterns` follows the case module although presentation mode and the timeline use it.
- Packages and CI: a man page for `secret` and `run` and shell completions; the package smoke tests could check `man patina`; one container per CI job (`--ephemeral`) for the self-hosted runners.

## 3.1

- Change mode, BMC access (IPMI SOL), optional session handover

## 3.2

- One container per CI job (`--ephemeral`) for the self-hosted runners, so a hostile job script cannot falsify the checks of its own run

## Later

- Ticket systems, containers, script automation, accessibility, a theme editor, a canvas, session replay, log queries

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
