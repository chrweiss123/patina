// SPDX-License-Identifier: GPL-3.0-or-later
//! Rendering of the terminal grid as an iced canvas: backgrounds, text,
//! cursor, selection and the mouse wheel (scrollback or forwarding to programs).

use std::sync::Arc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use iced::advanced::graphics::text::{font_system, Paragraph};
use iced::advanced::text::{Paragraph as _, Text as CoreText};
use iced::alignment::Vertical;
use iced::font::{Style, Weight};
use iced::keyboard;
use iced::mouse::{self, ScrollDelta};
use iced::widget::canvas::{self, Action, Cache, Event, Frame, Geometry, Program, Text};
use iced::widget::text::{Alignment, LineHeight, Shaping, Wrapping};
use iced::{Font, Pixels, Point, Rectangle, Renderer, Size, Theme};
use std::time::{Duration, Instant};

use crate::blocks::{self, BlockId};
use crate::boxdraw;
use crate::colors::{self, dimmed, rgb_for_index_in, to_iced};
use crate::graphics;
use crate::hostlinks;
use crate::hyperlinks;
use crate::i18n::{fill, tr};
use crate::links;
use crate::mouse_report::{self, Button};
use crate::search::{self, Highlight};
use crate::session::{Listener, PaneId};
use crate::theme;
use crate::timestamp;
use crate::userhost;

/// Line height as a multiple of the font size.
const LINE_HEIGHT_FACTOR: f32 = 1.3;
/// Lines per mouse wheel notch.
const WHEEL_LINES: f32 = 3.0;

/// How strongly the visual bell washes the pane in the accent colour.
const BELL_WASH_ALPHA: f32 = 0.14;
/// Longest interval between clicks for double and triple clicks.
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(400);
/// Thickness of underlines and the beam cursor in pixels.
const LINE_THICKNESS: f32 = 1.5;

/// The width texts drawn on the canvas are laid out in: wide enough that nothing wraps, but
/// finite. The text engine starts a line whose first strong character is right-to-left
/// (Hebrew, Arabic) at the right end of that width and moves it back by the free space; with
/// an infinite width that is infinity, and such text was never drawn (found by the stress
/// tests: an overflow in the glyph cache in builds with overflow checks).
const TEXT_MAX_WIDTH: f32 = 1.0e6;

/// The default terminal font (bundled; see `fonts`).
pub const DEFAULT_FONT: Font = crate::fonts::TERMINAL_FONT;

/// Size of a grid cell in pixels together with its font and font size.
#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    /// Family the text is drawn with (weight and style are set per cell).
    pub font: Font,
}

/// Loads the bundled fonts into the font system (once); they must be known before
/// the UI starts, otherwise a fallback font is measured.
fn load_bundled_fonts() {
    static FONTS_LOADED: std::sync::Once = std::sync::Once::new();
    FONTS_LOADED.call_once(|| {
        let mut fonts = font_system().write().expect("font system not poisoned");
        for bytes in crate::fonts::FONT_FILES {
            fonts.load_font(std::borrow::Cow::Borrowed(bytes));
        }
    });
}

/// Whether a font family with exactly this name is installed (or bundled).
fn family_installed(name: &str) -> bool {
    load_bundled_fonts();
    let mut fonts = font_system().write().expect("font system not poisoned");
    let found = fonts
        .raw()
        .db()
        .faces()
        .any(|face| face.families.iter().any(|(family, _)| family == name));
    found
}

/// Maximum number of distinct family names kept for the lifetime of the program.
const MAX_INTERNED_FAMILIES: usize = 32;

type Interned = std::collections::HashMap<String, &'static str>;

/// `Font::with_name` needs a `'static` name. Names are leaked once and reused; the
/// number is bounded, so cycling through fonts cannot grow memory without limit.
/// `None` once the limit is reached for a new name.
fn intern_family(name: &str) -> Option<&'static str> {
    static NAMES: std::sync::Mutex<Option<Interned>> = std::sync::Mutex::new(None);
    let mut guard = NAMES.lock().ok()?;
    intern_in(guard.get_or_insert_with(Interned::new), name)
}

fn intern_in(names: &mut Interned, name: &str) -> Option<&'static str> {
    if let Some(known) = names.get(name) {
        return Some(known);
    }
    if names.len() >= MAX_INTERNED_FAMILIES {
        return None;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(name.to_owned(), leaked);
    Some(leaked)
}

/// Measures the bundled font's cell size at `font_size`.
pub fn measure_cell(font_size: f32) -> CellMetrics {
    measure_font(DEFAULT_FONT, font_size).expect("bundled font can be measured")
}

/// Measures the cell size of an installed font family (`None`: the bundled font).
/// `None` as a result if the family is not installed, cannot be kept, or measures
/// to nonsense; the caller then falls back to the bundled font.
pub fn measure_family(family: Option<&str>, font_size: f32) -> Option<CellMetrics> {
    let Some(name) = family else {
        return Some(measure_cell(font_size));
    };
    if !family_installed(name) {
        return None;
    }
    measure_font(Font::with_name(intern_family(name)?), font_size)
}

/// Measures the cell size (width from 100 characters, more precise than one).
fn measure_font(font: Font, font_size: f32) -> Option<CellMetrics> {
    const SAMPLES: usize = 100;
    load_bundled_fonts();
    let sample = "M".repeat(SAMPLES);
    let paragraph = Paragraph::with_text(CoreText {
        content: sample.as_str(),
        bounds: Size::INFINITE,
        size: Pixels(font_size),
        line_height: LineHeight::default(),
        font,
        align_x: Alignment::Left,
        align_y: Vertical::Top,
        shaping: Shaping::Basic,
        wrapping: Wrapping::None,
    });
    let width = paragraph.min_bounds().width / SAMPLES as f32;
    if !width.is_finite() || width <= 0.0 {
        return None;
    }
    Some(CellMetrics {
        width,
        height: (font_size * LINE_HEIGHT_FACTOR).round(),
        font_size,
        font,
    })
}

/// Most glyph widths remembered for [`fit_scale`]. A full store starts again only between
/// frames (see [`fitted_frame_start`]), never in the middle of one.
const MAX_FITTED: usize = 16384;

/// Longest cell text (in bytes) whose glyph is fitted: a character with a long tail of
/// combining marks is drawn as it is, and not remembered.
const MAX_FITTED_TEXT: usize = 32;

/// Widths of characters drawn on their own, per font (with weight and style) and size.
#[derive(Default)]
struct Fitted {
    widths: std::collections::HashMap<(Font, u32), std::collections::HashMap<String, f32>>,
    count: usize,
}

impl Fitted {
    fn get(&self, key: (Font, u32), text: &str) -> Option<f32> {
        self.widths
            .get(&key)
            .and_then(|widths| widths.get(text).copied())
    }

    /// Keeps a width, unless the store is full: then it is measured again until the next
    /// frame starts (and empties the store).
    fn insert(&mut self, key: (Font, u32), text: &str, width: f32) {
        if self.count >= MAX_FITTED {
            return;
        }
        self.widths
            .entry(key)
            .or_default()
            .insert(text.to_owned(), width);
        self.count += 1;
    }

    /// A frame starts: a full store starts again.
    fn frame_start(&mut self) {
        if self.count >= MAX_FITTED {
            *self = Self::default();
        }
    }
}

/// The glyph widths of [`fit_scale`], shared by all panes.
static FITTED: std::sync::Mutex<Option<Fitted>> = std::sync::Mutex::new(None);

/// A pane's frame starts to be painted: a full store of glyph widths starts again here, so
/// a screen with more distinct glyphs than it holds is not measured anew in every frame.
fn fitted_frame_start() {
    if let Ok(mut fitted) = FITTED.lock() {
        if let Some(fitted) = fitted.as_mut() {
            fitted.frame_start();
        }
    }
}

/// How much a character drawn on its own (a wide character, a glyph of a fallback font) is
/// shrunk so that it stays inside its cells, `span` pixels wide: `span / width`, never above 1
/// (nothing is drawn larger). Color emoji are wider than two cells of most fonts.
fn fit_scale(text: &str, font: Font, size: f32, span: f32) -> f32 {
    if text.len() > MAX_FITTED_TEXT {
        return 1.0;
    }
    let key = (font, size.to_bits());
    let known = FITTED
        .lock()
        .ok()
        .and_then(|fitted| fitted.as_ref()?.get(key, text));
    let width = known.unwrap_or_else(|| {
        let width = text_width(text, font, size);
        if let Ok(mut fitted) = FITTED.lock() {
            fitted
                .get_or_insert_with(Fitted::default)
                .insert(key, text, width);
        }
        width
    });
    if width.is_finite() && width > span && span > 0.0 {
        span / width
    } else {
        1.0
    }
}

/// The width of `text` shaped with fallback fonts (as `RowPainter::draw_cell_text` draws it).
fn text_width(text: &str, font: Font, size: f32) -> f32 {
    load_bundled_fonts();
    let paragraph = Paragraph::with_text(CoreText {
        content: text,
        bounds: Size::new(TEXT_MAX_WIDTH, f32::INFINITY),
        size: Pixels(size),
        line_height: LineHeight::default(),
        font,
        align_x: Alignment::Left,
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
    });
    paragraph.min_bounds().width
}

/// Colour emoji fonts, the most wanted first.
const COLOUR_EMOJI_FAMILIES: [&str; 3] = ["Noto Color Emoji", "Twemoji", "JoyPixels"];

/// The first installed colour emoji font (looked up once).
fn colour_emoji_font() -> Option<Font> {
    static FONT: std::sync::OnceLock<Option<Font>> = std::sync::OnceLock::new();
    *FONT.get_or_init(|| {
        COLOUR_EMOJI_FAMILIES
            .into_iter()
            .find(|name| family_installed(name))
            .map(Font::with_name)
    })
}

/// Whether the text of a cell `cells` wide is an emoji in its colourful form: a wide character
/// of the emoji blocks (wide there means emoji presentation), or anything with the emoji
/// variation selector (U+FE0F).
fn emoji_presentation(text: &str, cells: u8) -> bool {
    let Some(first) = text.chars().next() else {
        return false;
    };
    text.contains('\u{fe0f}')
        || (cells == 2
            && matches!(
                u32::from(first),
                0x231A..=0x23FF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x1F000..=0x1FAFF
            ))
}

/// The font for an emoji drawn on its own: an installed colour emoji font, so the text
/// engine does not take a monochrome face that has the character too (it tries DejaVu Sans
/// before Noto Color Emoji). `None`: the terminal font with its fallbacks, as for any text.
pub(crate) fn emoji_font(text: &str, cells: u8) -> Option<Font> {
    if emoji_presentation(text, cells) {
        colour_emoji_font()
    } else {
        None
    }
}

/// Messages from the view to the application.
#[derive(Debug, Clone)]
pub enum ViewEvent {
    /// The canvas has a new size.
    Resized(Size),
    /// Move the scrollback (positive = into the history).
    Scroll(i32),
    /// Send bytes to the shell (mouse reports, wheel for programs in mouse mode).
    Write(Vec<u8>),
    /// A button went down on a program that owns the mouse: focuses the pane and
    /// sends the report (empty if there is nothing to send).
    Press(Vec<u8>),
    /// Selection with the mouse.
    Select(Selecting),
    /// Middle click: paste the primary selection.
    PastePrimary,
    /// Ctrl+click on a URL.
    OpenLink(String),
    /// Ctrl+click on a link a program sent (OSC 8): its target, the text its cells show and
    /// the visible word it is part of. The application decides whether to open it, ask or
    /// ignore it (`hyperlinks::decide_link`).
    OpenHyperlink {
        uri: String,
        text: String,
        word: String,
        /// The link goes on beyond what was read (`hyperlinks::Span::cut`).
        cut: bool,
    },
    /// Right click in PuTTY mode: paste the clipboard.
    PasteClipboard,
    /// Ctrl+click on a host name or address (extra "ctrl_click_hosts"): `host` or
    /// `user@host` for the quick connect, which only opens prefilled.
    OpenHost(String),
    /// Right click: open the context menu at this window position; `block` is the
    /// finished command block under the pointer, if any.
    ContextMenu {
        position: Point,
        block: Option<BlockId>,
    },
    /// A click on the exit marker of a command block: open its menu at this window position.
    BlockMenu { block: BlockId, position: Point },
    /// The pointer moved onto another command block whose command runs or ran (`None`: off
    /// any): its header shows (see `block_header.rs`).
    BlockHover(Option<BlockId>),
    /// The pointer moved onto another host name in the output (`None`: off any), only with
    /// `host_watch` (API 4 plugins, see `plugin_extend_app.rs`). Without the user.
    HostHover(Option<String>),
    /// A click on button `action` of plugin `plugin`'s card for host name `host` (API 5): the
    /// user's own click, a `card_action` call.
    CardAction {
        plugin: String,
        action: String,
        host: String,
    },
    /// The pointer came into the pane (only with "Focus follows the mouse").
    PointerEntered,
    /// Ctrl+mouse wheel over the pane (only with "Zoom panes with Ctrl+mouse wheel"): whole
    /// steps, positive = larger.
    Zoom(i32),
    /// A plain click (no drag, no modifier) on a text log highlighting coloured: the click's
    /// selection ends as usual and the text is copied (see `loghl_app.rs`).
    CopyMatch(String),
}

/// Steps of a mouse selection.
#[derive(Debug, Clone)]
pub enum Selecting {
    Start {
        kind: SelectionType,
        point: GridPoint,
        side: Side,
    },
    Update {
        point: GridPoint,
        side: Side,
    },
    End,
}

/// Canvas for a terminal.
pub struct TerminalView<'a> {
    /// The pane shown. iced may hand this canvas the state of another tab's pane
    /// (pane grids of all tabs start with the same handles), so the state remembers it.
    pub pane: PaneId,
    pub term: &'a Arc<FairMutex<Term<Listener>>>,
    pub cache: &'a Cache,
    pub metrics: CellMetrics,
    pub focused: bool,
    /// Blink phase: `false` hides the cursor of the focused pane (see `terminal_settings`).
    pub cursor_visible: bool,
    /// Search matches to highlight.
    pub highlight: Highlight<'a>,
    /// The pane is left out of a broadcast: darker background, dimmed text.
    pub excluded: bool,
    /// The pane has a running process (an ended pane never reports the mouse).
    pub running: bool,
    /// Command blocks from the shell integration (empty without it).
    pub blocks: &'a blocks::Shared,
    /// The images programs showed in the pane (see `graphics/`).
    pub images: &'a graphics::Shared,
    /// The lines marked in the scrollback, drawn as bars at the right edge.
    pub bookmarks: Option<&'a std::cell::RefCell<crate::bookmarks::Bookmarks>>,
    /// The colours of the text area: the window's scheme, or the scheme of the pane's profile.
    pub palette: &'static colors::Palette,
    /// The `user@host` of the pane's prompts, drawn in bold colours (`None`: switched off).
    pub prompt: Option<&'a userhost::Tracker>,
    /// The live host pattern (red names).
    pub live_pattern: &'a str,
    /// The pane was opened as a live host: all its prompts' names are red.
    pub live: bool,
    /// Set when drawn: the window position of the drawing area's top-left corner (the
    /// keyboard opens the context menu at the text cursor from it).
    pub origin: &'a std::cell::Cell<Option<Point>>,
    /// PuTTY mode: a right click pastes the clipboard, Shift+right click opens the menu.
    pub putty: bool,
    /// Host names and addresses are Ctrl+clickable (extra "ctrl_click_hosts"); URLs win.
    pub host_links: bool,
    /// The keys that make links (and host names) clickable ("terminal.link_modifier").
    pub link_modifier: crate::config::LinkModifier,
    /// How much the text is dimmed toward the background (0: not; extra "dim_inactive_panes").
    pub dim: f32,
    /// The start times of commands are shown in this zone (extra "block_timestamps").
    pub stamps: Option<crate::clock::ClockZone>,
    /// The pane lights up for the visual bell right now.
    pub flash: bool,
    /// Report the pointer coming into the pane (extra "focus_follows_mouse").
    pub follow_focus: bool,
    /// Ctrl+mouse wheel zooms this pane (extra "pane_zoom").
    pub pane_zoom: bool,
    /// The selected command block (drawn with a verdigris bar).
    pub selected_block: Option<BlockId>,
    /// Letter combinations are drawn as the font's ligatures (`=>`, `==`).
    pub ligatures: bool,
    /// Log highlighting (`None`: off for this pane; see `loghl/`).
    pub loghl: Option<&'a crate::loghl::Highlighter>,
    /// IOC marks (`None`: off; see `ioc_marks.rs`).
    pub ioc_marks: Option<&'a crate::modules::soc::ioc_marks::Marker>,
    /// Presentation mode is on: what it finds is drawn masked (see `present.rs`).
    pub present: Option<&'a crate::present::Masker>,
    /// A timestamp under the pointer shows in UTC and local time ("terminal.time_hover").
    pub time_hover: bool,
    /// Report the host name under the pointer (`ViewEvent::HostHover`): a plugin may want it
    /// (API 4, a card or a host entry of the context menu).
    pub host_watch: bool,
    /// The cards plugins gave for the host name under the pointer (API 4): drawn while the
    /// pointer stays on that name.
    pub host_cards: Option<(String, Vec<crate::plugin::extend::ShownCard>)>,
}

#[derive(Default)]
pub struct ViewState {
    /// Pane this state belongs to (`None`: not used yet).
    pane: Option<PaneId>,
    size: Size,
    dragging: bool,
    /// Cell and half of the last reported selection position (saves redraws).
    drag_cell: Option<(GridPoint, Side)>,
    /// Time, grid cell and count of the last click (for double/triple click).
    last_click: Option<(Instant, GridPoint, u8)>,
    /// Fractions of lines from scrolling that have not been applied yet.
    wheel_remainder: f32,
    /// Fractions of sideways wheel notches (tilting wheel, touchpad) not reported yet.
    wheel_remainder_side: f32,
    /// Ctrl is held (URLs are then highlighted and clickable).
    ctrl: bool,
    /// Whether Shift is held (the mouse then belongs to the terminal, not the program).
    shift: bool,
    /// Whether Alt is held (part of mouse reports).
    alt: bool,
    /// Buttons (left, middle, right) whose press was reported to the program;
    /// their release is reported as well.
    held: [bool; 3],
    /// Cell (from 1) of the last pointer position that was looked at for motion reports.
    report_cell: Option<(usize, usize)>,
    /// Screen cell (row, column) of the program link under the pointer (to redraw its hover only when it changes).
    hover: Option<(usize, usize)>,
    /// Screen row and first column of the timestamp under the pointer (redrawn when it changes).
    hover_stamp: Option<(usize, usize)>,
    /// What the terminal looked like the last time it was read for a mouse event (see `TerminalView::report_mouse`).
    modes: Option<Modes>,
    /// The pointer is inside the pane (followed only with "Focus follows the mouse").
    inside: bool,
    /// The command block under the pointer, as last published (`ViewEvent::BlockHover`).
    hover_block: Option<BlockId>,
    /// The host name under the pointer, as last published (`ViewEvent::HostHover`).
    hover_host: Option<String>,
    /// The cells of that host name (canvas coordinates): the cards of plugins are placed next
    /// to them, never over them, and stay while the pointer is on them or on its way there.
    card_anchor: Option<Rectangle>,
    /// The cards as they were at the last pointer move (`None`: none were shown then).
    card_seen: Option<crate::plugin_card::Layout>,
    /// The pointer moved onto `card_seen` while they were already drawn there: only then is a
    /// press on one of their buttons taken (cards that just appeared or moved under a resting
    /// pointer never catch a click meant for what was there).
    card_armed: bool,
    /// The cell of a plain single click while log highlighting is on: a release on the same
    /// cell copies the highlighted text there.
    copy_press: Option<GridPoint>,
}

/// The terminal facts a mouse report needs.
#[derive(Clone, Copy)]
struct Modes {
    mode: TermMode,
    columns: usize,
    lines: usize,
    offset: usize,
}

