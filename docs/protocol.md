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
| **Network attacker** (between device and relay, or on the direct path) | the same as the relay operator, plus everything on the outer link | Towards relays: outer TLS 1.3 with a hybrid post-quantum group. The direct path has no outer layer. The end-to-end layer relies on neither. |
| **Quantum attacker, "harvest now, decrypt later"** | records traffic today, breaks X25519, Ed25519 and ristretto255 later | Key exchange is ML-KEM-1024 + FrodoKEM-1344 + X25519; device keys are Ed25519 + ML-DSA-87; root keys SLH-DSA (hash-based only); symmetric keys are 256-bit; the pair secret from pairing is mixed into every handshake. Recorded sessions stay confidential as long as ML-KEM-1024 *or* FrodoKEM-1344 *or* (before the quantum computer) X25519 holds. |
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
       └─ KEM key   ML-KEM-1024 + FrodoKEM-1344 + X25519 (hybrid KEM)
                                                        signed by the device key (KemCertificate)
```

- **Fingerprint** = SHA3-256(`"patina-link fingerprint v1"` ‖ root public key), shown as 16
  groups of 4 hex digits (lists show the first 8). It stays the same across rotations.
- **Rotation**: a device can replace its device key (one root signature) or its KEM key (one
  device-key signature) at any time; certificates carry an epoch. Peers pin only the root key
  and accept a new chain when it verifies up to that root and its epochs are newer; an older
  chain is refused (no rollback to a replaced key). After a KEM key rotation the previous KEM
  key keeps answering handshakes for a grace period. Patina renews its KEM key weekly (in the
  window that runs remote access) and deletes the previous one, each only once every paired
  device is known to hold the current key: it started a handshake with that key, or it granted
  a connection whose message 1 carried it. So no paired device is ever left with a deleted key.
- **SLH-DSA-SHA2-256s** signs only certificates: signing takes about a second, so it never runs
  per connection. Verification is fast.
- **Hybrid signatures**: a signature is valid only when both halves verify. The halves are bound
  as in the composite signatures of draft-ietf-lamps-pq-composite-sigs: both sign
  `M' = "CompositeAlgorithmSignatures2025" ‖ "PATINA-MLDSA87-Ed25519-SHA512" ‖ len(ctx) ‖ ctx ‖ SHA-512(M)`
  (ML-DSA additionally with the label as its context string). The draft registers ML-DSA-87
  only with Ed448/P-384/P-521; Ed25519 keeps the classical half on formally verified code.
  ML-DSA signs hedged (FIPS 204, section 3.4).
- **Secrets** are stored as seeds (root 96 bytes, device key 64, KEM key 32) in the keyring;
  expanded signing keys exist only during an operation and are wiped (`zeroize`). The three
  component keys of a KEM key are expanded once when the key is loaded (a FrodoKEM key
  generation costs as much as a decapsulation) and wiped when it is dropped.

## Algorithms (suite `MlKem1024FrodoKem1344X25519`, id 0x0001)

| Purpose | Algorithm | Implementation |
|---|---|---|
| Key exchange | ML-KEM-1024 + FrodoKEM-1344-SHAKE + X25519, all three in every exchange, combined with the n-component KEM combiner of Giacon–Heuer–Poettering (below) | libcrux-ml-kem, libcrux-curve25519 (formally verified, HACL*/hax); RustCrypto `frodo-kem` (no verified implementation exists; checked against all official KATs) |
| Device signatures | Ed25519 + ML-DSA-87 (composite, both must verify) | libcrux-ed25519 (formally verified, HACL*), libcrux-ml-dsa (arithmetic, NTT and encoding formally verified) |
| Root signatures | SLH-DSA-SHA2-256s | RustCrypto `slh-dsa` (no verified implementation exists yet) |
| AEAD | ChaCha20-Poly1305 (RFC 8439), 256-bit keys | libcrux-chacha20poly1305 (formally verified, HACL*) |
| Hash / KDF | SHA-512, HKDF-SHA-512 (RFC 5869), SHA3-256, SHAKE256 | libcrux-sha2, libcrux-hkdf (formally verified, HACL*), libcrux-sha3 (not yet verified) |
| Pairing PAKE | CPace, suite CPACE-RISTR255-SHA512 (draft-irtf-cfrg-cpace-21) | own implementation of the draft over curve25519-dalek's ristretto255, checked against the draft's test vectors |

### Hybrid KEM

Three KEMs, all of them in every key exchange (handshake, key update, pairing):

| Component | Standard | Assumption | Public key | Ciphertext | Shared secret |
|---|---|---|---|---|---|
| ML-KEM-1024 | FIPS 203 | Module-LWE (structured lattices) | 1568 | 1568 | 32 |
| FrodoKEM-1344-SHAKE | ISO/IEC 18033-2:2006/Amd 2:2026, the salted variant (not eFrodoKEM) | plain LWE (unstructured lattices) | 21 520 | 21 696 (with the 64-byte salt) | 32 |
| X25519 | RFC 7748, used as a Diffie–Hellman KEM (ciphertext = ephemeral share) | elliptic-curve Diffie–Hellman (classical only) | 32 | 32 | 32 |
| **Hybrid** | | **any one of the three** | **23 120** | **23 296** | 32 |

