# Remote access: pairing, trust levels, devices

Remote access lets your other Patina installations reach this one – to watch, type or open
sessions – end to end encrypted with post-quantum keys. This page covers this device's keys,
pairing, trust levels and the device list. Relays and the direct path are in
[Remote access: relays and the direct path](remote-paths.md), the protocol in
[Protocol of remote access](protocol.md).

Everything is on Settings → **Connections → Relay & sharing**.

## This device's keys

"Create keys" makes this device's identity once (it takes about a second): a root key
(SLH-DSA, hash-based), a device key (Ed25519 + ML-DSA-87) signed by the root key, and a key
for the key exchange (ML-KEM-1024 + FrodoKEM-1344 + X25519). The private keys go into the
system keyring (Secret Service: GNOME Keyring, KWallet, KeePassXC) and nowhere else;
`devices.toml` beside the config file holds only public keys.

The **fingerprint** (16 groups of 4 hex digits) names this device. It stays the same when
you **renew the device key** (the root key signs the new one; paired devices learn it with
the next connection). The key for the key exchange is renewed weekly by itself, once every
paired device has connected since the last renewal (the evidence log notes it).

The name of this device is what other devices see.

When the keyring is locked, Patina does not ask at start; "Unlock keyring" reads the keys.
Until then nobody can connect.

## Pairing

Two devices are paired once. One shows a code, the other enters it:

1. Choose what the other device may do here (level, rights, how long).
2. "Show code" shows a QR code (with its text to paste). "Show a code to type instead"
   shows a 12-character code like `ABCD-EFGH-JKMN`.
3. On the other device: Settings → Connections → Relay & sharing → "Enter a pairing code", paste or type
   it, "Pair".
4. Both screens show 8 digits. Store the pairing ("They match") only when they are exactly
   the same on both screens; otherwise "They differ".

A code works for one attempt only: a wrong code, a third device or anything that does not
fit uses it up, and nothing is stored. The QR code also pins this device's fingerprint, so
only this device can answer it. While presentation mode is on, codes are not shown.

Pairing meets on a relay that both devices have registered (see
[Remote access: relays and the direct path](remote-paths.md)), or directly, without a relay:

- **Pair directly** (LAN, WireGuard): "Show code" under "Pair directly" shows a code to type
  and the addresses this device now listens on: the approved addresses of the direct path
  (while the direct path itself holds one, a free port on the same address). On the other
  device, enter the code and one of these addresses (with its port, e.g.
  `192.168.1.10:7450`) as "Address of the other device", then "Pair".
- The listener runs only from "Show code" until the pairing ends, at most 10 minutes. It takes
  one connection and closes at once, so a second device is refused; a connection that sends
  nothing within 30 seconds ends the attempt. After 3 failed direct pairings within
  10 minutes no listener starts until the oldest is 10 minutes old.
- Nothing is discovered or broadcast; the same protocol, digits and one-attempt rule apply.
  The system policy key `direct_path = false` also forbids pairing directly.

Each side chooses the level of the other: pairing a laptop as "Own device" on the PC does
not give the PC any rights on the laptop.

## Trust levels

| Level | Confirmation on this device | At most |
|---|---|---|
| Own device | none | view, type, existing sessions, new sessions, files – as ticked |
| Trusted | every connection | view and type, only in sessions you share with it |
| Guest | every connection | view; type only where you let it in a shared pane (never by default) – always with an end |

Rights can be narrowed within the level at any time ("Change"); a change reaches running
connections at once (they are only ever narrowed; a device lowered to a level that needs a
confirmation is disconnected).

For a trusted device or a guest, a card asks "… wants to connect" with the device's level,
the way it came, its fingerprint and what it asks for. **Deny** is the default (Enter,
Escape, a click beside the card); without an answer the connection is refused after a
minute.

## Security key

A device can additionally need the touch of a security key (YubiKey or another FIDO key on
USB) before every connection with it, either way: "Change" → **Security key** → "Set up",
then touch the key. From then on:

- When the device connects to this one, the card asks you to touch the key first (it offers
  only "Deny" until then); a trusted device or a guest still needs your "Allow" afterwards.
  An own device is let in by the touch.
