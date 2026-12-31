# Secrets

Patina Secrets keeps passwords, tokens and keys in an encrypted vault of its own, for you
and, when you allow it, for your scripts.

## The vault

The vault is one file in Patina's data folder (`~/.local/share/patina/secrets/vault2`, the
format is in [The vault format 2](vault-format.md); a vault of version 3.0 is offered for
takeover, see below). It is encrypted as a whole: the names of your
secrets are as hidden as their values. Each secret has a name, a value, optionally a user name
and a note, an approval level and a list of places where it is used (a host, a runbook).

A name has 1 to 64 characters: letters A–Z and a–z, digits, `.`, `_` and `-`, starting with a
letter or a digit (`db-prod.password`, `GITHUB_TOKEN`). Two names that differ only in case are
not allowed.

The approval level says how scripts may read a secret: **free** while the vault is unlocked,
**confirm** each access in Patina, **confirm and touch** (also a touch of your security key), or
**blocked** for scripts. Where a general level and a secret's level differ, the stricter one
applies.

## Password, security keys and key file

The vault password needs at least 8 characters; a long passphrase is better. It cannot be
recovered: without it (and without the recovery code, if you made one) the vault stays closed.

Each way into the vault is a **lock** on the same key: the password, a security key, a
recovery code. See [The vault format 2](vault-format.md) for how they work.

- **Security key** (a YubiKey or another FIDO2 key with `hmac-secret`): with one, the vault
  opens only with the password **and** a touch of that key. Patina uses the command line tools
  of libfido2 for it; install them with `sudo apt install fido2-tools` (Patina never installs
  anything). A key with a FIDO2 PIN asks for it once, when it is set up. Setting up takes two
  touches, unlocking one.
- **A spare key.** Every key has a lock of its own. With exactly one key the page recommends a
  second one: a lost only key, with the password, is the end of the vault (the recovery code is
  the other way in). Remove a lost key's lock from the Protection page.
- **Key file** (optional): any file, up to 256 MiB, as a second factor instead of or besides a
  key. Patina uses a hash of its contents and stores neither the path nor anything that would
  let someone check a guess without the password. You pick the file at every unlock; it is never
  printed.
- **Recovery code**: shown once when the vault is made (or on "New recovery code", which voids
  the old one). Write it down; it opens the vault without the password and the factors.

Adding the first key or key file takes away the locks that need the password only, so the
factor is really required.

## Locking

Settings → Secrets → *Locking and notices*. Every rule is of one of three kinds: *free*,
*with warning* (turning the protection down asks first) or *fixed*.

| rule | kind | default |
|---|---|---|
| Lock when the screen locks | with warning | on |
| Lock after being idle (`lock_after_minutes`) | free, 1 to 240 min | 15 min |
| Lock when the machine sleeps | fixed | always |
| Lock when Patina quits | fixed | always |
| Unlock again after at most (`max_unlocked_hours`) | free: 4, 8, 12 or 24 h | 12 h |
| Notice after an automatic lock (`lock_notice`) | free | on |
| Pending accesses expire after (`pending_minutes`) | free, 1 to 30 min | 10 min |
| Quick unlock (`quick_unlock`) | with warning | off |
| Clear a copied secret after (`clipboard_clear_seconds`) | free, 0 or 5 to 300 s | 30 s |

