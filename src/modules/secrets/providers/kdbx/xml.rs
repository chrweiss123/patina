// SPDX-License-Identifier: GPL-3.0-or-later
//! The XML document of a KDBX 4.x file: only what is needed is read (groups with their names,
//! entries with UUID, Title, UserName, URL, the time of their last change, whether they have a
//! one-time code, and the Password or the one-time code's fields of the entry asked for; the
//! recycle bin from `Meta`), history entries, attachments and everything else are passed over.
//!
//! Protected values (`Protected="True"`, in document order and wherever they are, history
//! included, as KeePass reads them) are XORed with the inner stream; their offsets are counted
//! without decoding them. Only the one password asked for is decrypted; listing decrypts
//! nothing but a Title, UserName or URL the database protects.
//!
//! The parser (quick-xml) never expands entities of a DTD: only the five predefined ones and
//! character references are read, anything else is damage. Depth, entry count and text sizes
//! are capped.

use std::collections::HashMap;

use quick_xml::events::{BytesStart, Event};
use zeroize::Zeroizing;

use super::super::{ProviderError, MAX_ENTRIES};
use super::base64;
use super::payload::InnerStream;

/// Most nested elements.
const MAX_DEPTH: usize = 256;
/// Most bytes kept of a text (a longer Title, UserName or URL is cut; a longer password is an
/// error).
pub const MAX_TEXT: usize = 64 * 1024;
/// Most bytes kept of a listed field after the cut (the list shows far fewer characters).
pub const MAX_FIELD: usize = 2048;
/// Most bytes of a group path.
pub const MAX_PATH: usize = 512;
/// Most bytes of a String's key.
const MAX_KEY: usize = 256;

const WHAT: &str = "XML document";

/// An entry as listed (texts not yet cleaned).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub uuid: [u8; 16],
    pub title: String,
    pub user: String,
    pub url: String,
    pub group: String,
    /// One of the fields of a one-time code is there and not empty (its value is not read).
    pub has_otp: bool,
    /// The last change (`Times/LastModificationTime`) in Unix seconds.
    pub modified: Option<i64>,
}

/// What of the entry asked for is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Password,
    /// The fields of its one-time code (`tools::totp::is_otp_field`).
    Otp,
}

/// The fields of a one-time code as read (name, value), wiped when dropped.
pub type OtpFields = Vec<(String, Zeroizing<Vec<u8>>)>;

/// What [`parse`] found.
pub struct Document {
    pub entries: Vec<Entry>,
    /// The password of the entry asked for (`Some(None)`: the entry is there without one).
    pub password: Option<Option<Zeroizing<Vec<u8>>>>,
    /// The one-time code's fields of the entry asked for with [`Field::Otp`] (`Some(empty)`:
    /// the entry is there without them).
    pub otp: Option<OtpFields>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tag {
    KeePassFile,
    Meta,
    Root,
    Group,
    Entry,
    History,
    Times,
    LastModificationTime,
    String,
    Key,
    Value,
    Name,
    Uuid,
    RecycleBinUuid,
    RecycleBinEnabled,
    Other,
}

fn tag(name: &[u8]) -> Tag {
    match name {
        b"KeePassFile" => Tag::KeePassFile,
        b"Meta" => Tag::Meta,
        b"Root" => Tag::Root,
        b"Group" => Tag::Group,
        b"Entry" => Tag::Entry,
        b"History" => Tag::History,
        b"Times" => Tag::Times,
        b"LastModificationTime" => Tag::LastModificationTime,
        b"String" => Tag::String,
        b"Key" => Tag::Key,
        b"Value" => Tag::Value,
        b"Name" => Tag::Name,
        b"UUID" => Tag::Uuid,
        b"RecycleBinUUID" => Tag::RecycleBinUuid,
        b"RecycleBinEnabled" => Tag::RecycleBinEnabled,
        _ => Tag::Other,
    }
}

/// What the text of the current element goes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Capture {
    None,
    GroupName,
    GroupUuid,
    EntryUuid,
    StringKey,
    StringValue,
    RecycleUuid,
    RecycleEnabled,
    Modified,
}

struct GroupState {
    uuid: Option<[u8; 16]>,
    name: String,
}

#[derive(Default)]
struct EntryState {
    uuid: Option<[u8; 16]>,
    title: String,
    user: String,
    url: String,
    has_otp: bool,
    modified: Option<i64>,
    /// `Some(value)` once a Password string was read for the entry asked for.
    password: Option<Option<Zeroizing<Vec<u8>>>>,
    /// The one-time code's fields of the entry asked for.
    otp: OtpFields,
}

