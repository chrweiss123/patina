// SPDX-License-Identifier: GPL-3.0-or-later
//! The single source of design values: colors (per scheme), dimensions, shadows and
//! the shared widget styles.
//!
//! * Colors: [`tokens()`] returns the [`Tokens`] of the active scheme (set in
//!   `colors`). Widgets read them at draw time, like the terminal palette.
//!   Patina Dark and Patina Light are built from the design tokens of `patina-tokens`
//!   ([`from_core`], the values of the mockups; every text/background pair holds the
//!   contrast of the tests). The other built-in schemes and the theme files keep their
//!   own values. The field names are older than the tokens: `verdigris` is the primary
//!   accent, `copper` the broadcast (orange) accent, `live` the danger (red) colour.
//! * Dimensions: the functions in [`dim`] (radii, spacing, bar and control sizes,
//!   font sizes). Radii, the spacing scale and the type sizes are the tokens'; the
//!   functions apply the interface scale in one place.
//! * Shadows: [`shadow_overlay`] & co. return an `iced::Shadow`.
//! * Styles: [`container_style`], [`pane_style_in`], [`pill_style`], [`scrim_style`],
//!   [`button_style`] — ready-made closures for `.style(...)`.
//!
//! The terminal's ANSI colors, selection and search highlight stay in `colors`;
//! only the terminal background is shared with the pane color defined here.

use crate::colors::{self, Scheme};
use iced::widget::{button, container};
use iced::{Background, Border, Color, Shadow, Vector};

// ---- Raw values shared with the terminal palette (`colors`) ----

/// Pane background = terminal background.
pub const PANE_DARK: u32 = patina_tokens::Tokens::dark().color.pane.rgb();
pub const PANE_LIGHT: u32 = patina_tokens::Tokens::light().color.pane.rgb();
/// The broadcast accent (cursor, active search match, broadcast fill): the orange token.
pub const COPPER_DARK: u32 = patina_tokens::Tokens::dark().color.orange.rgb();
pub const COPPER_LIGHT: u32 = patina_tokens::Tokens::light().color.orange.rgb();

/// All design colors of one scheme. Fields with an alpha are meant to be drawn
/// over a surface; use [`over`] to resolve them (e.g. for contrast checks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    // Surfaces
    /// Window background (behind the panes and the title bar).
    pub window: Color,
    /// Pane background (and terminal background).
    pub pane: Color,
    /// Background of a pane that is left out of a broadcast.
    pub pane_excluded: Color,
    /// Cards, menus, dialogs and other overlays.
    pub card: Color,
    /// Dimming layer behind an overlay.
    pub scrim: Color,
    /// Background of the update banner.
    pub banner: Color,

    // Lines and neutral fills (all with alpha)
    /// Pane border (inactive).
    pub line_subtle: Color,
    /// Card/overlay border and control separators.
    pub line: Color,
    /// Dividers inside cards.
    pub line_divider: Color,
    /// Strong dashed/excluded border.
    pub line_strong: Color,
    /// Hover fill of ghost buttons, input fields.
    pub fill_subtle: Color,
    /// Neutral pills, window buttons, close buttons.
    pub fill_faint: Color,
    /// Secondary buttons.
    pub fill_button: Color,
    /// Secondary buttons, hovered.
    pub fill_button_hover: Color,
    /// Dark inset area inside a card (lists, code blocks).
    pub inset: Color,

    // Text
    pub text: Color,
    pub text_secondary: Color,
    /// Muted text and icons (shortcuts, hints, inactive tabs).
    pub text_tertiary: Color,
    /// Weakest readable text (paths in tabs, placeholder).
    pub text_weak: Color,
    /// Icons on neutral fills.
    pub text_icon: Color,
    /// Links; hovered links.
    pub link: Color,
    pub link_hover: Color,

    // Verdigris
    pub verdigris: Color,
    pub verdigris_hover: Color,
    /// Text and icons in verdigris.
    pub verdigris_text: Color,
    /// Soft fill (selected row, active toggle).
    pub verdigris_soft: Color,
    /// Active pills.
    pub verdigris_soft_strong: Color,
    /// Active pane border / focused input border.
    pub verdigris_border: Color,
    pub verdigris_border_soft: Color,
    /// Glow around the active pane.
    pub verdigris_glow: Color,
    /// Text on a verdigris fill.
    pub on_verdigris: Color,
    /// The keyboard focus ring around a control.
    pub focus_ring: Color,

    // Copper (broadcast)
    pub copper: Color,
    pub copper_hover: Color,
    pub copper_text: Color,
    /// Emphasised copper text (lighter on dark, darker on light).
    pub copper_text_strong: Color,
    pub copper_soft: Color,
    pub copper_border: Color,
    pub copper_border_soft: Color,
    pub copper_glow: Color,
    pub on_copper: Color,

    // Live / warning
    pub live_text: Color,
    pub live_soft: Color,
    pub live_soft_strong: Color,

    // Informational blue (Teleport pill)
    pub info_text: Color,
    pub info_soft: Color,

    // Shadows
    pub shadow: Color,
}

