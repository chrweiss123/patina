// SPDX-License-Identifier: GPL-3.0-or-later
//! Deterministic payloads for the stress scenarios: the same seed gives the same bytes on
//! every machine, so a failure in CI can be repeated locally.

/// A small, fast pseudo-random generator (xorshift64); never zero.
pub struct XorShift64(u64);

impl XorShift64 {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A number below `n` (`n` > 0).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

/// `n` random bytes.
pub fn garbage(seed: u64, n: usize) -> Vec<u8> {
    let mut rng = XorShift64::new(seed);
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        out.extend_from_slice(&rng.next_u64().to_le_bytes());
    }
    out.truncate(n);
    out
}

/// What escape sequences are made of: introducers of CSI, OSC, DCS, APC and PM (7- and
/// 8-bit), parameters, separators and terminators.
const ESCAPE_PARTS: &[u8] = b"\x1b\x1b\x1b[[]]P_^;;::0123456789??\x07\x9b\x9d\x90\x9c\\";

/// `n` bytes biased towards escape sequences: every parser state, huge parameters and
/// strings that never end; now and then a random byte or a run of digits.
pub fn structured(seed: u64, n: usize) -> Vec<u8> {
    let mut rng = XorShift64::new(seed);
    let mut out = Vec::with_capacity(n + 64);
    while out.len() < n {
        match rng.below(100) {
            0..=79 => out.push(ESCAPE_PARTS[rng.below(ESCAPE_PARTS.len())]),
            80..=89 => out.push(rng.next_u64() as u8),
            90..=96 => {
                // A huge or overflowing number.
                for _ in 0..rng.below(40) + 1 {
                    out.push(b'0' + rng.below(10) as u8);
                }
            }
            _ => out.extend_from_slice(b"abc def\r\n"),
        }
    }
    out.truncate(n);
    out
}

/// About `n` bytes of text lines with SGR colours, wide characters, combining marks and tabs.
pub fn text(n: usize) -> Vec<u8> {
    const WORDS: [&str; 8] = [
        "patina",
        "\u{6f22}\u{5b57}",
        "e\u{301}te\u{301}",
        "\t",
        "\u{1f600}",
        "\u{2500}\u{2502}\u{253c}",
        "caf\u{e9}",
        "x",
    ];
    let mut rng = XorShift64::new(7);
    let mut out = Vec::with_capacity(n + 256);
    let mut line = 0u64;
    while out.len() < n {
        line += 1;
        out.extend_from_slice(format!("\x1b[3{}m{line:>8}\x1b[0m ", line % 8).as_bytes());
        for _ in 0..rng.below(12) + 1 {
            if rng.below(4) == 0 {
                out.extend_from_slice(format!("\x1b[1;4{}m", rng.below(8)).as_bytes());
            }
            out.extend_from_slice(WORDS[rng.below(WORDS.len())].as_bytes());
            out.extend_from_slice(b"\x1b[0m ");
        }
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// `count` lines of `len` bytes each without a newline inside; each ends with one.
pub fn long_lines(count: usize, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count * (len + 1));
    for i in 0..count {
        let fill = b'a' + (i % 26) as u8;
        out.extend(std::iter::repeat_n(fill, len));
        out.push(b'\n');
    }
    out
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[((n >> (18 - 6 * i)) & 63) as usize]);
            } else {
                out.push(b'=');
            }
        }
    }
    out
}

/// A kitty graphics image of `width` × `height` RGBA pixels, sent directly in chunks of at
/// most 4096 characters (`m=1`) and shown at the cursor; answers are switched off (`q=2`).
pub fn kitty_image(id: u32, width: u32, height: u32) -> Vec<u8> {
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|i| [(i % 251) as u8, (i % 241) as u8, id as u8, 255])
        .collect();
    kitty_transmission(id, width, height, &pixels, "")
}

