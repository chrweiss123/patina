// SPDX-License-Identifier: GPL-3.0-or-later
//! Decoders for the SOC tools: base64 (standard and URL-safe, with or without padding), hex,
//! URL (percent) encoding, gzip, zlib and raw deflate, JWT (header and payload; the signature is
//! never verified), quoted-printable, HTML entities, ROT13, Unicode escapes and Unix timestamps.
//!
//! Pure functions over bytes, nothing about the interface (the card is `decoder_card.rs`, the
//! app's part `decoder_app.rs`). Everything runs locally: no decoder reads a file, starts a
//! process or touches the network.
//!
//! # Chains
//! A [`Chain`] starts from the selected text and keeps each step's output, so the output of one
//! decoder can be decoded further (base64 → gzip → JWT). [`suggest`] names the decoder that
//! most likely fits ("auto"); it is a guess from the shape of the bytes, never a decision.
//!
//! # Bounds
//! The input is at most [`MAX_INPUT`] bytes, each step's output at most [`MAX_OUTPUT`] bytes
//! (an inflating decoder stops reading there: a zip bomb ends as an error, not as memory), and a
//! chain has at most [`MAX_STEPS`] steps. Broken input is an [`Error`], never a panic.

use std::io::Read;

/// Most bytes a chain starts from (the selection is cut there by the caller, see
/// [`Chain::new`]).
pub const MAX_INPUT: usize = 1024 * 1024;
/// Most bytes one step may put out (gzip, zlib and deflate stop reading there).
pub const MAX_OUTPUT: usize = 4 * 1024 * 1024;
/// Most steps of a chain.
pub const MAX_STEPS: usize = 8;
/// 9999-12-31 23:59:59 UTC, the last time that is shown as a date.
const MAX_UNIX_TIME: u64 = 253_402_300_799;
/// Most digits of a numeric HTML entity or Unicode escape read.
const MAX_ESCAPE_DIGITS: usize = 8;

/// One decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Decoder {
    Base64,
    Base64Url,
    Hex,
    Url,
    Gzip,
    Zlib,
    Deflate,
    Jwt,
    QuotedPrintable,
    Html,
    Rot13,
    Unicode,
    Timestamp,
}

impl Decoder {
    /// Every decoder, in the order the card lists them.
    pub const ALL: [Decoder; 13] = [
        Decoder::Base64,
        Decoder::Base64Url,
        Decoder::Hex,
        Decoder::Url,
        Decoder::Gzip,
        Decoder::Zlib,
        Decoder::Deflate,
        Decoder::Jwt,
        Decoder::QuotedPrintable,
        Decoder::Html,
        Decoder::Rot13,
        Decoder::Unicode,
        Decoder::Timestamp,
    ];

    /// The English label (a `tr()` key, translated where it is shown).
    pub fn label(self) -> &'static str {
        match self {
            Decoder::Base64 => "Base64",
            Decoder::Base64Url => "Base64 (URL-safe)",
            Decoder::Hex => "Hex",
            Decoder::Url => "URL encoding",
            Decoder::Gzip => "Gzip",
            Decoder::Zlib => "Zlib",
            Decoder::Deflate => "Deflate (raw)",
            Decoder::Jwt => "JWT",
            Decoder::QuotedPrintable => "Quoted-printable",
            Decoder::Html => "HTML entities",
            Decoder::Rot13 => "ROT13",
            Decoder::Unicode => "Unicode escapes",
            Decoder::Timestamp => "Unix timestamp",
        }
    }
}

/// Why a decoder gave nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Nothing (or only blanks) to decode.
    Empty,
    /// The input is larger than [`MAX_INPUT`].
    InputTooLarge,
    /// The output would be larger than [`MAX_OUTPUT`] (a zip bomb, or simply too much).
    OutputTooLarge,
    /// The chain has [`MAX_STEPS`] steps already.
    ChainTooLong,
    /// Characters that this encoding does not use.
    BadCharacters,
    /// The length does not fit the encoding (a hex string of odd length, a base64 string cut
    /// in the middle).
    BadLength,
    /// Nothing in the input is encoded this way (no `%41`, no `&amp;`, no letter for ROT13).
    NothingEncoded,
    /// Compressed data that is broken or of another format.
    BadCompressed,
    /// Not a JWT (three parts with a JSON header and payload).
    NotJwt,
    /// An encrypted JWT (five parts): without the key there is nothing to show.
    EncryptedJwt,
    /// Not a Unix time Patina can show (no number, or out of range).
    NotTimestamp,
}

impl Error {
    /// The English text (a `tr()` key).
    pub fn text(self) -> &'static str {
        match self {
            Error::Empty => "Nothing to decode.",
            Error::InputTooLarge => "The text is larger than 1 MiB; select less.",
            Error::OutputTooLarge => {
                "The result would be larger than 4 MiB; decoding stopped there (a zip bomb?)."
            }
            Error::ChainTooLong => "At most 8 steps can be chained.",
            Error::BadCharacters => "The text has characters this encoding does not use.",
            Error::BadLength => "The length does not fit this encoding (cut off?).",
            Error::NothingEncoded => "Nothing in the text is encoded this way.",
            Error::BadCompressed => "Not valid compressed data of this kind.",
            Error::NotJwt => "Not a JWT (three parts with a JSON header and payload).",
            Error::EncryptedJwt => {
                "An encrypted JWT (JWE): its content cannot be read without the key."
            }
            Error::NotTimestamp => "Not a Unix time in seconds, milliseconds or microseconds.",
        }
    }
}

/// What a JWT's header and payload say, besides their JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JwtInfo {
    /// The header's `alg` (cut to 40 characters; anything but letters, digits and `-_.+/:=` is
    /// shown as `\u{fffd}`, so a token cannot put a line break, a direction mark or a sentence of
    /// its own into the line the card shows it in); `None` without one.
    pub alg: Option<String>,
    /// Bytes of the signature (0: unsigned, `alg` `none` or a cut token).
    pub signature_bytes: usize,
    /// The time claims of the payload (`exp`, `nbf`, `iat`) that are numbers, in that order.
    pub times: Vec<(&'static str, u64)>,
}

/// One decoder's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub bytes: Vec<u8>,
    /// What a JWT said (only for [`Decoder::Jwt`]).
    pub jwt: Option<JwtInfo>,
}

impl Output {
    fn plain(bytes: Vec<u8>) -> Self {
        Self { bytes, jwt: None }
    }
}

