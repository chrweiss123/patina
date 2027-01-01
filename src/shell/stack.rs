// SPDX-License-Identifier: GPL-3.0-or-later
//! The tab strip: of a `Node::Stack` (pill tabs with a close button) and of a dock (text tabs
//! with an underline). [`Strip`] is the pure geometry (widths, scrolling, which tab is where,
//! where a dragged tab would land), [`TabStrip`] the widget.
//!
//! A press picks a tab; a drag inside the strip reorders (a bar shows where it lands); a drag
//! that leaves the strip by [`OUT`] pixels, for a tab that has a payload, becomes a drag of that
//! pane or view across the window (`Drag`/`Drop` events, see [`super::drop_overlay`]). The wheel
//! scrolls a strip that is too narrow for its tabs and the picked tab is scrolled into view.
//! Shortcut: no scroll arrows to click, the wheel and the reveal do the job.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{mouse, renderer, Clipboard, Shell, Widget};
use iced::keyboard::{self, key};
use iced::{Background, Border, Element, Event, Length, Padding, Point, Rectangle, Size};
use patina_tokens::Tokens;

use super::drag::{DragTracker, Step};
use super::style::{color, draw_label, text_width, with_alpha, Ink};
use super::Payload;
use crate::fonts::{UI_FONT, UI_MEDIUM};

/// How far outside the strip a tab is dragged before it leaves the strip.
pub const OUT: f32 = 24.0;
/// The close button and the badge inside a tab.
const CLOSE: f32 = 16.0;

#[derive(Clone, Debug, PartialEq)]
pub struct TabSpec {
    pub title: String,
    pub closable: bool,
    /// A small count or word after the title.
    pub badge: Option<String>,
    /// What dragging the tab out of the strip drags (none: it can only be reordered).
    pub payload: Option<Payload>,
}

impl TabSpec {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            closable: false,
            badge: None,
            payload: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Filled pill for the active tab (page tabs, stacks).
    Pill,
    /// Text tabs, the active one underlined (docks).
    Underline,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StripEvent {
    Select(usize),
    Close(usize),
    Reorder { from: usize, to: usize },
    Drag(Payload, Point),
    Drop(Payload, Point),
    Cancel,
}

/// The geometry of a strip in content coordinates (before scrolling).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strip {
    pub widths: Vec<f32>,
    pub gap: f32,
    pub avail: f32,
}

impl Strip {
    pub fn total(&self) -> f32 {
        self.widths.iter().sum::<f32>() + self.gap * self.widths.len().saturating_sub(1) as f32
    }

    pub fn max_scroll(&self) -> f32 {
        (self.total() - self.avail).max(0.0)
    }

    pub fn clamp(&self, scroll: f32) -> f32 {
        if scroll.is_finite() {
            scroll.clamp(0.0, self.max_scroll())
        } else {
            0.0
        }
    }

    pub fn x_of(&self, i: usize) -> f32 {
        self.widths.iter().take(i).sum::<f32>() + self.gap * i as f32
    }

    /// The tab that contains content coordinate `x`.
    pub fn index_at(&self, x: f32) -> Option<usize> {
        (0..self.widths.len()).find(|&i| x >= self.x_of(i) && x < self.x_of(i) + self.widths[i])
    }

    /// The scroll that shows tab `i` completely (or its start, when it is wider than the strip).
    pub fn reveal(&self, scroll: f32, i: usize) -> f32 {
        let Some(&w) = self.widths.get(i) else {
            return self.clamp(scroll);
        };
        let (x, end) = (self.x_of(i), self.x_of(i) + w);
        let s = if x < scroll {
            x
        } else if end > scroll + self.avail {
            // a tab wider than the strip shows its start
            if w >= self.avail {
                x
            } else {
                end - self.avail
            }
        } else {
            scroll
        };
        self.clamp(s)
    }

