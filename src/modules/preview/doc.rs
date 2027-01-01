// SPDX-License-Identifier: GPL-3.0-or-later
//! The model of a preview: the bytes of a file as a [`Document`] (see the module docs of
//! `preview`). Pure functions of bytes; nothing here draws or reads a file.

use super::tree::{ParseError, Value};
use super::{csv, json, markdown, text, yaml};
use crate::graphics::decode::{self, Rgba};
use crate::graphics::Limits;

/// The most of a file that is read (the start; a log: the end).
pub const MAX_BYTES: usize = 8 << 20;
/// The setting `preview.max_size_mib` as (default, least, most).
pub const MIB_RANGE: (u32, u32, u32) = (8, 1, 8);
/// The smallest limit a setting may ask for.
pub const MIN_BYTES: usize = 64 << 10;
/// Hex dump: the first bytes of a binary file.
pub const HEX_BYTES: usize = 4096;
/// Markdown is drawn from its first lines only (every block is a widget).
pub const MD_LINES: usize = 20_000;
/// The largest image side and pixel count shown.
pub const IMAGE_SIDE: u32 = 4096;
pub const IMAGE_PIXELS: u64 = 8 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Json,
    Yaml,
    Csv,
    Tsv,
    Log,
    Text,
    Image,
    Binary,
}

#[derive(Clone, Debug)]
pub enum Body {
    /// Lines of text (`Document::lines`): plain text, logs, hex dumps, and the fall-back for a
    /// file that could not be read as what it claims to be.
    Text,
    Markdown(markdown::Document),
    Tree {
        value: Value,
        more_documents: bool,
    },
    Table(csv::Table),
    Image(Rgba),
    Refused(Refusal),
}

/// Why an image is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A format the decoder does not handle (the name is for the message).
    Format(&'static str),
    TooBig,
    /// Not a readable PNG (broken, or cut at the size limit).
    Broken,
}

#[derive(Clone, Debug)]
pub struct Document {
    pub kind: Kind,
    pub body: Body,
    /// The text of the file as lines (empty for images).
    pub lines: Vec<String>,
    /// Bytes the document was made from.
    pub bytes: usize,
    /// The file has more bytes than were read.
    pub truncated: bool,
    /// Bad bytes were replaced.
    pub lossy: bool,
    /// The file is UTF-16 (it has a byte order mark); its text was converted.
    pub utf16: bool,
    /// More lines than the limit.
    pub more_lines: bool,
    /// Lines cut at the length limit.
    pub cut_lines: usize,
    /// Why the structure of a JSON, YAML or CSV file is not shown.
    pub problem: Option<ParseError>,
    /// A limit cut the Markdown or the table.
    pub cut: bool,
}

/// The kind a file name suggests (`a.json`, `syslog`, `app.log.1`).
pub fn kind_of_name(name: &str) -> Kind {
    let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let mut parts: Vec<&str> = base.split('.').collect();
    // `app.log.1`, `syslog.1`: a rotation number does not count
    while parts.len() > 1
        && parts
            .last()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        parts.pop();
    }
    let ext = if parts.len() > 1 {
        parts.last().copied()
    } else {
        None
    };
    match ext {
        Some("md" | "markdown" | "mdown") => Kind::Markdown,
        Some("json") => Kind::Json,
        Some("yaml" | "yml") => Kind::Yaml,
        Some("csv") => Kind::Csv,
        Some("tsv" | "tab") => Kind::Tsv,
        Some("log" | "out" | "err") => Kind::Log,
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff") => {
            Kind::Image
        }
        None if matches!(
            parts.join(".").as_str(),
            "syslog" | "messages" | "dmesg" | "auth.log" | "kern.log" | "daemon.log"
        ) =>
        {
            Kind::Log
        }
        _ => Kind::Text,
    }
}

/// The image format `data` starts with, if it is one.
fn image_format(data: &[u8]) -> Option<&'static str> {
    Some(if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "PNG"
    } else if data.starts_with(b"\xff\xd8\xff") {
        "JPEG"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "GIF"
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "WebP"
    } else if data.starts_with(b"BM") && data.len() > 14 && data[6..10] == [0; 4] {
        "BMP"
    } else if data.starts_with(b"\0\0\x01\0") {
        "ICO"
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        "TIFF"
    } else {
        return None;
    })
}

