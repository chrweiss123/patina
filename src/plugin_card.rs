// SPDX-License-Identifier: GPL-3.0-or-later
//! The cards of plugins on a host name under the pointer (API 4, `plugin/extend.rs`), as a
//! pane draws them (`view.rs`) at its bottom edge like the link pill: each card's head (the
//! plugin's title and the card's title) in its colour, its lines, and (API 5) a row of its
//! buttons. Every text is masked in presentation mode before it is cut.
//!
//! The layout is computed in one place for drawing and for the pointer: while the pointer is on
//! the cards they stay where they are (placed by where the pointer was on the host name), so a
//! button can be reached; a click on one is a `card_action` call of its plugin.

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
    texts: Vec<(String, iced::Color, f32)>,
    pub buttons: Vec<Hit>,
    size: f32,
    pad: f32,
}

impl Layout {
    pub fn contains(&self, point: Point) -> bool {
        self.bounds.contains(point)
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

/// The cards in a pane of `pane` size, placed by `anchor` (where the pointer was on the host
/// name): bottom left, or bottom right when the pointer was there. `measure` gives the width
/// of a text. `None` when they do not fit.
pub fn layout(
    rows: Vec<Row>,
    pane: Size,
    anchor: Point,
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
    let on_left =
        crate::hyperlinks::pill_on_left(anchor.x, anchor.y, pane.width, pane.height, width, height);
    let origin = Point::new(
        if on_left {
            margin
        } else {
            pane.width - margin - width
        },
        pane.height - margin - height,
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
        texts,
        buttons,
        size,
        pad: pad.width,
    })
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
        use crate::evidence::redact::Category;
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

    #[test]
    fn the_cards_stay_where_the_pointer_was_and_their_buttons_can_be_hit() {
        let pane = Size::new(800.0, 400.0);
        let anchor = Point::new(400.0, 100.0);
        let layout = layout(rows(&[card(2)], None), pane, anchor, measure).unwrap();
        // Bottom left, the two buttons inside the frame, side by side.
        assert!(layout.bounds.x < 20.0);
        assert!((layout.bounds.y + layout.bounds.height - pane.height).abs() < 20.0);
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
        // The pointer on the cards does not move them: only the anchor places them.
        let again = super::layout(rows(&[card(2)], None), pane, anchor, measure).unwrap();
        assert_eq!(again.bounds, layout.bounds);
        // An anchor in the bottom left corner puts them on the right.
        let right = super::layout(
            rows(&[card(2)], None),
            pane,
            Point::new(5.0, 395.0),
            measure,
        )
        .unwrap();
        assert!(right.bounds.x > 400.0);
    }

    #[test]
    fn buttons_that_do_not_fit_are_left_out_and_tiny_panes_show_nothing() {
        let narrow = Size::new(200.0, 400.0);
        let layout = layout(rows(&[card(4)], None), narrow, Point::ORIGIN, measure).unwrap();
        assert!(layout.buttons.len() < 4);
        for hit in &layout.buttons {
            assert!(hit.bounds.x + hit.bounds.width <= layout.bounds.x + layout.bounds.width);
        }
        assert!(super::layout(
            rows(&[card(1)], None),
            Size::new(30.0, 400.0),
            Point::ORIGIN,
            measure
        )
        .is_none());
        assert!(super::layout(
            rows(&[card(1)], None),
            Size::new(800.0, 20.0),
            Point::ORIGIN,
            measure
        )
        .is_none());
    }
}
