// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of the shell service (`shells.rs`) between a paired device and the target.
//!
//! They travel as session data (tags 0x30–0x3F of the range patina-link reserves for
//! sessions and sharing): a tag byte and big-endian fields. Texts (a shell's name and host)
//! are a length byte and at most [`MAX_LABEL`] bytes of UTF-8 without control or invisible
//! characters; the decoder refuses anything else, so what it reads is safe to show.

/// Most shells listed.
pub const MAX_LISTED: usize = 256;
/// Most bytes of a shell's name or host (256 entries stay far below a 64 KiB frame).
pub const MAX_LABEL: usize = 48;

/// One kept shell as the target lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub id: u64,
    pub cols: u16,
    pub rows: u16,
    /// Seconds since the Unix epoch.
    pub created: u64,
    /// When its terminal last had input or output, seconds since the Unix epoch (0: unknown).
    pub last_active: u64,
    /// A window or another device shows it now.
    pub attached: bool,
    /// The name of its pane in the target's window (empty: none).
    pub name: String,
    /// The host its pane was connected to (empty: a local shell).
    pub host: String,
}

/// A message of the shell service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellMsg {
    /// device → target: which shells are kept.
    List,
    /// target → device: the kept shells.
    Shells(Vec<Listed>),
    /// device → target: attach to a kept shell.
    Attach {
        id: u64,
        cols: u16,
        rows: u16,
    },
    /// device → target: start the user's shell.
    Spawn {
        cols: u16,
        rows: u16,
    },
    /// target → device: attached to (or started) the shell `id`.
    Attached {
        id: u64,
    },
    /// target → device: output of the attached shell.
    Output(Vec<u8>),
    /// device → target: input for the attached shell.
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    /// device → target: let the shell go (it keeps running).
    Detach,
    /// target → device: the attached shell ended.
    Exit,
    /// target → device: refused (see [`Refusal`]).
    Refused(Refusal),
}

/// Why the shell service refused a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Refusal {
    /// The grant does not include this.
    Rights = 1,
    /// No such shell, or nothing attached.
    Unknown = 2,
    /// The session service could not do it.
    Unavailable = 3,
    /// A message that could not be read.
    Malformed = 4,
}

const T_LIST: u8 = 0x30;
const T_SHELLS: u8 = 0x31;
const T_ATTACH: u8 = 0x32;
const T_SPAWN: u8 = 0x33;
const T_ATTACHED: u8 = 0x34;
const T_OUTPUT: u8 = 0x35;
const T_INPUT: u8 = 0x36;
const T_RESIZE: u8 = 0x37;
const T_DETACH: u8 = 0x38;
const T_EXIT: u8 = 0x39;
const T_REFUSED: u8 = 0x3A;

