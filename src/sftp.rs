// SPDX-License-Identifier: GPL-3.0-or-later
//! A small SFTP client for the file browser (`files.rs`): protocol version 3 as OpenSSH's
//! `sftp-server` speaks it (draft-ietf-secsh-filexfer-02), over the stdin and stdout of an
//! `ssh -s … sftp` that the file browser starts (`files::connect`).
//!
//! Everything the server sends is untrusted: [`read_packet`] refuses a length over
//! [`MAX_PACKET`] before it allocates, [`parse`] checks every count and length against what is
//! left of the packet and against [`MAX_NAME`] and [`MAX_HANDLE`], a listing stops at
//! [`MAX_LISTING`] entries, a read never takes more than it asked for, and a reply with another
//! request id than the one asked is an error, not a guess. Names that are not a single valid
//! UTF-8 path component are left out of a listing (and counted), so no later action can be
//! tricked into another folder by a name like `../x`.
//!
//! Only the requests the file browser needs: no symlinks, only permission bits set, and of the
//! extensions only `posix-rename@openssh.com` (a rename over an existing name in one step).

use std::io::{self, Read, Write};

use crate::i18n::{fill, tr};

/// Longest packet either side sends (OpenSSH's `sftp-server` limit).
pub const MAX_PACKET: usize = 256 * 1024;
/// Longest file handle (the protocol says 256).
pub const MAX_HANDLE: usize = 256;
/// Longest name or path in a reply.
pub const MAX_NAME: usize = 4096;
/// Most entries one listing keeps.
pub const MAX_LISTING: usize = 5000;
/// Bytes asked for by one read (and sent by one write).
pub const CHUNK: u32 = 32 * 1024;

// Packet types (client to server).
const INIT: u8 = 1;
const OPEN: u8 = 3;
const CLOSE: u8 = 4;
const READ: u8 = 5;
const WRITE: u8 = 6;
const LSTAT: u8 = 7;
const SETSTAT: u8 = 9;
const OPENDIR: u8 = 11;
const READDIR: u8 = 12;
const REMOVE: u8 = 13;
const RMDIR: u8 = 15;
const REALPATH: u8 = 16;
const STAT: u8 = 17;
const RENAME: u8 = 18;
const EXTENDED: u8 = 200;
/// The extension that renames over an existing name atomically (OpenSSH's `sftp-server`).
const POSIX_RENAME: &[u8] = b"posix-rename@openssh.com";
// Packet types (server to client).
const VERSION: u8 = 2;
const STATUS: u8 = 101;
const HANDLE: u8 = 102;
const DATA: u8 = 103;
const NAME: u8 = 104;
const ATTRS: u8 = 105;

// Status codes.
pub const OK: u32 = 0;
pub const EOF: u32 = 1;
pub const NO_SUCH_FILE: u32 = 2;
pub const PERMISSION_DENIED: u32 = 3;

// Open flags.
const OPEN_READ: u32 = 0x01;
const OPEN_WRITE: u32 = 0x02;
const OPEN_CREAT: u32 = 0x08;
#[cfg(test)]
const OPEN_TRUNC: u32 = 0x10;
const OPEN_EXCL: u32 = 0x20;

// Attribute flags.
const ATTR_SIZE: u32 = 0x01;
const ATTR_UIDGID: u32 = 0x02;
const ATTR_PERMISSIONS: u32 = 0x04;
const ATTR_ACMODTIME: u32 = 0x08;
const ATTR_EXTENDED: u32 = 0x8000_0000;

/// What a directory entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Dir,
    File,
    Link,
    Other,
}

/// The attributes of a file, as far as the server sent them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub size: Option<u64>,
    pub ids: Option<(u32, u32)>,
    pub permissions: Option<u32>,
    pub times: Option<(u32, u32)>,
    /// Extended attributes (name, value); kept only to write them back in tests and fuzzing.
    pub extended: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Attrs {
    /// The kind from the file type bits of the permissions (`Other` without them).
    pub fn kind(&self) -> Kind {
        match self.permissions.map(|mode| mode & 0o170_000) {
            Some(0o040_000) => Kind::Dir,
            Some(0o100_000) => Kind::File,
            Some(0o120_000) => Kind::Link,
            _ => Kind::Other,
        }
    }
}