    /// Where tab `dragged` is inserted when its centre is at content coordinate `x`: the number
    /// of the other tabs whose centre lies before it.
    pub fn target(&self, dragged: usize, x: f32) -> usize {
        (0..self.widths.len())
            .filter(|&i| i != dragged)
            .filter(|&i| self.x_of(i) + self.widths[i] / 2.0 < x)
            .count()
    }

    /// The content coordinate of the bar that shows where a tab dropped at `to` lands.
    pub fn bar_x(&self, dragged: usize, to: usize) -> f32 {
        let others: Vec<usize> = (0..self.widths.len()).filter(|&i| i != dragged).collect();
        match others.get(to) {
            Some(&i) => self.x_of(i) - self.gap / 2.0,
            None => self.total(),
        }
    }
}

enum Mode {
    Idle,
    /// Tab `index` is moved inside the strip; its centre follows the pointer.
    Reorder {
        index: usize,
        grab: f32,
        x: f32,
    },
    /// The tab is dragged across the window.
    Out,
}

struct State {
    scroll: f32,
    strip: Strip,
    tracker: DragTracker,
    press: Option<usize>,
    mode: Mode,
    /// The active tab last revealed, so that a scroll by the user is not undone on every event.
    revealed: Option<(usize, usize)>,
}

pub struct TabStrip<'a, M> {
    tabs: Vec<TabSpec>,
    active: usize,
    look: Look,
    t: Tokens,
    height: f32,
    on: Box<dyn Fn(StripEvent) -> M + 'a>,
}

pub fn tab_strip<'a, M>(
    tabs: Vec<TabSpec>,
    active: usize,
    look: Look,
    t: Tokens,
    on: impl Fn(StripEvent) -> M + 'a,
) -> TabStrip<'a, M> {
    TabStrip {
        tabs,
        active,
        look,
        height: match look {
            Look::Pill => 32.0,
            Look::Underline => 34.0,
        },
        t,
        on: Box::new(on),
    }
}