**Combiner**: the KEM combiner of Giacon, Heuer and Poettering ("KEM Combiners", PKC 2018) for
*n* components, instantiated with a hash function, in the shape of the `UniversalCombiner` of
draft-irtf-cfrg-hybrid-kems-12 (section 5.3, the UG framework), which is the same construction
for two components:

```text
ss = SHA3-256( ss_M ‖ ss_F ‖ ss_X ‖ ct_M ‖ ct_F ‖ ct_X ‖ ek_M ‖ ek_F ‖ ek_X ‖ "PatinaLink-MLKEM1024-FrodoKEM1344-X25519" )
     M = ML-KEM-1024, F = FrodoKEM-1344-SHAKE, X = X25519
```

Encodings: public key `ek_M ‖ ek_F ‖ ek_X`, ciphertext `ct_M ‖ ct_F ‖ ct_X`, in this order
everywhere. All parts have fixed lengths, so the concatenation is unambiguous; the label
separates this hash from every other use of SHA3-256 in the protocol. Decapsulation key: a
32-byte seed (the draft's shared-seed format, which gives its MAL-BIND binding properties),
expanded with `SHAKE256(seed, 208)` into the ML-KEM seed `(d, z)` (64 bytes), the FrodoKEM key
generation randomness `(s, seedSE, z)` (112) and the X25519 scalar (32). Encapsulation uses 160
fresh random bytes: ML-KEM `m` (32), FrodoKEM `μ` (32) and `salt` (64), the X25519 ephemeral
scalar (32).

**Why the connection stays secure if any one component holds**: Giacon, Heuer and Poettering
prove that `K = W(k_1, …, k_n, c_1 ‖ … ‖ c_n)` is IND-CCA secure as soon as *one* component KEM
is IND-CCA secure, when `W` is a split-key pseudorandom function; a hash function modelled as a
random oracle is one. Hashing the ciphertexts is what makes the proof work for chosen-ciphertext
attacks (the plain XOR of the secrets is not CCA secure): an attacker who changes any component
ciphertext gets an unrelated key, even if it fully controls the other components; and since
every ciphertext is hashed, no assumption about a component's ciphertexts (such as ML-KEM's
C2PRI property, on which X-Wing relies) is needed. X25519 used as a KEM, with its share and
public key in the hash, is IND-CCA in the random-oracle model under the strong Diffie–Hellman
assumption, as in the draft's UG framework. The public keys in the hash bind the secret to the
recipient's key (X-BIND-K-PK in the sense of Cremers, Dax and Medinger, "Keeping Up with the
KEMs", ACM CCS 2024). So the key exchange is IND-CCA
secure if ML-KEM-1024 is IND-CCA (Module-LWE), **or** FrodoKEM-1344 is IND-CCA (LWE), **or**
the strong Diffie–Hellman assumption holds on Curve25519 (classical attackers only), with
SHA3-256 modelled as a random oracle and SHAKE256 as a pseudorandom generator for the key
seeds. On top, every handshake mixes in the 256-bit pair secret from pairing.

**No downgrade**: a key or ciphertext must be exactly the three components; anything shorter,
longer, or without one of them (a two-component encoding included) is refused, and there is no
suite without FrodoKEM. ML-KEM keys get the FIPS 203 input check; a FrodoKEM key has no invalid
encodings besides its length (entries are taken modulo 2¹⁶, the seed is arbitrary); an all-zero
X25519 result (a low-order point) is refused. ML-KEM and FrodoKEM reject implicitly.

**Why FrodoKEM**: ML-KEM's security rests on lattices with module structure. FrodoKEM rests on
the plain learning-with-errors problem, without ring or module structure: the most conservative
lattice assumption, studied since 2005, which an attack on the algebraic structure of ML-KEM's
lattices would not reach. A second post-quantum assumption therefore protects recorded sessions
even if ML-KEM were broken. The BSI (TR-02102-1) recommends FrodoKEM-976/-1344 for
confidentiality against quantum attackers, and European guidance on the transition to
post-quantum cryptography names it as a conservative choice; ISO/IEC 18033-2 standardises it.
The price is size (about 21 KiB per key and ciphertext, so handshake messages grow to about
107 KB) and about 5 ms per FrodoKEM operation on a current x86-64 CPU (optimised build), which a
handshake pays a few times.

- **SHAKE rather than AES** for the matrix `A`: both variants are standardised side by side (ISO
  and the BSI list both). The SHAKE variant rests on Keccak alone, which FrodoKEM uses for
  everything else anyway, instead of adding AES-128 as a further assumption; it is fast and
  constant-time on every CPU, while the AES variant is faster only with AES hardware and slow in
  constant-time software AES elsewhere (older or small ARM devices); and it needs no AES
  implementation in the product. `A` is generated from a public seed, so neither variant leaks
  secrets through its timing.
- **Classic McEliece** (code-based, the other conservative candidate) is deliberately not used:
  its public keys of up to 1.3 MB do not fit an interactive handshake, and the BSI advises
  against it for new developments since October 2026.
