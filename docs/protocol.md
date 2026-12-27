# Protocol of remote access and live sharing

This page specifies `patina-link`, the end-to-end protocol between two Patina devices (remote
access, live sharing) and between a device and a relay. The code is the crate `link/` in the
repository; the relay is `relay/`. Everything here is
written for review: every construction is a published one, every primitive an established one,
and each choice is named with its source.

**Principle**: always the highest level that is technically possible. Every connection is
post-quantum (hybrid with a classical algorithm, so it is never weaker than the classical one
alone), end to end, mutually authenticated, forward secret, and a relay learns nothing but
sizes and timing.

## Threat model

| Attacker | Can | Protocol answer |
|---|---|---|
| **Relay operator** (or someone who took over a relay) | read, drop, delay, reorder, replay and inject every byte it forwards; log addresses, sizes, times | Everything between devices is end-to-end encrypted and authenticated; the relay sees only random per-relay addresses and random session indexes, never an identity, a key or a plaintext. It cannot connect devices it does not hold keys for. It can deny service (then the device fails over to another relay). |
| **Network attacker** (between device and relay, or on the direct path) | the same as the relay operator, plus everything on the outer link | Outer TLS 1.3 with a hybrid post-quantum group; the end-to-end layer does not rely on it. |
| **Quantum attacker, "harvest now, decrypt later"** | records traffic today, breaks X25519, Ed25519 and ristretto255 later | Key exchange is X25519 + ML-KEM-1024; device keys are Ed25519 + ML-DSA-87; root keys SLH-DSA (hash-based only); symmetric keys are 256-bit; the pair secret from pairing is mixed into every handshake. Recorded sessions stay confidential as long as ML-KEM-1024 *or* (before the quantum computer) X25519 holds. |
| **Malicious peer** (a paired device that turns hostile, or a guest) | send any message it can produce with valid keys | The target alone decides what a peer may do (rights per device, clamped to its trust level); every message is parsed with limits and never trusted for more than its grant; revocation takes effect immediately. |
| **Stolen device** | holds the device's keys | Secrets live in the system keyring (Secret Service), never in files; the owner blocks the device on all others (its fingerprint stops being accepted at once, running sessions end). Forward secrecy keeps sessions recorded before the theft closed. |
| **Unpaired device / scanner** | send handshakes and pairing attempts | Gets no answer at all (no error, no timing difference on purpose beyond decryption), never causes a dialog; repeated attempts are slowed down. |

Out of scope: a compromised operating system of an endpoint, traffic analysis by size and
timing (frames are not padded to fixed sizes; terminal traffic is bursty anyway), denial of
service by a relay or the network.

## Roles and identities

Each device has three keys, in a chain:

```text
root key            SLH-DSA-SHA2-256s (FIPS 205)        long-lived, its hash is the fingerprint
  └─ device key     Ed25519 (RFC 8032) + ML-DSA-87      signed by the root key (DeviceCertificate)
       └─ KEM key   X25519 + ML-KEM-1024 (hybrid KEM)   signed by the device key (KemCertificate)
```

- **Fingerprint** = SHA3-256(`"patina-link fingerprint v1"` ‖ root public key), shown as 16
  groups of 4 hex digits (lists show the first 8). It stays the same across rotations.
- **Rotation**: a device can replace its device key (one root signature) or its KEM key (one
  device-key signature) at any time; certificates carry an epoch. Peers pin only the root key
  and accept a new chain when it verifies up to that root and its epochs are newer; an older
  chain is refused (no rollback to a replaced key). After a KEM key rotation the previous KEM
  key keeps answering handshakes for a grace period.
- **SLH-DSA-SHA2-256s** signs only certificates: signing takes about a second, so it never runs
  per connection. Verification is fast.