/// `text` as a label: hidden characters dropped, cut to [`MAX_LABEL`] bytes on a character
/// boundary.
pub fn label(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|&c| !crate::cleantext::is_hidden(c)) {
        if out.len() + c.len_utf8() > MAX_LABEL {
            break;
        }
        out.push(c);
    }
    out
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[b]| b)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take::<2>().map(u16::from_be_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take::<8>().map(u64::from_be_bytes)
    }
    fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    /// A label exactly as [`label`] makes it, else `None`.
    fn label(&mut self) -> Option<String> {
        let len = self.u8()? as usize;
        if len > MAX_LABEL || self.0.len() < len {
            return None;
        }
        let (bytes, rest) = self.0.split_at(len);
        self.0 = rest;
        let text = std::str::from_utf8(bytes).ok()?;
        (!text.chars().any(crate::cleantext::is_hidden)).then(|| text.to_owned())
    }
    fn end(self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

fn put_label(out: &mut Vec<u8>, text: &str) {
    let text = label(text);
    out.push(text.len() as u8);
    out.extend_from_slice(text.as_bytes());
}

impl ShellMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            ShellMsg::List => out.push(T_LIST),
            ShellMsg::Shells(list) => {
                out.push(T_SHELLS);
                let list = &list[..list.len().min(MAX_LISTED)];
                out.extend_from_slice(&(list.len() as u16).to_be_bytes());
                for shell in list {
                    out.extend_from_slice(&shell.id.to_be_bytes());
                    out.extend_from_slice(&shell.cols.to_be_bytes());
                    out.extend_from_slice(&shell.rows.to_be_bytes());
                    out.extend_from_slice(&shell.created.to_be_bytes());
                    out.extend_from_slice(&shell.last_active.to_be_bytes());
                    out.push(u8::from(shell.attached));
                    put_label(&mut out, &shell.name);
                    put_label(&mut out, &shell.host);
                }
            }
            ShellMsg::Attach { id, cols, rows } => {
                out.push(T_ATTACH);
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
            }
            ShellMsg::Spawn { cols, rows } => {
                out.push(T_SPAWN);
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
            }
            ShellMsg::Attached { id } => {
                out.push(T_ATTACHED);
                out.extend_from_slice(&id.to_be_bytes());
            }
            ShellMsg::Output(data) => {
                out.push(T_OUTPUT);
                out.extend_from_slice(data);
            }
            ShellMsg::Input(data) => {
                out.push(T_INPUT);
                out.extend_from_slice(data);
            }
            ShellMsg::Resize { cols, rows } => {
                out.push(T_RESIZE);
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
            }
            ShellMsg::Detach => out.push(T_DETACH),
            ShellMsg::Exit => out.push(T_EXIT),
            ShellMsg::Refused(r) => {
                out.push(T_REFUSED);
                out.push(*r as u8);
            }
        }
        out
    }

    /// Reads a message; `None` for anything malformed (unknown tag, wrong length, trailing
    /// bytes, a size of 0, a label that [`label`] would not make).
    pub fn decode(data: &[u8]) -> Option<Self> {
        let (&tag, rest) = data.split_first()?;
        let mut r = Reader(rest);
        let size = |r: &mut Reader| -> Option<(u16, u16)> {
            let (c, w) = (r.u16()?, r.u16()?);
            (c > 0 && w > 0).then_some((c, w))
        };
        let msg = match tag {
            T_LIST => ShellMsg::List,
            T_SHELLS => {
                let n = r.u16()? as usize;
                if n > MAX_LISTED {
                    return None;
                }
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(Listed {
                        id: r.u64()?,
                        cols: r.u16()?,
                        rows: r.u16()?,
                        created: r.u64()?,
                        last_active: r.u64()?,
                        attached: r.flag()?,
                        name: r.label()?,
                        host: r.label()?,
                    });
                }
                ShellMsg::Shells(list)
            }
            T_ATTACH => {
                let id = r.u64()?;
                let (cols, rows) = size(&mut r)?;
                ShellMsg::Attach { id, cols, rows }
            }
            T_SPAWN => {
                let (cols, rows) = size(&mut r)?;
                ShellMsg::Spawn { cols, rows }
            }
            T_ATTACHED => ShellMsg::Attached { id: r.u64()? },
            T_OUTPUT => return Some(ShellMsg::Output(rest.to_vec())),
            T_INPUT => return Some(ShellMsg::Input(rest.to_vec())),
            T_RESIZE => {
                let (cols, rows) = size(&mut r)?;
                ShellMsg::Resize { cols, rows }
            }
            T_DETACH => ShellMsg::Detach,
            T_EXIT => ShellMsg::Exit,
            T_REFUSED => ShellMsg::Refused(match r.u8()? {
                1 => Refusal::Rights,
                2 => Refusal::Unknown,
                3 => Refusal::Unavailable,
                4 => Refusal::Malformed,
                _ => return None,
            }),
            _ => return None,
        };
        r.end()?;
        Some(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(id: u64, name: &str, host: &str) -> Listed {
        Listed {
            id,
            cols: 80,
            rows: 24,
            created: 5,
            last_active: 7,
            attached: id % 2 == 1,
            name: name.into(),
            host: host.into(),
        }
    }

    #[test]
    fn messages_round_trip_and_junk_is_refused() {
        let msgs = [
            ShellMsg::List,
            ShellMsg::Shells(vec![shell(1, "build", "web01"), shell(2, "", "")]),
            ShellMsg::Attach {
                id: 7,
                cols: 80,
                rows: 24,
            },
            ShellMsg::Spawn { cols: 1, rows: 1 },
            ShellMsg::Attached { id: 9 },
            ShellMsg::Output(b"out".to_vec()),
            ShellMsg::Input(b"in".to_vec()),
            ShellMsg::Resize { cols: 3, rows: 4 },
            ShellMsg::Detach,
            ShellMsg::Exit,
            ShellMsg::Refused(Refusal::Rights),
        ];
        for m in msgs {
            let e = m.encode();
            assert_eq!(ShellMsg::decode(&e), Some(m));
        }
        assert_eq!(ShellMsg::decode(&[]), None);
        assert_eq!(ShellMsg::decode(&[T_LIST, 0]), None);
        assert_eq!(ShellMsg::decode(&[T_SPAWN, 0, 0, 0, 1]), None);
        assert_eq!(ShellMsg::decode(&[T_REFUSED, 9]), None);
        assert_eq!(ShellMsg::decode(&[0x01]), None);
        assert_eq!(ShellMsg::decode(&[0x05]), None);
        // More entries than allowed, or fewer than announced.
        assert_eq!(ShellMsg::decode(&[T_SHELLS, 0x01, 0x01]), None);
        assert_eq!(ShellMsg::decode(&[T_SHELLS, 0, 1]), None);
    }

    #[test]
    fn labels_are_clean_and_bounded_both_ways() {
        // Sent: control and invisible characters dropped, cut on a character boundary.
        let sent = ShellMsg::Shells(vec![shell(1, "a\x1b[31m\u{202e}b", &"ü".repeat(40))]);
        let Some(ShellMsg::Shells(list)) = ShellMsg::decode(&sent.encode()) else {
            panic!("decoded");
        };
        assert_eq!(list[0].name, "a[31mb");
        assert_eq!(list[0].host, "ü".repeat(MAX_LABEL / 2));
        // Received: a label with an escape, too long, or not UTF-8 is refused as a whole.
        let raw = |name: &[u8]| {
            let mut out = ShellMsg::Shells(vec![shell(1, "", "")]).encode();
            out.truncate(out.len() - 2);
            out.push(name.len() as u8);
            out.extend_from_slice(name);
            out.push(0);
            out
        };
        assert!(ShellMsg::decode(&raw(b"ok")).is_some());
        assert_eq!(ShellMsg::decode(&raw(b"a\x1bb")), None);
        assert_eq!(ShellMsg::decode(&raw(&[b'x'; MAX_LABEL + 1])), None);
        assert_eq!(ShellMsg::decode(&raw(&[0xff, 0xfe])), None);
        // The longest list fits one frame.
        let full = ShellMsg::Shells(
            (0..MAX_LISTED as u64 + 5)
                .map(|id| shell(id, &"n".repeat(99), &"h".repeat(99)))
                .collect(),
        )
        .encode();
        assert!(full.len() < 40 * 1024, "{}", full.len());
        assert!(
            matches!(ShellMsg::decode(&full), Some(ShellMsg::Shells(l)) if l.len() == MAX_LISTED)
        );
    }
}
