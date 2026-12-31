// SPDX-License-Identifier: GPL-3.0-or-later
//! Components built for plugin API 7.0 (`wit/v7.0/patina-plugin.wit`, the frozen file) next to the
//! API 7.1 of `wit/patina-plugin.wit`.
//!
//! A component checks the type of every function it imports and exports exactly, so a type that
//! grew a field in 7.1 is a different type to a 7.0 component. The 7.1 host therefore speaks 7.0
//! as well: the interfaces of a 7.0 component are linked under their 7.0 names with the same
//! checked implementation (`Gated`) behind them, and the few types that changed are written down
//! here in their 7.0 shape and turned into the 7.1 types (the new fields get the value that
//! means "as before"). Everything else (errors, values, events, the UI nodes that did not
//! change) is one and the same type. Nothing else of a 7.0 component differs: it asks for the
//! same rights and gets the same checks.

use std::sync::Arc;

use wasmtime::component::types::ComponentItem;
use wasmtime::component::{Component, ComponentType, Instance, InstancePre, Lift, Linker, Lower};
use wasmtime::{AsContextMut, Engine, Store};

use crate::gate::{Allowed, Gated, Iface};
use crate::wasm::Ctx;
use crate::wit::patina::plugin::net::{Request, Response};
use crate::wit::patina::plugin::types as t;

/// The package version of the frozen interfaces.
const V: &str = "7.0.0";

