// SPDX-License-Identifier: GPL-3.0-or-later
//! Wide characters and fallback fonts as drawn: emoji, CJK and Hangul characters in a pane,
//! rasterised by the software renderer (the harness's painter).
//!
//! For each character:
//! * `font`: shaped as Patina draws it (the terminal font, or a colour emoji font it picks for
//!   emoji, see `view::emoji_font`), the glyph comes from another installed font (the bundled
//!   JetBrains Mono has none of them) of the expected kind (Noto Color Emoji, Noto CJK), and it
//!   is a real glyph, not the empty box;
//! * `inside`: its ink stays inside its two cells. The cells are found by drawing them in
//!   reverse video (their background fills exactly the cells), the ink by drawing the
//!   character; both against the same screen without them;
//! * `wide`: the ink is wider than one cell (the character uses its two cells);
//! * `colour`: emoji are drawn in colour (from the colour font).
//!
//! The CI job installs fonts-noto-color-emoji and fonts-noto-cjk; without them the test is
//! skipped, or fails with `PATINA_CONFORMANCE_REQUIRE=1`.

use std::time::Duration;

use iced::advanced::graphics::text::cosmic_text::{
    fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping,
};
use iced::advanced::graphics::text::font_system;

use super::{report, required, Checks, Conf};
use crate::fonts::TERMINAL_FAMILY;
use crate::stress::WINDOW;

/// (case, character, part of the expected font's family name, colour expected).
const SAMPLES: &[(&str, &str, &str, bool)] = &[
    ("emoji-grinning", "\u{1f600}", "Emoji", true),
    ("emoji-party", "\u{1f389}", "Emoji", true),
    ("cjk-sun", "\u{65e5}", "CJK", false),
    ("cjk-book", "\u{672c}", "CJK", false),
    ("hangul", "\u{d55c}", "CJK", false),
];

/// The families the samples need (parts of the names, as in `SAMPLES`).
const NEEDED: &[&str] = &["Emoji", "CJK"];

/// Pixels a glyph's anti-aliased edge may reach beyond its cells.
const SLACK: usize = 1;

/// A channel must differ by more than this for a pixel to count as ink.
const INK: u8 = 16;

/// A rectangle of pixels, edges included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Rect {
    fn width(self) -> usize {
        self.right - self.left + 1
    }

    /// Whether `inner` lies inside, give or take `slack` pixels.
    fn holds(self, inner: Rect, slack: usize) -> bool {
        inner.left + slack >= self.left
            && inner.top + slack >= self.top
            && inner.right <= self.right + slack
            && inner.bottom <= self.bottom + slack
    }
}

/// The smallest rectangle around the pixels (RGBA, `width` a row) that differ between
/// `before` and `after` by more than `threshold` in some channel.
fn changed(before: &[u8], after: &[u8], width: usize, threshold: u8) -> Option<Rect> {
    let mut rect: Option<Rect> = None;
    for (index, (old, new)) in before
        .chunks_exact(4)
        .zip(after.chunks_exact(4))
        .enumerate()
    {
        if old
            .iter()
            .zip(new)
            .all(|(a, b)| a.abs_diff(*b) <= threshold)
        {
            continue;
        }
        let (x, y) = (index % width, index / width);
        rect = Some(match rect {
            None => Rect {
                left: x,
                top: y,
                right: x,
                bottom: y,
            },
            Some(rect) => Rect {
                left: rect.left.min(x),
                top: rect.top.min(y),
                right: rect.right.max(x),
                bottom: rect.bottom.max(y),
            },
        });
    }
    rect
}

/// Pixels inside `rect` of `frame` that are clearly coloured (not grey).
fn coloured_pixels(frame: &[u8], width: usize, rect: Rect) -> usize {
    (rect.top..=rect.bottom)
        .flat_map(|y| (rect.left..=rect.right).map(move |x| (y * width + x) * 4))
        .filter_map(|at| frame.get(at..at + 3))
        .filter(|rgb| {
            let max = rgb.iter().max().copied().unwrap_or(0);
            let min = rgb.iter().min().copied().unwrap_or(0);
            max - min > 60
        })
        .count()
}

