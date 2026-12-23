// SPDX-License-Identifier: GPL-3.0-or-later
//! Mouse reports for programs that ask for the mouse (xterm modes 1000, 1002,
//! 1003, with the encodings 1005 and 1006): the pure part, from terminal mode,
//! event, modifiers and cell to the bytes for the program.

use alacritty_terminal::term::TermMode;
use iced::keyboard::Modifiers;

/// A mouse button a program can see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    /// The button number of the protocol (0, 1, 2).
    fn code(self) -> u32 {
        match self {
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
        }
    }
}

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Press(Button),
    Release(Button),
    /// The pointer moved into another cell, with the button held (if any).
    Motion(Option<Button>),
    /// One notch of the wheel away from the user (up) or towards the user (down).
    Wheel {
        up: bool,
    },
    /// One notch sideways (a tilting wheel, a touchpad): to the left or to the right
    /// (buttons 6 and 7, codes 66 and 67).
    WheelSide {
        left: bool,
    },
}

/// Whether a program owns the mouse: it asked for mouse reports, Shift (the
/// usual way to get the terminal's own mouse handling back) is not held, the
/// view is not scrolled back (what the pointer shows is then not the screen
/// the program drew) and the program is still running (a mode that was left
/// behind must not swallow the clicks of an ended pane).
pub fn program_owns_mouse(
    mode: TermMode,
    shift: bool,
    display_offset: usize,
    running: bool,
) -> bool {
    running && !shift && display_offset == 0 && mode.intersects(TermMode::MOUSE_MODE)
}

/// The report for a pane that gained or lost the keyboard focus (mode 1004).
pub fn focus_report(mode: TermMode, focused: bool) -> Option<&'static [u8]> {
    mode.contains(TermMode::FOCUS_IN_OUT)
        .then_some(if focused { b"\x1b[I" } else { b"\x1b[O" })
}

/// The largest cell value of the classic encoding: 255 - 32.
const X10_MAX: usize = 223;
/// The largest cell value of the UTF-8 encoding (1005): 2047 - 32.
const UTF8_MAX: usize = 2015;

/// The bytes that report `event` at `column`/`row` (both counted from 1) to a
/// program, or `None` if the modes do not ask for it or the cell cannot be
/// expressed in the encoding in use:
/// * presses, releases and wheel notches with any mouse mode (1000, 1002, 1003),
/// * motion with a button held with 1002 and 1003, motion without one with 1003.
///
/// The encoding is SGR (`CSI < b ; x ; y M/m`) with 1006, otherwise the classic
/// `CSI M` followed by three bytes (`b + 32`, `x + 32`, `y + 32`), as UTF-8 with
/// 1005. Cells beyond the range of the classic encodings are not reported.
pub fn encode(
    mode: TermMode,
    event: Event,
    modifiers: Modifiers,
    column: usize,
    row: usize,
) -> Option<Vec<u8>> {
    if column == 0 || row == 0 || !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let report_motion = match event {
        Event::Motion(Some(_)) => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
        Event::Motion(None) => mode.contains(TermMode::MOUSE_MOTION),
        _ => true,
    };
    if !report_motion {
        return None;
    }

    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let (base, release) = match event {
        Event::Press(button) => (button.code(), false),
        // The classic encodings cannot say which button was released.
        Event::Release(button) => (if sgr { button.code() } else { 3 }, true),
        Event::Motion(Some(button)) => (32 + button.code(), false),
        Event::Motion(None) => (32 + 3, false),
        Event::Wheel { up } => (if up { 64 } else { 65 }, false),
        Event::WheelSide { left } => (if left { 66 } else { 67 }, false),
    };
    let code = base
        + 4 * u32::from(modifiers.shift())
        + 8 * u32::from(modifiers.alt())
        + 16 * u32::from(modifiers.control());

    if sgr {
        let last = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{column};{row}{last}").into_bytes());
    }
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let max = if utf8 { UTF8_MAX } else { X10_MAX };
    if column > max || row > max {
        return None;
    }
    let mut bytes = b"\x1b[M".to_vec();
    for value in [code as usize, column, row] {
        push_value(&mut bytes, value + 32, utf8);
    }
    Some(bytes)
}