/// Decodes `input` with `decoder`. The caller keeps `input` within [`MAX_INPUT`].
pub fn decode(decoder: Decoder, input: &[u8]) -> Result<Output, Error> {
    if input.len() > MAX_INPUT.max(MAX_OUTPUT) {
        return Err(Error::InputTooLarge);
    }
    if input.iter().all(u8::is_ascii_whitespace) {
        return Err(Error::Empty);
    }
    match decoder {
        Decoder::Base64 => base64(input, false).map(Output::plain),
        Decoder::Base64Url => base64(input, true).map(Output::plain),
        Decoder::Hex => hex(input).map(Output::plain),
        Decoder::Url => percent(input).map(Output::plain),
        Decoder::Gzip => inflate(Format::Gzip, input, MAX_OUTPUT).map(Output::plain),
        Decoder::Zlib => inflate(Format::Zlib, input, MAX_OUTPUT).map(Output::plain),
        Decoder::Deflate => inflate(Format::Deflate, input, MAX_OUTPUT).map(Output::plain),
        Decoder::Jwt => jwt(input),
        Decoder::QuotedPrintable => quoted_printable(input).map(Output::plain),
        Decoder::Html => html(input).map(Output::plain),
        Decoder::Rot13 => rot13(input).map(Output::plain),
        Decoder::Unicode => unicode(input).map(Output::plain),
        Decoder::Timestamp => timestamp(input, crate::clock::local_offset).map(Output::plain),
    }
}

/// The input as trimmed ASCII text without any white space inside (base64 and hex are often
/// wrapped); `None` if it holds anything but ASCII.
fn compact(input: &[u8]) -> Option<Vec<u8>> {
    if !input.is_ascii() {
        return None;
    }
    Some(
        input
            .iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect(),
    )
}

/// The value of a base64 character (`url`: the URL-safe alphabet, `-` and `_`).
fn base64_value(c: u8, url: bool) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' if !url => Some(62),
        b'/' if !url => Some(63),
        b'-' if url => Some(62),
        b'_' if url => Some(63),
        _ => None,
    }
}

/// Base64 of either alphabet; padding is optional, but where it stands it must be right.
fn base64(input: &[u8], url: bool) -> Result<Vec<u8>, Error> {
    let text = compact(input).ok_or(Error::BadCharacters)?;
    let body_len = text.iter().rposition(|b| *b != b'=').map_or(0, |at| at + 1);
    let padding = text.len() - body_len;
    if body_len == 0
        || !text[..body_len]
            .iter()
            .all(|c| base64_value(*c, url).is_some())
    {
        return Err(Error::BadCharacters);
    }
    if padding > 2 || (padding > 0 && !text.len().is_multiple_of(4)) {
        return Err(Error::BadLength);
    }
    if body_len % 4 == 1 {
        return Err(Error::BadLength);
    }
    let mut out = Vec::with_capacity(body_len / 4 * 3 + 2);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &c in &text[..body_len] {
        let value = base64_value(c, url).ok_or(Error::BadCharacters)?;
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// Hex digits to bytes: blanks and `:` between them are ignored, a leading `0x` too.
fn hex(input: &[u8]) -> Result<Vec<u8>, Error> {
    let text = compact(input).ok_or(Error::BadCharacters)?;
    let text = text
        .strip_prefix(b"0x")
        .or_else(|| text.strip_prefix(b"0X"))
        .unwrap_or(&text);
    let digits: Vec<u8> = text.iter().copied().filter(|b| *b != b':').collect();
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_hexdigit) {
        return Err(Error::BadCharacters);
    }
    if !digits.len().is_multiple_of(2) {
        return Err(Error::BadLength);
    }
    Ok(digits
        .chunks(2)
        .map(|pair| (hex_value(pair[0]) << 4) | hex_value(pair[1]))
        .collect())
}

/// The value of an ASCII hex digit (0 for anything else; callers check first).
fn hex_value(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// The byte of two hex digits at `at`, if they are.
fn hex_pair(input: &[u8], at: usize) -> Option<u8> {
    let pair = input.get(at..at + 2)?;
    pair.iter()
        .all(u8::is_ascii_hexdigit)
        .then(|| (hex_value(pair[0]) << 4) | hex_value(pair[1]))
}

/// Percent escapes (`%41`) to bytes; a `%` without two hex digits and `+` stay as they are.
fn percent(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(input.len());
    let mut decoded = false;
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            if let Some(byte) = hex_pair(input, i + 1) {
                out.push(byte);
                decoded = true;
                i += 3;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    decoded.then_some(out).ok_or(Error::NothingEncoded)
}

/// The compressed formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Gzip,
    Zlib,
    Deflate,
}

/// Inflates `input`, reading at most `cap` bytes of output (one more means too much).
fn inflate(format: Format, input: &[u8], cap: usize) -> Result<Vec<u8>, Error> {
    let reader: Box<dyn Read + '_> = match format {
        Format::Gzip => Box::new(flate2::read::MultiGzDecoder::new(input)),
        Format::Zlib => Box::new(flate2::read::ZlibDecoder::new(input)),
        Format::Deflate => Box::new(flate2::read::DeflateDecoder::new(input)),
    };
    let mut out = Vec::new();
    let limit = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|_| Error::BadCompressed)?;
    if out.len() > cap {
        return Err(Error::OutputTooLarge);
    }
    if out.is_empty() && format != Format::Gzip {
        // An empty deflate stream is valid but says nothing; random bytes often inflate to
        // nothing too.
        return Err(Error::BadCompressed);
    }
    Ok(out)
}

/// A JWT: header and payload decoded and pretty-printed (one after the other), what they say
/// in [`JwtInfo`]. The signature is never checked.
fn jwt(input: &[u8]) -> Result<Output, Error> {
    let text = std::str::from_utf8(input)
        .map_err(|_| Error::NotJwt)?
        .trim()
        .trim_start_matches("Bearer ")
        .trim();
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() == 5 {
        return Err(Error::EncryptedJwt);
    }
    if parts.len() != 3 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(Error::NotJwt);
    }
    let json = |part: &str| -> Result<serde_json::Value, Error> {
        let bytes = base64(part.as_bytes(), true).map_err(|_| Error::NotJwt)?;
        match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) if value.is_object() => Ok(value),
            _ => Err(Error::NotJwt),
        }
    };
    let header = json(parts[0])?;
    let payload = json(parts[1])?;
    let signature_bytes = if parts[2].is_empty() {
        0
    } else {
        base64(parts[2].as_bytes(), true)
            .map_err(|_| Error::NotJwt)?
            .len()
    };
    let alg = header
        .get("alg")
        .and_then(serde_json::Value::as_str)
        .map(|alg| {
            alg.chars()
                .take(40)
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "-_.+/:=".contains(c) {
                        c
                    } else {
                        '\u{fffd}'
                    }
                })
                .collect()
        });
    // A time after the year 9999 is no date (the JSON below shows the number as it is).
    let times = ["exp", "nbf", "iat"]
        .into_iter()
        .filter_map(|claim| Some((claim, payload.get(claim)?.as_u64()?)))
        .filter(|(_, at)| *at <= MAX_UNIX_TIME)
        .collect();
    let mut bytes = serde_json::to_vec_pretty(&header).map_err(|_| Error::NotJwt)?;
    bytes.push(b'\n');
    bytes.extend(serde_json::to_vec_pretty(&payload).map_err(|_| Error::NotJwt)?);
    bytes.push(b'\n');
    if bytes.len() > MAX_OUTPUT {
        return Err(Error::OutputTooLarge);
    }
    Ok(Output {
        bytes,
        jwt: Some(JwtInfo {
            alg,
            signature_bytes,
            times,
        }),
    })
}

