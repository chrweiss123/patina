// SPDX-License-Identifier: GPL-3.0-or-later
//! Header bar with tabs and window controls (client-side decorations).
//!
//! This module only draws and reports events as [`Event`]; the application
//! performs the state changes (tabs, window).

use crate::colors;
use iced::mouse::Interaction;
use iced::widget::canvas::{self, Cache, Canvas, Geometry, LineCap, Path, Program, Stroke};
use iced::mouse::ScrollDelta;
use iced::widget::scrollable::{self, AbsoluteOffset, Scrollbar};
use iced::widget::{button, column, container, mouse_area, responsive, row, stack, text, Space};
use iced::window::Direction;
use iced::{Background, Border, Color, Element, Font, Length, Padding, Point, Rectangle, Renderer, Size, Theme};

/// Identifier of a tab; stays the same when tabs are reordered.
pub type TabId = u64;

// Colors come from the active scheme (`colors::palette()`), read at draw time.
fn bar_background() -> Color {
    colors::to_iced(colors::palette().bar)
}
fn tab_active() -> Color {
    colors::to_iced(colors::palette().tab_active)
}
fn hover() -> Color {
    colors::to_iced(colors::palette().surface_hover)
}
fn accent() -> Color {
    colors::to_iced(colors::palette().accent)
}
fn text_color() -> Color {
    colors::to_iced(colors::palette().foreground)
}
fn muted() -> Color {
    colors::to_iced(colors::palette().text_muted)
}

/// Height of the header bar in pixels.
pub const BAR_HEIGHT: f32 = 38.0;
const TAB_HEIGHT: f32 = 30.0;
/// Maximum width of a tab.
const TAB_MAX_WIDTH: f32 = 220.0;
/// Minimum width of a tab; with more tabs than fit, the strip scrolls.
const TAB_MIN_WIDTH: f32 = 120.0;
/// Gap between tabs (and between the last tab and the "+" button).
const TAB_SPACING: f32 = 2.0;
/// Pixels scrolled per wheel notch.
const WHEEL_STEP: f32 = 60.0;
const TAB_FONT_SIZE: f32 = 13.0;
/// Character width of the (monospace) tab font.
const TAB_CHAR_WIDTH: f32 = TAB_FONT_SIZE * 0.602;
const TAB_PADDING: f32 = 8.0;
const CLOSE_SIZE: f32 = 18.0;
const BUTTON_SIZE: f32 = 26.0;
const LOGO_SIZE: f32 = 24.0;
/// Buttons on the right of the header bar: broadcast, search, settings,
/// minimize, maximize and close.
const CONTROL_COUNT: f32 = 6.0;
/// Space in the header bar besides the tab strip: padding, logo, the buttons
/// on the right, the gaps between them and the fixed "+" button. The tab row
/// `[strip, +, filler]` has two gaps, and the flex layout reserves both.
const CHROME_WIDTH: f32 = 2.0 * 8.0
    + LOGO_SIZE
    + 8.0
    + CONTROL_COUNT * BUTTON_SIZE
    + (CONTROL_COUNT - 1.0) * 4.0
    + 8.0
    + 2.0 * TAB_SPACING
    + BUTTON_SIZE;

/// Width of the invisible zones for resizing the window.
const EDGE: f32 = 4.0;
/// Side of the square bottom corner zones.
const CORNER: f32 = 12.0;
/// Side of the square top corner zones. They lie above the header bar's
/// buttons (which are centred vertically), so a click on a button never
/// starts a resize.
const TOP_CORNER: f32 = (BAR_HEIGHT - BUTTON_SIZE) / 2.0;

/// Identifier of the scrollable tab strip.
const STRIP_ID: &str = "tab-strip";

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo/png/patina-icon-24.png");
const FONT: Font = Font::with_name("DejaVu Sans Mono");

