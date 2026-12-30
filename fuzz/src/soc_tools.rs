// SPDX-License-Identifier: GPL-3.0-or-later
//! The SOC tools: the decoders of a selection (`decoder.rs`) and the IOC search
//! (`iocs.rs`).
//!
//! `decoder`: the first byte picks one decoder (bit 7 clear: the byte modulo 13) or a chain
//! (bit 7 set: the low three bits give the number of decoders picked by the next bytes, the
//! rest is the selected text). Every result stays within the output limit, the byte decoders
//! never grow their input, ROT13 undoes itself, the hex dump keeps its size; the bytes after
//! the first are also encoded (base64 of both alphabets, hex, percent escapes, gzip, zlib,
//! deflate) and must decode to exactly themselves. A chain never has more steps than allowed
//! and taking a step back shows the step before.
//!
//! `ioc_search`: the input as text (also as defanged text): every value found is of its
//! kind (four decimal parts up to 255, IPv6 addresses parse, domains pass the domain rule, hashes are hex of their length, an
//! e-mail address has a domain), unique, counted, within the limits; refanging never makes a
//! text longer, and a value that refanging leaves alone reads back from its defanged form;
//! the exports have one line (CSV: plus the header) or one JSON object per value; the marks
//! of a terminal row are ordered, without overlaps, inside the row and of the kinds found.

use std::io::Write;

use crate::modules::soc::decoder::{self, Chain, Decoder, MAX_OUTPUT, MAX_STEPS};
use crate::modules::soc::iocs::{self, Format, Kind};

/// The most bytes a fuzz input feeds a decoder (keeps a run fast; the limits are tested in
/// the module's unit tests).
const MAX_FUZZ_INPUT: usize = 64 << 10;

pub fn decoder(data: &[u8]) {
    let [mode, rest @ ..] = data else {
        return;
    };
    let rest = &rest[..rest.len().min(MAX_FUZZ_INPUT)];
    if mode & 0x80 == 0 {
        let decoder = Decoder::ALL[usize::from(*mode) % Decoder::ALL.len()];
        one(decoder, rest);
        let _ = decoder::suggest(rest);
        round_trips(rest);
    } else {
        chain(usize::from(mode & 7) + 1, rest);
    }
}

fn one(decoder: Decoder, input: &[u8]) {
    let output = match decoder::decode(decoder, input) {
        Ok(output) => output,
        Err(error) => {
            assert!(!error.text().is_empty());
            return;
        }
    };
    let bytes = &output.bytes;
    assert!(
        bytes.len() <= MAX_OUTPUT,
        "{decoder:?}: {} bytes",
        bytes.len()
    );
    assert_eq!(output.jwt.is_some(), decoder == Decoder::Jwt);
    match decoder {
        Decoder::Base64 | Decoder::Base64Url => assert!(bytes.len() <= input.len() * 3 / 4 + 3),
        Decoder::Hex => assert!(bytes.len() <= input.len() / 2),
        Decoder::Url | Decoder::QuotedPrintable | Decoder::Html | Decoder::Unicode => {
            assert!(bytes.len() <= input.len(), "{decoder:?} grew")
        }
        Decoder::Rot13 => {
            assert_eq!(bytes.len(), input.len());
            let back = decoder::decode(Decoder::Rot13, bytes).expect("ROT13 of letters");
            assert_eq!(back.bytes, input);
        }
        _ => {}
    }
    let (dump, cut) = decoder::hex_dump(bytes, 4096);
    assert_eq!(cut, bytes.len() > 4096);
    assert_eq!(dump.lines().count(), bytes.len().min(4096).div_ceil(16));
    let _ = decoder::is_text(bytes);
}

/// `input` encoded in each format decodes to exactly `input`.
fn round_trips(input: &[u8]) {
    if input.is_empty() {
        return;
    }
    let check = |decoder: Decoder, encoded: &[u8]| {
        if encoded.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let output = decoder::decode(decoder, encoded)
            .unwrap_or_else(|error| panic!("{decoder:?} of its own encoding: {error:?}"));
        assert_eq!(output.bytes, input, "{decoder:?}");
    };
    let base64 = crate::plugin::file::encode_base64(input);
    check(Decoder::Base64, base64.as_bytes());
    let url_safe: String = base64
        .chars()
        .filter(|c| *c != '=')
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    check(Decoder::Base64Url, url_safe.as_bytes());
    let hex: String = input.iter().map(|b| format!("{b:02x}")).collect();
    check(Decoder::Hex, hex.as_bytes());
    let percent: String = input.iter().map(|b| format!("%{b:02X}")).collect();
    check(Decoder::Url, percent.as_bytes());
    let level = flate2::Compression::fast();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), level);
    gzip.write_all(input).expect("in memory");
    check(Decoder::Gzip, &gzip.finish().expect("in memory"));
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), level);
    zlib.write_all(input).expect("in memory");
    check(Decoder::Zlib, &zlib.finish().expect("in memory"));
    let mut deflate = flate2::write::DeflateEncoder::new(Vec::new(), level);
    deflate.write_all(input).expect("in memory");
    check(Decoder::Deflate, &deflate.finish().expect("in memory"));
}