/// One name of a NAME reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub filename: Vec<u8>,
    pub longname: Vec<u8>,
    pub attrs: Attrs,
}

/// A reply of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Version(u32),
    Status {
        id: u32,
        code: u32,
        message: Vec<u8>,
    },
    Handle {
        id: u32,
        handle: Vec<u8>,
    },
    Data {
        id: u32,
        data: Vec<u8>,
    },
    Name {
        id: u32,
        names: Vec<Name>,
    },
    Attrs {
        id: u32,
        attrs: Attrs,
    },
}

impl Response {
    fn id(&self) -> Option<u32> {
        match self {
            Response::Version(_) => None,
            Response::Status { id, .. }
            | Response::Handle { id, .. }
            | Response::Data { id, .. }
            | Response::Name { id, .. }
            | Response::Attrs { id, .. } => Some(*id),
        }
    }
}

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server answered with this status code (and its message, cleaned).
    Status(u32, String),
    /// A reply that breaks the protocol or a limit.
    Malformed,
    /// The connection broke (or the server ended).
    Io(String),
}

impl Error {
    /// The text for the user.
    pub fn text(&self) -> String {
        match self {
            Error::Status(NO_SUCH_FILE, _) => tr("No such file or folder.").to_owned(),
            Error::Status(PERMISSION_DENIED, _) => tr("Permission denied.").to_owned(),
            Error::Status(code, message) if message.is_empty() => fill(
                tr("The host refused (code {code})."),
                &[("code", &code.to_string())],
            ),
            Error::Status(_, message) => fill(
                tr("The host refused: {reason}"),
                &[("reason", message.as_str())],
            ),
            Error::Malformed => tr("The host sent an answer that is not valid SFTP.").to_owned(),
            Error::Io(reason) => fill(
                tr("The SFTP connection broke: {reason}"),
                &[("reason", reason.as_str())],
            ),
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(crate::hosts::printable(&err.to_string()))
    }
}

/// Reads one packet (without its length): `Malformed` for a length of 0 or over
/// [`MAX_PACKET`], checked before anything is allocated.
pub fn read_packet(reader: &mut impl Read) -> Result<Vec<u8>, Error> {
    let mut length = [0u8; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_PACKET {
        return Err(Error::Malformed);
    }
    let mut packet = vec![0u8; length];
    reader.read_exact(&mut packet)?;
    Ok(packet)
}

/// The fields of a packet, each read checked against what is left.
pub struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Fields { rest: data }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        if count > self.rest.len() {
            return Err(Error::Malformed);
        }
        let (taken, rest) = self.rest.split_at(count);
        self.rest = rest;
        Ok(taken)
    }

    pub fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, Error> {
        Ok((u64::from(self.u32()?) << 32) | u64::from(self.u32()?))
    }

    /// A string of at most `max` bytes.
    pub fn string(&mut self, max: usize) -> Result<&'a [u8], Error> {
        let length = self.u32()? as usize;
        if length > max {
            return Err(Error::Malformed);
        }
        self.take(length)
    }

    pub fn attrs(&mut self) -> Result<Attrs, Error> {
        let flags = self.u32()?;
        let mut attrs = Attrs::default();
        if flags & ATTR_SIZE != 0 {
            attrs.size = Some(self.u64()?);
        }
        if flags & ATTR_UIDGID != 0 {
            attrs.ids = Some((self.u32()?, self.u32()?));
        }
        if flags & ATTR_PERMISSIONS != 0 {
            attrs.permissions = Some(self.u32()?);
        }
        if flags & ATTR_ACMODTIME != 0 {
            attrs.times = Some((self.u32()?, self.u32()?));
        }
        if flags & ATTR_EXTENDED != 0 {
            let count = self.u32()? as usize;
            // Each pair needs at least its two lengths.
            if count > self.rest.len() / 8 {
                return Err(Error::Malformed);
            }
            for _ in 0..count {
                let name = self.string(MAX_PACKET)?.to_vec();
                let value = self.string(MAX_PACKET)?.to_vec();
                attrs.extended.push((name, value));
            }
        }
        Ok(attrs)
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }
}

