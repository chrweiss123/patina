// SPDX-License-Identifier: GPL-3.0-or-later
//! patina-relay: forwards end-to-end encrypted frames between paired Patina devices.
//!
//! This is the stub of the workspace set-up; the relay itself is built on top of the
//! `patina-link` crate (framing, relay envelopes).

fn main() {
    println!("patina-relay {}", env!("CARGO_PKG_VERSION"));
}
