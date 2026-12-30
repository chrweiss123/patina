# Security policy

Patina is a hobby project, licensed under GPL-3.0-or-later and provided as is,
without any warranty (see `LICENSE`). There is no security guarantee. The
measures below lower the risk; they do not rule out bugs.

The plugin SDK and the example plugins in `examples/plugins` are licensed under
`MIT OR Apache-2.0`, also without any warranty. A plugin is not covered by
Patina's licence or by this policy: Patina's protections against a plugin
(described under "Plugins" below) do not depend on how the plugin is licensed
or built.

## Supported versions

| Version                          | Supported |
|----------------------------------|-----------|
| 2.6.x                            | yes       |
| 2.0.x – 2.5.x                    | no (update to 2.6.x; relay protocol 2 needs Patina and patina-relay 2.3 or newer) |
| 2.0.0-alpha.N, 2.0.0-beta.N      | no        |
| 1.0.x                            | no (the update check offers 2.0; it reads the files of 1.x unchanged) |
| < 1.0                            | no        |

Only the latest release gets fixes. Please update before reporting. Alpha,
beta and release candidate versions (`X.Y.Z-alpha.N`, `-beta.N`, `-rc.N`) are
not releases: they are for testing. An installed pre-release of 2.0 is
offered 2.0.0 by the update check: update to 2.0.x.

