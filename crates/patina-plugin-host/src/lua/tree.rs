// SPDX-License-Identifier: GPL-3.0-or-later
//! What a script answers: a tree of tables (built with `ui.*`) to the flat node list of the WIT
//! file, a list of marks, a hover card. The result is checked again by `check` (the checks that
//! do not depend on Lua: ids, sizes, cycles).

use mlua::Value;

use super::contrib::{card_button, choices};
use super::convert::*;
use crate::limits::*;
use crate::wit::patina::plugin::types::*;

names!(frame_of, FRAMES, Frame, {
    "none" => Frame::None, "card" => Frame::Card, "inset" => Frame::Inset,
});
names!(wrap_of, WRAPS, Wrap, {
    "word" => Wrap::Word, "none" => Wrap::None, "ellipsis" => Wrap::Ellipsis,
});
names!(icon_size_of, ICON_SIZES, IconSize, {
    "small" => IconSize::Small, "normal" => IconSize::Normal, "large" => IconSize::Large,
});
names!(button_style_of, BUTTON_STYLES, ButtonStyle, {
    "secondary" => ButtonStyle::Secondary, "primary" => ButtonStyle::Primary,
    "danger" => ButtonStyle::Danger,
});
names!(button_look_of, BUTTON_LOOKS, ButtonLook, {
    "solid" => ButtonLook::Solid, "soft" => ButtonLook::Soft, "ghost" => ButtonLook::Ghost,
});

/// Collects the nodes of one tree (or the pool of an update).
struct Flat {
    nodes: Vec<Node>,
}

impl Flat {
    fn push(&mut self, n: Node) -> R<u32> {
        if self.nodes.len() >= MAX_NODES {
            return Err(format!("more than {MAX_NODES} nodes"));
        }
        self.nodes.push(n);
        Ok(u32::try_from(self.nodes.len() - 1).unwrap_or(u32::MAX))
    }

