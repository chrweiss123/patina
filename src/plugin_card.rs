// SPDX-License-Identifier: GPL-3.0-or-later
//! The cards of plugins on a host name under the pointer (API 4, `plugin/extend.rs`), as a
//! pane draws them (`view.rs`) right below or above the host name, never over it: each card's
//! head (the plugin's title and the card's title) in its colour, its lines, and (API 5) a row
//! of its buttons. Every text is masked in presentation mode before it is cut.
//!
//! The layout is computed in one place for drawing and for the pointer: while the pointer is on
//! the cards or on its way to them from the name they stay where they are, so a button can be
//! reached; a click on one is a `card_action` call of its plugin (`view.rs` takes it only once
//! the pointer has moved onto cards that were already drawn there).

use iced::alignment::Vertical;
use iced::widget::canvas::{self, Frame, Text};
use iced::widget::text::{Alignment, LineHeight, Shaping};
use iced::{Pixels, Point, Rectangle, Size};

use crate::plugin::extend::{ShownCard, MAX_CARD_ACTION_LABEL, MAX_CARD_LINE, MAX_CARD_TITLE};
use crate::plugin::ui::{ButtonStyle, Variant};
use crate::present::Masker;
use crate::theme::{self, PillKind};

/// A line of the cards: a text in its colour (`None`: the text colour), or a card's buttons.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Text(String, Option<iced::Color>),
    /// The plugin's name and its buttons: id, label (masked and cut), style and look.
    Buttons(String, Vec<Label>),
}

/// A button as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub id: String,
    pub text: String,
    pub style: ButtonStyle,
    pub look: crate::plugin::ui::Look,
}

/// A button where it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub bounds: Rectangle,
    /// The plugin's name and the button's id.
    pub plugin: String,
    pub id: String,
    label: Label,
}

/// Where the cards are drawn: their frame, the texts (with the middle of their line) and the
/// buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub bounds: Rectangle,
    /// The cells of the host name the cards are for (never under `bounds`).
    pub anchor: Rectangle,
    texts: Vec<(String, iced::Color, f32)>,
    pub buttons: Vec<Hit>,
    size: f32,
    pad: f32,
}

impl Layout {
    pub fn contains(&self, point: Point) -> bool {
        self.bounds.contains(point)
    }

    /// The pointer is on the way between the host name and the cards (the box around both, not
    /// the name's own cells: there the name itself is looked up, and a name that output took
    /// away takes its cards along): the cards stay while it is there, so their buttons can be
    /// reached.
    pub fn keeps(&self, point: Point) -> bool {
        self.bounds.union(&self.anchor).contains(point) && !self.anchor.contains(point)
    }

    /// The button under `point`.
    pub fn button_at(&self, point: Point) -> Option<&Hit> {
        self.buttons.iter().find(|hit| hit.bounds.contains(point))
    }
}

/// The rows of the cards: each card's head (the plugin's title, the card's title) in its colour,
/// then its lines, then its buttons; masked in presentation mode before they are cut.
pub fn rows(cards: &[ShownCard], present: Option<&Masker>) -> Vec<Row> {
    let shown = |text: &str, max: usize| {
        let text = match present {
            Some(masker) => masker.text(text),
            None => text.to_owned(),
        };
        crate::plugin::shown(&text, max)
    };
    let mut rows = Vec::new();
    for shown_card in cards {
        let card = &shown_card.card;
        let plugin = shown(&shown_card.plugin, crate::plugin::manifest::MAX_TITLE);
        let head = if card.title.is_empty() {
            plugin
        } else {
            format!("{plugin} · {}", shown(&card.title, MAX_CARD_TITLE))
        };
        rows.push(Row::Text(
            head,
            Some(crate::plugin_display::card_color(card)),
        ));
        for line in card.lines.iter().filter(|line| !line.is_empty()) {
            rows.push(Row::Text(shown(line, MAX_CARD_LINE), None));
        }
        if !card.actions.is_empty() {
            let labels = card
                .actions
                .iter()
                .map(|button| Label {
                    id: button.id.clone(),
                    text: shown(&button.label, MAX_CARD_ACTION_LABEL),
                    style: button.style,
                    look: button.look,
                })
                .collect();
            rows.push(Row::Buttons(shown_card.name.clone(), labels));
        }
    }
    rows
}

