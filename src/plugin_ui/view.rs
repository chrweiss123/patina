// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws a [`UiState`] as iced widgets and turns what the user does into [`UiMsg`]s.
//!
//! Colours are design tokens (`tokens_iced`): the colour names of the WIT file map to the
//! tones of the token layer, nothing here is a colour value. Sizes are logical pixels of the
//! plugin, clamped to the limits of the WIT file and scaled with the interface (`dim`). Every
//! text goes through `present_view` (presentation mode masks it); the texts were cleaned of
//! control and bidi characters when the tree entered the [`UiState`].

use std::cell::Cell;
use std::rc::Rc;

use iced::widget::{
    button, column, container, grid, pick_list, responsive, rich_text, row, scrollable, stack,
    text_input as input_widget, Space,
};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Padding};
use patina_plugin_host::limits;
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_tokens::{Rgba, Tokens};

use super::state::{
    multi_cycle, multi_json, multi_state, Item, Node, Pick, Slot, UiState, MAX_DRAWN_ITEMS,
    MAX_DRAWN_NODES,
};
use crate::cleantext;
use crate::fonts;
use crate::i18n::{fill, tr, Lang};
use crate::icons::{self, Glyph};
use crate::present_view::{self, span, text, text_input};
use crate::theme::{self, dim};
use crate::tokens_iced::{self, color, tone_rgba, with_alpha, Tone};

/// The height of a button, input, select and segment (unscaled pixels).
const CONTROL_HEIGHT: f32 = 30.0;
/// The width of the colour stripe of a list item (unscaled pixels).
const STRIPE: f32 = 3.0;
/// The most a scroll inside a scroll takes (unscaled pixels).
const NESTED_HEIGHT: f32 = 360.0;
/// The height of a closed list item when the list names none (unscaled pixels).
const ITEM_HEIGHT: f32 = 56.0;

/// What the user did. The app gives it to [`UiState::update`], which records it and returns
/// the event for the plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum UiMsg {
    /// A button, tile, chip or badge.
    Click(Slot),
    /// The ✕ of a chip.
    Remove(Slot),
    /// A click on a list item without `expand`.
    ItemClick { list: String, key: String },
    /// A list item with `expand` was opened or closed.
    ItemToggle {
        list: String,
        key: String,
        open: bool,
    },
    /// Typing in an input; `debounce_ms` is the pause the node asks for before the `change`.
    Input {
        slot: Slot,
        text: String,
        debounce_ms: u32,
    },
    /// An option of a select or segment.
    Pick { slot: Slot, value: String },
    /// The new value of a multi.
    Multi { slot: Slot, value: wit::MultiValue },
    /// A collapsible section was opened or closed.
    Section { slot: Slot, open: bool },
    /// A check box was clicked: the state it should have now.
    Check { slot: Slot, checked: bool },
}

fn item_target(list: &str, key: &str) -> wit::UiTarget {
    wit::UiTarget {
        id: list.to_owned(),
        item: Some(wit::ItemRef {
            list_id: list.to_owned(),
            key: key.to_owned(),
        }),
    }
}

impl UiMsg {
    /// The event for the plugin. `None` for a node that is gone, and for a toggle of a node
    /// without `toggle-events` (a purely local change).
    pub fn to_event(&self, state: &UiState) -> Option<wit::UiEvent> {
        use wit::UiEvent as E;
        let change = |slot: &Slot, value: String| {
            state.find_slot(slot).map(|_| {
                E::Change(wit::UiChange {
                    target: slot.target(),
                    value,
                })
            })
        };
        match self {
            UiMsg::Click(slot) => state.find_slot(slot).map(|_| E::Click(slot.target())),
            UiMsg::Remove(slot) => state.find_slot(slot).map(|_| E::Remove(slot.target())),
            UiMsg::ItemClick { list, key } => state
                .item(list, key)
                .map(|_| E::Click(item_target(list, key))),
            UiMsg::ItemToggle { list, key, open } => state.list_events(list, key).then(|| {
                E::Toggle(wit::UiToggle {
                    target: item_target(list, key),
                    open: *open,
                })
            }),
            UiMsg::Input { slot, text, .. } => {
                let cut = cleantext::cut_bytes(text, limits::MAX_INPUT_VALUE);
                change(slot, cut.to_owned())
            }
            UiMsg::Pick { slot, value } => change(slot, value.clone()),
            UiMsg::Multi { slot, value } => change(slot, multi_json(value)),
            UiMsg::Check { slot, checked } => change(slot, checked.to_string()),
            UiMsg::Section { slot, open } => state.section_events(slot).then(|| {
                E::Toggle(wit::UiToggle {
                    target: slot.target(),
                    open: *open,
                })
            }),
        }
    }

    /// The pause (milliseconds) after which the `change` of a typed text is sent; a newer
    /// message of the same input replaces one that waits.
    pub fn debounce_ms(&self) -> Option<u32> {
        match self {
            UiMsg::Input { debounce_ms, .. } => Some((*debounce_ms).min(5000)),
            _ => None,
        }
    }
}

/// The room and the clock of a view.
#[derive(Clone, Copy, Debug)]
pub struct ViewCtx {
    /// The room the view has, in logical pixels.
    pub width: f32,
    pub height: f32,
    /// Unix seconds now: `since` shows the age against it.
    pub now: i64,
    pub tokens: &'static Tokens,
    pub lang: Lang,
}

impl ViewCtx {
    /// A view in `width` × `height` pixels with the tokens and language of the app.
    pub fn new(width: f32, height: f32, now: i64) -> Self {
        ViewCtx {
            width,
            height,
            now,
            tokens: tokens_iced::tokens(),
            lang: crate::i18n::language(),
        }
    }
}

/// What a node needs to know about where it is drawn.
#[derive(Clone)]
struct Cx<'a> {
    state: &'a UiState,
    ctx: ViewCtx,
    /// The list and key of the item the node is in.
    item: Option<(&'a str, &'a str)>,
    room: f32,
    in_row: bool,
    /// Inside a scroll: a `fill` height counts as `content`.
    scroll: bool,
    drawn: Rc<Cell<usize>>,
}

impl<'a> Cx<'a> {
    fn t(&self) -> &'static Tokens {
        self.ctx.tokens
    }

    fn slot(&self, id: &str) -> Slot {
        Slot::new(id, self.item)
    }
}

