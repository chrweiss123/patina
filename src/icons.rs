// SPDX-License-Identifier: GPL-3.0-or-later
//! The glyphs of the header and window buttons, tabs, menu entries, list marks and the
//! performance meter. They come from the same Hugeicons Free files as the icon set
//! (`crate::ui::icon`, `assets/icons/hugeicons/`) and are drawn with its stroke; a glyph only adds
//! its own default size.

use std::sync::OnceLock;

use crate::theme::dim;
use crate::ui::icon::{read, stroke, Shape};
use iced::widget::canvas::{self, Canvas, Geometry, Program};
use iced::{Color, Element, Rectangle, Renderer, Theme};

/// The icon set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Plus,
    Search,
    Gear,
    Broadcast,
    Minimize,
    Maximize,
    Restore,
    Close,
    /// The small x on a tab.
    TabClose,
    Copy,
    Paste,
    SelectAll,
    SplitBeside,
    SplitBelow,
    Pencil,
    /// A list with bullets (host lists).
    List,
    ChevronUp,
    ChevronDown,
    Check,
    Warning,
    /// Settings pages: general (clock), appearance (palette), terminal (prompt),
    /// shortcuts (keyboard), hosts (server).
    Clock,
    Palette,
    Prompt,
    Keyboard,
    Server,
    /// Snippets: angle brackets with a slash.
    Snippet,
    /// Sparkles: the extras.
    Sparkle,
    /// A padlock: a protected tab.
    Lock,
    /// A pushpin: pinning a tab.
    Pin,
    /// A bell: the bell rang in a tab in the background.
    Bell,
    /// Performance meter: a chip (CPU), a memory module, a half dial (load, pressure, the
    /// settings page), arrows (received, sent), a shield (VPN), a disk, a thermometer, a fan,
    /// a graphics card, a battery, a bolt (charging), an hourglass (uptime), swap arrows.
    Cpu,
    Memory,
    Gauge,
    ArrowDown,
    ArrowUp,
    Shield,
    Disk,
    Thermometer,
    Fan,
    Gpu,
    Battery,
    Bolt,
    Hourglass,
    Swap,
    /// Trigger → action (the Rules page, "Create rule from this block").
    Rule,
    /// Arrows both ways: SSH tunnels.
    Tunnel,
    /// An eye: presentation mode.
    Eye,
}

impl Glyph {
    /// Every glyph once.
    pub const ALL: [Glyph; 47] = [
        Glyph::Plus,
        Glyph::Search,
        Glyph::Gear,
        Glyph::Broadcast,
        Glyph::Minimize,
        Glyph::Maximize,
        Glyph::Restore,
        Glyph::Close,
        Glyph::TabClose,
        Glyph::Copy,
        Glyph::Paste,
        Glyph::SelectAll,
        Glyph::SplitBeside,
        Glyph::SplitBelow,
        Glyph::Pencil,
        Glyph::List,
        Glyph::ChevronUp,
        Glyph::ChevronDown,
        Glyph::Check,
        Glyph::Warning,
        Glyph::Clock,
        Glyph::Palette,
        Glyph::Prompt,
        Glyph::Keyboard,
        Glyph::Server,
        Glyph::Snippet,
        Glyph::Sparkle,
        Glyph::Lock,
        Glyph::Pin,
        Glyph::Bell,
        Glyph::Cpu,
        Glyph::Memory,
        Glyph::Gauge,
        Glyph::ArrowDown,
        Glyph::ArrowUp,
        Glyph::Shield,
        Glyph::Disk,
        Glyph::Thermometer,
        Glyph::Fan,
        Glyph::Gpu,
        Glyph::Battery,
        Glyph::Bolt,
        Glyph::Hourglass,
        Glyph::Swap,
        Glyph::Rule,
        Glyph::Tunnel,
        Glyph::Eye,
    ];

    /// Icon size in design px (before the interface scale).
    pub fn size(self) -> f32 {
        match self {
            Glyph::Plus => 15.0,
            Glyph::Search | Glyph::Gear | Glyph::Broadcast | Glyph::Eye => 17.0,
            // The window buttons: small, like the title bar's text.
            Glyph::Minimize | Glyph::Maximize | Glyph::Restore | Glyph::Close => 13.0,
            Glyph::TabClose => 13.0,
            Glyph::Copy
            | Glyph::Paste
            | Glyph::SelectAll
            | Glyph::SplitBeside
            | Glyph::SplitBelow
            | Glyph::Pencil
            | Glyph::List
            | Glyph::ChevronUp
            | Glyph::ChevronDown => 15.0,
            Glyph::Check => 14.0,
            Glyph::Warning => 20.0,
            Glyph::Clock
            | Glyph::Palette
            | Glyph::Prompt
            | Glyph::Keyboard
            | Glyph::Server
            | Glyph::Snippet
            | Glyph::Sparkle
            | Glyph::Rule
            | Glyph::Tunnel => 16.0,
            Glyph::Lock | Glyph::Pin | Glyph::Bell => 15.0,
            Glyph::Cpu
            | Glyph::Memory
            | Glyph::Gauge
            | Glyph::ArrowDown
            | Glyph::ArrowUp
            | Glyph::Shield
            | Glyph::Disk
            | Glyph::Thermometer
            | Glyph::Fan
            | Glyph::Gpu
            | Glyph::Battery
            | Glyph::Bolt
            | Glyph::Hourglass
            | Glyph::Swap => 14.0,
        }
    }
}

