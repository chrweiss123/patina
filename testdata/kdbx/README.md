# KDBX test databases

Tiny KeePass databases for the tests of `src/modules/secrets/providers/kdbx/`, with invented data only
(hosts under example.com/.net/.org). Made for these tests: written by a small generator, then
saved again and checked with `keepassxc-cli` 2.7.10, so every file is KeePassXC's own output.

| File | Format | Key |
|------|--------|-----|
| `argon2id-chacha20.kdbx` | KDBX 4.0, Argon2id, ChaCha20, gzip | password `ops-day-pass` |
| `argon2d-aes.kdbx` | KDBX 4.0, Argon2d, AES-256, no compression | password `ops-day-pass` |
| `aes-kdf.kdbx` | KDBX 4.0, AES-KDF, AES-256, gzip | password `ops-day-pass` |
| `keyfile-only.kdbx` | KDBX 4.0, Argon2id, ChaCha20 | any of `ops-day-raw.key`, `ops-day-hex.key`, `ops-day-v1.key`, `ops-day-v2.keyx` (one key in four formats) |
| `password-and-keyfile.kdbx` | KDBX 4.0, Argon2d, AES-256 | password `ops-day-pass` and `ops-day-any.key` (hashed) |
| `kdbx31.kdbx` | KDBX 3.1 (`keepassxc-cli db-create`), empty | password `ops-day-pass` |

Entries: `Servers/web01` (root, a history entry with an older password), `Servers/db01
<primary>` (postgres, a non-ASCII password), `Mail` (edited by KeePassXC, so it has a
history entry too) and `Recycle Bin/deleted host`.
