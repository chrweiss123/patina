// SPDX-License-Identifier: GPL-3.0-or-later
//! Design tokens: colours, spacing, radii, type, light and dark.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Dark or light. The dark set is read off the mockups (`patina-mockups/*.png`); the light set
/// keeps the hues and the roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mode {
    Dark,
    Light,
}

/// An sRGB colour with alpha. Every token is opaque (`a == 255`); `a` is there for the GUI's
/// own overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    /// `0xRRGGBB`, opaque.
    pub const fn hex(rgb: u32) -> Rgba {
        Rgba {
            r: (rgb >> 16) as u8,
            g: (rgb >> 8) as u8,
            b: rgb as u8,
            a: 255,
        }
    }

    /// `0xRRGGBB` (alpha is dropped): for code that holds colours as numbers.
    pub const fn rgb(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// `#rrggbb`, or `#rrggbbaa` when not opaque.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// WCAG relative luminance (alpha is ignored).
    pub fn luminance(self) -> f32 {
        fn lin(c: u8) -> f32 {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG contrast ratio, 1.0 to 21.0, the same both ways round.
    pub fn contrast(self, other: Rgba) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

macro_rules! color_tokens {
    ($($name:ident),+ $(,)?) => {
        /// Every field is also reachable by name through [`Tokens::color_named`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub struct ColorTokens { $(pub $name: Rgba,)+ }

        impl ColorTokens {
            /// All names, in field order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),+];

            pub fn named(&self, name: &str) -> Option<Rgba> {
                match name { $(stringify!($name) => Some(self.$name),)+ _ => None }
            }
        }
    };
}

color_tokens! {
    // Chrome. `pane` is the terminal pane body, `pane_header` its header/footer strip,
    // `selected` a picked row or tab.
    bg, surface, surface_raised, pane, pane_header, selected, border, border_strong,
    text, text_muted, accent, on_accent,
    // Dimming layer behind an overlay and the colour of drop shadows (the GUI sets the alpha).
    scrim, shadow,
    // Status and severity colours (mockup 1: Notfall purple, Alarm red, Kritisch orange,
    // Fehler yellow, Warnung info blue), each with a fill and the text colour on that fill.
    success, info, yellow, orange, red, purple,
    accent_bg, accent_text, success_bg, success_text, info_bg, info_text,
    yellow_bg, yellow_text, orange_bg, orange_text, red_bg, red_text, purple_bg, purple_text,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub xxs: f32,
    pub xs: f32,
    pub s: f32,
    pub m: f32,
    pub l: f32,
    pub xl: f32,
    pub xxl: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Radius {
    pub s: f32,
    pub m: f32,
    pub l: f32,
    /// Panes, cards and dialogs.
    pub xl: f32,
    pub pill: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Font {
    pub ui_size: f32,
    pub small: f32,
    pub mono_size: f32,
    /// Factor of the size.
    pub line_height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub mode: Mode,
    pub color: ColorTokens,
    pub space: Space,
    pub radius: Radius,
    pub font: Font,
}

const SPACE: Space = Space {
    xxs: 2.0,
    xs: 4.0,
    s: 6.0,
    m: 10.0,
    l: 14.0,
    xl: 20.0,
    xxl: 28.0,
};
const RADIUS: Radius = Radius {
    s: 4.0,
    m: 6.0,
    l: 8.0,
    xl: 12.0,
    pill: 999.0,
};
const FONT: Font = Font {
    ui_size: 12.0,
    small: 11.0,
    mono_size: 13.0,
    line_height: 1.4,
};

impl Tokens {
    pub const fn dark() -> Self {
        const fn c(rgb: u32) -> Rgba {
            Rgba::hex(rgb)
        }
        Tokens {
            mode: Mode::Dark,
            color: ColorTokens {
                bg: c(0x0b1220),
                surface: c(0x0f1829),
                surface_raised: c(0x15203a),
                pane: c(0x0d1526),
                pane_header: c(0x111b2e),
                selected: c(0x1b2a47),
                border: c(0x1e2a44),
                border_strong: c(0x26365a),
                text: c(0xd7deea),
                text_muted: c(0x8b97ae),
                accent: c(0x6ea0ff),
                on_accent: c(0x0b1220),
                scrim: c(0x040810),
                shadow: c(0x000000),
                success: c(0x4fc3a1),
                info: c(0x4c8dff),
                yellow: c(0xe9c64a),
                orange: c(0xf28c3a),
                red: c(0xef4d55),
                purple: c(0xa970ff),
                accent_bg: c(0x172a4a),
                accent_text: c(0xb9d0ff),
                success_bg: c(0x12302a),
                success_text: c(0x9fe3cf),
                info_bg: c(0x172a4a),
                info_text: c(0xb9d0ff),
                yellow_bg: c(0x352e12),
                yellow_text: c(0xf5e09a),
                orange_bg: c(0x3a2614),
                orange_text: c(0xffc49a),
                red_bg: c(0x3a1c1f),
                red_text: c(0xffb3b7),
                purple_bg: c(0x2a2140),
                purple_text: c(0xd4b8ff),
            },
            space: SPACE,
            radius: RADIUS,
            font: FONT,
        }
    }

    pub const fn light() -> Self {
        const fn c(rgb: u32) -> Rgba {
            Rgba::hex(rgb)
        }
        Tokens {
            mode: Mode::Light,
            color: ColorTokens {
                bg: c(0xf3f6fb),
                surface: c(0xffffff),
                surface_raised: c(0xeaeff8),
                pane: c(0xfbfcfe),
                pane_header: c(0xeef2f9),
                selected: c(0xdce6f7),
                border: c(0xd3dbe9),
                border_strong: c(0xb4c0d6),
                text: c(0x16202f),
                text_muted: c(0x4d5b75),
                accent: c(0x2556c8),
                on_accent: c(0xffffff),
                scrim: c(0x101a2c),
                shadow: c(0x000000),
                success: c(0x17795c),
                info: c(0x2a5fc4),
                yellow: c(0x8a6700),
                orange: c(0xb45309),
                red: c(0xc5262f),
                purple: c(0x7637c7),
                accent_bg: c(0xdce8ff),
                accent_text: c(0x173f96),
                success_bg: c(0xd6f2e9),
                success_text: c(0x0d5a43),
                info_bg: c(0xdce8ff),
                info_text: c(0x173f96),
                yellow_bg: c(0xfbefc2),
                yellow_text: c(0x5f4700),
                orange_bg: c(0xfde3cc),
                orange_text: c(0x7a3504),
                red_bg: c(0xfbdcde),
                red_text: c(0x8c1219),
                purple_bg: c(0xeadcfb),
                purple_text: c(0x4d1f8f),
            },
            space: SPACE,
            radius: RADIUS,
            font: FONT,
        }
    }

    pub const fn for_mode(mode: Mode) -> Self {
        match mode {
            Mode::Dark => Self::dark(),
            Mode::Light => Self::light(),
        }
    }

    /// What plugins use: `"accent"`, `"red_bg"`, ... Unknown names give `None`; a plugin can
    /// never give RGB.
    pub fn color_named(&self, name: &str) -> Option<Rgba> {
        self.color.named(name)
    }

    /// `"xxs"`, `"xs"`, `"s"`, `"m"`, `"l"`, `"xl"`, `"xxl"`.
    pub fn space_named(&self, name: &str) -> Option<f32> {
        let s = &self.space;
        Some(match name {
            "xxs" => s.xxs,
            "xs" => s.xs,
            "s" => s.s,
            "m" => s.m,
            "l" => s.l,
            "xl" => s.xl,
            "xxl" => s.xxl,
            _ => return None,
        })
    }

    /// `"s"`, `"m"`, `"l"`, `"xl"`, `"pill"`.
    pub fn radius_named(&self, name: &str) -> Option<f32> {
        let r = &self.radius;
        Some(match name {
            "s" => r.s,
            "m" => r.m,
            "l" => r.l,
            "xl" => r.xl,
            "pill" => r.pill,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn both() -> [Tokens; 2] {
        [Tokens::dark(), Tokens::light()]
    }

    #[test]
    fn dark_matches_the_mockups() {
        let c = Tokens::dark().color;
        assert_eq!(c.bg.to_hex(), "#0b1220");
        assert_eq!(c.border.to_hex(), "#1e2a44");
        assert_eq!(c.text.to_hex(), "#d7deea");
        assert_eq!(c.accent.to_hex(), "#6ea0ff");
        assert_eq!(c.success.to_hex(), "#4fc3a1");
        assert_eq!(c.red_bg.to_hex(), "#3a1c1f");
    }

    #[test]
    fn text_is_readable() {
        for t in both() {
            let c = t.color;
            for ground in [c.bg, c.surface, c.surface_raised, c.pane, c.pane_header] {
                assert!(c.text.contrast(ground) >= 4.5, "{:?} text", t.mode);
                assert!(c.text_muted.contrast(ground) >= 3.0, "{:?} muted", t.mode);
            }
            assert!(
                c.text_muted.contrast(c.bg) >= 4.5,
                "{:?} muted on bg",
                t.mode
            );
            assert!(c.on_accent.contrast(c.accent) >= 4.5, "{:?} accent", t.mode);
            assert!(c.text.contrast(c.selected) >= 4.5, "{:?} selected", t.mode);
        }
    }

    #[test]
    fn fills_and_marks_are_readable() {
        for t in both() {
            let c = t.color;
            for (name, fg, bg) in [
                ("accent", c.accent_text, c.accent_bg),
                ("success", c.success_text, c.success_bg),
                ("info", c.info_text, c.info_bg),
                ("yellow", c.yellow_text, c.yellow_bg),
                ("orange", c.orange_text, c.orange_bg),
                ("red", c.red_text, c.red_bg),
                ("purple", c.purple_text, c.purple_bg),
            ] {
                assert!(
                    fg.contrast(bg) >= 4.5,
                    "{:?} {name}_text on {name}_bg",
                    t.mode
                );
            }
            // The solid colours are dots and bars on the surfaces: not text, but visible.
            for (name, solid) in [
                ("accent", c.accent),
                ("success", c.success),
                ("info", c.info),
                ("yellow", c.yellow),
                ("orange", c.orange),
                ("red", c.red),
                ("purple", c.purple),
            ] {
                assert!(solid.contrast(c.bg) >= 3.0, "{:?} {name} on bg", t.mode);
                assert!(
                    solid.contrast(c.surface_raised) >= 3.0,
                    "{:?} {name} raised",
                    t.mode
                );
            }
        }
    }

    #[test]
    fn every_name_resolves_and_is_opaque() {
        for t in both() {
            assert_eq!(ColorTokens::NAMES.len(), 34);
            for name in ColorTokens::NAMES {
                let col = t.color_named(name).unwrap_or_else(|| panic!("{name}"));
                assert_eq!(col.a, 255, "{name}");
            }
        }
        let t = Tokens::dark();
        assert_eq!(t.color_named("red_bg"), Some(t.color.red_bg));
        assert_eq!(t.color_named("RED"), None);
        assert_eq!(t.color_named("#ff0000"), None);
        assert_eq!(t.color_named(""), None);
        assert_eq!(t.space_named("m"), Some(10.0));
        assert_eq!(t.space_named("xxxl"), None);
        assert_eq!(t.radius_named("pill"), Some(999.0));
    }

    #[test]
    fn the_modes_differ_and_names_are_unique() {
        let (d, l) = (Tokens::dark(), Tokens::light());
        assert_ne!(d.color.bg, l.color.bg);
        assert!(d.color.bg.luminance() < d.color.text.luminance());
        assert!(l.color.bg.luminance() > l.color.text.luminance());
        let mut names = ColorTokens::NAMES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ColorTokens::NAMES.len());
        assert_eq!(Tokens::for_mode(Mode::Light), l);
        assert_eq!(Tokens::dark().color.pane.rgb(), 0x0d1526);
    }

    #[test]
    fn contrast_and_hex_basics() {
        let (w, b) = (Rgba::hex(0xffffff), Rgba::hex(0));
        assert!((w.contrast(b) - 21.0).abs() < 0.01);
        assert_eq!(w.contrast(b), b.contrast(w));
        assert!((w.contrast(w) - 1.0).abs() < 1e-6);
        assert_eq!(Rgba { a: 0x80, ..w }.to_hex(), "#ffffff80");
    }

    #[test]
    fn serde_round_trip() {
        for t in both() {
            let j = serde_json::to_string(&t).unwrap();
            assert_eq!(serde_json::from_str::<Tokens>(&j).unwrap(), t);
        }
    }
}
