// SPDX-License-Identifier: GPL-3.0-or-later
//! The colour schemes: the registry of built-in and custom schemes, and the
//! built-in definitions beyond Patina Dark and Light.
//!
//! A scheme is a [`SchemeDef`]: an id, a display name, a `light` flag, the UI colours
//! ([`Tokens`], see `theme`) and the terminal colours ([`Palette`], see `colors`).
//! [`Scheme`] is a small `Copy` handle to a definition; it is what the rest of the
//! program passes around (`colors::scheme()`, `theme::tokens_for`, the per-pane
//! palette of a profile).
//!
//! * Built-in schemes are `static`s. Patina Dark and Patina Light keep their values in
//!   `theme` and `colors`; the others are built here by [`build`] from a short [`Spec`]
//!   (the surfaces, the text ramp, the accents and a preset of alpha values), so that
//!   every scheme is complete and consistent.
//! * Custom schemes come from `$XDG_CONFIG_HOME/patina/themes/*.toml` (see `themefile`).
//!   Their definitions are leaked once (`&'static`, like the built-ins) so that
//!   `tokens()` can stay a plain reference. The leak is bounded: a definition that
//!   equals an earlier one reuses it, and at most [`MAX_LEAKED`] distinct definitions
//!   are created per run (editing a theme file over and over costs about 1 KB per
//!   distinct version). Past the limit a changed scheme needs a restart; the notice says so.
//! * The set of custom schemes is replaced as a whole when the themes folder changes.
//!
//! Ids: the built-ins are `patina-dark`, `patina-light`, `blue-white`, `deep-blue`,
//! `graphite`, `paper`, `high-contrast`; a custom scheme is `custom:<file name without
//! .toml>` (lower case). `system` is not a scheme but a setting (it follows the desktop
//! and always maps to the two Patina schemes).

use crate::colors::{Palette, PATINA_DARK, PATINA_LIGHT};
use crate::theme::{self, Tokens};
use alacritty_terminal::vte::ansi::Rgb;
use iced::Color;
use std::sync::Mutex;
#[cfg(not(test))]
use std::sync::RwLock;

/// Prefix of the id of a custom scheme.
pub const CUSTOM_PREFIX: &str = "custom:";
/// Most distinct custom definitions that are created in one run (see the module notes).
pub const MAX_LEAKED: usize = 512;

/// Everything that makes up a scheme.
#[derive(Debug, PartialEq)]
pub struct SchemeDef {
    pub id: &'static str,
    pub name: &'static str,
    /// Light schemes get dark-on-light treatment wherever something depends on it.
    pub light: bool,
    pub tokens: &'static Tokens,
    pub palette: &'static Palette,
    pub semantic: Semantic,
}

/// Status colours a custom scheme sets itself; `None`: the design tokens' own.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Semantic {
    pub success: Option<Color>,
    pub warning: Option<Color>,
    pub danger: Option<Color>,
    pub info: Option<Color>,
}

impl Semantic {
    pub const NONE: Semantic = Semantic {
        success: None,
        warning: None,
        danger: None,
        info: None,
    };
}

/// A handle to a scheme definition (see the module notes). Two handles are equal when they
/// point to the same definition; equal definitions are shared, so an unchanged scheme stays equal
/// across reloads and a changed one does not.
#[derive(Clone, Copy)]
pub struct Scheme(&'static SchemeDef);

impl PartialEq for Scheme {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}
impl Eq for Scheme {}

impl std::fmt::Debug for Scheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Scheme({})", self.0.id)
    }
}

#[allow(
    non_upper_case_globals,
    reason = "the constants stand in for enum variants and are named like them"
)]
impl Scheme {
    pub const PatinaDark: Scheme = Scheme(&DARK_DEF);
    pub const PatinaLight: Scheme = Scheme(&LIGHT_DEF);
    pub const BlueWhite: Scheme = Scheme(&BLUE_WHITE_DEF);
    pub const DeepBlue: Scheme = Scheme(&DEEP_BLUE_DEF);
    pub const Graphite: Scheme = Scheme(&GRAPHITE_DEF);
    pub const Paper: Scheme = Scheme(&PAPER_DEF);
    pub const HighContrast: Scheme = Scheme(&HIGH_CONTRAST_DEF);
}

impl Scheme {
    pub fn id(self) -> &'static str {
        self.0.id
    }
    pub fn name(self) -> &'static str {
        self.0.name
    }
    pub fn light(self) -> bool {
        self.0.light
    }
    pub fn tokens(self) -> &'static Tokens {
        self.0.tokens
    }
    pub fn palette(self) -> &'static Palette {
        self.0.palette
    }
    /// The status colours the scheme sets itself (custom schemes only).
    pub fn semantic(self) -> Semantic {
        self.0.semantic
    }
    #[cfg(test)]
    pub fn is_custom(self) -> bool {
        self.0.id.starts_with(CUSTOM_PREFIX)
    }
}

/// The built-in schemes, in the order the settings show them.
pub const BUILT_IN: [Scheme; 7] = [
    Scheme::PatinaDark,
    Scheme::PatinaLight,
    Scheme::BlueWhite,
    Scheme::DeepBlue,
    Scheme::Graphite,
    Scheme::Paper,
    Scheme::HighContrast,
];

#[cfg(not(test))]
static CUSTOM: RwLock<Vec<Scheme>> = RwLock::new(Vec::new());