/// Parses one reply packet (type byte and body). Bytes after the fields are refused, except
/// after VERSION (its extensions are not used).
pub fn parse(packet: &[u8]) -> Result<Response, Error> {
    let mut fields = Fields::new(packet);
    let kind = fields.u8()?;
    if kind == VERSION {
        return Ok(Response::Version(fields.u32()?));
    }
    let id = fields.u32()?;
    let response = match kind {
        STATUS => {
            let code = fields.u32()?;
            // The message and language tag are optional for old servers.
            let message = if fields.is_empty() {
                Vec::new()
            } else {
                let message = fields.string(MAX_PACKET)?.to_vec();
                fields.string(MAX_PACKET)?;
                message
            };
            Response::Status { id, code, message }
        }
        HANDLE => Response::Handle {
            id,
            handle: fields.string(MAX_HANDLE)?.to_vec(),
        },
        DATA => Response::Data {
            id,
            data: fields.string(MAX_PACKET)?.to_vec(),
        },
        NAME => {
            let count = fields.u32()? as usize;
            // Each name needs at least its two lengths and the attribute flags.
            if count > fields.rest.len() / 12 {
                return Err(Error::Malformed);
            }
            let mut names = Vec::with_capacity(count);
            for _ in 0..count {
                names.push(Name {
                    filename: fields.string(MAX_NAME)?.to_vec(),
                    longname: fields.string(MAX_PACKET)?.to_vec(),
                    attrs: fields.attrs()?,
                });
            }
            Response::Name { id, names }
        }
        ATTRS => Response::Attrs {
            id,
            attrs: fields.attrs()?,
        },
        _ => return Err(Error::Malformed),
    };
    if !fields.is_empty() {
        return Err(Error::Malformed);
    }
    Ok(response)
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn put_string(out: &mut Vec<u8>, value: &[u8]) {
    put_u32(out, value.len() as u32);
    out.extend_from_slice(value);
}

pub fn put_attrs(out: &mut Vec<u8>, attrs: &Attrs) {
    let mut flags = 0;
    flags |= if attrs.size.is_some() { ATTR_SIZE } else { 0 };
    flags |= if attrs.ids.is_some() { ATTR_UIDGID } else { 0 };
    flags |= if attrs.permissions.is_some() {
        ATTR_PERMISSIONS
    } else {
        0
    };
    flags |= if attrs.times.is_some() {
        ATTR_ACMODTIME
    } else {
        0
    };
    flags |= if attrs.extended.is_empty() {
        0
    } else {
        ATTR_EXTENDED
    };
    put_u32(out, flags);
    if let Some(size) = attrs.size {
        put_u64(out, size);
    }
    if let Some((uid, gid)) = attrs.ids {
        put_u32(out, uid);
        put_u32(out, gid);
    }
    if let Some(mode) = attrs.permissions {
        put_u32(out, mode);
    }
    if let Some((atime, mtime)) = attrs.times {
        put_u32(out, atime);
        put_u32(out, mtime);
    }
    if !attrs.extended.is_empty() {
        put_u32(out, attrs.extended.len() as u32);
        for (name, value) in &attrs.extended {
            put_string(out, name);
            put_string(out, value);
        }
    }
}

/// A reply as the server writes it (type byte and body, without the length): the fake
/// server of the tests and the fuzz target.
#[cfg(any(test, fuzzing))]
pub fn encode(response: &Response) -> Vec<u8> {
    let mut out = Vec::new();
    match response {
        Response::Version(version) => {
            out.push(VERSION);
            put_u32(&mut out, *version);
        }
        Response::Status { id, code, message } => {
            out.push(STATUS);
            put_u32(&mut out, *id);
            put_u32(&mut out, *code);
            put_string(&mut out, message);
            put_string(&mut out, b"");
        }
        Response::Handle { id, handle } => {
            out.push(HANDLE);
            put_u32(&mut out, *id);
            put_string(&mut out, handle);
        }
        Response::Data { id, data } => {
            out.push(DATA);
            put_u32(&mut out, *id);
            put_string(&mut out, data);
        }
        Response::Name { id, names } => {
            out.push(NAME);
            put_u32(&mut out, *id);
            put_u32(&mut out, names.len() as u32);
            for name in names {
                put_string(&mut out, &name.filename);
                put_string(&mut out, &name.longname);
                put_attrs(&mut out, &name.attrs);
            }
        }
        Response::Attrs { id, attrs } => {
            out.push(ATTRS);
            put_u32(&mut out, *id);
            put_attrs(&mut out, attrs);
        }
    }
    out
}

/// One entry of a listing (also of a local folder, see `files.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: Option<u64>,
}

