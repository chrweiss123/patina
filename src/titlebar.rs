// SPDX-License-Identifier: GPL-3.0-or-later
//! Kopfleiste mit Tabs und Fenstersteuerung (Client-side Decorations).
//!
//! Das Modul zeichnet nur und meldet Ereignisse als [`Event`]; die Zustandsänderungen
//! (Tabs, Fenster) führt die Anwendung aus.

use iced::mouse::Interaction;
use iced::widget::canvas::{self, Cache, Canvas, Geometry, LineCap, Path, Program, Stroke};
use iced::widget::{button, column, container, mouse_area, row, text, Space};
use iced::window::Direction;
use iced::{Background, Border, Color, Element, Font, Length, Point, Rectangle, Renderer, Size, Theme};

/// Kennung eines Tabs; bleibt beim Umsortieren gleich.
pub type TabId = u64;

// TODO: später durch die Konstanten aus `colors.rs` ersetzen.
const BAR_BACKGROUND: Color = Color::from_rgb(0x1b as f32 / 255.0, 0x18 as f32 / 255.0, 0x16 as f32 / 255.0);
const TAB_ACTIVE: Color = Color::from_rgb(0x26 as f32 / 255.0, 0x20 as f32 / 255.0, 0x1c as f32 / 255.0);
const HOVER: Color = Color::from_rgb(0x2a as f32 / 255.0, 0x1f as f32 / 255.0, 0x1a as f32 / 255.0);
const ACCENT: Color = Color::from_rgb(0x4f as f32 / 255.0, 0xa2 as f32 / 255.0, 0x8e as f32 / 255.0);
const TEXT: Color = Color::from_rgb(0xf4 as f32 / 255.0, 0xf0 as f32 / 255.0, 0xe8 as f32 / 255.0);
const MUTED: Color = Color::from_rgb(0xa3 as f32 / 255.0, 0x9a as f32 / 255.0, 0x8e as f32 / 255.0);

/// Höhe der Kopfleiste in Pixeln.
pub const BAR_HEIGHT: f32 = 38.0;
const TAB_HEIGHT: f32 = 30.0;
/// Größte Breite eines Tabs.
const TAB_MAX_WIDTH: f32 = 220.0;
const TAB_FONT_SIZE: f32 = 13.0;
/// Zeichenbreite der (nichtproportionalen) Tab-Schrift.
const TAB_CHAR_WIDTH: f32 = TAB_FONT_SIZE * 0.602;
const TAB_PADDING: f32 = 8.0;
const CLOSE_SIZE: f32 = 18.0;
const BUTTON_SIZE: f32 = 26.0;
const LOGO_SIZE: f32 = 24.0;
/// Platz der Kopfleiste neben den Tabs: Logo, „+“, Fenstertasten und Abstände.
const CHROME_WIDTH: f32 = 8.0 + LOGO_SIZE + 8.0 + 6.0 + BUTTON_SIZE + 8.0 + 3.0 * BUTTON_SIZE + 2.0 * 4.0 + 8.0;
/// Kleinste Breite eines Tabs, auch bei sehr vielen Tabs.
const TAB_MIN_WIDTH: f32 = 48.0;

/// Breite der unsichtbaren Zonen zum Ändern der Fenstergröße.
const EDGE: f32 = 4.0;
const CORNER: f32 = 12.0;

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo/png/patina-icon-24.png");
const FONT: Font = Font::with_name("DejaVu Sans Mono");

/// Was die Kopfleiste meldet.
#[derive(Clone, Debug)]
pub enum Event {
    /// Tab angeklickt (auch Beginn des Ziehens).
    SelectTab(TabId),
    CloseTab(TabId),
    /// Zeiger betritt einen Tab bzw. verlässt alle.
    HoverTab(Option<TabId>),
    NewTab,
    /// Druck auf freie Fläche der Leiste: Fenster ziehen, bei Doppelklick maximieren.
    BarPress,
    Minimize,
    ToggleMaximize,
    CloseWindow,
    /// Größenänderung an einer Kante oder Ecke beginnen.
    Resize(Direction),
}

/// Ein Tab, wie ihn die Leiste zeigt.
pub struct TabLabel {
    pub id: TabId,
    pub title: String,
}

/// Alles, was die Kopfleiste zum Zeichnen braucht.
pub struct Bar<'a> {
    pub tabs: &'a [TabLabel],
    pub active: TabId,
    pub hovered: Option<TabId>,
    /// Tab, der gerade mit der Maus verschoben wird.
    pub dragging: Option<TabId>,
    pub window_width: f32,
    pub maximized: bool,
}

/// Kürzt einen Titel auf höchstens `max_chars` Zeichen und hängt bei Bedarf „…“ an.
pub fn truncate_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut short: String = title.chars().take(keep).collect();
    short.push('…');
    short
}

/// Breite eines Tabs: gleichmäßig aufgeteilt, höchstens `TAB_MAX_WIDTH`.
fn tab_width(window_width: f32, tab_count: usize) -> f32 {
    let count = tab_count.max(1) as f32;
    ((window_width - CHROME_WIDTH) / count).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
}

/// Zeichen, die in einen Tab bei dieser Fensterbreite passen.
fn title_chars(window_width: f32, tab_count: usize) -> usize {
    let inner = tab_width(window_width, tab_count) - 2.0 * TAB_PADDING - CLOSE_SIZE - 4.0;
    (inner / TAB_CHAR_WIDTH).floor().max(2.0) as usize
}

/// Das Logo als Pixelraster, einmal aus dem eingebetteten PNG gelesen.
pub struct Logo {
    pixels: Vec<(f32, f32, Color)>,
    cache: Cache,
}

