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

    /// The finished tree with `root` as its root.
    pub fn finish(self, root: u32) -> Tree {
        Tree {
            nodes: self.nodes,
            root,
        }
    }
}
