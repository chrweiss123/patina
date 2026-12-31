// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina Secrets for scripts: `patina secret get NAME` and `patina run --env VAR=secret:NAME
//! -- program`, answered by the running Patina over a local socket, after the user's approval
//! where the level asks for it.
//!
//! - `cli.rs`: the two commands (they never start a window).
//! - `sock.rs`: the socket (`$XDG_RUNTIME_DIR/patina/secrets.sock`, private, same user only,
//!   bounded in size, time and number of requests). `proto.rs`: its frames.
//! - `peer.rs`: who asks (the user id decides; program, command line and folder are shown and
//!   logged, but they are informative only).
//! - `broker.rs`: the decisions (levels, waiting, timeouts); `app.rs` and `card.rs`: the
//!   approval card in Patina.
//! - `log.rs`: the access log (never a value); `log::recent` and `log::clear` are for the
//!   Secrets page.
//!
//! Values leave Patina only in the answer to an approved request, straight from the vault's
//! locked memory to the socket.

#[cfg(not(fuzzing))]
pub mod app;
pub(crate) mod broker;
#[cfg(not(fuzzing))]
mod card;
pub mod cli;
pub mod log;
pub(crate) mod peer;
pub(crate) mod proto;
mod sock;
#[cfg(test)]
pub(crate) mod tests;

use std::sync::{Mutex, OnceLock};

use iced::futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use iced::futures::stream::{self, Stream, StreamExt};

pub use broker::{Fetch, FetchError, Incoming, Source};

/// The requests the socket threads accepted, until the app takes them.
struct Inbox {
    tx: UnboundedSender<Incoming>,
    rx: Mutex<Option<UnboundedReceiver<Incoming>>>,
}

fn inbox() -> &'static Inbox {
    static INBOX: OnceLock<Inbox> = OnceLock::new();
    INBOX.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded();
        Inbox {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    })
}

/// The socket of this Patina while it serves (removed when dropped).
static SERVING: Mutex<Option<crate::instance::SocketGuard>> = Mutex::new(None);

/// Serves the secrets socket unless this Patina does already; another Patina may serve it
/// (then this one tries again later). On a thread of its own: looking whether another Patina
/// serves connects to its socket, which can wait when that one hangs. Nothing in tests.
pub fn serve() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static CLAIMING: AtomicBool = AtomicBool::new(false);
    if cfg!(test) || CLAIMING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("secrets-claim".to_owned())
        .spawn(|| {
            claim_and_serve();
            CLAIMING.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        CLAIMING.store(false, Ordering::SeqCst);
    }
}

fn claim_and_serve() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static REFUSED: AtomicBool = AtomicBool::new(false);
    let mut serving = SERVING.lock().unwrap_or_else(|e| e.into_inner());
    if serving.as_ref().is_some_and(|guard| guard.still_ours()) {
        return;
    }
    let claimed = crate::instance::socket_dir(std::env::var_os("XDG_RUNTIME_DIR"))
        .and_then(|dir| sock::claim(&dir));
    match claimed {
        Ok(server) => {
            *serving = Some(server.serve(sock::Hooks {
                deliver: std::sync::Arc::new(|incoming| {
                    inbox().tx.unbounded_send(incoming).is_ok()
                }),
                log: std::sync::Arc::new(log::record),
                proc_root: "/proc".into(),
                wait: sock::SERVER_WAIT,
            }));
            ::log::info!("secrets: scripts ask this Patina for secrets");
        }
        Err(reason) => {
            if !REFUSED.swap(true, Ordering::Relaxed) {
                ::log::info!("secrets: scripts are not served by this Patina ({reason})");
            }
        }
    }
}

/// Stops serving (Patina ends): the socket is removed. Never waits for a claim in progress
/// (a socket it leaves behind is cleared by the next Patina).
pub fn stop() {
    if let Ok(mut serving) = SERVING.try_lock() {
        serving.take();
    }
}

/// The requests of scripts, for the app (taken once).
pub fn requests() -> impl Stream<Item = Incoming> {
    match inbox().rx.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(rx) => rx.left_stream(),
        None => stream::pending().right_stream(),
    }
}
