# The vault format 2

The encrypted secrets vault of Patina 3.1: the file, the keys, the guarantees and the API for the
code that uses it. The code is `src/modules/secrets/vault2/`; this page is what a reviewer needs to
check it against. (The vault of 3.0, format 1, is described in [Files and formats](formats.md); it is
read only once, to import it, and never changed.)

## In ten lines

1. One file, no names in the clear: a 27-byte preamble, a 21-byte state, the locks, one sealed record
   per entry, and a 64-byte HMAC-SHA-512 seal over everything before it.
2. A random 256-bit **vault key** (VK, from the kernel) is the root. Nothing is derived from the password
   but the key of a lock.
3. Each **lock** holds its own copy of the VK, sealed: a password lock (Argon2id, plus the secret of
   a second factor if the lock has one), a recovery lock (a 256-bit code). One lock per security key.
4. Every entry has its own sub-keys: HKDF-SHA-512 over the VK with a fresh 256-bit salt and the info
   `vault id || entry id || purpose`. A key encrypts one message only.
5. Ciphers: XChaCha20-Poly1305 (default), AES-256-GCM-SIV, or the cascade of both with independent keys.
6. **Key commitment, always:** an HMAC-SHA-512 over aad, salt, nonce, length and ciphertext with its own
   sub-key, checked in constant time before anything is decrypted.
7. The preamble is the associated data of every wrap and every record; the seal covers the state, the
   lock table and all records (no record can be swapped, dropped, added or cut off).
8. Argon2id presets Standard 256 MiB x 3, **High 1 GiB x 4 (default)**, Maximum 2 GiB x 6, Custom; floor
   64 MiB x 3 on every read and write, ceiling 4 GiB x 16 x 8 lanes; the parameters are checked before any
   key work and against the memory of the machine.
9. A monotonic **counter** in the file (authenticated) and in the OS keyring: an older file is refused. The
   **mark** (the strongest KDF the vault has had) cannot be lowered without saying so.
10. Keys live in locked, wiped memory (`mlock`, `MADV_DONTDUMP`, zeroize), the process has no core dumps,
    nothing secret is printed or logged.

## The file

All numbers are big-endian. `[n]` is n bytes.

```text
preamble  "PTNVAULT" | u16 2 | [16] vault id | u8 cipher (1 XChaCha20-Poly1305, 2 AES-256-GCM-SIV, 3 cascade)
state     u64 counter | u32 mark memory KiB | u32 mark passes | u32 entry count | u8 lock count
locks     per lock:   u16 header length | header | u16 blob length | blob (the sealed VK)
records   per entry:  u32 length | [16] entry id | sealed entry
seal      [64] HMAC-SHA-512(seal key, every byte before it)
```

Nothing may follow the seal. At most 16 locks, 4096 entries, 16 MiB. The vault id stays for the life of
the vault (also across a new vault key); entry ids are random and stay with the entry.

