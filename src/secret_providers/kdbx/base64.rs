// SPDX-License-Identifier: GPL-3.0-or-later
//! Standard base64 as KeePass writes it (with padding; white space between the characters is
//! skipped, as .NET's `Convert.FromBase64String` does). Anything else is refused. Also counts
//! the decoded length of a value given in pieces, without decoding it.

/// The value of a base64 character.
fn value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Counts the characters of a base64 text given in pieces: [`Counter::len`] is the decoded
/// length once the text is valid.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counter {
    digits: usize,
    padding: usize,
    bad: bool,
}

impl Counter {
    pub fn push(&mut self, text: &[u8]) {
        for &c in text {
            if c.is_ascii_whitespace() {
                continue;
            }
            if c == b'=' {
                self.padding += 1;
            } else if self.padding > 0 || value(c).is_none() {
                self.bad = true;
            } else {
                self.digits += 1;
            }
        }
    }

    /// The decoded length; `None` when the text is not valid base64.
    pub fn len(&self) -> Option<usize> {
        let total = self.digits.checked_add(self.padding)?;
        let valid = !self.bad
            && total % 4 == 0
            && self.padding <= 2
            && (self.padding == 0 || self.digits % 4 == 4 - self.padding);
        valid.then_some(self.digits / 4 * 3 + (self.digits % 4).saturating_sub(1))
    }
}

/// Decodes `text` and appends it to `out`, at most `max` bytes. `out` gets the room it needs
/// before the first byte is written, so a secret never leaves a copy in a moved buffer.
/// `false` (and `out` unchanged in length) when the text is invalid or too long.
pub fn decode_into(text: &[u8], out: &mut Vec<u8>, max: usize) -> bool {
    let mut counter = Counter::default();
    counter.push(text);
    let Some(len) = counter.len() else {
        return false;
    };
    if len > max {
        return false;
    }
    out.reserve_exact(len);
    let start = out.len();
    let mut bits = 0u32;
    let mut count = 0;
    for &c in text {
        let Some(v) = value(c) else {
            // White space and the padding at the end (checked by the counter).
            continue;
        };
        bits = (bits << 6) | u32::from(v);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    // Stray bits in the last character are tolerated, as KeePass does.
    debug_assert_eq!(out.len() - start, len);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        decode_into(text.as_bytes(), &mut out, 1 << 20).then_some(out)
    }

    #[test]
    fn decodes_what_keepass_writes() {
        assert_eq!(decode("").unwrap(), b"");
        assert_eq!(decode("Zg==").unwrap(), b"f");
        assert_eq!(decode("Zm8=").unwrap(), b"fo");
        assert_eq!(decode("Zm9v").unwrap(), b"foo");
        assert_eq!(decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(decode(" Zm9v\r\nYmFy\t").unwrap(), b"foobar");
        let bytes: Vec<u8> = (0..=255).collect();
        let text = crate::plugin::file::encode_base64(&bytes);
        assert_eq!(decode(&text).unwrap(), bytes);
    }

    #[test]
    fn refuses_everything_else() {
        for bad in [
            "Zg", "Zg=", "Zg===", "Z===", "Zm9v=", "Zm=9", "Zm9-", "Zm9v\0", "é", "=", "A",
        ] {
            assert_eq!(decode(bad), None, "{bad:?}");
        }
        let mut out = Vec::new();
        assert!(!decode_into(b"Zm9vYmFy", &mut out, 5), "over the limit");
        assert!(out.is_empty());
    }

    #[test]
    fn the_counter_agrees_with_the_decoder_for_pieces() {
        let bytes: Vec<u8> = (0..100).collect();
        for n in 0..bytes.len() {
            let text = crate::plugin::file::encode_base64(&bytes[..n]);
            let mut counter = Counter::default();
            for piece in text.as_bytes().chunks(3) {
                counter.push(piece);
            }
            assert_eq!(counter.len(), Some(n));
        }
    }
}
