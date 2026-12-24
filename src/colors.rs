// SPDX-License-Identifier: GPL-3.0-or-later
//! Color palettes: the runtime-switchable Patina schemes (dark and light), the
//! ANSI 16, the 6×6×6 color cube, the grayscale ramp and truecolor.
//!
//! The active scheme is a global (like the language in `i18n`); everything that
//! draws asks `palette()` at draw time, so a change takes effect on the next
//! redraw (terminal canvases additionally need their caches cleared).

use crate::theme;
use alacritty_terminal::term::color::{Colors, COUNT};
use alacritty_terminal::vte::ansi::{Color, Rgb};
use iced::Color as Rgba;
use std::process::Command;
use std::sync::RwLock;
use std::time::{Duration, Instant};

pub use crate::schemes::Scheme;

/// The terminal colors of one scheme (base colors, ANSI 16, selection, search).
/// UI colors (surfaces, text, accents) live in `theme`; the terminal background is
/// the theme's pane color.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// Default text color.
    pub foreground: Rgb,
    /// Terminal background.
    pub background: Rgb,
    /// Block cursor; the text under it is drawn in `background`.
    pub cursor: Rgb,
    /// Selection background; ANSI colors stay readable on it.
    pub selection: Rgb,
    /// ANSI colors 0–15.
    pub ansi: [Rgb; 16],
    /// Search match in the scrollback (background; the text color is kept).
    pub search_match: Rgb,
    /// Current search match (background; text is drawn in `background`).
    pub search_match_active: Rgb,
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