- **Hybrid signatures**: a signature is valid only when both halves verify. The halves are bound
  as in the composite signatures of draft-ietf-lamps-pq-composite-sigs: both sign
  `M' = "CompositeAlgorithmSignatures2025" ‖ "PATINA-MLDSA87-Ed25519-SHA512" ‖ len(ctx) ‖ ctx ‖ SHA-512(M)`
  (ML-DSA additionally with the label as its context string). The draft registers ML-DSA-87
  only with Ed448/P-384/P-521; Ed25519 keeps the classical half on formally verified code.
  ML-DSA signs hedged (FIPS 204, section 3.4).
- **Secrets** are stored as seeds (root 96 bytes, device key 64, KEM key 32) in the keyring;
  expanded keys exist only during an operation and are wiped (`zeroize`).

## Algorithms (suite `HybridPq1`, id 0x0001)

| Purpose | Algorithm | Implementation |
|---|---|---|
| Key exchange | X25519 + ML-KEM-1024, combined with the **UG framework** of draft-irtf-cfrg-hybrid-kems-12 (section 5.3) | libcrux-ml-kem, libcrux-curve25519 (formally verified, HACL*/hax) |
| Device signatures | Ed25519 + ML-DSA-87 (composite, both must verify) | libcrux-ed25519, libcrux-ml-dsa (verified) |
| Root signatures | SLH-DSA-SHA2-256s | RustCrypto `slh-dsa` (no verified implementation exists yet) |
| AEAD | ChaCha20-Poly1305 (RFC 8439), 256-bit keys | libcrux-chacha20poly1305 (verified) |
| Hash / KDF | SHA-512, HKDF-SHA-512 (RFC 5869), SHA3-256, SHAKE256 | libcrux-sha2, libcrux-hkdf, libcrux-sha3 (verified) |
| Pairing PAKE | CPace, suite CPACE-RISTR255-SHA512 (draft-irtf-cfrg-cpace-21) | own implementation of the draft over curve25519-dalek's ristretto255, checked against the draft's test vectors |

**Hybrid KEM instance** (the draft leaves these to the instance): `Nseed` = 32, the
decapsulation key is the seed; `PRG` = SHAKE256 with 96 bytes of output split into the ML-KEM
seed (64) and the X25519 scalar (32); `KDF` = SHA3-256; `Label` =
`"PatinaLink-MLKEM1024-X25519-UG"`;
`ss = SHA3-256(ss_PQ ‖ ss_T ‖ ct_PQ ‖ ct_T ‖ ek_PQ ‖ ek_T ‖ Label)`. Both shared secrets, both
ciphertexts and both public keys go into the KDF, so the result is IND-CCA secure if either
component is, without assuming ML-KEM's C2PRI property. ML-KEM keys get the FIPS 203 input
check; an all-zero X25519 result is refused.

Every algorithm is tested with official known-answer tests: NIST ACVP vectors for ML-KEM-1024,
ML-DSA-87 and SLH-DSA-SHA2-256s; RFC 7748 (X25519), RFC 8032 (Ed25519), RFC 8439
(ChaCha20-Poly1305), RFC 5869 / Wycheproof (HKDF-SHA-512), NIST/FIPS examples for SHA-512,
SHA3-256 and SHAKE256, and the CPace draft's vectors (`link/tests/kat/`).

## Versions and downgrade

Every frame starts with the protocol version (1). The first handshake message lists the suites
the initiator offers; the responder picks the first offered suite it accepts and names it in
message 2. Version and the whole offer go into the transcript hash (the prologue), the choice
right after; every encryption of the handshake uses the transcript hash as associated data, so
a change by anybody in between breaks the next decryption. A suite below the required level is
never accepted even if both sides offered it – today the only accepted suite is `HybridPq1`.
An offer without an acceptable suite is refused, never answered with a weaker one.

## Addressing and the relay

- A device has a **128-bit address at each relay** (different at every relay, changeable at any
  time); peers learn each other's addresses through the encrypted session. Relays therefore
  cannot link a device across relays, and nothing on the wire names a device.