/// Text size, margin to the pane's edge and padding of the cards (those of the link pill).
fn metrics() -> (f32, f32, Size) {
    (
        theme::dim::font_small(),
        theme::dim::scaled(6.0),
        Size::new(theme::dim::scaled(8.0), theme::dim::scaled(4.0)),
    )
}

/// The cards in a pane of `pane` size, next to `anchor` (the cells of the host name they are
/// for, in the pane's coordinates): right below its rows, or right above them when they do not
/// fit below, never over them; from the name's first column on, kept inside the pane. `measure`
/// gives the width of a text. `None` when they do not fit.
pub fn layout(
    rows: Vec<Row>,
    pane: Size,
    anchor: Rectangle,
    measure: impl Fn(&str, f32) -> f32,
) -> Option<Layout> {
    let (size, margin, pad) = metrics();
    let line = size * 1.3;
    let button_line = size * 2.2;
    let button_pad = theme::dim::scaled(8.0);
    let gap = theme::dim::scaled(6.0);
    let room = pane.width - 2.0 * (margin + pad.width);
    if room < size * 4.0 {
        return None;
    }
    // Widths first: texts are cut to the room, buttons that do not fit in it are left out.
    let mut content_width: f32 = 0.0;
    let mut height = 2.0 * pad.height;
    let mut placed: Vec<(Row, Vec<f32>)> = Vec::new();
    for row in rows {
        match row {
            Row::Text(ref text, _) => {
                content_width = content_width.max(measure(text, size).min(room));
                height += line;
                placed.push((row, Vec::new()));
            }
            Row::Buttons(plugin, labels) => {
                let mut x = 0.0;
                let mut kept = Vec::new();
                let mut widths = Vec::new();
                for label in labels {
                    let width = measure(&label.text, size) + 2.0 * button_pad;
                    let start = if kept.is_empty() { 0.0 } else { x + gap };
                    if start + width > room {
                        break;
                    }
                    x = start + width;
                    widths.push(width);
                    kept.push(label);
                }
                if kept.is_empty() {
                    continue;
                }
                content_width = content_width.max(x);
                height += button_line;
                placed.push((Row::Buttons(plugin, kept), widths));
            }
        }
    }
    let width = content_width + 2.0 * pad.width;
    if placed.is_empty() || height + 2.0 * margin > pane.height {
        return None;
    }
    let origin = Point::new(
        place(anchor.x, width, margin, pane.width)?,
        beside(anchor, height, theme::dim::scaled(2.0), pane.height)?,
    );
    let t = theme::tokens();
    let mut texts = Vec::new();
    let mut buttons = Vec::new();
    let mut y = origin.y + pad.height;
    for (row, widths) in placed {
        match row {
            Row::Text(text, color) => {
                texts.push((text, color.unwrap_or(t.text), y + line / 2.0));
                y += line;
            }
            Row::Buttons(plugin, labels) => {
                let mut x = origin.x + pad.width;
                let top = y + (button_line - size * 1.8) / 2.0;
                for (label, width) in labels.into_iter().zip(widths) {
                    buttons.push(Hit {
                        bounds: Rectangle::new(Point::new(x, top), Size::new(width, size * 1.8)),
                        plugin: plugin.clone(),
                        id: label.id.clone(),
                        label,
                    });
                    x += width + gap;
                }
                y += button_line;
            }
        }
    }
    Some(Layout {
        bounds: Rectangle::new(origin, Size::new(width, height)),
        anchor,
        texts,
        buttons,
        size,
        pad: pad.width,
    })
}

/// Left edge of something `width` wide that starts at `x`, kept `margin` inside a pane
/// `pane` wide (`None` when it is wider than the room).
fn place(x: f32, width: f32, margin: f32, pane: f32) -> Option<f32> {
    let last = pane - margin - width;
    (last >= margin).then(|| x.clamp(margin, last))
}

/// Top edge of something `height` high right below the rows of `anchor` (`gap` apart), or right
/// above them when it does not fit below; `None` when it fits neither way without covering them.
fn beside(anchor: Rectangle, height: f32, gap: f32, pane: f32) -> Option<f32> {
    let below = anchor.y + anchor.height + gap;
    let above = anchor.y - gap - height;
    if below + height <= pane {
        Some(below)
    } else if above >= 0.0 {
        Some(above)
    } else {
        None
    }
}