- **HQC** (code-based, selected by NIST for standardisation) is a candidate for a further
  component, or to replace FrodoKEM, once its standard is final.

Every algorithm is tested with official known-answer tests: NIST ACVP vectors for ML-KEM-1024,
ML-DSA-87 and SLH-DSA-SHA2-256s; the FrodoKEM team's KAT file for FrodoKEM-1344-SHAKE (also
through the hybrid key parser and encapsulation); RFC 7748 (X25519), RFC 8032 (Ed25519), RFC 8439
(ChaCha20-Poly1305), RFC 5869 / Wycheproof (HKDF-SHA-512), NIST/FIPS examples for SHA-512,
SHA3-256 and SHAKE256, and the CPace draft's vectors (`link/tests/kat/`). The three-component
combiner is recomputed from its components in the same tests.

## Versions and downgrade

Every frame starts with the protocol version (1). The first handshake message lists the suites
the initiator offers; the responder picks the first offered suite it accepts and names it in
message 2. Version and the whole offer go into the transcript hash (the prologue), the choice
right after; every encryption of the handshake uses the transcript hash as associated data, so
a change by anybody in between breaks the next decryption. A suite below the required level is
never accepted even if both sides offered it – today the only accepted suite is
`MlKem1024FrodoKem1344X25519`.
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
  address without its key, and a registration cannot be replayed on another connection.
- A registration also carries a **takeover guard**: a second hybrid public key and its signature
  (context `patina-relay takeover guard v1`) over the same transcript and address. Its seed is
  `HKDF-SHA-512(salt = "patina-relay guard key v1", ikm = the device's own address key at that
  relay, info = "guard seed" ‖ address)`, 64 bytes; the own address key is random per relay and
  known only to the device, so the guard is different for every address and every relay, and a
  peer that can derive a contact or rendezvous address key cannot derive it. The relay checks the
  guard's signature like the address key's (a bad one is denied and braked) and keeps
  `SHA3-256("patina-relay guard v1" ‖ guard key)` with the route, in memory only. A valid
  registration of an address that another connection holds takes it over only when its guard is
  the holder's (compared in constant time), whatever access key either connection uses: the same
  device back from sleep, or with a newly redeemed access key (Patina keeps the address key when
  it redeems an invitation for a relay it knows). The old connection is then closed at once, so
  its other addresses are free for the new one too. Without the same guard the answer is
  *address in use* (code 5): the first holder keeps the address, also against a paired device
  with the same access key that can derive a contact address key, and against anyone who knows a
  typed pairing code, whose address key can be derived from the rendezvous id. A registration
  without a guard (from a client before 2.0.0-beta.2; the field is simply missing at the end) is
  accepted, but such an address is never taken over; such a client waits for its old connection
  to time out. A client can still squat a free address whose key it knows: a rendezvous before
  the responder registers it (the responder then gets *address in use* and the pairing fails
  visibly, without a guess at the secret), or a contact address while its device is offline,
  which only the squatting paired device itself sends to. The pairing rendezvous is an address like any other: a typed code
  derives its key from the 20-bit rendezvous id, a QR code carries the address of a random key
  that only the showing device holds.
- The relay has an **identity key** (hybrid Ed25519 + ML-DSA-87, as device keys) that devices
  pin when they register the relay (its fingerprint comes with the invitation). The relay's
  fingerprint is the first 32 bytes of SHA-384 of the identity public key, written as 16 groups
  of 4 lowercase hex digits separated by `:`. The device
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

### Contact addresses

A paired device that is reachable holds a **contact address** per pairing, relay and UTC day,
where the other device finds it without a directory. Both devices derive its address key from
their pair secret: `HKDF-SHA-512(salt = "patina contact address v1", ikm = pair secret,
info = relay fingerprint ‖ responder fingerprint ‖ day)`, 32 bytes, the seed of an address key
as above; the relay fingerprint enters as its text form (ASCII, with the colons), the
responder's device fingerprint as its 32 bytes; `day` is the UTC day number (Unix seconds / 86400) as 8 bytes, big-endian. The
responder registers it like any address (proving the key); the initiator sends its handshake
there from its own random address, and the answer comes from the responder's random address.
In the last and first hour of a UTC day the responder also holds the neighbouring day's address,
so clocks that differ by less than an hour still meet. Blocking or removing a device gives its
contact addresses back at the next refresh (within 30 seconds).

Only the two devices of a pairing can compute or claim the address, and it differs per relay and
per day, so **relays cannot link** a device's contact addresses to each other. **One relay can**:
the device registers all of them on its one authenticated connection there (its access key, next
to its stable random address), so that relay sees which contact addresses belong to the same
device and how many pairings it serves, also across days, and like any relay it sees which of
its clients send to which address. Contact addresses keep a device findable only for its paired
devices and unlinkable across relays; they do not hide the device, or its pairings, from a relay
it uses.

Relay frames (device ↔ relay; on a byte stream each preceded by a `u32` length, in WebSocket
mode one binary message each). The relay protocol version is 2 (since Patina 2.3, which added
the team frames); a relay refuses a client hello of another version with *version*, and a
client refuses a hello of another version, both with a message to update Patina and the relay
together:

