// SPDX-License-Identifier: GPL-3.0-or-later
//! KeePass key files, read as KeePassXC reads them, in this order:
//!
//! 1. XML key files: version 1.0 (`<Data>` in base64) and 2.0 (`<Data Hash="…">` in hex,
//!    with the first four bytes of its SHA-256 as a check), both 32 bytes of key;
//! 2. exactly 32 bytes: the key itself;
//! 3. exactly 64 hex digits: the key in hex;
//! 4. any other file: its SHA-256.
//!
//! The content of a key file is secret: small files are read into a buffer that is wiped,
//! larger ones (only ever hashed) are streamed.

use std::io::Read;
use std::path::Path;

use aws_lc_rs::digest;
use quick_xml::events::Event;
use zeroize::Zeroizing;

use super::super::ProviderError;
use super::base64;

/// Files up to this size are read whole and tried as XML, raw or hex key.
const SMALL: u64 = 1 << 20;
/// The largest key file hashed (KeePass has no limit; this only bounds the time).
pub const MAX_KEY_FILE: u64 = 1 << 30;

/// Opens `path` for reading if it is a regular file: never waits on a FIFO (`O_NONBLOCK`, which
/// changes nothing for a regular file) and never streams a device such as `/dev/zero`.
pub fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    Ok(file)
}

/// The 32-byte key of a key file.
pub fn load(path: &Path) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
    let mut file = open_regular(path)
        .map_err(|_| ProviderError::Unavailable("The key file cannot be read."))?;
    let size = file
        .metadata()
        .map_err(|_| ProviderError::Unavailable("The key file cannot be read."))?
        .len();
    if size > MAX_KEY_FILE {
        return Err(ProviderError::TooLarge("key file size"));
    }
    if size <= SMALL {
        // Reserved up front for the size and one byte more: a file that grows while it is
        // read is cut there, and the buffer is never moved (no copy left behind).
        let mut bytes = Zeroizing::new(Vec::with_capacity(SMALL as usize + 1));
        (&mut file)
            .take(SMALL + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ProviderError::Unavailable("The key file cannot be read."))?;
        if bytes.len() as u64 <= SMALL {
            return key_of(&bytes);
        }
    }
    // Large: only ever hashed, streamed from the start.
    let mut file = open_regular(path)
        .map_err(|_| ProviderError::Unavailable("The key file cannot be read."))?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = Zeroizing::new(vec![0u8; 64 * 1024]);
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|_| ProviderError::Unavailable("The key file cannot be read."))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_KEY_FILE {
            return Err(ProviderError::TooLarge("key file size"));
        }
        context.update(&buffer[..n]);
    }
    Ok(sha256(context.finish().as_ref()))
}

fn sha256(digest: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(digest);
    out
}

/// The key of a key file's content (at most [`SMALL`] bytes; also used by the fuzz target).
pub fn key_of(bytes: &[u8]) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
    if let Some(key) = xml_key(bytes)? {
        return Ok(key);
    }
    if let Ok(raw) = <[u8; 32]>::try_from(bytes) {
        return Ok(Zeroizing::new(raw));
    }
    if bytes.len() == 64 {
        if let Some(key) = hex32(bytes) {
            return Ok(key);
        }
    }
    Ok(sha256(digest::digest(&digest::SHA256, bytes).as_ref()))
}

/// 64 hex digits as 32 bytes.
fn hex32(text: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    let mut digits = text.iter().filter(|b| !b.is_ascii_whitespace());
    for byte in out.iter_mut() {
        let high = hex_value(*digits.next()?)?;
        let low = hex_value(*digits.next()?)?;
        *byte = (high << 4) | low;
    }
    digits.next().is_none().then_some(out)
}