/// The SVG file of a glyph.
pub fn source(glyph: Glyph) -> &'static str {
    macro_rules! file {
        ($f:literal) => {
            include_str!(concat!("../assets/icons/hugeicons/", $f))
        };
    }
    match glyph {
        Glyph::Plus => file!("plus-sign.svg"),
        Glyph::Search => file!("search01.svg"),
        Glyph::Gear => file!("settings02.svg"),
        Glyph::Broadcast => file!("airdrop.svg"),
        Glyph::Minimize => file!("minus-sign.svg"),
        Glyph::Maximize => file!("square.svg"),
        Glyph::Restore => file!("squares-exclude.svg"),
        Glyph::Close | Glyph::TabClose => file!("cancel01.svg"),
        Glyph::Copy => file!("copy01.svg"),
        Glyph::Paste => file!("clipboard-paste.svg"),
        Glyph::SelectAll => file!("square-dashed.svg"),
        Glyph::SplitBeside => file!("layout-two-column.svg"),
        Glyph::SplitBelow => file!("layout-two-row.svg"),
        Glyph::Pencil => file!("pencil-edit02.svg"),
        Glyph::List => file!("left-to-right-list-bullet.svg"),
        Glyph::ChevronUp => file!("arrow-up01.svg"),
        Glyph::ChevronDown => file!("arrow-down01.svg"),
        Glyph::Check => file!("tick02.svg"),
        Glyph::Warning => file!("alert02.svg"),
        Glyph::Clock => file!("clock01.svg"),
        Glyph::Palette => file!("paint-board.svg"),
        Glyph::Prompt => file!("command-line.svg"),
        Glyph::Keyboard => file!("keyboard.svg"),
        Glyph::Server => file!("server-stack01.svg"),
        Glyph::Snippet => file!("source-code.svg"),
        Glyph::Sparkle => file!("sparkles.svg"),
        Glyph::Lock => file!("square-lock02.svg"),
        Glyph::Pin => file!("pin02.svg"),
        Glyph::Bell => file!("notification01.svg"),
        Glyph::Cpu => file!("cpu.svg"),
        Glyph::Memory => file!("ram-memory.svg"),
        Glyph::Gauge => file!("dashboard-speed02.svg"),
        Glyph::ArrowDown => file!("arrow-down02.svg"),
        Glyph::ArrowUp => file!("arrow-up02.svg"),
        Glyph::Shield => file!("shield01.svg"),
        Glyph::Disk => file!("hard-drive.svg"),
        Glyph::Thermometer => file!("temperature.svg"),
        Glyph::Fan => file!("fan01.svg"),
        Glyph::Gpu => file!("gpu.svg"),
        Glyph::Battery => file!("battery-medium01.svg"),
        Glyph::Bolt => file!("flash.svg"),
        Glyph::Hourglass => file!("hourglass.svg"),
        Glyph::Swap => file!("arrow-data-transfer-vertical.svg"),
        Glyph::Rule => file!("workflow-square01.svg"),
        Glyph::Tunnel => file!("arrow-data-transfer-horizontal.svg"),
        Glyph::Eye => file!("view.svg"),
    }
}

/// The shapes of a glyph, read from its file on first use.
fn shapes(glyph: Glyph) -> &'static [Shape] {
    static READ: [OnceLock<Vec<Shape>>; Glyph::ALL.len()] = [const { OnceLock::new() }; 47];
    let at = Glyph::ALL.iter().position(|g| *g == glyph).unwrap_or(0);
    // A file that does not read is a bug the test below finds; the app then draws nothing.
    READ[at].get_or_init(|| read(source(glyph)).unwrap_or_default())
}

pub struct GlyphProgram {
    glyph: Glyph,
    color: Color,
    /// Icon size in (already scaled) px; `None`: the glyph's own, scaled.
    icon: Option<f32>,
}

impl<M> Program<M> for GlyphProgram {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let side = self.icon.unwrap_or_else(|| dim::scaled(self.glyph.size()));
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        stroke(
            &mut frame,
            shapes(self.glyph),
            bounds.size(),
            side,
            self.color,
        );
        vec![frame.into_geometry()]
    }
}

pub fn glyph_canvas<M>(
    glyph: Glyph,
    color: Color,
    icon: Option<f32>,
    width: f32,
    height: f32,
) -> Canvas<GlyphProgram, M> {
    Canvas::new(GlyphProgram { glyph, color, icon })
        .width(width)
        .height(height)
}

/// A square icon of `size` px (the glyph fills it at its own size) for rows and labels.
pub fn icon<'a, M: 'a>(glyph: Glyph, color: Color, size: f32) -> Element<'a, M> {
    glyph_canvas(glyph, color, None, size, size).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_reads_from_its_file() {
        for glyph in Glyph::ALL {
            let read = read(source(glyph)).unwrap_or_else(|e| panic!("{glyph:?}: {e}"));
            assert_eq!(shapes(glyph), &read[..], "{glyph:?}");
        }
        let mut seen: Vec<String> = Glyph::ALL.iter().map(|g| format!("{g:?}")).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), Glyph::ALL.len());
    }
}