// Tests run in parallel and each app or test loads its own set: one per test thread, so a
// count of the scheme cards never sees another test's schemes.
#[cfg(test)]
thread_local! {
    static CUSTOM: std::cell::RefCell<Vec<Scheme>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The custom schemes that are loaded now.
#[cfg(not(test))]
pub fn custom() -> Vec<Scheme> {
    CUSTOM.read().map(|list| list.clone()).unwrap_or_default()
}

/// The custom schemes that are loaded now (by this test thread).
#[cfg(test)]
pub fn custom() -> Vec<Scheme> {
    CUSTOM.with(|list| list.borrow().clone())
}

/// Replaces the set of custom schemes.
#[cfg(not(test))]
pub fn set_custom(list: Vec<Scheme>) {
    if let Ok(mut current) = CUSTOM.write() {
        *current = list;
    }
}

/// Replaces the set of custom schemes (of this test thread).
#[cfg(test)]
pub fn set_custom(list: Vec<Scheme>) {
    CUSTOM.with(|current| *current.borrow_mut() = list);
}

/// All schemes: the built-ins, then the custom ones.
pub fn all() -> Vec<Scheme> {
    let mut list = BUILT_IN.to_vec();
    list.extend(custom());
    list
}

/// The scheme with this id (ASCII case-insensitive).
pub fn find(id: &str) -> Option<Scheme> {
    let id = id.trim();
    BUILT_IN
        .iter()
        .copied()
        .chain(custom())
        .find(|scheme| scheme.id().eq_ignore_ascii_case(id))
}

/// The scheme in the registry that has the same id as `scheme` (a custom scheme that was edited
/// is a new definition with the old id). `None`: it is gone.
pub fn current_version(scheme: Scheme) -> Option<Scheme> {
    find(scheme.id())
}

// ---- Custom definitions: leaked once, shared when equal ----

static LEAKED: Mutex<Vec<Scheme>> = Mutex::new(Vec::new());

/// What a custom scheme is made of before it gets its `'static` home.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomDef {
    pub id: String,
    pub name: String,
    pub light: bool,
    pub tokens: Tokens,
    pub palette: Palette,
    pub semantic: Semantic,
}

/// Makes the definition a [`Scheme`]; an equal earlier one is reused. `None`: [`MAX_LEAKED`] is used up.
pub fn intern(def: CustomDef) -> Option<Scheme> {
    let mut leaked = LEAKED.lock().ok()?;
    if let Some(found) = leaked.iter().find(|scheme| {
        let d = scheme.0;
        d.id == def.id
            && d.name == def.name
            && d.light == def.light
            && *d.tokens == def.tokens
            && *d.palette == def.palette
            && d.semantic == def.semantic
    }) {
        return Some(*found);
    }
    if leaked.len() >= MAX_LEAKED {
        return None;
    }
    let scheme = Scheme(Box::leak(Box::new(SchemeDef {
        id: Box::leak(def.id.into_boxed_str()),
        name: Box::leak(def.name.into_boxed_str()),
        light: def.light,
        tokens: Box::leak(Box::new(def.tokens)),
        palette: Box::leak(Box::new(def.palette)),
        semantic: def.semantic,
    })));
    leaked.push(scheme);
    Some(scheme)
}

// ---- Stand-ins for schemes that are not there (now) ----

static MISSING: Mutex<Vec<Scheme>> = Mutex::new(Vec::new());
/// Most distinct stand-ins per run.
const MAX_MISSING: usize = 64;

/// Whether `id` has the shape of a custom scheme id (`custom:` and a file stem).
pub fn is_custom_id(id: &str) -> bool {
    id.strip_prefix(CUSTOM_PREFIX)
        .is_some_and(crate::themefile::stem_ok)
}

/// A stand-in for the custom scheme `id` that is not in the registry (its file is broken, renamed or
/// not there yet). It looks like Patina Dark but keeps the id, so a setting that names the scheme can be
/// written back unchanged and finds the real scheme again as soon as it is back (`current_version`).
/// `None` for an id that is no custom id, or when [`MAX_MISSING`] is used up.
pub fn placeholder(id: &str) -> Option<Scheme> {
    // Ids of files are lower case (see the module notes).
    let id = id.trim().to_ascii_lowercase();
    let id = id.as_str();
    if !is_custom_id(id) {
        return None;
    }
    let mut list = MISSING.lock().ok()?;
    if let Some(found) = list.iter().find(|scheme| scheme.0.id == id) {
        return Some(*found);
    }
    if list.len() >= MAX_MISSING {
        return None;
    }
    let scheme = Scheme(Box::leak(Box::new(SchemeDef {
        id: Box::leak(id.to_owned().into_boxed_str()),
        name: Box::leak(id[CUSTOM_PREFIX.len()..].to_owned().into_boxed_str()),
        light: false,
        tokens: &theme::DARK,
        palette: &PATINA_DARK,
        semantic: Semantic::NONE,
    })));
    list.push(scheme);
    Some(scheme)
}

/// Whether `scheme` is a stand-in made by [`placeholder`].
pub fn is_placeholder(scheme: Scheme) -> bool {
    MISSING
        .lock()
        .map(|list| list.contains(&scheme))
        .unwrap_or(false)
}

// ---- Patina Dark and Light ----

static DARK_DEF: SchemeDef = SchemeDef {
    id: "patina-dark",
    name: "Patina Dark",
    light: false,
    tokens: &theme::DARK,
    palette: &PATINA_DARK,
    semantic: Semantic::NONE,
};
static LIGHT_DEF: SchemeDef = SchemeDef {
    id: "patina-light",
    name: "Patina Light",
    light: true,
    tokens: &theme::LIGHT,
    palette: &PATINA_LIGHT,
    semantic: Semantic::NONE,
};

// ---- Building a scheme from a short description ----

const fn hex(v: u32) -> Color {
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const fn hexa(v: u32, alpha: f32) -> Color {
    Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, alpha)
}

const fn rgb(v: u32) -> Rgb {
    Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    }
}

/// The alpha values of the translucent tokens; one preset per kind of scheme.
pub struct Alphas {
    line_subtle: f32,
    line: f32,
    line_divider: f32,
    line_strong: f32,
    fill_subtle: f32,
    fill_faint: f32,
    fill_button: f32,
    fill_button_hover: f32,
    inset: f32,
    accent_soft: f32,
    accent_soft_strong: f32,
    accent_border: f32,
    accent_border_soft: f32,
    accent_glow: f32,
    copper_soft: f32,
    copper_border: f32,
    copper_border_soft: f32,
    copper_glow: f32,
    live_soft: f32,
    live_soft_strong: f32,
    info_soft: f32,
    shadow: f32,
}