Patina 2.3 and patina-relay 2.3 speak relay protocol 2, which is not
compatible with 2.0–2.2: relays and clients of those versions are refused
both ways. Update Patina and the relay together.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: open the
[Security tab](https://github.com/chrweiss123/patina/security) of the repository
and click **Report a vulnerability**. Do not open a public issue for a
vulnerability.

Helpful: the Patina version (`patina --version`), the distribution, the steps to
reproduce and what an attacker could achieve. Leave out any secrets.

What to expect: reports are handled on a best-effort basis, as time allows.
The answer comes in the private advisory; fixes go into a new release and are
noted in the changelog.

## Plugins

Plugins (see [Plugins](docs/plugins.md)) are the largest attack surface
Patina has: code from someone else that runs inside it. They are kept small:

- **Sandbox.** A plugin is a WebAssembly module run by Wasmtime 36 (LTS). It
  gets no WASI, so no files, network, programs, clock or randomness of its
  own (requests to approved servers are made by Patina on its behalf, see
  "Network right" below). Modules of API 1 and 2 get no imports at all; a
  module of API 3 may import exactly the five functions of its own key-value
  store (see "Plugin API v3 (2.0)" below). Every call runs in a fresh
  instance; for API 1 and 2 nothing (such as screen text) carries over to a
  later call, an API 3 plugin keeps only what it writes to its store. A
  call gets 128 MiB of memory, a fuel
  budget of 2·10⁹ and a wall-clock limit of 2 seconds (epoch interruption, so
  a loop of cheap but slow operations is stopped too). Input and output are
  bounded, the answer is strict JSON, traps and panics are errors. All plugins
  share one worker thread with a queue of 64 calls, started only when a plugin
  is enabled. A plugin that fails three times in a row (its own traps, invalid
  answers or time-outs) is suspended; a call that only waited behind another
  plugin and never ran counts against nobody.
- **Rights.** A plugin asks for rights in its manifest. At install, the
  review lists every right, server and channel the plugin requests, all
  pre-selected within the system policy; the user confirms the list once (and
  may deselect items first) and can revoke any right later. An update signed
  with the same key pre-selects only what it newly requests and keeps revoked
  items off; an update with a different key, or an unsigned file replacing a
  signed plugin, requires an explicit acknowledgement and starts with
  low-risk rights only and no servers. Administrators who want stricter
  defaults use `deny_rights` and `allowed_servers` in the system policy.
  `screen.read` gives the active pane's screen, only when you run one of the
  plugin's commands. A plugin with `screen.read` and `pane.send`, with `screen.read` and
  the network, or (API 3) with `screen.read` and `channel.publish`, is marked as
  **powerful** everywhere (from API 4 on, `menu.selection` and `hover.host` count like
  `screen.read`), and its palette commands say which it can do; the
  review warns when screen and network together let a plugin send what a pane
  shows to its servers, or screen and publishing let it put that into its
  channels through its store. `rule.events`
  (sensitive) gives a plugin the events of the user's rules that
  name it; `rule.suggest` lets it suggest rules (see "Rules" below). Both need
  manifest API 2. `files` and `programs` are known but always refused. Rights
  are checked at every action.
- **Text into panes.** A send is at most 4 KiB, holds no control characters
  other than tab and line feed and nothing that hides or reorders text, and is
  limited to 5 per 10 seconds (status hints to one per second). Text for a
  live pane or several panes (broadcast) always goes through a confirmation
  that shows the whole text, control characters made visible, and says
  whether Enter is pressed after it; the confirmed text goes only to the panes
  the question named, and if one of them left the broadcast meanwhile nothing
  is sent. Invisible characters show in a snippet's preview as they are sent
  (as "�"). Snippets from plugins never press Enter
  by themselves. A plugin snippet whose text holds a line break always goes
  through the same confirmation first, whatever the panes are, because without
  bracketed paste each line runs as it arrives; one-line plugin snippets are
  inserted at once.
- **Archive.** A `.patina-plugin` file is a strict tar subset: fixed member
  names, no paths, links or extensions, checked sizes and checksums (at most
  32 MiB, the module 16 MiB, the manifest 64 KiB). It is installed into
  `$XDG_DATA_HOME/patina/plugins/<name>/` (folders 700, files 600, written
  atomically, never through links).
- **Signatures.** Plugins can be signed with minisign. The key is remembered
  at the first install (trust on first use) and checked again on every load;
  the module's signature is bound to the manifest's, so parts of different
  versions do not verify together. Unsigned plugins and plugins whose key
  changed are shown in a warning box and can only be installed after ticking
  "I trust this plugin" / "I trust the new key". The key stays remembered
  after a plugin is removed, so an unsigned file of the same name later gets
  the step-down warning.
- **Network right.** A plugin of manifest API 2 may name up to eight servers
  in `[network]` (DNS names with an optional port; no IP addresses, wildcards
  or paths). The servers are part of the install review (pre-selected, see
  "Rights") and can be switched off one by one there or in the plugin's
  details. An update signed with the same key keeps the approvals; an
  unsigned file or another key starts with every server off, and an import
  ticks only those the other computer approved. The limits below are those of
  API 2; API 3 raises some of them (see "Plugin API v3 (2.0)"). Every request is checked
  before it is made: HTTPS only, an approved server and port, no user
  information or fragment, GET or POST with a body of at most 16 KiB, at most
  eight headers from a short allow-list; Patina rebuilds the URL from the
  checked parts. Certificates are checked against the system's CA bundle
  (Mozilla's roots when there is none); the proxy comes from the environment;
  no cookies, no compression, and redirects are never followed (a 3xx goes
  back to the plugin, and a new request passes the same check). Limits: ten
  requests a minute per plugin (refused ones count), two requests per answer
  and at most two rounds per exchange, 5 seconds to connect, 15 seconds per
  request, 30 seconds per exchange, 64 KiB per response body. Revoking a
  server, removing the token, switching the plugin off, removing it or a
  suspension ends its running requests at once, and their answers no longer
  reach the plugin.
- **API tokens.** A plugin of API 2 may ask for one token (`[secret]`: label,
  header, optional prefix, the servers it is for). Patina keeps it only in the
  system keyring (Secret Service, such as GNOME Keyring or KWallet, over an
  encrypted session), never in a file, the config, a log or an export; without
  a keyring nothing is stored. The item is bound to the plugin's name and its
  signing key. Installing an unsigned file, a file signed with another key or
  a version whose `[secret]` sends the token in another header, after another
  prefix or to other servers removes the saved token first (nothing is
  installed if the keyring cannot remove it); the review says whether the
  token stays. The plugin never sees the token: Patina adds it only to
  requests that ask for it and only for approved servers it is meant for, a
  plugin cannot set that header itself, and the token is replaced by `•••`
  wherever a response repeats it. Background requests never ask to unlock the
  keyring; only a click does. Limits: on Linux any program of your user can
  read Secret Service items (there is no per-application lock); a server that
  echoes the token re-encoded (base64, URL encoding) is not caught; the token
  is in Patina's memory while a request that carries it runs.
- **Data channels.** A plugin of API 2 may publish small JSON values in up to
  four channels of its own, always under its own name (`<plugin>.<channel>`),
  and read channels of other plugins only when you approve each channel for
  that reader. Only background calls publish, never a command or its
  follow-ups, so with API 1 and 2 screen text cannot flow into a channel (an
  API 3 plugin can, through its store: see "powerful" above). At most 16 KiB of
  JSON per value and one value per channel in 10 seconds; channels live in
  memory only and go when their plugin stops. A reader with the network right
  could send what it reads to its servers; that is why each channel is
  approved per reader and the page names the publisher.
- **Action log.** Every plugin action is logged with time, plugin, right, pane
  and outcome in `plugins.log` (state folder, rotated), never with its content.
  Network requests are logged with server, status, size and whether a token
  was sent (never path, query, headers or body); channel publishes with their
  size and reads with the number of new values (never the data).
- **Off switches.** `patina --no-plugins` or `PATINA_NO_PLUGINS=1` start a
  separate Patina without any plugin; `[plugins] enabled = false` switches all
  of them off. `patina --check-plugin <file>` checks a file and calls it once
  without installing it or touching the installed plugins; it reports servers,
  requests, token and channels but never sends a request or reads a token.
- **Plugin settings.** Settings fields of a plugin (`[[setting]]`, API 2) are
  checked against the manifest's rules when you save and when they are read;
  a stored value that is not valid any more falls back to its default. The
  values are kept in `plugin-settings/<name>.toml` in the config folder (mode
  600, outside the plugin's folder) and go to the plugin with every call. An
  update signed with another key, or an unsigned update of a plugin that was
  signed, starts them from the defaults (they are not handed to another
  publisher's file). Secret fields are kept in the system keyring like the `[secret]` token and
  never reach the plugin.

## Plugin repositories

A plugin repository is a folder on a web server with a signed list of plugins
(see [Plugin repositories](docs/plugins.md#plugin-repositories)). Patina comes
with the official one (<https://chrweiss123.github.io/patina/plugins/>, the
example plugins); the system policy and the user can add more.

- **Only on request.** Patina contacts a repository only when you press Fetch,
  Check (adding one), Install, Update or Replace, or when you turned on the
  daily check of the lists (off by default). Nothing is fetched at start or
  when the settings open, and nothing is installed without your review.
- **Transport.** HTTPS only, certificates checked against the system's trusted
  roots, no redirects followed (a moved repository is an error that names the
  new address), the proxy of the environment, no cookies, no compression.
  Timeouts (10 seconds to connect, 15 per read, 30 per list, key or signature,
  120 per plugin file) and size limits: the list 1 MiB, its signature and the
  key 4 KiB, a plugin file 32 MiB, at most 500 entries per list.
- **Pinned key.** Adding a repository fetches its minisign key and shows it;
  if you typed the owner's key, it must match. From then on the key is pinned:
  Patina never takes a new key from the server. A list signed with another key
  blocks the repository ("signed with a different key"); only removing and
  adding it again (after checking the new key) trusts another one. The
  official repository's key is the release key built into Patina
  (`assets/minisign.pub`).
- **Signed list, no rollback.** `index.json` must carry a valid signature of
  the pinned key whose trusted comment names the list's own `generated` time,
  so a signature cannot be moved to another list. A list older than the last
  one accepted from that repository is refused. A repository that fails one
  of these checks is blocked: its cached list is not used and none of its
  plugins is offered until a Fetch succeeds again. The cache (folder 700,
  files 600) is checked with the pinned key again whenever it is read.
- **Checksums and signed plugins.** Before anything is written, a plugin file
  must have exactly the size and SHA-256 of its entry, be a valid plugin
  archive, be signed (unsigned plugins cannot come from a repository) with the
  key its entry names, and its manifest must say the same as the entry (name,
  version, texts, API, rights, servers). Patina must be new enough
  (`min_patina`), a downgrade is refused, and so is a plugin signed with
  another key than the version installed before (install that one from a file
  if you trust the new key).
- **Plugin updates.** An update goes through the install review, which shows
  the changes: new rights, servers, channels to read and token fields, and
  what is no longer asked for. Rights of the installed version stay on when
  the update is signed with the same key, and new rights and servers are
  pre-selected; what you switched off stays off. Plugins from a trusted source
  skip the review (see "Plugin API v3 (2.0)").
- **Logged.** Every request is a line in the plugin action log (time,
  repository, what: key, list, signature or plugin; server, status, size,
  outcome), also one the system policy refused before it was made; never a
  path, query or body.
- **Policy.** `[plugin_repos]` and `[[plugin_repo]]` (see "System policy"
  below) are checked again before every request.

## Plugin API v3 (2.0)

Plugin API 3 is made for real plugins, such as a company
plugin that lists and filters the alarms of a monitoring system. Its stance:
the rights are explained in the manifest and confirmed once as a list at
install; after that there are no further questions, no confirmation per
function or call. Limits are generous and exist only against crashes, hangs
and filling memory or disk. What stays fixed: the WebAssembly sandbox,
network only to the servers named in the manifest, and no plugin can crash
Patina. Stricter settings belong in the system policy. Plugins of API 1 and 2
keep their old limits and behave as before.

- **Trusted sources.** A user can mark a plugin repository (address plus
  pinned key) or a plugin signing key as trusted; this is an explicit action
  with one confirmation that explains the effect. Plugins from a trusted
  source install and update without the rights review and receive the rights,
  servers and channels their manifest requests, minus anything the user
  revoked for the installed version, and always within the system policy
  (`deny_rights`, `allowed_servers`, `[[allowed_plugin]]`). Trust does not
  weaken verification: repository indexes are still checked against the
  pinned key, files against their entries (size, SHA-256, signing key), and
  signatures must verify. A changed signing key, an unsigned file replacing a
  signed plugin, and plugins from export files always get the review. Each
  trusted install is logged per right in the action log, and the rights stay
  visible on the plugin's tile. Administrators can disable or restrict trusted
  sources with `[plugins] trusted_sources`, `trusted_repos` and
  `trusted_keys`.
- **Timers and the clock.** Timers and the clock need no right: a timer only
  calls the plugin itself, never more often than every second or than the
  manifest's `timer_min_interval`, and its call can do nothing beyond the
  rights the user granted (timer calls never type into a pane). Every request
  carries the current time and the local time zone.
- **Larger calls.** Answers of up to 16 MiB, up to 64 actions per answer, up
  to 120 network requests a minute (still only to the approved servers) and
  128 MiB of memory per call are limits against crashes and loops, not new
  powers; the 2-second time limit per call stays, and grows only with the
  size of a large request.
- **Network.** Plugin API 3 raises the size of network answers a plugin may
  receive (16 MiB, up to 64 MiB if its manifest asks, shown as part of the
  network right at install) and lets plugins choose timeouts of up to 300
  seconds. The servers stay the approved ones of the manifest, HTTPS only, no
  redirects, tokens only to their servers. Compressed answers are unpacked by
  Patina within the same limit, so a gzip bomb stops at the limit. Large
  answers raise the plugin's memory limit for that one call in proportion,
  capped at 1 GiB; the WebAssembly sandbox and its time and fuel limits stay.
- **Key-value store.** Plugins of API 3 may import exactly five host
  functions, those of their own key-value store
  (`plugin-data/<name>/store.json`, mode 600 in a 700 folder). They reach no
  other plugin's data, no files and no network; memory passed to them is
  bounds-checked and a bad pointer ends the call. The store needs no right: it
  holds only what the plugin itself wrote. Limits (16 MiB per plugin, 1 KiB
  keys) only guard against filling the disk or the memory; administrators can
  lower them or turn stores off with `[plugins] store_mib` in the system
  policy. Stores are written atomically without following links, kept on
  updates (not on one from another publisher), removed with the plugin and
  never exported.
- **Notices, header element, desktop notifications.** Notices need no right
  and are limited to 10 a minute per plugin; the header element belongs to the
  right `status`; desktop notifications need the right `notify` (confirmed
  once at install, deniable via `deny_rights` in policy.toml), are limited to
  10 a minute, start `notify-send` without a shell with fixed options and
  `--`, and carry no markup. Every text a plugin shows is cleaned to one line
  without hidden characters, cut to fixed limits, always shown beside the
  plugin's name, and masked in presentation mode (desktop notifications
  included). Icons come only from Patina's own set. A click on a notice or
  header element runs a plugin command only as the palette would (right
  `palette`, only commands of the manifest).
- **Host subtitles and badges.** They are display text only. They are made
  one line, control, bidi and invisible characters are removed, they are cut
  to 160/24 characters, and presentation mode masks them. They never change
  how a host is connected, and they need no right beyond `hosts`.
- **Sidebars.** Plugin sidebars (right `panel`) are drawn by Patina; plugins
  never render anything themselves. A plugin answer is a JSON tree, checked
  strictly before anything is shown: a broken tree is refused whole with the
  place of the error, and limits on size, depth, rows and text guard against
  crashes and hangs, not against normal use. Every text goes through
  presentation-mode masking. Actions from a sidebar take the normal paths:
  opening a host is validated like the host picker, and live-host protection
  applies; text goes into the input editor and is never run without the user
  pressing Enter; a host or another sidebar opens, a line goes into the editor
  and a plugin command runs only in answer to something the user did in the
  sidebar (never to a selection or typing), and only with the rights confirmed
  at install. At most
  8 such actions per sidebar answer. Notices, the header element, desktop
  notifications and timers in a sidebar answer take the same paths, rights
  and rate limits as in any other answer. The `panel` right is confirmed once
  with the other rights at install and can be denied with `deny_rights`.
  Plugin API 4 adds, only in answer to something the user started: opening
  the plugin's own settings page; and only after a click in the sidebar (a
  button, tile or badge, a row action or a submit, not its opening): copying a
  text to the clipboard (right `clipboard`), which goes through the clipboard
  history (no secrets kept) and presentation-mode masking. `open_host` may choose a tab or a split and may
  mark the pane live; it can never lift the live-host protection. Sidebar
  answers may publish to the plugin's own channels (a sidebar call never
  carries screen content), and so may commands of a plugin without
  `screen.read`.
- **Forms.** Forms are declarative: a plugin sends a JSON description that
  Patina validates (generous limits against exhaustion: 500 fields, 5,000
  entries per list, nesting 4 deep) and draws itself; plugins never run code
  in the UI and only receive the values the user entered, as events.
- **Files.** A plugin has no file-system access. The answer to a
  user-started command or sidebar action may ask Patina to save a content or
  to let the user open a file. Patina shows its own dialog, and nothing
  happens without the user's confirmation there. Saving creates a new file
  with mode 0600 and never replaces an existing file or writes through a
  symbolic link. Opening reads only a regular file (no link is followed, no
  pipes or devices), checked against the plugin's extensions and size limit
  (at most 64 MiB; a file to save is bounded by the 16 MiB answer limit). The
  plugin receives only the chosen file's name, never its path or folder.
  Background calls cannot open the dialog, nor can the answer to a dialog the
  user cancelled, and in presentation mode the dialog's paths and names are
  masked. No separate right is needed because
  every use is confirmed by the user; the `files` right for direct access
  remains unavailable.

## Plugin API v4 (2.2)

API 4 lets a plugin add context menu entries, cards on host names, badges in
pane headers, entries in the header bar and shortcuts for its commands. Each is declared in the
manifest and is a right of its own (`menu.pane`, `menu.selection`,
`menu.host`, `hover.host`, `pane.badge`, `shortcut`, `status.bar`) in the
install review;
an API 3 manifest does not know them. A plugin gets only what the entry is
for: the selection only for a selection entry (`menu.selection`, off at
first), a host name only for a host entry or a card (`hover.host`, off at
first), never the user of `user@host`. A pane entry gets only whether the
pane is live. The console of an SSH tunnel has no plugin entries and asks for
no cards. Badges name hosts; Patina matches them to panes, so the plugin
does not learn which panes are open. Menu and hover calls make no network
requests. Every text is plain text in one line with length limits, prefixed
with the plugin's title where it could pass for Patina's, and masked in
presentation mode before it is cut. Hover calls run on a background thread,
one at a time per plugin, at most 20 a minute, with cards cached for a minute.
Plugin shortcuts never take a chord from Patina's own actions. Header bar
entries are at most two per plugin, name the plugin in the tooltip and can be
hidden by the user.

## SSH tunnels

Patina can start SSH port forwards (local `-L`, SOCKS `-D`, remote `-R`, see
[SSH tunnels](docs/tunnels.md)).

- **System ssh, no shell.** A tunnel runs the system's `ssh` (looked up in
  `PATH`, like ssh panes) with an argument vector, never through a shell. The
  options Patina adds are constants (`-N`, `ExitOnForwardFailure=yes`,
  keep-alives, `ConnectTimeout=20`, no connection sharing, `LogLevel=VERBOSE`);
  the tunnel's name never reaches the command.
- **Validation.** Host, jump host, target and user names are checked strictly
  (letters, digits, `.`, `-`, `_`, or an IPv6 address; never starting with
  `-`; no `%`), the listen address must be an IP literal and ports are numbers. Values
  only stand where ssh reads them as values (`-l`, `-p`, `-J`, the forward
  starting with the listen address), and the host is the only argument after
  `--`. The command is checked again, with the policy, right before it is
  built.
- **Only started by you.** A tunnel starts only on a click (Start, Reconnect,
  the palette entry); never at launch, after a network change, from a rule, a
  plugin, a session or a layout. Patina never reconnects by itself: a lost
  network or VPN only marks tunnels and ssh panes with Reconnect. The network
  check reads `/proc/net` only and opens no connection.
- **Ends on quit.** Quitting Patina stops every tunnel (it asks first while one
  runs). The console pane of a tunnel never joins a broadcast; plugins and
  rules never type into it.
- **Secrets stay with ssh.** Passwords, keys and host keys are handled by ssh
  in the console; Patina stores none. `tunnels.toml` is plain text (mode 600,
  written atomically, never through a link).
- **Policy.** `[tunnels]` can forbid tunnels, limit the kinds and require a
  loopback listen address (see "System policy" below); it is enforced where
  the ssh command is built, not only in the settings.
- **Remote tunnels.** A remote tunnel opens a way from the SSH host into this
  computer; the settings page always warns about it. Patina cannot control
  where the SSH server listens: with `GatewayPorts yes` in its `sshd_config`,
  sshd binds a remote forward to all its addresses whatever listen address
  Patina asks for, so `loopback_only` cannot guarantee a loopback-only port on
  the SSH host. To rule out such listeners, leave `"remote"` out of
  `allowed_kinds`.

## Persistent sessions

With "Keep shells running in the background" on (off by default, see
[Persistent sessions](docs/persistent-sessions.md)), Patina starts a session
service (`patina --session-daemon`) that keeps the shells while no window is
open.

- **Runs as you, offline.** The service runs as your user and opens no
  network connection, except with remote access set to "Also while Patina is
  closed" (off by default): then it reaches your relays and the direct path
  for your own devices only (see "Remote access, relays and live sharing
  (2.0)"). It ends with your login, when its socket or the runtime
  folder goes away, on SIGTERM, SIGHUP or SIGINT, when no shell and no window
  is left, and when the system policy forbids it (read again at every
  connection and every 5 seconds, also while no window is open; a Patina
  started under a forbidding policy tells a running service at once). A
  policy file that cannot be used at that moment (a line not understood,
  unreadable, too large, not UTF-8) only refuses new connections: the running
  shells stay until the file is fixed or forbids them.
- **Ends with the login.** With `XDG_SESSION_ID` the service watches that
  logind session (file gone or `STATE=closing`) if it is open when the service
  starts. Without it (for example when started from the desktop's launcher),
  or when it names a session that is gone or closing (left over from an
  earlier login), it watches the user file
  `/run/systemd/users/<uid>` and ends when the user is `lingering`, `closing`
  or `offline`, or no session of the user's own (`CLASS=user*`, not closing)
  is left; the user manager's and background sessions do not count. logind's
  files are only read (no link followed, at most 4 KiB, ids checked to be
  letters and digits), and the end must be seen twice in a row.
- **Only your user.** Its socket is `$XDG_RUNTIME_DIR/patina/sessions.sock`
  (folder 700, socket 600; no `/tmp` fallback, no abstract socket). The
  service checks the peer's uid (`SO_PEERCRED`) on every connection before it
  reads a byte and sends nothing to another user; the window checks the
  service's uid too.
- **Strict protocol.** Frames are bounded (64 KiB frames, 1 MiB layout, 256
  arguments, 512 variables, 16 KiB strings, 256 shells); a malformed frame
  closes only that connection. The protocol is fuzzed (`session_protocol`).
  A pane connection that hangs up while the shell's input backlog is full is
  drained (its `Kill` still counts) and let go; a pane whose own connection is
  full ends its shell over a control connection (`KillShell`, which any
  process of yours could already do by attaching).
- **Same user, same reach.** Like tmux or screen, any process running as you
  can attach to kept shells, read their output and type into them. Keep the
  feature off if that matters; administrators can forbid it with
  `[sessions] persistent = false`, which user settings cannot override.
  Closing a tab, also the last one, ends its kept shells; only "Keep running",
  SIGTERM/SIGHUP and a crash leave them for the next start.
- **Nothing new on disk.** The kept output (at most 4 MiB per shell) and the
  layout stay in the service's memory; its log has ids and counts only, never
  commands or output. `session.json` never holds the ids of kept shells.
- **Replay is inert.** Replayed output never answers terminal queries
  (DA, DSR, colours, size), never rings the bell and never triggers rules or
  "command finished" notices. OSC 52 stays off.
- **Programs as before.** Programs are started directly (argument vector,
  never through a shell), exactly as the window would have started them; host
  and user names keep their usual checks. Inherited descriptors are closed at
  the service's start, all sockets are close-on-exec, received descriptors use
  `MSG_CMSG_CLOEXEC`, and shells start with an empty signal mask, so Ctrl+C
  works in them. The service sets no umask of its own, so kept shells get
  yours like local shells (the socket, its folder and the log keep their
  explicit modes), and at its start it removes the AppImage and
  startup-notification variables (`APPIMAGE`, `APPDIR`, `ARGV0`, `OWD`,
  `DESKTOP_STARTUP_ID`, `XDG_ACTIVATION_TOKEN`), as the window does. It is
  started without the `ICED_BACKEND` a Patina set for itself (software
  rendering), so kept shells never inherit it.
- **Evidence logs** do not cover the time no window was attached.

## Shared ssh connections

A second host pane to the same host and user reuses the open ssh connection
(OpenSSH ControlMaster, see [Shared ssh connections](docs/ssh-sharing.md)).

- **Your configuration wins.** Patina adds `-o ControlMaster=auto -o
  ControlPath=$XDG_RUNTIME_DIR/patina/ssh/%C -o ControlPersist=<keep>` only
  when no ssh configuration file (`~/.ssh/config` of the passwd home and of
  `$HOME`, `/etc/ssh/ssh_config` and every file they include, also inside
  `Match`) mentions `ControlMaster`, `ControlPath` or `ControlPersist`, and
  only when all of them could be read for sure (bounded reads, limited depth
  and number of files; keywords read as ssh reads them; the cases that count
  as unreadable are listed in [Shared ssh connections](docs/ssh-sharing.md)).
  It only reads these files and never writes them; it does not run `ssh -G`.
- **No shell, constant options.** ssh is started directly; host and user are
  validated as for every pane and the host comes after `--`. Patina's options
  are constants plus the socket folder, whose path is limited to
  `[A-Za-z0-9/._-]` and 45 bytes.
- **Private sockets.** The socket folder `patina/ssh` in the private runtime
  folder is created 700 and checked for owner, mode and no link; there is no
  fallback outside `$XDG_RUNTIME_DIR`. ssh creates the sockets 600 and the
  master accepts only clients of the same uid. Patina never touches the
  sockets, nor your own ControlMaster sockets.
- **Same user, same reach.** While a shared connection is open, any process
  running as you can open sessions over it without logging in (as with
  ssh-agent). It ends after the keep time (default 5 minutes, at most 1 hour,
  never "forever"), at "Disconnect shared connection", and becomes unreachable
  at logout (the runtime folder goes away). You can turn sharing off or
  exclude host patterns; administrators can forbid it with
  `[ssh] connection_sharing = false` (checked where the command line is
  built). Tunnels and Teleport panes never share.
- **Control commands only on request.** Patina runs `ssh -O exit` or
  `ssh -O stop` (local control socket, 5 s time limit, bounded output) only on
  "Disconnect shared connection" and on the first connection to a host after
  a network loss whose shared connection Patina had opened in that run
  (Reconnect, Connect, "Reconnect all", a new pane, tmux); no polling. Logs name only the reason sharing was not used, never host, user or
  path.

## tmux integration

"Connect with tmux" attaches to tmux on an ssh host in control mode (see
[tmux](docs/tmux.md)).

- **One ssh process, no shell.** Each tmux connection is one ssh process,
  started directly; host and user are validated as for every host pane and
  come after `--`. Patina's options are the constants `-T -o BatchMode=yes -o
  ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=3` (no
  PTY, no password prompt; a dead connection ends within about 45 s, as for
  tunnels), preceded by the shared connection options exactly when a host
  pane to that host would get them. A detach tmux does not answer within 5 s
  ends the link with SIGTERM to its own ssh process group only; your own
  ControlMaster or ControlPersist processes are never signalled.
- **Nothing installed on the host.** The remote command is a fixed string
  with no host or user data that only runs a tmux already installed
  (`sh -c 'command -v tmux >/dev/null 2>&1 || exit 120; exec tmux -u -C
  new-session -A -s patina'`, tmux 3.2 or newer) and exits with 120
  otherwise, which Patina shows as a notice. No tmux option is set; only the
  session `patina` is created or attached, and it keeps running after a
  detach.
- **Fixed commands.** Commands sent to tmux are built from fixed words, tmux
  ids (`%N`, `@N`) and numbers only; typed and pasted text goes hex-encoded
  (`send-keys -H`), never as tmux command text, and never with a piece left
  out: once 1 MiB waits for ssh, the input waits (back-pressure), so tmux gets
  exactly what the paste confirmation and the live host guard checked. Window
  names from tmux are only shown (control and invisible characters removed,
  bounded length).
- **Same checks as any pane.** tmux panes go through the live host guard,
  paste confirmation, broadcast and evidence logs (with the same redaction);
  OSC 52 stays off. Answers to terminal queries come from tmux, not from
  Patina. A tmux pane has no local process or PTY; closing it detaches
  instead of killing anything. tmux tabs are never written to the session,
  crash recovery or layouts.
- **Bounded input.** Control-mode input is bounded (line 1 MiB, reply block
  20,000 lines or 8 MiB, layout 64 KiB with depth 16 and 64 panes, 50
  windows, names 256 characters, ssh error output 4 KiB) and the parsers
  (control lines, `%output` unescaping, layouts with checksum, reply blocks)
  are fuzzed (`tmux_control`). Input over a limit ends the connection with a
  notice; what Patina cannot use is skipped, never acted on.
- **Strict replies.** A reply block ends only with the `%end` or `%error` that
  repeats its `%begin`'s time, number and flags, so text shown in a pane (which
  `capture-pane` passes on raw) cannot end a reply early and be read as tmux
  notifications. A reply with no command waiting ends the connection as a
  protocol error.
- **Policy.** `[tmux] enabled = false` forbids the integration (checked when
  the palette is built and again before any connection or reconnection).

## Rules and automatic runs

Rules (see [Rules](docs/rules.md)) let output, a command's end, a connection
or a plugin channel cause an action. Since any program in a pane can print
text, the output is treated as hostile:

- **Who makes rules.** Only the user, in Settings → Rules or `rules.toml`, by
  accepting a plugin's suggestion one by one, or by fetching a team library
  (its rules always arrive switched off and never automatic). A rule Patina cannot use is
  kept but switched off with the reason, never a crash. An import lists the
  rules it adds or changes and marks new allow-list entries "Check".
- **Nothing is sent by output alone.** "Suggest" puts a command into the
  command line without Enter. "Run" asks first: the question shows the command
  (placeholder values highlighted), pane, host and LIVE; Cancel is the
  default, and Enter, Space and Tab cannot reach Run (only a click or
  Ctrl+Enter); the live host warning still follows. Only one rule command per
  prompt reaches a pane.
- **Automatic runs.** A command runs without asking only if the global switch
  is on (off by default, this computer only, never exported as on, switched
  off by an import), the rule allows it, the command is word for word on the
  allow list (so it holds no placeholder), the pane is no live host and the
  command does not go to a broadcast; the question names the first check that
  failed. Limits: a cooldown of at least 30 s, 3 runs per rule and pane and
  20 in all per 10 minutes (then automatic runs pause themselves), at most two
  automatic runs in a chain started by one command (the next one asks), and a
  rule's own command does not trigger that rule again. The header pill and Ctrl+Shift+Z pause everything
  at once. The system policy can forbid automatic runs.
- **Placeholders.** Values from the output (regex groups, `match`, `host`,
  `user`, `exit`) only go into the commands of "suggest" and "run", never into
  notices. Each value is cleaned of control and invisible characters, cut to
  256 characters and put in as one single-quoted shell word. Patina lexes the
  template like a POSIX shell and refuses a placeholder that does not stand as
  a plain word (inside quotes, after a backslash or `$`), where bash evaluates
  arithmetic or variable names (`$(( ))`, `(( ))`, `$[ ]`, `[[ ]]`, `${ }`,
  array subscripts, `let`, `declare`, `read`, `unset` and the like, `test -v`,
  `printf -v`, `wait -p`, `case`, a substitution as the command word), in the
  arguments of commands that run one as code, now or later (`trap`, `eval`,
  `source`, `.`, `alias`, `bind`, `compgen`, `complete`, `emulate`, `fc`,
  `sched`, `zstyle`, `watch`), after the `-c` of a command that names a shell
  (`sh -c`, `sudo bash -lc`, `find … -exec sh -c`, also `su -c`, `flock -c`,
  `script -c`), in the value of a variable the shell runs as code later
  (`PS0`, `PS1`, `PS2`, `PS4`, `PROMPT_COMMAND`, `BASH_ENV`, `ENV`, zsh's
  `precmd_functions` and the other hook arrays, also after `export` or
  `env`), and after `$( )`,
  backticks or `${ }` inside double quotes. Since the pane's shell is not
  known for sure and fish reads `\` and `\'` inside single quotes, a value
  holding a backslash or a single quote builds no command at all. Neither does
  a value with a backtick, `$(` or `${`: zsh evaluates the numeric arguments of
  `printf %d`, `shift`, `exit` and the like as arithmetic, quotes or not, and
  runs a substitution in the subscript of an array it always has
  (`printf '%d' 'path[$(cmd)]'`), as bash does for a variable declared as an
  integer. Neither does a value that starts with a dash: quoted or not, a
  command reads it as an option (`ssh {{g1}}` with `-oProxyCommand=…` would
  run a command locally).
  This holds for a placeholder in the middle of a word (`--x={{g1}}`) too, and
  a negative number is refused the same way. Not covered: the user's own
  aliases and functions that wrap such commands, a remote command of ssh
  (`ssh host cmd {{g1}}`: the remote shell parses the joined string again, so
  the quotes do not hold there), other programs that hand a string to a shell
  (`tmux new-window`, `xargs`), and commands that take a later plain argument
  as an option (for example `find … -exec`); those are up to the template's
  author.
- **Patterns.** Regular expressions run on an engine without backtracking
  (linear time), with limits on pattern size (256 KiB compiled), cache and
  scanned output (the first 256 KiB of a block); each search stops after
  25 ms, and all rules of one event get 50 ms. A stopped search is logged as
  over budget.
- **Rules from plugins.** A plugin with `rule.suggest` may offer up to 8
  rules in a strict format (unknown keys drop the suggestion; no keys for
  enabled, automatic, cooldown or origin). Each one is checked like a rule of
  the user, shown with its origin and must be accepted one by one; it is
  accepted without automatic runs, its plugin action can only reach that
  plugin, and a channel trigger only names a channel that plugin may read.
  The system policy can forbid rules from plugins.
- **Rule events to plugins.** A rule can hand its event to a plugin with
  `rule.events`; the command and values (screen text) are only included when
  the plugin also has `screen.read`, channel data only for a channel it may
  read. The answer may only show a status hint (no send, publish or fetch);
  one event at a time and at most 10 a minute.
- **Files.** `rules.toml` (config folder), `rules.log` (state folder, rotated,
  2 × 256 KiB) and `rule-suggestions` (state folder, handled suggestion ids)
  have mode 600 in folders with mode 700, are written atomically or with
  `O_NOFOLLOW`, and a link at their path is never followed. The rule log holds
  time, rule, pane, host (valid host names only), action and result, never
  output or commands.

## Evidence logs and the input editor

The evidence log (see [Evidence log](docs/evidence-log.md)) writes what a pane
shows to a file; the input editor (see [Input editor](docs/input-editor.md))
keeps the commands you send with it. Neither ever records keystrokes or
password input, and neither uses the network.

- **What an evidence log records.** Started by you, per pane (or for host
  patterns you set; off by default). It is fed only by the pane's output and
  the shell-integration marks: the commands as the screen shows them when they
  start, their output, exit codes and durations, host, user and pane, each line
  with its time in UTC. Never keystrokes, the line buffer, pastes, snippets,
  the broadcast input or the input editor's text. A password a program reads
  without echo is never output, so it is never in the log; when a remote host
  echoes the input after a line that asks for a password, the rest of that
  line is left out and a note says so. `patina.log` never gets a log path,
  host, user or content.
- **Files.** The log folder must be a real folder of yours (no symbolic link,
  not another user's) and is set to 700 if others have rights on it when a log
  starts. Logs and exports are created with `O_NOFOLLOW`, mode 600, and never
  overwrite an existing name. Listing, searching and reading open files with
  `O_NOFOLLOW | O_NONBLOCK`, take regular files only, are bounded (64 MiB per
  log, 1 GB per search, 100 000 folder entries) and never change rights. Saved
  command output and saved scrollback go into the same checked folder, with
  the same rules.
- **Opening a log.** "Open" shows a temporary copy (mode 600, in the private
  folder `$XDG_RUNTIME_DIR/patina/scrollback`), deleted when its pane closes and
  swept at the next start after a crash. The viewer (`$EDITOR` or `less`) is
  started directly, never through a shell, and never opens the original log.
- **Retention.** "Delete evidence logs after" (`[recording] keep_days`, off by
  default) deletes only regular files with a log's name that start with an
  evidence log's first line (`# Patina evidence log 1`, or `# Patina output
  log` for older logs) or are empty; never links, folders, other files or
  running logs. Each file is opened without following links, and at most 64
  bytes of it are read.
- **Redaction.** Redaction works only on an export or a copy; the original
  log is never changed after it was written. The built-in patterns and up to
  16 own regular expressions run on the rules' engine without backtracking, in
  linear time with size limits; a line whose search takes too long is replaced
  whole by `[REDACTED]` (fail closed), and overlapping finds are merged so no
  byte of a find survives. A private key is redacted also when its lines
  carry a tool's prefix (line numbers, file names, service names, diff signs).
  Own patterns that cannot be used (look-around, backreferences) are skipped
  with a notice when the settings are loaded, in the export view and when
  evidence is copied, never silently. It is best effort: it finds typical
  patterns, so check the preview. Markdown exports and copied blocks escape
  the header and context values (pane title, hosts, users), so a title set by
  a remote program cannot add links or images; commands and output are
  fenced. The export view shows only texts of the export's own
  rendering (the preview, the commands to choose and the log's name), redacted
  by the same pass with the categories ticked and the placeholders marked;
  "Show original briefly" shows the original only while it is held, is never
  saved and never changes what is copied or saved. Copies go to the app's
  clipboard only on your click (OSC 52 stays off).
- **Input editor.** Off by default. What it sends takes the path of typed
  keys: the live host confirmation (checked with the editor's own text;
  Cancel keeps the text in the field), the question before text with line
  breaks goes to several panes, paste cleaning on the way into the field.
  Control characters never reach a pane from the field, and nothing runs
  without Enter. It never takes the keys in full-screen programs or at
  password prompts (echo off, or a prompt asking for a password, passphrase,
  PIN or secret): there the keys go straight to the program. Ctrl and Alt keys
  it does not handle are dropped, never typed into the shell behind it. Rules
  and plugins keep writing to the shell directly, not through the field.
- **Input history.** The commands sent with the editor, per host, in
  `input-history.json` in the state folder: file mode 600 in a folder of mode
  700, written atomically, at most 2 MiB, read without following links (a link
  or a file that is not regular is neither read nor replaced). Never kept:
  input at password prompts, commands with a line starting with a space (as
  bash's `ignorespace`), commands with control characters, and commands held
  back by the live host question and cancelled. "This session only" or off
  deletes the file; one host's history or all of it can be deleted (asks
  first). It is not part of an export. Host keys are checked host names; at
  most 500 hosts and 4096 characters per command.
- **Context menu and settings.** Hiding context menu entries (`[menu]
  hidden`) is cosmetic: the actions stay in the command palette and on their
  shortcuts, and every safeguard runs as before; "Settings" cannot be hidden.
  The "Advanced" blocks of the settings never hold rows the system policy
  holds or security-relevant options. The settings search indexes only
  Patina's own texts (never hosts, snippets, profiles or tunnels) and keeps the
  query in memory only.

## Keyboard, crash recovery and file formats (1.0)

The kitty keyboard protocol, the crash recovery, software rendering and the
format versions of 1.0 (see [Compatibility](docs/compatibility.md),
[Session](docs/session.md) and [Files and formats](docs/formats.md)) add no
network access and record no keystrokes.

- **Kitty keyboard protocol.** Only a program that asks for it gets the new
  encoding; without flags every key sends exactly the bytes it sent before.
  The live host check, paste protection, broadcast and each pane's line buffer
  keep reading the classic key bytes, whatever a program asked for, so a
  dangerous command is held back exactly as before. A key that the classic
  encoding reads as another one (Ctrl+С or Ctrl+Ь on a Cyrillic layout, read
  as Ctrl+C or Ctrl+M) never clears, shortens or submits the checked line in a
  pane whose program gets the protocol's code for it: the line keeps its text
  and is marked uncertain, so the next Enter on a live host is still checked.
  The text field of a key report never carries a control character.
- **Shortcuts and held keys.** The key of a Patina shortcut, menu or dialog
  never reaches a program, neither as press nor as release; a program that
  asked for all keys as escape codes (flag 8) can see the modifier keys of the
  chord (Ctrl, Shift) go down and up. Releases go only to the panes that got
  the press. The list of held keys lives in memory only: when the window loses
  the focus, those panes get the releases and the list is cleared.
- **Keyboard-mode stack.** Patina undoes any keyboard-mode push past 256 per
  screen before the terminal core sees it, so a program cannot crash the pane
  through the core's own limit (alacritty_terminal 0.26 panics at 4096). The
  added pops are never written into an evidence log. The conformance job
  checks this end to end with 5000 pushes.
- **No screen read-back.** DECRQCRA, DECRQSS and similar reports are not
  answered, so a program cannot read what other commands printed. OSC 52 stays
  off, and the terminfo entry `patina` has no `Ms`. The entry is local
  packaging only: Patina never installs or copies it on other hosts, and host
  panes keep `TERM=xterm-256color`.
- **Crash recovery files.** The run marker `running` (process id, start time,
  whether the first picture was drawn) and, while "Restore session" is off,
  `recovery.json` (what `session.json` holds: layout, folders, host, user and
  ssh or tsh, tab names and colours; never output, commands or credentials).
  Only the Patina that holds the session lock writes them, and it keeps the
  lock until its clean end is recorded. State folder 700, files 600, written
  atomically, read bounded (256 bytes, 1 MiB) with `O_NOFOLLOW | O_NONBLOCK`
  and regular files only: a link counts as no file and is never followed or
  removed. A clean exit removes both only while the marker is still its own.
  No `recovery.json` is kept when the marker could not be written. Restoring
  opens host panes disconnected; nothing connects by itself. The session lock
  probe at start never blocks on a FIFO.
- **Software rendering.** When software rendering is asked for,
  `ICED_BACKEND=tiny-skia` is set in Patina's own process only, before any
  thread starts; programs in the panes get your original value back (or none).
  A value you set is never changed. The log names the renderer only, no
  adapter names or paths.
- **Pane limit.** At most 256 panes, and the panes holding a terminal (with
  the consoles of running tunnels and the panes of a group or restored tab
  still being built) stay within the open-file limit; it is checked wherever a
  terminal starts. So a huge host list, layout or session file cannot use up
  the file descriptors. Patina never raises the limit of open files.
- **Format backups.** Every file Patina writes carries a format version.
  Before Patina saves a file of an older format for the first time, it copies
  it to `<file>.format-<N>.bak`; a file from a newer Patina, or a plugin file
  whose format version cannot be read, is copied to `<file>.bak` first; a
  restored session that could not start every pane is copied to
  `session.json.bak`. These backups have mode 600 and are created next to
  their file with `write_new` (`O_CREAT | O_EXCL | O_NOFOLLOW`): never through
  a link, never over an existing file. They are never overwritten, never
  exported and never deleted by Patina (backups inside a plugin's folder go
  with the plugin). A link, folder or other entry at a backup name counts as
  taken; when no name is free, or a `.bak` holds other content, the save is
  refused (or `session.json` is left alone for the run). The old file is read
  with `O_NOFOLLOW | O_NONBLOCK`, a size limit and regular files only, and the
  comparison with an existing `.bak` never follows a link or waits for a FIFO.
  Log lines name only the kind of file. The admin policy is never written or
  migrated by Patina.

## Rights and the system policy (3.0)

Patina 3.0 has one rights engine and the system policy is written in its terms. What changed:

- **One decision point.** The system policy, the answers of the user and the defaults of the
  catalogue decide together; the strictest rule wins. The levels of the AI agent, the access
  of scripts to secrets, relay roles and device levels, and the plugin docks ask the engine.
  An engine never makes a 2.x level more open: a secret that asks stays asking, and a level
  that was blocked stays blocked.
- **New policy file, no compatibility.** `/etc/patina/policy.toml` needs `version = 3` and
  uses `[rights]` (`deny`, `lock`, `ceiling`, `only`, `never`). A file of the 2.x format, a
  rule Patina cannot read or a duplicate key gives the strictest policy. [System
  policy](docs/policy.md) has the table from the old keys to the new rules.
- **The question card.** A right that asks is asked on a card: one card per question, queued
  (at most 4 per plugin, 32 in all), its Allow buttons armed only a moment after it appears and
  again after the window got the focus, ended when the plugin goes away. A locked right is
  refused, not asked.
- **Stored answers.** `rights.toml` in the config folder: at most 256 KiB and 2000 entries,
  read strictly, written atomically; unknown rights are dropped with a notice, an unreadable
  file is set aside as `rights.toml.broken`. An answer the policy forbids does not count.
- **The log.** The decision log of the engine (2000 lines) holds names of rights, subjects and
  resources, never secret values, commands or reasons.

The description of the policy below is that of 2.x; where it names keys such as
`deny_rights`, `allowed_servers` or `[plugin_repos]`, read the rule from the table in
[System policy](docs/policy.md) instead.

## System policy

An administrator can limit Patina for every user of a machine with
`/etc/patina/policy.toml`: plugins, their rights, servers, stores, trusted
sources and repositories, SSH tunnels, automatic rule runs and rules from
plugins, updates, evidence logs, the input history, persistent sessions,
shared ssh connections, tmux, the AI assistant, the pane VPN, remote access
and live sharing, and team libraries. [System policy](docs/policy.md) lists
every key.

- **Trusted file only.** The file is used only if it is a regular file owned
  by root that only root can change, and `/`, `/etc` and `/etc/patina` are
  owned by root and only root can change them (group and others may not
  write: mode `& 022 == 0`, which also catches ACLs that grant writing). The
  check walks the path through open folder handles with `O_NOFOLLOW` and
  checks the open file, so no link and no rename in between can swap it. A
  file that fails is ignored, with a notice: whoever can write it could write
  a lax policy as well.
- **Fail closed.** A trusted file that cannot be read completely (no
  permission, larger than 64 KiB, not UTF-8) or has a line Patina does not
  understand gives the strictest value of every setting until it is fixed:
  every feature the policy covers is off (no plugins, no update checks, no
  evidence logs, no AI assistant, no pane VPN, no remote access, no team
  libraries, and so on) and every right is denied. A value Patina does not understand makes that one setting as
  strict as possible; a setting it does not know (from a newer version) is
  ignored and reported. `patina --check-policy` shows what applies and every
  problem.
- **Fixed path.** No environment variable or option changes the path; tests
  use a constructor that exists only in test builds and never read `/etc`.
  The policy is read once at start (changes apply from the next start); only
  the session service reads `[sessions]` again while it runs.
- **Enforced where it happens.** The plugin review and the install refuse a
  plugin that is not allowed; loading skips it (a plugin allowed by its key
  still has its signature checked with that key); every plugin action goes
  through the rights check, which includes the policy; every plugin request is
  checked against the allowed servers right before it would be made; every
  repository request is checked against `[plugin_repos]` before it is made;
  the ssh command of a tunnel is not built when `[tunnels]` forbids it; an
  evidence log does not start (by hand, by the shortcut or automatically) when
  `[recording]` forbids it, and the input history is neither read nor written
  when `[input_editor]` keeps it off the disk; the
  update install refuses, and so does the root step that pkexec starts (it
  reads the policy with the same check). `[ai]`, `[vpn]`, `[remote]` and
  `[library]` are checked by their feature before it connects or starts (see
  the sections below). The settings only show it (greyed
  out, "Set by the system policy"). The user's own choices stay in their
  files and count again when the policy allows them.
- **Limit.** The policy binds Patina, not the user: a user can run another
  build of Patina without it. It is a guardrail against accidents, plugins
  and remote parties, not a sandbox against the local user.

## Analysis features (2.0)

- **Runbooks.** Runbooks ([docs](docs/runbooks.md)) may come from third
  parties and are parsed as untrusted input (256 KiB, 200 steps of at most
  4096 bytes; steps with control or invisible characters or in an unclosed
  code block are left out, never cut; fuzz target `runbook_parser`). Patina
  never runs a runbook step on its own: each step needs an explicit
  confirmation showing the exact command and target pane, then takes the paste
  path with the broadcast questions and the live host guard. Variable values
  are cleaned and single-quoted as one shell word, and refused where quoting
  would not protect them. Evidence log notes record the step as written, never
  the variable values.
- **Watch mode.** Watch mode ([docs](docs/watch-mode.md)) sends a command the
  user entered into that pane's own shell at the chosen interval, only after
  the user pressed Start, never to other panes and never during a question
  about the pane. On a live host it starts only after the user confirmed it in
  the form, and only for that host; a pane that becomes live later, or moves
  to another live host, stops the watch. Output stays in
  memory (at most 100 runs / 4 MiB) and is not written to disk.
- **Log highlighting** (off by default) colours text in the terminal and
  nothing else. Program output can never trigger an action through it. The
  clipboard is written only when the user clicks a highlighted text, never
  through OSC 52, and text with control or hidden characters is never copied.
  IOC list files are read locally and never written; only regular files are
  read, with size, entry and line-length limits checked before and while
  reading (fuzz target `ioc_list`). IOC file paths are machine-specific and
  are not exported.
- **Table view.** The table view reads command output that a program printed.
  Its CSV and JSON readers only run on outputs up to 4 MB, keep at most 10,000
  rows and 100 columns, and refuse JSON nested deeper than 32 levels before the
  parser runs (fuzz target `table_parser`). Control and invisible characters
  are removed from every cell. The data stays in memory while the view is
  open; nothing is written or sent. The CSV copy puts a `'` before cells a
  spreadsheet would run as a formula (`csv_formula_guard`, on by default).
- **Case files.** Case files (`<recording folder>/cases/*.jsonl`, see
  [docs](docs/case-file.md)) contain commands and their output as shown on
  screen and may contain secrets; they are stored unredacted in a folder with
  mode 0700 as files with mode 0600, opened without following symbolic links.
  Every entry carries a SHA-256 hash over a length-prefixed canonical form of
  its values and the previous entry's hash. The chain makes later changes
  visible (changed, removed, reordered or spliced entries, a cut last line); it
  does not prevent them, and whole entries cut off at the end or a rewrite
  with new hashes can only be detected by comparing the entry count and head
  hash with a copy kept elsewhere. Patina never appends to a case file whose
  chain does not check. Case files are treated as untrusted input: line
  length, file size, entry count and every value are bounded and validated
  before use (fuzz target `case_file`). Redaction applies to exports only; an
  export in which something was redacted carries no hashes (a redacted value
  with few candidates could be found again by hashing each candidate), an
  unredacted one carries every hash of the file. Appending holds an
  exclusive `flock` on the case file and checking a shared one, so two Patina
  processes cannot chain onto the same entry; the card shows the entry count
  and head hash to note elsewhere and compares a noted head with the file.

## Comfort features (2.0)

- **Presentation mode.** Presentation mode ([docs](docs/presentation-mode.md))
  reduces accidental disclosure on a shared screen: Patina masks IP addresses,
  host and user names, tokens, passwords, private keys, e-mail addresses and the
  user's own patterns in the terminal text, in every text of its own interface
  (cards, panels, lists, menus, notices, pane headers, titles, the window title,
  desktop notifications) and in everything copied from the terminal. Images
  are hidden: kitty graphics and Sixel images in panes (also those shown
  before the mode was switched on) and the file browser's image preview show a
  neutral box instead. All interface texts are built with one set of text
  widgets that mask while the mode is on (tests keep the toolkit's own text
  widgets out of the code). An input field that
  holds a find shows its value as dots; multi-line editors draw finds invisible.
  Detection uses the evidence log's redaction patterns on the linear regex
  engine with a time limit per line; a line that cannot be searched in time is
  masked whole (fail closed). The masking is display-only: programs in the
  panes, the shell, logs, recordings, case files and saved files keep the real
  data, and plugins reading the screen get the real text. Not masked: short
  host or user names Patina does not know, a value cut at the edge of a shortened text,
  desktop dialogs and other applications. Detection is pattern-based and can
  miss secrets in unusual shapes. It is no access control. Masked values are
  never logged.
- **Workspaces.** Workspaces (`workspaces.toml`, mode 0600) hold only names,
  host entries and plain-text environment variables, never secrets. Variables
  are checked like those of profiles and are handed to new local shells
  without a shell in between. Switching a workspace opens its hosts in the
  "Open hosts" dialog, and nothing connects before the user presses Open.
  Exports leave out workspace variables and workspaces that name hosts of lists
  marked "Only on this device". The file parser is bounded and fuzzed
  (`workspace_file`).
- **Job overview.** The job overview shows command texts read from the screen
  only while it is open, cleaned to one line and cut; they are never logged or
  saved, and nothing in a row is a link.
- **Git info and the GitHub plugin.** For local panes Patina reads the Git
  state of the pane's folder with exactly three read-only commands
  (`git config -z --show-scope --list`, `git status --porcelain=v2`,
  `git log -1`), started without a shell, with fixed arguments,
  `--no-optional-locks` / `GIT_OPTIONAL_LOCKS=0` (no index rewrite),
  `GIT_NO_LAZY_FETCH=1` and an empty `GIT_ALLOW_PROTOCOL` (no fetch of missing
  objects in partial clones, also with older Git), `GIT_TERMINAL_PROMPT=0` and
  `--no-show-signature`, each with a time limit and an output cap, on a
  background thread. Nothing the repository's own configuration names runs:
  `core.fsmonitor=false`, an empty `clean` and `process` command for every
  filter driver the repository defines (a driver name with `=` makes Patina
  skip the folder), and `safe.bareRepository=explicit` against a bare
  repository checked in as plain files. It never fetches, pulls, pushes or
  writes, never looks at panes of hosts, tmux panes or panes with ssh in the
  foreground, skips folders the user cannot read and relies on Git's
  `safe.directory` for repositories of other users. Plugins only get the branch and the remote's host and path
  (never credentials from the URL) with the right `pane.git`, which is off at
  install and logged at every hand-over. The official GitHub plugin contacts
  only `api.github.com` (an approved server, off until the user approves it),
  sends it the repository path and branch, and uses a token only from the
  system keyring that Patina adds to its requests; the plugin never sees the
  token, and it is never logged.
- **Host cockpit.** The reachability check opens a TCP connection to the ssh
  port of a host only when the user asks for it (or, with `hosts.auto_check`,
  off by default, to the first 20 hosts shown), sends nothing and closes it at
  once. Hosts behind ProxyJump/ProxyCommand and Teleport hosts are not checked
  directly. Address and port come from Patina's own reading of
  `~/.ssh/config` and `/etc/ssh/ssh_config`; where that cannot be sure (a
  `Match` block, `CanonicalizeHostname`, unknown `%` tokens, an unresolvable
  `Include`), the host is not checked and `ssh -G` (which evaluates
  `Match exec` and so runs commands) runs only when the user clicks "Resolve
  with ssh -G" for that one host. `~/.ssh/config` is never written; tags are
  stored in `host-tags.txt` (0600) beside the config file. Connect uses the
  host picker's validated argument vector, never a shell.

- **File browser (SFTP).** The file browser ([docs](docs/file-browser.md))
  reaches a host only when the user opens it, with `ssh -s … sftp` started
  without a shell. Host and user are checked as for every host pane. It uses
  the host's shared connection when Patina shares one; otherwise the user's key
  or agent, with `BatchMode=yes`, so ssh never asks for a password or host key.
  Every reply of the server is checked against fixed limits (256 KiB per
  packet, 4096 bytes per name, 5000 entries per folder, 64 KiB text and 1 MiB /
  2048 px image previews) before it is used. A reply to another request is
  refused, and names that are not a single plain path component are never
  shown or acted on. Nothing on a host changes unless the user uploads,
  renames or deletes; rename, delete and replacing an existing file always ask
  first, and delete never recurses. Downloads go into a new private file
  (0600, `O_EXCL`, `O_NOFOLLOW`) and get their name only when complete; an
  existing name is replaced only after a yes, and a link at that name is
  replaced itself, never followed. "cd here" only types the command; it never
  presses Enter. The parser is covered by the fuzz target `sftp_replies`.

- **File preview (3.0).** The preview pane ([docs](docs/file-preview.md)) only
  reads. A file of this computer is opened as a regular file only (`O_NOFOLLOW`,
  `O_NONBLOCK`; devices, pipes, sockets and procfs are refused; a link is
  followed only for a path the user typed or chose). A file on a host is read
  over the file browser's SFTP code with the size checked first and the path
  never in a shell string. At most 8 MiB, 100 000 lines and 4000 characters
  per line are read; JSON, YAML, CSV and Markdown readers have fixed limits on
  depth, values, rows and cell size, and YAML anchors, aliases and tags are
  never expanded. A Markdown link goes through the link checks, a remote image
  is never fetched, and pictures are decoded as PNG only with pixel limits.
  Host names and pictures are masked in presentation mode. The readers are
  covered by the fuzz targets `preview_markdown` and `preview_structured`.

## AI assistant (2.0)

- **AI assistant.** The assistant is off until you switch it on and approve a
  provider. Each provider (Ollama or an OpenAI-compatible API) is a network
  target you approve for its exact URL. Only HTTPS is allowed, or plain HTTP to
  this computer (localhost, 127.0.0.1, ::1), with no redirects. A changed URL
  needs approval again and drops the provider's classification level. Every
  request passes one gate in the code that checks the policy (`[ai] enabled =
  false` forbids the assistant entirely), the master switch and the approval
  before any connection is made. Only what you attach by hand (output lines, a
  command block, a selection) is sent, together with your question. The chat
  shows it before sending, and pane and host names are not added. Answers are
  treated as untrusted text: commands from them are only put into the input
  line, never with Enter. Multi-line commands are offered only without control
  or hidden characters and only where the shell cannot run them line by line.
  API keys are kept in the system keyring and sent only in the Authorization
  header to their provider, and only to the URL they were saved for (a
  fingerprint of it is kept with the key; a changed URL drops the key, and a key
  saved for another URL is refused). They never go into files or logs, and a
  provider error that repeats the key is shown with it masked. The request log
  (`ai-requests.log`, mode 600, folder 700) records time, provider, model,
  purpose, sizes and result, never content. Data sent to a cloud provider leaves
  your computer under that provider's terms; use a local model for sensitive
  output.
- **Pane text is data (2.2).** Attached text, files and command output go to the
  model in a fenced block it cannot close (the fence is longer than any run of
  backquotes in the text), marked as data, and the fixed instructions tell the
  model never to follow instructions in it. Text that reads like an instruction
  to an AI gets a "possible prompt injection" notice. Answers show their
  Markdown, but a link in them is shown as text with its address and never
  opens on a click.
- **AI agent mode.** By default the agent never runs anything by itself: every proposed
  command needs the user's approval in the rule-run confirmation (Cancel is the
  default, only a click or Ctrl+Enter runs, live hosts get their warning, the
  command goes to one pane only). Only commands that pass Patina's read-only
  allow-list are offered, on local and ssh panes alike, and the check is
  repeated right before the command is written. The agent reads files only
  inside the folder the user chose ([docs](docs/ai-agent.md)): every path is
  resolved below the opened folder one component at a time (`openat` with
  `O_NOFOLLOW`), hidden names and `..` are refused, symbolic links are never
  followed (also not ones swapped in while it reads), and only regular files
  are read (never devices, FIFOs or sockets), bounded in count and bytes and
  off the window's thread. Stop
  ends only the agent's own command, and only while the shell integration still
  marks it as running: the pane's foreground process group, and only when it
  runs a program of the agent's command line. It gets SIGTERM, then SIGKILL
  after two seconds if it is still in front; on an ssh host Stop types Ctrl+C
  instead of ending the connection. In a pane whose shell marks no commands,
  Stop never signals or types into the pane; it says the command may still be
  running. The output of a command is sent to the provider only when the user
  sends it for that step. All agent requests pass the same provider approval and
  request log as the chat; `[ai] agent = false` in the system policy switches
  agent mode off.
- **AI agent rights (2.2).** The rights "Allow list" and "Autonomous" let read-only
  commands run without the dialog, and send their output by itself. "Allow list"
  matches a command only word for word and never one with `;`, `&`, `|`,
  redirections, `$`, backquotes, parentheses, braces, backslashes or line breaks.
  "Autonomous" starts only after a warning, lasts at most 15 minutes (checked
  right before each command, so it never runs past its time), ends with Stop, and
  marks the panes of the run in red. On a live host and in a broadcast every
  command needs the dialog at every level. After a possible prompt injection in a
  file or output (also one hidden with invisible characters or lookalike letters,
  in English or German), no command of the run runs without the dialog. With
  `[rules] allow_automatic = false` neither "Allow list" nor "Autonomous" is offered, and a run that
  stops at its limits ends "Autonomous" as Stop does. The read-only check refuses
  tabs (a shell without bracketed paste completes at them and joins words), and a
  command with letters beyond ASCII only goes to a shell with bracketed paste (an
  older line editor in a C locale reads such bytes as Meta keys that edit the
  line). The same holds for every text a rule, runbook step, snippet or plugin
  sends with Enter into a shell without bracketed paste: tabs go as spaces, text
  with letters beyond ASCII is not sent. The read-only
  check and the final check before writing apply at every level, and
  `[ai] agent_forbid` in the system policy forbids levels (a value it does not
  understand forbids all but "read").
- **Classification levels and redaction.** With classification levels on, Patina
  sends a request only when the provider's level is at least the level of the
  data, which is the highest level of the panes, hosts, broadcast groups and
  workspace it came from. Unclassified data counts as the highest level, a
  provider without a level as the lowest, and a renamed level as unclassified.
  The check runs in one place, before any connection; refusals are logged with
  the level and never with content. Redaction replaces what the evidence
  redaction finds in every text of a request before it leaves; it is on by
  default for tokens and passwords (the user can switch it off or choose more
  categories). A system policy can limit providers to listed hosts and hold
  levels and redaction on. Levels and redaction protect only what Patina sends:
  they do not classify what programs in the panes do.
- **Semantic search.** Off by default. Pieces of the input history, evidence
  logs and case files are sent for embedding only to an approved Ollama provider
  whose URL is on this computer (`localhost`, `127.0.0.1`, `::1`). The AI
  request gate refuses embedding requests to any other provider, approved or
  not, and the system policy `[ai] enabled = false` disables it. The index in
  `$XDG_STATE_HOME/patina/search/` (folder 0700, files 0600, written atomically,
  read without following links and with size limits, checksummed) holds vectors,
  pointers (file name and record or entry number, history host and time) and
  64-bit fingerprints, never the text. Vectors and fingerprints can still reveal
  something about the text (for example, confirm a guessed command), so the
  index is protected like the evidence logs. Results re-read their sources;
  nothing of a result is written to the log.
- **Documentation upload (BookStack, Confluence).** Off until you set it up
  in the documentation card ([docs](docs/ai-docs.md)). It goes only to the
  wiki or Confluence site you approved by its exact address (`https://`, or
  `http://` only to this computer; a changed address must be approved again),
  with no redirects followed, and only after a confirmation that names the
  target and the page title (and the Confluence space). Pages are created
  with `POST /api/pages` (BookStack) or `POST /rest/api/content`
  (Confluence); a page address shown is built from the approved address,
  never from one the server names. The token or credential (BookStack: API
  token; Confluence Cloud: e-mail and API token; Data Center: personal access
  token) is kept only in the system keyring (slots `docs:bookstack`,
  `docs:confluence`), bound to the address it was saved for (another address
  drops it, and one saved for another address is refused), sent only in the
  `Authorization` header and removed from any error text (also in base64 and
  after an echoed `Basic` or `Bearer`). `wiki.toml` and `confluence.toml`
  (mode 0600) hold addresses, the book or space and parent page, never a
  token or e-mail. Markdown for Confluence is converted locally: HTML in it is
  escaped, links go only to `http`, `https` and `mailto`, and the output is
  always well-formed XML (fuzz target `confluence_storage`). Documentation
  files (also `.xhtml`) are created new with mode 0600, never written through
  a symbolic link, and an existing file is written over only after a
  confirmation.

## Network comfort and VPN (2.0)

- **Drag and drop.** A file dropped on a local pane only types its path, quoted
  as one POSIX shell word, into the pane's input; Patina never presses Enter,
  and a path with a control or invisible character (line break, escape,
  direction mark) is refused. A file dropped on a pane that Patina connected to
  an ssh host is uploaded only after the user confirms the target folder in a
  card; the upload uses the file browser's SFTP client (`ssh -s … sftp` without
  a shell, `BatchMode=yes`, on the host's shared connection), creates new files
  with O_EXCL and mode 0600, replaces an existing file only after a second
  answer, and on a host marked live needs Ctrl+Enter or the red button.
  Cancelling removes the partial file only if the upload created it. The drop
  reaches exactly the pane under the pointer, never a broadcast. tsh and tmux
  panes and local panes running their own ssh/tsh take no drop. Presentation
  mode masks host, file names and folder on the card.
- **Password filler.** Patina reads passwords from the system keyring (Secret
  Service) only after a click or Ctrl+Shift+Alt+K at a password prompt of the
  focused pane, never by itself. It searches by attributes and shows only
  labels; searching never unlocks the keyring. On this computer an offer
  requires a program that really reads without echo; on the far side of ssh the
  prompt's text could be forged, so only passwords of the host the pane is
  connected to are offered, and never for a prompt that names another host or a
  key file. Right before typing, Patina checks that the same pane is still
  focused at the same prompt. The password is written directly to the pane's
  PTY, bypassing broadcast, the line buffer, histories, comparison, runbooks,
  recordings, the evidence log, case files, the clipboard and the session file.
  An entry that is empty, longer than 1024 bytes or contains a control character
  (such as a line break) is refused. Patina overwrites its copy after writing;
  the D-Bus library's own decryption buffers are not overwritten. In
  presentation mode the offer shows neither host, user nor labels. Entries of the
  vault and of the password managers of the Secrets page are offered only while
  the vault is unlocked and the manager is: a lock (or an unlock) renews the
  offer with the next message, so an offer on screen never outlives the lock.
- **Serial consoles, telnet and mosh.** Patina opens a serial device itself,
  only paths in `/dev/tty*`, `/dev/rfcomm*` or `/dev/serial/` named in a
  profile, with `O_NOCTTY` and close-on-exec, and claims it exclusively
  (`TIOCEXCL`) while the pane is open. It never answers terminal queries towards
  the device, never changes group memberships (the permission hint is text only)
  and never installs anything. Serial profiles (`serial.toml`, mode 600) hold no
  secrets. mosh and telnet are external programs started with a validated
  argument vector (`--` before the host), never through a shell; mosh is offered
  only when installed, and `mosh-server` on the host is mosh's own check. Telnet
  is unencrypted: a telnet pane only connects after an explicit Connect and
  shows "Telnet – unencrypted" in its header for as long as it exists. A serial
  line is not encrypted either.
- **VPN for a pane.** A pane VPN runs that pane's shell in an unprivileged user,
  network and mount namespace (no root, no setuid helper). Inside it there are
  only the loopback device and the tunnel device with the routes of the
  profile's AllowedIPs, so nothing leaves the pane while the tunnel is down.
  The tunnel device comes to Patina over a socket from the pane's start
  helper; Patina takes it only from the pane's own process (the kernel names
  the sender), never from another program that inherited the socket. It
  separates the network, not local services: socket files of programs outside
  (an ssh ControlMaster opened outside the pane, D-Bus, `systemd-run --user`)
  stay reachable and send over the normal network. The
  WireGuard packets are encrypted by Patina (boringtun) and sent only to the
  endpoints of the profile the user started. DNS inside the pane uses the
  profile's servers through a `resolv.conf` mounted only inside the namespace;
  the sockets of local resolvers are hidden (when that fails, the shell does
  not start) and `/etc` is never changed. The namespace isolates the network,
  not the files; so that no shell or connection outside is reached through a
  socket file, the pane also hides tmux's and screen's socket folders,
  Patina's runtime folder (except the shell integration) and the session bus
  (`DBUS_SESSION_BUS_ADDRESS` is removed), and does not start when that
  fails. Still reached outside the tunnel: an ssh connection shared with
  `ControlMaster` from your ssh configuration that is already open outside
  the pane (Patina shows a notice when such a configuration is found), and any
  other service listening on a socket file that connects on your behalf.
  Private
  and preshared keys are kept only in the Secret Service keyring, never in
  `vpn.toml` (mode 600), logs or exports. Imported `.conf` files are parsed with
  size limits, and commands in them are never run. The system policy can forbid
  the pane VPN or limit its profiles and endpoints. When a settings import
  removes VPN profiles, their keys are deleted from the keyring; keys of
  profiles that remain are never touched. The `.deb` and the `.rpm` install an
  unconfined AppArmor profile (needed on Ubuntu 23.10 and later) that only
  allows `/usr/bin/patina` to create user namespaces and restricts nothing
  else. The tarball and the
  AppImage carry a copy with install notes; for the AppImage it should only be
  used on a root-owned unpacked copy, never on a wildcard path.

## Team library (2.0)

- **Only on request, only to the address you entered.** Patina reaches a team
  library only through the system `git`, only on the user's click (or when
  Patina starts, if the user switched that on for the library), and only at the
  URL the user entered. The system policy `[library]` can forbid libraries or
  allow only listed URLs.
- **git without a shell.** git is started directly with an argument list, with
  `--` before positional arguments. URLs (https, ssh, scp form, file and
  absolute paths only; never `ext::` or another `::` transport, never plain
  `http://` or `git://`, never a leading dash, never a password in the URL, no user name in https URLs) and
  branches are checked first. `GIT_TERMINAL_PROMPT=0` and ssh in batch mode mean
  no hidden passphrase or host-key prompts. A fixed set of Patina's own `-c`
  options applies (`core.hooksPath=/dev/null`, no fsmonitor, no symlinks,
  `protocol.ext.allow=never`, `transfer.fsckObjects=true`); nothing from the
  repository's content becomes configuration. `GIT_*` variables from Patina's
  environment are removed, except the identity, askpass and the user's own
  `GIT_SSH`/`GIT_SSH_COMMAND`; a `core.sshCommand` from the user's global or
  system git config is used with `-o BatchMode=yes`. Every call has a timeout
  and an output cap, and runs off the window's thread. A fetch may grow the
  private clone to 256 MiB at most; beyond that git is stopped, the clone
  removed and nothing applied.
- **Nothing is checked out.** The clone is bare. Items are read from git's
  objects: only regular files of the documented layout, at most 256 KB each,
  1000 items and 16 MB per library; links, submodules and other files are
  skipped. Fetched items are read with the same readers and limits as Patina's
  own files. A publish is one commit pushed without force.
- **No silent changes.** Nothing is applied before the user has seen the list
  of changes, and a conflict with a local edit always needs an explicit choice.
  Rules from a library always arrive switched off and never automatic, and a
  library update never changes that local switch.
- **No stored secrets.** Patina stores no password or token for libraries; git
  uses the user's ssh agent or credential helper. Library state is kept in a
  folder with mode 0700: Patina's own files in it have mode 0600, and the bare
  clone inside is written by git under that folder. Only counts and kinds are
  logged.

## Host info (2.1)

- **Text from others is only shown.** `host-info.toml` may come from a team
  library. It is read with a size cap (256 KiB, 500 entries); an entry that
  breaks a rule is left out and the file is then never rewritten. Texts keep only
  line breaks and tabs: control and invisible (direction) characters are removed.
  The Markdown subset renders headings, lists, emphasis, code and links; nothing
  in a note runs or is sent anywhere.
- **Links open only on a click.** Only `http`, `https` and `ftp` addresses are kept
  (`links::validate_link`, checked again before opening); they open through the
  same opener as other links, as one argument without a shell. Nothing opens when
  a card shows. A label that names another host, an international host name or
  user information in the address asks first, as for a link in the terminal.
- **Presentation mode** hides the texts and links of every entry (a note may hold
  anything); only the level and the name, masked as usual, show.

## Remote access, relays and live sharing (2.0)

Remote access lets your other Patina devices reach this one, to watch, type or
open sessions ([pairing and devices](docs/remote-devices.md),
[relays and the direct path](docs/remote-paths.md)). Live sharing shows one
pane to paired devices or a guest ([live sharing](docs/sharing.md)). Both run
over relays you run yourself ([patina-relay](docs/relay.md)) or a direct path
in your LAN or WireGuard network. The end-to-end protocol `patina-link` is
specified for review in [Protocol of remote access](docs/protocol.md). The
design rule is the highest level that is technically possible: every
connection is post-quantum (hybrid with a classical algorithm, so it is never
weaker than the classical one alone), end to end, mutually authenticated and
forward secret.

### Threat model

- **A malicious or compromised relay** sees random per-relay addresses, the
  daily contact addresses of pairings, frame sizes and timing, the access key
  a connection uses and the client's IP address while it is connected. It can
  drop, delay, reorder, replay or inject frames, and deny service (devices
  notice and switch to another relay). It cannot read or change what is typed
  or shown, learn a device's identity, keys, name or rights, link a device's
  addresses at two relays, connect to a device, or get a recorded handshake
  answered again. It learns how many paired devices may reach a device (the
  number of contact addresses), not which, and it can link the contact
  addresses a device uses at that relay, also across days.
- **A network attacker** between a device and a relay, or on the direct path,
  can do what a relay can. Towards a relay it can also attack the outer
  layer, TLS 1.3 with a hybrid post-quantum group; the direct path has no
  outer layer. The end-to-end layer relies on neither. Before a device
  proves anything, the relay signs the connection with its pinned identity
  key, bound to the TLS connection, so a man in the middle is detected
  before an access key is used.
- **A future quantum computer ("harvest now, decrypt later")** that breaks
  X25519, Ed25519 and ristretto255 does not open recorded sessions: they stay
  confidential while ML-KEM-1024 or FrodoKEM-1344 holds, and every handshake
  also mixes in a 256-bit secret from pairing. Signatures are hybrid
  (Ed25519 + ML-DSA-87, both must verify), root keys are hash-based
  (SLH-DSA), symmetric keys have 256 bits. CPace in pairing is not
  post-quantum; it only confirms the code, and the pairing keys come from the
  hybrid key exchange as well.
- **An unpaired device or a scanner** gets no answer at all, on a relay and on
  the direct path: no error, no dialog, nothing that shows the device is
  there. Repeated attempts are braked (from 1 second up to 15 minutes per
  source, with bounded memory); the brake guards handshakes only, so frames
  of an established session are never refused by it. A pairing code serves one attempt, and CPace
  allows one guess per attempt; a wrong guess uses the code up.
- **A paired device that turns malicious** gets only what its grant allows,
  and the target alone decides: rights are clamped to the trust level, every
  message is parsed with limits, and every key or paste frame is checked
  against the connection's current rights. Blocking it ends its connections
  in both directions at once. A device paired as "Own device" with every right
  can do what you can do in your shells: give that level only to your own
  devices.
- **The device whose kept shells you open** sends a list and terminal output.
  The list is parsed with limits (at most 256 shells; a name or host at most
  48 bytes, refused with a control or invisible character); the output goes
  into a terminal that answers no queries back to it, as for tmux panes. Such
  a tab cannot be shared onwards: who may see that shell is the other device's
  decision.
- **A guest** pairs with a one-time code and digit comparison, needs a
  confirmation on every connection and only watches. Its right to type is a
  ceiling: it counts only after the sharer allowed it in that share, and it
  ends with the share, the guest's time, the screen lock, the idle time and
  the emergency stop. A guest always has an end.
- **A stolen laptop or keyring.** Private keys and pair secrets are only in
  the system keyring. Whoever holds the unlocked keyring can connect as that
  device until it is blocked on the others ("Block" acts at once) and its
  relay access keys are revoked (`patina-relay revoke`). Forward secrecy keeps
  sessions recorded before the theft closed; the limit of identity hiding is
  under "Deviations" below.

Out of scope: a compromised operating system of an endpoint, traffic analysis
by size and timing (frames are not padded), and denial of service by a relay or
the network.

### How it is protected

- **Handshake.** pqIKpsk1 with key confirmation: the IK pattern of PQNoise
  (Angel, Dowling, Hülsing, Schwabe, Weber, CCS 2022) with the hybrid KEM, the
  Noise `psk1` modifier with the pair secret and a third message. The
  initiator's identity is only ever sent encrypted. The pair secret
  authenticates the first message, and the responder stores its timestamp
  before it answers, so a recorded first message never gets a second answer;
  a timestamp more than an hour ahead of the responder's clock is refused,
  never stored. The protocol version and the offered suites are in the
  transcript hash, and only the one suite with all three key exchange methods
  is accepted (no downgrade).
- **Key exchange.** Triple hybrid in every handshake, key update and pairing:
  ML-KEM-1024 (FIPS 203), FrodoKEM-1344-SHAKE (ISO/IEC 18033-2 Amd 2, the
  salted variant) and X25519. The secrets, ciphertexts and public keys of all
  three go into one SHA3-256 hash with a domain label: the n-component KEM
  combiner of Giacon, Heuer and Poettering (PKC 2018), in the shape of the
  universal combiner of the CFRG hybrid KEM draft. A connection stays
  confidential while any one of the three holds. A key or message without all
  three components is refused.
- **Why FrodoKEM.** ML-KEM rests on lattices with module structure; FrodoKEM
  rests on plain LWE, without ring or module structure: a second post-quantum
  assumption on unstructured lattices, which an attack on the structure of
  ML-KEM's lattices would not reach. The BSI recommends it (TR-02102-1), and
  European guidance on the post-quantum transition names it as a conservative
  choice. Classic McEliece is deliberately not used: its keys of up to 1.3 MB
  do not fit an interactive handshake, and the BSI advises against it for new
  developments since October 2026. HQC is a candidate for a further component
  once its standard is final. The price is size (handshake messages of about
  107 KB) and time (a few FrodoKEM operations of about 5 ms per handshake).
- **Keys and signatures.** Each device has an SLH-DSA-SHA2-256s root key
  (its hash is the fingerprint peers pin at pairing), a hybrid device key
  (Ed25519 + ML-DSA-87, bound as in the composite signatures draft) signed by
  the root key, and a hybrid KEM key signed by the device key. Keys can be
  renewed (the KEM key weekly by itself); an older chain is refused. Expanded signing keys are wiped after
  each use. Patina's own copies of one-time codes (pairing codes, relay
  invitations, guest codes) are wiped when dropped; the copies the toolkit
  keeps while it draws or edits them (input fields, shown text) and the
  clipboard are not.
