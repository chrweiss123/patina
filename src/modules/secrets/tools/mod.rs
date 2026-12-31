// SPDX-License-Identifier: GPL-3.0-or-later
//! Tools around the vault's entries: the password generator, the clipboard that is cleared
//! again, reminders to change old secrets and the health check. All of them are data in, data
//! out: no I/O, no clock of their own (`now` comes in), no secret in what they return.

#![allow(
    dead_code,
    reason = "the generator is called by the pages of the UI stage"
)]

pub mod clip;
pub mod generator;
pub mod health;
pub mod rotation;