impl Logo {
    /// Liest das PNG; schlägt das fehl, bleibt der Platz leer.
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
            // Leicht überlappende Quadrate, damit bei gebrochenen Skalierungen keine Nähte entstehen.
            for (x, y, color) in &self.pixels {
                frame.fill_rectangle(Point::new(*x, *y), Size::new(1.15, 1.15), *color);
            }
        });
        vec![geometry]
    }
}

/// Symbole der Tasten, selbst gezeichnet (unabhängig von Systemschriften).
#[derive(Clone, Copy)]
enum Glyph {
    Plus,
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

/// Runde Taste mit gezeichnetem Symbol.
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
                background: hovered.then_some(Background::Color(HOVER)),
                border: Border { radius: (size / 2.0).into(), ..Border::default() },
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
        .color(if active { TEXT } else { MUTED })
        .width(Length::Fill);
    let close: Element<'static, Event> = if show_close {
        glyph_button(Glyph::Close, CLOSE_SIZE, MUTED, Event::CloseTab(tab.id))
    } else {
        Space::new().width(CLOSE_SIZE).height(CLOSE_SIZE).into()
    };
    let content = row![label, close]
        .spacing(4)
        .padding([0.0, TAB_PADDING])
        .align_y(iced::Alignment::Center)
        .height(Length::Fill);
    // Unterstrich: Akzent beim aktiven (und beim gezogenen) Tab.
    let underline = container(Space::new())
        .width(Length::Fill)
        .height(2)
        .style(move |_| container::Style {
            background: (active || dragged).then_some(Background::Color(ACCENT)),
            ..container::Style::default()
        });
    let hovered = bar.hovered == Some(tab.id);
    let body = container(column![content, underline])
        .width(width)
        .height(TAB_HEIGHT)
        .style(move |_| container::Style {
            background: if active {
                Some(Background::Color(TAB_ACTIVE))
            } else if hovered || dragged {
                Some(Background::Color(HOVER))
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

/// Die Kopfleiste: Logo, Tabs, „+“ und Fenstertasten.
pub fn view<'a>(bar: &Bar<'_>, logo: &'a Logo) -> Element<'a, Event> {
    let width = tab_width(bar.window_width, bar.tabs.len());
    let chars = title_chars(bar.window_width, bar.tabs.len());
    let logo = Canvas::new(logo).width(LOGO_SIZE).height(LOGO_SIZE);
    let mut tabs = row![].spacing(2).align_y(iced::Alignment::Center);
    for tab in bar.tabs {
        tabs = tabs.push(tab_view(bar, tab, width, chars));
    }
    tabs = tabs
        .push(glyph_button(Glyph::Plus, BUTTON_SIZE, MUTED, Event::NewTab))
        .push(Space::new().width(Length::Fill));
    let maximize = if bar.maximized { Glyph::Restore } else { Glyph::Maximize };
    let controls = row![
        glyph_button(Glyph::Minimize, BUTTON_SIZE, TEXT, Event::Minimize),
        glyph_button(maximize, BUTTON_SIZE, TEXT, Event::ToggleMaximize),
        glyph_button(Glyph::Close, BUTTON_SIZE, TEXT, Event::CloseWindow),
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
            background: Some(Background::Color(BAR_BACKGROUND)),
            ..container::Style::default()
        });
    // Alles, was die Elemente nicht selbst behandeln, zieht das Fenster.
    mouse_area(styled).on_press(Event::BarPress).into()
}

/// Unsichtbare Zonen an Kanten und Ecken zum Ändern der Fenstergröße; ohne Rahmen
/// der Dekoration gäbe es sonst keinen Griff. Im maximierten Zustand leer.
pub fn resize_edges(enabled: bool) -> Element<'static, Event> {
    if !enabled {
        return Space::new().width(Length::Fill).height(Length::Fill).into();
    }
    let zone = |direction: Direction, width: Length, height: Length, interaction: Interaction| -> Element<'static, Event> {
        mouse_area(Space::new().width(width).height(height))
            .on_press(Event::Resize(direction))
            .interaction(interaction)
            .into()
    };
    let top = row![
        zone(Direction::NorthWest, CORNER.into(), EDGE.into(), Interaction::ResizingDiagonallyDown),
        zone(Direction::North, Length::Fill, EDGE.into(), Interaction::ResizingVertically),
        zone(Direction::NorthEast, CORNER.into(), EDGE.into(), Interaction::ResizingDiagonallyUp),
    ];
    let middle = row![
        zone(Direction::West, EDGE.into(), Length::Fill, Interaction::ResizingHorizontally),
        Space::new().width(Length::Fill).height(Length::Fill),
        zone(Direction::East, EDGE.into(), Length::Fill, Interaction::ResizingHorizontally),
    ]
    .height(Length::Fill);
    let bottom = row![
        zone(Direction::SouthWest, CORNER.into(), EDGE.into(), Interaction::ResizingDiagonallyUp),
        zone(Direction::South, Length::Fill, EDGE.into(), Interaction::ResizingVertically),
        zone(Direction::SouthEast, CORNER.into(), EDGE.into(), Interaction::ResizingDiagonallyDown),
    ];
    column![top, middle, bottom].width(Length::Fill).height(Length::Fill).into()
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
        // Bei einem Tab begrenzt die Höchstbreite, nicht das Fenster.
        assert_eq!(one, title_chars(3000.0, 1));
    }

    #[test]
    fn logo_pixels_are_decoded() {
        assert!(!Logo::load().pixels.is_empty());
    }
}