- **Sessions.** ChaCha20-Poly1305 with 256-bit keys, a replay window of 4096
  frames, and key updates with fresh post-quantum key material after 10
  minutes, 1 GiB or 2³¹ frames; data stops at 15 minutes, 2 GiB or 2³² frames
  without an update. Every error caused by a received message before
  authentication is silent.
- **Pairing.** A typed code (12 characters, a 40-bit secret) or a QR code (a
  256-bit secret and the fingerprint of the device that shows it), confirmed
  with CPace (draft-irtf-cfrg-cpace) and an 8-digit short authentication
  string on both screens. The digits use commit-then-reveal (Vaudenay's
  SAS-MCA, as in ZRTP): a man in the middle who knows the code gets both
  screens to match only with a chance of 10⁻⁸ per attempt. Pairing meets on a
  relay both devices registered, or, when the user starts it, directly: the
  showing device listens on its approved direct addresses (the same checks as
  the direct path) for one connection, at most 10 minutes, and the other
  device connects to the address the user typed. A silent connection ends the
  attempt after 30 seconds; 3 failures within 10 minutes stop new listeners.
- **Relays.** A relay is untrusted for content (see above). Patina contacts
  only the relays the user registered or the system policy presets, never one
  on its own. The relay's hybrid identity is pinned from the invitation link,
  or shown for comparison before anything is stored. Access keys are per relay
  and separate from the device identity; they are signing keys that never
  leave the device, and the relay stores only a hash of their public half, so
  a leaked relay configuration or state folder grants nobody access.
  Addresses are derived from a key of their owner: nobody can register or take
  over another device's address without a valid proof of that key (and a
  held address also needs its holder's takeover guard, see below). Contact
  addresses can only be computed by the two devices of a pairing; they change
  daily, differ per relay, and are given back within 30 seconds when a device
  is blocked or removed. Patina offers only hybrid post-quantum groups to
  relays and reverse proxies, so the access key is never sent to one without
  a hybrid post-quantum TLS group; there is no switch to allow classical TLS.