The settings are in the [`[secrets]` section](configuration.md). A [system
policy](policy.md#settings-that-are-not-rights) can only tighten them; the page shows the value that applies and
which rules the policy holds.

- The **idle time** counts from the last use. Reading a secret from a script does not count as
  use, so a script cannot keep the vault open.
- The **longest time unlocked** counts from the last unlock with the password (or recovery
  code): neither use nor a quick unlock extends it.
- After an **automatic** lock a bar shows the reason and the local time and stays until you
  dismiss it or unlock; it takes no focus. A lock you ask for leaves no bar.
- Locking wipes the key and every decrypted value from memory. A job that holds the vault
  (changing the password, a new key) when a lock comes is wiped when it returns.
- The status bar item "Secrets state" shows "Secrets open · 12 min" with the minutes until the
  vault locks by itself, or "Secrets locked" (with the number of waiting accesses).

Patina learns of a screen lock and of a sleep from the desktop over D-Bus (logind's `Lock` and
`PrepareForSleep`, the screen saver's `ActiveChanged`, as GNOME, KDE and Xfce send them). While
the vault is open Patina holds a short sleep delay, so the key is wiped before the machine
sleeps. A screen locker that tells neither (for example a bare `swaylock` or `i3lock`) is not
noticed; then only the idle time locks the vault, so choose it short.

## Quick unlock

After the idle lock, the vault can open again without the password: **Settings → Secrets →
Quick unlock**, *Off*, *Keyring* or *TPM 2.0*.

- Only the **idle lock** leaves a way back. A screen lock, a sleep, a restart, quitting, a lock
  you ask for, the longest time unlocked and any failure end it. It works once and for the
  minutes you set (`quick_unlock_minutes`, 5 to 1440, default 60).
- It never stores the password or the vault key on disk in the clear. At the idle lock the key
  is sealed under a fresh random key; the sealed file sits in the private runtime folder (RAM
  disk), the fresh key in the system keyring (Secret Service) or sealed by the TPM to the state
  of the platform's secure boot (PCR 7; it needs `tpm2-tools` and access to `/dev/tpmrm0`,
  usually the group `tss`). Neither half alone opens anything.
- The time of the last full unlock travels with it, so it never extends "unlock again after at
  most".
- Quick unlock is off where the system policy forbids it. If the keyring is locked or the TPM
  is not usable, the page says why and the vault is locked as usual.

Anyone at your unlocked session can use it until it ends: turn it on only where that is fine.

## Pending accesses

A script that asks while the vault is locked waits (at most `pending_minutes`, then it gets
"locked"). The notice bar lists them: the program, the secret, how long ago. **Release** works
only after you unlock, **one at a time**, and always asks once more, even for a secret whose
level is *free*: you did not see that request when you unlocked. A secret that needs a touch
still needs it. **Deny** works at any time. Nothing is released by unlocking alone.

## The vault of version 3.0

A vault made by 3.0 (format 1) is not changed or deleted. At the first start with it Patina asks
"Take over the vault?"; until you say yes, the secrets features show "migration pending". Taking
over asks for the old password, makes a **backup copy** of the old file first (next to it, mode
600), shows the progress and makes a new vault with a recovery code. The old file stays where it
is, unused. A vault with a security key needs the key for the takeover.

## Tools

- **Password generator**: random passwords (8 to 128 characters; lower case, upper case, digits,
  symbols; without look-alike characters if you like; every chosen kind appears) and
  passphrases (3 to 12 words from Patina's own list of 2048 words, 11 bits per word; a
  separator, capital letters, a digit). It uses the system's random numbers, draws without
  bias and shows the entropy in bits. The EFF word list was not used: its licence (CC BY 3.0 US)
  does not sit cleanly in a GPL-3.0-or-later program; Patina's list was written for it.
- **Clipboard**: a copied secret leaves the clipboard after the set time (30 s by default), but
  only if the clipboard still holds exactly that text; if you copied something else, it stays.
  Patina keeps only a keyed digest of the copy for this, never the text.
- **Rotation reminders**: secrets whose value is older than `rotation_days` (0 = off), or than a
  limit of their own: a line `rotate: 90d` (1 to 3650 days) or `rotate: off` in the note.
- **Health check**: lists secrets with the same value (found without printing or comparing
  values openly), old secrets, secrets nobody read for half a year according to the
  [access log](#scripts) (skipped when the log does not reach back that far), and secrets
  without a place of use. It shows names and numbers, never values.

## The Secrets page

Settings → Security & privacy → Secrets (or "Secret details…" in the command palette while no
vault is unlocked).

- **Create a vault**: the password twice (a hint says how strong it looks), optionally
  **Use a security key** (and its PIN, if it has one), and the tick that a lost password or
  key cannot be recovered.
- **Unlock** asks for the password (and a touch of the security key, if the vault has one).
  Unlocking and changing the password run in the background: Argon2 takes about half a second,
  a security key waits for its touch.
- Unlocked, the page lists the secrets with their user, where they are used and their level
  for scripts, never their values. The search finds names, users and places. **New secret**,
  **Edit** and **Delete** (after a question) change the vault at once; **Lock** locks it;
  **Change password** changes the password and, if you want, the security key.
- **Show** reveals a value for 5 seconds; **Copy** puts it on the clipboard once. While
  presentation mode is on, Show stays closed (values stay hidden); Copy still copies the real
  value, as you asked for it by name. Copies of vault values never go into the
  clipboard history (with presentation mode on or off), and the evidence log writes such a
  value as `[SECRET]` when it shows up in a pane. The copy itself stays on the system
  clipboard until something else is copied: locking the vault does not take it back, and every
  program of your desktop session can read the clipboard.
- "Where used" takes places separated by commas. A place written as a host (`db01`,
  `admin@db01.example.com`, `ssh://admin@db01:22`) is what the password filler matches.

- **Sources** (below the list, while the vault is unlocked) shows the
  [password managers](#password-managers-read-only) Patina reads: their entries with user, URL
  and the name scripts use, never values. **Unlock** and **Lock** act on a click only;
  **Add KeePass file** takes the path of a `.kdbx` file and its password and/or key file
  (Patina remembers the paths in `kdbx_files` of the [`[secrets]` section](configuration.md),
  never the password); **Remove** takes a file off the list (the file stays).
- **Scripts** sets the level for every script access (`script_access`) and shows the recent
  accesses of the [access log](#scripts), with **Clear log**. While the vault is locked the
  level can only be made stricter; loosening it needs the vault unlocked.

What you type into the page's password and value fields is wiped from Patina's memory once it
was used or the dialog closes; a wrong password leaves the field empty. The toolkit keeps short
copies of its own while you type, which Patina cannot reach.

## Secret details

"Secret details…" in the command palette lists the names of the unlocked vault; choosing one
opens a small card with its name, user, where it is used and its level for scripts, the value
as dots, **Show** (5 seconds) and **Copy**. Escape or a click beside it closes the card; it
also closes when the vault locks.

## Password managers (read only)

Patina reads entries from password managers you already use (Sources on the
[Secrets page](#the-secrets-page)). It never writes to them: no entry is created, changed or
deleted, and nothing is saved in another place. Lists show names, users, URLs and groups,
never values. A value is read only when it is needed, kept in memory only for that moment and
overwritten afterwards.

They are open only while the vault is: when the vault locks (by hand, after the idle time, when
the screen locks), the lists are dropped, every KeePass file forgets its key and Bitwarden
locks if Patina unlocked it (a session you opened yourself in a terminal is left alone). A
keyring collection you unlocked stays unlocked: the keyring locks it by its own rules, and
every program of your user can read an unlocked keyring anyway.

**Names for scripts.** A script asks for an entry as `<source>:<entry>`, exactly as the page
shows it under the entry:

| Source | Name |
|--------|------|
| System keyring | `keyring:<label>` |
| KeePass file | `kdbx:<file>/<group>/…/<title>`: `<file>` is the file name without `.kdbx`, then the groups below the database's top group (`kdbx:work/Servers/web01`) |
| Bitwarden | `bw:<name>` or `bw:<id>` |

Names are exact (case and all) and looked up in the list as Patina last read it (when the
vault opens, when the source is unlocked, on **Refresh**). A name that fits two entries fits
none: rename one of them in the password manager. A vault name never contains `:`, so the two cannot be mixed up. Two
KeePass files with the same file name cannot both be added.

### System keyring (Secret Service)

GNOME Keyring, KWallet, and KeePassXC when its Secret Service integration is switched on
(KeePassXC: Settings → Secret Service Integration, then choose the groups to expose).

- Every collection of the keyring is listed. A locked collection is shown as locked; its
  entries are not listed.
- Patina never unlocks anything by itself. Unlocking a collection happens only when you ask
  for it; then the keyring (or KeePassXC) asks for its own password.
- Reading a value from a locked collection is refused without a question.
- Patina's own items (the API tokens of plugins) are not listed.

### KeePass database files (.kdbx)

Patina opens KeePass databases itself, read only, with a password, a key file or both.

- Supported: KDBX 4.0 and 4.1 (KeePassXC 2.7 and later, KeePass 2.35 and later), with
  AES-256 or ChaCha20, Argon2d, Argon2id or AES-KDF, gzip or no compression.
- Key files: the XML key files of KeePass and KeePassXC (versions 1.0 and 2.0, `.key` and
  `.keyx`), files of exactly 32 bytes or 64 hex digits, and any other file (its SHA-256, as
  KeePass does).
- Not supported, with a clear message: KDBX 3.1 and older (open and save the file once in
  KeePassXC 2.7 or later to convert it), KeePass 1.x `.kdb`, Twofish, YubiKey
  challenge-response.
- Patina keeps only a hash of your password and key file while the database is unlocked, and
  reads the file again for every list and every value, so changes saved in KeePassXC are seen.
  Locking forgets the hash.
- History entries, attachments and entries in the recycle bin are not listed.
- The file is checked before anything is decrypted: the header and every block carry an
  HMAC. A damaged or changed file is refused. Limits protect against hostile files: at most
  128 MiB, key derivation at most 1 GiB of memory and about a minute of work.

Opening a database takes as long as in KeePassXC or longer: Patina's Argon2 uses one core.

### Bitwarden and Vaultwarden

Through the official Bitwarden command line program `bw`, if it is installed. Patina never
installs it. Log in once in a terminal with `bw login` (for Vaultwarden first
`bw config server https://vault.example.com`).

- Unlocking asks for your master password and hands it to `bw unlock` in an environment
  variable of that one program, never on its command line.
- The session key `bw` returns stays in Patina's memory only. It is never written to a file or
  a log, and only `bw` itself gets it, again as an environment variable.
- Only logins are listed (name, user, first URL); notes, cards and identities are not.
- Every run of `bw` has a time limit. Locking forgets the session key and runs `bw lock`.

## Scripts

Scripts ask the running Patina; nothing reads the vault file itself.

```sh
patina secret get NAME                     # prints the value (exactly, no line break added)
patina run --env PGPASSWORD=secret:db.pw --env TOKEN=secret:api -- psql -h db.example.com
```

`secret get` prints only to a pipe or a file, never to a terminal (use it in `$(...)`).
`run` fetches every value first and starts nothing if one is missing or denied; then it
starts the program directly (no shell, the arguments as given) with your environment plus
exactly these variables. A value is never interpreted: `$(...)`, quotes and line breaks arrive
as they are. Neither command opens a window.

`NAME` is a secret of the vault or an entry of an unlocked
[password manager](#password-managers-read-only) (`patina secret get kdbx:work/Servers/web01`;
quote names with blanks).

What a script gets depends on the level: the stricter of `script_access` in the
[`[secrets]` section](configuration.md) (default **confirm**, also on the Secrets page) and the
secret's own level. An entry of a password manager has no level of its own and always needs at
least **confirm**, even when `script_access` is free: otherwise every program of your user could
read the whole password manager while it is unlocked. Its value is read after you allowed it, and
only if the name still leads to the same entry in a fresh listing (an entry renamed since is
"not found"); a value that was read while the vault locked is dropped.

- **free**: answered at once while the vault is unlocked. While it is locked, the request
  waits as a [pending access](#pending-accesses); after the unlock it still needs one release.
  Nothing is ever free while locked.
- **confirm**: a card in Patina names the secrets and the program that asks (its path, process
  id, command line, folder and the program that started it), with **Deny** and **Allow once**.
  "Allow once" works only a moment after the card appears (and a moment after Tab moved to
  it), so keys meant for something else cannot approve; Enter and Escape deny. Without an
  answer the request is denied after 60 seconds.
- **confirm and touch**: the card, then a touch of the vault's security key. Without a
  security key set up, such a request is denied.
- **blocked**: always denied for scripts.

The [rights engine](rights.md) decides every script request as `secrets.read` on that secret:
the system policy can close it (`deny`, or `only` and `never` on secret names), and an engine that
asks never opens a level further than set above.

Exit codes of `secret get`, and of `run` before the program starts: 0 ok, 1 denied (also
"blocked", no touch, too many requests at once), 2 no such secret, 3 the vault (or the password
manager of an entry) stayed locked or could not be read, or no answer in time, 4 no running Patina, 5 failed (the answer was not understood, the value
cannot be used), 64 wrong use; `run` gives 126 or 127 if the program cannot be started, like a
shell.

**The access log** `~/.local/state/patina/secrets-access.log` (mode 600, at most three files of
256 KiB) has one line per request: the time, the decision, the level, the names asked for, the
process id, its program and the program that started it. It never holds a value.

**How it works and what it does not protect against.** The commands talk to Patina over the
socket `$XDG_RUNTIME_DIR/patina/secrets.sock` (folder 700, socket 600; without a private
runtime folder scripts get nothing; with several Patinas running, the first one answers). Patina answers only processes of your own user, checked by
the kernel. The program, command line and folder on the card come from `/proc`: they help you
decide, but they are not proof, because any program of your user can name itself anything.
For the same reason every program of your user can ask; the approval is the protection, so keep
"confirm" for what matters. A value that `run` put into a program's environment can be read by
other processes of your user (`/proc/<pid>/environ`) as long as that program runs, and it is
inherited by the programs it starts. Names are not secret: while the vault is unlocked, a
program can learn whether a secret of a given name exists ("not found" needs no approval; a
name that exists brings up the card).

## The password filler

While the vault is unlocked, the [password filler](password-filler.md) offers its entries
first, before the keyring's, by the same rules: an entry fits when one of its "where used"
places names the host the prompt is for and, if the prompt names a user, that user (written in
the place as `user@host`, else the entry's user). The passphrase of an ssh key fits a place
that is exactly the key's path. A locked vault offers nothing. The level for scripts does not
apply here (also not "blocked"): inserting is your own click on Patina's own offer.

After the vault's entries come those of unlocked KeePass files and Bitwarden, labelled with
their source (`work: web01`): an entry fits when its URL names the host (`ssh://` or
`sftp://`; for a KeePass file also a bare host or `user@host`, which Bitwarden treats as a web
address; a web address does not) and its user the prompt's user.
Its value is read when you choose it. The keyring's entries are the filler's own already.

## Masking of values

While the vault is unlocked, its values count as secrets everywhere Patina masks or redacts:

- presentation mode masks every exact occurrence in the panes and in Patina's own views;
- the evidence log writes `[SECRET]` in place of a value before a line reaches the file;
- exports and copies of evidence and case files, and the AI assistant's requests (also with
  its redaction switched off), have them replaced by `[SECRET]`;
- copies that hold a value are not kept in the clipboard history, and those kept before the
  vault knew the value are forgotten when it opens or changes.

Values shorter than 4 characters and values of blanks only are not looked for: they would mask
ordinary text everywhere. The screen is searched line by line, so a value with a line break is
found only in copies, exports and AI requests. Upper and lower case do not matter (`Corp.Com`
is found as `corp.com`; letters beyond ASCII only where their lower case takes as many bytes). A
value cut by the evidence log at its line limit (8 KiB) is hidden in both pieces; so is the
end of a long line that looks like the start of a value. The matcher keeps its copy of the values in locked memory and is
dropped when the vault locks; from then on nothing is masked for the vault any more, as there
is nothing in memory to look for.

The values of the password managers (system keyring, KeePass files, Bitwarden) are looked for
as well, from the moment Patina reads one: for a script that asked for it, or for the password
filler (not before: Patina does not read what nobody asked for). They are kept in locked memory
like the vault's own and go when the vault locks, which also locks the managers. So a script
that prints such a value into a pane shows it masked in presentation mode, and the evidence log,
exports, copies, the clipboard history and the AI assistant treat it like a value of the vault.
A value read for the filler while the vault is locked is typed and not kept (nothing would
bound how long it stays). Plugins get every text of a request with every known value
replaced by `[SECRET]`: the screen, a selection, the command and its values, the data of a
rule's event, the channels a request carries and the answers of servers delivered to the
plugin.

## How it is protected

- The key comes from your password through Argon2id (RFC 9106). Three presets: *Standard*
  (256 MiB, 3 passes), *High* (1 GiB, 4 passes, the default) and *Maximum* (2 GiB, 6 passes); a
  file that asks for more than the limits is refused before any work: a damaged or hostile file
  cannot make Patina allocate gigabytes or compute for minutes. A security key's `hmac-secret`
  answer and a key file are mixed in (HKDF-SHA-512): neither the password nor the factor alone
  opens the vault.
- The vault key is random and wrapped once per lock. Entries are sealed with XChaCha20-Poly1305,
  AES-256-GCM-SIV or both one after the other, each with a key commitment; the header is
  authenticated too. A wrong password and a changed file give the same message. A counter in
  the system keyring catches a file that was put back to an older state or weakened.
- In memory, the key and the values sit in pages that are locked into RAM (never swapped, as
  far as the system's limit for locked memory allows), left out of core dumps and wiped after
  use. Values never appear in logs or error messages.
- The file has mode 600 in a folder with mode 700, is written atomically and never through a
  link. Automatic backups are made before risky changes.
- All details, with the limits, in [The vault format 2](vault-format.md).

## Switching it off

Secrets is a module (Settings → Modules, "Secrets"). Switching it off locks the vault at once: the key
and the values are wiped from memory, the password managers are locked, the socket for scripts is
closed (a request that still arrives is refused), open secret cards and what was typed on the page
are dropped, and an unlock that was on its way ends without opening anything. The vault file is not
touched; switching the module on again leaves the vault locked until you unlock it. The password
filler needs this module and goes off with it. See [Modules](modules.md).
