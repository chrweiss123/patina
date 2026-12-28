# Roadmap

Patina is a private project. This roadmap shows direction, not dates.

## Released

- 1.0: rule engine and admin policy, plugin management, SSH tunnels, evidence log, input editor.
- 2.0 (2026-12-28): VPN per pane, persistent sessions, tmux, remote access and live sharing over your own relay (post-quantum), runbooks, watch mode, tables, case files, AI assistant, team library, plugin API 3 with sidebars, host cockpit. See the [changelog](CHANGELOG.md).
- 2.1 (2026-12-28): settings with a sidebar, search and reset per option; host info with documentation links; clocks for more time zones and timestamps in UTC and local time; a clipboard history of Patina's own copies; the CI in stages.

## 2.2

- Plugin display fixed: no doubled titles, content heights instead of fixed ones, badges that never wrap, table columns with minimum widths, buttons that flow side by side; the plugin page in the settings with tabs per plugin (Overview, Settings, Rights, Log)
- Plugin API v4, building blocks: more colours, buttons with colours and variants, clickable tiles and badges, rows of fields, richer table cells, expandable table rows, multi-select, segmented choices, debounced text fields, plugin settings in sections; actions to open the plugin's settings, copy to the clipboard, open a host in a tab, pane or split, publish from manual calls
- Plugin API v4, declarative extensions: context menu entries, hover cards on detected host names, badges in the pane header, status bar and command palette entries, shortcuts the user can change; each one a right of its own; v3 plugins run unchanged
- SDK, example and documentation for v4, `--plugin-tool verify` for v4
- AI comfort: the AI sidebar for a pane from its context menu, visible progress, a reach of one, several or all panes, levels from read to autonomous (time-limited, with a warning), live hosts always confirmed, policy can forbid levels, a notice on possible prompt injection

## 2.3

- Support for coding agents and a tool check (to be specified)
- Relay management in Patina: a one-time admin code, roles (admin, approver, member), optional approval by members, a queue, blocks, invitations, activations, a signed log
- Sharing over the relay: end-to-end encrypted storage, folders, write rights per folder (inherited)

## 2.4

- Connection checks for SoD/NOC (opt-in, read-only over a second ssh channel): Linux checks; network devices (Juniper, Cisco, Aruba, HPE, VyOS, UniFi) with vendor profiles as data files; a notice with an enhancement issue for devices not supported
- Compare outputs

## 2.5

- SOC tools: decoders, IOC enrichment, a timeline, triage sets

## 2.6

- Change mode, BMC access (IPMI SOL), optional session handover

## 2.7 and later

- Ticket systems, containers, script automation, accessibility, a theme editor, a canvas, session replay, log queries

## 3.0

Deliberately five big features, above the [release scope guideline](#release-scope-guideline):

- Windows and macOS
- Teleport natively: hosts with labels, login state, several clusters, ssh, tunnels and files over Teleport, access requests, recording notice and moderated sessions, App Access, databases and Kubernetes, labels in the cockpit
- Quarantine pane
- Fleet queries
- patina-hub, built on the relay: shift log, plugin repository mirror, login with an SSH key or an SSH CA, an invitation as fallback

## Small candidates

Ed448, hybrid relay certificates, HQC, the crypto crates from 1.0 on.

## Release scope guideline

From 3.0 on, each major release aims at:

- 3–4 big features
- 5–10 add-ons (medium size)
- any number of small adjustments

This is a guideline, not a rule: the maintainer may deliberately deviate from it.

## Not planned

Central management or distributing policies, a four-eyes principle, SIEM export.
