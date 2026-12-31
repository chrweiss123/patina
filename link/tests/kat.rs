//! Known-answer tests with official test vectors for every algorithm of the protocol.
//!
//! The vectors are small subsets of the official files, see `kat/README.md` for the sources:
//! NIST ACVP (ML-KEM-1024, ML-DSA-87, SLH-DSA-SHA2-256s), the KAT files of the FrodoKEM team
//! (FrodoKEM-1344-SHAKE), RFC 7748 (X25519), RFC 8032
//! (Ed25519), RFC 8439 (ChaCha20-Poly1305), Wycheproof (HKDF-SHA-512), the FIPS 180-4 / 202
//! examples (SHA-512, SHA3-256, SHAKE256). CPace is checked against its draft's vectors in
//! the crate's unit tests (`cpace.rs`). Large expected outputs (keys, signatures) are stored as
//! their SHA-256 to keep the files small.

use serde_json::Value;

fn hex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn arr<const N: usize>(s: &str) -> [u8; N] {
    hex(s).try_into().unwrap()
}

fn sha256_hex(data: &[u8]) -> String {
    libcrux_sha2::sha256(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn load(name: &str) -> Value {
    let path = format!("{}/tests/kat/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("field {k}"))
}

fn cases<'a>(file: &'a Value, group: &str) -> &'a Vec<Value> {
    let c = file[group].as_array().unwrap();
    assert!(!c.is_empty(), "{group} has no cases");
    c
}

#[test]
fn mlkem1024_acvp() {
    use libcrux_ml_kem::mlkem1024 as k;
    let f = load("mlkem1024.json");
    for c in cases(&f, "mlkem1024_keygen") {
        let mut seed = [0u8; 64];
        seed[..32].copy_from_slice(&hex(s(c, "d")));
        seed[32..].copy_from_slice(&hex(s(c, "z")));
        let kp = k::generate_key_pair(seed);
        assert_eq!(
            sha256_hex(kp.pk()),
            s(c, "ek_sha256"),
            "keyGen tcId {}",
            c["tcId"]
        );
        assert_eq!(
            sha256_hex(kp.sk()),
            s(c, "dk_sha256"),
            "keyGen tcId {}",
            c["tcId"]
        );
    }
    for c in cases(&f, "mlkem1024_encap") {
        let ek = k::MlKem1024PublicKey::from(arr::<1568>(s(c, "ek")));
        assert!(k::validate_public_key(&ek));
        let (ct, ss) = k::encapsulate(&ek, arr(s(c, "m")));
        assert_eq!(
            sha256_hex(ct.as_slice()),
            s(c, "c_sha256"),
            "encap tcId {}",
            c["tcId"]
        );
        assert_eq!(ss.to_vec(), hex(s(c, "k")), "encap tcId {}", c["tcId"]);
    }
    for c in cases(&f, "mlkem1024_decap") {
        let dk = k::MlKem1024PrivateKey::from(arr::<3168>(s(c, "dk")));
        let ct = k::MlKem1024Ciphertext::from(arr::<1568>(s(c, "c")));
        // Valid and modified ciphertexts alike: implicit rejection gives the listed key.
        assert_eq!(
            k::decapsulate(&dk, &ct).to_vec(),
            hex(s(c, "k")),
            "decap tcId {} ({})",
            c["tcId"],
            s(c, "reason")
        );
    }
    for c in cases(&f, "mlkem1024_ek_check") {
        let ek = k::MlKem1024PublicKey::from(arr::<1568>(s(c, "ek")));
        let pass = c["testPassed"].as_bool().unwrap();
        assert_eq!(
            k::validate_public_key(&ek),
            pass,
            "ek check tcId {}",
            c["tcId"]
        );
        // Our hybrid key parser applies the same check.
        let mut hybrid = hex(s(c, "ek"));
        hybrid.extend_from_slice(&[0u8; patina_link::kem::FRODO_EK_LEN]);
        hybrid.extend_from_slice(&[9u8; 32]);
        assert_eq!(
            patina_link::kem::KemPublicKey::from_bytes(&hybrid).is_ok(),
            pass,
            "hybrid ek check tcId {}",
            c["tcId"]
        );
    }
}

#[test]
fn mldsa87_acvp() {
    use libcrux_ml_dsa::ml_dsa_87 as d;
    let f = load("mldsa87.json");
    for c in cases(&f, "mldsa87_keygen") {
        let kp = d::generate_key_pair(arr(s(c, "seed")));
        assert_eq!(
            sha256_hex(kp.verification_key.as_slice()),
            s(c, "pk_sha256"),
            "keyGen tcId {}",
            c["tcId"]
        );
        assert_eq!(
            sha256_hex(kp.signing_key.as_slice()),
            s(c, "sk_sha256"),
            "keyGen tcId {}",
            c["tcId"]
        );
    }
    for c in cases(&f, "mldsa87_siggen") {
        let sk = d::MLDSA87SigningKey::new(arr(s(c, "sk")));
        let sig = d::sign(
            &sk,
            &hex(s(c, "message")),
            &hex(s(c, "context")),
            arr(s(c, "rnd")),
        )
        .unwrap();
        assert_eq!(
            sha256_hex(sig.as_slice()),
            s(c, "signature_sha256"),
            "sigGen tcId {}",
            c["tcId"]
        );
    }
    for c in cases(&f, "mldsa87_sigver") {
        let pk = d::MLDSA87VerificationKey::new(arr(s(c, "pk")));
        let sig = hex(s(c, "signature"));
        let ok = <[u8; 4627]>::try_from(sig.as_slice())
            .map(|a| {
                d::verify(
                    &pk,
                    &hex(s(c, "message")),
                    &hex(s(c, "context")),
                    &d::MLDSA87Signature::new(a),
                )
                .is_ok()
            })
            .unwrap_or(false);
        assert_eq!(
            ok,
            c["testPassed"].as_bool().unwrap(),
            "sigVer tcId {} ({})",
            c["tcId"],
            s(c, "reason")
        );
    }
}

#[test]
fn slhdsa_sha2_256s_acvp() {
    use slh_dsa::{Sha2_256s, Signature, SigningKey, VerifyingKey};
    let f = load("slhdsa256s.json");
    for c in cases(&f, "slhdsa256s_keygen") {
        let sk = SigningKey::<Sha2_256s>::slh_keygen_internal(
            &hex(s(c, "skSeed")),
            &hex(s(c, "skPrf")),
            &hex(s(c, "pkSeed")),
        );
        assert_eq!(
            sk.to_bytes().to_vec(),
            hex(s(c, "sk")),
            "keyGen tcId {}",
            c["tcId"]
        );
        assert_eq!(
            sk.as_ref().to_bytes().to_vec(),
            hex(s(c, "pk")),
            "keyGen tcId {}",
            c["tcId"]
        );
    }
    for c in cases(&f, "slhdsa256s_siggen") {
        let sk = SigningKey::<Sha2_256s>::try_from(hex(s(c, "sk")).as_slice()).unwrap();
        let rnd = hex(s(c, "additionalRandomness"));
        let opt = (!c["deterministic"].as_bool().unwrap()).then_some(rnd.as_slice());
        let sig = sk
            .try_sign_with_context(&hex(s(c, "message")), &hex(s(c, "context")), opt)
            .unwrap();
        assert_eq!(
            sha256_hex(&sig.to_bytes()),
            s(c, "signature_sha256"),
            "sigGen tcId {}",
            c["tcId"]
        );
    }
    for c in cases(&f, "slhdsa256s_sigver") {
        let pass = c["testPassed"].as_bool().unwrap();
        let vk = VerifyingKey::<Sha2_256s>::try_from(hex(s(c, "pk")).as_slice()).unwrap();
        let sig = hex(s(c, "signature"));
        let ok = Signature::<Sha2_256s>::try_from(sig.as_slice())
            .map(|sig| {
                vk.try_verify_with_context(&hex(s(c, "message")), &hex(s(c, "context")), &sig)
                    .is_ok()
            })
            .unwrap_or(false);
        assert_eq!(ok, pass, "sigVer tcId {} ({})", c["tcId"], s(c, "reason"));
        // The same through the crate's root key type.
        let root = patina_link::sign::RootVerifyingKey::from_bytes(&hex(s(c, "pk"))).unwrap();
        let ok = patina_link::sign::RootSignature::from_bytes(&sig)
            .map(|sig| {
                root.verify(&hex(s(c, "context")), &hex(s(c, "message")), &sig)
                    .is_ok()
            })
            .unwrap_or(false);
        assert_eq!(ok, pass, "root key sigVer tcId {}", c["tcId"]);
    }
}

#[test]
fn x25519_rfc7748() {
    let f = load("rfc.json");
    let x = &f["rfc7748_x25519"];
    for c in x["scalar_mult"].as_array().unwrap() {
        assert_eq!(
            patina_link::kem::x25519(&arr(s(c, "scalar")), &arr(s(c, "u")))
                .unwrap()
                .to_vec(),
            hex(s(c, "out"))
        );
    }
    // Section 5.2, iterated: k = X25519(k, u), u = old k, starting with k = u = 9.
    let mut k = [0u8; 32];
    k[0] = 9;
    let mut u = k;
    for i in 1..=1000 {
        let next = patina_link::kem::x25519(&k, &u).unwrap();
        u = k;
        k = next;
        if i == 1 {
            assert_eq!(k.to_vec(), hex(s(x, "iterated_1")));
        }
    }
    assert_eq!(k.to_vec(), hex(s(x, "iterated_1000")));
    // Section 6.1, Diffie-Hellman.
    let dh = &x["dh"];
    let mut nine = [0u8; 32];
    nine[0] = 9;
    let a = arr(s(dh, "a"));
    let b = arr(s(dh, "b"));
    assert_eq!(
        patina_link::kem::x25519(&a, &nine).unwrap().to_vec(),
        hex(s(dh, "A"))
    );
    assert_eq!(
        patina_link::kem::x25519(&b, &nine).unwrap().to_vec(),
        hex(s(dh, "B"))
    );
    assert_eq!(
        patina_link::kem::x25519(&a, &arr(s(dh, "B")))
            .unwrap()
            .to_vec(),
        hex(s(dh, "K"))
    );
    assert_eq!(
        patina_link::kem::x25519(&b, &arr(s(dh, "A")))
            .unwrap()
            .to_vec(),
        hex(s(dh, "K"))
    );
}

#[test]
fn ed25519_rfc8032() {
    let f = load("rfc.json");
    for c in f["rfc8032_ed25519"].as_array().unwrap() {
        let sk: [u8; 32] = arr(s(c, "secret"));
        let mut pk = [0u8; 32];
        libcrux_ed25519::secret_to_public(&mut pk, &sk);
        assert_eq!(pk.to_vec(), hex(s(c, "public")), "{}", s(c, "name"));
        let msg = hex(s(c, "message"));
        let sig = libcrux_ed25519::sign(&msg, &sk).unwrap();
        assert_eq!(sig.to_vec(), hex(s(c, "signature")), "{}", s(c, "name"));
        libcrux_ed25519::verify(&msg, &pk, &sig).unwrap();
        let mut bad = sig;
        bad[0] ^= 1;
        assert!(libcrux_ed25519::verify(&msg, &pk, &bad).is_err());
    }
}

#[test]
fn chacha20poly1305_rfc8439() {
    let f = load("rfc.json");
    let v = &f["rfc8439_2_8_2"];
    let ct = patina_link::kat::seal(
        &arr(s(v, "key")),
        &arr(s(v, "nonce")),
        &hex(s(v, "aad")),
        &hex(s(v, "plaintext")),
    )
    .unwrap();
    let mut expected = hex(s(v, "ciphertext"));
    expected.extend_from_slice(&hex(s(v, "tag")));
    assert_eq!(ct, expected);
    let w = &f["rfc8439_a_5"];
    let mut ct = hex(s(w, "ciphertext"));
    ct.extend_from_slice(&hex(s(w, "tag")));
    let pt = patina_link::kat::open(
        &arr(s(w, "key")),
        &arr(s(w, "nonce")),
        &hex(s(w, "aad")),
        &ct,
    )
    .unwrap();
    assert_eq!(pt, hex(s(w, "plaintext")));
    let last = ct.len() - 1;
    ct[last] ^= 1;
    assert!(patina_link::kat::open(
        &arr(s(w, "key")),
        &arr(s(w, "nonce")),
        &hex(s(w, "aad")),
        &ct
    )
    .is_err());
}

#[test]
fn hkdf_sha512_wycheproof() {
    let f = load("hkdf_sha512_wycheproof.json");
    for c in cases(&f, "hkdf_sha512") {
        let prk = patina_link::kat::hkdf_extract(&hex(s(c, "salt")), &hex(s(c, "ikm")));
        let mut okm = vec![0u8; c["size"].as_u64().unwrap() as usize];
        patina_link::kat::hkdf_expand(&prk, &hex(s(c, "info")), &mut okm);
        assert_eq!(
            okm,
            hex(s(c, "okm")),
            "tcId {} ({})",
            c["tcId"],
            s(c, "comment")
        );
    }
}

#[test]
fn hashes_fips_examples() {
    let f = load("rfc.json");
    let h = &f["fips_hash_examples"];
    assert_eq!(
        patina_link::kat::sha512(b"abc").to_vec(),
        hex(s(h, "sha512_abc"))
    );
    assert_eq!(
        patina_link::kat::sha3_256(b"abc").to_vec(),
        hex(s(h, "sha3_256_abc"))
    );
    assert_eq!(
        patina_link::kat::sha3_256(b"").to_vec(),
        hex(s(h, "sha3_256_empty"))
    );
    assert_eq!(
        libcrux_sha3::shake256::<64>(b"").to_vec(),
        hex(s(h, "shake256_empty_64"))
    );
    assert_eq!(
        libcrux_sha3::shake256::<96>(b"abc").to_vec(),
        hex(s(h, "shake256_abc_96"))
    );
    // The Ed25519 vector "SHA(abc)" of RFC 8032 signs exactly this digest.
    let ed = &f["rfc8032_ed25519"][3];
    assert_eq!(s(ed, "message"), s(h, "sha512_abc"));
}

/// The NIST AES-256 CTR-DRBG of the NIST PQC KAT generator (`rng.c`, without personalisation
/// string): it turns the 48-byte seed of a KAT record into the randomness of key generation
/// (first call) and encapsulation (second call).
struct NistDrbg {
    key: [u8; 32],
    v: [u8; 16],
}

impl NistDrbg {
    fn new(seed: &[u8]) -> Self {
        let mut d = Self {
            key: [0; 32],
            v: [0; 16],
        };
        d.update(Some(seed));
        d
    }

    fn block(&mut self) -> [u8; 16] {
        use aes::cipher::{BlockCipherEncrypt, KeyInit};
        for b in self.v.iter_mut().rev() {
            *b = b.wrapping_add(1);
            if *b != 0 {
                break;
            }
        }
        let cipher = aes::Aes256::new(&self.key.into());
        let mut block = aes::Block::from(self.v);
        cipher.encrypt_block(&mut block);
        block.into()
    }

    fn update(&mut self, data: Option<&[u8]>) {
        let mut temp = [0u8; 48];
        for chunk in temp.chunks_mut(16) {
            chunk.copy_from_slice(&self.block());
        }
        if let Some(data) = data {
            for (t, d) in temp.iter_mut().zip(data) {
                *t ^= d;
            }
        }
        self.key.copy_from_slice(&temp[..32]);
        self.v.copy_from_slice(&temp[32..]);
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 16);
        while out.len() < n {
            out.extend_from_slice(&self.block());
        }
        out.truncate(n);
        self.update(None);
        out
    }
}

