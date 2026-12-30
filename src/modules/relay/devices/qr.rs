// SPDX-License-Identifier: GPL-3.0-or-later
//! The pairing code as a QR code: the matrix from the `qrcode` crate (error correction level M,
//! the smallest version that fits), drawn as dark squares on a light square with the quiet zone
//! the standard asks for, whatever the colour scheme (scanners expect dark on light).

use iced::widget::canvas::{self, Canvas, Geometry, Path, Program};
use iced::{Color, Element, Length, Rectangle, Renderer, Theme};

/// Modules of light border around the code (ISO/IEC 18004: four).
const QUIET: usize = 4;

/// The modules of the code for `payload`, row by row (`true`: dark); `None` when it is too
/// long for any QR version.
pub fn matrix(payload: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::with_error_correction_level(payload, qrcode::EcLevel::M).ok()?;
    let width = code.width();
    let dark = code
        .to_colors()
        .into_iter()
        .map(|color| color == qrcode::Color::Dark)
        .collect();
    Some((width, dark))
}

struct Code {
    width: usize,
    dark: Vec<bool>,
}

impl<M> Program<M> for Code {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let cells = (self.width + 2 * QUIET) as f32;
        // Whole pixels per module keep the edges sharp.
        let module = (side / cells).floor().max(1.0);
        let size = module * cells;
        frame.fill(
            &Path::rectangle(iced::Point::ORIGIN, iced::Size::new(size, size)),
            Color::WHITE,
        );
        for (index, dark) in self.dark.iter().enumerate() {
            if *dark {
                let x = (index % self.width + QUIET) as f32 * module;
                let y = (index / self.width + QUIET) as f32 * module;
                frame.fill(
                    &Path::rectangle(iced::Point::new(x, y), iced::Size::new(module, module)),
                    Color::BLACK,
                );
            }
        }
        vec![frame.into_geometry()]
    }
}

/// The code for `payload`, `side` pixels square (nothing when it does not fit a QR code).
pub fn view<'a, M: 'a>(payload: &str, side: f32) -> Option<Element<'a, M>> {
    let (width, dark) = matrix(payload)?;
    Some(
        Canvas::new(Code { width, dark })
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pairing_payload_fits_a_qr_code() {
        let fingerprint = patina_link::Fingerprint([7; 32]);
        let invite =
            patina_link::PairingInvite::new_qr(fingerprint, Some("relay.example".into())).unwrap();
        let (width, dark) = matrix(&invite.qr_payload()).unwrap();
        assert_eq!(dark.len(), width * width);
        assert!(width <= 77, "small enough to scan from a screen: {width}");
        // The finder pattern in the top left corner: a dark ring.
        assert!(dark[0] && dark[6] && dark[6 * width] && !dark[width + 1]);
        let _: Element<'_, ()> = view(&invite.qr_payload(), 200.0).unwrap();
    }
}
