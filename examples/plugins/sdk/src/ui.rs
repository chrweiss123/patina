// SPDX-License-Identifier: MIT OR Apache-2.0
//! A builder for the flat UI tree: nodes go in, indexes come out.

use crate::*;

/// An empty set of contributions (the generated type has no `Default`).
pub fn contributions() -> Contributions {
    Contributions {
        views: vec![],
        pane_types: vec![],
        bar_items: vec![],
        marks: vec![],
        hovers: vec![],
        menu: vec![],
        commands: vec![],
        bindings: vec![],
        settings: vec![],
    }
}

/// Builds a [`Tree`]: add the leaves first, then the containers that hold them, then
/// [`Ui::finish`] with the root.
///
/// ```
/// use patina_plugin_sdk::Ui;
/// let mut ui = Ui::new();
/// let title = ui.text("Hello");
/// let root = ui.column(vec![title]);
/// let tree = ui.finish(root);
/// assert_eq!(tree.nodes.len(), 2);
/// ```
#[derive(Default)]
pub struct Ui {
    nodes: Vec<Node>,
}

fn size() -> NodeSize {
    NodeSize {
        width: Length::Auto,
        height: Length::Auto,
        min_width: None,
        max_width: None,
        min_height: None,
        max_height: None,
    }
}

fn stack() -> Stack {
    Stack {
        spacing: 8.0,
        padding: Padding {
            vertical: 0.0,
            horizontal: 0.0,
        },
        align: Align::Start,
        frame: Frame::None,
    }
}

impl Ui {
    pub fn new() -> Ui {
        Ui::default()
    }

    /// Adds a node and returns its index.
    pub fn add(&mut self, kind: Kind, children: Vec<u32>) -> u32 {
        self.nodes.push(Node {
            id: None,
            size: size(),
            kind,
            children,
        });
        u32::try_from(self.nodes.len() - 1).unwrap_or(u32::MAX)
    }

    /// Gives node `n` an id (needed by nodes that send events).
    pub fn id(&mut self, n: u32, id: &str) -> u32 {
        self.nodes[n as usize].id = Some(id.to_owned());
        n
    }

    /// Sets the width of node `n`.
    pub fn width(&mut self, n: u32, width: Length) -> u32 {
        self.nodes[n as usize].size.width = width;
        n
    }

    pub fn text(&mut self, text: &str) -> u32 {
        self.styled(text, Color::Default, false)
    }

    pub fn styled(&mut self, text: &str, color: Color, bold: bool) -> u32 {
        let span = Span {
            text: text.to_owned(),
            bold,
            dim: false,
            mono: false,
            small: false,
            large: false,
            strike: false,
            color,
        };
        let t = TextNode {
            spans: vec![span],
            wrap: Wrap::Word,
            max_lines: None,
            align: Align::Start,
        };
        self.add(Kind::Text(t), vec![])
    }

    pub fn badge(&mut self, text: &str, color: Color) -> u32 {
        self.add(
            Kind::Badge(Badge {
                text: text.to_owned(),
                color,
            }),
            vec![],
        )
    }

    /// A check box (API 7.1); a click is a `change` event of `id` with the value `true` or
    /// `false`, and the next tree carries the new state.
    pub fn checkbox(&mut self, id: &str, label: &str, checked: bool) -> u32 {
        let n = self.add(
            Kind::Checkbox(Checkbox {
                label: label.to_owned(),
                checked,
            }),
            vec![],
        );
        self.id(n, id)
    }

    /// A button; `id` comes back in `on-ui` as a click.
    pub fn button(&mut self, id: &str, label: &str) -> u32 {
        let b = Button {
            label: Some(label.to_owned()),
            icon: None,
            style: ButtonStyle::Secondary,
            look: ButtonLook::Solid,
        };
        let n = self.add(Kind::Button(b), vec![]);
        self.id(n, id)
    }

    pub fn column(&mut self, children: Vec<u32>) -> u32 {
        self.add(Kind::Column(stack()), children)
    }

    pub fn row(&mut self, children: Vec<u32>) -> u32 {
        self.add(
            Kind::Row(Row {
                stack: stack(),
                wrap: false,
            }),
            children,
        )
    }

    /// Children side by side that continue on the next line when the room is used up.
    pub fn row_wrap(&mut self, children: Vec<u32>) -> u32 {
        self.add(
            Kind::Row(Row {
                stack: stack(),
                wrap: true,
            }),
            children,
        )
    }

    /// Sets the height of node `n`.
    pub fn height(&mut self, n: u32, height: Length) -> u32 {
        self.nodes[n as usize].size.height = height;
        n
    }

    /// Sets the spacing, padding and frame of a row or column (other kinds are left alone).
    pub fn boxed(&mut self, n: u32, spacing: f32, padding: f32, frame: Frame) -> u32 {
        let s = match &mut self.nodes[n as usize].kind {
            Kind::Column(s) => s,
            Kind::Row(r) => &mut r.stack,
            _ => return n,
        };
        s.spacing = spacing;
        s.padding = Padding {
            vertical: padding,
            horizontal: padding,
        };
        s.frame = frame;
        n
    }

