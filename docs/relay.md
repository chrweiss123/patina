# Relay (patina-relay)

`patina-relay` is a small program you run yourself, for Patina devices that cannot reach each
other directly (both behind NAT, no WireGuard between them). It only passes on end-to-end
encrypted frames between random addresses. It never sees a terminal's content, never sees who
the devices are and stores nothing about them. Patina has no preset relay: you register yours
(Settings → Relays) with the invitation the relay prints.

## What the operator can see

| Sees | Does not see |
| --- | --- |
| That a connection with access key `laptop` exists, how long, how many bytes | What is typed or shown: every frame is sealed end to end between the devices |
| The client's IP address while connected (for limits and the brake; never logged) | Which device it is: no device keys, names or fingerprints reach the relay |
| Random 32-byte addresses and which of them exchange frames | Which address belongs to which device on another relay: each device picks fresh addresses per relay |

The log holds only time, access key id and data volume. On disk the relay keeps its config
(read-only), its identity key, and in `store.json` the open invitations and redeemed access keys
as SHA-384 hashes. Nothing else is written.

## Quick start

```sh
cargo build --release -p patina-relay          # or the container, see below
cp examples/relay.toml /etc/patina-relay/relay.toml   # edit address, state_dir, public_address
patina-relay --config /etc/patina-relay/relay.toml init
patina-relay --config /etc/patina-relay/relay.toml serve
```

`init` creates the identity key and prints its fingerprint. Patina pins this key: a relay with
another key is refused before the access key leaves the device.

## Access: invitations and access keys

Access keys belong to the relay, not to devices: a device has a separate random access key for
every relay, so relays cannot link it by its key.

- **Invitation**: `patina-relay invite --name laptop [--valid 24h] [--uses 1]` prints a one-time
  code, the relay fingerprint and, with `public_address` set, a `patina-relay://…` line to paste
  into Patina. Patina redeems the code for an access key, which it keeps in the keyring.
- **Access keys in the config**: `patina-relay key new pc` prints a key for the device and a
  `[[access_keys]]` entry (id and SHA-384) for `relay.toml`. Restart to apply.
- `patina-relay keys` lists the keys; `patina-relay revoke <id>` removes a redeemed key and ends
  its connections within two seconds. Keys in the config are removed by editing the config.

Run these commands as the relay's user (`runuser -u patina-relay -- …`, `podman exec …`); the
relay refuses a state folder that belongs to someone else.

## Three ways to run it

### 1. Own port (recommended)

`mode = "tls"`, any free port (`address = "0.0.0.0:7443"`), open it in the firewall. The relay
terminates TLS 1.3 itself: hybrid post-quantum key exchange (SECP384R1MLKEM1024 preferred,
X25519MLKEM768), only 256-bit ciphers, an ML-DSA-87 certificate made fresh at every start, no
session resumption. With `pq_only = true` (the default) clients without a hybrid group are
refused. No certificate to manage and no ACME: Patina checks the relay's pinned identity, bound to
the TLS connection (see *Protocol* below). `mode = "wss"` is the same with WebSocket inside, for
networks that pass only web traffic.

### 2. Behind a reverse proxy on 443 (WebSocket)

`mode = "ws"`, `address = "127.0.0.1:7444"`, `trusted_proxies = ["127.0.0.1"]`. The proxy
(BunkerWeb, Caddy, nginx) terminates TLS with its own public certificate (and does ACME) and
forwards WebSocket upgrades on a path to the relay. In Patina choose the mode *Reverse proxy*
with the URL `wss://relay.example.org/patina`.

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

Notes: the outer layer is then the proxy's TLS, so whether it is post-quantum depends on the
proxy (Patina shows it in the connection status). The relay's identity proof cannot be bound to
the proxy's TLS; it is still signed and checked. Plain `ws` refuses addresses other than
loopback unless `allow_plain_remote = true` (proxy in another container): access keys then cross
that network without TLS. With `trusted_proxies` the relay takes the client address from
`X-Forwarded-For` for its per-address limits and the brake; without it, all clients share the
proxy's address.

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
podman run --rm $opts patina-relay init          # once: the identity key
podman run -d --name patina-relay $opts -p 7443:7443 patina-relay
podman exec patina-relay patina-relay invite --name laptop
```

The image is distroless (no shell), runs as user 65532, and only the state volume is writable.
`relay/seccomp.json` allows only the system calls the relay needs (no namespaces, no ptrace, no
mounts).

## systemd

`relay/patina-relay.service` is an example unit: its own system user, read-only system, no
capabilities, a system call filter, only IPv4/IPv6/Unix sockets. The comments in the file list
the steps.

## Limits

All in `[limits]` (see `examples/relay.toml`): connections in total, per access key and per
client address; addresses per connection; largest frame; bandwidth per access key (bytes per
second, over all its connections); handshake and idle timeouts. Failed attempts (unknown access
key or invitation) brake the client address: the answer comes only after a wait that doubles on
each failure (`brake_base_secs` up to `brake_max_secs`), and for as long again the address gets
no answer at all.

## Protocol (outer layer, version 1)

Frames have a 4-byte length in front (mode `tls`) or are one binary WebSocket message.

1. Client → `Hello` (version, 32-byte nonce).
2. Relay → `Hello` (its nonce, its hybrid Ed25519 + ML-DSA-87 identity key, a signature over a
   label, the version, both nonces and, when the relay terminates TLS, a 64-byte TLS exporter
   value `EXPORTER-patina-relay-hello`). The client checks the pinned fingerprint (SHA-384 of the
   key) and both signature halves; with TLS by the relay it requires the exporter binding.
3. Client → `Auth` (access key) or `Redeem` (invitation code); relay → `AuthOk` / `Redeemed`
   (the new access key) or `Refused`.
4. Client → `Register` (a 32-byte secret): the relay answers with the address, the first 32 bytes
   of SHA-384 over a label and the secret. Only the holder of the secret receives at an address;
   peers know only the address.
5. `Send` (from, to, sealed payload) → the relay delivers `Deliver` to the holder of `to`, or
   answers `Unreachable`. `Ping`/`Pong` keep the connection alive.

The payloads are link frames, encrypted end to end between the devices (see
[protocol](protocol.md)); the relay never opens them. Patina uses the blocking client in
`relay/src/client.rs` (crate `patina-relay` without default features).

## Limits of the relay

- It is a single process without clustering; for failover register several relays in Patina.
- A relay operator can see traffic volume and timing between addresses and can drop frames: the
  devices notice (end to end) but cannot prevent it. Use several relays to route around one.
- The relay does not authenticate devices to each other; that is the job of the end-to-end
  handshake between paired devices.