/// As in Patina Dark.
const ALPHAS_DARK: Alphas = Alphas {
    line_subtle: 0.07,
    line: 0.10,
    line_divider: 0.08,
    line_strong: 0.16,
    fill_subtle: 0.06,
    fill_faint: 0.07,
    fill_button: 0.08,
    fill_button_hover: 0.13,
    inset: 0.18,
    accent_soft: 0.16,
    accent_soft_strong: 0.18,
    accent_border: 0.6,
    accent_border_soft: 0.5,
    accent_glow: 0.12,
    copper_soft: 0.18,
    copper_border: 0.7,
    copper_border_soft: 0.5,
    copper_glow: 0.12,
    live_soft: 0.16,
    live_soft_strong: 0.24,
    info_soft: 0.14,
    shadow: 0.55,
};

/// As in Patina Light.
const ALPHAS_LIGHT: Alphas = Alphas {
    line_subtle: 0.10,
    line: 0.14,
    line_divider: 0.10,
    line_strong: 0.26,
    fill_subtle: 0.06,
    fill_faint: 0.07,
    fill_button: 0.08,
    fill_button_hover: 0.13,
    inset: 0.05,
    accent_soft: 0.14,
    accent_soft_strong: 0.18,
    accent_border: 0.7,
    accent_border_soft: 0.55,
    accent_glow: 0.16,
    copper_soft: 0.16,
    copper_border: 0.7,
    copper_border_soft: 0.5,
    copper_glow: 0.14,
    live_soft: 0.12,
    live_soft_strong: 0.2,
    info_soft: 0.12,
    shadow: 0.22,
};

/// Strong lines and borders everywhere.
const ALPHAS_HIGH_CONTRAST: Alphas = Alphas {
    line_subtle: 0.35,
    line: 0.55,
    line_divider: 0.30,
    line_strong: 0.85,
    fill_subtle: 0.12,
    fill_faint: 0.14,
    fill_button: 0.16,
    fill_button_hover: 0.28,
    inset: 0.55,
    accent_soft: 0.22,
    accent_soft_strong: 0.30,
    accent_border: 0.95,
    accent_border_soft: 0.75,
    accent_glow: 0.25,
    copper_soft: 0.24,
    copper_border: 0.95,
    copper_border_soft: 0.75,
    copper_glow: 0.25,
    live_soft: 0.24,
    live_soft_strong: 0.34,
    info_soft: 0.22,
    shadow: 0.8,
};

/// A scheme in a nutshell: `0xRRGGBB` values and an alpha preset.
pub struct Spec {
    pub alphas: &'static Alphas,
    // Surfaces
    pub window: u32,
    pub pane: u32,
    pub pane_excluded: u32,
    pub card: u32,
    pub banner: u32,
    pub scrim: u32,
    pub scrim_alpha: f32,
    /// The colour of lines and neutral fills (they only differ in alpha).
    pub ink: u32,
    /// Base of the dark inset areas.
    pub inset: u32,
    // Text
    pub text: u32,
    pub text_secondary: u32,
    pub text_tertiary: u32,
    pub text_weak: u32,
    pub text_icon: u32,
    pub link: u32,
    pub link_hover: u32,
    // Accent (named verdigris in the tokens, which is the Patina one)
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_text: u32,
    pub on_accent: u32,
    pub focus_ring: u32,
    // Copper (broadcast)
    pub copper: u32,
    pub copper_hover: u32,
    pub copper_text: u32,
    pub copper_text_strong: u32,
    pub on_copper: u32,
    // Live and info
    pub live_text: u32,
    pub live_base: u32,
    pub info_text: u32,
    pub info_base: u32,
}

/// The tokens of a spec.
pub const fn build(s: &Spec) -> Tokens {
    let a = s.alphas;
    Tokens {
        window: hex(s.window),
        pane: hex(s.pane),
        pane_excluded: hex(s.pane_excluded),
        card: hex(s.card),
        scrim: hexa(s.scrim, s.scrim_alpha),
        banner: hex(s.banner),

        line_subtle: hexa(s.ink, a.line_subtle),
        line: hexa(s.ink, a.line),
        line_divider: hexa(s.ink, a.line_divider),
        line_strong: hexa(s.ink, a.line_strong),
        fill_subtle: hexa(s.ink, a.fill_subtle),
        fill_faint: hexa(s.ink, a.fill_faint),
        fill_button: hexa(s.ink, a.fill_button),
        fill_button_hover: hexa(s.ink, a.fill_button_hover),
        inset: hexa(s.inset, a.inset),

        text: hex(s.text),
        text_secondary: hex(s.text_secondary),
        text_tertiary: hex(s.text_tertiary),
        text_weak: hex(s.text_weak),
        text_icon: hex(s.text_icon),
        link: hex(s.link),
        link_hover: hex(s.link_hover),

        verdigris: hex(s.accent),
        verdigris_hover: hex(s.accent_hover),
        verdigris_text: hex(s.accent_text),
        verdigris_soft: hexa(s.accent, a.accent_soft),
        verdigris_soft_strong: hexa(s.accent, a.accent_soft_strong),
        verdigris_border: hexa(s.accent, a.accent_border),
        verdigris_border_soft: hexa(s.accent, a.accent_border_soft),
        verdigris_glow: hexa(s.accent, a.accent_glow),
        on_verdigris: hex(s.on_accent),
        focus_ring: hex(s.focus_ring),

        copper: hex(s.copper),
        copper_hover: hex(s.copper_hover),
        copper_text: hex(s.copper_text),
        copper_text_strong: hex(s.copper_text_strong),
        copper_soft: hexa(s.copper_text, a.copper_soft),
        copper_border: hexa(s.copper_text, a.copper_border),
        copper_border_soft: hexa(s.copper_text, a.copper_border_soft),
        copper_glow: hexa(s.copper_text, a.copper_glow),
        on_copper: hex(s.on_copper),

        live_text: hex(s.live_text),
        live_soft: hexa(s.live_base, a.live_soft),
        live_soft_strong: hexa(s.live_base, a.live_soft_strong),

        info_text: hex(s.info_text),
        info_soft: hexa(s.info_base, a.info_soft),

        shadow: hexa(0x000000, a.shadow),
    }
}