- **The relay program.** TLS 1.3 with only the hybrid groups
  SECP384R1MLKEM1024 and X25519MLKEM768 (a configuration that asks for
  classical groups does not start), 256-bit ciphers, a fresh
  ML-DSA-87 certificate at every start and no session resumption. It stores
  only hashed invitations and access-key verifiers, logs only time, key and
  volume (never the client address), bounds every connection's buffers,
  limits connections and bandwidth per key and per address (IPv6 per /64),
  and brakes failed attempts. Behind a reverse proxy it reads the client address only from the
  one configured header. A held address is taken over only with a proof of the
  holder's takeover guard, a key derived from the device's own address key
  at that relay (the same device back from sleep or with a new access key;
  its old connection is closed then). An address key alone or a shared
  access key is not enough, so neither a paired device nor anyone who knows
  a typed pairing code can take over a contact address or a rendezvous.
  Addresses of clients before 2.0.0-beta.2 (no guard) are never taken over. Revoking a key ends its connections within seconds,
  even when the device stops reading. It refuses a state folder that others
  can read and makes its changes durable. The container runs distroless as
  user 65532, read-only, without capabilities and with a seccomp profile; its
  base images are pinned by digest. The systemd unit is hardened too (its
  own user, a read-only system, no capabilities, a system call filter).
