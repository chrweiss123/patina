// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: fixed plugin files. Two minisign keys (made once with `minisign -G -W`) and the
//! signatures of [`MANIFEST`] and [`WASM`] with each of them, made as `examples/plugins/pack.sh`
//! makes them (the module's trusted comment names the manifest's signature, see
//! `trust::verify`); a second version signed with key A; archives built from them; a manifest
//! for any wasm module.

use super::archive::{self, SignatureFiles};

pub const MANIFEST: &str = "api = 1\nname = \"demo\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"A test plugin.\"\nrights = [\"hosts\"]\n";
/// An empty WebAssembly module.
pub const WASM: &[u8] = archive::WASM_MAGIC;

pub const PUB_A: &str = "untrusted comment: minisign public key 6FCDB88B55A37CFF\nRWT/fKNVi7jNb/HsXCeRgm5M8XryAjFTMSAqCjcu0zwDviHBu70pmE91\n";
pub const KEY_A: &str = "RWT/fKNVi7jNb/HsXCeRgm5M8XryAjFTMSAqCjcu0zwDviHBu70pmE91";
const MANIFEST_SIG_A: &str = "untrusted comment: signature from minisign secret key\nRUT/fKNVi7jNbxdB0elhPqQqYGG0O2sSnwLfJGDY+SxxETFIg2Y0aaJDb76iUdNGJ9F+RZe4d7jMJRt0D+3QpyKqpqw8xNofqQY=\ntrusted comment: patina-plugin manifest.toml\nsWuPMIWRiCOZC7UbN8kvqfrigcFsMM5CNs3OwdYTh2+oKRA4EBWLJLaEesP74Um6A4kpb0y+2j8/EN027Y/dCg==\n";
const WASM_SIG_A: &str = "untrusted comment: signature from minisign secret key\nRUT/fKNVi7jNb5rNfmN2228mA15DL+860CHEJ0Sqsvimcg2xZRxszH7Mjxe6j8uVSN34+dxmiuJIji0n/5tlGbNo5DhMIrbWtwA=\ntrusted comment: patina-plugin manifest RUT/fKNVi7jNbxdB0elhPqQqYGG0O2sSnwLfJGDY+SxxETFIg2Y0aaJDb76iUdNGJ9F+RZe4d7jMJRt0D+3QpyKqpqw8xNofqQY=\nRCJwQ5fTN19+qQ6EUPv+TdR8jNJUffv5jv0QohOv5GJpGtZy7vPBIhmaDg7yH7b8G1RFMvHLPQxtz/V4SIuYCw==\n";

pub const PUB_B: &str = "untrusted comment: minisign public key 6354408E7EE075DA\nRWTadeB+jkBUYx1X6c0FDGUvtauBTnarDKiH+r5moRWJM92n8B5EByTK\n";
pub const KEY_B: &str = "RWTadeB+jkBUYx1X6c0FDGUvtauBTnarDKiH+r5moRWJM92n8B5EByTK";
const MANIFEST_SIG_B: &str = "untrusted comment: signature from minisign secret key\nRUTadeB+jkBUY7eN4UDuv0QQ20uoZi4mxzT9LBT+zqCJ4h/qKs7vk0XyEPMkMe1SL5tvV5w3/ftLbZEU8d6n8Dzq0AaqqydsjAo=\ntrusted comment: patina-plugin manifest.toml\nN8db8xOuKYHZbkp/VYco/1zUt3TjXRbt3meddeaN9plQeoUQb5HYUOVwq60EOzmk0FHQWGyl60d4cibRsQJYAw==\n";
const WASM_SIG_B: &str = "untrusted comment: signature from minisign secret key\nRUTadeB+jkBUY/h2pKhHW39kdzMFdg1Qok/eE9DQ0Zm9R9QwEzogQ5yFDm38/WCg4K2zAqL7ZUtlU+IWRacJlTAx0VPGYHEJHw8=\ntrusted comment: patina-plugin manifest RUTadeB+jkBUY7eN4UDuv0QQ20uoZi4mxzT9LBT+zqCJ4h/qKs7vk0XyEPMkMe1SL5tvV5w3/ftLbZEU8d6n8Dzq0AaqqydsjAo=\n7x+zchFdOBkmNpd8pgf+DvmxlBXDsBuKlKpdp+dr8my4XnZCzqkvudyEr62J2Nfqwwr1Vq81BxmNepDNinvKCA==\n";

/// Version 1.0.1 of the demo plugin (another module: an empty one with a custom section), signed
/// with key A.
pub const MANIFEST_V2: &str = "api = 1\nname = \"demo\"\nversion = \"1.0.1\"\nauthor = \"Test\"\ndescription = \"A test plugin.\"\nrights = [\"hosts\"]\n";
pub const WASM_V2: &[u8] = b"\0asm\x01\0\0\0\0\x02\x01x";
const MANIFEST_SIG_A2: &str = "untrusted comment: signature from minisign secret key\nRUT/fKNVi7jNbx1BwLS3IbsoBhCStMCX670OJbEBacOUTXbk9VNqucauQy/KJtj7+mI8ctUJpS8KWXeBhU1WEi9HGaTgZmxyzQI=\ntrusted comment: patina-plugin manifest.toml\njo0q6mKYBqrjEnM/2zovQhtGOnnNcg6ktQ86pQJmkVXOxi6rm0vJiOrW1jl0yMNQF04BQeUALGq8FzW9LZhUDg==\n";
const WASM_SIG_A2: &str = "untrusted comment: signature from minisign secret key\nRUT/fKNVi7jNb1z4UbrNbfTeYO6iGL2ESp0k1ZwQBiCOZ3QVfjUfPDuFSawi0eISak/YkdgjTazGdwoq67j6YKpyipSuD/XCvwY=\ntrusted comment: patina-plugin manifest RUT/fKNVi7jNbx1BwLS3IbsoBhCStMCX670OJbEBacOUTXbk9VNqucauQy/KJtj7+mI8ctUJpS8KWXeBhU1WEi9HGaTgZmxyzQI=\nm+kjyG/RL2CU3sHiLNzt3l5/OpJ8o7xHXWaEGJafh2dllmXiGwqniWl0LQxrQL2x2M5gy0yOEhxYaAtgaqZdBg==\n";

