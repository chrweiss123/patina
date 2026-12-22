// SPDX-License-Identifier: GPL-3.0-or-later
//! Box-drawing and block characters (U+2500–U+259F) are drawn by hand so lines
//! run seamlessly across cell boundaries (font glyphs are shorter than the row).

use iced::widget::canvas::Frame;
use iced::{Color, Point, Size};

/// Arms per character U+2500..=U+257F in the order left, right, up, down.
/// 0 = no arm, 1 = thin, 2 = thick, 3 = double. All zeros = not drawn by hand
/// (diagonals).
const BOX_ARMS: [[u8; 4]; 128] = [
    [1, 1, 0, 0],
    [2, 2, 0, 0],
    [0, 0, 1, 1],
    [0, 0, 2, 2],
    [1, 1, 0, 0],
    [2, 2, 0, 0],
    [0, 0, 1, 1],
    [0, 0, 2, 2],
    [1, 1, 0, 0],
    [2, 2, 0, 0],
    [0, 0, 1, 1],
    [0, 0, 2, 2],
    [0, 1, 0, 1],
    [0, 2, 0, 1],
    [0, 1, 0, 2],
    [0, 2, 0, 2],
    [1, 0, 0, 1],
    [2, 0, 0, 1],
    [1, 0, 0, 2],
    [2, 0, 0, 2],
    [0, 1, 1, 0],
    [0, 2, 1, 0],
    [0, 1, 2, 0],
    [0, 2, 2, 0],
    [1, 0, 1, 0],
    [2, 0, 1, 0],
    [1, 0, 2, 0],
    [2, 0, 2, 0],
    [0, 1, 1, 1],
    [0, 2, 1, 1],
    [0, 1, 2, 1],
    [0, 1, 1, 2],
    [0, 1, 2, 2],
    [0, 2, 2, 1],
    [0, 2, 1, 2],
    [0, 2, 2, 2],
    [1, 0, 1, 1],
    [2, 0, 1, 1],
    [1, 0, 2, 1],
    [1, 0, 1, 2],
    [1, 0, 2, 2],
    [2, 0, 2, 1],
    [2, 0, 1, 2],
    [2, 0, 2, 2],
    [1, 1, 0, 1],
    [2, 1, 0, 1],
    [1, 2, 0, 1],
    [2, 2, 0, 1],
    [1, 1, 0, 2],
    [2, 1, 0, 2],
    [1, 2, 0, 2],
    [2, 2, 0, 2],
    [1, 1, 1, 0],
    [2, 1, 1, 0],
    [1, 2, 1, 0],
    [2, 2, 1, 0],
    [1, 1, 2, 0],
    [2, 1, 2, 0],
    [1, 2, 2, 0],
    [2, 2, 2, 0],
    [1, 1, 1, 1],
    [2, 1, 1, 1],
    [1, 2, 1, 1],
    [2, 2, 1, 1],
    [1, 1, 2, 1],
    [1, 1, 1, 2],
    [1, 1, 2, 2],
    [2, 1, 2, 1],
    [1, 2, 2, 1],
    [2, 1, 1, 2],
    [1, 2, 1, 2],
    [2, 2, 2, 1],
    [2, 2, 1, 2],
    [2, 1, 2, 2],
    [1, 2, 2, 2],
    [2, 2, 2, 2],
    [1, 1, 0, 0],
    [2, 2, 0, 0],
    [0, 0, 1, 1],
    [0, 0, 2, 2],
    [3, 3, 0, 0],
    [0, 0, 3, 3],
    [0, 3, 0, 1],
    [0, 1, 0, 3],
    [0, 3, 0, 3],
    [3, 0, 0, 1],
    [1, 0, 0, 3],
    [3, 0, 0, 3],
    [0, 3, 1, 0],
    [0, 1, 3, 0],
    [0, 3, 3, 0],
    [3, 0, 1, 0],
    [1, 0, 3, 0],
    [3, 0, 3, 0],
    [0, 3, 1, 1],
    [0, 1, 3, 3],
    [0, 3, 3, 3],
    [3, 0, 1, 1],
    [1, 0, 3, 3],
    [3, 0, 3, 3],
    [3, 3, 0, 1],
    [1, 1, 0, 3],
    [3, 3, 0, 3],
    [3, 3, 1, 0],
    [1, 1, 3, 0],
    [3, 3, 3, 0],
    [3, 3, 1, 1],
    [1, 1, 3, 3],
    [3, 3, 3, 3],
    [0, 1, 0, 1],
    [1, 0, 0, 1],
    [1, 0, 1, 0],
    [0, 1, 1, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [1, 0, 0, 0],
    [0, 0, 1, 0],
    [0, 1, 0, 0],
    [0, 0, 0, 1],
    [2, 0, 0, 0],
    [0, 0, 2, 0],
    [0, 2, 0, 0],
    [0, 0, 0, 2],
    [1, 2, 0, 0],
    [0, 0, 1, 2],
    [2, 1, 0, 0],
    [0, 0, 2, 1],
];

/// Draws `c` into the cell at (`x`, `y`) of size `w`×`h`.
/// Returns `false` if the character is not drawn by hand.
pub fn draw(frame: &mut Frame, c: char, x: f32, y: f32, w: f32, h: f32, color: Color) -> bool {
    match c {
        '\u{2500}'..='\u{257f}' => {
            draw_lines(frame, BOX_ARMS[c as usize - 0x2500], x, y, w, h, color)
        }
        '\u{2580}'..='\u{259f}' => draw_blocks(frame, c, x, y, w, h, color),
        _ => false,
    }
}

/// Fills a rectangle whose edges are rounded to whole pixels (sharp lines,
/// seamless transitions between cells).
fn rect(frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, color: Color) {
    let (x0, y0) = (x.round(), y.round());
    let (x1, y1) = ((x + w).round(), (y + h).round());
    frame.fill_rectangle(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0), color);
}