impl<M> TabStrip<'_, M> {
    fn pad(&self) -> f32 {
        match self.look {
            Look::Pill => self.t.space.m,
            Look::Underline => self.t.space.l,
        }
    }

    fn gap(&self) -> f32 {
        match self.look {
            Look::Pill => self.t.space.xs,
            Look::Underline => 0.0,
        }
    }

    fn font(&self, active: bool) -> iced::Font {
        if active && self.look == Look::Underline {
            UI_MEDIUM
        } else {
            UI_FONT
        }
    }

    fn badge_width(&self, b: &str) -> f32 {
        text_width(b, self.t.font.small, UI_MEDIUM) + 2.0 * self.t.space.xs
    }

    fn measure(&self, i: usize, tab: &TabSpec) -> f32 {
        let mut w = 2.0 * self.pad()
            + text_width(&tab.title, self.t.font.ui_size, self.font(i == self.active));
        if let Some(b) = &tab.badge {
            w += self.t.space.xs + self.badge_width(b);
        }
        if tab.closable {
            w += self.t.space.xs + CLOSE;
        }
        w
    }

    fn tab_rect(&self, state: &State, bounds: Rectangle, i: usize) -> Rectangle {
        Rectangle::new(
            Point::new(bounds.x + state.strip.x_of(i) - state.scroll, bounds.y),
            Size::new(state.strip.widths[i], bounds.height),
        )
    }

    fn close_rect(&self, tab: Rectangle) -> Rectangle {
        Rectangle::new(
            Point::new(
                tab.x + tab.width - self.pad() / 2.0 - CLOSE,
                tab.center_y() - CLOSE / 2.0,
            ),
            Size::new(CLOSE, CLOSE),
        )
    }

    fn emit(&self, e: StripEvent, shell: &mut Shell<'_, M>) {
        shell.publish((self.on)(e));
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for TabStrip<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            scroll: 0.0,
            strip: Strip::default(),
            tracker: DragTracker::default(),
            press: None,
            mode: Mode::Idle,
            revealed: None,
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(Length::Fill, Length::Fixed(self.height), Size::ZERO);
        let state = tree.state.downcast_mut::<State>();
        state.strip = Strip {
            widths: self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, t)| self.measure(i, t))
                .collect(),
            gap: self.gap(),
            avail: size.width,
        };
        // Show the picked tab when it (or the number of tabs) changed.
        let key = (self.active, self.tabs.len());
        if state.revealed != Some(key) {
            state.scroll = state.strip.reveal(state.scroll, self.active);
            state.revealed = Some(key);
        }
        state.scroll = state.strip.clamp(state.scroll);
        layout::Node::new(size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(p) = cursor.position_over(bounds) else {
                    return;
                };
                let Some(i) = state.strip.index_at(p.x - bounds.x + state.scroll) else {
                    return;
                };
                let rect = self.tab_rect(state, bounds, i);
                shell.capture_event();
                if self.tabs[i].closable && self.close_rect(rect).contains(p) {
                    self.emit(StripEvent::Close(i), shell);
                    return;
                }
                state.press = Some(i);
                state.tracker.press(p);
                state.mode = Mode::Idle;
                if i != self.active {
                    self.emit(StripEvent::Select(i), shell);
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some(index) = state.press else { return };
                let Some(step) = state.tracker.moved(*position) else {
                    return;
                };
                let Step::Move(p) = step else { return };
                let inside = bounds.expand(Padding::new(OUT)).contains(p);
                let payload = self.tabs[index].payload.clone();
                match (&state.mode, inside, payload) {
                    (_, true, _) => {
                        let (grab, was_out) = match state.mode {
                            Mode::Reorder { grab, .. } => (grab, false),
                            Mode::Out => (state.strip.widths[index] / 2.0, true),
                            Mode::Idle => {
                                let rect = self.tab_rect(state, bounds, index);
                                ((p.x - rect.x).clamp(0.0, rect.width), false)
                            }
                        };
                        if was_out {
                            self.emit(StripEvent::Cancel, shell);
                        }
                        state.mode = Mode::Reorder {
                            index,
                            grab,
                            x: p.x - bounds.x + state.scroll,
                        };
                    }
                    (_, false, Some(payload)) => {
                        state.mode = Mode::Out;
                        self.emit(StripEvent::Drag(payload, p), shell);
                    }
                    (_, false, None) => {}
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let step = state.tracker.release();
                let press = state.press.take();
                let mode = std::mem::replace(&mut state.mode, Mode::Idle);
                match (step, mode, press) {
                    (_, Mode::Reorder { index, x, .. }, _) => {
                        let to = state.strip.target(index, x);
                        if to != index {
                            self.emit(StripEvent::Reorder { from: index, to }, shell);
                        }
                    }
                    (Some(Step::End(p)), Mode::Out, Some(i)) => {
                        if let Some(payload) = self.tabs[i].payload.clone() {
                            self.emit(StripEvent::Drop(payload, p), shell);
                        }
                    }
                    _ => return,
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) => {
                if state.tracker.cancel().is_some() {
                    if matches!(state.mode, Mode::Out) {
                        self.emit(StripEvent::Cancel, shell);
                    }
                    state.mode = Mode::Idle;
                    state.press = None;
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let d = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (x + y) * 40.0,
                    mouse::ScrollDelta::Pixels { x, y } => x + y,
                };
                let s = state.strip.clamp(state.scroll - d);
                if (s - state.scroll).abs() > f32::EPSILON {
                    state.scroll = s;
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        match state.mode {
            Mode::Reorder { .. } | Mode::Out => mouse::Interaction::Grabbing,
            Mode::Idle if cursor.is_over(layout.bounds()) => {
                let b = layout.bounds();
                match cursor
                    .position()
                    .and_then(|p| state.strip.index_at(p.x - b.x + state.scroll))
                {
                    Some(_) => mouse::Interaction::Pointer,
                    None => mouse::Interaction::None,
                }
            }
            Mode::Idle => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let c = &self.t.color;
        let moving = match state.mode {
            Mode::Reorder { index, .. } => Some(index),
            _ => None,
        };
        renderer.with_layer(bounds, |renderer| {
            for (i, tab) in self.tabs.iter().enumerate() {
                if Some(i) == moving {
                    continue;
                }
                let rect = self.tab_rect(state, bounds, i);
                if rect.x + rect.width < bounds.x || rect.x > bounds.x + bounds.width {
                    continue;
                }
                self.draw_tab(renderer, bounds, rect, tab, i == self.active, cursor, false);
            }
            if let Mode::Reorder { index, grab, x } = state.mode {
                // The bar where it would land, then the tab itself under the pointer.
                let bx = bounds.x + state.strip.bar_x(index, state.strip.target(index, x))
                    - state.scroll;
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle::new(
                            Point::new(bx - 1.0, bounds.y + 4.0),
                            Size::new(2.0, bounds.height - 8.0),
                        ),
                        ..renderer::Quad::default()
                    },
                    Background::Color(color(c.accent)),
                );
                let w = state.strip.widths[index];
                let rect = Rectangle::new(
                    Point::new(bounds.x + x - state.scroll - grab.min(w), bounds.y),
                    Size::new(w, bounds.height),
                );
                self.draw_tab(
                    renderer,
                    bounds,
                    rect,
                    &self.tabs[index],
                    true,
                    cursor,
                    true,
                );
            }
        });
    }
}

impl<M> TabStrip<'_, M> {
    #[allow(
        clippy::too_many_arguments,
        reason = "one tab, drawn once; a struct would only carry them"
    )]
    fn draw_tab(
        &self,
        renderer: &mut iced::Renderer,
        clip: Rectangle,
        rect: Rectangle,
        tab: &TabSpec,
        active: bool,
        cursor: mouse::Cursor,
        lifted: bool,
    ) {
        use iced::advanced::Renderer as _;
        let t = &self.t;
        let c = &t.color;
        let hover = cursor.is_over(rect) && !lifted;
        let pill = self.look == Look::Pill;
        if pill && (active || hover || lifted) {
            let fill = if active { c.selected } else { c.surface_raised };
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(
                        Point::new(rect.x, rect.y + 3.0),
                        Size::new(rect.width, rect.height - 6.0),
                    ),
                    border: Border {
                        radius: t.radius.m.into(),
                        ..Border::default()
                    },
                    ..renderer::Quad::default()
                },
                Background::Color(if lifted {
                    with_alpha(fill, 0.9)
                } else {
                    color(fill)
                }),
            );
        }
        let ink = if active || hover {
            c.text
        } else {
            c.text_muted
        };
        let tw = text_width(&tab.title, t.font.ui_size, self.font(active));
        let mut x = rect.x + self.pad();
        draw_label(
            renderer,
            &tab.title,
            Rectangle::new(Point::new(x, rect.y), Size::new(tw + 1.0, rect.height)),
            Ink {
                size: t.font.ui_size,
                font: self.font(active),
                color: color(ink),
                centred: false,
            },
            clip,
        );
        x += tw + t.space.xs;
        if let Some(b) = &tab.badge {
            let bw = self.badge_width(b);
            let r = Rectangle::new(Point::new(x, rect.center_y() - 8.0), Size::new(bw, 16.0));
            renderer.fill_quad(
                renderer::Quad {
                    bounds: r,
                    border: Border {
                        radius: t.radius.pill.into(),
                        ..Border::default()
                    },
                    ..renderer::Quad::default()
                },
                Background::Color(color(c.accent_bg)),
            );
            draw_label(
                renderer,
                b,
                r,
                Ink {
                    size: t.font.small,
                    font: UI_MEDIUM,
                    color: color(c.accent_text),
                    centred: true,
                },
                clip,
            );
            x += bw + t.space.xs;
        }
        if tab.closable {
            let r = self.close_rect(rect);
            if cursor.is_over(r) && !lifted {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: r,
                        border: Border {
                            radius: t.radius.s.into(),
                            ..Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    Background::Color(color(c.border_strong)),
                );
            }
            // Clipped like the labels: a tab that is cut off does not show a whole cross.
            renderer::Renderer::with_layer(renderer, clip, |renderer| {
                crate::ui::icon::draw(
                    renderer,
                    crate::ui::Name::Close,
                    r,
                    t.font.ui_size,
                    color(c.text_muted),
                );
            });
        }
        if !pill && active {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(
                        Point::new(rect.x + 4.0, rect.y + rect.height - 2.0),
                        Size::new((rect.width - 8.0).max(0.0), 2.0),
                    ),
                    ..renderer::Quad::default()
                },
                Background::Color(color(c.accent)),
            );
        }
        let _ = x;
    }
}

