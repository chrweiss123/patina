// SPDX-License-Identifier: GPL-3.0-or-later
//! The extras in the application (see `extras.rs`): the short hint of each window, and the
//! glue between the extras' pure helpers and the panes, menus and clipboard.

use std::time::Instant;

use crate::i18n::{fill, tr};
use crate::toast::Toast;
use crate::{cleantext, App};

impl App {
    /// Shows a short hint at the bottom of the window the message is for (replacing one that
    /// is shown).
    pub(crate) fn show_toast(&mut self, text: String) {
        self.w.toast = Some(Toast::new(text, Instant::now()));
    }

    /// Pasted text as it is sent: cleaned up when "Clean up pasted text" is on, with a short
    /// hint saying how many characters were replaced.
    pub(crate) fn clean_pasted(&mut self, text: String) -> String {
        if !self.settings.extras.clean_paste {
            return text;
        }
        let (clean, replaced) = cleantext::clean_paste(&text);
        if replaced > 0 {
            self.show_toast(replaced_hint(replaced));
        }
        clean
    }

    /// Takes away the hints that are over.
    pub(crate) fn expire_toasts(&mut self, now: Instant) {
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            if win.toast.as_ref().is_some_and(|toast| !toast.shown_at(now)) {
                win.toast = None;
            }
        }
    }
}

/// "3 characters replaced while pasting".
fn replaced_hint(count: usize) -> String {
    if count == 1 {
        tr("1 character replaced while pasting").to_owned()
    } else {
        fill(
            tr("{n} characters replaced while pasting"),
            &[("n", &count.to_string())],
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::toast::SHOW_FOR;
    use crate::{App, Message};
    use alacritty_terminal::tty::Shell;

    fn test_app() -> App {
        App::with_shell(Some(Shell::new("/bin/sh".to_owned(), Vec::new()))).0
    }

    #[test]
    fn a_hint_shows_and_goes_by_itself_or_by_a_click() {
        let mut app = test_app();
        app.show_toast("hello".into());
        assert_eq!(app.w.toast.as_ref().map(|t| t.text.as_str()), Some("hello"));
        let _ = app.update(Message::ToastTick);
        assert!(app.w.toast.is_some(), "still shown");
        app.expire_toasts(std::time::Instant::now() + SHOW_FOR + Duration::from_millis(1));
        assert!(app.w.toast.is_none());
        app.show_toast("again".into());
        let _ = app.update(Message::ToastDismiss);
        assert!(app.w.toast.is_none());
    }

    #[test]
    fn pasted_text_is_cleaned_before_the_live_guard_looks_at_it() {
        let mut app = test_app();
        let id = app.focused().id;
        {
            let pane = app.pane_mut(id).expect("pane");
            pane.live = true;
            pane.host = Some("db-live-01".into());
        }
        // Off: the zero-width space hides the command from the guard, and nothing is said.
        // (Only complete lines are checked: the guard looks at what Enter would run.)
        let hidden = "rm\u{200B} -rf /tmp/patina-clean-none\n".to_owned();
        let _ = app.paste_with(id, hidden.clone(), None);
        assert!(app.w.pending_run.is_none());
        assert!(app.w.toast.is_none());
        // On: cleaned first, so the guard asks, and the hint counts the character.
        app.settings.extras.clean_paste = true;
        let _ = app.paste_with(id, hidden.clone(), None);
        assert!(
            app.w.pending_run.is_some(),
            "the guard sees the cleaned text"
        );
        assert_eq!(
            app.w.toast.as_ref().map(|t| t.text.as_str()),
            Some("1 character replaced while pasting")
        );
        app.w.pending_run = None;
        app.w.toast = None;
        // A snippet is the user's own text: never cleaned.
        let _ = app.paste_with(id, "\u{200B}".to_owned(), Some(false));
        assert!(app.w.toast.is_none());
        assert_eq!(app.clean_pasted("plain".into()), "plain");
        assert!(app.w.toast.is_none(), "nothing replaced, nothing said");
        assert_eq!(
            super::replaced_hint(3),
            "3 characters replaced while pasting"
        );
    }
}