/// What the header bar reports.
#[derive(Clone, Debug)]
pub enum Event {
    /// Tab clicked (also the start of a drag).
    SelectTab(TabId),
    CloseTab(TabId),
    /// Pointer enters a tab or leaves all of them.
    HoverTab(Option<TabId>),
    NewTab,
    /// The magnifier button: open the search bar in the focused pane.
    OpenSearch,
    /// The gear button: open the settings dialog.
    OpenSettings,
    /// The broadcast button: switch broadcast for the active tab (or its group).
    ToggleBroadcast,
    /// Press on free space of the bar: drag the window, maximize on double click.
    BarPress,
    Minimize,
    ToggleMaximize,
    CloseWindow,
    /// Start resizing at an edge or corner.
    Resize(Direction),
    /// Mouse wheel over the bar: scroll the tab strip.
    Wheel(ScrollDelta),
    /// The tab strip reports its scroll offset (touchpad, programmatic).
    Scrolled(f32),
}

/// A tab as the bar shows it.
pub struct TabLabel {
    pub id: TabId,
    pub title: String,
    /// The tab contains a live pane: a small red dot before the title.
    pub live: bool,
}

/// Everything the header bar needs to draw.
pub struct Bar<'a> {
    pub tabs: &'a [TabLabel],
    pub active: TabId,
    pub hovered: Option<TabId>,
    /// Tab currently being moved with the mouse.
    pub dragging: Option<TabId>,
    pub window_width: f32,
    pub maximized: bool,
    /// Broadcast is on for the active tab.
    pub broadcast: bool,
}

/// Shortens a title to at most `max_chars` characters and appends "…" if needed.
pub fn truncate_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut short: String = title.chars().take(keep).collect();
    short.push('…');
    short
}

/// Geometry of the tab strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripLayout {
    /// Width of one tab.
    pub tab_width: f32,
    /// Visible width of the strip.
    pub viewport: f32,
    /// Total width of all tabs.
    pub content: f32,
}

/// Tabs share the available space evenly, between `TAB_MIN_WIDTH` and
/// `TAB_MAX_WIDTH`; what does not fit scrolls.
pub fn strip_layout(window_width: f32, tab_count: usize) -> StripLayout {
    let count = tab_count.max(1) as f32;
    let gaps = (count - 1.0) * TAB_SPACING;
    let available = (window_width - CHROME_WIDTH).max(0.0);
    let tab_width = ((available - gaps) / count).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH);
    let content = count * tab_width + gaps;
    StripLayout { tab_width, viewport: content.min(available), content }
}

impl StripLayout {
    /// Largest useful scroll offset.
    fn max_offset(&self) -> f32 {
        (self.content - self.viewport).max(0.0)
    }

    /// Keeps an offset inside the scrollable range.
    pub fn clamp(&self, offset: f32) -> f32 {
        offset.clamp(0.0, self.max_offset())
    }

    /// The smallest scroll from `offset` that shows the tab at `index` completely.
    pub fn ensure_visible(&self, offset: f32, index: usize) -> f32 {
        let left = index as f32 * (self.tab_width + TAB_SPACING);
        let right = left + self.tab_width;
        let offset = self.clamp(offset);
        let target = if left < offset {
            left
        } else if right > offset + self.viewport {
            right - self.viewport
        } else {
            offset
        };
        self.clamp(target)
    }
}

/// Offset change for a wheel event: wheel down (negative `y`) scrolls right.
pub fn wheel_delta(delta: ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Lines { x, y } => -(x + y) * WHEEL_STEP,
        ScrollDelta::Pixels { x, y } => -(x + y),
    }
}

/// Task that scrolls the tab strip to `offset`.
pub fn scroll_strip<M: Send + 'static>(offset: f32) -> iced::Task<M> {
    iced::widget::operation::scroll_to(STRIP_ID, AbsoluteOffset { x: Some(offset), y: Some(0.0) })
}

/// Characters that fit in a tab at this window width.
fn title_chars(window_width: f32, tab_count: usize) -> usize {
    let inner = strip_layout(window_width, tab_count).tab_width - 2.0 * TAB_PADDING - CLOSE_SIZE - 4.0;
    (inner / TAB_CHAR_WIDTH).floor().max(2.0) as usize
}

/// The logo as a pixel grid, read once from the embedded PNG.
pub struct Logo {
    pixels: Vec<(f32, f32, Color)>,
    cache: Cache,
}

impl Logo {
    /// Reads the PNG; if that fails, the space stays empty.
    pub fn load() -> Self {
        Self { pixels: decode_logo().unwrap_or_default(), cache: Cache::new() }
    }
}