/// The tree of `state` drawn in the room of `ctx`. Wrap it in a scroll area where the tree
/// may be taller than the room.
pub fn view<'a>(state: &'a UiState, ctx: &ViewCtx) -> Element<'a, UiMsg> {
    let Some(root) = state.root() else {
        return Space::new().into();
    };
    let width = if ctx.width.is_finite() {
        ctx.width.clamp(0.0, limits::MAX_PIXELS)
    } else {
        0.0
    };
    let cx = Cx {
        state,
        ctx: *ctx,
        item: None,
        room: width,
        in_row: false,
        scroll: false,
        drawn: Rc::new(Cell::new(0)),
    };
    node_view(&cx, root)
}

// ---- Colours ----

fn tone_of(c: wit::Color) -> Tone {
    use wit::Color as C;
    match c {
        C::Default | C::Dim => Tone::Neutral,
        C::Accent => Tone::Accent,
        C::Success => Tone::Success,
        C::Warning | C::Orange => Tone::Orange,
        C::Danger => Tone::Red,
        C::Info => Tone::Info,
        C::Yellow => Tone::Yellow,
        C::Purple => Tone::Purple,
    }
}

/// The colour of text (and icons) in colour `c`.
fn ink_rgba(t: &Tokens, c: wit::Color) -> Rgba {
    match c {
        wit::Color::Default => t.color.text,
        wit::Color::Dim => t.color.text_muted,
        c => tone_rgba(t, tone_of(c)).1,
    }
}

fn ink(t: &Tokens, c: wit::Color) -> Color {
    color(ink_rgba(t, c))
}

/// The solid colour of `c` (dots, stripes, outlines).
fn solid(t: &Tokens, c: wit::Color) -> Color {
    match c {
        wit::Color::Default => color(t.color.text_muted),
        c => color(tone_rgba(t, tone_of(c)).2),
    }
}

/// The fill and the text colour of a soft element in colour `c`.
fn soft(t: &Tokens, c: wit::Color) -> (Rgba, Rgba) {
    let (bg, fg, _) = tone_rgba(t, tone_of(c));
    (bg, fg)
}

// ---- Sizes ----

fn px(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, limits::MAX_PIXELS)
    } else {
        0.0
    }
}

fn spacing(v: f32) -> f32 {
    dim::scaled(px(v).min(limits::MAX_SPACING))
}

fn length(l: &wit::Length, fill_by_default: bool) -> Length {
    match l {
        wit::Length::Auto if fill_by_default => Length::Fill,
        wit::Length::Auto | wit::Length::Content => Length::Shrink,
        wit::Length::Fill(n) => match (*n).clamp(1, 12) {
            1 => Length::Fill,
            n => Length::FillPortion(u16::from(n)),
        },
        wit::Length::Fixed(v) => Length::Fixed(dim::scaled(px(*v))),
    }
}

fn wide_by_default(kind: &wit::Kind) -> bool {
    use wit::Kind as K;
    matches!(
        kind,
        K::Row(_)
            | K::Column(_)
            | K::Grid(_)
            | K::Section(_)
            | K::KeyedList(_)
            | K::Separator
            | K::Input(_)
            | K::Select(_)
            | K::Segment(_)
            | K::Multi(_)
            | K::Scroll
    )
}

fn lengths(cx: &Cx<'_>, node: &Node) -> (Length, Length) {
    let width = length(&node.size.width, wide_by_default(&node.kind));
    let tall = matches!(node.kind, wit::Kind::Scroll);
    let height = match length(&node.size.height, tall) {
        Length::Fill | Length::FillPortion(_) if cx.scroll => Length::Shrink,
        height => height,
    };
    (width, height)
}

fn align_x(a: wit::Align) -> Alignment {
    match a {
        wit::Align::Start => Alignment::Start,
        wit::Align::Center => Alignment::Center,
        wit::Align::End => Alignment::End,
    }
}

// ---- Nodes ----

fn node_view<'a>(cx: &Cx<'a>, ix: usize) -> Element<'a, UiMsg> {
    let drawn = cx.drawn.get();
    cx.drawn.set(drawn.saturating_add(1));
    if drawn >= MAX_DRAWN_NODES {
        // One mark where the drawing stopped.
        return if drawn == MAX_DRAWN_NODES {
            hint(cx, "…")
        } else {
            Space::new().into()
        };
    }
    let Some(node) = cx.state.node(ix) else {
        return Space::new().into();
    };
    let t = cx.t();
    let (width, height) = lengths(cx, node);
    let inner = Cx {
        in_row: false,
        ..cx.clone()
    };
    let id = node.id.as_deref();
    let content: Element<'a, UiMsg> = match &node.kind {
        wit::Kind::Row(r) => {
            let kids = node.children.len().max(1) as f32;
            let row_cx = Cx {
                in_row: true,
                room: cx.room / kids,
                ..cx.clone()
            };
            let gap = spacing(r.stack.spacing);
            let line = row(node.children.iter().map(|&c| node_view(&row_cx, c)))
                .spacing(gap)
                .align_y(align_x(r.stack.align))
                .width(width)
                .height(height);
            let line: Element<'a, UiMsg> = if r.wrap {
                line.wrap().vertical_spacing(gap).into()
            } else {
                line.into()
            };
            framed(t, line, &r.stack, width, height)
        }
        wit::Kind::Column(s) => {
            let room = cx.room - 2.0 * dim::scaled(px(s.padding.horizontal));
            let col_cx = Cx { room, ..inner };
            let body = column(node.children.iter().map(|&c| node_view(&col_cx, c)))
                .spacing(spacing(s.spacing))
                .align_x(align_x(s.align))
                .width(width)
                .height(height);
            framed(t, body.into(), s, width, height)
        }
        wit::Kind::Grid(g) => {
            let (columns, min, gap) = (g.columns, g.min_column_width, g.spacing);
            let children = node.children.clone();
            let cells = move |room: f32| -> Element<'a, UiMsg> {
                let count = grid_columns(columns, min, room, gap);
                let cell_cx = Cx {
                    room: room / count as f32,
                    ..inner.clone()
                };
                // A cell is laid out at the full width of its column; the wrapper takes that width so that a
                // badge or a chip inside keeps the width of its content.
                grid(
                    children
                        .iter()
                        .map(|&c| container(node_view(&cell_cx, c)).into()),
                )
                .columns(count)
                .spacing(spacing(gap))
                .height(Length::Shrink)
                .into()
            };
            let body: Element<'a, UiMsg> = if min.is_some() {
                responsive(move |size| cells(size.width))
                    .width(Length::Fill)
                    .height(Length::Shrink)
                    .into()
            } else {
                cells(cx.room)
            };
            let stack = wit::Stack {
                spacing: 0.0,
                padding: wit::Padding {
                    vertical: 0.0,
                    horizontal: 0.0,
                },
                align: wit::Align::Start,
                frame: g.frame,
            };
            framed(
                t,
                container(body).width(width).height(height).into(),
                &stack,
                width,
                height,
            )
        }
        wit::Kind::Scroll => {
            let body: Element<'a, UiMsg> = match node.children.first() {
                Some(&c) => node_view(
                    &Cx {
                        scroll: true,
                        ..inner
                    },
                    c,
                ),
                None => Space::new().into(),
            };
            let area = scrollable(container(body).width(Length::Fill))
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style)
                .width(width);
            if cx.scroll {
                container(area.height(Length::Shrink))
                    .max_height(dim::scaled(NESTED_HEIGHT))
                    .into()
            } else {
                area.height(height).into()
            }
        }
        wit::Kind::Section(s) => section_view(cx, &inner, node, s, width, height),
        wit::Kind::Spacer => Space::new().width(width).height(height).into(),
        wit::Kind::Separator => separator(t, cx.in_row),
        wit::Kind::Text(n) => text_view(t, n, width),
        wit::Kind::Badge(b) => clickable(cx, badge_view(t, &b.text, b.color, width), id),
        wit::Kind::Chip(c) => chip_view(cx, id, c, width),
        wit::Kind::Tile(tile) => tile_view(cx, id, tile, width),
        wit::Kind::Icon(i) => icons::icon(glyph(&i.name), ink(t, i.color), icon_size(i.size)),
        wit::Kind::Button(b) => button_view(cx, id, b, width),
        wit::Kind::Since(s) => since_view(cx, s),
        wit::Kind::Input(i) => input_view(cx, id, i, width),
        wit::Kind::Select(s) => select_view(cx, node, s, width),
        wit::Kind::Segment(s) => segment_view(cx, node, s, width),
        wit::Kind::Multi(m) => multi_view(cx, node, m, width),
        wit::Kind::KeyedList(l) => list_view(&inner, node, l, width),
        wit::Kind::Checkbox(c) => checkbox_view(cx, id, c, width),
    };
    limits_of(content, node, width, height)
}