| Tag | Frame | Direction | Fields |
|---|---|---|---|
| 11 | ClientHello | device → relay | version u8, nonce [32] |
| 1 | Hello | relay → device | version u8, challenge [32], bound u8, identity [2624], signature [4691] |
| 2 | Auth | device → relay | public key [2624], signature [4691] |
| 12 | Redeem | device → relay | code (u32 length, ≤ 64 bytes), public key [2624], signature [4691] |
| 3 | AuthOk | relay → device | – |
| 4 | Register | device → relay | address [16], public key [2624], signature [4691], optional guard: public key [2624], signature [4691] |
| 5 | Unregister | device → relay | address [16] |
| 13 | Registered | relay → device | address [16] |
| 6 | Send | device → relay | from [16], to [16], payload (u32 length, ≤ 128 KiB) |
| 7 | Deliver | relay → device | from [16], to [16], payload |
| 14 | Unreachable | relay → device | address [16] (nobody holds it; the frame was dropped) |
| 8 / 9 | Ping / Pong | both | u64 |
| 15 | Team | device → relay | id u32, body (u32 length, ≤ 128 KiB; a team request) |
| 16 | TeamReply | relay → device | id u32 (of the request), body (u32 length, ≤ 128 KiB) |
| 10 | Error | relay → device | code u8 (1 access denied, 2 throttled, 3 limit, 4 not registered, 5 address in use, 6 malformed, 7 version, 8 blocked, 9 pending) |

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

The handshake is **pqIKpsk1 with key confirmation**: the IK pattern of PQNoise (Angel,
Dowling, Hülsing, Schwabe, Weber, "Post Quantum Noise", ACM CCS 2022), instantiated with the
hybrid KEM, the Noise `psk1` modifier with the pair secret from pairing, and a third message.
The symmetric state is Noise's (`ck`, `h`, `k`, revision 34, section 5.2) with SHA-512 and
HKDF-SHA-512.

```text
protocol name  "PatinaLink1_pqIKpsk1confirm_MLKEM1024FrodoKEM1344X25519_ChaChaPoly_SHA512"
pre-message    <- s                          (I knows R's KEM key from pairing / last handshake)
message 1      -> e, skem, s, psk, payload   (payload: timestamp)
message 2      <- ekem, skem, payload        (payload: R's identity)
message 3      -> payload                    (key confirmation)
```

