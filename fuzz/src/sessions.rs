// SPDX-License-Identifier: GPL-3.0-or-later
//! The protocol between the window and the session service (`persist_proto.rs`) and the
//! output ring of kept shells (`persist_ring.rs`).

use crate::persist_proto::{
    decode_from_daemon, decode_to_daemon, encode_from_daemon, encode_to_daemon, layout_chunks,
    output_payload, FromDaemon, LayoutAssembler, ToDaemon, MAX_ARGS, MAX_ENV, MAX_FRAME, MAX_KEY,
    MAX_LAYOUT, MAX_PATH, MAX_STR,
};
use crate::persist_ring::Ring;

/// Frames: a `u16` little-endian length, then that many bytes (clamped).
fn frames(mut data: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        if data.len() < 2 {
            return None;
        }
        let len = usize::from(u16::from_le_bytes([data[0], data[1]])).min(MAX_FRAME + 16);
        let rest = &data[2..];
        let len = len.min(rest.len());
        let (frame, tail) = rest.split_at(len);
        data = tail;
        Some(frame)
    })
}

fn check_text(text: &str, max: usize) {
    assert!(text.len() <= max);
    assert!(!text.contains('\0'));
}

fn to_daemon(frame: &[u8]) {
    let Ok(msg) = decode_to_daemon(frame) else {
        return;
    };
    if let ToDaemon::Spawn(req) = &msg {
        assert!(req.args.len() <= MAX_ARGS);
        assert!(req.env.len() <= MAX_ENV);
        if let Some(program) = &req.program {
            check_text(program, MAX_PATH);
        }
        if let Some(cwd) = &req.cwd {
            check_text(cwd, MAX_PATH);
            assert!(cwd.starts_with('/'));
        }
        for arg in &req.args {
            check_text(arg, MAX_STR);
        }
        for (key, value) in &req.env {
            check_text(key, MAX_KEY);
            check_text(value, MAX_STR);
            assert!(!key.contains('='));
        }
        assert!(req.size.cols >= 1 && req.size.rows >= 1);
    }
    let again = encode_to_daemon(&msg).expect("a decoded message encodes");
    assert!(again.len() <= MAX_FRAME);
    assert_eq!(decode_to_daemon(&again).as_ref(), Ok(&msg));
}

fn from_daemon(frame: &[u8]) {
    let Ok(msg) = decode_from_daemon(frame) else {
        assert!(output_payload(frame).is_none());
        return;
    };
    if let FromDaemon::Output(data) = &msg {
        assert_eq!(output_payload(frame), Some(&data[..]));
    }
    let again = encode_from_daemon(&msg).expect("a decoded message encodes");
    assert!(again.len() <= MAX_FRAME);
    assert_eq!(decode_from_daemon(&again).as_ref(), Ok(&msg));
}

/// Layout pieces and ring operations: each frame's first byte picks one.
fn layout_and_ring(data: &[u8]) {
    let mut assembler = LayoutAssembler::default();
    let mut ring = Ring::new(4096);
    let mut pushed: Vec<u8> = Vec::new();
    let mut dropped = false;
    for frame in frames(data) {
        let Some((&op, rest)) = frame.split_first() else {
            continue;
        };
        match op % 4 {
            0 | 1 => {
                if let Ok(Some(layout)) = assembler.push(op % 4 == 1, rest) {
                    assert!(layout.len() <= MAX_LAYOUT);
                }
                assert!(assembler.len() <= MAX_LAYOUT);
            }
            2 => {
                let pieces: Vec<_> = layout_chunks(rest).collect();
                let mut whole = LayoutAssembler::default();
                let mut back = None;
                for (more, chunk) in pieces {
                    back = whole.push(more, chunk).expect("small layouts fit");
                }
                assert_eq!(back.as_deref(), Some(rest));
            }
            _ => {
                ring.push(rest);
                pushed.extend_from_slice(rest);
                let kept = ring.to_vec();
                assert!(kept.len() <= 4096);
                assert!(pushed.ends_with(&kept));
                dropped |= kept.len() < pushed.len();
                if dropped {
                    if let Some(first) = kept.first() {
                        assert!(!(0x80..=0xBF).contains(first));
                    }
                }
                // The modes a replay sets again: only after a drop, a few whole sequences.
                let modes = ring.restore_modes();
                assert!(modes.is_empty() || dropped);
                assert!(modes.len() <= 12 * 8);
                for sequence in modes.split(|&byte| byte == 0x1b).skip(1) {
                    assert!(sequence.starts_with(b"[?"));
                    assert!(matches!(sequence.last(), Some(b'h' | b'l')));
                }
                // Keep the reference bounded: only its tail matters.
                if pushed.len() > 1 << 16 {
                    pushed.drain(..pushed.len() - 8192);
                }
            }
        }
    }
}

pub fn session_protocol(data: &[u8]) {
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    match select % 3 {
        0 => frames(rest).for_each(to_daemon),
        1 => frames(rest).for_each(from_daemon),
        _ => layout_and_ring(rest),
    }
}