/// The copper of the dark Patina scheme (the broadcast colour stays recognisable in the dark schemes).
const COPPER_ON_DARK: (u32, u32, u32, u32) = (theme::COPPER_DARK, 0xc98a4b, 0xc98a4b, 0xe3b07a);
/// The copper of the light Patina scheme.
const COPPER_ON_LIGHT: (u32, u32, u32, u32) = (theme::COPPER_LIGHT, 0x764415, 0x764415, 0x6f3f12);

const DARK_NEUTRAL_INK: u32 = 0xf0f0f0;

// ---- Blue White (light) ----

const BLUE_WHITE_SPEC: Spec = Spec {
    alphas: &ALPHAS_LIGHT,
    window: 0xe1e8f2,
    pane: 0xf6f8fc,
    pane_excluded: 0xeaeff6,
    card: 0xffffff,
    banner: 0xd6e4fa,
    scrim: 0x101828,
    scrim_alpha: 0.42,
    ink: 0x18202f,
    inset: 0x18202f,
    text: 0x18202f,
    text_secondary: 0x39445a,
    text_tertiary: 0x4a566c,
    text_weak: 0x55617a,
    text_icon: 0x2a3448,
    link: 0x1a55b8,
    link_hover: 0x123f8c,
    accent: 0x2f6fd6,
    accent_hover: 0x1f5bc0,
    accent_text: 0x1a55b8,
    on_accent: 0xffffff,
    focus_ring: 0x1a55b8,
    copper: COPPER_ON_LIGHT.0,
    copper_hover: COPPER_ON_LIGHT.1,
    copper_text: COPPER_ON_LIGHT.2,
    copper_text_strong: COPPER_ON_LIGHT.3,
    on_copper: 0xffffff,
    live_text: 0xa52a1c,
    live_base: 0xc0392b,
    info_text: 0x0b6477,
    info_base: 0x0b6477,
};
static BLUE_WHITE_TOKENS: Tokens = build(&BLUE_WHITE_SPEC);
static BLUE_WHITE_PALETTE: Palette = Palette {
    foreground: rgb(0x18202f),
    background: rgb(BLUE_WHITE_SPEC.pane),
    cursor: rgb(theme::COPPER_LIGHT),
    selection: rgb(0xcfdffa),
    ansi: [
        rgb(0x18202f),
        rgb(0xb3261e),
        rgb(0x1b6e2c),
        rgb(0x7a5a00),
        rgb(0x1a55b8),
        rgb(0x8a2f8f),
        rgb(0x0b6477),
        rgb(0x55617a),
        rgb(0x5a6579),
        rgb(0xc13a2f),
        rgb(0x2a7a3a),
        rgb(0x8a6405),
        rgb(0x3a62a8),
        rgb(0x9c40a0),
        rgb(0x1c7388),
        rgb(0x0b0f18),
    ],
    search_match: rgb(0xf0dc92),
    search_match_active: rgb(theme::COPPER_LIGHT),
};
static BLUE_WHITE_DEF: SchemeDef = SchemeDef {
    id: "blue-white",
    name: "Blue White",
    light: true,
    tokens: &BLUE_WHITE_TOKENS,
    palette: &BLUE_WHITE_PALETTE,
    semantic: Semantic::NONE,
};

// ---- Deep Blue (dark) ----

const DEEP_BLUE_SPEC: Spec = Spec {
    alphas: &ALPHAS_DARK,
    window: 0x0a101e,
    pane: 0x0e1628,
    pane_excluded: 0x0c1322,
    card: 0x17223a,
    banner: 0x13253f,
    scrim: 0x04070f,
    scrim_alpha: 0.6,
    ink: 0xdbe6ff,
    inset: 0x000000,
    text: 0xe8eefa,
    text_secondary: 0xbfcbe0,
    text_tertiary: 0x9aa8c2,
    text_weak: 0x8493b0,
    text_icon: 0xcdd7ea,
    link: 0x8fb4ff,
    link_hover: 0xb8d0ff,
    accent: 0x4f86ee,
    accent_hover: 0x7aa5f5,
    accent_text: 0x8fb4ff,
    on_accent: 0x0a101e,
    focus_ring: 0x8fb4ff,
    copper: COPPER_ON_DARK.0,
    copper_hover: COPPER_ON_DARK.1,
    copper_text: COPPER_ON_DARK.2,
    copper_text_strong: COPPER_ON_DARK.3,
    on_copper: 0x0a101e,
    live_text: 0xff9a8f,
    live_base: 0xff7b6e,
    info_text: 0x7fd0e8,
    info_base: 0x5fb8d6,
};
static DEEP_BLUE_TOKENS: Tokens = build(&DEEP_BLUE_SPEC);
static DEEP_BLUE_PALETTE: Palette = Palette {
    foreground: rgb(0xe3eaf8),
    background: rgb(DEEP_BLUE_SPEC.pane),
    cursor: rgb(theme::COPPER_DARK),
    selection: rgb(0x1f3358),
    ansi: [
        rgb(0x5a6a90),
        rgb(0xff7b72),
        rgb(0x7ee08f),
        rgb(0xf0c674),
        rgb(0x7aa7ff),
        rgb(0xd49bf0),
        rgb(0x6fd6e6),
        rgb(0xcfd8ea),
        rgb(0x6b7aa0),
        rgb(0xff9a92),
        rgb(0xa0f0ac),
        rgb(0xffd98f),
        rgb(0x9cc0ff),
        rgb(0xe2b4ff),
        rgb(0x9aebf5),
        rgb(0xffffff),
    ],
    search_match: rgb(0x5a4a24),
    search_match_active: rgb(theme::COPPER_DARK),
};
static DEEP_BLUE_DEF: SchemeDef = SchemeDef {
    id: "deep-blue",
    name: "Deep Blue",
    light: false,
    tokens: &DEEP_BLUE_TOKENS,
    palette: &DEEP_BLUE_PALETTE,
    semantic: Semantic::NONE,
};

