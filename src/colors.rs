// SPDX-License-Identifier: GPL-3.0-or-later
//! Farbpalette: ANSI-16, 6×6×6-Farbwürfel, Graustufen und Truecolor.

use alacritty_terminal::term::color::{Colors, COUNT};
use alacritty_terminal::vte::ansi::{Color, Rgb};
use iced::Color as Rgba;

// ── Terminal-Grundfarben (Patina-Schema, siehe assets/logo/LIESMICH.txt) ──

/// Standard-Textfarbe („Hell“ des Logos).
pub const FOREGROUND: Rgb = rgb(0xf4, 0xf0, 0xe8);
/// Terminal-Hintergrund („Dunkel“ des Logos).
pub const BACKGROUND: Rgb = rgb(0x14, 0x11, 0x10);
/// Blockcursor: Kupfer; der Text darunter wird in `BACKGROUND` gezeichnet.
pub const CURSOR: Rgb = COPPER;
/// Auswahl: dunkles, gedecktes Grünspan; ANSI-Farben bleiben darauf lesbar.
pub const SELECTION: Rgb = rgb(0x2a, 0x3d, 0x38);

// ── Oberfläche (Kopfleiste, Menüs, Suchleiste, Rahmen) ──

/// Grünspan-Akzent (Logo): aktiver Rahmen, aktiver Tab, Fokus.
pub const ACCENT: Rgb = rgb(0x4f, 0xa2, 0x8e);
/// Helles Grünspan für Hover und Hervorhebungen.
#[allow(dead_code)] // Wird von Kopfleiste, Menü und Suchleiste genutzt.
pub const ACCENT_LIGHT: Rgb = rgb(0x6f, 0xbf, 0xaa);
/// Sehr helles Grünspan, z. B. für Links.
#[allow(dead_code)] // Wird von Kopfleiste, Menü und Suchleiste genutzt.
pub const ACCENT_PALE: Rgb = rgb(0xa8, 0xd8, 0xc8);
/// Kupfer (Logo): Cursor, sekundärer Akzent.
pub const COPPER: Rgb = rgb(0xb8, 0x73, 0x33);
/// Hintergrund von Kopfleiste, Kontextmenü und Suchleiste (etwas heller als `BACKGROUND`).
#[allow(dead_code)] // Wird von Kopfleiste, Menü und Suchleiste genutzt.
pub const SURFACE: Rgb = rgb(0x1d, 0x18, 0x16);
/// Hover-Zustand auf `SURFACE`.
#[allow(dead_code)] // Wird von Kopfleiste, Menü und Suchleiste genutzt.
pub const SURFACE_HOVER: Rgb = rgb(0x2a, 0x1f, 0x1a);
/// Gedämpfter Text auf `SURFACE`, z. B. inaktive Tabs und Tastenkürzel im Menü.
#[allow(dead_code)] // Wird von Kopfleiste, Menü und Suchleiste genutzt.
pub const TEXT_MUTED: Rgb = rgb(0x9a, 0x8f, 0x86);
/// Dezenter Rahmen und Trenner inaktiver Panes.
pub const BORDER_INACTIVE: Rgb = rgb(0x33, 0x2a, 0x26);
/// Fehlerfarbe (entspricht ANSI-Rot).
pub const DANGER: Rgb = rgb(0xe0, 0x70, 0x5f);
/// Hintergrund des Update-Hinweises: dunkles Grünspan-Grau.
pub const BANNER: Rgb = rgb(0x1a, 0x26, 0x23);
/// Suchtreffer im Scrollback (Hintergrund; Text bleibt `FOREGROUND`).
#[allow(dead_code)] // Wird von der Suche genutzt.
pub const SEARCH_MATCH: Rgb = rgb(0x5a, 0x44, 0x24);
/// Aktueller Suchtreffer (Hintergrund; Text in `BACKGROUND` zeichnen).
#[allow(dead_code)] // Wird von der Suche genutzt.
pub const SEARCH_MATCH_ACTIVE: Rgb = COPPER;

