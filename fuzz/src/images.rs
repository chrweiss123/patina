// SPDX-License-Identifier: GPL-3.0-or-later
//! The image parsers (`graphics/`): kitty graphics commands with their payloads (base64,
//! zlib, PNG, raw pixels) and Sixel data, with small limits so the fuzzer reaches them.

use std::sync::atomic::AtomicUsize;

use crate::graphics::{self, kitty, sixel, Cut, Limits, PolicySetting, Shared};
use crate::session::{GridSize, Session, TermOptions};
use crate::stream::IMAGE_LIMITS;

/// Image memory of this target (the program's own counter is left alone).
static BYTES: AtomicUsize = AtomicUsize::new(0);

fn check_image(image: &graphics::decode::Rgba, limits: &Limits) {
    assert_eq!(
        image.pixels.len(),
        image.width as usize * image.height as usize * 4,
        "pixels do not match the size"
    );
    assert!(image.width > 0 && image.height > 0);
    assert!(image.width <= limits.max_side && image.height <= limits.max_side);
    assert!(u64::from(image.width) * u64::from(image.height) <= limits.max_pixels);
}

/// Input: APC bodies (what follows `ESC _ G`), one per line. Each body is fed in two pieces
/// cut in its middle; finished commands are decoded and carried out on a small terminal.
pub fn kitty_graphics(data: &[u8]) {
    let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
    let session = Session::idle(
        1,
        GridSize {
            columns: 20,
            lines: 8,
        },
        (8, 16),
        tx,
        TermOptions::default(),
    );
    let shared = Shared::with_limits(PolicySetting::default(), IMAGE_LIMITS, &BYTES);
    let mut receiver = kitty::Receiver::new(IMAGE_LIMITS);
    for body in data.split(|&byte| byte == b'\n') {
        receiver.start();
        let (first, second) = body.split_at(body.len() / 2);
        receiver.data(first);
        receiver.data(second);
        assert!(receiver.pending_bytes() <= 2 * IMAGE_LIMITS.max_pending + 64);
        let Some(command) = receiver.end() else {
            continue;
        };
        let prepared = graphics::prepare(Cut::Kitty(command), &IMAGE_LIMITS);
        if let Some(image) = prepared.image() {
            check_image(image, &IMAGE_LIMITS);
        }
        let mut term = session.term.lock();
        if let Some(reply) = graphics::apply(&shared, &mut term, prepared, true) {
            kitty::check_reply(&reply);
        }
        let store = shared.store();
        assert!(store.bytes() <= IMAGE_LIMITS.pane_budget);
        assert!(store.image_count() <= IMAGE_LIMITS.max_images);
    }
}

/// Input: the data of a Sixel image (what follows `ESC P q`).
pub fn sixel(data: &[u8]) {
    if let Some(image) = sixel::decode(data, &IMAGE_LIMITS) {
        check_image(&image, &IMAGE_LIMITS);
    }
}
