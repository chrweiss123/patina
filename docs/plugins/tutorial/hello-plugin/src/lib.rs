// SPDX-License-Identifier: MIT OR Apache-2.0
//! Your first Patina plugin: the palette command "Say hello" shows a greeting as a notice.

use patina_plugin_sdk::display::{Level, Notice};
use patina_plugin_sdk::{store, Call, Request, Response};

/// The command id from manifest.toml.
const SAY_HELLO: &str = "say-hello";

/// Handles one call of Patina: a request in, an answer out.
pub fn handle(request: &Request) -> Response {
    match request.call() {
        // Once after loading. The plugin's store remembers that it said hello before, also
        // across restarts of Patina, so the welcome shows only after the install.
        Call::Start => match store::get("welcomed") {
            Ok(None) => {
                let _ = store::set("welcomed", "yes");
                let text = "Hello is installed: run “Say hello” in the command palette";
                Response::notice(Notice::new(text, Level::Info))
            }
            _ => Response::empty(),
        },
        Call::Command(SAY_HELLO) => {
            // The value of the settings field "greeting" (Patina checked it before it saved it).
            let greeting = request
                .setting_text("greeting")
                .unwrap_or("Hello from my first plugin");
            // A notice at the bottom of the window for 5 seconds (no right needed).
            Response::notice(Notice::new(greeting, Level::Info).secs(5))
        }
        // Every other call: nothing to do.
        _ => Response::empty(),
    }
}

// Exports the two functions Patina calls (only when built for WebAssembly).
patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;

    fn request(call: &str, command: Option<&str>) -> Request {
        Request {
            api: 3,
            call: call.into(),
            command: command.map(str::to_owned),
            lang: "en".into(),
            ..Request::default()
        }
    }

    fn greeting(text: &str) -> Response {
        Response::notice(Notice::new(text, Level::Info).secs(5))
    }

    #[test]
    fn says_hello() {
        assert_eq!(
            handle(&request("command", Some(SAY_HELLO))),
            greeting("Hello from my first plugin")
        );
    }

    #[test]
    fn uses_the_greeting_of_the_settings() {
        let mut request = request("command", Some(SAY_HELLO));
        request.settings = [("greeting".to_owned(), "Moin".into())].into();
        assert_eq!(handle(&request), greeting("Moin"));
    }

    #[test]
    fn welcomes_the_user_once() {
        let first = handle(&request("start", None));
        assert_eq!(first.actions.len(), 1);
        assert_eq!(handle(&request("start", None)), Response::empty());
    }

    #[test]
    fn ignores_other_calls() {
        assert_eq!(
            handle(&request("command", Some("other"))),
            Response::empty()
        );
    }
}
