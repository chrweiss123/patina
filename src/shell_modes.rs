// SPDX-License-Identifier: GPL-3.0-or-later
//! Puts the terminal modes a program left behind back to what the pane's shell uses.
//!
//! A program that ends without cleaning up (an ssh connection cut with `~.`, a killed
//! full-screen program) leaves its modes switched on: mouse reports, focus reports, a hidden
//! cursor, the alternate screen. The wheel then writes escape text into the shell, a click
//! never selects, and the header keeps the remote `user@host`, since nothing is looked at
//! over the alternate screen. So at the shell's next prompt (OSC 133 `A`, while the shell
//! itself is in the foreground) and when the foreground program of a pane without the shell
//! integration ends, the modes are reset:
//! * always off: mouse reports (1000, 1002, 1003) and their encodings (1005, 1006), focus
//!   reports (1004), the alternate screen (1049); the cursor is shown (25). A shell never
//!   uses them at its prompt.
//! * as the shell had them at its last prompt end (OSC 133 `B`, see [`snapshot`]): cursor
//!   keys (1) and keypad (DECKPAM) in application mode, bracketed paste (2004) and the kitty
//!   keyboard flags. A line editor sets these itself (readline turns on bracketed paste,
//!   zsh may switch the keypad, fish 4 pushes kitty flags). At the shell's first prompt
//!   no snapshot exists yet and they stay as they are; "Reset terminal" without one turns them
//!   off.
//!
//! The reset is fed to the terminal core as the escape sequences a program would write, so
//! the core's own rules apply (leaving the alternate screen restores the cursor and swaps the
//! keyboard-mode stacks). Nothing is sent to the shell.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

/// The modes taken from the shell's own state (see the module docs).
pub const FROM_SHELL: TermMode = TermMode::APP_CURSOR
    .union(TermMode::APP_KEYPAD)
    .union(TermMode::BRACKETED_PASTE)
    .union(TermMode::KITTY_KEYBOARD_PROTOCOL);

/// What of `mode` is kept for the next reset: the modes the shell sets itself.
pub fn snapshot(mode: TermMode) -> TermMode {
    mode & FROM_SHELL
}

/// The kitty keyboard flags of `mode` as the protocol numbers them (1 disambiguate … 16
/// associated text).
fn kitty_flags(mode: TermMode) -> u32 {
    (mode & TermMode::KITTY_KEYBOARD_PROTOCOL).bits()
        >> TermMode::DISAMBIGUATE_ESC_CODES.bits().trailing_zeros()
}

/// The escape sequences that take the main screen's `mode` to the shell's state (`shell`:
/// its snapshot, `None`: none known). Empty when nothing differs. The alternate screen is
/// left by [`restore`] before this is worked out, since the core keeps the keyboard flags
/// per screen.
pub fn reset_bytes(mode: TermMode, shell: Option<TermMode>) -> Vec<u8> {
    let shell = shell.map_or(TermMode::empty(), snapshot);
    let mut out = String::new();
    for (flag, number) in [
        (TermMode::MOUSE_REPORT_CLICK, 1000),
        (TermMode::MOUSE_DRAG, 1002),
        (TermMode::MOUSE_MOTION, 1003),
        (TermMode::UTF8_MOUSE, 1005),
        (TermMode::SGR_MOUSE, 1006),
        (TermMode::FOCUS_IN_OUT, 1004),
    ] {
        if mode.contains(flag) {
            out.push_str(&format!("\x1b[?{number}l"));
        }
    }
    if !mode.contains(TermMode::SHOW_CURSOR) {
        out.push_str("\x1b[?25h");
    }
    for (flag, number) in [(TermMode::APP_CURSOR, 1), (TermMode::BRACKETED_PASTE, 2004)] {
        let want = shell.contains(flag);
        if mode.contains(flag) != want {
            out.push_str(&format!("\x1b[?{number}{}", if want { 'h' } else { 'l' }));
        }
    }
    let keypad = shell.contains(TermMode::APP_KEYPAD);
    if mode.contains(TermMode::APP_KEYPAD) != keypad {
        out.push_str(if keypad { "\x1b=" } else { "\x1b>" });
    }
    let (now, want) = (kitty_flags(mode), kitty_flags(shell));
    if now != want {
        // Empties the stack (a pop of more modes than it holds pops all), then the shell's
        // flags as one entry, as the shell pushed them.
        out.push_str("\x1b[<65535u");
        if want != 0 {
            out.push_str(&format!("\x1b[>{want}u"));
        }
    }
    out.into_bytes()
}

