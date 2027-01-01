# Relay (patina-relay)

`patina-relay` is a small program you run yourself, for Patina devices that cannot reach each
other directly (both behind NAT, no WireGuard between them). It only passes on end-to-end
encrypted frames between random addresses. It never sees a terminal's content or who the
devices are. Patina has no preset relay: you register yours (Settings → Connections → Relay & sharing → Relays)
with the invitation the relay prints.

## What the operator can see

| Sees | Does not see |
| --- | --- |
| That a connection with access key `laptop` exists, how long, how many bytes | What is typed or shown: every frame is sealed end to end between the devices |
| The client's IP address while connected (for limits and the brake; never logged) | Which device it is: no device keys, names or fingerprints reach the relay |
| 16-byte addresses (hashes of per-relay address keys) and which of them exchange frames | Which address belongs to which device on another relay: each device has its own address key per relay |
| With team management: the team log (display names of approved devices and invitations, roles, rights, features, the folder tree), object ids, versions, sizes and times | Folder and object names, shared contents, folder keys: they are end to end encrypted |

The log holds only time, access key id and data volume. On disk the relay keeps its config
(read-only), its identity key, and in `store.json` the open invitations (SHA-384 of the code) and
the verifiers of redeemed access keys (a hash of the key's public half; the secret stays on the
device) and the hash of an unused admin code. With team management active it also keeps
`team/`: the signed team log, end-to-end encrypted shared objects and the queue of keys that
wait for approval (see [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md) for what that reveals). Nothing else is
written.

## Quick start

```sh
cargo build --release -p patina-relay          # or the container, see below
cp examples/relay.toml /etc/patina-relay/relay.toml   # edit address, state_dir, public_address
patina-relay --config /etc/patina-relay/relay.toml init
patina-relay --config /etc/patina-relay/relay.toml serve
```

`init` creates the identity key and prints its fingerprint; run on a terminal it also prints a
one-time admin code (see below). Patina pins this key: a relay with another key is refused before
the access key leaves the device.

## Access: invitations and access keys

Access keys belong to the relay, not to devices: a device has a separate random access key for
every relay, so relays cannot link it by its key. An access key is the seed of a signing key;
the device proves it by signing the connection, the relay knows only a hash of the public half
(the *verifier*). Neither a leaked config nor a fake relay yields a usable key.

