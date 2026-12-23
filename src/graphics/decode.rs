// SPDX-License-Identifier: GPL-3.0-or-later
//! Turning the payload of an image command into RGBA pixels: streaming base64, raw RGB and
//! RGBA, zlib and PNG. Every step checks the limits *before* it allocates, so a program can
//! neither make Patina allocate more than the limits allow nor make it work for long.

use std::io::Read;

use super::Limits;

/// Decoded pixels: `width * height * 4` bytes, straight (not premultiplied) RGBA.
#[derive(Clone, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Rgba {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rgba({}x{})", self.width, self.height)
    }
}

/// Why a payload could not be turned into pixels (each maps to a fixed reply code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Malformed data (bad base64, wrong size, broken PNG, ...).
    Invalid,
    /// Over a size limit.
    TooBig,
}

/// Checks a size against the limits on sides and pixels.
pub fn check_size(width: u32, height: u32, limits: &Limits) -> Result<(), Error> {
    if width == 0 || height == 0 {
        return Err(Error::Invalid);
    }
    if width > limits.max_side
        || height > limits.max_side
        || u64::from(width) * u64::from(height) > limits.max_pixels
    {
        return Err(Error::TooBig);
    }
    Ok(())
}

/// A base64 decoder that takes its input in pieces cut anywhere, appending to an output
/// that may not grow past a limit.
#[derive(Debug, Default)]
pub struct Base64 {
    /// Bits collected so far (up to three bytes' worth).
    acc: u32,
    /// Characters in `acc` (0..=3).
    have: u8,
    /// Padding seen in the current quantum.
    padding: u8,
    failed: Option<Error>,
}

impl Base64 {
    /// Decodes `input` onto `out`. A failure (bad character, output over `max`) is remembered;
    /// everything after it is ignored.
    pub fn push(&mut self, input: &[u8], out: &mut Vec<u8>, max: usize) {
        if self.failed.is_some() {
            return;
        }
        // At most three bytes for every four characters.
        let room = max.saturating_sub(out.len());
        out.reserve((input.len() / 4 * 3 + 3).min(room));
        for &c in input {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => {
                    // `xx==` or `xxx=`: the quantum ends here.
                    if self.have + self.padding < 2 {
                        self.failed = Some(Error::Invalid);
                        return;
                    }
                    self.padding += 1;
                    if self.have + self.padding == 4 {
                        self.flush_partial(out, max);
                        if self.failed.is_some() {
                            return;
                        }
                    }
                    continue;
                }
                _ => {
                    self.failed = Some(Error::Invalid);
                    return;
                }
            };
            if self.padding > 0 {
                // Data after padding inside a quantum.
                self.failed = Some(Error::Invalid);
                return;
            }
            self.acc = (self.acc << 6) | u32::from(value);
            self.have += 1;
            if self.have == 4 {
                if out.len() + 3 > max {
                    self.failed = Some(Error::TooBig);
                    return;
                }
                out.extend_from_slice(&[
                    (self.acc >> 16) as u8,
                    (self.acc >> 8) as u8,
                    self.acc as u8,
                ]);
                self.acc = 0;
                self.have = 0;
            }
        }
    }

    /// The quantum `have` characters + padding is complete: writes its one or two bytes.
    fn flush_partial(&mut self, out: &mut Vec<u8>, max: usize) {
        let bytes: &[u8] = match self.have {
            2 => &[(self.acc >> 4) as u8],
            3 => &[(self.acc >> 10) as u8, (self.acc >> 2) as u8],
            _ => {
                self.failed = Some(Error::Invalid);
                return;
            }
        };
        if out.len() + bytes.len() > max {
            self.failed = Some(Error::TooBig);
            return;
        }
        out.extend_from_slice(bytes);
        self.acc = 0;
        self.have = 0;
        self.padding = 0;
    }

    /// The input is complete. Unpadded trailing characters are accepted (`xx`, `xxx`), as
    /// many encoders leave the padding out.
    pub fn finish(&mut self, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        match (self.have, self.padding) {
            (0, 0) => Ok(()),
            (2 | 3, _) => {
                self.flush_partial(out, max);
                self.failed.map_or(Ok(()), Err)
            }
            _ => Err(Error::Invalid),
        }
    }

    pub fn failure(&self) -> Option<Error> {
        self.failed
    }
}

/// Inflates zlib data, producing at most `max` bytes (more is an error).
pub fn inflate(data: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    flate2::read::ZlibDecoder::new(data)
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|_| Error::Invalid)?;
    if out.len() > max {
        return Err(Error::TooBig);
    }
    Ok(out)
}