// ---- Graphite (dark, neutral grey) ----

const GRAPHITE_SPEC: Spec = Spec {
    alphas: &ALPHAS_DARK,
    window: 0x111111,
    pane: 0x1a1a1a,
    pane_excluded: 0x161616,
    card: 0x252525,
    banner: 0x1e2a30,
    scrim: 0x000000,
    scrim_alpha: 0.6,
    ink: DARK_NEUTRAL_INK,
    inset: 0x000000,
    text: 0xececec,
    text_secondary: 0xc6c6c6,
    text_tertiary: 0xa3a3a3,
    text_weak: 0x8f8f8f,
    text_icon: 0xd6d6d6,
    link: 0x7cc9e8,
    link_hover: 0xa8dcf0,
    accent: 0x3fa6cf,
    accent_hover: 0x66bde0,
    accent_text: 0x7cc9e8,
    on_accent: 0x111111,
    focus_ring: 0x7cc9e8,
    copper: COPPER_ON_DARK.0,
    copper_hover: COPPER_ON_DARK.1,
    copper_text: COPPER_ON_DARK.2,
    copper_text_strong: COPPER_ON_DARK.3,
    on_copper: 0x111111,
    live_text: 0xff9a8f,
    live_base: 0xff7b6e,
    info_text: 0x9ec5f0,
    info_base: 0x7fa7d6,
};
static GRAPHITE_TOKENS: Tokens = build(&GRAPHITE_SPEC);
static GRAPHITE_PALETTE: Palette = Palette {
    foreground: rgb(0xe4e4e4),
    background: rgb(GRAPHITE_SPEC.pane),
    cursor: rgb(theme::COPPER_DARK),
    selection: rgb(0x33424a),
    ansi: [
        rgb(0x6a6a6a),
        rgb(0xff7b72),
        rgb(0x7ee08f),
        rgb(0xf0c674),
        rgb(0x7aa7ff),
        rgb(0xd49bf0),
        rgb(0x6fd6e6),
        rgb(0xd0d0d0),
        rgb(0x757575),
        rgb(0xff9a92),
        rgb(0xa0f0ac),
        rgb(0xffd98f),
        rgb(0x9cc0ff),
        rgb(0xe2b4ff),
        rgb(0x9aebf5),
        rgb(0xffffff),
    ],
    search_match: rgb(0x5a4a24),
    search_match_active: rgb(theme::COPPER_DARK),
};
static GRAPHITE_DEF: SchemeDef = SchemeDef {
    id: "graphite",
    name: "Graphite",
    light: false,
    tokens: &GRAPHITE_TOKENS,
    palette: &GRAPHITE_PALETTE,
    semantic: Semantic::NONE,
};

// ---- Paper (light, neutral) ----

const PAPER_SPEC: Spec = Spec {
    alphas: &ALPHAS_LIGHT,
    window: 0xe2e2e2,
    pane: 0xf6f6f6,
    pane_excluded: 0xececec,
    card: 0xfdfdfd,
    banner: 0xe4e1f6,
    scrim: 0x101010,
    scrim_alpha: 0.42,
    ink: 0x1c1c1c,
    inset: 0x1c1c1c,
    text: 0x1c1c1c,
    text_secondary: 0x3d3d3d,
    text_tertiary: 0x4f4f4f,
    text_weak: 0x595959,
    text_icon: 0x2e2e2e,
    link: 0x4a3bb0,
    link_hover: 0x372a8a,
    accent: 0x5b4bc4,
    accent_hover: 0x4a3bb0,
    accent_text: 0x4a3bb0,
    on_accent: 0xffffff,
    focus_ring: 0x4a3bb0,
    copper: COPPER_ON_LIGHT.0,
    copper_hover: COPPER_ON_LIGHT.1,
    copper_text: COPPER_ON_LIGHT.2,
    copper_text_strong: COPPER_ON_LIGHT.3,
    on_copper: 0xffffff,
    live_text: 0xa52a1c,
    live_base: 0xc0392b,
    info_text: 0x1f5f99,
    info_base: 0x1f5f99,
};
static PAPER_TOKENS: Tokens = build(&PAPER_SPEC);
static PAPER_PALETTE: Palette = Palette {
    foreground: rgb(0x1c1c1c),
    background: rgb(PAPER_SPEC.pane),
    cursor: rgb(theme::COPPER_LIGHT),
    selection: rgb(0xdcd8f4),
    ansi: [
        rgb(0x1c1c1c),
        rgb(0xb3261e),
        rgb(0x1b6e2c),
        rgb(0x7a5a00),
        rgb(0x1a55b8),
        rgb(0x8a2f8f),
        rgb(0x0b6477),
        rgb(0x595959),
        rgb(0x626262),
        rgb(0xc13a2f),
        rgb(0x2a7a3a),
        rgb(0x8a6405),
        rgb(0x3a62a8),
        rgb(0x9c40a0),
        rgb(0x1c7388),
        rgb(0x000000),
    ],
    search_match: rgb(0xf0dc92),
    search_match_active: rgb(theme::COPPER_LIGHT),
};
static PAPER_DEF: SchemeDef = SchemeDef {
    id: "paper",
    name: "Paper",
    light: true,
    tokens: &PAPER_TOKENS,
    palette: &PAPER_PALETTE,
    semantic: Semantic::NONE,
};

