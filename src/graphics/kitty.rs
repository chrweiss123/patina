// SPDX-License-Identifier: GPL-3.0-or-later
//! The kitty graphics protocol, the subset Patina supports (see README, "Images"):
//! `ESC _ G <control> [; <base64 payload>] ESC \`.
//!
//! Only direct transmission (`t=d`) is accepted: a program can never make Patina open a
//! file, a temporary file or shared memory. Replies are built from numbers and fixed texts
//! only, never from anything the program sent.

use super::decode::{Base64, Error};
use super::Limits;

/// Longest control part (the keys before `;`) that is looked at.
pub const MAX_CONTROL: usize = 1024;
/// Most keys in one control part.
pub const MAX_KEYS: usize = 32;

/// What a command asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// `a=t`: store the image.
    Transmit,
    /// `a=T`: store and show it.
    TransmitDisplay,
    /// `a=p`: show a stored image.
    Put,
    /// `a=q`: check that the image would work; nothing is stored.
    Query,
    /// `a=d`: delete placements (and images).
    Delete,
    /// Animation and the like: refused.
    Unsupported,
}

/// The keys of one command (absent keys have kitty's defaults).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub action: Action,
    /// `f`: 24 (RGB), 32 (RGBA, default) or 100 (PNG).
    pub format: u32,
    /// `t`: the transmission medium; only `d` (direct) is accepted.
    pub medium: u8,
    /// `o=z`: zlib compressed.
    pub zlib: bool,
    /// `s`, `v`: size in pixels (needed for raw pixels).
    pub width: u32,
    pub height: u32,
    /// `i`: the image id chosen by the program (0: none).
    pub id: u32,
    /// `I`: the image number (0: none); Patina picks the id.
    pub number: u32,
    /// `p`: the placement id (0: none).
    pub placement: u32,
    /// `c`, `r`: size on screen in cells (0: from the pixel size).
    pub columns: u32,
    pub rows: u32,
    /// `C=1`: the cursor does not move.
    pub keep_cursor: bool,
    /// `q`: 1 = no OK replies, 2 = no replies at all.
    pub quiet: u32,
    /// `m=1`: more chunks follow.
    pub more: bool,
    /// `d`: what a delete removes (default `a`).
    pub delete: u8,
    /// Keys Patina refuses to act on (`U=1`, relative placements).
    pub refused: Option<Refusal>,
    /// Keys other than `m` and `q` were given (a new command, not the next chunk).
    pub has_keys: bool,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            action: Action::Transmit,
            format: 32,
            medium: b'd',
            zlib: false,
            width: 0,
            height: 0,
            id: 0,
            number: 0,
            placement: 0,
            columns: 0,
            rows: 0,
            keep_cursor: false,
            quiet: 0,
            more: false,
            delete: b'a',
            refused: None,
            has_keys: false,
        }
    }
}

/// Why a command is not carried out; each has a fixed reply text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    BadControl,
    Medium,
    Action,
    Placeholder,
    Relative,
    Format,
    Data,
    TooBig,
    NoSpace,
    NotFound,
}

impl Refusal {
    /// The reply text after `;` (fixed strings only).
    pub fn text(self) -> &'static str {
        match self {
            Self::BadControl => "EINVAL:bad control data",
            Self::Medium => "EINVAL:unsupported transmission medium",
            Self::Action => "EINVAL:unsupported action",
            Self::Placeholder => "EINVAL:unicode placeholders not supported",
            Self::Relative => "EINVAL:relative placements not supported",
            Self::Format => "EINVAL:unsupported format",
            Self::Data => "EINVAL:bad image data",
            Self::TooBig => "EFBIG:image too large",
            Self::NoSpace => "ENOSPC:image memory full",
            Self::NotFound => "ENOENT:image not found",
        }
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        match error {
            Error::Invalid => Self::Data,
            Error::TooBig => Self::TooBig,
        }
    }
}

/// Parses a control part (`a=T,f=100,i=3`). Unknown keys are ignored; a malformed value,
/// too many keys or too long a part refuse the command (with what was read before it, so
/// the reply can still name the image).
pub fn parse_control(raw: &[u8], truncated: bool) -> Control {
    let mut control = Control::default();
    if truncated || raw.len() > MAX_CONTROL {
        control.refused = Some(Refusal::BadControl);
    }
    let raw = &raw[..raw.len().min(MAX_CONTROL)];
    for (n, pair) in raw.split(|&b| b == b',').enumerate() {
        if pair.is_empty() {
            continue;
        }
        if n >= MAX_KEYS {
            control.refused.get_or_insert(Refusal::BadControl);
            break;
        }
        let ok = match pair {
            [key, b'=', value @ ..] if !value.is_empty() => apply(&mut control, *key, value),
            _ => false,
        };
        if !ok {
            control.refused.get_or_insert(Refusal::BadControl);
        }
    }
    control
}

