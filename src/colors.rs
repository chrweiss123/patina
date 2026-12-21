// SPDX-License-Identifier: GPL-3.0-or-later
//! Color palettes: the runtime-switchable Patina schemes (dark and light), the
//! ANSI 16, the 6×6×6 color cube, the grayscale ramp and truecolor.
//!
//! The active scheme is a global (like the language in `i18n`); everything that
//! draws asks `palette()` at draw time, so a change takes effect on the next
//! redraw (terminal canvases additionally need their caches cleared).

use alacritty_terminal::term::color::{Colors, COUNT};
use alacritty_terminal::vte::ansi::{Color, Rgb};
use iced::Color as Rgba;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// A selectable color scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    PatinaDark,
    PatinaLight,
}

/// All colors of one scheme (terminal base colors, ANSI 16 and UI colors).
/// Brand colors come from `assets/logo/README.txt`.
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
    /// Verdigris accent (logo): active border, active tab, focus.
    pub accent: Rgb,
    /// Lighter/hover accent: hovered or dragged split line.
    pub accent_light: Rgb,
    /// Emphasis accent for links (pale on dark, deep on light: readable on `background`).
    pub accent_pale: Rgb,
    /// Copper (logo): cursor, secondary accent.
    pub copper: Rgb,
    /// Background of context menu and search bar (offset from `background`).
    pub surface: Rgb,
    /// Hover state on `surface`.
    pub surface_hover: Rgb,
    /// Background of the title bar.
    pub bar: Rgb,
    /// Background of the active tab.
    pub tab_active: Rgb,
    /// Muted text on the surfaces, e.g. inactive tabs and shortcuts in the menu.
    pub text_muted: Rgb,
    /// Disabled menu entries (more muted than `text_muted`).
    pub text_disabled: Rgb,
    /// Subtle border and divider of inactive panes.
    pub border_inactive: Rgb,
    /// Error color (matches ANSI red).
    pub danger: Rgb,
    /// Background of the update banner.
    pub banner: Rgb,
    /// Search match in the scrollback (background; the text color is kept).
    pub search_match: Rgb,
    /// Current search match (background; text is drawn in `background`).
    pub search_match_active: Rgb,
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

const COPPER_DARK: Rgb = rgb(0xb8, 0x73, 0x33);
const DANGER_DARK: Rgb = rgb(0xe8, 0x80, 0x6f);

/// Patina Dark: the logo's dark background with light text.
pub static PATINA_DARK: Palette = Palette {
    foreground: rgb(0xf4, 0xf0, 0xe8), // the logo's "light"
    background: rgb(0x14, 0x11, 0x10), // the logo's "dark"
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
    accent: rgb(0x4f, 0xa2, 0x8e),
    accent_light: rgb(0x6f, 0xbf, 0xaa),
    accent_pale: rgb(0xa8, 0xd8, 0xc8),
    copper: COPPER_DARK,
    surface: rgb(0x1d, 0x18, 0x16),
    surface_hover: rgb(0x2a, 0x1f, 0x1a),
    bar: rgb(0x1b, 0x18, 0x16),
    tab_active: rgb(0x26, 0x20, 0x1c),
    text_muted: rgb(0x9a, 0x8f, 0x86),
    text_disabled: rgb(0x6b, 0x64, 0x5b),
    border_inactive: rgb(0x33, 0x2a, 0x26),
    danger: DANGER_DARK,
    banner: rgb(0x1a, 0x26, 0x23),
    search_match: rgb(0x5a, 0x44, 0x24),
    search_match_active: COPPER_DARK,
};

const COPPER_LIGHT: Rgb = rgb(0x9a, 0x5a, 0x22);
const DANGER_LIGHT: Rgb = rgb(0x9c, 0x25, 0x17);