// ---- High Contrast (dark) ----

const HIGH_CONTRAST_SPEC: Spec = Spec {
    alphas: &ALPHAS_HIGH_CONTRAST,
    window: 0x000000,
    pane: 0x000000,
    pane_excluded: 0x0a0a0a,
    card: 0x121212,
    banner: 0x001a33,
    scrim: 0x000000,
    scrim_alpha: 0.75,
    ink: 0xffffff,
    inset: 0x000000,
    text: 0xffffff,
    text_secondary: 0xf0f0f0,
    text_tertiary: 0xdcdcdc,
    text_weak: 0xc8c8c8,
    text_icon: 0xffffff,
    link: 0x80d4ff,
    link_hover: 0xb8e6ff,
    accent: 0xffd400,
    accent_hover: 0xffe55c,
    accent_text: 0xffd400,
    on_accent: 0x000000,
    focus_ring: 0xffffff,
    copper: 0xffa040,
    copper_hover: 0xffb866,
    copper_text: 0xffa040,
    copper_text_strong: 0xffc080,
    on_copper: 0x000000,
    live_text: 0xff9090,
    live_base: 0xff6b6b,
    info_text: 0x80d4ff,
    info_base: 0x80d4ff,
};
static HIGH_CONTRAST_TOKENS: Tokens = build(&HIGH_CONTRAST_SPEC);
static HIGH_CONTRAST_PALETTE: Palette = Palette {
    foreground: rgb(0xffffff),
    background: rgb(HIGH_CONTRAST_SPEC.pane),
    cursor: rgb(0xffa040),
    selection: rgb(0x1a3a8a),
    ansi: [
        rgb(0x7a7a7a),
        rgb(0xff6b6b),
        rgb(0x5cff7a),
        rgb(0xffe14d),
        rgb(0x6ea8ff),
        rgb(0xff80ff),
        rgb(0x4de8ff),
        rgb(0xe8e8e8),
        rgb(0x9a9a9a),
        rgb(0xff9090),
        rgb(0x90ffa4),
        rgb(0xfff080),
        rgb(0xa0c4ff),
        rgb(0xffb0ff),
        rgb(0x90f4ff),
        rgb(0xffffff),
    ],
    search_match: rgb(0x6b5900),
    search_match_active: rgb(0xffa040),
};
static HIGH_CONTRAST_DEF: SchemeDef = SchemeDef {
    id: "high-contrast",
    name: "High Contrast",
    light: false,
    tokens: &HIGH_CONTRAST_TOKENS,
    palette: &HIGH_CONTRAST_PALETTE,
    semantic: Semantic::NONE,
};

// ---- Contrast (WCAG 2.x) ----