- Before this device connects to it, the key must be touched.
- No key plugged in, no touch within 30 seconds, another key or an answer that does not
  verify: the connection is refused, and a notice says why. Nothing is skipped silently.

The key signs a fresh random challenge each time; Patina checks the signature against the
public key stored at setup in `devices.toml` (the key keeps its secret; nothing about it is
in the keyring). The key needs no PIN (FIDO U2F, which FIDO2 keys speak too). The touch
proves that someone with the key is at this device, so set it up only for devices you
connect to or from while you are here. "Take off" removes the requirement; a lost key is
taken off the same way. Linux gives the logged-in user access to FIDO keys through udev
(systemd 244 and newer do this by themselves; otherwise install your distribution's udev rules
for FIDO keys, e.g. the libfido2 package); without it the notice says so.

## Devices

The list shows each device's level, rights, end, last contact and fingerprint, and how many
connections run.

- **Block**: one click; the device cannot connect any more and every running connection of
  it ends at once. "Unblock" lets it in again. Pairing a blocked device again is refused
  ("unblock it first"): a new pairing never lifts a block.
- **Change**: level, rights and end ("No end", 1 hour, 1 day, 7 days; guests always have an
  end, from 15 min), and the security key.
- **Remove**: forgets the device and its key; it can only connect after a new pairing.

Only the window that runs remote access changes the devices. In another Patina window the page
only shows them and says "Another Patina window runs remote access: change the devices there."
A block or removal still written by another process of yours (the session service, an older
window) reaches the running remote end within a second and ends the device's connections.

## Shells of a paired device

**Shells** beside a device (or "Kept shells on “…”" in the command palette or the host
picker) connects to that device and lists the shells its session service keeps (see
[Persistent sessions](persistent-sessions.md)): the pane's name and host there, the size, when
it was last active, and whether a window or another device shows it now.

- **Open** shows the shell in a new tab here; **New shell** starts one over there. Typing,
  output and the size go through the end-to-end encrypted connection.
- Closing the tab only detaches the shell: it keeps running on the other device, which can
  show it again (and so can this device, later). Opening a shell that the other device's
  window shows moves it here, as when another window attaches.
- What works is the other device's decision, by the rights it gave this device: the list and
  opening need "existing sessions", a new shell needs "new sessions", both need "view";
  without "type" the tab only watches. A refusal is said in the list or in the tab, never
  more than allowed is shown. Trusted devices and guests never get these rights.
- Such a tab is kept nowhere (session, layouts, closed tabs) and cannot be shared onwards.

## Limits

- Only this device decides who gets in; a relay never sees names, keys or rights.
- Devices that are not paired, are blocked, ran out of time or are not allowed by the policy
  get no answer at all and never cause a card. Repeated failed attempts are slowed down
  (exponential, from 1 second up to 15 minutes per source). The brake applies to handshakes
  only: a connection that is already open is never slowed down by it.
- At most 64 paired devices; at most 4 questions wait at once.
- The system policy can lower the highest level, bound guests and require a security key
  (see [System policy](policy.md#from-the-2x-keys-to-rules)).

## Security notes

- Keys: system keyring only, never in files, logs or exports. Export/import does not carry
  paired devices: pair again on a new computer.
- Every pairing, connection, decision, rights change, security key change, block and end is
  written into the evidence log, on both sides: `remote-access-<time>.log` in the recording
  folder (see [Evidence log](evidence-log.md)). It names devices by name and the start of
  their fingerprint, never a key or a code.
- Compare the fingerprint shown on the card with the other device when in doubt.

## Switching it off

Remote access, live sharing and the relay administration are the module `relay`
(Settings → Plugins & modules → Modules, see [Modules](modules.md)). Switched off, it is gone from the menu, the
palette and Settings (no "Relay & sharing" page), and it stops at once: shares and watched panes
end, device sessions and relay connections close, nothing listens any more, a pairing that
waits is dropped and the device key leaves the memory. The session service does not serve the
kept shells while no window is open either. The paired devices, `relays.toml` and the keys in the
keyring stay; switched on again, remote access starts as your settings say.
