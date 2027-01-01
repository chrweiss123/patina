// SPDX-License-Identifier: GPL-3.0-or-later
//! One-time codes (TOTP, RFC 6238) of password-manager entries, for "Copy" and "Show" in the
//! entries table. Data in, data out: the fields of the entry and the time come in, the code
//! and how long it stays valid go out.
//!
//! What is read, in this order:
//!
//! * `otp`: an `otpauth://totp/…?secret=…` URI (KeePassXC, Bitwarden exports), the query form
//!   of the KeeOtp plugin (`key=…&step=…&size=…`), or a bare Base32 secret;
//! * KeePass 2.47 and later: `TimeOtp-Secret-Base32`, `-Hex`, `-Base64` or `TimeOtp-Secret`
//!   (UTF-8) with `TimeOtp-Length`, `TimeOtp-Period` and `TimeOtp-Algorithm`;
//! * older KeePassXC: `TOTP Seed` with `TOTP Settings` (`30;6`, `30;S` for Steam).
//!
//! HMAC-SHA-1 is what nearly every service uses for TOTP (it is the algorithm of the code, not
//! a choice of Patina); SHA-256 and SHA-512 are taken when the entry names them. Every buffer
//! that holds the secret or the code is wiped when dropped, and no error names a value.

use aws_lc_rs::hmac;
use zeroize::Zeroizing;

/// The field names that hold a one-time code's secret (an entry "has" a code with one of them).
pub const SECRET_FIELDS: &[&str] = &[
    "otp",
    "TimeOtp-Secret-Base32",
    "TimeOtp-Secret-Hex",
    "TimeOtp-Secret-Base64",
    "TimeOtp-Secret",
    "TOTP Seed",
];

/// The other fields that shape the code (read together with the secret).
pub const SETTING_FIELDS: &[&str] = &[
    "TimeOtp-Length",
    "TimeOtp-Period",
    "TimeOtp-Algorithm",
    "TOTP Settings",
];

/// Whether `key` is a field [`code`] reads.
pub fn is_otp_field(key: &str) -> bool {
    SECRET_FIELDS.contains(&key) || SETTING_FIELDS.contains(&key)
}

/// Most bytes of a decoded secret.
const MAX_SECRET: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Digits(u32),
    /// Steam Guard: five characters of its own alphabet.
    Steam,
}

/// How a code is made, with its secret.
struct Params {
    secret: Zeroizing<Vec<u8>>,
    algorithm: Algorithm,
    format: Format,
    period: u64,
}

/// Why no code could be made (never with a value in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtpError {
    /// The entry has no one-time code.
    None,
    /// The entry names one that Patina cannot make (HOTP, an unknown algorithm, bad numbers).
    Unsupported,
    /// The secret is no valid Base32, hex or Base64.
    Malformed,
}

/// A one-time code and how many seconds it stays valid.
#[derive(Clone)]
pub struct Code {
    pub code: Zeroizing<String>,
    pub valid_for: u64,
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Code(***, {} s)", self.valid_for)
    }
}

/// The code of an entry with `fields` (name, value) at `now` (Unix seconds).
pub fn code(fields: &[(String, Zeroizing<Vec<u8>>)], now: u64) -> Result<Code, OtpError> {
    let params = params(fields)?;
    Ok(make(&params, now))
}

fn field<'a>(fields: &'a [(String, Zeroizing<Vec<u8>>)], key: &str) -> Option<&'a [u8]> {
    fields
        .iter()
        .find(|(name, value)| name == key && !value.is_empty())
        .map(|(_, value)| value.as_slice())
}

fn text_of(bytes: &[u8]) -> Result<&str, OtpError> {
    std::str::from_utf8(bytes)
        .map(str::trim)
        .map_err(|_| OtpError::Malformed)
}