/// The first family name of every installed face.
fn families(system: &FontSystem) -> Vec<String> {
    system
        .db()
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect()
}

/// The family Patina asks for when it draws `text` in two cells: a colour emoji font for an
/// emoji, else the terminal font.
fn drawn_family(text: &str) -> &'static str {
    match crate::view::emoji_font(text, 2).map(|font| font.family) {
        Some(iced::font::Family::Name(name)) => name,
        _ => TERMINAL_FAMILY,
    }
}

/// The family of the face `text` is drawn from when shaped as Patina draws it (see
/// [`drawn_family`]), whether that is the terminal font, and whether the glyph is a real one
/// (`None`: not shaped at all). Nothing panics while the font system is held.
fn fallback(text: &str) -> Option<(String, bool, bool)> {
    let _ = crate::view::measure_cell(14.0);
    // Before the font system is held: looking for the emoji font takes it too.
    let family = drawn_family(text);
    let mut guard = font_system().write().ok()?;
    let system = guard.raw();
    let terminal = system.db().query(&fontdb::Query {
        families: &[fontdb::Family::Name(TERMINAL_FAMILY)],
        ..Default::default()
    });
    let mut buffer = Buffer::new(system, Metrics::new(14.0, 18.0));
    buffer.set_text(
        system,
        text,
        &Attrs::new().family(Family::Name(family)),
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(system, false);
    let (font_id, glyph_id) = buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (glyph.font_id, glyph.glyph_id))
        .next()?;
    let family = system
        .db()
        .face(font_id)
        .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
        .unwrap_or_default();
    Some((family, Some(font_id) == terminal, glyph_id != 0))
}

/// Whether the fonts the samples need are installed; skips (or fails, where required) the
/// test otherwise.
fn fonts_installed() -> bool {
    let _ = crate::view::measure_cell(14.0);
    let names = match font_system().write() {
        Ok(mut guard) => families(guard.raw()),
        Err(_) => Vec::new(),
    };
    let missing: Vec<&str> = NEEDED
        .iter()
        .copied()
        .filter(|part| !names.iter().any(|name| name.contains(part)))
        .collect();
    if missing.is_empty() {
        return true;
    }
    let detail = format!(
        "no font with {} in its name (fonts-noto-color-emoji, fonts-noto-cjk)",
        missing.join(", ")
    );
    assert!(
        !required(),
        "render: {detail} (PATINA_CONFORMANCE_REQUIRE=1)"
    );
    eprintln!("conformance render: skipped, {detail}");
    report("render", "all", "skipped", &detail);
    false
}

/// Puts `text` on a cleared screen (the cursor hidden and at home, so it never moves between
/// the frames compared) and rasterises the pane.
fn frame(conf: &mut Conf, text: &str) -> Vec<u8> {
    let session = &conf.h.pane(conf.pane).expect("the pane is open").session;
    crate::blocks::tests::feed_session(session, &format!("\x1b[?25l\x1b[2J{text}\x1b[H"));
    let _ = conf.h.idle(Duration::from_millis(50));
    conf.h
        .pane(conf.pane)
        .expect("the pane is open")
        .cache
        .clear();
    conf.h.painter.raster(&conf.h.app)
}