/// Patina Dark and Light: the design tokens as chrome colours. Surfaces step from the window
/// (bg) over the pane to the cards; lines are the border tokens; the soft fills are the
/// accents with an alpha, drawn over a surface.
pub const fn from_core(core: &patina_tokens::Tokens) -> Tokens {
    use crate::tokens_iced::{color as c, mix, with_alpha as ca};
    let k = &core.color;
    let light = matches!(core.mode, patina_tokens::Mode::Light);
    // (dark, light) alpha values.
    const fn pick(light: bool, dark: f32, lite: f32) -> f32 {
        if light {
            lite
        } else {
            dark
        }
    }
    let toward_text = if light { k.bg } else { k.text };
    Tokens {
        window: c(k.bg),
        pane: c(k.pane),
        pane_excluded: if light {
            mix(k.pane, k.border, 0.5)
        } else {
            mix(k.pane, k.shadow, 0.25)
        },
        card: c(if light { k.surface } else { k.surface_raised }),
        scrim: ca(k.scrim, pick(light, 0.6, 0.42)),
        banner: c(k.info_bg),

        line_subtle: c(k.border),
        line: c(k.border_strong),
        line_divider: c(k.border),
        line_strong: mix(k.border_strong, k.text, 0.25),
        fill_subtle: ca(k.text, 0.06),
        fill_faint: ca(k.text, 0.07),
        fill_button: ca(k.text, 0.08),
        fill_button_hover: ca(k.text, 0.13),
        inset: if light {
            ca(k.text, 0.05)
        } else {
            ca(k.shadow, 0.18)
        },

        text: c(k.text),
        text_secondary: mix(k.text, k.text_muted, 0.5),
        text_tertiary: c(k.text_muted),
        text_weak: c(k.text_muted),
        text_icon: c(k.text),
        link: c(k.accent),
        link_hover: c(k.accent_text),

        verdigris: c(k.accent),
        verdigris_hover: mix(k.accent, if light { k.bg } else { k.text }, 0.25),
        verdigris_text: c(k.accent),
        verdigris_soft: ca(k.accent, pick(light, 0.16, 0.14)),
        verdigris_soft_strong: ca(k.accent, 0.18),
        verdigris_border: ca(k.accent, pick(light, 0.6, 0.7)),
        verdigris_border_soft: ca(k.accent, pick(light, 0.5, 0.55)),
        verdigris_glow: ca(k.accent, pick(light, 0.12, 0.16)),
        on_verdigris: c(k.on_accent),
        focus_ring: c(k.accent),

        copper: c(k.orange),
        copper_hover: mix(k.orange, toward_text, 0.2),
        copper_text: c(if light { k.orange_text } else { k.orange }),
        copper_text_strong: c(k.orange_text),
        copper_soft: ca(k.orange, pick(light, 0.18, 0.16)),
        copper_border: ca(k.orange, 0.7),
        copper_border_soft: ca(k.orange, 0.5),
        copper_glow: ca(k.orange, pick(light, 0.12, 0.14)),
        on_copper: c(k.on_accent),

        live_text: c(k.red_text),
        live_soft: ca(k.red, pick(light, 0.16, 0.12)),
        live_soft_strong: ca(k.red, pick(light, 0.24, 0.2)),

        info_text: c(k.info_text),
        info_soft: ca(k.info, pick(light, 0.14, 0.12)),

        shadow: ca(k.shadow, pick(light, 0.55, 0.22)),
    }
}

/// Patina Dark.
pub static DARK: Tokens = from_core(&patina_tokens::Tokens::dark());

/// Patina Light.
pub static LIGHT: Tokens = from_core(&patina_tokens::Tokens::light());

/// The tokens of a given scheme, independent of the active one (for the scheme
/// preview cards in the settings).
pub fn tokens_for(scheme: Scheme) -> &'static Tokens {
    scheme.tokens()
}

/// The tokens of the active scheme.
pub fn tokens() -> &'static Tokens {
    tokens_for(colors::scheme())
}

/// `color` (with its alpha) drawn over the opaque `background`.
pub fn over(color: Color, background: Color) -> Color {
    let a = color.a;
    Color {
        r: color.r * a + background.r * (1.0 - a),
        g: color.g * a + background.g * (1.0 - a),
        b: color.b * a + background.b * (1.0 - a),
        a: 1.0,
    }
}

/// `color` with a different alpha.
pub fn with_alpha(color: Color, alpha: f32) -> Color {
    Color { a: alpha, ..color }
}

// ---- See-through terminal area ----

/// The see-through terminal area (setting `appearance.background_opacity`). Only the pane
/// bodies let the desktop through; bars, menus and the gaps between panes stay opaque.
///
/// A window can only be see-through if it was created so (on X11 it needs another visual),
/// and every window of a Patina is created alike: [`surface::start`] decides it once before
/// the first window, from the settings read at start. A later change between opaque and
/// see-through takes effect after a restart; a change between two see-through values at once.
pub mod surface {
    use std::sync::atomic::{AtomicU32, Ordering};

    const TRANSPARENT: u32 = 1;
    const BLUR: u32 = 2;

    // The window flags (bits above) and the opacity in percent. Tests get values per
    // thread, so parallel tests cannot disturb each other.
    #[cfg(not(test))]
    static FLAGS: AtomicU32 = AtomicU32::new(0);
    #[cfg(not(test))]
    static OPACITY: AtomicU32 = AtomicU32::new(100);
    #[cfg(test)]
    thread_local! {
        static FLAGS: AtomicU32 = const { AtomicU32::new(0) };
        static OPACITY: AtomicU32 = const { AtomicU32::new(100) };
    }

    /// Runs `f` with the window flags and the opacity.
    fn with<R>(f: impl FnOnce(&AtomicU32, &AtomicU32) -> R) -> R {
        #[cfg(not(test))]
        return f(&FLAGS, &OPACITY);
        #[cfg(test)]
        FLAGS.with(|flags| OPACITY.with(|opacity| f(flags, opacity)))
    }

    /// Decides once, before the first window, whether windows are created see-through
    /// (opacity below 100 %) and ask for blur (only then).
    pub fn start(opacity: u32, blur: bool) {
        let transparent = opacity < 100;
        let flags = if transparent {
            TRANSPARENT | if blur { BLUR } else { 0 }
        } else {
            0
        };
        set_flags(flags);
        set_opacity(opacity);
    }

    /// The opacity setting changed (applies at once in windows created see-through).
    pub fn set_opacity(percent: u32) {
        let percent = crate::config::clamp_opacity(percent);
        with(|_, opacity| opacity.store(percent, Ordering::Relaxed));
    }

    fn set_flags(value: u32) {
        with(|flags, _| flags.store(value, Ordering::Relaxed));
    }

    fn flags() -> u32 {
        with(|flags, _| flags.load(Ordering::Relaxed))
    }

    fn opacity() -> u32 {
        with(|_, opacity| opacity.load(Ordering::Relaxed))
    }

    /// New windows are created with an alpha channel.
    pub fn window_transparent() -> bool {
        flags() & TRANSPARENT != 0
    }

    /// New windows ask the compositor to blur what is behind them.
    pub fn window_blur() -> bool {
        flags() & BLUR != 0
    }

    /// The alpha of the pane bodies: the setting in see-through windows, else opaque.
    pub fn alpha() -> f32 {
        if window_transparent() {
            opacity() as f32 / 100.0
        } else {
            1.0
        }
    }

    /// The pane bodies let the desktop through right now.
    pub fn see_through() -> bool {
        alpha() < 1.0
    }
}

// ---- Dimensions ----

/// Design dimensions in logical pixels, multiplied by the interface scale (setting
/// `ui_scale`, default 100 %). The window system's scale factor (HiDPI) is applied by
/// iced to all logical pixels, so it needs no handling here; the terminal zoom changes
/// only the terminal font and leaves the interface alone.
pub mod dim {
    use crate::tokens_iced;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Smallest and largest interface scale in percent, and the step of the setting.
    pub const UI_SCALE_MIN: u32 = 70;
    pub const UI_SCALE_MAX: u32 = 200;
    pub const UI_SCALE_DEFAULT: u32 = 100;
    /// The percentage limited to the supported range.
    pub fn clamp_ui_scale(percent: u32) -> u32 {
        percent.clamp(UI_SCALE_MIN, UI_SCALE_MAX)
    }