/// Sets one key; `false` if its value is malformed.
fn apply(control: &mut Control, key: u8, value: &[u8]) -> bool {
    if !matches!(key, b'm' | b'q') {
        control.has_keys = true;
    }
    let char_value = || match value {
        [c] => Some(*c),
        _ => None,
    };
    match key {
        b'a' => {
            control.action = match char_value() {
                Some(b't') => Action::Transmit,
                Some(b'T') => Action::TransmitDisplay,
                Some(b'p') => Action::Put,
                Some(b'q') => Action::Query,
                Some(b'd') => Action::Delete,
                Some(b'f' | b'a' | b'c') => Action::Unsupported,
                _ => return false,
            }
        }
        b't' => match char_value() {
            Some(c @ (b'd' | b'f' | b't' | b's')) => control.medium = c,
            _ => return false,
        },
        b'o' => match char_value() {
            Some(b'z') => control.zlib = true,
            _ => return false,
        },
        b'd' => match char_value() {
            Some(c) if c.is_ascii_alphabetic() => control.delete = c,
            _ => return false,
        },
        b'z' => {
            // Signed; below-text placement is drawn above the text like z=0.
            let digits = value.strip_prefix(b"-").unwrap_or(value);
            if number(digits).is_none() {
                return false;
            }
        }
        _ => {
            let Some(n) = number(value) else {
                return false;
            };
            match key {
                b'f' => control.format = n,
                b's' => control.width = n,
                b'v' => control.height = n,
                b'i' => control.id = n,
                b'I' => control.number = n,
                b'p' => control.placement = n,
                b'c' => control.columns = n,
                b'r' => control.rows = n,
                b'C' => control.keep_cursor = n == 1,
                b'q' => control.quiet = n,
                b'm' => control.more = n == 1,
                b'U' if n != 0 => {
                    control.refused.get_or_insert(Refusal::Placeholder);
                }
                b'P' | b'Q' | b'H' | b'V' => {
                    control.refused.get_or_insert(Refusal::Relative);
                }
                // x, y, w, h, X, Y, S, O, ...: accepted and ignored (the whole image is shown).
                _ => {}
            }
        }
    }
    true
}

/// A decimal u32 (no sign, no overflow).
fn number(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() || digits.len() > 10 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// A finished command, ready to be carried out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub control: Control,
    /// The decoded payload (still compressed or PNG), or why there is none.
    pub payload: Result<Vec<u8>, Refusal>,
}

/// Where the receiver is inside the current APC body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Collecting the control part (before `;`).
    Control,
    /// In the payload of a transmission.
    Payload,
    /// In a payload that is not used.
    Skip,
}

/// What an APC body is, once its control part is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Body {
    /// It starts or continues the transmission in `Receiver::transfer`.
    Transfer,
    /// Anything else (put, delete, a refused command, a stray chunk).
    Other,
}

/// A transmission in progress (possibly over several chunks).
#[derive(Debug)]
struct Transfer {
    control: Control,
    base64: Base64,
    data: Vec<u8>,
}

/// Collects the APC bodies of kitty commands, chunk by chunk.
#[derive(Debug)]
pub struct Receiver {
    limits: Limits,
    phase: Phase,
    control: Vec<u8>,
    truncated: bool,
    /// What the current body is.
    body: Body,
    /// The command of the current body, once its control part is read.
    current: Option<Control>,
    transfer: Option<Transfer>,
}