/// Like `kitty_image`, one colour, zlib compressed (`o=z`): a tiny transmission of a huge image.
pub fn kitty_zlib_image(id: u32, width: u32, height: u32) -> Vec<u8> {
    use std::io::Write;

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let row: Vec<u8> = (0..width).flat_map(|_| [200, 100, 50, 255]).collect();
    for _ in 0..height {
        encoder.write_all(&row).expect("in memory");
    }
    let data = encoder.finish().expect("in memory");
    kitty_transmission(id, width, height, &data, "o=z,")
}

/// The chunked transmission of `bytes` (`extra`: more keys, each followed by a comma).
fn kitty_transmission(id: u32, width: u32, height: u32, bytes: &[u8], extra: &str) -> Vec<u8> {
    let data = base64(bytes);
    let mut out = Vec::with_capacity(data.len() + data.len() / 4096 * 16 + 64);
    let mut chunks = data.chunks(4096).peekable();
    let mut first = true;
    while let Some(chunk) = chunks.next() {
        let more = u8::from(chunks.peek().is_some());
        if first {
            out.extend_from_slice(
                format!("\x1b_Ga=T,f=32,{extra}s={width},v={height},i={id},q=2,m={more};")
                    .as_bytes(),
            );
            first = false;
        } else {
            out.extend_from_slice(format!("\x1b_Gm={more};").as_bytes());
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

/// A Sixel image of `width` × `height` pixels in two colours (run-length encoded).
pub fn sixel_image(width: u32, height: u32) -> Vec<u8> {
    let mut out = format!("\x1bPq\"1;1;{width};{height}#0;2;90;40;10#1;2;10;40;90").into_bytes();
    for band in 0..height.div_ceil(6) {
        out.extend_from_slice(format!("#{}!{width}~-", band % 2).as_bytes());
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_are_deterministic_and_sized() {
        assert_eq!(garbage(1, 1000), garbage(1, 1000));
        assert_ne!(garbage(1, 1000), garbage(2, 1000));
        assert_eq!(garbage(3, 1001).len(), 1001);
        assert_eq!(structured(4, 4097), structured(4, 4097));
        assert_eq!(structured(4, 4097).len(), 4097);
        assert!(structured(4, 4096).iter().filter(|b| **b == 0x1b).count() > 100);
        let text = text(10_000);
        assert!(text.len() >= 10_000 && text.len() < 11_000);
        assert!(std::str::from_utf8(&text).is_ok());
        let lines = long_lines(3, 100);
        assert_eq!(lines.len(), 303);
        assert_eq!(lines.iter().filter(|b| **b == b'\n').count(), 3);
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), b"");
        assert_eq!(base64(b"f"), b"Zg==");
        assert_eq!(base64(b"fo"), b"Zm8=");
        assert_eq!(base64(b"foo"), b"Zm9v");
        assert_eq!(base64(b"foobar"), b"Zm9vYmFy");
    }

    #[test]
    fn images_are_well_formed() {
        let image = kitty_image(5, 64, 64);
        // 64 × 64 × 4 bytes = 21848 base64 characters: six chunks.
        assert_eq!(image.windows(3).filter(|w| w == b"\x1b_G").count(), 6);
        assert!(image.starts_with(b"\x1b_Ga=T,f=32,s=64,v=64,i=5,q=2,m=1;"));
        assert!(image.ends_with(b"\x1b\\"));
        let last = image.windows(6).rposition(|w| w == b"\x1b_Gm=0").unwrap();
        assert!(last > 0);
        let small = kitty_zlib_image(6, 1024, 1024);
        assert!(small.starts_with(b"\x1b_Ga=T,f=32,o=z,s=1024,v=1024,i=6,q=2,m="));
        assert!(small.len() < 64 << 10, "{}", small.len());
        let sixel = sixel_image(800, 480);
        assert!(sixel.starts_with(b"\x1bPq\"1;1;800;480"));
        assert_eq!(sixel.iter().filter(|b| **b == b'-').count(), 80);
        assert!(sixel.ends_with(b"\x1b\\"));
    }
}
