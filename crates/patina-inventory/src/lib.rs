// SPDX-License-Identifier: GPL-3.0-or-later
//! The host inventory: tags, groups, ssh_config import.
//!
//! Quick connect, broadcast selections, classification and connection checks ask the
//! [`Inventory`] instead of keeping lists of their own. The crate does no file access: an
//! `Include` line of an ssh configuration comes back as an [`IncludeRequest`] for the app.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
#![forbid(unsafe_code)]

mod host;
mod inventory;
mod ssh_config;

pub use host::{
    glob_match, valid_hostname, valid_label, valid_name, valid_user, Host, HostError, Source,
    MAX_LABELS, MAX_LABEL_CHARS, MAX_NAME,
};
pub use inventory::{Inventory, Labels, MAX_FIND};
pub use ssh_config::{
    IncludeRequest, IssueKind, ParseIssue, PatternBlock, SshConfig, MAX_HOSTS, MAX_INCLUDES,
    MAX_INPUT, MAX_ISSUES, MAX_LINE,
};

#[cfg(test)]
mod tests;
