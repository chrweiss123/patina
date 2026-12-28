# Security

- OSC 52 (clipboard access by programs) is disabled.
- Window titles from escape sequences are taken as plain text and truncated.
- Pasted text loses escape and other control characters (all but tab, line
  feed and carriage return), with or without bracketed paste.
- Links open only if they are `http` or `https`, and without a shell. Links sent by programs show their
  real target on hover and need a confirmation if the text pretends another address, or if the
  text is too long (or cut) to be checked.
- Clickable host names (an [extra](extras.md), off by default) only fill in the
  quick connect; nothing connects without Enter.
- The socket of the running Patina (see
  [One Patina, dropdown window](windows.md#one-patina-dropdown-window)) accepts only your
  own user and only two requests: open a window, show or hide the dropdown.
- Network only for the update check (HTTPS, GitHub only, signed packages),
  for plugin repositories (HTTPS, signed lists; only when you press Fetch or
  Check, install or update from one, or turn on the daily check), for requests
  of plugins to servers you approved at install (HTTPS only, see
  [Plugins](plugins.md)), for [team libraries](team-library.md) over git and
  wiki uploads (only on your click, only to the addresses you entered), for
  [remote access](remote-paths.md) (only the relays you registered or the
  system policy presets, and the direct path on the addresses you approved)
  and for the SSH connections, tunnels and [pane VPNs](vpn.md) you start; no
  telemetry. Patina never sends screen contents anywhere by itself, except a
  pane you [share](sharing.md), to the devices you share it with; a plugin
  with screen reading and network access could, which is why it is marked as
  powerful.
- All HTTPS of Patina (update check, plugins, plugin repositories, AI
  providers) uses one TLS stack, rustls with AWS-LC, and offers the hybrid
  post-quantum key exchange X25519MLKEM768 first; servers without it get
  classical TLS. Relays get only the hybrid groups.
- A [VPN for a pane](vpn.md) runs that pane's shell in a user and network
  namespace of its own, without root: only the tunnel's routes, no way out while
  it is down, its own DNS only inside the namespace. Its keys are only in the
  keyring, never in a file, a log or an export; commands in a `.conf` file are
  never run.
- The configuration, session, host list and history files have mode 600 in
  directories with mode 700 and are written atomically. They are read
  defensively (size limits, no code is ever executed from them).
- An [evidence log](evidence-log.md) is started only by you, per pane (or for
  host patterns you set), and writes private files (mode 600) that never
  overwrite or follow links. It takes the commands from the screen, never from
  keystrokes, and leaves out password input; the log can still contain
  sensitive data. Redaction changes only an export or a copy, never the log,
  and finds typical patterns only.
- The [input editor](input-editor.md) sends through the same checks as typed
  keys and steps aside at password prompts and in full-screen programs. Its
  history (mode 600, per host) never keeps input at password prompts or
  commands starting with a space, and can be kept in memory only or switched
  off.
- The [kitty keyboard protocol](compatibility.md#keyboard) changes only what a
  program that asks for it receives. The live host guard, paste protection,
  broadcast and the line buffer keep reading the classic key bytes; the key of
  a Patina shortcut never reaches a program; held keys are kept in memory
  only. A program cannot crash its pane by pushing endless keyboard modes.
- The files for the [restore after a crash](session.md#after-a-crash) (`running`,
  `recovery.json`) hold no output, commands or credentials, have mode 600, are
  never read through a link and are removed on a clean exit. Restored host
  panes never connect by themselves.
- Backups made for the [file formats](formats.md#backups) (`.format-<N>.bak`,
  `.bak`, `session.json.bak`) have mode 600, are new files that never overwrite
  anything or follow a link, are never exported and never deleted by Patina.
- Desktop notifications are off by default. When switched on, they send the
  program name, exit code and duration of a finished command (never arguments or
  output) to `notify-send`, started without a shell, and only for local panes
  (see [Notifications](notifications.md)).
- Profiles never go through a shell, expand nothing and refuse environment
  variables that load code or disturb the shell integration; they are stored
  in plain text, so keep secrets out of them (see [Profiles](profiles.md)).
- Snippets are text you wrote; they take the path of a paste (broadcast
  question, live host guard, bracketed paste), a typed value can never add a
  line break or control character, they are stored in plain text (keep
  secrets out) and never logged (see [Snippets](snippets.md)).
- Images (kitty graphics, Sixel; see [Images](images.md)) are decoded within
  fixed limits on size and memory, only from data sent in the output (never
  from a file or shared memory), and are off for ssh panes (tmux and screen
  count as ssh) unless you turn them on. Answers to programs are fixed texts
  with numbers.
- The performance meter (off by default, see
  [Performance meter](performance-meter.md)) reads only `/proc` and `/sys` of
  this computer, starts no program and uses no network; only NVIDIA GPU
  values load the driver's library `libnvidia-ml.so.1`.
- The prompt's `user@host` (see [user@host in the prompt](user-host.md))
  is read from the screen text only; it colours the text and the header label;
  nothing in the output triggers anything (a click on the label only copies the
  host name, never through OSC 52).
- Rules (see [Rules](rules.md)) are made by you or accepted by you from a
  plugin's suggestion. Output alone never sends anything: a suggested command
  waits in the command line, a run asks first, and only a command from your
  allow list, without placeholders, runs without asking (never on a live host
  or into a broadcast; Ctrl+Shift+Z pauses it). Values from the output are
  quoted for the shell and refused where quoting would not protect them.
- Plugins (see [Plugins](plugins.md)) run as WebAssembly without any access of
  their own (no files, network or programs); Patina makes HTTPS requests for
  them only to servers you approved, and only with the rights you grant;
  text they type into live panes or several panes needs your confirmation,
  and so does a plugin snippet with a line break, in any pane.
  `patina --no-plugins` starts without them.
- Plugin repositories (see [Plugin repositories](plugins.md#plugin-repositories))
  are contacted only when you ask (Fetch, Check, install, update, or the daily
  check, which is off by default). Their key is pinned when you add one (the
  official repository is signed with Patina's release key), every list must be
  signed with it and may not be older than the last one, and every plugin file
  must match the list's size and checksum and be signed. Nothing is installed
  without your review.
- SSH tunnels (see [SSH tunnels](tunnels.md)) start only on your click, never
  by themselves, and stop when Patina quits. `ssh` is started directly (never
  through a shell) with checked values and the host after `--`; passwords and
  keys stay with ssh.
- Hosts: `ssh` and `tsh` run as separate programs, started directly (never
  through a shell) with `--` before the host. Host and user names are checked
  strictly (letters, digits, `.`, `-`, `_`; never starting with `-`). No
  passwords, keys or tokens are stored. Teleport is only asked when `tsh` is
  installed and logged in, with a time limit.
- Shared ssh connections (see [Shared ssh connections](ssh-sharing.md)): the
  sockets are in a private folder in `$XDG_RUNTIME_DIR`; Patina adds its
  options only when your ssh configuration does not set up sharing itself, and
  only reads that configuration. While a connection is open, programs of your
  own user can use it without logging in; it ends after the keep time (at most
  1 hour). Administrators can forbid it.
- Persistent sessions (see [Persistent sessions](persistent-sessions.md), off
  by default): the background service runs as you, only while you are logged
  in, and opens no network connection. Its socket is in a private folder in
  `$XDG_RUNTIME_DIR` (folder 700, socket 600), and both sides check that the
  other one is your own user. Kept output (at most 4 MiB per shell) and the
  layout stay in its memory, never on disk. Like with tmux or screen, programs
  of your own user can attach to the kept shells. Replayed output never
  answers terminal queries and never triggers rules or notifications. Evidence
  logs do not cover the time no window was open. Administrators can forbid it.
- Remote access (see [Pairing and devices](remote-devices.md); off by
  default: nobody reaches this device before you pair and switch on "Paired
  devices may connect to this device"): end to end encrypted with post-quantum keys
  (ML-KEM-1024, FrodoKEM-1344 and X25519 together; see
  [Protocol of remote access](protocol.md)). Only this device decides who gets
  in: devices that are not paired or are blocked get no answer at all and
  never cause a card, trusted devices and guests need your confirmation every
  time, a device can also need the touch of a security key (YubiKey) before
  every connection with it, and "Block" ends a device's connections at once. Keys and pair
  secrets are only in the keyring; every connection and decision goes into
  the evidence log of remote access.
- Relays (see [Relays and the direct path](remote-paths.md) and
  [Relay](relay.md)): Patina contacts only relays you registered (or the
  system policy presets) and pins their identity. A relay forwards only
  encrypted frames between random addresses; it never sees a name, a key or
  what is typed or shown. A relay or reverse proxy without a post-quantum
  TLS key exchange is always refused before the access key is sent. The direct path is off by default and listens only
  on the addresses you approve, never on all interfaces.
- Live sharing (see [Live sharing](sharing.md)): viewers only watch until you
  allow one of them to type, and their input goes through the live host guard
  and paste cleaning like yours. They get the screen's rows after
  presentation masking, never a program's raw output. The emergency stop ends
  every remote connection and share at once; guests also end on screen lock,
  idle time and the end of their time.

To report a vulnerability, see [`SECURITY.md`](https://github.com/chrweiss123/patina/blob/main/SECURITY.md).
