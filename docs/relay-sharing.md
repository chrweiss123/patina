# Sharing over a relay

Members of a relay's team (see [Relay management](relay-management.md)) can share
snippets and runbooks in folders on the relay, end-to-end encrypted. In Patina it is a
second kind of [team library](team-library.md): Settings → **Team library**, section
"Relay library: *relay*". It is shown for every relay where this device is an active member
and has the feature "sharing/storage". "Sync" fetches what changed; nothing is fetched or
sent without a click.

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
- **Waiting for the key**: you may read, but nobody who manages the folder has handed
  this device its key yet. It happens the next time such a member syncs.
- **No access**.

## Rights and inheritance

Per folder and member: **Read**, **Write** (also read) or **Manage** (also write:
subfolders, rights, keys), or **Inherit**. A folder without its own setting for a member
inherits the setting of the nearest folder above that has one; a setting on a subfolder
overrides it. Admins always have everything. Nobody can give more than they hold. The
"Rights" editor shows for each member what is set here and what they inherit; it is only
offered to members who manage the folder.

## Keys

Every folder has its own random key. Patina wraps it for each reader's storage key (a
post-quantum hybrid key, its secret part in your keyring). A key goes to a new reader only
after a checked member clicks **Confirm device**, never on its own. Roles at the relay do not
count for this, so an Admin made with the relay's admin code (possibly the relay's operator)
gets no key either until a checked member confirms the device.

## New devices and confirming them

Patina checks devices end to end, not through the relay. A member counts as checked on your
device when it is:

- **this device**;
- a **paired device**: bound to one of your devices in Remote access → Devices that you
  paired with the 8-digit comparison and set to Own device or Trusted;
- **confirmed by** a member you already trust.

Every other member is **not confirmed**. The rights editor and the Management devices list
show this state next to each member's short fingerprint.

When a member that is not confirmed, or has no key yet, may read a folder, the folder shows
**New device with access: name · fingerprint**:

- **Confirm device** is offered when the device is checked, you manage the folder and you
  hold its key. Compare the fingerprint with the device's owner by phone or in person first.
  Confirming hands it the keys of the folders you manage, and other members see that you
  confirmed it.
- For a device that is not confirmed, pair with it first, or ask a member who did.
- **Not now** hides the notice until Patina restarts.

If you are the first Admin and trust nobody yet, the library says so: pair your other devices
or your colleagues' devices, then confirm them in the library.

When a member loses read access (removed, blocked, rights changed), the folder gets a new
key before anything new is written to it; the member who lost access does not get it.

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

Items whose writer no longer may write in the folder are listed as "unverified" and not
opened.

## What the relay sees

Folder ids and the tree's shape, member keys, roles and rights, item ids, versions, sizes and
times. Never folder names, item names, contents or keys: they are encrypted on your device
(XChaCha20-Poly1305 with per-folder keys) and signed by their writer.

## On this computer

Patina keeps the encrypted items as the relay sent them in its state folder
(`team/<relay>.objects`, readable only by you), never decrypted. Folder keys stay in memory,
the storage key in the keyring. Removing the relay in Settings → Remote access removes them.

## Limits

An item is at most 64 KiB encrypted by default (the relay's `[storage]` settings, at most
100 KiB). Snippets and runbooks only; one sync lists up to 32,768 items per folder.
