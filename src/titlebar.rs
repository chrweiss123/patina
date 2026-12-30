// SPDX-License-Identifier: GPL-3.0-or-later
//! Header bar with tabs and window controls (client-side decorations).
//!
//! This module only draws and reports events as [`Event`]; the application
//! performs the state changes (tabs, window). Colours, radii and sizes come
//! from `theme` (design draft 1: floating tabs, soft icon buttons, round
//! window buttons).

use crate::anim;
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::icons::{glyph_canvas, Glyph};
use crate::keymap::{Action, Keymap};
use crate::meter;
use crate::notify::TabMark;
use crate::present_view::{text, text_input};
use crate::theme::{self, dim, ButtonKind};
use crate::tip;
use iced::mouse::Interaction;
use iced::mouse::ScrollDelta;
use iced::widget::canvas::{Cache, Canvas, Geometry, LineCap, LineJoin, Path, Program, Stroke};
use iced::widget::scrollable::{self, AbsoluteOffset, Scrollbar};
use iced::widget::{button, container, float, mouse_area, responsive, row, stack, Space};
use iced::window::Direction;
use iced::{
    Background, Border, Color, Element, Length, Padding, Point, Rectangle, Renderer, Size, Theme,
};

/// Identifier of a tab; stays the same when tabs are reordered.
pub type TabId = u64;

/// Buttons on the right: search, broadcast, settings and the three window buttons (the
/// presentation mode button comes where there is room, see `presentation_space`).
const HEADER_BUTTONS: f32 = 3.0;
const WINDOW_BUTTONS: f32 = 3.0;

/// Width of the controls on the right with the broadcast button in its
/// narrow form: three header buttons, the divider with its margins and the
/// three window buttons, with the gaps between all seven elements.
fn controls_width() -> f32 {
    // Without the broadcast button (its module is off): one button and one gap less.
    let missing = if broadcast_button_on() { 0.0 } else { 1.0 };
    (HEADER_BUTTONS - missing) * dim::header_button()
        + (dim::border_width() + 2.0 * dim::bar_divider_margin())
        + WINDOW_BUTTONS * dim::window_button()
        + (6.0 - missing) * dim::bar_gap()
}

thread_local! {
    static PRESENTATION_BUTTON: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static BROADCAST_BUTTON: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Tells the header whether the `broadcast` module is on (its button, its pill and their room).
pub fn set_broadcast_button(on: bool) {
    BROADCAST_BUTTON.with(|b| b.set(on));
}

fn broadcast_button_on() -> bool {
    BROADCAST_BUTTON.with(std::cell::Cell::get)
}

/// Tells the header whether the `presentation` module is on (its button, and the room for it).
/// The window is drawn on one thread; a module that is off has no button.
pub fn set_presentation_button(on: bool) {
    PRESENTATION_BUTTON.with(|b| b.set(on));
}

/// The width the presentation mode button takes (with its gap) in a window `window_width`
/// wide: 0 where it would take the room of the one tab the smallest window keeps (there the
/// search button's place shows it while the mode is on, see `view`).
pub fn presentation_space(window_width: f32) -> f32 {
    if !PRESENTATION_BUTTON.with(std::cell::Cell::get) {
        return 0.0;
    }
    let width = dim::header_button() + dim::bar_gap();
    if window_width - chrome_width() - dim::tab_min_width() >= width {
        width
    } else {
        0.0
    }
}

/// What the wide broadcast button needs beyond the narrow one. The tab strip
/// always leaves this room, so the button can grow without pushing the tabs
/// into the window buttons.
fn broadcast_extra() -> f32 {
    if broadcast_button_on() {
        dim::broadcast_wide() - dim::header_button()
    } else {
        0.0
    }
}

/// Space in the header bar besides the tab strip: padding, logo, the controls
/// on the right (with room for the wide broadcast button), the gaps between
/// them and the fixed "+" button. The tab row `[strip, +, filler]` has two
/// gaps, and the flex layout reserves both.
fn chrome_width() -> f32 {
    dim::bar_pad_left()
        + dim::bar_pad_right()
        + dim::logo()
        + 2.0 * dim::bar_gap()
        + dim::tabs_inset()
        + dim::new_tab_button()
        + dim::new_tab_menu_button()
        + 2.0 * dim::tab_gap()
        + controls_width()
        + broadcast_extra()
}

/// Room the meter may take in a window `window_width` wide: what the header leaves besides
/// its fixed parts, two tabs at their smallest and the gap before the meter.
pub fn meter_room(window_width: f32) -> f32 {
    window_width
        - chrome_width()
        - presentation_space(window_width)
        - 2.0 * dim::tab_min_width()
        - dim::tab_gap()
        - dim::bar_gap()
}

/// The meter items that fit into a window `window_width` wide (from the start of the order).
pub fn meter_items(items: &[meter::Item], window_width: f32) -> &[meter::Item] {
    &items[..meter::view::fit(items, meter_room(window_width))]
}

/// The width the meter takes in the header (with the gap before it), 0 without one.
pub fn meter_space(items: &[meter::Item], window_width: f32) -> f32 {
    let width = meter::view::width(meter_items(items, window_width));
    if width > 0.0 {
        width + dim::bar_gap()
    } else {
        0.0
    }
}

/// How many of the plugins' header elements fit beside the `taken` room (in their order), and
/// the width they take with their gaps; each takes the room of a pill with its icon.
pub fn items_space(
    items: &[crate::plugin_app::view::BarView],
    window_width: f32,
    taken: f32,
) -> (usize, f32) {
    let padding = theme::pill_padding();
    let mut width = 0.0;
    for (count, item) in items.iter().enumerate() {
        let own = padding.left
            + padding.right
            + dim::bar_gap()
            + match item.tree {
                Some(_) => crate::plugin_app::view::item_size().width,
                None => text_width(&item.text, dim::font_caption()),
            };
        if meter_room(window_width) - taken - width < own {
            return (count, width);
        }
        width += own;
    }
    (items.len(), width)
}

/// The width a header pill showing `label` takes (with the gap before it) beside the `taken`
/// room; 0 when it would take the room of the last two tabs.
fn pill_space(label: &str, window_width: f32, taken: f32) -> f32 {
    let padding = theme::pill_padding();
    let width =
        text_width(label, dim::font_caption()) + padding.left + padding.right + dim::bar_gap();
    if meter_room(window_width) - taken >= width {
        width
    } else {
        0.0
    }
}

/// Side of the square top corner zones. They lie above the header bar's
/// window buttons (which are centred vertically), so a click on a button
/// never starts a resize.
fn top_corner() -> f32 {
    (dim::header_height() - dim::window_button()) / 2.0
}

/// Where the menu of profiles opens: below the "+" button (window coordinates).
pub fn profile_menu_origin(strip: &StripLayout) -> iced::Point {
    let x = strip_origin() + strip.viewport + dim::tab_gap();
    iced::Point::new(x, dim::header_height() - dim::space_xs())
}

/// The right edge of the slot before the settings button, where the broadcast button ends (or the
/// presentation button, while the broadcast module is off).
fn broadcast_right(window_width: f32) -> f32 {
    window_width
        - dim::bar_pad_right()
        - WINDOW_BUTTONS * dim::window_button()
        - (dim::border_width() + 2.0 * dim::bar_divider_margin())
        - dim::header_button()
        - 5.0 * dim::bar_gap()
}

/// Where the broadcast menu opens (window coordinates): below the left edge of the broadcast
/// button in a window `window_width` wide (`wide`: the button shows the broadcast's pill), as
/// `view` lays out the controls at the right.
pub fn broadcast_anchor(window_width: f32, wide: bool) -> iced::Point {
    let right = broadcast_right(window_width);
    let width = if wide {
        dim::broadcast_wide()
    } else {
        dim::header_button()
    };
    iced::Point::new(
        (right - width).max(0.0),
        dim::header_height() - dim::space_xs(),
    )
}

/// Where the presentation mode menu opens (window coordinates): below the left edge of its
/// button, which stands left of the broadcast button (`wide`: that shows the broadcast's pill).
pub fn presentation_anchor(window_width: f32, wide: bool) -> iced::Point {
    if !broadcast_button_on() {
        let anchor = broadcast_anchor(window_width, false);
        return iced::Point::new(
            (broadcast_right(window_width) - dim::header_button()).max(0.0),
            anchor.y,
        );
    }
    let broadcast = broadcast_anchor(window_width, wide);
    iced::Point::new(
        (broadcast.x - dim::bar_gap() - dim::header_button()).max(0.0),
        broadcast.y,
    )
}

/// Identifier of the scrollable tab strip of the window `window` (each window has its own: a
/// scroll operation reaches every window).
fn strip_id(window: u64) -> iced::widget::Id {
    iced::widget::Id::from(format!("tab-strip-{window}"))
}

/// Brand colours of the logo mark (they do not change with the colour scheme).
const LOGO_TILE: Color = Color::from_rgb(
    0x2a as f32 / 255.0,
    0x1f as f32 / 255.0,
    0x1a as f32 / 255.0,
);
const LOGO_PROMPT: Color = Color::from_rgb(
    0x6f as f32 / 255.0,
    0xbf as f32 / 255.0,
    0xaa as f32 / 255.0,
);
const LOGO_DOT: Color = Color::from_rgb(
    0x4f as f32 / 255.0,
    0xa2 as f32 / 255.0,
    0x8e as f32 / 255.0,
);
const LOGO_CURSOR: Color = Color::from_rgb(
    0xb8 as f32 / 255.0,
    0x73 as f32 / 255.0,
    0x33 as f32 / 255.0,
);

/// What the header bar reports.
#[derive(Clone, Debug)]
pub enum Event {
    /// Tab clicked (also the start of a drag).
    SelectTab(TabId),
    /// The button was let go over a tab (the end of a click or a drag).
    TabRelease,
    CloseTab(TabId),
    /// Pointer enters a tab or leaves all of them.
    HoverTab(Option<TabId>),
    /// Double click on a tab: rename it.
    RenameTab(TabId),
    /// Right click on a tab: its menu.
    TabMenu(TabId),
    /// The text of the tab's rename field changed.
    RenameInput(String),
    /// Enter in the tab's rename field.
    RenameCommit,
    NewTab,
    /// The arrow beside "+" (or a right click on it): choose the profile of the new tab.
    NewTabMenu,
    /// The magnifier button: open the search bar in the focused pane.
    OpenSearch,
    /// The gear button: open the settings dialog.
    OpenSettings,
    /// The broadcast button: switch broadcast for the active tab (or its group).
    ToggleBroadcast,
    /// The presentation mode button: switch the mode on or off.
    TogglePresentation,
    /// Right click on the presentation mode button: the menu of what is masked.
    PresentationMenu,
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
    /// The performance meter: open or close its detail card.
    OpenMeter,
    /// The automatic pill: pause or resume automatic rules.
    AutomaticPause,
    /// The tunnels pill: open the list of SSH tunnels.
    OpenTunnels,
    /// An item of a plugin in the bar: the plugin, and the command a button runs.
    PluginItem {
        plugin: String,
        command: Option<String>,
    },
    /// What the user did in the view of a plugin item in the bar.
    PluginUi {
        key: crate::plugin_app::view::TreeKey,
        msg: crate::plugin_app::view::UiMsg,
    },
}

/// A tab as the bar shows it.
pub struct TabLabel {
    pub id: TabId,
    pub title: String,
    /// The tab contains a live pane.
    pub live: bool,
    /// The tab belongs to a host group (broadcast spans the group's tabs).
    pub grouped: bool,
    /// Panes of the tab take part in a broadcast (which may span tabs and windows): how many
    /// of them receive the input. `None`: none takes part.
    pub broadcast: Option<usize>,
    /// How much the tab counts as hovered (0..1): 1 or 0 at rest, between while it fades.
    pub hover: f32,
    /// How much the tab counts as the active one (0..1), likewise.
    pub select: f32,
    /// A long command finished here while the tab was in the background.
    pub finished: Option<TabMark>,
    /// Pinned: narrow, at the left, only the status dot and the name.
    pub pinned: bool,
    /// Drawn this far (pixels) right of its slot: the lifted tab under the pointer, or a tab
    /// still sliding into its new slot. 0 at rest.
    pub shift: f32,
    /// The tab is lifted out of the strip (dragged): its slot shows the insert mark.
    pub lifted: bool,
    /// The colour the user marked the tab with.
    pub color: Option<crate::session_state::TabColor>,
    /// Closing the tab asks first: a lock beside the name.
    pub protected: bool,
    /// What its programs report about their progress (extra "Progress in the tab").
    pub progress: Option<crate::progress::Progress>,
    /// The bell rang here while the tab was in the background (extra "Visual bell").
    pub bell: bool,
}

/// The inline field while a tab is renamed.
pub struct TabRename<'a> {
    pub tab: TabId,
    pub id: &'a iced::widget::Id,
    pub value: &'a str,
}

