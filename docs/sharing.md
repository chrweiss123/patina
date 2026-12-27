# Live sharing, security status, emergency stop

Live sharing shows one pane to your paired devices or to a guest – live, end to end encrypted
with post-quantum keys. The others watch; nobody types unless you let them. Pairing and trust
levels are described in [Remote access: pairing and devices](remote-devices.md), the protocol
in [Protocol of remote access](protocol.md).

## Share a pane

Right-click the pane → **Share pane…** (or the palette: "Share pane…"). The sidebar panel
**Remote access** opens with the form:

1. Tick the paired devices that may watch. Only devices that are let in now and have the right
   to view are listed.
2. Or tick **Invite a guest with a one-time code**: the code is valid for one guest for the
   time set under Settings → Remote access → Sharing ("Guests may watch for", 60 minutes by
   default).
3. **Share**.

Each device gets an offer and decides on its side whether to watch. A guest types the code on
its device; both screens then show digits. Press **They match** only when they are exactly the
same on both screens; otherwise **They differ** (the code is used up and nothing is stored).
The guest's connection must still be allowed in the confirmation card, as every guest
connection is.

While a pane is shared, a bar on top of it names who watches and who may type. **Manage**
opens the panel, **End sharing** ends it for everybody with one click.

## Watching and typing

- Everybody only watches at first.
- **Allow typing** lets one viewer type in this share; **Stop typing** takes it back at once.
  Only devices whose grant holds the right to type can be allowed. For a guest the right to
  type is never on by default: it counts only after you allowed it in that share, and it ends
  with the share, the guest's time, the screen lock and the emergency stop.
- What a viewer types goes through the same checks as your own typing: the protection of live
  hosts asks before it reaches such a pane, and pastes are cleaned and checked as yours are.
- **Remove** stops sharing with one viewer.

The device that watches gets the pane in a tab of its own, **Shared: …**, read-only. Its keys
go nowhere until the sharer allowed typing; then they go to the shared pane. **Leave** closes
the tab and tells the sharer. A shared tab is not saved with the session, layouts or closed
tabs.

## Presentation mode

What viewers get is what your screen shows, after presentation mode masked it: with
presentation mode on, they see the same dots instead of addresses, host names, users and
secrets that you see. A guest code in the panel is masked too.

Viewers never get the raw output of programs: Patina sends the screen's rows (text, colours,
bold and the like, the cursor) and the viewer draws them itself, so no escape sequence of a
program reaches the viewer's terminal.

## Hints before sharing

Sharing a pane that is connected to a host of your hint patterns (Settings → Remote access →
Sharing → "Hint for these hosts", patterns as for live hosts) or that has a VPN shows a hint in
the form first. The system policy can forbid sharing such panes.

## Security status

The panel lists every remote connection with:

- **End to end**: encrypted, and every procedure of the session's suite as the session
  names it (key exchange, signatures, encryption; see [Protocol of remote access](protocol.md)).
- **Peer**: the device's name and fingerprint, verified at pairing.
- **Path**: direct, or the relay's name.
- **Outer layer**: the TLS between this device and the relay, and whether its key exchange is
  post-quantum. The direct path has none.
- **Next key update** of the end-to-end session.

A connection turns red and asks first when something differs from the usual: the peer shows a
new key (a renewed device key, still signed by its root key) or the outer layer is not
post-quantum. Until you answer **Continue**, nothing is shared over it and nothing typed
over it (keys, pastes) is accepted or sent; **Disconnect** ends it.
**Outer layer post-quantum only** is on by default (Settings → Remote access → Sharing; the
system policy can hold it on): connections whose outer layer is not post-quantum end at once
instead of asking. Switch it off only for a relay behind a reverse proxy without post-quantum
key exchange; the end-to-end layer inside is post-quantum either way.

## Emergency stop

**Emergency stop** in the Remote access panel, or in the palette ("Emergency stop: end all
remote connections and shares"), ends at once: every connection, every share and watched
tab, every offer and guest code, and every guest's access. It is always there, also when the
policy forbids sharing.

Guests' access also ends on its own:

- when the screen is locked (logind or the screen saver over D-Bus),
- after the idle time without typing in Patina (Settings → Remote access → Sharing, 15 minutes
  by default),
- when their time is up.

## Evidence log

Every share, offer, viewer, typing permission, its end and the emergency stop are noted in the
evidence log of remote access (`remote-access-<time>.log`, with the recordings), with the
device's name and fingerprint, never a code. A shared pane that is being recorded also gets the
note in its own recording. The watching device notes what it watched.

## Settings and policy

Settings → Remote access → **Sharing**; in the configuration file the `[sharing]` table (see
[Configuration file](configuration.md)). The system policy's `[remote]` table can forbid
sharing, guests, flagged panes and outer layers without post-quantum key exchange (see
[System policy](policy.md)).

## The messages

Inside an end-to-end session, live sharing uses the payload tags 0x20–0x3F
([Protocol of remote access](protocol.md)):

| Tag | Message | Direction | Fields |
|---|---|---|---|
| 0x20 | Offer | sharer → viewer | share u32, title str |
| 0x21 | Accept | viewer → sharer | share u32 |
| 0x22 | Decline | viewer → sharer | share u32 |
| 0x23 | Screen | sharer → viewer | share u32, flags u8, cols u16, rows u16, cursor u16 u16, modes u8, n u16, n × (row u16, line) |
| 0x24 | Keys | viewer → sharer | share u32, bytes |
| 0x25 | Paste | viewer → sharer | share u32, str |
| 0x26 | Typing | sharer → viewer | share u32, allowed u8 |
| 0x27 | End | sharer → viewer | share u32 |
| 0x28 | Leave | viewer → sharer | share u32 |

A line is `text str | n u16 | n × run`; a run is `len u16 | fg | bg | flags u8` (bold, dim,
italic, underline, inverse, strike); a colour is `0` (default), `1 index u8` or `2 r g b`.
Screen flags: 1 = the viewer clears first, 2 = the cursor is shown; modes: 1 = application
cursor keys, 2 = application keypad. Only rows that changed are sent, at most 56 KiB per
message. Integers are big-endian, variable fields carry a `u32` length checked against a limit
(title 256 bytes, 1000 columns, 500 rows, 8000 bytes per line, 4096 bytes of keys, 48 KiB per
paste), and trailing bytes are refused. Keys and pastes are taken only from a viewer that may
type, after the connection's current rights were checked for that frame.
