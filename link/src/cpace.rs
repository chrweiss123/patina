//! CPace, the balanced PAKE of draft-irtf-cfrg-cpace-21, with the recommended cipher suite
//! **CPACE-RISTR255-SHA512**: group ristretto255 (RFC 9496, curve25519-dalek), hash SHA-512,
//! initiator-responder transcript (`transcript_ir`). The implementation follows the draft's
//! definitions literally (sections 6–8.3, appendix A) and is checked against its test vectors
//! (appendix B.3).
//!
//! In Patina, CPace only *confirms* the pairing code: its output `ISK` is mixed together with
//! a hybrid post-quantum KEM secret into the pairing keys (see [`crate::pairing`]), so the
//! confidentiality of a pairing does not rest on the discrete-logarithm problem.
//!
//! curve25519-dalek 5.1 or newer: its AVX-512 backend computed wrong results on attacker-chosen
//! points up to 5.0 (RUSTSEC-2026-0620), and CPace multiplies the peer's point. The build
//! below additionally refuses to select that backend at all: dalek picks it only for the cfg
//! `curve25519_dalek_backend = "avx512"` or a target with AVX-512 IFMA and VL enabled, and both
//! are visible here as well.

#[cfg(any(
    curve25519_dalek_backend = "avx512",
    all(target_feature = "avx512ifma", target_feature = "avx512vl")
))]
compile_error!("patina-link must not be built with curve25519-dalek's AVX-512 backend");

use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use zeroize::{Zeroize, Zeroizing};

use crate::error::{Error, Result};
use crate::primitives::{random_array, sha512};

const DSI: &[u8] = b"CPaceRistretto255";
const DSI_ISK: &[u8] = b"CPaceRistretto255_ISK";
/// SHA-512's input block size (`H.s_in_bytes`).
const S_IN_BYTES: usize = 128;

/// LEB128 encoding of a length.
fn leb128(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// `prepend_len(s)`.
fn prepend_len(s: &[u8], out: &mut Vec<u8>) {
    leb128(s.len(), out);
    out.extend_from_slice(s);
}

/// `lv_cat(a0, a1, ...)`, in one exactly sized buffer (the parts include the password and the
/// shared point: a growing buffer would leave unwiped copies behind).
fn lv_cat(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|p| prepend_len_size(p)).sum());
    for p in parts {
        prepend_len(p, &mut out);
    }
    out
}

fn prepend_len_size(s: &[u8]) -> usize {
    let mut v = Vec::with_capacity(10);
    leb128(s.len(), &mut v);
    v.len() + s.len()
}

/// `generator_string(DSI, PRS, CI, sid, s_in_bytes)`.
fn generator_string(prs: &[u8], ci: &[u8], sid: &[u8]) -> Zeroizing<Vec<u8>> {
    let len_zpad = S_IN_BYTES.saturating_sub(prepend_len_size(prs) + prepend_len_size(DSI) + 1);
    let zpad = vec![0u8; len_zpad];
    Zeroizing::new(lv_cat(&[DSI, prs, &zpad, ci, sid]))
}

/// `G.calculate_generator(H, PRS, CI, sid)`: the hash of the generator string, mapped with
/// ristretto255's element derivation (RFC 9496, section 4.3.4: `from_uniform_bytes`).
fn calculate_generator(prs: &[u8], ci: &[u8], sid: &[u8]) -> RistrettoPoint {
    let mut h = sha512(&generator_string(prs, ci, sid));
    let g = RistrettoPoint::from_uniform_bytes(&h);
    h.zeroize();
    g
}

/// `G.sample_scalar()`: 32 random bytes with the bits above `group_size_bits` = 252 cleared
/// (the draft's recommended method), read little-endian.
fn sample_scalar() -> Result<Scalar> {
    let mut b = random_array::<32>()?;
    b[31] &= 0x0f;
    Ok(Scalar::from_bytes_mod_order(*b))
}