/// The colour of a tab's status dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStatus {
    /// Verdigris: an ordinary tab.
    Normal,
    /// Copper: the tab belongs to a broadcast group or broadcasts.
    Broadcast,
    /// Red: the tab contains a live pane.
    Live,
}

impl TabLabel {
    /// Live wins over broadcast, broadcast over normal: the warning that a tab
    /// holds production hosts must never be hidden by the broadcast colour
    /// (the active tab's copper border still shows broadcast).
    pub fn status(&self) -> TabStatus {
        if self.live {
            TabStatus::Live
        } else if self.grouped || self.broadcast.is_some() {
            TabStatus::Broadcast
        } else {
            TabStatus::Normal
        }
    }
}

/// Broadcast state of the active tab for the header button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BroadcastInfo {
    /// Panes that receive the input.
    pub targets: usize,
    /// Panes in the broadcast scope (including excluded ones).
    pub total: usize,
}

/// Everything the header bar needs to draw.
pub struct Bar<'a, 't> {
    /// The window (`WinKey`) the bar belongs to.
    pub window: u64,
    pub tabs: &'a [TabLabel],
    pub active: TabId,
    pub hovered: Option<TabId>,
    /// Tab currently pressed or moved with the mouse.
    pub dragging: Option<TabId>,
    pub window_width: f32,
    pub maximized: bool,
    /// Broadcast is on for the active tab: how many panes receive input.
    pub broadcast: Option<BroadcastInfo>,
    /// The focused pane's search bar is open.
    pub search_open: bool,
    /// A tab is being renamed.
    pub rename: Option<TabRename<'a>>,
    /// The shortcuts shown in the buttons' help.
    pub keymap: &'a Keymap,
    /// The performance meter, while it is switched on.
    pub meter: Option<BarMeter<'a>>,
    /// The top bar items of plugins (as many as there is room for).
    pub items: &'a [crate::plugin_app::view::BarView],
    /// The views of the plugin items that show a whole view.
    pub trees: &'t crate::plugin_app::view::Trees,
    /// Horizontal scroll offset of the tab strip (for the fades at its edges).
    pub strip_offset: f32,
    /// Automatic rules: `Some(paused)` while automatic is active (the pill), `None` otherwise.
    pub automatic: Option<bool>,
    /// The SSH tunnels, while there are any (the pill).
    pub tunnels: Option<TunnelPill>,
    /// Presentation mode is on (its button is filled).
    pub presenting: bool,
    /// The time the clock item shows ("14:05"), in the zone of the meter's clock.
    pub clock: &'a str,
    /// What stands in the right half of the bar, in the user's order (customise mode); an entry
    /// that is not here is not drawn.
    pub order: &'a [TopEntry],
}

/// One movable part of the head bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopEntry {
    Tunnels,
    Automatic,
    Search,
    Meter,
    Presentation,
    Broadcast,
    Clock,
    /// The plugin item at this index of `Bar::items`.
    Plugin(usize),
}

/// The SSH tunnels as the header pill shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TunnelPill {
    /// Tunnels that are active.
    pub active: usize,
    /// All tunnels (set up, and running ones no longer set up).
    pub total: usize,
    /// One failed, or may be broken (the network went away while it ran).
    pub alert: bool,
    /// One is starting or stopping.
    pub starting: bool,
}

/// The text of the tunnels pill.
fn tunnel_label(pill: &TunnelPill) -> String {
    fill(
        tr("Tunnels {count}"),
        &[("count", &pill.active.to_string())],
    )
}

/// The width the tunnels pill takes in the header (with the gap before it) beside the `taken`
/// room of meter, hint and automatic pill; 0 without tunnels or when it would take the room of
/// the last two tabs.
pub fn tunnel_space(pill: Option<&TunnelPill>, window_width: f32, taken: f32) -> f32 {
    let Some(pill) = pill else {
        return 0.0;
    };
    pill_space(&tunnel_label(pill), window_width, taken)
}

/// The tunnels pill: red while one failed, verdigris while one is active, copper while one is
/// starting, else neutral; a click opens the list of the tunnels.
fn tunnel_pill(pill: &TunnelPill) -> Element<'static, Event> {
    let kind = if pill.alert {
        theme::PillKind::Live
    } else if pill.active > 0 {
        theme::PillKind::Success
    } else if pill.starting {
        theme::PillKind::Copper
    } else {
        theme::PillKind::Neutral
    };
    let content = container(
        text(tunnel_label(pill))
            .size(dim::font_caption())
            .wrapping(text::Wrapping::None),
    )
    .padding(theme::pill_padding())
    .style(theme::pill_style(kind));
    let button = button(content)
        .padding(0)
        .on_press(Event::OpenTunnels)
        .style(theme::button_style_with_radius(
            ButtonKind::Ghost,
            dim::radius_pill(),
        ));
    tip::tip(button, tunnel_help(pill), tip::Position::Bottom)
}

/// The tooltip of the tunnels pill.
fn tunnel_help(pill: &TunnelPill) -> String {
    let template = if pill.total == 1 {
        tr("{active} of 1 SSH tunnel active – click for the list")
    } else {
        tr("{active} of {total} SSH tunnels active – click for the list")
    };
    fill(
        template,
        &[
            ("active", &pill.active.to_string()),
            ("total", &pill.total.to_string()),
        ],
    )
}

/// The performance meter as the header bar shows it.
pub struct BarMeter<'a> {
    pub readings: &'a meter::Readings,
    /// All chosen items; those that fit are shown.
    pub items: &'a [meter::Item],
    pub settings: &'a crate::config::MeterSettings,
    /// Its detail card is open.
    pub open: bool,
}

/// The text of the automatic pill: active or paused.
fn automatic_label(paused: bool) -> &'static str {
    if paused {
        tr("Automatic paused")
    } else {
        tr("Automatic active")
    }
}

/// The width the automatic pill takes in the header (with the gap before it) beside the
/// `taken` room of meter and hint; 0 while automatic is not active or when it would take the
/// room of the last two tabs.
pub fn automatic_space(automatic: Option<bool>, window_width: f32, taken: f32) -> f32 {
    let Some(paused) = automatic else {
        return 0.0;
    };
    pill_space(automatic_label(paused), window_width, taken)
}

