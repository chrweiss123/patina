// SPDX-License-Identifier: GPL-3.0-or-later
//! A Sixel decoder for the subset Patina supports: `ESC P [P1;P2;P3] q <data> ESC \`.
//!
//! The aspect ratio (P1, raster `Pan;Pad`) is ignored (pixels are square) and pixels that are
//! not painted stay transparent whatever P2 says. Each image has its own 256-colour palette,
//! starting from the VT340 colours. Painting is bounded by the size limits and by a work
//! budget, so repeat counts cannot make a short input cost much time.

use super::decode::Rgba;
use super::Limits;

/// Colour registers per image.
const REGISTERS: usize = 256;

/// The VT340 default colours (xterm's values, in percent).
const VT340: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (20, 20, 80),
    (80, 13, 13),
    (20, 80, 20),
    (80, 20, 80),
    (20, 80, 80),
    (80, 80, 20),
    (53, 53, 53),
    (26, 26, 26),
    (33, 33, 60),
    (60, 26, 26),
    (33, 60, 33),
    (60, 33, 60),
    (33, 60, 60),
    (60, 60, 33),
    (80, 80, 80),
];

fn percent(value: u32) -> u8 {
    ((value.min(100) * 255 + 50) / 100) as u8
}

/// DEC HLS (hue 0 = blue, lightness and saturation in percent) to RGB.
fn hls(hue: u32, lightness: u32, saturation: u32) -> [u8; 3] {
    let h = f64::from((hue % 360 + 240) % 360);
    let l = f64::from(lightness.min(100)) / 100.0;
    let s = f64::from(saturation.min(100)) / 100.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to(r), to(g), to(b)]
}

/// A canvas that grows as the image is painted, within the limits.
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    /// The painted extent.
    used_width: usize,
    used_height: usize,
    /// How often the pixels were reallocated (for tests).
    #[cfg(test)]
    reallocations: usize,
}

impl Canvas {
    /// Makes room for (x, y); `false` if that is outside the limits.
    fn reserve(&mut self, x: usize, y: usize, limits: &Limits) -> bool {
        if x < self.width && y < self.height {
            return true;
        }
        let side = limits.max_side as usize;
        let max = limits.max_pixels as usize;
        if x >= side || y >= side {
            return false;
        }
        let (need_w, need_h) = (self.width.max(x + 1), self.height.max(y + 1));
        if need_w * need_h > max {
            return false;
        }
        // Amortised growth: double what is too small. Where doubling would go past the pixel
        // limit, grow to the largest size the limit still allows (never just to what is
        // needed now: one more column each time would copy the whole canvas each time).
        let (grow_w, grow_h) = (x >= self.width, y >= self.height);
        let mut width = if grow_w {
            need_w.max(self.width * 2).min(side)
        } else {
            self.width
        };
        let mut height = if grow_h {
            need_h.max(self.height * 2).max(6).min(side)
        } else {
            self.height
        };
        if grow_w && width * height > max {
            width = (max / height).min(side).max(need_w);
        }
        if grow_h && width * height > max {
            height = (max / width).min(side).max(need_h);
        }
        if width * height > max {
            (width, height) = (need_w, need_h);
        }
        #[cfg(test)]
        {
            self.reallocations += 1;
        }
        let mut pixels = vec![0u8; width * height * 4];
        for row in 0..self.height {
            let from = row * self.width * 4;
            pixels[row * width * 4..][..self.width * 4]
                .copy_from_slice(&self.pixels[from..from + self.width * 4]);
        }
        self.pixels = pixels;
        self.width = width;
        self.height = height;
        true
    }

    fn set(&mut self, x: usize, y: usize, color: [u8; 3]) {
        let at = (y * self.width + x) * 4;
        self.pixels[at..at + 4].copy_from_slice(&[color[0], color[1], color[2], 0xff]);
        self.used_width = self.used_width.max(x + 1);
        self.used_height = self.used_height.max(y + 1);
    }
}

