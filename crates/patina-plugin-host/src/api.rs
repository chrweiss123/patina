// SPDX-License-Identifier: GPL-3.0-or-later
//! What the app provides to plugins. Every method takes a [`Permit`]: the proof that the rights
//! gate said yes (see `gate.rs`). The methods run on the plugin worker thread; an
//! implementation that needs the UI thread sends a message and waits for the answer there.
//!
//! The implementation is bound to nothing: it must not trust the arguments beyond what `Gated`
//! checked (sizes), but it does not check rights again.

use crate::gate::Permit;
use crate::wit::patina::plugin::net::{Request, Response};
use crate::wit::patina::plugin::types::{Contributions, Error, Level, Value};

pub trait HostApi: Send + Sync {
    fn log(&self, p: &Permit, level: Level, message: &str);
    /// Sends a request to an approved target; adds the secrets the request names to its headers.
    fn fetch(&self, p: &Permit, request: Request) -> Result<Response, Error>;
    fn store_get(&self, p: &Permit, key: &str) -> Result<Option<Vec<u8>>, Error>;
    fn store_set(&self, p: &Permit, key: &str, value: &[u8]) -> Result<(), Error>;
    fn store_delete(&self, p: &Permit, key: &str) -> Result<bool, Error>;
    fn store_keys(&self, p: &Permit, prefix: &str) -> Result<Vec<String>, Error>;
    fn store_clear(&self, p: &Permit) -> Result<(), Error>;
    fn secret_has(&self, p: &Permit, name: &str) -> Result<bool, Error>;
    fn secret_names(&self, p: &Permit) -> Result<Vec<String>, Error>;
    fn pane_read_text(&self, p: &Permit, pane: u64, lines: u32) -> Result<String, Error>;
    fn pane_selection(&self, p: &Permit, pane: u64) -> Result<Option<String>, Error>;
    fn pane_cwd(&self, p: &Permit, pane: u64) -> Result<Option<String>, Error>;
    fn pane_send_text(&self, p: &Permit, pane: u64, text: &str) -> Result<(), Error>;
    fn run_command(&self, p: &Permit, id: &str, args: &[(String, String)]) -> Result<(), Error>;
    /// One permit per kind, in the order of `kinds`.
    fn events_subscribe(&self, p: &[Permit], kinds: &[String]) -> Result<(), Error>;
    fn events_publish(&self, p: &Permit, name: &str, data: &str) -> Result<(), Error>;
    fn toast(&self, p: &Permit, level: Level, text: &str) -> Result<(), Error>;
    fn clipboard_write(&self, p: &Permit, text: &str) -> Result<(), Error>;
    fn setting_get(&self, p: &Permit, key: &str) -> Result<Option<Value>, Error>;
    fn setting_set(&self, p: &Permit, key: &str, value: Value) -> Result<(), Error>;
    /// The contributions of `init`, checked for syntax and for the dock rights.
    /// Starts or restarts a timer; when it fires the app sends the plugin an event of kind
    /// `timer` with the id as data (and calls `Gated::timer_fired` for a one-shot timer). The
    /// app stops all timers of a plugin that is unloaded.
    fn timer_start(
        &self,
        p: &Permit,
        id: &str,
        interval_ms: u32,
        repeat: bool,
    ) -> Result<(), Error>;
    fn timer_cancel(&self, p: &Permit, id: &str) -> Result<(), Error>;
    fn register(&self, p: &Permit, contributions: Contributions) -> Result<(), Error>;
    fn refresh(&self, p: &Permit, id: &str) -> Result<(), Error>;
}