/// How many columns of a grid fit in `width` pixels.
fn grid_columns(columns: u16, min_column_width: Option<u16>, width: f32, gap: f32) -> usize {
    let columns = usize::from(columns.clamp(1, 12));
    let Some(least) = min_column_width else {
        return columns;
    };
    let (least, gap) = (dim::scaled(f32::from(least)), spacing(gap));
    let width = if width.is_finite() { width } else { 0.0 };
    let fit = ((width + gap) / (least + gap)).floor().max(1.0) as usize;
    fit.clamp(1, columns)
}

/// `content` within the min and max sizes of `node`.
fn limits_of<'a>(
    content: Element<'a, UiMsg>,
    node: &Node,
    width: Length,
    height: Length,
) -> Element<'a, UiMsg> {
    let size = &node.size;
    let mut content = content;
    if size.max_width.is_some() || size.max_height.is_some() {
        let mut boxed = container(content).width(width).height(height);
        if let Some(most) = size.max_width {
            boxed = boxed.max_width(dim::scaled(px(most)));
        }
        if let Some(most) = size.max_height {
            boxed = boxed.max_height(dim::scaled(px(most))).clip(true);
        }
        content = boxed.into();
    }
    // A spacer as wide (high) as the least beside the content: the column (row) is at least
    // that wide (high) while the room allows it.
    if let Some(least) = size.min_width {
        content = column![
            content,
            Space::new()
                .width(Length::Fixed(dim::scaled(px(least))))
                .height(Length::Fixed(0.0))
        ]
        .width(width)
        .height(height)
        .into();
    }
    if let Some(least) = size.min_height {
        content = row![
            content,
            Space::new()
                .width(Length::Fixed(0.0))
                .height(Length::Fixed(dim::scaled(px(least))))
        ]
        .width(width)
        .height(height)
        .into();
    }
    content
}

fn hint<'a>(cx: &Cx<'_>, label: impl text::IntoFragment<'a>) -> Element<'a, UiMsg> {
    text(label)
        .size(dim::font_small())
        .color(color(cx.t().color.text_muted))
        .into()
}

/// `content` with the padding and frame of `stack`.
fn framed<'a>(
    t: &'static Tokens,
    content: Element<'a, UiMsg>,
    stack: &wit::Stack,
    width: Length,
    height: Length,
) -> Element<'a, UiMsg> {
    let padding = Padding::from([
        dim::scaled(px(stack.padding.vertical).min(limits::MAX_SPACING)),
        dim::scaled(px(stack.padding.horizontal).min(limits::MAX_SPACING)),
    ]);
    if stack.frame == wit::Frame::None && padding == Padding::ZERO {
        return content;
    }
    let frame = stack.frame;
    container(content)
        .padding(padding)
        .width(width)
        .height(height)
        .style(move |_| frame_style(t, frame, false))
        .into()
}

fn frame_style(t: &Tokens, frame: wit::Frame, active: bool) -> container::Style {
    let radius = dim::radius_button();
    match frame {
        wit::Frame::None => container::Style::default(),
        wit::Frame::Card => container::Style {
            background: Some(Background::Color(color(t.color.surface_raised))),
            border: Border {
                radius: radius.into(),
                width: dim::border_width(),
                color: color(if active {
                    t.color.accent
                } else {
                    t.color.border
                }),
            },
            ..container::Style::default()
        },
        wit::Frame::Inset => container::Style {
            background: Some(Background::Color(color(t.color.bg))),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        },
    }
}

fn separator<'a>(t: &Tokens, vertical: bool) -> Element<'a, UiMsg> {
    let line = color(t.color.border);
    let rule = container(Space::new()).style(move |_| container::Style {
        background: Some(Background::Color(line)),
        ..container::Style::default()
    });
    if vertical {
        rule.width(Length::Fixed(dim::border_width()))
            .height(Length::Fixed(dim::scaled(16.0)))
            .into()
    } else {
        rule.width(Length::Fill)
            .height(Length::Fixed(dim::border_width()))
            .into()
    }
}