fn decode_logo() -> Option<Vec<(f32, f32, Color)>> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(LOGO_PNG)).read_info().ok()?;
    let (color, depth) = reader.output_color_type();
    if color != png::ColorType::Rgba || depth != png::BitDepth::Eight {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut data).ok()?;
    let width = info.width as usize;
    let pixels = data[..info.buffer_size()]
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, p)| p[3] > 0)
        .map(|(i, p)| ((i % width) as f32, (i / width) as f32, Color::from_rgba8(p[0], p[1], p[2], f32::from(p[3]) / 255.0)))
        .collect();
    Some(pixels)
}

impl<M> Program<M> for Logo {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: iced::mouse::Cursor) -> Vec<Geometry> {
        let geometry = self.cache.draw(renderer, bounds.size(), |frame| {
            // Slightly overlapping squares so no seams appear at fractional scales.
            for (x, y, color) in &self.pixels {
                frame.fill_rectangle(Point::new(*x, *y), Size::new(1.15, 1.15), *color);
            }
        });
        vec![geometry]
    }
}

/// Button icons, drawn by hand (independent of system fonts).
#[derive(Clone, Copy)]
enum Glyph {
    Plus,
    Search,
    Gear,
    Broadcast,
    Minimize,
    Maximize,
    Restore,
    Close,
}

struct GlyphProgram {
    glyph: Glyph,
    color: Color,
}

impl<M> Program<M> for GlyphProgram {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: iced::mouse::Cursor) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let stroke = Stroke::default().with_width(1.4).with_color(self.color).with_line_cap(LineCap::Round);
        let (w, h) = (bounds.width, bounds.height);
        let (cx, cy) = (w / 2.0, h / 2.0);
        let line = |frame: &mut canvas::Frame, a: (f32, f32), b: (f32, f32)| {
            frame.stroke(&Path::line(Point::new(a.0, a.1), Point::new(b.0, b.1)), stroke);
        };
        let square = |frame: &mut canvas::Frame, x: f32, y: f32, side: f32| {
            frame.stroke(&Path::rectangle(Point::new(x, y), Size::new(side, side)), stroke);
        };
        match self.glyph {
            Glyph::Plus => {
                let r = w * 0.28;
                line(&mut frame, (cx - r, cy), (cx + r, cy));
                line(&mut frame, (cx, cy - r), (cx, cy + r));
            }
            Glyph::Search => {
                // A magnifying glass: a lens with a handle to the lower right.
                let radius = w * 0.2;
                let (lx, ly) = (cx - w * 0.06, cy - h * 0.06);
                frame.stroke(&Path::circle(Point::new(lx, ly), radius), stroke);
                let diagonal = std::f32::consts::FRAC_1_SQRT_2;
                let start = (lx + radius * diagonal, ly + radius * diagonal);
                line(&mut frame, start, (cx + w * 0.26, cy + h * 0.26));
            }
            Glyph::Gear => {
                // A ring with eight teeth.
                frame.stroke(&Path::circle(Point::new(cx, cy), w * 0.17), stroke);
                for step in 0..8 {
                    let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                    let (sin, cos) = angle.sin_cos();
                    let (inner, outer) = (w * 0.27, w * 0.38);
                    line(&mut frame, (cx + cos * inner, cy + sin * inner), (cx + cos * outer, cy + sin * outer));
                }
            }
            Glyph::Broadcast => {
                // A dot between two pairs of waves: "((·))".
                frame.fill(&Path::circle(Point::new(cx, cy), w * 0.07), self.color);
                for (radius, sweep) in [(w * 0.2, 0.8_f32), (w * 0.34, 0.7)] {
                    for side in [0.0, std::f32::consts::PI] {
                        let arc = canvas::path::Arc {
                            center: Point::new(cx, cy),
                            radius,
                            start_angle: iced::Radians(side - sweep),
                            end_angle: iced::Radians(side + sweep),
                        };
                        frame.stroke(&Path::new(|builder| builder.arc(arc)), stroke);
                    }
                }
            }
            Glyph::Minimize => line(&mut frame, (cx - 4.0, cy + 2.0), (cx + 4.0, cy + 2.0)),
            Glyph::Maximize => square(&mut frame, cx - 4.0, cy - 4.0, 8.0),
            Glyph::Restore => {
                square(&mut frame, cx - 4.0, cy - 2.0, 6.5);
                line(&mut frame, (cx - 2.0, cy - 4.0), (cx + 4.0, cy - 4.0));
                line(&mut frame, (cx + 4.0, cy - 4.0), (cx + 4.0, cy + 2.0));
            }
            Glyph::Close => {
                let r = w * 0.3;
                line(&mut frame, (cx - r, cy - r), (cx + r, cy + r));
                line(&mut frame, (cx - r, cy + r), (cx + r, cy - r));
            }
        }
        vec![frame.into_geometry()]
    }
}