    /// `value` scaled by `factor`. Identity at 1.0; otherwise rounded to half a
    /// logical pixel (a whole device pixel at 200 % window scale) so that sizes that
    /// are equal stay equal and nothing ends up at an arbitrary fraction.
    pub fn apply(value: f32, factor: f32) -> f32 {
        if factor == 1.0 {
            value
        } else {
            (value * factor * 2.0).round() / 2.0
        }
    }

    /// Like [`apply`], but a positive value never drops below one logical pixel
    /// (borders and hairlines must not vanish when shrinking).
    pub fn apply_hairline(value: f32, factor: f32) -> f32 {
        let scaled = apply(value, factor);
        if value > 0.0 {
            scaled.max(1.0)
        } else {
            scaled
        }
    }

    /// The active factor (the bits of an `f32`), set by the app and read while building,
    /// laying out and drawing. Tests get a value per thread, so parallel tests cannot disturb each other.
    #[cfg(not(test))]
    static FACTOR: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
    #[cfg(test)]
    thread_local! {
        static FACTOR: AtomicU32 = const { AtomicU32::new(0x3f80_0000) };
    }

    fn store(factor: f32) {
        #[cfg(not(test))]
        FACTOR.store(factor.to_bits(), Ordering::Relaxed);
        #[cfg(test)]
        FACTOR.with(|f| f.store(factor.to_bits(), Ordering::Relaxed));
    }

    fn load() -> f32 {
        #[cfg(not(test))]
        let bits = FACTOR.load(Ordering::Relaxed);
        #[cfg(test)]
        let bits = FACTOR.with(|f| f.load(Ordering::Relaxed));
        f32::from_bits(bits)
    }

    /// Makes `percent` (limited to the supported range) the interface scale; takes effect on the next view.
    pub fn set_ui_scale(percent: u32) {
        store(clamp_ui_scale(percent) as f32 / 100.0);
    }

    /// The active interface scale factor (1.0 = 100 %).
    pub fn ui_scale() -> f32 {
        load()
    }

    /// Runs `f` with the interface scale at `percent` and restores the previous one afterwards, even on a panic.
    #[cfg(test)]
    pub fn with_ui_scale<R>(percent: u32, f: impl FnOnce() -> R) -> R {
        struct Restore(f32);
        impl Drop for Restore {
            fn drop(&mut self) {
                store(self.0);
            }
        }
        let _restore = Restore(ui_scale());
        set_ui_scale(percent);
        f()
    }

    /// The one place that applies the interface scale to a design value.
    #[inline]
    pub fn scaled(value: f32) -> f32 {
        apply(value, ui_scale())
    }

    /// For borders and hairlines: scaled, but at least one logical pixel.
    #[inline]
    pub fn scaled_hairline(value: f32) -> f32 {
        apply_hairline(value, ui_scale())
    }