impl<'a, M: 'a> From<TabStrip<'a, M>> for Element<'a, M> {
    fn from(s: TabStrip<'a, M>) -> Self {
        Element::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(widths: &[f32], avail: f32) -> Strip {
        Strip {
            widths: widths.to_vec(),
            gap: 4.0,
            avail,
        }
    }

    #[test]
    fn positions_and_hit_tests() {
        let s = strip(&[50.0, 60.0, 70.0], 400.0);
        assert_eq!(s.total(), 50.0 + 60.0 + 70.0 + 8.0);
        assert_eq!((s.x_of(0), s.x_of(1), s.x_of(2)), (0.0, 54.0, 118.0));
        assert_eq!(s.index_at(0.0), Some(0));
        assert_eq!(s.index_at(52.0), None); // in the gap
        assert_eq!(s.index_at(54.0), Some(1));
        assert_eq!(s.index_at(187.9), Some(2));
        assert_eq!(s.index_at(188.0), None);
        assert_eq!(s.max_scroll(), 0.0);
    }

    #[test]
    fn scrolling_stays_inside_the_content_and_reveals_the_active_tab() {
        let s = strip(&[100.0; 10], 300.0); // total 1036
        assert_eq!(s.max_scroll(), 736.0);
        assert_eq!(s.clamp(-5.0), 0.0);
        assert_eq!(s.clamp(5000.0), 736.0);
        assert_eq!(s.clamp(f32::NAN), 0.0);
        // tab 5 lies at 520..620: from scroll 0 the end must come into view
        assert_eq!(s.reveal(0.0, 5), 620.0 - 300.0);
        // already visible: unchanged
        assert_eq!(s.reveal(400.0, 5), 400.0);
        // left of the view: its start
        assert_eq!(s.reveal(600.0, 2), 208.0);
        assert_eq!(s.reveal(0.0, 99), 0.0);
        // wider than the strip: its start wins (never past the end of the content)
        let wide = strip(&[500.0, 100.0], 300.0);
        assert_eq!(wide.reveal(0.0, 0), 0.0);
    }

    #[test]
    fn reorder_target_counts_the_centres_passed() {
        let s = strip(&[100.0, 100.0, 100.0], 600.0); // centres 50, 154, 258
        assert_eq!(s.target(0, 10.0), 0);
        assert_eq!(s.target(0, 160.0), 1);
        assert_eq!(s.target(0, 500.0), 2);
        assert_eq!(s.target(2, 10.0), 0);
        assert_eq!(s.target(2, 100.0), 1);
        assert_eq!(s.target(1, 300.0), 2);
        assert_eq!(s.target(1, 100.0), 1); // stays
                                           // The landing bar: half a gap before the first of the other tabs.
        assert_eq!(s.bar_x(2, 0), -2.0);
        assert_eq!(s.bar_x(0, 2), s.total());
    }

    #[test]
    fn moving_to_the_target_reorders_like_the_layout_expects() {
        // from/to semantics: remove at `from`, insert at `to` (what Vec::remove/insert do).
        let mut v = vec!['a', 'b', 'c', 'd'];
        let s = strip(&[100.0; 4], 800.0);
        let to = s.target(0, 320.0); // past the centres of b and c
        assert_eq!(to, 2);
        let x = v.remove(0);
        v.insert(to, x);
        assert_eq!(v, ['b', 'c', 'a', 'd']);
    }
}