/// Round button with a drawn icon.
fn glyph_button(glyph: Glyph, size: f32, color: Color, event: Event) -> Element<'static, Event> {
    let icon = Canvas::new(GlyphProgram { glyph, color }).width(size).height(size);
    button(icon)
        .padding(0)
        .width(size)
        .height(size)
        .on_press(event)
        .style(move |_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then_some(Background::Color(hover())),
                border: Border { radius: (size / 2.0).into(), ..Border::default() },
                ..button::Style::default()
            }
        })
        .into()
}

/// The broadcast switch: copper and framed while broadcast is on.
fn broadcast_button(on: bool) -> Element<'static, Event> {
    let color = if on { colors::to_iced(colors::palette().copper) } else { muted() };
    let icon = Canvas::new(GlyphProgram { glyph: Glyph::Broadcast, color }).width(BUTTON_SIZE).height(BUTTON_SIZE);
    button(icon)
        .padding(0)
        .width(BUTTON_SIZE)
        .height(BUTTON_SIZE)
        .on_press(Event::ToggleBroadcast)
        .style(move |_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then_some(Background::Color(hover())),
                border: Border {
                    color: if on { colors::to_iced(colors::palette().copper) } else { Color::TRANSPARENT },
                    width: if on { 1.0 } else { 0.0 },
                    radius: (BUTTON_SIZE / 2.0).into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn tab_view(bar: &Bar<'_>, tab: &TabLabel, width: f32, chars: usize) -> Element<'static, Event> {
    let active = tab.id == bar.active;
    let dragged = bar.dragging == Some(tab.id);
    let show_close = active || bar.hovered == Some(tab.id);
    let label = text(truncate_title(&tab.title, chars))
        .size(TAB_FONT_SIZE)
        .font(FONT)
        .wrapping(text::Wrapping::None)
        .color(if active { text_color() } else { muted() })
        .width(Length::Fill);
    let close: Element<'static, Event> = if show_close {
        glyph_button(Glyph::Close, CLOSE_SIZE, muted(), Event::CloseTab(tab.id))
    } else {
        Space::new().width(CLOSE_SIZE).height(CLOSE_SIZE).into()
    };
    let content = row![]
        .push(tab.live.then(crate::guard::live_dot))
        .push(label)
        .push(close)
        .spacing(4)
        .padding([0.0, TAB_PADDING])
        .align_y(iced::Alignment::Center)
        .height(Length::Fill);
    // Underline: accent on the active (and the dragged) tab.
    let underline = container(Space::new())
        .width(Length::Fill)
        .height(2)
        .style(move |_| container::Style {
            background: (active || dragged).then_some(Background::Color(accent())),
            ..container::Style::default()
        });
    let hovered = bar.hovered == Some(tab.id);
    let body = container(column![content, underline])
        .width(width)
        .height(TAB_HEIGHT)
        .style(move |_| container::Style {
            background: if active {
                Some(Background::Color(tab_active()))
            } else if hovered || dragged {
                Some(Background::Color(hover()))
            } else {
                None
            },
            border: Border { radius: 6.0.into(), ..Border::default() },
            ..container::Style::default()
        });
    mouse_area(body)
        .on_press(Event::SelectTab(tab.id))
        .on_middle_press(Event::CloseTab(tab.id))
        .on_enter(Event::HoverTab(Some(tab.id)))
        .on_exit(Event::HoverTab(None))
        .interaction(Interaction::Pointer)
        .into()
}

/// The header bar: logo, tabs, "+", the settings gear and window buttons.
pub fn view<'a>(bar: &Bar<'_>, logo: &'a Logo) -> Element<'a, Event> {
    let layout = strip_layout(bar.window_width, bar.tabs.len());
    let chars = title_chars(bar.window_width, bar.tabs.len());
    let logo = Canvas::new(logo).width(LOGO_SIZE).height(LOGO_SIZE);
    let mut tabs = row![].spacing(TAB_SPACING).align_y(iced::Alignment::Center);
    for tab in bar.tabs {
        tabs = tabs.push(tab_view(bar, tab, layout.tab_width, chars));
    }
    // The strip scrolls (wheel handling is in `Bar` below); "+" stays next to it.
    let strip = iced::widget::scrollable(tabs)
        .id(STRIP_ID)
        .direction(scrollable::Direction::Horizontal(Scrollbar::new().width(0).scroller_width(0).margin(0)))
        .width(layout.viewport)
        .height(TAB_HEIGHT)
        .on_scroll(|viewport| Event::Scrolled(viewport.absolute_offset().x));
    let tabs = row![strip, glyph_button(Glyph::Plus, BUTTON_SIZE, muted(), Event::NewTab), Space::new().width(Length::Fill)]
        .spacing(TAB_SPACING)
        .align_y(iced::Alignment::Center);
    let maximize = if bar.maximized { Glyph::Restore } else { Glyph::Maximize };
    let controls = row![
        broadcast_button(bar.broadcast),
        glyph_button(Glyph::Search, BUTTON_SIZE, text_color(), Event::OpenSearch),
        glyph_button(Glyph::Gear, BUTTON_SIZE, text_color(), Event::OpenSettings),
        glyph_button(Glyph::Minimize, BUTTON_SIZE, text_color(), Event::Minimize),
        glyph_button(maximize, BUTTON_SIZE, text_color(), Event::ToggleMaximize),
        glyph_button(Glyph::Close, BUTTON_SIZE, text_color(), Event::CloseWindow),
    ]
    .spacing(4);
    let content = row![logo, tabs.width(Length::Fill), controls]
        .spacing(8)
        .padding([0.0, 8.0])
        .align_y(iced::Alignment::Center)
        .height(BAR_HEIGHT);
    let styled = container(content)
        .width(Length::Fill)
        .height(BAR_HEIGHT)
        .style(|_| container::Style {
            background: Some(Background::Color(bar_background())),
            ..container::Style::default()
        });
    // Anything the elements do not handle themselves drags the window.
    mouse_area(styled).on_press(Event::BarPress).on_scroll(Event::Wheel).into()
}

/// The zones for resizing the window in a window of `size`: four corner
/// squares and four edge strips between them. Corners come first.
fn resize_zones(size: Size) -> [(Direction, Rectangle, Interaction); 8] {
    let rect = |x: f32, y: f32, width: f32, height: f32| Rectangle { x, y, width: width.max(0.0), height: height.max(0.0) };
    let (w, h) = (size.width, size.height);
    let top_w = w - 2.0 * TOP_CORNER;
    let side_h = h - TOP_CORNER - CORNER;
    [
        (Direction::NorthWest, rect(0.0, 0.0, TOP_CORNER, TOP_CORNER), Interaction::ResizingDiagonallyDown),
        (Direction::NorthEast, rect(w - TOP_CORNER, 0.0, TOP_CORNER, TOP_CORNER), Interaction::ResizingDiagonallyUp),
        (Direction::SouthWest, rect(0.0, h - CORNER, CORNER, CORNER), Interaction::ResizingDiagonallyUp),
        (Direction::SouthEast, rect(w - CORNER, h - CORNER, CORNER, CORNER), Interaction::ResizingDiagonallyDown),
        (Direction::North, rect(TOP_CORNER, 0.0, top_w, EDGE), Interaction::ResizingVertically),
        (Direction::South, rect(CORNER, h - EDGE, w - 2.0 * CORNER, EDGE), Interaction::ResizingVertically),
        (Direction::West, rect(0.0, TOP_CORNER, EDGE, side_h), Interaction::ResizingHorizontally),
        (Direction::East, rect(w - EDGE, TOP_CORNER, EDGE, side_h), Interaction::ResizingHorizontally),
    ]
}

/// Invisible zones at edges and corners for resizing the window; without a
/// decoration frame there would be no handle otherwise. Empty when maximized.
pub fn resize_edges(enabled: bool) -> Element<'static, Event> {
    if !enabled {
        return Space::new().width(Length::Fill).height(Length::Fill).into();
    }
    responsive(|size| {
        let zones = resize_zones(size).into_iter().map(|(direction, area, interaction)| {
            let handle = mouse_area(Space::new().width(area.width).height(area.height))
                .on_press(Event::Resize(direction))
                .interaction(interaction);
            Element::from(
                container(handle)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(Padding { top: area.y, left: area.x, right: 0.0, bottom: 0.0 }),
            )
        });
        stack(zones).width(Length::Fill).height(Length::Fill).into()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_titles_stay_unchanged() {
        assert_eq!(truncate_title("bash", 10), "bash");
        assert_eq!(truncate_title("1234567890", 10), "1234567890");
    }

    #[test]
    fn long_titles_get_an_ellipsis() {
        assert_eq!(truncate_title("abcdefghijkl", 6), "abcde…");
        assert_eq!(truncate_title("äöüäöüäöü", 4), "äöü…");
    }

    #[test]
    fn more_tabs_mean_shorter_titles() {
        let one = title_chars(1200.0, 1);
        let many = title_chars(1200.0, 12);
        assert!(many < one);
        assert!(many >= 2);
        // With one tab the maximum width limits, not the window.
        assert_eq!(one, title_chars(3000.0, 1));
    }

    /// Direction of the resize zone under `point`, if any.
    fn hit_test(point: Point, size: Size) -> Option<Direction> {
        resize_zones(size).into_iter().find(|(_, area, _)| area.contains(point)).map(|(direction, _, _)| direction)
    }

    #[test]
    fn resize_zones_cover_edges_and_corners() {
        let size = Size::new(800.0, 600.0);
        let at = |x: f32, y: f32| format!("{:?}", hit_test(Point::new(x, y), size));
        // Corners: the whole square, not only the strip along the edges.
        assert_eq!(at(0.0, 0.0), "Some(NorthWest)");
        assert_eq!(at(TOP_CORNER - 1.0, TOP_CORNER - 1.0), "Some(NorthWest)");
        assert_eq!(at(800.0 - TOP_CORNER, TOP_CORNER - 1.0), "Some(NorthEast)");
        assert_eq!(at(10.0, 590.0), "Some(SouthWest)");
        assert_eq!(at(799.0, 599.0), "Some(SouthEast)");
        // Edges between the corners.
        assert_eq!(at(400.0, 1.0), "Some(North)");
        assert_eq!(at(400.0, 598.0), "Some(South)");
        assert_eq!(at(1.0, 300.0), "Some(West)");
        assert_eq!(at(798.0, 300.0), "Some(East)");
        // Inside the window and just past the zones: nothing.
        assert_eq!(at(400.0, 300.0), "None");
        assert_eq!(at(400.0, EDGE + 1.0), "None");
        assert_eq!(at(EDGE + 1.0, 300.0), "None");
        assert_eq!(at(CORNER + 1.0, CORNER + 1.0), "None");
        assert_eq!(at(TOP_CORNER + 1.0, TOP_CORNER + 1.0), "None");
        assert_eq!(at(799.0 - CORNER, 599.0 - CORNER), "None");
    }

    /// Bounds of the logo and the buttons on the right in a bar of `width`,
    /// as `view` lays them out (8 px padding, buttons 4 px apart, centred).
    fn bar_controls(width: f32) -> Vec<Rectangle> {
        let centred = |x: f32, side: f32| Rectangle { x, y: (BAR_HEIGHT - side) / 2.0, width: side, height: side };
        let mut controls = vec![centred(8.0, LOGO_SIZE)];
        for i in 0..CONTROL_COUNT as usize {
            let right = width - 8.0 - i as f32 * (BUTTON_SIZE + 4.0);
            controls.push(centred(right - BUTTON_SIZE, BUTTON_SIZE));
        }
        controls
    }

    #[test]
    fn resize_zones_leave_the_bar_controls_free() {
        for width in [400.0, 800.0, 1920.0] {
            let zones = resize_zones(Size::new(width, 600.0));
            for control in bar_controls(width) {
                for (direction, zone, _) in &zones {
                    assert!(zone.intersection(&control).is_none(), "{direction:?} zone {zone:?} overlaps {control:?}");
                }
            }
        }
        // The close button's top right corner closes the window.
        let close = bar_controls(800.0)[1];
        let corner = Point::new(close.x + close.width - 0.5, close.y + 0.5);
        assert!(hit_test(corner, Size::new(800.0, 600.0)).is_none());
    }

    #[test]
    fn chrome_width_matches_the_bar_layout() {
        // Outer row: padding, logo, tab row, controls and the two gaps between them.
        let outer = 2.0 * 8.0 + LOGO_SIZE + (6.0 * BUTTON_SIZE + 5.0 * 4.0) + 2.0 * 8.0;
        // Tab row `[strip, +, filler]`: the "+" button and two gaps.
        let tab_row = BUTTON_SIZE + 2.0 * TAB_SPACING;
        assert_eq!(CHROME_WIDTH, outer + tab_row);
        // With overflowing tabs, the strip leaves the "+" button its full size.
        let width = 1000.0;
        let layout = strip_layout(width, 30);
        assert!(layout.content > layout.viewport);
        assert_eq!(width - outer - layout.viewport - 2.0 * TAB_SPACING, BUTTON_SIZE);
    }

    #[test]
    fn resize_zones_do_not_overlap() {
        let zones = resize_zones(Size::new(800.0, 600.0));
        for (i, (_, a, _)) in zones.iter().enumerate() {
            for (_, b, _) in &zones[i + 1..] {
                assert!(a.intersection(b).is_none(), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn few_tabs_fit_without_scrolling() {
        let layout = strip_layout(1200.0, 3);
        assert_eq!(layout.tab_width, TAB_MAX_WIDTH);
        assert_eq!(layout.viewport, layout.content);
        assert_eq!(layout.clamp(500.0), 0.0);
    }

    #[test]
    fn many_tabs_keep_their_minimum_width_and_scroll() {
        let layout = strip_layout(1000.0, 20);
        assert_eq!(layout.tab_width, TAB_MIN_WIDTH);
        assert!(layout.content > layout.viewport);
        assert!(layout.viewport <= 1000.0 - CHROME_WIDTH + 0.01);
        let max = layout.content - layout.viewport;
        assert_eq!(layout.clamp(-5.0), 0.0);
        assert_eq!(layout.clamp(1.0e6), max);
    }

    #[test]
    fn active_tab_is_scrolled_into_view() {
        let layout = strip_layout(1000.0, 20);
        let step = layout.tab_width + TAB_SPACING;
        // Already visible: no change.
        assert_eq!(layout.ensure_visible(0.0, 0), 0.0);
        // Beyond the right edge: its right edge lines up with the viewport's.
        let offset = layout.ensure_visible(0.0, 10);
        assert_eq!(offset, 10.0 * step + layout.tab_width - layout.viewport);
        assert!(offset > 0.0);
        // Left of the viewport: its left edge lines up.
        assert_eq!(layout.ensure_visible(offset, 2), 2.0 * step);
        // Last tab: clamped to the end.
        assert_eq!(layout.ensure_visible(0.0, 19), layout.content - layout.viewport);
        // A stale offset beyond the end is repaired.
        assert_eq!(layout.ensure_visible(1.0e6, 19), layout.content - layout.viewport);
    }

    #[test]
    fn wheel_down_scrolls_right() {
        assert!(wheel_delta(ScrollDelta::Lines { x: 0.0, y: -1.0 }) > 0.0);
        assert!(wheel_delta(ScrollDelta::Lines { x: 0.0, y: 1.0 }) < 0.0);
        assert_eq!(wheel_delta(ScrollDelta::Pixels { x: 0.0, y: -12.0 }), 12.0);
    }

    #[test]
    fn logo_pixels_are_decoded() {
        assert!(!Logo::load().pixels.is_empty());
    }
}
