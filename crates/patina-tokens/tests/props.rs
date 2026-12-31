// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the colour helpers and the token sets (a small deterministic generator).

use patina_tokens::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

fn colour(r: &mut Rng) -> Rgba {
    let v = r.next();
    Rgba {
        r: v as u8,
        g: (v >> 8) as u8,
        b: (v >> 16) as u8,
        a: (v >> 24) as u8,
    }
}

#[test]
fn hex_and_contrast_laws() {
    let mut r = Rng(1);
    for _ in 0..20000 {
        let (a, b) = (colour(&mut r), colour(&mut r));
        // 0xRRGGBB round trip, alpha dropped
        assert_eq!(Rgba::hex(a.rgb()), Rgba { a: 255, ..a });
        // the text form is #rrggbb or #rrggbbaa and reads back
        let h = a.to_hex();
        assert_eq!(h.len(), if a.a == 255 { 7 } else { 9 }, "{h}");
        let n = u32::from_str_radix(&h[1..], 16).unwrap();
        if a.a == 255 {
            assert_eq!(n, a.rgb());
        } else {
            assert_eq!(n, (a.rgb() << 8) | u32::from(a.a));
        }
        // luminance 0..=1, contrast 1..=21 and the same both ways round, 1 against itself
        let l = a.luminance();
        assert!((0.0..=1.0 + 1e-6).contains(&l), "{a:?} {l}");
        let c = a.contrast(b);
        assert!((1.0..=21.0 + 1e-3).contains(&c), "{a:?} {b:?} {c}");
        assert_eq!(c, b.contrast(a));
        assert!((a.contrast(a) - 1.0).abs() < 1e-6);
        // alpha does not count
        assert_eq!(a.luminance(), Rgba { a: 0, ..a }.luminance());
    }
    // black on white is the maximum
    let c = Rgba::hex(0).contrast(Rgba::hex(0xffffff));
    assert!((c - 21.0).abs() < 0.01, "{c}");
}

#[test]
fn names_resolve_to_the_fields_and_nothing_else_does() {
    let mut r = Rng(2);
    for t in [Tokens::dark(), Tokens::light()] {
        assert_eq!(Tokens::for_mode(t.mode), t);
        for n in ColorTokens::NAMES {
            assert_eq!(t.color_named(n), t.color.named(n));
            assert!(t.color_named(n).is_some_and(|c| c.a == 255), "{n}");
        }
        for n in ["xxs", "xs", "s", "m", "l", "xl", "xxl"] {
            let v = t.space_named(n).unwrap();
            assert!(v.is_finite() && v > 0.0, "{n}");
        }
        for n in ["s", "m", "l", "xl", "pill"] {
            assert!(t.radius_named(n).is_some_and(|v| v.is_finite() && v >= 0.0));
        }
        // the scale grows
        let sp: Vec<f32> = ["xxs", "xs", "s", "m", "l", "xl", "xxl"]
            .iter()
            .map(|n| t.space_named(n).unwrap())
            .collect();
        assert!(sp.windows(2).all(|w| w[0] < w[1]), "{sp:?}");
        // a plugin can never give RGB: hex text, upper case, spaces and odd names are no tokens
        for _ in 0..2000 {
            let len = (r.next() % 10) as usize;
            let name: String = (0..len)
                .map(|_| ['a', 'Z', '#', ' ', '_', '0', 'f', '\u{0}'][(r.next() % 8) as usize])
                .collect();
            if !ColorTokens::NAMES.contains(&name.as_str()) {
                assert_eq!(t.color_named(&name), None, "{name:?}");
            }
        }
        assert_eq!(t.color_named("#ff0000"), None);
        assert_eq!(t.color_named("ACCENT"), None);
    }
}

#[test]
fn every_fill_and_its_text_stay_readable_in_both_modes() {
    for t in [Tokens::dark(), Tokens::light()] {
        let c = t.color;
        for (bg, text, name) in [
            (c.accent_bg, c.accent_text, "accent"),
            (c.success_bg, c.success_text, "success"),
            (c.info_bg, c.info_text, "info"),
            (c.yellow_bg, c.yellow_text, "yellow"),
            (c.orange_bg, c.orange_text, "orange"),
            (c.red_bg, c.red_text, "red"),
            (c.purple_bg, c.purple_text, "purple"),
        ] {
            assert!(
                text.contrast(bg) >= 4.5,
                "{:?} {name}: {}",
                t.mode,
                text.contrast(bg)
            );
        }
        assert!(
            c.on_accent.contrast(c.accent) >= 4.5,
            "{:?} on_accent",
            t.mode
        );
    }
}
