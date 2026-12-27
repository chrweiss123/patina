// SPDX-License-Identifier: GPL-3.0-or-later
//! The workspaces: `workspaces.toml` (read, write, read again: what Patina writes it reads back
//! unchanged). Every workspace kept is within the limits, its host entries are valid ssh targets
//! and its environment passes the checks of a profile's.

use crate::{hosts, profiles, workspaces};

/// `workspaces.toml`: parse, check what was kept, write, parse again.
pub fn workspace_file(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let parsed = workspaces::parse(text);
    let _ = (parsed.notices(), parsed.log_line(), parsed.lossy());
    assert!(parsed.workspaces.list.len() <= workspaces::MAX_WORKSPACES);
    for space in &parsed.workspaces.list {
        let _ = space.summary();
        assert!(workspaces::sanitize_name(&space.name).as_deref() == Some(space.name.as_str()));
        assert!(space.hosts.len() <= workspaces::MAX_ITEMS);
        assert!(space.host_lists.len() <= workspaces::MAX_ITEMS);
        assert!(space.snippets.len() <= workspaces::MAX_ITEMS);
        assert!(space.env.len() <= workspaces::MAX_ENV_VARS);
        for entry in &space.hosts {
            let host = hosts::lists::ListHost::from_entry(entry);
            assert!(!host.host.starts_with('-'), "{entry}");
            assert!(workspaces::host_entry_ok(entry), "{entry}");
        }
        for (key, value) in &space.env {
            assert_eq!(
                profiles::check_env(key, value),
                Ok((key.clone(), value.clone()))
            );
        }
    }
    // What Patina writes reads back the same (as far as it fits into the file).
    let (written, omitted) = workspaces::serialize_capped(&parsed.workspaces);
    assert!(written.len() as u64 <= workspaces::MAX_FILE_BYTES);
    let again = workspaces::parse(&written);
    assert!(!again.lossy(), "{:?}", again.notices());
    assert_eq!(
        again.workspaces.list.len() + omitted,
        parsed.workspaces.list.len()
    );
    if omitted == 0 {
        assert_eq!(again.workspaces, parsed.workspaces, "{written}");
    }
    assert_eq!(
        workspaces::serialize_capped(&again.workspaces),
        (written, 0)
    );
}
