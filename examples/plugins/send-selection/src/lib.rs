// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "send-selection": a palette command that types the selection into the next
//! pane of the tab (or, as its settings field `target` says, back into the active pane).
//!
//! Safe patterns it shows:
//! - It reads only what a command call brings (the selection), only when the user starts it.
//! - The text is cleaned first ([`patina_plugin_sdk::sendable`]): no control characters, at most
//!   4 KiB. Patina refuses a send with anything else.
//! - It never presses Enter: the user sees the text in the pane and decides.
//! - It does not try to avoid Patina's questions: a live pane, or a tab in broadcast mode, asks the
//!   user before anything is typed.
//! - Without a selection it says so in a notice (API 3, no right needed) instead of guessing, and
//!   not with an error answer: nothing went wrong.

use patina_plugin_sdk::display::{Level, Notice};
use patina_plugin_sdk::{sendable, Action, Call, Request, Response, Target};

/// The command id from manifest.toml.
const COMMAND: &str = "send-selection";

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Command(COMMAND) => send_selection(request),
        _ => Response::empty(),
    }
}

fn send_selection(request: &Request) -> Response {
    // No `screen.read` granted: the request has no selection at all.
    let Some(text) = request.selection().and_then(sendable) else {
        let hint = if request.german() {
            "Nichts ausgewählt"
        } else {
            "Nothing selected"
        };
        return Response::notice(Notice::new(hint, Level::Info).secs(5));
    };
    // The settings field `target` (a choice: `next` or `active`).
    let to = match request.setting_text("target") {
        Some("active") => Target::Active,
        _ => Target::Next,
    };
    Response::actions(vec![Action::Send {
        to,
        text,
        enter: false,
    }])
}

patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;

    fn command(selection: Option<&str>, lang: &str) -> Request {
        Request {
            api: 3,
            call: "command".into(),
            command: Some(COMMAND.into()),
            lang: lang.into(),
            selection: selection.map(str::to_owned),
            ..Request::default()
        }
    }

    #[test]
    fn sends_the_cleaned_selection_to_the_next_pane_without_enter() {
        let response = handle(&command(Some("ls -l\r\n\u{1b}[2J"), "en"));
        assert_eq!(
            response.actions,
            [Action::Send {
                to: Target::Next,
                text: "ls -l\n[2J".into(),
                enter: false
            }]
        );
    }

    #[test]
    fn says_so_without_a_selection() {
        for selection in [None, Some("   "), Some("\u{1b}\u{7}")] {
            let response = handle(&command(selection, "de"));
            assert_eq!(
                response,
                Response::notice(Notice::new("Nichts ausgewählt", Level::Info).secs(5))
            );
        }
        let mut other = command(Some("x"), "en");
        other.command = Some("other".into());
        assert_eq!(handle(&other), Response::empty());
    }

    #[test]
    fn the_settings_choose_the_pane() {
        let mut request = command(Some("ls"), "en");
        request.settings = [("target".to_owned(), "active".into())].into();
        let Action::Send { to, .. } = &handle(&request).actions[0] else {
            panic!("a send");
        };
        assert_eq!(*to, Target::Active);
    }
}
