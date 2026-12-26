// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages between Patina's window and its session service (`patina --session-daemon`,
//! see `persist_daemon.rs`), which keeps shells running while no window is open.
//!
//! The transport is a `SOCK_SEQPACKET` unix socket (`persist_sock.rs`): one message is one
//! frame, so boundaries are kept and a send is all or nothing. A frame is a header of four bytes
//! (kind, flags, two reserved zero bytes) and a payload of at most [`MAX_PAYLOAD`] bytes with
//! little-endian fields. Strings are a `u32` length and UTF-8 without NUL; optional values are a
//! `u8` (0 or 1) and the value; lists are a `u16` count. Decoding is strict: an unknown kind,
//! reserved bits, a value out of its limits or trailing bytes are errors, and the receiver
//! closes the connection on any error.
//!
//! Plain Rust without `crate::` imports: the fuzz crate and the integration test
//! (`tests/sessions.rs`) compile this file as it is.

/// Version of the protocol; both sides must speak the same one.
pub const PROTOCOL: u16 = 1;
/// The first bytes of the greetings.
pub const MAGIC: [u8; 8] = *b"PATSESS\0";
/// Bytes of the frame header.
pub const HEADER: usize = 4;
/// Most bytes of a frame's payload.
pub const MAX_PAYLOAD: usize = 64 * 1024;
/// Most bytes of a whole frame.
pub const MAX_FRAME: usize = HEADER + MAX_PAYLOAD;
/// Most bytes of the layout the window keeps in the service.
pub const MAX_LAYOUT: usize = 1024 * 1024;
/// Most arguments of a program to start.
pub const MAX_ARGS: usize = 256;
/// Most extra environment variables of a program to start.
pub const MAX_ENV: usize = 512;
/// Most bytes of one argument or environment value.
pub const MAX_STR: usize = 16 * 1024;
/// Most bytes of an environment variable's name.
pub const MAX_KEY: usize = 256;
/// Most bytes of a program path or working folder.
pub const MAX_PATH: usize = 4096;
/// Most shells one service keeps (the same as the most panes of a window, `session::MAX_PANES`).
pub const MAX_SHELLS: usize = 256;

/// What a connection is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The window's control connection: lists shells, keeps the layout.
    Control = 1,
    /// One pane: starts or attaches to one shell and carries its input and output.
    Pane = 2,
}

/// Why the service refused a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another protocol version.
    Version = 1,
    /// The administrator's policy forbids kept shells.
    Policy = 2,
    /// The service keeps as many shells as it may.
    Full = 3,
    /// No such shell (it ended meanwhile).
    Unknown = 4,
    /// The program could not be started, or the request makes no sense.
    Invalid = 5,
}

/// The size of a terminal: cells (at least one each) and the pixels of one cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Winsize {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u16,
    pub cell_h: u16,
}

/// A program to start in a new PTY (`None`: the user's shell).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnRequest {
    pub program: Option<String>,
    pub args: Vec<String>,
    /// An absolute folder.
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub size: Winsize,
}

/// One kept shell as `List` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellInfo {
    pub id: u64,
    pub pid: u32,
    pub size: Winsize,
    /// Seconds since the Unix epoch.
    pub created: u64,
    /// A pane connection is attached.
    pub attached: bool,
}

/// Messages from the window to the service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToDaemon {
    Hello {
        version: u16,
        role: Role,
    },
    List,
    SetLayout {
        more: bool,
        chunk: Vec<u8>,
    },
    GetLayout,
    Shutdown,
    /// On a control connection: the shell `id` is to end (for a pane whose own connection is
    /// full or gone).
    KillShell {
        id: u64,
    },
    Spawn(SpawnRequest),
    Attach {
        id: u64,
        size: Winsize,
    },
    Input(Vec<u8>),
    Resize(Winsize),
    Detach,
    Kill,
}

/// Messages from the service to the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromDaemon {
    Welcome {
        version: u16,
        pid: u32,
    },
    Refused(Refusal),
    Shells(Vec<ShellInfo>),
    /// A piece of the layout; empty and without `more`: there is none.
    Layout {
        more: bool,
        chunk: Vec<u8>,
    },
    /// The shell runs; the frame carries a copy of the PTY's master side (may be missing).
    Ready {
        id: u64,
        pid: u32,
    },
    Output(Vec<u8>),
    /// The replay of the kept output is complete; live output follows.
    ReplayEnd,
    /// The shell ended (raw wait status, `None`: unknown). Always the last frame.
    Exit {
        status: Option<i32>,
    },
    /// Another connection attached to the shell; this one ends.
    Taken,
}

