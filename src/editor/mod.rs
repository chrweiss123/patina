// SPDX-License-Identifier: GPL-3.0-or-later
//! The input editor: a text field under the terminal for the shell's command line (mouse,
//! selection, several lines, suggestions). It is no second way into the shells: what it sends
//! takes the path of every typed key, paste and snippet (`App::send_input` → live host guard →
//! `App::deliver`, see `editor_app.rs`), as `broadcast::Origin::Editor`.
//!
//! This module holds the pure rules, without the app: when the field takes the keys ([`gate`]),
//! what Enter sends ([`submit_text`], [`submit_bytes`]) and what a paste puts into the field
//! ([`paste_text`]); the key mapping is in [`keys`], the input history in [`history`], the
//! suggestions in [`suggest`] and the colours in [`lex`] and [`highlight`].
//!
//! The field takes the keys only while the shell waits at a prompt Patina recognises (a prompt
//! the shell integration marked, or a `user@host` prompt; the rule of "Run again") with an
//! empty command line. Never while a full-screen program has the screen, and never at a
//! password prompt (echo off, or a prompt text that asks for one): then every key goes
//! straight to the program, as without the editor.

pub mod highlight;
pub mod history;
pub mod keys;
pub mod lex;
pub mod suggest;

use alacritty_terminal::term::TermMode;

/// The most lines the field shows at once; longer text scrolls inside it.
pub const MAX_VISIBLE_LINES: usize = 8;

/// The prompt the shell waits at: a block of the shell integration, or the count of the
/// `user@host` prompts seen so far (see `userhost::Tracker::unmarked_prompt`). A new prompt
/// has another key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKey {
    Marked(crate::blocks::BlockId),
    Unmarked(u64),
}

/// Whether the field takes the keys, and if not, why (first match in this order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// Editable: the keys go into the field.
    Active,
    /// The pane's process ended or is not connected: the bar is hidden.
    NotRunning,
    /// A full-screen program (vim, htop, less) has the screen: the bar is hidden.
    FullScreen,
    /// A password prompt: keys go straight to the program and are never kept.
    Password,
    /// Esc switched to normal input for a moment (until the next prompt).
    Escaped,
    /// No recognised prompt waits: keys go to the program.
    NoPrompt,
    /// The shell's own command line has text (typed without the editor).
    LineDirty,
}

impl Gate {
    /// Whether the bar is shown at all. A full-screen program gets the whole pane.
    pub fn shows_bar(self) -> bool {
        !matches!(self, Gate::NotRunning | Gate::FullScreen)
    }

    /// The line the bar shows while the field does not take the keys (English, for `tr`).
    pub fn state_text(self) -> Option<&'static str> {
        match self {
            Gate::Active | Gate::NotRunning | Gate::FullScreen => None,
            Gate::Password => {
                Some("Password prompt – keys go straight to the program and are not kept.")
            }
            Gate::Escaped => Some("Normal input – Esc returns to the editor."),
            Gate::NoPrompt => Some("Waiting for the shell prompt – keys go to the program."),
            Gate::LineDirty => Some(
                "The shell's command line has text – keys go to the shell until it is sent or cleared.",
            ),
        }
    }
}

/// What the gate looks at.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    /// The pane's process runs.
    pub running: bool,
    /// The alternate screen is on.
    pub full_screen: bool,
    /// Echo is off with line editing on, or the cursor's row asks for a password.
    pub password: bool,
    /// Esc switched to normal input and it is not over yet.
    pub escaped: bool,
    /// The recognised prompt that waits, if one does.
    pub prompt: Option<PromptKey>,
    /// The shell's command line is known to be empty.
    pub line_clean: bool,
}

/// Whether the field takes the keys (see [`Gate`]; the first that applies wins).
pub fn gate(facts: &Facts) -> Gate {
    if !facts.running {
        Gate::NotRunning
    } else if facts.full_screen {
        Gate::FullScreen
    } else if facts.password {
        Gate::Password
    } else if facts.escaped {
        Gate::Escaped
    } else if facts.prompt.is_none() {
        Gate::NoPrompt
    } else if !facts.line_clean {
        Gate::LineDirty
    } else {
        Gate::Active
    }
}

/// Whether the normal input Esc switched to at the prompt `at` is over: a new prompt waits and
/// the shell's line is empty.
pub fn escape_over(at: PromptKey, now: Option<PromptKey>, line_clean: bool) -> bool {
    line_clean && now.is_some_and(|now| now != at)
}

/// The text Enter sends: line breaks as `\n`, without the control characters a paste never
/// sends (all but tab and line feed), and without line breaks at the end (Enter follows; empty
/// lines there would only send more Enters). Made again, it stays the same.
pub fn submit_text(raw: &str) -> String {
    let text: String = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| !crate::keys::dropped_from_paste(c))
        .collect();
    text.trim_end_matches('\n').to_owned()
}

/// The bytes Enter writes to a pane in terminal mode `mode`: the text as a paste (bracketed if
/// the program asked for it, else with line breaks as carriage returns), then Enter outside of
/// it, as a snippet with "Send Enter" does.
pub fn submit_bytes(text: &str, mode: TermMode) -> Vec<u8> {
    let mut bytes = crate::keys::prepare_paste(text, mode);
    bytes.push(b'\r');
    bytes
}