fn section_view<'a>(
    cx: &Cx<'a>,
    inner: &Cx<'a>,
    node: &'a Node,
    s: &'a wit::Section,
    width: Length,
    height: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let muted = color(t.color.text_muted);
    let id = node.id.as_deref().filter(|_| s.collapsible);
    let slot = id.map(|id| cx.slot(id));
    let open = slot
        .as_ref()
        .is_none_or(|slot| cx.state.section_open(slot, s.open));
    let title = |title: &str| -> Element<'a, UiMsg> {
        text(title.to_uppercase())
            .size(dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .color(muted)
            .into()
    };
    let mut parts: Vec<Element<'a, UiMsg>> = Vec::new();
    match (slot, s.title.as_deref()) {
        (Some(slot), label) => {
            let arrow = if open {
                crate::ui::Name::ChevronDown
            } else {
                crate::ui::Name::ChevronRight
            };
            let mut head = row![crate::ui::icon(arrow, 12.0, muted)]
                .spacing(dim::space_xs())
                .align_y(Alignment::Center);
            if let Some(label) = label {
                // Masked before the capitals: the masking may not know them.
                head = head.push(title(&present_view::shown(label)));
            }
            parts.push(
                button(head)
                    .padding([dim::space_xxs(), dim::space_xs()])
                    .on_press(UiMsg::Section { slot, open: !open })
                    .style(ghost_style(t, dim::radius_small()))
                    .into(),
            );
        }
        (None, Some(label)) => parts.push(title(&present_view::shown(label))),
        (None, None) => {}
    }
    if open {
        parts.extend(node.children.iter().map(|&c| node_view(inner, c)));
    }
    column(parts)
        .spacing(dim::space_m())
        .width(width)
        .height(height)
        .into()
}

/// A badge or tile with an id: a click is a `click` event.
fn clickable<'a>(cx: &Cx<'a>, content: Element<'a, UiMsg>, id: Option<&str>) -> Element<'a, UiMsg> {
    match id {
        Some(id) => button(content)
            .padding(0)
            .on_press(UiMsg::Click(cx.slot(id)))
            .style(ghost_style(cx.t(), dim::radius_button()))
            .into(),
        None => content,
    }
}

/// A button with no fill that shows a faint one when hovered.
fn ghost_style(
    t: &'static Tokens,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then_some(Background::Color(color(t.color.selected))),
            text_color: color(t.color.text),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

// ---- Text ----

/// One piece of a text with how it is drawn.
#[derive(Clone)]
struct Piece {
    text: String,
    size: f32,
    font: Font,
    color: Color,
    /// How much wider than the plain font the piece is (bold, mono), for cutting.
    stretch: f32,
    strike: bool,
}

fn pieces(t: &Tokens, spans: &[wit::Span]) -> Vec<Piece> {
    let make = |s: &wit::Span, text: String| {
        let size = if s.large {
            dim::font_heading()
        } else if s.small {
            dim::font_small()
        } else {
            dim::font_ui()
        };
        let base = ink_rgba(t, s.color);
        let tint = match (s.dim, s.color) {
            (true, wit::Color::Default) => t.color.text_muted,
            _ => base,
        };
        let c = if s.dim && s.color != wit::Color::Default {
            with_alpha(tint, 0.7)
        } else {
            color(tint)
        };
        Piece {
            text,
            size,
            font: if s.mono {
                fonts::TERMINAL_FONT
            } else if s.bold {
                fonts::UI_SEMIBOLD
            } else {
                fonts::UI_FONT
            },
            color: c,
            stretch: if s.bold || s.mono { 1.08 } else { 1.0 },
            strike: s.strike,
        }
    };
    // Masked as one text; if the masking changes it, the masked text whole in the first
    // span's style (nothing leaks across a span border).
    let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
    let masked = present_view::shown(joined.as_str());
    if masked != joined {
        return spans
            .first()
            .map(|s| vec![make(s, masked.into_owned())])
            .unwrap_or_default();
    }
    spans.iter().map(|s| make(s, s.text.clone())).collect()
}

fn fit_pieces(pieces: &[Piece], room: f32) -> Vec<Piece> {
    let mut left = room.max(0.0);
    let mut fitted = Vec::new();
    for p in pieces {
        let wide = crate::titlebar::text_width(&p.text, p.size) * p.stretch;
        if wide <= left {
            left -= wide;
            fitted.push(p.clone());
            continue;
        }
        let cut = crate::titlebar::fit_title(&p.text, left / p.stretch, p.size);
        fitted.push(Piece {
            text: cut,
            ..p.clone()
        });
        return fitted;
    }
    fitted
}

fn pieces_widget<'a, M: 'a>(
    parts: Vec<Piece>,
    wrapping: present_view::text::Wrapping,
    width: Length,
    align: iced::alignment::Horizontal,
) -> Element<'a, M> {
    // Only a rich text can be struck through.
    if let [p] = parts.as_slice() {
        if !p.strike {
            return text(p.text.clone())
                .size(p.size)
                .font(p.font)
                .color(p.color)
                .wrapping(wrapping)
                .width(width)
                .align_x(align)
                .into();
        }
    }
    let spans: Vec<iced::widget::text::Span<'a, (), Font>> = parts
        .into_iter()
        .map(|p| {
            span(p.text)
                .size(p.size)
                .font(p.font)
                .color(p.color)
                .strikethrough(p.strike)
        })
        .collect();
    rich_text(spans)
        .wrapping(wrapping)
        .width(width)
        .align_x(align)
        .into()
}

/// One line of styled spans (a line of a hover card), masked in presentation mode.
pub fn spans_line<'a, M: 'a>(spans: &[wit::Span]) -> Element<'a, M> {
    pieces_widget(
        pieces(crate::tokens_iced::tokens(), spans),
        present_view::text::Wrapping::Word,
        Length::Shrink,
        iced::alignment::Horizontal::Left,
    )
}