impl ViewState {
    /// Claims the state for `pane` and returns the size to report, if it is new.
    /// State left over from another pane is reset, so its size is reported again
    /// and its clicks and drags do not carry over; the modifiers stay, they are
    /// the keyboard's and not the pane's.
    fn track(&mut self, pane: PaneId, size: Size) -> Option<Size> {
        if self.pane != Some(pane) {
            *self = ViewState {
                pane: Some(pane),
                ctrl: self.ctrl,
                shift: self.shift,
                alt: self.alt,
                ..ViewState::default()
            };
        }
        if size != self.size && size.width >= 1.0 && size.height >= 1.0 {
            self.size = size;
            return Some(size);
        }
        None
    }
}

impl Program<ViewEvent> for TerminalView<'_> {
    type State = ViewState;

    fn update(
        &self,
        state: &mut ViewState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<ViewEvent>> {
        if let Some(size) = state.track(self.pane, bounds.size()) {
            return Some(Action::publish(ViewEvent::Resized(size)));
        }

        if let Event::Keyboard(keyboard_event) = event {
            let modifiers = match keyboard_event {
                keyboard::Event::ModifiersChanged(modifiers) => *modifiers,
                keyboard::Event::KeyPressed { modifiers, .. }
                | keyboard::Event::KeyReleased { modifiers, .. } => *modifiers,
            };
            let links_before = self.link_keys(state);
            state.shift = modifiers.shift();
            state.alt = modifiers.alt();
            if state.ctrl != modifiers.control() {
                state.ctrl = modifiers.control();
                return Some(Action::request_redraw());
            }
            // Ctrl+Shift as the link keys: Shift alone changes whether links are shown.
            return (self.link_keys(state) != links_before).then(Action::request_redraw);
        }
        // Output or scrolling changed what lies under a resting pointer: the host name there is
        // looked up again, so no card or menu entry names one that is gone.
        if let Event::Window(iced::window::Event::RedrawRequested(_)) = event {
            if state.hover_host.is_none() || cursor.is_levitating() {
                return None;
            }
            // On the cards the host name stays (their buttons stay in reach).
            if cursor
                .position_in(bounds)
                .is_some_and(|position| self.on_cards(state, bounds.size(), position))
            {
                return None;
            }
            let found = match cursor.position_in(bounds) {
                Some(position) => {
                    let term = self.term.try_lock_unfair()?;
                    (!self.owns_mouse_in(Modes::of(&*term), state))
                        .then(|| self.watched_host_in(&term, position))
                        .flatten()
                }
                None => None,
            };
            // On the way from the name to its cards they stay as well.
            if found.is_none()
                && cursor
                    .position_in(bounds)
                    .is_some_and(|position| self.keeps_cards(state, bounds.size(), position))
            {
                return None;
            }
            // The name moved with the output: its cards move with it (never over it).
            let host = found.map(|(host, cells)| {
                state.card_anchor = Some(cells);
                host
            });
            if host == state.hover_host {
                return None;
            }
            state.hover_host = host.clone();
            return Some(Action::publish(ViewEvent::HostHover(host)));
        }
        let Event::Mouse(mouse_event) = event else {
            return None;
        };
        if let mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft = mouse_event {
            self.track_cards(state, bounds, cursor);
        }
        if self.follow_focus {
            if let Some(entered) = Self::follow_pointer(state, mouse_event, bounds, cursor) {
                return Some(entered);
            }
        }
        // A click on the cards of plugins: a button's `card_action` call (API 5), but only on
        // cards the pointer moved onto after they were drawn there (`card_armed`); any other
        // click on them does nothing (no selection starts under the cards). They never lie
        // over their host name, so a click on the name always reaches the terminal.
        if let mouse::Event::ButtonPressed(mouse::Button::Left) = mouse_event {
            if let Some(layout) = cursor.position_in(bounds).and_then(|position| {
                let layout = self.card_layout(state, bounds.size())?;
                layout.contains(position).then_some((layout, position))
            }) {
                let (layout, position) = layout;
                let armed = state.card_armed && state.card_seen.as_ref() == Some(&layout);
                let hit = layout.button_at(position).filter(|_| armed);
                return Some(match (hit, &state.hover_host) {
                    (Some(hit), Some(host)) => Action::publish(ViewEvent::CardAction {
                        plugin: hit.plugin.clone(),
                        action: hit.id.clone(),
                        host: host.clone(),
                    })
                    .and_capture(),
                    _ => Action::capture(),
                });
            }
        }
        if let Some(handled) = self.report_mouse(state, mouse_event, bounds, cursor) {
            return handled;
        }
        match mouse_event {
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                // A click on the exit marker of a command block (in the gutter left of the
                // grid or on the strip at its left edge) opens its menu.
                if let Some(block) = marker_position(bounds, cursor)
                    .filter(|_| !self.owns_mouse(state))
                    .and_then(|p| self.marker_under(p))
                {
                    let position = cursor.position()?;
                    return Some(
                        Action::publish(ViewEvent::BlockMenu { block, position }).and_capture(),
                    );
                }
                let position = cursor.position_in(bounds)?;
                // Ctrl+click on a URL opens it and does not start a selection. A link a
                // program sent (OSC 8) comes first: its target, not its text, is what opens.
                // The keys are those of "terminal.link_modifier" (Ctrl, Ctrl+Shift or none).
                if self.link_keys(state) {
                    let term = self.lock_term();
                    if let Some(span) = self.hyperlink_under_in(&term, position) {
                        return Some(
                            Action::publish(ViewEvent::OpenHyperlink {
                                uri: span.link.url,
                                text: span.text,
                                word: span.word,
                                cut: span.cut,
                            })
                            .and_capture(),
                        );
                    }
                    match self.link_or_host_under_in(&term, position) {
                        Some((link, None)) => {
                            return Some(
                                Action::publish(ViewEvent::OpenLink(link.url)).and_capture(),
                            );
                        }
                        Some((_, Some(target))) => {
                            return Some(
                                Action::publish(ViewEvent::OpenHost(target)).and_capture(),
                            );
                        }
                        None => {}
                    }
                }
                let (point, side) = self.grid_position(position);
                let count = match state.last_click {
                    Some((at, last, count))
                        if at.elapsed() < MULTI_CLICK_INTERVAL && last == point =>
                    {
                        count % 3 + 1
                    }
                    _ => 1,
                };
                state.last_click = Some((Instant::now(), point, count));
                state.copy_press = (count == 1 && !state.ctrl && !state.shift && !state.alt)
                    .then_some(point)
                    .filter(|_| self.loghl.is_some());
                state.dragging = true;
                state.drag_cell = Some((point, side));
                let kind = match count {
                    1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                // The selection only becomes visible by dragging (or multi-click).
                return Some(
                    Action::publish(ViewEvent::Select(Selecting::Start { kind, point, side }))
                        .and_capture(),
                );
            }
            mouse::Event::CursorMoved { .. } if state.dragging => {
                // Keep dragging outside the canvas too; the position is clamped.
                let absolute = cursor.position()?;
                let position = Point::new(absolute.x - bounds.x, absolute.y - bounds.y);
                let cell = self.grid_position(position);
                if state.drag_cell == Some(cell) {
                    return None;
                }
                state.drag_cell = Some(cell);
                let (point, side) = cell;
                return Some(Action::publish(ViewEvent::Select(Selecting::Update {
                    point,
                    side,
                })));
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) if state.dragging => {
                state.dragging = false;
                let clicked = state
                    .copy_press
                    .take()
                    .filter(|point| state.drag_cell.map(|(cell, _)| cell) == Some(*point));
                if let Some((point, lit)) = clicked.zip(self.loghl) {
                    let term = self.lock_term();
                    if let Some(text) = lit.text_at(&*term, point.line.0, point.column.0) {
                        return Some(Action::publish(ViewEvent::CopyMatch(text)));
                    }
                }
                return Some(Action::publish(ViewEvent::Select(Selecting::End)));
            }
            mouse::Event::CursorMoved { .. } => {
                // Keep the underline of the URL under the pointer and the target of a
                // program's link up to date (redraw only while one is or was under it), and
                // the command block whose header shows.
                // (While the terminal is busy the pointer does not wait for it: the hover stays as it was.)
                let (over, block, stamp, host) = match cursor.position_in(bounds) {
                    // Over the block's header (a layer above the canvas): it stays.
                    None if cursor.is_levitating() => {
                        // (A shown host name always has its cells.)
                        let host = state.hover_host.clone().zip(state.card_anchor);
                        (None, state.hover_block, None, host)
                    }
                    None => (None, None, None, None),
                    Some(position) => match self.term.try_lock_unfair() {
                        Some(term) => {
                            let owns = self.owns_mouse_in(Modes::of(&*term), state);
                            (
                                self.hyperlink_cell_in(&term, position),
                                self.block_at_position(&term, position, state.shift),
                                (!owns)
                                    .then(|| self.stamp_under_in(&term, position))
                                    .flatten()
                                    .map(|(row, range, _)| (row, range.start)),
                                (!owns)
                                    .then(|| self.watched_host_in(&term, position))
                                    .flatten(),
                            )
                        }
                        None => return self.link_keys(state).then(Action::request_redraw),
                    },
                };
                let changed = (std::mem::replace(&mut state.hover, over) != over)
                    | (std::mem::replace(&mut state.hover_stamp, stamp) != stamp);
                if block != state.hover_block {
                    state.hover_block = block;
                    return Some(Action::publish(ViewEvent::BlockHover(block)));
                }
                // On the cards of plugins, or on the way there from the name, the host name
                // and the cards stay (API 5: buttons).
                if cursor.position_in(bounds).is_some_and(|position| {
                    self.on_cards(state, bounds.size(), position)
                        || (host.is_none() && self.keeps_cards(state, bounds.size(), position))
                }) {
                    return Some(Action::request_redraw());
                }
                let host = host.map(|(host, cells)| {
                    state.card_anchor = Some(cells);
                    host
                });
                if host != state.hover_host {
                    state.hover_host = host.clone();
                    return Some(Action::publish(ViewEvent::HostHover(host)));
                }
                if changed || self.link_keys(state) {
                    return Some(Action::request_redraw());
                }
            }
            mouse::Event::CursorLeft if state.hover_block.is_some() => {
                state.hover_block = None;
                return Some(Action::publish(ViewEvent::BlockHover(None)));
            }
            mouse::Event::CursorLeft if state.hover_host.is_some() => {
                state.hover_host = None;
                return Some(Action::publish(ViewEvent::HostHover(None)));
            }
            mouse::Event::ButtonPressed(mouse::Button::Middle) if cursor.is_over(bounds) => {
                return Some(Action::publish(ViewEvent::PastePrimary).and_capture());
            }
            mouse::Event::ButtonPressed(mouse::Button::Right) if cursor.is_over(bounds) => {
                // A program that owns the mouse got the click in `report_mouse`
                // (Shift+right click comes here and opens the menu).
                if self.putty && !state.shift {
                    return Some(Action::publish(ViewEvent::PasteClipboard).and_capture());
                }
                let position = cursor.position()?;
                let block = cursor
                    .position_in(bounds)
                    .and_then(|inside| self.block_under(inside));
                return Some(
                    Action::publish(ViewEvent::ContextMenu { position, block }).and_capture(),
                );
            }
            _ => {}
        }

        let mouse::Event::WheelScrolled { delta } = mouse_event else {
            return None;
        };
        let position = cursor.position_in(bounds)?;
        let lines = match *delta {
            ScrollDelta::Lines { y, .. } => y * WHEEL_LINES,
            ScrollDelta::Pixels { y, .. } => y / self.metrics.height,
        };
        // Ctrl+wheel zooms the pane, also over a program that uses the mouse: one step per
        // notch of the wheel.
        if self.pane_zoom && state.ctrl {
            let notches = match *delta {
                ScrollDelta::Lines { y, .. } => y,
                ScrollDelta::Pixels { y, .. } => y / self.metrics.height / WHEEL_LINES,
            };
            state.wheel_remainder += notches;
            let steps = state.wheel_remainder.trunc();
            state.wheel_remainder -= steps;
            if steps == 0.0 {
                return Some(Action::capture());
            }
            return Some(Action::publish(ViewEvent::Zoom(steps as i32)).and_capture());
        }
        state.wheel_remainder += lines;
        let steps = state.wheel_remainder.trunc();
        state.wheel_remainder -= steps;
        // Sideways: one notch is one report (positive `x` moves the content right, which is
        // scrolling to the left).
        state.wheel_remainder_side += match *delta {
            ScrollDelta::Lines { x, .. } => x,
            ScrollDelta::Pixels { x, .. } => x / self.metrics.height / WHEEL_LINES,
        };
        let side_steps = state.wheel_remainder_side.trunc();
        state.wheel_remainder_side -= side_steps;
        if steps == 0.0 && side_steps == 0.0 {
            return None;
        }

        let Modes {
            mode,
            columns,
            lines,
            offset,
        } = Modes::of(&*self.lock_term());
        let up = steps > 0.0;
        let count = steps.abs() as usize;
        let owned = mouse_report::program_owns_mouse(mode, state.shift, offset, self.running);
        let (column, row) = report_cell(position, self.metrics, columns, lines);
        let report = |event| {
            mouse_report::encode(mode, event, self.modifiers(state), column, row)
                .unwrap_or_default()
        };
        // Only a program that owns the mouse hears about sideways scrolling; nothing of
        // Patina's own scrolls sideways.
        if steps == 0.0 {
            if !owned {
                return None;
            }
            let left = side_steps > 0.0;
            let bytes =
                report(mouse_report::Event::WheelSide { left }).repeat(side_steps.abs() as usize);
            return Some(Action::publish(ViewEvent::Write(bytes)).and_capture());
        }
        let message = if owned {
            let mut bytes = report(mouse_report::Event::Wheel { up }).repeat(count);
            if side_steps != 0.0 {
                let left = side_steps > 0.0;
                bytes.extend(
                    report(mouse_report::Event::WheelSide { left })
                        .repeat(side_steps.abs() as usize),
                );
            }
            ViewEvent::Write(bytes)
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // Alternate screen (less, vim): the mouse wheel becomes arrow keys.
            let arrow: &[u8] = match (up, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            ViewEvent::Write(arrow.repeat(count))
        } else {
            ViewEvent::Scroll(steps as i32)
        };
        Some(Action::publish(message).and_capture())
    }

    fn draw(
        &self,
        state: &ViewState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        crate::render_mode::observe(renderer);
        self.origin.set(Some(bounds.position()));
        // The frame reaches into the gutters left and right of the grid (exit markers,
        // bookmarks); the cells and backgrounds stay inside the canvas.
        let gutter = marker_gutter();
        let area = Rectangle {
            x: -gutter,
            y: 0.0,
            width: bounds.width + 2.0 * gutter,
            height: bounds.height,
        };
        let geometry = self.cache.draw_with_bounds(renderer, area, |frame| {
            let term = self.lock_term();
            let plan = blocks::lock(self.blocks).plan_for(&term, self.stamps, self.selected_block);
            let tints = self.prompt.map_or_else(Vec::new, |prompt| {
                prompt.tints(&term, self.live_pattern, self.live)
            });
            let lit = self.loghl.map_or_else(Vec::new, |lit| lit.rows(&*term));
            let ioc_marks = self
                .ioc_marks
                .map_or_else(Vec::new, |marker| marker.rows(&*term));
            let masked = self
                .present
                .map_or_else(Vec::new, |masker| masker.rows(&term));
            paint(
                frame,
                bounds.size(),
                &term,
                self.metrics,
                self.focused,
                self.cursor_visible,
                self.highlight,
                self.excluded,
                &plan,
                &tints,
                &lit,
                &ioc_marks,
                self.palette,
                self.images,
                self.dim,
                self.ligatures,
                &masked,
                self.present.is_some(),
            );
            if let Some(Ok(mut marks)) = self.bookmarks.map(std::cell::RefCell::try_borrow_mut) {
                let rows = marks.rows_in_view(&term);
                crate::bookmarks::paint(frame, &rows, self.metrics, term.columns());
            }
        });
        let mut geometries = vec![geometry];
        // The visual bell: a short wash over the whole pane, outside the cache.
        if self.flash {
            let mut frame = Frame::new(renderer, bounds.size());
            frame.fill_rectangle(
                Point::ORIGIN,
                bounds.size(),
                iced::Color {
                    a: BELL_WASH_ALPHA,
                    ..theme::tokens().verdigris
                },
            );
            geometries.push(frame.into_geometry());
        }
        // The underline lives in its own layer and does not need the cache.
        // Only a pointer inside the pane can hover a link; no need to look at the terminal otherwise.
        let Some(pointer) = cursor.position_in(bounds) else {
            return geometries;
        };
        // On the cards of plugins (API 5: to reach their buttons) nothing below them shows.
        if let Some(layout) = self
            .card_layout(state, bounds.size())
            .filter(|layout| layout.contains(pointer))
        {
            let mut frame = Frame::new(renderer, bounds.size());
            crate::plugin_card::paint(&mut frame, &layout, Some(pointer));
            geometries.push(frame.into_geometry());
            return geometries;
        }
        // One lock for everything the hover needs to know.
        let (span, plain, stamp, modes) = {
            let term = self.lock_term();
            let modes = Modes::of(&*term);
            let owns = self.owns_mouse_in(modes, state);
            let span = if owns {
                None
            } else {
                self.hyperlink_under_in(&term, pointer)
            };
            // A URL, else a host name (URLs win: a host inside one is never found).
            let plain = if span.is_none() && self.link_keys(state) && !owns {
                self.link_or_host_under_in(&term, pointer)
                    .map(|(link, target)| (link, target.is_some()))
            } else {
                None
            };
            // A timestamp, when nothing else is under the pointer.
            let stamp = if span.is_none() && plain.is_none() && !owns {
                self.stamp_shown_in(&term, pointer)
            } else {
                None
            };
            (span, plain, stamp, modes)
        };
        if let Some(span) = &span {
            let mut frame = Frame::new(renderer, bounds.size());
            self.paint_hover(
                &mut frame,
                span,
                modes,
                Some(pointer),
                self.link_keys(state),
            );
            geometries.push(frame.into_geometry());
        } else if let Some((link, host)) = plain {
            let mut frame = Frame::new(renderer, bounds.size());
            // A URL on a soft-wrapped line covers several rows; the visible ones get underlined.
            self.underline(
                &mut frame,
                link.rows(modes.columns),
                modes,
                LINE_THICKNESS,
                theme::tokens().link,
            );
            if host {
                self.paint_host_pill(&mut frame, &link.url, Some(pointer));
            } else {
                // The same pill as for a program's link: where it leads, and whether it asks.
                let span = hyperlinks::Span {
                    text: link.url.clone(),
                    word: link.url.clone(),
                    link,
                    cut: false,
                };
                self.paint_pill(&mut frame, &span, Some(pointer), true);
            }
            geometries.push(frame.into_geometry());
        } else if let Some((row, range, stamp)) = stamp {
            let mut frame = Frame::new(renderer, bounds.size());
            let line = row as i32 - modes.offset as i32;
            let rows = std::iter::once((line, range.start, range.end - 1));
            self.underline(
                &mut frame,
                rows,
                modes,
                LINE_THICKNESS,
                theme::tokens().text_tertiary,
            );
            paint_stamp_pill(&mut frame, &stamp, Some(pointer));
            geometries.push(frame.into_geometry());
        } else if let Some(layout) = self.card_layout(state, bounds.size()) {
            let mut frame = Frame::new(renderer, bounds.size());
            crate::plugin_card::paint(&mut frame, &layout, Some(pointer));
            geometries.push(frame.into_geometry());
        }
        geometries
    }

    fn mouse_interaction(
        &self,
        state: &ViewState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let inside = cursor.position_in(bounds);
        // Ctrl over a link, or over a block marker; not while the program owns the mouse.
        let over_link = || {
            self.link_keys(state)
                && inside.is_some_and(|p| {
                    let term = self.lock_term();
                    !self.owns_mouse_in(Modes::of(&*term), state)
                        && (self.hyperlink_cell_in(&term, p).is_some()
                            || self.link_or_host_under_in(&term, p).is_some())
                })
        };
        let over_marker = || {
            marker_position(bounds, cursor)
                .is_some_and(|p| !self.owns_mouse(state) && self.marker_under(p).is_some())
        };
        if over_link() || over_marker() {
            mouse::Interaction::Pointer
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

impl Modes {
    fn of<T>(term: &Term<T>) -> Self {
        Self {
            mode: *term.mode(),
            columns: term.columns(),
            lines: term.screen_lines(),
            offset: term.grid().display_offset(),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Test hook: how often the canvas of this thread waited for the terminal lock.
    static LOCKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl TerminalView<'_> {
    /// Follows the pointer into and out of the pane ("Focus follows the mouse"); the move that
    /// brings it in publishes `PointerEntered`.
    fn follow_pointer(
        state: &mut ViewState,
        event: &mouse::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<ViewEvent>> {
        match event {
            mouse::Event::CursorMoved { .. } => {
                let inside = cursor.position_in(bounds).is_some();
                let entered = inside && !state.inside;
                state.inside = inside;
                // Not while a selection is dragged into it from another pane.
                entered.then(|| Action::publish(ViewEvent::PointerEntered))
            }
            mouse::Event::CursorLeft => {
                state.inside = false;
                None
            }
            _ => None,
        }
    }

    /// Locks the terminal (waiting for the PTY thread if it is busy).
    fn lock_term(&self) -> impl std::ops::DerefMut<Target = Term<Listener>> + '_ {
        #[cfg(test)]
        LOCKS.with(|count| count.set(count.get() + 1));
        self.term.lock()
    }

    /// Whether the program in this pane owns the mouse right now.
    fn owns_mouse(&self, state: &ViewState) -> bool {
        self.owns_mouse_in(Modes::of(&*self.lock_term()), state)
    }

    /// [`Self::owns_mouse`] with the terminal's modes already read.
    fn owns_mouse_in(&self, modes: Modes, state: &ViewState) -> bool {
        mouse_report::program_owns_mouse(modes.mode, state.shift, modes.offset, self.running)
    }

    /// The modifiers a mouse report carries (Shift is never among them while
    /// a program owns the mouse, but a button may be released after it went down).
    fn modifiers(&self, state: &ViewState) -> keyboard::Modifiers {
        let mut modifiers = keyboard::Modifiers::empty();
        modifiers.set(keyboard::Modifiers::SHIFT, state.shift);
        modifiers.set(keyboard::Modifiers::ALT, state.alt);
        modifiers.set(keyboard::Modifiers::CTRL, state.ctrl);
        modifiers
    }

    /// Buttons, releases and motion for a program that owns the mouse. `None`:
    /// not for the program, the usual handling applies. `Some(action)`: handled.
    fn report_mouse(
        &self,
        state: &mut ViewState,
        event: &mouse::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Option<Action<ViewEvent>>> {
        // Events that cannot concern the program take no look at the terminal at all (the lock
        // can wait for a whole pass of the PTY thread, and every pane sees every mouse event).
        let inside = cursor.position_in(bounds).is_some();
        match event {
            mouse::Event::ButtonPressed(_) if !inside => return None,
            mouse::Event::ButtonReleased(button) => {
                // Only the release of a button whose press was reported belongs to the program.
                if !report_button(*button).is_some_and(|(_, index)| state.held[index]) {
                    return None;
                }
            }
            mouse::Event::CursorMoved { .. } if !inside => {
                state.report_cell = None;
                return None;
            }
            mouse::Event::ButtonPressed(_) | mouse::Event::CursorMoved { .. } => {}
            _ => return None,
        }
        let modes = if matches!(event, mouse::Event::CursorMoved { .. }) {
            // Motion comes often: when the terminal is busy (output is being processed or painted)
            // the last known state is good enough, and the pointer never waits for it.
            match self.term.try_lock_unfair() {
                Some(term) => Modes::of(&*term),
                None => match state.modes {
                    Some(modes) => modes,
                    None => {
                        state.report_cell = None;
                        return None;
                    }
                },
            }
        } else {
            Modes::of(&*self.lock_term())
        };
        state.modes = Some(modes);
        let Modes {
            mode,
            columns,
            lines,
            offset,
        } = modes;
        // A selection Patina started (with Shift) stays Patina's until the button is released,
        // also once Shift is let go.
        let owns = mouse_report::program_owns_mouse(
            mode,
            state.shift || state.dragging,
            offset,
            self.running,
        );
        let modifiers = self.modifiers(state);
        match event {
            mouse::Event::ButtonPressed(button) if owns => {
                let (button, index) = report_button(*button)?;
                let position = cursor.position_in(bounds)?;
                let cell = report_cell(position, self.metrics, columns, lines);
                state.held[index] = true;
                state.report_cell = Some(cell);
                let report = mouse_report::encode(
                    mode,
                    mouse_report::Event::Press(button),
                    modifiers,
                    cell.0,
                    cell.1,
                );
                Some(Some(
                    Action::publish(ViewEvent::Press(report.unwrap_or_default())).and_capture(),
                ))
            }
            // The release belongs to the program even if the pointer left the canvas or
            // the mode changed meanwhile (the report is then dropped by the modes).
            mouse::Event::ButtonReleased(button) => {
                let (button, index) = report_button(*button)?;
                if !std::mem::take(&mut state.held[index]) {
                    return None;
                }
                let cell = match cursor.position() {
                    Some(absolute) => {
                        let position = Point::new(absolute.x - bounds.x, absolute.y - bounds.y);
                        report_cell(position, self.metrics, columns, lines)
                    }
                    None => state.report_cell.unwrap_or((1, 1)),
                };
                state.report_cell = Some(cell);
                let report = mouse_report::encode(
                    mode,
                    mouse_report::Event::Release(button),
                    modifiers,
                    cell.0,
                    cell.1,
                );
                Some(report.map(|bytes| Action::publish(ViewEvent::Write(bytes)).and_capture()))
            }
            mouse::Event::CursorMoved { .. } if owns && state.hover_block.is_some() => {
                // The program took the mouse while a block's header showed: it goes (the
                // next motion is reported).
                state.hover_block = None;
                state.report_cell = None;
                Some(Some(Action::publish(ViewEvent::BlockHover(None))))
            }
            mouse::Event::CursorMoved { .. } if owns => {
                // Motion is only reported inside the grid, once per cell.
                let cell = cursor
                    .position_in(bounds)
                    .and_then(|position| grid_cell(position, self.metrics, columns, lines));
                if cell == state.report_cell {
                    return Some(None);
                }
                state.report_cell = cell;
                let (column, row) = cell?;
                let button = [Button::Left, Button::Middle, Button::Right]
                    .into_iter()
                    .zip(state.held)
                    .find_map(|(button, held)| held.then_some(button));
                let report = mouse_report::encode(
                    mode,
                    mouse_report::Event::Motion(button),
                    modifiers,
                    column,
                    row,
                );
                Some(report.map(|bytes| Action::publish(ViewEvent::Write(bytes))))
            }
            mouse::Event::CursorMoved { .. } => {
                state.report_cell = None;
                None
            }
            _ => None,
        }
    }

    /// The command block whose exit marker is under a position in the canvas (negative x:
    /// in the gutter left of the grid, where the marker is drawn).
    fn marker_under(&self, position: Point) -> Option<BlockId> {
        if position.x < -marker_gutter() || position.x >= marker_hit_width() || position.y < 0.0 {
            return None;
        }
        let term = self.lock_term();
        let row = (position.y / self.metrics.height).floor() as usize;
        if row >= term.screen_lines() {
            return None;
        }
        blocks::lock(self.blocks).marker_at(&term, row)
    }

    /// The command block (running or finished) whose lines contain a position in the canvas.
    /// None while a program owns the mouse (`shift`: Shift is held): its header would cover
    /// what the program drew and take its clicks.
    fn block_at_position(
        &self,
        term: &Term<Listener>,
        position: Point,
        shift: bool,
    ) -> Option<BlockId> {
        let owned = mouse_report::program_owns_mouse(
            *term.mode(),
            shift,
            term.grid().display_offset(),
            self.running,
        );
        if position.y < 0.0 || owned || term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let row = (position.y / self.metrics.height).floor() as usize;
        if row >= term.screen_lines() {
            return None;
        }
        let mut blocks = blocks::lock(self.blocks);
        blocks.sync(term);
        let line = blocks.viewport_top(term) + row as i64;
        blocks.block_at(line).map(|block| block.id)
    }

    /// The finished command block that contains a position in the canvas.
    fn block_under(&self, position: Point) -> Option<BlockId> {
        if position.x < 0.0 || position.y < 0.0 {
            return None;
        }
        let term = self.lock_term();
        let row = (position.y / self.metrics.height).floor() as usize;
        if row >= term.screen_lines() || term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let mut blocks = blocks::lock(self.blocks);
        blocks.sync(&term);
        let line = blocks.viewport_top(&term) + row as i64;
        blocks.finished_block_at(line).map(|block| block.id)
    }

    /// Screen cell (row, column) at a position in the canvas, if it is on the grid.
    fn screen_cell(&self, term: &Term<Listener>, position: Point) -> Option<(usize, usize)> {
        let column = (position.x / self.metrics.width).floor();
        let row = (position.y / self.metrics.height).floor();
        if column < 0.0
            || row < 0.0
            || column as usize >= term.columns()
            || row as usize >= term.screen_lines()
        {
            return None;
        }
        Some((row as usize, column as usize))
    }

    /// The timestamp under a position in the canvas (only with "terminal.time_hover"): its
    /// screen row, its columns and the moment. Looks at that one row only.
    fn stamp_under_in(
        &self,
        term: &Term<Listener>,
        position: Point,
    ) -> Option<(usize, std::ops::Range<usize>, timestamp::Stamp)> {
        if !self.time_hover {
            return None;
        }
        let (row, column) = self.screen_cell(term, position)?;
        let line = row as i32 - term.grid().display_offset() as i32;
        let chars = crate::loghl::row_chars(term.grid(), line);
        let (range, stamp) = timestamp::at(
            &chars,
            column,
            crate::clock::now_secs(),
            &crate::clock::local_offset,
        )?;
        Some((row, range, stamp))
    }

    /// [`Self::stamp_under_in`], except in presentation mode a timestamp whose text is masked
    /// (its moment would give away the hidden digits).
    fn stamp_shown_in(
        &self,
        term: &Term<Listener>,
        position: Point,
    ) -> Option<(usize, std::ops::Range<usize>, timestamp::Stamp)> {
        self.stamp_under_in(term, position)
            .filter(|(row, range, _)| {
                self.present.is_none_or(|masker| {
                    masker.rows(term).get(*row).is_none_or(|masked| {
                        !masked
                            .iter()
                            .any(|cells| cells.start < range.end && range.start < cells.end)
                    })
                })
            })
    }

    /// Screen cell (row, column) under a position in the canvas if a program's link is on it.
    fn hyperlink_cell_in(&self, term: &Term<Listener>, position: Point) -> Option<(usize, usize)> {
        let offset = term.grid().display_offset() as i32;
        self.screen_cell(term, position)
            .filter(|&(row, column)| hyperlinks::has_link(term, row as i32 - offset, column))
    }

    /// Are the keys held that make links clickable ("terminal.link_modifier")?
    fn link_keys(&self, state: &ViewState) -> bool {
        self.link_modifier.held(state.ctrl, state.shift)
    }

    /// The program's link (OSC 8) under a position in the canvas.
    fn hyperlink_under_in(
        &self,
        term: &Term<Listener>,
        position: Point,
    ) -> Option<hyperlinks::Span> {
        let (row, column) = self.hyperlink_cell_in(term, position)?;
        hyperlinks::span_at(
            term,
            row as i32 - term.grid().display_offset() as i32,
            column,
        )
    }

    /// The hover of a program's link: its whole span underlined solid and, at the bottom
    /// edge of the pane, a pill with the real target. The pill is drawn by Patina in a fixed
    /// style and place; what the program sent is only ever its (shortened, escaped) text.
    fn paint_hover(
        &self,
        frame: &mut Frame,
        span: &hyperlinks::Span,
        modes: Modes,
        pointer: Option<Point>,
        ctrl: bool,
    ) {
        let thickness = theme::dim::border_width().max(1.5);
        let rows = span.link.rows(modes.columns);
        self.underline(frame, rows, modes, thickness, theme::tokens().link_hover);
        self.paint_pill(frame, span, pointer, ctrl);
    }

    /// Underlines the parts of a link's `rows` (see `links::Link::rows`) that are in view.
    fn underline(
        &self,
        frame: &mut Frame,
        rows: impl Iterator<Item = (i32, usize, usize)>,
        modes: Modes,
        thickness: f32,
        color: iced::Color,
    ) {
        let (offset, lines) = (modes.offset as i32, modes.lines as i32);
        for (line, first, last) in rows {
            let row = line + offset;
            if !(0..lines).contains(&row) {
                continue;
            }
            let x = first as f32 * self.metrics.width;
            let width = (last - first + 1) as f32 * self.metrics.width;
            let y = (row as f32 + 1.0) * self.metrics.height - thickness - 1.0;
            frame.fill_rectangle(Point::new(x, y), Size::new(width, thickness), color);
        }
    }

    /// The pill at the bottom edge of the pane: arrow, real target, and what to do or what
    /// looks wrong. Drawn for program links and for plain URLs under Ctrl.
    fn paint_pill(
        &self,
        frame: &mut Frame,
        span: &hyperlinks::Span,
        pointer: Option<Point>,
        ctrl: bool,
    ) {
        let t = theme::tokens();
        let size = theme::dim::font_small();
        let (hint, tone) = match span.verdict() {
            hyperlinks::Verdict::Ask(why) => {
                let hint = match why {
                    hyperlinks::Why::TextDiffers => tr("Link text differs"),
                    hyperlinks::Why::IdnHost => tr("Non-ASCII host"),
                    hyperlinks::Why::UserInfo => tr("Has a user name"),
                    hyperlinks::Why::LongText => tr("Link text too long"),
                    hyperlinks::Why::File => tr("Local file, asks first"),
                    hyperlinks::Why::Scheme => tr("Other program, asks first"),
                };
                (Some(hint), t.live_text)
            }
            _ => {
                let hint = match self.link_modifier {
                    crate::config::LinkModifier::Ctrl => Some(tr("Ctrl+click to open")),
                    crate::config::LinkModifier::CtrlShift => Some(tr("Ctrl+Shift+click to open")),
                    crate::config::LinkModifier::Off => None,
                };
                (hint.filter(|_| !ctrl), t.text_secondary)
            }
        };
        let hint_width = pill_hint_width(hint);
        let available = pill_room(frame, hint_width);
        if available < size * 4.0 {
            return;
        }
        let mut chars = (available / (size * 0.55)) as usize;
        let mut target = String::new();
        // Presentation mode: the whole target is masked before it is cut (a cut find would
        // no longer be found).
        let url = match self.present {
            Some(masker) => masker.text(&span.link.url),
            None => span.link.url.clone(),
        };
        for _ in 0..8 {
            target = format!("\u{2197} {}", hyperlinks::pill_text(&url, chars.max(8)));
            if ui_text_width(&target, size) <= available || chars <= 8 {
                break;
            }
            chars = chars * 4 / 5;
        }
        let target_width = ui_text_width(&target, size).min(available);
        let hint = hint.map(|hint| (hint, tone));
        draw_pill(frame, target, target_width, hint, hint_width, pointer);
    }

    /// URL under a position in the canvas (`None` beside it), else a host name or address with
    /// its quick connect target (only with the extra on).
    fn link_or_host_under_in(
        &self,
        term: &Term<Listener>,
        position: Point,
    ) -> Option<(links::Link, Option<String>)> {
        let offset = term.grid().display_offset() as i32;
        let (row, column) = self.screen_cell(term, position)?;
        // A found address whose target never opens (a `file://` of another host, a `mailto:`
        // with headers) is plain text: not underlined, not clickable.
        hostlinks::link_or_host_at(term, row as i32 - offset, column, self.host_links)
            .filter(|(link, host)| host.is_some() || hyperlinks::accept(&link.url))
    }

    /// The host name under a position in the canvas, without the user, while plugins watch
    /// for it (`host_watch`; URLs win as for Ctrl+click), with the box around its cells in the
    /// canvas (the whole width of its rows when it is wrapped).
    fn watched_host_in(
        &self,
        term: &Term<Listener>,
        position: Point,
    ) -> Option<(String, Rectangle)> {
        if !self.host_watch {
            return None;
        }
        let offset = term.grid().display_offset() as i32;
        let (row, column) = self.screen_cell(term, position)?;
        let (link, target) = hostlinks::link_or_host_at(term, row as i32 - offset, column, true)?;
        let target = target?;
        let host = match target.rsplit_once('@') {
            Some((_, host)) => host.to_owned(),
            None => target,
        };
        let (width, height) = (self.metrics.width, self.metrics.height);
        let (first, last) = (link.start.line + offset, link.end.line + offset);
        let (left, right) = if first == last {
            (link.start.col, link.end.col + 1)
        } else {
            (0, term.columns())
        };
        let cells = Rectangle::new(
            Point::new(left as f32 * width, first as f32 * height),
            Size::new(
                (right - left) as f32 * width,
                (last - first + 1) as f32 * height,
            ),
        );
        Some((host, cells))
    }

    /// The cards of plugins for the host name the pointer rests on (or rested on, while it is on
    /// the cards or on its way there), right below or above the name's cells, never over them,
    /// so that the pointer can reach their buttons (API 5) and a click on the name stays the
    /// terminal's.
    fn card_layout(&self, state: &ViewState, size: Size) -> Option<crate::plugin_card::Layout> {
        let (host, cards) = self.host_cards.as_ref()?;
        if state.hover_host.as_ref() != Some(host) {
            return None;
        }
        let anchor = state.card_anchor?;
        crate::plugin_card::layout(
            crate::plugin_card::rows(cards, self.present),
            size,
            anchor,
            ui_text_width,
        )
    }

    /// The pointer is on the cards: what lies below them is not looked at.
    fn on_cards(&self, state: &ViewState, size: Size, position: Point) -> bool {
        self.card_layout(state, size)
            .is_some_and(|layout| layout.contains(position))
    }

    /// The pointer is on the cards or on its way to them from their host name.
    fn keeps_cards(&self, state: &ViewState, size: Size, position: Point) -> bool {
        self.card_layout(state, size)
            .is_some_and(|layout| layout.keeps(position))
    }

    /// Follows the cards under a moving pointer: they are armed (their buttons take a press)
    /// once the pointer moves on them while they are already where they were at the move
    /// before, i.e. drawn there before the pointer came. Cards that appear, move or change
    /// are not armed until the pointer moves on them again.
    fn track_cards(&self, state: &mut ViewState, bounds: Rectangle, cursor: mouse::Cursor) {
        let layout = self.card_layout(state, bounds.size());
        state.card_armed = match (&layout, cursor.position_in(bounds)) {
            (Some(layout), Some(position)) => {
                layout.contains(position) && state.card_seen.as_ref() == Some(layout)
            }
            _ => false,
        };
        state.card_seen = layout;
    }

    /// The pill for a host under Ctrl: where the quick connect will be prefilled to.
    fn paint_host_pill(&self, frame: &mut Frame, target: &str, pointer: Option<Point>) {
        let size = theme::dim::font_small();
        let hint = tr("Ctrl+click: quick connect");
        let hint_width = pill_hint_width(Some(hint));
        let available = pill_room(frame, hint_width);
        if available < size * 4.0 {
            return;
        }
        let chars = ((available / (size * 0.55)) as usize).max(8);
        // Presentation mode: masked before it is cut (a cut find would no longer be found).
        let target = match self.present {
            Some(masker) => masker.text(target),
            None => target.to_owned(),
        };
        let shown = format!(
            "\u{2192} {}",
            crate::urlhost::truncate_middle(&crate::cleantext::one_line(&target), chars)
        );
        let shown_width = ui_text_width(&shown, size).min(available);
        let hint = Some((hint, theme::tokens().text_secondary));
        draw_pill(frame, shown, shown_width, hint, hint_width, pointer);
    }

    /// Grid cell and cell half for a position in the canvas.
    /// Positions outside are clamped to the edge.
    fn grid_position(&self, position: Point) -> (GridPoint, Side) {
        let term = self.lock_term();
        let columns = term.columns();
        let lines = term.screen_lines();
        let offset = term.grid().display_offset() as i32;
        let (width, height) = (self.metrics.width, self.metrics.height);

        let column = ((position.x / width).floor().max(0.0) as usize).min(columns - 1);
        let row = ((position.y / height).floor().max(0.0) as usize).min(lines - 1);
        let side = if position.x >= columns as f32 * width {
            Side::Right
        } else if position.x < 0.0 || position.x.rem_euclid(width) < width / 2.0 {
            Side::Left
        } else {
            Side::Right
        };
        (
            GridPoint::new(Line(row as i32 - offset), Column(column)),
            side,
        )
    }
}

/// Cell for a mouse report (column and row start at 1). The canvas can be up to
/// a cell larger than the grid, so the position is clamped to the grid.
fn report_cell(
    position: Point,
    metrics: CellMetrics,
    columns: usize,
    lines: usize,
) -> (usize, usize) {
    let cell = |at: f32, size: f32, count: usize| {
        ((at / size).floor().max(0.0) as usize).min(count.max(1) - 1) + 1
    };
    (
        cell(position.x, metrics.width, columns),
        cell(position.y, metrics.height, lines),
    )
}

/// Whether the cursor at this screen row and column lies inside the grid.
fn cursor_on_screen(row: i32, col: usize, lines: usize, columns: usize) -> bool {
    (0..lines as i32).contains(&row) && col < columns
}

/// Whether the cursor (on a wide character: two cells) covers this cell.
fn cursor_covers(cursor: (i32, usize), wide: bool, row: i32, col: usize) -> bool {
    row == cursor.0 && (col == cursor.1 || (wide && col == cursor.1 + 1))
}

/// Cell (from 1) under a position in the canvas, `None` outside the grid (the
/// canvas can be up to a cell larger than the grid).
fn grid_cell(
    position: Point,
    metrics: CellMetrics,
    columns: usize,
    lines: usize,
) -> Option<(usize, usize)> {
    if position.x < 0.0 || position.y < 0.0 {
        return None;
    }
    let column = (position.x / metrics.width).floor() as usize;
    let row = (position.y / metrics.height).floor() as usize;
    (column < columns && row < lines).then_some((column + 1, row + 1))
}

/// The button of the protocol and its index in `ViewState::held`.
fn report_button(button: mouse::Button) -> Option<(Button, usize)> {
    match button {
        mouse::Button::Left => Some((Button::Left, 0)),
        mouse::Button::Middle => Some((Button::Middle, 1)),
        mouse::Button::Right => Some((Button::Right, 2)),
        _ => None,
    }
}

/// Width of the strip at the left edge in which a click hits a block's exit marker.
fn marker_hit_width() -> f32 {
    theme::dim::scaled(8.0)
}

/// Width of the exit marker.
fn marker_width() -> f32 {
    theme::dim::scaled(2.0)
}

/// Room left and right of the grid, inside the pane's padding, in which the canvas draws:
/// the exit markers left of the first column and the bookmarks right of the last, so they
/// never cover text.
pub(crate) fn marker_gutter() -> f32 {
    theme::dim::scaled(8.0)
}

/// Left edge of the exit marker: in the gutter, a small gap before the first column.
fn marker_x() -> f32 {
    -(theme::dim::scaled(3.0) + marker_width())
}

/// The link pills' text size, margin to the pane's edges, inner padding and gap before the hint.
fn pill_metrics() -> (f32, f32, Size, f32) {
    (
        theme::dim::font_small(),
        theme::dim::scaled(6.0),
        Size::new(theme::dim::scaled(8.0), theme::dim::scaled(4.0)),
        theme::dim::scaled(10.0),
    )
}

/// The texts of a timestamp's pill: the moment in UTC and in local time, and a hint when the
/// text gave no zone or was a Unix time.
fn stamp_texts(stamp: &timestamp::Stamp, local: i32) -> (String, Option<&'static str>) {
    let utc = crate::clock::fmt_date_time(stamp.unix, stamp.millis, 0);
    let here = fill(
        tr("{time} local ({offset})"),
        &[
            (
                "time",
                &crate::clock::fmt_date_time(stamp.unix, stamp.millis, local),
            ),
            ("offset", &crate::clock::offset_caption(local)),
        ],
    );
    let hint = match stamp.zone {
        timestamp::Zone::Given => None,
        timestamp::Zone::Assumed => Some(tr("No zone given: local time assumed")),
        timestamp::Zone::Epoch => Some(tr("Unix time")),
    };
    (format!("{utc} UTC  \u{b7}  {here}"), hint)
}

/// The pill of a timestamp under the pointer, drawn like a link's (left out when the pane is
/// too narrow for it; the hint goes first).
fn paint_stamp_pill(frame: &mut Frame, stamp: &timestamp::Stamp, pointer: Option<Point>) {
    let local = crate::clock::local_offset(stamp.unix);
    let (shown, hint) = stamp_texts(stamp, local);
    let size = theme::dim::font_small();
    let shown_width = ui_text_width(&shown, size);
    for hint in [hint, None] {
        let hint_width = pill_hint_width(hint);
        if shown_width <= pill_room(frame, hint_width) {
            let hint = hint.map(|hint| (hint, theme::tokens().text_secondary));
            draw_pill(frame, shown, shown_width, hint, hint_width, pointer);
            return;
        }
    }
}

/// The width a link pill's hint takes, with the gap before it (none without a hint).
fn pill_hint_width(hint: Option<&str>) -> f32 {
    let (size, _, _, gap) = pill_metrics();
    hint.map_or(0.0, |hint| gap + ui_text_width(hint, size))
}

/// The room for the shown text in a link pill whose hint takes `hint_width`.
fn pill_room(frame: &Frame, hint_width: f32) -> f32 {
    let (_, margin, pad, _) = pill_metrics();
    frame.width() - 2.0 * (margin + pad.width) - hint_width
}

/// A link pill at the bottom edge of the pane (at the left unless the pointer is there):
/// `shown`, `shown_width` wide, then the hint in its tone (`hint_width` with its gap).
fn draw_pill(
    frame: &mut Frame,
    shown: String,
    shown_width: f32,
    hint: Option<(&str, iced::Color)>,
    hint_width: f32,
    pointer: Option<Point>,
) {
    let t = theme::tokens();
    let (size, margin, pad, gap) = pill_metrics();
    let width = shown_width + hint_width + 2.0 * pad.width;
    let height = size * 1.3 + 2.0 * pad.height;
    let on_left = pointer.is_none_or(|p| {
        hyperlinks::pill_on_left(p.x, p.y, frame.width(), frame.height(), width, height)
    });
    let origin = Point::new(
        if on_left {
            margin
        } else {
            frame.width() - margin - width
        },
        frame.height() - margin - height,
    );
    let path = canvas::Path::rounded_rectangle(
        origin,
        Size::new(width, height),
        theme::dim::radius_button().into(),
    );
    frame.fill(&path, t.card);
    frame.stroke(
        &path,
        canvas::Stroke::default()
            .with_color(t.line)
            .with_width(theme::dim::border_width()),
    );
    let mut text = |content: String, x: f32, color: iced::Color| {
        frame.fill_text(Text {
            content,
            position: Point::new(x, origin.y + height / 2.0),
            max_width: TEXT_MAX_WIDTH,
            color,
            size: Pixels(size),
            line_height: LineHeight::default(),
            font: crate::fonts::UI_FONT,
            align_x: Alignment::Left,
            align_y: Vertical::Center,
            shaping: Shaping::Advanced,
        });
    };
    let text_x = origin.x + pad.width;
    text(shown, text_x, t.text);
    if let Some((hint, tone)) = hint {
        text(hint.to_string(), text_x + shown_width + gap, tone);
    }
}

/// The pointer's position relative to the canvas when it is over the strip in which a click
/// hits an exit marker: the gutter left of the grid and the first pixels of the grid.
fn marker_position(bounds: Rectangle, cursor: mouse::Cursor) -> Option<Point> {
    let gutter = marker_gutter();
    let strip = Rectangle {
        x: bounds.x - gutter,
        width: gutter + marker_hit_width(),
        ..bounds
    };
    cursor
        .position_in(strip)
        .map(|p| Point::new(p.x - gutter, p.y))
}

/// Separators and bars of the command blocks: a hairline above each prompt (dashed and
/// lighter for a guessed block, verdigris for the selected one), a fine red bar along a
/// failed block and a verdigris bar along the selected one; successful blocks get no bar.
/// They are drawn before the cells, so text and cell backgrounds always lie above them.
fn paint_block_lines(frame: &mut Frame, plan: &blocks::Plan, metrics: CellMetrics, columns: usize) {
    let t = theme::tokens();
    let width = columns as f32 * metrics.width;
    let hairline = theme::dim::border_width();
    let dash = theme::dim::scaled(3.0);
    for separator in &plan.separators {
        let y = separator.row as f32 * metrics.height;
        let color = if separator.selected {
            iced::Color {
                a: 0.7,
                ..t.verdigris
            }
        } else {
            t.line
        };
        if separator.estimated {
            let color = iced::Color {
                a: color.a * 0.5,
                ..color
            };
            let mut x = 0.0;
            while x < width {
                frame.fill_rectangle(
                    Point::new(x, y),
                    Size::new(dash.min(width - x), hairline),
                    color,
                );
                x += dash * 2.0;
            }
        } else {
            frame.fill_rectangle(Point::new(0.0, y), Size::new(width, hairline), color);
        }
    }
    let inset = theme::dim::scaled(2.0);
    for marker in &plan.markers {
        let color = if marker.failed {
            iced::Color {
                a: 0.85,
                ..t.live_text
            }
        } else if marker.selected {
            iced::Color {
                a: 0.7,
                ..t.verdigris
            }
        } else {
            continue;
        };
        let top = marker.first_row as f32 * metrics.height + inset;
        let bottom = (marker.last_row + 1) as f32 * metrics.height - inset;
        frame.fill_rectangle(
            Point::new(marker_x(), top),
            Size::new(marker_width(), (bottom - top).max(1.0)),
            color,
        );
    }
}

/// The colour of each viewport row's `user@host` (see `userhost.rs`): first column, column
/// after the last, and the text colour, readable on the `background` the text is drawn on
/// (grey for the label's prompt while its command runs; `scheme_background` as for
/// `userhost::text_color`).
fn tint_rows(
    tints: &[userhost::Tint],
    lines: usize,
    background: Rgb,
    scheme_background: Rgb,
) -> Vec<Option<(usize, usize, Rgb)>> {
    let mut rows = vec![None; lines];
    if tints.is_empty() {
        return rows;
    }
    let t = theme::tokens();
    for tint in tints {
        if let Some(row) = rows.get_mut(tint.row) {
            let color =
                userhost::text_color(tint.tone, tint.muted, t, background, scheme_background);
            *row = Some((tint.first, tint.last, color));
        }
    }
    rows
}

/// Width of a text in the interface font.
pub(crate) fn ui_text_width(text: &str, size: f32) -> f32 {
    let paragraph = Paragraph::with_text(CoreText {
        content: text,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: LineHeight::default(),
        font: crate::fonts::UI_FONT,
        align_x: Alignment::Left,
        align_y: Vertical::Top,
        shaping: Shaping::Basic,
        wrapping: Wrapping::None,
    });
    paragraph.min_bounds().width
}

/// Whether a cell shows nothing (no character, default background).
fn cell_is_empty(cell: &alacritty_terminal::term::cell::Cell) -> bool {
    matches!(cell.c, ' ' | '\0')
        && matches!(cell.bg, Color::Named(NamedColor::Background))
        && !cell
            .flags
            .intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
}

/// The duration of long commands at the right end of their prompt row, in the weak text
/// colour, but only where the row is empty (it never covers text).
fn paint_durations(
    frame: &mut Frame,
    term: &Term<Listener>,
    plan: &blocks::Plan,
    metrics: CellMetrics,
    offset: i32,
) {
    let size = theme::dim::font_caption();
    let right = term.columns() as f32 * metrics.width;
    for (row, text) in &plan.labels {
        let width = ui_text_width(text, size);
        let x = right - width - theme::dim::scaled(6.0);
        let first_col = (x / metrics.width).floor().max(0.0) as usize;
        let row_cells = &term.grid()[Line(*row as i32 - offset)];
        if !(first_col..term.columns()).all(|col| cell_is_empty(&row_cells[Column(col)])) {
            continue;
        }
        frame.fill_text(Text {
            content: text.clone(),
            position: Point::new(x, *row as f32 * metrics.height + metrics.height / 2.0),
            max_width: TEXT_MAX_WIDTH,
            color: theme::tokens().text_weak,
            size: Pixels(size),
            line_height: LineHeight::default(),
            font: crate::fonts::UI_FONT,
            align_x: Alignment::Left,
            align_y: Vertical::Center,
            shaping: Shaping::Basic,
        });
    }
}

/// Draws the visible terminal content.
#[allow(
    clippy::too_many_arguments,
    reason = "the drawing inputs of one frame; called from a single place"
)]
fn paint(
    frame: &mut Frame,
    size: Size,
    term: &Term<Listener>,
    metrics: CellMetrics,
    focused: bool,
    cursor_visible: bool,
    highlight: Highlight<'_>,
    excluded: bool,
    plan: &blocks::Plan,
    tints: &[userhost::Tint],
    lit: &[Vec<crate::loghl::Span>],
    ioc_marks: &[Vec<crate::modules::soc::ioc_marks::Mark>],
    palette: &colors::Palette,
    images: &graphics::Shared,
    dim: f32,
    ligatures: bool,
    masked: &[Vec<std::ops::Range<usize>>],
    images_hidden: bool,
) {
    let content = term.renderable_content();
    let overrides = content.colors;
    let rgb_for_index = |index: usize, overrides: &alacritty_terminal::term::color::Colors| {
        rgb_for_index_in(palette, index, overrides)
    };
    let default_bg = rgb_for_index(257, overrides);
    let offset = content.display_offset as i32;
    let cursor = content.cursor;
    let cursor_row = cursor.point.line.0 + offset;
    let cursor_col = cursor.point.column.0;
    // A wide character (CJK, emoji) takes two cells; the cursor covers both.
    let cursor_wide = term.grid()[cursor.point].flags.contains(Flags::WIDE_CHAR);
    // In the "off" phase of blinking the focused pane shows no cursor at all.
    let blink_hidden = focused && !cursor_visible;
    let block_cursor = focused && !blink_hidden && cursor.shape == CursorShape::Block;
    // With ligatures, the cursor's cell is always drawn on its own: a pair it stands on is two
    // characters whatever the cursor's shape, focus or blink phase (it does not flip).
    let split_at_cursor =
        ligatures && cursor_on_screen(cursor_row, cursor_col, term.screen_lines(), term.columns());
    fitted_frame_start();

    let base = if excluded {
        theme::tokens().pane_excluded
    } else {
        to_iced(default_bg)
    };
    // See-through: the pane body below already has the pane colour with its alpha, so the
    // canvas only paints a background a program set (OSC 11), with the same alpha.
    let alpha = theme::surface::alpha();
    if alpha >= 1.0 {
        frame.fill_rectangle(Point::ORIGIN, size, base);
    } else if !excluded && default_bg != palette.background {
        frame.fill_rectangle(Point::ORIGIN, size, theme::with_alpha(base, alpha));
    }
    if !plan.is_empty() {
        paint_block_lines(frame, plan, metrics, term.columns());
    }
    let tinted = tint_rows(
        tints,
        term.screen_lines(),
        colors::from_iced(base),
        palette.background,
    );
    let lit_colors = (!lit.is_empty()).then(|| crate::loghl::Colors::new(palette, default_bg));
    // IOC marks: a dotted line in the scheme's yellow, readable on the background; they never
    // change the text's colours (see `ioc_marks.rs`).
    let mark_color = (!ioc_marks.is_empty())
        .then(|| colors::readable_on(to_iced(palette.ansi[3]), default_bg, 3.0));

    let mut marks = highlight.visible(-offset, term.screen_lines() as i32 - 1 - offset);
    let mut painter = RowPainter::new(metrics, default_bg, ligatures);
    let mut link_runs = LinkRuns::default();
    let mut image_runs = graphics::paint::Runs::default();
    for indexed in content.display_iter {
        let row = indexed.point.line.0 + offset;
        if row < 0 {
            continue;
        }
        if painter.row != row {
            painter.finish_row(frame);
            painter.row = row;
        }
        let cell = &indexed.cell;
        let col = indexed.point.column.0;
        let flags = cell.flags;
        image_runs.cell(row, col, cell);

        let mut fg = colors::resolve_in(palette, cell.fg, overrides);
        let mut bg = colors::resolve_in(palette, cell.bg, overrides);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        let selected = content.selection.is_some_and(|s| s.contains(indexed.point));
        let mark = marks.kind_at(indexed.point.line.0, col);
        // A prompt's `user@host`: bold in its colour, where it stands on the pane's own
        // background (its colour only holds its contrast there, so it is not dimmed either).
        // A selection and a search match keep their own colours.
        let tint = tinted
            .get(row as usize)
            .copied()
            .flatten()
            .filter(|(first, last, _)| (*first..*last).contains(&col))
            .filter(|_| bg == default_bg && !selected && mark.is_none());
        // Log highlighting comes after these (see `loghl/mod.rs`): an IOC entry everywhere,
        // the detectors only on text the program left in its default colours.
        let look = lit_colors
            .as_ref()
            .filter(|_| tint.is_none() && !selected && mark.is_none())
            .and_then(|colors| {
                let look = crate::loghl::look_at(lit.get(row as usize)?, col)?;
                let plain = !flags.contains(Flags::INVERSE)
                    && cell.fg == Color::Named(NamedColor::Foreground)
                    && cell.bg == Color::Named(NamedColor::Background);
                (plain || look == crate::loghl::Look::Ioc).then(|| (look, colors.of(look)))
            });
        if let Some((_, _, color)) = tint {
            fg = color;
        } else if let Some((_, (color, background))) = look {
            fg = color;
            bg = background.unwrap_or(bg);
        } else if flags.contains(Flags::DIM) || excluded {
            fg = dimmed(fg);
        }
        if selected {
            bg = palette.selection;
        }
        if let Some(kind) = mark {
            (fg, bg) = search::match_colors(palette, kind, fg);
        }
        if block_cursor && cursor_covers((cursor_row, cursor_col), cursor_wide, row, col) {
            fg = default_bg;
            bg = rgb_for_index(258, overrides);
        } else if dim > 0.0 && !excluded {
            // An inactive pane: the text fades toward the background (a pane left out of a
            // broadcast is dimmed already).
            fg = colors::mix(fg, default_bg, dim);
        }
        if flags.contains(Flags::HIDDEN) {
            fg = bg;
        }

        painter.push_background(frame, col, bg);

        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let style = TextStyle {
            fg,
            bold: flags.intersects(Flags::BOLD)
                || tint.is_some()
                || look.is_some_and(|(look, _)| crate::loghl::bold(look)),
            italic: flags.contains(Flags::ITALIC),
        };
        // Presentation mode: a masked cell shows the mask in its own place.
        let hidden = masked
            .get(row as usize)
            .is_some_and(|ranges| ranges.iter().any(|range| range.contains(&col)));
        let extra = if hidden { None } else { cell.zerowidth() };
        let shown = if hidden { crate::present::MASK } else { cell.c };
        let at_cursor =
            split_at_cursor && cursor_covers((cursor_row, cursor_col), cursor_wide, row, col);
        if at_cursor {
            painter.flush_run(frame);
        }
        match shown {
            ' ' | '\0' => painter.push_space(),
            c if c.is_ascii_graphic() && extra.is_none() => painter.push_char(frame, col, c, style),
            c if painter.draw_box(frame, col, c, fg) => {}
            c => {
                let mut text = String::from(c);
                text.extend(extra.into_iter().flatten());
                let cells = if flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                painter.draw_cell_text(frame, col, text, style, cells);
            }
        }
        if at_cursor {
            painter.flush_run(frame);
        }
        let ioc = look.is_some_and(|(look, _)| look == crate::loghl::Look::Ioc);
        if flags.intersects(Flags::ALL_UNDERLINES) || ioc {
            painter.line(frame, col, metrics.height - LINE_THICKNESS - 1.0, fg);
        } else {
            let marked = !flags.contains(Flags::HIDDEN)
                && ioc_marks
                    .get(row as usize)
                    .is_some_and(|marks| crate::modules::soc::ioc_marks::marked(marks, col));
            if let Some(color) = mark_color.filter(|_| marked) {
                painter.dotted(frame, col, metrics.height - LINE_THICKNESS - 1.0, color);
            }
            link_runs.cell(row, col, cell);
        }
        if flags.contains(Flags::STRIKEOUT) {
            painter.line(frame, col, metrics.height / 2.0, fg);
        }
    }
    painter.finish_row(frame);
    // Images over their cells (lock order: the terminal is held, then the images).
    if !image_runs.is_empty() {
        let cell = Size::new(metrics.width, metrics.height);
        graphics::paint::draw(
            frame,
            &image_runs,
            &mut images.store(),
            cell,
            excluded,
            images_hidden,
        );
    }
    if !link_runs.runs.is_empty() {
        let t = theme::tokens();
        let color = iced::Color { a: 0.7, ..t.link };
        let thickness = theme::dim::border_width();
        for run in &link_runs.runs {
            let at = Point::new(
                run.col as f32 * metrics.width,
                (run.row + 1) as f32 * metrics.height - thickness - 1.0,
            );
            frame.fill_rectangle(
                at,
                Size::new(run.cells as f32 * metrics.width, thickness),
                color,
            );
        }
    }
    if !plan.labels.is_empty() {
        paint_durations(frame, term, plan, metrics, offset);
    }

    // Cursor shapes that do not color the cell (the focused block is handled above).
    // The canvas can be up to a cell larger than the grid: no cursor in that strip
    // when the cursor row is scrolled out of view.
    let on_screen = cursor_on_screen(cursor_row, cursor_col, term.screen_lines(), term.columns());
    if on_screen && !blink_hidden && cursor.shape != CursorShape::Hidden {
        let color = to_iced(rgb_for_index(258, overrides));
        let origin = Point::new(
            cursor_col as f32 * metrics.width,
            cursor_row as f32 * metrics.height,
        );
        let cells = if cursor_wide { 2.0 } else { 1.0 };
        let cell = Size::new(cells * metrics.width, metrics.height);
        match cursor.shape {
            CursorShape::Block if focused => {}
            CursorShape::Block | CursorShape::HollowBlock => {
                let path = canvas::Path::rectangle(origin, cell);
                frame.stroke(
                    &path,
                    canvas::Stroke::default().with_color(color).with_width(1.0),
                );
            }
            CursorShape::Underline => {
                let at = Point::new(origin.x, origin.y + metrics.height - LINE_THICKNESS);
                frame.fill_rectangle(at, Size::new(cell.width, LINE_THICKNESS), color);
            }
            CursorShape::Beam => {
                frame.fill_rectangle(origin, Size::new(LINE_THICKNESS, metrics.height), color);
            }
            CursorShape::Hidden => {}
        }
    }
}

/// A stretch of cells in one row that carry the same usable program link (OSC 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LinkRun {
    row: i32,
    col: usize,
    cells: usize,
}

/// Collects the stretches to underline while the cells are painted (nothing is
/// allocated for a screen without links; the check of a link is remembered for the next cell).
#[derive(Default)]
struct LinkRuns {
    runs: Vec<LinkRun>,
    /// The last link looked at and whether its target is usable.
    last: Option<(alacritty_terminal::term::cell::Hyperlink, bool)>,
}

impl LinkRuns {
    /// Looks at the lead cell of a character at (`row`, `col`).
    fn cell(&mut self, row: i32, col: usize, cell: &alacritty_terminal::term::cell::Cell) {
        let Some(link) = cell.hyperlink() else {
            return;
        };
        let usable = match &self.last {
            Some((last, usable)) if *last == link => *usable,
            _ => {
                let usable = hyperlinks::accept(link.uri());
                self.last = Some((link, usable));
                usable
            }
        };
        if !usable {
            return;
        }
        let cells = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        match self.runs.last_mut() {
            Some(run) if run.row == row && run.col + run.cells == col => run.cells += cells,
            _ => self.runs.push(LinkRun { row, col, cells }),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TextStyle {
    fg: Rgb,
    bold: bool,
    italic: bool,
}

struct TextRun {
    start_col: usize,
    text: String,
    style: TextStyle,
}

/// Collects the cells of a row into background and text runs, so only a few
/// draw commands are needed.
struct RowPainter {
    metrics: CellMetrics,
    default_bg: Rgb,
    row: i32,
    /// (first column, count, color) of the open background run.
    background: Option<(usize, usize, Rgb)>,
    run: Option<TextRun>,
    /// Text runs are shaped with the font's ligatures (see `flush_run`).
    ligatures: bool,
}

impl RowPainter {
    fn new(metrics: CellMetrics, default_bg: Rgb, ligatures: bool) -> Self {
        Self {
            metrics,
            default_bg,
            row: -1,
            background: None,
            run: None,
            ligatures,
        }
    }

    fn y(&self) -> f32 {
        self.row as f32 * self.metrics.height
    }

    fn push_background(&mut self, frame: &mut Frame, col: usize, bg: Rgb) {
        if let Some((start, len, color)) = &mut self.background {
            if *color == bg && *start + *len == col {
                *len += 1;
                return;
            }
        }
        self.flush_background(frame);
        if bg != self.default_bg {
            self.background = Some((col, 1, bg));
        }
    }

    fn flush_background(&mut self, frame: &mut Frame) {
        if let Some((start, len, color)) = self.background.take() {
            let at = Point::new(start as f32 * self.metrics.width, self.y());
            // Overlap slightly so no hairlines appear between cells.
            let size = Size::new(len as f32 * self.metrics.width + 0.5, self.metrics.height);
            frame.fill_rectangle(at, size, to_iced(color));
        }
    }

    /// Spaces stay in the run so words are not drawn individually.
    fn push_space(&mut self) {
        if let Some(run) = &mut self.run {
            run.text.push(' ');
        }
    }

    fn push_char(&mut self, frame: &mut Frame, col: usize, c: char, style: TextStyle) {
        if self.run.as_ref().is_some_and(|run| run.style != style) {
            self.flush_run(frame);
        }
        self.run
            .get_or_insert_with(|| TextRun {
                start_col: col,
                text: String::new(),
                style,
            })
            .text
            .push(c);
    }

    fn flush_run(&mut self, frame: &mut Frame) {
        if let Some(run) = self.run.take() {
            // Trimmed in place: the run's own string is handed on, not copied.
            let mut text = run.text;
            text.truncate(text.trim_end().len());
            if !text.is_empty() {
                // Advanced shaping applies the font's ligatures (`calt`, `liga`); a run ends
                // at every change of style, and `paint` ends one around the cursor's cell.
                let shaping = if self.ligatures {
                    Shaping::Advanced
                } else {
                    Shaping::Basic
                };
                self.draw_text(frame, run.start_col, text, run.style, shaping);
            }
        }
    }

    /// The terminal font in the weight and style of `style`.
    fn font(&self, style: TextStyle) -> Font {
        Font {
            weight: if style.bold {
                Weight::Bold
            } else {
                Weight::Normal
            },
            style: if style.italic {
                Style::Oblique
            } else {
                Style::Normal
            },
            ..self.metrics.font
        }
    }

    /// Draws one character (with its combining marks) of `cells` cells on its own, with
    /// fallback fonts: smaller if its glyph is wider than its cells (see [`fit_scale`]), and
    /// then vertically centred in the line.
    fn draw_cell_text(
        &mut self,
        frame: &mut Frame,
        col: usize,
        content: String,
        style: TextStyle,
        cells: u8,
    ) {
        let span = f32::from(cells) * self.metrics.width;
        let font = emoji_font(&content, cells).unwrap_or_else(|| self.font(style));
        let scale = fit_scale(&content, font, self.metrics.font_size, span);
        let size = self.metrics.font_size * scale;
        self.draw_sized(frame, col, content, style, Shaping::Advanced, (font, size));
    }

    /// Draws text starting at a column; an open run is flushed first.
    fn draw_text(
        &mut self,
        frame: &mut Frame,
        col: usize,
        content: String,
        style: TextStyle,
        shaping: Shaping,
    ) {
        let face = (self.font(style), self.metrics.font_size);
        self.draw_sized(frame, col, content, style, shaping, face);
    }

    /// [`RowPainter::draw_text`] in the font and font size of `face` (the line keeps its
    /// height, so a smaller glyph stays centred in it).
    fn draw_sized(
        &mut self,
        frame: &mut Frame,
        col: usize,
        content: String,
        style: TextStyle,
        shaping: Shaping,
        (font, size): (Font, f32),
    ) {
        self.flush_run(frame);
        #[cfg(test)]
        tests::note_drawn(self.row, col, &content);
        frame.fill_text(Text {
            content,
            position: Point::new(col as f32 * self.metrics.width, self.y()),
            max_width: TEXT_MAX_WIDTH,
            color: to_iced(style.fg),
            size: Pixels(size),
            line_height: LineHeight::Absolute(Pixels(self.metrics.height)),
            font,
            align_x: Alignment::Left,
            align_y: Vertical::Top,
            shaping,
        });
    }

    /// Draws box-drawing and block characters itself; `false` if `c` is neither.
    fn draw_box(&mut self, frame: &mut Frame, col: usize, c: char, fg: Rgb) -> bool {
        if !('\u{2500}'..='\u{259f}').contains(&c) {
            return false;
        }
        // An open text run must not continue across this character.
        self.flush_run(frame);
        let (x, y) = (col as f32 * self.metrics.width, self.y());
        boxdraw::draw(
            frame,
            c,
            x,
            y,
            self.metrics.width,
            self.metrics.height,
            to_iced(fg),
        )
    }

    /// Horizontal line across a cell (underline, strikethrough).
    fn line(&self, frame: &mut Frame, col: usize, dy: f32, color: Rgb) {
        let at = Point::new(col as f32 * self.metrics.width, self.y() + dy);
        frame.fill_rectangle(
            at,
            Size::new(self.metrics.width, LINE_THICKNESS),
            to_iced(color),
        );
    }

    /// A dotted line under the cell `col` (two dots a cell), `dy` below the row's top.
    fn dotted(&self, frame: &mut Frame, col: usize, dy: f32, color: Rgb) {
        let dot = (self.metrics.width / 4.0).max(1.0);
        for at in [0.125, 0.625] {
            let x = col as f32 * self.metrics.width + at * self.metrics.width;
            frame.fill_rectangle(
                Point::new(x, self.y() + dy),
                Size::new(dot, LINE_THICKNESS),
                to_iced(color),
            );
        }
    }

    fn finish_row(&mut self, frame: &mut Frame) {
        self.flush_background(frame);
        self.flush_run(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// The texts drawn in this thread while a test records them: (row, column, text).
        static DRAWN: std::cell::RefCell<Option<Vec<(i32, usize, String)>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// `RowPainter` drew `text` at `row`, `col` (kept while a test records).
    pub(super) fn note_drawn(row: i32, col: usize, text: &str) {
        DRAWN.with(|drawn| {
            if let Some(drawn) = drawn.borrow_mut().as_mut() {
                drawn.push((row, col, text.to_owned()));
            }
        });
    }

    fn metrics() -> CellMetrics {
        CellMetrics {
            width: 10.0,
            height: 20.0,
            font_size: 14.0,
            font: DEFAULT_FONT,
        }
    }

    #[test]
    fn mouse_reports_stay_inside_the_grid() {
        let m = metrics();
        assert_eq!(report_cell(Point::new(0.0, 0.0), m, 80, 24), (1, 1));
        assert_eq!(report_cell(Point::new(45.0, 61.0), m, 80, 24), (5, 4));
        // The strip right of and below the grid belongs to the last column and row.
        assert_eq!(report_cell(Point::new(805.0, 485.0), m, 80, 24), (80, 24));
        assert_eq!(report_cell(Point::new(5000.0, 5000.0), m, 80, 24), (80, 24));
        assert_eq!(report_cell(Point::new(-3.0, -3.0), m, 80, 24), (1, 1));
    }

    #[test]
    fn motion_is_only_reported_inside_the_grid() {
        let m = metrics();
        assert_eq!(grid_cell(Point::new(0.0, 0.0), m, 80, 24), Some((1, 1)));
        assert_eq!(
            grid_cell(Point::new(799.0, 479.0), m, 80, 24),
            Some((80, 24))
        );
        assert_eq!(
            grid_cell(Point::new(800.0, 10.0), m, 80, 24),
            None,
            "strip right of the grid"
        );
        assert_eq!(
            grid_cell(Point::new(10.0, 480.0), m, 80, 24),
            None,
            "strip below the grid"
        );
        assert_eq!(grid_cell(Point::new(-1.0, 10.0), m, 80, 24), None);
        assert_eq!(grid_cell(Point::new(10.0, -1.0), m, 80, 24), None);
    }

    #[test]
    fn only_three_buttons_are_reported() {
        assert_eq!(report_button(mouse::Button::Left), Some((Button::Left, 0)));
        assert_eq!(
            report_button(mouse::Button::Middle),
            Some((Button::Middle, 1))
        );
        assert_eq!(
            report_button(mouse::Button::Right),
            Some((Button::Right, 2))
        );
        assert_eq!(report_button(mouse::Button::Back), None);
    }

    #[test]
    fn cursor_outside_the_grid_is_not_drawn() {
        assert!(cursor_on_screen(0, 0, 24, 80));
        assert!(cursor_on_screen(23, 79, 24, 80));
        assert!(
            !cursor_on_screen(24, 0, 24, 80),
            "leftover strip below the grid"
        );
        assert!(!cursor_on_screen(-1, 0, 24, 80), "scrolled out at the top");
        assert!(!cursor_on_screen(5, 80, 24, 80));
    }

    #[test]
    fn cursor_on_a_wide_character_covers_both_cells() {
        let term = crate::search::tests::term_with(3, 10, "a\u{4e2d}\x1b[1;2H");
        let point = term.renderable_content().cursor.point;
        assert_eq!(point.column.0, 1);
        assert!(term.grid()[point].flags.contains(Flags::WIDE_CHAR));
        assert!(cursor_covers((0, 1), true, 0, 1));
        assert!(cursor_covers((0, 1), true, 0, 2));
        assert!(!cursor_covers((0, 1), false, 0, 2));
        assert!(!cursor_covers((0, 1), true, 1, 2));
        // Cursor placed on the spacer half: alacritty moves it onto the character.
        let term = crate::search::tests::term_with(3, 10, "a\u{4e2d}\x1b[1;3H");
        assert_eq!(term.renderable_content().cursor.point.column.0, 1);
    }

    #[test]
    fn glyphs_wider_than_their_cells_are_drawn_smaller() {
        let metrics = measure_cell(14.0);
        let font = metrics.font;
        // A character of the terminal font fits its cell as it is.
        assert!(fit_scale("M", font, 14.0, metrics.width) > 0.99);
        assert_eq!(
            fit_scale("M", font, 14.0, 10.0 * metrics.width),
            1.0,
            "never larger"
        );
        // Three of them in one cell: a third of the size.
        let third = fit_scale("MMM", font, 14.0, metrics.width);
        assert!((third - 1.0 / 3.0).abs() < 0.02, "{third}");
        // Remembered: the same answer again.
        assert_eq!(fit_scale("MMM", font, 14.0, metrics.width), third);
        assert_eq!(fit_scale("", font, 14.0, metrics.width), 1.0);
        // A cell text longer than the cap (a character with many combining marks) is drawn
        // as it is.
        let long = format!("e{}", "\u{301}".repeat(20));
        assert!(long.len() > MAX_FITTED_TEXT);
        assert_eq!(fit_scale(&long, font, 14.0, 1.0), 1.0);
    }

    #[test]
    fn a_full_store_of_glyph_widths_starts_again_only_between_frames() {
        let key = (DEFAULT_FONT, 14.0_f32.to_bits());
        let mut fitted = Fitted::default();
        for index in 0..MAX_FITTED + 10 {
            fitted.insert(key, &index.to_string(), 1.0);
        }
        // Full in the middle of a frame: what it holds stays, the rest is not kept.
        assert_eq!(fitted.count, MAX_FITTED);
        assert_eq!(fitted.get(key, "0"), Some(1.0));
        assert_eq!(fitted.get(key, &(MAX_FITTED - 1).to_string()), Some(1.0));
        assert_eq!(fitted.get(key, &MAX_FITTED.to_string()), None);
        // The next frame starts afresh.
        fitted.frame_start();
        assert_eq!(fitted.count, 0);
        assert_eq!(fitted.get(key, "0"), None);
        // A store that is not full is kept from frame to frame.
        fitted.insert(key, "a", 2.0);
        fitted.frame_start();
        assert_eq!(fitted.get(key, "a"), Some(2.0));
    }

    #[test]
    fn emoji_in_their_colourful_form_are_told_apart() {
        for (text, cells) in [
            ("\u{1f600}", 2),
            ("\u{1f389}", 2),
            ("\u{2615}", 2),
            ("\u{2b50}", 2),
            ("\u{231a}", 2),
            ("\u{2764}\u{fe0f}", 1),
            ("#\u{fe0f}\u{20e3}", 1),
            ("\u{1f469}\u{200d}\u{1f4bb}", 2),
        ] {
            assert!(emoji_presentation(text, cells), "{text:?}");
        }
        for (text, cells) in [
            ("\u{65e5}", 2),
            ("\u{d55c}", 2),
            ("\u{263a}", 1),
            ("\u{2764}", 1),
            ("\u{e9}", 1),
            ("", 2),
        ] {
            assert!(!emoji_presentation(text, cells), "{text:?}");
        }
        // Other characters keep the terminal font with its fallbacks; emoji take the colour
        // font where one is installed.
        assert_eq!(emoji_font("\u{65e5}", 2), None);
        assert_eq!(emoji_font("\u{1f600}", 2), colour_emoji_font());
    }

    #[test]
    fn view_state_from_another_pane_is_reset() {
        let size = Size::new(800.0, 480.0);
        let mut state = ViewState::default();
        assert_eq!(state.track(1, size), Some(size));
        assert_eq!(state.track(1, size), None);
        state.dragging = true;
        state.last_click = Some((Instant::now(), GridPoint::new(Line(0), Column(0)), 1));
        state.ctrl = true;
        // Same size, but another pane (another tab reusing the widget tree).
        assert_eq!(state.track(2, size), Some(size));
        assert!(!state.dragging && state.last_click.is_none());
        assert!(state.ctrl, "modifiers belong to the keyboard");
        // Too small: no report, but the pane is claimed.
        let mut state = ViewState::default();
        assert_eq!(state.track(3, Size::new(0.0, 0.0)), None);
        assert_eq!(state.track(3, size), Some(size));
    }

    #[test]
    fn interned_family_names_are_reused_and_bounded() {
        let mut names = Interned::new();
        let first = intern_in(&mut names, "Family 0").unwrap();
        assert!(
            std::ptr::eq(first, intern_in(&mut names, "Family 0").unwrap()),
            "same name, same string"
        );
        for n in 1..MAX_INTERNED_FAMILIES {
            assert!(intern_in(&mut names, &format!("Family {n}")).is_some());
        }
        assert!(intern_in(&mut names, "One too many").is_none());
        assert!(
            intern_in(&mut names, "Family 0").is_some(),
            "known names keep working"
        );
    }

    #[test]
    fn unknown_families_do_not_measure() {
        assert!(measure_family(Some("No Such Family 4711"), 14.0).is_none());
        let default = measure_family(None, 14.0).unwrap();
        assert!(default.width > 0.0 && default.height > 0.0);
        let named = measure_family(Some("JetBrains Mono"), 14.0).unwrap();
        assert_eq!(named.width, default.width);
        // DejaVu Sans Mono stays selectable by name and has its own cell width.
        let dejavu = measure_family(Some("DejaVu Sans Mono"), 14.0).unwrap();
        assert!(
            dejavu.width > default.width,
            "DejaVu {} vs JetBrains Mono {}",
            dejavu.width,
            default.width
        );
    }

    // --- Mouse reports to programs (the canvas end of `mouse_report`) ---

    use crate::session::{GridSize, Session, TermOptions};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    /// A pane without a process whose terminal has processed `output`.
    fn pane_with(output: &str) -> Session {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::idle(
            1,
            GridSize {
                columns: 80,
                lines: 24,
            },
            (10, 20),
            tx,
            TermOptions::default(),
        );
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut *session.term.lock(), output.as_bytes());
        session
    }

    /// The canvas starts at (100, 50) in the window (the pane's padding and header).
    const BOUNDS: Rectangle = Rectangle {
        x: 100.0,
        y: 50.0,
        width: 805.0,
        height: 485.0,
    };

    fn at(x: f32, y: f32) -> mouse::Cursor {
        mouse::Cursor::Available(Point::new(BOUNDS.x + x, BOUNDS.y + y))
    }

    /// What the canvas does with a mouse event: the published message and whether it captured.
    fn mouse_event(
        session: &Session,
        state: &mut ViewState,
        running: bool,
        event: mouse::Event,
        cursor: mouse::Cursor,
    ) -> Option<(Option<ViewEvent>, bool)> {
        mouse_event_in(session, state, running, false, event, cursor)
    }

    /// Like [`mouse_event`], in PuTTY mode or not.
    fn mouse_event_in(
        session: &Session,
        state: &mut ViewState,
        running: bool,
        putty: bool,
        event: mouse::Event,
        cursor: mouse::Cursor,
    ) -> Option<(Option<ViewEvent>, bool)> {
        mouse_event_with(session, state, running, (putty, false), event, cursor)
    }

    /// Like [`mouse_event`] with the extras `(putty, host_links)`.
    fn mouse_event_with(
        session: &Session,
        state: &mut ViewState,
        running: bool,
        extras: (bool, bool),
        event: mouse::Event,
        cursor: mouse::Cursor,
    ) -> Option<(Option<ViewEvent>, bool)> {
        event_with(session, state, running, extras, Event::Mouse(event), cursor)
    }

    /// What the canvas does with any event (see [`mouse_event_with`]).
    fn event_with(
        session: &Session,
        state: &mut ViewState,
        running: bool,
        (putty, host_links): (bool, bool),
        event: Event,
        cursor: mouse::Cursor,
    ) -> Option<(Option<ViewEvent>, bool)> {
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused: true,
            cursor_visible: true,
            highlight: Highlight::NONE,
            excluded: false,
            running,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty,
            host_links,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures: false,
            loghl: None,
            ioc_marks: None,
            present: None,
            time_hover: true,
            // A plugin watching host names (API 4) goes with the Ctrl+click extra here.
            host_watch: host_links,
            host_cards: None,
        };
        let action = view.update(state, &event, BOUNDS, cursor)?;
        let (message, _, status) = action.into_inner();
        Some((message, status == iced::event::Status::Captured))
    }

    fn written(result: Option<(Option<ViewEvent>, bool)>) -> Option<Vec<u8>> {
        match result {
            Some((Some(ViewEvent::Write(bytes) | ViewEvent::Press(bytes)), _)) => Some(bytes),
            _ => None,
        }
    }

    fn press(button: mouse::Button) -> mouse::Event {
        mouse::Event::ButtonPressed(button)
    }

    fn release(button: mouse::Button) -> mouse::Event {
        mouse::Event::ButtonReleased(button)
    }

    fn moved(cursor: mouse::Cursor) -> mouse::Event {
        mouse::Event::CursorMoved {
            position: cursor.position().unwrap_or_default(),
        }
    }

    fn state() -> ViewState {
        let mut state = ViewState::default();
        let _ = state.track(1, BOUNDS.size());
        state
    }

    /// A mouse event on a pane with log highlighting on: the published message.
    fn lit_event(
        session: &Session,
        state: &mut ViewState,
        lit: &crate::loghl::Highlighter,
        event: mouse::Event,
        cursor: mouse::Cursor,
    ) -> Option<ViewEvent> {
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused: true,
            cursor_visible: true,
            highlight: Highlight::NONE,
            excluded: false,
            running: true,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty: false,
            host_links: false,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures: false,
            loghl: Some(lit),
            ioc_marks: None,
            present: None,
            time_hover: true,
            host_watch: false,
            host_cards: None,
        };
        view.update(state, &Event::Mouse(event), BOUNDS, cursor)?
            .into_inner()
            .0
    }

    #[test]
    fn a_plain_click_on_a_highlighted_text_copies_it() {
        let pane = pane_with("login from 10.0.0.1 failed");
        let lit = crate::loghl::Highlighter::default();
        let mut state = state();
        let click = |state: &mut ViewState, from: mouse::Cursor, to: mouse::Cursor| {
            let start = lit_event(&pane, state, &lit, press(mouse::Button::Left), from);
            assert!(matches!(
                start,
                Some(ViewEvent::Select(Selecting::Start { .. }))
            ));
            let _ = lit_event(&pane, state, &lit, moved(to), to);
            let end = lit_event(&pane, state, &lit, release(mouse::Button::Left), to);
            // Far apart in time: never a double click.
            state.last_click = None;
            end
        };
        // Row 0, column 12: inside "10.0.0.1" (columns 11 to 18).
        let on_ip = at(125.0, 10.0);
        assert!(matches!(
            click(&mut state, on_ip, on_ip),
            Some(ViewEvent::CopyMatch(text)) if text == "10.0.0.1"
        ));
        assert!(matches!(
            click(&mut state, at(205.0, 10.0), at(205.0, 10.0)),
            Some(ViewEvent::CopyMatch(text)) if text == "failed"
        ));
        // A drag selects, a click beside a match and a click with Ctrl copy nothing.
        for (from, to, ctrl) in [
            (on_ip, at(165.0, 10.0), false),
            (at(25.0, 10.0), at(25.0, 10.0), false),
            (on_ip, on_ip, true),
        ] {
            state.ctrl = ctrl;
            assert!(matches!(
                click(&mut state, from, to),
                Some(ViewEvent::Select(Selecting::End))
            ));
        }
    }

    #[test]
    fn clicks_go_to_a_program_in_mouse_mode() {
        let pane = pane_with("\x1b[?1000h\x1b[?1006h");
        let mut state = state();
        // Cell (5, 4): 45 / 10 and 61 / 20, relative to the canvas and not the window.
        let cursor = at(45.0, 61.0);
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Left), cursor);
        assert_eq!(
            result.as_ref().map(|r| r.1),
            Some(true),
            "the click is captured"
        );
        assert_eq!(written(result), Some(b"\x1b[<0;5;4M".to_vec()));
        assert!(matches!(
            mouse_event(
                &pane,
                &mut state,
                true,
                press(mouse::Button::Middle),
                cursor
            ),
            Some((Some(ViewEvent::Press(_)), true))
        ));
        let release_middle = mouse_event(
            &pane,
            &mut state,
            true,
            release(mouse::Button::Middle),
            cursor,
        );
        assert_eq!(written(release_middle), Some(b"\x1b[<1;5;4m".to_vec()));
        let release_left = mouse_event(
            &pane,
            &mut state,
            true,
            release(mouse::Button::Left),
            cursor,
        );
        assert_eq!(written(release_left), Some(b"\x1b[<0;5;4m".to_vec()));
        // The right button too (it does not open the menu).
        let right = mouse_event(&pane, &mut state, true, press(mouse::Button::Right), cursor);
        assert_eq!(written(right), Some(b"\x1b[<2;5;4M".to_vec()));
        // A release without a reported press is nothing for the program.
        let mut fresh = self::state();
        assert!(mouse_event(
            &pane,
            &mut fresh,
            true,
            release(mouse::Button::Left),
            cursor
        )
        .is_none());
        // No selection started: the click did not reach the terminal's own handling.
        assert!(!state.dragging);
    }

    #[test]
    fn classic_encoding_without_1006() {
        let pane = pane_with("\x1b[?1000h");
        let mut state = state();
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(0.0, 0.0),
        );
        assert_eq!(written(result), Some(vec![0x1b, b'[', b'M', 32, 33, 33]));
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            release(mouse::Button::Left),
            at(0.0, 0.0),
        );
        assert_eq!(written(result), Some(vec![0x1b, b'[', b'M', 35, 33, 33]));
    }

    fn locks() -> usize {
        LOCKS.with(std::cell::Cell::get)
    }

    #[test]
    fn mouse_events_outside_the_pane_or_without_a_pressed_button_do_not_wait_for_the_terminal() {
        let session = pane_with("\x1b[?1003h\x1b[?1006h");
        let mut st = state();
        let before = locks();
        let outside = mouse::Cursor::Available(Point::new(5.0, 5.0));
        for event in [
            moved(outside),
            press(mouse::Button::Left),
            release(mouse::Button::Left),
            release(mouse::Button::Right),
        ] {
            let _ = mouse_event(&session, &mut st, true, event, outside);
        }
        let _ = mouse_event(
            &session,
            &mut st,
            true,
            mouse::Event::WheelScrolled {
                delta: ScrollDelta::Lines { x: 0.0, y: 1.0 },
            },
            outside,
        );
        assert_eq!(
            locks(),
            before,
            "nothing outside the pane or without a held button looks at the terminal"
        );
        // A click inside waits for the terminal like before (it must be right).
        let _ = mouse_event(
            &session,
            &mut st,
            true,
            press(mouse::Button::Left),
            at(15.0, 25.0),
        );
        assert_eq!(locks(), before + 1);
        let _ = mouse_event(
            &session,
            &mut st,
            true,
            release(mouse::Button::Left),
            at(15.0, 25.0),
        );
        assert_eq!(locks(), before + 2);
    }

    #[test]
    fn pointer_motion_over_a_busy_terminal_never_waits_and_uses_what_was_seen_last() {
        let session = pane_with("\x1b[?1003h\x1b[?1006h");
        let mut st = state();
        let before = locks();
        // Nothing is known yet and the terminal is busy: no report, no wait.
        {
            let _busy = session.term.lock();
            assert_eq!(
                written(mouse_event(
                    &session,
                    &mut st,
                    true,
                    moved(at(15.0, 25.0)),
                    at(15.0, 25.0)
                )),
                None
            );
        }
        // Free: the motion is reported and the state remembered.
        assert!(written(mouse_event(
            &session,
            &mut st,
            true,
            moved(at(15.0, 25.0)),
            at(15.0, 25.0)
        ))
        .is_some());
        // Busy again: the remembered state still reports the motion.
        let _busy = session.term.lock();
        let report = written(mouse_event(
            &session,
            &mut st,
            true,
            moved(at(45.0, 65.0)),
            at(45.0, 65.0),
        ));
        assert!(report.is_some_and(|bytes| bytes.starts_with(b"\x1b[<35;")));
        assert_eq!(locks(), before, "motion never waits for the terminal");
    }

    /// The software renderer, ready at once.
    fn software_renderer() -> Renderer {
        use iced::advanced::renderer::Headless;
        use std::future::Future;
        use std::task::{Context, Poll, Waker};

        let mut future = std::pin::pin!(<Renderer as Headless>::new(
            crate::fonts::UI_FONT,
            Pixels(14.0),
            Some("tiny-skia"),
        ));
        let Poll::Ready(Some(renderer)) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("the software renderer did not start at once");
        };
        renderer
    }

    /// The texts drawn in the first row of a pane that processed `output`: (column, text).
    fn first_row_drawn(
        output: &str,
        focused: bool,
        cursor_visible: bool,
        ligatures: bool,
    ) -> Vec<(usize, String)> {
        let session = pane_with(output);
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused,
            cursor_visible,
            highlight: Highlight::NONE,
            excluded: false,
            running: true,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty: false,
            host_links: false,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures,
            loghl: None,
            ioc_marks: None,
            present: None,
            time_hover: true,
            host_watch: false,
            host_cards: None,
        };
        let renderer = software_renderer();
        DRAWN.with(|drawn| *drawn.borrow_mut() = Some(Vec::new()));
        let _ = view.draw(
            &ViewState::default(),
            &renderer,
            &Theme::Dark,
            BOUNDS,
            mouse::Cursor::Unavailable,
        );
        DRAWN
            .with(|drawn| drawn.borrow_mut().take())
            .unwrap_or_default()
            .into_iter()
            .filter(|(row, _, _)| *row == 0)
            .map(|(_, col, text)| (col, text))
            .collect()
    }

    /// Runs as `first_row_drawn` gives them.
    fn runs(items: &[(usize, &str)]) -> Vec<(usize, String)> {
        items
            .iter()
            .map(|(col, text)| (*col, (*text).to_owned()))
            .collect()
    }

    #[test]
    fn with_ligatures_the_cursor_s_cell_is_always_drawn_on_its_own() {
        let split = runs(&[(0, "a"), (1, "="), (2, ">b")]);
        // The cursor on `=` of `a=>b`: as a visible block, in the blink's off phase, in a
        // pane without the focus (hollow), as a beam and hidden by the program.
        for (output, focused, visible) in [
            ("a=>b\x1b[1;2H", true, true),
            ("a=>b\x1b[1;2H", true, false),
            ("a=>b\x1b[1;2H", false, true),
            ("a=>b\x1b[1;2H\x1b[6 q", true, true),
            ("a=>b\x1b[1;2H\x1b[?25l", true, true),
        ] {
            assert_eq!(
                first_row_drawn(output, focused, visible, true),
                split,
                "{output:?} focused {focused} visible {visible}"
            );
        }
        // A cursor elsewhere leaves the run whole.
        assert_eq!(
            first_row_drawn("a=>b\x1b[2;1H", true, true, true),
            runs(&[(0, "a=>b")])
        );
        // Without ligatures nothing changes: only the block's colours end the run.
        assert_eq!(
            first_row_drawn("a=>b\x1b[1;2H", true, false, false),
            runs(&[(0, "a=>b")])
        );
        assert_eq!(first_row_drawn("a=>b\x1b[1;2H", true, true, false), split);
    }

    #[test]
    fn a_pane_far_from_the_pointer_costs_no_lock_in_draw_decisions() {
        let session = pane_with("plain");
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused: true,
            cursor_visible: true,
            highlight: Highlight::NONE,
            excluded: false,
            running: true,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty: false,
            host_links: false,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures: false,
            loghl: None,
            ioc_marks: None,
            present: None,
            time_hover: true,
            host_watch: false,
            host_cards: None,
        };
        let mut st = state();
        st.ctrl = true;
        let before = locks();
        let outside = mouse::Cursor::Available(Point::new(5.0, 5.0));
        assert_eq!(
            view.mouse_interaction(&st, BOUNDS, outside),
            mouse::Interaction::default()
        );
        assert_eq!(locks(), before);
    }

    #[test]
    fn without_a_mouse_mode_nothing_changes() {
        let pane = pane_with("\x1b[?1006h");
        let mut state = state();
        let cursor = at(45.0, 61.0);
        // The usual handling starts a selection, pastes, opens the menu.
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Left), cursor);
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
        assert!(state.dragging);
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Middle),
            cursor,
        );
        assert!(matches!(
            result,
            Some((Some(ViewEvent::PastePrimary), true))
        ));
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Right), cursor);
        assert!(matches!(
            result,
            Some((Some(ViewEvent::ContextMenu { .. }), true))
        ));
        assert!(written(mouse_event(
            &pane,
            &mut state,
            true,
            release(mouse::Button::Left),
            cursor
        ))
        .is_none());
    }

    // --- Links sent by programs (OSC 8) ---

    /// Like `mouse_event`, but also tells whether a redraw was requested.
    fn canvas_event(
        session: &Session,
        state: &mut ViewState,
        running: bool,
        event: mouse::Event,
        cursor: mouse::Cursor,
    ) -> Option<(Option<ViewEvent>, bool, bool)> {
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused: true,
            cursor_visible: true,
            highlight: Highlight::NONE,
            excluded: false,
            running,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty: false,
            host_links: false,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures: false,
            loghl: None,
            ioc_marks: None,
            present: None,
            time_hover: true,
            host_watch: false,
            host_cards: None,
        };
        let action = view.update(state, &Event::Mouse(event), BOUNDS, cursor)?;
        let (message, redraw, status) = action.into_inner();
        Some((
            message,
            redraw != iced::window::RedrawRequest::Wait,
            status == iced::event::Status::Captured,
        ))
    }

    /// "see the docs ok" with a link on "the docs" (columns 4 to 11), a plain URL and an ignored link below.
    #[test]
    fn in_putty_mode_a_right_click_pastes_and_shift_opens_the_menu() {
        let cursor = at(45.0, 61.0);
        let plain = pane_with("text");
        let mut state = state();
        let right = |state: &mut ViewState, pane: &Session, putty| {
            mouse_event_in(
                pane,
                state,
                true,
                putty,
                press(mouse::Button::Right),
                cursor,
            )
        };
        assert!(matches!(
            right(&mut state, &plain, true),
            Some((Some(ViewEvent::PasteClipboard), true))
        ));
        assert!(matches!(
            right(&mut state, &plain, false),
            Some((Some(ViewEvent::ContextMenu { .. }), true))
        ));
        state.shift = true;
        assert!(matches!(
            right(&mut state, &plain, true),
            Some((Some(ViewEvent::ContextMenu { .. }), true))
        ));
        // A program that owns the mouse still gets the right click.
        let owned = pane_with("\x1b[?1000h\x1b[?1006h");
        let mut state = self::state();
        assert_eq!(
            written(right(&mut state, &owned, true)),
            Some(b"\x1b[<2;5;4M".to_vec())
        );
    }

    fn pane_with_links() -> Session {
        pane_with(concat!(
            "see \x1b]8;;https://example.com/docs\x1b\\the docs\x1b]8;;\x1b\\ ok\r\n",
            "\x1b]8;;javascript:alert(1)\x1b\\local file\x1b]8;;\x1b\\ https://plain.example/x\r\n",
            "\x1b]8;;https://evil.example/\x1b\\https://paypal.com\x1b]8;;\x1b\\\r\n",
        ))
    }

    fn ctrl_state() -> ViewState {
        let mut state = state();
        state.ctrl = true;
        state
    }

    #[test]
    fn ctrl_click_on_a_program_link_asks_the_application() {
        let pane = pane_with_links();
        let mut state = ctrl_state();
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(45.0, 10.0),
        );
        let Some((Some(ViewEvent::OpenHyperlink { uri, text, .. }), true)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(
            (uri.as_str(), text.as_str()),
            ("https://example.com/docs", "the docs")
        );
        // Any cell of the link counts, the cells beside it do not.
        for x in [40.0, 115.0] {
            let result = mouse_event(
                &pane,
                &mut state,
                true,
                press(mouse::Button::Left),
                at(x, 10.0),
            );
            assert!(
                matches!(result, Some((Some(ViewEvent::OpenHyperlink { .. }), true))),
                "x {x}: {result:?}"
            );
        }
        for x in [35.0, 125.0] {
            let result = mouse_event(
                &pane,
                &mut state,
                true,
                press(mouse::Button::Left),
                at(x, 10.0),
            );
            assert!(
                matches!(
                    result,
                    Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
                ),
                "x {x}: {result:?}"
            );
        }
        // The text of a deceptive link goes along, so the application can compare.
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(5.0, 50.0),
        );
        let Some((Some(ViewEvent::OpenHyperlink { uri, text, .. }), _)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(
            (uri.as_str(), text.as_str()),
            ("https://evil.example/", "https://paypal.com")
        );
    }

    #[test]
    fn without_ctrl_a_program_link_is_just_text() {
        let pane = pane_with_links();
        let mut state = state();
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(45.0, 10.0),
        );
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
    }

    #[test]
    fn ctrl_click_on_file_ftp_and_mail_links_goes_to_the_application() {
        let pane = pane_with(concat!(
            "\x1b]8;;file:///etc/hosts\x1b\\hosts\x1b]8;;\x1b\\\r\n",
            "get ftp://ftp.example.org/pub mailto:a@example.org\r\n",
        ));
        let mut state = ctrl_state();
        let click = |state: &mut ViewState, x, y| {
            mouse_event(&pane, state, true, press(mouse::Button::Left), at(x, y))
        };
        let result = click(&mut state, 5.0, 10.0);
        let Some((Some(ViewEvent::OpenHyperlink { uri, .. }), true)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(uri, "file:///etc/hosts");
        let result = click(&mut state, 60.0, 30.0);
        let Some((Some(ViewEvent::OpenLink(url)), true)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(url, "ftp://ftp.example.org/pub");
        let result = click(&mut state, 330.0, 30.0);
        let Some((Some(ViewEvent::OpenLink(url)), true)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(url, "mailto:a@example.org");
    }

    #[test]
    fn ignored_targets_are_not_clickable_but_plain_urls_next_to_them_still_are() {
        let pane = pane_with_links();
        let mut state = ctrl_state();
        // "local file" has a javascript: target, never opened: a normal click.
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(5.0, 30.0),
        );
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
        // The plain URL after it keeps its behaviour (column 11 onwards).
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(125.0, 30.0),
        );
        let Some((Some(ViewEvent::OpenLink(url)), true)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(url, "https://plain.example/x");
    }

    #[test]
    fn host_names_under_the_pointer_are_reported_only_while_plugins_watch() {
        let pane = pane_with("ping root@web01.example.com https://www.example.org/\r\n");
        let hover = |state: &mut ViewState, watch, x| {
            mouse_event_with(
                &pane,
                state,
                true,
                (false, watch),
                moved(at(x, 10.0)),
                at(x, 10.0),
            )
            .and_then(|(event, _)| match event {
                Some(ViewEvent::HostHover(host)) => Some(host),
                _ => None,
            })
        };
        let mut state = super::tests::state();
        // Without the user, which no plugin gets.
        assert_eq!(
            hover(&mut state, true, 105.0),
            Some(Some("web01.example.com".to_owned()))
        );
        // Another position on the same name: nothing new.
        assert_eq!(hover(&mut state, true, 115.0), None);
        // A host inside a URL is none.
        assert_eq!(hover(&mut state, true, 335.0), Some(None));
        assert_eq!(hover(&mut state, true, 590.0), None);
        // Nobody watches: nothing is reported.
        let mut state = super::tests::state();
        assert_eq!(hover(&mut state, false, 105.0), None);
    }

    #[test]
    fn a_host_name_that_output_moves_away_from_a_resting_pointer_is_dropped() {
        let pane = pane_with("ping web01.example.com\r\n");
        let mut state = super::tests::state();
        let frame = |pane: &Session, state: &mut ViewState| {
            let redraw = Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ));
            event_with(pane, state, true, (false, true), redraw, at(65.0, 10.0)).map(
                |(event, _)| match event {
                    Some(ViewEvent::HostHover(host)) => host,
                    other => panic!("{other:?}"),
                },
            )
        };
        let moved_on = mouse_event_with(
            &pane,
            &mut state,
            true,
            (false, true),
            moved(at(65.0, 10.0)),
            at(65.0, 10.0),
        );
        assert!(matches!(
            moved_on,
            Some((Some(ViewEvent::HostHover(Some(_))), _))
        ));
        // The same picture: nothing new.
        assert_eq!(frame(&pane, &mut state), None);
        // Output clears the screen under the resting pointer: the name is gone.
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut *pane.term.lock(), b"\x1b[2J\x1b[Hdone\r\n");
        assert_eq!(frame(&pane, &mut state), Some(None));
        assert_eq!(frame(&pane, &mut state), None);
    }

    #[test]
    fn ctrl_click_on_a_host_asks_for_the_quick_connect_only_with_the_extra() {
        let pane = pane_with("ping root@web01.example.com https://www.example.org/\r\n");
        let click = |state: &mut ViewState, host_links, x| {
            mouse_event_with(
                &pane,
                state,
                true,
                (false, host_links),
                press(mouse::Button::Left),
                at(x, 10.0),
            )
        };
        let mut state = ctrl_state();
        let result = click(&mut state, true, 105.0);
        let Some((Some(ViewEvent::OpenHost(target)), true)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(target, "root@web01.example.com");
        // The URL wins over the host inside it.
        let mut state = ctrl_state();
        let result = click(&mut state, true, 335.0);
        assert!(
            matches!(result, Some((Some(ViewEvent::OpenLink(_)), true))),
            "{result:?}"
        );
        // Off, or without Ctrl: a normal click.
        let mut state = ctrl_state();
        let result = click(&mut state, false, 105.0);
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
        let mut plain = super::tests::state();
        let result = click(&mut plain, true, 105.0);
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
    }

    #[test]
    fn a_program_that_owns_the_mouse_gets_the_click_not_the_link() {
        let pane = pane_with_links();
        pane_feed(&pane, "\x1b[?1000h\x1b[?1006h");
        let mut state = ctrl_state();
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(45.0, 10.0),
        );
        assert!(
            matches!(result, Some((Some(ViewEvent::Press(_)), true))),
            "{result:?}"
        );
        // Shift hands the mouse back to Patina (the stage 8 rule): Ctrl+Shift+click opens.
        state.shift = true;
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(45.0, 10.0),
        );
        assert!(
            matches!(result, Some((Some(ViewEvent::OpenHyperlink { .. }), true))),
            "{result:?}"
        );
        // A program that owns the mouse gets no hover either.
        let mut hovering = self::state();
        assert!(canvas_event(
            &pane,
            &mut hovering,
            true,
            moved(at(45.0, 10.0)),
            at(45.0, 10.0)
        )
        .is_none_or(|r| !r.1));
        assert_eq!(hovering.hover, None);
    }

    fn pane_feed(session: &Session, output: &str) {
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut *session.term.lock(), output.as_bytes());
    }

    #[test]
    fn hovering_a_program_link_redraws_only_when_it_changes() {
        let pane = pane_with_links();
        let mut state = state();
        // Onto the link: redraw (the target is shown), the cell is remembered.
        let result = canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(45.0, 10.0)),
            at(45.0, 10.0),
        );
        assert!(matches!(result, Some((None, true, false))), "{result:?}");
        assert_eq!(state.hover, Some((0, 4)));
        // Along the link: the pill may need to move, so it redraws per cell.
        let result = canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(55.0, 10.0)),
            at(55.0, 10.0),
        );
        assert!(matches!(result, Some((None, true, false))), "{result:?}");
        // Same cell again: nothing.
        assert!(canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(56.0, 12.0)),
            at(56.0, 12.0)
        )
        .is_none());
        // Off the link: one more redraw to remove it, then silence.
        let result = canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(300.0, 100.0)),
            at(300.0, 100.0),
        );
        assert!(matches!(result, Some((None, true, false))), "{result:?}");
        assert_eq!(state.hover, None);
        assert!(canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(310.0, 100.0)),
            at(310.0, 100.0)
        )
        .is_none());
        // An ignored link is no hover at all.
        assert!(
            canvas_event(&pane, &mut state, true, moved(at(5.0, 30.0)), at(5.0, 30.0)).is_none()
        );
        assert_eq!(state.hover, None);
        // The pointer leaving the canvas ends it.
        let _ = canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(45.0, 10.0)),
            at(45.0, 10.0),
        );
        let outside = mouse::Cursor::Available(Point::new(5.0, 5.0));
        assert!(canvas_event(&pane, &mut state, true, moved(outside), outside).is_some());
        assert_eq!(state.hover, None);
    }

    /// The timestamp a view of `session` finds under a cell (cells are 10 x 20), with the hover
    /// on or off and in presentation mode or not.
    fn stamp_text(
        session: &Session,
        time_hover: bool,
        present: Option<&crate::present::Masker>,
        cell: (usize, usize),
    ) -> Option<String> {
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused: true,
            cursor_visible: true,
            highlight: Highlight::NONE,
            excluded: false,
            running: true,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty: false,
            host_links: false,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures: false,
            loghl: None,
            ioc_marks: None,
            present,
            time_hover,
            host_watch: false,
            host_cards: None,
        };
        let term = session.term.lock();
        let position = Point::new(cell.1 as f32 * 10.0 + 5.0, cell.0 as f32 * 20.0 + 5.0);
        let (row, range, stamp) = view.stamp_shown_in(&term, position)?;
        assert_eq!(row, cell.0);
        let (text, _) = stamp_texts(&stamp, 0);
        Some(format!("{}..{} {text}", range.start, range.end))
    }

    #[test]
    fn a_timestamp_under_the_pointer_shows_in_utc_and_local_time() {
        let pane = pane_with("at 2024-05-01T10:20:30+02:00 id=1700000000 ts=1700000001\r\n");
        let text = stamp_text(&pane, true, None, (0, 5)).unwrap();
        assert!(
            text.starts_with("3..28 2024-05-01 08:20:30 UTC  \u{b7}  2024-05-01 08:20:30"),
            "{text}"
        );
        assert!(stamp_text(&pane, true, None, (0, 35)).is_some());
        assert_eq!(stamp_text(&pane, true, None, (0, 1)), None);
        assert_eq!(stamp_text(&pane, false, None, (0, 5)), None, "switched off");
        // Presentation mode: a timestamp inside masked text shows nothing, others still do.
        let masker = crate::present::Masker::new(
            &[crate::modules::case::evidence::redact::Category::Custom],
            &["id=[0-9]+".to_owned()],
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(stamp_text(&pane, true, Some(&masker), (0, 35)), None);
        assert!(stamp_text(&pane, true, Some(&masker), (0, 50)).is_some());
        assert!(stamp_text(&pane, true, Some(&masker), (0, 5)).is_some());
    }

    #[test]
    fn hovering_a_timestamp_redraws_only_when_it_changes() {
        let pane = pane_with("Dec 24 03:15:00 host sshd[1]: ok\r\n");
        let mut state = state();
        // Onto the timestamp: redraw, its row and start remembered.
        let result = canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(45.0, 10.0)),
            at(45.0, 10.0),
        );
        assert!(matches!(result, Some((None, true, false))), "{result:?}");
        assert_eq!(state.hover_stamp, Some((0, 0)));
        // Along it: the same timestamp, nothing to do.
        assert!(canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(95.0, 10.0)),
            at(95.0, 10.0)
        )
        .is_none());
        // Off it: one redraw to remove the pill.
        let result = canvas_event(
            &pane,
            &mut state,
            true,
            moved(at(200.0, 10.0)),
            at(200.0, 10.0),
        );
        assert!(matches!(result, Some((None, true, false))), "{result:?}");
        assert_eq!(state.hover_stamp, None);
    }

    #[test]
    fn the_stamp_pill_names_an_assumed_zone_and_unix_times() {
        let stamp = |zone| timestamp::Stamp {
            unix: 1_798_082_100,
            millis: Some(5),
            zone,
        };
        let (text, hint) = stamp_texts(&stamp(timestamp::Zone::Assumed), 3600);
        assert!(
            text.starts_with("2026-12-24 03:15:00.005 UTC  \u{b7}  2026-12-24 04:15:00.005"),
            "{text}"
        );
        assert!(text.ends_with("(+01)"), "{text}");
        assert_eq!(hint, Some(tr("No zone given: local time assumed")));
        assert_eq!(
            stamp_texts(&stamp(timestamp::Zone::Epoch), 0).1,
            Some(tr("Unix time"))
        );
        assert_eq!(stamp_texts(&stamp(timestamp::Zone::Given), 0).1, None);
    }

    /// The stretches that get a subtle underline, as the painter collects them.
    fn underlined(pane: &Session) -> Vec<LinkRun> {
        let term = pane.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let mut runs = LinkRuns::default();
        for indexed in content.display_iter {
            let flags = indexed.cell.flags;
            if flags.intersects(
                Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER | Flags::ALL_UNDERLINES,
            ) {
                continue;
            }
            runs.cell(
                indexed.point.line.0 + offset,
                indexed.point.column.0,
                indexed.cell,
            );
        }
        runs.runs
    }

    #[test]
    fn a_real_osc_8_sequence_gives_the_underline_plan() {
        let pane = pane_with_links();
        let runs = underlined(&pane);
        assert_eq!(
            runs,
            [
                // "the docs" (the space inside carries the link too).
                LinkRun {
                    row: 0,
                    col: 4,
                    cells: 8
                },
                // Row 1: the javascript: link is ignored, the plain URL is not an OSC 8 link; row 2: the deceptive one.
                LinkRun {
                    row: 2,
                    col: 0,
                    cells: 18
                },
            ]
        );
        // Nothing without links, nothing for a program-underlined link (it has its own line).
        assert!(underlined(&pane_with("plain text\r\n")).is_empty());
        let own = pane_with("\x1b[4m\x1b]8;;https://example.com/\x1b\\x\x1b]8;;\x1b\\\x1b[24m");
        assert!(underlined(&own).is_empty());
        // A link that wraps keeps its run per row; a wide character counts twice.
        let wrapped = pane_with(&format!(
            "{}\x1b]8;;https://example.com/\x1b\\{}\x1b]8;;\x1b\\",
            "x".repeat(76),
            "\u{65e5}\u{672c}\u{672c}"
        ));
        assert_eq!(
            underlined(&wrapped),
            [
                LinkRun {
                    row: 0,
                    col: 76,
                    cells: 4
                },
                LinkRun {
                    row: 1,
                    col: 0,
                    cells: 2
                }
            ]
        );
    }

    // --- Command blocks: the exit marker and the menu ---

    /// A pane with one finished command (rows 0..=2: prompt, two output lines) and a prompt on row 3.
    fn pane_with_block() -> Session {
        let pane = pane_with("");
        blocks::tests::feed_session(&pane, &blocks::tests::command_output("ls", "a\r\nb\r\n", 0));
        blocks::tests::feed_session(&pane, "\x1b]133;A\x07$ \x1b]133;B\x07");
        pane
    }

    fn first_block(pane: &Session) -> BlockId {
        blocks::lock(pane.blocks()).iter().next().unwrap().id
    }

    #[test]
    fn a_click_on_the_exit_marker_opens_the_block_menu() {
        let pane = pane_with_block();
        let id = first_block(&pane);
        let mut state = state();
        // The marker in the gutter left of the grid and the strip at the grid's left edge,
        // on a row of the finished block (cells are 10 x 20).
        for (x, y) in [(3.0, 5.0), (3.0, 30.0), (3.0, 50.0), (-4.0, 30.0)] {
            let result = mouse_event(
                &pane,
                &mut state,
                true,
                press(mouse::Button::Left),
                at(x, y),
            );
            let Some((Some(ViewEvent::BlockMenu { block, position }), true)) = result else {
                panic!("({x}, {y}): {result:?}");
            };
            assert_eq!(block, id);
            assert_eq!(position, Point::new(BOUNDS.x + x, BOUNDS.y + y));
            assert!(!state.dragging, "no selection starts");
        }
        // Left of the gutter (the pane's border): nothing for the canvas.
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(-marker_gutter() - 1.0, 30.0),
        );
        assert!(result.is_none(), "{result:?}");
        // Beside the strip, below the block (the prompt waiting) and outside the grid: the usual selection.
        for (x, y) in [(20.0, 30.0), (3.0, 70.0), (3.0, 300.0)] {
            let result = mouse_event(
                &pane,
                &mut state,
                true,
                press(mouse::Button::Left),
                at(x, y),
            );
            assert!(
                matches!(
                    result,
                    Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
                ),
                "({x}, {y}): {result:?}"
            );
        }
    }

    #[test]
    fn markers_and_bookmarks_stay_in_the_gutters_beside_the_grid() {
        for percent in [100, 150, 200] {
            theme::dim::with_ui_scale(percent, || {
                let gutter = marker_gutter();
                // Inside the pane's padding, which also holds the border.
                assert!(
                    gutter < theme::dim::pane_padding_x() - theme::dim::border_width(),
                    "{percent} %"
                );
                // The exit marker: left of the first column, a gap before it.
                assert!(marker_x() >= -gutter, "{percent} %");
                assert!(marker_x() + marker_width() < 0.0, "{percent} %");
                // A bookmark bar: right of the last column, inside the gutter.
                let (left, bar) = crate::bookmarks::bar_span(800.0);
                assert!(left > 800.0 && left + bar <= 800.0 + gutter, "{percent} %");
            });
        }
    }

    #[test]
    fn no_block_hover_while_a_program_owns_the_mouse() {
        let pane = pane_with_block();
        let id = first_block(&pane);
        let mut state = state();
        let row = at(200.0, 30.0);
        assert!(matches!(
            mouse_event(&pane, &mut state, true, moved(row), row),
            Some((Some(ViewEvent::BlockHover(Some(block))), false)) if block == id
        ));
        // A program in the main screen asks for mouse reports (fzf): the hover goes once,
        // then the motion is the program's and no block is hovered.
        blocks::tests::feed_session(&pane, "\x1b[?1003h\x1b[?1006h");
        assert!(matches!(
            mouse_event(&pane, &mut state, true, moved(row), row),
            Some((Some(ViewEvent::BlockHover(None)), false))
        ));
        let other = at(250.0, 45.0);
        assert!(matches!(
            mouse_event(&pane, &mut state, true, moved(other), other),
            Some((Some(ViewEvent::Write(_)), false))
        ));
        assert_eq!(state.hover_block, None);
        // Nor does the header show for the selected block.
        assert_eq!(pane.block_header(id), Some(None));
        // With Shift the terminal's own handling is back, the block's hover too.
        state.shift = true;
        assert!(matches!(
            mouse_event(&pane, &mut state, true, moved(row), row),
            Some((Some(ViewEvent::BlockHover(Some(block))), false)) if block == id
        ));
    }

    #[test]
    fn moving_onto_a_block_publishes_its_hover_once() {
        let pane = pane_with_block();
        let id = first_block(&pane);
        let mut state = state();
        let hover = |state: &mut ViewState, cursor: mouse::Cursor| match mouse_event(
            &pane,
            state,
            true,
            moved(cursor),
            cursor,
        ) {
            Some((Some(ViewEvent::BlockHover(block)), captured)) => {
                assert!(!captured, "links and selections keep working");
                Some(block)
            }
            _ => None,
        };
        // A row of the finished block (cells are 10 x 20): its hover, once.
        assert_eq!(hover(&mut state, at(200.0, 30.0)), Some(Some(id)));
        assert_eq!(hover(&mut state, at(250.0, 45.0)), None);
        // Over the header, a layer above the canvas (the cursor levitates): it stays.
        let above = mouse::Cursor::Levitating(Point::new(BOUNDS.x + 300.0, BOUNDS.y + 30.0));
        assert_eq!(hover(&mut state, above), None);
        assert_eq!(state.hover_block, Some(id));
        // The prompt that waits is no block to act on; outside the pane neither.
        assert_eq!(hover(&mut state, at(200.0, 70.0)), Some(None));
        assert_eq!(hover(&mut state, at(200.0, 5.0)), Some(Some(id)));
        assert_eq!(hover(&mut state, at(-50.0, 5.0)), Some(None));
        // The pointer leaves the window.
        assert_eq!(hover(&mut state, at(200.0, 5.0)), Some(Some(id)));
        let left = mouse_event(
            &pane,
            &mut state,
            true,
            mouse::Event::CursorLeft,
            at(200.0, 5.0),
        );
        assert!(
            matches!(left, Some((Some(ViewEvent::BlockHover(None)), false))),
            "{left:?}"
        );
        // Over a full-screen program there are no blocks.
        blocks::tests::feed_session(&pane, "\x1b[?1049h");
        assert_eq!(hover(&mut state, at(200.0, 30.0)), None);
    }

    #[test]
    fn a_program_that_owns_the_mouse_gets_the_click_on_the_marker_strip() {
        let pane = pane_with_block();
        blocks::tests::feed_session(&pane, "\x1b[?1000h\x1b[?1006h");
        let mut state = state();
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(3.0, 30.0),
        );
        assert!(
            matches!(result, Some((Some(ViewEvent::Press(_)), true))),
            "{result:?}"
        );
        // Shift takes the mouse back: the marker works again.
        state.shift = true;
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(3.0, 30.0),
        );
        assert!(
            matches!(result, Some((Some(ViewEvent::BlockMenu { .. }), true))),
            "{result:?}"
        );
    }

    #[test]
    fn a_right_click_inside_a_finished_block_names_it() {
        let pane = pane_with_block();
        let id = first_block(&pane);
        let mut state = state();
        for (y, expected) in [
            (5.0, Some(id)),
            (50.0, Some(id)),
            (70.0, None),
            (300.0, None),
        ] {
            let result = mouse_event(
                &pane,
                &mut state,
                true,
                press(mouse::Button::Right),
                at(45.0, y),
            );
            let Some((Some(ViewEvent::ContextMenu { block, .. }), true)) = result else {
                panic!("y {y}: {result:?}");
            };
            assert_eq!(block, expected, "y {y}");
        }
        // Not on the alternate screen.
        blocks::tests::feed_session(&pane, "\x1b[?1049h");
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Right),
            at(45.0, 5.0),
        );
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::ContextMenu { block: None, .. }), true))
            ),
            "{result:?}"
        );
    }

    #[test]
    fn panes_without_blocks_behave_as_before() {
        let pane = pane_with("text\r\nmore\r\n");
        let mut state = state();
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(3.0, 5.0),
        );
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Right),
            at(3.0, 5.0),
        );
        assert!(matches!(
            result,
            Some((Some(ViewEvent::ContextMenu { block: None, .. }), true))
        ));
        assert!(blocks::lock(pane.blocks())
            .plan_for(&pane.term.lock(), None, None)
            .is_empty());
    }

    #[test]
    fn durations_are_only_drawn_on_empty_cells() {
        use alacritty_terminal::term::cell::Cell;
        let mut cell = Cell::default();
        assert!(cell_is_empty(&cell));
        cell.c = 'x';
        assert!(!cell_is_empty(&cell));
        cell.c = ' ';
        cell.flags.insert(Flags::INVERSE);
        assert!(!cell_is_empty(&cell), "an inverse space is a visible block");
        let cell = Cell {
            bg: alacritty_terminal::vte::ansi::Color::Indexed(4),
            ..Cell::default()
        };
        assert!(!cell_is_empty(&cell), "a coloured background is content");
    }

    #[test]
    fn shift_gives_the_mouse_back_to_the_terminal() {
        let pane = pane_with("\x1b[?1002h\x1b[?1006h");
        let mut state = state();
        state.shift = true;
        let cursor = at(45.0, 61.0);
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Left), cursor);
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
            ),
            "{result:?}"
        );
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Right), cursor);
        assert!(
            matches!(result, Some((Some(ViewEvent::ContextMenu { .. }), true))),
            "Shift+right click: menu"
        );
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Middle),
            cursor,
        );
        assert!(matches!(
            result,
            Some((Some(ViewEvent::PastePrimary), true))
        ));
        // Motion is not reported either.
        assert!(written(mouse_event(
            &pane,
            &mut state,
            true,
            moved(at(95.0, 5.0)),
            at(95.0, 5.0)
        ))
        .is_none());
    }

    #[test]
    fn a_selection_started_with_shift_stays_one_when_shift_is_let_go() {
        let pane = pane_with("\x1b[?1003h\x1b[?1006h");
        let mut state = state();
        state.shift = true;
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            press(mouse::Button::Left),
            at(45.0, 61.0),
        );
        assert!(matches!(
            result,
            Some((Some(ViewEvent::Select(Selecting::Start { .. })), true))
        ));
        // Shift goes before the button: the drag still selects and nothing reaches the program.
        state.shift = false;
        let result = mouse_event(&pane, &mut state, true, moved(at(95.0, 5.0)), at(95.0, 5.0));
        assert!(
            matches!(
                result,
                Some((Some(ViewEvent::Select(Selecting::Update { .. })), _))
            ),
            "{result:?}"
        );
        let result = mouse_event(
            &pane,
            &mut state,
            true,
            release(mouse::Button::Left),
            at(95.0, 5.0),
        );
        assert!(
            matches!(result, Some((Some(ViewEvent::Select(Selecting::End)), _))),
            "{result:?}"
        );
        // After the release the program has the mouse again.
        assert!(written(mouse_event(
            &pane,
            &mut state,
            true,
            moved(at(45.0, 61.0)),
            at(45.0, 61.0)
        ))
        .is_some());
    }

    #[test]
    fn a_pane_that_ended_or_is_scrolled_back_keeps_its_mouse() {
        let pane = pane_with("\x1b[?1000h\x1b[?1006h");
        let cursor = at(45.0, 61.0);
        // The process is gone: the stale mode must not swallow the clicks.
        let mut state = state();
        let result = mouse_event(&pane, &mut state, false, press(mouse::Button::Left), cursor);
        assert!(
            matches!(result, Some((Some(ViewEvent::Select(_)), _))),
            "{result:?}"
        );
        // Scrolled back into the history: what the pointer shows is not the program's screen.
        let history = "line\r\n".repeat(60);
        let pane = pane_with(&format!("{history}\x1b[?1000h\x1b[?1006h"));
        pane.term
            .lock()
            .scroll_display(alacritty_terminal::grid::Scroll::Delta(5));
        let mut state = self::state();
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Left), cursor);
        assert!(
            matches!(result, Some((Some(ViewEvent::Select(_)), _))),
            "{result:?}"
        );
    }

    #[test]
    fn drag_motion_is_reported_once_per_cell_inside_the_grid() {
        let pane = pane_with("\x1b[?1002h\x1b[?1006h");
        let mut state = state();
        let start = at(5.0, 5.0);
        let _ = mouse_event(&pane, &mut state, true, press(mouse::Button::Left), start);
        // Same cell: nothing.
        let same = at(7.0, 15.0);
        assert!(written(mouse_event(&pane, &mut state, true, moved(same), same)).is_none());
        // Next cell: button 0 + 32.
        let next = at(15.0, 5.0);
        assert_eq!(
            written(mouse_event(&pane, &mut state, true, moved(next), next)),
            Some(b"\x1b[<32;2;1M".to_vec())
        );
        assert!(written(mouse_event(&pane, &mut state, true, moved(next), next)).is_none());
        // Outside the grid (the strip below it, left of the canvas): never reported.
        for outside in [at(10.0, 482.0), at(-20.0, 10.0), at(900.0, 10.0)] {
            assert!(written(mouse_event(
                &pane,
                &mut state,
                true,
                moved(outside),
                outside
            ))
            .is_none());
        }
        // The release is reported wherever the pointer is, clamped to the grid.
        let away = at(-20.0, 700.0);
        let result = mouse_event(&pane, &mut state, true, release(mouse::Button::Left), away);
        assert_eq!(written(result), Some(b"\x1b[<0;1;24m".to_vec()));
        // Without a button, 1002 reports no motion.
        assert!(written(mouse_event(&pane, &mut state, true, moved(next), next)).is_none());
    }

    #[test]
    fn plain_motion_only_with_1003() {
        let pane = pane_with("\x1b[?1003h\x1b[?1006h");
        let mut state = state();
        let cursor = at(25.0, 45.0);
        assert_eq!(
            written(mouse_event(&pane, &mut state, true, moved(cursor), cursor)),
            Some(b"\x1b[<35;3;3M".to_vec())
        );
        assert!(written(mouse_event(&pane, &mut state, true, moved(cursor), cursor)).is_none());
        // A second button chord: the first held button names the drag.
        let _ = mouse_event(&pane, &mut state, true, press(mouse::Button::Right), cursor);
        let next = at(35.0, 45.0);
        assert_eq!(
            written(mouse_event(&pane, &mut state, true, moved(next), next)),
            Some(b"\x1b[<34;4;3M".to_vec())
        );
        let click_only = pane_with("\x1b[?1000h\x1b[?1006h");
        let mut state = self::state();
        assert!(written(mouse_event(
            &click_only,
            &mut state,
            true,
            moved(cursor),
            cursor
        ))
        .is_none());
    }

    #[test]
    fn modifiers_are_part_of_the_report() {
        let pane = pane_with("\x1b[?1000h\x1b[?1006h");
        let mut state = state();
        state.ctrl = true;
        state.alt = true;
        let cursor = at(5.0, 5.0);
        let result = mouse_event(&pane, &mut state, true, press(mouse::Button::Left), cursor);
        assert_eq!(written(result), Some(b"\x1b[<24;1;1M".to_vec()));
    }

    #[test]
    fn sideways_scrolling_is_reported_only_to_a_program_that_owns_the_mouse() {
        let side = |x: f32, y: f32| mouse::Event::WheelScrolled {
            delta: ScrollDelta::Lines { x, y },
        };
        let cursor = at(45.0, 61.0);
        let pane = pane_with("\x1b[?1000h\x1b[?1006h");
        let mut state = state();
        // Positive x moves the content right: scrolling left (button 6).
        let result = mouse_event(&pane, &mut state, true, side(1.0, 0.0), cursor);
        assert_eq!(written(result), Some(b"\x1b[<66;5;4M".to_vec()));
        let result = mouse_event(&pane, &mut state, true, side(-2.0, 0.0), cursor);
        assert_eq!(written(result), Some(b"\x1b[<67;5;4M".repeat(2)));
        // Diagonal (a touchpad): both directions.
        let result = mouse_event(&pane, &mut state, true, side(1.0, 1.0), cursor);
        let mut both = b"\x1b[<64;5;4M".repeat(3);
        both.extend_from_slice(b"\x1b[<66;5;4M");
        assert_eq!(written(result), Some(both));
        // Half a notch waits for the other half.
        assert!(mouse_event(&pane, &mut state, true, side(0.5, 0.0), cursor).is_none());
        let result = mouse_event(&pane, &mut state, true, side(0.5, 0.0), cursor);
        assert_eq!(written(result), Some(b"\x1b[<66;5;4M".to_vec()));
        // Without a mouse mode, or with Shift, sideways scrolling does nothing.
        let mut state = self::state();
        let plain = pane_with("");
        assert!(mouse_event(&plain, &mut state, true, side(1.0, 0.0), cursor).is_none());
        let mut state = self::state();
        state.shift = true;
        assert!(mouse_event(&pane, &mut state, true, side(1.0, 0.0), cursor).is_none());
    }

    #[test]
    fn wheel_goes_to_the_program_with_modifiers_and_shift_scrolls() {
        let wheel = |y: f32| mouse::Event::WheelScrolled {
            delta: ScrollDelta::Lines { x: 0.0, y },
        };
        let cursor = at(45.0, 61.0);
        let pane = pane_with("\x1b[?1000h\x1b[?1006h");
        let mut state = state();
        let result = mouse_event(&pane, &mut state, true, wheel(1.0), cursor);
        assert_eq!(
            written(result),
            Some(b"\x1b[<64;5;4M".repeat(3)),
            "three lines per notch"
        );
        let result = mouse_event(&pane, &mut state, true, wheel(-1.0), cursor);
        assert_eq!(written(result), Some(b"\x1b[<65;5;4M".repeat(3)));
        // Shift: the history scrolls.
        state.shift = true;
        let result = mouse_event(&pane, &mut state, true, wheel(1.0), cursor);
        assert!(
            matches!(result, Some((Some(ViewEvent::Scroll(3)), true))),
            "{result:?}"
        );
        // No mouse mode: history; on the alternate screen with alternate scroll: arrow keys.
        let mut state = self::state();
        let plain = pane_with("");
        let result = mouse_event(&plain, &mut state, true, wheel(1.0), cursor);
        assert!(matches!(result, Some((Some(ViewEvent::Scroll(3)), true))));
        let alt = pane_with("\x1b[?1049h\x1b[?1007h");
        let result = mouse_event(&alt, &mut state, true, wheel(-1.0), cursor);
        assert_eq!(written(result), Some(b"\x1b[B".repeat(3)));
        // Mouse mode wins over alternate scroll.
        let both = pane_with("\x1b[?1049h\x1b[?1007h\x1b[?1000h");
        let result = mouse_event(&both, &mut state, true, wheel(1.0), cursor);
        assert_eq!(
            written(result),
            Some([0x1b, b'[', b'M', 96, 37, 36].repeat(3))
        );
    }

    /// A card of plugin `alarms` for `web01.example.com` with `buttons` buttons (and `lines`
    /// lines).
    fn host_card(buttons: usize, lines: usize) -> (String, Vec<crate::plugin::extend::ShownCard>) {
        use crate::plugin::extend::{Card, CardButton, ShownCard};
        let card = Card {
            title: "db".into(),
            lines: (0..lines).map(|i| format!("disk {i}")).collect(),
            tone: crate::plugin::display::Tone::Warning,
            color: None,
            actions: (0..buttons)
                .map(|i| CardButton {
                    id: format!("b{i}"),
                    label: format!("Go {i}"),
                    style: crate::plugin::ui::ButtonStyle::Secondary,
                    look: crate::plugin::ui::Look::default(),
                })
                .collect(),
        };
        let shown = ShownCard {
            plugin: "Alarms".into(),
            name: "alarms".into(),
            card,
        };
        ("web01.example.com".into(), vec![shown])
    }

    /// Runs `f` with a view of `session` that watches host names and shows `cards`.
    fn with_cards<R>(
        session: &Session,
        cards: (String, Vec<crate::plugin::extend::ShownCard>),
        f: impl FnOnce(&TerminalView) -> R,
    ) -> R {
        let cache = Cache::new();
        let origin = std::cell::Cell::new(None);
        let view = TerminalView {
            pane: 1,
            term: &session.term,
            cache: &cache,
            metrics: metrics(),
            focused: true,
            cursor_visible: true,
            highlight: Highlight::NONE,
            excluded: false,
            running: true,
            blocks: session.blocks(),
            images: session.images(),
            bookmarks: None,
            palette: colors::palette(),
            prompt: None,
            live_pattern: "",
            live: false,
            origin: &origin,
            putty: false,
            host_links: false,
            link_modifier: Default::default(),
            dim: 0.0,
            stamps: None,
            flash: false,
            follow_focus: false,
            pane_zoom: false,
            selected_block: None,
            ligatures: false,
            loghl: None,
            ioc_marks: None,
            present: None,
            time_hover: false,
            host_watch: true,
            host_cards: Some(cards),
        };
        f(&view)
    }

    /// What `view` does with a mouse event at `cursor`: the message and whether it captured.
    fn card_mouse(
        view: &TerminalView,
        state: &mut ViewState,
        event: mouse::Event,
        cursor: mouse::Cursor,
    ) -> Option<(Option<ViewEvent>, bool)> {
        let action = view.update(state, &Event::Mouse(event), BOUNDS, cursor)?;
        let (message, _, status) = action.into_inner();
        Some((message, status == iced::event::Status::Captured))
    }

    /// A point of the canvas as a cursor of the window.
    fn cursor_at(point: Point) -> mouse::Cursor {
        at(point.x, point.y)
    }

    #[test]
    fn cards_never_cover_their_host_name_and_a_click_on_it_stays_the_terminals() {
        // The name in the last row (the prompt's case) and in the first.
        let mut output = "\r\n".repeat(23);
        output.push_str("$ ssh web01.example.com");
        for (output, row) in [(output.as_str(), 23.0), ("ping web01.example.com\r\n", 0.0)] {
            let pane = pane_with(output);
            let mut state = state();
            let column = if row == 0.0 { 6.0 } else { 8.0 };
            let on_name = at(column * 10.0 + 5.0, row * 20.0 + 10.0);
            with_cards(&pane, host_card(2, 2), |view| {
                let hover = card_mouse(view, &mut state, moved(on_name), on_name);
                assert!(
                    matches!(hover, Some((Some(ViewEvent::HostHover(Some(_))), _))),
                    "{hover:?}"
                );
                let layout = view.card_layout(&state, BOUNDS.size()).expect("shown");
                let name = Rectangle::new(
                    Point::new(column * 10.0 - 10.0, row * 20.0),
                    Size::new(170.0, 20.0),
                );
                assert!(
                    layout.bounds.y >= name.y + name.height
                        || layout.bounds.y + layout.bounds.height <= name.y,
                    "{:?} over {name:?}",
                    layout.bounds
                );
                assert!(layout.bounds.y >= 0.0);
                assert!(layout.bounds.y + layout.bounds.height <= BOUNDS.height);
                // A press on the name: the terminal's (a selection), not the card's.
                let pressed = card_mouse(view, &mut state, press(mouse::Button::Left), on_name);
                assert!(
                    matches!(pressed, Some((Some(ViewEvent::Select(_)), _))),
                    "{pressed:?}"
                );
            });
        }
    }

    #[test]
    fn a_card_button_takes_a_press_only_after_the_pointer_moved_onto_the_drawn_card() {
        let pane = pane_with("ping web01.example.com\r\n");
        let on_name = at(65.0, 10.0);
        let mut state = state();
        with_cards(&pane, host_card(2, 1), |view| {
            card_mouse(view, &mut state, moved(on_name), on_name);
            let layout = view.card_layout(&state, BOUNDS.size()).expect("shown");
            let button = cursor_at(layout.buttons[0].bounds.center());
            // The card was not there at the last move (it came with the host name): a press on
            // its button where the pointer rests is no `card_action`, and is not passed on.
            assert!(matches!(
                card_mouse(view, &mut state, press(mouse::Button::Left), button),
                Some((None, true))
            ));
            // One move straight onto the button: the card was not yet there at the move before.
            card_mouse(view, &mut state, moved(button), button);
            assert!(matches!(
                card_mouse(view, &mut state, press(mouse::Button::Left), button),
                Some((None, true))
            ));
            // A move on the card that was drawn there: now the button counts.
            card_mouse(view, &mut state, moved(button), button);
            let pressed = card_mouse(view, &mut state, press(mouse::Button::Left), button);
            let Some((
                Some(ViewEvent::CardAction {
                    plugin,
                    action,
                    host,
                }),
                true,
            )) = pressed
            else {
                panic!("{pressed:?}");
            };
            assert_eq!(
                (plugin.as_str(), action.as_str(), host.as_str()),
                ("alarms", "b0", "web01.example.com")
            );
            // Beside the buttons on the card: nothing (no selection starts under it).
            let beside = cursor_at(Point::new(
                layout.bounds.x + layout.bounds.width - 2.0,
                layout.bounds.y + 2.0,
            ));
            card_mouse(view, &mut state, moved(beside), beside);
            assert!(matches!(
                card_mouse(view, &mut state, press(mouse::Button::Left), beside),
                Some((None, true))
            ));
        });
        // The plugin changes the card under the armed pointer (the same size, another id on
        // the button there): its buttons wait for a move.
        let layout = with_cards(&pane, host_card(2, 1), |view| {
            view.card_layout(&state, BOUNDS.size()).expect("shown")
        });
        let button = cursor_at(layout.buttons[1].bounds.center());
        with_cards(&pane, host_card(2, 1), |view| {
            card_mouse(view, &mut state, moved(button), button);
            assert!(state.card_armed);
        });
        let mut changed = host_card(2, 1);
        changed.1[0].card.actions[1].id = "other".into();
        with_cards(&pane, changed, |view| {
            let now = view.card_layout(&state, BOUNDS.size()).expect("shown");
            assert_eq!(now.bounds, layout.bounds);
            assert!(matches!(
                card_mouse(view, &mut state, press(mouse::Button::Left), button),
                Some((None, true))
            ));
            card_mouse(view, &mut state, moved(button), button);
            card_mouse(view, &mut state, moved(button), button);
            let pressed = card_mouse(view, &mut state, press(mouse::Button::Left), button);
            assert!(
                matches!(&pressed, Some((Some(ViewEvent::CardAction { action, .. }), true)) if action == "other"),
                "{pressed:?}"
            );
        });
    }

    #[test]
    fn cards_stay_on_the_way_from_the_name_and_go_elsewhere() {
        let pane = pane_with("ping web01.example.com\r\n");
        let on_name = at(65.0, 10.0);
        let mut state = state();
        with_cards(&pane, host_card(1, 0), |view| {
            card_mouse(view, &mut state, moved(on_name), on_name);
            let layout = view.card_layout(&state, BOUNDS.size()).expect("shown");
            // Between the name and the card (an empty row): the card stays.
            let between = cursor_at(Point::new(65.0, layout.bounds.y - 1.0));
            let result = card_mouse(view, &mut state, moved(between), between);
            assert!(
                !matches!(result, Some((Some(ViewEvent::HostHover(_)), _))),
                "{result:?}"
            );
            assert_eq!(view.card_layout(&state, BOUNDS.size()), Some(layout));
            // Far away: the name is no longer under the pointer.
            let away = at(400.0, 300.0);
            let result = card_mouse(view, &mut state, moved(away), away);
            assert!(
                matches!(result, Some((Some(ViewEvent::HostHover(None)), _))),
                "{result:?}"
            );
            assert!(view.card_layout(&state, BOUNDS.size()).is_none());
        });
    }

    #[test]
    fn cards_go_with_a_name_that_output_takes_away() {
        let pane = pane_with("ping web01.example.com\r\n");
        let on_name = at(65.0, 10.0);
        let mut state = state();
        with_cards(&pane, host_card(1, 0), |view| {
            card_mouse(view, &mut state, moved(on_name), on_name);
            assert!(view.card_layout(&state, BOUNDS.size()).is_some());
            let mut parser: Processor<StdSyncHandler> = Processor::new();
            parser.advance(&mut *pane.term.lock(), b"\x1b[2J\x1b[Hdone\r\n");
            let redraw = Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ));
            let result = view
                .update(&mut state, &redraw, BOUNDS, on_name)
                .map(|action| action.into_inner().0);
            assert!(
                matches!(result, Some(Some(ViewEvent::HostHover(None)))),
                "{result:?}"
            );
            assert!(view.card_layout(&state, BOUNDS.size()).is_none());
        });
    }
}