/// The automatic pill: copper while automatic rules are active, neutral while paused; a click
/// pauses or resumes them.
fn automatic_pill(paused: bool, keymap: &Keymap) -> Element<'static, Event> {
    let kind = if paused {
        theme::PillKind::Neutral
    } else {
        theme::PillKind::Copper
    };
    let pill = container(
        text(automatic_label(paused))
            .size(dim::font_caption())
            .wrapping(text::Wrapping::None),
    )
    .padding(theme::pill_padding())
    .style(theme::pill_style(kind));
    let button = button(pill)
        .padding(0)
        .on_press(Event::AutomaticPause)
        .style(theme::button_style_with_radius(
            ButtonKind::Ghost,
            dim::radius_pill(),
        ));
    let help = if paused {
        tr("Click to resume automatic rules ({key})")
    } else {
        tr("Click to pause automatic rules ({key})")
    };
    let key = keymap.shortcut_label(Action::PauseAutomatic);
    let help = fill(help, &[("key", &key)]);
    tip::tip(button, help, tip::Position::Bottom)
}

/// Rough advance of a character in Inter, in em. Slightly generous, so a
/// title that "fits" by this estimate really does.
fn advance_em(c: char) -> f32 {
    match c {
        ' ' => 0.28,
        'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | '·' => 0.30,
        'I' => 0.34,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '/' | '-' | '"' | '*' => 0.42,
        'm' => 0.94,
        'w' => 0.82,
        'M' => 0.92,
        'W' => 1.0,
        '0'..='9' => 0.65,
        c if c.is_ascii_uppercase() => 0.72,
        c if c.is_ascii() => 0.61,
        // Anything else (accents, symbols, CJK): a full em is safe.
        _ => 1.0,
    }
}

/// Estimated width of `s` in the UI font at `size` px.
pub fn text_width(s: &str, size: f32) -> f32 {
    s.chars().map(advance_em).sum::<f32>() * size
}

/// Shortens a title to at most `max_width` px (by `text_width`) and appends
/// "…" if needed.
pub fn fit_title(title: &str, max_width: f32, size: f32) -> String {
    if text_width(title, size) <= max_width {
        return title.to_owned();
    }
    let room = max_width - text_width("…", size);
    let mut short = String::new();
    let mut used = 0.0;
    for c in title.chars() {
        used += advance_em(c) * size;
        if used > room {
            break;
        }
        short.push(c);
    }
    let kept = short.trim_end().len();
    short.truncate(kept);
    short.push('…');
    short
}

/// Geometry of the tab strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripLayout {
    /// Width of one unpinned tab.
    pub tab_width: f32,
    /// Width of one pinned tab (narrow: status dot and name).
    pub pinned_width: f32,
    /// Number of pinned tabs (they come first).
    pub pinned: usize,
    /// Visible width of the strip.
    pub viewport: f32,
    /// Total width of all tabs.
    pub content: f32,
}

/// Pinned tabs have a fixed narrow width; the others share the rest of the available
/// space evenly, between `TAB_MIN_WIDTH` and `TAB_MAX_WIDTH`; what does not fit scrolls.
/// `meter` is the room the performance meter takes ([`meter_space`]).
pub fn strip_layout(window_width: f32, tab_count: usize, pinned: usize, meter: f32) -> StripLayout {
    let tab_count = tab_count.max(1);
    let pinned = pinned.min(tab_count);
    let count = tab_count as f32;
    let gaps = (count - 1.0) * dim::tab_gap();
    let available =
        (window_width - chrome_width() - presentation_space(window_width) - meter).max(0.0);
    let pinned_width = dim::tab_pinned_width();
    let pinned_room = pinned as f32 * pinned_width;
    let others = (tab_count - pinned) as f32;
    let tab_width = if others > 0.0 {
        ((available - gaps - pinned_room) / others)
            .clamp(dim::tab_min_width(), dim::tab_max_width())
    } else {
        dim::tab_max_width()
    };
    let content = pinned_room + others * tab_width + gaps;
    StripLayout {
        tab_width,
        pinned_width,
        pinned,
        viewport: content.min(available),
        content,
    }
}

impl StripLayout {
    /// Whether tabs are hidden beyond the left and the right edge (the fades show it).
    pub fn fade_edges(&self, offset: f32) -> (bool, bool) {
        (offset > 0.5, offset < self.max_offset() - 0.5)
    }

    /// Largest useful scroll offset.
    fn max_offset(&self) -> f32 {
        (self.content - self.viewport).max(0.0)
    }

    /// Keeps an offset inside the scrollable range.
    pub fn clamp(&self, offset: f32) -> f32 {
        offset.clamp(0.0, self.max_offset())
    }

    /// Width of the tab at `index`.
    pub fn slot_width(&self, index: usize) -> f32 {
        if index < self.pinned {
            self.pinned_width
        } else {
            self.tab_width
        }
    }

    /// Left edge of the tab at `index` in strip coordinates.
    pub fn slot_left(&self, index: usize) -> f32 {
        let gap = dim::tab_gap();
        let pinned = index.min(self.pinned) as f32;
        let others = index.saturating_sub(self.pinned) as f32;
        pinned * (self.pinned_width + gap) + others * (self.tab_width + gap)
    }

    /// The smallest scroll from `offset` that shows the tab at `index` completely.
    pub fn ensure_visible(&self, offset: f32, index: usize) -> f32 {
        let left = self.slot_left(index);
        let right = left + self.slot_width(index);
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

/// Left edge of the tab strip in window coordinates (before scrolling).
fn strip_origin() -> f32 {
    dim::bar_pad_left() + dim::logo() + dim::bar_gap() + dim::tabs_inset()
}

/// A window x position in strip coordinates, with the strip scrolled by `scroll`.
pub fn strip_x(window_x: f32, scroll: f32) -> f32 {
    window_x - strip_origin() + scroll
}

/// Offset change for a wheel event: wheel down (negative `y`) scrolls right.
pub fn wheel_delta(delta: ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Lines { x, y } => -(x + y) * dim::wheel_step(),
        ScrollDelta::Pixels { x, y } => -(x + y),
    }
}

/// Task that scrolls the tab strip of the window `window` to `offset`.
pub fn scroll_strip<M: Send + 'static>(window: u64, offset: f32) -> iced::Task<M> {
    iced::widget::operation::scroll_to(
        strip_id(window),
        AbsoluteOffset {
            x: Some(offset),
            y: Some(0.0),
        },
    )
}

/// Width available for a tab's title: the tab minus its padding, the status
/// dot, the close slot and the gaps between them.
fn title_width(tab_width: f32) -> f32 {
    tab_width
        - dim::tab_padding_x()
        - dim::space_m()
        - dim::status_dot()
        - 2.0 * dim::space_m()
        - dim::tab_close_button()
}

/// Width available for a pinned tab's name: the tab minus its padding, the status dot and
/// the gap after it.
fn pinned_title_width(tab_width: f32) -> f32 {
    tab_width - dim::tab_padding_x() - dim::space_m() - dim::status_dot() - dim::space_m()
}

/// The logo mark, drawn as vectors in the design's 256-unit grid.
pub struct Logo {
    cache: Cache,
}

impl Logo {
    pub fn new() -> Self {
        Self {
            cache: Cache::new(),
        }
    }
}

impl<M> Program<M> for Logo {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let geometry = self.cache.draw(renderer, bounds.size(), |frame| {
            let k = bounds.width / 256.0;
            let p = |x: f32, y: f32| Point::new(x * k, y * k);
            let tile = Path::rounded_rectangle(
                p(8.0, 8.0),
                Size::new(240.0 * k, 240.0 * k),
                (56.0 * k).into(),
            );
            frame.fill(&tile, LOGO_TILE);
            frame.fill(&Path::circle(p(196.0, 54.0), 11.0 * k), LOGO_DOT);
            let chevron = Path::new(|b| {
                b.move_to(p(72.0, 92.0));
                b.line_to(p(116.0, 128.0));
                b.line_to(p(72.0, 164.0));
            });
            let stroke = Stroke::default()
                .with_width(22.0 * k)
                .with_color(LOGO_PROMPT)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);
            frame.stroke(&chevron, stroke);
            let cursor = Path::rounded_rectangle(
                p(132.0, 152.0),
                Size::new(60.0 * k, 20.0 * k),
                (4.0 * k).into(),
            );
            frame.fill(&cursor, LOGO_CURSOR);
        });
        vec![geometry]
    }
}

/// Square button with a drawn icon and its hover `help`; `radius` is half the size for round ones.
fn icon_button(
    glyph: Glyph,
    size: f32,
    kind: ButtonKind,
    radius: f32,
    color: Color,
    event: Event,
    help: impl Into<String>,
) -> Element<'static, Event> {
    let button = button(glyph_canvas(glyph, color, None, size, size))
        .padding(0)
        .width(size)
        .height(size)
        .on_press(event)
        .style(theme::button_style_with_radius(kind, radius));
    tip::tip(button, help, tip::Position::Bottom)
}

/// The presentation mode button: a plain icon button while the mode is off, filled in
/// verdigris while it is on (the indicator that the screen is masked). A click switches the
/// mode, a right click opens the menu of what is masked.
fn presentation_button(on: bool, keymap: &Keymap) -> Element<'static, Event> {
    let t = theme::tokens();
    let (kind, color, help) = if on {
        (
            ButtonKind::Primary,
            t.on_verdigris,
            crate::modules::mt("presentation", "toggle-help-on"),
        )
    } else {
        (
            ButtonKind::Ghost,
            t.text_tertiary,
            crate::modules::mt("presentation", "toggle-help-off"),
        )
    };
    let button = icon_button(
        Glyph::Eye,
        dim::header_button(),
        kind,
        dim::radius_button_large(),
        color,
        Event::TogglePresentation,
        tip::for_command(help, keymap, "presentation.toggle"),
    );
    mouse_area(button)
        .on_right_press(Event::PresentationMenu)
        .into()
}

/// The pill's text: "Broadcast · 5" when every member receives, else "Broadcast · 3 of 4"
/// (as the input bar's "Send to 5 panes" and "3 of 4 panes").
fn broadcast_label(info: BroadcastInfo) -> String {
    let n = info.targets.to_string();
    if info.targets >= info.total {
        crate::modules::mta("broadcast", "pill-all", &[("n", &n)])
    } else {
        crate::modules::mta(
            "broadcast",
            "pill-some",
            &[("n", &n), ("total", &info.total.to_string())],
        )
    }
}