/// Why a frame could not be encoded or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtoError {
    Short,
    Trailing,
    Kind,
    Reserved,
    Flags,
    Magic,
    TooLarge,
    Utf8,
    Nul,
    Value,
}

mod kind {
    pub const HELLO: u8 = 0x01;
    pub const LIST: u8 = 0x10;
    pub const SET_LAYOUT: u8 = 0x11;
    pub const GET_LAYOUT: u8 = 0x12;
    pub const SHUTDOWN: u8 = 0x13;
    pub const KILL_SHELL: u8 = 0x14;
    pub const SPAWN: u8 = 0x20;
    pub const ATTACH: u8 = 0x21;
    pub const INPUT: u8 = 0x30;
    pub const RESIZE: u8 = 0x31;
    pub const DETACH: u8 = 0x32;
    pub const KILL: u8 = 0x33;
    pub const WELCOME: u8 = 0x81;
    pub const REFUSED: u8 = 0x82;
    pub const SHELLS: u8 = 0x90;
    pub const LAYOUT: u8 = 0x91;
    pub const READY: u8 = 0xA0;
    pub const OUTPUT: u8 = 0xB0;
    pub const REPLAY_END: u8 = 0xB1;
    pub const EXIT: u8 = 0xB2;
    pub const TAKEN: u8 = 0xB3;
}

/// Flag bit of the layout pieces: more pieces follow.
const MORE: u8 = 1;

/// Builds one frame.
struct Out(Vec<u8>);

impl Out {
    fn new(kind: u8, flags: u8) -> Self {
        Self(vec![kind, flags, 0, 0])
    }

    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.0.extend_from_slice(value);
    }

    fn str(&mut self, value: &str, max: usize) -> Result<(), ProtoError> {
        check_str(value, max)?;
        self.u32(value.len() as u32);
        self.bytes(value.as_bytes());
        Ok(())
    }

    fn count(&mut self, len: usize, max: usize) -> Result<(), ProtoError> {
        if len > max {
            return Err(ProtoError::TooLarge);
        }
        self.u16(len as u16);
        Ok(())
    }

    fn size(&mut self, size: Winsize) -> Result<(), ProtoError> {
        check_size(size)?;
        self.u16(size.cols);
        self.u16(size.rows);
        self.u16(size.cell_w);
        self.u16(size.cell_h);
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, ProtoError> {
        if self.0.len() > MAX_FRAME {
            return Err(ProtoError::TooLarge);
        }
        Ok(self.0)
    }
}

/// Reads one frame's payload.
struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], ProtoError> {
        if self.0.len() < len {
            return Err(ProtoError::Short);
        }
        let (head, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, ProtoError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ProtoError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, ProtoError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, ProtoError> {
        let bytes = self.take(8)?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(raw))
    }

    fn flag(&mut self) -> Result<bool, ProtoError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProtoError::Value),
        }
    }

    fn str(&mut self, max: usize) -> Result<String, ProtoError> {
        let len = self.u32()? as usize;
        if len > max {
            return Err(ProtoError::TooLarge);
        }
        let bytes = self.take(len)?;
        let text = std::str::from_utf8(bytes).map_err(|_| ProtoError::Utf8)?;
        check_str(text, max)?;
        Ok(text.to_owned())
    }

    fn count(&mut self, max: usize) -> Result<usize, ProtoError> {
        let count = usize::from(self.u16()?);
        if count > max {
            return Err(ProtoError::TooLarge);
        }
        Ok(count)
    }

    fn size(&mut self) -> Result<Winsize, ProtoError> {
        let size = Winsize {
            cols: self.u16()?,
            rows: self.u16()?,
            cell_w: self.u16()?,
            cell_h: self.u16()?,
        };
        check_size(size)?;
        Ok(size)
    }

    fn magic(&mut self) -> Result<(), ProtoError> {
        if self.take(MAGIC.len())? != MAGIC {
            return Err(ProtoError::Magic);
        }
        Ok(())
    }

    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    fn end(&self) -> Result<(), ProtoError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(ProtoError::Trailing)
        }
    }
}

