// SPDX-License-Identifier: GPL-3.0-or-later
//! The file format "Patina evidence log 1": UTF-8 text, one record per line.
//!
//! ```text
//! # Patina evidence log 1
//! # Started: 2026-12-25T09:59:58.000Z
//! # Pane: web-1
//! # Host: db-live-1.example.com
//! # User: root
//! # Patina: 0.13.0
//! 2026-12-25T10:00:01.123Z $ ls -la /etc
//! 2026-12-25T10:00:01.130Z | total 120
//! 2026-12-25T10:00:01.300Z = 0 177
//! 2026-12-25T10:00:09.500Z @ host db-live-2
//! 2026-12-25T10:00:15.000Z ! input at a password prompt not recorded
//! # Ended: 2026-12-25T10:01:00.000Z
//! ```
//!
//! A record is `<stamp> <kind>[ <text>]`; the stamp is UTC with milliseconds (24 characters).
//! Kinds: `$` command (first line), `>` further line of the same command, `|` output line,
//! `+` continuation of a very long output line, `=` end (`<exit|-> <milliseconds|->`),
//! `@` context (`host`, `user` or `pane` and the value), `!` note. Texts never hold control
//! characters other than tab, nor characters that reorder text. The writer is strict; the
//! reader (stage 3) is lenient.

use super::Context;

/// The first line of every evidence log.
pub const MAGIC: &str = "# Patina evidence log 1";
/// The note written once per switch to a full-screen program.
pub const NOTE_FULL_SCREEN: &str = "full-screen program: output not recorded";
/// The note written where the input after a password prompt was left out.
pub const NOTE_SECRET: &str = "input at a password prompt not recorded";
/// The note written when the recording ended on its own; the reason follows.
pub const NOTE_STOPPED: &str = "stopped early: ";

/// Milliseconds since the epoch (UTC).
pub type Millis = u64;

/// `2026-12-25T10:00:01.123Z`: the UTC stamp of a record.
pub fn stamp(ms: Millis) -> String {
    let (year, month, day, hour, minute, second) = crate::clock::civil(ms / 1000);
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{:03}Z",
        ms % 1000
    )
}

/// What an `@` record names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextKey {
    Host,
    User,
    Pane,
}

impl ContextKey {
    /// The word in the file.
    pub fn word(self) -> &'static str {
        match self {
            ContextKey::Host => "host",
            ContextKey::User => "user",
            ContextKey::Pane => "pane",
        }
    }
}

/// One record of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// A command started; its text may hold line breaks (written as `$` and `>` lines).
    Command { at: Millis, text: String },
    /// A line of output.
    Output { at: Millis, text: String },
    /// More of the previous output line (it was longer than the line limit).
    More { at: Millis, text: String },
    /// The command ended: exit code and duration, where known.
    End {
        at: Millis,
        exit: Option<i32>,
        millis: Option<u64>,
    },
    /// The host, user or pane changed.
    Context {
        at: Millis,
        key: ContextKey,
        value: String,
    },
    /// Something the reader should know (fixed English texts).
    Note { at: Millis, text: String },
}

impl Record {
    /// When the record happened.
    pub fn at(&self) -> Millis {
        match self {
            Record::Command { at, .. }
            | Record::Output { at, .. }
            | Record::More { at, .. }
            | Record::End { at, .. }
            | Record::Context { at, .. }
            | Record::Note { at, .. } => *at,
        }
    }
}

/// The lines at the top of a log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub started: Option<Millis>,
    pub pane: Option<String>,
    pub host: Option<String>,
    pub user: Option<String>,
    pub patina: Option<String>,
}

impl Header {
    /// A header for a recording that starts now (`started`) in `context`, by this Patina.
    pub fn new(started: Millis, context: &Context) -> Header {
        Header {
            started: Some(started),
            pane: context.pane.clone(),
            host: context.host.clone(),
            user: context.user.clone(),
            patina: Some(env!("CARGO_PKG_VERSION").to_owned()),
        }
    }

    /// The context the header names.
    pub fn context(&self) -> Context {
        Context {
            pane: self.pane.clone(),
            host: self.host.clone(),
            user: self.user.clone(),
        }
        .cleaned()
    }
}

/// Text as it may stand in a record: no control characters except tab, nothing that reorders
/// text, no line breaks.
pub fn clean_text(text: &str) -> String {
    text.chars()
        .filter(|c| *c == '\t' || !(c.is_control() || crate::cleantext::is_bidi_control(*c)))
        .collect()
}

/// [`MAGIC`] and the header's key lines (missing values are left out).
pub fn header_text(header: &Header) -> String {
    let mut out = String::from(MAGIC);
    out.push('\n');
    let mut key = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            out += "# ";
            out += name;
            out += ": ";
            out += &value;
            out.push('\n');
        }
    };
    key("Started", header.started.map(stamp));
    let clean = |value: &Option<String>| value.as_deref().and_then(super::clean_value);
    key("Pane", clean(&header.pane));
    key("Host", clean(&header.host));
    key("User", clean(&header.user));
    key("Patina", clean(&header.patina));
    out
}

/// One line of a record.
fn line(out: &mut String, at: Millis, kind: char, text: &str) {
    *out += &stamp(at);
    out.push(' ');
    out.push(kind);
    let text = clean_text(text);
    if !text.is_empty() {
        out.push(' ');
        *out += &text;
    }
    out.push('\n');
}