/// The document of a file `name` whose first `data` bytes were read (at most [`MAX_BYTES`];
/// `truncated`: the file is longer).
pub fn parse(name: &str, data: &[u8], truncated: bool) -> Document {
    let data = &data[..data.len().min(MAX_BYTES)];
    let mut doc = Document {
        kind: Kind::Text,
        body: Body::Text,
        lines: Vec::new(),
        bytes: data.len(),
        truncated,
        lossy: false,
        utf16: false,
        more_lines: false,
        cut_lines: 0,
        problem: None,
        cut: false,
    };
    // UTF-16 text (Windows tools write it) is converted; everything below reads UTF-8.
    let converted = text::from_utf16(data, truncated);
    let data: &[u8] = match &converted {
        Some((utf8, lossy)) => {
            doc.utf16 = true;
            doc.lossy = *lossy;
            utf8
        }
        None => data,
    };
    let by_name = kind_of_name(name);
    let svg = by_name == Kind::Image && name.to_ascii_lowercase().ends_with(".svg");
    if let Some(format) = image_format(data) {
        doc.kind = Kind::Image;
        doc.body = image(data, format, truncated);
        return doc;
    }
    if svg || (by_name == Kind::Image && text::is_binary(data)) {
        doc.kind = Kind::Image;
        doc.body = Body::Refused(Refusal::Format(if svg { "SVG" } else { "image" }));
        return doc;
    }
    if text::is_binary(data) {
        doc.kind = Kind::Binary;
        doc.lines = text::hex_lines(data, HEX_BYTES);
        return doc;
    }
    let t = text::decode(data, truncated && !doc.utf16);
    doc.lossy |= t.lossy;
    doc.more_lines = t.more_lines;
    doc.cut_lines = t.cut_lines;
    doc.lines = t.lines;
    doc.kind = if by_name == Kind::Image {
        Kind::Text
    } else {
        by_name
    };
    // the source text for the parsers: the lines as they are shown (tabs expanded) are fine
    // for Markdown and YAML; JSON and CSV want the original characters, so join again
    let joined = || doc_text(&doc.lines);
    match doc.kind {
        Kind::Markdown => {
            let n = doc.lines.len().min(MD_LINES);
            let md = markdown::parse(&doc.lines[..n]);
            doc.cut = md.cut || n < doc.lines.len();
            doc.body = Body::Markdown(md);
        }
        Kind::Json => match json::parse(&joined()) {
            Ok(value) => {
                doc.body = Body::Tree {
                    value,
                    more_documents: false,
                }
            }
            Err(e) => doc.problem = Some(e),
        },
        Kind::Yaml => match yaml::parse(&joined()) {
            Ok((value, more_documents)) => {
                doc.body = Body::Tree {
                    value,
                    more_documents,
                }
            }
            Err(e) => doc.problem = Some(e),
        },
        Kind::Csv | Kind::Tsv => {
            // the raw text: tabs are cell borders here
            let (text, _) = text::utf8(data, truncated);
            let delimiter = if doc.kind == Kind::Tsv {
                '\t'
            } else {
                csv::detect(&text)
            };
            let mut table = csv::parse(&text, delimiter);
            for cell in table.rows.iter_mut().flatten() {
                *cell = csv::fit(text::clean_inline(cell));
            }
            doc.cut = table.cut;
            doc.body = Body::Table(table);
        }
        _ => {}
    }
    doc
}

fn doc_text(lines: &[String]) -> String {
    let mut s = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
    for l in lines {
        s.push_str(l);
        s.push('\n');
    }
    s
}