/// The fill and the text colour of a button: its own colour (and variant), else its style's.
fn button_colors(label: &Label, hovered: bool) -> (Option<iced::Color>, iced::Color) {
    let t = theme::tokens();
    let kind = match (label.look.color, label.style) {
        (Some(color), _) => crate::plugin_display::color_pill(color),
        (None, ButtonStyle::Primary) => PillKind::Verdigris,
        (None, ButtonStyle::Danger) => PillKind::Copper,
        (None, ButtonStyle::Secondary) => PillKind::Neutral,
    };
    let (soft, strong) = theme::pill_colors(kind);
    // A secondary button without a colour of its own is a soft one in the text colour.
    let variant = match (label.look.color, label.style) {
        (None, ButtonStyle::Secondary) if label.look.variant == Variant::Solid => Variant::Soft,
        _ => label.look.variant,
    };
    match variant {
        Variant::Solid => (Some(strong), t.window),
        Variant::Soft if label.look.color.is_none() && label.style == ButtonStyle::Secondary => {
            (Some(if hovered { t.fill_button } else { soft }), t.text)
        }
        Variant::Soft => (Some(soft), strong),
        Variant::Ghost => (hovered.then_some(soft), strong),
    }
}

/// Draws the cards of `layout`; the button under `pointer` gets a border.
pub fn paint(frame: &mut Frame, layout: &Layout, pointer: Option<Point>) {
    let t = theme::tokens();
    let path = canvas::Path::rounded_rectangle(
        layout.bounds.position(),
        layout.bounds.size(),
        theme::dim::radius_button().into(),
    );
    frame.fill(&path, t.card);
    frame.stroke(
        &path,
        canvas::Stroke::default()
            .with_color(t.line)
            .with_width(theme::dim::border_width()),
    );
    let text = |content: String, position: Point, max_width: f32, color: iced::Color| Text {
        content,
        position,
        max_width,
        color,
        size: Pixels(layout.size),
        line_height: LineHeight::default(),
        font: crate::fonts::UI_FONT,
        align_x: Alignment::Left,
        align_y: Vertical::Center,
        shaping: Shaping::Advanced,
    };
    let max_width = layout.bounds.width - 2.0 * layout.pad;
    for (content, color, middle) in &layout.texts {
        frame.fill_text(text(
            content.clone(),
            Point::new(layout.bounds.x + layout.pad, *middle),
            max_width,
            *color,
        ));
    }
    for hit in &layout.buttons {
        let hovered = pointer.is_some_and(|point| hit.bounds.contains(point));
        let (fill, color) = button_colors(&hit.label, hovered);
        let shape = canvas::Path::rounded_rectangle(
            hit.bounds.position(),
            hit.bounds.size(),
            theme::dim::radius_small().into(),
        );
        if let Some(fill) = fill {
            frame.fill(&shape, fill);
        }
        if hovered || fill.is_none() {
            frame.stroke(
                &shape,
                canvas::Stroke::default()
                    .with_color(if hovered { color } else { t.line })
                    .with_width(theme::dim::border_width()),
            );
        }
        frame.fill_text(text(
            hit.label.text.clone(),
            Point::new(
                hit.bounds.x + theme::dim::scaled(8.0),
                hit.bounds.center_y(),
            ),
            hit.bounds.width,
            color,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::display::Tone;
    use crate::plugin::extend::{Card, CardButton};
    use crate::plugin::ui::Look;

    fn card(actions: usize) -> ShownCard {
        ShownCard {
            plugin: "Alarms 10.0.0.1".into(),
            name: "alarms".into(),
            card: Card {
                title: "db 10.0.0.2".into(),
                lines: vec!["disk 10.0.0.3".into(), String::new()],
                tone: Tone::Warning,
                color: None,
                actions: (0..actions)
                    .map(|i| CardButton {
                        id: format!("b{i}"),
                        label: format!("Go to 10.0.0.{i}"),
                        style: ButtonStyle::Secondary,
                        look: Look::default(),
                    })
                    .collect(),
            },
        }
    }

    /// Every character is 6 px wide.
    fn measure(text: &str, _: f32) -> f32 {
        text.chars().count() as f32 * 6.0
    }

    #[test]
    fn rows_mask_titles_lines_and_button_labels() {
        use crate::modules::case::evidence::redact::Category;
        let masker = Masker::new(&[Category::Ip], &[], Vec::new(), Vec::new());
        let rows = rows(&[card(2)], Some(&masker));
        assert_eq!(rows.len(), 3, "an empty line is left out");
        let Row::Text(_, head) = &rows[0] else {
            panic!("{rows:?}")
        };
        assert_eq!(
            *head,
            Some(crate::plugin_display::tone_color(Tone::Warning))
        );
        let Row::Buttons(plugin, labels) = &rows[2] else {
            panic!("{rows:?}")
        };
        assert_eq!(plugin, "alarms");
        assert_eq!(labels.len(), 2);
        for row in &rows {
            let texts: Vec<&str> = match row {
                Row::Text(text, _) => vec![text],
                Row::Buttons(_, labels) => labels.iter().map(|l| l.text.as_str()).collect(),
            };
            for text in texts {
                assert!(!text.contains("10.0.0"), "{text}");
            }
        }
        let plain = super::rows(&[card(0)], None);
        assert_eq!(
            plain[0],
            Row::Text(
                "Alarms 10.0.0.1 · db 10.0.0.2".into(),
                Some(crate::plugin_display::tone_color(Tone::Warning))
            )
        );
    }

    /// The cells of a host name `columns` long at `(column, row)` (cells of 10 × 20 px).
    fn name(column: f32, row: f32, columns: f32) -> Rectangle {
        Rectangle::new(
            Point::new(column * 10.0, row * 20.0),
            Size::new(columns * 10.0, 20.0),
        )
    }

    /// A card whose line is as long as a plugin may send.
    fn wide() -> ShownCard {
        let mut wide = card(3);
        wide.card.lines = vec!["x".repeat(MAX_CARD_LINE)];
        wide
    }

    #[test]
    fn the_cards_stay_next_to_the_name_and_their_buttons_can_be_hit() {
        let pane = Size::new(800.0, 400.0);
        let anchor = name(40.0, 5.0, 17.0);
        let layout = layout(rows(&[card(2)], None), pane, anchor, measure).unwrap();
        // Right below the name, from its first column on, the two buttons inside the frame,
        // side by side.
        assert!(layout.bounds.y >= anchor.y + anchor.height);
        assert!(layout.bounds.y < anchor.y + anchor.height + 10.0);
        assert_eq!(layout.bounds.x, anchor.x);
        assert_eq!(layout.anchor, anchor);
        assert_eq!(layout.buttons.len(), 2);
        for hit in &layout.buttons {
            assert!(layout.bounds.contains(hit.bounds.center()));
        }
        assert!(
            layout.buttons[0].bounds.x + layout.buttons[0].bounds.width
                < layout.buttons[1].bounds.x
        );
        let hit = layout.button_at(layout.buttons[1].bounds.center()).unwrap();
        assert_eq!((hit.plugin.as_str(), hit.id.as_str()), ("alarms", "b1"));
        assert!(layout.button_at(Point::new(799.0, 1.0)).is_none());
        // The pointer on its way from the name to the cards keeps them; elsewhere it does not.
        assert!(layout.keeps(Point::new(anchor.x + 1.0, layout.bounds.y - 0.5)));
        assert!(layout.keeps(layout.bounds.center()));
        assert!(
            !layout.keeps(anchor.center()),
            "the name itself is looked up"
        );
        assert!(!layout.contains(anchor.center()));
        assert!(!layout.keeps(Point::new(5.0, 395.0)));
        // Only the name places them.
        let again = super::layout(rows(&[card(2)], None), pane, anchor, measure).unwrap();
        assert_eq!(again.bounds, layout.bounds);
    }

    #[test]
    fn the_cards_never_cover_the_name_and_stay_inside_the_pane() {
        let panes: [Size; 4] = [
            Size::new(800.0, 400.0),
            Size::new(200.0, 400.0),
            Size::new(120.0, 300.0),
            Size::new(800.0, 140.0),
        ];
        for pane in panes {
            let rows_of_pane = (pane.height / 20.0).floor();
            let columns = (pane.width / 10.0).floor();
            for row in [
                0.0,
                1.0,
                rows_of_pane / 2.0,
                rows_of_pane - 2.0,
                rows_of_pane - 1.0,
            ] {
                // Left edge, middle, right edge (the last column), and a wrapped name.
                let anchors = [
                    name(0.0, row, 8.0),
                    name((columns / 2.0).floor(), row, 6.0),
                    name(columns - 1.0, row, 1.0),
                    Rectangle::new(Point::new(0.0, row * 20.0), Size::new(pane.width, 40.0)),
                ];
                for anchor in anchors {
                    for cards in [vec![card(2)], vec![wide()], vec![card(4), card(1)]] {
                        let Some(layout) = layout(rows(&cards, None), pane, anchor, measure) else {
                            continue;
                        };
                        let b = layout.bounds;
                        let case = format!("{pane:?} {anchor:?} {b:?}");
                        assert!(
                            b.y >= anchor.y + anchor.height || b.y + b.height <= anchor.y,
                            "over the name: {case}"
                        );
                        assert!(b.x >= 0.0 && b.y >= 0.0, "{case}");
                        assert!(b.x + b.width <= pane.width, "{case}");
                        assert!(b.y + b.height <= pane.height, "{case}");
                        for hit in &layout.buttons {
                            assert!(b.contains(hit.bounds.center()), "{case}");
                            assert!(hit.bounds.x + hit.bounds.width <= b.x + b.width, "{case}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_cards_go_above_a_name_in_the_bottom_rows_and_are_kept_in_a_narrow_pane() {
        let pane = Size::new(800.0, 400.0);
        // The last row (the prompt): above it.
        let last = name(10.0, 19.0, 17.0);
        let layout = layout(rows(&[card(2)], None), pane, last, measure).unwrap();
        assert!(layout.bounds.y + layout.bounds.height <= last.y);
        assert!(layout.bounds.y + layout.bounds.height > last.y - 10.0);
        // A name at the right edge: the cards end inside the pane, left of it.
        let right = name(79.0, 3.0, 1.0);
        let layout = super::layout(rows(&[card(2)], None), pane, right, measure).unwrap();
        assert!(layout.bounds.x + layout.bounds.width <= pane.width);
        assert!(layout.bounds.x < right.x);
        // At the left edge: kept off the edge by the margin.
        let left = name(0.0, 3.0, 5.0);
        let layout = super::layout(rows(&[card(2)], None), pane, left, measure).unwrap();
        assert!(layout.bounds.x > 0.0);
        // A card wider than the pane: its line is cut to the room, it fills the pane's width
        // (inside the margins) and still lies beside the name.
        let narrow = Size::new(300.0, 400.0);
        let layout = super::layout(rows(&[wide()], None), narrow, right, measure).unwrap();
        assert!(layout.bounds.x > 0.0);
        assert!(layout.bounds.x + layout.bounds.width < narrow.width);
        assert!(layout.bounds.width > narrow.width - 40.0);
        assert!(layout.bounds.y >= right.y + right.height);
        // Fits neither below nor above without covering the name: not shown.
        let low = Size::new(800.0, 100.0);
        let middle = name(10.0, 2.0, 17.0);
        assert!(super::layout(rows(&[card(2)], None), low, middle, measure).is_none());
    }

    #[test]
    fn buttons_that_do_not_fit_are_left_out_and_tiny_panes_show_nothing() {
        let narrow = Size::new(200.0, 400.0);
        let anchor = name(0.0, 0.0, 5.0);
        let layout = layout(rows(&[card(4)], None), narrow, anchor, measure).unwrap();
        assert!(layout.buttons.len() < 4);
        for hit in &layout.buttons {
            assert!(hit.bounds.x + hit.bounds.width <= layout.bounds.x + layout.bounds.width);
        }
        assert!(super::layout(
            rows(&[card(1)], None),
            Size::new(30.0, 400.0),
            anchor,
            measure
        )
        .is_none());
        assert!(super::layout(
            rows(&[card(1)], None),
            Size::new(800.0, 20.0),
            anchor,
            measure
        )
        .is_none());
    }
}