    fn node(&mut self, v: &Value, at: &str, depth: usize) -> R<u32> {
        if depth > MAX_LUA_DEPTH {
            return Err(format!("{at}: nested deeper than {MAX_LUA_DEPTH} levels"));
        }
        let t = table_at(v, at)?;
        let o = Obj::new(t, at);
        let kind = o
            .opt_str("kind")?
            .ok_or_else(|| format!("{at}: not a node (build nodes with ui.*)"))?;
        let at = format!("{at}<{kind}>");
        let o = Obj::new(t, at.as_str());
        // Reserve the slot first so that a parent comes before its children.
        let idx = self.push(Node {
            id: o.opt_str("id")?,
            size: size(&o)?,
            kind: Kind::Spacer,
            children: vec![],
        })?;
        let mut children = Vec::new();
        let mut child = |s: &mut Flat, v: &Value, n: usize| -> R<()> {
            children.push(s.node(v, &format!("{at}[{n}]"), depth + 1)?);
            Ok(())
        };
        let kind = match kind.as_str() {
            "row" => Kind::Row(Row {
                stack: stack(&o)?,
                wrap: o.bool_or("wrap", false)?,
            }),
            "column" => Kind::Column(stack(&o)?),
            "grid" => Kind::Grid(Grid {
                columns: o.num_or("columns", 1u16)?,
                min_column_width: o.opt_num("min_column_width")?,
                spacing: o.f32_or("spacing", 0.0)?,
                frame: o.enum_or("frame", frame_of, FRAMES, Frame::None)?,
            }),
            "scroll" => Kind::Scroll,
            "section" => Kind::Section(Section {
                title: o.opt_str("title")?,
                collapsible: o.bool_or("collapsible", false)?,
                open: o.bool_or("open", true)?,
                toggle_events: o.bool_or("toggle_events", false)?,
            }),
            "spacer" => Kind::Spacer,
            "separator" => Kind::Separator,
            "text" => Kind::Text(text(&o)?),
            "badge" => Kind::Badge(Badge {
                text: o.str("text")?,
                color: o.color_or("color")?,
            }),
            "chip" => Kind::Chip(Chip {
                label: o.str("label")?,
                color: o.color_or("color")?,
                active: o.bool_or("active", false)?,
                dashed: o.bool_or("dashed", false)?,
                removable: o.bool_or("removable", false)?,
            }),
            "tile" => Kind::Tile(Tile {
                label: o.str("label")?,
                value: o.str("value")?,
                color: o.color_or("color")?,
                active: o.bool_or("active", false)?,
                dim: o.bool_or("dim", false)?,
            }),
            "icon" => Kind::Icon(Icon {
                name: o.str("name")?,
                color: o.color_or("color")?,
                size: o.enum_or("size", icon_size_of, ICON_SIZES, IconSize::Normal)?,
            }),
            "button" => Kind::Button(Button {
                label: o.opt_str("label")?,
                icon: o.opt_str("icon")?,
                style: o.enum_or(
                    "style",
                    button_style_of,
                    BUTTON_STYLES,
                    ButtonStyle::Secondary,
                )?,
                look: o.enum_or("look", button_look_of, BUTTON_LOOKS, ButtonLook::Solid)?,
            }),
            "since" => Kind::Since(Since {
                at: o
                    .opt_int("at")?
                    .ok_or_else(|| format!("{}: missing", o.path("at")))?,
                prefix: o.opt_str("prefix")?,
                bold: o.bool_or("bold", false)?,
                dim: o.bool_or("dim", false)?,
                small: o.bool_or("small", false)?,
                color: o.color_or("color")?,
            }),
            "input" => Kind::Input(Input {
                value: o.str_or("value", "")?,
                placeholder: o.opt_str("placeholder")?,
                icon: o.opt_str("icon")?,
                debounce_ms: o.opt_num("debounce_ms")?,
            }),
            "select" => Kind::Select(Select {
                options: choices(&o, "options")?,
                value: o.opt_str("value")?,
                placeholder: o.opt_str("placeholder")?,
            }),
            "segment" => Kind::Segment(Segment {
                options: choices(&o, "options")?,
                value: o.opt_str("value")?,
            }),
            "multi" => Kind::Multi(Multi {
                options: choices(&o, "options")?,
                value: multi_value(&o)?,
            }),
            "checkbox" => Kind::Checkbox(Checkbox {
                label: o.str_or("label", "")?,
                checked: o.bool_or("checked", false)?,
            }),
            "list" => {
                let items = o.list("items")?;
                let mut out = Vec::with_capacity(items.len());
                for (i, it) in items.iter().enumerate() {
                    out.push(self.item(
                        it,
                        &format!("{}[{}]", o.path("items"), i + 1),
                        depth + 1,
                    )?);
                }
                Kind::KeyedList(ListNode {
                    items: out,
                    item_height: o.opt_num("item_height")?,
                    spacing: o.opt_f32("spacing")?,
                    empty: o.opt_str("empty")?,
                    toggle_events: o.bool_or("toggle_events", false)?,
                })
            }
            other => return Err(format!("{at}: {other:?} is not a node kind")),
        };
        // Children: the array part of a container; a text keeps its spans there.
        if matches!(
            kind,
            Kind::Row(_) | Kind::Column(_) | Kind::Grid(_) | Kind::Scroll | Kind::Section(_)
        ) {
            for (n, v) in o.items()?.iter().enumerate() {
                child(self, v, n + 1)?;
            }
        }
        let n = &mut self.nodes[idx as usize];
        n.kind = kind;
        n.children = children;
        Ok(idx)
    }

    /// An item of a list: its own node and the node it expands to.
    fn item(&mut self, v: &Value, at: &str, depth: usize) -> R<ListItem> {
        let o = Obj::new(table_at(v, at)?, at);
        let node = o.raw("node")?;
        let node = self.node(&node, &o.path("node"), depth)?;
        let expand = match o.raw("expand")? {
            Value::Nil => None,
            v => Some(self.node(&v, &o.path("expand"), depth)?),
        };
        Ok(ListItem {
            key: o.str("key")?,
            node,
            expand,
            open: o.opt_bool("open")?,
            color: o.color("color")?,
        })
    }
}

fn length(o: &Obj, key: &str) -> R<Length> {
    Ok(match o.raw(key)? {
        Value::Nil => Length::Auto,
        Value::Integer(i) => Length::Fixed(i as f32),
        Value::Number(n) => Length::Fixed(n as f32),
        Value::String(s) => match s.to_str().map_err(|_| "not UTF-8".to_owned())?.as_ref() {
            "auto" => Length::Auto,
            "content" => Length::Content,
            other => {
                return Err(format!(
                    "{}: {other:?} is none of auto content",
                    o.path(key)
                ))
            }
        },
        Value::Table(t) => {
            let n = Obj::new(&t, o.path(key)).num_or("fill", 1u8)?;
            Length::Fill(n)
        }
        v => {
            return Err(format!(
                "{}: expected a size, got {}",
                o.path(key),
                describe(&v)
            ))
        }
    })
}

fn size(o: &Obj) -> R<NodeSize> {
    Ok(NodeSize {
        width: length(o, "width")?,
        height: length(o, "height")?,
        min_width: o.opt_f32("min_width")?,
        max_width: o.opt_f32("max_width")?,
        min_height: o.opt_f32("min_height")?,
        max_height: o.opt_f32("max_height")?,
    })
}