    /// A text of several spans (see [`span`]).
    pub fn rich(&mut self, spans: Vec<Span>) -> u32 {
        let t = TextNode {
            spans,
            wrap: Wrap::Word,
            max_lines: None,
            align: Align::Start,
        };
        self.add(Kind::Text(t), vec![])
    }

    /// One line that is cut with an ellipsis instead of wrapping.
    pub fn line(&mut self, spans: Vec<Span>) -> u32 {
        let t = TextNode {
            spans,
            wrap: Wrap::Ellipsis,
            max_lines: Some(1),
            align: Align::Start,
        };
        self.add(Kind::Text(t), vec![])
    }

    /// A tile with a label and a value; with an `id` it sends clicks.
    pub fn tile(&mut self, id: &str, label: &str, value: &str, color: Color, active: bool) -> u32 {
        let t = Tile {
            label: label.to_owned(),
            value: value.to_owned(),
            color,
            active,
            dim: false,
        };
        let n = self.add(Kind::Tile(t), vec![]);
        self.id(n, id)
    }

    /// A chip; with `removable` its cross sends `remove`, a click sends `click`.
    pub fn chip(&mut self, id: &str, label: &str, color: Color, removable: bool) -> u32 {
        let c = Chip {
            label: label.to_owned(),
            color,
            active: false,
            dashed: false,
            removable,
        };
        let n = self.add(Kind::Chip(c), vec![]);
        self.id(n, id)
    }

    /// A dashed chip: the place to add something.
    pub fn add_chip(&mut self, id: &str, label: &str) -> u32 {
        let c = Chip {
            label: label.to_owned(),
            color: Color::Dim,
            active: false,
            dashed: true,
            removable: false,
        };
        let n = self.add(Kind::Chip(c), vec![]);
        self.id(n, id)
    }

    /// A search field; `change` events come after `debounce_ms`.
    pub fn input(&mut self, id: &str, value: &str, placeholder: &str, debounce_ms: u32) -> u32 {
        let i = Input {
            value: value.to_owned(),
            placeholder: Some(placeholder.to_owned()),
            icon: Some("search".to_owned()),
            debounce_ms: Some(debounce_ms),
        };
        let n = self.add(Kind::Input(i), vec![]);
        self.id(n, id)
    }

    /// A drop-down of `(value, label)` options.
    pub fn select(&mut self, id: &str, options: &[(&str, &str)], value: &str) -> u32 {
        let s = Select {
            options: choices(options),
            value: Some(value.to_owned()),
            placeholder: None,
        };
        let n = self.add(Kind::Select(s), vec![]);
        self.id(n, id)
    }

    /// A button with a style (`Primary` for the one main action).
    pub fn styled_button(&mut self, id: &str, label: &str, style: ButtonStyle) -> u32 {
        let n = self.button(id, label);
        if let Kind::Button(b) = &mut self.nodes[n as usize].kind {
            b.style = style;
        }
        n
    }

    /// A grid of `columns` equal columns; the children are the cells, row by row.
    pub fn grid(&mut self, columns: u16, spacing: f32, children: Vec<u32>) -> u32 {
        let g = Grid {
            columns,
            min_column_width: None,
            spacing,
            frame: Frame::None,
        };
        self.add(Kind::Grid(g), children)
    }

    pub fn scroll(&mut self, child: u32) -> u32 {
        self.add(Kind::Scroll, vec![child])
    }

    pub fn separator(&mut self) -> u32 {
        self.add(Kind::Separator, vec![])
    }

    /// A keyed list; `id` is needed for its events.
    pub fn list(&mut self, id: &str, items: Vec<ListItem>, item_height: u16, empty: &str) -> u32 {
        let l = ListNode {
            items,
            item_height: Some(item_height),
            spacing: Some(2.0),
            empty: Some(empty.to_owned()),
            toggle_events: true,
        };
        let n = self.add(Kind::KeyedList(l), vec![]);
        self.id(n, id)
    }

    /// The finished tree with `root` as its root.
    pub fn finish(self, root: u32) -> Tree {
        Tree {
            nodes: self.nodes,
            root,
        }
    }
}

/// A span: plain text. Set the fields you need (`Span { bold: true, ..span("x") }`).
pub fn span(text: &str) -> Span {
    Span {
        text: text.to_owned(),
        bold: false,
        dim: false,
        mono: false,
        small: false,
        large: false,
        strike: false,
        color: Color::Default,
    }
}

/// An item of a keyed list: `node` is the closed row, `expand` what opens below it.
pub fn item(
    key: &str,
    node: u32,
    expand: Option<u32>,
    open: bool,
    color: Option<Color>,
) -> ListItem {
    ListItem {
        key: key.to_owned(),
        node,
        expand,
        open: expand.map(|_| open),
        color,
    }
}

fn choices(options: &[(&str, &str)]) -> Vec<Choice> {
    options
        .iter()
        .map(|(value, label)| Choice {
            value: (*value).to_owned(),
            label: (*label).to_owned(),
            color: None,
        })
        .collect()
}