/// Indizes in `Colors` (siehe alacritty_terminal); 256 und 267 sind der Vordergrund.
const INDEX_BACKGROUND: usize = 257;
const INDEX_CURSOR: usize = 258;
const INDEX_DIM_FIRST: usize = 259;
const INDEX_DIM_FOREGROUND: usize = 268;

const ANSI: [Rgb; 16] = [
    rgb(0x2a, 0x1f, 0x1a), // schwarz (Kachel)
    DANGER,                // rot
    rgb(0x86, 0xc2, 0x7a), // grün
    rgb(0xd9, 0xb5, 0x5a), // gelb
    rgb(0x6f, 0xa0, 0xd8), // blau
    rgb(0xc5, 0x8a, 0xb8), // magenta
    rgb(0x6f, 0xbf, 0xaa), // cyan (Grünspan)
    rgb(0xd8, 0xd2, 0xc6), // weiß
    rgb(0x7d, 0x71, 0x6a), // hell schwarz (Kommentarfarbe)
    rgb(0xf0, 0x89, 0x7a), // hell rot
    rgb(0xa3, 0xd9, 0x8f), // hell grün
    rgb(0xeb, 0xcb, 0x7a), // hell gelb
    rgb(0x8f, 0xb8, 0xea), // hell blau
    rgb(0xdd, 0xa6, 0xcf), // hell magenta
    rgb(0xa8, 0xd8, 0xc8), // hell cyan (helles Grünspan)
    rgb(0xf4, 0xf0, 0xe8), // hell weiß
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

    /// WCAG-Kontrastverhältnis zweier Farben.
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let lum = |c: Rgb| {
            let lin = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn ansi_colors_are_readable_on_background() {
        for i in (1..=7).chain(9..=15) {
            let ratio = contrast(ANSI[i], BACKGROUND);
            assert!(ratio >= 4.5, "ANSI {i}: Kontrast {ratio:.2} < 4.5");
        }
        let ratio = contrast(ANSI[8], BACKGROUND);
        assert!(ratio >= 3.0, "ANSI 8: Kontrast {ratio:.2} < 3.0");
        assert!(contrast(FOREGROUND, BACKGROUND) >= 7.0);
        assert!(contrast(TEXT_MUTED, SURFACE) >= 4.5);
        assert!(contrast(FOREGROUND, SURFACE) >= 7.0);
    }

    #[test]
    fn selection_and_search_keep_text_readable() {
        assert!(contrast(FOREGROUND, SELECTION) >= 7.0);
        for i in (1..=7).chain(9..=15) {
            let ratio = contrast(ANSI[i], SELECTION);
            assert!(ratio >= 3.0, "ANSI {i} auf Auswahl: Kontrast {ratio:.2} < 3.0");
        }
        assert!(contrast(FOREGROUND, SEARCH_MATCH) >= 4.5);
        assert!(contrast(BACKGROUND, SEARCH_MATCH_ACTIVE) >= 4.5);
        assert!(contrast(BACKGROUND, CURSOR) >= 4.5);
    }

    #[test]
    fn chromatic_colors_keep_their_hue() {
        // Grobe Farbtonprüfung: der dominante Kanal passt zum Namen.
        let hue = |c: Rgb| {
            let (r, g, b) = (f64::from(c.r), f64::from(c.g), f64::from(c.b));
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let d = max - min;
            let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
            h * 60.0
        };
        // (Index, Farbton von, bis) in Grad
        let ranges = [(1, 0.0, 20.0), (2, 90.0, 140.0), (3, 38.0, 60.0), (4, 200.0, 235.0), (5, 295.0, 335.0), (6, 150.0, 180.0)];
        for (i, lo, hi) in ranges {
            for idx in [i, i + 8] {
                let h = hue(ANSI[idx]);
                assert!(h >= lo && h <= hi, "ANSI {idx}: Farbton {h:.0}° außerhalb {lo}–{hi}°");
            }
        }
    }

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