fn draw_lines(
    frame: &mut Frame,
    arms: [u8; 4],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: Color,
) -> bool {
    if arms == [0; 4] {
        return false;
    }
    let light = (h / 14.0).round().max(1.0);
    let thickness = |weight: u8| if weight == 2 { light * 2.0 } else { light };
    // Snap the center to whole pixels so lines stay sharp.
    let cx = (x + w / 2.0).round();
    let cy = (y + h / 2.0).round();
    let [left, right, up, down] = arms;
    // Thickness of the horizontal and vertical arms; determines how far arms extend past the center.
    let span =
        |a: u8, b: u8| thickness(a).max(thickness(b)) * if a == 3 || b == 3 { 3.0 } else { 1.0 };
    let horizontal = span(left, right);
    let vertical = span(up, down);

    // One arm: `lanes` are the center-line offsets (single: 0, double: ±thickness).
    let lanes = |weight: u8| -> Vec<f32> {
        if weight == 3 {
            vec![-light, light]
        } else {
            vec![0.0]
        }
    };
    for (i, weight) in arms.into_iter().enumerate() {
        if weight == 0 {
            continue;
        }
        let t = thickness(weight);
        for offset in lanes(weight) {
            match i {
                // left: from the cell edge past the center
                0 => rect(
                    frame,
                    x,
                    cy + offset - t / 2.0,
                    cx - x + vertical / 2.0,
                    t,
                    color,
                ),
                1 => rect(
                    frame,
                    cx - vertical / 2.0,
                    cy + offset - t / 2.0,
                    x + w - cx + vertical / 2.0,
                    t,
                    color,
                ),
                2 => rect(
                    frame,
                    cx + offset - t / 2.0,
                    y,
                    t,
                    cy - y + horizontal / 2.0,
                    color,
                ),
                _ => rect(
                    frame,
                    cx + offset - t / 2.0,
                    cy - horizontal / 2.0,
                    t,
                    y + h - cy + horizontal / 2.0,
                    color,
                ),
            }
        }
    }
    true
}

