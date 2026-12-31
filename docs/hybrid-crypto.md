# Hybrid cryptography

Two building blocks of the crate `patina-link` (`link/src/kem.rs`, `link/src/sign.rs`) are
public API for everything that must stay confidential or authentic against a future quantum
computer: remote access today, sharing next. They do no I/O and open no network connection.
The reasoning behind the construction is in [Protocol of remote access](protocol.md); this page
is the short version for users of the API.

## Hybrid KEM (key agreement)

ML-KEM-1024 (FIPS 203) + FrodoKEM-1344-SHAKE + X25519, **all three in every exchange**. The
result is a 256-bit key that stays secret as long as *any one* of the three holds (a lattice
break of one family, or a quantum computer that breaks only X25519).

| | Size in bytes |
|---|---|
| Public key (`KemPublicKey`) | 23 120 |
| Ciphertext (`KemCiphertext`) | 23 296 |
| Secret key (`KemSecretKey`, kept as a seed) | 32 |
| Shared secret (`SharedSecret`) | 32 |

```rust,ignore
use patina_link::kem::{KemCiphertext, KemPublicKey, KemSecretKey};

let secret = KemSecretKey::generate()?;                // wipes itself when dropped
let public = KemPublicKey::from_bytes(secret.public_key().as_bytes())?; // exact length + ML-KEM check
let (ct, key) = public.encapsulate()?;                 // sender: send `ct.as_bytes()`
let key2 = secret.decapsulate(&KemCiphertext::from_bytes(ct.as_bytes())?)?; // receiver
assert_eq!(*key, *key2);
```

The combiner is `SHA3-256(ss_M ‖ ss_F ‖ ss_X ‖ ct_M ‖ ct_F ‖ ct_X ‖ ek_M ‖ ek_F ‖ ek_X ‖ label)`:
every shared secret, ciphertext and public key goes into the hash, so a changed ciphertext gives
an unrelated key and the key is bound to the recipient. A wrong ciphertext is not an error
(ML-KEM and FrodoKEM reject implicitly); the only explicit error is an all-zero X25519 result,
which depends on public data alone, so nothing leaks about which component "failed".

## Hybrid signature

Ed25519 + ML-DSA-87 (FIPS 204). A signature is valid only if **both** halves verify. Both sign
`Prefix ‖ Label ‖ len(ctx) ‖ ctx ‖ SHA-512(message)`, the composite construction of
draft-ietf-lamps-pq-composite-sigs, so a signature made for one purpose (`ctx`, at most 255
bytes) is not valid for another, and the two halves cannot be taken apart or recombined.

| | Size in bytes |
|---|---|
| Verifying key (`VerifyingKey`) | 2 624 |
| Signature (`Signature`) | 4 691 |
| Signing key (`SigningKey`, kept as a seed) | 64 |

```rust,ignore
use patina_link::sign::{Signature, SigningKey};

let key = SigningKey::generate()?;
let sig = key.sign(b"patina-share-invite", b"message")?;
key.verifying_key().verify(b"patina-share-invite", b"message", &sig)?;
```

The plugin signatures (`src/plugin/sign.rs`) use this same code.

## Implementations and tests

| Part | Implementation |
|---|---|
| ML-KEM-1024, ML-DSA-87, X25519, Ed25519, SHA-2, SHA-3 | libcrux (Cryspen; formally verified code) |
| FrodoKEM-1344-SHAKE | RustCrypto `frodo-kem` (no verified implementation exists) |

Known-answer tests (`link/tests/kat.rs`, vectors in `link/tests/kat/`, sources in its
`README.md`) check every building block against official vectors: NIST ACVP for ML-KEM-1024
and ML-DSA-87, the FrodoKEM team's KAT files, RFC 7748 (X25519) and RFC 8032 (Ed25519). Two
more tests recompute the hybrid KEM and the hybrid signature from their components, written
independently of the module, and pin a regression value. Unit tests cover round trips, tampered
or truncated encodings, wrong keys and the two halves of a signature; the fuzz target
`hybrid_crypto` changes genuine keys, ciphertexts and signatures byte by byte.

Secret keys are `Zeroizing` and never printed; the formats carry no version byte of their own
because the suite id of the protocol (`0x0001`) selects them, so a new suite is a new id and
never a silent change of these encodings.
