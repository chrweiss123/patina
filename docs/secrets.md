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

What a script gets depends on the level: the stricter of `script_access` in the
[`[secrets]` section](configuration.md) (default **confirm**) and the secret's own level.

- **free**: answered at once while the vault is unlocked. While it is locked, Patina asks for
  the vault password first; nothing is ever free while locked.
- **confirm**: a card in Patina names the secrets and the program that asks (its path, process
  id, command line, folder and the program that started it), with **Deny** and **Allow once**.
  "Allow once" works only a moment after the card appears, so a key press meant for something
  else cannot approve; Enter and Escape deny. Without an answer the request is denied after
  60 seconds.
- **confirm and touch**: the card, then a touch of the vault's security key. Without a
  security key set up, such a request is denied.
- **blocked**: always denied for scripts.

Exit codes of `secret get`, and of `run` before the program starts: 0 ok, 1 denied (also
"blocked", no touch, too many requests at once), 2 no such secret, 3 the vault stayed locked
or no answer in time, 4 no running Patina, 5 failed (the answer was not understood, the value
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
inherited by the programs it starts.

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