/// The broadcast button (it opens the broadcast menu). Off: a plain icon button. On: a wide
/// copper pill "Broadcast · 3 of 4" (receiving panes of the members of the broadcast), or
/// "Broadcast · 4" when all of them receive.
fn broadcast_button(info: Option<BroadcastInfo>, keymap: &Keymap) -> Element<'static, Event> {
    let t = theme::tokens();
    let radius = dim::radius_button_large();
    let Some(info) = info else {
        return icon_button(
            Glyph::Broadcast,
            dim::header_button(),
            ButtonKind::Ghost,
            radius,
            t.text_tertiary,
            Event::ToggleBroadcast,
            tip::for_command(
                crate::modules::mt("broadcast", "cmd-broadcast-menu"),
                keymap,
                "broadcast.menu",
            ),
        );
    };
    let label = broadcast_label(info);
    let room = dim::broadcast_wide()
        - 2.0 * dim::broadcast_padding()
        - dim::broadcast_icon()
        - dim::space_m();
    // Semibold is a little wider than the estimate's regular weight.
    let label = fit_title(&label, room / 1.05, dim::font_ui());
    let content = row![
        glyph_canvas(
            Glyph::Broadcast,
            t.copper_text_strong,
            Some(dim::broadcast_icon()),
            dim::broadcast_icon(),
            dim::broadcast_icon()
        ),
        text(label)
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::space_m())
    .height(Length::Fill)
    .align_y(iced::Alignment::Center);
    button(content)
        .padding([0.0, dim::broadcast_padding()])
        .width(dim::broadcast_wide())
        .height(dim::header_button())
        .on_press(Event::ToggleBroadcast)
        .style(theme::button_style_with_radius(
            ButtonKind::SoftCopper,
            radius,
        ))
        .into()
}

fn status_dot(status: TabStatus) -> Element<'static, Event> {
    let t = theme::tokens();
    let color = match status {
        TabStatus::Normal => theme::hue_text(theme::PillKind::Success),
        TabStatus::Broadcast => t.copper_text,
        TabStatus::Live => t.live_text,
    };
    let size = dim::status_dot();
    container(Space::new())
        .width(size)
        .height(size)
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: (size / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The small mark in the close slot of a background tab where a long command ended:
/// a check in verdigris, a warning sign in red when it failed, a grey check when the exit
/// code is not known. A hover shows the close button instead; selecting the tab clears the
/// mark.
fn finished_mark(mark: TabMark, size: f32) -> Element<'static, Event> {
    let t = theme::tokens();
    let (glyph, color, icon) = match mark {
        TabMark::Success => (
            Glyph::Check,
            theme::hue_text(theme::PillKind::Success),
            dim::scaled(12.0),
        ),
        TabMark::Failure => (Glyph::Warning, t.live_text, dim::scaled(14.0)),
        TabMark::Ended => (Glyph::Check, t.text_tertiary, dim::scaled(12.0)),
        TabMark::Waiting => (Glyph::Prompt, t.copper, dim::scaled(13.0)),
    };
    glyph_canvas(glyph, color, Some(icon), size, size).into()
}

/// What decides the look of a tab's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TabState {
    /// 0..1: 1 while hovered (between 0 and 1 while fading).
    hover: f32,
    /// 0..1: 1 for the active tab.
    select: f32,
    /// The tab is being moved with the mouse.
    dragged: bool,
    broadcasting: bool,
}

/// Fill, border and shadow strength of a tab. The active tab has the card fill,
/// a line (copper with broadcast) and a shadow; a dragged or hovered one a
/// subtle fill. At rest (0 or 1) these are exactly the unanimated looks; in
/// between, the colours are blended.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TabLook {
    background: Option<Color>,
    border: Color,
    /// Strength of the shadow (0 = none).
    shadow: f32,
}

fn tab_look(t: &theme::Tokens, state: TabState) -> TabLook {
    let (rest_fill, rest_border) = if state.dragged {
        (t.fill_subtle, t.verdigris_border_soft)
    } else {
        (
            anim::mix(
                Color {
                    a: 0.0,
                    ..t.fill_subtle
                },
                t.fill_subtle,
                state.hover,
            ),
            Color::TRANSPARENT,
        )
    };
    let active_border = if state.broadcasting {
        t.copper_border_soft
    } else {
        t.line
    };
    let background = anim::mix(rest_fill, t.card, state.select);
    TabLook {
        background: (background.a > 0.0).then_some(background),
        border: anim::mix(rest_border, active_border, state.select),
        shadow: state.select.clamp(0.0, 1.0),
    }
}

fn tab_view(bar: &Bar<'_, '_>, tab: &TabLabel, width: f32) -> Element<'static, Event> {
    let t = theme::tokens();
    let active = tab.id == bar.active;
    let dragged = bar.dragging == Some(tab.id);
    let hovered = bar.hovered == Some(tab.id);
    // A pinned tab has no close button (closing it takes its menu or the shortcut).
    let show_close = (active || hovered) && !tab.pinned;
    // How many of its panes receive a broadcast: a copper chip after the title (a pinned tab
    // shows only its status dot).
    let receiving = tab.broadcast.filter(|_| !tab.pinned);
    let room = if tab.pinned {
        pinned_title_width(width)
    } else {
        title_width(width)
    } - if tab.protected {
        dim::scaled(12.0) + dim::space_m()
    } else {
        0.0
    } - receiving.map_or(0.0, |count| count_chip_width(count) + dim::space_m());
    let label = text(fit_title(&tab.title, room, dim::font_ui()))
        .size(dim::font_ui())
        .font(if active {
            fonts::UI_MEDIUM
        } else {
            fonts::UI_FONT
        })
        .wrapping(text::Wrapping::None)
        .color(if active {
            t.text
        } else if hovered {
            t.text_secondary
        } else {
            t.text_tertiary
        });
    let label: Element<'static, Event> = match bar.rename.as_ref().filter(|r| r.tab == tab.id) {
        Some(rename) => text_input(tr("Tab name"), rename.value)
            .id(rename.id.clone())
            .on_input(Event::RenameInput)
            .on_submit(Event::RenameCommit)
            .size(dim::font_ui())
            .padding([dim::scaled(1.0), dim::space_xs()])
            .width(Length::Fill)
            .style(crate::overlay::rename_input_style(dim::radius_small()))
            .into(),
        None => container(label).width(Length::Fill).clip(true).into(),
    };
    let lock = tab.protected.then(|| {
        Element::from(glyph_canvas(
            Glyph::Lock,
            t.text_tertiary,
            Some(dim::scaled(12.0)),
            dim::scaled(12.0),
            dim::scaled(12.0),
        ))
    });
    let close_size = dim::tab_close_button();
    let close: Element<'static, Event> = if show_close {
        // The shortcut closes the visible tab: only its button names it.
        let help = if active {
            tip::for_action("Close tab", bar.keymap, Action::CloseTab)
        } else {
            tr("Close tab").to_owned()
        };
        icon_button(
            Glyph::TabClose,
            close_size,
            ButtonKind::Ghost,
            dim::radius_small(),
            t.text_tertiary,
            Event::CloseTab(tab.id),
            help,
        )
    } else if let Some(mark) = tab.finished.filter(|_| !active) {
        finished_mark(mark, close_size)
    } else if tab.bell && !active {
        let mark = glyph_canvas(
            Glyph::Bell,
            t.copper,
            Some(dim::scaled(13.0)),
            close_size,
            close_size,
        );
        tip::tip(mark, tr("Bell"), tip::Position::Bottom)
    } else {
        Space::new().width(close_size).height(close_size).into()
    };
    let mut content = row![status_dot(tab.status()), label];
    content = content.extend(receiving.map(count_chip));
    content = content.extend(lock);
    if !tab.pinned {
        content = content.push(close);
    }
    let content = content
        .spacing(dim::space_m())
        .padding(Padding {
            top: 0.0,
            right: dim::space_m(),
            bottom: 0.0,
            left: dim::tab_padding_x(),
        })
        .align_y(iced::Alignment::Center)
        .height(Length::Fill);
    let state = TabState {
        hover: tab.hover,
        select: tab.select,
        dragged,
        broadcasting: tab.broadcast.is_some(),
    };
    let body = container(content)
        .width(width)
        .height(dim::tab_height())
        .style(move |_| {
            let look = tab_look(theme::tokens(), state);
            let mut shadow = theme::shadow_tab();
            shadow.color = anim::scale_alpha(shadow.color, look.shadow);
            container::Style {
                background: look.background.map(Background::Color),
                border: Border {
                    color: look.border,
                    width: dim::border_width(),
                    radius: dim::radius_button_large().into(),
                },
                shadow: if look.shadow > 0.0 {
                    shadow
                } else {
                    iced::Shadow::default()
                },
                ..container::Style::default()
            }
        });
    let body: Element<'static, Event> = match tab.color {
        Some(color) => stack![body, color_mark(color, width)].into(),
        None => body.into(),
    };
    let body: Element<'static, Event> = match tab.progress {
        Some(progress) => stack![body, progress_bar(progress, width)].into(),
        None => body,
    };
    let area = mouse_area(body)
        .on_press(Event::SelectTab(tab.id))
        .on_release(Event::TabRelease)
        .on_double_click(Event::RenameTab(tab.id))
        .on_right_press(Event::TabMenu(tab.id))
        .on_enter(Event::HoverTab(Some(tab.id)))
        .on_exit(Event::HoverTab(None))
        .interaction(Interaction::Pointer);
    // A middle click closes an unpinned tab; a pinned one is not closed by accident.
    let area = if tab.pinned {
        area
    } else {
        area.on_middle_press(Event::CloseTab(tab.id))
    };
    lifted(area.into(), tab, width)
}