- Every address belongs to an **address key**: 256 random bits per relay, kept in the device's
  keyring, the seed (through `HKDF-SHA-512`, label `patina-relay address key v1`) of a hybrid
  Ed25519 + ML-DSA-87 signing key. The address is the first 16 bytes of
  `SHA3-256("patina-relay address v1" ‖ public key)`. *Register* carries the address, the public
  key and a signature (context `patina-relay register v1`) over the connection's transcript
  (below) followed by the address. The relay checks that the address is the hash of the public
  key and verifies the signature; otherwise it answers *access denied* after the brake's wait,
  counts a failed attempt for the client address and closes the connection. Nobody can claim an
  address without its key, and a registration cannot be replayed on another connection. An
  address held by another live connection stays *address in use*, even with the right key; it is
  free again when that connection ends. The pairing rendezvous is an address like any other: a
  typed code derives its key from the 20-bit rendezvous id, a QR code carries the address of a
  random key that only the showing device holds.
- The relay has an **identity key** (hybrid Ed25519 + ML-DSA-87, as device keys) that devices
  pin when they register the relay (its fingerprint comes with the invitation). The device
  opens with a fresh nonce; the relay answers with a fresh challenge and signs (context
  `patina-relay hello v1`) the transcript `version ‖ nonce ‖ challenge ‖ len(binding) ‖ binding`.
  The channel binding is the TLS exporter of RFC 9266 (label `EXPORTER-patina-relay-hello`, 64
  bytes) when the relay terminates TLS itself, and empty behind a reverse proxy (the device knows
  which and requires it). So the device knows it talks to the pinned relay before it proves
  anything; a man in the middle cannot pass the signature on, a replayed hello fails on the nonce.
- Relay access needs an **access key** per relay, from `patina-relay invite` or the relay's
  configuration, separate from the device identity: 256 random bits, the seed (through
  `HKDF-SHA-512`, label `patina-relay access key v1`) of a hybrid Ed25519 + ML-DSA-87 signing
  key. The device signs the same transcript (context `patina-relay access v1`; for a redeemed
  invitation the code is appended). The relay stores only the **verifier**
  `SHA3-256("patina-relay access verifier v1" ‖ public key)`: the secret never leaves the
  device, a fake relay learns nothing usable, and a leaked relay configuration or state folder
  grants nobody access. When a device redeems an invitation it makes the key itself; the relay
  stores the verifier under the invitation's name. The relay logs only that name (or the first 8
  bytes of the verifier), time and volume.
- Outer layer: TLS 1.3 with the strongest hybrid post-quantum group rustls offers
  (SECP384R1MLKEM1024 preferred, X25519MLKEM768), only 256-bit cipher suites, or a WebSocket over
  such TLS behind a reverse proxy. See [relay](relay.md).

Relay frames (device ↔ relay; on a byte stream each preceded by a `u32` length, in WebSocket
mode one binary message each):

| Tag | Frame | Direction | Fields |
|---|---|---|---|
| 11 | ClientHello | device → relay | version u8, nonce [32] |
| 1 | Hello | relay → device | version u8, challenge [32], bound u8, identity [2624], signature [4691] |
| 2 | Auth | device → relay | public key [2624], signature [4691] |
| 12 | Redeem | device → relay | code (u32 length, ≤ 64 bytes), public key [2624], signature [4691] |
| 3 | AuthOk | relay → device | – |
| 4 | Register | device → relay | address [16], public key [2624], signature [4691] |
| 5 | Unregister | device → relay | address [16] |
| 13 | Registered | relay → device | address [16] |
| 6 | Send | device → relay | from [16], to [16], payload (u32 length, ≤ 128 KiB) |
| 7 | Deliver | relay → device | from [16], to [16], payload |
| 14 | Unreachable | relay → device | address [16] (nobody holds it; the frame was dropped) |
| 8 / 9 | Ping / Pong | both | u64 |
| 10 | Error | relay → device | code u8 (access denied, throttled, limit, not registered, address in use, malformed, version) |

## End-to-end frames

```text
version u8 | kind u8 | receiver u32 | body          (at most 128 KiB in all)
```