/// Raw pixels of `bytes_per_pixel` (3: RGB, 4: RGBA) of exactly the given size.
pub fn raw(
    data: Vec<u8>,
    width: u32,
    height: u32,
    bytes_per_pixel: usize,
    limits: &Limits,
) -> Result<Rgba, Error> {
    check_size(width, height, limits)?;
    let pixels = width as usize * height as usize;
    if data.len() != pixels * bytes_per_pixel {
        return Err(Error::Invalid);
    }
    let pixels = match bytes_per_pixel {
        4 => data,
        3 => {
            let mut out = Vec::with_capacity(pixels * 4);
            for rgb in data.chunks_exact(3) {
                out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0xff]);
            }
            out
        }
        _ => return Err(Error::Invalid),
    };
    Ok(Rgba {
        width,
        height,
        pixels,
    })
}

/// Decodes a PNG (the first frame of an animated one) into RGBA.
pub fn png(data: &[u8], limits: &Limits) -> Result<Rgba, Error> {
    let mut decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(data),
        png::Limits {
            bytes: limits.png_alloc,
        },
    );
    // The size is checked before the decoder allocates anything for the rows.
    let (width, height) = {
        let info = decoder.read_header_info().map_err(|_| Error::Invalid)?;
        (info.width, info.height)
    };
    check_size(width, height, limits)?;
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| Error::Invalid)?;
    let size = reader.output_buffer_size().ok_or(Error::TooBig)?;
    // At most 4 bytes per pixel after the transformations.
    if size > width as usize * height as usize * 4 {
        return Err(Error::Invalid);
    }
    let mut buf = vec![0; size];
    let frame = reader.next_frame(&mut buf).map_err(|_| Error::Invalid)?;
    if frame.width != width || frame.height != height {
        return Err(Error::Invalid);
    }
    buf.truncate(frame.buffer_size());
    let (color, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return Err(Error::Invalid);
    }
    let pixels = width as usize * height as usize;
    let rgba = match color {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(pixels * 4);
            for p in buf.chunks_exact(3) {
                out.extend_from_slice(&[p[0], p[1], p[2], 0xff]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &g in &buf {
                out.extend_from_slice(&[g, g, g, 0xff]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(pixels * 4);
            for p in buf.chunks_exact(2) {
                out.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
            out
        }
        // EXPAND turns indexed into RGB or RGBA.
        png::ColorType::Indexed => return Err(Error::Invalid),
    };
    if rgba.len() != pixels * 4 {
        return Err(Error::Invalid);
    }
    Ok(Rgba {
        width,
        height,
        pixels: rgba,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn encode_png(
        width: u32,
        height: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        data: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if color == png::ColorType::Indexed {
                encoder.set_palette(vec![255, 0, 0, 0, 0, 255]);
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        out
    }

    /// A PNG header claiming a size, with no image data behind it.
    fn header_only(width: u32, height: u32) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(&ihdr);
        let crc = crc32(&ihdr);
        out.extend_from_slice(&crc.to_be_bytes());
        out
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn b64(input: &[u8]) -> Vec<u8> {
        const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        for chunk in input.chunks(3) {
            let n = chunk.len();
            let v = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= n {
                    out.push(ABC[(v >> (18 - 6 * i)) as usize & 63]);
                } else {
                    out.push(b'=');
                }
            }
        }
        out
    }

    fn decode_all(pieces: &[&[u8]], max: usize) -> Result<Vec<u8>, Error> {
        let mut decoder = Base64::default();
        let mut out = Vec::new();
        for piece in pieces {
            decoder.push(piece, &mut out, max);
        }
        decoder.finish(&mut out, max).map(|()| out)
    }

    #[test]
    fn base64_decodes_across_any_split() {
        for len in 0..12 {
            let data: Vec<u8> = (0..len as u8).map(|b| b.wrapping_mul(37)).collect();
            let encoded = b64(&data);
            for cut in 0..=encoded.len() {
                let got = decode_all(&[&encoded[..cut], &encoded[cut..]], 1000);
                assert_eq!(got, Ok(data.clone()), "len {len} cut {cut}");
            }
            // Without padding too.
            let bare: Vec<u8> = encoded.iter().copied().filter(|&c| c != b'=').collect();
            assert_eq!(decode_all(&[&bare], 1000), Ok(data.clone()));
        }
        // Chunks that are each padded on their own (some clients encode per chunk).
        let mut joined = b64(b"ab");
        joined.extend(b64(b"cde"));
        assert_eq!(decode_all(&[&joined], 100), Ok(b"abcde".to_vec()));
    }

    #[test]
    fn base64_rejects_bad_input_and_limits_the_output() {
        for bad in [
            &b"ab$d"[..],
            b"a===",
            b"ab=c",
            b"=abc",
            b"a",
            b"abcde",
            b"ab\ncd",
        ] {
            assert_eq!(decode_all(&[bad], 100), Err(Error::Invalid), "{bad:?}");
        }
        let encoded = b64(&[7; 30]);
        assert_eq!(decode_all(&[&encoded], 30).map(|v| v.len()), Ok(30));
        assert_eq!(decode_all(&[&encoded], 29), Err(Error::TooBig));
        // Nothing is decoded after a failure.
        let mut decoder = Base64::default();
        let mut out = Vec::new();
        decoder.push(b"$$$$", &mut out, 100);
        decoder.push(b"QUJD", &mut out, 100);
        assert!(out.is_empty());
        assert_eq!(decoder.failure(), Some(Error::Invalid));
    }

    #[test]
    fn raw_pixels_must_match_the_size_exactly() {
        let limits = Limits::DEFAULT;
        let rgb = raw(vec![1, 2, 3, 4, 5, 6], 2, 1, 3, &limits).unwrap();
        assert_eq!(rgb.pixels, [1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(raw(vec![9; 8], 1, 2, 4, &limits).unwrap().pixels, [9; 8]);
        assert_eq!(raw(vec![1; 7], 1, 2, 4, &limits), Err(Error::Invalid));
        assert_eq!(raw(vec![1; 9], 1, 2, 4, &limits), Err(Error::Invalid));
        assert_eq!(raw(Vec::new(), 0, 0, 4, &limits), Err(Error::Invalid));
        assert_eq!(raw(Vec::new(), 10_001, 1, 4, &limits), Err(Error::TooBig));
        assert_eq!(raw(Vec::new(), 4097, 4097, 4, &limits), Err(Error::TooBig));
    }

    #[test]
    fn inflate_is_bounded() {
        use std::io::Write;
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&[0u8; 10_000]).unwrap();
        let packed = encoder.finish().unwrap();
        assert_eq!(inflate(&packed, 10_000).map(|v| v.len()), Ok(10_000));
        assert_eq!(inflate(&packed, 9_999), Err(Error::TooBig));
        assert_eq!(inflate(b"not zlib", 100), Err(Error::Invalid));
    }

    #[test]
    fn png_of_every_colour_type_becomes_rgba() {
        let limits = Limits::DEFAULT;
        let rgba = encode_png(
            1,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[1, 2, 3, 4],
        );
        assert_eq!(png(&rgba, &limits).unwrap().pixels, [1, 2, 3, 4]);
        let rgb = encode_png(
            2,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            &[1, 2, 3, 4, 5, 6],
        );
        assert_eq!(
            png(&rgb, &limits).unwrap().pixels,
            [1, 2, 3, 255, 4, 5, 6, 255]
        );
        let gray = encode_png(1, 1, png::ColorType::Grayscale, png::BitDepth::Eight, &[9]);
        assert_eq!(png(&gray, &limits).unwrap().pixels, [9, 9, 9, 255]);
        let gray_alpha = encode_png(
            1,
            1,
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            &[9, 7],
        );
        assert_eq!(png(&gray_alpha, &limits).unwrap().pixels, [9, 9, 9, 7]);
        let indexed = encode_png(2, 1, png::ColorType::Indexed, png::BitDepth::Eight, &[1, 0]);
        assert_eq!(
            png(&indexed, &limits).unwrap().pixels,
            [0, 0, 255, 255, 255, 0, 0, 255]
        );
        let deep = encode_png(
            1,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Sixteen,
            &[1, 2, 3, 4, 5, 6],
        );
        assert_eq!(png(&deep, &limits).unwrap().pixels, [1, 3, 5, 255]);
    }

    #[test]
    fn png_sizes_are_checked_before_anything_is_allocated() {
        let limits = Limits::DEFAULT;
        assert_eq!(png(&header_only(10_001, 1), &limits), Err(Error::TooBig));
        assert_eq!(png(&header_only(4097, 4097), &limits), Err(Error::TooBig));
        assert_eq!(png(&header_only(1, 10_001), &limits), Err(Error::TooBig));
        // Allowed size, but no data.
        assert_eq!(png(&header_only(16, 16), &limits), Err(Error::Invalid));
        assert_eq!(
            png(b"\x89PNG\r\n\x1a\nbroken", &limits),
            Err(Error::Invalid)
        );
        assert_eq!(png(b"", &limits), Err(Error::Invalid));
        // A truncated real image.
        let full = encode_png(4, 4, png::ColorType::Rgba, png::BitDepth::Eight, &[5; 64]);
        assert_eq!(png(&full[..full.len() - 20], &limits), Err(Error::Invalid));
    }
}