fn stack(o: &Obj) -> R<Stack> {
    let padding = match o.raw("padding")? {
        Value::Nil => Padding {
            vertical: 0.0,
            horizontal: 0.0,
        },
        Value::Integer(i) => Padding {
            vertical: i as f32,
            horizontal: i as f32,
        },
        Value::Number(n) => Padding {
            vertical: n as f32,
            horizontal: n as f32,
        },
        Value::Table(t) => {
            let p = Obj::new(&t, o.path("padding"));
            Padding {
                vertical: p.f32_or("vertical", 0.0)?,
                horizontal: p.f32_or("horizontal", 0.0)?,
            }
        }
        v => {
            return Err(format!(
                "{}: expected a number or a table, got {}",
                o.path("padding"),
                describe(&v)
            ))
        }
    };
    Ok(Stack {
        spacing: o.f32_or("spacing", 0.0)?,
        padding,
        align: o.enum_or("align", align_of, ALIGNS, Align::Start)?,
        frame: o.enum_or("frame", frame_of, FRAMES, Frame::None)?,
    })
}

fn multi_value(o: &Obj) -> R<MultiValue> {
    let names = |v: Vec<Value>, at: String| -> R<Vec<String>> {
        v.iter()
            .map(|x| text_of(x).ok_or_else(|| format!("{at}: expected text")))
            .collect()
    };
    if let Some(t) = o.opt_table("tri")? {
        let at = o.path("tri");
        let pairs = array(&t, &at)?
            .iter()
            .map(|p| {
                let a = array(table_at(p, &at)?, &at)?;
                match a.as_slice() {
                    [k, Value::Boolean(b)] => Ok((
                        text_of(k).ok_or_else(|| format!("{at}: expected {{name, true|false}}"))?,
                        *b,
                    )),
                    _ => Err(format!("{at}: expected {{name, true|false}}")),
                }
            })
            .collect::<R<Vec<_>>>()?;
        return Ok(MultiValue::Tri(pairs));
    }
    Ok(MultiValue::Chosen(names(
        o.list("value")?,
        o.path("value"),
    )?))
}

/// A text node: the array part holds the spans (a string or a table `{text=, bold=, ...}`); the
/// style fields of the node itself are the defaults of its spans.
fn text(o: &Obj) -> R<TextNode> {
    let defaults = |s: &Obj| -> R<Span> {
        Ok(Span {
            text: String::new(),
            bold: s.bool_or("bold", false)?,
            dim: s.bool_or("dim", false)?,
            mono: s.bool_or("mono", false)?,
            small: s.bool_or("small", false)?,
            large: s.bool_or("large", false)?,
            color: s.color_or("color")?,
            strike: s.bool_or("strike", false)?,
        })
    };
    let base = defaults(o)?;
    Ok(TextNode {
        spans: spans(&o.items()?, &base, &o.at)?,
        wrap: o.enum_or("wrap", wrap_of, WRAPS, Wrap::Word)?,
        max_lines: o.opt_num("max_lines")?,
        align: o.enum_or("align", align_of, ALIGNS, Align::Start)?,
    })
}

fn spans(items: &[Value], base: &Span, at: &str) -> R<Vec<Span>> {
    items
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let at = format!("{at}[{}]", i + 1);
            match v {
                Value::Table(t) => {
                    let s = Obj::new(t, at);
                    Ok(Span {
                        text: s.str("text")?,
                        bold: s.bool_or("bold", base.bold)?,
                        dim: s.bool_or("dim", base.dim)?,
                        mono: s.bool_or("mono", base.mono)?,
                        small: s.bool_or("small", base.small)?,
                        large: s.bool_or("large", base.large)?,
                        color: s.color("color")?.unwrap_or(base.color),
                        strike: s.bool_or("strike", base.strike)?,
                    })
                }
                v => Ok(Span {
                    text: text_of(v).ok_or_else(|| format!("{at}: expected text or a span"))?,
                    ..base.clone()
                }),
            }
        })
        .collect()
}

/// The answer of `view` and `pane`: nothing or `ui.unchanged()`, an update, or a whole tree.
pub(super) fn tree_change(v: &Value) -> R<TreeChange> {
    let t = match v {
        Value::Nil => return Ok(TreeChange::Unchanged),
        Value::Table(t) => t,
        other => return Err(format!("answer: expected a tree, got {}", describe(other))),
    };
    let o = Obj::new(t, "answer");
    match o.opt_str("kind")?.as_deref() {
        Some("unchanged") => Ok(TreeChange::Unchanged),
        Some("update") => {
            let patches = o.items()?;
            if patches.len() > MAX_PATCHES {
                return Err(format!("answer: more than {MAX_PATCHES} patches"));
            }
            patches
                .iter()
                .enumerate()
                .map(|(i, p)| patch(p, &format!("answer[{}]", i + 1)))
                .collect::<R<_>>()
                .map(TreeChange::Update)
        }
        _ => Ok(TreeChange::Full(tree(v, "answer")?)),
    }
}

