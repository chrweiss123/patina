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
#[allow(
    dead_code,
    reason = "the shell chips of the dock points use every tone"
)]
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

    /// Files that may hold colour literals, and why. Everything else in `src/` takes its colours
    /// from `theme` (built from the tokens) or this module.
    const RAW_COLOURS_ALLOWED: &[(&str, &str)] = &[
        ("colors.rs", "the terminal palettes of the colour schemes"),
        (
            "schemes.rs",
            "the colour schemes: terminal palettes and the chrome of the other built-in schemes",
        ),
        (
            "themefile.rs",
            "parses the colours of the user's theme files",
        ),
        (
            "accent.rs",
            "reads the user's accent hex and picks black or white text on it by contrast",
        ),
        (
            "theme_editor.rs",
            "black under a translucent window color, to flatten it like the interface does",
        ),
        ("tokens_iced.rs", "the converter and its tests"),
        (
            "ui/tokens.rs",
            "white and black, the ends of the contrast search, and the user's accent",
        ),
        (
            "titlebar.rs",
            "the four colours of the logo mark, a picture",
        ),
        (
            "modules/relay/devices/qr.rs",
            "a QR code is black on white to scan well",
        ),
        ("shell/shots.rs", "the clear colour of an offscreen picture"),
        ("stress/draw.rs", "the clear colour of an offscreen picture"),
    ];

    /// The ways to write an iced colour (or a hex number that is one) in source.
    fn raw_colours(code: &str) -> Vec<String> {
        const CALLS: [&str; 8] = [
            "Color::from_rgb",
            "Color::from_linear",
            "Color::BLACK",
            "Color::WHITE",
            "color!(",
            "Rgba::hex(",
            "Color { r:",
            "hex(0x",
        ];
        let mut found = Vec::new();
        for line in code.lines() {
            // A trailing comment may name a colour; a "//" inside a string only cuts the check short.
            let line = line.split("//").next().unwrap_or(line).trim();
            for call in CALLS {
                if line.contains(call) {
                    found.push(line.to_owned());
                }
            }
            // 0xRRGGBB (six digits, nothing after): a colour as a number.
            for (at, _) in line.match_indices("0x") {
                let digits: String = line[at + 2..]
                    .chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect();
                if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()) {
                    found.push(line.to_owned());
                }
            }
        }
        found
    }

    #[test]
    fn the_chrome_has_no_raw_colours() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![root.clone()];
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the sources") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let name = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if name.ends_with("tests.rs")
                    || name.contains("/tests/")
                    || RAW_COLOURS_ALLOWED.iter().any(|(file, _)| *file == name)
                {
                    continue;
                }
                files += 1;
                let source = std::fs::read_to_string(&path).expect("a source");
                let code = source
                    .split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap_or(&source);
                let found = raw_colours(code);
                assert!(
                    found.is_empty(),
                    "{name}: {found:?} (name a token in patina-tokens, or add the file to RAW_COLOURS_ALLOWED with a reason)"
                );
            }
        }
        assert!(files > 100);
        for (file, reason) in RAW_COLOURS_ALLOWED {
            assert!(root.join(file).is_file(), "{file}");
            assert!(!reason.is_empty());
        }
        assert!(!raw_colours("let c = Color::from_rgb(0.1, 0.2, 0.3);").is_empty());
        assert!(!raw_colours("const X: u32 = 0x1a2b3c;").is_empty());
        assert!(raw_colours("let n = 0x10FFFFu32; // 0xabcdef\nlet m = 0x7f000001;").is_empty());
    }

    #[test]
    fn every_pill_is_readable_in_light_and_dark() {
        use crate::theme::{self, PillKind};
        let kinds = [
            PillKind::Neutral,
            PillKind::Verdigris,
            PillKind::Copper,
            PillKind::Live,
            PillKind::Info,
            PillKind::Success,
            PillKind::Yellow,
            PillKind::Orange,
            PillKind::Red,
            PillKind::Purple,
        ];
        for scheme in [colors::Scheme::PatinaDark, colors::Scheme::PatinaLight] {
            colors::set_scheme(scheme);
            let t = theme::tokens();
            for kind in kinds {
                let (fill, text) = theme::pill_colors(kind);
                for ground in [t.pane, t.card] {
                    let on_fill = theme::over(fill, ground);
                    let ratio = |a: Color, b: Color| {
                        let (la, lb) = (luminance(a), luminance(b));
                        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
                    };
                    // Neutral pills carry the weaker text (as the labels beside them do).
                    let need = if kind == PillKind::Neutral { 3.0 } else { 4.5 };
                    assert!(
                        ratio(text, on_fill) >= need,
                        "{scheme:?} {kind:?} text on fill"
                    );
                    assert!(
                        ratio(text, ground) >= need,
                        "{scheme:?} {kind:?} text on ground"
                    );
                }
            }
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
    }

    fn luminance(c: Color) -> f32 {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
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

    /// The text colours of the old chrome (tab bar on the window, pane headers and status bar
    /// on the pane, menus and dialogs on the card) reach WCAG AA in every built-in scheme: 4.5:1
    /// for text, 3:1 for the focus ring. This is the audit of docs/accessibility.md.
    #[test]
    fn the_chrome_text_is_readable_in_every_built_in_scheme() {
        use crate::schemes::{contrast_ratio, BUILT_IN};
        let mut failures = Vec::new();
        for scheme in BUILT_IN {
            let t = scheme.tokens();
            let texts = [
                ("text", t.text),
                ("secondary", t.text_secondary),
                ("tertiary", t.text_tertiary),
                ("weak", t.text_weak),
                ("link", t.link),
                ("accent text", t.verdigris_text),
                ("copper text", t.copper_text),
                ("warning text", t.live_text),
                ("info text", t.info_text),
            ];
            for (surface_name, surface) in
                [("window", t.window), ("pane", t.pane), ("card", t.card)]
            {
                for (name, color) in texts {
                    let ratio = contrast_ratio(color, surface);
                    if ratio < 4.5 {
                        failures.push(format!(
                            "{} {name} on {surface_name}: {ratio:.2}",
                            scheme.id()
                        ));
                    }
                }
                let ring = contrast_ratio(t.focus_ring, surface);
                if ring < 3.0 {
                    failures.push(format!(
                        "{} focus ring on {surface_name}: {ring:.2}",
                        scheme.id()
                    ));
                }
            }
            for (name, text, fill) in [
                ("on accent", t.on_verdigris, t.verdigris),
                ("on copper", t.on_copper, t.copper),
            ] {
                let ratio = contrast_ratio(text, fill);
                if ratio < 4.5 {
                    failures.push(format!("{} {name}: {ratio:.2}", scheme.id()));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