/// Quoted-printable: `=41` to a byte, a `=` at a line end joins the lines; anything else
/// stays.
fn quoted_printable(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(input.len());
    let mut decoded = false;
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'=' {
            if let Some(byte) = hex_pair(input, i + 1) {
                out.push(byte);
                decoded = true;
                i += 3;
                continue;
            }
            let rest = &input[i + 1..];
            let soft = if rest.starts_with(b"\r\n") {
                Some(3)
            } else if rest.starts_with(b"\n") {
                Some(2)
            } else {
                None
            };
            if let Some(skip) = soft {
                decoded = true;
                i += skip;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    decoded.then_some(out).ok_or(Error::NothingEncoded)
}

/// The named HTML entities this knows (the common ones).
const ENTITIES: [(&str, char); 8] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("sol", '/'),
    ("equals", '='),
];

/// A number of at most [`MAX_ESCAPE_DIGITS`] digits in `radix` that is a character other than
/// NUL.
fn char_of(digits: &str, radix: u32) -> Option<char> {
    if digits.is_empty() || digits.len() > MAX_ESCAPE_DIGITS {
        return None;
    }
    let value = u32::from_str_radix(digits, radix).ok()?;
    char::from_u32(value).filter(|c| *c != '\0')
}

/// HTML entities (`&amp;`, `&#39;`, `&#x2F;`) to characters; unknown ones stay.
fn html(input: &[u8]) -> Result<Vec<u8>, Error> {
    let text = std::str::from_utf8(input).map_err(|_| Error::BadCharacters)?;
    let mut out = String::with_capacity(text.len());
    let mut decoded = false;
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // Only the 13 bytes an entity can span are searched for its `;` (a search to the end
        // of the text for every `&` would take quadratic time).
        let entity = rest.as_bytes()[1..]
            .iter()
            .take(13)
            .position(|byte| *byte == b';')
            .map(|end| &rest[1..=end]);
        let found = entity.and_then(|name| {
            if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                char_of(hex, 16)
            } else if let Some(decimal) = name.strip_prefix('#') {
                char_of(decimal, 10)
            } else {
                ENTITIES
                    .iter()
                    .find(|(known, _)| known.eq_ignore_ascii_case(name))
                    .map(|(_, c)| *c)
            }
        });
        match (found, entity) {
            (Some(c), Some(name)) => {
                out.push(c);
                decoded = true;
                rest = &rest[name.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    decoded
        .then(|| out.into_bytes())
        .ok_or(Error::NothingEncoded)
}

/// ROT13 of the ASCII letters; everything else stays.
fn rot13(input: &[u8]) -> Result<Vec<u8>, Error> {
    if !input.iter().any(u8::is_ascii_alphabetic) {
        return Err(Error::NothingEncoded);
    }
    Ok(input
        .iter()
        .map(|&b| match b {
            b'a'..=b'z' => (b - b'a' + 13) % 26 + b'a',
            b'A'..=b'Z' => (b - b'A' + 13) % 26 + b'A',
            _ => b,
        })
        .collect())
}

/// Unicode escapes: `\u0041`, `\u{1F600}`, `\U0001F600`, surrogate pairs (`\ud83d\ude00`) and
/// `\x41` (a byte). Anything else stays.
fn unicode(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(input.len());
    let mut decoded = false;
    let mut i = 0;
    let fixed = |at: usize, len: usize| -> Option<u32> {
        let digits = input.get(at..at + len)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    };
    while i < input.len() {
        if input[i] == b'\\' {
            let kind = input.get(i + 1).copied();
            let mut found: Option<(Vec<u8>, usize)> = None;
            match kind {
                Some(b'x') => {
                    if let Some(byte) = hex_pair(input, i + 2) {
                        found = Some((vec![byte], 4));
                    }
                }
                Some(b'u') if input.get(i + 2) == Some(&b'{') => {
                    let close = input[i + 3..]
                        .iter()
                        .take(MAX_ESCAPE_DIGITS + 1)
                        .position(|b| *b == b'}');
                    if let Some(len) = close {
                        let digits = std::str::from_utf8(&input[i + 3..i + 3 + len]).ok();
                        if let Some(c) = digits.and_then(|d| char_of(d, 16)) {
                            found = Some((c.to_string().into_bytes(), len + 4));
                        }
                    }
                }
                Some(b'u') => {
                    if let Some(unit) = fixed(i + 2, 4) {
                        let pair = (0xD800..0xDC00).contains(&unit)
                            && input.get(i + 6..i + 8) == Some(b"\\u");
                        let low = pair.then(|| fixed(i + 8, 4)).flatten();
                        match low {
                            Some(low) if (0xDC00..0xE000).contains(&low) => {
                                let value = 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
                                if let Some(c) = char::from_u32(value) {
                                    found = Some((c.to_string().into_bytes(), 12));
                                }
                            }
                            _ => {
                                if let Some(c) = char::from_u32(unit).filter(|c| *c != '\0') {
                                    found = Some((c.to_string().into_bytes(), 6));
                                }
                            }
                        }
                    }
                }
                Some(b'U') => {
                    if let Some(c) = fixed(i + 2, 8)
                        .and_then(char::from_u32)
                        .filter(|c| *c != '\0')
                    {
                        found = Some((c.to_string().into_bytes(), 10));
                    }
                }
                _ => {}
            }
            if let Some((bytes, len)) = found {
                out.extend(bytes);
                decoded = true;
                i += len;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    decoded.then_some(out).ok_or(Error::NothingEncoded)
}

/// Seconds since the epoch of a Unix time in seconds, milliseconds, microseconds or
/// nanoseconds (told apart by size), with the milliseconds; `None` for anything else or a year
/// after 9999.
fn unix_time(text: &str) -> Option<(u64, Option<u16>)> {
    let text = text.trim();
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    if whole.is_empty() || whole.len() > 19 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u64 = whole.parse().ok()?;
    let (secs, millis) = match value {
        0..100_000_000_000 => {
            let millis = match fraction {
                Some(f)
                    if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    let padded = format!("{f:0<3}");
                    padded[..3].parse::<u16>().ok()
                }
                Some(_) => return None,
                None => None,
            };
            (value, millis)
        }
        _ if fraction.is_some() => return None,
        100_000_000_000..100_000_000_000_000 => (value / 1000, Some((value % 1000) as u16)),
        100_000_000_000_000..100_000_000_000_000_000 => {
            (value / 1_000_000, Some((value / 1000 % 1000) as u16))
        }
        _ => (
            value / 1_000_000_000,
            Some((value / 1_000_000 % 1000) as u16),
        ),
    };
    (secs <= MAX_UNIX_TIME).then_some((secs, millis))
}

/// A Unix time as two lines: UTC (ISO 8601) and local time with its offset.
fn timestamp(input: &[u8], local: fn(u64) -> i32) -> Result<Vec<u8>, Error> {
    let text = std::str::from_utf8(input).map_err(|_| Error::NotTimestamp)?;
    let (secs, millis) = unix_time(text).ok_or(Error::NotTimestamp)?;
    let utc = crate::clock::fmt_date_time(secs, millis, 0).replacen(' ', "T", 1);
    let offset = local(secs);
    let local = crate::clock::fmt_date_time(secs, millis, offset);
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / 60;
    Ok(format!(
        "{utc}Z\n{local} {sign}{:02}:{:02}\n",
        minutes / 60,
        minutes % 60
    )
    .into_bytes())
}

/// Whether `bytes` read as text: UTF-8 without control characters other than tab and line
/// ends.
pub fn is_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        text.chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
    })
}

/// A hex dump of at most `max` bytes of `bytes` (`00000000  48 65 6c 6c  |Hell|`, 16 bytes a
/// line) and whether it was cut.
pub fn hex_dump(bytes: &[u8], max: usize) -> (String, bool) {
    let shown = &bytes[..bytes.len().min(max)];
    let mut out = String::with_capacity(shown.len() * 4 + shown.len() / 16 * 12);
    for (line, chunk) in shown.chunks(16).enumerate() {
        out.push_str(&format!("{:08x} ", line * 16));
        for at in 0..16 {
            if at == 8 {
                out.push(' ');
            }
            match chunk.get(at) {
                Some(b) => out.push_str(&format!(" {b:02x}")),
                None => out.push_str("   "),
            }
        }
        out.push_str("  |");
        out.extend(chunk.iter().map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                char::from(b)
            } else {
                '.'
            }
        }));
        out.push_str("|\n");
    }
    (out, shown.len() < bytes.len())
}