fn params(fields: &[(String, Zeroizing<Vec<u8>>)]) -> Result<Params, OtpError> {
    if let Some(value) = field(fields, "otp") {
        let text = text_of(value)?;
        if let Some(rest) = strip_prefix_ignore_case(text, "otpauth://") {
            return from_uri(rest);
        }
        // A query has a name before its `=`; a Base32 secret only has `=` as padding, at the end.
        if text.trim_end_matches('=').contains('=') {
            return from_query(text);
        }
        return Ok(Params {
            secret: base32(text)?,
            algorithm: Algorithm::Sha1,
            format: Format::Digits(6),
            period: 30,
        });
    }
    let native = [
        ("TimeOtp-Secret-Base32", Encoding::Base32),
        ("TimeOtp-Secret-Hex", Encoding::Hex),
        ("TimeOtp-Secret-Base64", Encoding::Base64),
        ("TimeOtp-Secret", Encoding::Utf8),
    ];
    for (key, encoding) in native {
        let Some(value) = field(fields, key) else {
            continue;
        };
        let secret = decode(value, encoding)?;
        let number = |key: &str, default: u64| -> Result<u64, OtpError> {
            match field(fields, key) {
                None => Ok(default),
                Some(text) => text_of(text)?.parse().map_err(|_| OtpError::Unsupported),
            }
        };
        let digits = number("TimeOtp-Length", 6)?;
        let period = number("TimeOtp-Period", 30)?;
        let algorithm = match field(fields, "TimeOtp-Algorithm")
            .map(text_of)
            .transpose()?
        {
            None | Some("HMAC-SHA-1") => Algorithm::Sha1,
            Some("HMAC-SHA-256") => Algorithm::Sha256,
            Some("HMAC-SHA-512") => Algorithm::Sha512,
            Some(_) => return Err(OtpError::Unsupported),
        };
        return checked(secret, algorithm, digits, period, false);
    }
    if let Some(value) = field(fields, "TOTP Seed") {
        let secret = base32(text_of(value)?)?;
        let (period, steam, digits) =
            match field(fields, "TOTP Settings").map(text_of).transpose()? {
                None => (30, false, 6),
                Some(settings) => {
                    let (step, size) = settings.split_once(';').ok_or(OtpError::Unsupported)?;
                    let period = step.trim().parse().map_err(|_| OtpError::Unsupported)?;
                    let size = size.trim();
                    if size.eq_ignore_ascii_case("S") {
                        (period, true, 5)
                    } else {
                        (
                            period,
                            false,
                            size.parse().map_err(|_| OtpError::Unsupported)?,
                        )
                    }
                }
            };
        return checked(secret, Algorithm::Sha1, digits, period, steam);
    }
    Err(OtpError::None)
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// `totp/<label>?<query>` of an `otpauth://` URI.
fn from_uri(rest: &str) -> Result<Params, OtpError> {
    let (kind, rest) = rest.split_once('/').ok_or(OtpError::Malformed)?;
    if !kind.eq_ignore_ascii_case("totp") {
        return Err(OtpError::Unsupported);
    }
    let (_, query) = rest.split_once('?').ok_or(OtpError::Malformed)?;
    from_query(query)
}

/// The parameters of a query (`secret`/`key`, `digits`/`size`, `period`/`step`, `algorithm`/
/// `otpHashMode`, `encoder=steam`); unknown ones are passed over.
fn from_query(query: &str) -> Result<Params, OtpError> {
    let mut secret = None;
    let mut digits = 6u64;
    let mut period = 30u64;
    let mut algorithm = Algorithm::Sha1;
    let mut steam = false;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name = name.to_ascii_lowercase();
        // Only the parameters that are read are decoded: `issuer=100%` is no reason to refuse
        // the code.
        if !matches!(
            name.as_str(),
            "secret"
                | "key"
                | "digits"
                | "size"
                | "period"
                | "step"
                | "algorithm"
                | "otphashmode"
                | "encoder"
                | "type"
        ) {
            continue;
        }
        let value = percent_decoded(value)?;
        let text = value.as_str();
        match name.as_str() {
            "secret" | "key" => secret = Some(base32(text)?),
            "digits" | "size" => digits = text.parse().map_err(|_| OtpError::Unsupported)?,
            "period" | "step" => period = text.parse().map_err(|_| OtpError::Unsupported)?,
            "algorithm" | "otphashmode" => {
                algorithm = match text.to_ascii_uppercase().replace('-', "").as_str() {
                    "SHA1" => Algorithm::Sha1,
                    "SHA256" => Algorithm::Sha256,
                    "SHA512" => Algorithm::Sha512,
                    _ => return Err(OtpError::Unsupported),
                }
            }
            "encoder" => steam = text.eq_ignore_ascii_case("steam"),
            "type" if !text.eq_ignore_ascii_case("totp") => return Err(OtpError::Unsupported),
            _ => {}
        }
    }
    let secret = secret.ok_or(OtpError::Malformed)?;
    checked(
        secret,
        algorithm,
        if steam { 5 } else { digits },
        period,
        steam,
    )
}