/// A chain of `count` decoders (picked by the first bytes) over the rest as text, then the
/// suggestions as long as they work.
fn chain(count: usize, data: &[u8]) {
    let (picks, text) = data.split_at(count.min(data.len()));
    let text = String::from_utf8_lossy(text);
    let mut chain = Chain::new(&text);
    assert!(!chain.cut, "the fuzz input stays below the limit");
    for pick in picks.iter().chain(picks) {
        let decoder = Decoder::ALL[usize::from(*pick) % Decoder::ALL.len()];
        let before = chain.steps.len();
        match chain.push(decoder) {
            Ok(()) => assert_eq!(chain.steps.len(), before + 1),
            Err(_) => assert_eq!(chain.steps.len(), before),
        }
        assert!(chain.steps.len() <= MAX_STEPS);
        assert!(chain.current().len() <= MAX_OUTPUT);
    }
    while let Some(decoder) = chain.suggestion() {
        if chain.push(decoder).is_err() {
            break;
        }
        assert!(chain.steps.len() <= MAX_STEPS);
    }
    if chain.steps.len() >= 2 {
        let before = chain.steps[chain.steps.len() - 2].output.bytes.clone();
        chain.pop();
        assert_eq!(chain.current(), before.as_slice());
    }
    while !chain.steps.is_empty() {
        chain.pop();
    }
    assert_eq!(chain.current(), text.as_bytes());
}

pub fn ioc_search(data: &[u8]) {
    let text = String::from_utf8_lossy(&data[..data.len().min(MAX_FUZZ_INPUT)]);
    let refanged = iocs::refang(&text);
    assert!(refanged.len() <= text.len(), "refanging grew the text");
    let found = iocs::find(&text);
    assert!(found.iocs.len() <= iocs::MAX_IOCS);
    let mut seen = std::collections::HashSet::new();
    for ioc in &found.iocs {
        assert!(ioc.count >= 1);
        assert!(seen.insert((ioc.kind, ioc.value.clone())), "twice: {ioc:?}");
        assert!(!ioc.value.is_empty());
        assert!(
            ioc.value.chars().count() <= iocs::MAX_VALUE,
            "long value {:?}",
            ioc.kind
        );
        assert!(
            !ioc.value.chars().any(char::is_whitespace),
            "white space in {ioc:?}"
        );
        kind_holds(ioc.kind, &ioc.value);
        // A value refanging leaves alone reads back from its defanged form.
        if iocs::refang(&ioc.value) == ioc.value {
            let defanged = iocs::defang(ioc.kind, &ioc.value);
            assert!(
                iocs::refang(&defanged).eq_ignore_ascii_case(&ioc.value),
                "{ioc:?} defanged {defanged:?}"
            );
        }
    }
    let all: Vec<&iocs::Ioc> = found.iocs.iter().collect();
    let n = all.len();
    for defanged in [false, true] {
        let plain = iocs::export(&all, Format::Plain, defanged);
        assert_eq!(plain.lines().count(), n);
        let csv = iocs::export(&all, Format::Csv, defanged);
        assert_eq!(csv.lines().count(), n + 1);
        let json = iocs::export(&all, Format::Json, defanged);
        let list: serde_json::Value = serde_json::from_str(&json).expect("JSON export");
        assert_eq!(list.as_array().map(Vec::len), Some(n));
    }
    for line in text.lines().take(64) {
        let chars: Vec<char> = line.chars().take(1024).collect();
        let mut end = 0;
        for (range, kind) in iocs::row_marks(&chars) {
            assert!(range.start >= end && range.start < range.end && range.end <= chars.len());
            end = range.end;
            let value: String = chars[range].iter().collect();
            if kind != Kind::Url {
                kind_holds(kind, &value.to_ascii_lowercase());
            }
        }
    }
}

/// `value` is a value of `kind`.
fn kind_holds(kind: Kind, value: &str) {
    match kind {
        // Four decimal parts up to 255; leading zeros are kept as written (`198.051.100.58`).
        Kind::Ipv4 => {
            let parts: Vec<&str> = value.split('.').collect();
            assert!(
                parts.len() == 4
                    && parts.iter().all(|part| {
                        (1..=3).contains(&part.len())
                            && part.bytes().all(|b| b.is_ascii_digit())
                            && part.parse::<u16>().is_ok_and(|n| n <= 255)
                    }),
                "{value:?}"
            )
        }
        Kind::Ipv6 => assert!(value.parse::<std::net::Ipv6Addr>().is_ok(), "{value:?}"),
        Kind::Domain => assert!(iocs::is_domain(value), "{value:?}"),
        Kind::Email => {
            let (local, domain) = value.rsplit_once('@').expect("an @");
            assert!(!local.is_empty() && iocs::is_domain(domain), "{value:?}");
        }
        Kind::Url => assert!(value.contains(':'), "{value:?}"),
        Kind::Md5 | Kind::Sha1 | Kind::Sha256 | Kind::Sha512 => {
            let len = match kind {
                Kind::Md5 => 32,
                Kind::Sha1 => 40,
                Kind::Sha256 => 64,
                _ => 128,
            };
            assert!(
                value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit()),
                "{value:?}"
            );
        }
    }
}
