// SPDX-License-Identifier: GPL-3.0-or-later
//! A small SDK for Patina plugins (plugin API version 1).
//!
//! A plugin is a WebAssembly module without any imports. Patina calls it with one JSON request
//! and reads one JSON answer; this crate has the types for both and, with
//! [`patina_plugin!`], the two exported functions Patina calls. A plugin is just a function:
//!
//! ```
//! use patina_plugin_sdk::{Call, Request, Response};
//!
//! fn handle(request: &Request) -> Response {
//!     match request.call() {
//!         Call::Status => Response::status("All good", 10),
//!         _ => Response::empty(),
//!     }
//! }
//!
//! patina_plugin_sdk::patina_plugin!(handle);
//! # fn main() {}
//! ```
//!
//! What Patina does with the answer depends on the rights the user granted: everything is checked
//! again on Patina's side, so the limits below are there to help, not to trust.

use serde::{Deserialize, Serialize};

/// The plugin API version this crate speaks (`api` in the manifest and in every request).
pub const API: u32 = 1;
/// The most actions one answer may hold.
pub const MAX_ACTIONS: usize = 4;
/// The longest text one send action may type, in bytes.
pub const MAX_SEND: usize = 4096;
/// The most hosts and snippets Patina takes from one plugin.
pub const MAX_HOSTS: usize = 1000;
pub const MAX_SNIPPETS: usize = 50;
/// The longest status hint Patina shows, in characters.
pub const MAX_STATUS_CHARS: usize = 80;
/// The largest answer Patina reads, in bytes.
pub const MAX_OUTPUT: usize = 256 << 10;

/// What Patina asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Request {
    pub api: u32,
    /// `command`, `hosts`, `snippets` or `status` (see [`Request::call`]).
    pub call: String,
    /// The user's language: `en` or `de`.
    #[serde(default)]
    pub lang: String,
    /// The command's id (from the manifest) for a `command` call.
    #[serde(default)]
    pub command: Option<String>,
    /// The active pane, only for commands of a plugin with the right `screen.read`.
    #[serde(default)]
    pub pane: Option<Pane>,
    /// What the active pane shows (at most 64 KiB), only with `screen.read`.
    #[serde(default)]
    pub screen: Option<String>,
    /// The selection in the active pane (at most 64 KiB), only with `screen.read`.
    #[serde(default)]
    pub selection: Option<String>,
}

/// The active pane when the user started a command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Pane {
    /// The pane is connected to a live host (Patina asks before anything is typed there).
    pub live: bool,
    /// The host the pane is connected to, if any.
    pub host: Option<String>,
}

/// The kind of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call<'a> {
    /// The user started the command with this id (right `palette`).
    Command(&'a str),
    /// Hosts for quick connect (right `hosts`).
    Hosts,
    /// Snippets, asked for once after loading (right `snippets`).
    Snippets,
    /// Every `status_interval` seconds (right `status`). Never types anything.
    Status,
    /// A call this crate does not know (a newer Patina): answer with [`Response::empty`].
    Other,
}

impl Request {
    pub fn call(&self) -> Call<'_> {
        match self.call.as_str() {
            "command" => Call::Command(self.command.as_deref().unwrap_or_default()),
            "hosts" => Call::Hosts,
            "snippets" => Call::Snippets,
            "status" => Call::Status,
            _ => Call::Other,
        }
    }

    /// Whether the user reads German (for texts the plugin shows).
    pub fn german(&self) -> bool {
        self.lang == "de"
    }

    /// The selection, if there is one that is not only white space.
    pub fn selection(&self) -> Option<&str> {
        self.selection
            .as_deref()
            .filter(|text| !text.trim().is_empty())
    }
}

/// A host for quick connect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Host {
    /// A host name or address (Patina drops anything ssh would not take as one).
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// `ssh` (the default) or `tsh`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
}

impl Host {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            user: None,
            connect: None,
        }
    }

    pub fn user(mut self, user: &str) -> Self {
        self.user = Some(user.to_owned());
        self
    }
}

