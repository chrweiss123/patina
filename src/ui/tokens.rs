// SPDX-License-Identifier: GPL-3.0-or-later
//! The resolved design tokens of the interface: one opaque, readable colour set per colour
//! scheme, an optional user accent, the spacing, radius and type scales (already multiplied by
//! the interface scale) and the motion durations.
//!
//! ```ignore
//! let look = ui::tokens();            // the active scheme, accent, scale and motion setting
//! let look = ui::resolve(scheme, accent, reduce_motion);   // any other combination (tests)
//! text("Hi").size(look.font.body).color(look.c.text)
//! ```
//!
//! Every colour is opaque (blocks never see an alpha to composite). Text colours are pulled
//! towards white or black until they reach WCAG AA (4.5:1) on every surface they appear on,
//! solid colours of controls and dots until they reach 3:1 (see [`Look::pairs`], which the test
//! checks for every built-in scheme with several accents). The tokens come from the scheme's
//! chrome (`theme::Tokens`) and the core tokens (`patina-tokens`, for the status hues); the
//! accent is the scheme's own unless the user chose one.

use std::time::Duration;

use iced::Color;

use crate::colors::Scheme;
use crate::schemes::contrast_ratio;
use crate::theme::{self, dim};

/// WCAG AA for text.
pub const AA_TEXT: f32 = 4.5;
/// WCAG for non-text parts (control edges, dots, the focus ring).
pub const AA_UI: f32 = 3.0;

/// Fill, text on that fill and the solid colour (dot, bar, icon) of one meaning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub solid: Color,
    pub soft: Color,
    /// Readable on `soft`, on the card and on the window.
    pub text: Color,
}

/// The accent and the states of a control that is filled with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accent {
    pub base: Color,
    pub hover: Color,
    pub pressed: Color,
    /// Text and icons on `base`, `hover` and `pressed`.
    pub on: Color,
    /// A selected row, an active segment, a soft button.
    pub soft: Color,
    /// The accent as text or an icon on the surfaces and on `soft`.
    pub text: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// Behind everything (window, sidebar).
    pub window: Color,
    /// Cards and dialogs.
    pub card: Color,
    /// Buttons, segmented tracks, hovered rows: a step above the card.
    pub raised: Color,
    /// Input fields and code areas: a step below the card.
    pub inset: Color,
    pub border: Color,
    pub border_strong: Color,
    pub divider: Color,
    /// Body text and headings.
    pub text: Color,
    /// Secondary text, hints, units. Still AA.
    pub muted: Color,
    /// Disabled text and icons: the only token that is not held to AA.
    pub disabled: Color,
    /// The dimming layer behind a dialog (give it an alpha of about 0.6 when drawing).
    pub scrim: Color,
    pub shadow: Color,
    /// The keyboard focus ring, 3:1 on the card and the window.
    pub focus: Color,
    pub accent: Accent,
    pub success: Tone,
    pub warning: Tone,
    pub danger: Tone,
    pub info: Tone,
    /// "Touch" (a security key is asked): the one purple.
    pub purple: Tone,
}

/// The spacing scale in logical pixels, multiplied by the interface scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub xxs: f32,
    pub xs: f32,
    pub s: f32,
    pub m: f32,
    pub l: f32,
    pub xl: f32,
    pub xxl: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radius {
    pub s: f32,
    pub m: f32,
    pub l: f32,
    /// Cards and dialogs.
    pub xl: f32,
    pub pill: f32,
}

/// Type sizes in logical pixels, multiplied by the interface scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub caption: f32,
    pub small: f32,
    pub body: f32,
    pub heading: f32,
    pub title: f32,
    pub mono: f32,
}

/// Durations of transitions. All zero when the user reduces motion; [`Motion::pulse`] then
/// stays at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    pub reduce: bool,
    pub fast: Duration,
    pub base: Duration,
    pub slow: Duration,
    /// One breath of the pulsing "Apply" button.
    pub pulse_period: Duration,
}