fn text_view<'a>(t: &Tokens, n: &wit::TextNode, width: Length) -> Element<'a, UiMsg> {
    use present_view::text::Wrapping;
    let parts = pieces(t, &n.spans);
    let align = match n.align {
        wit::Align::Start => iced::alignment::Horizontal::Left,
        wit::Align::Center => iced::alignment::Horizontal::Center,
        wit::Align::End => iced::alignment::Horizontal::Right,
    };
    let size = parts
        .iter()
        .map(|p| p.size)
        .fold(dim::font_small(), f32::max);
    let line = (size * 1.3).ceil();
    let max_lines = n.max_lines.map(|l| l.clamp(1, 100));
    match (n.wrap, max_lines) {
        (wit::Wrap::Word, None) => pieces_widget(parts, Wrapping::Word, width, align),
        (wit::Wrap::None, _) => {
            container(pieces_widget(parts, Wrapping::None, Length::Shrink, align))
                .width(width)
                .clip(true)
                .into()
        }
        (wrap, most) => {
            // Cut where the room ends ("…" at the end of the last line shown).
            let lines = if wrap == wit::Wrap::Ellipsis {
                1
            } else {
                most.unwrap_or(1).max(1)
            };
            let wrapping = if lines == 1 {
                Wrapping::None
            } else {
                Wrapping::Word
            };
            let cut = responsive(move |size| {
                let slack = if lines == 1 { 1.0 } else { 0.9 };
                let fitted = fit_pieces(&parts, size.width * f32::from(lines) * slack);
                pieces_widget(fitted, wrapping, Length::Fill, align)
            })
            .width(width)
            .height(Length::Shrink);
            container(cut)
                .width(width)
                .max_height(line * f32::from(lines) + 1.0)
                .clip(true)
                .into()
        }
    }
}

// ---- Small elements ----

