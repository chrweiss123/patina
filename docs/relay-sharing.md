# Sharing over a relay

Members of a relay's team (see [Relay management](relay-management.md)) can share
snippets and runbooks in folders on the relay, end-to-end encrypted. In Patina it is a
second kind of [team library](team-library.md): Settings → **Team library**, section
"Relay library: *relay*". It is shown for every relay where this device is an active member
and has the feature "sharing/storage". "Sync" fetches what changed; nothing is fetched or
sent without a click.

## First steps

The first admin is the device that activated management with the admin code. Being admin at
the relay gives it no folder keys, and no other device takes keys from it just because of its
role: keys go only between devices that checked each other end to end (see
[Who gets keys](#who-gets-keys)). To start sharing:

1. **Activate** management with the admin code (see [Relay management](relay-management.md#activate)).
2. **Create a folder**: here, "New folder".
3. **Pair** with your own other devices and with your colleagues' devices: Settings → Remote
   access → Devices, "Show code" on one, "Enter a pairing code" on the other, and store the
   pairing only when the 8 digits match. Choose the level **Own device** (yours) or **Trusted**
   (a colleague's) on both sides: each device decides for itself, and a guest does not count.
   The other device also needs to be a member of the relay (an invitation and your approval
   under Management) with the feature "sharing/storage". Each device publishes its binding by
   itself on its next sync, once its keys exist and the keyring is unlocked.
4. Give it rights on the folder ("Rights"). It then shows under **New device with access** as
   "paired device “*name*”". Check it and click **Confirm device**: that hands it the folder key.
5. **Confirmed members can confirm others.** A colleague you trust pairs with their own
   devices or with further colleagues; their Patina vouches for those by itself, so yours trusts
   them too ("confirmed by *name*"), and anyone who manages the folder can then confirm them.

## Who gets keys

Roles at the relay decide who may use and manage the relay, never who gets folder keys: the
relay's operator can make any device a member or an admin. Each Patina trusts:

- itself;
- members that are its paired devices with the level Own device or Trusted (each member
  publishes a signature of its device that only devices paired with it can check);
- members vouched for by a member it already trusts. Each Patina vouches by itself for the
  members that are its paired Own or Trusted devices, and "Confirm device" vouches too.

Patina hands a folder key only to a member it trusts, and only after **Confirm device** in that
folder, never on its own. It takes keys only from members it trusts, and shows items written
by anybody else as "unverified" without opening them. A member that nobody you trust has
checked gets nothing from you and reads nothing you write, whatever its role.

**Confirming is passed on.** Whoever you trust vouches for the devices it pairs with as Own
device or Trusted and for those it confirms, and you then trust those too. Confirm only devices
whose owner you would let confirm others, and pair as Own device or Trusted only where you mean
it. Blocking or removing a member, or unpairing its
device, takes back its own trust and that of the members only it confirmed. When you unpair a
device (or its time-limited pairing ends), your Patina also withdraws its confirmation of it on
the next sync, so members who trust you stop trusting it too. A blocked device stays out after
an unblock until its paired devices or a click confirm it again.

### New device with access

A folder lists under **New device with access** every member that may read it (by its rights,
also inherited, or as an admin) and that you do not trust yet, or that has no key of the
folder's current epoch yet: a newly approved device, a
colleague's new laptop, a device that got rights just now, but also a device that someone
else (possibly the relay's operator) made admin. Each row shows the device's name, its
**fingerprint** and how your Patina sees it:

- **paired device “*name*”**: it is one of your paired devices. **Confirm device** hands it the
  key.
- **confirmed by *name***: a member you trust confirmed it. **Confirm device** hands it the key.
- **not confirmed**: nobody you trust has checked it. There is no button: pair with it first
  (8 digits), or ask somebody who paired with it to confirm it.

**Confirm device** first asks again and shows the fingerprint. Confirming hands the device the
keys of this folder and of its subfolders that you manage, and the log records that you
confirmed it (other members, and the relay, see that).

Before you confirm, check:

- that you expect this device. The name was given at approval and proves nothing;
- the **fingerprint**: ask its owner to read it from their screen (Settings → Remote access →
  Relays → the relay's Management, line “This device: …”) by phone or in person, not over a
  chat that runs through the same relay. All 16 hex digits must be the same (the folder shows
  them in groups of four).

A device you do not know: do not confirm it, tell an admin, and block or remove it under
Management.

**Not now** hides a device's notices until Patina restarts. The rights editor and the
Management devices list show the same trust state next to each member's short fingerprint.

## Folders

Admins create the top folders ("New folder"), whoever manages a folder creates subfolders
in it ("Subfolder"). For example:

```text
TOOC
├── SOD
├── NOC
└── SOC
```

Each folder shows its sync status:

- **In sync**: what this device has is what the relay has.
- **N changes**: the last sync brought new, changed or deleted items.
- **Conflict copy made**: see below (until the next "Sync").
- **Waiting for the key**: you may read, but nobody you trust who manages the folder has
  confirmed this device yet (see [New device with access](#new-device-with-access)).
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

Every folder has its own random key. Patina wraps it for each confirmed reader's storage key (a
post-quantum hybrid key, its secret part in your keyring). Only a device that holds a key can
hand it on. A member confirmed in the folder whose storage key changed gets the current key
again automatically; older keys only through "Confirm device". A device changes its storage key at
most once a day.

Each key is recorded in the log by a fingerprint (a commitment) when it is made. A device
refuses a key handed to it that does not match: it says so and does not use it. To fix that,
somebody who manages the folder takes the device's access away, grants it again and confirms
the device again, which renews the key.

When a member loses read access (removed, blocked, rights changed), the folder gets a new
key before anything new is written to it. It goes to the readers confirmed in this folder since
they last lost access to it; the member who lost access does not get it, and nobody new does.
**A loss of access needs a new confirmation:** a member whose read access to a folder was taken
away (rights, block) gets its keys again only after a new **Confirm device** there, whoever
gives the access back (possibly the relay's operator). A folder whose current
key comes from a device nobody here confirmed ("Key from an unconfirmed device") is not
written to until somebody who manages it renews the key.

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

Items whose writer no longer may write in the folder, or whom you do not trust, are listed as
"unverified" and not opened.

## What the relay sees

Folder ids and the tree's shape, member keys, roles and rights, who confirmed whom, item ids,
versions, sizes and times. Never folder names, item names, contents, keys or which device a
member is: they are encrypted on your device
(XChaCha20-Poly1305 with per-folder keys) and signed by their writer.

## On this computer

Patina keeps the encrypted items as the relay sent them in its state folder
(`team/<relay>.objects`, readable only by you), never decrypted. Folder keys stay in memory,
the storage key in the keyring. Removing the relay in Settings → Remote access removes them.

## Limits

An item is at most 64 KiB encrypted by default (the relay's `[storage]` settings, at most
100 KiB). Snippets and runbooks only; one sync lists up to 32,768 items per folder.