**Lock header** (these bytes are authenticated by the blob's seal): `u8 kind` (1 password, 2 recovery) |
`[16] lock id` | `i64 created` | `u8 label length` | label (UTF-8, at most 64 bytes, shown to the user, not
secret) and, for a password lock: `u8 1` (Argon2id 1.3) | `u32 memory KiB` | `u32 passes` | `u8 lanes` |
`[32] salt` | `u8 factor` (0 none, 1 FIDO2 hmac-secret, 2 key file) and, if not 0, `u16 length` (1 to 1100)
and the factor's descriptor (opaque to this format: the credential id and salt of the key).

**Sealed blob** (every wrapped key and every entry):

```text
[32] salt | nonce(s) | u32 ciphertext length | ciphertext (with tag(s)) | [64] commitment
nonces: 24 bytes (XChaCha20-Poly1305), 12 (AES-256-GCM-SIV), 36 (cascade: 24 inner, then 12 outer)
```

**Entry plaintext** (before sealing): the fields of the 3.0 entry for one entry (name, value, user name,
note, approval, times, "used in"), zero-padded to a multiple of 256 bytes. Decoding checks every limit and
accepts one encoding only.

## Keys

```text
VK            32 random bytes (kernel), never stored in the clear
sub-keys      HKDF-SHA-512(salt = blob salt, ikm = master key, info = "patina vault v2\0" || vault id || blob id || purpose)
              purpose: "enc" | "enc-inner" | "enc-outer" | "commit"
password key  HKDF-SHA-512(salt = lock id, ikm = Argon2id(password, salt, params) [|| factor secret],
              info = "patina vault v2 lock key\0" || ("password" | "password+factor") || 0x00 || vault id || lock id)
recovery key  the same with ikm = the 32 bytes of the recovery code and the purpose "recovery"
seal key      HKDF-SHA-512(salt = vault id, ikm = VK, info = "patina vault v2 file seal\0")
aad           wrap:   preamble || lock header || "lock"        (blob id = lock id)
              record: preamble || entry id || "entry"          (blob id = entry id)
commitment    HMAC-SHA-512(commit sub-key, label || u64 aad length || aad || salt || nonce(s) || u32 length || ciphertext)
```

**Nonce bound.** Each sealed blob gets a fresh random 256-bit salt, so its sub-keys are unique; a (key,
nonce) pair is therefore used for one message only, and the random 192-bit (or 96-bit) nonce is a second,
independent guard. Two blobs share a key only if their salts collide: below 2^-177 for 2^40 blobs. Even a
repeated nonce would cost AES-GCM-SIV nothing but equality of identical messages.

**Why the commitment.** Poly1305 and POLYVAL do not commit to the key: a ciphertext can be built that
opens under two keys. The commitment tag is checked first and in constant time, so a blob opens under one
key only and a changed byte never reaches a cipher. Every failure is the same error to the caller ("wrong
password, recovery code or security key, or the file was changed").

## Locks and factors

* **Password lock:** Argon2id (RFC 9106, v1.3) of the password with the lock's salt and parameters, then
  HKDF as above. With a **second factor** the 32-byte secret of the factor (FIDO2 `hmac-secret` output) is
  mixed in by the HKDF, so password and factor are both needed; each security key has a lock of its own,
  sealed the same way (all password locks of a vault share salt and parameters, which the parser enforces: one Argon2id
  run opens or changes all of them, and a file cannot make Patina run it once per lock).
* **Recovery lock:** 256 random bits, shown once as 14 groups of four base32 characters (52 for the key,
  4 for a checksum). HKDF only; the code is not a password.
* **Change preset = re-seal the password locks** (the VK and the entries stay). A lock whose
  factor is not at hand cannot be re-sealed: the call fails and names it, or (explicitly) drops it.
* **New key (`rekey`)** = new VK, every entry sealed again, every lock sealed again (the recovery code
  is new; `ChangeOptions::recovery` makes one also for a vault without): for a cipher change or a suspected
  leak, and in the same step as every change of who can open the vault (a new password, the first factor,
  a removed lock, a new recovery code: `session/ops.rs`), so the VK in a copy from before does not open the
  vault of today. The file is replaced atomically, read back and compared
  entry by entry; the old file stays as `<vault>.prev` until then. Copies of this vault that older, unfinished
  rekeys left are removed when they are older than the vault (lower counter); a copy with the bytes of the vault is
  used as this rekey's copy, so crashed rekeys in a row do not pile up.

## Protections

| Attack | Protection |
|---|---|
| Change a byte, drop/swap/add a record or a lock, truncate | seal (HMAC-SHA-512 under a VK-derived key) and per-blob commitments |
| Weaker parameters in a lock | floors on read and write; the mark (authenticated) and the keyring's copy; a lock below the mark is refused unless the user lowers it on purpose |
| Old file put back | counter in the file (authenticated) and in the keyring; older = `Rollback` error, accepted only on purpose |
| Hostile parameters (memory bomb) | ceiling checked before the first key work; the memory is checked against `MemAvailable`; allocation failure is an error, never an abort |
| Wrong key opens a ciphertext (partitioning oracle) | key commitment, checked before decryption |
| Memory disclosure | keys in `mlock`ed, `MADV_DONTDUMP` pages, wiped on drop; process undumpable (`PR_SET_DUMPABLE 0`, soft `RLIMIT_CORE` 0) |
| Two Patinas writing | `<vault>.lock` and a digest check (`ChangedElsewhere`) |

The first file a keyring sees of a vault is trusted (it learns the counter then). The counter protects
against an attacker who can write the file but not the keyring. Without a keyring
(`KeyringState::Missing`) only the file's own counter and mark exist and an old copy cannot be told; the
UI shows that warning. A restore from a backup writes a counter above everything seen, it never lowers
the keyring.

**Limits.** Argon2's working memory is wiped but too large to lock; the lanes are computed one after
another by the library (they change the result, not the speed); the sub-keys of one entry are wiped but
live on the stack for microseconds; the recovery code opens the vault without password and factor (its
purpose).

## API (for the settings page, the command line and the device code)

All blocking calls (Argon2id, a security key) belong off the UI thread.

```rust
let env = Env::system();                                  // limits + keyring (tests: Env::new(policy, counters))
let (mut vault, code) = Vault::create(env, &path, &password, Cipher::XChaCha20Poly1305,
                                      Preset::DEFAULT.params(lanes_here()), None, "")?;   // `code`: show once
let vault = Vault::open(env, &path, Credential::Password { password: &pw, factors: &source },
                        OpenOptions::default())?;          // or Credential::Recovery(&code)
vault.put(name, NewEntry { .. })?;  vault.get(&name);  vault.entries();  vault.remove(&name)?;  // written at once
vault.change_password(Some(&current), &new, Preset::High.params(lanes_here()), &source, ChangeOptions::default())?;
vault.add_factor_lock(NewFactor { reference, secret }, "YubiKey, blue")?;   // needs the password session
vault.remove_lock(&id)?;  vault.verify_recovery(&code);      // a new recovery code: rekey, ChangeOptions { recovery: true, .. }
vault.rekey(Some(&current), &password, Some(Cipher::Cascade), &source, ChangeOptions::default(), &mut |p| {})?;
vault.backup(&dir, &BackupLocks::All)?;   Vault::restore(env, &file, &target, credential, RestoreOptions::default())?;
vault.status();                            // cipher, locks, counter, mark, keyring, entries, memory lock, hardening
calibrate(params, &Policy::CURRENT)?;      // how long Argon2id takes here (Duration)
inspect_legacy(&old)?;  migrate_legacy(env, &old, &new, &pw, &fido, cipher, params, &mut |p| {})?;   // 3.0 vault
```

**Second factors** (`session/factors.rs`, the application side). `FactorSource::secret(&FactorRef) ->
Result<FactorSecret, FactorError>` is given the descriptor stored in a lock and returns the 32-byte
secret. Two kinds exist:

* `Fido2HmacSecret`: descriptor `version(1) | u16 id length | credential id | [65] public key | [32] salt`
  (credential id 1 to 900 bytes, an uncompressed P-256 point, strict: one encoding, nothing after it).
  The secret is the key's `hmac-secret` answer for the salt, which needs a touch. The device work is the
  libfido2 command line client of the 3.0 vault (`vault/fido.rs`), whose assertions are verified (relying
  party, user presence flag, ES256 signature). No second CTAP2 stack was added: one client, already
  fuzzed. `session::factors::enroll_security_key` makes the credential (two touches) and the descriptor.
* `KeyFile`: descriptor `version(1) | [32] salt`; secret = HKDF-SHA-512(salt, SHA-512(file contents),
  info `"patina vault v2 key file\0"`). **No hash or id of the file is stored**: it would let anyone with
  the vault file test guesses of the key file without the password. The path is never stored. A file
  must be a regular, non-empty file of at most 256 MiB.

A `FactorSource` is asked only for locks that have a factor, after the locks without one failed.
`session::factors::needs_spare_key` is true when exactly one security key lock exists. Adding the first
factor removes the plain password locks (`add_plain_lock` is the way back: it adds one before the
factor locks go).

**Quick unlock** (`session/quick/`) opens the vault with `Credential::VaultKey(&key)`, a credential
only the application's quick unlock makes: the vault key unsealed from a blob that is stored at the
idle lock (see [Secrets](secrets.md#quick-unlock)). The blob is XChaCha20-Poly1305 with a key
commitment; its additional data is a prefix, the vault id, the expiry and the boot id; its fresh key
lives in the keyring or in the TPM (PCR 7 policy). `Vault::factors()` lists the factor references of
the password locks (the "confirm and touch" level needs the credentials of every key).

**Errors** are `Error`; its `Display` is translated, the variants are for the UI (`Rollback`,
`Downgrade`, `Memory`, `FactorsUnavailable`, `PasswordNeeded`...). No message contains a secret.

## Key file of the KeePass files

"Unlock with the vault" (see [Secrets](secrets.md#unlock-with-the-vault)) keeps the composite keys of KeePass
files in `<vault>.kdbx-keys`, **not in the vault**: a record of an unknown kind would make a Patina 3.1
report the vault and every backup as damaged. Code: `vault2/keyfile.rs`.

```text
header   "PTNKKEYS" | u16 1 | [16] vault id
sealed   one sealed blob, XChaCha20-Poly1305 (see above), of
plain    u16 count | per key: u8 id length | id ("kdbx:" + 1 to 32 lowercase hex) | [32] key
         ascending by id, zero padding to a multiple of 256 bytes
key      HKDF-SHA-512(salt = vault id, ikm = VK, info = "patina vault v2 kdbx key file\0") is the master key
         of the blob; blob id "kdbx key file"; aad = header || "kdbx keys"
```

At most 16 keys and 4096 bytes; the parser takes one encoding only. The file opens for the vault id in its header and
the vault key that made it, and for nothing else. It is written atomically (600, in the 700 folder, under the writer
lock of the vault), read only while the vault is unlocked, and sealed anew under the new key by `rekey`. Before it writes
the vault, `rekey` seals the keys for the new key into `<file>.next` as well; when the file does not open (a crash between
the vault write and the new seal of the file), the keys are read from that copy, and the next change of the keys puts them
into the file. A file that does not open leaves the vault as it is; the next write keeps it as `<file>.old` and replaces
it, unless the vault on the disk is no longer the one this Patina opened (another Patina gave it a new key): then nothing
is written.

## Import of the 3.0 vault

`inspect_legacy` says whether a file is a 3.0 vault (size, old parameters, whether it needs a security
key). `migrate_legacy` keeps a copy `<file>.vor-3.1` (600, never overwritten), reads the old vault without
writing to it, creates the new vault at another path with the same entries and times, reads the new file
back from the disk and compares every entry. Only then does it return; on any failure the new file is
removed and the old vault is untouched. The old file is never deleted.

## Tests

`vault2/kat.rs` holds the known-answer tests (RFC 4231 HMAC-SHA-512, Wycheproof HKDF-SHA-512, the XChaCha20-
Poly1305 vector of draft-irtf-cfrg-xchacha, RFC 8452 AES-256-GCM-SIV, RFC 9106 and the reference
implementation's Argon2id); `vault2/tests.rs` the properties (round trip, tampering with every byte,
truncation, swaps, downgrade, rollback, cascade independence, re-wrap, rekey). The fuzz target `vault2`
feeds the parser and the opening of records with arbitrary bytes.