/// One party's CPace state between sending its share and receiving the other's.
pub(crate) struct CPace {
    y: Scalar,
    share: [u8; 32],
    sid: Vec<u8>,
}

impl Drop for CPace {
    fn drop(&mut self) {
        self.y.zeroize();
    }
}

impl CPace {
    /// Computes `g` and the public share `Y = y·g` for password `prs`, channel identifier
    /// `ci` and session id `sid`.
    pub(crate) fn start(prs: &[u8], ci: &[u8], sid: &[u8]) -> Result<Self> {
        Self::with_scalar(prs, ci, sid, sample_scalar()?)
    }

    fn with_scalar(prs: &[u8], ci: &[u8], sid: &[u8], y: Scalar) -> Result<Self> {
        let g = calculate_generator(prs, ci, sid);
        let share = (g * y).compress().to_bytes();
        Ok(Self {
            y,
            share,
            sid: sid.to_vec(),
        })
    }

    /// The public share to send.
    pub(crate) fn share(&self) -> &[u8; 32] {
        &self.share
    }

    /// `G.scalar_mult_vfy(y, X)`; `None` when `X` does not decode or the result is the
    /// identity (the protocol aborts then).
    fn shared_point(&self, other: &[u8; 32]) -> Option<[u8; 32]> {
        let p = CompressedRistretto(*other).decompress()?;
        let k = (p * self.y).compress();
        if k == CompressedRistretto([0u8; 32]) {
            return None;
        }
        Some(k.to_bytes())
    }