impl Motion {
    /// A gentle 0..1 wave for `elapsed` since the pulse began; always 0 (at rest) when motion
    /// is reduced. The caller ticks (`anim::TICK_INTERVAL`) only while something pulses.
    pub fn pulse(&self, elapsed: Duration) -> f32 {
        if self.reduce || self.pulse_period.is_zero() {
            return 0.0;
        }
        let turn = (elapsed.as_secs_f32() / self.pulse_period.as_secs_f32()).fract();
        0.5 - 0.5 * (turn * std::f32::consts::TAU).cos()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub c: Colors,
    pub space: Space,
    pub radius: Radius,
    pub font: Font,
    pub motion: Motion,
}

/// One text or part colour with the ground it must stand on, for the contrast test.
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub name: &'static str,
    pub fg: Color,
    pub bg: Color,
    pub min: f32,
}

// ---- Colour helpers ----

/// `a` towards `b` by `t` (0..1), opaque.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgb(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}

const WHITE: Color = Color::from_rgb(1.0, 1.0, 1.0);
const BLACK: Color = Color::from_rgb(0.0, 0.0, 0.0);

fn worst(fg: Color, grounds: &[Color]) -> f32 {
    grounds
        .iter()
        .map(|g| contrast_ratio(fg, *g))
        .fold(f32::MAX, f32::min)
}

/// `fg`, or the nearest colour towards white or black (whichever ends higher) that reaches
/// `min` on every ground; the extreme itself if none does before that.
pub fn readable(fg: Color, grounds: &[Color], min: f32) -> Color {
    if worst(fg, grounds) >= min {
        return fg;
    }
    let target = if worst(WHITE, grounds) >= worst(BLACK, grounds) {
        WHITE
    } else {
        BLACK
    };
    (1..=32)
        .map(|step| mix(fg, target, step as f32 / 32.0))
        .find(|c| worst(*c, grounds) >= min)
        .unwrap_or(target)
}

/// Opaque: `color` over `ground`.
fn flat(color: Color, ground: Color) -> Color {
    theme::over(color, ground)
}

fn tone(solid: Color, text: Color, card: Color, window: Color) -> Tone {
    let solid = readable(solid, &[card, window], AA_UI);
    let soft = mix(card, solid, 0.16);
    Tone {
        solid,
        soft,
        text: readable(text, &[soft, card, window], AA_TEXT),
    }
}

/// The tokens of `scheme` with the user's `accent` (`None`: the scheme's own).
pub fn resolve(scheme: Scheme, accent: Option<Color>, reduce_motion: bool) -> Look {
    resolve_def(
        scheme.tokens(),
        scheme.light(),
        scheme.semantic(),
        accent,
        reduce_motion,
    )
}