/// FrodoKEM-1344-SHAKE (salted, ISO/IEC 18033-2 Amd 2) against the official KAT file of the
/// FrodoKEM team: key generation, encapsulation and decapsulation through the crate, the
/// official secret key and implicit rejection, and the same values through the hybrid key
/// parser and encapsulation of `kem.rs`.
#[test]
fn frodokem1344shake_official_kat() {
    use frodo_kem::dynamic::{Algorithm, Ciphertext, DecryptionKey, EncryptionKey};
    use frodo_kem::{Decapsulate, Decapsulator, FrodoKem1344Shake, KeyExport, KeyInit};
    use patina_link::kem::{
        KemCiphertext, KemPublicKey, KemSecretKey, FRODO_CT_LEN, FRODO_EK_LEN,
        KEM_ENCAPS_RANDOMNESS_LEN, MLKEM_CT_LEN, MLKEM_EK_LEN,
    };
    type Dk = frodo_kem::DecapsulationKey<FrodoKem1344Shake>;
    let alg = Algorithm::FrodoKem1344Shake;
    let other = KemSecretKey::from_seed(&[0x24u8; 32]).public_key();
    let f = load("frodokem1344shake.json");
    for c in cases(&f, "frodokem1344shake") {
        let id = &c["count"];
        let mut drbg = NistDrbg::new(&hex(s(c, "seed")));
        let keygen = drbg.bytes(112);
        let encaps = drbg.bytes(32 + 64);
        let dk = Dk::new(&frodo_kem::Key::<Dk>::try_from(keygen.as_slice()).unwrap());
        let ek = dk.encapsulation_key().to_bytes();
        assert_eq!(sha256_hex(&ek), s(c, "pk_sha256"), "pk count {id}");
        let (ct, ss) = EncryptionKey::from_bytes(alg, ek.as_slice())
            .unwrap()
            .encapsulate(&encaps[..32], &encaps[32..])
            .unwrap();
        assert_eq!(sha256_hex(ct.value()), s(c, "ct_sha256"), "ct count {id}");
        assert_eq!(ss.value(), hex(s(c, "ss")).as_slice(), "ss count {id}");
        let ct_typed = frodo_kem::Ciphertext::<FrodoKem1344Shake>::try_from(ct.value()).unwrap();
        assert_eq!(
            dk.decapsulate(&ct_typed).as_slice(),
            ss.value(),
            "decaps count {id}"
        );

        if let Some(sk) = c["sk"].as_str() {
            // The official secret key `s || pk || S^T || pkh`: its parts and its decapsulation.
            let sk = hex(sk);
            assert_eq!(sha256_hex(&sk), s(c, "sk_sha256"));
            assert_eq!(&sk[..32], &keygen[..32]);
            assert_eq!(&sk[32..32 + FRODO_EK_LEN], ek.as_slice());
            let sk = DecryptionKey::from_bytes(alg, &sk).unwrap();
            assert_eq!(sk.decapsulate(&ct).unwrap().value(), ss.value());
            // Implicit rejection: a changed ciphertext gives SHAKE256(ct' || s).
            for at in [0, FRODO_CT_LEN - 65, FRODO_CT_LEN - 1] {
                let mut bad = ct.value().to_vec();
                bad[at] ^= 1;
                let expected = libcrux_sha3::shake256::<32>(&[&bad[..], &keygen[..32]].concat());
                let bad = Ciphertext::from_bytes(alg, &bad).unwrap();
                assert_eq!(sk.decapsulate(&bad).unwrap().value(), expected, "byte {at}");
            }
        }

        // Through the hybrid encoding: the official key is accepted in the FrodoKEM slot, the
        // hybrid encapsulation with the official randomness gives the official ciphertext
        // there, and a hybrid key or ciphertext without the whole FrodoKEM part is refused.
        let mut hybrid = other.as_bytes().to_vec();
        hybrid[MLKEM_EK_LEN..MLKEM_EK_LEN + FRODO_EK_LEN].copy_from_slice(&ek);
        let hybrid_ek = KemPublicKey::from_bytes(&hybrid).unwrap();
        let mut r = [0x5au8; KEM_ENCAPS_RANDOMNESS_LEN];
        r[32..128].copy_from_slice(&encaps);
        let (hybrid_ct, _) = hybrid_ek.encapsulate_derand(&r).unwrap();
        let ct_f = &hybrid_ct.as_bytes()[MLKEM_CT_LEN..MLKEM_CT_LEN + FRODO_CT_LEN];
        assert_eq!(sha256_hex(ct_f), s(c, "ct_sha256"), "hybrid ct count {id}");
        let mut cut = hybrid.clone();
        cut.drain(MLKEM_EK_LEN..MLKEM_EK_LEN + FRODO_EK_LEN);
        assert!(KemPublicKey::from_bytes(&cut).is_err());
        assert!(KemPublicKey::from_bytes(&hybrid[..hybrid.len() - 1]).is_err());
        let ct_bytes = hybrid_ct.as_bytes();
        assert!(KemCiphertext::from_bytes(&ct_bytes[..ct_bytes.len() - 1]).is_err());
    }
}

