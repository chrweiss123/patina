// SPDX-License-Identifier: GPL-3.0-or-later
//! The dock points: what a module or plugin may contribute to the interface.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//! Contributions are data. [`Contributions::validate`] checks them (ids, ownership, texts as
//! message ids, colours as token names, `when` expressions); [`ActiveContributions`] merges the
//! ones of the enabled modules in a fixed order; [`BarLayout`] holds the user's order of bar items.
#![forbid(unsafe_code)]

mod active;
mod bars;
mod contrib;
pub mod pattern;
mod sync;
mod validate;

pub use active::{ActiveContributions, ActiveDiff, ContribKey, Owned};
pub use bars::{BarError, BarLayout, ItemRef, Resolved, MAX_PER_BAR, MAX_REMOVED};
pub use contrib::{
    Bar, BarItem, Contributions, DockPoint, HoverCard, ItemContent, Line, MarkRule, MarkStyle,
    MenuGroup, MenuItem, PaneType, SidebarView, Underline,
};
pub use patina_commands::{Binding, Command};
pub use patina_settings::Section;
pub use pattern::{MarkPattern, PatternError};
pub use sync::{apply_commands, schema_of, ApplyError};
pub use validate::{limits, valid_msg, DockError, Problem};