fn draw_blocks(frame: &mut Frame, c: char, x: f32, y: f32, w: f32, h: f32, color: Color) -> bool {
    // Fractions (left, top, width, height) of the cell.
    let part = |l: f32, t: f32, pw: f32, ph: f32| (l, t, pw, ph);
    let quadrant = |ul: bool, ur: bool, ll: bool, lr: bool| {
        let mut parts = Vec::new();
        if ul {
            parts.push(part(0.0, 0.0, 0.5, 0.5));
        }
        if ur {
            parts.push(part(0.5, 0.0, 0.5, 0.5));
        }
        if ll {
            parts.push(part(0.0, 0.5, 0.5, 0.5));
        }
        if lr {
            parts.push(part(0.5, 0.5, 0.5, 0.5));
        }
        parts
    };
    let n = c as u32;
    let (parts, alpha) = match n {
        0x2580 => (vec![part(0.0, 0.0, 1.0, 0.5)], 1.0),
        0x2581..=0x2588 => {
            let f = (n - 0x2580) as f32 / 8.0;
            (vec![part(0.0, 1.0 - f, 1.0, f)], 1.0)
        }
        0x2589..=0x258f => {
            let f = (0x2590 - n) as f32 / 8.0;
            (vec![part(0.0, 0.0, f, 1.0)], 1.0)
        }
        0x2590 => (vec![part(0.5, 0.0, 0.5, 1.0)], 1.0),
        0x2591 => (vec![part(0.0, 0.0, 1.0, 1.0)], 0.25),
        0x2592 => (vec![part(0.0, 0.0, 1.0, 1.0)], 0.5),
        0x2593 => (vec![part(0.0, 0.0, 1.0, 1.0)], 0.75),
        0x2594 => (vec![part(0.0, 0.0, 1.0, 0.125)], 1.0),
        0x2595 => (vec![part(0.875, 0.0, 0.125, 1.0)], 1.0),
        0x2596 => (quadrant(false, false, true, false), 1.0),
        0x2597 => (quadrant(false, false, false, true), 1.0),
        0x2598 => (quadrant(true, false, false, false), 1.0),
        0x2599 => (quadrant(true, false, true, true), 1.0),
        0x259a => (quadrant(true, false, false, true), 1.0),
        0x259b => (quadrant(true, true, true, false), 1.0),
        0x259c => (quadrant(true, true, false, true), 1.0),
        0x259d => (quadrant(false, true, false, false), 1.0),
        0x259e => (quadrant(false, true, true, false), 1.0),
        _ => (quadrant(false, true, true, true), 1.0), // 0x259f
    };
    let color = Color {
        a: color.a * alpha,
        ..color
    };
    for (l, t, pw, ph) in parts {
        rect(frame, x + l * w, y + t * h, pw * w, ph * h, color);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arms(c: char) -> [u8; 4] {
        BOX_ARMS[c as usize - 0x2500]
    }

    #[test]
    fn table_matches_unicode_names() {
        assert_eq!(arms('─'), [1, 1, 0, 0]);
        assert_eq!(arms('│'), [0, 0, 1, 1]);
        assert_eq!(arms('┌'), [0, 1, 0, 1]);
        assert_eq!(arms('┘'), [1, 0, 1, 0]);
        assert_eq!(arms('╋'), [2, 2, 2, 2]);
        assert_eq!(arms('═'), [3, 3, 0, 0]);
        assert_eq!(arms('╔'), [0, 3, 0, 3]);
        assert_eq!(arms('╭'), [0, 1, 0, 1]);
        assert_eq!(arms('╿'), [0, 0, 2, 1]);
        assert_eq!(arms('╲'), [0; 4]);
    }
}