fn hex_value(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// The key of an XML key file; `Ok(None)` when the content is no KeePass key file (then it
/// is hashed like any file), an error when it is one with a wrong check value.
fn xml_key(bytes: &[u8]) -> Result<Option<Zeroizing<[u8; 32]>>, ProviderError> {
    // Cheap test first: XML starts with '<' (after a byte order mark and white space).
    let start = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if start.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'<') {
        return Ok(None);
    }
    let Some(parsed) = parse_xml(start) else {
        return Ok(None);
    };
    let XmlKey {
        version,
        data,
        hash,
    } = parsed;
    if version.starts_with("1.0") {
        let mut decoded = Zeroizing::new(Vec::new());
        if !base64::decode_into(data.trim().as_bytes(), &mut decoded, 64) {
            return Ok(None);
        }
        return Ok(<[u8; 32]>::try_from(decoded.as_slice())
            .ok()
            .map(Zeroizing::new));
    }
    if version.starts_with("2.0") {
        let Some(key) = hex32(data.trim().as_bytes()) else {
            return Ok(None);
        };
        // The check value is optional (KeePass checks it when it is there).
        let Some(hash) = hash else {
            return Ok(Some(key));
        };
        let check = digest::digest(&digest::SHA256, key.as_slice());
        let expected: String = check.as_ref()[..4]
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        if !hash.trim().eq_ignore_ascii_case(&expected) {
            return Err(ProviderError::Corrupt("key file"));
        }
        return Ok(Some(key));
    }
    Ok(None)
}

struct XmlKey {
    version: String,
    data: Zeroizing<String>,
    hash: Option<String>,
}

