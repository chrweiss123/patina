// SPDX-License-Identifier: GPL-3.0-or-later
//! The SSH tunnels: `tunnels.toml` (read, write, read again: what Patina writes it reads back
//! unchanged) and the ssh command of every tunnel read (built only from checked values: the host
//! comes last, after `--`, and nothing the file holds becomes an option of ssh).

use crate::policy::Policy;
use crate::tunnels::{self, argv};

/// `tunnels.toml`: parse, build the commands, write, parse again.
pub fn tunnels_toml(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let parsed = tunnels::file::parse(text);
    let _ = (parsed.notices(), parsed.log_line(), parsed.lossy());
    assert!(parsed.set.list.len() <= tunnels::MAX_TUNNELS);
    let open = Policy::unrestricted();
    let closed = Policy::strictest();
    for tunnel in &parsed.set.list {
        let _ = tunnel.summary();
        if let Some(problem) = &tunnel.problem {
            assert!(!problem.message().is_empty());
        }
        // The strictest policy lets nothing start.
        assert!(argv::command(tunnel, &closed).is_err());
        let Ok((program, args)) = argv::command(tunnel, &open) else {
            continue;
        };
        assert_eq!(program, argv::PROGRAM);
        assert_eq!(args.first().map(String::as_str), Some("-N"));
        let end = args
            .iter()
            .position(|arg| arg == "--")
            .expect("-- before the host");
        assert_eq!(end + 2, args.len(), "the host is the last argument");
        let host = &args[end + 1];
        assert!(!host.is_empty() && !host.starts_with('-'), "{host}");
        assert!(args
            .iter()
            .all(|arg| !arg.is_empty() && !arg.chars().any(char::is_control)));
    }
    // What Patina writes reads back the same (as far as it fits into the file).
    let (written, omitted) = tunnels::file::serialize_capped(&parsed.set);
    assert!(written.len() as u64 <= tunnels::MAX_FILE_BYTES);
    let again = tunnels::file::parse(&written);
    assert!(!again.lossy(), "{:?}", again.notices());
    assert_eq!(again.set.list.len() + omitted, parsed.set.list.len());
    assert_eq!(tunnels::file::serialize_capped(&again.set), (written, 0));
}