/// Resets the modes of `term` as the module docs say (`shell`: the snapshot of the shell's
/// modes, if one was taken). Returns whether anything changed.
pub fn restore<T: EventListener>(term: &mut Term<T>, shell: Option<TermMode>) -> bool {
    let mut parser: Processor<StdSyncHandler> = Processor::new();
    let alternate = term.mode().contains(TermMode::ALT_SCREEN);
    if alternate {
        parser.advance(term, b"\x1b[?1049l");
    }
    let bytes = reset_bytes(*term.mode(), shell);
    parser.advance(term, &bytes);
    alternate || !bytes.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::{Quiet, Size};
    use alacritty_terminal::term::Config;

    fn term_after(bytes: &[u8]) -> Term<Quiet> {
        let config = Config {
            kitty_keyboard: true,
            ..Config::default()
        };
        let mut term = Term::new(config, &Size::new(10, 40), Quiet);
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut term, bytes);
        term
    }

    /// What an ssh connection cut with `~.` leaves behind: a full-screen program on the far
    /// side with mouse and focus reports, a hidden cursor, application keys, bracketed paste
    /// and kitty flags.
    const LEFT_BEHIND: &[u8] = b"\x1b[?1049h\x1b[>5u\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\
        \x1b[?1005h\x1b[?1004h\x1b[?25l\x1b[?1h\x1b=\x1b[?2004h";

    #[test]
    fn everything_a_program_left_on_goes_without_a_snapshot() {
        let mut term = term_after(b"\x1b[>3u");
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut term, LEFT_BEHIND);
        assert!(term.mode().contains(TermMode::ALT_SCREEN));
        assert!(restore(&mut term, None));
        let mode = *term.mode();
        assert!(!mode.intersects(
            TermMode::ALT_SCREEN
                | TermMode::MOUSE_MODE
                | TermMode::SGR_MOUSE
                | TermMode::UTF8_MOUSE
                | TermMode::FOCUS_IN_OUT
                | TermMode::APP_CURSOR
                | TermMode::APP_KEYPAD
                | TermMode::BRACKETED_PASTE
                | TermMode::KITTY_KEYBOARD_PROTOCOL
        ));
        assert!(mode.contains(TermMode::SHOW_CURSOR));
        // Nothing left to do.
        assert!(!restore(&mut term, None));
    }

    #[test]
    fn the_modes_the_shell_sets_itself_come_back_as_it_had_them() {
        // At the prompt's end the shell had bracketed paste, the application keypad and
        // kitty flag 1 on (fish 4, readline).
        let at_prompt = term_after(b"\x1b[?2004h\x1b=\x1b[>1u");
        let shell = snapshot(*at_prompt.mode());
        assert_eq!(
            shell,
            TermMode::BRACKETED_PASTE | TermMode::APP_KEYPAD | TermMode::DISAMBIGUATE_ESC_CODES
        );
        let mut term = term_after(b"\x1b[?2004h\x1b=\x1b[>1u");
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut term, b"\x1b[>13u\x1b[?1h\x1b[?2004l\x1b>\x1b[?1000h");
        assert!(restore(&mut term, Some(shell)));
        assert_eq!(snapshot(*term.mode()), shell);
        assert!(!term.mode().intersects(TermMode::MOUSE_MODE));
        // The shell's own pop at its next command leaves no flags behind (one entry).
        parser.advance(&mut term, b"\x1b[<u");
        assert!(!term.mode().intersects(TermMode::KITTY_KEYBOARD_PROTOCOL));
    }

    #[test]
    fn a_clean_shell_state_needs_no_bytes() {
        let term = term_after(b"\x1b[?2004h");
        let shell = snapshot(*term.mode());
        assert!(reset_bytes(*term.mode(), Some(shell)).is_empty());
        assert_eq!(
            reset_bytes(*term.mode(), None),
            b"\x1b[?2004l".to_vec(),
            "without a snapshot bracketed paste goes off"
        );
    }

    #[test]
    fn leaving_the_alternate_screen_brings_back_the_main_screen_and_its_cursor() {
        let mut term = term_after(b"main\r\n\x1b[?1049hfull screen");
        assert!(restore(&mut term, None));
        assert!(!term.mode().contains(TermMode::ALT_SCREEN));
        let row: String = (0..4)
            .map(|column| {
                term.grid()[alacritty_terminal::index::Line(0)]
                    [alacritty_terminal::index::Column(column)]
                .c
            })
            .collect();
        assert_eq!(row, "main");
        assert_eq!(term.grid().cursor.point.line.0, 1);
    }
}
