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

## The Secrets page

Settings → Security & privacy → Secrets (or "Show secret…" in the command palette while no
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
- **Show** reveals a value for 5 seconds; **Copy** puts it on the clipboard once. Neither
  works on what presentation mode would show: while it is on, values stay hidden. Copies of
  vault values never go into the clipboard history.
- "Where used" takes places separated by commas. A place written as a host (`db01`,
  `admin@db01.example.com`, `ssh://admin@db01:22`) is what the password filler matches.

What you type into the page's password and value fields is wiped from Patina's memory once it
was used or the dialog closes; a wrong password leaves the field empty. The toolkit keeps short
copies of its own while you type, which Patina cannot reach.

## The secret card

"Show secret…" in the command palette lists the names of the unlocked vault; choosing one
opens a small card with its name, user, where it is used and its level for scripts, the value
as dots, **Show** (5 seconds) and **Copy**. Escape or a click beside it closes the card; it
also closes when the vault locks.

## The password filler

While the vault is unlocked, the [password filler](password-filler.md) offers its entries
first, before the keyring's, by the same rules: an entry fits when one of its "where used"
places names the host the prompt is for and, if the prompt names a user, that user (written in
the place as `user@host`, else the entry's user). The passphrase of an ssh key fits a place
that is exactly the key's path. A locked vault offers nothing. The level for scripts does not
apply here: inserting is your own click.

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
found only in copies, exports and AI requests. A value split by the evidence log at its line
limit (8 KiB) is not found. The matcher keeps its copy of the values in locked memory and is
dropped when the vault locks; from then on nothing is masked for the vault any more, as there
is nothing in memory to look for.