fn image(data: &[u8], format: &'static str, truncated: bool) -> Body {
    if format != "PNG" {
        return Body::Refused(Refusal::Format(format));
    }
    let limits = Limits {
        max_side: IMAGE_SIDE,
        max_pixels: IMAGE_PIXELS,
        png_alloc: 64 << 20,
        ..Limits::DEFAULT
    };
    match decode::png(data, &limits) {
        Ok(rgba) => Body::Image(rgba),
        Err(decode::Error::TooBig) => Body::Refused(Refusal::TooBig),
        Err(decode::Error::Invalid) if truncated => Body::Refused(Refusal::TooBig),
        Err(decode::Error::Invalid) => Body::Refused(Refusal::Broken),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tree;
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer
            .write_image_data(&vec![200; (w * h * 4) as usize])
            .unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn names_tell_the_kind() {
        for (n, k) in [
            ("a/README.md", Kind::Markdown),
            ("x.JSON", Kind::Json),
            ("c.yml", Kind::Yaml),
            ("d.csv", Kind::Csv),
            ("d.tsv", Kind::Tsv),
            ("app.log", Kind::Log),
            ("app.log.12", Kind::Log),
            ("/var/log/syslog", Kind::Log),
            ("/var/log/syslog.1", Kind::Log),
            ("dmesg.0", Kind::Log),
            ("auth.log.2", Kind::Log),
            ("data.1", Kind::Text),
            ("pic.jpeg", Kind::Image),
            ("notes", Kind::Text),
            ("1.2.3", Kind::Text),
            (".bashrc", Kind::Text),
        ] {
            assert_eq!(kind_of_name(n), k, "{n}");
        }
    }

    #[test]
    fn every_kind_becomes_its_body() {
        assert!(matches!(
            parse("a.md", b"# hi\n", false).body,
            Body::Markdown(_)
        ));
        assert!(matches!(
            parse("a.json", b"{\"a\":[1]}", false).body,
            Body::Tree { .. }
        ));
        assert!(matches!(
            parse("a.yaml", b"a: 1\n", false).body,
            Body::Tree { .. }
        ));
        let d = parse("a.csv", b"a;b\n1;2\n", false);
        assert!(matches!(&d.body, Body::Table(t) if t.delimiter == ';' && t.rows.len() == 2));
        assert!(matches!(parse("a.txt", b"x\n", false).body, Body::Text));
        let img = parse("a.png", &png(3, 2), false);
        assert!(matches!(&img.body, Body::Image(i) if (i.width, i.height) == (3, 2)));
    }

    #[test]
    fn a_broken_structured_file_falls_back_to_text_with_the_reason() {
        let d = parse("a.json", b"{\n\"a\": }\n", false);
        assert!(matches!(d.body, Body::Text));
        assert_eq!(d.problem.unwrap().line, 2);
        assert_eq!(d.lines.len(), 2);
        let d = parse("a.yaml", b"a: &x 1\n", false);
        assert_eq!(d.problem.unwrap().why, tree::Why::YamlReference);
    }

    #[test]
    fn other_images_and_hostile_pngs_are_refused_with_a_reason() {
        let d = parse("a.jpg", b"\xff\xd8\xff\xe0abc", false);
        assert!(matches!(d.body, Body::Refused(Refusal::Format("JPEG"))));
        assert!(matches!(
            parse("a.svg", b"<svg/>", false).body,
            Body::Refused(Refusal::Format("SVG"))
        ));
        // content wins over the name
        assert!(matches!(
            parse("a.txt", b"GIF89a....", false).body,
            Body::Refused(Refusal::Format("GIF"))
        ));
        let mut p = png(8, 8);
        let cut = p.len() - 20;
        p.truncate(cut);
        assert!(matches!(
            parse("a.png", &p, false).body,
            Body::Refused(Refusal::Broken)
        ));
        // a header that claims a huge picture; the data is tiny
        let mut big = png(8, 8);
        big[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        big[20..24].copy_from_slice(&60_000u32.to_be_bytes());
        assert!(matches!(
            parse("a.png", &big, false).body,
            Body::Refused(Refusal::TooBig | Refusal::Broken)
        ));
        let wide = png(4097, 1);
        assert!(matches!(
            parse("a.png", &wide, false).body,
            Body::Refused(Refusal::TooBig)
        ));
    }

    #[test]
    fn a_zlib_bomb_in_a_png_is_not_inflated() {
        // 1x1 header, then an IDAT that would inflate to 2 GiB of zeros
        let mut p = png(1, 1);
        let idat = p.windows(4).position(|w| w == b"IDAT").unwrap() - 4;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        std::io::Write::write_all(&mut z, &vec![0u8; 64 << 20]).unwrap();
        let z = z.finish().unwrap();
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(z.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"IDAT");
        chunk.extend_from_slice(&z);
        chunk.extend_from_slice(&0u32.to_be_bytes()); // wrong CRC
        p.truncate(idat);
        p.extend_from_slice(&chunk);
        let started = std::time::Instant::now();
        assert!(matches!(parse("a.png", &p, false).body, Body::Refused(_)));
        assert!(started.elapsed().as_secs() < 10);
    }

    #[test]
    fn binary_files_show_a_hex_head_and_hostile_text_stays_text() {
        let d = parse("blob.bin", &[0, 1, 2, 3, b'a'], false);
        assert_eq!(d.kind, Kind::Binary);
        assert!(d.lines[0].starts_with("00000000  00 01 02 03 61"));
        let d = parse("a.txt", "Grüße \u{202e}evil\u{0}".as_bytes(), false);
        assert_eq!(d.kind, Kind::Binary, "a NUL byte makes it binary");
        let d = parse("a.txt", "x \u{202e}evil\u{200b}\n".as_bytes(), false);
        assert_eq!(
            d.lines[0], "x \u{fffd}evil\u{fffd}",
            "bidi and zero-width characters are made visible"
        );
    }

    #[test]
    fn a_byte_order_mark_is_no_part_of_the_text_in_any_format() {
        let mut json = b"\xef\xbb\xbf".to_vec();
        json.extend_from_slice(br#"{"a": [1, 2]}"#);
        let d = parse("a.json", &json, false);
        assert!(d.problem.is_none(), "{:?}", d.problem);
        assert!(matches!(d.body, Body::Tree { .. }));
        let d = parse("a.yaml", b"\xef\xbb\xbfa: 1\n", false);
        assert!(d.problem.is_none() && matches!(d.body, Body::Tree { .. }));
        let d = parse("a.md", b"\xef\xbb\xbf# Title\n", false);
        assert!(matches!(d.body, Body::Markdown(_)));
        // The same file in UTF-16 (either byte order) is text, not a hex dump.
        for le in [true, false] {
            let text = "{\"name\": \"Grüße\"}\n";
            let mut bytes = if le {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&if le {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            let d = parse("a.json", &bytes, false);
            assert_eq!(d.kind, Kind::Json, "le={le}");
            assert!(
                d.problem.is_none() && matches!(d.body, Body::Tree { .. }),
                "le={le}"
            );
            assert_eq!(d.lines[0], "{\"name\": \"Grüße\"}");
            let d = parse("a.txt", &bytes, false);
            assert_eq!(d.kind, Kind::Text);
            assert!(!d.lossy);
        }
        // A cut UTF-16 file loses a half character at its end, not the whole text.
        let mut cut = vec![0xff, 0xfe];
        for unit in "ab\u{1F600}".encode_utf16() {
            cut.extend_from_slice(&unit.to_le_bytes());
        }
        cut.pop();
        let d = parse("a.txt", &cut, true);
        assert_eq!(d.lines, vec!["ab"]);
        // Without a byte order mark a file full of NULs stays binary.
        assert_eq!(parse("a.txt", b"a\0b\0c\0", false).kind, Kind::Binary);
    }

    #[test]
    fn hostile_documents_of_every_kind_finish_quickly_and_stay_bounded() {
        let mib = 1 << 20;
        let cases: Vec<(&str, Vec<u8>)> = vec![
            // YAML: an alias bomb and deep flow nesting.
            (
                "bomb.yaml",
                b"a: &a [x,x,x,x,x,x,x,x,x]\nb: &b [*a,*a,*a,*a,*a,*a,*a,*a,*a]\nc: &c [*b,*b,*b,*b,*b,*b,*b,*b,*b]\nd: &d [*c,*c,*c,*c,*c,*c,*c,*c,*c]\ne: &e [*d,*d,*d,*d,*d,*d,*d,*d,*d]\nf: &f [*e,*e,*e,*e,*e,*e,*e,*e,*e]\ng: [*f,*f,*f,*f,*f,*f,*f,*f,*f]\n".to_vec(),
            ),
            ("deep.yaml", "[".repeat(mib).into_bytes()),
            ("deep2.yaml", "- ".repeat(mib / 2).into_bytes()),
            ("keys.yaml", "? ".repeat(mib / 2).into_bytes()),
            ("merge.yaml", "<<: *x\n".repeat(100_000).into_bytes()),
            // JSON.
            ("deep.json", "[".repeat(mib).into_bytes()),
            ("deep2.json", "{\"a\":".repeat(mib / 6).into_bytes()),
            ("num.json", format!("[{}]", "9".repeat(mib)).into_bytes()),
            ("esc.json", format!("\"{}\"", "\\ud800".repeat(mib / 6)).into_bytes()),
            ("many.json", format!("[{}0]", "0,".repeat(mib / 2)).into_bytes()),
            ("dups.json", format!("{{{}\"z\":0}}", "\"a\":0,".repeat(mib / 6)).into_bytes()),
            // Markdown.
            ("quote.md", "> ".repeat(mib / 2).into_bytes()),
            ("list.md", "  - ".repeat(mib / 4).into_bytes()),
            ("link.md", "[".repeat(mib).into_bytes()),
            ("link2.md", "[a](".repeat(mib / 4).into_bytes()),
            ("emph.md", "*_".repeat(mib / 2).into_bytes()),
            ("emph2.md", "*a ".repeat(mib / 3).into_bytes()),
            ("tick.md", "`".repeat(mib).into_bytes()),
            ("tick2.md", "``a ".repeat(mib / 4).into_bytes()),
            ("table.md", format!("{}\n{}\n", "|a".repeat(mib / 4), "|-".repeat(mib / 4)).into_bytes()),
            ("html.md", "<a ".repeat(mib / 3).into_bytes()),
            ("fence.md", "```\n".repeat(mib / 4).into_bytes()),
            ("refs.md", "[a]: b\n".repeat(mib / 7).into_bytes()),
            ("heads.md", "# ".repeat(mib / 2).into_bytes()),
            // CSV and text.
            ("quote.csv", format!("\"{}", "a,\"\"".repeat(mib)).into_bytes()),
            ("commas.csv", ",".repeat(8 * mib).into_bytes()),
            ("rows.csv", "\n".repeat(8 * mib).into_bytes()),
            ("cr.csv", "a,b\r".repeat(mib).into_bytes()),
            ("line.txt", "e\u{301}".repeat(mib).into_bytes()),
            ("cr.log", "x\r".repeat(4 * mib).into_bytes()),
            ("tabs.log", "\t".repeat(4 * mib).into_bytes()),
            ("ansi.log", "\x1b[31m".repeat(mib).into_bytes()),
            ("osc.log", "\x1b]52;c;AAAA\x07".repeat(mib / 8).into_bytes()),
        ];
        for (name, data) in cases {
            let started = std::time::Instant::now();
            let d = parse(name, &data, false);
            let took = started.elapsed();
            assert!(took.as_secs() < 20, "{name}: {took:?}");
            assert!(
                d.lines.len() <= MD_LINES.max(crate::modules::preview::text::MAX_LINES),
                "{name}"
            );
            for line in d.lines.iter().take(1000) {
                assert!(
                    !line.chars().any(|c| c.is_control() && c != '\t'),
                    "{name}: a control character reaches the view: {line:?}"
                );
            }
        }
    }

    #[test]
    fn a_cut_file_says_so() {
        let d = parse("a.log", b"line1\nline2\n\xc3", true);
        assert!(d.truncated && !d.lossy);
        assert_eq!(d.lines, vec!["line1", "line2"]);
    }
}
