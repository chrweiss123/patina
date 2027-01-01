// SPDX-License-Identifier: GPL-3.0-or-later
//! The UI foundation of 3.1: design tokens, one line-icon set and the shared building blocks
//! (see `docs/ui-foundation.md`). New screens are built from these; they take every colour,
//! size and duration from [`tokens`], so a scheme, the interface scale, the user's accent and
//! "reduce motion" reach them all at once.
//!
//! | file | what |
//! |---|---|
//! | `tokens` | [`Look`]: colours (opaque, AA-checked), space, radius, type, motion; [`tokens()`] for the active one |
//! | `icon` | [`icon`]`(Name, size, colour)` and [`Name::ALL`] |
//! | `style` | [`Hue`], [`ring`] (focus ring), [`label`] |
//! | `button` | [`button_of`], [`button_icon`], [`icon_button`] |
//! | `card`, `toggle`, `segmented`, `dialog`, `notice`, `page`, `confirm_bar`, `badge` | the blocks |
//!
//! Blocks are plain functions or builders (`Card::new(body).title("…")`) that convert into an
//! `Element`; none of them keeps state. Keyboard focus is the caller's (`focus.rs`): a block
//! that can be focused has a `focused` flag that draws the ring.

#![allow(
    dead_code,
    unused_imports,
    reason = "the foundation is used by the screens of the stages that build on it"
)]

pub mod badge;
pub mod button;
pub mod card;
pub mod confirm_bar;
pub mod dialog;
pub mod icon;
pub mod input;
pub mod notice;
pub mod page;
pub mod segmented;
pub mod style;
pub mod switch;
pub mod toggle;
pub mod tokens;

#[cfg(test)]
mod gallery;

pub use badge::{access_chip, badge, dot, status_pill, Access};
pub use button::{button_icon, button_of, icon_button, Kind};
pub use card::Card;
pub use confirm_bar::{count_text, ConfirmBar};
pub use dialog::Dialog;
pub use icon::{icon, Name};
pub use input::input_style;
pub use notice::{link, link_out, toast, EmptyState, Notice, Severity, TOAST_FOR};
pub use page::{page_header, Field, NavItem};
pub use segmented::Segmented;
pub use style::{boxed, label, ring, Hue};
pub use toggle::{toggle, toggle_labeled, toggle_locked};
pub use tokens::{
    reduce_motion, resolve, resolve_def, set_accent, set_preview, set_reduce_motion, tokens, Look,
    Motion, Tone,
};