/// The signatures of version 1.0.1 with key A.
pub fn signature_a2() -> SignatureFiles {
    SignatureFiles {
        public_key: PUB_A.to_owned(),
        manifest_sig: MANIFEST_SIG_A2.to_owned(),
        wasm_sig: WASM_SIG_A2.to_owned(),
    }
}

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

/// A WebAssembly string literal of `bytes` (every byte escaped).
fn wat_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A plugin module that answers every call with `answer` (a test plugin for any right: the
/// answer decides what it does). Memory: 8 pages; requests are written from offset 64 KiB (a
/// larger answer moves both beyond it, so an API 3 answer of many KiB fits).
pub fn answer_wasm(answer: &str) -> Vec<u8> {
    let next = (16 + answer.len()).next_multiple_of(65536).max(65536);
    wat::parse_str(format!(
        r#"(module
            (memory (export "memory") {pages})
            (global $next (mut i32) (i32.const {next}))
            (data (i32.const 16) "{data}")
            (func (export "patina_alloc") (param $len i32) (result i32)
                (local $p i32)
                (local.set $p (global.get $next))
                (global.set $next (i32.add (global.get $next) (local.get $len)))
                (local.get $p))
            (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
                (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const {len}))))"#,
        data = wat_bytes(answer.as_bytes()),
        len = answer.len(),
        pages = (next / 65536 + 7).max(8),
    ))
    .expect("valid test module")
}

/// A plugin module that answers with the request itself.
pub fn echo_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (memory (export "memory") 8)
            (global $next (mut i32) (i32.const 1024))
            (func (export "patina_alloc") (param $len i32) (result i32)
                (local $p i32)
                (local.set $p (global.get $next))
                (global.set $next (i32.add (global.get $next) (local.get $len)))
                (local.get $p))
            (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
                (i64.or
                    (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
                    (i64.extend_i32_u (local.get $len)))))"#,
    )
    .expect("valid test module")
}

/// Held by tests that move many MiB (API 3 answers), so that not all of them hold their memory
/// at once. (A test that measures the resident memory of the process runs alone, see
/// `test_env::alone`.)
pub static LARGE_MEMORY: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A module whose `patina_alloc` grows the memory as needed, and whose `patina_call` first
/// asks for `factor` times the request's size more (as a parser would) and answers with the
/// request's last byte.
pub fn growing_wasm(factor: i32) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module
            (memory (export "memory") 1)
            (global $next (mut i32) (i32.const 1024))
            (func $alloc (export "patina_alloc") (param $len i32) (result i32)
                (local $p i32) (local $end i32)
                (local.set $p (global.get $next))
                (local.set $end (i32.add (local.get $p) (local.get $len)))
                (global.set $next (local.get $end))
                (if (i32.gt_u (local.get $end) (i32.mul (memory.size) (i32.const 65536)))
                    (then (if (i32.eq (memory.grow (i32.sub
                            (i32.add (i32.shr_u (local.get $end) (i32.const 16)) (i32.const 1))
                            (memory.size))) (i32.const -1))
                        (then unreachable))))
                (local.get $p))
            (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
                (drop (call $alloc (i32.mul (local.get $len) (i32.const {factor}))))
                (i64.or
                    (i64.shl (i64.extend_i32_u
                        (i32.sub (i32.add (local.get $ptr) (local.get $len)) (i32.const 1)))
                        (i64.const 32))
                    (i64.const 1))))"#
    ))
    .expect("valid test module")
}

/// An installed, enabled plugin `name` (unsigned, in no real folder) asking for `rights` (ids),
/// all of them granted, with these commands (ids): for tests of the app glue and stress tests.
pub fn installed(name: &str, rights: &[&str], commands: &[&str]) -> super::install::Installed {
    installed_from(&manifest(name, rights, commands))
}

/// An installed, enabled plugin with this manifest, everything it asks for granted (every
/// server of its `[network]` and every channel of its `reads` too).
pub fn installed_from(text: &str) -> super::install::Installed {
    let manifest = super::manifest::parse(text).expect("valid manifest");
    let mut grants = super::install::Grants {
        enabled: true,
        rights: manifest.rights.iter().copied().collect(),
        hosts: manifest
            .network
            .iter()
            .map(super::net::HostEntry::id)
            .collect(),
        reads: manifest.reads.iter().cloned().collect(),
        installed: 0,
    };
    grants.limit_to(&manifest);
    super::install::Installed {
        dir: std::path::PathBuf::from("/nonexistent/patina-test-plugins").join(&manifest.name),
        grants,
        manifest,
        key: None,
        origin: super::install::Origin::File,
    }
}

/// The outcomes logged for `right`, oldest first.
pub fn outcomes(app: &crate::App, right: super::Right) -> Vec<super::actlog::Outcome> {
    let mut list: Vec<_> = app
        .plugin_log()
        .into_iter()
        .filter(|entry| entry.right == right)
        .map(|entry| entry.outcome)
        .collect();
    list.reverse();
    list
}