fn checked(
    secret: Zeroizing<Vec<u8>>,
    algorithm: Algorithm,
    digits: u64,
    period: u64,
    steam: bool,
) -> Result<Params, OtpError> {
    if secret.is_empty() {
        return Err(OtpError::Malformed);
    }
    if !(1..=3600).contains(&period) {
        return Err(OtpError::Unsupported);
    }
    let format = if steam {
        Format::Steam
    } else if (6..=10).contains(&digits) {
        Format::Digits(digits as u32)
    } else {
        return Err(OtpError::Unsupported);
    };
    Ok(Params {
        secret,
        algorithm,
        format,
        period,
    })
}

/// `%XX` decoded into a wiped string (`+` stays: Base32 has none).
fn percent_decoded(text: &str) -> Result<Zeroizing<String>, OtpError> {
    let bytes = text.as_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3).ok_or(OtpError::Malformed)?;
            let high = hex_digit(hex[0]).ok_or(OtpError::Malformed)?;
            let low = hex_digit(hex[1]).ok_or(OtpError::Malformed)?;
            out.push((high << 4) | low);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    let text = std::str::from_utf8(&out).map_err(|_| OtpError::Malformed)?;
    Ok(Zeroizing::new(text.to_owned()))
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Encoding {
    Base32,
    Hex,
    Base64,
    Utf8,
}

fn decode(value: &[u8], encoding: Encoding) -> Result<Zeroizing<Vec<u8>>, OtpError> {
    match encoding {
        Encoding::Base32 => base32(text_of(value)?),
        Encoding::Hex => {
            let text: Zeroizing<Vec<u8>> =
                Zeroizing::new(text_of(value)?.bytes().filter(|b| *b != b' ').collect());
            if !text.len().is_multiple_of(2) || text.len() / 2 > MAX_SECRET {
                return Err(OtpError::Malformed);
            }
            let mut out = Zeroizing::new(Vec::with_capacity(text.len() / 2));
            for pair in text.chunks(2) {
                let high = hex_digit(pair[0]).ok_or(OtpError::Malformed)?;
                let low = hex_digit(pair[1]).ok_or(OtpError::Malformed)?;
                out.push((high << 4) | low);
            }
            Ok(out)
        }
        Encoding::Base64 => {
            let text = text_of(value)?;
            let mut out = Zeroizing::new(Vec::with_capacity(text.len()));
            if !crate::modules::secrets::providers::kdbx::base64::decode_into(
                text.as_bytes(),
                &mut out,
                MAX_SECRET,
            ) {
                return Err(OtpError::Malformed);
            }
            Ok(out)
        }
        Encoding::Utf8 => {
            if value.len() > MAX_SECRET {
                return Err(OtpError::Malformed);
            }
            Ok(Zeroizing::new(value.to_vec()))
        }
    }
}

/// RFC 4648 Base32, case ignored, blanks, dashes and `=` padding passed over.
fn base32(text: &str) -> Result<Zeroizing<Vec<u8>>, OtpError> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len() * 5 / 8 + 1));
    let mut buffer: u64 = 0;
    let mut bits = 0u32;
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a',
            b'2'..=b'7' => c - b'2' + 26,
            b' ' | b'-' | b'=' => continue,
            _ => return Err(OtpError::Malformed),
        };
        buffer = (buffer << 5) | u64::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
        if out.len() > MAX_SECRET {
            return Err(OtpError::Malformed);
        }
    }
    if out.is_empty() {
        return Err(OtpError::Malformed);
    }
    Ok(out)
}

const STEAM: &[u8; 26] = b"23456789BCDFGHJKMNPQRTVWXY";