/// `0xRRGGBB` → color; shares the raw values of `theme`.
const fn rgb_hex(v: u32) -> Rgb {
    rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const COPPER_DARK: Rgb = rgb_hex(theme::COPPER_DARK);
const DANGER_DARK: Rgb = rgb(0xe8, 0x80, 0x6f);

/// Patina Dark: the logo's dark background with light text.
pub static PATINA_DARK: Palette = Palette {
    foreground: rgb(0xe9, 0xe3, 0xd9), // the terminal text of the designs (softer than the UI text)
    background: rgb_hex(theme::PANE_DARK), // the pane color
    cursor: COPPER_DARK,
    selection: rgb(0x24, 0x35, 0x30), // dark, muted verdigris
    ansi: [
        rgb(0x2a, 0x1f, 0x1a), // black (tile)
        DANGER_DARK,           // red
        rgb(0x86, 0xc2, 0x7a), // green
        rgb(0xd9, 0xb5, 0x5a), // yellow
        rgb(0x6f, 0xa0, 0xd8), // blue
        rgb(0xc5, 0x8a, 0xb8), // magenta
        rgb(0x6f, 0xbf, 0xaa), // cyan (verdigris)
        rgb(0xd8, 0xd2, 0xc6), // white
        rgb(0x7d, 0x71, 0x6a), // bright black (comment color)
        rgb(0xf0, 0x89, 0x7a), // bright red
        rgb(0xa3, 0xd9, 0x8f), // bright green
        rgb(0xeb, 0xcb, 0x7a), // bright yellow
        rgb(0x8f, 0xb8, 0xea), // bright blue
        rgb(0xdd, 0xa6, 0xcf), // bright magenta
        rgb(0xa8, 0xd8, 0xc8), // bright cyan (light verdigris)
        rgb(0xf4, 0xf0, 0xe8), // bright white
    ],
    search_match: rgb(0x5a, 0x44, 0x24),
    search_match_active: COPPER_DARK,
};

const COPPER_LIGHT: Rgb = rgb_hex(theme::COPPER_LIGHT);
const DANGER_LIGHT: Rgb = rgb(0x9c, 0x25, 0x17);

/// Patina Light: the logo's light color as page, the tile color as text,
/// verdigris and copper darkened until they hold contrast on light.
/// Normal ANSI colors are darker than their bright variants, and all of them
/// stay ≥ 4.5:1 even on the (tinted, darker) selection.
pub static PATINA_LIGHT: Palette = Palette {
    foreground: rgb(0x2a, 0x1f, 0x1a),      // the logo's tile color
    background: rgb_hex(theme::PANE_LIGHT), // the pane color (the logo's "light")
    cursor: COPPER_LIGHT,
    selection: rgb(0xcf, 0xe2, 0xd9), // pale verdigris tint
    ansi: [
        rgb(0x2a, 0x1f, 0x1a), // black (tile)
        DANGER_LIGHT,          // red
        rgb(0x19, 0x5f, 0x0e), // green
        rgb(0x6a, 0x4d, 0x00), // yellow (dark ochre)
        rgb(0x18, 0x51, 0xa0), // blue
        rgb(0x86, 0x2f, 0x79), // magenta
        rgb(0x05, 0x5d, 0x4c), // cyan (deep verdigris)
        rgb(0x5c, 0x53, 0x4c), // white (dark gray: "white" text on light must be dark)
        rgb(0x6f, 0x65, 0x5d), // bright black (comment color)
        rgb(0xb2, 0x2a, 0x1b), // bright red
        rgb(0x2a, 0x6b, 0x20), // bright green
        rgb(0x78, 0x5a, 0x06), // bright yellow
        rgb(0x39, 0x5f, 0x96), // bright blue
        rgb(0x90, 0x41, 0x84), // bright magenta
        rgb(0x20, 0x69, 0x5b), // bright cyan
        rgb(0x14, 0x11, 0x10), // bright white (darkest text)
    ],
    search_match: rgb(0xf0, 0xdc, 0x92),
    search_match_active: COPPER_LIGHT,
};

// The active scheme. Tests get one per thread (Patina Dark until a test sets another), so
// parallel tests cannot disturb each other.
#[cfg(not(test))]
static CURRENT: RwLock<Scheme> = RwLock::new(Scheme::PatinaDark);
#[cfg(test)]
thread_local! {
    static CURRENT: RwLock<Scheme> = const { RwLock::new(Scheme::PatinaDark) };
}

/// Runs `f` with the scheme cell.
fn with_current<R>(f: impl FnOnce(&RwLock<Scheme>) -> R) -> R {
    #[cfg(not(test))]
    return f(&CURRENT);
    #[cfg(test)]
    CURRENT.with(f)
}

/// Sets the active scheme (takes effect on the next redraw).
pub fn set_scheme(scheme: Scheme) {
    with_current(|current| {
        if let Ok(mut current) = current.write() {
            *current = scheme;
        }
    });
}

/// The active scheme.
pub fn scheme() -> Scheme {
    with_current(|current| {
        current
            .read()
            .map_or(Scheme::PatinaDark, |current| *current)
    })
}

/// The active palette.
pub fn palette() -> &'static Palette {
    palette_of(scheme())
}

/// The palette of a scheme (a pane whose profile has its own scheme draws with it).
pub fn palette_of(scheme: Scheme) -> &'static Palette {
    scheme.palette()
}

/// Where the desktop's scheme is asked. There is one order: the XDG desktop portal (see
/// `portal.rs`), then `gsettings`; only how long the portal may take differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The portal first, given at most this long, then `gsettings`.
    PortalFirst(Duration),
    /// `gsettings` only: the portal watch found no portal to listen to (it polls instead).
    GsettingsOnly,
}

/// How long the portal may take before the window is up: start-up waits for the answer.
pub const STARTUP_PORTAL_TIMEOUT: Duration = Duration::from_millis(400);

/// The desktop's scheme (local processes, bounded waits; see [`Ask`]): the portal's
/// `color-scheme`, else `gsettings`' `color-scheme`, `$GTK_THEME` and `gtk-theme` (see
/// [`scheme_from_known_hints`]). `None` if the desktop gave no usable answer, so that a slow or
/// failing query never flips the scheme.
pub fn system_scheme(ask: Ask) -> Option<Scheme> {
    // Tests never follow the machine's desktop: no answer, as on a system without one.
    if cfg!(test) {
        return None;
    }
    system_scheme_from(
        ask,
        crate::portal::read_color_scheme,
        crate::portal::scheme_now,
        scheme_from_gsettings,
    )
}