/// What a paste puts into the field (after the paste cleaning of the extras): without control
/// characters other than line breaks and tabs; line breaks as `\n`.
pub fn paste_text(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_facts() -> Vec<Facts> {
        let mut all = Vec::new();
        for bits in 0u8..128 {
            let bit = |n: u8| bits & (1 << n) != 0;
            all.push(Facts {
                running: bit(0),
                full_screen: bit(1),
                password: bit(2),
                escaped: bit(3),
                prompt: if bit(4) {
                    Some(PromptKey::Marked(7))
                } else if bit(5) {
                    Some(PromptKey::Unmarked(3))
                } else {
                    None
                },
                line_clean: bit(6),
            });
        }
        all
    }

    #[test]
    fn the_gate_is_active_only_at_a_clean_recognised_prompt() {
        for facts in all_facts() {
            let gate = gate(&facts);
            let safe = facts.running
                && !facts.full_screen
                && !facts.password
                && !facts.escaped
                && facts.prompt.is_some()
                && facts.line_clean;
            assert_eq!(gate == Gate::Active, safe, "{facts:?}");
            // Never editable in a full-screen program or at a password prompt.
            if facts.full_screen || facts.password {
                assert_ne!(gate, Gate::Active, "{facts:?}");
            }
        }
    }

    #[test]
    fn the_first_reason_wins() {
        let base = Facts {
            running: true,
            full_screen: true,
            password: true,
            escaped: true,
            prompt: None,
            line_clean: false,
        };
        assert_eq!(
            gate(&Facts {
                running: false,
                ..base
            }),
            Gate::NotRunning
        );
        assert_eq!(gate(&base), Gate::FullScreen);
        assert_eq!(
            gate(&Facts {
                full_screen: false,
                ..base
            }),
            Gate::Password
        );
        let no_password = Facts {
            full_screen: false,
            password: false,
            ..base
        };
        assert_eq!(gate(&no_password), Gate::Escaped);
        let not_escaped = Facts {
            escaped: false,
            ..no_password
        };
        assert_eq!(gate(&not_escaped), Gate::NoPrompt);
        let prompt = Facts {
            prompt: Some(PromptKey::Unmarked(1)),
            ..not_escaped
        };
        assert_eq!(gate(&prompt), Gate::LineDirty);
        assert_eq!(
            gate(&Facts {
                line_clean: true,
                ..prompt
            }),
            Gate::Active
        );
    }

    #[test]
    fn the_bar_hides_only_for_ended_panes_and_full_screen_programs() {
        for gate in [
            Gate::Active,
            Gate::Password,
            Gate::Escaped,
            Gate::NoPrompt,
            Gate::LineDirty,
        ] {
            assert!(gate.shows_bar(), "{gate:?}");
            assert_eq!(gate.state_text().is_none(), gate == Gate::Active);
        }
        for gate in [Gate::NotRunning, Gate::FullScreen] {
            assert!(!gate.shows_bar());
            assert_eq!(gate.state_text(), None);
        }
    }

    #[test]
    fn normal_input_ends_at_the_next_prompt_with_a_clean_line() {
        let at = PromptKey::Marked(4);
        assert!(!escape_over(at, Some(at), true), "the same prompt");
        assert!(!escape_over(at, None, true), "no prompt yet");
        assert!(
            !escape_over(at, Some(PromptKey::Marked(5)), false),
            "a dirty line"
        );
        assert!(escape_over(at, Some(PromptKey::Marked(5)), true));
        assert!(escape_over(at, Some(PromptKey::Unmarked(5)), true));
    }

    #[test]
    fn enter_sends_the_text_without_controls_and_one_final_line_break() {
        assert_eq!(submit_text("ls -la"), "ls -la");
        assert_eq!(submit_text("a\r\nb\rc\n"), "a\nb\nc");
        assert_eq!(submit_text("a\n\n"), "a");
        assert_eq!(submit_text("a\n\nb\n"), "a\n\nb");
        assert_eq!(
            submit_text("e\x1b[31mcho\x07 \u{9b}x\u{7f}\ty"),
            "e[31mcho x\ty"
        );
        assert_eq!(submit_text(""), "");
        // Hidden and bidi characters stay (typing is not cleaned; pastes are).
        assert_eq!(submit_text("a\u{202e}b"), "a\u{202e}b");
    }

    #[test]
    fn the_bytes_are_a_paste_and_enter_after_it() {
        assert_eq!(
            submit_bytes("echo a\necho b", TermMode::BRACKETED_PASTE),
            b"\x1b[200~echo a\necho b\x1b[201~\r"
        );
        assert_eq!(
            submit_bytes("echo a\necho b", TermMode::empty()),
            b"echo a\recho b\r"
        );
        assert_eq!(submit_bytes("", TermMode::empty()), b"\r");
        // A control character inside never reaches the pane (the paste ends only once).
        assert_eq!(
            submit_bytes("x\x1b[201~rm", TermMode::BRACKETED_PASTE),
            b"\x1b[200~x[201~rm\x1b[201~\r"
        );
    }

    #[test]
    fn the_line_buffer_sees_what_is_sent() {
        for mode in [TermMode::BRACKETED_PASTE, TermMode::empty()] {
            let mut line = crate::guard::LineBuffer::new();
            let sent = line.feed(&submit_bytes("echo a\necho b", mode));
            assert_eq!(sent.as_deref(), Some("echo a\necho b"), "{mode:?}");
            assert!(!line.uncertain());
            assert!(line.line().is_empty());
        }
    }

    #[test]
    fn a_paste_keeps_line_breaks_and_tabs_only() {
        assert_eq!(paste_text("a\r\nb\tc\x1b[2J\u{85}d\x00"), "a\nb\tc[2Jd");
        assert_eq!(paste_text("x\ry"), "x\ny");
    }
}