fn check_str(value: &str, max: usize) -> Result<(), ProtoError> {
    if value.len() > max {
        return Err(ProtoError::TooLarge);
    }
    if value.contains('\0') {
        return Err(ProtoError::Nul);
    }
    Ok(())
}

fn check_size(size: Winsize) -> Result<(), ProtoError> {
    if size.cols == 0 || size.rows == 0 {
        return Err(ProtoError::Value);
    }
    Ok(())
}

fn check_spawn(req: &SpawnRequest) -> Result<(), ProtoError> {
    if req.program.as_deref() == Some("") {
        return Err(ProtoError::Value);
    }
    if req.cwd.as_deref().is_some_and(|cwd| !cwd.starts_with('/')) {
        return Err(ProtoError::Value);
    }
    if req
        .env
        .iter()
        .any(|(key, _)| key.is_empty() || key.contains('='))
    {
        return Err(ProtoError::Value);
    }
    Ok(())
}

/// Splits a frame into kind, flags and payload.
fn split(frame: &[u8]) -> Result<(u8, u8, In<'_>), ProtoError> {
    if frame.len() < HEADER {
        return Err(ProtoError::Short);
    }
    if frame.len() > MAX_FRAME {
        return Err(ProtoError::TooLarge);
    }
    if frame[2] != 0 || frame[3] != 0 {
        return Err(ProtoError::Reserved);
    }
    Ok((frame[0], frame[1], In(&frame[HEADER..])))
}

/// Raw bytes of an input or output frame: at least one, at most [`MAX_PAYLOAD`].
fn check_data(data: &[u8]) -> Result<(), ProtoError> {
    if data.is_empty() {
        return Err(ProtoError::Value);
    }
    if data.len() > MAX_PAYLOAD {
        return Err(ProtoError::TooLarge);
    }
    Ok(())
}

pub fn encode_to_daemon(msg: &ToDaemon) -> Result<Vec<u8>, ProtoError> {
    let out = match msg {
        ToDaemon::Hello { version, role } => {
            let mut out = Out::new(kind::HELLO, 0);
            out.bytes(&MAGIC);
            out.u16(*version);
            out.u8(*role as u8);
            out
        }
        ToDaemon::List => Out::new(kind::LIST, 0),
        ToDaemon::SetLayout { more, chunk } => {
            if chunk.len() > MAX_PAYLOAD {
                return Err(ProtoError::TooLarge);
            }
            let mut out = Out::new(kind::SET_LAYOUT, if *more { MORE } else { 0 });
            out.bytes(chunk);
            out
        }
        ToDaemon::GetLayout => Out::new(kind::GET_LAYOUT, 0),
        ToDaemon::Shutdown => Out::new(kind::SHUTDOWN, 0),
        ToDaemon::KillShell { id } => {
            let mut out = Out::new(kind::KILL_SHELL, 0);
            out.u64(*id);
            out
        }
        ToDaemon::Spawn(req) => {
            check_spawn(req)?;
            let mut out = Out::new(kind::SPAWN, 0);
            match &req.program {
                Some(program) => {
                    out.u8(1);
                    out.str(program, MAX_PATH)?;
                }
                None => out.u8(0),
            }
            out.count(req.args.len(), MAX_ARGS)?;
            for arg in &req.args {
                out.str(arg, MAX_STR)?;
            }
            match &req.cwd {
                Some(cwd) => {
                    out.u8(1);
                    out.str(cwd, MAX_PATH)?;
                }
                None => out.u8(0),
            }
            out.count(req.env.len(), MAX_ENV)?;
            for (key, value) in &req.env {
                out.str(key, MAX_KEY)?;
                out.str(value, MAX_STR)?;
            }
            out.size(req.size)?;
            out
        }
        ToDaemon::Attach { id, size } => {
            let mut out = Out::new(kind::ATTACH, 0);
            out.u64(*id);
            out.size(*size)?;
            out
        }
        ToDaemon::Input(data) => {
            check_data(data)?;
            let mut out = Out::new(kind::INPUT, 0);
            out.bytes(data);
            out
        }
        ToDaemon::Resize(size) => {
            let mut out = Out::new(kind::RESIZE, 0);
            out.size(*size)?;
            out
        }
        ToDaemon::Detach => Out::new(kind::DETACH, 0),
        ToDaemon::Kill => Out::new(kind::KILL, 0),
    };
    out.finish()
}

