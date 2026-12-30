// SPDX-License-Identifier: GPL-3.0-or-later
//! The outer header of a KDBX 4.x file (before anything is authenticated): signatures,
//! version, the fields (cipher, compression, master seed, IV, key derivation parameters) and
//! the variant dictionary of the KDF parameters. Every size is checked against the bytes that
//! are there and against the limits below; nothing is allocated from a size in the file.

use super::super::ProviderError;

/// KeePass 2.x signatures (little endian).
const SIG1: u32 = 0x9AA2_D903;
const SIG2: u32 = 0xB54B_FB67;
/// The second signature of KeePass 1.x `.kdb` files and of the 2.x pre-releases.
const SIG2_KDB: u32 = 0xB54B_FB65;
const SIG2_PRE2: u32 = 0xB54B_FB66;

/// The only major version read here (4.0 and 4.1).
const MAJOR: u16 = 4;

/// Most bytes of the whole outer header.
pub const MAX_HEADER: usize = 1 << 20;
/// Most fields in the outer header.
const MAX_FIELDS: usize = 64;
/// Most entries in a variant dictionary.
const MAX_DICT_ENTRIES: usize = 64;
/// Most bytes of a name in a variant dictionary.
const MAX_DICT_NAME: usize = 256;

pub const CIPHER_AES256: [u8; 16] = [
    0x31, 0xc1, 0xf2, 0xe6, 0xbf, 0x71, 0x43, 0x50, 0xbe, 0x58, 0x05, 0x21, 0x6a, 0xfc, 0x5a, 0xff,
];
pub const CIPHER_CHACHA20: [u8; 16] = [
    0xd6, 0x03, 0x8a, 0x2b, 0x8b, 0x6f, 0x4c, 0xb5, 0xa5, 0x24, 0x33, 0x9a, 0x31, 0xdb, 0xb5, 0x9a,
];
pub const CIPHER_TWOFISH: [u8; 16] = [
    0xad, 0x68, 0xf2, 0x9f, 0x57, 0x6f, 0x4b, 0xb9, 0xa3, 0x6a, 0xd4, 0x7a, 0xf9, 0x65, 0x34, 0x6c,
];

/// The payload cipher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    /// AES-256 in CBC mode with PKCS#7 padding, 16-byte IV.
    Aes256Cbc,
    /// ChaCha20 (RFC 8439, 96-bit nonce), 12-byte IV.
    ChaCha20,
}

/// The parsed outer header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub minor: u16,
    pub cipher: Cipher,
    pub gzip: bool,
    pub master_seed: [u8; 32],
    /// 16 bytes (AES) or 12 (ChaCha20).
    pub iv: Vec<u8>,
    /// The KDF parameters as a variant dictionary.
    pub kdf: Dictionary,
    /// The raw bytes of the KDF parameters (to notice when a save changed them).
    pub kdf_raw: Vec<u8>,
    /// Where the header ends: the SHA-256 and the HMAC of `file[..len]` follow.
    pub len: usize,
}

/// A value of a variant dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    U32(u32),
    U64(u64),
    Bool(bool),
    I32(i32),
    I64(i64),
    Str(String),
    Bytes(Vec<u8>),
}

/// A variant dictionary (KDF parameters): names once each, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dictionary(pub Vec<(String, Value)>);

impl Dictionary {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub fn bytes(&self, name: &str) -> Option<&[u8]> {
        match self.get(name) {
            Some(Value::Bytes(bytes)) => Some(bytes),
            _ => None,
        }
    }