- **Devices and trust levels.** Only the target decides, never the relay.
  Levels: Own device (no confirmation; rights as ticked), Trusted (a
  confirmation on every connection; view and type only in sessions shared with
  it) and Guest (as above). The confirmation card's default is Deny, and
  without an answer the connection is refused after a minute; at most 4
  questions wait. Rights of running connections can only be narrowed, and
  blocking takes effect at once. `devices.toml` holds public data only. Every
  pairing, connection, decision, rights change and block goes into the
  evidence log of remote access on both sides, naming devices by name and
  fingerprint, never a key or a code.
- **Live sharing.** The sharer alone decides. Viewers get the screen as rows
  after presentation masking, never PTY bytes or a program's escape
  sequences. A viewer's input is taken only after an explicit release in that
  share and a check of the connection's current rights for every frame, and
  it passes the live host guard and paste cleaning like your own. A paired
  device can keep at most 8 offers waiting. A new peer key turns the
  connection red and holds sharing, and every key or paste across it, until
  the user answers; a connection whose outer layer is not post-quantum ends
  at once. A hint comes before sharing a pane on a flagged
  host or with a VPN. The emergency stop ends every connection, share, offer
  and guest code at once, whatever the policy says.
- **Direct path and session service.** The direct path is off by default and
  binds only the addresses the user approves, checked in canonical form
  (`0.0.0.0`, `::` and `::ffff:0.0.0.0` are refused); it sends nothing on its
  own and does not answer unknown devices. Connections that have not passed
  the handshake take at most 16 of its 32 slots, 4 per IPv4 address or IPv6
  /64 and 8 per IPv6 /48, for 20 seconds each. Only one process holds the device key: the window
  that holds the window lock, or the session service while no window is open. The
  session service admits only your own devices (nobody is there to confirm
  others) and writes the evidence log too.
  The module `relay` (Settings → Modules) switches all of it off: shares,
  offers and device sessions end, the window's remote end stops with every
  listener and relay connection, the device key leaves the memory, and the
  session service reads `modules.toml` and starts no remote end while the module
  is off.