/// Width of the broadcast count chip of a tab.
fn count_chip_width(count: usize) -> f32 {
    let digits = count.max(1).ilog10() as f32 + 1.0;
    dim::scaled(10.0) + digits * dim::scaled(7.0)
}

/// The number of panes of a tab that receive a broadcast, in a small copper chip.
fn count_chip(count: usize) -> Element<'static, Event> {
    let t = theme::tokens();
    container(
        text(count.to_string())
            .size(dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .color(t.copper_text)
            .wrapping(text::Wrapping::None),
    )
    .width(count_chip_width(count))
    .height(dim::scaled(16.0))
    .center_x(count_chip_width(count))
    .center_y(dim::scaled(16.0))
    .style(theme::pill_style(theme::PillKind::Copper))
    .into()
}

/// The progress its programs report: a thin bar at the top edge of the tab, as long as the
/// share done (verdigris, copper while paused). After an error it spans the tab in red, and
/// without a percentage faintly (drawn still: no timer runs for it).
fn progress_bar(progress: crate::progress::Progress, width: f32) -> Element<'static, Event> {
    use crate::progress::State;
    let t = theme::tokens();
    let inset = dim::radius_button_large();
    let thickness = dim::scaled_hairline(2.0);
    let track = (width - 2.0 * inset).max(0.0);
    let (color, share) = match progress.state {
        State::Normal => (t.verdigris, f32::from(progress.percent) / 100.0),
        State::Error => (t.live_text, 1.0),
        State::Paused => (t.copper, f32::from(progress.percent) / 100.0),
        State::Indeterminate => (
            Color {
                a: 0.4,
                ..t.verdigris
            },
            1.0,
        ),
    };
    let bar = container(Space::new())
        .width(track * share.clamp(0.0, 1.0))
        .height(thickness)
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: (thickness / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    container(bar)
        .width(width)
        .height(dim::tab_height())
        .align_y(iced::alignment::Vertical::Top)
        .padding(Padding {
            top: dim::scaled(1.0),
            left: inset,
            ..Padding::ZERO
        })
        .into()
}

/// The colour the user marked a tab with: a short bar at its bottom edge.
fn color_mark(color: crate::session_state::TabColor, width: f32) -> Element<'static, Event> {
    let inset = dim::radius_button_large();
    let thickness = dim::scaled_hairline(3.0);
    let bar = container(Space::new())
        .width((width - 2.0 * inset).max(0.0))
        .height(thickness)
        .style(move |_| container::Style {
            background: Some(Background::Color(crate::tabmenu::color_of(color))),
            border: Border {
                radius: (thickness / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    container(bar)
        .width(width)
        .height(dim::tab_height())
        .align_x(iced::alignment::Horizontal::Center)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(Padding {
            bottom: dim::scaled(2.0),
            ..Padding::ZERO
        })
        .into()
}

/// How far (design pixels) a dragged tab is lifted above the strip.
const LIFT_PX: f32 = 2.0;

/// A tab in its slot: as it is at rest; drawn `shift` pixels to the side while it slides;
/// lifted with a shadow over the insert mark in its slot while it is dragged.
fn lifted(
    tab_element: Element<'static, Event>,
    tab: &TabLabel,
    width: f32,
) -> Element<'static, Event> {
    let shift = tab.shift;
    if tab.lifted {
        let lift = dim::scaled(LIFT_PX);
        let floating = float(tab_element)
            .translate(move |_, _| iced::Vector::new(shift, -lift))
            .style(|_| float::Style {
                shadow: theme::shadow_tab_lifted(),
                shadow_border_radius: dim::radius_button_large().into(),
            });
        stack![insert_mark(width), floating].into()
    } else if shift != 0.0 {
        float(tab_element)
            .translate(move |_, _| iced::Vector::new(shift, 0.0))
            .into()
    } else {
        tab_element
    }
}

/// Where the dragged tab lands: its slot, outlined.
fn insert_mark(width: f32) -> Element<'static, Event> {
    container(Space::new())
        .width(width)
        .height(dim::tab_height())
        .style(|_| {
            let t = theme::tokens();
            container::Style {
                background: Some(Background::Color(t.verdigris_soft)),
                border: Border {
                    color: t.verdigris_border_soft,
                    width: dim::border_width(),
                    radius: dim::radius_button_large().into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// The header bar: logo, floating tabs, "+", the icon buttons for search,
/// broadcast and settings, and the round window buttons.
pub fn view<'t>(bar: &Bar<'_, 't>, logo: &'t Logo) -> Element<'t, Event> {
    let t = theme::tokens();
    let pinned = bar.tabs.iter().take_while(|tab| tab.pinned).count();
    let meter_items = bar
        .meter
        .as_ref()
        .map_or(&[][..], |m| meter_items(m.items, bar.window_width));
    let meter_width = bar
        .meter
        .as_ref()
        .map_or(0.0, |m| meter_space(m.items, bar.window_width));
    let (item_count, items_width) = items_space(bar.items, bar.window_width, meter_width);
    let hints_width = items_width;
    let automatic_width =
        automatic_space(bar.automatic, bar.window_width, meter_width + hints_width);
    let tunnel_width = tunnel_space(
        bar.tunnels.as_ref(),
        bar.window_width,
        meter_width + hints_width + automatic_width,
    );
    let layout = strip_layout(
        bar.window_width,
        bar.tabs.len(),
        pinned,
        meter_width + hints_width + automatic_width + tunnel_width,
    );
    let logo = Canvas::new(logo).width(dim::logo()).height(dim::logo());
    let mut tabs = row![]
        .spacing(dim::tab_gap())
        .padding(Padding {
            top: dim::strip_margin(),
            right: 0.0,
            bottom: dim::strip_margin(),
            left: 0.0,
        })
        .align_y(iced::Alignment::Center);
    for (index, tab) in bar.tabs.iter().enumerate() {
        tabs = tabs.push(tab_view(bar, tab, layout.slot_width(index)));
    }
    // The strip scrolls (wheel handling is in `Bar` below); "+" stays next to it.
    let strip = iced::widget::scrollable(tabs)
        .id(strip_id(bar.window))
        .direction(scrollable::Direction::Horizontal(
            Scrollbar::new().width(0).scroller_width(0).margin(0),
        ))
        .width(layout.viewport)
        .height(dim::tab_height() + 2.0 * dim::strip_margin())
        .on_scroll(|viewport| Event::Scrolled(viewport.absolute_offset().x));
    // Short fades at the edges hint at tabs scrolled out of view.
    let strip = stack![strip, fades(&layout, bar.strip_offset)];
    let plus = icon_button(
        Glyph::Plus,
        dim::new_tab_button(),
        ButtonKind::Ghost,
        dim::radius_button(),
        t.text_tertiary,
        Event::NewTab,
        tip::for_action("New tab", bar.keymap, Action::NewTab),
    );
    // A right click on "+" opens the menu of profiles as well.
    let plus = mouse_area(plus).on_right_press(Event::NewTabMenu);
    let menu_size = dim::new_tab_menu_button();
    let profiles = button(glyph_canvas(
        Glyph::ChevronDown,
        t.text_tertiary,
        Some(dim::scaled(12.0)),
        menu_size,
        dim::new_tab_button(),
    ))
    .padding(0)
    .width(menu_size)
    .height(dim::new_tab_button())
    .on_press(Event::NewTabMenu)
    .style(theme::button_style_with_radius(
        ButtonKind::Ghost,
        dim::radius_button(),
    ));
    let profiles = tip::tip(
        profiles,
        tr("New tab from a profile or layout"),
        tip::Position::Bottom,
    );
    // "+" and its arrow touch: one button in two parts.
    let plus = row![plus, profiles];
    let tabs = row![strip, plus, Space::new().width(Length::Fill)]
        .spacing(dim::tab_gap())
        .padding(Padding {
            left: dim::tabs_inset(),
            ..Padding::ZERO
        })
        .align_y(iced::Alignment::Center);
    let header_button = dim::header_button();
    let radius = dim::radius_button_large();
    let (search_kind, search_color) = if bar.search_open {
        (ButtonKind::Soft, t.verdigris_text)
    } else {
        (ButtonKind::Ghost, t.text_tertiary)
    };
    let search = icon_button(
        Glyph::Search,
        header_button,
        search_kind,
        radius,
        search_color,
        Event::OpenSearch,
        tip::for_action("Search", bar.keymap, Action::Search),
    );
    let settings = icon_button(
        Glyph::Gear,
        header_button,
        ButtonKind::Ghost,
        radius,
        t.text_tertiary,
        Event::OpenSettings,
        tip::for_action("Settings", bar.keymap, Action::OpenSettings),
    );
    let divider = container(
        container(Space::new())
            .width(dim::border_width())
            .height(dim::bar_divider_height())
            .style(|_| container::Style {
                background: Some(Background::Color(theme::tokens().line_divider)),
                ..container::Style::default()
            }),
    )
    .padding([0.0, dim::bar_divider_margin()]);
    let round = dim::radius_pill();
    let window_button = |glyph: Glyph, event: Event, help: &'static str| {
        icon_button(
            glyph,
            dim::window_button(),
            ButtonKind::Secondary,
            round,
            t.text_icon,
            event,
            help,
        )
    };
    let (maximize, maximize_help) = if bar.maximized {
        (Glyph::Restore, tr("Restore"))
    } else {
        (Glyph::Maximize, tr("Maximise"))
    };
    let meter: Option<Element<'_, Event>> = bar
        .meter
        .as_ref()
        .filter(|_| !meter_items.is_empty())
        .map(|m| {
            meter::view::header(
                m.readings,
                meter_items,
                m.settings,
                m.open,
                Event::OpenMeter,
            )
        });
    // The plugins' own items, each with its plugin in the tooltip.
    let plugin_pill = |index: usize| {
        let item = &bar.items[index];
        // A view item shows its whole view.
        if let Some((key, state)) = item
            .tree
            .as_ref()
            .and_then(|key| Some((key, bar.trees.get(key)?)))
        {
            let key = key.clone();
            return crate::tip::tip(
                crate::plugin_app::view::item_tree(state).map(move |msg| Event::PluginUi {
                    key: key.clone(),
                    msg,
                }),
                item.tip.clone(),
                crate::tip::Position::Bottom,
            );
        }
        crate::plugin_app::view::pill(
            item,
            Some(Event::PluginItem {
                plugin: item.plugin.clone(),
                command: item.command.clone(),
            }),
        )
    };
    let mut automatic = bar
        .automatic
        .filter(|_| automatic_width > 0.0)
        .map(|paused| automatic_pill(paused, bar.keymap));
    let mut tunnels = bar
        .tunnels
        .as_ref()
        .filter(|_| tunnel_width > 0.0)
        .map(tunnel_pill);
    // The presentation mode button where there is room for it; else, while the mode is on,
    // in the search button's place (the indicator must show).
    let mut presentation = (presentation_space(bar.window_width) > 0.0)
        .then(|| presentation_button(bar.presenting, bar.keymap));
    let fallback = presentation.is_none() && bar.presenting;
    let mut search = Some(search);
    let mut meter = meter;
    let mut movable: Vec<Element<'_, Event>> = Vec::new();
    for entry in bar.order {
        match *entry {
            TopEntry::Tunnels => movable.extend(tunnels.take()),
            TopEntry::Automatic => movable.extend(automatic.take()),
            TopEntry::Search => {
                let search = search.take();
                if fallback {
                    movable.push(presentation_button(true, bar.keymap));
                } else {
                    movable.extend(search);
                }
            }
            TopEntry::Meter => movable.extend(meter.take()),
            TopEntry::Presentation => movable.extend(presentation.take()),
            TopEntry::Broadcast => {
                if broadcast_button_on() {
                    movable.push(broadcast_button(bar.broadcast, bar.keymap));
                }
            }
            TopEntry::Clock => {
                movable.push(crate::overlay::pill(bar.clock, theme::PillKind::Neutral))
            }
            TopEntry::Plugin(index) if index < item_count => movable.push(plugin_pill(index)),
            TopEntry::Plugin(_) => {}
        }
    }
    // The mode that masks the screen shows even without a place in the bar.
    if fallback && search.is_some() {
        movable.push(presentation_button(true, bar.keymap));
    }
    let controls = row(movable)
        .push(settings)
        .push(divider)
        .push(window_button(
            Glyph::Minimize,
            Event::Minimize,
            tr("Minimise"),
        ))
        .push(window_button(
            maximize,
            Event::ToggleMaximize,
            maximize_help,
        ))
        .push(window_button(
            Glyph::Close,
            Event::CloseWindow,
            tr("Close window"),
        ))
        .spacing(dim::bar_gap())
        .align_y(iced::Alignment::Center);
    let content = row![logo, tabs.width(Length::Fill), controls]
        .spacing(dim::bar_gap())
        .padding(Padding {
            top: 0.0,
            right: dim::bar_pad_right(),
            bottom: 0.0,
            left: dim::bar_pad_left(),
        })
        .align_y(iced::Alignment::Center)
        .height(dim::header_height());
    let styled = container(content)
        .width(Length::Fill)
        .height(dim::header_height())
        .style(theme::container_style(theme::Surface::Window, 0.0));
    // Anything the elements do not handle themselves drags the window.
    mouse_area(styled)
        .on_press(Event::BarPress)
        .on_scroll(Event::Wheel)
        .into()
}

/// The fades over the edges of the tab strip where more tabs are scrolled out of view. A
/// plain container takes no mouse events: the tabs below stay clickable.
fn fades<'a>(layout: &StripLayout, offset: f32) -> Element<'a, Event> {
    let (left, right) = layout.fade_edges(offset);
    let width = dim::scaled(24.0).min(layout.viewport / 2.0);
    let height = dim::tab_height() + 2.0 * dim::strip_margin();
    let fade = |shown: bool, from_left: bool| -> Element<'a, Event> {
        if !shown {
            return Space::new().width(width).height(height).into();
        }
        container(Space::new())
            .width(width)
            .height(height)
            .style(move |_| {
                let window = theme::tokens().window;
                let clear = Color { a: 0.0, ..window };
                let (start, end) = if from_left {
                    (window, clear)
                } else {
                    (clear, window)
                };
                let gradient =
                    iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2))
                        .add_stop(0.0, start)
                        .add_stop(1.0, end);
                container::Style {
                    background: Some(Background::Gradient(gradient.into())),
                    ..container::Style::default()
                }
            })
            .into()
    };
    row![
        fade(left, true),
        Space::new().width(Length::Fill),
        fade(right, false)
    ]
    .width(layout.viewport)
    .into()
}