    macro_rules! dims {
        ($($(#[$doc:meta])* $name:ident = $value:expr;)*) => {
            $($(#[$doc])* #[inline] pub fn $name() -> f32 { scaled($value) })*
        };
    }

    dims! {
        // Radii
        radius_pane = tokens_iced::RADIUS.xl;
        radius_card = tokens_iced::RADIUS.xl;
        /// Large overlays (settings, host list).
        radius_card_large = tokens_iced::RADIUS.xl;
        /// Quick picker and confirmations.
        radius_card_medium = tokens_iced::RADIUS.xl;
        radius_button = tokens_iced::RADIUS.l;
        /// Tabs, header buttons, dialog buttons, list rows.
        radius_button_large = tokens_iced::RADIUS.l;
        radius_small = tokens_iced::RADIUS.m;
        /// Fully round (pills, window buttons).
        radius_pill = tokens_iced::RADIUS.pill;

        // Spacing scale
        space_xxs = tokens_iced::SPACE.xxs;
        space_xs = tokens_iced::SPACE.xs;
        space_s = tokens_iced::SPACE.s;
        space_m = tokens_iced::SPACE.m;
        space_l = tokens_iced::SPACE.l;
        space_xl = tokens_iced::SPACE.xl;
        space_xxl = tokens_iced::SPACE.xxl;

        // Window frame and header
        header_height = 48.0;
        /// Gap between the window edge / panes.
        pane_gap = 8.0;
        pane_padding_x = 14.0;
        pane_padding_y = 10.0;
        /// Height of the header row (pills, name) inside a pane, and the gap below it.
        pane_strip_row = 22.0;
        pane_strip_gap = 6.0;
        /// Width of the pane rename field.
        pane_name_input_width = 200.0;
        tab_height = 32.0;
        tab_padding_x = 12.0;
        tab_gap = 4.0;
        status_dot = 6.0;
        header_button = 34.0;
        tab_close_button = 22.0;
        new_tab_button = 30.0;
        /// The small arrow beside it that opens the menu of profiles.
        new_tab_menu_button = 18.0;
        window_button = 26.0;
        logo = 22.0;

        // Title bar
        /// Maximum width of a tab.
        tab_max_width = 200.0;
        /// Minimum width of a tab; with more tabs than fit, the strip scrolls.
        tab_min_width = 120.0;
        /// Width of a pinned tab (status dot and a short name).
        tab_pinned_width = 104.0;
        /// Pixels scrolled per wheel notch.
        wheel_step = 60.0;
        /// Room above and below the tabs inside the strip, so the active tab's shadow
        /// is not clipped by the scrollable.
        strip_margin = 6.0;
        /// Space between the logo and the first tab (on top of the row's spacing).
        tabs_inset = 10.0;
        /// Header padding on the left and right.
        bar_pad_left = 14.0;
        bar_pad_right = 10.0;
        /// Gap between the elements of the header row and between the controls.
        bar_gap = 6.0;
        /// Space on each side of the divider before the window buttons.
        bar_divider_margin = 6.0;
        bar_divider_height = 20.0;
        /// Width of the broadcast button while broadcast is on (icon and label).
        broadcast_wide = 200.0;
        broadcast_padding = 12.0;
        broadcast_icon = 16.0;
        /// Width of the invisible zones for resizing the window.
        resize_edge = 4.0;
        /// Side of the square bottom corner zones.
        resize_corner = 12.0;

        // Pills and rows
        pill_padding_x = 9.0;
        pill_padding_y = 3.0;
        menu_row_height = 34.0;
        list_row_height = 40.0;
        control_height = 36.0;
        field_height = 40.0;
        glow_width = 3.0;

        // Overlay widths
        search_width = 400.0;
        menu_width = 300.0;
        picker_width = 640.0;
        confirm_width = 460.0;
        settings_width = 1240.0;
        settings_sidebar_width = 240.0;
        host_list_width = 900.0;

        // Font sizes
        font_ui = tokens_iced::FONT.ui_size;
        font_small = tokens_iced::FONT.small;
        font_caption = 11.0;
        font_heading = 16.0;
        font_title = 20.0;
        font_mono = tokens_iced::FONT.mono_size;
    }

    /// Width of borders and lines (never below one logical pixel).
    #[inline]
    pub fn border_width() -> f32 {
        scaled_hairline(1.0)
    }

    /// Width of the keyboard focus ring.
    #[inline]
    pub fn focus_ring_width() -> f32 {
        scaled_hairline(2.0)
    }

    /// The room the ring takes around a control: its width and a gap of one pixel, so
    /// that the ring does not melt into a control of the same colour (a switch).
    #[inline]
    pub fn focus_ring_room() -> f32 {
        focus_ring_width() + scaled_hairline(1.0)
    }
}

/// Padding inside a pill (vertical, horizontal).
pub fn pill_padding() -> iced::Padding {
    iced::Padding::from([dim::pill_padding_y(), dim::pill_padding_x()])
}

// ---- Shadows ----

fn shadow(color: Color, y: f32, blur: f32) -> Shadow {
    Shadow {
        color,
        offset: Vector::new(0.0, dim::scaled(y)),
        blur_radius: dim::scaled(blur),
    }
}

/// Large dialogs (settings, pickers): `0 28px 64px`.
pub fn shadow_overlay() -> Shadow {
    shadow(tokens().shadow, 28.0, 64.0)
}

/// Context menu: `0 20px 48px`.
pub fn shadow_menu() -> Shadow {
    shadow(tokens().shadow, 20.0, 48.0)
}

/// Search bar and small floating cards: `0 18px 40px`.
pub fn shadow_card() -> Shadow {
    shadow(
        with_alpha(tokens().shadow, tokens().shadow.a * 0.9),
        18.0,
        40.0,
    )
}

/// The floating tab: `0 2px 8px`.
pub fn shadow_tab() -> Shadow {
    shadow(
        with_alpha(tokens().shadow, tokens().shadow.a * 0.45),
        2.0,
        8.0,
    )
}

/// A tab lifted while it is dragged: `0 8px 20px`.
pub fn shadow_tab_lifted() -> Shadow {
    shadow(
        with_alpha(tokens().shadow, tokens().shadow.a * 0.8),
        8.0,
        20.0,
    )
}

/// Bar docked at the bottom edge (broadcast input): shadow upwards, `0 -8px 24px`.
pub fn shadow_bar_bottom() -> Shadow {
    shadow(
        with_alpha(tokens().shadow, tokens().shadow.a * 0.55),
        -8.0,
        24.0,
    )
}

/// Glow around a highlighted pane (`0 0 0 3px` in the draft; iced shadows have
/// no spread, so a soft blur of the same reach stands in). The pane covers the
/// inner half of the blur, so the colour is strengthened to keep the ring visible.
pub fn glow(color: Color) -> Shadow {
    Shadow {
        color: with_alpha(color, (color.a * 2.5).min(1.0)),
        offset: Vector::ZERO,
        blur_radius: dim::glow_width() * 2.0,
    }
}

// ---- Container styles ----

fn border(color: Color, width: f32, radius: f32) -> Border {
    Border {
        color,
        width,
        radius: radius.into(),
    }
}

/// Which kind of surface a card is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Floating overlay with the large shadow.
    Overlay,
    /// Context menu.
    Menu,
    /// Small floating card (search bar).
    Floating,
    /// Docked bar (broadcast input) — copper border.
    BroadcastBar,
    /// Window background.
    Window,
}

/// Style for a card/overlay container with the given corner radius.
pub fn container_style(surface: Surface, radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| {
        let t = tokens();
        match surface {
            Surface::Window => container::Style {
                background: Some(Background::Color(t.window)),
                text_color: Some(t.text),
                ..container::Style::default()
            },
            _ => container::Style {
                background: Some(Background::Color(t.card)),
                text_color: Some(t.text),
                border: border(
                    if surface == Surface::BroadcastBar {
                        t.copper_border_soft
                    } else {
                        t.line
                    },
                    dim::border_width(),
                    radius,
                ),
                shadow: match surface {
                    Surface::Overlay => shadow_overlay(),
                    Surface::Menu => shadow_menu(),
                    Surface::Floating => shadow_card(),
                    Surface::BroadcastBar => shadow_bar_bottom(),
                    Surface::Window => Shadow::default(),
                },
                ..container::Style::default()
            },
        }
    }
}

/// The width of the bar of a vertical scroll area: iced's default 10 px, scaled.
pub fn scrollbar_width() -> f32 {
    dim::scaled(10.0)
}

/// The bar of a vertical scroll area ([`scrollbar_width`] wide).
pub fn scrollbar() -> iced::widget::scrollable::Scrollbar {
    iced::widget::scrollable::Scrollbar::new()
        .width(scrollbar_width())
        .scroller_width(scrollbar_width())
}

/// Direction of a vertical scroll area with the scaled [`scrollbar`].
pub fn scroll_vertical() -> iced::widget::scrollable::Direction {
    iced::widget::scrollable::Direction::Vertical(scrollbar())
}

/// A quiet scrollbar: no rail, a thin round scroller in a weak text colour that
/// firms up on hover and while dragged.
pub fn scrollbar_style(
    theme: &iced::Theme,
    status: iced::widget::scrollable::Status,
) -> iced::widget::scrollable::Style {
    use iced::widget::scrollable::Status;
    let mut style = iced::widget::scrollable::default(theme, status);
    let t = tokens();
    let firm = matches!(
        status,
        Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        } | Status::Dragged {
            is_vertical_scrollbar_dragged: true,
            ..
        }
    );
    for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
        rail.background = None;
        rail.border = Border::default();
        rail.scroller.background =
            Background::Color(with_alpha(t.text_weak, if firm { 0.8 } else { 0.4 }));
        rail.scroller.border = border(Color::TRANSPARENT, 0.0, dim::radius_pill());
    }
    style
}

/// The dimming layer behind overlays.
pub fn scrim_style(_: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(tokens().scrim)),
        ..container::Style::default()
    }
}