/// A folder's entries: folders first, then by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// The folder has more than [`MAX_LISTING`] entries.
    pub more: bool,
    /// Entries left out: their names are not one valid UTF-8 path component.
    pub skipped: usize,
}

impl Listing {
    /// Adds `name` unless it is `.`, `..` or not a usable name (counted then); `false` once
    /// the listing is full.
    pub fn push(&mut self, name: &[u8], kind: Kind, size: Option<u64>) -> bool {
        if name == b"." || name == b".." {
            return true;
        }
        let Some(name) = std::str::from_utf8(name)
            .ok()
            .filter(|name| valid_name(name))
        else {
            self.skipped += 1;
            return true;
        };
        if self.entries.len() >= MAX_LISTING {
            self.more = true;
            return false;
        }
        self.entries.push(Entry {
            name: name.to_owned(),
            kind,
            size,
        });
        true
    }

    /// Folders first, then by name.
    pub fn sort(&mut self) {
        self.entries
            .sort_by(|a, b| (a.kind != Kind::Dir, &a.name).cmp(&(b.kind != Kind::Dir, &b.name)));
    }
}

/// Whether `name` is one path component Patina works with: not empty, not `.` or `..`, no
/// `/` or NUL, at most 255 bytes.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= 255
        && !name.contains(['/', '\0'])
}

/// A connection to an SFTP server over `reader` (its output) and `writer` (its input).
pub struct Client<R, W> {
    reader: R,
    writer: W,
    next: u32,
    /// The server offers [`POSIX_RENAME`].
    posix_rename: bool,
}

impl<R: Read, W: Write> Client<R, W> {
    /// Says hello (version 3) and checks the server's version.
    pub fn start(reader: R, writer: W) -> Result<Self, Error> {
        let mut client = Client {
            reader,
            writer,
            next: 1,
            posix_rename: false,
        };
        let mut hello = vec![INIT];
        put_u32(&mut hello, 3);
        client.send(&hello)?;
        let packet = read_packet(&mut client.reader)?;
        match parse(&packet)? {
            Response::Version(version) if version >= 3 => {
                client.posix_rename = offers_posix_rename(&packet);
                Ok(client)
            }
            _ => Err(Error::Malformed),
        }
    }

    /// Whether [`Self::posix_rename`] can be used.
    pub fn offers_posix_rename(&self) -> bool {
        self.posix_rename
    }