/// Whether `text` (compacted) is a run of `min` or more characters of the base64 alphabet
/// (`url`: URL-safe) with correct padding.
fn looks_base64(text: &[u8], url: bool, min: usize) -> bool {
    let body = text.iter().rposition(|b| *b != b'=').map_or(0, |at| at + 1);
    let padding = text.len() - body;
    body >= min
        && padding <= 2
        && (padding == 0 || text.len().is_multiple_of(4))
        && body % 4 != 1
        && text[..body].iter().all(|b| base64_value(*b, url).is_some())
}

/// The decoder that most likely fits `bytes`, if any looks right: a guess from their shape
/// (magic bytes of compressed data, the three parts of a JWT, a Unix time, hex, escapes,
/// base64). ROT13 is never guessed.
pub fn suggest(bytes: &[u8]) -> Option<Decoder> {
    match bytes {
        [0x1f, 0x8b, ..] => return Some(Decoder::Gzip),
        [cmf, flg, ..]
            if cmf & 0x0f == 8
                && cmf >> 4 <= 7
                && (u16::from(*cmf) * 256 + u16::from(*flg)).is_multiple_of(31) =>
        {
            return Some(Decoder::Zlib)
        }
        _ => {}
    }
    let text = std::str::from_utf8(bytes).ok()?.trim();
    if text.is_empty() || text.len() > MAX_INPUT {
        return None;
    }
    if decode(Decoder::Jwt, text.as_bytes()).is_ok() {
        return Some(Decoder::Jwt);
    }
    if text.bytes().all(|b| b.is_ascii_digit()) && matches!(text.len(), 10 | 13 | 16 | 19) {
        // Only times from 1990 to 2100 are taken for one (a long number is often an id).
        if let Some((secs, _)) = unix_time(text) {
            if (631_152_000..4_102_444_800).contains(&secs) {
                return Some(Decoder::Timestamp);
            }
        }
    }
    let compacted = compact(text.as_bytes()).unwrap_or_default();
    let hex_digits: Vec<u8> = compacted
        .strip_prefix(b"0x")
        .unwrap_or(&compacted)
        .iter()
        .copied()
        .filter(|b| *b != b':')
        .collect();
    if hex_digits.len() >= 8
        && hex_digits.len().is_multiple_of(2)
        && hex_digits.iter().all(u8::is_ascii_hexdigit)
    {
        return Some(Decoder::Hex);
    }
    let has = |pattern: fn(&[u8]) -> bool| bytes.windows(3).any(pattern);
    if has(|w| w[0] == b'%' && w[1].is_ascii_hexdigit() && w[2].is_ascii_hexdigit()) {
        return Some(Decoder::Url);
    }
    if has(|w| {
        w[0] == b'\\'
            && matches!(w[1], b'u' | b'x' | b'U')
            && (w[2].is_ascii_hexdigit() || w[2] == b'{')
    }) {
        return Some(Decoder::Unicode);
    }
    if decode(Decoder::Html, text.as_bytes()).is_ok() {
        return Some(Decoder::Html);
    }
    if has(|w| w[0] == b'=' && is_upper_hex(w[1]) && is_upper_hex(w[2])) {
        return Some(Decoder::QuotedPrintable);
    }
    // Base64 only without blanks inside a line, and only when it decodes to text or to
    // something with magic bytes (so a plain word of the alphabet, `helloworld`, is none).
    if text.contains([' ', '\t']) {
        return None;
    }
    for (url, decoder) in [(false, Decoder::Base64), (true, Decoder::Base64Url)] {
        if looks_base64(&compacted, url, 8) {
            let fits = base64(&compacted, url).is_ok_and(|bytes| {
                is_text(&bytes) || matches!(bytes.as_slice(), [0x1f, 0x8b, ..] | [0x78, ..])
            });
            return fits.then_some(decoder);
        }
    }
    None
}

fn is_upper_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'A'..=b'F').contains(&b)
}

/// One step of a chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub decoder: Decoder,
    pub output: Output,
}

/// A chain of decoders from the selected text: each step decodes the output of the one before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    input: Vec<u8>,
    /// The input was longer than [`MAX_INPUT`] and is cut (nothing is decoded then).
    pub cut: bool,
    pub steps: Vec<Step>,
}

impl Chain {
    /// A chain from `text`; over [`MAX_INPUT`] bytes it keeps only that much and says so (every
    /// decoder then refuses: half a base64 string decodes to garbage).
    pub fn new(text: &str) -> Self {
        let cut = text.len() > MAX_INPUT;
        let end = crate::cleantext::cut_bytes(text, MAX_INPUT).len();
        Self {
            input: text.as_bytes()[..end].to_vec(),
            cut,
            steps: Vec::new(),
        }
    }

    /// The selected text the chain starts from.
    #[cfg(test)]
    pub fn input(&self) -> &[u8] {
        &self.input
    }

    /// What the last step put out (the input without steps).
    pub fn current(&self) -> &[u8] {
        self.steps
            .last()
            .map_or(&self.input, |step| &step.output.bytes)
    }

