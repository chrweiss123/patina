// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of live sharing (`remote/share/proto.rs`) and what the viewer does with them:
//! the decoder never panics, a decoded message encodes to the same bytes and reads back the
//! same, a screen draws with fixed sequences only, and keys and pastes are told apart.

use crate::remote::share::proto::ShareMsg;
use crate::remote::share::screen::{InputSplitter, ViewerScreen};

pub fn share_messages(data: &[u8]) {
    if let Ok(Some(msg)) = ShareMsg::decode(data) {
        let again = msg.encode();
        assert_eq!(again, data, "the decoder is canonical");
        assert_eq!(ShareMsg::decode(&again), Ok(Some(msg.clone())));
        if let ShareMsg::Screen(screen) = &msg {
            let mut viewer = ViewerScreen::default();
            let drawn = viewer.apply(screen);
            // Only the viewer's own sequences: no OSC, DCS, APC or other strings.
            for pair in drawn.windows(2) {
                assert!(
                    !(pair[0] == 0x1b && matches!(pair[1], b']' | b'P' | b'_' | b'^' | b'X')),
                    "a string sequence in the drawing"
                );
            }
            let _ = viewer.redraw((80, 24));
        }
    }
    let mut splitter = InputSplitter::default();
    let half = data.len() / 2;
    let mut typed = splitter.feed(&data[..half]);
    typed.extend(splitter.feed(&data[half..]));
}
