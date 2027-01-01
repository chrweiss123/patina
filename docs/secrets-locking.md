# Locking the vault

The page **Settings → Password manager → Locking & notices** holds every rule for when the vault locks,
what you are told afterwards, and how long accesses of scripts wait. Each rule has a coloured
dot:

- **free** (green): change it as you like.
- **with warning** (yellow): turning it down asks for a confirmation first.
- **fixed** (grey, with a lock): Patina decides, nothing turns it off.

Changes wait for **Apply** on the page, like on every page that confirms.

## The rules

| Rule | Kind | Default | Range |
| --- | --- | --- | --- |
| Lock when the screen locks | with warning | on | on, off |
| Lock after being idle | free | 15 min | 1–240 min |
| Lock when the machine goes to sleep | fixed | always | – |
| Lock when Patina quits | fixed | always | – |
| Unlock again after at most | free | 12 h | 4, 8, 12 or 24 h |
| Notice after an automatic lock | free | on | on, off |
| Pending accesses expire after | free | 10 min | 1–30 min |
| Quick unlock | with warning | off | off, keyring, TPM 2.0 |

"Unlock again after at most" counts from the password: after that time the vault locks even if
you keep using it, and never stays open longer than 24 h.

Quick unlock opens the vault without the password after the idle lock only. After a screen
lock, sleep or a restart the full unlock is always needed. Keyring and TPM 2.0 appear only where
they work on this machine; the page says why a mode is missing. Each Patina (one per display)
keeps its own quick unlock: a second one that starts removes only what Patinas that are gone
left behind (known by process id and start time), never the quick unlock of a running one.

## The notice

After an **automatic** lock a bar appears under the tab bar: *Vault locked at 14:32 · idle time*
(local time; the cause is idle time, screen lock, sleep or age limit). It never takes the
keyboard focus: keys keep going to the terminal. **Unlock** opens the unlock (the quick unlock if
you set it up), **×** closes the bar. A lock you do by hand leaves no notice. The rule "Notice
after an automatic lock" turns the bar off.

## Waiting accesses

When a script asks for a secret while the vault is locked, the request waits. The bar then says
*2 accesses wait*; open the list to see who asked, for what, how long ago and when it expires.

- **Release** works only after the unlock, and asks once for each access (the approval card).
  While the vault is locked the button is off.
- **Deny** works at any time.
- An access nobody answers expires after the time set above and the script gets a refusal.

In presentation mode the names in the list are masked like everywhere else.

## The status bar

The pill of the vault in the status bar shows an open lock (green) while the vault is open and a
closed lock (yellow) while it is locked or an access waits. Hover for the minutes left. A click
opens the Vault page.

## System policy

A system policy (`/etc/patina/policy.toml`, section `[secrets]`) can narrow these rules, never
loosen them. A rule the policy holds is shown as fixed with the note *Set by the system policy*.