pub fn decode_to_daemon(frame: &[u8]) -> Result<ToDaemon, ProtoError> {
    let (kind, flags, mut input) = split(frame)?;
    if flags != 0 && !(kind == kind::SET_LAYOUT && flags == MORE) {
        return Err(ProtoError::Flags);
    }
    let msg = match kind {
        kind::HELLO => {
            input.magic()?;
            let version = input.u16()?;
            let role = match input.u8()? {
                1 => Role::Control,
                2 => Role::Pane,
                _ => return Err(ProtoError::Value),
            };
            ToDaemon::Hello { version, role }
        }
        kind::LIST => ToDaemon::List,
        kind::SET_LAYOUT => ToDaemon::SetLayout {
            more: flags == MORE,
            chunk: input.rest().to_vec(),
        },
        kind::GET_LAYOUT => ToDaemon::GetLayout,
        kind::SHUTDOWN => ToDaemon::Shutdown,
        kind::KILL_SHELL => ToDaemon::KillShell { id: input.u64()? },
        kind::SPAWN => {
            let program = if input.flag()? {
                Some(input.str(MAX_PATH)?)
            } else {
                None
            };
            let count = input.count(MAX_ARGS)?;
            let mut args = Vec::with_capacity(count);
            for _ in 0..count {
                args.push(input.str(MAX_STR)?);
            }
            let cwd = if input.flag()? {
                Some(input.str(MAX_PATH)?)
            } else {
                None
            };
            let count = input.count(MAX_ENV)?;
            let mut env = Vec::with_capacity(count);
            for _ in 0..count {
                let key = input.str(MAX_KEY)?;
                let value = input.str(MAX_STR)?;
                env.push((key, value));
            }
            let size = input.size()?;
            let req = SpawnRequest {
                program,
                args,
                cwd,
                env,
                size,
            };
            check_spawn(&req)?;
            ToDaemon::Spawn(req)
        }
        kind::ATTACH => ToDaemon::Attach {
            id: input.u64()?,
            size: input.size()?,
        },
        kind::INPUT => {
            let data = input.rest();
            check_data(data)?;
            ToDaemon::Input(data.to_vec())
        }
        kind::RESIZE => ToDaemon::Resize(input.size()?),
        kind::DETACH => ToDaemon::Detach,
        kind::KILL => ToDaemon::Kill,
        _ => return Err(ProtoError::Kind),
    };
    input.end()?;
    Ok(msg)
}

pub fn encode_from_daemon(msg: &FromDaemon) -> Result<Vec<u8>, ProtoError> {
    let out = match msg {
        FromDaemon::Welcome { version, pid } => {
            let mut out = Out::new(kind::WELCOME, 0);
            out.bytes(&MAGIC);
            out.u16(*version);
            out.u32(*pid);
            out
        }
        FromDaemon::Refused(why) => {
            let mut out = Out::new(kind::REFUSED, 0);
            out.u8(*why as u8);
            out
        }
        FromDaemon::Shells(shells) => {
            let mut out = Out::new(kind::SHELLS, 0);
            out.count(shells.len(), MAX_SHELLS)?;
            for shell in shells {
                out.u64(shell.id);
                out.u32(shell.pid);
                out.size(shell.size)?;
                out.u64(shell.created);
                out.u8(u8::from(shell.attached));
            }
            out
        }
        FromDaemon::Layout { more, chunk } => {
            if chunk.len() > MAX_PAYLOAD {
                return Err(ProtoError::TooLarge);
            }
            let mut out = Out::new(kind::LAYOUT, if *more { MORE } else { 0 });
            out.bytes(chunk);
            out
        }
        FromDaemon::Ready { id, pid } => {
            let mut out = Out::new(kind::READY, 0);
            out.u64(*id);
            out.u32(*pid);
            out
        }
        FromDaemon::Output(data) => {
            check_data(data)?;
            let mut out = Out::new(kind::OUTPUT, 0);
            out.bytes(data);
            out
        }
        FromDaemon::ReplayEnd => Out::new(kind::REPLAY_END, 0),
        FromDaemon::Exit { status } => {
            let mut out = Out::new(kind::EXIT, 0);
            out.u8(u8::from(status.is_some()));
            out.u32(status.unwrap_or(0) as u32);
            out
        }
        FromDaemon::Taken => Out::new(kind::TAKEN, 0),
    };
    out.finish()
}