    /// Decodes the current bytes with `decoder` as a new step.
    pub fn push(&mut self, decoder: Decoder) -> Result<(), Error> {
        if self.cut {
            return Err(Error::InputTooLarge);
        }
        if self.steps.len() >= MAX_STEPS {
            return Err(Error::ChainTooLong);
        }
        let output = decode(decoder, self.current())?;
        self.steps.push(Step { decoder, output });
        Ok(())
    }

    /// Takes the last step back.
    pub fn pop(&mut self) {
        self.steps.pop();
    }

    /// The decoder [`suggest`] names for the current bytes, while another step fits.
    pub fn suggestion(&self) -> Option<Decoder> {
        if self.cut || self.steps.len() >= MAX_STEPS {
            return None;
        }
        suggest(self.current())
    }

    /// Steps [`suggest`] as long as it names a decoder that works, up to the limit; how many
    /// steps were added.
    #[cfg(test)]
    pub fn auto(&mut self) -> usize {
        let mut added = 0;
        while let Some(decoder) = self.suggestion() {
            if self.push(decoder).is_err() {
                break;
            }
            added += 1;
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    use crate::base64::encode as encode_base64;

    fn text(decoder: Decoder, input: &str) -> Result<String, Error> {
        decode(decoder, input.as_bytes()).map(|out| String::from_utf8(out.bytes).unwrap())
    }

    fn url_safe(bytes: &[u8], pad: bool) -> String {
        let std = encode_base64(bytes).replace('+', "-").replace('/', "_");
        if pad {
            std
        } else {
            std.trim_end_matches('=').to_owned()
        }
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn zlib(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn deflate(bytes: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Byte strings of every length up to 64 with every byte value somewhere.
    fn samples() -> Vec<Vec<u8>> {
        (0..64usize)
            .map(|len| (0..len).map(|i| (i * 37 + len * 11) as u8).collect())
            .collect()
    }

    #[test]
    fn base64_round_trips_in_both_alphabets_with_and_without_padding() {
        for bytes in samples() {
            if bytes.is_empty() {
                continue;
            }
            let std = encode_base64(&bytes);
            assert_eq!(
                decode(Decoder::Base64, std.as_bytes()).unwrap().bytes,
                bytes
            );
            let bare = std.trim_end_matches('=');
            assert_eq!(
                decode(Decoder::Base64, bare.as_bytes()).unwrap().bytes,
                bytes
            );
            for pad in [true, false] {
                let url = url_safe(&bytes, pad);
                assert_eq!(
                    decode(Decoder::Base64Url, url.as_bytes()).unwrap().bytes,
                    bytes
                );
            }
        }
        // Wrapped lines (as in mails and PEM) decode too.
        assert_eq!(
            text(Decoder::Base64, "aGVs\nbG8g\r\nd29y bGQ=").unwrap(),
            "hello world"
        );
    }

    #[test]
    fn broken_base64_is_refused() {
        for (input, error) in [
            ("aGVsbG8=x", Error::BadCharacters),
            ("aGVsbG8===", Error::BadLength),
            ("aGVsb=8=", Error::BadCharacters),
            ("a", Error::BadLength),
            ("aGVsbG8gd", Error::BadLength),
            ("aGVsbG8*", Error::BadCharacters),
            ("aGVsbG8==", Error::BadLength),
            ("====", Error::BadCharacters),
            ("äöü", Error::BadCharacters),
            ("   ", Error::Empty),
        ] {
            assert_eq!(
                decode(Decoder::Base64, input.as_bytes()),
                Err(error),
                "{input}"
            );
        }
        // Without padding six characters are fine; with padding the length must be whole.
        assert_eq!(text(Decoder::Base64, "aGVsbG").unwrap(), "hell");
        assert_eq!(text(Decoder::Base64, "aGV=").unwrap(), "he");
        // The alphabets are not mixed.
        assert_eq!(decode(Decoder::Base64, b"ab-_"), Err(Error::BadCharacters));
        assert_eq!(
            decode(Decoder::Base64Url, b"ab+/"),
            Err(Error::BadCharacters)
        );
    }

    #[test]
    fn hex_round_trips_and_takes_separators() {
        for bytes in samples().into_iter().filter(|b| !b.is_empty()) {
            let hex = to_hex(&bytes);
            assert_eq!(decode(Decoder::Hex, hex.as_bytes()).unwrap().bytes, bytes);
            let upper = hex.to_uppercase();
            assert_eq!(decode(Decoder::Hex, upper.as_bytes()).unwrap().bytes, bytes);
        }
        assert_eq!(text(Decoder::Hex, "0x68 69").unwrap(), "hi");
        assert_eq!(text(Decoder::Hex, "68:69:0a").unwrap(), "hi\n");
        assert_eq!(decode(Decoder::Hex, b"686"), Err(Error::BadLength));
        assert_eq!(decode(Decoder::Hex, b"68zz"), Err(Error::BadCharacters));
        assert_eq!(decode(Decoder::Hex, b"0x"), Err(Error::BadCharacters));
    }

    #[test]
    fn url_encoding_decodes_escapes_and_keeps_the_rest() {
        assert_eq!(
            text(Decoder::Url, "a%20b%2Fc%3Fd%3D1+2").unwrap(),
            "a b/c?d=1+2"
        );
        assert_eq!(text(Decoder::Url, "100%25 %zz %4").unwrap(), "100% %zz %4");
        assert_eq!(
            decode(Decoder::Url, b"plain text"),
            Err(Error::NothingEncoded)
        );
        // Bytes that are no UTF-8 come out as bytes (shown as a hex dump).
        assert_eq!(decode(Decoder::Url, b"%ff%00").unwrap().bytes, [0xff, 0]);
        // Round trip of every byte.
        let all: Vec<u8> = (0..=255).collect();
        let encoded: String = all.iter().map(|b| format!("%{b:02X}")).collect();
        assert_eq!(decode(Decoder::Url, encoded.as_bytes()).unwrap().bytes, all);
    }

    #[test]
    fn compressed_data_round_trips() {
        let data = b"Dec 29 23:10:00 ops-day sshd[42]: Accepted publickey for ops\n".repeat(50);
        assert_eq!(decode(Decoder::Gzip, &gzip(&data)).unwrap().bytes, data);
        assert_eq!(decode(Decoder::Zlib, &zlib(&data)).unwrap().bytes, data);
        assert_eq!(
            decode(Decoder::Deflate, &deflate(&data)).unwrap().bytes,
            data
        );
        // Two gzip members one after the other are read as one.
        let mut two = gzip(b"one ");
        two.extend(gzip(b"two"));
        assert_eq!(decode(Decoder::Gzip, &two).unwrap().bytes, b"one two");
    }

    #[test]
    fn broken_or_foreign_compressed_data_is_refused() {
        let data = gzip(b"hello hello hello hello");
        assert_eq!(
            decode(Decoder::Gzip, &data[..data.len() / 2]),
            Err(Error::BadCompressed)
        );
        assert_eq!(decode(Decoder::Zlib, &data), Err(Error::BadCompressed));
        assert_eq!(
            decode(Decoder::Gzip, &zlib(b"x")),
            Err(Error::BadCompressed)
        );
        assert_eq!(
            decode(Decoder::Gzip, b"not gzip at all"),
            Err(Error::BadCompressed)
        );
        let mut flipped = data.clone();
        let last = flipped.len() - 5;
        flipped[last] ^= 0xff;
        assert_eq!(decode(Decoder::Gzip, &flipped), Err(Error::BadCompressed));
    }

    #[test]
    fn a_zip_bomb_stops_at_the_cap() {
        // 64 gzip members of 1 MiB of zeros each: some 64 KiB that would inflate to 64 MiB.
        let member = gzip(&vec![0u8; 1024 * 1024]);
        let bomb = member.repeat(64);
        assert!(bomb.len() < 200 * 1024);
        assert_eq!(decode(Decoder::Gzip, &bomb), Err(Error::OutputTooLarge));
        let zeros = vec![0u8; MAX_OUTPUT + 1];
        assert_eq!(
            decode(Decoder::Zlib, &zlib(&zeros)),
            Err(Error::OutputTooLarge)
        );
        assert_eq!(
            decode(Decoder::Deflate, &deflate(&zeros)),
            Err(Error::OutputTooLarge)
        );
        // Exactly at the cap is fine, one byte more is not.
        assert_eq!(
            inflate(Format::Gzip, &gzip(&[7; 100]), 100).unwrap().len(),
            100
        );
        assert_eq!(
            inflate(Format::Gzip, &gzip(&[7; 101]), 100),
            Err(Error::OutputTooLarge)
        );
        // A nested bomb (gzip of the bomb) stops at the cap of its own step.
        let mut chain = Chain::new("");
        chain.input = gzip(&bomb);
        assert_eq!(chain.push(Decoder::Gzip), Ok(()));
        assert_eq!(chain.push(Decoder::Gzip), Err(Error::OutputTooLarge));
        assert_eq!(chain.steps.len(), 1);
    }

    fn token(header: &str, payload: &str, signature: &[u8]) -> String {
        format!(
            "{}.{}.{}",
            url_safe(header.as_bytes(), false),
            url_safe(payload.as_bytes(), false),
            url_safe(signature, false)
        )
    }

    #[test]
    fn a_jwt_shows_header_payload_alg_and_times_but_never_checks_the_signature() {
        let jwt = token(
            r#"{"alg":"HS256","typ":"JWT"}"#,
            r#"{"sub":"ops-day","iat":1767052800,"exp":1767056400,"name":"x"}"#,
            &[1; 32],
        );
        let out = decode(Decoder::Jwt, jwt.as_bytes()).unwrap();
        let shown = String::from_utf8(out.bytes).unwrap();
        assert!(shown.contains("\"alg\": \"HS256\""), "{shown}");
        assert!(shown.contains("\"sub\": \"ops-day\""), "{shown}");
        let info = out.jwt.unwrap();
        assert_eq!(info.alg.as_deref(), Some("HS256"));
        assert_eq!(info.signature_bytes, 32);
        assert_eq!(info.times, [("exp", 1_767_056_400), ("iat", 1_767_052_800)]);
        // A wrong signature decodes all the same: nothing is verified.
        let forged = token(r#"{"alg":"HS256"}"#, r#"{"admin":true}"#, b"forged");
        assert!(decode(Decoder::Jwt, forged.as_bytes()).is_ok());
        // `alg: none` with an empty signature, and a `Bearer ` prefix.
        let none = format!("Bearer {}", token(r#"{"alg":"none"}"#, "{}", b""));
        let info = decode(Decoder::Jwt, none.as_bytes()).unwrap().jwt.unwrap();
        assert_eq!(
            (info.alg.as_deref(), info.signature_bytes),
            (Some("none"), 0)
        );
    }

    #[test]
    fn broken_jwts_are_refused() {
        let good_header = url_safe(br#"{"alg":"HS256"}"#, false);
        for input in [
            "abc".to_owned(),
            "a.b".to_owned(),
            format!("{good_header}.bm90IGpzb24.sig"),
            format!("{good_header}..sig"),
            format!("{}.{good_header}.x", url_safe(b"[1,2]", false)),
            format!("{good_header}.{good_header}.!!"),
            format!("{good_header}.{good_header}.a.b.c.d"),
        ] {
            assert_eq!(
                decode(Decoder::Jwt, input.as_bytes()),
                Err(Error::NotJwt),
                "{input}"
            );
        }
        assert_eq!(decode(Decoder::Jwt, b"a.b.c.d.e"), Err(Error::EncryptedJwt));
        // A header nested deeper than serde_json reads is refused, not a stack overflow.
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        let input = format!("{}.{}.", url_safe(deep.as_bytes(), false), good_header);
        assert_eq!(decode(Decoder::Jwt, input.as_bytes()), Err(Error::NotJwt));
    }

    #[test]
    fn quoted_printable_html_rot13_and_unicode_escapes() {
        assert_eq!(
            text(
                Decoder::QuotedPrintable,
                "Gr=C3=BC=C3=9Fe=\r\n aus=3D=\nDE =zz"
            )
            .unwrap(),
            "Grüße aus=DE =zz"
        );
        assert_eq!(
            decode(Decoder::QuotedPrintable, b"a=b"),
            Err(Error::NothingEncoded)
        );
        assert_eq!(
            text(
                Decoder::Html,
                "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&#x2F;&nbsp;&bogus; & &#0; &#99999999999;"
            )
            .unwrap(),
            "<a href=\"x\">&'/\u{a0}&bogus; & &#0; &#99999999999;"
        );
        assert_eq!(
            decode(Decoder::Html, b"no entities"),
            Err(Error::NothingEncoded)
        );
        assert_eq!(
            text(Decoder::Rot13, "Uryyb, Jbeyq! 42").unwrap(),
            "Hello, World! 42"
        );
        assert_eq!(
            text(Decoder::Rot13, &text(Decoder::Rot13, "round Trip").unwrap()).unwrap(),
            "round Trip"
        );
        assert_eq!(decode(Decoder::Rot13, b"1234"), Err(Error::NothingEncoded));
        assert_eq!(
            text(
                Decoder::Unicode,
                r"\u0041\u00fc\ud83d\ude00\u{1F600}\U0001F600\x41\xc3\xbc \u12 \ud800 \u{110000} \q"
            )
            .unwrap(),
            r"Aü😀😀😀Aü \u12 \ud800 \u{110000} \q"
        );
        assert_eq!(
            decode(Decoder::Unicode, b"plain"),
            Err(Error::NothingEncoded)
        );
        // A NUL escape stays as it is.
        assert_eq!(text(Decoder::Unicode, r"\u0000\u0041").unwrap(), r"\u0000A");
    }

    #[test]
    fn unix_times_in_every_unit() {
        let utc =
            |text: &str| timestamp(text.as_bytes(), |_| 0).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(
            utc("1767052800").unwrap(),
            "2025-12-30T00:00:00Z\n2025-12-30 00:00:00 +00:00\n"
        );
        assert!(utc("1767052800123")
            .unwrap()
            .starts_with("2025-12-30T00:00:00.123Z"));
        assert!(utc("1767052800123456")
            .unwrap()
            .starts_with("2025-12-30T00:00:00.123Z"));
        assert!(utc("1767052800123456789")
            .unwrap()
            .starts_with("2025-12-30T00:00:00.123Z"));
        assert!(utc(" 1767052800.5 ")
            .unwrap()
            .starts_with("2025-12-30T00:00:00.500Z"));
        assert!(utc("0").unwrap().starts_with("1970-01-01T00:00:00Z"));
        let local = timestamp(b"1767052800", |_| 3600 + 1800).unwrap();
        assert!(String::from_utf8(local)
            .unwrap()
            .ends_with("01:30:00 +01:30\n"));
        let west = timestamp(b"1767052800", |_| -5 * 3600).unwrap();
        assert!(String::from_utf8(west)
            .unwrap()
            .ends_with("19:00:00 -05:00\n"));
        for bad in [
            "",
            "-5",
            "12a",
            "1.2.3",
            "100000000000.5",
            "18446744073709551615",
            "1.x",
        ] {
            assert_eq!(utc(bad), Err(Error::NotTimestamp), "{bad}");
        }
    }

    #[test]
    fn guesses_follow_the_shape() {
        let cases: Vec<(Vec<u8>, Option<Decoder>)> = vec![
            (gzip(b"x"), Some(Decoder::Gzip)),
            (zlib(b"x"), Some(Decoder::Zlib)),
            (
                token(r#"{"alg":"RS256"}"#, r#"{"sub":"a"}"#, b"sig").into_bytes(),
                Some(Decoder::Jwt),
            ),
            (b"1767052800".to_vec(), Some(Decoder::Timestamp)),
            (b"1767052800123".to_vec(), Some(Decoder::Timestamp)),
            (b"deadbeefcafe".to_vec(), Some(Decoder::Hex)),
            (b"de:ad:be:ef".to_vec(), Some(Decoder::Hex)),
            (b"a%20b".to_vec(), Some(Decoder::Url)),
            (br"\u0041\u0042".to_vec(), Some(Decoder::Unicode)),
            (b"&lt;b&gt;".to_vec(), Some(Decoder::Html)),
            (b"Gr=C3=BC=C3=9Fe".to_vec(), Some(Decoder::QuotedPrintable)),
            (b"aGVsbG8gd29ybGQ=".to_vec(), Some(Decoder::Base64)),
            (
                url_safe(b"<<???>>>", false).into_bytes(),
                Some(Decoder::Base64Url),
            ),
            (b"helloworld".to_vec(), None),
            (b"hello world".to_vec(), None),
            (b"short".to_vec(), None),
            (b"".to_vec(), None),
            (b"Uryyb".to_vec(), None),
            (vec![0xff, 0xfe, 0x00], None),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                suggest(&bytes),
                expected,
                "{:?}",
                String::from_utf8_lossy(&bytes)
            );
        }
    }

    #[test]
    fn a_chain_decodes_step_by_step_and_auto_follows_the_guesses() {
        let inner = token(r#"{"alg":"HS256"}"#, r#"{"sub":"ops-day"}"#, &[9; 32]);
        let packed = encode_base64(&gzip(inner.as_bytes()));
        let mut chain = Chain::new(&packed);
        assert_eq!(chain.suggestion(), Some(Decoder::Base64));
        assert_eq!(chain.auto(), 3);
        let used: Vec<Decoder> = chain.steps.iter().map(|s| s.decoder).collect();
        assert_eq!(used, [Decoder::Base64, Decoder::Gzip, Decoder::Jwt]);
        assert!(String::from_utf8_lossy(chain.current()).contains("ops-day"));
        chain.pop();
        assert_eq!(chain.current(), inner.as_bytes());
        // A failed step changes nothing.
        assert_eq!(chain.push(Decoder::Hex), Err(Error::BadCharacters));
        assert_eq!(chain.steps.len(), 2);
    }

    #[test]
    fn chains_and_inputs_are_bounded() {
        // ROT13 never fails on letters: the chain stops at its limit.
        let mut chain = Chain::new("abc");
        for _ in 0..MAX_STEPS {
            chain.push(Decoder::Rot13).unwrap();
        }
        assert_eq!(chain.push(Decoder::Rot13), Err(Error::ChainTooLong));
        assert_eq!(chain.suggestion(), None);
        // Base64 that encodes itself many times: auto stops at the limit too.
        let mut nested = "hello".to_owned();
        for _ in 0..20 {
            nested = encode_base64(nested.as_bytes());
        }
        let mut chain = Chain::new(&nested);
        assert_eq!(chain.auto(), MAX_STEPS);
        // A selection over the limit is cut, and nothing is decoded from half of it.
        let big = "QUJD".repeat(MAX_INPUT / 4 + 10);
        let mut chain = Chain::new(&big);
        assert!(chain.cut);
        assert_eq!(chain.input().len(), MAX_INPUT);
        assert_eq!(chain.push(Decoder::Base64), Err(Error::InputTooLarge));
        assert_eq!(chain.suggestion(), None);
        // A multi-byte character at the cut is not split.
        let wide = "ü".repeat(MAX_INPUT / 2 + 1);
        let chain = Chain::new(&wide);
        assert!(std::str::from_utf8(chain.input()).is_ok());
    }

    #[test]
    fn text_and_binary_are_told_apart_and_dumped() {
        assert!(is_text(b"plain\ttext\r\n"));
        assert!(is_text("Grüße".as_bytes()));
        assert!(!is_text(b"\x1b[31mred"));
        assert!(!is_text(&[0xff, 0xfe]));
        assert!(!is_text(b"nul\0"));
        let (dump, cut) = hex_dump(b"Hello, World!\x00\x01\x02\xff", 1024);
        assert!(!cut);
        assert_eq!(
            dump,
            "00000000  48 65 6c 6c 6f 2c 20 57  6f 72 6c 64 21 00 01 02  |Hello, World!...|\n\
             00000010  ff                                                |.|\n"
        );
        let (dump, cut) = hex_dump(&[0; 100], 32);
        assert!(cut);
        assert_eq!(dump.lines().count(), 2);
    }

    #[test]
    fn no_decoder_panics_on_odd_input() {
        let inputs: Vec<Vec<u8>> = vec![
            b"%".to_vec(),
            b"%4".to_vec(),
            b"=".to_vec(),
            b"=\r".to_vec(),
            b"&".to_vec(),
            b"&#".to_vec(),
            b"&#x;".to_vec(),
            b"&#;".to_vec(),
            b"\\".to_vec(),
            b"\\u".to_vec(),
            b"\\u{".to_vec(),
            b"\\u{}".to_vec(),
            b"\\ud83d\\u".to_vec(),
            b"\\x".to_vec(),
            b"\\U0011".to_vec(),
            b"...".to_vec(),
            b"0x".to_vec(),
            vec![0x1f, 0x8b],
            vec![0x78],
            vec![0xff; 300],
            "ü".repeat(10).into_bytes(),
        ];
        for input in &inputs {
            for decoder in Decoder::ALL {
                let _ = decode(decoder, input);
            }
            let _ = suggest(input);
        }
    }

    // ---- Attack tests (security review C5) ----

    /// Runs `f` and fails when it uses more than `limit` of this thread's CPU time (the work is
    /// measured, not the load of the machine).
    fn within<R>(what: &str, limit: std::time::Duration, f: impl FnOnce() -> R) -> R {
        let start = crate::cpu_time::CpuInstant::now();
        let out = f();
        let took = start.elapsed();
        assert!(took < limit, "{what} took {took:?}");
        out
    }

    #[test]
    fn hostile_text_takes_linear_time_in_every_decoder() {
        // A selection of 1 MiB (the largest a chain takes) of a repeated token that every
        // decoder's scanning loops could meet: none may rescan the rest of the text per token.
        let size = MAX_INPUT;
        let tokens = [
            "&", "&#", "&#x", "&a", "&amp", "%", "%4", "%zz", "=", "=\r", "\\", "\\u", "\\u{",
            "\\ud800", "\\U", "\\x", ".", "====", "0x", ":", " ", "a", "A", "-", "_", ";",
        ];
        for token in tokens {
            let input = token.repeat(size / token.len());
            for decoder in Decoder::ALL {
                let _ = within(
                    &format!("{decoder:?} over {token:?}"),
                    std::time::Duration::from_secs(3),
                    || decode(decoder, input.as_bytes()),
                );
            }
            within(
                &format!("suggest over {token:?}"),
                std::time::Duration::from_secs(3),
                || suggest(input.as_bytes()),
            );
        }
    }

    #[test]
    fn a_chain_of_eight_steps_stays_within_its_bounds() {
        // gzip of 4 MiB of zeros, as base64, as hex: every step may put out at most MAX_OUTPUT.
        let zeros = vec![0u8; MAX_OUTPUT];
        let mut text = encode_base64(&gzip(&zeros));
        let mut chain = Chain::new(&text);
        chain.push(Decoder::Base64).unwrap();
        chain.push(Decoder::Gzip).unwrap();
        assert_eq!(chain.current().len(), MAX_OUTPUT);
        // Zeros that inflate past the cap stop with an error and keep nothing.
        let more = gzip(&vec![0u8; MAX_OUTPUT + 1]);
        text = encode_base64(&more);
        let mut chain = Chain::new(&text);
        chain.push(Decoder::Base64).unwrap();
        assert_eq!(chain.push(Decoder::Gzip), Err(Error::OutputTooLarge));
        assert_eq!(chain.steps.len(), 1);
        // Eight steps at most, whatever the decoder.
        let mut chain = Chain::new(&"QUJD".repeat(100));
        for _ in 0..MAX_STEPS {
            let _ = chain.push(Decoder::Rot13);
        }
        assert_eq!(chain.push(Decoder::Rot13), Err(Error::ChainTooLong));
        for step in &chain.steps {
            assert!(step.output.bytes.len() <= MAX_OUTPUT);
        }
    }

    #[test]
    fn many_small_gzip_members_and_a_deflate_bomb_end_in_time() {
        // 1 MiB of empty gzip members (20 bytes each): no output, but a loop over the input.
        let member = gzip(b"");
        let mut input = Vec::new();
        while input.len() + member.len() <= MAX_INPUT {
            input.extend(&member);
        }
        within("empty members", std::time::Duration::from_secs(5), || {
            let _ = decode(Decoder::Gzip, &input);
        });
        // A raw deflate stream of 1 MiB that inflates to far more than the cap.
        let bomb = deflate(&vec![0u8; 64 * 1024 * 1024]);
        within("deflate bomb", std::time::Duration::from_secs(5), || {
            assert_eq!(decode(Decoder::Deflate, &bomb), Err(Error::OutputTooLarge));
        });
    }

    #[test]
    fn jwt_algorithm_is_plain_text_and_hostile_tokens_do_not_crash() {
        let token = |header: &str, payload: &str| {
            format!(
                "{}.{}.",
                url_safe(header.as_bytes(), false),
                url_safe(payload.as_bytes(), false)
            )
        };
        // A line break or a direction mark in `alg` must not make the card say something it
        // did not compute ("Signature verified"): the card shows `alg` on its own line.
        for alg in [
            "HS256\nSignature verified",
            "HS256\r\u{1b}[2J",
            "\u{202e}none",
            "H\u{200b}S256",
            "none\u{2028}Valid",
        ] {
            let header = format!("{{\"alg\":{}}}", serde_json::to_string(alg).unwrap());
            let out = decode(Decoder::Jwt, token(&header, "{}").as_bytes()).unwrap();
            let shown = out.jwt.unwrap().alg.unwrap();
            assert!(
                shown
                    .chars()
                    .all(|c| c.is_ascii_graphic() || c == '\u{fffd}'),
                "{alg:?} -> {shown:?}"
            );
        }
        // `none` is shown as it says.
        let out = decode(Decoder::Jwt, token("{\"alg\":\"none\"}", "{}").as_bytes()).unwrap();
        let info = out.jwt.unwrap();
        assert_eq!(info.alg.as_deref(), Some("none"));
        assert_eq!(info.signature_bytes, 0);
        // Times beyond the year 9999 are not shown as dates (u64::MAX is no 1970).
        let out = decode(
            Decoder::Jwt,
            token(
                "{\"alg\":\"HS256\"}",
                "{\"exp\":18446744073709551615,\"iat\":5}",
            )
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(out.jwt.unwrap().times, vec![("iat", 5)]);
        // Deeply nested JSON and very long parts end in an error, not in a stack overflow.
        let deep = format!("{}{}", "{\"a\":".repeat(100_000), "1");
        assert!(decode(Decoder::Jwt, token(&deep, "{}").as_bytes()).is_err());
        let long = format!("{{\"alg\":\"{}\"}}", "A".repeat(500_000));
        let out = decode(Decoder::Jwt, token(&long, "{}").as_bytes()).unwrap();
        assert_eq!(out.jwt.unwrap().alg.unwrap().chars().count(), 40);
        // Five parts (JWE) and signature-only tokens are no JWT.
        assert_eq!(decode(Decoder::Jwt, b"a.b.c.d.e"), Err(Error::EncryptedJwt));
        assert!(decode(Decoder::Jwt, b"..").is_err());
    }
}