Initialisation: `h = SHA-512(protocol name)`, `ck = h`; MixHash(version u8 ‖ n u8 ‖ offered
suites u16×n); MixHash(R's static KEM public key).

**Message 1** (I → R), body:
`n u8 | suites u16×n | index_I u32 | e_pub [23120] | ct1 [23296] | enc(identity_I) | enc(timestamp)`

1. MixHash(index_I), MixHash(e_pub).
2. `(ct1, ss1) = Encaps(s_R)`; MixHash(ct1); MixKey(ss1).
3. EncryptAndHash(identity_I) – the initiator's identity is only ever sent encrypted to a key
   only the responder can derive (identity hiding, post-quantum).
4. MixKeyAndHash(pair secret) – R finds the pair secret through the identity of step 3.
5. EncryptAndHash(timestamp u64, nanoseconds since the Unix epoch; must grow per peer, a retry
   included). The pair secret authenticates it: nobody without it can produce an accepted
   message 1, so nobody without it can move a peer's stored timestamp.

**Message 2** (R → I), body:
`suite u16 | index_R u32 | ct2 [23296] | enc(ct3) | enc(identity_R)`

1. R decrypts message 1 (trying its current, then its previous KEM key). If the identity is
   not a paired, unblocked device, if its chain does not verify up to the pinned root, if it
   is older than the pinned one, if the timestamp does not decrypt under the pair secret, if
   it is not above the last accepted one, or if it is more than an hour ahead of R's clock (so a
   peer's clock set to the future once cannot lock it out), R **sends nothing**. Otherwise R stores the
   timestamp (persistently, under a lock against parallel handshakes) **before** it answers, as
   WireGuard does: a recorded message 1 gets no second answer, whether its handshake finished
   or not.
2. MixHash(suite), MixHash(index_R).
3. `(ct2, ss2) = Encaps(e_pub)`; MixHash(ct2); MixKey(ss2) – forward secrecy.
4. `(ct3, ss3) = Encaps(s_I)`; EncryptAndHash(ct3); MixKey(ss3) – initiator authentication.
5. EncryptAndHash(identity_R) – lets the initiator learn rotations; checked against the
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
resistance from the KEM-based authentication, post-quantum security from ML-KEM-1024 and,
independently, FrodoKEM-1344, plus the 256-bit pair secret, and classical security from X25519
if both lattice KEMs were ever broken.

## Key derivation tree

```text
handshake:  ck ─MixKey(ss1)─ MixKeyAndHash(psk) ─ MixKey(ss2) ─ MixKey(ss3) ─┐
            each MixKey: prk = HKDF-Extract(ck, ikm); ck = Expand(prk,"ck",64); k = Expand(prk,"k",32)
            MixKeyAndHash: also MixHash(Expand(prk,"h",64))
session:    root_0 = HKDF-Extract(ck, h)
            k_dir,n = HKDF-Expand(root_n, "i2r"|"r2i" ‖ n, 32)
rekey:      root_n+1 = HKDF-Expand(HKDF-Extract(root_n, ss_rekey), "rekey" ‖ n+1, 64)
pairing:    prk = HKDF-Extract(th2, ss_KEM ‖ ISK_CPace)
            k_i2r / k_r2i = Expand(prk, "pairing i2r" / "pairing r2i", 32)
            pair secret = Expand(prk, "pair secret" ‖ th_final, 32); SAS = Expand(prk, "sas" ‖ th3 ‖ N_I, 8)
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
  request wins; a key update request or reply of the previous epoch (the losing request that
  arrives after the switch) is dropped, never answered. Defaults: update after 10 minutes, 1 GiB or 2³¹ frames. Without an update,
  data is no longer sent after 15 minutes, 2 GiB or 2³² frames, and no longer accepted past
  2³² frames (the session then has to rekey or reconnect). Key updates and the close stay possible at those limits:
  past the frame limit 16 further key update or close frames are sent and accepted, then
  nothing at all.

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
P1  I -> R : suites, index_I, sid [16], ek [23120] (ephemeral hybrid KEM), Ya (CPace share),
             c = SHA3-256("patina-link pairing commit v1" ‖ N_I) [32]
P2  R -> I : index_R, ct = Encaps(ek), Yb, AEAD_r2i(identity_R ‖ sig_R(th2))
P3  I -> R : AEAD_i2r(identity_I ‖ sig_I(th3) ‖ N_I [32])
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
- Both screens show an 8-digit **SAS**, `Expand(prk, "sas" ‖ th3 ‖ N_I, 8)` as a number modulo
  10⁸; the users store the pairing only when the digits match. The result is the peer's
  identity and the 256-bit pair secret.
- **Commit, then reveal** (the SAS-MCA construction of Vaudenay, "Secure Communications over
  Insecure Channels Based on Short Authenticated Strings", CRYPTO 2005; the same pattern as the
  hash commitment of ZRTP, RFC 6189): the initiator draws a fresh 256-bit nonce `N_I`, commits to
  it in P1 and reveals it in P3; the responder refuses a P3 whose nonce does not match. Neither
  side can choose its share of the SAS after seeing the other's: everything in the SAS (`prk`
  and `th3`, which covers P1 with the commitment and all of P2) is fixed before `N_I` is
  revealed, the responder sends P2 knowing only the commitment, and the initiator is bound to
  `N_I` before it sees P2. A man in the middle who knows the code therefore gets the two SAS of
  its two pairings to match only with probability 10⁻⁸ per attempt; it can no longer vary its
  last message (P3) until they do, as it could while the SAS covered `th_final`. The responder
  needs no commitment of its own: its contribution is sent before the initiator's is known, and
  the initiator's is fixed by then.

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

The tags 0x20–0x28 carry live sharing (`src/modules/relay/share/proto.rs`, the table in
[Live sharing](sharing.md#the-messages)): the sharer offers a pane, sends its screen as rows
already masked by presentation mode (never raw PTY bytes), and allows or withdraws typing per
viewer; the viewer accepts, declines, leaves, and sends keys and pastes, which the sharer takes
only while it allows that viewer to type and the connection's current rights hold the right
to type (checked for every frame). The same limits and rules apply as everywhere here: lengths
checked before allocation, trailing bytes refused, an unknown tag in the range is an error.

The tags 0x30–0x39 carry the shell service, which lists, opens and starts the kept shells of a
paired device (`src/modules/relay/paths/shell_proto.rs`): the list needs the right "existing
sessions", attaching also "view", a new shell "new sessions" and "view", input "type"; the
rights are checked anew for every message, and losing "view" detaches the shell.

## Relay management and shared storage

Relay protocol 2 adds a team to a relay (`patina_link::team`; pure code, the same on relay and
client). Before the first entry a relay works as before.

**Members.** A member is a device's access key at that relay: `MemberId` = its verifier (32
bytes, above). Roles `Admin`, `Approver`, `Member`; status `Active`, `Blocked`, `Removed`
(final). Features: `REMOTE` 1, `SHARE_SESSION` 2, `SHARE_STORAGE` 4 (Admins all; others an
override or the default). Rights per folder: `READ` 1, `WRITE` 3, `MANAGE` 7 (only these four
levels exist, with none = 0).

**The log** is a hash chain of entries `seq u64 ‖ prev[48] ‖ time u64 ‖ actor[2624] ‖ u32 len ‖
action ‖ actor_sig[4691] ‖ relay_sig[4691]` (at most 96 KiB, strict decoding).
- `prev` of entry 0 is `SHA-384("patina-team-genesis-v1" ‖ relay public key)`, else the
  SHA-384 of the previous entry's full encoding. Clients pin the hash of entry 0 per relay and
  then the newest verified `(next_seq, head)`; a later log must pass through it (no rollback,
  no fork).
- `actor_sig`: the access key's hybrid signature, context `patina-team-entry-v1`, over
  `relay_fp ‖ seq ‖ prev ‖ time ‖ actor ‖ action` with `relay_fp` = SHA-384 of the relay's
  identity key. The actor commits to the head it saw; on a newer head the relay answers
  `Stale` and the client signs again. The relay accepts `time` within ±600 s.
- `relay_sig`: the relay identity's hybrid signature, context `patina-team-relay-v1`, over
  SHA-384 of the entry without `relay_sig`.
- Actions (tag): `Genesis` 1 (seq 0 only), `AdminByCode` 2, `Approve` 3, `SetRole` 4, `Block`
  5, `Unblock` 6, `Remove` 7, `SetFeatures` 8, `SetSettings` 9, `Invite` 10, `Withdraw` 11,
  `StorageKey` 12, `Folder` 13, `Rights` 14, `FolderKey` 15, `Bind` 16. `Folder` is `id ‖
  parent ‖ epoch u32 ‖ name_rev u32 ‖ sealed name`. `Folder` and `FolderKey` end with an
  optional key commitment (`0`, or `1` and 32 bytes; see below).
- Names (device names at approval, invitation labels; folder and object names inside the
  encryption) are 1–64 bytes of UTF-8 (object names up to 256) without control characters
  (Cc), without Unicode format characters (Cf: bidi controls such as U+202E and U+2066–U+2069,
  zero-width characters such as U+200B–U+200D and U+FEFF, the soft hyphen) and without white
  space at either end.

**Rules** (`State::apply`; a client verifies every entry with them, so a relay cannot slip in
what the rules forbid):
- `Genesis` and `AdminByCode` need the relay's authorization: the request carried the valid
  one-time admin code (25 Crockford base32 characters, 125 bits; the relay keeps
  `SHA-384("patina-relay admin code v1\0" ‖ code)` of the canonical code — upper case, without
  spaces and dashes, `O` → `0`, `I`/`L` → `1` — and compares in constant time; a wrong code
  counts for the brake). Clients accept
  them because the relay countersigned them: the operator can always make a device Admin, and
  every member sees it in the log. Such an Admin holds no folder key; like every other member
  it gets one only through the trust anchor below.
- Every other action needs an Active actor. Admins: everything. Approvers: approve, block and
  unblock plain Members. Members: approve only with the setting `members_can_approve`. The last
  Active Admin cannot be demoted, blocked or removed.
- Folders: root folders by Admins, subfolders and renames with `MANAGE` on the parent / the
  folder; a subfolder also needs its creator to count in the parent (see Counting; else
  `NotAuthorized`); at most 4096 folders, depth 32. Effective rights: Admin all; not Active none; else the
  explicit entry of the nearest folder on the way up. A `Rights` change needs `MANAGE` on the
  folder, and on every folder below, whatever the member gains must be held by the actor there;
  only Admins change the rights of someone else who manages that folder already (effective
  `MANAGE` on the folder itself, explicit or inherited; so co-managers of a subfolder cannot
  lock each other out). Creating a folder carries the key commitment of epoch 0 and
  `name_rev` 0. A rename carries no commitment, seals the name with the current key for
  `name_rev` = the folder's current one + 1, and needs its actor to count in the folder with a
  counting key of the current epoch got after its last loss of `READ` there (else
  `NotAuthorized`): an admin by code or another manager without a genuine key cannot put an
  older sealed name back.
- `FolderKey` needs `MANAGE`; the recipient must be Active, have `READ` and a published
  `StorageKey`. Its epoch is the current one (a new reader), current + 1 (a new key), or older
  (history for a new reader); each (epoch, recipient) once. The entry that starts a new epoch
  must carry the key commitment, every other `FolderKey` must not. For the current or an older
  epoch the actor must hold that epoch itself: it received a wrap for it (also for a storage key
  replaced since), created the folder (epoch 0) or started the epoch. A new `StorageKey` voids
  the keys wrapped for the old one (the member waits for new ones); a member replaces its
  storage key at most once per 24 hours of entry time (the first publication is free), else
  the rule `Limit`.
- `Bind { sig[4691] }`: any Active member with a storage key, for itself; it replaces its
  previous binding, and an identical repeat is refused (`NoChange`). The relay cannot check a
  binding and gives it no meaning: it counts only in the clients' checked sets.
- Losses: the state records per folder the seq of each member's last loss of `READ` there
  (`Rights`, also inherited, `SetRole`, `Block`, `Remove`).
- Counting (`Folder::counting`, folded in log order; it never refuses an entry): the folder's
  creator counts from the `Folder` entry, and so does its epoch. An epoch started later counts
  only if its starter counts at that entry. A `FolderKey` *counts* if its actor counts at that
  entry and its epoch counts; it then makes its recipient count (a self-wrap changes nothing).
  A loss of `READ` takes the member out. The state keeps, per (epoch, member), whether the
  newest wrap counts and the seq of the newest counting way the member got that epoch's key
  (the creation, starting a counting epoch while counting, a counting wrap).
- Rekey: when a member that holds a folder's current key loses `READ` (removed, blocked,
  demoted, rights changed), the folder needs a new epoch; the relay refuses writes to it until a
  manager hands out a new random key to the remaining readers. A `Put` must use the current
  epoch. Clients (and the relay on `Put`) accept an object only if its writer is Active with
  `WRITE` now and got the key of its epoch in a counting way later than its last loss of `READ`
  on the folder; clients also require the writer in their checked set (display only).

**Trust anchor** (`patina_link::team::trust`, clients only). Roles never decide who gets or
hands out folder keys, and trust is direct only: there is no global "trusted" mark and no entry
by which one member confirms another for others. Each client computes its *checked set* from
the verified log: itself, and every Active member whose binding verifies against the device key
of one of its paired devices with the level Own device or Trusted now (not blocked, not
expired, with a security key if the policy asks for one; guests never count), for the member's
current storage key. A member is *confirmed* in a folder (`trust::confirmed_in`) when it is in
the set and counts in the folder. A client
- publishes its own `Bind` on each sharing job when the log has none that verifies;
- wraps a key for a new recipient only for a member of its set with `READ`, and only after the
  user's "Confirm device" in that folder: the `FolderKey`s of the folder and of its subfolders
  where the member reads and the client manages and holds the key;
- wraps a new epoch (rekey) for itself and the readers of its set confirmed in the folder,
  nobody new (who held the previous epoch does not count), and only where it counts itself; on
  each sync, where it manages and counts, it
  wraps the current key for the readers of its set confirmed in the folder that hold no wrap of
  it (after a new storage key, or after another manager's rekey that left them out because it
  did not check them), so a new epoch reaches every confirmed reader along the pairings;
- checks each recipient again on every state a wrap is signed on (also after `Stale`): Active,
  `READ` there now, in its set, no loss of `READ` there at or after the log position the
  recipient list was made on (for "Confirm device": the position the click carries, that of
  the state the library page with the notice was built from, at most the verified state before
  the job's sync) and, in a rekey or re-wrap, still counting; otherwise it appends
  nothing for that recipient, and a "Confirm device" that leaves the member without a counting
  key of the folder's current epoch reports it as not confirmed. (The log cannot check this: an entry is always signed on the head
  it follows, so it carries no trace of when the client decided.);
- accepts a key only if itself or a member of its set wrapped it, that wrap counts (so the
  wrapper counted at the wrap and the epoch's starter when it started it) and the key matches
  its epoch's commitment (a refused key is never kept); it keeps the wrapper with a cached key
  and checks it again on every use, and caches a key it made only once the log carries its
  commitment. It hands on only keys it accepted; before writing, a manager that counts, without
  such a key of the current epoch but with one of an older epoch, rekeys;
- shows every member with `READ` on a folder that is outside its set, does not count there, or
  has no key of the current epoch, as "new device with access" with its fingerprint (the short
  member id); "Confirm device" is offered only for members of its set, where the client manages
  and counts.

Unpairing, blocking or the end of a pairing, a block or removal at the relay, or a new storage
key without a new binding takes a member out of the set at once.

**Crypto of shared folders** (HKDF-SHA-512 with an empty salt; XChaCha20-Poly1305 with a random
192-bit nonce per encryption, stored in front of the ciphertext):
- Wrap: `(ct, ss) = Encaps(recipient storage key)` with the hybrid KEM;
  `info = "patina-team-wrap-v1" ‖ relay_fp ‖ folder ‖ epoch ‖ recipient`;
  `wrapped = ct ‖ AEAD(HKDF(ss, info), folder key, aad = info)` (23 368 bytes).
- Key commitment: `SHA3-256("patina-team-key-commit-v1" ‖ relay_fp ‖ folder ‖ epoch u32 ‖
  folder key)` (all fields of fixed length). The state keeps it per epoch; a client refuses an
  unwrapped key that does not match it (it is neither used nor kept, and the user is told), so
  no key holder and no relay ordering entries can hand a reader a different key under an
  existing epoch.
- Object: key `HKDF(folder key, "patina-team-object-v1" ‖ folder ‖ object)`, `aad = folder ‖
  object ‖ version ‖ epoch ‖ writer`; the plaintext `kind ‖ name ‖ body` is padded with zeros to a
  multiple of 256 bytes. The writer signs the envelope (context `patina-team-envelope-v1`, over
  `relay_fp ‖ folder ‖ object ‖ version ‖ epoch ‖ writer ‖ sealed`) with its access key.
- Folder name: key and `aad` from `"patina-team-name-v1" ‖ folder ‖ epoch ‖ name_rev`, the name
  padded to 64 bytes. With the revision in it, a sealed name opens only at the place in the
  folder's history it was made for; an older one put back does not open (shown as no name).
- Binding: the device key's hybrid signature (Ed25519 + ML-DSA-87, the key paired devices pin),
  context `patina-team-bind-v1`, over `relay_fp ‖ member ‖ SHA-384("patina-team-storage-key-v1"
  ‖ storage key)`. The device key itself is never in the log, so the relay cannot link a member
  to a device, nor the members of one device at two relays.
- The relay sees member verifiers, roles, rights, the display names of approved devices and
  invitations, who handed keys to whom, the folder tree, object ids, versions, padded sizes and
  times; never folder or
  object names, contents or keys. A removed member keeps what it already had; it cannot read
  what is written after the rekey.

**Frames.** `Team { id, body }` and `TeamReply { id, body }`, bodies at most 120 KiB:
requests `Status` 1, `GetLog` 2, `Append` 3, `Pending` 4, `List` 5 (paged), `Get` 6, `Put` 7,
`Delete` 8, `AppendInvite` 9 (an `Invite` entry with the invitation code the Admin's device
made, printable ASCII, at most 64 bytes; the relay keeps only its hash); replies `Status` 1, `LogPage` 2, `Appended` 3, `PendingList` 4, `Objects` 5,
`Object` 6, `Stored` 7, `Deleted` 8, `Error` 9 (typed: not authorized, stale, conflict, too
large, quota, needs rekey, blocked, pending, not active, malformed, internal, not found,
rejected by rule, bad code, throttled, no team). A `Put` must carry `version = base + 1`
(`base` 0 = new); otherwise `Conflict`, and the client keeps its text as a conflict copy.

**Relay gate.** Once the team exists, a blocked or removed key is refused at `Auth` (error 8,
*blocked*). Every other authenticated key may send `Status` and `GetLog`, and `Append` with an
admin code; anything else needs an Active member (else `Pending`). `Register` and `Send` need
the feature `REMOTE` or `SHARE_SESSION` (else error 9, *pending*, for a waiting key and *access
denied* for a member without them); the relay cannot tell the two uses apart. An Admin may
append 600 entries at once, then 10 per second, everybody else 120, then 2 per second
(`Throttled`). An `Append` beyond a non-Admin's daily log budget, or into the end of the log
kept for Admins' Block, Remove, SetRole, SetFeatures and SetSettings, gets `QuotaExceeded`
(see the relay's `[storage]` limits).

**Client sync.** A client fetches the log in pages and verifies every entry (and the pins)
before it takes it over. It writes the verified log to its cache and moves the head pin forward
every 640 pages and when a job ends, also when the job stops at its byte (64 MiB) or time limit;
the next job continues there. An entry that does not verify, a fork or another genesis keeps
nothing of that job, and after a fork below the pinned head the partial cache is deleted.

## Error handling

- Anything that fails before a peer is authenticated – an unknown or blocked device, a message
  that does not decrypt, a replay, a malformed or oversized frame, a downgrade – is dropped
  **without any answer** and never causes a dialog (`Error::is_silent` is true for every error a
  received message can cause; only `Expired`, the own keys being used up, is not). Repeated
  failures from one address are slowed down by the receiving device and by the relay.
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

Message sizes with the three-component KEM (bytes, with the 6-byte frame header; a public
identity is 60 316 bytes, of which 29 792 are the SLH-DSA signature and 23 120 the KEM key):

| Message | Size |
|---|---|
| Handshake 1 | 106 785 |
| Handshake 2 | 106 952 |
| Handshake 3 | 41 |
| Key update request / reply | 23 155 / 23 331 |
| Pairing P1 / P2 / P3 | 23 213 / 88 361 / 65 061 |

The largest fits the 128 KiB frame limit with about 24 KiB to spare, so no limit had to grow;
the relay's per-key bandwidth (default 8 MiB/s, at least one frame) carries a whole handshake in
its burst. The test `every_message_fits_the_frame_limits` keeps sizes and limits in step.

## References

- FIPS 203 (ML-KEM), FIPS 204 (ML-DSA), FIPS 205 (SLH-DSA), FIPS 180-4 (SHA-2), FIPS 202 (SHA-3)
- RFC 7748 (X25519), RFC 8032 (Ed25519), RFC 8439 (ChaCha20-Poly1305), RFC 5869 (HKDF),
  RFC 9496 (ristretto255), RFC 9266 (TLS channel binding), RFC 6479 (replay window), RFC 8446 (TLS 1.3)
- ISO/IEC 18033-2:2006/Amd 2:2026 (FrodoKEM); the FrodoKEM specification and reference
  implementation (github.com/microsoft/PQCrypto-LWEKE)
- Giacon, Heuer, Poettering: KEM Combiners, PKC 2018 (LNCS 10769)
- draft-irtf-cfrg-hybrid-kems-12 (hybrid KEM frameworks, UG combiner)
- Cremers, Dax, Medinger: Keeping Up with the KEMs, ACM CCS 2024 (binding properties)
- BSI TR-02102-1 (cryptographic mechanisms: recommendations and key lengths)
- draft-irtf-cfrg-cpace-21 (CPace)
- Vaudenay: Secure Communications over Insecure Channels Based on Short Authenticated Strings,
  CRYPTO 2005 (SAS-MCA, commit-then-reveal); RFC 6189 (ZRTP, hash commitment before the SAS)
- draft-ietf-lamps-pq-composite-sigs (composite signature binding)
- The Noise Protocol Framework, revision 34
- Angel, Dowling, Hülsing, Schwabe, Weber: Post Quantum Noise, ACM CCS 2022
- Donenfeld: WireGuard (timestamps against handshake replay), NDSS 2017