/// Parameters of a number list: the values (missing ones are 0), at most `N`.
fn numbers<const N: usize>(bytes: &[u8], at: &mut usize) -> [u32; N] {
    let mut out = [0u32; N];
    let mut n = 0;
    loop {
        let mut value: u32 = 0;
        while let Some(&c) = bytes.get(*at).filter(|c| c.is_ascii_digit()) {
            value = value.saturating_mul(10).saturating_add(u32::from(c - b'0'));
            *at += 1;
        }
        if n < N {
            out[n] = value;
        }
        n += 1;
        if bytes.get(*at) == Some(&b';') {
            *at += 1;
        } else {
            return out;
        }
    }
}

/// Decodes the data of a Sixel image (the bytes between `q` and the string terminator).
/// `None`: nothing was painted.
pub fn decode(body: &[u8], limits: &Limits) -> Option<Rgba> {
    finish(paint_canvas(body, limits), limits)
}

/// Paints the image on a canvas; also returns the raster size (0 x 0 without one).
fn paint_canvas(body: &[u8], limits: &Limits) -> (Canvas, (usize, usize)) {
    let mut palette = [[0u8; 3]; REGISTERS];
    for (slot, (r, g, b)) in palette.iter_mut().zip(VT340) {
        *slot = [
            percent(u32::from(r)),
            percent(u32::from(g)),
            percent(u32::from(b)),
        ];
    }
    let mut canvas = Canvas {
        width: 0,
        height: 0,
        pixels: Vec::new(),
        used_width: 0,
        used_height: 0,
        #[cfg(test)]
        reallocations: 0,
    };
    let (mut raster_w, mut raster_h) = (0usize, 0usize);
    let mut color = palette[0];
    let mut current = 0usize;
    let (mut x, mut y) = (0usize, 0usize);
    let mut budget = limits.max_pixels.saturating_mul(4);
    let side = limits.max_side as usize;
    let mut at = 0;
    while at < body.len() {
        let c = body[at];
        at += 1;
        match c {
            b'"' => {
                let [_, _, w, h] = numbers::<4>(body, &mut at);
                raster_w = (w as usize).min(side);
                raster_h = (h as usize).min(side);
                if raster_w * raster_h > limits.max_pixels as usize {
                    raster_w = 0;
                    raster_h = 0;
                }
            }
            b'#' => {
                let [register, system, a, b, c] = numbers::<5>(body, &mut at);
                let register = register as usize;
                if register >= REGISTERS {
                    continue;
                }
                match system {
                    1 => palette[register] = hls(a, b, c),
                    2 => palette[register] = [percent(a), percent(b), percent(c)],
                    _ => {}
                }
                current = register;
            }
            b'!' => {
                let [count] = numbers::<1>(body, &mut at);
                let Some(&sixel) = body.get(at) else {
                    break;
                };
                at += 1;
                if (b'?'..=b'~').contains(&sixel) {
                    let count = (count.max(1) as usize).min(side);
                    if !paint(
                        &mut canvas,
                        &mut x,
                        y,
                        sixel,
                        count,
                        color,
                        &mut budget,
                        limits,
                    ) {
                        break;
                    }
                }
            }
            b'$' => x = 0,
            b'-' => {
                x = 0;
                y = y.saturating_add(6);
                if y >= side {
                    break;
                }
            }
            b'?'..=b'~' => {
                if !paint(&mut canvas, &mut x, y, c, 1, color, &mut budget, limits) {
                    break;
                }
            }
            // Line breaks, spaces and anything else.
            _ => {}
        }
        // A colour defined after being selected applies too.
        color = palette[current];
    }
    (canvas, (raster_w, raster_h))
}