- **Invitation**: `patina-relay invite --name laptop [--valid 24h] [--uses 1]` prints a one-time
  code, the relay fingerprint and, with `public_address` set, a `patina-relay://…` line to paste
  into Patina. Patina makes a new access key, keeps it in the keyring and redeems the code with
  it; the relay stores the key's verifier under the name `laptop`.
  The link has the form
  `patina-relay://HOST[:PORT][/PATH]?mode=tls|wss|proxy&fp=FINGERPRINT&code=CODE` (IPv6
  addresses in brackets; `proxy` for a relay behind a reverse proxy, whose `public_address` is
  the proxy's host and path). Because it carries the fingerprint, redeeming it pins the relay
  with no trust on first use. A relay added by hand (without a link) is first probed: Patina
  shows the fingerprint the relay proves and pins it only after you compared it with the output
  of `patina-relay fingerprint`.
- **Access keys in the config**: `patina-relay key new pc` prints a key for the device
  (`PRK1-…`, shown once) and a `[[access_keys]]` entry (id and verifier, not secret) for
  `relay.toml`. Restart to apply.
- `patina-relay keys` lists the keys; `patina-relay revoke <id>` removes a redeemed key and ends
  its connections within two seconds. Keys in the config are removed by editing the config. A
  redeemed key never gets the id of a key in the config (`invite` refuses such a name).
- `patina-relay invites` lists the open invitations by id (the first digits of the code's hash,
  also printed by `invite`), name, uses left and expiry; `patina-relay withdraw <id>` withdraws
  one that was not redeemed yet.

Run these commands as the relay's user (`runuser -u patina-relay -- …`, `podman exec …`). The
relay creates a missing state folder with mode 0700 and never changes an existing one: it refuses
a folder that belongs to someone else or that others may read (mode other than 0700). systemd's
`StateDirectoryMode=0700` and the container image already set it up that way; a folder made by
hand needs `chmod 700`.

## Admin code

`init` prints a one-time **admin code** (25 characters, `ABCDE-FGHJK-MNPQR-STVWX-YZ012`, 125
random bits) once, but only when it runs on a terminal: under systemd (the unit's `ExecStartPre`)
or in a container without `-t` its output lands in a log others may read, so it makes no code
then. Get one when you activate management:

```sh
runuser -u patina-relay -- patina-relay --config /etc/patina-relay/relay.toml admin-code
```

A code works for 24 hours (`[admin] code_valid_secs`, at most 30 days); after that it is refused
and `admin-code` must issue a new one. Entered in Patina (Settings → Connections → Relay & sharing → the relay → Activate
management), it makes that device the relay's first admin; the code is used up then. Case,
spaces and dashes do not matter. The relay stores only a SHA-384 hash of it; wrong codes count
as failed attempts for the brake.

`patina-relay admin-code` issues a new code (an unused one stops working). It works while the
relay runs. A code is used up only by a team log entry the relay wrote; `restore` never brings
a code back (it may have been used since the backup). Whoever runs the relay can make themselves
admin this way, but not secretly: the team log shows every such admin as `admin-by-code`. A role
at the relay never brings folder keys: Patina hands keys only to devices the sender itself
checked end to end (paired with the 8-digit comparison, level Own device or Trusted; see
[Sharing over a relay](relay-sharing.md#who-gets-keys)).

Until a code is used, the relay works as before (no management, nothing in `team/`).

## Team management and sharing (operator view)

Once a device activated management with the admin code, the relay keeps a **team log** in
`team/log.bin`. Every change in it (approving a device, roles, blocking, features, settings,
invitations, folders, rights, folder keys) is signed by a member's access key in Patina and
countersigned by the relay; every device checks the whole chain with the same rules. The
operator cannot change the team from the command line; the only operator path is a new admin
code (see above).

What the relay enforces once the team exists:

- Blocked and removed devices are refused when they connect (their open connections end within
  two seconds). Devices that are not members yet (also those that existed before activation and
  freshly invited ones) wait in `team/pending.json`: they can read the team's status and log,
  nothing else, until an Admin or Approver (or any member, if the team allows it) approves
  them in Patina.
- Forwarding (remote access and live sharing) needs the feature *remote access* or *live
  sharing*. The relay cannot tell the two apart, both are end to end encrypted; Patina keeps
  them apart.
- Shared storage: reading needs READ on the folder, writing WRITE, the feature *sharing*, the
  folder's current key epoch and no pending rekey, and a signature of the writing member;
  versions must follow each other (else a conflict), and the `[storage]` limits apply. The relay
  stores only encrypted envelopes.
- Invitations made in Patina carry the code the Admin's device made; the relay keeps only its
  hash in `store.json`, like `patina-relay invite`. The log records name, expiry and uses.
- The setting *approval required* is recorded in the log; the relay always queues new devices,
  because only a member can sign an approval.

Read-only views (they take the state folder's lock, so they work while the relay runs):

```sh
patina-relay team status          # genesis fingerprint, members, folders, queue
patina-relay team log --verify    # every entry, after checking every signature and rule
patina-relay team pending         # devices waiting for approval
```

A team log that does not verify (a flipped bit, a missing or reordered entry) stops the relay
with the entry and the reason; it is never shortened or repaired: restore a backup.

## Three ways to run it

### 1. Own port (recommended)

`mode = "tls"`, any free port (`address = "0.0.0.0:7443"`), open it in the firewall. The relay
terminates TLS 1.3 itself: hybrid post-quantum key exchange (SECP384R1MLKEM1024 preferred,
X25519MLKEM768), only 256-bit ciphers, an ML-DSA-87 certificate made fresh at every start, no
session resumption. Clients without a hybrid group are always refused (an old
`pq_only = false` line stops the relay at start; remove it). No certificate to manage and no
ACME: Patina checks the relay's pinned identity, bound to the TLS connection (see *Protocol*
below). `mode = "wss"` is the same with WebSocket inside, for
networks that pass only web traffic.

### 2. Behind a reverse proxy on 443 (WebSocket)

`mode = "ws"`, `address = "127.0.0.1:7444"`, `trusted_proxies = ["127.0.0.1"]`. The proxy
(BunkerWeb, Caddy, nginx) terminates TLS with its own public certificate (and does ACME) and
forwards WebSocket upgrades on a path to the relay. Set `public_address = "relay.example.org/patina"`
(the proxy's host and path): `invite` then prints a link with `mode=proxy`. When you add the
relay by hand in Patina, choose the mode *Behind a reverse proxy* with the proxy's host, port 443
and the WebSocket path `/patina`.

Caddy:

```
relay.example.org {
    reverse_proxy /patina 127.0.0.1:7444
}
```

nginx (BunkerWeb takes the same `location` as a custom configuration):

```
location /patina {
    proxy_pass http://127.0.0.1:7444;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_read_timeout 600s;
}
```

Notes: the outer layer is then the proxy's TLS, and Patina offers the same there as to the
relay itself: TLS 1.3, only the hybrid groups SECP384R1MLKEM1024 and X25519MLKEM768, only
AES-256-GCM or ChaCha20-Poly1305. Most proxies support X25519MLKEM768 (for example nginx built
with OpenSSL 3.5 or newer, or Caddy built with Go 1.24 or newer; check your proxy's
documentation). Otherwise Patina refuses the connection with "The relay's outer layer is not
post-quantum (refused)." The relay's identity proof cannot be bound to the proxy's TLS; it is
still signed and checked. Plain `ws` refuses addresses other than
loopback unless `allow_plain_remote = true` (proxy in another container): access keys then cross
that network without TLS. With `trusted_proxies` the relay takes the client address from
`X-Forwarded-For` (its last entry) for its per-address limits and the brake, or from
`X-Real-IP` with `forwarded_header = "x-real-ip"`; it reads only that one header, so make the
proxy set or overwrite it (as in the nginx example). A request without it, or without
`trusted_proxies`, counts as the proxy's address: all such clients share it.

### 3. Only inside the WireGuard network

Listen on the WireGuard address only (`address = "10.8.0.1:7443"`, optionally
`interface = "wg0"`), mode `tls`. Nobody outside the WireGuard network can even reach the port.
WireGuard itself is not post-quantum secure; [Rosenpass](https://rosenpass.eu) adds a
post-quantum pre-shared key to WireGuard. The relay's own TLS stays post-quantum either way.

## Container

```sh
podman build -f relay/Containerfile -t patina-relay .
opts="--read-only --cap-drop=all --security-opt=no-new-privileges \
  --security-opt seccomp=relay/seccomp.json \
  -v ./relay.toml:/etc/patina-relay/relay.toml:ro -v patina-relay-state:/var/lib/patina-relay"
podman run --rm $opts patina-relay init          # once: identity key
podman run --rm -t $opts patina-relay admin-code  # when you activate management
podman run -d --name patina-relay $opts -p 7443:7443 patina-relay
podman exec patina-relay patina-relay invite --name laptop
```

The image is distroless (no shell), runs as user 65532, and only the state volume is writable.
`relay/seccomp.json` allows only the system calls the relay needs (no namespaces, no ptrace, no
mounts). It is tested on x86_64 (CI starts the container under it). It names no 32-bit ABIs
(x86, x32, arm), so their system calls are refused; it deliberately does not add them. On aarch64
the same names apply natively (the list holds the `*at` calls aarch64 uses), but that is not
tested: check `podman logs` for refused calls before you rely on it there.

## systemd

`relay/patina-relay.service` is an example unit: its own system user, read-only system, no
capabilities, a system call filter, only IPv4/IPv6/Unix sockets. The comments in the file list
the steps.

## Limits

All in `[limits]` (see `examples/relay.toml`): connections in total, per access key and per
client address (an IPv4 address, also when IPv4-mapped, or an IPv6 /64); addresses per connection; bandwidth per access key (bytes per second, over all
its connections); handshake and idle timeouts (at most a year). The largest frame is fixed by the
protocol (128 KiB plus the envelope). Failed attempts (unknown access
key or invitation) brake the client address: the answer comes only after a wait that doubles on
each failure (`brake_base_secs` up to `brake_max_secs`), and for as long again the address gets
no answer at all.

Shared storage has its own limits in `[storage]`: `max_object_bytes` (one object, default
65536, 8192 to 102400 because an object travels in one frame), `max_total_bytes` (all objects,
default 256 MiB) and `max_objects_per_folder` (default 10000). An object counts as it is stored:
the encrypted content with its envelope, which adds about 4.8 KB (ids and the writer's
signature), so the default leaves about 60 KB for the content. The relay counts this one size
everywhere: when it stores, serves, starts, backs up and restores. A write beyond the limits is
refused; nothing is dropped. An object file that cannot be read when the relay starts (damaged,
or changed by hand) is left out with a line in the relay's log, and the relay starts anyway.

The team log only grows, up to 256 MiB, so `[storage]` also keeps any one member from filling
it:

- `member_log_bytes_per_day` (default 4 MiB): what a member who is not an Admin may add to the
  log in 24 hours. A storage key or a handed-on folder key takes about 35 KB, most other entries
  about 12 KB. The relay counts it from the log itself, so a restart changes nothing.
- `admin_log_reserve_bytes` (default 8 MiB): the end of the log is kept for Admins, and only
  for the entries that take back control: Block, Remove, SetRole, SetFeatures and SetSettings
  (and AdminByCode with a new admin code). With the defaults one member needs about two months
  to reach the reserve, and Admins can still block it after that.

Either case is refused with `QuotaExceeded` and a line in the relay's log. Raise the budget if
members who manage big folders hand on many keys a day. Fixed limits: an Admin may append 600
entries at once, then 10 per second; everybody else 120, then 2 per second. The approval queue
holds 1000 keys. A key leaves it when it is approved, blocked or removed, when its access key is
revoked (`patina-relay revoke`), and after 30 days without a connection (it comes back when the
device connects again). To turn a waiting device away for good, revoke its access key.

## Backup and restore

```sh
patina-relay backup /srv/backup/relay.backup     # while the relay runs
patina-relay restore /srv/backup/relay.backup    # relay stopped; --force to replace data
```

`backup` holds the state folder's lock only for a moment: it hard-links the team log and the
objects into a snapshot folder in the state folder (no data is copied), then writes the file
without the lock, so the relay goes on meanwhile. A backup that is cut off (Ctrl-C, a crash)
leaves its snapshot folder (`.backup.*.tmp`) and a temporary file next to the target: the next
backup removes both (to the same file), the next `serve` the snapshot folder. The backup is one file (mode 0600) with `store.json`, the team log, the approval queue and the
encrypted objects, plus a SHA-384 checksum against damage (not a signature: keep backups as safe
as the state folder). It does **not** contain the identity key (`identity.key`): keep a copy of
it separately and safely. Without it a restored relay has another fingerprint, every device has
to pin it again, and its team log no longer verifies.

An object file that is damaged or larger than any object may be (a disk fault, a manual edit)
is left out of the backup with a warning that names it, by the same rule by which the relay
does not serve it (it logs "skipped" at start). So every backup that is written can be restored.
Remove such a file, or restore an older backup that still has it intact.

`restore` checks the whole file (known paths only, sizes, the team log's chain and signatures
against the identity key in the state folder, and the `[storage]` limits of the config) before it
changes anything; the identity key stays as it is. It refuses a state folder that already holds
invitations, access keys or team data unless `--force` is given, which replaces them (it never
merges). It refuses while the relay runs (`serve` holds a lock for its whole run): stop it first.
The data is unpacked into a folder in the state folder first; once that is complete, the old
`team/` and `store.json` are moved aside as `team.bak` and `store.json.bak`, the new ones moved
in, and the `.bak` ones removed. If that is cut off (a crash), the next `serve` or `restore`
finishes it; before that point the old data stays untouched. The file format is described in
`relay/src/backup.rs`.

## Protocol (outer layer)

Specified in [Protocol: addressing and the relay](protocol.md#addressing-and-the-relay),
implemented in `link/src/relay.rs`; Patina uses the blocking client in `relay/src/client.rs`.
In short: the relay proves its pinned identity first (bound to its own TLS connection), then
the device proves its access key. Each address belongs to a key of the device, so nobody can
claim an address without its key, and a held address is taken over only by the same device
(back from sleep or with a new access key). Frames are at most 128 KiB plus the envelope.

Update the relay together with Patina: Patina 2.3 and patina-relay 2.3 speak relay protocol 2.
Older relays and older Patina versions (protocol 1) are refused both ways with a clear message
("This relay speaks an older or newer protocol: update Patina and patina-relay together").

## Limits of the relay

- It is a single process without clustering; for failover register several relays in Patina.
- A relay operator can see traffic volume and timing between addresses and can drop frames: the
  devices notice (end to end) but cannot prevent it. Use several relays to route around one.
- The relay does not authenticate devices to each other; that is the job of the end-to-end
  handshake between paired devices.
- With team management the operator can still withhold entries or objects and make a device of
  its own Admin (visible in the log); see "Relay management and sharing" in
  [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md).
