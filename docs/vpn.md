# VPN for a pane

One pane can reach the network through a WireGuard tunnel while every other pane
and the rest of the computer stay as they are. Patina needs no root rights and no
system VPN for it, and it changes nothing outside that pane: no route, no DNS
setting, no network device of the computer.

## What it needs

- Linux with user namespaces for normal users. Most distributions allow them. If
  `kernel.unprivileged_userns_clone` or `user.max_user_namespaces` is `0`, Patina
  says so and offers no VPN.
- `/dev/net/tun` (part of every common kernel).
- A Secret Service keyring (GNOME Keyring, KWallet with its Secret Service, KeePassXC):
  the keys of a profile are kept only there.
- **Ubuntu 23.10 and later** also restrict user namespaces with AppArmor
  (`kernel.apparmor_restrict_unprivileged_userns = 1`). The `.deb` and `.rpm`
  packages install the profile `/etc/apparmor.d/patina` that allows them for
  `/usr/bin/patina` and nothing else. For the tarball and the AppImage, see
  [AppArmor without a package](#apparmor-without-a-package).

When something is missing, the VPN settings page and the notice bar say which part.

### AppArmor without a package

Only where AppArmor restricts user namespaces (Ubuntu 23.10 and later). The
tarball and the AppImage carry the profile as `usr/share/doc/patina/apparmor/patina`.

The tarball, unpacked to `/` (Patina is `/usr/bin/patina`):

```sh
sudo install -m644 /usr/share/doc/patina/apparmor/patina /etc/apparmor.d/patina
sudo apparmor_parser -r /etc/apparmor.d/patina
```

The AppImage runs from a new temporary folder each time, and no profile can
safely name such a path. Unpack it once into a folder only root can change,
allow Patina there and start `/opt/patina/AppRun` from then on (a new version:
`sudo rm -rf /opt/patina` first, then the same commands; else `mv` puts the new
version inside the old one, which keeps running):

```sh
./Patina-<version>-x86_64.AppImage --appimage-extract
sudo mv squashfs-root /opt/patina && sudo chown -R root:root /opt/patina
sed 's#/usr/bin/patina#/opt/patina/usr/bin/patina#' /opt/patina/usr/share/doc/patina/apparmor/patina \
  | sudo tee /etc/apparmor.d/patina >/dev/null
sudo apparmor_parser -r /etc/apparmor.d/patina
```

The profile restricts nothing; it only allows the user namespace.
`sudo apparmor_parser -R /etc/apparmor.d/patina` and removing the file undo it.

## Importing a profile

Settings → **Connections → VPN**, "Import a WireGuard file": the path of a `.conf` file as
`wg-quick` and most VPN providers write it. The profile is named after the file
(`office.conf` becomes "office"); importing a file of the same name again replaces
the profile.

- The private key and the preshared keys go into the keyring. `vpn.toml` next to
  `config.toml` (mode 600) holds the rest: addresses, DNS, MTU and per peer its
  public key, endpoint, allowed IPs and keepalive.
- Read are `PrivateKey`, `Address`, `DNS`, `MTU` and `ListenPort` (checked,
  not used) under `[Interface]`, and `PublicKey`, `PresharedKey`, `Endpoint`,
  `AllowedIPs` and `PersistentKeepalive` under `[Peer]`.
- `PreUp`, `PostUp`, `PreDown`, `PostDown`, `Table`, `SaveConfig` and `FwMark`
  are skipped, and the page says how many: Patina never runs a command from a profile.
- Every peer needs an `Endpoint`. A file over 64 KB, more than 16 peers, more than 64
  entries in a list, an unknown setting or a key that is not valid is refused with
  the line number (the line itself is never shown, it may hold a key).

The page lists the profiles without keys and endpoints, and removes one with its
keys after asking.

## Turning it on

Right-click a pane with a local shell → **VPN for this pane…**, then choose the
profile; or in the command palette "VPN for this pane: “office”". The entry is
there only while profiles exist and the system policy allows them.

The pane's shell is started anew in the same folder, now inside the VPN (the old
one must wait at its prompt: finish a running program first). The pane header
shows **VPN: office** with its state (see [Status and errors](#status-and-errors)),
and as tooltip what is going on and how much went through the tunnel. **Turn off VPN for this pane**
(context menu or palette) starts a plain shell in its place again; closing the
pane ends the tunnel too.

Only local shells get a VPN, not host panes, tunnel consoles or tmux panes. New
panes, splits and a restored session never inherit it: after a restart the pane
is a plain shell again.

## What the pane sees

The shell runs in a network namespace of its own with two devices: `lo` and
`wg0` with the addresses of the profile. The only routes are the `AllowedIPs` of
the peers. There is no other route out: while the tunnel is not up, or when it
stops, nothing leaves the pane (no leak to the normal network).

The encrypted WireGuard packets are sent by Patina itself, outside the namespace,
to the endpoints of the profile. Their names are resolved once when the tunnel
starts, with the normal DNS of the computer.

DNS inside the pane uses the `DNS` servers of the profile (and its search
domains): the pane gets a `resolv.conf` of its own, only in its namespace; the
real `/etc/resolv.conf` is never touched. The sockets of local resolvers
(systemd-resolved, nscd, avahi) are hidden there, so no lookup goes around the
tunnel; when they cannot be hidden, the shell does not start. A profile without
DNS servers resolves no names in the pane.

The shell runs as your user, with the same files and folders. `sudo` and other
programs that change the user do not work inside (the namespace maps only your user).

The namespace separates the network, not the files. So that no shell or connection
outside is reached through a socket file, these are hidden in the pane (empty
folders in their place); when that fails, the shell does not start:

- tmux's socket folder (`/tmp/tmux-<uid>` and the one in `$TMUX_TMPDIR`): `tmux`
  in the pane starts its own server instead of attaching to one outside;
- screen's socket folders (`/run/screen`, `~/.screen`, `$SCREENDIR`): a `screen`
  in the pane may refuse the empty folder (tmux works);
- Patina's runtime folder (its window and session service), except the shell
  integration: a `patina` started in the pane cannot open a window;
- the session bus (`$XDG_RUNTIME_DIR/bus`, and `DBUS_SESSION_BUS_ADDRESS` is
  removed): programs that need it, such as keyring helpers (`secret-tool`, git's
  libsecret helper), `notify-send` or `systemd-run --user`, do not work in the pane.

Still reached outside the VPN:

- an ssh connection shared through `ControlMaster`/`ControlPath` in your ssh
  configuration: `ssh host` in the pane reuses a connection to that host that is
  already open outside the pane. Patina shows a notice when the VPN starts and
  your ssh configuration shares connections; start ssh in the pane with
  `ssh -o ControlPath=none host`. The folders of control sockets are not hidden:
  they are often `~/.ssh` itself;
- any other service that listens on a socket file you start outside and that
  connects on your behalf (an ssh agent only signs and connects nowhere).

## Status and errors

- **starting…**: the namespace and the tunnel are being set up.
- **connecting…**: waiting for the first handshake.
- **no answer**: no handshake for 10 seconds. The endpoint is wrong, UDP is
  blocked, or the peer does not know the keys. Nothing leaves the pane meanwhile;
  the tunnel keeps trying.
- **stopped**: the tunnel ended; the pane has no network.
- **error**: the tunnel could not start (no keys in the keyring, an endpoint
  whose name could not be resolved, the namespace could not be set up). The
  tooltip and a notice say why. When the namespace cannot be set up, the pane
  shows the reason and starts no shell.
- The pill turns copper when the tunnel runs but the DNS of the profile could not
  be set: names are then not resolved in the pane.

## Policy and export

The [system policy](policy.md#from-the-2x-keys-to-rules) can forbid the VPN for panes, or allow
only some profiles or endpoints. [Export and import](export-import.md) carries the
profiles without their keys: on the other computer, import the `.conf` file
again to use a profile there.

## Switching it off

The VPN of a pane belongs to the module `tunnels` (Settings → Plugins & modules → Modules, see [Modules](modules.md)).
Switched off, every pane in a VPN gets a plain shell again (the VPN ends with the old shell, and
a program that ran in it ends too), a notice says how many, and no VPN starts. `vpn.toml` and the
keys in the keyring stay.