fn make(params: &Params, now: u64) -> Code {
    let counter = now / params.period;
    let algorithm = match params.algorithm {
        Algorithm::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        Algorithm::Sha256 => hmac::HMAC_SHA256,
        Algorithm::Sha512 => hmac::HMAC_SHA512,
    };
    let key = hmac::Key::new(algorithm, &params.secret);
    let tag = hmac::sign(&key, &counter.to_be_bytes());
    let mac = tag.as_ref();
    let offset = usize::from(mac[mac.len() - 1] & 0x0f);
    let mut value = (u32::from(mac[offset] & 0x7f) << 24)
        | (u32::from(mac[offset + 1]) << 16)
        | (u32::from(mac[offset + 2]) << 8)
        | u32::from(mac[offset + 3]);
    let mut code = Zeroizing::new(String::with_capacity(10));
    match params.format {
        Format::Digits(digits) => {
            let modulo = 10u64.pow(digits);
            let number = u64::from(value) % modulo;
            let text = Zeroizing::new(format!("{number:0width$}", width = digits as usize));
            code.push_str(&text);
        }
        Format::Steam => {
            for _ in 0..5 {
                code.push(char::from(STEAM[(value % 26) as usize]));
                value /= 26;
            }
        }
    }
    Code {
        code,
        valid_for: params.period - now % params.period,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> Vec<(String, Zeroizing<Vec<u8>>)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Zeroizing::new(v.as_bytes().to_vec())))
            .collect()
    }

    /// The test vectors of RFC 6238 (appendix B), 8 digits.
    #[test]
    fn rfc_6238_vectors() {
        let sha1 = "12345678901234567890";
        let sha256 = "12345678901234567890123456789012";
        let sha512 = "1234567890123456789012345678901234567890123456789012345678901234";
        let cases = [
            (59, "HMAC-SHA-1", sha1, "94287082"),
            (59, "HMAC-SHA-256", sha256, "46119246"),
            (59, "HMAC-SHA-512", sha512, "90693936"),
            (1111111109, "HMAC-SHA-1", sha1, "07081804"),
            (1111111109, "HMAC-SHA-256", sha256, "68084774"),
            (1111111109, "HMAC-SHA-512", sha512, "25091201"),
            (20000000000, "HMAC-SHA-1", sha1, "65353130"),
            (20000000000, "HMAC-SHA-256", sha256, "77737706"),
            (20000000000, "HMAC-SHA-512", sha512, "47863826"),
        ];
        for (time, algorithm, secret, want) in cases {
            let got = code(
                &fields(&[
                    ("TimeOtp-Secret", secret),
                    ("TimeOtp-Length", "8"),
                    ("TimeOtp-Algorithm", algorithm),
                ]),
                time,
            )
            .unwrap();
            assert_eq!(got.code.as_str(), want, "{time} {algorithm}");
        }
    }

    #[test]
    fn every_way_of_writing_the_secret_gives_the_same_code() {
        // "12345678901234567890" in Base32, hex and Base64.
        let b32 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let want = code(&fields(&[("TimeOtp-Secret", "12345678901234567890")]), 59)
            .unwrap()
            .code
            .to_string();
        assert_eq!(want, "287082");
        let forms = [
            vec![(
                "otp",
                format!("otpauth://totp/Example:ops?secret={b32}&issuer=Example"),
            )],
            vec![(
                "otp",
                format!(
                    "OTPAUTH://TOTP/x?secret={}&digits=6&period=30&algorithm=SHA1",
                    b32.to_lowercase()
                ),
            )],
            vec![("otp", format!("key={b32}&step=30&size=6"))],
            vec![("otp", "gezd gnbv gy3t qojq gezd gnbv gy3t qojq".to_owned())],
            vec![("TimeOtp-Secret-Base32", b32.to_owned())],
            vec![(
                "TimeOtp-Secret-Hex",
                "3132333435363738393031323334353637383930".to_owned(),
            )],
            vec![(
                "TimeOtp-Secret-Base64",
                "MTIzNDU2Nzg5MDEyMzQ1Njc4OTA=".to_owned(),
            )],
            vec![
                ("TOTP Seed", b32.to_owned()),
                ("TOTP Settings", "30;6".to_owned()),
            ],
        ];
        for form in forms {
            let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let got = code(&fields(&pairs), 59).unwrap();
            assert_eq!(got.code.as_str(), want, "{pairs:?}");
            assert_eq!(got.valid_for, 1);
        }
    }

    #[test]
    fn a_padded_bare_secret_and_odd_unread_parameters_do_not_spoil_the_code() {
        // 32 bytes in Base32 end in `====`; it is a secret, not a query.
        let padded = base32_of(&[7u8; 32]);
        assert!(padded.ends_with('='));
        let bare = code(&fields(&[("otp", &padded)]), 59).unwrap();
        let uri = code(
            &fields(&[("otp", &format!("otpauth://totp/x?secret={padded}"))]),
            59,
        )
        .unwrap();
        assert_eq!(bare.code.as_str(), uri.code.as_str());
        // A `%` that is no escape, or bytes that are no UTF-8, in a parameter nobody reads.
        for odd in ["issuer=100%", "issuer=%ZZ", "issuer=%FF%FE", "image=%"] {
            let text = format!("otpauth://totp/x?secret={padded}&{odd}");
            let got = code(&fields(&[("otp", &text)]), 59).unwrap();
            assert_eq!(got.code.as_str(), bare.code.as_str(), "{odd}");
        }
        // Read parameters stay strict.
        assert_eq!(
            code(
                &fields(&[("otp", "otpauth://totp/x?secret=GEZDGNBV&digits=%ZZ")]),
                0
            )
            .err(),
            Some(OtpError::Malformed)
        );
    }

    fn base32_of(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let mut out = String::new();
        let (mut buffer, mut bits) = (0u32, 0);
        for byte in bytes {
            buffer = (buffer << 8) | u32::from(*byte);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
            }
            buffer &= (1 << bits) - 1;
        }
        if bits > 0 {
            out.push(char::from(ALPHABET[((buffer << (5 - bits)) & 31) as usize]));
        }
        while !out.len().is_multiple_of(8) {
            out.push('=');
        }
        out
    }

    #[test]
    fn steam_codes_use_their_alphabet() {
        let got = code(
            &fields(&[(
                "otp",
                "otpauth://totp/Steam:ops?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&encoder=steam",
            )]),
            59,
        )
        .unwrap();
        assert_eq!(got.code.len(), 5);
        assert!(got.code.bytes().all(|b| STEAM.contains(&b)));
        let legacy = code(
            &fields(&[
                ("TOTP Seed", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"),
                ("TOTP Settings", "30;S"),
            ]),
            59,
        )
        .unwrap();
        assert_eq!(legacy.code.as_str(), got.code.as_str());
    }

    #[test]
    fn what_cannot_be_made_says_so_without_a_value() {
        assert_eq!(
            code(&fields(&[("Notes", "x")]), 0).err(),
            Some(OtpError::None)
        );
        assert_eq!(
            code(
                &fields(&[("otp", "otpauth://hotp/x?secret=GEZDGNBV&counter=1")]),
                0
            )
            .err(),
            Some(OtpError::Unsupported)
        );
        assert_eq!(
            code(&fields(&[("otp", "otpauth://totp/x?secret=GEZ1")]), 0).err(),
            Some(OtpError::Malformed)
        );
        assert_eq!(
            code(
                &fields(&[("otp", "otpauth://totp/x?secret=GEZDGNBV&digits=4")]),
                0
            )
            .err(),
            Some(OtpError::Unsupported)
        );
        assert_eq!(
            code(
                &fields(&[("otp", "otpauth://totp/x?secret=GEZDGNBV&period=0")]),
                0
            )
            .err(),
            Some(OtpError::Unsupported)
        );
        assert_eq!(
            code(
                &fields(&[("otp", "otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5")]),
                0
            )
            .err(),
            Some(OtpError::Unsupported)
        );
        assert_eq!(
            code(&fields(&[("otp", "otpauth://totp/x?issuer=x")]), 0).err(),
            Some(OtpError::Malformed)
        );
        assert_eq!(
            code(&fields(&[("otp", "otpauth://totp/x?secret=%ZZ")]), 0).err(),
            Some(OtpError::Malformed)
        );
        let long = "A".repeat(MAX_SECRET * 2);
        assert_eq!(
            code(&fields(&[("TimeOtp-Secret-Base32", &long)]), 0).err(),
            Some(OtpError::Malformed)
        );
        let got = code(&fields(&[("otp", "GEZDGNBVGY3TQOJQ")]), 100).unwrap();
        assert_eq!(format!("{got:?}"), "Code(***, 20 s)");
        assert!(is_otp_field("otp") && is_otp_field("TOTP Settings") && !is_otp_field("Password"));
    }
}