    /// The intermediate session key `ISK` (64 bytes). `initiator` says whether this party
    /// sent first (its share is `Ya`); `ad_a` / `ad_b` are the associated data of the two
    /// parties.
    pub(crate) fn finish(
        self,
        other: &[u8; 32],
        initiator: bool,
        ad_a: &[u8],
        ad_b: &[u8],
    ) -> Result<Zeroizing<[u8; 64]>> {
        let k = Zeroizing::new(
            self.shared_point(other)
                .ok_or(Error::Crypto("CPace share"))?,
        );
        let (ya, yb) = if initiator {
            (&self.share, other)
        } else {
            (other, &self.share)
        };
        // `lv_cat(DSI_ISK, sid, K) || transcript_ir(Ya, ADa, Yb, ADb)`, where
        // `transcript_ir = lv_cat(Ya, ADa) || lv_cat(Yb, ADb)`: one `lv_cat`, one buffer.
        let input = Zeroizing::new(lv_cat(&[
            DSI_ISK,
            &self.sid,
            k.as_ref(),
            ya,
            ad_a,
            yb,
            ad_b,
        ]));
        Ok(Zeroizing::new(sha512(&input)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn arr(s: &str) -> [u8; 32] {
        hex(s).try_into().unwrap()
    }

    /// draft-irtf-cfrg-cpace-21, appendix B.3 (ristretto255, SHA-512).
    #[test]
    fn draft_test_vectors() {
        let prs = b"Password";
        let ci = hex("0b415f696e69746961746f720b425f726573706f6e646572");
        let sid = hex("7e4b4791d6a8ef019b936c79fb7f2c57");
        let gs = generator_string(prs, &ci, &sid);
        assert_eq!(
            gs.as_slice(),
            &hex("11435061636552697374726574746f3235350850617373776f726464
                 00000000000000000000000000000000000000000000000000000000
                 00000000000000000000000000000000000000000000000000000000
                 00000000000000000000000000000000000000000000000000000000
                 00000000000000000000000000000000180b415f696e69746961746f
                 720b425f726573706f6e646572107e4b4791d6a8ef019b936c79fb7f
                 2c57")[..]
        );
        assert_eq!(
            sha512(&gs).to_vec(),
            hex("da6d3ddc8802fca9058755ffd3ebde08a9c2c74945901a258482a288
                 b6663af06bf645c93cd1c51512307199c80e84908916d983b34af772
                 05f90851a657ee27")
        );
        let g = calculate_generator(prs, &ci, &sid);
        assert_eq!(
            g.compress().to_bytes(),
            arr("222b6b195fe84b1652badb6f6a3ae3d24341e7306967f0b8115b40d5698c7e56")
        );
        let ya = Scalar::from_bytes_mod_order(arr(
            "da3d23700a9e5699258aef94dc060dfda5ebb61f02a5ea77fad53f4ff0976d08",
        ));
        let yb = Scalar::from_bytes_mod_order(arr(
            "d2316b454718c35362d83d69df6320f38578ed5984651435e2949762d900b80d",
        ));
        let a = CPace::with_scalar(prs, &ci, &sid, ya).unwrap();
        let b = CPace::with_scalar(prs, &ci, &sid, yb).unwrap();
        assert_eq!(
            a.share(),
            &arr("d6bac480f2c386c394efc7c47adb9925dcd2630b64f240c50f8d0eec482b9157")
        );
        assert_eq!(
            b.share(),
            &arr("3ea7e0b19560d7c0b0f5734f63b955286dfa8232b5ebe63324e2d9e7433f7258")
        );
        let k = arr("80b69a8a76457ab6a4d7f887a4bf6b55a2f80ac19c333f917a05fc9887c8b40f");
        assert_eq!(a.shared_point(b.share()), Some(k));
        assert_eq!(b.shared_point(a.share()), Some(k));
        let isk = hex("b69effbf61b51d56401c0f65601abe428de8206feaaf0e32198896dc
             ae7b35cd2b38950a39dfd5d4a79164614c2984f7daa460b588c1e80c
             3fa2068af7900447");
        let (a_share, b_share) = (*a.share(), *b.share());
        assert_eq!(
            a.finish(&b_share, true, b"ADa", b"ADb").unwrap().to_vec(),
            isk
        );
        assert_eq!(
            b.finish(&a_share, false, b"ADa", b"ADb").unwrap().to_vec(),
            isk
        );
    }

    /// Appendix B.3.10 / B.3.11: scalar_mult_vfy with valid and invalid points.
    #[test]
    fn draft_scalar_mult_vectors() {
        let s = Scalar::from_bytes_mod_order(arr(
            "7cd0e075fa7955ba52c02759a6c90dbbfc10e6d40aea8d283e407d88cf538a05",
        ));
        let c = CPace {
            y: s,
            share: [0; 32],
            sid: vec![],
        };
        assert_eq!(
            c.shared_point(&arr(
                "2c3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c"
            )),
            Some(arr(
                "7c13645fe790a468f62c39beb7388e541d8405d1ade69d1778c5fe3e7f6b600e"
            ))
        );
        assert_eq!(
            c.shared_point(&arr(
                "2b3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c"
            )),
            None
        );
        assert_eq!(c.shared_point(&[0; 32]), None);
    }

    /// `lv_cat` writes into one exactly sized buffer: its inputs include the password and the
    /// shared point, and a growing buffer would leave unwiped copies behind.
    #[test]
    fn lv_cat_allocates_once() {
        let v = lv_cat(&[b"a", &[1u8; 200], b"xyz", &[2u8; 32]]);
        assert_eq!(v.capacity(), v.len());
    }

    #[test]
    fn leb128_lengths() {
        let mut v = Vec::new();
        leb128(127, &mut v);
        leb128(128, &mut v);
        leb128(300, &mut v);
        assert_eq!(v, [0x7f, 0x80, 0x01, 0xac, 0x02]);
    }

    #[test]
    fn different_passwords_give_different_keys() {
        let a = CPace::start(b"1234", b"ci", b"sid").unwrap();
        let b = CPace::start(b"1235", b"ci", b"sid").unwrap();
        let (sa, sb) = (*a.share(), *b.share());
        assert_ne!(
            *a.finish(&sb, true, b"", b"").unwrap(),
            *b.finish(&sa, false, b"", b"").unwrap()
        );
    }
}