/// The zones for resizing the window in a window of `size`: four corner
/// squares and four edge strips between them. Corners come first.
fn resize_zones(size: Size) -> [(Direction, Rectangle, Interaction); 8] {
    let rect = |x: f32, y: f32, width: f32, height: f32| Rectangle {
        x,
        y,
        width: width.max(0.0),
        height: height.max(0.0),
    };
    let (w, h) = (size.width, size.height);
    let top = top_corner();
    let top_w = w - 2.0 * top;
    let side_h = h - top - dim::resize_corner();
    [
        (
            Direction::NorthWest,
            rect(0.0, 0.0, top, top),
            Interaction::ResizingDiagonallyDown,
        ),
        (
            Direction::NorthEast,
            rect(w - top, 0.0, top, top),
            Interaction::ResizingDiagonallyUp,
        ),
        (
            Direction::SouthWest,
            rect(
                0.0,
                h - dim::resize_corner(),
                dim::resize_corner(),
                dim::resize_corner(),
            ),
            Interaction::ResizingDiagonallyUp,
        ),
        (
            Direction::SouthEast,
            rect(
                w - dim::resize_corner(),
                h - dim::resize_corner(),
                dim::resize_corner(),
                dim::resize_corner(),
            ),
            Interaction::ResizingDiagonallyDown,
        ),
        (
            Direction::North,
            rect(top, 0.0, top_w, dim::resize_edge()),
            Interaction::ResizingVertically,
        ),
        (
            Direction::South,
            rect(
                dim::resize_corner(),
                h - dim::resize_edge(),
                w - 2.0 * dim::resize_corner(),
                dim::resize_edge(),
            ),
            Interaction::ResizingVertically,
        ),
        (
            Direction::West,
            rect(0.0, top, dim::resize_edge(), side_h),
            Interaction::ResizingHorizontally,
        ),
        (
            Direction::East,
            rect(w - dim::resize_edge(), top, dim::resize_edge(), side_h),
            Interaction::ResizingHorizontally,
        ),
    ]
}