/// The scheme from `gsettings` and `$GTK_THEME` (see [`scheme_from_known_hints`]).
fn scheme_from_gsettings() -> Option<Scheme> {
    scheme_from_known_hints(
        gsettings_get("color-scheme").as_deref(),
        std::env::var("GTK_THEME").ok().as_deref(),
        || gsettings_get("gtk-theme"),
    )
}

/// [`system_scheme`] with its sources passed in: `portal` reads the portal's value within the
/// time given, `from_portal` decides on it, `from_gsettings` asks `gsettings`.
fn system_scheme_from(
    ask: Ask,
    portal: impl FnOnce(Duration) -> Option<u32>,
    from_portal: impl FnOnce(u32) -> Option<Scheme>,
    from_gsettings: impl FnOnce() -> Option<Scheme>,
) -> Option<Scheme> {
    let code = match ask {
        Ask::PortalFirst(timeout) => portal(timeout),
        Ask::GsettingsOnly => None,
    };
    match code {
        Some(code) => from_portal(code),
        None => from_gsettings(),
    }
}

/// The desktop's scheme at start-up, before the window is up: [`system_scheme`] with a short
/// wait for the portal, dark without any answer.
pub fn detect_system_scheme() -> Scheme {
    system_scheme(Ask::PortalFirst(STARTUP_PORTAL_TIMEOUT)).unwrap_or(Scheme::PatinaDark)
}

/// A `gsettings get` answer without the surrounding quotes and whitespace.
fn gsettings_value(output: &str) -> &str {
    output.trim().trim_matches(['\'', '"'])
}

/// `gsettings` output (`'prefer-dark'`, `'prefer-light'`, `'default'`) → scheme.
/// `default` and anything unknown mean "no preference".
pub fn parse_gsettings_color_scheme(output: &str) -> Option<Scheme> {
    match gsettings_value(output) {
        "prefer-dark" => Some(Scheme::PatinaDark),
        "prefer-light" => Some(Scheme::PatinaLight),
        _ => None,
    }
}

/// A GTK theme name (`$GTK_THEME` or the `gtk-theme` setting, quoted or not)
/// → scheme: containing "dark" (any case) means dark, any other name light.
/// An empty name gives no hint.
pub fn scheme_from_gtk_theme(name: &str) -> Option<Scheme> {
    let name = gsettings_value(name);
    if name.is_empty() {
        None
    } else if name.to_ascii_lowercase().contains("dark") {
        Some(Scheme::PatinaDark)
    } else {
        Some(Scheme::PatinaLight)
    }
}

/// [`scheme_from_known_hints`] with dark for "no answer", as start-up decides.
#[cfg(test)]
fn scheme_from_hints(
    color_scheme: Option<&str>,
    gtk_theme_env: Option<&str>,
    gtk_theme_setting: impl FnOnce() -> Option<String>,
) -> Scheme {
    scheme_from_known_hints(color_scheme, gtk_theme_env, gtk_theme_setting)
        .unwrap_or(Scheme::PatinaDark)
}

/// Decision from the system hints, in this order:
/// 1. an explicit `color-scheme` preference (`prefer-dark`, `prefer-light`);
/// 2. `$GTK_THEME`, which overrides the theme for GTK applications;
/// 3. when `color-scheme` answered `'default'` (what GNOME Settings writes for
///    "Light"), the `gtk-theme` setting, queried only in this case;
/// 4. otherwise dark.
///
/// `None` when the answer depends on a `gsettings` query that gave no answer at all
/// (missing tool, error, timeout). Dark is only the decision when the desktop was
/// asked and has no preference.
pub(crate) fn scheme_from_known_hints(
    color_scheme: Option<&str>,
    gtk_theme_env: Option<&str>,
    gtk_theme_setting: impl FnOnce() -> Option<String>,
) -> Option<Scheme> {
    if let Some(scheme) = color_scheme.and_then(parse_gsettings_color_scheme) {
        return Some(scheme);
    }
    if let Some(scheme) = gtk_theme_env.and_then(scheme_from_gtk_theme) {
        return Some(scheme);
    }
    match color_scheme.map(gsettings_value) {
        None => None,
        Some("default") => gtk_theme_setting()
            .map(|name| scheme_from_gtk_theme(&name).unwrap_or(Scheme::PatinaDark)),
        Some(_) => Some(Scheme::PatinaDark),
    }
}