/// The hybrid KEM combiner recomputed from its components: the n-component combiner of
/// Giacon–Heuer–Poettering (PKC 2018) with SHA3-256, over every shared secret, ciphertext and
/// public key, with the instantiation of `kem.rs`; and a pinned regression value of the whole
/// KEM.
#[test]
fn hybrid_kem_matches_the_three_component_combiner() {
    use frodo_kem::{Decapsulate, Decapsulator, FrodoKem1344Shake, KeyExport, KeyInit};
    use libcrux_ml_kem::mlkem1024 as k;
    use patina_link::kem::{KemSecretKey, KEM_ENCAPS_RANDOMNESS_LEN, KEM_SEED_LEN};
    type Dk = frodo_kem::DecapsulationKey<FrodoKem1344Shake>;
    let seed = [0x42u8; KEM_SEED_LEN];
    let randomness = [0x17u8; KEM_ENCAPS_RANDOMNESS_LEN];
    let sk = KemSecretKey::from_seed(&seed);
    let ek = sk.public_key();
    let (ct, ss) = ek.encapsulate_derand(&randomness).unwrap();
    let mut nine = [0u8; 32];
    nine[0] = 9;

    // expandDecapsKey with PRG = SHAKE256(seed, 208): ML-KEM (64), FrodoKEM (112), X25519 (32).
    let full = libcrux_sha3::shake256::<208>(&seed);
    let kp = k::generate_key_pair(full[..64].try_into().unwrap());
    let dk_f = Dk::new(&frodo_kem::Key::<Dk>::try_from(&full[64..176]).unwrap());
    let ek_f = dk_f.encapsulation_key().to_bytes();
    let dk_x: [u8; 32] = full[176..].try_into().unwrap();
    let ek_x = patina_link::kem::x25519(&dk_x, &nine).unwrap();
    let ek_all = [kp.pk().as_slice(), ek_f.as_slice(), &ek_x].concat();
    assert_eq!(ek.as_bytes().as_slice(), ek_all.as_slice());

    // Encapsulation of each component with its part of the randomness.
    let (ct_m, ss_m) = k::encapsulate(kp.public_key(), randomness[..32].try_into().unwrap());
    let (ct_f, ss_f) = frodo_kem::dynamic::EncryptionKey::from_bytes(
        frodo_kem::dynamic::Algorithm::FrodoKem1344Shake,
        ek_f.as_slice(),
    )
    .unwrap()
    .encapsulate(&randomness[32..64], &randomness[64..128])
    .unwrap();
    let sk_e: [u8; 32] = randomness[128..].try_into().unwrap();
    let ct_x = patina_link::kem::x25519(&sk_e, &nine).unwrap();
    let ss_x = patina_link::kem::x25519(&sk_e, &ek_x).unwrap();
    let ct_all = [ct_m.as_slice(), ct_f.value(), &ct_x].concat();
    assert_eq!(ct.as_bytes().as_slice(), ct_all.as_slice());
    let ct_f_typed = frodo_kem::Ciphertext::<FrodoKem1344Shake>::try_from(ct_f.value()).unwrap();
    assert_eq!(dk_f.decapsulate(&ct_f_typed).as_slice(), ss_f.value());

    // ss = SHA3-256(ss_M || ss_F || ss_X || ct_M || ct_F || ct_X || ek_M || ek_F || ek_X || Label).
    let mut input = Vec::new();
    input.extend_from_slice(&ss_m);
    input.extend_from_slice(ss_f.value());
    input.extend_from_slice(&ss_x);
    input.extend_from_slice(&ct_all);
    input.extend_from_slice(&ek_all);
    input.extend_from_slice(b"PatinaLink-MLKEM1024-FrodoKEM1344-X25519");
    assert_eq!(*ss, libcrux_sha3::sha256(&input));
    assert_eq!(*sk.decapsulate(&ct).unwrap(), *ss);
    // Pinned value: any change of the KEM's output is a protocol change.
    assert_eq!(sha256_hex(&*ss), HYBRID_KEM_REGRESSION);
}