impl Receiver {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            phase: Phase::Control,
            control: Vec::new(),
            truncated: false,
            body: Body::Other,
            current: None,
            transfer: None,
        }
    }

    #[cfg(any(test, fuzzing))]
    /// Bytes of decoded payload held for a transmission in progress.
    pub fn pending_bytes(&self) -> usize {
        self.transfer.as_ref().map_or(0, |t| t.data.capacity())
    }

    /// A new body starts (after `ESC _ G`).
    pub fn start(&mut self) {
        self.phase = Phase::Control;
        self.control.clear();
        self.truncated = false;
        self.body = Body::Other;
        self.current = None;
    }

    /// The next piece of the body.
    pub fn data(&mut self, mut bytes: &[u8]) {
        if self.phase == Phase::Control {
            let (head, rest) = match memchr::memchr(b';', bytes) {
                Some(at) => (&bytes[..at], Some(&bytes[at + 1..])),
                None => (bytes, None),
            };
            let room = (MAX_CONTROL + 1).saturating_sub(self.control.len());
            if head.len() > room {
                self.truncated = true;
            }
            self.control
                .extend_from_slice(&head[..head.len().min(room)]);
            let Some(rest) = rest else {
                return;
            };
            self.begin_payload();
            bytes = rest;
        }
        if self.phase == Phase::Payload {
            if let Some(transfer) = &mut self.transfer {
                let max = self.limits.max_pending;
                transfer.base64.push(bytes, &mut transfer.data, max);
                if transfer.base64.failure().is_some() {
                    // Free what was collected; the failure is reported at the end.
                    transfer.data = Vec::new();
                }
            }
        }
    }

    /// The control part is complete: decides what the body is.
    fn begin_payload(&mut self) {
        let control = parse_control(&self.control, self.truncated);
        let transmits = matches!(
            control.action,
            Action::Transmit | Action::TransmitDisplay | Action::Query
        );
        if !control.has_keys && control.refused.is_none() && self.transfer.is_some() {
            // The next chunk of the transmission in progress.
            self.body = Body::Transfer;
            self.phase = Phase::Payload;
            if let Some(transfer) = &mut self.transfer {
                transfer.control.more = control.more;
                transfer.control.quiet = transfer.control.quiet.max(control.quiet);
            }
        } else if transmits
            && control.has_keys
            && control.refused.is_none()
            && control.medium == b'd'
        {
            // A new transmission replaces one that never finished.
            self.transfer = Some(Transfer {
                control: control.clone(),
                base64: Base64::default(),
                data: Vec::new(),
            });
            self.body = Body::Transfer;
            self.phase = Phase::Payload;
        } else {
            if transmits {
                self.transfer = None;
            }
            self.phase = Phase::Skip;
        }
        self.current = Some(control);
    }

    /// The body ended with `ESC \`: the finished command, if one is complete now.
    pub fn end(&mut self) -> Option<Command> {
        if self.phase == Phase::Control {
            self.begin_payload();
        }
        let control = self.current.take()?;
        if self.body == Body::Transfer {
            if self.transfer.as_ref()?.control.more {
                return None;
            }
            let mut transfer = self.transfer.take()?;
            let max = self.limits.max_pending;
            let payload = transfer
                .base64
                .finish(&mut transfer.data, max)
                .map(|()| transfer.data)
                .map_err(Refusal::from);
            return Some(Command {
                control: transfer.control,
                payload,
            });
        }
        let refusal = control.refused.or(match control.action {
            Action::Unsupported => Some(Refusal::Action),
            Action::Transmit | Action::TransmitDisplay | Action::Query => Some(Refusal::Medium),
            Action::Put | Action::Delete => None,
        });
        if !control.has_keys && control.refused.is_none() {
            // A lone chunk without a transmission in progress, or an empty body.
            return None;
        }
        Some(Command {
            payload: refusal.map_or(Ok(Vec::new()), Err),
            control,
        })
    }

    /// The body was cut short (CAN, SUB or an ESC that is no string terminator): the
    /// command and a transmission it belonged to are dropped.
    pub fn abort(&mut self) {
        if self.phase == Phase::Payload {
            self.transfer = None;
        }
        self.current = None;
        self.phase = Phase::Control;
    }

    /// Drops everything (images were switched off).
    pub fn reset(&mut self) {
        self.abort();
        self.transfer = None;
    }
}

/// The reply to a command, if one is due: `ESC _ G i=<id>[,I=<n>][,p=<n>];<text> ESC \`.
/// No reply without `i` or `I` (kitty's rule), none for OK with `q=1`, none at all with `q=2`.
pub fn reply(control: &Control, id: u32, result: Result<(), Refusal>) -> Option<String> {
    if control.quiet >= 2 || (control.quiet == 1 && result.is_ok()) {
        return None;
    }
    if id == 0 && control.number == 0 {
        return None;
    }
    let mut out = format!("\x1b_Gi={id}");
    if control.number != 0 {
        out.push_str(&format!(",I={}", control.number));
    }
    if control.placement != 0 {
        out.push_str(&format!(",p={}", control.placement));
    }
    out.push(';');
    out.push_str(result.map_or_else(Refusal::text, |()| "OK"));
    out.push_str("\x1b\\");
    Some(out)
}