fn channel(v: f32) -> f32 {
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Relative luminance of an opaque colour.
pub fn luminance(color: Color) -> f32 {
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG contrast ratio (1.0 .. 21.0) of two opaque colours; the order does not matter.
pub fn contrast_ratio(a: Color, b: Color) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// A terminal colour as an iced colour.
pub fn rgb_color(color: Rgb) -> Color {
    Color::from_rgb8(color.r, color.g, color.b)
}

/// An iced colour as a terminal colour (the alpha is dropped).
pub fn rgb_of(color: Color) -> Rgb {
    let byte = |channel: f32| (channel * 255.0).round() as u8;
    Rgb {
        r: byte(color.r),
        g: byte(color.g),
        b: byte(color.b),
    }
}

/// Which of the contrast rules a pair of colours of a scheme breaks. Used by the tests of the
/// built-ins and for the warning about a custom scheme (names only, no values). `ansi_to_check` selects the
/// ANSI colours to look at (a custom scheme is only held to the ones it changed).
pub fn low_contrast(
    scheme_light: bool,
    tokens: &Tokens,
    palette: &Palette,
    ansi_to_check: &[bool; 16],
) -> Vec<&'static str> {
    let mut low = Vec::new();
    let surfaces = [
        ("text on window", tokens.window),
        ("text on pane", tokens.pane),
        ("text on card", tokens.card),
    ];
    for (name, surface) in surfaces {
        if contrast_ratio(tokens.text, surface) < 4.5 {
            low.push(name);
        }
    }
    let fails_on_pane_or_card = |color: Color| {
        contrast_ratio(color, tokens.pane) < 4.5 || contrast_ratio(color, tokens.card) < 4.5
    };
    for (name, color) in [
        ("secondary text", tokens.text_secondary),
        ("accent text", tokens.verdigris_text),
        ("warning text", tokens.live_text),
    ] {
        if fails_on_pane_or_card(color) {
            low.push(name);
        }
    }
    let background = rgb_color(palette.background);
    if contrast_ratio(rgb_color(palette.foreground), background) < 4.5 {
        low.push("terminal text");
    }
    let mut ansi_low = false;
    for (index, color) in palette
        .ansi
        .iter()
        .enumerate()
        .filter(|(index, _)| ansi_to_check[*index])
    {
        // The colour that stands for the background (black on dark, white on light) only needs 3:1.
        let background_like = if scheme_light {
            index == 7 || index == 15
        } else {
            index == 0 || index == 8
        };
        let need = if background_like { 3.0 } else { 4.5 };
        ansi_low |= contrast_ratio(rgb_color(*color), background) < need;
    }
    if ansi_low {
        low.push("terminal colours");
    }
    low
}

/// Every built-in scheme at the default and the two extreme interface scales (for the view-building tests).
#[cfg(test)]
pub fn all_cases() -> Vec<(Scheme, u32)> {
    BUILT_IN
        .iter()
        .flat_map(|scheme| [100, 70, 200].map(|percent| (*scheme, percent)))
        .collect()
}

/// Every built-in scheme at the two extreme interface scales.
#[cfg(test)]
pub fn scale_cases() -> Vec<(Scheme, u32)> {
    BUILT_IN
        .iter()
        .flat_map(|scheme| [70, 200].map(|percent| (*scheme, percent)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::over;

    fn rgb8(c: Color) -> (u8, u8, u8) {
        (
            (c.r * 255.0).round() as u8,
            (c.g * 255.0).round() as u8,
            (c.b * 255.0).round() as u8,
        )
    }

    #[test]
    fn the_wcag_formula_matches_known_values() {
        let black = Color::BLACK;
        let white = Color::WHITE;
        assert!((contrast_ratio(black, white) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(white, black) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(white, white) - 1.0).abs() < 0.001);
        // #767676 on white is the classic 4.54:1.
        assert!((contrast_ratio(hex(0x767676), white) - 4.54).abs() < 0.02);
    }

    #[test]
    fn ids_and_names_are_unique_and_parse_back() {
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for scheme in BUILT_IN {
            assert!(ids.insert(scheme.id()), "duplicate id {}", scheme.id());
            assert!(
                names.insert(scheme.name()),
                "duplicate name {}",
                scheme.name()
            );
            assert_eq!(find(scheme.id()), Some(scheme));
            assert_eq!(find(&scheme.id().to_ascii_uppercase()), Some(scheme));
            assert!(!scheme.is_custom());
        }
        assert_eq!(find("nope"), None);
        assert_eq!(find("system"), None, "system is a setting, not a scheme");
    }

    #[test]
    fn the_light_flag_matches_the_surfaces() {
        for scheme in BUILT_IN {
            let t = scheme.tokens();
            let pane_is_light = luminance(t.pane) > 0.5;
            assert_eq!(scheme.light(), pane_is_light, "{}", scheme.id());
            // The terminal background is the pane colour.
            assert_eq!(
                rgb8(rgb_color(scheme.palette().background)),
                rgb8(t.pane),
                "{}",
                scheme.id()
            );
            let text_is_light = luminance(t.text) > 0.5;
            assert_eq!(text_is_light, !scheme.light(), "{}", scheme.id());
        }
    }

    #[test]
    fn built_in_schemes_are_complete() {
        for scheme in BUILT_IN {
            let t = scheme.tokens();
            // Opaque surfaces and text have alpha 1, the translucent ones a real alpha.
            for (name, c) in [
                ("window", t.window),
                ("pane", t.pane),
                ("card", t.card),
                ("text", t.text),
                ("accent text", t.verdigris_text),
            ] {
                assert_eq!(c.a, 1.0, "{}: {name} is opaque", scheme.id());
            }
            for (name, c) in [
                ("soft", t.verdigris_soft),
                ("shadow", t.shadow),
                ("scrim", t.scrim),
                ("live soft", t.live_soft),
            ] {
                assert!(
                    c.a > 0.0 && c.a < 1.0,
                    "{}: {name} is translucent",
                    scheme.id()
                );
            }
            let p = scheme.palette();
            assert_eq!(p.ansi.len(), 16);
            let mut distinct = std::collections::HashSet::new();
            for color in p.ansi {
                distinct.insert((color.r, color.g, color.b));
            }
            assert!(
                distinct.len() >= 15,
                "{}: the 16 ANSI colours are (nearly) all different",
                scheme.id()
            );
            assert_ne!(
                (p.selection.r, p.selection.g, p.selection.b),
                (p.background.r, p.background.g, p.background.b)
            );
            assert_ne!(
                (p.cursor.r, p.cursor.g, p.cursor.b),
                (p.background.r, p.background.g, p.background.b)
            );
        }
    }

    /// Schemes whose values predate the contrast rules and keep their look: the exceptions
    /// are listed per pair below, in `patina_originals_known_exceptions`.
    fn new_schemes() -> impl Iterator<Item = Scheme> {
        BUILT_IN
            .into_iter()
            .filter(|scheme| *scheme != Scheme::PatinaDark && *scheme != Scheme::PatinaLight)
    }

    #[test]
    fn the_new_schemes_hold_the_contrast_rules() {
        for scheme in new_schemes() {
            let (t, p) = (scheme.tokens(), scheme.palette());
            let id = scheme.id();
            let check = |name: &str, fg: Color, bg: Color, need: f32| {
                let ratio = contrast_ratio(fg, bg);
                assert!(ratio >= need, "{id}: {name} {ratio:.2} < {need}");
            };
            for (surface_name, surface) in
                [("window", t.window), ("pane", t.pane), ("card", t.card)]
            {
                check(&format!("text on {surface_name}"), t.text, surface, 4.5);
            }
            for (surface_name, surface) in [("pane", t.pane), ("card", t.card)] {
                check(
                    &format!("secondary on {surface_name}"),
                    t.text_secondary,
                    surface,
                    4.5,
                );
                check(
                    &format!("tertiary on {surface_name}"),
                    t.text_tertiary,
                    surface,
                    4.5,
                );
                check(
                    &format!("weak on {surface_name}"),
                    t.text_weak,
                    surface,
                    4.5,
                );
                check(
                    &format!("accent text on {surface_name}"),
                    t.verdigris_text,
                    surface,
                    4.5,
                );
                check(
                    &format!("danger on {surface_name}"),
                    t.live_text,
                    surface,
                    4.5,
                );
                check(&format!("link on {surface_name}"), t.link, surface, 4.5);
                check(
                    &format!("copper text on {surface_name}"),
                    t.copper_text,
                    surface,
                    4.5,
                );
                check(
                    &format!("info on {surface_name}"),
                    t.info_text,
                    surface,
                    4.5,
                );
            }
            check("text on accent fill", t.on_verdigris, t.verdigris, 4.5);
            check("text on copper fill", t.on_copper, t.copper, 4.5);
            let background = rgb_color(p.background);
            check("terminal text", rgb_color(p.foreground), background, 4.5);
            check(
                "text on the selection",
                rgb_color(p.foreground),
                rgb_color(p.selection),
                4.5,
            );
            for (index, color) in p.ansi.iter().enumerate() {
                // Black and bright black on a dark scheme (white and bright white on a light one)
                // stand for "almost the background": they only need 3:1 to stay visible.
                let background_like = if scheme.light() {
                    index == 7 || index == 15
                } else {
                    index == 0 || index == 8
                };
                let need = if background_like { 3.0 } else { 4.5 };
                check(
                    &format!("ANSI {index}"),
                    rgb_color(*color),
                    background,
                    need,
                );
            }
            assert!(
                low_contrast(scheme.light(), t, p, &[true; 16]).is_empty(),
                "{id}: {:?}",
                low_contrast(scheme.light(), t, p, &[true; 16])
            );
        }
    }

    #[test]
    fn high_contrast_reaches_seven_to_one_for_the_main_pairs() {
        let (t, p) = (
            Scheme::HighContrast.tokens(),
            Scheme::HighContrast.palette(),
        );
        for surface in [t.window, t.pane, t.card] {
            assert!(contrast_ratio(t.text, surface) >= 7.0);
        }
        for surface in [t.pane, t.card] {
            for color in [
                t.text_secondary,
                t.text_tertiary,
                t.text_weak,
                t.verdigris_text,
                t.live_text,
                t.link,
                t.copper_text,
                t.info_text,
            ] {
                assert!(
                    contrast_ratio(color, surface) >= 7.0,
                    "{color:?} on {surface:?}"
                );
            }
        }
        assert!(contrast_ratio(rgb_color(p.foreground), rgb_color(p.background)) >= 7.0);
        assert!(contrast_ratio(t.on_verdigris, t.verdigris) >= 7.0);
        // Everything but ANSI black on black reaches 7:1; the black is a dark grey that stays 4.5.
        for (index, color) in p.ansi.iter().enumerate() {
            let need = if index == 0 { 4.5 } else { 7.0 };
            assert!(
                contrast_ratio(rgb_color(*color), rgb_color(p.background)) >= need,
                "ANSI {index}"
            );
        }
        // Strong borders: lines are clearly visible on the black pane.
        assert!(over(t.line, t.card).r > 0.4);
    }

    /// Patina Dark and Light keep exactly the colours of the designs, so the rules are
    /// not enforced for them. This lists what falls short, so a change to it is noticed.
    #[test]
    fn patina_originals_known_exceptions() {
        let (t, p) = (Scheme::PatinaDark.tokens(), Scheme::PatinaDark.palette());
        // Dark: ANSI black is the tile colour (1.1:1), bright black 3.8:1; the chrome text holds.
        assert!(contrast_ratio(t.text_weak, t.card) >= 4.5);
        assert!(contrast_ratio(rgb_color(p.ansi[0]), rgb_color(p.background)) < 1.5);
        assert!(contrast_ratio(rgb_color(p.ansi[8]), rgb_color(p.background)) >= 3.0);
        // Light: everything holds.
        let (t, p) = (Scheme::PatinaLight.tokens(), Scheme::PatinaLight.palette());
        assert!(low_contrast(true, t, p, &[true; 16]).is_empty());
    }

    #[test]
    fn contrast_table_of_all_built_in_schemes() {
        // Not an assertion: prints the numbers for the stage report (cargo test -- --nocapture).
        for scheme in BUILT_IN {
            let (t, p) = (scheme.tokens(), scheme.palette());
            let r = |a: Color, b: Color| format!("{:.1}", contrast_ratio(a, b));
            let background = rgb_color(p.background);
            let ansi_min = p
                .ansi
                .iter()
                .enumerate()
                .map(|(i, c)| (i, contrast_ratio(rgb_color(*c), background)))
                .fold((0, f32::MAX), |m, x| if x.1 < m.1 { x } else { m });
            println!(
                "{:14} text {}/{}/{} sec {}/{} weak {}/{} accent {}/{} danger {}/{} term {} ansi-min {:.1} (#{})",
                scheme.id(),
                r(t.text, t.window),
                r(t.text, t.pane),
                r(t.text, t.card),
                r(t.text_secondary, t.pane),
                r(t.text_secondary, t.card),
                r(t.text_weak, t.pane),
                r(t.text_weak, t.card),
                r(t.verdigris_text, t.pane),
                r(t.verdigris_text, t.card),
                r(t.live_text, t.pane),
                r(t.live_text, t.card),
                r(rgb_color(p.foreground), background),
                ansi_min.1,
                ansi_min.0,
            );
        }
    }

    #[test]
    fn interning_shares_equal_definitions() {
        let def = |name: &str| CustomDef {
            id: "custom:t-intern".to_owned(),
            name: name.to_owned(),
            light: false,
            tokens: theme::DARK,
            palette: PATINA_DARK.clone(),
            semantic: Semantic::NONE,
        };
        let a = intern(def("One")).unwrap();
        let b = intern(def("One")).unwrap();
        assert_eq!(a, b);
        let c = intern(def("Two")).unwrap();
        assert_ne!(a, c);
        assert!(a.is_custom());
        assert_eq!(a.name(), "One");
    }

    #[test]
    fn custom_schemes_join_the_registry_and_leave_it() {
        let custom_scheme = intern(CustomDef {
            id: "custom:t-registry".to_owned(),
            name: "Registry Test".to_owned(),
            light: true,
            tokens: *Scheme::Paper.tokens(),
            palette: Scheme::Paper.palette().clone(),
            semantic: Semantic::NONE,
        })
        .unwrap();
        set_custom(vec![custom_scheme]);
        assert_eq!(all().len(), BUILT_IN.len() + 1);
        assert_eq!(find("CUSTOM:T-Registry"), Some(custom_scheme));
        assert_eq!(current_version(custom_scheme), Some(custom_scheme));
        set_custom(Vec::new());
        assert_eq!(find("custom:t-registry"), None);
        assert_eq!(current_version(custom_scheme), None);
        assert_eq!(all().len(), BUILT_IN.len());
    }
}