    pub fn u64(&self, name: &str) -> Option<u64> {
        match self.get(name) {
            Some(Value::U64(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn u32(&self, name: &str) -> Option<u32> {
        match self.get(name) {
            Some(Value::U32(v)) => Some(*v),
            _ => None,
        }
    }
}

/// A reader over a byte slice that never reads past its end.
pub struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Cursor { bytes, at: 0 }
    }

    pub fn position(&self) -> usize {
        self.at
    }

    pub fn take(&mut self, n: usize, what: &'static str) -> Result<&'a [u8], ProviderError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(ProviderError::Corrupt(what))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    pub fn u8(&mut self, what: &'static str) -> Result<u8, ProviderError> {
        Ok(self.take(1, what)?[0])
    }

    pub fn u16(&mut self, what: &'static str) -> Result<u16, ProviderError> {
        let b = self.take(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self, what: &'static str) -> Result<u32, ProviderError> {
        let b = self.take(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A length stored as a signed 32-bit number (KeePass writes `Int32`): negative ones are
    /// damage.
    pub fn len_i32(&mut self, what: &'static str) -> Result<usize, ProviderError> {
        let value = self.u32(what)? as i32;
        usize::try_from(value).map_err(|_| ProviderError::Corrupt(what))
    }
}

/// Reads the signatures and the version: `Ok(minor)` for KDBX 4.x, a clear error for anything
/// else.
fn version(cursor: &mut Cursor<'_>) -> Result<u16, ProviderError> {
    let sig1 = cursor.u32("not a KeePass database")?;
    let sig2 = cursor.u32("not a KeePass database")?;
    if sig1 != SIG1 {
        return Err(ProviderError::Corrupt("not a KeePass database"));
    }
    match sig2 {
        SIG2 => {}
        SIG2_KDB | SIG2_PRE2 => {
            return Err(ProviderError::Unsupported("KeePass 1.x databases (.kdb)"))
        }
        _ => return Err(ProviderError::Corrupt("not a KeePass database")),
    }
    let minor = cursor.u16("header")?;
    let major = cursor.u16("header")?;
    match major {
        MAJOR => Ok(minor),
        m if m < MAJOR => Err(ProviderError::Unsupported("KDBX 3.1 and older")),
        _ => Err(ProviderError::Unsupported("KDBX versions newer than 4.x")),
    }
}

/// Parses the outer header at the start of `file`.
pub fn parse(file: &[u8]) -> Result<Header, ProviderError> {
    let mut cursor = Cursor::new(&file[..file.len().min(MAX_HEADER)]);
    let minor = version(&mut cursor)?;
    let mut cipher = None;
    let mut gzip = None;
    let mut master_seed = None;
    let mut iv: Option<&[u8]> = None;
    let mut kdf_raw: Option<&[u8]> = None;
    let mut fields = 0;
    loop {
        fields += 1;
        if fields > MAX_FIELDS {
            return Err(ProviderError::Corrupt("header"));
        }
        let id = cursor.u8("header")?;
        let size = cursor.len_i32("header")?;
        if size > MAX_HEADER {
            return Err(ProviderError::TooLarge("header"));
        }
        let data = cursor.take(size, "header")?;
        let once = |seen: bool| {
            if seen {
                Err(ProviderError::Corrupt("header"))
            } else {
                Ok(())
            }
        };
        match id {
            0 => break,
            2 => {
                once(cipher.is_some())?;
                cipher = Some(match data {
                    d if d == CIPHER_AES256 => Cipher::Aes256Cbc,
                    d if d == CIPHER_CHACHA20 => Cipher::ChaCha20,
                    d if d == CIPHER_TWOFISH => {
                        return Err(ProviderError::Unsupported("the Twofish cipher"))
                    }
                    _ => return Err(ProviderError::Unsupported("this cipher")),
                });
            }
            3 => {
                once(gzip.is_some())?;
                let flags: [u8; 4] = data
                    .try_into()
                    .map_err(|_| ProviderError::Corrupt("header"))?;
                gzip = Some(match u32::from_le_bytes(flags) {
                    0 => false,
                    1 => true,
                    _ => return Err(ProviderError::Unsupported("this compression")),
                });
            }
            4 => {
                once(master_seed.is_some())?;
                let seed: [u8; 32] = data
                    .try_into()
                    .map_err(|_| ProviderError::Corrupt("header"))?;
                master_seed = Some(seed);
            }
            7 => {
                once(iv.is_some())?;
                iv = Some(data);
            }
            11 => {
                once(kdf_raw.is_some())?;
                kdf_raw = Some(data);
            }
            // KDBX 3.x fields in a 4.x header: damage.
            5 | 6 | 8 | 9 | 10 => return Err(ProviderError::Corrupt("header")),
            // Public custom data and fields of later versions: not needed (KeePass skips
            // unknown fields too). They are covered by the header's HMAC all the same.
            _ => {}
        }
    }
    let cipher = cipher.ok_or(ProviderError::Corrupt("header"))?;
    let iv = iv.ok_or(ProviderError::Corrupt("header"))?;
    let iv_len = match cipher {
        Cipher::Aes256Cbc => 16,
        Cipher::ChaCha20 => 12,
    };
    if iv.len() != iv_len {
        return Err(ProviderError::Corrupt("header"));
    }
    let kdf_raw = kdf_raw.ok_or(ProviderError::Corrupt("header"))?;
    Ok(Header {
        minor,
        cipher,
        gzip: gzip.ok_or(ProviderError::Corrupt("header"))?,
        master_seed: master_seed.ok_or(ProviderError::Corrupt("header"))?,
        iv: iv.to_vec(),
        kdf: dictionary(kdf_raw)?,
        kdf_raw: kdf_raw.to_vec(),
        len: cursor.position(),
    })
}

/// Parses a variant dictionary (version 1.x; a higher major version is refused as KeePass
/// does). Names must be unique; unknown value types are skipped as KeePass does.
pub fn dictionary(data: &[u8]) -> Result<Dictionary, ProviderError> {
    const WHAT: &str = "key derivation parameters";
    let mut cursor = Cursor::new(data);
    let version = cursor.u16(WHAT)?;
    if version & 0xFF00 > 0x0100 {
        return Err(ProviderError::Unsupported(
            "this version of the KDF parameters",
        ));
    }
    let mut out = Dictionary::default();
    let mut entries = 0;
    loop {
        let kind = cursor.u8(WHAT)?;
        if kind == 0 {
            return Ok(out);
        }
        entries += 1;
        if entries > MAX_DICT_ENTRIES {
            return Err(ProviderError::Corrupt(WHAT));
        }
        let name_len = cursor.len_i32(WHAT)?;
        if name_len > MAX_DICT_NAME {
            return Err(ProviderError::Corrupt(WHAT));
        }
        let name = std::str::from_utf8(cursor.take(name_len, WHAT)?)
            .map_err(|_| ProviderError::Corrupt(WHAT))?
            .to_owned();
        let value_len = cursor.len_i32(WHAT)?;
        let raw = cursor.take(value_len, WHAT)?;
        let fixed = |n: usize| {
            if raw.len() == n {
                Ok(raw)
            } else {
                Err(ProviderError::Corrupt(WHAT))
            }
        };
        let value = match kind {
            0x04 => Value::U32(u32::from_le_bytes(fixed(4)?.try_into().unwrap_or([0; 4]))),
            0x05 => Value::U64(u64::from_le_bytes(fixed(8)?.try_into().unwrap_or([0; 8]))),
            0x08 => Value::Bool(fixed(1)?[0] != 0),
            0x0C => Value::I32(i32::from_le_bytes(fixed(4)?.try_into().unwrap_or([0; 4]))),
            0x0D => Value::I64(i64::from_le_bytes(fixed(8)?.try_into().unwrap_or([0; 8]))),
            0x18 => Value::Str(
                std::str::from_utf8(raw)
                    .map_err(|_| ProviderError::Corrupt(WHAT))?
                    .to_owned(),
            ),
            0x42 => Value::Bytes(raw.to_vec()),
            _ => continue,
        };
        if out.get(&name).is_some() {
            return Err(ProviderError::Corrupt(WHAT));
        }
        out.0.push((name, value));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A header field.
    pub(crate) fn field(id: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![id];
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    /// A variant dictionary entry.
    pub(crate) fn entry(kind: u8, name: &str, value: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&(value.len() as u32).to_le_bytes());
        out.extend_from_slice(value);
        out
    }

    pub(crate) fn dict(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0x00, 0x01];
        for e in entries {
            out.extend_from_slice(e);
        }
        out.push(0);
        out
    }

    fn start(major: u16, minor: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&SIG1.to_le_bytes());
        out.extend_from_slice(&SIG2.to_le_bytes());
        out.extend_from_slice(&minor.to_le_bytes());
        out.extend_from_slice(&major.to_le_bytes());
        out
    }

    fn kdf() -> Vec<u8> {
        dict(&[
            entry(0x42, "$UUID", &super::super::kdf::AES_KDF_KDBX4),
            entry(0x05, "R", &1000u64.to_le_bytes()),
            entry(0x42, "S", &[7; 32]),
        ])
    }

    fn header(extra: &[Vec<u8>]) -> Vec<u8> {
        let mut out = start(4, 1);
        out.extend(field(2, &CIPHER_AES256));
        out.extend(field(3, &1u32.to_le_bytes()));
        out.extend(field(4, &[1; 32]));
        out.extend(field(7, &[2; 16]));
        out.extend(field(11, &kdf()));
        for e in extra {
            out.extend_from_slice(e);
        }
        out.extend(field(0, b"\r\n\r\n"));
        out
    }

    #[test]
    fn a_kdbx4_header_parses() {
        let bytes = header(&[field(12, &dict(&[]))]);
        let parsed = parse(&bytes).unwrap();
        assert_eq!(parsed.minor, 1);
        assert_eq!(parsed.cipher, Cipher::Aes256Cbc);
        assert!(parsed.gzip);
        assert_eq!(parsed.master_seed, [1; 32]);
        assert_eq!(parsed.iv, [2; 16]);
        assert_eq!(parsed.kdf.u64("R"), Some(1000));
        assert_eq!(parsed.len, bytes.len());
    }

    #[test]
    fn other_versions_and_files_get_a_clear_error() {
        let mut v3 = start(3, 1);
        v3.extend_from_slice(&[0; 64]);
        assert_eq!(
            parse(&v3),
            Err(ProviderError::Unsupported("KDBX 3.1 and older"))
        );
        let mut v5 = start(5, 0);
        v5.extend_from_slice(&[0; 64]);
        assert!(matches!(parse(&v5), Err(ProviderError::Unsupported(_))));
        let mut kdb = SIG1.to_le_bytes().to_vec();
        kdb.extend_from_slice(&SIG2_KDB.to_le_bytes());
        kdb.extend_from_slice(&[0; 64]);
        assert_eq!(
            parse(&kdb),
            Err(ProviderError::Unsupported("KeePass 1.x databases (.kdb)"))
        );
        for junk in [&b""[..], b"\x03\xd9", b"<?xml version", &[0xff; 200]] {
            assert!(matches!(parse(junk), Err(ProviderError::Corrupt(_))));
        }
    }

    #[test]
    fn hostile_headers_are_refused_without_panic_or_allocation() {
        // Missing fields, duplicates, wrong sizes, a size past the end, a negative size,
        // unknown ciphers and compression, 3.x fields.
        let mut no_end = header(&[]);
        no_end.truncate(no_end.len() - 9);
        let cases: Vec<Vec<u8>> = vec![
            no_end,
            header(&[field(2, &CIPHER_AES256)]),
            header(&[field(4, &[1; 32])]),
            header(&[field(6, &[0; 8])]),
            {
                let mut b = start(4, 0);
                b.extend(field(2, &CIPHER_AES256));
                b.extend(field(0, b""));
                b
            },
            {
                let mut b = start(4, 0);
                b.push(2);
                b.extend_from_slice(&u32::MAX.to_le_bytes());
                b
            },
            {
                let mut b = start(4, 0);
                b.push(12);
                b.extend_from_slice(&0x7fff_ffffu32.to_le_bytes());
                b.extend_from_slice(&[0; 32]);
                b
            },
            {
                let mut b = start(4, 0);
                for _ in 0..100 {
                    b.extend(field(99, b""));
                }
                b
            },
        ];
        for case in &cases {
            assert!(parse(case).is_err(), "{case:?}");
        }
        let mut chacha_with_aes_iv = header(&[]);
        let at = chacha_with_aes_iv
            .windows(16)
            .position(|w| w == CIPHER_AES256)
            .unwrap();
        chacha_with_aes_iv[at..at + 16].copy_from_slice(&CIPHER_CHACHA20);
        assert_eq!(
            parse(&chacha_with_aes_iv),
            Err(ProviderError::Corrupt("header"))
        );
        let mut twofish = header(&[]);
        twofish[at..at + 16].copy_from_slice(&CIPHER_TWOFISH);
        assert_eq!(
            parse(&twofish),
            Err(ProviderError::Unsupported("the Twofish cipher"))
        );
    }

    #[test]
    fn variant_dictionaries_are_strict() {
        let ok = dict(&[
            entry(0x04, "P", &2u32.to_le_bytes()),
            entry(0x08, "B", &[1]),
            entry(0x18, "T", b"text"),
            entry(0x77, "unknown", b"skipped"),
        ]);
        let parsed = dictionary(&ok).unwrap();
        assert_eq!(parsed.u32("P"), Some(2));
        assert_eq!(parsed.get("B"), Some(&Value::Bool(true)));
        assert_eq!(parsed.get("unknown"), None);
        for bad in [
            vec![0x00, 0x02, 0],                // version 2.0
            dict(&[entry(0x04, "P", &[1, 2])]), // wrong size
            dict(&[
                entry(0x05, "M", &1u64.to_le_bytes()),
                entry(0x05, "M", &1u64.to_le_bytes()),
            ]),
            dict(&[entry(0x18, "T", &[0xff, 0xfe])]), // not UTF-8
            vec![0x00, 0x01, 0x42, 0xff, 0xff, 0xff, 0xff], // negative length
            vec![0x00, 0x01, 0x42, 1, 0, 0, 0, b'S', 0xff, 0xff, 0xff, 0x7f], // past the end
            vec![0x00, 0x01, 0x42],                   // no terminator
        ] {
            assert!(dictionary(&bad).is_err(), "{bad:?}");
        }
        let many: Vec<_> = (0..100)
            .map(|i| entry(0x04, &format!("n{i}"), &[0; 4]))
            .collect();
        assert!(dictionary(&dict(&many)).is_err());
    }
}