pub(super) fn tree(v: &Value, at: &str) -> R<Tree> {
    let mut f = Flat { nodes: vec![] };
    let root = f.node(v, at, 0)?;
    Ok(Tree {
        nodes: f.nodes,
        root,
    })
}

fn patch(v: &Value, at: &str) -> R<Patch> {
    let o = Obj::new(table_at(v, at)?, at);
    match o.opt_str("kind")?.as_deref() {
        Some("replace") => {
            let items = o.items()?;
            let [node] = items.as_slice() else {
                return Err(format!("{at}: ui.replace takes one node"));
            };
            Ok(Patch::Replace(tree(node, at)?))
        }
        Some("list_update") => {
            let mut f = Flat { nodes: vec![] };
            let mut upsert = Vec::new();
            for (i, it) in o.list("upsert")?.iter().enumerate() {
                upsert.push(f.item(it, &format!("{}[{}]", o.path("upsert"), i + 1), 0)?);
            }
            let strings = |key: &str| -> R<Vec<String>> {
                o.list(key)?
                    .iter()
                    .map(|k| text_of(k).ok_or_else(|| format!("{}: expected text", o.path(key))))
                    .collect()
            };
            let order = match o.opt_table("order")? {
                None => None,
                Some(_) => Some(strings("order")?),
            };
            Ok(Patch::ListUpdate(ListPatch {
                id: o.str("id")?,
                pool: f.nodes,
                upsert,
                remove: strings("remove")?,
                order,
            }))
        }
        _ => Err(format!(
            "{at}: a patch is ui.replace(...) or ui.list_update{{...}}"
        )),
    }
}

/// `marks(text)`: a list of `{from=, to=, color=, underline=, background=, hover=, data=}` with the
/// positions of `string.find` (1-based, `to` included).
pub(super) fn marks(v: &Value) -> R<Vec<Mark>> {
    let t = match v {
        Value::Nil => return Ok(vec![]),
        v => table_at(v, "answer")?,
    };
    array(t, "answer")?
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let at = format!("answer[{}]", i + 1);
            let o = Obj::new(table_at(m, &at)?, at);
            let (from, to): (u32, u32) = (
                o.opt_num("from")?
                    .ok_or_else(|| format!("{}: missing", o.path("from")))?,
                o.opt_num("to")?
                    .ok_or_else(|| format!("{}: missing", o.path("to")))?,
            );
            if from == 0 || to < from {
                return Err(format!("{}: from is 1 or more and to at least from", o.at));
            }
            Ok(Mark {
                start: from - 1,
                end: to,
                style: MarkStyle {
                    color: o.color_or("color")?,
                    underline: o.enum_or("underline", underline_of, UNDERLINES, Underline::None)?,
                    background: o.bool_or("background", false)?,
                },
                hover: o.opt_str("hover")?,
                data: o.opt_str("data")?,
            })
        })
        .collect()
}

/// `hover(id, ctx)`: `{title=, body={line, ...}, buttons={{label=, command=}}}`; a line is a text
/// or a list of spans.
pub(super) fn card(v: &Value) -> R<Card> {
    let o = Obj::new(table_at(v, "answer")?, "answer");
    let base = Span {
        text: String::new(),
        bold: false,
        dim: false,
        mono: false,
        small: false,
        large: false,
        color: Color::Default,
        strike: false,
    };
    let body = o
        .list("body")?
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let at = format!("{}[{}]", o.path("body"), i + 1);
            match l {
                Value::Table(t)
                    if t.raw_get::<Value>("text")
                        .map(|v| v.is_nil())
                        .unwrap_or(true) =>
                {
                    spans(&array(t, &at)?, &base, &at)
                }
                other => spans(std::slice::from_ref(other), &base, &at),
            }
        })
        .collect::<R<Vec<_>>>()?;
    let buttons = o
        .list("buttons")?
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let at = format!("{}[{}]", o.path("buttons"), i + 1);
            card_button(&Obj::new(table_at(b, &at)?, at))
        })
        .collect::<R<Vec<_>>>()?;
    Ok(Card {
        title: o.str("title")?,
        body,
        buttons,
    })
}