/// The checks of one sample, drawn at `row` (counted from 1), column 11.
fn check_sample(
    conf: &mut Conf,
    checks: &mut Checks,
    sample: (&str, &str, &str, bool),
    row: usize,
) {
    let (case, text, family_part, colour) = sample;
    checks.record(
        &format!("{case}/font"),
        match fallback(text) {
            None => Err("not shaped".to_owned()),
            Some((family, true, _)) => Err(format!("from the terminal font ({family})")),
            Some((family, _, false)) => Err(format!("the empty box of {family}")),
            Some((family, false, true)) if family.contains(family_part) => Ok(()),
            Some((family, false, true)) => {
                Err(format!("from {family}, expected a font with {family_part}"))
            }
        },
    );
    let width = WINDOW.width as usize;
    let at = format!("\x1b[{row};11H");
    let base = frame(conf, "");
    let cells = frame(conf, &format!("{at}\x1b[7m  \x1b[0m"));
    let base_again = frame(conf, "");
    let glyph = frame(conf, &format!("{at}{text}"));
    let (Some(cells_rect), true) = (changed(&base, &cells, width, 0), base == base_again) else {
        checks.record(
            &format!("{case}/inside"),
            Err("the cells in reverse video left no pixels, or the empty screen changed".into()),
        );
        return;
    };
    let Some(ink) = changed(&base_again, &glyph, width, INK) else {
        checks.record(&format!("{case}/inside"), Err("no ink".into()));
        return;
    };
    checks.record(
        &format!("{case}/inside"),
        if cells_rect.holds(ink, SLACK) {
            Ok(())
        } else {
            Err(format!("ink {ink:?} outside its cells {cells_rect:?}"))
        },
    );
    let cell_width = cells_rect.width() / 2;
    checks.record(
        &format!("{case}/wide"),
        if ink.width() > cell_width {
            Ok(())
        } else {
            Err(format!(
                "ink {} pixels wide, one cell is {cell_width}",
                ink.width()
            ))
        },
    );
    if colour {
        let count = coloured_pixels(&glyph, width, ink);
        checks.record(
            &format!("{case}/colour"),
            if count >= 10 {
                Ok(())
            } else {
                Err(format!("{count} coloured pixels: not from a colour font"))
            },
        );
    }
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn wide_glyphs_fit_their_cells_and_fall_back() {
    if !fonts_installed() {
        return;
    }
    let mut conf = Conf::new("conformance-render");
    let mut checks = Checks::new("render");
    for (index, sample) in SAMPLES.iter().enumerate() {
        check_sample(&mut conf, &mut checks, *sample, 3 + 2 * index);
    }
    checks.finish();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_rectangle_is_found() {
        let width = 4;
        let before = vec![0_u8; width * 3 * 4];
        let mut after = before.clone();
        assert_eq!(changed(&before, &after, width, 0), None);
        // Pixels (1, 0) and (2, 2).
        after[4] = 200;
        after[(2 * width + 2) * 4 + 1] = 200;
        let rect = changed(&before, &after, width, 0).expect("a change");
        assert_eq!(
            rect,
            Rect {
                left: 1,
                top: 0,
                right: 2,
                bottom: 2
            }
        );
        assert_eq!(rect.width(), 2);
        // A faint change is below the ink threshold.
        let mut faint = before.clone();
        faint[0] = INK;
        assert_eq!(changed(&before, &faint, width, INK), None);
    }

    #[test]
    fn a_rectangle_holds_another_with_slack() {
        let cells = Rect {
            left: 10,
            top: 10,
            right: 20,
            bottom: 30,
        };
        let inside = Rect {
            left: 11,
            top: 12,
            right: 19,
            bottom: 29,
        };
        assert!(cells.holds(inside, 0));
        let over = Rect {
            right: 21,
            ..inside
        };
        assert!(!cells.holds(over, 0));
        assert!(cells.holds(over, 1));
        assert!(!cells.holds(Rect { left: 8, ..inside }, 1));
    }

    #[test]
    fn only_coloured_pixels_are_counted() {
        let width = 2;
        let frame = [
            255, 0, 0, 255, // red
            128, 128, 128, 255, // grey
            0, 200, 40, 255, // green
            250, 240, 245, 255, // almost white
        ];
        let all = Rect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        };
        assert_eq!(coloured_pixels(&frame, width, all), 2);
    }
}