/// A snippet. Plugin snippets never press Enter: the user always sees the text first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Snippet {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub text: String,
    /// Where it is offered (empty: everywhere), as for the user's own snippets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub host_lists: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

/// Where a send action types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// The pane that was active when the command was started.
    Active,
    /// The next pane of that tab.
    Next,
}

/// Something Patina should do (only in answers to `command` and `status` calls).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Type text into a pane (right `pane.send`; never from a `status` call). A live pane or
    /// several panes ask the user first.
    Send {
        to: Target,
        text: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        enter: bool,
    },
    /// A short hint in the header (right `status`), for `secs` seconds (1 to 300).
    Status { text: String, secs: u32 },
}

/// The answer to a call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Response {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<Host>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippets: Option<Vec<Snippet>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// Shown to the user as the plugin's error (one line).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    /// Nothing to do.
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn hosts(hosts: Vec<Host>) -> Self {
        Self {
            hosts: Some(hosts),
            ..Self::default()
        }
    }

    pub fn snippets(snippets: Vec<Snippet>) -> Self {
        Self {
            snippets: Some(snippets),
            ..Self::default()
        }
    }

    pub fn actions(actions: Vec<Action>) -> Self {
        Self {
            actions,
            ..Self::default()
        }
    }

    /// One status hint.
    pub fn status(text: &str, secs: u32) -> Self {
        Self::actions(vec![Action::Status {
            text: text.to_owned(),
            secs,
        }])
    }

    pub fn error(message: &str) -> Self {
        Self {
            error: Some(message.to_owned()),
            ..Self::default()
        }
    }
}

/// `text` made fit to be typed: line breaks as `\n`, tabs kept, every other control character
/// and the characters that reorder or hide text left out, cut to [`MAX_SEND`] bytes at a
/// character boundary. `None` when nothing is left. Patina refuses a send action with any of
/// these characters, so a plugin cleans its text first.
pub fn sendable(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len().min(MAX_SEND));
    for c in text.replace("\r\n", "\n").chars() {
        let c = if c == '\r' { '\n' } else { c };
        let allowed = c == '\n' || c == '\t' || !(c.is_control() || hidden(c));
        if !allowed {
            continue;
        }
        if out.len() + c.len_utf8() > MAX_SEND {
            break;
        }
        out.push(c);
    }
    (!out.trim().is_empty()).then_some(out)
}

/// Characters that change the order or the visibility of text (bidi controls, zero-width marks).
fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Runs `handler` on the request JSON `input` and returns the answer JSON. A request that cannot
/// be read gets an error answer; an answer that would be too large becomes one, too.
pub fn handle(input: &[u8], handler: fn(&Request) -> Response) -> Vec<u8> {
    let response = match serde_json::from_slice::<Request>(input) {
        Ok(request) if request.api == API => handler(&request),
        Ok(_) => Response::error("this plugin needs another version of Patina"),
        Err(_) => Response::error("the request could not be read"),
    };
    let out = serde_json::to_vec(&response).unwrap_or_default();
    if out.len() > MAX_OUTPUT {
        return serde_json::to_vec(&Response::error("the answer is too large")).unwrap_or_default();
    }
    out
}

/// The memory glue behind [`patina_plugin!`]. Each call gets a fresh instance of the module, so
/// memory handed out here is never freed: it goes with the instance.
#[doc(hidden)]
pub mod abi {
    /// Memory for the request: `len` bytes, or 0 when that is not possible.
    pub fn alloc(len: i32) -> i32 {
        let Ok(len) = usize::try_from(len) else {
            return 0;
        };
        let buffer = vec![0u8; len.max(1)].leak();
        i32::try_from(buffer.as_mut_ptr() as usize).unwrap_or(0)
    }

    /// Reads the request Patina wrote at `ptr`, runs `handler` and returns where the answer lies:
    /// its address in the upper 32 bits, its length in the lower 32.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` must describe memory handed out by [`alloc`] and written by the host,
    /// which is what Patina does.
    pub unsafe fn call(ptr: i32, len: i32, handler: fn(&super::Request) -> super::Response) -> i64 {
        let (Ok(ptr), Ok(len)) = (usize::try_from(ptr), usize::try_from(len)) else {
            return 0;
        };
        // SAFETY: the caller promises `len` initialised bytes at `ptr` (see above).
        let input = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        let output = super::handle(input, handler).leak();
        let (Ok(address), Ok(size)) = (
            u32::try_from(output.as_ptr() as usize),
            u32::try_from(output.len()),
        ) else {
            return 0;
        };
        ((u64::from(address) << 32) | u64::from(size)) as i64
    }
}