/// Checks that a reply has the fixed form (`reply`'s grammar): ASCII, numbers, known texts.
#[cfg(any(test, fuzzing))]
pub fn check_reply(reply: &str) {
    const TEXTS: [Refusal; 10] = [
        Refusal::BadControl,
        Refusal::Medium,
        Refusal::Action,
        Refusal::Placeholder,
        Refusal::Relative,
        Refusal::Format,
        Refusal::Data,
        Refusal::TooBig,
        Refusal::NoSpace,
        Refusal::NotFound,
    ];
    let body = reply
        .strip_prefix("\x1b_G")
        .and_then(|rest| rest.strip_suffix("\x1b\\"))
        .unwrap_or_else(|| panic!("not a reply: {reply:?}"));
    let (keys, text) = body.split_once(';').expect("keys and text");
    assert!(
        text == "OK" || TEXTS.iter().any(|refusal| refusal.text() == text),
        "unknown text in {reply:?}"
    );
    let mut names = Vec::new();
    for pair in keys.split(',') {
        let (key, value) = pair.split_once('=').expect("key=value");
        assert!(matches!(key, "i" | "I" | "p"), "key {key:?} in {reply:?}");
        assert!(!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()));
        names.push(key);
    }
    assert_eq!(names.first(), Some(&"i"), "{reply:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(receiver: &mut Receiver, body: &[u8]) -> Option<Command> {
        receiver.start();
        receiver.data(body);
        receiver.end()
    }

    #[test]
    fn control_keys_are_parsed_with_defaults_and_unknown_keys_ignored() {
        let c = parse_control(b"a=T,f=100,i=3,p=7,c=10,r=5,C=1,q=1,x=4,w=9,S=3", false);
        assert_eq!(c.action, Action::TransmitDisplay);
        assert_eq!(
            (c.format, c.id, c.placement, c.columns, c.rows),
            (100, 3, 7, 10, 5)
        );
        assert!(c.keep_cursor && c.refused.is_none() && c.has_keys);
        assert_eq!(c.quiet, 1);
        let d = parse_control(b"", false);
        assert_eq!(
            (d.action, d.format, d.medium, d.delete),
            (Action::Transmit, 32, b'd', b'a')
        );
        assert!(!d.has_keys);
        assert!(!parse_control(b"m=1,q=2", false).has_keys);
        assert!(parse_control(b"z=-5", false).refused.is_none());
    }

    #[test]
    fn malformed_or_oversized_control_parts_are_refused() {
        for bad in [
            &b"a=x"[..],
            b"i=-1",
            b"i=",
            b"i",
            b"s=99999999999",
            b"t=ab",
            b"o=g",
            b"i=1x",
            b"z=--1",
        ] {
            let c = parse_control(bad, false);
            assert_eq!(c.refused, Some(Refusal::BadControl), "{bad:?}");
        }
        // The id read before the bad key still names the reply.
        assert_eq!(parse_control(b"i=4,a=x", false).id, 4);
        let many: Vec<u8> = (0..40).flat_map(|_| b"x=1,".to_vec()).collect();
        assert_eq!(
            parse_control(&many, false).refused,
            Some(Refusal::BadControl)
        );
        assert_eq!(
            parse_control(b"i=1", true).refused,
            Some(Refusal::BadControl)
        );
        assert_eq!(
            parse_control(b"U=1", false).refused,
            Some(Refusal::Placeholder)
        );
        assert_eq!(
            parse_control(b"P=1,Q=2", false).refused,
            Some(Refusal::Relative)
        );
    }

    #[test]
    fn a_single_command_carries_its_decoded_payload() {
        let mut r = Receiver::new(Limits::DEFAULT);
        let command = run(&mut r, b"a=T,f=24,s=1,v=1,i=2;AQID").unwrap();
        assert_eq!(command.payload, Ok(vec![1, 2, 3]));
        assert_eq!(command.control.id, 2);
        // A put or delete has no payload.
        assert_eq!(run(&mut r, b"a=p,i=2").unwrap().payload, Ok(Vec::new()));
        assert_eq!(run(&mut r, b"a=d,d=I,i=2").unwrap().control.delete, b'I');
    }

    #[test]
    fn chunks_are_joined_and_only_the_last_one_finishes_the_command() {
        let mut r = Receiver::new(Limits::DEFAULT);
        assert_eq!(run(&mut r, b"a=T,f=32,s=1,v=2,i=9,m=1;AQID"), None);
        assert!(r.pending_bytes() > 0);
        // A put in between does not disturb the transmission.
        assert!(run(&mut r, b"a=p,i=1").is_some());
        assert_eq!(run(&mut r, b"m=1;BAUG"), None);
        // Split anywhere inside a body.
        r.start();
        r.data(b"m=");
        r.data(b"0;Bw");
        r.data(b"g=");
        let command = r.end().unwrap();
        assert_eq!(command.payload, Ok(vec![1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(command.control.id, 9);
        assert!(!command.control.more);
        assert_eq!(r.pending_bytes(), 0);
        // A chunk without a transmission in progress does nothing.
        assert_eq!(run(&mut r, b"m=0;AAAA"), None);
    }

    #[test]
    fn a_new_transmission_replaces_an_unfinished_one() {
        let mut r = Receiver::new(Limits::DEFAULT);
        assert_eq!(run(&mut r, b"a=t,i=1,m=1;AAAA"), None);
        let command = run(&mut r, b"a=t,i=2,f=24,s=1,v=1;AQID").unwrap();
        assert_eq!(
            (command.control.id, command.payload),
            (2, Ok(vec![1, 2, 3]))
        );
        assert_eq!(run(&mut r, b"m=0;AAAA"), None);
    }

    #[test]
    fn other_media_are_refused_without_reading_anything() {
        let mut r = Receiver::new(Limits::DEFAULT);
        for medium in [&b"f"[..], b"t", b"s"] {
            let mut body = b"a=q,i=31,t=".to_vec();
            body.extend_from_slice(medium);
            body.extend_from_slice(b";L2V0Yy9wYXNzd2Q=");
            let command = run(&mut r, &body).unwrap();
            assert_eq!(command.payload, Err(Refusal::Medium));
            assert_eq!(r.pending_bytes(), 0);
        }
        assert_eq!(
            run(&mut r, b"a=f,i=1").unwrap().payload,
            Err(Refusal::Action)
        );
    }

    #[test]
    fn the_payload_limit_is_enforced() {
        let limits = Limits {
            max_pending: 6,
            ..Limits::DEFAULT
        };
        let mut r = Receiver::new(limits);
        assert_eq!(run(&mut r, b"i=1,m=1;AAAA"), None);
        assert_eq!(run(&mut r, b"m=1;AAAA"), None);
        assert_eq!(run(&mut r, b"m=1;AAAA"), None);
        // Over the limit: the data is dropped at once and the end reports it.
        assert_eq!(r.pending_bytes(), 0);
        assert_eq!(
            run(&mut r, b"m=0;AAAA").unwrap().payload,
            Err(Refusal::TooBig)
        );
        assert_eq!(run(&mut r, b"i=1;$$").unwrap().payload, Err(Refusal::Data));
    }

    #[test]
    fn an_aborted_body_drops_its_transmission() {
        let mut r = Receiver::new(Limits::DEFAULT);
        assert_eq!(run(&mut r, b"a=t,i=1,m=1;AAAA"), None);
        r.start();
        r.data(b"m=1;AA");
        r.abort();
        assert_eq!(run(&mut r, b"m=0;AAAA"), None);
        assert_eq!(r.pending_bytes(), 0);
    }

    #[test]
    fn replies_follow_kittys_rules_and_contain_only_numbers_and_fixed_text() {
        let c = parse_control(b"i=5,p=2", false);
        assert_eq!(reply(&c, 5, Ok(())).unwrap(), "\x1b_Gi=5,p=2;OK\x1b\\");
        assert_eq!(
            reply(&c, 5, Err(Refusal::NotFound)).unwrap(),
            "\x1b_Gi=5,p=2;ENOENT:image not found\x1b\\"
        );
        let numbered = parse_control(b"I=7", false);
        assert_eq!(
            reply(&numbered, 12, Ok(())).unwrap(),
            "\x1b_Gi=12,I=7;OK\x1b\\"
        );
        // No id, no reply.
        assert_eq!(
            reply(&parse_control(b"a=T", false), 0, Err(Refusal::Data)),
            None
        );
        let quiet = parse_control(b"i=1,q=1", false);
        assert_eq!(reply(&quiet, 1, Ok(())), None);
        assert!(reply(&quiet, 1, Err(Refusal::Data)).is_some());
        assert_eq!(
            reply(&parse_control(b"i=1,q=2", false), 1, Err(Refusal::Data)),
            None
        );
        check_reply(&reply(&c, 5, Err(Refusal::TooBig)).unwrap());
        check_reply(&reply(&numbered, 12, Ok(())).unwrap());
    }
}
