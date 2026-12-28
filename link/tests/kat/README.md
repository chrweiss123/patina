# Known-answer test vectors

Small subsets of official test vectors, read by `../kat.rs`. Large expected outputs (keys,
signatures, ciphertexts) are stored as their SHA-256 where noted (`*_sha256`); inputs are always
stored in full.

| File | Source |
|---|---|
| `mlkem1024.json` | NIST ACVP-Server, `gen-val/json-files/ML-KEM-keyGen-FIPS203` and `ML-KEM-encapDecap-FIPS203` (`internalProjection.json`), parameter set ML-KEM-1024: keyGen (5 cases), encapsulation (3), decapsulation (valid and modified ciphertext), encapsulation key check (10) |
| `mldsa87.json` | NIST ACVP-Server, `ML-DSA-keyGen-FIPS204`, `ML-DSA-sigGen-FIPS204`, `ML-DSA-sigVer-FIPS204`, parameter set ML-DSA-87, external interface, pure: keyGen (5), sigGen deterministic and hedged (3 + 3), sigVer (one case per reason) |
| `slhdsa256s.json` | NIST ACVP-Server, `SLH-DSA-keyGen-FIPS205`, `SLH-DSA-sigGen-FIPS205`, `SLH-DSA-sigVer-FIPS205`, parameter set SLH-DSA-SHA2-256s, external interface, pure: keyGen (5), sigGen deterministic and hedged (1 + 1, the shortest messages), sigVer (valid, modified message, modified FORS signature, too short) |
| `frodokem1344shake.json` | The FrodoKEM team's reference implementation, github.com/microsoft/PQCrypto-LWEKE at commit `7a4e7219d06305e16aef734213001cd8fefbcc14` (the salted FrodoKEM of ISO/IEC 18033-2 Amd 2), `FrodoKEM/KAT/PQCkemKAT_43088_shake.rsp` (SHA-256 `05cdb3dad681f448da3b86eaa8404e6555593199b4311b6738fcfabf79f288dd`), FrodoKEM-1344-SHAKE: records 0 to 4 (seed, `pk`/`sk`/`ct` as SHA-256, `ss`), record 0 also with the whole secret key. `../kat.rs` derives the key generation and encapsulation randomness from each seed with the NIST AES-256 CTR-DRBG of the KAT generator |
| `hkdf_sha512_wycheproof.json` | C2SP Wycheproof, `testvectors_v1/hkdf_sha512_test.json` (the first 40 valid cases) |
| `rfc.json` | RFC 7748 sections 5.2 and 6.1 (X25519), RFC 8032 section 7.1 tests 1, 2, 3 and SHA(abc) (Ed25519), RFC 8439 sections 2.8.2 and A.5 (ChaCha20-Poly1305), FIPS 180-4 / FIPS 202 example digests (SHA-512, SHA3-256, SHAKE256) |

The CPace vectors (draft-irtf-cfrg-cpace-21, appendix B.3) are in the unit tests of
`src/cpace.rs`.
