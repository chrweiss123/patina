// SPDX-License-Identifier: MIT OR Apache-2.0
//! Your first Patina plugin: the palette command "Say hello" shows a greeting in the header.

use patina_plugin_sdk::{Call, Request, Response};

/// The command id from manifest.toml.
const SAY_HELLO: &str = "say-hello";

/// Handles one call of Patina: a request in, an answer out.
pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Command(SAY_HELLO) => {
            // The value of the settings field "greeting" (Patina checked it before it saved it).
            let greeting = request
                .setting_text("greeting")
                .unwrap_or("Hello from my first plugin");
            // A hint in the header for 5 seconds (right "status").
            Response::status(greeting, 5)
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

    fn command(id: &str) -> Request {
        Request {
            api: 2,
            call: "command".into(),
            command: Some(id.into()),
            lang: "en".into(),
            ..Request::default()
        }
    }

    #[test]
    fn says_hello() {
        assert_eq!(
            handle(&command(SAY_HELLO)),
            Response::status("Hello from my first plugin", 5)
        );
    }

    #[test]
    fn uses_the_greeting_of_the_settings() {
        let mut request = command(SAY_HELLO);
        request.settings = [("greeting".to_owned(), "Moin".into())].into();
        assert_eq!(handle(&request), Response::status("Moin", 5));
    }

    #[test]
    fn ignores_other_calls() {
        assert_eq!(handle(&command("other")), Response::empty());
    }
}
