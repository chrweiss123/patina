# Changelog

All notable changes to Patina are listed here, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the version numbers
follow [Semantic Versioning](https://semver.org/).

Patina shows the entries of a new version once after an update ("What's new",
also available from the command palette). The file is built into the program;
nothing is fetched from the network.

## [3.3.0] - 2027-01-01

Patina 3.3 helps you know a host before you type: the state of a system when you connect, ssh options that survive "Open SSH pane", a note editor for hosts. It also closes what the review of 3.2 left open and ends with a clean-up and a bug hunt over the whole program.

### Highlights

- System state when connecting: the host card of a Linux host shows failed services, full file systems, load, uptime and a needed reboot, read with one constant read-only command. Off by default; you name the hosts.
- "Open SSH pane" takes over port, user, jump hosts and identity file from a typed ssh command, and a host note editor writes the Markdown note of a host.
- Password manager table: long URLs are shortened with the whole address as tooltip, and the chosen columns are kept.
- Safer updates and reports: redirects only to GitHub release hosts; "Report a problem" masks much more.

### Added

- System state: `[checks] state_mode` (off, hosts, all), `state_hosts`, `state_checks`, `state_fs` (50 to 99 %); the right `ssh.state` (policy: `deny = ["ssh.state"]`); the line on the cockpit host card with "Check state" and "Check again"; fuzz target `system_state`.
- Open SSH pane: `-p`, `-l` or `user@host`, `-J` (up to eight hops) and `-i` are taken over from the running command line (an argument list, no shell); the other options are named in a notice. Fuzz target `ssh_options`.
- Host note editor ("Host note…", command `hosts.note`): Markdown up to 8000 characters, Ctrl+S, a question before unsaved changes are lost; it saves the entry `Note: <host>` of the inventory.
- `[secrets] table_columns`: the choice of columns of the password table is kept, with Reset; long URLs are shortened by their display width and the whole address is the tooltip.
- "What's new" window: resizable, centred, at least 480 x 360.
- `docs/security-review-3.3.md`.

### Changed

- "Report a problem" also masks folders below home (except hidden Patina and desktop folders), `/mnt` and `/media` paths, the host and user names of saved lists and `~/.ssh/config` (also inside words), MAC addresses, machine and serial numbers, cookie headers, `psk`, `docker login -p`, key fingerprints and public keys, and keys and tokens in links.
- Context menu: the cards never overlap and stay inside the window (the group moves aside, or takes the place of the menu in a narrow window).
- Internal clean-up over the whole program: dead code, duplicate helpers, unused dependencies (the main crate no longer lists wasmtime) and stale comments removed.

### Fixed

- Hovering over a long program link no longer checks its target again for every cell of the link (a link of a few thousand characters took seconds to find its ends).
- The wrap toggle of the preview pane wraps at the width of the pane instead of after about ten columns.
- A shortcut of a command whose module is off (or whose plugin is not loaded yet) no longer takes the chord away from another of your shortcuts when the settings are read.
- `sharing.hint_hosts` in the config file is read the way the settings page applies it (one line, no invisible characters).
- A named pipe in place of `settings.toml` no longer hangs the start.
- Texts with a value that contains a placeholder (unit names, error texts of a host) are no longer expanded twice.
- System state no longer fails with "did not answer the way a Linux system does" when the host prints a banner or startup output before the result; "Check state" without a shared connection keeps the ssh session a plain command (`SessionType=default`, `ForkAfterAuthentication=no`, `StdinNull=yes`) whatever your ssh configuration says.
- One-time codes: a bare Base32 secret with `=` padding, and an `otpauth://` link with a malformed `%` escape in an unused parameter (such as `issuer`), now work.
- Updater: after the package manager replaced Patina while it was running, the next update check still recognises the installation kind; the config check of the problem report runs in that case as well.
- A case-only rename of a secret is one write, so it cannot lose the secret; a backup no longer deletes the temporary file of another writer; a hostile KeePass time no longer overflows in the "changed" cell.
- German texts address the reader consistently with "du".
- The test of the port check no longer fails by chance on a busy machine.
- A reattached kept shell whose full-screen program had written more than the replay ring holds gets the alternate screen, mouse, bracketed-paste, cursor-key, cursor and autowrap modes set again.
- A character with countless combining marks no longer freezes drawing or screen share (at most 32 marks are drawn).
- The session service no longer keeps a growing list of ended control connections.
- A reattached kept shell starts its replay in the modes in force where the kept output begins: a full-screen program that had already ended no longer leaves its screen on the main screen, and the modes 47 and 1047 (which the terminal ignores) are ignored.
- A character cut by a read boundary after a full row of combining marks no longer lets another row of marks onto the same cell.
- The host card shows the system state of a pane connected to a host from `~/.ssh/config` with a `User` line (it offered "Check state" instead); "Check state" and "Check again" connect the way the pane does (its `-J` and `-i`), so they use its shared connection.
- System state says "No reboot needed" only on Debian and Ubuntu; other hosts without `needs-restarting` show "not available".
- The problem report no longer drops the log lines after a path with an unclosed quote.
- An unknown entry in `checks.state_checks` is left out with a notice and kept in the backup; the known checks stay.
- A crash between the vault write of a new key and the new seal of the KeePass key file no longer loses the keys; rekeys that crashed in a row no longer pile up `.prev` copies or block the next one; a Patina still on the old vault key no longer replaces the key file another Patina sealed for the new one.
- Remote access: a session no longer stalls when both devices start a key update at once and the answer overtakes the other request (after a path switch or on a relay that reorders frames).

### Security

- patina-relay: a revoked access key whose connection was waiting out the brake after a failed team request (up to 5 minutes) or the bandwidth limit kept that connection until the wait was over; it now ends at the next sweep like any other.
- The update check and the download follow redirects only hop by hop to https on `github.com`, `api.github.com`, `objects.githubusercontent.com` and `release-assets.githubusercontent.com` (default port, no user info, no IP address, at most five hops). Any other target ends the request before it is made.
- System state: one constant command, read-only, with no input in it; the answer is read as hostile input (64 KiB, 400 lines). A click without a shared connection uses `BatchMode=yes` and `StrictHostKeyChecking=yes` and writes nothing to `known_hosts`. Presentation mode hides unit names and mount points on the card.
- The tooltip of the password table no longer shows `user:password@`; addresses without a scheme and with `\` are read the way browsers read them.
- A command line longer than 64 KiB is not read cut, so "Open SSH pane" no longer loses a typed `-J` or `-i`.
- The host note editor writes only its own entry, atomically, with mode 600.
- Rekey of the vault no longer leaves the KeePass key file sealed under the old vault key: if the keys cannot be moved to the new key the file is removed and you are told; a failed rekey removes its own copy of the vault with the old key, a working one the copies that unfinished rekeys of the same vault left.
- Locking a KeePass or Bitwarden source wipes its key at once, even while a read or a `bw` run is in progress.
- A program can no longer make the terminal core grow without bound through OSC 8 hyperlinks (an OSC 8 string is cut at 4096 bytes; the links of a pane may use 32 MiB until its scrollback is cleared; a link past that prints as plain text) or through zero-width and combining characters (more than 32 in a row are dropped before the core keeps them).
- Relay library: a device keeps the newer version of a shared object it has already seen when the relay (restored from a backup, or hostile) shows an older one.
- Copy, screen text and screen share leave out text drawn in the colour of its own background (it was copied along; only the "hidden" attribute was blanked before), as search and links already did.
- The problem report also masks cookie headers, `psk`, `docker login -p`, key fingerprints and public keys, host names of two labels and the first folder below `/opt`, `/var/www`, `/var/lib` and `/tmp`.
- A review of the new parts, see `docs/security-review-3.3.md`.
- Erasing the history (`CSI 3 J`) on the alternate screen no longer renews the memory budget for hyperlinks; a program switching screens could otherwise grow link memory without bound.
- The problem report masks the values of the unlocked vault before anything else, so a password that contains the user or host name no longer leaves its other characters in the report.
- Text drawn in the colour of its own background is also recognised when the two colours are written differently (`ESC[31m` on `ESC[48;5;1m`, a 256-colour on the same true colour): it is not copied, searched or sent to the AI.
- A pipeline with an ssh command line longer than 64 KiB still counts as remote (file links, reported folders, images over ssh).
- Restoring a backup with weaker key derivation settings than the vault it replaces needs the tick also when no keyring is available.
- KeePass: key derivations running at once use at most 1 GiB together, so several large files unlocking with the vault cannot exhaust memory; the gzip stage no longer leaves an unwiped copy of the decrypted data.
- Passphrase generator: no part of a generated passphrase is left unwiped on the heap.
- Remote access: a device's direct-path connection closes when its last session ends (refused, revoked, blocked or closed); a paired device or guest could keep all direct-path slots open after its block or end.
- Remote access: unticking "existing sessions" (or "new sessions" for a shell it started) lets go at once of a kept shell the device has open.
- Remote access: pairing a blocked device again is refused ("This device is blocked – unblock it first."); a new pairing never lifts a block.
- Remote access: only the window that runs remote access changes the paired devices; the Devices page of another window only shows them. A block or removal written by another process of yours reaches the running remote end within a second and ends the device's connections; it is never undone by a later write.
- Remote access: a handshake the session service answered just before the window took over is no longer answered a second time when a relay plays it back.
- Relay library: a relay that withholds a shared object for a while and then shows an older version of it can no longer bring the old version back to a device that saw the newer one.
- patina-relay: a revoked access key whose connection was waiting out the brake after a denied address registration ends at the next sweep too.
- Vault: a new password, the first security key or key file, a removed lock and a new recovery code give the vault a new key in the same step (with a new recovery code when it has one). A copy of the vault from before (a backup, `.prev`, `.vor-restore-…`) still opens with the old password, code or key, but its key no longer opens the vault of today.
- Vault: in a vault the recovery code opened, changes of the locks ask for the vault password and check it; vaults with a key file lock are asked for the file when the vault gets a new key.
- Bitwarden: the master password goes to `bw unlock` through a pipe on its standard input; it is no longer in the environment of `bw`, where other processes of the same user could read it.
- Vault takeover: a 3.0 security key credential over 900 bytes is refused before anything is written, instead of making a vault that cannot read it back.
- Backup and weekly backup: the dialogs warn when other users can change the backup folder.
- Quick unlock: each Patina instance keeps its own blob; another instance no longer removes or replaces it, and blobs of instances that are gone are still cleaned up.

## [3.2.0] - 2027-01-01

Patina 3.2 is a comfort release: a clearer settings window, a new context menu, a table for the password manager and help that is easier to reach. Settings files, vaults and plugins of 3.1 keep working unchanged.

### Highlights

- Settings in nine groups (General, Terminal, Snippets & automation, Connections, Password manager, AI assistant, Plugins & modules, Security & privacy, Advanced). Every card has a title row; "⋯" resets a whole card.
- A new context menu: what fits the click first, a section for the detected host, groups that open beside the menu, and "Customize menu…" to hide entries.
- Icons from Hugeicons Free throughout the window.
- The password manager as one table over the vault and every connected manager (KeePass, Bitwarden, system keyring): filters, search, sortable columns, copy buttons and one-time codes; a KeePass file can be unlocked with the vault.
- Updates in the settings and a notice bar: progress, cancel, the signature check as its own step and an update log; "Report a problem" builds a cleaned diagnostic report that you check before it goes anywhere.

### Added

- Settings: own pages for connection checks, the four parts of the password manager (Entries & sources, Vault, Locking & notices, Scripts & access) and the AI assistant (Providers & models, Rights & autonomous mode, Classification); an "About Patina" card on the System page (version, licence, fonts, icons).
- Card menu "⋯" in the title row of every settings card with "Reset this card"; the per-option reset stays.
- Context menu: a host section (open an SSH pane to the pane's host, host note, tunnels, disconnect, docs, plugin entries), groups (Command block, Pane, Copy as, Search, AI, Tools, Plugins), "Search for the selection", and "Customize menu…" with ticks that are saved in `[menu] hidden`. A host found in the text only fills the quick connect; nothing is started from text.
- Password manager table: chips per source (with a gear for unlock, lock, refresh and "Unlock with the vault"), search over name, user, URL and group, sortable and hideable columns, selection with a detail area, copy of user, password, URL and one-time code (cleared after the set time, never in the clipboard history), reveal with a time limit; up to 20,000 rows, only the visible ones drawn.
- One-time codes (TOTP, RFC 6238: SHA-1, SHA-256, SHA-512, 6 to 10 digits, Steam) from KeePassXC (`otp`), KeePass 2.x (`TimeOtp-*`, `TOTP Seed`) and Bitwarden (`bw get totp`); seeds are read only when a code is asked for and never kept.
- "Unlock with the vault" per KeePass file (off by default): the file's key is kept encrypted in `vault2.kdbx-keys` next to the vault (its own sub-key of the vault key, bound to this vault); the file opens with the vault and locks with it. Backups do not contain it.
- Updates card on the General page: search, the offer with its size, download with progress and Cancel, "Checking the signature …", "Installing …", failures with the step and a hint, "Try again"; for apt, dnf, pacman and AUR installs the command to copy. A notice bar in the window offers the update ("Update now", "What's new", "Later").
- Update log: every search, download, signature check and install in `patina.log` (`update:`), without credentials or query strings; "Show update log" in the card.
- "Report a problem": version, package type, system, desktop, the configuration check and the last 200 log lines, cleaned (home folder, IP addresses, host and user names Patina knows, secrets, e-mail addresses, your own redaction patterns, control characters), in a preview with a tick per part; copy, save as a file (never overwrites, mode 600) or open a prefilled issue on GitHub. Nothing is sent automatically.

### Changed

- Icons: the line icons and the text marks used as icons (tabs, menus, pane frames, preview, meter) are drawn from bundled Hugeicons Free SVG files (MIT, see `assets/icons/hugeicons/LICENSE.md`).
- Settings navigation and page names: "Theme" is now "Theme editor", "Layouts" "Layouts & workspaces", "Remote access" "Relay & sharing", "Privacy" "Presentation mode", "Rights" "Rights & log"; the classification moved from Privacy to the AI assistant. The keys in the settings files are unchanged.
- The updater downloads in chunks with progress and cancel; the signature check, the trusted comment, the rights gate and the install through pkexec are unchanged.

### Fixed

- Settings window: its right edge, bottom edge and corner could not be dragged (the handles had no height), and only the title text moved it; now the whole header moves it.
- Windows with an open dialog could not be resized: the dialog's backdrop took the press at the window edge and closed the dialog. The window's resize edges now come first.
- Plugins: the leftover requests of a stopped plugin run no longer hold up the requests of running plugins (at most 256 were taken per tick, leftovers included).
- Copying a KeePass, Bitwarden or keyring entry did nothing: the copy treated every name as a vault name and vault names do not allow the `:` of `kdbx:work/Mail`, so the value was never read and no message said so. Source entries are now read from their source and copied like vault values.
- A vault and its backups written with "Unlock with the vault" switched on open in Patina 3.1 without "damaged": the keys are no longer an entry of the vault. Keys that an earlier development build kept in the vault move to the new file.
- "What's new" can be resized at its right edge, bottom edge and corner like the settings panel.
- The chosen row of the password manager table has room for its three buttons (the one-time code button was cut off).
- The fuzz crate builds again with the 3.2 modules.

### Security

- The KeePass keys file is bound to its vault (id and key), sealed with XChaCha20-Poly1305 and a key commitment, and refused for another vault, a changed file or an older format; it has a fuzz target (`vault_keys`). See `docs/security-review-3.2.md`.
- The build dependency `minimatch` of the JavaScript example plugin is pinned to 11.0.25 (three Dependabot advisories; build time only, not part of Patina or the plugin).

## [3.1.0] - 2027-01-01

Patina 3.1 gives the settings window and the vault a new look and rebuilds the vault and the AI assistant on a stronger base. Settings, vaults and plugins of 3.0 keep working.

### Highlights

- A calmer settings window: icons, a search (`/`), two columns, "Saved · Undo", and a confirm bar on the pages that matter (Secrets, Remote, Policy, Rights, AI, Plugins), so nothing sensitive changes before you press Apply.
- Vault format 2: an authenticated header, a random vault key, XChaCha20-Poly1305 and/or AES-256-GCM-SIV, Argon2id presets, a recovery code, FIDO2 keys and a rollback counter. The 3.0 vault is taken over with a `.vor-3.1` backup.
- A new Secrets page: protection at a glance, an entry table with reveal by level, a generator, rotation reminders, a health check, an access log, weekly encrypted backups and rules for when the vault locks.
- AI assistant 2: it reads your panes and runs read-only commands over a hidden channel; writing asks. Autonomous mode is off until you allow it, and a panic button (`Ctrl+Shift+Alt+S`) works everywhere the AI works.
- Plugin API 7.1 (additive; plugins for 7.0 run unchanged): Patina commands with your confirmation, a file dialog, a server address you type, buttons and trees on settings pages, the active pane's host, time zone and language.
- An accent colour that stays readable in every scheme, an editor for your own colour schemes with contrast checks, and a "What's new" window.

### Added

- Settings window: header with version and search, navigation with icons, lock marks and sub-pages, page headers with a short description, cards, two columns from 1100 px, a reset per option, a confirm bar (Apply, Discard) with a list of what is staged, "Unsaved changes" when you leave, and the toast "Saved · Undo". See "Settings pages" in the handbook.
- UI foundation: resolved design tokens (scheme, accent, scale, reduced motion; AA contrast by construction), 40 line icons and shared blocks (card, switch, segmented control, dialog, notice, toast, empty state). The gallery is in `docs/ui-foundation.md`.
- Accent colour setting and a theme editor: your own colour schemes with a live preview, contrast warnings, import and export; status colours in theme files.
- What's new as a window with highlight cards and paging.
- Vault format 2 (`docs/vault-format.md`): see the highlights. Backup and restore with checks, a rollback counter in the file and in the system keyring, and `migrate_legacy` with the backup `.vor-3.1`.
- Vault locking: rules (on screen lock, when idle, after a fixed time, on suspend), a state machine, a notice bar after an automatic lock with the waiting accesses, second factors (FIDO2 hmac-secret through the existing libfido2 client, a key file of which only a salt is stored), quick unlock (system keyring or TPM 2.0) and a policy for all of it (it can only be tightened).
- Pending accesses: a script that needs a locked vault waits for 1 to 30 minutes (default 10), is listed with who, what and when, and is released only after the unlock and one confirmation.
- Vault tools: password and passphrase generator (its own 2048-word list), clipboard cleared after the set time only if it still holds the copy, rotation reminders, a health check and an access log.
- Weekly encrypted backup into a folder (`[secrets] backup_weekly`, `backup_dir`).
- AI agent: tools `read_pane`, `read_file`, `run` over several panes (at most four at once), `plugin_data`, `case_note`, `write_runbook` and `write_host_note`; a parser that classifies commands as read, write or credential (credential files are always denied); short event hints; `[agent] place = "channel" | "pane"`, `autonomous`, `hints`, `reach` and `keep_history = off | ask | case`. See `docs/ai-agent.md`.
- AI bar in the new style: approval cards with a class chip and `Alt+R`, `Alt+E`, `Alt+D`, a strip for what runs, a counter of what waits, draft and "Save this session?" cards, the panic report, and provider rows with approval chips on the AI settings page.
- Hybrid cryptography (`docs/hybrid-crypto.md`): known-answer tests and a fuzz target for the key exchange (ML-KEM-1024, FrodoKEM-1344, X25519) and the signature (Ed25519 and ML-DSA-87).
- Plugin API 7.1, SDK 1.1, example `board-71` and the chapter "What is new in 7.1": `commands.run` for Patina commands (rights `commands.patina` and `commands.patina.risky`), `dock.open`, `pane.host`, `files.open`, `files.save` and `files.take` (right `files.dialog`), the setting kind `net_target`, the kinds `button` and `tree`, coloured choices, code marks, card buttons with arguments, several counters in one status item, struck text and the checkbox node, the host of the active pane, time zone, language and a locale change event.
- Handbook page "Upgrading from 3.0 to 3.1".
- Man pages for `patina-secret`, `patina-run` and `patina-plugin-tool`, and completions for bash, zsh and fish in every package.
- Docks: a left and a right dock open at once, files start at the left, and a view placed as pane or tab is shown again instead of opened again.
- Terminal: a selection dragged past the pane edge scrolls the history, a split beyond the depth limit shows a notice, a tab switch by shortcut takes the keyboard out of a dock, and a rewrite or rotation of a followed file is seen.
- File preview: the shortcut `Ctrl+Shift+Alt+O`, indented code blocks and reference links in Markdown, UTF-16 files, and a byte order mark in front of JSON.
- Hosts: the settings export carries port, user and tags of typed-in hosts.

### Changed

- The settings window is drawn in the new frame; the pages Secrets, Remote, Policy, Rights, AI and Plugins stage their changes until Apply.
- The vault of 3.0 (format 1) is read and, when you agree, taken over into format 2. Before that Patina writes a copy `.vor-3.1`.
- Autonomous mode of the AI is offered only after `[agent] autonomous = true`.
- The status bar starts with the item "AI agent" (hidden while idle).
- `patina-settings` gains `Choice.color`, `Kind::Button` and `Kind::Tree`; existing settings files are unaffected.
- The nightly fuzz shards divide a one-hour budget among their targets.
- The idle lock of the vault allows 1 to 240 minutes (3.0: 720), default 15 (3.0: 10). A larger value in `settings.toml` is noticed at the start and kept in `settings.toml.bak`. In general, `settings.toml` is copied to `settings.toml.bak` before a rewrite that would drop a number out of range or an unknown choice.
- The tools `tpm2-tools` and `fido2-tools` are looked for only in administrator folders, never in your `PATH` (a copy in `~/.local/bin` is no longer used). A name-based `net_target` that must be public does not work behind a proxy.

### Fixed

- A 3.0 vault whose header is damaged, a cut-off or unreadable vault file of either version, and a folder or link in the place of the vault no longer show as "no vault": the Secrets page says "Vault found, but it cannot be read" with the path, and offers nothing that could replace the file.
- Secrets page: after a failed unlock the password field takes the keyboard again, a wrong password in the takeover dialog is wiped from its field, and a 3.0 vault that waits for takeover is named in the status pill instead of "No vault yet" (no "Create vault" button next to the takeover banner).
- Customise: an item that fits several bars is one row of the list and lands in the bar it is dropped on. Saving a layout keeps preview panes and plugin views.
- The keyboard highlight of a long context menu scrolls into view; the rights card scrolls its text so the Allow buttons stay in view in small windows.
- Plugins: a result of an earlier load is no longer applied to a plugin that was switched off and on again, a stopped plugin runs nothing, a plugin hears that its pane closed, chatty events are merged, plugin notices yield to system notices, and the request limit is counted per kind.
- Hosts: a save never overwrites a file that another Patina wrote (it loads that version instead), the backup is renewed, and groups from the ssh configuration show in the host lists.
- A mistyped `when` of a module command hides the command and is logged once. Own redaction patterns belong to their own group and no longer follow the case module.
- The notice "Sent N bytes to ..." of the AI showed a placeholder.
- The vault no longer drops a new recovery code when it locks during the change, never unlocks the keyring on its own, says when it leaves a copy of the old vault behind, keeps an earlier copy when you restore twice in a second, and a backup folder that cannot be read no longer gets a new file every ten minutes.
- A theme you write by hand is never replaced by a new theme of the same name, even when it does not load.
- The accent colour field and the `/` shortcut no longer take keys meant for other controls.
- The conformance test for `smcup`/`rmcup` no longer races the reset of the pane.
- The self-hosted runner hooks ended with an error under `bash -e` and failed every job.

### Removed

- The rights `ioc.enrich` and the 2.x map of plugin rights, which nobody checked.

### Security

- Creating, taking over or restoring a vault, a backup and every copy Patina keeps (`.vor-3.1`, `.vor-restore-…`, `.prev`) never replace a file that is there, also one that appears at the same moment: the name is taken atomically or the action stops. A failed takeover no longer removes a file it did not write.
- Vault format 2 authenticates its header, binds every entry to its place with sub-keys of HKDF-SHA-512, checks a key commitment before it decrypts, refuses a rolled-back file and clears keys from memory. The vault key is locked in memory, core dumps are switched off, and the Secrets page warns when either fails.
- The AI runs on its own only commands that a parser calls read-only, and never reads credential files; live hosts always ask, autonomous mode is never stored and the policy can forbid it, and the panic button works with dialogs open. Documents the AI drafts are new files only and need your click.
- AI agent: a program of a submodule's own filter can no longer run through `git status`, `git diff`, `git log` or `git show` (the submodules are always ignored; `--dirty` and `--ignore-submodules` are denied); `git branch -- name` asks first; a credential path glued to a short option (`grep -f.ssh/config`) is denied; the agent's folder hides and refuses credential names such as `id_rsa`, `*.pem`, `*.kdbx` and `terraform.tfstate`; links named by a read command on an ssh host are resolved on the host first.
- A plugin never sees the path of a file dialog and cannot set a server address you type, and an update that widens the address schema asks again; only public addresses are used unless the schema allows private ones, with a resolver filter against DNS rebinding. Policy lines that name a Patina command hold whatever its arguments are.
- Plugins: a command that a plugin, a script or the agent started no longer counts as an action of the user (a plugin could open its sidebar without `dock.open`), `commands.run` is limited to 20 starts per 10 seconds, an update from a trusted source can no longer add Patina commands unseen, a `net_target` setting has no default address, and the install review names the Patina commands a plugin may ask for and what an update adds. 6to4, local NAT64 and `3fff::` addresses count as non-public.
- The triage allow list never reads credential files; relay host names with a numeric last label are refused; IP literals are compared as addresses.
- The password prompt, the recovery code, typed server addresses and the rows of plugin pages are masked in presentation mode.
- Vault: after a quick unlock, "change password" and "new key" ask for the real password; a new recovery code and any change of the security keys, key files or locks ask for the vault password.
- Vault: quick unlock is also sealed under a random value that lives only in the memory of the running Patina, so other programs of the user that read the file and the keyring (or the TPM) open nothing.
- Vault: taking over a 3.0 vault with a security key keeps the key as a requirement (two touches). A copied secret that waits to be cleared leaves the clipboard when Patina quits. Core dumps and debugger attach are off from the start of Patina. A key file that is a FIFO no longer blocks.
- AI agent: read commands no longer run a program from the pane's folder; `ip link s …` is no longer read-only; `git status` and `git diff` refuse repositories with filter programs; option values that name devices are refused; many more credential stores are denied; case notes are redacted like drafts; the panic button also takes back a standing "Allow list" level.
- Plugins: a name-based server address that must be public is refused behind a proxy (DNS rebinding), more non-public IPv6 ranges are refused, the confirmation card shows every argument whole (over 80 characters are refused), an update that adds Patina commands asks again, and hidden characters in suggested file names are refused.
- Settings: editing `config.toml` while Patina runs can only tighten the vault and agent rules (the lock rules, quick unlock, waiting time, clipboard time, backups, autonomous mode, hints, reach and history; a notice says so), a policy limit for the clipboard time always beats "never", and the backup folder never travels in an exported settings file.
- The review of the new cryptography and AI rights, with its findings, fixes and remaining limits, is in `docs/security-review-3.1.md`.

## [3.0.0] - 2026-12-31

Patina 3.0 is a rebuild around a modular core, without backward compatibility with 2.x: the first start renames the folders of 2.x and begins with the defaults. It contains everything of 2.5.0 (connection checks) and 2.6.0 (SOC tools); 2.6.0 was never released on its own.

### Highlights

- A rebuild without backward compatibility: the first start renames the folders of 2.x to `<name>.vor-3.0`, deletes nothing and starts with the defaults ("Upgrading to 3.0" in the handbook).
- A modular core: one layout tree for tabs, splits and docks, one command registry, one rights engine, one settings schema, design tokens, Fluent texts and one host inventory.
- Patina's own features are modules you can switch off in Settings → Modules: assistant, file tree, case file, secrets, connection checks, SOC tools, relay, broadcast, tunnels and more.
- Plugin API 7: WebAssembly components and Lua in one sandbox with the same rights, and a dock point, each with a right of its own, for every place a plugin may add to. The plugin book is new.
- Signed plugin packages (hybrid Ed25519 and ML-DSA-87) and plugin repositories: add one by its key fingerprint, then fetch, install and update on your click.
- Customise mode: drag items into the head bar, pane header, pane footer and status bar, and place the sidebar views in docks, panes or tabs.
- File preview, a read-only pane for Markdown, JSON, YAML, CSV, logs and PNG, on this computer and over ssh.
- Included from 2.5.0 and 2.6.0: connection checks with health badges for servers and network devices, and SOC tools (decoder, IOC search, timeline, triage sets).

### Added

- First start of 3.0 (`patina --first-start` does it without a window): the folders `patina` of the config, data, state and cache home are renamed to `patina.vor-3.0` (a taken name gets `-2`, `-3`, and so on and is never replaced), new folders and the marker `format-3` are made, and a notice names the renamed folders. It is atomic and runs once, also when two Patinas start at once; every file keeps its content and mode; a link is renamed as a link and only inside your home folder; nothing happens without an absolute `HOME`. The session service goes through the same step. `patina --check-config` says when the first start is still to come.
- Layout tree: windows hold tab pages, a page holds a tree of splits with draggable dividers, and two docks (left and right) hold stacked views. Sessions and saved layouts are stored as such trees, and panes of any kind mix in them.
- Command registry: every action has an id (`pane.split.right`, `ai.ask`, `plugin.alarm-list.refresh`) with a title, a context (`when`, for example only in ssh panes) and rights. Menus, the palette, the context menu, shortcuts, plugins and Lua call the same commands; shortcuts are data with contexts, and conflicts are shown. The handbook lists every command.
- Rights engine: one engine for plugins, Lua, the AI, script access to secrets, relay roles and the system policy, with levels, questions, grants with a scope, a decision log and a Rights page in the settings; the stricter rule wins.
- Settings from a schema: the pages, the search, the checks, the defaults and "Reset" per option or group come from one table; modules and plugins add their own settings there. Plain values are in `settings.toml`.
- Design tokens: colours (with yellow, orange and purple), spacing, radii and type sizes for dark and light, used by the chrome and by plugins (by name only, never RGB).
- Fluent texts (`.ftl`) per module in English and German; plugins bring their own.
- Host inventory: one list of hosts from `~/.ssh/config` (with `Include`, from your home folder and `/etc/ssh` only), typed-in hosts, history, Teleport and the hosts of modules, with tags and groups; the Hosts page shows it with source, import problems and a rescan. Quick connect, the cockpit, live hosts (the tag `live`), connection checks and broadcast filters read it (`tag:` and `group:` patterns); a host list is a group.
- Modules: Settings → Modules lists every built-in module and plugin with what it adds and a switch. A module that is off disappears from menus, palette, bars, shortcuts and settings, and its background work stops; its data stays. `modules.toml` keeps the choice.
- Customise mode (palette "Customise the window"): the items of the head bar, pane header, pane footer and status bar as data in `bars.toml`, moved by drag and drop or by keyboard, with a list of the available items, the Modules page beside it and a reset. Sidebar views have a place (left or right dock, pane or tab) and docks have a width you drag; views at one edge are tabs. Plugin items can stand in these bars too, and the clock can move to the head bar.
- Plugin API 7 (SDK 1.0): the interface is WIT; a plugin is a WebAssembly component or a few Lua files (Lua 5.4 in the same sandbox, with limits that `pcall` cannot catch). Dock points: sidebar views, pane types (also with an embedded terminal under the plugin's view), headers and footers of terminal panes, marks and hover cards in the terminal text (by a pattern or decided in code, with cards that are built when the pointer rests), context menu entries, commands and shortcuts, items in the top and status bar, settings pages, data channels and events. Each has a right of its own.
- Plugin events: pane, host, block, directory, title, focus and prompt events, the volume of output (the byte count only), and setting and module changes, each behind its own right; plugin channels feed the rules' channel trigger.
- Plugin packages carry a hybrid signature (Ed25519 and ML-DSA-87); `patina --plugin-tool` has `keygen`, `fingerprint`, `pack`, `sign`, `index` and `verify`, all offline.
- Plugin repositories (Settings → Plugins → Repositories): add one by its address and key fingerprint, then Fetch, Install and Update on your click; a list signed by another key or older than the last one accepted is refused. A repository or key you mark as trusted installs and updates without the review (never for a new risky right, a new server, a changed key or a file); a daily look at the list is a switch per repository.
- Example plugins: `alarm-list` in Rust (a sidebar view and a pane type with a terminal), `status-counter` in JavaScript and `ip-marks` in Lua, and the smallest plugin `hello`. The plugin book is rewritten: quick start, `plugin.toml`, rights, one page per dock point, the UI tree, host functions, limits, Lua, texts, packages, repositories and the tool.
- File preview (palette, context menu on a selected path, button in the file browser): Markdown, JSON, YAML, CSV, text and logs, and PNG, with hard size limits; local files and ssh hosts over SFTP, read only, masked in presentation mode.
- Shell widgets of the window: split panes, tab strip, docks, pane frames and drop zones as one set, drawn with the tokens.
- Two security reviews of 3.0 (`docs/security-review-3.md`): attack tests for every finding stay in the test suite as regression tests.
- Fuzz targets for the new parsers (`when_expr`, `layout_json`, `fluent_text`, `settings_file`, `ssh_config`, `inventory_json`, `rights_toml`, `modules_toml`, `mark_pattern`, `bar_layout`, `plugin_counter`, `lua_script_load`, `plugin7_manifest`, `plugin7_archive`, `preview_markdown` and `preview_structured`) with seeds.

### Changed

- The settings, snippets, layouts, rules and every other file of 2.x are not read; see "Upgrading to 3.0". Sessions and saved layouts store a layout page per tab (`"version": 2`).
- The system policy has the 3.0 shape: its keys name rights and plugin keys are fingerprints; `patina --check-policy` reads it. `docs/policy.md` and `packaging/policy.example.toml` follow.
- Plugin requests, rule event data, channels and fetched answers are redacted of secrets where every request is built.
- Every plugin runs on a worker thread of its own with a bounded queue (at most 256), so a slow plugin delays no other. A component is compiled on a helper thread with a limit of 60 seconds, on all cores, and the offline check and the install review use the same limit; the size limit of a component is 16 MiB.
- Idle memory: the built-in Fluent files are parsed when first asked for and the HTTP client of plugins is made with its first request.
- The CI job "Upgrade from <old>" installs the last 2.x release (2.4.0) from the package repositories, puts its folders in place, installs the new package over it and checks that `patina --first-start` renames them without changing a file. The fast checks run on self-hosted runners on the build VM (locked-down containers, never for pull requests), the performance job compares with the previous release, and every script of the repository goes through shellcheck.
- Quick connect, command-line detection and `ssh://host:port` links honour the port (`ssh -p`, 1–65535, also `[::1]:2222`).

### Fixed

- A tab with a split after a stack of views (or the reverse) crashed with "Downcast on stateless state" when you switched tabs.
- A first start never renames the old folders while an earlier Patina still runs on them (it hands its request on and ends), the renames are all or nothing, folders set to one path are renamed once, a start cut off halfway no longer sets aside the fresh folders of 3.0 at the next start, and `patina --first-start` and `--check-config` speak the language of the system.
- A shortcut given to a second command goes to the newer choice instead of making both ambiguous; shortcuts of switched-off modules no longer show as conflicts; the keys page changes and resets the shortcuts of every command; the shortcut of a plugin command honours `applies` and its fixed arguments, and the palette lists plugin commands only where they apply.
- Settings search hits follow module switches; text typed into a plugin setting is no longer lost; `settings.toml` is backed up to `settings.toml.bak` before it is rewritten.
- The settings that guard features which run without their module (log highlighting, time hover, IOC files, CSV formula guard, live-host patterns) stay on the page when the module is off; the block start times follow the blocks module; the Secrets page goes away with the secrets module.
- The relay emergency stop and the remote panel stay open to you under a policy against relays; the palette leaves out what the system policy closes; "Share pane" follows the sharing right, not the ssh right.
- The block commands, "Broadcast to group" and the SOC IOC block command work from the palette and by shortcut; the status bar shows "Secrets open" while the vault is unlocked; a host with its own ssh port counts as ssh for tmux and connection sharing, and the history, the connection check and the tunnel list keep the port.
- Saving a host list or tagging a host in the cockpit no longer creates a second host for a host whose address differs from its name; connection types and notes are found without regard to case, and IPv6 hosts keep theirs; the tag `live` is honoured for every name of an address, and saving a host list unchanged keeps every host of a shared address in its group.
- Keys in a dock panel (Ctrl+Backspace, Ctrl+arrows) no longer reach the shell behind it; "focus follows the mouse" and Alt+arrow no longer leave the keyboard in a dock; with one pane or one tab, Alt+arrows and Ctrl+PageUp/PageDown reach the program.
- Preview: a pane that stood as a placeholder while its module was off shows its file again; rotated logs (`syslog.1`) open as logs; `~/` paths work over SFTP and in `preview.open`; Markdown emphasis around a nested pair renders correctly.
- Several plugins together can no longer overfill a bar and block customise mode; the trees of closed plugin panes are released; `patina --plugin-tool --help` works.
- The RPM no longer leaves its documentation folders behind when removed.
- A mark pattern a plugin registers that the matcher cannot compile (large Unicode classes such as `\w{64}`) is refused at registration instead of silently never marking; a shortcut condition `k == false` against `k == ""` no longer hides a real conflict; removing one of two hosts with the same name keeps the labels of the other.
- A slow plugin no longer delays the events, timers and answers of other plugins (each plugin has its worker); at most 1024 requests of one plugin wait for the window, and late answers of a plugin that was switched off no longer mark it failed, stop its restart or keep its view from appearing again. The stress scenario `plugin_load` (24 calm Lua plugins and hostile ones, loaded, driven and switched off under load) runs in the CI stress job.

### Removed

- The plugin system of 2.x (API 1 to 6): no 2.x plugin, rule suggestion from plugins, plugin host source, plugin channel feed, IOC lookup by plugins (`ioc.enrich`), official repository or minisign plugin key is read or run; the plugins area of Export & Import is gone. Install the 3.0 build of a plugin.
- Four rights that nothing asked for (`clipboard.read`, `inventory.read`, `secrets.write`, `secrets.export`).
- Everything that read the files of 2.x: the upgrade fixtures and their tests, the fixtures of the formats before 3.0, the file layers of the old host list and host info files, and the central translation tables of the moved modules.

### Security

- Every dock point of a plugin is a right of its own; the rights engine decides for plugins, Lua, the AI, secret access and relay roles with the same levels, and the policy only closes: a ceiling, a lock, an allow list or `never`. Events and every other thing delivered without a call stop at once when the policy or the user says so.
- The plugin sandbox runs WebAssembly components and Lua with the same limits (memory shared by all memories of a call, time, calls, sizes); a component is checked for its imports without running it; a plugin that holds the worker for half the time is stopped.
- Plugin packages: a hybrid post-quantum signature, a hash list, an install folder kept apart from the consent, and an unsigned plugin or a changed key needs your explicit yes. A repository list is pinned to the key you typed in and cannot go back to an older one.
- Text a plugin sends into a pane always goes to you whole, with the plugin named, before it is typed. In presentation mode the names in events and the text of marks are masked, and no card is built.
- A `never` entry for a name also forbids the name with a port, and an answer of one use belongs only to the resource that was asked. The stored grants of a plugin whose folder was deleted outside Patina are dropped.
- A Markdown image in the preview never has a `..` part and never comes from outside the document's folder; a document on a remote host shows no images.
- The ssh_config reader never leaves your home folder and `/etc/ssh` for `Include`, follows no link out, and bounds loops and depth.
- Hostile files of every new format have hard limits and fuzz targets: layout trees, Fluent catalogues (malformed escapes that crashed the library are refused), settings, the inventory, rights, modules, bars, marks and previews.
- The folders of 2.x are only renamed, never read or copied, so keys and the vault are not touched; a link is never followed and a folder of another user is left alone.
- An earlier Patina can no longer write its files into the new folders of 3.0 after the upgrade.
- Calls of a plugin that only tell the UI (toasts, clipboard copies, events, refreshes, settings) are rate-limited; plugin titles and hover cards always name the plugin; an unsigned or re-keyed plugin package no longer keeps the old consent, and a new plugin does not inherit the store, values or saved token of an earlier plugin with the same id; at most two plugin components compile at the same time.
- The level for scripts of the secrets module can no longer be loosened while the vault is locked, whichever settings page changes it.
- Presentation mode can be switched off by you only, never by a plugin, script or the AI; "run again" on a block needs the right to send to a pane.
- A `never` line for a listen address also catches `::ffff:0.0.0.0`, and a trailing root dot (`evil.example.`) no longer gets around a `never` line for hosts, relays and servers.
- A release is signed only for a tag commit that is on main. Tag runs and pull requests never run on the self-hosted CI runners; their hooks leave nothing of a job behind, and a job folder that cannot be emptied stops the next job.

### Known limitations

- Settings, snippets and rules of 2.x are not carried over; take an export with 2.x before you upgrade, or copy values from the renamed folder.
- The terminal canvas has no input method support (CJK input, Ctrl+Shift+U); dragging a selection past the pane edge does not scroll the history.
- Plugins are switched on and off on the Plugins page, not on the Modules page.

## [2.6.0] - 2026-12-30

Included in 3.0.0, never released alone: this section stays as the history of its changes.

### Highlights

- SOC tools: decode a selection step by step (Base64, hex, gzip, JWT and more), pull IOCs out of a pane, see all panes on one timeline, and run read-only triage sets on approval.
- IOC marks: indicators in the visible output get a dotted line; a right click copies them, also defanged. Triage sets run only known read-only commands.

### Added

- Decoder card ("Decode selection" in the context menu and palette): Base64 (standard and URL-safe), hex, URL encoding, gzip/zlib/deflate, JWT (the signature is never verified, and the card says so), quoted-printable, HTML entities, ROT13, Unicode escapes and Unix timestamps; chainable, with an "Auto" suggestion, a hex dump for binary data and size limits against zip bombs.
- IOC card ("Find IOCs" for the selection or scrollback, "Find IOCs in output" for a command block): IPv4/IPv6 addresses, domains, URLs, e-mail addresses and MD5/SHA-1/SHA-256/SHA-512 hashes, defanged input read too; filter by kind, defang, copy or save as a list, CSV or JSON.
- Plugin API 6: the right `ioc.enrich` and the `enrich` call let a plugin give a verdict, a short text and a link for the IOCs the user ticks, only on the user's click. SDK 0.9.
- IOC marks (Settings → Terminal → Log highlighting, `mark_iocs`, off by default): a dotted line under the IP addresses, domains, URLs, e-mail addresses and hashes of the visible output; a right click copies the value, also defanged. It never changes text colours, so it goes with log highlighting.
- Timeline of all panes (palette): command blocks and running evidence logs of every pane by time, local time and UTC, filters by pane, host, kind and text, Enter jumps to the block, "Add to case" for ticked rows (rows already in the case file are marked), export as Markdown, CSV or JSON with the evidence log's redaction.
- Triage sets (palette "Run a triage set…"): read-only command sets ("Linux first response", "Linux network view", "Linux persistence check", own sets in `triage/*.toml`), shown in full on an approval card, run one after the other in the chosen pane with timeout and Stop; the output goes into the evidence log and the open case file. A set needs a prompt marked by shell integration, and it does not start while text is typed at the prompt.
- Fuzz targets `decoder` (every decoder, chains, round trips through every encoding) and `ioc_search` (IOC search, defang/refang, exports, row marks).
- `ssh://host:port` links, quick connect and ssh command lines honour the port (`ssh -p`, validated 1–65535, also `[::1]:2222`); a bad port is refused.

### Changed

- Triage sets: the read-only check is an allow rule. Only known read-only programs (named bare or from the system folders) pass, with options that only read. Files under `/dev`, `/proc/kmsg`, `trace_pipe` and PCI configuration space are not read. No DNS lookups, pagers or endless follow modes; `systemctl`, `journalctl`, `loginctl`, `resolvectl` and `dpkg` need `--no-pager`, and `netstat`, `lsof` and `iptables -L` need `-n`. Sets with other commands are refused when loaded.

### Fixed

- IOC search: a defanged domain or e-mail address that starts with a scheme word (`fxp[.]example[.]com`) now reads back as itself, not as `ftp.example.com`.
- Decoder: the HTML decoder no longer takes quadratic time on a text of `&`; a JWT's `alg` is shown as plain text (cut and cleaned); time claims beyond year 9999 are not shown as dates.
- Tests no longer fail on a loaded machine: they wait for a state instead of a fixed time (plugin examples, password filler, extras, rules, sessions, relay revoke, timing checks count CPU time).
- The password filler no longer keeps the entries of a locked vault or password manager on screen: a lock withdraws the offer, an unlock brings it back.

### Security

- Plugin answers to `enrich` are checked strictly (only the values that were sent, known verdicts, plain text, `https` links that pass the link checks, opened only on click). A link whose host has non-ASCII letters or `%` escapes asks first and shows the `xn--` form. In presentation mode IOC values are masked before they are defanged, also in copies of marked IOCs.
- Triage sets no longer run a program of someone's choosing under a known name (`/tmp/x/cat`, `./ps`), and the gaps of the former denylist are closed (regression tests). A `grep` pattern may not hold `*`, `?` or `[`, `lsof` takes no `@host`, and `/net` is also refused behind `.` and `..` segments.
- Values Patina reads from the system keyring, KeePass files and Bitwarden are masked like the vault's own: in presentation mode, the evidence log, exports, copies, the clipboard history and AI requests; matching ignores case, and a value cut by a long evidence-log line is hidden in both pieces. Plugins get no secret in screen text, rule event data, channels or fetched answers; the IOC card sends no secret value to a lookup plugin.
- A vault file whose header asks for more than 1 GiB, 6 passes or 8 lanes of Argon2 is refused before any key work, with its own message (the ceiling was 4 GiB, 16 passes, 16 lanes).
- The Bitwarden CLI runs with a cleaned environment (an allow list; `BW_SESSION` only from the provider), so no token or agent socket of the parent leaks into it.

## [2.5.0] - 2026-12-30

### Highlights

- Connection checks: opt-in health badges in the pane header for Linux servers and Junos, Cisco IOS/NX-OS, Aruba, Comware, VyOS and UniFi devices, read-only over the shared ssh connection and from editable profiles.

### Added

- Connection checks (Settings → Hosts & Broadcast): opt in hosts by pattern or host lists/groups. Each pane gets a badge in the header and a card with each item (OK, warning, bad, unknown), "Run now" and an interval of 1 to 60 minutes. Each Linux check can be switched off for every Linux profile.
- Check profiles: Patina recognises Linux hosts (Debian/Ubuntu, RHEL/Fedora, others), Juniper Junos, Cisco IOS/IOS XE and NX-OS, Aruba AOS-CX and AOS-S, HPE Comware, VyOS and UniFi by their software version. It reads failed units, load, file systems, last reboot and pending updates (package cache only), or interfaces, error counters, uptime and version.
- Your own check profiles as small TOML files in `check-profiles/` next to the config file: add a device or replace a built-in profile. Only read-only commands from an allow list are accepted.
- For a device or version no profile supports, the card shows the reason and a prepared GitHub issue "Support for <vendor> <version>" to review. Only "Open issue in browser" opens it, without host name, address, serial number, user or output.
- Attack tests for the command rule, the floor, the ssh calls, the socket lookup, profile files, the issue text and hostile device output.

### Security

- Checks run only over Patina's shared ssh connection. The socket is named by `ssh -G` and used literally, `ssh -O check` comes first, and each command is a `ControlMaster=no` session with every login method off. A session that cannot use the master reaches neither the host nor a jump host and counts as no answer.
- Every command passes two independent read-only rules (no shell syntax, only reading commands and arguments) and the live host protection right before it runs. Probes run one at a time, so a Linux host never gets `show`/`display`. A check without an answer shows as unknown, never as OK.
- There are time and output limits per command and per run. Device output is stripped of control characters and shown masked in presentation mode.
- Connection checks: an output that stops at a pager prompt (`--More--`, `---- More ----`, `(END)`, "Press any key") counts as no answer instead of being read as the whole output; a first page can no longer show "all fine".
- Connection checks: the words after `ip … show`, the file system types of `df` and interface names must be plain names (no `=cmd`, `+x`, `..`), so no word reaches the remote login shell that it could treat specially.
- Connection checks: the suggested issue no longer takes a version made of a dashed address (`ip-192-0-2-44`) or of host data glued to letters.

## [2.4.0] - 2026-12-30

### Highlights

- Patina Secrets: an encrypted vault of your own for passwords and tokens – Argon2id and XChaCha20-Poly1305, optionally a YubiKey as second factor; it locks itself when idle or when the screen locks.
- Patina Secrets in the settings: make, unlock and lock your vault, keep passwords and tokens with where they are used; the password filler offers them at matching prompts and presentation mode masks their values everywhere.
- Secrets for scripts: `patina secret get NAME` and `patina run --env VAR=secret:NAME -- cmd` ask the running Patina, which answers after your approval (a card, optionally a YubiKey touch); every access is logged, never a value.
- Your password managers in Patina, read only: KeePassXC and the system keyring, .kdbx files and Bitwarden/Vaultwarden – lists without values, unlocked only on your click, locked again with the vault, usable by scripts and the filler.

### Added

- Secrets vault: one encrypted file in the data folder (Argon2id 512 MiB/3 passes, HKDF-SHA-512, XChaCha20-Poly1305 with a fresh nonce per write and the header authenticated), with names, values, user names, notes, approval levels and "where used" per secret.
- A FIDO2 security key (YubiKey) as optional second factor of the vault through the libfido2 tools (`sudo apt install fido2-tools`); every answer is verified against the credential's public key.
- `[secrets] lock_after_minutes` (default 10): the vault locks after this long without use and whenever the screen locks; locking wipes the key and all values from memory.
- Settings → Security & privacy → Secrets: create the vault (password twice with a strength hint, optional YubiKey, a clear warning that a lost password cannot be recovered), unlock and lock it, list and search secrets, add, edit and delete them, change the password or the security key.
- Values stay hidden: "Show" reveals one for 5 seconds (never in presentation mode), "Copy" copies it once and never into the clipboard history.
- "Secret details…" in the command palette: a small card with a secret's name, user and where it is used, its value hidden with a short reveal and copy.
- The password filler offers entries of the unlocked vault first, matched by the host and user of their "where used" places under the same rules as keyring entries.
- `patina secret get NAME` prints a secret to a pipe or file; `patina run --env VAR=secret:NAME … -- PROGRAM` starts a program directly (no shell) with secrets in its environment and starts nothing unless every value came. Documented exit codes.
- Approval levels for scripts: `[secrets] script_access` (default `confirm`) together with each secret's own level, the stricter wins: free while unlocked, confirm on a card in Patina, confirm plus a security key touch, or blocked. A locked vault asks for its password on the card first.
- Access log `secrets-access.log` in the state folder: time, decision, level, names and the requesting program of every script request, without values.
- Password managers as read-only sources on the Secrets page: the system keyring (Secret Service, incl. KeePassXC), KeePass database files (KDBX 4.x, password and/or key file, read by Patina itself; paths kept in `[secrets] kdbx_files`, never the password) and Bitwarden/Vaultwarden through the installed `bw`. Lists show names, users and URLs, never values; each source unlocks only on your click.
- Scripts can ask for password manager entries by name (`keyring:<label>`, `kdbx:<file>/<group>/<title>`, `bw:<name>`), always with at least the approval card; the password filler offers entries of unlocked KeePass files and Bitwarden, labelled with their source.
- The Secrets page sets the level for every script access and shows the recent accesses, with "Clear log".

### Security

- Keys and decrypted values live in locked, non-dumpable memory pages that are wiped after use; a changed vault file gives the same error as a wrong password.
- While the vault is unlocked its values (4 characters or more) are masked by presentation mode and replaced by `[SECRET]` in the evidence log, exports, copies and AI requests (also with AI redaction off); the matcher lives in locked memory and is wiped when the vault locks.
- Passwords and values typed into the Secrets page are wiped once used, on a wrong password and when the dialog closes.
- The secrets socket lives only in the private runtime folder, serves only your own user (checked by the kernel), takes one small, size- and time-limited request per connection and at most 8 at once; the card's "Allow once" is armed only a second after it appears and after Patina's window gets the focus, and Tab to it disarms it again for a moment.
- KeePass files are treated as untrusted: size and KDF limits before any allocation or work, the header and every block authenticated before anything is decrypted, no DTD entities; a FIFO or device as database or key file is refused at once. The Bitwarden master password and session key never appear on a command line or on disk.
- Password managers are open only while the vault is: when it locks, every KeePass file forgets its key and a Bitwarden session Patina opened is ended; a screen lock wins over an unlock that is still running. While the vault is locked the script level can only be made stricter.
- Two Patinas writing the vault at the same moment can no longer lose a change: the vault's writers take turns through a lock file.
- Approving a password-manager entry by name re-checks the source: an entry renamed or replaced since the page listed it is not read, and a value read while the vault locks is not delivered. Script requests honour a screen lock the 5-second check has not seen yet; the filler drops a value that arrives after a lock and does not offer look-alike `ssh://` addresses; the access log keeps every name of a request. Values from password managers are not masked by presentation mode (documented).

### Fixed

- zbus 6.10 (RUSTSEC-2026-0740): a message on the D-Bus can no longer make Patina use up memory or end its connection to the bus.
- The fuzz crate builds again with Patina Secrets; new fuzz target `vault`.

## [2.3.1] - 2026-12-29

### Highlights

- Plugin API 5: plugins lay out their sidebars freely with rows, columns, grids, texts in several styles, badges, chips, tiles, buttons, inputs and long keyed lists, and send only what changed.
- Plugin sidebars get as wide as you drag them, remembered per plugin, and open as a pane or a tab of their own; every place shows the same content.
- Plugin settings pages in two columns with a head that shows the plugin's state, colour dots on options, multi-select settings and a footer line.
- The example plugin alarm-list is an alarm sidebar on API 5 (invented data), built with the new SDK 0.8.

### Added

- Plugin API 5 (Patina 2.3.1): a sidebar answer may carry a `layout` tree instead of the element list: rows (also wrapping), columns, grids, scroll areas, sections that fold, texts of spans (bold, dim, mono, small, large, colour; wrapped, cut or at most N lines), badges, chips with ✕, tiles, icons, buttons with icons, ages that Patina counts up (`since`), text inputs with a pause, selects, multi-selects (also with three states), segments with colour dots, keyed lists of many thousand items of which only those in view are built, and the tables and forms of API 4. Sizes fill, share, follow the content or are fixed, with minimum and maximum. An `update` replaces nodes by id and adds, changes, removes and reorders list items. Open sections and items, typed text and scroll positions stay Patina's. Events: `click`, `remove`, `change`, `toggle`. See the plugin book, "Layout" and "From API 4 to API 5".
- Plugin sidebars can be made wider or narrower by dragging their left edge; Patina keeps the width per plugin and sidebar (`sidebar-widths.json` in the state folder), and a double click on the edge brings back the plugin's preferred width. A plugin of API 5 may set `min_width` and `preferred_width` per `[[panel]]`.
- Plugin sidebars open as a pane or a tab of their own: "Open “…” as pane" / "… as tab" in the command palette and two buttons in the sidebar's title. The same sidebar may be open in several places at once: all show the same content, each keeps its own scroll position, selection and typed text. The session keeps these panes and tabs; Esc in such a pane goes back to the terminal, and only what you do in it (a click, typing, a choice) takes the keyboard from the terminal.
- Plugin settings page: the section cards stand in two columns on wide windows; the head shows the plugin's icon, version and author, its state, its network hosts and the rights that show something, with "Open sidebar" and "Switch off/on"; changed values are marked and "Reset all" sits in the footer.
- Plugin API 5, further: choice settings with colour dots, `multi` settings (several options as chips), a footer line on the settings page (`settings_footer`), up to 8 counters in a header element, a `color` of their own for pane badges, status bar entries and hover cards, up to four buttons in a hover card (they call the plugin with `card_action`), `open_panel` from command, menu, shortcut and card answers, and `refresh_panel` so a timer can have an open sidebar read again.
- Plugin SDK 0.8: the module `layout` builds layouts and updates (`Response::layout`, `Response::update`), `PanelEvent` knows `Remove`, `Change`, `Toggle`, `Refresh` and the list item of a `Click`, and builders for everything else of API 5.
- The example plugin alarm-list is an alarm sidebar on API 5 with invented data: tiles per severity, a search field and a filter set, filter chips, a list of alarms that unfold their fields and buttons, updated with only what changed.

### Changed

- Plugin tables: narrow columns (numbers, short badges) take less room, an unfolded row shows each label above its value and wraps long values, and row actions wrap when they do not fit.
- A hover card of a plugin shows right below or above its host name and never covers it. A card button takes a click only after the pointer has moved onto the drawn card.

### Fixed

- In a plugin sidebar with a table and other parts taller than the window, the content no longer covers the key hint at the bottom.

### Security

- A sidebar that a plugin's own answer opens (`open_panel` from a command, menu, shortcut, card or another sidebar) or that Patina opens by itself (a restored pane) may only draw: its answer cannot run a command, open a host, type into a pane, ask for a file, copy or open further sidebars. So a plugin cannot loop between a command and a sidebar without the user.
- Every layout tree and update is checked against limits before Patina keeps it (nodes, list items, nesting, spans, options, and a weight of texts, tables and forms that also holds after any number of updates), and an update costs about its own size on the GUI thread, never the size of the whole list.
- Everything a layout shows goes through presentation mode, a text of several spans as one, so a host name split across spans is masked too.

## [2.3.0] - 2026-12-29

### Highlights

- Relay management: a one-time admin code makes your device the relay's admin; roles, an approval queue, blocks, invitations from Patina, features per member and a signed, append-only log that every client checks.
- Sharing over your relay: end-to-end encrypted folders (for example Ops → SOD / NOC / SOC) with inherited rights per folder, a new key when someone loses access, conflict copies and a "Relay library" in the team library.
- Relay protocol 2: update Patina and patina-relay together. Relays and clients of 2.0–2.2 are refused with a clear message.
- Coding agents in panes (claude, codex, aider, gemini, opencode, goose, cursor-agent, qwen): a mark when one asks a question, a list in the palette, and the resume command after a restart on a click.
- Compare outputs: two command blocks or selections side by side, with the changes highlighted.
- The file browser follows the pane's folder (OSC 7), a tool check shows which programs Patina's features need, and ftp, file and mailto links are clickable too.

### Added

- Relay management (Settings → Remote access → Relays → Management): "Activate management…" with the relay's one-time admin code; admins and approvers see the approval queue, the devices (role, block, unblock, remove, features: remote access, session sharing, sharing), invitations (made in Patina, the line shown once), settings and the verified log; members see the queue too when an admin allows approval by every member. Admins made with the relay's admin code carry a badge. Presentation mode hides device, folder and item names in all of it. See the handbook page "Relay management".
- Sharing over the relay (Settings → Team library → Relay library): folders and subfolders with sealed names, rights per folder and member that apply to subfolders and can be overridden there, sharing snippets and runbooks into a folder, taking items into your own, deleting, a sync status per folder and conflict copies "<name> (conflict date time)". A new device in a folder is shown to everyone with its fingerprint and gets keys only after a member who paired with it clicks "Confirm device"; pair first (see "Sharing over the relay", first steps). The local cache keeps only what the relay sent, still encrypted. See "Sharing over the relay".
- patina-relay: `patina-relay admin-code` issues a one-time admin code (25 characters, only its hash is stored, valid for 24 hours, `[admin] code_valid_secs`); `init` prints one only on a terminal, so it never lands in the journal; `team status`, `team log [--verify]` and `team pending` show the team read-only.
- patina-relay: `backup FILE` and `restore FILE [--force]` for the store, the team log and the encrypted objects (not the identity key); restore checks the whole file and the signed log before it changes anything, refuses while the relay runs, swaps the state in so that a crash cannot leave it half restored, and never brings back an admin code. A backup holds the state lock only for a short snapshot.
- patina-relay: `[storage]` limits: `max_object_bytes` (8192–102400, counted with the object's signed envelope wherever the relay stores, serves, backs up or restores it), `max_total_bytes`, `max_objects_per_folder`, `member_log_bytes_per_day`, `admin_log_reserve_bytes`. A damaged object file is left out with a log line instead of keeping the relay from starting; the approval queue drops approved, removed, revoked and stale entries.
- Coding agents in panes: Patina recognises claude, codex, aider, gemini, opencode, goose, cursor-agent and qwen in a local pane. A question or approval prompt at the bottom of its screen marks the tab and, when the pane is out of sight, shows a notice; silence counts only after `[notifications] agent_quiet_secs` (default 60 s, 0 = never). The palette lists running agents, and after a restart a bar offers to resume the agent (`claude --continue`, …), typed only on a click, on an empty command line in the agent's folder. Setting Terminal → Notifications → "Watch coding agents".
- Compare outputs: "Mark for comparison" on a command block or selection, then "Compare with marked output" elsewhere shows both side by side with changed, added and removed lines; ignore whitespace or host names, numbers and dates, show only the differences, copy as unified diff. Presentation mode masks private keys in the card and in the copy.
- The file browser follows the focused pane's folder: the folder a shell reports with OSC 7, or for a local shell the one the system knows. A host's folder is followed only while the browser is already connected to that pane's host. Setting `[terminal] files_follow` (on by default).
- Tool check (Settings → Advanced → System, or the palette): which programs Patina's features use are found, what needs them, and the install command for your distribution to copy. It only looks in PATH.
- Host picker: a host with documentation links in its host info shows a pill in its row; a click opens the link or lists several.
- Links: `ftp://`, `file://` and `mailto:` addresses in the output are clickable too; "Open link" and "Copy link" in the context menu; setting "Open links with" (`terminal.link_modifier`): Ctrl+click (default), Ctrl+Shift+click or off.

### Changed

- An active relay team gates its relay. Unapproved devices wait in the queue, and blocked or removed devices are refused. Forwarding needs the feature remote access or session sharing.
- Patina reads OSC 7 (`file://host/path`), strictly checked and used only by the file browser. A folder counts as local only when the shell itself reported it and it is the shell's real folder, never one reported from an ssh session.

### Fixed

- Conformance tests: mode cases wait for the mode instead of reading it once after the marker.

### Security

- The team log is a hash chain signed by the acting member and by the relay (Ed25519 + ML-DSA-87). The relay checks it on start and every client checks it completely, with the same rules; clients pin its start and newest entry, so a rolled back or forked log is refused.
- Folder keys reach members only through the hybrid KEM (ML-KEM-1024 + FrodoKEM-1344 + X25519); objects and folder names are sealed with XChaCha20-Poly1305 under per-folder keys. The relay never sees names, contents or keys. A member who loses read access triggers a new folder key before the next write; removed members keep what they already downloaded (see SECURITY.md).
- Relay sharing: a folder key goes only to a device the sender itself checked end to end (paired with the 8-digit comparison, trust level Own device or Trusted), never because of a role at the relay. There is no global "trusted" mark, and an admin made with the admin code governs management only. Whoever creates a folder makes its key; pairing two of your own devices gives no access to other people's folders.
- A shared folder's name is bound to its place in the folder's history, so an older name cannot be put back; only a member confirmed in the folder with a genuine key may rename it. A folder key handed to a member always goes to the member's current storage key.
- Only a member that counts in a folder (its creator, or a device confirmed there by a member who counts) can create a subfolder in it; the relay refuses others, so nobody can place a subfolder in someone else's folder and collect what others put into it.
- A key a device makes for itself (a new key epoch of its own) counts for nothing: neither an admin by code nor a device whose access was taken away gets keys that way, and nobody uses its key or accepts what it writes under it.
- Every client shows "New device with access" with the device's fingerprint. Keys go to a new device only after a member who checked it clicks "Confirm device", never automatically, also not after a revocation was undone. Keys from devices you did not check are not used, and objects they write show as unverified.
- Relay sharing: a member that loses access to a folder (rights taken away, blocked, removed) gets its keys again only after a new "Confirm device", whoever gives the access back, also when the relay holds log entries back (Patina checks every recipient again on the newest log before it hands over a key, and a click counts only for the log position the page showed); a new key never goes by who held the previous one. Unpairing or blocking a device, or the end of a time-limited pairing, takes it out at once, also for keys already in memory.
- The relay operator sees metadata (who is a member, who gave keys to whom, sizes and times), can refuse service and can bring in devices, or become admin with an admin code that everyone sees in the log. Without an end-to-end confirmation such devices get no keys and read no content.
- Shared folders: the entry that creates a folder or starts a new key epoch carries a key commitment; devices refuse a folder key that does not match it, and only a device that holds a key can hand it on.
- Co-managers of a subfolder cannot take each other's rights away (only admins can). Names of devices, invitations, folders and items refuse invisible Unicode format characters.
- The relay admin code expires (24 hours by default) and is used up only by a team log entry the relay actually wrote.
- A team member can no longer fill the team log and lock the team out: members who are not admins have a daily log budget and a lower rate, a device changes its storage key at most once a day, and the end of the log is kept for admins to block, remove or change roles.
- `file://` links ask first and open only from a local pane (a pane running ssh, mosh, telnet, `docker`/`kubectl exec`, tmux or the like counts as remote), never a program or launcher, never with a raw `?` or `#`, and the file is looked at only after you answer the question; other schemes ask first and show the whole target; `javascript:`, `data:` and `vbscript:` never open. `mailto:` allows plain addresses, subject and body only, and asks when the text shows another address or a non-ASCII domain (shown in punycode); an e-mail address in a link's text counts with its domain like any other host; other schemes that start like a command-line option are refused.

## [2.2.0] - 2026-12-29

### Highlights

- Plugin API 4: tiles, rows that unfold in place, richer forms, context menu entries, hover cards on host names, pane badges, shortcuts, copy and header bar entries, each a right of its own. Plugins of API 1–3 run unchanged.
- Settings → Plugins with tabs per plugin (Overview, Settings, Rights, Log) and better plugin sidebars.
- AI agent rights per session (read only up to autonomous for 15 minutes), its reach (this pane, chosen panes, all panes) and a progress line.

### Added

- Plugin API 4. Plugins can add entries to the pane context menu (for the pane, a selection or a host name), show hover cards on detected host names and put badges in the pane header. Each kind is a right of its own and shows in the review.
- Plugin commands can bring a shortcut. You can change it in Settings → Keyboard, and conflicts are shown.
- Plugin API 4 sidebars: tiles, clickable badges, coloured/soft/ghost/dimmed buttons, yellow/orange/purple, bold/dim/mono cells with a second line, rows that unfold in place with a detail grid and buttons; header counters with their own colour.
- Plugin forms of API 4: multiple choice, segments with colour dots, fields side by side, typing reaches the plugin after 300 ms; plugin settings with sections, units and up to 64 fields.
- Plugin actions open_settings, copy (new right `clipboard`), publish from sidebars and manual commands, open_host with target tab/pane/split and live; SDK 0.7.
- Plugins with the right `status.bar` can show up to two short entries in the header bar beside the meter, also while the meter is off; hide them per plugin in Settings → Performance meter (`[meter] hidden_plugins`).
- AI agent rights: read only, suggest, run after approval, allow list, and autonomous for 15 minutes after a warning, with a red mark on the panes; `[ai] agent_forbid` in the system policy forbids levels.
- AI agent reach: this pane, chosen panes or all panes of the window; a progress line (what it does, requests, about how many tokens); "AI assistance for this pane" in the pane context menu; AI answers show their Markdown (links as text); a "possible prompt injection" notice.
- The example plugin alarm-list uses plugin API 4: tiles, unfolding rows, header counters, a header bar entry, and a card and a context menu entry on host names.
- Plugin book: migration from API 3 to API 4; SDK 0.7 with `Header::counter`.
- `patina --check-config` also checks host-info.toml, serial.toml, ai-levels.toml, the stored data of every plugin and the team libraries, still without changing a file.

### Changed

- Settings → Plugins: Install from file and the repositories come first; the page of a plugin has the tabs Overview, Settings, Rights and Log; the action log scrolls in a view of its own.
- Errors under plugin settings fields no longer move the page; repo entries of API 4 need Patina 2.2.0.
- Upgrade tests with the files of Patina 2.1.0; the CI upgrade job also upgrades from the 2.1.0 packages.

### Fixed

- Plugin sidebars: a sidebar named like its plugin shows the name once; forms and nested tables take their content height instead of a fixed share; badges never wrap; table columns fit their content, the last text column takes the rest, and long texts end in "…"; buttons that follow each other stand side by side.
- Patina could abort (SIGABRT) on quit, or when plugins were switched off just before quitting: the plugin runtime no longer registers native unwind info that had to be removed again while the process exits.
- In presentation mode a host card masks the plugin's title too.
- Hiding a plugin's header bar entries could silently fail once many removed plugins had been hidden.
- After output or scrolling moved a host name away from a resting pointer, a right click no longer hands the old host to a plugin's menu entry, and its card disappears.
- Plugin sidebars: typing in one form is no longer lost when another form changes within the pause.
- Plugin sidebars: choosing a row below unfolded rows scrolls it into view; a row with nothing left to unfold no longer shifts the table; in tables whose rows unfold, the columns stay below their titles.
- Plugin page: a sidebar's `open_settings` keeps unsaved edits on that page; why a plugin does not run (load failure, stopped after errors, blocked by policy) shows above its tabs.
- Header: plugin elements with counters get the room they take, so the tabs are no longer squeezed.
- Plugin forms: segment dots have the same colours as those names in sidebars (purple is no longer blue).
- AI agent: opened from the palette or the chat, "This pane" is the focused pane, not the pane of an earlier context menu.
- AI agent: a run that stops at its limits ends autonomous mode.
- AI agent: a note when the reach would take more than 8 panes; the pane checkboxes work with the keyboard and show a focus ring.
- AI: login banners such as "You are now logged in" no longer count as a prompt injection.
- Patina could crash on quit when a background thread (a web request, an incoming device connection waiting for the security key) took its first random number at that moment: Patina now ends without the exit handlers of its C libraries, after saving everything.

### Security

- Plugin API 4 hands the selection only to selection entries and the host name only to host entries. Cards, badges and entries are plain text with length limits and are masked in presentation mode. Hover calls are cached and rate-limited and never block the UI.
- Plugin copy only after a click, through the clipboard history that keeps no secrets; open_host `live` can only add live protection, never remove it; plugins of API 1–3 parse exactly as before.
- AI: pane text, files and command output go to the model in a fence they cannot close, marked as untrusted data; after a possible prompt injection no agent command runs without the dialog; live hosts and broadcasts always need the dialog; the allow list never matches commands with shell operators; autonomous mode never outlasts 15 minutes, also across a suspend.
- Plugins with `hover.host` got host names under the pointer in an SSH tunnel's console; tunnel consoles hand nothing to plugins.
- A plugin's default shortcut must use Ctrl together with Shift or Alt. Alt+letter, F-keys and Ctrl+arrows stay with terminal programs unless you assign them in Settings → Keyboard.
- Plugins that combine `menu.selection` or `hover.host` with network, `pane.send` or `channel.publish` are marked powerful, like those with `screen.read`.
- A plugin sidebar may copy to the clipboard only after a click in it (a button, tile or badge, a row action, a submit), as the right's consent text says; copying in the answer to opening the sidebar or to typing is refused and logged.
- AI agent: the read-only check refuses tabs; a shell without bracketed paste completed at them and joined words (`find . -<tab>delete` ran as `find . -delete`).
- AI agent and rules: no command is typed at a continuation prompt (PS2 after an open quote).
- AI agent: a command with letters beyond ASCII goes only to a shell with bracketed paste (older readline in a C locale reads such bytes as editing keys).
- AI agent: the read-only check refuses `sort /O` and `/T` (Windows cmd.exe), zsh extended_glob patterns, and paths that may lead to a device (`/dev`, `../dev`, `dev/`, globs that could reach it), and any operand while the pane's shell is in /dev.
- AI agent: with `[rules] allow_automatic = false` the rights levels "Allow list" and "Autonomous" are not offered.
- AI agent: a command only takes its output from the end of its own block.
- AI: the prompt injection check sees instructions hidden with invisible characters or lookalike letters, and German ones.
- Rule runs, runbook steps, snippets and plugins sent into a shell without bracketed paste carry no tabs, and text with letters beyond ASCII is held back with a notice.

## [2.1.0] - 2026-12-28

### Highlights

- Settings reworked: eight sections with page tabs, search by option or config key, a Reset per changed option and a lock on values the system policy holds.
- Host info: notes with a level, simple Markdown and documentation links per host, host pattern or host list, shown when a host pane opens and in the cockpit.
- Time zones: clocks for UTC, local time and more zones, and timestamps in the output shown in UTC and local time on hover.
- Clipboard history of Patina's own copies, in memory only and without secrets.

### Added

- Settings: sidebar with eight sections and page tabs. Each changed option shows a mark and a Reset button. Values held by the system policy show a lock. The panel can be resized and moved and remembers its size and place.
- The settings search also finds config.toml keys.
- Host info: notes with a level (info/warning), simple Markdown and documentation links per host, host pattern or host list/group in `host-info.toml`. Shown as a closable card when a host pane opens and as the host card in the cockpit (with an Info/Warning badge), and shared through the team library (`host-info/`).
- "Open documentation" in the context menu and the command palette: opens the host's documentation link, or with several, lets you pick one.
- Time zones: the performance meter shows UTC and local time by default and takes clocks for more zones of the system time zone database ("More time zones", `tz:<zone>` items).
- Pointing at a timestamp in the output (ISO 8601/RFC 3339, syslog, web server logs, Unix time in s/ms) shows it in UTC and local time; a time without a zone is marked as assumed local; `[terminal] time_hover` switches it off.
- Clipboard history: Ctrl+Shift+Alt+V lists Patina's own recent copies (at most 50, 15 minutes by default; Settings → Terminal: Off/5/15/60) to copy one again; "Clear clipboard history".
- System policy key `[clipboard] history` (false turns the clipboard history off; strictest when the file cannot be used).

### Changed

- Presentation mode and the AI classification levels moved to Security & privacy › Privacy. One instance, log level and software rendering moved to Advanced › System. The AI levels and the semantic search show only once an AI provider is set up.
- CI: fast checks on every push to a work branch (`checks.yml`, the same as `scripts/ci-local.sh`), the full run for main, tags and pull requests to main, a nightly run with the soak test and longer fuzzing, and the release as its own workflow with a dry run.
- CI: tests with cargo-nextest in parallel in three parts; every test is ended after 60 seconds and every job has a time limit, so a hanging test can no longer hold a run for hours.
- CI: fuzzing in four shard jobs, one smoke image per package kind on pull requests (all images on tags and nightly), and a cache for the Rust builds.

### Security

- Settings: the Terminal page showed the evidence log's own redaction patterns empty until the Hosts page had been opened, and typing there replaced the stored patterns, so what they hid showed again in exported logs (since 2.0.0).
- Switching presentation mode on closes an open command palette, whose titles were cut before they were masked.
- "Reset" is never offered for a value the system policy holds, and the dialog refuses it as well.
- Host info texts and links are hidden in presentation mode. Links open only on a click, only http(s), never through a shell; a link whose label names another host, with user information or with an international (look-alike) host asks first, as in the terminal. A host-info.toml with entries Patina cannot read is never rewritten, and a team library keeps a copy (`host-info.toml.bak`) of your own comments.
- In presentation mode, timestamps inside masked text show no conversion, so hidden digits cannot be read back. The zone database is read only by checked names, with no network.
- The clipboard history is kept in memory only and wiped on drop. It never takes copies with a detected secret (or a line too long to search for one in time), one-time codes, or copies made in presentation mode, and plugins cannot read it.

## [2.0.0] - 2026-12-28

### Highlights

- Remote access and live sharing between your devices, end-to-end encrypted with a triple-hybrid post-quantum key exchange (ML-KEM-1024, FrodoKEM-1344, X25519), over your own relay (`patina-relay`) or directly on the LAN or WireGuard.
- Pair devices by QR code or typed code with digit comparison; rights per device, an emergency stop, the kept shells of a paired device in a tab, and optionally the touch of a security key before every connection.
- Persistent sessions, shared ssh connections and tmux: shells keep running when Patina closes, one login per host, the host's tmux windows as tabs.
- Analysis and comfort: runbooks, watch mode, log highlighting, tables, case files with a hash chain, workspaces, presentation mode, a file browser and a host cockpit.
- AI assistant (off by default) with classification levels and an agent that asks before every command.
- Networking: a VPN per pane, a password filler, drag and drop to SFTP, serial consoles, mosh and telnet.
- Plugin API 3 with sidebars, forms, timers and a store; a team library over git; documentation to BookStack and Confluence.
- One TLS stack with the hybrid post-quantum key exchange first. Settings, hosts, snippets, rules and plugins of 1.x are read unchanged, and `patina --check-config` checks them.

### Added

- Remote access: a paired device can require the touch of a security key (YubiKey or another FIDO key on USB) before every connection with it, in both directions ("Change" → "Security key"). A missing key, no touch within 30 seconds or another key refuses the connection with a clear notice.
- Policy: `[remote] require_security_key = true` lets only devices with a security key connect.
- `patina --check-config` reads your settings, lists, colour schemes and plugins as a start does and prints any problem (exit code 1); it changes none of your files.
- CI: the job "Upgrade from 1.x" installs the last 1.x release from the project's apt, dnf and pacman repositories on Ubuntu 24.04, Debian 12, Fedora, AlmaLinux 9 and Arch, puts the files of 1.0.1 in place and upgrades to the new package, which must read them without a problem and change none.

### Changed

- One TLS stack: the update check, plugin network access, plugin repositories, AI providers and documentation uploads use rustls with AWS-LC like the relay and offer X25519MLKEM768 first; classical TLS only for servers without a hybrid group. ring is no longer a TLS provider; it remains only inside boringtun (pane VPN), and `cargo deny` refuses it anywhere else.
- Relay connections are always post-quantum: Patina offers only hybrid groups (SECP384R1MLKEM1024, X25519MLKEM768) to relays and reverse proxies in every mode and refuses any without one. The "Outer layer post-quantum only" setting and the policy key `outer_pq_only` are gone; older settings and policy files still load and the key is ignored.
- patina-relay always requires a hybrid post-quantum key exchange; a relay.toml with `pq_only = false` no longer starts (remove the line). A reverse proxy in front of a relay must offer X25519MLKEM768.
- An installed plugin this version cannot read is named in a notice that says it stays off and what to do, not only on the plugins page.
- Error messages that end with a reason no longer get a second final period; "A new shell could not be started" and the ai-levels.toml read error name the reason after a colon. The context menu entry is now "Save output to a file", like "Save scrollback to a file".
- Handbook, README and SECURITY.md checked against the code: wrong or outdated statements fixed, repeated text replaced by links, a release checklist for every major version.
- Git info now needs Git 2.26 or newer; with older Git it shows nothing.
- AI assistant: tokens and passwords are redacted before anything is sent, by default. Other categories stay your choice, and redaction can still be switched off; an ai-levels.toml that already says `redact = false` keeps it off.
- A sharing connection turns red only for a renewed device key, not for a renewed key-exchange key.
- `policy.example.toml` shows `[remote]`, `[library]` and `[ai] agent`.
- An idle window no longer wakes up every 2 seconds for the Git info: it looks at the panes only after something happened (output, a key, a command's end, a tab switch).
- A tmux pane's terminal is at most 1000 columns × 1000 lines; larger panes are shown cut to that size.

### Fixed

- The plugin action log shows response sizes with a decimal comma in German.
- The last output of a program that ends (such as ssh's "Connection closed") no longer gets lost when the window is busy drawing at that moment.
- Closing a pane now also ends a program that ignores SIGHUP (SIGKILL after 5 s) instead of leaving it running.
- Starting a shell, ssh (SFTP, tmux), git or the session service no longer fails with "Text file busy" while the program is being replaced, for example during an update; Patina tries again for up to a second.
- Replacing a file on a host (drag & drop, file browser) never loses its old content: the new copy takes the name only when complete, with the old file's permission bits.
- In the file browser, a delete or rename confirmed after opening another folder hit the entry of the same name there; the question now goes away when the folder changes.
- Git info vanished when a changed file's name was not UTF-8 and `core.quotePath` was off.
- Downloading a file with a long name of wide characters failed.
- Serial consoles are no longer marked as perhaps broken (with a Reconnect that failed) when the network or a VPN goes away.
- A folder listing from an SFTP server that never ends it now stops after the usual limit instead of keeping the connection busy.
- Serial consoles and paired devices: a backup of content a rewrite would drop goes to a new `.bak`/`.bak.N` file and never overwrites an older backup.
- A pane VPN no longer uses a full CPU core while the peer's port is unreachable, and starting one can no longer leak descriptors.
- Remote access: programs in a kept shell of a paired device get the terminal's answers again (device attributes, cursor position, colours); fish no longer waits and warns at startup there.
- With a security key, a cancelled connection request could use up the touch meant for the next request.
- After "Renew device key", paired devices that had learned the new key could not connect to this device until Patina was restarted.
- Table view: JSON output with a very long key no longer exhausts memory (tree paths are shortened at the start).
- Log highlighting: an IOC list path that is a FIFO no longer freezes the window; changes to lists given as `~/…` are picked up when the settings are applied.
- Runbooks with many paragraphs open quickly; a stopped watch no longer wakes the app twice a second.
- Renaming the active workspace keeps it active; deleting it ends it, so a workspace that later gets its name is not activated unasked.
- A case-file check or opening that finishes after the case was closed or another was opened no longer reopens that case.
- Switching to a workspace names a host list that no longer exists.
- A long streamed AI answer is kept, cut off, instead of failing as "too large".
- AI provider keys and wiki/Confluence tokens could be lost when a new address and a new key or token were saved quickly one after the other. The AI settings page no longer shows a saved key as missing after an older keyring reading.
- A plugin sidebar said "The plugin is not running." also when the plugin runs but lost the right or the policy denies it; it now says which of these it is.
- Letters typed into a sidebar's table filter from the sidebar's keyboard were dropped once no row matched.
- Stopping or removing a plugin while the plugin runtime's job queue was full left its module and store in memory until the next restart.
- The rule dry run shows that a plugin's rule does not run while the policy forbids rules from plugins.
- Copying the crash report's path is masked in presentation mode, and so is the notice of a cancelled upload.

### Security

- Documentation upload: BookStack error messages now hide the token's secret half and an echoed Authorization header too, as the Confluence upload already did.
- AI agent: a command with a backslash inside single quotes, or with `!` anywhere, is no longer offered as read-only (fish reads `\'` and csh/tcsh read `!` differently and could run another command); `journalctl` counts as read-only only with `--no-pager` as an option of its own.
- AI agent: the classification level a pane had when an approved command ended counts; output taken on a host of a higher level is no longer sent after the pane leaves that host.
- AI assistant: changing a provider's URL also drops its classification level, as it already dropped its key.
- Rules and runbooks: a value from the output with `$(`, `${` or a backtick is refused (zsh evaluates numeric arguments as arithmetic and ran a substitution in an array subscript), and so is a placeholder among the arguments of eval, source, alias, watch and other commands that run their argument as code, after the `-c` of a shell, su or flock, in zsh's hook arrays, or after `command -p`, `time -p`, `noglob` or `nocorrect` before `trap`.
- Runbooks: a variable in the text of a here-document opened with `<<--EOF` is now refused, as for every other here-document.
- Watch mode: a watch confirmed for one live host stops when its pane moves to another live host.
- Plugin sidebars: hosts and other sidebars open only in answer to something the user did (opening the sidebar, a button, a row action, submitting a form), never to a selection, filter text or form change. An answer that arrives after the `panel` right was revoked does nothing.
- Plugins: after the user cancels a plugin's file dialog, the answer to it cannot open the dialog again.
- Git info no longer lets a repository's own configuration run commands: its filter drivers are switched off for `git status`, a bare repository checked in as plain files is refused, and partial clones never fetch, also on older Git.
- The file browser never opens a local device or FIFO for a preview or upload; a download stops at the size the host states plus 1 MiB, so a host cannot fill the disk.
- Uploading with "Replace" no longer writes through a link at that name on the host into the file it points to.
- The password filler also treats telnet started under another name (inetutils-telnet, telnet-ssl) as the far side, so its server can no longer pass a prompt off as one of this computer.
- Pane VPN: tmux and screen servers, the session bus and Patina's own sockets outside the pane are hidden in its namespace, so `tmux attach` or a program started through the session bus no longer runs outside the tunnel; the pane does not start when they, or the sockets of local name resolvers, cannot be hidden. A notice warns when your ssh configuration shares connections (ControlMaster).
- When a pane VPN starts, Patina accepts the tunnel device only from the pane's own helper process (checked with kernel-provided credentials); before, another program Patina started at the same moment, such as git, ssh or a plugin tool, could inherit the helper's socket and send a fake device.
- When the session service stops (asked to, at logout, or because the policy forbids kept shells), kept shells that ignore SIGHUP are killed after a second instead of surviving the service.
- tmux layouts with more than about 2 million cells are refused, and pane terminals are bounded, so a host can no longer make Patina allocate gigabytes of memory.
- Remote access renews this device's key for the key exchange weekly and deletes the one before it, once every paired device holds the current one, so a stolen key no longer reveals which devices started every recorded handshake.
- Security keys: a USB device that kept sending reports could hold the key check, and with it every connection to devices with a security key, past its 30-second limit.
- The session service applies a changed `[remote]` policy within seconds (it restarts its remote end); before, it kept the policy of its start. With `require_security_key`, removing a device's key also ends outgoing connections to it.
- Policy `share_flagged = false`: a pane with a VPN counts as flagged whatever the user's hint switch, and a shared pane that becomes flagged stops being shared.
- "Fetch fingerprint" no longer contacts relays the policy forbids or does not list.
- Presentation mode hides relay one-time codes and a shown pairing code at once, and masks the names of paired devices, the hosts of their kept shells, the hosts and users of the open case file, of workspaces and of listed evidence logs, and those of search results from case files and evidence logs.
- Redaction (presentation mode, evidence logs, AI requests): when the line that starts a private key could not be searched in time (a slow own pattern, or a stalled virtual machine), the key's following lines were left in clear; they are now hidden like a key's body.
- A case export in which something was redacted no longer contains the entry hashes and the head hash, from which redacted values with few candidates (addresses, known host names) could be recovered.
- Every copy Patina keeps of a pairing code, a relay invitation or a guest code is wiped from memory when dropped; only the copies the toolkit keeps to draw and edit them are not, and SECURITY.md says so.
- With the input history kept off the disk ("this session only" or the policy), the semantic search index leaves it out.

### Known limitations

- The post-quantum and signature crates of remote access are before 1.0 and not independently audited (libcrux 0.0.x, frodo-kem, slh-dsa); the CPace code of the pairing is Patina's own, checked against the draft's test vectors.
- The clocks of paired devices must stay within an hour of each other.
- HTTPS servers without a hybrid post-quantum group (still many plugin targets, AI providers and wikis) get classical TLS; updates and plugin repositories are signed.
- ring is still in the build, only inside boringtun (pane VPN) for one constant-time comparison; it is no TLS or crypto provider.
- Security key: ECDSA P-256 (U2F) only, no PIN, attestation and signature counter not checked; the touch proves presence at this device only, not a second factor of the other device.
- A relay sees which contact addresses belong to the same device and how many pairings it serves; contact addresses are unlinkable only across relays.
- A relay and the network see the sizes and timing of remote access and live sharing (frames are not padded); a relay can drop frames.
- The container and seccomp profile of patina-relay are tested only on x86_64.
- A device's key for the key exchange is renewed only once every paired device has connected since the last renewal, and only while a window runs remote access; until then, whoever later gets it can learn which devices started recorded handshakes with it, not what the sessions carried. A downgrade to a 2.0 beta drops paired devices.
- In a pane VPN, keyring helpers (`secret-tool`, git's libsecret helper), `notify-send` and `systemd-run --user` do not work (the session bus is hidden), and an ssh connection already shared outside the pane through `ControlMaster` still goes past the tunnel (Patina warns).
- A client can squat a free relay address whose key it knows; a pairing then fails visibly.
- Any program in a pane can write shell integration marks (OSC 133) and print the text an output rule waits for: keep the allow list of rules to harmless commands.
- Evidence logs are not tamper-evident (case files are), and redaction finds typical patterns only.
- The live host warning while typing directly into a pane and the input editor's password detection over ssh are best effort.

## [2.0.0-beta.2] - 2026-12-28

### Highlights

- Open the kept shells of a paired device in a tab, from the device list, the host picker or the command palette; closing the tab only detaches the shell.
- Pair directly on the LAN or WireGuard, without a relay.
- Relay addresses are taken over only with a proof from the device that holds them, and a new invitation replaces a connection still open at once.
- This is a beta version for testing: not signed with the release key and not in the package repositories.

### Added

- Remote access: open the kept shells of a paired device in a tab. "Shells" beside a device on the Remote access page, the device in the host picker or "Kept shells on “…”…" in the command palette lists them with name, host, size and last activity. "Open" or "New shell" shows one in a tab; closing the tab only detaches it, and it keeps running there. The other device's rights decide: existing sessions, new sessions, view, type.
- Remote access: pair directly on the LAN or WireGuard, without a relay. The device that shows the code listens on its approved direct addresses for a single connection while the pairing runs (at most 10 minutes; a silent connection ends after 30 s; 3 failures within 10 minutes stop new listeners). The other device enters the code and that address. Same pairing protocol and checks; nothing is discovered or broadcast; `direct_path = false` in the policy forbids it.
- Fuzz target `shell_messages`.

### Changed

- Relay: a held address is taken over only with a proof of its device's takeover guard (a key derived from the device's own address key at that relay). A shared access key or a known address key is no longer enough, so neither a paired device nor anyone who knows a typed pairing code can take over a contact address or a rendezvous. The old connection is closed at once. Addresses of older clients (no guard) are never taken over. Update relays together with Patina: older relays refuse the new registration.
- Team library: comparing and applying after a fetch no longer block the window. Only one library job runs at a time, and a late result never overwrites a newer state. A snippet, rule or host list you change while an apply runs keeps your change, and the library's version comes again with the next fetch.
- Direct path: connections that have not passed the handshake also get at most 8 slots per IPv6 /48 (next to 4 per IPv4 address or IPv6 /64). An address refused over that share counts towards the brake.

### Fixed

- Relays: adding a relay again with a new invitation keeps this device's address there, and a connection with the old access key that is still open is replaced at once instead of answering "address in use" until it times out.
- After a failover, the connection's path in the security status shows the relay that actually carried the latest authenticated frame. Frames that do not authenticate never change it, and the old relay's outer TLS layer is no longer claimed for the new path.
- Remote access: a paired device now learns when the kept shell it shows has ended.

### Security

- The list of a paired device's shells is parsed with limits (at most 256 shells; names and hosts at most 48 bytes, no control or invisible characters). A tab showing a paired device's shell cannot be shared onwards and does not come back as a local shell among the closed tabs.

## [2.0.0-beta.1] - 2026-12-28

### Highlights

- Remote access and live sharing, end-to-end encrypted with a triple-hybrid post-quantum key exchange (ML-KEM-1024, FrodoKEM-1344, X25519) over relays you run yourself.
- patina-relay: your own relay (container or systemd unit) with invitation links that pin it and post-quantum TLS; it forwards only ciphertext and stores no content.
- Pair devices by QR code or typed code with digit comparison; trust levels, rights, an immediate block and an emergency stop; guests only watch until you allow typing.
- From the 2.0 alphas: persistent sessions, shared ssh connections and tmux; runbooks, watch mode, case files, workspaces, presentation mode, a file browser and a host cockpit.
- From the 2.0 alphas: an AI assistant (off by default) with an agent that asks first, a VPN per pane, a password filler, serial consoles, mosh and telnet.
- From the 2.0 alphas: plugin API 3 with sidebars, forms, timers and a store; a team library over git; documentation to BookStack and Confluence.
- This is a beta version for testing: not signed with the release key and not in the package repositories.

### Added

- Remote access between your Patina devices over `patina-link`, an end-to-end protocol specified for review in the handbook ("Protocol of remote access"): a hybrid post-quantum handshake (the PQNoise pattern pqIK with the pair secret from pairing and a key confirmation), device keys Ed25519 + ML-DSA-87 certified by an SLH-DSA-SHA2-256s root key, ChaCha20-Poly1305 sessions with a replay window and post-quantum key updates by time and data volume. Handshake messages are about 107 KB and fit the 128 KiB frame limit.
- Pairing by QR code or typed code, confirmed with CPace and 8 digits compared on both screens. Trust levels Own, Trusted and Guest with rights and an end; trusted devices and guests need a confirmation on the target every time (Deny is the default, refused after a minute). A device list to change, block or remove devices; blocking also ends running connections, in both directions. Every pairing, connection, decision and rights change goes into the evidence log of remote access, on both sides.
- `patina-relay`, a relay you run yourself: it only forwards end-to-end encrypted frames between random per-relay addresses, stores nothing but hashed invitations and access-key verifiers, and logs only time, key and volume. Modes: its own port with TLS 1.3 (hybrid ML-KEM key exchange, an ML-DSA-87 certificate, post-quantum only by default), WebSocket behind a reverse proxy, or only inside a WireGuard network. Commands `init`, `invite` (a link that pins the relay), `invites`, `withdraw`, `key new`, `keys`, `revoke` and `fingerprint`; limits per key and per address and a brake on failed attempts. A container (no root, read-only, seccomp) and a hardened systemd unit.
- Relays in Patina (Settings → Remote access → Relays): add one with the line `patina-relay invite` prints; its identity is pinned and its access key goes into the keyring. Several relays with automatic failover. Contact addresses that only the two devices of a pairing can compute, new every day and different at every relay.
- A direct path in the LAN or a WireGuard network, only on the addresses you approve (never all interfaces). Your own devices can reach the kept shells while Patina is closed (the session service answers them).
- Live sharing of a pane with paired devices or a guest (one-time code with digit comparison): view only at first, typing allowed per viewer and taken back at once, a viewer's input checked like your own; presentation mode masks what viewers see; the viewer gets the pane in a read-only tab. Hints before sharing panes on flagged hosts or with a VPN.
- Security status of every remote connection: the algorithms of the session, the verified peer, the path, the outer layer and the next key update; red with a question when the peer shows a new key or the outer layer is not post-quantum.
- Emergency stop: ends every remote connection, share, offer and guest code at once. Guests also end on screen lock, after an idle time and when their time is up.
- System policy keys in `[remote]`: `enabled`, `max_trust_level`, `max_guest_minutes`, `preset_relays`, `relays`, `forbidden_relays`, `direct_path`, `sharing`, `guest_sharing`, `share_flagged` and `outer_pq_only`.
- Handbook pages on pairing and devices, relays and the direct path, live sharing, running the relay, and the protocol.
- Fuzz targets `link_protocol`, `link_handshake`, `link_pairing`, `share_messages`, `relays_toml` and `relay_invite`.

### Changed

- The repository is a Cargo workspace (Patina, `link/` and `relay/`); `fuzz/` and `examples/plugins/` stay separate.
- Patina also links rustls with AWS-LC for the TLS to relays, always built from the locked source (never a system copy); OpenSSL is refused by `cargo deny`. tokio 1.55.1.

### Security

- The key exchange of remote access and live sharing combines ML-KEM-1024, FrodoKEM-1344 and X25519, so a connection stays confidential while any one of them holds. FrodoKEM adds a second post-quantum assumption on unstructured lattices, as the BSI recommends. Keys, handshakes, key updates and pairings without all three are refused (no downgrade).
- Every algorithm of the protocol passes official known-answer tests, and formally verified implementations (libcrux) are used wherever one exists. The tests: NIST ACVP for ML-KEM-1024, ML-DSA-87 and SLH-DSA-SHA2-256s; RFC 7748, 8032 and 8439; Wycheproof HKDF-SHA-512; the CPace draft's vectors; the FrodoKEM team's KATs.
- Unknown devices get no answer: every refusal before authentication is silent, and repeated attempts are braked. The first handshake message is authenticated by the pair secret and its timestamp is stored before any answer, so a recorded one is never answered; a timestamp more than an hour ahead is refused. The pairing digits use commit-then-reveal.
- Device keys, pair secrets and relay access keys are kept only in the system keyring. Expanded signing keys and one-time codes are wiped after use, and debug output of received data shows only its length.
- Relay access keys are signing keys: the relay stores only a hash of the public half and proves its pinned identity, bound to the TLS connection, before the device proves anything. An address belongs to a key of its owner; nobody can claim or take over another device's address.
- The relay bounds every connection's buffers and ends a revoked key's connections within seconds, even when the device stops reading. It counts IPv6 clients per /64, reads the client address behind a proxy only from the configured header and refuses a state folder others can read. The container's base images are pinned by digest.
- Live sharing sends the screen as rows after presentation masking, never program output. A viewer's keys count only after an explicit release in that share and a check of the connection's current rights for every frame; a guest's right to type is a ceiling only.
- Patina contacts only relays you registered or the policy presets. The outer layer must be post-quantum by default, and the access key is never sent to a relay without a hybrid post-quantum TLS group. Listen addresses of the direct path are checked in canonical form, so `::ffff:0.0.0.0` is refused like `0.0.0.0`.
- The brake on failed attempts guards handshakes only, so a flood never drops an open session's frames; on the direct path, connections that have not passed the handshake take at most 16 of 32 slots (4 per IPv4 address or IPv6 /64, 20 s each). While a deviation question is open, nothing typed crosses that connection. A relay address is taken over only by a connection with the same access key.
- The CPace code uses curve25519-dalek 5.1.1 (fixes RUSTSEC-2026-0620) and refuses to build with its AVX-512 backend.

## [2.0.0-alpha.5] - 2026-12-27

### Highlights

- Team library over git: snippets, runbooks, hosts, rules and plugin data shared through a repository; changes are listed before they apply, and conflicts wait for your choice.
- Documentation from command blocks for Confluence: save in Confluence's storage format, or upload a page to Confluence Cloud or Data Center after a confirmation.
- The AI agent's Stop also ends its command still running in the pane, and the agent reads its folder atomically without following any link.
- Presentation mode hides images too. About 30 tests that failed only under load were made stable by fixing their causes, three of them in Patina itself.
- This is an alpha version for testing: not signed with the release key and not in the package repositories.

### Added

- Team library over git: snippets, runbooks, host lists, rules and shared plugin data (plugin store keys under `shared/`) in a git repository with a fixed, documented layout (`patina-library.toml`, `snippets/`, `runbooks/`, `hosts/`, `rules/`, `plugin-data/<plugin>/`). Settings → Team library: add one or more libraries (URL and branch). "Fetch" and "Publish" happen only on click; an optional fetch when Patina starts is off by default.
- Team library: Fetch lists every change before it is applied. Conflicts with your own edits are resolved per item (keep mine, take theirs, keep both) and are never overwritten silently. Publish fetches first, lets you untick changes, commits with your git name and pushes without force.
- Team library: items from a library are marked "Library: <name>"; "Make a local copy" makes your own copy. Rules from a library always arrive switched off and never automatic, and an update never changes your local switches. Removing a library keeps the items it brought as your own.
- System policy table `[library]` (`enabled`, `urls`; the allowed URLs are offered as presets).
- Documentation from command blocks for Confluence: a file path ending in `.xhtml` saves the result converted to Confluence's storage format, without network. The conversion covers headings, lists, tables, links, bold and italic, inline code, and code blocks as the code macro with their language.
- Optional upload to Confluence Cloud (e-mail and API token) or Data Center (personal access token): a new page in a space, optionally under a parent page. The address must be approved explicitly (HTTPS only, plain HTTP only to this computer), and every upload asks first, naming the site, space and title.
- Fuzz targets `library_manifest`, `library_conflict` and `confluence_storage`.

### Changed

- Presentation mode also hides images: kitty graphics and Sixel images in panes (also those shown before the mode was switched on) and the image preview of the file browser show a neutral box "Image hidden (presentation mode)" instead.
- AI agent: Stop also ends the agent's command that still runs in the pane (SIGTERM to its process group, SIGKILL after two seconds; Ctrl+C in a pane on an ssh host), with a line in the step log. Something else running in the pane is never ended.
- AI agent: the folder is listed and its files are read in the background, so a slow folder no longer holds up the window.
- AI agent: symbolic links inside the agent's folder are no longer followed either.
- The rpm package installs the AppArmor profile `/etc/apparmor.d/patina` for the pane VPN, like the deb. The tarball and the AppImage carry it under `/usr/share/doc/patina/apparmor/`, and the VPN page has short install commands for them.

### Fixed

- VPN profiles that a settings import removes (with "Replace", or a name that differs only in case with "Merge") no longer leave their keys in the keyring; the import page says how many were removed. Keys stored by a `.conf` import whose profile could not be saved are removed too.
- Rules and redaction: the time limit of a pattern search and the budget of an event count the CPU time of the thread, so a busy machine no longer stops fast patterns (redaction then fell back to redacting the whole text).
- Persistent sessions: a window that ends with "Keep" now waits until the session service has taken its layout, so a window started right afterwards never gets an older layout of the kept shells.
- Header: an ssh connection is recognised even when Patina first looks before ssh has started (or while a wrapper starts it), so its modes are reset and its `user@host` leaves the header when it ends; a remote prompt still at the cursor when the connection ends is no longer shown again.
- Tests: about 30 tests that failed under load were made stable by fixing their causes (process-wide counters and waits, stale screen matches, descriptors and locks copied into children forked at the same moment, wall-clock limits on work, fixed pauses, a terminal compared by its address after it was freed). The memory rule of the stress tests counts the memory in use instead of the resident heap, which also held freed memory kept by the allocator.
- Header after an ssh connection: when the shell's own prompt came in the same output as the end of the connection, the header no longer loses the local `user@host` until the next prompt.
- Session service: an answer that came after its request had given up was taken as the answer to the next request; the connection is now made again after a failed exchange.
- Settings import (Merge): with VPN profiles whose names differ only in case, an imported profile replaces the one with exactly its name instead of removing the other one with its keys.
- VPN: removing the keys of profiles that a settings import removed no longer deletes the new keys of a profile imported again before the removal ran.
- VPN docs: updating the unpacked AppImage for AppArmor removes the old folder first; before, the old version kept running.
- Saving documentation as an `.xhtml` file, or uploading it to Confluence, stays quick on Markdown with many unfinished links or code spans (it took seconds and froze the window).
- AI agent: Stop and New run no longer end a program you started yourself, or type Ctrl+C into it, in a pane whose shell does not mark its commands; there Stop ends the run and says the command may still be running.
- AI agent: a folder with very many entries is listed completely with bounded memory, time and open files (at most 4000 names per folder, 400 files in all).
- Confluence upload: an error text that repeats the Authorization header no longer shows the credential (also not in base64).
- Documentation card: writing over an existing file never writes into a pipe or device swapped in at the same moment.
- Team library: plugin data another library holds no longer overwrites the value here without asking; it is a conflict. A plugin's key can be shared even while another plugin's key of the same name is in a library.
- Team library: a runbook here that Patina cannot read (over 256 KB, not UTF-8) is never written over by a library runbook, and never published as removed.
- Team library: an item edited while a review waits is no longer overwritten by "Apply", and a fetch of another library no longer replaces a waiting review.
- Team library: an item that could not be written on Apply comes again with the next fetch instead of looking removed.
- Team library: a new library never takes over the folder of one whose state could not be read, and publishing a new item never replaces a library file Patina could not use.
- Team library: a host list marked "Only on this device" after it was shared is no longer published or replaced by library updates.
- Team library: a library the policy refuses no longer stops the other libraries' fetch at start, and "Remove" while git runs for a library removes it when git is done.
- Team library: a fetch can no longer fill the disk: the clone may take 256 MiB; a fetch past that is stopped, the clone removed and nothing applied.
- Team library: a `core.sshCommand` from the global or system git config is used for ssh libraries (in batch mode) instead of being overridden; an https URL with a user name or token in it is refused.
- Team library: the settings page no longer reads host lists, runbooks and plugin stores on the window's thread.
- Presentation mode: the entries of the settings pick lists (team library, known hosts on the tunnel page) and the AI panel's provider and level lists are masked.

### Security

- Team libraries use only the system git, started without a shell, with `--` before arguments, checked URLs and branches, `GIT_TERMINAL_PROMPT=0`, ssh in batch mode, no hooks, no `ext::` transport, object checks, and a bare clone whose files are never checked out. Patina stores no passwords for it.
- The Confluence token is kept only in the system keyring, bound to the approved address. It never goes into `confluence.toml`, a log or an error text, and no redirect is followed. HTML in the Markdown is never passed on to Confluence, and links go only to `http`, `https` and `mailto` addresses.
- AI agent: paths in the agent's folder are resolved atomically, relative to the folder opened once, part by part with `openat` and `O_NOFOLLOW`. Symbolic links are never followed, including inside the folder and links swapped in while reading. Only regular files are opened; a file is checked before it is opened and again on the open file, so devices, FIFOs and sockets are never opened.

## [2.0.0-alpha.4] - 2026-12-27

### Highlights

- Plugin API 3 for real plugins: sidebars with tables, filters, groups, details and forms, timers, a key-value store, the clock and time zone, answers of up to 64 MiB with gzip, notices, a header element and desktop notifications.
- Plugins can save and open files through a dialog you confirm. Trusted sources (for example your company's repository) install and update without the rights review.
- The install review pre-selects what a plugin asks for: one confirmation, no further questions. Plugins of API 1 and 2 keep working unchanged.
- This is an alpha version for testing: not signed with the release key and not in the package repositories.

### Added

- Plugin sidebars (plugin API 3, right `panel`). Plugins describe lists, tables and editors as a tree of elements, and Patina draws them in its own style: tables with sortable columns, a filter field, foldable groups, badges and theme colours, a detail view and actions per row; text, properties, buttons and forms. A plugin can have several sidebars, each in the command palette; **Ctrl+Shift+Alt+G** shows the last one. Answers can open a pane to a host (the host-picker way, with live-host protection), put a line into the input editor without running it, run one of the plugin's commands, or show another sidebar. Tables with tens of thousands of rows stay smooth, because only the visible rows are laid out.
- Plugin sidebars: the answer to a `panel` call may show notices, set the header element, send desktop notifications (right `notify`) and start, change or stop timers, like any other API 3 answer.
- Plugin API 3: forms in plugin sidebars – text, number, switch, select, date/time and list fields (single values or small forms per entry, add/remove/reorder, an eye and an invert toggle per entry for filter editors), with checks, required fields, submit/cancel and `form_change`/`form_submit`/`form_cancel` events; values typed by the user survive when the plugin sends the form again. Drawn in Patina's own style, masked in presentation mode.
- Plugin API 3: plugins start, change and stop named timers themselves (`timers` in an answer, `timer_min_interval` in the manifest, at least 1 s) and are called directly at each tick; a `start` call after loading; every request carries the current time (UTC, ms) and the local time zone (IANA name and offset).
- Plugin API 3: a key-value store of each plugin's own: text values under text keys (up to 16 MiB per plugin, keys up to 1 KiB) that stay across calls and restarts. It needs no right and is reached through five host functions (`patina` module: get, set, delete, keys, clear). A call reads its own changes at once; they are kept only when the call ends without a trap, and written to disk shortly after, off the UI, atomically (folder 700, file 600). Updates keep the store, removing the plugin removes it, exports never contain it.
- System policy `[plugins] store_mib` lowers the store limit, or turns stores off with 0.
- Plugin API 3, network: answers of up to 16 MiB by default, and up to 64 MiB when the manifest asks for it (`[network] max_response_mib`, part of the network right confirmed at install). gzip answers are requested and unpacked. Timeouts can be set in the manifest (`timeout`, `connect_timeout`) and per request (1 to 300 seconds), and a whole call may take 10 minutes. Calls with a large request get memory (up to 1 GiB), computing budget and time in proportion, so plugins can parse such answers in the sandbox.
- `patina --check-plugin` shows an API 3 plugin's answer limit and timeouts.
- Plugin API 3: plugins can show notices at the bottom of the window (info, warning or error; their own duration; an optional button that runs one of the plugin's commands or opens one of its sidebars), always with the plugin's name.
- Plugin API 3: each plugin with the right `status` can keep its own element in the header, with a longer text, an icon from Patina's set, a colour by level (ok, info, warning, error, neutral), a tooltip and a click.
- Plugin API 3: the new right `notify` lets plugins send desktop notifications. They go the way of Patina's own, named with the plugin, and the right is confirmed once at install.
- Plugin API 3: host entries of a plugin can carry a one-line subtitle and a severity badge (info, warning, critical, with an optional short label). Quick connect and the host cockpit show them, the cockpit's search finds hosts by them, and presentation mode masks them.
- Plugin API 3: plugins can save a file or ask you to open one (for export and import). Patina shows its own dialog; only the file you confirm is written (always a new file, mode 600, never over an existing file or through a link) or read, and the plugin gets only that file's name and content, up to 64 MiB. Cancel tells the plugin. No extra right: your confirmation in the dialog is the permission.
- Trusted plugin sources: mark a plugin repository (for example your company's) or a signing key as trusted in Settings → Plugins (one confirmation). Plugins from it install and update without the rights review: they get what they ask for, except what you switched off. Their rights stay on the tile, which shows "Trusted source", and each install is in the Activity log. "Stop trusting" is one click.
- System policy `[plugins] trusted_sources`, `trusted_repos` and `trusted_keys` to forbid trusted sources or limit them to listed repositories and keys (default: open).
- Plugin example **alarm-list** (API 3), a template for real plugins: the open alarms of a server in a sidebar table (sorting, filter field, groups by severity, badges, details, row actions "Open host" and "Command to input"), a filter editor form with rules that can be switched off and inverted, a poll timer, the key-value store for filters and alarms already seen, a header element with the counts, notices for new critical alarms, and export and import of the filters through the file dialog; Patina's tests run the built plugin against a local server with a megabyte of gzip alarms.
- Plugin SDK: modules `panel`, `form` and `store` (JSON helpers and an in-memory store for tests); `Response::save_text`, `save_bytes`, `open_file` and `Call::File` / `FileResult`.
- Plugin book: a part on API 3 with chapters on timers, the store, notices, the header element, sidebars, forms, files and the migration from API 2; user page "Plugin sidebars".
- Fuzz targets `plugin_ui_tree`, `plugin_form` and `plugin_store`.

### Changed

- The install review now ticks every right, server and channel the plugin asks for, as far as the system policy allows: pressing Install is the one confirmation, and you can untick anything first. An update signed with the same key ticks its new rights and servers and keeps what you switched off. An update with another key, or unsigned where a signed version was, still starts with the low-risk rights and every server off. Up to 128 plugins can be installed (was 32).
- Plugin files may be up to 32 MiB (was 8) and modules up to 16 MiB (was 4).
- Plugin API 3: answers of up to 16 MiB (API 1/2: 256 KiB) and up to 120 network requests a minute (API 1/2: 10); every plugin call may use 128 MiB of memory (was 32 MiB) and more fuel, still ended after 2 seconds.
- Errors of commands of API 3 plugins show as error notices. API 1 and 2 plugins are unchanged.
- The plugin SDK `patina-plugin-sdk` 0.6 speaks plugin API 3; plugins built with it may keep `api = 2` in their manifest. `Response::with_actions` now adds to the answer's actions instead of replacing them.
- The example plugins use plugin API 3. alarm-feed polls on its own timer (new setting `interval`), remembers the alarms it has seen in its store and announces new ones with a notice and a desktop notification; its channel names the highest severity. alarm-hint shows the open alarms in its own header element coloured by severity and gives their hosts a badge in quick connect. github shows its own header element coloured by the CI state and answers its command with a notice. hosts-list gives its hosts subtitles and a badge. send-selection uses a notice instead of a status hint (no right `status` any more).
- The tutorial plugin of the plugin book uses API 3: a notice instead of a status hint and a one-time welcome from its `start` call and store.

### Fixed

- Plugin repositories list plugins of API 3; a plugin of a newer API is shown as needing a newer Patina.
- Plugins: what a plugin stored just before the last window was closed is written to disk; failed store writes are tried again; a broken store file set aside never replaces an earlier one.
- Plugin sidebars: the sidebar of a removed plugin no longer hangs; sidebars that open themselves or each other no longer loop; a form without a submit button sends no submit; a filter the plugin no longer offers is cleared; `null` members of an answer count as left out; a tall form beside a table scrolls; badges and properties count against the element limit.
- Plugins: failed host calls count towards suspending the plugin; up to 128 plugin folders are counted, readable or not, and none is left out silently; gzip answers of several members are unpacked whole.
- Rules: a match that starts near the end of a 2 KiB window is no longer cut short.
- Password filler: prompts with letters that grow when lowercased (such as "İ") no longer crash Patina.
- File browser: previews of FIFOs and devices, local or over SFTP, no longer hang the panel.
- Serial consoles: a device that takes no output no longer blocks the pane; closing the pane frees the device.
- VPN: an import refused because 64 profiles exist leaves no keys in the keyring.
- The install hint for telnet names `inetutils` (pacman).
- Case files: "Add bookmarks" no longer adds the same bookmarks again for long pane names.

### Security

- Plugin API 3, network: the answer limit holds for the compressed transfer and for the unpacked body, so a gzip bomb is stopped at the limit. Requests still go only to the manifest's approved servers over HTTPS, without redirects.
- Plugin store: only modules of API 3 may import anything, and only the five store functions with their exact types. API 1 and 2 modules with imports are refused as before. A broken store file is set aside and the plugin starts empty; the store never reads or writes through a symbolic link.
- Plugin file dialog: plugins cannot reach the file system. Reads take only regular files and never follow a link; writes never replace an existing file; in presentation mode the dialog's paths and names are masked.
- Plugins: a file signed with another key is a key change even when the remembered key is lost, so it always gets the review (and is refused from a repository); a file of another publisher does not get the old plugin's store; a dialog's file goes only to the plugin version that asked.
- Plugins of API 3 with `screen.read` and `channel.publish` are marked powerful: what they read can reach their channels through their store.
- Presentation mode masks host names split by the quick connect search, input placeholders, and text before it is cut; the input editor's Copy and Cut copy masked text.
- Rules and runbooks refuse placeholders in array subscripts, after `wait -p`/`printf -v` with the name attached, in function bodies before `let`, in `trap`, and in `PS1`, `PROMPT_COMMAND`, `BASH_ENV` and the like; runbook variables in here-documents are refused. Profiles and workspaces cannot set `PS0` to `PS2`.
- Paths quoted for the shell are one word in fish too (a backslash before a quote ended the word).
- Password filler: a telnet server can no longer pass its prompt off as a local sudo prompt; C1 control characters are refused.
- AI assistant: an attachment keeps the level its pane had; files of the agent's folder count as the highest level; API keys and the wiki token go only to the address they were saved for (keys saved before 2.0.0-alpha.4 must be entered again); the agent refuses unquoted globs for programs whose arguments are checked and words starting with `^`; redaction finds IPv6 addresses with a port or a name before them, IPv4 with leading zeros, e-mail addresses with non-ASCII letters, secrets under camelCase keys and private key bodies whose first line was cut off.

## [2.0.0-alpha.3] - 2026-12-27

### Highlights

- AI assistant (off by default): a sidebar chat with Ollama or an OpenAI-compatible API about what you attach by hand, an agent mode that runs read-only commands only after your approval, and runbooks or wiki pages from sessions.
- Optional classification levels with redaction keep data away from providers of too low a level; the pane shows "AI mode • level". Semantic search over your history with a local Ollama.
- Networking: VPN for a single pane (WireGuard in its own namespace, without root), a password filler from the system keyring, drag and drop onto ssh panes (SFTP upload), serial consoles, mosh and telnet.
- Fixes from alpha.2: presentation mode masks every surface, the host cockpit no longer runs ssh -G by itself, Copy as CSV defuses formulas, runbooks moved to Ctrl+Shift+Alt+B, case files hold a lock.
- This is an alpha version for testing: not signed with the release key and not in the package repositories.

### Added

- AI assistant (off by default). A chat in the sidebar (**Ctrl+Shift+Alt+A**) asks Ollama or an OpenAI-compatible API about what you attach by hand: the last output lines, a command block or a selection. Entry points are "Ask AI about this block", "Ask AI about the selection" and the command palette. Commands in answers can be put into the input line, never with Enter. While a pane takes part in the conversation it shows "AI mode • provider/model". Requests can be cancelled. Providers, models and API keys are set up in Settings → AI assistant. The palette entry "AI request log" shows every request without its content. See `docs/ai-assistant.md`.
- AI agent mode: give the AI assistant a task ("analyse the log files in this folder"). It reads only the folder you choose (Patina reads the files itself, bounded, no links out of the folder, no hidden or special files) and proposes read-only commands. Each command runs only after the approval dialog of rule runs (Cancel first, Ctrl+Enter or a click on Run, live host warning, never a broadcast). Output goes back to the model only when you send it. Every step shows in the sidebar's step log; Stop cancels at any time. Opened from the AI chat or the palette ("AI agent").
- AI assistant: optional classification levels (public, internal, confidential, secret; names can be changed) for providers, hosts, broadcast groups, workspaces and panes ("AI level for this pane…"). Data only goes to a provider whose level is at least the data's; unclassified data counts as the highest level. This holds for the chat, the agent, documentation and the semantic search. A refused request makes no connection and is logged with its level.
- AI assistant: optional redaction before sending (IP addresses, host names, user names, tokens and passwords, e-mail addresses, own patterns); the chat shows how many places were replaced.
- The AI mode indicator shows the pane's level while levels are on, and also marks the pane an agent run or the documentation card works on.
- Policy `[ai]`: `enabled`, `agent`, `providers`, `levels`, `level_names`, `redact`, `redact_categories`; what they hold is shown locked in Settings → AI assistant.
- Semantic search (off by default): questions in plain words over the input history, evidence logs and case files, in a sidebar panel ("Semantic search…" in the palette, or the search button of the AI assistant's panel). Embeddings come only from an approved Ollama on this computer, through the AI request gate (purpose `embed`, in the request log). The index is updated incrementally and holds vectors and pointers, no text. A result opens the command in the input (without Enter), the evidence log at its line, or the case card at its entry. "Delete search index…" in the palette, panel and settings, with confirmation. Settings `[search] enabled / provider / model`.
- Documentation from command blocks: tick blocks of a pane (block menu, palette or the AI panel) and let the AI assistant write a runbook Patina can run or a Markdown wiki article (for BookStack or Confluence). The card shows exactly what is sent and its size. The result is editable and is checked as a runbook (nothing saved while a step would be left out). Save it into the runbooks folder or as any Markdown file (new files 0600, overwriting only after asking), copy it, or upload it to a BookStack wiki.
- Wiki upload (BookStack): optional and off by default. You set the address and book up in the card and approve the address explicitly (HTTPS only, plain HTTP only to this computer). The API token is kept in the system keyring. Every upload asks first, naming the wiki and the page title.
- Fuzz targets `ai_reply` (command extraction from answers) and `search_index`.
- Drag and drop: a file dropped on a local pane types its path into the input as a single-quoted shell word (into the input editor when it is on), never with Enter; paths with control or invisible characters are left out with a notice.
- Drag and drop on an ssh host pane opens a card that asks for the folder on the host (the login folder at first, `~` understood) and uploads the files over SFTP on the host's shared connection, with progress and Cancel; existing files are only replaced after a second answer, and a live host uploads only with Ctrl+Enter or the red button. Works on X11/XWayland (winit reports no file drops on Wayland).
- Password filler: at a password prompt in the focused pane (sudo, su, doas, ssh, ssh key passphrases), Patina offers matching entries from the system keyring (GNOME Keyring, KWallet, KeePassXC via Secret Service) by their labels in a bar below the terminal. Insert (**Ctrl+Shift+Alt+K**) types the password without Enter; Insert and send adds Enter. Nothing is ever typed by itself. See `docs/password-filler.md`.
- Serial consoles: USB serial adapters, serial ports and rfcomm links open directly in a pane (no screen/minicom). Profiles (device, baud rate, framing, flow control) in Settings → Hosts & Broadcast → Serial consoles, kept in `serial.toml` (mode 600). The device is opened exclusively; an unplugged device ends the connection with Reconnect; missing permissions name the group (uucp/dialout) and the `usermod` command. See `docs/serial-console.md`.
- mosh and telnet as connection types: typed in the host picker (`mosh://host`, `telnet://host:port`) or set per host under Settings → Hosts & Broadcast → Connection types (`[[connection]]` in `hosts.toml`, ignored by older versions). mosh is offered only when it is installed. See `docs/connection-types.md`.
- Telnet panes never connect by themselves: they open disconnected with "Telnet, unencrypted" in the bar and a "Telnet – unencrypted" pill in the header until you press Connect.
- VPN for a pane: import WireGuard `.conf` files (Settings → VPN), then "VPN for this pane…" in the context menu or palette runs that pane's shell in its own user and network namespace with a userspace WireGuard tunnel, without root. Only the tunnel's routes exist there (nothing leaves the pane while the tunnel is down), and DNS comes from the profile only inside the namespace. The pane header shows "VPN: <name>" with its state and the reason of a failure.
- system policy `[vpn]` (`enabled`, `profiles`, `endpoints`) forbids the pane VPN or limits it to some profiles or endpoints.
- the `.deb` installs an AppArmor profile (`/etc/apparmor.d/patina`) that allows user namespaces for Patina on Ubuntu 23.10 and later.

### Changed

- AI request gate: new purpose `embed`, refused for anything but an Ollama provider on a loopback URL.
- Viewer panes for evidence logs can start at a line (`+N` for less, vi/vim/nvim, nano, emacs, micro and others).
- Host cockpit: the reachability check reads `~/.ssh/config` and `/etc/ssh/ssh_config` itself (`HostName` with `%h`, `Port`, `ProxyJump`, `ProxyCommand`, `Host` patterns, `Include`) and no longer runs `ssh -G` when the panel opens, reads the hosts or checks them automatically. Where Patina cannot tell for sure (a `Match` block that may set the address, `CanonicalizeHostname`, other `%` tokens, an `Include` it cannot resolve), the host shows "not checked · needs ssh -G" and offers **Resolve with ssh -G** for that one host only.
- Runbooks: the default shortcut is now **Ctrl+Shift+Alt+B** (`toggle_runbooks`); Ctrl+Shift+Alt+R is GNOME's screen recording.
- Case file: the card shows the entry count and the head hash with **Copy head hash**, and compares a noted head hash (and count) with the file as it is now: matches, the noted entries are unchanged and the file has more since, or does not match (with where).
- Presentation mode: an input field holding something to mask shows its value as dots, and multi-line editors draw it invisible. Host aliases and users from `~/.ssh/config`, hosts loaded by the picker or cockpit, and tunnel hosts are now known to the masking.
- The host picker and host cockpit show how a host is reached; the cockpit checks a telnet host's telnet port and skips serial consoles and mosh hosts.
- export files with VPN profiles use export format 5. Profiles are exported without their keys.

### Fixed

- Presentation mode now masks every surface of Patina, not only the terminal, the titles and the table view: host picker, host cockpit, job overview, watch card and history, case file card, file browser, SSH tunnel list, evidence logs, comparison of broadcast outputs, failed-connection overview, broadcast selection and menu, search in all panes, command palette, settings, questions, menus, pane headers, connection/watch/tunnel bars, input line, notices and banners; also the link and host pills over the terminal, a dragged pane's label and desktop notifications.
- Case file: two Patina processes adding to the same case could chain onto the same entry. Adding now holds an exclusive `flock` on the case file and checking a shared one; after 2 seconds Patina says "the case file is in use by another Patina" and adds nothing.

### Security

- Host cockpit: opening the panel or the automatic check no longer runs `ssh -G`, which evaluates `Match exec` lines and so runs their commands.
- Table view: **Copy as CSV** defuses spreadsheet formulas (CSV injection). A cell starting with `=`, `+`, `-`, `@`, a tab or a carriage return gets a leading `'`; plain numbers stay. New setting `[terminal] csv_formula_guard`, on by default (Settings → Terminal → Advanced).
- Presentation mode: all interface texts go through masking text widgets. A source check keeps the toolkit's own text widgets out of the code, and a test renders every card, dialog, panel, bar and menu with sample data and checks that nothing of it shows. Long texts are masked before they are shortened.
- AI requests go only to providers you approved for their exact URL, over HTTPS (plain http only to this computer), through one gate that also applies the policy, the list of allowed providers, the classification levels and redaction before anything is sent. API keys stay in the system keyring and are sent only in the Authorization header. The request log (`ai-requests.log`, mode 600) records time, provider, model, level, purpose, sizes and result, never content. Nothing is attached automatically, and commands from answers are never run.
- Agent commands pass a conservative read-only allow-list on every pane, local or ssh. It checks programs and options and refuses redirections, substitutions, sudo and chains with a disallowed part. The check runs when a command is proposed and again right before it is typed. The system policy can forbid agent mode with `[ai] agent = false`.
- The semantic search sends history, evidence log and case file texts only to an Ollama server on this computer; the gate enforces this for every caller. The index (`~/.local/state/patina/search/`, folder 700, files 600) stores no text.
- The BookStack token never goes into `wiki.toml`, a log or an error text.
- Dropped files never press Enter; uploads create files with O_EXCL (mode 0600), a cancelled upload removes only a file it created, and tsh/tmux panes and panes running their own ssh refuse drops.
- Inserted passwords go straight to the pane's terminal: never to other broadcast panes, histories, the evidence log, case files, the clipboard, the session or logs. Entries with control characters are refused, and remote prompts get only passwords of the pane's own connection host.
- mosh, telnet and serial connections are never written to the host history, which older versions would discard as corrupt.
- VPN keys are kept only in the system keyring, never in `vpn.toml`, logs or exports. Commands in a `.conf` file (PostUp …) are never run. New fuzz target `wireguard_conf`.
- The D-Bus library `zbus` is updated to 6.9.0 (RUSTSEC-2026-0724): one message with an unknown header field could cut Patina off from the keyring connection until restart.

## [2.0.0-alpha.2] - 2026-12-27

### Highlights

- Analysis: runbooks with confirmed steps, watch mode with change highlighting, log highlighting with your own IOC lists, CSV and JSON output as tables, and case files with a tamper-evident hash chain.
- Comfort: workspaces, presentation mode for screen sharing, a job overview, Git info in local panes with an official GitHub plugin, a file browser over SFTP and a host cockpit.
- Also in Patina 1.0.1: programs that end without cleaning up no longer leave their modes behind, and "Reset terminal" sets a pane back.
- This is an alpha version for testing: not signed with the release key and not in the package repositories.

### Added

- Runbooks: Markdown files in `~/.config/patina/runbooks/` shown step by step in a new sidebar (**Ctrl+Shift+Alt+R** or the command palette); each code block is a step that runs only after a confirmation, into the focused or a chosen pane, through the broadcast and the live host guard. Variables (`{{name}}`) are asked for and quoted for the shell like rule placeholders; each executed step is noted in the pane's evidence log. See `docs/runbooks.md`.
- Watch mode: run a command again every 1–3600 seconds in its own pane and see what changed since the run before (changed characters and new lines highlighted), with a history of the last 100 runs, a bar with Stop in the pane, and an optional stop when a run fails. Palette and context menu: "Watch command…" / "Stop watch". Needs the shell integration (command marks). See `docs/watch-mode.md`.
- Log highlighting: IP addresses (v4/v6), hashes (MD5/SHA-1/SHA-256), URLs, timestamps and error words are coloured in the terminal; entries of your own IOC lists (`terminal.ioc_files`, `.txt` or `.csv`) stand out bold and underlined on red. A click on a coloured text copies it. Off by default; switch it on in Settings → Terminal or per profile (`log_highlight`). See `docs/log-highlighting.md`.
- Table view: "Open as table" in the block menu and the palette shows a command's CSV, TSV, JSON array, JSON lines or other JSON (as a tree) output in a dialog, with a filter, sorting by column (numbers by value) and copying the shown rows as CSV or Markdown. See `docs/table-view.md`.
- Case files (incident mode): create a case with ID and title and add panes, command blocks (block menu "Add to case"), notes and bookmarks to a timeline in UTC; **Ctrl+Shift+Alt+C** or the palette opens the card. Entries are kept append-only in a SHA-256 hash chain; "Check case file" reports the first changed, missing or reordered entry. Export as Markdown or JSON with the chain, redacted like the evidence log. See `docs/case-file.md`.
- Workspaces: a saved layout, hosts, a snippet selection and environment variables under one name. Switch with **Ctrl+Shift+Alt+W** or "Switch workspace…" in the command palette; your tabs stay, the layout's tabs are added, and the hosts wait in the "Open hosts" dialog. "Save current as workspace…" and Settings → Layouts → Workspaces create and edit them. They are stored in `workspaces.toml` and included in export and import (export format 4). See `docs/workspaces.md`.
- Presentation mode for screen sharing: the eye button in the header bar (or **Ctrl+Shift+Alt+P**) masks IP addresses, host names, user names, tokens and passwords, e-mail addresses and own patterns in the terminal, the pane header, tab and window titles, the table view and in every copy. A right click chooses what is masked (also under Settings → Terminal → Presentation mode, `[presentation] mask`). See `docs/presentation-mode.md`.
- Job overview: **Ctrl+Shift+Alt+J** (`job_overview`) or "Job overview" in the command palette lists every command that has run longer than the done notice's threshold (`[notifications] finished_after_secs`) in all panes of all windows, the hidden dropdown included, the longest first, with a live duration, the command (or the local program), the window, tab and pane and the host. Enter or a click shows the pane. See `docs/job-overview.md`.
- Git info in local panes: the header row shows branch, changed files, ahead/behind of the upstream and the last commit of the pane's folder, updated after `cd` and after each command (setting `git_info`, on by default; read-only git commands only). See `docs/git-info.md`.
- Official plugin **GitHub**: pull request and CI status of the active pane's branch in the header, from api.github.com; works without a token for public repositories, with a token from the keyring for private ones.
- Plugin right `pane.git` (API 2): the Git branch and remote (host and path) of the active pane for plugins; SDK 0.5 with `Request::git`.
- Host cockpit (**Ctrl+Shift+Alt+H**): every host from host lists, `~/.ssh/config`, history, Teleport and plugins in the sidebar, with tags, a search over names, users, sources and `#tags`, a reachability check (TCP connect to the ssh port, only on click; `hosts.auto_check`, off by default, checks the first hosts automatically) and Connect. See `docs/host-cockpit.md`.
- File browser in the sidebar (**Ctrl+Shift+Alt+F**): folders of this computer and of the ssh hosts of open panes over SFTP, riding on the shared ssh connection. It previews text and PNG images; downloads and uploads show progress; "cd here" types `cd '<folder>'` into the pane's input without pressing Enter; rename and delete ask first. See `docs/file-browser.md`.
- Keyboard shortcuts: **Ctrl+Shift+Alt+R** (`toggle_runbooks`), **Ctrl+Shift+Alt+C** (`open_case`), **Ctrl+Shift+Alt+W** (`switch_workspace`), **Ctrl+Shift+Alt+P** (`toggle_presentation`), **Ctrl+Shift+Alt+J** (`job_overview`), **Ctrl+Shift+Alt+H** (`toggle_host_cockpit`) and **Ctrl+Shift+Alt+F** (`toggle_files`) are the defaults of the new actions. A configuration that gives them to another action keeps them. GNOME keeps Ctrl+Shift+Alt+R for its screen recording; there the palette entry remains.

### Security

- Runbook files are treated as untrusted: size, step count and step length are bounded, steps with control or invisible characters or unclosed code blocks are left out (never cut), and a step never runs without a confirmation that shows the exact command. Fuzz target `runbook_parser`.
- Watch mode never starts by itself and never sends to other panes; on a live host the first run needs an explicit confirmation, and a watch stops before its next run if its pane turns live without one.
- Log highlighting only colours text: nothing reaches the program, the clipboard is written only on your click (never OSC 52, no text with control or hidden characters), and IOC files are only read (regular files, at most 16 × 4 MiB and 100,000 entries). Fuzz target `ioc_list`.
- The table view's readers are bounded (4 MB, 10,000 rows, 100 columns, JSON nested at most 32 levels, checked before parsing), drop control and invisible characters from every cell and are fuzzed (`table_parser`).
- Case files are written into a private folder (0700) as private files (0600) without following links, are only ever appended to after the whole chain was checked, and are parsed with bounded sizes (line, file, entry count, value lengths); fuzz target `case_file`.
- Workspace environment variables follow the profile rules (names `[A-Za-z_][A-Za-z0-9_]*`, the same deny list, bounded values, no control characters). They are passed to new local shells directly, never through a shell, and are never exported. Switching a workspace never connects to a host by itself. Fuzz target `workspace_file`.
- Presentation mode masks secrets in place on the screen and in copies (selection, blocks, Markdown, evidence, host names, table view, log highlighting) with the evidence log's detectors; a line that takes too long to search is masked whole. Masking is display-only.
- The job overview shows command texts read from the screen only while it is open, cleaned to one line and cut; they are never logged or saved, and nothing in a row is a link.
- The Git info runs only three fixed read-only git commands (`status`, `log -1`, `config --get-regexp`) without a shell, with `--no-optional-locks`, `GIT_OPTIONAL_LOCKS=0`, `GIT_NO_LAZY_FETCH=1`, `GIT_TERMINAL_PROMPT=0`, `core.fsmonitor=false`, a time limit and an output cap, and never for host panes; a test checks every command against a read-only list and that a repository stays byte-identical.
- The plugin right `pane.git` is off at install, never passes user names or passwords from a remote's address, and every hand-over is in the action log.
- The host cockpit only reads `~/.ssh/config`. Tags live in Patina's own `host-tags.txt` (mode 600), read with a size limit and never rewritten while it has lines Patina cannot read. Connect uses the picker's validated argv path, never a shell. The reachability check connects only to the chosen host's ssh port (address and port from `ssh -G`, argv only), sends nothing and closes at once.
- The file browser treats everything an SFTP server sends as untrusted: fixed limits on packet size, handle and name length, entry count and preview and image size; replies to the wrong request are refused; unusable names are never acted on (fuzz target `sftp_replies`). ssh runs without a shell and with `BatchMode=yes`. Downloads never replace a file without asking, are written privately (0600) and atomically, and never follow a link at the target.

## [2.0.0-alpha.1] - 2026-12-27

### Highlights

- Persistent sessions (off by default): a background service keeps your shells and ssh connections running when Patina closes or crashes, and the next start brings back the windows, tabs and splits with what the shells printed meanwhile.
- Shared ssh connections: a second pane to the same host reuses the connection that is already open, so it needs no second login. Your own ControlMaster settings in `~/.ssh/config` always win.
- tmux integration: "Connect with tmux" on an ssh host pane shows the host's tmux windows as tabs and its tmux panes as panes (tmux control mode); after a lost connection, Reconnect attaches again.
- The system policy can forbid each of the three.
- This is an alpha version for testing: not signed with the release key and not in the package repositories. The update check offers 2.0.0 once it is released.

### Added

- Persistent sessions (off by default; Settings → General → Keep shells running in the background, `[general] persistent_sessions`): a background service keeps your shells and ssh connections running when Patina closes or crashes. The next start brings back the windows, tabs and splits, with the output the shells printed in the meantime (up to 4 MiB per shell); host panes come back connected. Kept shells start like local ones: with your umask and without Patina's own launch variables (AppImage, startup notification, software rendering). Closing the last window asks "Keep running / End all"; closing a tab, also the last one, ends its shells; SIGTERM and SIGHUP keep them. The service ends with your login (also when Patina was started without `XDG_SESSION_ID` or lingering keeps your other user services running), when no shells are left, or when the runtime folder goes away. See `docs/persistent-sessions.md`.
- Persistent sessions at start and quit: kept shells that get no pane at the next start (more than it can open) are not left invisible: a notice says how many, closing asks "Keep running / End all", and "End all" ends them too. The tabs of a start layout keep their mark when kept shells come back, so with "Start layout and last session" they do not open twice at a later start. If another window opens while "Keep running / End all" is shown, "Keep running" closes nothing and says so; an answer is never applied to a later quit. A Patina started from a shell of an earlier login that is gone (such as a tmux server that outlived it) does not end the service.
- Shared ssh connections: a second pane to the same host and user reuses the ssh connection that is already open (OpenSSH ControlMaster, sockets in the private folder `$XDG_RUNTIME_DIR/patina/ssh`), so it needs no second login. On by default; an unused connection stays open 5 minutes after the last pane (30 s to 1 h, Settings → Hosts & Broadcast), and host patterns can be excluded. Your own `ControlMaster`/`ControlPath`/`ControlPersist` settings in `~/.ssh/config`, `/etc/ssh/ssh_config` or an included file always win (keywords and includes are read as ssh reads them): Patina then adds nothing, and also when it cannot read all of that configuration (for example an `Include` pattern with `[…]` or a folder it cannot list). Teleport panes and tunnels never share. See `docs/ssh-sharing.md`.
- A "shared connection" pill in the pane header; "Disconnect shared connection" in the context menu and the command palette ends the connection and every pane over it (it asks first while other panes still use it, counting panes that leave the user to ssh and a tmux connection over it, which detaches). After a network warning, Reconnect, a group's "Reconnect all", Connect after Disconnect and connecting or reconnecting tmux stop the possibly dead shared connection first (once, also on a double click, and also one kept open after its panes ended); a new pane to such a host waits for that and then shares.
- tmux integration: "Connect with tmux" (command palette) on an ssh host pane attaches to the tmux session `patina` on that host in tmux control mode: tmux windows become tabs, tmux panes become panes, and splitting a pane (shortcut, context menu or palette) makes tmux panes; "New tmux window" opens a tmux window. The layout follows tmux, also after `tmux` commands typed in a pane. Closing a tmux pane or tab, "Detach from tmux" and quitting detach; Reconnect (R, or "Reconnect tmux") attaches again and fills the same panes, and the session keeps running on the host. Live hosts, paste confirmation, broadcast and evidence logs work in tmux panes as in any host pane (the old screen tmux shows at attach is not logged as new output). Needs tmux 3.2 or newer on the host and a key, an agent or a shared ssh connection (no password prompts); without tmux Patina shows a notice. tmux tabs are not saved with the session or in layouts. See `docs/tmux.md`.
- tmux connections: a large paste arrives whole (while the connection is slower than the input, the input waits, as in a slow local program). A dead connection is noticed within about 45 seconds, and a detach tmux does not answer within 5 seconds ends the connection, so the tabs always get Reconnect. Switching the session inside a pane (`tmux switch-client`) takes the tabs along. When tmux ends the connection itself, the notice says so without guessing why.

### Changed

- Pre-releases: besides release candidates (`X.Y.Z-rc.N`) there are now alpha (`X.Y.Z-alpha.N`) and beta (`X.Y.Z-beta.N`) versions, in the order alpha < beta < rc < release. Their packages carry `X.Y.Z~alpha.N` (deb, rpm) and `X.Y.Zalpha.N` (Arch), so the release replaces them; an installed alpha or beta is offered its release by the update check.

### Fixed

- Output that follows a program's flood of keyboard-mode changes no longer waits for the program's next output to appear.
- Broadcast: the word shortcuts (Ctrl+Left/Right/Backspace/Delete) reach a full-screen program in another pane (vim) as the key itself, not as readline sequences that made vim leave insert mode and start a delete.
- Broadcast input line: Enter while no pane receives the input (all left out or disconnected) keeps the text in the line and says so instead of emptying it.
- Wayland: a window opened by a later start and each toggle that focuses the dropdown no longer leave a small connection object behind for the rest of the run.
- Rules: a rule that suggests a snippet which cannot be used (its own placeholders, a line break, a placeholder in quotes, renamed or deleted) shows a notice with the reason instead of doing nothing. The snippet name is found in any case, and the dry run builds the snippet like a command and says why it would fail.
- Tunnels: a bad value from `tunnels.toml` (port out of range, wrong kind, a key twice) can be fixed on the settings page by typing in the field or choosing the kind.
- Settings: a choice of a later version (for example `cursor_shape = "hollow"`) makes the next save back up `config.toml` first, as documented.
- Plugins: an install that fails (for example on a full disk) no longer removes the installed version's token and saved settings; they go only once a new version that does not keep them is in place. Saving a plugin token no longer loses the one saved before when the keyring cannot store the new one.
- Daily chores count the time the computer was suspended: "Check for plugin updates once a day", the Patina update check and the clean-up of old evidence logs ("Delete evidence logs after") run once a calendar day on a laptop that sleeps at night, not once per 24 hours awake. The clean-up also runs when no other background chore is active.
- Texts for exactly one item use the singular, in English and German: "Too long: at most 1 character." in plugin settings, "1 tunnel/snippet/rule/layout was not saved", "Output without command marks (1 line)", "0 of 1 pane" in the input bar and broadcast menu, "Could not start the pane." and "Could not start 1 of 3 panes.", and "0 of 1 SSH tunnel active".
- Release builds: the example plugins of the official plugin repository are built from a clean tree, without a cache from earlier runs.

### Security

- Persistent sessions: the service runs as you and opens no network connection. Its socket `$XDG_RUNTIME_DIR/patina/sessions.sock` (folder 700, socket 600, never in `/tmp`) serves only your own user, checked on every connection. Kept shells get your umask, not a stricter one, and none of Patina's AppImage variables. The kept output and the layout stay in the service's memory, never on disk, and replayed output never answers terminal queries, triggers rules or goes into an evidence log. Like tmux or screen, any program running as you can attach to kept shells: that is why the feature is off by default, and the import preview marks switching it on as "Check".
- Shared ssh connections: Patina only adds its options when no ssh configuration file mentions `ControlMaster`, `ControlPath` or `ControlPersist`, so your own setup wins; anything in them it cannot read or follow also leaves sharing to ssh. It only reads these files and never writes them. The sockets live in a folder only you can open. While a shared connection is open, programs running as you can use it without logging in (as with ssh-agent); it ends after the keep time (at most 1 hour), at "Disconnect shared connection" and at logout. The import preview marks switching sharing on and a change of the excluded hosts as "Check".
- tmux integration: nothing is installed or changed on the host. The remote command is fixed text that only runs a tmux already installed there and creates or attaches only the session `patina`; typed and pasted text reaches tmux hex-encoded and whole, never as tmux commands. Replies from tmux are matched strictly, so text shown in a pane cannot pose as one. Everything read from tmux is bounded and its parsers are fuzzed.
- System policy: `[sessions] persistent = false`, `[ssh] connection_sharing = false` and `[tmux] enabled = false` forbid the three new features. User settings cannot override them, and a policy file Patina cannot read forbids all three. With persistent sessions forbidden the setting is shown off and locked, and a running service ends with its shells within a few seconds, also while no window is open. A policy file that cannot be used for a moment (half written, a typo while it is edited, unreadable) only stops new connections to the service; its running shells stay.
- An alpha or beta, like a release candidate, is never signed with the release key or put into the package repositories or the AUR; an installed one is offered only plain releases, checked exactly as before.
- Links: "Open anyway?" also asks when a symbol or invisible text sits right next to the host the link text shows ("paypal.com™", "→paypal.com", "paypal.com…"). Text drawn in its own background colour now counts as blank, like hidden text (SGR 8): the search does not find it and it ends a plain address, so what opens is what is shown.
- Plugins: installing an update, a replacement or an import of a plugin you switched off no longer switches it back on. A new plugin still starts switched on.
- Evidence logs: an image (sixel, iTerm2) or another escape string longer than 64 KiB, such as clipboard data, no longer lands in the log as text; like the screen, the log shows nothing of it.

## [1.0.1] - 2026-12-27

### Highlights

- A program that ends without cleaning up (an ssh connection cut with `~.`) no longer leaves its modes behind: the wheel scrolls, clicks select, the context menu opens and the remote `user@host` leaves the header.
- "Reset terminal" in the context menu and the command palette.
- Fixes for links, plugins, evidence logs, broadcast, the daily checks and German texts.

### Added

- "Reset terminal" (context menu and command palette): turns off mouse and focus reports and the alternate screen a program left on, shows the cursor again, and returns the cursor keys, keypad, bracketed paste and kitty keyboard modes to what the shell had at its prompt. Nothing is sent to the shell and the screen's content stays. The context-menu entry can be hidden (`reset_terminal`).

### Fixed

- A program that ends without cleaning up (an ssh connection cut with `~.`, a killed full-screen program) no longer leaves its modes behind: at the shell's next prompt (shell integration) or when the program in the foreground ends, mouse reports (1000/1002/1003 with 1005/1006), focus reports (1004) and the alternate screen go off and the cursor is shown again; with the shell integration the cursor-key, keypad, bracketed-paste and kitty keyboard modes return to the shell's. Before, the wheel wrote escape text into the shell, copying and the context menu did not work, and the header kept the remote `user@host`.
- The header forgets the `user@host` of an ssh connection when the connection ends.
- A selection started with Shift over a program that uses the mouse stays a selection until the button is released, also when Shift is let go first.
- Output that follows a program's flood of keyboard-mode changes no longer waits for the program's next output to appear.
- Broadcast: the word shortcuts (Ctrl+Left/Right/Backspace/Delete) reach a full-screen program in another pane (vim) as the key itself, not as readline sequences that made vim leave insert mode and start a delete.
- Broadcast input line: Enter while no pane receives the input (all left out or disconnected) keeps the text in the line and says so instead of emptying it.
- Wayland: a window opened by a later start and each toggle that focuses the dropdown no longer leave a small connection object behind for the rest of the run.
- Rules: a rule that suggests a snippet which cannot be used (its own placeholders, a line break, a placeholder in quotes, renamed or deleted) shows a notice with the reason instead of doing nothing. The snippet name is found in any case, and the dry run builds the snippet like a command and says why it would fail.
- Tunnels: a bad value from `tunnels.toml` (port out of range, wrong kind, a key twice) can be fixed on the settings page by typing in the field or choosing the kind.
- Settings: a choice of a later version (for example `cursor_shape = "hollow"`) makes the next save back up `config.toml` first, as documented.
- Plugins: an install that fails (for example on a full disk) no longer removes the installed version's token and saved settings; they go only once a new version that does not keep them is in place. Saving a plugin token no longer loses the one saved before when the keyring cannot store the new one.
- Daily chores count the time the computer was suspended: "Check for plugin updates once a day", the Patina update check and the clean-up of old evidence logs ("Delete evidence logs after") run once a calendar day on a laptop that sleeps at night, not once per 24 hours awake. The clean-up also runs when no other background chore is active.
- Texts for exactly one item use the singular, in English and German: "Too long: at most 1 character." in plugin settings, "1 tunnel/snippet/rule/layout was not saved", "Output without command marks (1 line)", "0 of 1 pane" in the input bar and broadcast menu, "Could not start the pane." and "Could not start 1 of 3 panes.", and "0 of 1 SSH tunnel active".
- Release builds: the example plugins of the official plugin repository are built from a clean tree, without a cache from earlier runs.

### Security

- Links: "Open anyway?" also asks when a symbol or invisible text sits right next to the host the link text shows ("paypal.com™", "→paypal.com", "paypal.com…"). Text drawn in its own background colour now counts as blank, like hidden text (SGR 8): the search does not find it and it ends a plain address, so what opens is what is shown.
- Plugins: installing an update, a replacement or an import of a plugin you switched off no longer switches it back on. A new plugin still starts switched on.
- Evidence logs: an image (sixel, iTerm2) or another escape string longer than 64 KiB, such as clipboard data, no longer lands in the log as text; like the screen, the log shows nothing of it.

## [1.0.0] - 2026-12-26

### Highlights

- Stable file formats: what 1.0 writes (settings, host lists, snippets, layouts, rules, tunnels, exports, evidence logs) stays readable by every 1.x; files since 0.2.0 are read, with a copy kept before a file moves to the new format.
- Checked against real programs: vttest, tmux, screen, vim, neovim, htop, btop, less, mc, nano and fzf run against Patina in CI, and every deliberate deviation is documented.
- Kitty keyboard protocol for programs that ask for it (Neovim, Helix, fish 4 …): Tab and Ctrl+I, Enter and Shift+Enter are told apart. Programs that do not ask get exactly the keys they got before.
- Emoji and wide characters fit their cells and come in colour from your emoji font; ligatures can be switched on; the packages bring an optional terminfo entry `patina`.
- Patina starts without a usable graphics driver (it draws in software by itself and says so), and after a crash a bar offers to bring back the tabs and panes of the last session (layout, folders, hosts; never output).
- A pane limit keeps a huge host list, layout or session from using up the system's open files; a refused pane gets a notice instead of failing later.
- Hardened for 1.0: the evidence log export shows only redacted text, output values never become options of a rule's command, multi-line plugin snippets ask first, and the live host check sees through `xargs` and `find -exec`.
- The documentation is a handbook with first steps, panes and tabs, an FAQ and a search, online at https://chrweiss123.github.io/patina/docs/.

### Added

- Kitty keyboard protocol (progressive enhancement): a program that asks for it gets every key with its modifiers unambiguously, key releases and the other flags it asked for; each pane gets the encoding its own program asked for. On by default; Settings → Terminal → Advanced → Kitty keyboard protocol (`[terminal] kitty_keyboard`) switches it off for all programs at once. Keys still held when the window loses the focus are released for the programs that asked for releases. Caps Lock and Num Lock are never reported.
- Ligatures (Settings → Appearance → Ligatures, `[appearance] ligatures`; off by default): `=>`, `==`, `<=`, `>=` and `===` become one symbol where the font has it (`->` and `!=` stay two characters); the pair under the cursor is always drawn as two characters.
- terminfo entry `patina` in every package (deb, rpm, Arch, tarball), optional: TERM stays `xterm-256color`. It adds true colour for tmux, underline styles (drawn as one plain underline) and synchronized output, and leaves out what Patina does not do (OSC 52, left and right margins, the visual bell). Patina never installs it on other hosts. See `docs/compatibility.md`.
- Software rendering: without a usable graphics driver Patina draws in software by itself and says so in a notice. Settings → Appearance → Advanced → Software rendering (`[appearance] software_rendering`, after a restart) always draws in software. If a start never drew its first picture (a driver that hung or crashed), the next start draws in software once and says so.
- Restore after a crash: if Patina did not end cleanly last time, a bar offers to bring back the tabs and panes of that session (host panes disconnected, no output) when the session did not come back by itself (restore off, or a start layout). The Patina that owns the session keeps a run marker (`running`) and, while restore is off, `recovery.json` in its state folder; both are removed on a clean exit.
- Pane limit: at most 256 panes in all; panes with a running program (and the consoles of running tunnels) also stay within the open-file limit, about (limit − 256) / 14, so 54 with the usual 1024. Disconnected host panes count only against the 256, so a restored session brings all its host panes back. New tabs, splits, host groups, layouts, restored sessions, connects and tunnels beyond the limit are refused with a notice; a shell that cannot start gives a notice with the reason.
- When a restored session could not start every pane, `session.json` is copied to `session.json.bak` before it is saved again, with a notice; an existing `.bak` with other content is never replaced (then `session.json` is not changed while Patina runs).
- Format versions: `version = 1` at the top of `hosts.toml`, `snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`, `plugin-repos.toml`, plugin rights, trusted plugin keys and plugin origins, `format_version = 1` in plugin settings. Colour scheme files may have one.
- Before Patina saves a file of an older format for the first time, it keeps the old file as `<file>.format-<N>.bak` next to it (mode 600, never overwritten, never deleted by Patina) and says so in the notice bar. When all nine backup names of a file are taken, the save is refused and the notice says so.
- A file from a newer Patina is reported ("… is from a newer Patina (format N); what this version does not know is ignored"; for `hosts.toml` on Settings → Hosts) and copied to `<file>.bak` before it is rewritten. Plugin files of a newer or unreadable format get the same `.bak`; an earlier `.bak` with other content is never replaced, the save is refused until it is moved away.
- The documentation is a handbook: the pages of `docs/` as one book with a table of contents, search and new pages – First steps, Panes and tabs, FAQ, Compatibility (TERM and terminfo, tested programs, the conformance tests and every deliberate deviation) and Files and formats (every file Patina keeps, its format version, what is stable from 1.0, how formats change and how to go back). It is published with this release at https://chrweiss123.github.io/patina/docs/ (the plugin documentation stays at its address below it) and stays readable on GitHub and in `/usr/share/doc/patina/docs/`.
- Test files written by every Patina version since 0.2.0 (`testdata/formats/`): each build checks that they are read without a notice and migrated once with a backup; the files 1.0 writes are pinned.
- `RELEASING.md`: a checklist for 1.0 (version, tests, migration, documentation, signatures, package sources, announcement text).
- CI: a conformance job (vttest compared with tmux, answers to queries, character widths against glibc, a checklist of tmux, screen, vim, neovim, htop, btop, less, mc, nano and fzf, the terminfo entry with tic, tput and tmux, the kitty keyboard protocol from a program's side, emoji and CJK drawn from a fallback font inside their cells).
- CI: the perf job checks fixed targets besides the comparison with releases: start to first frame ≤ 150 ms, idle CPU, memory, key press to frame (median ≤ 40 ms, p90 ≤ 80 ms), throughput (`seq` of 2 M lines ≤ 2 s, `cat` of 64 MiB ≤ 8 s, `yes | head -n 5000000` ≤ 6 s) and memory per pane with a full scrollback ≤ 48 MiB, plus the software rendering fallback and the crash leftovers. An opt-in profile job records where the time goes.
- CI: stress scenarios for a full 100 000-line scrollback in four panes and for the pane limit; a soak test of three hours of simulated use (weekly and on demand) that fails on a steady climb of memory or leaked files, threads or processes; fuzz targets `kitty_keys` and `run_marker`; the documentation job builds the handbook and the plugin book into one site and checks every link and anchor.

### Changed

- Emoji and wide characters fit their cells: a glyph wider than its cells is drawn slightly smaller.
- During a flood of output (`cat` of a big file, `yes`) a pane's picture is rebuilt at most once per 16 ms frame instead of on every wake-up; the first output after a quiet moment is still drawn at once, and key latency is unchanged.
- Every TOML file Patina writes gains a `version = 1` line (plugin settings `format_version = 1`). Patina 0.13 and older report it as an unknown setting and keep a `.bak` before they rewrite the file (see "Going back to an older version" in `docs/formats.md`).
- With "On start: start layout", the session no longer keeps the start layout's tabs, so a restore after a crash does not open them twice.
- Release candidates (`X.Y.Z-rc.N`) can be built and tagged: their packages carry `X.Y.Z~rc.N` (deb, rpm) and `X.Y.Zrc.N` (Arch), which sort before the release, so the release updates them. A candidate may be shown on GitHub as a pre-release with notes only; it is never signed with the release key, never in the package repositories or the AUR, and "Latest" stays on the last plain release.
- An installed release candidate is offered the release by the update check, and plugins that need that release (`min_patina`) run on it.
- Links in `docs/` that pointed outside the folder (README, SECURITY.md, CHANGELOG, THIRDPARTY, the repository key) now use their GitHub addresses, so they work in the handbook too.

### Fixed

- A program pushing thousands of keyboard modes could end the pane (a crash in the terminal core); pushes beyond 256 per screen are now undone before the core sees them.
- Emoji are drawn in colour from an installed colour emoji font (Noto Color Emoji, Twemoji or JoyPixels) also where DejaVu Sans has a plain version of them (😀).
- A FIFO or a link named `<file>.bak` next to a settings file no longer hangs Patina on the next save; a link there is never read, only replaced.
- Output logs of Patina 0.6 and 0.7 (times in UTC) show their start and end times again in the log list and in exports.
- The configuration page documents every setting of `config.toml` (the extras and three meter settings were missing), and the menu entry `New tab: <profile>` is no longer hidden on GitHub in the profiles and known limits pages.
- Export & import: Import does exactly what its preview showed; if settings, snippets, layouts or host lists changed since the file was loaded so that the result would differ, nothing is imported, the preview is made again and you import once more.
- "Copy block as evidence" of a very long output: the output is cut so the whole block fits the clipboard; before, it said "only the first 10 MB were copied" and at the same time that nothing was copied.
- Input editor: the bracket or quote that pairs with the one at the cursor is marked in the accent colour only; before, the bold mark could spread over the rest of the word (`"ok`) and miss the closing quote.
- Input editor: the note beside the field while it waits (password prompt, normal input) is no longer cut in half at the bottom of a one-line bar: it uses two tighter lines when they fit, otherwise one line, with the whole text in its tooltip.
- Settings search: each hit shows the option on one line and where it is below it, so long options (German above all) no longer run into the page name.
- Input editor: no frozen text cursor in the dimmed field while a program asks for a password or the field otherwise does not take the keys; the field's text keeps the same distance from its left edge as the terminal's text from the pane's edge; the Ctrl+R list no longer shows "Enter or Tab takes it, Esc closes." under "No matching suggestion.".
- Settings → Extras → Context menu: the "Pane menu" and "Command block menu" headings have room above them, and the notes under an entry line up with its label.
- German: menu entries with "…" all have the space before it ("Hostliste öffnen …", "Snippets …", "Tab als Layout speichern …"); the settings search field says "Einstellungen suchen".
- "What's new" also works after an update from a release candidate: from one candidate to the next (it showed nothing) and from a candidate to 1.0.0.
- Evidence log export: the headings "What" and "Format" stand on one line.
- Texts for exactly one entry use the singular, in English and German: "1 place redacted" in the evidence log export header, the status line below its preview and the "Copy block as evidence" message, "1 list marked “Only on this device” is left out.", "Fetched …, 1 plugin", the export and import notices about snippets, rules, layouts, tunnels, saved broadcast selections, profiles and colour scheme files, "1 host was skipped …", "1 line of the log could not be read.", "1 window" in the layout list, and the plugin repository output of `patina --plugin-tool`.
- Changing, removing or resetting a shortcut on the Keyboard shortcuts page no longer deletes `[keys]` entries of actions a later version added; "Reset all" keeps them too.
- Meter items, meter thresholds and redaction categories this version does not know (written by a later version) are no longer lost silently: the next save backs `config.toml` up to `config.toml.bak` first.
- The shortcut overview (F1) in German also finds a row by its English key text, as the handbook writes it ("ctrl+shift+k").
- Import: "Import" now also stops when an entry was added or deleted on this device after the preview was shown and the preview would have listed it differently (especially in "Replace" mode), so an import never removes or brings back what the preview did not show.
- Host lists: a name that differs from another list's name only in case counts as taken ("A list named … already exists"), and an imported shared list "prod" no longer slips in next to a list "Prod" marked "Only on this device" here.
- Renaming a host list carries the new name into the snippets offered for that list (as renaming a profile does).
- Own redaction patterns that cannot be used (look-around, backreferences) are no longer skipped silently: a notice says so when the settings are loaded, in the export view and when evidence is copied.
- Plugins: switching one plugin off or on while its `grants.toml` cannot be written no longer shows "off" while the plugin keeps running; the switch keeps its state and a notice says "could not be switched off/on" with the reason.
- With two windows, a command that ends or starts in a pane with the input editor no longer takes the keyboard focus from the text field being typed in in the other window.
- Text that shows again after an image over it was deleted or evicted is copied, found by search and detected as a link again (it read as blanks before).
- "Cancel" in the quit question with running SSH tunnels no longer replaces an ended host pane or a starting tunnel console with a local shell; only an ended local shell gets a new one.
- A shell restarted in a protected tab stays in the broadcast it took part in (and keeps its exclusion); the tab's input line keeps reaching it.
- Confirming "close this pane" in a protected tab asks the protected question when the tab's other panes ended while the question was open, instead of closing the tab.
- A session whose only window was the hidden dropdown no longer makes every start fail ("Could not start shell") when its tabs fill the pane limit.
- Export page: "Never exported" now names software rendering.
- Handbook: the "Advanced" table lists the evidence log folder and the delete-after setting, middle click does not close pinned tabs, and Tab and the arrow keys while capturing a shortcut are described correctly; the plugin settings pages say that an update signed with another key, or an unsigned update of a signed plugin, starts the saved settings from the defaults.

### Security

- Evidence log export: the list of commands to choose from showed them unredacted (e.g. `export API_TOKEN=ghp_…`) even with "Tokens and passwords" ticked; the exported file was redacted. Every text of the export view (preview, commands to choose, the log's name in the title) now comes from the export's own redaction with the categories ticked, placeholders such as `[SECRET]` or `[HOST-1]` are marked in the redaction colour, and while a newly ticked category is applied the list shows "…", never the less redacted text. A log named after its host shows `log-<time>.log` in the title when host names are ticked, as the saved file is named.
- Rules: a value from the output that starts with a dash (for example `-oProxyCommand=…` for `ssh {{g1}}`) no longer builds a command; quoting alone kept it an option of the command. A notice says why, and so does the dry run in the rule form.
- A plugin's snippet whose text holds a line break is no longer inserted unseen: it first shows the whole text and asks, in any pane, because a shell without bracketed paste would run each line at once. One-line plugin snippets are inserted at once, as before, and never press Enter. With the input editor on, it asks the same way; one-line plugin snippets go into the field.
- The live host check before dangerous commands also looks through command runners and substitutions. It now sees commands run through `xargs`, `find -exec`/`-execdir`/`-ok`/`-okdir`, `timeout`, `pkexec`, `setsid`, `ionice`, `stdbuf`, `chrt`, `taskset`, `flock`, `unbuffer`, `busybox` and `watch`, and `$(…)` or backquotes inside double quotes (`ls | xargs rm -rf`, `echo "$(reboot)"`).
- Paste confirmation in a broadcast: "Paste" sends only to the panes the question named; if one of them left the broadcast while the question was open, nothing is sent (as for the live host confirmation). Before, it went to whatever panes were targets at the click.
- Kitty keyboard protocol: the live host check, paste protection, broadcast and each pane's line buffer keep reading the classic key bytes, whatever a program asked for. A key the classic encoding reads as another one (Ctrl+С or Ctrl+Ь on a Cyrillic layout) never clears or submits the checked line. The key of a Patina shortcut, menu or dialog never reaches a program; one that asked for all keys as escape codes can see the shortcut's modifier keys. Held keys are tracked in memory only, never stored.
- Evidence redaction: the body of a private key is now redacted also when a tool put a prefix before each line (`cat -n`, `bat`, `grep -n`, `docker compose logs`, a diff).
- Markdown evidence exports and copied blocks escape the header and context values (pane, hosts, users), so a pane title set by a remote program cannot add links or images.
- The keyboard-mode stack is capped at 256 per screen, so a program cannot crash the pane through the terminal core's limit; the added pops are never written into an evidence log.
- Crash recovery files (`running`, `recovery.json`) have mode 600 and hold no output, commands or credentials. Only the Patina that holds the session lock writes them; they are read bounded and never through a link, and a clean exit removes them only while they are that Patina's own. Restored host panes never connect by themselves.
- Software rendering sets `ICED_BACKEND` in Patina's own process only; programs in the panes get your original value back, and a value you set is never changed.
- The pane limit keeps a huge host list, layout or session file from using up the open files; Patina never raises the limit of open files.
- Format backups (`.format-<N>.bak`, the `.bak` of newer files, `session.json.bak`) have mode 600 and are never written through a link. They are created as new files, never overwritten, never exported and never deleted by Patina. The admin policy is never written or migrated.
- A release candidate is never signed with the release key, released, put into the package repositories or the AUR. An installed candidate is offered only plain releases, checked exactly as before.
- Evidence log export: "Show original briefly" ("Original kurz anzeigen") shows the original only while it is held (mouse until let go or left; Space/Enter until the key is let go or another key); off whenever the export opens, never saved, and it never changes what is copied or saved.
- Snippet preview: invisible characters that are sent (zero-width spaces, direction marks) show as "�" instead of being left out, so the preview never looks cleaner than what is sent.
- Evidence redaction: an IPv6 address next to a colon (`64 bytes from 2001:db8::1: icmp_seq=1`) is now redacted.
- The clean-up of old evidence logs deletes only files that start with an evidence log's first line (or are empty), never another file that merely has a log's name.
- The import preview marks "Delete evidence logs after" (`recording.keep_days`) as "Check".

## [0.13.0] - 2026-12-26

### Highlights

- Evidence log per pane (**Ctrl+Shift+Alt+L**): the commands with exit code and duration, their output and the host, every line with its time in UTC – never your keystrokes. It takes the place of "Record output".
- Search your evidence logs by text, host and period, and export a whole log or chosen commands as Markdown or text, with IP addresses, host and user names, tokens and passwords redacted.
- Input editor (**Ctrl+Shift+J**, off by default): a text field for the command line with mouse, selection, several lines, shell colours, suggestions and a history per host.
- The input editor steps aside for full-screen programs and password prompts, and what it sends goes through the same checks as typed keys.
- A tidier context menu: entries for things you have not set up are left out, and you can hide any entry you never use.
- Settings: a search field (**Ctrl+F** while the settings are open) finds every option, and rarely needed options wait in a closed "Advanced" block.
- The system policy can switch evidence logs off and keep the input history off the disk.

### Added

- Evidence log: "Start evidence log" in the pane's context menu, **Ctrl+Shift+Alt+L** (`toggle_evidence_log`) or the command palette; a REC pill on the pane stops it. With the shell integration each command is taken from the screen with its exit code and duration; without it every output line is kept and `user@host` prompts update the host and user. Full-screen programs leave one note; the input after a password prompt that a remote host echoes is left out, with a note.
- The log format "Patina evidence log 1": plain text, one record per line with a UTC timestamp in milliseconds (`$` command, `|` output, `=` exit code and duration, `@` host, user and pane changes, `!` notes), files of mode 600 in the private log folder. See `docs/evidence-log.md`.
- Start automatically for hosts (Settings → Terminal → Evidence log, `[recording] auto_hosts`): host patterns as for live hosts; once per session, and not again after you stopped it. Off by default.
- "Evidence logs…" (command palette, or "Show evidence logs…" in Settings → Terminal): the logs in the folder, newest first, with search by text and host and a period (24 hours, 7 or 30 days, or days in UTC). Open shows a log in a new pane (`$EDITOR` or `less`) from a temporary copy.
- Export of a log or of chosen commands: Markdown (a header with host, user, pane, UTC period and Patina version; one heading and code block per command) or text, optionally with the time on every line, with a preview; to the clipboard (up to 10 MB) or to a new file (mode 600) in the log folder. The header names only the hosts and users of the chosen commands.
- Redaction for exports: IP addresses, host names, user names, tokens and passwords (assignments such as `DB_PASSWORD=` or `"password": "…"`, `--token` and `--secret`, `sshpass -p`, `curl -u user:pass`, `Authorization`/`Bearer`, passwords in URLs, typical API tokens, password hashes, private key blocks), e-mail addresses and own regular expressions (at most 16), replaced by numbered placeholders such as `[HOST-1]` or `[SECRET]`. What is ticked by default: Settings → Terminal → Evidence log (`[recording] redact`, `redact_patterns`; tokens and passwords by default).
- "Copy block as evidence" in the command block menu and the palette: the command and its output as Markdown with a short header naming the host and user of the block's own prompt, redacted with the default choice.
- Input editor per pane: **Ctrl+Shift+J** (`toggle_editor`), "Turn on the input editor" in the pane's context menu or "Toggle input editor" in the command palette; for new panes Settings → Terminal → Input editor (`[editor] enabled`). Not in the consoles of SSH tunnels.
- The field takes the keys only at a recognised prompt (shell integration or a `user@host` prompt). It waits, with a note, while a full-screen program runs, at a password prompt, while the shell's line already holds text, and after Esc (normal input until the next prompt).
- Keys in the field: Enter sends, Shift+Enter adds a line, Tab takes a suggestion (or hands the line to the shell's completion), Up and Down go through the host's history, Ctrl+R lists history and snippets, Esc gives the keys back to the terminal; Ctrl+C clears the field, Ctrl+D on an empty field goes to the shell. The shortcut overview lists them as fixed keys.
- Suggestions: the newest matching command of the host (or a snippet that fits the pane) grey after the cursor; Ctrl+R opens a list matched loosely as you type. A snippet picked there only fills the field (Settings → Terminal: "Show suggestions while typing", `[editor] suggestions`).
- Input history per host (`input-history.json` in the state folder, at most 1000 commands per host by default, 10 to 10000): kept on disk, for this session only or off (`[editor] history`, `history_max`). Delete one host's history or all of it in the settings, or the focused host's from the palette.
- Shell colours in the field (commands, options, strings, variables, operators, comments), the bracket or quote pairing with the one at the cursor in bold, and a mark and pill for an unclosed quote or bracket. On a live host a red pill says before Enter that the text matches a dangerous command; the confirmation itself still comes at Enter.
- Context menu: any entry but "Settings" can be hidden in Settings → Extras → Context menu (`[menu] hidden`); a hidden action stays in the command palette and on its shortcut. "Show all again" brings every entry back. "Plugin commands…" appears while a plugin offers commands.
- Command palette: "Exclude from or include in broadcast" for the focused pane and "Copy command and output" for a command block, so every menu action is also in the palette.
- Settings search: a field at the top of the sidebar (**Ctrl+F** while the settings are open) finds options by their English or German label and a few extra words; a hit opens its page, opens the "Advanced" block if needed and highlights the row. Only Patina's own texts are searched.
- System policy: `[recording] enabled = false` switches evidence logs off (no start by hand or automatically; logs written before stay readable), and `[input_editor] history = "file" | "memory" | "off"` limits the input history. Settings → Policy and `patina --check-policy` show them.
- Export and import carry the evidence log and input editor settings; the preview marks the hosts for automatic logs, the redaction choice and patterns and the input history setting "Check".
- Documentation: `docs/evidence-log.md` and `docs/input-editor.md`, and the pages on settings, the configuration file, the context menu, shortcuts and the system policy cover the new parts.
- CI: fuzz targets `evidence_log` (log files, the framer, the export), `redact` and `editor_input` (submit text, history file, colours, suggestions, key mapping).

### Changed

- "Record output" is now the evidence log: the files have a timestamp on every line and record commands, exit codes and the host. Logs of earlier versions stay in the folder and can still be listed, read and exported ("Older format"); Export → Text without "Time on every line" gives a plain transcript.
- Keyboard shortcuts: **Ctrl+Shift+Alt+L** is the default of the new `toggle_evidence_log` and **Ctrl+Shift+J** of the new `toggle_editor`. A configuration that gives either to another action keeps it.
- Context menu: entries for things not set up are left out: "Snippets…" without snippets, "SSH tunnels…" without tunnels, "Create rule from this block" without rules (as before for broadcast and the copy extras).
- Settings: rarely needed options moved into a closed "Advanced" block at the end of their page (closed at every opening; its header shows how many differ from the default), among them the evidence log's folder and "Delete evidence logs after". Rows the system policy holds and security-relevant options always stay visible.
- Settings → Rules: the hints of an empty rule list and of the dry run point to "Command block: create rule" in the command palette, since the block menu leaves that entry out while there is no rule.

### Security

- Evidence logs never hold keystrokes. They are fed only by the pane's output and the shell-integration marks, and the command text comes from the screen, never from typed keys, pastes, snippets, the broadcast input or the input editor. `patina.log` never gets log paths, hosts or content.
- Logs, exports and the viewer's temporary copy have mode 600, are opened without following links and never overwrite a file; reading is bounded (64 MiB per log, 1 GB per search). Redaction works on the export only, with the rules' linear regular expression engine; the log file is never changed after it was written.
- The input editor sends nothing without Enter and never takes the keys in full-screen programs or at password prompts; its text takes the path of typed input (live host confirmation checked with the editor's own text, the question before text reaches several panes, paste cleaning into the field), and control characters never reach a pane.
- The input history is a file of mode 600 in a folder of mode 700 (at most 2 MiB, read without following links) and is not part of an export. Input at password prompts, commands with a line starting with a space and commands with control characters are never kept.
- The strictest settings of the system policy (a file that cannot be read) now also mean no input history and no evidence logs.

## [0.12.0] - 2026-12-25

### Highlights

- Plugins can have settings fields (text, number, switch, choice, list and secret tokens) on a page of their own for each plugin; an update keeps the values.
- Settings → Plugins shows each plugin as a tile with where it came from, its signature, state and rights; Remove can also delete its settings and tokens.
- Plugin repositories: install and update signed plugins from the official repository or your own, always through the review and with a pinned key. Patina only contacts them when you ask.
- SSH tunnels (Settings → Tunnels): local, SOCKS and remote port forwards with jump hosts, started and stopped only by a click from the header bar, the command palette or the pane menu.
- When the network or a VPN goes away, tunnels and ssh panes are marked with **Reconnect**; nothing reconnects by itself.
- The system policy can also govern plugin repositories (`[plugin_repos]`) and tunnels (`[tunnels]`).
- Plugin documentation for authors on the web, with a tutorial and references, and `patina --plugin-tool` to pack, sign and publish plugins and repositories.
- A shorter README with screenshots; the detailed documentation is in `docs/`, one page per topic, and comes with the packages.

### Added

- Settings fields for plugins (`[[setting]]` in the manifest, API 2): text, number, switch, choice, list and secret, at most 16 (3 of them secret). The plugin's page has a control for each field, checked as you type, with Save, Cancel and Reset to defaults; Enter in a field saves. A saved value that is no longer valid falls back to the default with a note on the page.
- The values are saved in `~/.config/patina/plugin-settings/<plugin>.toml`, outside the plugin's folder, so an update keeps them; they are not part of an export. Every request of the plugin carries them in `settings`; secret fields never appear there.
- Secret settings fields are tokens in the system keyring, each in a slot of its own (`<plugin>/<field>`). A request can carry one (`"secret": "<key>"`) like the `[secret]` token; an update keeps or removes each one by itself, and the review lists every token and says whether it stays.
- Every plugin has a page of its own ("Settings…" on its tile): its settings and tokens, what it may do (rights, servers, channels) and About (source, signing key, folder).
- `patina --check-plugin` lists the settings fields and calls the plugin with their defaults.
- Plugin SDK 0.4: `Request::setting_text`, `setting_number`, `setting_switch`, `setting_list` and `Fetch::secret_named`. Patina 0.11 and older refuse a manifest with `[[setting]]`.
- Plugin repositories: signed lists of plugins on a web server (HTTPS, for example GitHub Pages). "Available plugins" lists the plugins of the enabled repositories with search and a repository filter; Install, Update (from the repository a plugin came from) or Replace, always through the review, which names the repository and lists the changes of an update (new rights, servers, channels and token fields, and what it no longer asks for).
- An update signed with the installed version's key keeps the rights the installed version had and still asks for; new sensitive rights and servers start off. Tiles show "Update to X" when the plugin's repository has a newer version.
- "Repositories": the official one, those of the system policy and your own, with their state, a switch and Remove. Patina contacts them only on Fetch, Check, Install, Update or Replace, or with "Check for plugin updates once a day" (off by default; it fetches only the lists and tells you). "Add repository…" checks the repository, shows its key to compare and pins it. Each repository request is a line in the Activity log.
- The official repository "Patina examples" at `https://chrweiss123.github.io/patina/plugins/` holds the example plugins, signed with the release key and published with every release; it can be switched off.
- `patina --plugin-tool` for plugin authors: `pack`, `sign`, `index` and `verify` plugins and repositories with the checks Patina applies when it installs (offline; signing with minisign).
- Plugin documentation for authors at `https://chrweiss123.github.io/patina/docs/plugins/`: how plugins work and the security model, a tutorial "Your first plugin in 15 minutes", references for the manifest, rights, calls, network, secrets, channels, rules, settings fields and limits, testing, signing, your own plugin repository with a GitHub Pages template, a security checklist, the annotated example plugins and the API reference of the SDK. Settings → Plugins has a "Plugin documentation" row that opens it.
- SSH tunnels (Settings → Tunnels): local (`-L`), SOCKS (`-D`) and remote (`-R`) port forwards with user, SSH port, jump hosts (`-J`), listen address and target; the host can be picked from your host lists. Remote tunnels always show a warning, listen addresses other than 127.0.0.1 and ::1 a note. Saved in `tunnels.toml`.
- Tunnels start and stop only on a click: the "Tunnels" pill in the header bar opens their list (state, reason, Start, Stop, Console, Reconnect), the command palette has "SSH tunnels…" and Start, Stop and Reconnect for each tunnel, and the pane menu has "SSH tunnels…" for the pane's host. A small console pane takes passwords, one-time codes and host keys, and hides itself once the tunnel is active.
- A local tunnel shows "Active" only once its port listens. Failed tunnels say why (port in use, login refused, host key, host not found or not reachable, remote port refused, connection lost). Quitting Patina stops all tunnels and asks first while one runs.
- Connection loss: when the network or a VPN goes away, running tunnels and ssh panes are marked with **Reconnect** (in the tunnel list and the bar of the pane), and one notice says so. Nothing reconnects by itself.
- System policy: `[plugin_repos]` (`enabled`, `official`, `user_repos`, `allowed_keys`) and `[[plugin_repo]]` (repositories every user gets), and `[tunnels]` (`enabled`, `allowed_kinds`, `loopback_only`; the strictest settings allow no tunnels). Settings → Policy and `patina --check-policy` show them.
- Export and import carry the SSH tunnels as an area of their own. Tunnels through hosts that are kept only on this device are left out, and imported tunnels never start by themselves.
- Documentation: `docs/tunnels.md`, and the pages on plugins, the system policy, settings, export and import, and security cover plugin settings, repositories and tunnels.
- GitHub releases get a description made from this changelog: the highlights, security entries and changes, how to install and verify the files, and a link to the full changelog. The releases 0.2.0 to 0.11.0 got their descriptions the same way.
- "What's new" shows a version's highlights first (the new optional changelog part "Highlights"), written for 0.6.0, 0.6.1 and 0.8.0 to 0.11.0.
- CI: fuzz targets for plugin settings, repository lists and `tunnels.toml`; tunnel tests with a fake ssh; the job `plugin-docs` builds and link-checks the plugin documentation (pinned mdBook 0.5.4) and the SDK's API reference; a tag without a changelog section fails before anything is signed or published; `RELEASING.md` describes how a release is made and checked.

### Changed

- Settings → Plugins shows the installed plugins as tiles, two to a row: monogram, name, version and author, switch, where it came from (File, Imported, Official, a repository's name), Signed or Unsigned, its state, its rights and "Powerful plugin". Up and Down walk the tiles; Tab reaches every control. The plugin's own page replaces the details below the list.
- "Remove" asks on the tile, with "Also delete its settings" and "Also delete its saved tokens" (both ticked at first). A plugin the system policy does not allow is greyed out on its tile and can still be removed.
- Patina writes `origin.toml` into a plugin's folder at install; plugins installed before 0.12 count as installed from a file.
- Export files with SSH tunnels use format 3, which older versions of Patina cannot read; an export without tunnels keeps the older format.
- The example plugins alarm-feed and alarm-hint (0.2.0) have settings fields; send-selection (0.2.0) uses plugin API 2 and asks which pane it types into.
- The README is a short introduction with screenshots: what Patina is, why, how to install it, the first shortcuts and an overview of the features. The detailed documentation moved into `docs/`, one page per topic with an index (`docs/README.md`); the packages install it under `/usr/share/doc/patina/docs/`.
- The Policy page of the settings names the installed guide (`/usr/share/doc/patina/docs/policy.md`) and its web address; the hint of the dropdown window says where GNOME keeps custom keyboard shortcuts.
- The package repository page links to the official plugin repository and the plugin documentation.
- CI: the example plugins are packed, signed, indexed and verified with `patina --plugin-tool`; every relative link and anchor of the README, `SECURITY.md`, `RELEASING.md`, `ROADMAP.md` and `docs/` is checked.

### Fixed

- Plugins: an update no longer turns low-risk rights back on that you had revoked for the installed version.
- With many tabs open while automatic runs are active, tab titles, dragging tabs and scrolling to the active tab take the "Automatic active" pill into account.

### Security

- Secret settings fields go only to that field's servers, in its header, and are replaced with `•••` in every response, like the `[secret]` token; the plugin never sees them. The settings file has mode 600, is never written through a link, and its values are dropped when a plugin of the same name comes with another signing key.
- Settings field patterns are checked like rule patterns, so a pattern cannot escape its anchors.
- Plugin repositories are pinned to their key: a list signed with another key or older than the last one blocks the repository, and a bad signature is not used. Every plugin file is checked against its entry (size, SHA-256, signature and key, manifest) before anything is written; plugins from repositories must be signed, an update is offered only when it is signed with the installed plugin's key, and no downgrade is installed.
- Repository requests use HTTPS only and follow no redirects. The `[plugin_repos]` part of the system policy is checked again before every request (`allowed_servers` does not apply to them).
- The repository cache is verified with the pinned key on every read, opened without following links and tied to the repository's address and key.
- SSH tunnels run `ssh` directly, never through a shell. Every value from `tunnels.toml` is checked (no spaces, quotes or shell characters, no leading `-`, an IPv6 address only as the last jump host), the host is the last argument after `--`, a line that cannot be read refuses its tunnel, and the policy is checked again at every start.
- Tunnel consoles never join a broadcast, cannot be recorded, are not reachable for plugins (not even with `screen.read`) and rules, and are not saved in sessions or layouts.

## [0.11.0] - 2026-12-25

### Highlights

- Rules: when a command's output or exit code, an ssh connection or plugin data matches, Patina shows a notice, marks the block, suggests a command or runs one after asking.
- Settings → Rules with a form instead of TOML, a dry run against a command block and "Create rule from this block".
- Automatic runs only for allow-listed commands: off by default, never on live hosts or into a broadcast, with limits and an emergency stop (**Ctrl+Shift+Z**).
- Plugins can suggest rules (`rule.suggest`) and receive rule events (`rule.events`); plugin SDK 0.3.0.
- System policy for administrators: `/etc/patina/policy.toml` can restrict plugins, their rights and servers, automatic runs and the updater; Settings → Policy shows what applies.
- `patina --check-policy [FILE]` checks the policy or a draft before it goes to `/etc`.

### Added

- Rules: when something happens, Patina does one thing. A rule has a name, a switch, a trigger, an action and where it applies (all panes, local or ssh panes, host patterns, tab groups). Rules live in their own file `rules.toml`; a rule Patina cannot use is switched off with a clear message instead of breaking anything. Every matching rule acts.
- Triggers: text or a regular expression in the output of a command block when it ends (without the shell integration on estimated blocks), the end of a command (exit code equal, not equal or in a range, and a command pattern), an ssh pane to a host pattern opened, closed or failed, and new data in a plugin channel.
- Actions: show a notice, mark the block, pane or tab, show the host note, suggest a command or snippet (it goes into the command line and is never sent), run a command after asking, or hand the event to a plugin. The question names the command, the pane and the host and shows LIVE for live hosts; Cancel is the default, Run only works by a click or **Ctrl+Enter**, and the live host warning still follows.
- Placeholders: `{{host}}`, `{{user}}`, `{{exit}}`, `{{match}}`, `{{g1}}` … `{{g9}}` and named regex groups can be used in the commands of "suggest" and "run" only. Each value is quoted for the shell, cleaned of control characters, cut to 256 characters and highlighted in the question.
- Automatic runs: a rule may run its command without asking only if automatic runs are switched on (off by default), the rule allows it, the command stands word for word on the allow list (no placeholders), the pane is not a live host and is not part of a broadcast. This works in local and ssh panes.
- Emergency stop: while automatic runs are on, the header bar shows "Automatic active"; a click or **Ctrl+Shift+Z** pauses and resumes them.
- Limits for every rule: a cooldown per pane (10 s by default, at least 30 s for automatic rules), at most 6 actions per rule and pane in 10 minutes, at most 3 automatic runs per rule and pane and 20 in all in 10 minutes (then automatic runs pause on their own), and a loop guard: the output of a rule's own command does not trigger that rule again. Only one rule command per prompt: once a rule put a command into a pane, no other rule does until the next prompt.
- Settings → Rules (before Plugins): the list with switch, hits and last triggered, a form to create and edit rules instead of TOML, the switch for automatic runs (it asks first), the pause state and the allow list.
- Dry run: test a rule against a command block (the selected one, else the newest) and see the match, the placeholder values, the command it would build and whether it would ask or run, without doing anything.
- "Create rule from this block" in the block menu and the command palette: opens the form filled in from the block (selected text, failed exit code, program, ssh host) and runs the dry run on it.
- Rule log: time, rule, pane, host, action and result of each rule action, never any output; shown on the Rules page, with "Clear".
- Rules from plugins: a plugin with the new right `rule.suggest` can suggest up to 8 rules. Each one is accepted (optionally after review) or dismissed on the Rules page, keeps the plugin as its origin and never runs without asking. New right `rule.events`: a rule can hand its event to a plugin. Plugin SDK 0.3.0; the `hosts-list` example suggests a rule.
- Rules travel with export and import (Settings → Export & Import, area "Rules"). Commands added to the allow list are marked "Check" in the preview, and an import switches automatic runs off.
- System policy for administrators: `/etc/patina/policy.toml` can switch plugins off or allow only plugins with certain signing keys or names, never grant some rights (for example network or screen reading), limit the servers plugins may reach, forbid automatic runs, forbid rules from plugins and let the updater only announce updates (or not check at all). The policy wins over the user's settings; what it holds is greyed out with "Set by the system policy", and the new page Settings → Policy shows what applies. A commented example comes with the packages (`/usr/share/doc/patina/policy.example.toml`).
- `patina --check-policy [FILE]` shows what the system policy holds and every problem, or checks a draft before it goes to `/etc`.
- CI: fuzz targets for `rules.toml`, the placeholder quoting and the policy file, and the stress scenario `many_rules` (200 rules on a lot of output).

### Changed

- **Ctrl+Shift+Z** pauses and resumes automatic runs while they are on; otherwise it still goes to the program. If your configuration gives it to another action, that action keeps it.
- Export files with rules use format 2, which older versions of Patina cannot read; an export without rules stays format 1.
- The `hosts-list` example plugin uses plugin API 2 (version 0.2.0).

### Security

- Rules only ever come from you, or from a plugin's suggestion you accepted. Output alone never sends anything: suggestions are never sent, every run asks first, and only an allow-listed command without placeholders can run without asking, never on a live host or into a broadcast.
- Placeholders are refused where single quotes do not protect a value: inside other quotes, in arithmetic (`$(( ))`, `(( ))`, `$[ ]`), `[[ ]]`, `${ }`, array subscripts, the arguments of `let`, `declare`, `read`, `unset` and the like, after `test -v`/`printf -v` and `case`, and after `$( )`, backticks or `${ }` inside double quotes. A value that holds a backslash or a single quote (fish reads them differently) builds no command at all.
- Patterns run on a regular expression engine without backtracking, with size limits; each search stops after 25 ms and is logged as over budget.
- `rules.toml`, `rules.log` and `rule-suggestions` have mode 600 and are never written through a link. The rule log never holds output.
- The policy file is only used when it and its folders are owned by root and only root can write them; otherwise it is ignored with a notice. A file that cannot be read gives the strictest settings until it is fixed.

## [0.10.0] - 2026-12-25

### Highlights

- Command blocks: with the shell integration every command in a local bash, zsh or fish pane is a block with its output, duration and exit code, and a header to copy, save or run it again.
- In ssh sessions and other shells Patina estimates the command blocks from `user@host` prompts.
- **Shift+Alt+Up** and **Shift+Alt+Down** jump to the previous / next failed command.
- Shortcut overview: **F1** or **Ctrl+Shift+?** lists every shortcut, searchable by name or key.
- Reopen closed tabs and panes with **Ctrl+Shift+Alt+T**.
- Bookmarks in the scrollback (**Ctrl+Shift+K**, **Alt+PageUp**, **Alt+PageDown**); save the scrollback to a file or open it in `$EDITOR`.
- The self-update of the system packages has the installed `/usr/bin/patina` check the package again as root before it installs it.

### Added

- Command blocks: with the shell integration every command in a local bash, zsh or fish pane is a block with its command, output, start time, duration and exit code. A thin line separates the commands, a failed one gets a fine red mark in the margin left of the text. Pointing at a block shows a small header at the right of its prompt row ("14:03:07 · 3.4 s · exit 1", or "running since 14:03:07") with Copy output, Copy command and More…. A click on a block's mark or header selects it (verdigris mark, the header stays); typing into the pane clears the selection. Blocks grow with the scrollback and go with it; the limit of 1000 per pane is gone.
- **Shift+Alt+Up** and **Shift+Alt+Down** jump to the previous / next failed command. Ctrl+Shift+Up / Down (previous / next prompt) now also select the block they land on.
- Block actions in the header ("More…"), the block's context menu (also Shift+F10 or the Menu key on the selected block) and the command palette ("Command block: …", for the selected block, else the newest finished one): Copy output, Copy command, Copy as Markdown (now always offered for a block), Select output and Save output to file. The output goes into a new file `<pane>-output-<date-time>.txt` in the recording folder (**Settings, Terminal, Recording folder**, `[recording] folder`) and a notice shows its path. Entries for the output only appear for a block that has output.
- "Run again" in the block actions puts the command into its own pane's command line, also during a broadcast. It never presses Enter; the live host warning applies when you do. It is offered only while the shell waits with an empty command line, not over a full-screen program, not for commands of several lines and not when Patina cannot tell for sure where the command ends (a command recalled from the history next to a right prompt: copy it instead).
- Without the shell integration (ssh sessions, other shells) Patina estimates where commands start and end from `user@host` prompts and Enter, as long as **Settings, Terminal, Shell, Highlight user@host in the prompt** (`[terminal] highlight_user_host`) is on. Such blocks have a lighter, dashed line, their header says "estimated", and their exit code is unknown.
- Shortcut overview: **F1** or **Ctrl+Shift+?** opens a searchable list of every shortcut, your own and removed ones included, and of the fixed keys (Menu key, Escape, the search bar, host panes). Search by name or by key ("ctrl+shift+k", also in German); Enter runs the action.
- Reopen closed tabs and panes: **Ctrl+Shift+Alt+T** brings back the last tab or pane you closed, with its folder or ssh host, name and colour; host panes come back disconnected and connect with Enter. The palette lists the last 10. The tabs of a closed window come back one by one, first tab first. Panes whose program ended by itself are not remembered. The list is kept in memory only.
- "Save scrollback to a file" (palette and context menu) writes the pane's scrollback as a text file to the recording folder; the notice warns that it may hold sensitive data. "Open scrollback in a new pane" opens it in `$EDITOR`, or in `less` without one, in a new pane beside the current one; the temporary copy is deleted when that pane closes.
- Bookmarks in the scrollback: **Ctrl+Shift+K** sets or removes one on the line where the selection starts (else the top visible line when scrolled back, else the cursor line; from the context menu the line you right-clicked). **Alt+PageUp** and **Alt+PageDown** jump between them; without bookmarks these keys go to the program as before. The palette lists them with their text, jumps to one and removes them all. A bookmark is a thin copper bar at the right edge and goes with its line: when it leaves the history, after `clear`, a reset or a reflow, and when a host pane connects again. Main screen only.
- The new shortcuts can be changed in **Settings, Keyboard shortcuts** like all others and travel with an export and import; a combination you already use for something else stays yours.
- CI: a fuzz target for the shell integration's marks and the command blocks, the stress scenarios `many_blocks` (60 000 commands in a scrollback of 100 000 lines) and `many_bookmarks`, tests that your own bash, zsh and fish settings keep working with the shell integration in a temporary home, and an end-to-end test with the example plugins `alarm-feed` and `alarm-hint`. The smoke tests stop after 30 minutes.

### Changed

- **F1** now opens the shortcut overview outside full-screen programs; before, it always went to the program. Full-screen programs such as mc, htop and vim still get it.
- **Ctrl+Shift+?** now opens the shortcut overview; before, it sent DEL (0x7f) to the program, like Ctrl+?.
- Broadcast counts agree everywhere: the title bar, the input line and the broadcast menu count the panes the next input reaches. "Broadcast · 3 of 4" and "Send to 4 of 5 panes" only show when some panes are left out or ended, else "Broadcast · 5" and "Send to 5 panes"; "1 pane" instead of "1 panes".
- With the shell integration the output comparison of the broadcast input line takes a command's end from the shell's marks: such panes are done 0.2 s after the end instead of after 1.5 s of quiet.
- Texts cut with "…" (plugin texts, the VPN item, notices) no longer keep a blank before it.
- The self-update of the .deb, .rpm and Arch package now asks for the system password to run `/usr/bin/patina` instead of apt, dnf or pacman: as root it reads the downloaded package once, checks signature, release and format again and installs exactly that copy (see Security).
- The live-host question also checks the text after a `#` that starts a word, since zsh does not treat it as a comment by default; a commented-out dangerous command can now ask.
- Line breaks of a paste that uses carriage returns only count as lines in the "Paste N lines into M panes?" question.

### Fixed

- No more false "Command finished … · 42 m" notice after `exit` from an ssh session.
- The done notice and the exit code of a running command are no longer lost when its blocks are dropped meanwhile (a resize that rewraps the lines, `clear`, a reset, more output than the scrollback keeps).
- A right prompt (zsh `RPROMPT`, fish's right prompt) is no longer part of a block's command.
- No block header, block menu or block action over a full-screen program, and no header while a program in the main screen uses the mouse (such as fzf); Shift gives the pointer back as usual.
- The "Connection ended" bar stays on one line in narrow panes (first without the exit code, then cut with "…"; in very narrow panes only the main button is shown, R and Enter keep working).
- The failed connections card keeps a long error line in one piece and wraps it at word boundaries.
- Plugin details: the sub-headings get the same room above them.
- Disabled buttons (such as "Check for updates now" while a check runs) keep a faint box with a thin outline and read as buttons.
- A context menu moved to fit the window keeps a small gap to the window edge.
- German: durations use the decimal comma ("1,2 s") in the block header and the done notice.
- Recalling a command from the broadcast history while a question is open now says "Answer the open question first." instead of doing nothing.
- The token status on the Plugins page no longer shows an old state when the keyring answers late.
- A saved broadcast selection with a host written as `[fe00::1].` reads back the same.
- Resetting a shortcut no longer crashes Patina when two or more actions hold each other's default keys (for example Copy and Paste swapped in `config.toml`).
- The snippet and profile pages save a pending edit to the right entry when the list changes from outside meanwhile (another window, an import); an outside change is no longer undone by a pending edit on the meter and hosts pages either, and an edited broadcast selection that disappears takes its form along.
- Theme files: a file rejected for a duplicate name no longer blocks a later file with the same id.
- A grant change made while the plugins reload is no longer lost, a reply from before a reload no longer reaches the reloaded plugin, a removed plugin's folder is not created again by a late grant change, and a second Patina no longer deletes the folder of a plugin install running in another one. A command request with a large screen and selection is cut to fit instead of failing.
- The meter's Top CPU list starts fresh when the card opens again, and a hanging network mount no longer freezes the meter (its fill is read with a time limit and shows "–").
- A second import with plugins no longer drops the plugins of an import still being reviewed.
- `true | ssh host` and other pipelines ending in ssh (also in a nested shell) count as ssh for images, notifications and the live-host guard.
- "Save output to file" over 10 MB only mentions the 10 MB cut after the file was written; quitting right after a save waits up to 5 s for it, and a failed save leaves no partial file.
- A Sixel image ended by a bare ESC no longer splits a synchronized update.
- No leftover temporary file when writing the shell-integration files fails.

### Security

- Shell integration: only plain local shells are set up; nothing of it reaches ssh sessions or remote hosts (no variables, no files). Tests check that it leaves no variables in the shell's environment and does not change your home folder.
- Marks (from the shell or estimated) only record positions, times and an exit code and never trigger anything; the block header, menu and palette act only on a click or key. Bookmarks are only set by you, and text a program hid (SGR 8) never shows in their labels.
- "Run again" takes the command from the screen (never from a sequence's payload), without control characters, one line only, only into its own pane and never with Enter.
- Saved command output and saved scrollback: mode 600 in the checked recording folder (a real folder of yours, set to 700), never written over an existing file or through a link.
- "Open scrollback in a new pane": the temporary copy has mode 600 in a private folder (`$XDG_RUNTIME_DIR/patina/scrollback`, else the state folder; owner and mode checked, no link). It is deleted when the pane closes (after at most 60 seconds when the editor returns at once, such as `code` without `--wait`), when Patina quits (also on SIGTERM or SIGHUP) and, left by a crashed Patina, at the next start. `$EDITOR` or `less` is started directly with the file as its last argument, never through a shell; `$EDITOR` is split into words without any expansion.
- Self-update: root no longer installs a file from your cache folder. `pkexec` runs the installed `/usr/bin/patina --root-install` with fixed arguments; it opens the files without following links (and refuses a folder others can write to), checks signature, release (no downgrade), file name and format on its own copy in a fresh root-owned folder and runs apt, dnf or pacman by absolute path on that copy. Its error texts name nothing it found.
- A program in the terminal can no longer make Patina use unbounded memory: answers to its questions (also colour and size questions) are dropped while more than 256 KiB of input waits for it, title floods keep only the latest title, and an OSC string is cut after 16 KiB without blocking input.
- The live-host guard checks a paste after the control characters that are never sent are removed, and its question shows invisible formatting and bidi characters as "�". Theme notices drop such characters too.
- An imported plugin only counts as signed when its signature verifies; one whose signature fails is left out of the import.

## [0.9.0] - 2026-12-24

### Highlights

- Broadcast across tabs and windows: a broadcast menu (**Ctrl+Shift+B**), panes chosen from a list, by pattern or by click, saved selections and a history of sent commands.
- Comparing outputs: after a command to several panes, Patina groups equal outputs and marks the panes that differ.
- Host tools: copy host names, reconnect or disconnect a whole group, a list of failed connections and host notes.
- Export & Import of settings, snippets, layouts, host lists, colour schemes and plugins, with a preview and a backup before anything changes.
- Plugins of API 2 can fetch data from servers you approve, use an API token from the system keyring and share data in channels; new example plugins `alarm-feed` and `alarm-hint`.
- Package repositories for apt, dnf and pacman, signed with a dedicated key.
- A notice when a long command ends out of sight; VPN tunnels found by their type and shown with your own names.

### Added

- Broadcast menu: **Ctrl+Shift+B** and the broadcast button in the title bar open a menu instead of switching broadcast directly. Without a broadcast it offers "To all panes in this tab" and, in a group tab, "To all panes of the group"; with one it lists every participating pane with a check box (leave a pane out or take it back in) and "Stop broadcast". Enter right away does what the shortcut did before. The command palette has the same actions.
- "Choose panes…" in the broadcast menu (and "Broadcast: choose panes…" in the palette) opens a card with every pane of every window: check box, tab (and window), pane name, `user@host` and LIVE mark. "Start broadcast" makes the checked panes one broadcast, "Apply" makes a running broadcast exactly the checked panes. A pattern filter takes globs such as `*-live-*, dns-*` on host and pane names, with the quick filters "All panes", "Only live", "Without live" and "All", "None", "Invert".
- Click mode for broadcast ("Click panes…" in the broadcast menu, the palette or the selection card): a click on a pane in any window chooses it (copper frame) or leaves it out again; a bar at the bottom of each window counts the chosen panes. Enter or "Apply" makes them the broadcast, Esc or "Cancel" changes nothing. No key, paste or click reaches a pane meanwhile.
- Every tab with panes in a broadcast shows a copper chip with the number of its receiving panes. The broadcast input line shows in red how many of its targets are live ("2 live"), also in other tabs and windows.
- Saved broadcast selections: "Save selection…" in the broadcast menu saves the running broadcast under a name as host names and patterns (never as panes). Without a broadcast the menu lists them with the number of open panes each would take in; choosing one (or "Broadcast selection: <name>" in the palette) starts a broadcast over those panes. Hosts without an open pane are only counted, nothing is connected. **Settings, Hosts & Broadcast, Saved broadcast selections** edits them; they live in `broadcast-selections.json` (readable only by you; a file that cannot be read is never overwritten, the file is copied to `broadcast-selections.json.bak` before a save would drop entries Patina cannot read, and a hand edit is read before a change is saved).
- Broadcast history: the commands sent with the broadcast input line are kept with their time and hosts (never their output), 100 in memory. "Recent commands" in the broadcast menu lists the five newest, the palette all ("Broadcast history: …"); choosing one puts it into the input line, it is only sent with Enter. Not kept: commands the live host question cancelled, typed keys, pastes, snippets, a command starting with a space, and a line sent while one of its panes waits for a password (a `sudo`, `su` or ssh password prompt, also on the far side of ssh). "Clear broadcast history" forgets everything.
- "Keep the broadcast history after a restart" (**Settings, Hosts & Broadcast**; `broadcast.history_file`, off by default) also keeps the newest 200 in `~/.local/state/patina/broadcast-history.json`, readable only by you; switching it off deletes the file (a config file Patina could not read, or one that lost the setting to a mistake, never does).
- Comparing outputs: after an input line command to two panes or more, Patina collects each pane's output in memory until its prompt is back (at most 30 seconds) and groups equal outputs: the input bar shows "Same output" or "3 groups", and panes outside the largest group get a "Differs · B" pill ("No answer", "Still running", "Full-screen" for the others). Each pane's own host names and addresses, dates, times and process ids never count, and the same output stays one group even when it names some of the hosts. With Patina's shell integration the output is taken exactly between the shell's marks. **Settings, Hosts & Broadcast, Compare outputs after input line commands** (`broadcast.compare_outputs`, on by default).
- The comparison result card (input bar button, a pill, "Show last result" in the broadcast menu or the palette) lists the groups with their panes and the first lines of output ("differs from line N on"); a pane's chip shows that pane. "Ignore numbers" and "Ignore IP addresses" group again, "Stop and compare" ends the wait (panes whose prompt is back count as answered), "Clear marks" removes the pills. Very long outputs are compared on their start, and the card says so ("Output cut: only its start is compared").
- "Select only outliers (n)" in the result card opens "Choose panes" with exactly the panes outside the reference group checked; they become the broadcast only with "Apply", nothing is sent by itself.
- "Copy as text" and "Copy as Markdown" in the result card put a report on the clipboard: the command, the time (UTC), the counts and, per group, its hosts and the first lines of its output; "Host names only" leaves the outputs out.
- "Copy host names" in the tab menu and the palette for every tab with host panes (the hosts of the tab, or of its whole group in every window), and in the broadcast menu ("Broadcast: copy host names" in the palette) for the panes that receive the broadcast: valid host names only, one per line, each once.
- A click on the `user@host` label in a pane's header row copies its host name ("Copied: web-01"); nothing reaches the pane.
- Group actions in the tab menu and the palette: "Reconnect all", "Disconnect all" and "Reconnect ended connections" for the host panes of a tab, or of every tab of its group in every window. Panes keep their names, live marks and places; ending running connections asks first.
- "Failed connections" (tab menu and palette) lists the host connections that failed while Patina runs (memory only, at most 50), newest first with how each ended, the time, its group and the last lines the pane showed; "Go to pane", "Reconnect", "Reconnect all ended" and "Clear the list".
- Host notes: **Settings, Hosts & Broadcast, Host notes**, one note per line (host name, then the note, at most 120 characters), saved in `hosts.toml`. A host's note shows in the header row of its panes and in the host quick picker.
- Host lists: the user of a list is "No user", "Own user" (your login name on the computer the list is opened on, so an exported list works elsewhere) or "Other user"; single hosts can keep their own user as `user@host`. The "Open hosts" dialog removes duplicates ("22 of 24 unique") and has find and replace over the host names (plain text, optionally only at the end, e.g. to append a domain) with a preview of each host before and after; Replace stays off until all results are valid host names, and Undo brings the list back.
- Host lists can be marked "Only on this device"; an export of the settings leaves them out.
- A notice at the bottom of the window with the exit code when a long command ends where you cannot see it (another tab or window, a maximised pane, the hidden dropdown); a click on it shows the pane. Several endings are summed up ("3 commands finished · 1 failed"); while every Patina window is minimised the notice waits. Without the shell integration a `user@host` prompt coming back after Enter counts as the end (no exit code then).
- The performance meter recognises VPN tunnels also by their type (WireGuard, tun, tap), whatever their name; tap devices on a bridge (virtual machines) are left out. **Settings, Performance meter, Sources, Detect tunnels by type** (`[meter] vpn_by_type`, on by default).
- Display names for VPN tunnels ("Work", "Home") in **Settings, Performance meter, VPN names**: the meter shows the name instead of the interface, the tooltip both (`Work (wg0) ✓`). Stored as `[meter] vpn_names = ["wg0=Work"]` (patterns allowed); kept on this computer only, never exported.
- **Settings, Export & Import**: export settings & shortcuts, snippets, layouts, host lists & notes, saved broadcast selections, your own color schemes and plugins with their rights to one `.patina-export` file (a tar archive with plain text inside), each area with a switch. A `.patina-export` file dropped on the window (X11) opens the import page.
- Import with a preview: per area the page shows what would change (new, changed, removed, unchanged) and marks settings worth a second look ("Check": the live host pattern, the commands that ask before broadcast, keeping the broadcast history on disk, desktop notifications, the plugins switch, the update check, a profile's shell or arguments). Each area can be left out, merged (the default) or replaced.
- Before an import changes anything, the areas it touches (and the whole `config.toml`, when settings are imported) are saved to `~/.local/state/patina/backups/` (the newest five are kept); importing such a backup with "Replace" goes back. Without a backup nothing is imported.
- Imported plugins go through the install review one after another: the signature is checked again, an unsigned plugin needs "I trust this plugin", and the review shows which rights, servers and channels the other computer allowed. Powerful rights start switched off, and so do servers, except that an update signed with the installed version's key keeps those approved on both computers.
- Plugins of manifest API 2 can name up to eight servers in a `[network]` table and fetch data from them over HTTPS: a periodic `refresh` call and up to two requests per answer, which Patina makes and hands back in a follow-up call. You approve each server in the install review or the plugin's details (all start off; an update signed with the same key keeps the approvals). Revoking a server, removing the token, switching a plugin off or removing it ends its running requests at once. API 1 plugins keep working unchanged.
- API tokens for plugins: a plugin of API 2 can ask for one token in a `[secret]` table (label, header, optional prefix, the servers it is for). You type it in the plugin's details; Patina keeps it only in the system keyring (Secret Service, such as GNOME Keyring or KWallet). The install review names the token and its servers and says whether a saved token stays.
- Data channels between plugins: a plugin of API 2 can publish small JSON values in up to four channels of its own and read channels of other plugins that you approve one by one. Channels live in memory only.
- The plugin log shows network requests (server, status, size, whether a token was sent), channel publishes and reads. `patina --check-plugin` reports a plugin's servers, requests, token and channels without sending a request.
- New example plugins for API 2: `alarm-feed` fetches the open alarms from a monitoring server with an API token from the keyring and publishes them in its channel; `alarm-hint` reads that channel, shows "3 open alarms: cam-7, cam-9 …" in the header and offers the hosts in quick connect. The plugin SDK becomes 0.2 and speaks API 2.
- Package repositories for apt (Ubuntu 22.04+, Debian 12+), dnf (Fedora, AlmaLinux 9+, RHEL) and pacman (Arch Linux, CachyOS) at https://chrweiss123.github.io/patina/, signed with a dedicated repository key (`packaging/repo/patina-repo.asc`); the current and the two previous versions are kept.
- "Check for updates now" in **Settings, General**: one check at once, also with the automatic check switched off; the result is shown right there, and a newer version opens the update banner.
- CI: the tests also run on Arch Linux with German as the system language, bash as `/bin/sh` and an unprivileged user; the keyring tests run against a temporary GNOME Keyring on a private D-Bus; the package repositories are built (dry run) and installed from on six systems, which must refuse a tampered copy. New fuzz targets `compare_output`, `broadcast_filter`, `export_file` and `plugin_fetch`, and the stress scenario `broadcast_many`.

### Changed

- Broadcast membership belongs to each pane now: a broadcast can include panes from several tabs and windows, and several independent broadcasts can run side by side; a pane takes part in one at most. Typed input, pastes, the input line and the live host question reach and check every target, also in other windows. A broadcast chosen pane by pane does not take in panes split off its members.
- The live host confirmation follows the LIVE marks: it asks for every pane Patina shows as live, also a plain shell pane after a typed `ssh db-live-01` (its prompt host or the ssh in it matches the live pattern).
- "Connect all" in the bar of a waiting host pane also reaches the tabs of its group in other windows.
- Desktop notifications are now off by default (**Settings, Terminal, Notifications, Also as a desktop notification**, `[notifications] desktop`); "Notify when long commands finish" now stands for the notice in the window and the tab mark, which panes of remote hosts get too (never a desktop notification).
- "Open hosts" dialog: a `user@host` entry keeps its user; the dialog's user field applies only to hosts without their own (it used to override every host).
- "Copy host names" replaces the extra "Copy host names of a group": it is always there now. An old `copy_group_hosts` key in `config.toml` or an export file is accepted and ignored.
- The meter's VPN item shows up to 8 characters of the tunnel name (`cscotun0` fits); the tooltip and the detail card name the tunnel interfaces. Patterns are matched over every interface, so many container interfaces no longer hide a tunnel.
- `hosts.toml` can hold `[[note]]` tables, `device_only = true`, `own_user = true` and `user@host` entries. Older versions still read the lists of such a file (skipping `user@host` entries) and back it up to `hosts.toml.bak` before they rewrite it.
- A plugin that may read the screen and use the network counts as powerful, like one that may read the screen and type into panes; its palette commands say which of the two it can do.
- Installed from the Patina package repository (apt, dnf or pacman), Patina only shows a notice to update with the package manager instead of offering "Update now".
- The tar reader of plugin files is now a shared strict reader that the export files use as well (same limits and checks as before).

### Fixed

- With desktop notifications switched on, a command on a remote host reached through `ssh` or `tsh` typed into a local pane no longer sends a desktop notification.
- Images (kitty graphics, Sixel) now move with their cells when a program deletes or inserts characters on their row, or types in insert mode.
- The tests no longer depend on the machine they run on (system language, `/bin/sh` being bash, the desktop's colour scheme, the login shell, the time zone, a `/tmp` mounted `noexec`).
- A compiler warning with newer Rust toolchains (`float_literal_f32_fallback`) in the image drawing code.

### Security

- Network: besides the update check, Patina makes HTTPS requests only for plugins, only to servers you approved one by one. Every request is checked first (HTTPS only, approved server and port, GET or POST with a bounded body, a short header allow-list) and the URL is rebuilt from the checked parts; certificates are checked against the system's CA bundle, no cookies, no compression, no redirects followed. Limits per plugin: ten requests a minute, 15 seconds per request, 30 seconds per call, 64 KiB per response body. The WebAssembly sandbox is unchanged: the plugin itself still has no network.
- API tokens: the plugin never sees its token. Patina adds it only to requests for the approved servers it is meant for and replaces it with `•••` wherever a response repeats it. A token is bound to the plugin and its signing key, removed with the plugin and never exported. Installing an unsigned file, one signed with another key or one that sends the token in another header or to other servers removes the saved token first.
- Channels: only background calls may publish (never a command or its follow-ups), so screen text cannot flow into a channel; at most 16 KiB of JSON per value, one value per channel in 10 seconds; data is never written to disk or logged.
- While the live host question is open in one window, input for its panes from every other window is held back, so "Run" sends exactly the line the question showed; it sends nothing when one of its panes left the broadcast meanwhile.
- Output comparison: captured output stays in memory (at most 64 KiB per pane, 16 MiB per command), is dropped with the next command and is never written to disk, logged or put into the history. The result card never writes to a pane; the copied report only goes to the clipboard (never OSC 52).
- Export: files get mode 600 and are never written over an existing file or through a link. An export never holds the session, histories, plugin tokens, host lists marked "Only on this device" (nor their hosts in layouts, snippets or saved selections), trusted signing keys, the plugin action log or the settings of this computer (font size, interface size, blur, log level, recording folder, dropdown screen, meter hardware, VPN names, profile environment variables).
- Import: export files are read strictly (size limits, known names only, no links or folders, each part checked by the reader of its file; fuzzed). An import keeps everything that belongs to this computer and never installs or grants a plugin by itself.
- Package repositories: a dedicated OpenPGP key signs the repository metadata and the rpm and pacman packages; only CI-built packages that pass the minisign check are published. The built-in updater still trusts only the minisign release key.

## [0.8.1] - 2026-12-23

### Fixed

- The VPN value of the performance meter also finds VPNs set up through NetworkManager (openconnect, e.g. Cisco AnyConnect), which use the interface `vpn0`: `vpn*` is now one of the default patterns, and a config that still has the old default list gets the new one.

## [0.8.0] - 2026-12-23

### Highlights

- Several windows (**Ctrl+Shift+M**), tabs that move between them, and one Patina per desktop session.
- Dropdown window: `patina --toggle` shows and hides a window at the top of the screen.
- Search in all panes (**Ctrl+Shift+G**).
- Images in the terminal: the kitty graphics protocol and Sixel.
- Performance meter in the title bar (off by default) with the last 5 minutes and the top processes.
- Plugins in a WebAssembly sandbox with rights you grant one by one, signatures and an activity log; example plugins and a Rust SDK.
- A see-through terminal area, the Extras page, snippets for chosen hosts and an Arch package.

### Added

- Several windows: **Ctrl+Shift+M** or "New window" in the command palette opens another window (at most 16) in the folder of the focused pane. Tabs move between windows from the tab menu ("Move to new window", "Move to window N") or by dragging them out of the tab bar onto another Patina window or anywhere else (new window). A moved tab leaves its host group, and broadcast never spans windows. The settings open in the window they were called from and apply to all windows.
- The session keeps every window with its tabs, shown tab, size and maximised state; windows closed one after another leave the session one after another, as in a browser. Versions before 0.8 open all saved tabs in one window. Layouts can hold several windows ("Save all windows as layout…" in the palette; `window = N` and `shown = true` in `layouts.toml`).
- One Patina per desktop session: starting `patina` while it runs opens a new window in the running Patina, in the folder it was started in. `patina --new-instance` or **Settings, General, One Patina for all windows** (`general.single_instance`) start a separate one. The running Patina listens on a socket in `$XDG_RUNTIME_DIR/patina/` that only your own user can use, and a start can only ask for a window or the dropdown window. New: `patina --help`.
- Dropdown window: `patina --toggle` shows and hides a window at the top of the screen with tabs of its own (give the command a desktop shortcut such as F12; the README shows how). Height, width, screen, always on top and hiding when another app gets the focus are in **Settings, General, Dropdown window** (`[dropdown]`). Its close button hides it; the session keeps it. On Wayland the desktop decides where it opens and whether it stays on top, so there it opens as a normal window of the chosen size. Desktop actions "New Window" and "Show or Hide the Dropdown Window".
- Search in all panes: **Ctrl+Shift+G** or "Search in all panes" in the palette searches the scrollback of every pane in every window (the hidden dropdown window too) and lists the matches by pane with their line. Enter goes to the match and opens that pane's search bar on it; Alt+C matches case. At most 500 matches per pane and 2000 in all.
- Images in the terminal: the kitty graphics protocol (direct transfer of RGB, RGBA and PNG, zlib, chunks, place/delete/query) and Sixel (RGB and HLS colours, repeats, raster size). Images scroll with the text, are clipped at the pane edge and are removed by text written over them. **Settings, Terminal, Images** (`[terminal] images`, on) and **Also in ssh panes** (`images_ssh`, off): panes of a host and panes with ssh, tsh, tmux, screen and similar programs in the foreground show no images unless you turn it on. Limits: 4096 × 4096 pixels, 64 MiB per transfer, 128 MiB per pane and 320 MiB in all (the oldest go first); files, temporary files and shared memory are refused. Images are decoded on a thread of their own per pane, so a large one never freezes the window.
- See-through terminal area: **Settings, Appearance, Background opacity** (`[appearance] background_opacity`, 30 to 100 %). Tabs, bars, menus, the gaps between panes and coloured cell backgrounds stay opaque; the focused pane shows its state by its border colour alone. Switching from opaque to see-through takes effect after a restart. Needs a compositing desktop and the GPU renderer. **Blur behind the terminal** (`blur`) is only offered by KDE Plasma on Wayland.
- Performance meter in the title bar (off by default; **Settings, Performance meter**, `[meter]`): CPU, load, memory, network down/up, VPN and a UTC clock, each with an icon and colour thresholds you can set. More values can be switched on and ordered: CPU per core and frequency, load 5/15, swap, pressure (PSI), network per interface, disk rate and mount fill, temperature, fans, GPU load and temperature (AMD/Intel from `/sys`, NVIDIA through the driver's NVML library), battery, uptime, a second clock, Patina's own CPU and memory, and open ssh/tsh connections. Clicking it opens a card with the last 5 minutes of each value and the top 5 processes by CPU and memory.
- The meter reads only `/proc` and `/sys` of this computer in one background thread, only the values shown, every 2 s by default (0.5 to 60 s), every 5 s while no Patina window has the focus and not at all while all windows are minimised. The tab strip ends left of it, with faded edges.
- Settings page **Extras** (`[extras]`), every item off by default: **Copy as Markdown** (selection or command block as a fenced block), **Copy without prompts** (with "Copy command and output" in the block menu), **Clean up pasted text** (typographic quotes, dashes and odd spaces become plain ones, invisible characters go, before the live host check sees the text) and **PuTTY mode** (select copies, right click pastes, Shift+right click opens the menu).
- Extras for hosts: **Copy host names** of a group (tab menu, palette), **Ctrl+click on host names**, IP addresses and `user@host` in the output (opens the quick connect with the host filled in; nothing connects without Enter), **Word boundaries for double click** (Standard, Hosts or your own characters) and **Name tabs after the ssh host**.
- Extras for display and control: **Dim inactive panes** (10 to 70 %), **Start time at command blocks**, **Progress in the tab** (`OSC 9;4`), **Visual bell** (never a sound), **Focus follows the mouse**, **Zoom panes with Ctrl+mouse wheel** ("Reset pane zoom" in the palette) and **Ask before closing running programs** (names the program; with a protected tab one question).
- Snippets can be limited to host name patterns (`web-*`), host lists or groups, profiles or local panes (**Settings, Snippets, Show in**; `hosts`, `host_lists`, `profiles`, `local` in `snippets.toml`). The palette and the context menu offer only the snippets that fit the focused pane (with broadcast: every participating pane); "Show hidden snippets" lists the others, and inserting one of them asks first. Older versions ignore these settings.
- An Arch package (`patina-<version>-1-x86_64.pkg.tar.zst`, signed like the others) for Arch Linux and CachyOS. Patina updates it itself with `pkexec pacman -U` after checking the signature; the AUR package `patina-bin` stays.
- Old recordings can be deleted automatically: **Settings, Terminal, Recording, Delete recordings after** (`[recording] keep_days`, off by default). At start and once a day only regular files with Patina's recording names are deleted, never links, other files or running recordings; a changed value is used only once it has held for 30 seconds with the settings closed.
- Plugins: `.patina-plugin` files (a strict tar subset with `manifest.toml`, `plugin.wasm` and an optional minisign signature) run as WebAssembly in a Wasmtime 36 LTS sandbox without any imports (no WASI: no files, network or programs), a fresh instance per call, 32 MiB of memory, a fuel budget and a time limit of 2 seconds per call. A plugin failing three times in a row is suspended. They add palette commands, a header hint, hosts for quick connect and snippets.
- Plugin rights are granted one by one and can be revoked at any time; reading the active pane's screen and typing into a pane start off, a plugin with both is marked as **powerful**, and `network`, `files` and `programs` are always refused. Text into a live pane or several panes always asks first, showing the whole text and whether Enter is pressed; sends are limited to 4 KiB without control characters, five per 10 seconds.
- Signed plugins are verified on install and every load; the key is remembered at the first install (trust on first use), a changed key is called out, and the module's signature is bound to the manifest's. Unsigned plugins and changed keys can only be installed after ticking "I trust this plugin" / "I trust the new key".
- **Settings, Plugins**: the master switch, "Install from file" with a review of title, author, version, signature and each right before anything is installed, the installed plugins with their state, rights, key and folder, and **Activity**: the action log (time, plugin, right, pane, result; never any content, also in `plugins.log`).
- `patina --check-plugin <file>` checks a plugin file and calls it once without installing it; `patina --no-plugins` (or `PATINA_NO_PLUGINS=1`) starts a separate Patina without plugins (safe mode).
- Example plugins and a small Rust SDK in `examples/plugins` (`hosts-list`, `send-selection`, `pack.sh` to pack and sign), with a README on the manifest, the JSON calls, the module interface and the limits. The SDK and the examples are licensed under MIT OR Apache-2.0, so plugins can use any licence; Patina itself stays GPL-3.0-or-later.
- Shortcuts can be removed: Backspace or Delete in the shortcut editor, or an empty value in `[keys]` (e.g. `context_menu = ""` frees Shift+F10 for mc). Versions before 0.8 read an empty value as invalid and use the default.
- Sideways scrolling (horizontal wheel, touchpad) is reported to programs that use the mouse.
- CI: stress tests of the whole app without a window (huge and hostile output, many tabs, windows, images and plugins; they fail on leaks, panics and time limits), a performance comparison of the release build with earlier releases, a coverage report, a check of the example plugins, and new fuzz targets for images, the instance socket, the meter, the text tools and the plugin archive, manifest and answers. Releases wait for the stress tests and the plugin examples.

### Changed

- The close button of a window closes that window with its tabs (protected tabs ask first); Patina ends with its last window.
- A profile's new name and colour scheme apply to its open panes at once; shell, arguments, start directory and variables apply to new panes, as the profile page says. Renaming a profile also renames it in snippets and in saved layouts.
- Long lists in the settings (snippets, layouts, host lists, shortcuts) build only the rows near the visible part and scroll in a box of their own, so thousands of entries stay smooth; the keyboard reaches every row. The settings sidebar scrolls and follows the keyboard focus.
- Recordings hand each burst of output to the system at once and are synced to the disk when they end; on quit Patina waits up to 5 seconds for a slow disk. Their header and footer show local time with its offset from UTC (file names stay UTC).
- Unknown command-line arguments are reported on stderr (and otherwise ignored, as before).
- Packages recommend glib's `gdbus`/`gsettings` (deb `libglib2.0-bin`, rpm `glib2`, Arch optional `glib2`) for following the desktop colour scheme.
- `Cargo.toml` states `rust-version = "1.90"`; the README installs Rust with rustup (distribution packages are too old) and lists the known limits.

### Fixed

- Patina saves the session and finishes recordings when it is ended with SIGTERM or SIGHUP (logout, `kill`). A repeat within 2 seconds (systemd sends SIGHUP right after SIGTERM) is part of the same request; a later one ends a hanging Patina at once.
- Closing the last pane of a protected tab stopped its recording before asking, so "Cancel" kept the tab but lost the recording.
- Copying no longer includes text a program hid with SGR 8; hidden cells are copied as blanks.
- Lines that start with right-to-left text (Hebrew, Arabic) were not drawn at all.
- Web addresses right after CJK text (no space in between) are recognised.
- A link close to the 2048-character limit stays openable when escaping it for the opener makes it longer.
- The snippet card keeps its typed values under a close question and never inserts into a pane other than the one it was opened for.
- The files of the AUR package `patina-bin` could belong to the build user instead of root; CI now checks the owner of every file in both Arch packages.

### Security

- Pasting without bracketed paste no longer passes escape and other control characters to the shell: in both paste modes only tab, line feed and carriage return stay.
- Links whose text is longer than 4096 characters, or was cut at the edge of a very long line, always ask before opening.
- The recording folder must be a real folder of yours: a symbolic link or another user's folder is refused, a folder others have rights on is set to mode 700 (with a notice), and files are opened with `O_NOFOLLOW`.
- CI: the build and Arch package containers are pinned by digest, rustup-init and cargo-llvm-cov are checked against pinned SHA-256 sums, tag builds use no cache, and the releases used for the performance comparison are checked against their signatures.

## [0.7.1] - 2026-12-22

### Added

- The context menu opens from the keyboard: the Menu key or Shift+F10 (new rebindable shortcut `context_menu`) shows it at the text cursor (above the cursor line when there is no room below), or in the middle of the pane when the cursor is hidden. The same key closes it again. If your own shortcuts already use Shift+F10, they keep it and only the Menu key opens the menu.
- Icon-only buttons (header bar, tabs, search bar, dialogs, settings) show a short tooltip with their name and keyboard shortcut, in English and German; rebound shortcuts show the new keys.

### Changed

- The `user@host` in the prompt is bold coloured text instead of a pill (verdigris, copper for root, red for live hosts; verdigris turns grey while its command runs), with at least 4.5:1 contrast on every scheme. The pill in the pane's header stays. The setting is now called "Highlight user@host in the prompt".

### Fixed

- A prompt of several rows, or one with a long typed command, keeps its highlighted `user@host` when the window is resized, instead of only at the next prompt.
- Without shell integration, text left on the row before a bare `$` prompt no longer counts as `user@host` (best effort: output and a prompt that arrive at once still read as one prompt).
- bash: the shell integration's marks survive `source ~/.bashrc` (bash 5.1 or newer), also when it sets `PS0`, and sourcing the integration again no longer adds its hooks twice.
- The "Open hosts" dialog keeps what you typed when a close question (window, protected tab) comes up in the meantime, and the keyboard focus goes back to the field or button it was on.
- A close question no longer leaves the keys in the broadcast input line, the search bar or a name field: the Enter that answers it no longer sends the half-typed input line to all panes.
- "Copy" is greyed out, and the copy shortcut does nothing, when the selection holds only empty cells or spaces; copy-on-select leaves the clipboard alone for such a selection too.
- Tooltips of the header buttons no longer show on top of an open context, tab or profile menu.

## [0.7.0] - 2026-12-22

### Added

- Tabs can be renamed inline by double click, from the tab menu or with Ctrl+F2; Enter or leaving the field saves, Esc cancels and an empty name brings the automatic title back.
- Right click on a tab opens a tab menu: rename, colour, pin, protect, duplicate, close others, close to the right and close, with their shortcuts. The same actions are in the command palette.
- Pinned tabs stay narrow at the left (status dot and name), have no close button and only move among each other.
- Protected tabs show a lock and ask before they close: from the menu, by shortcut, when their last shell exits (Keep starts a new shell in the same folder) and when the window closes. When several protected shells end, one question asks about all of them.
- Duplicating a tab copies its layout, folders, profiles and names; host panes start disconnected.
- Saved layouts: save the current tab or the whole window under a name ("Save tab as layout…", "Save window as layout…" in the command palette) and open it again from the palette or the menu at "+". A layout keeps tabs, splits with their ratios, working folders, profiles, pane names and the tab's name, colour, pinned and protected state; host panes keep only host, user and ssh/tsh and open disconnected, nothing connects by itself. Pinned tabs of a layout join the pinned tabs at the left. With "Both", the start layout's tabs are left out of the saved session only while that layout is still the start layout, so deleting or switching it never loses them; changes in those tabs are not kept across restarts (the Layouts page says so).
- Settings › Layouts: rename and delete layouts, choose a start layout and what the first window opens at start: the last session (default), the start layout, or both (the start layout, then the rest of the session). Layouts live in `layouts.toml` next to the config (mode 600, written atomically, size-capped, backed up as `layouts.toml.bak` before a rewrite that would lose something).
- The `user@host` of the newest prompt gets a pill behind it in the terminal (verdigris; copper for root; red for live hosts and in every pane opened as a live host) and is shown in the pane's header next to its name. It follows `sudo -i`, `su`, ssh hops and `exit`. With shell integration the prompt is known exactly, and it only counts while the cursor waits at it, so marks in output cannot fake it. Elsewhere only the cursor's line is read, left of the cursor, when it ends there like a prompt (`[user@host dir]$`, `user@host:dir$`, `user@host dir #`), so output never matches. While a command runs the label may be out of date: verdigris turns grey (copper and red stay). Output can only colour it, never trigger anything. Red after a typed `ssh` is a colour only; the confirmation before dangerous commands applies to panes opened as live hosts. Switch it off under Settings › Terminal (`[terminal] highlight_user_host`).
- The menu at "+" scrolls with the mouse wheel and shows a scroll bar when it has more than 12 rows.
- New rebindable shortcuts: `rename_tab` (Ctrl+F2) and `close_tab` (Ctrl+F4).
- New fuzz targets for `layouts.toml` and the prompt detection.

### Changed

- Dragging a tab shows it: the tab lifts and follows the pointer, a mark shows where it lands and the other tabs slide aside. Esc cancels.
- Tab name, colour, pinned and protected state are saved with the session.

### Fixed

- Switching to another app no longer animates anything in Patina: tab hover changes are instant while the window has no focus and right after a focus change.

## [0.6.1] - 2026-12-22

### Highlights

- Hardening: the shell integration only uses private folders, the self-update starts its helpers by absolute path, links and plain addresses are checked more strictly, and the small files Patina reads refuse FIFOs and devices.
- "Follow system" switches the colours as soon as the desktop changes its colour scheme.
- `SECURITY.md`: how to report a vulnerability privately and how to verify the signed releases.
- More checks in CI: clippy, rustfmt, cargo-deny, cargo-audit and fuzzing; a release is only published when all of them pass.
- The interface size can be typed (70–200 %).

### Added

- Interface size can be typed: the value between − and + is a text field (70–200 %). It applies on Enter or when you leave the field; an invalid value or Esc brings back the old one.
- `SECURITY.md`: how to report a vulnerability privately, which checks run and how to verify the signed releases. The README has a short section "How Patina is built".
- More checks in CI: clippy and rustfmt; cargo-deny (licences compatible with GPL-3.0-or-later, crates.io as the only source, known vulnerabilities, unsound, unmaintained and yanked crates) and cargo-audit, also in a weekly run; fuzzing of the parsers for program output (including OSC 8, OSC 52, OSC 133 and titles), the config, session, hosts, snippets and theme files, the pasted host list, the link guard and shortcuts. A release is only published when all of them pass.

### Changed

- Maximise a pane and bring the others back is now Ctrl+Shift+X (was Ctrl+Shift+Z). Configs that kept the default switch on their own; a shortcut you set yourself stays. If you had given Ctrl+Shift+X to another action, that stays and maximising keeps Ctrl+Shift+Z.
- Holding a shortcut down acts once. Only step-like actions repeat: switching and moving tabs and panes, word steps, zoom in and out and prompt jumps.
- Only the first Patina window restores and saves the session (lock file `session.json.lock`). A second window opens a fresh tab and leaves the saved session alone.
- Saving the host lists keeps a copy as `hosts.toml.bak` first when the file has content Patina cannot keep (comments, unknown keys or tables, lists without a name or with a duplicate name). Saving the settings also keeps `config.toml.bak` when the file has comments of your own.
- Holding Ctrl over a plain address shows its real target at the bottom of the pane, as for program links. Search no longer finds text that is hidden on screen.
- Patina no longer wakes up every 3 seconds when there is nothing to do; a terminal whose reader stops is detected right away.
- "Follow system" asks the desktop the same way everywhere: the desktop portal first, then gsettings.
- Search during heavy output no longer waits for the terminal when no new scan is due, and redrawing text makes fewer copies.
- The settings pages for hosts, profiles and snippets save edits with the same short delay; the profile list can be walked with the arrow keys, and the hosts page asks before deleting with [Cancel, Delete] like the other pages.

### Fixed

- "Follow system" switches the colours as soon as the desktop changes its colour scheme (this took up to about 30 seconds). Patina listens to the desktop portal's change signal and only asks every 30 seconds where no portal is available. It also follows a change of the GTK theme while the desktop reports no light or dark preference. This also applies to profiles whose colour scheme is "System".
- Esc in the interface size field throws away the typed number; after a click elsewhere a single Esc closes the dialog. Zooming no longer throws away a number typed into that field.
- Shortcut notices (unknown action, invalid, reserved or duplicate shortcut) follow the interface language.
- Saving snippets no longer overwrites a hand edit made since the last load; the file is reloaded and you are asked to repeat the change.
- A recording left open by an ended connection is finished properly when the pane reconnects, and a recording's write failure can no longer affect the next recording in the same pane.
- Shell marks (OSC 133) inside a synchronized update are ignored instead of landing on the wrong line.
- Programs that ask for focus reports (mode 1004) get them for every focus change.
- Window and tab titles set by programs, pane names and notices no longer keep characters that reverse or hide text (bidi controls, zero-width characters).
- Helper programs (gdbus, gsettings, tsh) can no longer stall Patina when they print a lot; they are stopped after a time or size limit.
- Link texts shorter than three characters no longer crash the shortening helper behind the link preview (found by fuzzing).

### Security

- Shell integration only uses folders that are yours and that nobody else can write to (the runtime folder must be private); otherwise it falls back to the state folder, or the shell starts without integration. Before, another local user who could create `$XDG_RUNTIME_DIR` could swap the generated scripts.
- Self-update runs `pkexec`, `apt` and `dnf` by absolute path, so a program placed earlier in `PATH` cannot get root rights when you type the password.
- Links from programs: a text cut into several links, text glued to a link (`paypal` + `.com`), hidden text and characters that look like a full stop no longer get past the "Open anyway?" question.
- Plain addresses: hidden text ends an address, so an invisible prefix or suffix is not opened; an address with a user name or a non-ASCII host asks first, like program links. Links whose host contains characters that cannot be part of a host name are not clickable.
- URLs are handed to the browser with the user name, host and port unchanged and with characters that a shell would read into path, query and fragment percent-encoded. Copy command and Copy output leave out hidden text.
- Shells get empty `WINDOWID` and `ALACRITTY_WINDOW_ID` instead of values that pointed at the wrong window.
- The small files Patina reads (session, host lists and history, "what's new", crash reports, recordings, config, snippets) refuse FIFOs, devices and other non-regular files without blocking, and all state files go through one atomic, private writer that also checks the state folder.

## [0.6.0] - 2026-12-22

### Highlights

- A completely new look: floating rounded panes, a header bar with tabs, new dialogs and the bundled fonts Inter and JetBrains Mono.
- Command blocks with the shell integration (bash, zsh, fish): where each command starts, whether it failed and how long it took.
- Command palette (Ctrl+Shift+P) for every action, settings page, tab and host list.
- Programs in the terminal receive mouse clicks, drags and the wheel (editors, `htop`, `tmux`).
- Profiles, snippets with placeholders and recording a pane's output to a file.
- Five more colour schemes, and your own schemes as small TOML files.
- Everything can be used with the keyboard; "What's new" after an update.

### Added

- A completely new look: floating rounded panes, a header bar with tabs that carry a status dot, round window buttons, name and status pills on the panes, and restyled dialogs, menus and bars. All of it follows Patina Dark and Patina Light.
- Inter is the interface font and JetBrains Mono the new default terminal font (DejaVu Sans Mono stays selectable). Both are bundled.
- A new settings dialog with a sidebar, section headings, colour scheme preview cards, steppers and switches. Every page, including hosts and broadcast, uses it.
- Subtle animations (about 150 ms) for dialogs, menus and tabs. They can be switched off under Settings › General, and they stay off when the desktop has animations turned off.
- "Interface size" (70–200 %) under Appearance: scales the whole interface, independent of the terminal zoom.
- Programs in the terminal now receive mouse clicks, drags and wheel movements (mouse modes 1000, 1002, 1003 and 1006), so editors, `htop`, `tmux` and the like can be used with the mouse. Hold Shift to select text as usual. The application keypad and focus reports are supported as well.
- Command blocks: with shell integration (bash, zsh and fish; switch on under Settings › Terminal) Patina marks where each command starts, shows whether it succeeded or failed and how long long-running commands took. Ctrl+Shift+Up and Ctrl+Shift+Down jump between prompts. Clicking the marker offers to copy the command, copy its output or select the output.
- Command palette (Ctrl+Shift+P): search every action, settings page, open tab and saved host list, with the shortcut shown next to it.
- Maximise a pane (Ctrl+Shift+Z) and bring the others back with the same key or the "maximised" pill.
- Move panes by dragging their name to the left, right, top, bottom or centre (swap) of another pane. From the keyboard: Ctrl+Shift+Alt+arrow keys.
- Desktop notification when a long command finishes while its pane is out of sight or the window is not focused. It shows the program name and exit code only, never arguments or output. Configure it under Settings › Terminal (default: commands longer than 10 seconds). Background tabs get a marker for finished commands.
- Crash reports (`crash-<time>.txt`) and a rotating log file (`patina.log`) in the state folder, both readable by you only. A hint with the path appears on the next start after a crash. The log level can be set under Settings › General or with `PATINA_LOG`.
- Everything can be used with the keyboard: Tab, Shift+Tab, the arrow keys, Enter, Space and Esc work in all dialogs, menus and bars, with a visible focus ring. Ctrl+Shift+N moves the focus to the bars at the top.
- "What's new": after an update this card shows what changed; open it again any time from the command palette.
- Profiles: a profile bundles a shell with arguments, a start directory, a colour scheme for the terminal text area and environment variables. Manage them under Settings › Profiles (stored as `[[profile]]` in the config file), open a tab with one from the arrow next to "+" or the command palette, and choose which one new tabs (Ctrl+Shift+T) use. The session remembers the profile of each pane. Do not put secrets into a profile: they are stored in plain text.
- Record output: right-click a pane (or use the command palette) and choose "Record output" to save what the pane prints to a plain-text file, without colours or other escape sequences. A "REC" pill marks the pane; click it to stop. The folder defaults to `patina-protokolle` in your documents folder and can be changed under Settings › Terminal. Files are private (mode 600). The log can contain sensitive data, and Patina says so when it starts.
- Snippets: your own commands or text pieces with a name, optional `{{placeholders}}` (a small input card asks for the values) and an optional "Send Enter". Insert one with Ctrl+Shift+S, the context menu entry "Snippets…" or the command palette; manage them under Settings › Snippets (stored in `snippets.toml`, separate from the config file). Do not put secrets into a snippet: they are stored in plain text.
- Links that programs send (OSC 8) are underlined subtly. Hover one to see where it really leads, at the bottom edge of the pane; Ctrl+click opens it. Only `http` and `https` links count, everything else stays plain text.
- Programs started in a pane see `TERM_PROGRAM=patina`, so shell prompts and scripts can tell they run in Patina.
- Five more colour schemes: Blue White and Paper (light), Deep Blue, Graphite and High Contrast (dark), each with all 16 terminal colours and every interface colour, and a contrast of at least 4.5:1 for text (High Contrast: 7:1). Choose them under Settings › Appearance, in the command palette ("Color scheme: …") or for a single profile.
- Your own colour schemes: put a small TOML file into `~/.config/patina/themes/` and it shows up next to the built-in ones, also while Patina is running. Start from a built-in scheme with `extends` and change only what you like. Problems in a file are reported in a notice and never stop Patina; see the README for the file format.

### Changed

- The terminal text colour of Patina Dark follows the new design.
- Searching a large scrollback is faster and no longer rescans everything when new lines arrive.
- Patina redraws less while it is idle, which lowers the CPU use of a quiet window.
- The "follow system" colour scheme is re-checked every 30 seconds instead of only at start.
- The window cannot be made smaller than 640 × 360 pixels.
- The session file is saved without waiting for the disk, so closing tabs and panes no longer stalls on a slow drive.

### Fixed

- Text fields in the "Open hosts" dialog had the wrong height.
- Translucent colours (shadows, glows, hover areas) are blended the way the designs specify instead of looking too light.
- A colour scheme file with a non-ASCII name (such as `café.txt`) in the themes folder no longer makes Patina crash at every start.
- A custom colour scheme that is briefly broken, renamed or missing is no longer replaced by Patina Dark in the config file for good: its name stays configured and it is used again when the file is back. The same holds for the scheme of a profile.
- Values that Patina cannot keep (an unknown colour scheme name, a profile with bad arguments or forbidden environment variables, more broadcast commands than allowed) now make Patina keep a `config.toml.bak` before the next save, like other unusable content. A mistyped scheme name no longer switches the running scheme on a reload.
- Reloading the config file no longer removes notices about colour scheme files, snippets or saving problems.
- Keys under a section header that Patina does not understand (such as `[general.extra]`) are skipped instead of being applied to the section before it.
- A literal tab inside a quoted text in `config.toml`, `snippets.toml` or a scheme file is accepted.
- Links from programs: the check whether the link text shows another address than the target now looks at every word of the text (also with punctuation around it, with fullwidth full stops, IP addresses and IPv6 literals) and at much longer text. Targets with a user name in front of the host and hosts with `%` escapes now ask first, and the hover pill and the question never cut the real host out of the address.
- Changing a setting within two seconds of editing the config file by hand no longer overwrites the edit: Patina loads the file first and asks you to repeat the change.
- A snippets file with many large snippets (over 1 MiB) was rejected as too large and all snippets disappeared; the limit is now 2 MiB, and Patina never writes a bigger file.
- Command blocks: a prompt that is drawn again (two-line prompts, a resized window, `reset-prompt` of prompt themes) no longer discards all earlier blocks, and a prompt printed above old output only drops the blocks it covers.
- Bash integration: a `PROMPT_COMMAND` that ends in `;`, `&` or a comment, or is an array, no longer breaks the integration (no more `syntax error` at every prompt).
- The prompt that follows a very large output (over 64 KiB) is shown at once instead of waiting for the next key press.
- Keypad: with NumLock off, the keypad's Home, End, arrow, Page and Delete keys work in programs that switch the keypad to application mode (such as the shell's line editor or `vim`); only digits, operators and Enter use the application sequences.
- Programs that ask for focus reports are told when their pane gets the focus back after a neighbouring pane or the tab in front is closed.
- Recordings: a full reset (`reset`, `tput reset`) after a program left the screen without cleaning up no longer leaves the rest of the recording empty, and the last output of an ended connection is in the file. All recordings are finished together when the window closes, and the message for a recording that stopped because the output came too fast now says so.
- Settings: Enter, the arrow keys and Space in a text field no longer press buttons or switch pages; clicking the page that is shown no longer resets an unsaved list or snippet; text typed shortly before closing the window is saved; Cancel (not Delete) is first in the "delete this profile / snippet", "clear history" questions, and holding Enter never confirms them.
- Snippets: a field of a long snippet card scrolls into view with Tab; a snippet is not inserted while the search bar or the pane name field is open (a short hint says so); the search bar no longer takes the keyboard from a dialog or card above it when the window is resized.
- Settings › Terminal: editing only the recording folder no longer wipes the live host patterns and confirmation commands.
- Opening the context menu or the command palette in a pane with a huge selection no longer builds the whole text just to see that something is selected.
- Moving the mouse over a window no longer makes every pane wait for the terminal: hover and selection stay smooth next to a pane that prints a lot, and a pane with a program that uses the mouse keeps getting its motion reports.
- A pane that prints a lot while a command mark is being handled no longer keeps a processor core busy.
- A pane whose terminal thread has died unexpectedly is closed (or shown as ended for a connection) with a notice instead of staying frozen.
- Choosing "Follow system" for the colour scheme, reloading the config file or changing a profile no longer freezes the window while the desktop is asked for its scheme; panes whose profile follows the system also follow a later switch of the desktop when the window itself has a fixed scheme.
- Pasting a very large text into a snippet's placeholder field no longer freezes the window.
- The command palette builds only the rows near the visible part of its list, which makes it smoother with many entries.
- Output in a tab that is not shown no longer redraws or searches that tab; it catches up when you switch to it.

### Security

- Terminal programs cannot trigger any action through the new shell integration marks: they only mark positions in the output. Clipboard access by programs (OSC 52) stays off.
- Relative `HOME`, `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` values are ignored (as the XDG specification says) instead of making Patina read, write or clean up files below the current directory.
- Crash reports keep a panic message only when it is a fixed text of the program; messages put together at run time (which can hold data from a file or the terminal) are replaced by a note.
- Panes that show a remote host (`ssh`, `tsh`) no longer send finished-command notifications or mark their tab: the remote program can send any shell integration mark. The notification names only the first word of the program.
- The log never contains the name of a recording file (it holds the pane label, possibly `user@host`).
- The log, the crash report folder and the marker file are opened without following symbolic links, and an existing state folder with open rights is made private (mode 700) again.
- Profiles also refuse `HOME`, `SHELL`, `XDG_CONFIG_HOME`, `XDG_DATA_DIRS`, `INPUTRC` and variables that load code into programs at start-up (`GCONV_PATH`, `LOCPATH`, `NLSPATH`, `GLIBC_TUNABLES`, `PYTHONSTARTUP`, `PERL5OPT`, `NODE_OPTIONS`, `RUBYOPT`, `JAVA_TOOL_OPTIONS`); `PATH` stays allowed.
- Notifications are sent without a shell, with fixed options and sanitised text.
- Crash reports contain no screen contents and no environment variables.
- Profiles start programs directly, never through a shell, and refuse environment variables that load code into programs or disturb the shell integration (such as `LD_PRELOAD`, `BASH_ENV`, `PROMPT_COMMAND`). Log lines and notices name a profile and the kind of problem, never a value.
- Links from programs go through the same check as plain addresses (only `http`/`https`, valid host, no control characters, limited length). If the text of such a link looks like an address of another host, or the host has non-ASCII characters (shown in punycode), Patina asks first and Cancel is the default. Nothing is opened through a shell.
- Recordings of a pane's output are never started by themselves, are written with mode 600 into a folder with mode 700, never overwrite an existing file or follow a symbolic link, and are not part of the broadcast or of the restored session.
- Colour scheme files are read as plain data only: links and other non-regular files are skipped, a file over 32 KB or a 33rd file is ignored, and notices and the log name the file and the kind of problem, never its content.
- Snippets take the same path as pasted text: with broadcast on, a text with a line break or Enter asks first, and in a live pane a dangerous command asks as it does when typed. Values typed into a placeholder can never carry line breaks or other control characters. `snippets.toml` is private (mode 600), is written atomically, a copy is kept before unusable entries are dropped, and no snippet content is ever logged.

## [0.5.1] - 2026-12-21

This version also contains the changes of 0.5.0, which was not published as a separate release.

### Added

- Host support (0.5.0): open hosts from your ssh config, saved host lists, the history of earlier connections and Teleport (`tsh`). `ssh` and `tsh` start directly, never through a shell, and host names are checked strictly first.
- Host quick picker (Ctrl+Shift+H) and an "Open hosts" dialog for pasted host lists, which can be saved under a name.
- Host groups: several hosts open as an even grid of panes in one tab.
- Broadcast: type in one pane and send the same input to all panes of a group, with a copper frame on the participating panes, an input line (Ctrl+Shift+I) and a confirmation for pastes with line breaks.
- Live host warning: hosts whose names match a configurable pattern (by default those containing `-live-`) are marked, and dangerous commands such as `rm -rf` or `reboot` ask for confirmation first.
- The new settings page "Hosts & Broadcast".
- Word editing shortcuts (Ctrl+Left/Right, Ctrl+Backspace/Delete), a search button in the header bar and a search entry in the context menu.
- When ssh or tsh ends in a pane opened for a host, the pane stays open and shows that the connection ended.
- The session also remembers host panes, groups and broadcast exclusions. They are restored disconnected, so nothing connects by itself.
- `PATINA_DEBUG_KEYS=1` prints keyboard events for diagnosing keyboard layouts.

### Fixed

- The startup notification now completes on Wayland.
- Pressing a pane divider no longer starts a selection in the terminal behind it.

## [0.4.0] - 2026-12-21

This version also contains the changes of 0.3.0, which was not published as a separate release.

### Added

- Tabs, each with its own split panes, and a custom header bar with the logo, the tabs and window buttons (0.3.0).
- Search (Ctrl+Shift+F) in the visible screen and the scrollback, with all hits highlighted (0.3.0).
- Ctrl+click opens `http` and `https` addresses in the browser, after a safety check (0.3.0).
- Zoom with Ctrl+Plus, Ctrl+Minus and Ctrl+0 (0.3.0).
- Context menu on right click, and "Select all" (Ctrl+Shift+A) (0.3.0).
- The Patina Dark colour scheme with a checked contrast (0.3.0).
- Settings dialog (General, Appearance, Terminal, Keyboard shortcuts) with a gear button in the header bar.
- Configuration file `config.toml` in `$XDG_CONFIG_HOME/patina/`, reloaded while Patina runs. A bad file never crashes Patina; the program tells you what it ignored.
- Rebindable keyboard shortcuts, edited in the settings dialog or the config file.
- Colour schemes: Patina Dark, Patina Light, and "follow system".
- German translation of the interface; the language follows the system locale or can be set.
- Pane names (Ctrl+Shift+R or the context menu).
- Tabs, split layout, working directories and pane names are remembered between runs.
- Scrollable tab bar when there are many tabs; corner zones for resizing the undecorated window.

### Changed

- The updater accepts only the exact package file names of a release and gives downloads more time.
- Settings are applied in one place, so they take effect the same way after a change in the dialog and after editing the file.

### Fixed

- The terminal view state was shared between tabs.
- The cursor was drawn wrongly in some cases, and mouse wheel reports to programs used wrong coordinates.
- Dead keys, numpad digits and layout-specific symbols now work in shortcuts, and Ctrl combinations produce the right control characters.
- Search and links work across soft-wrapped lines and stay in step with scrolling and resizing.
- Config and session files are saved more safely, and a config file Patina could not fully read is backed up before it is saved over.
- The theme detection also reads the GTK theme when the desktop's colour scheme is "default".
- Environment variables of the AppImage runtime and the start notification token no longer leak into shells.

## [0.2.1] - 2026-12-21

### Added

- The Patina logo, as the window icon and in all packages (icons from 16 to 512 pixels and a scalable one).

## [0.2.0] - 2026-12-21

First public release.

### Added

- Terminal with split panes in the Terminator style: split below or beside, close, move focus with Alt+arrow keys, draggable dividers.
- Runs natively on Wayland, with X11 as a fallback.
- Text selection with the mouse (double click for a word, triple click for a line), copy and paste with Ctrl+Shift+C and Ctrl+Shift+V, primary selection, box drawing characters, scrollback with the mouse wheel.
- Packages for Debian and Ubuntu (`.deb`), Fedora and AlmaLinux (`.rpm`), a tarball, an AppImage and an Arch package (`patina-bin`), all with signatures.
- Signed self-update: Patina checks GitHub for a newer version at start and every 24 hours, and installs it only after you confirm and only if the signature is valid. `PATINA_NO_UPDATE=1` turns the check off.

### Security

- Clipboard access by programs (OSC 52) is disabled.
- Window titles set by programs are taken as plain text and shortened.
- Pasted text is stripped of escape characters in bracketed paste mode.

[2.0.0-alpha.1]: https://github.com/chrweiss123/patina/compare/v1.0.0...v2.0.0-alpha.1
