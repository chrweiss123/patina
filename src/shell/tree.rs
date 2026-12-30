// SPDX-License-Identifier: GPL-3.0-or-later
//! A `patina_layout::Node` as an element: splits (nested as deep as the tree), stacks with their
//! tab strip, leaves through the caller's closure. The caller renders a leaf (usually with
//! [`super::pane_frame::pane_frame`]) and names the tab of a stack item; this module never
//! asks what a pane is.

use std::rc::Rc;

use iced::widget::{column, container};
use iced::{Element, Length, Padding};
use patina_layout::{Leaf, Node};
use patina_tokens::Tokens;

use super::split::{split, Sink};
use super::stack::{tab_strip, Look, StripEvent, TabSpec};
use super::style::{color, with_alpha};
use super::ShellMsg;

pub struct Views<'a, M> {
    pub t: Tokens,
    pub sink: Sink<'a, M>,
    /// A pane, frame and all; it gets the whole area.
    pub leaf: Rc<dyn Fn(&'a Leaf) -> Element<'a, M> + 'a>,
    /// The tab of a stack item.
    pub tab: Rc<dyn Fn(&'a Node) -> TabSpec + 'a>,
    /// The smallest size in pixels of a part along its split (a drag does not go below).
    pub min_size: f32,
}

/// `node` at `path` (child indexes from the root, as `ShellMsg` names them).
pub fn node_view<'a, M: Clone + 'a>(
    v: &Views<'a, M>,
    node: &'a Node,
    path: &[usize],
) -> Element<'a, M> {
    match node {
        Node::Leaf(l) => (v.leaf)(l),
        Node::Split { axis, parts } => {
            let children: Vec<Element<'a, M>> = parts
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let mut at = path.to_vec();
                    at.push(i);
                    node_view(v, &p.node, &at)
                })
                .collect();
            split(
                *axis,
                path.to_vec(),
                parts.iter().map(|p| p.weight).collect(),
                children,
                v.sink.clone(),
                with_alpha(v.t.color.border_strong, 1.0),
                color(v.t.color.accent),
            )
            .min_sizes(vec![v.min_size; parts.len()])
            .into()
        }
        Node::Stack { items, active } => {
            let active = (*active).min(items.len().saturating_sub(1));
            let at = path.to_vec();
            let sink = v.sink.clone();
            let strip = tab_strip(
                items.iter().map(|n| (v.tab)(n)).collect(),
                active,
                Look::Pill,
                v.t,
                move |e| {
                    let path = at.clone();
                    sink(match e {
                        StripEvent::Select(index) => ShellMsg::StackSelect { path, index },
                        StripEvent::Close(index) => ShellMsg::StackClose { path, index },
                        StripEvent::Reorder { from, to } => {
                            ShellMsg::StackReorder { path, from, to }
                        }
                        StripEvent::Drag(payload, pos) => ShellMsg::DragMove { payload, pos },
                        StripEvent::Drop(payload, pos) => ShellMsg::DragEnd { payload, pos },
                        StripEvent::Cancel => ShellMsg::DragCancel,
                    })
                },
            );
            let Some(item) = items.get(active) else {
                return container("").into();
            };
            let mut at = path.to_vec();
            at.push(active);
            column![
                container(strip).padding(Padding::from([0.0, v.t.space.xs])),
                node_view(v, item, &at)
            ]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        }
    }
}