pub fn decode_from_daemon(frame: &[u8]) -> Result<FromDaemon, ProtoError> {
    let (kind, flags, mut input) = split(frame)?;
    if flags != 0 && !(kind == kind::LAYOUT && flags == MORE) {
        return Err(ProtoError::Flags);
    }
    let msg = match kind {
        kind::WELCOME => {
            input.magic()?;
            FromDaemon::Welcome {
                version: input.u16()?,
                pid: input.u32()?,
            }
        }
        kind::REFUSED => FromDaemon::Refused(match input.u8()? {
            1 => Refusal::Version,
            2 => Refusal::Policy,
            3 => Refusal::Full,
            4 => Refusal::Unknown,
            5 => Refusal::Invalid,
            _ => return Err(ProtoError::Value),
        }),
        kind::SHELLS => {
            let count = input.count(MAX_SHELLS)?;
            let mut shells = Vec::with_capacity(count);
            for _ in 0..count {
                shells.push(ShellInfo {
                    id: input.u64()?,
                    pid: input.u32()?,
                    size: input.size()?,
                    created: input.u64()?,
                    attached: input.flag()?,
                });
            }
            FromDaemon::Shells(shells)
        }
        kind::LAYOUT => FromDaemon::Layout {
            more: flags == MORE,
            chunk: input.rest().to_vec(),
        },
        kind::READY => FromDaemon::Ready {
            id: input.u64()?,
            pid: input.u32()?,
        },
        kind::OUTPUT => {
            let data = output_payload(frame).ok_or(ProtoError::Value)?;
            input.rest();
            FromDaemon::Output(data.to_vec())
        }
        kind::REPLAY_END => FromDaemon::ReplayEnd,
        kind::EXIT => {
            let has = input.flag()?;
            let raw = input.u32()? as i32;
            if !has && raw != 0 {
                return Err(ProtoError::Value);
            }
            FromDaemon::Exit {
                status: has.then_some(raw),
            }
        }
        kind::TAKEN => FromDaemon::Taken,
        _ => return Err(ProtoError::Kind),
    };
    input.end()?;
    Ok(msg)
}

/// The payload of a well-formed `Output` frame, without copying it (`None`: another frame, or
/// a malformed one).
pub fn output_payload(frame: &[u8]) -> Option<&[u8]> {
    if frame.len() <= HEADER || frame.len() > MAX_FRAME {
        return None;
    }
    if frame[0] != kind::OUTPUT || frame[1] != 0 || frame[2] != 0 || frame[3] != 0 {
        return None;
    }
    Some(&frame[HEADER..])
}

/// Hands `bytes` to `out` as `Output` frames of at most [`MAX_PAYLOAD`] bytes each (nothing for
/// no bytes).
pub fn push_output_frames(bytes: &[u8], out: &mut impl FnMut(Vec<u8>)) {
    for piece in bytes.chunks(MAX_PAYLOAD) {
        let mut frame = Vec::with_capacity(HEADER + piece.len());
        frame.extend_from_slice(&[kind::OUTPUT, 0, 0, 0]);
        frame.extend_from_slice(piece);
        out(frame);
    }
}

/// The pieces of a layout of `json` (at most [`MAX_PAYLOAD`] bytes each, `true`: more follow).
/// An empty layout is one empty last piece.
pub fn layout_chunks(json: &[u8]) -> impl Iterator<Item = (bool, &[u8])> {
    let count = json.len().div_ceil(MAX_PAYLOAD).max(1);
    (0..count).map(move |index| {
        let start = index * MAX_PAYLOAD;
        let end = (start + MAX_PAYLOAD).min(json.len());
        (index + 1 < count, &json[start..end])
    })
}

/// Puts the pieces of a layout together again.
#[derive(Default)]
pub struct LayoutAssembler {
    buf: Vec<u8>,
}

impl LayoutAssembler {
    /// Adds a piece; the whole layout once the last piece came. More than [`MAX_LAYOUT`] bytes
    /// are refused (and what came so far is dropped).
    pub fn push(&mut self, more: bool, chunk: &[u8]) -> Result<Option<Vec<u8>>, ProtoError> {
        if self.buf.len() + chunk.len() > MAX_LAYOUT {
            self.buf = Vec::new();
            return Err(ProtoError::TooLarge);
        }
        self.buf.extend_from_slice(chunk);
        if more {
            Ok(None)
        } else {
            Ok(Some(std::mem::take(&mut self.buf)))
        }
    }

