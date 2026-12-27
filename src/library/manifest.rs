// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina-library.toml`, the manifest at the top of a team library repository:
//!
//! ```toml
//! format = 1
//! name = "Ops team"
//! description = "Snippets, runbooks and rules of the ops team"
//! ```
//!
//! `format` says which layout the repository follows (see `layout.rs`); a library of a newer
//! format is shown but never applied or written to, so that an older Patina never mixes up a
//! layout it does not know. Unknown keys are ignored (a newer Patina may add some). A repository
//! without a manifest is a new, empty library: the first publish writes one.
//!
//! Reading never fails and never panics (the fuzz target `library_manifest` checks it).
//!
//! Plain Rust (the fuzz crate compiles it).

use crate::config::{self, Line, Value};

/// The layout version this Patina reads and writes.
pub const FORMAT: i64 = 1;
/// The largest manifest read.
pub const MAX_BYTES: usize = 16 << 10;
/// The longest description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub format: i64,
    pub name: String,
    pub description: String,
}

/// What reading the manifest gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Ok(Manifest),
    /// A layout newer than this Patina's: show, never apply or publish.
    Newer(i64),
    /// Not a manifest Patina can use (no `format`, a bad value, too large).
    Bad,
}

/// Reads the text of a manifest.
pub fn parse(text: &str) -> Read {
    if text.len() > MAX_BYTES {
        return Read::Bad;
    }
    let mut manifest = Manifest::default();
    let mut format = None;
    let mut top = true;
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        match config::parse_line(line) {
            Some(Line::Blank) => {}
            Some(Line::Table(_) | Line::TableArray(_)) => top = false,
            // An array of a newer Patina may go on over the next lines: skip them.
            Some(Line::ArrayStart(_, first)) => match config::scan_array(first, &lines[index..]) {
                Ok((_, used)) => index += used,
                Err(_) => return Read::Bad,
            },
            Some(Line::Pair(key, value)) if top => match (key.as_str(), value) {
                ("format", Value::Int(n)) if format.is_none() => format = Some(n),
                ("format", _) => return Read::Bad,
                ("name", Value::Str(name)) => {
                    manifest.name = super::layout::clean_name(&name).unwrap_or_default();
                }
                ("description", Value::Str(text)) => {
                    manifest.description =
                        crate::cleantext::one_line_max(&text, MAX_DESCRIPTION_CHARS);
                }
                _ => {}
            },
            Some(_) => {}
            None => return Read::Bad,
        }
    }
    match format {
        Some(n) if n > FORMAT => Read::Newer(n),
        Some(n) if n >= 1 => {
            manifest.format = n;
            Read::Ok(manifest)
        }
        _ => Read::Bad,
    }
}

/// The text of a manifest as Patina writes it.
pub fn serialize(manifest: &Manifest) -> String {
    let mut out = String::from("# A Patina team library (see docs/team-library.md in Patina).\n");
    out += &format!("format = {}\n", manifest.format.max(1));
    out += &format!("name = {}\n", config::quote(&manifest.name));
    if !manifest.description.is_empty() {
        out += &format!("description = {}\n", config::quote(&manifest.description));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_round_trips_and_newer_formats_are_kept_apart() {
        let manifest = Manifest {
            format: FORMAT,
            name: "Ops \"team\"".into(),
            description: "Shared things".into(),
        };
        assert_eq!(parse(&serialize(&manifest)), Read::Ok(manifest));
        assert_eq!(parse("format = 7\nname = \"x\"\n"), Read::Newer(7));
        assert_eq!(parse("name = \"x\"\n"), Read::Bad);
        assert_eq!(parse("format = \"1\"\n"), Read::Bad);
        assert_eq!(parse("format = 1\nformat = 2\n"), Read::Bad);
        assert_eq!(parse("format = 0\n"), Read::Bad);
        assert_eq!(parse("[[[\n"), Read::Bad);
        // Unknown keys and tables are ignored; a key in a table is not the top-level one.
        let Read::Ok(read) = parse("format = 1\nextra = true\n[more]\nname = \"no\"\n") else {
            panic!("readable");
        };
        assert_eq!(read.name, "");
        let Read::Ok(read) = parse("format = 1\nname = \"a\\nb\"\n") else {
            panic!("readable");
        };
        assert!(!read.name.contains('\n'));
        assert_eq!(parse(&"#".repeat(MAX_BYTES + 1)), Read::Bad);
    }
}
