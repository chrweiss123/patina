// SPDX-License-Identifier: GPL-3.0-or-later
//! The accent colour setting (`appearance.accent`): empty (the scheme's own accent), a preset
//! name or `#rrggbb`. The setting feeds `ui::set_accent`; the tokens pull the colour until it is
//! readable on the surfaces of every scheme, and [`feedback`] shows what that gives.

use crate::present_view::text_input;
use iced::widget::{button, column, container, row};
use iced::{Alignment, Color, Element, Length};

use crate::colors::Scheme;
use crate::i18n::{fill, tr};
use crate::schemes::contrast_ratio;
use crate::ui;

/// The presets: id, English label (for `tr`) and colour. "Patina default" is the empty setting.
pub const PRESETS: [(&str, &str, [u8; 3]); 5] = [
    ("blue", "Blue", [0x4c, 0x8d, 0xff]),
    ("green", "Green", [0x2f, 0xb6, 0x7c]),
    ("violet", "Violet", [0x8f, 0x6b, 0xf2]),
    ("orange", "Orange", [0xf0, 0x8c, 0x2e]),
    ("rose", "Rose", [0xe5, 0x57, 0x8f]),
];

/// The id of the hex field (a slot of the focus ring).
const FIELD_ID: &str = "appearance.accent.hex";

/// The longest text that is looked at.
const MAX_CHARS: usize = 16;

/// The canonical form of a setting text: `""`, a preset id or `#rrggbb` in lower case.
/// `None`: not an accent.
pub fn normalize(text: &str) -> Option<String> {
    let text = text.trim();
    if text.chars().count() > MAX_CHARS {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.is_empty() || lower == "default" || lower == "patina" {
        return Some(String::new());
    }
    if PRESETS.iter().any(|(id, ..)| *id == lower) {
        return Some(lower);
    }
    let digits = lower.strip_prefix('#')?;
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{digits}"))
}

/// The colour of a (normalised) setting; `None`: the scheme's own.
pub fn rgb(setting: &str) -> Option<[u8; 3]> {
    if let Some((.., rgb)) = PRESETS.iter().find(|(id, ..)| *id == setting) {
        return Some(*rgb);
    }
    let digits = setting.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// Makes the setting the active accent (call after every change of the settings).
pub fn apply(setting: &str) {
    ui::set_accent(rgb(setting));
}

pub fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn color(rgb: [u8; 3]) -> Color {
    Color::from_rgb8(rgb[0], rgb[1], rgb[2])
}

fn to_rgb8(c: Color) -> [u8; 3] {
    let b = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    [b(c.r), b(c.g), b(c.b)]
}

/// What the tokens make of a chosen accent in `scheme`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feedback {
    pub chosen: [u8; 3],
    /// The fill colour (buttons, switches) after the adjustment.
    pub fill: [u8; 3],
    /// The accent as text on the card after the adjustment.
    pub text: [u8; 3],
    /// Contrast of `fill` and of `text` on the card.
    pub fill_ratio: f32,
    pub text_ratio: f32,
}

impl Feedback {
    /// The tokens changed the colour to keep it readable.
    pub fn adjusted(&self) -> bool {
        self.fill != self.chosen
    }
}

pub fn feedback(scheme: Scheme, chosen: [u8; 3]) -> Feedback {
    let look = ui::resolve(scheme, Some(color(chosen)), false);
    let a = &look.c.accent;
    Feedback {
        chosen,
        fill: to_rgb8(a.base),
        text: to_rgb8(a.text),
        fill_ratio: contrast_ratio(a.base, look.c.card),
        text_ratio: contrast_ratio(a.text, look.c.card),
    }
}

/// The message under the swatches.
pub fn feedback_text(f: &Feedback) -> String {
    let numbers = fill(
        tr("Contrast on cards: {fill}:1 for buttons, {text}:1 for text."),
        &[
            ("fill", &format!("{:.1}", f.fill_ratio)),
            ("text", &format!("{:.1}", f.text_ratio)),
        ],
    );
    if f.adjusted() {
        format!(
            "{} {numbers}",
            fill(
                tr("Adjusted to {color} so it stays readable."),
                &[("color", &hex(f.fill))]
            )
        )
    } else {
        format!("{} {numbers}", tr("Readable as chosen."))
    }
}

fn swatch<'a, M: Clone + 'a>(
    fill_color: Color,
    selected: bool,
    focused: bool,
    help: String,
    on_press: M,
) -> Element<'a, M> {
    let look = ui::tokens();
    let size = look.font.body * 2.0;
    let on = if contrast_ratio(fill_color, Color::BLACK) >= contrast_ratio(fill_color, Color::WHITE)
    {
        Color::BLACK
    } else {
        Color::WHITE
    };
    let inner: Element<'a, M> = if selected {
        container(ui::icon(ui::Name::Check, size * 0.55, on))
            .center(Length::Fill)
            .into()
    } else {
        column![].into()
    };
    let edge = if selected {
        look.c.text
    } else {
        look.c.border_strong
    };
    let swatch = button(
        container(inner)
            .width(size)
            .height(size)
            .style(ui::style::boxed(
                fill_color,
                edge,
                if selected { 2.0 } else { 1.0 },
                look.radius.pill,
            )),
    )
    .padding(0)
    .style(|_, _| button::Style::default())
    .on_press(on_press);
    ui::style::ring(
        crate::tip::tip(swatch, help, crate::tip::Position::Bottom),
        focused,
        look.radius.pill,
    )
}

