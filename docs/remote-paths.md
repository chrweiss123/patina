# Remote access: relays and the direct path

Paired devices (see [Remote access: pairing and devices](remote-devices.md)) reach each other
through **relays** you run yourself ([patina-relay](relay.md)) or over a **direct path** in your
LAN or WireGuard network. Both carry only end-to-end encrypted frames
([Protocol](protocol.md)); a relay never sees a plaintext, a key or a device identity.

Patina connects to no relay on its own: the list starts empty, and only the relays in it (or
preset by the [system policy](policy.md)) are ever contacted.

## Add a relay

Settings → Remote access → **Relays**:

1. On the relay, run `patina-relay invite` (see [Relay](relay.md)). It prints a line that
   begins with `patina-relay://`.
2. Paste the line into **Add a relay** and press **Add**. Patina connects, checks that the
   relay's identity is the one in the line (it is pinned from then on), redeems the one-time
   code and keeps the **access key** it gets in the keyring. Adding a relay again with a new
   line (a new access key) keeps this device's address there; a connection with the old key
   that is still open is replaced at once.

**Add by hand…** takes host, port, mode and the one-time code separately. Patina then fetches
the relay's fingerprint and shows it; compare it with `patina-relay fingerprint` on the relay
and add the relay only if they are the same. Nothing is stored before you confirm.

- **Mode**: **TLS** (the relay's own port, recommended), **WebSocket** (the relay serves
  WebSocket itself) or **Behind a reverse proxy** (WebSocket through a proxy on port 443; the
  relay's identity is still checked end to end, see [Relay](relay.md)).
- **Up** changes the order: relays are tried from the top; when one fails, the next takes over
  at once and the failed one is retried with growing pauses (from one second up to one
  minute).
- **Remove** deletes the relay and its access key from the keyring.
- Every relay row shows its state and the **outer layer**: the TLS key exchange group and
  whether it is post-quantum. With "Outer layer post-quantum only" (Settings → Remote access →
  Sharing; on by default) a relay without a post-quantum key exchange is refused before the
  access key is sent.

## Reachability

- **Paired devices may connect to this device**: off, this device only connects to others;
  it holds no address for them at any relay and answers nobody.
- **Also while Patina is closed**: the session service (see
  [Persistent sessions](persistent-sessions.md)) keeps your **own** devices able to reach the
  kept shells while no window is open. Trusted devices and guests need a window, since someone
  has to allow them. Only the process that runs the remote end (the window, or the session
  service while no window is open) reads the device key from the keyring.
- **Direct path (LAN, WireGuard)**: listens only on the addresses you enter (with a port,
  e.g. `192.168.1.10:7450` or the WireGuard address), never on all interfaces (`0.0.0.0` and
  `::` are refused). Unknown devices get no answer at all, not even an error. A connection
  that has not passed the handshake within 20 seconds is closed; such connections take at
  most half of the 32 connection slots, at most 4 per IPv4 address or IPv6 /64 and at most
  8 per IPv6 /48, so strangers cannot keep paired devices out. Pairing directly opens a
  separate one-time listener on these addresses (see [Pairing](remote-devices.md#pairing)).

## Paths to paired devices

For every paired device: its **direct address** (optional, tried first) and the **relays** to
use, in order, separated by commas. Empty: all relays, in the list's order.

## How devices find each other

- At every relay, a device has its own **random address** (one per relay, its key in the
  keyring); addresses at different relays cannot be linked to each other.
- A reachable device also holds a **contact address** per paired device, relay and day. Both
  devices of a pairing compute it from their pair secret, the relay's fingerprint and the UTC
  day; nobody else can compute or claim it. The relay therefore sees addresses that change
  every day and differ at every relay, so relays cannot link them to each other. One relay
  can link the contact addresses it holds for a device, also across days: the device
  registers them on its one connection there, with its access key and next to its random
  address, and the relay sees which of its clients send to which address. Contact addresses
  keep a device findable only for its paired devices; they do not hide it, or its pairings,
  from a relay it uses. Around midnight UTC (one hour on each side) the neighbouring day's
  address is held too, so clocks that differ by less than an hour still meet. A blocked or removed device's contact addresses are given back to the relay within
  30 seconds.
- The calling device sends its handshake to the contact address from its own random address;
  the answer comes from the other device's random address. The handshake, the access request
  and everything after it are end-to-end encrypted.

## `relays.toml`

Next to the config file; nothing secret (access keys and address keys are in the keyring).
Patina writes it; mode 600 in a folder with mode 700.

```toml
version = 1
reachable = false           # paired devices may reach this one
while_closed = false        # also while Patina is closed (session service, own devices only)

[[relay]]
name = "home"
host = "relay.example.org"
port = 7443
mode = "tls"                # "tls", "wss" or "proxy"
path = "/"                  # the WebSocket path (wss, proxy)
fingerprint = "ab12:…"      # the pinned identity of the relay

[[device]]                  # a paired device (its fingerprint)
fingerprint = "0123…"
relays = ["home", "work"]   # tried in this order
direct = "192.168.1.20:7450" # optional, tried first

[direct]
enabled = false
listen = ["192.168.1.10:7450"]   # only these addresses, never 0.0.0.0
```

An entry Patina cannot read is left out (a notice says how many); the file is backed up before
Patina writes it again.

## System policy

```toml
[remote]
enabled = true                     # false: no remote access at all (no relay, no direct path)
preset_relays = ["office=patina-relay://relay.corp.example:7443?mode=tls&fp=ab12…"]
relays = ["ab12…", "relay.corp.example"]   # only relays with these fingerprints or hosts
forbidden_relays = ["relay.other.example"] # never these
direct_path = false                # false: no direct path
```

Preset relays appear in every user's list and cannot be edited or removed; each user still
needs an access key (an invitation) for them. Whether a relay's outer layer must be
post-quantum is the sharing key `outer_pq_only` of the same table. More in
[System policy](policy.md).

## Limits

- At most 48 contact addresses per relay (paired devices that may connect, counting the
  neighbouring day's around midnight).
- A connection that moved to another relay after a failure shows its first relay in the
  security status of the device that was called, until it is opened again.
