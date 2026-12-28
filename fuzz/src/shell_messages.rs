// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of the kept shells of a paired device (`remote/paths/shell_proto.rs`): the
//! decoder never panics, a decoded message encodes to the same bytes and reads back the same,
//! and a listed name or host is short and safe to show.

use crate::remote::paths::shell_proto::{ShellMsg, MAX_LABEL};

pub fn shell_messages(data: &[u8]) {
    let Some(msg) = ShellMsg::decode(data) else {
        return;
    };
    let again = msg.encode();
    assert_eq!(again, data, "the decoder is canonical");
    assert_eq!(ShellMsg::decode(&again), Some(msg.clone()));
    if let ShellMsg::Shells(list) = &msg {
        for text in list.iter().flat_map(|s| [&s.name, &s.host]) {
            assert!(text.len() <= MAX_LABEL);
            assert!(!text.chars().any(crate::cleantext::is_hidden));
        }
    }
}
