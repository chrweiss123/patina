// SPDX-License-Identifier: GPL-3.0-or-later
//! Farbpalette: ANSI-16, 6×6×6-Farbwürfel, Graustufen und Truecolor.

use alacritty_terminal::term::color::{Colors, COUNT};
use alacritty_terminal::vte::ansi::{Color, Rgb};
use iced::Color as Rgba;

pub const FOREGROUND: Rgb = rgb(0xd8, 0xd8, 0xd8);
pub const BACKGROUND: Rgb = rgb(0x1c, 0x1c, 0x1e);
pub const CURSOR: Rgb = rgb(0xe8, 0xe8, 0xe8);
pub const SELECTION: Rgb = rgb(0x3d, 0x5a, 0x80);

/// Indizes in `Colors` (siehe alacritty_terminal); 256 und 267 sind der Vordergrund.
const INDEX_BACKGROUND: usize = 257;
const INDEX_CURSOR: usize = 258;
const INDEX_DIM_FIRST: usize = 259;
const INDEX_DIM_FOREGROUND: usize = 268;

const ANSI: [Rgb; 16] = [
    rgb(0x1c, 0x1c, 0x1e), // schwarz
    rgb(0xcc, 0x55, 0x55), // rot
    rgb(0x7a, 0xb6, 0x4a), // grün
    rgb(0xd7, 0xaf, 0x4f), // gelb
    rgb(0x5f, 0x8f, 0xd7), // blau
    rgb(0xb0, 0x7a, 0xc8), // magenta
    rgb(0x4f, 0xb5, 0xb5), // cyan
    rgb(0xc8, 0xc8, 0xc8), // weiß
    rgb(0x6c, 0x6c, 0x70), // hell schwarz
    rgb(0xff, 0x6e, 0x6e), // hell rot
    rgb(0x9c, 0xe0, 0x68), // hell grün
    rgb(0xff, 0xd7, 0x6a), // hell gelb
    rgb(0x7f, 0xaf, 0xff), // hell blau
    rgb(0xd0, 0x9c, 0xe8), // hell magenta
    rgb(0x6f, 0xd8, 0xd8), // hell cyan
    rgb(0xff, 0xff, 0xff), // hell weiß
];

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

/// Wandelt eine Terminal-Farbe in einen iced-Farbwert.
pub fn to_iced(color: Rgb) -> Rgba {
    Rgba::from_rgb8(color.r, color.g, color.b)
}

/// Gedimmte Variante (2/3 Helligkeit), z. B. für das Attribut „dim“.
pub fn dimmed(color: Rgb) -> Rgb {
    let f = |v: u8| (u16::from(v) * 2 / 3) as u8;
    rgb(f(color.r), f(color.g), f(color.b))
}

/// Farbe zu einem Palettenindex (0..269). Von Programmen per OSC 4/10/11
/// gesetzte Werte in `overrides` haben Vorrang.
pub fn rgb_for_index(index: usize, overrides: &Colors) -> Rgb {
    if index < COUNT {
        if let Some(color) = overrides[index] {
            return color;
        }
    }
    match index {
        0..=15 => ANSI[index],
        16..=231 => {
            // Farbwürfel: Stufen 0, 95, 135, 175, 215, 255
            let n = index - 16;
            let level = |v: usize| if v == 0 { 0 } else { (55 + 40 * v) as u8 };
            rgb(level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        232..=255 => {
            let v = (8 + 10 * (index - 232)) as u8;
            rgb(v, v, v)
        }
        INDEX_BACKGROUND => BACKGROUND,
        INDEX_CURSOR => CURSOR,
        INDEX_DIM_FIRST..=266 => dimmed(ANSI[index - INDEX_DIM_FIRST]),
        INDEX_DIM_FOREGROUND => dimmed(FOREGROUND),
        // Vordergrund (256, 267) und alles Unbekannte
        _ => FOREGROUND,
    }
}

/// Löst eine Zellfarbe (benannt, indiziert oder Truecolor) auf.
pub fn resolve(color: Color, overrides: &Colors) -> Rgb {
    match color {
        Color::Spec(rgb) => rgb,
        Color::Named(named) => rgb_for_index(named as usize, overrides),
        Color::Indexed(index) => rgb_for_index(usize::from(index), overrides),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::vte::ansi::NamedColor;

    #[test]
    fn cube_and_gray_ramp() {
        let none = Colors::default();
        assert_eq!(rgb_for_index(16, &none), rgb(0, 0, 0));
        assert_eq!(rgb_for_index(231, &none), rgb(255, 255, 255));
        assert_eq!(rgb_for_index(196, &none), rgb(255, 0, 0));
        assert_eq!(rgb_for_index(232, &none), rgb(8, 8, 8));
        assert_eq!(rgb_for_index(255, &none), rgb(238, 238, 238));
    }

    #[test]
    fn truecolor_and_overrides() {
        let mut colors = Colors::default();
        assert_eq!(resolve(Color::Spec(rgb(1, 2, 3)), &colors), rgb(1, 2, 3));
        colors[NamedColor::Red] = Some(rgb(9, 9, 9));
        assert_eq!(resolve(Color::Named(NamedColor::Red), &colors), rgb(9, 9, 9));
    }
}
