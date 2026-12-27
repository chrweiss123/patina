//! Crockford base32 (no padding): addresses, codes and keys that people may read, type or
//! scan. Decoding ignores case, hyphens and spaces and reads `O` as 0 and `I`/`L` as 1.

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Encodes bytes (5 bits per character, the last character zero-padded).
pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(5) * 8);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &b in data {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// The 5-bit value of one character.
pub(crate) fn value(c: char) -> Option<u32> {
    let c = c.to_ascii_uppercase();
    let c = match c {
        'O' => '0',
        'I' | 'L' => '1',
        c => c,
    };
    ALPHABET
        .iter()
        .position(|&a| a as char == c)
        .map(|p| p as u32)
}

/// Decodes into exactly `len` bytes; `None` on a bad character, a wrong length or non-zero
/// padding bits.
pub fn base32_decode(s: &str, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    let mut chars = 0usize;
    for c in s.chars().filter(|c| *c != '-' && !c.is_whitespace()) {
        acc = ((acc << 5) | value(c)?) & 0xFFFF;
        bits += 5;
        chars += 1;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if chars != (len * 8).div_ceil(5) || out.len() != len || acc & ((1 << bits) - 1) != 0 {
        return None;
    }
    Some(out)
}

/// Groups a string in blocks of `n` characters with hyphens, for reading aloud or typing.
pub fn group(s: &str, n: usize) -> String {
    s.as_bytes()
        .chunks(n)
        .map(|c| std::str::from_utf8(c).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_rejects() {
        for len in 0..40 {
            let data: Vec<u8> = (0..len as u8)
                .map(|i| i.wrapping_mul(37).wrapping_add(11))
                .collect();
            let s = base32_encode(&data);
            assert_eq!(base32_decode(&s, len).as_deref(), Some(&data[..]), "{len}");
            assert_eq!(
                base32_decode(&group(&s.to_lowercase(), 4), len).as_deref(),
                Some(&data[..])
            );
        }
        assert_eq!(base32_encode(b"\xff"), "ZW");
        assert!(base32_decode("ZZ", 1).is_none(), "non-zero padding bits");
        assert!(base32_decode("ZW0", 1).is_none(), "too long");
        assert!(base32_decode("U0", 1).is_none(), "U is not in the alphabet");
        assert_eq!(base32_decode("o1", 1), base32_decode("01", 1));
    }
}