/// A pill as wide as its text, or as `width` with the text centred.
fn badge_view<'a>(t: &Tokens, label: &str, c: wit::Color, width: Length) -> Element<'a, UiMsg> {
    let (bg, fg) = soft(t, c);
    let (bg, fg) = (color(bg), color(fg));
    let label = text(label.to_owned())
        .size(dim::font_small())
        .font(fonts::UI_MEDIUM)
        .wrapping(present_view::text::Wrapping::None);
    container(label)
        .padding([dim::space_xs(), dim::space_m()])
        .width(width)
        .align_x(Alignment::Center)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(fg),
            border: Border {
                radius: dim::radius_pill().into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A check box with its label: the state is the plugin's; a click asks for the other one.
fn checkbox_view<'a>(
    cx: &Cx<'a>,
    id: Option<&str>,
    c: &wit::Checkbox,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let content = row![
        crate::overlay::checkbox_mark(c.checked),
        text(c.label.clone())
            .size(dim::font_ui())
            .color(color(t.color.text))
            .wrapping(present_view::text::Wrapping::Word)
    ]
    .spacing(dim::space_s())
    .align_y(Alignment::Center);
    let checked = !c.checked;
    button(content)
        .padding([dim::space_xs(), dim::space_s()])
        .width(width)
        .on_press_maybe(id.map(|id| UiMsg::Check {
            slot: cx.slot(id),
            checked,
        }))
        .style(ghost_style(t, dim::radius_button()))
        .into()
}

fn chip_view<'a>(
    cx: &Cx<'a>,
    id: Option<&str>,
    c: &wit::Chip,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let (fill_rgba, strong) = soft(t, c.color);
    let (fill_c, strong_c) = (color(fill_rgba), color(strong));
    let fg = if c.active {
        strong_c
    } else if c.dashed {
        color(t.color.text_muted)
    } else {
        color(t.color.text)
    };
    let mut content = row![text(c.label.clone())
        .size(dim::font_small())
        .font(fonts::UI_MEDIUM)
        .color(fg)
        .wrapping(present_view::text::Wrapping::None)]
    .spacing(dim::space_xs())
    .align_y(Alignment::Center);
    if c.removable {
        content = content.push(crate::tip::tip(
            button(crate::ui::icon(crate::ui::Name::Close, 12.0, fg))
                .padding([0.0, dim::space_xxs()])
                .on_press_maybe(id.map(|id| UiMsg::Remove(cx.slot(id))))
                .style(ghost_style(t, dim::radius_small())),
            tr("Remove"),
            crate::tip::Position::Bottom,
        ));
    }
    let (active, dashed) = (c.active, c.dashed);
    button(content)
        .padding([dim::space_xs(), dim::space_m()])
        .width(width)
        .clip(true)
        .on_press_maybe(id.map(|id| UiMsg::Click(cx.slot(id))))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if active {
                Some(fill_c)
            } else if hovered {
                Some(color(t.color.selected))
            } else {
                None
            };
            button::Style {
                background: background.map(Background::Color),
                text_color: fg,
                border: Border {
                    radius: dim::radius_pill().into(),
                    width: dim::border_width(),
                    // iced draws no dashed border: an "add" chip has a fainter one.
                    color: if active {
                        with_alpha(strong, 0.5)
                    } else if dashed {
                        with_alpha(t.color.border, 0.6)
                    } else {
                        color(t.color.border)
                    },
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn dot<'a>(c: Color) -> Element<'a, UiMsg> {
    let size = dim::scaled(8.0);
    container(Space::new())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| container::Style {
            background: Some(Background::Color(c)),
            border: Border {
                radius: (size / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The dot of an option colour (none for the default colour).
fn choice_dot<'a>(t: &Tokens, c: Option<wit::Color>) -> Option<Element<'a, UiMsg>> {
    match c? {
        wit::Color::Default => None,
        c => Some(dot(solid(t, c))),
    }
}

fn tile_view<'a>(
    cx: &Cx<'a>,
    id: Option<&str>,
    tile: &wit::Tile,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let alpha = if tile.dim { 0.55 } else { 1.0 };
    let mut head = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
    if tile.color != wit::Color::Default {
        let s = solid(t, tile.color);
        head = head.push(dot(Color {
            a: s.a * alpha,
            ..s
        }));
    }
    let faint = with_alpha(t.color.text_muted, alpha);
    let caption = move |shown: String| {
        text(shown)
            .size(dim::font_small())
            .color(faint)
            .wrapping(present_view::text::Wrapping::None)
    };
    // A tile as wide as its label shows it whole; a narrower one cuts it with "…" where the
    // room ends (masked first, so a cut never shows a part of a host name).
    head = if width == Length::Shrink {
        head.push(caption(tile.label.clone()))
    } else {
        let masked = present_view::shown(tile.label.as_str()).into_owned();
        head.push(
            responsive(move |size| {
                caption(crate::titlebar::fit_title(
                    &masked,
                    size.width,
                    dim::font_small(),
                ))
                .into()
            })
            .width(Length::Fill)
            .height(Length::Shrink),
        )
    };
    let body = column![
        head,
        text(tile.value.clone())
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .color(with_alpha(t.color.text, alpha))
            .wrapping(present_view::text::Wrapping::None),
    ]
    .spacing(dim::space_xxs());
    let (strong, active) = (solid(t, tile.color), tile.active);
    let card = container(body)
        .padding(dim::space_s())
        .width(width)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(t.color.surface_raised))),
            border: Border {
                radius: dim::radius_button().into(),
                width: dim::border_width(),
                color: if active {
                    strong
                } else {
                    color(t.color.border)
                },
            },
            ..container::Style::default()
        });
    clickable(cx, card.into(), id)
}

fn icon_size(size: wit::IconSize) -> f32 {
    dim::scaled(match size {
        wit::IconSize::Small => 12.0,
        wit::IconSize::Normal => 16.0,
        wit::IconSize::Large => 20.0,
    })
}

/// The glyph of an icon name (the fixed list of the WIT file); a name not in it gets a
/// neutral list glyph.
pub(super) fn glyph(name: &str) -> Glyph {
    match name {
        "alert" => Glyph::Warning,
        "arrow-down" => Glyph::ArrowDown,
        "arrow-up" => Glyph::ArrowUp,
        "battery" => Glyph::Battery,
        "bell" => Glyph::Bell,
        "bolt" => Glyph::Bolt,
        "check" => Glyph::Check,
        "chevron-down" => Glyph::ChevronDown,
        "clock" => Glyph::Clock,
        "close" => Glyph::Close,
        "copy" => Glyph::Copy,
        "cpu" => Glyph::Cpu,
        "disk" => Glyph::Disk,
        "eye" => Glyph::Eye,
        "fan" => Glyph::Fan,
        "gauge" => Glyph::Gauge,
        "gear" => Glyph::Gear,
        "hourglass" => Glyph::Hourglass,
        "keyboard" => Glyph::Keyboard,
        "lock" => Glyph::Lock,
        "memory" => Glyph::Memory,
        "pencil" => Glyph::Pencil,
        "pin" => Glyph::Pin,
        "plus" => Glyph::Plus,
        "prompt" | "terminal" => Glyph::Prompt,
        "refresh" | "swap" => Glyph::Swap,
        "rule" => Glyph::Rule,
        "search" => Glyph::Search,
        "server" => Glyph::Server,
        "shield" => Glyph::Shield,
        "sparkle" => Glyph::Sparkle,
        "thermometer" => Glyph::Thermometer,
        "tunnel" => Glyph::Tunnel,
        _ => Glyph::List,
    }
}

// ---- Buttons ----

/// The fill, the text and the hover fill of a button.
struct Look {
    fill: Option<Rgba>,
    text: Rgba,
    hover: Rgba,
}

fn button_look(t: &Tokens, style: wit::ButtonStyle, look: wit::ButtonLook) -> Look {
    let c = &t.color;
    let (tone, solid_fill, solid_text) = match style {
        wit::ButtonStyle::Secondary => (Tone::Neutral, c.surface_raised, c.text),
        wit::ButtonStyle::Primary => (Tone::Accent, c.accent, c.on_accent),
        wit::ButtonStyle::Danger => (Tone::Red, c.red, c.on_accent),
    };
    let (soft_fill, soft_text, strong) = tone_rgba(t, tone);
    match look {
        wit::ButtonLook::Solid => Look {
            fill: Some(solid_fill),
            text: solid_text,
            hover: c.selected,
        },
        wit::ButtonLook::Soft => Look {
            fill: Some(soft_fill),
            text: soft_text,
            hover: c.selected,
        },
        wit::ButtonLook::Ghost => Look {
            fill: None,
            text: if tone == Tone::Neutral {
                c.text_muted
            } else {
                strong
            },
            hover: c.selected,
        },
    }
}

fn button_view<'a>(
    cx: &Cx<'a>,
    id: Option<&str>,
    b: &wit::Button,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let look = button_look(t, b.style, b.look);
    let (text_c, solid_c) = (color(look.text), look.fill.map(color));
    let hover = color(look.hover);
    let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
    if let Some(name) = &b.icon {
        content = content.push(icons::icon(glyph(name), text_c, dim::scaled(14.0)));
    }
    if let Some(label) = &b.label {
        content = content.push(
            text(label.clone())
                .size(dim::font_ui())
                .font(fonts::UI_MEDIUM)
                .wrapping(present_view::text::Wrapping::None),
        );
    }
    let pad = if b.label.is_some() {
        dim::space_l()
    } else {
        dim::space_s()
    };
    let press = id.map(|id| UiMsg::Click(cx.slot(id)));
    let enabled = press.is_some();
    button(container(content).center_y(Length::Fill))
        .padding([0.0, pad])
        .height(Length::Fixed(dim::scaled(CONTROL_HEIGHT)))
        .width(width)
        .on_press_maybe(press)
        .style(move |_, status| {
            let hovered =
                enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
            let alpha = if enabled { 1.0 } else { 0.5 };
            let fill = if hovered { Some(hover) } else { solid_c };
            button::Style {
                background: fill.map(|c| {
                    Background::Color(Color {
                        a: c.a * alpha,
                        ..c
                    })
                }),
                text_color: Color {
                    a: text_c.a * alpha,
                    ..text_c
                },
                border: Border {
                    radius: dim::radius_button().into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

// ---- Since ----

/// The age of something `seconds` old, short: "12 s", "3 min", "1 h", "2 d" ("2 T").
fn age(seconds: i64, lang: Lang) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3_600 {
        format!("{} min", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} h", seconds / 3_600)
    } else {
        let days = seconds / 86_400;
        match lang {
            Lang::En => format!("{days} d"),
            Lang::De => format!("{days} T"),
        }
    }
}

/// "2025-12-23 14:05" in local time.
fn local_time(unix: i64) -> String {
    let unix = u64::try_from(unix).unwrap_or(0);
    let (year, month, day, hour, minute, _) =
        crate::clock::civil_at(unix, crate::clock::local_offset(unix));
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn since_view<'a>(cx: &Cx<'a>, s: &wit::Since) -> Element<'a, UiMsg> {
    let t = cx.t();
    let shown = age(cx.ctx.now.saturating_sub(s.at), cx.ctx.lang);
    let shown = match s.prefix.as_deref() {
        Some(p) if p.ends_with(char::is_whitespace) => format!("{p}{shown}"),
        Some(p) if !p.is_empty() => format!("{p} {shown}"),
        _ => shown,
    };
    let c = match (s.dim, s.color) {
        (true, wit::Color::Default) => color(t.color.text_muted),
        (true, c) => with_alpha(ink_rgba(t, c), 0.7),
        (false, c) => ink(t, c),
    };
    let size = if s.small {
        dim::font_small()
    } else {
        dim::font_ui()
    };
    let label = text(shown)
        .size(size)
        .font(if s.bold {
            fonts::UI_SEMIBOLD
        } else {
            fonts::UI_FONT
        })
        .color(c)
        .wrapping(present_view::text::Wrapping::None);
    crate::tip::tip(
        label,
        local_time(s.at),
        iced::widget::tooltip::Position::Bottom,
    )
}

// ---- Inputs ----

fn input_view<'a>(
    cx: &Cx<'a>,
    id: Option<&str>,
    i: &'a wit::Input,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let slot = id.map(|id| cx.slot(id));
    let shown = slot
        .as_ref()
        .map_or(i.value.as_str(), |slot| cx.state.typed(slot, &i.value));
    let icon = i.icon.as_deref().map(glyph);
    let left = dim::space_l() + icon.map_or(0.0, |_| dim::scaled(20.0));
    let mut field = text_input(i.placeholder.as_deref().unwrap_or_default(), shown)
        .size(dim::font_ui())
        .padding(Padding {
            top: dim::scaled(7.0),
            bottom: dim::scaled(7.0),
            left,
            right: dim::space_l(),
        })
        .width(width)
        .style(input_style(t));
    if let Some(slot) = slot {
        let debounce_ms = i.debounce_ms.unwrap_or(0).min(5000);
        field = field.on_input(move |text| UiMsg::Input {
            slot: slot.clone(),
            text,
            debounce_ms,
        });
    }
    let Some(icon) = icon else {
        return field.into();
    };
    let mark = container(icons::icon(
        icon,
        color(t.color.text_muted),
        dim::scaled(14.0),
    ))
    .padding([0.0, dim::space_l()])
    .center_y(Length::Fill);
    stack![field, mark].width(width).into()
}

fn input_style(
    t: &'static Tokens,
) -> impl Fn(&iced::Theme, input_widget::Status) -> input_widget::Style {
    move |_, status| {
        let c = &t.color;
        let line = match status {
            input_widget::Status::Focused { .. } => c.accent,
            input_widget::Status::Hovered => c.border_strong,
            _ => c.border,
        };
        input_widget::Style {
            background: Background::Color(color(c.surface)),
            border: Border {
                radius: dim::radius_button_large().into(),
                width: dim::border_width(),
                color: color(line),
            },
            icon: color(c.text_muted),
            placeholder: color(c.text_muted),
            value: color(c.text),
            selection: with_alpha(c.accent, 0.35),
        }
    }
}

/// An option of a select as the pick list shows it (masked while presenting).
#[derive(Clone, Debug, PartialEq)]
struct Choice<'a> {
    value: &'a str,
    label: &'a str,
}

impl std::fmt::Display for Choice<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&present_view::shown(self.label))
    }
}

