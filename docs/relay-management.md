# Relay management

A relay you run yourself can know who may use it: devices are approved once, admins and
approvers manage them in Patina, and every change is in a signed log that every member
verifies. Before management is activated, a relay works as before (access with invitations
only).

## Activate

1. Get a one-time **admin code**: `patina-relay admin-code` as the relay's user (`init` on a
   terminal printed one too). It works for 24 hours (see [Relay](relay.md#admin-code)).
2. In Patina: **Settings → Connections → Relay & sharing → Relays**, the relay's **Management** button, then
   **Activate management…**, enter the code (case, spaces and dashes do not matter) and
   **Activate**.

This device becomes the relay's first admin. Approved devices get every feature by default
(change it under Features); without remote access or session sharing a device cannot forward
anything through the relay. The code is used up; `patina-relay admin-code` issues a new one. A device
that enters a later code becomes admin too, and every member sees that in the log: the
operator can always make itself admin, but never unnoticed.

A role at the relay governs management only and never brings folder keys, for the first admin
neither: a key goes only to a device the sender itself checked end to end. To start sharing,
create a folder, pair your own and your colleagues' devices under Relay & sharing → Devices
(8-digit comparison) and confirm them in the folder. An admin reaches other members' folders
only when a member that paired with it confirms it there. The steps are in
[Sharing over a relay](relay-sharing.md#first-steps).

## Roles

- **Admin**: everything – roles, features, settings, blocking anyone. The last admin cannot
  be demoted or blocked.
- **Approver**: approves waiting devices and blocks or unblocks plain members.
- **Member**: uses the relay within its features. While an admin has turned on **Every member
  may approve devices**, members approve waiting devices too.

The **Management** section with the queue, the devices, the settings and the log is shown to
admins and approvers only; members see their own status, and the queue while every member
may approve devices.

## Queue and devices

A new device waits for an approval when it first connects (also your own other devices that
used the relay before activation). **Approve** makes it a member under the name it gave (a
device without a usable name gets its short fingerprint as its name): it may
then use the relay, but it gets folder keys only once a device that checked it end to end
confirms it (see [Who gets keys](relay-sharing.md#who-gets-keys)). A device is
identified by a short fingerprint of its access key for this relay; your own is marked
“this device”. A badge marks admins made with the relay's admin code.

**Block** refuses a device at the relay until **Unblock**. An unblocked device gets no folder
keys back on its own: it needs a new **Confirm device** in each folder
([sharing](relay-sharing.md#new-device-with-access)). **Remove…** (admins only, not for
the last admin) removes a device for good after a confirmation: it cannot be undone, and the
device keeps whatever it already downloaded.

## Features

Per device and as a default for approved devices: **remote access**, **session sharing** and
**sharing** (the shared storage). Admins always have all three. The relay can only tell
whether a device may connect to others at all; remote access and session sharing are told
apart by the Patina devices themselves. An approved device with neither remote access nor
session sharing is refused when it connects to others; its relay status then says that the
relay admin has not enabled them.

A switch changes only its own setting or feature, on the newest log: what another admin
changed meanwhile stays. If somebody switched that same setting meanwhile, nothing is signed
and the section says so.

## Invitations

Admins create invitations in the section: a label, how many devices may use it (default 1)
and for how many days (default 7). Patina makes the code, the relay keeps only its hash, and
the log records the label, expiry and uses. The invitation line is shown once to copy and
hand over (hidden in presentation mode); the new device adds the relay with it and then waits
for an approval. **Withdraw** ends an invitation. Invitations made with
`patina-relay invite` on the relay work as before.

## The log

Every change is an entry signed by the device that made it and countersigned by the relay.
Patina checks the whole chain and every rule, pins the log's first entry on first contact
(its fingerprint is shown) and remembers the newest entry: a relay that shows another log,
a shorter one or a fork is refused, and nothing of it is used. If the operator really started
the relay over, remove the relay in Patina and add it again. The verified entries are kept
in Patina's state folder (`team/`, private file modes); they are signed and public to the
members, nothing secret.

Nothing changes on its own: opening a relay's management section syncs it once, **Refresh**
syncs again, and each button sends one signed change. Once a device is an active member,
Patina publishes its storage key for the shared storage (the secret half stays in the
keyring).

Each sync or change ends after 60 seconds (a sharing job after 5 minutes) or 64 MiB of log in
all, so a relay cannot keep the section busy. What was verified until then is kept, so the
first sync of a big log may take several Refreshes, each continuing where the last stopped. A relay that is busy (“too many attempts”) gets the same change again at most
twice, after a growing wait. When the relay refuses because a device's daily budget for log
entries is used up or the log is nearly full (see [Relay](relay.md)), Patina says so and does
not try again on its own.

What the relay's operator sees (device fingerprints, roles, names given at approval, times)
is listed in [Relay](relay.md#what-the-operator-can-see).