Kinds: 1–3 handshake messages, 4 transport, 5–7 pairing messages. `receiver` is the random
session index the receiving side chose (0 in the first message of a handshake or a pairing). It
routes frames to the right state machine; it is random per session and says nothing about the
devices. All integers are big-endian; variable fields carry a `u32` length that is checked
against a limit before anything is allocated; parsers refuse trailing bytes.

## Handshake

The handshake is **pqIKpsk2 with key confirmation**: the IK pattern of PQNoise (Angel,
Dowling, Hülsing, Schwabe, Weber, "Post Quantum Noise", ACM CCS 2022), instantiated with the
hybrid KEM, the Noise `psk2` modifier with the pair secret from pairing, and a third message.
The symmetric state is Noise's (`ck`, `h`, `k`, revision 34, section 5.2) with SHA-512 and
HKDF-SHA-512.

```text
protocol name  "PatinaLink1_pqIKpsk2confirm_X25519MLKEM1024UG_ChaChaPoly_SHA512"
pre-message    <- s                          (I knows R's KEM key from pairing / last handshake)
message 1      -> e, skem, s, payload        (payload: timestamp)
message 2      <- ekem, skem, psk, payload   (payload: R's identity)
message 3      -> payload                    (key confirmation)
```

Initialisation: `h = SHA-512(protocol name)`, `ck = h`; MixHash(version ‖ offered suites);
MixHash(R's static KEM public key).

**Message 1** (I → R), body:
`n u8 | suites u16×n | index_I u32 | e_pub [1600] | ct1 [1600] | enc(identity_I) | enc(timestamp)`

1. MixHash(index_I), MixHash(e_pub).
2. `(ct1, ss1) = Encaps(s_R)`; MixHash(ct1); MixKey(ss1).
3. EncryptAndHash(identity_I) – the initiator's identity is only ever sent encrypted to a key
   only the responder can derive (identity hiding, post-quantum).
4. EncryptAndHash(timestamp u64, nanoseconds since the Unix epoch; must grow per peer).

**Message 2** (R → I), body:
`suite u16 | index_R u32 | ct2 [1600] | enc(ct3) | enc(identity_R)`

1. R decrypts message 1 (trying its current, then its previous KEM key). If the identity is
   not a paired, unblocked device, if its chain does not verify up to the pinned root, if it
   is older than the pinned one, or if the timestamp is not above the last accepted one, R
   **sends nothing**.
2. MixHash(suite), MixHash(index_R).
3. `(ct2, ss2) = Encaps(e_pub)`; MixHash(ct2); MixKey(ss2) – forward secrecy.
4. `(ct3, ss3) = Encaps(s_I)`; EncryptAndHash(ct3); MixKey(ss3) – initiator authentication.
5. MixKeyAndHash(pair secret).
6. EncryptAndHash(identity_R) – lets the initiator learn rotations; checked against the
   pinned root.

**Message 3** (I → R): EncryptAndHash(`"patina-link confirm"`). Only after it does the
responder treat the initiator as authenticated (e.g. before it asks its user to confirm a
trusted device).

**Split**: `root = HKDF-Extract(salt = ck, ikm = h)`; per epoch *n*:
`k_i2r = HKDF-Expand(root, "i2r" ‖ n, 32)`, `k_r2i = HKDF-Expand(root, "r2i" ‖ n, 32)`. The
final `h` is the handshake hash (channel binding for higher layers).

Properties: mutual authentication (each side's keys depend on a KEM secret only the other side
can decapsulate), forward secrecy (ephemeral `e`), identity hiding for the initiator against
active attackers and for the responder's identity payload, key-compromise impersonation
resistance from the KEM-based authentication, post-quantum security from ML-KEM-1024 plus the
256-bit pair secret, and classical security from X25519 if ML-KEM were ever broken.

## Key derivation tree

```text
handshake:  ck ─MixKey(ss1)─ MixKey(ss2) ─ MixKey(ss3) ─ MixKeyAndHash(psk) ─┐
            each MixKey: prk = HKDF-Extract(ck, ikm); ck = Expand(prk,"ck",64); k = Expand(prk,"k",32)
            MixKeyAndHash: also MixHash(Expand(prk,"h",64))
session:    root_0 = HKDF-Extract(ck, h)
            k_dir,n = HKDF-Expand(root_n, "i2r"|"r2i" ‖ n, 32)
rekey:      root_n+1 = HKDF-Expand(HKDF-Extract(root_n, ss_rekey), "rekey" ‖ n+1, 64)
pairing:    prk = HKDF-Extract(th2, ss_KEM ‖ ISK_CPace)
            k_i2r / k_r2i = Expand(prk, "pairing i2r" / "pairing r2i", 32)
            pair secret = Expand(prk, "pair secret" ‖ th_final, 32); SAS = Expand(prk, "sas" ‖ th_final, 8)
relay:      access seed = Expand(Extract("patina-relay access key v1", access key), "signing seed", 64)
            address seed = Expand(Extract("patina-relay address key v1", address key), "signing seed", 64)
            address = SHA3-256("patina-relay address v1" ‖ address public key)[..16]
            typed rendezvous key = SHA3-256("patina-link pairing rendezvous key v1" ‖ id u64)
```

All labels are distinct, so no two derivations can produce the same key.

## Transport, replay protection, rekey

Transport body: `epoch u32 | counter u64 | ChaCha20-Poly1305(k_dir,epoch, nonce = counter, aad = header ‖ epoch ‖ counter, type u8 ‖ data)`.
Inner types: data, rekey request, rekey reply, close. Plaintext per frame at most 64 KiB.

- **Replay**: counters start at 0 per direction and epoch; the receiver keeps a sliding window
  of 4096 counters (as RFC 6479) and refuses repeated and too old counters. Frames of unknown
  epochs are refused. Errors of this kind are never answered.
- **Rekey** (by time and by data volume): a side sends a fresh ephemeral hybrid KEM key; the
  other encapsulates to it and replies (still under the old key), then both mix the new secret
  into the session root and switch to epoch *n*+1. Each update brings new post-quantum key
  material (healing after a key leak), not only a hash ratchet. Old receive keys are kept until
  the first frame of the new epoch arrives. When both start at once, the handshake initiator's
  request wins. Defaults: update after 10 minutes or 1 GiB; data is refused after 15 minutes,
  2 GiB or 2³² frames without an update (the session then has to rekey or reconnect). Key
  updates and the close stay possible at those limits.

## Pairing

The device that shows the code is the responder, the one that enters or scans it the
initiator.

- **Typed code**: 12 characters of Crockford base32, `ABCD-EFGH-JKMN`: 20 bits name the
  rendezvous (the relay address is that of an address key derived from them, never from the
  secret) and 40 bits are the secret.
- **QR code**: `PATINA-PAIR1:` + base32 of a rendezvous address (that of a random address key the
  responder keeps), a 256-bit secret, the responder's fingerprint and an optional relay hint. The initiator refuses any responder with
  another fingerprint.

```text
P1  I -> R : suites, index_I, sid [16], ek [1600] (ephemeral hybrid KEM), Ya (CPace share)
P2  R -> I : index_R, ct = Encaps(ek), Yb, AEAD_r2i(identity_R ‖ sig_R(th2))
P3  I -> R : AEAD_i2r(identity_I ‖ sig_I(th3))
```

- CPace (CPACE-RISTR255-SHA512): `PRS` = the secret, `CI` = `"patina-link pairing v1"` ‖
  rendezvous address, `sid` from P1, empty associated data, initiator-responder transcript.
- `th2 = SHA-512("patina-link pairing v1" ‖ version ‖ P1 body ‖ index_R ‖ ct ‖ Yb)`,
  `th3 = SHA-512(th2 ‖ sealed P2)`, `th_final = SHA-512(th3 ‖ sealed P3)`.
- The keys come from the KEM secret **and** CPace's ISK. CPace only confirms the code: with a
  wrong code P2 does not decrypt and the pairing fails; the confidentiality rests on the hybrid
  KEM as well, so it stays post-quantum even though CPace itself is not.
- Each side signs the transcript hash with its device key (context
  `"patina-link pairing signature v1"`), proving possession of the key in the identity it sends.
- An invite serves exactly one attempt (CPace allows one guess per run): a wrong guess burns
  the code and reveals nothing about it.
- Both screens show an 8-digit **SAS** from `th_final`; the users store the pairing only when
  the digits match. The result is the peer's identity and the 256-bit pair secret.

## Grants and permissions

Only the target device decides (end to end); the relay never sees grants.

| Level | Confirmation on the target | Most it may get |
|---|---|---|
| Own | none | view, type, existing sessions, new sessions, files – as set at pairing |
| Trusted | every connection | view and type, only in sessions shared with it |
| Guest | always | view; type only once the sharer released it for that share session – time-limited, one-time code |

A guest's right to type is only a ceiling: it never takes effect by itself. The sharer releases
typing for one guest in one share session, explicitly, and withdraws it again with one click;
it is never on by default and ends with the share session, the guest's time, the screen lock,
idle time and the emergency stop. Every key and paste frame is checked against the
connection's current rights and that release.

Rights can be narrowed within a level at any time; the stored rights are always clamped to the
level, and a grant past its end (or a guest grant without an end) gives nothing. Control
messages inside a session (tags 0x01–0x1F; 0x20–0x3F are reserved for sessions and sharing,
0x40–0x5F for files):

| Tag | Message | Fields |
|---|---|---|
| 0x01 | Hello | name, version (informational) |
| 0x02 | AccessRequest | rights u8 |
| 0x03 | AccessDecision | rights u8 (empty = refused), optional end u64 |
| 0x04 | RightsChanged | rights u8, optional end u64 – takes effect immediately |
| 0x05 | Revoked | – the session closes |

## Live sharing

The tags 0x20–0x28 carry live sharing (`src/remote/share/proto.rs`, the table in
[Live sharing](sharing.md#the-messages)): the sharer offers a pane, sends its screen as rows
already masked by presentation mode (never raw PTY bytes), and allows or withdraws typing per
viewer; the viewer accepts, declines, leaves, and sends keys and pastes, which the sharer takes
only while it allows that viewer to type and the connection's current rights hold the right
to type (checked for every frame). The same limits and rules apply as everywhere here: lengths
checked before allocation, trailing bytes refused, an unknown tag in the range is an error.

## Error handling

- Anything that fails before a peer is authenticated – an unknown or blocked device, a message
  that does not decrypt, a replay, a malformed or oversized frame, a downgrade – is dropped
  **without any answer** and never causes a dialog. Repeated failures from one address are
  slowed down by the receiving device and by the relay.
- Errors carry no secret and do not say which check inside an authenticated decryption failed.
- Inside a session, a frame that does not authenticate is dropped; the session continues.

## Limits

| What | Limit |
|---|---|
| End-to-end frame | 128 KiB |
| Transport plaintext | 64 KiB per frame |
| Relay frame | 128 KiB + 64 bytes |
| Offered suites | 16 |
| Replay window | 4096 frames |
| Control message text | 1 KiB per field |

## References

- FIPS 203 (ML-KEM), FIPS 204 (ML-DSA), FIPS 205 (SLH-DSA), FIPS 180-4 (SHA-2), FIPS 202 (SHA-3)
- RFC 7748 (X25519), RFC 8032 (Ed25519), RFC 8439 (ChaCha20-Poly1305), RFC 5869 (HKDF),
  RFC 9496 (ristretto255), RFC 9266 (TLS channel binding), RFC 6479 (replay window), RFC 8446 (TLS 1.3)
- draft-irtf-cfrg-hybrid-kems-12 (hybrid KEM frameworks, UG combiner)
- draft-irtf-cfrg-cpace-21 (CPace)
- draft-ietf-lamps-pq-composite-sigs (composite signature binding)
- The Noise Protocol Framework, revision 34
- Angel, Dowling, Hülsing, Schwabe, Weber: Post Quantum Noise, ACM CCS 2022
- Donenfeld: WireGuard (timestamps against handshake replay), NDSS 2017