/// Invisible zones at edges and corners for resizing the window; without a
/// decoration frame there would be no handle otherwise. Empty when maximized.
pub fn resize_edges(enabled: bool) -> Element<'static, Event> {
    if !enabled {
        return Space::new().width(Length::Fill).height(Length::Fill).into();
    }
    responsive(|size| {
        let zones = resize_zones(size)
            .into_iter()
            .map(|(direction, area, interaction)| {
                let handle = mouse_area(Space::new().width(area.width).height(area.height))
                    .on_press(Event::Resize(direction))
                    .interaction(interaction);
                Element::from(
                    container(handle)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .padding(Padding {
                            top: area.y,
                            left: area.x,
                            right: 0.0,
                            bottom: 0.0,
                        }),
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
    fn the_tunnels_pill_takes_room_only_with_tunnels() {
        let pill = TunnelPill {
            active: 2,
            total: 3,
            alert: false,
            starting: false,
        };
        assert_eq!(tunnel_space(None, 1200.0, 0.0), 0.0);
        assert!(tunnel_space(Some(&pill), 1200.0, 0.0) > 0.0);
        assert_eq!(tunnel_space(Some(&pill), 200.0, 0.0), 0.0);
        assert_eq!(tunnel_space(Some(&pill), 1200.0, 5000.0), 0.0);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(tunnel_label(&pill), "Tunnels 2");
        assert_eq!(
            tunnel_help(&pill),
            "2 of 3 SSH tunnels active – click for the list"
        );
        let one = TunnelPill {
            active: 0,
            total: 1,
            ..pill
        };
        assert_eq!(
            tunnel_help(&one),
            "0 of 1 SSH tunnel active – click for the list"
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = tunnel_help(&one);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, "0 von 1 SSH-Tunnel aktiv – Klick zeigt die Liste");
        for alert in [false, true] {
            let _ = tunnel_pill(&TunnelPill { alert, ..pill });
        }
        let _ = tunnel_pill(&TunnelPill {
            active: 0,
            starting: true,
            ..pill
        });
    }

    #[test]
    fn the_automatic_pill_takes_room_only_when_active() {
        assert_eq!(automatic_space(None, 1200.0, 0.0), 0.0);
        let active = automatic_space(Some(false), 1200.0, 0.0);
        let paused = automatic_space(Some(true), 1200.0, 0.0);
        assert!(active > dim::bar_gap() && paused > dim::bar_gap());
        // A narrow window or a meter that takes the room: no pill.
        assert_eq!(automatic_space(Some(false), 200.0, 0.0), 0.0);
        assert_eq!(automatic_space(Some(false), 1200.0, 5000.0), 0.0);
    }

    #[test]
    fn tab_gap_matches_the_design() {
        assert_eq!(dim::tab_gap(), 4.0);
    }

    #[test]
    fn short_titles_stay_unchanged() {
        assert_eq!(fit_title("bash", 200.0, 13.0), "bash");
        let exact = text_width("bash", 13.0);
        assert_eq!(fit_title("bash", exact, 13.0), "bash");
    }

    #[test]
    fn long_titles_get_an_ellipsis_and_fit() {
        let title = "a very long title that does not fit into the tab";
        let short = fit_title(title, 100.0, 13.0);
        assert!(short.ends_with('…'));
        assert!(short.chars().count() < title.chars().count());
        assert!(
            text_width(&short, 13.0) <= 100.0,
            "{short:?} is wider than 100 px"
        );
        // Never cuts inside a multi-byte character.
        let umlauts = fit_title("äöüäöüäöüäöüäöü", 60.0, 13.0);
        assert!(umlauts.ends_with('…'));
        assert!(text_width(&umlauts, 13.0) <= 60.0);
    }

    #[test]
    fn truncation_drops_spaces_before_the_ellipsis() {
        let short = fit_title("abc def ghi jkl", text_width("abc d", 13.0), 13.0);
        assert!(short.ends_with('…'));
        assert!(!short.ends_with(" …"));
    }

    #[test]
    fn proportional_widths_differ_per_character() {
        // Narrow letters take less room than wide ones: the point of width-based truncation.
        assert!(text_width("iiiiii", 13.0) < text_width("mmmmmm", 13.0) / 2.0);
        assert!(text_width("wwwwww", 13.0) > text_width("nnnnnn", 13.0));
        let narrow = fit_title(&"i".repeat(40), 100.0, 13.0);
        let wide = fit_title(&"W".repeat(40), 100.0, 13.0);
        assert!(narrow.chars().count() > 2 * wide.chars().count());
    }

    #[test]
    fn more_tabs_mean_less_room_for_titles() {
        let one = title_width(strip_layout(1200.0, 1, 0, 0.0).tab_width);
        let many = title_width(strip_layout(1200.0, 12, 0, 0.0).tab_width);
        assert!(many < one);
        assert!(many > 0.0);
        // With one tab the maximum width limits, not the window.
        assert_eq!(one, title_width(strip_layout(3000.0, 1, 0, 0.0).tab_width));
    }

    fn state(hover: f32, select: f32, dragged: bool) -> TabState {
        TabState {
            hover,
            select,
            dragged,
            broadcasting: false,
        }
    }

    #[test]
    fn tab_looks_at_rest_are_the_plain_ones() {
        let t = theme::tokens();
        // Idle, hovered, dragged, active (also hovered): the looks of the unanimated tabs.
        let idle = tab_look(t, state(0.0, 0.0, false));
        assert_eq!(
            (idle.background, idle.border, idle.shadow),
            (None, Color::TRANSPARENT, 0.0)
        );
        let hovered = tab_look(t, state(1.0, 0.0, false));
        assert_eq!(
            (hovered.background, hovered.border, hovered.shadow),
            (Some(t.fill_subtle), Color::TRANSPARENT, 0.0)
        );
        let dragged = tab_look(t, state(0.0, 0.0, true));
        assert_eq!(
            (dragged.background, dragged.border),
            (Some(t.fill_subtle), t.verdigris_border_soft)
        );
        for hover in [0.0, 1.0] {
            let active = tab_look(t, state(hover, 1.0, false));
            assert_eq!(
                (active.background, active.border, active.shadow),
                (Some(t.card), t.line, 1.0)
            );
        }
        let broadcasting = tab_look(
            t,
            TabState {
                broadcasting: true,
                ..state(0.0, 1.0, false)
            },
        );
        assert_eq!(broadcasting.border, t.copper_border_soft);
    }

    #[test]
    fn tab_looks_blend_while_fading() {
        let t = theme::tokens();
        let half = tab_look(t, state(0.0, 0.5, false));
        let background = half.background.expect("a fill appears");
        assert!(background.a > 0.0 && background.a < t.card.a.max(1.0));
        assert!(half.shadow > 0.0 && half.shadow < 1.0);
        let hover = tab_look(t, state(0.5, 0.0, false))
            .background
            .expect("hover fill");
        assert!(hover.a > 0.0 && hover.a < t.fill_subtle.a);
    }

    fn label(live: bool, grouped: bool, broadcasting: bool) -> TabLabel {
        TabLabel {
            id: 1,
            title: String::new(),
            live,
            grouped,
            broadcast: broadcasting.then_some(2),
            hover: 0.0,
            select: 0.0,
            finished: None,
            pinned: false,
            shift: 0.0,
            lifted: false,
            color: None,
            protected: false,
            progress: None,
            bell: false,
        }
    }

    #[test]
    fn the_broadcast_count_chip_grows_with_its_digits() {
        assert!(count_chip_width(0) == count_chip_width(9));
        assert!(count_chip_width(9) < count_chip_width(10));
        assert!(count_chip_width(99) < count_chip_width(100));
        let _ = count_chip(0);
        let _ = count_chip(128);
        // A tab whose broadcasting panes are all left out is still a broadcasting tab.
        let muted = TabLabel {
            broadcast: Some(0),
            ..label(false, false, false)
        };
        assert_eq!(muted.status(), TabStatus::Broadcast);
    }

    #[test]
    fn status_dot_precedence_is_live_then_broadcast_then_normal() {
        assert_eq!(label(false, false, false).status(), TabStatus::Normal);
        assert_eq!(label(false, true, false).status(), TabStatus::Broadcast);
        assert_eq!(label(false, false, true).status(), TabStatus::Broadcast);
        assert_eq!(label(false, true, true).status(), TabStatus::Broadcast);
        assert_eq!(label(true, false, false).status(), TabStatus::Live);
        assert_eq!(label(true, true, true).status(), TabStatus::Live);
    }

    /// Direction of the resize zone under `point`, if any.
    fn hit_test(point: Point, size: Size) -> Option<Direction> {
        resize_zones(size)
            .into_iter()
            .find(|(_, area, _)| area.contains(point))
            .map(|(direction, _, _)| direction)
    }

    #[test]
    fn resize_zones_cover_edges_and_corners() {
        let size = Size::new(800.0, 600.0);
        let at = |x: f32, y: f32| format!("{:?}", hit_test(Point::new(x, y), size));
        let top = top_corner();
        // Corners: the whole square, not only the strip along the edges.
        assert_eq!(at(0.0, 0.0), "Some(NorthWest)");
        assert_eq!(at(top - 1.0, top - 1.0), "Some(NorthWest)");
        assert_eq!(at(800.0 - top, top - 1.0), "Some(NorthEast)");
        assert_eq!(at(10.0, 590.0), "Some(SouthWest)");
        assert_eq!(at(799.0, 599.0), "Some(SouthEast)");
        // Edges between the corners.
        assert_eq!(at(400.0, 1.0), "Some(North)");
        assert_eq!(at(400.0, 598.0), "Some(South)");
        assert_eq!(at(1.0, 300.0), "Some(West)");
        assert_eq!(at(798.0, 300.0), "Some(East)");
        // Inside the window and just past the zones: nothing.
        assert_eq!(at(400.0, 300.0), "None");
        assert_eq!(at(400.0, dim::resize_edge() + 1.0), "None");
        assert_eq!(at(dim::resize_edge() + 1.0, 300.0), "None");
        assert_eq!(
            at(dim::resize_corner() + 1.0, dim::resize_corner() + 1.0),
            "None"
        );
        assert_eq!(at(top + 1.0, top + 1.0), "None");
        assert_eq!(
            at(799.0 - dim::resize_corner(), 599.0 - dim::resize_corner()),
            "None"
        );
    }

    /// Bounds of the logo and all buttons in a bar of `width` with the wide
    /// broadcast button, as `view` lays them out (padding, gaps, centred).
    fn bar_controls(width: f32) -> Vec<Rectangle> {
        let centred = |x: f32, w: f32, h: f32| Rectangle {
            x,
            y: (dim::header_height() - h) / 2.0,
            width: w,
            height: h,
        };
        let mut controls = vec![centred(dim::bar_pad_left(), dim::logo(), dim::logo())];
        let mut right = width - dim::bar_pad_right();
        for _ in 0..WINDOW_BUTTONS as usize {
            controls.push(centred(
                right - dim::window_button(),
                dim::window_button(),
                dim::window_button(),
            ));
            right -= dim::window_button() + dim::bar_gap();
        }
        right -= dim::border_width() + 2.0 * dim::bar_divider_margin() + dim::bar_gap();
        for wide in [false, true, false] {
            let w = if wide {
                dim::broadcast_wide()
            } else {
                dim::header_button()
            };
            controls.push(centred(right - w, w, dim::header_button()));
            right -= w + dim::bar_gap();
        }
        controls
    }

    #[test]
    fn resize_zones_leave_the_bar_controls_free() {
        for width in [800.0, 1280.0, 1920.0] {
            let zones = resize_zones(Size::new(width, 600.0));
            for control in bar_controls(width) {
                for (direction, zone, _) in &zones {
                    assert!(
                        zone.intersection(&control).is_none(),
                        "{direction:?} zone {zone:?} overlaps {control:?}"
                    );
                }
            }
        }
        // The close button's top right corner closes the window.
        let close = bar_controls(800.0)[1];
        let corner = Point::new(close.x + close.width - 0.5, close.y + 0.5);
        assert!(hit_test(corner, Size::new(800.0, 600.0)).is_none());
        // The window buttons are the tallest thing at the right edge: the corner zone ends above them.
        assert!(top_corner() <= close.y);
    }

    #[test]
    fn chrome_width_matches_the_bar_layout() {
        // Outer row: padding, logo, tab row, controls and the two gaps between them.
        let outer = dim::bar_pad_left()
            + dim::bar_pad_right()
            + dim::logo()
            + controls_width()
            + 2.0 * dim::bar_gap();
        assert_eq!(controls_width(), 3.0 * 34.0 + 13.0 + 3.0 * 26.0 + 6.0 * 6.0);
        // Tab row `[strip, + with its arrow, filler]`: the inset, the "+" button, its arrow and two gaps.
        let tab_row = dim::tabs_inset()
            + dim::new_tab_button()
            + dim::new_tab_menu_button()
            + 2.0 * dim::tab_gap();
        assert_eq!(chrome_width(), outer + tab_row + broadcast_extra());
        // The strip leaves room for the broadcast button in its wide form.
        assert!(bar_controls(1000.0).iter().all(|c| c.x >= 0.0));
        let width = 1000.0;
        let layout = strip_layout(width, 30, 0, 0.0);
        assert!(layout.content > layout.viewport);
        let wide_controls = controls_width() + broadcast_extra();
        // Everything in the row with the strip at full size and the wide broadcast button.
        let total = dim::bar_pad_left()
            + dim::logo()
            + dim::bar_gap()
            + (dim::tabs_inset()
                + layout.viewport
                + 2.0 * dim::tab_gap()
                + dim::new_tab_button()
                + dim::new_tab_menu_button())
            + dim::bar_gap()
            + presentation_space(width)
            + wide_controls
            + dim::bar_pad_right();
        assert!(
            (total - width).abs() < 0.01,
            "total {total} vs window {width}"
        );
    }

    #[test]
    fn header_fits_the_smallest_window() {
        // Logo, "+", all controls with the wide broadcast button and room for one tab.
        let needed = chrome_width() + dim::tab_min_width();
        assert!(needed <= 640.0, "{needed}");
    }

    #[test]
    fn the_broadcast_pill_counts_like_the_input_bar() {
        let label = |targets, total| broadcast_label(BroadcastInfo { targets, total });
        assert_eq!(label(5, 5), "Broadcast · 5");
        assert_eq!(label(3, 4), "Broadcast · 3 of 4");
        // The German pill is the module's own text.
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert_eq!(label(3, 4), "Broadcast · 3 von 4");
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn broadcast_label_fits_the_wide_button() {
        let room = dim::broadcast_wide()
            - 2.0 * dim::broadcast_padding()
            - dim::broadcast_icon()
            - dim::space_m();
        for label in ["Broadcast · 3 of 4", "Broadcast · 12 von 12"] {
            assert!(
                text_width(label, dim::font_ui()) * 1.05 <= room,
                "{label} needs {} of {room}",
                text_width(label, dim::font_ui())
            );
        }
    }

    #[test]
    fn header_dimensions_follow_the_design() {
        assert_eq!(dim::header_height(), 48.0);
        assert_eq!(dim::tab_height(), 32.0);
        // Tabs and header buttons fit into the bar with room for the active tab's shadow.
        assert!(dim::tab_height() + 2.0 * dim::strip_margin() <= dim::header_height());
        assert!(dim::header_button() <= dim::header_height());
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
        let layout = strip_layout(1400.0, 3, 0, 0.0);
        assert_eq!(layout.tab_width, dim::tab_max_width());
        assert_eq!(layout.viewport, layout.content);
        assert_eq!(layout.clamp(500.0), 0.0);
    }

    #[test]
    fn many_tabs_keep_their_minimum_width_and_scroll() {
        let layout = strip_layout(1000.0, 20, 0, 0.0);
        assert_eq!(layout.tab_width, dim::tab_min_width());
        assert!(layout.content > layout.viewport);
        assert!(layout.viewport <= 1000.0 - chrome_width() + 0.01);
        let max = layout.content - layout.viewport;
        assert_eq!(layout.clamp(-5.0), 0.0);
        assert_eq!(layout.clamp(1.0e6), max);
    }

    #[test]
    fn active_tab_is_scrolled_into_view() {
        let layout = strip_layout(1000.0, 20, 0, 0.0);
        let step = layout.tab_width + dim::tab_gap();
        // Already visible: no change.
        assert_eq!(layout.ensure_visible(0.0, 0), 0.0);
        // Beyond the right edge: its right edge lines up with the viewport's.
        let offset = layout.ensure_visible(0.0, 10);
        assert_eq!(offset, 10.0 * step + layout.tab_width - layout.viewport);
        assert!(offset > 0.0);
        // Left of the viewport: its left edge lines up.
        assert_eq!(layout.ensure_visible(offset, 2), 2.0 * step);
        // Last tab: clamped to the end.
        assert_eq!(
            layout.ensure_visible(0.0, 19),
            layout.content - layout.viewport
        );
        // A stale offset beyond the end is repaired.
        assert_eq!(
            layout.ensure_visible(1.0e6, 19),
            layout.content - layout.viewport
        );
    }

    #[test]
    fn pinned_tabs_are_narrow_and_come_first() {
        let layout = strip_layout(1400.0, 4, 2, 0.0);
        let gap = dim::tab_gap();
        assert_eq!(layout.slot_width(0), dim::tab_pinned_width());
        assert_eq!(layout.slot_width(2), layout.tab_width);
        assert!(layout.tab_width > layout.pinned_width);
        assert_eq!(layout.slot_left(1), dim::tab_pinned_width() + gap);
        assert_eq!(
            layout.slot_left(3),
            2.0 * (dim::tab_pinned_width() + gap) + layout.tab_width + gap
        );
        assert_eq!(
            layout.content,
            layout.slot_left(3) + layout.tab_width,
            "the content ends with the last tab"
        );
        // Only pinned tabs: no room is shared out.
        let only = strip_layout(1400.0, 2, 5, 0.0);
        assert_eq!(only.pinned, 2);
        assert_eq!(only.content, 2.0 * dim::tab_pinned_width() + gap);
        // Window coordinates to strip coordinates.
        assert_eq!(strip_x(strip_origin() + 30.0, 12.0), 42.0);
    }

    #[test]
    fn header_geometry_follows_the_interface_scale() {
        let base_chrome = chrome_width();
        let base_edge = dim::resize_edge();
        for percent in [70, 100, 120, 150, 200] {
            dim::with_ui_scale(percent, || {
                let factor = percent as f32 / 100.0;
                // The chrome is the sum of scaled parts, so it stays within rounding (half a pixel each) of the proportional value.
                assert!(
                    (chrome_width() - base_chrome * factor).abs() <= 12.0,
                    "{percent}: {}",
                    chrome_width()
                );
                // The header still fits the smallest window at that scale, with at least one tab.
                assert!(
                    chrome_width() + dim::tab_min_width() <= dim::scaled(640.0),
                    "{percent}"
                );
                // The tab strip keeps its limits in step with the scale.
                let layout = strip_layout(dim::scaled(1400.0), 3, 0, 0.0);
                assert_eq!(layout.tab_width, dim::tab_max_width());
                assert_eq!(
                    strip_layout(dim::scaled(1000.0), 20, 0, 0.0).tab_width,
                    dim::tab_min_width()
                );
                // Grab zones scale and stay disjoint.
                assert!(dim::resize_edge() >= (base_edge * factor).floor());
                let zones = resize_zones(Size::new(dim::scaled(800.0), dim::scaled(600.0)));
                for (i, (_, a, _)) in zones.iter().enumerate() {
                    for (_, b, _) in &zones[i + 1..] {
                        assert!(
                            a.intersection(b).is_none(),
                            "{percent}: {a:?} overlaps {b:?}"
                        );
                    }
                }
            });
        }
        assert_eq!(
            chrome_width(),
            base_chrome,
            "the scale is restored afterwards"
        );
    }

    #[test]
    fn the_meter_takes_its_room_from_the_tab_strip() {
        let items: Vec<meter::Item> = meter::DEFAULT_ITEMS
            .iter()
            .filter_map(|id| meter::Item::from_id(id))
            .collect();
        for percent in [70, 100, 150, 200] {
            dim::with_ui_scale(percent, || {
                for width in [640.0, 800.0, 1280.0, 1920.0] {
                    let width = dim::scaled(width);
                    let shown = meter_items(&items, width);
                    let space = meter_space(&items, width);
                    if shown.is_empty() {
                        assert_eq!(space, 0.0);
                    } else {
                        assert_eq!(space, meter::view::width(shown) + dim::bar_gap());
                    }
                    // Two tabs at their smallest always keep their room beside the meter.
                    let layout = strip_layout(width, 2, 0, space);
                    assert!(
                        shown.is_empty()
                            || layout.viewport + 0.01
                                >= 2.0 * dim::tab_min_width() + dim::tab_gap(),
                        "{percent} % at {width}: {layout:?}"
                    );
                    // Everything fits into the window: chrome, strip, meter.
                    assert!(chrome_width() + layout.viewport + space <= width + 0.01);
                }
                // A wide window shows all default values.
                assert_eq!(meter_items(&items, dim::scaled(1920.0)).len(), items.len());
            });
        }
        // Without a meter nothing changes.
        assert_eq!(meter_space(&[], 1000.0), 0.0);
        assert_eq!(
            strip_layout(1000.0, 20, 0, 0.0),
            strip_layout(1000.0, 20, 0, meter_space(&[], 1000.0))
        );
    }

    #[test]
    fn fades_show_where_tabs_are_hidden() {
        let few = strip_layout(1400.0, 3, 0, 0.0);
        assert_eq!(few.fade_edges(0.0), (false, false));
        let many = strip_layout(1000.0, 20, 0, 0.0);
        let end = many.content - many.viewport;
        assert_eq!(many.fade_edges(0.0), (false, true));
        assert_eq!(many.fade_edges(end / 2.0), (true, true));
        assert_eq!(many.fade_edges(end), (true, false));
    }

    #[test]
    fn wheel_down_scrolls_right() {
        assert!(wheel_delta(ScrollDelta::Lines { x: 0.0, y: -1.0 }) > 0.0);
        assert!(wheel_delta(ScrollDelta::Lines { x: 0.0, y: 1.0 }) < 0.0);
        assert_eq!(wheel_delta(ScrollDelta::Pixels { x: 0.0, y: -12.0 }), 12.0);
    }
}