/// How often "follow system" asks the desktop again when there is no portal to listen to.
pub const SYSTEM_RECHECK_INTERVAL: Duration = Duration::from_secs(30);
/// Two questions are never closer than this, whatever triggers them.
const SYSTEM_RECHECK_MIN_SPACING: Duration = Duration::from_secs(20);

/// May the desktop be asked now? Not while a question is still out, and not
/// sooner than [`SYSTEM_RECHECK_MIN_SPACING`] after the last one.
pub fn recheck_due(last_asked: Option<Instant>, in_flight: bool, now: Instant) -> bool {
    !in_flight
        && last_asked
            .is_none_or(|last| now.saturating_duration_since(last) >= SYSTEM_RECHECK_MIN_SPACING)
}

/// The scheme to switch to after an answer, if it differs from the active one.
pub fn scheme_change(active: Scheme, detected: Option<Scheme>) -> Option<Scheme> {
    detected.filter(|&scheme| scheme != active)
}

/// Output of `gsettings get org.gnome.desktop.interface <key>`; `None` if the
/// tool is missing, fails, does not answer within the time limit or writes more
/// than 256 bytes.
pub(crate) fn gsettings_get(key: &str) -> Option<String> {
    const TIMEOUT: Duration = Duration::from_millis(500);
    // Tests never ask the machine's desktop (colour scheme, animations).
    if cfg!(test) {
        return None;
    }
    let mut command = Command::new("gsettings");
    command.args(["get", "org.gnome.desktop.interface", key]);
    crate::subprocess::stdout_of(&mut command, TIMEOUT, 256)
}

/// Converts a terminal color to an iced color.
pub fn to_iced(color: Rgb) -> Rgba {
    Rgba::from_rgb8(color.r, color.g, color.b)
}

/// Converts an (opaque) iced color to a terminal color.
pub fn from_iced(color: Rgba) -> Rgb {
    let f = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    rgb(f(color.r), f(color.g), f(color.b))
}

/// `color`, mixed step by step toward white (on a dark `background`) or black (on a light
/// one) until it holds the WCAG contrast `min` on `background`. Up to 4.5:1 the end of
/// the way always gets there: white or black holds at least that much on any colour.
pub fn readable_on(color: Rgba, background: Rgb, min: f32) -> Rgb {
    use crate::schemes::contrast_ratio;
    const STEPS: u8 = 20;
    let bg = to_iced(background);
    let toward = if contrast_ratio(Rgba::WHITE, bg) >= contrast_ratio(Rgba::BLACK, bg) {
        Rgba::WHITE
    } else {
        Rgba::BLACK
    };
    // Measured as drawn: after rounding to a terminal colour.
    (0..=STEPS)
        .map(|step| {
            from_iced(crate::anim::mix(
                color,
                toward,
                f32::from(step) / f32::from(STEPS),
            ))
        })
        .find(|mixed| contrast_ratio(to_iced(*mixed), bg) >= min)
        .unwrap_or_else(|| from_iced(toward))
}

/// `a` mixed toward `b` by `t` (0: `a`, 1: `b`).
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let f = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    rgb(f(a.r, b.r), f(a.g, b.g), f(a.b, b.b))
}

/// Dimmed variant (2/3 brightness), e.g. for the "dim" attribute.
pub fn dimmed(color: Rgb) -> Rgb {
    let f = |v: u8| (u16::from(v) * 2 / 3) as u8;
    rgb(f(color.r), f(color.g), f(color.b))
}

/// Indices into `Colors` (see alacritty_terminal); 256 and 267 are the foreground.
const INDEX_BACKGROUND: usize = 257;
const INDEX_CURSOR: usize = 258;
const INDEX_DIM_FIRST: usize = 259;
const INDEX_DIM_FOREGROUND: usize = 268;