/// The image of a painted canvas: its painted part, as large as the raster size says if that
/// fits the limits. `None`: nothing was painted.
fn finish(
    (canvas, (raster_w, raster_h)): (Canvas, (usize, usize)),
    limits: &Limits,
) -> Option<Rgba> {
    if canvas.used_width == 0 {
        return None;
    }
    let (mut width, mut height) = (
        canvas.used_width.max(raster_w),
        canvas.used_height.max(raster_h),
    );
    // The raster size and the painted extent each fit the pixel limit, but together they may
    // not (a wide raster and a tall painting): then the painted extent alone counts.
    if width * height > limits.max_pixels as usize {
        (width, height) = (canvas.used_width, canvas.used_height);
    }
    // Copy the used part (the raster size may be larger than what was painted).
    let mut pixels = vec![0u8; width * height * 4];
    let copy_w = width.min(canvas.width);
    for row in 0..height.min(canvas.height) {
        let from = row * canvas.width * 4;
        pixels[row * width * 4..][..copy_w * 4]
            .copy_from_slice(&canvas.pixels[from..from + copy_w * 4]);
    }
    Some(Rgba {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

/// Paints one sixel `count` times at (`x`, `y`) and moves `x` on. `false`: the work budget is
/// spent (the image ends here).
#[allow(
    clippy::too_many_arguments,
    reason = "the decoder's state, passed by reference from its one loop"
)]
fn paint(
    canvas: &mut Canvas,
    x: &mut usize,
    y: usize,
    sixel: u8,
    count: usize,
    color: [u8; 3],
    budget: &mut u64,
    limits: &Limits,
) -> bool {
    let bits = sixel - b'?';
    let cost = count as u64 * 6;
    if *budget < cost {
        return false;
    }
    *budget -= cost;
    if bits != 0 {
        let top = (0..6).rev().find(|bit| bits & (1 << bit) != 0).unwrap_or(0);
        // Clipped at the limits: what does not fit is not painted.
        let last = (*x + count - 1).min(limits.max_side as usize - 1);
        if canvas.reserve(last, y + top, limits) {
            for column in *x..(*x + count).min(canvas.width) {
                for bit in 0..6 {
                    if bits & (1 << bit) != 0 && y + bit < canvas.height {
                        canvas.set(column, y + bit, color);
                    }
                }
            }
        }
    }
    *x = x.saturating_add(count).min(limits.max_side as usize);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(image: &Rgba, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * image.width + x) * 4) as usize;
        image.pixels[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn a_red_block_with_repeat_and_newline() {
        let image = decode(b"#1;2;100;0;0#1!20~-!20~", &Limits::DEFAULT).unwrap();
        assert_eq!((image.width, image.height), (20, 12));
        assert_eq!(pixel(&image, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&image, 19, 11), [255, 0, 0, 255]);
        assert_eq!(image.pixels.len(), 20 * 12 * 4);
    }

    #[test]
    fn unpainted_pixels_are_transparent_and_colours_switch() {
        // Bit 0 only: the top row of the band; then `$` goes back and paints row 1 green.
        let image = decode(b"#1;2;100;0;0#2;2;0;100;0#1@@$#2AA", &Limits::DEFAULT).unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(pixel(&image, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&image, 1, 1), [0, 255, 0, 255]);
        let sparse = decode(b"#1;2;100;100;100?~", &Limits::DEFAULT).unwrap();
        assert_eq!(pixel(&sparse, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&sparse, 1, 5), [255, 255, 255, 255]);
    }

    #[test]
    fn the_default_palette_and_hls_colours() {
        let image = decode(b"#2~", &Limits::DEFAULT).unwrap();
        assert_eq!(pixel(&image, 0, 0), [204, 33, 33, 255]);
        // DEC hue 120 is red, 240 green, 0 blue.
        assert_eq!(hls(120, 50, 100), [255, 0, 0]);
        assert_eq!(hls(240, 50, 100), [0, 255, 0]);
        assert_eq!(hls(0, 50, 100), [0, 0, 255]);
        assert_eq!(hls(0, 100, 0), [255, 255, 255]);
        let hls_image = decode(b"#5;1;120;50;100#5~", &Limits::DEFAULT).unwrap();
        assert_eq!(pixel(&hls_image, 0, 0), [255, 0, 0, 255]);
        // Registers past the palette are ignored.
        assert!(decode(b"#300;2;100;0;0~", &Limits::DEFAULT).is_some());
    }

    #[test]
    fn raster_attributes_size_the_image() {
        let image = decode(b"\"1;1;30;18#1;2;0;0;100#1~", &Limits::DEFAULT).unwrap();
        assert_eq!((image.width, image.height), (30, 18));
        assert_eq!(pixel(&image, 0, 0), [0, 0, 255, 255]);
        assert_eq!(pixel(&image, 29, 17), [0, 0, 0, 0]);
        // Painting past the raster size grows the image.
        let grown = decode(b"\"1;1;2;2!5~", &Limits::DEFAULT).unwrap();
        assert_eq!((grown.width, grown.height), (5, 6));
        // An absurd raster is ignored.
        let huge = decode(b"\"1;1;99999;99999~", &Limits::DEFAULT).unwrap();
        assert_eq!((huge.width, huge.height), (1, 6));
    }

    #[test]
    fn growing_past_the_pixel_limit_does_not_reallocate_for_every_column_or_band() {
        let limits = Limits::DEFAULT;
        let max = limits.max_pixels as usize;
        // Tall first, then wide: 1665 bands make the canvas 9996 pixels high.
        let tall_then_wide = format!("{}{}", "-".repeat(1665), "~".repeat(1700));
        // Wide first, then tall.
        let wide_then_tall = format!("{}{}", "~".repeat(1700), "-~".repeat(1700));
        for body in [tall_then_wide, wide_then_tall] {
            let (canvas, raster) = paint_canvas(body.as_bytes(), &limits);
            assert!(
                canvas.reallocations <= 40,
                "{} reallocations",
                canvas.reallocations
            );
            assert!(canvas.width * canvas.height <= max);
            let image = finish((canvas, raster), &limits).unwrap();
            assert!(u64::from(image.width) * u64::from(image.height) <= limits.max_pixels);
        }
    }

    #[test]
    fn raster_size_and_painted_extent_together_stay_within_the_pixel_limit() {
        let limits = Limits::DEFAULT;
        let tall = "-".repeat(1665);
        for raster in ["10000;1", "3000;1"] {
            let body = format!("\"1;1;{raster}{tall}~");
            let image = decode(body.as_bytes(), &limits).unwrap();
            assert!(
                u64::from(image.width) * u64::from(image.height) <= limits.max_pixels,
                "{}x{}",
                image.width,
                image.height
            );
            assert_eq!(
                image.pixels.len(),
                (image.width * image.height * 4) as usize
            );
        }
        // A raster that fits together with the painting still sizes the image.
        let image = decode(b"\"1;1;40;30~", &limits).unwrap();
        assert_eq!((image.width, image.height), (40, 30));
    }

    #[test]
    fn nothing_painted_is_no_image() {
        assert_eq!(decode(b"", &Limits::DEFAULT), None);
        assert_eq!(decode(b"#1;2;1;2;3$-\r\n", &Limits::DEFAULT), None);
    }

    #[test]
    fn limits_clip_the_image_and_bound_the_work() {
        let small = Limits {
            max_side: 16,
            max_pixels: 16 * 16,
            ..Limits::DEFAULT
        };
        let image = decode(b"!9999~-!9999~-!9999~-!9999~", &small).unwrap();
        assert!(image.width <= 16 && image.height <= 16, "{image:?}");
        // A flood of repeats stops at the budget (4 x pixels, 6 per column); CPU time, so a
        // busy machine does not count.
        let mut flood = Vec::new();
        for _ in 0..10_000 {
            flood.extend_from_slice(b"!9999~$");
        }
        let started = crate::cpu_time::CpuInstant::now();
        let image = decode(&flood, &Limits::DEFAULT).unwrap();
        assert!(image.width <= 10_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        // Pixel cap: a wide image that would need too much memory is clipped.
        let narrow = Limits {
            max_side: 100,
            max_pixels: 100 * 10,
            ..Limits::DEFAULT
        };
        let image = decode(b"!100~-!100~-!100~", &narrow).unwrap();
        assert!(
            u64::from(image.width) * u64::from(image.height) <= 1000,
            "{image:?}"
        );
    }
}
