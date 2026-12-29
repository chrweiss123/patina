# Secrets

Patina Secrets keeps passwords, tokens and keys in an encrypted vault of its own, for you
and, when you allow it, for your scripts.

## The vault

The vault is one file in Patina's data folder (`~/.local/share/patina/secrets/vault`, see
[Files and formats](formats.md#secrets-vault)). It is encrypted as a whole: the names of your
secrets are as hidden as their values. Each secret has a name, a value, optionally a user name
and a note, an approval level and a list of places where it is used (a host, a runbook).

A name has 1 to 64 characters: letters A–Z and a–z, digits, `.`, `_` and `-`, starting with a
letter or a digit (`db-prod.password`, `GITHUB_TOKEN`). Two names that differ only in case are
not allowed.

The approval level says how scripts may read a secret: **free** while the vault is unlocked,
**confirm** each access in Patina, **confirm and touch** (also a touch of your security key), or
**blocked** for scripts. Where a general level and a secret's level differ, the stricter one
applies.

## Password and security key

The vault password needs at least 8 characters; a long passphrase is better. It cannot be
recovered: without it the vault stays closed.

Optionally a security key (a YubiKey or another FIDO2 key) becomes a second factor: then the
vault opens only with the password **and** a touch of that key. Patina uses the command line
tools of libfido2 for it; install them with `sudo apt install fido2-tools` (Patina never
installs anything). A key with a FIDO2 PIN asks for it once, when it is set up.

Keep a second way in: a vault tied to a security key does not open when the key is lost.

## Locking

The vault locks itself after 10 minutes without use (`lock_after_minutes` in the
[`[secrets]` section](configuration.md), 1 to 720) and at once when the screen locks. Time
asleep counts as unused time. Reading a secret from a script does not count as use, so a
script cannot keep the vault open. Locking wipes the key and every decrypted value from
memory.

## How it is protected

- The key (256 bits) comes from your password through Argon2id (RFC 9106) with 512 MiB of
  memory and 3 passes (about 0.6 seconds on a current laptop; never less than 256 MiB and 3
  passes), with a random salt. With a security key, its `hmac-secret` answer is mixed in
  (HKDF-SHA-512): neither the password nor the key alone opens the vault.
- The file is encrypted and authenticated with XChaCha20-Poly1305, with a new random nonce for
  every write; the header is authenticated too. A wrong password and a changed file give the
  same message.
- In memory, the key and the values sit in pages that are locked into RAM (never swapped, as
  far as the system's limit for locked memory allows), left out of core dumps and wiped after
  use. Values never appear in logs or error messages.
- The file has mode 600 in a folder with mode 700, is written atomically and never through a
  link.

## Password managers (read only)

Patina reads entries from password managers you already use. It never writes to them: no
entry is created, changed or deleted, and nothing is saved in another place. Lists show
names, users, URLs and groups, never values. A value is read only when it is needed, kept in
memory only for that moment and overwritten afterwards.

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