/// Patina Light: the logo's light color as page, the tile color as text,
/// verdigris and copper darkened until they hold contrast on light.
/// Normal ANSI colors are darker than their bright variants, and all of them
/// stay ≥ 4.5:1 even on the (tinted, darker) selection.
pub static PATINA_LIGHT: Palette = Palette {
    foreground: rgb(0x2a, 0x1f, 0x1a), // the logo's tile color
    background: rgb(0xf4, 0xf0, 0xe8), // the logo's "light"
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
    accent: rgb(0x2a, 0x7a, 0x66),
    accent_light: rgb(0x3d, 0x94, 0x80),
    accent_pale: rgb(0x17, 0x60, 0x4f),
    copper: COPPER_LIGHT,
    surface: rgb(0xe8, 0xe2, 0xd6),
    surface_hover: rgb(0xd8, 0xd1, 0xc2),
    bar: rgb(0xe2, 0xdc, 0xcf),
    tab_active: rgb(0xf4, 0xf0, 0xe8),
    text_muted: rgb(0x5c, 0x53, 0x4c),
    text_disabled: rgb(0x8f, 0x86, 0x7c),
    border_inactive: rgb(0xc9, 0xc1, 0xb1),
    danger: DANGER_LIGHT,
    banner: rgb(0xd9, 0xe8, 0xe1),
    search_match: rgb(0xf0, 0xdc, 0x92),
    search_match_active: COPPER_LIGHT,
};

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Sets the active scheme (takes effect on the next redraw).
pub fn set_scheme(scheme: Scheme) {
    CURRENT.store(scheme as u8, Ordering::Relaxed);
}

/// The active scheme.
pub fn scheme() -> Scheme {
    if CURRENT.load(Ordering::Relaxed) == Scheme::PatinaLight as u8 { Scheme::PatinaLight } else { Scheme::PatinaDark }
}

/// The active palette.
pub fn palette() -> &'static Palette {
    match scheme() {
        Scheme::PatinaDark => &PATINA_DARK,
        Scheme::PatinaLight => &PATINA_LIGHT,
    }
}

/// Resolves a configured scheme: `None` means "follow the system" and is
/// detected anew on every call (nothing is cached).
pub fn resolve_scheme(setting: Option<Scheme>) -> Scheme {
    setting.unwrap_or_else(detect_system_scheme)
}

