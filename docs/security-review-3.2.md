# Security review of 3.2

What is new in 3.2 and security relevant, read against the code. One section per part.

## KeePass keys beside the vault

**What changed.** "Unlock with the vault" first kept the composite key of a KeePass file as a hidden
entry inside the vault. A Patina 3.1 does not know that kind of entry and reports the vault and every
later backup as damaged. The keys now live in `vault2.kdbx-keys` next to the vault
([format](vault-format.md#key-file-of-the-keepass-files)); the vault file and the backups hold no entry
of an unknown kind. The files of 3.2 with the feature on are opened by a real 3.1.0 build
(`scripts/compat-3.1.sh`), and a kept fixture plus a test that applies the 3.1 record rules guard this
in the normal test run.

**What is bound to what.**

| Bound | How |
|---|---|
| to the vault | the vault id is in the header, in the key derivation (HKDF salt and the blob context) and in the associated data; the key is derived from the vault key |
| to the format | the magic, the version and a label are in the associated data; the cipher is not a field (always XChaCha20-Poly1305), so there is nothing to downgrade |
| to the write | a fresh 256-bit salt (new sub-keys) and a fresh 192-bit nonce for every write, both from the kernel; a key never encrypts two messages |
| to its bytes | the blob has the vault's HMAC-SHA-512 key commitment (checked in constant time before any decryption) and the cipher's own tag |

**Key separation.** The blob's master key is `HKDF-SHA-512(salt = vault id, ikm = vault key, info =
"patina vault v2 kdbx key file\0")`. The info string is used nowhere else: the file seal, the records
and the locks derive with other info strings and other salts. Inside the blob the existing per-blob
derivation adds its own random salt. A test checks that a blob sealed under the raw vault key is refused.

**What an attacker can do.**

| Attacker | Can | Cannot |
|---|---|---|
| has the files (vault, key file, backups) | try the vault's password offline, as before (Argon2id, 1 GiB by default) | read the key file without the vault key; tell the number of keys (padding to 256 bytes) beyond "up to 16"; use a backup to get keys (a backup has none) |
| has the files and the keyring | read the rollback counter and, while quick unlock is on, the key of the quick-unlock blob | get the vault key from either; the key file needs the vault key |
| a program of the same user while the vault is unlocked | read the file (mode 600 is the user's own) and try to read Patina's memory | ptrace or dump Patina (`PR_SET_DUMPABLE 0`, no core dumps); this is the limit of every secret of the vault |
| can write the folder (same user or root) | delete the file or replace it: the KeePass file then stays locked and a message says so (availability only) | make Patina accept a file of another vault, a changed file, a file sealed under an old vault key (after a new key), or an older format version |

**Rollback and replay.**

- A file of **another vault** is refused (vault id and key).
- A file from before a **new vault key** (`rekey`) is refused; `rekey` seals the keys again.
- A **stale but valid** file of the same vault is accepted. Decision: a counter would need its own
  keyring entry or would have to follow the vault's counter (and then fail after every vault write and
  every restore). What an old copy can do is limited to keys the user stored for their own KeePass
  files: it can bring back a link the user switched off, so the file opens at the next unlock of the
  vault, which the user does anyway and which shows the same entries the user sees; an old key that
  no longer fits a changed KeePass file fails closed. The attacker needs write access to the user's
  data folder, where the vault file itself would be the better target (and is guarded by its counter).

**TOCTOU.** The file is opened with `O_NOFOLLOW | O_NONBLOCK` and judged on the open descriptor (a
regular file, at most 4096 bytes read); a link, a folder, a FIFO or a larger file is not used and not
replaced. Changes run under the vault's writer lock, write a temporary file (600) in the vault's 700
folder and rename it atomically; a first file is created with `RENAME_NOREPLACE`, so one that appears
meanwhile is never overwritten. A file that does not open is copied to `<file>.old` (first free
name, never replaced) before it is replaced.

**Downgrade.** An unknown version, a wrong magic, a changed label or any other byte is refused. There is
no unencrypted or weaker mode to fall back to. 3.1 does not read the file at all.

**Memory.** The keys are `Zeroizing` buffers (not `mlock`ed: they live for one step and are handed to the KeePass provider, which keeps its copy in a wiped buffer too; the vault key they are derived from is in locked pages); the derived sub-key is wiped when the step ends. Nothing is
cached: the file is read again at each unlock and when a linked file is due, and only the ids (no keys)
stay in the application until the vault locks. The composite key of an open KeePass file is in the
provider's memory as before and is wiped when the file locks.

**Development builds.** Keys such a build kept as `_kdbx.<hash>` entries move to the file when the
vault opens (nothing is overwritten) and leave the vault with its next normal write, which also keeps
the counter and the backup rules. Until that write the vault file still has the entry, and a 3.1 would
still call it damaged; backups made meanwhile do not have it.

**Tests.** Format and parser (every byte, every cut, ordering, padding, limits), vault and key
binding, another vault's file, rekey, restore over another vault's file, migration, the 3.1 rules on a
fresh vault and backup and on the kept fixture, the application (locked vault forgets which files
were linked, a file that does not match leaves the KeePass file locked and the vault working), and
the fuzz target `vault_keys` (seeds in `fuzz/corpus/vault_keys`).

**Findings.** None open. The decision on stale files is above.
