// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: fixed plugin files. Two minisign keys (made once with `minisign -G -W`) and the
//! signatures of [`MANIFEST`] and [`WASM`] with each of them (`minisign -S -m manifest.toml
//! plugin.wasm`); archives built from them; a manifest for any wasm module.

use super::archive::{self, SignatureFiles};

pub const MANIFEST: &str = "api = 1\nname = \"demo\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"A test plugin.\"\nrights = [\"hosts\"]\n";
/// An empty WebAssembly module.
pub const WASM: &[u8] = archive::WASM_MAGIC;

pub const PUB_A: &str = "untrusted comment: minisign public key 6FCDB88B55A37CFF\nRWT/fKNVi7jNb/HsXCeRgm5M8XryAjFTMSAqCjcu0zwDviHBu70pmE91\n";
pub const KEY_A: &str = "RWT/fKNVi7jNb/HsXCeRgm5M8XryAjFTMSAqCjcu0zwDviHBu70pmE91";
const MANIFEST_SIG_A: &str = "untrusted comment: signature from minisign secret key\nRUT/fKNVi7jNbxdB0elhPqQqYGG0O2sSnwLfJGDY+SxxETFIg2Y0aaJDb76iUdNGJ9F+RZe4d7jMJRt0D+3QpyKqpqw8xNofqQY=\ntrusted comment: demo 1.0.0\nmDmEsKqysTgh625flWh6Vy1fikBXNHWG3P/dKqvbGg62Z/mflS7+qMyhnLItaxtLyfmx3E9ph7vo+MtVic08Bw==\n";
const WASM_SIG_A: &str = "untrusted comment: signature from minisign secret key\nRUT/fKNVi7jNb5rNfmN2228mA15DL+860CHEJ0Sqsvimcg2xZRxszH7Mjxe6j8uVSN34+dxmiuJIji0n/5tlGbNo5DhMIrbWtwA=\ntrusted comment: demo 1.0.0\nY0IagItfWL1zD2sqqhsOdKkEKGx+8BVaMMA3Ab4USHd6wtyRIeRhy6JagqUiQXuKz7YyFemesdl4MVR+1S/yAA==\n";

pub const PUB_B: &str = "untrusted comment: minisign public key 6354408E7EE075DA\nRWTadeB+jkBUYx1X6c0FDGUvtauBTnarDKiH+r5moRWJM92n8B5EByTK\n";
pub const KEY_B: &str = "RWTadeB+jkBUYx1X6c0FDGUvtauBTnarDKiH+r5moRWJM92n8B5EByTK";
const MANIFEST_SIG_B: &str = "untrusted comment: signature from minisign secret key\nRUTadeB+jkBUY7eN4UDuv0QQ20uoZi4mxzT9LBT+zqCJ4h/qKs7vk0XyEPMkMe1SL5tvV5w3/ftLbZEU8d6n8Dzq0AaqqydsjAo=\ntrusted comment: demo 1.0.0\nJlPW1grwFmGb6GMlDVpH72v/d5/6+uOTJZolZYVsHdDLYIWWuMN0YxZ5X4oF9sBiraNE50w7oErCkSA8lpJBBg==\n";
const WASM_SIG_B: &str = "untrusted comment: signature from minisign secret key\nRUTadeB+jkBUY/h2pKhHW39kdzMFdg1Qok/eE9DQ0Zm9R9QwEzogQ5yFDm38/WCg4K2zAqL7ZUtlU+IWRacJlTAx0VPGYHEJHw8=\ntrusted comment: demo 1.0.0\nQGcadtmKxgz8cRFOrgs51021d0eaPFCplx5IPJh+ev4Md+Kc9ic0DgICaplUlkMt4hYM3RLORrnrAWGIljdTAg==\n";

pub fn signature_a() -> SignatureFiles {
    SignatureFiles {
        public_key: PUB_A.to_owned(),
        manifest_sig: MANIFEST_SIG_A.to_owned(),
        wasm_sig: WASM_SIG_A.to_owned(),
    }
}

pub fn signature_b() -> SignatureFiles {
    SignatureFiles {
        public_key: PUB_B.to_owned(),
        manifest_sig: MANIFEST_SIG_B.to_owned(),
        wasm_sig: WASM_SIG_B.to_owned(),
    }
}

/// The demo plugin signed with `sig`.
pub fn signed(sig: &SignatureFiles) -> Vec<u8> {
    archive::write(&[
        (archive::MANIFEST, MANIFEST.as_bytes()),
        (archive::WASM, WASM),
        (archive::PUBLIC_KEY, sig.public_key.as_bytes()),
        (archive::MANIFEST_SIG, sig.manifest_sig.as_bytes()),
        (archive::WASM_SIG, sig.wasm_sig.as_bytes()),
    ])
}

/// An unsigned plugin archive.
pub fn unsigned(manifest: &str, wasm: &[u8]) -> Vec<u8> {
    archive::write(&[
        (archive::MANIFEST, manifest.as_bytes()),
        (archive::WASM, wasm),
    ])
}

/// A manifest for plugin `name` with these rights (ids) and commands (ids).
pub fn manifest(name: &str, rights: &[&str], commands: &[&str]) -> String {
    let rights: Vec<String> = rights.iter().map(|id| format!("\"{id}\"")).collect();
    let mut text = format!(
        "api = 1\nname = \"{name}\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Test plugin {name}.\"\nrights = [{}]\n",
        rights.join(", ")
    );
    for id in commands {
        text.push_str(&format!(
            "\n[[command]]\nid = \"{id}\"\ntitle = \"Command {id}\"\n"
        ));
    }
    text
}