/// `<KeyFile><Meta><Version>…</Version></Meta><Key><Data [Hash="…"]>…</Data></Key></KeyFile>`;
/// `None` for anything else.
fn parse_xml(bytes: &[u8]) -> Option<XmlKey> {
    let mut reader = quick_xml::Reader::from_reader(bytes);
    reader.config_mut().expand_empty_elements = true;
    let mut path: Vec<Vec<u8>> = Vec::new();
    let mut version = String::new();
    let mut data = Zeroizing::new(String::new());
    let mut hash = None;
    let mut seen_data = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(start) => {
                if path.len() >= 8 {
                    return None;
                }
                let name = start.local_name().as_ref().to_vec();
                if path.is_empty() && name != b"KeyFile" {
                    return None;
                }
                if path.len() == 2 && path[1] == b"Key" && name == b"Data" {
                    if seen_data {
                        return None;
                    }
                    seen_data = true;
                    hash = start
                        .try_get_attribute("Hash")
                        .ok()?
                        .and_then(|a| String::from_utf8(a.value.to_vec()).ok());
                }
                path.push(name);
            }
            Event::End(_) => {
                path.pop();
            }
            Event::Text(text) => {
                let in_version = path.len() == 3 && path[1] == b"Meta" && path[2] == b"Version";
                let in_data = path.len() == 3 && path[1] == b"Key" && path[2] == b"Data";
                if in_version || in_data {
                    let text = std::str::from_utf8(text.as_ref()).ok()?;
                    let target = if in_version { &mut version } else { &mut *data };
                    if target.len() + text.len() > 4096 {
                        return None;
                    }
                    // Reserved once: the key's text never moves to a new buffer (the text
                    // may come in parts, for example around a comment).
                    if target.capacity() < 4096 {
                        target.reserve_exact(4096 - target.len());
                    }
                    target.push_str(text);
                }
            }
            Event::Eof => break,
            Event::GeneralRef(_) => return None,
            _ => {}
        }
    }
    (seen_data && !version.is_empty()).then_some(XmlKey {
        version: version.trim().to_owned(),
        data,
        hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    const KEY: [u8; 32] = [
        0x6b, 0x3a, 0x21, 0x0e, 0x9c, 0x44, 0x01, 0xf2, 0x5d, 0x77, 0x88, 0x10, 0xa9, 0xbe, 0x02,
        0x3c, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff, 0x00,
    ];

    fn v2(key: &[u8], hash: &str) -> String {
        let h = hex(key).to_uppercase();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<KeyFile>\n\t<Meta>\n\t\t<Version>2.0</Version>\n\t</Meta>\n\t<Key>\n\t\t<Data Hash=\"{hash}\">\n\t\t\t{} {} {} {}\n\t\t\t{} {} {} {}\n\t\t</Data>\n\t</Key>\n</KeyFile>\n",
            &h[0..8], &h[8..16], &h[16..24], &h[24..32], &h[32..40], &h[40..48], &h[48..56], &h[56..64]
        )
    }

    fn check(key: &[u8]) -> String {
        hex(&digest::digest(&digest::SHA256, key).as_ref()[..4]).to_uppercase()
    }

    #[test]
    fn every_key_file_format_reads_as_keepass_reads_it() {
        // 2.0 XML with its check value.
        let file = v2(&KEY, &check(&KEY));
        assert_eq!(*key_of(file.as_bytes()).unwrap(), KEY);
        // 1.0 XML (base64).
        let file = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<KeyFile><Meta><Version>1.00</Version></Meta><Key><Data>{}</Data></Key></KeyFile>",
            crate::plugin::file::encode_base64(&KEY)
        );
        assert_eq!(*key_of(file.as_bytes()).unwrap(), KEY);
        // 32 raw bytes, 64 hex digits.
        assert_eq!(*key_of(&KEY).unwrap(), KEY);
        assert_eq!(*key_of(hex(&KEY).as_bytes()).unwrap(), KEY);
        // Anything else: SHA-256 of the content (also XML that is no key file, and 64
        // characters that are not all hex).
        for other in [
            &b"any file at all"[..],
            b"<html><body>not a key file</body></html>",
            &[b'g'; 64],
            &[0u8; 33],
            b"",
        ] {
            assert_eq!(
                key_of(other).unwrap().as_slice(),
                digest::digest(&digest::SHA256, other).as_ref(),
                "{other:?}"
            );
        }
    }

    #[test]
    fn a_v2_key_file_with_a_wrong_check_value_is_refused() {
        let file = v2(&KEY, "DEADBEEF");
        assert_eq!(
            key_of(file.as_bytes()).err(),
            Some(ProviderError::Corrupt("key file"))
        );
    }

    #[test]
    fn hostile_xml_key_files_never_panic() {
        for bad in [
            "<KeyFile>",
            "<KeyFile><Meta><Version>2.0</Version></Meta><Key><Data>zz</Data></Key></KeyFile>",
            "<KeyFile><Meta><Version>9.0</Version></Meta><Key><Data>AA==</Data></Key></KeyFile>",
            "<!DOCTYPE x [<!ENTITY a \"aaaaaaaa\">]><KeyFile><Key><Data>&a;&a;</Data></Key></KeyFile>",
            "<KeyFile><Key><Data>a</Data><Data>b</Data></Key></KeyFile>",
            "<a><a><a><a><a><a><a><a><a><a><a>",
        ] {
            let key = key_of(bad.as_bytes()).unwrap();
            assert_eq!(
                key.as_slice(),
                digest::digest(&digest::SHA256, bad.as_bytes()).as_ref(),
                "{bad}"
            );
        }
    }

    /// Attack: the key's text in parts (split by a comment). It still reads, and its first
    /// part is never left behind in a buffer that was given up when the text grew.
    #[test]
    fn a_key_in_parts_stays_in_one_buffer() {
        let file = v2(&KEY, &check(&KEY)).replacen("\n\t\t\t", "\n<!-- part -->\t\t\t", 2);
        assert!(file.contains("<!-- part -->"));
        assert_eq!(*key_of(file.as_bytes()).unwrap(), KEY);
        let parsed = parse_xml(file.as_bytes()).unwrap();
        assert_eq!(parsed.data.capacity(), 4096);
    }

    #[test]
    fn files_on_disk_small_and_large() {
        let dir = crate::test_dir::TempDir::new();
        let small = dir.0.join("ops-day.keyx");
        std::fs::write(&small, v2(&KEY, &check(&KEY))).unwrap();
        assert_eq!(*load(&small).unwrap(), KEY);
        // Over the size read whole: streamed and hashed.
        let large = dir.0.join("large.key");
        let content: Vec<u8> = (0..(SMALL as usize + 5000))
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(&large, &content).unwrap();
        assert_eq!(
            load(&large).unwrap().as_slice(),
            digest::digest(&digest::SHA256, &content).as_ref()
        );
        assert!(matches!(
            load(&dir.0.join("missing")),
            Err(ProviderError::Unavailable(_))
        ));
    }

    /// Attack: a FIFO or a device in place of the key file (or the database). Refused at
    /// once: nothing waits for a writer that never comes, nothing streams `/dev/zero`.
    #[test]
    fn a_fifo_or_device_is_no_key_file() {
        let dir = crate::test_dir::TempDir::new();
        let fifo = dir.0.join("key.fifo");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid C string for the duration of the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let started = std::time::Instant::now();
        for path in [
            fifo.as_path(),
            Path::new("/dev/zero"),
            Path::new("/dev/null"),
        ] {
            assert!(
                matches!(load(path), Err(ProviderError::Unavailable(_))),
                "{}",
                path.display()
            );
            assert!(matches!(
                super::super::read_file(path),
                Err(ProviderError::Unavailable(_))
            ));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