/// Color for a palette index (0..269) in the active scheme. Values set by
/// programs via OSC 4/10/11 in `overrides` take precedence.
#[cfg(test)]
pub fn rgb_for_index(index: usize, overrides: &Colors) -> Rgb {
    rgb_for_index_in(palette(), index, overrides)
}

pub fn rgb_for_index_in(palette: &Palette, index: usize, overrides: &Colors) -> Rgb {
    if index < COUNT {
        if let Some(color) = overrides[index] {
            return color;
        }
    }
    match index {
        0..=15 => palette.ansi[index],
        16..=231 => {
            // Color cube: levels 0, 95, 135, 175, 215, 255
            let n = index - 16;
            let level = |v: usize| if v == 0 { 0 } else { (55 + 40 * v) as u8 };
            rgb(level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        232..=255 => {
            let v = (8 + 10 * (index - 232)) as u8;
            rgb(v, v, v)
        }
        INDEX_BACKGROUND => palette.background,
        INDEX_CURSOR => palette.cursor,
        INDEX_DIM_FIRST..=266 => dimmed(palette.ansi[index - INDEX_DIM_FIRST]),
        INDEX_DIM_FOREGROUND => dimmed(palette.foreground),
        // Foreground (256, 267) and anything unknown
        _ => palette.foreground,
    }
}

/// Resolves a cell color (named, indexed or truecolor) in the active scheme.
#[cfg(test)]
pub fn resolve(color: Color, overrides: &Colors) -> Rgb {
    resolve_in(palette(), color, overrides)
}

/// Resolves a cell color in the given palette.
pub fn resolve_in(palette: &Palette, color: Color, overrides: &Colors) -> Rgb {
    match color {
        Color::Spec(rgb) => rgb,
        Color::Named(named) => rgb_for_index_in(palette, named as usize, overrides),
        Color::Indexed(index) => rgb_for_index_in(palette, usize::from(index), overrides),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::vte::ansi::NamedColor;

    const SCHEMES: [(&str, &Palette); 2] = [("dark", &PATINA_DARK), ("light", &PATINA_LIGHT)];

    #[test]
    fn mix_goes_from_one_colour_to_the_other() {
        let (a, b) = (rgb(200, 100, 0), rgb(0, 100, 200));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), rgb(100, 100, 100));
        assert_eq!(mix(a, b, 0.3), rgb(140, 100, 60));
        // Out of range is clamped.
        assert_eq!(mix(a, b, 7.0), b);
        assert_eq!(mix(a, b, -1.0), a);
    }

    /// WCAG contrast ratio of two colors.
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let lum = |c: Rgb| {
            let lin = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn colored() -> impl Iterator<Item = usize> {
        (1..=7).chain(9..=15)
    }

    #[test]
    fn ansi_colors_are_readable_on_background() {
        for (name, p) in SCHEMES {
            for i in colored() {
                let ratio = contrast(p.ansi[i], p.background);
                assert!(ratio >= 4.5, "{name}: ANSI {i}: contrast {ratio:.2} < 4.5");
            }
            let ratio = contrast(p.ansi[8], p.background);
            assert!(ratio >= 3.0, "{name}: ANSI 8: contrast {ratio:.2} < 3.0");
            // Black (0) and bright white (15) are the extremes: text-like on one scheme.
            let extreme = if name == "dark" {
                p.ansi[15]
            } else {
                p.ansi[0]
            };
            assert!(
                contrast(extreme, p.background) >= 4.5,
                "{name}: text-like ANSI color"
            );
            assert!(
                contrast(p.foreground, p.background) >= 7.0,
                "{name}: foreground"
            );
        }
    }

    #[test]
    fn terminal_base_colors_are_readable() {
        for (name, p) in SCHEMES {
            assert!(
                contrast(p.foreground, p.background) >= 7.0,
                "{name}: foreground"
            );
        }
    }

    #[test]
    fn selection_and_search_keep_text_readable() {
        for (name, p) in SCHEMES {
            assert!(
                contrast(p.foreground, p.selection) >= 7.0,
                "{name}: text on selection"
            );
            // The selection must stand out from the page.
            assert!(
                contrast(p.selection, p.background) >= 1.15,
                "{name}: selection visible"
            );
            for i in colored() {
                let ratio = contrast(p.ansi[i], p.selection);
                assert!(
                    ratio >= 4.5,
                    "{name}: ANSI {i} on selection: contrast {ratio:.2} < 4.5"
                );
            }
            assert!(
                contrast(p.foreground, p.search_match) >= 4.5,
                "{name}: search match"
            );
            assert!(
                contrast(p.background, p.search_match_active) >= 4.5,
                "{name}: active match"
            );
            assert!(
                contrast(p.background, p.cursor) >= 4.5,
                "{name}: text under cursor"
            );
            assert!(
                contrast(p.cursor, p.background) >= 3.0,
                "{name}: cursor visible"
            );
        }
    }

    #[test]
    fn chromatic_colors_keep_their_hue() {
        // Rough hue check: the dominant channel matches the name.
        let hue = |c: Rgb| {
            let (r, g, b) = (f64::from(c.r), f64::from(c.g), f64::from(c.b));
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let d = max - min;
            let h = if max == r {
                ((g - b) / d).rem_euclid(6.0)
            } else if max == g {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            };
            h * 60.0
        };
        // (index, hue from, to) in degrees
        let ranges = [
            (1, 0.0, 20.0),
            (2, 90.0, 140.0),
            (3, 38.0, 60.0),
            (4, 200.0, 235.0),
            (5, 295.0, 335.0),
            (6, 150.0, 180.0),
        ];
        for (name, p) in SCHEMES {
            for (i, lo, hi) in ranges {
                for idx in [i, i + 8] {
                    let h = hue(p.ansi[idx]);
                    assert!(
                        h >= lo && h <= hi,
                        "{name}: ANSI {idx}: hue {h:.0}° outside {lo}–{hi}°"
                    );
                }
            }
        }
    }

    #[test]
    fn scheme_switch_changes_resolved_colors() {
        let none = Colors::default();
        set_scheme(Scheme::PatinaDark);
        let dark: Vec<Rgb> = (0..16).map(|i| rgb_for_index(i, &none)).collect();
        let dark_fg = rgb_for_index(256, &none);
        let dark_bg = rgb_for_index(257, &none);
        set_scheme(Scheme::PatinaLight);
        assert_eq!(scheme(), Scheme::PatinaLight);
        assert_eq!(rgb_for_index(256, &none), PATINA_LIGHT.foreground);
        assert_eq!(rgb_for_index(257, &none), PATINA_LIGHT.background);
        assert_eq!(rgb_for_index(258, &none), PATINA_LIGHT.cursor);
        assert_ne!(rgb_for_index(256, &none), dark_fg);
        assert_ne!(rgb_for_index(257, &none), dark_bg);
        assert!(std::ptr::eq(palette(), &PATINA_LIGHT));
        for (i, color) in dark.iter().enumerate() {
            assert_eq!(rgb_for_index(i, &none), PATINA_LIGHT.ansi[i]);
            // Not every index differs (none do identically except by chance), but black/white must.
            if i == 7 || i == 15 {
                assert_ne!(rgb_for_index(i, &none), *color, "ANSI {i} unchanged");
            }
        }
        set_scheme(Scheme::PatinaDark);
        assert!(std::ptr::eq(palette(), &PATINA_DARK));
        assert_eq!(rgb_for_index(256, &none), dark_fg);
    }

    #[test]
    fn gsettings_output_parsing() {
        assert_eq!(
            parse_gsettings_color_scheme("'prefer-dark'\n"),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(
            parse_gsettings_color_scheme("'prefer-light'\n"),
            Some(Scheme::PatinaLight)
        );
        assert_eq!(parse_gsettings_color_scheme("'default'\n"), None);
        assert_eq!(
            parse_gsettings_color_scheme("prefer-dark"),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(parse_gsettings_color_scheme(""), None);
        assert_eq!(parse_gsettings_color_scheme("No such schema"), None);
    }

    #[test]
    fn gtk_theme_names() {
        assert_eq!(
            scheme_from_gtk_theme("'Adwaita'\n"),
            Some(Scheme::PatinaLight)
        );
        assert_eq!(
            scheme_from_gtk_theme("'Adwaita-dark'\n"),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(scheme_from_gtk_theme("Yaru-DARK"), Some(Scheme::PatinaDark));
        assert_eq!(
            scheme_from_gtk_theme("Adwaita:dark"),
            Some(Scheme::PatinaDark)
        );
        assert_eq!(scheme_from_gtk_theme("Yaru"), Some(Scheme::PatinaLight));
        assert_eq!(scheme_from_gtk_theme("''\n"), None);
        assert_eq!(scheme_from_gtk_theme("  "), None);
    }

    #[test]
    fn system_scheme_decision() {
        const D: Scheme = Scheme::PatinaDark;
        const L: Scheme = Scheme::PatinaLight;
        let none = || None;
        let theme = |name: &'static str| move || Some(name.to_owned());
        let unused = || -> Option<String> { panic!("gtk-theme must not be queried") };
        // An explicit color-scheme wins.
        assert_eq!(
            scheme_from_hints(Some("'prefer-light'"), Some("Adwaita:dark"), unused),
            L
        );
        assert_eq!(
            scheme_from_hints(Some("'prefer-dark'"), Some("Adwaita"), unused),
            D
        );
        // $GTK_THEME comes next.
        assert_eq!(scheme_from_hints(None, Some("Adwaita:dark"), unused), D);
        assert_eq!(scheme_from_hints(None, Some("Adwaita-DARK"), unused), D);
        assert_eq!(scheme_from_hints(None, Some("Adwaita"), unused), L);
        assert_eq!(
            scheme_from_hints(Some("'default'\n"), Some("Adwaita-dark"), unused),
            D
        );
        // GNOME "Light" writes 'default': the gtk-theme setting decides.
        assert_eq!(
            scheme_from_hints(Some("'default'\n"), None, theme("'Adwaita'\n")),
            L
        );
        assert_eq!(
            scheme_from_hints(Some("'default'\n"), Some(""), theme("'Adwaita'\n")),
            L
        );
        assert_eq!(
            scheme_from_hints(Some("'default'\n"), None, theme("'Adwaita-dark'\n")),
            D
        );
        // No usable hint: dark.
        assert_eq!(scheme_from_hints(Some("'default'"), None, none), D);
        assert_eq!(scheme_from_hints(Some("'default'"), None, theme("''")), D);
        assert_eq!(scheme_from_hints(None, None, unused), D);
        assert_eq!(scheme_from_hints(None, Some(""), unused), D);
        // gsettings failed or gave an unknown answer: gtk-theme is not asked.
        assert_eq!(scheme_from_hints(Some("No such schema"), None, unused), D);
    }

    #[test]
    fn recheck_decision_tells_no_answer_from_no_preference() {
        const D: Scheme = Scheme::PatinaDark;
        const L: Scheme = Scheme::PatinaLight;
        let unused = || -> Option<String> { panic!("gtk-theme must not be queried") };
        let theme = |name: &'static str| move || Some(name.to_owned());
        // Answers.
        assert_eq!(
            scheme_from_known_hints(Some("'prefer-light'"), None, unused),
            Some(L)
        );
        assert_eq!(
            scheme_from_known_hints(Some("'prefer-dark'"), None, unused),
            Some(D)
        );
        assert_eq!(
            scheme_from_known_hints(Some("'default'"), None, theme("'Adwaita'")),
            Some(L)
        );
        assert_eq!(
            scheme_from_known_hints(Some("'default'"), None, theme("''")),
            Some(D)
        );
        assert_eq!(
            scheme_from_known_hints(Some("something else"), None, unused),
            Some(D)
        );
        assert_eq!(
            scheme_from_known_hints(None, Some("Adwaita"), unused),
            Some(L)
        );
        // The tool gave no answer: unknown, not dark.
        assert_eq!(scheme_from_known_hints(None, None, unused), None);
        assert_eq!(scheme_from_known_hints(None, Some(""), unused), None);
        assert_eq!(
            scheme_from_known_hints(Some("'default'"), None, || None),
            None
        );
        // The startup detection still falls back to dark.
        assert_eq!(scheme_from_hints(None, None, unused), D);
        assert_eq!(scheme_from_hints(Some("'default'"), None, || None), D);
    }

    #[test]
    fn scheme_changes_are_detected() {
        const D: Scheme = Scheme::PatinaDark;
        const L: Scheme = Scheme::PatinaLight;
        assert_eq!(scheme_change(D, Some(L)), Some(L));
        assert_eq!(scheme_change(L, Some(D)), Some(D));
        assert_eq!(scheme_change(D, Some(D)), None);
        assert_eq!(scheme_change(L, None), None);
    }

    #[test]
    fn rechecks_are_rate_limited() {
        let base = Instant::now();
        let at = |secs: u64| base + Duration::from_secs(secs);
        assert!(recheck_due(None, false, base));
        // A question that is still out blocks the next one.
        assert!(!recheck_due(None, true, base));
        assert!(!recheck_due(Some(base), true, at(300)));
        // Too soon after the last one; allowed once the spacing has passed.
        assert!(!recheck_due(Some(base), false, at(19)));
        assert!(recheck_due(Some(base), false, at(20)));
        // The regular interval is longer than the spacing, so every tick is let through.
        assert!(recheck_due(
            Some(base),
            false,
            base + SYSTEM_RECHECK_INTERVAL
        ));
    }

    #[test]
    fn the_portal_is_asked_first_and_gsettings_only_without_its_answer() {
        const D: Scheme = Scheme::PatinaDark;
        const L: Scheme = Scheme::PatinaLight;
        let timeout = Duration::from_millis(400);
        let first = Ask::PortalFirst(timeout);
        let no_gsettings = || -> Option<Scheme> { panic!("the portal answered") };
        let no_portal = |_: Duration| -> Option<u32> { panic!("no portal to ask") };
        let decide = |code: u32| (code == 1).then_some(D);
        // The portal answers: its value decides (also "no answer" for 0 without a GTK theme).
        let asked = |given: Duration| {
            assert_eq!(given, timeout);
            Some(1)
        };
        assert_eq!(
            system_scheme_from(first, asked, decide, no_gsettings),
            Some(D)
        );
        assert_eq!(
            system_scheme_from(first, |_| Some(0), |_| None, no_gsettings),
            None
        );
        // No portal (or no answer in time): gsettings.
        assert_eq!(
            system_scheme_from(first, |_| None, decide, || Some(L)),
            Some(L)
        );
        // The watch polls only when it found no portal: gsettings alone, the portal not again.
        assert_eq!(
            system_scheme_from(Ask::GsettingsOnly, no_portal, decide, || Some(L)),
            Some(L)
        );
        assert_eq!(
            system_scheme_from(Ask::GsettingsOnly, no_portal, decide, || None),
            None
        );
    }

    #[test]
    fn cube_and_gray_ramp() {
        let none = Colors::default();
        for (_, p) in SCHEMES {
            assert_eq!(rgb_for_index_in(p, 16, &none), rgb(0, 0, 0));
            assert_eq!(rgb_for_index_in(p, 231, &none), rgb(255, 255, 255));
            assert_eq!(rgb_for_index_in(p, 196, &none), rgb(255, 0, 0));
            assert_eq!(rgb_for_index_in(p, 232, &none), rgb(8, 8, 8));
            assert_eq!(rgb_for_index_in(p, 255, &none), rgb(238, 238, 238));
        }
    }

    #[test]
    fn truecolor_and_overrides() {
        let mut colors = Colors::default();
        assert_eq!(resolve(Color::Spec(rgb(1, 2, 3)), &colors), rgb(1, 2, 3));
        colors[NamedColor::Red] = Some(rgb(9, 9, 9));
        assert_eq!(
            resolve(Color::Named(NamedColor::Red), &colors),
            rgb(9, 9, 9)
        );
    }
}