/// The String being read.
#[derive(Default)]
struct StringState {
    key: String,
    /// The value: plain text, or the decrypted bytes of a protected one (only for the fields
    /// that are kept).
    value: Option<Zeroizing<Vec<u8>>>,
    /// The value was longer than [`MAX_TEXT`] (`value` holds the start of a plain one).
    too_long: bool,
    /// The value is not empty (known also for a protected value that is not decrypted).
    filled: bool,
}

/// The protected element being read.
struct Protected {
    offset: u64,
    counter: base64::Counter,
    /// The base64 text, kept when the value is needed.
    text: Option<Vec<u8>>,
}

struct Parser<'a> {
    stream: &'a InnerStream,
    want: Option<[u8; 16]>,
    field: Field,
    stack: Vec<Tag>,
    groups: Vec<GroupState>,
    entry: Option<EntryState>,
    string: Option<StringState>,
    capture: Capture,
    text: Zeroizing<String>,
    /// The text of the current element was longer than [`MAX_TEXT`].
    overflow: bool,
    protected: Option<Protected>,
    /// Bytes of protected values so far (the inner stream's position).
    offset: u64,
    recycle_enabled: bool,
    recycle_uuid: Option<[u8; 16]>,
    entries: Vec<(Entry, bool)>,
    password: Option<Option<Zeroizing<Vec<u8>>>>,
    otp: Option<OtpFields>,
    found_wanted: usize,
}

/// The value of an attribute `Protected` is exactly `True` (as KeePass compares it).
fn is_protected(start: &BytesStart<'_>) -> Result<bool, ProviderError> {
    let attribute = start
        .try_get_attribute("Protected")
        .map_err(|_| ProviderError::Corrupt(WHAT))?;
    Ok(attribute.is_some_and(|a| a.value.as_ref() == b"True"))
}

/// A UUID in base64; `None` when it is not 16 bytes.
fn uuid(text: &str) -> Option<[u8; 16]> {
    let mut out = Vec::with_capacity(16);
    if !base64::decode_into(text.trim().as_bytes(), &mut out, 16) {
        return None;
    }
    out.try_into().ok()
}

/// Appends `piece` to `out` while it stays within `max` bytes (cut on a character boundary).
fn push_capped(out: &mut String, piece: &str, max: usize) {
    let room = max.saturating_sub(out.len());
    out.push_str(crate::cleantext::cut_bytes(piece, room));
}

