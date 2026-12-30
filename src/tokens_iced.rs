// SPDX-License-Identifier: GPL-3.0-or-later
//! The one place where design tokens (`patina-tokens`) become iced values: colours, radii,
//! spacing and type sizes. Everything else in the chrome asks `theme` (which is built from
//! these) or this module; a colour that is not a token is added to `patina-tokens`.

use iced::Color;
use patina_tokens::{Mode, Radius, Rgba, Space, Tokens};

use crate::colors;

/// The sizes and radii do not depend on the mode.
pub const SPACE: Space = Tokens::dark().space;
pub const RADIUS: Radius = Tokens::dark().radius;
pub const FONT: patina_tokens::Font = Tokens::dark().font;

static DARK: Tokens = Tokens::dark();
static LIGHT: Tokens = Tokens::light();

/// The tokens of a mode.
pub fn for_mode(mode: Mode) -> &'static Tokens {
    match mode {
        Mode::Dark => &DARK,
        Mode::Light => &LIGHT,
    }
}

/// The app-wide tokens: light or dark as the active colour scheme is (the "system" setting
/// has already been resolved to Patina Dark or Light by the time a view is built).
pub fn tokens() -> &'static Tokens {
    for_mode(mode_of(colors::scheme().light()))
}

pub const fn mode_of(light: bool) -> Mode {
    if light {
        Mode::Light
    } else {
        Mode::Dark
    }
}

pub const fn color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a as f32 / 255.0)
}

/// `c` with the given opacity (for overlays).
pub const fn with_alpha(c: Rgba, a: f32) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, a)
}

/// `a` to `b` by `t` (0.0 to 1.0), opaque.
pub const fn mix(a: Rgba, b: Rgba, t: f32) -> Color {
    const fn ch(a: u8, b: u8, t: f32) -> u8 {
        (a as f32 * (1.0 - t) + b as f32 * t + 0.5) as u8
    }
    Color::from_rgb8(ch(a.r, b.r, t), ch(a.g, b.g, t), ch(a.b, b.b, t))
}

/// The colour family of a chip, badge or tile: the neutral one, the accent, and the status and
/// severity colours of the mockups (success green, info blue, yellow, orange, red, purple).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Info,
    Yellow,
    Orange,
    Red,
    Purple,
}

#[cfg(test)]
impl Tone {
    pub const ALL: [Tone; 8] = [
        Tone::Neutral,
        Tone::Accent,
        Tone::Success,
        Tone::Info,
        Tone::Yellow,
        Tone::Orange,
        Tone::Red,
        Tone::Purple,
    ];
}

/// Fill, text and solid (dot, bar) colour of a tone.
pub fn tone_rgba(t: &Tokens, tone: Tone) -> (Rgba, Rgba, Rgba) {
    let c = &t.color;
    match tone {
        Tone::Neutral => (c.surface_raised, c.text, c.text_muted),
        Tone::Accent => (c.accent_bg, c.accent_text, c.accent),
        Tone::Success => (c.success_bg, c.success_text, c.success),
        Tone::Info => (c.info_bg, c.info_text, c.info),
        Tone::Yellow => (c.yellow_bg, c.yellow_text, c.yellow),
        Tone::Orange => (c.orange_bg, c.orange_text, c.orange),
        Tone::Red => (c.red_bg, c.red_text, c.red),
        Tone::Purple => (c.purple_bg, c.purple_text, c.purple),
    }
}

/// Fill and text colour of a tone.
pub fn tone(t: &Tokens, tone: Tone) -> (Color, Color) {
    let (bg, fg, _) = tone_rgba(t, tone);
    (color(bg), color(fg))
}

/// The tone of the active tokens (what badges and chips outside the shell use).
pub fn tone_now(tone: Tone) -> (Color, Color) {
    self::tone(tokens(), tone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_convert_exactly() {
        let c = Tokens::dark().color.accent;
        assert_eq!(color(c), Color::from_rgb8(0x6e, 0xa0, 0xff));
        assert_eq!(with_alpha(c, 0.5).a, 0.5);
        let m = mix(Rgba::hex(0x000000), Rgba::hex(0xffffff), 0.5);
        assert_eq!(m, Color::from_rgb8(128, 128, 128));
    }

    #[test]
    fn the_scheme_picks_the_mode() {
        colors::set_scheme(colors::Scheme::PatinaLight);
        assert_eq!(tokens().mode, Mode::Light);
        colors::set_scheme(colors::Scheme::PatinaDark);
        assert_eq!(tokens().mode, Mode::Dark);
    }

    #[test]
    fn every_tone_is_readable_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            for tone in Tone::ALL {
                let (bg, fg, solid) = tone_rgba(for_mode(mode), tone);
                assert!(fg.contrast(bg) >= 4.5, "{mode:?} {tone:?}");
                let ground = for_mode(mode).color.pane;
                assert!(solid.contrast(ground) >= 3.0, "{mode:?} {tone:?} solid");
            }
        }
    }
}