// ---------------------------------------------------------------------------------------------
// The types that changed in 7.1, as they were in 7.0.
// ---------------------------------------------------------------------------------------------

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct Span {
    text: String,
    bold: bool,
    dim: bool,
    mono: bool,
    small: bool,
    large: bool,
    color: t::Color,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct TextNode {
    spans: Vec<Span>,
    wrap: t::Wrap,
    #[component(name = "max-lines")]
    max_lines: Option<u16>,
    align: t::Align,
}

#[derive(ComponentType, Lift, Lower)]
#[component(variant)]
pub enum Kind {
    #[component(name = "row")]
    Row(t::Row),
    #[component(name = "column")]
    Column(t::Stack),
    #[component(name = "grid")]
    Grid(t::Grid),
    #[component(name = "scroll")]
    Scroll,
    #[component(name = "section")]
    Section(t::Section),
    #[component(name = "spacer")]
    Spacer,
    #[component(name = "separator")]
    Separator,
    #[component(name = "text")]
    Text(TextNode),
    #[component(name = "badge")]
    Badge(t::Badge),
    #[component(name = "chip")]
    Chip(t::Chip),
    #[component(name = "tile")]
    Tile(t::Tile),
    #[component(name = "icon")]
    Icon(t::Icon),
    #[component(name = "button")]
    Button(t::Button),
    #[component(name = "since")]
    Since(t::Since),
    #[component(name = "input")]
    Input(t::Input),
    #[component(name = "select")]
    Select(t::Select),
    #[component(name = "multi")]
    Multi(t::Multi),
    #[component(name = "segment")]
    Segment(t::Segment),
    #[component(name = "keyed-list")]
    KeyedList(t::ListNode),
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct Node {
    id: Option<String>,
    size: t::NodeSize,
    kind: Kind,
    children: Vec<u32>,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct Tree {
    nodes: Vec<Node>,
    root: u32,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct ListPatch {
    id: String,
    pool: Vec<Node>,
    upsert: Vec<t::ListItem>,
    remove: Vec<String>,
    order: Option<Vec<String>>,
}

#[derive(ComponentType, Lift, Lower)]
#[component(variant)]
pub enum Patch {
    #[component(name = "replace")]
    Replace(Tree),
    #[component(name = "list-update")]
    ListUpdate(ListPatch),
}

#[derive(ComponentType, Lift, Lower)]
#[component(variant)]
pub enum TreeChange {
    #[component(name = "full")]
    Full(Tree),
    #[component(name = "update")]
    Update(Vec<Patch>),
    #[component(name = "unchanged")]
    Unchanged,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct CardButton {
    label: String,
    command: String,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct Card {
    title: String,
    body: Vec<Vec<Span>>,
    buttons: Vec<CardButton>,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct HoverCard {
    id: String,
    title: String,
    body: Vec<String>,
    buttons: Vec<CardButton>,
}

#[derive(ComponentType, Lift, Lower)]
#[component(variant)]
pub enum ItemContent {
    #[component(name = "text")]
    Text(String),
    #[component(name = "badge")]
    Badge(t::Badge),
    #[component(name = "button")]
    Button(t::CommandButton),
    #[component(name = "counter")]
    Counter(t::Counter),
    #[component(name = "view")]
    View(String),
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct BarItem {
    id: String,
    bar: t::Bar,
    title: String,
    applies: String,
    #[component(name = "default-on")]
    default_on: bool,
    order: i32,
    content: ItemContent,
}

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
pub struct Contributions {
    views: Vec<t::SidebarView>,
    #[component(name = "pane-types")]
    pane_types: Vec<t::PaneType>,
    #[component(name = "bar-items")]
    bar_items: Vec<BarItem>,
    marks: Vec<t::MarkRule>,
    hovers: Vec<HoverCard>,
    menu: Vec<t::MenuItem>,
    commands: Vec<t::Command>,
    bindings: Vec<t::Binding>,
    settings: Vec<t::SettingsSection>,
}

// ---------------------------------------------------------------------------------------------
// 7.0 → 7.1
// ---------------------------------------------------------------------------------------------

fn span(s: Span) -> t::Span {
    t::Span {
        text: s.text,
        bold: s.bold,
        dim: s.dim,
        mono: s.mono,
        small: s.small,
        large: s.large,
        color: s.color,
        strike: false,
    }
}

fn kind(k: Kind) -> t::Kind {
    match k {
        Kind::Row(v) => t::Kind::Row(v),
        Kind::Column(v) => t::Kind::Column(v),
        Kind::Grid(v) => t::Kind::Grid(v),
        Kind::Scroll => t::Kind::Scroll,
        Kind::Section(v) => t::Kind::Section(v),
        Kind::Spacer => t::Kind::Spacer,
        Kind::Separator => t::Kind::Separator,
        Kind::Text(n) => t::Kind::Text(t::TextNode {
            spans: n.spans.into_iter().map(span).collect(),
            wrap: n.wrap,
            max_lines: n.max_lines,
            align: n.align,
        }),
        Kind::Badge(v) => t::Kind::Badge(v),
        Kind::Chip(v) => t::Kind::Chip(v),
        Kind::Tile(v) => t::Kind::Tile(v),
        Kind::Icon(v) => t::Kind::Icon(v),
        Kind::Button(v) => t::Kind::Button(v),
        Kind::Since(v) => t::Kind::Since(v),
        Kind::Input(v) => t::Kind::Input(v),
        Kind::Select(v) => t::Kind::Select(v),
        Kind::Multi(v) => t::Kind::Multi(v),
        Kind::Segment(v) => t::Kind::Segment(v),
        Kind::KeyedList(v) => t::Kind::KeyedList(v),
    }
}

fn node(n: Node) -> t::Node {
    t::Node {
        id: n.id,
        size: n.size,
        kind: kind(n.kind),
        children: n.children,
    }
}

fn tree(x: Tree) -> t::Tree {
    t::Tree {
        nodes: x.nodes.into_iter().map(node).collect(),
        root: x.root,
    }
}

fn tree_change(c: TreeChange) -> t::TreeChange {
    match c {
        TreeChange::Full(x) => t::TreeChange::Full(tree(x)),
        TreeChange::Unchanged => t::TreeChange::Unchanged,
        TreeChange::Update(patches) => t::TreeChange::Update(
            patches
                .into_iter()
                .map(|p| match p {
                    Patch::Replace(x) => t::Patch::Replace(tree(x)),
                    Patch::ListUpdate(l) => t::Patch::ListUpdate(t::ListPatch {
                        id: l.id,
                        pool: l.pool.into_iter().map(node).collect(),
                        upsert: l.upsert,
                        remove: l.remove,
                        order: l.order,
                    }),
                })
                .collect(),
        ),
    }
}

fn button(b: CardButton) -> t::CardButton {
    t::CardButton {
        label: b.label,
        command: b.command,
        args: Vec::new(),
    }
}

fn card(c: Card) -> t::Card {
    t::Card {
        title: c.title,
        body: c
            .body
            .into_iter()
            .map(|line| line.into_iter().map(span).collect())
            .collect(),
        buttons: c.buttons.into_iter().map(button).collect(),
    }
}

fn contributions(c: Contributions) -> t::Contributions {
    t::Contributions {
        views: c.views,
        pane_types: c.pane_types,
        bar_items: c
            .bar_items
            .into_iter()
            .map(|b| t::BarItem {
                id: b.id,
                bar: b.bar,
                title: b.title,
                applies: b.applies,
                default_on: b.default_on,
                order: b.order,
                content: match b.content {
                    ItemContent::Text(v) => t::ItemContent::Text(v),
                    ItemContent::Badge(v) => t::ItemContent::Badge(v),
                    ItemContent::Button(v) => t::ItemContent::Button(v),
                    ItemContent::Counter(v) => t::ItemContent::Counter(v),
                    ItemContent::View(v) => t::ItemContent::View(v),
                },
            })
            .collect(),
        marks: c.marks,
        hovers: c
            .hovers
            .into_iter()
            .map(|h| t::HoverCard {
                id: h.id,
                title: h.title,
                body: h.body,
                buttons: h.buttons.into_iter().map(button).collect(),
            })
            .collect(),
        menu: c.menu,
        commands: c.commands,
        bindings: c.bindings,
        settings: c.settings,
    }
}

// ---------------------------------------------------------------------------------------------
// The imports of a 7.0 component
// ---------------------------------------------------------------------------------------------

type Args = Vec<(String, String)>;

/// Links the interfaces `allowed` under their 7.0 names. A 7.0 component cannot import `env`,
/// `files` or anything else that came with 7.1.
pub(crate) fn linker(engine: &Engine, allowed: &Allowed) -> wasmtime::Result<Linker<Ctx>> {
    fn gated(c: &Ctx) -> &Arc<Gated> {
        &c.gated
    }
    let mut l: Linker<Ctx> = Linker::new(engine);
    // The types are named by the component itself; the interface only has to exist.
    l.instance(&format!("patina:plugin/types@{V}"))?;
    for i in &allowed.0 {
        let name = format!("patina:plugin/{}@{V}", i.name());
        match i {
            Iface::Log => {
                let mut x = l.instance(&name)?;
                x.func_wrap("log", |c, (level, message): (t::Level, String)| {
                    gated(c.data()).log(level, &message);
                    Ok(())
                })?;
            }
            Iface::Net => {
                let mut x = l.instance(&name)?;
                x.func_wrap("fetch", |c, (request,): (Request,)| {
                    Ok((gated(c.data()).fetch(request),) as (Result<Response, t::Error>,))
                })?;
            }
            Iface::Store => {
                let mut x = l.instance(&name)?;
                x.func_wrap("get", |c, (key,): (String,)| {
                    Ok((gated(c.data()).store_get(&key),))
                })?;
                x.func_wrap("set", |c, (key, value): (String, Vec<u8>)| {
                    Ok((gated(c.data()).store_set(&key, &value),))
                })?;
                x.func_wrap("delete", |c, (key,): (String,)| {
                    Ok((gated(c.data()).store_delete(&key),))
                })?;
                x.func_wrap("keys", |c, (prefix,): (String,)| {
                    Ok((gated(c.data()).store_keys(&prefix),))
                })?;
                x.func_wrap("clear", |c, (): ()| Ok((gated(c.data()).store_clear(),)))?;
            }
            Iface::Secrets => {
                let mut x = l.instance(&name)?;
                x.func_wrap("has", |c, (n,): (String,)| {
                    Ok((gated(c.data()).secret_has(&n),))
                })?;
                x.func_wrap("names", |c, (): ()| Ok((gated(c.data()).secret_names(),)))?;
            }
            Iface::Panes => {
                let mut x = l.instance(&name)?;
                x.func_wrap("read-text", |c, (pane, lines): (u64, u32)| {
                    Ok((gated(c.data()).pane_read_text(pane, lines),))
                })?;
                x.func_wrap("selection", |c, (pane,): (u64,)| {
                    Ok((gated(c.data()).pane_selection(pane),))
                })?;
                x.func_wrap("cwd", |c, (pane,): (u64,)| {
                    Ok((gated(c.data()).pane_cwd(pane),))
                })?;
                x.func_wrap("send-text", |c, (pane, text): (u64, String)| {
                    Ok((gated(c.data()).pane_send_text(pane, &text),))
                })?;
            }
            Iface::Commands => {
                let mut x = l.instance(&name)?;
                x.func_wrap("run", |c, (id, args): (String, Args)| {
                    Ok((gated(c.data()).run_command(&id, &args),))
                })?;
            }
            Iface::Events => {
                let mut x = l.instance(&name)?;
                x.func_wrap("subscribe", |c, (kinds,): (Vec<String>,)| {
                    Ok((gated(c.data()).events_subscribe(&kinds),))
                })?;
                x.func_wrap("publish", |c, (n, d): (String, String)| {
                    Ok((gated(c.data()).events_publish(&n, &d),))
                })?;
            }
            Iface::Toast => {
                let mut x = l.instance(&name)?;
                x.func_wrap("show", |c, (level, text): (t::Level, String)| {
                    Ok((gated(c.data()).toast(level, &text),))
                })?;
            }
            Iface::Clipboard => {
                let mut x = l.instance(&name)?;
                x.func_wrap("write", |c, (text,): (String,)| {
                    Ok((gated(c.data()).clipboard_write(&text),))
                })?;
            }
            Iface::Settings => {
                let mut x = l.instance(&name)?;
                x.func_wrap("get", |c, (key,): (String,)| {
                    Ok((gated(c.data()).setting_get(&key),))
                })?;
                x.func_wrap("set", |c, (key, value): (String, t::Value)| {
                    Ok((gated(c.data()).setting_set(&key, value),))
                })?;
            }
            Iface::Timer => {
                let mut x = l.instance(&name)?;
                x.func_wrap("start", |c, (id, ms, repeat): (String, u32, bool)| {
                    Ok((gated(c.data()).timer_start(&id, ms, repeat),))
                })?;
                x.func_wrap("cancel", |c, (id,): (String,)| {
                    Ok((gated(c.data()).timer_cancel(&id),))
                })?;
            }
            Iface::Docks => {
                let mut x = l.instance(&name)?;
                x.func_wrap("register", |c, (all,): (Contributions,)| {
                    Ok((gated(c.data()).register(contributions(all)),))
                })?;
                x.func_wrap("refresh", |c, (id,): (String,)| {
                    Ok((gated(c.data()).refresh(&id),))
                })?;
            }
            // Came with 7.1.
            Iface::Env | Iface::Files => {}
        }
    }
    Ok(l)
}

// ---------------------------------------------------------------------------------------------
// The exports of a 7.0 component
// ---------------------------------------------------------------------------------------------

/// The names a component of API 7.0 exports.
const EXPORTS: [&str; 9] = [
    "init",
    "on-event",
    "on-command",
    "on-ui",
    "view",
    "pane",
    "marks",
    "hover",
    "settings-changed",
];

/// A 7.0 component, linked and checked for its exports, ready to be instantiated.
pub(crate) struct Pre {
    pre: InstancePre<Ctx>,
}

impl Pre {
    /// Whether `component` is one of API 7.0: it imports (or exports) names of the frozen
    /// package, and exports the nine functions of the world.
    pub(crate) fn is_70(engine: &Engine, component: &Component) -> bool {
        component
            .component_type()
            .imports(engine)
            .any(|(name, _)| name.starts_with("patina:plugin/") && name.ends_with(&format!("@{V}")))
    }

    pub(crate) fn new(pre: InstancePre<Ctx>) -> wasmtime::Result<Pre> {
        let engine = pre.component().engine().clone();
        for name in EXPORTS {
            match pre.component().component_type().get_export(&engine, name) {
                Some(ComponentItem::ComponentFunc(_)) => {}
                _ => {
                    return Err(wasmtime::Error::msg(format!(
                        "the component does not export the function `{name}`"
                    )))
                }
            }
        }
        Ok(Pre { pre })
    }

    pub(crate) fn instantiate(
        &self,
        store: impl AsContextMut<Data = Ctx>,
    ) -> wasmtime::Result<Instance70> {
        Ok(Instance70(self.pre.instantiate(store)?))
    }
}

/// An instance of a 7.0 component; the calls have the signatures of the generated 7.1 ones and
/// answer in the 7.1 types.
pub(crate) struct Instance70(Instance);

type Res<T> = Result<T, t::Error>;

impl Instance70 {
    fn call<P, R>(&self, store: &mut Store<Ctx>, name: &str, params: P) -> wasmtime::Result<R>
    where
        P: wasmtime::component::ComponentNamedList + Lower,
        R: wasmtime::component::ComponentNamedList + Lift,
    {
        let f = self.0.get_typed_func::<P, R>(&mut *store, name)?;
        let r = f.call(&mut *store, params)?;
        f.post_return(&mut *store)?;
        Ok(r)
    }

    pub(crate) fn call_init(&self, s: &mut Store<Ctx>) -> wasmtime::Result<Res<()>> {
        Ok(self.call::<(), (Res<()>,)>(s, "init", ())?.0)
    }

    pub(crate) fn call_on_event(
        &self,
        s: &mut Store<Ctx>,
        e: &t::Event,
    ) -> wasmtime::Result<Res<()>> {
        Ok(self
            .call::<(&t::Event,), (Res<()>,)>(s, "on-event", (e,))?
            .0)
    }

    pub(crate) fn call_on_command(
        &self,
        s: &mut Store<Ctx>,
        id: &str,
        args: &[(String, String)],
    ) -> wasmtime::Result<Res<()>> {
        Ok(self
            .call::<(&str, &[(String, String)]), (Res<()>,)>(s, "on-command", (id, args))?
            .0)
    }

    pub(crate) fn call_on_ui(
        &self,
        s: &mut Store<Ctx>,
        view: &str,
        e: &t::UiEvent,
    ) -> wasmtime::Result<Res<()>> {
        Ok(self
            .call::<(&str, &t::UiEvent), (Res<()>,)>(s, "on-ui", (view, e))?
            .0)
    }

    pub(crate) fn call_view(
        &self,
        s: &mut Store<Ctx>,
        id: &str,
        size: t::ViewSize,
    ) -> wasmtime::Result<Res<t::TreeChange>> {
        let (r,) = self.call::<(&str, t::ViewSize), (Res<TreeChange>,)>(s, "view", (id, size))?;
        Ok(r.map(tree_change))
    }

    pub(crate) fn call_pane(
        &self,
        s: &mut Store<Ctx>,
        kind: &str,
        pane: u64,
        size: t::ViewSize,
    ) -> wasmtime::Result<Res<t::TreeChange>> {
        let (r,) = self.call::<(&str, u64, t::ViewSize), (Res<TreeChange>,)>(
            s,
            "pane",
            (kind, pane, size),
        )?;
        Ok(r.map(tree_change))
    }

    pub(crate) fn call_marks(
        &self,
        s: &mut Store<Ctx>,
        text: &str,
    ) -> wasmtime::Result<Res<Vec<t::Mark>>> {
        Ok(self
            .call::<(&str,), (Res<Vec<t::Mark>>,)>(s, "marks", (text,))?
            .0)
    }

    pub(crate) fn call_hover(
        &self,
        s: &mut Store<Ctx>,
        id: &str,
        ctx: &t::HoverCtx,
    ) -> wasmtime::Result<Res<t::Card>> {
        let (r,) = self.call::<(&str, &t::HoverCtx), (Res<Card>,)>(s, "hover", (id, ctx))?;
        Ok(r.map(card))
    }

    pub(crate) fn call_settings_changed(
        &self,
        s: &mut Store<Ctx>,
        key: &str,
        value: &t::Value,
    ) -> wasmtime::Result<Res<()>> {
        Ok(self
            .call::<(&str, &t::Value), (Res<()>,)>(s, "settings-changed", (key, value))?
            .0)
    }
}