impl Parser<'_> {
    fn parent(&self) -> Option<Tag> {
        self.stack.last().copied()
    }

    /// Inside an entry that is listed (not one of its history entries).
    fn in_current_entry(&self) -> bool {
        // The entry's element is the last Entry on the stack and no History is above it.
        let Some(at) = self.stack.iter().rposition(|t| *t == Tag::Entry) else {
            return false;
        };
        self.entry.is_some()
            && !self.stack[..at].contains(&Tag::History)
            && !self.stack[at..].contains(&Tag::History)
    }

    fn wanted_entry(&self) -> bool {
        self.want.is_some()
            && self
                .entry
                .as_ref()
                .is_some_and(|entry| entry.uuid.is_some() && entry.uuid == self.want)
    }

    fn start(&mut self, start: &BytesStart<'_>) -> Result<(), ProviderError> {
        if self.stack.len() >= MAX_DEPTH {
            return Err(ProviderError::TooLarge("XML nesting"));
        }
        if self.protected.is_some() {
            // A protected value holds text only.
            return Err(ProviderError::Corrupt(WHAT));
        }
        let name = tag(start.local_name().as_ref());
        let parent = self.parent();
        if parent.is_none() && name != Tag::KeePassFile {
            return Err(ProviderError::Corrupt(WHAT));
        }
        self.capture = Capture::None;
        match (name, parent) {
            (Tag::Group, Some(Tag::Root | Tag::Group)) => self.groups.push(GroupState {
                uuid: None,
                name: String::new(),
            }),
            (Tag::Entry, Some(Tag::Group)) => {
                if self.entry.is_some() {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                self.entry = Some(EntryState::default());
            }
            (Tag::Name, Some(Tag::Group)) => self.capture = Capture::GroupName,
            (Tag::Uuid, Some(Tag::Group)) => self.capture = Capture::GroupUuid,
            (Tag::Uuid, Some(Tag::Entry)) if self.in_current_entry() => {
                self.capture = Capture::EntryUuid
            }
            (Tag::String, Some(Tag::Entry)) if self.in_current_entry() => {
                self.string = Some(StringState::default())
            }
            (Tag::Key, Some(Tag::String)) if self.string.is_some() => {
                self.capture = Capture::StringKey
            }
            (Tag::Value, Some(Tag::String)) if self.string.is_some() => {
                self.capture = Capture::StringValue
            }
            (Tag::LastModificationTime, Some(Tag::Times))
                if self.in_current_entry()
                    && self.stack.len() >= 2
                    && self.stack[self.stack.len() - 2] == Tag::Entry =>
            {
                self.capture = Capture::Modified
            }
            (Tag::RecycleBinUuid, Some(Tag::Meta)) => self.capture = Capture::RecycleUuid,
            (Tag::RecycleBinEnabled, Some(Tag::Meta)) => self.capture = Capture::RecycleEnabled,
            _ => {}
        }
        self.wipe_text();
        if is_protected(start)? {
            let keep = self.capture == Capture::StringValue && self.keeps_value();
            self.protected = Some(Protected {
                offset: self.offset,
                counter: base64::Counter::default(),
                text: keep.then(Vec::new),
            });
        }
        self.stack.push(name);
        Ok(())
    }

    /// Whether the value of the String being read is needed: a listed field, or the password
    /// of the entry asked for.
    fn keeps_value(&self) -> bool {
        let Some(string) = &self.string else {
            return false;
        };
        match string.key.as_str() {
            "Title" | "UserName" | "URL" => true,
            "Password" => self.field == Field::Password && self.wanted_entry(),
            key if crate::modules::secrets::tools::totp::is_otp_field(key) => {
                self.field == Field::Otp && self.wanted_entry()
            }
            _ => false,
        }
    }

    fn text(&mut self, piece: &str) -> Result<(), ProviderError> {
        if let Some(protected) = &mut self.protected {
            protected.counter.push(piece.as_bytes());
            if let Some(text) = &mut protected.text {
                if text.len() + piece.len() > MAX_TEXT * 4 / 3 + 4 {
                    return Err(ProviderError::TooLarge("password length"));
                }
                text.extend_from_slice(piece.as_bytes());
            }
            return Ok(());
        }
        if self.capture != Capture::None {
            if self.text.len() + piece.len() > MAX_TEXT {
                self.overflow = true;
            }
            // The buffer was reserved once for the cap: it never moves.
            push_capped(&mut self.text, piece, MAX_TEXT);
        }
        Ok(())
    }

    /// Overwrites the captured text and empties it, keeping its buffer.
    fn wipe_text(&mut self) {
        use zeroize::Zeroize;
        if !self.text.is_empty() {
            self.text.as_mut_str().zeroize();
        }
        self.text.clear();
        self.overflow = false;
    }

    fn end(&mut self) -> Result<(), ProviderError> {
        let name = self.stack.pop().ok_or(ProviderError::Corrupt(WHAT))?;
        let parent = self.parent();
        let capture = std::mem::replace(&mut self.capture, Capture::None);
        if let Some(protected) = self.protected.take() {
            let len = protected
                .counter
                .len()
                .ok_or(ProviderError::Corrupt(WHAT))?;
            self.offset = self
                .offset
                .checked_add(len as u64)
                .ok_or(ProviderError::Corrupt(WHAT))?;
            if capture == Capture::StringValue {
                if let Some(string) = &mut self.string {
                    string.filled = len > 0;
                }
            }
            if let (Capture::StringValue, Some(string), Some(text)) =
                (capture, &mut self.string, protected.text)
            {
                let mut value = Zeroizing::new(Vec::new());
                if !base64::decode_into(&text, &mut value, MAX_TEXT) {
                    return Err(ProviderError::TooLarge("password length"));
                }
                self.stream.apply(protected.offset, &mut value)?;
                string.value = Some(value);
            }
        } else {
            self.end_capture(capture);
        }
        // The text may have been a plain password: wiped, not just cleared.
        self.wipe_text();
        match name {
            Tag::String if parent == Some(Tag::Entry) => self.end_string()?,
            Tag::Entry if parent == Some(Tag::Group) => self.end_entry()?,
            Tag::Group if matches!(parent, Some(Tag::Root | Tag::Group)) => {
                self.groups.pop();
            }
            _ => {}
        }
        Ok(())
    }

    /// Takes the text of an element that is not protected.
    fn end_capture(&mut self, capture: Capture) {
        match capture {
            Capture::GroupName => {
                if let Some(group) = self.groups.last_mut() {
                    group.name = crate::cleantext::cut_bytes(&self.text, MAX_FIELD).to_owned();
                }
            }
            Capture::GroupUuid => {
                if let Some(group) = self.groups.last_mut() {
                    group.uuid = uuid(&self.text);
                }
            }
            Capture::EntryUuid => {
                if let Some(entry) = &mut self.entry {
                    entry.uuid = uuid(&self.text);
                }
            }
            Capture::StringKey => {
                if let Some(string) = &mut self.string {
                    string.key = crate::cleantext::cut_bytes(&self.text, MAX_KEY).to_owned();
                }
            }
            Capture::StringValue => {
                if let Some(string) = &mut self.string {
                    let mut value = Zeroizing::new(Vec::with_capacity(self.text.len()));
                    value.extend_from_slice(self.text.as_bytes());
                    string.value = Some(value);
                    string.too_long = self.overflow;
                    string.filled = !self.text.trim().is_empty();
                }
            }
            Capture::Modified => {
                if let Some(entry) = &mut self.entry {
                    entry.modified = modified_time(&self.text);
                }
            }
            Capture::RecycleUuid => self.recycle_uuid = uuid(&self.text),
            Capture::RecycleEnabled => self.recycle_enabled = self.text.trim() == "True",
            Capture::None => {}
        }
    }

    fn end_string(&mut self) -> Result<(), ProviderError> {
        let Some(string) = self.string.take() else {
            return Ok(());
        };
        let wanted = self.wanted_entry();
        let Some(entry) = &mut self.entry else {
            return Ok(());
        };
        let shown = |value: &Option<Zeroizing<Vec<u8>>>| {
            let text = value
                .as_ref()
                .map(|v| String::from_utf8_lossy(v).into_owned())
                .unwrap_or_default();
            crate::cleantext::cut_bytes(&text, MAX_FIELD).to_owned()
        };
        let otp_field = crate::modules::secrets::tools::totp::is_otp_field(&string.key);
        if string.filled
            && crate::modules::secrets::tools::totp::SECRET_FIELDS.contains(&string.key.as_str())
        {
            entry.has_otp = true;
        }
        match string.key.as_str() {
            "Title" => entry.title = shown(&string.value),
            "UserName" => entry.user = shown(&string.value),
            "URL" => entry.url = shown(&string.value),
            "Password" if wanted && self.field == Field::Password => {
                if string.too_long {
                    return Err(ProviderError::TooLarge("password length"));
                }
                entry.password = Some(string.value);
            }
            _ if otp_field && wanted && self.field == Field::Otp => {
                if string.too_long {
                    return Err(ProviderError::TooLarge("password length"));
                }
                if let Some(value) = string.value {
                    if entry.otp.len()
                        < crate::modules::secrets::tools::totp::SECRET_FIELDS.len()
                            + crate::modules::secrets::tools::totp::SETTING_FIELDS.len()
                    {
                        entry.otp.push((string.key, value));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn end_entry(&mut self) -> Result<(), ProviderError> {
        let Some(entry) = self.entry.take() else {
            return Ok(());
        };
        let Some(uuid) = entry.uuid else {
            // Without an id an entry cannot be referred to; KeePass would not write it.
            return Ok(());
        };
        if self.entries.len() >= MAX_ENTRIES {
            return Err(ProviderError::TooLarge("number of entries"));
        }
        // In the recycle bin: the bin's group or one below it.
        let recycled = self.recycle_enabled
            && self.recycle_uuid.is_some_and(|bin| {
                bin != [0; 16] && self.groups.iter().any(|g| g.uuid == Some(bin))
            });
        // The path without the top group (the database's own).
        let mut group = String::new();
        for g in self.groups.iter().skip(1) {
            if !group.is_empty() {
                push_capped(&mut group, " / ", MAX_PATH);
            }
            push_capped(&mut group, &g.name, MAX_PATH);
        }
        if Some(uuid) == self.want {
            self.found_wanted += 1;
            if !recycled {
                match self.field {
                    Field::Password => self.password = Some(entry.password.unwrap_or(None)),
                    Field::Otp => self.otp = Some(entry.otp),
                }
            }
        }
        self.entries.push((
            Entry {
                uuid,
                title: entry.title,
                user: entry.user,
                url: entry.url,
                group,
                has_otp: entry.has_otp,
                modified: entry.modified,
            },
            recycled,
        ));
        Ok(())
    }
}

/// The predefined entities of XML.
fn entity(name: &[u8]) -> Option<char> {
    match name {
        b"lt" => Some('<'),
        b"gt" => Some('>'),
        b"amp" => Some('&'),
        b"apos" => Some('\''),
        b"quot" => Some('"'),
        _ => None,
    }
}

/// Seconds from 0001-01-01 to 1970-01-01 (the epoch of KDBX 4 times).
const UNIX_FROM_YEAR_ONE: i64 = 62_135_596_800;

/// A time of the document in Unix seconds: KDBX 4 writes Base64 of the seconds since
/// 0001-01-01 (8 bytes, little-endian), older files an ISO 8601 text in UTC.
fn modified_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let mut raw = Vec::with_capacity(8);
    if base64::decode_into(text.as_bytes(), &mut raw, 8) {
        let seconds = i64::from_le_bytes(raw.try_into().ok()?);
        return seconds.checked_sub(UNIX_FROM_YEAR_ONE);
    }
    iso_seconds(text)
}

/// `YYYY-MM-DDTHH:MM:SS` with an optional fraction and a `Z`, as Unix seconds.
pub fn iso_seconds(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z').unwrap_or(text);
    let (date, time) = text.split_once('T')?;
    let time = time.split('.').next()?;
    let mut date = date.split('-');
    let year: i64 = date.next()?.parse().ok()?;
    let month: i64 = date.next()?.parse().ok()?;
    let day: i64 = date.next()?.parse().ok()?;
    let mut time = time.split(':');
    let hour: i64 = time.next()?.parse().ok()?;
    let minute: i64 = time.next()?.parse().ok()?;
    let second: i64 = time.next()?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
        || !(1..=9999).contains(&year)
    {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Reads the document. `want`: the entry whose password is asked for.
#[cfg(any(test, fuzzing))]
pub fn parse(
    xml: &[u8],
    stream: &InnerStream,
    want: Option<[u8; 16]>,
) -> Result<Document, ProviderError> {
    parse_field(xml, stream, want.map(|uuid| (uuid, Field::Password)))
}

/// Reads the document. `want`: the entry asked for and what of it is read.
pub fn parse_field(
    xml: &[u8],
    stream: &InnerStream,
    want: Option<([u8; 16], Field)>,
) -> Result<Document, ProviderError> {
    let (want, field) = match want {
        Some((uuid, field)) => (Some(uuid), field),
        None => (None, Field::Password),
    };
    let mut reader = quick_xml::Reader::from_reader(xml);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.check_end_names = true;
    config.allow_unmatched_ends = false;
    let mut text = Zeroizing::new(String::new());
    // Reserved once for the largest text kept (and a character more): never moved.
    text.reserve_exact(MAX_TEXT + 8);
    let mut parser = Parser {
        stream,
        want,
        field,
        stack: Vec::new(),
        groups: Vec::new(),
        entry: None,
        string: None,
        capture: Capture::None,
        text,
        overflow: false,
        protected: None,
        offset: 0,
        recycle_enabled: false,
        recycle_uuid: None,
        entries: Vec::new(),
        password: None,
        otp: None,
        found_wanted: 0,
    };
    let mut seen_root = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|_| ProviderError::Corrupt(WHAT))?;
        match event {
            Event::Start(start) => {
                if parser.stack.is_empty() && seen_root {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                seen_root = true;
                parser.start(&start)?;
            }
            Event::End(_) => parser.end()?,
            Event::Text(t) => {
                // Borrowed from the document (no copy of a plain password is made); line
                // ends stay as written.
                let piece = t.decode().map_err(|_| ProviderError::Corrupt(WHAT))?;
                if parser.stack.is_empty() {
                    if !piece.trim().is_empty() {
                        return Err(ProviderError::Corrupt(WHAT));
                    }
                    continue;
                }
                parser.text(&piece)?;
            }
            Event::CData(c) => {
                let piece =
                    std::str::from_utf8(c.as_ref()).map_err(|_| ProviderError::Corrupt(WHAT))?;
                if parser.stack.is_empty() {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                parser.text(piece)?;
            }
            Event::GeneralRef(r) => {
                let c = if r.is_char_ref() {
                    r.resolve_char_ref()
                        .ok()
                        .flatten()
                        .ok_or(ProviderError::Corrupt(WHAT))?
                } else {
                    entity(r.as_ref()).ok_or(ProviderError::Corrupt(WHAT))?
                };
                if parser.stack.is_empty() {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                let mut buf = [0u8; 4];
                parser.text(c.encode_utf8(&mut buf))?;
            }
            Event::Eof => break,
            // Declaration, comments, processing instructions, a DTD (never applied).
            _ => {}
        }
    }
    if !seen_root || !parser.stack.is_empty() {
        return Err(ProviderError::Corrupt(WHAT));
    }
    // Ids that appear twice are ambiguous: neither is listed, neither is read.
    let mut counts: HashMap<[u8; 16], usize> = HashMap::new();
    for (entry, _) in &parser.entries {
        *counts.entry(entry.uuid).or_default() += 1;
    }
    if parser.found_wanted > 1 {
        return Err(ProviderError::Corrupt("two entries have the same id"));
    }
    let entries = parser
        .entries
        .into_iter()
        .filter(|(entry, recycled)| !recycled && counts.get(&entry.uuid) == Some(&1))
        .map(|(entry, _)| entry)
        .collect();
    Ok(Document {
        entries,
        password: parser.password,
        otp: parser.otp,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::base64::encode as encode_base64;

    pub(crate) fn stream() -> InnerStream {
        super::super::payload::tests::stream_for(&[0x42; 64])
    }

    /// `value` as a protected value at `offset` of [`stream`].
    pub(crate) fn protect(value: &[u8], offset: u64) -> String {
        let mut bytes = value.to_vec();
        stream().apply(offset, &mut bytes).unwrap();
        encode_base64(&bytes)
    }

    pub(crate) fn id(n: u8) -> String {
        encode_base64(&[n; 16])
    }

    fn string(key: &str, value: &str) -> String {
        format!("<String><Key>{key}</Key><Value>{value}</Value></String>")
    }

    fn protected(key: &str, b64: &str) -> String {
        format!("<String><Key>{key}</Key><Value Protected=\"True\">{b64}</Value></String>")
    }

    /// A document like KeePassXC writes: a root group, a subgroup with an entry that has a
    /// history, an entry with an unprotected password, a recycle bin.
    fn document() -> String {
        // Protected values in document order: history password (6), web01 password (9),
        // a protected Notes field of web01 (5).
        let history = protect(b"old-pw", 0);
        let web = protect(b"ops-day-9", 6);
        let notes = protect(b"notes", 15);
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<KeePassFile>
  <Meta><Generator>KeePassXC</Generator><RecycleBinEnabled>True</RecycleBinEnabled><RecycleBinUUID>{bin}</RecycleBinUUID></Meta>
  <Root>
    <Group><UUID>{root}</UUID><Name>ops-day</Name>
      <Group><UUID>{servers}</UUID><Name>Servers &amp; more</Name>
        <Entry><UUID>{e1}</UUID>
          {title1}{user1}{url1}
          <History><Entry><UUID>{e1}</UUID>{histpw}{histtitle}</Entry></History>
          {pw1}{notes1}
        </Entry>
      </Group>
      <Entry><UUID>{e2}</UUID>{title2}{pw2}</Entry>
      <Group><UUID>{bin}</UUID><Name>Recycle Bin</Name>
        <Entry><UUID>{e3}</UUID>{title3}{pw3}</Entry>
      </Group>
    </Group>
    <DeletedObjects/>
  </Root>
</KeePassFile>
"#,
            bin = id(9),
            root = id(1),
            servers = id(2),
            e1 = id(11),
            e2 = id(12),
            e3 = id(13),
            title1 = string("Title", "web01 &lt;root&gt;"),
            user1 = string("UserName", "root"),
            url1 = string("URL", "ssh://web01.example.com"),
            histpw = protected("Password", &history),
            histtitle = string("Title", "old title"),
            pw1 = protected("Password", &web),
            notes1 = protected("Notes", &notes),
            title2 = string("Title", "plain"),
            pw2 = string("Password", "pl&#97;in-pw"),
            title3 = string("Title", "deleted"),
            pw3 = string("Password", "gone"),
        )
    }

    #[test]
    fn entries_are_listed_without_history_recycle_bin_or_values() {
        let doc = parse(document().as_bytes(), &stream(), None).unwrap();
        assert_eq!(
            doc.entries,
            [
                Entry {
                    uuid: [11; 16],
                    title: "web01 <root>".into(),
                    user: "root".into(),
                    url: "ssh://web01.example.com".into(),
                    group: "Servers & more".into(),
                    has_otp: false,
                    modified: None,
                },
                Entry {
                    uuid: [12; 16],
                    title: "plain".into(),
                    user: String::new(),
                    url: String::new(),
                    group: String::new(),
                    has_otp: false,
                    modified: None,
                },
            ]
        );
        assert!(doc.password.is_none());
    }

    #[test]
    fn the_password_asked_for_is_decrypted_at_its_offset() {
        let xml = document();
        let doc = parse(xml.as_bytes(), &stream(), Some([11; 16])).unwrap();
        assert_eq!(doc.password.unwrap().unwrap().as_slice(), b"ops-day-9");
        let doc = parse(xml.as_bytes(), &stream(), Some([12; 16])).unwrap();
        assert_eq!(doc.password.unwrap().unwrap().as_slice(), b"plain-pw");
        // In the recycle bin or not there: no password.
        assert!(parse(xml.as_bytes(), &stream(), Some([13; 16]))
            .unwrap()
            .password
            .is_none());
        assert!(parse(xml.as_bytes(), &stream(), Some([77; 16]))
            .unwrap()
            .password
            .is_none());
    }

    /// An entry with a protected `otp` field after its protected password, a history entry with
    /// its own `otp` and the time of the last change; a second entry with an empty `otp`.
    fn otp_document() -> String {
        // Protected values in document order: history otp (3), password (2), otp (16).
        let old = protect(b"old", 0);
        let pw = protect(b"pw", 3);
        let otp = protect(b"JBSWY3DPEHPK3PXP", 5);
        format!(
            "<KeePassFile><Root><Group><Name>r</Name>\
             <Entry><UUID>{a}</UUID>{title}<Times><CreationTime>AAAAAAAAAAA=</CreationTime>\
             <LastModificationTime>{when}</LastModificationTime></Times>\
             <History><Entry><UUID>{a}</UUID>{hist}<Times><LastModificationTime>AAAAAAAAAAA=</LastModificationTime></Times></Entry></History>\
             {pw}{otp}{period}</Entry>\
             <Entry><UUID>{b}</UUID>{title2}{empty}<Times><LastModificationTime>2024-03-01T12:30:00Z</LastModificationTime></Times></Entry>\
             </Group></Root></KeePassFile>",
            a = id(1),
            b = id(2),
            title = string("Title", "mail"),
            title2 = string("Title", "plain"),
            // 2024-01-02T03:04:05Z = 1704164645 Unix seconds, + 62135596800.
            when = encode_base64(&(1_704_164_645i64 + 62_135_596_800).to_le_bytes()),
            hist = protected("otp", &old),
            pw = protected("Password", &pw),
            otp = protected("otp", &otp),
            period = string("TimeOtp-Period", "30"),
            empty = string("otp", ""),
        )
    }

    #[test]
    fn one_time_codes_are_noticed_for_the_list_and_read_only_when_asked() {
        let xml = otp_document();
        let doc = parse(xml.as_bytes(), &stream(), None).unwrap();
        assert!(doc.entries[0].has_otp);
        assert_eq!(doc.entries[0].modified, Some(1_704_164_645));
        assert!(!doc.entries[1].has_otp, "an empty field is no code");
        assert_eq!(doc.entries[1].modified, Some(1_709_296_200));
        assert!(doc.otp.is_none() && doc.password.is_none());
        // The password does not bring the code's fields along, and the other way round.
        let doc = parse(xml.as_bytes(), &stream(), Some([1; 16])).unwrap();
        assert_eq!(doc.password.unwrap().unwrap().as_slice(), b"pw");
        assert!(doc.otp.is_none());
        let doc = parse_field(xml.as_bytes(), &stream(), Some(([1; 16], Field::Otp))).unwrap();
        assert!(doc.password.is_none());
        let fields = doc.otp.unwrap();
        let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["otp", "TimeOtp-Period"]);
        assert_eq!(
            fields[0].1.as_slice(),
            b"JBSWY3DPEHPK3PXP",
            "not the history's"
        );
        let doc = parse_field(xml.as_bytes(), &stream(), Some(([2; 16], Field::Otp))).unwrap();
        assert_eq!(doc.otp.unwrap().len(), 1, "the empty field as it is");
    }

    #[test]
    fn times_of_both_kinds_are_read() {
        assert_eq!(iso_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_seconds("2000-02-29T23:59:59.123Z"), Some(951_868_799));
        assert_eq!(iso_seconds("2024-13-01T00:00:00Z"), None);
        assert_eq!(iso_seconds("yesterday"), None);
        // Negative or huge times of day (from a shared file or a server) are refused, not
        // multiplied into an overflow.
        assert_eq!(iso_seconds("2024-01-01T-9223372036854775808:00:00"), None);
        assert_eq!(iso_seconds("2024-01-01T00:-1:00"), None);
        assert_eq!(iso_seconds("2024-01-01T00:00:-5"), None);
        assert_eq!(modified_time("AAAAAAAAAAA="), Some(-62_135_596_800));
        assert_eq!(modified_time("!!"), None);
    }

    #[test]
    fn a_protected_user_name_is_decrypted_for_the_list() {
        let user = protect(b"admin", 0);
        let xml = format!(
            "<KeePassFile><Root><Group><Name>r</Name><Entry><UUID>{}</UUID>{}{}</Entry></Group></Root></KeePassFile>",
            id(5),
            protected("UserName", &user),
            string("Title", "t")
        );
        let doc = parse(xml.as_bytes(), &stream(), None).unwrap();
        assert_eq!(doc.entries[0].user, "admin");
    }

    #[test]
    fn duplicate_ids_are_neither_listed_nor_read() {
        let xml = format!(
            "<KeePassFile><Root><Group><Entry><UUID>{a}</UUID>{t}</Entry><Entry><UUID>{a}</UUID>{t}</Entry><Entry><UUID>{b}</UUID>{t}</Entry></Group></Root></KeePassFile>",
            a = id(1),
            b = id(2),
            t = string("Title", "x")
        );
        let doc = parse(xml.as_bytes(), &stream(), None).unwrap();
        assert_eq!(doc.entries.len(), 1);
        assert_eq!(doc.entries[0].uuid, [2; 16]);
        assert_eq!(
            parse(xml.as_bytes(), &stream(), Some([1; 16])).err(),
            Some(ProviderError::Corrupt("two entries have the same id"))
        );
    }

    #[test]
    fn hostile_documents_are_refused_without_panic() {
        let deep = format!(
            "<KeePassFile>{}{}</KeePassFile>",
            "<a>".repeat(MAX_DEPTH + 1),
            "</a>".repeat(MAX_DEPTH + 1)
        );
        let cases = [
            "",
            "not xml",
            "<Other/>",
            "<KeePassFile>",
            "<KeePassFile></Other>",
            "<KeePassFile/><KeePassFile/>",
            "<KeePassFile>&custom;</KeePassFile>",
            "<!DOCTYPE k [<!ENTITY a \"aaaa\">]><KeePassFile><Root><Group><Name>&a;</Name></Group></Root></KeePassFile>",
            "<KeePassFile><Root><Group><Entry><String><Key>Password</Key><Value Protected=\"True\">!!</Value></String></Entry></Group></Root></KeePassFile>",
            "<KeePassFile><Root><Group><Entry><String><Value Protected=\"True\"><b/></Value></String></Entry></Group></Root></KeePassFile>",
            "<KeePassFile>&#0;</KeePassFile>",
            "<KeePassFile>&#xD800;</KeePassFile>",
            &deep,
        ];
        for case in cases {
            assert!(
                parse(case.as_bytes(), &stream(), Some([1; 16])).is_err(),
                "{case}"
            );
        }
    }

    #[test]
    fn a_password_over_the_limit_is_an_error_not_a_cut() {
        let long = "p".repeat(MAX_TEXT + 10);
        let xml = format!(
            "<KeePassFile><Root><Group><Entry><UUID>{}</UUID>{}</Entry></Group></Root></KeePassFile>",
            id(1),
            string("Password", &long)
        );
        assert_eq!(
            parse(xml.as_bytes(), &stream(), Some([1; 16])).err(),
            Some(ProviderError::TooLarge("password length"))
        );
        // Listing is fine: a long title is cut.
        let xml = format!(
            "<KeePassFile><Root><Group><Entry><UUID>{}</UUID>{}</Entry></Group></Root></KeePassFile>",
            id(1),
            string("Title", &long)
        );
        let doc = parse(xml.as_bytes(), &stream(), None).unwrap();
        assert!(doc.entries[0].title.len() <= MAX_FIELD);
    }
}