    /// Bytes held so far.
    #[cfg(any(test, fuzzing))]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[cfg(any(test, fuzzing))]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Winsize = Winsize {
        cols: 80,
        rows: 24,
        cell_w: 9,
        cell_h: 18,
    };

    fn spawn() -> SpawnRequest {
        SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: vec!["-c".to_owned(), "echo hi".to_owned()],
            cwd: Some("/tmp".to_owned()),
            env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
            size: SIZE,
        }
    }

    #[test]
    fn every_message_reads_back() {
        let to = [
            ToDaemon::Hello {
                version: PROTOCOL,
                role: Role::Pane,
            },
            ToDaemon::Hello {
                version: 7,
                role: Role::Control,
            },
            ToDaemon::List,
            ToDaemon::SetLayout {
                more: true,
                chunk: b"{\"a\"".to_vec(),
            },
            ToDaemon::SetLayout {
                more: false,
                chunk: Vec::new(),
            },
            ToDaemon::GetLayout,
            ToDaemon::Shutdown,
            ToDaemon::KillShell { id: u64::MAX },
            ToDaemon::Spawn(spawn()),
            ToDaemon::Spawn(SpawnRequest {
                program: None,
                args: Vec::new(),
                cwd: None,
                env: Vec::new(),
                size: SIZE,
            }),
            ToDaemon::Attach {
                id: u64::MAX,
                size: SIZE,
            },
            ToDaemon::Input(b"ls\r".to_vec()),
            ToDaemon::Resize(SIZE),
            ToDaemon::Detach,
            ToDaemon::Kill,
        ];
        for msg in to {
            let frame = encode_to_daemon(&msg).unwrap();
            assert!(frame.len() <= MAX_FRAME);
            assert_eq!(decode_to_daemon(&frame), Ok(msg));
        }
        let from = [
            FromDaemon::Welcome {
                version: PROTOCOL,
                pid: 4242,
            },
            FromDaemon::Refused(Refusal::Version),
            FromDaemon::Refused(Refusal::Policy),
            FromDaemon::Refused(Refusal::Full),
            FromDaemon::Refused(Refusal::Unknown),
            FromDaemon::Refused(Refusal::Invalid),
            FromDaemon::Shells(Vec::new()),
            FromDaemon::Shells(vec![ShellInfo {
                id: 9,
                pid: 99,
                size: SIZE,
                created: 1_700_000_000,
                attached: true,
            }]),
            FromDaemon::Layout {
                more: true,
                chunk: b"x".to_vec(),
            },
            FromDaemon::Layout {
                more: false,
                chunk: Vec::new(),
            },
            FromDaemon::Ready { id: 1, pid: 2 },
            FromDaemon::Output(b"hello".to_vec()),
            FromDaemon::ReplayEnd,
            FromDaemon::Exit { status: None },
            FromDaemon::Exit {
                status: Some(3 << 8),
            },
            FromDaemon::Exit { status: Some(-1) },
            FromDaemon::Taken,
        ];
        for msg in from {
            let frame = encode_from_daemon(&msg).unwrap();
            assert!(frame.len() <= MAX_FRAME);
            assert_eq!(decode_from_daemon(&frame), Ok(msg));
        }
    }

    #[test]
    fn limits_hold_at_the_edge_and_fail_beyond() {
        let ok = |req: &SpawnRequest| {
            let frame = encode_to_daemon(&ToDaemon::Spawn(req.clone()));
            frame.and_then(|frame| decode_to_daemon(&frame))
        };
        let mut req = spawn();
        req.args = vec!["a".to_owned(); MAX_ARGS];
        assert!(ok(&req).is_ok());
        req.args.push("a".to_owned());
        assert_eq!(ok(&req), Err(ProtoError::TooLarge));

        let mut req = spawn();
        req.env = (0..MAX_ENV)
            .map(|i| (format!("K{i}"), String::new()))
            .collect();
        assert!(ok(&req).is_ok());
        req.env.push(("X".to_owned(), String::new()));
        assert_eq!(ok(&req), Err(ProtoError::TooLarge));

        let mut req = spawn();
        req.args = vec!["x".repeat(MAX_STR)];
        assert!(ok(&req).is_ok());
        req.args = vec!["x".repeat(MAX_STR + 1)];
        assert_eq!(ok(&req), Err(ProtoError::TooLarge));

        let mut req = spawn();
        req.env = vec![("K".repeat(MAX_KEY), "v".to_owned())];
        assert!(ok(&req).is_ok());
        req.env = vec![("K".repeat(MAX_KEY + 1), "v".to_owned())];
        assert_eq!(ok(&req), Err(ProtoError::TooLarge));

        let mut req = spawn();
        req.program = Some(format!("/{}", "p".repeat(MAX_PATH - 1)));
        assert!(ok(&req).is_ok());
        req.program = Some(format!("/{}", "p".repeat(MAX_PATH)));
        assert_eq!(ok(&req), Err(ProtoError::TooLarge));

        // The whole request must fit into one frame.
        let mut req = spawn();
        req.args = vec!["x".repeat(MAX_STR); 5];
        assert_eq!(ok(&req), Err(ProtoError::TooLarge));

        let input = vec![b'a'; MAX_PAYLOAD];
        let frame = encode_to_daemon(&ToDaemon::Input(input.clone())).unwrap();
        assert_eq!(frame.len(), MAX_FRAME);
        assert_eq!(decode_to_daemon(&frame), Ok(ToDaemon::Input(input)));
        assert_eq!(
            encode_to_daemon(&ToDaemon::Input(vec![b'a'; MAX_PAYLOAD + 1])),
            Err(ProtoError::TooLarge)
        );
        let mut long = frame.clone();
        long.push(b'a');
        assert_eq!(decode_to_daemon(&long), Err(ProtoError::TooLarge));
        assert_eq!(
            encode_from_daemon(&FromDaemon::Output(vec![b'a'; MAX_PAYLOAD + 1])),
            Err(ProtoError::TooLarge)
        );
        assert_eq!(
            encode_to_daemon(&ToDaemon::Input(Vec::new())),
            Err(ProtoError::Value)
        );

        let shells = vec![
            ShellInfo {
                id: 1,
                pid: 1,
                size: SIZE,
                created: 0,
                attached: false,
            };
            MAX_SHELLS + 1
        ];
        assert_eq!(
            encode_from_daemon(&FromDaemon::Shells(shells[..MAX_SHELLS].to_vec()))
                .and_then(|frame| decode_from_daemon(&frame))
                .map(|msg| matches!(msg, FromDaemon::Shells(list) if list.len() == MAX_SHELLS)),
            Ok(true)
        );
        assert_eq!(
            encode_from_daemon(&FromDaemon::Shells(shells)),
            Err(ProtoError::TooLarge)
        );
    }

    #[test]
    fn malformed_frames_are_refused() {
        let good = encode_to_daemon(&ToDaemon::List).unwrap();
        assert_eq!(decode_to_daemon(&good[..3]), Err(ProtoError::Short));
        let mut reserved = good.clone();
        reserved[3] = 1;
        assert_eq!(decode_to_daemon(&reserved), Err(ProtoError::Reserved));
        let mut flags = good.clone();
        flags[1] = 1;
        assert_eq!(decode_to_daemon(&flags), Err(ProtoError::Flags));
        let mut layout = encode_to_daemon(&ToDaemon::SetLayout {
            more: true,
            chunk: Vec::new(),
        })
        .unwrap();
        layout[1] = 2;
        assert_eq!(decode_to_daemon(&layout), Err(ProtoError::Flags));
        let mut trailing = good.clone();
        trailing.push(0);
        assert_eq!(decode_to_daemon(&trailing), Err(ProtoError::Trailing));
        assert_eq!(decode_to_daemon(&[0x7F, 0, 0, 0]), Err(ProtoError::Kind));
        // A frame of the other direction is unknown here.
        assert_eq!(
            decode_to_daemon(&encode_from_daemon(&FromDaemon::Taken).unwrap()),
            Err(ProtoError::Kind)
        );

        let mut hello = encode_to_daemon(&ToDaemon::Hello {
            version: PROTOCOL,
            role: Role::Pane,
        })
        .unwrap();
        hello[HEADER] = b'X';
        assert_eq!(decode_to_daemon(&hello), Err(ProtoError::Magic));
        let mut role = encode_to_daemon(&ToDaemon::Hello {
            version: PROTOCOL,
            role: Role::Pane,
        })
        .unwrap();
        *role.last_mut().unwrap() = 3;
        assert_eq!(decode_to_daemon(&role), Err(ProtoError::Value));

        let mut req = spawn();
        req.args = vec!["a\0b".to_owned()];
        assert_eq!(
            encode_to_daemon(&ToDaemon::Spawn(req)),
            Err(ProtoError::Nul)
        );
        let mut req = spawn();
        req.cwd = Some("relative".to_owned());
        assert_eq!(
            encode_to_daemon(&ToDaemon::Spawn(req)),
            Err(ProtoError::Value)
        );
        let mut req = spawn();
        req.size.cols = 0;
        assert_eq!(
            encode_to_daemon(&ToDaemon::Spawn(req)),
            Err(ProtoError::Value)
        );
        let mut req = spawn();
        req.env = vec![("A=B".to_owned(), String::new())];
        assert_eq!(
            encode_to_daemon(&ToDaemon::Spawn(req)),
            Err(ProtoError::Value)
        );

        // Invalid UTF-8 and NUL on the wire: the program's bytes are patched in the frame.
        let frame = encode_to_daemon(&ToDaemon::Spawn(spawn())).unwrap();
        let at = HEADER + 1 + 4 + 1; // has, length, '/' -> the 'b' of /bin/sh
        let mut utf8 = frame.clone();
        utf8[at] = 0xFF;
        assert_eq!(decode_to_daemon(&utf8), Err(ProtoError::Utf8));
        let mut nul = frame.clone();
        nul[at] = 0;
        assert_eq!(decode_to_daemon(&nul), Err(ProtoError::Nul));
        let mut cut = frame.clone();
        cut.truncate(frame.len() - 1);
        assert_eq!(decode_to_daemon(&cut), Err(ProtoError::Short));
        let mut cols = frame;
        let len = cols.len();
        cols[len - 8] = 0;
        cols[len - 7] = 0;
        assert_eq!(decode_to_daemon(&cols), Err(ProtoError::Value));

        let mut exit = encode_from_daemon(&FromDaemon::Exit { status: None }).unwrap();
        exit[HEADER + 1] = 1;
        assert_eq!(decode_from_daemon(&exit), Err(ProtoError::Value));
        assert_eq!(
            decode_from_daemon(&[0xB0, 0, 0, 0]),
            Err(ProtoError::Value),
            "an empty output frame"
        );
    }

    #[test]
    fn output_frames_are_cut_and_read_without_copies() {
        let bytes: Vec<u8> = (0..MAX_PAYLOAD * 2 + 10).map(|i| i as u8).collect();
        let mut frames = Vec::new();
        push_output_frames(&bytes, &mut |frame| frames.push(frame));
        assert_eq!(frames.len(), 3);
        let mut back = Vec::new();
        for frame in &frames {
            assert!(frame.len() <= MAX_FRAME);
            back.extend_from_slice(output_payload(frame).unwrap());
            assert!(matches!(
                decode_from_daemon(frame),
                Ok(FromDaemon::Output(_))
            ));
        }
        assert_eq!(back, bytes);
        push_output_frames(&[], &mut |_| panic!("no frame for no bytes"));
        assert_eq!(output_payload(&[0xB1, 0, 0, 0]), None);
    }

    #[test]
    fn layouts_travel_in_pieces_up_to_the_limit() {
        let json = vec![b'x'; MAX_LAYOUT];
        let mut assembler = LayoutAssembler::default();
        let mut whole = None;
        for (more, chunk) in layout_chunks(&json) {
            assert!(chunk.len() <= MAX_PAYLOAD);
            whole = assembler.push(more, chunk).unwrap();
        }
        assert_eq!(whole.as_deref(), Some(&json[..]));
        assert_eq!(
            layout_chunks(&[]).collect::<Vec<_>>(),
            vec![(false, &[][..])]
        );

        let mut assembler = LayoutAssembler::default();
        for (_, chunk) in layout_chunks(&json) {
            assert_eq!(assembler.push(true, chunk), Ok(None));
        }
        assert_eq!(assembler.len(), json.len());
        assert_eq!(assembler.push(false, b"y"), Err(ProtoError::TooLarge));
        assert!(assembler.is_empty());
    }
}