/// [`resolve`] for colours that are no registered scheme (the preview of the theme editor).
pub fn resolve_def(
    t: &theme::Tokens,
    light: bool,
    semantic: crate::schemes::Semantic,
    accent: Option<Color>,
    reduce_motion: bool,
) -> Look {
    let core = crate::tokens_iced::for_mode(crate::tokens_iced::mode_of(light));
    let k = &core.color;
    let rgb = |c: patina_tokens::Rgba| crate::tokens_iced::color(c);

    let window = flat(t.window, BLACK);
    let card = flat(t.card, window);
    let raised = flat(t.fill_button, card);
    let inset = flat(t.inset, card);
    let border = flat(t.line, card);
    let border_strong = flat(t.line_strong, card);
    let divider = flat(t.line_divider, card);

    // The accent and its states. `on` is the better of the scheme's own, white and black; the
    // states move away from `on`, so the contrast with it only grows.
    let base = readable(accent.unwrap_or(t.verdigris), &[card, window], AA_UI);
    let on = [t.on_verdigris, WHITE, BLACK]
        .into_iter()
        .max_by(|a, b| contrast_ratio(*a, base).total_cmp(&contrast_ratio(*b, base)))
        .unwrap_or(BLACK);
    let away = if worst(WHITE, &[on]) > worst(BLACK, &[on]) {
        WHITE
    } else {
        BLACK
    };
    let soft = mix(card, base, 0.16);
    let surfaces = [window, card, raised, inset, soft];
    let accent = Accent {
        base,
        hover: mix(base, away, 0.10),
        pressed: mix(base, away, 0.20),
        on,
        soft,
        text: readable(base, &surfaces, AA_TEXT),
    };

    // Body text keeps the scheme's own colour where it is readable and is pulled otherwise.
    let text = readable(flat(t.text, card), &surfaces, AA_TEXT);
    let muted = readable(flat(t.text_secondary, card), &surfaces, AA_TEXT);

    // A custom scheme may set a status colour itself: it is the dot and the text colour, and the
    // tokens pull both until they are readable.
    let status = |own: Option<Color>, solid: Color, text: Color| match own {
        Some(c) => {
            let c = flat(c, card);
            tone(c, c, card, window)
        }
        None => tone(solid, text, card, window),
    };
    let colors = Colors {
        window,
        card,
        raised,
        inset,
        border,
        border_strong,
        divider,
        text,
        muted,
        disabled: mix(card, muted, 0.55),
        scrim: flat(t.scrim, BLACK),
        shadow: flat(t.shadow, BLACK),
        focus: readable(flat(t.focus_ring, card), &[card, window, raised], AA_UI),
        accent,
        success: status(semantic.success, rgb(k.success), rgb(k.success_text)),
        warning: status(semantic.warning, rgb(k.yellow), rgb(k.yellow_text)),
        danger: status(semantic.danger, rgb(k.red), rgb(k.red_text)),
        info: status(semantic.info, rgb(k.info), rgb(k.info_text)),
        purple: tone(rgb(k.purple), rgb(k.purple_text), card, window),
    };

    let ms = |n: u64| {
        if reduce_motion {
            Duration::ZERO
        } else {
            Duration::from_millis(n)
        }
    };
    Look {
        c: colors,
        space: Space {
            xxs: dim::space_xxs(),
            xs: dim::space_xs(),
            s: dim::space_s(),
            m: dim::space_m(),
            l: dim::space_l(),
            xl: dim::space_xl(),
            xxl: dim::space_xxl(),
        },
        radius: Radius {
            s: dim::radius_small(),
            m: dim::scaled(8.0),
            l: dim::radius_button(),
            xl: dim::radius_card(),
            pill: dim::radius_pill(),
        },
        font: Font {
            caption: dim::font_caption(),
            small: dim::font_small(),
            body: dim::font_ui(),
            heading: dim::font_heading(),
            title: dim::font_title(),
            mono: dim::font_mono(),
        },
        motion: Motion {
            reduce: reduce_motion,
            fast: ms(90),
            base: ms(140),
            slow: ms(220),
            pulse_period: ms(1800),
        },
    }
}

impl Look {
    /// Every text/ground and part/ground pair the blocks draw, with the ratio it must reach.
    pub fn pairs(&self) -> Vec<Pair> {
        let c = &self.c;
        let mut out = Vec::new();
        let mut add = |name, fg, bg, min| out.push(Pair { name, fg, bg, min });
        for (n, bg) in [
            ("window", c.window),
            ("card", c.card),
            ("raised", c.raised),
            ("inset", c.inset),
            ("accent.soft", c.accent.soft),
        ] {
            add("text", c.text, bg, AA_TEXT);
            add("muted", c.muted, bg, AA_TEXT);
            add(n, c.accent.text, bg, AA_TEXT);
        }
        add("on accent", c.accent.on, c.accent.base, AA_TEXT);
        add("on accent hover", c.accent.on, c.accent.hover, AA_TEXT);
        add("on accent pressed", c.accent.on, c.accent.pressed, AA_TEXT);
        for bg in [c.window, c.card] {
            add("accent solid", c.accent.base, bg, AA_UI);
            add("focus ring", c.focus, bg, AA_UI);
        }
        add("focus ring on raised", c.focus, c.raised, AA_UI);
        for (name, tone) in [
            ("success", c.success),
            ("warning", c.warning),
            ("danger", c.danger),
            ("info", c.info),
            ("purple", c.purple),
        ] {
            add(name, tone.text, tone.soft, AA_TEXT);
            add(name, tone.text, c.card, AA_TEXT);
            add(name, tone.text, c.window, AA_TEXT);
            add(name, tone.solid, c.card, AA_UI);
            add(name, tone.solid, c.window, AA_UI);
        }
        out
    }
}