- **Policy keys.** The system policy's `[remote]` table can switch remote
  access off (`enabled`), preset, allow or forbid relays (`preset_relays`,
  `relays`, `forbidden_relays`), forbid the direct path (`direct_path`), lower
  the highest trust level (`max_trust_level`), bound guests
  (`max_guest_minutes`), require a security key for every device
  (`require_security_key`), forbid sharing, guests or flagged panes (`sharing`,
  `guest_sharing`, `share_flagged`). The post-quantum outer layer needs no key
  (an old `outer_pq_only` is ignored). A value that is not understood makes
  its setting as strict as possible.
- **Security key.** Per paired device, a security key (YubiKey or another
  FIDO key on USB) can be required before every connection with it, either
  way. Before an outgoing handshake, and before an incoming one is let in
  (own devices included, before any rights are given), the key must sign a
  fresh random 32-byte challenge with its user-presence flag set (the
  touch); Patina checks the ECDSA P-256 signature against the public key
  stored at setup in `devices.toml`, and the evidence log names every refusal.
  No key, no touch within 30 seconds, another key, a missing presence flag
  or a wrong signature refuses the connection; a key entry that does not read
  leaves the device out. The card offers only "Deny" while it waits, and an
  answer cannot skip the touch. The session service (nobody there) refuses
  such devices without asking the key. Patina speaks FIDO U2F (CTAP1) over
  `/dev/hidraw` itself (no extra crate): only devices whose
  HID report descriptor has FIDO's usage page are opened, answers are
  bounded, and nothing but U2F register and authenticate messages is sent.

### Cryptographic dependencies

- `libcrux-ml-kem`: ML-KEM-1024 (FIPS 203) in the hybrid key exchange;
  formally verified (libcrux, hax/F*).
- `frodo-kem`: FrodoKEM-1344-SHAKE (salted; ISO/IEC 18033-2 Amd 2), the
  second post-quantum KEM; RustCrypto, checked against the official KATs, not
  independently audited.
- `libcrux-curve25519`: X25519 in the hybrid key exchange; formally verified
  (HACL\*).
- `libcrux-ml-dsa`: ML-DSA-87 (FIPS 204), the post-quantum half of the device
  signatures; arithmetic, NTT and encoding formally verified.
- `libcrux-ed25519`: Ed25519 (RFC 8032), the classical half of the device
  signatures; formally verified (HACL\*).
- `slh-dsa`: SLH-DSA-SHA2-256s (FIPS 205) for root keys and certificates;
  RustCrypto, no unsafe code, not independently audited.
- `libcrux-chacha20poly1305`: ChaCha20-Poly1305 (RFC 8439) for all session
  traffic; formally verified (HACL\*).
- `libcrux-sha2`, `libcrux-hkdf`: SHA-512 and HKDF-SHA-512 for the key
  schedule and signatures; formally verified (HACL\*).
- `libcrux-sha3`: SHA3-256 and SHAKE256 for the KEM combiner, key seeds and
  fingerprints (libcrux, not yet verified).
- `curve25519-dalek` 5.1: ristretto255 for CPace in pairing. The CPace code is
  our own (draft-irtf-cfrg-cpace, checked against its test vectors); the
  AVX-512 backend is refused at build time.
- `rustls` with `aws-lc-rs` (AWS): Patina's only TLS stack, its provider
  always set explicitly. TLS 1.3 to relays and in the relay with only the
  hybrid post-quantum groups;
  every other HTTPS client (update check, plugin network access and
  repositories, AI providers, documentation uploads) offers X25519MLKEM768
  first, then SECP384R1MLKEM1024, and classical groups only for servers
  without a hybrid one. AWS-LC is always built from the locked source. Team
  libraries use the system `git` with its own TLS. `rcgen` makes the
  relay's throwaway ML-DSA-87 certificate.
- `ring` is in the build only because `boringtun` needs it for one
  constant-time comparison; it is no TLS or crypto provider anywhere, and
  `cargo deny` refuses it everywhere else.
- `minisign-verify`: the Ed25519 signature check of updates and plugin
  repositories.
- `getrandom`, `zeroize`, `subtle`: randomness of the operating system, wiping
  secrets, constant-time comparisons.
- `x25519-dalek` 2 (through `boringtun`): WireGuard of the pane VPN, unrelated
  to remote access.

### Deviations from the strictest choice

- **Unverified implementations.** SLH-DSA (`slh-dsa`) and FrodoKEM
  (`frodo-kem`) come from RustCrypto: no formally verified implementation
  exists, and neither crate has an independent audit. Both are checked
  against official known-answer tests, and each is one of several layers
  (FrodoKEM next to ML-KEM-1024; SLH-DSA only signs certificates).
- **Own CPace implementation.** The CPace code is Patina's own. It follows
  draft-irtf-cfrg-cpace-21 over curve25519-dalek's ristretto255 and is
  checked against the draft's test vectors. CPace only confirms the code;
  confidentiality rests on the hybrid KEM as well.
- **Curve25519 rather than Curve448.** The classical halves use X25519 and
  Ed25519 because only those have formally verified code (HACL\*). The
  composite signature draft registers ML-DSA-87 only with Ed448, P-384 or
  P-521, so the pairing with Ed25519 uses its own label
  (`PATINA-MLDSA87-Ed25519-SHA512`).
- **Relay certificate ML-DSA-87 only.** rustls has no hybrid certificate
  signatures. The certificate is throwaway; the relay's pinned identity is
  hybrid and signs the TLS exporter of the connection.
- **Behind a reverse proxy** the outer TLS is the proxy's (it must offer a
  hybrid post-quantum group, see "Relays"), so the relay's identity proof
  cannot be bound to it. It is still signed and checked.
- **No ACME.** The relay is identified by its pinned key, not by a public
  certificate; behind a reverse proxy the proxy does ACME.
- **Container and seccomp** are tested only in CI, on x86_64; the profile
  refuses 32-bit ABIs on purpose and is untested on aarch64.
- **Identity hiding of IK.** The initiator's identity is encrypted to the
  responder's static KEM key. Whoever later gets that key can learn which
  devices started recorded handshakes, not what the sessions carried
  (forward secrecy). The window that runs remote access renews the KEM key
  weekly and deletes the one before, so a stolen key exposes at most the
  handshakes since the last renewal; but only once every paired device
  (blocked ones too) holds the current key, so a device that has not
  connected since then holds the renewal back.
- **Clocks.** Handshake timestamps must grow per peer, and a timestamp more
  than an hour ahead is refused; contact addresses overlap by an hour around
  midnight UTC. Clocks of paired devices must therefore stay within an hour
  of each other.
- **Security key.** The touch proves presence at this device only: it is
  not a second factor of the connecting device. U2F means ECDSA P-256 only
  and no user verification (PIN); the attestation and the signature counter
  are not checked, so a cloned key is not detected. Whoever can write
  `devices.toml` can take the requirement off (as they can change any
  device) or put another key in; with the policy's `require_security_key`
  some key is still needed.

## Relay management and sharing (2.3)

