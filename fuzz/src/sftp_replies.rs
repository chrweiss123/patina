// SPDX-License-Identifier: GPL-3.0-or-later
//! What an SFTP server sends to the file browser (`sftp.rs`), which may be any host: the
//! packet reader never takes a packet over the limit, a reply that parses keeps the handle,
//! name and count limits and writes back to the same reply, and the client on the same bytes
//! as the server's answers keeps its promises: a listing within the entry limit with only
//! plain one-component names (folders first, sorted), a read never more than asked for.
//!
//! Input: the server's side of the stream (length-prefixed packets).

use std::io;

use crate::sftp::{self, Client, Kind, Response};

pub fn sftp_replies(data: &[u8]) {
    let mut stream = data;
    while let Ok(packet) = sftp::read_packet(&mut stream) {
        assert!(!packet.is_empty() && packet.len() <= sftp::MAX_PACKET);
        let Ok(response) = sftp::parse(&packet) else {
            continue;
        };
        match &response {
            Response::Handle { handle, .. } => assert!(handle.len() <= sftp::MAX_HANDLE),
            Response::Name { names, .. } => {
                assert!(names.len() <= packet.len() / 12);
                assert!(names
                    .iter()
                    .all(|name| name.filename.len() <= sftp::MAX_NAME));
            }
            Response::Data { data, .. } => assert!(data.len() < sftp::MAX_PACKET),
            _ => {}
        }
        assert_eq!(
            sftp::parse(&sftp::encode(&response)).as_ref(),
            Ok(&response),
            "a reply reads back differently"
        );
    }

    let Ok(mut client) = Client::start(data, io::sink()) else {
        return;
    };
    let _ = client.realpath(".");
    if let Ok(listing) = client.list("/") {
        assert!(listing.entries.len() <= sftp::MAX_LISTING);
        assert!(listing
            .entries
            .iter()
            .all(|entry| sftp::valid_name(&entry.name)));
        for pair in listing.entries.windows(2) {
            let key = |entry: &sftp::Entry| (entry.kind != Kind::Dir, entry.name.clone());
            assert!(key(&pair[0]) <= key(&pair[1]), "out of order");
        }
    }
    let mut out = Vec::new();
    let mut seen = 0;
    if let Ok((bytes, _)) = client.read("/f", &mut out, 1000, &mut |done| seen = done) {
        assert_eq!(bytes as usize, out.len());
        assert!(bytes <= 1000 && seen == bytes);
    }
    assert!(out.len() <= 1000, "read past the limit");
    let _ = client.stat("/f", true);
    let _ = client.write("/g", &mut &b"abc"[..], &mut |_| {});
    let _ = client.set_permissions("/g", 0o640);
    let _ = client.posix_rename("/g", "/h");
    let _ = client.rename("/g", "/h");
    let _ = client.remove("/h", false);
}