// ---- The active tokens ----

#[cfg(not(test))]
mod live {
    use super::Look;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Mutex;
    static ACCENT: AtomicU32 = AtomicU32::new(0);
    static REDUCE: AtomicBool = AtomicBool::new(false);
    static PREVIEW: Mutex<Option<Look>> = Mutex::new(None);
    pub fn preview() -> Option<Look> {
        PREVIEW.lock().ok().and_then(|look| *look)
    }
    pub fn set_preview(look: Option<Look>) {
        if let Ok(mut slot) = PREVIEW.lock() {
            *slot = look;
        }
    }
    pub fn accent() -> u32 {
        ACCENT.load(Ordering::Relaxed)
    }
    pub fn set_accent(v: u32) {
        ACCENT.store(v, Ordering::Relaxed);
    }
    pub fn reduce() -> bool {
        REDUCE.load(Ordering::Relaxed)
    }
    pub fn set_reduce(v: bool) {
        REDUCE.store(v, Ordering::Relaxed);
    }
}

// Tests run in parallel: each thread has its own values.
#[cfg(test)]
mod live {
    use super::Look;
    use std::cell::Cell;
    thread_local! {
        static ACCENT: Cell<u32> = const { Cell::new(0) };
        static REDUCE: Cell<bool> = const { Cell::new(false) };
        static PREVIEW: Cell<Option<Look>> = const { Cell::new(None) };
    }
    pub fn preview() -> Option<Look> {
        PREVIEW.with(Cell::get)
    }
    pub fn set_preview(look: Option<Look>) {
        PREVIEW.with(|slot| slot.set(look));
    }
    pub fn accent() -> u32 {
        ACCENT.with(Cell::get)
    }
    pub fn set_accent(v: u32) {
        ACCENT.with(|c| c.set(v));
    }
    pub fn reduce() -> bool {
        REDUCE.with(Cell::get)
    }
    pub fn set_reduce(v: bool) {
        REDUCE.with(|c| c.set(v));
    }
}

/// The user's accent colour (`None`: the scheme's own). Takes effect on the next view.
pub fn set_accent(rgb: Option<[u8; 3]>) {
    live::set_accent(rgb.map_or(0, |[r, g, b]| {
        0xff00_0000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
    }));
}

