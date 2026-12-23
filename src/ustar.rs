// SPDX-License-Identifier: GPL-3.0-or-later
//! A strict reader and a small writer for plain ustar archives (`tar --format=ustar`): the
//! plugin file (`.patina-plugin`) and the export file (`.patina-export`) are such archives.
//!
//! Only a small subset is read: regular files (no folders, no links, no pax or GNU long-name
//! headers, no name prefix), octal sizes, a valid header checksum, every name once. Which names
//! are allowed, and how large each member may be, is up to the caller: nothing in an archive can
//! choose where something lands.

pub const BLOCK: usize = 512;
/// The longest member name: the ustar name field (the prefix field is never used).
pub const MAX_NAME: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TarError {
    /// Not an archive at all (empty, or no ustar header at the start).
    NotTar,
    /// A header or a member's data is cut short or malformed.
    BadHeader,
    Checksum,
    /// A member that is not allowed (its name as printable text).
    Member(String),
    /// A member name that occurs twice (printable text).
    Duplicate(String),
    /// The archive or one member is larger than allowed.
    TooLarge,
    /// More members than allowed.
    TooMany,
}

/// The text of a NUL-padded field.
fn field(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

/// An octal number field: digits, then only NUL or space. Base-256 and empty fields are refused.
pub(crate) fn octal(bytes: &[u8]) -> Option<u64> {
    let digits = bytes
        .iter()
        .position(|&b| b == 0 || b == b' ')
        .unwrap_or(bytes.len());
    if digits == 0 || bytes[digits..].iter().any(|&b| b != 0 && b != b' ') {
        return None;
    }
    let mut value: u64 = 0;
    for &b in &bytes[..digits] {
        if !(b'0'..=b'7').contains(&b) {
            return None;
        }
        value = value.checked_mul(8)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(value)
}

/// The header checksum: the sum of all bytes with the checksum field read as spaces.
pub(crate) fn checksum(header: &[u8]) -> u64 {
    header
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u64::from(b)
            }
        })
        .sum()
}

/// Reads a strict ustar archive of at most `max_total` bytes and `max_members` members.
/// `limit(name)` says whether a member name is allowed (`None`: refused) and how many bytes that
/// member may hold. Names must be UTF-8. Returns the members in file order.
///
/// The end of the data right after a member counts as the end of the archive (some writers stop
/// without the two closing zero blocks).
pub fn read<'a>(
    bytes: &'a [u8],
    max_total: u64,
    max_members: usize,
    limit: impl Fn(&str) -> Option<usize>,
) -> Result<Vec<(&'a str, &'a [u8])>, TarError> {
    if bytes.len() as u64 > max_total {
        return Err(TarError::TooLarge);
    }
    let mut members: Vec<(&'a str, &'a [u8])> = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(header) = pos.checked_add(BLOCK).and_then(|end| bytes.get(pos..end)) else {
            if pos == bytes.len() && !members.is_empty() {
                break;
            }
            return Err(if members.is_empty() {
                TarError::NotTar
            } else {
                TarError::BadHeader
            });
        };
        if header.iter().all(|&b| b == 0) {
            if members.is_empty() {
                return Err(TarError::NotTar);
            }
            break;
        }
        let magic = &header[257..265];
        if magic != b"ustar\x0000" && magic != b"ustar  \0" {
            return Err(if members.is_empty() {
                TarError::NotTar
            } else {
                TarError::BadHeader
            });
        }
        if octal(&header[148..156]) != Some(checksum(header)) {
            return Err(TarError::Checksum);
        }
        let raw_name = field(&header[0..MAX_NAME]);
        let shown = || crate::hosts::printable(&String::from_utf8_lossy(raw_name));
        let typeflag = header[156];
        if !(typeflag == b'0' || typeflag == 0) || header[345..500].iter().any(|&b| b != 0) {
            return Err(TarError::Member(shown()));
        }
        let Ok(name) = std::str::from_utf8(raw_name) else {
            return Err(TarError::Member(shown()));
        };
        let Some(max) = limit(name) else {
            return Err(TarError::Member(shown()));
        };
        let size = octal(&header[124..136]).ok_or(TarError::BadHeader)?;
        let size = usize::try_from(size).map_err(|_| TarError::TooLarge)?;
        if size > max {
            return Err(TarError::TooLarge);
        }
        if members.iter().any(|(known, _)| *known == name) {
            return Err(TarError::Duplicate(shown()));
        }
        if members.len() >= max_members {
            return Err(TarError::TooMany);
        }
        let start = pos + BLOCK;
        let data = start
            .checked_add(size)
            .and_then(|end| bytes.get(start..end))
            .ok_or(TarError::BadHeader)?;
        members.push((name, data));
        let padded = size.div_ceil(BLOCK) * BLOCK;
        pos = start.checked_add(padded).ok_or(TarError::BadHeader)?;
        if pos > bytes.len() {
            return Err(TarError::BadHeader);
        }
    }
    Ok(members)
}