/// Look of a pane's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneKind {
    /// Unfocused.
    Normal,
    /// Focused: verdigris border with a soft glow.
    Active,
    /// Takes part in a broadcast: copper border with glow.
    Broadcast,
    /// Broadcasting and focused: the copper border at full strength.
    BroadcastFocused,
    /// Left out of a broadcast: dimmer, stronger line.
    Excluded,
}

#[cfg(test)]
pub fn pane_style(kind: PaneKind) -> impl Fn(&iced::Theme) -> container::Style {
    pane_style_in(kind, None)
}

/// Like the unscoped pane style, for a pane that is drawn in another scheme than the window
/// (its profile's): the pane's own surface follows that scheme, the rest of the window does not.
pub fn pane_style_in(
    kind: PaneKind,
    scheme: Option<Scheme>,
) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| {
        let t = scheme.map_or_else(tokens, tokens_for);
        let (mut background, line, mut shadow) = match kind {
            PaneKind::Normal => (t.pane, t.line_subtle, Shadow::default()),
            PaneKind::Active => (t.pane, t.verdigris_border, glow(t.verdigris_glow)),
            PaneKind::Broadcast => (t.pane, t.copper_border, glow(t.copper_glow)),
            PaneKind::BroadcastFocused => (t.pane, t.copper, glow(t.copper_glow)),
            PaneKind::Excluded => (t.pane_excluded, t.line_strong, Shadow::default()),
        };
        // A see-through body lets the desktop through; a glow would shine through it, so the
        // border alone shows the state.
        let alpha = surface::alpha();
        if alpha < 1.0 {
            background.a = alpha;
            shadow = Shadow::default();
        }
        container::Style {
            background: Some(Background::Color(background)),
            border: border(line, dim::border_width(), dim::radius_pane()),
            shadow,
            ..container::Style::default()
        }
    }
}

/// Color family of a pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillKind {
    Neutral,
    Verdigris,
    Copper,
    Live,
    Info,
    /// The status and severity colours of the design tokens (green, yellow, orange, purple).
    Success,
    Yellow,
    Orange,
    Red,
    Purple,
}

impl PillKind {
    /// The tone of the design tokens that has no field of its own in [`Tokens`].
    fn token_tone(self) -> Option<crate::tokens_iced::Tone> {
        use crate::tokens_iced::Tone;
        match self {
            PillKind::Success => Some(Tone::Success),
            PillKind::Yellow => Some(Tone::Yellow),
            PillKind::Orange => Some(Tone::Orange),
            PillKind::Red => Some(Tone::Red),
            PillKind::Purple => Some(Tone::Purple),
            _ => None,
        }
    }
}

/// The text colour of a hue that has no field in [`Tokens`] (the status and severity colours
/// of `patina-tokens`, light or dark as the scheme is), readable on the surfaces of its kind.
pub fn hue_text(kind: PillKind) -> Color {
    match kind.token_tone() {
        Some(tone) => crate::tokens_iced::tone_now(tone).1,
        None => pill_colors(kind).1,
    }
}

/// Background and text color of a pill.
pub fn pill_colors(kind: PillKind) -> (Color, Color) {
    if let Some(tone) = kind.token_tone() {
        return crate::tokens_iced::tone_now(tone);
    }
    let t = tokens();
    match kind {
        PillKind::Neutral => (t.fill_faint, t.text_tertiary),
        PillKind::Verdigris => (t.verdigris_soft_strong, t.verdigris_text),
        PillKind::Copper => (t.copper_soft, t.copper_text_strong),
        PillKind::Live => (t.live_soft, t.live_text),
        _ => (t.info_soft, t.info_text),
    }
}

/// A fully round label background.
pub fn pill_style(kind: PillKind) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| {
        let (background, text) = pill_colors(kind);
        container::Style {
            background: Some(Background::Color(background)),
            text_color: Some(text),
            border: border(Color::TRANSPARENT, 0.0, dim::radius_pill()),
            ..container::Style::default()
        }
    }
}

/// A small square-ish tag (list source: "Liste", "Verlauf"): like a pill with radius 6.
pub fn tag_style(kind: PillKind) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| {
        let (background, text) = pill_colors(kind);
        container::Style {
            background: Some(Background::Color(background)),
            text_color: Some(text),
            border: border(Color::TRANSPARENT, 0.0, dim::radius_small()),
            ..container::Style::default()
        }
    }
}

// ---- Button styles ----

/// Look of a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Verdigris fill, dark text.
    Primary,
    /// Copper fill (broadcast actions, "send anyway").
    Copper,
    /// Neutral fill.
    Secondary,
    /// No fill; subtle hover (icon buttons, menu rows).
    Ghost,
    /// Soft verdigris fill (toggled on: search, "Aa").
    Soft,
    /// Soft copper fill (toggled on: broadcast).
    SoftCopper,
    /// Warning color (close pane, destructive).
    Danger,
}

/// Style for a button with the standard radius (8).
pub fn button_style(kind: ButtonKind) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    button_style_with_radius(kind, dim::radius_button())
}

/// Style for a button with the given corner radius (8 standard, 9 in headers/dialogs,
/// fully round for window buttons).
pub fn button_style_with_radius(
    kind: ButtonKind,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let t = tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        // Any disabled button but a ghost keeps a faint box with a thin outline, so it still
        // reads as a button (a ghost button has no box; disabled it stays a weak label).
        let outline = if kind != ButtonKind::Ghost && status == button::Status::Disabled {
            border(t.line_strong, dim::border_width(), radius)
        } else {
            border(Color::TRANSPARENT, 0.0, radius)
        };
        let (background, text) = match (kind, status) {
            (ButtonKind::Ghost, button::Status::Disabled) => (Color::TRANSPARENT, t.text_weak),
            (_, button::Status::Disabled) => (over_alpha(t.fill_button, 0.5), t.text_weak),
            (ButtonKind::Primary, _) => (
                if hovered {
                    t.verdigris_hover
                } else {
                    t.verdigris
                },
                t.on_verdigris,
            ),
            (ButtonKind::Copper, _) => {
                (if hovered { t.copper_hover } else { t.copper }, t.on_copper)
            }
            (ButtonKind::Secondary, _) => (
                if hovered {
                    t.fill_button_hover
                } else {
                    t.fill_button
                },
                t.text,
            ),
            (ButtonKind::Ghost, _) => (
                if hovered {
                    t.fill_subtle
                } else {
                    Color::TRANSPARENT
                },
                if hovered { t.text } else { t.text_tertiary },
            ),
            (ButtonKind::Soft, _) => (
                if hovered {
                    t.verdigris_soft_strong
                } else {
                    t.verdigris_soft
                },
                t.verdigris_text,
            ),
            (ButtonKind::SoftCopper, _) => (
                if hovered {
                    t.copper_soft
                } else {
                    over_alpha(t.copper_soft, 0.85)
                },
                t.copper_text_strong,
            ),
            (ButtonKind::Danger, _) => (
                if hovered {
                    t.live_soft_strong
                } else {
                    t.live_soft
                },
                t.live_text,
            ),
        };
        button::Style {
            background: (background.a > 0.0).then_some(Background::Color(background)),
            text_color: text,
            border: outline,
            shadow: Shadow::default(),
            snap: false,
        }
    }
}