fn select_view<'a>(
    cx: &Cx<'a>,
    node: &'a Node,
    s: &'a wit::Select,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let slot = node.id.as_deref().map(|id| cx.slot(id));
    let value = match &slot {
        Some(slot) => cx.state.picked(slot, &node.kind),
        None => Pick::One(s.value.clone()),
    };
    let current_value = match &value {
        Pick::One(v) => v.as_deref(),
        Pick::Many(_) => None,
    };
    let options: Vec<Choice<'a>> = s
        .options
        .iter()
        .map(|c| Choice {
            value: &c.value,
            label: &c.label,
        })
        .collect();
    let chosen = s
        .options
        .iter()
        .position(|c| Some(c.value.as_str()) == current_value);
    let current = chosen.and_then(|at| options.get(at).cloned());
    let list = pick_list(options, current, move |pick: Choice<'a>| match &slot {
        Some(slot) => UiMsg::Pick {
            slot: slot.clone(),
            value: pick.value.to_owned(),
        },
        // A select without an id cannot send; the pick is a click on nothing.
        None => UiMsg::Click(Slot::new("", None)),
    })
    .placeholder(present_view::shown(s.placeholder.as_deref().unwrap_or_default()).into_owned())
    .width(if width == Length::Shrink {
        Length::Shrink
    } else {
        Length::Fill
    })
    .text_size(dim::font_ui())
    .padding([dim::scaled(7.0), dim::space_l()])
    .style(move |_, status| pick_style(t, status))
    .menu_style(move |_| menu_style(t));
    // The pick list draws text only: the chosen option's colour is a dot before it.
    match chosen.and_then(|at| choice_dot(t, s.options.get(at).and_then(|c| c.color))) {
        Some(dot) => row![dot, list]
            .spacing(dim::space_s())
            .align_y(Alignment::Center)
            .width(width)
            .into(),
        None => container(list).width(width).into(),
    }
}

fn pick_style(t: &Tokens, status: pick_list::Status) -> pick_list::Style {
    let c = &t.color;
    let line = match status {
        pick_list::Status::Active => c.border,
        pick_list::Status::Hovered => c.border_strong,
        pick_list::Status::Opened { .. } => c.accent,
    };
    pick_list::Style {
        text_color: color(c.text),
        placeholder_color: color(c.text_muted),
        handle_color: color(c.text_muted),
        background: Background::Color(color(c.surface)),
        border: Border {
            radius: dim::radius_button().into(),
            width: dim::border_width(),
            color: color(line),
        },
    }
}

fn menu_style(t: &Tokens) -> iced::overlay::menu::Style {
    let c = &t.color;
    iced::overlay::menu::Style {
        background: Background::Color(color(c.surface_raised)),
        border: Border {
            radius: dim::radius_button().into(),
            width: dim::border_width(),
            color: color(c.border),
        },
        text_color: color(c.text),
        selected_text_color: color(c.on_accent),
        selected_background: Background::Color(color(c.accent)),
        shadow: iced::Shadow::default(),
    }
}

