# Security

Patina treats program output, files from others and the network as untrusted. This page is
the short overview. Each feature page has the details;
[`SECURITY.md`](https://github.com/chrweiss123/patina/blob/main/SECURITY.md) has the threat
model, every protection, the known limits and how to report a vulnerability.

## Network

- No telemetry. Patina connects only for:
  - the update check (HTTPS, GitHub only, signed packages; see [Updates](updates.md)),
  - [plugin repositories](plugins.md#plugin-repositories) (none is built in), only when you
    press Fetch, Install or Update, or once a day for a repository you switched that on for,
    and plugin requests to servers you approved ([Plugins](plugins.md)),
  - the [AI providers](ai-assistant.md) you approved,
  - [team libraries](team-library.md) over git and [documentation uploads](ai-docs.md), only
    on your click and only to the addresses you entered,
  - [remote access](remote-paths.md): only the relays you registered or the system policy
    presets, and the direct path on the addresses you approved,
  - the SSH, mosh and telnet connections, tunnels, file browsers and [pane VPNs](vpn.md) you
    start.
- Screen contents leave this computer only in a pane you [share](sharing.md), in what you
  send to an AI provider, or through a plugin with screen reading and network access (marked
  as powerful).
- All HTTPS (update check, plugins, plugin repositories, AI providers, documentation uploads)
  uses one TLS stack, rustls with AWS-LC, and offers the hybrid post-quantum groups
  (X25519MLKEM768, SECP384R1MLKEM1024) first; servers without them get classical TLS. Relays
  get only the hybrid groups.

## Terminal and input

- OSC 52 (clipboard access by programs) is off. Window titles from programs are plain text,
  truncated.
- Pasted text loses escape and other control characters (all but tab, line feed and carriage
  return), with or without bracketed paste.
- Links open only for `http` and `https`, without a shell. A link whose text pretends another
  address, or is too long to check, needs a confirmation.
- Snippets, runbooks, the [input editor](input-editor.md) and viewers of a shared pane go
  through the same checks as your own typing and pasting (live host guard, broadcast
  questions).
- [Rules](rules.md): output alone never sends anything. A run asks first; only a command from
  your allow list runs without asking (never on a live host or into a broadcast;
  Ctrl+Shift+Z pauses it).
- [Images](images.md) and the [kitty keyboard protocol](compatibility.md#keyboard) work within
  fixed limits; images are off for ssh panes unless you turn them on.
- The socket of the running Patina ([dropdown window](windows.md#one-patina-dropdown-window))
  accepts only your own user and only two requests.

## Files and secrets

- Keys and tokens (remote access, relay access, VPN, AI providers) are kept only in the
  system keyring, never in files, logs or exports. Your passwords can live in the encrypted
  vault of [Secrets](secrets.md) or be read from a password manager, only after your click or
  approval; the [password filler](password-filler.md) offers them at a prompt.
- Configuration, session, inventory and history files have mode 600 in folders with mode 700,
  are written atomically and read with size limits; no code is ever run from them. The same
  holds for the [crash restore](session.md#after-a-crash) files and the
  [backups](formats.md#backups).
- Profiles, snippets and workspaces are plain text: keep secrets out of them.
- [Evidence logs](evidence-log.md) and [case files](case-file.md) start only when you start
  them and can hold sensitive data; redaction changes only exports and copies.

## Programs Patina starts

- `ssh`, `tsh`, `mosh`, `telnet`, `git`, `notify-send` and the file browser's `sftp` start
  directly, never through a shell, with checked arguments and `--` before the host.
- [Shared ssh connections](ssh-sharing.md), [tmux](tmux.md) and
  [persistent sessions](persistent-sessions.md) use private sockets in `$XDG_RUNTIME_DIR`;
  programs of your own user can use them, as with tmux or screen.
- A [VPN for a pane](vpn.md) runs that pane's shell in a user and network namespace of its
  own, without root: only the tunnel's routes, no way out while it is down, its own DNS.
  Commands in a `.conf` file are never run.
- The [performance meter](performance-meter.md) reads only `/proc` and `/sys` and uses no
  network. [Notifications](notifications.md) are off by default and never carry arguments or
  output.

## Plugins

[Plugins](plugins.md) run as WebAssembly components or Lua in a sandbox without access of their
own (no files, network or programs). They get only the rights you grant and HTTPS only to
servers you approved; every text they type into a pane is shown to you whole first. Packages
carry a hybrid post-quantum signature and repositories are pinned to a key you typed in. Nothing
is installed without your review, except an update of a source you marked as trusted that asks
for nothing new and risky. `patina --no-plugins` starts without them.

## AI assistant and agent

The [AI assistant](ai-assistant.md) is off until you switch it on and approve a provider. It
sends only what you attach, and commands from answers only go into the input line. The
[agent](ai-agent.md) runs nothing without your approval, offers only read-only commands and
reads files only in the folder you chose.

## Remote access and live sharing

- Off by default: nobody reaches this device before you pair it and switch on "Paired devices
  may connect to this device" ([Pairing and devices](remote-devices.md)).
- End to end encrypted with post-quantum keys ([Protocol](protocol.md)). Only this device
  decides who gets in; unknown devices get no answer at all. A device can also need the touch
  of a security key.
- Relays forward only encrypted frames and are always reached over post-quantum TLS
  ([Relays and the direct path](remote-paths.md), [Relay](relay.md)).
- Viewers of a [shared pane](sharing.md) only watch until you allow typing, and see it after
  presentation masking. The emergency stop ends every remote connection and share at once.

## Rights (3.0)

- One service decides every right of the app: the system policy first, then your answers, then
  the defaults. The strictest rule wins, and nothing a script, a plugin, the AI agent or a
  remote party could not do before becomes possible. See [Rights of 3.0](rights.md).
- When a right asks, a card asks you. Its Allow buttons wake a moment after it appears, it
  is one card per question, and nothing is answered for you.
- Your answers are in `rights.toml`, read strictly and written atomically. **Settings →
  Security & privacy → Rights & log** shows and revokes them. The decision log keeps names, never values.
- An unreadable system policy, or one in the format of 2.x, gives the strictest policy.

## Presentation mode and policy

- [Presentation mode](presentation-mode.md) masks addresses, names and secrets on screen. It
  only changes what is shown and is no access control.
- Administrators can limit Patina for every user with the [system policy](policy.md).

To report a vulnerability, see
[`SECURITY.md`](https://github.com/chrweiss123/patina/blob/main/SECURITY.md).
