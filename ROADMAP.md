# Roadmap

Patina is a private project. This roadmap shows direction, not dates.

## Towards 1.0

- [x] Rule engine and admin policy (`/etc/patina/policy.toml`)
- [x] Plugin management: tiles in settings, multiple plugin repositories, full developer documentation
- [x] SSH tunnels and connections (port forwards, jump hosts, reconnect)
- [x] Evidence log (timestamps per line, export, redaction)
- [x] Input editor (multi-line input, suggestions from history)
- [x] Compatibility, robustness and performance
- [x] 1.0 polish (stable config formats, user docs, tidy context menu)

## 2.0 (scope frozen)

Networking and SSH
- [x] VPN per pane: WireGuard profiles (import, keyring, export without keys), tunnel in a user and network namespace without root, no leak, own DNS, pane header status, policy, AppArmor profile for Ubuntu
- [x] Automatic SSH multiplexing
- [x] Password filler for sudo prompts (and ssh passphrases, from the system keyring)
- [x] Drag and drop files into SSH panes (SFTP upload; local panes get the quoted path)
- [x] tmux integration (control mode)
- [x] Persistent sessions
- [x] Shared live sessions (end-to-end encrypted, post-quantum): share a pane with paired devices or a guest, view only until you allow typing, security status per connection, emergency stop, hints for flagged hosts and VPNs
- [x] Remote access: pairing by QR code or typed code with digit comparison, trust levels with rights and an end, device list with an immediate block, optionally a security key (YubiKey/FIDO) touch before every connection with a device
- [x] Own relay (`patina-relay`): own port with post-quantum TLS, behind a reverse proxy, or only inside WireGuard; several relays with failover, a direct path in the LAN or WireGuard, reachable through the session service while Patina is closed, `[remote]` policy
- [x] Serial console, Mosh, Telnet

Analysis
- [x] Runbooks with executable steps
- [x] Watch mode with change highlighting
- [x] Log highlighting (IPs, hashes, IOC lists)
- [x] JSON and CSV output as tables
- [x] Case file / incident mode with tamper-evident timeline

AI assistant
- [x] Local, self-hosted and cloud providers, selectable models
- [x] Chat and agent mode
- [x] Optional data classification levels and guard rails; visible "AI mode" indicator per pane
- [x] Semantic search over history, evidence logs and case files (local embeddings)
- [x] Runbooks and wiki articles from sessions

Comfort and organisation
- [x] Workspaces
- [x] Presentation mode (configurable masking)
- [x] Job overview
- [x] Git info for local folders, GitHub via plugin
- [x] File browser (local and SFTP)
- [x] Team library via Git: snippets, runbooks, host lists, rules and shared plugin data; fetch and publish on click, changes reviewed before they apply, conflicts resolved per item

Plugins
- [x] Plugin API v3: timers, a key-value store, the clock and time zone, answers of up to 64 MiB with gzip, notices, a header element, desktop notifications, host subtitles and badges, a save/open dialog, trusted plugin sources
- [x] Plugin UI panels (pulled forward from after 2.0 into 2.0.0-alpha.4): declarative plugin sidebars with tables, filters, groups, details, row actions and forms
- [x] Host cockpit

## Release scope guideline

From 3.0 on, each major release aims at:

- 3–4 big features
- 5–10 add-ons (medium size)
- any number of small adjustments

This is a guideline, not a rule: the maintainer may deliberately deviate from it.

## Not planned for now

Session replay, Windows, macOS.