    /// Renames `from` to `to`, replacing `to` in one step (only when the server offers it).
    pub fn posix_rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let mut body = Vec::new();
        put_string(&mut body, POSIX_RENAME);
        put_string(&mut body, from.as_bytes());
        put_string(&mut body, to.as_bytes());
        self.simple(EXTENDED, &body)
    }

    /// Sets the permission bits of `path` (nothing else).
    pub fn set_permissions(&mut self, path: &str, mode: u32) -> Result<(), Error> {
        let mut body = string_body(path);
        put_attrs(
            &mut body,
            &Attrs {
                permissions: Some(mode),
                ..Attrs::default()
            },
        );
        self.simple(SETSTAT, &body)
    }

    fn send(&mut self, packet: &[u8]) -> Result<(), Error> {
        let mut framed = Vec::with_capacity(packet.len() + 4);
        put_u32(&mut framed, packet.len() as u32);
        framed.extend_from_slice(packet);
        self.writer.write_all(&framed)?;
        self.writer.flush()?;
        Ok(())
    }

    /// Sends a request of type `kind` with `body` after its id; the reply must carry that id.
    fn request(&mut self, kind: u8, body: &[u8]) -> Result<Response, Error> {
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        let mut packet = Vec::with_capacity(body.len() + 5);
        packet.push(kind);
        put_u32(&mut packet, id);
        packet.extend_from_slice(body);
        if packet.len() > MAX_PACKET {
            return Err(Error::Malformed);
        }
        self.send(&packet)?;
        let response = parse(&read_packet(&mut self.reader)?)?;
        if response.id() != Some(id) {
            return Err(Error::Malformed);
        }
        Ok(response)
    }

    /// A request answered by STATUS OK.
    fn simple(&mut self, kind: u8, body: &[u8]) -> Result<(), Error> {
        match self.request(kind, body)? {
            Response::Status { code: OK, .. } => Ok(()),
            response => Err(refusal(response)),
        }
    }

    fn handle(&mut self, kind: u8, body: &[u8]) -> Result<Vec<u8>, Error> {
        match self.request(kind, body)? {
            Response::Handle { handle, .. } => Ok(handle),
            response => Err(refusal(response)),
        }
    }

    fn close(&mut self, handle: &[u8]) -> Result<(), Error> {
        let mut body = Vec::new();
        put_string(&mut body, handle);
        self.simple(CLOSE, &body)
    }

    /// The absolute form of `path` (`.`: the login folder).
    pub fn realpath(&mut self, path: &str) -> Result<String, Error> {
        match self.request(REALPATH, &string_body(path))? {
            Response::Name { names, .. } if names.len() == 1 => {
                String::from_utf8(names[0].filename.clone()).map_err(|_| Error::Malformed)
            }
            response => Err(refusal(response)),
        }
    }

    /// The attributes of `path`; `follow`: of what a link points to.
    pub fn stat(&mut self, path: &str, follow: bool) -> Result<Attrs, Error> {
        let kind = if follow { STAT } else { LSTAT };
        match self.request(kind, &string_body(path))? {
            Response::Attrs { attrs, .. } => Ok(attrs),
            response => Err(refusal(response)),
        }
    }

    /// The entries of the folder `dir` (at most [`MAX_LISTING`]), sorted.
    pub fn list(&mut self, dir: &str) -> Result<Listing, Error> {
        let handle = self.handle(OPENDIR, &string_body(dir))?;
        let mut body = Vec::new();
        put_string(&mut body, &handle);
        let mut listing = Listing::default();
        let mut rounds = 0;
        let result = loop {
            // A server that never says EOF (sending only names left out, or none) ends here too.
            if rounds == MAX_LISTING {
                listing.more = true;
                break Ok(());
            }
            rounds += 1;
            match self.request(READDIR, &body) {
                Ok(Response::Name { names, .. }) => {
                    let full = names.iter().any(|name| {
                        !listing.push(&name.filename, name.attrs.kind(), name.attrs.size)
                    });
                    if full {
                        break Ok(());
                    }
                }
                Ok(Response::Status { code: EOF, .. }) => break Ok(()),
                Ok(response) => break Err(refusal(response)),
                Err(err) => break Err(err),
            }
        };
        // A broken connection cannot close the handle; anything else tries.
        if !matches!(result, Err(Error::Io(_) | Error::Malformed)) {
            self.close(&handle)?;
        }
        result?;
        listing.sort();
        Ok(listing)
    }

    /// Copies the file `path` into `out`, at most `limit` bytes (`Ok((bytes, true))`: there was
    /// more). `progress` gets the bytes copied so far after every piece.
    pub fn read(
        &mut self,
        path: &str,
        out: &mut dyn Write,
        limit: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(u64, bool), Error> {
        self.read_from(path, 0, out, limit, progress)
    }

    /// [`Self::read`] starting `start` bytes into the file (the count is of the bytes copied).
    pub fn read_from(
        &mut self,
        path: &str,
        start: u64,
        out: &mut dyn Write,
        limit: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(u64, bool), Error> {
        let mut body = string_body(path);
        put_u32(&mut body, OPEN_READ);
        put_attrs(&mut body, &Attrs::default());
        let handle = self.handle(OPEN, &body)?;
        let result = self.read_handle(&handle, start, out, limit, progress);
        if !matches!(result, Err(Error::Io(_) | Error::Malformed)) {
            self.close(&handle)?;
        }
        result
    }

    fn read_handle(
        &mut self,
        handle: &[u8],
        start: u64,
        out: &mut dyn Write,
        limit: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(u64, bool), Error> {
        let mut offset = 0u64;
        loop {
            // One byte past the limit tells whether there is more.
            let want = (limit.saturating_add(1) - offset).min(u64::from(CHUNK)) as u32;
            let mut body = Vec::new();
            put_string(&mut body, handle);
            put_u64(&mut body, start.saturating_add(offset));
            put_u32(&mut body, want);
            match self.request(READ, &body)? {
                Response::Data { data, .. } => {
                    if data.is_empty() || data.len() > want as usize {
                        return Err(Error::Malformed);
                    }
                    let room = (limit - offset).min(data.len() as u64) as usize;
                    out.write_all(&data[..room])?;
                    offset += room as u64;
                    progress(offset);
                    if room < data.len() {
                        return Ok((offset, true));
                    }
                }
                Response::Status { code: EOF, .. } => return Ok((offset, false)),
                response => return Err(refusal(response)),
            }
        }
    }

    /// Writes everything of `input` to the new file `path` (mode 0600; refused when the name
    /// exists). `progress` as for [`Self::read`].
    pub fn write(
        &mut self,
        path: &str,
        input: &mut dyn Read,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, Error> {
        let mut body = string_body(path);
        let flags = OPEN_WRITE | OPEN_CREAT | OPEN_EXCL;
        put_u32(&mut body, flags);
        put_attrs(
            &mut body,
            &Attrs {
                permissions: Some(0o600),
                ..Attrs::default()
            },
        );
        let handle = self.handle(OPEN, &body)?;
        let mut offset = 0u64;
        let mut buffer = vec![0u8; CHUNK as usize];
        let result = loop {
            let count = match input.read(&mut buffer) {
                Ok(0) => break Ok(offset),
                Ok(count) => count,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => break Err(Error::from(err)),
            };
            let mut body = Vec::new();
            put_string(&mut body, &handle);
            put_u64(&mut body, offset);
            put_string(&mut body, &buffer[..count]);
            if let Err(err) = self.simple(WRITE, &body) {
                break Err(err);
            }
            offset += count as u64;
            progress(offset);
        };
        if !matches!(result, Err(Error::Io(_) | Error::Malformed)) {
            self.close(&handle)?;
        }
        result
    }

    /// Renames `from` to `to` (version 3: refused when `to` exists).
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let mut body = string_body(from);
        put_string(&mut body, to.as_bytes());
        self.simple(RENAME, &body)
    }

    /// Removes the file `path`, or the empty folder (`dir`).
    pub fn remove(&mut self, path: &str, dir: bool) -> Result<(), Error> {
        self.simple(if dir { RMDIR } else { REMOVE }, &string_body(path))
    }
}

/// Whether the VERSION packet (type byte, version, then name and data pairs) names
/// [`POSIX_RENAME`]; extensions that cannot be read count as not offered.
fn offers_posix_rename(packet: &[u8]) -> bool {
    let mut fields = Fields::new(packet.get(5..).unwrap_or_default());
    while !fields.is_empty() {
        let Ok(name) = fields.string(MAX_NAME) else {
            return false;
        };
        if fields.string(MAX_NAME).is_err() {
            return false;
        }
        if name == POSIX_RENAME {
            return true;
        }
    }
    false
}

fn string_body(text: &str) -> Vec<u8> {
    let mut body = Vec::new();
    put_string(&mut body, text.as_bytes());
    body
}

/// The error for a reply that is not the one expected: a status says why, anything else
/// breaks the protocol.
fn refusal(response: Response) -> Error {
    match response {
        Response::Status { code, message, .. } if code != OK => Error::Status(
            code,
            crate::hosts::printable(&String::from_utf8_lossy(&message)),
        ),
        _ => Error::Malformed,
    }
}

#[cfg(test)]
pub mod fake;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn framed(packet: &[u8]) -> Vec<u8> {
        let mut out = (packet.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(packet);
        out
    }

    #[test]
    fn packets_over_the_limit_are_refused_before_they_are_read() {
        let mut huge = io::Cursor::new(((MAX_PACKET + 1) as u32).to_be_bytes().to_vec());
        assert_eq!(read_packet(&mut huge), Err(Error::Malformed));
        let mut empty = io::Cursor::new(0u32.to_be_bytes().to_vec());
        assert_eq!(read_packet(&mut empty), Err(Error::Malformed));
        let mut short = io::Cursor::new(framed(&[STATUS, 0, 0])[..5].to_vec());
        assert!(matches!(read_packet(&mut short), Err(Error::Io(_))));
    }

    #[test]
    fn counts_and_lengths_are_checked_against_the_packet() {
        // A NAME reply that claims four billion names in a few bytes.
        let mut packet = vec![NAME, 0, 0, 0, 1];
        packet.extend_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(parse(&packet), Err(Error::Malformed));
        // A handle longer than 256 bytes.
        let mut packet = vec![HANDLE, 0, 0, 0, 1];
        put_string(&mut packet, &[7; MAX_HANDLE + 1]);
        assert_eq!(parse(&packet), Err(Error::Malformed));
        // A name longer than MAX_NAME.
        let name = Name {
            filename: vec![b'a'; MAX_NAME + 1],
            longname: Vec::new(),
            attrs: Attrs::default(),
        };
        let packet = encode(&Response::Name {
            id: 1,
            names: vec![name],
        });
        assert_eq!(parse(&packet), Err(Error::Malformed));
        // Extended attributes that cannot fit.
        let mut packet = vec![ATTRS, 0, 0, 0, 1];
        put_u32(&mut packet, ATTR_EXTENDED);
        put_u32(&mut packet, 1_000_000);
        assert_eq!(parse(&packet), Err(Error::Malformed));
        // Bytes after the fields, and unknown types.
        let mut packet = encode(&Response::Handle {
            id: 1,
            handle: b"h".to_vec(),
        });
        packet.push(0);
        assert_eq!(parse(&packet), Err(Error::Malformed));
        assert_eq!(parse(&[99, 0, 0, 0, 1]), Err(Error::Malformed));
        assert_eq!(parse(&[]), Err(Error::Malformed));
    }

    #[test]
    fn replies_read_back_as_written() {
        let attrs = Attrs {
            size: Some(1 << 40),
            ids: Some((1000, 100)),
            permissions: Some(0o100_644),
            times: Some((1, 2)),
            extended: vec![(b"a@b".to_vec(), b"v".to_vec())],
        };
        for response in [
            Response::Version(3),
            Response::Status {
                id: 7,
                code: EOF,
                message: b"End of file".to_vec(),
            },
            Response::Data {
                id: 8,
                data: vec![1, 2, 3],
            },
            Response::Attrs { id: 9, attrs },
            Response::Name {
                id: 10,
                names: vec![Name {
                    filename: b"x".to_vec(),
                    longname: b"-rw x".to_vec(),
                    attrs: Attrs::default(),
                }],
            },
        ] {
            assert_eq!(parse(&encode(&response)), Ok(response));
        }
        // An old server's status without message.
        assert_eq!(
            parse(&[STATUS, 0, 0, 0, 2, 0, 0, 0, 4]),
            Ok(Response::Status {
                id: 2,
                code: 4,
                message: Vec::new()
            })
        );
    }

    #[test]
    fn unusable_names_are_left_out_of_a_listing() {
        let mut listing = Listing::default();
        for name in [
            &b"."[..],
            b"..",
            b"ok",
            b"a/b",
            b"nul\0",
            b"\xff\xfe",
            b"",
            &[b'n'; 256],
        ] {
            assert!(listing.push(name, Kind::File, None));
        }
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.skipped, 5);
        // A control character is a legal name; it is shown escaped, never acted on blindly.
        assert!(listing.push(b"line\nbreak", Kind::File, None));
        assert_eq!(listing.entries.len(), 2);
    }

    #[test]
    fn a_listing_ends_even_if_the_server_never_says_eof() {
        // Replies without a usable name (none, `.`, or names left out) and never EOF.
        let mut replies = framed(&encode(&Response::Version(3)));
        replies.extend(framed(&encode(&Response::Handle {
            id: 1,
            handle: b"h".to_vec(),
        })));
        let rounds = MAX_LISTING as u32;
        for id in 2..rounds + 2 {
            replies.extend(framed(&encode(&Response::Name {
                id,
                names: Vec::new(),
            })));
        }
        replies.extend(framed(&encode(&Response::Status {
            id: rounds + 2,
            code: OK,
            message: Vec::new(),
        })));
        let mut client = Client::start(io::Cursor::new(replies), io::sink()).expect("hello");
        let listing = client.list("/").expect("a listing");
        assert!(listing.entries.is_empty() && listing.more);
    }

    #[test]
    fn a_reply_to_another_request_is_refused() {
        let mut replies = framed(&encode(&Response::Version(3)));
        replies.extend(framed(&encode(&Response::Name {
            id: 99,
            names: Vec::new(),
        })));
        let mut client = Client::start(io::Cursor::new(replies), io::sink()).expect("hello");
        assert_eq!(client.realpath("."), Err(Error::Malformed));
    }

    #[test]
    fn a_read_takes_no_more_than_asked_for() {
        let mut replies = framed(&encode(&Response::Version(3)));
        replies.extend(framed(&encode(&Response::Handle {
            id: 1,
            handle: b"h".to_vec(),
        })));
        replies.extend(framed(&encode(&Response::Data {
            id: 2,
            data: vec![b'x'; CHUNK as usize + 1],
        })));
        let mut client = Client::start(io::Cursor::new(replies), io::sink()).expect("hello");
        let mut out = Vec::new();
        assert_eq!(
            client.read("f", &mut out, u64::MAX, &mut |_| {}),
            Err(Error::Malformed)
        );
        assert!(out.is_empty());
    }

    #[test]
    fn the_client_works_with_the_fake_server() {
        let dir = TempDir::sub("sftp-client");
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"hello").unwrap();
        let mut client = fake::client(dir.path());
        assert_eq!(client.realpath(".").unwrap(), "/");
        let listing = client.list("/").unwrap();
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["sub", "a.txt"]);
        assert_eq!(listing.entries[0].kind, Kind::Dir);
        assert_eq!(listing.entries[1].size, Some(5));
        let mut out = Vec::new();
        assert_eq!(
            client.read("/a.txt", &mut out, 3, &mut |_| {}).unwrap(),
            (3, true)
        );
        assert_eq!(out, b"hel");
        let big = vec![b'z'; 100_000];
        let mut seen = 0;
        client
            .write("/sub/big", &mut &big[..], &mut |done| seen = done)
            .unwrap();
        assert_eq!(seen, 100_000);
        assert_eq!(std::fs::read(dir.join("sub/big")).unwrap(), big);
        // A new file never replaces one.
        assert!(matches!(
            client.write("/a.txt", &mut &b"x"[..], &mut |_| {}),
            Err(Error::Status(..))
        ));
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"hello");
        // posix-rename replaces in one step; permission bits can be set.
        assert!(client.offers_posix_rename());
        client.posix_rename("/sub/big", "/a.txt").unwrap();
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), big);
        client.set_permissions("/a.txt", 0o640).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &dir.join("a.txt").metadata().unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o640);
        client
            .write("/sub/big", &mut &big[..], &mut |_| {})
            .unwrap();
        client.rename("/a.txt", "/b.txt").unwrap();
        client.remove("/b.txt", false).unwrap();
        assert!(client.remove("/sub", true).is_err(), "not empty");
        client.remove("/sub/big", false).unwrap();
        client.remove("/sub", true).unwrap();
        assert!(client.list("/").unwrap().entries.is_empty());
    }
}
