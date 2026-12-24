// SPDX-License-Identifier: GPL-3.0-or-later
//! A flood of images: hundreds of kitty images sent in chunks, images of the largest
//! allowed size (and one pixel more, refused), hundreds of Sixel images. The memory limits
//! per pane and for all panes hold after every batch, and closing the pane frees it all.

use std::time::{Duration, Instant};

use super::{payload, settings, Harness, Spec};
use crate::graphics;
use crate::keymap::Action;
use crate::session::PaneId;

pub(crate) const SPEC: Spec = Spec {
    name: "image_flood",
    rounds: 4,
    budget: Duration::from_secs(180),
    hwm_cap_mib: 1229,
    heap_noise_mib: 0,
    settings,
};

/// The image memory of `pane` and of all panes is within the limits, and the pane holds
/// images (they did arrive).
fn within_limits(h: &mut Harness, pane: PaneId, what: &str) -> Result<(), String> {
    // The decoder thread may still be at the last image.
    let until = Instant::now() + Duration::from_secs(5);
    h.pump(Duration::from_secs(6), |app, _| {
        Instant::now() >= until
            || app
                .any_pane(pane)
                .is_some_and(|pane| pane.session.images().bytes() > 0)
    })?;
    let images = h.pane(pane).ok_or("the pane is gone")?.session.images();
    let limits = images.limits();
    let (own, all) = (images.bytes(), graphics::global_bytes());
    if own == 0 {
        return Err(format!("after {what}: no image arrived"));
    }
    h.note("highest_pane_image_mib", (own >> 20).into());
    if own > limits.pane_budget || all > limits.global_budget {
        return Err(format!(
            "after {what}: {} MiB in the pane, {} MiB in all (limits {} and {} MiB)",
            own >> 20,
            all >> 20,
            limits.pane_budget >> 20,
            limits.global_budget >> 20
        ));
    }
    Ok(())
}

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    h.action(Action::NewTab);
    let pane = h.focused();
    let count = h.n(500);
    let path = h.payload_parts("kitty", |write| {
        for id in 1..=count as u32 {
            write(&payload::kitty_image(id, 256, 256));
        }
    });
    h.run(pane, &format!("cat '{}'", path.display()))?;
    within_limits(h, pane, "the kitty images")?;
    let huge = h.n(12);
    let path = h.payload("kitty-max", || {
        let mut bytes = payload::kitty_zlib_image(9001, 4097, 4096);
        let image = payload::kitty_zlib_image(9000, 4096, 4096);
        for _ in 0..huge {
            bytes.extend_from_slice(&image);
        }
        bytes
    });
    h.run(pane, &format!("cat '{}'", path.display()))?;
    within_limits(h, pane, "the largest images")?;
    let sixels = h.n(125);
    let path = h.payload_parts("sixel", |write| {
        let image = payload::sixel_image(800, 480);
        for _ in 0..sixels {
            write(&image);
        }
    });
    h.run(pane, &format!("cat '{}'", path.display()))?;
    within_limits(h, pane, "the Sixel images")?;
    h.run(pane, r"printf '\033[2J'")?;
    // Closing the pane frees its images (a decoder may still finish one first).
    h.action(Action::CloseTab);
    let until = Instant::now() + Duration::from_secs(5);
    h.pump(Duration::from_secs(6), |_, _| {
        graphics::global_bytes() == 0 || Instant::now() >= until
    })?;
    match graphics::global_bytes() {
        0 => Ok(()),
        left => Err(format!("{left} bytes of images left after the pane closed")),
    }
}