/// Writes members like `tar --format=ustar` (mode 600, owner 0, time 0), closed by two zero
/// blocks. A name that is empty or longer than [`MAX_NAME`] bytes is refused.
#[cfg(any(test, fuzzing))]
pub fn write(members: &[(&str, &[u8])]) -> Result<Vec<u8>, TarError> {
    let mut out = Vec::new();
    for (name, data) in members {
        let raw = name.as_bytes();
        if raw.is_empty() || raw.len() > MAX_NAME || raw.contains(&0) {
            return Err(TarError::Member(crate::hosts::printable(name)));
        }
        let mut header = [0u8; BLOCK];
        header[..raw.len()].copy_from_slice(raw);
        header[100..108].copy_from_slice(b"0000600\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        let size = format!("{:011o}\0", data.len());
        if size.len() != 12 {
            return Err(TarError::TooLarge);
        }
        header[124..136].copy_from_slice(size.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = b'0';
        header[257..265].copy_from_slice(b"ustar\x0000");
        let sum = checksum(&header);
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    }
    out.resize(out.len() + 2 * BLOCK, 0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any name below 10 bytes, at most 16 bytes each.
    fn short(name: &str) -> Option<usize> {
        (name.len() < 10).then_some(16)
    }

    fn two() -> Vec<u8> {
        write(&[("a", b"first"), ("b.txt", b"")]).unwrap()
    }

    /// Changes header bytes of the first member and fixes its checksum again.
    fn patch(mut archive: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
        archive[at..at + bytes.len()].copy_from_slice(bytes);
        let sum = checksum(&archive[..BLOCK]);
        archive[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        archive
    }

    #[test]
    fn written_members_read_back_in_order() {
        let archive = two();
        assert_eq!(archive.len() % BLOCK, 0);
        let members = read(&archive, 1 << 20, 10, short).unwrap();
        assert_eq!(members, vec![("a", &b"first"[..]), ("b.txt", &b""[..])]);
        // Without the closing zero blocks it still reads.
        let mut cut = archive.clone();
        cut.truncate(cut.len() - 2 * BLOCK);
        assert_eq!(read(&cut, 1 << 20, 10, short).unwrap().len(), 2);
        // A member of exactly one block and one of a block and a byte.
        let block = vec![7u8; BLOCK];
        let more = vec![8u8; BLOCK + 1];
        let archive = write(&[("x", block.as_slice()), ("y", more.as_slice())]).unwrap();
        let members = read(&archive, 1 << 20, 10, |_| Some(4096)).unwrap();
        assert_eq!(members[0].1, &block[..]);
        assert_eq!(members[1].1, &more[..]);
    }

    #[test]
    fn the_limits_hold() {
        let archive = two();
        assert_eq!(
            read(&archive, archive.len() as u64 - 1, 10, short),
            Err(TarError::TooLarge)
        );
        assert_eq!(read(&archive, 1 << 20, 1, short), Err(TarError::TooMany));
        assert_eq!(
            read(&archive, 1 << 20, 10, |_| Some(4)),
            Err(TarError::TooLarge),
            "a member above its own limit"
        );
        assert_eq!(
            read(&archive, 1 << 20, 10, |name| (name == "a").then_some(16)),
            Err(TarError::Member("b.txt".into()))
        );
        let twice = write(&[("a", b"1"), ("a", b"2")]).unwrap();
        assert_eq!(
            read(&twice, 1 << 20, 10, short),
            Err(TarError::Duplicate("a".into()))
        );
    }

    #[test]
    fn every_refusal() {
        assert_eq!(read(b"", 1 << 20, 10, short), Err(TarError::NotTar));
        assert_eq!(
            read(&[0u8; 1024], 1 << 20, 10, short),
            Err(TarError::NotTar)
        );
        assert_eq!(
            read(b"PK\x03\x04 a zip file", 1 << 20, 10, short),
            Err(TarError::NotTar)
        );
        let mut bad_sum = two();
        bad_sum[0] = b'x';
        assert_eq!(read(&bad_sum, 1 << 20, 10, short), Err(TarError::Checksum));
        for typeflag in [b'1', b'2', b'5', b'x', b'g', b'L', b'K'] {
            let archive = patch(two(), 156, &[typeflag]);
            assert!(
                matches!(read(&archive, 1 << 20, 10, short), Err(TarError::Member(_))),
                "{typeflag}"
            );
        }
        let prefixed = patch(two(), 345, b"dir");
        assert!(matches!(
            read(&prefixed, 1 << 20, 10, short),
            Err(TarError::Member(_))
        ));
        let not_utf8 = patch(two(), 0, b"\xff");
        assert!(matches!(
            read(&not_utf8, 1 << 20, 10, |_| Some(16)),
            Err(TarError::Member(_))
        ));
        let hidden = patch(two(), 0, b"\x1b");
        assert_eq!(
            read(&hidden, 1 << 20, 10, |_| None),
            Err(TarError::Member("?".into())),
            "the name is shown as printable text"
        );
        let base256 = patch(two(), 124, &[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8]);
        assert_eq!(read(&base256, 1 << 20, 10, short), Err(TarError::BadHeader));
        let huge = patch(two(), 124, b"77777777777\0");
        assert_eq!(read(&huge, 1 << 20, 10, short), Err(TarError::TooLarge));
        let mut cut = two();
        cut.truncate(BLOCK + 3);
        assert_eq!(read(&cut, 1 << 20, 10, short), Err(TarError::BadHeader));
        // A second header that is no ustar header.
        let mut garbage = two();
        garbage[2 * BLOCK + 257] = b'X';
        assert_eq!(read(&garbage, 1 << 20, 10, short), Err(TarError::BadHeader));
    }

    #[test]
    fn write_refuses_names_that_do_not_fit() {
        let long = "n".repeat(MAX_NAME + 1);
        assert!(matches!(
            write(&[(long.as_str(), b"x")]),
            Err(TarError::Member(_))
        ));
        assert!(matches!(write(&[("", b"x")]), Err(TarError::Member(_))));
        assert!(matches!(write(&[("a\0b", b"x")]), Err(TarError::Member(_))));
        let longest = "n".repeat(MAX_NAME);
        let archive = write(&[(longest.as_str(), b"x")]).unwrap();
        let members = read(&archive, 1 << 20, 1, |_| Some(1)).unwrap();
        assert_eq!(members[0].0, longest);
        assert_eq!(write(&[]).unwrap(), vec![0u8; 2 * BLOCK]);
    }

    #[test]
    fn octal_fields_are_strict() {
        assert_eq!(octal(b"00000000017\0"), Some(15));
        assert_eq!(octal(b"17 \0"), Some(15));
        assert_eq!(octal(b"\0\0\0"), None);
        assert_eq!(octal(b" 17"), None);
        assert_eq!(octal(b"18\0"), None);
        assert_eq!(octal(b"1 7"), None);
        assert_eq!(octal(&[b'7'; 30]), None, "overflow");
    }
}