/// The accent control: the default and the presets as swatches, a field for `#rrggbb` with live
/// feedback and "Reset". `setting` is the stored text, `typed` what waits in the field.
/// `set` stores a valid setting, `typing` keeps text that is no accent yet.
pub fn view<'a, M: Clone + 'static>(
    setting: &str,
    typed: Option<&str>,
    scheme: Scheme,
    set: impl Fn(String) -> M + Clone + 'a,
    typing: impl Fn(String) -> M + Clone + 'a,
) -> Element<'a, M> {
    let look = ui::tokens();
    let c = &look.c;
    let own = ui::resolve(scheme, None, false).c.accent.base;
    let mut swatches = row![swatch(
        own,
        setting.is_empty() && typed.is_none(),
        false,
        tr("Patina default").to_owned(),
        set(String::new()),
    )]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    for (id, label, value) in PRESETS {
        swatches = swatches.push(swatch(
            color(value),
            setting == id && typed.is_none(),
            false,
            tr(label).to_owned(),
            set(id.to_owned()),
        ));
    }
    let reset = set(String::new());
    let current = rgb(setting);
    let shown_text = typed
        .map(str::to_owned)
        .unwrap_or_else(|| current.map(hex).unwrap_or_default());
    let candidate = normalize(&shown_text).and_then(|n| rgb(&n));
    // A field of the focus ring: while it has the keyboard focus, the dialog leaves Enter, Space,
    // the arrows and "/" to it.
    let id = iced::widget::Id::from(FIELD_ID);
    let field = crate::focus::control(
        text_input("#rrggbb", &shown_text)
            .id(id.clone())
            .on_input(move |t| match normalize(&t) {
                Some(n) if !t.trim().is_empty() => set(n),
                _ => typing(t),
            })
            .size(look.font.body)
            .padding(look.space.s)
            .width(Length::Fixed(look.font.body * 9.0)),
        crate::focus::Spec::text(id),
        look.radius.m,
    );
    let mut controls = row![field].spacing(look.space.l).align_y(Alignment::Center);
    if !setting.is_empty() || typed.is_some() {
        controls = controls.push(ui::link(tr("Reset to default"), reset));
    }
    let mut body = column![swatches, controls].spacing(look.space.m);
    match candidate {
        Some(chosen) => {
            let f = feedback(scheme, chosen);
            let mut line = row![].spacing(look.space.s).align_y(Alignment::Center);
            if f.adjusted() {
                line = line.push(dot(color(f.chosen))).push(ui::icon(
                    ui::Name::ChevronRight,
                    14.0,
                    c.muted,
                ));
            }
            line = line.push(dot(color(f.fill)));
            body = body.push(line);
            body = body.push(ui::label(feedback_text(&f), look.font.small, c.muted));
        }
        None if typed.is_some() => {
            body = body.push(ui::label(
                tr("Enter a color as #rrggbb, for example #3b82f6."),
                look.font.small,
                c.danger.text,
            ));
        }
        None => {
            body = body.push(ui::label(
                tr("The accent of the color scheme. Pick one to replace it."),
                look.font.small,
                c.muted,
            ));
        }
    }
    body.into()
}

fn dot<'a, M: 'a>(color: Color) -> Element<'a, M> {
    let look = ui::tokens();
    let size = look.font.body * 1.2;
    container(column![])
        .width(size)
        .height(size)
        .style(ui::style::boxed(
            color,
            look.c.border_strong,
            1.0,
            look.radius.pill,
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemes::BUILT_IN;

    #[test]
    fn settings_are_normalised() {
        assert_eq!(normalize(""), Some(String::new()));
        assert_eq!(normalize("  Default "), Some(String::new()));
        assert_eq!(normalize("Blue"), Some("blue".to_owned()));
        assert_eq!(normalize("#ABCDEF"), Some("#abcdef".to_owned()));
        for bad in [
            "abcdef",
            "#abc",
            "#abcdeg",
            "#abcdef0",
            "red",
            "#",
            "javascript:1",
            "######",
        ] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
        assert_eq!(normalize(&"a".repeat(500)), None);
        assert_eq!(normalize("\u{202e}#abcdef"), None);
    }

    #[test]
    fn colours_come_from_presets_and_hex() {
        assert_eq!(rgb(""), None);
        assert_eq!(rgb("violet"), Some([0x8f, 0x6b, 0xf2]));
        assert_eq!(rgb("#0a0b0c"), Some([10, 11, 12]));
        assert_eq!(rgb("nonsense"), None);
        assert_eq!(hex([10, 11, 12]), "#0a0b0c");
    }

    #[test]
    fn every_accent_is_readable_in_every_scheme_and_adjusted_ones_say_so() {
        let mut adjusted = 0;
        for scheme in BUILT_IN {
            for chosen in [
                [0xff, 0xff, 0x00],
                [0x00, 0x00, 0x00],
                [0x80, 0x80, 0x80],
                [0x4c, 0x8d, 0xff],
            ] {
                let f = feedback(scheme, chosen);
                assert!(f.fill_ratio >= 3.0, "{scheme:?} {chosen:?}: {f:?}");
                assert!(f.text_ratio >= 4.5, "{scheme:?} {chosen:?}: {f:?}");
                if f.adjusted() {
                    adjusted += 1;
                    assert!(feedback_text(&f).contains(&hex(f.fill)));
                }
            }
        }
        // Yellow on a light card and black on a dark one cannot stay as they are.
        assert!(adjusted > 0);
    }

    #[test]
    fn the_control_builds_in_both_languages_with_every_state() {
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for (setting, typed) in [
                ("", None),
                ("blue", None),
                ("#ffff00", None),
                ("", Some("#12")),
            ] {
                let _: Element<'_, String> = view(setting, typed, Scheme::PatinaDark, |s| s, |s| s);
            }
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
