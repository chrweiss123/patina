# Sharing over a relay

Members of a relay's team (see [Relay management](relay-management.md)) can share
snippets and runbooks in folders on the relay, end-to-end encrypted. In Patina it is a
second kind of [team library](team-library.md): Settings → **Snippets & automation → Team library**, section
"Relay library: *relay*". It is shown for every relay where this device is an active member
and has the feature "sharing/storage". "Sync" fetches what changed; nothing is fetched or
sent without a click.

## First steps

The first admin is the device that activated management with the admin code. Being admin at
the relay governs management only, never folder keys: a key goes only to a device that the
sender itself checked end to end (see [Who gets keys](#who-gets-keys)).

1. **Set up**: activate management with the admin code (see
   [Relay management](relay-management.md#activate)). The other devices join with an
   invitation and your approval under Management, with the feature "sharing/storage".
2. **First admin**: create a folder ("New folder"). You make its key; nobody else has it.
3. **Your own second device**: pair it with this one (Settings → Connections → Relay & sharing → Devices,
   "Show code" on one, "Enter a pairing code" on the other, store the pairing only when the 8
   digits match, level **Own device** on both sides). Give it rights on the folder ("Rights");
   it then shows under **New device with access** as "paired device “*name*”". Click **Confirm
   device**: that hands it the folder key. It gets only your folders this way, nothing of a
   colleague's.
4. **A colleague joins**: pair with their device the same way (level **Trusted** on both
   sides), give it rights, and confirm it. The colleague's own folders stay closed to you until
   the colleague, paired with you, confirms you there, and the same holds for your second
   device. Being admin does not get you in either: a key you make for their folder yourself (a
   new epoch) is refused by every device, and nobody's Patina hands you a key because of it.

Each device publishes its binding by itself on its next sync, once its keys exist and the
keyring is unlocked.

## Who gets keys

Roles at the relay decide who may use and manage the relay, never who gets folder keys: the
relay's operator can make any device a member or an admin. Each Patina checks for itself:

- itself;
- members that are its paired devices with the level Own device or Trusted now (each member
  publishes a signature of its device that only devices paired with it can check; guests,
  blocked devices and ended time-limited pairings do not count).

There is no global "trusted" mark and nobody confirms devices for others. Patina hands a folder
key only to a member it checked, only after **Confirm device** in that folder, and never on its
own. It takes keys only from members it checked, and shows items written by anybody else as
"unverified" without opening them.

On top, a member must **count** in the folder. The creator counts from the start; anyone else
counts once a different member who counts confirmed it there (handed it a key). Losing read
access ends that. Making a key for yourself never counts: a device, paired or not, that starts a
new key of its own (for example an admin by code, or a device whose access was taken away and
given back) gets no key from anybody because of it, and nobody uses its key. Unpairing or blocking a device under Relay & sharing
→ Devices, or the end of its pairing, takes it out at once.

### New device with access

A folder lists under **New device with access** every member that may read it (by its rights,
also inherited, or as an admin) and that you did not check, that does not count in the folder
(nobody who counts confirmed it there, or not since it last lost access – also an admin holding
only a key it made itself), or that has no key of the folder's current epoch yet: a newly approved device, a colleague's new laptop, a device that got rights
just now, but also a device that someone else (possibly the relay's operator) made admin. Each
row shows the device's name, its **fingerprint** and how your Patina sees it:

- **paired device “*name*”**: it is one of your paired devices. **Confirm device** hands it the
  key.
- **not checked by you**: there is no button. Pair with it to confirm it; until then the
  members who checked it hand it the keys.

**Confirm device** first asks again and shows the fingerprint. Confirming hands the device the
keys of this folder and of its subfolders that you manage and hold the key of, and the log
records that you handed them over (other members, and the relay, see that).

Before you confirm, check:

- that you expect this device. The name was given at approval and proves nothing;
- the **fingerprint**: ask its owner to read it from their screen (Settings → Connections → Relay
  & sharing → Relays → the relay's Management, line “This device: …”) by phone or in person, not over a
  chat that runs through the same relay. All 16 hex digits must be the same (the folder shows
  them in groups of four).

A device you do not know: do not confirm it, tell an admin, and block or remove it under
Management.

**Not now** hides a device's notices until Patina restarts. The rights editor and the
Management devices list show the same trust state next to each member's short fingerprint.

## Folders

Admins create the top folders ("New folder"), whoever manages a folder and counts in it (see
[Who gets keys](#who-gets-keys)) creates subfolders in it ("Subfolder"). A manager that nobody
confirmed in a folder, an admin by code for example, cannot put a subfolder into it. For example:

```text
Ops
├── SOD
├── NOC
└── SOC
```

Each folder shows its sync status:

- **In sync**: what this device has is what the relay has.
- **N changes**: the last sync brought new, changed or deleted items.
- **Conflict copy made**: see below (until the next "Sync").
- **Waiting for the key**: you may read, but nobody who checked this device and manages the
  folder has confirmed it yet (see [New device with access](#new-device-with-access)).
- **No access**.

## Rights and inheritance

Per folder and member: **Read**, **Write** (also read) or **Manage** (also write:
subfolders, rights, keys), or **Inherit**. A folder without its own setting for a member
inherits the setting of the nearest folder above that has one; a setting on a subfolder
overrides it. Admins always have everything. Nobody can give more than they hold, and only
an Admin changes the rights of someone else who manages the folder (so co-managers of a folder
cannot lock each other out). The
"Rights" editor shows for each member what is set here and what they inherit; it is only
offered to members who manage the folder.

## Keys

Every folder has its own random key, made by the device that creates the folder. Patina wraps
it for each confirmed reader's storage key (a post-quantum hybrid key, its secret part in your
keyring). Only a device that holds a key can hand it on, and it hands on only keys it accepted
itself. A sync wraps the current key again for the readers you checked and confirmed in the
folder that lack it (after a new storage key, or after a new key from a manager who did not
check them); older keys only through "Confirm device". A device changes its storage key at most
once a day.

Each key is recorded in the log by a fingerprint (a commitment) when it is made. A device
refuses a key handed to it that does not match: it says so and does not use it. To fix that,
somebody who manages the folder takes the device's access away, grants it again and confirms
the device again, which renews the key.

When a member loses read access (removed, blocked, rights changed), the folder gets a new
key before anything new is written to it. The manager's Patina wraps it for the readers it
checked and that count in this folder (confirmed since they last lost access to it); the managers
who checked the other readers hand it on to them on their next sync. The member who lost access
does not get it, and nobody new does.
**A loss of access needs a new confirmation:** a member whose read access to a folder was taken
away (rights, block) gets its keys again only after a new **Confirm device** there by a member
who checked it and counts, whoever gives the access back (possibly the relay's operator), and
also when it starts a new key of its own. That holds also if the relay holds log entries back:
before Patina hands over a key it checks the recipient again on the newest log, and a
**Confirm device** click carries the log position of the page it was shown on: a loss of access
after that position (also one a refresh under Management brought in since) voids the click, and
Patina says "Not confirmed: the device's access changed in the meantime. Check it again." – the
notice stays, check the device again and confirm it anew. A folder whose current
key comes from a device you did not check ("Key from an unconfirmed device") is not written
to until somebody who manages it renews the key.

**Removed members keep their old copies.** Whatever a member fetched, took into their own
snippets or runbooks or still has in their cache stays on their computer. Removing a member
only stops them from getting anything new. Change secrets they knew.

## Items

- **Share here** puts one of your own snippets or runbooks into the folder; sharing one with
  the same name again sends a new version.
- **Take into mine** adds the item to your own snippets or runbooks (under a free name when
  the name is taken). It is your own copy from then on.
- **Delete** removes it for everybody in the folder (needs Write).

**Conflicts.** When somebody else changed an item after you last synced, Patina never
overwrites their version: yours is stored as a new item "*name* (conflict *yyyy-mm-dd
hh:mm*)" and you are told. Compare both and delete the one you do not need.

Items whose writer no longer may write in the folder, or whom you did not check, are listed as
"unverified" and not opened.

## What the relay sees

Folder ids and the tree's shape, member keys, roles and rights, who handed keys to whom, item ids,
versions, sizes and times. Never folder names, item names, contents, keys or which device a
member is: they are encrypted on your device
(XChaCha20-Poly1305 with per-folder keys) and signed by their writer.

## On this computer

Patina keeps the encrypted items as the relay sent them in its state folder
(`team/<relay>.objects`, readable only by you), never decrypted. Folder keys stay in memory,
the storage key in the keyring. Removing the relay in Settings → Connections → Relay & sharing removes them.

## Limits

An item is at most 64 KiB encrypted by default (the relay's `[storage]` settings, at most
100 KiB). Snippets and runbooks only; one sync lists up to 32,768 items per folder.