fn over_alpha(color: Color, factor: f32) -> Color {
    Color {
        a: color.a * factor,
        ..color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_the_identity_at_100_percent() {
        for value in [0.0, 0.28, 1.0, 1.5, 3.0, 6.0, 13.0, 17.5, 999.0, -8.0] {
            assert_eq!(dim::apply(value, 1.0), value);
            assert_eq!(dim::scaled(value), value);
            if value <= 0.0 || value >= 1.0 {
                assert_eq!(dim::apply_hairline(value, 1.0), value);
            }
        }
        assert_eq!(dim::ui_scale(), 1.0);
        assert_eq!(
            (
                dim::header_height(),
                dim::pane_gap(),
                dim::font_ui(),
                dim::border_width()
            ),
            (48.0, 8.0, 12.0, 1.0)
        );
    }

    #[test]
    fn scale_is_proportional_at_larger_factors() {
        dim::with_ui_scale(150, || {
            assert_eq!(dim::ui_scale(), 1.5);
            assert_eq!(
                (
                    dim::header_height(),
                    dim::pane_gap(),
                    dim::radius_pane(),
                    dim::font_ui()
                ),
                (72.0, 12.0, 18.0, 18.0)
            );
            assert_eq!(dim::menu_width(), 450.0);
        });
        dim::with_ui_scale(200, || {
            assert_eq!(
                (
                    dim::header_height(),
                    dim::pane_gap(),
                    dim::tab_height(),
                    dim::font_heading()
                ),
                (96.0, 16.0, 64.0, 32.0)
            );
            assert_eq!(dim::settings_width(), 2480.0);
            assert_eq!(dim::border_width(), 2.0);
        });
        assert_eq!(dim::header_height(), 48.0, "restored");
    }

    #[test]
    fn scaled_values_are_rounded_to_half_pixels_and_stay_ordered() {
        for percent in (dim::UI_SCALE_MIN..=dim::UI_SCALE_MAX).step_by(5) {
            let factor = percent as f32 / 100.0;
            let mut last = 0.0;
            for step in 0..=400 {
                let value = step as f32 * 0.5;
                let scaled = dim::apply(value, factor);
                assert_eq!(scaled * 2.0, (scaled * 2.0).round(), "{percent}% {value}");
                assert!(scaled >= last, "monotonic at {percent}% {value}");
                assert!(
                    (scaled - value * factor).abs() <= 0.25 + 1e-4,
                    "{percent}% {value} -> {scaled}"
                );
                // The same input always gives the same output.
                assert_eq!(scaled, dim::apply(value, factor));
                last = scaled;
            }
        }
    }

    #[test]
    fn hairlines_never_vanish() {
        for percent in (dim::UI_SCALE_MIN..=dim::UI_SCALE_MAX).step_by(10) {
            dim::with_ui_scale(percent, || {
                assert!(dim::border_width() >= 1.0, "{percent}");
                assert!(dim::scaled_hairline(1.5) >= 1.0);
                assert_eq!(dim::scaled_hairline(0.0), 0.0);
            });
        }
        dim::with_ui_scale(70, || assert_eq!(dim::border_width(), 1.0));
        dim::with_ui_scale(200, || assert_eq!(dim::border_width(), 2.0));
    }

    #[test]
    fn the_scale_is_limited_and_restored() {
        assert_eq!(dim::clamp_ui_scale(1), dim::UI_SCALE_MIN);
        assert_eq!(dim::clamp_ui_scale(1000), dim::UI_SCALE_MAX);
        assert_eq!(dim::clamp_ui_scale(130), 130);
        dim::with_ui_scale(5000, || assert_eq!(dim::ui_scale(), 2.0));
        dim::with_ui_scale(1, || assert_eq!(dim::ui_scale(), 0.7));
        let panicked = std::panic::catch_unwind(|| dim::with_ui_scale(150, || panic!("boom")));
        assert!(panicked.is_err());
        assert_eq!(dim::ui_scale(), 1.0, "a panic does not leak the scale");
    }

    #[test]
    fn shadows_and_glow_scale() {
        let base = (shadow_overlay(), glow(DARK.verdigris_glow));
        dim::with_ui_scale(200, || {
            let (shadow, glow) = (shadow_overlay(), glow(DARK.verdigris_glow));
            assert_eq!(shadow.blur_radius, 2.0 * base.0.blur_radius);
            assert_eq!(shadow.offset.y, 2.0 * base.0.offset.y);
            assert_eq!(glow.blur_radius, 2.0 * base.1.blur_radius);
        });
    }

    const SCHEMES: [(&str, &Tokens); 2] = [("dark", &DARK), ("light", &LIGHT)];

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

    /// WCAG contrast of two opaque colors.
    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    const fn hex(v: u32) -> Color {
        Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    const fn hexa(v: u32, alpha: f32) -> Color {
        Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, alpha)
    }

    fn rgb8(c: Color) -> (u8, u8, u8) {
        (
            (c.r * 255.0).round() as u8,
            (c.g * 255.0).round() as u8,
            (c.b * 255.0).round() as u8,
        )
    }

    #[test]
    fn alpha_compositing() {
        let white = hex(0xffffff);
        let black = hex(0x000000);
        assert_eq!(rgb8(over(hexa(0xffffff, 0.5), black)), (128, 128, 128));
        assert_eq!(over(hexa(0xff0000, 1.0), white), hex(0xff0000));
        assert_eq!(over(hexa(0xff0000, 0.0), white), white);
        assert_eq!(over(hexa(0x123456, 0.3), black).a, 1.0);
        assert_eq!(with_alpha(white, 0.25).a, 0.25);
    }

    #[test]
    fn dark_values_match_the_designs() {
        // The tokens are read off the mockups (`patina-tokens` holds the numbers).
        let d = &DARK;
        assert_eq!(rgb8(d.window), (0x0b, 0x12, 0x20));
        assert_eq!(rgb8(d.pane), (0x0d, 0x15, 0x26));
        assert_eq!(rgb8(d.card), (0x15, 0x20, 0x3a));
        assert_eq!(rgb8(d.text), (0xd7, 0xde, 0xea));
        assert_eq!(rgb8(d.text_tertiary), (0x8b, 0x97, 0xae));
        assert_eq!(rgb8(d.verdigris), (0x6e, 0xa0, 0xff));
        assert_eq!(rgb8(d.copper), (0xf2, 0x8c, 0x3a));
        assert_eq!(rgb8(d.live_text), (0xff, 0xb3, 0xb7));
        assert!((d.verdigris_soft.a - 0.16).abs() < 1e-6);
        assert!((d.live_soft.a - 0.16).abs() < 1e-6);
        assert!((d.scrim.a - 0.6).abs() < 1e-6);
        assert_eq!(rgb8(d.line), (0x26, 0x36, 0x5a));
        assert_eq!(rgb8(d.line_subtle), (0x1e, 0x2a, 0x44));
    }

    #[test]
    fn patina_schemes_are_the_tokens() {
        for (t, core) in [
            (&DARK, patina_tokens::Tokens::dark()),
            (&LIGHT, patina_tokens::Tokens::light()),
        ] {
            let c = core.color;
            let same = |a: Color, b: patina_tokens::Rgba| {
                assert_eq!(rgb8(a), (b.r, b.g, b.b));
            };
            same(t.window, c.bg);
            same(t.pane, c.pane);
            same(t.text, c.text);
            same(t.verdigris, c.accent);
            same(t.copper, c.orange);
            same(t.live_text, c.red_text);
            same(t.info_text, c.info_text);
            same(t.line_subtle, c.border);
        }
    }

    #[test]
    fn tokens_for_returns_each_scheme_regardless_of_the_active_one() {
        colors::set_scheme(Scheme::PatinaLight);
        assert_eq!(
            rgb8(tokens_for(Scheme::PatinaDark).window),
            (0x0b, 0x12, 0x20)
        );
        assert_eq!(rgb8(tokens().window), rgb8(LIGHT.window));
        colors::set_scheme(Scheme::PatinaDark);
        assert_eq!(rgb8(tokens_for(Scheme::PatinaLight).card), rgb8(LIGHT.card));
        assert_eq!(rgb8(tokens().card), rgb8(DARK.card));
        // The previews need all six key colors to differ between the schemes.
        let (d, l) = (
            tokens_for(Scheme::PatinaDark),
            tokens_for(Scheme::PatinaLight),
        );
        for (a, b) in [
            (d.window, l.window),
            (d.pane, l.pane),
            (d.card, l.card),
            (d.text, l.text),
            (d.verdigris, l.verdigris),
            (d.copper, l.copper),
        ] {
            assert_ne!(rgb8(a), rgb8(b));
        }
    }

    #[test]
    fn terminal_text_matches_the_design() {
        // The designs draw terminal text in #E9E3D9 (dark) and #2A1F1A (light).
        let p = &colors::PATINA_DARK;
        assert_eq!(
            (p.foreground.r, p.foreground.g, p.foreground.b),
            (0xe9, 0xe3, 0xd9)
        );
        let p = &colors::PATINA_LIGHT;
        assert_eq!(
            (p.foreground.r, p.foreground.g, p.foreground.b),
            (0x2a, 0x1f, 0x1a)
        );
    }

    #[test]
    fn dimensions_match_the_designs() {
        assert_eq!(dim::radius_pane(), 12.0);
        assert_eq!(dim::radius_card_large(), 12.0);
        assert_eq!(dim::radius_button(), 8.0);
        assert_eq!(dim::radius_button_large(), 8.0);
        assert_eq!(dim::header_height(), 48.0);
        assert_eq!(dim::tab_height(), 32.0);
        assert_eq!(dim::status_dot(), 6.0);
        assert_eq!(dim::font_ui(), 12.0);
        assert!(dim::radius_pill() >= 100.0);
        let shadow = shadow_overlay();
        assert_eq!((shadow.offset.y, shadow.blur_radius), (28.0, 64.0));
        assert!(shadow.color.a > 0.5);
        assert!(shadow_bar_bottom().offset.y < 0.0);
    }

    #[test]
    fn terminal_background_is_the_pane_color() {
        let rgb = |v: u32| alacritty_terminal::vte::ansi::Rgb {
            r: (v >> 16) as u8,
            g: (v >> 8) as u8,
            b: v as u8,
        };
        assert_eq!(colors::PATINA_DARK.background, rgb(PANE_DARK));
        assert_eq!(colors::PATINA_LIGHT.background, rgb(PANE_LIGHT));
        assert_eq!(colors::PATINA_DARK.cursor, rgb(COPPER_DARK));
        assert_eq!(colors::PATINA_LIGHT.cursor, rgb(COPPER_LIGHT));
    }

    /// Every text color on every surface it is used on.
    #[test]
    fn text_is_readable_on_surfaces() {
        for (name, t) in SCHEMES {
            let surfaces = [
                ("window", t.window),
                ("pane", t.pane),
                ("card", t.card),
                ("pane_excluded", t.pane_excluded),
            ];
            for (sname, surface) in surfaces {
                for (tname, text, min) in [
                    ("text", t.text, 7.0),
                    ("text_secondary", t.text_secondary, 7.0),
                    ("text_tertiary", t.text_tertiary, 4.5),
                    ("text_icon", t.text_icon, 7.0),
                    ("link", t.link, 4.5),
                    ("verdigris_text", t.verdigris_text, 4.5),
                    ("copper_text", t.copper_text, 4.5),
                    ("copper_text_strong", t.copper_text_strong, 4.5),
                    ("live_text", t.live_text, 4.5),
                    ("info_text", t.info_text, 4.5),
                ] {
                    let ratio = contrast(text, surface);
                    assert!(
                        ratio >= min,
                        "{name}: {tname} on {sname}: {ratio:.2} < {min}"
                    );
                }
                // The design's weak text (#8A8178) is 4.32:1 on the dark card: it only
                // carries shortcut hints there. Everywhere else it holds 4.5:1.
                let min = if name == "dark" && sname == "card" {
                    4.3
                } else {
                    4.5
                };
                let ratio = contrast(t.text_weak, surface);
                assert!(
                    ratio >= min,
                    "{name}: text_weak on {sname}: {ratio:.2} < {min}"
                );
            }
        }
    }

    /// The focus ring is a graphic that must stand out (3:1) on every surface it can sit on.
    #[test]
    fn focus_ring_stands_out_on_surfaces() {
        for (name, t) in SCHEMES {
            for (sname, surface) in [("window", t.window), ("pane", t.pane), ("card", t.card)] {
                let ratio = contrast(t.focus_ring, surface);
                assert!(
                    ratio >= 3.0,
                    "{name}: focus ring on {sname}: {ratio:.2} < 3"
                );
            }
        }
    }

    /// Text on tinted fills (soft backgrounds are drawn over a surface).
    #[test]
    fn text_is_readable_on_soft_fills() {
        for (name, t) in SCHEMES {
            for (sname, surface) in [("window", t.window), ("pane", t.pane), ("card", t.card)] {
                for (what, fill, text) in [
                    ("verdigris_soft", t.verdigris_soft, t.verdigris_text),
                    ("verdigris_soft", t.verdigris_soft, t.text),
                    (
                        "verdigris_soft_strong",
                        t.verdigris_soft_strong,
                        t.verdigris_text,
                    ),
                    ("copper_soft", t.copper_soft, t.copper_text_strong),
                    ("live_soft", t.live_soft, t.live_text),
                    ("live_soft_strong", t.live_soft_strong, t.live_text),
                    ("info_soft", t.info_soft, t.info_text),
                    ("fill_faint", t.fill_faint, t.text_tertiary),
                    ("fill_button", t.fill_button, t.text),
                    ("fill_button_hover", t.fill_button_hover, t.text),
                    ("fill_subtle", t.fill_subtle, t.text),
                    ("inset", t.inset, t.text_icon),
                ] {
                    let ratio = contrast(text, over(fill, surface));
                    assert!(
                        ratio >= 4.5,
                        "{name}: text on {what} over {sname}: {ratio:.2} < 4.5"
                    );
                }
            }
        }
    }

    #[test]
    fn text_on_solid_fills_is_readable() {
        for (name, t) in SCHEMES {
            let ratio = contrast(t.on_verdigris, t.verdigris);
            assert!(ratio >= 4.5, "{name}: on_verdigris {ratio:.2}");
            let ratio = contrast(t.on_verdigris, t.verdigris_hover);
            assert!(ratio >= 3.0, "{name}: on_verdigris (hover) {ratio:.2}");
            let ratio = contrast(t.on_copper, t.copper);
            assert!(ratio >= 4.5, "{name}: on_copper {ratio:.2}");
            let ratio = contrast(t.on_copper, t.copper_hover);
            assert!(ratio >= 3.0, "{name}: on_copper (hover) {ratio:.2}");
            let banner = contrast(t.text, t.banner);
            assert!(banner >= 7.0, "{name}: banner text {banner:.2}");
        }
    }

    #[test]
    fn surfaces_and_lines_are_distinguishable() {
        for (name, t) in SCHEMES {
            // The mockups part the pane from the window by a line (checked below) more than by tone.
            assert!(contrast(t.pane, t.window) > 1.01, "{name}: pane vs window");
            assert!(contrast(t.card, t.pane) > 1.01, "{name}: card vs pane");
            for (what, line) in [("line_subtle", t.line_subtle), ("line", t.line)] {
                assert!(
                    contrast(over(line, t.pane), t.pane) >= 1.1,
                    "{name}: {what} on pane"
                );
            }
            assert!(
                contrast(over(t.line, t.card), t.card) >= 1.1,
                "{name}: card border"
            );
            assert!(
                contrast(t.verdigris, t.pane) >= 3.0,
                "{name}: verdigris border"
            );
            assert!(contrast(t.copper, t.pane) >= 3.0, "{name}: copper border");
            assert!(t.scrim.a >= 0.4, "{name}: scrim dims");
        }
    }

    #[test]
    fn see_through_panes_have_no_glow() {
        let theme = iced::Theme::Dark;
        colors::set_scheme(Scheme::PatinaDark);
        // Opaque by default: the glow shows the focus.
        surface::start(100, true);
        assert!(!surface::window_transparent() && !surface::window_blur());
        let opaque = pane_style(PaneKind::Active)(&theme);
        assert_eq!(opaque.background, Some(Background::Color(DARK.pane)));
        assert_ne!(opaque.shadow, Shadow::default());
        // A window created see-through: the body gets the alpha, the glow goes.
        surface::start(80, true);
        assert!(surface::window_transparent() && surface::window_blur());
        for kind in [PaneKind::Active, PaneKind::Broadcast, PaneKind::Excluded] {
            let style = pane_style(kind)(&theme);
            let Some(Background::Color(color)) = style.background else {
                panic!("{kind:?}: no background");
            };
            assert!((color.a - 0.8).abs() < 1e-6, "{kind:?}");
            assert_eq!(style.shadow, Shadow::default(), "{kind:?}");
        }
        // Back to 100 % in that window: opaque again at once.
        surface::set_opacity(100);
        assert!(!surface::see_through());
        // Below 100 % in a window created opaque has no effect (it has no alpha channel).
        surface::start(100, false);
        surface::set_opacity(50);
        assert_eq!(surface::alpha(), 1.0);
        // Blur only comes with a see-through window; the value is kept within the limits.
        surface::start(10, false);
        assert!(!surface::window_blur());
        assert!((surface::alpha() - 0.3).abs() < 1e-6);
        surface::start(100, false);
    }

    #[test]
    fn styles_follow_the_active_scheme() {
        let theme = iced::Theme::Dark;
        colors::set_scheme(Scheme::PatinaDark);
        let dark = pane_style(PaneKind::Active)(&theme);
        colors::set_scheme(Scheme::PatinaLight);
        let light = pane_style(PaneKind::Active)(&theme);
        colors::set_scheme(Scheme::PatinaDark);
        assert_ne!(dark.background, light.background);
        assert_eq!(dark.border.radius, dim::radius_pane().into());
        let primary = button_style(ButtonKind::Primary)(&theme, button::Status::Active);
        assert_eq!(primary.background, Some(Background::Color(DARK.verdigris)));
        let disabled = button_style(ButtonKind::Primary)(&theme, button::Status::Disabled);
        assert_eq!(
            disabled.background,
            Some(Background::Color(over_alpha(DARK.fill_button, 0.5)))
        );
        // A disabled button has a thin outline; enabled ones and a disabled ghost have none.
        assert_eq!(disabled.border.color, DARK.line_strong);
        assert_eq!(disabled.border.width, dim::border_width());
        assert_eq!(primary.border.width, 0.0);
        let ghost = button_style(ButtonKind::Ghost)(&theme, button::Status::Disabled);
        assert!(ghost.background.is_none());
        assert_eq!(ghost.border.width, 0.0);
        let (bg, fg) = pill_colors(PillKind::Live);
        assert_eq!((bg, fg), (DARK.live_soft, DARK.live_text));
    }
}
