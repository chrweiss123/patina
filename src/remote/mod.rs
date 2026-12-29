// SPDX-License-Identifier: GPL-3.0-or-later
//! Remote access and live sharing on Patina's side; the protocol is the crate `patina-link`
//! (`link/`, specified in `docs/protocol.md`).
pub mod devices;
pub mod paths;
pub mod share;
pub mod shells_app;
pub mod team;