/// The user's accent, if one is set.
pub fn accent() -> Option<Color> {
    let v = live::accent();
    (v != 0).then(|| Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// Set when the user reduces motion (the animations setting is off or the system asks for it).
pub fn set_reduce_motion(reduce: bool) {
    live::set_reduce(reduce);
}

/// Whether motion is reduced: animations fall back to the resting state.
pub fn reduce_motion() -> bool {
    live::reduce()
}

/// The tokens of the active colour scheme, accent, interface scale and motion setting; while
/// the theme editor has a draft open, the draft's.
pub fn tokens() -> Look {
    live::preview().unwrap_or_else(|| resolve(crate::colors::scheme(), accent(), reduce_motion()))
}

/// Shows the interface with these tokens (the open draft of the theme editor) until it is set
/// to `None`. The caller sets it before every view, so it never outlives the page.
pub fn set_preview(look: Option<Look>) {
    live::set_preview(look);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemes::BUILT_IN;

    const ACCENTS: [Option<[u8; 3]>; 6] = [
        None,
        Some([0x6e, 0xa0, 0xff]),
        Some([0xff, 0xff, 0x00]),
        Some([0x00, 0x00, 0x00]),
        Some([0x80, 0x80, 0x80]),
        Some([0xd0, 0x30, 0x90]),
    ];

    fn accent_of(a: Option<[u8; 3]>) -> Option<Color> {
        a.map(|[r, g, b]| Color::from_rgb8(r, g, b))
    }

    #[test]
    fn every_pair_of_every_scheme_reaches_its_ratio() {
        for scheme in BUILT_IN {
            for accent in ACCENTS {
                for scale in [70, 100, 200] {
                    dim::with_ui_scale(scale, || {
                        let look = resolve(scheme, accent_of(accent), false);
                        for p in look.pairs() {
                            let ratio = contrast_ratio(p.fg, p.bg);
                            assert!(
                                ratio >= p.min,
                                "{scheme:?} accent {accent:?}: {} is {ratio:.2}, needs {}",
                                p.name,
                                p.min
                            );
                        }
                    });
                }
            }
        }
    }

    /// The contrast claims hold for accents nobody listed: a spread of corners and random
    /// colours (a fixed seed), every scheme.
    #[test]
    fn every_pair_reaches_its_ratio_for_random_accents() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut accents: Vec<[u8; 3]> = Vec::new();
        for r in [0, 1, 127, 128, 254, 255] {
            for g in [0, 1, 127, 128, 254, 255] {
                for b in [0, 1, 127, 128, 254, 255] {
                    accents.push([r, g, b]);
                }
            }
        }
        accents.extend((0..400).map(|_| {
            let n = next();
            [n as u8, (n >> 8) as u8, (n >> 16) as u8]
        }));
        for scheme in BUILT_IN {
            for accent in &accents {
                let look = resolve(scheme, accent_of(Some(*accent)), false);
                for p in look.pairs() {
                    let ratio = contrast_ratio(p.fg, p.bg);
                    assert!(
                        ratio >= p.min,
                        "{scheme:?} accent {accent:?}: {} is {ratio:.2}, needs {}",
                        p.name,
                        p.min
                    );
                }
            }
        }
    }

    #[test]
    fn the_tokens_follow_the_scheme_the_scale_and_the_accent() {
        let dark = resolve(Scheme::PatinaDark, None, false);
        let light = resolve(Scheme::PatinaLight, None, false);
        assert_ne!(dark.c.card, light.c.card);
        let blue = resolve(
            Scheme::PatinaDark,
            Some(Color::from_rgb8(0xd0, 0x30, 0x90)),
            false,
        );
        assert_ne!(dark.c.accent.base, blue.c.accent.base);
        // hover and pressed step away from `on`
        assert!(
            contrast_ratio(blue.c.accent.pressed, blue.c.accent.on)
                >= contrast_ratio(blue.c.accent.base, blue.c.accent.on)
        );
        let big = dim::with_ui_scale(200, || resolve(Scheme::PatinaDark, None, false));
        assert!(big.font.body > dark.font.body);
        assert!(big.space.m > dark.space.m);
    }

    #[test]
    fn reduced_motion_has_no_durations_and_no_pulse() {
        let calm = resolve(Scheme::PatinaDark, None, true);
        let live = resolve(Scheme::PatinaDark, None, false);
        assert!(calm.motion.base.is_zero() && calm.motion.reduce);
        assert_eq!(calm.motion.pulse(Duration::from_millis(900)), 0.0);
        assert!(!live.motion.base.is_zero());
        let half = live.motion.pulse_period / 2;
        assert!((live.motion.pulse(half) - 1.0).abs() < 0.01);
        assert!(live.motion.pulse(Duration::ZERO) < 0.01);
    }

    #[test]
    fn the_active_tokens_read_the_settings() {
        set_accent(Some([1, 2, 3]));
        set_reduce_motion(true);
        assert_eq!(accent(), Some(Color::from_rgb8(1, 2, 3)));
        assert!(tokens().motion.reduce);
        set_accent(None);
        set_reduce_motion(false);
        assert_eq!(accent(), None);
        assert!(!tokens().motion.reduce);
    }

    #[test]
    fn readable_pulls_a_failing_colour_and_keeps_a_good_one() {
        let ground = [Color::from_rgb(0.5, 0.5, 0.5)];
        let pulled = readable(Color::from_rgb(0.55, 0.55, 0.55), &ground, AA_TEXT);
        assert!(contrast_ratio(pulled, ground[0]) >= AA_TEXT);
        assert_eq!(readable(BLACK, &ground, AA_TEXT), BLACK);
    }
}