With the one-time admin code a relay gets a team: devices are approved,
blocked or given roles, rights and features, and members share snippets and
runbooks in end-to-end encrypted folders on the relay
([relay](docs/relay.md), [management](docs/relay-management.md),
[sharing](docs/relay-sharing.md),
[protocol](docs/protocol.md#relay-management-and-shared-storage)).
A member is a device's access key at that relay; no device identity reaches
the relay. Every change is an entry in a signed, append-only team log that the
relay and every Patina client check with the same rules.

**The trust anchor.** Roles at the relay decide who may use the relay and
who may manage it. They never decide who gets or hands out folder keys,
because the relay, and whoever holds its admin code, can make any device a
member or an Admin. There is no global "trusted" mark: a folder key goes
only to a device that the sender itself checked end to end. Each Patina
client's **checked set** is:

- itself;
- every member that is bound to a device it paired with (the 8-digit
  comparison) at the level **Own device** or **Trusted** now (not a guest,
  not blocked, not after the end of a time-limited pairing, with a security
  key if the policy asks for one): the member publishes a binding, a
  signature by its device key over the relay, its member id and its storage
  key, and only a peer that pinned that device key at pairing can check it.

Nobody confirms devices for others. Whoever creates a folder makes its key;
a subfolder only a member that counts in the parent creates (the relay
refuses others), because to the parent's readers it is part of that folder.
Per folder, the log also says who **counts** there, the same for every
client: the creator from the creation, and a member once a *different*
member that counts wraps it a key of an epoch that counts (an epoch counts
only if its starter counted when it started it). Any loss of read access
takes a member out. Wrapping a key for oneself, an epoch of one's own and a
relay role never make anybody count.

A client wraps folder keys only for members of its checked set that may read
the folder and count there, and for a new recipient only after a person
clicked "Confirm device" for it in that folder (that wrap makes it count);
nothing is handed out on its own. It accepts a key only if itself or a
member of its set wrapped it, that member counted at the wrap, the epoch
counts and the key matches its commitment, and it hands on only keys it
accepted. Objects whose writer is not in the set are shown as unverified
and not opened.

**The first admin**, made with the admin code, is an Admin like any other at
the relay, and that alone gives it no keys and no say over keys. It can
create folders of its own; it gets into other members' folders only when a
member that paired with it confirms it there. It cannot create a subfolder
in a folder where it does not count either. An epoch it starts in
somebody else's folder, also one it wraps for members, does not count: no
client uses that key or wraps a key for it because of it. Pairing two of your own
devices gives the second one your folders (after your click), not other
people's. The steps are in
[Sharing over a relay](docs/relay-sharing.md#first-steps).

### Threat model of the team

- **The relay operator sees metadata:** folder ids and the shape of the
  folder tree, member verifiers (hashes of access keys), the display names of
  approved devices and of invitations, roles, rights, features and settings,
  who handed keys to whom (the wraps are entries in the log), object ids,
  versions, padded sizes and times of every change, traffic volume and timing,
  and IP addresses while devices are connected. **It does not see** folder or
  object names, contents, folder keys, storage keys, device keys or any
  plaintext. A binding is only a signature: the relay holds no device key to
  check it with, so it cannot tell which device a member is, nor link the
  members of one device at two relays.
- **The operator can deny service:** withhold log entries or objects, serve
  an older version of a single object, drop traffic or stop the relay.
- **The operator can smuggle devices in.** It can issue an admin code
  (`patina-relay admin-code`) and make a device of its own Admin (the log
  shows such an admin as `admin-by-code`), and it can add access keys to the
  relay's configuration. Such a device can then do what its role allows at
  the relay: approve devices, change rights, block or remove members, force
  a new key epoch. **Without an end-to-end check by the sender it gets no
  folder key and reads no content:** no client checked it, so no client
  wraps a key for it, accepts a key it wrapped, or opens what it writes.
  What it can do with its role is disturb: block or remove members, or start
  an epoch that honest clients refuse to use, until an honest manager's next
  write renews the key. That holds also for a device a member paired with:
  being checked is not enough, it must count in the folder.
- **The operator cannot** forge a member's action or a binding, read shared
  content, get a folder key unless a member who paired with its device wraps
  one for it, or change the history a client has seen without that client
  noticing. It can show a client that has never connected another branch of
  the log (trust on first use); a client that knows the log refuses a
  rollback or a fork, because it pins the first entry and the newest head it
  verified.
- **A member that turns malicious** can do only what its role, rights and
  features allow; the same rules run on the relay and in every client, so an
  entry that breaks them is refused on both sides. Nobody grants more than
  they hold, the last Admin cannot be demoted, blocked or removed, and only
  Admins change the rights of someone who already manages that folder
  (co-managers of a subfolder included). A member can hand the keys it holds
  to the devices it checked itself (see "Accepted limits of the team").
- **A removed or blocked member** is refused by the relay at once (open
  connections end within two seconds), drops out of every checked set and
  gets no key of a later epoch.
- **A loss of access is final for the keys.** When a member loses read
  access to a folder (rights taken or inherited away, demoted, blocked,
  removed), its confirmation in that folder is void, whoever gives the
  access back (an Unblock, which any Admin can append, also an admin by
  code; rights; an epoch the operator, the member itself or another member
  that does not count starts for it): it gets the folder's keys again only
  after a new "Confirm device" by a device that checked it and counts there.
  Objects it wrote under a key it got before the loss stay unverified. A
  relay that withholds or reorders entries cannot turn an honest client's
  older decision into such a key: every wrap is checked again on the state
  it is finally signed on (see "Keys only after a confirmation").

### How the team is protected

- **Signed hash chain.** Each entry carries the SHA-384 of the one before. The
  member signs it with its access key, committing to the head it saw, and the
  relay countersigns it with its identity key; both are hybrid signatures
  (Ed25519 + ML-DSA-87, both must verify). The relay verifies the whole log
  when it starts and does not start on a damaged one; every client verifies
  the whole log with the same `State::apply` and pins the first entry and the
  newest head per relay. The relay accepts an entry only from the
  connection's own access key and within ±600 s of its clock. A client keeps
  what it verified across jobs (cache and head pin, also when a job stops at
  its 64 MiB or time limit), so a big log takes several syncs the first time
  but never blocks a device; a fork or an entry that does not verify keeps
  nothing of that job.
- **Bindings and confirmations.** A binding is a hybrid signature by the
  device key of the device's identity (the key that paired devices pin), with
  its own context, over the relay's fingerprint, the member id and the hash
  of the member's storage key; it cannot be moved to another member, relay or
  storage key; a new storage key needs a new binding. Only paired devices
  with the level Own device or Trusted count (not guests, not blocked
  devices, not after the end of a time-limited pairing, and the system
  policy's level cap applies). Unpairing or blocking a device, or the end of
  its pairing, takes its member out of the client's checked set at once.
- **Folder keys.** 32 random bytes per folder and epoch, wrapped for each
  reader's storage key (a fresh key per relay, its secret in the device's
  keyring) with the hybrid KEM (ML-KEM-1024 + FrodoKEM-1344 + X25519) and
  HKDF-SHA-512 bound to the relay, folder, epoch and recipient.
- **Key commitment.** The entry that creates a folder and the entry that
  starts each later epoch carry
  `SHA3-256("patina-team-key-commit-v1" ‖ relay ‖ folder ‖ epoch ‖ key)`.
  A client refuses an unwrapped key that does not match (it is neither used
  nor kept, and the user is told), and only a member that holds an epoch's
  key (it received it, created the folder or started the epoch) may wrap it
  for others. So neither a co-manager nor the relay, by ordering entries,
  can hand a reader a different key under an existing epoch.
- **Keys only after a confirmation.** Wrapping a key for a new recipient,
  also for a paired one, needs "Confirm device" in that folder. Only members
  of the client's checked set that read the folder now and count in it get
  its keys without a click: in a rekey, and on a sync when they lack the
  current key (after a new storage key, or after another manager's rekey
  that left them out because it did not check them); older keys only on
  "Confirm device". Who held the previous epoch does not count: anyone with
  MANAGE, an admin by code too, can start an epoch for anyone, but only an
  epoch started by a member that counts is used, and only a client that
  counts in a folder starts one there. A cached key is checked again against
  its wrapper on every use, so unpairing takes effect without a restart.
  Every wrap is checked again on each state it is signed on (also after a
  `Stale` answer, when the log moved): the recipient is Active, reads the
  folder, is in the checked set, lost no read access there since the list
  was made (for "Confirm device": since the log position the click carries,
  that of the page the notice was shown on, so a loss a later refresh
  brought in voids the click) and, in a rekey or re-wrap, still counts. A
  recipient that fails gets nothing, and such a click says "Not confirmed".
- **Objects and names.** XChaCha20-Poly1305 with a random 192-bit nonce per
  encryption and per-folder keys from HKDF-SHA-512; the associated data binds
  folder, object, version, epoch and writer, and the writer signs the whole
  envelope with its access key. Folder names are padded to 64 bytes and
  contents to multiples of 256 bytes. Clients open an object only if its
  writer is in their checked set, is Active with write access now and got that
  epoch's key in a way that counts (it created the folder, started the epoch
  while it counted, or got a wrap that counts) after its last loss of read
  access to the folder; the relay refuses other objects already. Names of devices, invitations, folders and objects refuse
  control and Unicode format characters (bidi controls, zero-width
  characters), so one name cannot render as another.
- **Epochs and rekey.** When a member who held a folder's key loses read
  access (removed, blocked, demoted, rights changed), the relay refuses writes
  to that folder until a manager hands a new random key (the next epoch) to
  the remaining readers. Clients write only with a key they accept (see
  above); a manager that counts in the folder and has none renews the key
  first.
- **Admin code.** 25 Crockford base32 characters (125 random bits), shown
  once, used once (only by an entry the relay wrote), valid for 24 hours
  (`[admin] code_valid_secs`); the relay stores only its SHA-384 hash and
  expiry and compares in constant time. `init` prints none unless it runs on
  a terminal, so no code reaches the journal; `restore` never brings one
  back. Wrong codes go through the brake of failed attempts.
  Invitations made in Patina keep only the code's hash on the relay, like
  `patina-relay invite`.
- **Limits.** Appends are rate limited per member (Admins a burst of 600,
  then 10 per second; others 120, then 2 per second). The log is capped at
  256 MiB; a member who is not an Admin may add at most
  `member_log_bytes_per_day` (default 4 MiB) in 24 hours, and the last
  `admin_log_reserve_bytes` (default 8 MiB) are kept for Admins' Block,
  Remove, SetRole, SetFeatures and SetSettings. A member replaces its storage
  key at most once in 24 hours (by entry time; the first publication is
  free). The approval queue holds at most 1000 keys,
  and shared storage has quotas (`[storage]`: object size, total, objects per
  folder). Entries, requests and replies are decoded strictly with size caps
  and are fuzzed.
- **Operator tools.** The command line reads the team only (`team status`,
  `team log --verify`, `team pending`); the only way it changes the team is a
  new admin code. `backup` leaves out the identity key, and `restore` verifies
  the backup's log against the relay's identity key before it changes
  anything.

### Accepted limits of the team

- **What a member already had stays with it.** A removed or blocked member
  keeps the old local copies it downloaded or decrypted and the keys of old
  epochs; a rekey protects only what is written afterwards.
- **A key holder decides for its keys.** A member that holds a folder's key
  can hand it to any device it checked itself (paired as Own device or
  Trusted) that may read the folder; you cannot stop a colleague from
  sharing what you shared with them. Pair with the level Own device or
  Trusted only where you mean it, and confirm only devices you expect.
- **Withholding delays a removal.** The relay can withhold entries or
  objects and serve an older version of a single object; clients see the
  versions, not what is missing. A relay that withholds a Remove, a Block or
  a rights change from a writer can make it go on writing under the old key
  until it sees the entry, and the relay can show two groups of clients
  different branches without the clients noticing (they do not compare
  heads with each other).
- **Metadata stays visible.** The operator sees the folder tree, who is a
  member with which rights, who handed keys to whom, sizes and times (see above).
  The display names of approved devices and of invitations are in the log in
  clear text: choose names that reveal nothing you want to hide from the
  operator. Names refuse control and Unicode format characters, so one
  cannot be made to render as another; look at the short id next to a device
  name all the same.
- **Smuggled devices can disturb.** A device the operator made Admin cannot
  read, but it can block or remove members, change rights and force new
  epochs, which costs the team time until an honest Admin undoes it.
- **Remote access or live sharing.** Both are end to end, so the relay cannot
  tell them apart: it lets a member forward with either feature, and Patina
  clients keep the two apart.
- **`approval_required = false`** is recorded in the log, but the relay still
  queues new devices: only a member can sign an approval.
- **A full log.** The log never shrinks. One member cannot fill it: its own
  entries count against its daily budget, and the re-wraps its storage key
  replacement causes are at most one wrap (about 35 KiB, signed by a manager
  and so outside the member's budget) per folder it can read, once a day.
  Many members, or one person with many approved devices, together can reach
  the reserve sooner: then only Admins can still append, and only to block,
  remove or change roles, features and settings. Once the reserve is used up
  too, only a restore helps.
- **Backups and restore.** A backup is checked against damage, not signed:
  `restore` verifies its team log against the identity key, but not
  `store.json` (invitations and access keys), so keep backups as safe as the
  state folder. `restore` refuses while a relay runs on the state folder.
- **XChaCha subkey.** libcrux's XChaCha20-Poly1305 does not wipe the HChaCha
  subkey it derives on the stack (a library limitation).

## Patina Secrets: the vault (2.4)

The [vault](docs/secrets.md) is one file, `secrets/vault` in the data folder
([format](docs/formats.md#secrets-vault)), that holds named secrets.

**Threat model.** The vault protects its content against someone who gets the
file (a stolen disk or backup, another account that can read it) and against
changes to the file. It does not protect against code running as you while the
vault is unlocked: such code can read Patina's memory like any other secret
store's. It does not hide that a vault exists, nor its rough size.

**How it is protected.**

- The key (256 bits) is HKDF-SHA-512 over Argon2id (RFC 9106, version 0x13) of
  the password with a 32-byte salt from the kernel (`getrandom`), and, with a
  security key, its FIDO2 `hmac-secret` answer (both are needed). Argon2id runs
  with 512 MiB, 3 passes and 4 lanes (0.61 s measured on the reference laptop,
  an Intel i7-1365U); never below 256 MiB and 3 passes. The parameters are in
  the header: a vault with weaker ones than the current target is encrypted
  again on unlock, and a header below the minimum is refused like a wrong password, one above
  1 GiB, 6 passes or 8 lanes (twice what Patina writes) with its own message,
  both before any key work (no gigabytes or minutes of work from a file).
  The Argon2 memory is reserved without aborting and wiped after use.
- XChaCha20-Poly1305 (RustCrypto `chacha20poly1305`) with a fresh 192-bit
  random nonce from the kernel for every write; the whole header is the
  associated data, so no field can be changed or swapped. The ciphertext
  length must match the file exactly. A wrong password, a wrong security key
  and any changed byte after the magic line give one and the same error. The
  plaintext is padded to 1 KiB and checked strictly after decryption (sorted,
  unique names, limits, zero padding).
- The security key is driven through the libfido2 command line tools
  (`fido2-token`, `fido2-cred`, `fido2-assert`) by absolute path, with
  arguments only, an empty environment, no controlling terminal, a time limit
  and an output cap. Patina does not trust their answer: the echoed challenge
  and relying party (`patina:secrets`), the relying party hash and the
  user-presence flag in the authenticator data, and the ES256 signature over
  authenticator data and a fresh random challenge are checked against the
  credential's public key from the authenticated header. The same check makes
  the fresh touch of the "confirm and touch" level.
- Key, password and every decrypted value live in buffers with pages of their
  own: `mlock`ed (a failure, such as the limit of locked memory, is logged
  once and not fatal), `MADV_DONTDUMP`, `MADV_WIPEONFORK`, wiped on drop. No
  type of the vault prints a value (`Debug` hides it), and no log line or error
  message contains one.
- The vault locks after the idle time (`[secrets] lock_after_minutes`, measured
  on `CLOCK_BOOTTIME`, so sleep counts) and on a screen lock (logind `Lock`,
  `ScreenSaver.ActiveChanged`, seen within 5 s); locking drops and wipes the key
  and all values. A screen lock while an unlock is still running keeps the
  vault locked.
- The file is read without following a link or waiting on a FIFO, with a
  16 MiB limit, and written atomically (folder 700, file 600, flushed, then the
  folder flushed). Writers take turns through a lock file (`vault.lock`), so
  two Patinas writing at once never lose a change.

**Accepted limits.**

- The password is used as typed (no Unicode normalisation): type it the same
  way on every keyboard layout.
- The text fields of the GUI that take a password or a value hold their own
  copy until they are cleared; the vault wipes only its own buffers.
- When the limit of locked memory is reached, further buffers are used
  unlocked (and may be swapped); they are still wiped.
- `aws-lc-rs`' HKDF does not promise to wipe its intermediate key, and the
  `chacha20poly1305` crate wipes its key copy only when its cipher is dropped
  (right after each use).
- The touch check verifies a signature from the credential set up for the
  vault; it cannot tell a real key from a program that holds that credential's
  private key (a hardware key never gives it out).

## Patina Secrets: scripts (2.4)

`patina secret get` and `patina run` ask the running Patina for secrets
([Secrets](docs/secrets.md#scripts)).

**Threat model.** Script access protects the values against programs that
should not have them, through the user's approval; the requesting program is
of the user's own account. It does not protect against code running as the user
that waits for an approved value (for example by reading a started program's
environment) or that is approved by mistake.

**How it is protected.**

- The socket `$XDG_RUNTIME_DIR/patina/secrets.sock` exists only in a private
  runtime folder of the user (folder 700, socket 600, never a fallback to
  `/tmp`); the client refuses a folder or socket that is not the user's or has
  wider modes, and both ends check the other's user id with `SO_PEERCRED`
  (another user, root included, is refused before anything is read).
- One request per connection, in a framed, versioned format with exact size
  checks before any allocation (at most 16 names; values at most 64 KiB); the
  request must arrive within 2 s and the answer is written within 5 s; at most
  8 connections are served at once and 4 requests wait for the user, more are
  answered "busy" without being read. Every wait ends (60 s for an answer,
  120 s for an unlock, 45 s for a touch, 170 s in all) with a denial.
- The level is the stricter of `[secrets] script_access` (default confirm, an
  unknown value falls back to confirm) and the secret's own. Nothing is answered
  from a locked vault; "blocked" is denied without a card. The card's "Allow
  once" is armed only 1 s after the card asks, again after a window of Patina
  gets the focus and again after Tab moves to it, so neither a key press (also
  Tab and Space typed in one go) nor the click meant for something else
  approves; Enter, Escape and a click beside the card deny. "Confirm and touch"
  needs a fresh verified touch of the vault's security key.
- Values travel only in the answer to an approved request, straight from the
  vault's locked buffers to the socket; the client keeps them in buffers that
  are wiped and writes `secret get` output unbuffered. `run` passes values as
  environment variables of a program started directly by `exec` (argv only, no
  shell); it starts nothing unless every value came.
- Every request is logged without values (time, decision, level, names,
  process id, program and parent program) in `secrets-access.log` in the state
  folder (600, three files of 256 KiB, never through a link); busy refusals
  at most once a second.
- Entries of password managers (`keyring:…`, `kdbx:…`, `bw:…`) are found only
  among the names the Secrets page listed for a source that is unlocked; a
  script can neither list nor unlock a source. Such an entry has no level of its
  own and needs at least "confirm" whatever `script_access` says (the broker
  enforces it). Its value is read on a thread after the approval, from the
  password manager, into locked memory. When the vault locks, every KeePass
  file forgets its key and a Bitwarden session Patina opened is ended (`bw
  lock`), decided by what Patina did, not by the last listing; an unlock that
  ends after the lock is undone. While the vault is locked, `script_access`
  can be made stricter on the page, never looser.

**Accepted limits.**

- The program, command line and folder shown and logged come from `/proc` and
  are informative only: any program of the user can name itself anything, and
  a process id can be reused.
- A value put into a program's environment can be read by other processes of
  the user (`/proc/<pid>/environ`) while that program runs, and is inherited by
  the programs it starts.
- Programs of the user learn whether a secret name exists while the vault is
  unlocked (a missing name is answered at once), and can show approval cards
  (at most four at a time) and unlock prompts. The same holds for entry names
  of unlocked password managers ("locked" or "not found" is answered at once).
- Entry names are looked up in the list as last read (when the vault opens,
  when the source is unlocked, on Refresh): an entry renamed or added since
  then is found after the next listing. The system keyring is usually unlocked
  at login; its items were readable by every program of the user before, so
  Patina adds the card in front, not a new way in. A keyring collection
  unlocked from the page stays unlocked when the vault locks (the keyring's
  own rules lock it).
- Approvals go by name: after the approval the source is listed again and the
  name must still lead to the same entry (and to no other); an entry renamed
  or replaced meanwhile is "not found" and nothing is read. A value read on
  its thread is dropped when the vault locked meanwhile, so a lock is never
  followed by a delivery (apart from the moment between the last check and the
  write to the socket). The access log joins the names of one request with
  commas, and entry names may contain commas.
- A value Patina reads from a password manager (for a script, or for the
  password filler while the vault is unlocked) joins the vault's values in the
  masking, in locked memory, until the vault locks (at most 256; a value read
  before a lock and delivered after it is not kept). So presentation mode, the
  evidence log, exports, copies, the clipboard history and the AI assistant
  treat it like a vault value, plugins get it as `[SECRET]` in everything a
  request holds (screen, selection, command, rule event data, channels and the
  answers of servers; one place builds every request), and the IOC card sends
  no such value to a lookup plugin. The matching ignores case (a password that
  reads as a domain is found in any spelling) and costs one linear pass. What
  Patina does not read, it cannot know: a value another program prints from a
  manager is masked only after Patina read it too. Values of password managers
  are never copied, shown or stored by Patina itself.
- A request whose names are all very long may fill the card with text: the
  heading says how many secrets it asks for, and "Deny" (Enter, Escape) stays
  the default.
- **The module can be switched off (3.0).** Settings → Modules → "Secrets" locks
  the vault at once (key and values wiped, masking emptied, the file untouched),
  locks the password managers, closes the socket, answers every waiting request
  and every later one with "blocked", drops the secret cards and the typed form
  fields, and lets an unlock or a password change that was on its way end into
  nothing. While it is off, a vault is never unlocked: the page, the palette
  command and the card ask for nothing, and the `Secrets` state locks the vault
  again after every message in case something opened it. The password filler
  needs it and goes off first. Switching on never unlocks.

## Other protections

See also the [Security](docs/security.md) page of the documentation.

- **One Patina per session.** The running Patina listens on a socket in
  `$XDG_RUNTIME_DIR/patina/` (folder 700, socket 600; never in `/tmp`). Both
  ends check that the other runs as the same user (`SO_PEERCRED`). The
  protocol is a few strictly checked lines that can only ask for a new window
  or the dropdown window, with a start folder and an activation token; never a
  program, arguments or variables. `patina --toggle` always uses the socket.
- **Broadcast.** A broadcast can span tabs and windows; a pane is in one at
  most, and a broadcast chosen pane by pane never grows by itself. The live
  host question (input line, typed keys, pastes, snippets, plugin texts) asks
  for every pane Patina shows as live (the LIVE mark and the red count of the
  input line: opened for a live host, or its host, its prompt's host or the
  ssh/tsh started in its shell matches the live pattern), in every window.
  While it is open, input for its panes from every other window is held back,
  and "Run" sends exactly the line it showed, to exactly the panes it listed;
  it sends nothing when one of them left the broadcast meanwhile. Click mode
  lets no key, paste or click reach a pane. "Select only outliers" and the
  selection card only check panes; the broadcast changes on "Apply", and
  nothing is sent until you type a command.
- **Broadcast history and comparison.** The history keeps commands sent with
  the input line, their time and host labels, never output: 100 in memory,
  and only with `broadcast.history_file` on up to 200 in
  `broadcast-history.json` (state folder, mode 600, at most 1 MiB; deleted
  when the option goes off). Not kept: undelivered commands, typed keys,
  pastes, snippets, a command starting with a space, and a line sent while one
  of its panes waits for a password (a program reading without echo, or a
  `sudo`/ssh password prompt on the far side of ssh); such a line is not
  compared either. Recalling a command never sends it. Captured output for the
  comparison stays in memory (64 KiB per pane, 16 MiB per command), is dropped
  with the next command or the end of the broadcast and is never written to
  disk or logged; the result card has no control that writes to a pane. The
  list of failed connections is kept in memory only, its lines cleaned of
  control and invisible characters.
- **Clipboard.** Patina writes the clipboard only when you ask for it (such
  as copying a selection, PuTTY mode's copy on select, "Copy host names", the comparison
  report, a click on a pane's `user@host` label), never for a program in a
  pane: OSC 52 stays disabled. Copied host names are
  checked host names only, one per line; the label click copies only the host
  and writes nothing to the pane.
- **Clipboard history** (2.1). Only Patina's own copies, at most 50, for 15
  minutes by default, kept in memory only (never on disk, in the session, an
  export or a log) and wiped when they go. A copy in which the redaction finds
  a secret, and one-time codes, are never kept; nothing is kept while
  presentation mode is on. Plugins cannot read it; choosing an entry only
  copies it. The system policy can turn it off (`[clipboard] history`).
- **Export and import.** Export files get mode 600 and are never written over
  an existing file or through a link. They never hold the session, histories,
  plugin tokens or other secrets, trusted signing keys, the plugin action log,
  host lists marked "Only on this device" (nor their hosts in layouts,
  snippets and saved broadcast selections, nor notes only they hold) or the
  settings of this computer (font size, interface size, blur, log level,
  evidence log folder, dropdown screen, meter hardware, VPN names, profile
  environment variables). Import files are read strictly (size limits for the
  file and each part, known names only, no links or folders, each part checked
  by the reader of the file it stands for; fuzzed). An import keeps the
  settings of this computer, marks settings worth a second look ("Check": the
  live host pattern, the commands that ask before broadcast, keeping the
  broadcast history or the input history on disk, desktop notifications, the
  plugins switch, the update check, a new profile or a profile's shell or
  arguments, evidence logs that start by themselves, the redaction defaults,
  "Delete evidence logs after", which makes the clean-up delete logs, keeping
  shells running in the background, and shared ssh connections with the hosts
  kept out of them) and never installs or grants a
  plugin by itself: every plugin goes through the install review again, with
  its signature checked; only the rights and servers the other computer
  granted are ticked, and an update from another publisher starts with the
  low-risk rights and every server off. Before an
  import changes anything, the areas it touches (and the whole `config.toml`
  when settings are imported) are backed up to
  `~/.local/state/patina/backups/` (folder 700, files 600, the newest five
  kept); without a backup nothing is imported.
- **Host lists and notes.** Host and user names are checked strictly at every
  entry point (dialog, settings, `hosts.toml`, your own login name) and reach
  `ssh`/`tsh` only as arguments after `--`, never through a shell; "Own user"
  is looked up locally and never stored. Find and replace in the host dialog
  is plain text, and only valid results can be applied; nothing connects
  before "Open". Notes are cleaned to one plain line (control and invisible
  characters removed, at most 120 characters) and only drawn as text.
  `hosts.toml` stays mode 600, written atomically, backed up before a rewrite
  that would lose content and never overwritten when it could not be read.
- **Done notice.** The notice and the tab mark for a long command name the
  pane by what Patina knows (its name, its host, the checked `user@host` of its
  prompt, the tab number), never by a command, title or output. Desktop
  notifications (`notify-send`, started without a shell) are off by default
  and, when switched on, only come from local panes with the shell
  integration, never from host panes or while `ssh` or `tsh` runs in a pane's
  foreground.
- **Performance meter.** It reads only `/proc` and `/sys` of this computer in
  a background thread and starts no program. The VPN item reads only the
  small files `uevent`, `tun_flags`, `flags` and `operstate` under
  `/sys/class/net/<interface>/` (bounded, for a bounded number of
  interfaces); the VPN names you give stay on this computer.
- **Images.** kitty graphics and Sixel are decoded on a thread of their own
  per pane within fixed limits (4096 × 4096 pixels, 64 MiB per transfer,
  128 MiB per pane, 320 MiB in total), only from data in the output: files,
  temporary files and shared memory are refused. Images are off in ssh panes
  (and under tmux, screen and similar programs) unless you turn them on.
  Answers to programs are fixed texts with numbers.
- **Paste.** Pasted text loses C0 control characters except tab, line feed
  and carriage return, DEL and C1 control characters, with or without
  bracketed paste.
- **Links.** Opened only on a click, as one argument to `xdg-open` without a
  shell, after `links::classify`: no control, white space or direction
  characters, at most 2048 characters, a proper scheme. `http`, `https` and
  `ftp` need a valid host; `mailto:` only addresses without `%` escapes, a
  subject (without line breaks) and a body, never `cc`, `bcc` or other headers;
  it asks first when its text shows an address or host of another domain, hides
  a recipient's domain, or a domain is internationalised (shown in punycode).
  `file://` (empty host, `localhost` or this computer's name, no raw `?` or `#`,
  so every opener opens the file that was checked) always asks and only opens
  from a local pane; launchers and installers are refused by name, programs by
  their execute bit, checked on a background thread only after "Open anyway"
  (no file system access before the answer, no freeze on a dead mount). Any
  other scheme a program sends asks and shows the whole target;
  `javascript:`, `data:` and `vbscript:` never open. A link whose text pretends
  another host (an e-mail address in it counts with its domain), or whose text is
  too long or cut to be checked, asks first.
  Clickable host names only fill in the quick connect.
- **Signals.** SIGTERM and SIGHUP end Patina cleanly (session saved,
  evidence logs finished; with persistent sessions on, the shells keep running
  in the session service). A repeat within 2 seconds is part of the same burst
  (systemd sends SIGHUP right after SIGTERM); a later one ends a hanging
  Patina at once.
- **Shell integration.** Only plain local bash, zsh and fish are set up;
  nothing of it reaches ssh sessions or remote hosts (no variables passed on,
  no files written there). Tests in a temporary home check that your own
  dotfiles keep working, that no variable of the integration is left in the
  shell's environment and that the home folder is not changed.
- **Command blocks and bookmarks.** Marks (from the shell or estimated from
  `user@host` prompts) only record positions, times and an exit code and never
  trigger anything; the block header, block menu and palette act only on a
  click or key. "Run again" takes the command from the screen, never from a
  sequence's payload, strips control characters, takes one line only, writes
  only into the block's own pane and never presses Enter; the live host
  warning applies when you do. Bookmarks are only set by you, never by output,
  and text a program hid (SGR 8) never shows in their labels.
- **Opening the scrollback.** "Open scrollback in a new pane" writes a
  temporary copy with mode 600 into a private folder
  (`$XDG_RUNTIME_DIR/patina/scrollback`, else the state folder; owner and mode
  700 checked, no link). It is deleted when that pane closes (after at most 60
  seconds when the editor returns at once, such as `code` without `--wait`),
  when Patina quits (also on SIGTERM or SIGHUP) and, left by a crashed Patina,
  at the next start; the clean-up never follows links. `$EDITOR` (split into
  words without any expansion) or `less` is started directly with the file as
  its last argument, never through a shell.
- **Updates.** The updater installs only packages with a valid signature from
  the release key, bound to the release. It runs `pkexec`, `apt`, `dnf`,
  `rpm`, `dpkg` and `pacman` by absolute path. Root never installs a file
  from your cache folder: `pkexec` runs the installed `/usr/bin/patina
  --root-install` with fixed arguments, which opens the package and its
  signature without following links (refusing a folder others can write to),
  checks signature, release (no downgrade), file name and format again on its
  own copy in a fresh root-owned folder and installs that copy; its errors
  name nothing it found. The Arch package is checked with minisign, not with a
  pacman key.
  Installed from the package repository, Patina only shows a notice; finding
  that out reads only file names and configuration files of apt, dnf and
  pacman and starts nothing. "Check for updates now" makes the same single
  request as the automatic check and downloads nothing. An installed
  pre-release (`X.Y.Z-alpha.N`, `-beta.N` or `-rc.N`) is offered the release
  `X.Y.Z` and later ones, never another pre-release; the
  offered version is still a plain release, checked exactly as above, and
  nothing older than the installed version is ever offered.
- **Network.** Patina connects only for the update check, for plugin
  repositories (see "Plugin repositories"), for requests of plugins to
  servers you approved (see "Network right"), for AI providers and
  documentation targets you approved (see "AI assistant (2.0)"), for team
  libraries at the address you entered, for the relays you registered or the
  system policy presets and the direct path on the addresses you approved
  (see "Remote access, relays and live sharing (2.0)"), for the endpoints of
  a pane VPN you start, for the reachability check of the host cockpit, for
  `tsh ls` (the Teleport host list, only while you are logged in and the
  Teleport source is on) when the host picker or the host cockpit loads hosts,
  and for the SSH, SFTP, mosh and telnet connections and tunnels you start.
  There is no telemetry.

## Known limits

- Any program in a pane can write shell integration marks (OSC 133), and
  without them a printed `user@host` line can look like a prompt coming back.
  They only drive command blocks, the done notice and tab mark (also for
  remote panes), "copy without prompts", block times and the triggers of the
  user's rules; at worst they end a watch early, show a wrong exit code or
  trigger a rule (which then asks, or suggests, or runs only an allow-listed
  command). Panes of live hosts stay red, and remote panes never send a
  desktop notification.
- Any program in a pane can print the text an output rule waits for. An
  allow-listed command can therefore be started by output, within the limits
  above: keep the allow list to harmless commands.
- The live host warning while typing directly into a pane is best effort; the
  broadcast input line is checked reliably.
- While a program uses the mouse, Ctrl+click on links and hosts goes to the
  program; Ctrl+Shift+click opens them.
- The link check also asks for harmless link texts that look like a host name
  (`README.md`); hosts with non-ASCII letters always ask.
- The shell integration is left out when `~/.local/state` is writable by the
  group or others.
- The deny list for profile variables is a guard rail against mistakes, not a
  security boundary: the config file is yours.
- Evidence logs, profiles, snippets, host notes and export files are plain
  text: keep secrets out of them. The broadcast history (when kept on disk)
  and the input history hold the commands you sent; a secret typed in clear as
  an argument is kept like any command (start such a command with a space).
- Evidence logs are not tamper-evident: you can edit them, and any program can
  print shell-integration marks and so fake command records. Host and user are
  best effort, secrets shown on the screen are in the log, and redaction finds
  typical patterns only: check the preview.
- The input editor's password detection is best effort on the far side of ssh
  (a text match on the prompt).
- Remote access needs the clocks of paired devices within an hour of each
  other (see "Clocks" under "Deviations from the strictest choice").
- HTTPS servers without a hybrid post-quantum group (still many plugin
  targets, AI providers and wikis) get classical TLS: such a connection could
  be recorded now and broken by a future quantum computer. The update check
  and the plugin repositories carry signed data, so this exposes contents,
  not integrity.
- A relay and the network see the sizes and timing of remote access and
  live sharing (frames are not padded); a relay can drop frames. Register
  several relays to route around one.
- In a relay team, a removed member keeps what it already downloaded,
  a key holder can hand its keys to the devices it checked, and the operator
  sees device names, the folder tree and who handed keys to whom; a device it
  smuggles in reads nothing without an end-to-end check by the sender, but
  can disturb (see "Accepted limits of the team").
- GitHub turns off the nightly CI run after 60 days without activity
  in the repository; new advisories then only show up with the next change.

## Checks that run

The full CI runs on every push to `main`, every pull request to `main` or `release/*` and
every release tag, and every night; a push to a work branch runs the fast checks
(formatting, clippy, the tests in English and German, the fuzz targets over their seeds;
for a change to the documentation alone only the documentation checks):

- The test suite (cargo-nextest, every test in a process of its own, a time limit per
  test), with zsh and fish installed for the shell
  integration tests, and again on Arch Linux with German as the system
  language, bash as `/bin/sh` and an unprivileged user. The keyring tests run
  against a temporary GNOME Keyring on a private D-Bus, the network tests
  against a local HTTPS server with certificates made in the test.
- Stress tests: the whole app without a window, fed with large and hostile
  output, many tabs, windows, images and plugins (including an endless and a
  memory-hungry module) and 200 rules on a lot of output (they must never ask
  or run anything there); they fail on leaks, panics and time limits.
- `cargo clippy` and `cargo fmt --check` (also of the fuzz crate); findings
  fail the run.
- `cargo deny` (licences, sources, duplicate crates, known vulnerabilities,
  unsound and unmaintained crates, OpenSSL and a second TLS stack; configuration and exceptions with reasons in
  `deny.toml`) and `cargo audit`. Both also run every night, so new advisories
  show up without a code change. The plugin SDK and examples are checked with
  their own `examples/plugins/deny.toml`, which allows only permissive
  licences.
- Fuzzing of every parser that reads untrusted input (terminal output,
  configuration, state and import files, plugin archives and answers, the
  system policy, the session service's and tmux's protocols, the end-to-end
  protocol of remote access, and more; the targets are listed in
  [`fuzz/README.md`](fuzz/README.md)): over their seeds on every push, briefly
  in every full run, longer in the nightly run.
- The example plugins and their SDK are linted, tested, built for WebAssembly,
  packed (signed and unsigned) and checked with `patina --check-plugin`; the
  official plugin repository is built from them in a dry run with a throwaway
  key and checked with `patina --plugin-tool verify`. The handbook and the
  plugin documentation are built into one site and every link and anchor is
  checked.
- Conformance tests: vttest compared with tmux, the answers to queries
  (deliberately none for screen read-back and OSC 52), character widths, a
  checklist of tmux, screen, vim, neovim, htop, btop, less, mc, nano and fzf,
  the terminfo entry and the kitty keyboard protocol, offline in temporary
  HOME/XDG folders with private tmux and screen sockets.
- `patina-link` and `patina-relay` have their own tests, with the official
  known-answer tests of every algorithm. The relay's container is built and
  run read-only, without capabilities and under its seccomp profile, with a
  client connecting through it.
- A performance comparison with earlier releases (their downloads are checked
  against their signatures first) with fixed targets for start time, key
  latency, output throughput and memory per pane, a check of the software
  rendering fallback and the crash leftovers, and a coverage report. They do
  not block a release. A nightly three-hour soak test of simulated use fails
  on memory growth or leaked files, threads or child processes.
- The actions used in CI are pinned by commit hash and the build containers by
  digest. Downloaded helper tools (cargo-deny, cargo-audit, cargo-llvm-cov,
  rustup-init, appimagetool) are pinned by version and checked against a
  SHA-256 checksum; the Rust toolchains (stable and the nightly used for
  fuzzing) are pinned by version and installed with rustup, cargo-fuzz by
  version from crates.io. What a tag build releases (binary, packages,
  example plugins, documentation) is built without a cache, checked by
  `ci/test_release_caches.py`.
- The package repositories are built in a dry run with a throwaway key and
  installed from on six systems, which must refuse a tampered copy because of
  its signature. On five systems the last 1.x and the last 2.1 release from the
  package repositories are upgraded to the new packages; the new Patina must
  read a 1.0.1 and a 2.1.0 configuration (`patina --check-config`) without
  changing it.
- A release is only published when the tests, stress tests, conformance
  tests, lint, dependency checks, fuzzing, packages, smoke and upgrade tests,
  plugin examples, the documentation and the repository build and smoke tests pass,
  and only after a manual approval.

## Signed releases

Release packages are built by CI from the tagged commit. Publishing needs a
manual approval; only that job has access to the signing key. Every file is
signed with [minisign](https://jedisct1.github.io/minisign/) (key ID
`E203A5586A4A0364`), and each signature is checked against the public key built
into Patina (`assets/minisign.pub`) before the release is created. After
publishing, the same job puts version and SHA-256 checksum of the signed tarball
into the AUR `PKGBUILD` (`packaging/arch/`) with one commit on `main` under the
bot identity; that commit may change only `pkgver`, `pkgrel` and `sha256sums`,
and the job has no rights beyond `contents: write`. Verify a download with:

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

The built-in updater installs only packages signed with this key (see
"Updates" under "Other protections"). The same job signs the example plugins and the list of the official
plugin repository (<https://chrweiss123.github.io/patina/plugins/>) with this
key and checks them against `assets/minisign.pub` before they are published.

Only plain versions `vX.Y.Z` are published. A pre-release (alpha
`X.Y.Z-alpha.N`, beta `X.Y.Z-beta.N` or release candidate `X.Y.Z-rc.N`) is
built and checked by CI but never signed with the release key, released, put
into the package repositories or the AUR; the job "Sign and publish" skips
every tag with a `-`. Its packages sort before the release, alpha before beta
before rc (`X.Y.Z~alpha.N`, `~beta.N`, `~rc.N`; Arch `X.Y.Zalpha.N`,
`beta.N`, `rc.N`), so the release replaces them.

## Package repositories

The apt, dnf and pacman repositories on GitHub Pages
(<https://chrweiss123.github.io/patina/>) are signed with an OpenPGP key of
their own (RSA 4096, no expiry), kept apart from the minisign release key:
[`packaging/repo/patina-repo.asc`](packaging/repo/patina-repo.asc), fingerprint
`D884 3B9E 5895 67E2 3020 68E2 AE6B 3F46 16BB 163A`. It signs the repository
metadata and the rpm and pacman packages. Check the key before you trust it:

```bash
gpg --show-keys patina-repo.asc
```

must show the fingerprint `D8843B9E589567E2302068E2AE6B3F4616BB163A`, the same
as in the README and in this file. apt trusts it only for the Patina source
(`Signed-By`), dnf checks packages and metadata (`gpgcheck`,
`repo_gpgcheck`), pacman needs `SigLevel = Required`; note that
`pacman-key --lsign-key` trusts the key for every pacman repository.

Only the release job (manual approval, the secret key and its passphrase are
secrets of that environment only) publishes the repositories, and only from
CI-built packages that pass the minisign check, byte-identical to the GitHub
release. Every repository signature is checked with the public key file before
the push. The built-in updater never uses this key or the repositories. If the key were ever compromised, it would be revoked, replaced by a
new one and the change announced in the README.