/// One value of the classic encodings: a byte, or with 1005 a UTF-8 character.
fn push_value(bytes: &mut Vec<u8>, value: usize, utf8: bool) {
    if utf8 && value >= 0x80 {
        let c = char::from_u32(value as u32).unwrap_or(' ');
        let mut buffer = [0; 4];
        bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    } else {
        bytes.push(value.min(255) as u8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::empty();
    const CLICK: TermMode = TermMode::MOUSE_REPORT_CLICK;
    const DRAG: TermMode = TermMode::MOUSE_DRAG;
    const MOTION: TermMode = TermMode::MOUSE_MOTION;
    const SGR: TermMode = TermMode::SGR_MOUSE;

    fn send(
        mode: TermMode,
        event: Event,
        modifiers: Modifiers,
        column: usize,
        row: usize,
    ) -> Option<Vec<u8>> {
        encode(mode, event, modifiers, column, row)
    }

    #[test]
    fn nothing_without_a_mouse_mode() {
        for mode in [
            TermMode::empty(),
            SGR,
            TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL,
            TermMode::UTF8_MOUSE,
        ] {
            for event in [
                Event::Press(Button::Left),
                Event::Release(Button::Left),
                Event::Wheel { up: true },
            ] {
                assert_eq!(send(mode, event, NONE, 1, 1), None, "{mode:?} {event:?}");
            }
        }
    }

    #[test]
    fn classic_press_and_release() {
        // CSI M, button + 32, column + 32, row + 32.
        assert_eq!(
            send(CLICK, Event::Press(Button::Left), NONE, 1, 1),
            Some(vec![0x1b, b'[', b'M', 32, 33, 33])
        );
        assert_eq!(
            send(CLICK, Event::Press(Button::Middle), NONE, 5, 7),
            Some(vec![0x1b, b'[', b'M', 33, 37, 39])
        );
        assert_eq!(
            send(CLICK, Event::Press(Button::Right), NONE, 5, 7),
            Some(vec![0x1b, b'[', b'M', 34, 37, 39])
        );
        // Release: button 3 whichever button it was.
        for button in [Button::Left, Button::Middle, Button::Right] {
            assert_eq!(
                send(CLICK, Event::Release(button), NONE, 5, 7),
                Some(vec![0x1b, b'[', b'M', 35, 37, 39])
            );
        }
    }

    #[test]
    fn sgr_press_and_release() {
        assert_eq!(
            send(CLICK | SGR, Event::Press(Button::Left), NONE, 1, 1),
            Some(b"\x1b[<0;1;1M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, Event::Press(Button::Middle), NONE, 12, 3),
            Some(b"\x1b[<1;12;3M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, Event::Press(Button::Right), NONE, 12, 3),
            Some(b"\x1b[<2;12;3M".to_vec())
        );
        // The release keeps its button and ends with a lower case m.
        assert_eq!(
            send(CLICK | SGR, Event::Release(Button::Left), NONE, 12, 3),
            Some(b"\x1b[<0;12;3m".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, Event::Release(Button::Right), NONE, 12, 3),
            Some(b"\x1b[<2;12;3m".to_vec())
        );
    }

    #[test]
    fn every_mouse_mode_reports_clicks_and_wheel() {
        for mode in [CLICK, DRAG, MOTION] {
            assert!(send(mode, Event::Press(Button::Left), NONE, 3, 3).is_some());
            assert!(send(mode, Event::Release(Button::Left), NONE, 3, 3).is_some());
            assert!(send(mode, Event::Wheel { up: false }, NONE, 3, 3).is_some());
        }
    }

    #[test]
    fn wheel_buttons() {
        assert_eq!(
            send(CLICK | SGR, Event::Wheel { up: true }, NONE, 5, 7),
            Some(b"\x1b[<64;5;7M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, Event::Wheel { up: false }, NONE, 5, 7),
            Some(b"\x1b[<65;5;7M".to_vec())
        );
        assert_eq!(
            send(CLICK, Event::Wheel { up: true }, NONE, 5, 7),
            Some(vec![0x1b, b'[', b'M', 96, 37, 39])
        );
        assert_eq!(
            send(CLICK, Event::Wheel { up: false }, NONE, 5, 7),
            Some(vec![0x1b, b'[', b'M', 97, 37, 39])
        );
    }

    #[test]
    fn sideways_wheel_buttons() {
        assert_eq!(
            send(CLICK | SGR, Event::WheelSide { left: true }, NONE, 5, 7),
            Some(b"\x1b[<66;5;7M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, Event::WheelSide { left: false }, NONE, 5, 7),
            Some(b"\x1b[<67;5;7M".to_vec())
        );
        assert_eq!(
            send(CLICK, Event::WheelSide { left: true }, NONE, 5, 7),
            Some(vec![0x1b, b'[', b'M', 98, 37, 39])
        );
        assert_eq!(
            send(
                CLICK | SGR,
                Event::WheelSide { left: false },
                Modifiers::SHIFT | Modifiers::CTRL,
                1,
                1
            ),
            Some(b"\x1b[<87;1;1M".to_vec())
        );
        assert_eq!(
            send(
                TermMode::empty(),
                Event::WheelSide { left: true },
                NONE,
                1,
                1
            ),
            None
        );
    }

    #[test]
    fn drag_motion_needs_mode_1002_or_1003() {
        let drag = Event::Motion(Some(Button::Left));
        assert_eq!(send(CLICK | SGR, drag, NONE, 4, 5), None);
        // Motion adds 32 to the button.
        assert_eq!(
            send(DRAG | SGR, drag, NONE, 4, 5),
            Some(b"\x1b[<32;4;5M".to_vec())
        );
        assert_eq!(
            send(MOTION | SGR, drag, NONE, 4, 5),
            Some(b"\x1b[<32;4;5M".to_vec())
        );
        assert_eq!(
            send(DRAG | SGR, Event::Motion(Some(Button::Middle)), NONE, 4, 5),
            Some(b"\x1b[<33;4;5M".to_vec())
        );
        assert_eq!(
            send(DRAG | SGR, Event::Motion(Some(Button::Right)), NONE, 4, 5),
            Some(b"\x1b[<34;4;5M".to_vec())
        );
        assert_eq!(
            send(DRAG, drag, NONE, 4, 5),
            Some(vec![0x1b, b'[', b'M', 64, 36, 37])
        );
    }

    #[test]
    fn plain_motion_needs_mode_1003() {
        let moved = Event::Motion(None);
        assert_eq!(send(CLICK | SGR, moved, NONE, 4, 5), None);
        assert_eq!(send(DRAG | SGR, moved, NONE, 4, 5), None);
        // No button: 3 + 32.
        assert_eq!(
            send(MOTION | SGR, moved, NONE, 4, 5),
            Some(b"\x1b[<35;4;5M".to_vec())
        );
        assert_eq!(
            send(MOTION, moved, NONE, 4, 5),
            Some(vec![0x1b, b'[', b'M', 67, 36, 37])
        );
    }

    #[test]
    fn modifiers_add_to_the_button() {
        let press = Event::Press(Button::Left);
        assert_eq!(
            send(CLICK | SGR, press, Modifiers::SHIFT, 1, 1),
            Some(b"\x1b[<4;1;1M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, press, Modifiers::ALT, 1, 1),
            Some(b"\x1b[<8;1;1M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, press, Modifiers::CTRL, 1, 1),
            Some(b"\x1b[<16;1;1M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, press, Modifiers::all(), 1, 1),
            Some(b"\x1b[<28;1;1M".to_vec())
        );
        assert_eq!(
            send(
                CLICK | SGR,
                Event::Release(Button::Right),
                Modifiers::CTRL,
                1,
                1
            ),
            Some(b"\x1b[<18;1;1m".to_vec())
        );
        assert_eq!(
            send(
                DRAG | SGR,
                Event::Motion(Some(Button::Left)),
                Modifiers::ALT,
                1,
                1
            ),
            Some(b"\x1b[<40;1;1M".to_vec())
        );
        assert_eq!(
            send(
                CLICK | SGR,
                Event::Wheel { up: true },
                Modifiers::CTRL,
                1,
                1
            ),
            Some(b"\x1b[<80;1;1M".to_vec())
        );
        // Classic: the modifiers are in the button byte as well.
        assert_eq!(
            send(CLICK, press, Modifiers::CTRL, 1, 1),
            Some(vec![0x1b, b'[', b'M', 32 + 16, 33, 33])
        );
        assert_eq!(
            send(CLICK, Event::Release(Button::Left), Modifiers::ALT, 1, 1),
            Some(vec![0x1b, b'[', b'M', 32 + 3 + 8, 33, 33])
        );
        // The logo key is not part of the protocol.
        assert_eq!(
            send(CLICK | SGR, press, Modifiers::LOGO, 1, 1),
            Some(b"\x1b[<0;1;1M".to_vec())
        );
    }

    #[test]
    fn classic_encoding_stops_at_column_223() {
        let press = Event::Press(Button::Left);
        assert_eq!(
            send(CLICK, press, NONE, 223, 223),
            Some(vec![0x1b, b'[', b'M', 32, 255, 255])
        );
        assert_eq!(send(CLICK, press, NONE, 224, 1), None);
        assert_eq!(send(CLICK, press, NONE, 1, 224), None);
        assert_eq!(
            send(CLICK, Event::Motion(Some(Button::Left)), NONE, 300, 1),
            None
        );
        assert_eq!(send(MOTION, Event::Wheel { up: true }, NONE, 1, 1000), None);
        // SGR has no limit.
        assert_eq!(
            send(CLICK | SGR, press, NONE, 224, 1000),
            Some(b"\x1b[<0;224;1000M".to_vec())
        );
        assert_eq!(
            send(CLICK | SGR, press, NONE, 5000, 5000),
            Some(b"\x1b[<0;5000;5000M".to_vec())
        );
    }

    #[test]
    fn utf8_encoding_reaches_further() {
        let mode = CLICK | TermMode::UTF8_MOUSE;
        let press = Event::Press(Button::Left);
        // Small values are single bytes, as in the classic encoding.
        assert_eq!(
            send(mode, press, NONE, 5, 7),
            Some(vec![0x1b, b'[', b'M', 32, 37, 39])
        );
        // 100 + 32 = 132 = U+0084: two bytes.
        assert_eq!(
            send(mode, press, NONE, 100, 1),
            Some(vec![0x1b, b'[', b'M', 32, 0xc2, 0x84, 33])
        );
        // 223 + 32 = 255 = U+00FF.
        assert_eq!(
            send(mode, press, NONE, 223, 1),
            Some(vec![0x1b, b'[', b'M', 32, 0xc3, 0xbf, 33])
        );
        assert_eq!(
            send(mode, press, NONE, 2015, 1).map(|b| b.len()),
            Some(3 + 1 + 2 + 1)
        );
        assert_eq!(send(mode, press, NONE, 2016, 1), None);
        // SGR wins when both are set.
        assert_eq!(
            send(mode | SGR, press, NONE, 100, 1),
            Some(b"\x1b[<0;100;1M".to_vec())
        );
    }

    #[test]
    fn focus_is_only_reported_when_asked_for() {
        assert_eq!(focus_report(TermMode::empty(), true), None);
        assert_eq!(focus_report(CLICK | SGR, false), None);
        assert_eq!(
            focus_report(TermMode::FOCUS_IN_OUT, true),
            Some(&b"\x1b[I"[..])
        );
        assert_eq!(
            focus_report(TermMode::FOCUS_IN_OUT | CLICK, false),
            Some(&b"\x1b[O"[..])
        );
    }

    #[test]
    fn cells_count_from_one() {
        assert_eq!(
            send(CLICK | SGR, Event::Press(Button::Left), NONE, 0, 1),
            None
        );
        assert_eq!(
            send(CLICK | SGR, Event::Press(Button::Left), NONE, 1, 0),
            None
        );
    }

    #[test]
    fn the_program_owns_the_mouse_only_in_mouse_mode_without_shift() {
        let owns = |mode, shift, offset, running| program_owns_mouse(mode, shift, offset, running);
        assert!(owns(CLICK, false, 0, true));
        assert!(owns(DRAG | SGR, false, 0, true));
        assert!(owns(MOTION, false, 0, true));
        // No mouse mode: the terminal keeps the mouse (also with other modes set).
        assert!(!owns(TermMode::empty(), false, 0, true));
        assert!(!owns(
            SGR | TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL,
            false,
            0,
            true
        ));
        // Shift gives the mouse back.
        assert!(!owns(CLICK | SGR, true, 0, true));
        // Scrolled back: what is shown is not the program's screen.
        assert!(!owns(CLICK | SGR, false, 12, true));
        // An ended pane keeps no mouse owner.
        assert!(!owns(CLICK | SGR, false, 0, false));
    }
}