/// Appends the line (or lines) of `record` to `out`, each with its line end.
pub fn write_record(record: &Record, out: &mut String) {
    match record {
        Record::Command { at, text } => {
            for (index, part) in text.split('\n').enumerate() {
                line(out, *at, if index == 0 { '$' } else { '>' }, part);
            }
        }
        Record::Output { at, text } => line(out, *at, '|', text),
        Record::More { at, text } => line(out, *at, '+', text),
        Record::End { at, exit, millis } => {
            let exit = exit.map_or_else(|| "-".to_owned(), |code| code.to_string());
            let millis = millis.map_or_else(|| "-".to_owned(), |ms| ms.to_string());
            line(out, *at, '=', &format!("{exit} {millis}"));
        }
        Record::Context { at, key, value } => line(
            out,
            *at,
            '@',
            &format!("{} {}", key.word(), crate::cleantext::one_line(value)),
        ),
        Record::Note { at, text } => line(out, *at, '!', text),
    }
}

/// `# Ended: <stamp>` with its line end.
pub fn footer_text(ended: Millis) -> String {
    format!("# Ended: {}\n", stamp(ended))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-25T10:00:01.123Z
    const AT: Millis = 1_798_192_801_123;

    fn written(record: Record) -> String {
        let mut out = String::new();
        write_record(&record, &mut out);
        out
    }

    #[test]
    fn stamps_are_utc_with_milliseconds() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(stamp(AT), "2026-12-25T10:00:01.123Z");
        // A leap day and the last millisecond of a day.
        let leap = crate::clock::unix_from_civil(2028, 2, 29, 23, 59, 59).unwrap();
        assert_eq!(stamp(leap * 1000 + 999), "2028-02-29T23:59:59.999Z");
        assert_eq!(stamp(AT).len(), 24);
    }

    #[test]
    fn every_record_kind_is_one_line_or_more() {
        assert_eq!(
            written(Record::Command {
                at: AT,
                text: "ls -la /etc".into()
            }),
            "2026-12-25T10:00:01.123Z $ ls -la /etc\n"
        );
        assert_eq!(
            written(Record::Command {
                at: AT,
                text: "for i in 1 2; do\necho $i; done".into()
            }),
            "2026-12-25T10:00:01.123Z $ for i in 1 2; do\n2026-12-25T10:00:01.123Z > echo $i; done\n"
        );
        assert_eq!(
            written(Record::Output {
                at: AT,
                text: "total 120".into()
            }),
            "2026-12-25T10:00:01.123Z | total 120\n"
        );
        // An empty text writes no trailing blank.
        assert_eq!(
            written(Record::Output {
                at: AT,
                text: String::new()
            }),
            "2026-12-25T10:00:01.123Z |\n"
        );
        assert_eq!(
            written(Record::More {
                at: AT,
                text: "rest".into()
            }),
            "2026-12-25T10:00:01.123Z + rest\n"
        );
        assert_eq!(
            written(Record::End {
                at: AT,
                exit: Some(0),
                millis: Some(177)
            }),
            "2026-12-25T10:00:01.123Z = 0 177\n"
        );
        assert_eq!(
            written(Record::End {
                at: AT,
                exit: None,
                millis: None
            }),
            "2026-12-25T10:00:01.123Z = - -\n"
        );
        assert_eq!(
            written(Record::End {
                at: AT,
                exit: Some(-1),
                millis: Some(5)
            }),
            "2026-12-25T10:00:01.123Z = -1 5\n"
        );
        assert_eq!(
            written(Record::Context {
                at: AT,
                key: ContextKey::Host,
                value: "db-live-2".into()
            }),
            "2026-12-25T10:00:01.123Z @ host db-live-2\n"
        );
        assert_eq!(
            written(Record::Note {
                at: AT,
                text: NOTE_SECRET.into()
            }),
            "2026-12-25T10:00:01.123Z ! input at a password prompt not recorded\n"
        );
    }

    #[test]
    fn texts_never_carry_controls_or_line_breaks() {
        let text = written(Record::Output {
            at: AT,
            text: "a\rb\u{1b}[31mc\td\u{202e}e\u{85}f".into(),
        });
        assert_eq!(text, "2026-12-25T10:00:01.123Z | ab[31mc\tdef\n");
        let text = written(Record::Context {
            at: AT,
            key: ContextKey::User,
            value: "ro\not".into(),
        });
        assert_eq!(text, "2026-12-25T10:00:01.123Z @ user ro ot\n");
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn the_header_names_what_is_known_and_the_footer_the_end() {
        let header = Header {
            started: Some(AT),
            pane: Some("web-1".into()),
            host: Some("db-live-1\n\u{202e}x".into()),
            user: None,
            patina: Some("0.13.0".into()),
        };
        assert_eq!(
            header_text(&header),
            "# Patina evidence log 1\n# Started: 2026-12-25T10:00:01.123Z\n# Pane: web-1\n# Host: db-live-1 x\n# Patina: 0.13.0\n"
        );
        assert_eq!(header_text(&Header::default()), "# Patina evidence log 1\n");
        assert_eq!(footer_text(AT), "# Ended: 2026-12-25T10:00:01.123Z\n");
        let context = Context {
            pane: Some("p".into()),
            host: Some("h".into()),
            user: Some("u".into()),
        };
        let header = Header::new(AT, &context);
        assert_eq!(header.context(), context);
        assert_eq!(header.patina.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(
            Record::Note {
                at: 7,
                text: String::new()
            }
            .at(),
            7
        );
    }
}