const HYBRID_KEM_REGRESSION: &str =
    "f110a50bd6c9b141bf632709a8fe1ae565463c8dd0095833a37390a7f22d41dd";

/// The hybrid signature recomputed from its components: both halves sign
/// `M' = Prefix || Label || len(ctx) || ctx || SHA-512(M)` (draft-ietf-lamps-pq-composite-sigs
/// shape, written out here independently of `sign.rs`). Ed25519 is deterministic, so its half
/// must match exactly; ML-DSA-87 signs hedged, so its half must verify with the label as the
/// FIPS 204 context. Pinned values: any change of the keys or of the Ed25519 half is a
/// protocol change.
#[test]
fn hybrid_signature_matches_the_composite_construction() {
    use libcrux_ml_dsa::ml_dsa_87 as d;
    use patina_link::sign::{SigningKey, HYBRID_SEED_LEN};
    let seed = [0x5au8; HYBRID_SEED_LEN];
    let sk = SigningKey::from_seed(&seed);
    let vk = sk.verifying_key();
    let (ctx, msg) = (b"kat-context".as_slice(), b"kat message".as_slice());
    let sig = sk.sign(ctx, msg).unwrap();

    let label = b"PATINA-MLDSA87-Ed25519-SHA512";
    let mut m = b"CompositeAlgorithmSignatures2025".to_vec();
    m.extend_from_slice(label);
    m.push(u8::try_from(ctx.len()).unwrap());
    m.extend_from_slice(ctx);
    m.extend_from_slice(&libcrux_sha2::sha512(msg));

    let mut ed_pk = [0u8; 32];
    libcrux_ed25519::secret_to_public(&mut ed_pk, &seed[..32].try_into().unwrap());
    assert_eq!(&vk.as_bytes()[..32], ed_pk.as_slice());
    let kp = d::generate_key_pair(seed[32..].try_into().unwrap());
    assert_eq!(&vk.as_bytes()[32..], kp.verification_key.as_slice());
    let ed_sig = libcrux_ed25519::sign(&m, &seed[..32].try_into().unwrap()).unwrap();
    assert_eq!(&sig.as_bytes()[..64], ed_sig.as_slice());
    let ml_sig = d::MLDSA87Signature::new(sig.as_bytes()[64..].try_into().unwrap());
    d::verify(&kp.verification_key, &m, label, &ml_sig).unwrap();
    // Not valid as a plain ML-DSA signature over the message or with another context.
    assert!(d::verify(&kp.verification_key, msg, label, &ml_sig).is_err());
    assert!(d::verify(&kp.verification_key, &m, b"", &ml_sig).is_err());

    assert_eq!(sha256_hex(vk.as_bytes()), HYBRID_VK_REGRESSION);
    assert_eq!(sha256_hex(&sig.as_bytes()[..64]), HYBRID_ED_SIG_REGRESSION);
}

const HYBRID_VK_REGRESSION: &str =
    "cfd0a6e2ce69cddc1f7f393c2527110148cd869b1355fd914313a48e335bb838";
const HYBRID_ED_SIG_REGRESSION: &str =
    "e6db93d75c0203a4b957b117ed85c06f1ecd90aba41794bffa1ebda876368b32";