/// Color scheme preferred by the desktop. Asks `gsettings` for `color-scheme`
/// (local process, bounded wait), falls back to `$GTK_THEME`, then to the
/// `gtk-theme` setting when `color-scheme` is `'default'`, and defaults to dark.
pub fn detect_system_scheme() -> Scheme {
    scheme_from_hints(
        gsettings_get("color-scheme").as_deref(),
        std::env::var("GTK_THEME").ok().as_deref(),
        || gsettings_get("gtk-theme"),
    )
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

/// Decision from the system hints, in this order:
/// 1. an explicit `color-scheme` preference (`prefer-dark`, `prefer-light`);
/// 2. `$GTK_THEME`, which overrides the theme for GTK applications;
/// 3. when `color-scheme` answered `'default'` (what GNOME Settings writes for
///    "Light"), the `gtk-theme` setting, queried only in this case;
/// 4. otherwise dark.
pub fn scheme_from_hints(
    color_scheme: Option<&str>,
    gtk_theme_env: Option<&str>,
    gtk_theme_setting: impl FnOnce() -> Option<String>,
) -> Scheme {
    if let Some(scheme) = color_scheme.and_then(parse_gsettings_color_scheme) {
        return scheme;
    }
    if let Some(scheme) = gtk_theme_env.and_then(scheme_from_gtk_theme) {
        return scheme;
    }
    if color_scheme.map(gsettings_value) == Some("default") {
        if let Some(scheme) = gtk_theme_setting().as_deref().and_then(scheme_from_gtk_theme) {
            return scheme;
        }
    }
    Scheme::PatinaDark
}

/// Output of `gsettings get org.gnome.desktop.interface <key>`; `None` if the
/// tool is missing, fails or does not answer within the time limit. At most
/// 256 bytes are read.
fn gsettings_get(key: &str) -> Option<String> {
    const TIMEOUT: Duration = Duration::from_millis(500);
    let mut child = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", key])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() >= TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let mut output = String::new();
    child.stdout.take()?.take(256).read_to_string(&mut output).ok()?;
    Some(output)
}

/// Converts a terminal color to an iced color.
pub fn to_iced(color: Rgb) -> Rgba {
    Rgba::from_rgb8(color.r, color.g, color.b)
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
pub fn rgb_for_index(index: usize, overrides: &Colors) -> Rgb {
    rgb_for_index_in(palette(), index, overrides)
}

fn rgb_for_index_in(palette: &Palette, index: usize, overrides: &Colors) -> Rgb {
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

/// Resolves a cell color (named, indexed or truecolor).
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

    const SCHEMES: [(&str, &Palette); 2] = [("dark", &PATINA_DARK), ("light", &PATINA_LIGHT)];

    /// WCAG contrast ratio of two colors.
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
            let extreme = if name == "dark" { p.ansi[15] } else { p.ansi[0] };
            assert!(contrast(extreme, p.background) >= 4.5, "{name}: text-like ANSI color");
            assert!(contrast(p.foreground, p.background) >= 7.0, "{name}: foreground");
        }
    }

    #[test]
    fn ui_text_is_readable_on_surfaces() {
        for (name, p) in SCHEMES {
            for (what, surface) in [("surface", p.surface), ("surface_hover", p.surface_hover), ("bar", p.bar), ("tab_active", p.tab_active)] {
                let ratio = contrast(p.text_muted, surface);
                assert!(ratio >= 4.5, "{name}: muted text on {what}: {ratio:.2} < 4.5");
                let ratio = contrast(p.foreground, surface);
                assert!(ratio >= 7.0, "{name}: text on {what}: {ratio:.2} < 7");
            }
            assert!(contrast(p.foreground, p.banner) >= 7.0, "{name}: banner text");
            assert!(contrast(p.accent_pale, p.background) >= 4.5, "{name}: link color");
            assert!(contrast(p.accent, p.background) >= 3.0, "{name}: accent");
            assert!(contrast(p.accent_light, p.background) >= 3.0, "{name}: accent_light");
            assert!(contrast(p.border_inactive, p.background) >= 1.3, "{name}: inactive border visible");
            assert!(contrast(p.text_disabled, p.surface) >= 2.5, "{name}: disabled text");
            assert!(contrast(p.danger, p.background) >= 4.5, "{name}: danger");
            assert!(contrast(p.danger, p.surface) >= 4.5, "{name}: danger on surface");
            assert!(contrast(p.surface, p.background) > 1.03, "{name}: surface must differ from the page");
        }
    }

    #[test]
    fn selection_and_search_keep_text_readable() {
        for (name, p) in SCHEMES {
            assert!(contrast(p.foreground, p.selection) >= 7.0, "{name}: text on selection");
            // The selection must stand out from the page.
            assert!(contrast(p.selection, p.background) >= 1.15, "{name}: selection visible");
            for i in colored() {
                let ratio = contrast(p.ansi[i], p.selection);
                assert!(ratio >= 4.5, "{name}: ANSI {i} on selection: contrast {ratio:.2} < 4.5");
            }
            assert!(contrast(p.foreground, p.search_match) >= 4.5, "{name}: search match");
            assert!(contrast(p.background, p.search_match_active) >= 4.5, "{name}: active match");
            assert!(contrast(p.background, p.cursor) >= 4.5, "{name}: text under cursor");
            assert!(contrast(p.cursor, p.background) >= 3.0, "{name}: cursor visible");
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
            let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
            h * 60.0
        };
        // (index, hue from, to) in degrees
        let ranges = [(1, 0.0, 20.0), (2, 90.0, 140.0), (3, 38.0, 60.0), (4, 200.0, 235.0), (5, 295.0, 335.0), (6, 150.0, 180.0)];
        for (name, p) in SCHEMES {
            for (i, lo, hi) in ranges {
                for idx in [i, i + 8] {
                    let h = hue(p.ansi[idx]);
                    assert!(h >= lo && h <= hi, "{name}: ANSI {idx}: hue {h:.0}° outside {lo}–{hi}°");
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
        assert_eq!(parse_gsettings_color_scheme("'prefer-dark'\n"), Some(Scheme::PatinaDark));
        assert_eq!(parse_gsettings_color_scheme("'prefer-light'\n"), Some(Scheme::PatinaLight));
        assert_eq!(parse_gsettings_color_scheme("'default'\n"), None);
        assert_eq!(parse_gsettings_color_scheme("prefer-dark"), Some(Scheme::PatinaDark));
        assert_eq!(parse_gsettings_color_scheme(""), None);
        assert_eq!(parse_gsettings_color_scheme("No such schema"), None);
    }

    #[test]
    fn gtk_theme_names() {
        assert_eq!(scheme_from_gtk_theme("'Adwaita'\n"), Some(Scheme::PatinaLight));
        assert_eq!(scheme_from_gtk_theme("'Adwaita-dark'\n"), Some(Scheme::PatinaDark));
        assert_eq!(scheme_from_gtk_theme("Yaru-DARK"), Some(Scheme::PatinaDark));
        assert_eq!(scheme_from_gtk_theme("Adwaita:dark"), Some(Scheme::PatinaDark));
        assert_eq!(scheme_from_gtk_theme("Yaru"), Some(Scheme::PatinaLight));
        assert_eq!(scheme_from_gtk_theme("''\n"), None);
        assert_eq!(scheme_from_gtk_theme("  "), None);
    }

    #[test]
    fn system_scheme_decision() {
        use Scheme::{PatinaDark as D, PatinaLight as L};
        let none = || None;
        let theme = |name: &'static str| move || Some(name.to_owned());
        let unused = || -> Option<String> { panic!("gtk-theme must not be queried") };
        // An explicit color-scheme wins.
        assert_eq!(scheme_from_hints(Some("'prefer-light'"), Some("Adwaita:dark"), unused), L);
        assert_eq!(scheme_from_hints(Some("'prefer-dark'"), Some("Adwaita"), unused), D);
        // $GTK_THEME comes next.
        assert_eq!(scheme_from_hints(None, Some("Adwaita:dark"), unused), D);
        assert_eq!(scheme_from_hints(None, Some("Adwaita-DARK"), unused), D);
        assert_eq!(scheme_from_hints(None, Some("Adwaita"), unused), L);
        assert_eq!(scheme_from_hints(Some("'default'\n"), Some("Adwaita-dark"), unused), D);
        // GNOME "Light" writes 'default': the gtk-theme setting decides.
        assert_eq!(scheme_from_hints(Some("'default'\n"), None, theme("'Adwaita'\n")), L);
        assert_eq!(scheme_from_hints(Some("'default'\n"), Some(""), theme("'Adwaita'\n")), L);
        assert_eq!(scheme_from_hints(Some("'default'\n"), None, theme("'Adwaita-dark'\n")), D);
        // No usable hint: dark.
        assert_eq!(scheme_from_hints(Some("'default'"), None, none), D);
        assert_eq!(scheme_from_hints(Some("'default'"), None, theme("''")), D);
        assert_eq!(scheme_from_hints(None, None, unused), D);
        assert_eq!(scheme_from_hints(None, Some(""), unused), D);
        // gsettings failed or gave an unknown answer: gtk-theme is not asked.
        assert_eq!(scheme_from_hints(Some("No such schema"), None, unused), D);
    }

    #[test]
    fn detection_returns_within_the_time_limit() {
        let started = Instant::now();
        let _ = detect_system_scheme();
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn explicit_setting_skips_detection() {
        assert_eq!(resolve_scheme(Some(Scheme::PatinaLight)), Scheme::PatinaLight);
        assert_eq!(resolve_scheme(Some(Scheme::PatinaDark)), Scheme::PatinaDark);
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
        assert_eq!(resolve(Color::Named(NamedColor::Red), &colors), rgb(9, 9, 9));
    }
}
