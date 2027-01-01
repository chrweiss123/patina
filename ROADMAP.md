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
- 3.1 (2027-01-01): a calmer settings window with a confirm bar, vault format 2 (header authentication, a random vault key, XChaCha20-Poly1305 or AES-256-GCM-SIV or both, Argon2id presets, recovery code, FIDO2 keys, rollback counter, TPM or keyring quick unlock) with a new Secrets page and locking rules, AI assistant 2 (reads panes, read-only commands over a hidden channel, autonomous mode, panic button, drafts), plugin API 7.1 and a theme editor with an accent colour. See the [changelog](CHANGELOG.md).
- 3.2 (2027-01-01): the comfort release: settings in nine groups with a card menu, a new context menu with a host section and "Customize menu…", a table for the password manager, updates and help easier to reach, icons from Hugeicons Free. See the [changelog](CHANGELOG.md).
- 3.3 (2027-01-01): know the host before you type: the system state when connecting (failed services, full file systems, load, a needed reboot; off by default, one read-only command, right `ssh.state`), "Open SSH pane" that takes over port, user, jump hosts and identity file, a host note editor, a password table with shortened URLs and saved columns, updates that follow redirects only to GitHub release hosts, a problem report that masks much more, and a clean-up and bug hunt over the whole program. See the [changelog](CHANGELOG.md).

## 3.4

Connection checks and operations, and what 3.1 to 3.3 left open:

- Connection checks, reworked: three levels for the network checks too (as for Linux hosts), and a typed ssh command is read only as a setting, never as the reason for a check.
- NOC: detect the vendor of a device (Juniper, Cisco, Aruba, HPE, VyOS, UniFi); the state of the interfaces only on a click on the host card, shown in the pane (network devices through a jump host with a password); an info icon with a hint how to extend the checks for a device Patina does not know.
- Connection checks: change mode (a change window with before and after state), BMC access (IPMI SOL), optional session handover.
- CI: one container per CI job (`--ephemeral`) for the self-hosted runners, so a hostile job script cannot falsify the checks of its own run.
- Terminal: input method support (CJK, `Ctrl+Shift+U`); it needs its own text widget because the canvas cannot ask for an input method.
- Vault and AI: one atomic change of all locks when a second factor is added or removed, a lower ceiling for the key derivation, rotation of the weekly backups, the password filler waits for the unlock (queue), quick unlock by TPM 2.0 tested on real hardware, the clipboard cleared on quit, a check of the recovery code and a printable code without a print spool, a Bitwarden login inside Patina, a cancel for one command of the assistant, the approval dialog drawn above the sidebar.
- Plugins: the signed repository index lists the schema of `net_target` settings; behind a proxy the proxy resolves a typed name again.
- Hosts: the cockpit and the host lists still key typed-in hosts by address.
- Window: settings rows with a wide control squeeze their label below 800 px; the log of the assistant is small at 200 % scale in a window lower than about 500 px; the navigation has no selection transition; links "More" in the what's-new window; support for screen readers (see `docs/accessibility.md`).
- Small points from the 3.3 review: `patina` with an unknown argument starts the window instead of failing, `--help` into a closed output panics, `--check-config` ignores extra arguments; `cargo build -p patina` alone fails (the relay crate needs its `server` feature; the workspace and release builds are fine); the update log masks `api.github.com`; closing a placeholder pane (module off, plugin gone) cannot be undone and a saved zoom is not restored; a too-new vault file is reported as "damaged"; a crash between the vault write and the re-sealing of the KeePass keys in a rekey leaves the keys sealed under the old key until the next rekey (a two-phase scheme); the clipboard-clear timer stops during suspend; one odd Bitwarden item fails the whole list; more places split a URL by hand instead of with `urlhost::split`; the approval queue of the relay (1000 entries) can be filled by a multi-use invitation; the state check drops a login banner without showing it.

## 4.0

- patina-hub, built on the relay: shift log, plugin repository mirror, login with an SSH key or an SSH CA, an invitation as fallback.
- A first-setup wizard.
- A final check: security, accessibility and performance of the whole program before the next big step.

## 5.0

Deliberately many big features, above the [release scope guideline](#release-scope-guideline):

- Teleport natively: hosts with labels, login state, several clusters, ssh, tunnels and files over Teleport, access requests, recording notice and moderated sessions, App Access, databases and Kubernetes, labels in the cockpit
- Quarantine pane
- Fleet queries
- Script automation
- A topology map
- Ticket system integration
- Container integration
- Canvas mode
- Session replay

## Deferred without a date

- Windows and macOS

## Small candidates

Log queries. Ed448, hybrid relay certificates, HQC, the crypto crates from 1.0 on. Plugin table columns measured instead of estimated. CI: the fast checks once per push while a pull request is open.

## Release scope guideline

From 4.0 on, each major release aims at:

- 3–4 big features
- 5–10 add-ons (medium size)
- any number of small adjustments

This is a guideline, not a rule: the maintainer may deliberately deviate from it.

## Not planned

Central management or distributing policies, a four-eyes principle, SIEM export.
