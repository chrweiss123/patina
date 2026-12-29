# Secrets

Patina 2.4 works with secrets: passwords and tokens for scripts and logins. This page
describes where they can come from.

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