fn segment_view<'a>(
    cx: &Cx<'a>,
    node: &'a Node,
    s: &'a wit::Segment,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let slot = node.id.as_deref().map(|id| cx.slot(id));
    let value = match &slot {
        Some(slot) => cx.state.picked(slot, &node.kind),
        None => Pick::One(s.value.clone()),
    };
    let current = match &value {
        Pick::One(v) => v.as_deref(),
        Pick::Many(_) => None,
    };
    let parts = s.options.iter().map(|choice| {
        let on = current == Some(choice.value.as_str());
        let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
        if let Some(dot) = choice_dot(t, choice.color) {
            content = content.push(dot);
        }
        content = content.push(
            text(choice.label.clone())
                .size(dim::font_small())
                .wrapping(present_view::text::Wrapping::None),
        );
        button(content)
            .padding([dim::space_xs(), dim::space_m()])
            .on_press_maybe(slot.as_ref().map(|slot| UiMsg::Pick {
                slot: slot.clone(),
                value: choice.value.clone(),
            }))
            .style(chip_button_style(t, on, dim::radius_button()))
            .into()
    });
    container(row(parts).spacing(dim::space_xxs()).wrap())
        .width(width)
        .into()
}

/// A toggle-like button: `Some(true)` filled in the accent, `Some(false)` in red, `None`
/// neutral.
fn chip_button_style(
    t: &'static Tokens,
    on: impl Into<Option<bool>> + Copy,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let c = &t.color;
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (fill, fg) = match on.into() {
            Some(true) => (c.accent_bg, c.accent_text),
            Some(false) => (c.red_bg, c.red_text),
            None => (
                if hovered {
                    c.selected
                } else {
                    c.surface_raised
                },
                c.text,
            ),
        };
        button::Style {
            background: Some(Background::Color(color(fill))),
            text_color: color(fg),
            border: Border {
                radius: radius.into(),
                width: dim::border_width(),
                color: color(c.border),
            },
            ..button::Style::default()
        }
    }
}

fn multi_view<'a>(
    cx: &Cx<'a>,
    node: &'a Node,
    m: &'a wit::Multi,
    width: Length,
) -> Element<'a, UiMsg> {
    let t = cx.t();
    let slot = node.id.as_deref().map(|id| cx.slot(id));
    let value = match &slot {
        Some(slot) => match cx.state.picked(slot, &node.kind) {
            Pick::Many(v) => v,
            Pick::One(_) => m.value.clone(),
        },
        None => m.value.clone(),
    };
    let chips = m.options.iter().map(|choice| {
        let state = multi_state(&value, &choice.value);
        let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
        // Included or left out: the mark in the chip's own text colour (chip_button_style).
        let mark = match state {
            Some(true) => Some((crate::ui::Name::Check, t.color.accent_text)),
            Some(false) => Some((crate::ui::Name::Close, t.color.red_text)),
            None => None,
        };
        if let Some((name, fg)) = mark {
            content = content.push(crate::ui::icon(name, 12.0, color(fg)));
        }
        if let Some(dot) = choice_dot(t, choice.color) {
            content = content.push(dot);
        }
        content = content.push(
            text(present_view::shown(choice.label.as_str()))
                .size(dim::font_small())
                .wrapping(present_view::text::Wrapping::None),
        );
        let press = slot.as_ref().map(|slot| UiMsg::Multi {
            slot: slot.clone(),
            value: multi_cycle(&value, &m.options, &choice.value),
        });
        button(content)
            .padding([dim::space_xs(), dim::space_m()])
            .on_press_maybe(press)
            .style(chip_button_style(t, state, dim::radius_pill()))
            .into()
    });
    container(row(chips).spacing(dim::space_xs()).wrap())
        .width(width)
        .into()
}

// ---- Lists ----

/// A keyed list: at most [`MAX_DRAWN_ITEMS`] items, then one row that says how many are left.
fn list_view<'a>(
    cx: &Cx<'a>,
    node: &'a Node,
    l: &'a wit::ListNode,
    width: Length,
) -> Element<'a, UiMsg> {
    let Some(list_id) = node.id.as_deref() else {
        return Space::new().into();
    };
    if node.items.is_empty() {
        let empty = l
            .empty
            .clone()
            .unwrap_or_else(|| tr("Nothing to show.").to_owned());
        return hint(cx, empty);
    }
    let gap = spacing(l.spacing.unwrap_or(8.0));
    let height = dim::scaled(f32::from(
        l.item_height.unwrap_or(ITEM_HEIGHT as u16).clamp(24, 400),
    ));
    let room = cx.room - dim::scaled(2.0 * STRIPE);
    let mut parts: Vec<Element<'a, UiMsg>> = node
        .items
        .iter()
        .take(MAX_DRAWN_ITEMS)
        .map(|item| item_view(&Cx { room, ..cx.clone() }, list_id, item, height))
        .collect();
    let more = node.items.len().saturating_sub(MAX_DRAWN_ITEMS);
    if more > 0 {
        parts.push(hint(
            cx,
            fill(tr("{count} more"), &[("count", &more.to_string())]),
        ));
    }
    column(parts).spacing(gap).width(width).into()
}

/// One list item as a card: the colour stripe and its node (exactly `height` high; a click
/// opens it or is a `click`), below it `expand` while open.
fn item_view<'a>(cx: &Cx<'a>, list: &'a str, item: &'a Item, height: f32) -> Element<'a, UiMsg> {
    let t = cx.t();
    let open = cx.state.item_open(list, item);
    let inner = Cx {
        item: Some((list, item.key.as_str())),
        in_row: false,
        scroll: false,
        ..cx.clone()
    };
    let stripe = item.color.map(|c| solid(t, c));
    let mark = container(Space::new())
        .width(Length::Fixed(dim::scaled(STRIPE)))
        .height(Length::Fixed(height * 0.6))
        .style(move |_| container::Style {
            background: stripe.map(Background::Color),
            border: Border {
                radius: dim::scaled(2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let body = container(node_view(&inner, item.node))
        .width(Length::Fill)
        .center_y(Length::Fixed(height))
        .clip(true);
    let message = if item.expand.is_some() {
        UiMsg::ItemToggle {
            list: list.to_owned(),
            key: item.key.clone(),
            open: !open,
        }
    } else {
        UiMsg::ItemClick {
            list: list.to_owned(),
            key: item.key.clone(),
        }
    };
    let head = button(
        row![mark, body]
            .spacing(dim::space_s())
            .align_y(Alignment::Center),
    )
    .on_press(message)
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .padding([0.0, dim::space_s()])
    .style(ghost_style(t, dim::radius_button()));
    let mut card = column![head].width(Length::Fill);
    if let (true, Some(expand)) = (open, item.expand) {
        card = card.push(
            container(node_view(&inner, expand))
                .padding([dim::space_s(), dim::space_l()])
                .width(Length::Fill),
        );
    }
    container(card)
        .width(Length::Fill)
        .clip(true)
        .style(move |_| frame_style(t, wit::Frame::Card, open))
        .into()
}