/// Exports the two functions Patina calls, `patina_alloc` and `patina_call`, for the handler
/// `fn(&Request) -> Response`. Only on WebAssembly: native builds (tests) leave them out.
#[macro_export]
macro_rules! patina_plugin {
    ($handler:path) => {
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn patina_alloc(len: i32) -> i32 {
            $crate::abi::alloc(len)
        }

        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn patina_call(ptr: i32, len: i32) -> i64 {
            // SAFETY: Patina passes the memory it got from `patina_alloc`, filled with the request.
            unsafe { $crate::abi::call(ptr, len, $handler) }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo_command(request: &Request) -> Response {
        match request.call() {
            Call::Command(id) => Response::status(id, 5),
            Call::Hosts => Response::hosts(vec![Host::new("web1").user("ops")]),
            Call::Snippets => Response::snippets(vec![Snippet {
                name: "Uptime".into(),
                text: "uptime".into(),
                ..Snippet::default()
            }]),
            Call::Status | Call::Other => Response::empty(),
        }
    }

    fn run(request: &str) -> serde_json::Value {
        serde_json::from_slice(&handle(request.as_bytes(), echo_command)).unwrap()
    }

    #[test]
    fn requests_and_answers_have_the_shape_patina_expects() {
        assert_eq!(
            run(r#"{"api":1,"call":"command","command":"go","lang":"de"}"#),
            serde_json::json!({"actions":[{"status":{"text":"go","secs":5}}]})
        );
        assert_eq!(
            run(r#"{"api":1,"call":"hosts","lang":"en"}"#),
            serde_json::json!({"hosts":[{"name":"web1","user":"ops"}]})
        );
        assert_eq!(
            run(r#"{"api":1,"call":"snippets","lang":"en"}"#),
            serde_json::json!({"snippets":[{"name":"Uptime","text":"uptime"}]})
        );
        assert_eq!(
            run(r#"{"api":1,"call":"something-new","lang":"en"}"#),
            serde_json::json!({})
        );
        let send = Response::actions(vec![Action::Send {
            to: Target::Next,
            text: "ls".into(),
            enter: false,
        }]);
        assert_eq!(
            serde_json::to_value(&send).unwrap(),
            serde_json::json!({"actions":[{"send":{"to":"next","text":"ls"}}]})
        );
    }

    #[test]
    fn unreadable_requests_get_an_error_answer() {
        assert!(run("not json")["error"].is_string());
        assert!(run(r#"{"api":2,"call":"hosts"}"#)["error"].is_string());
    }

    #[test]
    fn the_screen_fields_are_read() {
        let request: Request = serde_json::from_str(
            r#"{"api":1,"call":"command","command":"x","lang":"en",
                "pane":{"live":true,"host":"db1"},"screen":"$ ls","selection":"  "}"#,
        )
        .unwrap();
        assert_eq!(request.call(), Call::Command("x"));
        assert!(request.pane.as_ref().unwrap().live);
        assert_eq!(request.selection(), None, "white space only");
        assert!(!request.german());
    }

    #[test]
    fn text_is_made_sendable() {
        assert_eq!(sendable("ls -l\r\npwd\r").as_deref(), Some("ls -l\npwd\n"));
        assert_eq!(
            sendable("a\u{1b}[31mb\u{7}\tc\u{202E}d").as_deref(),
            Some("a[31mb\tcd")
        );
        assert_eq!(sendable("\u{1b}\u{7}  "), None);
        let long = "ä".repeat(MAX_SEND);
        let cut = sendable(&long).unwrap();
        assert!(cut.len() <= MAX_SEND && cut.chars().all(|c| c == 'ä'));
    }
}
